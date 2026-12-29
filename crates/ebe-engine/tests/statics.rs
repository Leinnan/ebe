//! `static` items: values that live as long as the program, and `#[thread_local]` ones. What
//! the compiler rejects; how statics behave when a program runs is tested in
//! `tests/lang/src/statics`.

mod common;

use common::{Workspace, errors, render};

fn has(diags: &str, needle: &str) {
    assert!(diags.contains(needle), "missing `{needle}` in:\n{diags}");
}

#[test]
fn a_private_static_is_not_seen_by_other_packages() {
    let ws = Workspace::new(&[
        ("src/main.ebe", "use counters;\n\nfn main() { println(\"{}\", counters::HIDDEN); }\n"),
        ("src/counters/counters.ebe", "static HIDDEN: i32 = 1;\n"),
    ]);
    let result = ws.engine().build();
    assert!(result.output.is_none());
    has(&render(&ws.root, &result), "`HIDDEN` is private");
}

#[test]
fn a_static_is_not_changed_directly() {
    let diags = errors(
        r#"
use core::Cell;
use core::sync::Mutex;

struct Window { handle: *u8 }

static LIMIT: i32 = 10;
static NAMES: Vec<String> = Vec::new();
static COUNT: Cell<i32> = Cell::new(0);
static WINDOW: Window = Window { handle: null() };
static WRONG: i32 = "text";
static OK: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn main() {
    LIMIT = 11;
    LIMIT += 1;
    NAMES.push(String::from("a"));
    let r = &mut LIMIT;
    OK.lock().push(String::from("fine"));
    let list = &NAMES;
    println("{} {}", list.len(), LIMIT);
}
"#,
    );
    has(
        &diags,
        "src/main.ebe:9: Error: `Cell<i32>` is not `Sync`, which a static has to be: every thread can \
         use `COUNT` at once. Mark it `#[thread_local]` to give every thread a value of its own: it is \
         declared `!Sync`",
    );
    has(&diags, "src/main.ebe:10: Error: `Window` is not `Sync`, which a static has to be");
    has(&diags, "src/main.ebe:11: Error: mismatched types: expected `i32`, found `str`");
    has(
        &diags,
        "src/main.ebe:15: Error: cannot assign to `LIMIT`: a static is shared by everything that uses it \
         and is not changed directly; give it a type that changes through `&`, such as an `Atomic` or a \
         `Mutex`",
    );
    has(&diags, "src/main.ebe:16: Error: cannot assign to `LIMIT`: a static is shared");
    has(&diags, "src/main.ebe:17: Error: cannot borrow as mutable `NAMES`: a static is shared");
    has(&diags, "src/main.ebe:18: Error: cannot borrow as mutable `LIMIT`: a static is shared");
    assert_eq!(diags.matches("Error:").count(), 7, "{diags}");

    // a value is not taken out of a static either
    let diags = errors(
        r#"
static NAMES: Vec<String> = Vec::new();
fn main() {
    let taken = NAMES;
    println("{}", taken.len());
}
"#,
    );
    has(&diags, "src/main.ebe:4: Error: cannot move");
}

#[test]
fn how_a_static_is_written() {
    let diags = errors(
        r#"
static NO_VALUE: i32;
static NO_TYPE = 1;
#[thread_local]
fn not_a_static() {}
#[copy]
static COPIED: i32 = 1;
static TWICE: i32 = 1;
static TWICE: i32 = 2;
const LENGTH: usize = 4;
static SIZED: [u8; LENGTH] = [0; LENGTH];
fn main() {
    let static = 1;
}
"#,
    );
    has(
        &diags,
        "src/main.ebe:2: Error: a static says what it starts as: `static NO_VALUE: Type = value;`",
    );
    has(&diags, "src/main.ebe:3: Error:");
    has(&diags, "src/main.ebe:4: Error: `#[thread_local]` is only allowed on statics");
    has(&diags, "src/main.ebe:6: Error: `#[copy]` is only allowed on structs and enums");
    has(&diags, "src/main.ebe:9: Error: `TWICE` is defined more than once in this package");
    has(&diags, "src/main.ebe:13: Error:");
}
