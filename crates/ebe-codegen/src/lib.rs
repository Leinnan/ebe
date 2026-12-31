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
mod lines;
#[cfg(feature = "llvm")]
mod llvm;
mod lower;
pub mod toolchain;
mod unwind;

use std::path::{Path, PathBuf};
use std::process::Command;

use ebe_mir::{Body, GlueLang, Proj, Static};
use ebe_sema::scope::Env;
use ebe_sema::ty::Ty;
use serde::{Deserialize, Serialize};

pub use ebe_mir::passes::{FnConfig, Instrument, OptLevel};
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

impl BuildProfile {
    pub fn name(self) -> &'static str {
        match self {
            BuildProfile::Dev => "dev",
            BuildProfile::Release => "release",
        }
    }

    /// How a function is built when nothing says otherwise.
    pub fn fn_config(self) -> FnConfig {
        match self {
            BuildProfile::Dev => FnConfig::DEV,
            BuildProfile::Release => FnConfig::RELEASE,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetCpu {
    /// Portable baseline for the target (`apple-m1` on macOS arm64, `generic` elsewhere).
    #[default]
    Generic,
    /// Tune for the host machine's CPU and ISA extensions.
    Native,
}

impl TargetCpu {
    pub fn name(self) -> &'static str {
        match self {
            TargetCpu::Generic => "generic",
            TargetCpu::Native => "native",
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lto {
    #[default]
    None,
    /// Whole-program LLVM link-time optimisation across all units of the program.
    Full,
}

impl Lto {
    pub fn name(self) -> &'static str {
        match self {
            Lto::None => "none",
            Lto::Full => "full",
        }
    }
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
    /// A profile of the project's own, `[profile.<name>]` of ebe.toml, which inherits from
    /// `profile` in the end: its builds go to directories and cache entries of their own.
    pub custom_profile: Option<ProfileName>,
    /// What the project's own functions record as they run (`ebe test --coverage`): such a
    /// build has directories and cache entries of its own too.
    pub instrument: Instrument,
    /// Target CPU tuning for LLVM code generation (`generic` or `native`).
    pub cpu: TargetCpu,
    /// `cpu` is what the command line asked for (`--target-cpu`), `generic` too: the
    /// profile's `cpu` is not taken in its place. Unset again once the profile was applied,
    /// so that it tells no two builds of the same code apart.
    pub cpu_given: bool,
    /// Link-time optimisation across compilation units (LLVM backend).
    pub lto: Lto,
}

/// The name of a profile `[profile.<name>]` declares: at most [ProfileName::MAX] bytes of
/// lowercase letters, digits, `-` and `_`, starting with a letter. Kept inline so that
/// [BuildOptions] stays `Copy`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProfileName {
    len: u8,
    bytes: [u8; ProfileName::MAX],
}

impl ProfileName {
    pub const MAX: usize = 31;

    pub fn new(name: &str) -> Result<Self, String> {
        let well_formed = name.len() <= Self::MAX
            && name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
        if !well_formed {
            return Err(format!(
                "`{name}` cannot name a profile: a profile's name is a lowercase letter, then at most {} more \
                 lowercase letters, digits, `-` and `_`",
                Self::MAX - 1
            ));
        }
        let mut bytes = [0; Self::MAX];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        Ok(Self { len: name.len() as u8, bytes })
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len as usize]).unwrap_or_default()
    }
}

impl std::fmt::Debug for ProfileName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.as_str())
    }
}

impl Serialize for ProfileName {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ProfileName {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        ProfileName::new(&name).map_err(serde::de::Error::custom)
    }
}

