//! Constructs of other languages that Ebe does not have: each is one error that names it, the
//! rest of the file is checked, and nothing follows from it.

mod common;

use common::Workspace;
use ebe_engine::{Code, Engine, FileDiagnostic, View};
use ebe_ide::IdeEngine;

/// A construct in a program around it, the one message it gets, and what `ebe fix`ing it
/// leaves when the fix is mechanical.
struct Case {
    source: &'static str,
    message: &'static str,
    fixed: Option<&'static str>,
    /// How many of its items have the construct: each is an error.
    items: usize,
}

const fn case(source: &'static str, message: &'static str) -> Case {
    Case { source, message, fixed: None, items: 1 }
}

const fn fixed(source: &'static str, message: &'static str, fixed: &'static str) -> Case {
    Case { source, message, fixed: Some(fixed), items: 1 }
}

/// The same construct in two items.
const fn in_two_items(case: Case) -> Case {
    Case { items: 2, ..case }
}

const LIFETIME: &str = "Ebe has no lifetimes; leave them out and write `&T`, `str` or `[T]`";

const CASES: &[Case] = &[
    // lifetimes: one error for each item, however many it has
    fixed(
        "fn first<'a>(x: &'a str, _y: &'a str) -> &'a str { x }\nfn uses() { println(\"{}\", first(\"a\", \"b\")); }",
        LIFETIME,
        "fn first(x: str, _y: str) -> str { x }\nfn uses() { println(\"{}\", first(\"a\", \"b\")); }",
    ),
    in_two_items(fixed(
        "struct View<'a> { text: &'a str, all: &'a [i32], one: &'a i32 }\n\
         fn uses(v: View<'_>) -> usize { v.text.len() + v.all.len() + *v.one as usize }",
        LIFETIME,
        "struct View { text: str, all: [i32], one: &i32 }\n\
         fn uses(v: View) -> usize { v.text.len() + v.all.len() + *v.one as usize }",
    )),
    in_two_items(fixed(
        "struct View<'a, T> { one: &'a T }\nfn uses(v: View<'static, i32>) -> i32 { *v.one }",
        LIFETIME,
        "struct View<T> { one: &T }\nfn uses(v: View<i32>) -> i32 { *v.one }",
    )),
    fixed("fn name() -> &'static str { \"x\" }", LIFETIME, "fn name() -> str { \"x\" }"),
    fixed("struct S { a: &'static str }", LIFETIME, "struct S { a: str }"),
    fixed(
        "fn f<'a, 'b: 'a>(x: &'a i32, _y: &'b i32) -> &'a i32 { x }",
        LIFETIME,
        "fn f(x: &i32, _y: &i32) -> &i32 { x }",
    ),
    fixed("fn f<'a, T: 'a>(x: &'a T) -> &'a T { x }", LIFETIME, "fn f<T>(x: &T) -> &T { x }"),
    fixed("fn f<T>(x: T) -> T where T: 'static { x }", LIFETIME, "fn f<T>(x: T) -> T { x }"),
    fixed(
        "fn f<F>(x: F) -> F where for<'a> F: Clone { x }",
        LIFETIME,
        "fn f<F>(x: F) -> F where F: Clone { x }",
    ),
    in_two_items(fixed(
        "struct S<'a> { x: &'a i32 }\nimpl<'a> S<'a> { fn get<'b>(&'b self) -> &'a i32 { self.x } }",
        // the struct and the impl are two items
        LIFETIME,
        "struct S { x: &i32 }\nimpl S { fn get(&self) -> &i32 { self.x } }",
    )),
    fixed(
        "fn f(x: Box<dyn Display + 'static>) {}\ntrait Display {}",
        LIFETIME,
        "fn f(x: Box<dyn Display>) {}\ntrait Display {}",
    ),
    fixed(
        "fn f<'a, T>(x: T) -> T where 'a: 'a, T: Clone { x }",
        LIFETIME,
        "fn f<T>(x: T) -> T where T: Clone { x }",
    ),
    // `impl Trait`
    case(
        "trait Show { fn show(&self) {} }\nstruct A;\nimpl Show for A {}\n\
         fn f(x: impl Show) { x.show(); }\nfn uses() { f(A); }",
        "`impl Trait` is not supported: declare a type parameter, `<T: Show>`, and write `T` here",
    ),
    case(
        "fn f(x: &impl Show + Copy) { x.show(); }\nfn uses() { f(&1); }",
        "`impl Trait` is not supported: declare a type parameter, `<T: Show + Copy>`, and write `T` here",
    ),
    case(
        "fn f() -> impl Iterator<Item = i32> + '_ { 0..3 }\nfn uses() { for x in f() { println(\"{}\", x + 1); } }",
        LIFETIME,
    ),
    // closure traits
    fixed(
        "fn f(g: &dyn Fn(i32) -> i32) -> i32 { g(1) }\nfn uses() -> i32 { f(&|x| x + 1) }",
        "Ebe has no `Fn` traits: write the closure type `|i32| -> i32` instead of `dyn Fn(i32) -> i32`",
        "fn f(g: &|i32| -> i32) -> i32 { g(1) }\nfn uses() -> i32 { f(&|x| x + 1) }",
    ),
    fixed(
        "fn f(g: impl FnMut(i32, i32)) { g(1, 2) }\nfn uses() { f(|a, b| println(\"{}\", a + b)); }",
        "Ebe has no `Fn` traits: write the closure type `|i32, i32|` instead of `impl FnMut(i32, i32)`",
        "fn f(g: |i32, i32|) { g(1, 2) }\nfn uses() { f(|a, b| println(\"{}\", a + b)); }",
    ),
    fixed(
        "fn make() -> impl FnOnce() -> i32 { || 1 }\nfn uses() -> i32 { let f = make(); f() }",
        "Ebe has no `Fn` traits: write the closure type `once || -> i32` instead of `impl FnOnce() -> i32`",
        "fn make() -> once || -> i32 { || 1 }\nfn uses() -> i32 { let f = make(); f() }",
    ),
    fixed(
        "fn run(g: Box<dyn FnOnce() + Send>) {}",
        "Ebe has no `Fn` traits: write the closure type `send once ||` instead of `Box<dyn FnOnce() + Send>`, \
         and pass a closure without `Box::new`",
        "fn run(g: send once ||) {}",
    ),
    fixed(
        "struct S { g: Box<dyn Fn(i32) -> i32> }\n\
         fn uses() -> i32 { let s = S { g: Box::new(|x| x + 1) }; (s.g)(1) }",
        "Ebe has no `Fn` traits: write the closure type `|i32| -> i32` instead of `Box<dyn Fn(i32) -> i32>`, \
         and pass a closure without `Box::new`",
        "struct S { g: |i32| -> i32 }\n\
         fn uses() -> i32 { let s = S { g: Box::new(|x| x + 1) }; (s.g)(1) }",
    ),
    fixed(
        "fn run(g: Box<dyn FnMut() + Send + 'static>) {}",
        "Ebe has no `Fn` traits: write the closure type `send ||` instead of `Box<dyn FnMut() + Send + 'static>`, \
         and pass a closure without `Box::new`",
        "fn run(g: send ||) {}",
    ),
    case(
        "fn f<F: Fn(i32) -> i32>(g: F) -> i32 { g(1) }\nfn uses() -> i32 { f(|x| x + 1) }",
        "Ebe has no `Fn` traits: a closure has a type of its own, `|i32| -> i32`; write that type instead of a \
         type parameter bounded by `Fn(i32) -> i32`",
    ),
    case(
        "fn f<F>(g: F) where F: FnMut() { g() }\nfn uses() { f(|| {}); }",
        "Ebe has no `Fn` traits: a closure has a type of its own, `||`; write that type instead of a type \
         parameter bounded by `FnMut()`",
    ),
    // modules
    fixed(
        "mod geo;\nfn uses() { geo::area(); }",
        "Ebe has no `mod`: the files of a directory are one package, and a directory `geo/` is a package that \
         `use geo;` imports",
        "\nfn uses() { geo::area(); }",
    ),
    case(
        "pub mod geo {\n    pub struct P;\n    pub fn area() -> i32 { \"not checked\" }\n}\nfn uses(p: geo::P) { geo::area(); }",
        "Ebe has no `mod` blocks, and what is in this one is not checked: move the items into this file or into \
         a directory `geo/`; tests go in a `_test.ebe` file",
    ),
    in_two_items(fixed(
        "pub(crate) struct S { pub(super) a: i32 }\npub(in crate::a) fn f() {}",
        // two items
        "Ebe has no `pub(..)`: write `pub` for what other packages use, and nothing for what stays in this one",
        "pub struct S { pub a: i32 }\npub fn f() {}",
    )),
    fixed(
        "struct S;\nimpl S { pub(crate) fn a(&self) {} pub(crate) fn b(&self) {} }",
        "Ebe has no `pub(..)`: write `pub` for what other packages use, and nothing for what stays in this one",
        "struct S;\nimpl S { pub fn a(&self) {} pub fn b(&self) {} }",
    ),
    fixed(
        "extern crate serde;",
        "Ebe has no `extern crate`: add the package to `[dependencies]` in ebe.toml and import it with `use`",
        "",
    ),
    case(
        "use super::area;\nfn uses() { area(); }",
        "Ebe has no `super::` paths: name a package from the top of `src/`, as in `use shapes::Circle;`, and an \
         item of this package by its name",
    ),
    case(
        "use self::area;\nfn uses() { area(); }",
        "Ebe has no `self::` paths: name a package from the top of `src/`, as in `use shapes::Circle;`, and an \
         item of this package by its name",
    ),
    case(
        "use crate::Shape;\nstruct Shape;\nfn uses(s: Shape) {}",
        "Ebe has no `crate::` paths: name a package from the top of `src/`, as in `use shapes::Circle;`, and an \
         item of this package by its name",
    ),
    fixed(
        "use crate::core::fs;\nfn uses() -> bool { fs::exists(\"a\") }",
        "Ebe has no `crate::` paths: name a package from the top of `src/`, as in `use shapes::Circle;`, and an \
         item of this package by its name",
        "use core::fs;\nfn uses() -> bool { fs::exists(\"a\") }",
    ),
    fixed(
        "fn area() -> i32 { 1 }\nfn uses() -> i32 { crate::area() + 1 }",
        "Ebe has no `crate::` paths: name a package from the top of `src/`, as in `use shapes::Circle;`, and an \
         item of this package by its name",
        "fn area() -> i32 { 1 }\nfn uses() -> i32 { area() + 1 }",
    ),
    fixed(
        "fn area() -> i32 { 1 }\nfn uses() -> i32 { self::area() }",
        "Ebe has no `self::` paths: name a package from the top of `src/`, as in `use shapes::Circle;`, and an \
         item of this package by its name",
        "fn area() -> i32 { 1 }\nfn uses() -> i32 { area() }",
    ),
    case(
        "use shapes::*;\nfn uses(c: Circle) { area(c); }",
        "Ebe has no glob imports: name what is used, as in `use a::{B, C};`, or `use a;` and write `a::B`",
    ),
    case(
        "use core::fs::{self, exists};\nfn uses() -> bool { exists(\"a\") }",
        "`self` cannot be in a `use` list: import the package with a `use` of its own, `use a;`",
    ),
    // async
    fixed(
        "async fn load() -> i32 { 1 }\nasync fn more() {}\nfn uses() -> i32 { load() }",
        "Ebe has no `async`: write an ordinary `fn`, whose calls wait, and use threads for work that goes on \
         meanwhile",
        "fn load() -> i32 { 1 }\nfn more() {}\nfn uses() -> i32 { load() }",
    ),
    fixed(
        "fn uses() -> i32 { let f = async { 1 }; f }",
        "Ebe has no `async`: write the block or closure without it, and use `thread::spawn` for work that goes \
         on meanwhile",
        "fn uses() -> i32 { let f = { 1 }; f }",
    ),
    fixed(
        "fn load() -> i32 { 1 }\nfn uses() -> i32 { load().await + load().await }",
        "Ebe has no `.await`: a call waits until it is done, so write the call alone",
        "fn load() -> i32 { 1 }\nfn uses() -> i32 { load() + load() }",
    ),
    case(
        "fn uses() { yield 1; }",
        "Ebe has no generators, and no `yield`: implement `Iterator` for a struct that holds the state",
    ),
    // macros
    fixed(
        "fn uses(x: i32) { println!(\"{}\", x); }",
        "Ebe has no macros: `println` is a function, so write `println(..)`",
        "fn uses(x: i32) { println(\"{}\", x); }",
    ),
    fixed(
        "fn uses(x: i32) -> String { format!(\"{}\", x) }",
        "Ebe has no macros: `format` is a function, so write `format(..)`",
        "fn uses(x: i32) -> String { format(\"{}\", x) }",
    ),
    fixed(
        "fn uses(x: i32) { assert!(x > 0); }",
        "Ebe has no macros: `assert` is a function, so write `assert(..)`",
        "fn uses(x: i32) { assert(x > 0); }",
    ),
    fixed(
        "fn uses(x: i32) { assert_eq!(x, 1, \"x is {}\", x); }",
        "Ebe has no macros: `assert_eq` is a function, so write `assert_eq(..)`",
        "fn uses(x: i32) { assert_eq(x, 1, \"x is {}\", x); }",
    ),
    fixed(
        "fn uses() -> i32 { panic!(\"no\") }",
        "Ebe has no macros: `panic` is a function, so write `panic(..)`",
        "fn uses() -> i32 { panic(\"no\") }",
    ),
    fixed(
        "fn uses() -> i32 { todo!() }",
        "Ebe has no macros: `todo` is a function, so write `todo(..)`",
        "fn uses() -> i32 { todo() }",
    ),
    fixed(
        "fn uses() { let v: Vec<i32> = vec![]; for x in &v { println(\"{}\", *x + 1); } }",
        "Ebe has no macros: instead of `vec!`, write `Vec::new()` and `push` each value, or use an array, `[a, b, c]`",
        "fn uses() { let v: Vec<i32> = Vec::new(); for x in &v { println(\"{}\", *x + 1); } }",
    ),
    case(
        "fn uses() { let n = 3; let mut v = vec![n; 2]; v.push(4); println(\"{}\", v.len()); }",
        "Ebe has no macros: instead of `vec!`, write `Vec::new()` and `push` each value, or use an array, `[a, b, c]`",
    ),
    case(
        "fn uses(x: i32) -> bool { if matches!(x, 1 | 2) { true } else { false } }",
        "Ebe has no macros: instead of `matches!`, write `match value { pattern => true, _ => false }`",
    ),
    case(
        "fn uses() -> String { let mut s = String::new(); write!(s, \"{}\", 1); s }",
        "Ebe has no macros: instead of `write!`, write `text.push_str(format(..).as_str())`",
    ),
    case(
        "fn uses() -> String { let mut s = String::new(); writeln!(&mut s, \"a\").unwrap(); s }",
        "Ebe has no macros: instead of `writeln!`, write `text.push_str(format(..).as_str())`, with `\\n` at the \
         end of the format",
    ),
    case(
        "fn uses(x: i32) -> i32 { dbg!(x + 1) }",
        "Ebe has no macros: instead of `dbg!`, write `println(\"{:?}\", value)`",
    ),
    case(
        "fn uses(x: i32) { debug_assert!(x > 0); }",
        "Ebe has no macros: instead of `debug_assert!`, write `if debug_assertions() { assert(..) }`",
    ),
    case(
        "fn uses() -> i32 { unimplemented!() }",
        "Ebe has no macros: instead of `unimplemented!`, write `todo()`",
    ),
    case(
        "fn uses() { let x = my::thing!{ a => b }; x.go(); }",
        "Ebe has no macros: instead of `thing!`, write a call of a function, or the code itself",
    ),
    case(
        "fn uses() { lazy_static! { static ref X: i32 = 1; } }",
        "Ebe has no macros: instead of `lazy_static!`, write a call of a function, or the code itself",
    ),
    case(
        "thread_local! { static X: i32 = 1; }",
        "Ebe has no macros: `thread_local!` cannot be used; write the items it stands for",
    ),
    case(
        "macro_rules! twice { ($x:expr) => { $x * 2 }; }\nfn uses() -> i32 { twice!(1) }",
        "Ebe has no macros: write a function, generic if it has to take several types",
    ),
    case(
        "fn uses() { macro_rules! m { () => {} } }",
        "Ebe has no macros: write a function, generic if it has to take several types",
    ),
    // `let` chains
    case(
        "fn uses(o: Option<i32>) { if let Some(x) = o && x > 0 { println(\"{}\", x); } }",
        "a `let` cannot be combined with `&&`; test the rest in a nested `if`, or use a `match` with a guard",
    ),
    case(
        "fn uses(o: Option<i32>, b: bool) { if b && let Some(x) = o { } }",
        "a `let` cannot be combined with `&&`; test the rest in a nested `if`, or use a `match` with a guard",
    ),
    case(
        "fn uses(o: Option<i32>) { if let Some(x) = o || true { println(\"{}\", x + 1); } }",
        "a `let` cannot be combined with `||`; use a `match`, or test each case in an `if` of its own",
    ),
    case(
        "fn uses(o: Option<i32>, b: bool) { if b || let Some(x) = o { } }",
        "a `let` cannot be combined with `||`; use a `match`, or test each case in an `if` of its own",
    ),
    case(
        "fn uses(o: Option<i32>) { let Some(x) = o && true else { return; }; println(\"{}\", x + 1); }",
        "a `let` cannot be combined with `&&`; test the rest in a nested `if`, or use a `match` with a guard",
    ),
    case(
        "fn uses(o: Option<i32>) { match o { Some(x) if let Some(y) = Some(x) => println(\"{}\", y), _ => {} } }",
        "a match guard cannot hold a `let`: match that value again inside the arm",
    ),
    // words that are Rust's
    fixed(
        "fn uses(p: *i32) -> i32 { unsafe { *p } }",
        "Ebe writes `unchecked` where Rust writes `unsafe`",
        "fn uses(p: *i32) -> i32 { unchecked { *p } }",
    ),
    fixed(
        "pub unsafe fn read(p: *i32) -> i32 { *p }\nfn uses(p: *i32) -> i32 { unchecked { read(p) } }",
        "Ebe writes `unchecked` where Rust writes `unsafe`",
        "pub unchecked fn read(p: *i32) -> i32 { *p }\nfn uses(p: *i32) -> i32 { unchecked { read(p) } }",
    ),
    fixed(
        "struct S;\nunsafe impl Send for S {}",
        "Ebe writes `unchecked` where Rust writes `unsafe`",
        "struct S;\nunchecked impl Send for S {}",
    ),
    case(
        "static mut COUNT: i32 = 0;\nfn uses() { COUNT += 1; }",
        "a `static` cannot be `mut` in Ebe: give it a type that changes through `&`, such as an `Atomic` or a \
         `Mutex`",
    ),
    fixed(
        "fn call(f: || -> i32) -> i32 { f() }\nfn uses() -> i32 { let n = 1; call(move || n) }",
        "a closure captures by value in Ebe already: leave out `move`",
        "fn call(f: || -> i32) -> i32 { f() }\nfn uses() -> i32 { let n = 1; call(|| n) }",
    ),
    fixed(
        "fn uses() -> Box<i32> { box 5 }",
        "Ebe has no `box`: write `Box::new(..)`",
        "fn uses() -> Box<i32> { Box::new(5) }",
    ),
    case(
        "fn uses() -> i32 { let r = try { 1 }; r }",
        "Ebe has no `try` blocks: move the code into a function that returns a `Result`",
    ),
    case(
        "union U { a: i32, b: f32 }\nfn uses() { let u = U { a: 1 }; }",
        "Ebe has no `union`: use an `enum`, which knows what it holds",
    ),
    fixed(
        "#![allow(dead_code)]",
        "Ebe has no `#![..]` attributes: write `#[..]` on an item, or set the levels of warnings in `[lints]` in \
         ebe.toml",
        "",
    ),
    fixed(
        "#[derive(Debug, Clone)]\nstruct A { x: i32 }",
        "Ebe has no `derive`: every type has `.clone()`, `==` and `{}` already, and `#[copy]` makes a copy type",
        "\nstruct A { x: i32 }",
    ),
    fixed(
        "#[derive(Clone, Copy)]\nstruct A { x: i32 }",
        "Ebe has no `derive`: every type has `.clone()`, `==` and `{}` already, and `#[copy]` makes a copy type",
        "#[copy]\nstruct A { x: i32 }",
    ),
    fixed(
        "pub extern \"C\" fn f(x: i32) -> i32 { x }\nfn uses() -> i32 { f(1) }",
        "Ebe has no `extern \"C\" fn`: write `#[export]` on an ordinary `fn` to call it from C",
        "pub fn f(x: i32) -> i32 { x }\nfn uses() -> i32 { f(1) }",
    ),
    fixed(
        "struct S { f: extern \"C\" fn(i32) }",
        "a function pointer type is written `fn(..)` in Ebe, also for C functions",
        "struct S { f: fn(i32) }",
    ),
    // `dyn`, generics and paths
    fixed(
        "trait Show {}\nfn f(x: Box<dyn Show + Send + Sync>) {}",
        "`dyn` takes one trait in Ebe: leave out `+ Send` and `+ Sync`",
        "trait Show {}\nfn f(x: Box<dyn Show>) {}",
    ),
    case(
        "trait A {}\ntrait B { fn b(&self) {} }\nfn f(x: &dyn A + B) { x.b(); }",
        "`dyn` takes one trait in Ebe: declare a trait that has both as supertraits, `trait Both: A + B {}`, and \
         write `dyn Both`",
    ),
    case(
        "struct S;\nimpl<const N: usize> S { fn n() -> usize { N } }",
        "Ebe has no `const` generic parameters",
    ),
    fixed(
        "fn uses() -> usize { let v = Vec<i32>::new(); v.len() }",
        "type arguments in an expression follow `::`: write `::<`",
        "fn uses() -> usize { let v = Vec::<i32>::new(); v.len() }",
    ),
    fixed(
        "fn uses() -> i32 { <i32 as Default>::default() }",
        "Ebe has no `<T as Trait>::` paths: write `i32::..`",
        "fn uses() -> i32 { i32::default() }",
    ),
    // strings and names
    fixed(
        "fn uses() -> str { r\"a\\d\" }",
        "Ebe has no raw strings: write an ordinary string, with `\\\\` for `\\` and `\\\"` for `\"`",
        "fn uses() -> str { \"a\\\\d\" }",
    ),
    fixed(
        "fn uses() -> str { r#\"say \"hi\"\"# }",
        "Ebe has no raw strings: write an ordinary string, with `\\\\` for `\\` and `\\\"` for `\"`",
        "fn uses() -> str { \"say \\\"hi\\\"\" }",
    ),
    fixed(
        "fn uses() -> [u8] { b\"hi\" }",
        "Ebe has no byte strings: write `\"..\".bytes()`",
        "fn uses() -> [u8] { \"hi\".bytes() }",
    ),
    case(
        "fn uses() -> i32 { let r#type = 1; r#type }",
        "Ebe has no raw names (`r#..`): choose a name that is not a keyword",
    ),
    // patterns and closure parameters
    case(
        "fn uses(o: Option<i32>) { match o { Some(ref x) => println(\"{}\", *x + 1), None => {} } }",
        "Ebe patterns have no `ref`: match a reference, `match &value`, to bind references",
    ),
    case(
        "struct S { a: i32 }\nfn uses(s: S) { let S { ref a } = s; println(\"{}\", a + 1); }",
        "Ebe patterns have no `ref`: match a reference, `match &value`, to bind references",
    ),
    case(
        "struct S { a: i32 }\nfn uses(s: S) { let S { mut a } = s; a += 1; }",
        "a field pattern cannot be `mut`: bind the field, and write `let mut x = x;`",
    ),
    case(
        "fn uses(v: [(i32, i32)]) { for &(a, b) in v { println(\"{}\", a + b); } }",
        "Ebe has no `&` patterns: bind the reference and read through it with `*x`",
    ),
    case(
        "fn uses(x: i32) { match x { n @ 1..=5 => println(\"{}\", n + 1), _ => {} } }",
        "Ebe has no `@` bindings: match the value first, and bind or test it inside the arm",
    ),
    case(
        "enum E { A(i32, i32) }\nfn uses(e: E) { match e { E::A(..) => {} } }",
        "`..` cannot stand for values of a tuple or a variant: write `_` for each",
    ),
    case(
        "fn uses(p: (i32, i32, i32)) { let (a, ..) = p; println(\"{}\", a + 1); }",
        "`..` cannot stand for values of a tuple or a variant: write `_` for each",
    ),
    case(
        "fn uses(v: Vec<(i32, i32)>) { let s: i32 = v.iter().map(|&(a, b)| a + b).sum(); }",
        "a closure parameter is a name in Ebe: name the value, and take it apart inside the closure",
    ),
    case(
        "fn uses(v: Vec<(i32, i32)>) { let s: i32 = v.iter().map(|(a, b)| a + b).sum(); }",
        "a closure parameter is a name in Ebe: name the value, and take it apart inside the closure",
    ),
];

