//! References into memory that a call may have moved or freed are reported when they are used,
//! and nothing else is.
//!
//! Each program is a `src/main.ebe` on its own. A line that ends in `//!w` gets a
//! `stale-reference` warning; no other line gets one, and no line gets an error.

mod common;

use common::Workspace;
use ebe_engine::{Code, Engine, Severity, View};

const REPORTED: &[(&str, &str)] = &[
    (
        "element_across_a_loop_of_pushes",
        r#"
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let first = &v[0];
    for i in 0..100 { v.push(i); }
    println("{}", *first); //!w
}
"#,
    ),
    (
        "push_while_iterating",
        r#"
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    for x in v.iter() {
        v.push(*x); //!w
    }
    println("{}", v.len());
}
"#,
    ),
    (
        "push_while_iterating_by_reference",
        r#"
fn main() {
    let mut v: Vec<String> = Vec::new();
    v.push(String::from("a"));
    for x in &v {
        if x.len() == 1 {
            v.push(String::from("bb")); //!w
        }
    }
}
"#,
    ),
    (
        "map_get_across_insert",
        r#"
use core::Map;
fn main() {
    let mut m: Map<i32, String> = Map::new();
    m.insert(1, String::from("one"));
    let one = m.get(&1);
    m.insert(2, String::from("two"));
    println("{}", one.unwrap()); //!w
}
"#,
    ),
    (
        "map_value_bound_by_if_let",
        r#"
use core::Map;
fn main() {
    let mut m: Map<i32, i32> = Map::new();
    m.insert(1, 10);
    if let Some(one) = m.get(&1) {
        m.insert(2, 20);
        println("{}", *one); //!w
    }
}
"#,
    ),
    (
        "get_or_insert_twice",
        r#"
use core::Map;
fn main() {
    let mut m: Map<i32, i32> = Map::new();
    let a = m.get_or_insert(1, 0);
    let b = m.get_or_insert(2, 0);
    *b += 1;
    *a += 1; //!w
}
"#,
    ),
    (
        "str_of_a_string_across_push_str",
        r#"
fn main() {
    let mut s = String::from("hello");
    let text = s.as_str();
    s.push_str(", world");
    println("{}", text); //!w
}
"#,
    ),
    (
        "part_of_a_string_across_push",
        r#"
fn main() {
    let mut s = String::from("hello");
    let head = s.as_str()[0..2];
    s.push_char('!');
    println("{}", head); //!w
}
"#,
    ),
    (
        "slice_across_insert",
        r#"
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let all = v.as_slice();
    v.insert(0, 2);
    println("{}", all[0]); //!w
}
"#,
    ),
    (
        "element_across_reserve",
        r#"
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let first = &v[0];
    v.reserve(1000);
    println("{}", *first); //!w
}
"#,
    ),
    (
        "element_across_extend_and_resize",
        r#"
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let first = &v[0];
    v.extend(0..5);
    println("{}", *first); //!w
    let again = &v[0];
    v.resize(100, 0);
    println("{}", *again); //!w
}
"#,
    ),
    (
        "element_across_clear",
        r#"
fn main() {
    let mut v: Vec<String> = Vec::new();
    v.push(String::from("a"));
    let first = v[0].as_str();
    v.clear();
    println("{}", first); //!w
}
"#,
    ),
    (
        "function_that_pushes",
        r#"
fn add(v: &mut Vec<i32>) { v.push(2); }
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let first = &v[0];
    add(&mut v);
    println("{}", *first); //!w
}
"#,
    ),
    (
        "function_two_calls_away",
        r#"
fn add(v: &mut Vec<i32>) { v.push(2); }
fn more(v: &mut Vec<i32>) { add(v); }
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let first = &v[0];
    more(&mut v);
    println("{}", *first); //!w
}
"#,
    ),
    (
        "in_a_method_of_the_owner",
        r#"
struct Log { lines: Vec<String> }
impl Log {
    fn twice(&mut self) {
        let last = &self.lines[0];
        self.lines.push(String::from("again"));
        println("{}", last); //!w
    }
}
fn main() { let mut l = Log { lines: Vec::new() }; l.lines.push(String::from("x")); l.twice(); }
"#,
    ),
    (
        "field_through_a_method",
        r#"
struct World { entities: Vec<i32>, names: Vec<String> }
impl World { fn spawn(&mut self) { self.entities.push(0); } }
fn main() {
    let mut w = World { entities: Vec::new(), names: Vec::new() };
    w.spawn();
    let first = &w.entities[0];
    w.spawn();
    println("{}", *first); //!w
}
"#,
    ),
    (
        "reference_parameter",
        r#"
fn run(v: &mut Vec<i32>) {
    let first = &v[0];
    v.push(1);
    println("{}", *first); //!w
}
fn main() { let mut v = Vec::new(); v.push(0); run(&mut v); }
"#,
    ),
    (
        "returned_from_a_getter",
        r#"
struct Registry { items: Vec<String> }
impl Registry {
    fn first(&self) -> &String { &self.items[0] }
    fn add(&mut self, s: str) { self.items.push(String::from(s)); }
}
fn main() {
    let mut r = Registry { items: Vec::new() };
    r.add("a");
    let a = r.first();
    r.add("b");
    println("{}", a); //!w
}
"#,
    ),
    (
        "returned_by_the_call_that_adds",
        r#"
struct Arena { items: Vec<i32> }
impl Arena {
    fn alloc(&mut self, n: i32) -> &i32 {
        self.items.push(n);
        &self.items[self.items.len() - 1]
    }
}
fn main() {
    let mut a = Arena { items: Vec::new() };
    let one = a.alloc(1);
    let two = a.alloc(2);
    println("{} {}", *one, *two); //!w
}
"#,
    ),
    (
        "reference_taken_before_a_loop",
        r#"
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let first = &v[0];
    let mut i = 0;
    while i < 10 {
        println("{}", *first); //!w
        v.push(i);
        i += 1;
    }
}
"#,
    ),
    (
        "changed_on_one_branch",
        r#"
fn run(more: bool) {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let first = &v[0];
    if more {
        v.push(2);
    }
    println("{}", *first); //!w
}
fn main() { run(true); }
"#,
    ),
    (
        "write_through_a_stale_reference",
        r#"
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let first = &mut v[0];
    v.push(2);
    *first = 3; //!w
}
"#,
    ),
    (
        "field_assigned",
        r#"
struct Doc { title: String }
fn main() {
    let mut d = Doc { title: String::from("a") };
    let t = d.title.as_str();
    d.title = String::from("b");
    println("{}", t); //!w
}
"#,
    ),
    (
        "conditional_growth_in_a_method",
        r#"
struct Grid { cells: Vec<i32> }
impl Grid {
    fn ensure(&mut self, n: usize) { if self.cells.len() <= n { self.cells.resize(n + 1, 0); } }
}
fn main() {
    let mut g = Grid { cells: Vec::new() };
    g.ensure(0);
    let first = &g.cells[0];
    g.ensure(100);
    println("{}", *first); //!w
}
"#,
    ),
    (
        "the_second_of_two_calls_grows",
        r#"
fn count(v: &mut Vec<i32>) { let _n = v.len(); }
fn add(v: &mut Vec<i32>) { v.push(2); }
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let first = &v[0];
    count(&mut v);
    add(&mut v);
    println("{}", *first); //!w
}
"#,
    ),
    (
        "field_assigned_by_a_method",
        r#"
struct Doc { lines: Vec<String> }
impl Doc { fn reload(&mut self) { self.lines = Vec::new(); } }
fn main() {
    let mut d = Doc { lines: Vec::new() };
    d.lines.push(String::from("x"));
    let first = d.lines[0].as_str();
    d.reload();
    println("{}", first); //!w
}
"#,
    ),
    (
        "replaced_through_a_reference",
        r#"
fn reset(s: &mut String) { *s = String::new(); }
fn main() {
    let mut s = String::from("abc");
    let t = s.as_str();
    reset(&mut s);
    println("{}", t); //!w
}
"#,
    ),
    (
        "struct_that_holds_the_view",
        r#"
struct Token { text: str }
fn main() {
    let mut source = String::from("let x");
    let token = Token { text: source.as_str()[0..3] };
    source.push_str(" = 1");
    println("{}", token.text); //!w
}
"#,
    ),
    (
        "generic_collection_of_its_own",
        r#"
struct Stack<T> { items: Vec<T> }
impl<T> Stack<T> {
    fn top(&self) -> &T { &self.items[self.items.len() - 1] }
    fn put(&mut self, t: T) { self.items.push(t); }
}
fn main() {
    let mut s: Stack<i32> = Stack { items: Vec::new() };
    s.put(1);
    let top = s.top();
    s.put(2);
    println("{}", *top); //!w
}
"#,
    ),
    (
        "own_memory",
        r#"
use core::{alloc, grow};
struct Buf { ptr: *i32, len: usize, cap: usize }
impl Buf {
    fn add(&mut self, n: i32) {
        if self.len == self.cap {
            self.cap = self.cap * 2 + 1;
            unchecked { self.ptr = grow(self.ptr, self.cap); }
        }
        unchecked { self.ptr.add(self.len).write(n); }
        self.len += 1;
    }
    fn first(&self) -> &i32 { unchecked { &*self.ptr } }
}
fn main() {
    let mut b = Buf { ptr: null(), len: 0, cap: 0 };
    b.add(1);
    let first = b.first();
    b.add(2);
    println("{}", *first); //!w
}
"#,
    ),
    (
        "returned_after_the_change",
        r#"
struct Names { list: Vec<String> }
impl Names {
    fn odd(&mut self) -> &String {
        let first = &self.list[0];
        self.list.push(String::from("b"));
        first //!w
    }
}
fn main() { let mut n = Names { list: Vec::new() }; n.list.push(String::from("a")); println("{}", n.odd()); }
"#,
    ),
    (
        "mutable_reference_kept_in_a_local",
        r#"
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let first = &v[0];
    let w = &mut v;
    w.push(2);
    println("{}", *first); //!w
}
"#,
    ),
    (
        "dyn_method_after_push",
        r#"
trait Super { fn a(&self) -> i32; }
trait Sub: Super {}
struct S { n: i32 }
impl Super for S { fn a(&self) -> i32 { self.n } }
impl Sub for S {}

fn main() {
    let mut v: Vec<S> = Vec::new();
    v.push(S { n: 1 });
    let first: &dyn Super = &v[0];
    v.push(S { n: 2 });
    println("{}", first.a()); //!w
}
"#,
    ),
    (
        "mutable_dyn_method_after_push",
        r#"
trait Reset { fn reset(&mut self); }
struct S { n: i32 }
impl Reset for S { fn reset(&mut self) { self.n = 0; } }
fn main() {
    let mut v: Vec<S> = Vec::new();
    v.push(S { n: 1 });
    let first: &mut dyn Reset = &mut v[0];
    v.push(S { n: 2 });
    first.reset(); //!w
}
"#,
    ),
];

