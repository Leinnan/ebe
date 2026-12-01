//! The tests written in Ebe: those of the language in `tests/lang`, and those of the core
//! library in `core/**/*_test.ebe`. Each runs with every backend the compiler has, and must
//! pass with each.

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
        all.push(BuildOptions { backend: ebe_engine::Backend::Llvm, profile, hot: false, standalone: false });
    }
    all
}

/// Build and run the tests an engine sees in every configuration; fail with what the failed
/// tests printed.
fn run_suite(ws: &Workspace, engine: &Engine, what: &str) {
    for options in configurations() {
        let result = engine.build_tests(options);
        let Some(exe) = result.output.clone() else {
            panic!("the {what} tests do not build ({options:?}):\n{}", render(&ws.root, &result));
        };
        assert!(!result.tests.is_empty(), "no {what} tests found");
        let mut collect = Collect::default();
        let run = RunOptions { timeout: Some(Duration::from_secs(120)), ..RunOptions::default() };
        let summary = runner::run(&ws.root, &exe, &result.tests, &run, &mut collect);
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
