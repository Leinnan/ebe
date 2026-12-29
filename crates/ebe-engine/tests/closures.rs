//! Tuples and closures.

mod common;

use common::diagnostics;

#[test]
fn tuples() {
    let out = diagnostics(
        r#"
fn main() {
    let pair = (1, 2);
    let a = pair.2;
    let n: i32 = 5;
    let b = n.0;
    let (x, y, z) = pair;
    let nine = (1, 2, 3, 4, 5, 6, 7, 8, 9);
    let t: (i32, str) = (1, 2);
}
"#,
    );
    assert_eq!(
        out,
        "src/main.ebe:4: Error: `(i32, i32)` has no element 2\n\
         src/main.ebe:6: Error: `i32` is not a tuple: it has no element 0\n\
         src/main.ebe:7: Error: mismatched pattern: expected `(i32, i32)`, found a tuple of 3 elements\n\
         src/main.ebe:8: Error: a tuple has between 2 and 8 elements\n\
         src/main.ebe:9: Error: mismatched types: expected `(i32, str)`, found `(i32, i32)`\n"
    );
}

#[test]
fn closure_rules() {
    let out = diagnostics(
        r#"
fn apply(f: |i32| -> i32, x: i32) -> i32 { f(x) }
fn text(_x: i32) -> str { "x" }

fn main() {
    apply(|x| "no", 1);
    apply(text, 1);
    let h = |x: i32| x;
    h(1, 2);
    let copy = h.clone();
    let p: fn(i32) -> i32 = h;
    for _i in 0..3 {
        let stop = || { break; };
    }
    let held: fn(i32) -> str = text;
    let wrong: |i32| -> str = held;
    let unknown = |x| x.len();
}
"#,
    );
    assert_eq!(
        out,
        "src/main.ebe:6: Error: mismatched types: expected `i32`, found `str`\n\
         src/main.ebe:7: Error: mismatched types: expected `|i32| -> i32`, found `fn(i32) -> str`\n\
         src/main.ebe:9: Error: this function takes 1 argument(s) but 2 were supplied\n\
         src/main.ebe:10: Error: cannot clone a value of type `|i32| -> i32`: `Closure` has a destructor and no `impl Clone`\n\
         src/main.ebe:11: Error: mismatched types: expected `fn(i32) -> i32`, found `|i32| -> i32`\n\
         src/main.ebe:13: Error: `break` outside of a loop\n\
         src/main.ebe:16: Error: a function pointer held in a variable is not a closure; wrap the call in one, as in `|x| f(x)`\n\
         src/main.ebe:17: Error: cannot infer the type of `unknown`; add a type annotation\n\
         src/main.ebe:17: Error: cannot infer the type of `x`; add a type annotation\n\
         src/main.ebe:17: Error: the type of this value must be known here; add a type annotation\n"
    );
}

#[test]
fn a_closure_takes_what_it_captures() {
    let out = diagnostics(
        r#"
fn main() {
    let v: Vec<i32> = Vec::new();
    let f = || v.len();
    println("{}", v.len());
    println("{}", f());
    let outer = String::from("o");
    let nested = || {
        let inner = || outer.len();
        inner()
    };
    println("{}", nested());
    let n = 5;
    let copied = || n + 1;
    println("{} {}", n, copied());
}
"#,
    );
    assert_eq!(
        out,
        "src/main.ebe:5: Error: use of moved value `v`\n\
         \x20 note at line 4: the value was moved here\n\
         src/main.ebe:9: Error: a closure inside a closure cannot take `outer` with it: the outer closure owns it and may be called more than once. Capture a reference or a clone instead, or give the outer closure a `once` type\n"
    );
}
