//! `Plain`: what may be viewed as bytes, and what the compiler says about the rest.

mod common;

use common::errors;

fn has(diags: &str, needle: &str) {
    assert!(diags.contains(needle), "missing `{needle}` in:\n{diags}");
}

#[test]
fn what_is_not_plain() {
    let diags = errors(
        r#"
struct Padded { pub small: u8, pub large: u32 }
struct Private { inside: u32 }
struct Sized { pub length: usize }
struct Flag { pub on: bool }
enum Kind { One, Two }
struct Borrowed { pub name: str }
struct Pair<A, B> { pub a: A, pub b: B }
struct Refused { pub a: u32 }
impl !Plain for Refused {}
struct Nested { pub inner: [Padded; 2] }

fn plain<T: Plain>(_value: T) {}

fn generic<T>(value: T) {
    plain(value);
}

fn pair<T: Plain>(value: Pair<T, u32>) {
    plain(value);
}

fn main() {
    plain(Padded { small: 1, large: 2 });
    plain(Private { inside: 1 });
    plain(Sized { length: 1 });
    plain(Flag { on: true });
    plain(Kind::One);
    plain(Borrowed { name: "a" });
    plain(Refused { a: 1 });
    plain(Nested { inner: [Padded { small: 1, large: 2 }, Padded { small: 1, large: 2 }] });
}
"#,
    );
    has(&diags, "`Padded` is not `Plain`, which `plain` asks of `T`: it has 3 bytes of padding");
    has(
        &diags,
        "`Private` is not `Plain`, which `plain` asks of `T`: its field `inside` is private",
    );
    has(&diags, "`usize`, which is not `Plain`: `usize` is as wide as a pointer");
    has(&diags, "not every pattern of bytes is a `bool`");
    has(&diags, "not every pattern of bytes is a `Kind`");
    has(&diags, "it holds an address");
    has(&diags, "`Refused` is not `Plain`, which `plain` asks of `T`: it is declared `!Plain`");
    has(
        &diags,
        "its field `inner` holds a `Padded`, which is not `Plain`: it has 3 bytes of padding",
    );
    has(&diags, "add the bound `T: Plain`");
    has(&diags, "whether it has padding depends on its type arguments");
}
