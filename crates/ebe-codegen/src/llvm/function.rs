//! Instruction selection for one concrete MIR body.

use ebe_mir::{
    Body, Callee, Const, Glue, Instance, Operand, Place, Proj, Rvalue, Stmt, Term, needs_drop,
    operand_ty,
};
use ebe_sema::hir::{AtomicOp, BinOp, IntOp, SimdOp, UnOp};
use ebe_sema::ty::{FloatTy, IntTy, Ty};
use inkwell::basic_block::BasicBlock;
use inkwell::builder::{Builder, BuilderError};
use inkwell::intrinsics::Intrinsic;
use inkwell::types::BasicTypeEnum;
use inkwell::values::{
    BasicMetadataValueEnum, BasicValue, BasicValueEnum, CallSiteValue, FunctionValue,
    InstructionValue, IntValue, PointerValue,
};
use inkwell::{AtomicOrdering, AtomicRMWBinOp, FloatPredicate, IntPredicate};

use super::Unit;
use super::abi::{Indirect, Pass, Piece, Signature};
use crate::cabi::CTarget;
use crate::layout::{DEAD_BYTE, Layout, pointer_parts, ptr_size};
use crate::{FnConfig, Lanes, step_ty};

pub(super) fn lower<'cx>(
    unit: &mut Unit<'cx, '_>,
    function: FunctionValue<'cx>,
    body: &Body,
    config: &FnConfig,
    sig: &Signature<'cx>,
) -> Result<(), String> {
    let entry = unit.cx.append_basic_block(function, "entry");
    let builder = unit.cx.create_builder();
    builder.position_at_end(entry);
    let blocks = body.blocks.iter().map(|_| unit.cx.append_basic_block(function, "bb")).collect();
    let symbol = function.get_name().to_string_lossy().into_owned();
    let scope = unit.debug.as_mut().and_then(|debug| debug.function(function, body, &symbol));
    let mut lower = Lower {
        alloca_builder: unit.cx.create_builder(),
        unit,
        builder,
        function,
        entry,
        body,
        config: *config,
        blocks,
        slots: Vec::new(),
        output: None,
        scope,
    };
    lower.lower(sig).map_err(|error| error.0)
}

struct Lower<'a, 'cx, 'env> {
    unit: &'a mut Unit<'cx, 'env>,
    builder: Builder<'cx>,
    alloca_builder: Builder<'cx>,
    function: FunctionValue<'cx>,
    entry: BasicBlock<'cx>,
    body: &'a Body,
    /// How the function is built.
    config: FnConfig,
    blocks: Vec<BasicBlock<'cx>>,
    slots: Vec<PointerValue<'cx>>,
    output: Option<PointerValue<'cx>>,
    /// The function in the debug information, when it is written.
    scope: Option<super::debug::Scope<'cx>>,
}

struct LowerError(String);

impl From<String> for LowerError {
    fn from(error: String) -> Self {
        Self(error)
    }
}

impl From<&str> for LowerError {
    fn from(error: &str) -> Self {
        Self(error.into())
    }
}

impl From<BuilderError> for LowerError {
    fn from(error: BuilderError) -> Self {
        Self(error.to_string())
    }
}

impl<'cx> Lower<'_, 'cx, '_> {
    /// From here on, what is emitted comes from the source at `offset`.
    fn at(&self, offset: u32) {
        if let (Some(scope), Some(debug)) = (self.scope, &self.unit.debug) {
            let location = debug.location(self.unit.cx, scope, &self.body.lines, offset);
            self.builder.set_current_debug_location(location);
        }
    }

    fn lower(&mut self, sig: &Signature<'cx>) -> Result<(), LowerError> {
        for local in &self.body.locals {
            let layout = self.unit.layouts.of(&local.ty);
            self.slots.push(self.alloca(layout)?);
        }
        self.at(self.body.span.0);
        if let Some(scope) = self.scope {
            let super::Unit { debug, layouts, env, cx, .. } = &mut *self.unit;
            if let Some(debug) = debug.as_mut() {
                debug.locals(cx, layouts, env, scope, self.body, &self.slots, self.entry);
            }
        }
        let mut params = self.function.get_param_iter();
        if matches!(sig.ret, Pass::Indirect(..)) {
            self.output = Some(params.next().unwrap().into_pointer_value());
        }
        for (index, pass) in sig.params.iter().enumerate() {
            let addr = self.slots[index + 1];
            match pass {
                Pass::Skip => {}
                Pass::Scalar(..) => {
                    let value = self.widen_abi_scalar(params.next().unwrap())?;
                    let align = self.unit.layouts.of(&self.body.locals[index + 1].ty).align as u32;
                    self.store_aligned(addr, value, align)?;
                }
                // Ebe's pointer to the value, or (in a C entry) the address of a copy
                Pass::Indirect(layout, Indirect::Ebe | Indirect::ByVal | Indirect::Copy) => {
                    let src_align = if matches!(pass, Pass::Indirect(_, Indirect::Ebe)) {
                        layout.align as u32
                    } else {
                        1
                    };
                    self.copy_nonoverlapping(
                        addr,
                        layout.align as u32,
                        params.next().unwrap().into_pointer_value(),
                        src_align,
                        layout.size,
                    )?;
                }
                // a struct a C entry receives in registers
                Pass::Direct(pieces) => {
                    for piece in pieces {
                        let value = params.next().unwrap();
                        self.store_piece(addr, piece, value)?;
                    }
                }
                Pass::Indirect(_, Indirect::Sret) => {
                    return Err("internal error: a parameter passed as a result".into());
                }
            }
        }
        self.builder.build_unconditional_branch(self.blocks[0])?;
        for (index, block) in self.body.blocks.iter().enumerate() {
            self.builder.position_at_end(self.blocks[index]);
            for (stmt, span) in block.stmts.iter().zip(&block.spans) {
                self.at(span.0);
                match stmt {
                    Stmt::Assign(place, value) => self.assign(place, value)?,
                    Stmt::Forget(_) => {}
                    // a frame that is about to go needs no filling, unless a reference into it stays
                    Stmt::StorageDead(local) => {
                        if self.body.refs_may_leave || !self.body.only_returns_after(index as u32) {
                            self.poison(*local)?;
                        }
                    }
                }
                let mut moved = Vec::new();
                stmt.for_each_moved_out(|local| moved.push(local));
                if !self.body.only_returns_after(index as u32) {
                    for local in moved {
                        self.scrub(local)?;
                    }
                }
            }
            self.at(block.term_span.0);
            self.terminator(&block.term, &sig.ret)?;
        }
        Ok(())
    }

    /// Zeroes the storage of a local that was moved out of, in a development build. The leak
    /// check reads the stack, and would take the pointers left there for references.
    fn scrub(&mut self, local: u32) -> Result<(), LowerError> {
        if !self.config.development {
            return Ok(());
        }
        for (start, size) in
            pointer_parts(&mut self.unit.layouts, &self.body.locals[local as usize].ty)
        {
            let slot = self.slots[local as usize];
            let addr = self.offset(slot, start)?;
            self.builder.build_memset(
                addr,
                1,
                self.unit.cx.i8_type().const_zero(),
                self.word(size),
            )?;
        }
        Ok(())
    }

    /// Fills the storage of a local whose scope ended, in a development build, so that a
    /// reference into it reads the same every time, rather than the old value.
    fn poison(&mut self, local: u32) -> Result<(), LowerError> {
        if !self.config.development {
            return Ok(());
        }
        let size = self.unit.layouts.of(&self.body.locals[local as usize].ty).size;
        if size > 0 {
            let byte = self.unit.cx.i8_type().const_int(u64::from(DEAD_BYTE), false);
            self.builder.build_memset(self.slots[local as usize], 1, byte, self.word(size))?;
        }
        Ok(())
    }

