//! Atomic operations: the built-in functions and `core::sync::Atomic`.

mod common;

use common::errors;

#[test]
fn rejections() {
    let diags = errors(
        r#"
fn main() {
    let mut x = 1;
    let mut f = 1.5;
    let mut flag = true;
    let mut text = "a";
    atomic_load(&x as *i32);
    unchecked {
        atomic_add(&mut f as *f64, 1.0);
        atomic_add(&mut flag as *bool, true);
        atomic_swap(&mut text as *str, "b");
        atomic_load(&x as *i32, 1);
        atomic_and(&mut flag as *bool, true);
    }
}
"#,
    );
    assert!(diags.contains("`atomic_load` is only allowed inside an `unchecked` block"), "{diags}");
    assert!(diags.contains("`atomic_add` works on an integer, not on a `f64`"), "{diags}");
    assert!(diags.contains("`atomic_add` works on an integer, not on a `bool`"), "{diags}");
    assert!(
        diags.contains(
            "`atomic_swap` works on an integer, a `bool` or a raw pointer, not on a `str`"
        ),
        "{diags}"
    );
    assert!(diags.contains("`atomic_load` takes 1 argument(s) but 2 were supplied"), "{diags}");
    assert_eq!(diags.lines().count(), 5, "{diags}");
}

#[test]
fn generic_code_is_judged_when_the_type_is_known() {
    let diags = errors(
        r#"
use core::sync::Atomic;

fn main() {
    let text: Atomic<String> = Atomic::new(String::from("a"));
    text.load();
}
"#,
    );
    assert!(
        diags.contains(
            "`atomic_load` works on an integer, a `bool` or a raw pointer, not on a `String`"
        ),
        "{diags}"
    );
}
