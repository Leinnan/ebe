//! `[native.cargo]`: a Rust crate built with `cargo` as a static archive.
//!
//! The archive is built for the target with `cargo rustc --crate-type staticlib --target`, in
//! a target directory of the package's family (or `$EBE_CARGO_TARGET_DIR`, which several
//! projects can share). For a phone cargo is told where the development kit's tools are (see
//! [`kit_variables`]), and the toolchain must have the target's standard library
//! (`rustup target add`). `rustc` reports the system libraries a static Rust library needs
//! (`--print native-static-libs`); they are kept with the archive, which is copied to a path
//! named after the fingerprint of its inputs so that a rebuilt archive is a new link input.
//!
//! Every such archive carries Rust's standard library, and a program may link several of
//! them. That works because one toolchain builds them all, so the standard library's objects
//! are the same files in each archive and the linker takes every one of them once, from the
//! first archive that has it. Link-time optimization would merge a crate and the parts of
//! the standard library it uses into objects of its own, which then define the same symbols
//! twice; so the crates are built without it, whatever their profiles ask for.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use ebe_cache::{FileStamp, Fingerprint, Hash};
use serde::{Deserialize, Serialize};

use ebe_target::Target;

use crate::{
    ARCHIVE_EXT, Cargo, Event, NativeEnv, NativeLib, Watcher, archive_stamp, file_name_safe,
    shell_words, stamp,
};

/// What the Rust archive of a family was built from, and what it needs at link time.
#[derive(Clone, Serialize, Deserialize)]
struct RustInputs {
    fingerprint: Hash,
    /// What the crate's files hold (see [`crate::content_fingerprint`]).
    content: Hash,
    /// What the archive's file is named after: the fingerprint it was built with.
    key: Hash,
    archive: FileStamp,
    libs: Vec<String>,
    frameworks: Vec<String>,
    flags: Vec<String>,
}

fn read_rust_inputs(path: &Path) -> Option<std::sync::Arc<RustInputs>> {
    type Cache = HashMap<PathBuf, (FileStamp, std::sync::Arc<RustInputs>)>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let stamp = ebe_cache::file_stamp(path).ok()?;
    let cache = CACHE.get_or_init(Default::default);
    if let Some((seen, inputs)) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(path)
        && *seen == stamp
    {
        return Some(inputs.clone());
    }
    let inputs =
        std::sync::Arc::new(postcard::from_bytes::<RustInputs>(&std::fs::read(path).ok()?).ok()?);
    cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(path.to_path_buf(), (stamp, inputs.clone()));
    Some(inputs)
}

fn write_rust_inputs(rust_dir: &Path, inputs: &RustInputs) -> Result<(), String> {
    let bytes = postcard::to_stdvec(inputs).map_err(|e| e.to_string())?;
    let pending = rust_dir.join(format!("inputs.{}", std::process::id()));
    std::fs::write(&pending, bytes)
        .map_err(|e| format!("cannot write {}: {e}", pending.display()))?;
    std::fs::rename(&pending, rust_dir.join("inputs")).map_err(|e| e.to_string())
}

/// The system libraries `rustc` says a static Rust library needs, sorted for the linker.
#[derive(Debug, Default, PartialEq, Eq)]
struct LinkNeeds {
    libs: Vec<String>,
    frameworks: Vec<String>,
    flags: Vec<String>,
}

