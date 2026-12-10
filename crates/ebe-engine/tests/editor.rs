//! What an editor asks the engine: outline, references, rename, completion and signature
//! help.

mod common;

use common::Workspace;
use ebe_engine::Engine;
use ebe_ide::{CompletionKind, IdeEngine, SymbolKind};

const MAIN: &str = r#"use shapes::{Point, area};
use shapes;

const LIMIT: i32 = 10;

struct Account { owner: String, balance: i64 }

enum Shape { Circle(f64), Empty }

impl Account {
    fn deposit(&mut self, amount: i64) {
        self.balance += amount;
    }
}

fn total(accounts: &Vec<Account>, bonus: i64) -> i64 {
    let mut sum = bonus;
    for account in &accounts {
        sum += account.balance;
    }
    sum
}

fn main() {
    let p = Point { x: 1, y: 2 };
    let x = p.x + LIMIT;
    let q = Point { x, y: area(p) };
    let Point { y, .. } = q;
    let mut accounts: Vec<Account> = Vec::new();
    accounts.push(Account { owner: String::from("ann"), balance: 5 });
    println("{} {} {}", total(&accounts, 1), y, shapes::area(q));
}
"#;

const SHAPES: &str = r#"#[copy]
pub struct Point { pub x: i32, pub y: i32 }

pub fn area(p: Point) -> i32 { p.x * p.y }

fn hidden() {}
"#;

fn workspace() -> Workspace {
    Workspace::new(&[("src/main.ebe", MAIN), ("src/shapes/shapes.ebe", SHAPES)])
}

/// Offset of the `nth` occurrence of `needle` (from 0), plus `into` bytes.
fn at(text: &str, needle: &str, nth: usize, into: usize) -> u32 {
    let (start, _) = text.match_indices(needle).nth(nth).unwrap_or_else(|| panic!("no `{needle}` #{nth}"));
    (start + into) as u32
}

fn line_of(text: &str, offset: u32) -> usize {
    text[..offset as usize].matches('\n').count() + 1
}

fn lines(ws: &Workspace, text: &str, locations: Vec<ebe_ide::Location>) -> Vec<String> {
    let mut out: Vec<String> = locations
        .into_iter()
        .map(|l| {
            let rel = l.path.strip_prefix(&ws.root).unwrap().display().to_string().replace('\\', "/");
            let source = if rel == "src/main.ebe" { text.to_string() } else { std::fs::read_to_string(&l.path).unwrap() };
            format!("{rel}:{}", line_of(&source, l.span.0))
        })
        .collect();
    out.sort();
    out
}

#[test]
fn outline() {
    let ws = workspace();
    let engine = ws.engine();
    let symbols = engine.document_symbols(&ws.path("src/main.ebe"));
    let shown: Vec<(String, SymbolKind, usize)> =
        symbols.iter().map(|s| (s.name.clone(), s.kind, s.children.len())).collect();
    assert_eq!(
        shown,
        [
            ("LIMIT".to_string(), SymbolKind::Constant, 0),
            ("Account".to_string(), SymbolKind::Struct, 2),
            ("Shape".to_string(), SymbolKind::Enum, 2),
            ("deposit".to_string(), SymbolKind::Method, 0),
            ("total".to_string(), SymbolKind::Function, 0),
            ("main".to_string(), SymbolKind::Function, 0),
        ]
    );
    assert_eq!(symbols[2].children[0].name, "Circle(..)");
    assert_eq!(symbols[1].children[1].name, "balance");
    assert_eq!(line_of(MAIN, symbols[4].name_span.0), 16);
}

#[test]
fn references() {
    let ws = workspace();
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    // the function `area`, from a call
    let found = engine.references(&main, at(MAIN, "area(p)", 0, 1), true);
    assert_eq!(
        lines(&ws, MAIN, found),
        ["src/main.ebe:1", "src/main.ebe:27", "src/main.ebe:31", "src/shapes/shapes.ebe:4"]
    );
    let found = engine.references(&main, at(MAIN, "area(p)", 0, 1), false);
    assert_eq!(lines(&ws, MAIN, found).len(), 3);
    // the field `balance`
    let found = engine.references(&main, at(MAIN, "self.balance", 0, 6), true);
    assert_eq!(
        lines(&ws, MAIN, found),
        ["src/main.ebe:12", "src/main.ebe:19", "src/main.ebe:30", "src/main.ebe:6"]
    );
    // a local variable stays in its function
    let found = engine.references(&main, at(MAIN, "let mut sum", 0, 9), true);
    assert_eq!(lines(&ws, MAIN, found), ["src/main.ebe:17", "src/main.ebe:19", "src/main.ebe:21"]);
    // nothing to find on a keyword
    assert!(engine.references(&main, at(MAIN, "fn main", 0, 0), true).is_empty());
}

