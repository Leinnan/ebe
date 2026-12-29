//! MIR to Cranelift IR.

use std::collections::{HashMap, HashSet};

use cranelift_codegen::binemit::Reloc;
use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{
    self, AbiParam, ArgumentPurpose, AtomicRmwOp, InstBuilder, MemFlagsData, Signature,
    StackSlotData, StackSlotKind, TrapCode, Type, Value, types,
};
use cranelift_codegen::isa::CallConv;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{
    DataDescription, DataId, FuncId, Linkage, Module, ModuleReloc, ModuleRelocTarget,
    default_libcall_names,
};
use cranelift_object::{ObjectBuilder, ObjectModule};
use ebe_mir::{
    Body, Callee, Const, Glue, GlueLang, Instance, Operand, Place, Proj, Rvalue, Static, Stmt,
    Term, needs_drop, operand_ty,
};
use ebe_sema::hir::{AtomicOp, BinOp, IntOp, SimdOp, UnOp};
use ebe_sema::scope::Env;
use ebe_sema::ty::{FloatTy, IntTy, Ty};

use crate::cabi::{self, ArgAbi, CSig, CTarget, CTy, Piece, RetAbi};
use crate::data::{self, Blob, Target};
use crate::layout::{DEAD_BYTE, Flatten, Layouts, pointer_parts, ptr_size};
use crate::{BuildProfile, FnConfig, Lanes, OptLevel, UnitFn, body_sig, step_ty};

fn err<E: std::fmt::Display>(e: E) -> String {
    format!("code generation failed: {e}")
}

struct Unit<'a> {
    /// How much the module's own target optimises: a function built otherwise is compiled
    /// with a target of its own (see [Unit::compile_fn]).
    opt: OptLevel,
    env: &'a Env,
    lang: &'a GlueLang,
    module: ObjectModule,
    layouts: Layouts<'a>,
    funcs: HashMap<String, FuncId>,
    inst_funcs: HashMap<Instance, FuncId>,
    inst_rets: HashMap<Instance, Ty>,
    variadic_thunks: HashMap<(FuncId, X64Varargs), FuncId>,
    defined: HashSet<String>,
    strings: HashMap<Vec<u8>, DataId>,
    /// The files included with `include_str` and `include_bytes`, by the hash of their
    /// contents, and the data each became.
    included: &'a dyn crate::Included,
    included_data: HashMap<[u8; 32], DataId>,
    /// Read-only data with a symbol, defined here or in another object.
    statics: HashMap<String, DataId>,
    defined_statics: HashSet<String>,
    ptr: Type,
    /// The C calling convention of the target, when struct passing is implemented for it.
    c_target: Option<CTarget>,
    /// Where the files of the functions are, when debug information is written.
    paths: Option<&'a crate::debug::SourcePaths>,
    /// The data to write once the functions are compiled. The code has to be the first section
    /// of a Mach-O object: the addresses that `debug` writes there count from its start.
    data: Vec<(DataId, DataDescription)>,
    /// The lines of each function compiled so far, for the debug information.
    lines: Vec<(FuncId, Pending)>,
    /// The code of each patchable function, by the function's symbol, which `funcs` gives
    /// the thunk of.
    bodies: HashMap<String, FuncId>,
    /// How to unwind each function compiled so far, when this unit writes `.eh_frame` itself.
    unwind: Option<Vec<(FuncId, cranelift_codegen::isa::unwind::systemv::UnwindInfo)>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum X64Varargs {
    SysV { xmm_count: u8 },
    Windows { xmm_mask: u8 },
}

/// What the debug information will say about a function, before its symbol is known.
struct Pending {
    name: String,
    linkage_name: String,
    file: String,
    line: u32,
    size: u64,
    rows: Vec<(u32, u32)>,
    locals: Vec<crate::debug::LocalVar>,
    /// The program is a development one, which carries its line table.
    development: bool,
}

enum Pass {
    /// Zero-sized: not passed at all.
    Skip,
    Scalar(Type),
    /// Passed by pointer.
    Indirect,
}

/// What code is generated for, at each level of optimisation. It is the same for every unit
/// of a build, and a large build has hundreds of units, so it is worked out once.
fn target_isa(opt: OptLevel) -> Result<cranelift_codegen::isa::OwnedTargetIsa, String> {
    static TARGETS: [std::sync::OnceLock<Result<cranelift_codegen::isa::OwnedTargetIsa, String>>;
        3] = [std::sync::OnceLock::new(), std::sync::OnceLock::new(), std::sync::OnceLock::new()];
    TARGETS[opt as usize].get_or_init(|| new_target_isa(opt)).clone()
}

fn new_target_isa(opt: OptLevel) -> Result<cranelift_codegen::isa::OwnedTargetIsa, String> {
    let mut flags = settings::builder();
    flags.set("is_pic", "true").map_err(err)?;
    // Windows commits a thread's stack a page at a time behind a guard page, so a frame larger
    // than a page must touch each page on the way down.
    if cfg!(windows) {
        flags.set("enable_probestack", "true").map_err(err)?;
        flags.set("probestack_strategy", "inline").map_err(err)?;
    }
    // A development build is wanted soon, a release build is wanted fast.
    let opt_level = match opt {
        OptLevel::None => "none",
        OptLevel::Speed => "speed",
        OptLevel::Size => "speed_and_size",
    };
    flags.set("opt_level", opt_level).map_err(err)?;
    // every function sets up a frame pointer, so that a backtrace can walk the stack
    flags.set("preserve_frame_pointers", "true").map_err(err)?;
    flags.set("enable_verifier", if crate::verify_ir() { "true" } else { "false" }).map_err(err)?;
    cranelift_native::builder().map_err(err)?.finish(settings::Flags::new(flags)).map_err(err)
}

pub fn target_identity() -> Result<String, String> {
    let isa = target_isa(OptLevel::None)?;
    let flags = isa.isa_flags().iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
    Ok(format!("{} {flags}", isa.triple()))
}

#[allow(clippy::too_many_arguments)]
pub fn compile(
    profile: BuildProfile,
    name: &str,
    fns: &[UnitFn],
    statics: &[Static],
    env: &Env,
    lang: &GlueLang,
    paths: Option<&crate::debug::SourcePaths>,
    included: &dyn crate::Included,
) -> Result<Vec<u8>, String> {
    // the copies of other units' functions have been inlined by now (see `ebe_mir::inline`)
    let own: Vec<UnitFn> = fns.iter().filter(|f| !f.import).copied().collect();
    let fns = own.as_slice();
    let opt = profile.fn_config().opt;
    let isa = target_isa(opt)?;
    let builder = ObjectBuilder::new(isa, name, default_libcall_names()).map_err(err)?;
    // ELF programs are unwound through `.eh_frame`, by glibc's `backtrace` among others;
    // Mach-O's walk follows the frame pointers, and Cranelift writes no unwind tables for it
    // (written here rather than by Cranelift, so that the objects can go into shared
    // libraries too, a hot build's patches and `[lib]`: see `unwind`)
    let own_unwind = cfg!(target_os = "linux");
    let module = ObjectModule::new(builder);
    let ptr = module.target_config().pointer_type();
    let c_target = match (module.isa().name(), module.isa().default_call_conv()) {
        ("aarch64", CallConv::AppleAarch64) => Some(CTarget::Aarch64Apple),
        ("aarch64", CallConv::SystemV) => Some(CTarget::Aarch64),
        ("x64", CallConv::SystemV) => Some(CTarget::X64SysV),
        ("x64", CallConv::WindowsFastcall) => Some(CTarget::X64Win),
        _ => None,
    };
    let mut unit = Unit {
        opt,
        env,
        lang,
        module,
        layouts: Layouts::new(env),
        funcs: HashMap::new(),
        inst_funcs: HashMap::new(),
        inst_rets: HashMap::new(),
        variadic_thunks: HashMap::new(),
        defined: fns.iter().map(|f| f.symbol.to_string()).collect(),
        strings: HashMap::new(),
        included,
        included_data: HashMap::new(),
        statics: HashMap::new(),
        defined_statics: statics.iter().map(|s| s.symbol.clone()).collect(),
        ptr,
        c_target,
        paths,
        lines: Vec::new(),
        data: Vec::new(),
        bodies: HashMap::new(),
        unwind: own_unwind.then(Vec::new),
    };
    for f in fns {
        let sig = unit.body_signature(f.body)?;
        let id = unit.module.declare_function(f.symbol, Linkage::Export, &sig).map_err(err)?;
        unit.funcs.insert(f.symbol.to_string(), id);
        if f.patchable {
            let body = format!("{}{}", f.symbol, crate::HOT_BODY);
            let body = unit.module.declare_function(&body, Linkage::Export, &sig).map_err(err)?;
            unit.bodies.insert(f.symbol.to_string(), body);
        }
    }
    for data in statics {
        unit.define_static(data)?;
    }
    for f in fns.iter().filter(|f| f.patchable) {
        unit.define_thunk(f.symbol)?;
    }
    // Reuse Cranelift's Context and FunctionBuilderContext across functions and across units on
    // persistent worker threads, resetting oversized contexts after unusually large functions.
    // Taking ownership out of the TLS slot before compiling guarantees a panic never leaves a
    // partially-filled Context or FunctionBuilderContext behind for subsequent jobs.
    thread_local! {
        static CLIF_SCRATCH: std::cell::RefCell<Option<(cranelift_codegen::Context, FunctionBuilderContext)>> =
            const { std::cell::RefCell::new(None) };
    }
    let (mut ctx, mut fbc) = CLIF_SCRATCH
        .with(|cell| cell.borrow_mut().take())
        .unwrap_or_else(|| (unit.module.make_context(), FunctionBuilderContext::new()));
    let mut oversized = false;
    let mut compile_res = Ok(());
    for f in fns {
        if f.body.blocks.len() > 2000 || f.body.locals.len() > 2000 {
            oversized = true;
        }
        unit.module.clear_context(&mut ctx);
        if let Err(e) = unit.compile_fn(f, &mut ctx, &mut fbc) {
            compile_res = Err(e);
            break;
        }
    }
    unit.module.clear_context(&mut ctx);
    if compile_res.is_ok() && !oversized {
        CLIF_SCRATCH.with(|cell| {
            *cell.borrow_mut() = Some((ctx, fbc));
        });
    }
    compile_res?;
    for (id, desc) in std::mem::take(&mut unit.data) {
        unit.module.define_data(id, &desc).map_err(err)?;
    }
    let Unit { module, lines, paths, mut layouts, env, unwind, .. } = unit;
    let mut product = module.finish();
    if let Some(unwind) = unwind {
        let fns: Vec<_> =
            unwind.into_iter().map(|(func, info)| (product.function_symbol(func), info)).collect();
        crate::unwind::write(&mut product.object, &*target_isa(opt)?, &fns)?;
    }
    if let Some(paths) = paths {
        // a development build also carries the lines in the program, for its reports
        let target = ebe_sema::target::current();
        let windows = target.is_windows();
        if target.is_apple() || target.is_linux() || windows {
            // a release build on Windows names its functions, and has no lines
            let table: Vec<crate::lines::Function> = lines
                .iter()
                .filter(|(_, p)| p.development || windows)
                .map(|(func, p)| crate::lines::Function {
                    symbol: product.function_symbol(*func),
                    name: &p.linkage_name,
                    file: &p.file,
                    line: if p.development { p.line } else { 0 },
                    size: p.size,
                    rows: &p.rows,
                })
                .collect();
            crate::lines::emit(&mut product.object, &table)?;
        }
        let fns: Vec<crate::debug::FnLines> = lines
            .into_iter()
            .map(|(func, p)| crate::debug::FnLines {
                symbol: product.function_symbol(func),
                name: p.name,
                linkage_name: p.linkage_name,
                file: paths.resolve(&p.file),
                line: p.line,
                size: p.size,
                rows: p.rows,
                locals: p.locals,
            })
            .collect();
        crate::debug::emit(
            &mut product.object,
            paths.package_dir(name),
            name,
            &fns,
            &mut layouts,
            env,
        )?;
    }
    product.emit().map_err(err)
}

/// A scalar as a parameter or a result. The C ABI on some targets expects narrow integers to
/// arrive extended to a whole register.
fn scalar_param(ty: &Ty, t: Type) -> AbiParam {
    match ty {
        Ty::Int(i) if i.bits() < 32 => {
            if i.signed() {
                AbiParam::new(t).sext()
            } else {
                AbiParam::new(t).uext()
            }
        }
        Ty::Bool => AbiParam::new(t).uext(),
        _ => AbiParam::new(t),
    }
}

impl<'a> Unit<'a> {
    fn scalar_type(&self, ty: &Ty) -> Option<Type> {
        Some(match ty {
            Ty::Int(i) => match i.bits() {
                8 => types::I8,
                16 => types::I16,
                32 => types::I32,
                _ => types::I64,
            },
            Ty::Float(FloatTy::F32) => types::F32,
            Ty::Float(FloatTy::F64) => types::F64,
            Ty::Bool => types::I8,
            Ty::Char => types::I32,
            // a pointer to a `dyn` value is two words, handled like a `[T]`
            _ if ty.is_fat_pointer() => return None,
            Ty::Ref(..) | Ty::Ptr(_) | Ty::FnPtr(..) => self.ptr,
            _ => return None,
        })
    }

