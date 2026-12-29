//! `Send` and `Sync`: what may cross between threads.

mod common;

use common::errors;

fn has(diags: &str, needle: &str) {
    assert!(diags.contains(needle), "missing `{needle}` in:\n{diags}");
}

#[test]
fn what_is_not_send() {
    let diags = errors(
        r#"
struct Handle { raw: *u8 }
struct Window { title: String, handle: Handle }
trait Shape { fn area(&self) -> f64; }
struct Circle { r: f64 }
impl Shape for Circle { fn area(&self) -> f64 { self.r } }

fn send<T: Send>(_value: T) {}
fn sync<T: Sync>(_value: &T) {}

fn generic<T>(value: T) {
    send(value);
}

fn main() {
    let p: *i32 = null();
    send(p);
    send(Window { title: String::new(), handle: Handle { raw: null() } });
    let mut n = 1;
    send(&mut n);
    let mut list = [1, 2];
    send(list.as_mut_slice());
    let shape: Box<dyn Shape> = Box::new(Circle { r: 1.0 });
    send(shape);
    let f = || 1;
    send(f);
    let handle = Handle { raw: null() };
    send(&handle);
    sync(&handle);
    let mut windows: Vec<Window> = Vec::new();
    send(windows);
}
"#,
    );
    has(
        &diags,
        "src/main.ebe:12: Error: `T` is not `Send`, which `send` asks of `T`: add the bound `T: Send`",
    );
    has(
        &diags,
        "src/main.ebe:17: Error: `*i32` is not `Send`, which `send` asks of `T`: a raw pointer says nothing \
         of who owns what it points at; a type that owns it says so with `unchecked impl Send for ..`",
    );
    has(
        &diags,
        "src/main.ebe:18: Error: `Window` is not `Send`, which `send` asks of `T`: its field `handle.raw` \
         holds a `*u8`, which is not `Send`: a raw pointer",
    );
    has(
        &diags,
        "src/main.ebe:20: Error: `&mut i32` is not `Send`, which `send` asks of `T`: a `&mut` is copied, \
         not moved, so both threads could write through it",
    );
    has(
        &diags,
        "src/main.ebe:22: Error: `[mut i32]` is not `Send`, which `send` asks of `T`: a `&mut` is copied",
    );
    has(
        &diags,
        "src/main.ebe:24: Error: `Box<dyn Shape>` is not `Send`, which `send` asks of `T`: it holds a \
         `dyn Shape`, which is not `Send`: the trait does not ask for it; write `trait Shape: Send`",
    );
    has(&diags, "src/main.ebe:26: Error: `|| -> i32` is not `Send`");
    has(
        &diags,
        "src/main.ebe:28: Error: `&Handle` is not `Send`, which `send` asks of `T`: its field `raw` holds \
         a `*u8`, which is not `Sync`",
    );
    has(
        &diags,
        "src/main.ebe:29: Error: `Handle` is not `Sync`, which `sync` asks of `T`: its field `raw` holds a `*u8`",
    );
    has(
        &diags,
        "src/main.ebe:31: Error: `Vec<Window>` is not `Send`, which `send` asks of `T`: it holds a `Window`, \
         whose field `handle.raw` holds a `*u8`, which is not `Send`",
    );
    assert_eq!(diags.lines().count(), 10, "{diags}");
}

#[test]
fn promises_and_refusals() {
    let diags = errors(
        r#"
struct Slot<T> { ptr: *T }
unchecked impl<T: Send> Send for Slot<T> {}

/// Changed through `&self` without a lock.
struct Cell<T> { value: T }
impl<T> !Sync for Cell<T> {}

struct Stats { hits: Cell<i32> }

fn send<T: Send>(_value: T) {}
fn sync<T: Sync>(_value: &T) {}

fn main() {
    let p: *i32 = null();
    send(Slot { ptr: &p as **i32 });
    let stats = Stats { hits: Cell { value: 0 } };
    sync(&stats);
    send(&stats);
    send(stats);
}
"#,
    );
    has(
        &diags,
        "src/main.ebe:16: Error: `Slot<*i32>` is not `Send`, which `send` asks of `T`: it holds a `*i32`, which is not `Send`",
    );
    has(
        &diags,
        "src/main.ebe:18: Error: `Stats` is not `Sync`, which `sync` asks of `T`: its field `hits` holds a \
         `Cell<i32>`, which is not `Sync`: it is declared `!Sync`",
    );
    has(
        &diags,
        "src/main.ebe:19: Error: `&Stats` is not `Send`, which `send` asks of `T`: its field `hits` holds a `Cell<i32>`",
    );
    assert_eq!(diags.lines().count(), 3, "{diags}");
}

#[test]
fn a_trait_can_ask_for_send() {
    let diags = errors(
        r#"
trait Job: Send { fn run(&self) -> i32; }
struct Raw { p: *i32 }
impl Job for Raw { fn run(&self) -> i32 { 0 } }
fn main() {}
"#,
    );
    has(
        &diags,
        "src/main.ebe:4: Error: `Raw` is not `Send`, which every type that implements `Job` has to be: its field `p` holds a `*i32`",
    );
}

#[test]
fn how_the_impls_are_written() {
    let diags = errors(
        r#"
struct Plain { n: i32 }
struct Cell<T> { value: T }
struct Both { n: i32 }

impl Send for Plain {}
unchecked impl Fmt for Plain { fn fmt(&self, out: &mut String) {} }
impl !Fmt for Plain {}
unchecked impl Send for Vec<Plain> {}
unchecked impl<T> !Sync for Cell<T> {}
impl<T: Send> !Send for Cell<T> {}
unchecked impl Plain {}
unchecked impl Sync for Both {}
impl !Sync for Both {}

fn main() {}
"#,
    );
    has(
        &diags,
        "src/main.ebe:6: Error: a type is `Send` by itself when everything it is made of is",
    );
    has(&diags, "src/main.ebe:7: Error: `unchecked impl` is for `Send`, `Sync` and `Plain`");
    has(
        &diags,
        "src/main.ebe:8: Error: only `Send`, `Sync` and `Plain` can be said not to hold for a type",
    );
    has(
        &diags,
        "src/main.ebe:9: Error: `Send` is implemented where the type is declared, for the type as a whole",
    );
    has(&diags, "src/main.ebe:10: Error: `impl !Sync` takes nothing on trust; remove `unchecked`");
    has(
        &diags,
        "src/main.ebe:11: Error: `impl !Send` is for the type whatever its type parameters are",
    );
    has(
        &diags,
        "src/main.ebe:12: Error: `unchecked impl` and `impl !` are for the traits `Send`, `Sync` and `Plain`",
    );
    has(&diags, "src/main.ebe:14: Error: conflicting implementations of `Sync` for `Both`");
    assert_eq!(diags.matches("Error:").count(), 8, "{diags}");
}
