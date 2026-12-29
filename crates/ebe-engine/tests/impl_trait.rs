//! `impl Trait` in the result of a function: the type behind it, what callers see of it, and
//! how an edit of the body that chooses it reaches them.

mod common;

use common::{Workspace, errors, run_built, run_workspace};
use ebe_engine::{BuildOptions, BuildProfile, Engine, Severity, View};
use ebe_ide::IdeEngine;

/// The functions the table below calls, in a package of their own. `Upto` is private to it.
const LIB: &str = r#"struct Upto {
    at: i32,
    end: i32,
}

impl Iterator for Upto {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.at >= self.end {
            return None;
        }
        self.at += 1;
        Some(self.at - 1)
    }
}

pub trait Shape {
    fn sides(&self) -> i32;
    fn twice(&self) -> i32 {
        self.sides() * 2
    }
}

pub trait Solid: Shape {
    fn faces(&self) -> i32;
}

struct Cube {}

impl Shape for Cube {
    fn sides(&self) -> i32 {
        4
    }
}

impl Solid for Cube {
    fn faces(&self) -> i32 {
        6
    }
}

pub fn upto(n: i32) -> impl Iterator<Item = i32> {
    Upto { at: 0, end: n }
}

pub fn evens(v: &Vec<i32>) -> impl Iterator<Item = i32> {
    v.iter().filter(|x| **x % 2 == 0).map(|x| *x)
}

pub fn shifted(v: &Vec<i32>, by: i32) -> impl Iterator<Item = i32> {
    evens(v).map(move_by(by))
}

fn move_by(by: i32) -> |i32| -> i32 {
    |x| x + by
}

pub fn copies<T: Clone>(x: T, n: i32) -> impl Iterator<Item = T> {
    upto(n).map(again(x))
}

fn again<T: Clone>(x: T) -> |i32| -> T {
    |_i| x.clone()
}

pub fn solid() -> impl Solid {
    Cube {}
}

pub fn both() -> impl Shape + Fmt {
    7
}

impl Shape for i32 {
    fn sides(&self) -> i32 {
        *self
    }
}

pub fn pair(name: str) -> (impl Fmt, impl Fmt + Send) {
    (name, 2)
}

pub fn maybe(n: i32) -> Option<impl Iterator<Item = i32>> {
    if n < 0 {
        return None;
    }
    Some(upto(n))
}

pub fn either_way(n: i32) -> Result<impl Fmt, String> {
    if n < 0 {
        return Err(String::from("negative"));
    }
    Ok(n)
}

pub fn unsaid() -> impl Iterator {
    upto(3)
}

pub const fn seven() -> impl Fmt {
    7
}

pub fn countdown(n: i32) -> impl Fmt {
    if n > 0 {
        return countdown(n - 1);
    }
    n
}

pub struct Bag<T> {
    pub items: Vec<T>,
}

impl<T: Clone> Bag<T> {
    pub fn copies(&self) -> impl Iterator<Item = T> {
        self.items.iter().map(|x| x.clone())
    }

    pub fn empty() -> impl Fmt {
        "empty"
    }
}
"#;

const MAIN: &str = r#"use core::thread;
use app::lib;
use app::lib::{Bag, Shape, Solid};

const SEVEN: bool = true;

fn sum<I: Iterator<Item = i32>>(it: I) -> i32 {
    let mut total = 0;
    for x in it {
        total += x;
    }
    total
}

fn faces<S: Solid>(s: &S) -> i32 {
    s.faces() + s.sides()
}

fn send<T: Send>(x: T) -> T {
    x
}

