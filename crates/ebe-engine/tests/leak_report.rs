//! What the leak report says of each leaked block: its type, which blocks are the roots, what
//! is reachable only from them, and which form a cycle.

mod common;

use std::path::PathBuf;
use std::process::Command;
use std::sync::LazyLock;

use common::{Workspace, render};
use ebe_engine::BuildOptions;

const MAIN: &str = r#"use core::env;
use core::sync::{Arc, Mutex, RwLock, Weak};
use core::{leak_checkpoint, leaks_since};

struct Node {
    name: String,
    kids: Vec<Node>,
}

fn node(name: str, depth: i32) -> Node {
    let mut kids = Vec::new();
    if depth > 0 {
        for _ in 0..3 {
            kids.push(node("child node name", depth - 1));
        }
    }
    Node { name: String::from(name), kids }
}

fn lose_tree() {
    forget(node("root node name", 3));
}

struct Peer {
    other: Mutex<Option<Arc<Peer>>>,
    log: Vec<u64>,
}

fn peer(log: usize) -> Arc<Peer> {
    let mut entries: Vec<u64> = Vec::new();
    if log > 0 {
        entries.resize(log, 7u64);
    }
    Arc::new(Peer { other: Mutex::new(None), log: entries })
}

fn lose_cycle(log: usize) {
    let a = peer(log);
    let b = peer(0);
    *a.other.lock() = Some(b.clone());
    *b.other.lock() = Some(a.clone());
}

struct Holder {
    list: Arc<Vec<u32>>,
}

fn keep_in_box(list: Arc<Vec<u32>>) {
    forget(Box::new(Holder { list }));
}

fn keep_in_vec(list: Arc<Vec<u32>>) {
    let mut holders: Vec<Holder> = Vec::new();
    holders.push(Holder { list });
    forget(holders);
}

fn lose_shared() {
    let mut numbers: Vec<u32> = Vec::new();
    numbers.resize(5, 1u32);
    let list = Arc::new(numbers);
    keep_in_box(list.clone());
    keep_in_vec(list);
}

struct Link {
    next: Option<Box<Link>>,
}

fn lose_list() {
    let mut head = Box::new(Link { next: None });
    for _ in 1..100000 {
        head = Box::new(Link { next: Some(head) });
    }
    forget(head);
}

struct Item {
    id: u64,
    weight: f64,
}

fn lose_mixed() {
    unchecked {
        lose_each(Vec::with_capacity(8), Box::new(Item { id: 1u64, weight: 2.0 }), RwLock::new(1u8), core::alloc::<Item>(3), core::alloc_bytes(100, 8));
    }
}

fn lose_each(a: Vec<u32>, b: Box<Item>, c: RwLock<u8>, d: *Item, e: *u8) {
    forget(a);
    forget(b);
    forget(c);
}

fn lose_bytes() {
    unchecked {
        forget(core::alloc_bytes(100, 8)); forget(core::alloc_bytes(28, 8));
    }
}

fn lose_on_three_lines() {
    for i in 0..3 {
        forget(Box::new(i));
    }
    let mut v: Vec<u64> = Vec::with_capacity(5);
    v.push(1u64);
    forget(v);
    forget(String::from("abc"));
}

fn lose_boxed_tree() {
    forget(Box::new(node("root node name", 3)));
}

fn deep(n: i32) {
    if n == 0 {
        forget(Box::new(1i64));
    } else {
        deep(n - 1);
    }
}

fn ping(n: i32) {
    if n > 0 {
        pong(n);
    } else {
        forget(Box::new(1u8));
    }
}

fn pong(n: i32) {
    ping(n - 1);
}

fn g0() { forget(Box::new([0u8; 120])); }
fn g1() { forget(Box::new([0u8; 110])); }
fn g2() { forget(Box::new([0u8; 100])); }
fn g3() { forget(Box::new([0u8; 90])); }
fn g4() { forget(Box::new([0u8; 80])); }
fn g5() { forget(Box::new([0u8; 70])); }
fn g6() { forget(Box::new([0u8; 60])); }
fn g7() { forget(Box::new([0u8; 50])); }
fn g8() { forget(Box::new([0u8; 40])); }
fn g9() { forget(Box::new([0u8; 30])); }
fn g10() { forget(Box::new([0u8; 20])); }
fn g11() { forget(Box::new([0u8; 10])); }