/// Valid code to stand after a construct, and a mistake in it that has to be reported.
const AFTER: &str = "struct Later { n: i32 }\nfn later(l: Later) -> i32 { l.n }\n";
const MISTAKE: &str = "fn mistake() -> i32 { \"text\" }\n";
const MISTAKE_MESSAGE: &str = "mismatched types: expected `i32`, found `str`";
/// A name that is not there, in a later function: what is quiet after a construct is what
/// would follow from it, and no more.
const TYPO: &str = "fn typo() { let x = not_there; }\n";
const TYPO_MESSAGE: &str = "cannot find `not_there` in this scope";

/// The errors of a file, checked as `ebe check` does.
fn errors(ws: &Workspace, engine: &Engine, main: &str) -> Vec<FileDiagnostic> {
    ws.write("src/main.ebe", main);
    engine.sync_disk();
    let mut out: Vec<FileDiagnostic> =
        engine.diagnostics(View::Disk).into_values().flatten().collect();
    out.retain(FileDiagnostic::is_broken);
    out
}

fn messages(errors: &[FileDiagnostic]) -> Vec<&str> {
    errors.iter().map(|e| e.message.as_str()).collect()
}

/// The source with the edits of the fixes made.
fn apply(source: &str, errors: &[FileDiagnostic]) -> String {
    let mut edits: Vec<_> =
        errors.iter().filter_map(|e| e.data.as_ref()).flat_map(|d| d.edits.clone()).collect();
    edits.sort();
    let mut out = source.to_string();
    for ((start, end), text) in edits.into_iter().rev() {
        out.replace_range(start as usize..end as usize, &text);
    }
    out
}

