//! Every code example in a doc comment, in core and in the vendored packages, compiles and
//! passes: `ebe test --doc --core`, and `ebe test --doc` inside each vendored package.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const EBE: &str = env!("CARGO_BIN_EXE_ebe");

fn ebe(dir: &Path, args: &[&str]) -> Output {
    Command::new(EBE)
        .args(args)
        .current_dir(dir)
        .env("EBE_DAEMON_IDLE_SECS", "600")
        // the Tracy client refuses to start where the CPU reports no invariant TSC, as in the
        // virtual machines of CI, and these examples only check that it runs
        .env("TRACY_NO_INVARIANT_CHECK", "1")
        .output()
        .unwrap()
}

/// Fails with what `ebe` printed when it did not pass, or ran no example at all.
fn passed(what: &str, out: &Output) {
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success() && stdout.contains("test result: ok."),
        "the doc examples of {what} failed:\n{stdout}\n{stderr}"
    );
}

#[test]
fn the_examples_in_cores_docs_pass() {
    let base = std::env::temp_dir().join(format!("ebe-doc-examples-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let out = ebe(&base, &["new", "demo"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let root = base.join("demo");
    let out = ebe(&root, &["test", "--doc", "--core"]);
    let _ = ebe(&root, &["daemon", "stop"]);
    let _ = std::fs::remove_dir_all(&base);
    passed("core", &out);
}

fn vendor() -> PathBuf {
    dunce::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor")).unwrap()
}

fn vendor_docs(names: &[&str]) {
    for name in names {
        let root = vendor().join(name);
        let out = ebe(&root, &["test", "--doc"]);
        let _ = ebe(&root, &["daemon", "stop"]);
        passed(&format!("vendor/{name}"), &out);
    }
}

/// The vendored packages that build Rust with cargo, which takes minutes the first time: run
/// them with `vendor_docs_built_with_cargo`.
const WITH_CARGO: &[&str] = &[
    "box3d_ragdoll",
    "ebegine",
    "ebegine_box3d",
    "ebegine_cloth",
    "ebegine_imgui",
    "iroh",
    "netcode_iroh",
    "wgpu",
    "wgpu_sdl3",
];

/// The vendored packages that build raylib, GLFW, libui or Raven, which need the system's
/// windowing libraries: run them with `vendor_docs_with_windowing_libraries`.
const WITH_WINDOWING: &[&str] =
    &["box3d_raylib", "imgui_glfw", "imgui_raylib", "libui", "raven", "raylib"];

#[test]
fn the_examples_in_vendored_packages_docs_pass() {
    let mut names: Vec<String> = std::fs::read_dir(vendor())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.join("ebe.toml").is_file())
        .map(|path| path.file_name().unwrap().to_string_lossy().to_string())
        .collect();
    names.sort();
    names.retain(|name| {
        !WITH_CARGO.contains(&name.as_str()) && !WITH_WINDOWING.contains(&name.as_str())
    });
    vendor_docs(&names.iter().map(String::as_str).collect::<Vec<_>>());
}

/// `EBE_CARGO_TARGET_DIR=target/iroh-cargo cargo test -p ebe --test doc_examples -- --ignored vendor_docs_built_with_cargo`
#[test]
#[ignore = "builds iroh and wgpu with cargo"]
fn vendor_docs_built_with_cargo() {
    vendor_docs(WITH_CARGO);
}

/// `cargo test -p ebe --test doc_examples -- --ignored vendor_docs_with_windowing_libraries`
#[test]
#[ignore = "builds raylib, GLFW, libui and Raven from source; needs the system's windowing libraries"]
fn vendor_docs_with_windowing_libraries() {
    vendor_docs(WITH_WINDOWING);
}
