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
    let (start, _) =
        text.match_indices(needle).nth(nth).unwrap_or_else(|| panic!("no `{needle}` #{nth}"));
    (start + into) as u32
}

fn line_of(text: &str, offset: u32) -> usize {
    text[..offset as usize].matches('\n').count() + 1
}

fn lines(ws: &Workspace, text: &str, locations: Vec<ebe_ide::Location>) -> Vec<String> {
    let mut out: Vec<String> = locations
        .into_iter()
        .map(|l| {
            let rel =
                l.path.strip_prefix(&ws.root).unwrap().display().to_string().replace('\\', "/");
            let source = if rel == "src/main.ebe" {
                text.to_string()
            } else {
                std::fs::read_to_string(&l.path).unwrap()
            };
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
            ("impl Account".to_string(), SymbolKind::Impl, 1),
            ("total".to_string(), SymbolKind::Function, 0),
            ("main".to_string(), SymbolKind::Function, 0),
        ]
    );
    assert_eq!(
        (symbols[3].children[0].name.as_str(), symbols[3].children[0].kind),
        ("deposit", SymbolKind::Method)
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
    assert!(
        text.contains("use shapes::{Point, surface};") && text.contains("shapes::surface(q)"),
        "{text}"
    );
    assert!(
        std::fs::read_to_string(ws.path("src/shapes/shapes.ebe"))
            .unwrap()
            .contains("pub fn surface(p: Point)")
    );

    // a field: the shorthand `Point { x, .. }` has to spell the field out
    engine.sync_disk();
    let text = read();
    rename(&ws, &engine, at(&text, "p.x", 0, 2), "across").unwrap();
    let text = read();
    assert!(text.contains("Point { across: 1, y: 2 }"), "{text}");
    assert!(text.contains("let q = Point { across: x, y: surface(p) };"), "{text}");
    assert!(
        std::fs::read_to_string(ws.path("src/shapes/shapes.ebe"))
            .unwrap()
            .contains("pub across: i32")
    );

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

const FAMILY_MAIN: &str = r#"use shapes::{Circle, Rect, Shape, total};

struct Tag { text: String }

impl Fmt for Tag {
    fn fmt(&self, out: &mut String) { out.push_str(self.text.as_str()); }
}

fn main() {
    let big = Circle { r: 2.0 };
    let wide = Rect { w: 1.0, h: 2.0 };
    println("{} {}", big.area(), wide.area());
    println("{} {}", big.scale(2.0).r, wide.scale(2.0).w);
    let mut items: Vec<Box<dyn Shape>> = Vec::new();
    items.push(Box::new(big));
    println("{} {} {}", total(&items), wide.name(), Tag { text: String::from("t") });
}
"#;

const FAMILY_SHAPES: &str = r#"pub trait Shape {
    fn area(&self) -> f64;
    fn name(&self) -> str;
    fn describe(&self) -> String {
        format("{} of {}", self.name(), self.area())
    }
}

pub struct Circle { pub r: f64 }

pub struct Rect { pub w: f64, pub h: f64 }

impl Circle {
    pub fn scale(&self, by: f64) -> Circle { Circle { r: self.r * by } }
}

impl Rect {
    pub fn scale(&self, by: f64) -> Rect { Rect { w: self.w * by, h: self.h * by } }
}

impl Shape for Circle {
    fn area(&self) -> f64 { 3.0 * self.r * self.r }
    fn name(&self) -> str { "circle" }
}

impl Shape for Rect {
    fn area(&self) -> f64 { self.w * self.h }
    fn name(&self) -> str { "rect" }
}

pub fn total(items: &Vec<Box<dyn Shape>>) -> f64 {
    let mut sum = 0.0;
    for item in &items {
        sum += item.area();
    }
    sum
}
"#;

fn family() -> Workspace {
    Workspace::new(&[("src/main.ebe", FAMILY_MAIN), ("src/shapes/shapes.ebe", FAMILY_SHAPES)])
}

#[test]
fn a_trait_method_and_the_methods_implementing_it_are_found_together() {
    let ws = family();
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    let shapes = ws.path("src/shapes/shapes.ebe");
    let everything = [
        "src/main.ebe:12",
        "src/main.ebe:12",          // `big.area()` and `wide.area()`
        "src/shapes/shapes.ebe:2",  // the trait's declaration
        "src/shapes/shapes.ebe:22", // the method of the impl for `Circle`
        "src/shapes/shapes.ebe:27", // and for `Rect`
        "src/shapes/shapes.ebe:34", // the call on a `dyn Shape`
        "src/shapes/shapes.ebe:5",  // the call on `self` in the trait
    ];
    // from the trait's declaration, and from a call that goes through the trait
    let found = engine.references(&shapes, at(FAMILY_SHAPES, "fn area", 0, 4), true);
    assert_eq!(lines(&ws, FAMILY_MAIN, found), everything);
    let found = engine.references(&shapes, at(FAMILY_SHAPES, "item.area", 0, 6), true);
    assert_eq!(lines(&ws, FAMILY_MAIN, found), everything);
    // without the declarations: the four calls
    let found = engine.references(&shapes, at(FAMILY_SHAPES, "fn area", 0, 4), false);
    assert_eq!(
        lines(&ws, FAMILY_MAIN, found),
        [
            "src/main.ebe:12",
            "src/main.ebe:12",
            "src/shapes/shapes.ebe:34",
            "src/shapes/shapes.ebe:5"
        ]
    );

    // from the method of one impl: its own uses, and the trait's, which may be calls of it;
    // not the other impl nor the calls that are known to be the other's
    let circle = [
        "src/main.ebe:12",
        "src/shapes/shapes.ebe:2",
        "src/shapes/shapes.ebe:22",
        "src/shapes/shapes.ebe:34",
        "src/shapes/shapes.ebe:5",
    ];
    let found = engine.references(&shapes, at(FAMILY_SHAPES, "fn area", 1, 4), true);
    assert_eq!(lines(&ws, FAMILY_MAIN, found), circle);
    let found = engine.references(&main, at(FAMILY_MAIN, "big.area", 0, 5), true);
    assert_eq!(lines(&ws, FAMILY_MAIN, found), circle);

    // methods of the same name that belong to no trait stay apart
    let found = engine.references(&shapes, at(FAMILY_SHAPES, "pub fn scale", 0, 8), true);
    assert_eq!(lines(&ws, FAMILY_MAIN, found), ["src/main.ebe:13", "src/shapes/shapes.ebe:14"]);

    // an impl of a trait of the core library: its method, without the uses of the
    // trait's method inside the library
    let found = engine.references(&main, at(FAMILY_MAIN, "fn fmt", 0, 4), true);
    assert_eq!(lines(&ws, FAMILY_MAIN, found), ["src/main.ebe:6"]);
}

#[test]
fn renaming_a_trait_method_renames_its_impls_and_calls() {
    for (file, needle, nth, into) in [
        ("src/shapes/shapes.ebe", "fn area", 0, 4), // the trait's declaration
        ("src/shapes/shapes.ebe", "fn area", 2, 4), // the method of the impl for `Rect`
        ("src/main.ebe", "big.area", 0, 5),         // a call on a `Circle`
        ("src/shapes/shapes.ebe", "item.area", 0, 6), // a call on a `dyn Shape`
    ] {
        let ws = family();
        let engine = ws.engine();
        let path = ws.path(file);
        let text = std::fs::read_to_string(&path).unwrap();
        let offset = at(&text, needle, nth, into);
        assert!(
            ebe_ide::IdeSession::prepare_rename(
                &mut engine.session(ebe_engine::View::Editor),
                &path,
                offset
            )
            .is_some()
        );
        let edits = engine.rename(&path, offset, "surface").unwrap();
        let count: usize = edits.iter().map(|(_, e)| e.len()).sum();
        assert_eq!(count, 7, "from {needle} #{nth}: {edits:?}");
        for (path, edits) in edits {
            let text = std::fs::read_to_string(&path).unwrap();
            std::fs::write(&path, apply(&text, edits)).unwrap();
        }
        let main = std::fs::read_to_string(ws.path("src/main.ebe")).unwrap();
        let shapes = std::fs::read_to_string(ws.path("src/shapes/shapes.ebe")).unwrap();
        assert!(main.contains("big.surface(), wide.surface()"), "{main}");
        assert_eq!(shapes.matches("fn surface(&self) -> f64").count(), 3, "{shapes}");
        assert!(
            shapes.contains("self.name(), self.surface()") && shapes.contains("item.surface()"),
            "{shapes}"
        );
        // the other method of the trait, which is implemented twice as well, is as it was
        assert_eq!(shapes.matches("fn name(&self) -> str").count(), 3, "{shapes}");
        assert!(!main.contains("area") && !shapes.contains("area"));
        engine.sync_disk();
        let result = engine.build();
        assert!(result.output.is_some(), "{}", common::render(&ws.root, &result));
    }

    // a name that one of the types has already is refused, with nothing changed
    let ws = family();
    let engine = ws.engine();
    let shapes = ws.path("src/shapes/shapes.ebe");
    assert_eq!(
        engine.rename(&shapes, at(FAMILY_SHAPES, "fn area", 0, 4), "scale").unwrap_err(),
        "renaming to `scale` would change name resolution or introduce errors"
    );
    // a method of an impl of a trait that is declared elsewhere says so, and is not offered
    let main = ws.path("src/main.ebe");
    let fmt = at(FAMILY_MAIN, "fn fmt", 0, 4);
    assert_eq!(
        engine.rename(&main, fmt, "show").unwrap_err(),
        "this method implements a trait that is declared or implemented outside the project, where it cannot be renamed"
    );
    assert!(
        ebe_ide::IdeSession::prepare_rename(
            &mut engine.session(ebe_engine::View::Editor),
            &main,
            fmt
        )
        .is_none()
    );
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
    let typing = MAIN
        .replace("    let x = p.x + LIMIT;", "    let x = p.x + LIMIT;\n    accounts_placeholder.");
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
    for expected in
        ["push", "len", "sort", "contains", "first", "chunks", "iter_mut", "as_mut_slice"]
    {
        assert!(found.contains(&expected.to_string()), "missing {expected} in {found:?}");
    }

    // after `::`: a package, an enum, a number type
    let typing = MAIN.replace("    sum\n}", "    shapes::\n    sum\n}");
    assert_eq!(
        labels(&engine, &ws, &typing, at(&typing, "    shapes::", 0, 12)),
        ["Point", "area"]
    );
    let typing = MAIN.replace("    sum\n}", "    Shape::\n    sum\n}");
    assert_eq!(
        labels(&engine, &ws, &typing, at(&typing, "    Shape::", 0, 11)),
        ["Circle", "Empty"]
    );
    let typing = MAIN.replace("    sum\n}", "    i32::\n    sum\n}");
    assert_eq!(
        labels(&engine, &ws, &typing, at(&typing, "    i32::", 0, 9)),
        ["MAX", "MIN", "from_be", "from_be_bytes", "from_le", "from_le_bytes", "from_ne_bytes"]
    );
    let typing = MAIN.replace("    sum\n}", "    str::\n    sum\n}");
    assert_eq!(labels(&engine, &ws, &typing, at(&typing, "    str::", 0, 9)), ["from_utf8"]);
    let typing = MAIN.replace("    sum\n}", "    Vec::\n    sum\n}");
    let found = labels(&engine, &ws, &typing, at(&typing, "    Vec::", 0, 9));
    assert!(
        found.contains(&"new".to_string()) && found.contains(&"with_capacity".to_string()),
        "{found:?}"
    );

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
    // an imported item is what it is where it is declared, with its signature
    assert_eq!(kind("area"), Some(CompletionKind::Function));
    assert_eq!(kind("Point"), Some(CompletionKind::Struct));
    assert_eq!(kind("shapes"), Some(CompletionKind::Package));
    let detail = found.iter().find(|c| c.label == "area").and_then(|c| c.detail.clone());
    assert_eq!(detail.as_deref(), Some("fn area(p: Point) -> i32"));
    assert_eq!(kind("Some"), Some(CompletionKind::EnumMember));
    assert_eq!(kind("println"), Some(CompletionKind::Function));
    assert_eq!(kind("while"), Some(CompletionKind::Keyword));
    // not the variables of another function, nor ones declared further down
    assert_eq!(kind("p"), None);
    assert_eq!(kind("q"), None);
    let detail = found.iter().find(|c| c.label == "accounts").and_then(|c| c.detail.clone());
    assert_eq!(detail.as_deref(), Some("&Vec<Account>"));
}

const MEMBERS: &str = r#"trait Shape {
    fn area(&self) -> f64;
    fn name(&self) -> str { "shape" }
    fn unit() -> Self;
}