#[test]
fn each_construct_is_one_error_that_names_it() {
    let ws = Workspace::single("fn main() {}\n");
    let engine = ws.engine();
    let mut failures = String::new();
    for Case { source, message, fixed, items } in CASES {
        let places = [
            ("at the end", format!("fn main() {{}}\n{source}"), vec![*message]),
            ("in the middle", format!("fn main() {{}}\n{source}\n{AFTER}"), vec![*message]),
            (
                "before a mistake",
                format!("fn main() {{}}\n{source}\n{AFTER}{MISTAKE}"),
                vec![*message, MISTAKE_MESSAGE],
            ),
            (
                "before a typo",
                format!("fn main() {{}}\n{source}\n{AFTER}{TYPO}"),
                vec![*message, TYPO_MESSAGE],
            ),
        ];
        for (place, program, wanted) in places {
            // a glob can bring in any name
            if place == "before a typo" && source.contains("::*") {
                continue;
            }
            let found = errors(&ws, &engine, &program);
            // the message once for each item, then the mistake
            let mut all = wanted.clone();
            for _ in 1..*items {
                all.insert(0, message);
            }
            let got = messages(&found);
            if got != all {
                failures +=
                    &format!("--- {place}: {source}\n    wanted {all:?}\n    found  {got:?}\n");
            }
        }
        if let Some(fixed) = fixed {
            let found = errors(&ws, &engine, source);
            let found: Vec<_> =
                found.into_iter().filter(|e| e.code == Some(Code::Foreign)).collect();
            let after = apply(source, &found);
            let left = ebe_syntax::parse(&after).errors;
            if !left.is_empty() {
                failures += &format!("--- fix of: {source}\n    leaves {after:?} with {left:?}\n");
            }
            if after.trim() != fixed.trim() {
                failures +=
                    &format!("--- fix of: {source}\n    wanted {fixed:?}\n    found  {after:?}\n");
            }
        }
    }
    assert!(failures.is_empty(), "{failures}");
}

