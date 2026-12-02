//! Native libraries: the C sources a package lists under `[native]` are compiled with the
//! system C compiler into a static archive that is linked into the executable.
//!
//! An archive lives in `.ebe/build/native/<package>-deps-<id>/` and is reused for as long as
//! the fingerprint of its inputs (compiler, configuration, sources and headers) matches. The
//! daemons of several builds of `ebe` share these directories, so each is locked while its
//! archive is checked and built.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ebe_cache::{FileStamp, Fingerprint, Hash, file_stamp, stamp_metadata};
use serde::{Deserialize, Serialize};

mod rust;

/// `[native]` section in `ebe.toml`: C/C++/Objective-C sources and link dependencies.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Native {
    /// C (`.c`), C++ (`.cpp`) and, on macOS, Objective-C (`.m`) files, relative to the
    /// package directory.
    #[serde(default)]
    pub sources: Vec<String>,
    /// Header search directories, relative to the package directory.
    #[serde(default)]
    pub include: Vec<String>,
    /// Preprocessor definitions: `NAME` or `NAME=value`.
    #[serde(default)]
    pub defines: Vec<String>,
    /// Extra arguments for the C compiler.
    #[serde(default)]
    pub cflags: Vec<String>,
    /// System libraries to link (`-l`).
    #[serde(default)]
    pub libs: Vec<String>,
    /// macOS frameworks to link.
    #[serde(default)]
    pub frameworks: Vec<String>,
    /// Extra arguments for the linker driver, such as `-Wl,..` options.
    #[serde(default)]
    pub link_args: Vec<String>,
    /// System libraries found with `pkg-config`, which supplies their compiler and linker
    /// arguments.
    #[serde(default)]
    pub pkg_config: Vec<String>,
    /// Directories searched for `.pc` files before those `pkg-config` knows, for libraries
    /// installed where it does not look (Homebrew's keg-only formulas). Directories that do
    /// not exist are skipped.
    #[serde(default)]
    pub pkg_config_path: Vec<String>,
    /// What to tell the user when `pkg-config` cannot find the libraries: how to install
    /// them.
    #[serde(default)]
    pub pkg_config_hint: Option<String>,
    /// A Rust library built with `cargo` as a static archive and linked with the package.
    #[serde(default)]
    pub cargo: Option<Cargo>,
    #[serde(default)]
    pub macos: Option<Box<Native>>,
    #[serde(default)]
    pub linux: Option<Box<Native>>,
    #[serde(default)]
    pub windows: Option<Box<Native>>,
    #[serde(default)]
    pub desktop: Option<Box<Native>>,
    #[serde(default)]
    pub emscripten: Option<Box<Native>>,
}

impl Native {
    /// The configuration that applies to what is built: the common part followed by the
    /// section of the target, which is the desktop and the host's operating system unless
    /// `is_wasm` is true.
    pub fn for_target(&self, is_wasm: bool) -> Native {
        let mut out = Native { macos: None, linux: None, windows: None, desktop: None, emscripten: None, ..self.clone() };
        let extras: Vec<&Native> = if is_wasm {
            self.emscripten.as_deref().into_iter().collect()
        } else {
            let os = if cfg!(target_os = "macos") {
                self.macos.as_deref()
            } else if cfg!(target_os = "linux") {
                self.linux.as_deref()
            } else if cfg!(windows) {
                self.windows.as_deref()
            } else {
                None
            };
            self.desktop.as_deref().into_iter().chain(os).collect()
        };
        for extra in extras {
            out.sources.extend(extra.sources.iter().cloned());
            out.include.extend(extra.include.iter().cloned());
            out.defines.extend(extra.defines.iter().cloned());
            out.cflags.extend(extra.cflags.iter().cloned());
            out.libs.extend(extra.libs.iter().cloned());
            out.frameworks.extend(extra.frameworks.iter().cloned());
            out.link_args.extend(extra.link_args.iter().cloned());
            out.pkg_config.extend(extra.pkg_config.iter().cloned());
            out.pkg_config_path.extend(extra.pkg_config_path.iter().cloned());
            if extra.pkg_config_hint.is_some() {
                out.pkg_config_hint = extra.pkg_config_hint.clone();
            }
            if extra.cargo.is_some() {
                out.cargo = extra.cargo.clone();
            }
        }
        out
    }
}

/// `[native.cargo]`: a Rust crate whose library is built as a static archive. The system
/// libraries the archive needs are what `rustc` reports for it (`native-static-libs`).
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Cargo {
    /// The crate's `Cargo.toml`, relative to the package directory. A `Cargo.lock` must sit
    /// next to it: the build is `--locked`.
    pub manifest: String,
    /// The name of the library target, as in `lib<name>.a`.
    pub lib: String,
    /// Cargo features to turn on.
    #[serde(default)]
    pub features: Vec<String>,
    /// What to tell the user when `cargo` cannot be found or the build fails.
    #[serde(default)]
    pub hint: Option<String>,
}

