//! What building for a target takes besides the compiler's own work: the names the C
//! compiler and LLVM give the target, the oldest system a program is to run on, and, for a
//! phone, where the tools of its development kit are.
//!
//! The host's C compiler is `$CC` or the system's, and the browser's is Emscripten's (both
//! in the crate root). A phone's comes from a kit, found here once a process:
//!
//! * iOS: Xcode's, asked of `xcrun --sdk iphoneos` (or `iphonesimulator`);
//! * Android: the NDK's own clang, under `$ANDROID_NDK_ROOT` (or `$ANDROID_NDK_HOME`), or
//!   the newest NDK of the Android SDK at `$ANDROID_HOME`.
//!
//! The tools are always named by their full paths. An NDK on the `PATH` puts its `clang` and
//! `ld` before the system's, and neither is the other's.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use ebe_sema::target::{Arch, Env, Os, Target};

/// The oldest iOS a program runs on unless the project's `min_os` or
/// `IPHONEOS_DEPLOYMENT_TARGET` says otherwise.
pub const IOS_MINIMUM: &str = "16.0";
/// The oldest Android (its API level) a program runs on unless the project's `min_sdk` or
/// `ANDROID_API` says otherwise: the first whose C library has everything `core` calls.
pub const ANDROID_MINIMUM: &str = "28";

/// The oldest system the project asks for, in `min_os` or `min_sdk` of its `[metadata]`.
static PROJECT_MINIMUM: OnceLock<String> = OnceLock::new();

/// Build for `version` as the oldest system of the current target, a phone's: iOS's version
/// or Android's API level, as the project's `[metadata]` gives it. Before anything is built;
/// the environment's `IPHONEOS_DEPLOYMENT_TARGET` or `ANDROID_API` still comes first.
pub fn set_project_minimum(version: &str) -> Result<(), String> {
    match ebe_sema::target::current().os {
        Os::Ios => {
            let numbers = version_numbers(version);
            if !is_apple_version(version) {
                return Err(format!(
                    "`min_os = \"{version}\"` is not a version of iOS, such as `{IOS_MINIMUM}`"
                ));
            }
            // an app with scenes, which is what `ebe` makes, takes iOS 13
            if numbers < vec![13] {
                return Err(format!(
                    "`min_os = \"{version}\"` is older than `ebe` builds for: iOS 13.0 is the oldest"
                ));
            }
        }
        Os::Android => {
            let floor: u32 = ANDROID_MINIMUM.parse().unwrap_or(0);
            if version.parse::<u32>().map_or(true, |api| api < floor) {
                return Err(format!(
                    "`min_sdk = {version}` is older than `ebe` builds for: `core` calls what Android has from API \
                     {ANDROID_MINIMUM} (Android 9) on"
                ));
            }
        }
        Os::Macos | Os::Linux | Os::Windows | Os::Emscripten => return Ok(()),
    }
    let _ = PROJECT_MINIMUM.set(version.to_string());
    Ok(())
}

fn is_apple_version(version: &str) -> bool {
    !version.is_empty()
        && version.split('.').count() <= 3
        && version.split('.').all(|part| part.parse::<u32>().is_ok())
}

/// A version of an Apple system from the environment, or `minimum`.
fn apple_version(variable: &str, minimum: &str) -> Result<String, String> {
    let version = std::env::var(variable).unwrap_or_else(|_| minimum.into());
    if !is_apple_version(&version) {
        return Err(format!("invalid {variable}: {version}"));
    }
    Ok(version)
}

/// The oldest iOS programs are built to run on.
pub fn ios_minimum() -> Result<String, String> {
    apple_version(
        "IPHONEOS_DEPLOYMENT_TARGET",
        PROJECT_MINIMUM.get().map_or(IOS_MINIMUM, String::as_str),
    )
}

/// The oldest Android, as its API level, programs are built to run on.
pub fn android_api() -> Result<String, String> {
    let api = std::env::var("ANDROID_API").unwrap_or_else(|_| {
        PROJECT_MINIMUM.get().map_or(ANDROID_MINIMUM, String::as_str).to_string()
    });
    if api.parse::<u32>().is_err() {
        return Err(format!("invalid ANDROID_API: {api}"));
    }
    Ok(api)
}

