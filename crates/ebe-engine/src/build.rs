//! Building an executable: object code per file, shards of generated instances, linking.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ebe_cache::{FileStamp, Fingerprint, Hash, Stage};
use ebe_codegen::{BuildOptions, FnConfig, UnitFn};
use ebe_mir::mono::{self, Instance, Item, fnv};
use ebe_mir::{Body, GlueLang, Static, glue};
use ebe_sema::dependencies::Dependencies;
use ebe_sema::scope::Env;
use ebe_sema::ty::{DefId, Severity, Ty};

use crate::progress::{Progress, Stage as Doing};
use crate::runner::TestInfo;
use crate::workspace::{Binary, TestScope};
use crate::{
    BuildTimingDetails, Checked, Counters, Engine, FileDiagnostic, Session, Span, Timings, View,
    Workspace, micros, par, workspace,
};
use ebe_native::{NativeEnv, NativeLib, NativePackage};
use serde::{Deserialize, Serialize};

/// Number of object files that generated instances are spread over. An edit that changes
/// one instance only recompiles its shard, and the shards are compiled side by side.
///
/// A small program gets one, since every object file is one more for the linker to open; a
/// program full of generic code gets enough to keep every core busy. The number is a power
/// of two, so it changes rarely as a program grows.
fn shard_count(instances: usize) -> u64 {
    const PER_SHARD: usize = 256;
    const MOST: usize = 32;
    (instances / PER_SHARD).clamp(1, MOST).next_power_of_two().min(MOST) as u64
}

/// Consistent bucket assignment (Lamping & Veach jump consistent hash) so crossing a
/// `shard_count` threshold moves only ~`1/N` of items instead of remapping ~50% of all
/// shards at once.
fn jump_consistent_hash(mut key: u64, num_buckets: u64) -> u64 {
    let mut b: i64 = -1;
    let mut j: i64 = 0;
    while j < num_buckets as i64 {
        b = j;
        key = key.wrapping_mul(2862933555777941757).wrapping_add(1);
        j = (((b + 1) as f64) * (((1i64 << 31) as f64) / (((key >> 33) + 1) as f64))) as i64;
    }
    b as u64
}

/// The generated functions and data that share an object file.
type Shard = (Vec<(String, Arc<mono::Made>)>, Vec<Arc<mono::MadeStatic>>);

/// Bump to invalidate cached object code after a code generator change.
const CODEGEN_VERSION: &str = "37";

#[derive(Clone, Copy)]
pub(crate) struct LinkRecord {
    pub link: Hash,
    pub plan: Hash,
    pub output: FileStamp,
}

/// Whether a link takes the program's objects in archives: not for the browser or Windows,
/// whose linkers are left the loose files, nor when `EBE_ARCHIVE_OBJECTS=0` says not to.
fn archive_objects() -> bool {
    let target = ebe_sema::target::current();
    !target.is_wasm()
        // Microsoft's linker is not known to take archives without a symbol table; lld does
        && (!target.is_windows() || ebe_codegen::windows_lld())
        && std::env::var("EBE_ARCHIVE_OBJECTS").map_or(true, |v| v != "0")
}

/// The units of each archive, by archive, in a fixed order.
fn archive_groups(units: &[Unit]) -> Vec<(&str, Vec<usize>)> {
    let mut groups: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (index, unit) in units.iter().enumerate() {
        groups.entry(unit.archive_group()).or_default().push(index);
    }
    groups.into_iter().collect()
}

/// Where the archive of these units goes, named after its members; `None` while one of them
/// has no object yet.
fn archive_path<'a>(
    dir: &Path,
    group: &str,
    members: impl Iterator<Item = &'a Unit>,
) -> Option<PathBuf> {
    let mut fp = Fingerprint::new("object archive");
    fp.str(group);
    for unit in members {
        fp.str(&unit.file_name()?);
    }
    Some(dir.join(format!("{}.a", &ebe_cache::hex(&fp.finish())[..24])))
}

/// Whether a build links the C packages as shared libraries: a dev build of a program or
/// its tests for the Mac or the Linux machine it is built on, not one that must run on its
/// own (`ebe bundle`, a build for a phone or the browser), nor when `EBE_SHARED_NATIVE=0`
/// says not to.
fn dev_shared_native(options: BuildOptions, target: Target) -> bool {
    let machine = ebe_sema::target::current();
    machine.is_host()
        && (machine.is_macos() || machine.is_linux())
        && options.profile == ebe_codegen::BuildProfile::Dev
        && !options.standalone
        && matches!(target, Target::Program | Target::Tests)
        && std::env::var("EBE_SHARED_NATIVE").map_or(true, |v| v != "0")
}

/// The shared library of a C package for dev builds: its archive linked whole, with the
/// system libraries, frameworks and flags it needs. It is made once, beside the archive,
/// named after what it is made from; a program finds it by its absolute directory. When the
/// archive has a name in the machine-wide cache, so has the library, which is then taken
/// from there or kept there.
fn dev_shared_library(
    lib: &NativeLib,
    archive: &Path,
    backend: ebe_codegen::Backend,
) -> Result<PathBuf, String> {
    let mut fp = Fingerprint::new("dev shared library");
    match &lib.content_key {
        Some(key) => fp.str("archive content").hash(key),
        None => fp.str(&archive.to_string_lossy()),
    };
    for list in [&lib.libs, &lib.frameworks, &lib.link_flags] {
        fp.str("list");
        for item in list {
            fp.str(item);
        }
    }
    let dir = archive.parent().unwrap_or(Path::new("."));
    let extension = ebe_sema::target::current().dylib_ext();
    let stem = format!("lib{}-dev-", ebe_native::file_name_safe(&lib.package));
    let file = format!("{stem}{}.{extension}", &ebe_cache::hex(&fp.finish())[..16]);
    let library = dir.join(&file);
    if library.is_file() {
        return Ok(library);
    }
    let key = fp.finish();
    let store = lib.content_key.and(ebe_cache::shared::global());
    if let Some(store) = store
        && store.fetch_file(ebe_native::SHARED_DYLIB_NAMESPACE, &key, extension, &library)
    {
        remove_older_libraries(dir, &library, &stem, extension);
        return Ok(library);
    }
    static MADE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let attempt = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temporary = dir.join(format!("{file}.{}-{attempt}.tmp", std::process::id()));
    let inputs = ebe_codegen::LinkInputs {
        libs: lib.libs.clone(),
        frameworks: lib.frameworks.clone(),
        flags: lib.link_flags.clone(),
        kind: ebe_codegen::LinkKind::Shared { file: file.clone() },
        ..Default::default()
    };
    let made = ebe_codegen::link_with(backend, &[archive.to_path_buf()], &inputs, &temporary)
        .and_then(|()| {
            std::fs::rename(&temporary, &library).map_err(|e| format!("{}: {e}", library.display()))
        });
    if let Err(error) = made {
        let _ = std::fs::remove_file(&temporary);
        return Err(format!("cannot make the shared library of `{}`: {error}", lib.package));
    }
    if let Some(store) = store {
        let _ = store.store_file(ebe_native::SHARED_DYLIB_NAMESPACE, &key, extension, &library);
    }
    remove_older_libraries(dir, &library, &stem, extension);
    Ok(library)
}

/// Remove the shared libraries of the package's earlier archives.
fn remove_older_libraries(dir: &Path, library: &Path, stem: &str, extension: &str) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
            let name =
                path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if path != library && name.starts_with(stem) && name.ends_with(extension) {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

fn output_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    (meta.is_file() && is_executable(&meta)).then(|| workspace::stamp_metadata(path, &meta))
}

#[cfg(unix)]
fn is_executable(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.mode() & 0o111 != 0
}

/// Windows has no execute bit: the `.exe` name is what makes a file a program.
#[cfg(windows)]
fn is_executable(_: &std::fs::Metadata) -> bool {
    true
}

/// Where under `.ebe` what is built for another machine goes: `web` for the browser,
/// `target/<triple>` for a phone; `None` for this machine.
pub fn other_target_dir() -> Option<PathBuf> {
    let target = ebe_sema::target::current();
    if target.is_host() {
        None
    } else if target.is_wasm() {
        Some(PathBuf::from(if target.has_threads() { "web-threads" } else { "web" }))
    } else {
        Some(Path::new("target").join(target.triple()))
    }
}

/// Location of the executable and its objects for a build configuration.
pub fn build_dir(root: &Path, options: BuildOptions) -> PathBuf {
    let dot_ebe = root.join(".ebe");
    let dir = if let Some(other) = other_target_dir() {
        dot_ebe.join(other).join(&*options.variant_name())
    } else if options.hot {
        dot_ebe.join("build-hot").join(&*options.variant_name())
    } else if options == BuildOptions::default() {
        dot_ebe.join("build")
    } else {
        dot_ebe.join("build-variants").join(&*options.variant_name()).join(options.backend_name())
    };
    workspace::feature_directory(dir)
}

/// Location of the executable that runs the tests of the core library, and its objects.
pub fn core_test_build_dir(root: &Path, options: BuildOptions) -> PathBuf {
    if let Some(other) = other_target_dir() {
        return root.join(".ebe").join(other).join("core-test").join(&*options.variant_name());
    }
    root.join(".ebe").join("core-test").join(&*options.variant_name()).join(options.backend_name())
}

/// Location of the executable of the core library's doc tests and its objects.
pub fn core_doctest_build_dir(root: &Path, options: BuildOptions) -> PathBuf {
    if let Some(other) = other_target_dir() {
        return root.join(".ebe").join(other).join("core-doctest").join(&*options.variant_name());
    }
    root.join(".ebe")
        .join("core-doctest")
        .join(&*options.variant_name())
        .join(options.backend_name())
}

/// Where `ebe test --doc --core` writes its copy of the core library.
pub fn core_doctest_sources(root: &Path) -> PathBuf {
    root.join(".ebe").join("core-doctest").join("core")
}

/// Location of the test executable and its objects for a build configuration.
pub fn test_build_dir(root: &Path, options: BuildOptions) -> PathBuf {
    let dir = if ebe_sema::target::current().is_wasm() {
        root.join(".ebe").join("web-test").join(&*options.variant_name())
    } else if let Some(other) = other_target_dir() {
        root.join(".ebe").join(other).join("test").join(&*options.variant_name())
    } else {
        root.join(".ebe").join("test").join(&*options.variant_name()).join(options.backend_name())
    };
    workspace::feature_directory(dir)
}

#[derive(Debug, Default)]
pub struct BuildResult {
    pub diagnostics: BTreeMap<PathBuf, Vec<FileDiagnostic>>,
    /// Path of the linked executable when the build succeeded: the root package's
    /// program, or else the first one built.
    pub output: Option<PathBuf>,
    /// Every program built, by name, the root package's first.
    pub outputs: Vec<(String, PathBuf)>,
    /// The logical entry source of each built example, by executable name.
    pub example_mains: BTreeMap<String, String>,
    /// A failure that is not tied to a source location (for example a linker error).
    pub error: Option<String>,
    /// Things worth telling the user about a successful step, such as a native library that
    /// had to be compiled.
    pub notes: Vec<String>,
    /// The tests in a test executable. A test is run by passing its position in this list
    /// as the first argument.
    pub tests: Vec<TestInfo>,
    /// The shared library `[lib]` makes, when it was built.
    pub libraries: Vec<PathBuf>,
    /// The disk revision (`Engine::disk_revision`) of the files the build was made from, so
    /// that a watcher knows which changes it has not seen.
    pub revision: u64,
    /// The patch a hot patch build made for the running program.
    pub patch: Option<HotPatch>,
    /// Why a hot patch build could not patch the running program, which has to be built
    /// whole and started again.
    pub restart: Option<String>,
}

/// A library that brings the changes since a hot build into the running program.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotPatch {
    /// The library, beside which `<library>.symbols` lists the functions it replaces, one on
    /// each line: the program's runtime points each one's slot at the library's code.
    pub library: PathBuf,
    /// The functions whose code is not what the running program has, as source names
    /// (`Dog::speak`, `helper`).
    pub changed: Vec<String>,
    /// `main` is among them; it goes on running its old code, having been called already.
    pub main_changed: bool,
}

/// What a hot build was linked from, which its patches are measured against.
#[derive(Debug, Clone)]
pub(crate) struct HotBase {
    /// The program the patches are for.
    program: PathBuf,
    /// The native archives, libraries and flags it was linked with.
    inputs: Hash,
    /// Each function a patch can replace: its signature and its code.
    fns: HashMap<String, (Hash, Hash)>,
    /// Each generated function and each static.
    items: HashMap<String, Hash>,
    /// The layout of each type of the project.
    adts: HashMap<DefId, (String, Hash)>,
    /// The fingerprint of each object of a file.
    units: HashMap<String, Hash>,
    /// The symbol of the user's `main`.
    main: String,
    /// How many patches were made for it.
    patches: u32,
    /// The code of each function as the latest patch had it, to say what the next changes.
    latest: HashMap<String, Hash>,
    /// What the latest patch was made of: a patch of the same is not made again.
    latest_patch: Hash,
}

/// What a patch is to replace, worked out while planning it.
struct PatchPlan {
    /// The library to write.
    library: PathBuf,
    /// Every patchable function in it.
    symbols: Vec<String>,
    changed: Vec<String>,
    main_changed: bool,
    /// The code of each function the program has once the patch is in.
    code: HashMap<String, Hash>,
    /// What the patch is made of.
    fingerprint: Hash,
}

/// The name of a function as its source says it: `_E3_12_speak` is `speak`.
fn source_name(symbol: &str, env: &Env, body: &Body) -> String {
    let short = symbol.rsplit_once('_').map_or(symbol, |(_, name)| name).to_string();
    let sig = env.fn_sig(body.def);
    let owner =
        sig.and_then(|sig| sig.parent).or_else(|| match sig.and_then(|sig| sig.self_ty.as_ref()) {
            Some(Ty::Adt(id, _)) => Some(*id),
            _ => None,
        });
    match owner.and_then(|id| env.adt(id)) {
        Some(adt) => format!("{}::{short}", adt.name),
        None => short,
    }
}

/// A symbol as its source names it: `_E3_12_speak_00ff..` is `speak`, as panics name it.
fn pretty_symbol(symbol: &str) -> String {
    let mut rest = symbol;
    if let Some(after) = rest.strip_prefix("_E") {
        let mut parts = after.splitn(3, '_');
        if let (Some(file), Some(index), Some(name)) = (parts.next(), parts.next(), parts.next())
            && file.bytes().all(|b| b.is_ascii_digit())
            && index.bytes().all(|b| b.is_ascii_digit())
        {
            rest = name;
        }
    }
    match rest.rsplit_once('_') {
        Some((name, hash)) if hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()) => {
            name.to_string()
        }
        _ => rest.to_string(),
    }
}

/// What a function does, whatever lines it is on: its MIR without its places in the file, so
/// that an edit above a function leaves its hash alone.
pub(crate) fn code_hash(body: &Body) -> Hash {
    let mut body = body.clone();
    body.span = (0, 0);
    body.lines = Default::default();
    body.locals.iter_mut().for_each(|local| local.span = (0, 0));
    for block in &mut body.blocks {
        block.spans.iter_mut().for_each(|span| *span = (0, 0));
        block.term_span = (0, 0);
    }
    serialized_hash(&body)
}

/// What a function's callers rely on: its name, what it takes and gives, what it belongs to.
fn signature_key(env: &Env, body: &Body) -> Hash {
    let text = match env.fn_sig(body.def) {
        Some(sig) => format!(
            "{} {:?} {:?} {:?} {:?} {:?}",
            sig.name,
            sig.params.iter().map(|p| &p.1).collect::<Vec<_>>(),
            // what a caller gets, also where the signature only says `impl`
            env.reveal(&sig.ret),
            sig.parent,
            sig.trait_decl,
            sig.self_kind
        ),
        None => format!(
            "{:?} {:?}",
            body.locals.iter().take(body.arg_count as usize + 1).map(|l| &l.ty).collect::<Vec<_>>(),
            body.def
        ),
    };
    ebe_cache::hash(text.as_bytes())
}

/// What the values of a type look like in memory: its fields and variants and their types.
fn layout_key(adt: &ebe_sema::scope::AdtDef) -> Hash {
    use ebe_sema::scope::AdtKind;
    let mut text = format!("{} {:?}", adt.name, adt.generics);
    match &adt.kind {
        AdtKind::Struct(fields) => {
            for field in fields {
                text.push_str(&format!(" {}:{:?}", field.name, field.ty));
            }
        }
        AdtKind::Enum(variants) => {
            for variant in variants {
                text.push_str(&format!(" | {} {:?} {}", variant.name, variant.kind, variant.value));
                for field in &variant.fields {
                    text.push_str(&format!(" {}:{:?}", field.name, field.ty));
                }
            }
        }
    }
    ebe_cache::hash(text.as_bytes())
}

/// Which programs of the project to build.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Bins {
    /// Every one.
    #[default]
    All,
    /// The root package's, or the only one: what `ebe run` runs.
    Default,
    Named(String),
    /// The package's example of this name (`examples/<name>`), and nothing else.
    Example(String),
    /// Every example of the package.
    Examples,
}

impl Bins {
    /// Whether the programs are examples, which link the package's dev-dependencies.
    pub fn are_examples(&self) -> bool {
        matches!(self, Bins::Example(_) | Bins::Examples)
    }
}

/// The name a build gives the program of the example `name`: `examples/<name>`, which no
/// `[bin]` can be called, and where its executable is put.
pub fn example_binary_name(name: &str) -> String {
    format!("{}/{name}", ebe_sema::scope::EXAMPLES)
}

/// What to link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    /// The program, starting at `main`.
    Program,
    /// A runner for the project's `#[test]` functions.
    Tests,
    /// The shared library of `[lib]`: the root package's `#[export]` functions.
    Library,
    /// The static library of `[lib]`: partially linked and archived with its C exports.
    StaticLibrary,
}

impl Target {
    fn key(self) -> &'static str {
        match self {
            Self::Program => "program",
            Self::Tests => "tests",
            Self::Library => "library",
            Self::StaticLibrary => "static-library",
        }
    }

    fn directory(self, root: &Path, options: BuildOptions) -> PathBuf {
        match self {
            Self::Program | Self::Library | Self::StaticLibrary => build_dir(root, options),
            Self::Tests => test_build_dir(root, options),
        }
    }
}

impl BuildResult {
    pub fn has_errors(&self) -> bool {
        self.error.is_some()
            || self.diagnostics.values().flatten().any(|d| d.severity == Severity::Error)
    }
}

/// The packages a build needs that no file of the program may import.
fn require_for(s: &mut Session<'_>, options: BuildOptions, target: Target) {
    if options.hot {
        s.require_core("core/hot");
    }
    if target == Target::Tests {
        s.require_core(ebe_sema::scope::TESTING);
    }
}

fn native_configured(ws: &Workspace) -> bool {
    ws.manifest.native.is_some() || ws.deps.values().any(|dep| dep.manifest.native.is_some())
}

/// Fold the feature-driven `[native]` tables into the ordinary config of one package's C
/// build: definitions for features on and off, and frameworks for features on. This is done
/// before `ebe-native` sees the config, so a build with other features gets its own native
/// archive (through `cfg.defines`) without that crate knowing about features.
fn fold_feature_native_config(cfg: &mut ebe_native::Native, features: &ebe_sema::cfg::Features) {
    for (feature, defines) in std::mem::take(&mut cfg.feature_defines) {
        if features.enabled.contains(&feature) {
            cfg.defines.extend(defines);
        }
    }
    for (feature, defines) in std::mem::take(&mut cfg.feature_defines_off) {
        if !features.enabled.contains(&feature) {
            cfg.defines.extend(defines);
        }
    }
    for (feature, frameworks) in std::mem::take(&mut cfg.feature_frameworks) {
        if features.enabled.contains(&feature) {
            for name in frameworks {
                if !cfg.frameworks.contains(&name) {
                    cfg.frameworks.push(name);
                }
            }
        }
    }
}