/// Compiler and target environment supplied by the caller.
#[derive(Debug, Clone)]
pub struct NativeEnv {
    pub cc: String,
    pub target_name: String,
    pub is_wasm: bool,
    pub cc_target_args: Vec<String>,
    pub wasm_ar: Option<String>,
}

/// One package's native configuration, in link order.
#[derive(Debug, Clone)]
pub struct NativePackage {
    pub package: String,
    pub dir: PathBuf,
    pub cfg: Native,
}

/// What one package contributes to the link.
#[derive(Debug, Clone, Default)]
pub struct NativeLib {
    pub package: String,
    /// Static archive of the package's C sources, when it has any.
    pub archive: Option<PathBuf>,
    pub libs: Vec<String>,
    pub frameworks: Vec<String>,
    /// Linker arguments for the libraries found with `pkg-config`.
    pub link_flags: Vec<String>,
    /// Number of files compiled and the time it took, when the archive was not reused.
    pub built: Option<(usize, Duration)>,
    /// The static archive of the package's Rust library (`[native.cargo]`), linked after
    /// `archive`.
    pub rust_archive: Option<PathBuf>,
    /// The time `cargo` took, when the Rust archive was not reused.
    pub rust_built: Option<Duration>,
}

impl NativeLib {
    pub fn note(&self) -> Option<String> {
        let mut notes = Vec::new();
        if let Some(time) = self.rust_built {
            notes.push(format!("built Rust library `{}` in {:.1} s", self.package, time.as_secs_f64()));
        }
        if let Some((files, time)) = self.built {
            let plural = if files == 1 { "" } else { "s" };
            notes.push(format!(
                "compiled native library `{}` ({files} file{plural}) in {:.1} s",
                self.package,
                time.as_secs_f64()
            ));
        }
        (!notes.is_empty()).then(|| notes.join("\n"))
    }
}

/// Source kinds the native builder compiles, by extension.
fn source_kind(ext: &str) -> Option<&'static str> {
    match ext {
        "c" => Some("c"),
        "m" if cfg!(target_os = "macos") => Some("objective-c"),
        "cpp" | "cc" | "cxx" => Some("c++"),
        _ => None,
    }
}

/// Whether a flag belongs to the other language: `-std=c99` is for C, `-std=c++17` for C++.
fn foreign_flag(flag: &str, cxx: bool) -> bool {
    match flag.strip_prefix("-std=") {
        Some(standard) => standard.contains("++") != cxx,
        None => false,
    }
}

/// Make a static library of `objects` at `archive`. A long list of objects goes to the
/// archiver in a response file, `@objects.rsp` next to the archive, where the command line
/// is short: 32K characters for a Windows program, 8K for a batch file such as `emar.bat`.
fn archive_command(archive: &Path, objects: &[PathBuf], env: &NativeEnv) -> Result<Command, String> {
    let wasm = env.is_wasm;
    let mut object_args: Vec<std::ffi::OsString> = objects.iter().map(|o| o.as_os_str().to_owned()).collect();
    if needs_response_file(cfg!(windows) || wasm, objects) {
        let rsp = archive.with_file_name("objects.rsp");
        std::fs::write(&rsp, response_file(objects)).map_err(|e| format!("cannot write {}: {e}", rsp.display()))?;
        let mut arg = std::ffi::OsString::from("@");
        arg.push(&rsp);
        object_args = vec![arg];
    }
    if let Some(ar) = env.wasm_ar.clone().or_else(|| std::env::var("AR").ok()) {
        let mut cmd = Command::new(ar);
        cmd.arg("rcs").arg(archive).args(object_args);
        return Ok(cmd);
    }
    if cfg!(windows) {
        // A library in the Microsoft format, which both the Microsoft linker and LLD read.
        let mut cmd = Command::new("llvm-lib");
        cmd.arg("/nologo").arg(format!("/OUT:{}", archive.display())).args(object_args);
        Ok(cmd)
    } else {
        let mut cmd = Command::new("ar");
        cmd.arg("rcs").arg(archive).args(object_args);
        Ok(cmd)
    }
}

/// Whether the objects would make the archiver's command line too long where it is short.
/// macOS and Linux allow a megabyte or more; their `ar` gets the objects directly.
fn needs_response_file(short_command_line: bool, objects: &[PathBuf]) -> bool {
    let length: usize = objects.iter().map(|o| o.as_os_str().len() + 3).sum();
    short_command_line && length > 4000
}

/// The objects as a response file: one quoted path a line, with forward slashes, which
/// both the Windows and the GNU way of reading such files take as written.
fn response_file(objects: &[PathBuf]) -> String {
    objects.iter().map(|o| format!("\"{}\"\n", o.to_string_lossy().replace('\\', "/"))).collect()
}

/// File name of a static library.
pub(crate) const ARCHIVE_EXT: &str = if cfg!(windows) { "lib" } else { "a" };

fn pkg_config_program() -> String {
    std::env::var("PKG_CONFIG").unwrap_or_else(|_| "pkg-config".to_string())
}

