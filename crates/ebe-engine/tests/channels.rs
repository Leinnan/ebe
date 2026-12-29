//! `core::sync::channel`: values handed from thread to thread.

mod common;

use common::errors;

fn has(diags: &str, needle: &str) {
    assert!(diags.contains(needle), "missing `{needle}` in:\n{diags}");
}

#[test]
fn what_a_channel_may_carry_between_threads() {
    let diags = errors(
        r#"
use core::thread;
use core::sync::channel;

struct Window { handle: *u8 }

fn main() {
    let (sender, receiver) = channel::<Window>();
    sender.send(Window { handle: null() }).unwrap();
    thread::spawn(|| { let _s = &sender; return; });
    thread::spawn_with(receiver, |r| { let _r = r; });
}
"#,
    );
    has(
        &diags,
        "src/main.ebe:10: Error: `Sender<Window>` is not `Send`, which a `send` closure asks of `sender`",
    );
    has(
        &diags,
        "src/main.ebe:11: Error: `Receiver<Window>` is not `Send`, which `spawn_with` asks of `T`",
    );
    has(&diags, "holds a `Window`, whose field `handle` holds a `*u8`");
}
