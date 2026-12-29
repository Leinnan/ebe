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
            ("src/main.ebe", "use outer;\nfn main() { println(\"{}\", outer::twice(4)); }\n"),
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
    // each at the entry that names the dependency (line 5 of the manifest written below),
    // or at the top of the manifest when it is about no entry that can be pointed at
    let cases: &[(&str, &str)] = &[
        (
            "missing = { path = \"deps/missing\" }",
            "ebe.toml:5: Error: dependency `missing`: directory `deps/missing` does not exist",
        ),
        (
            "other = { path = \"deps/geo\" }",
            "ebe.toml:5: Error: dependency `other` points at package `geo`; the dependency name \
             must match the package name",
        ),
        (
            "core = { path = \"deps/geo\" }",
            "ebe.toml:1: Error: a dependency cannot be named `core`",
        ),
        (
            "app = { path = \".\" }",
            "ebe.toml:5: Error: dependency `app` points at the project itself",
        ),
        (
            "empty = { path = \"deps/empty\" }",
            "ebe.toml:5: Error: dependency `empty` has no `src` directory",
        ),
        ("bare = { path = \"deps/bare\" }", "ebe.toml:5: Error: dependency `bare`: cannot read"),
    ];
    for (dependency, expected) in cases {
        let ws = workspace();
        ws.write("deps/empty/ebe.toml", "[package]\nname = \"empty\"\n");
        ws.write("deps/bare/readme.txt", "no manifest here\n");
        ws.write("src/main.ebe", "fn main() {}\n");
        ws.write(
            "ebe.toml",
            &format!("[package]\nname = \"app\"\n\n[dependencies]\n{dependency}\n"),
        );
        let text = failure(&ws);
        assert!(text.contains(expected), "expected `{expected}` in:\n{text}");
    }
}

/// One cause is one error, at the line of the entry: a dependency whose directory is missing
/// was reported at the top of the manifest, and a second time for the default features it
/// was not there to have.
#[test]
fn a_missing_dependency_is_one_error_at_its_entry() {
    let ws = workspace();
    ws.write("src/main.ebe", "fn main() {}\n");
    ws.write(
        "ebe.toml",
        "[package]\nname = \"app\"\n\n[dependencies]\ngeo = { path = \"deps/geo\" }\n\n# not there\ngone = { path = \"deps/gone\" }\n\n\
         [dependencies.lost]\npath = \"deps/lost\"\n\n[dev-dependencies]\n\"away\".path = \"deps/away\"\n",
    );
    let text = failure(&ws);
    let errors: Vec<&str> = text.lines().filter(|line| line.contains("Error:")).collect();
    assert_eq!(
        errors,
        [
            "ebe.toml:8: Error: dependency `gone`: directory `deps/gone` does not exist",
            "ebe.toml:10: Error: dependency `lost`: directory `deps/lost` does not exist",
            "ebe.toml:14: Error: dev-dependency `away`: directory `deps/away` does not exist",
        ],
        "{text}"
    );
}

/// A table or a key of `[package]` that the manifest does not have is an error that names
/// it, at its line, with the name it is likely meant to be. A misspelt `[dependecies]` was
/// left out without a word.
#[test]
fn unknown_tables_and_package_keys_are_errors() {
    let ws = workspace();
    let open = |manifest: &str| {
        ws.write("ebe.toml", manifest);
        ebe_engine::Engine::open(&ws.root).err().expect("the manifest is invalid")
    };
    let error = open("[package]\nname = \"app\"\n\n[dependecies]\ngeo = { path = \"deps/geo\" }\n");
    assert!(
        error.contains("line 4")
            && error.contains("unknown field `dependecies`")
            && error.contains("did you mean `dependencies`?"),
        "{error}"
    );
    let error = open("[package]\nname = \"app\"\n\n[feature]\nfast = []\n");
    assert!(
        error.contains("unknown field `feature`") && error.contains("did you mean `features`?"),
        "{error}"
    );
    let error = open("[package]\nname = \"app\"\n\n[natve]\nsources = [\"a.c\"]\n");
    assert!(error.contains("did you mean `native`?"), "{error}");
    let error = open("[package]\nname = \"app\"\n\n[wibble]\nx = 1\n");
    assert!(
        error.contains("unknown field `wibble`, expected one of `package`, `dependencies`")
            && !error.contains("did you mean"),
        "{error}"
    );
    let error = open("[package]\nname = \"app\"\nversoin = \"0.1.0\"\n");
    assert!(
        error.contains("line 3")
            && error.contains("unknown field `versoin`")
            && error.contains("did you mean `version`?"),
        "{error}"
    );
    let error = open("[package]\nname = \"app\"\nedition = \"2024\"\n");
    assert!(
        error.contains("unknown field `edition`, expected one of `name`, `version`, `description`"),
        "{error}"
    );

    // a running engine shows it at the line, once, without the parser's picture of it
    ws.write("ebe.toml", APP);
    let engine = ws.engine();
    assert!(engine.build().output.is_some());
    ws.write("ebe.toml", "[package]\nname = \"app\"\n\n[dependencies]\ngeo = { path = \"deps/geo\" }\n\n[dev-dependancies]\n");
    let text = render(&ws.root, &engine.build());
    assert!(
        text.contains("ebe.toml:7: Error: invalid")
            && text.contains("unknown field `dev-dependancies`"),
        "{text}"
    );
    assert!(
        text.contains("did you mean `dev-dependencies`?") && !text.contains("TOML parse error"),
        "{text}"
    );
}

