//! Quick fixes: each applied to the source, and the diagnostic gone afterwards.

mod common;

use common::Workspace;
use ebe_engine::{Engine, View};
use ebe_ide::{Fix, IdeEngine, IdeSession};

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
    let mut edits: Vec<_> =
        fix.edits.iter().filter(|(p, _)| p == path).flat_map(|(_, e)| e.clone()).collect();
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
    let fix = fixes
        .iter()
        .find(|f| f.title == title)
        .unwrap_or_else(|| panic!("no fix `{title}` in {fixes:#?}"));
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
    let ws = Workspace::single(
        "fn main() {\n    let x = 1;\n    x = 2;\n    let mut y = 3;\n    println(\"{} {}\", x, y);\n}\n",
    );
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
    let ws = Workspace::single(
        "use core::Cell;\nuse core::{replace, swap};\n\nfn main() {\n    let mut a = 1;\n    let mut b = 2;\n    swap(&mut a, &mut b);\n    println(\"{} {}\", a, b);\n}\n",
    );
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
        (
            "src/main.ebe",
            "//! A program.\n\nfn main() {\n    let c = Cell::new(1);\n    println(\"{} {}\", c.get(), (2.0).doubled());\n}\n",
        ),
        (
            "src/shapes/shapes.ebe",
            "pub trait Doubled {\n    fn doubled(&self) -> f64;\n}\n\nimpl Doubled for f64 {\n    fn doubled(&self) -> f64 { *self * 2.0 }\n}\n",
        ),
    ]);
    let after = fixed(&ws, "src/main.ebe", "`Cell`", "Import `core::Cell`");
    assert!(after.starts_with("//! A program.\n\nuse core::Cell;\n\nfn main"), "{after}");
    let after =
        fixed(&ws, "src/main.ebe", "no method `doubled`", "Import the trait `shapes::Doubled`");
    assert!(
        after.starts_with("//! A program.\n\nuse core::Cell;\nuse shapes::Doubled;\n"),
        "{after}"
    );
    let engine = ws.engine();
    assert!(
        engine.diagnostics(View::Disk).values().all(|d| d.is_empty()),
        "{:#?}",
        engine.diagnostics(View::Disk)
    );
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
        (
            "src/main.ebe",
            "struct Local { x: i32 }

fn main() {
    println(\"{}\", shapes::make());
}
",
        ),
        ("src/shapes/shapes.ebe", "pub fn make() -> i32 {\n    let l: Local = todo();\n    1\n}\n"),
    ]);
    let engine = ws.engine();
    let path = ws.path("src/shapes/shapes.ebe");
    let fixes = fixes_for(&engine, &path, "`Local`");
    // `Local` is in the program's root package, which no `use` can name
    assert!(fixes.iter().all(|f| !f.title.contains("Local")), "{fixes:#?}");
}

