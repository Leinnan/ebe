//! Lower one concrete MIR unit to a verified LLVM module and emit a native object.

mod abi;
mod debug;
mod function;

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::Once;

use ebe_mir::{GlueLang, Instance, Static};
use ebe_sema::scope::Env;
use ebe_sema::ty::{FloatTy, Ty};
use inkwell::context::Context;
use inkwell::module::{Linkage, Module};
use inkwell::passes::PassBuilderOptions;
use inkwell::targets::{
    CodeModel, FileType, InitializationConfig, RelocMode, Target, TargetData, TargetTriple,
};
use inkwell::types::{BasicTypeEnum, IntType, StructType};
use inkwell::values::{BasicValueEnum, FunctionValue, PointerValue, StructValue, UnnamedAddress};
use inkwell::{AddressSpace, OptimizationLevel};

use crate::cabi::CTarget;
use crate::data::{self, Blob, Flat, Target as DataTarget};
use crate::layout::ptr_size;
use crate::{BuildProfile, Layouts, UnitFn, body_sig};
use abi::Signature;

/// The triple and C convention of the target this process builds for.
fn target() -> Result<(TargetTriple, CTarget), String> {
    match ebe_sema::target::current() {
        ebe_sema::target::Target::Wasm32Emscripten => {
            Ok((TargetTriple::create("wasm32-unknown-emscripten"), CTarget::Wasm))
        }
        ebe_sema::target::Target::Host => host_target(),
    }
}

fn host_target() -> Result<(TargetTriple, CTarget), String> {
    // The LLVM build's default architecture can differ from the compiler's under Rosetta.
    let (arch, abi) = match (std::env::consts::ARCH, std::env::consts::OS) {
        ("aarch64", "macos") => ("aarch64", CTarget::Aarch64Apple),
        ("aarch64", "linux") => ("aarch64", CTarget::Aarch64),
        ("x86_64", "macos" | "linux") => ("x86_64", CTarget::X64SysV),
        ("x86_64", "windows") => ("x86_64", CTarget::X64Win),
        (arch, os) => return Err(format!("LLVM code generation does not support {arch}-{os}")),
    };
    let triple = if cfg!(target_os = "macos") {
        let minimum = if arch == "aarch64" { "11.0" } else { "10.15" };
        let version = std::env::var("MACOSX_DEPLOYMENT_TARGET").unwrap_or_else(|_| minimum.into());
        if version.is_empty()
            || version.split('.').count() > 3
            || version.split('.').any(|part| part.parse::<u32>().is_err())
        {
            return Err(format!("invalid MACOSX_DEPLOYMENT_TARGET: {version}"));
        }
        format!("{arch}-apple-macosx{version}")
    } else if cfg!(windows) {
        format!("{arch}-pc-windows-msvc")
    } else {
        let libc = if cfg!(target_env = "musl") {
            "musl"
        } else {
            "gnu"
        };
        format!("{arch}-unknown-linux-{libc}")
    };
    Ok((TargetTriple::create(&triple), abi))
}