/// Two constructs are two errors, and each of them one.
#[test]
fn two_constructs_are_two_errors() {
    let ws = Workspace::single("fn main() {}\n");
    let engine = ws.engine();
    for (source, count) in [
        (
            "fn main() { let n = 1; let f = move |x: i32| x + n; let g = move || n; println(\"{}\", f(g())); }",
            2,
        ),
        ("fn main() {}\n#[no_mangle]\npub extern \"C\" fn f() {}", 2),
        ("fn main() {}\nstruct S { f: unsafe extern \"C\" fn(i32) }", 1),
        ("struct A<'a> { x: &'a i32 }\nstruct B<'a> { x: &'a i32 }\nfn main() {}", 2),
        ("fn main() { println!(\"a\"); println!(\"b\"); }", 2),
    ] {
        let found = errors(&ws, &engine, source);
        assert_eq!(found.len(), count, "{source}: {:?}", messages(&found));
    }
}

/// The words that are Rust's are still names in Ebe, and what it has of these keeps working.
#[test]
fn what_ebe_has_is_still_accepted() {
    let ws = Workspace::single("fn main() {}\n");
    let engine = ws.engine();
    let source = r#"
use core::Cell;

struct Words { r: i32, br: i32 }
fn mod_(union: i32, yield: i32) -> i32 { union + yield }
fn names(r: i32, b: i32, union: i32, yield: i32, unsafe: bool, try: bool, box: i32) -> i32 {
    let r#mut = 0;
    if unsafe { return r + b; }
    if try { return union; }
    mod_(yield, box) + r#mut
}
fn moved(move: bool, other: bool) -> bool { let x = move || other; x }
fn chars() -> (char, char, u8) { ('a', '\'', b'x') }
fn labels() -> i32 { 'outer: loop { loop { break 'outer 1; } } }
trait Shape { type Out; fn area(&self) -> Self::Out; }
fn f<T: ?Sized + Shape>(x: &T) -> T::Out where T: Shape { x.area() }
const fn three() -> i32 { 3 }
fn ranges(x: i32) -> bool { match x { 1..=5 => true, _ => false } }
fn compare(a: i32, b: i32) -> bool { a < b && b > (a) }
fn shifts(a: Vec<Vec<i32>>) -> usize { a.len() >> 1 }
fn closures(f: |i32| -> i32, g: send ||, h: fn(i32)) -> i32 { f(1) }
fn not(flag: bool) -> bool { let x = !flag; x != !(flag) }
fn main() {}
"#;
    let found = errors(&ws, &engine, source);
    // `?Sized` and the rest parse; only the unknown raw name is reported
    let messages = messages(&found);
    assert_eq!(
        messages,
        ["Ebe has no raw names (`r#..`): choose a name that is not a keyword"],
        "{messages:?}"
    );
}