trait Named: Shape {
    fn label(&self) -> String;
}

struct Circle { r: f64 }

impl Shape for Circle {
    fn area(&self) -> f64 { 3.0 * self.r * self.r }
    fn unit() -> Circle { Circle { r: 1.0 } }
}

impl Circle {
    fn grow(&mut self, by: f64) { self.r += by; }
}

fn generic<T: Shape>(v: T) -> f64 {
    v.area()
}

fn named<T>(v: &T) -> f64 where T: Named {
    v.area()
}

fn main() {
    let boxed: Box<Circle> = Box::new(Circle { r: 1.0 });
    let object: Box<dyn Shape> = Box::new(Circle { r: 2.0 });
    let circle = Circle { r: 3.0 };
    let borrowed: &dyn Shape = &circle;
    println("{} {}", boxed.area(), boxed.r);
    println("{} {}", object.area(), borrowed.area());
    println("{} {}", generic(Circle { r: 4.0 }), circle.r);
}
"#;

#[test]
fn members_come_through_a_box_a_dyn_value_and_the_bounds_of_a_type_parameter() {
    let ws = Workspace::new(&[("src/main.ebe", MEMBERS)]);
    let engine = ws.engine();
    let after = |anchor: &str, line: &str| -> Vec<String> {
        let typing = MEMBERS.replacen(anchor, &format!("{line}\n{anchor}"), 1);
        let offset = at(MEMBERS, anchor, 0, line.len());
        labels(&engine, &ws, &typing, offset)
    };
    let print = "    println(\"{} {}\", boxed.area(), boxed.r);";
    let has =
        |found: &[String], names: &[&str]| names.iter().all(|n| found.contains(&n.to_string()));

    // a `Box<T>`: its own methods, then the fields and methods of what it holds
    let boxed = after(print, "    boxed.");
    assert!(has(&boxed, &["r", "area", "name", "grow", "into_inner"]), "{boxed:?}");
    // not the methods of a trait whose impl for `Box` asks of `T` what a `Circle` is not:
    // `impl<I: Iterator> Iterator for Box<I>`
    for wrong in ["all", "any", "chain", "map", "next", "unit"] {
        assert!(!boxed.contains(&wrong.to_string()), "`{wrong}` in {boxed:?}");
    }

    // a `Box<dyn Trait>`: the methods of the trait that can be called on a `dyn` value
    let object = after(print, "    object.");
    assert!(has(&object, &["area", "name", "into_inner"]), "{object:?}");
    for wrong in ["r", "grow", "unit", "all", "any", "chain", "map"] {
        assert!(!object.contains(&wrong.to_string()), "`{wrong}` in {object:?}");
    }

    // a `&dyn Trait`
    assert_eq!(after(print, "    borrowed."), ["area", "name"]);

    // a type parameter: the methods of its bounds, and of the traits those ask for
    assert_eq!(after("    v.area()\n}\n\nfn named", "    v."), ["area", "name"]);
    assert_eq!(after("    v.area()\n}\n\nfn main", "    v."), ["area", "label", "name"]);

    // the plain value is as it was
    assert_eq!(after(print, "    circle."), ["area", "clone", "grow", "name", "r"]);
}