fn main() {
    let mut v = Vec::new();
    for i in 0..10 {
        v.push(i);
    }
    println("iterators {} {} {}", sum(lib::upto(5)), sum(lib::evens(&v)), sum(lib::shifted(&v, 100)));
    let all: Vec<i32> = lib::evens(&v).map(|x| x * 3).collect();
    println("adapted {:?} {}", all, lib::upto(4).count());
    for word in lib::copies("a".to_string(), 2) {
        println("copy {}", word);
    }
    let cube = lib::solid();
    println("supertrait {} {} {}", cube.sides(), cube.twice(), faces(&cube));
    let both = lib::both();
    println("bounds {} {}", both.sides(), both);
    let (name, two) = lib::pair("n");
    println("tuple {} {}", name, send(two));
    let mut some = lib::maybe(3).unwrap();
    println("option {:?} {}", some.next(), lib::maybe(-1).is_none());
    match lib::either_way(1) {
        Ok(x) => println("result {}", x),
        Err(e) => println("result {}", e),
    }
    for x in lib::unsaid() {
        println("unsaid {}", x);
    }
    println("const {} {}", lib::seven(), lib::countdown(3));
    let mut bag = Bag { items: Vec::new() };
    bag.items.push(3);
    bag.items.push(4);
    println("method {} {}", sum(bag.copies()), Bag::<i32>::empty());
    let boxed: Box<dyn Iterator<Item = i32>> = Box::new(lib::upto(4));
    println("boxed {}", sum(boxed));
    let mut list = Vec::new();
    list.push(lib::upto(2));
    list.push(lib::upto(3));
    println("list {} {}", list.len(), lib::upto(2) == lib::upto(2));
    let thread = thread::spawn(|| sum(lib::upto(6)));
    println("thread {}", thread.join());
}
"#;

const PRINTED: &str = "iterators 10 20 520\nadapted [0, 6, 12, 18, 24] 4\ncopy a\ncopy a\nsupertrait 4 8 10\n\
    bounds 7 7\ntuple n 2\noption Some(0) true\nresult 1\nunsaid 0\nunsaid 1\nunsaid 2\nconst 7 0\n\
    method 7 empty\nboxed 6\nlist 2 true\nthread 15\n";

#[test]
fn what_callers_of_a_hidden_type_can_do() {
    let ws = Workspace::new(&[("src/main.ebe", MAIN), ("src/lib/lib.ebe", LIB)]);
    let out = run_workspace(&ws);
    assert_eq!(out.stdout, PRINTED);
    let release = BuildOptions { profile: BuildProfile::Release, ..BuildOptions::default() };
    assert_eq!(run_built(&ws, release), out);
}

#[test]
fn a_dependency_hides_a_type() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n[dependencies]\nnumbers = { path = \"numbers\" }\n",
        &[
            ("numbers/ebe.toml", "[package]\nname = \"numbers\"\n"),
            ("numbers/src/lib.ebe", LIB),
            ("src/main.ebe", &MAIN.replace("app::lib", "numbers").replace("lib::", "numbers::")),
        ],
    );
    assert_eq!(run_workspace(&ws).stdout, PRINTED);
}

#[track_caller]
fn expect(program: &str, parts: &[&str]) {
    let out = errors(program);
    for part in parts {
        assert!(out.contains(part), "no `{part}` in:\n{out}");
    }
}

const SHAPES: &str = "trait T { fn f(&self) -> i32; }\nstruct A { x: i32 }\nstruct B {}\n\
    impl T for A { fn f(&self) -> i32 { self.x } }\nimpl T for B { fn f(&self) -> i32 { 2 } }\n";

fn with_shapes(rest: &str) -> String {
    format!("{SHAPES}{rest}")
}

#[test]
fn every_return_gives_the_same_type() {
    let program = with_shapes(
        "fn early(x: bool) -> impl T {\n    if x {\n        return A { x: 1 };\n    }\n    B {}\n}\n\
         fn main() { println(\"{}\", early(true).f()); }\n",
    );
    expect(
        &program,
        &[
            "src/main.ebe:10: Error: `early` returns two different types, `A` and `B`",
            "return a `Box<dyn T>`",
            "note at line 8: `A` is returned here",
        ],
    );
    let program = with_shapes(
        "fn branches(x: bool) -> impl T {\n    if x { A { x: 1 } } else { B {} }\n}\n\
         fn main() { println(\"{}\", branches(true).f()); }\n",
    );
    expect(
        &program,
        &[
            "`if` and `else` have incompatible types: `A` and `B`",
            "return a `Box<dyn T>`",
            "here it is `A`",
        ],
    );
}

