//! Code that does nothing is reported, and nothing else is.
//!
//! Each program is a `src/main.ebe` on its own unless it says otherwise. A line that ends in
//! `//~ code` gets a warning with that code; no other line gets any of these warnings.

mod common;

use common::Workspace;
use ebe_engine::{Code, Engine, Severity, View};

const CODES: [Code; 5] = [
    Code::DeadCode,
    Code::UnusedField,
    Code::UnusedVariant,
    Code::UnusedAssignment,
    Code::Unreachable,
];

fn expected(files: &[(&str, &str)]) -> Vec<(String, usize, String)> {
    let mut out = Vec::new();
    for (path, text) in files {
        for (i, line) in text.lines().enumerate() {
            if let Some((_, codes)) = line.split_once("//~ ") {
                out.extend(codes.split(", ").map(|c| (path.to_string(), i + 1, c.to_string())));
            }
        }
    }
    out.sort();
    out
}

/// The warnings of these kinds in the workspace; errors fail the test.
fn found(ws: &Workspace, engine: &Engine) -> Vec<(String, usize, String)> {
    let mut out = Vec::new();
    for (path, diags) in engine.diagnostics(View::Disk) {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let file =
            path.strip_prefix(&ws.root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        for d in diags {
            assert!(d.severity != Severity::Error, "{file}: {}", d.message);
            if let Some(code) = d.code.filter(|c| CODES.contains(c)) {
                let line = text[..(d.span.0 as usize).min(text.len())].matches('\n').count() + 1;
                out.push((file.clone(), line, code.as_str().to_string()));
            }
        }
    }
    out.sort();
    out
}

fn check(name: &str, files: &[(&str, &str)]) {
    let ws = Workspace::new(files);
    assert_eq!(found(&ws, &ws.engine()), expected(files), "{name}");
}

fn programs(table: &[(&str, &str)]) {
    for (name, program) in table {
        check(name, &[("src/main.ebe", program)]);
    }
}

const ITEMS: &[(&str, &str)] = &[
    (
        "each_kind",
        r#"
fn a() { b(); } //~ dead-code
fn b() { a(); } //~ dead-code
fn alone() -> i32 { 1 } //~ dead-code
struct Unused { a: i32 } //~ dead-code
enum Never { A, B } //~ dead-code
const X: i32 = 4; //~ dead-code
static Y: i32 = 4; //~ dead-code
type Z = i32; //~ dead-code
trait Quiet { fn hum(&self); } //~ dead-code
struct Used;
impl Used {
    fn called(&self) {}
    fn not_called(&self) {} //~ dead-code
}
fn main() { let u = Used; u.called(); }
"#,
    ),
    (
        "members_of_a_dead_type_are_not_reported_again",
        r#"
fn only_for_it() {} //~ dead-code
struct Gone { field: i32 } //~ dead-code
impl Gone {
    fn method(&self) { only_for_it(); }
}
impl Drop for Gone { fn drop(&mut self) {} }
fn main() {}
"#,
    ),
    (
        "silent_names_and_attributes",
        r#"
fn _kept() { helper(); }
fn helper() {}
#[export]
fn for_c() { exported_helper(); }
fn exported_helper() {}
#[allow(dead-code, reason = "for later")]
fn later() { later_helper(); }
fn later_helper() {}
#[reflect]
struct Described { field: i32 }
fn main() {}
"#,
    ),
    (
        "used_by_syntax",
        r#"
use core::hot;
struct Meters { m: i32 }
struct Count { n: i32 }
impl Count { const LIMIT: i32 = 3; }
impl Drop for Count { fn drop(&mut self) { report(self.n); } }
fn report(_n: i32) {}
struct Up { n: i32 }
impl Iterator for Up {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.n >= Count::LIMIT { return None; }
        self.n += 1;
        Some(self.n)
    }
}
impl Fmt for Meters { fn fmt(&self, out: &mut String) { suffix(out, self.m); } }
fn suffix(_out: &mut String, _m: i32) {}
fn main() {
    let _c = Count { n: 1 };
    for x in (Up { n: 0 }) { println("{}", x); }
    println("{}", Meters { m: 1 });
}
"#,
    ),
    (
        "traits_dyn_and_generics",
        r#"
trait Shape {
    fn area(&self) -> i32;
    fn double(&self) -> i32 { self.area() * 2 }
}
struct Square { side: i32 }
impl Shape for Square { fn area(&self) -> i32 { self.side * self.side } }
struct Round { r: i32 }
impl Shape for Round { fn area(&self) -> i32 { 3 * self.r * self.r } }
trait Name { fn name() -> str; }
struct Tag;
impl Name for Tag { fn name() -> str { "tag" } }
fn show<T: Name>() { println("{}", T::name()); }
trait Twice { fn twice(&self) -> i32; }
impl Twice for i32 { fn twice(&self) -> i32 { *self * 2 } }
fn main() {
    let s: Box<dyn Shape> = Box::new(Square { side: 2 });
    println("{}", s.double());
    println("{}", Round { r: 1 }.area());
    show::<Tag>();
    println("{}", 4.twice());
}
"#,
    ),
    (
        "aliases_and_consteval",
        r#"
const SIZE: usize = 2 * HALF;
const HALF: usize = 2;
const fn four() -> usize { 4 }
const FOUR: usize = four();
struct Buffer { bytes: [u8; SIZE] }
type Small = Buffer;
static FIRST: usize = FOUR;
#[thread_local]
static LOCAL: i32 = 0;
fn main() {
    let b = Small { bytes: [0; SIZE] };
    println("{} {}", b.bytes.len(), FIRST);
}
"#,
    ),
    (
        "code_this_target_leaves_out",
        r#"
fn shared() {}
struct Elsewhere { only_there: i32 }
#[cfg(os = "android")]
fn never_built(e: &Elsewhere) { shared(); println("{}", e.only_there); }
fn main() { let _e = Elsewhere { only_there: 1 }; }
"#,
    ),
    (
        "a_value_in_text",
        r#"
/// Halves.
///
/// ```
/// shown_in_an_example();
/// ```
pub fn halve(x: i32) -> i32 { x / 2 }
fn shown_in_an_example() {}
fn main() { println("{}", halve(2)); }
"#,
    ),
    (
        "public_is_no_use_in_a_program",
        r#"
pub fn unused() {} //~ dead-code
fn main() {}
"#,
    ),
];