const PLACES: &str = r#"use shapes::{Point, area};

struct Counter { count: i32, label: String }

enum Shade { Plain, Named { label: String, depth: u8 } }

trait Sized2 {
    fn width(&self) -> i32;
    fn height(&self) -> i32;
}

impl Sized2 for Counter {
    fn width(&self) -> i32 { self.count }
}

fn main() {
    let limit = 3;
    let counter = Counter { count: limit, label: String::from("c") };
    let shade = Shade::Plain;
    println("{} {}", counter.count, area(Point { x: 1, y: 2 }));
}
"#;

#[test]
fn completion_follows_the_place_the_cursor_is_at() {
    let ws = Workspace::new(&[
        ("src/main.ebe", PLACES),
        ("src/shapes/shapes.ebe", SHAPES),
        ("src/shapes/round/round.ebe", "pub fn circle() -> i32 { 1 }\n"),
        ("src/tools/tools.ebe", "pub fn hammer() {}\n"),
    ]);
    let engine = ws.engine();
    // the text with `line` put in front of `anchor`, and the completions at the `|` in it
    let typed = |anchor: &str, line: &str| -> Vec<String> {
        let cursor = line.find('|').unwrap();
        let line = line.replace('|', "");
        let typing = PLACES.replacen(anchor, &format!("{line}{anchor}"), 1);
        let offset = at(&typing, &line, 0, cursor);
        labels(&engine, &ws, &typing, offset)
    };
    let print = "    println(";

    // the fields of a struct literal: all of them, then the ones not written yet
    assert_eq!(typed(print, "    let other = Counter { | };\n"), ["count", "label"]);
    assert_eq!(typed(print, "    let other = Counter { count: 1, la| };\n"), ["label"]);
    // of a struct of another package, of a variant, and in patterns
    assert_eq!(typed(print, "    let p = Point { x: 1, | };\n"), ["y"]);
    assert_eq!(typed(print, "    let Counter { | } = counter;\n"), ["count", "label"]);
    assert_eq!(typed(print, "    if let Shade::Named { depth, | } = shade {}\n"), ["label"]);
    assert_eq!(typed(print, "    let named = Shade::Named { | };\n"), ["depth", "label"]);
    // a literal that is not closed yet, which leaves the braces of the rest of the file
    // unbalanced: nothing after `{`, a first field, a path of two names
    assert_eq!(typed(print, "    let other = Counter { |\n"), ["count", "label"]);
    assert_eq!(typed(print, "    let other = Counter {|\n"), ["count", "label"]);
    assert_eq!(typed(print, "    let other = Counter { la|\n"), ["count", "label"]);
    assert_eq!(typed(print, "    let other = Counter { count: 1, |\n"), ["label"]);
    assert_eq!(typed(print, "    let named = Shade::Named { |\n"), ["depth", "label"]);
    assert_eq!(typed(print, "    let p = Point { |\n"), ["x", "y"]);
    // a block is not a literal: after a condition, a loop, a value that is not a type
    for block in [
        "    if limit > 1 { |\n",
        "    loop { |\n",
        "    { |\n",
        "    match limit { |\n",
        "    limit { |\n",
    ] {
        let names = typed(print, block);
        assert!(
            names.contains(&"limit".to_string()) && names.contains(&"counter".to_string()),
            "{block}: {names:?}"
        );
    }
    // the value of a field is an expression like any other
    let value = typed(print, "    let other = Counter { count: | };\n");
    assert!(
        value.contains(&"limit".to_string()) && value.contains(&"while".to_string()),
        "{value:?}"
    );

    // a `use`: the packages a path can start with, then what a package has
    assert_eq!(typed("struct Counter", "use |\n"), ["core", "shapes", "tools"]);
    assert_eq!(typed("struct Counter", "use shapes::|\n"), ["Point", "area", "round"]);
    assert_eq!(typed("struct Counter", "use shapes::{Point, |};\n"), ["Point", "area", "round"]);
    assert_eq!(typed("struct Counter", "use shapes::round::|\n"), ["circle"]);
    let core = typed("struct Counter", "use core::|\n");
    for expected in ["io", "fs", "math", "Vec", "Option"] {
        assert!(core.contains(&expected.to_string()), "missing {expected} in {core:?}");
    }
    // a package of the core library that nothing has used yet
    let json = typed("struct Counter", "use core::json::|\n");
    assert!(json.contains(&"from_str".to_string()), "{json:?}");

    // the methods an impl of a trait does not have yet
    assert_eq!(typed("    fn width(&self) -> i32 {", "    fn |\n"), ["height"]);

    // nothing of the program is written in a string or a comment
    assert_eq!(typed(print, "    println(\"cou|\");\n"), [""; 0]);
    assert_eq!(typed(print, "    // cou|\n"), [""; 0]);
    assert_eq!(typed(print, "    /* cou| */\n"), [""; 0]);
    // but after them it is
    let after = typed(print, "    println(\"cou\"); cou|\n");
    assert!(after.contains(&"counter".to_string()), "{after:?}");
}

