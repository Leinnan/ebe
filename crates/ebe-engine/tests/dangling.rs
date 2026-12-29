//! References that certainly dangle are reported, and nothing else is.
//!
//! Each program is a `src/main.ebe` on its own. A line that ends in `//!e` gets an error and
//! one that ends in `//!w` a `dangling-reference` warning; no other line gets either.

mod common;

use common::Workspace;
use ebe_engine::{Code, Engine, Severity, View};

/// Returned references into what the function owns.
const RETURNED: &[(&str, &str)] = &[
    (
        "local",
        r#"
fn bad(n: i32) -> &i32 {
    let x = n;
    &x //!e
}
fn main() { let a = bad(5); let b = bad(9); println("{} {}", *a, *b); }
"#,
    ),
    (
        "str_of_own_string",
        r#"
fn bad() -> str {
    let s = String::from("hello");
    s.as_str() //!e
}
fn main() { println("{}", bad()); }
"#,
    ),
    (
        "slice_of_own_vec",
        r#"
fn bad() -> [i32] {
    let mut v = Vec::new();
    v.push(1);
    v.as_slice() //!e
}
fn main() { println("{}", bad()[0]); }
"#,
    ),
    (
        "element_of_own_vec",
        r#"
fn bad() -> &String {
    let mut v = Vec::new();
    v.push(String::from("one"));
    &v[0] //!e
}
fn main() { println("{}", bad()); }
"#,
    ),
    (
        "range_of_own_string",
        r#"
fn bad() -> str {
    let s = String::from("hello world");
    s.as_str()[0..5] //!e
}
fn main() { println("{}", bad()); }
"#,
    ),
    (
        "method_of_str",
        r#"
fn bad() -> str {
    let s = String::from("  padded  ");
    s.as_str().trim() //!e
}
fn main() { println("{}", bad()); }
"#,
    ),
    (
        "field_of_struct",
        r#"
struct View { text: str }
fn view() -> View {
    let s = String::from("a longer string here");
    View { text: s.as_str() } //!e
}
fn main() { println("{}", view().text); }
"#,
    ),
    (
        "some_of_local",
        r#"
fn opt() -> Option<&String> {
    let v = String::from("zz");
    Some(&v) //!e
}
fn main() { println("{}", opt().unwrap()); }
"#,
    ),
    (
        "result_of_local",
        r#"
fn res() -> Result<str, i32> {
    let v = String::from("zz");
    Ok(v.as_str()) //!e
}
fn main() { println("{}", res().unwrap()); }
"#,
    ),
    (
        "tuple",
        r#"
fn pair() -> (i32, str) {
    let v = String::from("zz");
    (1, v.as_str()) //!e
}
fn main() { let (_, s) = pair(); println("{}", s); }
"#,
    ),
    (
        "array",
        r#"
fn one() -> [str; 1] {
    let v = String::from("zz");
    [v.as_str()] //!e
}
fn main() { println("{}", one()[0]); }
"#,
    ),
    (
        "closure",
        r#"
fn make() -> |i32| -> i32 {
    let v = vec();
    let r = &v;
    |x| x + r.len() as i32 //!e
}
fn vec() -> Vec<i32> { let mut v = Vec::new(); v.push(1); v }
fn main() { println("{}", make()(1)); }
"#,
    ),
    (
        "closure_over_str",
        r#"
fn make() -> || -> bool {
    let owned = String::from("hello");
    let text = owned.as_str();
    || text.starts_with("h") //!e
}
fn main() { println("{}", make()()); }
"#,
    ),
    (
        "early_return",
        r#"
fn pick(flag: bool) -> str {
    let s = String::from("hello");
    if flag {
        return s.as_str(); //!e
    }
    "static"
}
fn main() { println("{}", pick(true)); }
"#,
    ),
    (
        "one_branch_of_a_value",
        r#"
fn pick(flag: bool) -> str {
    let s = String::from("hello");
    let out = if flag { s.as_str() } else { "static" };
    out //!e
}
fn main() { println("{}", pick(true)); }
"#,
    ),
    (
        "assigned_on_one_branch",
        r#"
fn pick(flag: bool) -> str {
    let s = String::from("hello");
    let mut out = "static";
    if flag {
        out = s.as_str();
    }
    out //!e
}
fn main() { println("{}", pick(true)); }
"#,
    ),
    (
        "match_arm",
        r#"
fn pick(n: Option<i32>) -> str {
    let s = String::from("hello");
    match n {
        Some(_) => s.as_str(), //!e
        None => "",
    }
}
fn main() { println("{}", pick(Some(1))); }
"#,
    ),
    (
        "after_question_mark",
        r#"
fn pick(n: Option<i32>) -> Option<str> {
    let s = String::from("hello");
    let _n = n?;
    Some(s.as_str()) //!e
}
fn main() { println("{}", pick(Some(1)).unwrap()); }
"#,
    ),
    (
        "by_value_parameter",
        r#"
fn view(s: String) -> str {
    s.as_str() //!e
}
fn main() { println("{}", view(String::from("hello"))); }
"#,
    ),
    (
        "copy_parameter",
        r#"
fn view(n: i64) -> &i64 {
    &n //!e
}
fn main() { let a = view(3); let b = view(4); println("{} {}", *a, *b); }
"#,
    ),
    (
        "temporary",
        r#"
fn make() -> String { String::from("made") }
fn view() -> str {
    make().as_str() //!e
}
fn main() { println("{}", view()); }
"#,
    ),
    (
        "format_result",
        r#"
fn view(n: i32) -> str {
    format("number {}", n).as_str() //!e
}
fn main() { println("{}", view(3)); }
"#,
    ),
    (
        "generic",
        r#"
fn view<T: Clone>(x: &T) -> &T {
    let copy = x.clone();
    &copy //!e
}
fn main() { let s = String::from("x"); println("{}", view(&s)); }
"#,
    ),
    (
        "inside_a_closure",
        r#"
fn main() {
    let f = || -> str {
        let s = String::from("hello");
        s.as_str() //!e
    };
    println("{}", f());
}
"#,
    ),
    (
        "method",
        r#"
struct Name { first: str }
impl Name {
    fn full(&self) -> str {
        let s = format("{}!", self.first);
        s.as_str() //!e
    }
}
fn main() { println("{}", Name { first: "a" }.full()); }
"#,
    ),
    (
        "through_a_function",
        r#"
fn first_word(s: str) -> str {
    match s.find(' ') {
        Some(i) => s[0..i],
        None => s,
    }
}
fn bad() -> str {
    let owned = String::from("hello world");
    first_word(owned.as_str()) //!e
}
fn main() { println("{}", bad()); }
"#,
    ),
    (
        "through_a_constructor",
        r#"
struct View { text: str, n: i32 }
impl View {
    fn new(text: str) -> View { View { text, n: 1 } }
}
fn bad() -> View {
    let owned = String::from("hello world");
    View::new(owned.as_str()) //!e
}
fn main() { println("{}", bad().text); }
"#,
    ),
    (
        "through_two_functions",
        r#"
struct Stack { items: Vec<String> }
impl Stack {
    fn top(&self) -> &String { &self.items[0] }
    fn peek(&self) -> &String { self.top() }
}
fn bad() -> str {
    let mut items = Vec::new();
    items.push(String::from("deep"));
    let stack = Stack { items };
    stack.peek().as_str() //!e
}
fn main() { println("{}", bad()); }
"#,
    ),
    (
        "unwrap",
        r#"
fn bad() -> &String {
    let mut v = Vec::new();
    v.push(String::from("one"));
    v.first().unwrap() //!e
}
fn main() { println("{}", bad()); }
"#,
    ),
    (
        "map_value",
        r#"
fn bad() -> Option<&String> {
    let mut m: Map<i32, String> = Map::new();
    m.insert(1, String::from("one"));
    m.get(&1) //!e
}
fn main() { println("{}", bad().unwrap()); }
"#,
    ),
    (
        "boxed",
        r#"
fn bad() -> &i64 {
    let b = Box::new(41);
    b.as_ref() //!e
}
fn main() { println("{}", *bad()); }
"#,
    ),
    (
        "iterator",
        r#"
use core::SliceIter;
fn bad() -> SliceIter<i32> {
    let mut v = Vec::new();
    v.push(7);
    v.iter() //!e
}
fn main() { let mut it = bad(); println("{}", *it.next().unwrap()); }
"#,
    ),
    (
        "moved_struct_keeps_the_string",
        r#"
struct Holder { name: String }
fn bad() -> str {
    let name = String::from("kept");
    let holder = Holder { name };
    holder.name.as_str() //!e
}
fn main() { println("{}", bad()); }
"#,
    ),
    (
        "deferred",
        r#"
fn bad() -> str {
    let s = String::from("hello");
    defer println("done");
    s.as_str() //!e
}
fn main() { println("{}", bad()); }
"#,
    ),
    (
        "function_in_a_vec_of_structs",
        r#"
struct Item { name: String }
fn bad() -> &String {
    let mut items = Vec::new();
    items.push(Item { name: String::from("a") });
    &items[0].name //!e
}
fn main() { println("{}", bad()); }
"#,
    ),
    (
        "nested_in_two_values",
        r#"
struct Inner { text: str }
struct Outer { inner: Option<Inner> }
fn bad() -> Outer {
    let s = String::from("nested text here");
    Outer { inner: Some(Inner { text: s.as_str() }) } //!e
}
fn main() { match &bad().inner { Some(i) => println("{}", i.text), None => {} } }
"#,
    ),
    (
        "box_of_a_view_of_a_local",
        r#"
struct View { r: &i32 }
trait Get { fn get(&self) -> i32; }
impl Get for View { fn get(&self) -> i32 { *self.r } }
static ZERO: i32 = 0;

fn bad() -> Box<View> { let n = 1; Box::new(View { r: &n }) } //!e
fn main() { println("{}", bad().get()); }
"#,
    ),
    (
        "boxed_dyn_view_of_a_local",
        r#"
struct View { r: &i32 }
trait Get { fn get(&self) -> i32; }
impl Get for View { fn get(&self) -> i32 { *self.r } }
static ZERO: i32 = 0;

fn bad() -> Box<dyn Get> {
    let n = 1;
    let view: Box<dyn Get> = Box::new(View { r: &n });
    view //!e
}
fn main() { println("{}", bad().get()); }
"#,
    ),
    (
        "boxed_reference_to_a_local",
        r#"
fn bad() -> Box<&i32> {
    let n = 1;
    Box::new(&n) //!e
}
fn main() { println("{}", **bad()); }
"#,
    ),
    (
        "cell_of_a_local_with_no_call",
        r#"
use core::Cell;
fn bad() -> Cell<&i32> {
    let n = 1;
    let c = Cell::new(&n);
    c //!e
}
fn main() { println("{}", *bad().get()); }
"#,
    ),
    (
        "view_that_was_read_through_a_reference",
        r#"
struct View { r: &i32 }
impl View { fn get(&self) -> i32 { *self.r } }
fn bad() -> View {
    let n = 1;
    let v = View { r: &n };
    println("{}", v.get());
    v //!e
}
fn main() { println("{}", bad().get()); }
"#,
    ),
];

