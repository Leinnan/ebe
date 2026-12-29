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
use ebe_target::{Os, Target};
use serde::{Deserialize, Serialize};

mod rust;
mod shared;

pub use shared::DYLIB as SHARED_DYLIB_NAMESPACE;

pub use rust::rust_target;

/// `[native]` section in `ebe.toml`: C/C++/Objective-C sources and link dependencies.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Native {
    /// C (`.c`), C++ (`.cpp`) and, for macOS and iOS, Objective-C (`.m`) files, relative to
    /// the package directory.
    #[serde(default)]
    pub sources: Vec<String>,
    /// Header search directories, relative to the package directory.
    #[serde(default)]
    pub include: Vec<String>,
    /// Preprocessor definitions: `NAME` or `NAME=value`.
    #[serde(default)]
    pub defines: Vec<String>,
    /// Preprocessor definitions added when the named feature of this package is on.
    /// The keys are features declared in `[features]`; see [`Native::for_target`] for how
    /// the tables of the target's sections are combined.
    #[serde(default)]
    pub feature_defines: BTreeMap<String, Vec<String>>,
    /// Preprocessor definitions added when the named feature of this package is off.
    /// The counterpart of [`Native::feature_defines`] for macros that mean "disabled".
    #[serde(default)]
    pub feature_defines_off: BTreeMap<String, Vec<String>>,
    /// Extra arguments for the C compiler.
    #[serde(default)]
    pub cflags: Vec<String>,
    /// Extra C compiler arguments keyed by the exact entries in [`Native::sources`].
    /// Each list follows [`Native::cflags`] on that source's compile command.
    #[serde(default)]
    pub source_cflags: BTreeMap<String, Vec<String>>,
    /// System libraries to link (`-l`).
    #[serde(default)]
    pub libs: Vec<String>,
    /// Frameworks of macOS and iOS to link.
    #[serde(default)]
    pub frameworks: Vec<String>,
    /// Frameworks of macOS and iOS linked only when the named feature is on.
    #[serde(default)]
    pub feature_frameworks: BTreeMap<String, Vec<String>>,
    /// Extra arguments for the linker driver, such as `-Wl,..` options.
    #[serde(default)]
    pub link_args: Vec<String>,
    /// JavaScript libraries of a browser build (`emcc --js-library`), relative to the package
    /// directory: the JavaScript side of functions the package's C or Ebe code calls.
    #[serde(default)]
    pub js_libraries: Vec<String>,
    /// JavaScript put before the program's own in a browser build (`emcc --pre-js`), relative
    /// to the package directory.
    #[serde(default)]
    pub pre_js: Vec<String>,
    /// In `[native.emscripten]` of the program: build for the browser with threads, on shared
    /// memory. The page must be cross-origin isolated (`Cross-Origin-Opener-Policy` and
    /// `Cross-Origin-Embedder-Policy`).
    #[serde(default)]
    pub threads: bool,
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
    /// Java sources of an Android app, relative to the package directory: files, and
    /// directories that are taken whole. They are compiled into the app's package.
    #[serde(default)]
    pub java: Vec<String>,
    /// The Java class Android starts the app with, by its full name. A program with a
    /// package that names one is built as an app's library and not as a program.
    #[serde(default)]
    pub activity: Option<String>,
    /// The C function an iOS app starts in, in place of `main`: one that starts the
    /// application and has it call `main`. A program with a package that names one is an
    /// app; without, it is a program for the shell.
    #[serde(default)]
    pub entry: Option<String>,
    /// A property list whose entries go into the `Info.plist` of an iOS app, relative to
    /// the package directory.
    #[serde(default)]
    pub plist: Option<String>,
    /// Frameworks of an iOS app that do not come with the system (`X.xcframework`, as their
    /// makers hand them out), relative to the package directory: the one for the device or
    /// the simulator is linked, the package's own sources find its headers, and the app
    /// gets what it has to carry of them.
    #[serde(default)]
    pub xcframeworks: Vec<String>,
    /// What to tell the user when one of `xcframeworks` is not there: where it comes from.
    #[serde(default)]
    pub xcframeworks_hint: Option<String>,
    /// What only the Gradle project of an Android app builds (`ebe bundle --target android
    /// --export-project`): libraries from Maven and the Java that needs them.
    #[serde(default)]
    pub gradle: Option<Gradle>,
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
    /// macOS and iOS, which share most of their system.
    #[serde(default)]
    pub apple: Option<Box<Native>>,
    #[serde(default)]
    pub ios: Option<Box<Native>>,
    #[serde(default)]
    pub android: Option<Box<Native>>,
}

impl Native {
    /// The configuration that applies to what is built for `target`: the common part
    /// followed by the sections of the target, the more general first (`desktop`, then
    /// `apple`, then the system's own). A phone takes no desktop section and the browser
    /// only its own.
    pub fn for_target(&self, target: Target) -> Native {
        let mut out = Native {
            macos: None,
            linux: None,
            windows: None,
            desktop: None,
            emscripten: None,
            apple: None,
            ios: None,
            android: None,
            ..self.clone()
        };
        let sections: [Option<&Native>; 3] = match target.os {
            Os::Emscripten => [self.emscripten.as_deref(), None, None],
            Os::Macos => [self.desktop.as_deref(), self.apple.as_deref(), self.macos.as_deref()],
            Os::Linux => [self.desktop.as_deref(), self.linux.as_deref(), None],
            Os::Windows => [self.desktop.as_deref(), self.windows.as_deref(), None],
            Os::Ios => [self.apple.as_deref(), self.ios.as_deref(), None],
            Os::Android => [self.android.as_deref(), None, None],
        };
        let extras: Vec<&Native> = sections.into_iter().flatten().collect();
        for extra in extras {
            out.sources.extend(extra.sources.iter().cloned());
            out.include.extend(extra.include.iter().cloned());
            out.defines.extend(extra.defines.iter().cloned());
            for (feature, defines) in &extra.feature_defines {
                out.feature_defines
                    .entry(feature.clone())
                    .or_default()
                    .extend(defines.iter().cloned());
            }
            for (feature, defines) in &extra.feature_defines_off {
                out.feature_defines_off
                    .entry(feature.clone())
                    .or_default()
                    .extend(defines.iter().cloned());
            }
            out.cflags.extend(extra.cflags.iter().cloned());
            for (source, flags) in &extra.source_cflags {
                out.source_cflags.entry(source.clone()).or_default().extend(flags.iter().cloned());
            }
            out.libs.extend(extra.libs.iter().cloned());
            out.frameworks.extend(extra.frameworks.iter().cloned());
            for (feature, frameworks) in &extra.feature_frameworks {
                out.feature_frameworks
                    .entry(feature.clone())
                    .or_default()
                    .extend(frameworks.iter().cloned());
            }
            out.link_args.extend(extra.link_args.iter().cloned());
            out.js_libraries.extend(extra.js_libraries.iter().cloned());
            out.pre_js.extend(extra.pre_js.iter().cloned());
            out.pkg_config.extend(extra.pkg_config.iter().cloned());
            out.pkg_config_path.extend(extra.pkg_config_path.iter().cloned());
            if extra.pkg_config_hint.is_some() {
                out.pkg_config_hint = extra.pkg_config_hint.clone();
            }
            if extra.cargo.is_some() {
                out.cargo = extra.cargo.clone();
            }
            out.java.extend(extra.java.iter().cloned());
            if extra.activity.is_some() {
                out.activity = extra.activity.clone();
            }
            if extra.entry.is_some() {
                out.entry = extra.entry.clone();
            }
            if extra.plist.is_some() {
                out.plist = extra.plist.clone();
            }
            out.xcframeworks.extend(extra.xcframeworks.iter().cloned());
            if extra.xcframeworks_hint.is_some() {
                out.xcframeworks_hint = extra.xcframeworks_hint.clone();
            }
            if let Some(more) = &extra.gradle {
                let gradle = out.gradle.get_or_insert_with(Gradle::default);
                gradle.java.extend(more.java.iter().cloned());
                gradle.dependencies.extend(more.dependencies.iter().cloned());
                gradle.repositories.extend(more.repositories.iter().cloned());
            }
        }
        out
    }
}