/// The triple LLVM and clang take for `target`, with the oldest system version it runs on.
pub fn llvm_triple(target: Target) -> Result<String, String> {
    let arch = match target.arch {
        Arch::Aarch64 => "aarch64",
        Arch::X86_64 => "x86_64",
        Arch::Wasm32 => "wasm32",
    };
    Ok(match target.os {
        Os::Emscripten => "wasm32-unknown-emscripten".to_string(),
        Os::Macos => {
            let minimum = if target.arch == Arch::Aarch64 { "11.0" } else { "10.15" };
            format!("{arch}-apple-macosx{}", apple_version("MACOSX_DEPLOYMENT_TARGET", minimum)?)
        }
        Os::Ios => {
            let arch = if target.arch == Arch::Aarch64 { "arm64" } else { arch };
            let simulator = if target.env == Env::Simulator { "-simulator" } else { "" };
            format!("{arch}-apple-ios{}{simulator}", ios_minimum()?)
        }
        Os::Android => format!("{arch}-linux-android{}", android_api()?),
        Os::Windows => format!("{arch}-pc-windows-msvc"),
        Os::Linux if target.env == Env::Musl => format!("{arch}-unknown-linux-musl"),
        Os::Linux => format!("{arch}-unknown-linux-gnu"),
    })
}

/// The tools of a phone's development kit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kit {
    /// The C compiler driver, which also links.
    pub cc: PathBuf,
    /// The archiver of static libraries.
    pub ar: PathBuf,
    /// What the driver is told first on every run: the target and where its headers and
    /// libraries are.
    pub target_args: Vec<String>,
    /// The headers and libraries of the target: Xcode's SDK, or the NDK's sysroot.
    pub sysroot: PathBuf,
    /// The kit and its version, for a fingerprint and for people: `iphoneos 26.5`, `NDK 29.0.13846066`.
    pub version: String,
}

/// The kit of the target this process builds for; `None` for the host and the browser, which
/// have none. An error says what is missing and how to get it.
pub fn kit() -> Result<Option<&'static Kit>, String> {
    static KIT: OnceLock<Result<Option<Kit>, String>> = OnceLock::new();
    KIT.get_or_init(|| kit_of(ebe_sema::target::current()))
        .as_ref()
        .map(Option::as_ref)
        .map_err(String::clone)
}

/// The kit of `target`, looked for now.
pub fn kit_of(target: Target) -> Result<Option<Kit>, String> {
    match target.os {
        Os::Ios => xcode_kit(target).map(Some),
        Os::Android => ndk_kit(target).map(Some),
        Os::Macos | Os::Linux | Os::Windows | Os::Emscripten => Ok(None),
    }
}

/// What `xcrun` answers, on its one line.
fn xcrun(sdk: &str, args: &[&str]) -> Result<String, String> {
    let hint = "building for iOS takes Xcode with its iOS platform: install Xcode, open it once, and \
                run `xcode-select -s /Applications/Xcode.app` if the command-line tools alone are selected";
    let out = Command::new("/usr/bin/xcrun")
        .args(["--sdk", sdk])
        .args(args)
        .output()
        .map_err(|e| format!("could not run `xcrun`: {e}; {hint}"))?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || text.is_empty() {
        let said = String::from_utf8_lossy(&out.stderr);
        let said = said
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("it found nothing")
            .trim()
            .to_string();
        return Err(format!("`xcrun --sdk {sdk} {}` failed: {said}; {hint}", args.join(" ")));
    }
    Ok(text)
}

fn xcode_kit(target: Target) -> Result<Kit, String> {
    if !cfg!(target_os = "macos") {
        return Err(format!("programs for {} are built on a Mac, with Xcode", target.triple()));
    }
    let sdk = if target.is_simulator() { "iphonesimulator" } else { "iphoneos" };
    let sysroot = PathBuf::from(xcrun(sdk, &["--show-sdk-path"])?);
    let version = xcrun(sdk, &["--show-sdk-version"])?;
    Ok(Kit {
        cc: PathBuf::from(xcrun(sdk, &["-f", "clang"])?),
        ar: PathBuf::from(xcrun(sdk, &["-f", "ar"])?),
        target_args: vec![
            "-target".to_string(),
            llvm_triple(target)?,
            "-isysroot".to_string(),
            sysroot.to_string_lossy().into_owned(),
        ],
        sysroot,
        version: format!("{sdk} {version}"),
    })
}

