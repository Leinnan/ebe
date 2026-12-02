//! `[native.cargo]`: a Rust crate built with `cargo` as a static archive.
//!
//! The archive is built for the host with `cargo rustc --crate-type staticlib`, in a target
//! directory of the package's family (or `$EBE_CARGO_TARGET_DIR`, which several projects can
//! share). `rustc` reports the system libraries a static Rust library needs
//! (`--print native-static-libs`); they are kept with the archive, which is copied to a path
//! named after the fingerprint of its inputs so that a rebuilt archive is a new link input.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use ebe_cache::{FileStamp, Fingerprint, Hash};
use serde::{Deserialize, Serialize};

use crate::{ARCHIVE_EXT, Cargo, NativeLib, archive_stamp, file_name_safe, shell_words, stamp};

/// What the Rust archive of a family was built from, and what it needs at link time.
#[derive(Clone, Serialize, Deserialize)]
struct RustInputs {
    fingerprint: Hash,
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
    let inputs = std::sync::Arc::new(postcard::from_bytes::<RustInputs>(&std::fs::read(path).ok()?).ok()?);
    cache.lock().unwrap_or_else(|e| e.into_inner()).insert(path.to_path_buf(), (stamp, inputs.clone()));
    Some(inputs)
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
pub(crate) fn ensure(package: &str, dir: &Path, cargo: &Cargo, family: &Path, lib: &mut NativeLib) -> Result<(), String> {
    let manifest = dir.join(&cargo.manifest);
    if !manifest.is_file() {
        return Err(format!("the Cargo manifest `{}` of package `{package}` does not exist", cargo.manifest));
    }
    if cargo.lib.is_empty() || !cargo.lib.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(format!("`{}` in `[native.cargo]` of package `{package}` is not a Rust library name", cargo.lib));
    }
    let crate_dir = manifest.parent().unwrap_or(dir).to_path_buf();
    if !crate_dir.join("Cargo.lock").is_file() {
        return Err(format!(
            "the Rust crate `{}` of package `{package}` has no `Cargo.lock` next to its manifest; it is built with `--locked`",
            cargo.manifest
        ));
    }
    let hint = cargo.hint.clone().unwrap_or_else(|| "install Rust from https://rustup.rs".to_string());
    let Some(triple) = host_triple() else {
        return Err(format!("package `{package}` builds a Rust library, which is not supported on this system"));
    };
    let Some((program, from_home)) = find_cargo() else {
        return Err(format!(
            "package `{package}` builds a Rust library, but `cargo` was not found on the PATH or in ~/.cargo/bin; {hint}\n\
             (builds run in the workspace daemon, which keeps the PATH it was started with: run `ebe daemon stop` \
             after installing Rust)"
        ));
    };
    let toolchain = toolchain(&program);

    let mut fp = Fingerprint::new("native cargo");
    fp.str(&cargo.manifest).str(&cargo.lib).str(triple).str(&toolchain);
    fp.bytes(&(cargo.features.len() as u64).to_le_bytes());
    for feature in &cargo.features {
        fp.str(feature);
    }
    for var in ["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "MACOSX_DEPLOYMENT_TARGET", "CARGO_PROFILE_RELEASE_DEBUG"] {
        fp.str(var);
        if let Some(value) = std::env::var_os(var) {
            fp.bytes(value.as_encoded_bytes());
        }
    }
    let mut files = Vec::new();
    crate_files(&crate_dir, &mut files);
    for path in &files {
        stamp(&mut fp, path).map_err(|e| format!("cannot stat {}: {e}", path.display()))?;
    }
    let fingerprint = fp.finish();

    let rust_dir = family.join("rust");
    let metadata = rust_dir.join("inputs");
    let archive = rust_dir.join(format!("lib{}-rust-{}.{ARCHIVE_EXT}", file_name_safe(package), &ebe_cache::hex(&fingerprint)[..16]));
    let previous = read_rust_inputs(&metadata);
    if let Some(previous) = previous
        && previous.fingerprint == fingerprint
        && archive_stamp(&archive) == Some(previous.archive)
    {
        add(
            lib,
            archive,
            LinkNeeds {
                libs: previous.libs.clone(),
                frameworks: previous.frameworks.clone(),
                flags: previous.flags.clone(),
            },
        );
        return Ok(());
    }