/// The packages of the project with a `[native]` section, as the section reads for the
/// target: a package before the packages it depends on, which is the order of a link. With
/// `dev`, for the examples and tests, the dev-dependencies' too, before the project, which
/// one of them may depend on.
fn native_packages(root: &Path, ws: &Workspace, dev: bool) -> Vec<NativePackage> {
    fn visit(
        owner: Option<String>,
        ws: &Workspace,
        seen: &mut BTreeSet<Option<String>>,
        post: &mut Vec<Option<String>>,
    ) {
        if !seen.insert(owner.clone()) {
            return;
        }
        for dep in ws.direct_deps(owner.as_deref()) {
            if ws.deps.contains_key(&dep) {
                visit(Some(dep), ws, seen, post);
            }
        }
        post.push(owner);
    }
    let mut order = Vec::new();
    let mut seen = BTreeSet::new();
    visit(None, ws, &mut seen, &mut order);
    if dev {
        for name in ws.dev_roots() {
            visit(Some(name), ws, &mut seen, &mut order);
        }
    }
    order.reverse();
    let target = ebe_sema::target::current();
    let mut packages = Vec::new();
    for owner in order {
        let (package, dir, manifest) = match &owner {
            None => (ws.manifest.package.name.clone(), root.to_path_buf(), &ws.manifest),
            Some(name) => {
                let dep = &ws.deps[name];
                (dep.name.clone(), dep.root.clone(), &dep.manifest)
            }
        };
        if let Some(native) = &manifest.native {
            let mut cfg = native.for_target(target);
            let features = ws.features_of(owner.as_deref().unwrap_or(""));
            fold_feature_native_config(&mut cfg, features);
            packages.push(NativePackage { package, dir, cfg });
        }
    }
    packages
}

/// What makes the programs of the project apps of the phone they are built for, when a
/// package says how such an app starts: `entry` for iOS, `activity` for Android.
fn phone_app(root: &Path, ws: &Workspace) -> Result<Option<crate::bundle::Phone>, String> {
    let target = ebe_sema::target::current();
    if !target.is_mobile() {
        return Ok(None);
    }
    // a package after those it depends on: it has the last word
    let mut packages = native_packages(root, ws, false);
    packages.reverse();
    let starts = packages
        .iter()
        .any(|p| if target.is_ios() { p.cfg.entry.is_some() } else { p.cfg.activity.is_some() });
    if !starts {
        return Ok(None);
    }
    let minimum = if target.is_ios() {
        ebe_codegen::toolchain::ios_minimum()?
    } else {
        ebe_codegen::toolchain::android_api()?
    };
    Ok(Some(crate::bundle::Phone {
        simulator: target.is_simulator(),
        minimum,
        plists: packages.iter().filter_map(|p| Some(p.dir.join(p.cfg.plist.as_ref()?))).collect(),
        activity: packages.iter().rev().find_map(|p| p.cfg.activity.clone()),
        java: packages
            .iter()
            .flat_map(|p| p.cfg.java.iter().map(|file| p.dir.join(file)))
            .collect(),
        build_tools: target
            .is_android()
            .then(ebe_codegen::toolchain::android_build_tools)
            .flatten(),
        platform_jar: target
            .is_android()
            .then(|| {
                ebe_codegen::toolchain::android_platform_jar(crate::bundle::android_target_sdk())
            })
            .flatten(),
        java_home: target.is_android().then(ebe_codegen::toolchain::java_home).flatten(),
        debuggable: false,
        device: None,
        unsigned: false,
        frameworks: if target.is_ios() {
            let mut frameworks = Vec::new();
            for p in &packages {
                for file in &p.cfg.xcframeworks {
                    let found = ebe_native::xcframework(
                        &p.package,
                        &p.dir,
                        file,
                        target.is_simulator(),
                        p.cfg.xcframeworks_hint.as_deref(),
                    )?;
                    frameworks.push(crate::bundle::PhoneFramework {
                        name: found.name,
                        dir: found.dir,
                        dynamic: found.dynamic,
                    });
                }
            }
            frameworks
        } else {
            Vec::new()
        },
        gradle: {
            let mut gradle = crate::bundle::PhoneGradle::default();
            for p in packages.iter().filter(|_| target.is_android()) {
                let Some(more) = &p.cfg.gradle else { continue };
                gradle.java.extend(more.java.iter().map(|file| p.dir.join(file)));
                for library in &more.dependencies {
                    if !gradle.dependencies.contains(library) {
                        gradle.dependencies.push(library.clone());
                    }
                }
                for repository in &more.repositories {
                    // an address as it is, a directory by where it is on this machine
                    let place = if repository.contains("://") {
                        repository.clone()
                    } else {
                        p.dir.join(repository).to_string_lossy().into_owned()
                    };
                    if !gradle.repositories.contains(&place) {
                        gradle.repositories.push(place);
                    }
                }
            }
            gradle
        },
    }))
}

fn core_native_packages(ws: &Workspace, active_paths: &[String]) -> Vec<NativePackage> {
    let target = ebe_sema::target::current();
    if target.is_wasm() {
        return Vec::new();
    }
    let mut subpkgs: BTreeSet<&str> = BTreeSet::new();
    for path in active_paths {
        if let Some(rest) = path.strip_prefix("core/")
            && let Some((subpkg, _)) = rest.split_once('/')
        {
            subpkgs.insert(subpkg);
        }
    }
    let mut packages = Vec::new();
    let mut rematerialised = false;
    for subpkg in subpkgs {
        let dir = ws.core.join(subpkg);
        if !dir.is_dir() && !rematerialised {
            // A running daemon can outlive a deleted `.ebe/builds/<id>/core` directory.
            let _ = crate::workspace::materialise_core(&ws.core);
            rematerialised = true;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let mut sources: Vec<String> = entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("c") {
                    path.file_name().and_then(|n| n.to_str()).map(str::to_string)
                } else {
                    None
                }
            })
            .collect();
        if sources.is_empty() {
            continue;
        }
        sources.sort();
        let cfg = ebe_native::Native { sources, ..Default::default() };
        packages.push(NativePackage { package: format!("core-{subpkg}"), dir, cfg });
    }
    packages
}

fn ensure_native_packages(
    root: &Path,
    packages: Vec<NativePackage>,
    progress: &Progress,
    details: &mut BuildTimingDetails,
) -> Result<Vec<NativeLib>, String> {
    let target = ebe_sema::target::current();
    let kit = ebe_codegen::toolchain::kit()?;
    let env = NativeEnv {
        cc: ebe_codegen::cc(),
        target,
        cc_target_args: ebe_codegen::cc_target_args(),
        ar: ebe_codegen::ar(),
        kit: kit.map(|kit| kit.version.clone()).unwrap_or_default(),
        sysroot: kit.map(|kit| kit.sysroot.clone()),
        minimum: if target.is_ios() {
            ebe_codegen::toolchain::ios_minimum()?
        } else if target.is_android() {
            ebe_codegen::toolchain::android_api()?
        } else {
            String::new()
        },
    };
    // The sources being compiled, the latest started last. What is shown is one of them: the
    // one started last, and at the end the one everything waits for.
    let compiling: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());
    let shown = |(package, source): &(String, String)| {
        let file = source.rsplit(['/', '\\']).next().unwrap_or(source);
        format!("{package}: {file}")
    };
    // Different feature selections get their own archives: switching back to one reuses
    // what it built before instead of compiling the C sources again.
    let build_dir = workspace::feature_directory(root.join(".ebe").join("build").join("native"));
    let details = std::sync::Mutex::new(details);
    ebe_native::ensure_all(root, Some(&build_dir), packages, &env, &|event| match event {
        ebe_native::Event::Waiting { package } => {
            progress.detail(&format!("waiting for another build of `{package}`"));
        }
        ebe_native::Event::Cargo { package, line } => {
            // `Compiling tokio v1.40.0 (/where/it/is)`: the directory is not news
            let said = line.split_once(" (").map_or(line, |(said, _)| said);
            progress.detail(&format!("cargo ({package}): {said}"));
        }
        ebe_native::Event::CargoFinished { package, elapsed } => {
            *details
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .cargo
                .entry(package.to_string())
                .or_default() += micros(elapsed);
        }
        ebe_native::Event::Sources { total } => progress.begin(Doing::Native, total),
        ebe_native::Event::Compiling { package, source } => {
            let started = (package.to_string(), source.to_string());
            progress.detail(&shown(&started));
            compiling.lock().unwrap_or_else(|e| e.into_inner()).push(started);
        }
        ebe_native::Event::Compiled { package, source } => {
            let mut compiling = compiling.lock().unwrap_or_else(|e| e.into_inner());
            compiling.retain(|(p, s)| p != package || s != source);
            if let Some(still) = compiling.last() {
                progress.detail(&shown(still));
            }
            drop(compiling);
            progress.tick();
        }
        ebe_native::Event::SourcesFinished { elapsed } => {
            details.lock().unwrap_or_else(|e| e.into_inner()).native_compile += micros(elapsed);
        }
        ebe_native::Event::Archiving { package } => {
            progress.detail(&format!("archiving {package}"))
        }
        ebe_native::Event::ArchiveFinished { elapsed } => {
            details.lock().unwrap_or_else(|e| e.into_inner()).native_archive += micros(elapsed);
        }
    })
}

fn ensure_native(
    root: &Path,
    ws: &Workspace,
    progress: &Progress,
    dev: bool,
    details: &mut BuildTimingDetails,
) -> Result<Vec<NativeLib>, String> {
    progress.begin(Doing::Native, 0);
    let packages = native_packages(root, ws, dev);
    ensure_native_packages(root, packages, progress, details)
}

impl Engine {
    /// What makes the project's programs apps of the phone they are built for, or `None`
    /// when they are programs for a shell: on a desktop, and where no package starts an app.
    pub fn phone(&self) -> Result<Option<crate::bundle::Phone>, String> {
        let ws = self.refreshed_disk_session().ws.clone();
        phone_app(&self.root, &ws)
    }

    /// Compile and link what is on disk.
    pub fn build(&self) -> BuildResult {
        self.build_with(BuildOptions::default())
    }

    /// Compile and link what is on disk using the selected backend and profile: every
    /// program of the project.
    pub fn build_with(&self, options: BuildOptions) -> BuildResult {
        self.build_bins(options, &Bins::All)
    }

    /// Compile and link the programs `bins` selects.
    pub fn build_bins(&self, options: BuildOptions, bins: &Bins) -> BuildResult {
        self.build_bins_reporting(options, bins, &Progress::new())
    }

    /// `build_bins`, saying in `progress` how far the build is.
    pub fn build_bins_reporting(
        &self,
        options: BuildOptions,
        bins: &Bins,
        progress: &Progress,
    ) -> BuildResult {
        let dev = bins.are_examples();
        self.build_preparing_native(
            Target::Program,
            options,
            bins,
            false,
            progress,
            |root, ws, details| ensure_native(root, ws, progress, dev, details),
        )
    }

    /// Compile what changed since the last hot build of the program `bins` selects into a
    /// patch for it, which the running program loads (`BuildResult::patch`); or say why the
    /// change needs the program built whole and started again (`BuildResult::restart`).
    pub fn build_hot_patch(&self, options: BuildOptions, bins: &Bins) -> BuildResult {
        self.build_hot_patch_reporting(options, bins, &Progress::new())
    }

    /// `build_hot_patch`, saying in `progress` how far the build is.
    pub fn build_hot_patch_reporting(
        &self,
        options: BuildOptions,
        bins: &Bins,
        progress: &Progress,
    ) -> BuildResult {
        let options = BuildOptions { hot: true, ..options };
        let dev = bins.are_examples();
        self.build_preparing_native(
            Target::Program,
            options,
            bins,
            true,
            progress,
            |root, ws, details| ensure_native(root, ws, progress, dev, details),
        )
    }

    /// Compile what is on disk and link an executable that runs its `#[test]` functions.
    pub fn build_tests(&self, options: BuildOptions) -> BuildResult {
        self.build_tests_reporting(options, &Progress::new())
    }

    /// `build_tests`, saying in `progress` how far the build is.
    pub fn build_tests_reporting(&self, options: BuildOptions, progress: &Progress) -> BuildResult {
        self.build_preparing_native(
            Target::Tests,
            options,
            &Bins::All,
            false,
            progress,
            |root, ws, details| ensure_native(root, ws, progress, true, details),
        )
    }

    /// The programs of the project, the root package's first.
    pub fn binaries(&self) -> Result<Vec<Binary>, String> {
        let mut s = self.refreshed_disk_session();
        let result = s.binaries(&Bins::All);
        s.flush();
        result
    }

    fn build_preparing_native(
        &self,
        target: Target,
        mut options: BuildOptions,
        bins: &Bins,
        patch: bool,
        progress: &Progress,
        mut prepare_native: impl FnMut(
            &Path,
            &Workspace,
            &mut BuildTimingDetails,
        ) -> Result<Vec<NativeLib>, String>,
    ) -> BuildResult {
        let mut result = BuildResult::default();
        if let Ok(profile) =
            crate::profile::resolve(&self.workspace().manifest, options.profile_name())
        {
            options = profile.tune(options);
        }
        options.cpu_given = false;
        if options.hot || options.backend != ebe_codegen::Backend::Llvm {
            options.lto = ebe_codegen::Lto::None;
        }
        let identity = match options.target_identity() {
            Ok(identity) => identity,
            Err(error) => {
                result.error = Some(error);
                return result;
            }
        };
        // Builds share native archives and can target the same output. Editor sessions
        // still use the compiler state independently while code is generated.
        let (_build, waited) = match self.build_lock.try_lock() {
            Ok(build) => (build, None),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => (poisoned.into_inner(), None),
            Err(std::sync::TryLockError::WouldBlock) => {
                // another build is running: its progress is what there is to show meanwhile
                let started = Instant::now();
                progress.follow(&self.active);
                let build = self.build_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                progress.unfollow();
                (build, Some(started.elapsed()))
            }
        };
        let _active = self.active.occupy(progress);
        if let Some(waited) = waited {
            // What the other build did since this request began is not this request's work:
            // its stages are not counted, only the time spent waiting for it.
            let mut st = self.lock();
            st.counters = Counters::default();
            st.timings = Timings { queued: micros(waited), ..Timings::default() };
        }
        // a build of programs that finds everything as the last one left it
        let memoized = target == Target::Program && !patch && !options.hot;
        // what the native step answered while the memo was checked, for the first attempt
        let mut carried: Option<Carried> = None;
        let mut scanned = false;
        // checking the memo ran the native step: that was the first attempt
        let mut first_attempt = 0;
        if memoized {
            progress.begin(Doing::Scan, 0);
            match self.memoized_build(
                options,
                bins,
                &mut prepare_native,
                &mut scanned,
                &mut first_attempt,
            ) {
                Ok(result) => return result,
                Err(native) => carried = native,
            }
        }
        let mut built_from_native: Vec<NativeLib> = Vec::new();
        const MAX_ATTEMPTS: usize = 3;
        let mut plan = None;
        for attempt in first_attempt..MAX_ATTEMPTS {
            let mut s = if attempt == first_attempt && scanned {
                self.session(View::Disk)
            } else {
                progress.begin(Doing::Scan, 0);
                self.refreshed_disk_session()
            };
            s.progress = Some(progress.clone());
            progress.begin(Doing::Check, 0);
            require_for(&mut s, options, target);
            result.revision = s.st.disk_revision;
            // what cannot be instantiated shows when the link is planned
            result.diagnostics = s.checked_diagnostics();
            s.flush();
            // a program is built without its tests and the package's examples, so what is
            // wrong in them does not stop it
            if target == Target::Program {
                let examples = self.root.join(ebe_sema::scope::EXAMPLES);
                // but the examples being built are checked as any program is
                let built: Option<Vec<PathBuf>> = match bins {
                    Bins::Examples => None,
                    Bins::Example(name) => {
                        let dir =
                            s.ws.manifest
                                .example
                                .get(name)
                                .map(|e| e.package_path())
                                .filter(|p| !p.is_empty());
                        let dir = dir
                            .as_deref()
                            .map_or(name.as_str(), |p| p.split('/').next().unwrap_or(p))
                            .to_string();
                        Some(vec![examples.join(format!("{dir}.ebe")), examples.join(dir)])
                    }
                    _ => Some(Vec::new()),
                };
                result.diagnostics.retain(|path, _| {
                    !workspace::is_test_file(&path.to_string_lossy())
                        && (!path.starts_with(&examples)
                            || built
                                .as_ref()
                                .is_none_or(|keep| keep.iter().any(|k| path.starts_with(k))))
                });
            }
            // a denied lint does not end the build here: what the link plan finds is
            // reported with it
            if result.diagnostics.values().flatten().any(FileDiagnostic::is_broken) {
                return result;
            }
            let native = if native_configured(&s.ws) {
                // Let editor requests proceed during native work, then validate the
                // revision and plan the link under the same lock as the second scan.
                let ws = s.ws.clone();
                let revision = s.st.disk_revision;
                drop(s);
                let native = match carried.take() {
                    Some((seen, native)) if seen == revision => native,
                    _ => self.prepare_native(&ws, &mut prepare_native),
                };
                s = self.refreshed_disk_session();
                s.progress = Some(progress.clone());
                require_for(&mut s, options, target);
                result.revision = s.st.disk_revision;
                if s.st.disk_revision != revision {
                    result.diagnostics.clear();
                    continue;
                }
                match native {
                    Ok(native) => native,
                    Err(message) => {
                        result.error = Some(message);
                        return result;
                    }
                }
            } else {
                Vec::new()
            };
            result.notes.extend(native.iter().filter_map(NativeLib::note));
            built_from_native.clone_from(&native);
            let mut native = native;
            let core_native = {
                let active = s.packages().active_paths.clone();
                core_native_packages(&s.ws, &active)
            };
            if !core_native.is_empty() {
                let ws = s.ws.clone();
                let revision = s.st.disk_revision;
                drop(s);
                let built = self.prepare_native(&ws, &mut |root, _ws, details| {
                    ensure_native_packages(root, core_native.clone(), progress, details)
                });
                s = self.refreshed_disk_session();
                s.progress = Some(progress.clone());
                require_for(&mut s, options, target);
                result.revision = s.st.disk_revision;
                if s.st.disk_revision != revision {
                    result.diagnostics.clear();
                    continue;
                }
                match built {
                    Ok(mut libs) => {
                        result.notes.extend(libs.iter().filter_map(NativeLib::note));
                        native.append(&mut libs);
                    }
                    Err(message) => {
                        result.error = Some(message);
                        return result;
                    }
                }
            }
            let programs: Vec<(Target, Option<Binary>)> = match target {
                Target::Program => match s.binaries(bins) {
                    Ok(mut found) => {
                        let mut all = Vec::new();
                        // `[lib]` makes the library along with the programs; a library alone
                        // has no `main` in its root package
                        if let Some(lib) = &s.ws.manifest.lib
                            && *bins == Bins::All
                        {
                            if lib.kind.is_empty() {
                                result.error = Some("`[lib] kind` must not be empty".to_string());
                                return result;
                            }
                            if lib.has_dynamic() {
                                all.push((Target::Library, None));
                            }
                            if lib.has_static() {
                                all.push((Target::StaticLibrary, None));
                            }
                            let env = s.packages().env.clone();
                            let has_main = env
                                .package_scope("")
                                .is_some_and(|scope| scope.values.contains_key("main"));
                            found.retain(|b| has_main || !b.package.is_empty());
                        }
                        all.extend(found.into_iter().map(|b| (Target::Program, Some(b))));
                        all
                    }
                    Err(message) => {
                        result.error = Some(message);
                        return result;
                    }
                },
                Target::Tests | Target::Library | Target::StaticLibrary => vec![(target, None)],
            };
            let mut prepared = Vec::new();
            for (target, bin) in &programs {
                let target = *target;
                progress.begin(Doing::Plan, 0);
                if let Some(bin) = bin {
                    progress.detail(&bin.name);
                }
                let made = s.timed(
                    |t| &mut t.mono,
                    |s| s.plan_link(&native, target, bin.as_ref(), options, &identity, patch),
                );
                match made {
                    Ok(made) => prepared.push(made),
                    Err(BuildError::Diagnostic(path, d)) => {
                        s.flush();
                        result.diagnostics.entry(s.absolute(&path)).or_default().push(d);
                        return result;
                    }
                    Err(BuildError::Instantiation(placed, other)) => {
                        s.flush();
                        for (path, d) in placed {
                            result.diagnostics.entry(s.absolute(&path)).or_default().push(d);
                        }
                        result.error = other.into_iter().next();
                        return result;
                    }
                    Err(BuildError::Other(message)) => {
                        s.flush();
                        result.error = Some(message);
                        return result;
                    }
                    Err(BuildError::Restart(reason)) => {
                        s.flush();
                        result.restart = Some(reason);
                        return result;
                    }
                    Err(BuildError::Unchanged) => {
                        s.flush();
                        return result;
                    }
                }
            }
            s.flush();
            plan = Some(prepared);
            break;
        }
        let Some(plans) = plan else {
            result.error =
                Some("the workspace kept changing during build preparation; try again".into());
            return result;
        };
        // what is left is a denied lint, which makes no program either
        if result.has_errors() {
            return result;
        }
        for mut plan in plans {
            result.notes.append(&mut plan.notes);
            let linked = plan.run(progress);
            let mut s = self.session(View::Disk);
            s.st.timings.codegen += micros(plan.codegen_time);
            s.st.timings.link += micros(plan.link_time);
            s.st.timings.details.link_inputs += micros(plan.link_inputs_time);
            s.st.timings.details.linker += micros(plan.linker_time);
            match linked {
                Ok(output) if plan.patch.is_some() => {
                    let made = plan.patch.as_ref().expect("a patch plan");
                    result.patch = Some(HotPatch {
                        library: output,
                        changed: made.changed.clone(),
                        main_changed: made.main_changed,
                    });
                }
                Ok(output) if matches!(plan.target, Target::Library | Target::StaticLibrary) => {
                    result.libraries.push(output)
                }
                Ok(output) => {
                    result.output.get_or_insert_with(|| output.clone());
                    result.outputs.push((plan.name.clone(), output));
                    if let Some(main) = plan.example_main.take() {
                        result.example_mains.insert(plan.name.clone(), main);
                    }
                    result.tests = std::mem::take(&mut plan.tests);
                }
                Err(message) => {
                    result.error = Some(message);
                    return result;
                }
            }
            s.record_link(plan);
            s.flush();
        }
        if memoized && result.error.is_none() && !result.has_errors() {
            let mut s = self.session(View::Disk);
            s.remember_build(options, bins, &built_from_native, &result);
            s.flush();
        }
        result
    }