#[test]
fn bare_names_are_ranked_by_how_near_they_are() {
    let ws = Workspace::new(&[("src/main.ebe", PLACES), ("src/shapes/shapes.ebe", SHAPES)]);
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    let at_word = |word: &str| {
        let typing = PLACES.replacen("    println(", &format!("    {word}\n    println("), 1);
        engine.set_overlay(&main, typing.clone());
        engine.completions(
            &main,
            at(&typing, &format!("    {word}\n    println("), 0, 4 + word.len()),
        )
    };
    let found = at_word("");
    let rank = |label: &str| {
        found
            .iter()
            .find(|c| c.label == label)
            .map(|c| c.rank)
            .unwrap_or_else(|| panic!("no {label}"))
    };
    // variables, then items and imports, the prelude, keywords, built-in functions
    assert_eq!([rank("counter"), rank("limit"), rank("shade")], [0, 0, 0]);
    assert_eq!([rank("Counter"), rank("main"), rank("area"), rank("Point")], [1, 1, 1, 1]);
    assert_eq!([rank("Some"), rank("Vec"), rank("i32")], [2, 2, 2]);
    assert_eq!([rank("while"), rank("let")], [3, 3]);
    assert_eq!([rank("println"), rank("size_of")], [4, 4]);
    let locals =
        found.iter().filter(|c| c.kind == CompletionKind::Variable).map(|c| c.rank).max().unwrap();
    let rest =
        found.iter().filter(|c| c.kind != CompletionKind::Variable).map(|c| c.rank).min().unwrap();
    assert!(locals < rest);
    // the compiler's intrinsics are left out until what is typed starts one
    let intrinsic = |c: &ebe_ide::Completion| {
        ["atomic_", "simd_", "int_"].iter().any(|p| c.label.starts_with(p))
    };
    assert!(
        !found.iter().any(intrinsic),
        "{:?}",
        found.iter().filter(|c| intrinsic(c)).collect::<Vec<_>>()
    );
    let found = at_word("at");
    assert!(found.iter().any(|c| c.label == "atomic_load" && c.rank == 5));
    assert!(!found.iter().any(|c| c.label.starts_with("simd_")));
}