    fn alloca(&self, layout: Layout) -> Result<PointerValue<'cx>, LowerError> {
        let b = &self.alloca_builder;
        if let Some(first) = self.entry.get_first_instruction() {
            b.position_before(&first);
        } else {
            b.position_at_end(self.entry);
        }
        let addr =
            b.build_array_alloca(self.unit.cx.i8_type(), self.word(layout.size.max(1)), "slot")?;
        addr.as_instruction_value()
            .unwrap()
            .set_alignment(layout.align as u32)
            .map_err(|error| format!("invalid stack slot alignment: {error:?}"))?;
        Ok(addr)
    }

    fn word(&self, value: u64) -> IntValue<'cx> {
        self.unit.word_type().const_int(value, false)
    }

    fn load(
        &self,
        ty: BasicTypeEnum<'cx>,
        addr: PointerValue<'cx>,
    ) -> Result<BasicValueEnum<'cx>, LowerError> {
        self.load_aligned(ty, addr, 1)
    }

    fn load_aligned(
        &self,
        ty: BasicTypeEnum<'cx>,
        addr: PointerValue<'cx>,
        align: u32,
    ) -> Result<BasicValueEnum<'cx>, LowerError> {
        let value = self.builder.build_load(ty, addr, "load")?;
        value
            .as_instruction_value()
            .unwrap()
            .set_alignment(align.max(1))
            .map_err(|error| format!("invalid load alignment: {error:?}"))?;
        Ok(value)
    }

    fn store(
        &self,
        addr: PointerValue<'cx>,
        value: impl BasicValue<'cx>,
    ) -> Result<(), LowerError> {
        self.store_aligned(addr, value, 1)
    }

    fn store_aligned(
        &self,
        addr: PointerValue<'cx>,
        value: impl BasicValue<'cx>,
        align: u32,
    ) -> Result<(), LowerError> {
        self.builder
            .build_store(addr, value)?
            .set_alignment(align.max(1))
            .map_err(|error| format!("invalid store alignment: {error:?}"))?;
        Ok(())
    }

    fn copy(
        &self,
        dst: PointerValue<'cx>,
        src: PointerValue<'cx>,
        size: u64,
    ) -> Result<(), LowerError> {
        self.copy_aligned(dst, 1, src, 1, size)
    }

    fn copy_aligned(
        &self,
        dst: PointerValue<'cx>,
        dst_align: u32,
        src: PointerValue<'cx>,
        src_align: u32,
        size: u64,
    ) -> Result<(), LowerError> {
        if size > 0 {
            self.builder.build_memmove(
                dst,
                dst_align.max(1),
                src,
                src_align.max(1),
                self.word(size),
            )?;
        }
        Ok(())
    }

    fn copy_nonoverlapping(
        &self,
        dst: PointerValue<'cx>,
        dst_align: u32,
        src: PointerValue<'cx>,
        src_align: u32,
        size: u64,
    ) -> Result<(), LowerError> {
        if size > 0 {
            self.builder.build_memcpy(
                dst,
                dst_align.max(1),
                src,
                src_align.max(1),
                self.word(size),
            )?;
        }
        Ok(())
    }

    fn ptr_offset(
        &self,
        addr: PointerValue<'cx>,
        offset: IntValue<'cx>,
    ) -> Result<PointerValue<'cx>, LowerError> {
        // A byte GEP with no inbounds promise preserves wrapping raw pointer arithmetic.
        Ok(unsafe { self.builder.build_gep(self.unit.cx.i8_type(), addr, &[offset], "offset") }?)
    }

    fn inbounds_ptr_offset(
        &self,
        addr: PointerValue<'cx>,
        offset: IntValue<'cx>,
    ) -> Result<PointerValue<'cx>, LowerError> {
        Ok(unsafe {
            self.builder.build_in_bounds_gep(self.unit.cx.i8_type(), addr, &[offset], "offset")
        }?)
    }

    fn offset(
        &self,
        addr: PointerValue<'cx>,
        offset: u64,
    ) -> Result<PointerValue<'cx>, LowerError> {
        if offset == 0 { Ok(addr) } else { self.ptr_offset(addr, self.word(offset)) }
    }

    fn inbounds_offset(
        &self,
        addr: PointerValue<'cx>,
        offset: u64,
    ) -> Result<PointerValue<'cx>, LowerError> {
        if offset == 0 { Ok(addr) } else { self.inbounds_ptr_offset(addr, self.word(offset)) }
    }

    fn ptr_load_aligned(
        &self,
        addr: PointerValue<'cx>,
        align: u32,
    ) -> Result<PointerValue<'cx>, LowerError> {
        let ty = self.unit.cx.ptr_type(inkwell::AddressSpace::default());
        Ok(self.load_aligned(ty.into(), addr, align)?.into_pointer_value())
    }

    fn place(&mut self, place: &Place) -> Result<(PointerValue<'cx>, Ty, u32), LowerError> {
        let mut ty = self.body.locals[place.local as usize].ty.clone();
        let mut addr = self.slots[place.local as usize];
        let mut aligned = true;
        for proj in &place.proj {
            let next_ty = step_ty(&ty, proj, self.unit.env);
            addr = match *proj {
                Proj::Field(field) | Proj::VariantField(_, field) => {
                    let variant = match *proj {
                        Proj::VariantField(variant, _) => Some(variant),
                        _ => None,
                    };
                    let offset = self.unit.layouts.field_offset(&ty, variant, field);
                    self.inbounds_offset(addr, offset)?
                }
                Proj::Deref => {
                    let ptr_align = if aligned { ptr_size() as u32 } else { 1 };
                    aligned = false;
                    self.ptr_load_aligned(addr, ptr_align)?
                }
                Proj::Index(index) => {
                    let i = self
                        .load_aligned(
                            self.unit.word_type().into(),
                            self.slots[index as usize],
                            ptr_size() as u32,
                        )?
                        .into_int_value();
                    let stride = self.unit.layouts.of(&next_ty).size;
                    let base = if matches!(ty, Ty::Array(..)) {
                        addr
                    } else {
                        let ptr_align = if aligned { ptr_size() as u32 } else { 1 };
                        aligned = false;
                        self.ptr_load_aligned(addr, ptr_align)?
                    };
                    let bytes = self.builder.build_int_mul(i, self.word(stride), "index.bytes")?;
                    self.inbounds_ptr_offset(base, bytes)?
                }
            };
            ty = next_ty;
        }
        let align = if aligned { self.unit.layouts.of(&ty).align as u32 } else { 1 };
        Ok((addr, ty, align))
    }

    fn operand_ty(&self, op: &Operand) -> Ty {
        operand_ty(&self.body.locals, op, self.unit.env)
    }

    fn function_ptr(&mut self, inst: Instance) -> Result<BasicValueEnum<'cx>, LowerError> {
        let (function, _) = self.unit.resolve(&inst)?;
        Ok(function.as_global_value().as_pointer_value().into())
    }

    fn scalar(&mut self, operand: &Operand) -> Result<BasicValueEnum<'cx>, LowerError> {
        let cx = self.unit.cx;
        match operand {
            Operand::Copy(place) | Operand::Move(place) => {
                let (addr, ty, align) = self.place(place)?;
                let scalar = self.unit.scalar_type(&ty).ok_or("expected scalar MIR operand")?;
                self.load_aligned(scalar, addr, align)
            }
            Operand::Const(constant) => Ok(match constant {
                Const::Int(value, ty) => match self.unit.scalar_type(ty) {
                    Some(BasicTypeEnum::IntType(ty)) => ty.const_int(*value as u64, false).into(),
                    Some(BasicTypeEnum::FloatType(ty)) if ty == cx.f32_type() => {
                        ty.const_float(f64::from(*value as f32)).into()
                    }
                    Some(BasicTypeEnum::FloatType(ty)) => ty.const_float(*value as f64).into(),
                    _ => return Err("invalid integer constant type".into()),
                },
                Const::Float(bits, ty) => {
                    let value = f64::from_bits(*bits);
                    match ty {
                        Ty::Float(FloatTy::F32) => cx.f32_type().const_float(value).into(),
                        _ => cx.f64_type().const_float(value).into(),
                    }
                }
                Const::Bool(value) => cx.i8_type().const_int(u64::from(*value), false).into(),
                Const::DebugAssertions => {
                    cx.i8_type().const_int(u64::from(self.config.debug_assertions), false).into()
                }
                Const::DevelopmentBuild => {
                    cx.i8_type().const_int(u64::from(self.config.development), false).into()
                }
                // folded by monomorphisation; the answers that are always safe otherwise
                Const::NeedsDrop(_) => cx.i8_type().const_int(1, false).into(),
                Const::IsCopy(_) => cx.i8_type().const_int(0, false).into(),
                // always folded by monomorphisation, which knows every type by now
                Const::TypeId(_) | Const::TypeName(_) => {
                    return Err("type_id/type_name of a type not known when compiled".into());
                }
                Const::Char(value) => cx.i32_type().const_int(u64::from(*value), false).into(),
                Const::Null(_) => cx.ptr_type(inkwell::AddressSpace::default()).const_null().into(),
                Const::SizeOf(ty) => {
                    let size = self.unit.layouts.of(ty).size;
                    self.word(size).into()
                }
                Const::AlignOf(ty) => {
                    let align = self.unit.layouts.of(ty).align;
                    self.word(align).into()
                }
                Const::Fn(id, args) => {
                    let inst = ebe_mir::fn_value(Instance::Fn(*id, args.clone()), self.unit.env);
                    self.function_ptr(inst)?
                }
                Const::TypeInfo(ty) => {
                    let symbol = Instance::TypeInfo(ty.clone()).symbol(self.unit.env);
                    self.unit.static_addr(&symbol).into()
                }
                Const::SchemaInfo(ty) => {
                    let symbol = Instance::SchemaInfo(ty.clone()).symbol(self.unit.env);
                    self.unit.static_addr(&symbol).into()
                }
                Const::ApiInfo(api_id) => {
                    let symbol = Instance::ApiInfo(*api_id).symbol(self.unit.env);
                    self.unit.static_addr(&symbol).into()
                }
                Const::ConstData(def) => {
                    let symbol = Instance::ConstData(*def).symbol(self.unit.env);
                    self.unit.static_addr(&symbol).into()
                }
                Const::ConstBlock(def, targs) => {
                    let symbol = Instance::ConstBlock(*def, targs.clone()).symbol(self.unit.env);
                    self.unit.static_addr(&symbol).into()
                }
                Const::StaticData(def) => {
                    let symbol = Instance::StaticData(*def).symbol(self.unit.env);
                    self.unit.static_addr(&symbol).into()
                }
                Const::AppInfo(field) => {
                    let symbol = Instance::AppInfo(*field).symbol(self.unit.env);
                    self.unit.static_addr(&symbol).into()
                }
                Const::Vtable(ty, dynamic) => {
                    let symbol =
                        Instance::Vtable(ty.clone(), dynamic.clone()).symbol(self.unit.env);
                    self.unit.static_addr(&symbol).into()
                }
                Const::StaticBlock(def) => {
                    let symbol = Instance::Static(*def).symbol(self.unit.env);
                    self.unit.static_addr(&symbol).into()
                }
                Const::Counters(symbol) => self.unit.static_addr(symbol).into(),
                Const::Closure { def, targs, params, ret } => {
                    self.function_ptr(Instance::Closure {
                        def: *def,
                        targs: targs.clone(),
                        params: params.clone(),
                        ret: ret.clone(),
                    })?
                }
                Const::VariantCtor(id, args, variant) => {
                    let inst = ebe_mir::fn_value(
                        Instance::Ctor(*id, args.clone(), *variant),
                        self.unit.env,
                    );
                    self.function_ptr(inst)?
                }
                Const::CStr(bytes) => {
                    let mut terminated = bytes.clone();
                    terminated.push(0);
                    self.unit.string_data(&terminated).into()
                }
                Const::Str(_) | Const::Include { .. } | Const::Unit => {
                    return Err("aggregate constant used as a scalar".into());
                }
            }),
        }
    }

    fn aggregate_addr(
        &mut self,
        operand: &Operand,
    ) -> Result<(PointerValue<'cx>, u32), LowerError> {
        match operand {
            Operand::Copy(place) | Operand::Move(place) => {
                let (addr, _, align) = self.place(place)?;
                Ok((addr, align))
            }
            Operand::Const(Const::Str(_) | Const::Include { .. }) => {
                let addr = self.alloca(Layout { size: ptr_size() * 2, align: ptr_size() })?;
                let (data, len) = self.const_bytes(operand)?.expect("bytes of a constant");
                self.write_slice(addr, ptr_size() as u32, data, self.word(len))?;
                Ok((addr, ptr_size() as u32))
            }
            _ => Err("expected aggregate MIR operand".into()),
        }
    }

    /// The address and length of the bytes of a `str` constant or of an included file.
    fn const_bytes(
        &mut self,
        operand: &Operand,
    ) -> Result<Option<(PointerValue<'cx>, u64)>, LowerError> {
        Ok(match operand {
            Operand::Const(Const::Str(text)) => {
                Some((self.unit.string_data(text.as_bytes()), text.len() as u64))
            }
            Operand::Const(Const::Include { hash, len, .. }) => {
                Some((self.unit.included_data(hash)?, *len))
            }
            _ => None,
        })
    }

    fn write_slice(
        &self,
        addr: PointerValue<'cx>,
        align: u32,
        data: PointerValue<'cx>,
        len: IntValue<'cx>,
    ) -> Result<(), LowerError> {
        self.store_aligned(addr, data, align)?;
        self.store_aligned(self.inbounds_offset(addr, ptr_size())?, len, align)
    }

    fn write(
        &mut self,
        addr: PointerValue<'cx>,
        align: u32,
        operand: &Operand,
    ) -> Result<(), LowerError> {
        let ty = self.operand_ty(operand);
        if self.unit.scalar_type(&ty).is_some() {
            let value = self.scalar(operand)?;
            return self.store_aligned(addr, value, align);
        }
        if let Some((data, len)) = self.const_bytes(operand)? {
            return self.write_slice(addr, align, data, self.word(len));
        }
        let size = self.unit.layouts.of(&ty).size;
        if size > 0 {
            let (src, src_align) = self.aggregate_addr(operand)?;
            self.copy_aligned(addr, align, src, src_align, size)?;
        }
        Ok(())
    }

    fn assign(&mut self, dest: &Place, rvalue: &Rvalue) -> Result<(), LowerError> {
        let (addr, ty, align) = self.place(dest)?;
        let cx = self.unit.cx;
        match rvalue {
            Rvalue::Use(operand) => self.write(addr, align, operand),
            Rvalue::Ref(place) => {
                // `&*p` of a pointer to a `dyn` value is that pointer: the address alone
                // would leave the table behind
                if let Some((Proj::Deref, before)) = place.proj.split_last() {
                    let pointer = Place { local: place.local, proj: before.to_vec() };
                    let (from, ty, from_align) = self.place(&pointer)?;
                    if ty.is_fat_pointer() {
                        let data = self.ptr_load_aligned(from, from_align)?;
                        let second = self.ptr_offset(from, self.word(ptr_size() as u64))?;
                        let word = self.unit.word_type().into();
                        let table =
                            self.load_aligned(word, second, from_align.min(ptr_size() as u32))?;
                        return self.write_slice(addr, align, data, table.into_int_value());
                    }
                }
                let (pointer, _, _) = self.place(place)?;
                self.store_aligned(addr, pointer, align)
            }
            Rvalue::BinOp(op, lhs, rhs) => {
                let ty = self.operand_ty(lhs);
                let lhs = self.scalar(lhs)?;
                let rhs = self.scalar(rhs)?;
                let value = self.binop(*op, &ty, lhs, rhs)?;
                self.store_aligned(addr, value, align)
            }
            Rvalue::UnOp(op, operand) => {
                let ty = self.operand_ty(operand);
                let value = self.scalar(operand)?;
                let b = &self.builder;
                let result: BasicValueEnum = match (op, ty) {
                    (UnOp::Neg, Ty::Float(_)) => {
                        b.build_float_neg(value.into_float_value(), "neg")?.into()
                    }
                    (UnOp::Neg, _) => b.build_int_neg(value.into_int_value(), "neg")?.into(),
                    (UnOp::Not, Ty::Bool) => b
                        .build_xor(value.into_int_value(), cx.i8_type().const_int(1, false), "not")?
                        .into(),
                    (UnOp::Not, _) => b.build_not(value.into_int_value(), "not")?.into(),
                };
                self.store_aligned(addr, result, align)
            }
            Rvalue::Cast(operand, from, to) => {
                let value = self.scalar(operand)?;
                self.store_aligned(addr, self.cast(value, from, to)?, align)
            }
            Rvalue::Aggregate { ty, variant, fields } => {
                if let Some(tag) = variant {
                    self.store_aligned(
                        addr,
                        cx.i32_type().const_int(u64::from(*tag), false),
                        align.min(4),
                    )?;
                }
                for (index, field) in fields.iter().enumerate() {
                    let offset = self.unit.layouts.field_offset(ty, *variant, index as u32);
                    let field_align = if align > 1 {
                        self.unit.layouts.of(&self.operand_ty(field)).align as u32
                    } else {
                        1
                    };
                    self.write(self.inbounds_offset(addr, offset)?, field_align, field)?;
                }
                Ok(())
            }
            Rvalue::Array(elems) => {
                let Ty::Array(elem, _) = ty else {
                    return Err("expected array destination".into());
                };
                let elem_layout = self.unit.layouts.of(&elem);
                let stride = elem_layout.size;
                let elem_align = if align > 1 { elem_layout.align as u32 } else { 1 };
                for (index, elem) in elems.iter().enumerate() {
                    self.write(
                        self.inbounds_offset(addr, stride * index as u64)?,
                        elem_align,
                        elem,
                    )?;
                }
                Ok(())
            }
            Rvalue::Repeat(operand, count) => self.repeat(addr, align, operand, *count),
            Rvalue::Discriminant(place) => {
                let (src, _, src_align) = self.place(place)?;
                self.store_aligned(
                    addr,
                    self.load_aligned(cx.i32_type().into(), src, src_align.min(4))?,
                    align,
                )
            }
            Rvalue::Len(place) => {
                let (src, ty, src_align) = self.place(place)?;
                let len = match ty {
                    Ty::Array(_, length) => self.word(length).into(),
                    _ => self.load_aligned(
                        self.unit.word_type().into(),
                        self.inbounds_offset(src, ptr_size())?,
                        src_align,
                    )?,
                };
                self.store_aligned(addr, len, align)
            }
            Rvalue::DataPtr(operand) => {
                let data = if let Some((data, _)) = self.const_bytes(operand)? {
                    data
                } else {
                    let (src, src_align) = self.aggregate_addr(operand)?;
                    self.ptr_load_aligned(src, src_align)?
                };
                self.store_aligned(addr, data, align)
            }
            Rvalue::Unsize(operand, from, to) => {
                let (data, table) = match (from, to) {
                    // the value has a table already, and that names the one of the supertrait
                    (Ty::Dyn(source), Ty::Dyn(dynamic)) => {
                        let slot =
                            ebe_mir::dynamic::supertrait_slot(self.unit.env, source, dynamic)?;
                        let (src, src_align) = self.aggregate_addr(operand)?;
                        let data = self.ptr_load_aligned(src, src_align)?;
                        let second = self.ptr_offset(src, self.word(ptr_size() as u64))?;
                        let held =
                            self.ptr_load_aligned(second, src_align.min(ptr_size() as u32))?;
                        let table = match slot {
                            Some(slot) => {
                                let at = self.word(slot as u64 * ptr_size() as u64);
                                self.ptr_load_aligned(
                                    self.ptr_offset(held, at)?,
                                    ptr_size() as u32,
                                )?
                            }
                            None => held,
                        };
                        (data, table)
                    }
                    _ => {
                        let table = Operand::Const(Const::Vtable(from.clone(), to.clone()));
                        (
                            self.scalar(operand)?.into_pointer_value(),
                            self.scalar(&table)?.into_pointer_value(),
                        )
                    }
                };
                let table =
                    self.builder.build_ptr_to_int(table, self.word(0).get_type(), "table")?;
                self.write_slice(addr, align, data, table)
            }
            Rvalue::MakeSlice { ptr, len } => {
                let ptr = self.scalar(ptr)?.into_pointer_value();
                let len = self.scalar(len)?.into_int_value();
                self.write_slice(addr, align, ptr, len)
            }
            Rvalue::PtrOffset { ptr, offset, elem } => {
                let ptr = self.scalar(ptr)?.into_pointer_value();
                let offset = self.scalar(offset)?.into_int_value();
                let stride = self.unit.layouts.of(elem).size;
                let bytes = self.builder.build_int_mul(offset, self.word(stride), "ptr.bytes")?;
                self.store_aligned(addr, self.ptr_offset(ptr, bytes)?, align)
            }
            Rvalue::Atomic { op, ty, ptr, args } => {
                let pointer = self.scalar(ptr)?.into_pointer_value();
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.scalar(arg)?);
                }
                match self.atomic(*op, ty, pointer, &values)? {
                    Some(before) => self.store_aligned(addr, before, align),
                    None => Ok(()),
                }
            }
            Rvalue::Int { op, ty, args } => {
                let Ty::Int(int) = ty else {
                    return Err("an integer operation on a value that is not an integer".into());
                };
                let a = self.scalar(&args[0])?.into_int_value();
                let b = match args.get(1) {
                    Some(arg) => Some(self.scalar(arg)?.into_int_value()),
                    None => None,
                };
                let value = self.int_op(*op, *int, a, b)?;
                self.store_aligned(addr, value, align)
            }
            Rvalue::Simd { op, ty: vty, args } => {
                let value = self.simd_op(*op, vty, &ty, args)?;
                self.store_aligned(addr, value, align)
            }
            Rvalue::FrameAddress => {
                let cx = self.unit.cx;
                let ptr = cx.ptr_type(inkwell::AddressSpace::default());
                let level = cx.i32_type().const_zero();
                let value = self.intrinsic("llvm.frameaddress", &[ptr.into()], &[level.into()])?;
                self.store_aligned(addr, value.try_as_basic_value().unwrap_basic(), align)
            }
        }
    }

    /// A SIMD operation on values of the `#[simd]` struct `ty`, giving a vector to store in
    /// a value of type `rty`. Operands are loaded from memory as vectors of four lanes.
    fn simd_op(
        &mut self,
        op: SimdOp,
        ty: &Ty,
        rty: &Ty,
        args: &[Operand],
    ) -> Result<BasicValueEnum<'cx>, LowerError> {
        let cx = self.unit.cx;
        let lanes = Lanes::of(self.unit.env, ty)?;
        let ints: BasicTypeEnum<'cx> = cx.i32_type().vec_type(4).into();
        let vty: BasicTypeEnum<'cx> =
            if lanes == Lanes::F32 { cx.f32_type().vec_type(4).into() } else { ints };
        let load = |this: &mut Self,
                    operand: &Operand,
                    t: BasicTypeEnum<'cx>|
         -> Result<inkwell::values::VectorValue<'cx>, LowerError> {
            let (addr, align) = this.aggregate_addr(operand)?;
            Ok(this.load_aligned(t, addr, align)?.into_vector_value())
        };
        let call = |this: &Self,
                    name: &str,
                    args: &[BasicMetadataValueEnum<'cx>]|
         -> Result<BasicValueEnum<'cx>, LowerError> {
            Ok(this.intrinsic(name, &[vty], args)?.try_as_basic_value().unwrap_basic())
        };
        match op {
            SimdOp::Splat => {
                let x = self.scalar(&args[0])?;
                let mut v = vty.into_vector_type().get_undef();
                for lane in 0..4 {
                    v = self.builder.build_insert_element(
                        v,
                        x,
                        cx.i32_type().const_int(lane, false),
                        "splat",
                    )?;
                }
                return Ok(v.into());
            }
            // the same bits
            SimdOp::Bits => return Ok(load(self, &args[0], ints)?.into()),
            SimdOp::Select => {
                // worked out on the bits: the mask's lanes are as wide as the values'
                let m = load(self, &args[0], ints)?;
                let a = load(self, &args[1], ints)?;
                let b = load(self, &args[2], ints)?;
                let picked = self.builder.build_and(m, a, "picked")?;
                let not_m = self.builder.build_not(m, "not.mask")?;
                let rest = self.builder.build_and(not_m, b, "rest")?;
                return Ok(self.builder.build_or(picked, rest, "select")?.into());
            }
            _ => {}
        }
        let mut vs = Vec::with_capacity(args.len());
        for operand in args {
            vs.push(load(self, operand, vty)?);
        }
        let a = vs[0];
        let float = lanes == Lanes::F32;
        let signed = lanes == Lanes::I32;
        let b = &self.builder;
        Ok(match op {
            SimdOp::Cast => {
                let to = Lanes::of(self.unit.env, rty)?;
                let fty: BasicTypeEnum<'cx> = cx.f32_type().vec_type(4).into();
                match (lanes, to) {
                    (Lanes::F32, Lanes::I32) => self
                        .intrinsic("llvm.fptosi.sat", &[ints, fty], &[a.into()])?
                        .try_as_basic_value()
                        .unwrap_basic(),
                    (Lanes::F32, Lanes::U32) => self
                        .intrinsic("llvm.fptoui.sat", &[ints, fty], &[a.into()])?
                        .try_as_basic_value()
                        .unwrap_basic(),
                    (Lanes::I32, Lanes::F32) => {
                        b.build_cast(inkwell::values::InstructionOpcode::SIToFP, a, fty, "cast")?
                    }
                    (Lanes::U32, Lanes::F32) => {
                        b.build_cast(inkwell::values::InstructionOpcode::UIToFP, a, fty, "cast")?
                    }
                    _ => a.into(),
                }
            }
            SimdOp::Add if float => b.build_float_add(a, vs[1], "add")?.into(),
            SimdOp::Add => b.build_int_add(a, vs[1], "add")?.into(),
            SimdOp::Sub if float => b.build_float_sub(a, vs[1], "sub")?.into(),
            SimdOp::Sub => b.build_int_sub(a, vs[1], "sub")?.into(),
            SimdOp::Mul if float => b.build_float_mul(a, vs[1], "mul")?.into(),
            SimdOp::Mul => b.build_int_mul(a, vs[1], "mul")?.into(),
            SimdOp::Div => b.build_float_div(a, vs[1], "div")?.into(),
            SimdOp::Min if float => call(self, "llvm.minimum", &[a.into(), vs[1].into()])?,
            SimdOp::Min if signed => call(self, "llvm.smin", &[a.into(), vs[1].into()])?,
            SimdOp::Min => call(self, "llvm.umin", &[a.into(), vs[1].into()])?,
            SimdOp::Max if float => call(self, "llvm.maximum", &[a.into(), vs[1].into()])?,
            SimdOp::Max if signed => call(self, "llvm.smax", &[a.into(), vs[1].into()])?,
            SimdOp::Max => call(self, "llvm.umax", &[a.into(), vs[1].into()])?,
            SimdOp::And => b.build_and(a, vs[1], "and")?.into(),
            SimdOp::Or => b.build_or(a, vs[1], "or")?.into(),
            SimdOp::Xor => b.build_xor(a, vs[1], "xor")?.into(),
            SimdOp::Neg if float => b.build_float_neg(a, "neg")?.into(),
            SimdOp::Neg => b.build_int_neg(a, "neg")?.into(),
            SimdOp::Abs if float => call(self, "llvm.fabs", &[a.into()])?,
            SimdOp::Abs if signed => {
                call(self, "llvm.abs", &[a.into(), cx.bool_type().const_zero().into()])?
            }
            // an unsigned lane is its own size
            SimdOp::Abs => a.into(),
            SimdOp::Sqrt => call(self, "llvm.sqrt", &[a.into()])?,
            SimdOp::Floor => call(self, "llvm.floor", &[a.into()])?,
            SimdOp::Ceil => call(self, "llvm.ceil", &[a.into()])?,
            SimdOp::Trunc => call(self, "llvm.trunc", &[a.into()])?,
            // `rint` in the rounding mode programs always run in, to nearest with halves to even:
            // without SSE4.1 `llvm.roundeven` becomes calls of `roundevenf`, which the C
            // library of Windows does not have, where `rintf` it has everywhere
            SimdOp::RoundEven => call(self, "llvm.rint", &[a.into()])?,
            SimdOp::MulAdd => call(self, "llvm.fmuladd", &[a.into(), vs[1].into(), vs[2].into()])?,
            SimdOp::Eq | SimdOp::Ne | SimdOp::Lt | SimdOp::Le | SimdOp::Gt | SimdOp::Ge => {
                let bits = if float {
                    let p = match op {
                        SimdOp::Eq => FloatPredicate::OEQ,
                        SimdOp::Ne => FloatPredicate::UNE,
                        SimdOp::Lt => FloatPredicate::OLT,
                        SimdOp::Le => FloatPredicate::OLE,
                        SimdOp::Gt => FloatPredicate::OGT,
                        _ => FloatPredicate::OGE,
                    };
                    b.build_float_compare(p, a, vs[1], "cmp")?
                } else {
                    let p = match (op, signed) {
                        (SimdOp::Eq, _) => IntPredicate::EQ,
                        (SimdOp::Ne, _) => IntPredicate::NE,
                        (SimdOp::Lt, true) => IntPredicate::SLT,
                        (SimdOp::Lt, false) => IntPredicate::ULT,
                        (SimdOp::Le, true) => IntPredicate::SLE,
                        (SimdOp::Le, false) => IntPredicate::ULE,
                        (SimdOp::Gt, true) => IntPredicate::SGT,
                        (SimdOp::Gt, false) => IntPredicate::UGT,
                        (_, true) => IntPredicate::SGE,
                        (_, false) => IntPredicate::UGE,
                    };
                    b.build_int_compare(p, a, vs[1], "cmp")?
                };
                // a lane of all ones where it holds
                b.build_int_s_extend(bits, ints.into_vector_type(), "mask")?.into()
            }
            SimdOp::Splat | SimdOp::Bits | SimdOp::Select => unreachable!("handled above"),
        })
    }

    /// The integer operations of `IntOp`, through LLVM's intrinsics for them.
    fn int_op(
        &mut self,
        op: IntOp,
        int: IntTy,
        a: IntValue<'cx>,
        b: Option<IntValue<'cx>>,
    ) -> Result<BasicValueEnum<'cx>, LowerError> {
        let ty = a.get_type();
        let bits = int.bits();
        let signed = int.signed();
        let call = |cx: &Self,
                    name: &str,
                    args: &[BasicMetadataValueEnum<'cx>]|
         -> Result<BasicValueEnum<'cx>, LowerError> {
            Ok(cx.intrinsic(name, &[ty.into()], args)?.try_as_basic_value().unwrap_basic())
        };
        let i8_ty = self.unit.cx.i8_type();
        let i32_ty = self.unit.cx.i32_type();
        Ok(match op {
            IntOp::WrappingAdd => {
                self.builder.build_int_add(a, b.expect("two operands"), "sum")?.into()
            }
            IntOp::WrappingSub => {
                self.builder.build_int_sub(a, b.expect("two operands"), "difference")?.into()
            }
            IntOp::WrappingMul => {
                self.builder.build_int_mul(a, b.expect("two operands"), "product")?.into()
            }
            IntOp::AddOverflows | IntOp::SubOverflows | IntOp::MulOverflows => {
                let name = match (op, signed) {
                    (IntOp::AddOverflows, true) => "llvm.sadd.with.overflow",
                    (IntOp::AddOverflows, false) => "llvm.uadd.with.overflow",
                    (IntOp::SubOverflows, true) => "llvm.ssub.with.overflow",
                    (IntOp::SubOverflows, false) => "llvm.usub.with.overflow",
                    (_, true) => "llvm.smul.with.overflow",
                    (_, false) => "llvm.umul.with.overflow",
                };
                let pair = call(self, name, &[a.into(), b.expect("two operands").into()])?
                    .into_struct_value();
                let overflowed =
                    self.builder.build_extract_value(pair, 1, "overflowed")?.into_int_value();
                // a `bool` is a byte
                self.builder.build_int_z_extend(overflowed, i8_ty, "flag")?.into()
            }
            IntOp::MulHigh => {
                let wide = self
                    .unit
                    .cx
                    .custom_width_int_type(std::num::NonZeroU32::new(bits * 2).expect("a width"))
                    .map_err(|e| format!("no integer type of {} bits: {e}", bits * 2))?;
                let extend = |cx: &Self, v: IntValue<'cx>| -> Result<IntValue<'cx>, LowerError> {
                    Ok(if signed {
                        cx.builder.build_int_s_extend(v, wide, "wide")?
                    } else {
                        cx.builder.build_int_z_extend(v, wide, "wide")?
                    })
                };
                let product = self.builder.build_int_mul(
                    extend(self, a)?,
                    extend(self, b.expect("two operands"))?,
                    "product",
                )?;
                let shift = wide.const_int(bits as u64, false);
                let high = if signed {
                    self.builder.build_right_shift(product, shift, true, "high")?
                } else {
                    self.builder.build_right_shift(product, shift, false, "high")?
                };
                self.builder.build_int_truncate(high, ty, "mulhigh")?.into()
            }
            IntOp::LeadingZeros | IntOp::TrailingZeros | IntOp::CountOnes => {
                let count = match op {
                    IntOp::LeadingZeros => call(
                        self,
                        "llvm.ctlz",
                        &[a.into(), self.unit.cx.bool_type().const_zero().into()],
                    )?,
                    IntOp::TrailingZeros => call(
                        self,
                        "llvm.cttz",
                        &[a.into(), self.unit.cx.bool_type().const_zero().into()],
                    )?,
                    _ => call(self, "llvm.ctpop", &[a.into()])?,
                }
                .into_int_value();
                self.builder.build_int_cast_sign_flag(count, i32_ty, false, "count")?.into()
            }
            IntOp::RotateLeft | IntOp::RotateRight => {
                let n = b.expect("two operands");
                let amount = self.builder.build_int_cast_sign_flag(n, ty, false, "amount")?;
                let name = if op == IntOp::RotateLeft { "llvm.fshl" } else { "llvm.fshr" };
                call(self, name, &[a.into(), a.into(), amount.into()])?
            }
            IntOp::SwapBytes => {
                if bits == 8 {
                    a.into()
                } else {
                    call(self, "llvm.bswap", &[a.into()])?
                }
            }
        })
    }

    /// An operation on the value `pointer` points at that is one step for every thread.
    /// The result is the value from before, or nothing for a store.
    ///
    /// Unlike every other access, these say that the memory is aligned as its type asks:
    /// an atomic operation on memory that might straddle two words cannot be one
    /// instruction, and would be turned into a call of a library function.
    fn atomic(
        &mut self,
        op: AtomicOp,
        ty: &Ty,
        pointer: PointerValue<'cx>,
        values: &[BasicValueEnum<'cx>],
    ) -> Result<Option<BasicValueEnum<'cx>>, LowerError> {
        const ORDER: AtomicOrdering = AtomicOrdering::SequentiallyConsistent;
        let Some(scalar) = self.unit.scalar_type(ty) else {
            return Err("atomic operation on a value that is not a scalar".into());
        };
        let align = self.unit.layouts.of(ty).align as u32;
        let b = &self.builder;
        // the read-modify-write instruction takes integers: an address goes as a number
        let is_pointer = scalar.is_pointer_type();
        let int_ty = if is_pointer { self.unit.word_type() } else { scalar.into_int_type() };
        let as_int = |value: BasicValueEnum<'cx>| -> Result<IntValue<'cx>, LowerError> {
            Ok(if is_pointer {
                b.build_ptr_to_int(value.into_pointer_value(), int_ty, "atomic.int")?
            } else {
                value.into_int_value()
            })
        };
        let from_int = |value: IntValue<'cx>| -> Result<BasicValueEnum<'cx>, LowerError> {
            Ok(if is_pointer {
                b.build_int_to_ptr(value, scalar.into_pointer_type(), "atomic.ptr")?.into()
            } else {
                value.into()
            })
        };
        let atomic = |inst: InstructionValue<'cx>| -> Result<(), LowerError> {
            inst.set_alignment(align)
                .map_err(|error| format!("invalid atomic alignment: {error:?}"))?;
            inst.set_atomic_ordering(ORDER)
                .map_err(|error| format!("invalid atomic ordering: {error:?}"))?;
            Ok(())
        };
        let how = match op {
            AtomicOp::Load => {
                let value = b.build_load(scalar, pointer, "atomic.load")?;
                atomic(value.as_instruction_value().unwrap())?;
                return Ok(Some(value));
            }
            AtomicOp::Store => {
                atomic(b.build_store(pointer, values[0])?)?;
                return Ok(None);
            }
            AtomicOp::Cas => {
                let pair =
                    b.build_cmpxchg(pointer, as_int(values[0])?, as_int(values[1])?, ORDER, ORDER)?;
                let before = b.build_extract_value(pair, 0, "atomic.before")?;
                return Ok(Some(from_int(before.into_int_value())?));
            }
            AtomicOp::Swap => AtomicRMWBinOp::Xchg,
            AtomicOp::Add => AtomicRMWBinOp::Add,
            AtomicOp::Sub => AtomicRMWBinOp::Sub,
            AtomicOp::And => AtomicRMWBinOp::And,
            AtomicOp::Or => AtomicRMWBinOp::Or,
            AtomicOp::Xor => AtomicRMWBinOp::Xor,
        };
        let before = b.build_atomicrmw(how, pointer, as_int(values[0])?, ORDER)?;
        Ok(Some(from_int(before)?))
    }

    fn repeat(
        &mut self,
        addr: PointerValue<'cx>,
        align: u32,
        operand: &Operand,
        count: u64,
    ) -> Result<(), LowerError> {
        let elem_layout = self.unit.layouts.of(&self.operand_ty(operand));
        let size = elem_layout.size;
        let elem_align = if align > 1 { elem_layout.align as u32 } else { 1 };
        if size == 0 || count == 0 {
            return Ok(());
        }
        self.write(addr, elem_align, operand)?;
        if count == 1 {
            return Ok(());
        }
        let head = self.builder.get_insert_block().unwrap();
        let loop_block = self.unit.cx.append_basic_block(self.function, "repeat");
        let done = self.unit.cx.append_basic_block(self.function, "repeat.done");
        let b = &self.builder;
        b.build_unconditional_branch(loop_block)?;
        b.position_at_end(loop_block);
        let phi = b.build_phi(self.unit.word_type(), "index")?;
        phi.add_incoming(&[(&self.word(1), head)]);
        let index = phi.as_basic_value().into_int_value();
        let bytes = b.build_int_mul(index, self.word(size), "repeat.bytes")?;
        self.copy_nonoverlapping(
            self.inbounds_ptr_offset(addr, bytes)?,
            elem_align,
            addr,
            elem_align,
            size,
        )?;
        let next = b.build_int_add(index, self.word(1), "next")?;
        phi.add_incoming(&[(&next, loop_block)]);
        let more = b.build_int_compare(IntPredicate::ULT, next, self.word(count), "more")?;
        b.build_conditional_branch(more, loop_block, done)?;
        b.position_at_end(done);
        Ok(())
    }

    fn cast(
        &self,
        value: BasicValueEnum<'cx>,
        from: &Ty,
        to: &Ty,
    ) -> Result<BasicValueEnum<'cx>, LowerError> {
        let target = self.unit.scalar_type(to).ok_or("expected scalar cast target")?;
        if from == to {
            return Ok(value);
        }
        let b = &self.builder;
        let signed = matches!(from, Ty::Int(int) if int.signed());
        Ok(match (value, target) {
            (BasicValueEnum::IntValue(v), BasicTypeEnum::IntType(target)) => {
                b.build_int_cast_sign_flag(v, target, signed, "cast")?.into()
            }
            (BasicValueEnum::PointerValue(v), BasicTypeEnum::IntType(target)) => {
                b.build_ptr_to_int(v, target, "cast")?.into()
            }
            (BasicValueEnum::IntValue(v), BasicTypeEnum::PointerType(target)) => {
                // Extend signed integers before inttoptr, which would otherwise zero-extend.
                let v = b.build_int_cast_sign_flag(v, self.unit.word_type(), signed, "address")?;
                b.build_int_to_ptr(v, target, "cast")?.into()
            }
            (BasicValueEnum::PointerValue(_), BasicTypeEnum::PointerType(_)) => value,
            (BasicValueEnum::FloatValue(v), BasicTypeEnum::FloatType(target)) => {
                b.build_float_cast(v, target, "cast")?.into()
            }
            (BasicValueEnum::IntValue(v), BasicTypeEnum::FloatType(target)) => {
                if signed {
                    b.build_signed_int_to_float(v, target, "cast")?.into()
                } else {
                    b.build_unsigned_int_to_float(v, target, "cast")?.into()
                }
            }
            (BasicValueEnum::FloatValue(v), BasicTypeEnum::IntType(target)) => {
                let name = if matches!(to, Ty::Int(int) if int.signed()) {
                    "llvm.fptosi.sat"
                } else {
                    "llvm.fptoui.sat"
                };
                self.intrinsic(name, &[target.into(), v.get_type().into()], &[v.into()])?
                    .try_as_basic_value()
                    .unwrap_basic()
            }
            _ => return Err("unsupported scalar cast".into()),
        })
    }

    fn intrinsic(
        &self,
        name: &str,
        types: &[BasicTypeEnum<'cx>],
        args: &[BasicMetadataValueEnum<'cx>],
    ) -> Result<CallSiteValue<'cx>, LowerError> {
        let function = Intrinsic::find(name)
            .and_then(|intrinsic| intrinsic.get_declaration(&self.unit.module, types))
            .ok_or_else(|| format!("missing LLVM intrinsic {name}"))?;
        Ok(self.builder.build_direct_call(function, args, "")?)
    }

    fn bool_byte(&self, value: IntValue<'cx>) -> Result<BasicValueEnum<'cx>, LowerError> {
        Ok(self.builder.build_int_z_extend(value, self.unit.cx.i8_type(), "bool")?.into())
    }

    fn widen_abi_scalar(
        &self,
        value: BasicValueEnum<'cx>,
    ) -> Result<BasicValueEnum<'cx>, LowerError> {
        match value {
            BasicValueEnum::IntValue(v) if v.get_type().get_bit_width() == 1 => self.bool_byte(v),
            _ => Ok(value),
        }
    }

    fn to_abi_scalar(
        &self,
        value: BasicValueEnum<'cx>,
        ty: BasicTypeEnum<'cx>,
    ) -> Result<BasicValueEnum<'cx>, LowerError> {
        if ty == self.unit.cx.bool_type().into() {
            Ok(self
                .builder
                .build_int_truncate(value.into_int_value(), self.unit.cx.bool_type(), "bool.arg")?
                .into())
        } else {
            Ok(value)
        }
    }

    fn binop(
        &mut self,
        op: BinOp,
        ty: &Ty,
        lhs: BasicValueEnum<'cx>,
        rhs: BasicValueEnum<'cx>,
    ) -> Result<BasicValueEnum<'cx>, LowerError> {
        let b = &self.builder;
        if matches!(ty, Ty::Float(_)) {
            let lhs = lhs.into_float_value();
            let rhs = rhs.into_float_value();
            let pred = match op {
                BinOp::Add => return Ok(b.build_float_add(lhs, rhs, "add")?.into()),
                BinOp::Sub => return Ok(b.build_float_sub(lhs, rhs, "sub")?.into()),
                BinOp::Mul => return Ok(b.build_float_mul(lhs, rhs, "mul")?.into()),
                BinOp::Div => return Ok(b.build_float_div(lhs, rhs, "div")?.into()),
                // `frem` is C's `fmod`, as the Cranelift back end calls it: the exact
                // remainder, with the sign of the left operand
                BinOp::Rem => return Ok(b.build_float_rem(lhs, rhs, "rem")?.into()),
                BinOp::Eq => FloatPredicate::OEQ,
                BinOp::Ne => FloatPredicate::UNE,
                BinOp::Lt => FloatPredicate::OLT,
                BinOp::Le => FloatPredicate::OLE,
                BinOp::Gt => FloatPredicate::OGT,
                BinOp::Ge => FloatPredicate::OGE,
                _ => return Err("invalid floating-point operator".into()),
            };
            return self.bool_byte(b.build_float_compare(pred, lhs, rhs, "cmp")?);
        }
        let integer = |value: BasicValueEnum<'cx>| match value {
            BasicValueEnum::PointerValue(ptr) => {
                b.build_ptr_to_int(ptr, self.unit.word_type(), "addr")
            }
            _ => Ok(value.into_int_value()),
        };
        let lhs = integer(lhs)?;
        let rhs = integer(rhs)?;
        let signed = matches!(ty, Ty::Int(int) if int.signed());
        let pred = match op {
            BinOp::Add => return Ok(b.build_int_add(lhs, rhs, "add")?.into()),
            BinOp::Sub => return Ok(b.build_int_sub(lhs, rhs, "sub")?.into()),
            BinOp::Mul => return Ok(b.build_int_mul(lhs, rhs, "mul")?.into()),
            // MIR handles division by zero and signed division by -1 before this block.
            BinOp::Div if signed => return Ok(b.build_int_signed_div(lhs, rhs, "sdiv")?.into()),
            BinOp::Div => return Ok(b.build_int_unsigned_div(lhs, rhs, "udiv")?.into()),
            BinOp::Rem if signed => return Ok(b.build_int_signed_rem(lhs, rhs, "srem")?.into()),
            BinOp::Rem => return Ok(b.build_int_unsigned_rem(lhs, rhs, "urem")?.into()),
            BinOp::BitAnd => return Ok(b.build_and(lhs, rhs, "and")?.into()),
            BinOp::BitOr => return Ok(b.build_or(lhs, rhs, "or")?.into()),
            BinOp::BitXor => return Ok(b.build_xor(lhs, rhs, "xor")?.into()),
            BinOp::Shl | BinOp::Shr => {
                let ty = lhs.get_type();
                let rhs = b.build_int_cast(rhs, ty, "shift.width")?;
                let mask = ty.const_int(u64::from(ty.get_bit_width() - 1), false);
                let shift = b.build_and(rhs, mask, "shift.mask")?;
                let value = if op == BinOp::Shl {
                    b.build_left_shift(lhs, shift, "shl")?
                } else {
                    b.build_right_shift(lhs, shift, signed, "shr")?
                };
                return Ok(value.into());
            }
            BinOp::Eq => IntPredicate::EQ,
            BinOp::Ne => IntPredicate::NE,
            BinOp::Lt if signed => IntPredicate::SLT,
            BinOp::Le if signed => IntPredicate::SLE,
            BinOp::Gt if signed => IntPredicate::SGT,
            BinOp::Ge if signed => IntPredicate::SGE,
            BinOp::Lt => IntPredicate::ULT,
            BinOp::Le => IntPredicate::ULE,
            BinOp::Gt => IntPredicate::UGT,
            BinOp::Ge => IntPredicate::UGE,
        };
        self.bool_byte(b.build_int_compare(pred, lhs, rhs, "cmp")?)
    }

    fn trap(&self) -> Result<(), LowerError> {
        self.intrinsic("llvm.trap", &[], &[])?;
        self.builder.build_unreachable()?;
        Ok(())
    }

    fn load_piece(
        &self,
        addr: PointerValue<'cx>,
        piece: &Piece<'cx>,
    ) -> Result<BasicValueEnum<'cx>, LowerError> {
        let src = self.offset(addr, piece.offset)?;
        let width = self.unit.data.get_store_size(&piece.ty);
        if width <= piece.bytes {
            return self.load(piece.ty, src);
        }
        // Register coercions can extend beyond the end of the Ebe object.
        let scratch = self.alloca(Layout { size: width, align: 8 })?;
        self.builder.build_memset(
            scratch,
            8,
            self.unit.cx.i8_type().const_zero(),
            self.word(width),
        )?;
        self.copy(scratch, src, piece.bytes)?;
        self.load(piece.ty, scratch)
    }

    fn store_piece(
        &self,
        addr: PointerValue<'cx>,
        piece: &Piece<'cx>,
        value: BasicValueEnum<'cx>,
    ) -> Result<(), LowerError> {
        let dst = self.offset(addr, piece.offset)?;
        let width = self.unit.data.get_store_size(&piece.ty);
        if width <= piece.bytes {
            return self.store(dst, value);
        }
        let scratch = self.alloca(Layout { size: width, align: 8 })?;
        self.store(scratch, value)?;
        self.copy(dst, scratch, piece.bytes)
    }

    /// Lower calls to compiler-known math operations to their LLVM intrinsics. LLVM can
    /// emit single instructions, drop `errno` fallback branches and vectorize these calls.
    fn try_math_intrinsic(
        &mut self,
        callee: &Callee,
        args: &[Operand],
        dest: PointerValue<'cx>,
        dest_align: u32,
    ) -> Result<bool, LowerError> {
        let Callee::Fn(id, targs) = callee else { return Ok(false) };
        if !targs.is_empty() {
            return Ok(false);
        }
        let Some(sig) = self.unit.env.fn_sig(*id) else { return Ok(false) };
        let Some(builtin) = sig.builtin.as_deref() else { return Ok(false) };
        let (intrinsic, arity) = match builtin {
            "sqrt" => ("llvm.sqrt", 1),
            "floor" => ("llvm.floor", 1),
            "ceil" => ("llvm.ceil", 1),
            "trunc" => ("llvm.trunc", 1),
            "round" => ("llvm.round", 1),
            "fabs" => ("llvm.fabs", 1),
            "sin" => ("llvm.sin", 1),
            "cos" => ("llvm.cos", 1),
            "exp" => ("llvm.exp", 1),
            "log" => ("llvm.log", 1),
            "log10" => ("llvm.log10", 1),
            "log2" => ("llvm.log2", 1),
            "pow" => ("llvm.pow", 2),
            "fma" => ("llvm.fma", 3),
            _ => return Ok(false),
        };
        let Some(expected) = sig.params.first().map(|(_, ty)| ty.clone()) else { return Ok(false) };
        if args.len() != arity
            || !matches!(&expected, Ty::Float(FloatTy::F32 | FloatTy::F64))
            || sig.params.iter().any(|(_, ty)| *ty != expected)
            || sig.ret != expected
        {
            return Ok(false);
        }
        let vals = args.iter().map(|a| self.scalar(a)).collect::<Result<Vec<_>, _>>()?;
        let llvm_ty = vals[0].get_type();
        let refs = vals.iter().map(|v| (*v).into()).collect::<Vec<_>>();
        let res = self.intrinsic(intrinsic, &[llvm_ty], &refs)?.try_as_basic_value().unwrap_basic();
        self.store_aligned(dest, res, dest_align)?;
        Ok(true)
    }

    fn call(
        &mut self,
        callee: &Callee,
        args: &[Operand],
        dest: PointerValue<'cx>,
        dest_align: u32,
        diverges: bool,
    ) -> Result<(), LowerError> {
        if !diverges && self.try_math_intrinsic(callee, args, dest, dest_align)? {
            return Ok(());
        }
        let (function, pointer, sig) = match callee {
            Callee::Fn(id, args) => {
                let (func, sig) = self.unit.resolve(&Instance::Fn(*id, args.clone()))?;
                (Some(func), None, sig)
            }
            Callee::Glue(glue, ty) => {
                let (func, sig) = self.unit.resolve(&Instance::Glue(*glue, ty.clone()))?;
                (Some(func), None, sig)
            }
            Callee::TraitFn(..) => {
                return Err("internal error: a call of a trait method was left undecided".into());
            }
            Callee::Order(..) => {
                return Err("internal error: a comparison was left undecided".into());
            }
            Callee::ConstAssert(_) => return Ok(()),
            Callee::Ptr(operand) | Callee::Value(operand) => {
                let Ty::FnPtr(params, ret) = self.operand_ty(operand) else {
                    return Err("indirect call requires a function pointer".into());
                };
                // a pointer of a C-shaped type the program holds is called the C way
                let extern_c = matches!(callee, Callee::Value(_))
                    && ebe_sema::scope::c_shaped(self.unit.env, &params, &ret);
                let pointer = self.scalar(operand)?.into_pointer_value();
                (None, Some(pointer), self.unit.signature(&params, &ret, extern_c)?)
            }
        };
        let mut values = Vec::new();
        let result_buffer = match sig.ret {
            // sret has an alignment requirement even when the MIR destination is a raw
            // address. A fresh slot also keeps the return buffer separate from arguments.
            Pass::Indirect(layout, Indirect::Sret) => Some((self.alloca(layout)?, layout)),
            _ => None,
        };
        if matches!(sig.ret, Pass::Indirect(..)) {
            values.push(result_buffer.map_or(dest, |(addr, _)| addr).into());
        }
        for (arg, pass) in args.iter().zip(&sig.params) {
            match pass {
                Pass::Skip => {}
                Pass::Scalar(ty, _, _) => {
                    let value = self.scalar(arg)?;
                    values.push(self.to_abi_scalar(value, *ty)?.into());
                }
                Pass::Direct(pieces) => {
                    let (src, _) = self.aggregate_addr(arg)?;
                    for piece in pieces {
                        values.push(self.load_piece(src, piece)?.into());
                    }
                }
                Pass::Indirect(_, Indirect::Ebe) => values.push(self.aggregate_addr(arg)?.0.into()),
                Pass::Indirect(layout, kind) => {
                    let align =
                        if matches!(kind, Indirect::ByVal) && self.unit.c_target != CTarget::Wasm {
                            layout.align.max(8)
                        } else {
                            layout.align
                        };
                    let scratch = self.alloca(Layout { align, ..*layout })?;
                    let (src, src_align) = self.aggregate_addr(arg)?;
                    self.copy_nonoverlapping(scratch, align as u32, src, src_align, layout.size)?;
                    values.push(scratch.into());
                }
            }
        }
        if sig.variadic {
            // the extra arguments of a C function: each a whole register or stack slot, or in
            // WebAssembly, where they go through memory, widened as C widens them (to `int`)
            let wasm = self.unit.c_target == CTarget::Wasm;
            let i64_type = if wasm { self.unit.cx.i32_type() } else { self.unit.cx.i64_type() };
            let keep = if wasm { 32 } else { 64 };
            for arg in &args[sig.params.len().min(args.len())..] {
                let value = self.scalar(arg)?;
                let wide: BasicValueEnum<'cx> = if value.is_pointer_value() {
                    value
                } else if value.is_float_value() {
                    let flt = value.into_float_value();
                    if flt.get_type() == self.unit.cx.f32_type() {
                        self.builder.build_float_ext(flt, self.unit.cx.f64_type(), "va.flt")?.into()
                    } else {
                        flt.into()
                    }
                } else {
                    let int = value.into_int_value();
                    if int.get_type().get_bit_width() >= keep {
                        int.into()
                    } else if matches!(self.operand_ty(arg), Ty::Int(i) if i.signed()) {
                        self.builder.build_int_s_extend(int, i64_type, "va.arg")?.into()
                    } else {
                        self.builder.build_int_z_extend(int, i64_type, "va.arg")?.into()
                    }
                };
                values.push(wide.into());
            }
        }
        let call = if let Some(function) = function {
            self.builder.build_direct_call(function, &values, "")?
        } else {
            self.builder.build_indirect_call(
                sig.function_type(self.unit.cx),
                pointer.unwrap(),
                &values,
                "",
            )?
        };
        sig.attributes(self.unit.cx, self.unit.c_target == CTarget::Wasm, |loc, attr| {
            call.add_attribute(loc, attr)
        });
        if diverges {
            for name in ["cold", "noreturn", "nounwind"] {
                let kind = inkwell::attributes::Attribute::get_named_enum_kind_id(name);
                if kind != 0 {
                    call.add_attribute(
                        inkwell::attributes::AttributeLoc::Function,
                        self.unit.cx.create_enum_attribute(kind, 0),
                    );
                }
            }
            return Ok(());
        }
        match &sig.ret {
            Pass::Skip | Pass::Indirect(..) => {
                if let Some((addr, layout)) = result_buffer {
                    self.copy_nonoverlapping(
                        dest,
                        dest_align,
                        addr,
                        layout.align as u32,
                        layout.size,
                    )?;
                }
            }
            Pass::Scalar(..) => {
                let value = self.widen_abi_scalar(call.try_as_basic_value().unwrap_basic())?;
                self.store_aligned(dest, value, dest_align)?;
            }
            Pass::Direct(pieces) => {
                let value = call.try_as_basic_value().unwrap_basic();
                if let [piece] = pieces.as_slice() {
                    self.store_piece(dest, piece, value)?;
                } else {
                    for (index, piece) in pieces.iter().enumerate() {
                        let component = self.builder.build_extract_value(
                            value.into_struct_value(),
                            index as u32,
                            "part",
                        )?;
                        self.store_piece(dest, piece, component)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Whether a basic block immediately diverges or calls a `#[cold]` function.
    fn is_cold_block(&self, block: ebe_mir::BlockIdx) -> bool {
        let Some(b) = self.body.blocks.get(block as usize) else { return false };
        match &b.term {
            Term::Unreachable => true,
            Term::Call { target: None, .. } => true,
            Term::Call { callee: Callee::Fn(id, _), .. } => {
                self.unit.env.fn_sig(*id).is_some_and(|s| s.cold)
            }
            _ => false,
        }
    }

    fn terminator(&mut self, term: &Term, ret: &Pass<'cx>) -> Result<(), LowerError> {
        match term {
            Term::Goto(target) => {
                self.builder.build_unconditional_branch(self.blocks[*target as usize])?;
            }
            Term::Switch { value, cases, default } => {
                let value = self.scalar(value)?.into_int_value();
                let ty = value.get_type();
                let mut seen = std::collections::HashSet::new();
                let mask = u64::MAX >> (64 - ty.get_bit_width());
                let dedup: Vec<(u64, ebe_mir::BlockIdx)> =
                    cases.iter().filter(|(case, _)| seen.insert(*case & mask)).copied().collect();
                let llvm_cases: Vec<_> = dedup
                    .iter()
                    .map(|(case, block)| (ty.const_int(*case, false), self.blocks[*block as usize]))
                    .collect();
                let switch = self.builder.build_switch(
                    value,
                    self.blocks[*default as usize],
                    &llvm_cases,
                )?;
                if let [(_, case_block)] = dedup.as_slice() {
                    let default_cold = self.is_cold_block(*default);
                    let case_cold = self.is_cold_block(*case_block);
                    if default_cold != case_cold {
                        let cx = self.unit.cx;
                        let i32_ty = cx.i32_type();
                        let (dw, cw) = if default_cold { (1, 2000) } else { (2000, 1) };
                        let md = cx.metadata_node(&[
                            cx.metadata_string("branch_weights").into(),
                            i32_ty.const_int(dw, false).into(),
                            i32_ty.const_int(cw, false).into(),
                        ]);
                        let _ = switch.set_metadata(md, cx.get_kind_id("prof"));
                    }
                }
            }
            Term::Return => {
                let addr = self.slots[0];
                let slot_align = self.unit.layouts.of(&self.body.locals[0].ty).align as u32;
                match ret {
                    Pass::Skip => self.builder.build_return(None)?,
                    Pass::Scalar(ty, _, _) => {
                        let storage = self.unit.scalar_type(&self.body.locals[0].ty).unwrap();
                        let value =
                            self.to_abi_scalar(self.load_aligned(storage, addr, slot_align)?, *ty)?;
                        self.builder.build_return(Some(&value))?
                    }
                    Pass::Indirect(layout, _) => {
                        self.copy_nonoverlapping(
                            self.output.unwrap(),
                            layout.align as u32,
                            addr,
                            slot_align,
                            layout.size,
                        )?;
                        self.builder.build_return(None)?
                    }
                    // a C entry returning a struct in registers
                    Pass::Direct(pieces) => {
                        let value = if let [piece] = pieces.as_slice() {
                            self.load_piece(addr, piece)?
                        } else {
                            let types: Vec<_> = pieces.iter().map(|piece| piece.ty).collect();
                            let mut whole = self.unit.cx.struct_type(&types, false).get_undef();
                            for (index, piece) in pieces.iter().enumerate() {
                                let part = self.load_piece(addr, piece)?;
                                whole = self
                                    .builder
                                    .build_insert_value(whole, part, index as u32, "part")?
                                    .into_struct_value();
                            }
                            whole.into()
                        };
                        self.builder.build_return(Some(&value))?
                    }
                };
            }
            Term::Unreachable => self.trap()?,
            Term::Call { callee, args, dest, target } => {
                let written = dest.local;
                let (dest, _, dest_align) = self.place(dest)?;
                self.call(callee, args, dest, dest_align, target.is_none())?;
                if let Some(target) = target {
                    // not before the call: a value passed in memory is read from there
                    let mut moved = Vec::new();
                    if !self.body.only_returns_after(*target) {
                        for arg in args {
                            arg.moved_out(written, &mut |local| moved.push(local));
                        }
                    }
                    for local in moved {
                        self.scrub(local)?;
                    }
                    self.builder.build_unconditional_branch(self.blocks[*target as usize])?;
                } else {
                    self.builder.build_unreachable()?;
                }
            }
            Term::Drop { place, target } => {
                let (addr, ty, _) = self.place(place)?;
                if needs_drop(&ty, self.unit.env) {
                    let (function, _) = self.unit.resolve(&Instance::Glue(Glue::Drop, ty))?;
                    self.builder.build_direct_call(function, &[addr.into()], "")?;
                }
                self.builder.build_unconditional_branch(self.blocks[*target as usize])?;
            }
        }
        Ok(())
    }
}
