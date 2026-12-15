//! LLVM IR signatures for Ebe calls and for the supported C calling conventions.

use ebe_sema::ty::Ty;
use inkwell::AddressSpace;
use inkwell::attributes::{Attribute, AttributeLoc};
use inkwell::context::Context;
use inkwell::types::{BasicMetadataTypeEnum, BasicType, BasicTypeEnum, FunctionType};

use super::Unit;
use crate::Layout;
use crate::cabi::{self, ArgAbi, CTarget, CTy, Leaf, RetAbi};
use crate::layout::Flatten;

#[derive(Clone, Copy)]
pub(super) struct Piece<'cx> {
    pub ty: BasicTypeEnum<'cx>,
    pub offset: u64,
    pub bytes: u64,
    stack_alignment: Option<u64>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct ScalarAttr {
    /// Non-zero byte size guaranteed dereferenceable at this `&T` / `&mut T` parameter.
    pub deref_bytes: u64,
    /// Value is always well-defined (Ebe scalar primitives).
    pub noundef: bool,
}

pub(super) enum Pass<'cx> {
    Skip,
    Scalar(BasicTypeEnum<'cx>, Option<&'static str>, ScalarAttr),
    Direct(Vec<Piece<'cx>>),
    Indirect(Layout, Indirect),
}

#[derive(Clone, Copy)]
pub(super) enum Indirect {
    Ebe,
    Sret,
    ByVal,
    Copy,
}

pub(super) struct Signature<'cx> {
    pub params: Vec<Pass<'cx>>,
    pub ret: Pass<'cx>,
    /// A C function declared with `...`.
    pub variadic: bool,
}