/// Build (or reuse) the Rust archive of `package` and add it, with the libraries it needs,
/// to `lib`. The caller holds the lock of `family`.
pub(crate) fn ensure(
    package: &str,
    dir: &Path,
    cargo: &Cargo,
    family: &Path,
    env: &NativeEnv,
    lib: &mut NativeLib,
    on: Watcher<'_>,
) -> Result<(), String> {
    let manifest = dir.join(&cargo.manifest);
    if !manifest.is_file() {
        return Err(format!(
            "the Cargo manifest `{}` of package `{package}` does not exist",
            cargo.manifest
        ));
    }
    if cargo.lib.is_empty() || !cargo.lib.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(format!(
            "`{}` in `[native.cargo]` of package `{package}` is not a Rust library name",
            cargo.lib
        ));
    }
    let crate_dir = manifest.parent().unwrap_or(dir).to_path_buf();
    if !crate_dir.join("Cargo.lock").is_file() {
        return Err(format!(
            "the Rust crate `{}` of package `{package}` has no `Cargo.lock` next to its manifest; it is built with `--locked`",
            cargo.manifest
        ));
    }
    // Rust's standard library for the browser is built without shared memory
    if env.target.is_wasm() && env.target.has_threads() {
        return Err(format!(
            "package `{package}` builds a Rust library, which a browser build with threads cannot link: \
             remove `threads = true` from `[native.emscripten]`"
        ));
    }
    let hint =
        cargo.hint.clone().unwrap_or_else(|| "install Rust from https://rustup.rs".to_string());
    let Some(triple) = rust_triple(env.target) else {
        return Err(format!(
            "package `{package}` builds a Rust library, which is not supported on this system"
        ));
    };
    let Some((program, from_home)) = find_cargo() else {
        return Err(format!(
            "package `{package}` builds a Rust library, but `cargo` was not found on the PATH or in ~/.cargo/bin; {hint}\n\
             (builds run in the workspace daemon, which keeps the PATH it was started with: run `ebe daemon stop` \
             after installing Rust)"
        ));
    };
    let toolchain = toolchain(&program);

    // "no lto": archives made before link-time optimization was turned off are not reused
    let mut fp = Fingerprint::new("native cargo, no lto");
    fp.str(&cargo.manifest).str(&cargo.lib).str(triple).str(&toolchain);
    fp.bytes(&(cargo.features.len() as u64).to_le_bytes());
    for feature in &cargo.features {
        fp.str(feature);
    }
    for var in [
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "MACOSX_DEPLOYMENT_TARGET",
        "CARGO_PROFILE_RELEASE_DEBUG",
    ] {
        fp.str(var);
        if let Some(value) = std::env::var_os(var) {
            fp.bytes(value.as_encoded_bytes());
        }
    }
    // what the crate itself reads while it is built: a mark for "not set", so that an
    // empty value is another build than none
    for var in &cargo.env {
        fp.str(var);
        match std::env::var_os(var) {
            Some(value) => fp.bytes(&[1]).bytes(value.as_encoded_bytes()),
            None => fp.bytes(&[0]),
        };
    }
    let kit = kit_variables(env, triple);
    if !env.target.is_host() {
        // a new kit, or an older system to run on, builds the archive anew
        fp.str("kit").str(&env.kit);
        for (name, value) in &kit {
            fp.str(name).bytes(value.as_encoded_bytes());
        }
    }
    let config = fp.finish();
    let mut fp = Fingerprint::new("native cargo files");
    fp.hash(&config);
    let mut files = Vec::new();
    crate_files(&crate_dir, &mut files);
    for path in &files {
        stamp(&mut fp, path).map_err(|e| format!("cannot stat {}: {e}", path.display()))?;
    }
    let fingerprint = fp.finish();

    let rust_dir = family.join("rust");
    let metadata = rust_dir.join("inputs");
    let archive_of = |key: &Hash| {
        rust_dir.join(format!(
            "lib{}-rust-{}.{ARCHIVE_EXT}",
            file_name_safe(package),
            &ebe_cache::hex(key)[..16]
        ))
    };
    if let Some(previous) = read_rust_inputs(&metadata)
        && archive_stamp(&archive_of(&previous.key)) == Some(previous.archive)
    {
        // the same bytes in files written again (the compiler installed again with its
        // vendor packages): the archive is kept, and cargo is not even asked
        let same = previous.fingerprint == fingerprint
            || crate::content_fingerprint(&config, &files) == previous.content;
        if same {
            if previous.fingerprint != fingerprint {
                write_rust_inputs(&rust_dir, &RustInputs { fingerprint, ..(*previous).clone() })?;
            }
            add(
                lib,
                archive_of(&previous.key),
                LinkNeeds {
                    libs: previous.libs.clone(),
                    frameworks: previous.frameworks.clone(),
                    flags: previous.flags.clone(),
                },
            );
            return Ok(());
        }
    }
    let archive = archive_of(&fingerprint);
    // another project may have built it: the machine-wide cache, by what the files hold
    let store = ebe_cache::shared::global();
    let shared_key = store.map(|_| crate::shared::cargo_key(&config, &crate_dir, &files));
    if let (Some(store), Some(key)) = (store, shared_key.as_ref())
        && let Some(bytes) = store.get(crate::shared::CARGO, key)
        && let Ok(entry) = postcard::from_bytes::<crate::shared::CargoEntry>(&bytes)
        && store.fetch_file(crate::shared::CARGO, key, ARCHIVE_EXT, &archive)
        && let Some(stamp) = archive_stamp(&archive)
    {
        remove_other_archives(&rust_dir, &archive);
        let inputs = RustInputs {
            fingerprint,
            content: crate::content_fingerprint(&config, &files),
            key: fingerprint,
            archive: stamp,
            libs: entry.libs.clone(),
            frameworks: entry.frameworks.clone(),
            flags: entry.flags.clone(),
        };
        write_rust_inputs(&rust_dir, &inputs)?;
        add(
            lib,
            archive,
            LinkNeeds { libs: entry.libs, frameworks: entry.frameworks, flags: entry.flags },
        );
        lib.shared = true;
        return Ok(());
    }

    if !env.target.is_host() && target_installed(&program, &crate_dir, triple) == Some(false) {
        return Err(format!(
            "package `{package}` builds a Rust library, and the Rust toolchain has no standard library for {}: \
             run `rustup target add {triple}`",
            env.target.name()
        ));
    }
    let started = Instant::now();
    let target_dir = match std::env::var_os("EBE_CARGO_TARGET_DIR") {
        Some(shared) if !shared.is_empty() => PathBuf::from(shared),
        _ => family.join("cargo-target"),
    };
    let built = target_dir.join(triple).join("release").join(archive_name(&cargo.lib, env.target));
    let run = || -> Result<String, String> {
        let mut command = Command::new(&program);
        command
            .arg("rustc")
            .arg("--manifest-path")
            .arg(&manifest)
            .args([
                "--lib",
                "--release",
                "--locked",
                "--crate-type",
                "staticlib",
                "--target",
                triple,
            ])
            .arg("--target-dir")
            .arg(&target_dir);
        if !cargo.features.is_empty() {
            command.arg("--features").arg(cargo.features.join(","));
        }
        command.args(["--", "--print", "native-static-libs"]);
        command
            .env("CARGO_TERM_COLOR", "never")
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("CARGO_BUILD_TARGET");
        // see the top of this file: two archives made with link-time optimization cannot be
        // linked into one program
        command.env("CARGO_PROFILE_RELEASE_LTO", "false");
        for (name, value) in &kit {
            command.env(name, value);
        }
        // What cargo tells the crates it builds, when ebe itself runs under cargo (its tests
        // do): build scripts that read these say so, and cargo compares them with its own
        // environment, so a value from outside builds those crates anew.
        for (name, _) in std::env::vars_os() {
            if is_crate_variable(&name.to_string_lossy()) {
                command.env_remove(&name);
            }
        }
        // cargo found outside the `PATH` (in ~/.cargo/bin) finds `rustc` next to itself. The
        // `PATH` is left alone otherwise: build scripts that watch it would run again.
        if from_home && let Some(bin) = program.parent() {
            let mut path = vec![bin.to_path_buf()];
            if let Some(existing) = std::env::var_os("PATH") {
                path.extend(std::env::split_paths(&existing));
            }
            if let Ok(joined) = std::env::join_paths(path) {
                command.env("PATH", joined);
            }
        }
        // What cargo says is read as it says it: a first build of a crate with many
        // dependencies takes minutes, and each line is the news there is of it.
        let failed = |e: std::io::Error| {
            format!(
                "package `{package}` builds a Rust library, but `{}` could not be run: {e}; {hint}",
                program.display()
            )
        };
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        let started = Instant::now();
        let mut child = command.spawn().map_err(failed)?;
        let mut stderr = String::new();
        if let Some(pipe) = child.stderr.take() {
            for line in BufReader::new(pipe).split(b'\n') {
                let Ok(line) = line else { break };
                let line = String::from_utf8_lossy(&line);
                let said = line.trim();
                if !said.is_empty() {
                    on(Event::Cargo { package, line: said });
                }
                stderr.push_str(&line);
                stderr.push('\n');
            }
        }
        let status = child.wait();
        on(Event::CargoFinished { package, elapsed: started.elapsed() });
        let status = status.map_err(failed)?;
        if !status.success() {
            let lines: Vec<&str> = stderr.lines().collect();
            let tail = lines[lines.len().saturating_sub(40)..].join("\n");
            return Err(format!(
                "building the Rust library of package `{package}` with cargo failed:\n{tail}\n{hint}"
            ));
        }
        Ok(stderr)
    };
    let reported = |stderr: &str| {
        stderr.lines().find_map(|line| {
            line.split_once("native-static-libs:").map(|(_, libs)| libs.trim().to_string())
        })
    };
    // `rustc` reports the libraries when it makes the archive, and cargo says nothing of a
    // crate it finds up to date; so what it reported is kept next to the archive, for the
    // archive it was reported for. (Another project may have built it in a shared target
    // directory.)
    let report = built.with_extension("ebe-libs");
    let mut libs = reported(&run()?).or_else(|| {
        let text = std::fs::read_to_string(&report).ok()?;
        let (stamp, libs) = text.split_once('\n')?;
        (Some(stamp) == built_stamp(&built).as_deref()).then(|| libs.to_string())
    });
    if libs.is_none() {
        // without its output cargo runs `rustc` for the crate again
        let _ = std::fs::remove_file(&built);
        libs = reported(&run()?);
    }
    let Some(libs) = libs else {
        return Err(format!(
            "cargo built the Rust library of package `{package}` but `rustc` did not report the system libraries it needs"
        ));
    };
    if !built.is_file() {
        // another build that shares the target directory took the archive away to hear
        // its libraries again (above), between this one's cargo and here: cargo puts it back
        run()?;
    }
    let archiving = Instant::now();
    if let Some(stamp) = built_stamp(&built) {
        // whole or not at all, and only when it says something new: builds that share the
        // target directory read it while others write it, and one that read half of it
        // would take the archive away
        let text = format!("{stamp}\n{libs}");
        if std::fs::read_to_string(&report).ok().as_deref() != Some(text.as_str()) {
            let partial = report.with_extension(format!("ebe-libs.{}", std::process::id()));
            if std::fs::write(&partial, &text).is_ok()
                && std::fs::rename(&partial, &report).is_err()
            {
                let _ = std::fs::remove_file(&partial);
            }
        }
    }
    let needs = parse_link_needs(&libs);
    if !built.is_file() {
        return Err(format!("cargo did not make {} for package `{package}`", built.display()));
    }
    std::fs::create_dir_all(&rust_dir)
        .map_err(|e| format!("cannot create {}: {e}", rust_dir.display()))?;
    let partial = rust_dir.join(format!("partial.{ARCHIVE_EXT}"));
    std::fs::copy(&built, &partial).map_err(|e| format!("cannot copy {}: {e}", built.display()))?;
    std::fs::rename(&partial, &archive).map_err(|e| e.to_string())?;
    remove_other_archives(&rust_dir, &archive);
    if let (Some(store), Some(key)) = (store, shared_key.as_ref())
        && store.store_file(crate::shared::CARGO, key, ARCHIVE_EXT, &archive).is_ok()
    {
        let entry = crate::shared::CargoEntry {
            libs: needs.libs.clone(),
            frameworks: needs.frameworks.clone(),
            flags: needs.flags.clone(),
        };
        if let Ok(bytes) = postcard::to_stdvec(&entry) {
            let _ = store.put_now(crate::shared::CARGO, key, &bytes);
        }
    }
    let archive_stamp = archive_stamp(&archive)
        .ok_or_else(|| format!("cannot stat archive {}", archive.display()))?;
    let inputs = RustInputs {
        fingerprint,
        content: crate::content_fingerprint(&config, &files),
        key: fingerprint,
        archive: archive_stamp,
        libs: needs.libs.clone(),
        frameworks: needs.frameworks.clone(),
        flags: needs.flags.clone(),
    };
    write_rust_inputs(&rust_dir, &inputs)?;
    add(lib, archive, needs);
    on(Event::ArchiveFinished { elapsed: archiving.elapsed() });
    lib.rust_built = Some(started.elapsed());
    Ok(())
}