    fn prepare_native(
        &self,
        ws: &Workspace,
        prepare: &mut impl FnMut(
            &Path,
            &Workspace,
            &mut BuildTimingDetails,
        ) -> Result<Vec<NativeLib>, String>,
    ) -> Result<Vec<NativeLib>, String> {
        let started = Instant::now();
        let mut details = BuildTimingDetails::default();
        let native = prepare(&self.root, ws, &mut details);
        let elapsed = started.elapsed();
        let mut st = self.lock();
        st.timings.native += micros(elapsed);
        st.timings.details.native_compile += details.native_compile;
        st.timings.details.native_archive += details.native_archive;
        for (package, elapsed) in details.cargo {
            *st.timings.details.cargo.entry(package).or_default() += elapsed;
        }
        if let Ok(native) = &native {
            st.counters.native += native.iter().filter(|lib| lib.built.is_some()).count() as u32;
            st.counters.c_files += native
                .iter()
                .filter_map(|lib| lib.built)
                .map(|(files, _)| files as u32)
                .sum::<u32>();
        }
        native
    }

    /// The result of the last successful build of `bins`, when nothing it was made from has
    /// changed since: the sources, the manifests, the native libraries, the files the program
    /// includes, the environment, and the programs it made. Checking that takes a scan, not
    /// the decoding of every file's syntax and checked code after a restart, nor planning
    /// the link again in a daemon that has the project in memory.
    fn memoized_build(
        &self,
        options: BuildOptions,
        bins: &Bins,
        prepare_native: &mut impl FnMut(
            &Path,
            &Workspace,
            &mut BuildTimingDetails,
        ) -> Result<Vec<NativeLib>, String>,
        scanned: &mut bool,
        attempts: &mut usize,
    ) -> Result<BuildResult, Option<Carried>> {
        if std::env::var("EBE_BUILD_MEMO").is_ok_and(|v| v == "0") {
            return Err(None);
        }
        let s = self.refreshed_disk_session();
        *scanned = true;
        let key = memo_key(options, bins, &s.engine.trace_exclude());
        // the memo this daemon wrote saves decoding the one in the cache; one written by an
        // earlier daemon is read from there
        let memo = match s.st.memos.get(&key) {
            Some((_, memo)) => memo.clone(),
            None => {
                let Some((_, bytes)) = s.engine.cache.get(Stage::Links, &key) else {
                    return Err(None);
                };
                let Ok(memo) = postcard::from_bytes::<BuildMemo>(&bytes) else { return Err(None) };
                Arc::new(memo)
            }
        };
        let revision = s.st.disk_revision;
        let ws = s.ws.clone();
        let (s, native) = if native_configured(&ws) {
            drop(s);
            *attempts = 1;
            let native = self.prepare_native(&ws, prepare_native);
            let native = match native {
                Ok(libs)
                    if !libs.iter().any(|lib| lib.built.is_some() || lib.rust_built.is_some()) =>
                {
                    libs
                }
                // what was compiled, or the error, is the build's to report
                other => return Err(Some((revision, other))),
            };
            (self.refreshed_disk_session(), native)
        } else {
            (s, Vec::new())
        };
        let carried =
            || if native.is_empty() { None } else { Some((revision, Ok(native.clone()))) };
        if s.st.disk_revision != revision || s.memo_inputs(options, bins, &native) != memo.inputs {
            return Err(carried());
        }
        let unchanged = |files: &[(PathBuf, Option<FileStamp>)]| {
            files.iter().all(|(path, stamp)| ebe_cache::file_stamp(path).ok() == *stamp)
        };
        if !unchanged(&memo.extra)
            || !unchanged(&memo.libraries)
            || !memo.outputs.iter().all(|(_, path, stamp)| output_stamp(path) == Some(*stamp))
        {
            return Err(carried());
        }
        Ok(BuildResult {
            diagnostics: memo.diagnostics.clone(),
            output: memo.outputs.first().map(|(_, path, _)| path.clone()),
            outputs: memo
                .outputs
                .iter()
                .map(|(name, path, _)| (name.clone(), path.clone()))
                .collect(),
            example_mains: memo.example_mains.clone(),
            libraries: memo.libraries.iter().map(|(path, _)| path.clone()).collect(),
            revision,
            ..BuildResult::default()
        })
    }
}

/// What the native step answered while a build memo was checked, at this disk revision.
type Carried = (u64, Result<Vec<NativeLib>, String>);

/// What a build of programs made, and what it was made from, for `Engine::memoized_build`.
#[derive(Serialize, Deserialize)]
pub(crate) struct BuildMemo {
    /// `Session::memo_inputs`.
    inputs: Hash,
    /// The files the programs include and their icons, as they were (`None`: not there).
    extra: Vec<(PathBuf, Option<FileStamp>)>,
    outputs: Vec<(String, PathBuf, FileStamp)>,
    libraries: Vec<(PathBuf, Option<FileStamp>)>,
    diagnostics: BTreeMap<PathBuf, Vec<FileDiagnostic>>,
    example_mains: BTreeMap<String, String>,
}

/// Where the memo of a build of `bins` with `options` is kept, among the links.
fn memo_key(options: BuildOptions, bins: &Bins, trace_exclude: &[String]) -> String {
    if trace_exclude.is_empty() || options.instrument != ebe_codegen::Instrument::Trace {
        return format!("memo\0{options:?}\0{bins:?}");
    }
    format!("memo\0{options:?}\0{bins:?}\0{trace_exclude:?}")
}

/// Where the stamps of the object/archive files left by a link are kept, among the links.
fn object_files_key(link_key: &str) -> String {
    format!("objects\0{link_key}")
}

impl Session<'_> {
    /// What a build of `bins` with `options` is made from, short of what checking makes of
    /// the sources: every source as it reads, the manifests, the options, the native
    /// libraries, and the environment the compiler, `cc` and `pkg-config` see.
    fn memo_inputs(&self, options: BuildOptions, bins: &Bins, native: &[NativeLib]) -> Hash {
        let mut fp = Fingerprint::new("build memo");
        fp.str(&format!("{options:?} {bins:?} {:?}", self.engine.scope))
            .str(ebe_sema::target::current().name());
        // the memo names its outputs and the included files by where they are: in a copy of
        // the project directory they are still those of the directory it was copied from
        fp.str(&self.engine.root.to_string_lossy());
        if let Some(context) = &self.engine.build_context {
            fp.str(context);
        }
        fp.str(&format!("{:?}", (&self.ws.manifest, &self.ws.deps, &self.ws.errors)));
        for (logical, file) in &self.st.files {
            fp.str(logical).hash(&file.hash).str(file.error.as_deref().unwrap_or(""));
        }
        for lib in native {
            fp.str(&format!(
                "{} {:?} {:?} {:?} {:?} {:?}",
                lib.package,
                lib.archive,
                lib.rust_archive,
                lib.libs,
                lib.frameworks,
                lib.link_flags
            ));
        }
        let mut vars: Vec<(String, String)> = std::env::vars()
            .filter(|(key, _)| {
                (key.starts_with("EBE_")
                    && !matches!(key.as_str(), "EBE_DAEMON_IDLE_SECS" | "EBE_TIMING_DETAILS"))
                    || matches!(
                        key.as_str(),
                        "CC" | "PATH"
                            | "SDKROOT"
                            | "MACOSX_DEPLOYMENT_TARGET"
                            | "EMSDK"
                            | "EMCC"
                            | "EMAR"
                            | "PKG_CONFIG_PATH"
                    )
            })
            .collect();
        vars.sort();
        for (key, value) in vars {
            fp.str(&key).str(&value);
        }
        fp.finish()
    }

    /// Keep what a successful build of programs made, for a later daemon's first build.
    fn remember_build(
        &mut self,
        options: BuildOptions,
        bins: &Bins,
        native: &[NativeLib],
        result: &BuildResult,
    ) {
        // the memo this daemon wrote last is still the one, unless a file changed since or a
        // program was linked again
        let key = memo_key(options, bins, &self.engine.trace_exclude());
        let outputs: Vec<Option<FileStamp>> =
            result.outputs.iter().map(|(_, path)| output_stamp(path)).collect();
        let written = (self.st.disk_revision, outputs);
        if self.st.memos.get(&key).is_some_and(|(seen, _)| *seen == written) {
            return;
        }
        let stamp = |path: &Path| ebe_cache::file_stamp(path).ok();
        let mut extra: BTreeSet<PathBuf> = BTreeSet::new();
        for entries in self.st.mem_stage(Stage::Checked).values() {
            for (_, value) in entries {
                if let Ok(record) = value.clone().downcast::<crate::CheckedRecord>() {
                    extra.extend(record.value.includes.iter().map(|file| file.path.clone()));
                }
            }
        }
        let target = crate::metadata::MetadataTarget::for_target(ebe_sema::target::current());
        for (name, _) in &result.outputs {
            if let Some(icon) =
                crate::metadata::resolve(&self.ws.manifest, &self.engine.root, name, target).icon
            {
                extra.insert(icon);
            }
        }
        let Some(outputs) = result
            .outputs
            .iter()
            .map(|(name, path)| Some((name.clone(), path.clone(), output_stamp(path)?)))
            .collect::<Option<Vec<_>>>()
        else {
            return;
        };
        let memo = BuildMemo {
            inputs: self.memo_inputs(options, bins, native),
            extra: extra
                .into_iter()
                .map(|path| {
                    let s = stamp(&path);
                    (path, s)
                })
                .collect(),
            outputs,
            libraries: result.libraries.iter().map(|path| (path.clone(), stamp(path))).collect(),
            diagnostics: result.diagnostics.clone(),
            example_mains: result.example_mains.clone(),
        };
        if let Ok(payload) = postcard::to_stdvec(&memo) {
            self.st.pending.push(ebe_cache::Entry {
                stage: Stage::Links,
                key: key.clone(),
                fingerprint: memo.inputs,
                payload,
            });
        }
        self.st.memos.insert(key, (written, Arc::new(memo)));
    }
}

enum BuildError {
    Diagnostic(String, FileDiagnostic),
    /// What cannot be instantiated: the problems that have a place in a file, by the file's
    /// logical name, and the ones that have none.
    Instantiation(Vec<(String, FileDiagnostic)>, Vec<String>),
    Other(String),
    /// A hot patch cannot bring the change into the running program, for this reason.
    Restart(String),
    /// A hot patch would have nothing in it: the program has the code already.
    Unchanged,
}

impl From<String> for BuildError {
    fn from(message: String) -> Self {
        BuildError::Other(message)
    }
}

impl From<Vec<mono::MonoError>> for BuildError {
    fn from(errors: Vec<mono::MonoError>) -> Self {
        let (placed, other) = instantiation_diagnostics(errors);
        BuildError::Instantiation(placed, other)
    }
}

/// The diagnostics for what monomorphisation could not make. Each is put where code that is
/// not generic first asks for the instance; the uses on the way from there to the instance,
/// which may be in other files, are lines of the message.
fn instantiation_diagnostics(
    errors: Vec<mono::MonoError>,
) -> (Vec<(String, FileDiagnostic)>, Vec<String>) {
    /// More uses than this are not told one by one: a long chain is mostly a repetition.
    const SHOWN: usize = 6;
    let mut placed: Vec<(String, FileDiagnostic)> = Vec::new();
    let mut other = Vec::new();
    for error in errors {
        let mut trace = error.trace;
        // a function that calls itself with a larger type each time uses itself at one place
        trace.dedup_by(|b, a| a.file == b.file && a.span == b.span);
        let Some(first) = trace.first().cloned() else {
            other.push(error.message);
            continue;
        };
        let mut message = error.message;
        let skipped = trace.len().saturating_sub(SHOWN);
        // a constant's own error is at the constant, with no use to tell
        let uses = trace.iter().filter(|u| !u.within.is_empty());
        for (index, u) in uses.enumerate() {
            // the first of them and the last ones, nearest to the problem
            if index >= 1 && index <= skipped {
                if index == 1 {
                    message.push_str(&format!("\n  ... ({skipped} more)"));
                }
                continue;
            }
            message.push_str(&match u.uses.is_empty() {
                true => format!("\n  the problem is in {} at {}:{}", u.within, u.file, u.line),
                false => format!("\n  {} needs {} at {}:{}", u.within, u.uses, u.file, u.line),
            });
        }
        let mut d = FileDiagnostic::error(first.span, message);
        d.notes.extend(error.note.map(|at| (at, "the operation that fails".to_string())));
        if !placed.iter().any(|(path, old)| *path == first.file && *old == d) {
            placed.push((first.file, d));
        }
    }
    (placed, other)
}

/// What `ebe test` calls a test: `package::function`, the bare function in the project's
/// root package.
pub(crate) fn test_name(package: &str, function: &str) -> String {
    if package.is_empty() {
        function.to_string()
    } else {
        format!("{}::{function}", package.replace('/', "::"))
    }
}

/// A `#[test]` function of a file, for an editor's lenses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestLens {
    /// What `ebe test --exact` takes.
    pub name: String,
    /// The function's name.
    pub span: Span,
    pub ignored: bool,
}

impl Session<'_> {
    /// The example whose program starts at the `main` of the file `path`, and where that
    /// function's name is: what `ebe run --example` takes.
    pub fn example_in(&mut self, path: &Path) -> Option<(String, Span)> {
        let logical = self.logical(path)?;
        let package = self.package_of(&logical);
        let root = ebe_sema::scope::example_root(&package)?;
        let name = if root == package {
            root[ebe_sema::scope::EXAMPLES.len() + 1..].to_string()
        } else {
            let inner = &package[ebe_sema::scope::EXAMPLES.len() + 1..];
            self.ws.manifest.example.iter().find(|(_, e)| e.package_path() == inner)?.0.clone()
        };
        let env = self.packages().env.clone();
        let scope = env.package_scope(&package)?;
        let main = *scope.values.get("main")?;
        if self.logical_of(main.file).as_deref() != Some(logical.as_str()) {
            return None;
        }
        Some((name, scope.def_info.get(&main)?.name_span))
    }

    /// The `#[test]` functions of the project file `path`, in order.
    pub fn tests_in(&mut self, path: &Path) -> Vec<TestLens> {
        let Some(logical) = self.logical(path) else { return Vec::new() };
        if !logical.starts_with("src/") {
            return Vec::new();
        }
        let env = self.packages().env.clone();
        let mut out = Vec::new();
        for scope in env.scopes() {
            for sig in scope.fns.values() {
                let Some(attr) = &sig.test else { continue };
                if self.logical_of(sig.id.file).as_deref() != Some(logical.as_str()) {
                    continue;
                }
                let Some(info) = scope.def_info.get(&sig.id) else { continue };
                out.push(TestLens {
                    name: test_name(&scope.path, &sig.name),
                    span: info.name_span,
                    ignored: attr.ignore.is_some(),
                });
            }
        }
        out.sort_by_key(|t| t.span);
        out
    }
}