const SILENT: &[(&str, &str)] = &[
    (
        "index_loop_that_pushes",
        r#"
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    for i in 0..10 {
        let r = &v[i];
        let next = *r + 1;
        v.push(next);
    }
    println("{}", v[0]);
}
"#,
    ),
    (
        "copy_taken_before_the_change",
        r#"
fn main() {
    let mut v: Vec<String> = Vec::new();
    v.push(String::from("a"));
    let first = v[0].clone();
    v.push(first.clone());
    println("{}", first);
}
"#,
    ),
    (
        "value_copied_out",
        r#"
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let first = v[0];
    v.push(first);
    println("{}", first);
}
"#,
    ),
    (
        "reference_not_used_after",
        r#"
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let first = &v[0];
    println("{}", *first);
    v.push(2);
}
"#,
    ),
    (
        "taken_again_after_the_change",
        r#"
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let mut first = &v[0];
    println("{}", *first);
    v.push(2);
    first = &v[0];
    println("{}", *first);
}
"#,
    ),
    (
        "taken_again_each_round",
        r#"
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let mut last = &v[0];
    for i in 0..10 {
        println("{}", *last);
        v.push(i);
        last = &v[v.len() - 1];
    }
}
"#,
    ),
    (
        "reserved_beforehand",
        r#"
fn main() {
    let mut v: Vec<i32> = Vec::with_capacity(8);
    v.push(1);
    let first = &v[0];
    v.push(2);
    println("{}", *first);
    let mut s = String::new();
    s.reserve(64);
    s.push_char('a');
    let t = s.as_str();
    s.push_char('b');
    println("{}", t);
}
"#,
    ),
    (
        "reading_methods",
        r#"
use core::Map;
fn main() {
    let mut m: Map<i32, i32> = Map::new();
    m.insert(1, 2);
    let one = m.get(&1);
    let n = m.len();
    let has = m.contains_key(&2);
    let other = m.get(&2);
    println("{} {} {} {}", one.unwrap(), n, has, other.is_none());
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let first = &v[0];
    let all = v.as_slice();
    println("{} {} {} {}", v.len(), v.is_empty(), v.contains(&1), *first + all[0]);
}
"#,
    ),
    (
        "methods_that_keep_the_buffer",
        r#"
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(3);
    v.push(1);
    v.push(2);
    let first = &v[0];
    v.sort();
    v.reverse();
    v.swap(0, 1);
    let _ = v.pop();
    v.retain(|x| *x > 0);
    println("{}", *first);
    v.truncate(1);
    println("{}", *first);
}
"#,
    ),
    (
        "element_changed_in_place",
        r#"
fn bump(n: &mut i32) { *n += 1; }
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let first = &v[0];
    v[0] = 5;
    bump(&mut v[0]);
    println("{}", *first);
}
"#,
    ),
    (
        "another_field_changes",
        r#"
struct World { entities: Vec<i32>, names: Vec<String>, count: i32 }
impl World { fn name(&mut self, s: str) { self.names.push(String::from(s)); self.count += 1; } }
fn main() {
    let mut w = World { entities: Vec::new(), names: Vec::new(), count: 0 };
    w.entities.push(1);
    let first = &w.entities[0];
    w.name("a");
    w.names.push(String::from("b"));
    w.names = Vec::new();
    println("{}", *first);
}
"#,
    ),
    (
        "another_value_changes",
        r#"
fn main() {
    let mut a: Vec<i32> = Vec::new();
    let mut b: Vec<i32> = Vec::new();
    a.push(1);
    for x in a.iter() { b.push(*x); }
    let first = &a[0];
    b.push(*first);
    println("{}", *first);
}
"#,
    ),
    (
        "loop_left_right_after_the_change",
        r#"
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    for x in v.iter() {
        if *x == 1 {
            v.push(2);
            break;
        }
    }
    println("{}", v.len());
}
"#,
    ),
    (
        "changed_only_where_the_function_returns",
        r#"
fn run(more: bool) -> i32 {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let first = &v[0];
    if more {
        v.push(2);
        return 0;
    }
    *first
}
fn main() { println("{}", run(false)); }
"#,
    ),
    (
        "mem_replace_and_take",
        r#"
use core::{replace, swap};
struct Queue { items: Vec<i32>, spare: Vec<i32> }
fn main() {
    let mut q = Queue { items: Vec::new(), spare: Vec::new() };
    q.items.push(1);
    let first = &q.items[0];
    let old = replace(&mut q.items, Vec::new());
    println("{} {}", *first, old.len());
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let one = &v[0];
    let mut other: Vec<i32> = Vec::new();
    swap(&mut v, &mut other);
    println("{} {}", *one, other.len());
}
"#,
    ),
    (
        "box_moved",
        r#"
struct Node { value: i32 }
fn main() {
    let a = Box::new(Node { value: 1 });
    let r = a.as_ref();
    let b = a;
    println("{} {}", r.value, b.value);
}
"#,
    ),
    (
        "elements_own_their_memory",
        r#"
fn main() {
    let mut names: Vec<String> = Vec::new();
    names.push(String::from("a"));
    let first = names[0].as_str();
    names.push(String::from("b"));
    println("{}", first);
}
"#,
    ),
    (
        "boxed_elements",
        r#"
struct Entity { id: i32 }
fn main() {
    let mut list: Vec<Box<Entity>> = Vec::new();
    list.push(Box::new(Entity { id: 1 }));
    let first = list[0].as_ref();
    list.push(Box::new(Entity { id: 2 }));
    println("{}", first.id);
}
"#,
    ),
    (
        "parser_with_a_slice_of_the_input",
        r#"
struct Parser { source: str, at: usize, words: Vec<str> }
impl Parser {
    fn word(&mut self) -> str {
        let start = self.at;
        while self.at < self.source.len() && self.source[self.at..self.at + 1] != " " { self.at += 1; }
        self.source[start..self.at]
    }
    fn all(&mut self) {
        let first = self.word();
        self.words.push(first);
        self.at += 1;
        let second = self.word();
        self.words.push(second);
        println("{} {}", first, second);
    }
}
fn main() {
    let text = String::from("one two");
    let mut p = Parser { source: text.as_str(), at: 0, words: Vec::new() };
    p.all();
}
"#,
    ),
    (
        "builder",
        r#"
struct Page { lines: Vec<String>, title: String }
impl Page {
    fn line(&mut self, s: str) -> &mut Page { self.lines.push(String::from(s)); self }
    fn build(&mut self) -> String { self.title.clone() }
}
fn main() {
    let mut p = Page { lines: Vec::new(), title: String::from("t") };
    let title = p.title.as_str();
    p.line("a").line("b");
    println("{} {}", title, p.build());
}
"#,
    ),
    (
        "entity_list_update",
        r#"
struct Entity { health: i32 }
struct World { entities: Vec<Entity>, dead: Vec<usize> }
impl World {
    fn update(&mut self) {
        for i in 0..self.entities.len() {
            let e = &mut self.entities[i];
            e.health -= 1;
            if e.health <= 0 {
                self.dead.push(i);
            }
        }
        for e in self.entities.iter() {
            if e.health <= 0 { self.dead.push(0); }
        }
    }
}
fn main() {
    let mut w = World { entities: Vec::new(), dead: Vec::new() };
    w.entities.push(Entity { health: 1 });
    w.update();
}
"#,
    ),
    (
        "split_at_mut",
        r#"
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    v.push(2);
    let (a, b) = v.as_slice().split_at(1);
    println("{}", a[0] + b[0]);
    v.push(3);
}
"#,
    ),
    (
        "drain_into_another",
        r#"
fn main() {
    let mut v: Vec<i32> = Vec::new();
    let mut out: Vec<i32> = Vec::new();
    v.push(1);
    v.push(2);
    let first = &v[0];
    for x in v.drain(1..2) { out.push(x); }
    println("{}", *first);
}
"#,
    ),
    (
        "cache_that_returns_after_insert",
        r#"
use core::Map;
struct Cache { entries: Map<i32, String> }
impl Cache {
    fn get(&mut self, key: i32) -> &String {
        if !self.entries.contains_key(&key) {
            self.entries.insert(key, format("{}", key));
        }
        self.entries.get(&key).unwrap()
    }
}
fn main() {
    let mut c = Cache { entries: Map::new() };
    println("{}", c.get(1));
    println("{}", c.get(2));
}
"#,
    ),
    (
        "cache_lookup_then_insert",
        r#"
use core::Map;
fn find(m: &mut Map<i32, String>, key: i32) -> String {
    if let Some(hit) = m.get(&key) {
        return hit.clone();
    }
    let made = format("{}", key);
    m.insert(key, made.clone());
    made
}
fn main() { let mut m = Map::new(); println("{}", find(&mut m, 1)); }
"#,
    ),
    (
        "shared_value_replaced",
        r#"
use core::sync::Arc;
struct Config { name: String }
struct App { config: Arc<Config> }
fn main() {
    let first = Arc::new(Config { name: String::from("a") });
    let mut app = App { config: first.clone() };
    let name = app.config.name.as_str();
    app.config = Arc::new(Config { name: String::from("b") });
    println("{} {}", name, first.name);
}
"#,
    ),
    (
        "handles_instead_of_references",
        r#"
struct Store { items: Vec<String> }
impl Store {
    fn add(&mut self, s: str) -> usize { self.items.push(String::from(s)); self.items.len() - 1 }
    fn name(&self, id: usize) -> &String { &self.items[id] }
}
fn main() {
    let mut s = Store { items: Vec::new() };
    let a = s.add("a");
    println("{}", s.name(a));
    let b = s.add("b");
    println("{} {}", s.name(a), s.name(b));
}
"#,
    ),
    (
        "iterator_over_a_copy",
        r#"
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    for x in v.clone().iter() { v.push(*x); }
    for i in 0..v.len() { let x = v[i]; v.push(x); }
    println("{}", v.len());
}
"#,
    ),
    (
        "collected_references_then_change_the_other",
        r#"
fn main() {
    let mut names: Vec<String> = Vec::new();
    names.push(String::from("a"));
    let mut lengths: Vec<usize> = Vec::new();
    for name in &names { lengths.push(name.len()); }
    names.push(String::from("b"));
    println("{}", lengths.len());
}
"#,
    ),
    (
        "filled_on_first_use",
        r#"
struct Cache { name: Option<String> }
impl Cache {
    fn name(&mut self) -> &String {
        if self.name.is_none() {
            self.name = Some(String::from("x"));
        }
        self.name.as_ref().unwrap()
    }
}
fn main() {
    let mut c = Cache { name: None };
    let a = c.name();
    let b = c.name();
    println("{} {}", a, b);
}
"#,
    ),
    (
        "views_of_values_that_are_owned",
        r#"
struct Shop { prices: Vec<i32>, names: Vec<String>, money: i32, log: Vec<String> }
impl Shop {
    fn note(&mut self, s: str) { self.log.push(String::from(s)); }
    fn buy(&mut self, i: usize) {
        let name = &self.names[i];
        let cost = self.prices[i];
        self.money -= cost;
        self.log.push(name.clone());
        let again = &self.names[i];
        self.note("bought");
        println("{}", again);
    }
}
fn main() {
    let mut s = Shop { prices: Vec::new(), names: Vec::new(), money: 0, log: Vec::new() };
    s.prices.push(1);
    s.names.push(String::from("a"));
    s.buy(0);
}
"#,
    ),
    (
        "interned_names",
        r#"
struct Interner { strings: Vec<String> }
impl Interner {
    fn intern(&mut self, s: str) -> str {
        for have in &self.strings {
            if have.as_str() == s { return have.as_str(); }
        }
        self.strings.push(s.to_string());
        self.strings[self.strings.len() - 1].as_str()
    }
}
fn main() {
    let mut i = Interner { strings: Vec::new() };
    let a = i.intern("a");
    let b = i.intern("b");
    println("{} {}", a, b);
}
"#,
    ),
    (
        "stack_of_tokens",
        r#"
fn main() {
    let mut stack: Vec<i32> = Vec::new();
    stack.push(1);
    while let Some(top) = stack.last() {
        let n = *top;
        stack.pop();
        if n < 5 { stack.push(n + 1); }
    }
}
"#,
    ),
    (
        "collected_copies",
        r#"
fn main() {
    let mut v: Vec<String> = Vec::new();
    v.push(String::from("a"));
    let copies: Vec<String> = v.iter().map(|s| s.clone()).collect();
    let at = v.iter().position(|s| s.len() == 1);
    let joined = format("{}", v[0]);
    v.push(joined);
    println("{} {}", copies.len(), at.unwrap());
}
"#,
    ),
    (
        "calls_that_only_read_through_mut",
        r#"
fn count(v: &mut Vec<i32>) { let _n = v.len(); }
fn total(v: &mut Vec<i32>) { count(v); }
fn first_of(v: &Vec<i32>) -> &i32 { &v[0] }
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let first = first_of(&v);
    let second = &v[0];
    count(&mut v);
    total(&mut v);
    println("{} {}", *first, *second);
}
"#,
    ),
    (
        "walking_down_a_tree",
        r#"
struct Node { kids: Vec<Node>, names: Vec<i32> }
fn add(root: &mut Node, path: [usize]) {
    let mut here = root;
    for i in 0..path.len() {
        if here.kids.is_empty() {
            here.kids.push(Node { kids: Vec::new(), names: Vec::new() });
        }
        here = &mut here.kids[path[i]];
    }
    here.names.push(1);
}
fn main() { let mut n = Node { kids: Vec::new(), names: Vec::new() }; add(&mut n, [0, 0].as_slice()); }
"#,
    ),
    (
        "dyn_call_is_not_followed",
        r#"
trait Sink { fn put(&self, v: &mut Vec<i32>); }
struct S;
impl Sink for S { fn put(&self, v: &mut Vec<i32>) { v.push(1); } }
fn run(s: &dyn Sink) {
    let mut v: Vec<i32> = Vec::new();
    v.push(0);
    let first = &v[0];
    s.put(&mut v);
    println("{}", *first);
}
fn main() { run(&S); }
"#,
    ),
];

