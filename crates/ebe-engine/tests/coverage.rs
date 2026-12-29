//! Builds that count coverage: the project's own functions count how often each of their
//! blocks runs, and the program writes the counts to `EBE_COVERAGE_FILE` as it ends.

mod common;

use std::collections::BTreeMap;
use std::process::Command;

use common::{Workspace, render};
use ebe_engine::{Backend, BuildOptions, BuildProfile, Instrument};

const MAIN: &str = r#"use geo;

fn classify(n: i32) -> str {
    if n < 0 {
        "negative"
    } else if n == 0 {
        "zero"
    } else {
        "positive"
    }
}

fn never() -> i32 {
    42
}

fn main() {
    for i in 0..3 {
        println("{}", classify(i));
    }
    let twice = |x: i32| x * 2;
    println("{} {}", twice(4), geo::area(2, 3));
}
"#;

fn project() -> Workspace {
    Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[dependencies]\ngeo = { path = \"deps/geo\" }\n",
        &[
            ("src/main.ebe", MAIN),
            ("deps/geo/ebe.toml", "[package]\nname = \"geo\"\n"),
            ("deps/geo/src/geo.ebe", "pub fn area(w: i32, h: i32) -> i32 { w * h }\n"),
            (
                "src/main_test.ebe",
                "#[test]\nfn classifies_zero() {\n    assert_eq(classify(0), \"zero\");\n}\n",
            ),
        ],
    )
}

fn backends() -> Vec<Backend> {
    let mut all = vec![Backend::Cranelift];
    if cfg!(feature = "llvm") {
        all.push(Backend::Llvm);
    }
    all
}

fn coverage(backend: Backend) -> BuildOptions {
    BuildOptions { backend, instrument: Instrument::Coverage, ..BuildOptions::default() }
}

/// Run `exe` with `args`, writing coverage to a fresh file, and give what it printed and the
/// counters of each function by its name.
fn run_counting(
    ws: &Workspace,
    exe: &std::path::Path,
    args: &[&str],
) -> (String, BTreeMap<String, Vec<u64>>) {
    let file = ws.path("counted.cov");
    let _ = std::fs::remove_file(&file);
    let out = Command::new(exe)
        .args(args)
        .current_dir(&ws.root)
        .env("EBE_COVERAGE_FILE", &file)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let mut counts = BTreeMap::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        let name = words.next().unwrap().to_string();
        let n: usize = words.next().unwrap().parse().unwrap();
        let counters: Vec<u64> = words.map(|w| w.parse().unwrap()).collect();
        assert_eq!(counters.len(), n, "{line}");
        assert!(counts.insert(name, counters).is_none(), "registered twice: {line}");
    }
    (String::from_utf8_lossy(&out.stdout).into_owned(), counts)
}

fn named<'a>(counts: &'a BTreeMap<String, Vec<u64>>, part: &str) -> Option<&'a Vec<u64>> {
    let found: Vec<_> = counts.iter().filter(|(name, _)| name.contains(part)).collect();
    assert!(found.len() <= 1, "more than one function named like {part}: {found:?}");
    found.first().map(|(_, counters)| *counters)
}

#[test]
fn the_projects_own_functions_count_their_blocks() {
    let ws = project();
    // release builds too: LLVM copies small functions into the units that call them
    let builds = backends().into_iter().flat_map(|backend| {
        [BuildProfile::Dev, BuildProfile::Release].map(|profile| (backend, profile))
    });
    for (backend, profile) in builds {
        let what = format!("{backend:?} {profile:?}");
        let result = ws.engine().build_with(BuildOptions { profile, ..coverage(backend) });
        let exe = result.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &result)));
        let (stdout, counts) = run_counting(&ws, &exe, &[]);
        assert_eq!(stdout, "zero\npositive\npositive\n8 6\n", "{what}");

        let classify = named(&counts, "classify").unwrap_or_else(|| panic!("{what}: {counts:?}"));
        assert_eq!(classify[0], 3, "{what}: the entry block runs once a call: {classify:?}");
        assert!(classify.contains(&0), "{what}: `negative` never runs: {classify:?}");
        assert!(classify.iter().all(|&c| c <= 3), "{what}: {classify:?}");
        let main = named(&counts, "main").unwrap_or_else(|| panic!("{what}: {counts:?}"));
        assert_eq!(main[0], 1, "{what}: {main:?}");
        // closures count too
        assert_eq!(counts.len(), 3, "{what}: main, classify and the closure: {counts:?}");
        // what never runs registers nothing; dependencies and the core library are not counted
        assert!(named(&counts, "never").is_none(), "{what}");
        assert!(named(&counts, "area").is_none(), "{what}");
    }
}

#[test]
fn a_build_without_coverage_writes_nothing_and_keeps_its_objects() {
    let ws = project();
    let engine = ws.engine();
    let plain = engine.build();
    let exe = plain.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &plain)));
    let (stdout, counts) = run_counting(&ws, &exe, &[]);
    assert_eq!(stdout, "zero\npositive\npositive\n8 6\n");
    assert!(counts.is_empty(), "{counts:?}");

    // a build that counts goes to directories of its own, and leaves the plain one built
    let counted = engine.build_with(coverage(Backend::Cranelift));
    let counted_exe =
        counted.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &counted)));
    assert_ne!(exe, counted_exe);
    engine.reset_counters();
    let again = engine.build();
    assert_eq!(again.output.as_deref(), Some(exe.as_path()));
    assert_eq!(engine.counters().objects, 0, "the plain build's objects are still there");
}

#[test]
fn a_test_executable_writes_what_its_test_ran() {
    let ws = project();
    for backend in backends() {
        let result = ws.engine().build_tests(coverage(backend));
        let exe = result.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &result)));
        let (_, counts) = run_counting(&ws, &exe, &["0"]);
        let classify =
            named(&counts, "classify").unwrap_or_else(|| panic!("{backend:?}: {counts:?}"));
        assert_eq!(classify[0], 1, "{backend:?}: {classify:?}");
        assert!(
            named(&counts, "classifies_zero").is_none(),
            "{backend:?}: tests are not counted: {counts:?}"
        );
    }
}
