//! Programs that used to corrupt memory, crash the compiler or silently compute the wrong
//! thing. Each test pins the diagnostic that closes the hole; the holes closed by how a
//! program behaves are tested in `tests/lang/src/soundness`.

mod common;

use common::errors;

fn assert_contains(output: &str, needle: &str) {
    assert!(output.contains(needle), "expected `{needle}` in:\n{output}");
}

// --- holes reachable from safe code -----------------------------------------------------------

#[test]
fn repeat_expression_needs_a_copy_element() {
    let out = errors(
        r#"
fn main() {
    let ok = [0; 4];
    let bad = [String::new(); 4];
}
"#,
    );
    assert_contains(
        &out,
        ":4: Error: cannot repeat a value of non-copy type `String`; `[value; N]` copies the value",
    );
    assert_eq!(out.matches("Error").count(), 1, "{out}");
}

#[test]
fn indexing_respects_mutability() {
    let out = errors(
        r#"
fn through_ref(v: &Vec<i32>) { v[0] = 1; }
fn through_mut(v: &mut Vec<i32>) { v[0] = 1; }
fn through_view(s: [i32]) { s[0] = 9; }

struct Grid { cells: Vec<i32> }

fn main() {
    let v: Vec<i32> = Vec::new();
    v[0] = 1;
    let mut w: Vec<i32> = Vec::new();
    w[0] = 1;
    let p = &mut w[0];
    let q = &mut v[0];
    "abc".bytes()[0] = 65u8;
    let g = Grid { cells: Vec::new() };
    g.cells[0] = 1;
    let mut a = [1, 2, 3];
    a[0] = 5;
    a.as_slice()[0] = 5;
}
"#,
    );
    assert_contains(&out, ":2: Error: cannot assign to data behind a `&` reference; use `&mut`");
    assert_contains(
        &out,
        ":4: Error: cannot assign to data behind a `[T]` view; only a `[mut T]` can be written through",
    );
    assert_contains(&out, ":10: Error: cannot assign to `v`: it is not declared `mut`");
    assert_contains(&out, ":14: Error: cannot borrow as mutable `v`: it is not declared `mut`");
    assert_contains(
        &out,
        ":15: Error: cannot assign to data behind a `[T]` view; only a `[mut T]` can be written through",
    );
    assert_contains(&out, ":17: Error: cannot assign to `g`: it is not declared `mut`");
    assert_contains(
        &out,
        ":20: Error: cannot assign to data behind a `[T]` view; only a `[mut T]` can be written through",
    );
    assert_eq!(out.matches("Error").count(), 7, "{out}");
}

#[test]
fn mutable_iteration_respects_mutability() {
    let out = errors(
        r#"
fn through_ref(v: &Vec<i32>) { for x in &mut v { *x = 1; } }
fn through_mut(v: &mut Vec<i32>) { for x in &mut v { *x = 1; } }
fn through_view(s: [i32]) { for x in &mut s { *x = 1; } }

fn main() {
    let v: Vec<i32> = Vec::new();
    for x in &mut v { *x = 1; }
    let mut w: Vec<i32> = Vec::new();
    for x in &mut w { *x = 1; }
    let a = [1, 2, 3];
    for x in &mut a { *x = 1; }
    for x in &v { println("{}", x); }
}
"#,
    );
    assert_contains(
        &out,
        ":2: Error: cannot borrow as mutable data behind a `&` reference; use `&mut`",
    );
    assert_contains(
        &out,
        ":4: Error: cannot borrow as mutable data behind a `[T]` view; only a `[mut T]` can be written through",
    );
    assert_contains(&out, ":8: Error: cannot borrow as mutable `v`: it is not declared `mut`");
    assert_contains(&out, ":12: Error: cannot borrow as mutable `a`: it is not declared `mut`");
    assert_eq!(out.matches("Error").count(), 4, "{out}");
}

#[test]
fn patterns_cannot_read_private_fields() {
    let out = errors(
        r#"
fn main() {
    let v: Vec<i32> = Vec::new();
    match &v {
        Vec { ptr, .. } => {}
    }
}
"#,
    );
    assert_contains(&out, ":5: Error: field `ptr` of `Vec` is private");
}