/// The lines a program marks.
fn marked(program: &str) -> Vec<usize> {
    let lines = program.lines().enumerate();
    lines.filter_map(|(i, line)| line.ends_with("//!w").then_some(i + 1)).collect()
}

/// The lines with a warning about a stale reference, and all that was reported.
fn reported(ws: &Workspace, engine: &Engine, program: &str) -> (Vec<usize>, String) {
    ws.write("src/main.ebe", program);
    engine.sync_disk();
    let mut out = Vec::new();
    let mut all = String::new();
    for d in engine.diagnostics(View::Disk).into_values().flatten() {
        let line = program[..d.span.0 as usize].matches('\n').count() + 1;
        all.push_str(&format!("  {line}: {:?}: {}\n", d.severity, d.message));
        // an error would hide what is being tested
        if d.code == Some(Code::StaleReference) || d.severity == Severity::Error {
            out.push(line);
        }
    }
    out.sort_unstable();
    out.dedup();
    (out, all)
}

fn check(table: &[(&str, &str)]) {
    let ws = Workspace::single("fn main() {}\n");
    let engine = ws.engine();
    let mut wrong = String::new();
    for (name, program) in table {
        let (found, all) = reported(&ws, &engine, program);
        let expected = marked(program);
        if found != expected {
            wrong.push_str(&format!("{name}: expected {expected:?}, found {found:?}\n{all}"));
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

#[test]
fn uses_after_a_change_are_warnings() {
    check(REPORTED);
}

#[test]
fn nothing_else_is_reported() {
    check(SILENT);
}

#[test]
fn the_message_names_the_change() {
    let program = r#"fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let first = &v[0];
    v.push(2);
    println("{}", *first);
}
"#;
    let ws = Workspace::single(program);
    let engine = ws.engine();
    let (_, all) = reported(&ws, &engine, program);
    assert!(
        all.contains(
            "`first` points into `v`, whose memory `push` on line 5 may have moved or freed;"
        ),
        "{all}"
    );

    // a loop has no name in the program for what it goes over with
    let program = r#"fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    for x in v.iter() {
        v.push(*x);
    }
}
"#;
    let ws = Workspace::single(program);
    let engine = ws.engine();
    let (_, all) = reported(&ws, &engine, program);
    assert!(
        all.contains(
            "`v` changes while the loop goes over it: `push` on line 5 may move or free its memory;"
        ),
        "{all}"
    );
    assert!(!all.contains("_iter"), "{all}");
}