/// Uses after the value moved away or was dropped.
const USED: &[(&str, &str)] = &[
    (
        "moved_into_a_call",
        r#"
fn take(s: String) { println("{}", s); }
fn main() {
    let s = String::from("hello world");
    let t = s.as_str();
    take(s);
    println("{}", t); //!w
}
"#,
    ),
    (
        "reference_to_moved",
        r#"
fn take(s: String) { println("{}", s); }
fn main() {
    let s = String::from("hello world");
    let r = &s;
    take(s);
    println("{}", r); //!w
}
"#,
    ),
    (
        "discarded",
        r#"
fn discard<T>(_value: T) {}
fn main() {
    let v = String::from("hello");
    let r = v.as_str();
    discard(v);
    println("{}", r); //!w
}
"#,
    ),
    (
        "inner_scope",
        r#"
fn main() {
    let r;
    {
        let s = String::from("inner");
        r = s.as_str();
    }
    println("{}", r); //!w
}
"#,
    ),
    (
        "reassigned",
        r#"
fn main() {
    let mut s = String::from("old");
    let r = s.as_str();
    s = String::from("new");
    println("{} {}", r, s); //!w
}
"#,
    ),
    (
        "temporary_in_a_statement",
        r#"
fn make() -> String { String::from("made") }
fn main() {
    let mut r = "";
    r = make().as_str();
    println("{}", r); //!w
}
"#,
    ),
    (
        "after_a_loop",
        r#"
fn main() {
    let mut last = "";
    for i in 0..3 {
        let s = format("item {}", i);
        last = s.as_str();
    }
    println("{}", last); //!w
}
"#,
    ),
    (
        "previous_iteration",
        r#"
fn main() {
    let mut previous = "";
    for i in 0..3 {
        println("{}", previous); //!w
        let s = format("item {}", i);
        previous = s.as_str();
    }
}
"#,
    ),
    (
        "loop_body_scope",
        r#"
fn main() {
    let r;
    loop {
        let s = String::from("x");
        r = s.as_str();
        break;
    }
    println("{}", r); //!w
}
"#,
    ),
    (
        "passed_to_a_function",
        r#"
fn show(s: str) { println("{}", s); }
fn main() {
    let r;
    { let s = String::from("inner"); r = s.as_str(); }
    show(r); //!w
}
"#,
    ),
    (
        "compared",
        r#"
fn main() {
    let r;
    { let s = String::from("inner"); r = s.as_str(); }
    assert(r == "inner"); //!w
}
"#,
    ),
    (
        "element_after_drop",
        r#"
fn main() {
    let r;
    {
        let mut v = Vec::new();
        v.push(1);
        r = &v[0];
    }
    println("{}", *r); //!w
}
"#,
    ),
    (
        "closure_after_drop",
        r#"
fn main() {
    let f;
    {
        let s = String::from("captured");
        let t = s.as_str();
        f = || t.starts_with("c");
    }
    println("{}", f()); //!w
}
"#,
    ),
    (
        "struct_field_after_drop",
        r#"
struct View { text: str }
fn main() {
    let v;
    {
        let s = String::from("viewed");
        v = View { text: s.as_str() };
    }
    println("{}", v.text); //!w
}
"#,
    ),
    (
        "index_of_a_slice",
        r#"
fn main() {
    let r: [i32];
    {
        let mut v = Vec::new();
        v.push(1);
        r = v.as_slice();
    }
    println("{}", r[0]); //!w
}
"#,
    ),
    (
        "box_after_move",
        r#"
fn drop_box(_b: Box<String>) {}
fn main() {
    let b = Box::new(String::from("boxed"));
    let r = b.as_ref();
    drop_box(b);
    println("{}", r); //!w
}
"#,
    ),
    (
        "through_a_function",
        r#"
fn id(s: &String) -> &String { s }
fn main() {
    let r;
    { let s = String::from("inner"); r = id(&s); }
    println("{}", r); //!w
}
"#,
    ),
    (
        "copy_of_a_reference",
        r#"
fn main() {
    let second;
    {
        let s = String::from("inner");
        let first = s.as_str();
        second = first;
    }
    println("{}", second); //!w
}
"#,
    ),
    (
        "moved_then_dropped",
        r#"
fn main() {
    let r;
    {
        let s = String::from("moved on");
        r = s.as_str();
        let t = s;
        println("{}", t);
    }
    println("{}", r); //!w
}
"#,
    ),
    (
        "both_branches",
        r#"
fn take(s: String) { println("{}", s); }
fn main() {
    let s = String::from("x");
    let r = s.as_str();
    if s.len() > 0 { take(s); } else { take(s); }
    println("{}", r); //!w
}
"#,
    ),
    (
        "use_under_a_condition_that_the_borrow_precedes",
        r#"
fn main() {
    let s = String::from("x");
    let r = s.as_str();
    { let _t = s; }
    if r.starts_with("x") { println("yes"); } //!w
}
"#,
    ),
    (
        "in_a_later_loop",
        r#"
fn main() {
    let r;
    { let s = String::from("x"); r = s.as_str(); }
    for _i in 0..2 {
        println("{}", r); //!w
    }
}
"#,
    ),
    (
        "while_let",
        r#"
fn main() {
    let mut n = 0;
    let mut last = "";
    while n < 2 {
        println("{}", last); //!w
        let s = format("{}", n);
        last = s.as_str();
        n += 1;
    }
}
"#,
    ),
    (
        "replaced_by_what_a_call_gives",
        r#"
fn renew(_s: String) -> String { String::from("new") }
fn main() {
    let mut x = String::from("old");
    let r = x.as_str();
    x = renew(x);
    println("{} {}", r, x); //!w
}
"#,
    ),
    (
        "dropped_by_a_deeper_call",
        r#"
fn inner(_s: String) {}
fn outer(s: String) { inner(s); }
fn main() {
    let s = String::from("a");
    let r = s.as_str();
    outer(s);
    println("{}", r); //!w
}
"#,
    ),
    (
        "generic_discard_of_a_vec",
        r#"
fn discard<T>(_value: T) {}
fn main() {
    let mut v = Vec::new();
    v.push(1);
    let first = &v[0];
    discard(v);
    println("{}", *first); //!w
}
"#,
    ),
    (
        "dyn_method_after_a_move",
        r#"
trait Super { fn a(&self) -> i32; }
trait Sub: Super {}
struct S { n: i32 }
impl Super for S { fn a(&self) -> i32 { self.n } }
impl Sub for S {}

fn take(_s: S) {}
fn main() {
    let s = S { n: 1 };
    let d: &dyn Super = &s;
    take(s);
    println("{}", d.a()); //!w
}
"#,
    ),
    (
        "box_that_moves_into_a_dyn_parameter",
        r#"
trait Super { fn a(&self) -> i32; }
trait Sub: Super {}
struct S { n: i32 }
impl Super for S { fn a(&self) -> i32 { self.n } }
impl Sub for S {}

fn take(_x: Box<dyn Super>) {}
fn show(x: &S) { println("{}", x.n); }
fn main() {
    let b: Box<S> = Box::new(S { n: 1 });
    let inner: &S = b.as_ref();
    take(b);
    show(inner); //!w
}
"#,
    ),
    (
        "dyn_box_that_moves_into_a_supertrait_parameter",
        r#"
trait Super { fn a(&self) -> i32; }
trait Sub: Super {}
struct S { n: i32 }
impl Super for S { fn a(&self) -> i32 { self.n } }
impl Sub for S {}

fn take(_x: Box<dyn Super>) {}
fn main() {
    let b: Box<dyn Sub> = Box::new(S { n: 1 });
    let inner: &dyn Sub = b.as_ref();
    take(b);
    println("{}", inner.a()); //!w
}
"#,
    ),
    (
        "dyn_box_that_takes_over_and_goes",
        r#"
trait Super { fn a(&self) -> i32; }
trait Sub: Super {}
struct S { n: i32 }
impl Super for S { fn a(&self) -> i32 { self.n } }
impl Sub for S {}

fn main() {
    let b: Box<S> = Box::new(S { n: 1 });
    let inner: &S = b.as_ref();
    {
        let _held: Box<dyn Super> = b;
    }
    println("{}", inner.n); //!w
}
"#,
    ),
];