/// Remove the Rust archives of `dir` other than `archive`: those of earlier inputs.
fn remove_other_archives(dir: &Path, archive: &Path) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
            if path != archive && path.extension().is_some_and(|ext| ext == ARCHIVE_EXT) {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

fn add(lib: &mut NativeLib, archive: PathBuf, needs: LinkNeeds) {
    lib.rust_archive = Some(archive);
    for name in needs.libs {
        if !lib.libs.contains(&name) {
            lib.libs.push(name);
        }
    }
    for name in needs.frameworks {
        if !lib.frameworks.contains(&name) {
            lib.frameworks.push(name);
        }
    }
    lib.link_flags.extend(needs.flags);
}

/// The size and time of change of the archive cargo made, which tell one build from another.
fn built_stamp(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(format!("{} {}", meta.len(), modified.as_nanos()))
}

/// Whether cargo sets `name` for the crates and build scripts it runs (`CARGO_PKG_NAME`,
/// `OUT_DIR`, ...), rather than reading it as configuration.
fn is_crate_variable(name: &str) -> bool {
    const PREFIXES: [&str; 5] =
        ["CARGO_PKG_", "CARGO_MANIFEST_", "CARGO_CFG_", "CARGO_BIN_EXE_", "DEP_"];
    const NAMES: [&str; 7] = [
        "CARGO_CRATE_NAME",
        "CARGO_BIN_NAME",
        "CARGO_PRIMARY_PACKAGE",
        "CARGO_TARGET_TMPDIR",
        "CARGO_RUSTC_CURRENT_DIR",
        "OUT_DIR",
        "CARGO_MAKEFLAGS",
    ];
    PREFIXES.iter().any(|prefix| name.starts_with(prefix)) || NAMES.contains(&name)
}

/// The file cargo makes for a static library of `target`.
fn archive_name(lib: &str, target: Target) -> String {
    if target.is_windows() { format!("{lib}.lib") } else { format!("lib{lib}.a") }
}

/// The Rust target of what is built: the host's own, or the phone's.
fn rust_triple(target: Target) -> Option<&'static str> {
    if target.is_host() { host_triple() } else { Some(target.rust_triple()) }
}