#[test]
fn the_warning_has_a_level() {
    let program = r#"fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let a = &v[0];
    v.push(2);
    #[allow(stale-reference)]
    println("{}", *a);
    let b = &v[0];
    v.push(3);
    println("{}", *b);
}
"#;
    let ws = Workspace::single(program);
    let engine = ws.engine();
    let (found, all) = reported(&ws, &engine, program);
    assert_eq!(found, [10], "{all}");
    ws.write("ebe.toml", "[package]\nname = \"app\"\n\n[lints]\nstale-reference = \"deny\"\n");
    engine.sync_disk();
    assert!(engine.build().has_errors());
    ws.write("ebe.toml", "[package]\nname = \"app\"\n\n[lints]\nstale-reference = \"allow\"\n");
    engine.sync_disk();
    assert_eq!(reported(&ws, &engine, program).0, Vec::<usize>::new());
}

/// An edit of a function in another package makes the warning appear and disappear, while the
/// file that calls it is not checked again.
#[test]
fn a_callee_in_another_package() {
    let grows = "pub fn note(v: &mut Vec<i32>) {\n    v.push(1);\n}\n";
    let reads = "pub fn note(v: &mut Vec<i32>) {\n    let _n = v.len();\n}\n";
    let ws = Workspace::new(&[
        (
            "src/main.ebe",
            "use app::log;\n\nfn main() {\n    let mut v: Vec<i32> = Vec::new();\n    v.push(0);\n    let first = &v[0];\n    log::add(&mut v);\n    println(\"{}\", *first);\n}\n",
        ),
        (
            "src/log/log.ebe",
            "use app::store;\n\npub fn add(v: &mut Vec<i32>) {\n    store::note(v);\n}\n",
        ),
        ("src/store/store.ebe", reads),
    ]);
    let engine = ws.engine();
    let warnings = |engine: &Engine| {
        let all = engine.diagnostics(View::Disk).into_values().flatten();
        all.filter(|d| d.code == Some(Code::StaleReference)).count()
    };
    assert_eq!(warnings(&engine), 0);
    for (source, expected) in [(grows, 1), (reads, 0), (grows, 1)] {
        engine.reset_counters();
        ws.write("src/store/store.ebe", source);
        engine.sync_disk();
        assert_eq!(warnings(&engine), expected);
        assert!(engine.counters().checked <= 1, "only the edited file is checked again");
    }
}