/// The `PKG_CONFIG_PATH` for a package: the directories of its `pkg_config_path` that
/// exist, then what the environment says.
fn pkg_config_search(dir: &Path, cfg: &Native) -> Option<std::ffi::OsString> {
    let mut dirs: Vec<PathBuf> = cfg
        .pkg_config_path
        .iter()
        .map(|d| dir.join(d))
        .filter(|d| d.is_dir())
        .collect();
    if dirs.is_empty() {
        return None;
    }
    if let Some(existing) = std::env::var_os("PKG_CONFIG_PATH") {
        dirs.extend(std::env::split_paths(&existing));
    }
    std::env::join_paths(dirs).ok()
}

/// Ask `pkg-config` for the compiler (`--cflags`) or linker (`--libs`) arguments of the
/// system libraries a package needs. Cached in memory per daemon process, keyed by the
/// `pkg-config` executable's stamp and the stamps of any matching `.pc` files in the search path.
fn pkg_config(package: &str, dir: &Path, cfg: &Native, what: &str) -> Result<Vec<String>, String> {
    let modules = &cfg.pkg_config;
    if let Some(bad) = modules.iter().find(|m| m.is_empty() || m.starts_with('-')) {
        return Err(format!("`{bad}` in `pkg_config` of package `{package}` is not a library name"));
    }
    let program = pkg_config_program();
    let search = pkg_config_search(dir, cfg);
    let effective_search = search.clone().or_else(|| std::env::var_os("PKG_CONFIG_PATH"));
    let prog_stamp = resolve_compiler(&program).and_then(|p| file_stamp(&p).ok());
    let mut pc_stamps: Vec<(PathBuf, FileStamp)> = Vec::new();
    if let Some(ref paths) = effective_search {
        for d in std::env::split_paths(paths) {
            for m in modules {
                let pc = d.join(format!("{m}.pc"));
                if let Ok(s) = file_stamp(&pc) {
                    pc_stamps.push((pc, s));
                }
            }
        }
    }
    type Key = (String, Option<std::ffi::OsString>, String, Vec<String>);
    type Entry = (FileStamp, Vec<(PathBuf, FileStamp)>, Vec<String>);
    static CACHE: std::sync::OnceLock<Mutex<HashMap<Key, Entry>>> = std::sync::OnceLock::new();
    let key: Key = (program.clone(), effective_search, what.to_string(), modules.clone());
    if let Some(stamp) = prog_stamp
        && let Some((cached_prog, cached_pcs, words)) =
            CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()).get(&key)
        && *cached_prog == stamp
        && *cached_pcs == pc_stamps
    {
        return Ok(words.clone());
    }
    let wanted = modules.iter().map(|m| format!("`{m}`")).collect::<Vec<_>>().join(", ");
    let mut command = Command::new(&program);
    command.arg(what).args(modules);
    if let Some(search) = search {
        command.env("PKG_CONFIG_PATH", search);
    }
    let out = command.output().map_err(|e| {
        format!(
            "package `{package}` needs `pkg-config` to find {wanted}, but `{program}` could not \
             be run: {e}; install pkg-config or set `PKG_CONFIG`"
        )
    })?;
    if !out.status.success() {
        let hint = match &cfg.pkg_config_hint {
            Some(hint) => hint.clone(),
            None => "install their development packages (the ones that provide the `.pc` files)".to_string(),
        };
        return Err(format!(
            "package `{package}` needs the system libraries {wanted}, which `{program}` could \
             not find:\n{}\n{hint}",
            String::from_utf8_lossy(&out.stderr).trim_end()
        ));
    }
    let words = shell_words(&String::from_utf8_lossy(&out.stdout));
    if let Some(stamp) = prog_stamp {
        CACHE
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, (stamp, pc_stamps, words.clone()));
    }
    Ok(words)
}

/// Split the output of `pkg-config` into arguments: words are separated by blanks, and a
/// backslash or quotes keep a blank inside a word.
fn shell_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut started = false;
    let mut quote: Option<char> = None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') | (None, '\\') => {
                if let Some(next) = chars.next() {
                    word.push(next);
                    started = true;
                }
            }
            (Some(_), c) => word.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            (None, c) => {
                word.push(c);
                started = true;
            }
        }
    }
    if started {
        words.push(word);
    }
    words
}