    fn pass(&mut self, ty: &Ty) -> Pass {
        if let Some(t) = self.scalar_type(ty) {
            return Pass::Scalar(t);
        }
        if self.layouts.of(ty).size == 0 { Pass::Skip } else { Pass::Indirect }
    }

    /// Signature of a function compiled from Ebe: scalars by value, everything else by
    /// pointer, aggregate results through a hidden first parameter.
    ///
    /// Scalars travel exactly as C passes them, so that C can call an Ebe function through a
    /// pointer and an Ebe function pointer can refer to a C function.
    fn abi_sig(&mut self, params: &[Ty], ret: &Ty) -> Signature {
        let mut sig = Signature::new(self.module.isa().default_call_conv());
        let ret_pass = self.pass(ret);
        if matches!(ret_pass, Pass::Indirect) {
            sig.params.push(AbiParam::new(self.ptr));
        }
        for p in params {
            match self.pass(p) {
                Pass::Skip => {}
                Pass::Scalar(t) => sig.params.push(scalar_param(p, t)),
                Pass::Indirect => sig.params.push(AbiParam::new(self.ptr)),
            }
        }
        if let Pass::Scalar(t) = ret_pass {
            sig.returns.push(scalar_param(ret, t));
        }
        sig
    }

    fn c_ty(&mut self, ty: &Ty) -> Result<CTy, String> {
        if let Some(t) = self.scalar_type(ty) {
            let param = scalar_param(ty, t);
            return Ok(if t.is_float() { CTy::Float(param) } else { CTy::Int(param) });
        }
        if self.layouts.of(ty).size == 0 {
            return Ok(CTy::Void);
        }
        self.layouts.flatten(ty).map(CTy::Struct).ok_or_else(|| {
            format!("internal error: `{}` cannot be passed to C", self.env.display(ty, &[]))
        })
    }

    /// How an `extern "C"` function receives its arguments and returns its result.
    fn extern_sig(&mut self, params: &[Ty], ret: &Ty) -> Result<CSig, String> {
        let ret = self.c_ty(ret)?;
        let params = params.iter().map(|p| self.c_ty(p)).collect::<Result<Vec<_>, _>>()?;
        let has_struct = |t: &CTy| matches!(t, CTy::Struct(_));
        match self.c_target {
            Some(target) => Ok(cabi::classify(target, &params, &ret)),
            None if has_struct(&ret) || params.iter().any(has_struct) => Err(format!(
                "passing structs to C by value is not supported on {}",
                self.module.isa().triple()
            )),
            // scalars only: nothing to classify
            None => Ok(CSig {
                ret: match ret {
                    CTy::Int(p) | CTy::Float(p) => RetAbi::Scalar(p),
                    _ => RetAbi::Void,
                },
                args: params
                    .into_iter()
                    .map(|p| match p {
                        CTy::Int(p) | CTy::Float(p) => ArgAbi::Scalar(p),
                        _ => ArgAbi::Skip,
                    })
                    .collect(),
            }),
        }
    }

    fn is_extern(&self, inst: &Instance) -> bool {
        matches!(inst, Instance::Fn(id, _) if self.env.fn_sig(*id).is_some_and(|s| s.is_extern))
    }

    /// The signature a body is compiled with: Ebe's convention, or C's for a C entry.
    fn body_signature(&mut self, body: &Body) -> Result<Signature, String> {
        let (params, ret) = body_sig(body);
        if body.c_abi {
            let call_conv = self.module.isa().default_call_conv();
            Ok(self.extern_sig(&params, &ret)?.signature(call_conv, self.ptr))
        } else {
            Ok(self.abi_sig(&params, &ret))
        }
    }

    fn func_for(&mut self, inst: &Instance) -> Result<FuncId, String> {
        if let Some(&id) = self.inst_funcs.get(inst) {
            return Ok(id);
        }
        let symbol = inst.symbol(self.env);
        if let Some(&id) = self.funcs.get(&symbol) {
            self.inst_funcs.insert(inst.clone(), id);
            return Ok(id);
        }
        let (params, ret) = inst.signature(self.env, self.lang);
        let sig = if self.is_extern(inst) || matches!(inst, Instance::CEntry(_)) {
            let call_conv = self.module.isa().default_call_conv();
            self.extern_sig(&params, &ret)?.signature(call_conv, self.ptr)
        } else {
            self.abi_sig(&params, &ret)
        };
        let linkage =
            if self.defined.contains(&symbol) { Linkage::Export } else { Linkage::Import };
        let id = self.module.declare_function(&symbol, linkage, &sig).map_err(err)?;
        self.funcs.insert(symbol, id);
        self.inst_funcs.insert(inst.clone(), id);
        self.inst_rets.insert(inst.clone(), ret);
        Ok(id)
    }

    fn ret_ty_for(&mut self, inst: &Instance) -> Ty {
        if let Some(ret) = self.inst_rets.get(inst) {
            return ret.clone();
        }
        let (_, ret) = inst.signature(self.env, self.lang);
        self.inst_rets.insert(inst.clone(), ret.clone());
        ret
    }

    fn string_data(&mut self, bytes: &[u8]) -> Result<DataId, String> {
        if let Some(id) = self.strings.get(bytes) {
            return Ok(*id);
        }
        let id = self.module.declare_anonymous_data(false, false).map_err(err)?;
        let mut desc = DataDescription::new();
        let contents = if bytes.is_empty() { vec![0u8] } else { bytes.to_vec() };
        desc.define(contents.into_boxed_slice());
        self.data.push((id, desc));
        self.strings.insert(bytes.to_vec(), id);
        Ok(id)
    }

    /// The data of an included file.
    fn included_data(&mut self, hash: &[u8; 32]) -> Result<DataId, String> {
        if let Some(id) = self.included_data.get(hash) {
            return Ok(*id);
        }
        let bytes = self.included.bytes(hash)?;
        let id = self.module.declare_anonymous_data(false, false).map_err(err)?;
        let mut desc = DataDescription::new();
        let contents = if bytes.is_empty() { vec![0u8] } else { bytes.to_vec() };
        desc.define(contents.into_boxed_slice());
        desc.set_align(crate::INCLUDED_ALIGN.into());
        self.data.push((id, desc));
        self.included_data.insert(*hash, id);
        Ok(id)
    }

    /// The data object of a static: defined by this unit, or imported from the one that is.
    fn static_for(&mut self, symbol: &str) -> Result<DataId, String> {
        if let Some(id) = self.statics.get(symbol) {
            return Ok(*id);
        }
        let linkage =
            if self.defined_statics.contains(symbol) { Linkage::Export } else { Linkage::Import };
        let writable = ebe_mir::is_writable_symbol(symbol);
        let id = self.module.declare_data(symbol, linkage, writable, false).map_err(err)?;
        self.statics.insert(symbol.to_string(), id);
        Ok(id)
    }

    /// Give `id` the bytes of `blob`, and the addresses its relocations name. `children` are
    /// the unnamed blobs written before it.
    fn define_blob(&mut self, id: DataId, blob: &Blob, children: &[DataId]) -> Result<(), String> {
        let mut desc = DataDescription::new();
        let contents = if blob.bytes.is_empty() { vec![0u8] } else { blob.bytes.clone() };
        desc.define(contents.into_boxed_slice());
        // without this the data may start at any address: the default alignment is one byte
        desc.set_align(blob.align.max(1));
        for (offset, target) in &blob.relocs {
            let data = match target {
                Target::Static(symbol) => self.static_for(symbol)?,
                Target::Bytes(bytes) => self.string_data(bytes)?,
                Target::Included(hash) => self.included_data(hash)?,
                Target::Blob(index) => children[*index],
                Target::Fn(inst) => {
                    let func = self.func_for(inst)?;
                    let func = self.module.declare_func_in_data(func, &mut desc);
                    desc.write_function_addr(*offset as u32, func);
                    continue;
                }
            };
            let data = self.module.declare_data_in_data(data, &mut desc);
            desc.write_data_addr(*offset as u32, data, 0);
        }
        self.data.push((id, desc));
        Ok(())
    }

    fn define_static(&mut self, data: &Static) -> Result<(), String> {
        let flat = data::flatten(&mut self.layouts, self.env, &data.ty, &data.value)?;
        let mut children = Vec::new();
        for blob in &flat.blobs {
            let id = self.module.declare_anonymous_data(false, false).map_err(err)?;
            self.define_blob(id, blob, &children)?;
            children.push(id);
        }
        let id = self.static_for(&data.symbol)?;
        self.define_blob(id, &flat.root, &children)
    }

    /// The slot of a patchable function, holding the address of its code, and the thunk
    /// that is the function to everyone else: it jumps to where the slot points, with the
    /// arguments as they came, so a patch changes the function by writing the slot.
    fn define_thunk(&mut self, symbol: &str) -> Result<(), String> {
        let slot = format!("{symbol}{}", crate::HOT_SLOT);
        let slot = self.module.declare_data(&slot, Linkage::Export, true, false).map_err(err)?;
        let mut desc = DataDescription::new();
        desc.define(vec![0u8; 8].into_boxed_slice());
        desc.set_align(8);
        let body = self.module.declare_func_in_data(self.bodies[symbol], &mut desc);
        desc.write_function_addr(0, body);
        self.data.push((slot, desc));
        let target = ModuleRelocTarget::from(slot);
        let reloc = |offset: u32, kind: Reloc, addend: i64| ModuleReloc {
            offset,
            kind,
            name: target.clone(),
            addend,
        };
        let (code, relocs): (Vec<u8>, Vec<ModuleReloc>) = match self.module.isa().name() {
            // adrp x16, slot@GOTPAGE; ldr x16, [x16, slot@GOTPAGEOFF]; ldr x16, [x16]; br x16
            "aarch64" => (
                [0x9000_0010u32, 0xF940_0210, 0xF940_0210, 0xD61F_0200]
                    .iter()
                    .flat_map(|i| i.to_le_bytes())
                    .collect(),
                vec![
                    reloc(0, Reloc::Aarch64AdrGotPage21, 0),
                    reloc(4, Reloc::Aarch64Ld64GotLo12Nc, 0),
                ],
            ),
            // mov r11, [rip + slot@GOTPCREL]; jmp [r11]
            "x64" => (
                vec![0x4C, 0x8B, 0x1D, 0, 0, 0, 0, 0x41, 0xFF, 0x23],
                vec![reloc(3, Reloc::X86GOTPCRel4, -4)],
            ),
            other => return Err(format!("hot builds are not available for {other}")),
        };
        self.module.define_function_bytes(self.funcs[symbol], 16, &code, &relocs).map_err(err)?;
        Ok(())
    }

    /// Cranelift places the ordinary arguments. The thunk supplies the extra register
    /// state required by C varargs and jumps to the callee with the stack untouched.
    fn variadic_thunk(&mut self, callee: FuncId, abi: X64Varargs) -> Result<FuncId, String> {
        if let Some(&id) = self.variadic_thunks.get(&(callee, abi)) {
            return Ok(id);
        }
        let (code, offset, kind) = match abi {
            X64Varargs::SysV { xmm_count } => {
                // mov al, xmm_count; jmp [rip + callee@GOTPCREL]
                (vec![0xb0, xmm_count, 0xff, 0x25, 0, 0, 0, 0], 4, Reloc::X86GOTPCRel4)
            }
            X64Varargs::Windows { xmm_mask } => {
                // movq rcx, xmm0; movq rdx, xmm1; movq r8, xmm2; movq r9, xmm3
                let mirrors = [
                    [0x66, 0x48, 0x0f, 0x7e, 0xc1],
                    [0x66, 0x48, 0x0f, 0x7e, 0xca],
                    [0x66, 0x49, 0x0f, 0x7e, 0xd0],
                    [0x66, 0x49, 0x0f, 0x7e, 0xd9],
                ];
                let mut code = Vec::new();
                for (slot, bytes) in mirrors.iter().enumerate() {
                    if xmm_mask & (1 << slot) != 0 {
                        code.extend_from_slice(bytes);
                    }
                }
                // jmp callee; the COFF linker resolves imported functions through their stubs.
                let offset = code.len() as u32 + 1;
                code.extend_from_slice(&[0xe9, 0, 0, 0, 0]);
                (code, offset, Reloc::X86CallPCRel4)
            }
        };
        // The declaration only supplies an address. Each indirect call has its own signature.
        let sig = self.module.make_signature();
        let id = self.module.declare_anonymous_function(&sig).map_err(err)?;
        let reloc = ModuleReloc { offset, kind, name: callee.into(), addend: -4 };
        self.module.define_function_bytes(id, 16, &code, &[reloc]).map_err(err)?;
        self.variadic_thunks.insert((callee, abi), id);
        Ok(id)
    }

