//! Path dependencies declared in `ebe.toml`.

mod common;

use common::{Workspace, render, run_workspace};
use ebe_ide::IdeEngine;

const APP: &str = "[package]\nname = \"app\"\n\n[dependencies]\ngeo = { path = \"deps/geo\" }\n";

const GEO_MANIFEST: &str = "[package]\nname = \"geo\"\nversion = \"0.1.0\"\n";

const GEO: &str = r#"
#[copy]
pub struct Point { pub x: i32, pub y: i32 }

impl Point {
    pub fn manhattan(&self) -> i32 { abs(self.x) + abs(self.y) }
}

fn abs(v: i32) -> i32 { if v < 0 { 0 - v } else { v } }

pub fn origin() -> Point { Point { x: 0, y: 0 } }
"#;

const SHAPES: &str = r#"
use geo::Point;

pub fn corner(size: i32) -> Point { Point { x: size, y: size } }
"#;

const MAIN: &str = r#"
use geo;
use geo::Point;
use geo::shapes::corner;

fn main() {
    let p = Point { x: 3, y: -4 };
    println("{} {} {}", p.manhattan(), geo::origin(), corner(2).manhattan());
}
"#;

fn workspace() -> Workspace {
    Workspace::with_manifest(
        APP,
        &[
            ("src/main.ebe", MAIN),
            ("deps/geo/ebe.toml", GEO_MANIFEST),
            ("deps/geo/src/geo.ebe", GEO),
            ("deps/geo/src/shapes/shapes.ebe", SHAPES),
        ],
    )
}

fn failure(ws: &Workspace) -> String {
    let result = ws.engine().build();
    assert!(result.output.is_none(), "expected the build to fail");
    render(&ws.root, &result)
}

#[test]
fn a_dependency_is_imported_by_name() {
    let ws = workspace();
    let out = run_workspace(&ws);
    assert_eq!(out.stdout, "7 Point { x: 0, y: 0 } 4\n");
}

#[test]
fn private_items_of_a_dependency_stay_private() {
    let ws = workspace();
    ws.write("src/main.ebe", "use geo;\nfn main() { println(\"{}\", geo::abs(1)); }\n");
    let text = failure(&ws);
    assert!(text.contains("src/main.ebe:2: Error: `abs` is private to package `geo`"), "{text}");
}

#[test]
fn errors_inside_a_dependency_point_at_its_files() {
    let ws = workspace();
    ws.write("deps/geo/src/geo.ebe", "pub fn origin() -> i32 { true }\n");
    ws.write("src/main.ebe", "use geo;\nfn main() { println(\"{}\", geo::origin()); }\n");
    let text = failure(&ws);
    assert!(text.contains("deps/geo/src/geo.ebe:1: Error:"), "{text}");
}

#[test]
fn transitive_dependencies_must_be_declared_to_be_imported() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[dependencies]\nouter = { path = \"deps/outer\" }\n",
        &[
            (
                "src/main.ebe",
                "use outer;\nfn main() { println(\"{}\", outer::twice(4)); }\n",
            ),
            (
                "deps/outer/ebe.toml",
                "[package]\nname = \"outer\"\n\n[dependencies]\ninner = { path = \"../inner\" }\n",
            ),
            (
                "deps/outer/src/outer.ebe",
                "use inner;\npub fn twice(v: i32) -> i32 { inner::double(v) }\n",
            ),
            ("deps/inner/ebe.toml", "[package]\nname = \"inner\"\n"),
            ("deps/inner/src/inner.ebe", "pub fn double(v: i32) -> i32 { v * 2 }\n"),
        ],
    );
    assert_eq!(run_workspace(&ws).stdout, "8\n");

    // the project did not declare `inner` itself
    ws.write("src/main.ebe", "use inner;\nfn main() { println(\"{}\", inner::double(4)); }\n");
    let text = failure(&ws);
    assert!(
        text.contains(
            "src/main.ebe:1: Error: package `inner` is not a dependency of this project; add it to \
             `[dependencies]` in ebe.toml"
        ),
        "{text}"
    );
}

