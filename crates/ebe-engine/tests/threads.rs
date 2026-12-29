//! `core::thread`: starting threads, waiting for them, and what they may be given.

mod common;

use common::{errors, run};

fn has(diags: &str, needle: &str) {
    assert!(diags.contains(needle), "missing `{needle}` in:\n{diags}");
}

#[test]
fn what_a_thread_may_be_given() {
    let diags = errors(
        r#"
use core::thread;

struct Window { handle: *u8 }
struct Cell { value: i32 }
impl !Sync for Cell {}

fn main() {
    let window = Window { handle: null() };
    thread::spawn(|| { let _w = &window; });
    let cell = Cell { value: 1 };
    let shared = &cell;
    thread::spawn(|| shared.value);
    let mut total = 0;
    let slot = &mut total;
    thread::spawn(|| { *slot += 1; });
    thread::spawn(|| null::<u8>());
    let later = || 1;
    thread::spawn(later);
    thread::spawn_with(Window { handle: null() }, |w| { let _w = w; });
}
"#,
    );
    has(
        &diags,
        "src/main.ebe:10: Error: `Window` is not `Send`, which a `send` closure asks of `window`, a \
         variable it captures: its field `handle` holds a `*u8`",
    );
    has(
        &diags,
        "src/main.ebe:13: Error: `&Cell` is not `Send`, which a `send` closure asks of `shared`",
    );
    has(
        &diags,
        "src/main.ebe:16: Error: `&mut i32` is not `Send`, which a `send` closure asks of `slot`",
    );
    has(&diags, "src/main.ebe:17: Error: `*u8` is not `Send`, which `spawn` asks of `R`");
    has(&diags, "src/main.ebe:19: Error: mismatched types: expected `send once || -> ");
    has(&diags, "src/main.ebe:20: Error: `Window` is not `Send`, which `spawn_with` asks of `T`");
    assert_eq!(diags.matches("Error:").count(), 6, "{diags}");
}

/// `examples/threads` counts the same primes four ways.
#[test]
fn the_threads_example_agrees_with_itself() {
    let out = run(include_str!("../../../examples/threads/src/main.ebe"));
    let lines: Vec<&str> = out.stdout.lines().skip(1).collect();
    assert_eq!(
        lines,
        [
            "primes below 200000: 17984",
            "on every processor: 17984",
            "from a pool: 17984",
            "over a channel: 17984",
            "the largest: 199999",
            "numbers tested: 800000",
        ],
        "{}",
        out.stderr
    );
}