/// What cargo, and the build scripts of the crates it builds, are told of a phone's
/// development kit. Nothing for the host.
///
/// * iOS: the oldest system to run on. `rustc` and the `cc` crate find Xcode's SDK by
///   themselves.
/// * Android: the NDK's C compiler and archiver for the target, as the `cc` crate reads
///   them (`CC_<triple>`, `CFLAGS_<triple>`, ...), its driver as cargo's linker, and for
///   `bindgen`, which reads headers with a libclang that is not the NDK's, where the NDK's
///   headers are.
fn kit_variables(env: &NativeEnv, triple: &str) -> Vec<(String, std::ffi::OsString)> {
    let mut variables: Vec<(String, std::ffi::OsString)> = Vec::new();
    if env.target.is_ios() {
        if !env.minimum.is_empty() {
            variables.push(("IPHONEOS_DEPLOYMENT_TARGET".to_string(), env.minimum.clone().into()));
        }
    } else if env.target.is_android() {
        let name = triple.replace('-', "_");
        let flags = env.cc_target_args.join(" ");
        let cc = Path::new(&env.cc);
        variables.push((format!("CC_{name}"), cc.into()));
        variables.push((format!("CFLAGS_{name}"), flags.clone().into()));
        let cxx = cc.with_file_name(format!("clang++{}", std::env::consts::EXE_SUFFIX));
        if cxx.is_file() {
            variables.push((format!("CXX_{name}"), cxx.into()));
            variables.push((format!("CXXFLAGS_{name}"), flags.into()));
        }
        if let Some(ar) = &env.ar {
            variables.push((format!("AR_{name}"), ar.into()));
        }
        // the NDK has a driver of each target and API level by name: `aarch64-linux-android28-clang`
        let driver =
            env.cc_target_args.iter().find_map(|arg| arg.strip_prefix("--target=")).map(|target| {
                cc.with_file_name(format!(
                    "{target}-clang{}",
                    if cfg!(windows) { ".cmd" } else { "" }
                ))
            });
        if let Some(driver) = driver.filter(|driver| driver.is_file()) {
            variables.push((
                format!("CARGO_TARGET_{}_LINKER", name.to_ascii_uppercase()),
                driver.into(),
            ));
        }
        if let Some(sysroot) = &env.sysroot {
            // bindgen splits the value as a shell does
            let sysroot = sysroot.to_string_lossy().replace('\\', "/");
            let arg = if sysroot.contains(' ') {
                format!("\"--sysroot={sysroot}\"")
            } else {
                format!("--sysroot={sysroot}")
            };
            variables.push((format!("BINDGEN_EXTRA_CLANG_ARGS_{name}"), arg.into()));
        }
    }
    variables
}