    fn compile_fn(
        &mut self,
        f: &UnitFn,
        ctx: &mut cranelift_codegen::Context,
        fbc: &mut FunctionBuilderContext,
    ) -> Result<(), String> {
        let (params, ret) = body_sig(f.body);
        let sig = self.body_signature(f.body)?;
        let c_sig = if f.body.c_abi { Some(self.extern_sig(&params, &ret)?) } else { None };
        let func_id = self.bodies.get(f.symbol).copied().unwrap_or(self.funcs[f.symbol]);
        ctx.func.signature = sig;
        let config = self.module.target_config();
        let slots;
        {
            let b = FunctionBuilder::new(&mut ctx.func, fbc);
            let mut cx = FnCx {
                unit: self,
                b,
                body: f.body,
                config: f.config,
                slots: Vec::new(),
                blocks: Vec::new(),
                sret: None,
                scratch: Vec::new(),
                c_sig,
                func_refs: HashMap::new(),
                data_gvs: HashMap::new(),
            };
            cx.lower(&params, &ret)?;
            cx.b.seal_all_blocks();
            cx.b.finalize(config);
            slots = cx.slots;
        }
        let failed = |e: &dyn std::fmt::Debug| {
            format!("code generation failed for `{}`: {e:?}", f.body.name)
        };
        // A function built at another level than the module's is compiled with a target of
        // that level, and its code handed to the module as bytes with its relocations.
        let own_isa = (f.config.opt != self.opt).then(|| target_isa(f.config.opt)).transpose()?;
        if let Some(isa) = &own_isa {
            ctx.compile(&**isa, &mut Default::default()).map_err(|e| failed(&e.inner))?;
            let compiled = ctx.compiled_code().expect("compiled code");
            let alignment = compiled.buffer.min_alignment as u64;
            let relocs: Vec<cranelift_module::ModuleReloc> = compiled
                .buffer
                .relocs()
                .iter()
                .map(|r| cranelift_module::ModuleReloc::from_mach_reloc(r, &ctx.func, func_id))
                .collect();
            let bytes = compiled.buffer.data().to_vec();
            self.module
                .define_function_bytes(func_id, alignment, &bytes, &relocs)
                .map_err(|e| failed(&e))?;
        } else {
            self.module.define_function(func_id, ctx).map_err(|e| failed(&e))?;
        }
        let isa = own_isa.as_deref().unwrap_or(self.module.isa());
        if self.unwind.is_some()
            && let Some(code) = ctx.compiled_code()
            && let Ok(Some(cranelift_codegen::isa::unwind::UnwindInfo::SystemV(info))) =
                code.create_unwind_info(isa)
            && let Some(unwind) = &mut self.unwind
        {
            unwind.push((func_id, info));
        }
        if self.paths.is_some()
            && !f.body.lines.starts.is_empty()
            && let Some(code) = ctx.compiled_code()
        {
            let base = ctx.func.params.base_srcloc();
            let rows = code
                .buffer
                .get_srclocs_sorted()
                .iter()
                .map(|s| {
                    (
                        s.start,
                        if s.loc.is_rel() { s.loc.as_rel().expand(base) } else { s.loc.as_abs() },
                    )
                })
                .filter(|(_, loc)| !loc.is_default())
                .map(|(start, loc)| (start, loc.bits()))
                .collect();
            // each named local in its stack slot, from the frame pointer
            let mut locals = Vec::new();
            if let Some(frame) = code.buffer.frame_layout() {
                for (i, local) in f.body.locals.iter().enumerate() {
                    let (Some(name), Some(&LocalStorage::Slot(slot))) = (&local.name, slots.get(i))
                    else {
                        continue;
                    };
                    if name.starts_with('_') || self.layouts.of(&local.ty).size == 0 {
                        continue;
                    }
                    let offset =
                        frame.stackslots[slot].offset as i64 - frame.frame_to_fp_offset as i64;
                    locals.push(crate::debug::LocalVar {
                        name: name.clone(),
                        ty: local.ty.clone(),
                        offset,
                        line: f.body.lines.line_of(local.span.0),
                        param: i >= 1 && i <= f.body.arg_count as usize,
                    });
                }
            }
            self.lines.push((
                func_id,
                Pending {
                    name: f.body.name.clone(),
                    linkage_name: f.symbol.to_string(),
                    file: f.body.lines.file.clone(),
                    line: f.body.lines.line_of(f.body.span.0),
                    size: code.buffer.total_size() as u64,
                    rows,
                    locals,
                    development: f.config.development,
                },
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum LocalStorage {
    Slot(ir::StackSlot),
    Var(Variable, Type),
}

#[derive(Clone, Copy)]
enum Dest {
    Addr(Value),
    Var(Variable, Type),
}

/// Mark every MIR local that must reside in a stack slot (because its address is taken or it is
/// projected into without an initial deref).
fn compute_addr_taken(body: &Body, is_c_entry: bool) -> Vec<bool> {
    fn mark_place(needs_slot: &mut [bool], place: &Place, taking_addr: bool) {
        let starts_deref = matches!(place.proj.first(), Some(Proj::Deref));
        if (taking_addr || !place.proj.is_empty()) && !starts_deref {
            needs_slot[place.local as usize] = true;
        }
    }
    fn mark_op(needs_slot: &mut [bool], op: &Operand) {
        if let Operand::Copy(p) | Operand::Move(p) = op {
            mark_place(needs_slot, p, false);
        }
    }
    let mut needs_slot = vec![false; body.locals.len()];
    if is_c_entry {
        for slot in needs_slot.iter_mut().take(body.arg_count as usize + 1) {
            *slot = true;
        }
    }
    for block in &body.blocks {
        for stmt in &block.stmts {
            if let Stmt::Assign(dest, rv) = stmt {
                mark_place(&mut needs_slot, dest, false);
                match rv {
                    Rvalue::Use(op)
                    | Rvalue::UnOp(_, op)
                    | Rvalue::Cast(op, _, _)
                    | Rvalue::Repeat(op, _) => {
                        mark_op(&mut needs_slot, op);
                    }
                    Rvalue::DataPtr(op) | Rvalue::Unsize(op, ..) => {
                        if let Operand::Copy(p) | Operand::Move(p) = op {
                            mark_place(&mut needs_slot, p, true);
                        }
                    }
                    Rvalue::Ref(p) | Rvalue::Discriminant(p) | Rvalue::Len(p) => {
                        mark_place(&mut needs_slot, p, true);
                    }
                    Rvalue::BinOp(_, a, b) | Rvalue::MakeSlice { ptr: a, len: b } => {
                        mark_op(&mut needs_slot, a);
                        mark_op(&mut needs_slot, b);
                    }
                    Rvalue::PtrOffset { ptr, offset, .. } => {
                        mark_op(&mut needs_slot, ptr);
                        mark_op(&mut needs_slot, offset);
                    }
                    Rvalue::Atomic { ptr, args, .. } => {
                        mark_op(&mut needs_slot, ptr);
                        for a in args {
                            mark_op(&mut needs_slot, a);
                        }
                    }
                    Rvalue::Int { args, .. }
                    | Rvalue::Simd { args, .. }
                    | Rvalue::Aggregate { fields: args, .. }
                    | Rvalue::Array(args) => {
                        for a in args {
                            mark_op(&mut needs_slot, a);
                        }
                    }
                    Rvalue::FrameAddress => {}
                }
            }
        }
        match &block.term {
            Term::Switch { value, .. } => mark_op(&mut needs_slot, value),
            Term::Call { callee, args, dest, .. } => {
                if let Callee::Ptr(op) | Callee::Value(op) = callee {
                    mark_op(&mut needs_slot, op);
                }
                for a in args {
                    mark_op(&mut needs_slot, a);
                }
                mark_place(&mut needs_slot, dest, false);
            }
            Term::Drop { place, .. } => mark_place(&mut needs_slot, place, true),
            Term::Goto(_) | Term::Return | Term::Unreachable => {}
        }
    }
    needs_slot
}

struct FnCx<'u, 'a, 'b> {
    unit: &'u mut Unit<'a>,
    b: FunctionBuilder<'b>,
    body: &'u Body,
    /// How the function is built.
    config: FnConfig,
    slots: Vec<LocalStorage>,
    blocks: Vec<ir::Block>,
    sret: Option<Value>,
    /// Stack slots (with their sizes) for copies of structs passed to C in memory, reused
    /// from one call to the next.
    scratch: Vec<(ir::StackSlot, u32)>,
    /// How a C entry receives its arguments and returns its result.
    c_sig: Option<CSig>,
    /// Per-function cache of imported `FuncId -> FuncRef` to avoid duplicate IR ext_funcs.
    func_refs: HashMap<FuncId, ir::FuncRef>,
    /// Per-function cache of imported `DataId -> GlobalValue` to avoid duplicate IR globals.
    data_gvs: HashMap<DataId, ir::GlobalValue>,
}

impl FnCx<'_, '_, '_> {
    fn flags() -> MemFlagsData {
        MemFlagsData::new()
    }

    fn func_ref(&mut self, id: FuncId) -> ir::FuncRef {
        *self
            .func_refs
            .entry(id)
            .or_insert_with(|| self.unit.module.declare_func_in_func(id, self.b.func))
    }

    fn data_gv(&mut self, id: DataId) -> ir::GlobalValue {
        *self
            .data_gvs
            .entry(id)
            .or_insert_with(|| self.unit.module.declare_data_in_func(id, self.b.func))
    }

    fn load_local(&mut self, local: u32, ty: Type) -> Value {
        match self.slots[local as usize] {
            LocalStorage::Var(var, _) => self.b.use_var(var),
            LocalStorage::Slot(slot) => self.b.ins().stack_load(self.unit.ptr, ty, slot, 0),
        }
    }

    fn store_local(&mut self, local: u32, val: Value) {
        match self.slots[local as usize] {
            LocalStorage::Var(var, dst_ty) => self.store_dest(Dest::Var(var, dst_ty), val),
            LocalStorage::Slot(slot) => {
                self.b.ins().stack_store(self.unit.ptr, val, slot, 0);
            }
        }
    }

    fn store_dest(&mut self, dest: Dest, val: Value) {
        match dest {
            Dest::Var(var, dst_ty) => {
                let src_ty = self.b.func.dfg.value_type(val);
                let val = if src_ty == dst_ty {
                    val
                } else if src_ty.bits() == dst_ty.bits() {
                    self.b.ins().bitcast(dst_ty, Self::flags(), val)
                } else if dst_ty.is_int() && src_ty.is_int() {
                    if dst_ty.bits() < src_ty.bits() {
                        self.b.ins().ireduce(dst_ty, val)
                    } else {
                        self.b.ins().uextend(dst_ty, val)
                    }
                } else {
                    val
                };
                self.b.def_var(var, val);
            }
            Dest::Addr(addr) => {
                self.b.ins().store(Self::flags(), val, addr, 0);
            }
        }
    }

    fn lower(&mut self, params: &[Ty], ret: &Ty) -> Result<(), String> {
        let entry = self.b.create_block();
        self.b.append_block_params_for_function_params(entry);
        self.b.switch_to_block(entry);
        let values: Vec<Value> = self.b.block_params(entry).to_vec();
        let mut next = 0;
        let sret = match &self.c_sig {
            Some(sig) => sig.ret == RetAbi::Sret,
            None => matches!(self.unit.pass(ret), Pass::Indirect),
        };
        if sret {
            self.sret = Some(values[0]);
            next = 1;
        }
        let addr_taken = compute_addr_taken(self.body, self.c_sig.is_some());
        let mut zero_i8 = None;
        let mut zero_i16 = None;
        let mut zero_i32 = None;
        let mut zero_i64 = None;
        let mut zero_f32 = None;
        let mut zero_f64 = None;
        self.slots.reserve(self.body.locals.len());
        for (i, local) in self.body.locals.iter().enumerate() {
            if local.name.is_none()
                && !addr_taken[i]
                && let Some(clif_ty) = self.unit.scalar_type(&local.ty)
            {
                let var = self.b.declare_var(clif_ty);
                let zero = match clif_ty {
                    types::I8 => *zero_i8.get_or_insert_with(|| self.b.ins().iconst(types::I8, 0)),
                    types::I16 => {
                        *zero_i16.get_or_insert_with(|| self.b.ins().iconst(types::I16, 0))
                    }
                    types::I32 => {
                        *zero_i32.get_or_insert_with(|| self.b.ins().iconst(types::I32, 0))
                    }
                    types::I64 => {
                        *zero_i64.get_or_insert_with(|| self.b.ins().iconst(types::I64, 0))
                    }
                    types::F32 => *zero_f32.get_or_insert_with(|| self.b.ins().f32const(0.0)),
                    types::F64 => *zero_f64.get_or_insert_with(|| self.b.ins().f64const(0.0)),
                    other => self.b.ins().iconst(other, 0),
                };
                self.b.def_var(var, zero);
                self.slots.push(LocalStorage::Var(var, clif_ty));
                continue;
            }
            let l = self.unit.layouts.of(&local.ty);
            let align_shift = l.align.max(1).trailing_zeros() as u8;
            let slot = self.b.create_sized_stack_slot(StackSlotData::new(
                StackSlotKind::ExplicitSlot,
                l.size.max(1) as u32,
                align_shift,
            ));
            self.slots.push(LocalStorage::Slot(slot));
        }
        if let Some(sig) = self.c_sig.clone() {
            self.receive_c_args(&sig, params, &values[next..]);
        }
        let ebe_params = if self.c_sig.is_none() { params } else { &[] };
        for (i, pty) in ebe_params.iter().enumerate() {
            let local = (i + 1) as u32;
            match self.unit.pass(pty) {
                Pass::Skip => {}
                Pass::Scalar(_) => {
                    self.store_local(local, values[next]);
                    next += 1;
                }
                Pass::Indirect => {
                    let dst = self.local_addr(local);
                    let size = self.unit.layouts.of(pty).size;
                    self.copy_bytes(dst, values[next], size);
                    next += 1;
                }
            }
        }
        self.blocks.reserve(self.body.blocks.len());
        for _ in &self.body.blocks {
            let block = self.b.create_block();
            self.blocks.push(block);
        }
        self.b.ins().jump(self.blocks[0], &[]);
        let lines = self.unit.paths.is_some() && !self.body.lines.starts.is_empty();
        for (i, block) in self.body.blocks.iter().enumerate() {
            self.b.switch_to_block(self.blocks[i]);
            for (stmt, span) in block.stmts.iter().zip(&block.spans) {
                if lines {
                    self.b.set_srcloc(ir::SourceLoc::new(self.body.lines.line_of(span.0)));
                }
                match stmt {
                    Stmt::Assign(place, rvalue) => self.assign(place, rvalue)?,
                    // a frame that is about to go needs no filling, unless a reference into it stays
                    Stmt::StorageDead(local) => {
                        if self.body.refs_may_leave || !self.body.only_returns_after(i as u32) {
                            self.poison(*local);
                        }
                    }
                    Stmt::Forget(_) => {}
                }
                if !self.body.only_returns_after(i as u32) {
                    stmt.for_each_moved_out(|local| self.scrub(local));
                }
            }
            if lines {
                self.b.set_srcloc(ir::SourceLoc::new(self.body.lines.line_of(block.term_span.0)));
            }
            self.terminator(&block.term, ret)?;
        }
        Ok(())
    }

    /// Store the arguments of a C entry, which arrive as C passes them, in their locals.
    fn receive_c_args(&mut self, sig: &CSig, params: &[Ty], values: &[Value]) {
        let mut next = 0;
        for (i, (pty, abi)) in params.iter().zip(&sig.args).enumerate() {
            let local = (i + 1) as u32;
            match abi {
                ArgAbi::Skip => {}
                ArgAbi::Scalar(_) => {
                    self.store_local(local, values[next]);
                    next += 1;
                }
                ArgAbi::Direct { pad, pieces } => {
                    next += pad.len();
                    let addr = self.local_addr(local);
                    for piece in pieces {
                        self.store_piece(addr, piece, values[next]);
                        next += 1;
                    }
                }
                // the address of a copy the caller made, in memory or on the stack
                ArgAbi::IndirectCopy | ArgAbi::StackCopy(_) => {
                    let dst = self.local_addr(local);
                    let size = self.unit.layouts.of(pty).size;
                    self.copy_bytes(dst, values[next], size);
                    next += 1;
                }
            }
        }
    }

    /// Return from a C entry: the result in registers as C expects, or written through the
    /// pointer the caller passed.
    fn return_c(&mut self, sig: &CSig, ret: &Ty) {
        match &sig.ret {
            RetAbi::Void => {
                self.b.ins().return_(&[]);
            }
            RetAbi::Scalar(p) => {
                let v = self.load_local(0, p.value_type);
                self.b.ins().return_(&[v]);
            }
            RetAbi::Direct(pieces) => {
                let src = self.local_addr(0);
                let values: Vec<Value> =
                    pieces.iter().map(|piece| self.load_piece(src, piece)).collect();
                self.b.ins().return_(&values);
            }
            RetAbi::Sret => {
                let src = self.local_addr(0);
                let size = self.unit.layouts.of(ret).size;
                let dst = self.sret.expect("sret pointer");
                self.copy_bytes(dst, src, size);
                self.b.ins().return_(&[]);
            }
        }
    }

    fn trap(&mut self) {
        self.b.ins().trap(TrapCode::unwrap_user(1));
    }

    fn offset(&mut self, addr: Value, by: u64) -> Value {
        if by == 0 { addr } else { self.b.ins().iadd_imm_s(addr, by as i64) }
    }

    /// Copy `size` bytes; small copies are expanded inline.
    fn copy_bytes(&mut self, dst: Value, src: Value, size: u64) {
        if size == 0 {
            return;
        }
        if size <= 64 {
            let mut off = 0u64;
            for (width, ty) in [(8, types::I64), (4, types::I32), (2, types::I16), (1, types::I8)] {
                while size - off >= width {
                    let v = self.b.ins().load(ty, Self::flags(), src, off as i32);
                    self.b.ins().store(Self::flags(), v, dst, off as i32);
                    off += width;
                }
            }
            return;
        }
        let config = self.unit.module.target_config();
        let n = self.b.ins().iconst(self.unit.ptr, size as i64);
        self.b.call_memcpy(config, dst, src, n);
    }

    /// Zeroes the storage of a local that was moved out of, in a development build. The leak
    /// check reads the stack, and would take the pointers left there for references.
    fn scrub(&mut self, local: u32) {
        let LocalStorage::Slot(slot) = self.slots[local as usize] else { return };
        if !self.config.development {
            return;
        }
        let parts = pointer_parts(&mut self.unit.layouts, &self.body.locals[local as usize].ty);
        let mut zeros: [Option<Value>; 4] = [None; 4];
        for (start, size) in parts {
            if size > 64 {
                let config = self.unit.module.target_config();
                let addr = self.local_addr(local);
                let addr = self.offset(addr, start);
                let zero = self.iconst(types::I8, 0);
                let n = self.b.ins().iconst(self.unit.ptr, size as i64);
                self.b.call_memset(config, addr, zero, n);
                continue;
            }
            let mut off = 0u64;
            for (i, (width, ty)) in
                [(8, types::I64), (4, types::I32), (2, types::I16), (1, types::I8)]
                    .into_iter()
                    .enumerate()
            {
                while size - off >= width {
                    let zero = *zeros[i].get_or_insert_with(|| self.b.ins().iconst(ty, 0));
                    self.b.ins().stack_store(self.unit.ptr, zero, slot, (start + off) as i32);
                    off += width;
                }
            }
        }
    }

    /// Fills the storage of a local whose scope ended, in a development build, so that a
    /// reference into it reads the same every time, rather than the old value.
    fn poison(&mut self, local: u32) {
        let LocalStorage::Slot(slot) = self.slots[local as usize] else { return };
        if !self.config.development {
            return;
        }
        let size = self.unit.layouts.of(&self.body.locals[local as usize].ty).size;
        if size > 64 {
            let config = self.unit.module.target_config();
            let addr = self.local_addr(local);
            let byte = self.iconst(types::I8, i128::from(DEAD_BYTE));
            let n = self.b.ins().iconst(self.unit.ptr, size as i64);
            self.b.call_memset(config, addr, byte, n);
            return;
        }
        let mut off = 0u64;
        for (width, ty) in [(8, types::I64), (4, types::I32), (2, types::I16), (1, types::I8)] {
            let mut fill = None;
            while size - off >= width {
                // `iconst` keeps the bytes that the width has
                let value = *fill
                    .get_or_insert_with(|| self.iconst(ty, i128::from_ne_bytes([DEAD_BYTE; 16])));
                self.b.ins().stack_store(self.unit.ptr, value, slot, off as i32);
                off += width;
            }
        }
    }

    fn local_addr(&mut self, local: u32) -> Value {
        match self.slots[local as usize] {
            LocalStorage::Slot(slot) => self.b.ins().stack_addr(self.unit.ptr, slot, 0),
            LocalStorage::Var(..) => {
                unreachable!("promoted SSA temporary cannot have its address taken")
            }
        }
    }

    fn place_addr(&mut self, place: &Place) -> (Value, Ty) {
        let (mut addr, mut ty, projs) = if matches!(place.proj.first(), Some(Proj::Deref))
            && let LocalStorage::Var(var, _) = self.slots[place.local as usize]
        {
            let ptr_ty = &self.body.locals[place.local as usize].ty;
            let inner_ty = step_ty(ptr_ty, &Proj::Deref, self.unit.env);
            (self.b.use_var(var), inner_ty, &place.proj[1..])
        } else {
            (
                self.local_addr(place.local),
                self.body.locals[place.local as usize].ty.clone(),
                place.proj.as_slice(),
            )
        };
        for proj in projs {
            match proj {
                Proj::Field(i) => {
                    let off = self.unit.layouts.field_offset(&ty, None, *i);
                    addr = self.offset(addr, off);
                }
                Proj::VariantField(v, i) => {
                    let off = self.unit.layouts.field_offset(&ty, Some(*v), *i);
                    addr = self.offset(addr, off);
                }
                Proj::Deref => {
                    addr = self.b.ins().load(self.unit.ptr, Self::flags(), addr, 0);
                }
                Proj::Index(l) => {
                    let idx = self.load_local(*l, types::I64);
                    let (base, elem) = match &ty {
                        Ty::Array(elem, _) => (addr, (**elem).clone()),
                        Ty::Slice(elem, _) => (
                            self.b.ins().load(self.unit.ptr, Self::flags(), addr, 0),
                            (**elem).clone(),
                        ),
                        _ => (self.b.ins().load(self.unit.ptr, Self::flags(), addr, 0), Ty::U8),
                    };
                    let size = self.unit.layouts.of(&elem).size;
                    let scaled = self.b.ins().imul_imm_s(idx, size as i64);
                    addr = self.b.ins().iadd(base, scaled);
                }
            }
            ty = step_ty(&ty, proj, self.unit.env);
        }
        (addr, ty)
    }

    fn op_ty(&self, op: &Operand) -> Ty {
        operand_ty(&self.body.locals, op, self.unit.env)
    }

    fn iconst(&mut self, ty: Type, value: i128) -> Value {
        let bits = ty.bits();
        let masked = if bits >= 64 { value as u64 } else { (value as u64) & ((1u64 << bits) - 1) };
        self.b.ins().iconst(ty, masked as i64)
    }

    fn func_addr(&mut self, inst: &Instance) -> Result<Value, String> {
        let id = self.unit.func_for(inst)?;
        let fref = self.func_ref(id);
        Ok(self.b.ins().func_addr(self.unit.ptr, fref))
    }

    fn data_addr(&mut self, bytes: &[u8]) -> Result<Value, String> {
        let id = self.unit.string_data(bytes)?;
        let gv = self.data_gv(id);
        Ok(self.b.ins().symbol_value(self.unit.ptr, gv))
    }

    /// The address and length of the bytes of a `str` constant or of an included file.
    fn const_bytes(&mut self, op: &Operand) -> Result<Option<(Value, u64)>, String> {
        let (id, len) = match op {
            Operand::Const(Const::Str(s)) => (self.unit.string_data(s.as_bytes())?, s.len() as u64),
            Operand::Const(Const::Include { hash, len, .. }) => {
                (self.unit.included_data(hash)?, *len)
            }
            _ => return Ok(None),
        };
        let gv = self.data_gv(id);
        Ok(Some((self.b.ins().symbol_value(self.unit.ptr, gv), len)))
    }

    /// Value of a scalar operand.
    fn scalar(&mut self, op: &Operand) -> Result<Value, String> {
        match op {
            Operand::Copy(place) | Operand::Move(place) => {
                if place.proj.is_empty()
                    && let LocalStorage::Var(var, _) = self.slots[place.local as usize]
                {
                    return Ok(self.b.use_var(var));
                }
                let (addr, ty) = self.place_addr(place);
                let Some(t) = self.unit.scalar_type(&ty) else {
                    return Err(format!(
                        "internal error: expected a scalar, found `{}`",
                        self.unit.env.display(&ty, &[])
                    ));
                };
                Ok(self.b.ins().load(t, Self::flags(), addr, 0))
            }
            Operand::Const(c) => match c {
                Const::Int(v, ty) => match self.unit.scalar_type(ty) {
                    Some(t) if t.is_int() => Ok(self.iconst(t, *v)),
                    Some(t) if t == types::F32 => Ok(self.b.ins().f32const(*v as f32)),
                    Some(_) => Ok(self.b.ins().f64const(*v as f64)),
                    None => Err("internal error: integer constant of non-scalar type".into()),
                },
                Const::Float(bits, ty) => {
                    let v = f64::from_bits(*bits);
                    if *ty == Ty::Float(FloatTy::F32) {
                        Ok(self.b.ins().f32const(v as f32))
                    } else {
                        Ok(self.b.ins().f64const(v))
                    }
                }
                Const::Bool(v) => Ok(self.b.ins().iconst(types::I8, *v as i64)),
                Const::DebugAssertions => {
                    Ok(self.b.ins().iconst(types::I8, self.config.debug_assertions as i64))
                }
                Const::DevelopmentBuild => {
                    Ok(self.b.ins().iconst(types::I8, self.config.development as i64))
                }
                // folded by monomorphisation; the answers that are always safe otherwise
                Const::NeedsDrop(_) => Ok(self.b.ins().iconst(types::I8, 1)),
                Const::IsCopy(_) => Ok(self.b.ins().iconst(types::I8, 0)),
                // always folded by monomorphisation, which knows every type by now
                Const::TypeId(_) | Const::TypeName(_) => {
                    Err("type_id/type_name of a type not known when compiled".into())
                }
                Const::Char(c) => Ok(self.b.ins().iconst(types::I32, *c as i64)),
                Const::Null(_) => Ok(self.b.ins().iconst(self.unit.ptr, 0)),
                Const::SizeOf(ty) => {
                    let size = self.unit.layouts.of(ty).size;
                    Ok(self.b.ins().iconst(types::I64, size as i64))
                }
                Const::AlignOf(ty) => {
                    let align = self.unit.layouts.of(ty).align;
                    Ok(self.b.ins().iconst(types::I64, align as i64))
                }
                Const::Fn(id, targs) => {
                    let inst = ebe_mir::fn_value(Instance::Fn(*id, targs.clone()), self.unit.env);
                    self.func_addr(&inst)
                }
                Const::TypeInfo(ty) => {
                    let symbol = Instance::TypeInfo(ty.clone()).symbol(self.unit.env);
                    let id = self.unit.static_for(&symbol)?;
                    let gv = self.data_gv(id);
                    Ok(self.b.ins().symbol_value(self.unit.ptr, gv))
                }
                Const::SchemaInfo(ty) => {
                    let symbol = Instance::SchemaInfo(ty.clone()).symbol(self.unit.env);
                    let id = self.unit.static_for(&symbol)?;
                    let gv = self.data_gv(id);
                    Ok(self.b.ins().symbol_value(self.unit.ptr, gv))
                }
                Const::ApiInfo(api_id) => {
                    let symbol = Instance::ApiInfo(*api_id).symbol(self.unit.env);
                    let id = self.unit.static_for(&symbol)?;
                    let gv = self.data_gv(id);
                    Ok(self.b.ins().symbol_value(self.unit.ptr, gv))
                }
                Const::AppInfo(field) => {
                    let symbol = Instance::AppInfo(*field).symbol(self.unit.env);
                    let id = self.unit.static_for(&symbol)?;
                    let gv = self.data_gv(id);
                    Ok(self.b.ins().symbol_value(self.unit.ptr, gv))
                }
                Const::ConstData(def) => {
                    let symbol = Instance::ConstData(*def).symbol(self.unit.env);
                    let id = self.unit.static_for(&symbol)?;
                    let gv = self.data_gv(id);
                    Ok(self.b.ins().symbol_value(self.unit.ptr, gv))
                }
                Const::ConstBlock(def, targs) => {
                    let symbol = Instance::ConstBlock(*def, targs.clone()).symbol(self.unit.env);
                    let id = self.unit.static_for(&symbol)?;
                    let gv = self.data_gv(id);
                    Ok(self.b.ins().symbol_value(self.unit.ptr, gv))
                }
                Const::StaticData(def) => {
                    let symbol = Instance::StaticData(*def).symbol(self.unit.env);
                    let id = self.unit.static_for(&symbol)?;
                    let gv = self.data_gv(id);
                    Ok(self.b.ins().symbol_value(self.unit.ptr, gv))
                }
                Const::Vtable(ty, dynamic) => {
                    let symbol =
                        Instance::Vtable(ty.clone(), dynamic.clone()).symbol(self.unit.env);
                    let id = self.unit.static_for(&symbol)?;
                    let gv = self.data_gv(id);
                    Ok(self.b.ins().symbol_value(self.unit.ptr, gv))
                }
                Const::StaticBlock(def) => {
                    let symbol = Instance::Static(*def).symbol(self.unit.env);
                    let id = self.unit.static_for(&symbol)?;
                    let gv = self.data_gv(id);
                    Ok(self.b.ins().symbol_value(self.unit.ptr, gv))
                }
                Const::Counters(symbol) => {
                    let id = self.unit.static_for(symbol)?;
                    let gv = self.data_gv(id);
                    Ok(self.b.ins().symbol_value(self.unit.ptr, gv))
                }
                Const::Closure { def, targs, params, ret } => self.func_addr(&Instance::Closure {
                    def: *def,
                    targs: targs.clone(),
                    params: params.clone(),
                    ret: ret.clone(),
                }),
                Const::VariantCtor(adt, targs, v) => {
                    let inst =
                        ebe_mir::fn_value(Instance::Ctor(*adt, targs.clone(), *v), self.unit.env);
                    self.func_addr(&inst)
                }
                Const::CStr(s) => {
                    let mut bytes = s.clone();
                    bytes.push(0);
                    self.data_addr(&bytes)
                }
                Const::Str(_) | Const::Include { .. } | Const::Unit => {
                    Err("internal error: aggregate constant used as a scalar".into())
                }
            },
        }
    }

    /// Address of the memory holding a non-scalar operand.
    fn aggregate_addr(&mut self, op: &Operand) -> Result<Value, String> {
        match op {
            Operand::Copy(place) | Operand::Move(place) => Ok(self.place_addr(place).0),
            Operand::Const(Const::Str(_) | Const::Include { .. }) => {
                let slot = self.b.create_sized_stack_slot(StackSlotData::new(
                    StackSlotKind::ExplicitSlot,
                    2 * ptr_size() as u32,
                    3,
                ));
                let (data, len) = self.const_bytes(op)?.expect("bytes of a constant");
                self.b.ins().stack_store(self.unit.ptr, data, slot, 0);
                let len = self.b.ins().iconst(types::I64, len as i64);
                self.b.ins().stack_store(self.unit.ptr, len, slot, ptr_size() as i32);
                Ok(self.b.ins().stack_addr(self.unit.ptr, slot, 0))
            }
            Operand::Const(_) => {
                // zero-sized constant such as `()`
                Ok(self.b.ins().iconst(self.unit.ptr, 0))
            }
        }
    }

    /// Store an operand of any type at `dst`.
    fn write(&mut self, dst: Value, op: &Operand) -> Result<(), String> {
        let ty = self.op_ty(op);
        if self.unit.scalar_type(&ty).is_some() {
            let v = self.scalar(op)?;
            self.b.ins().store(Self::flags(), v, dst, 0);
            return Ok(());
        }
        let size = self.unit.layouts.of(&ty).size;
        if size == 0 {
            return Ok(());
        }
        if let Some((data, len)) = self.const_bytes(op)? {
            self.b.ins().store(Self::flags(), data, dst, 0);
            let len = self.b.ins().iconst(types::I64, len as i64);
            self.b.ins().store(Self::flags(), len, dst, ptr_size() as i32);
            return Ok(());
        }
        let src = self.aggregate_addr(op)?;
        self.copy_bytes(dst, src, size);
        Ok(())
    }

    fn resize(&mut self, v: Value, from_bits: u32, to: Type, signed: bool) -> Value {
        let to_bits = to.bits();
        if to_bits == from_bits {
            v
        } else if to_bits > from_bits {
            if signed { self.b.ins().sextend(to, v) } else { self.b.ins().uextend(to, v) }
        } else {
            self.b.ins().ireduce(to, v)
        }
    }

    fn cast(&mut self, v: Value, from: &Ty, to: &Ty) -> Result<Value, String> {
        let Some(to_t) = self.unit.scalar_type(to) else {
            return Err("internal error: cast to a non-scalar type".into());
        };
        let from_int = |ty: &Ty| -> Option<(u32, bool)> {
            match ty {
                Ty::Int(i) => Some((i.bits(), i.signed())),
                Ty::Bool => Some((8, false)),
                Ty::Char => Some((32, false)),
                Ty::Ptr(_) | Ty::Ref(..) | Ty::FnPtr(..) => Some((64, false)),
                _ => None,
            }
        };
        Ok(match (from, to) {
            (Ty::Float(a), Ty::Float(b)) => match (a, b) {
                (FloatTy::F32, FloatTy::F64) => self.b.ins().fpromote(types::F64, v),
                (FloatTy::F64, FloatTy::F32) => self.b.ins().fdemote(types::F32, v),
                _ => v,
            },
            (Ty::Float(_), Ty::Int(i)) => {
                if i.signed() {
                    self.b.ins().fcvt_to_sint_sat(to_t, v)
                } else {
                    self.b.ins().fcvt_to_uint_sat(to_t, v)
                }
            }
            (Ty::Int(i), Ty::Float(_)) => {
                if i.signed() {
                    self.b.ins().fcvt_from_sint(to_t, v)
                } else {
                    self.b.ins().fcvt_from_uint(to_t, v)
                }
            }
            _ => match from_int(from) {
                Some((bits, signed)) if to_t.is_int() => self.resize(v, bits, to_t, signed),
                _ => v,
            },
        })
    }

    /// `a % b` for floats: a call of the C library's `fmod` or `fmodf`, which the core
    /// library links for `rem_euclid` on every target.
    fn float_rem(&mut self, a: Value, b: Value) -> Value {
        let ty = self.b.func.dfg.value_type(a);
        let symbol = if ty == types::F32 { "fmodf" } else { "fmod" };
        let id = match self.unit.funcs.get(symbol) {
            Some(&id) => id,
            None => {
                let mut sig = self.unit.module.make_signature();
                sig.params.extend([AbiParam::new(ty), AbiParam::new(ty)]);
                sig.returns.push(AbiParam::new(ty));
                let id = self
                    .unit
                    .module
                    .declare_function(symbol, Linkage::Import, &sig)
                    .expect("`fmod` is declared with the signature C gives it");
                self.unit.funcs.insert(symbol.to_string(), id);
                id
            }
        };
        let callee = self.func_ref(id);
        let call = self.b.ins().call(callee, &[a, b]);
        self.b.inst_results(call)[0]
    }

    fn binop(&mut self, op: BinOp, ty: &Ty, a: Value, b: Value) -> Value {
        if let Ty::Float(_) = ty {
            let cmp = |cc| cc;
            return match op {
                BinOp::Add => self.b.ins().fadd(a, b),
                BinOp::Sub => self.b.ins().fsub(a, b),
                BinOp::Mul => self.b.ins().fmul(a, b),
                BinOp::Div => self.b.ins().fdiv(a, b),
                BinOp::Eq => self.b.ins().fcmp(cmp(FloatCC::Equal), a, b),
                BinOp::Ne => self.b.ins().fcmp(cmp(FloatCC::NotEqual), a, b),
                BinOp::Lt => self.b.ins().fcmp(cmp(FloatCC::LessThan), a, b),
                BinOp::Le => self.b.ins().fcmp(cmp(FloatCC::LessThanOrEqual), a, b),
                BinOp::Gt => self.b.ins().fcmp(cmp(FloatCC::GreaterThan), a, b),
                BinOp::Ge => self.b.ins().fcmp(cmp(FloatCC::GreaterThanOrEqual), a, b),
                // Bit operations are rejected for floats by the type checker. The remainder
                // is C's `fmod`: exact, with the sign of `a`. `a - trunc(a / b) * b` is not,
                // since the quotient is rounded before it is truncated.
                BinOp::Rem => self.float_rem(a, b),
                _ => a,
            };
        }
        let signed = matches!(ty, Ty::Int(i) if i.signed());
        match op {
            BinOp::Add => self.b.ins().iadd(a, b),
            BinOp::Sub => self.b.ins().isub(a, b),
            BinOp::Mul => self.b.ins().imul(a, b),
            BinOp::Div if signed => self.b.ins().sdiv(a, b),
            BinOp::Div => self.b.ins().udiv(a, b),
            BinOp::Rem if signed => self.b.ins().srem(a, b),
            BinOp::Rem => self.b.ins().urem(a, b),
            BinOp::BitAnd => self.b.ins().band(a, b),
            BinOp::BitOr => self.b.ins().bor(a, b),
            BinOp::BitXor => self.b.ins().bxor(a, b),
            BinOp::Shl => self.b.ins().ishl(a, b),
            BinOp::Shr if signed => self.b.ins().sshr(a, b),
            BinOp::Shr => self.b.ins().ushr(a, b),
            BinOp::Eq => self.b.ins().icmp(IntCC::Equal, a, b),
            BinOp::Ne => self.b.ins().icmp(IntCC::NotEqual, a, b),
            BinOp::Lt if signed => self.b.ins().icmp(IntCC::SignedLessThan, a, b),
            BinOp::Lt => self.b.ins().icmp(IntCC::UnsignedLessThan, a, b),
            BinOp::Le if signed => self.b.ins().icmp(IntCC::SignedLessThanOrEqual, a, b),
            BinOp::Le => self.b.ins().icmp(IntCC::UnsignedLessThanOrEqual, a, b),
            BinOp::Gt if signed => self.b.ins().icmp(IntCC::SignedGreaterThan, a, b),
            BinOp::Gt => self.b.ins().icmp(IntCC::UnsignedGreaterThan, a, b),
            BinOp::Ge if signed => self.b.ins().icmp(IntCC::SignedGreaterThanOrEqual, a, b),
            BinOp::Ge => self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, a, b),
        }
    }

    fn assign(&mut self, dest: &Place, rvalue: &Rvalue) -> Result<(), String> {
        let (target, dty) = if dest.proj.is_empty()
            && let LocalStorage::Var(var, dst_ty) = self.slots[dest.local as usize]
        {
            (Dest::Var(var, dst_ty), self.body.locals[dest.local as usize].ty.clone())
        } else {
            let (addr, ty) = self.place_addr(dest);
            (Dest::Addr(addr), ty)
        };
        let store = |cx: &mut Self, v: Value| {
            cx.store_dest(target, v);
        };
        match rvalue {
            Rvalue::Use(op) => match target {
                Dest::Var(..) => {
                    let op_ty = self.op_ty(op);
                    if self.unit.scalar_type(&op_ty).is_some() {
                        let v = self.scalar(op)?;
                        self.store_dest(target, v);
                    }
                }
                Dest::Addr(daddr) => self.write(daddr, op)?,
            },
            Rvalue::Ref(place) => {
                // `&*p` of a pointer to a `dyn` value is that pointer: the address alone
                // would leave the table behind
                if let Some((Proj::Deref, before)) = place.proj.split_last() {
                    let pointer = Place { local: place.local, proj: before.to_vec() };
                    // (a thin pointer may have no address: it can be in a register)
                    if ebe_mir::mir::place_ty(&self.body.locals, &pointer, self.unit.env)
                        .is_fat_pointer()
                    {
                        let (from, _) = self.place_addr(&pointer);
                        let Dest::Addr(daddr) = target else {
                            unreachable!("a pointer to a `dyn` value must be in memory");
                        };
                        self.copy_bytes(daddr, from, 2 * ptr_size() as u64);
                        return Ok(());
                    }
                }
                let (addr, _) = self.place_addr(place);
                store(self, addr);
            }
            Rvalue::BinOp(op, a, b) => {
                let ty = self.op_ty(a);
                let va = self.scalar(a)?;
                let vb = self.scalar(b)?;
                let v = self.binop(*op, &ty, va, vb);
                store(self, v);
            }
            Rvalue::UnOp(op, a) => {
                let ty = self.op_ty(a);
                let va = self.scalar(a)?;
                let v = match (op, &ty) {
                    (UnOp::Neg, Ty::Float(_)) => self.b.ins().fneg(va),
                    (UnOp::Neg, _) => self.b.ins().ineg(va),
                    (UnOp::Not, Ty::Bool) => self.b.ins().bxor_imm_u(va, 1),
                    (UnOp::Not, _) => self.b.ins().bnot(va),
                };
                store(self, v);
            }
            Rvalue::Cast(op, from, to) => {
                let v = self.scalar(op)?;
                let v = self.cast(v, from, to)?;
                store(self, v);
            }
            Rvalue::Aggregate { ty, variant, fields } => {
                let Dest::Addr(daddr) = target else {
                    unreachable!("aggregate destination must be in memory");
                };
                if let Some(v) = variant {
                    let tag = self.b.ins().iconst(types::I32, *v as i64);
                    self.b.ins().store(Self::flags(), tag, daddr, 0);
                }
                for (i, f) in fields.iter().enumerate() {
                    let off = self.unit.layouts.field_offset(ty, *variant, i as u32);
                    let dst = self.offset(daddr, off);
                    self.write(dst, f)?;
                }
            }
            Rvalue::Array(elems) => {
                let Dest::Addr(daddr) = target else {
                    unreachable!("array destination must be in memory");
                };
                let size = match &dty {
                    Ty::Array(elem, _) => self.unit.layouts.of(elem).size,
                    _ => 0,
                };
                for (i, e) in elems.iter().enumerate() {
                    let dst = self.offset(daddr, size * i as u64);
                    self.write(dst, e)?;
                }
            }
            Rvalue::Repeat(op, n) => {
                let Dest::Addr(daddr) = target else {
                    unreachable!("repeat destination must be in memory");
                };
                let size = self.unit.layouts.of(&self.op_ty(op)).size;
                if size > 0 && *n > 0 {
                    // write the first element, then copy it forward in a loop
                    self.write(daddr, op)?;
                    let counter = self.b.create_sized_stack_slot(StackSlotData::new(
                        StackSlotKind::ExplicitSlot,
                        8,
                        3,
                    ));
                    let one = self.b.ins().iconst(types::I64, 1);
                    self.b.ins().stack_store(self.unit.ptr, one, counter, 0);
                    let head = self.b.create_block();
                    let body = self.b.create_block();
                    let done = self.b.create_block();
                    self.b.ins().jump(head, &[]);
                    self.b.switch_to_block(head);
                    let i = self.b.ins().stack_load(self.unit.ptr, types::I64, counter, 0);
                    let more = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, i, *n as i64);
                    self.b.ins().brif(more, body, &[], done, &[]);
                    self.b.switch_to_block(body);
                    let off = self.b.ins().imul_imm_s(i, size as i64);
                    let dst = self.b.ins().iadd(daddr, off);
                    self.copy_bytes(dst, daddr, size);
                    let next = self.b.ins().iadd_imm_s(i, 1);
                    self.b.ins().stack_store(self.unit.ptr, next, counter, 0);
                    self.b.ins().jump(head, &[]);
                    self.b.switch_to_block(done);
                }
            }
            Rvalue::Discriminant(place) => {
                let (addr, _) = self.place_addr(place);
                let v = self.b.ins().load(types::I32, Self::flags(), addr, 0);
                store(self, v);
            }
            Rvalue::Len(place) => {
                let (addr, ty) = self.place_addr(place);
                let v = match ty {
                    Ty::Array(_, n) => self.b.ins().iconst(types::I64, n as i64),
                    _ => self.b.ins().load(types::I64, Self::flags(), addr, ptr_size() as i32),
                };
                store(self, v);
            }
            Rvalue::DataPtr(op) => {
                let v = match op {
                    Operand::Const(Const::Str(_) | Const::Include { .. }) => {
                        self.const_bytes(op)?.expect("bytes of a constant").0
                    }
                    _ => {
                        let addr = self.aggregate_addr(op)?;
                        self.b.ins().load(self.unit.ptr, Self::flags(), addr, 0)
                    }
                };
                store(self, v);
            }
            Rvalue::Unsize(op, from, to) => {
                let Dest::Addr(daddr) = target else {
                    unreachable!("a pointer to a `dyn` value must be in memory");
                };
                let (data, table) = match (from, to) {
                    // the value has a table already, and that names the one of the supertrait
                    (Ty::Dyn(source), Ty::Dyn(dynamic)) => {
                        let slot =
                            ebe_mir::dynamic::supertrait_slot(self.unit.env, source, dynamic)?;
                        let addr = self.aggregate_addr(op)?;
                        let data = self.b.ins().load(self.unit.ptr, Self::flags(), addr, 0);
                        let held = self.b.ins().load(
                            self.unit.ptr,
                            Self::flags(),
                            addr,
                            ptr_size() as i32,
                        );
                        let table = match slot {
                            Some(slot) => {
                                let at = (slot as u64 * ptr_size() as u64) as i32;
                                self.b.ins().load(self.unit.ptr, Self::flags(), held, at)
                            }
                            None => held,
                        };
                        (data, table)
                    }
                    _ => {
                        let table = Operand::Const(Const::Vtable(from.clone(), to.clone()));
                        (self.scalar(op)?, self.scalar(&table)?)
                    }
                };
                self.b.ins().store(Self::flags(), data, daddr, 0);
                self.b.ins().store(Self::flags(), table, daddr, ptr_size() as i32);
            }
            Rvalue::MakeSlice { ptr, len } => {
                let Dest::Addr(daddr) = target else {
                    unreachable!("slice destination must be in memory");
                };
                let p = self.scalar(ptr)?;
                let n = self.scalar(len)?;
                self.b.ins().store(Self::flags(), p, daddr, 0);
                self.b.ins().store(Self::flags(), n, daddr, ptr_size() as i32);
            }
            Rvalue::PtrOffset { ptr, offset, elem } => {
                let p = self.scalar(ptr)?;
                let n = self.scalar(offset)?;
                let size = self.unit.layouts.of(elem).size;
                let scaled = self.b.ins().imul_imm_s(n, size as i64);
                let v = self.b.ins().iadd(p, scaled);
                store(self, v);
            }
            Rvalue::Atomic { op, ty, ptr, args } => {
                let Some(mem) = self.unit.scalar_type(ty).filter(|t| t.is_int()) else {
                    return Err(
                        "internal error: atomic operation on a value that is not an integer".into(),
                    );
                };
                let p = self.scalar(ptr)?;
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.scalar(arg)?);
                }
                let rmw = |cx: &mut Self, how: AtomicRmwOp| {
                    cx.b.ins().atomic_rmw(mem, Self::flags(), how, p, values[0])
                };
                let before = match op {
                    AtomicOp::Load => Some(self.b.ins().atomic_load(mem, Self::flags(), p)),
                    AtomicOp::Store => {
                        self.b.ins().atomic_store(Self::flags(), values[0], p);
                        None
                    }
                    AtomicOp::Cas => {
                        Some(self.b.ins().atomic_cas(Self::flags(), p, values[0], values[1]))
                    }
                    AtomicOp::Swap => Some(rmw(self, AtomicRmwOp::Xchg)),
                    AtomicOp::Add => Some(rmw(self, AtomicRmwOp::Add)),
                    AtomicOp::Sub => Some(rmw(self, AtomicRmwOp::Sub)),
                    AtomicOp::And => Some(rmw(self, AtomicRmwOp::And)),
                    AtomicOp::Or => Some(rmw(self, AtomicRmwOp::Or)),
                    AtomicOp::Xor => Some(rmw(self, AtomicRmwOp::Xor)),
                };
                if let Some(v) = before {
                    store(self, v);
                }
            }
            Rvalue::Int { op, ty, args } => {
                let Ty::Int(int) = ty else {
                    return Err(
                        "internal error: an integer operation on a value that is not an integer"
                            .into(),
                    );
                };
                let a = self.scalar(&args[0])?;
                let b = match args.get(1) {
                    Some(arg) => Some(self.scalar(arg)?),
                    None => None,
                };
                let v = self.int_op(*op, *int, a, b);
                store(self, v);
            }
            Rvalue::Simd { op, ty, args } => {
                let Dest::Addr(daddr) = target else {
                    return Err("internal error: a SIMD value outside memory".into());
                };
                let v = self.simd_op(*op, ty, &dty, args)?;
                self.b.ins().store(Self::flags(), v, daddr, 0);
            }
            Rvalue::FrameAddress => {
                let v = self.b.ins().get_frame_pointer(self.unit.ptr);
                store(self, v);
            }
        }
        Ok(())
    }

    /// A SIMD operation on values of the `#[simd]` struct `ty`, giving a vector to store in a
    /// value of type `rty`. Operands are loaded from memory as vectors: a `#[simd]` struct
    /// is four lanes side by side.
    fn simd_op(
        &mut self,
        op: SimdOp,
        ty: &Ty,
        rty: &Ty,
        args: &[Operand],
    ) -> Result<Value, String> {
        let lanes = Lanes::of(self.unit.env, ty)?;
        let vty = if lanes == Lanes::F32 { types::F32X4 } else { types::I32X4 };
        let load = |cx: &mut Self, op: &Operand, t: Type| -> Result<Value, String> {
            let addr = cx.aggregate_addr(op)?;
            Ok(cx.b.ins().load(t, Self::flags(), addr, 0))
        };
        if op == SimdOp::Splat {
            let x = self.scalar(&args[0])?;
            return Ok(self.b.ins().splat(vty, x));
        }
        if op == SimdOp::Bits {
            return load(self, &args[0], types::I32X4);
        }
        if op == SimdOp::Select {
            // the mask has lanes as wide as the values': its bits pick theirs
            let m = load(self, &args[0], vty)?;
            let a = load(self, &args[1], vty)?;
            let b = load(self, &args[2], vty)?;
            return Ok(self.b.ins().bitselect(m, a, b));
        }
        let mut vs = Vec::with_capacity(args.len());
        for a in args {
            vs.push(load(self, a, vty)?);
        }
        let a = vs[0];
        let float = lanes == Lanes::F32;
        let signed = lanes == Lanes::I32;
        let ins = self.b.ins();
        let v = match op {
            SimdOp::Cast => {
                let to = Lanes::of(self.unit.env, rty)?;
                match (lanes, to) {
                    (Lanes::F32, Lanes::I32) => self.b.ins().fcvt_to_sint_sat(types::I32X4, a),
                    (Lanes::F32, Lanes::U32) => self.b.ins().fcvt_to_uint_sat(types::I32X4, a),
                    (Lanes::I32, Lanes::F32) => self.b.ins().fcvt_from_sint(types::F32X4, a),
                    (Lanes::U32, Lanes::F32) => self.b.ins().fcvt_from_uint(types::F32X4, a),
                    // the same bits
                    _ => a,
                }
            }
            SimdOp::Add if float => ins.fadd(a, vs[1]),
            SimdOp::Add => ins.iadd(a, vs[1]),
            SimdOp::Sub if float => ins.fsub(a, vs[1]),
            SimdOp::Sub => ins.isub(a, vs[1]),
            SimdOp::Mul if float => ins.fmul(a, vs[1]),
            SimdOp::Mul => ins.imul(a, vs[1]),
            SimdOp::Div => ins.fdiv(a, vs[1]),
            SimdOp::Min if float => ins.fmin(a, vs[1]),
            SimdOp::Min if signed => ins.smin(a, vs[1]),
            SimdOp::Min => ins.umin(a, vs[1]),
            SimdOp::Max if float => ins.fmax(a, vs[1]),
            SimdOp::Max if signed => ins.smax(a, vs[1]),
            SimdOp::Max => ins.umax(a, vs[1]),
            SimdOp::And => ins.band(a, vs[1]),
            SimdOp::Or => ins.bor(a, vs[1]),
            SimdOp::Xor => ins.bxor(a, vs[1]),
            SimdOp::Neg if float => ins.fneg(a),
            SimdOp::Neg => ins.ineg(a),
            SimdOp::Abs if float => ins.fabs(a),
            // an unsigned lane is its own size
            SimdOp::Abs if signed => ins.iabs(a),
            SimdOp::Abs => a,
            SimdOp::Sqrt => ins.sqrt(a),
            SimdOp::Floor => ins.floor(a),
            SimdOp::Ceil => ins.ceil(a),
            SimdOp::Trunc => ins.trunc(a),
            SimdOp::RoundEven => ins.nearest(a),
            SimdOp::MulAdd => {
                let product = ins.fmul(a, vs[1]);
                self.b.ins().fadd(product, vs[2])
            }
            SimdOp::Eq | SimdOp::Ne | SimdOp::Lt | SimdOp::Le | SimdOp::Gt | SimdOp::Ge
                if float =>
            {
                let cc = match op {
                    SimdOp::Eq => FloatCC::Equal,
                    SimdOp::Ne => FloatCC::NotEqual,
                    SimdOp::Lt => FloatCC::LessThan,
                    SimdOp::Le => FloatCC::LessThanOrEqual,
                    SimdOp::Gt => FloatCC::GreaterThan,
                    _ => FloatCC::GreaterThanOrEqual,
                };
                ins.fcmp(cc, a, vs[1])
            }
            SimdOp::Eq | SimdOp::Ne | SimdOp::Lt | SimdOp::Le | SimdOp::Gt | SimdOp::Ge => {
                let cc = match (op, signed) {
                    (SimdOp::Eq, _) => IntCC::Equal,
                    (SimdOp::Ne, _) => IntCC::NotEqual,
                    (SimdOp::Lt, true) => IntCC::SignedLessThan,
                    (SimdOp::Lt, false) => IntCC::UnsignedLessThan,
                    (SimdOp::Le, true) => IntCC::SignedLessThanOrEqual,
                    (SimdOp::Le, false) => IntCC::UnsignedLessThanOrEqual,
                    (SimdOp::Gt, true) => IntCC::SignedGreaterThan,
                    (SimdOp::Gt, false) => IntCC::UnsignedGreaterThan,
                    (_, true) => IntCC::SignedGreaterThanOrEqual,
                    (_, false) => IntCC::UnsignedGreaterThanOrEqual,
                };
                ins.icmp(cc, a, vs[1])
            }
            SimdOp::Splat | SimdOp::Bits | SimdOp::Select => unreachable!("handled above"),
        };
        Ok(v)
    }

    /// The integer operations of `IntOp`, on values of type `int`. Types narrower than 64 bits
    /// are worked out at 64 bits and brought back, so that only instructions every target
    /// has for 64-bit values are used.
    fn int_op(&mut self, op: IntOp, int: IntTy, a: Value, b: Option<Value>) -> Value {
        let bits = int.bits();
        let narrow = self.b.func.dfg.value_type(a);
        let signed = int.signed();
        let widen = |cx: &mut Self, v: Value| {
            if bits >= 64 {
                v
            } else if signed {
                cx.b.ins().sextend(types::I64, v)
            } else {
                cx.b.ins().uextend(types::I64, v)
            }
        };
        let flag = |cx: &mut Self, overflowed: Value| {
            // a `bool` is a byte
            if cx.b.func.dfg.value_type(overflowed) == types::I8 {
                overflowed
            } else {
                cx.b.ins().ireduce(types::I8, overflowed)
            }
        };
        match op {
            IntOp::WrappingAdd => self.b.ins().iadd(a, b.expect("two operands")),
            IntOp::WrappingSub => self.b.ins().isub(a, b.expect("two operands")),
            IntOp::WrappingMul => self.b.ins().imul(a, b.expect("two operands")),
            IntOp::AddOverflows | IntOp::SubOverflows | IntOp::MulOverflows => {
                let b = b.expect("two operands");
                if bits >= 64 {
                    let (_, overflowed) = match (op, signed) {
                        (IntOp::AddOverflows, true) => self.b.ins().sadd_overflow(a, b),
                        (IntOp::AddOverflows, false) => self.b.ins().uadd_overflow(a, b),
                        (IntOp::SubOverflows, true) => self.b.ins().ssub_overflow(a, b),
                        (IntOp::SubOverflows, false) => self.b.ins().usub_overflow(a, b),
                        (_, true) => self.b.ins().smul_overflow(a, b),
                        (_, false) => self.b.ins().umul_overflow(a, b),
                    };
                    return flag(self, overflowed);
                }
                // exact at 64 bits, then: does it fit in the narrow type?
                let (wa, wb) = (widen(self, a), widen(self, b));
                let exact = match op {
                    IntOp::AddOverflows => self.b.ins().iadd(wa, wb),
                    IntOp::SubOverflows => self.b.ins().isub(wa, wb),
                    _ => self.b.ins().imul(wa, wb),
                };
                let cut = self.b.ins().ireduce(narrow, exact);
                let back = widen(self, cut);
                let differs = self.b.ins().icmp(IntCC::NotEqual, exact, back);
                flag(self, differs)
            }
            IntOp::MulHigh => {
                let b = b.expect("two operands");
                if bits >= 64 {
                    return if signed {
                        self.b.ins().smulhi(a, b)
                    } else {
                        self.b.ins().umulhi(a, b)
                    };
                }
                let (wa, wb) = (widen(self, a), widen(self, b));
                let product = self.b.ins().imul(wa, wb);
                let high = if signed {
                    self.b.ins().sshr_imm_u(product, bits as i64)
                } else {
                    self.b.ins().ushr_imm_u(product, bits as i64)
                };
                self.b.ins().ireduce(narrow, high)
            }
            IntOp::LeadingZeros | IntOp::TrailingZeros | IntOp::CountOnes => {
                // counted on the bits of the value as an unsigned number, at 64 bits
                let wide = if bits >= 64 { a } else { self.b.ins().uextend(types::I64, a) };
                let count = match op {
                    IntOp::LeadingZeros => {
                        let n = self.b.ins().clz(wide);
                        if bits >= 64 { n } else { self.b.ins().iadd_imm_s(n, -(64 - bits as i64)) }
                    }
                    IntOp::TrailingZeros => {
                        // a bit just past the top: a zero has as many trailing zeros as bits
                        let capped = if bits >= 64 {
                            wide
                        } else {
                            self.b.ins().bor_imm_u(wide, 1i64 << bits)
                        };
                        self.b.ins().ctz(capped)
                    }
                    _ => self.b.ins().popcnt(wide),
                };
                self.b.ins().ireduce(types::I32, count)
            }
            IntOp::RotateLeft | IntOp::RotateRight => {
                let n = b.expect("two operands");
                // shifts mask their amount to the width, so `n` and `bits - n` are taken modulo it
                let amount = if narrow == types::I32 {
                    n
                } else if narrow.bits() > 32 {
                    self.b.ins().uextend(narrow, n)
                } else {
                    self.b.ins().ireduce(narrow, n)
                };
                let mask = self.b.ins().iconst(narrow, (bits as i64) - 1);
                let amount = self.b.ins().band(amount, mask);
                let width = self.b.ins().iconst(narrow, bits as i64);
                let other = self.b.ins().isub(width, amount);
                let other = self.b.ins().band(other, mask);
                let (first, second) = if op == IntOp::RotateLeft {
                    (self.b.ins().ishl(a, amount), self.b.ins().ushr(a, other))
                } else {
                    (self.b.ins().ushr(a, amount), self.b.ins().ishl(a, other))
                };
                self.b.ins().bor(first, second)
            }
            IntOp::SwapBytes => {
                if bits == 8 {
                    a
                } else {
                    self.b.ins().bswap(a)
                }
            }
        }
    }

    /// Lower call arguments according to the calling convention.
    fn call_args(&mut self, args: &[Operand], ret: &Ty, dest: Dest) -> Result<Vec<Value>, String> {
        let mut values = Vec::with_capacity(args.len() + 1);
        if matches!(self.unit.pass(ret), Pass::Indirect) {
            let Dest::Addr(daddr) = dest else {
                unreachable!("indirect call return must have a memory destination");
            };
            values.push(daddr);
        }
        for arg in args {
            let ty = self.op_ty(arg);
            match self.unit.pass(&ty) {
                Pass::Skip => {}
                Pass::Scalar(_) => values.push(self.scalar(arg)?),
                Pass::Indirect => values.push(self.aggregate_addr(arg)?),
            }
        }
        Ok(values)
    }

    fn finish_call(&mut self, inst: ir::Inst, ret: &Ty, dest: Dest) {
        if self.unit.scalar_type(ret).is_some() {
            let v = self.b.inst_results(inst)[0];
            self.store_dest(dest, v);
        }
    }

    /// One part of a struct as the value it is passed to C as. Only the bytes that belong to
    /// the struct are read.
    fn load_piece(&mut self, addr: Value, piece: &Piece) -> Value {
        let base = piece.offset as i32;
        if piece.ty.is_float() {
            return self.b.ins().load(piece.ty, Self::flags(), addr, base);
        }
        let mut value: Option<Value> = None;
        let mut done = 0u8;
        for (width, ty) in [(8, types::I64), (4, types::I32), (2, types::I16), (1, types::I8)] {
            while piece.bytes - done >= width {
                let mut part = self.b.ins().load(ty, Self::flags(), addr, base + done as i32);
                if width < 8 {
                    part = self.b.ins().uextend(types::I64, part);
                }
                if done > 0 {
                    part = self.b.ins().ishl_imm_u(part, done as i64 * 8);
                }
                value = Some(match value {
                    Some(v) => self.b.ins().bor(v, part),
                    None => part,
                });
                done += width;
            }
        }
        value.unwrap_or_else(|| self.b.ins().iconst(types::I64, 0))
    }

    /// The inverse of `load_piece`: write a value returned by C into a struct.
    fn store_piece(&mut self, addr: Value, piece: &Piece, value: Value) {
        let base = piece.offset as i32;
        if piece.ty.is_float() {
            self.b.ins().store(Self::flags(), value, addr, base);
            return;
        }
        let mut done = 0u8;
        for (width, ty) in [(8, types::I64), (4, types::I32), (2, types::I16), (1, types::I8)] {
            while piece.bytes - done >= width {
                let mut part = value;
                if done > 0 {
                    part = self.b.ins().ushr_imm_u(part, done as i64 * 8);
                }
                if width < 8 {
                    part = self.b.ins().ireduce(ty, part);
                }
                self.b.ins().store(Self::flags(), part, addr, base + done as i32);
                done += width;
            }
        }
    }

    /// Address of the `index`th scratch slot of the current call, at least `size` bytes.
    fn scratch_addr(&mut self, index: usize, size: u32) -> Value {
        let fits = self.scratch.get(index).is_some_and(|(_, have)| *have >= size);
        if !fits {
            let slot = self.b.create_sized_stack_slot(StackSlotData::new(
                StackSlotKind::ExplicitSlot,
                size,
                3,
            ));
            if index < self.scratch.len() {
                self.scratch[index] = (slot, size);
            } else {
                self.scratch.push((slot, size));
            }
        }
        self.b.ins().stack_addr(self.unit.ptr, self.scratch[index].0, 0)
    }

    /// Call an `extern "C"` function, following the platform's C calling convention.
    fn call_extern(&mut self, inst: &Instance, args: &[Operand], dest: Dest) -> Result<(), String> {
        let (params, ret) = inst.signature(self.unit.env, self.unit.lang);
        let sig = self.unit.extern_sig(&params, &ret)?;
        let values = self.c_args(&sig, args, dest)?;
        let id = self.unit.func_for(inst)?;
        let variadic = matches!(inst, Instance::Fn(f, _) if self.unit.env.fn_sig(*f).is_some_and(|s| s.variadic));
        let call = if variadic {
            self.call_variadic(&sig, id, &args[sig.args.len()..], values)?
        } else {
            let fref = self.func_ref(id);
            self.b.ins().call(fref, &values)
        };
        self.c_results(&sig, call, dest);
        Ok(())
    }

    /// Call through a pointer of a C-shaped type, following C's calling convention.
    fn call_c_pointer(
        &mut self,
        f: &Operand,
        params: &[Ty],
        ret: &Ty,
        args: &[Operand],
        dest: Dest,
    ) -> Result<(), String> {
        let sig = self.unit.extern_sig(params, ret)?;
        let values = self.c_args(&sig, args, dest)?;
        let call_conv = self.unit.module.isa().default_call_conv();
        let sigref = self.b.import_signature(sig.signature(call_conv, self.unit.ptr));
        let callee = self.scalar(f)?;
        let call = self.b.ins().call_indirect(sigref, callee, &values);
        self.c_results(&sig, call, dest);
        Ok(())
    }

    /// The values a C call passes: the arguments as `sig` places them.
    fn c_args(&mut self, sig: &CSig, args: &[Operand], dest: Dest) -> Result<Vec<Value>, String> {
        let mut values = Vec::with_capacity(args.len() + 1);
        if sig.ret == RetAbi::Sret {
            let Dest::Addr(daddr) = dest else {
                unreachable!("sret C call must have a memory destination");
            };
            values.push(daddr);
        }
        let mut copies = 0;
        for (arg, abi) in args.iter().zip(&sig.args) {
            match abi {
                ArgAbi::Skip => {}
                ArgAbi::Scalar(_) => values.push(self.scalar(arg)?),
                ArgAbi::Direct { pad, pieces } => {
                    for ty in pad {
                        values.push(if *ty == types::F64 {
                            self.b.ins().f64const(0.0)
                        } else {
                            self.b.ins().iconst(*ty, 0)
                        });
                    }
                    let addr = self.aggregate_addr(arg)?;
                    for piece in pieces {
                        values.push(self.load_piece(addr, piece));
                    }
                }
                ArgAbi::IndirectCopy | ArgAbi::StackCopy(_) => {
                    // C may modify its copy, and a copy on the stack is read in whole
                    // eightbytes: always hand over a private, padded copy.
                    let size = self.unit.layouts.of(&self.op_ty(arg)).size;
                    let src = self.aggregate_addr(arg)?;
                    let copy = self.scratch_addr(copies, size.div_ceil(8) as u32 * 8);
                    copies += 1;
                    self.copy_bytes(copy, src, size);
                    values.push(copy);
                }
            }
        }
        Ok(values)
    }

    /// Store the result of a C call in `dest`.
    fn c_results(&mut self, sig: &CSig, call: ir::Inst, dest: Dest) {
        match &sig.ret {
            RetAbi::Void | RetAbi::Sret => {}
            RetAbi::Scalar(_) => {
                let v = self.b.inst_results(call)[0];
                self.store_dest(dest, v);
            }
            RetAbi::Direct(pieces) => {
                let Dest::Addr(daddr) = dest else {
                    unreachable!("direct aggregate C return must have a memory destination");
                };
                let results = self.b.inst_results(call).to_vec();
                for (piece, value) in pieces.iter().zip(results) {
                    self.store_piece(daddr, piece, value);
                }
            }
        }
    }

    /// Call a C function declared with `...`, passing `extra` after the arguments in
    /// `values`. Each extra argument travels as a whole register or stack slot, as C's
    /// `va_arg` reads it. The declaration only names the fixed parameters, so the call goes
    /// through the function's address with a signature made for this call.
    fn call_variadic(
        &mut self,
        sig: &CSig,
        callee: FuncId,
        extra: &[Operand],
        mut values: Vec<Value>,
    ) -> Result<cranelift_codegen::ir::Inst, String> {
        let call_conv = self.unit.module.isa().default_call_conv();
        let mut call_sig = sig.signature(call_conv, self.unit.ptr);
        let apple_arm64 = self.unit.c_target == Some(CTarget::Aarch64Apple);
        if apple_arm64 && !extra.is_empty() {
            // Apple's ABI puts every extra argument on the stack: fill the eight integer
            // registers the fixed arguments left free, so that the extras come after them
            let used = call_sig
                .params
                .iter()
                .filter(|p| p.value_type.is_int() && p.purpose == ArgumentPurpose::Normal)
                .count();
            for _ in used..8 {
                call_sig.params.push(AbiParam::new(types::I64));
                values.push(self.b.ins().iconst(types::I64, 0));
            }
        }
        for arg in extra {
            let value = self.scalar(arg)?;
            let ty = self.b.func.dfg.value_type(value);
            if ty.is_float() {
                let f64_val =
                    if ty == types::F32 { self.b.ins().fpromote(types::F64, value) } else { value };
                if apple_arm64 {
                    // On Darwin ARM64, variadic arguments are placed in 8-byte stack slots
                    // after the 8 GP register slots, so pass the IEEE-754 bits as I64.
                    let bits = self.b.ins().bitcast(types::I64, Self::flags(), f64_val);
                    call_sig.params.push(AbiParam::new(types::I64));
                    values.push(bits);
                } else {
                    call_sig.params.push(AbiParam::new(types::F64));
                    values.push(f64_val);
                }
                continue;
            }
            let wide = if ty == types::I64 {
                value
            } else if matches!(self.op_ty(arg), Ty::Int(i) if i.signed()) {
                self.b.ins().sextend(types::I64, value)
            } else {
                self.b.ins().uextend(types::I64, value)
            };
            call_sig.params.push(AbiParam::new(types::I64));
            values.push(wide);
        }
        let callee = match self.unit.c_target {
            Some(CTarget::X64SysV) => {
                let xmm_count =
                    call_sig.params.iter().filter(|p| p.value_type.is_float()).count().min(8) as u8;
                self.unit.variadic_thunk(callee, X64Varargs::SysV { xmm_count })?
            }
            Some(CTarget::X64Win) => {
                let mut xmm_mask = 0;
                for (slot, param) in call_sig.params.iter().take(4).enumerate() {
                    if param.value_type.is_float() {
                        xmm_mask |= 1 << slot;
                    }
                }
                if xmm_mask == 0 {
                    callee
                } else {
                    self.unit.variadic_thunk(callee, X64Varargs::Windows { xmm_mask })?
                }
            }
            _ => callee,
        };
        let fref = self.func_ref(callee);
        let sigref = self.b.import_signature(call_sig);
        let addr = self.b.ins().func_addr(self.unit.ptr, fref);
        Ok(self.b.ins().call_indirect(sigref, addr, &values))
    }

    /// Lower a compiler-known scalar math operation to a machine instruction when the
    /// Cranelift instruction has exactly the operation's meaning. Other math operations stay
    /// C calls so their rounding and special-value behavior matches the C library.
    fn try_math_instruction(
        &mut self,
        inst: &Instance,
        args: &[Operand],
        dest: Dest,
    ) -> Result<bool, String> {
        let Instance::Fn(id, targs) = inst else { return Ok(false) };
        if !targs.is_empty() {
            return Ok(false);
        }
        let Some(sig) = self.unit.env.fn_sig(*id) else { return Ok(false) };
        let Some(builtin) = sig.builtin.as_deref() else { return Ok(false) };
        let Some((_, ty)) = sig.params.first() else { return Ok(false) };
        if args.len() != 1
            || !matches!(ty, Ty::Float(FloatTy::F32 | FloatTy::F64))
            || sig.ret != *ty
            || sig.params.len() != 1
        {
            return Ok(false);
        }
        if !matches!(builtin, "fabs" | "sqrt" | "floor" | "ceil" | "trunc") {
            return Ok(false);
        }
        let arg = self.scalar(&args[0])?;
        let result = match builtin {
            "fabs" => self.b.ins().fabs(arg),
            "sqrt" => self.b.ins().sqrt(arg),
            "floor" => self.b.ins().floor(arg),
            "ceil" => self.b.ins().ceil(arg),
            "trunc" => self.b.ins().trunc(arg),
            _ => unreachable!(),
        };
        self.store_dest(dest, result);
        Ok(true)
    }

    fn call_instance(
        &mut self,
        inst: &Instance,
        args: &[Operand],
        dest: Dest,
    ) -> Result<(), String> {
        if self.try_math_instruction(inst, args, dest)? {
            return Ok(());
        }
        if self.unit.is_extern(inst) {
            return self.call_extern(inst, args, dest);
        }
        let id = self.unit.func_for(inst)?;
        let ret = self.unit.ret_ty_for(inst);
        let values = self.call_args(args, &ret, dest)?;
        let fref = self.func_ref(id);
        let call = self.b.ins().call(fref, &values);
        self.finish_call(call, &ret, dest);
        Ok(())
    }

    fn terminator(&mut self, term: &Term, ret: &Ty) -> Result<(), String> {
        match term {
            Term::Goto(target) => {
                self.b.ins().jump(self.blocks[*target as usize], &[]);
            }
            Term::Switch { value, cases, default } => {
                let v = self.scalar(value)?;
                for (case, target) in cases {
                    let next = self.b.create_block();
                    let ty = self.b.func.dfg.value_type(v);
                    let k = self.iconst(ty, *case as i128);
                    let hit = self.b.ins().icmp(IntCC::Equal, v, k);
                    self.b.ins().brif(hit, self.blocks[*target as usize], &[], next, &[]);
                    self.b.switch_to_block(next);
                }
                self.b.ins().jump(self.blocks[*default as usize], &[]);
            }
            Term::Return if self.c_sig.is_some() => {
                let sig = self.c_sig.clone().unwrap();
                self.return_c(&sig, ret);
            }
            Term::Return => match self.unit.pass(ret) {
                Pass::Skip => {
                    self.b.ins().return_(&[]);
                }
                Pass::Scalar(t) => {
                    let v = self.load_local(0, t);
                    self.b.ins().return_(&[v]);
                }
                Pass::Indirect => {
                    let src = self.local_addr(0);
                    let size = self.unit.layouts.of(ret).size;
                    let dst = self.sret.expect("sret pointer");
                    self.copy_bytes(dst, src, size);
                    self.b.ins().return_(&[]);
                }
            },
            Term::Unreachable => self.trap(),
            Term::Call { callee, args, dest, target } => {
                let call_dest = if dest.proj.is_empty()
                    && let LocalStorage::Var(var, dst_ty) = self.slots[dest.local as usize]
                {
                    Dest::Var(var, dst_ty)
                } else {
                    Dest::Addr(self.place_addr(dest).0)
                };
                match callee {
                    Callee::Fn(id, targs) => {
                        self.call_instance(&Instance::Fn(*id, targs.clone()), args, call_dest)?;
                    }
                    Callee::Glue(kind, ty) => {
                        self.call_instance(&Instance::Glue(*kind, ty.clone()), args, call_dest)?;
                    }
                    Callee::TraitFn(..) => {
                        return Err(
                            "internal error: a call of a trait method was left undecided".into()
                        );
                    }
                    Callee::Order(..) => {
                        return Err("internal error: a comparison was left undecided".into());
                    }
                    Callee::ConstAssert(_) => {
                        if let Some(t) = target {
                            self.b.ins().jump(self.blocks[*t as usize], &[]);
                        } else {
                            self.b.ins().trap(TrapCode::unwrap_user(1));
                        }
                        return Ok(());
                    }
                    Callee::Value(f) | Callee::Ptr(f) => {
                        let Ty::FnPtr(params, fret) = self.op_ty(f) else {
                            return Err("internal error: call through a non-function value".into());
                        };
                        if matches!(callee, Callee::Value(_))
                            && ebe_sema::scope::c_shaped(self.unit.env, &params, &fret)
                        {
                            self.call_c_pointer(f, &params, &fret, args, call_dest)?;
                            match target {
                                Some(t) => {
                                    self.b.ins().jump(self.blocks[*t as usize], &[]);
                                }
                                None => self.trap(),
                            }
                            return Ok(());
                        }
                        let sig = self.unit.abi_sig(&params, &fret);
                        let sigref = self.b.import_signature(sig);
                        let callee = self.scalar(f)?;
                        let values = self.call_args(args, &fret, call_dest)?;
                        let call = self.b.ins().call_indirect(sigref, callee, &values);
                        self.finish_call(call, &fret, call_dest);
                    }
                }
                match target {
                    Some(t) => {
                        // not before the call: a value passed in memory is read from there
                        if !self.body.only_returns_after(*t) {
                            for a in args {
                                a.moved_out(dest.local, &mut |local| self.scrub(local));
                            }
                        }
                        self.b.ins().jump(self.blocks[*t as usize], &[]);
                    }
                    None => self.trap(),
                }
            }
            Term::Drop { place, target } => {
                let (addr, ty) = self.place_addr(place);
                if needs_drop(&ty, self.unit.env) {
                    let inst = Instance::Glue(Glue::Drop, ty);
                    let id = self.unit.func_for(&inst)?;
                    let fref = self.func_ref(id);
                    self.b.ins().call(fref, &[addr]);
                }
                self.b.ins().jump(self.blocks[*target as usize], &[]);
            }
        }
        Ok(())
    }
}