/// Build (or reuse) the native libraries in `inputs` (which must already be in link order).
///
/// The sources of every package that has to be built are compiled side by side in one pool,
/// so that one package's slowest file does not hold up the next package.
pub fn ensure_all(root: &Path, inputs: Vec<NativePackage>, env: &NativeEnv) -> Result<Vec<NativeLib>, String> {
    let build_dir = root.join(".ebe").join("build").join("native");
    let rust: Vec<&str> = inputs.iter().filter(|p| p.cfg.cargo.is_some()).map(|p| p.package.as_str()).collect();
    if rust.len() > 1 {
        return Err(format!(
            "packages `{}` and `{}` both build a Rust library with `[native.cargo]`, but one program can \
             link only one: each brings its own copy of Rust's standard library",
            rust[0], rust[1]
        ));
    }
    let mut packages: Vec<_> = inputs
        .into_iter()
        .enumerate()
        .map(|(position, pkg)| {
            let family = family_dir(&build_dir, &pkg.package, &pkg.dir, env);
            (position, family, pkg.package, pkg.dir, pkg.cfg)
        })
        .collect();
    // Every daemon of the project takes the locks of the families in the same order, so
    // that none of them waits for a lock while holding one another is waiting for.
    packages.sort_by(|a, b| a.1.cmp(&b.1));
    let mut steps = Vec::new();
    for (position, family, name, dir, cfg) in packages {
        steps.push((position, prepare(&name, &dir, cfg, family, env)?));
    }
    steps.sort_by_key(|(position, _)| *position);
    let steps: Vec<Step> = steps.into_iter().map(|(_, step)| step).collect();

    let started = Instant::now();
    let builds: Vec<&Build> = steps.iter().filter_map(|step| match step {
        Step::Reused(_) => None,
        Step::Build(build) => Some(&**build),
    }).collect();
    compile(&builds, env)?;
    steps
        .into_iter()
        .map(|step| match step {
            Step::Reused(lib) => Ok(lib),
            Step::Build(build) => build.finish(started, env),
        })
        .collect()
}

fn feed_stamp(fp: &mut Fingerprint, path: &Path, stamp: &FileStamp) {
    fp.bytes(path.as_os_str().as_encoded_bytes())
        .bytes(&stamp.device.to_le_bytes())
        .bytes(&stamp.inode.to_le_bytes())
        .bytes(&stamp.size.to_le_bytes())
        .bytes(&stamp.modified.0.to_le_bytes())
        .bytes(&stamp.modified.1.to_le_bytes())
        .bytes(&stamp.changed.0.to_le_bytes())
        .bytes(&stamp.changed.1.to_le_bytes());
}

fn stamp(fp: &mut Fingerprint, path: &Path) -> std::io::Result<()> {
    let s = file_stamp(path)?;
    feed_stamp(fp, path, &s);
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct ArchiveInputs {
    fingerprint: Hash,
    /// Sorted: a list decodes much faster than a set of paths.
    headers: Vec<PathBuf>,
    archive: FileStamp,
}

/// What the last build of a family recorded, kept in memory while its file is unchanged:
/// a daemon checks it on every build.
fn read_inputs(path: &Path) -> Option<std::sync::Arc<ArchiveInputs>> {
    type Read = HashMap<PathBuf, (FileStamp, std::sync::Arc<ArchiveInputs>)>;
    static READ: Mutex<Option<Read>> = Mutex::new(None);
    let stamp = file_stamp(path).ok()?;
    if let Some((seen, inputs)) = READ.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().get(path)
        && *seen == stamp
    {
        return Some(inputs.clone());
    }
    let inputs = std::sync::Arc::new(postcard::from_bytes::<ArchiveInputs>(&std::fs::read(path).ok()?).ok()?);
    READ.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(path.to_path_buf(), (stamp, inputs.clone()));
    Some(inputs)
}

fn archive_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    meta.is_file().then(|| stamp_metadata(path, &meta))
}

fn archive_fingerprint(base: &Hash, headers: &[PathBuf]) -> Result<Hash, String> {
    archive_fingerprint_with(base, headers, None)
}

fn archive_fingerprint_with(
    base: &Hash,
    headers: &[PathBuf],
    known: Option<&HashMap<PathBuf, FileStamp>>,
) -> Result<Hash, String> {
    let mut fp = Fingerprint::new("native dependencies");
    fp.hash(base);
    // The headers of a platform SDK (a thousand for a program on Cocoa) change only when the
    // SDK is replaced, which its settings file says: it stands for all of them.
    let mut sdks: BTreeMap<&Path, Vec<&PathBuf>> = BTreeMap::new();
    for path in headers {
        match sdk_of(path) {
            Some(sdk) => sdks.entry(sdk).or_default().push(path),
            None => {
                if let Some(s) = known.and_then(|map| map.get(path)) {
                    feed_stamp(&mut fp, path, s);
                } else {
                    stamp(&mut fp, path)
                        .map_err(|error| format!("cannot stat native input {}: {error}", path.display()))?;
                }
            }
        }
    }
    for (sdk, paths) in sdks {
        let settings = sdk.join("SDKSettings.json");
        if stamp(&mut fp, &settings).is_ok() {
            continue;
        }
        for path in paths {
            if let Some(s) = known.and_then(|map| map.get(path)) {
                feed_stamp(&mut fp, path, s);
            } else {
                stamp(&mut fp, path)
                    .map_err(|error| format!("cannot stat native input {}: {error}", path.display()))?;
            }
        }
    }
    Ok(fp.finish())
}

/// The `<name>.sdk` directory a header is in, on macOS.
fn sdk_of(path: &Path) -> Option<&Path> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    path.ancestors().find(|dir| dir.extension().is_some_and(|e| e == "sdk"))
}