impl BuildOptions {
    pub fn backend_name(self) -> &'static str {
        match self.backend {
            Backend::Cranelift => "cranelift",
            Backend::Llvm => "llvm",
        }
    }

    /// The profile the build is made with: `dev`, `release` or one of the project's own.
    pub fn profile_name(&self) -> &str {
        match &self.custom_profile {
            Some(name) => name.as_str(),
            None => self.profile.name(),
        }
    }

    /// What names the build's directories and cache entries: the profile, and how the
    /// project's code is instrumented or tuned when it is (`dev+coverage`, `release+lto`).
    pub fn variant_name(&self) -> std::borrow::Cow<'_, str> {
        let mut suffix = String::new();
        if self.instrument != Instrument::None {
            suffix.push('+');
            suffix.push_str(self.instrument.name());
        }
        if self.backend == Backend::Llvm && self.cpu == TargetCpu::Native {
            suffix.push_str("+native");
        }
        if self.backend == Backend::Llvm && self.lto == Lto::Full {
            suffix.push_str("+lto");
        }
        if suffix.is_empty() {
            self.profile_name().into()
        } else {
            format!("{}{suffix}", self.profile_name()).into()
        }
    }

    /// Identifies the effective target and toolchain for the object cache.
    pub fn target_identity(self) -> Result<String, String> {
        match self.backend {
            Backend::Cranelift => lower::target_identity(),
            #[cfg(feature = "llvm")]
            Backend::Llvm => llvm::target_identity(self.cpu, self.lto),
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
/// The lanes of a value a SIMD operation works on: whether they are numbers with a fraction,
/// and whether integers are signed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lanes {
    F32,
    I32,
    U32,
}

impl Lanes {
    /// The lanes of the `#[simd]` struct `ty`.
    pub(crate) fn of(env: &ebe_sema::scope::Env, ty: &ebe_sema::ty::Ty) -> Result<Lanes, String> {
        use ebe_sema::ty::{FloatTy, IntTy, Ty};
        let lane = match ty {
            Ty::Adt(id, _) => env.adt(*id).and_then(|a| a.simd_lane()),
            _ => None,
        };
        match lane {
            Some(Ty::Float(FloatTy::F32)) => Ok(Lanes::F32),
            Some(Ty::Int(IntTy::I32)) => Ok(Lanes::I32),
            Some(Ty::Int(IntTy::U32)) => Ok(Lanes::U32),
            _ => Err(format!(
                "internal error: a SIMD operation on `{}`, which is not a `#[simd]` struct",
                env.display(ty, &[])
            )),
        }
    }
}

pub(crate) fn verify_ir() -> bool {
    cfg!(debug_assertions) || std::env::var_os("EBE_VERIFY_IR").is_some()
}

/// The alignment of the contents of a file included with `include_bytes`, so that they can be
/// viewed as values of any sized number or vector without a copy.
pub(crate) const INCLUDED_ALIGN: u32 = 16;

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
#[derive(Clone, Copy)]
pub struct UnitFn<'a> {
    pub symbol: &'a str,
    pub body: &'a Body,
    /// Called through a slot that a patch can change (see [HOT_BODY]).
    pub patchable: bool,
    /// A copy of a function another unit defines, there for the optimiser to inline: LLVM
    /// compiles it `available_externally` and drops what is not inlined. For Cranelift, which
    /// does not inline, [ebe_mir::inline] copies it into its callers, and then it is left out.
    pub import: bool,
    /// How it is built: optimised or not, with which checks.
    pub config: FnConfig,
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
    compile_unit_with(
        BuildOptions::default(),
        name,
        fns,
        statics,
        env,
        lang,
        None,
        &NothingIncluded,
    )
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
    // each body as its configuration builds it
    let prepared: Vec<std::borrow::Cow<Body>> = fns
        .iter()
        .map(|f| ebe_mir::passes::prepare(f.body, f.symbol, &f.config, lang, env))
        .collect();
    let fns: Vec<UnitFn> =
        fns.iter().zip(&prepared).map(|(f, body)| UnitFn { body, ..*f }).collect();
    let fns = fns.as_slice();
    // Cranelift does not inline, so optimised functions get small ones copied in here. A hot
    // build's calls stay calls, for a patch to reach them.
    let inlined: Vec<std::borrow::Cow<Body>> =
        if options.backend == Backend::Cranelift && !options.hot {
            let mut callees = ebe_mir::inline::Callees::default();
            for f in fns {
                callees.add(f.symbol, f.body, f.config, env);
            }
            fns.iter()
                .map(|f| match f.import {
                    true => std::borrow::Cow::Borrowed(f.body),
                    false => optimize(f, &callees, env),
                })
                .collect()
        } else {
            fns.iter().map(|f| std::borrow::Cow::Borrowed(f.body)).collect()
        };
    let fns: Vec<UnitFn> =
        fns.iter().zip(&inlined).map(|(f, body)| UnitFn { body, ..*f }).collect();
    let fns = fns.as_slice();
    match options.backend {
        Backend::Cranelift => {
            lower::compile(options.profile, name, fns, statics, env, lang, paths, included)
        }
        #[cfg(feature = "llvm")]
        Backend::Llvm => llvm::compile(options, name, fns, statics, env, lang, paths, included),
        #[cfg(not(feature = "llvm"))]
        Backend::Llvm => Err(LLVM_UNAVAILABLE.into()),
    }
}