fn apply(text: &str, mut edits: Vec<(ebe_engine::Span, String)>) -> String {
    edits.sort_by_key(|e| std::cmp::Reverse(e.0));
    let mut out = text.to_string();
    for (span, new) in edits {
        out.replace_range(span.0 as usize..span.1 as usize, &new);
    }
    out
}

fn rename(ws: &Workspace, engine: &Engine, offset: u32, new: &str) -> Result<(), String> {
    let edits = engine.rename(&ws.path("src/main.ebe"), offset, new)?;
    for (path, edits) in edits {
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, apply(&text, edits)).unwrap();
    }
    Ok(())
}

#[test]
fn renaming() {
    let ws = workspace();
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    let read = || std::fs::read_to_string(&main).unwrap();

    // a function, across files and through its import
    rename(&ws, &engine, at(MAIN, "area(p)", 0, 1), "surface").unwrap();
    let text = read();
    assert!(text.contains("use shapes::{Point, surface};") && text.contains("shapes::surface(q)"), "{text}");
    assert!(std::fs::read_to_string(ws.path("src/shapes/shapes.ebe")).unwrap().contains("pub fn surface(p: Point)"));

    // a field: the shorthand `Point { x, .. }` has to spell the field out
    engine.sync_disk();
    let text = read();
    rename(&ws, &engine, at(&text, "p.x", 0, 2), "across").unwrap();
    let text = read();
    assert!(text.contains("Point { across: 1, y: 2 }"), "{text}");
    assert!(text.contains("let q = Point { across: x, y: surface(p) };"), "{text}");
    assert!(std::fs::read_to_string(ws.path("src/shapes/shapes.ebe")).unwrap().contains("pub across: i32"));

    // a variable bound by a shorthand pattern keeps the field's name in front
    engine.sync_disk();
    let text = read();
    rename(&ws, &engine, at(&text, "{ y, .. }", 0, 2), "height").unwrap();
    let text = read();
    assert!(text.contains("let Point { y: height, .. } = q;"), "{text}");
    assert!(text.contains("total(&accounts, 1), height, shapes::surface(q)"), "{text}");

    // the program still builds and runs after all three
    engine.sync_disk();
    let result = engine.build();
    assert!(result.output.is_some(), "{}", common::render(&ws.root, &result));

    // what cannot be renamed
    let text = read();
    let err = |offset, name: &str| engine.rename(&main, offset, name).unwrap_err();
    assert_eq!(err(at(&text, "height", 0, 1), "two words"), "`two words` is not a valid name");
    assert_eq!(err(at(&text, "height", 0, 1), "match"), "`match` is not a valid name");
    assert_eq!(
        err(at(&text, "Vec::new", 0, 1), "List"),
        "this name is defined or used outside the project and cannot be renamed here"
    );
    assert_eq!(err(at(&text, "fn main", 0, 0), "x"), "there is nothing here that can be renamed");
}

#[test]
fn rename_rejects_capture_and_collisions() {
    let source = r#"
use shapes::{area, width};
fn main() {
    let value = 1;
    {
        let other = 2;
        println("{} {}", value, other);
    }
    println("{} {}", area(), width());
}
"#;
    let ws = Workspace::new(&[
        ("src/main.ebe", source),
        ("src/shapes/shapes.ebe", "pub fn area() -> i32 { 1 }\npub fn width() -> i32 { 2 }"),
    ]);
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    for (offset, name) in [
        (at(source, "let value", 0, 5), "other"),
        (at(source, "let other", 0, 5), "value"),
        (at(source, "area()", 0, 1), "width"),
    ] {
        let error = engine.rename(&main, offset, name).unwrap_err();
        assert!(error.contains("would change name resolution or introduce errors"), "{error}");
    }
}

