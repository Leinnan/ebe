//! Ranges as values and the iterator adapters of `core::Iterator`: what the compiler rejects.
//! How they behave is tested in `core/range_test.ebe` and `core/iter_test.ebe`.

mod common;

use common::errors;

#[test]
fn a_range_value_needs_both_bounds_and_integers() {
    let out = errors(
        r#"
fn main() {
    let a = 3..;
}
fn floats() {
    let b = 1.5..2.5;
}
"#,
    );
    assert!(out.contains("needs both its bounds"), "{out}");
    assert!(out.contains("integer"), "{out}");
}
