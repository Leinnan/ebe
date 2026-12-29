//! A panic in the compiler becomes an internal compiler error that names the file and the
//! stage, the rest of the project is still checked, and nothing the panic touched reaches
//! the persistent cache.
//!
//! The panics are injected through `EBE_TEST_PANIC`, which builds with debug assertions read.
//! It is set for the whole process, so this file holds one test that goes through the stages
//! in turn.

mod common;

use common::{Workspace, render};

fn messages(ws: &Workspace, result: &ebe_engine::BuildResult) -> String {
    format!("{}{}", render(&ws.root, result), result.error.clone().unwrap_or_default())
}

fn set_panic(value: Option<&str>) {
    // SAFETY: this test binary has one test, so nothing else reads the environment meanwhile
    unsafe {
        match value {
            Some(value) => std::env::set_var("EBE_TEST_PANIC", value),
            None => std::env::remove_var("EBE_TEST_PANIC"),
        }
    }
}

#[test]
fn internal_errors_name_the_file_and_the_stage() {
    if !cfg!(debug_assertions) {
        return;
    }
    let ws = Workspace::new(&[
        ("src/main.ebe", "use util;\nfn main() { println(\"{}\", util::three()); }\n"),
        ("src/util/util.ebe", "pub fn three() -> i32 { let unused = 1; 3 }\n"),
    ]);

    // checking
    set_panic(Some("check:src/main.ebe"));
    {
        let engine = ws.engine();
        let result = engine.build();
        let text = messages(&ws, &result);
        assert!(result.output.is_none());
        assert!(
            text.contains(
                "internal compiler error while checking src/main.ebe: injected by EBE_TEST_PANIC"
            ),
            "{text}"
        );
        assert!(text.contains("(at "), "{text}");
        // the other file is still checked, and its warning is there
        assert!(text.contains("unused"), "{text}");
        // the engine goes on serving
        assert!(engine.build().output.is_none());
    }
    // what the panic made was not stored: a new engine checks the file again and builds
    set_panic(None);
    {
        let engine = ws.engine();
        let result = engine.build();
        assert!(result.output.is_some(), "{}", messages(&ws, &result));
        assert!(engine.counters().checked >= 1);
    }

    // parsing
    ws.write("src/main.ebe", "use util;\nfn main() { println(\"{}\", util::three() + 1); }\n");
    set_panic(Some("parse:src/main.ebe"));
    {
        let engine = ws.engine();
        let text = messages(&ws, &engine.build());
        assert!(text.contains("internal compiler error while parsing src/main.ebe"), "{text}");
    }
    set_panic(None);
    assert!(ws.engine().build().output.is_some());

    // code generation
    ws.write("src/main.ebe", "use util;\nfn main() { println(\"{}\", util::three() + 2); }\n");
    set_panic(Some("codegen:src/main.ebe"));
    {
        let engine = ws.engine();
        let result = engine.build();
        let text = messages(&ws, &result);
        assert!(result.output.is_none());
        assert!(text.contains("internal compiler error while compiling"), "{text}");
    }
    set_panic(None);
    let result = ws.engine().build();
    assert!(result.output.is_some(), "{}", messages(&ws, &result));
}