impl Session<'_> {
    /// The root package's program, whether or not it is one: what tests are told they are.
    fn root_binary(&self) -> Binary {
        let (declared, implicit) = self.ws.manifest.declared_binaries();
        implicit.or_else(|| declared.into_iter().find(|b| b.package.is_empty())).unwrap_or_else(
            || Binary { name: self.ws.manifest.package.name.clone(), package: String::new() },
        )
    }

    /// Where the icons made for the programs are kept.
    pub(crate) fn app_cache(&self) -> PathBuf {
        self.engine.root.join(".ebe").join("build").join("app")
    }

    /// The package's examples, by name: `examples/<name>.ebe`, `examples/<name>/`, and the
    /// `[example.<name>]` entries that start at another package of an example's directory.
    /// Each is a program named [example_binary_name].
    pub fn examples(&mut self) -> Result<Vec<Binary>, String> {
        let env = self.packages().env.clone();
        let mut found: BTreeMap<String, String> = BTreeMap::new();
        for path in self.paths() {
            if let Some(root) = ebe_sema::scope::example_root(&self.package_of(&path)) {
                let name = &root[ebe_sema::scope::EXAMPLES.len() + 1..];
                found.insert(name.to_string(), root.to_string());
            }
        }
        for (name, example) in &self.ws.manifest.example {
            let package = example.package_path();
            if package.is_empty() {
                continue;
            }
            let package = format!("{}/{package}", ebe_sema::scope::EXAMPLES);
            if env.package_scope(&package).is_none() {
                if let Some(owner) = self.st.groups.owner_directory(&package) {
                    return Err(format!(
                        "`[example.{name}]` names group `{package}`. Its `mod.ebe` joins it to package `{owner}`. Set `package = \"{}\"` or remove the marker",
                        &owner[ebe_sema::scope::EXAMPLES.len() + 1..],
                    ));
                }
                return Err(format!(
                    "`[example.{name}]` in ebe.toml names package `{}`, which is not a directory of `examples/`",
                    &package[ebe_sema::scope::EXAMPLES.len() + 1..]
                ));
            }
            found.insert(name.clone(), package);
        }
        Ok(found
            .into_iter()
            .map(|(name, package)| Binary { name: example_binary_name(&name), package })
            .collect())
    }

    /// The programs of the project that `bins` selects, the root package's first.
    pub(crate) fn binaries(&mut self, bins: &Bins) -> Result<Vec<Binary>, String> {
        match bins {
            Bins::Examples => return self.examples(),
            Bins::Example(name) => {
                let all = self.examples()?;
                let wanted = example_binary_name(name);
                return match all.iter().find(|b| b.name == wanted) {
                    Some(found) => Ok(vec![found.clone()]),
                    None if all.is_empty() => Err(format!(
                        "this package has no example `{name}`: it has no `examples/` directory"
                    )),
                    None => Err(format!(
                        "this package has no example `{name}`; its examples are {}",
                        all.iter()
                            .map(|b| format!(
                                "`{}`",
                                &b.name[ebe_sema::scope::EXAMPLES.len() + 1..]
                            ))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )),
                };
            }
            _ => {}
        }
        let env = self.packages().env.clone();
        let (mut all, implicit) = self.ws.manifest.declared_binaries();
        // the root package is a program when it has a `main`, and when nothing else is
        if let Some(root) = implicit {
            let has_main =
                env.package_scope("").is_some_and(|scope| scope.values.contains_key("main"));
            if has_main || all.is_empty() {
                all.push(root);
            }
        }
        all.sort_by_key(|b| !b.package.is_empty());
        let mut names = BTreeSet::new();
        for b in &all {
            if !names.insert(b.name.as_str()) {
                return Err(format!(
                    "two programs are named `{}`: the root package's is named after the package \
                     unless a `[bin]` without `package` names it",
                    b.name
                ));
            }
            if !b.package.is_empty() && env.package_scope(&b.package).is_none() {
                let dir = format!("src/{}", b.package);
                if let Some(owner) = self.st.groups.owner_directory(&dir) {
                    let owner = owner.strip_prefix("src/").unwrap_or(owner);
                    return Err(format!(
                        "`[bin.{}]` names group `{dir}`. Its `mod.ebe` joins it to package `{owner}`. Set `package = \"{owner}\"` or remove the marker",
                        b.name,
                    ));
                }
                return Err(format!(
                    "`[bin.{}]` in ebe.toml names package `{}`, which is not a directory of `src/`",
                    b.name, b.package
                ));
            }
        }
        let list = || all.iter().map(|b| format!("`{}`", b.name)).collect::<Vec<_>>().join(", ");
        match bins {
            Bins::All => Ok(all.clone()),
            Bins::Named(name) => match all.iter().find(|b| &b.name == name) {
                Some(found) => Ok(vec![found.clone()]),
                None => Err(format!(
                    "this project has no program named `{name}`; its programs are {}",
                    list()
                )),
            },
            Bins::Default => match all.as_slice() {
                [only] => Ok(vec![only.clone()]),
                [first, ..] if first.package.is_empty() => Ok(vec![first.clone()]),
                _ => Err(format!(
                    "this project has more than one program; say which with `--bin`: {}",
                    list()
                )),
            },
            Bins::Example(_) | Bins::Examples => unreachable!("examples are chosen above"),
        }
    }

    fn find_main(&mut self, env: &Env, package: &str) -> Result<DefId, BuildError> {
        let missing = || {
            BuildError::Other(if package.is_empty() {
                "no `main` function found; add `fn main() { ... }` to a file in `src/`".to_string()
            } else if let Some(rest) = package.strip_prefix("examples/") {
                format!(
                    "no `main` function found in the example's package `{rest}`; add `fn main() {{ ... }}` to it, in `examples/`"
                )
            } else {
                format!(
                    "no `main` function found in package `{package}`; add `fn main() {{ ... }}` to a file in `src/{package}/`"
                )
            })
        };
        let scope = env.package_scope(package).ok_or_else(missing)?;
        let id = *scope.values.get("main").ok_or_else(missing)?;
        let sig = scope.fns.get(&id).ok_or_else(missing)?;
        let result = env.core_type("Result");
        let exit_code = env.core_package_type(ebe_sema::scope::PROCESS, "ExitCode");
        let is_exit_code = |ty: &Ty| matches!(ty, Ty::Adt(id, _) if Some(*id) == exit_code);
        let ret_ok = match &sig.ret {
            Ty::Unit => true,
            ty if is_exit_code(ty) => true,
            Ty::Adt(adt, args) => {
                Some(*adt) == result
                    && args.first().is_some_and(|ok| *ok == Ty::Unit || is_exit_code(ok))
            }
            _ => false,
        };
        // `fn main()` or `fn main(args: Vec<String>)`
        let args_ty = env
            .core_type("Vec")
            .zip(env.core_type("String"))
            .map(|(vec, string)| Ty::Adt(vec, vec![Ty::Adt(string, Vec::new())]));
        let params_ok = match sig.params.as_slice() {
            [] => true,
            [(_, ty)] => Some(ty) == args_ty.as_ref(),
            _ => false,
        };
        if sig.track_caller {
            let span = scope.def_info.get(&id).map_or((0, 0), |d| d.name_span);
            let path = self.logical_of(id.file).unwrap_or_default();
            return Err(BuildError::Diagnostic(
                path,
                FileDiagnostic::error(
                    span,
                    "`main` is not called from code, so it cannot be `#[track_caller]`",
                ),
            ));
        }
        if !params_ok || !sig.generics.is_empty() || !ret_ok {
            let span = scope.def_info.get(&id).map_or((0, 0), |d| d.name_span);
            let path = self.logical_of(id.file).unwrap_or_default();
            return Err(BuildError::Diagnostic(
                path,
                FileDiagnostic::error(
                    span,
                    "`main` must take no parameters or `args: Vec<String>`, and return `()`, \
                     `process::ExitCode`, `Result<(), E>` or `Result<ExitCode, E>`",
                ),
            ));
        }
        Ok(id)
    }

    /// The project's own `#[test]` functions, or those of the core library when they are
    /// what is tested, sorted by display name (`package::function`).
    fn find_tests(&mut self, env: &Env) -> Vec<(TestInfo, DefId)> {
        let own = if self.engine.scope.is_core() { "core/" } else { "src/" };
        type Found = (String, String, DefId, u32, ebe_sema::item_tree::TestAttr);
        let found: Vec<Found> = env
            .scopes()
            .flat_map(|scope| scope.fns.values().map(move |sig| (scope, sig)))
            .filter_map(|(scope, sig)| {
                let attr = sig.test.clone()?;
                let logical = self.logical_of(sig.id.file).filter(|p| p.starts_with(own))?;
                let name = test_name(&scope.path, &sig.name);
                let at = scope.def_info.get(&sig.id).map_or(0, |d| d.name_span.0);
                Some((name, logical, sig.id, at, attr))
            })
            .collect();
        let mut tests: Vec<(TestInfo, DefId)> = found
            .into_iter()
            .map(|(name, logical, id, at, attr)| {
                let line = self.text(&logical).map_or(1, |(text, _)| {
                    text[..(at as usize).min(text.len())].matches('\n').count() + 1
                });
                let location = format!("{logical}:{line}");
                let info = TestInfo {
                    name,
                    location,
                    ignore: attr.ignore,
                    panics: attr.panics,
                    allow_leaks: attr.allow_leaks,
                    expected_output: None,
                    left_out: false,
                };
                (info, id)
            })
            .collect();
        tests.sort_by(|a, b| a.0.name.cmp(&b.0.name));
        tests
    }

    /// What a build could not instantiate, by the logical name of the file each problem is
    /// put in: cloning a type that has no clone in generic code, describing a type that is
    /// not `#[reflect]`, and the rest of what is only known once a generic function meets
    /// its types. A build finds them when it plans the link; this finds them for a check,
    /// which makes nothing. It starts from all of the project's own code, tests and
    /// examples included, so it covers every program the project builds. Call it only when
    /// checking found no errors: a function with errors has no body to instantiate.
    pub(crate) fn instantiation_errors(&mut self) -> BTreeMap<String, Vec<FileDiagnostic>> {
        let packages = self.packages();
        let env = packages.env.clone();
        let Ok(lang) = GlueLang::find(&env) else { return BTreeMap::new() };
        let mut checked = Vec::new();
        let mut key = Fingerprint::new("check-instances");
        key.hash(&packages.global);
        for path in &packages.active_paths {
            if let Some((c, fp)) = self.checked(path) {
                key.str(path).hash(&fp);
                checked.push((path.clone(), c, fp));
            }
        }
        // nothing changed since the last check: an editor asks after every pause in typing
        let key = key.finish();
        if let Some((last, found)) = &self.st.check_instances
            && *last == key
        {
            return found.clone();
        }
        let unhashed: Vec<usize> = (0..checked.len())
            .filter(|&i| !checked[i].1.mir.is_empty() && !checked[i].1.has_mir_fingerprints())
            .collect();
        if !unhashed.is_empty() {
            par::map(&unhashed, |&i| checked[i].1.mir_fingerprint(0));
        }
        // worked out on every core: it looks every body up
        par::map(&checked, |(_, c, _)| c.run_fingerprint(&env));
        let mut bodies: HashMap<DefId, &Body> = HashMap::new();
        let mut fingerprints: HashMap<DefId, (Hash, Hash)> = HashMap::new();
        let mut whole: Vec<&Body> = Vec::new();
        let mut file_wholes: Vec<Vec<&Body>> = vec![Vec::new(); checked.len()];
        for (which, (path, c, file_fp)) in checked.iter().enumerate() {
            // as a build has it, with the examples, which a build of them reaches from their `main`
            let own = match self.engine.scope {
                TestScope::Project => path.starts_with("src/") || path.starts_with("examples/"),
                TestScope::Core | TestScope::CoreDoc => {
                    path.starts_with("core/") && workspace::is_test_file(path)
                }
            };
            for (index, body) in c.mir.iter().enumerate() {
                bodies.insert(body.def, body);
                fingerprints.insert(body.def, (c.mir_fingerprint(index), *file_fp));
                if own && body.generics.is_empty() {
                    whole.push(body);
                    file_wholes[which].push(body);
                }
            }
        }
        // The generic side of the world: a changed generic body, impl, or declaration can
        // change what another file fails to instantiate. Non-generic function bodies cannot.
        let mut world = Fingerprint::new("check-instances-world");
        world.hash(&packages.global);
        for (path, c, _) in &checked {
            if let Some(hash) = self.file_id(path).and_then(|id| env.file_interface_hash(id)) {
                world.str(path).hash(&hash);
            }
            // what constants run, wherever they are
            world.hash(&c.run_fingerprint(&env));
            for (index, body) in c.mir.iter().enumerate() {
                if !body.generics.is_empty() {
                    world.hash(&c.mir_fingerprint(index));
                }
            }
        }
        let world = world.finish();

        let baseline_valid = self.st.check_instance_world == Some(world)
            && !self.st.check_instance_baseline.is_empty();
        if !baseline_valid {
            let collected = mono::collect(
                &[],
                &whole,
                &|id| bodies.get(&id).copied(),
                &|id| fingerprints.get(&id).copied(),
                &env,
                &lang,
                &mono::AppInfo::default(),
                &mut self.st.check_mono_cache,
                packages.global,
            );
            let mut found: BTreeMap<String, Vec<FileDiagnostic>> = BTreeMap::new();
            if let Err(errors) = collected {
                let (placed, _) = instantiation_diagnostics(errors);
                for (path, d) in placed {
                    found.entry(path).or_default().push(d);
                }
                self.st.check_instance_world = None;
                self.st.check_instance_baseline.clear();
                self.st.check_instance_files.clear();
            } else {
                // Everything was validated clean together; unchanged files need no further
                // work until the generic world changes.
                self.st.check_instance_world = Some(world);
                self.st.check_instance_baseline =
                    checked.iter().map(|(path, _, fp)| (path.clone(), *fp)).collect();
                self.st.check_instance_files.clear();
            }
            self.st.check_instances = Some((key, found.clone()));
            return found;
        }

        let mut file_keys: Vec<Option<Hash>> = vec![None; checked.len()];
        let mut dirty = Vec::new();
        for (which, (path, _, file_fp)) in checked.iter().enumerate() {
            if self.st.check_instance_baseline.get(path) == Some(file_fp) {
                // Back to what the whole-project check validated clean.
                self.st.check_instance_files.remove(path);
                continue;
            }
            let mut fp = Fingerprint::new("check-instances-file");
            fp.str(path);
            for body in &file_wholes[which] {
                if body.const_asserts {
                    let index =
                        checked[which].1.mir.iter().position(|b| b.def == body.def).unwrap_or(0);
                    fp.hash(&checked[which].1.mir_fingerprint(index));
                }
                for name in mono::instantiation_symbols(body, &env) {
                    fp.str(&name);
                }
            }
            let file_key = fp.finish();
            let cached =
                self.st.check_instance_files.get(path).is_some_and(|(old, _)| *old == file_key);
            if !cached {
                dirty.push(which);
            }
            file_keys[which] = Some(file_key);
        }
        if dirty.len() > 8 {
            // Many files changed while the declarations stayed: validate together once.
            self.st.check_instance_world = None;
            self.st.check_instance_baseline.clear();
            self.st.check_instance_files.clear();
            self.st.check_instances = None;
            return self.instantiation_errors();
        }

        // A changed file asks for the same generic instances as before unless its calls and
        // the types they name changed. Revalidate only those, and only when they did.
        for &which in &dirty {
            let (path, _, _) = &checked[which];
            let collected = mono::collect(
                &[],
                &file_wholes[which],
                &|id| bodies.get(&id).copied(),
                &|id| fingerprints.get(&id).copied(),
                &env,
                &lang,
                &mono::AppInfo::default(),
                &mut self.st.check_mono_cache,
                packages.global,
            );
            let mut own = Vec::new();
            if let Err(errors) = collected {
                let (placed, _) = instantiation_diagnostics(errors);
                own.extend(placed);
            }
            let file_key = file_keys[which].expect("a dirty file has its key");
            self.st.check_instance_files.insert(path.clone(), (file_key, own));
        }
        let mut found: BTreeMap<String, Vec<FileDiagnostic>> = BTreeMap::new();
        for (path, _, _) in &checked {
            if let Some((_, diagnostics)) = self.st.check_instance_files.get(path) {
                for (at, d) in diagnostics {
                    found.entry(at.clone()).or_default().push(d.clone());
                }
            }
        }
        self.st.check_instances = Some((key, found.clone()));
        found
    }

    /// Decide what a link needs: the object code that is cached already and the functions
    /// that still have to be compiled.
    fn plan_link(
        &mut self,
        native: &[NativeLib],
        target: Target,
        bin: Option<&Binary>,
        options: BuildOptions,
        identity: &str,
        patch: bool,
    ) -> Result<LinkPlan, BuildError> {
        // the caches and objects of a program other than the root package's are its own:
        // it reaches other functions of the same files
        let own_bin = bin.filter(|b| !b.package.is_empty()).map(|b| b.name.clone());
        let variant = format!(
            "{}/{}{}",
            options.variant_name(),
            options.backend_name(),
            if options.hot { "/hot" } else { "" }
        );
        if options.hot && options.backend != ebe_codegen::Backend::Cranelift {
            return Err(BuildError::Other(
                "a hot build is made with Cranelift; leave out `--backend llvm`".to_string(),
            ));
        }
        let packages = self.packages();
        let env = packages.env.clone();
        let mut lang = GlueLang::find(&env)?;
        lang.coverage = options.instrument == ebe_codegen::Instrument::Coverage;
        if lang.coverage && (lang.coverage_register.is_none() || lang.coverage_write.is_none()) {
            return Err(BuildError::Other("this core library cannot count coverage".to_string()));
        }
        lang.trace = options.instrument == ebe_codegen::Instrument::Trace;
        if lang.trace
            && (lang.trace_enter.is_none()
                || lang.trace_exit.is_none()
                || lang.trace_write.is_none())
        {
            return Err(BuildError::Other(
                "this core library cannot record call traces".to_string(),
            ));
        }
        // A file name cannot contain NUL, so removing a source can prune every variant.
        let cache_key = |name: &str| {
            if options == BuildOptions::default() {
                name.to_owned()
            } else {
                format!("{name}\0{variant}")
            }
        };
        // where the files are on disk, which the debug information names
        let ws = self.ws.clone();
        let paths = ebe_codegen::debug::enabled().then(|| ebe_codegen::debug::SourcePaths {
            root: self.engine.root.clone(),
            core: ws.core.clone(),
            deps: ws.deps.iter().map(|(name, dep)| (name.clone(), dep.root.clone())).collect(),
        });
        let mut codegen = Fingerprint::new("codegen");
        codegen.str(CODEGEN_VERSION).str(&variant).str(identity).hash(&serialized_hash(&lang));
        // what decides a unit's object besides its code: the directories its debug
        // information names are added for each unit, so that a file of the core library or
        // of a dependency has the same object in every project that has it in the same place
        let unit_codegen = UnitCodegen { hash: codegen.finish(), paths: paths.clone() };
        if let Some(paths) = &paths {
            codegen
                .str("debug")
                .str(&paths.root.to_string_lossy())
                .str(&paths.core.to_string_lossy());
            for (name, dir) in &paths.deps {
                codegen.str(name).str(&dir.to_string_lossy());
            }
        }
        let codegen = codegen.finish();
        let tests = match target {
            Target::Program | Target::Library | Target::StaticLibrary => Vec::new(),
            Target::Tests => self.find_tests(&env),
        };

        // per-file results (only active packages — unused optional `core/*` subpackages are skipped)
        let mut checked = Vec::new();
        for path in &packages.active_paths {
            if let Some((c, fp)) = self.checked(path) {
                checked.push((path.clone(), c, fp));
            }
        }
        // the files the program includes, which the code generator reads by their hash
        let mut included = crate::include::IncludedFiles {
            paths: checked
                .iter()
                .flat_map(|(_, c, _)| c.includes.iter())
                .filter_map(|file| Some((file.hash?, file.path.clone())))
                .collect(),
            made: HashMap::new(),
        };
        // what `[metadata]` says about the program, which `core::app` gives it; tests are
        // told what it says about the root package's program
        let program = bin.cloned().unwrap_or_else(|| self.root_binary());
        let metadata = crate::metadata::resolve(
            &self.ws.manifest,
            &self.engine.root,
            &program.name,
            crate::metadata::MetadataTarget::for_target(ebe_sema::target::current()),
        );
        let mut app = mono::AppInfo {
            name: metadata.name.clone(),
            id: metadata.id.clone(),
            version: metadata.version.clone(),
            organization: metadata.organization.clone().unwrap_or_default(),
            icon: None,
        };
        let mut icon = match &metadata.icon {
            Some(path) => Some(crate::app::icon::Icon::open(path, &self.app_cache())?),
            None => None,
        };

        // system libraries: `#[link(name = "...")]` first, then what the manifests ask for
        let mut inputs =
            ebe_codegen::LinkInputs { dir: Some(self.engine.root.clone()), ..Default::default() };
        let declared: BTreeSet<String> =
            env.scopes().flat_map(|s| s.fns.values()).filter_map(|f| f.link_lib.clone()).collect();
        inputs.libs.extend(declared);
        // A package can refer to symbols supplied by another package or by the program.
        // If any package cannot link on its own, use the normal archive link for all of them.
        let shared_libraries = if dev_shared_native(options, target) {
            let started = Instant::now();
            let libraries = native
                .iter()
                .map(|lib| match (&lib.archive, &lib.rust_archive) {
                    (Some(archive), None) if !lib.package.starts_with("core-") => {
                        if let Some(progress) = &self.progress {
                            progress.detail(&format!("dev library of `{}`", lib.package));
                        }
                        dev_shared_library(lib, archive, options.backend).map(Some)
                    }
                    _ => Ok(None),
                })
                .collect::<Result<Vec<_>, _>>()
                .ok();
            self.st.timings.details.dev_dylib += micros(started.elapsed());
            libraries
        } else {
            None
        };
        // frameworks that only the C packages' shared libraries use, as far as is known
        let mut dylib_frameworks: Vec<String> = Vec::new();
        for (index, lib) in native.iter().enumerate() {
            // A dev build links a C package's shared library, which carries the frameworks
            // the package needs: the program's link reads none of them, which is most of the
            // time a link of a program on such a package takes. The system libraries stay:
            // the package's Ebe code may call them itself (as `tls` calls OpenSSL).
            if let Some(library) =
                shared_libraries.as_ref().and_then(|libraries| libraries[index].as_ref())
            {
                let dir = library.parent().unwrap_or(Path::new(".")).to_string_lossy().into_owned();
                if !inputs.flags.contains(&dir) {
                    inputs.flags.extend([
                        "-Xlinker".to_string(),
                        "-rpath".to_string(),
                        "-Xlinker".to_string(),
                        dir,
                    ]);
                }
                inputs.archives.push(library.clone());
                for name in &lib.libs {
                    if !inputs.libs.contains(name) {
                        inputs.libs.push(name.clone());
                    }
                }
                inputs.flags.extend(lib.link_flags.iter().cloned());
                for name in &lib.frameworks {
                    if !dylib_frameworks.contains(name) {
                        dylib_frameworks.push(name.clone());
                    }
                }
                continue;
            }
            inputs.archives.extend(lib.archive.clone());
            inputs.archives.extend(lib.rust_archive.clone());
            for name in &lib.libs {
                if !inputs.libs.contains(name) {
                    inputs.libs.push(name.clone());
                }
            }
            for name in &lib.frameworks {
                if !inputs.frameworks.contains(name) {
                    inputs.frameworks.push(name.clone());
                }
            }
            inputs.flags.extend(lib.link_flags.iter().cloned());
        }
        // what `[example.<name>.native]` adds to the link of that example
        if target == Target::Program
            && let Some(example) = bin.and_then(|b| b.name.strip_prefix("examples/"))
            && let Some(native) =
                self.ws.manifest.example.get(example).and_then(|e| e.native.as_ref())
        {
            let cfg = native.for_target(ebe_sema::target::current());
            for name in &cfg.libs {
                if !inputs.libs.contains(name) {
                    inputs.libs.push(name.clone());
                }
            }
            for name in &cfg.frameworks {
                if !inputs.frameworks.contains(name) {
                    inputs.frameworks.push(name.clone());
                }
            }
            inputs.flags.extend(cfg.link_args.iter().cloned());
            for (flag, files) in [("--js-library", &cfg.js_libraries), ("--pre-js", &cfg.pre_js)] {
                for file in files {
                    inputs.flags.push(flag.to_string());
                    inputs.flags.push(self.engine.root.join(file).to_string_lossy().into_owned());
                }
            }
        }
        let name = match target {
            Target::Program => {
                bin.map_or_else(|| self.ws.manifest.package.name.clone(), |b| b.name.clone())
            }
            Target::Tests if self.engine.scope == TestScope::Core => "core-test".to_string(),
            Target::Tests if self.engine.scope == TestScope::CoreDoc => "core-doctest".to_string(),
            Target::Tests => format!("{}-test", self.ws.manifest.package.name),
            Target::Library | Target::StaticLibrary => self
                .ws
                .manifest
                .lib
                .as_ref()
                .and_then(|l| l.name.clone())
                .unwrap_or_else(|| self.ws.manifest.package.name.clone()),
        };
        if target == Target::Program
            && ebe_sema::target::current().is_android()
            && native.iter().any(|lib| lib.starts_app)
        {
            // An Android app is a Java activity that loads the program as a library: it is
            // linked as one, under the name it has in the app's package.
            inputs.kind = ebe_codegen::LinkKind::Shared { file: "libmain.so".to_string() };
        }
        if target == Target::Library {
            inputs.kind = ebe_codegen::LinkKind::Shared { file: output_name(target, &name) };
            // a DLL gives others only what it is told to
            if ebe_sema::target::current().is_windows() {
                for sig in env.scopes().flat_map(|scope| scope.fns.values()) {
                    if let Some(export) = &sig.export
                        && self.logical_of(sig.id.file).is_some_and(|path| path.starts_with("src/"))
                    {
                        inputs.flags.push(format!("-Wl,/EXPORT:{export}"));
                    }
                }
            }
        }
        if target == Target::StaticLibrary {
            let mut exports: Vec<String> = Vec::new();
            for sig in env.scopes().flat_map(|scope| scope.fns.values()) {
                if let Some(export) = &sig.export
                    && self.logical_of(sig.id.file).is_some_and(|path| path.starts_with("src/"))
                {
                    exports.push(export.clone());
                }
            }
            if let Some(lib) = &self.ws.manifest.lib {
                if !lib.exports.is_empty() {
                    exports.extend(lib.exports.iter().cloned());
                } else {
                    for nlib in native {
                        if nlib.package.starts_with("core-") {
                            continue;
                        }
                        for archive in nlib.archive.iter().chain(nlib.rust_archive.iter()) {
                            if let Ok(syms) = ebe_codegen::archive_global_symbols(archive) {
                                exports.extend(syms);
                            }
                        }
                    }
                }
            }
            exports.sort();
            exports.dedup();
            inputs.kind = ebe_codegen::LinkKind::Static { exports };
        }
        let link_key = cache_key(&format!("{}:{name}", target.key()));
        // a program whose own code calls the frameworks gets them (it showed in a link)
        dylib_frameworks.retain(|name| !inputs.frameworks.contains(name));
        let retry_frameworks = if self.st.framework_links.contains(&link_key) {
            inputs.frameworks.append(&mut dylib_frameworks);
            Vec::new()
        } else {
            dylib_frameworks
        };
        // a Windows program carries its icon and version as resources, and a program with
        // windows of its own starts without a console
        let described = self.ws.manifest.metadata.is_some()
            || self.ws.manifest.bin.get(&program.name).is_some_and(|b| b.metadata.is_some())
            || program
                .name
                .strip_prefix("examples/")
                .and_then(|e| self.ws.manifest.example.get(e))
                .is_some_and(|e| e.metadata.is_some());
        let mut resources = None;
        let mut notes = Vec::new();
        if ebe_sema::target::current().is_windows() && target == Target::Program {
            if metadata.windows_subsystem == crate::metadata::Subsystem::Gui {
                inputs.flags.extend([
                    "-Wl,/SUBSYSTEM:WINDOWS".to_string(),
                    "-Wl,/ENTRY:mainCRTStartup".to_string(),
                ]);
            }
            if described && ebe_codegen::cc().contains("gcc") {
                notes.push(format!(
                    "the icon and version of `{name}` are left out: they are written for the Microsoft linker, and CC names a GNU compiler"
                ));
            } else if described {
                let pngs = match &mut icon {
                    Some(icon) => icon.pngs(&crate::app::ico::SIZES)?,
                    None => Vec::new(),
                };
                let pngs: Vec<(u32, &[u8])> =
                    pngs.iter().map(|(s, p)| (*s, p.as_slice())).collect();
                resources =
                    Some(crate::app::winres::write(&metadata, &executable_name(&name), &pngs));
            }
        }

        // What is gathered so far decides everything below. When it is what the executable
        // was last linked from, there is nothing to plan: finding the instances a program
        // needs is the expensive part of a build in which nothing changed.
        let profile = crate::profile::resolve(&self.ws.manifest, options.profile_name())
            .map_err(BuildError::Other)?;
        if profile.base != options.profile {
            return Err(BuildError::Other(format!(
                "`[profile.{}]` changed what it inherits from while the command ran; run it again",
                options.profile_name()
            )));
        }
        let mut plan_fp = Fingerprint::new("plan");
        plan_fp.hash(&codegen).hash(&packages.global).str(target.key()).str(&name);
        plan_fp.str(&format!("{profile:?}"));
        // the functions left out of a trace change the objects and the trace map
        if options.instrument == ebe_codegen::Instrument::Trace {
            for pattern in self.engine.trace_exclude() {
                plan_fp.str("trace-exclude").str(&pattern);
            }
        }
        if let Some(context) = &self.engine.build_context {
            plan_fp.str(context);
        }
        if let Some(bin) = bin {
            plan_fp.str("package").str(&bin.package);
        }
        for (path, _, fp) in &checked {
            plan_fp.str(path).hash(fp);
        }
        hash_link_inputs(&mut plan_fp, &inputs);
        // a page for the browser has the program's name as its title, and its icon
        let web_page = if ebe_sema::target::current().is_wasm() && target == Target::Program {
            let icon = match &mut icon {
                Some(icon) => icon.png(192)?,
                None => None,
            };
            Some(WebPage { title: metadata.name.clone(), icon })
        } else {
            None
        };
        let app_fp = {
            let mut fp = Fingerprint::new("app");
            fp.hash(&serialized_hash(&metadata))
                .hash(&icon.as_ref().map(|i| i.hash()).unwrap_or_default());
            fp.hash(&resources.as_deref().map(ebe_cache::hash).unwrap_or_default());
            fp.finish()
        };
        plan_fp.hash(&app_fp);
        let plan_fp = plan_fp.finish();
        let directory = match target {
            Target::Tests if self.engine.scope == TestScope::Core => {
                core_test_build_dir(&self.engine.root, options)
            }
            Target::Tests if self.engine.scope == TestScope::CoreDoc => {
                core_doctest_build_dir(&self.engine.root, options)
            }
            _ => target.directory(&self.engine.root, options),
        };
        // the object files are this compiler build's own, beside its cache: another build
        // linking the same program would otherwise delete them as stale
        let dot_ebe = self.engine.root.join(".ebe");
        let mut objects = self
            .engine
            .own
            .join("obj")
            .join(directory.strip_prefix(&dot_ebe).unwrap_or(&directory));
        if let Some(own) = &own_bin {
            objects = objects.join(format!("bin-{own}"));
        }
        // a link deletes what it did not ask for, so the libraries do not share the program's
        match target {
            Target::Library => objects = objects.join("lib"),
            Target::StaticLibrary => objects = objects.join("static-lib"),
            Target::Program | Target::Tests => {}
        }
        let output = directory.join(output_name(target, &name));
        let last_link =
            self.last_link(&link_key).filter(|record| output_stamp(&output) == Some(record.output));
        let base = match patch {
            true => match self.st.hot_bases.get(&link_key) {
                Some(base) if output_stamp(&base.program).is_some() => Some(base.clone()),
                _ => {
                    return Err(BuildError::Restart(
                        "there is no hot build of the program to patch".to_string(),
                    ));
                }
            },
            false => None,
        };
        let user_main = match target {
            Target::Program => Some(self.find_main(&env, bin.map_or("", |b| &b.package))?),
            Target::Tests | Target::Library | Target::StaticLibrary => None,
        };
        let example_main = if name.starts_with("examples/") {
            user_main.and_then(|id| self.logical_of(id.file))
        } else {
            None
        };
        // a hot build plans to learn what its patches will be measured against
        let up_to_date = !patch
            && last_link.is_some_and(|record| record.plan == plan_fp)
            && (!options.hot || self.st.hot_bases.contains_key(&link_key));
        if up_to_date {
            return Ok(LinkPlan {
                env,
                lang,
                units: Vec::new(),
                compiled: Vec::new(),
                inputs,
                name,
                example_main,
                target,
                options,
                link_key,
                codegen,
                link_fp: [0; 32],
                build_context: self.engine.build_context.clone(),
                plan_fp,
                up_to_date,
                last_link,
                output_stamp: None,
                linked: false,
                codegen_time: Duration::ZERO,
                link_time: Duration::ZERO,
                link_inputs_time: Duration::ZERO,
                linker_time: Duration::ZERO,
                tests: tests.into_iter().map(|t| t.0).collect(),
                directory,
                objects,
                object_files: None,
                retry_frameworks: Vec::new(),
                needs_frameworks: false,
                paths,
                included,
                resources,
                app_fp,
                notes,
                web_page,
                hot_base: None,
                patch: None,
                lto_preserved: Vec::new(),
            });
        }

        self.st.counters.plans += 1;
        let main_body = match target {
            Target::Program => {
                user_main.map(|id| glue::build_main_with(id, &env, &lang, options.hot))
            }
            Target::Library | Target::StaticLibrary => None,
            Target::Tests => Some({
                let named: Vec<(DefId, String)> =
                    tests.iter().map(|t| (t.1, t.0.name.clone())).collect();
                glue::build_test_main(&named, &env, &lang)
            }),
        };
        // What the program consists of. The project's own code is compiled whole, used or
        // not: its object files then depend on nothing but the files they are made from,
        // and an edit elsewhere never sends them back to the code generator. Of the core
        // library and of dependencies only what the program reaches is compiled, which for
        // most programs is a small part. (C reaches an Ebe function through a pointer the
        // program hands it, so what C calls is reached by the program too.)
        // A program leaves out the code that is there for its tests: the test files and the
        // `#[test]` functions, which nothing else may use.
        // The packages of the other programs: nothing can import one, so this program
        // reaches none of their functions.
        let others: BTreeSet<String> = match bin {
            Some(bin) => {
                let (declared, _) = self.ws.manifest.declared_binaries();
                declared
                    .into_iter()
                    .map(|b| b.package)
                    .chain([String::new()])
                    .filter(|p| *p != bin.package)
                    .collect()
            }
            None => BTreeSet::new(),
        };
        // the fingerprints of the MIR, each file's worked out once, on every core
        let unhashed: Vec<usize> = (0..checked.len())
            .filter(|&i| !checked[i].1.mir.is_empty() && !checked[i].1.has_mir_fingerprints())
            .collect();
        if !unhashed.is_empty() {
            par::map(&unhashed, |&i| checked[i].1.mir_fingerprint(0));
        }
        let mut bodies: HashMap<DefId, &Body> = HashMap::new();
        let mut fingerprints: HashMap<DefId, (Hash, Hash)> = HashMap::new();
        let mut whole: Vec<&Body> = Vec::new();
        for (path, c, file_fp) in &checked {
            // the tests of the core library are compiled whole, and of the rest of it what
            // they reach
            let own = match self.engine.scope {
                TestScope::Project => path.starts_with("src/"),
                TestScope::Core | TestScope::CoreDoc => {
                    path.starts_with("core/") && workspace::is_test_file(path)
                }
            };
            let own = own
                && (others.is_empty()
                    || c.mir
                        .first()
                        .and_then(|b| env.scope_of(b.def.file))
                        .is_none_or(|scope| !others.contains(&scope.path)));
            for (index, body) in c.mir.iter().enumerate() {
                bodies.insert(body.def, body);
                fingerprints.insert(body.def, (c.mir_fingerprint(index), *file_fp));
                let wanted = target == Target::Tests || !env.is_test_code(body.def);
                if own && wanted && body.generics.is_empty() {
                    whole.push(body);
                }
            }
        }
        // a library has no `main`: its project's own code, compiled whole, is all it starts from
        let mut roots =
            main_body.as_ref().map_or_else(Vec::new, |body| mono::references(body, &env));
        // what instrumented functions call, which only the code generator puts in them
        if let (true, Some(register)) = (lang.coverage, lang.coverage_register) {
            roots.push(Instance::Fn(register, Vec::new()));
        }
        if let (true, Some(enter), Some(exit)) = (lang.trace, lang.trace_enter, lang.trace_exit) {
            roots.push(Instance::Fn(enter, Vec::new()));
            roots.push(Instance::Fn(exit, Vec::new()));
        }
        if let (true, Some(panic)) = (profile.checks_overflow(), lang.panic_overflow) {
            roots.push(Instance::Fn(panic, Vec::new()));
        }
        // the icon a window can show: 256 pixels, smaller than what systems show of a program
        if let Some(icon) = &mut icon {
            let png: std::sync::Arc<[u8]> = icon.png(256)?.unwrap_or_default().into();
            let hash = ebe_cache::hash(&png);
            app.icon = Some((hash, png.len() as u64));
            included.made.insert(hash, png);
        }
        let collected = mono::collect(
            &roots,
            &whole,
            &|id| bodies.get(&id).copied(),
            &|id| fingerprints.get(&id).copied(),
            &env,
            &lang,
            &app,
            &mut self.st.mono_cache,
            packages.global,
        )?;
        let (items, statics, live) = (collected.fns, collected.statics, collected.live);
        let main_item = main_body.map(|main_body| Item {
            instance: Instance::Main,
            symbol: "main".to_string(),
            made: Arc::new(mono::Made::new(main_body, &env)),
        });
        // what a hot build's patches are measured against: every generated function and static
        let item_fps: HashMap<String, Hash> = if options.hot {
            items
                .iter()
                .map(|(symbol, item)| {
                    (
                        symbol.clone(),
                        *item.made.code_hash.get_or_init(|| code_hash(&item.made.body)),
                    )
                })
                .chain(main_item.iter().map(|item| {
                    (
                        item.symbol.clone(),
                        *item.made.code_hash.get_or_init(|| code_hash(&item.made.body)),
                    )
                }))
                .chain(statics.iter().map(|(symbol, data)| {
                    (symbol.clone(), *data.fingerprint.get_or_init(|| serialized_hash(&data.data)))
                }))
                .collect()
        } else {
            HashMap::new()
        };

        let mut units: Vec<Unit> = Vec::new();

        // One object per file, containing its live nongeneric functions.
        for (path, c, _) in &checked {
            let fns: Vec<_> = (0..c.mir.len())
                .filter(|i| c.mir[*i].generics.is_empty() && live.contains(&c.mir[*i].def))
                .map(|i| (c.file_symbol(i, &env).to_string(), Code::InFile(c.clone(), i)))
                .collect();
            if fns.is_empty() {
                continue;
            }
            let key = match &own_bin {
                Some(own) => cache_key(&format!("{path}\0bin={own}")),
                None => cache_key(path),
            };
            let mut unit = Unit::new(Stage::Objects, key, fns, Vec::new());
            // in a hot build the functions of the project and of its dependencies (not those
            // of the core library) can be patched while the program runs
            unit.patchable = options.hot && !path.starts_with("core/");
            units.push(unit);
        }

        // the functions a patch can replace, with their signatures and code
        let mut hot_fns: HashMap<String, (Hash, Hash, String)> = HashMap::new();
        if options.hot {
            for unit in units.iter().filter(|u| u.patchable) {
                for (symbol, code) in &unit.fns {
                    let body = code.body();
                    if ebe_sema::hir::closure_owner(body.def).is_none() {
                        let name = source_name(symbol, &env, body);
                        hot_fns.insert(
                            symbol.clone(),
                            (signature_key(&env, body), code.code_hash(), name),
                        );
                    }
                }
            }
        }
        let project_adts: HashMap<DefId, (String, Hash)> = if options.hot {
            env.scopes()
                .flat_map(|scope| scope.adts.values())
                .filter(|adt| {
                    self.logical_of(adt.id.file).is_some_and(|path| !path.starts_with("core/"))
                })
                .map(|adt| (adt.id, (adt.name.clone(), layout_key(adt))))
                .collect()
        } else {
            HashMap::new()
        };
        let main_symbol =
            user_main.map(|id| Instance::Fn(id, Vec::new()).symbol(&env)).unwrap_or_default();

        // A patch holds the objects of the files that changed since the hot build, and the
        // generated functions and statics that build did not have; the rest is the program's.
        let mut patch_plan = None;
        let mut hot_items: Option<BTreeMap<String, Item>> = None;
        let mut hot_statics: Option<BTreeMap<String, Arc<mono::MadeStatic>>> = None;
        if let Some(base) = &base {
            if base.inputs != {
                let mut fp = Fingerprint::new("inputs");
                hash_link_inputs(&mut fp, &inputs);
                fp.finish()
            } {
                return Err(BuildError::Restart(
                    "the native libraries or the link settings changed".to_string(),
                ));
            }
            for (symbol, (signature, _)) in &base.fns {
                match hot_fns.get(symbol) {
                    None => {
                        let name = pretty_symbol(symbol);
                        return Err(BuildError::Restart(format!(
                            "`{name}` moved or was removed, or something before it in its file"
                        )));
                    }
                    Some((new, _, name)) if new != signature => {
                        return Err(BuildError::Restart(format!(
                            "the signature of `{name}` changed"
                        )));
                    }
                    Some(_) => {}
                }
            }
            for (id, (name, layout)) in &base.adts {
                if project_adts
                    .get(id)
                    .is_none_or(|(new_name, new_layout)| new_name != name || new_layout != layout)
                {
                    return Err(BuildError::Restart(format!(
                        "the fields or variants of `{name}` changed"
                    )));
                }
            }
            for (symbol, fp) in &item_fps {
                if base.items.get(symbol).is_some_and(|old| old != fp) {
                    let what = if symbol.starts_with(ebe_mir::mir::STATIC_BLOCK_PREFIX) {
                        "a static"
                    } else {
                        "generic or generated code"
                    };
                    return Err(BuildError::Restart(format!(
                        "{what} changed (`{}`)",
                        pretty_symbol(symbol)
                    )));
                }
            }
            let mut changed: Vec<(String, String)> = hot_fns
                .iter()
                .filter(|(symbol, (_, code, _))| {
                    base.latest.get(*symbol).is_none_or(|old| old != code)
                })
                .map(|(symbol, (_, _, name))| (symbol.clone(), name.clone()))
                .collect();
            changed.sort();
            let main_changed = changed.iter().any(|(symbol, _)| *symbol == base.main);
            if main_changed {
                // it was called before the patch, and would go on in its old code
                return Err(BuildError::Restart(
                    "`main` changed, and it is running already".to_string(),
                ));
            }
            // the files whose objects changed, and what they hold that a patch can replace
            units.retain(|unit| {
                base.units.get(&unit.key).is_none_or(|old| *old != unit.fingerprint(&unit_codegen))
            });
            let symbols: Vec<String> = units
                .iter()
                .filter(|u| u.patchable)
                .flat_map(|u| u.fns.iter().map(|(symbol, _)| symbol.clone()))
                .filter(|symbol| hot_fns.contains_key(symbol))
                .collect();
            let kept_items: BTreeMap<String, Item> = items
                .iter()
                .filter(|(symbol, _)| !base.items.contains_key(*symbol))
                .map(|(symbol, item)| (symbol.clone(), item.clone()))
                .collect();
            let kept_statics: BTreeMap<String, Arc<mono::MadeStatic>> = statics
                .iter()
                .filter(|(symbol, _)| !base.items.contains_key(*symbol))
                .map(|(symbol, data)| (symbol.clone(), data.clone()))
                .collect();
            let fingerprint = {
                let mut fp = Fingerprint::new("patch");
                for unit in &units {
                    fp.str(&unit.key).hash(&unit.fingerprint(&unit_codegen));
                }
                for symbol in kept_items.keys().chain(kept_statics.keys()) {
                    fp.str(symbol).hash(item_fps.get(symbol).unwrap_or(&[0; 32]));
                }
                fp.finish()
            };
            if (units.is_empty() && kept_items.is_empty() && kept_statics.is_empty())
                || fingerprint == base.latest_patch
            {
                return Err(BuildError::Unchanged);
            }
            hot_items = Some(kept_items);
            hot_statics = Some(kept_statics);
            let number = base.patches + 1;
            let library = objects.join("patch").join(format!(
                "patch-{number}.{}",
                if ebe_sema::target::current().is_apple() { "bundle" } else { "so" }
            ));
            inputs.kind = ebe_codegen::LinkKind::Patch { loader: base.program.clone() };
            patch_plan = Some(PatchPlan {
                library,
                symbols,
                changed: changed.into_iter().map(|(_, name)| name).collect(),
                main_changed,
                code: hot_fns
                    .iter()
                    .map(|(symbol, (_, code, _))| (symbol.clone(), *code))
                    .collect(),
                fingerprint,
            });
        }

        let items: &BTreeMap<String, Item> = hot_items.as_ref().unwrap_or(&items);
        let statics: &BTreeMap<String, Arc<mono::MadeStatic>> =
            hot_statics.as_ref().unwrap_or(&statics);

        // Isolate `main` / test-runner `main` in its own tiny unit so adding or renaming a
        // test or changing `main` never dirties a 256-item generic shard.
        if let Some(main_item) = main_item {
            let key = match &own_bin {
                Some(own) => cache_key(&format!("{}:{own}:main", target.key())),
                None => cache_key(&format!("{}:main", target.key())),
            };
            units.push(Unit::new(
                Stage::Instances,
                key,
                vec![(main_item.symbol, Code::Made(main_item.made))],
                Vec::new(),
            ));
        }

        // Each generated symbol belongs to exactly one shard, so the address of a type's
        // description serves as its identity. User generics are grouped by owning `DefId` so
        // editing one generic function dirties one shard instead of scattering across all 32;
        // high-fanout `core` generics stay spread by full symbol for cold-build parallelism.
        let count = shard_count(items.len() + statics.len());
        let mut shards: BTreeMap<u64, Shard> = BTreeMap::new();
        // the type arguments of each instance, for a trace to tell `largest<i32>` from
        // `largest<f64>`
        let mut trace_targs: HashMap<String, String> = HashMap::new();
        if options.instrument == ebe_codegen::Instrument::Trace {
            for item in items.values() {
                if let Instance::Fn(_, targs) | Instance::Closure { targs, .. } = &item.instance
                    && !targs.is_empty()
                {
                    let shown: Vec<String> = targs.iter().map(|ty| env.display(ty, &[])).collect();
                    trace_targs.insert(item.symbol.clone(), format!("<{}>", shown.join(", ")));
                }
            }
        }
        for item in items.values() {
            let key = match &item.instance {
                Instance::Fn(def, _) | Instance::Closure { def, .. }
                    if env.scope_of(def.file).is_some_and(|s| s.owner != ebe_sema::scope::CORE) =>
                {
                    ((def.file.0 as u64) << 32) ^ (def.index as u64) ^ 0x9e37_79b9_7f4a_7c15
                }
                _ => fnv(&item.symbol),
            };
            shards
                .entry(jump_consistent_hash(key, count))
                .or_default()
                .0
                .push((item.symbol.clone(), item.made.clone()));
        }
        for data in statics.values() {
            shards
                .entry(jump_consistent_hash(fnv(&data.data.symbol), count))
                .or_default()
                .1
                .push(data.clone());
        }
        for (shard, (members, data)) in shards {
            let key = match &own_bin {
                _ if patch_plan.is_some() => {
                    cache_key(&format!("{}:hot-patch-{shard}", target.key()))
                }
                Some(own) => cache_key(&format!("{}:{own}:shard-{shard}", target.key())),
                None => cache_key(&format!("{}:shard-{shard}", target.key())),
            };
            let fns =
                members.into_iter().map(|(symbol, made)| (symbol, Code::Made(made))).collect();
            units.push(Unit::new(Stage::Instances, key, fns, data));
        }

        let lto_active = options.backend == ebe_codegen::Backend::Llvm
            && options.lto == ebe_codegen::Lto::Full
            && !options.hot;
        // LLVM optimises one unit at a time unless whole-program LTO is enabled, and Cranelift's
        // calls are inlined on MIR a unit at a time: give each unit the small functions that
        // its optimised code calls from others.
        if !options.hot && !lto_active && std::env::var_os("EBE_NO_CROSS_INLINE").is_none() {
            // only for the functions that are optimised: a change of how one package is
            // built must leave the objects of the others as they are
            let optimized = |code: &Code| {
                let file = code.body().def.file;
                let owner = env.scope_of(file).map_or("", |scope| scope.owner.as_str());
                opt_level(&profile.config_for(owner), code, &env) != ebe_codegen::OptLevel::None
            };
            let imports = inline_imports(&units, &env, &optimized);
            for (unit, imports) in units.iter_mut().zip(imports) {
                unit.imports = imports;
            }
        }
        // each function is built as the profile says for the package that defines it: a
        // generic instance as its generic's package
        let mut by_owner: HashMap<&str, FnConfig> = HashMap::new();
        let mut coverage_map = crate::coverage::CoverageMap::default();
        let mut trace_map = crate::trace::TraceMap::default();
        let trace_exclude = if options.instrument == ebe_codegen::Instrument::Trace {
            self.engine.trace_exclude()
        } else {
            Vec::new()
        };
        // a traced function is shown by the name `ebe inspect` gives it inside its package:
        // `Circle::Shape::area`, where the bare `area` is the name of every impl's method
        let trace_names = (options.instrument == ebe_codegen::Instrument::Trace)
            .then(|| crate::inspect::build_symbol_ids(&env));
        let mut owners_by_file: HashMap<ebe_sema::FileId, &str> = HashMap::new();
        for unit in &mut units {
            unit.configs = unit
                .fns
                .iter()
                .chain(&unit.imports)
                .map(|(_, code)| {
                    let def = code.body().def;
                    let owner = *owners_by_file.entry(def.file).or_insert_with(|| {
                        env.scope_of(def.file).map_or("", |scope| scope.owner.as_str())
                    });
                    let mut config =
                        *by_owner.entry(owner).or_insert_with(|| profile.config_for(owner));
                    let written_in = ebe_sema::hir::closure_owner(def).unwrap_or(def);
                    config.opt = opt_level(&config, code, &env);
                    // Include the test entry itself in call traces. Coverage measures the code
                    // exercised by the tests. With nothing recorded this makes no difference.
                    if options.instrument != ebe_codegen::Instrument::None
                        && owner.is_empty()
                        && !code.body().lines.starts.is_empty()
                        && (options.instrument == ebe_codegen::Instrument::Trace
                            || !env.is_test_code(written_in))
                    {
                        config.instrument = options.instrument;
                        if !trace_exclude.is_empty() {
                            let body = code.body();
                            let package =
                                env.scope_of(body.def.file).map_or("", |s| s.path.as_str());
                            if crate::trace::excluded(&trace_exclude, package, &body.name) {
                                config.instrument = ebe_codegen::Instrument::None;
                                trace_map.excluded.push(if package.is_empty() {
                                    body.name.clone()
                                } else {
                                    format!("{package}::{}", body.name)
                                });
                            }
                        }
                    }
                    config
                })
                .collect();
            // the counters / trace entries of each instrumented function, beside its code
            for ((symbol, code), config) in unit.fns.iter().zip(&unit.configs) {
                if config.instrument == ebe_codegen::Instrument::Coverage {
                    coverage_map
                        .functions
                        .extend(crate::coverage::MappedFn::new(symbol, code.body()));
                    let words = ebe_mir::passes::counter_words(code.body());
                    let data = Static {
                        symbol: ebe_mir::passes::counter_symbol(symbol),
                        ty: Ty::Array(Box::new(Ty::U64), words),
                        value: ebe_mir::ConstValue::Zeroed,
                    };
                    unit.statics.push(Arc::new(mono::MadeStatic::new(data, Vec::new())));
                } else if config.instrument == ebe_codegen::Instrument::Trace {
                    let body = code.body();
                    let pkg =
                        env.scope_of(body.def.file).map_or_else(String::new, |s| s.path.clone());
                    let prefix = format!("{}::", crate::inspect::pkg_prefix(&pkg));
                    let mut name = trace_names
                        .as_ref()
                        .and_then(|names| names.get(&body.def))
                        .and_then(|(id, _)| id.strip_prefix(&prefix))
                        .map_or_else(|| body.name.clone(), str::to_string);
                    if let Some(targs) = trace_targs.get(symbol) {
                        name.push_str(targs);
                    }
                    trace_map.functions.push(crate::trace::TracedFn {
                        id: ebe_mir::passes::trace_fn_id(symbol),
                        symbol: symbol.clone(),
                        name,
                        package: pkg,
                        file: body.lines.file.clone(),
                        line: body.lines.line_of(body.span.0),
                    });
                }
            }
        }
        // where the blocks the counters count are, for `ebe test --coverage` to report on
        if lang.coverage {
            coverage_map.functions.sort_by(|a, b| a.symbol.cmp(&b.symbol));
            let json =
                serde_json::to_vec(&coverage_map).map_err(|e| BuildError::Other(e.to_string()))?;
            std::fs::create_dir_all(&directory)
                .and_then(|()| std::fs::write(directory.join(crate::coverage::MAP_FILE), json))
                .map_err(|e| {
                    BuildError::Other(format!(
                        "cannot write {}: {e}",
                        directory.join(crate::coverage::MAP_FILE).display()
                    ))
                })?;
        }
        if lang.trace {
            trace_map.functions.sort_by(|a, b| a.symbol.cmp(&b.symbol));
            trace_map.excluded.sort();
            trace_map.excluded.dedup();
            let json =
                serde_json::to_vec(&trace_map).map_err(|e| BuildError::Other(e.to_string()))?;
            std::fs::create_dir_all(&directory)
                .and_then(|()| std::fs::write(directory.join(crate::trace::MAP_FILE), json))
                .map_err(|e| {
                    BuildError::Other(format!(
                        "cannot write {}: {e}",
                        directory.join(crate::trace::MAP_FILE).display()
                    ))
                })?;
        }
        let fingerprints = par::map(&units, |unit| unit.fingerprint(&unit_codegen));
        let mut obj_readers: Option<(
            Option<ebe_cache::StageReader>,
            Option<ebe_cache::StageReader>,
        )> = None;
        for (unit, base) in units.iter_mut().zip(fingerprints) {
            unit.base = base;
            let object = self.cached_object(unit.stage, &unit.key, base, &env, &mut obj_readers);
            unit.set_object(object);
        }
        // Load persisted object/archive file stamps on the first plan after a daemon restart
        // so untouched content-addressed archives on disk are reused without decoding every
        // object from redb or rewriting them.
        let patching = patch_plan.is_some();
        if !patching
            && self.st.loaded_object_dirs.insert(objects.clone())
            && let Some((_, bytes)) =
                self.engine.cache.get(Stage::Links, &object_files_key(&link_key))
            && let Ok(files) = postcard::from_bytes::<Vec<(PathBuf, FileStamp)>>(&bytes)
        {
            for (path, stamp) in files {
                self.st.object_files.entry(path).or_insert(stamp);
            }
        }
        let mut lto_preserved = Vec::new();
        if lto_active {
            lto_preserved.push("main".to_string());
            for unit in &units {
                for (symbol, code) in &unit.fns {
                    if env.fn_sig(code.body().def).is_some_and(|sig| sig.export.is_some()) {
                        lto_preserved.push(symbol.clone());
                    }
                }
            }
            lto_preserved.sort();
            lto_preserved.dedup();
        }
        // An object file (or archive of them) this daemon wrote or checked, and that nothing
        // touched since, is what the link takes: it is neither read back nor its code taken
        // from the cache. A patch or an LTO link needs every unit's bytes in memory.
        let known = &self.st.object_files;
        let on_disk: Vec<Option<(PathBuf, FileStamp)>> = if patching || lto_active {
            vec![None; units.len()]
        } else if archive_objects() {
            let groups = archive_groups(&units);
            let found = par::map(&groups, |(group, members)| {
                let path = archive_path(&objects, group, members.iter().map(|i| &units[*i]))?;
                let stamp = ebe_cache::file_stamp(&path).ok()?;
                (known.get(&path) == Some(&stamp)).then_some((path, stamp))
            });
            let mut on_disk = vec![None; units.len()];
            for ((_, members), found) in groups.iter().zip(found) {
                for index in members {
                    on_disk[*index] = found.clone();
                }
            }
            on_disk
        } else {
            par::map(&units, |unit| {
                let path = objects.join(unit.file_name()?);
                let stamp = ebe_cache::file_stamp(&path).ok()?;
                (known.get(&path) == Some(&stamp)).then_some((path, stamp))
            })
        };
        for (unit, file) in units.iter_mut().zip(on_disk) {
            unit.file = file;
            if unit.file.is_none()
                && unit.object.as_ref().is_some_and(|object| object.value.is_none())
            {
                let object =
                    self.stored_object(unit.stage, &unit.key, unit.base, &env, &mut obj_readers);
                unit.set_object(object);
            }
            if unit.object.is_some() {
                unit.fns.clear();
                unit.configs.clear();
                unit.statics.clear();
            }
        }
        drop(obj_readers);
        let hot_base = (options.hot && patch_plan.is_none()).then(|| {
            let mut fp = Fingerprint::new("inputs");
            hash_link_inputs(&mut fp, &inputs);
            HotBase {
                program: output.clone(),
                inputs: fp.finish(),
                latest: hot_fns
                    .iter()
                    .map(|(symbol, (_, code, _))| (symbol.clone(), *code))
                    .collect(),
                latest_patch: [0; 32],
                fns: hot_fns
                    .into_iter()
                    .map(|(symbol, (signature, code, _))| (symbol, (signature, code)))
                    .collect(),
                items: item_fps,
                adts: project_adts,
                units: units
                    .iter()
                    .filter(|u| u.stage == Stage::Objects)
                    .map(|u| (u.key.clone(), u.base))
                    .collect(),
                main: main_symbol,
                patches: 0,
            }
        });
        Ok(LinkPlan {
            env,
            lang,
            units,
            compiled: Vec::new(),
            inputs,
            name,
            example_main,
            target,
            options,
            link_key,
            codegen,
            link_fp: [0; 32],
            build_context: self.engine.build_context.clone(),
            plan_fp,
            up_to_date,
            last_link,
            output_stamp: None,
            linked: false,
            codegen_time: Duration::ZERO,
            link_time: Duration::ZERO,
            link_inputs_time: Duration::ZERO,
            linker_time: Duration::ZERO,
            tests: tests.into_iter().map(|t| t.0).collect(),
            directory,
            objects,
            object_files: None,
            retry_frameworks,
            needs_frameworks: false,
            paths,
            included,
            resources,
            app_fp,
            notes,
            web_page,
            hot_base,
            patch: patch_plan,
            lto_preserved,
        })
    }

    /// Object code from an earlier build, if its fingerprint still matches.
    fn cached_object(
        &mut self,
        stage: Stage,
        key: &str,
        base: Hash,
        env: &Env,
        readers: &mut Option<(Option<ebe_cache::StageReader>, Option<ebe_cache::StageReader>)>,
    ) -> Option<Arc<Object>> {
        self.timed(
            |t| &mut t.cache_read,
            |s| {
                if let Some(object) = s.remembered_where(stage, key, base, |object: &Object| {
                    object.dependencies.matches(env)
                }) {
                    return Some(object);
                }
                s.stored_object(stage, key, base, env, readers)
            },
        )
    }

    /// Object code from the persistent cache, if its fingerprint still matches.
    fn stored_object(
        &mut self,
        stage: Stage,
        key: &str,
        base: Hash,
        env: &Env,
        readers: &mut Option<(Option<ebe_cache::StageReader>, Option<ebe_cache::StageReader>)>,
    ) -> Option<Arc<Object>> {
        let (obj_reader, inst_reader) = readers.get_or_insert_with(|| {
            let session = self.engine.cache.read_session();
            let objs = session.as_ref().and_then(|s| s.stage(Stage::Objects));
            let insts = session.as_ref().and_then(|s| s.stage(Stage::Instances));
            (objs, insts)
        });
        let reader = match stage {
            Stage::Objects => obj_reader.as_ref(),
            Stage::Instances => inst_reader.as_ref(),
            _ => None,
        };
        let decode = |bytes: &[u8]| {
            let (dependencies, object) = postcard::take_from_bytes::<Dependencies>(bytes).ok()?;
            if !dependencies.matches(env) || object.is_empty() {
                return None;
            }
            Some(Object::new(dependencies, object.to_vec()))
        };
        let object = match reader {
            Some(reader) => reader.get_if(key, base, decode)?,
            None => self.engine.cache.get_if(stage, key, base, decode)?,
        };
        let object = Arc::new(object);
        self.st.counters.disk_hits += 1;
        self.remember(stage, key, base, object.clone());
        Some(object)
    }

    /// Remember what a link compiled and that it happened.
    fn record_link(&mut self, mut plan: LinkPlan) {
        if plan.up_to_date {
            return;
        }
        if let Some(base) = plan.hot_base.take() {
            self.st.hot_bases.insert(plan.link_key.clone(), base);
        }
        for index in &plan.compiled {
            let unit = &plan.units[*index];
            let Some(object) = &unit.object else { continue };
            self.count(unit.stage);
            let payload = self.timed(
                |t| &mut t.cache_write,
                |_| {
                    let mut payload = postcard::to_stdvec(&*object.dependencies)
                        .expect("object dependencies serialize");
                    payload.extend_from_slice(object.code());
                    payload
                },
            );
            self.st.pending.push(ebe_cache::Entry {
                stage: unit.stage,
                key: unit.key.clone(),
                fingerprint: unit.base,
                payload,
            });
            self.remember(unit.stage, &unit.key, unit.base, object.clone());
        }
        if plan.linked {
            self.st.counters.links += 1;
        }
        if plan.needs_frameworks {
            self.st.framework_links.insert(plan.link_key.clone());
        }
        if let Some(files) = plan.object_files.take() {
            if self.persist
                && let Ok(payload) = postcard::to_stdvec(&files)
            {
                self.st.pending.push(ebe_cache::Entry {
                    stage: Stage::Links,
                    key: object_files_key(&plan.link_key),
                    fingerprint: plan.link_fp,
                    payload,
                });
            }
            self.st.object_files.retain(|path, _| !path.starts_with(&plan.objects));
            self.st.object_files.extend(files);
            self.st.loaded_object_dirs.insert(plan.objects.clone());
        }
        // a patch is no link of the program: the next patch is measured against the same build
        if let Some(patch) = plan.patch.take() {
            if let Some(base) = self.st.hot_bases.get_mut(&plan.link_key) {
                base.patches += 1;
                base.latest = patch.code;
                base.latest_patch = patch.fingerprint;
            }
            return;
        }
        // Written after every build that had to plan, linked or not: the plan is what the
        // next build compares itself with.
        let Some(output) = plan.output_stamp else { return };
        self.st.links.insert(
            plan.link_key.clone(),
            LinkRecord { link: plan.link_fp, plan: plan.plan_fp, output },
        );
        self.st.pending.push(ebe_cache::Entry {
            stage: Stage::Links,
            key: plan.link_key,
            fingerprint: plan.link_fp,
            payload: postcard::to_stdvec(&(plan.plan_fp, output))
                .expect("serializing link metadata"),
        });
    }
}

