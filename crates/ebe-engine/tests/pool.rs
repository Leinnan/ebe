//! `core::thread::Pool` and the loops that run on every processor.

mod common;

use common::errors;

fn has(diags: &str, needle: &str) {
    assert!(diags.contains(needle), "missing `{needle}` in:\n{diags}");
}

#[test]
fn what_a_parallel_loop_may_use() {
    let diags = errors(
        r#"
use core::thread;
use core::Cell;

fn main() {
    let numbers = [1, 2, 3];
    let mut total = 0;
    thread::par_for_each(numbers.as_slice(), |n| { total += *n; });
    let seen = Cell::new(0);
    thread::par_for_each(numbers.as_slice(), |n| { seen.set(*n); });
    let mut log: Vec<i32> = Vec::new();
    let doubled = thread::par_map(numbers.as_slice(), |n| { log.push(*n); *n * 2 });
    let cells = [Cell::new(1)];
    thread::par_for_each(cells.as_slice(), |c| { c.set(2); });
    println("{} {}", doubled, total);
}
"#,
    );
    has(&diags, "src/main.ebe:8: Error: cannot assign to `total` in a `sync` closure");
    has(
        &diags,
        "src/main.ebe:10: Error: `Cell<i32>` is not `Sync`, which a `sync` closure asks of `seen`",
    );
    has(&diags, "src/main.ebe:12: Error: cannot borrow as mutable `log` in a `sync` closure");
    has(
        &diags,
        "src/main.ebe:14: Error: `Cell<i32>` is not `Sync`, which `par_for_each` asks of `T`",
    );
    assert_eq!(diags.matches("Error:").count(), 4, "{diags}");
}
