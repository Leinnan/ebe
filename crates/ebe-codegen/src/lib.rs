//! Native code generation with Cranelift and optional LLVM.
//!
//! Each compilation unit (the non-generic functions of one source file, or one shard of
//! generated instances) becomes one relocatable object file. Lowering is deliberately simple:
//! every MIR local lives in a stack slot, scalars are passed in registers and everything else
//! is passed by pointer, with aggregate results written through a hidden out-pointer. Calls
//! to `extern "C"` functions follow the platform's C calling convention instead (`cabi`).

pub mod archive;
mod cabi;
mod data;
pub mod debug;
mod layout;
mod ld;
#[cfg(feature = "llvm")]
mod llvm;
mod lower;
mod unwind;

use std::path::{Path, PathBuf};
use std::process::Command;

use ebe_mir::{Body, GlueLang, Proj, Static};
use ebe_sema::scope::Env;
use ebe_sema::ty::Ty;
use serde::{Deserialize, Serialize};

pub use layout::{Layout, Layouts};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    #[default]
    Cranelift,
    Llvm,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BuildProfile {
    #[default]
    Dev,
    Release,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BuildOptions {
    pub backend: Backend,
    pub profile: BuildProfile,
    /// A hot build, which `ebe watch --hot` patches while it runs: every function of the
    /// project is called through a slot that a patch can point at its new code.
    pub hot: bool,
    /// The program must run on its own, away from the project (`ebe bundle`): C packages are
    /// linked into it, never as the shared libraries a dev build otherwise uses.
    pub standalone: bool,
}

impl BuildOptions {
    pub fn backend_name(self) -> &'static str {
        match self.backend {
            Backend::Cranelift => "cranelift",
            Backend::Llvm => "llvm",
        }
    }

    pub fn profile_name(self) -> &'static str {
        match self.profile {
            BuildProfile::Dev => "dev",
            BuildProfile::Release => "release",
        }
    }

    /// Identifies the effective target and toolchain for the object cache.
    pub fn target_identity(self) -> Result<String, String> {
        match self.backend {
            Backend::Cranelift => lower::target_identity(),
            #[cfg(feature = "llvm")]
            Backend::Llvm => llvm::target_identity(),
            #[cfg(not(feature = "llvm"))]
            Backend::Llvm => Err(LLVM_UNAVAILABLE.into()),
        }
    }
}

#[cfg(not(feature = "llvm"))]
const LLVM_UNAVAILABLE: &str = "LLVM backend is unavailable in this Ebe binary; rebuild Ebe with `cargo build -p ebe --features llvm` and LLVM 22.1, or select `--backend cranelift`";

/// Whether the backends check the code they were handed before compiling it.
///
/// The check finds mistakes of this compiler, not of the program, and costs time on every
/// build. It runs in builds of the compiler that have debug assertions, which is what the
/// tests use, and wherever `EBE_VERIFY_IR` is set.
pub(crate) fn verify_ir() -> bool {
    cfg!(debug_assertions) || std::env::var_os("EBE_VERIFY_IR").is_some()
}

/// The contents of the files that `include_str` and `include_bytes` put in the program,
/// which the code refers to by their hash.
pub trait Included: Sync {
    fn bytes(&self, hash: &[u8; 32]) -> Result<std::sync::Arc<[u8]>, String>;
}

/// For code that includes no file.
pub struct NothingIncluded;

impl Included for NothingIncluded {
    fn bytes(&self, _: &[u8; 32]) -> Result<std::sync::Arc<[u8]>, String> {
        Err("internal error: an included file was not handed to the code generator".to_string())
    }
}

/// A function to compile: its linker symbol and concrete (monomorphic) MIR.
pub struct UnitFn<'a> {
    pub symbol: &'a str,
    pub body: &'a Body,
    /// Called through a slot that a patch can change (see [HOT_BODY]).
    pub patchable: bool,
}

/// The name of the code of a patchable function. Its own name is a few instructions that
/// jump to where the function's slot (named with [HOT_SLOT]) points: at first this code,
/// after a patch the patch's. Callers, function pointers and method tables all use the
/// function's own name, so each of them reaches the latest code.
pub const HOT_BODY: &str = "$hot";
/// The name of the slot of a patchable function: the address of its latest code.
pub const HOT_SLOT: &str = "$slot";