/// Everything besides object code that decides what a link produces.
fn hash_link_inputs(fp: &mut Fingerprint, inputs: &ebe_codegen::LinkInputs) {
    fp.str("archives");
    for archive in &inputs.archives {
        // The archive path carries the fingerprint of its inputs.
        fp.str(&archive.to_string_lossy());
    }
    fp.str("libs");
    for lib in &inputs.libs {
        fp.str(lib);
    }
    fp.str("frameworks");
    for framework in &inputs.frameworks {
        fp.str(framework);
    }
    fp.str("flags");
    for flag in &inputs.flags {
        fp.str(flag);
    }
    fp.str(&format!("{:?}", inputs.kind));
}

/// What decides the object of every unit of a build besides its own code: the code
/// generator, the target and the options, and where the files are that debug information
/// names.
struct UnitCodegen {
    hash: Hash,
    paths: Option<ebe_codegen::debug::SourcePaths>,
}

/// The functions that go into one object file.
struct Unit {
    stage: Stage,
    key: String,
    base: Hash,
    /// The object code: cached from an earlier build, or filled in by `LinkPlan::run`.
    object: Option<Arc<Object>>,
    /// Cached `object.fingerprint(&self.base)` once `object` is populated.
    object_fp: Option<Hash>,
    /// Its object file, as this daemon wrote or checked it and found it still: the link
    /// takes it as it is, without the code in memory.
    file: Option<(PathBuf, FileStamp)>,
    /// Symbol and code of every function to compile; empty when the object is cached.
    fns: Vec<(String, Code)>,
    /// How each of `fns` is built, then each of `imports`; filled in before the unit is
    /// fingerprinted.
    configs: Vec<FnConfig>,
    /// The read-only data to write; empty when the object is cached.
    statics: Vec<Arc<mono::MadeStatic>>,
    /// Its functions are called through slots that a patch can change (a hot build's own
    /// code), all but closures, which their callers make.
    patchable: bool,
    /// Small functions of other units that its code calls, compiled into it as well to be
    /// inlined and then dropped (in a build that optimises; see [inline_imports]).
    imports: Vec<(String, Code)>,
}