#[test]
fn a_git_dependency_that_is_not_fetched_says_so() {
    let ws = workspace();
    ws.write(
        "ebe.toml",
        "[package]\nname = \"app\"\n\n[dependencies]\ngeo = { git = \"https://example.com/geo\" }\n",
    );
    let text = failure(&ws);
    assert!(
        text.contains(
            "dependency `geo` from `https://example.com/geo` is not fetched yet; run `ebe fetch`"
        ),
        "{text}"
    );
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
            (
                "deps/a/ebe.toml",
                "[package]\nname = \"a\"\n\n[dependencies]\nb = { path = \"../b\" }\n",
            ),
            ("deps/a/src/a.ebe", "pub fn a() {}\n"),
            (
                "deps/b/ebe.toml",
                "[package]\nname = \"b\"\n\n[dependencies]\na = { path = \"../a\" }\n",
            ),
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
        text.contains(
            "ebe.toml:1: Error: the directory `src/geo` conflicts with the dependency `geo`"
        ),
        "{text}"
    );

    let ws = Workspace::new(&[
        ("src/main.ebe", "fn main() {}\n"),
        ("src/core/extra.ebe", "fn f() {}\n"),
    ]);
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
    ws.write(
        "deps/geo/src/geo.ebe",
        &GEO.replace("pub fn origin() -> Point", "pub fn origin(n: i32) -> Point"),
    );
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
    assert!(
        text.contains("ebe.toml:1: Error: invalid") && !text.contains("TOML parse error at line"),
        "{text}"
    );
    ws.write("ebe.toml", APP);
    ws.write("deps/geo/src/geo.ebe", GEO);
    let result = engine.build();
    assert!(result.output.is_some(), "{}", render(&ws.root, &result));
}

/// A dependency reached through a symbolic link is the package the link names now: naming
/// another directory changes no manifest and no file, and the build used to stay as it was.
#[cfg(unix)]
#[test]
fn a_symbolic_link_to_a_dependency_that_names_another_directory_is_followed() {
    let main = "use lib;\nfn main() {\n    let s = lib::make();\n    println(\"{} size {}\", lib::show(&s), size_of::<lib::S>());\n}\n";
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[dependencies]\nlib = { path = \"deps/current\" }\n",
        &[
            ("src/main.ebe", main),
            ("deps/one/ebe.toml", "[package]\nname = \"lib\"\n"),
            (
                "deps/one/src/lib.ebe",
                "pub struct S { pub a: i32 }\npub fn make() -> S { S { a: 1 } }\n\
                 pub fn show(s: &S) -> String { format(\"one {}\", s.a) }\n",
            ),
            ("deps/two/ebe.toml", "[package]\nname = \"lib\"\n"),
            (
                "deps/two/src/lib.ebe",
                "pub struct S { pub pad: i64, pub a: i32 }\npub fn make() -> S { S { pad: 0, a: 2 } }\n\
                 pub fn show(s: &S) -> String { format(\"two {} {}\", s.pad, s.a) }\npub fn only_two() {}\n",
            ),
        ],
    );
    let link = ws.path("deps/current");
    let point_at = |target: &str| {
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(target, &link).unwrap();
    };
    let run = |engine: &ebe_engine::Engine| {
        let result = engine.build();
        let exe = result.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &result)));
        String::from_utf8(std::process::Command::new(exe).output().unwrap().stdout).unwrap()
    };
    point_at("one");
    let engine = ws.engine();
    assert_eq!(run(&engine), "one 1 size 4\n");

    // the engine that built the first one
    point_at("two");
    assert_eq!(run(&engine), "two 0 2 size 16\n");
    drop(engine);

    // one that starts after the link changed, with what the last left in the cache
    point_at("one");
    assert_eq!(run(&ws.engine()), "one 1 size 4\n");

    // and what a build from nothing makes of it
    point_at("two");
    let warm = run(&ws.engine());
    std::fs::remove_dir_all(ws.path(".ebe")).unwrap();
    assert_eq!(run(&ws.engine()), warm);
    assert_eq!(warm, "two 0 2 size 16\n");

    // a check sees the package the link names as well
    ws.write("src/main.ebe", "use lib;\nfn main() { lib::only_two(); }\n");
    let engine = ws.engine();
    let check = || {
        engine.sync_disk();
        render(
            &ws.root,
            &ebe_engine::BuildResult {
                diagnostics: engine.diagnostics(ebe_engine::View::Disk),
                ..Default::default()
            },
        )
    };
    assert_eq!(check(), "");
    point_at("one");
    let text = check();
    assert!(text.contains("src/main.ebe:2: Error:") && text.contains("only_two"), "{text}");
    point_at("two");
    assert_eq!(check(), "");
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