/// Compile a set of functions and read-only data into one object file.
pub fn compile_unit(
    name: &str,
    fns: &[UnitFn],
    statics: &[Static],
    env: &Env,
    lang: &GlueLang,
) -> Result<Vec<u8>, String> {
    compile_unit_with(BuildOptions::default(), name, fns, statics, env, lang, None, &NothingIncluded)
}

/// Compile the functions of a unit into an object file, with debug information when `paths`
/// says where their files are (and `EBE_DEBUG_INFO` is not `0`).
#[allow(clippy::too_many_arguments)]
pub fn compile_unit_with(
    options: BuildOptions,
    name: &str,
    fns: &[UnitFn],
    statics: &[Static],
    env: &Env,
    lang: &GlueLang,
    paths: Option<&debug::SourcePaths>,
    included: &dyn Included,
) -> Result<Vec<u8>, String> {
    let paths = paths.filter(|_| debug::enabled());
    match options.backend {
        Backend::Cranelift => lower::compile(options.profile, name, fns, statics, env, lang, paths, included),
        #[cfg(feature = "llvm")]
        Backend::Llvm => llvm::compile(options.profile, name, fns, statics, env, lang, paths, included),
        #[cfg(not(feature = "llvm"))]
        Backend::Llvm => Err(LLVM_UNAVAILABLE.into()),
    }
}

fn body_sig(body: &Body) -> (Vec<Ty>, Ty) {
    let params = body.locals[1..=body.arg_count as usize].iter().map(|l| l.ty.clone()).collect();
    (params, body.locals[0].ty.clone())
}

fn step_ty(ty: &Ty, proj: &Proj, env: &Env) -> Ty {
    match (proj, ty) {
        (Proj::Field(i), Ty::Adt(id, targs)) => env
            .adt(*id)
            .and_then(|a| a.fields(None).get(*i as usize))
            .map_or(Ty::Error, |f| f.ty.subst(targs)),
        (Proj::VariantField(v, i), Ty::Adt(id, targs)) => env
            .adt(*id)
            .and_then(|a| a.fields(Some(*v)).get(*i as usize))
            .map_or(Ty::Error, |f| f.ty.subst(targs)),
        (Proj::Deref, Ty::Ref(inner, _) | Ty::Ptr(inner)) => (**inner).clone(),
        (Proj::Index(_), Ty::Array(elem, _) | Ty::Slice(elem, _)) => (**elem).clone(),
        (Proj::Index(_), Ty::Str) => Ty::U8,
        _ => Ty::Error,
    }
}

/// Arguments that make the C compiler driver target the architecture code is generated for.
///
/// Code is generated for the architecture this compiler was built for. On macOS the driver
/// would otherwise pick the machine's native one, which differs when the compiler runs under
/// Rosetta.
pub fn cc_target_args() -> &'static [&'static str] {
    if ebe_sema::target::current().is_wasm() {
        &[]
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        &["-arch", "arm64"]
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        &["-arch", "x86_64"]
    } else {
        &[]
    }
}

/// The C compiler driver: `$CC`, or the system's usual one. On Windows that is `clang`,
/// which finds the Microsoft linker and libraries by itself and takes Unix-style arguments.
pub fn cc() -> String {
    if ebe_sema::target::current().is_wasm() {
        return emscripten_tool("EMCC", "emcc");
    }
    std::env::var("CC").unwrap_or_else(|_| if cfg!(windows) { "clang" } else { "cc" }.to_string())
}

/// One of Emscripten's tools (`emcc`, `emar`): the variable `var` names it, or it is in the
/// SDK that `$EMSDK` points at, or it is found on the `PATH` (as `emsdk_env.sh` arranges).
pub fn emscripten_tool(var: &str, name: &str) -> String {
    if let Ok(tool) = std::env::var(var) {
        return tool;
    }
    if let Ok(sdk) = std::env::var("EMSDK") {
        let file = if cfg!(windows) { format!("{name}.bat") } else { name.to_string() };
        let path = Path::new(&sdk).join("upstream").join("emscripten").join(file);
        if path.is_file() {
            return path.to_string_lossy().into_owned();
        }
    }
    name.to_string()
}