/// `[native.android.gradle]`: the parts of an Android app that the Gradle project builds
/// and the package `ebe` makes itself goes without. A library from Maven brings classes,
/// resources and manifest entries of its own and of the libraries it needs in turn, which
/// is Gradle's work; the program finds out at run time whether its classes are there.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Gradle {
    /// Java sources that need the libraries, relative to the package directory: files, and
    /// directories that are taken whole.
    #[serde(default)]
    pub java: Vec<String>,
    /// Libraries from Maven, as `group:name:version`.
    #[serde(default)]
    pub dependencies: Vec<String>,
    /// Where to look for them besides Google's repository and Maven Central: the address
    /// of a repository, or a directory laid out as one, relative to the package directory.
    #[serde(default)]
    pub repositories: Vec<String>,
}

/// A framework of an `.xcframework`, as it is for one kind of device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Framework {
    /// The framework's name: what `-framework` is given.
    pub name: String,
    /// `<Name>.framework`, inside the directory of the device's kind.
    pub dir: PathBuf,
    /// A library the app carries and loads when it starts; otherwise an archive that is
    /// linked into the program.
    pub dynamic: bool,
}

/// Whether the file is a library loaded at run time, and not an archive or an object file:
/// what a framework's binary says of itself, for the first of the architectures it holds.
fn is_dynamic_library(file: &Path) -> bool {
    let Ok(bytes) = std::fs::read(file) else { return false };
    let word =
        |at: usize| bytes.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    let mut start = 0;
    // a file for several architectures begins with where each of them is
    if matches!(word(0), Some(0xcafe_babe)) {
        start = word(16).unwrap_or(0) as usize;
    } else if matches!(word(0), Some(0xcafe_babf)) {
        start = bytes
            .get(24..32)
            .map(|b| u64::from_be_bytes(b.try_into().unwrap_or_default()) as usize)
            .unwrap_or(0);
    }
    // a 64-bit Mach-O file of a little-endian machine, whose kind is its fourth word
    const DYLIB: u32 = 6;
    bytes.get(start..start + 4) == Some(&[0xcf, 0xfa, 0xed, 0xfe])
        && bytes.get(start + 12..start + 16).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            == Some(DYLIB)
}

/// The framework of the `.xcframework` at `file` (relative to the package's directory
/// `dir`) for an iPhone, or for the simulator of an Apple-silicon Mac.
pub fn xcframework(
    package: &str,
    dir: &Path,
    file: &str,
    simulator: bool,
    hint: Option<&str>,
) -> Result<Framework, String> {
    let root = dir.join(file);
    let hint = hint.map(|hint| format!("\n{hint}")).unwrap_or_default();
    let entries = std::fs::read_dir(&root).map_err(|e| {
        format!(
            "package `{package}` links the framework `{file}`, which is not at {} ({e}){hint}",
            root.display()
        )
    })?;
    let mut kinds: Vec<PathBuf> = entries
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            // `ios-arm64` for a device, `ios-arm64_x86_64-simulator` for the simulator
            let name =
                path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let Some(rest) = name.strip_prefix("ios-") else { return false };
            let (architectures, variant) = rest.split_once('-').unwrap_or((rest, ""));
            architectures.split('_').any(|a| a == "arm64")
                && variant == if simulator { "simulator" } else { "" }
        })
        .collect();
    kinds.sort();
    let what = if simulator { "the iOS simulator" } else { "iOS" };
    let Some(kind) = kinds.first() else {
        return Err(format!(
            "the framework `{file}` of package `{package}` has nothing for {what} on arm64{hint}"
        ));
    };
    let framework = std::fs::read_dir(kind)
        .ok()
        .and_then(|entries| {
            let mut found: Vec<PathBuf> = entries
                .filter_map(|entry| Some(entry.ok()?.path()))
                .filter(|path| path.extension().is_some_and(|e| e == "framework"))
                .collect();
            found.sort();
            found.into_iter().next()
        })
        .ok_or_else(|| format!("the framework `{file}` of package `{package}` holds no `.framework` for {what} in {}", kind.display()))?;
    let name = framework.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let dynamic = is_dynamic_library(&framework.join(&name));
    Ok(Framework { name, dir: framework, dynamic })
}

/// Where the libraries of Swift's runtime are for the linker: frameworks written in Swift
/// name them (`-lswiftCore`, the `swiftCompatibility` archives) and not where they are.
fn swift_library_dirs(env: &NativeEnv) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(sysroot) = &env.sysroot {
        dirs.push(sysroot.join("usr").join("lib").join("swift"));
    }
    let platform = if env.target.is_simulator() { "iphonesimulator" } else { "iphoneos" };
    let found = Command::new("/usr/bin/xcrun").args(["--find", "swiftc"]).output();
    if let Ok(found) = found
        && found.status.success()
        && let Some(toolchain) =
            Path::new(String::from_utf8_lossy(&found.stdout).trim()).ancestors().nth(2)
    {
        dirs.push(toolchain.join("lib").join("swift").join(platform));
    }
    dirs.retain(|dir| dir.is_dir());
    dirs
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
    /// Environment variables the crate reads while it is built (`env!`, `option_env!`, its
    /// build script): the archive is built anew when the value of one changes.
    #[serde(default)]
    pub env: Vec<String>,
    /// What to tell the user when `cargo` cannot be found or the build fails.
    #[serde(default)]
    pub hint: Option<String>,
}

