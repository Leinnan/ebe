//! `core::net`: the words kept for later. Its sockets are tested in `core/net/*_test.ebe`.

mod common;

use common::errors;

#[test]
fn async_and_await_are_kept_for_later() {
    let diags = errors(
        r#"
fn async() {}
fn main() {
    let await = 1;
}
"#,
    );
    assert!(
        diags.contains("`async` and `await` are reserved for a later version of the language"),
        "{diags}"
    );
}