/// Merge bitcode units produced by an LLVM LTO build into one whole-program optimised object.
#[cfg_attr(not(feature = "llvm"), allow(unused_variables))]
pub fn link_lto(
    options: BuildOptions,
    modules: &[(&str, &[u8])],
    preserved: &[String],
) -> Result<Vec<u8>, String> {
    match options.backend {
        #[cfg(feature = "llvm")]
        Backend::Llvm => llvm::link_lto(options, modules, preserved),
        #[cfg(not(feature = "llvm"))]
        Backend::Llvm => Err(LLVM_UNAVAILABLE.into()),
        Backend::Cranelift => Err("LTO requires the LLVM backend (`--backend llvm`)".into()),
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

/// Arguments that make the C compiler driver target the machine code is generated for.
///
/// For the host, code is generated for the architecture this compiler was built for. On
/// macOS the driver would otherwise pick the machine's native one, which differs when the
/// compiler runs under Rosetta. For a phone they name the target and its development kit.
pub fn cc_target_args() -> Vec<String> {
    use ebe_sema::target::{Arch, Os};
    let target = ebe_sema::target::current();
    if let Ok(Some(kit)) = toolchain::kit() {
        return kit.target_args.clone();
    }
    let args: &[&str] = match (target.os, target.arch) {
        // compiled and linked for memory that web workers share
        (Os::Emscripten, _) if target.has_threads() => &["-pthread"],
        (Os::Macos, Arch::Aarch64) => &["-arch", "arm64"],
        (Os::Macos, Arch::X86_64) => &["-arch", "x86_64"],
        _ => &[],
    };
    args.iter().map(|s| s.to_string()).collect()
}

/// The C compiler driver: `$CC`, or the system's usual one. On Windows that is `clang`,
/// which finds the Microsoft linker and libraries by itself and takes Unix-style arguments.
/// For the browser it is Emscripten's, and for a phone its development kit's, whatever `$CC`
/// says: that names a compiler for this machine.
pub fn cc() -> String {
    let target = ebe_sema::target::current();
    if target.is_wasm() {
        return emscripten_tool("EMCC", "emcc");
    }
    if let Ok(Some(kit)) = toolchain::kit() {
        return kit.cc.to_string_lossy().into_owned();
    }
    std::env::var("CC")
        .unwrap_or_else(|_| if target.is_windows() { "clang" } else { "cc" }.to_string())
}

/// The archiver of the target's static libraries when it is not the host's own: Emscripten's
/// for the browser, the development kit's for a phone.
pub fn ar() -> Option<String> {
    if ebe_sema::target::current().is_wasm() {
        return Some(emscripten_tool("EMAR", "emar"));
    }
    toolchain::kit().ok().flatten().map(|kit| kit.ar.to_string_lossy().into_owned())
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
const EMSCRIPTEN_LINK: &[&str] =
    &["-sALLOW_MEMORY_GROWTH=1", "-sSTACK_SIZE=8MB", "-sEXIT_RUNTIME=1"];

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
    /// A static library (`lib<name>.a` or `<name>.lib`) built via partial link (`ld -r`)
    /// keeping only `exports` global where the platform supports it, then archived.
    Static { exports: Vec<String> },
}

/// Lists global defined symbol names in a static archive (stripping a leading `_` on Mach-O).
pub fn archive_global_symbols(path: &Path) -> Result<Vec<String>, String> {
    use object::{Object, ObjectSymbol};
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let archive = object::read::archive::ArchiveFile::parse(bytes.as_slice())
        .map_err(|e| format!("cannot parse archive {}: {e}", path.display()))?;
    let mut out = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for member in archive.members() {
        let member = member.map_err(|e| format!("invalid member in {}: {e}", path.display()))?;
        let data = member
            .data(bytes.as_slice())
            .map_err(|e| format!("cannot read member in {}: {e}", path.display()))?;
        let Ok(file) = object::File::parse(data) else { continue };
        let macho = file.format() == object::BinaryFormat::MachO;
        for sym in file.symbols() {
            if !sym.is_global() || sym.is_undefined() {
                continue;
            }
            if !matches!(sym.kind(), object::SymbolKind::Text | object::SymbolKind::Data) {
                continue;
            }
            let Ok(name) = sym.name() else { continue };
            let name = if macho { name.strip_prefix('_').unwrap_or(name) } else { name };
            if name.is_empty() || name.starts_with("__") || name.starts_with("ltmp") {
                continue;
            }
            if seen.insert(name.to_string()) {
                out.push(name.to_string());
            }
        }
    }
    Ok(out)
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
    // a phone's development kit that is missing is said here, not as a compiler that fails
    toolchain::kit()?;
    if let LinkKind::Static { exports } = &inputs.kind {
        return link_static(objects, inputs, exports, output);
    }
    let cc = cc();
    let target = ebe_sema::target::current();
    let wasm = target.is_wasm();
    // what the driver is told about the target and what to make, before `-o`
    let mut driver: Vec<String> = cc_target_args();
    if wasm {
        driver.extend(EMSCRIPTEN_LINK.iter().map(|s| s.to_string()));
        if target.has_threads() {
            // workers that are there before `main` runs: a thread started by `main` and
            // joined by it cannot wait for the browser to start one
            driver.push("-sPTHREAD_POOL_SIZE=navigator.hardwareConcurrency".to_string());
        }
        if let Ok(extra) = std::env::var("EBE_EMCC_FLAGS") {
            driver.extend(extra.split_whitespace().map(str::to_string));
        }
    }
    let patch = matches!(inputs.kind, LinkKind::Patch { .. });
    match &inputs.kind {
        LinkKind::Executable => {}
        LinkKind::Patch { loader } => {
            if target.is_apple() {
                driver.extend(["-bundle".to_string(), "-bundle_loader".to_string()]);
                driver.push(loader.to_string_lossy().into_owned());
            } else {
                // undefined names are left for the loader's (exported) ones; the library's own
                // names bind to its own definitions
                driver.extend(["-shared".to_string(), "-Wl,-Bsymbolic".to_string()]);
            }
        }
        LinkKind::Shared { .. } => {
            if target.is_apple() {
                driver.push("-dynamiclib".to_string());
            } else {
                driver.push("-shared".to_string());
                // The library's calls to its own functions go straight to them, not through
                // the procedure linkage table as calls another library could take over:
                // every call between two of the program's modules paid a stub and a load,
                // which on an Android phone (where the program is `libmain.so`) was 6% of
                // the game's time. The names stay exported; a hot build patches through
                // slots of its own, not by taking names over.
                if !target.is_windows() {
                    driver.push("-Wl,-Bsymbolic-functions".to_string());
                }
            }
        }
        LinkKind::Static { .. } => unreachable!("handled by link_static"),
    }
    // what goes after `-o <output>`
    // archives of the program's own objects are linked whole, as the loose objects were
    let (archived, loose): (Vec<&PathBuf>, Vec<&PathBuf>) =
        objects.iter().partition(|o| o.extension().is_some_and(|e| e == "a"));
    let mut rest: Vec<String> = loose.iter().map(|o| o.to_string_lossy().into_owned()).collect();
    rest.extend(archive::whole_archive_args(&archived));
    // a patch takes the C code from the program, but needs the shared libraries it uses
    rest.extend(
        inputs
            .archives
            .iter()
            .filter(|a| !patch || a.extension().is_none_or(|e| e != "a" && e != "lib"))
            .map(|a| a.to_string_lossy().into_owned()),
    );
    if let LinkKind::Shared { file } = &inputs.kind {
        if target.is_apple() {
            rest.push(format!("-Wl,-install_name,@rpath/{file}"));
        } else if !target.is_windows() {
            rest.push(format!("-Wl,-soname,{file}"));
        }
    }
    // Android's C library holds what other Linux systems keep in libraries of their own
    let in_the_c_library =
        |lib: &str| target.is_android() && matches!(lib, "pthread" | "rt" | "util");
    rest.extend(
        inputs.libs.iter().filter(|lib| !in_the_c_library(lib)).map(|lib| format!("-l{lib}")),
    );
    rest.extend(inputs.flags.iter().cloned());
    if target.is_apple() {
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
    if (target.is_linux() || target.is_android()) && inputs.kind == LinkKind::Executable {
        rest.push("-rdynamic".to_string());
    }
    if target.is_linux()
        && let Some(flag) = linux_fast_linker()
    {
        driver.push(flag.to_string());
    }
    if target.is_windows() && windows_lld() {
        driver.push("-fuse-ld=lld".to_string());
    }
    // Microsoft's linker links a build with debug information incrementally, which gives the
    // address of a function as that of a jump to it: the line table would not find the code.
    let gnu = Path::new(&cc).file_stem().is_some_and(|s| s.to_string_lossy().contains("gcc"));
    if target.is_windows() && !gnu {
        rest.push("-Wl,/INCREMENTAL:NO".to_string());
    }
    if target.is_windows() && inputs.kind == LinkKind::Executable {
        // The main thread gets 8 MiB, as on Linux, instead of Windows' usual 1 MiB.
        rest.push(if gnu { "-Wl,--stack,8388608" } else { "-Wl,/STACK:8388608" }.to_string());
    }

    // On macOS the linker itself, as the driver would run it; the driver after all when
    // that is not possible or does not work (and then its message is the one shown).
    if target.is_apple()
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
                Ok(out) => {
                    format!("linking failed:\n{}", String::from_utf8_lossy(&out.stderr).trim_end())
                }
                Err(e) => format!("could not run the linker: {e}"),
            });
        }
    } else if std::env::var("EBE_LINK_DRIVER").is_ok_and(|v| v == "ld") && target.is_apple() {
        return Err(format!("this link needs the driver `{cc}`: {rest:?}"));
    }

    let mut cmd = Command::new(&cc);
    if let Some(dir) = &inputs.dir {
        cmd.current_dir(dir);
    }
    cmd.args(&driver).arg("-o").arg(output);
    let rsp_file = if link_needs_response_file(cfg!(windows) || wasm, &driver, output, &rest) {
        let name = format!(
            "{}.link.{}.rsp",
            output.file_name().and_then(|n| n.to_str()).unwrap_or("ebe"),
            std::process::id()
        );
        let arg_path = output.with_file_name(name);
        let fs_path = match &inputs.dir {
            Some(dir) if arg_path.is_relative() => dir.join(&arg_path),
            _ => arg_path.clone(),
        };
        std::fs::write(&fs_path, link_response_file(&rest))
            .map_err(|e| format!("cannot write {}: {e}", fs_path.display()))?;
        let mut arg = std::ffi::OsString::from("@");
        arg.push(&arg_path);
        cmd.arg(arg);
        Some(fs_path)
    } else {
        cmd.args(&rest);
        None
    };
    let out = cmd.output();
    if let Some(rsp) = rsp_file {
        let _ = std::fs::remove_file(rsp);
    }
    let out = out.map_err(|e| {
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

/// Build a static library by partially linking (`ld -r`) Ebe's objects and static native archives
/// into a single relocatable object, keeping only `exports` global where supported, and archiving
/// the result.
fn link_static(
    objects: &[PathBuf],
    inputs: &LinkInputs,
    exports: &[String],
    output: &Path,
) -> Result<(), String> {
    let target = ebe_sema::target::current();
    let cc = cc();
    let ar_tool = ar().unwrap_or_else(|| "ar".to_string());
    let static_archives: Vec<&PathBuf> = inputs
        .archives
        .iter()
        .filter(|a| a.extension().is_some_and(|e| e == "a" || e == "lib"))
        .collect();
    let (archived, loose): (Vec<&PathBuf>, Vec<&PathBuf>) =
        objects.iter().partition(|o| o.extension().is_some_and(|e| e == "a"));
    let mut all_archives: Vec<&PathBuf> = archived.clone();
    all_archives.extend(static_archives.iter().copied());

    let parent = output.parent().unwrap_or(Path::new("."));
    let stem = output.file_stem().and_then(|s| s.to_str()).unwrap_or("lib");
    let merged = parent.join(format!("{stem}.merged.o"));
    let export_list = parent.join(format!("{stem}.exports"));
    let scratch = parent.join(format!("{stem}.objs"));
    let cleanup = |merged: &Path, export_list: &Path| {
        let _ = std::fs::remove_file(merged);
        let _ = std::fs::remove_file(export_list);
        let _ = std::fs::remove_dir_all(&scratch);
    };

    if target.is_windows() {
        // Windows COFF linkers have no `ld -r`: unpack any input archives into a scratch folder
        // and archive all objects directly.
        let mut members: Vec<PathBuf> = loose.into_iter().cloned().collect();
        unpack_archives(&all_archives, &scratch, "obj", &mut members)?;
        let _ = std::fs::remove_file(output);
        let status = Command::new(&ar_tool)
            .arg("rcs")
            .arg(output)
            .args(&members)
            .output()
            .map_err(|e| format!("could not run `{ar_tool}`: {e}"))?;
        let _ = std::fs::remove_dir_all(&scratch);
        if !status.status.success() {
            return Err(format!(
                "archiving failed:\n{}",
                String::from_utf8_lossy(&status.stderr).trim_end()
            ));
        }
        return Ok(());
    }

    let mut unique_exports: Vec<String> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for sym in exports {
        if seen.insert(sym.as_str()) {
            unique_exports.push(if target.is_apple() { format!("_{sym}") } else { sym.clone() });
        }
    }
    if !unique_exports.is_empty() {
        let mut text = unique_exports.join("\n");
        text.push('\n');
        std::fs::write(&export_list, text)
            .map_err(|e| format!("cannot write {}: {e}", export_list.display()))?;
    }

    let link_result = if target.is_apple() {
        let template = ld::template(&cc, &cc_target_args());
        let linker =
            template.as_ref().map(|t| t.linker().to_string()).unwrap_or_else(|| "ld".to_string());
        let mut cmd = Command::new(&linker);
        cmd.arg("-r");
        if let Some(template) = &template {
            cmd.args(template.platform_args());
        } else {
            let arch = match target.arch {
                ebe_sema::target::Arch::Aarch64 => "arm64",
                ebe_sema::target::Arch::X86_64 => "x86_64",
                ebe_sema::target::Arch::Wasm32 => {
                    cleanup(&merged, &export_list);
                    return Err("static libraries are not supported on wasm32".to_string());
                }
            };
            cmd.args(["-arch", arch]);
        }
        if !unique_exports.is_empty() {
            cmd.arg("-exported_symbols_list").arg(&export_list);
        }
        // Ebe's own object archives have no symbol table, which Apple's `ld -r -force_load`
        // rejects on older Xcode versions: unpack them and pass the loose objects directly.
        let mut apple_objects: Vec<PathBuf> = loose.into_iter().cloned().collect();
        if let Err(err) = unpack_archives(&archived, &scratch, "o", &mut apple_objects) {
            cleanup(&merged, &export_list);
            return Err(err);
        }
        cmd.arg("-o").arg(&merged);
        cmd.args(&apple_objects);
        for archive in &static_archives {
            cmd.arg("-force_load").arg(archive);
        }
        cmd.output().map_err(|e| format!("could not run `{linker}`: {e}"))?
    } else {
        let mut cmd = Command::new(&cc);
        cmd.args(cc_target_args());
        cmd.args(["-r", "-nostdlib", "-o"]);
        cmd.arg(&merged);
        cmd.args(&loose);
        if !all_archives.is_empty() {
            cmd.arg("-Wl,--whole-archive");
            cmd.args(&all_archives);
            cmd.arg("-Wl,--no-whole-archive");
        }
        cmd.output().map_err(|e| format!("could not run `{cc}`: {e}"))?
    };
    if !link_result.status.success() {
        cleanup(&merged, &export_list);
        return Err(format!(
            "partial link failed:\n{}{}",
            String::from_utf8_lossy(&link_result.stdout).trim_end(),
            String::from_utf8_lossy(&link_result.stderr).trim_end()
        ));
    }

    if !target.is_apple() && !unique_exports.is_empty() {
        let objcopy = Path::new(&ar_tool)
            .parent()
            .map(|dir| dir.join("llvm-objcopy"))
            .filter(|p| p.is_file())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "objcopy".to_string());
        let out = Command::new(&objcopy)
            .arg(format!("--keep-global-symbols={}", export_list.display()))
            .arg(&merged)
            .output()
            .map_err(|e| format!("could not run `{objcopy}`: {e}"))?;
        if !out.status.success() {
            cleanup(&merged, &export_list);
            return Err(format!(
                "localizing static library symbols failed:\n{}",
                String::from_utf8_lossy(&out.stderr).trim_end()
            ));
        }
    }

    let _ = std::fs::remove_file(output);
    let ar_out = Command::new(&ar_tool)
        .args(["rcs"])
        .arg(output)
        .arg(&merged)
        .output()
        .map_err(|e| format!("could not run `{ar_tool}`: {e}"))?;
    cleanup(&merged, &export_list);
    if !ar_out.status.success() {
        return Err(format!(
            "archiving static library failed:\n{}",
            String::from_utf8_lossy(&ar_out.stderr).trim_end()
        ));
    }
    Ok(())
}

/// Whether Windows programs are linked with LLVM's `lld-link`, found on `PATH` or beside the
/// C compiler driver (as an LLVM install puts it), unless `EBE_LD` is set: it links faster
/// than Microsoft's linker and takes the archives of the program's objects whole. Only a
/// clang driver (`clang`, `clang-cl`) is told to use it: `cl` does not know `-fuse-ld`.
pub fn windows_lld() -> bool {
    if !cfg!(windows) || std::env::var_os("EBE_LD").is_some() {
        return false;
    }
    static DETECTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *DETECTED.get_or_init(|| {
        let driver = PathBuf::from(cc());
        let clang = driver
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.to_ascii_lowercase().starts_with("clang"));
        if !clang {
            return false;
        }
        let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        if let Some(dir) = driver.parent().filter(|d| !d.as_os_str().is_empty()) {
            dirs.insert(0, dir.to_path_buf());
        }
        dirs.iter().any(|dir| dir.join("lld-link.exe").is_file())
    })
}