#[test]
fn a_projects_own_sources_may_name_it_as_its_users_do() {
    // `use app::shapes;` inside app, as the sources of a package such as imgui say
    // `use imgui::sys;`, so they check and their doc examples build in the package itself
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n",
        &[
            (
                "src/main.ebe",
                "use app;\nuse app::seven;\nuse app::shapes::corner;\n\nfn main() { println(\"{} {} {} {}\", corner(2).x, app::seven(), seven(), app::shapes::corner(3).y); }\n\npub fn seven() -> i32 { 7 }\n",
            ),
            ("src/geom/geom.ebe", "#[copy]\npub struct Point { pub x: i32, pub y: i32 }\n"),
            (
                "src/shapes/shapes.ebe",
                "use app::geom::Point;\n\npub fn corner(size: i32) -> Point { Point { x: size, y: size } }\n",
            ),
        ],
    );
    assert_eq!(run_workspace(&ws).stdout, "2 7 7 3\n");

    // the name follows the manifest
    ws.write("ebe.toml", "[package]\nname = \"other\"\n");
    let text = failure(&ws);
    assert!(text.contains("src/shapes/shapes.ebe:1: Error: unknown package `app`"), "{text}");
}

#[test]
fn a_dependency_of_the_projects_own_name_keeps_it() {
    // a project named `geo` that depends on another `geo`: `geo::` is the dependency's
    let ws = workspace();
    ws.write(
        "ebe.toml",
        "[package]\nname = \"geo\"\n\n[dependencies]\ngeo = { path = \"deps/geo\" }\n",
    );
    assert_eq!(run_workspace(&ws).stdout, "7 Point { x: 0, y: 0 } 4\n");
}

/// What `ebe check` reports, examples and tests included.
fn checked(ws: &Workspace) -> String {
    let diagnostics = ws.engine().diagnostics(ebe_engine::View::Disk);
    render(&ws.root, &ebe_engine::BuildResult { diagnostics, ..Default::default() })
}

// `prices` has a private function that nothing uses, for the examples to name
const SHOP: &str = "[package]\nname = \"shop\"\n\n[lints]\ndead-code = \"allow\"\n";

const PRICES: &str = "#[copy]\npub struct Price { pub cents: i32 }\n\npub fn price(cents: i32) -> Price { Price { cents } }\n\nfn discount() -> i32 { 10 }\n";

fn shop() -> Workspace {
    Workspace::with_manifest(
        SHOP,
        &[
            (
                "src/main.ebe",
                "use shop::prices;\n\nfn main() { println(\"{}\", prices::price(250).cents); }\n",
            ),
            ("src/prices/prices.ebe", PRICES),
            // an example of one file, and one of a directory with a package of its own
            (
                "examples/receipt.ebe",
                "use shop::prices;\n\nfn main() { println(\"{}\", prices::price(99).cents); }\n",
            ),
            (
                "examples/till/main.ebe",
                "use drawer;\nuse shop::prices::{Price, price};\n\nfn main() {\n    let p: Price = price(drawer::float());\n    println(\"{}\", p.cents);\n}\n",
            ),
            ("examples/till/drawer/drawer.ebe", "pub fn float() -> i32 { 5000 }\n"),
        ],
    )
}

