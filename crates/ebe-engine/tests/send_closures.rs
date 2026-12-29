//! `send` and `sync` closures: closures that may cross between threads.

mod common;

use common::errors;

fn has(diags: &str, needle: &str) {
    assert!(diags.contains(needle), "missing `{needle}` in:\n{diags}");
}

#[test]
fn what_a_send_closure_may_capture() {
    let diags = errors(
        r#"
struct Window { handle: *u8 }
struct Cell { value: i32 }
impl !Sync for Cell {}

fn run_now(_f: send || -> i32) {}
fn hand_over<T: Send>(_value: T) {}

fn generic<T>(value: T) {
    run_now(|| { let _keep = &value; 1 });
}

fn main() {
    let window = Window { handle: null() };
    run_now(|| { let _w = &window; 1 });
    let mut n = 1;
    let slot = &mut n;
    run_now(|| *slot);
    let cell = Cell { value: 1 };
    let shared = &cell;
    run_now(|| shared.value);
    let plain = || 1;
    run_now(plain);
    hand_over(plain);
    let inner = || 2;
    run_now(|| inner());
}
"#,
    );
    has(
        &diags,
        "src/main.ebe:10: Error: `T` is not `Send`, which a `send` closure asks of `value`, a variable it \
         captures: add the bound `T: Send`",
    );
    has(
        &diags,
        "src/main.ebe:15: Error: `Window` is not `Send`, which a `send` closure asks of `window`, a \
         variable it captures: its field `handle` holds a `*u8`, which is not `Send`",
    );
    has(
        &diags,
        "src/main.ebe:18: Error: `&mut i32` is not `Send`, which a `send` closure asks of `slot`",
    );
    has(
        &diags,
        "src/main.ebe:21: Error: `&Cell` is not `Send`, which a `send` closure asks of `shared`",
    );
    has(
        &diags,
        "src/main.ebe:23: Error: mismatched types: expected `send || -> i32`, found `|| -> i32`; a closure is \
         `send` where it is written: write it here, or give it this type where it is made",
    );
    has(
        &diags,
        "src/main.ebe:24: Error: `|| -> i32` is not `Send`, which `hand_over` asks of `T`: its type says \
         nothing of what it captured; a closure is `Send` where it is written for a `send || -> i32`",
    );
    has(
        &diags,
        "src/main.ebe:26: Error: `|| -> i32` is not `Send`, which a `send` closure asks of `inner`",
    );
    assert_eq!(diags.matches("Error:").count(), 7, "{diags}");
}

#[test]
fn a_sync_closure_only_reads_what_it_captured() {
    let diags = errors(
        r#"
struct Cell { value: i32 }
impl !Sync for Cell {}
struct Tally { n: i32 }
impl Tally { fn bump(&mut self) { self.n += 1; } }

fn each(_f: sync |i32| -> i32) {}

fn main() {
    let mut count = 0;
    let mut tally = Tally { n: 0 };
    let mut list = Vec::<i32>::new();
    each(|x| { count += x; count });
    each(|x| { tally.bump(); x });
    each(|x| { list.push(x); x });
    each(|x| { tally.n = x; x });
    let cell = Cell { value: 1 };
    each(|x| x + cell.value);
    let sender: send |i32| -> i32 = |x| x;
    each(sender);
}
"#,
    );
    has(
        &diags,
        "src/main.ebe:13: Error: cannot assign to `count` in a `sync` closure: several threads may call it \
         at once, so what it captured can only be read inside it",
    );
    has(&diags, "src/main.ebe:14: Error: cannot borrow as mutable `tally` in a `sync` closure");
    has(&diags, "src/main.ebe:15: Error: cannot borrow as mutable `list` in a `sync` closure");
    has(&diags, "src/main.ebe:16: Error: cannot assign to `tally` in a `sync` closure");
    has(
        &diags,
        "src/main.ebe:18: Error: `Cell` is not `Sync`, which a `sync` closure asks of `cell`",
    );
    has(
        &diags,
        "src/main.ebe:20: Error: mismatched types: expected `sync |i32| -> i32`, found `send |i32| -> i32`; a \
         closure is `sync` where it is written",
    );
    assert_eq!(diags.matches("Error:").count(), 6, "{diags}");
}