/// On Linux, prefer `mold` or `lld` when available on `PATH` (unless `EBE_LD` overrides it).
fn linux_fast_linker() -> Option<&'static str> {
    if !ebe_sema::target::current().is_linux() || std::env::var_os("EBE_LD").is_some() {
        return None;
    }
    static DETECTED: std::sync::OnceLock<Option<&'static str>> = std::sync::OnceLock::new();
    *DETECTED.get_or_init(|| {
        let path = std::env::var_os("PATH")?;
        for (bin, flag) in
            [("mold", "-fuse-ld=mold"), ("wild", "-fuse-ld=wild"), ("ld.lld", "-fuse-ld=lld")]
        {
            if std::env::split_paths(&path).any(|dir| dir.join(bin).is_file()) {
                return Some(flag);
            }
        }
        None
    })
}

/// What Cranelift does not do itself to a function that is to be optimised: put small
/// callees in their callers, then keep the fields of the structs that are left in registers.
fn optimize<'a>(
    f: &UnitFn<'a>,
    callees: &ebe_mir::inline::Callees,
    env: &Env,
) -> std::borrow::Cow<'a, Body> {
    let body = ebe_mir::inline::inline_calls(f.body, f.symbol, &f.config, callees, env);
    if f.config.opt == OptLevel::None || f.config.instrument != Instrument::None {
        return body;
    }
    match ebe_mir::sroa::split_aggregates(&body, env) {
        std::borrow::Cow::Owned(split) => std::borrow::Cow::Owned(split),
        std::borrow::Cow::Borrowed(_) => body,
    }
}