/// A file cut off anywhere inside a construct is checked without a crash.
#[test]
fn every_prefix_of_every_construct_is_checked() {
    let ws = Workspace::single("fn main() {}\n");
    let engine = ws.engine();
    for Case { source, .. } in CASES {
        for (end, _) in source.char_indices().skip(1) {
            let found = errors(&ws, &engine, &source[..end]);
            let ice: Vec<&str> = messages(&found)
                .into_iter()
                .filter(|m| m.contains("internal compiler error"))
                .collect();
            assert!(ice.is_empty(), "{:?}: {ice:?}", &source[..end]);
        }
    }
}

/// An editor offers the rewrite, does not format a file it could not keep whole, and goes on
/// completing after the construct.
#[test]
fn an_editor_works_on_a_file_with_such_a_construct() {
    let main = "struct P { x: i32, y: i32 }\n\
                fn f<'a>(s: &'a str) -> &'a str { s }\n\
                fn main() {\n    println!(\"{}\", f(\"a\"));\n    let p = P { x: 1, y: 2 };\n    p.\n}\n";
    let ws = Workspace::single(main);
    let engine = ws.engine();
    let path = ws.path("src/main.ebe");
    assert_eq!(engine.format(&path, View::Disk), None);
    let at = main.find("    p.").unwrap() as u32 + 6;
    let labels: Vec<String> = engine.completions(&path, at).into_iter().map(|c| c.label).collect();
    assert_eq!(labels, ["clone", "x", "y"]);
    let at = main.find("println!").unwrap() as u32 + 7;
    let fixes = engine.code_actions(&path, (at, at));
    let fix = fixes.iter().find(|f| f.title == "Write it as Ebe does").expect("a fix");
    assert_eq!(fix.edits[0].1, [((at, at + 1), String::new())]);
}