/// How much `code`, built as its package's `config` says, is optimised: `#[optimize]` of the
/// function, or of the one a closure is written in, goes over the package's setting.
fn opt_level(config: &FnConfig, code: &Code, env: &Env) -> ebe_codegen::OptLevel {
    match code.optimize(env) {
        Some(ebe_sema::item_tree::Optimize::None) => ebe_codegen::OptLevel::None,
        Some(ebe_sema::item_tree::Optimize::Speed) => ebe_codegen::OptLevel::Speed,
        Some(ebe_sema::item_tree::Optimize::Size) => ebe_codegen::OptLevel::Size,
        None => config.opt,
    }
}

/// For each unit, the small functions of other units that its functions call (and that those
/// call, [ebe_mir::inline::INLINE_DEPTH] deep): code that could not be inlined otherwise,
/// since each unit is compiled on its own. Only `optimized` functions copy and are copied.
fn inline_imports(
    units: &[Unit],
    env: &Env,
    optimized: &(dyn Fn(&Code) -> bool + Sync),
) -> Vec<Vec<(String, Code)>> {
    use ebe_mir::inline::{INLINE_DEPTH, INLINE_MAX_HOPS, is_inlinable, is_wrapper};
    let mut pool: HashMap<&str, (&Code, bool)> = HashMap::new();
    for unit in units {
        for (symbol, code) in &unit.fns {
            let body = code.body();
            if optimized(code) && is_inlinable(body, env) {
                pool.insert(symbol.as_str(), (code, is_wrapper(body)));
            }
        }
    }
    let callees = |body: &Body| -> Vec<String> {
        body.blocks
            .iter()
            .filter_map(|b| match &b.term {
                ebe_mir::Term::Call { callee: ebe_mir::Callee::Fn(id, targs), .. } => {
                    Some(Instance::Fn(*id, targs.clone()).symbol(env))
                }
                ebe_mir::Term::Call { callee: ebe_mir::Callee::Glue(glue, ty), .. } => {
                    Some(Instance::Glue(*glue, ty.clone()).symbol(env))
                }
                ebe_mir::Term::Drop { place, .. } => {
                    let ty = ebe_mir::place_ty(&body.locals, place, env);
                    ebe_mir::needs_drop(&ty, env)
                        .then(|| Instance::Glue(ebe_mir::Glue::Drop, ty).symbol(env))
                }
                _ => None,
            })
            .collect()
    };
    par::map(units, |unit| {
        let own: HashSet<&str> = unit.fns.iter().map(|(s, _)| s.as_str()).collect();
        let mut taken: HashSet<String> = HashSet::new();
        let mut imports = Vec::new();
        // (symbol, non_wrapper_depth, total_hops)
        let mut frontier: Vec<(String, usize, usize)> = unit
            .fns
            .iter()
            .filter(|(_, code)| optimized(code))
            .flat_map(|(_, code)| callees(code.body()))
            .map(|s| (s, 0, 0))
            .collect();
        while !frontier.is_empty() {
            let mut next = Vec::new();
            for (symbol, depth, hops) in frontier {
                if depth >= INLINE_DEPTH || hops >= INLINE_MAX_HOPS {
                    continue;
                }
                if own.contains(symbol.as_str()) || taken.contains(&symbol) {
                    continue;
                }
                if let Some(&(code, wrapper)) = pool.get(symbol.as_str()) {
                    let next_depth = if wrapper { depth } else { depth + 1 };
                    let next_hops = hops + 1;
                    for callee in callees(code.body()) {
                        next.push((callee, next_depth, next_hops));
                    }
                    imports.push((symbol.clone(), (*code).clone()));
                    taken.insert(symbol);
                }
            }
            frontier = next;
        }
        imports.sort_by(|a, b| a.0.cmp(&b.0));
        imports
    })
}