#[test]
fn rename_keeps_existing_errors_and_other_shorthand_bindings() {
    let source = r#"
struct Point { x: i32 }
fn main() {
    let x = 1;
    let point = Point { x };
    let Point { x } = point;
    println("{}", x);
    missing();
}
"#;
    let ws = Workspace::single(source);
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    let edits = engine.rename(&main, at(source, "struct Point { x", 0, 15), "across").unwrap();
    let [(_, edits)] = edits.try_into().unwrap();
    let text = apply(source, edits);
    assert!(text.contains("struct Point { across: i32 }"), "{text}");
    assert!(text.contains("let point = Point { across: x };"), "{text}");
    assert!(text.contains("let Point { across: x } = point;"), "{text}");
    assert!(text.contains("println(\"{}\", x);"), "{text}");
    assert!(text.contains("missing();"), "{text}");
    assert_eq!(std::fs::read_to_string(main).unwrap(), source);
    let diagnostics = engine.diagnostics(ebe_engine::View::Disk);
    assert!(diagnostics.values().flatten().any(|d| d.message.contains("`missing`")));
}

fn labels(engine: &Engine, ws: &Workspace, text: &str, offset: u32) -> Vec<String> {
    engine.set_overlay(&ws.path("src/main.ebe"), text.to_string());
    engine.completions(&ws.path("src/main.ebe"), offset).into_iter().map(|c| c.label).collect()
}

#[test]
fn completion() {
    let ws = workspace();
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");

    // members of a value, while the line is still being typed
    let typing = MAIN.replace("    let x = p.x + LIMIT;", "    let x = p.x + LIMIT;\n    accounts_placeholder.");
    let typing = typing.replace("accounts_placeholder.", "p.");
    let found = labels(&engine, &ws, &typing, at(&typing, "\n    p.", 0, 7));
    assert_eq!(found, ["clone", "x", "y"]);

    // fields and methods of a struct of this package, including private ones
    let typing = MAIN.replace("    sum\n}", "    accounts[0].\n    sum\n}");
    let found = labels(&engine, &ws, &typing, at(&typing, "accounts[0].", 0, 12));
    assert_eq!(found, ["balance", "clone", "deposit", "owner"]);

    // a `String` offers its own methods and those of `str`
    let typing = MAIN.replace("    sum\n}", "    accounts[0].owner.tr\n    sum\n}");
    let found = labels(&engine, &ws, &typing, at(&typing, "owner.tr", 0, 8));
    for expected in ["push_str", "len", "trim", "truncate", "split", "as_str"] {
        assert!(found.contains(&expected.to_string()), "missing {expected} in {found:?}");
    }

    // a `Vec` offers its own methods and those of `[T]` and `[mut T]`
    let typing = MAIN.replace("    sum\n}", "    accounts.so\n    sum\n}");
    let found = labels(&engine, &ws, &typing, at(&typing, "accounts.so", 0, 11));
    for expected in ["push", "len", "sort", "contains", "first", "chunks", "iter_mut", "as_mut_slice"] {
        assert!(found.contains(&expected.to_string()), "missing {expected} in {found:?}");
    }

    // after `::`: a package, an enum, a number type
    let typing = MAIN.replace("    sum\n}", "    shapes::\n    sum\n}");
    assert_eq!(labels(&engine, &ws, &typing, at(&typing, "    shapes::", 0, 12)), ["Point", "area"]);
    let typing = MAIN.replace("    sum\n}", "    Shape::\n    sum\n}");
    assert_eq!(labels(&engine, &ws, &typing, at(&typing, "    Shape::", 0, 11)), ["Circle", "Empty"]);
    let typing = MAIN.replace("    sum\n}", "    i32::\n    sum\n}");
    assert_eq!(labels(&engine, &ws, &typing, at(&typing, "    i32::", 0, 9)), ["MAX", "MIN", "from_be", "from_be_bytes", "from_le", "from_le_bytes", "from_ne_bytes"]);
    let typing = MAIN.replace("    sum\n}", "    str::\n    sum\n}");
    assert_eq!(labels(&engine, &ws, &typing, at(&typing, "    str::", 0, 9)), ["from_utf8"]);
    let typing = MAIN.replace("    sum\n}", "    Vec::\n    sum\n}");
    let found = labels(&engine, &ws, &typing, at(&typing, "    Vec::", 0, 9));
    assert!(found.contains(&"new".to_string()) && found.contains(&"with_capacity".to_string()), "{found:?}");

    // a bare word: variables above the cursor, items, imports, the prelude, keywords
    let typing = MAIN.replace("    sum\n}", "    su\n    sum\n}");
    engine.set_overlay(&main, typing.clone());
    let found = engine.completions(&main, at(&typing, "    su\n", 0, 6));
    let kind = |label: &str| found.iter().find(|c| c.label == label).map(|c| c.kind);
    assert_eq!(kind("sum"), Some(CompletionKind::Variable));
    assert_eq!(kind("accounts"), Some(CompletionKind::Variable));
    assert_eq!(kind("bonus"), Some(CompletionKind::Variable));
    assert_eq!(kind("total"), Some(CompletionKind::Function));
    assert_eq!(kind("LIMIT"), Some(CompletionKind::Constant));
    assert_eq!(kind("Account"), Some(CompletionKind::Struct));
    assert_eq!(kind("area"), Some(CompletionKind::Package));
    assert_eq!(kind("Some"), Some(CompletionKind::EnumMember));
    assert_eq!(kind("println"), Some(CompletionKind::Function));
    assert_eq!(kind("while"), Some(CompletionKind::Keyword));
    // not the variables of another function, nor ones declared further down
    assert_eq!(kind("p"), None);
    assert_eq!(kind("q"), None);
    let detail = found.iter().find(|c| c.label == "accounts").and_then(|c| c.detail.clone());
    assert_eq!(detail.as_deref(), Some("&Vec<Account>"));
}