/// Unpack each archive in `archives` into `scratch` and append the extracted object paths to `out`.
fn unpack_archives(
    archives: &[&PathBuf],
    scratch: &Path,
    ext: &str,
    out: &mut Vec<PathBuf>,
) -> Result<(), String> {
    if archives.is_empty() {
        return Ok(());
    }
    let _ = std::fs::remove_dir_all(scratch);
    std::fs::create_dir_all(scratch)
        .map_err(|e| format!("cannot create {}: {e}", scratch.display()))?;
    for (idx, archive_path) in archives.iter().enumerate() {
        let bytes = std::fs::read(archive_path)
            .map_err(|e| format!("cannot read {}: {e}", archive_path.display()))?;
        let archive = object::read::archive::ArchiveFile::parse(bytes.as_slice())
            .map_err(|e| format!("cannot parse {}: {e}", archive_path.display()))?;
        for (m_idx, member) in archive.members().enumerate() {
            let member =
                member.map_err(|e| format!("bad member in {}: {e}", archive_path.display()))?;
            let data = member
                .data(bytes.as_slice())
                .map_err(|e| format!("bad member in {}: {e}", archive_path.display()))?;
            let dest = scratch.join(format!("{idx}_{m_idx}.{ext}"));
            std::fs::write(&dest, data)
                .map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
            out.push(dest);
        }
    }
    Ok(())
}