/// What every program for the browser is linked with, before what its packages add: memory
/// that grows as needed, a stack big enough for Ebe's frames, and a runtime that ends with
/// `main` so what was printed is flushed. `EBE_EMCC_FLAGS` adds more, separated by spaces.
const EMSCRIPTEN_LINK: &[&str] = &["-sALLOW_MEMORY_GROWTH=1", "-sSTACK_SIZE=8MB", "-sEXIT_RUNTIME=1"];

/// What is linked besides the program's own object files.
#[derive(Debug, Clone, Default)]
pub struct LinkInputs {
    /// Static archives, dependents before their dependencies.
    pub archives: Vec<PathBuf>,
    /// System libraries (`-l`).
    pub libs: Vec<String>,
    /// macOS frameworks.
    pub frameworks: Vec<String>,
    /// Further linker arguments, as `pkg-config --libs` gives them.
    pub flags: Vec<String>,
    /// Where the linker runs: paths in `flags` (as `--preload-file assets` for the browser)
    /// are relative to it.
    pub dir: Option<PathBuf>,
    /// What to make.
    pub kind: LinkKind,
}

/// What a link makes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum LinkKind {
    /// A program.
    #[default]
    Executable,
    /// A library for the running program `loader` to load: what it uses and does not define
    /// is the program's, the native archives included, so that the library and the program
    /// share one copy of every static and every C library's state. What it defines itself
    /// it uses itself, even where the program has the same name (a patch of a hot build).
    Patch { loader: PathBuf },
    /// A shared library of its own, with its native archives in it, which programs find by
    /// the file name `file` (its install name on macOS, `@rpath/<file>`; its soname on Linux).
    Shared { file: String },
}

/// Link object files into an executable with the system C compiler driver.
pub fn link(objects: &[PathBuf], inputs: &LinkInputs, output: &Path) -> Result<(), String> {
    link_with(Backend::Cranelift, objects, inputs, output)
}

