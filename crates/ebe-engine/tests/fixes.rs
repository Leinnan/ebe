//! Quick fixes: each applied to the source, and the diagnostic gone afterwards.

mod common;

use common::Workspace;
use ebe_engine::{Engine, View};
use ebe_ide::{Fix, IdeEngine};

/// The fixes for the diagnostic whose message contains `about`.
fn fixes_for(engine: &Engine, path: &std::path::Path, about: &str) -> Vec<Fix> {
    let all = engine.diagnostics(View::Editor);
    let d = all
        .get(path)
        .and_then(|ds| ds.iter().find(|d| d.message.contains(about)))
        .unwrap_or_else(|| panic!("no diagnostic about `{about}` in {all:#?}"));
    engine.code_actions(path, d.span)
}

/// `text` with the edits of `fix` for `path` made.
fn apply(text: &str, fix: &Fix, path: &std::path::Path) -> String {
    let mut edits: Vec<_> = fix.edits.iter().filter(|(p, _)| p == path).flat_map(|(_, e)| e.clone()).collect();
    edits.sort_by_key(|(span, _)| std::cmp::Reverse(*span));
    let mut out = text.to_string();
    for ((start, end), new) in edits {
        out.replace_range(start as usize..end as usize, &new);
    }
    out
}

/// Take the fix titled `title` for the diagnostic about `about`; give the source after it.
fn fixed(ws: &Workspace, file: &str, about: &str, title: &str) -> String {
    let engine = ws.engine();
    let path = ws.path(file);
    let fixes = fixes_for(&engine, &path, about);
    let fix = fixes.iter().find(|f| f.title == title).unwrap_or_else(|| panic!("no fix `{title}` in {fixes:#?}"));
    let text = std::fs::read_to_string(&path).unwrap();
    let after = apply(&text, fix, &path);
    ws.write(file, &after);
    after
}

/// Whether nothing is said about `about` any more.
fn gone(ws: &Workspace, about: &str) -> bool {
    let engine = ws.engine();
    !engine.diagnostics(View::Disk).values().flatten().any(|d| d.message.contains(about))
}

#[test]
fn variables_mut_and_underscores() {
    let ws = Workspace::single("fn main() {\n    let x = 1;\n    x = 2;\n    let mut y = 3;\n    println(\"{} {}\", x, y);\n}\n");
    let after = fixed(&ws, "src/main.ebe", "not declared `mut`", "Make `x` mutable");
    assert!(after.contains("let mut x = 1;"), "{after}");
    let after = fixed(&ws, "src/main.ebe", "does not need to be `mut`", "Remove `mut`");
    assert!(after.contains("    let y = 3;"), "{after}");
    assert!(gone(&ws, "`mut`"));

    let ws = Workspace::single(
        "struct Point { x: i32, y: i32 }\n\nfn main() {\n    let unused = 1;\n    let p = Point { x: 1, y: 2 };\n    let Point { x, y } = p;\n    println(\"{}\", y);\n}\n",
    );
    let after = fixed(&ws, "src/main.ebe", "unused variable `unused`", "Name it `_unused`");
    assert!(after.contains("let _unused = 1;"), "{after}");
    let after = fixed(&ws, "src/main.ebe", "unused variable `x`", "Name it `_x`");
    assert!(after.contains("let Point { x: _x, y } = p;"), "{after}");
    assert!(gone(&ws, "unused variable"));
}

#[test]
fn unused_imports_go() {
    let ws = Workspace::single("use core::Cell;\nuse core::{replace, swap};\n\nfn main() {\n    let mut a = 1;\n    let mut b = 2;\n    swap(&mut a, &mut b);\n    println(\"{} {}\", a, b);\n}\n");
    let after = fixed(&ws, "src/main.ebe", "unused import `Cell`", "Remove the unused import");
    assert!(after.starts_with("use core::{replace, swap};\n"), "{after}");
    let after = fixed(&ws, "src/main.ebe", "unused import `replace`", "Remove the unused import");
    assert!(after.starts_with("use core::{swap};\n"), "{after}");
    assert!(gone(&ws, "unused import"));
}

#[test]
fn missing_arms_are_added() {
    let ws = Workspace::single(
        "enum Shape { Dot, Circle(f64), Box { w: f64, h: f64 } }\n\nfn area(s: Shape) -> f64 {\n    match s {\n        Shape::Dot => 0.0\n    }\n}\n\nfn main() {\n    println(\"{}\", area(Shape::Dot));\n}\n",
    );
    let after = fixed(&ws, "src/main.ebe", "non-exhaustive", "Add the missing arms");
    assert!(
        after.contains("        Shape::Dot => 0.0,\n        Shape::Circle(_) => todo(),\n        Shape::Box { .. } => todo(),\n    }"),
        "{after}"
    );
    assert!(gone(&ws, "non-exhaustive"));
}

#[test]
fn names_and_methods_are_imported() {
    let ws = Workspace::new(&[
        ("src/main.ebe", "//! A program.\n\nfn main() {\n    let c = Cell::new(1);\n    println(\"{} {}\", c.get(), (2.0).doubled());\n}\n"),
        ("src/shapes/shapes.ebe", "pub trait Doubled {\n    fn doubled(&self) -> f64;\n}\n\nimpl Doubled for f64 {\n    fn doubled(&self) -> f64 { *self * 2.0 }\n}\n"),
    ]);
    let after = fixed(&ws, "src/main.ebe", "`Cell`", "Import `core::Cell`");
    assert!(after.starts_with("//! A program.\n\nuse core::Cell;\n\nfn main"), "{after}");
    let after = fixed(&ws, "src/main.ebe", "no method `doubled`", "Import the trait `shapes::Doubled`");
    assert!(after.starts_with("//! A program.\n\nuse core::Cell;\nuse shapes::Doubled;\n"), "{after}");
    let engine = ws.engine();
    assert!(engine.diagnostics(View::Disk).values().all(|d| d.is_empty()), "{:#?}", engine.diagnostics(View::Disk));
}

#[test]
fn an_unfetched_dependency_offers_to_fetch() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[dependencies]\ngeo = { git = \"https://example.com/geo\" }\n",
        &[("src/main.ebe", "fn main() {}\n")],
    );
    let engine = ws.engine();
    let manifest = ws.path("ebe.toml");
    let fixes = fixes_for(&engine, &manifest, "run `ebe fetch`");
    assert_eq!(fixes.len(), 1, "{fixes:#?}");
    assert_eq!(fixes[0].command.as_deref(), Some("ebe.fetch"));
}

#[test]
fn only_what_can_be_imported_is_offered() {
    let ws = Workspace::new(&[
        ("src/main.ebe", "struct Local { x: i32 }

fn main() {
    println(\"{}\", shapes::make());
}
"),
        ("src/shapes/shapes.ebe", "pub fn make() -> i32 {\n    let l: Local = todo();\n    1\n}\n"),
    ]);
    let engine = ws.engine();
    let path = ws.path("src/shapes/shapes.ebe");
    let fixes = fixes_for(&engine, &path, "`Local`");
    // `Local` is in the program's root package, which no `use` can name
    assert!(fixes.iter().all(|f| !f.title.contains("Local")), "{fixes:#?}");
}