const FIELDS: &[(&str, &str)] = &[
    (
        "written_only",
        r#"
struct S { kept: i32, never_read: i32 } //~ unused-field
struct T {
    set: i32, //~ unused-field
}
fn main() {
    let s = S { kept: 1, never_read: 1 };
    println("{}", s.kept);
    let mut t = T { set: 0 };
    t.set = 2;
    let _ = t;
}
"#,
    ),
    (
        "read_as_a_whole",
        r#"
struct Shown { a: i32 }
struct Compared { b: i32 }
struct Cloned { c: i32 }
struct Inside { d: i32 }
struct Outer { inner: Inside }
struct Listed { e: i32 }
struct Keyed { f: i32 }
struct Generic { g: i32 }
struct Asserted { h: i32 }
struct Boxed { i: i32 }
trait Any { fn any(&self) {} }
impl Any for Boxed {}
fn show<T>(value: &T) { println("{}", value); }
fn main() {
    println("{}", Shown { a: 1 });
    assert(Compared { b: 1 } == Compared { b: 2 } || true);
    let _c = Cloned { c: 1 }.clone();
    println("{:?}", Outer { inner: Inside { d: 1 } });
    let mut list = Vec::new();
    list.push(Listed { e: 1 });
    println("{}", list);
    let mut map = Map::new();
    map.insert(Keyed { f: 1 }, 1);
    show(&Generic { g: 1 });
    assert_eq(Asserted { h: 1 }, Asserted { h: 1 });
    let b: Box<dyn Any> = Box::new(Boxed { i: 1 });
    b.any();
}
"#,
    ),
    (
        "patterns_bases_and_c",
        r#"
struct Bound { a: i32 }
struct Based { b: i32, c: i32 }
struct Passed { d: i32 }
struct Raw { e: i32 }
extern "C" { fn take(p: *Passed); }
fn main() {
    let Bound { a } = Bound { a: 1 };
    let base = Based { b: 1, c: 2 };
    let next = Based { b: a, ..base };
    println("{}", next.b);
    let r = Raw { e: 1 };
    let _p = &r as *Raw;
    unchecked { take(null::<Passed>()) };
}
"#,
    ),
    (
        "kept_for_what_dropping_it_does",
        r#"
struct Guard;
impl Drop for Guard { fn drop(&mut self) { println("released"); } }
struct Holder { guard: Guard, shared: Option<Guard>, run: || }
fn main() {
    let _h = Holder { guard: Guard, shared: None, run: || {} };
}
"#,
    ),
];