fn lose_many_places() {
    g0(); g1(); g2(); g3(); g4(); g5(); g6(); g7(); g8(); g9(); g10(); g11();
}

fn main() {
    let which = env::var("WHICH").unwrap_or(String::new());
    let start = leak_checkpoint();
    if which == "tree" {
        lose_tree();
    } else if which == "boxed" {
        lose_boxed_tree();
    } else if which == "lines" {
        lose_on_three_lines();
    } else if which == "cycle" {
        lose_cycle(0);
    } else if which == "tail" {
        lose_cycle(4);
    } else if which == "cycles" {
        for _ in 0..3 {
            lose_cycle(0);
        }
    } else if which == "shared" {
        lose_shared();
    } else if which == "list" {
        lose_list();
    } else if which == "mixed" {
        lose_mixed();
    } else if which == "bytes" {
        lose_bytes();
    } else if which == "deep" {
        deep(4);
    } else if which == "depths" {
        for n in [7, 1, 4] {
            deep(n);
        }
    } else if which == "mutual" {
        ping(3);
    } else if which == "many" {
        lose_many_places();
    } else if which == "count" {
        far_down(64);
        let (blocks, bytes) = leaks_since(start);
        println("{} {}", blocks, bytes > 0);
    } else if which == "weak" {
        drop_pair();
    } else if which == "parents" {
        lose_parents();
    }
}

/// Leaks a cycle from far down the stack, where the search for leaks does not look.
fn far_down(n: i32) {
    if n == 0 {
        lose_cycle(0);
    } else {
        far_down(n - 1);
    }
}

/// `Peer`, with one of the two references weak.
struct Member {
    next: Mutex<Option<Arc<Member>>>,
    back: Mutex<Weak<Member>>,
}

fn member() -> Arc<Member> {
    Arc::new(Member { next: Mutex::new(None), back: Mutex::new(Weak::new()) })
}

fn pair() -> Arc<Member> {
    let a = member();
    let b = member();
    *b.back.lock() = a.downgrade();
    *a.next.lock() = Some(b);
    a
}

fn drop_pair() {
    pair();
}

fn lose_parents() {
    forget(pair());
}
"#;

static BUILT: LazyLock<(Workspace, PathBuf)> = LazyLock::new(|| {
    let ws = Workspace::single(MAIN);
    let result = ws.engine().build_with(BuildOptions::default());
    let Some(exe) = result.output.clone() else {
        panic!("build failed:\n{}", render(&ws.root, &result))
    };
    (ws, exe)
});

/// The report of `which`, without its first and last line, and with the allocation numbers,
/// which count whatever the program allocated before, replaced by `#_`.
fn report(which: &str, env: &[(&str, &str)]) -> String {
    let mut command = Command::new(&BUILT.1);
    command
        .env("WHICH", which)
        .env_remove("EBE_ALLOC")
        .env_remove("EBE_LEAKS")
        .env_remove("EBE_BACKTRACE");
    command.envs(env.iter().copied());
    let out = command.output().unwrap();
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{text}");
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    assert_eq!(lines.pop().as_deref(), Some("  (EBE_LEAKS=0 leaves this report out)"), "{text}");
    for line in &mut lines {
        if let Some(at) = line.find('#') {
            let digits = line[at + 1..].chars().take_while(char::is_ascii_digit).count();
            line.replace_range(at + 1..at + 1 + digits, "_");
        }
    }
    lines.join("\n") + "\n"
}

fn check(which: &str, expected: &str) {
    let actual = report(which, &[]);
    assert_eq!(actual, expected, "--- {which}:\n{actual}");
}