#[test]
fn a_type_with_a_destructor_is_not_cloned_structurally() {
    let out = errors(
        r#"
struct Handle { p: *u8 }

impl Drop for Handle {
    fn drop(&mut self) {}
}

struct Holder { h: Handle }

fn main() {
    let h = Handle { p: null() };
    let a = h.clone();
    let holder = Holder { h: Handle { p: null() } };
    let b = holder.clone();
    let mut v: Vec<Handle> = Vec::new();
    let c = v.clone();
    let n = 5i32.clone();
    let s = String::from("a").clone();
}
"#,
    );
    let why = "`Handle` has a destructor and no `impl Clone`";
    assert_contains(&out, &format!(":12: Error: cannot clone a value of type `Handle`: {why}"));
    assert_contains(&out, &format!(":14: Error: cannot clone a value of type `Holder`: {why}"));
    assert_contains(
        &out,
        &format!(":16: Error: cannot clone a value of type `Vec<Handle>`: {why}"),
    );
    assert_eq!(out.matches("Error").count(), 3, "{out}");
}

#[test]
fn generic_code_cannot_clone_a_destructor_type_either() {
    let out = errors(
        r#"
struct Handle { p: *u8 }

impl Drop for Handle {
    fn drop(&mut self) {}
}

fn dup<T>(x: &T) -> T { x.clone() }

fn main() {
    let h = Handle { p: null() };
    let d = dup(&h);
}
"#,
    );
    assert_contains(
        &out,
        "cannot clone a value of type `Handle`: `Handle` has a destructor and no `impl Clone`",
    );
}

#[test]
fn destructors_cannot_be_called_explicitly() {
    let out = errors(
        r#"
struct Handle { p: *u8 }

impl Drop for Handle {
    fn drop(&mut self) {}
}

fn main() {
    let mut h = Handle { p: null() };
    h.drop();
    Handle::drop(&mut h);
    let f = Handle::drop;
}
"#,
    );
    let msg = "Error: the destructor of `Handle` cannot be called explicitly; it runs when the value goes out of scope";
    assert_contains(&out, &format!(":10: {msg}"));
    assert_contains(&out, &format!(":11: {msg}"));
    assert_contains(&out, &format!(":12: {msg}"));
}

#[test]
fn extend_copy_is_unchecked() {
    let out = errors(
        r#"
fn main() {
    let mut v: Vec<String> = Vec::new();
    let w: Vec<String> = Vec::new();
    v.extend_copy(w.as_slice());
}
"#,
    );
    assert_contains(&out, ":5: Error: calling unchecked function `extend_copy`");
}

#[test]
fn a_value_cannot_be_moved_twice_in_one_statement() {
    let out = errors(
        r#"
struct D { id: i32, name: String }
struct Pair { a: D, b: D }
enum E { Two(D, D) }
fn make(id: i32) -> D { D { id, name: String::new() } }
fn take2(_a: D, _b: D) {}
fn take_id(_a: D, id: i32) -> i32 { id }
fn dupe<T>(t: T) -> (T, T) { (t, t) }

fn main() {
    let a = make(1);
    take2(a, a);
    let b = make(2);
    let _t = (b, b);
    let c = make(3);
    let _p = Pair { a: c, b: c };
    let d = make(4);
    let _e = E::Two(d, d);
    let e = make(5);
    let _arr = [e, e];
    let f = make(6);
    let other = make(7);
    let _three = [f, other, f];
    let g = [make(8)];
    let _nested = [g, g];
    let h = make(9);
    let _id = take_id(h, h.id);
    let call = |x: D, y: D| x.id + y.id;
    let i = make(10);
    let _sum = call(i, i);
    let _pair = dupe(String::new());
}
"#,
    );
    for (line, name) in [
        (8, "t"),
        (12, "a"),
        (14, "b"),
        (16, "c"),
        (18, "d"),
        (20, "e"),
        (23, "f"),
        (25, "g"),
        (27, "h"),
        (30, "i"),
    ] {
        assert_contains(
            &out,
            &format!(
                "src/main.ebe:{line}: Error: use of moved value `{name}`\n\
                 \x20 note at line {line}: the value was moved here\n"
            ),
        );
    }
    assert_eq!(out.matches("Error").count(), 10, "{out}");
}

