//! Package groups: a directory with a `mod.ebe` in it holds files of the package around it
//! instead of being a package of its own.

mod common;

use common::{Workspace, render, run_workspace};
use ebe_engine::View;

/// The project's build fails, as `path:line: Severity: message` lines.
fn failure(ws: &Workspace) -> String {
    let result = ws.engine().build();
    assert!(result.output.is_none(), "expected the build to fail");
    render(&ws.root, &result)
}

fn grouped() -> Workspace {
    Workspace::new(&[
        (
            "src/main.ebe",
            "use helper;\nfn main() { println(\"{}\", helper::twice(21)); }\n",
        ),
        (
            "src/helper/mod.ebe",
            "// The helper's files, one package.\n",
        ),
        (
            "src/helper/deep/mod.ebe",
            "// Deeper still: the same package.\n",
        ),
        (
            "src/helper/deep/math.ebe",
            "pub fn twice(v: i32) -> i32 { v * 2 }\n",
        ),
    ])
}

#[test]
fn a_group_hands_its_files_to_the_package_above() {
    assert_eq!(run_workspace(&grouped()).stdout, "42\n");
}

#[test]
fn without_the_marker_a_subdirectory_is_a_package_of_its_own() {
    let ws = Workspace::new(&[
        (
            "src/main.ebe",
            "use helper;\nfn main() { println(\"{}\", helper::twice(21)); }\n",
        ),
        ("src/helper/helper.ebe", "pub fn one() -> i32 { 1 }\n"),
        (
            "src/helper/deep/math.ebe",
            "pub fn twice(v: i32) -> i32 { v * 2 }\n",
        ),
    ]);
    let text = failure(&ws);
    assert!(
        text.contains("twice"),
        "the subdirectory's item is not the package's: {text}"
    );
}

#[test]
fn a_group_preserves_the_same_packages_in_a_dependency() {
    let source = "use helper::wire;\nfn main() { println(\"{}\", wire::sum(3, 4)); }\n";
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[dependencies]\nhelper = { path = \"deps/helper\" }",
        &[
            ("src/main.ebe", source),
            ("deps/helper/ebe.toml", "[package]\nname = \"helper\"\n"),
            ("deps/helper/src/main.ebe", source),
            ("deps/helper/src/wire/mod.ebe", "// Top-level package source.\n"),
            ("deps/helper/src/wire/math/mod.ebe", "// Group marker.\n"),
            ("deps/helper/src/wire/math/sum.ebe", "pub fn sum(a: i32, b: i32) -> i32 { a + b }\n"),
        ],
    );
    let standalone = ebe_engine::Engine::open(&ws.path("deps/helper")).unwrap();
    let result = standalone.build();
    assert!(result.output.is_some(), "{}", render(&ws.path("deps/helper"), &result));
    assert_eq!(run_workspace(&ws).stdout, "7\n");
}

#[test]
fn a_marker_in_a_package_root_is_a_source_file() {
    let ws = Workspace::new(&[
        (
            "src/main.ebe",
            "use helper;\nfn main() { println(\"{}\", helper::three()); }\n",
        ),
        ("src/helper/mod.ebe", "pub const N: i32 = 3;\n"),
        ("src/helper/helper.ebe", "pub fn three() -> i32 { N }\n"),
    ]);
    // `src/helper` is the package `helper`, so its `mod.ebe` is a file of `helper`, and the
    // package is not merged into the root one.
    assert_eq!(run_workspace(&ws).stdout, "3\n");
}

#[test]
fn a_group_file_belongs_to_the_package_above() {
    let ws = grouped();
    let engine = ws.engine();
    assert!(engine.build().output.is_some(), "the project builds");
    let session = engine.session(View::Disk);
    assert_eq!(session.package_of("src/helper/deep/math.ebe"), "helper");
    assert_eq!(session.package_of("src/helper/mod.ebe"), "helper");
    assert_eq!(session.package_of("src/main.ebe"), "");
}

#[test]
fn adding_and_removing_a_marker_updates_warm_packages() {
    let ws = Workspace::new(&[
        ("src/main.ebe", "use helper;\nfn main() { println(\"{}\", helper::twice(2)); }\n"),
        ("src/helper/helper.ebe", "pub fn one() -> i32 { 1 }\n"),
        ("src/helper/deep/math.ebe", "pub fn twice(v: i32) -> i32 { v * 2 }\n"),
    ]);
    let engine = ws.engine();
    assert!(engine.build().output.is_none(), "`helper::twice` is another package's");
    // the same engine, so the new marker has to reach the scan and the packages
    ws.write("src/helper/deep/mod.ebe", "// a group now\n");
    let result = engine.build();
    assert!(result.output.is_some(), "{}", render(&ws.root, &result));
    drop(engine);

    let engine = ws.engine();
    assert!(engine.build().output.is_some(), "the grouped build survives reopening");
    std::fs::remove_file(ws.path("src/helper/deep/mod.ebe")).unwrap();
    let result = engine.build();
    assert!(result.output.is_none() && render(&ws.root, &result).contains("twice"));
    assert_eq!(engine.session(View::Disk).package_of("src/helper/deep/math.ebe"), "helper/deep");
    drop(engine);
    assert!(ws.engine().build().output.is_none(), "the split survives reopening");
}

#[test]
fn an_unmarked_directory_interrupts_a_chain_of_groups() {
    let groups = ebe_engine::Groups::of([
        "src/game/rules/mod.ebe",
        "src/game/rules/weapons/swords/mod.ebe",
    ]);
    assert_eq!(groups.package_of("src/game/rules/damage.ebe"), "game");
    assert_eq!(groups.package_of("src/game/rules/weapons/swords/item.ebe"), "game/rules/weapons");
}

#[test]
fn manifest_entry_points_report_the_group_owner() {
    use ebe_engine::{Bins, BuildOptions};

    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n[bin.tool]\npackage = \"tools/cli\"\n[example.demo]\npackage = \"sample/cli\"\n",
        &[
            ("src/tools/cli/mod.ebe", "fn main() {}\n"),
            ("examples/sample/cli/mod.ebe", "fn main() {}\n"),
        ],
    );
    let engine = ws.engine();
    for (bins, group, owner) in [
        (Bins::Named("tool".to_string()), "src/tools/cli", "tools"),
        (Bins::Example("demo".to_string()), "examples/sample/cli", "examples/sample"),
    ] {
        let result = engine.build_bins(BuildOptions::default(), &bins);
        let error = result.error.expect("the entry point names a group");
        assert!(error.contains(&format!("names group `{group}`")), "{error}");
        assert!(error.contains(&format!("joins it to package `{owner}`")), "{error}");
    }
}