/// Programs that are fine, or that cannot be told to be wrong.
const SILENT: &[(&str, &str)] = &[
    (
        "leaked",
        r#"
use core::leak;
fn kept() -> &mut String { let s = String::from("x"); leak(s) }
fn text() -> str { let s = String::from("y"); leak(s).as_str() }
fn seen() -> &i32 { let n = 4; let r: &i32 = leak(n); r }
fn main() {
    let r;
    { let n = 5; r = leak(n); }
    println("{} {} {} {}", kept(), text(), *seen(), *r);
}
"#,
    ),
    (
        "parameter",
        r#"
fn view(s: &String) -> str { s.as_str() }
fn main() { let s = String::from("a"); println("{}", view(&s)); }
"#,
    ),
    (
        "field_of_parameter",
        r#"
struct P { name: String }
fn name(p: &P) -> &String { &p.name }
fn main() { let p = P { name: String::from("a") }; println("{}", name(&p)); }
"#,
    ),
    (
        "stored_str_of_self",
        r#"
struct P { name: str }
impl P { fn name(&self) -> str { self.name } }
fn get() -> str { let p = P { name: "static" }; p.name() }
fn main() { println("{}", get()); }
"#,
    ),
    (
        "copy_out_of_a_field",
        r#"
struct View { text: str, n: i32 }
fn text() -> str { let v = View { text: "static", n: 1 }; v.text }
fn main() { println("{}", text()); }
"#,
    ),
    (
        "other_field",
        r#"
struct View { a: str, b: str }
fn b() -> str {
    let s = String::from("x");
    let v = View { a: s.as_str(), b: "static" };
    println("{}", v.a);
    v.b
}
fn main() { println("{}", b()); }
"#,
    ),
    (
        "copy_of_a_value",
        r#"
fn get() -> i32 { let x = 5; let r = &x; *r }
fn main() { println("{}", get()); }
"#,
    ),
    (
        "length",
        r#"
fn get() -> usize { let s = String::from("abc"); s.as_str().len() }
fn main() { println("{}", get()); }
"#,
    ),
    (
        "to_string",
        r#"
fn get() -> String { let s = String::from("abc"); s.as_str().to_string() }
fn main() { println("{}", get()); }
"#,
    ),
    (
        "clone_of_element",
        r#"
fn get() -> String {
    let mut v = Vec::new();
    v.push(String::from("a"));
    v[0].clone()
}
fn main() { println("{}", get()); }
"#,
    ),
    (
        "element_of_a_vec_of_str",
        r#"
fn get() -> str {
    let mut v = Vec::new();
    v.push("static");
    v[0]
}
fn main() { println("{}", get()); }
"#,
    ),
    (
        "first_of_a_vec_of_str",
        r#"
fn get() -> str {
    let mut v = Vec::new();
    v.push("static");
    *v.first().unwrap()
}
fn main() { println("{}", get()); }
"#,
    ),
    (
        "copied",
        r#"
fn get() -> Option<i32> {
    let mut v = Vec::new();
    v.push(1);
    match v.first() {
        Some(x) => Some(*x),
        None => None,
    }
}
fn main() { println("{}", get().unwrap()); }
"#,
    ),
    (
        "static_string",
        r#"
static NAME: str = "static";
fn get() -> str { NAME }
fn main() { println("{}", get()); }
"#,
    ),
    (
        "reference_to_a_static",
        r#"
static NUMBERS: [i32; 2] = [1, 2];
fn get() -> &i32 { &NUMBERS[0] }
fn main() { println("{}", *get()); }
"#,
    ),
    (
        "reference_to_a_const",
        r#"
const NUMBERS: [i32; 2] = [1, 2];
fn get() -> &i32 { &NUMBERS[0] }
fn main() { println("{}", *get()); }
"#,
    ),
    (
        "returns_the_owner",
        r#"
fn get() -> (String, i32) {
    let s = String::from("a");
    let n = s.as_str().len() as i32;
    (s, n)
}
fn main() { println("{}", get().0); }
"#,
    ),
    (
        "owner_and_view_together",
        r#"
struct Both { owned: String, view: str }
fn get() -> Both {
    let s = String::from("a");
    let view = s.as_str();
    Both { owned: s, view }
}
fn main() { let b = get(); println("{} {}", b.owned, b.view); }
"#,
    ),
    (
        "moved_on_and_still_alive",
        r#"
fn main() {
    let s = String::from("a");
    let r = s.as_str();
    let t = s;
    println("{} {}", r, t);
}
"#,
    ),
    (
        "moved_into_a_vec",
        r#"
fn main() {
    let mut v = Vec::new();
    let s = String::from("a");
    let r = s.as_str();
    v.push(s);
    println("{} {}", r, v.len());
}
"#,
    ),
    (
        "moved_into_a_function_that_keeps_it",
        r#"
struct Keep { s: String }
fn keep(s: String) -> Keep { Keep { s } }
fn main() {
    let s = String::from("a");
    let r = s.as_str();
    let k = keep(s);
    println("{} {}", r, k.s);
}
"#,
    ),
    (
        "moved_into_a_function_that_may_keep_it",
        r#"
fn maybe(s: String, v: &mut Vec<String>) { if v.is_empty() { v.push(s); } }
fn main() {
    let mut v = Vec::new();
    let s = String::from("a");
    let r = s.as_str();
    maybe(s, &mut v);
    println("{}", r);
}
"#,
    ),
    (
        "given_back",
        r#"
fn id(s: String) -> String { s }
fn main() {
    let mut x = String::from("a");
    x = id(x);
    println("{}", x);
}
"#,
    ),
    (
        "reference_to_a_variable_that_is_refilled",
        r#"
fn take(s: String) { println("{}", s); }
fn main() {
    let mut s = String::from("a");
    let r = &s;
    take(s);
    s = String::from("b");
    println("{}", r);
}
"#,
    ),
    (
        "moved_on_one_branch",
        r#"
fn take(s: String) { println("{}", s); }
fn main() {
    let c = true;
    let s = String::from("a");
    let r = s.as_str();
    if c { take(s); }
    if !c { println("{}", r); }
}
"#,
    ),
    (
        "dropped_on_one_branch_and_not_used_there",
        r#"
fn take(s: String) { println("{}", s); }
fn main() {
    let s = String::from("a");
    let r = s.as_str();
    if r.len() > 3 {
        take(s);
    } else {
        println("{}", r);
    }
}
"#,
    ),
    (
        "correlated_return",
        r#"
fn pick(c: bool) -> str {
    let s = String::from("a");
    let mut r = "x";
    if c { r = s.as_str(); }
    if c {
        println("{}", r);
        return "";
    }
    r
}
fn main() { println("{}", pick(false)); }
"#,
    ),
    (
        "correlated_drop",
        r#"
fn main() {
    let c = false;
    let mut r = "x";
    let s = String::from("a");
    if !c { r = s.as_str(); }
    if c {
        let _t = s;
    }
    if !c { println("{}", r); }
}
"#,
    ),
    (
        "replaced_before_use",
        r#"
fn main() {
    let mut r;
    {
        let s = String::from("a");
        r = s.as_str();
        println("{}", r);
    }
    r = "static";
    println("{}", r);
}
"#,
    ),
    (
        "replaced_on_every_branch",
        r#"
fn get(c: bool) -> str {
    let s = String::from("a");
    let mut r = s.as_str();
    println("{}", r);
    if c { r = "x"; } else { r = "y"; }
    r
}
fn main() { println("{}", get(true)); }
"#,
    ),
    (
        "changed_through_a_mutable_reference",
        r#"
fn set(r: &mut str) { *r = "static"; }
fn get() -> str {
    let s = String::from("a");
    let mut r = s.as_str();
    println("{}", r);
    set(&mut r);
    r
}
fn main() { println("{}", get()); }
"#,
    ),
    (
        "struct_changed_by_a_method",
        r#"
struct V { text: str }
impl V { fn reset(&mut self) { self.text = "static"; } }
fn get() -> V {
    let s = String::from("a");
    let mut v = V { text: s.as_str() };
    v.reset();
    v
}
fn main() { println("{}", get().text); }
"#,
    ),
    (
        "field_overwritten",
        r#"
struct V { text: str }
fn get() -> V {
    let s = String::from("a");
    let mut v = V { text: s.as_str() };
    println("{}", v.text);
    v.text = "static";
    v
}
fn main() { println("{}", get().text); }
"#,
    ),
    (
        "taken_out",
        r#"
use core::replace;
fn main() {
    let t;
    let r;
    {
        let mut s = String::from("a");
        r = s.as_str();
        t = replace(&mut s, String::new());
    }
    println("{} {}", r, t);
}
"#,
    ),
    (
        "swapped",
        r#"
use core::swap;
fn main() {
    let mut kept = String::new();
    let r;
    {
        let mut s = String::from("a");
        r = s.as_str();
        swap(&mut s, &mut kept);
    }
    println("{} {}", r, kept);
}
"#,
    ),
    (
        "forgotten",
        r#"
fn leak() -> str {
    let s = String::from("a");
    let r = s.as_str();
    forget(s);
    r
}
fn main() { println("{}", leak()); }
"#,
    ),
    (
        "into_inner",
        r#"
fn main() {
    let b = Box::new(String::from("a"));
    let r = b.as_ref().as_str();
    let s = b.into_inner();
    println("{} {}", r, s);
}
"#,
    ),
    (
        "shared_owner",
        r#"
use core::sync::Arc;
fn main() {
    let a = Arc::new(String::from("a"));
    let r;
    {
        let b = a.clone();
        r = b.as_ref().as_str();
    }
    println("{}", r);
}
"#,
    ),
    (
        "raw_pointer",
        r#"
fn get() -> str {
    let s = String::from("a");
    let p = &s as *String;
    unchecked { (*p).as_str() }
}
fn main() { let _n = get().len(); }
"#,
    ),
    (
        "unchecked_reference",
        r#"
use core::{alloc, dealloc};
fn get() -> &i32 {
    unchecked {
        let p: *i32 = alloc::<i32>(1);
        p.write(1);
        &*p
    }
}
fn main() { println("{}", *get()); }
"#,
    ),
    (
        "function_pointer",
        r#"
fn whole(s: str) -> str { s }
fn get(f: fn(str) -> str) -> str {
    let s = String::from("a");
    f(s.as_str())
}
fn main() { println("{}", get(whole).len()); }
"#,
    ),
    (
        "trait_of_a_type_parameter",
        r#"
trait Pick { fn pick(&self, s: str) -> str; }
struct Fixed;
impl Pick for Fixed { fn pick(&self, _s: str) -> str { "static" } }
fn get<P: Pick>(p: P) -> str {
    let s = String::from("a");
    p.pick(s.as_str())
}
fn main() { println("{}", get(Fixed)); }
"#,
    ),
    (
        "dyn_call",
        r#"
trait Pick { fn pick(&self, s: str) -> str; }
struct Fixed;
impl Pick for Fixed { fn pick(&self, _s: str) -> str { "static" } }
fn get(p: &dyn Pick) -> str {
    let s = String::from("a");
    p.pick(s.as_str())
}
fn main() { println("{}", get(&Fixed)); }
"#,
    ),
    (
        "callee_ignores_the_argument",
        r#"
fn fixed(_s: str) -> str { "static" }
fn get() -> str { let s = String::from("a"); fixed(s.as_str()) }
fn main() { println("{}", get()); }
"#,
    ),
    (
        "callee_may_give_either",
        r#"
fn pick(c: bool, a: str, b: str) -> str { if c { a } else { b } }
fn get() -> str { let s = String::from("a"); pick(false, s.as_str(), "static") }
fn main() { println("{}", get()); }
"#,
    ),
    (
        "callee_may_give_none",
        r#"
fn pick(c: bool, a: str) -> Option<str> { if c { Some(a) } else { None } }
fn get() -> Option<str> { let s = String::from("a"); pick(false, s.as_str()) }
fn main() { println("{}", get().is_none()); }
"#,
    ),
    (
        "callee_returns_a_stored_reference",
        r#"
struct Table { names: Vec<str> }
impl Table { fn name(&self) -> str { self.names[0] } }
fn get() -> str {
    let mut names = Vec::new();
    names.push("static");
    let t = Table { names };
    t.name()
}
fn main() { println("{}", get()); }
"#,
    ),
    (
        "callee_returns_a_borrowed_field",
        r#"
struct W { data: &Vec<i32> }
impl W { fn first(&self) -> &i32 { &self.data[0] } }
fn get(v: &Vec<i32>) -> &i32 { let w = W { data: v }; w.first() }
fn main() { let mut v = Vec::new(); v.push(1); println("{}", *get(&v)); }
"#,
    ),
    (
        "recursive_callee",
        r#"
fn last(s: str, n: i32) -> str { if n == 0 { s } else { last(s, n - 1) } }
fn main() { let s = String::from("a"); println("{}", last(s.as_str(), 2)); }
"#,
    ),
    (
        "temporary_lives_to_the_end_of_the_block",
        r#"
fn make() -> String { String::from("made") }
fn main() {
    let r = make().as_str();
    println("{}", r);
}
"#,
    ),
    (
        "temporary_in_the_same_statement",
        r#"
fn make() -> String { String::from("made") }
fn main() { println("{} {}", make().as_str(), make().as_str().trim()); }
"#,
    ),
    (
        "match_on_a_temporary",
        r#"
fn make() -> Option<String> { Some(String::from("made")) }
fn main() {
    match &make() {
        Some(s) => println("{}", s),
        None => {}
    }
}
"#,
    ),
    (
        "loop_uses_in_the_body",
        r#"
fn main() {
    for i in 0..3 {
        let s = format("{}", i);
        let r = s.as_str();
        println("{}", r);
    }
}
"#,
    ),
    (
        "loop_that_breaks_before_reuse",
        r#"
fn main() {
    let mut previous = "";
    loop {
        println("{}", previous);
        let s = String::from("a");
        previous = s.as_str();
        println("{}", previous);
        break;
    }
}
"#,
    ),
    (
        "previous_iteration_under_a_condition",
        r#"
fn main() {
    let mut previous = "";
    for i in 0..3 {
        if i == 100 { println("{}", previous); }
        let s = format("{}", i);
        previous = s.as_str();
    }
}
"#,
    ),
    (
        "used_under_an_unrelated_condition",
        r#"
fn main() {
    let c = false;
    let mut r = "x";
    {
        let s = String::from("a");
        if c { r = s.as_str(); }
    }
    if c { println("{}", r); }
}
"#,
    ),
    (
        "use_in_a_loop_under_a_condition_on_the_borrow",
        r#"
fn main() {
    let mut s = String::from("a");
    let mut r = "";
    for i in 0..3 {
        if i == 0 { r = s.as_str(); println("{}", r); }
        if i == 0 { s = String::from("b"); }
    }
    println("{}", s);
}
"#,
    ),
    (
        "borrowed_again_each_round",
        r#"
fn main() {
    let mut s = String::from("a");
    for _i in 0..3 {
        let r = s.as_str();
        println("{}", r);
        s = String::from("b");
    }
}
"#,
    ),
    (
        "panic_path",
        r#"
fn get(v: &Vec<i32>) -> &i32 {
    if v.is_empty() {
        let s = String::from("empty");
        panic("{}", s.as_str());
    }
    &v[0]
}
fn main() { let mut v = Vec::new(); v.push(1); println("{}", *get(&v)); }
"#,
    ),
    (
        "closure_kept_inside",
        r#"
fn main() {
    let s = String::from("a");
    let r = s.as_str();
    let f = || r.len();
    println("{}", f());
}
"#,
    ),
    (
        "closure_owns_its_capture",
        r#"
fn make() -> || -> usize {
    let s = String::from("a");
    || s.len()
}
fn main() { println("{}", make()()); }
"#,
    ),
    (
        "closure_over_a_parameter",
        r#"
fn make(s: &String) -> || -> usize { || s.len() }
fn main() { let s = String::from("a"); println("{}", make(&s)()); }
"#,
    ),
    (
        "closure_result_borrows_nothing_known",
        r#"
fn get() -> str {
    let f = |s: str| -> str { "static" };
    let s = String::from("a");
    f(s.as_str())
}
fn main() { println("{}", get()); }
"#,
    ),
    (
        "box_of_dyn",
        r#"
trait Show { fn show(&self) -> i32; }
struct N { n: i32 }
impl Show for N { fn show(&self) -> i32 { self.n } }
fn make() -> Box<dyn Show> { let n = N { n: 1 }; Box::new(n) }
fn main() { println("{}", make().show()); }
"#,
    ),
    (
        "dyn_of_a_parameter",
        r#"
trait Show { fn show(&self) -> i32; }
struct N { n: i32 }
impl Show for N { fn show(&self) -> i32 { self.n } }
fn make(n: &N) -> &dyn Show { n }
fn main() { let n = N { n: 1 }; println("{}", make(&n).show()); }
"#,
    ),
    (
        "iterator_over_a_parameter",
        r#"
fn first(v: &Vec<i32>) -> Option<&i32> { v.iter().next() }
fn main() { let mut v = Vec::new(); v.push(1); println("{}", *first(&v).unwrap()); }
"#,
    ),
    (
        "split_of_a_parameter",
        r#"
fn head(line: &String) -> str {
    match line.as_str().split_once(',') {
        Some((a, _)) => a,
        None => line.as_str(),
    }
}
fn main() { let l = String::from("a,b"); println("{}", head(&l)); }
"#,
    ),
    (
        "split_of_a_literal",
        r#"
fn parts() -> Vec<str> {
    let mut out = Vec::new();
    for p in "a b c".split(' ') { out.push(p); }
    out
}
fn main() { println("{}", parts().len()); }
"#,
    ),
    (
        "vec_of_views_of_a_parameter",
        r#"
fn words(s: str) -> Vec<str> { s.split(' ').collect() }
fn main() { let s = String::from("a b"); println("{}", words(s.as_str()).len()); }
"#,
    ),
    (
        "map_value_copied",
        r#"
fn get() -> i32 {
    let mut m: Map<i32, i32> = Map::new();
    m.insert(1, 2);
    *m.get(&1).unwrap()
}
fn main() { println("{}", get()); }
"#,
    ),
    (
        "map_value_used_locally",
        r#"
fn main() {
    let mut m: Map<i32, String> = Map::new();
    m.insert(1, String::from("one"));
    let r = m.get(&1).unwrap();
    println("{}", r);
}
"#,
    ),
    (
        "push_after_borrow",
        r#"
fn main() {
    let mut v = Vec::new();
    v.push(1);
    let r = &v[0];
    v.push(2);
    println("{}", v.len());
}
"#,
    ),
    (
        "replace_a_field",
        r#"
struct P { name: String }
fn main() {
    let mut p = P { name: String::from("a") };
    let r = &p;
    p.name = String::from("b");
    println("{}", r.name);
}
"#,
    ),
    (
        "destructured",
        r#"
struct P { a: String, b: i32 }
fn main() {
    let p = P { a: String::from("a"), b: 1 };
    let P { a, b } = p;
    let r = a.as_str();
    println("{} {}", r, b);
}
"#,
    ),
    (
        "matched_by_value",
        r#"
fn main() {
    let o = Some(String::from("a"));
    match o {
        Some(s) => println("{}", s.as_str()),
        None => {}
    }
}
"#,
    ),
    (
        "reinitialised_after_a_move",
        r#"
fn take(s: String) { println("{}", s); }
fn main() {
    let mut s = String::from("a");
    take(s);
    s = String::from("b");
    let r = s.as_str();
    println("{}", r);
}
"#,
    ),
    (
        "reference_returned_and_used_while_alive",
        r#"
fn id(s: &String) -> &String { s }
fn main() {
    let s = String::from("a");
    let r = id(&s);
    println("{}", r);
}
"#,
    ),
    (
        "outer_value_from_an_inner_scope",
        r#"
fn main() {
    let s = String::from("a");
    let r;
    { let t = &s; r = t.as_str(); }
    println("{}", r);
}
"#,
    ),
    (
        "reference_that_is_not_used_again",
        r#"
fn take(s: String) { println("{}", s); }
fn main() {
    let s = String::from("a");
    let r = s.as_str();
    println("{}", r);
    take(s);
}
"#,
    ),
    (
        "loads_of_the_same_length",
        r#"
fn main() {
    let r;
    { let s = String::from("abc"); r = s.as_str(); }
    println("{}", r.len());
}
"#,
    ),
    (
        "mutable_use_while_alive",
        r#"
fn bump(n: &mut i32) { *n += 1; }
fn get() -> i32 { let mut n = 1; let r = &mut n; bump(r); n }
fn main() { println("{}", get()); }
"#,
    ),
    (
        "reborrow_of_a_mutable_parameter",
        r#"
struct C { n: i32 }
fn inner(c: &mut C) -> &mut i32 { &mut c.n }
fn main() { let mut c = C { n: 1 }; *inner(&mut c) += 1; println("{}", c.n); }
"#,
    ),
    (
        "array_copied_out",
        r#"
fn get() -> [i32; 2] { let a = [1, 2]; a }
fn main() { println("{}", get()[1]); }
"#,
    ),
    (
        "guard_dropped_at_the_end",
        r#"
use core::sync::Mutex;
fn main() {
    let m = Mutex::new(1);
    let n = *m.lock();
    *m.lock() += n;
    println("{}", *m.lock());
}
"#,
    ),
    (
        "deferred_use_while_alive",
        r#"
fn main() {
    let s = String::from("a");
    let r = s.as_str();
    defer println("{}", r);
    println("body");
}
"#,
    ),
    (
        "values_computed_from_locals",
        r#"
fn total() -> i32 {
    let mut v = Vec::new();
    v.push(1);
    v.push(2);
    let mut sum = 0;
    for x in &v { sum += *x; }
    for x in v.iter() { sum += *x; }
    match v.last() {
        Some(x) => return sum + *x,
        None => {}
    }
    sum
}
fn main() { println("{}", total()); }
"#,
    ),
    (
        "literals_from_a_match_on_a_local",
        r#"
fn kind() -> str {
    let s = String::from("a");
    match s.as_str() {
        "a" => "first",
        other => {
            println("{}", other);
            "rest"
        }
    }
}
fn main() { println("{}", kind()); }
"#,
    ),
    (
        "owned_fields",
        r#"
struct Config { name: String, parts: Vec<String> }
fn build() -> Config {
    let name = String::from("a b");
    let mut parts = Vec::new();
    for p in name.as_str().split(' ') { parts.push(p.to_string()); }
    Config { name, parts }
}
fn main() { let c = build(); println("{} {}", c.name, c.parts.len()); }
"#,
    ),
    (
        "boxed_and_returned",
        r#"
struct Node { next: Option<Box<Node>>, name: String }
fn build() -> Node {
    let tail = Node { next: None, name: String::from("t") };
    Node { next: Some(Box::new(tail)), name: String::from("h") }
}
fn main() { let n = build(); println("{}", n.name); }
"#,
    ),
    (
        "walking_a_list",
        r#"
struct Node { next: Option<Box<Node>>, n: i32 }
fn last(node: &Node) -> &i32 {
    let mut at = node;
    loop {
        match &at.next {
            Some(next) => at = next.as_ref(),
            None => return &at.n,
        }
    }
}
fn main() { let n = Node { next: None, n: 3 }; println("{}", *last(&n)); }
"#,
    ),
    (
        "longest_of_parameters",
        r#"
fn longest(words: &Vec<String>) -> str {
    let mut best = "";
    for w in words.iter() {
        if w.len() > best.len() { best = w.as_str(); }
    }
    best
}
fn main() { let mut v = Vec::new(); v.push(String::from("a")); println("{}", longest(&v)); }
"#,
    ),
    (
        "empty_slices",
        r#"
struct Desc { view_formats: [u32], names: [str] }
fn new_desc() -> Desc { Desc { view_formats: [].as_slice(), names: [].as_slice() } }
fn none(n: i32) -> [i32] {
    match n {
        0 => [].as_slice(),
        _ => {
            let empty: [i32; 0] = [];
            empty.as_slice()
        }
    }
}
fn main() { println("{} {}", new_desc().names.len(), none(1).len()); }
"#,
    ),
    (
        "box_that_becomes_a_dyn_box_that_is_kept",
        r#"
trait Super { fn a(&self) -> i32; }
trait Sub: Super {}
struct S { n: i32 }
impl Super for S { fn a(&self) -> i32 { self.n } }
impl Sub for S {}

fn keep(x: Box<dyn Super>) -> Box<dyn Super> { x }
fn main() {
    let b: Box<S> = Box::new(S { n: 1 });
    let inner: &S = b.as_ref();
    let held: Box<dyn Super> = b;
    println("{} {}", inner.n, inner.a());
    let again = keep(held);
    println("{} {}", inner.n, again.a());
}
"#,
    ),
    (
        "box_whose_reference_is_replaced",
        r#"
struct View { r: &i32 }
trait Get { fn get(&self) -> i32; }
impl Get for View { fn get(&self) -> i32 { *self.r } }
static ZERO: i32 = 0;

fn reset(v: &mut View) { v.r = &ZERO; }
fn field() -> Box<View> { let n = 1; let mut b = Box::new(View { r: &n }); b.r = &ZERO; b }
fn whole() -> Box<View> { let n = 1; let mut b = Box::new(View { r: &n }); *b = View { r: &ZERO }; b }
fn as_mut() -> Box<View> { let n = 1; let mut b = Box::new(View { r: &n }); reset(b.as_mut()); b }
fn reborrow() -> Box<View> { let n = 1; let mut b = Box::new(View { r: &n }); reset(&mut *b); b }
fn lent() -> Box<View> { let n = 1; let mut b = Box::new(View { r: &n }); let m = &mut b; m.r = &ZERO; b }
fn fix(mut b: Box<View>) -> Box<View> { b.r = &ZERO; b }
fn given() -> Box<View> { let n = 1; fix(Box::new(View { r: &n })) }
fn main() {
    println("{} {} {}", field().get(), whole().get(), as_mut().get());
    println("{} {} {}", reborrow().get(), lent().get(), given().get());
}
"#,
    ),
    (
        "a_cell_that_was_set",
        r#"
use core::Cell;
fn pick(k: &i32) -> Cell<&i32> {
    let n = *k;
    let c = Cell::new(&n);
    c.set(k);
    c
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.get());
}
"#,
    ),
    (
        "a_boxed_cell_that_was_set",
        r#"
use core::Cell;
fn pick(k: &i32) -> Box<Cell<&i32>> {
    let n = *k;
    let c = Box::new(Cell::new(&n));
    c.set(k);
    c
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.get());
}
"#,
    ),
    (
        "a_cell_read_after_it_was_set",
        r#"
use core::Cell;
fn pick(k: &i32) -> &i32 {
    let n = *k;
    let c = Cell::new(&n);
    c.set(k);
    c.get()
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got);
}
"#,
    ),
    (
        "a_cell_replaced_through_a_reference",
        r#"
use core::Cell;
fn pick(k: &i32) -> Cell<&i32> {
    let n = *k;
    let c = Cell::new(&n);
    let other = &c;
    let _old = other.replace(k);
    c
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.get());
}
"#,
    ),
    (
        "a_cell_given_to_a_function",
        r#"
use core::Cell;
fn put(c: &Cell<&i32>, r: &i32) { c.set(r); }
fn pick(k: &i32) -> Cell<&i32> {
    let n = *k;
    let c = Cell::new(&n);
    put(&c, k);
    c
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.get());
}
"#,
    ),
    (
        "a_cell_given_as_a_type_parameter",
        r#"
use core::Cell;
trait Put { fn put(&self, r: &i32); }
struct Holder { c: Cell<&i32> }
impl Put for Cell<&i32> { fn put(&self, r: &i32) { self.set(r); } }
fn put<T: Put>(c: &T, r: &i32) { c.put(r); }
fn pick(k: &i32) -> Cell<&i32> {
    let n = *k;
    let c = Cell::new(&n);
    put(&c, k);
    c
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.get());
}
"#,
    ),
    (
        "a_struct_with_a_cell",
        r#"
use core::Cell;
struct Holder { c: Cell<&i32> }
fn pick(k: &i32) -> Holder {
    let n = *k;
    let h = Holder { c: Cell::new(&n) };
    h.c.set(k);
    h
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.c.get());
}
"#,
    ),
    (
        "a_struct_that_lends_its_cell",
        r#"
use core::Cell;
struct Holder { c: Cell<&i32> }
impl Holder { fn put(&self, r: &i32) { self.c.set(r); } }
fn pick(k: &i32) -> Holder {
    let n = *k;
    let h = Holder { c: Cell::new(&n) };
    h.put(k);
    h
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.c.get());
}
"#,
    ),
    (
        "an_enum_with_a_cell",
        r#"
use core::Cell;
fn pick(k: &i32) -> Option<Cell<&i32>> {
    let n = *k;
    let h = Some(Cell::new(&n));
    if let Some(c) = &h { c.set(k); }
    h
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.unwrap().get());
}
"#,
    ),
    (
        "an_array_of_cells",
        r#"
use core::Cell;
fn pick(k: &i32) -> [Cell<&i32>; 1] {
    let n = *k;
    let a = [Cell::new(&n)];
    a[0].set(k);
    a
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got[0].get());
}
"#,
    ),
    (
        "a_vec_of_cells",
        r#"
use core::Cell;
fn pick(k: &i32) -> Vec<Cell<&i32>> {
    let n = *k;
    let mut v = Vec::new();
    v.push(Cell::new(&n));
    v[0].set(k);
    v
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got[0].get());
}
"#,
    ),
    (
        "a_tuple_with_a_cell",
        r#"
use core::Cell;
fn pick(k: &i32) -> (Cell<&i32>, i32) {
    let n = *k;
    let t = (Cell::new(&n), 1);
    t.0.set(k);
    t
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.0.get());
}
"#,
    ),
    (
        "a_cell_whose_reference_is_kept",
        r#"
use core::Cell;
struct Keep { c: &Cell<&i32> }
fn pick(k: &i32) -> Cell<&i32> {
    let n = *k;
    let c = Cell::new(&n);
    let h = Keep { c: &c };
    h.c.set(k);
    c
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.get());
}
"#,
    ),
    (
        "a_cell_that_moved_and_was_set",
        r#"
use core::Cell;
fn pick(k: &i32) -> Cell<&i32> {
    let n = *k;
    let c = Cell::new(&n);
    let d = c;
    d.set(k);
    d
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.get());
}
"#,
    ),
    (
        "a_cell_that_no_longer_points_at_a_moved_value",
        r#"
use core::Cell;
fn take(_s: String) {}
fn main() {
    let s = String::from("one");
    let c = Cell::new(s.as_str());
    c.set("two");
    take(s);
    println("{}", c.get());
}
"#,
    ),
    (
        "a_mutex",
        r#"
use core::sync::Mutex;
fn pick(k: &i32) -> Mutex<&i32> {
    let n = *k;
    let m = Mutex::new(&n);
    { *m.lock() = k; }
    m
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", **got.lock());
}
"#,
    ),
    (
        "a_boxed_mutex",
        r#"
use core::sync::Mutex;
fn pick(k: &i32) -> Box<Mutex<&i32>> {
    let n = *k;
    let m = Box::new(Mutex::new(&n));
    { *m.lock() = k; }
    m
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", **got.lock());
}
"#,
    ),
    (
        "a_rwlock",
        r#"
use core::sync::RwLock;
fn pick(k: &i32) -> RwLock<&i32> {
    let n = *k;
    let m = RwLock::new(&n);
    { *m.write() = k; }
    m
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", **got.read());
}
"#,
    ),
    (
        "a_type_that_writes_through_shared_self",
        r#"
struct Mine { r: &i32 }
impl Mine {
    fn set(&self, r: &i32) { unchecked { (&self.r as *&i32).write(r) } }
}
fn pick(k: &i32) -> Mine {
    let n = *k;
    let m = Mine { r: &n };
    m.set(k);
    m
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.r);
}
"#,
    ),
    (
        "a_boxed_type_that_writes_through_shared_self",
        r#"
struct Mine { r: &i32 }
impl Mine {
    fn set(&self, r: &i32) { unchecked { (&self.r as *&i32).write(r) } }
}
fn pick(k: &i32) -> Box<Mine> {
    let n = *k;
    let m = Box::new(Mine { r: &n });
    m.set(k);
    m
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.r);
}
"#,
    ),
    (
        "a_field_of_a_type_that_writes_through_shared_self",
        r#"
struct Mine { r: &i32 }
impl Mine {
    fn set(&self, r: &i32) { unchecked { (&self.r as *&i32).write(r) } }
}
fn pick(k: &i32) -> &i32 {
    let n = *k;
    let m = Mine { r: &n };
    m.set(k);
    m.r
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got);
}
"#,
    ),
    (
        "a_struct_of_a_type_that_writes_through_shared_self",
        r#"
struct Mine { r: &i32 }
impl Mine {
    fn set(&self, r: &i32) { unchecked { (&self.r as *&i32).write(r) } }
}
struct Holder { m: Mine }
fn pick(k: &i32) -> Holder {
    let n = *k;
    let h = Holder { m: Mine { r: &n } };
    h.m.set(k);
    h
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.m.r);
}
"#,
    ),
    (
        "a_dyn_box_that_writes_through_shared_self",
        r#"
struct Mine { r: &i32 }
impl Mine {
    fn set(&self, r: &i32) { unchecked { (&self.r as *&i32).write(r) } }
}
trait Put { fn put(&self, r: &i32); fn get(&self) -> i32; }
impl Put for Mine { fn put(&self, r: &i32) { self.set(r); } fn get(&self) -> i32 { *self.r } }
fn pick(k: &i32) -> Box<dyn Put> {
    let n = *k;
    let m: Box<dyn Put> = Box::new(Mine { r: &n });
    m.put(k);
    m
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", got.get());
}
"#,
    ),
    (
        "a_reference_taken_from_a_dyn_box",
        r#"
struct Mine { r: &i32 }
impl Mine {
    fn set(&self, r: &i32) { unchecked { (&self.r as *&i32).write(r) } }
}
trait Put { fn put(&self, r: &i32); fn get(&self) -> i32; }
impl Put for Mine { fn put(&self, r: &i32) { self.set(r); } fn get(&self) -> i32 { *self.r } }
fn pick(k: &i32) -> Box<dyn Put> {
    let n = *k;
    let m: Box<dyn Put> = Box::new(Mine { r: &n });
    let inner: &dyn Put = &*m;
    inner.put(k);
    m
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", got.get());
}
"#,
    ),
    (
        "a_dyn_box_in_a_struct",
        r#"
struct Mine { r: &i32 }
impl Mine {
    fn set(&self, r: &i32) { unchecked { (&self.r as *&i32).write(r) } }
}
trait Put { fn put(&self, r: &i32); fn get(&self) -> i32; }
impl Put for Mine { fn put(&self, r: &i32) { self.set(r); } fn get(&self) -> i32 { *self.r } }
struct Holder { m: Box<dyn Put> }
fn pick(k: &i32) -> Holder {
    let n = *k;
    let h = Holder { m: Box::new(Mine { r: &n }) };
    h.m.put(k);
    h
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", got.m.get());
}
"#,
    ),
    (
        "a_dyn_box_changed_by_a_method",
        r#"
trait Put { fn put(&mut self, r: &i32); fn get(&self) -> i32; }
struct View { r: &i32 }
impl Put for View { fn put(&mut self, r: &i32) { self.r = r; } fn get(&self) -> i32 { *self.r } }
fn pick(k: &i32) -> Box<dyn Put> {
    let n = *k;
    let mut m: Box<dyn Put> = Box::new(View { r: &n });
    m.put(k);
    m
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", got.get());
}
"#,
    ),
    (
        "a_dyn_box_given_to_a_function",
        r#"
trait Put { fn put(&mut self, r: &i32); fn get(&self) -> i32; }
struct View { r: &i32 }
impl Put for View { fn put(&mut self, r: &i32) { self.r = r; } fn get(&self) -> i32 { *self.r } }
fn change(m: &mut Box<dyn Put>, r: &i32) { m.put(r); }
fn pick(k: &i32) -> Box<dyn Put> {
    let n = *k;
    let mut m: Box<dyn Put> = Box::new(View { r: &n });
    change(&mut m, k);
    m
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", got.get());
}
"#,
    ),
    (
        "a_dyn_box_that_moved_and_was_changed",
        r#"
struct Mine { r: &i32 }
impl Mine {
    fn set(&self, r: &i32) { unchecked { (&self.r as *&i32).write(r) } }
}
trait Put { fn put(&self, r: &i32); fn get(&self) -> i32; }
impl Put for Mine { fn put(&self, r: &i32) { self.set(r); } fn get(&self) -> i32 { *self.r } }
fn pick(k: &i32) -> Box<dyn Put> {
    let n = *k;
    let m: Box<dyn Put> = Box::new(Mine { r: &n });
    let other = m;
    other.put(k);
    other
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", got.get());
}
"#,
    ),
    (
        "a_box_changed_by_a_method",
        r#"
trait Put { fn put(&mut self, r: &i32); fn get(&self) -> i32; }
struct View { r: &i32 }
impl Put for View { fn put(&mut self, r: &i32) { self.r = r; } fn get(&self) -> i32 { *self.r } }
fn pick(k: &i32) -> Box<View> {
    let n = *k;
    let mut b = Box::new(View { r: &n });
    b.put(k);
    b
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.r);
}
"#,
    ),
    (
        "a_raw_write_into_a_box",
        r#"
struct View { r: &i32 }
fn pick(k: &i32) -> Box<View> {
    let n = *k;
    let b = Box::new(View { r: &n });
    unchecked { (&b.r as *&i32).write(k) }
    b
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.r);
}
"#,
    ),
    (
        "a_raw_write_into_a_local",
        r#"
struct View { r: &i32 }
fn pick(k: &i32) -> View {
    let n = *k;
    let v = View { r: &n };
    unchecked { (&v.r as *&i32).write(k) }
    v
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.r);
}
"#,
    ),
    (
        "swapped_fields",
        r#"
use core::swap;
use core::replace;
struct View { r: &i32 }
fn pick(k: &i32) -> View {
    let n = *k;
    let mut v = View { r: &n };
    let mut other = k;
    swap(&mut v.r, &mut other);
    v
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.r);
}
"#,
    ),
    (
        "swapped_values",
        r#"
use core::swap;
use core::replace;
struct View { r: &i32 }
fn pick(k: &i32) -> View {
    let n = *k;
    let mut v = View { r: &n };
    let mut w = View { r: k };
    swap(&mut v, &mut w);
    v
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.r);
}
"#,
    ),
    (
        "a_replaced_value",
        r#"
use core::swap;
use core::replace;
struct View { r: &i32 }
fn pick(k: &i32) -> View {
    let n = *k;
    let mut v = View { r: &n };
    let _old = replace(&mut v, View { r: k });
    v
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.r);
}
"#,
    ),
    (
        "a_replaced_box_content",
        r#"
use core::swap;
use core::replace;
struct View { r: &i32 }
fn pick(k: &i32) -> Box<View> {
    let n = *k;
    let mut b = Box::new(View { r: &n });
    let _old = replace(b.as_mut(), View { r: k });
    b
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.r);
}
"#,
    ),
    (
        "a_taken_option",
        r#"
fn pick(k: &i32) -> Option<&i32> {
    let n = *k;
    let mut o = Some(&n);
    let _old = o.take();
    o = Some(k);
    o
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.unwrap());
}
"#,
    ),
    (
        "a_closure_with_a_reference_to_a_cell",
        r#"
use core::Cell;
fn pick(k: &i32) -> Cell<&i32> {
    let n = *k;
    let c = Cell::new(&n);
    let r = &c;
    let put = || r.set(k);
    put();
    c
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.get());
}
"#,
    ),
    (
        "a_closure_with_a_mutable_reference",
        r#"
struct View { r: &i32 }
fn pick(k: &i32) -> View {
    let n = *k;
    let mut v = View { r: &n };
    let m = &mut v;
    let mut put = || { m.r = k; };
    put();
    v
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.r);
}
"#,
    ),
    (
        "a_mutable_reference_kept_in_a_struct",
        r#"
struct View { r: &i32 }
struct Keep { v: &mut View }
fn pick(k: &i32) -> View {
    let n = *k;
    let mut v = View { r: &n };
    let h = Keep { v: &mut v };
    h.v.r = k;
    v
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.r);
}
"#,
    ),
    (
        "a_mutable_reference_kept_in_a_box",
        r#"
struct View { r: &i32 }
struct Keep { v: &mut Box<View> }
fn pick(k: &i32) -> Box<View> {
    let n = *k;
    let mut b = Box::new(View { r: &n });
    let h = Keep { v: &mut b };
    h.v.r = k;
    b
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.r);
}
"#,
    ),
    (
        "a_later_turn_of_a_loop",
        r#"
fn pick(k: &i32) -> &i32 {
    let n = *k;
    let mut r = &n;
    let mut i = 0;
    while i < 3 {
        if i == 2 { r = k; }
        i += 1;
    }
    r
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got);
}
"#,
    ),
    (
        "a_value_assigned_in_a_loop",
        r#"
struct View { r: &i32 }
fn pick(k: &i32) -> View {
    let n = *k;
    let mut v = View { r: &n };
    for _ in 0..3 { v = View { r: k }; }
    v
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got.r);
}
"#,
    ),
    (
        "a_reference_to_a_static",
        r#"
static ZERO: i32 = 0;
fn pick(k: &i32) -> &i32 {
    let n = *k;
    let mut r = &n;
    r = &ZERO;
    r
}
fn main() {
    let k = 5;
    let got = pick(&k);
    println("{}", *got);
}
"#,
    ),
];

