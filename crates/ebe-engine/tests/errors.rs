mod common;

use common::errors;

fn assert_contains(output: &str, needle: &str) {
    assert!(output.contains(needle), "expected `{needle}` in:\n{output}");
}

#[test]
fn use_after_move() {
    let out = errors(
        r#"
fn consume(v: Vec<i32>) {}

fn main() {
    let v: Vec<i32> = Vec::new();
    consume(v);
    println("{}", v.len());
}
"#,
    );
    assert_contains(&out, "src/main.ebe:7: Error: use of moved value `v`");
}

#[test]
fn move_in_loop_and_branch() {
    let out = errors(
        r#"
fn consume(v: Vec<i32>) {}

fn main() {
    let a: Vec<i32> = Vec::new();
    let b: Vec<i32> = Vec::new();
    let mut i = 0;
    while i < 2 { consume(a); i += 1; }
    if i == 2 { consume(b); }
    println("{}", b.len());
}
"#,
    );
    assert_contains(&out, "src/main.ebe:8: Error: use of possibly moved value `a`");
    assert_contains(&out, "src/main.ebe:10: Error: use of possibly moved value `b`");
}

#[test]
fn type_errors() {
    let out = errors(
        r#"
struct P { x: i32 }

fn f(a: i32) -> str { a }

fn main() {
    let p = P { x: 1 };
    let y: bool = p.x;
    p.x = 2;
    let z = p.nope;
    undefined(1);
    f(1, 2);
    let q = 1 + "a";
}
"#,
    );
    assert_contains(&out, ":4: Error: mismatched types: expected `str`, found `i32`");
    assert_contains(&out, ":8: Error: mismatched types: expected `bool`, found `i32`");
    assert_contains(&out, ":9: Error: cannot assign to `p`: it is not declared `mut`");
    assert_contains(&out, ":10: Error: no field `nope` on type `P`");
    assert_contains(&out, ":11: Error: cannot find `undefined` in this scope");
    assert_contains(&out, ":12: Error: `f` takes 1 argument but 2 were supplied");
    assert_contains(&out, ":13: Error: mismatched operand types");
}

#[test]
fn only_a_string_compares_with_a_str() {
    let out = errors(
        r#"
struct Name { text: String }
impl AsStr for Name {
    fn as_str(&self) -> str { self.text.as_str() }
}

fn main() {
    let name = Name { text: String::from("a") };
    let _a = name == "a";
    let owned = String::from("a");
    let _b = &owned == "a";
    let _c = owned == &"a";
    let _d = Some(String::from("a")) == Some("a");
    let _e = owned == 1;
    let _f = owned + "a";
}
"#,
    );
    assert_contains(&out, ":9: Error: mismatched operand types: `Name` and `str`");
    assert_contains(&out, ":11: Error: mismatched operand types: `&String` and `str`");
    assert_contains(&out, ":12: Error: mismatched operand types: `String` and `&str`");
    assert_contains(
        &out,
        ":13: Error: mismatched operand types: `Option<String>` and `Option<str>`",
    );
    assert_contains(&out, ":14: Error: mismatched operand types: `String` and `");
    assert_contains(&out, ":15: Error: ");
}

#[test]
fn match_exhaustiveness_and_question_mark() {
    let out = errors(
        r#"
enum Color { Red, Green, Blue }
enum E1 { A }
enum E2 { B }

fn name(c: Color) -> str {
    match c {
        Color::Red => "red",
        Color::Green => "green",
    }
}

fn inner() -> Result<i32, E1> { Ok(1) }

fn outer() -> Result<i32, E2> {
    let x = inner()?;
    Ok(x)
}

fn plain() -> i32 {
    inner()?
}

fn main() {
    inner();
}
"#,
    );
    assert_contains(&out, ":7: Error: non-exhaustive patterns: `Blue` is not covered");
    assert_contains(&out, ":16: Error: `?` cannot convert `E1` into `E2`");
    assert_contains(
        &out,
        ":21: Error: `?` on a `Result` can only be used in a function that returns `Result`",
    );
    assert_contains(&out, ":25: Warning: unused `Result`");
}

#[test]
fn must_use_and_inline() {
    let out = errors(
        r#"
#[must_use("it is the new length")]
fn grow(n: i32) -> i32 { n + 1 }

#[must_use]
struct Token { id: i32 }

fn token() -> Token { Token { id: 1 } }

#[must_use]
fn nothing() {}

#[inline]
fn small() -> i32 { 1 }

#[inline(never)]
fn cold() -> i32 { 2 }

#[inline(always)]
fn wrong() {}

#[must_use]
const LIMIT: i32 = 3;

fn main() {
    grow(1);
    token();
    nothing();
    let _ = grow(2);
    let _t = token();
    small();
    cold();
}
"#,
    );
    assert_contains(&out, ":26: Warning: unused result of `grow`: it is the new length");
    assert_contains(&out, ":27: Warning: unused `Token`");
    assert_contains(&out, ":19: Error: `#[inline]` takes nothing, or `never`");
    assert_contains(
        &out,
        ":22: Error: `#[must_use]` is only allowed on functions, structs and enums",
    );
    for line in [":28:", ":29:", ":30:", ":31:", ":32:"] {
        assert!(!out.contains(&format!("{line} Warning")), "{line} should not warn:\n{out}");
    }
}