#[test]
fn a_type_that_would_contain_itself() {
    let program = with_shapes(
        "struct W<X> { x: X }\nimpl<X: T> T for W<X> { fn f(&self) -> i32 { self.x.f() } }\n\
         fn inside(n: i32) -> impl T {\n    W { x: inside(n - 1) }\n}\n\
         fn a(n: i32) -> impl T {\n    W { x: b(n) }\n}\nfn b(n: i32) -> impl T {\n    a(n)\n}\n\
         fn only(n: i32) -> impl T {\n    only(n - 1)\n}\nfn never() -> impl T {\n    todo()\n}\n\
         fn main() { println(\"{}\", inside(1).f() + a(1).f() + only(1).f() + never().f()); }\n",
    );
    expect(
        &program,
        &[
            "the type that `inside` returns behind `impl` would contain itself",
            "the type that `a` returns behind `impl` would contain itself: it is made of what `b` returns, \
             which is made of what `a` returns",
            "cannot infer the type that `only` returns behind `impl T`",
            "cannot infer the type that `never` returns behind `impl T`",
        ],
    );
}

#[test]
fn a_caller_cannot_rely_on_the_type() {
    let program = with_shapes(
        "fn make() -> impl T {\n    A { x: 1 }\n}\n\
         fn main() {\n    let a: A = make();\n    let b = make();\n    println(\"{} {} {}\", a.x, b.x, b.g());\n}\n",
    );
    let hides = "`make` hides the type it returns behind `impl`";
    expect(
        &program,
        &[
            &format!("mismatched types: expected `A`, found `impl T`; {hides}"),
            &format!("no field `x` on type `impl T`; {hides}"),
            &format!("no method `g` found for type `impl T`; {hides}"),
        ],
    );
}

#[test]
fn where_impl_cannot_be_written() {
    let program = "trait T { fn f(&self) -> impl Fmt; }\nstruct S { a: impl Fmt }\ntype Alias = impl Fmt;\n\
                   fn takes(x: impl Fmt) {}\nfn main() {\n    let x: impl Fmt = 1;\n}\n";
    expect(
        program,
        &[
            "src/main.ebe:1: Error: `impl Trait` cannot be the result of a method of a trait",
            "src/main.ebe:2: Error: `impl Trait` is only supported in the result of a function",
            "src/main.ebe:3: Error: `impl Trait` is only supported in the result of a function",
            "src/main.ebe:4: Error: `impl Trait` is not supported: declare a type parameter, `<T: Fmt>`",
            "src/main.ebe:6: Error: `impl Trait` is only supported in the result of a function",
        ],
    );
}

#[test]
fn the_type_has_to_implement_what_is_promised() {
    let program = "fn one() -> impl Iterator<Item = i32> { 1 }\n\
                   fn words(v: &Vec<i32>) -> impl Iterator<Item = str> { v.iter() }\nfn main() {}\n";
    expect(
        program,
        &[
            "`i32` does not implement `Iterator`, which `one` promises with `impl Iterator<Item = i32>`",
            "with `Item = &i32`, not `Item = str`",
        ],
    );
}

#[test]
fn auto_traits_are_those_of_the_type_behind() {
    let program = "struct P { p: *i32 }\nfn ptr(p: *i32) -> impl Fmt {\n    P { p: p }\n}\n\
                   fn need<X: Send>(_x: X) {}\n\
                   fn main() {\n    let n = 0;\n    unchecked { need(ptr(&n as *i32)); }\n}\n";
    expect(program, &["`impl Fmt` is not `Send`, which `need` asks of `X`", "`*i32`"]);
}

/// The checks of references see the type behind `impl`, as they do one that is written.
#[test]
fn references_into_what_a_hidden_type_holds() {
    expect(
        "fn evens(v: &Vec<i32>) -> impl Iterator<Item = &i32> {\n    v.iter().filter(|x| **x % 2 == 0)\n}\n\
         fn bad() -> impl Iterator<Item = &i32> {\n    let mut v = Vec::new();\n    v.push(1);\n    evens(&v)\n}\n\
         fn main() {\n    for x in bad() {\n        println(\"{}\", x);\n    }\n}\n",
        &["src/main.ebe:7: Error: returns a value that holds a reference into `v`"],
    );
    let ws = Workspace::single(
        "fn part(v: &Vec<i32>) -> impl Fmt {\n    v.as_slice()\n}\nfn main() {\n    let mut v = Vec::new();\n    \
         v.push(1);\n    let s = part(&v);\n    v.push(2);\n    println(\"{}\", s);\n}\n",
    );
    let found = common::render(&ws.root, &ws.engine().build());
    assert!(
        found.contains("src/main.ebe:9: Warning: `s` points into `v`, whose memory `push`"),
        "{found}"
    );
}