/// `rustc` of the toolchain `cargo` belongs to: `$RUSTC`, or the one next to it, or the
/// one on the `PATH`.
fn rustc_of(cargo: &Path) -> PathBuf {
    std::env::var_os("RUSTC").filter(|rustc| !rustc.is_empty()).map(PathBuf::from).unwrap_or_else(
        || {
            let sibling = cargo.with_file_name(format!("rustc{}", std::env::consts::EXE_SUFFIX));
            if sibling.is_file() { sibling } else { PathBuf::from("rustc") }
        },
    )
}

/// Whether the toolchain that builds the crate in `crate_dir` has the standard library of
/// `triple`; `None` when `rustc` did not say. Asked in the crate's directory, where rustup
/// reads which toolchain the crate wants. A "yes" is remembered; a "no" is asked again, as
/// the answer to it is to install the target.
fn target_installed(cargo: &Path, crate_dir: &Path, triple: &str) -> Option<bool> {
    static HAS: OnceLock<Mutex<Vec<(PathBuf, PathBuf, String)>>> = OnceLock::new();
    let key = (cargo.to_path_buf(), crate_dir.to_path_buf(), triple.to_string());
    let has = HAS.get_or_init(Default::default);
    if has.lock().unwrap_or_else(|e| e.into_inner()).contains(&key) {
        return Some(true);
    }
    let out = Command::new(rustc_of(cargo))
        .args(["--print", "target-libdir", "--target", triple])
        .current_dir(crate_dir)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let libdir = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    if libdir.as_os_str().is_empty() {
        return None;
    }
    let installed = libdir.is_dir();
    if installed {
        has.lock().unwrap_or_else(|e| e.into_inner()).push(key);
    }
    Some(installed)
}