#[test]
fn an_example_uses_the_package_as_its_users_do() {
    let ws = shop();
    assert_eq!(checked(&ws), "");
    assert_eq!(run_workspace(&ws).stdout, "250\n");

    // only by its name, and only what it makes public
    ws.write(
        "examples/receipt.ebe",
        "use prices;\nuse shop::prices as p;\nuse till;\n\nfn main() { println(\"{}\", p::discount()); }\n",
    );
    let text = checked(&ws);
    assert!(text.contains("examples/receipt.ebe:1: Error: package `prices` is not a dependency of this project; add it to `[dependencies]` in ebe.toml, or, for the package's own code, name it as its users do: `use shop::prices`"), "{text}");
    assert!(text.contains("examples/receipt.ebe:3: Error: unknown package `till`"), "{text}");
    assert!(
        text.contains("examples/receipt.ebe:5: Error: `discount` is private to package `prices`"),
        "{text}"
    );
    // the program is built without its examples, so what is wrong in them does not stop it
    assert_eq!(run_workspace(&ws).stdout, "250\n");
}

#[test]
fn nothing_imports_an_example() {
    let ws = shop();
    ws.write("src/main.ebe", "use shop::examples::till;\n\nfn main() {}\n");
    let text = failure(&ws);
    assert!(text.contains("src/main.ebe:1: Error: `shop::examples::till` is the example `till`, and an example cannot be imported"), "{text}");
    ws.write("src/main.ebe", "fn main() {}\n");
    ws.write("examples/receipt.ebe", "use examples::till;\n\nfn main() {}\n");
    assert!(
        checked(&ws)
            .contains("examples/receipt.ebe:1: Error: `examples::till` is the example `till`"),
        "{}",
        checked(&ws)
    );

    // one name, two examples
    ws.write("examples/receipt.ebe", "fn main() {}\n");
    ws.write("examples/till.ebe", "fn main() {}\n");
    assert!(checked(&ws).contains("ebe.toml:1: Error: the example `till` is both `examples/till.ebe` and the directory `examples/till`; keep one"), "{}", checked(&ws));
}

/// A package of helpers for the shop's examples, which depends on the shop: a dev-dependency
/// that depends on the project back, as imgui_sdl3 is for imgui.
const LEDGER_MANIFEST: &str =
    "[package]\nname = \"ledger\"\n\n[dependencies]\nshop = { path = \"../..\" }\n";

const LEDGER: &str = "use shop::prices::{Price, price};\n\npub fn total(prices: Vec<Price>) -> Price {\n    let mut cents = 0;\n    for p in prices.iter() {\n        cents = cents + p.cents;\n    }\n    price(cents)\n}\n";

#[test]
fn a_dev_dependency_may_depend_on_the_project_back() {
    let ws = shop();
    ws.write(
        "ebe.toml",
        &format!("{SHOP}\n[dev-dependencies]\nledger = {{ path = \"deps/ledger\" }}\n"),
    );
    ws.write("deps/ledger/ebe.toml", LEDGER_MANIFEST);
    ws.write("deps/ledger/src/ledger.ebe", LEDGER);
    // the shop's `Price` and the one the ledger knows are one type: the shop is built once
    ws.write(
        "examples/receipt.ebe",
        "use ledger;\nuse shop::prices::{Price, price};\n\nfn main() {\n    let mut all = Vec::new();\n    all.push(price(1));\n    all.push(price(2));\n    let t: Price = ledger::total(all);\n    println(\"{}\", t.cents);\n}\n",
    );
    assert_eq!(checked(&ws), "");
    // a test file may use it too, from a package it does not use
    ws.write("src/sums/sums.ebe", "pub fn two() -> i32 { 2 }\n");
    ws.write(
        "src/sums/sums_test.ebe",
        "use ledger;\nuse shop::prices::price;\n\n#[test]\nfn totals() {\n    let mut all = Vec::new();\n    all.push(price(two()));\n    all.push(price(1));\n    assert_eq(ledger::total(all).cents, 3);\n}\n",
    );
    assert_eq!(checked(&ws), "");

    // the program's own code may not
    ws.write("src/sums/sums.ebe", "use ledger;\n\npub fn two() -> i32 { 2 }\n");
    let text = failure(&ws);
    assert!(text.contains("src/sums/sums.ebe:1: Error: package `ledger` is a dev-dependency of this project, which only its examples, tests (`_test.ebe` files) and doc examples may use"), "{text}");

    // and it is no part of the program: it builds without it
    ws.write("src/sums/sums.ebe", "pub fn two() -> i32 { 2 }\n");
    assert_eq!(run_workspace(&ws).stdout, "250\n");
}