const VARIANTS: &[(&str, &str)] = &[
    (
        "never_built",
        r#"
enum Mode { Used, Never } //~ unused-variant
fn main() {
    let m = Mode::Used;
    match m { Mode::Used => {} Mode::Never => {} }
}
"#,
    ),
    (
        "built_without_naming_it",
        r#"
use core::fs;
use core::io;
enum Error { Io(io::Error), Parse(i32) }
fn load() -> Result<(), Error> {
    fs::read_to_string("none")?;
    Err(Error::Parse(1))
}
#[copy]
enum Color { Red, Green }
fn main() {
    match load() { Err(Error::Io(_)) => {} _ => {} }
    let c = Color::from_number(1);
    match c { Some(Color::Red) => {} _ => {} }
}
"#,
    ),
];

const ASSIGNMENTS: &[(&str, &str)] = &[
    (
        "overwritten",
        r#"
fn main() {
    let mut x = 1; //~ unused-assignment
    x = 2;
    println("{}", x);
    x = 3; //~ unused-assignment
}
"#,
    ),
    (
        "on_every_path",
        r#"
fn pick(c: bool) -> i32 {
    let mut n = 0; //~ unused-assignment
    if c { n = 1; } else { n = 2; }
    n
}
fn main() { println("{}", pick(true)); }
"#,
    ),
    (
        "read_somewhere",
        r#"
fn main() {
    let mut a = 0;
    if a == 0 { a = 1; }
    let mut total = 0;
    for i in 0..3 { total += i; }
    let mut last = None;
    let mut i = 0;
    while i < 3 { last = Some(i); i += 1; }
    let mut deferred = 0; //~ unused-assignment
    {
        defer println("{}", deferred);
        deferred = 1;
    }
    let mut pointed = 1;
    let p = &pointed;
    println("{}", *p);
    pointed = 2;
    let mut lent = 1;
    let r = &mut lent;
    *r += 1;
    let mut owned = String::from("a");
    owned = String::from("b");
    let mut _ignored = 1;
    _ignored = 2;
    let later: i32;
    later = 1;
    println("{} {} {:?} {} {}", a, total, last, pointed, later);
}
"#,
    ),
    (
        "under_a_cfg",
        r#"
fn main() {
    let mut x = 1;
    #[cfg(os = "windows")]
    println("{}", x);
    x = 2;
    println("{}", x);
}
"#,
    ),
    (
        "unreachable",
        r#"
fn a() -> i32 {
    return 1;
    println("never"); //~ unreachable
}
fn b() {
    loop {}
    println("never"); //~ unreachable
}
fn c() {
    loop { break; println("never"); } //~ unreachable
}
fn d() {
    panic("no");
    println("never"); //~ unreachable
}
fn main() { let _ = a(); b(); c(); d(); }
"#,
    ),
];