/// Compiler and target environment supplied by the caller.
#[derive(Debug, Clone)]
pub struct NativeEnv {
    pub cc: String,
    /// What is built for.
    pub target: Target,
    /// What the compiler is told first: the target, and a phone's development kit.
    pub cc_target_args: Vec<String>,
    /// The archiver, when it is not this machine's: Emscripten's, or a development kit's.
    pub ar: Option<String>,
    /// The development kit of a phone and its version; empty for the host and the browser.
    pub kit: String,
    /// The headers and libraries of a phone's kit, for tools that are not the kit's own.
    pub sysroot: Option<PathBuf>,
    /// The oldest system of a phone the build is for: iOS's version, Android's API level.
    /// Empty for the host and the browser.
    pub minimum: String,
}

/// What the native step is doing, told to the caller while it is done: the step can take
/// minutes, and says nothing otherwise until it is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event<'a> {
    /// Another process is building the package's libraries; this one waits for it.
    Waiting {
        package: &'a str,
    },
    /// A line `cargo` wrote while building the package's Rust library.
    Cargo {
        package: &'a str,
        line: &'a str,
    },
    /// One Cargo invocation finished.
    CargoFinished {
        package: &'a str,
        elapsed: Duration,
    },
    /// The C sources of every package that has to be built are about to be compiled.
    Sources {
        total: usize,
    },
    /// A compiler was started for a source.
    Compiling {
        package: &'a str,
        source: &'a str,
    },
    /// The compiler is done with a source.
    Compiled {
        package: &'a str,
        source: &'a str,
    },
    /// The batch of C, C++, and Objective-C compilers finished.
    SourcesFinished {
        elapsed: Duration,
    },
    Archiving {
        package: &'a str,
    },
    /// The archive and its metadata were prepared.
    ArchiveFinished {
        elapsed: Duration,
    },
}

