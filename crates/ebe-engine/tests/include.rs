//! `include_str` and `include_bytes`: errors, and rebuilding when an included file changes.

mod common;

use common::{Workspace, render};
use ebe_ide::IdeEngine;

fn output(engine: &ebe_engine::Engine, ws: &Workspace) -> String {
    let result = engine.build();
    let exe = result.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &result)));
    let out = std::process::Command::new(exe).output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

const MAIN: &str = "fn main() { print(\"{}\", include_str(\"../data/text.txt\")); }\n";

#[test]
fn editing_only_the_included_file_rebuilds() {
    let ws = Workspace::new(&[("src/main.ebe", MAIN), ("data/text.txt", "one\n")]);
    let engine = ws.engine();
    assert_eq!(output(&engine, &ws), "one\n");

    engine.reset_counters();
    assert_eq!(output(&engine, &ws), "one\n");
    assert_eq!(engine.counters().checked, 0);

    ws.write("data/text.txt", "two, longer\n");
    engine.reset_counters();
    assert_eq!(output(&engine, &ws), "two, longer\n");
    let c = engine.counters();
    assert_eq!((c.parse, c.checked, c.links), (0, 1, 1), "{c:?}");
}

#[test]
fn an_included_file_edited_while_no_daemon_runs_is_seen() {
    let ws = Workspace::new(&[("src/main.ebe", MAIN), ("data/text.txt", "one\n")]);
    {
        let engine = ws.engine();
        assert_eq!(output(&engine, &ws), "one\n");
    }
    ws.write("data/text.txt", "two, longer\n");
    let engine = ws.engine();
    assert_eq!(output(&engine, &ws), "two, longer\n");
}

#[test]
fn same_size_edits_with_preserved_mtime_rebuild_warm_and_after_restart() {
    use std::fs::{File, FileTimes};

    let ws = Workspace::new(&[("src/main.ebe", MAIN), ("data/text.txt", "aaa\n")]);
    let path = ws.path("data/text.txt");
    let time = std::fs::metadata(&path).unwrap().modified().unwrap();
    let edit = |text: &str| {
        ws.write("data/text.txt", text);
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(FileTimes::new().set_modified(time))
            .unwrap();
    };
    let engine = ws.engine();
    assert_eq!(output(&engine, &ws), "aaa\n");
    edit("bbb\n");
    assert_eq!(output(&engine, &ws), "bbb\n");
    drop(engine);
    edit("ccc\n");
    assert_eq!(output(&ws.engine(), &ws), "ccc\n");
}

/// A project directory copied with its `.ebe` cache reads its own files, not those of the
/// directory it was copied from.
#[test]
fn a_copied_project_includes_its_own_file() {
    let ws = Workspace::new(&[("src/main.ebe", MAIN), ("data/text.txt", "one\n")]);
    assert_eq!(output(&ws.engine(), &ws), "one\n");

    let copy = Workspace::single("");
    copy_tree(&ws.root, &copy.root);
    copy.write("data/text.txt", "two\n");
    assert_eq!(output(&copy.engine(), &copy), "two\n");
}

fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            copy_tree(&entry.path(), &target);
        } else if kind.is_file() {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn a_missing_file_is_an_error_until_it_is_made() {
    let ws = Workspace::single(MAIN);
    let engine = ws.engine();
    let result = engine.build();
    assert!(result.output.is_none());
    let text = render(&ws.root, &result);
    assert!(
        text.contains("src/main.ebe:1: Error: cannot find `")
            && text.contains("text.txt` to include"),
        "{text}"
    );

    ws.write("data/text.txt", "made\n");
    assert_eq!(output(&engine, &ws), "made\n");
}

#[test]
fn include_str_needs_utf8() {
    let ws = Workspace::single(MAIN);
    std::fs::create_dir_all(ws.path("data")).unwrap();
    std::fs::write(ws.path("data/text.txt"), [0xff, 0xfe]).unwrap();
    let engine = ws.engine();
    let text = render(&ws.root, &engine.build());
    assert!(text.contains("is not UTF-8 text, which a `str` must be"), "{text}");
    // the same file can be included as bytes
    ws.write(
        "src/main.ebe",
        "fn main() { println(\"{:?}\", include_bytes(\"../data/text.txt\")); }\n",
    );
    assert_eq!(output(&engine, &ws), "[255, 254]\n");
}

#[test]
fn the_path_must_be_a_literal_and_constants_cannot_include() {
    let ws = Workspace::single(
        "const C: str = include_str(\"a.txt\");\n\
         fn f(p: str) -> str { include_str(p) }\n\
         fn g() -> [u8] { include_bytes() }\n\
         fn main() {}\n",
    );
    let text = render(&ws.root, &ws.engine().build());
    assert!(text.contains("src/main.ebe:1: Error: `include_str` is not worked out in a constant: include the file in a `static` instead"), "{text}");
    assert!(text.contains("src/main.ebe:2: Error: `include_str` takes one argument: the path of a file, as a string literal"), "{text}");
    assert!(text.contains("src/main.ebe:3: Error: `include_bytes` takes one argument"), "{text}");
}

#[test]
fn a_dependency_includes_relative_to_its_own_file() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[dependencies]\nlib = { path = \"lib\" }\n",
        &[
            ("src/main.ebe", "use lib;\nfn main() { print(\"{}\", lib::text()); }\n"),
            ("lib/ebe.toml", "[package]\nname = \"lib\"\n"),
            ("lib/src/lib.ebe", "pub fn text() -> str { include_str(\"words.txt\") }\n"),
            ("lib/src/words.txt", "from the dependency\n"),
        ],
    );
    let engine = ws.engine();
    assert_eq!(output(&engine, &ws), "from the dependency\n");
}

#[test]
fn hover_and_definition_name_the_file() {
    let ws = Workspace::new(&[("src/main.ebe", MAIN), ("data/text.txt", "four")]);
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    let at = MAIN.find("../data").unwrap() as u32 + 2;
    let hover = engine.hover(&main, at).expect("hover on the path");
    assert!(
        hover.contents.contains("text.txt") && hover.contents.contains("4 bytes"),
        "{}",
        hover.contents
    );
    let target = engine.definition(&main, at).expect("definition of the path");
    assert_eq!(target.path, ws.path("data/text.txt"));
}