/// Whether the Rust toolchain on this machine has the standard library of `target`, for
/// `ebe doctor`: its triple and the answer, or `None` when there is no cargo to ask.
pub fn rust_target(target: Target) -> Option<(&'static str, Option<bool>)> {
    let triple = rust_triple(target)?;
    let (cargo, _) = find_cargo()?;
    let here = std::env::current_dir().ok()?;
    Some((triple, target_installed(&cargo, &here, triple)))
}

/// The Rust target of the host, which is what Ebe builds for on the desktop.
fn host_triple() -> Option<&'static str> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("macos", "x86_64") => "x86_64-apple-darwin",
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
        ("linux", "aarch64") => "aarch64-unknown-linux-gnu",
        // Ebe links with clang for the Microsoft target
        ("windows", "x86_64") => "x86_64-pc-windows-msvc",
        ("windows", "aarch64") => "aarch64-pc-windows-msvc",
        _ => return None,
    })
}

/// `$CARGO`, or `cargo` on the `PATH`, or the one rustup installs in `~/.cargo/bin`; and
/// whether it was the last, which is not on the `PATH`. Cached per `(CARGO, PATH)`.
fn find_cargo() -> Option<(PathBuf, bool)> {
    let cargo_env = std::env::var_os("CARGO").filter(|c| !c.is_empty());
    let path_env = std::env::var_os("PATH");
    type Key = (Option<std::ffi::OsString>, Option<std::ffi::OsString>);
    type Found = Option<(PathBuf, bool)>;
    static CACHE: OnceLock<Mutex<HashMap<Key, Found>>> = OnceLock::new();
    let key: Key = (cargo_env.clone(), path_env.clone());
    let cache = CACHE.get_or_init(Default::default);
    if let Some(cached) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return cached.clone();
    }
    let found = if let Some(cargo) = cargo_env {
        Some((PathBuf::from(cargo), false))
    } else {
        let name = format!("cargo{}", std::env::consts::EXE_SUFFIX);
        if let Some(path) = path_env
            && let Some(found) =
                std::env::split_paths(&path).map(|dir| dir.join(&name)).find(|file| file.is_file())
        {
            Some((found, false))
        } else {
            let home = std::env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| {
                std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                    .map(|h| PathBuf::from(h).join(".cargo"))
            });
            home.map(|h| (h.join("bin").join(name), true)).filter(|(file, _)| file.is_file())
        }
    };
    cache.lock().unwrap_or_else(|e| e.into_inner()).insert(key, found.clone());
    found
}