fn error_count(engine: &Engine) -> usize {
    let all = engine.diagnostics(View::Disk).into_values().flatten();
    all.filter(|d| d.severity == Severity::Error).count()
}

/// The type behind `impl` is part of the signature: callers are checked again when an edit
/// of the body changes it, and only then.
#[test]
fn an_edit_of_the_body() {
    let one = "struct A { x: i32 }\nstruct B { y: str }\n\
               impl Fmt for A {\n    fn fmt(&self, out: &mut String) {\n        out.push_str(\"A\");\n    }\n}\n\
               impl Fmt for B {\n    fn fmt(&self, out: &mut String) {\n        out.push_str(self.y);\n    }\n}\n\
               pub fn make() -> impl Fmt {\n    A { x: 1 }\n}\n";
    let ws = Workspace::new(&[
        ("src/main.ebe", "use app::lib;\nfn main() {\n    println(\"{}\", lib::make());\n}\n"),
        ("src/lib/lib.ebe", one),
    ]);
    let engine = ws.engine();
    assert_eq!(error_count(&engine), 0);
    let printed = || {
        let exe = engine.build().output.unwrap();
        String::from_utf8(std::process::Command::new(exe).output().unwrap().stdout).unwrap()
    };
    assert_eq!(printed(), "A\n");

    let after = |text: &str, checked: u32| {
        ws.write("src/lib/lib.ebe", text);
        engine.sync_disk();
        engine.reset_counters();
        assert_eq!(error_count(&engine), 0);
        assert_eq!(engine.counters().checked, checked, "{text}");
    };
    // the same type: one file is checked again
    after(&one.replace("A { x: 1 }", "A { x: 2 }"), 1);
    // another: its caller too
    after(&one.replace("A { x: 1 }", "B { y: \"two\" }"), 2);
    assert_eq!(printed(), "two\n");

    // and one that stops being usable
    ws.write(
        "src/lib/lib.ebe",
        &one.replace("    A { x: 1 }", "    let v: Vec<i32> = Vec::new();\n    v.len() + true"),
    );
    engine.sync_disk();
    assert!(error_count(&engine) > 0);
    ws.write("src/lib/lib.ebe", one);
    engine.sync_disk();
    assert_eq!(error_count(&engine), 0);
}

/// A generic function has a type for each set of type arguments, and one that a constant
/// runs has its type before the constant is worked out.
#[test]
fn constants_and_statics() {
    let out = common::run(
        "const fn three() -> impl Fmt + Send {\n    3\n}\nconst fn len() -> usize {\n    let _ = three();\n    4\n}\n\
         const LEN: usize = len();\n\
         fn main() {\n    let a = [0; LEN];\n    println(\"{} {}\", a.len(), const { len() });\n}\n",
    );
    assert_eq!(out.stdout, "4 4\n");
}

#[test]
fn what_an_editor_shows() {
    let text = r#"trait Shape {
    fn sides(&self) -> i32;
}

struct Cube {}

impl Shape for Cube {
    fn sides(&self) -> i32 {
        4
    }
}

fn solid() -> impl Shape {
    Cube {}
}

fn main() {
    let c = solid();
    println("{}", c.sides());
}
"#;
    let ws = Workspace::single(text);
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    let at = |needle: &str, into: usize| (text.find(needle).unwrap() + into) as u32;
    let hover = |needle: &str, into: usize| engine.hover(&main, at(needle, into)).unwrap().contents;
    let function = hover("solid();", 1);
    assert!(function.contains("fn solid() -> impl Shape"), "{function}");
    assert!(function.contains("`impl Shape` is `Cube`"), "{function}");
    let local = hover("c.sides", 0);
    assert!(local.contains("impl Shape"), "{local}");
    let found = engine.completions(&main, at("c.sides", 2));
    assert!(found.iter().any(|c| c.label == "sides"), "{found:?}");
    let decl = engine.definition(&main, at("c.sides", 0)).unwrap();
    assert!(decl.path.ends_with("main.ebe"));
}