#[test]
fn a_tree_is_one_entry() {
    check(
        "boxed",
        r#"ebe: when the program ended, 54 blocks (3143 bytes) were still allocated and nothing referred to them
  1 block, 48 bytes: Box<Node>
    and 53 blocks (3095 bytes) reachable only from it
    the first allocation #_, allocated at:
      lose_boxed_tree  src/main.ebe:112
      main             src/main.ebe:158
"#,
    );
    assert_eq!(report("boxed", &[("EBE_ALLOC", "guard")]), report("boxed", &[]));
    let sampled = [("EBE_ALLOC", "guard-sample"), ("EBE_ALLOC_SAMPLE", "2")];
    assert_eq!(report("boxed", &sampled), report("boxed", &[]));
}

/// A node forgotten by value leaves two blocks that nothing refers to, allocated on two lines.
#[test]
fn a_value_forgotten_on_the_stack_leaves_each_of_its_blocks_as_a_root() {
    check(
        "tree",
        r#"ebe: when the program ended, 53 blocks (3095 bytes) were still allocated and nothing referred to them
  1 block, 192 bytes: 4 x Node
    and 51 blocks (2889 bytes) reachable only from it
    the first allocation #_, allocated at:
      node       src/main.ebe:14
      lose_tree  src/main.ebe:21
      main       src/main.ebe:156
  1 block, 14 bytes: 14 x u8
    the first allocation #_, allocated at:
      node       src/main.ebe:17
      lose_tree  src/main.ebe:21
      main       src/main.ebe:156
"#,
    );
}

#[test]
fn leaks_on_different_lines_of_a_function_are_apart() {
    check(
        "lines",
        r#"ebe: when the program ended, 5 blocks (56 bytes) were still allocated and nothing referred to them
  1 block, 40 bytes: 5 x u64
    the first allocation #_, allocated at:
      lose_on_three_lines  src/main.ebe:105
      main                 src/main.ebe:160
  3 blocks, 12 bytes: 3 x Box<i32>
    the first allocation #_, allocated at:
      lose_on_three_lines  src/main.ebe:103
      main                 src/main.ebe:160
  1 block, 4 bytes: 4 x u8
    the first allocation #_, allocated at:
      lose_on_three_lines  src/main.ebe:108
      main                 src/main.ebe:160
"#,
    );
}

#[test]
fn a_cycle_is_reported_once() {
    check(
        "cycle",
        r#"ebe: when the program ended, 4 blocks (256 bytes) were still allocated and nothing referred to them
  a cycle of 4 blocks, 256 bytes
    2 x Mutex<Option<core::sync::Arc<Peer>>> (160 bytes), the first allocation #_, allocated at:
      peer        src/main.ebe:34
      lose_cycle  src/main.ebe:38
      main        src/main.ebe:162
    2 x Arc<Peer> (96 bytes), the first allocation #_, allocated at:
      peer        src/main.ebe:34
      lose_cycle  src/main.ebe:38
      main        src/main.ebe:162
  a cycle is never freed by itself: make one of its `Arc` references a `Weak`, from `Arc::downgrade`,
  or clear a reference before dropping the last owner outside the cycle
"#,
    );
    assert_eq!(report("cycle", &[("EBE_ALLOC", "guard")]), report("cycle", &[]));
    let sampled = [("EBE_ALLOC", "guard-sample"), ("EBE_ALLOC_SAMPLE", "2")];
    assert_eq!(report("cycle", &sampled), report("cycle", &[]));
}

#[test]
fn a_weak_reference_breaks_the_cycle() {
    let mut command = Command::new(&BUILT.1);
    command.env("WHICH", "weak").env("EBE_LEAKS", "fail").env_remove("EBE_ALLOC");
    let out = command.output().unwrap();
    assert_eq!((out.status.success(), String::from_utf8_lossy(&out.stderr).as_ref()), (true, ""));
}