#[test]
fn a_buffer_of_a_core_file_does_not_change_the_core_library() {
    let ws = workspace();
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    let before = engine.diagnostics(ebe_engine::View::Editor);
    // where "go to definition" on `Vec::new` leads
    let vec =
        engine.definition(&main, at(MAIN, "Vec::new", 0, 5)).expect("the definition of `new`").path;
    assert!(vec.ends_with("core/vec.ebe"), "{}", vec.display());
    // a keystroke in the buffer the editor opened there: `push` is gone from it
    let text = std::fs::read_to_string(&vec).unwrap();
    engine.set_overlay(&vec, text.replace("pub fn push(", "pub fn push_renamed("));
    let found = engine.diagnostics(ebe_engine::View::Editor);
    assert_eq!(found, before);
    // the project's own buffers are taken as before
    engine.set_overlay(&main, MAIN.replace("fn main()", "fn main() -> Nothing"));
    assert!(!engine.diagnostics(ebe_engine::View::Editor)[&main].is_empty());
}

const VARIANTS: &str = r#"struct Pair<A, B> { first: A, second: B }

impl<A, B> Pair<A, B> {
    fn swap(self) -> Pair<B, A> {
        Pair { first: self.second, second: self.first }
    }

    fn reset(&mut self, first: A) {
        self.first = first;
    }
}

