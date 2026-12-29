//! Lower one concrete MIR unit to a verified LLVM module and emit a native object.

mod abi;
mod debug;
mod function;
mod names;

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
use crate::{BuildOptions, BuildProfile, Layouts, Lto, OptLevel, TargetCpu, UnitFn, body_sig};
use abi::Signature;

/// CPU name and feature string for the target machine.
///
/// On macOS arm64, every Apple Silicon Mac is at least `apple-m1`, so using `apple-m1` as
/// the portable baseline gives LLVM accurate scheduling and vectorisation costs (matching
/// `rustc`) without sacrificing portability. `TargetCpu::Native` on the host queries the
/// exact host CPU and ISA extensions (AVX2/FMA/NEON/etc.).
fn cpu_and_features(cpu: TargetCpu, c_target: CTarget) -> (String, String) {
    use ebe_sema::target::{Arch, Os};
    let target = ebe_sema::target::current();
    if cpu == TargetCpu::Native && target.is_host() && c_target != CTarget::Wasm {
        let name =
            inkwell::targets::TargetMachine::get_host_cpu_name().to_string_lossy().into_owned();
        let features =
            inkwell::targets::TargetMachine::get_host_cpu_features().to_string_lossy().into_owned();
        if !name.is_empty() {
            return (name, features);
        }
    }
    let name = match (target.arch, target.os) {
        (Arch::Aarch64, Os::Macos) => "apple-m1",
        _ => "generic",
    };
    // every browser runs WebAssembly's 128-bit vectors, which `#[simd]` structs lower to; with
    // threads, atomic operations are real ones, on memory that workers share
    let features = match c_target {
        CTarget::Wasm if target.has_threads() => "+simd128,+atomics,+bulk-memory,+mutable-globals",
        CTarget::Wasm => "+simd128",
        _ => "",
    };
    (name.to_string(), features.to_string())
}

/// The triple and C convention of the target this process builds for.
fn target() -> Result<(TargetTriple, CTarget), String> {
    use ebe_sema::target::{Arch, Os};
    let target = ebe_sema::target::current();
    let abi = match (target.arch, target.os) {
        (Arch::Wasm32, _) => CTarget::Wasm,
        (Arch::Aarch64, Os::Macos | Os::Ios) => CTarget::Aarch64Apple,
        (Arch::Aarch64, Os::Linux | Os::Android) => CTarget::Aarch64,
        (Arch::X86_64, Os::Macos | Os::Linux | Os::Android | Os::Ios) => CTarget::X64SysV,
        (Arch::X86_64, Os::Windows) => CTarget::X64Win,
        (arch, os) => {
            return Err(format!("LLVM code generation does not support {arch:?} on {os:?}"));
        }
    };
    Ok((TargetTriple::create(&crate::toolchain::llvm_triple(target)?), abi))
}

pub(super) fn target_identity(cpu: TargetCpu, lto: Lto) -> Result<String, String> {
    let (triple, c_target) = target()?;
    let (cpu_name, features) = cpu_and_features(cpu, c_target);
    let (mut major, mut minor, mut patch) = (0, 0, 0);
    // LLVMGetVersion writes to these three live output pointers.
    unsafe { inkwell::llvm_sys::core::LLVMGetVersion(&mut major, &mut minor, &mut patch) };
    Ok(format!(
        "{} LLVM {major}.{minor}.{patch} {cpu_name} [{features}] {} lto={}",
        triple.as_str().to_string_lossy(),
        if ebe_sema::target::current().is_wasm() { "static" } else { "pic" },
        lto.name(),
    ))
}