/// Whether the linker arguments would push a short command line (Windows' 32K limit, or an
/// `emcc.bat` wrapper's 8K limit) close to or past its limit.
fn link_needs_response_file(
    short_command_line: bool,
    driver: &[String],
    output: &Path,
    rest: &[String],
) -> bool {
    let length: usize = driver.iter().chain(rest).map(|s| s.len() + 3).sum::<usize>()
        + output.as_os_str().len()
        + 6;
    short_command_line && length > 4000
}

/// Format linker arguments as a clang/GNU response file: one quoted argument per line, with
/// forward slashes so backslashes in Windows paths are never read as escape characters.
fn link_response_file(args: &[String]) -> String {
    args.iter()
        .map(|arg| format!("\"{}\"\n", arg.replace('\\', "/").replace('"', "\\\"")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_link_lines_use_a_response_file_only_when_command_lines_are_short() {
        let rest: Vec<String> =
            (0..200).map(|i| format!("build/objects/module_{i:03}.o")).collect();
        let driver = vec!["-target".to_string(), "x86_64-pc-windows-msvc".to_string()];
        let out = Path::new("build/out.exe");
        assert!(link_needs_response_file(true, &driver, out, &rest));
        assert!(!link_needs_response_file(false, &driver, out, &rest));
        assert!(!link_needs_response_file(true, &driver, out, &rest[..3]));
    }

    #[test]
    fn link_response_file_quotes_and_normalizes_paths() {
        let args = vec![
            r"C:\Users\a b\obj.o".to_string(),
            "-Wl,/STACK:8388608".to_string(),
            "a\"b".to_string(),
        ];
        assert_eq!(
            link_response_file(&args),
            "\"C:/Users/a b/obj.o\"\n\"-Wl,/STACK:8388608\"\n\"a\\\"b\"\n"
        );
    }
}