#[test]
fn signature_help() {
    let ws = workspace();
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    let help = engine.signature_help(&main, at(MAIN, "total(&accounts, 1)", 0, 6)).unwrap();
    assert_eq!(help.label, "fn total(accounts: &Vec<Account>, bonus: i64) -> i64");
    assert_eq!((help.params.len(), help.active), (2, 0));
    let help = engine.signature_help(&main, at(MAIN, "total(&accounts, 1)", 0, 17)).unwrap();
    assert_eq!(help.active, 1);
    // a method call does not show `self`
    let help = engine.signature_help(&main, at(MAIN, "accounts.push(", 0, 14)).unwrap();
    assert_eq!(help.label, "fn push(value: T)");
    // a nested call belongs to the inner function
    let help = engine.signature_help(&main, at(MAIN, "String::from(\"ann\")", 0, 13)).unwrap();
    assert_eq!(help.label, "fn from(s: str) -> String");
    assert!(engine.signature_help(&main, at(MAIN, "let p = Point", 0, 4)).is_none());
}

#[test]
fn completion_respects_shadowing_and_expression_scopes() {
    let text = r#"
fn example(param: i32) {
    let name = 1;
    { let name = true; let private = 1; inside(); }
    if let Some(branch) = Some(3) { yes(); } else { no(); }
    let next = { initializer(); 1 };
    outside();
}
"#;
    let ws = Workspace::single(text);
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    let names = |marker| engine.completions(&main, at(text, marker, 0, 0));
    let inside = names("inside()");
    assert!(inside.iter().any(|c| c.label == "name" && c.detail.as_deref() == Some("bool")), "{inside:?}");
    assert!(inside.iter().any(|c| c.label == "private"));
    assert!(inside.iter().any(|c| c.label == "param"));
    assert!(names("yes()").iter().any(|c| c.label == "branch"));
    assert!(!names("no()").iter().any(|c| c.label == "branch"));
    assert!(!names("initializer()").iter().any(|c| c.label == "next"));
    let outside = names("outside()");
    assert!(outside.iter().any(|c| c.label == "name" && c.detail.as_deref() == Some("i32")), "{outside:?}");
    assert!(!outside.iter().any(|c| c.label == "private"));
}

