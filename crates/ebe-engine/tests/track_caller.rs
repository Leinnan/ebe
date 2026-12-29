//! `#[track_caller]`: panics report where a function was called from.

mod common;

use common::{errors, run_with};

const PROGRAM: &str = r#"
#[track_caller]
fn check_positive(n: i32) {
    assert(n > 0, "{} is not positive", n);
}

#[track_caller]
fn checked_twice(n: i32) {
    check_positive(n);
}

struct Stack { items: Vec<i32> }

impl Stack {
    #[track_caller]
    fn top(&self) -> i32 {
        *self.items.last().expect("the stack is empty")
    }
}

fn main(args: Vec<String>) {
    let which = args[1].as_str();
    let none: Option<i32> = None;
    let failed: Result<i32, str> = Err("no luck");
    let mut empty: Vec<i32> = Vec::new();
    if which == "unwrap" { none.unwrap(); }
    if which == "expect" { failed.expect("needed a number"); }
    if which == "remove" { empty.remove(0); }
    if which == "helper" { check_positive(-1); }
    if which == "twice" { checked_twice(-2); }
    if which == "method" { Stack { items: Vec::new() }.top(); }
    if which == "eq" { assert_eq(Some(1), none); }
}
"#;

#[test]
fn panics_report_the_line_of_the_call() {
    let at = |which: &str| {
        let out = run_with(PROGRAM, &[which], "");
        out.stderr.lines().next().unwrap_or_default().to_string()
    };
    assert_eq!(
        at("unwrap"),
        "panic at src/main.ebe:26: called `Option::unwrap()` on a `None` value"
    );
    assert_eq!(at("expect"), "panic at src/main.ebe:27: needed a number: no luck");
    assert_eq!(at("remove"), "panic at src/main.ebe:28: removal index 0 out of bounds (length 0)");
    assert_eq!(at("helper"), "panic at src/main.ebe:29: -1 is not positive");
    assert_eq!(at("twice"), "panic at src/main.ebe:30: -2 is not positive");
    assert_eq!(at("method"), "panic at src/main.ebe:31: the stack is empty");
    assert_eq!(at("eq"), "panic at src/main.ebe:32: assertion `left == right` failed");
}

#[test]
fn track_caller_has_its_places() {
    let out = errors(
        r#"
trait Shape {
    #[track_caller]
    fn area(&self) -> f64;
}

#[track_caller]
fn twice(x: i32) -> i32 { x * 2 }

#[test]
#[track_caller]
fn a_test() {}

extern "C" {
    #[track_caller]
    fn abs(x: i32) -> i32;
}

fn main() {
    let f: fn(i32) -> i32 = twice;
    println("{}", f(2));
}
"#,
    );
    assert!(
        out.contains(":3: Error: `#[track_caller]` is only allowed on functions outside traits"),
        "{out}"
    );
    assert!(
        out.contains(
            ":12: Error: a test is not called from code, so it cannot be `#[track_caller]`"
        ),
        "{out}"
    );
    assert!(out.contains(":15: Error: `#[track_caller]` is only allowed on"), "{out}");
    assert!(
        out.contains(
            ":20: Error: a `#[track_caller]` function cannot be used as a function pointer"
        ),
        "{out}"
    );

    let out = errors("#[track_caller]\nfn main() {}\n");
    assert!(
        out.contains(
            ":2: Error: `main` is not called from code, so it cannot be `#[track_caller]`"
        ),
        "{out}"
    );
}