enum Shade {
    Plain,
    Mixed(u8, u8),
    Named { label: String, depth: u8 },
}

fn main() {
    let mut pair = Pair { first: 1, second: true };
    pair.reset(2);
    let shade = Shade::Named { label: String::from("x"), depth: 1 };
    if let Shade::Mixed(a, b) = shade {
        println("{} {} {}", a, b, pair.swap().first);
    }
}
"#;

#[test]
fn variants_and_self_are_shown_as_they_are_written() {
    let ws = Workspace::new(&[("src/main.ebe", VARIANTS)]);
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    let hover = |needle: &str, nth: usize, into: usize| {
        engine.hover(&main, at(VARIANTS, needle, nth, into)).unwrap().contents
    };

    // a variant with named fields, where it is used and in the enum
    let named = hover("Shade::Named", 0, 8);
    assert!(named.contains("Shade::Named { label: String, depth: u8 }"), "{named}");
    let mixed = hover("Shade::Mixed", 0, 8);
    assert!(mixed.contains("Shade::Mixed(u8, u8)"), "{mixed}");
    let whole = hover("enum Shade", 0, 6);
    assert!(whole.contains("    Plain,") && whole.contains("    Mixed(u8, u8),"), "{whole}");
    assert!(whole.contains("    Named { label: String, depth: u8 },"), "{whole}");

    // `self` taken by value is not written `mut`; a variable that is, is shown so
    assert!(
        hover("swap(self)", 0, 6).contains("\nself: Pair<A, B>\n"),
        "{}",
        hover("swap(self)", 0, 6)
    );
    assert!(hover("let mut pair", 0, 9).contains("let mut pair: Pair<i32, bool>"));

    // the outline tells the two kinds of variants apart, and names the impl without
    // repeating its type parameters where it is the container of its methods
    let symbols = engine.document_symbols(&main);
    let shade = symbols.iter().find(|s| s.name == "Shade").unwrap();
    let variants: Vec<&str> = shade.children.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(variants, ["Plain", "Mixed(..)", "Named { .. }"]);
    assert!(symbols.iter().any(|s| s.name == "impl<A, B> Pair<A, B>" && s.children.len() == 2));
    let found: Vec<(String, String)> =
        engine.workspace_symbols("swap").into_iter().map(|s| (s.name, s.container)).collect();
    assert_eq!(found, [("swap".to_string(), "Pair<A, B>".to_string())]);
    // an impl is found by its methods, not as a thing of its own
    assert!(engine.workspace_symbols("impl").is_empty());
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
    assert!(
        inside.iter().any(|c| c.label == "name" && c.detail.as_deref() == Some("bool")),
        "{inside:?}"
    );
    assert!(inside.iter().any(|c| c.label == "private"));
    assert!(inside.iter().any(|c| c.label == "param"));
    assert!(names("yes()").iter().any(|c| c.label == "branch"));
    assert!(!names("no()").iter().any(|c| c.label == "branch"));
    assert!(!names("initializer()").iter().any(|c| c.label == "next"));
    let outside = names("outside()");
    assert!(
        outside.iter().any(|c| c.label == "name" && c.detail.as_deref() == Some("i32")),
        "{outside:?}"
    );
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
    let signature =
        |marker, column| engine.signature_help(&path, at(text, marker, 0, column)).unwrap();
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
    // the methods are under the trait that declares them and under the impl they are in,
    // which is named as it is written
    let shown: Vec<(&str, SymbolKind, Vec<&str>)> = symbols
        .iter()
        .map(|s| (s.name.as_str(), s.kind, s.children.iter().map(|c| c.name.as_str()).collect()))
        .collect();
    assert_eq!(
        shown,
        [
            ("Shape", SymbolKind::Trait, vec!["area", "unit"]),
            ("Circle", SymbolKind::Struct, vec!["r"]),
            ("impl Shape for Circle", SymbolKind::Impl, vec!["area", "unit"]),
            ("main", SymbolKind::Function, vec![]),
        ]
    );
    assert!(symbols.iter().flat_map(|s| &s.children).all(|c| c.kind != SymbolKind::Function));
    // the name of an impl is its header, inside the impl
    let header = at(TRAITS, "impl Shape for Circle", 0, 0);
    assert_eq!(symbols[2].name_span, (header, header + "impl Shape for Circle".len() as u32));
    assert!(symbols[2].span.0 <= header && symbols[2].name_span.1 <= symbols[2].span.1);
    // and the search across the project says which `area` is whose
    let mut found: Vec<(String, String)> =
        engine.workspace_symbols("area").into_iter().map(|s| (s.name, s.container)).collect();
    found.sort();
    assert_eq!(
        found,
        [
            ("area".to_string(), "Shape".to_string()),
            ("area".to_string(), "Shape for Circle".to_string())
        ]
    );

    // the trait, where an impl names it
    let hover = engine.hover(&main, at(TRAITS, "Shape for", 0, 1)).unwrap().contents;
    assert!(
        hover.contains("trait Shape {\n    fn area(&self) -> f64;\n    fn unit() -> Self;\n}"),
        "{hover}"
    );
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
    assert_eq!(
        (area.kind, area.detail.as_deref()),
        (CompletionKind::Method, Some("fn area(&self) -> f64"))
    );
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
            let before: String = text[..h.offset as usize]
                .chars()
                .rev()
                .take_while(|c| !c.is_whitespace() && *c != '(')
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            (before, h.label.clone())
        })
        .collect();
    let types: Vec<&str> =
        hints.iter().filter(|h| h.kind == InlayKind::Type).map(|h| h.label.as_str()).collect();
    assert_eq!(types, [": Size", ": i32", ": i32", ": Vec<str>"], "{shown:?}");
    let params: Vec<&str> =
        hints.iter().filter(|h| h.kind == InlayKind::Parameter).map(|h| h.label.as_str()).collect();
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
        (
            "src/shapes/round/shapes.ebe",
            "pub struct Circle { pub radius: f64 }\n\npub fn unit_circle() -> Circle { Circle { radius: 1.0 } }\n",
        ),
    ]);
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    let at = |needle: &str, skip: usize| (NAV.find(needle).unwrap() + skip) as u32;
    let line = |offset: u32| NAV[..offset as usize].matches('\n').count();

    // workspace symbols, matched by the letters of the query in order
    let found: Vec<(String, String)> =
        engine.workspace_symbols("circ").into_iter().map(|s| (s.name, s.container)).collect();
    assert_eq!(
        found,
        [
            ("Circle".to_string(), "shapes".to_string()),
            ("unit_circle".to_string(), "shapes".to_string())
        ]
    );
    assert!(
        engine.workspace_symbols("sq").iter().any(|s| s.name == "Square" && s.container.is_empty())
    );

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
    assert!(
        folds.iter().any(|(span, kind)| *kind == FoldKind::Imports
            && line(span.0) == 0
            && line(span.1) == 1),
        "{folds:?}"
    );
    assert!(
        folds.iter().any(|(span, kind)| *kind == FoldKind::Comment
            && line(span.0) == 3
            && line(span.1) == 4),
        "{folds:?}"
    );
    assert!(
        folds.iter().any(|(span, kind)| *kind == FoldKind::Region
            && line(span.0) == 15
            && line(span.1) == 19),
        "{folds:?}"
    );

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
        (
            "examples/blink.ebe",
            "fn main() {\n    // region: open\n    let w = open();\n    // endregion\n}\n",
        ),
    ]);
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    let hover = engine.hover(&main, at(SNIPPET, "open())", 0, 1)).unwrap().contents;
    assert!(hover.contains("```ebe\nlet w = open();\n```"), "{hover}");
    assert!(!hover.contains("file="), "{hover}");
}