#[test]
fn signature_help_counts_only_arguments_of_the_current_call() {
    let text = r#"
fn named(a: str, b: i32, c: i32) {}
fn add(x: i32, y: i32) -> i32 { x + y }
fn main() {
    named("a,b)", /* comma, and parens () */ add(1, 2), 3);
}
"#;
    let ws = Workspace::single(text);
    let engine = ws.engine();
    let path = ws.path("src/main.ebe");
    let signature = |marker, column| engine.signature_help(&path, at(text, marker, 0, column)).unwrap();
    let outer = signature("add(1, 2), 3", 0);
    assert_eq!((outer.label.as_str(), outer.active), ("fn named(a: str, b: i32, c: i32)", 1));
    let inner = signature("add(1, 2), 3", 7);
    assert_eq!((inner.label.as_str(), inner.active), ("fn add(x: i32, y: i32) -> i32", 1));
    assert_eq!(signature(", 3);", 2).active, 2);

    let incomplete = text.replace("add(1, 2), 3);", "add(1, 2), ");
    engine.set_overlay(&path, incomplete.clone());
    let at = at(&incomplete, "add(1, 2), ", 0, 11);
    assert_eq!(engine.signature_help(&path, at).unwrap().active, 2);
}

const TRAITS: &str = r#"/// Something with an area.
trait Shape {
    fn area(&self) -> f64;
    fn unit() -> Self;
}

struct Circle { r: f64 }

impl Shape for Circle {
    fn area(&self) -> f64 { self.r }
    fn unit() -> Circle { Circle { r: 1.0 } }
}

fn main() {
    let c = Circle::unit();
    println("{} {}", c.area(), Shape::area(&c));
}
"#;

#[test]
fn traits_in_the_editor() {
    let ws = Workspace::new(&[("src/main.ebe", TRAITS)]);
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");

    let symbols = engine.document_symbols(&main);
    let shown: Vec<(String, SymbolKind)> = symbols.iter().map(|s| (s.name.clone(), s.kind)).collect();
    assert_eq!(
        shown[..3],
        [
            ("Shape".to_string(), SymbolKind::Trait),
            ("area".to_string(), SymbolKind::Method),
            ("unit".to_string(), SymbolKind::Method),
        ]
    );

    // the trait, where an impl names it
    let hover = engine.hover(&main, at(TRAITS, "Shape for", 0, 1)).unwrap().contents;
    assert!(hover.contains("trait Shape {\n    fn area(&self) -> f64;\n    fn unit() -> Self;\n}"), "{hover}");
    assert!(hover.contains("Something with an area."), "{hover}");
    let decl = engine.definition(&main, at(TRAITS, "Shape for", 0, 1)).unwrap();
    assert_eq!(line_of(TRAITS, decl.span.0), 2);

    // a method called with a dot is the one of the impl; called through the trait it is the
    // trait's declaration
    let dotted = engine.definition(&main, at(TRAITS, "c.area()", 0, 3)).unwrap();
    assert_eq!(line_of(TRAITS, dotted.span.0), 10);
    let through = engine.definition(&main, at(TRAITS, "Shape::area", 0, 8)).unwrap();
    assert_eq!(line_of(TRAITS, through.span.0), 3);
    let assoc = engine.definition(&main, at(TRAITS, "Circle::unit", 0, 9)).unwrap();
    assert_eq!(line_of(TRAITS, assoc.span.0), 11);

    let tokens = engine.semantic_tokens(&main);
    let kind_at = |offset: u32| tokens.iter().find(|t| t.span.0 == offset).map(|t| t.kind);
    assert_eq!(kind_at(at(TRAITS, "Shape {", 0, 0)), Some(ebe_ide::TokenKind::Interface));
    assert_eq!(kind_at(at(TRAITS, "Shape for", 0, 0)), Some(ebe_ide::TokenKind::Interface));
    assert_eq!(kind_at(at(TRAITS, "Shape::area", 0, 0)), Some(ebe_ide::TokenKind::Interface));
    assert_eq!(kind_at(at(TRAITS, "c.area()", 0, 2)), Some(ebe_ide::TokenKind::Method));

    let completions = engine.completions(&main, at(TRAITS, "let c", 0, 0));
    let kind = |label: &str| completions.iter().find(|c| c.label == label).map(|c| c.kind);
    assert_eq!(kind("Shape"), Some(CompletionKind::Trait));
    assert_eq!(kind("trait"), Some(CompletionKind::Keyword));

    // after a dot: the methods the trait gives the type, not its functions without `self`
    let members = engine.completions(&main, at(TRAITS, "c.area()", 0, 2));
    let area = members.iter().find(|c| c.label == "area").expect("area");
    assert_eq!((area.kind, area.detail.as_deref()), (CompletionKind::Method, Some("fn area(&self) -> f64")));
    assert!(!members.iter().any(|c| c.label == "unit"), "{members:?}");
}