/// The child refers to its parent with a `Weak`, so the two are a tree and no cycle.
#[test]
fn a_lost_tree_with_weak_parent_links_has_one_root() {
    check(
        "parents",
        r#"ebe: when the program ended, 6 blocks (368 bytes) were still allocated and nothing referred to them
  1 block, 32 bytes: Arc<Member>
    and 5 blocks (336 bytes) reachable only from it
    the first allocation #_, allocated at:
      member        src/main.ebe:214
      pair          src/main.ebe:218
      lose_parents  src/main.ebe:230
      main          src/main.ebe:194
"#,
    );
    assert_eq!(report("parents", &[("EBE_ALLOC", "guard")]), report("parents", &[]));
}

#[test]
fn what_a_cycle_refers_to_belongs_to_it() {
    check(
        "tail",
        r#"ebe: when the program ended, 5 blocks (288 bytes) were still allocated and nothing referred to them
  a cycle of 4 blocks, 256 bytes
    and 1 block (32 bytes) reachable only from it
    2 x Mutex<Option<core::sync::Arc<Peer>>> (160 bytes), the first allocation #_, allocated at:
      peer        src/main.ebe:34
      lose_cycle  src/main.ebe:38
      main        src/main.ebe:164
    2 x Arc<Peer> (96 bytes), the first allocation #_, allocated at:
      peer        src/main.ebe:34
      lose_cycle  src/main.ebe:38
      main        src/main.ebe:164
  a cycle is never freed by itself: make one of its `Arc` references a `Weak`, from `Arc::downgrade`,
  or clear a reference before dropping the last owner outside the cycle
"#,
    );
}

#[test]
fn equal_cycles_are_one_entry() {
    check(
        "cycles",
        r#"ebe: when the program ended, 12 blocks (768 bytes) were still allocated and nothing referred to them
  3 cycles of 4 blocks each, 768 bytes
    6 x Mutex<Option<core::sync::Arc<Peer>>> (480 bytes), the first allocation #_, allocated at:
      peer        src/main.ebe:34
      lose_cycle  src/main.ebe:38
      main        src/main.ebe:167
    6 x Arc<Peer> (288 bytes), the first allocation #_, allocated at:
      peer        src/main.ebe:34
      lose_cycle  src/main.ebe:38
      main        src/main.ebe:167
  a cycle is never freed by itself: make one of its `Arc` references a `Weak`, from `Arc::downgrade`,
  or clear a reference before dropping the last owner outside the cycle
"#,
    );
}

#[test]
fn a_block_two_roots_reach_is_counted_once() {
    check(
        "shared",
        r#"ebe: when the program ended, 4 blocks (100 bytes) were still allocated and nothing referred to them
  1 block, 32 bytes: 4 x Holder
    the first allocation #_, allocated at:
      keep_in_vec  src/main.ebe:54
      lose_shared  src/main.ebe:63
      main         src/main.ebe:170
  1 block, 8 bytes: Box<Holder>
    the first allocation #_, allocated at:
      keep_in_box  src/main.ebe:49
      lose_shared  src/main.ebe:62
      main         src/main.ebe:170
  2 blocks (60 bytes) are reachable from more than one of these
"#,
    );
}

#[test]
fn a_long_list_has_one_root() {
    check(
        "list",
        r#"ebe: when the program ended, 100000 blocks (1600000 bytes) were still allocated and nothing referred to them
  1 block, 16 bytes: Box<Link>
    and 99999 blocks (1599984 bytes) reachable only from it
    the first allocation #_, allocated at:
      lose_list  src/main.ebe:73
      main       src/main.ebe:172
"#,
    );
}

#[test]
fn each_type_is_named() {
    check(
        "mixed",
        r#"ebe: when the program ended, 5 blocks (460 bytes) were still allocated and nothing referred to them
  5 blocks, 460 bytes: RwLock<u8> (264 bytes), 3 x Item (48 bytes), 8 x u32 (32 bytes), Box<Item> (16 bytes), and other types (100 bytes)
    the first allocation #_, allocated at:
      lose_mixed  src/main.ebe:85
      main        src/main.ebe:174
"#,
    );
}