/// Who is told the events. Compilers run on several threads, which all tell it.
pub type Watcher<'a> = &'a (dyn Fn(Event<'_>) + Sync);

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
    /// Whether the package says how an app of the target's phone starts (`entry` for iOS,
    /// `activity` for Android): the program is then an app's, and not one for a shell.
    pub starts_app: bool,
    /// Whether the archives were taken from the machine-wide cache, which another project
    /// filled ([`ebe_cache::shared`]): nothing was compiled for them here.
    pub shared: bool,
    /// The name of the C archive in the machine-wide cache: what its inputs hold, wherever
    /// the package is (the shared library of a dev build is named after it).
    pub content_key: Option<Hash>,
}

impl NativeLib {
    pub fn note(&self) -> Option<String> {
        let mut notes = Vec::new();
        if let Some(time) = self.rust_built {
            notes.push(format!(
                "built Rust library `{}` in {:.1} s",
                self.package,
                time.as_secs_f64()
            ));
        }
        if let Some((files, time)) = self.built {
            let plural = if files == 1 { "" } else { "s" };
            notes.push(format!(
                "compiled native library `{}` ({files} file{plural}) in {:.1} s",
                self.package,
                time.as_secs_f64()
            ));
        }
        if self.shared {
            notes.push(format!(
                "took native library `{}` from the machine-wide cache",
                self.package
            ));
        }
        (!notes.is_empty()).then(|| notes.join("\n"))
    }
}

/// Source kinds the native builder compiles, by extension.
fn source_kind(ext: &str, target: Target) -> Option<&'static str> {
    match ext {
        "c" => Some("c"),
        "m" if target.is_apple() => Some("objective-c"),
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
fn archive_command(
    archive: &Path,
    objects: &[PathBuf],
    env: &NativeEnv,
) -> Result<Command, String> {
    // the length of a command line is this machine's, whatever is built for
    let wasm = env.target.is_wasm();
    let mut object_args: Vec<std::ffi::OsString> =
        objects.iter().map(|o| o.as_os_str().to_owned()).collect();
    if needs_response_file(cfg!(windows) || wasm, objects) {
        let rsp = archive.with_file_name("objects.rsp");
        std::fs::write(&rsp, response_file(objects))
            .map_err(|e| format!("cannot write {}: {e}", rsp.display()))?;
        let mut arg = std::ffi::OsString::from("@");
        arg.push(&rsp);
        object_args = vec![arg];
    }
    // `$AR` names this machine's archiver, not a development kit's
    if let Some(ar) = env.ar.clone().or_else(|| std::env::var("AR").ok()) {
        let mut cmd = Command::new(ar);
        cmd.arg("rcs").arg(archive).args(object_args);
        return Ok(cmd);
    }
    if env.target.is_windows() {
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
    let mut dirs: Vec<PathBuf> =
        cfg.pkg_config_path.iter().map(|d| dir.join(d)).filter(|d| d.is_dir()).collect();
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
        return Err(format!(
            "`{bad}` in `pkg_config` of package `{package}` is not a library name"
        ));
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
            None => "install their development packages (the ones that provide the `.pc` files)"
                .to_string(),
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
/// so that one package's slowest file does not hold up the next package. `build_dir` is where
/// the archives go; when it is `None`, `root/.ebe/build/native` is used. A build with other
/// features gives its own directory so that switching back reuses the earlier archives.
pub fn ensure_all(
    root: &Path,
    build_dir: Option<&Path>,
    inputs: Vec<NativePackage>,
    env: &NativeEnv,
    on: Watcher<'_>,
) -> Result<Vec<NativeLib>, String> {
    let build_dir = build_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| root.join(".ebe").join("build").join("native"));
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
        steps.push((position, prepare(&name, &dir, cfg, family, env, on)?));
    }
    steps.sort_by_key(|(position, _)| *position);
    let steps: Vec<Step> = steps.into_iter().map(|(_, step)| step).collect();

    let mut steps = steps;
    let started = Instant::now();
    let mut builds: Vec<&Build> = Vec::new();
    let mut crates: Vec<&mut CargoStep> = Vec::new();
    for step in steps.iter_mut() {
        match step {
            Step::Reused(_) => {}
            Step::Build(build) => builds.push(&**build),
            Step::Cargo(step) => crates.push(&mut **step),
        }
    }
    // cargo's builds use cores the C compilers leave idle, and the other way round: a first
    // build of wgpu takes half a minute on its own
    let compiled = std::thread::scope(|scope| {
        for step in crates {
            scope.spawn(move || {
                let CargoStep { lib, package, dir, cargo, family, result, .. } = step;
                *result = rust::ensure(package, dir, cargo, family, env, lib, on);
            });
        }
        compile(&builds, env, on)
    });
    // a C compiler's error is the build's, else the first of cargo's in link order
    let mut libs = Vec::with_capacity(steps.len());
    let mut first_error = compiled.err();
    for step in steps {
        match step {
            Step::Reused(lib) => libs.push(*lib),
            Step::Cargo(step) => match step.result {
                Ok(()) => libs.push(step.lib),
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            },
            Step::Build(build) if first_error.is_none() => {
                let archiving = Instant::now();
                let lib = build.finish(started, env, on);
                on(Event::ArchiveFinished { elapsed: archiving.elapsed() });
                libs.push(lib?);
            }
            Step::Build(_) => {}
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(libs),
    }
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
    /// What the inputs hold (see [`content_fingerprint`]): the same content with new stamps
    /// keeps the archive.
    content: Hash,
    /// What the archive's file is named after: the fingerprint it was built with.
    key: Hash,
    /// Sorted: a list decodes much faster than a set of paths.
    headers: Vec<PathBuf>,
    archive: FileStamp,
    /// The archive's name in the machine-wide cache, when the cache was on.
    shared: Option<Hash>,
}

/// Write what an archive was built from, renamed into place so that no reader sees half.
fn write_inputs(family: &Path, inputs: &ArchiveInputs) -> Result<(), String> {
    let bytes = postcard::to_stdvec(inputs).map_err(|e| e.to_string())?;
    let partial = family.join(format!("inputs.{}", std::process::id()));
    std::fs::write(&partial, bytes)
        .map_err(|e| format!("cannot write {}: {e}", partial.display()))?;
    std::fs::rename(&partial, family.join("inputs")).map_err(|e| e.to_string())
}

/// A fingerprint of what the files hold, where stamps say when and where they were written:
/// a package written out again in the same place, as installing the compiler again does to
/// its vendor packages, gets new stamps for the same bytes and keeps its archive. Only looked
/// at when the stamps differ, and when an archive is made. The headers of a platform SDK
/// stand for each other through its settings file, as in the fingerprint.
pub(crate) fn content_fingerprint<'a>(
    config: &Hash,
    files: impl IntoIterator<Item = &'a PathBuf>,
) -> Hash {
    let mut fp = Fingerprint::new("native content");
    fp.hash(config);
    let files: BTreeSet<&PathBuf> = files.into_iter().collect();
    let mut sdks: BTreeSet<&Path> = BTreeSet::new();
    let feed = |fp: &mut Fingerprint, path: &Path| {
        fp.bytes(path.as_os_str().as_encoded_bytes());
        match std::fs::read(path) {
            Ok(bytes) => fp.hash(&ebe_cache::hash(&bytes)),
            Err(_) => fp.str("missing"),
        };
    };
    for path in files {
        match sdk_of(path) {
            Some(sdk) => {
                sdks.insert(sdk);
            }
            None => feed(&mut fp, path),
        }
    }
    for sdk in sdks {
        feed(&mut fp, &sdk.join("SDKSettings.json"));
    }
    fp.finish()
}

/// What the last build of a family recorded, kept in memory while its file is unchanged:
/// a daemon checks it on every build.
fn read_inputs(path: &Path) -> Option<std::sync::Arc<ArchiveInputs>> {
    type Read = HashMap<PathBuf, (FileStamp, std::sync::Arc<ArchiveInputs>)>;
    static READ: Mutex<Option<Read>> = Mutex::new(None);
    let stamp = file_stamp(path).ok()?;
    if let Some((seen, inputs)) =
        READ.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().get(path)
        && *seen == stamp
    {
        return Some(inputs.clone());
    }
    let inputs = std::sync::Arc::new(
        postcard::from_bytes::<ArchiveInputs>(&std::fs::read(path).ok()?).ok()?,
    );
    READ.lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_default()
        .insert(path.to_path_buf(), (stamp, inputs.clone()));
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
                    stamp(&mut fp, path).map_err(|error| {
                        format!("cannot stat native input {}: {error}", path.display())
                    })?;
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
                stamp(&mut fp, path).map_err(|error| {
                    format!("cannot stat native input {}: {error}", path.display())
                })?;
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
    let rule = data
        .strip_prefix(b"ebe-native:")
        .ok_or_else(|| format!("invalid dependency rule in {}", path.display()))?;
    let mut paths = BTreeSet::new();
    let mut name = Vec::new();
    let mut bytes = rule.iter().copied().peekable();
    while let Some(byte) = bytes.next() {
        match (byte, bytes.peek().copied()) {
            (b'\\', Some(b'\n')) => {
                bytes.next();
            }
            // Windows compilers end their lines with CRLF
            (b'\\', Some(b'\r')) => {
                bytes.next();
                if bytes.peek() == Some(&b'\n') {
                    bytes.next();
                }
            }
            (b'\\', Some(next))
                if next.is_ascii_whitespace() || matches!(next, b'#' | b'\\' | b':') =>
            {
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
        "c", "cc", "cpp", "cxx", "m", "mm", "h", "hh", "hpp", "hxx", "inl", "inc", "def", "s",
        "tcc",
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
    static CACHE: std::sync::OnceLock<Mutex<HashMap<Key, Option<PathBuf>>>> =
        std::sync::OnceLock::new();
    let key: Key = (cc.to_string(), path_env.clone());
    if let Some(cached) =
        CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()).get(&key)
    {
        return cached.clone();
    }
    let found = path_env.and_then(|path| {
        // Windows finds `clang` as `clang.exe`.
        let names = [cc.to_string(), format!("{cc}{}", std::env::consts::EXE_SUFFIX)];
        std::env::split_paths(&path)
            .find_map(|dir| names.iter().map(|n| dir.join(n)).find(|file| file.is_file()))
    });
    CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, found.clone());
    found
}

pub fn file_name_safe(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect()
}

/// Where the archives of a package go: one directory for each package, and another for its
/// build for each other target (the browser, a phone), so that switching between them does
/// not compile it anew each time.
fn family_dir(build_dir: &Path, package: &str, dir: &Path, env: &NativeEnv) -> PathBuf {
    let mut identity = Fingerprint::new("native package");
    identity.str(package).bytes(dir.as_os_str().as_encoded_bytes());
    if !env.target.is_host() {
        identity.str(env.target.name());
    }
    build_dir.join(format!(
        "{}-deps-{}",
        file_name_safe(package),
        &ebe_cache::hex(&identity.finish())[..16]
    ))
}

/// Wait for and hold the lock of a family of archives. Every build of `ebe` has a daemon of
/// its own for a project, and builds for the browser run in the command line, so several
/// processes can want the same archive at once: the first builds it, the others wait and
/// reuse it.
fn lock_family(family: &Path, package: &str, on: Watcher<'_>) -> Result<File, String> {
    std::fs::create_dir_all(family)
        .map_err(|e| format!("cannot create {}: {e}", family.display()))?;
    let path = family.join(".lock");
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    match file.try_lock() {
        Ok(()) => return Ok(file),
        // another process builds the family: say so, since that can take as long as a build
        Err(std::fs::TryLockError::WouldBlock) => on(Event::Waiting { package }),
        Err(std::fs::TryLockError::Error(_)) => {}
    }
    file.lock().map_err(|e| format!("cannot lock {}: {e}", path.display()))?;
    Ok(file)
}

/// What a package needs from the native step.
enum Step {
    /// Its archive is up to date, or it has no sources.
    Reused(Box<NativeLib>),
    /// Its sources have to be compiled.
    Build(Box<Build>),
    /// It is a Rust crate and nothing else: cargo is asked for it while the C sources of the
    /// others compile.
    Cargo(Box<CargoStep>),
}

/// A package whose only native part is a Rust crate. It holds the lock of its family.
struct CargoStep {
    lib: NativeLib,
    package: String,
    dir: PathBuf,
    cargo: Cargo,
    family: PathBuf,
    result: Result<(), String>,
    _lock: File,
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
    /// What the build is configured with, apart from its files.
    config: Hash,
    /// The sources and the files of the directories they and the include directories are in.
    tracked: Vec<PathBuf>,
    family: PathBuf,
    // dropped in this order: the scratch directory is gone before the lock is let go
    scratch: Scratch,
    /// The first step of the archive's key in the machine-wide cache, when the cache is on.
    prekey: Option<Hash>,
    _lock: File,
}

/// A JavaScript file of a package (`js_libraries`, `pre_js`) as the linker of a browser
/// build is given it: a copy in the package's family, named after what the file holds. The
/// linker's arguments then change when the file does, which is what links the program anew,
/// and they do not depend on the directory the linker runs in (the project's).
fn web_file(package: &str, dir: &Path, family: &Path, file: &str) -> Result<PathBuf, String> {
    let source = dir.join(file);
    let bytes = std::fs::read(&source).map_err(|e| {
        format!(
            "cannot read the JavaScript file `{file}` of package `{package}` ({}): {e}",
            source.display()
        )
    })?;
    // the linker tells a library from a module by the extension, which is kept
    let stem = file_name_safe(
        &source.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
    );
    let extension = source
        .extension()
        .map(|e| file_name_safe(&e.to_string_lossy()))
        .unwrap_or_else(|| "js".to_string());
    let web = family.join("js");
    let copy =
        web.join(format!("{}-{stem}.{extension}", &ebe_cache::hex(&ebe_cache::hash(&bytes))[..16]));
    if !copy.is_file() {
        std::fs::create_dir_all(&web)
            .map_err(|e| format!("cannot create {}: {e}", web.display()))?;
        let partial = web.join(format!("{stem}.{}.tmp", std::process::id()));
        std::fs::write(&partial, &bytes)
            .map_err(|e| format!("cannot write {}: {e}", partial.display()))?;
        std::fs::rename(&partial, &copy)
            .map_err(|e| format!("cannot write {}: {e}", copy.display()))?;
    }
    Ok(copy)
}

/// Check the package's archive and, when it cannot be reused, get ready to build it.
fn prepare(
    package: &str,
    dir: &Path,
    mut cfg: Native,
    family: PathBuf,
    env: &NativeEnv,
    on: Watcher<'_>,
) -> Result<Step, String> {
    for source in cfg.source_cflags.keys() {
        if !cfg.sources.contains(source) {
            return Err(format!(
                "`source_cflags` of package `{package}` names `{source}`, which is not one of its `sources`"
            ));
        }
    }
    // the frameworks that do not come with the system: where the package's own sources find
    // their headers, and what the linker is told
    let mut framework_flags = Vec::new();
    if env.target.is_ios() && !cfg.xcframeworks.is_empty() {
        let mut carried = false;
        for file in &cfg.xcframeworks {
            let framework = xcframework(
                package,
                dir,
                file,
                env.target.is_simulator(),
                cfg.xcframeworks_hint.as_deref(),
            )?;
            let around =
                framework.dir.parent().unwrap_or(&framework.dir).to_string_lossy().into_owned();
            let search = format!("-F{around}");
            if !cfg.cflags.contains(&search) {
                cfg.cflags.push(search.clone());
                framework_flags.push(search);
            }
            framework_flags.push("-framework".to_string());
            framework_flags.push(framework.name.clone());
            carried |= framework.dynamic;
        }
        for dir in swift_library_dirs(env) {
            framework_flags.push(format!("-L{}", dir.display()));
        }
        // Swift's runtime is the system's, and the frameworks the app carries are beside
        // the program
        framework_flags.push("-Wl,-rpath,/usr/lib/swift".to_string());
        if carried {
            framework_flags.push("-Wl,-rpath,@executable_path/Frameworks".to_string());
        }
    }
    let mut lib = NativeLib {
        package: package.to_string(),
        libs: cfg.libs.clone(),
        frameworks: cfg.frameworks.clone(),
        starts_app: (env.target.is_ios() && cfg.entry.is_some())
            || (env.target.is_android() && cfg.activity.is_some()),
        ..NativeLib::default()
    };
    if !cfg.pkg_config.is_empty() {
        if env.target.is_mobile() {
            // it would answer with this machine's libraries
            return Err(format!(
                "package `{package}` finds libraries with `pkg_config`, which knows those of this machine and none for {}: \
                 put `pkg_config` in the section of the system that has them, such as `[native.linux]`",
                env.target.triple()
            ));
        }
        lib.link_flags = pkg_config(package, dir, &cfg, "--libs")?;
    }
    lib.link_flags.extend(cfg.link_args.iter().cloned());
    lib.link_flags.extend(framework_flags);
    if let Some(entry) = cfg.entry.as_ref().filter(|_| env.target.is_ios()) {
        // where the program starts: C names carry an underscore in a Mach-O file
        lib.link_flags.push(format!("-Wl,-e,_{entry}"));
    }
    if env.target.is_wasm() {
        for (flag, files) in [("--js-library", &cfg.js_libraries), ("--pre-js", &cfg.pre_js)] {
            for file in files {
                lib.link_flags.push(flag.to_string());
                lib.link_flags
                    .push(web_file(package, dir, &family, file)?.to_string_lossy().into_owned());
            }
        }
    }
    // the lock of the family is taken once: a second lock of the same file by this process
    // would wait for the first
    let mut lock = None;
    if let Some(cargo) = &cfg.cargo {
        if env.target.is_wasm() {
            return Err(format!(
                "package `{package}` builds a Rust library with `[native.cargo]`, which has no browser build"
            ));
        }
        let held = lock_family(&family, package, on)?;
        if cfg.sources.is_empty() {
            // built beside the C sources of the other packages (see `ensure_all`)
            return Ok(Step::Cargo(Box::new(CargoStep {
                lib,
                package: package.to_string(),
                dir: dir.to_path_buf(),
                cargo: cargo.clone(),
                family,
                result: Ok(()),
                _lock: held,
            })));
        }
        rust::ensure(package, dir, cargo, &family, env, &mut lib, on)?;
        lock = Some(held);
    }
    if cfg.sources.is_empty() {
        return Ok(Step::Reused(Box::new(lib)));
    }
    let pkg_cflags = match cfg.pkg_config.is_empty() {
        true => Vec::new(),
        false => pkg_config(package, dir, &cfg, "--cflags")?,
    };
    let mut sources = Vec::new();
    for source in &cfg.sources {
        let path = dir.join(source);
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
        if source_kind(ext, env.target).is_none() {
            let kinds =
                if env.target.is_apple() { "`.c`, `.cpp` or `.m`" } else { "`.c` or `.cpp`" };
            return Err(format!(
                "native source `{source}` of package `{package}` is not a {kinds} file"
            ));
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
    // what the build is configured with, apart from its files
    let mut fp = Fingerprint::new("native configuration");
    fp.str(&cc).str(std::env::consts::OS).str(std::env::consts::ARCH).str(env.target.name());
    if relative_file_names(env) {
        fp.str("package-relative file names");
    }
    if !env.target.is_host() && !env.target.is_wasm() {
        // the target with its oldest system, and the development kit the headers are from
        fp.str("kit").str(&env.kit);
        for arg in &env.cc_target_args {
            fp.str(arg);
        }
    }
    for var in [
        "CPATH",
        "C_INCLUDE_PATH",
        "CPLUS_INCLUDE_PATH",
        "OBJC_INCLUDE_PATH",
        "SDKROOT",
        "MACOSX_DEPLOYMENT_TARGET",
        "INCLUDE",
        "LIB",
        "VCToolsVersion",
        "WindowsSdkVersion",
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
    if !cfg.source_cflags.is_empty() {
        fp.str("source_cflags").bytes(&(cfg.source_cflags.len() as u64).to_le_bytes());
        for (source, flags) in &cfg.source_cflags {
            fp.str(source).bytes(&(flags.len() as u64).to_le_bytes());
            for flag in flags {
                fp.str(flag);
            }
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
    let config = fp.finish();
    let mut fp = Fingerprint::new("native");
    fp.hash(&config);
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
        None => lock_family(&family, package, on)?,
    };
    let tracked: Vec<PathBuf> = tracked.into_iter().collect();
    let previous = read_inputs(&family.join("inputs"));
    if let Some(previous) = previous {
        let archive = archive_path(&family, package, &previous.key);
        if archive_stamp(&archive) == Some(previous.archive)
            && let Ok(now) =
                archive_fingerprint_with(&base, &previous.headers, Some(&tracked_stamps))
        {
            if now == previous.fingerprint {
                lib.archive = Some(archive);
                lib.content_key = previous.shared;
                return Ok(Step::Reused(Box::new(lib)));
            }
            // the same bytes in files written again: remember their stamps and keep the
            // archive, under its name, so that nothing links anew either
            if content_fingerprint(&config, tracked.iter().chain(&previous.headers))
                == previous.content
            {
                write_inputs(
                    &family,
                    &ArchiveInputs {
                        fingerprint: now,
                        content: previous.content,
                        key: previous.key,
                        headers: previous.headers.clone(),
                        archive: previous.archive,
                        shared: previous.shared,
                    },
                )?;
                lib.archive = Some(archive);
                lib.content_key = previous.shared;
                return Ok(Step::Reused(Box::new(lib)));
            }
        }
    }

    // another project may have built it: the machine-wide cache, by what the files hold
    let store = ebe_cache::shared::global();
    let prekey = store.map(|_| shared::native_prekey(&config, dir, &tracked));
    if let (Some(store), Some(prekey)) = (store, prekey.as_ref()) {
        let found = |lib: &mut NativeLib| -> Result<bool, String> {
            let Some((entry, headers)) = shared::find_native(store, prekey, dir) else {
                return Ok(false);
            };
            let Ok(fingerprint) = archive_fingerprint_with(&base, &headers, Some(&tracked_stamps))
            else {
                return Ok(false);
            };
            let archive = archive_path(&family, package, &fingerprint);
            if !store.fetch_file(shared::NATIVE, &entry.key, ARCHIVE_EXT, &archive) {
                return Ok(false);
            }
            let stamp = archive_stamp(&archive)
                .ok_or_else(|| format!("cannot stat archive {}", archive.display()))?;
            let content = content_fingerprint(&config, tracked.iter().chain(&headers));
            write_inputs(
                &family,
                &ArchiveInputs {
                    fingerprint,
                    content,
                    key: fingerprint,
                    headers,
                    archive: stamp,
                    shared: Some(entry.key),
                },
            )?;
            remove_other_archives(&family, &archive);
            lib.archive = Some(archive);
            lib.shared = true;
            lib.content_key = Some(entry.key);
            Ok(true)
        };
        // When another project builds it at the same time, this one builds it too rather
        // than wait: builds hold the locks of several packages at once, in orders of their
        // own, and must never wait for each other.
        if found(&mut lib)? {
            return Ok(Step::Reused(Box::new(lib)));
        }
    }

    let out_dir = family.join("pending");
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir)
        .map_err(|e| format!("cannot create {}: {e}", out_dir.display()))?;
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
        config,
        tracked,
        family,
        scratch,
        prekey,
        _lock: lock,
    })))
}

/// Whether the compiler is told to write the package's files by their place in it: not for
/// Windows, whose compilers may not know `-ffile-prefix-map`.
fn relative_file_names(env: &NativeEnv) -> bool {
    !env.target.is_windows()
}

/// The archive of `package` for the inputs with fingerprint `fp`.
fn archive_path(family: &Path, package: &str, fp: &Hash) -> PathBuf {
    family.join(format!("lib{}-{}.{ARCHIVE_EXT}", file_name_safe(package), ebe_cache::hex(fp)))
}

/// Compile the sources of every build, side by side. When some fail, the first failure in
/// link order and then source order is the error.
fn compile(builds: &[&Build], env: &NativeEnv, on: Watcher<'_>) -> Result<(), String> {
    let jobs: Vec<(usize, usize)> = builds
        .iter()
        .enumerate()
        .flat_map(|(b, build)| (0..build.sources.len()).map(move |i| (b, i)))
        .collect();
    if jobs.is_empty() {
        return Ok(());
    }
    let started = Instant::now();
    on(Event::Sources { total: jobs.len() });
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
                    let source =
                        Event::Compiling { package: &build.package, source: &build.cfg.sources[i] };
                    on(source);
                    let mut cmd = build.command(i, env);
                    let error = match cmd.output() {
                        Ok(out) if out.status.success() => None,
                        Ok(out) => {
                            Some(String::from_utf8_lossy(&out.stderr).trim_end().to_string())
                        }
                        Err(e) => Some(format!("could not run the C compiler `{}`: {e}", build.cc)),
                    };
                    on(Event::Compiled { package: &build.package, source: &build.cfg.sources[i] });
                    if let Some(error) = error {
                        failures.lock().unwrap_or_else(|e| e.into_inner()).push((b, i, error));
                    }
                }
            });
        }
    });
    on(Event::SourcesFinished { elapsed: started.elapsed() });
    let mut failures = failures.into_inner().unwrap_or_else(|e| e.into_inner());
    failures.sort();
    match failures.first() {
        Some((b, i, error)) => Err(format!(
            "compiling native source `{}` of package `{}` failed:\n{error}",
            builds[*b].cfg.sources[*i], builds[*b].package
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
        if relative_file_names(env) {
            // Assertions in vendored code can embed `__FILE__` in the published module, and an
            // archive in the machine-wide cache must not name the checkout it was made in.
            let mut prefix = std::ffi::OsString::from("-ffile-prefix-map=");
            prefix.push(&self.dir);
            prefix.push("=.");
            cmd.arg(prefix);
        }
        // Position-independent code is what Windows code is anyway; clang refuses the flag
        // for its Microsoft target.
        if !env.target.is_windows() && !env.target.is_wasm() {
            cmd.arg("-fPIC");
        }
        let ext = self.sources[i].extension().and_then(|e| e.to_str()).unwrap_or_default();
        let cxx = source_kind(ext, env.target) == Some("c++");
        for inc in &self.includes {
            cmd.arg("-I").arg(inc);
        }
        for def in &self.cfg.defines {
            cmd.arg(format!("-D{def}"));
        }
        cmd.args(&self.pkg_cflags);
        cmd.args(self.cfg.cflags.iter().filter(|flag| !foreign_flag(flag, cxx)));
        if let Some(flags) = self.cfg.source_cflags.get(&self.cfg.sources[i]) {
            cmd.args(flags.iter().filter(|flag| !foreign_flag(flag, cxx)));
        }
        cmd.args(["-MD", "-MT", "ebe-native", "-MF"]).arg(&self.depfiles[i]);
        cmd.arg(&self.sources[i]).arg("-o").arg(&self.objects[i]);
        cmd
    }

    /// Archive the compiled objects and record what the archive was built from. `started`
    /// is when the compilers started: the packages were compiled side by side, so that is
    /// the time each of them took.
    fn finish(
        self,
        started: Instant,
        env: &NativeEnv,
        on: Watcher<'_>,
    ) -> Result<NativeLib, String> {
        let Build {
            mut lib,
            package,
            dir,
            objects,
            depfiles,
            base,
            config,
            tracked,
            family,
            scratch,
            prekey,
            ..
        } = self;
        on(Event::Archiving { package: &package });
        let mut headers = BTreeSet::new();
        for depfile in &depfiles {
            headers.extend(read_depfile(depfile, &dir)?);
        }
        let headers: Vec<PathBuf> = headers.into_iter().collect();
        let fingerprint = archive_fingerprint(&base, &headers)?;
        let archive = archive_path(&family, &package, &fingerprint);
        let partial = scratch.0.join(format!("lib{}.{ARCHIVE_EXT}", file_name_safe(&package)));
        let mut archiver = archive_command(&partial, &objects, env)?;
        let out = archiver.output().map_err(|e| {
            format!("could not run `{}`: {e}", archiver.get_program().to_string_lossy())
        })?;
        if !out.status.success() {
            return Err(format!(
                "archiving the native library of package `{package}` failed:\n{}",
                String::from_utf8_lossy(&out.stderr).trim_end()
            ));
        }
        // The fingerprinted archive is complete before its metadata makes it eligible for reuse.
        std::fs::rename(&partial, &archive).map_err(|e| e.to_string())?;
        let stamp = archive_stamp(&archive)
            .ok_or_else(|| format!("cannot stat archive {}", archive.display()))?;
        let content = content_fingerprint(&config, tracked.iter().chain(&headers));
        let mut shared_key = None;
        if let (Some(store), Some(prekey)) = (ebe_cache::shared::global(), prekey.as_ref()) {
            let checks = shared::checks(&dir, &tracked, &headers, sdk_of);
            shared_key = Some(shared::native_key(prekey, &checks));
            shared::keep_native(store, prekey, &dir, &archive, &headers, checks, ARCHIVE_EXT);
        }
        write_inputs(
            &family,
            &ArchiveInputs {
                fingerprint,
                content,
                key: fingerprint,
                headers,
                archive: stamp,
                shared: shared_key,
            },
        )?;
        remove_other_archives(&family, &archive);
        lib.archive = Some(archive);
        lib.content_key = shared_key;
        lib.built = Some((objects.len(), started.elapsed()));
        Ok(lib)
    }
}

/// Remove the family's archives other than `archive`: those of earlier inputs.
fn remove_other_archives(family: &Path, archive: &Path) {
    if let Ok(entries) = std::fs::read_dir(family) {
        for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
            if path != archive && path.extension().is_some_and(|ext| ext == ARCHIVE_EXT) {
                let _ = std::fs::remove_file(path);
            }
        }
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
    fn target_sections_add_to_feature_config() {
        let native: Native = toml::from_str(
            "[feature_defines]\na = [\"A=1\"]\n\
             [feature_defines_off]\na = [\"A_OFF=1\"]\n\
             [feature_frameworks]\na = [\"Base\"]\n\
             [linux.feature_defines]\na = [\"A2=2\"]\nb = [\"B=1\"]\n\
             [linux.feature_defines_off]\na = [\"A_OFF2=1\"]\n\
             [linux.feature_frameworks]\na = [\"Extra\"]\nb = [\"BKit\"]\n",
        )
        .unwrap();
        let linux = native.for_target(Target { os: Os::Linux, ..Target::host() });
        assert_eq!(linux.feature_defines["a"], ["A=1", "A2=2"]);
        assert_eq!(linux.feature_defines["b"], ["B=1"]);
        assert_eq!(linux.feature_defines_off["a"], ["A_OFF=1", "A_OFF2=1"]);
        assert_eq!(linux.feature_frameworks["a"], ["Base", "Extra"]);
        assert_eq!(linux.feature_frameworks["b"], ["BKit"]);
        let macos = native.for_target(Target { os: Os::Macos, ..Target::host() });
        assert_eq!(macos.feature_defines["a"], ["A=1"]);
        assert!(!macos.feature_defines.contains_key("b"));
        assert_eq!(macos.feature_defines_off["a"], ["A_OFF=1"]);
        assert_eq!(macos.feature_frameworks["a"], ["Base"]);
        assert!(!macos.feature_frameworks.contains_key("b"));
    }

    /// A build tells its caller how many sources it compiles and of each one it starts and
    /// ends; a build that reuses its archive has nothing to tell.
    #[test]
    fn a_build_tells_what_it_compiles() {
        if cfg!(windows) {
            // the compiler there is not known to be on the PATH of the tests
            return;
        }
        let root = std::env::temp_dir().join(format!("ebe-native-events-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("pkg");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("one.c"), "int one(void) { return 1; }\n").unwrap();
        std::fs::write(dir.join("two.c"), "int two(void) { return 2; }\n").unwrap();
        let env = NativeEnv {
            cc: std::env::var("CC").unwrap_or_else(|_| "cc".to_string()),
            target: Target::host(),
            cc_target_args: Vec::new(),
            ar: None,
            kit: String::new(),
            sysroot: None,
            minimum: String::new(),
        };
        let package = || NativePackage {
            package: "pkg".to_string(),
            dir: dir.clone(),
            cfg: Native {
                sources: vec!["one.c".to_string(), "two.c".to_string()],
                ..Native::default()
            },
        };
        let told: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let on = |event: Event<'_>| told.lock().unwrap().push(format!("{event:?}"));
        let libs = ensure_all(&root, None, vec![package()], &env, &on).unwrap();
        assert_eq!(libs[0].built.map(|(files, _)| files), Some(2));
        let mut events = std::mem::take(&mut *told.lock().unwrap());
        assert_eq!(events.first().map(String::as_str), Some("Sources { total: 2 }"), "{events:?}");
        assert!(events.pop().unwrap().starts_with("ArchiveFinished { elapsed: "), "{events:?}");
        assert_eq!(events.pop().as_deref(), Some("Archiving { package: \"pkg\" }"), "{events:?}");
        assert!(events.pop().unwrap().starts_with("SourcesFinished { elapsed: "), "{events:?}");
        // the two compilers run side by side, in no order
        events.sort();
        assert_eq!(
            events,
            [
                "Compiled { package: \"pkg\", source: \"one.c\" }",
                "Compiled { package: \"pkg\", source: \"two.c\" }",
                "Compiling { package: \"pkg\", source: \"one.c\" }",
                "Compiling { package: \"pkg\", source: \"two.c\" }",
                "Sources { total: 2 }",
            ]
        );
        let libs = ensure_all(&root, None, vec![package()], &env, &on).unwrap();
        assert!(libs[0].built.is_none() && libs[0].archive.is_some());
        assert!(told.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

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
    fn each_target_takes_its_own_sections() {
        let native: Native = toml::from_str(
            r#"
            sources = ["all.c"]
            [desktop]
            sources = ["desktop.c"]
            [apple]
            sources = ["apple.m"]
            frameworks = ["Foundation"]
            [macos]
            sources = ["macos.m"]
            [ios]
            sources = ["ios.m"]
            frameworks = ["UIKit"]
            entry = "start_the_app"
            plist = "ios.plist"
            xcframeworks = ["ios/Ads.xcframework"]
            xcframeworks_hint = "fetch it"
            [linux]
            sources = ["linux.c"]
            [android]
            sources = ["android.c"]
            libs = ["log"]
            java = ["java"]
            activity = "org.example.Main"
            [android.gradle]
            java = ["gradle-java"]
            dependencies = ["org.example:ads:1.0"]
            repositories = ["maven"]
            [emscripten]
            sources = ["web.c"]
            "#,
        )
        .unwrap();
        let sources = |name: &str| native.for_target(Target::parse(name).unwrap()).sources;
        assert_eq!(sources("ios"), ["all.c", "apple.m", "ios.m"]);
        assert_eq!(sources("ios-sim"), ["all.c", "apple.m", "ios.m"]);
        assert_eq!(sources("android"), ["all.c", "android.c"]);
        assert_eq!(sources("wasm32-emscripten"), ["all.c", "web.c"]);
        let mac = native.for_target(Target {
            arch: ebe_target::Arch::Aarch64,
            os: Os::Macos,
            env: ebe_target::Env::None,
        });
        assert_eq!(mac.sources, ["all.c", "desktop.c", "apple.m", "macos.m"]);
        assert_eq!(mac.frameworks, ["Foundation"]);
        assert!(
            mac.java.is_empty()
                && mac.activity.is_none()
                && mac.entry.is_none()
                && mac.plist.is_none()
        );
        assert!(mac.xcframeworks.is_empty() && mac.gradle.is_none());
        let linux = native.for_target(Target {
            arch: ebe_target::Arch::X86_64,
            os: Os::Linux,
            env: ebe_target::Env::Gnu,
        });
        assert_eq!(linux.sources, ["all.c", "desktop.c", "linux.c"]);
        let ios = native.for_target(Target::parse("ios").unwrap());
        assert_eq!(ios.frameworks, ["Foundation", "UIKit"]);
        assert!(ios.apple.is_none() && ios.ios.is_none());
        assert_eq!(
            (ios.xcframeworks, ios.xcframeworks_hint.as_deref(), ios.gradle),
            (vec!["ios/Ads.xcframework".to_string()], Some("fetch it"), None)
        );
        let android = native.for_target(Target::parse("android").unwrap());
        assert_eq!(
            (android.libs, android.java, android.activity.as_deref()),
            (vec!["log".to_string()], vec!["java".to_string()], Some("org.example.Main"))
        );
        let gradle = android.gradle.unwrap();
        assert_eq!(
            (gradle.java, gradle.dependencies, gradle.repositories),
            (
                vec!["gradle-java".to_string()],
                vec!["org.example:ads:1.0".to_string()],
                vec!["maven".to_string()]
            )
        );
        assert!(android.xcframeworks.is_empty());
    }

    #[test]
    fn a_framework_is_found_for_the_device_and_for_the_simulator() {
        let dir = std::env::temp_dir().join(format!("ebe-xcframework-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let device = dir.join("Ads.xcframework/ios-arm64/Ads.framework");
        let simulator = dir.join("Ads.xcframework/ios-arm64_x86_64-simulator/Ads.framework");
        for framework in [
            &device,
            &simulator,
            &dir.join("Ads.xcframework/ios-arm64_x86_64-maccatalyst/Ads.framework"),
        ] {
            std::fs::create_dir_all(framework).unwrap();
        }
        // an archive for the device, a library that is loaded for the simulator
        std::fs::write(device.join("Ads"), b"!<arch>\n").unwrap();
        let mut dylib = vec![0xcf, 0xfa, 0xed, 0xfe, 0, 0, 0, 0, 0, 0, 0, 0];
        dylib.extend(6u32.to_le_bytes());
        let mut fat = Vec::new();
        for word in [0xcafe_babeu32, 1, 0, 0, 32, dylib.len() as u32, 0, 0] {
            fat.extend(word.to_be_bytes());
        }
        fat.extend(&dylib);
        std::fs::write(simulator.join("Ads"), &fat).unwrap();

        let found = xcframework("ads", &dir, "Ads.xcframework", false, None).unwrap();
        assert_eq!(found, Framework { name: "Ads".into(), dir: device, dynamic: false });
        let found = xcframework("ads", &dir, "Ads.xcframework", true, None).unwrap();
        assert_eq!(found, Framework { name: "Ads".into(), dir: simulator, dynamic: true });
        let missing = xcframework("ads", &dir, "Other.xcframework", true, Some("run `just fetch`"))
            .unwrap_err();
        assert!(
            missing.contains("`Other.xcframework`") && missing.ends_with("run `just fetch`"),
            "{missing}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn long_object_lists_go_in_a_response_file_where_command_lines_are_short() {
        let objects: Vec<PathBuf> = (0..600)
            .map(|i| {
                PathBuf::from(format!(
                    "/project/.ebe/build/native/sdl3-deps-0123456789abcdef/pending/{i}-SDL_video.o"
                ))
            })
            .collect();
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