const STATICS: &str = r#"use core::sync::Atomic;

/// How often anything happened.
static HITS: Atomic<u64> = Atomic::new(0);

#[thread_local]
static DEPTH: i32 = 0;

fn main() {
    HITS.fetch_add(1);
    println("{} {}", HITS.load(), DEPTH);
}
"#;

#[test]
fn statics_in_the_editor() {
    let ws = Workspace::single(STATICS);
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    let hover = engine.hover(&main, at(STATICS, "HITS.load", 0, 1)).unwrap().contents;
    assert!(hover.contains("static HITS: Atomic<u64>"), "{hover}");
    assert!(hover.contains("How often anything happened."), "{hover}");
    let hover = engine.hover(&main, at(STATICS, "DEPTH)", 0, 1)).unwrap().contents;
    assert!(hover.contains("#[thread_local]\nstatic DEPTH: i32"), "{hover}");
    // every use and the declaration
    let uses = engine.references(&main, at(STATICS, "HITS.load", 0, 1), true);
    assert_eq!(uses.len(), 3, "{uses:?}");
    let symbols = engine.document_symbols(&main);
    let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["HITS", "DEPTH", "main"]);
    assert_eq!(symbols[0].kind, SymbolKind::Constant);
}

#[test]
fn inlay_hints_for_types_and_parameters() {
    use ebe_ide::InlayKind;
    let ws = common::Workspace::single(
        "struct Size { width: i32, height: i32 }\n\nfn area(width: i32, height: i32) -> i32 { width * height }\n\nfn twice(count: i32) -> i32 { count * 2 }\n\nfn main() {\n    let size = Size { width: 2, height: 3 };\n    let written: i32 = 1;\n    let height = 4;\n    let total = area(size.width, height) + area(5, 6) + twice(written) + twice(7);\n    let mut names = Vec::new();\n    names.push(\"a\");\n    println(\"{} {}\", total, names.len());\n}\n",
    );
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    let text = std::fs::read_to_string(&main).unwrap();
    let hints = engine.inlay_hints(&main, (0, text.len() as u32));
    let shown: Vec<(String, String)> = hints
        .iter()
        .map(|h| {
            let before: String = text[..h.offset as usize].chars().rev().take_while(|c| !c.is_whitespace() && *c != '(').collect::<String>().chars().rev().collect();
            (before, h.label.clone())
        })
        .collect();
    let types: Vec<&str> = hints.iter().filter(|h| h.kind == InlayKind::Type).map(|h| h.label.as_str()).collect();
    assert_eq!(types, [": Size", ": i32", ": i32", ": Vec<str>"], "{shown:?}");
    let params: Vec<&str> = hints.iter().filter(|h| h.kind == InlayKind::Parameter).map(|h| h.label.as_str()).collect();
    // `size.width` and `height` say what they are; `5`, `6` and the one literal of `twice` do not
    assert_eq!(params, ["width:", "height:", "count:"], "{shown:?}");
}

const NAV: &str = "use core::Cell;\nuse core::swap;\n\n// a shape\n// with an area\ntrait Area {\n    fn area(&self) -> f64;\n}\n\nstruct Square { side: f64 }\n\nimpl Area for Square {\n    fn area(&self) -> f64 { self.side * self.side }\n}\n\nfn main() {\n    let s = Square { side: 2.0 };\n    let total = s.area() + s.area();\n    println(\"{}\", total);\n}\n";