#[test]
fn optimize_takes_a_level() {
    let out = errors(
        r#"
#[optimize(speed)]
fn hot() -> i32 { 1 }

#[optimize(fast)]
fn wrong() {}

#[inline]
#[optimize(none)]
fn both() {}

#[optimize(size)]
struct Thing { a: i32 }

fn main() {
    hot();
}
"#,
    );
    assert_contains(&out, ":5: Error: `#[optimize]` takes `speed`, `size` or `none`");
    assert_contains(
        &out,
        ":9: Error: a function with `#[optimize(none)]` is never inlined: leave out `#[inline]`",
    );
    assert_contains(
        &out,
        ":12: Error: `#[optimize]` is only allowed on functions outside `extern` blocks",
    );
    assert!(!out.contains(":2:"), "{out}");
}

#[test]
fn deprecated_items_warn_where_used() {
    let out = common::diagnostics(
        r#"
#[deprecated("use `area` instead")]
fn size(w: i32, h: i32) -> i32 { w * h }

fn area(w: i32, h: i32) -> i32 { w * h }

#[deprecated]
struct Old { v: i32 }

impl Old {
    #[allow(dead-code)] fn make() -> Old { Old { v: size(1, 1) } }
}

#[deprecated]
const LIMIT: i32 = 3;

#[deprecated("gone soon")]
fn older() -> i32 { size(2, 2) }

fn main() {
    let a = size(2, 3);
    let o = Old { v: a };
    let b = LIMIT + area(1, 2) + o.v + older();
    println("{}", b);
}
"#,
    );
    assert_contains(&out, ":21: Warning: `size` is deprecated: use `area` instead");
    assert_contains(&out, ":22: Warning: `Old` is deprecated");
    assert_contains(&out, ":23: Warning: `LIMIT` is deprecated");
    assert_contains(&out, ":23: Warning: `older` is deprecated: gone soon");
    // inside deprecated code, and in the methods of a deprecated type, nothing is said
    assert!(!out.contains(":11:") && !out.contains(":18:"), "{out}");
}

#[test]
fn unchecked_and_copy_rules() {
    let out = errors(
        r#"
#[copy]
struct Bad { v: Vec<i32> }

struct Wrapper { inner: Vec<i32> }

fn take(w: &Wrapper) -> Vec<i32> { w.inner }

fn main() {
    let p: *i32 = null();
    let x = *p;
    let s = "abc
}
"#,
    );
    assert_contains(&out, "Error: `#[copy]` type `Bad` has a field that is not copy: `v`");
    assert_contains(
        &out,
        ":11: Error: dereferencing a raw pointer is only allowed inside an `unchecked` block",
    );
    assert_contains(&out, "unterminated string literal");
}

#[test]
fn moving_out_of_a_reference() {
    let out = errors(
        r#"
struct Wrapper { inner: Vec<i32> }

fn take(w: &Wrapper) -> Vec<i32> { w.inner }

fn main() {}
"#,
    );
    assert_contains(
        &out,
        ":4: Error: cannot move a value of type `Vec<i32>` out of borrowed content",
    );
}

#[test]
fn extern_signatures_accept_only_c_compatible_types() {
    let out = errors(
        r#"
struct Plain { x: i32 }
#[copy]
struct Pair<T> { a: T, b: T }
#[copy]
struct Empty {}
#[copy]
struct Text { s: str }
#[copy]
struct Outer { inner: Text }
#[copy]
struct NoElements { items: [i32; 0] }
#[copy]
enum Kind { A, B }
#[copy]
struct Good { x: f32, tail: [u8; 3], next: *Good }

extern "C" {
    fn plain(p: Plain);
    fn generic(p: Pair<i32>);
    fn empty(p: Empty);
    fn text(p: Text);
    fn outer(p: Outer);
    fn no_elements(p: NoElements);
    fn kind(p: Kind);
    fn string(p: str);
    fn slice(p: [u8]);
    fn array(p: [f32; 4]);
    fn owned(p: String);
    fn ret_plain() -> Plain;
    fn ret_string() -> String;
    fn ret_array() -> [f32; 4];
    fn good(p: Good, q: &Good, n: i32) -> Good;
}

fn main() {}
"#,
    );
    let general = "must be a number, `bool`, pointer, reference or `#[copy]` struct of such types";
    for (line, name, reason) in [
        (19, "plain", ": struct `Plain` is not marked `#[copy]`"),
        (20, "generic", ": struct `Pair` is generic"),
        (21, "empty", ": struct `Empty` has no fields"),
        (22, "text", ": field `s` of struct `Text` cannot be passed to C by value"),
        (23, "outer", ": field `inner` of struct `Outer` cannot be passed to C by value"),
        (
            24,
            "no_elements",
            ": field `items` of struct `NoElements` cannot be passed to C by value",
        ),
        (25, "kind", ""),
        (26, "string", ""),
        (27, "slice", ""),
        (28, "array", ""),
        (29, "owned", ": struct `String` is not marked `#[copy]`"),
    ] {
        assert_contains(
            &out,
            &format!(
                "src/main.ebe:{line}: Error: parameter `p` of extern function `{name}` {general}{reason}\n"
            ),
        );
    }
    let general =
        "must return a number, `bool`, pointer, `#[copy]` struct of such types or nothing";
    for (line, name, reason) in [
        (30, "ret_plain", ": struct `Plain` is not marked `#[copy]`"),
        (31, "ret_string", ": struct `String` is not marked `#[copy]`"),
        (32, "ret_array", ""),
    ] {
        assert_contains(
            &out,
            &format!("src/main.ebe:{line}: Error: extern function `{name}` {general}{reason}\n"),
        );
    }
    // the well-formed declaration is accepted
    assert_eq!(out.matches("Error").count(), 14, "{out}");
}