/// Functions that call each other are summarized together, so that what is found does not
/// depend on which of them is asked for first, nor on the names of their files.
#[test]
fn functions_that_call_each_other() {
    let first = "pub fn first(v: &mut Vec<i32>, n: i32) {\n    if n > 0 {\n        second(v, n - 1);\n    }\n}\n";
    let second = "pub fn second(v: &mut Vec<i32>, n: i32) {\n    v.push(n);\n    first(v, n);\n}\n";
    let asks = |name: &str| {
        format!(
            "fn {name}_is_asked() {{\n    let mut v: Vec<i32> = Vec::new();\n    v.push(0);\n    let head = &v[0];\n    ops::{name}(&mut v, 3);\n    println(\"{{}}\", *head);\n}}\n"
        )
    };
    for [one, other] in [["first", "second"], ["second", "first"]] {
        for [in_a, in_z] in [[first, second], [second, first]] {
            let main = format!(
                "use app::ops;\n\n{}\n{}\nfn main() {{\n    {one}_is_asked();\n    {other}_is_asked();\n}}\n",
                asks(one),
                asks(other)
            );
            let ws = Workspace::new(&[
                ("src/main.ebe", &main),
                ("src/ops/a.ebe", in_a),
                ("src/ops/z.ebe", in_z),
            ]);
            let engine = ws.engine();
            let (found, all) = reported(&ws, &engine, &main);
            assert_eq!(found.len(), 2, "{one} first: {all}");
        }
    }
}

#[test]
fn only_the_core_library_declares_what_happens_to_memory() {
    let program = r#"struct S;
impl S {
    #[empties_self]
    fn clear(&mut self) {}
}
fn main() { S.clear(); }
"#;
    let ws = Workspace::single(program);
    let engine = ws.engine();
    let (found, all) = reported(&ws, &engine, program);
    assert_eq!(found, [4], "{all}");
}