#[test]
fn copies_and_single_moves_in_one_statement_are_accepted() {
    let out = common::run(
        r#"
#[copy]
struct C { id: i32 }
struct D { id: i32, name: String }
struct Pair<T> { a: T, b: T }
enum E<T> { Two(T, T) }
fn make(id: i32) -> D { D { id, name: String::new() } }
fn take2<T>(_a: T, _b: T) {}
fn first(a: D, _b: D) -> D { a }
fn take_id(_a: D, id: i32) -> i32 { id }

fn main() {
    let c = C { id: 1 };
    take2(c, c);
    let _t = (c, c);
    let _p = Pair { a: c, b: c };
    let _e = E::Two(c, c);
    let _arr = [c, c, c];
    let mut d = make(1);
    let other = make(2);
    d = first(d, other);
    let d2 = make(3);
    let both = (d, d2);
    let e = make(4);
    // the read comes before the move
    let id = take_id(e, 7) + both.0.id + both.1.id;
    let s = String::from("abc");
    let with_len = (s.len(), s);
    let mut i = 0;
    while i < 2 {
        let each = make(i);
        take2(each, make(9));
        i += 1;
    }
    println("{} {} {}", id, with_len.0, with_len.1);
}
"#,
    );
    assert_eq!(out.stdout, "11 3 abc\n");
}

// --- compiler crashes and hangs ---------------------------------------------------------------

#[test]
fn a_type_containing_itself_through_a_generic_is_rejected() {
    let out = errors(
        r#"
struct Node { value: i32, next: Option<Node> }

struct Pair<A, B> { a: A, b: B }
struct Tree { kids: Pair<i32, Pair<Tree, i32>> }

struct Fine { next: Vec<Fine>, other: Option<i32>, more: Option<Vec<Fine>> }

fn main() {}
"#,
    );
    assert_contains(&out, ":2: Error: type `Node` contains itself by value");
    assert_contains(&out, ":5: Error: type `Tree` contains itself by value");
    assert_eq!(out.matches("Error").count(), 2, "{out}");
}

/// Run `work`, and end the whole test program if it has not finished in time: a compiler
/// that loops on these programs takes gigabytes of memory every few seconds.
fn within<T: Send + 'static>(seconds: u64, work: impl FnOnce() -> T + Send + 'static) -> T {
    let (done, wait) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(work());
    });
    match wait.recv_timeout(std::time::Duration::from_secs(seconds)) {
        Ok(value) => value,
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => panic!("the compiler panicked"),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            eprintln!("the compiler did not finish in {seconds} seconds: stopping the tests");
            std::process::abort();
        }
    }
}

#[test]
fn a_type_holding_itself_with_a_larger_type_argument_is_rejected() {
    const MESSAGE: &str = "holds itself with a larger type argument each time";
    let out = within(60, || {
        errors(
            r#"
enum L<T> { N(T, Box<L<Vec<T>>>), E }

fn main() {
    let l: L<i32> = L::E;
    match l {
        L::E => println("e"),
        L::N(_, _) => println("n"),
    }
}
"#,
        )
    });
    assert_contains(&out, &format!("src/main.ebe:2: Error: type `L` {MESSAGE}, in variant `N`"));
    assert_eq!(out.matches("Error").count(), 1, "{out}");

    let out = within(60, || {
        errors(
            r#"
struct S<T> { v: T, next: Option<Box<S<Option<T>>>> }

fn main() {
    let s = S { v: 1, next: None };
    println("{}", s.v);
}
"#,
        )
    });
    assert_contains(&out, &format!("src/main.ebe:2: Error: type `S` {MESSAGE}, in field `next`"));
    assert_eq!(out.matches("Error").count(), 1, "{out}");

    let out = within(60, || {
        errors(
            r#"
struct S<T> { v: T, next: Vec<S<(T, T)>> }

fn main() {
    let s = S { v: 1, next: Vec::new() };
    println("{}", s.v);
}
"#,
        )
    });
    assert_contains(&out, &format!("src/main.ebe:2: Error: type `S` {MESSAGE}, in field `next`"));
    assert_eq!(out.matches("Error").count(), 1, "{out}");

    // through another type: the step that wraps the parameter is the one reported
    let out = within(60, || {
        errors(
            r#"
struct A<T> { b: Option<Box<B<T>>>, v: T }
struct B<T> { a: Vec<A<Option<T>>> }

fn main() {
    let a: A<i32> = A { b: None, v: 1 };
    println("{}", a.v);
}
"#,
        )
    });
    assert_contains(&out, &format!("src/main.ebe:3: Error: type `B` {MESSAGE}, in field `a`"));
    assert_eq!(out.matches("Error").count(), 1, "{out}");
}

