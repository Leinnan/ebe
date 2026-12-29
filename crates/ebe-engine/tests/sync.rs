//! `core::sync`: locks, `Arc`, and `core::Cell`.

mod common;

use common::errors;

fn has(diags: &str, needle: &str) {
    assert!(diags.contains(needle), "missing `{needle}` in:\n{diags}");
}

#[test]
fn what_may_and_may_not_be_shared() {
    let diags = errors(
        r#"
use core::thread;
use core::Cell;
use core::sync::{Arc, Mutex, RwLock};

struct Window { handle: *u8 }

fn main() {
    let cell = Cell::new(1);
    let shared = &cell;
    thread::spawn(|| shared.get());
    let counted = Arc::new(Cell::new(1));
    thread::spawn(|| counted.get());
    let lock = Mutex::new(1);
    let guard = lock.lock();
    thread::spawn(|| *guard);
    let window = Mutex::new(Window { handle: null() });
    let w = &window;
    thread::spawn(|| { let _g = w.lock(); });
    let cells = RwLock::new(Cell::new(1));
    let c = &cells;
    thread::spawn(|| c.read().get());
    let mut config = Arc::new(Vec::<i32>::new());
    config.push(1);
    let mut owned = Arc::new(5);
    *owned = 6;
    let ok = Mutex::new(Cell::new(1));
    let fine = &ok;
    thread::spawn(|| fine.lock().get()).join();
}
"#,
    );
    has(
        &diags,
        "src/main.ebe:11: Error: `&Cell<i32>` is not `Send`, which a `send` closure asks of `shared`",
    );
    has(
        &diags,
        "src/main.ebe:13: Error: `Arc<Cell<i32>>` is not `Send`, which a `send` closure asks of `counted`, \
         a variable it captures: it holds a `Cell<i32>`, which is not `Sync`: it is declared `!Sync`",
    );
    has(
        &diags,
        "src/main.ebe:16: Error: `MutexGuard<i32>` is not `Send`, which a `send` closure asks of `guard`",
    );
    has(
        &diags,
        "src/main.ebe:19: Error: `&Mutex<Window>` is not `Send`, which a `send` closure asks of `w`",
    );
    has(
        &diags,
        "src/main.ebe:22: Error: `&RwLock<Cell<i32>>` is not `Send`, which a `send` closure asks of `c`",
    );
    has(&diags, "src/main.ebe:24: Error: `Arc<Vec<i32>>` does not implement `DerefMut`");
    has(&diags, "src/main.ebe:26: Error: `Arc<i32>` does not implement `DerefMut`");
    assert_eq!(diags.matches("Error:").count(), 7, "{diags}");
}