#[test]
fn items() {
    programs(ITEMS);
}

#[test]
fn fields() {
    programs(FIELDS);
}

#[test]
fn variants() {
    programs(VARIANTS);
}

#[test]
fn assignments() {
    programs(ASSIGNMENTS);
}

#[test]
fn the_packages_of_a_program_export_nothing() {
    check(
        "program",
        &[
            (
                "src/main.ebe",
                "use shapes::Square;\nfn main() { println(\"{}\", Square::new(2).side()); }\n",
            ),
            (
                "src/shapes/square.ebe",
                "pub struct Square { side: i32 }\n\
                 impl Square {\n\
                 \x20   pub fn new(side: i32) -> Square { Square { side } }\n\
                 \x20   pub fn side(&self) -> i32 { self.side }\n\
                 \x20   pub fn area(&self) -> i32 { self.side * self.side } //~ dead-code\n\
                 }\n\
                 pub struct Circle { pub r: i32 } //~ dead-code\n",
            ),
        ],
    );
}

#[test]
fn a_library_keeps_what_it_shows() {
    check(
        "library",
        &[(
            "src/lib.ebe",
            "pub struct Config { pub name: i32, hidden: i32 }\n\
             pub enum Kind { One, Two }\n\
             pub struct Handle { inner: Inner }\n\
             struct Inner { seen_when_a_user_prints_it: i32 }\n\
             impl Handle {\n\
             \x20   pub fn new() -> Handle { Handle { inner: Inner { seen_when_a_user_prints_it: 1 } } }\n\
             }\n\
             pub fn run() { let p = Private { unread: 1 }; let _ = p; }\n\
             struct Private { unread: i32 } //~ unused-field\n\
             fn helper() {} //~ dead-code\n",
        )],
    );
}

#[test]
fn what_tests_and_examples_use_is_used() {
    check(
        "tests",
        &[
            ("src/main.ebe", "fn for_tests() {}\nfn for_examples() {}\nfn main() {}\n"),
            (
                "src/main_test.ebe",
                "use core::testing::Test;\n\
                 fn helper() { for_tests(); }\n\
                 fn stale() {} //~ dead-code\n\
                 #[test]\n\
                 fn it_runs(_t: &mut Test) { helper(); }\n",
            ),
            ("examples/demo.ebe", "fn main() { for_examples(); }\nfn for_examples() {}\n"),
        ],
    );
}

#[test]
fn a_dependency_is_not_reported() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[dependencies]\nlib = { path = \"lib\" }\n",
        &[
            ("src/main.ebe", "use lib::f;\nfn main() { f(); }\n"),
            ("lib/ebe.toml", "[package]\nname = \"lib\"\n"),
            ("lib/src/lib.ebe", "pub fn f() {}\nfn unused() {}\npub fn unused_here() {}\n"),
        ],
    );
    assert_eq!(found(&ws, &ws.engine()), []);
}

#[test]
fn levels_and_edits() {
    let ws = Workspace::single("fn a() {}\nfn main() { a(); }\n");
    let engine = ws.engine();
    assert_eq!(found(&ws, &engine), []);
    // an edit of a body in one file changes what is said of the others
    ws.write("src/main.ebe", "fn a() {}\nfn main() {}\n");
    engine.sync_disk();
    assert_eq!(found(&ws, &engine).len(), 1);
    ws.write("ebe.toml", "[package]\nname = \"app\"\n\n[lints]\ndead-code = \"allow\"\n");
    engine.sync_disk();
    assert_eq!(found(&ws, &engine), []);
    ws.write("ebe.toml", "[package]\nname = \"app\"\n\n[lints]\ndead-code = \"deny\"\n");
    engine.sync_disk();
    assert!(engine.build().has_errors());
}