#[test]
fn a_dependency_cannot_import_the_projects_packages() {
    let ws = workspace();
    ws.write("src/local/local.ebe", "pub fn one() -> i32 { 1 }\n");
    ws.write("deps/geo/src/geo.ebe", "use local;\npub fn origin() -> i32 { local::one() }\n");
    ws.write("deps/geo/src/shapes/shapes.ebe", "pub fn unused() {}\n");
    ws.write("src/main.ebe", "use geo;\nfn main() { println(\"{}\", geo::origin()); }\n");
    let text = failure(&ws);
    assert!(
        text.contains(
            "deps/geo/src/geo.ebe:1: Error: package `local` is not a dependency of `geo`; add it to \
             `[dependencies]` in its ebe.toml"
        ),
        "{text}"
    );
}

#[test]
fn manifest_problems_are_reported_on_the_manifest() {
    let cases: &[(&str, &str)] = &[
        (
            "missing = { path = \"deps/missing\" }",
            "ebe.toml:1: Error: dependency `missing`: directory `deps/missing` does not exist",
        ),
        (
            "other = { path = \"deps/geo\" }",
            "ebe.toml:1: Error: dependency `other` points at package `geo`; the dependency name \
             must match the package name",
        ),
        ("core = { path = \"deps/geo\" }", "ebe.toml:1: Error: a dependency cannot be named `core`"),
        ("app = { path = \".\" }", "ebe.toml:1: Error: dependency `app` points at the project itself"),
        (
            "empty = { path = \"deps/empty\" }",
            "ebe.toml:1: Error: dependency `empty` has no `src` directory",
        ),
        (
            "bare = { path = \"deps/bare\" }",
            "ebe.toml:1: Error: dependency `bare`: cannot read",
        ),
    ];
    for (dependency, expected) in cases {
        let ws = workspace();
        ws.write("deps/empty/ebe.toml", "[package]\nname = \"empty\"\n");
        ws.write("deps/bare/readme.txt", "no manifest here\n");
        ws.write("src/main.ebe", "fn main() {}\n");
        ws.write("ebe.toml", &format!("[package]\nname = \"app\"\n\n[dependencies]\n{dependency}\n"));
        let text = failure(&ws);
        assert!(text.contains(expected), "expected `{expected}` in:\n{text}");
    }
}

#[test]
fn a_git_dependency_that_is_not_fetched_says_so() {
    let ws = workspace();
    ws.write(
        "ebe.toml",
        "[package]\nname = \"app\"\n\n[dependencies]\ngeo = { git = \"https://example.com/geo\" }\n",
    );
    let text = failure(&ws);
    assert!(text.contains("dependency `geo` from `https://example.com/geo` is not fetched yet; run `ebe fetch`"), "{text}");
    ws.write("ebe.toml", "[package]\nname = \"app\"\n\n[dependencies]\ngeo = { svn = \"x\" }\n");
    let error = ebe_engine::Engine::open(&ws.root).err().expect("the manifest is invalid");
    assert!(error.contains("invalid") && error.contains("ebe.toml"), "{error}");
}

#[test]
fn dependency_cycles_and_conflicting_paths_are_errors() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[dependencies]\na = { path = \"deps/a\" }\n",
        &[
            ("src/main.ebe", "fn main() {}\n"),
            ("deps/a/ebe.toml", "[package]\nname = \"a\"\n\n[dependencies]\nb = { path = \"../b\" }\n"),
            ("deps/a/src/a.ebe", "pub fn a() {}\n"),
            ("deps/b/ebe.toml", "[package]\nname = \"b\"\n\n[dependencies]\na = { path = \"../a\" }\n"),
            ("deps/b/src/b.ebe", "pub fn b() {}\n"),
        ],
    );
    let text = failure(&ws);
    assert!(text.contains("deps/b/ebe.toml:1: Error: dependency cycle: a -> b -> a"), "{text}");

    // two manifests that disagree about where `b` lives
    ws.write("deps/b/ebe.toml", "[package]\nname = \"b\"\n");
    ws.write("deps/b2/ebe.toml", "[package]\nname = \"b\"\n");
    ws.write("deps/b2/src/b.ebe", "pub fn b() {}\n");
    ws.write(
        "ebe.toml",
        "[package]\nname = \"app\"\n\n[dependencies]\na = { path = \"deps/a\" }\nb = { path = \"deps/b2\" }\n",
    );
    let text = failure(&ws);
    assert!(text.contains("dependency `b` resolves to two different directories"), "{text}");
}