#[test]
fn functions_handed_to_c_must_be_callable_from_c() {
    let out = errors(
        r#"
#[copy]
struct Point { x: f64, y: f64 }
struct Handler { draw: fn(*Handler, i32), name: fn(*Handler) -> str }
struct Table { compare: fn(*u8, *u8) -> i32, free: fn(*u8) }
#[copy]
struct Hooks { before: fn(i32), after: fn(String) }

extern "C" {
    fn text(f: fn(str));
    fn owned(f: fn(Vec<i32>));
    fn closure(f: fn(|i32|));
    fn result(f: fn() -> String);
    fn by_value(f: fn(Handler) -> f64);
    fn nested(f: fn(fn(str)));
    fn returned() -> fn(str);
    fn handler(h: *Handler);
    fn handler_ref(h: &Handler);
    fn hooks(h: Hooks);
    fn good(f: fn(*u8, *u8), g: fn(*u8) -> i32, h: fn(u8, f64) -> bool, t: *Table, k: fn(fn(i32)), p: fn(Point, i32) -> Point) -> fn(i32);
}

fn main() {}
"#,
    );
    let general = "must be a number, `bool`, pointer, reference or `#[copy]` struct of such types";
    let callable = "a function called from C can only take and return numbers, `bool`, pointers, \
                    references and `#[copy]` structs of such types";
    for (line, name) in [
        (10, "text"),
        (11, "owned"),
        (12, "closure"),
        (13, "result"),
        (14, "by_value"),
        (15, "nested"),
    ] {
        assert_contains(
            &out,
            &format!(
                "src/main.ebe:{line}: Error: parameter `f` of extern function `{name}` {general}: \
                 {callable}\n"
            ),
        );
    }
    assert_contains(
        &out,
        &format!(
            "src/main.ebe:16: Error: extern function `returned` must return a number, `bool`, \
             pointer, `#[copy]` struct of such types or nothing: {callable}\n"
        ),
    );
    for (line, name) in [(17, "handler"), (18, "handler_ref")] {
        assert_contains(
            &out,
            &format!(
                "src/main.ebe:{line}: Error: parameter `h` of extern function `{name}` {general}: \
                 field `name` of struct `Handler` is a function C cannot call ({callable})\n"
            ),
        );
    }
    assert_contains(
        &out,
        &format!(
            "src/main.ebe:19: Error: parameter `h` of extern function `hooks` {general}: field \
             `after` of struct `Hooks` cannot be passed to C by value\n"
        ),
    );
    // the well-formed declaration is accepted
    assert_eq!(out.matches("Error").count(), 10, "{out}");
}

#[test]
fn extern_struct_edge_cases() {
    // a struct that contains itself is reported once, as a type of infinite size
    let out = errors(
        r#"
#[copy]
struct Node { next: Node, v: i32 }

extern "C" {
    fn node(n: Node);
}

fn main() {}
"#,
    );
    assert_contains(&out, "type `Node` contains itself by value");
    assert!(!out.contains("extern function"), "{out}");

    // the address of a C function that passes a struct is a pointer of a C-shaped type,
    // which is called the C way
    let out = errors(
        r#"
#[copy]
struct V2 { x: f32, y: f32 }

extern "C" {
    fn length(v: V2) -> f32;
    fn fabsf(v: f32) -> f32;
}

fn main() {
    unchecked {
        let ok = fabsf;
        let bad = length;
        length(V2 { x: 1.0f32, y: 2.0f32 });
    }
    length(V2 { x: 1.0f32, y: 2.0f32 });
}
"#,
    );
    assert_contains(&out, "src/main.ebe:16: Error: calling unchecked function `length`");
    assert_eq!(out.matches("Error").count(), 1, "{out}");
}