fn initialize_target() {
    static INITIALIZE: Once = Once::new();
    INITIALIZE.call_once(|| {
        let config = InitializationConfig {
            asm_parser: false,
            disassembler: false,
            ..InitializationConfig::default()
        };
        match ebe_sema::target::current().arch {
            ebe_sema::target::Arch::Wasm32 => Target::initialize_webassembly(&config),
            ebe_sema::target::Arch::Aarch64 => Target::initialize_aarch64(&config),
            ebe_sema::target::Arch::X86_64 => Target::initialize_x86(&config),
        }
    });
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compile(
    options: BuildOptions,
    name: &str,
    fns: &[UnitFn],
    statics: &[Static],
    env: &Env,
    lang: &GlueLang,
    paths: Option<&crate::debug::SourcePaths>,
    included: &dyn crate::Included,
) -> Result<Vec<u8>, String> {
    emit_object(options, name, fns, statics, env, lang, paths, included)
        .map_err(|error| format!("LLVM code generation failed for {name}: {error}"))
}

#[allow(clippy::too_many_arguments)]
fn emit_object(
    options: BuildOptions,
    name: &str,
    fns: &[UnitFn],
    statics: &[Static],
    env: &Env,
    lang: &GlueLang,
    paths: Option<&crate::debug::SourcePaths>,
    included: &dyn crate::Included,
) -> Result<Vec<u8>, String> {
    initialize_target();

    let (triple, c_target) = target()?;
    // WebAssembly is linked statically by Emscripten's wasm-ld
    let reloc = if c_target == CTarget::Wasm { RelocMode::Static } else { RelocMode::PIC };
    let target = Target::from_triple(&triple).map_err(|error| error.to_string())?;
    // The module is optimised when any of its functions is to be; a function that is not
    // is then marked `optnone`, which every pass and the instruction selector respect.
    let optimise = fns.iter().any(|f| f.config.opt != OptLevel::None);
    let opt = if optimise { OptimizationLevel::Aggressive } else { OptimizationLevel::None };
    let (cpu_name, features) = cpu_and_features(options.cpu, c_target);
    // The context is made before the machine so that it is dropped after it: the machine
    // keeps its instruction selector, which still points at the debug location of the last
    // instruction it made, and dropping the selector unlinks that location from the
    // context's metadata. With the context gone first, that read freed memory and at times
    // spun forever on what it found there.
    let cx = Context::create();
    let machine = target
        .create_target_machine(&triple, &cpu_name, &features, opt, reloc, CodeModel::Default)
        .ok_or("could not create LLVM target machine")?;
    let module = cx.create_module(name);
    let data = machine.get_target_data();
    module.set_triple(&triple);
    module.set_data_layout(&data.get_data_layout());
    // no debug information in WebAssembly, which the browser's own tools look into
    let debug = paths.filter(|_| c_target != CTarget::Wasm).map(|paths| {
        debug::Debug::new(&cx, &module, name, paths, options.profile == BuildProfile::Release)
    });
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
        let function = unit.declare(f.symbol, &sig)?;
        unit.apply_fn_attrs(function, f.body.def, &ret, false, f.body.c_abi);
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
        let function = unit.module.get_function(f.symbol).ok_or("missing function declaration")?;
        function::lower(&mut unit, function, f.body, &f.config, &sig)
            .map_err(|error| format!("{}: {error}", f.body.name))?;
        if optimise {
            let attributes: &[&str] = match f.config.opt {
                OptLevel::None => &["optnone", "noinline"],
                OptLevel::Size => &["optsize"],
                OptLevel::Speed => &[],
            };
            for name in attributes {
                let kind = inkwell::attributes::Attribute::get_named_enum_kind_id(name);
                function.add_attribute(
                    inkwell::attributes::AttributeLoc::Function,
                    cx.create_enum_attribute(kind, 0),
                );
            }
        }
        if f.import {
            // there for inlining; the unit that owns it gives the program its code
            function.set_linkage(Linkage::AvailableExternally);
        }
    }
    if let Some(debug) = &unit.debug {
        debug.builder.finalize();
    }
    let verify = crate::verify_ir();
    if verify {
        unit.module.verify().map_err(|error| error.to_string())?;
    }
    if options.lto == Lto::Full {
        // Pre-link bitcode: light per-unit cleanup so linking all modules together is fast,
        // while keeping full IR available for whole-program inlining and dead-code elimination.
        if optimise {
            unit.module
                .run_passes("default<O1>", &machine, PassBuilderOptions::create())
                .map_err(|error| error.to_string())?;
        }
        let buffer = unit.module.write_bitcode_to_memory();
        // Keep inkwell's trailing NUL byte so `create_from_memory_range_copy` round-trips cleanly.
        return Ok(buffer.as_slice().to_vec());
    }
    if optimise {
        unit.module
            .run_passes("default<O3>", &machine, PassBuilderOptions::create())
            .map_err(|error| error.to_string())?;
        if verify {
            unit.module.verify().map_err(|error| error.to_string())?;
        }
    }
    if ebe_sema::target::current().is_windows() {
        names::add_table(&cx, &unit.module);
    }
    let buffer = machine
        .write_to_memory_buffer(&unit.module, FileType::Object)
        .map_err(|error| error.to_string())?;
    // Inkwell includes LLVM's one-byte buffer terminator in the slice.
    let bytes = buffer.as_slice();
    Ok(bytes[..bytes.len() - 1].to_vec())
}