/// The `(line, kind)` pairs a program marks.
fn marked(program: &str) -> Vec<(usize, char)> {
    let lines = program.lines().enumerate();
    lines.filter_map(|(i, line)| Some((i + 1, line.split_once("//!")?.1.chars().next()?))).collect()
}

/// The `(line, kind)` pairs that are reported: every error, and every warning of the check.
fn reported(ws: &Workspace, engine: &Engine, program: &str) -> (Vec<(usize, char)>, String) {
    ws.write("src/main.ebe", program);
    engine.sync_disk();
    let mut out = Vec::new();
    let mut all = String::new();
    for d in engine.diagnostics(View::Disk).into_values().flatten() {
        let line = program[..d.span.0 as usize].matches('\n').count() + 1;
        all.push_str(&format!("  {line}: {:?}: {}\n", d.severity, d.message));
        if d.severity == Severity::Error {
            out.push((line, 'e'));
        } else if d.code == Some(Code::DanglingReference) {
            out.push((line, 'w'));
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
fn returned_references_to_locals_are_errors() {
    check(RETURNED);
}

#[test]
fn uses_after_a_move_or_drop_are_warnings() {
    check(USED);
}

#[test]
fn nothing_is_reported_without_proof() {
    check(SILENT);
}

#[test]
fn the_warning_has_a_level() {
    let program = r#"fn main() {
    let r;
    { let s = String::from("x"); r = s.as_str(); }
    #[allow(dangling-reference)]
    println("{}", r);
    println("{}", r);
}
"#;
    let ws = Workspace::single(program);
    let engine = ws.engine();
    let (found, all) = reported(&ws, &engine, program);
    assert_eq!(found, [(6, 'w')], "{all}");
    ws.write("ebe.toml", "[package]\nname = \"app\"\n\n[lints]\ndangling-reference = \"deny\"\n");
    engine.sync_disk();
    assert!(engine.build().has_errors());
}

/// What another file's function does with its argument is seen, through a function of a third
/// file, and seen again after an edit, while the files that call it are not checked again.
#[test]
fn a_callee_in_another_package() {
    let keeps = "pub fn first(s: str) -> str {\n    s[0..1]\n}\n";
    let drops = "pub fn first(s: str) -> str {\n    let _n = s.len();\n    \"x\"\n}\n";
    let ws = Workspace::new(&[
        (
            "src/main.ebe",
            "use app::text;\n\nfn bad() -> str {\n    let s = String::from(\"a b\");\n    text::head(s.as_str())\n}\n\nfn main() { println(\"{}\", bad()); }\n",
        ),
        (
            "src/text/text.ebe",
            "use app::cut;\n\npub fn head(s: str) -> str {\n    cut::first(s)\n}\n",
        ),
        ("src/cut/cut.ebe", keeps),
    ]);
    let engine = ws.engine();
    let errors = |engine: &Engine| {
        let all = engine.diagnostics(View::Disk).into_values().flatten();
        all.filter(|d| d.severity == Severity::Error).count()
    };
    assert_eq!(errors(&engine), 1);
    assert!(engine.build().has_errors());
    for (source, expected) in [(drops, 0), (keeps, 1)] {
        engine.reset_counters();
        ws.write("src/cut/cut.ebe", source);
        engine.sync_disk();
        assert_eq!(errors(&engine), expected);
        // none when the file is back to a content that was checked before
        assert!(engine.counters().checked <= 1, "only the edited file is checked again");
    }
}

#[test]
fn only_the_core_library_declares_where_a_result_points() {
    let program = r#"struct S;
impl S {
    #[points_into_self]
    fn get(&self) -> i32 { 1 } //!e
}
fn main() { println("{}", S.get()); }
"#;
    let ws = Workspace::single(program);
    let engine = ws.engine();
    let (found, all) = reported(&ws, &engine, program);
    assert_eq!(found, [(4, 'e')], "{all}");
}