pub(super) fn target_identity() -> Result<String, String> {
    let (triple, _) = target()?;
    let (mut major, mut minor, mut patch) = (0, 0, 0);
    // LLVMGetVersion writes to these three live output pointers.
    unsafe { inkwell::llvm_sys::core::LLVMGetVersion(&mut major, &mut minor, &mut patch) };
    Ok(format!(
        "{} LLVM {major}.{minor}.{patch} generic {}",
        triple.as_str().to_string_lossy(),
        if ebe_sema::target::current().is_wasm() { "static" } else { "pic" }
    ))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compile(
    profile: BuildProfile,
    name: &str,
    fns: &[UnitFn],
    statics: &[Static],
    env: &Env,
    lang: &GlueLang,
    paths: Option<&crate::debug::SourcePaths>,
    included: &dyn crate::Included,
) -> Result<Vec<u8>, String> {
    emit_object(profile, name, fns, statics, env, lang, paths, included)
        .map_err(|error| format!("LLVM code generation failed for {name}: {error}"))
}

#[allow(clippy::too_many_arguments)]
fn emit_object(
    profile: BuildProfile,
    name: &str,
    fns: &[UnitFn],
    statics: &[Static],
    env: &Env,
    lang: &GlueLang,
    paths: Option<&crate::debug::SourcePaths>,
    included: &dyn crate::Included,
) -> Result<Vec<u8>, String> {
    static INITIALIZE: Once = Once::new();
    INITIALIZE.call_once(|| {
        let config = InitializationConfig {
            asm_parser: false,
            disassembler: false,
            ..InitializationConfig::default()
        };
        if ebe_sema::target::current().is_wasm() {
            Target::initialize_webassembly(&config);
        } else if cfg!(target_arch = "aarch64") {
            Target::initialize_aarch64(&config);
        } else if cfg!(target_arch = "x86_64") {
            Target::initialize_x86(&config);
        }
    });

    let (triple, c_target) = target()?;
    // WebAssembly is linked statically by Emscripten's wasm-ld
    let reloc = if c_target == CTarget::Wasm { RelocMode::Static } else { RelocMode::PIC };
    let target = Target::from_triple(&triple).map_err(|error| error.to_string())?;
    let opt = match profile {
        BuildProfile::Dev => OptimizationLevel::None,
        BuildProfile::Release => OptimizationLevel::Aggressive,
    };
    let machine = target
        .create_target_machine(
            &triple,
            "generic",
            "",
            opt,
            reloc,
            CodeModel::Default,
        )
        .ok_or("could not create LLVM target machine")?;
    let cx = Context::create();
    let module = cx.create_module(name);
    let data = machine.get_target_data();
    module.set_triple(&triple);
    module.set_data_layout(&data.get_data_layout());
    // no debug information in WebAssembly, which the browser's own tools look into
    let debug = paths
        .filter(|_| c_target != CTarget::Wasm)
        .map(|paths| debug::Debug::new(&cx, &module, name, paths, profile == BuildProfile::Release));
    let mut unit = Unit {
        cx: &cx,
        module,
        env,
        lang,
        layouts: Layouts::new(env),
        data,
        c_target,
        strings: HashMap::new(),
        included,
        included_data: HashMap::new(),
        debug,
    };
    for f in fns {
        let (params, ret) = body_sig(f.body);
        let sig = unit.signature(&params, &ret, f.body.c_abi)?;
        unit.declare(f.symbol, &sig)?;
    }
    // Every static of this unit gets its global before anything refers to one: a reference
    // to a name that does not exist yet declares it as external data of another shape.
    let mut flats = Vec::new();
    for data in statics {
        let flat = data::flatten(&mut unit.layouts, env, &data.ty, &data.value)?;
        let global = unit.module.add_global(unit.blob_type(&flat.root), None, &data.symbol);
        // The address is the identity of what the static describes: it must stay one
        // object with one address, so it is never `unnamed_addr`.
        global.set_constant(!ebe_mir::is_writable_symbol(&data.symbol));
        global.set_linkage(Linkage::External);
        global.set_unnamed_address(UnnamedAddress::None);
        global.set_alignment(flat.root.align.max(1) as u32);
        flats.push((global, flat));
    }
    for (global, flat) in &flats {
        let root = unit.flat_value(flat)?;
        global.set_initializer(&root);
    }
    for f in fns {
        let (params, ret) = body_sig(f.body);
        let sig = unit.signature(&params, &ret, f.body.c_abi)?;
        let function = unit
            .module
            .get_function(f.symbol)
            .ok_or("missing function declaration")?;
        function::lower(&mut unit, function, f.body, &sig)
            .map_err(|error| format!("{}: {error}", f.body.name))?;
    }
    if let Some(debug) = &unit.debug {
        debug.builder.finalize();
    }
    let verify = crate::verify_ir();
    if verify {
        unit.module.verify().map_err(|error| error.to_string())?;
    }
    if profile == BuildProfile::Release {
        unit.module
            .run_passes("default<O3>", &machine, PassBuilderOptions::create())
            .map_err(|error| error.to_string())?;
        if verify {
            unit.module.verify().map_err(|error| error.to_string())?;
        }
    }
    let object = machine
        .write_to_memory_buffer(&unit.module, FileType::Object)
        .map(|buffer| buffer.as_slice().to_vec())
        .map_err(|error| error.to_string())?;
    Ok(if c_target == CTarget::Wasm { wasm_sections_only(object) } else { object })
}

/// A WebAssembly object without what follows its last section. The buffer LLVM hands back
/// can end in a NUL byte, which Mach-O and ELF readers ignore but a WebAssembly reader takes
/// for the start of another section.
fn wasm_sections_only(mut object: Vec<u8>) -> Vec<u8> {
    fn uleb(bytes: &[u8], at: &mut usize) -> Option<usize> {
        let (mut value, mut shift) = (0usize, 0);
        loop {
            let byte = *bytes.get(*at)?;
            *at += 1;
            value |= ((byte & 0x7f) as usize) << shift;
            if byte < 0x80 {
                return Some(value);
            }
            shift += 7;
        }
    }
    // the magic number and the version, then sections of an id, a size and the contents
    let mut end = 8;
    let mut at = 8;
    while at < object.len() {
        at += 1;
        let Some(size) = uleb(&object, &mut at) else { break };
        if at + size > object.len() {
            break;
        }
        at += size;
        end = at;
    }
    object.truncate(end);
    object
}

struct Unit<'cx, 'env> {
    cx: &'cx Context,
    module: Module<'cx>,
    env: &'env Env,
    lang: &'env GlueLang,
    layouts: Layouts<'env>,
    data: TargetData,
    c_target: CTarget,
    strings: HashMap<Vec<u8>, PointerValue<'cx>>,
    /// The files included with `include_str` and `include_bytes`, by the hash of their
    /// contents, and the globals they became.
    included: &'env dyn crate::Included,
    included_data: HashMap<[u8; 32], PointerValue<'cx>>,
    /// The debug information, when it is written.
    debug: Option<debug::Debug<'cx>>,
}

impl<'cx> Unit<'cx, '_> {
    /// The integer as wide as a pointer: what `usize` is and addresses are computed in.
    fn word_type(&self) -> IntType<'cx> {
        self.int_type(ptr_size() as u32 * 8)
    }

    fn int_type(&self, bits: u32) -> IntType<'cx> {
        self.cx
            .custom_width_int_type(NonZeroU32::new(bits).unwrap())
            .unwrap()
    }

    fn scalar_type(&self, ty: &Ty) -> Option<BasicTypeEnum<'cx>> {
        let cx = self.cx;
        Some(match ty {
            Ty::Int(int) => self.int_type(int.bits()).into(),
            Ty::Float(FloatTy::F32) => cx.f32_type().into(),
            Ty::Float(FloatTy::F64) => cx.f64_type().into(),
            Ty::Bool => cx.i8_type().into(),
            Ty::Char => cx.i32_type().into(),
            // a pointer to a `dyn` value is two words, handled like a `[T]`
            _ if ty.is_fat_pointer() => return None,
            Ty::Ref(..) | Ty::Ptr(_) | Ty::FnPtr(..) => cx.ptr_type(AddressSpace::default()).into(),
            _ => return None,
        })
    }

    fn declare(&self, name: &str, sig: &Signature<'cx>) -> Result<FunctionValue<'cx>, String> {
        let ty = sig.function_type(self.cx);
        if let Some(function) = self.module.get_function(name) {
            if function.get_type() != ty {
                return Err(format!("conflicting declarations of {name}"));
            }
            return Ok(function);
        }
        let function = self.module.add_function(name, ty, None);
        sig.attributes(self.cx, self.c_target == CTarget::Wasm, |loc, attr| function.add_attribute(loc, attr));
        // Windows commits stack pages one at a time behind a guard page; large frames must
        // touch each page on the way down. Only definitions are affected.
        if cfg!(windows) {
            let probe = self.cx.create_string_attribute("probe-stack", "inline-asm");
            function.add_attribute(inkwell::attributes::AttributeLoc::Function, probe);
        }
        // a frame pointer and unwind tables in every function, so that a backtrace can walk
        // the stack, as through the code Cranelift makes
        if self.c_target != CTarget::Wasm {
            let frame_pointer = self.cx.create_string_attribute("frame-pointer", "all");
            function.add_attribute(inkwell::attributes::AttributeLoc::Function, frame_pointer);
            let uwtable = self
                .cx
                .create_enum_attribute(inkwell::attributes::Attribute::get_named_enum_kind_id("uwtable"), 2);
            function.add_attribute(inkwell::attributes::AttributeLoc::Function, uwtable);
        }
        Ok(function)
    }

    fn resolve(&mut self, inst: &Instance) -> Result<(FunctionValue<'cx>, Signature<'cx>), String> {
        let (params, ret) = inst.signature(self.env, self.lang);
        let extern_c = matches!(inst, Instance::CEntry(_))
            || matches!(inst, Instance::Fn(id, _) if self.env.fn_sig(*id).is_some_and(|s| s.is_extern));
        let mut sig = self.signature(&params, &ret, extern_c)?;
        sig.variadic = matches!(inst, Instance::Fn(id, _) if self.env.fn_sig(*id).is_some_and(|s| s.variadic));
        let function = self.declare(&inst.symbol(self.env), &sig)?;
        Ok((function, sig))
    }

    /// The address of a static: one this unit defines, or one another object does.
    fn static_addr(&mut self, symbol: &str) -> PointerValue<'cx> {
        let global = self.module.get_global(symbol).unwrap_or_else(|| {
            // a declaration: its type does not matter to the code that takes its address
            let global = self.module.add_global(self.cx.i8_type(), None, symbol);
            global.set_constant(!ebe_mir::is_writable_symbol(symbol));
            global
        });
        global.as_pointer_value()
    }

    /// The pieces of a blob: runs of bytes, and a pointer at every relocation.
    fn blob_pieces(blob: &Blob) -> Vec<(u64, u64, Option<&DataTarget>)> {
        let mut relocs: Vec<&(u64, DataTarget)> = blob.relocs.iter().collect();
        relocs.sort_by_key(|(offset, _)| *offset);
        let mut pieces = Vec::new();
        let mut at = 0;
        for (offset, target) in relocs {
            if *offset > at {
                pieces.push((at, *offset, None));
            }
            pieces.push((*offset, *offset + ptr_size(), Some(target)));
            at = *offset + ptr_size();
        }
        let end = blob.bytes.len() as u64;
        if end > at {
            pieces.push((at, end, None));
        }
        pieces
    }

    /// A packed struct with the exact bytes of the blob. Packed, so that nothing but the
    /// blob decides where a byte goes.
    fn blob_type(&self, blob: &Blob) -> StructType<'cx> {
        let fields: Vec<BasicTypeEnum<'cx>> = Self::blob_pieces(blob)
            .into_iter()
            .map(|(start, end, target)| match target {
                Some(_) => self.cx.ptr_type(AddressSpace::default()).into(),
                None => self.cx.i8_type().array_type((end - start) as u32).into(),
            })
            .collect();
        self.cx.struct_type(&fields, true)
    }

    /// The value of a constant, after writing the unnamed data it points at.
    fn flat_value(&mut self, flat: &Flat) -> Result<StructValue<'cx>, String> {
        let mut written = Vec::new();
        for blob in &flat.blobs {
            let value = self.blob_value(blob, &written)?;
            let global = self.module.add_global(value.get_type(), None, ".ebe.data");
            global.set_linkage(Linkage::Private);
            global.set_constant(true);
            global.set_alignment(blob.align.max(1) as u32);
            global.set_initializer(&value);
            written.push(global.as_pointer_value());
        }
        self.blob_value(&flat.root, &written)
    }

    /// `written` are the globals of the blobs that come before this one.
    fn blob_value(&mut self, blob: &Blob, written: &[PointerValue<'cx>]) -> Result<StructValue<'cx>, String> {
        let mut fields: Vec<BasicValueEnum<'cx>> = Vec::new();
        for (start, end, target) in Self::blob_pieces(blob) {
            let field = match target {
                None => self.cx.const_string(&blob.bytes[start as usize..end as usize], false).into(),
                Some(DataTarget::Static(symbol)) => self.static_addr(symbol).into(),
                Some(DataTarget::Bytes(bytes)) => self.string_data(bytes).into(),
                Some(DataTarget::Included(hash)) => self.included_data(hash)?.into(),
                Some(DataTarget::Blob(index)) => match written.get(*index) {
                    Some(pointer) => (*pointer).into(),
                    None => return Err("a constant refers to data that was not written".into()),
                },
                Some(DataTarget::Fn(inst)) => {
                    self.resolve(inst)?.0.as_global_value().as_pointer_value().into()
                }
            };
            fields.push(field);
        }
        Ok(self.cx.const_struct(&fields, true))
    }

    /// The global holding the contents of an included file.
    fn included_data(&mut self, hash: &[u8; 32]) -> Result<PointerValue<'cx>, String> {
        if let Some(pointer) = self.included_data.get(hash) {
            return Ok(*pointer);
        }
        let bytes = self.included.bytes(hash)?;
        let contents = self.cx.const_string(if bytes.is_empty() { &[0] } else { &bytes }, false);
        let global = self.module.add_global(contents.get_type(), None, ".ebe.include");
        global.set_linkage(Linkage::Private);
        global.set_constant(true);
        global.set_initializer(&contents);
        let pointer = global.as_pointer_value();
        self.included_data.insert(*hash, pointer);
        Ok(pointer)
    }

    fn string_data(&mut self, bytes: &[u8]) -> PointerValue<'cx> {
        if let Some(pointer) = self.strings.get(bytes) {
            return *pointer;
        }
        let contents = self
            .cx
            .const_string(if bytes.is_empty() { &[0] } else { bytes }, false);
        let global = self
            .module
            .add_global(contents.get_type(), None, ".ebe.str");
        global.set_linkage(Linkage::Private);
        global.set_constant(true);
        global.set_initializer(&contents);
        let pointer = global.as_pointer_value();
        self.strings.insert(bytes.to_vec(), pointer);
        pointer
    }
}