#[test]
fn the_fields_of_a_struct_are_reordered() {
    let source = "/// One of many.
struct Particle {
    /// Whether it still moves.
    alive: bool,
    pos: [f64; 3], // in metres
    id: u32,
    kind: u8,
    mass: f64,
}

fn main() {
    let p = Particle { alive: true, pos: [0.0, 0.0, 0.0], id: 1, kind: 2, mass: 1.5 };
    println(\"{} {}\", p.mass, p.alive);
}
";
    let ws = Workspace::single(source);
    {
        let engine = ws.engine();
        let fixes =
            fixes_for(&engine, &ws.path("src/main.ebe"), "struct `Particle` takes 48 bytes");
        assert_eq!(fixes.len(), 1, "{fixes:#?}");
        // a struct prints and compares its fields in their order: never taken without asking
        assert!(
            !fixes[0].preferred && !fixes[0].refactor && fixes[0].diagnostic.is_some(),
            "{fixes:#?}"
        );
    }
    let after = fixed(
        &ws,
        "src/main.ebe",
        "struct `Particle` takes 48 bytes",
        "Reorder fields to save 8 bytes (48 → 40)",
    );
    assert_eq!(
        after,
        "/// One of many.
struct Particle {
    pos: [f64; 3], // in metres
    mass: f64,
    id: u32,
    /// Whether it still moves.
    alive: bool,
    kind: u8,
}

fn main() {
    let p = Particle { alive: true, pos: [0.0, 0.0, 0.0], id: 1, kind: 2, mass: 1.5 };
    println(\"{} {}\", p.mass, p.alive);
}
"
    );
    assert!(gone(&ws, "takes 48 bytes"));
    let out = common::run_workspace(&ws);
    assert_eq!((out.stdout.as_str(), out.code), ("1.5 true\n", 0), "{}", out.stderr);
    // nothing more to save: nothing is offered
    let engine = ws.engine();
    let name = after.find("Particle").unwrap() as u32;
    assert_eq!(engine.code_actions(&ws.path("src/main.ebe"), (name, name)), []);
}

#[test]
fn reordering_is_offered_without_a_warning_and_only_where_the_order_is_free() {
    let source = "// 8 of 88 bytes: no warning
struct Mild { a: u32, b: [u64; 9], c: u32 }

#[keep_order]
struct Header { version: u8, length: u64, kind: u8 }

#[reflect]
struct Options { verbose: bool, count: u64, quiet: bool }

struct Pair<A, B> { first: A, second: B, third: A }

struct Packed { a: u64, b: u8 }

enum Event { Key(u8, u64, u8), Quit }

fn main() {}
";
    // none of these types is used, which is not what is asked about
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[lints]\ndead-code = \"allow\"\n",
        &[("src/main.ebe", source)],
    );
    let engine = ws.engine();
    let path = ws.path("src/main.ebe");
    assert!(engine.diagnostics(View::Editor).get(&path).is_none_or(|d| d.is_empty()));
    let at = |name: &str| {
        let offset = source.find(name).unwrap() as u32 + 1;
        engine.code_actions(&path, (offset, offset))
    };
    let fixes = at("Mild");
    assert_eq!(fixes.len(), 1, "{fixes:#?}");
    assert_eq!(fixes[0].title, "Reorder fields to save 8 bytes (88 → 80)");
    assert!(fixes[0].refactor && fixes[0].diagnostic.is_none() && !fixes[0].preferred);
    assert_eq!(
        apply(source, &fixes[0], &path).lines().nth(1),
        Some("struct Mild { b: [u64; 9], a: u32, c: u32 }")
    );
    // on a field, and not on the name of the struct
    assert_eq!(at("a: u32"), []);
    for fixed in ["Header", "Options", "Pair", "Packed", "Event", "Key"] {
        assert_eq!(at(fixed), [], "{fixed}");
    }
}

/// A warning that `[lints]` denies is still a warning to the tools that act on code: its
/// fix is offered, imports are organized, and a rename goes through.
#[test]
fn a_denied_lint_is_not_broken_code() {
    let main = "use core::time;\nuse core::io;\n\nfn main() {\n    let unused = 1;\n}\n";
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[lints]\nunused-variable = \"deny\"\nunused-import = \"deny\"\n",
        &[("src/main.ebe", main)],
    );
    let engine = ws.engine();
    let path = ws.path("src/main.ebe");
    let edits = engine.session(View::Editor).organize_imports(&path).expect("imports to organize");
    assert!(!edits.is_empty());
    let at = main.find("unused =").unwrap() as u32;
    engine.rename(&path, at, "other").expect("a rename");
    drop(engine);
    let after = fixed(&ws, "src/main.ebe", "unused variable `unused`", "Name it `_unused`");
    assert!(after.contains("let _unused = 1;"), "{after}");
}

#[test]
fn an_unused_item_is_renamed_only_where_nothing_names_it() {
    let ws = Workspace::single(
        "struct S { kept: i32, unread: i32 }\n\nfn a() { b(); }\nfn b() { a(); }\nfn alone() {}\n\nfn main() {\n    let s = S { kept: 1, unread: 2 };\n    println(\"{}\", s.kept);\n}\n",
    );
    let after = fixed(&ws, "src/main.ebe", "function `alone`", "Name it `_alone`");
    assert!(after.contains("fn _alone() {}"), "{after}");
    assert!(gone(&ws, "`alone`"));
    // a rename would break what writes the name
    let engine = ws.engine();
    let path = ws.path("src/main.ebe");
    for about in ["function `a`", "field `unread`"] {
        let found = fixes_for(&engine, &path, about);
        assert!(found.iter().all(|f| !f.title.starts_with("Name it")), "{found:#?}");
    }
}
