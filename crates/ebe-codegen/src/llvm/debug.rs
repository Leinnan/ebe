//! Debug information through LLVM's `DIBuilder`: what `crate::debug` writes for Cranelift,
//! a subprogram for each function with a location for each statement, and its named locals
//! with their types.

use std::collections::{HashMap, HashSet};

use ebe_mir::{Body, Lines};
use ebe_sema::scope::AdtKind;
use ebe_sema::ty::{FloatTy, Ty};
use inkwell::AddressSpace;
use inkwell::basic_block::BasicBlock;
use inkwell::context::Context;
use inkwell::debug_info::{
    AsDIScope, DICompileUnit, DIFile, DIFlags, DIFlagsConstants, DIScope, DISubprogram, DIType,
    DWARFEmissionKind, DWARFSourceLanguage, DebugInfoBuilder,
};
use inkwell::module::{FlagBehavior, Module};
use inkwell::values::{FunctionValue, PointerValue};

use crate::debug::SourcePaths;
use crate::layout::{Layouts, TAG_SIZE, ptr_size};

const DW_ATE_BOOLEAN: u32 = 0x02;
const DW_ATE_FLOAT: u32 = 0x04;
const DW_ATE_SIGNED: u32 = 0x05;
const DW_ATE_UNSIGNED: u32 = 0x07;
const DW_ATE_UTF: u32 = 0x10;

/// The debug information of one LLVM module.
pub(super) struct Debug<'cx> {
    pub builder: DebugInfoBuilder<'cx>,
    unit: DICompileUnit<'cx>,
    paths: SourcePaths,
    files: HashMap<String, DIFile<'cx>>,
    types: HashMap<Ty, Option<DIType<'cx>>>,
    /// The types being described, which a pointer in one of them may lead back to.
    describing: HashSet<Ty>,
}

/// The function being lowered, as the debug information knows it.
#[derive(Clone, Copy)]
pub(super) struct Scope<'cx> {
    pub subprogram: DISubprogram<'cx>,
    pub file: DIFile<'cx>,
}