impl<'cx> Signature<'cx> {
    pub fn return_type(&self, cx: &'cx Context) -> Option<BasicTypeEnum<'cx>> {
        match &self.ret {
            Pass::Skip | Pass::Indirect(..) => None,
            Pass::Scalar(ty, _, _) => Some(*ty),
            Pass::Direct(pieces) => Some(if let [piece] = pieces.as_slice() {
                piece.ty
            } else {
                let types: Vec<_> = pieces.iter().map(|piece| piece.ty).collect();
                cx.struct_type(&types, false).into()
            }),
        }
    }

    pub fn function_type(&self, cx: &'cx Context) -> FunctionType<'cx> {
        let ptr = cx.ptr_type(AddressSpace::default());
        let mut params: Vec<BasicMetadataTypeEnum<'cx>> = Vec::new();
        if matches!(self.ret, Pass::Indirect(..)) {
            params.push(ptr.into());
        }
        for pass in &self.params {
            match pass {
                Pass::Skip => {}
                Pass::Scalar(ty, _, _) => params.push((*ty).into()),
                Pass::Direct(pieces) => params.extend(
                    pieces
                        .iter()
                        .map(|piece| BasicMetadataTypeEnum::from(piece.ty)),
                ),
                Pass::Indirect(..) => params.push(ptr.into()),
            }
        }
        match self.return_type(cx) {
            Some(ty) => ty.fn_type(&params, self.variadic),
            None => cx.void_type().fn_type(&params, self.variadic),
        }
    }

    /// ABI attributes must appear on the declaration and on every call site.
    pub fn attributes(&self, cx: &'cx Context, wasm: bool, mut add: impl FnMut(AttributeLoc, Attribute)) {
        let mut index = 0;
        let mut apply = |pass: &Pass<'cx>, loc| match pass {
            Pass::Scalar(_, extension, attr) => {
                if let Some(extension) = extension {
                    add(
                        loc,
                        cx.create_enum_attribute(Attribute::get_named_enum_kind_id(extension), 0),
                    );
                }
                if attr.noundef {
                    add(
                        loc,
                        cx.create_enum_attribute(Attribute::get_named_enum_kind_id("noundef"), 0),
                    );
                }
                if attr.deref_bytes > 0 {
                    add(
                        loc,
                        cx.create_enum_attribute(Attribute::get_named_enum_kind_id("nonnull"), 0),
                    );
                    add(
                        loc,
                        cx.create_enum_attribute(
                            Attribute::get_named_enum_kind_id("dereferenceable"),
                            attr.deref_bytes,
                        ),
                    );
                }
            }
            Pass::Indirect(layout, Indirect::Ebe) => {
                if layout.size > 0 {
                    add(
                        loc,
                        cx.create_enum_attribute(Attribute::get_named_enum_kind_id("nonnull"), 0),
                    );
                    add(
                        loc,
                        cx.create_enum_attribute(
                            Attribute::get_named_enum_kind_id("dereferenceable"),
                            layout.size,
                        ),
                    );
                    if layout.align > 1 {
                        add(
                            loc,
                            cx.create_enum_attribute(
                                Attribute::get_named_enum_kind_id("align"),
                                layout.align,
                            ),
                        );
                    }
                }
            }
            Pass::Indirect(layout, kind @ (Indirect::Sret | Indirect::ByVal)) => {
                let (name, alignment) = match kind {
                    Indirect::Sret => ("sret", layout.align),
                    // WebAssembly's C ABI keeps a copy at its own alignment
                    _ if wasm => ("byval", layout.align),
                    _ => ("byval", layout.align.max(8)),
                };
                // Ebe has already computed the byte layout. The LLVM pointee type supplies
                // the copy size and the explicit attribute supplies the ABI alignment.
                let memory = cx.i8_type().array_type(layout.size as u32);
                add(
                    loc,
                    cx.create_type_attribute(
                        Attribute::get_named_enum_kind_id(name),
                        memory.into(),
                    ),
                );
                add(
                    loc,
                    cx.create_enum_attribute(Attribute::get_named_enum_kind_id("align"), alignment),
                );
                if matches!(kind, Indirect::Sret) {
                    add(
                        loc,
                        cx.create_enum_attribute(Attribute::get_named_enum_kind_id("noalias"), 0),
                    );
                    add(
                        loc,
                        cx.create_enum_attribute(Attribute::get_named_enum_kind_id("nonnull"), 0),
                    );
                    if layout.size > 0 {
                        add(
                            loc,
                            cx.create_enum_attribute(
                                Attribute::get_named_enum_kind_id("dereferenceable"),
                                layout.size,
                            ),
                        );
                    }
                }
            }
            Pass::Direct(pieces) if matches!(loc, AttributeLoc::Param(_)) => {
                for (offset, piece) in pieces.iter().enumerate() {
                    if let (AttributeLoc::Param(index), Some(align)) = (loc, piece.stack_alignment)
                    {
                        add(
                            AttributeLoc::Param(index + offset as u32),
                            cx.create_enum_attribute(
                                Attribute::get_named_enum_kind_id("alignstack"),
                                align,
                            ),
                        );
                    }
                }
            }
            _ => {}
        };
        match self.ret {
            Pass::Indirect(..) => {
                apply(&self.ret, AttributeLoc::Param(index));
                index += 1;
            }
            _ => apply(&self.ret, AttributeLoc::Return),
        }
        for pass in &self.params {
            apply(pass, AttributeLoc::Param(index));
            index += match pass {
                Pass::Skip => 0,
                Pass::Direct(pieces) => pieces.len() as u32,
                _ => 1,
            };
        }
    }
}

impl<'cx> Unit<'cx, '_> {
    fn scalar_pass(&mut self, ty: &Ty, ebe_attrs: bool) -> Option<Pass<'cx>> {
        let scalar = self.scalar_type(ty)?;
        let extension = match (self.c_target, ty) {
            (CTarget::Aarch64, _) => None,
            (_, Ty::Bool) => Some("zeroext"),
            (_, Ty::Int(int)) if int.bits() < 32 => {
                Some(if int.signed() { "signext" } else { "zeroext" })
            }
            _ => None,
        };
        // Keep bools at one byte in memory and use the C ABI representation in
        // signatures so a function pointer can refer to either kind of function.
        let abi_ty = if *ty == Ty::Bool {
            self.cx.bool_type().into()
        } else {
            scalar
        };
        let attr = if ebe_attrs {
            match ty {
                Ty::Ref(inner, _) => ScalarAttr {
                    deref_bytes: self.layouts.of(inner).size,
                    noundef: true,
                },
                Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char => ScalarAttr {
                    deref_bytes: 0,
                    noundef: true,
                },
                _ => ScalarAttr::default(),
            }
        } else {
            ScalarAttr::default()
        };
        Some(Pass::Scalar(abi_ty, extension, attr))
    }

    fn ebe_pass(&mut self, ty: &Ty) -> Pass<'cx> {
        if let Some(scalar) = self.scalar_pass(ty, true) {
            return scalar;
        }
        let layout = self.layouts.of(ty);
        if layout.size == 0 {
            Pass::Skip
        } else {
            Pass::Indirect(layout, Indirect::Ebe)
        }
    }

    fn c_ty(&mut self, ty: &Ty) -> Result<CTy, String> {
        // The SysV classifier only needs the register class for scalar parameters.
        use cranelift_codegen::ir::{AbiParam, types};

        if self.scalar_type(ty).is_some() {
            return Ok(if matches!(ty, Ty::Float(_)) {
                CTy::Float(AbiParam::new(types::F64))
            } else {
                CTy::Int(AbiParam::new(types::I64))
            });
        }
        let layout = self.layouts.of(ty);
        if layout.size == 0 {
            return Ok(CTy::Void);
        }
        // LLVM typed byval/sret attributes below use an array with this byte count.
        if u32::try_from(layout.size).is_err() {
            return Err("C ABI aggregate is too large for LLVM code generation".into());
        }
        self.layouts.flatten(ty).map(CTy::Struct).ok_or_else(|| {
            format!(
                "{} cannot be passed by value to C",
                self.env.display(ty, &[])
            )
        })
    }

    pub fn signature(
        &mut self,
        params: &[Ty],
        ret: &Ty,
        extern_c: bool,
    ) -> Result<Signature<'cx>, String> {
        if !extern_c {
            return Ok(Signature {
                params: params.iter().map(|ty| self.ebe_pass(ty)).collect(),
                ret: self.ebe_pass(ret),
                variadic: false,
            });
        }
        let c_params = params
            .iter()
            .map(|ty| self.c_ty(ty))
            .collect::<Result<Vec<_>, _>>()?;
        let c_ret = self.c_ty(ret)?;
        if self.c_target == CTarget::Wasm {
            let params = params.iter().zip(&c_params).map(|(ty, c)| self.wasm_pass(ty, c, false)).collect();
            let ret = self.wasm_pass(ret, &c_ret, true);
            return Ok(Signature { params, ret, variadic: false });
        }
        if matches!(self.c_target, CTarget::X64SysV | CTarget::X64Win) {
            let sig = cabi::classify(self.c_target, &c_params, &c_ret);
            let params = params
                .iter()
                .zip(sig.args)
                .map(|(ty, arg)| match arg {
                    ArgAbi::Skip => Pass::Skip,
                    ArgAbi::Scalar(_) => self.scalar_pass(ty, false).unwrap(),
                    ArgAbi::Direct { pieces, .. } => self.sysv_pieces(pieces),
                    ArgAbi::StackCopy(_) => Pass::Indirect(self.layouts.of(ty), Indirect::ByVal),
                    // Windows: a pointer to a copy the caller makes, not `byval`.
                    ArgAbi::IndirectCopy => Pass::Indirect(self.layouts.of(ty), Indirect::Copy),
                })
                .collect();
            let ret = match sig.ret {
                RetAbi::Void => Pass::Skip,
                RetAbi::Scalar(_) => self.scalar_pass(ret, false).unwrap(),
                RetAbi::Direct(pieces) => self.sysv_pieces(pieces),
                RetAbi::Sret => Pass::Indirect(self.layouts.of(ret), Indirect::Sret),
            };
            return Ok(Signature { params, ret, variadic: false });
        }
        Ok(Signature {
            params: params
                .iter()
                .zip(&c_params)
                .map(|(ty, c)| self.arm_pass(ty, c, false))
                .collect(),
            ret: self.arm_pass(ret, &c_ret, true),
            variadic: false,
        })
    }

    fn sysv_pieces(&self, pieces: Vec<cabi::Piece>) -> Pass<'cx> {
        use cranelift_codegen::ir::types;

        Pass::Direct(
            pieces
                .into_iter()
                .map(|piece| {
                    let ty = match piece.ty {
                        types::F32 => self.cx.f32_type().into(),
                        types::F64 => self.cx.f64_type().into(),
                        _ => self.int_type(u32::from(piece.bytes) * 8).into(),
                    };
                    Piece {
                        ty,
                        offset: u64::from(piece.offset),
                        bytes: u64::from(piece.bytes),
                        stack_alignment: None,
                    }
                })
                .collect(),
        )
    }

    /// WebAssembly's C ABI, as clang has it: a struct of a single scalar (however deeply
    /// nested) travels as that scalar; any other struct as a pointer to a copy the caller
    /// makes, and comes back through a pointer the caller passes.
    fn wasm_pass(&mut self, ty: &Ty, c: &CTy, ret: bool) -> Pass<'cx> {
        let flat = match c {
            CTy::Void => return Pass::Skip,
            CTy::Int(_) | CTy::Float(_) => return self.scalar_pass(ty, false).unwrap(),
            CTy::Struct(flat) => flat,
        };
        if let [(0, leaf)] = flat.leaves.as_slice()
            && leaf.size() == flat.size
        {
            let scalar: BasicTypeEnum<'cx> = match leaf {
                Leaf::F32 => self.cx.f32_type().into(),
                Leaf::F64 => self.cx.f64_type().into(),
                Leaf::Int(bytes) => self.int_type(u32::from(*bytes) * 8).into(),
            };
            return Pass::Direct(vec![Piece { ty: scalar, offset: 0, bytes: flat.size, stack_alignment: None }]);
        }
        let layout = Layout { size: flat.size, align: flat.align };
        Pass::Indirect(layout, if ret { Indirect::Sret } else { Indirect::ByVal })
    }

    fn arm_pass(&mut self, ty: &Ty, c: &CTy, ret: bool) -> Pass<'cx> {
        let flat = match c {
            CTy::Void => return Pass::Skip,
            CTy::Int(_) | CTy::Float(_) => return self.scalar_pass(ty, false).unwrap(),
            CTy::Struct(flat) => flat,
        };
        let cx = self.cx;
        let hfa = cabi::hfa(flat);
        let coerced = if let Some(leaf) = hfa {
            let float = if leaf == Leaf::F32 {
                cx.f32_type()
            } else {
                cx.f64_type()
            };
            let count = flat.leaves.len();
            if ret {
                cx.struct_type(&vec![float.into(); count], false).into()
            } else {
                float.array_type(count as u32).into()
            }
        } else if flat.size <= 8 {
            let bits = if ret { flat.size as u32 * 8 } else { 64 };
            self.int_type(bits).into()
        } else if flat.size <= 16 {
            // One grouped operand lets LLVM move the entire value to the stack
            // when the remaining argument registers cannot hold it.
            cx.i64_type().array_type(2).into()
        } else {
            let layout = Layout {
                size: flat.size,
                align: flat.align,
            };
            return Pass::Indirect(layout, if ret { Indirect::Sret } else { Indirect::Copy });
        };
        Pass::Direct(vec![Piece {
            ty: coerced,
            offset: 0,
            bytes: flat.size,
            stack_alignment: (!ret && hfa.is_some() && self.c_target == CTarget::Aarch64)
                .then_some(8),
        }])
    }
}