/// The user's home directory.
fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

fn env_dir(names: &[&str]) -> Option<PathBuf> {
    names
        .iter()
        .filter_map(std::env::var_os)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .find(|dir| dir.is_dir())
}

/// The Android SDK: `$ANDROID_HOME` (or `$ANDROID_SDK_ROOT`), or where Android Studio puts it.
pub fn android_sdk() -> Option<PathBuf> {
    env_dir(&["ANDROID_HOME", "ANDROID_SDK_ROOT"]).or_else(|| {
        let usual = if cfg!(target_os = "macos") {
            home()?.join("Library/Android/sdk")
        } else if cfg!(windows) {
            PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Android").join("Sdk")
        } else {
            home()?.join("Android/Sdk")
        };
        usual.is_dir().then_some(usual)
    })
}

/// The numbers of a version, for telling which of two is newer: `29.0.13846066`.
pub fn version_numbers(text: &str) -> Vec<u64> {
    text.split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse().ok())
        .collect()
}

/// The directory of `dir` whose name is the newest version.
pub fn newest_version_in(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .filter_map(|path| {
            let numbers = version_numbers(&path.file_name()?.to_string_lossy());
            (!numbers.is_empty()).then_some((numbers, path))
        })
        .max()
        .map(|(_, path)| path)
}

/// The newest build tools of the Android SDK: `aapt2`, `d8`, `zipalign` and `apksigner`,
/// which make an app's package.
pub fn android_build_tools() -> Option<PathBuf> {
    newest_version_in(&android_sdk()?.join("build-tools"))
        .filter(|dir| dir.join(tool_name("aapt2")).is_file())
}

fn tool_name(name: &str) -> String {
    if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }
}

/// `android.jar` of the SDK's platform for API level `api`: what an app's Java sources and
/// its manifest are compiled against. The newest platform installed when that one is not.
pub fn android_platform_jar(api: u32) -> Option<PathBuf> {
    let platforms = android_sdk()?.join("platforms");
    let exact = platforms.join(format!("android-{api}")).join("android.jar");
    if exact.is_file() {
        return Some(exact);
    }
    std::fs::read_dir(&platforms)
        .ok()?
        .flatten()
        .map(|entry| entry.path().join("android.jar"))
        .filter(|jar| jar.is_file())
        .max_by_key(|jar| {
            version_numbers(
                &jar.parent().and_then(Path::file_name).unwrap_or_default().to_string_lossy(),
            )
        })
}

/// A Java development kit, for an Android app's Java sources: `$JAVA_HOME`, the one `javac`
/// on `PATH` belongs to, or the one Android Studio carries.
pub fn java_home() -> Option<PathBuf> {
    let has_javac = |home: &PathBuf| home.join("bin").join(tool_name("javac")).is_file();
    if let Some(home) = env_dir(&["JAVA_HOME"]).filter(has_javac) {
        return Some(home);
    }
    // macOS has a `javac` that only says there is no Java; `java_home` knows
    if cfg!(target_os = "macos") {
        let asked = std::process::Command::new("/usr/libexec/java_home")
            .stderr(std::process::Stdio::null())
            .output()
            .ok();
        if let Some(out) = asked.filter(|out| out.status.success()) {
            let home = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
            if has_javac(&home) {
                return Some(home);
            }
        }
    } else if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            if let Ok(javac) = dir.join(tool_name("javac")).canonicalize()
                && let Some(home) =
                    javac.parent().and_then(Path::parent).map(Path::to_path_buf).filter(has_javac)
            {
                return Some(home);
            }
        }
    }
    let mut studios: Vec<PathBuf> = Vec::new();
    if cfg!(target_os = "macos") {
        studios.push(PathBuf::from("/Applications/Android Studio.app/Contents/jbr/Contents/Home"));
        studios.extend(
            home().map(|h| h.join("Applications/Android Studio.app/Contents/jbr/Contents/Home")),
        );
    } else if cfg!(windows) {
        studios.extend(
            std::env::var_os("ProgramFiles")
                .map(|p| PathBuf::from(p).join("Android").join("Android Studio").join("jbr")),
        );
    } else {
        studios.extend(
            [
                "/opt/android-studio/jbr",
                "/usr/local/android-studio/jbr",
                "/snap/android-studio/current/jbr",
            ]
            .map(PathBuf::from),
        );
        studios.extend(home().map(|h| h.join("android-studio/jbr")));
    }
    studios.into_iter().find(has_javac)
}