impl<'cx> Debug<'cx> {
    pub fn new(
        cx: &'cx Context,
        module: &Module<'cx>,
        name: &str,
        paths: &SourcePaths,
        optimized: bool,
    ) -> Debug<'cx> {
        let root = paths.package_dir(name).to_string_lossy();
        let (builder, unit) = module.create_debug_info_builder(
            true,
            DWARFSourceLanguage::C99,
            name,
            &root,
            concat!("ebe ", env!("CARGO_PKG_VERSION")),
            optimized,
            "",
            0,
            "",
            DWARFEmissionKind::Full,
            0,
            false,
            false,
            "",
            "",
        );
        let i32_type = cx.i32_type();
        module.add_basic_value_flag(
            "Debug Info Version",
            FlagBehavior::Warning,
            i32_type.const_int(3, false),
        );
        module.add_basic_value_flag(
            "Dwarf Version",
            FlagBehavior::Warning,
            i32_type.const_int(4, false),
        );
        Debug {
            builder,
            unit,
            paths: paths.clone(),
            files: HashMap::new(),
            types: HashMap::new(),
            describing: HashSet::new(),
        }
    }

    fn file(&mut self, logical: &str) -> DIFile<'cx> {
        if let Some(file) = self.files.get(logical) {
            return *file;
        }
        let path = self.paths.resolve(logical);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let dir = path.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
        let file = self.builder.create_file(&name, &dir);
        self.files.insert(logical.to_string(), file);
        file
    }

    /// Describe a function, or nothing for one the compiler made, which no file holds.
    pub fn function(
        &mut self,
        function: FunctionValue<'cx>,
        body: &Body,
        symbol: &str,
    ) -> Option<Scope<'cx>> {
        if body.lines.starts.is_empty() {
            return None;
        }
        let file = self.file(&body.lines.file);
        let line = body.lines.line_of(body.span.0);
        let ty = self.builder.create_subroutine_type(file, None, &[], DIFlags::ZERO);
        let subprogram = self.builder.create_function(
            self.unit.as_debug_info_scope(),
            &body.name,
            Some(symbol),
            file,
            line,
            ty,
            false,
            true,
            line,
            DIFlags::ZERO,
            false,
        );
        function.set_subprogram(subprogram);
        Some(Scope { subprogram, file })
    }

    /// Say where the named locals of `body` live, in `slots`.
    #[allow(clippy::too_many_arguments)]
    pub fn locals(
        &mut self,
        cx: &'cx Context,
        layouts: &mut Layouts,
        env: &ebe_sema::scope::Env,
        scope: Scope<'cx>,
        body: &Body,
        slots: &[PointerValue<'cx>],
        entry: BasicBlock<'cx>,
    ) {
        for (i, local) in body.locals.iter().enumerate() {
            let (Some(name), Some(slot)) = (&local.name, slots.get(i)) else { continue };
            if name.starts_with('_') || layouts.of(&local.ty).size == 0 {
                continue;
            }
            let Some(ty) = self.ty(layouts, env, &local.ty) else { continue };
            let line = body.lines.line_of(local.span.0);
            let parent = scope.subprogram.as_debug_info_scope();
            let var = if i >= 1 && i <= body.arg_count as usize {
                self.builder.create_parameter_variable(
                    parent,
                    name,
                    i as u32,
                    scope.file,
                    line,
                    ty,
                    true,
                    DIFlags::ZERO,
                )
            } else {
                self.builder.create_auto_variable(
                    parent,
                    name,
                    scope.file,
                    line,
                    ty,
                    true,
                    DIFlags::ZERO,
                    0,
                )
            };
            let at = self.builder.create_debug_location(cx, line, 0, parent, None);
            let expr = self.builder.create_expression(Vec::new());
            // inkwell's `insert_declare_at_end` takes what LLVM gives back for an instruction,
            // which since LLVM 19 it is not: a record of where the variable is
            // SAFETY: every reference is to something of this module, alive while it is
            unsafe {
                llvm_sys::debuginfo::LLVMDIBuilderInsertDeclareRecordAtEnd(
                    self.builder.as_mut_ptr(),
                    inkwell::values::AsValueRef::as_value_ref(slot),
                    var.as_mut_ptr(),
                    expr.as_mut_ptr(),
                    at.as_mut_ptr(),
                    entry.as_mut_ptr(),
                );
            }
        }
    }

    /// Where a statement is.
    pub fn location(
        &self,
        cx: &'cx Context,
        scope: Scope<'cx>,
        lines: &Lines,
        offset: u32,
    ) -> inkwell::debug_info::DILocation<'cx> {
        let line = lines.line_of(offset);
        self.builder.create_debug_location(
            cx,
            line,
            0,
            scope.subprogram.as_debug_info_scope(),
            None,
        )
    }

    fn scope(&self) -> DIScope<'cx> {
        self.unit.as_debug_info_scope()
    }

    fn base(&self, name: &str, bits: u64, encoding: u32) -> Option<DIType<'cx>> {
        self.builder
            .create_basic_type(name, bits, encoding, DIFlags::ZERO)
            .ok()
            .map(|t| t.as_type())
    }

    fn member(&self, name: &str, ty: DIType<'cx>, bits: u64, offset: u64) -> DIType<'cx> {
        let file = self.unit.get_file();
        self.builder
            .create_member_type(self.scope(), name, file, 0, bits, 0, offset * 8, DIFlags::ZERO, ty)
            .as_type()
    }

    fn structure(&self, name: &str, size: u64, members: &[DIType<'cx>]) -> DIType<'cx> {
        let file = self.unit.get_file();
        self.builder
            .create_struct_type(
                self.scope(),
                name,
                file,
                0,
                size * 8,
                0,
                DIFlags::ZERO,
                None,
                members,
                0,
                None,
                name,
            )
            .as_type()
    }

    fn pointer(&self, to: Option<DIType<'cx>>) -> Option<DIType<'cx>> {
        let to = match to {
            Some(to) => to,
            None => self.base("u8", 8, DW_ATE_UNSIGNED)?,
        };
        Some(
            self.builder
                .create_pointer_type("", to, ptr_size() * 8, 0, AddressSpace::default())
                .as_type(),
        )
    }

    /// The description of a type, or `None` for one with nothing to show.
    fn ty(
        &mut self,
        layouts: &mut Layouts,
        env: &ebe_sema::scope::Env,
        ty: &Ty,
    ) -> Option<DIType<'cx>> {
        if let Some(found) = self.types.get(ty) {
            return *found;
        }
        // a type reached again through a pointer in it is pointed at without its fields
        if !self.describing.insert(ty.clone()) {
            return None;
        }
        let layout = layouts.of(ty);
        let name = env.display(ty, &[]);
        let bits = layout.size * 8;
        let described = match ty {
            Ty::Int(int) => {
                self.base(&name, bits, if int.signed() { DW_ATE_SIGNED } else { DW_ATE_UNSIGNED })
            }
            Ty::Bool => self.base(&name, 8, DW_ATE_BOOLEAN),
            Ty::Char => self.base(&name, 32, DW_ATE_UTF),
            Ty::Float(FloatTy::F32 | FloatTy::F64) => self.base(&name, bits, DW_ATE_FLOAT),
            _ if ty.is_fat_pointer() => {
                let raw = self.pointer(None)?;
                let members = [
                    self.member("data", raw, ptr_size() * 8, 0),
                    self.member("vtable", raw, ptr_size() * 8, ptr_size()),
                ];
                Some(self.structure(&name, layout.size, &members))
            }
            Ty::Ref(inner, _) | Ty::Ptr(inner) => {
                let to = self.ty(layouts, env, inner);
                self.pointer(to)
            }
            Ty::FnPtr(..) => self.pointer(None),
            Ty::Str | Ty::Slice(..) => {
                let elem = match ty {
                    Ty::Slice(elem, _) => (**elem).clone(),
                    _ => Ty::U8,
                };
                let elem = self.ty(layouts, env, &elem);
                let ptr = self.pointer(elem)?;
                let len = self.ty(layouts, env, &Ty::USIZE)?;
                let members = [
                    self.member("ptr", ptr, ptr_size() * 8, 0),
                    self.member("len", len, ptr_size() * 8, ptr_size()),
                ];
                Some(self.structure(&name, layout.size, &members))
            }
            Ty::Array(elem, n) => {
                let elem = self.ty(layouts, env, elem)?;
                // one dimension, of `n` elements
                #[allow(clippy::single_range_in_vec_init)]
                let dimensions = [0..*n as i64];
                Some(self.builder.create_array_type(elem, bits, 0, &dimensions).as_type())
            }
            Ty::Adt(adt, targs) => {
                let def = env.adt(*adt)?.clone();
                let offsets = layouts.adt(ty).offsets.clone();
                let field_members = |this: &mut Self,
                                     layouts: &mut Layouts,
                                     fields: &[ebe_sema::scope::FieldDef],
                                     offsets: &[u64]| {
                    let mut members = Vec::new();
                    for (i, field) in fields.iter().enumerate() {
                        let field_ty = field.ty.subst(targs);
                        let size = layouts.of(&field_ty).size;
                        if let Some(t) = this.ty(layouts, env, &field_ty) {
                            members.push(this.member(
                                &field.name,
                                t,
                                size * 8,
                                offsets.get(i).copied().unwrap_or(0),
                            ));
                        }
                    }
                    members
                };
                match &def.kind {
                    AdtKind::Struct(fields) => {
                        let members = field_members(self, layouts, fields, &offsets[0]);
                        Some(self.structure(&name, layout.size, &members))
                    }
                    AdtKind::Enum(variants)
                        if variants.len() > 1 && variants.iter().all(|v| v.fields.is_empty()) =>
                    {
                        let tag = self.base("u32", 32, DW_ATE_UNSIGNED)?;
                        let enumerators: Vec<_> = variants
                            .iter()
                            .enumerate()
                            .map(|(i, v)| self.builder.create_enumerator(&v.name, i as i64, true))
                            .collect();
                        let file = self.unit.get_file();
                        Some(
                            self.builder
                                .create_enumeration_type(
                                    self.scope(),
                                    &name,
                                    file,
                                    0,
                                    TAG_SIZE * 8,
                                    0,
                                    &enumerators,
                                    tag,
                                )
                                .as_type(),
                        )
                    }
                    AdtKind::Enum(variants) => {
                        let mut members = Vec::new();
                        if variants.len() > 1 {
                            let tag = self.base("u32", 32, DW_ATE_UNSIGNED)?;
                            members.push(self.member("tag", tag, 32, 0));
                        }
                        for (index, variant) in variants.iter().enumerate() {
                            let inner = field_members(
                                self,
                                layouts,
                                &variant.fields,
                                offsets.get(index).map_or(&[][..], |o| &o[..]),
                            );
                            let inner = self.structure(
                                &format!("{name}::{}", variant.name),
                                layout.size,
                                &inner,
                            );
                            members.push(self.member(&variant.name, inner, layout.size * 8, 0));
                        }
                        Some(self.structure(&name, layout.size, &members))
                    }
                }
            }
            _ => None,
        };
        self.describing.remove(ty);
        self.types.insert(ty.clone(), described);
        described
    }
}