/// The dependency rule emitted with `-MT ebe-native`. Make quotes spaces and hash marks
/// with backslashes, literal dollars by doubling them, and wraps rules over several lines.
/// A relative path is relative to `cwd`, where the compiler ran.
fn read_depfile(path: &Path, cwd: &Path) -> Result<BTreeSet<PathBuf>, String> {
    let data = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let rule = data.strip_prefix(b"ebe-native:").ok_or_else(|| format!("invalid dependency rule in {}", path.display()))?;
    let mut paths = BTreeSet::new();
    let mut name = Vec::new();
    let mut bytes = rule.iter().copied().peekable();
    while let Some(byte) = bytes.next() {
        match (byte, bytes.peek().copied()) {
            (b'\\', Some(b'\n')) => { bytes.next(); }
            // Windows compilers end their lines with CRLF
            (b'\\', Some(b'\r')) => {
                bytes.next();
                if bytes.peek() == Some(&b'\n') {
                    bytes.next();
                }
            }
            (b'\\', Some(next)) if next.is_ascii_whitespace() || matches!(next, b'#' | b'\\' | b':') => {
                name.push(bytes.next().unwrap());
                continue;
            }
            (b'$', Some(b'$')) => {
                name.push(bytes.next().unwrap());
                continue;
            }
            (b, _) if b.is_ascii_whitespace() => {}
            _ => {
                name.push(byte);
                continue;
            }
        }
        if !name.is_empty() {
            paths.insert(cwd.join(depfile_path(std::mem::take(&mut name))));
        }
        if byte == b'\n' {
            break; // Ignore any phony targets following the dependency rule.
        }
    }
    if !name.is_empty() {
        paths.insert(cwd.join(depfile_path(name)));
    }
    if paths.is_empty() {
        return Err(format!("no native inputs listed in {}", path.display()));
    }
    Ok(paths)
}

#[cfg(unix)]
fn depfile_path(bytes: Vec<u8>) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    PathBuf::from(std::ffi::OsString::from_vec(bytes))
}

/// Compilers write Windows paths in the depfile as UTF-8 text.
#[cfg(windows)]
fn depfile_path(bytes: Vec<u8>) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(&bytes).into_owned())
}

fn is_native_input(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else { return false };
    const EXTS: [&str; 15] = [
        "c", "cc", "cpp", "cxx", "m", "mm", "h", "hh", "hpp", "hxx", "inl", "inc", "def", "s", "tcc",
    ];
    EXTS.iter().any(|candidate| ext.eq_ignore_ascii_case(candidate))
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<(PathBuf, bool)> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name();
            let ft = e.file_type().ok();
            let is_dir = match ft {
                Some(ft) if ft.is_dir() => true,
                Some(ft) if ft.is_symlink() => e.path().is_dir(),
                Some(_) => false,
                None => e.path().is_dir(),
            };
            if is_dir && name.to_str().is_some_and(|n| n.starts_with('.')) {
                return None;
            }
            Some((e.path(), is_dir))
        })
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (path, is_dir) in entries {
        if is_dir {
            walk(&path, out);
        } else if is_native_input(&path) {
            out.push(path);
        }
    }
}

fn resolve_compiler(cc: &str) -> Option<PathBuf> {
    if Path::new(cc).components().count() != 1 {
        return Some(PathBuf::from(cc));
    }
    let path_env = std::env::var_os("PATH");
    type Key = (String, Option<std::ffi::OsString>);
    static CACHE: std::sync::OnceLock<Mutex<HashMap<Key, Option<PathBuf>>>> = std::sync::OnceLock::new();
    let key: Key = (cc.to_string(), path_env.clone());
    if let Some(cached) = CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return cached.clone();
    }
    let found = path_env.and_then(|path| {
        // Windows finds `clang` as `clang.exe`.
        let names = [cc.to_string(), format!("{cc}{}", std::env::consts::EXE_SUFFIX)];
        std::env::split_paths(&path)
            .find_map(|dir| names.iter().map(|n| dir.join(n)).find(|file| file.is_file()))
    });
    CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()).insert(key, found.clone());
    found
}

pub fn file_name_safe(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect()
}

/// Where the archives of a package go: one directory for each package, and another for its
/// build for the browser, so that switching between the two does not compile it anew each
/// time.
fn family_dir(build_dir: &Path, package: &str, dir: &Path, env: &NativeEnv) -> PathBuf {
    let mut identity = Fingerprint::new("native package");
    identity.str(package).bytes(dir.as_os_str().as_encoded_bytes());
    if env.is_wasm {
        identity.str(&env.target_name);
    }
    build_dir.join(format!("{}-deps-{}", file_name_safe(package), &ebe_cache::hex(&identity.finish())[..16]))
}

