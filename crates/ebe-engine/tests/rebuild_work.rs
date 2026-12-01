//! How much work each kind of edit costs, counted rather than timed: what is parsed,
//! checked, planned, compiled and linked again. Times vary from machine to machine; these
//! counts do not, so a change that makes an edit cost more than it should fails here.

mod common;

use common::Workspace;
use ebe_engine::{Counters, Engine};

const PACKAGES: usize = 8;

/// A package every other one imports, `PACKAGES` packages of two files that use it and a
/// generic type, and a `main` that calls them all.
fn project() -> Workspace {
    let mut files: Vec<(String, String)> = vec![(
        "src/shared/shared.ebe".to_string(),
        "// edit:api\npub fn twice(v: i64) -> i64 { v * 2 }\n\npub struct Pair<T> { pub a: T, pub b: T }\n\npub fn swap<T>(p: Pair<T>) -> Pair<T> {\n    let Pair { a, b } = p;\n    Pair { a: b, b: a }\n}\n".to_string(),
    )];
    let mut main = String::new();
    for n in 0..PACKAGES {
        main.push_str(&format!("use part{n};\n"));
        files.push((
            format!("src/part{n}/first.ebe"),
            format!("use shared;\n\npub fn value(seed: i64) -> i64 {{\n    let p = shared::swap(shared::Pair {{ a: seed, b: {n} }});\n    shared::twice(p.a) + helper(p.b) + 0 // edit:body\n}}\n"),
        ));
        files.push((format!("src/part{n}/second.ebe"), format!("fn helper(v: i64) -> i64 {{ v + {n} }}\n")));
    }
    main.push_str("\nfn main() {\n    let mut total: i64 = 0;\n");
    for n in 0..PACKAGES {
        main.push_str(&format!("    total = total + part{n}::value({n});\n"));
    }
    main.push_str("    println(\"{}\", total);\n}\n");
    files.push(("src/main.ebe".to_string(), main));
    let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
    Workspace::new(&files)
}

/// Build after `edit`, and say what it cost and what the program printed.
fn rebuild(ws: &Workspace, engine: &Engine, edit: impl FnOnce()) -> (Counters, String) {
    edit();
    engine.reset_counters();
    let result = engine.build();
    let output = result.output.clone().unwrap_or_else(|| panic!("{}", common::render(&ws.root, &result)));
    let counters = engine.counters();
    let run = std::process::Command::new(output).output().unwrap();
    (counters, String::from_utf8_lossy(&run.stdout).into_owned())
}

fn edit(ws: &Workspace, path: &str, from: &str, to: &str) {
    let text = std::fs::read_to_string(ws.path(path)).unwrap();
    assert!(text.contains(from), "{path} has no `{from}`");
    ws.write(path, &text.replacen(from, to, 1));
}

#[test]
fn each_kind_of_edit_costs_what_it_should() {
    let ws = project();
    let engine = ws.engine();
    let (_, first) = rebuild(&ws, &engine, || {});

    // nothing changed: nothing is done
    let (c, out) = rebuild(&ws, &engine, || {});
    assert_eq!(out, first);
    assert_eq!((c.parse, c.checked, c.plans, c.objects, c.instances, c.links), (0, 0, 0, 0, 0, 0), "no-op: {c:?}");

    // a number inside one function: that file, its object and the link
    let (c, out) = rebuild(&ws, &engine, || edit(&ws, "src/part3/first.ebe", "+ 0 // edit:body", "+ 1 // edit:body"));
    assert_ne!(out, first);
    assert_eq!((c.parse, c.checked, c.objects, c.instances, c.links), (1, 1, 1, 0, 1), "body edit: {c:?}");

    // a function nobody calls, added at the top of the package everyone imports: the files
    // that import it are checked again, but no other object is compiled again (definitions
    // keep their IDs, and with them their symbols)
    let (c, _) = rebuild(&ws, &engine, || {
        edit(&ws, "src/shared/shared.ebe", "// edit:api\n", "// edit:api\npub fn unused() -> i64 { 7 }\n")
    });
    assert!(c.checked <= 1 + PACKAGES as u32, "interface edit: {c:?}");
    assert_eq!((c.objects, c.links), (1, 1), "interface edit: {c:?}");
    assert!(c.instances <= 1, "interface edit: {c:?}");

    // the body of a generic function: the instances made from it, not the files that use it
    let (c, out) = rebuild(&ws, &engine, || edit(&ws, "src/shared/shared.ebe", "Pair { a: b, b: a }", "Pair { a, b }"));
    assert_ne!(out, first);
    assert_eq!((c.parse, c.checked, c.links), (1, 1, 1), "generic body edit: {c:?}");
    assert!(c.objects <= 1 && c.instances >= 1, "generic body edit: {c:?}");
    let last = out;
    drop(engine);

    // a daemon that starts again on an unchanged project neither decodes nor plans anything
    let engine = ws.engine();
    let (c, out) = rebuild(&ws, &engine, || {});
    assert_eq!(out, last);
    assert_eq!((c.parse, c.checked, c.plans, c.links, c.disk_hits), (0, 0, 0, 0, 0), "restart: {c:?}");
}