#[test]
fn navigation_across_a_project() {
    use ebe_ide::FoldKind;
    let ws = common::Workspace::new(&[
        ("src/main.ebe", NAV),
        ("src/shapes/round/mod.ebe", "// Group marker.\n"),
        ("src/shapes/round/shapes.ebe", "pub struct Circle { pub radius: f64 }\n\npub fn unit_circle() -> Circle { Circle { radius: 1.0 } }\n"),
    ]);
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    let at = |needle: &str, skip: usize| (NAV.find(needle).unwrap() + skip) as u32;
    let line = |offset: u32| NAV[..offset as usize].matches('\n').count();

    // workspace symbols, matched by the letters of the query in order
    let found: Vec<(String, String)> = engine.workspace_symbols("circ").into_iter().map(|s| (s.name, s.container)).collect();
    assert_eq!(found, [("Circle".to_string(), "shapes".to_string()), ("unit_circle".to_string(), "shapes".to_string())]);
    assert!(engine.workspace_symbols("sq").iter().any(|s| s.name == "Square" && s.container.is_empty()));

    // from the trait to its impl, from its method to the impl's method, from a type to its impls
    let impls = engine.implementations(&main, at("trait Area", 6));
    assert_eq!(impls.iter().map(|l| line(l.span.0)).collect::<Vec<_>>(), [11]);
    let methods = engine.implementations(&main, at("fn area(&self) -> f64;", 3));
    assert_eq!(methods.iter().map(|l| line(l.span.0)).collect::<Vec<_>>(), [12]);
    let for_type = engine.implementations(&main, at("struct Square", 7));
    assert_eq!(for_type.len(), 1);

    // the uses of `s` in this file, its declaration marked
    let marks = engine.highlights(&main, at("let s", 4));
    assert_eq!(marks.iter().filter(|(_, decl)| *decl).count(), 1);
    assert_eq!(marks.len(), 3);

    let folds = engine.folding_ranges(&main);
    assert!(folds.iter().any(|(span, kind)| *kind == FoldKind::Imports && line(span.0) == 0 && line(span.1) == 1), "{folds:?}");
    assert!(folds.iter().any(|(span, kind)| *kind == FoldKind::Comment && line(span.0) == 3 && line(span.1) == 4), "{folds:?}");
    assert!(folds.iter().any(|(span, kind)| *kind == FoldKind::Region && line(span.0) == 15 && line(span.1) == 19), "{folds:?}");

    // expanding the selection from `side` in `self.side`: the name, the field access, the
    // product, the body ...
    let steps = &engine.selection_ranges(&main, &[at("self.side *", 6)])[0];
    let texts: Vec<&str> = steps.iter().map(|(a, b)| &NAV[*a as usize..*b as usize]).collect();
    assert_eq!(&texts[..3], ["side", "self.side", "self.side * self.side"]);
    assert!(texts.last().unwrap().starts_with("use core::Cell;"));
}

const EXAMPLES: &str = r#"/// Twice the number.
///
/// ```no_run
/// # let base = 3;
/// println("{}", twice(base));
/// ```
///
/// ```toml
/// # a comment stays
/// ```
fn twice(n: i32) -> i32 { n * 2 }

//// not part of the doc
fn main() {
    println("{}", twice(1));
}
"#;

#[test]
fn a_hover_shows_examples_as_the_pages_do() {
    let ws = Workspace::new(&[("src/main.ebe", EXAMPLES)]);
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    let hover = engine.hover(&main, at(EXAMPLES, "twice(1)", 0, 1)).unwrap().contents;
    assert!(hover.contains("```ebe\nprintln(\"{}\", twice(base));\n```"), "{hover}");
    assert!(!hover.contains("let base"), "{hover}");
    assert!(hover.contains("```toml\n# a comment stays\n```"), "{hover}");
}

const SNIPPET: &str = r#"/// Opens it.
///
/// ```ebe file="examples/blink.ebe" region="open"
/// ```
fn open() -> i32 { 1 }

fn main() {
    println("{}", open());
}
"#;

#[test]
fn a_hover_shows_the_example_files_a_comment_names() {
    let ws = Workspace::new(&[
        ("src/main.ebe", SNIPPET),
        ("examples/blink.ebe", "fn main() {\n    // region: open\n    let w = open();\n    // endregion\n}\n"),
    ]);
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    let hover = engine.hover(&main, at(SNIPPET, "open())", 0, 1)).unwrap().contents;
    assert!(hover.contains("```ebe\nlet w = open();\n```"), "{hover}");
    assert!(!hover.contains("file="), "{hover}");
}
