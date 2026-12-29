//! Where `ebe` was started does not make native archives stale. A daemon keeps the working
//! directory of whatever started it, so this used to compile every native library again.
//! The working directory belongs to the whole process, so this test has a binary of its own.

mod common;

use common::{Workspace, render};

#[test]
fn another_working_directory_reuses_the_archive() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[native]\nsources = [\"native/calc.c\"]\n",
        &[
            (
                "src/main.ebe",
                "extern \"C\" {\n    fn calc(v: i32) -> i32;\n}\n\nfn main() {\n    println(\"{}\", unchecked { calc(5) });\n}\n",
            ),
            ("native/calc.c", "int calc(int v) { return v + 1; }\n"),
        ],
    );
    let engine = ws.engine();
    let first = engine.build();
    assert!(first.output.is_some(), "{}", render(&ws.root, &first));
    assert_eq!(engine.counters().native, 1);
    drop(engine);

    for cwd in [ws.path("src"), std::env::temp_dir()] {
        std::env::set_current_dir(&cwd).unwrap();
        let engine = ws.engine();
        let again = engine.build();
        assert!(again.output.is_some(), "{}", render(&ws.root, &again));
        assert_eq!(engine.counters().native, 0, "from {}", cwd.display());
    }
}
