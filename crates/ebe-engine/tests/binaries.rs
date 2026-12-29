//! Several programs in one project: `[bin.<name>]` in `ebe.toml`.

mod common;

use common::{Workspace, render};
use ebe_engine::{Bins, BuildOptions};

const MANIFEST: &str = "[package]\nname = \"game\"\n\n[bin.editor]\npackage = \"tools/editor\"\n";

fn project() -> Workspace {
    Workspace::with_manifest(
        MANIFEST,
        &[
            ("src/main.ebe", "use shared;\nfn main() { println(\"game {}\", shared::greet()); }\n"),
            (
                "src/shared/shared.ebe",
                "pub fn greet() -> str { \"hi\" }\npub fn number() -> i32 { 3 }\n",
            ),
            (
                "src/tools/editor/editor.ebe",
                "use shared;\nfn main() { println(\"editor {}\", shared::number()); }\n",
            ),
        ],
    )
}

fn stdout(exe: &std::path::Path) -> String {
    let out = std::process::Command::new(exe).output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn every_program_is_built_with_its_own_main() {
    let ws = project();
    let result = ws.engine().build();
    assert!(result.error.is_none(), "{}", render(&ws.root, &result));
    let names: Vec<&str> = result.outputs.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["game", "editor"]);
    assert_eq!(result.output.as_deref(), Some(result.outputs[0].1.as_path()));
    assert_eq!(stdout(&result.outputs[0].1), "game hi\n");
    assert_eq!(stdout(&result.outputs[1].1), "editor 3\n");
    assert_eq!(result.outputs[1].1.file_stem().unwrap(), "editor");
}

#[test]
fn bin_selects_one_program() {
    let ws = project();
    let engine = ws.engine();
    let options = BuildOptions::default();
    let editor = engine.build_bins(options, &Bins::Named("editor".into()));
    assert_eq!(editor.outputs.len(), 1);
    assert_eq!(stdout(editor.output.as_ref().unwrap()), "editor 3\n");
    // what `ebe run` runs: the root package's program
    let default = engine.build_bins(options, &Bins::Default);
    assert_eq!(stdout(default.output.as_ref().unwrap()), "game hi\n");
    let missing = engine.build_bins(options, &Bins::Named("nope".into()));
    assert_eq!(
        missing.error.as_deref(),
        Some("this project has no program named `nope`; its programs are `game`, `editor`")
    );
}

#[test]
fn without_a_root_main_the_only_program_is_the_default() {
    let ws = project();
    std::fs::remove_file(ws.path("src/main.ebe")).unwrap();
    let engine = ws.engine();
    let result = engine.build_bins(BuildOptions::default(), &Bins::Default);
    assert_eq!(stdout(result.output.as_ref().unwrap()), "editor 3\n");
    // two programs and none of them the root package's: `run` has to be told which
    ws.write("ebe.toml", &format!("{MANIFEST}\n[bin.other]\npackage = \"other\"\n"));
    ws.write("src/other/main.ebe", "fn main() {}\n");
    let result = engine.build_bins(BuildOptions::default(), &Bins::Default);
    assert_eq!(
        result.error.as_deref(),
        Some("this project has more than one program; say which with `--bin`: `editor`, `other`")
    );
}

#[test]
fn editing_one_program_relinks_only_it() {
    let ws = project();
    let engine = ws.engine();
    assert!(engine.build().error.is_none());
    engine.reset_counters();
    assert!(engine.build().error.is_none());
    assert_eq!(engine.counters().links, 0);

    ws.write(
        "src/tools/editor/editor.ebe",
        "use shared;\nfn main() { println(\"editor {}!\", shared::number()); }\n",
    );
    engine.reset_counters();
    let result = engine.build();
    assert_eq!(engine.counters().links, 1, "{:?}", engine.counters());
    assert_eq!(stdout(&result.outputs[1].1), "editor 3!\n");
    assert_eq!(stdout(&result.outputs[0].1), "game hi\n");

    // a change both use is compiled for each, and each keeps its own objects
    ws.write(
        "src/shared/shared.ebe",
        "pub fn greet() -> str { \"hello\" }\npub fn number() -> i32 { 4 }\n",
    );
    let result = engine.build();
    assert_eq!(stdout(&result.outputs[0].1), "game hello\n");
    assert_eq!(stdout(&result.outputs[1].1), "editor 4!\n");
    engine.reset_counters();
    engine.build();
    assert_eq!(engine.counters().objects, 0, "{:?}", engine.counters());
}

#[test]
fn a_program_cannot_be_imported() {
    let ws = project();
    ws.write("src/shared/uses.ebe", "use tools::editor;\n");
    let text = render(&ws.root, &ws.engine().build());
    assert!(
        text.contains("package `tools::editor` is the program `editor` (`[bin.editor]` in ebe.toml), and a program cannot be imported"),
        "{text}"
    );
}

#[test]
fn mistakes_in_bin_are_reported() {
    let ws = project();
    let engine = ws.engine();
    ws.write(
        "ebe.toml",
        "[package]\nname = \"game\"\n\n[bin.editor]\npackage = \"tools/missing\"\n",
    );
    let result = engine.build();
    assert_eq!(
        result.error.as_deref(),
        Some(
            "`[bin.editor]` in ebe.toml names package `tools/missing`, which is not a directory of `src/`"
        )
    );

    ws.write("src/lonely/lonely.ebe", "fn helper() {}\n");
    ws.write("ebe.toml", "[package]\nname = \"game\"\n\n[bin.editor]\npackage = \"lonely\"\n");
    let result = engine.build();
    assert_eq!(
        result.error.as_deref(),
        Some(
            "no `main` function found in package `lonely`; add `fn main() { ... }` to a file in `src/lonely/`"
        )
    );

    ws.write("ebe.toml", "[package]\nname = \"game\"\n\n[bin.a]\npackage = \"shared\"\n\n[bin.b]\npackage = \"shared\"\n");
    let text = render(&ws.root, &engine.build());
    assert!(text.contains("`[bin.a]` and `[bin.b]` are both package `shared`"), "{text}");
}

#[test]
fn the_root_program_can_be_renamed() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"game\"\n\n[bin.play]\n",
        &[("src/main.ebe", "fn main() { println(\"played\"); }\n")],
    );
    let result = ws.engine().build();
    assert_eq!(result.outputs.len(), 1);
    assert_eq!(result.outputs[0].0, "play");
    assert_eq!(stdout(&result.outputs[0].1), "played\n");
}
