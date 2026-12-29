//! Checks that features described in docs/language/ behave as documented: what the compiler
//! rejects, how a program ends and what it reads from standard input. What runs as documented
//! is tested in `tests/lang/src/documented`.

mod common;

use common::{Workspace, errors, run};

#[test]
fn documented_basics() {
    // a failed assertion stops the program where it is, without running destructors
    let out = run(r#"
struct Counter { hits: u32 }

impl Drop for Counter {
    fn drop(&mut self) { eprintln("counter dropped after {} hits", self.hits); }
}

fn main() {
    let mut counter = Counter { hits: 0 };
    counter.hits += 2;
    assert(counter.hits == 2, "expected two hits, found {}", counter.hits);
    assert(counter.hits == 3, "expected three hits, found {}", counter.hits);
}
"#);
    assert_eq!(out.stdout, "");
    assert_eq!(out.stderr, "panic at src/main.ebe:12: expected three hits, found 2\n");
    assert_ne!(out.code, 0);
}

#[test]
fn documented_restrictions() {
    let out = errors(
        r#"
struct Pair { first: Vec<i32>, second: Vec<i32> }

fn sum<T>(a: T, b: T) -> T { a + b }

fn first(p: Pair) -> Vec<i32> { p.first }

fn main() {
    let v = [1, 2, 3];
    let r = &v;
    r[0] = 5;
    let p: *i32 = null();
    p.read();
    println("{} {}", 1);
}
"#,
    );
    assert!(
        out.contains(
            ":4: Error: `T` is not known to implement `Add<T>`; add the bound `T: Add<T>`"
        ),
        "{out}"
    );
    assert!(
        out.contains(":6: Error: cannot move a field of type `Vec<i32>` out of its parent"),
        "{out}"
    );
    assert!(out.contains(":11: Error: cannot assign to data behind a `&` reference"), "{out}");
    assert!(
        out.contains(
            ":13: Error: reading through a raw pointer is only allowed inside an `unchecked` block"
        ),
        "{out}"
    );
    assert!(
        out.contains(
            ":14: Error: format string has 2 placeholder(s) but 1 argument(s) were supplied"
        ),
        "{out}"
    );
}

/// Each import on a cycle is one error that shows the whole cycle; what is reached through
/// the import that closes it reports nothing more.
#[test]
fn import_cycles_are_rejected() {
    let ws = Workspace::new(&[
        ("src/main.ebe", "use a;\nfn main() { a::f(); }\n"),
        ("src/a/a.ebe", "use b;\npub fn f() { b::g(); }\npub struct S { pub n: i32 }\n"),
        ("src/b/b.ebe", "use a;\npub fn g() { a::f(); }\npub fn h() -> a::S { a::S { n: 1 } }\n"),
    ]);
    let result = ws.engine().build();
    assert!(result.output.is_none());
    let text = common::render(&ws.root, &result);
    assert_eq!(
        text,
        "src/a/a.ebe:1: Error: import cycle: `a` → `b` → `a`; packages cannot import each other, \
         so move what they share into a package of its own\n\
         src/b/b.ebe:1: Error: import cycle: `b` → `a` → `b`; packages cannot import each other, \
         so move what they share into a package of its own\n"
    );
}

/// A cycle of three packages, which the main program does not import, is reported at its
/// three imports, and the rest of the project builds as it would.
#[test]
fn a_longer_import_cycle_away_from_main() {
    let ws = Workspace::new(&[
        ("src/main.ebe", "use ok;\nfn main() { ok::f(); }\n"),
        ("src/ok/ok.ebe", "pub fn f() {}\n"),
        ("src/x/x.ebe", "use y;\npub fn f() -> i32 { y::f() }\n"),
        ("src/y/y.ebe", "use z;\npub fn f() -> i32 { z::f() }\n"),
        ("src/z/z.ebe", "use x;\npub fn f() -> i32 { x::f() + 1 }\n"),
    ]);
    let result = ws.engine().build();
    let text = common::render(&ws.root, &result);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{text}");
    assert!(
        lines[0].starts_with("src/x/x.ebe:1: Error: import cycle: `x` → `y` → `z` → `x`"),
        "{text}"
    );
    assert!(
        lines[1].starts_with("src/y/y.ebe:1: Error: import cycle: `y` → `z` → `x` → `y`"),
        "{text}"
    );
    assert!(
        lines[2].starts_with("src/z/z.ebe:1: Error: import cycle: `z` → `x` → `y` → `z`"),
        "{text}"
    );
}

/// A cycle that only a test file's import makes is that file's error alone, and does not
/// stop the program from building.
#[test]
fn an_import_cycle_made_by_a_test() {
    let ws = Workspace::new(&[
        ("src/main.ebe", "use high;\nfn main() { println(\"{}\", high::twice(2)); }\n"),
        ("src/low/low.ebe", "pub fn one() -> i32 { 1 }\n"),
        (
            "src/low/low_test.ebe",
            "use high;\n#[test]\nfn t() { assert_eq(high::twice(one()), 2); }\n",
        ),
        ("src/high/high.ebe", "use low;\npub fn twice(n: i32) -> i32 { n * 2 * low::one() }\n"),
    ]);
    let engine = ws.engine();
    let tests = engine.build_tests(ebe_engine::BuildOptions::default());
    let text = common::render(&ws.root, &tests);
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(
        text.starts_with(
            "src/low/low_test.ebe:1: Error: import cycle: `low` → `high` → `low`; a test of `low`"
        ),
        "{text}"
    );
    let program = engine.build();
    assert!(program.output.is_some(), "{}", common::render(&ws.root, &program));
}

#[test]
fn documented_reflection() {
    // a `#[reflect]` type holds described types only; an attribute needs a `#[reflect]` type
    let out = errors(
        r#"
struct Plain { n: i32 }

#[reflect]
struct Holder { plain: Plain }

struct Tagged { #[range(min = 0)] n: i32 }

fn main() {
    println("{}", type_info::<Plain>().name);
}
"#,
    );
    assert!(out.contains("`plain` holds a `Plain`, which is not marked `#[reflect]`"), "{out}");
    assert!(out.contains("src/main.ebe:7: Error: `#[range]` has no effect here"), "{out}");
    assert!(out.contains("src/main.ebe:10: Error: cannot describe the type `Plain`"), "{out}");
}

#[test]
fn documented_traits() {
    let out = errors(
        r#"
trait Shape { fn area(&self) -> f64; }
impl<T> Shape for Vec<T> { fn area(&self) -> f64 { 0.0 } }
impl Shape for Vec<i32> { fn area(&self) -> f64 { 1.0 } }
fn main() {}
"#,
    );
    assert!(
        out.contains(":4: Error: conflicting implementations of `Shape` for `Vec<i32>`"),
        "{out}"
    );
}

#[test]
fn documented_bounds_bodies_and_supertraits() {
    let out = errors(
        r#"
trait Shape { fn area(&self) -> f64; }
fn total<T: Shape>(items: &Vec<T>) -> f64 { 0.0 }
fn sum<T>(a: &T, b: &T) -> f64 { a.area() + b.area() }
fn main() {
    let numbers: Vec<i32> = Vec::new();
    total(&numbers);
}
"#,
    );
    assert!(
        out.contains(":4: Error: no method `area` found for type `T`; add the bound `T: Shape`"),
        "{out}"
    );
    assert!(
        out.contains(":7: Error: `i32` does not implement `Shape`, which `total` asks of `T`"),
        "{out}"
    );
}

#[test]
fn documented_send_and_sync() {
    let diags = errors(
        r#"
struct Handle { raw: *u8 }
struct Window { title: String, handle: Handle }
struct Counter { hits: i32 }
impl !Sync for Counter {}
fn hand_over<T: Send>(_value: T) {}
fn main() {
    hand_over(Window { title: String::new(), handle: Handle { raw: null() } });
    let counter = Counter { hits: 0 };
    hand_over(&counter);
    let mut n = 0;
    hand_over(&mut n);
    hand_over(|| 1);
}
"#,
    );
    assert!(diags.contains(
        "`Window` is not `Send`, which `hand_over` asks of `T`: its field `handle.raw` holds a `*u8`, \
         which is not `Send`: a raw pointer says nothing of who owns what it points at"
    ), "{diags}");
    assert!(diags.contains("`&Counter` is not `Send`"), "{diags}");
    assert!(diags.contains("`&mut i32` is not `Send`"), "{diags}");
    assert!(diags.contains("`|| -> i32` is not `Send`"), "{diags}");
}

#[test]
fn documented_deref() {
    let diags = errors(
        r#"
struct Point { x: i32 }
fn peek(b: &Box<Point>) { b.x = 1; }
fn main() {
    let b = Box::new(Point { x: 1 });
    b.x = 5;
    peek(&b);
}
"#,
    );
    assert!(
        diags.contains(
            "src/main.ebe:3: Error: cannot assign to data behind a `&` reference; use `&mut`"
        ),
        "{diags}"
    );
    assert!(
        diags.contains("src/main.ebe:6: Error: cannot assign to `b`: it is not declared `mut`"),
        "{diags}"
    );
}

#[test]
fn documented_send_closures() {
    let diags = errors(
        r#"
struct Window { handle: *u8 }
fn run_elsewhere(_job: send || -> i32) {}
fn each(_f: sync |i32| -> i32) {}
fn main() {
    let window = Window { handle: null() };
    run_elsewhere(|| { let _w = &window; 1 });
    let mut count = 0;
    each(|x| { count += x; count });
}
"#,
    );
    assert!(diags.contains(
        "`Window` is not `Send`, which a `send` closure asks of `window`, a variable it captures: its \
         field `handle` holds a `*u8`, which is not `Send`"
    ), "{diags}");
    assert!(diags.contains("cannot assign to `count` in a `sync` closure"), "{diags}");
}

#[test]
fn documented_statics() {
    let diags = errors(
        r#"
use core::Cell;
static LIMIT: i32 = 1;
static COUNT: Cell<i32> = Cell::new(0);
fn main() {
    LIMIT = 2;
}
"#,
    );
    assert!(
        diags.contains("cannot assign to `LIMIT`: a static is shared by everything that uses it"),
        "{diags}"
    );
    assert!(diags.contains("`Cell<i32>` is not `Sync`, which a static has to be"), "{diags}");
}

#[test]
fn documented_reading_and_writing() {
    let out = common::run_with(
        r#"
use core::fs;
use core::io;
use core::io::{BufRead, ErrorKind, Read};
use core::fs::File;

fn read_notes(mut file: File) -> Result<(), io::Error> {
    println("{}", file.read_to_string()?);
    Ok(())
}

fn notes() -> Result<(), io::Error> {
    match File::open("notes.txt") {
        Ok(file) => read_notes(file)?,
        Err(e) => {
            if e.kind != ErrorKind::NotFound {
                return Err(e);
            }
            println("no notes yet");
        }
    }
    Ok(())
}

fn main() -> Result<(), io::Error> {
    notes()?;
    fs::write_str("notes.txt", "a note")?;
    notes()?;
    println("{}", File::open("missing.txt").err().unwrap());

    fs::remove_file("notes.txt")?;

    let mut input = io::stdin();
    while let Some(line) = input.read_line()? {
        println("{}", line);
    }
    Ok(())
}
"#,
        &[],
        "first\r\n\nlast",
    );
    assert_eq!(out.stdout, "no notes yet\na note\nmissing.txt: not found\nfirst\n\nlast\n");
}

/// The `ebe` blocks of a Markdown file that are whole programs: those with a `fn main`.
fn programs_in(markdown: &str) -> Vec<(usize, String)> {
    let mut programs = Vec::new();
    let mut block: Option<(usize, String)> = None;
    for (index, line) in markdown.lines().enumerate() {
        match &mut block {
            None if line.trim_end() == "```ebe" => block = Some((index + 1, String::new())),
            None => {}
            Some(_) if line.trim_end() == "```" => {
                let (at, text) = block.take().unwrap();
                if text.contains("fn main(") {
                    programs.push((at, text));
                }
            }
            Some((_, text)) => {
                text.push_str(line);
                text.push('\n');
            }
        }
    }
    programs
}

/// The programs a visitor copies first build as they are printed: the one in `README.md`
/// and those of the error-handling page. They are built, not run: they write files.
#[test]
fn the_programs_printed_in_the_readme_build() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (file, at_least) in [("README.md", 1), ("docs/language/errors.md", 1)] {
        let markdown = std::fs::read_to_string(root.join(file)).unwrap();
        let programs = programs_in(&markdown);
        assert!(programs.len() >= at_least, "{file}: found {} programs", programs.len());
        for (line, program) in programs {
            let ws = Workspace::single(&program);
            let result = ws.engine().build();
            assert!(
                result.output.is_some(),
                "{file}:{line}:\n{}",
                common::render(&ws.root, &result)
            );
        }
    }
}

/// The tree with parent links in the chapter on ownership runs, prints what the chapter
/// shows and leaks nothing.
#[test]
fn documented_parent_links() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/language/ownership.md");
    // a checkout on Windows may have CRLF line endings
    let markdown = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let (_, section) = markdown.split_once("## Parent links: `Weak`").expect("the section");
    let (_, program) = programs_in(section).swap_remove(0);
    // `run_with` fails a program that leaks
    let out = common::run_with(&program, &[], "");
    assert_eq!(out.stdout, "notes is in home\nnotes is in nothing\n", "{}", out.stderr);
    assert!(section.contains(&format!("```text\n{}```", out.stdout)));
}
