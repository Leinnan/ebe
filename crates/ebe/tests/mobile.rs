//! Programs built for phones and run where a phone's programs run: the iOS simulator of
//! this Mac, and an Android device or emulator through `adb`.
//!
//! They need the LLVM backend and the phone's tools (Xcode with a simulator; the Android
//! NDK, the SDK's platform tools and a device or a virtual one), so they run on request:
//!
//! ```sh
//! cargo test -p ebe --features llvm --test mobile -- --ignored --test-threads=1 ios_
//! cargo test -p ebe --features llvm --test mobile -- --ignored --test-threads=1 android_
//! ```
//!
//! (`just test-ios` and `just test-android`.) The tests whose names have `app` in them
//! build SDL and wgpu for the phone, which takes minutes the first time, and draw with the
//! device's GPU. `EBE_TEST_GRADLE` names a `gradle` to also build the exported Android
//! project with (it fetches the Android plugin unless it is run offline with a cache).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Mutex;

const EBE: &str = env!("CARGO_BIN_EXE_ebe");

/// One device, one test at a time: two apps do not share a screen, nor two builds a
/// project.
static DEVICE: Mutex<()> = Mutex::new(());

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

/// The engine whose examples become apps: `cube` and `2d` among them.
fn ebegine() -> PathBuf {
    repository().join("vendor").join("ebegine")
}

/// A project in the temporary directory with the files given, each by its path.
fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ebe-mobile-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in files {
        let file = dir.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    dir
}

fn ebe(dir: &Path, args: &[&str]) -> Output {
    Command::new(EBE).args(args).current_dir(dir).output().unwrap()
}