/// Wait for and hold the lock of a family of archives. Every build of `ebe` has a daemon of
/// its own for a project, and builds for the browser run in the command line, so several
/// processes can want the same archive at once: the first builds it, the others wait and
/// reuse it.
fn lock_family(family: &Path) -> Result<File, String> {
    std::fs::create_dir_all(family).map_err(|e| format!("cannot create {}: {e}", family.display()))?;
    let path = family.join(".lock");
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    file.lock().map_err(|e| format!("cannot lock {}: {e}", path.display()))?;
    Ok(file)
}

/// What a package needs from the native step.
enum Step {
    /// Its archive is up to date, or it has no sources.
    Reused(NativeLib),
    /// Its sources have to be compiled.
    Build(Box<Build>),
}

/// A package whose archive is being built. It holds the lock of its family, and its scratch
/// directory goes when it is dropped.
struct Build {
    lib: NativeLib,
    package: String,
    /// The package's directory, where its compiler runs.
    dir: PathBuf,
    cfg: Native,
    cc: String,
    pkg_cflags: Vec<String>,
    includes: Vec<PathBuf>,
    sources: Vec<PathBuf>,
    objects: Vec<PathBuf>,
    depfiles: Vec<PathBuf>,
    /// The fingerprint of the configured inputs, before the headers the compiler read.
    base: Hash,
    family: PathBuf,
    // dropped in this order: the scratch directory is gone before the lock is let go
    scratch: Scratch,
    _lock: File,
}

/// Check the package's archive and, when it cannot be reused, get ready to build it.
fn prepare(package: &str, dir: &Path, cfg: Native, family: PathBuf, env: &NativeEnv) -> Result<Step, String> {
    let mut lib = NativeLib {
        package: package.to_string(),
        libs: cfg.libs.clone(),
        frameworks: cfg.frameworks.clone(),
        ..NativeLib::default()
    };
    if !cfg.pkg_config.is_empty() {
        lib.link_flags = pkg_config(package, dir, &cfg, "--libs")?;
    }
    lib.link_flags.extend(cfg.link_args.iter().cloned());
    // the lock of the family is taken once: a second lock of the same file by this process
    // would wait for the first
    let mut lock = None;
    if let Some(cargo) = &cfg.cargo {
        if env.is_wasm {
            return Err(format!("package `{package}` builds a Rust library with `[native.cargo]`, which has no browser build"));
        }
        lock = Some(lock_family(&family)?);
        rust::ensure(package, dir, cargo, &family, &mut lib)?;
    }
    if cfg.sources.is_empty() {
        return Ok(Step::Reused(lib));
    }
    let pkg_cflags = match cfg.pkg_config.is_empty() {
        true => Vec::new(),
        false => pkg_config(package, dir, &cfg, "--cflags")?,
    };
    let mut sources = Vec::new();
    for source in &cfg.sources {
        let path = dir.join(source);
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
        if source_kind(ext).is_none() {
            let kinds = if cfg!(target_os = "macos") { "`.c`, `.cpp` or `.m`" } else { "`.c` or `.cpp`" };
            return Err(format!("native source `{source}` of package `{package}` is not a {kinds} file"));
        }
        if !path.is_file() {
            return Err(format!("native source `{source}` of package `{package}` does not exist"));
        }
        sources.push(path);
    }
    let includes: Vec<PathBuf> = cfg.include.iter().map(|i| dir.join(i)).collect();

    // Track the configured inputs and search directories alongside the compiler depfiles.
    // The compiler runs in the package's directory, which the family already stands for, so
    // where `ebe` was started makes no difference.
    let cc = env.cc.clone();
    let mut fp = Fingerprint::new("native");
    fp.str(&cc).str(std::env::consts::OS).str(std::env::consts::ARCH).str(&env.target_name);
    for var in [
        "CPATH", "C_INCLUDE_PATH", "CPLUS_INCLUDE_PATH", "OBJC_INCLUDE_PATH", "SDKROOT", "MACOSX_DEPLOYMENT_TARGET",
        "INCLUDE", "LIB", "VCToolsVersion", "WindowsSdkVersion",
    ] {
        fp.str(var);
        if let Some(value) = std::env::var_os(var) {
            fp.bytes(value.as_encoded_bytes());
        }
    }
    if let Some(compiler) = resolve_compiler(&cc) {
        let _ = stamp(&mut fp, &compiler);
    }
    for list in [&cfg.sources, &cfg.include, &cfg.defines, &cfg.cflags] {
        fp.bytes(&(list.len() as u64).to_le_bytes());
        for item in list {
            fp.str(item);
        }
    }
    if !cfg.pkg_config.is_empty() {
        // what `pkg-config` answered, so that an upgraded library is compiled against anew
        fp.str("pkg-config");
        for list in [&cfg.pkg_config, &pkg_cflags] {
            fp.bytes(&(list.len() as u64).to_le_bytes());
            for item in list {
                fp.str(item);
            }
        }
    }
    let mut tracked_dirs: BTreeSet<PathBuf> = includes.iter().cloned().collect();
    tracked_dirs.extend(sources.iter().filter_map(|s| s.parent().map(Path::to_path_buf)));
    let mut tracked: BTreeSet<PathBuf> = sources.iter().cloned().collect();
    // A directory inside another one is walked with it: SDL's hundreds of sources sit in
    // the directories under `src/`, which is also an include directory.
    let outer: Vec<&PathBuf> = tracked_dirs
        .iter()
        .filter(|d| !d.ancestors().skip(1).any(|a| tracked_dirs.contains(a)))
        .collect();
    for d in outer {
        let mut files = Vec::new();
        walk(d, &mut files);
        tracked.extend(files);
    }
    let mut tracked_stamps: HashMap<PathBuf, FileStamp> = HashMap::with_capacity(tracked.len());
    for path in &tracked {
        if let Ok(s) = file_stamp(path) {
            feed_stamp(&mut fp, path, &s);
            tracked_stamps.insert(path.clone(), s);
        } else {
            fp.bytes(path.as_os_str().as_encoded_bytes()).str("missing");
        }
    }
    let base = fp.finish();

    let lock = match lock {
        Some(lock) => lock,
        None => lock_family(&family)?,
    };
    let previous = read_inputs(&family.join("inputs"));
    if let Some(previous) = previous
        && archive_fingerprint_with(&base, &previous.headers, Some(&tracked_stamps)).ok()
            == Some(previous.fingerprint)
    {
        let archive = archive_path(&family, package, &previous.fingerprint);
        if archive_stamp(&archive) == Some(previous.archive) {
            lib.archive = Some(archive);
            return Ok(Step::Reused(lib));
        }
    }

    let out_dir = family.join("pending");
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("cannot create {}: {e}", out_dir.display()))?;
    let scratch = Scratch(out_dir);
    let objects: Vec<PathBuf> = sources
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let stem = s.file_stem().and_then(|s| s.to_str()).unwrap_or("source");
            scratch.0.join(format!("{i}-{}.o", file_name_safe(stem)))
        })
        .collect();
    let depfiles: Vec<_> = objects.iter().map(|file| file.with_extension("d")).collect();
    Ok(Step::Build(Box::new(Build {
        lib,
        package: package.to_string(),
        dir: dir.to_path_buf(),
        cfg,
        cc,
        pkg_cflags,
        includes,
        sources,
        objects,
        depfiles,
        base,
        family,
        scratch,
        _lock: lock,
    })))
}

