//! Instruction selection for one concrete MIR body.

use ebe_mir::{
    Body, Callee, Const, Glue, Instance, Operand, Place, Proj, Rvalue, Stmt, Term, needs_drop,
    operand_ty,
};
use ebe_sema::hir::{AtomicOp, BinOp, IntOp, UnOp};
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
use crate::layout::{Layout, ptr_size};
use crate::step_ty;

pub(super) fn lower<'cx>(
    unit: &mut Unit<'cx, '_>,
    function: FunctionValue<'cx>,
    body: &Body,
    sig: &Signature<'cx>,
) -> Result<(), String> {
    let entry = unit.cx.append_basic_block(function, "entry");
    let builder = unit.cx.create_builder();
    builder.position_at_end(entry);
    let blocks = body
        .blocks
        .iter()
        .map(|_| unit.cx.append_basic_block(function, "bb"))
        .collect();
    let symbol = function.get_name().to_string_lossy().into_owned();
    let scope = unit.debug.as_mut().and_then(|debug| debug.function(function, body, &symbol));
    let mut lower = Lower {
        alloca_builder: unit.cx.create_builder(),
        unit,
        builder,
        function,
        entry,
        body,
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
                    self.store(addr, value)?;
                }
                // Ebe's pointer to the value, or (in a C entry) the address of a copy
                Pass::Indirect(layout, Indirect::Ebe | Indirect::ByVal | Indirect::Copy) => {
                    self.copy(
                        addr,
                        params.next().unwrap().into_pointer_value(),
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
                Pass::Indirect(_, Indirect::Sret) => return Err("internal error: a parameter passed as a result".into()),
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
                }
            }
            self.at(block.term_span.0);
            self.terminator(&block.term, &sig.ret)?;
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
        let addr = b.build_array_alloca(
            self.unit.cx.i8_type(),
            self.word(layout.size.max(1)),
            "slot",
        )?;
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
        let value = self.builder.build_load(ty, addr, "load")?;
        // A raw pointer or a projected field can have less alignment than its IR type.
        value
            .as_instruction_value()
            .unwrap()
            .set_alignment(1)
            .map_err(|error| format!("invalid load alignment: {error:?}"))?;
        Ok(value)
    }

    fn store(
        &self,
        addr: PointerValue<'cx>,
        value: impl BasicValue<'cx>,
    ) -> Result<(), LowerError> {
        self.builder
            .build_store(addr, value)?
            .set_alignment(1)
            .map_err(|error| format!("invalid store alignment: {error:?}"))?;
        Ok(())
    }

    fn copy(
        &self,
        dst: PointerValue<'cx>,
        src: PointerValue<'cx>,
        size: u64,
    ) -> Result<(), LowerError> {
        if size > 0 {
            self.builder
                .build_memmove(dst, 1, src, 1, self.word(size))?;
        }
        Ok(())
    }

    fn ptr_offset(
        &self,
        addr: PointerValue<'cx>,
        offset: IntValue<'cx>,
    ) -> Result<PointerValue<'cx>, LowerError> {
        // A byte GEP with no inbounds promise preserves wrapping raw pointer arithmetic.
        Ok(unsafe {
            self.builder
                .build_gep(self.unit.cx.i8_type(), addr, &[offset], "offset")
        }?)
    }

    fn offset(
        &self,
        addr: PointerValue<'cx>,
        offset: u64,
    ) -> Result<PointerValue<'cx>, LowerError> {
        if offset == 0 {
            Ok(addr)
        } else {
            self.ptr_offset(addr, self.word(offset))
        }
    }

    fn ptr_load(&self, addr: PointerValue<'cx>) -> Result<PointerValue<'cx>, LowerError> {
        let ty = self.unit.cx.ptr_type(inkwell::AddressSpace::default());
        Ok(self.load(ty.into(), addr)?.into_pointer_value())
    }

    fn place(&mut self, place: &Place) -> Result<(PointerValue<'cx>, Ty), LowerError> {
        let mut ty = self.body.locals[place.local as usize].ty.clone();
        let mut addr = self.slots[place.local as usize];
        for proj in &place.proj {
            let next_ty = step_ty(&ty, proj, self.unit.env);
            addr = match *proj {
                Proj::Field(field) | Proj::VariantField(_, field) => {
                    let variant = match *proj {
                        Proj::VariantField(variant, _) => Some(variant),
                        _ => None,
                    };
                    let offset = self.unit.layouts.field_offset(&ty, variant, field);
                    self.offset(addr, offset)?
                }
                Proj::Deref => self.ptr_load(addr)?,
                Proj::Index(index) => {
                    let i = self
                        .load(self.unit.word_type().into(), self.slots[index as usize])?
                        .into_int_value();
                    let stride = self.unit.layouts.of(&next_ty).size;
                    let base = if matches!(ty, Ty::Array(..)) {
                        addr
                    } else {
                        self.ptr_load(addr)?
                    };
                    let bytes = self
                        .builder
                        .build_int_mul(i, self.word(stride), "index.bytes")?;
                    self.ptr_offset(base, bytes)?
                }
            };
            ty = next_ty;
        }
        Ok((addr, ty))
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
                let (addr, ty) = self.place(place)?;
                let scalar = self
                    .unit
                    .scalar_type(&ty)
                    .ok_or("expected scalar MIR operand")?;
                self.load(scalar, addr)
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
                Const::Char(value) => cx.i32_type().const_int(u64::from(*value), false).into(),
                Const::Null(_) => cx
                    .ptr_type(inkwell::AddressSpace::default())
                    .const_null()
                    .into(),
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
                Const::ConstData(def) => {
                    let symbol = Instance::ConstData(*def).symbol(self.unit.env);
                    self.unit.static_addr(&symbol).into()
                }
                Const::AppInfo(field) => {
                    let symbol = Instance::AppInfo(*field).symbol(self.unit.env);
                    self.unit.static_addr(&symbol).into()
                }
                Const::Vtable(ty, dynamic) => {
                    let symbol = Instance::Vtable(ty.clone(), dynamic.clone()).symbol(self.unit.env);
                    self.unit.static_addr(&symbol).into()
                }
                Const::StaticBlock(def) => {
                    let symbol = Instance::Static(*def).symbol(self.unit.env);
                    self.unit.static_addr(&symbol).into()
                }
                Const::Closure {
                    def,
                    targs,
                    params,
                    ret,
                } => self.function_ptr(Instance::Closure {
                    def: *def,
                    targs: targs.clone(),
                    params: params.clone(),
                    ret: ret.clone(),
                })?,
                Const::VariantCtor(id, args, variant) => {
                    let inst = ebe_mir::fn_value(Instance::Ctor(*id, args.clone(), *variant), self.unit.env);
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

    fn aggregate_addr(&mut self, operand: &Operand) -> Result<PointerValue<'cx>, LowerError> {
        match operand {
            Operand::Copy(place) | Operand::Move(place) => Ok(self.place(place)?.0),
            Operand::Const(Const::Str(_) | Const::Include { .. }) => {
                let addr = self.alloca(Layout {
                    size: ptr_size() * 2,
                    align: ptr_size(),
                })?;
                let (data, len) = self.const_bytes(operand)?.expect("bytes of a constant");
                self.write_slice(addr, data, self.word(len))?;
                Ok(addr)
            }
            _ => Err("expected aggregate MIR operand".into()),
        }
    }

    /// The address and length of the bytes of a `str` constant or of an included file.
    fn const_bytes(&mut self, operand: &Operand) -> Result<Option<(PointerValue<'cx>, u64)>, LowerError> {
        Ok(match operand {
            Operand::Const(Const::Str(text)) => Some((self.unit.string_data(text.as_bytes()), text.len() as u64)),
            Operand::Const(Const::Include { hash, len, .. }) => Some((self.unit.included_data(hash)?, *len)),
            _ => None,
        })
    }

    fn write_slice(
        &self,
        addr: PointerValue<'cx>,
        data: PointerValue<'cx>,
        len: IntValue<'cx>,
    ) -> Result<(), LowerError> {
        self.store(addr, data)?;
        self.store(self.offset(addr, ptr_size())?, len)
    }

    fn write(&mut self, addr: PointerValue<'cx>, operand: &Operand) -> Result<(), LowerError> {
        let ty = self.operand_ty(operand);
        if self.unit.scalar_type(&ty).is_some() {
            let value = self.scalar(operand)?;
            return self.store(addr, value);
        }
        if let Some((data, len)) = self.const_bytes(operand)? {
            return self.write_slice(addr, data, self.word(len));
        }
        let size = self.unit.layouts.of(&ty).size;
        if size > 0 {
            let src = self.aggregate_addr(operand)?;
            self.copy(addr, src, size)?;
        }
        Ok(())
    }

    fn assign(&mut self, dest: &Place, rvalue: &Rvalue) -> Result<(), LowerError> {
        let (addr, ty) = self.place(dest)?;
        let cx = self.unit.cx;
        match rvalue {
            Rvalue::Use(operand) => self.write(addr, operand),
            Rvalue::Ref(place) => {
                let (pointer, _) = self.place(place)?;
                self.store(addr, pointer)
            }
            Rvalue::BinOp(op, lhs, rhs) => {
                let ty = self.operand_ty(lhs);
                let lhs = self.scalar(lhs)?;
                let rhs = self.scalar(rhs)?;
                let value = self.binop(*op, &ty, lhs, rhs)?;
                self.store(addr, value)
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
                        .build_xor(
                            value.into_int_value(),
                            cx.i8_type().const_int(1, false),
                            "not",
                        )?
                        .into(),
                    (UnOp::Not, _) => b.build_not(value.into_int_value(), "not")?.into(),
                };
                self.store(addr, result)
            }
            Rvalue::Cast(operand, from, to) => {
                let value = self.scalar(operand)?;
                self.store(addr, self.cast(value, from, to)?)
            }
            Rvalue::Aggregate {
                ty,
                variant,
                fields,
            } => {
                if let Some(tag) = variant {
                    self.store(addr, cx.i32_type().const_int(u64::from(*tag), false))?;
                }
                for (index, field) in fields.iter().enumerate() {
                    let offset = self.unit.layouts.field_offset(ty, *variant, index as u32);
                    self.write(self.offset(addr, offset)?, field)?;
                }
                Ok(())
            }
            Rvalue::Array(elems) => {
                let Ty::Array(elem, _) = ty else {
                    return Err("expected array destination".into());
                };
                let stride = self.unit.layouts.of(&elem).size;
                for (index, elem) in elems.iter().enumerate() {
                    self.write(self.offset(addr, stride * index as u64)?, elem)?;
                }
                Ok(())
            }
            Rvalue::Repeat(operand, count) => self.repeat(addr, operand, *count),
            Rvalue::Discriminant(place) => {
                let (src, _) = self.place(place)?;
                self.store(addr, self.load(cx.i32_type().into(), src)?)
            }
            Rvalue::Len(place) => {
                let (src, ty) = self.place(place)?;
                let len = match ty {
                    Ty::Array(_, length) => self.word(length).into(),
                    _ => self.load(self.unit.word_type().into(), self.offset(src, ptr_size())?)?,
                };
                self.store(addr, len)
            }
            Rvalue::DataPtr(operand) => {
                let data = if let Some((data, _)) = self.const_bytes(operand)? {
                    data
                } else {
                    let src = self.aggregate_addr(operand)?;
                    self.ptr_load(src)?
                };
                self.store(addr, data)
            }
            Rvalue::MakeSlice { ptr, len } => {
                let ptr = self.scalar(ptr)?.into_pointer_value();
                let len = self.scalar(len)?.into_int_value();
                self.write_slice(addr, ptr, len)
            }
            Rvalue::PtrOffset { ptr, offset, elem } => {
                let ptr = self.scalar(ptr)?.into_pointer_value();
                let offset = self.scalar(offset)?.into_int_value();
                let stride = self.unit.layouts.of(elem).size;
                let bytes = self
                    .builder
                    .build_int_mul(offset, self.word(stride), "ptr.bytes")?;
                self.store(addr, self.ptr_offset(ptr, bytes)?)
            }
            Rvalue::Atomic { op, ty, ptr, args } => {
                let pointer = self.scalar(ptr)?.into_pointer_value();
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.scalar(arg)?);
                }
                match self.atomic(*op, ty, pointer, &values)? {
                    Some(before) => self.store(addr, before),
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
                self.store(addr, value)
            }
        }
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
        let call = |cx: &Self, name: &str, args: &[BasicMetadataValueEnum<'cx>]| -> Result<BasicValueEnum<'cx>, LowerError> {
            Ok(cx.intrinsic(name, &[ty.into()], args)?.try_as_basic_value().unwrap_basic())
        };
        let i8_ty = self.unit.cx.i8_type();
        let i32_ty = self.unit.cx.i32_type();
        Ok(match op {
            IntOp::AddOverflows | IntOp::SubOverflows | IntOp::MulOverflows => {
                let name = match (op, signed) {
                    (IntOp::AddOverflows, true) => "llvm.sadd.with.overflow",
                    (IntOp::AddOverflows, false) => "llvm.uadd.with.overflow",
                    (IntOp::SubOverflows, true) => "llvm.ssub.with.overflow",
                    (IntOp::SubOverflows, false) => "llvm.usub.with.overflow",
                    (_, true) => "llvm.smul.with.overflow",
                    (_, false) => "llvm.umul.with.overflow",
                };
                let pair = call(self, name, &[a.into(), b.expect("two operands").into()])?.into_struct_value();
                let overflowed = self.builder.build_extract_value(pair, 1, "overflowed")?.into_int_value();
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
                let product = self.builder.build_int_mul(extend(self, a)?, extend(self, b.expect("two operands"))?, "product")?;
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
                    IntOp::LeadingZeros => call(self, "llvm.ctlz", &[a.into(), self.unit.cx.bool_type().const_zero().into()])?,
                    IntOp::TrailingZeros => call(self, "llvm.cttz", &[a.into(), self.unit.cx.bool_type().const_zero().into()])?,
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
                if bits == 8 { a.into() } else { call(self, "llvm.bswap", &[a.into()])? }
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
                let pair = b.build_cmpxchg(
                    pointer,
                    as_int(values[0])?,
                    as_int(values[1])?,
                    ORDER,
                    ORDER,
                )?;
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
        operand: &Operand,
        count: u64,
    ) -> Result<(), LowerError> {
        let size = self.unit.layouts.of(&self.operand_ty(operand)).size;
        if size == 0 || count == 0 {
            return Ok(());
        }
        self.write(addr, operand)?;
        if count == 1 {
            return Ok(());
        }
        let head = self.builder.get_insert_block().unwrap();
        let loop_block = self.unit.cx.append_basic_block(self.function, "repeat");
        let done = self
            .unit
            .cx
            .append_basic_block(self.function, "repeat.done");
        let b = &self.builder;
        b.build_unconditional_branch(loop_block)?;
        b.position_at_end(loop_block);
        let phi = b.build_phi(self.unit.word_type(), "index")?;
        phi.add_incoming(&[(&self.word(1), head)]);
        let index = phi.as_basic_value().into_int_value();
        let bytes = b.build_int_mul(index, self.word(size), "repeat.bytes")?;
        self.copy(self.ptr_offset(addr, bytes)?, addr, size)?;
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
        let target = self
            .unit
            .scalar_type(to)
            .ok_or("expected scalar cast target")?;
        if from == to {
            return Ok(value);
        }
        let b = &self.builder;
        let signed = matches!(from, Ty::Int(int) if int.signed());
        Ok(match (value, target) {
            (BasicValueEnum::IntValue(v), BasicTypeEnum::IntType(target)) => b
                .build_int_cast_sign_flag(v, target, signed, "cast")?
                .into(),
            (BasicValueEnum::PointerValue(v), BasicTypeEnum::IntType(target)) => {
                b.build_ptr_to_int(v, target, "cast")?.into()
            }
            (BasicValueEnum::IntValue(v), BasicTypeEnum::PointerType(target)) => {
                // Extend signed integers before inttoptr, which would otherwise zero-extend.
                let v =
                    b.build_int_cast_sign_flag(v, self.unit.word_type(), signed, "address")?;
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
        Ok(self
            .builder
            .build_int_z_extend(value, self.unit.cx.i8_type(), "bool")?
            .into())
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
                BinOp::Rem => {
                    // Match Cranelift's a - trunc(a / b) * b, including non-finite operands.
                    let quotient = b.build_float_div(lhs, rhs, "quotient")?;
                    let truncated = self
                        .intrinsic("llvm.trunc", &[lhs.get_type().into()], &[quotient.into()])?
                        .try_as_basic_value()
                        .unwrap_basic()
                        .into_float_value();
                    let multiple = b.build_float_mul(truncated, rhs, "multiple")?;
                    return Ok(b.build_float_sub(lhs, multiple, "rem")?.into());
                }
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
        let scratch = self.alloca(Layout {
            size: width,
            align: 8,
        })?;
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
        let scratch = self.alloca(Layout {
            size: width,
            align: 8,
        })?;
        self.store(scratch, value)?;
        self.copy(dst, scratch, piece.bytes)
    }

    fn call(
        &mut self,
        callee: &Callee,
        args: &[Operand],
        dest: PointerValue<'cx>,
    ) -> Result<(), LowerError> {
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
            Callee::Ptr(operand) | Callee::Value(operand) => {
                let Ty::FnPtr(params, ret) = self.operand_ty(operand) else {
                    return Err("indirect call requires a function pointer".into());
                };
                // a pointer of a C-shaped type the program holds is called the C way
                let extern_c = matches!(callee, Callee::Value(_))
                    && ebe_sema::scope::c_shaped(self.unit.env, &params, &ret);
                let pointer = self.scalar(operand)?.into_pointer_value();
                (
                    None,
                    Some(pointer),
                    self.unit.signature(&params, &ret, extern_c)?,
                )
            }
        };
        let mut values = Vec::new();
        let result_buffer = match sig.ret {
            // sret has an alignment requirement even when the MIR destination is a raw
            // address. A fresh slot also keeps the return buffer separate from arguments.
            Pass::Indirect(layout, Indirect::Sret) => Some((self.alloca(layout)?, layout.size)),
            _ => None,
        };
        if matches!(sig.ret, Pass::Indirect(..)) {
            values.push(result_buffer.map_or(dest, |(addr, _)| addr).into());
        }
        for (arg, pass) in args.iter().zip(&sig.params) {
            match pass {
                Pass::Skip => {}
                Pass::Scalar(ty, _) => {
                    let value = self.scalar(arg)?;
                    values.push(self.to_abi_scalar(value, *ty)?.into());
                }
                Pass::Direct(pieces) => {
                    let src = self.aggregate_addr(arg)?;
                    for piece in pieces {
                        values.push(self.load_piece(src, piece)?.into());
                    }
                }
                Pass::Indirect(_, Indirect::Ebe) => values.push(self.aggregate_addr(arg)?.into()),
                Pass::Indirect(layout, kind) => {
                    let align = if matches!(kind, Indirect::ByVal) && self.unit.c_target != CTarget::Wasm {
                        layout.align.max(8)
                    } else {
                        layout.align
                    };
                    let scratch = self.alloca(Layout { align, ..*layout })?;
                    let src = self.aggregate_addr(arg)?;
                    self.copy(scratch, src, layout.size)?;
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
        sig.attributes(self.unit.cx, self.unit.c_target == CTarget::Wasm, |loc, attr| call.add_attribute(loc, attr));
        match &sig.ret {
            Pass::Skip | Pass::Indirect(..) => {
                if let Some((addr, size)) = result_buffer {
                    self.copy(dest, addr, size)?;
                }
            }
            Pass::Scalar(..) => {
                let value = self.widen_abi_scalar(call.try_as_basic_value().unwrap_basic())?;
                self.store(dest, value)?;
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

    fn terminator(&mut self, term: &Term, ret: &Pass<'cx>) -> Result<(), LowerError> {
        match term {
            Term::Goto(target) => {
                self.builder
                    .build_unconditional_branch(self.blocks[*target as usize])?;
            }
            Term::Switch {
                value,
                cases,
                default,
            } => {
                let value = self.scalar(value)?.into_int_value();
                let ty = value.get_type();
                let mut seen = std::collections::HashSet::new();
                let mask = u64::MAX >> (64 - ty.get_bit_width());
                let cases: Vec<_> = cases
                    .iter()
                    .filter(|(case, _)| seen.insert(*case & mask))
                    .map(|(case, block)| (ty.const_int(*case, false), self.blocks[*block as usize]))
                    .collect();
                self.builder
                    .build_switch(value, self.blocks[*default as usize], &cases)?;
            }
            Term::Return => {
                let addr = self.slots[0];
                match ret {
                    Pass::Skip => self.builder.build_return(None)?,
                    Pass::Scalar(ty, _) => {
                        let storage = self.unit.scalar_type(&self.body.locals[0].ty).unwrap();
                        let value = self.to_abi_scalar(self.load(storage, addr)?, *ty)?;
                        self.builder.build_return(Some(&value))?
                    }
                    Pass::Indirect(layout, _) => {
                        self.copy(self.output.unwrap(), addr, layout.size)?;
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
            Term::Call {
                callee,
                args,
                dest,
                target,
            } => {
                let (dest, _) = self.place(dest)?;
                self.call(callee, args, dest)?;
                if let Some(target) = target {
                    self.builder
                        .build_unconditional_branch(self.blocks[*target as usize])?;
                } else {
                    self.trap()?;
                }
            }
            Term::Drop { place, target } => {
                let (addr, ty) = self.place(place)?;
                if needs_drop(&ty, self.unit.env) {
                    let (function, _) = self.unit.resolve(&Instance::Glue(Glue::Drop, ty))?;
                    self.builder
                        .build_direct_call(function, &[addr.into()], "")?;
                }
                self.builder
                    .build_unconditional_branch(self.blocks[*target as usize])?;
            }
        }
        Ok(())
    }
}