#[test]
fn types_that_hold_themselves_with_the_same_arguments_are_accepted() {
    let out = within(120, || {
        common::run(
            r#"
enum List<T> { End, Node(T, Box<List<T>>) }
struct A<T> { b: Option<Box<B<T>>>, v: T }
struct B<T> { a: Vec<A<T>> }
// the parameters change places, and no argument grows
struct Two<X, Y> { x: X, y: Y, flip: Option<Box<Two<Y, X>>> }
// other types may be given larger arguments, and a function is not a part of the value
struct Tree<T> { kids: Vec<Tree<T>>, wrapped: Vec<Option<T>>, visit: fn(Tree<Vec<T>>) -> usize }

fn count(t: Tree<Vec<i32>>) -> usize { t.kids.len() + t.wrapped.len() }
fn deeper(_t: Tree<Vec<Vec<i32>>>) -> usize { 0 }

fn main() {
    let list = List::Node(1, Box::new(List::Node(2, Box::new(List::End))));
    let a: A<i32> = A { b: Some(Box::new(B { a: Vec::new() })), v: 3 };
    let two = Two { x: 4, y: "five", flip: Some(Box::new(Two { x: "six", y: 7, flip: None })) };
    let tree: Tree<i32> = Tree { kids: Vec::new(), wrapped: Vec::new(), visit: count };
    let inner: Tree<Vec<i32>> = Tree { kids: Vec::new(), wrapped: Vec::new(), visit: deeper };
    let first = match list {
        List::Node(v, _) => v,
        List::End => 0,
    };
    println("{} {} {} {} {}", first, a.v, two.x, two.y, (tree.visit)(inner));
}
"#,
        )
    });
    assert_eq!(out.stdout, "1 3 4 five 0\n");
}

#[test]
fn unbounded_instantiation_is_reported() {
    let out = errors(
        r#"
fn grow<T>(x: T, n: i32) {
    if n > 0 {
        let v: Vec<T> = Vec::new();
        grow(v, n - 1);
    }
}

fn main() {
    grow(1, 3);
}
"#,
    );
    assert_contains(&out, "reached the instantiation limit");
    assert_contains(&out, "`grow`");
}

// --- wrong results without a diagnostic -------------------------------------------------------

#[test]
fn integers_out_of_range_are_rejected() {
    let out = errors(
        r#"
const BIG: u8 = 300;
const NEG: u8 = -1;
const LOW: i8 = -129;
const OK: i8 = -128;

fn main() {
    let a: i8 = -129;
    let b: u8 = -1;
    let c: i8 = 128;
}
"#,
    );
    assert_contains(&out, ":2: Error: constant out of range for `u8`");
    assert_contains(&out, ":3: Error: constant out of range for `u8`");
    assert_contains(&out, ":4: Error: constant out of range for `i8`");
    assert_contains(&out, ":8: Error: literal out of range for `i8`");
    assert_contains(&out, ":9: Error: literal out of range for `u8`");
    assert_contains(&out, ":10: Error: literal out of range for `i8`");
    assert_eq!(out.matches("Error").count(), 6, "{out}");
}

#[test]
fn bad_escapes_are_rejected() {
    let out = errors(
        r#"
fn main() {
    let a = "\q";
    let b = "\xZZ";
    let c = "\xff";
    let d = '\j';
    let e = "ok \x41 \n \t \\ \" \0";
    let f = c"\xff";
}
"#,
    );
    assert_contains(&out, ":3: Error: unknown escape `\\q`");
    assert_contains(&out, ":4: Error: `\\x` must be followed by two hexadecimal digits");
    assert_contains(
        &out,
        ":5: Error: `\\xff` is not a valid character; only `\\x00` to `\\x7f` are allowed here",
    );
    assert_contains(&out, ":6: Error: unknown escape `\\j`");
    assert_eq!(out.matches("Error").count(), 4, "{out}");
}

#[test]
fn unknown_and_misplaced_attributes_are_rejected() {
    let out = errors(
        r#"
#[inlined]
fn check() {}

#[copy]
fn not_a_type() {}

#[Copy]
struct P { x: i32 }

#[link(name = "m")]
struct Q { x: i32 }

#[copy]
struct Good { x: i32 }

#[link(name = "m")]
extern "C" {
    #[link_name("cos")]
    fn c_cos(x: f64) -> f64;
}

fn main() {}
"#,
    );
    assert_contains(&out, ":2: Error: unknown attribute `inlined`");
    assert_contains(&out, ":5: Error: `#[copy]` is only allowed on structs and enums");
    assert_contains(&out, ":8: Error: unknown attribute `Copy`");
    assert_contains(&out, ":11: Error: `#[link]` is only allowed on `extern` blocks");
    assert_eq!(out.matches("Error").count(), 4, "{out}");
}