/// The archive of `package` for the inputs with fingerprint `fp`.
fn archive_path(family: &Path, package: &str, fp: &Hash) -> PathBuf {
    family.join(format!("lib{}-{}.{ARCHIVE_EXT}", file_name_safe(package), ebe_cache::hex(fp)))
}

/// Compile the sources of every build, side by side. When some fail, the first failure in
/// link order and then source order is the error.
fn compile(builds: &[&Build], env: &NativeEnv) -> Result<(), String> {
    let jobs: Vec<(usize, usize)> = builds
        .iter()
        .enumerate()
        .flat_map(|(b, build)| (0..build.sources.len()).map(move |i| (b, i)))
        .collect();
    if jobs.is_empty() {
        return Ok(());
    }
    let next = AtomicUsize::new(0);
    let failures: Mutex<Vec<(usize, usize, String)>> = Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(jobs.len());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let job = next.fetch_add(1, Ordering::SeqCst);
                    let Some(&(b, i)) = jobs.get(job) else { break };
                    let build = builds[b];
                    let mut cmd = build.command(i, env);
                    let error = match cmd.output() {
                        Ok(out) if out.status.success() => continue,
                        Ok(out) => String::from_utf8_lossy(&out.stderr).trim_end().to_string(),
                        Err(e) => format!("could not run the C compiler `{}`: {e}", build.cc),
                    };
                    failures.lock().unwrap_or_else(|e| e.into_inner()).push((b, i, error));
                }
            });
        }
    });
    let mut failures = failures.into_inner().unwrap_or_else(|e| e.into_inner());
    failures.sort();
    match failures.first() {
        Some((b, i, error)) => Err(format!(
            "compiling native source `{}` of package `{}` failed:\n{error}",
            builds[*b].cfg.sources[*i],
            builds[*b].package
        )),
        None => Ok(()),
    }
}

impl Build {
    /// The command that compiles source `i`.
    fn command(&self, i: usize, env: &NativeEnv) -> Command {
        let mut cmd = Command::new(&self.cc);
        cmd.current_dir(&self.dir);
        // `-w`: warnings in third-party C are noise here; errors still show.
        cmd.args(&env.cc_target_args);
        cmd.args(["-c", "-O2", "-w"]);
        // Position-independent code is what Windows code is anyway; clang refuses the flag
        // for its Microsoft target.
        if !cfg!(windows) && !env.is_wasm {
            cmd.arg("-fPIC");
        }
        let ext = self.sources[i].extension().and_then(|e| e.to_str()).unwrap_or_default();
        let cxx = source_kind(ext) == Some("c++");
        for inc in &self.includes {
            cmd.arg("-I").arg(inc);
        }
        for def in &self.cfg.defines {
            cmd.arg(format!("-D{def}"));
        }
        cmd.args(&self.pkg_cflags);
        cmd.args(self.cfg.cflags.iter().filter(|flag| !foreign_flag(flag, cxx)));
        cmd.args(["-MD", "-MT", "ebe-native", "-MF"]).arg(&self.depfiles[i]);
        cmd.arg(&self.sources[i]).arg("-o").arg(&self.objects[i]);
        cmd
    }