#[test]
fn an_edit_of_a_body_checks_one_file() {
    let ws = Workspace::new(&[
        ("src/main.ebe", "use other::f;\nfn main() { f(); }\n"),
        ("src/other/other.ebe", "pub fn f() {}\nfn g() {}\n"),
    ]);
    let engine = ws.engine();
    assert_eq!(found(&ws, &engine).len(), 1);
    ws.write("src/other/other.ebe", "pub fn f() { g(); }\nfn g() {}\n");
    engine.sync_disk();
    engine.reset_counters();
    assert_eq!(found(&ws, &engine), []);
    assert_eq!(engine.counters().checked, 1);
}

#[test]
fn nothing_is_said_while_a_file_does_not_parse() {
    let ws = Workspace::new(&[
        ("src/main.ebe", "fn main() {}\nfn unused() {}\n"),
        ("src/other/other.ebe", "fn broken( {\n"),
    ]);
    let engine = ws.engine();
    let diagnostics = engine.diagnostics(View::Disk);
    assert!(diagnostics.values().flatten().all(|d| d.code != Some(Code::DeadCode)));
}

/// What was noted of a file's code is let go when the file is checked again, and kept for
/// the others. None of these uses shows in the syntax of the name, so each is seen only in
/// the checked code.
#[test]
fn an_edit_of_another_file_brings_a_warning_and_takes_it_away() {
    const TYPES: &str = "pub struct S { pub hidden: i32 }\n\
                         pub enum E { Wrapped(Inner), Other }\n\
                         pub struct Inner { pub n: i32 }\n";
    const QUIET: &str = "use shapes::{E, Inner, S};\n\
                         pub fn look(s: &S, i: Inner) -> Result<(), E> {\n\
                         \x20   let _ = i;\n\
                         \x20   let _ = s;\n\
                         \x20   Err(E::Other)\n\
                         }\n";
    let main = "use shapes::{E, Inner, S};\n\
                use user::look;\n\
                fn main() {\n\
                \x20   let r = look(&S { hidden: 1 }, Inner { n: 2 });\n\
                \x20   match r { Err(E::Wrapped(i)) => println(\"{}\", i.n), _ => {} }\n\
                }\n";
    let ws = Workspace::new(&[
        ("src/main.ebe", main),
        ("src/shapes/shapes.ebe", TYPES),
        ("src/user/user.ebe", QUIET),
    ]);
    let engine = ws.engine();
    let both = vec![
        ("src/shapes/shapes.ebe".to_string(), 1, "unused-field".to_string()),
        ("src/shapes/shapes.ebe".to_string(), 2, "unused-variant".to_string()),
    ];
    assert_eq!(found(&ws, &engine), both);
    let edit = |text: &str| {
        ws.write("src/user/user.ebe", text);
        engine.sync_disk();
        engine.reset_counters();
        let found = found(&ws, &engine);
        // the other files are not checked again, and a text seen before is not either
        assert!(engine.counters().checked <= 1, "{:?}", engine.counters());
        found
    };
    // read by its name, which the syntax alone shows; then written in the same words elsewhere
    let named = QUIET.replace("let _ = s;", "let _n = s.hidden;");
    assert_eq!(edit(&named), [both[1].clone()]);
    assert_eq!(edit(&QUIET.replace("let _ = s;", "let _ =  s;")), both);
    // formatted, and converted by `?`
    let used = QUIET
        .replace(
            "let _ = s;",
            "println(\"{}\", s);\n    let got: Result<(), Inner> = Err(i);\n    got?;",
        )
        .replace("    let _ = i;\n", "");
    assert_eq!(edit(&used), []);
    assert_eq!(edit(QUIET), both);
    // formatted by a generic function, whose instance is noted apart
    let generic = QUIET.replace("let _ = s;", "show(s);")
        + "fn show<T>(value: &T) { println(\"{}\", value); }\n";
    assert_eq!(edit(&generic), [both[1].clone()]);
    let silent = generic.replace("println(\"{}\", value);", "let _ = value;");
    assert_eq!(edit(&silent), both);
}