/// The Android NDK: `$ANDROID_NDK_ROOT` (or `$ANDROID_NDK_HOME`, `$ANDROID_NDK`), or the newest
/// under `ndk/` of the Android SDK.
pub fn android_ndk() -> Option<PathBuf> {
    env_dir(&["ANDROID_NDK_ROOT", "ANDROID_NDK_HOME", "ANDROID_NDK"])
        .or_else(|| newest_version_in(&android_sdk()?.join("ndk")))
}

/// `Pkg.Revision` of the NDK's `source.properties`, or the name of its directory.
fn ndk_version(ndk: &Path) -> String {
    std::fs::read_to_string(ndk.join("source.properties"))
        .ok()
        .and_then(|text| {
            text.lines().find_map(|line| {
                let (key, value) = line.split_once('=')?;
                (key.trim() == "Pkg.Revision").then(|| value.trim().to_string())
            })
        })
        .unwrap_or_else(|| {
            ndk.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        })
}

fn ndk_kit(target: Target) -> Result<Kit, String> {
    let hint = "building for Android takes the Android NDK: install it with Android Studio (SDK Manager, \
                SDK Tools, NDK) or `sdkmanager --install ndk`, or set `ANDROID_NDK_ROOT` to its directory";
    let ndk = android_ndk().ok_or_else(|| format!("the Android NDK was not found; {hint}"))?;
    // the NDK's tools for a Mac are in `darwin-x86_64` whatever the Mac's processor
    let host = if cfg!(target_os = "macos") {
        "darwin-x86_64"
    } else if cfg!(windows) {
        "windows-x86_64"
    } else {
        "linux-x86_64"
    };
    let prebuilt = ndk.join("toolchains").join("llvm").join("prebuilt").join(host);
    let tool =
        |name: &str| prebuilt.join("bin").join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    let cc = tool("clang");
    if !cc.is_file() {
        return Err(format!(
            "the Android NDK at {} has no {}; {hint}",
            ndk.display(),
            cc.display()
        ));
    }
    Ok(Kit {
        cc,
        ar: tool("llvm-ar"),
        target_args: vec![format!("--target={}", llvm_triple(target)?)],
        sysroot: prebuilt.join("sysroot"),
        version: format!("NDK {}", ndk_version(&ndk)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triples_carry_the_oldest_system() {
        // the variables are not set where the tests run
        assert_eq!(llvm_triple(Target::IOS).unwrap(), format!("arm64-apple-ios{IOS_MINIMUM}"));
        assert_eq!(
            llvm_triple(Target::IOS_SIMULATOR).unwrap(),
            format!("arm64-apple-ios{IOS_MINIMUM}-simulator")
        );
        assert_eq!(
            llvm_triple(Target::ANDROID).unwrap(),
            format!("aarch64-linux-android{ANDROID_MINIMUM}")
        );
        assert_eq!(llvm_triple(Target::WASM32_EMSCRIPTEN).unwrap(), "wasm32-unknown-emscripten");
    }

    #[test]
    fn the_newest_version_is_the_greatest_number_not_the_last_name() {
        assert!(version_numbers("29.0.13846066") > version_numbers("9.9.9"));
        assert!(version_numbers("36.1.0") > version_numbers("36.0.0"));
        let dir = std::env::temp_dir().join(format!("ebe-toolchain-test-{}", std::process::id()));
        for name in ["9.0.1", "26.1.10909125", "29.0.13846066", "notes"] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
        }
        assert_eq!(newest_version_in(&dir).unwrap().file_name().unwrap(), "29.0.13846066");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_host_and_the_browser_have_no_kit() {
        assert_eq!(kit_of(Target::host()), Ok(None));
        assert_eq!(kit_of(Target::WASM32_EMSCRIPTEN), Ok(None));
    }
}