#[test]
fn a_source_directory_cannot_shadow_a_dependency() {
    let ws = workspace();
    ws.write("src/geo/local.ebe", "pub fn local() {}\n");
    let text = failure(&ws);
    assert!(
        text.contains("ebe.toml:1: Error: the directory `src/geo` conflicts with the dependency `geo`"),
        "{text}"
    );

    let ws = Workspace::new(&[("src/main.ebe", "fn main() {}\n"), ("src/core/extra.ebe", "fn f() {}\n")]);
    let text = failure(&ws);
    assert!(text.contains("the directory `src/core` conflicts with the core library"), "{text}");
}

#[test]
fn manifest_and_dependency_edits_are_picked_up_by_a_running_engine() {
    let ws = Workspace::new(&[
        ("src/main.ebe", MAIN),
        ("deps/geo/ebe.toml", GEO_MANIFEST),
        ("deps/geo/src/geo.ebe", GEO),
        ("deps/geo/src/shapes/shapes.ebe", SHAPES),
    ]);
    let engine = ws.engine();
    let text = render(&ws.root, &engine.build());
    assert!(text.contains("unknown package `geo`"), "{text}");

    // declaring the dependency takes effect without reopening the engine
    ws.write("ebe.toml", APP);
    let result = engine.build();
    assert!(result.output.is_some(), "{}", render(&ws.root, &result));

    // an edit inside the dependency re-checks the code that uses it
    ws.write("deps/geo/src/geo.ebe", &GEO.replace("pub fn origin() -> Point", "pub fn origin(n: i32) -> Point"));
    let text = render(&ws.root, &engine.build());
    assert!(text.contains("src/main.ebe:8: Error:"), "{text}");

    // a dependency that does not exist yet is picked up when it appears
    ws.write("ebe.toml", &format!("{APP}later = {{ path = \"deps/later\" }}\n"));
    let text = render(&ws.root, &engine.build());
    assert!(text.contains("dependency `later`: directory `deps/later` does not exist"), "{text}");
    ws.write("deps/later/ebe.toml", "[package]\nname = \"later\"\n");
    let text = render(&ws.root, &engine.build());
    assert!(text.contains("dependency `later` has no `src` directory"), "{text}");
    ws.write("deps/later/src/later.ebe", "pub fn later() {}\n");
    let text = render(&ws.root, &engine.build());
    assert!(!text.contains("later"), "{text}");

    // an unreadable manifest is an error, and the engine recovers once it is fixed
    ws.write("ebe.toml", "[package\n");
    let text = render(&ws.root, &engine.build());
    assert!(text.contains("ebe.toml:1: Error: invalid"), "{text}");
    ws.write("ebe.toml", APP);
    ws.write("deps/geo/src/geo.ebe", GEO);
    let result = engine.build();
    assert!(result.output.is_some(), "{}", render(&ws.root, &result));
}

#[test]
fn dependency_files_map_to_their_real_location() {
    let ws = workspace();
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    let offset = MAIN.find("origin").unwrap() as u32;
    let target = engine.definition(&main, offset).expect("definition");
    assert_eq!(target.path, ws.path("deps/geo/src/geo.ebe"));
    // formatting everything never touches a dependency
    assert!(engine.source_files().iter().all(|p| p.starts_with(ws.path("src"))));
}