#[test]
fn a_sum_over_references_has_the_value_type_in_the_editor() {
    let text = "struct Label;\n\nfn main() {\n    let mut v: Vec<i32> = (1..4).collect();\n    let total = v.iter().sum();\n    let changed = v.iter_mut().product();\n    println(\"{} {}\", total.pow(2), changed);\n}\n";
    let ws = common::Workspace::single(text);
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    let types: Vec<String> = engine
        .inlay_hints(&main, (0, text.len() as u32))
        .into_iter()
        .filter(|h| h.kind == ebe_ide::InlayKind::Type)
        .map(|h| h.label)
        .collect();
    assert_eq!(types, [": i32", ": i32"]);
    let hover = engine.hover(&main, at(text, "total.pow", 0, 1)).unwrap().contents;
    assert!(hover.contains("total: i32"), "{hover}");
    let typing = text.replace("println(\"{} {}\", total.pow(2), changed);", "v.iter().sum().");
    engine.set_overlay(&main, typing.clone());
    let members = labels(&engine, &ws, &typing, at(&typing, "v.iter().sum().\n", 0, 15));
    assert!(members.iter().any(|l| l == "wrapping_add"), "{members:?}");
}

const CONSTANTS: &str = r#"trait Shape {
    const SIDES: i32;
    const NAME: str = "shape";

    fn sides(&self) -> i32 { Self::SIDES }
}