/// Object code, with the reads it was compiled from. Not every object of a large program
/// stays in memory with its code: past a bound only what says that it is still right stays
/// (a stub), and the code is in its object file and in the persistent cache.
pub(crate) struct Object {
    dependencies: Arc<Dependencies>,
    /// The code; `None` in a stub.
    value: Option<Vec<u8>>,
}

impl Object {
    fn new(dependencies: Dependencies, value: Vec<u8>) -> Self {
        Self { dependencies: Arc::new(dependencies), value: Some(value) }
    }

    /// The same object without its code, unless it is one already.
    pub(crate) fn stub(&self) -> Option<Object> {
        self.value.as_ref()?;
        Some(Object { dependencies: self.dependencies.clone(), value: None })
    }

    fn fingerprint(&self, base: &Hash) -> Hash {
        let mut fp = Fingerprint::new("tracked");
        fp.hash(base).hash(self.dependencies.digest());
        fp.finish()
    }

    fn code(&self) -> &[u8] {
        self.value.as_deref().expect("object code in memory")
    }
}

impl Unit {
    fn new(
        stage: Stage,
        key: String,
        fns: Vec<(String, Code)>,
        statics: Vec<Arc<mono::MadeStatic>>,
    ) -> Self {
        Self {
            stage,
            key,
            base: [0; 32],
            object: None,
            object_fp: None,
            file: None,
            fns,
            configs: Vec::new(),
            statics,
            patchable: false,
            imports: Vec::new(),
        }
    }

    fn set_object(&mut self, object: Option<Arc<Object>>) {
        self.object_fp = object.as_ref().map(|obj| obj.fingerprint(&self.base));
        self.object = object;
    }

    fn file_name(&self) -> Option<String> {
        Some(format!("{}.o", &ebe_cache::hex(&self.object_fp?)[..24]))
    }

    fn name(&self) -> &str {
        self.key.split_once('\0').map_or(&self.key, |(name, _)| name)
    }

    fn fingerprint(&self, codegen: &UnitCodegen) -> Hash {
        let mut fp = Fingerprint::new("object inputs");
        fp.hash(&codegen.hash).str(self.name()).str(if self.patchable { "patchable" } else { "" });
        if let Some(paths) = &codegen.paths {
            // the directories its debug information names: its package's, and those of the
            // files its functions and the functions it takes in come from (whose logical
            // names the code's fingerprints have)
            let mut dirs = std::collections::BTreeSet::from([paths.package_dir(self.name())]);
            // A unit holds many functions from the same few files; mapping each function's
            // file to its package directory again is wasted work on every plan.
            let mut files = std::collections::BTreeSet::new();
            for (_, code) in self.fns.iter().chain(&self.imports) {
                let file = &code.body().lines.file;
                if !file.is_empty() {
                    files.insert(file.as_str());
                }
            }
            for file in files {
                dirs.insert(paths.package_dir(file));
            }
            fp.str("debug");
            for dir in dirs {
                fp.str(&dir.to_string_lossy());
            }
        }
        fp.str("functions");
        for (symbol, code) in &self.fns {
            fp.str(symbol).hash(&code.fingerprint());
        }
        fp.str("configs");
        for config in &self.configs {
            fp.bytes(&config.key());
        }
        fp.str("statics");
        for data in &self.statics {
            fp.hash(data.fingerprint.get_or_init(|| serialized_hash(&data.data)));
        }
        if !self.imports.is_empty() {
            fp.str("imports");
            for (symbol, code) in &self.imports {
                fp.str(symbol).hash(&code.fingerprint());
            }
        }
        fp.finish()
    }

    /// The archive the unit's object goes into: its package's, or one of its own for an
    /// instance shard (which a change anywhere in the program can touch).
    fn archive_group(&self) -> &str {
        match self.stage {
            Stage::Objects => {
                self.name().rsplit_once('/').map_or(self.name(), |(package, _)| package)
            }
            _ => &self.key,
        }
    }

    /// Roughly how much there is to compile.
    fn size(&self) -> usize {
        self.fns.iter().map(|(_, code)| code.body().blocks.len()).sum()
    }
}

/// The MIR of one function to compile.
#[derive(Clone)]
enum Code {
    /// A function of a source file: the body at this index of what checking the file gave.
    /// The bodies of a whole program are shared with the engine's memory, not copied.
    InFile(Arc<Checked>, usize),
    /// A generated function, shared with the next build while it is the same.
    Made(Arc<mono::Made>),
}

impl Code {
    fn body(&self) -> &Body {
        match self {
            Code::InFile(checked, index) => &checked.mir[*index],
            Code::Made(made) => &made.body,
        }
    }

    /// [code_hash] of the body, worked out once for each version of it.
    fn code_hash(&self) -> Hash {
        match self {
            Code::InFile(checked, index) => checked.code_hash(*index),
            Code::Made(made) => *made.code_hash.get_or_init(|| code_hash(&made.body)),
        }
    }

    fn fingerprint(&self) -> Hash {
        match self {
            Code::InFile(checked, index) => checked.mir_fingerprint(*index),
            Code::Made(made) => *made.fingerprint.get_or_init(|| serialized_hash(&made.body)),
        }
    }

    fn optimize(&self, env: &ebe_sema::Env) -> Option<ebe_sema::item_tree::Optimize> {
        match self {
            Code::InFile(checked, index) => checked.body_optimize(*index, env),
            Code::Made(made) => made.optimize(env),
        }
    }
}

pub(crate) fn serialized_hash(value: &impl serde::Serialize) -> Hash {
    ebe_cache::hash(&postcard::to_stdvec(value).expect("code generation input serializes"))
}

/// Everything a link needs, gathered while the engine state was locked.
struct LinkPlan {
    env: Arc<Env>,
    lang: GlueLang,
    units: Vec<Unit>,
    /// Indices of the units `run` compiled.
    compiled: Vec<usize>,
    inputs: ebe_codegen::LinkInputs,
    /// Name of the executable.
    name: String,
    example_main: Option<String>,
    target: Target,
    options: BuildOptions,
    link_key: String,
    codegen: Hash,
    link_fp: Hash,
    build_context: Option<String>,
    /// Fingerprint of everything the plan was made from; stored with the link so that the
    /// next build can tell that it would plan the same.
    plan_fp: Hash,
    /// The executable on disk was linked from this very plan: nothing to compile or link.
    up_to_date: bool,
    /// The cache says an executable with this fingerprint was linked before.
    last_link: Option<LinkRecord>,
    output_stamp: Option<FileStamp>,
    /// `run` ran the linker.
    linked: bool,
    /// How long `run` spent generating code, on all threads together as the clock saw it.
    codegen_time: Duration,
    /// How long `run` spent writing objects and linking.
    link_time: Duration,
    link_inputs_time: Duration,
    linker_time: Duration,
    tests: Vec<TestInfo>,
    /// Where the executable goes.
    directory: PathBuf,
    /// Where its object files go.
    objects: PathBuf,
    /// The object files `run` left for the linker, as it left them.
    object_files: Option<Vec<(PathBuf, FileStamp)>>,
    /// Frameworks that only the C packages' shared libraries are thought to use, which a
    /// link that fails without them tries again with.
    retry_frameworks: Vec<String>,
    /// The link needed `retry_frameworks`.
    needs_frameworks: bool,
    /// Where the source files are, for the debug information; `None` writes none.
    paths: Option<ebe_codegen::debug::SourcePaths>,
    /// The files the program includes.
    included: crate::include::IncludedFiles,
    /// The Windows resources of the program, as a `.res` file: its icon and version.
    resources: Option<Vec<u8>>,
    /// What `[metadata]` says about the program, which the link depends on beyond objects.
    app_fp: Hash,
    /// What to tell the user about the link.
    notes: Vec<String>,
    /// What the page of a program for the browser shows of it.
    web_page: Option<WebPage>,
    /// What a hot build was linked from, kept for its patches.
    hot_base: Option<HotBase>,
    /// The patch to link in place of the program.
    patch: Option<PatchPlan>,
    /// Symbols that whole-program LLVM LTO must keep externally visible (`main`, `#[export]`).
    lto_preserved: Vec<String>,
}

/// The title and icon of the page of a program for the browser.
struct WebPage {
    title: String,
    /// A PNG of 192 pixels.
    icon: Option<Vec<u8>>,
}

impl WebPage {
    /// Give the page Emscripten wrote at `page` its title and icon, written beside it as
    /// `<stem>-icon.png`.
    fn apply(&self, page: &Path, stem: &str) -> Result<(), String> {
        let mut html =
            std::fs::read_to_string(page).map_err(|e| format!("{}: {e}", page.display()))?;
        let escaped = self.title.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        if let (Some(start), Some(end)) = (html.find("<title>"), html.find("</title>")) {
            if start < end {
                html.replace_range(start + "<title>".len()..end, &escaped);
            }
        } else if let Some(head) = html.find("</head>") {
            html.insert_str(head, &format!("<title>{escaped}</title>\n"));
        }
        let icon_file = page.with_file_name(format!("{stem}-icon.png"));
        match &self.icon {
            Some(png) => {
                std::fs::write(&icon_file, png)
                    .map_err(|e| format!("{}: {e}", icon_file.display()))?;
                if let Some(head) = html.find("</head>") {
                    html.insert_str(
                        head,
                        &format!(
                            "<link rel=\"icon\" type=\"image/png\" href=\"{stem}-icon.png\">\n"
                        ),
                    );
                }
            }
            None => {
                let _ = std::fs::remove_file(&icon_file);
            }
        }
        std::fs::write(page, html).map_err(|e| format!("{}: {e}", page.display()))
    }
}

impl LinkPlan {
    /// Link a hot build's patch from the objects in hand, and write beside it which
    /// functions it replaces. Its objects have a directory of their own: the program's
    /// debug information names the program's.
    fn link_patch(&mut self, patch: &PatchPlan) -> Result<PathBuf, String> {
        let started = Instant::now();
        let dir = patch.library.parent().map(Path::to_path_buf).unwrap_or_default();
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let mut object_paths = Vec::new();
        for (index, unit) in self.units.iter().enumerate() {
            let Some(object) = &unit.object else { continue };
            let path = dir.join(format!(
                "{}-{index}.o",
                patch
                    .library
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ));
            std::fs::write(&path, object.code())
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            object_paths.push(path);
        }
        if object_paths.is_empty() {
            return Err("a patch with nothing in it".to_string());
        }
        self.link_inputs_time += started.elapsed();
        timed_linker(
            &mut self.linker_time,
            self.options.backend,
            &object_paths,
            &self.inputs,
            &patch.library,
        )?;
        let list = patch.library.with_extension(format!(
            "{}.symbols",
            patch.library.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default()
        ));
        let mut text = patch.symbols.join("\n");
        text.push('\n');
        std::fs::write(&list, text).map_err(|e| format!("cannot write {}: {e}", list.display()))?;
        self.linked = true;
        Ok(patch.library.clone())
    }

    /// Generate the missing object code, on every core, and link. Touches no engine state.
    fn run(&mut self, progress: &Progress) -> Result<PathBuf, String> {
        if self.up_to_date {
            return Ok(self.directory.join(output_name(self.target, &self.name)));
        }
        let codegen_start = Instant::now();
        self.compiled = (0..self.units.len()).filter(|i| self.units[*i].object.is_none()).collect();
        progress.begin(Doing::Codegen, self.compiled.len());
        progress.detail(&self.name);
        let (env, lang) = (&self.env, &self.lang);
        let options = self.options;
        let paths = self.paths.as_ref();
        let included = &self.included;
        // the largest units first: one of them should not be what the link waits for
        let mut order = self.compiled.clone();
        order.sort_by_key(|i| std::cmp::Reverse(self.units[*i].size()));
        let units = &self.units;
        let objects = par::map(&order, |index| {
            let unit = &units[*index];
            assert_eq!(
                unit.configs.len(),
                unit.fns.len() + unit.imports.len(),
                "a configuration for each function"
            );
            let fns: Vec<UnitFn> = unit
                .fns
                .iter()
                .map(|(symbol, code)| UnitFn {
                    symbol,
                    body: code.body(),
                    patchable: unit.patchable
                        && ebe_sema::hir::closure_owner(code.body().def).is_none(),
                    import: false,
                    config: FnConfig::DEV,
                })
                .chain(unit.imports.iter().map(|(symbol, code)| UnitFn {
                    symbol,
                    body: code.body(),
                    patchable: false,
                    import: true,
                    config: FnConfig::DEV,
                }))
                .zip(&unit.configs)
                .map(|(f, config)| UnitFn { config: *config, ..f })
                .collect();
            let statics: Vec<Static> = unit.statics.iter().map(|s| s.data.clone()).collect();
            let compile = || {
                let _doing = crate::ice::enter(format!("compiling {}", unit.name()));
                crate::ice::inject("codegen", unit.name());
                let (object, dependencies) = Dependencies::record(env, || {
                    ebe_codegen::compile_unit_with(
                        options,
                        unit.name(),
                        &fns,
                        &statics,
                        env,
                        lang,
                        paths,
                        included,
                    )
                });
                object.map(|value| Object::new(dependencies, value))
            };
            let object = crate::ice::catch(compile).unwrap_or_else(|ice| Err(ice.to_string()));
            progress.tick();
            object
        });
        for (index, object) in order.into_iter().zip(objects) {
            self.units[index].set_object(Some(Arc::new(object?)));
        }

        self.codegen_time = codegen_start.elapsed();
        let link_start = Instant::now();
        let linked = self.link(progress);
        self.link_time = link_start.elapsed();
        linked
    }