fn said(out: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

/// `ebe` with `args` in `dir`, which has to succeed: what it wrote, both streams.
fn ebe_ok(dir: &Path, args: &[&str]) -> String {
    let out = ebe(dir, args);
    assert!(out.status.success(), "`ebe {}` failed:\n{}", args.join(" "), said(&out));
    said(&out)
}

const HELLO: &str = r#"
#[cfg(os = "ios")]
const SYSTEM: str = "ios";
#[cfg(os = "android")]
const SYSTEM: str = "android";
#[cfg(not(any(os = "ios", os = "android")))]
const SYSTEM: str = "elsewhere";

#[cfg(apple)]
const FAMILY: str = "apple";
#[cfg(linux_like)]
const FAMILY: str = "linux_like";
#[cfg(not(any(apple, linux_like)))]
const FAMILY: str = "neither";

fn main(args: Vec<String>) {
    println("hello from {} of {} with {} and {}", SYSTEM, FAMILY, args[1], args[2]);
}
"#;

const TESTED: &str = r#"
use core::testing::Test;

pub fn twice(n: i32) -> i32 {
    n * 2
}

#[test]
fn twice_doubles(_t: &mut Test) {
    assert_eq(twice(21), 42);
}

#[test]
fn a_file_is_written_and_read_back(_t: &mut Test) {
    let path = core::env::temp_dir().join("ebe-mobile-test.txt");
    core::fs::write(path.as_path(), "kept".bytes()).unwrap();
    assert(core::fs::read_to_string(path.as_path()).unwrap().as_str() == "kept");
    core::fs::remove_file(path.as_path()).unwrap();
}

fn main() {}
"#;

/// A plain program runs with its arguments and its output here, and says which system it
/// was built for.
fn a_plain_program_runs(target: &str, system: &str, family: &str) {
    let _one = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
    let dir = project(
        &format!("hello-{target}"),
        &[("ebe.toml", "[package]\nname = \"hello\"\n"), ("src/main.ebe", HELLO)],
    );
    let out = ebe(&dir, &["run", "--target", target, "--", "one", "two words"]);
    let text = said(&out);
    assert!(out.status.success(), "{text}");
    assert!(
        text.contains(&format!("hello from {system} of {family} with one and two words")),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A project's tests run on the device, each reported here.
fn tests_run(target: &str) {
    let _one = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
    let dir = project(
        &format!("tested-{target}"),
        &[("ebe.toml", "[package]\nname = \"tested\"\n"), ("src/main.ebe", TESTED)],
    );
    let text = ebe_ok(&dir, &["test", "--target", target]);
    assert!(
        text.contains("twice_doubles") && text.contains("a_file_is_written_and_read_back"),
        "{text}"
    );
    // and a filter picks among them there too
    let text = ebe_ok(&dir, &["test", "--target", target, "twice"]);
    assert!(text.contains("twice_doubles") && !text.contains("a_file_is_written"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The engine's cube example becomes an app, is installed, started with arguments, draws
/// its frames without an error of the GPU's, and its output comes back.
fn the_cube_runs_as_an_app(target: &str) {
    let _one = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
    let text = ebe_ok(
        &ebegine(),
        &["run", "--target", target, "--example", "cube", "--", "--frames", "30"],
    );
    assert!(text.contains(", 0 errors"), "{text}");
    assert!(text.contains("done"), "{text}");
}

fn on_a_mac() -> bool {
    if !cfg!(target_os = "macos") {
        eprintln!("skipped: iOS programs are built on a Mac");
    }
    cfg!(target_os = "macos")
}

#[test]
#[ignore = "needs the LLVM backend, Xcode and an iOS simulator"]
fn ios_a_plain_program_runs_in_the_simulator() {
    if on_a_mac() {
        a_plain_program_runs("ios-sim", "ios", "apple");
    }
}

#[test]
#[ignore = "needs the LLVM backend, Xcode and an iOS simulator"]
fn ios_tests_run_in_the_simulator() {
    if on_a_mac() {
        tests_run("ios-sim");
    }
}

#[test]
#[ignore = "needs the LLVM backend, Xcode, an iOS simulator and the Rust target for it"]
fn ios_the_cube_example_runs_as_an_app_in_the_simulator() {
    if on_a_mac() {
        the_cube_runs_as_an_app("ios-sim");
    }
}

/// An app for a device is sealed by a signature that holds, a developer's when this Mac
/// has what it takes and one for this machine otherwise, with a note that says why.
#[test]
#[ignore = "needs the LLVM backend, Xcode and the Rust target for iOS"]
fn ios_an_app_for_a_device_is_signed() {
    if !on_a_mac() {
        return;
    }
    let _one = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
    let dir = ebegine();
    let text = ebe_ok(&dir, &["bundle", "--target", "ios", "--example", "cube"]);
    // an example's app has its program at the top, under the example's name
    let app = dir.join(".ebe/bundle/ios/dev/cube.app");
    assert!(app.join("cube").is_file() && app.join("Info.plist").is_file(), "{text}");
    let verified = Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict"])
        .arg(&app)
        .output()
        .unwrap();
    assert!(verified.status.success(), "{}", String::from_utf8_lossy(&verified.stderr));
    if text.contains("is signed by ") {
        // a developer's signature comes with the profile that allows it
        assert!(app.join("embedded.mobileprovision").is_file(), "{text}");
        let shown = Command::new("/usr/bin/codesign")
            .args(["-d", "--entitlements", "-", "--xml"])
            .arg(&app)
            .output()
            .unwrap();
        let shown = String::from_utf8_lossy(&shown.stdout).into_owned();
        assert!(
            shown.contains("application-identifier") && shown.contains(".ebegine.cube<"),
            "{shown}"
        );
    } else {
        assert!(
            text.contains("signed for this machine only") && text.contains("cannot sign"),
            "{text}"
        );
    }
}

/// The Xcode project `--export-project` writes builds with `xcodebuild`, whose app has the
/// program `ebe` made and runs in the simulator.
#[test]
#[ignore = "needs the LLVM backend, Xcode, an iOS simulator and the Rust target for it"]
fn ios_an_exported_app_project_builds_with_xcode() {
    if !on_a_mac() {
        return;
    }
    let _one = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
    let dir = ebegine();
    let work = std::env::temp_dir().join(format!("ebe-mobile-xcode-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    let project = work.join("project");
    let text = ebe_ok(
        &dir,
        &[
            "bundle",
            "--target",
            "ios-sim",
            "--example",
            "2d",
            "--export-project",
            &project.to_string_lossy(),
        ],
    );
    assert!(text.contains("Exported "), "{text}");
    let built = Command::new("/usr/bin/xcrun")
        .args(["xcodebuild", "-project"])
        .arg(project.join("ebegine.xcodeproj"))
        .args(["-scheme", "2d", "-configuration", "Debug", "-sdk", "iphonesimulator"])
        .args(["-destination", "generic/platform=iOS Simulator", "-derivedDataPath"])
        .arg(work.join("derived"))
        .arg("build")
        // the phase runs the `ebe` under test, wherever the project says it is
        .env("EBE", EBE)
        .output()
        .unwrap();
    assert!(built.status.success(), "{}", said(&built));
    let app = work.join("derived/Build/Products/Debug-iphonesimulator/2d.app");
    assert!(app.join("2d").is_file(), "no program in {}", app.display());
    // the resources of `[metadata]` came with the program
    assert!(app.join("assets").join("DroidSans.ttf").is_file());
    let install = Command::new("/usr/bin/xcrun")
        .args(["simctl", "install", "booted"])
        .arg(&app)
        .output()
        .unwrap();
    assert!(install.status.success(), "{}", said(&install));
    let run = Command::new("/usr/bin/xcrun")
        .args([
            "simctl",
            "launch",
            "--console-pty",
            "--terminate-running-process",
            "booted",
            "ebegine.2d",
            "--frames",
            "30",
        ])
        .output()
        .unwrap();
    assert!(said(&run).contains(", 0 errors"), "{}", said(&run));
    let _ = std::fs::remove_dir_all(&work);
}

#[test]
#[ignore = "needs the LLVM backend, the Android NDK and a device or an emulator"]
fn android_a_plain_program_runs_on_the_device() {
    a_plain_program_runs("android", "android", "linux_like");
}

#[test]
#[ignore = "needs the LLVM backend, the Android NDK and a device or an emulator"]
fn android_tests_run_on_the_device() {
    tests_run("android");
}

#[test]
#[ignore = "needs the LLVM backend, the Android NDK and SDK, a device or an emulator and the Rust target"]
fn android_the_cube_example_runs_as_an_app_on_the_device() {
    the_cube_runs_as_an_app("android");
}

/// The Gradle project `--export-project` writes has what Gradle asks for, its build step
/// lays the program and its resources where the module looks, and Gradle builds it when
/// there is one to try with.
#[test]
#[ignore = "needs the LLVM backend, the Android NDK and SDK and the Rust target"]
fn android_an_exported_app_project_builds_with_gradle() {
    let _one = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
    let dir = ebegine();
    let work = std::env::temp_dir().join(format!("ebe-mobile-gradle-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    let text = ebe_ok(
        &dir,
        &[
            "bundle",
            "--target",
            "android",
            "--example",
            "2d",
            "--export-project",
            &work.to_string_lossy(),
        ],
    );
    assert!(text.contains("Exported "), "{text}");
    for file in ["settings.gradle", "build.gradle", "2d/build.gradle", "2d/AndroidManifest.xml"] {
        assert!(work.join(file).is_file(), "no {file}");
    }
    // what the module's task asks of `ebe`
    let parts = work.join("2d/build/ebe/debug");
    ebe_ok(
        &dir,
        &[
            "bundle",
            "--target",
            "android",
            "--example",
            "2d",
            "--project-parts",
            &parts.to_string_lossy(),
        ],
    );
    assert!(parts.join("jniLibs/arm64-v8a/libmain.so").is_file());
    assert!(parts.join("assets/assets/DroidSans.ttf").is_file());
    if let Some(gradle) = std::env::var_os("EBE_TEST_GRADLE") {
        let mut build = Command::new(gradle);
        build.args(["--console=plain", "assembleDebug"]).current_dir(&work).env("EBE", EBE);
        if std::env::var_os("EBE_TEST_GRADLE_OFFLINE").is_some() {
            build.arg("--offline");
        }
        let built = build.output().unwrap();
        assert!(built.status.success(), "{}", said(&built));
        assert!(work.join("2d/build/outputs/apk/debug/2d-debug.apk").is_file());
    }
    let _ = std::fs::remove_dir_all(&work);
}

/// What `vendor/shellcore/native/shellcore.h` declares.
const SHELLCORE_C: &[&str] = &[
    "shellcore_new",
    "shellcore_set_logger",
    "shellcore_start",
    "shellcore_update",
    "shellcore_resolve",
    "shellcore_cancel",
    "shellcore_poll",
    "shellcore_view",
    "shellcore_view_delta",
    "shellcore_recording",
    "shellcore_crash_recording",
    "shellcore_schema",
    "shellcore_error",
    "shellcore_buffer_free",
    "shellcore_free",
];

/// What the Kotlin class `NativeBridge` declares as `external`.
const SHELLCORE_JNI: &[&str] = &[
    "nativeNew",
    "nativeStart",
    "nativeUpdate",
    "nativeResolve",
    "nativeCancel",
    "nativePoll",
    "nativeView",
    "nativeViewDelta",
    "nativeRecording",
    "nativeCrashRecording",
    "nativeSchema",
    "nativeError",
    "nativeFree",
];

/// The names a shared library defines for the programs that load it.
fn dynamic_symbols(library: &Path) -> Vec<String> {
    use object::{Object, ObjectSymbol};
    let bytes = std::fs::read(library).unwrap();
    let file = object::File::parse(bytes.as_slice()).unwrap();
    file.dynamic_symbols()
        .filter(|symbol| symbol.is_definition())
        .filter_map(|symbol| symbol.name().ok().map(str::to_string))
        .collect()
}

#[test]
#[ignore = "needs the LLVM backend, the Android NDK and the Rust target for it"]
fn android_a_shellcore_library_exports_its_c_and_jni_functions() {
    let dir = repository().join("examples/notes_core");
    ebe_ok(&dir, &["build", "--target", "android", "--backend", "llvm", "--release"]);
    let library = dir.join(".ebe/target/aarch64-linux-android/release/libnotes_core.so");
    let defined = dynamic_symbols(&library);
    let jni =
        SHELLCORE_JNI.iter().map(|name| format!("Java_dev_ebe_shellcore_NativeBridge_{name}"));
    let missing: Vec<String> = SHELLCORE_C
        .iter()
        .map(|name| name.to_string())
        .chain(jni)
        .filter(|name| !defined.contains(name))
        .collect();
    assert!(missing.is_empty(), "{} does not export {missing:?}", library.display());
}