/// Every diagnostic of a program, warnings included, but for the variables of these short
/// programs that nothing reads.
fn all(main: &str) -> Vec<String> {
    let ws = Workspace::single(main);
    let engine = ws.engine();
    let messages = engine.diagnostics(View::Disk).into_values().flatten().map(|d| d.message);
    messages.filter(|m| !m.starts_with("unused variable")).collect()
}

/// A path of Rust's library is one error for each `use`, and what it would have brought in is
/// neither missing nor unused.
#[test]
fn a_path_of_rusts_library_is_one_error() {
    let cases = [
        (
            "use std::collections::HashMap;\nfn main() { let m: HashMap<str, i32> = HashMap::new(); }",
            "Ebe has no `std`; `HashMap` is `Map` here, in scope in every file without a `use`",
            Some(
                "use core::Map as HashMap;\nfn main() { let m: HashMap<str, i32> = HashMap::new(); }",
            ),
        ),
        (
            "use std::fmt;\nstruct P;\nimpl fmt::Display for P {}\nfn main() {}",
            "Ebe has no `std`; `{}` formats every type, and `Fmt`, in scope in every file, is the trait to format \
             your own",
            None,
        ),
        (
            "use std::vec::Vec;\nfn main() { let v: Vec<i32> = Vec::new(); }",
            "Ebe has no `std`; `Vec` is in scope in every file, without a `use`",
            Some("\nfn main() { let v: Vec<i32> = Vec::new(); }"),
        ),
        (
            "use std::fs;\nfn main() { let found = fs::exists(\"a\"); }",
            "Ebe has no `std`; write `use core::fs;`",
            Some("use core::fs;\nfn main() { let found = fs::exists(\"a\"); }"),
        ),
        (
            "use std::io::{Read, Write};\nfn main() {}",
            "Ebe has no `std`; write `use core::io::Read;`; write `use core::io::Write;`",
            Some("use core::io::Read;\nuse core::io::Write;\nfn main() {}"),
        ),
        (
            "use alloc::rc::Rc;\nfn main() { let a = Rc::new(1); }",
            "Ebe has no `alloc`; a value has one owner: share it by reference, or with `core::sync::Arc`",
            None,
        ),
        (
            "use std::nothing::Thing;\nfn main() { let t = Thing { a: 1 }; }",
            "Ebe has no `std`; the standard library is `core`",
            None,
        ),
        (
            "use core::collections::BTreeMap;\nfn main() { let m: BTreeMap<i32, i32> = BTreeMap::new(); }",
            "Ebe has no `core::collections::BTreeMap`; `BTreeMap` is `SortedMap` here, in scope in every file \
             without a `use`",
            Some(
                "use core::SortedMap as BTreeMap;\nfn main() { let m: BTreeMap<i32, i32> = BTreeMap::new(); }",
            ),
        ),
        (
            "use nowhere::Thing;\nfn main() { let t: Thing = Thing::new(); }",
            "unknown package `nowhere`",
            None,
        ),
        (
            "use core::fs::Nothing;\nfn main() { let t = Nothing::new(); }",
            "cannot find `Nothing` in package `core::fs`",
            None,
        ),
        (
            "fn main() { std::process::exit(1); }",
            "Ebe has no `std`; import `use core::process;` and write `process::exit`",
            None,
        ),
        (
            "fn main() { let (mut a, mut b) = (1, 2); std::mem::swap(&mut a, &mut b); }",
            "Ebe has no `std`; write `core::swap`",
            Some("fn main() { let (mut a, mut b) = (1, 2); core::swap(&mut a, &mut b); }"),
        ),
        (
            "fn size(m: std::collections::HashMap<str, i32>) -> usize { m.len() }\nfn main() {}",
            "Ebe has no `std`; `HashMap` is `Map` here, in scope in every file without a `use`",
            None,
        ),
    ];
    for (source, message, fixed) in cases {
        assert_eq!(all(source), [message], "{source}");
        if let Some(fixed) = fixed {
            let ws = Workspace::single("fn main() {}\n");
            let engine = ws.engine();
            let found = errors(&ws, &engine, source);
            assert_eq!(apply(source, &found), fixed, "{source}");
            assert_eq!(all(fixed), Vec::<String>::new(), "{fixed}");
        }
    }
}