#[test]
fn blocks_without_a_type_are_bytes() {
    check(
        "bytes",
        r#"ebe: when the program ended, 2 blocks (128 bytes) were still allocated and nothing referred to them
  2 blocks, 128 bytes
    the first allocation #_, allocated at:
      lose_bytes  src/main.ebe:97
      main        src/main.ebe:176
"#,
    );
}

#[test]
fn a_recursion_is_written_once() {
    check(
        "depths",
        r#"ebe: when the program ended, 3 blocks (24 bytes) were still allocated and nothing referred to them
  3 blocks, 24 bytes: 3 x Box<i64>
    the first allocation #_, allocated at:
      deep  src/main.ebe:117
      deep  src/main.ebe:119  (7 times)
      main  src/main.ebe:181
"#,
    );
    check(
        "deep",
        r#"ebe: when the program ended, 1 block (8 bytes) was still allocated and nothing referred to them
  1 block, 8 bytes: Box<i64>
    the first allocation #_, allocated at:
      deep  src/main.ebe:117
      deep  src/main.ebe:119  (4 times)
      main  src/main.ebe:178
"#,
    );
    check(
        "mutual",
        r#"ebe: when the program ended, 1 block (1 byte) was still allocated and nothing referred to them
  1 block, 1 byte: Box<u8>
    the first allocation #_, allocated at:
      ping  src/main.ebe:127
      pong  src/main.ebe:132
      ping  src/main.ebe:125
      (the 2 calls above, 3 times)
      main  src/main.ebe:184
"#,
    );
}

#[test]
fn the_report_bounds_the_number_of_groups() {
    check(
        "many",
        r#"ebe: when the program ended, 12 blocks (780 bytes) were still allocated and nothing referred to them
  1 block, 120 bytes: Box<[u8; 120]>
    the first allocation #_, allocated at:
      g0                src/main.ebe:135
      lose_many_places  src/main.ebe:149
      main              src/main.ebe:186
  1 block, 110 bytes: Box<[u8; 110]>
    the first allocation #_, allocated at:
      g1                src/main.ebe:136
      lose_many_places  src/main.ebe:149
      main              src/main.ebe:186
  1 block, 100 bytes: Box<[u8; 100]>
    the first allocation #_, allocated at:
      g2                src/main.ebe:137
      lose_many_places  src/main.ebe:149
      main              src/main.ebe:186
  1 block, 90 bytes: Box<[u8; 90]>
    the first allocation #_, allocated at:
      g3                src/main.ebe:138
      lose_many_places  src/main.ebe:149
      main              src/main.ebe:186
  1 block, 80 bytes: Box<[u8; 80]>
    the first allocation #_, allocated at:
      g4                src/main.ebe:139
      lose_many_places  src/main.ebe:149
      main              src/main.ebe:186
  1 block, 70 bytes: Box<[u8; 70]>
    the first allocation #_, allocated at:
      g5                src/main.ebe:140
      lose_many_places  src/main.ebe:149
      main              src/main.ebe:186
  1 block, 60 bytes: Box<[u8; 60]>
    the first allocation #_, allocated at:
      g6                src/main.ebe:141
      lose_many_places  src/main.ebe:149
      main              src/main.ebe:186
  1 block, 50 bytes: Box<[u8; 50]>
    the first allocation #_, allocated at:
      g7                src/main.ebe:142
      lose_many_places  src/main.ebe:149
      main              src/main.ebe:186
  1 block, 40 bytes: Box<[u8; 40]>
    the first allocation #_, allocated at:
      g8                src/main.ebe:143
      lose_many_places  src/main.ebe:149
      main              src/main.ebe:186
  1 block, 30 bytes: Box<[u8; 30]>
    the first allocation #_, allocated at:
      g9                src/main.ebe:144
      lose_many_places  src/main.ebe:149
      main              src/main.ebe:186
  and 2 more groups with 2 blocks (30 bytes) are left out
"#,
    );
}

#[test]
fn leaks_since_counts_blocks_and_not_roots() {
    let out = Command::new(&BUILT.1).env("WHICH", "count").env("EBE_LEAKS", "0").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "4 true\n");
}