/// What `rustc -vV` says, for the fingerprint: a new toolchain builds the archive anew. It is
/// asked once per process, which is a daemon that lives across builds.
fn toolchain(cargo: &Path) -> String {
    static SEEN: OnceLock<Mutex<HashMap<PathBuf, String>>> = OnceLock::new();
    let seen = SEEN.get_or_init(Default::default);
    if let Some(known) = seen.lock().unwrap_or_else(|e| e.into_inner()).get(cargo) {
        return known.clone();
    }
    let version = Command::new(rustc_of(cargo))
        .arg("-vV")
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
        .unwrap_or_default();
    seen.lock().unwrap_or_else(|e| e.into_inner()).insert(cargo.to_path_buf(), version.clone());
    version
}

/// The files of a crate: everything but build output and hidden directories.
fn crate_files(dir: &Path, out: &mut Vec<PathBuf>) {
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
            if is_dir && name.to_str().is_some_and(|n| n.starts_with('.') || n == "target") {
                return None;
            }
            Some((e.path(), is_dir))
        })
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (path, is_dir) in entries {
        if is_dir {
            crate_files(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// Read what follows `native-static-libs:`: `-lfoo` and `-framework Foo` from Unix linkers,
/// `foo.lib` from Microsoft's (whose `/defaultlib:` options clang supplies by itself).
fn parse_link_needs(text: &str) -> LinkNeeds {
    let mut needs = LinkNeeds::default();
    let mut words = shell_words(text).into_iter();
    while let Some(word) = words.next() {
        if word == "-framework" {
            if let Some(name) = words.next()
                && !needs.frameworks.contains(&name)
            {
                needs.frameworks.push(name);
            }
        } else if let Some(name) = word.strip_prefix("-l") {
            let name = name.to_string();
            if !name.is_empty() && !needs.libs.contains(&name) {
                needs.libs.push(name);
            }
        } else if let Some(name) = word.strip_suffix(".lib").filter(|n| !n.contains(['/', '\\'])) {
            let name = name.to_string();
            if !needs.libs.contains(&name) {
                needs.libs.push(name);
            }
        } else if word.starts_with('/') {
            // `/defaultlib:msvcrt`
        } else {
            needs.flags.push(word);
        }
    }
    needs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_needs_of_unix_and_windows_libraries() {
        let mac = parse_link_needs(
            " -framework CoreFoundation -framework Security -liconv -lSystem -lc -lm -lc",
        );
        assert_eq!(mac.frameworks, ["CoreFoundation", "Security"]);
        assert_eq!(mac.libs, ["iconv", "System", "c", "m"]);
        assert!(mac.flags.is_empty());
        let windows = parse_link_needs(
            " kernel32.lib advapi32.lib ntdll.lib userenv.lib ws2_32.lib dbghelp.lib /defaultlib:msvcrt",
        );
        assert_eq!(windows.libs, ["kernel32", "advapi32", "ntdll", "userenv", "ws2_32", "dbghelp"]);
        assert!(windows.flags.is_empty());
    }

    #[test]
    fn what_cargo_tells_a_crate_is_not_passed_on() {
        for name in [
            "CARGO_PKG_NAME",
            "CARGO_MANIFEST_DIR",
            "CARGO_MANIFEST_PATH",
            "OUT_DIR",
            "CARGO_CFG_TARGET_OS",
            "CARGO_CRATE_NAME",
        ] {
            assert!(is_crate_variable(name), "{name}");
        }
        for name in [
            "CARGO_HOME",
            "CARGO_TARGET_DIR",
            "CARGO_PROFILE_RELEASE_LTO",
            "CARGO_NET_OFFLINE",
            "PATH",
            "RUSTFLAGS",
        ] {
            assert!(!is_crate_variable(name), "{name}");
        }
    }

    fn env_of(target: Target) -> NativeEnv {
        NativeEnv {
            cc: "/ndk/bin/clang".to_string(),
            target,
            cc_target_args: vec!["--target=aarch64-linux-android28".to_string()],
            ar: Some("/ndk/bin/llvm-ar".to_string()),
            kit: "NDK 29".to_string(),
            sysroot: Some(PathBuf::from("/ndk/sys root")),
            minimum: "28".to_string(),
        }
    }

    #[test]
    fn cargo_is_told_of_a_phones_kit_and_of_nothing_for_the_host() {
        assert!(kit_variables(&env_of(Target::host()), "aarch64-apple-darwin").is_empty());

        let android = kit_variables(&env_of(Target::ANDROID), "aarch64-linux-android");
        let value = |name: &str| {
            android
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        assert_eq!(value("CC_aarch64_linux_android"), "/ndk/bin/clang");
        assert_eq!(value("CFLAGS_aarch64_linux_android"), "--target=aarch64-linux-android28");
        assert_eq!(value("AR_aarch64_linux_android"), "/ndk/bin/llvm-ar");
        // a path with a space is one word to bindgen
        assert_eq!(
            value("BINDGEN_EXTRA_CLANG_ARGS_aarch64_linux_android"),
            "\"--sysroot=/ndk/sys root\""
        );
        // the driver and the C++ compiler are named when the kit has them, and this one is not there
        assert_eq!(value("CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER"), "");
        assert_eq!(value("CXX_aarch64_linux_android"), "");

        let mut ios = env_of(Target::IOS_SIMULATOR);
        ios.minimum = "16.0".to_string();
        let ios = kit_variables(&ios, "aarch64-apple-ios-sim");
        assert_eq!(
            ios,
            vec![("IPHONEOS_DEPLOYMENT_TARGET".to_string(), std::ffi::OsString::from("16.0"))]
        );
    }

    #[test]
    fn a_phone_is_built_for_its_own_rust_target() {
        assert_eq!(rust_triple(Target::IOS), Some("aarch64-apple-ios"));
        assert_eq!(rust_triple(Target::IOS_SIMULATOR), Some("aarch64-apple-ios-sim"));
        assert_eq!(rust_triple(Target::ANDROID), Some("aarch64-linux-android"));
        assert_eq!(rust_triple(Target::host()), host_triple());
        assert_eq!(archive_name("wgpu_native", Target::ANDROID), "libwgpu_native.a");
    }

    #[test]
    fn cargo_settings_of_a_target_section_replace_the_common_ones() {
        let native: crate::Native = toml::from_str(
            "[cargo]\nmanifest = \"a/Cargo.toml\"\nlib = \"a\"\n\
             [desktop.cargo]\nmanifest = \"b/Cargo.toml\"\nlib = \"b\"\nfeatures = [\"x\"]\n",
        )
        .unwrap();
        assert_eq!(
            native.for_target(ebe_target::Target::WASM32_EMSCRIPTEN).cargo.unwrap().lib,
            "a"
        );
        let desktop = native.for_target(ebe_target::Target::host()).cargo.unwrap();
        assert_eq!((desktop.lib.as_str(), desktop.features), ("b", vec!["x".to_string()]));
    }
}
