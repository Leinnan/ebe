//! The tests written in Ebe: those of the language in `tests/lang`, those of the core
//! library in `core/**/*_test.ebe`, and those of vendored packages that have any. Each runs
//! with every backend the compiler has, and must pass with each.

mod common;

use std::path::Path;
use std::time::Duration;

use common::{Workspace, render};
use ebe_engine::{BuildOptions, Engine, TestScope};
use ebe_engine::runner::{self, Collect, RunOptions};

/// Copy a project's sources, leaving out what the compiler made in it.
fn copy_project(from: &Path, to: &Path) {
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            if entry.file_name() != ".ebe" {
                std::fs::create_dir_all(&target).unwrap();
                copy_project(&path, &target);
            }
        } else {
            std::fs::copy(&path, &target).unwrap();
        }
    }
}

/// The build configurations every Ebe test must pass in.
fn configurations() -> Vec<BuildOptions> {
    #[allow(unused_mut)]
    let mut all = vec![BuildOptions::default()];
    #[cfg(feature = "llvm")]
    for profile in [ebe_engine::BuildProfile::Dev, ebe_engine::BuildProfile::Release] {
        all.push(BuildOptions { backend: ebe_engine::Backend::Llvm, profile, ..BuildOptions::default() });
    }
    all
}

/// Build and run the tests an engine sees in every configuration; fail with what the failed
/// tests printed.
fn run_suite(ws: &Workspace, engine: &Engine, what: &str) {
    run_suite_at(&ws.root, engine, what);
}

fn run_suite_at(root: &Path, engine: &Engine, what: &str) {
    for options in configurations() {
        let result = engine.build_tests(options);
        let Some(exe) = result.output.clone() else {
            panic!("the {what} tests do not build ({options:?}):\n{}", render(root, &result));
        };
        assert!(!result.tests.is_empty(), "no {what} tests found");
        let mut collect = Collect::default();
        let run = RunOptions { timeout: Some(Duration::from_secs(120)), ..RunOptions::default() };
        let summary = runner::run(root, &exe, &result.tests, &run, &mut collect);
        assert!(
            summary.success(),
            "{} of {} {what} tests failed ({options:?}):\n{}",
            summary.failed,
            result.tests.len(),
            collect.failures()
        );
    }
}

#[test]
fn language_tests() {
    let ws = Workspace::new(&[]);
    copy_project(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/lang"), &ws.root);
    run_suite(&ws, &ws.engine(), "language");
}

#[test]
fn core_tests() {
    let ws = Workspace::new(&[("src/main.ebe", "fn main() {}
")]);
    let engine = Engine::open_scoped(&ws.root, &ebe_engine::build_id(&ws.root), TestScope::Core).unwrap();
    run_suite(&ws, &engine, "core");
}

#[test]
fn a_project_leaves_the_tests_of_core_out() {
    let ws = Workspace::new(&[("src/main.ebe", "fn main() {}\n")]);
    let project = ws.engine();
    let core = Engine::open_scoped(&ws.root, &ebe_engine::build_id(&ws.root), TestScope::Core).unwrap();
    // a test of core that does not compile troubles only what tests core
    let broken = ws.own().join("core").join("broken_test.ebe");
    std::fs::write(&broken, "#[test]\nfn broken() {\n    let x: i32 = \"no\";\n}\n").unwrap();
    let built = project.build();
    assert!(built.output.is_some(), "{}", render(&ws.root, &built));
    assert!(project.build_tests(BuildOptions::default()).output.is_some());
    let tested = core.build_tests(BuildOptions::default());
    assert!(render(&ws.root, &tested).contains("broken_test.ebe:3: Error: mismatched types"), "{}", render(&ws.root, &tested));
}

/// The vendored packages whose tests run here, where they are (their dependencies are
/// other vendored packages, by relative path).
const VENDOR_SUITES: &[&str] = &["basisu", "box3d_canvas", "canvas", "collide2d", "engine3d_sdl", "flecs", "gamekit_sdl", "gfx_core", "gltf", "i18n", "lua", "mcp", "meshopt", "nav", "netcode", "netcode_box3d", "netcode_world", "phosphor", "sdl3", "texenc", "ufbx", "world", "world_imgui", "yarn", "zstd"];

/// Vendored packages with tests that are left out: they build Rust with cargo, which takes
/// minutes the first time. Run them with `vendor_suites_built_with_cargo`.
const VENDOR_SUITES_WITH_CARGO: &[&str] = &["netcode_iroh"];

/// Suites that build wgpu with Cargo. The headless renderer tests need a graphics adapter.
const VENDOR_SUITES_WITH_WGPU: &[&str] = &["ebegine_bake", "ebegine_dev", "ebegine_world"];

/// Vendored packages with tests that are left out: they build raylib from source, which needs
/// the system's windowing libraries. Run them with `vendor_suites_built_with_raylib`.
const VENDOR_SUITES_WITH_RAYLIB: &[&str] = &["box3d_ragdoll", "engine3d", "gamekit"];

fn has_tests(dir: &Path) -> bool {
    std::fs::read_dir(dir).unwrap().any(|entry| {
        let path = entry.unwrap().path();
        if path.is_dir() { has_tests(&path) } else { path.to_string_lossy().ends_with("_test.ebe") }
    })
}

fn vendor_suite(name: &str) {
    let root = dunce::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor").join(name)).unwrap();
    let engine = Engine::open(&root).unwrap();
    run_suite_at(&root, &engine, name);
}

#[test]
fn vendor_suites() {
    let vendor = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor");
    for entry in std::fs::read_dir(&vendor).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if path.join("src").is_dir() && has_tests(&path.join("src")) {
            assert!(
                VENDOR_SUITES.contains(&name.as_str())
                    || VENDOR_SUITES_WITH_CARGO.contains(&name.as_str())
                    || VENDOR_SUITES_WITH_WGPU.contains(&name.as_str())
                    || VENDOR_SUITES_WITH_RAYLIB.contains(&name.as_str()),
                "vendor/{name} has tests: add it to VENDOR_SUITES"
            );
        }
    }
    for name in VENDOR_SUITES {
        vendor_suite(name);
    }
}

/// `EBE_CARGO_TARGET_DIR=target/iroh-cargo cargo test -p ebe-engine --test ebe_suites -- --ignored`
#[test]
#[ignore = "builds iroh with cargo"]
fn vendor_suites_built_with_cargo() {
    for name in VENDOR_SUITES_WITH_CARGO {
        vendor_suite(name);
    }
}

/// `cargo test -p ebe-engine --test ebe_suites -- --ignored vendor_suites_with_wgpu`
#[test]
#[ignore = "builds wgpu with Cargo and needs a graphics adapter"]
fn vendor_suites_with_wgpu() {
    for name in VENDOR_SUITES_WITH_WGPU {
        vendor_suite(name);
    }
}

/// `cargo test -p ebe-engine --test ebe_suites -- --ignored vendor_suites_built_with_raylib`
#[test]
#[ignore = "builds raylib from source; needs the system's windowing libraries"]
fn vendor_suites_built_with_raylib() {
    for name in VENDOR_SUITES_WITH_RAYLIB {
        vendor_suite(name);
    }
}