/// Merge bitcode modules from an LTO build, internalise non-exported definitions, run whole-
/// program `default<O3>`, and emit a single native object file.
pub(super) fn link_lto(
    options: BuildOptions,
    modules: &[(&str, &[u8])],
    preserved: &[String],
) -> Result<Vec<u8>, String> {
    initialize_target();
    let (triple, c_target) = target()?;
    let reloc = if c_target == CTarget::Wasm { RelocMode::Static } else { RelocMode::PIC };
    let target = Target::from_triple(&triple).map_err(|error| error.to_string())?;
    let optimise = options.profile == BuildProfile::Release;
    let opt = if optimise { OptimizationLevel::Aggressive } else { OptimizationLevel::None };
    let (cpu_name, features) = cpu_and_features(options.cpu, c_target);
    let cx = Context::create();
    let machine = target
        .create_target_machine(&triple, &cpu_name, &features, opt, reloc, CodeModel::Default)
        .ok_or("could not create LLVM target machine for LTO")?;
    let combined = cx.create_module("ebe-lto");
    combined.set_triple(&triple);
    combined.set_data_layout(&machine.get_target_data().get_data_layout());
    for (name, bytes) in modules {
        let buf = inkwell::memory_buffer::MemoryBuffer::create_from_memory_range_copy(bytes, name);
        let part = Module::parse_bitcode_from_buffer(&buf, &cx)
            .map_err(|e| format!("LTO bitcode parse failed for {name}: {e}"))?;
        combined.link_in_module(part).map_err(|e| format!("LTO merge failed for {name}: {e}"))?;
    }
    // Internalise every defined function except program entry points and `#[export]` symbols so
    // LLVM can inline aggressively and dead-strip unreferenced functions across units.
    let keep: std::collections::HashSet<&str> = preserved.iter().map(String::as_str).collect();
    let mut func = combined.get_first_function();
    while let Some(f) = func {
        let next = f.get_next_function();
        if f.count_basic_blocks() > 0 {
            let name = f.get_name().to_string_lossy();
            if !keep.contains(name.as_ref()) {
                f.set_linkage(Linkage::Internal);
            }
        }
        func = next;
    }
    let verify = crate::verify_ir();
    if verify {
        combined.verify().map_err(|error| error.to_string())?;
    }
    if optimise {
        combined
            .run_passes("default<O3>", &machine, PassBuilderOptions::create())
            .map_err(|error| error.to_string())?;
        if verify {
            combined.verify().map_err(|error| error.to_string())?;
        }
    }
    if ebe_sema::target::current().is_windows() {
        names::add_table(&cx, &combined);
    }
    let buffer = machine
        .write_to_memory_buffer(&combined, FileType::Object)
        .map_err(|error| error.to_string())?;
    let bytes = buffer.as_slice();
    Ok(bytes[..bytes.len() - 1].to_vec())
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
        self.cx.custom_width_int_type(NonZeroU32::new(bits).unwrap()).unwrap()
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
        sig.attributes(self.cx, self.c_target == CTarget::Wasm, |loc, attr| {
            function.add_attribute(loc, attr)
        });
        // a frame pointer and unwind tables in every function, so that a backtrace can walk
        // the stack, as through the code Cranelift makes
        if self.c_target != CTarget::Wasm {
            let frame_pointer = self.cx.create_string_attribute("frame-pointer", "all");
            function.add_attribute(inkwell::attributes::AttributeLoc::Function, frame_pointer);
            let uwtable = self.cx.create_enum_attribute(
                inkwell::attributes::Attribute::get_named_enum_kind_id("uwtable"),
                2,
            );
            function.add_attribute(inkwell::attributes::AttributeLoc::Function, uwtable);
        }
        Ok(function)
    }

    fn add_enum_attr(
        &self,
        function: FunctionValue<'cx>,
        loc: inkwell::attributes::AttributeLoc,
        name: &str,
    ) {
        let kind = inkwell::attributes::Attribute::get_named_enum_kind_id(name);
        if kind != 0 {
            function.add_attribute(loc, self.cx.create_enum_attribute(kind, 0));
        }
    }

    /// Optimisation metadata for an Ebe or known C function: `nounwind`, `cold`/`noreturn`
    /// for diverging or `#[cold]` functions, `inlinehint`/`noinline`, and `noalias` return
    /// for fresh-allocation functions.
    fn apply_fn_attrs(
        &self,
        function: FunctionValue<'cx>,
        def: ebe_sema::ty::DefId,
        ret: &Ty,
        extern_c: bool,
        c_entry: bool,
    ) {
        use inkwell::attributes::AttributeLoc;
        if !extern_c || c_entry {
            // Ebe panics abort rather than unwinding stack frames.
            self.add_enum_attr(function, AttributeLoc::Function, "nounwind");
        }
        if *ret == Ty::Never {
            self.add_enum_attr(function, AttributeLoc::Function, "noreturn");
            self.add_enum_attr(function, AttributeLoc::Function, "cold");
            self.add_enum_attr(function, AttributeLoc::Function, "nounwind");
        }
        let Some(sig) = self.env.fn_sig(def) else { return };
        if !extern_c {
            if let Some(inline) = sig.inline {
                let name = match inline {
                    ebe_sema::item_tree::Inline::Hint => "inlinehint",
                    ebe_sema::item_tree::Inline::Never => "noinline",
                };
                self.add_enum_attr(function, AttributeLoc::Function, name);
            }
            if sig.cold {
                self.add_enum_attr(function, AttributeLoc::Function, "cold");
            }
            if sig.package == "core"
                && matches!(sig.name.as_str(), "alloc_bytes" | "alloc_zeroed_bytes" | "alloc")
                && matches!(ret, Ty::Ptr(_))
            {
                self.add_enum_attr(function, AttributeLoc::Return, "noalias");
            }
        } else {
            let link = sig.link_name.as_deref().unwrap_or(sig.name.as_str());
            match link {
                "malloc" | "calloc" if matches!(ret, Ty::Ptr(_)) => {
                    self.add_enum_attr(function, AttributeLoc::Function, "nounwind");
                    self.add_enum_attr(function, AttributeLoc::Return, "noalias");
                }
                "realloc" | "free" | "memcpy" | "memmove" | "memset" | "memcmp" => {
                    self.add_enum_attr(function, AttributeLoc::Function, "nounwind");
                }
                "abort" => {
                    self.add_enum_attr(function, AttributeLoc::Function, "noreturn");
                    self.add_enum_attr(function, AttributeLoc::Function, "cold");
                    self.add_enum_attr(function, AttributeLoc::Function, "nounwind");
                }
                _ => {}
            }
        }
    }

    fn resolve(&mut self, inst: &Instance) -> Result<(FunctionValue<'cx>, Signature<'cx>), String> {
        let (params, ret) = inst.signature(self.env, self.lang);
        let extern_c = matches!(inst, Instance::CEntry(_))
            || matches!(inst, Instance::Fn(id, _) if self.env.fn_sig(*id).is_some_and(|s| s.is_extern));
        let mut sig = self.signature(&params, &ret, extern_c)?;
        sig.variadic =
            matches!(inst, Instance::Fn(id, _) if self.env.fn_sig(*id).is_some_and(|s| s.variadic));
        let function = self.declare(&inst.symbol(self.env), &sig)?;
        match inst {
            Instance::Fn(id, _) => self.apply_fn_attrs(function, *id, &ret, extern_c, false),
            Instance::Closure { .. } | Instance::Glue(..) | Instance::Ctor(..) | Instance::Main => {
                self.add_enum_attr(
                    function,
                    inkwell::attributes::AttributeLoc::Function,
                    "nounwind",
                );
                if ret == Ty::Never {
                    self.add_enum_attr(
                        function,
                        inkwell::attributes::AttributeLoc::Function,
                        "noreturn",
                    );
                    self.add_enum_attr(
                        function,
                        inkwell::attributes::AttributeLoc::Function,
                        "cold",
                    );
                }
            }
            Instance::CEntry(_) => {
                self.add_enum_attr(
                    function,
                    inkwell::attributes::AttributeLoc::Function,
                    "nounwind",
                );
            }
            _ => {}
        }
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
    fn blob_value(
        &mut self,
        blob: &Blob,
        written: &[PointerValue<'cx>],
    ) -> Result<StructValue<'cx>, String> {
        let mut fields: Vec<BasicValueEnum<'cx>> = Vec::new();
        for (start, end, target) in Self::blob_pieces(blob) {
            let field = match target {
                None => {
                    self.cx.const_string(&blob.bytes[start as usize..end as usize], false).into()
                }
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
        global.set_alignment(crate::INCLUDED_ALIGN);
        let pointer = global.as_pointer_value();
        self.included_data.insert(*hash, pointer);
        Ok(pointer)
    }

    fn string_data(&mut self, bytes: &[u8]) -> PointerValue<'cx> {
        if let Some(pointer) = self.strings.get(bytes) {
            return *pointer;
        }
        let contents = self.cx.const_string(if bytes.is_empty() { &[0] } else { bytes }, false);
        let global = self.module.add_global(contents.get_type(), None, ".ebe.str");
        global.set_linkage(Linkage::Private);
        global.set_constant(true);
        global.set_initializer(&contents);
        let pointer = global.as_pointer_value();
        self.strings.insert(bytes.to_vec(), pointer);
        pointer
    }
}
