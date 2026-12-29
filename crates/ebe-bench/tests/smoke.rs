//! Keeps the benchmark projects honest without timing anything: both ports of every project
//! build, print the same thing, and still do after each of the edits the runner makes.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use ebe_bench::generate::{self, Kind, Shape};
use ebe_bench::project::{self, Project};
use ebe_bench::scenario::output_of;
use ebe_bench::tool::{Lang, Tools, variant};
use ebe_engine::{Engine, Severity};

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A fresh directory that is removed when the test is over.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("ebe-bench-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir.canonicalize().unwrap())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Build the Ebe port with the compiler of this workspace and run it.
fn run_ebe(engine: &Engine) -> String {
    let result = engine.build();
    let Some(program) = &result.output else {
        let mut problems = String::new();
        for (path, diagnostics) in &result.diagnostics {
            for d in diagnostics.iter().filter(|d| d.severity == Severity::Error) {
                problems.push_str(&format!("{}: {}\n", path.display(), d.message));
            }
        }
        panic!("the Ebe port does not build:\n{problems}{}", result.error.unwrap_or_default());
    };
    output_of(program).unwrap()
}

/// Build the Rust port the way the runner does and run it.
fn run_rust(tools: &Tools, dir: &Path) -> String {
    let dev = variant("cargo-dev-nodebug").unwrap();
    let out = tools.command(dev, dir).output().expect("cargo runs");
    assert!(
        out.status.success(),
        "the Rust port does not build:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    output_of(&tools.executable(dev, dir, "").unwrap()).unwrap()
}

/// Both ports print the same before and after every edit, and a body edit changes it.
fn check(project: &Project) {
    let tools = Tools { ebe: PathBuf::from("ebe"), cargo: PathBuf::from("cargo") };
    let engine = Engine::open(&project.ebe.dir).unwrap();
    let rust = &project.rust.dir;

    let original = run_ebe(&engine);
    if let Some(expected) = &project.expected {
        assert_eq!(&original, expected, "{}: the Ebe port", project.name);
    }
    assert_eq!(run_rust(&tools, rust), original, "{}: the Rust port", project.name);

    project.ebe.edit_body(7).unwrap();
    project.rust.edit_body(7).unwrap();
    let edited = run_ebe(&engine);
    assert_ne!(edited, original, "{}: the body edit must change the output", project.name);
    assert_eq!(run_rust(&tools, rust), edited, "{}: after the body edit", project.name);

    project.ebe.edit_api(3).unwrap();
    project.rust.edit_api(3).unwrap();
    assert_eq!(run_ebe(&engine), edited, "{}: the Ebe port after the API edit", project.name);
    assert_eq!(
        run_rust(&tools, rust),
        edited,
        "{}: the Rust port after the API edit",
        project.name
    );

    project.ebe.restore().unwrap();
    assert_eq!(run_ebe(&engine), original, "{}: restored", project.name);
}

fn check_committed(name: &str) {
    let scratch = Scratch::new();
    project::copy_tree(&repository().join("benchmarks").join("projects").join(name), &scratch.0)
        .unwrap();
    check(&Project::open(name, &scratch.0, false).unwrap());
}

fn check_generated(name: &'static str, kind: Kind) {
    let scratch = Scratch::new();
    generate::write(&Shape { name, kind }, &scratch.0).unwrap();
    let project = Project::open(name, &scratch.0, true).unwrap();
    assert!(project.ebe.lines > 100 && project.rust.lines >= project.ebe.lines, "{name}");
    check(&project);
}

#[test]
fn every_committed_project_is_covered() {
    let names = project::list(&repository().join("benchmarks").join("projects")).unwrap();
    assert_eq!(names, ["hello", "interp", "wordfreq", "workspace"]);
    for name in names {
        let root = repository().join("benchmarks").join("projects").join(name);
        assert!(root.join("expected.txt").is_file(), "{}", root.display());
        assert!(root.join(Lang::Rust.dir()).join("Cargo.toml").is_file(), "{}", root.display());
    }
}

#[test]
fn hello() {
    check_committed("hello");
}

#[test]
fn wordfreq() {
    check_committed("wordfreq");
}

#[test]
fn interp() {
    check_committed("interp");
}

#[test]
fn workspace() {
    check_committed("workspace");
}

/// The allocator programs print the same with every allocator.
#[test]
fn allocator_programs() {
    let scratch = Scratch::new();
    project::copy_tree(&repository().join("benchmarks").join("alloc"), &scratch.0).unwrap();
    let engine = Engine::open(&scratch.0).unwrap();
    let result = engine.build();
    let program = result.output.expect("the allocator programs build");
    for (name, _) in ebe_bench::alloc::PROGRAMS {
        let printed = ebe_bench::alloc::ALLOCATORS.map(|allocator| {
            let out = std::process::Command::new(&program)
                .arg(name)
                .env("EBE_ALLOC", allocator)
                .output()
                .unwrap();
            assert!(out.status.success(), "{name} with {allocator}");
            String::from_utf8_lossy(&out.stdout).into_owned()
        });
        assert!(
            !printed[0].is_empty() && printed[0] == printed[1] && printed[0] == printed[2],
            "{name}: {printed:?}"
        );
    }
}

// The generated shapes at a fraction of their benchmark size: the templates are the same.

#[test]
fn generated_packages() {
    check_generated("gen-wide-test", Kind::Wide { packages: 3, files: 2, groups: 2 });
}

#[test]
fn generated_types() {
    check_generated("gen-generic-test", Kind::Generic { packages: 2, types: 3 });
}

#[test]
fn generated_libraries() {
    check_generated("gen-deps-test", Kind::Deps { files: 2, groups: 2 });
}

#[test]
fn generated_game() {
    check_generated("gen-game-test", Kind::Layered { packages: 3, files: 2, groups: 2 });
}