    let started = Instant::now();
    let target_dir = match std::env::var_os("EBE_CARGO_TARGET_DIR") {
        Some(shared) if !shared.is_empty() => PathBuf::from(shared),
        _ => family.join("cargo-target"),
    };
    let built = target_dir.join(triple).join("release").join(archive_name(&cargo.lib));
    let run = || -> Result<String, String> {
        let mut command = Command::new(&program);
        command
            .arg("rustc")
            .arg("--manifest-path")
            .arg(&manifest)
            .args(["--lib", "--release", "--locked", "--crate-type", "staticlib", "--target", triple])
            .arg("--target-dir")
            .arg(&target_dir);
        if !cargo.features.is_empty() {
            command.arg("--features").arg(cargo.features.join(","));
        }
        command.args(["--", "--print", "native-static-libs"]);
        command.env("CARGO_TERM_COLOR", "never").env_remove("CARGO_TARGET_DIR").env_remove("CARGO_BUILD_TARGET");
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
        let out = command.output().map_err(|e| {
            format!("package `{package}` builds a Rust library, but `{}` could not be run: {e}; {hint}", program.display())
        })?;
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        if !out.status.success() {
            let lines: Vec<&str> = stderr.lines().collect();
            let tail = lines[lines.len().saturating_sub(40)..].join("\n");
            return Err(format!("building the Rust library of package `{package}` with cargo failed:\n{tail}\n{hint}"));
        }
        Ok(stderr)
    };
    let reported = |stderr: &str| stderr.lines().find_map(|line| line.split_once("native-static-libs:").map(|(_, libs)| libs.trim().to_string()));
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
    if let Some(stamp) = built_stamp(&built) {
        let _ = std::fs::write(&report, format!("{stamp}\n{libs}"));
    }
    let needs = parse_link_needs(&libs);
    if !built.is_file() {
        return Err(format!("cargo did not make {} for package `{package}`", built.display()));
    }
    std::fs::create_dir_all(&rust_dir).map_err(|e| format!("cannot create {}: {e}", rust_dir.display()))?;
    let partial = rust_dir.join(format!("partial.{ARCHIVE_EXT}"));
    std::fs::copy(&built, &partial).map_err(|e| format!("cannot copy {}: {e}", built.display()))?;
    std::fs::rename(&partial, &archive).map_err(|e| e.to_string())?;
    if let Ok(entries) = std::fs::read_dir(&rust_dir) {
        for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
            if path != archive && path.extension().is_some_and(|ext| ext == ARCHIVE_EXT) {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    let archive_stamp = archive_stamp(&archive).ok_or_else(|| format!("cannot stat archive {}", archive.display()))?;
    let inputs = RustInputs {
        fingerprint,
        archive: archive_stamp,
        libs: needs.libs.clone(),
        frameworks: needs.frameworks.clone(),
        flags: needs.flags.clone(),
    };
    let bytes = postcard::to_stdvec(&inputs).map_err(|e| e.to_string())?;
    let pending = rust_dir.join("inputs.pending");
    std::fs::write(&pending, bytes).map_err(|e| format!("cannot write {}: {e}", pending.display()))?;
    std::fs::rename(&pending, &metadata).map_err(|e| e.to_string())?;
    add(lib, archive, needs);
    lib.rust_built = Some(started.elapsed());
    Ok(())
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
    const PREFIXES: [&str; 5] = ["CARGO_PKG_", "CARGO_MANIFEST_", "CARGO_CFG_", "CARGO_BIN_EXE_", "DEP_"];
    const NAMES: [&str; 7] =
        ["CARGO_CRATE_NAME", "CARGO_BIN_NAME", "CARGO_PRIMARY_PACKAGE", "CARGO_TARGET_TMPDIR", "CARGO_RUSTC_CURRENT_DIR", "OUT_DIR", "CARGO_MAKEFLAGS"];
    PREFIXES.iter().any(|prefix| name.starts_with(prefix)) || NAMES.contains(&name)
}

/// The file cargo makes for a static library.
fn archive_name(lib: &str) -> String {
    if cfg!(windows) { format!("{lib}.lib") } else { format!("lib{lib}.a") }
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
            && let Some(found) = std::env::split_paths(&path).map(|dir| dir.join(&name)).find(|file| file.is_file())
        {
            Some((found, false))
        } else {
            let home = std::env::var_os("CARGO_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(|h| PathBuf::from(h).join(".cargo")));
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
    let rustc = std::env::var_os("RUSTC").map(PathBuf::from).unwrap_or_else(|| {
        let sibling = cargo.with_file_name(format!("rustc{}", std::env::consts::EXE_SUFFIX));
        if sibling.is_file() { sibling } else { PathBuf::from("rustc") }
    });
    let version = Command::new(rustc)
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
        let mac = parse_link_needs(" -framework CoreFoundation -framework Security -liconv -lSystem -lc -lm -lc");
        assert_eq!(mac.frameworks, ["CoreFoundation", "Security"]);
        assert_eq!(mac.libs, ["iconv", "System", "c", "m"]);
        assert!(mac.flags.is_empty());
        let windows = parse_link_needs(" kernel32.lib advapi32.lib ntdll.lib userenv.lib ws2_32.lib dbghelp.lib /defaultlib:msvcrt");
        assert_eq!(windows.libs, ["kernel32", "advapi32", "ntdll", "userenv", "ws2_32", "dbghelp"]);
        assert!(windows.flags.is_empty());
    }

    #[test]
    fn what_cargo_tells_a_crate_is_not_passed_on() {
        for name in ["CARGO_PKG_NAME", "CARGO_MANIFEST_DIR", "CARGO_MANIFEST_PATH", "OUT_DIR", "CARGO_CFG_TARGET_OS", "CARGO_CRATE_NAME"] {
            assert!(is_crate_variable(name), "{name}");
        }
        for name in ["CARGO_HOME", "CARGO_TARGET_DIR", "CARGO_PROFILE_RELEASE_LTO", "CARGO_NET_OFFLINE", "PATH", "RUSTFLAGS"] {
            assert!(!is_crate_variable(name), "{name}");
        }
    }

    #[test]
    fn cargo_settings_of_a_target_section_replace_the_common_ones() {
        let native: crate::Native = toml::from_str(
            "[cargo]\nmanifest = \"a/Cargo.toml\"\nlib = \"a\"\n\
             [desktop.cargo]\nmanifest = \"b/Cargo.toml\"\nlib = \"b\"\nfeatures = [\"x\"]\n",
        )
        .unwrap();
        assert_eq!(native.for_target(true).cargo.unwrap().lib, "a");
        let desktop = native.for_target(false).cargo.unwrap();
        assert_eq!((desktop.lib.as_str(), desktop.features), ("b", vec!["x".to_string()]));
    }
}