    /// Archive the compiled objects and record what the archive was built from. `started`
    /// is when the compilers started: the packages were compiled side by side, so that is
    /// the time each of them took.
    fn finish(self, started: Instant, env: &NativeEnv) -> Result<NativeLib, String> {
        let Build { mut lib, package, dir, objects, depfiles, base, family, scratch, .. } = self;
        let mut headers = BTreeSet::new();
        for depfile in &depfiles {
            headers.extend(read_depfile(depfile, &dir)?);
        }
        let headers: Vec<PathBuf> = headers.into_iter().collect();
        let fingerprint = archive_fingerprint(&base, &headers)?;
        let archive = archive_path(&family, &package, &fingerprint);
        let inputs = scratch.0.join("inputs");
        let partial = scratch.0.join(format!("lib{}.{ARCHIVE_EXT}", file_name_safe(&package)));
        let mut archiver = archive_command(&partial, &objects, env)?;
        let out = archiver
            .output()
            .map_err(|e| format!("could not run `{}`: {e}", archiver.get_program().to_string_lossy()))?;
        if !out.status.success() {
            return Err(format!(
                "archiving the native library of package `{package}` failed:\n{}",
                String::from_utf8_lossy(&out.stderr).trim_end()
            ));
        }
        // The fingerprinted archive is complete before its metadata makes it eligible for reuse.
        std::fs::rename(&partial, &archive).map_err(|e| e.to_string())?;
        let stamp = archive_stamp(&archive).ok_or_else(|| format!("cannot stat archive {}", archive.display()))?;
        let bytes = postcard::to_stdvec(&ArchiveInputs { fingerprint, headers, archive: stamp })
            .map_err(|e| e.to_string())?;
        std::fs::write(&inputs, bytes).map_err(|e| format!("cannot write {}: {e}", inputs.display()))?;
        std::fs::rename(&inputs, family.join("inputs")).map_err(|e| e.to_string())?;
        if let Ok(entries) = std::fs::read_dir(&family) {
            for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
                if path != archive && path.extension().is_some_and(|ext| ext == ARCHIVE_EXT) {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
        lib.archive = Some(archive);
        lib.built = Some((objects.len(), started.elapsed()));
        Ok(lib)
    }
}

/// A scratch directory, removed when it is dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_sdk_settings_file_stands_for_the_sdk_headers() {
        if !cfg!(target_os = "macos") {
            return;
        }
        let dir = std::env::temp_dir().join(format!("ebe-sdk-test-{}", std::process::id()));
        let sdk = dir.join("Fake.sdk");
        std::fs::create_dir_all(sdk.join("usr/include")).unwrap();
        std::fs::write(sdk.join("SDKSettings.json"), "{}").unwrap();
        let inside = sdk.join("usr/include/a.h");
        let outside = dir.join("b.h");
        std::fs::write(&inside, "a").unwrap();
        std::fs::write(&outside, "b").unwrap();
        let headers = vec![inside.clone(), outside.clone()];
        let base = [7; 32];
        let first = archive_fingerprint(&base, &headers).unwrap();
        // a header of the SDK is not looked at by itself
        std::fs::remove_file(&inside).unwrap();
        std::fs::write(&inside, "changed").unwrap();
        assert_eq!(archive_fingerprint(&base, &headers).unwrap(), first);
        // a replaced SDK is
        std::fs::remove_file(sdk.join("SDKSettings.json")).unwrap();
        std::fs::write(sdk.join("SDKSettings.json"), "{\"v\": 2}").unwrap();
        let second = archive_fingerprint(&base, &headers).unwrap();
        assert_ne!(second, first);
        // and so is any other header
        std::fs::remove_file(&outside).unwrap();
        std::fs::write(&outside, "bb").unwrap();
        assert_ne!(archive_fingerprint(&base, &headers).unwrap(), second);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn long_object_lists_go_in_a_response_file_where_command_lines_are_short() {
        let objects: Vec<PathBuf> = (0..600).map(|i| PathBuf::from(format!("/project/.ebe/build/native/sdl3-deps-0123456789abcdef/pending/{i}-SDL_video.o"))).collect();
        assert!(needs_response_file(true, &objects));
        assert!(!needs_response_file(false, &objects));
        assert!(!needs_response_file(true, &objects[..3]));
    }

    #[test]
    fn a_response_file_quotes_each_path_with_forward_slashes() {
        let objects = [PathBuf::from("C:\\Users\\a b\\0-x.o"), PathBuf::from("/tmp/1-y.o")];
        assert_eq!(response_file(&objects), "\"C:/Users/a b/0-x.o\"\n\"/tmp/1-y.o\"\n");
    }
}