    fn link(&mut self, progress: &Progress) -> Result<PathBuf, String> {
        let options = self.options;
        progress.begin(Doing::Link, 0);
        progress.detail(&self.name);

        let mut fp = Fingerprint::new("link");
        fp.hash(&self.codegen).str(self.target.key()).hash(&self.app_fp);
        if let Some(context) = &self.build_context {
            fp.str(context);
        }
        for unit in &self.units {
            let object_fp = unit.object_fp.expect("compiled object");
            fp.hash(&object_fp);
        }
        hash_link_inputs(&mut fp, &self.inputs);
        self.link_fp = fp.finish();

        if let Some(patch) = self.patch.take() {
            let linked = self.link_patch(&patch);
            self.patch = Some(patch);
            return linked;
        }
        let build_dir = self.directory.clone();
        let output = build_dir.join(output_name(self.target, &self.name));
        // an example's program is put in `examples/` of the build directory
        if let Some(parent) = output.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        if let Some(previous) = self.last_link
            && previous.link == self.link_fp
            && output_stamp(&output) == Some(previous.output)
        {
            self.output_stamp = Some(previous.output);
            return Ok(output);
        }

        // materialise objects for the linker
        let materializing = Instant::now();
        let obj_dir = self.objects.clone();
        std::fs::create_dir_all(&obj_dir).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&build_dir).map_err(|e| e.to_string())?;
        let mut object_paths = Vec::new();
        let mut wanted: BTreeSet<PathBuf> = BTreeSet::new();
        let mut files = Vec::new();
        let units = &self.units;
        let lto_active = options.backend == ebe_codegen::Backend::Llvm
            && options.lto == ebe_codegen::Lto::Full
            && !options.hot;
        let written = if lto_active {
            let modules: Vec<(&str, &[u8])> = units
                .iter()
                .map(|unit| {
                    let code = unit.object.as_ref().expect("compiled bitcode").code();
                    (unit.name(), code)
                })
                .collect();
            let merged = ebe_codegen::link_lto(options, &modules, &self.lto_preserved)?;
            let path = obj_dir.join("lto.o");
            let temporary = path.with_extension("o.tmp");
            let _ = std::fs::remove_file(&temporary);
            let replace = || -> std::io::Result<()> {
                use std::io::Write as _;
                std::fs::File::create_new(&temporary)?.write_all(&merged)?;
                std::fs::rename(&temporary, &path)
            };
            if let Err(error) = replace() {
                let _ = std::fs::remove_file(&temporary);
                return Err(format!("cannot materialize {}: {error}", path.display()));
            }
            let stamp = ebe_cache::file_stamp(&path)
                .map_err(|error| format!("cannot materialize {}: {error}", path.display()))?;
            vec![Ok((path, stamp))]
        } else if archive_objects() {
            // The linker takes the objects in archives, one per package (and instance
            // shard), which it maps much faster than as many loose files. An archive is
            // named after its members, and one this daemon left as it was is still right.
            let groups = archive_groups(units);
            par::map(&groups, |(group, members)| {
                let path = archive_path(&obj_dir, group, members.iter().map(|i| &units[*i]))
                    .expect("every unit has its object");
                if let Some((file, stamp)) = &units[members[0]].file
                    && *file == path
                {
                    return Ok((path, *stamp));
                }
                let codes: Vec<&[u8]> = members
                    .iter()
                    .map(|i| units[*i].object.as_ref().expect("compiled object").code())
                    .collect();
                let temporary = path.with_extension("a.tmp");
                let written = ebe_codegen::archive::write(&temporary, &codes)
                    .and_then(|()| std::fs::rename(&temporary, &path))
                    .and_then(|()| ebe_cache::file_stamp(&path));
                written.map(|stamp| (path.clone(), stamp)).map_err(|error| {
                    let _ = std::fs::remove_file(&temporary);
                    format!("cannot write {}: {error}", path.display())
                })
            })
        } else {
            par::map(units, |unit| {
                let object = unit.object.as_ref().expect("compiled object");
                if let Some((path, stamp)) = &unit.file {
                    return Ok((path.clone(), *stamp));
                }
                let path = obj_dir.join(unit.file_name().expect("compiled object"));
                let code = object.code();
                let matches = std::fs::symlink_metadata(&path).is_ok_and(|meta| {
                    meta.is_file()
                        && meta.len() == code.len() as u64
                        && std::fs::read(&path).is_ok_and(|bytes| bytes == code)
                });
                if !matches {
                    let temporary = path.with_extension("o.tmp");
                    let _ = std::fs::remove_file(&temporary);
                    let replace = || -> std::io::Result<()> {
                        use std::io::Write as _;
                        std::fs::File::create_new(&temporary)?.write_all(code)?;
                        std::fs::rename(&temporary, &path)
                    };
                    if let Err(error) = replace() {
                        let _ = std::fs::remove_file(&temporary);
                        return Err(format!("cannot materialize {}: {error}", path.display()));
                    }
                }
                let stamp = ebe_cache::file_stamp(&path)
                    .map_err(|error| format!("cannot materialize {}: {error}", path.display()))?;
                Ok::<_, String>((path, stamp))
            })
        };
        for file in written {
            let (path, stamp) = file?;
            wanted.insert(path.clone());
            object_paths.push(path.clone());
            files.push((path, stamp));
        }
        self.object_files = Some(files);
        // the linker takes the resources as they are
        if let Some(resources) = &self.resources {
            let path = obj_dir.join("app.res");
            std::fs::write(&path, resources)
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            wanted.insert(path.clone());
            object_paths.push(path);
        }
        if let Ok(entries) = std::fs::read_dir(&obj_dir) {
            for entry in entries.filter_map(|e| e.ok()) {
                if !wanted.contains(&entry.path()) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
        self.link_inputs_time += materializing.elapsed();
        if ebe_sema::target::current().is_wasm() {
            // Emscripten writes the page, its script and the module (and the preloaded files)
            // next to each other, named after the page: link in the object directory, then
            // move them all into place
            let stem =
                output.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let page = obj_dir.join(format!("{stem}.html"));
            timed_linker(
                &mut self.linker_time,
                options.backend,
                &object_paths,
                &self.inputs,
                &page,
            )?;
            for ext in ["js", "wasm", "data", "html"] {
                let made = obj_dir.join(format!("{stem}.{ext}"));
                let target = output.with_extension(ext);
                if made.exists() {
                    std::fs::rename(&made, &target)
                        .map_err(|e| format!("{}: {e}", target.display()))?;
                } else {
                    let _ = std::fs::remove_file(&target);
                }
            }
            if let Some(page) = &self.web_page {
                page.apply(&output, &stem)?;
            }
            self.output_stamp = output_stamp(&output);
            self.linked = true;
            return Ok(output);
        }
        let temporary = obj_dir.join("link.tmp");
        let mut linked = timed_linker(
            &mut self.linker_time,
            options.backend,
            &object_paths,
            &self.inputs,
            &temporary,
        );
        if linked.is_err() && !self.retry_frameworks.is_empty() {
            // the program's own code calls the frameworks the C packages' libraries carry
            let mut inputs = self.inputs.clone();
            inputs.frameworks.append(&mut self.retry_frameworks);
            linked = timed_linker(
                &mut self.linker_time,
                options.backend,
                &object_paths,
                &inputs,
                &temporary,
            );
            self.needs_frameworks = linked.is_ok();
        }
        if let Err(error) = linked {
            let _ = std::fs::remove_file(&temporary);
            return Err(error);
        }
        let temporary_stamp = output_stamp(&temporary);
        publish(&temporary, &output)?;
        // Rename can change ctime. Stamp the published file and make sure it is
        // still the file emitted by the linker.
        self.output_stamp = temporary_stamp.and_then(|before| {
            output_stamp(&output).filter(|after| {
                (before.device, before.inode, before.size, before.modified)
                    == (after.device, after.inode, after.size, after.modified)
            })
        });
        self.linked = true;
        Ok(output)
    }
}

fn timed_linker(
    total: &mut Duration,
    backend: ebe_codegen::Backend,
    objects: &[PathBuf],
    inputs: &ebe_codegen::LinkInputs,
    output: &Path,
) -> Result<(), String> {
    let started = Instant::now();
    let result = ebe_codegen::link_with(backend, objects, inputs, output);
    *total += started.elapsed();
    result
}

/// The file name of what a link makes: the program called `name`, or the library.
fn output_name(target: Target, name: &str) -> String {
    let machine = ebe_sema::target::current();
    match target {
        Target::Library if machine.is_windows() => format!("{name}.dll"),
        Target::Library => format!("lib{name}.{}", machine.dylib_ext()),
        Target::StaticLibrary if machine.is_windows() => format!("{name}.lib"),
        Target::StaticLibrary => format!("lib{name}.a"),
        _ => executable_name(name),
    }
}

/// The file name of the program called `name`: `name.exe` for Windows, a page for the browser.
fn executable_name(name: &str) -> String {
    let machine = ebe_sema::target::current();
    if machine.is_wasm() {
        return format!("{name}.html");
    }
    format!("{name}{}", machine.exe_suffix())
}

/// Put the linked program in place of the last one.
#[cfg(unix)]
fn publish(temporary: &Path, output: &Path) -> Result<(), String> {
    std::fs::rename(temporary, output).map_err(|e| e.to_string())
}

/// Windows will not replace a program that is running, but lets it be renamed: the old one
/// steps aside, and is removed by a later build once it has exited.
#[cfg(windows)]
fn publish(temporary: &Path, output: &Path) -> Result<(), String> {
    let name = output.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = output.parent().unwrap_or(Path::new("."));
    let retired = |entry: &std::fs::DirEntry| {
        let file = entry.file_name().to_string_lossy().into_owned();
        file.strip_prefix(&name).is_some_and(|rest| rest.starts_with(".old-"))
    };
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.filter_map(Result::ok).filter(retired) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let Err(error) = std::fs::rename(temporary, output) else { return Ok(()) };
    if !output.exists() {
        return Err(error.to_string());
    }
    for sequence in 0u32.. {
        let aside = dir.join(format!("{name}.old-{}-{sequence}", std::process::id()));
        if aside.exists() {
            continue;
        }
        std::fs::rename(output, &aside)
            .map_err(|e| format!("cannot replace {}: {e}", output.display()))?;
        break;
    }
    std::fs::rename(temporary, output).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command, sync::mpsc, thread};

    #[test]
    fn feature_config_folds_into_defines_and_frameworks() {
        let manifest = "[feature_defines]\nbluetooth = [\"JOY=1\"]\n\
                        [feature_defines_off]\nbluetooth = [\"NO_BLE=1\"]\n\
                        [feature_frameworks]\nbluetooth = [\"CoreBluetooth\"]\n";
        let base: ebe_native::Native = toml::from_str(manifest).unwrap();

        let mut off = base.clone();
        fold_feature_native_config(&mut off, &ebe_sema::cfg::Features::default());
        assert_eq!(off.defines, ["NO_BLE=1"]);
        assert!(off.frameworks.is_empty(), "a framework off feature must not be linked");
        assert!(
            off.feature_defines.is_empty()
                && off.feature_defines_off.is_empty()
                && off.feature_frameworks.is_empty()
        );

        let mut on = base;
        let features = ebe_sema::cfg::Features {
            enabled: ["bluetooth".to_string()].into_iter().collect(),
            declared: ["bluetooth".to_string()].into_iter().collect(),
        };
        fold_feature_native_config(&mut on, &features);
        assert_eq!(on.defines, ["JOY=1"]);
        assert_eq!(on.frameworks, ["CoreBluetooth"]);
    }

    #[test]
    fn a_page_gets_the_title_and_icon_of_its_program() {
        let dir = std::env::temp_dir().join(format!("ebe-page-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let page = dir.join("game.html");
        std::fs::write(
            &page,
            "<html><head><title>Emscripten-Generated Code</title></head><body></body></html>",
        )
        .unwrap();
        let web = WebPage { title: "Rock & Roll".to_string(), icon: Some(b"png".to_vec()) };
        web.apply(&page, "game").unwrap();
        let html = std::fs::read_to_string(&page).unwrap();
        assert_eq!(
            html,
            "<html><head><title>Rock &amp; Roll</title><link rel=\"icon\" type=\"image/png\" href=\"game-icon.png\">\n</head><body></body></html>"
        );
        assert_eq!(std::fs::read(dir.join("game-icon.png")).unwrap(), b"png");
        // without an icon, an old one goes
        std::fs::write(&page, "<html><head></head></html>").unwrap();
        WebPage { title: "Game".to_string(), icon: None }.apply(&page, "game").unwrap();
        assert_eq!(
            std::fs::read_to_string(&page).unwrap(),
            "<html><head><title>Game</title>\n</head></html>"
        );
        assert!(!dir.join("game-icon.png").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A build that has to wait for another one shows that build's progress meanwhile, and
    /// its timings count the wait and nothing of what the other build did.
    #[test]
    fn a_build_that_waits_shows_the_one_that_runs() {
        let root = std::env::temp_dir().join(format!("ebe-build-queued-{}", std::process::id()));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("ebe.toml"),
            "[package]\nname = \"app\"\n[native]\nsources = [\"value.c\"]\n",
        )
        .unwrap();
        fs::write(root.join("value.c"), "int value(void) { return 7; }").unwrap();
        let source = "extern \"C\" { fn value() -> i32; }\nfn main() { println(\"{}\", unchecked { value() }); }";
        fs::write(root.join("src/main.ebe"), source).unwrap();
        let engine = Engine::open(&root).unwrap();
        let (first, second) = (Progress::new(), Progress::new());
        let (reached, in_native) = mpsc::sync_channel(1);
        let (release, released) = mpsc::sync_channel(1);
        let wait = Duration::from_millis(40);
        thread::scope(|scope| {
            let (engine, first, second) = (&engine, &first, &second);
            let running = scope.spawn(move || {
                let mut held = false;
                engine.build_preparing_native(
                    Target::Program,
                    BuildOptions::default(),
                    &Bins::All,
                    false,
                    first,
                    |root, ws, details| {
                        let native = ensure_native(root, ws, first, false, details);
                        if !held {
                            held = true;
                            first.begin(Doing::Native, 7);
                            reached.send(()).unwrap();
                            released.recv_timeout(Duration::from_secs(10)).unwrap();
                        }
                        native
                    },
                )
            });
            in_native.recv_timeout(Duration::from_secs(10)).unwrap();
            let waiting = scope.spawn(move || {
                engine.build_bins_reporting(BuildOptions::default(), &Bins::All, second)
            });
            let deadline = Instant::now() + Duration::from_secs(10);
            while !second.snapshot().queued {
                assert!(Instant::now() < deadline, "the second build never waited");
                thread::sleep(Duration::from_millis(2));
            }
            assert_eq!(
                second.snapshot(),
                crate::Snapshot {
                    stage: Doing::Native,
                    done: 0,
                    total: 7,
                    detail: String::new(),
                    queued: true
                }
            );
            first.tick();
            assert_eq!(second.snapshot().done, 1);
            thread::sleep(wait);
            release.send(()).unwrap();
            let built = running.join().unwrap();
            assert!(!built.has_errors() && built.error.is_none(), "{built:?}");
            let again = waiting.join().unwrap();
            assert!(!again.has_errors() && again.error.is_none(), "{again:?}");
            assert_eq!(again.output, built.output);
        });
        // its own progress again, once it ran
        assert!(!second.snapshot().queued);
        // the C library was compiled by the first build, and for longer than the second
        // waited: none of that is the second build's
        let (timings, counters) = (engine.timings(), engine.counters());
        assert!(timings.queued >= micros(wait), "{timings:?}");
        assert!(timings.native < timings.queued, "{timings:?}");
        assert_eq!(
            (counters.native, counters.c_files, counters.objects),
            (0, 0, 0),
            "{counters:?}"
        );
    }

    #[test]
    fn build_detects_disk_edits_during_native_preparation() {
        let root = std::env::temp_dir().join(format!("ebe-build-revision-{}", std::process::id()));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::create_dir_all(root.join("src")).unwrap();
        let source = root.join("src/main.ebe");
        let manifest = root.join("ebe.toml");
        let native_manifest = |value| {
            // Change the length too so edits within one filesystem clock tick are visible.
            format!(
                "[package]\nname = \"app\"\n[native]\nsources = [\"value.c\"]\ndefines = [\"VALUE={value}\"]\n#{}\n",
                " ".repeat(value)
            )
        };
        let valid = "extern \"C\" { fn value() -> i32; }\nfn main() { println(\"{}\", unchecked { value() }); }";
        fs::write(&source, valid).unwrap();
        fs::write(&manifest, native_manifest(1)).unwrap();
        fs::write(root.join("value.c"), "int value(void) { return VALUE; }").unwrap();
        let engine = Engine::open(&root).unwrap();
        let (paused, prepared) = mpsc::sync_channel(1);
        let (edited, resume) = mpsc::sync_channel(1);
        let result = thread::scope(|scope| {
            let engine = &engine;
            let source = &source;
            scope.spawn(move || {
                prepared.recv_timeout(Duration::from_secs(10)).unwrap();
                assert!(engine.diagnostics(View::Editor).values().all(|d| d.is_empty()));
                fs::write(source, "fn main() { missing(); }").unwrap();
                edited.send(()).unwrap();
            });
            engine.build_preparing_native(
                Target::Program,
                BuildOptions::default(),
                &Bins::All,
                false,
                &Progress::new(),
                |_, _, _| {
                    paused.send(()).unwrap();
                    resume.recv_timeout(Duration::from_secs(10)).unwrap();
                    Err("obsolete native failure".into())
                },
            )
        });
        assert!(result.error.is_none(), "{result:?}");
        assert!(result.output.is_none());
        assert!(result.diagnostics.values().flatten().any(|d| d.message.contains("`missing`")));

        fs::write(&source, valid).unwrap();
        let mut attempts = 0;
        let result = engine.build_preparing_native(
            Target::Program,
            BuildOptions::default(),
            &Bins::All,
            false,
            &Progress::new(),
            |root, ws, details| {
                attempts += 1;
                if attempts == 1 {
                    fs::write(&manifest, native_manifest(2)).unwrap();
                }
                ensure_native(root, ws, &Progress::new(), false, details)
            },
        );
        assert_eq!(attempts, 2);
        assert!(!result.has_errors(), "{result:?}");
        let output = Command::new(result.output.unwrap()).output().unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, b"2\n");

        let mut attempts = 0;
        let result = engine.build_preparing_native(
            Target::Program,
            BuildOptions::default(),
            &Bins::All,
            false,
            &Progress::new(),
            |_, _, _| {
                attempts += 1;
                fs::write(&manifest, native_manifest(attempts + 2)).unwrap();
                Ok(Vec::new())
            },
        );
        assert_eq!(attempts, 3);
        assert!(result.output.is_none());
        assert!(result.error.unwrap().contains("workspace kept changing"));
    }
}