pub fn link_with(
    backend: Backend,
    objects: &[PathBuf],
    inputs: &LinkInputs,
    output: &Path,
) -> Result<(), String> {
    let cc = cc();
    let wasm = ebe_sema::target::current().is_wasm();
    // what the driver is told about the target and what to make, before `-o`
    let mut driver: Vec<String> = cc_target_args().iter().map(|s| s.to_string()).collect();
    if wasm {
        driver.extend(EMSCRIPTEN_LINK.iter().map(|s| s.to_string()));
        if let Ok(extra) = std::env::var("EBE_EMCC_FLAGS") {
            driver.extend(extra.split_whitespace().map(str::to_string));
        }
    }
    let patch = matches!(inputs.kind, LinkKind::Patch { .. });
    match &inputs.kind {
        LinkKind::Executable => {}
        LinkKind::Patch { loader } => {
            if cfg!(target_os = "macos") {
                driver.extend(["-bundle".to_string(), "-bundle_loader".to_string()]);
                driver.push(loader.to_string_lossy().into_owned());
            } else {
                // undefined names are left for the loader's (exported) ones; the library's own
                // names bind to its own definitions
                driver.extend(["-shared".to_string(), "-Wl,-Bsymbolic".to_string()]);
            }
        }
        LinkKind::Shared { .. } => {
            if cfg!(target_os = "macos") {
                driver.push("-dynamiclib".to_string());
            } else {
                driver.push("-shared".to_string());
            }
        }
    }
    // what goes after `-o <output>`
    // archives of the program's own objects are linked whole, as the loose objects were
    let (archived, loose): (Vec<&PathBuf>, Vec<&PathBuf>) =
        objects.iter().partition(|o| o.extension().is_some_and(|e| e == "a"));
    let mut rest: Vec<String> = loose.iter().map(|o| o.to_string_lossy().into_owned()).collect();
    rest.extend(archive::whole_archive_args(&archived));
    // a patch takes the C code from the program, but needs the shared libraries it uses
    rest.extend(
        inputs.archives.iter()
            .filter(|a| !patch || a.extension().is_none_or(|e| e != "a" && e != "lib"))
            .map(|a| a.to_string_lossy().into_owned()),
    );
    if let LinkKind::Shared { file } = &inputs.kind {
        if cfg!(target_os = "macos") {
            rest.push(format!("-Wl,-install_name,@rpath/{file}"));
        } else if !cfg!(windows) {
            rest.push(format!("-Wl,-soname,{file}"));
        }
    }
    rest.extend(inputs.libs.iter().map(|lib| format!("-l{lib}")));
    rest.extend(inputs.flags.iter().cloned());
    if cfg!(target_os = "macos") {
        for framework in &inputs.frameworks {
            rest.extend(["-framework".to_string(), framework.clone()]);
        }
        // Cranelift objects carry no platform load command; silence the linker note about it.
        if backend == Backend::Cranelift {
            rest.push("-Wl,-w".to_string());
        }
    }
    // the program's own functions in its dynamic symbol table, where `dladdr` finds the names
    // a panic's backtrace shows
    if cfg!(target_os = "linux") && !wasm && inputs.kind == LinkKind::Executable {
        rest.push("-rdynamic".to_string());
    }
    if cfg!(target_os = "linux")
        && !wasm
        && let Some(flag) = linux_fast_linker()
    {
        driver.push(flag.to_string());
    }
    if cfg!(windows) && inputs.kind == LinkKind::Executable {
        // The main thread gets 8 MiB, as on Linux, instead of Windows' usual 1 MiB.
        let gnu = Path::new(&cc).file_stem().is_some_and(|s| s.to_string_lossy().contains("gcc"));
        rest.push(if gnu { "-Wl,--stack,8388608" } else { "-Wl,/STACK:8388608" }.to_string());
    }

    // On macOS the linker itself, as the driver would run it; the driver after all when
    // that is not possible or does not work (and then its message is the one shown).
    if cfg!(target_os = "macos") && !wasm
        && let Some(template) = ld::template(&cc, &driver)
        && let Some(args) = ld::linker_args(&rest)
    {
        let mut cmd = template.command(output, &args);
        if let Some(dir) = &inputs.dir {
            cmd.current_dir(dir);
        }
        let out = cmd.output();
        if out.as_ref().is_ok_and(|out| out.status.success()) {
            return Ok(());
        }
        // `EBE_LINK_DRIVER=ld` shows what the linker said instead of asking the driver
        if std::env::var("EBE_LINK_DRIVER").is_ok_and(|v| v == "ld") {
            return Err(match out {
                Ok(out) => format!("linking failed:\n{}", String::from_utf8_lossy(&out.stderr).trim_end()),
                Err(e) => format!("could not run the linker: {e}"),
            });
        }
    } else if std::env::var("EBE_LINK_DRIVER").is_ok_and(|v| v == "ld") && cfg!(target_os = "macos") && !wasm {
        return Err(format!("this link needs the driver `{cc}`: {rest:?}"));
    }

    let mut cmd = Command::new(&cc);
    if let Some(dir) = &inputs.dir {
        cmd.current_dir(dir);
    }
    cmd.args(&driver).arg("-o").arg(output).args(&rest);
    let out = cmd.output().map_err(|e| {
        if ebe_sema::target::current().is_wasm() {
            format!(
                "could not run Emscripten's `{cc}`: {e}; install the Emscripten SDK and run `source emsdk_env.sh`, or set `EMSDK` or `EMCC`"
            )
        } else {
            format!("could not run the linker `{cc}`: {e}")
        }
    })?;
    if !out.status.success() {
        // MSVC's linker writes its diagnostics to stdout.
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let message = [stdout.trim_end(), stderr.trim_end()]
            .into_iter()
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        return Err(format!("linking failed:\n{message}"));
    }
    Ok(())
}

/// On Linux, prefer `mold` or `lld` when available on `PATH` (unless `EBE_LD` overrides it).
fn linux_fast_linker() -> Option<&'static str> {
    if !cfg!(target_os = "linux") || std::env::var_os("EBE_LD").is_some() {
        return None;
    }
    static DETECTED: std::sync::OnceLock<Option<&'static str>> = std::sync::OnceLock::new();
    *DETECTED.get_or_init(|| {
        let path = std::env::var_os("PATH")?;
        for (bin, flag) in [("mold", "-fuse-ld=mold"), ("ld.lld", "-fuse-ld=lld")] {
            if std::env::split_paths(&path).any(|dir| dir.join(bin).is_file()) {
                return Some(flag);
            }
        }
        None
    })
}