/// What the table of Rust's paths names in `core` is there.
#[test]
fn every_path_the_std_table_names_is_in_core() {
    use ebe_sema::std_paths::{Instead, TABLE};
    let mut paths = Vec::new();
    for (rust, instead) in TABLE {
        match instead {
            Instead::At(path) => paths.push(path.to_string()),
            Instead::Prelude(name) | Instead::Renamed(name) => paths.push(format!("core::{name}")),
            // the names a note gives in backticks
            Instead::Note(note) => {
                paths.extend(note.split('`').skip(1).step_by(2).filter_map(|word| {
                    let word = word.split('<').next()?;
                    match word {
                        w if w.starts_with("core::") => Some(w.to_string()),
                        w if w.starts_with(char::is_uppercase) => Some(format!("core::{w}")),
                        _ => None,
                    }
                }))
            }
        }
        assert!(!rust.starts_with("std::"), "{rust}");
    }
    paths.sort();
    paths.dedup();
    for path in paths {
        assert_eq!(
            all(&format!("use {path};\nfn main() {{ }}"))
                .iter()
                .find(|m| !m.starts_with("unused import")),
            None,
            "{path}"
        );
    }
}

/// An operator that a reference does not have is one error, which says to dereference; what
/// is done with the result adds none.
#[test]
fn an_operator_on_a_reference_is_one_error() {
    let cases = [
        ("*x % 2 == 0", "`&i32` does not implement `Rem<i32>`: write `**x`"),
        ("*x + 1 > 2", "`&i32` does not implement `Add<i32>`: write `**x`"),
        ("*x - 1 == 0", "`&i32` does not implement `Sub<i32>`: write `**x`"),
        ("*x * 2 == 4", "`&i32` does not implement `Mul<i32>`: write `**x`"),
        ("*x / 2 != 1", "`&i32` does not implement `Div<i32>`: write `**x`"),
        ("-*x == 0", "`&i32` does not implement `Neg`: write `**x`"),
        ("*x & 1 == 0", "this operator needs an integer or `bool`, found `&i32`: write `**x`"),
        ("*x | 1 == 1", "this operator needs an integer or `bool`, found `&i32`: write `**x`"),
        ("*x ^ 1 == 1", "this operator needs an integer or `bool`, found `&i32`: write `**x`"),
        ("!*x == 0", "this operator needs an integer or `bool`, found `&i32`: write `**x`"),
        ("*x << 1 == 2", "this operator needs an integer, found `&i32`: write `**x`"),
        ("*x >> 1 == 2", "this operator needs an integer, found `&i32`: write `**x`"),
        ("{ let mut r = *x; r += 1; true }", "`&i32` does not implement `Add<i32>`: write `*r`"),
    ];
    for (body, message) in cases {
        let source =
            format!("fn main() {{ let v = [1, 2]; let n = v.iter().filter(|x| {body}).count(); }}");
        let found: Vec<String> =
            all(&source).into_iter().filter(|m| !m.starts_with("unused")).collect();
        assert_eq!(found, [message], "{source}");
    }
}

/// A `&` in front of what is a view already is said to be one too many, and nothing else is.
#[test]
fn a_reference_to_a_slice_is_said_to_be_one_too_many() {
    const HINT: &str = "; a slice is a view already: leave out the `&`";
    let source = "fn first(s: str) -> Option<str> { Some(&s[..1]) }\nfn main() {}";
    let ws = Workspace::single("fn main() {}\n");
    let engine = ws.engine();
    let found = errors(&ws, &engine, source);
    assert_eq!(
        messages(&found),
        [format!("mismatched types: expected `Option<str>`, found `Option<&str>`{HINT}")]
    );
    assert_eq!(
        apply(source, &found),
        "fn first(s: str) -> Option<str> { Some(s[..1]) }\nfn main() {}"
    );
    let other = "fn main() { let a = 1; let b: i32 = &a; }";
    assert_eq!(all(other), ["mismatched types: expected `i32`, found `&i32`"]);
}