struct Square {}
impl Shape for Square {
    const SIDES: i32 = 4;
}

struct Tri {}
impl Shape for Tri {
    const SIDES: i32 = 3;
    const NAME: str = "triangle";
}

fn generic<T: Shape>() -> i32 { T::SIDES }

fn main() {
    println("{} {} {}", Square::SIDES, generic::<Tri>(), Square::NAME);
}
"#;

#[test]
fn trait_constants() {
    let ws = Workspace::single(CONSTANTS);
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");

    let hover = |offset| engine.hover(&main, offset).map(|h| h.contents).unwrap_or_default();
    assert!(hover(at(CONSTANTS, "Square::SIDES", 0, 8)).contains("const SIDES: i32 = 4"));
    let declared = hover(at(CONSTANTS, "T::SIDES", 0, 3));
    assert!(declared.contains("const SIDES: i32") && !declared.contains('='), "{declared}");
    assert!(hover(at(CONSTANTS, "Square::NAME", 0, 8)).contains("const NAME: str = \"shape\""));

    // to the impl that gives the value, or to the trait where no type is known or none does
    let goto =
        |offset| lines(&ws, CONSTANTS, engine.definition(&main, offset).into_iter().collect());
    assert_eq!(goto(at(CONSTANTS, "Square::SIDES", 0, 8)), ["src/main.ebe:10"]);
    assert_eq!(goto(at(CONSTANTS, "T::SIDES", 0, 3)), ["src/main.ebe:2"]);
    assert_eq!(goto(at(CONSTANTS, "Square::NAME", 0, 8)), ["src/main.ebe:3"]);
    let found = engine.implementations(&main, at(CONSTANTS, "const SIDES", 0, 6));
    assert_eq!(lines(&ws, CONSTANTS, found), ["src/main.ebe:10", "src/main.ebe:15"]);
    let found = engine.references(&main, at(CONSTANTS, "const SIDES", 0, 6), true);
    assert_eq!(
        lines(&ws, CONSTANTS, found),
        [
            "src/main.ebe:10",
            "src/main.ebe:15",
            "src/main.ebe:19",
            "src/main.ebe:2",
            "src/main.ebe:22",
            "src/main.ebe:5"
        ]
    );

    // after `::`, and the members an impl does not give yet
    let typing = CONSTANTS.replace("{ T::SIDES }", "{ T:: }");
    assert_eq!(
        labels(&engine, &ws, &typing, at(&typing, "{ T:: }", 0, 5)),
        ["NAME", "SIDES", "sides"]
    );
    let typing = CONSTANTS.replace("Square::SIDES, ", "Square::, ");
    assert_eq!(labels(&engine, &ws, &typing, at(&typing, "Square::,", 0, 8)), ["NAME", "SIDES"]);
    let typing = CONSTANTS.replace("    const SIDES: i32 = 4;\n", "    const \n");
    assert_eq!(
        labels(&engine, &ws, &typing, at(&typing, "    const \n", 0, 10)),
        ["NAME", "SIDES"]
    );
    engine.set_overlay(&main, CONSTANTS.to_string());

    // a rename from a use changes the trait, the impls and every use
    rename(&ws, &engine, at(CONSTANTS, "Square::SIDES", 0, 8), "EDGES").unwrap();
    let text = std::fs::read_to_string(&main).unwrap();
    assert_eq!(text.matches("EDGES").count(), 6, "{text}");
    assert!(!text.contains("SIDES"), "{text}");
}
