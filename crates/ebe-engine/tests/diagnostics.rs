//! What the compiler says, in full: every diagnostic of a program, with its notes.

mod common;

use common::diagnostics;

#[test]
fn unused_variables_and_needless_mut() {
    let out = diagnostics(
        r#"
fn area(width: i32, height: i32, depth: i32) -> i32 { width * height }

fn main() {
    let unused = 1;
    let _ignored = 2;
    let mut never_changed = 3;
    let mut changed = 4;
    changed += never_changed;
    let mut v: Vec<i32> = Vec::new();
    v.push(changed);
    let mut w: Vec<i32> = Vec::new();
    for x in &mut w { *x = 1; }
    match Some(5) {
        Some(n) => println("some"),
        None => println("none"),
    }
    println("{} {}", area(1, 2, 3), v.len());
}
"#,
    );
    assert_eq!(
        out,
        "src/main.ebe:2: Warning: unused variable `depth`; name it `_depth` if that is intended\n\
         src/main.ebe:5: Warning: unused variable `unused`; name it `_unused` if that is intended\n\
         src/main.ebe:7: Warning: variable `never_changed` does not need to be `mut`\n\
         src/main.ebe:15: Warning: unused variable `n`; name it `_n` if that is intended\n"
    );
}

#[test]
fn unused_imports_and_unreachable_code() {
    let out = diagnostics(
        r#"
use core::io;
use core::math::{sqrt, floor};
use core::time as clock;

fn early(x: i32) -> i32 {
    return x;
    println("never");
    x + 1
}

fn spin() -> i32 {
    loop {}
    0
}

fn main() {
    println("{} {} {}", sqrt(4.0), early(1), clock::unix_seconds() > 0);
    if false { spin(); }
}
"#,
    );
    assert_eq!(
        out,
        "src/main.ebe:2: Warning: unused import `io`\n\
         src/main.ebe:3: Warning: unused import `floor`\n\
         src/main.ebe:8: Warning: unreachable code: the statement before this one never finishes\n\
         src/main.ebe:14: Warning: unreachable code: the statement before this one never finishes\n"
    );
}

#[test]
fn misspelt_names_get_a_suggestion() {
    let out = diagnostics(
        r#"
struct Point { x: i32, height: i32 }

impl Point {
    fn length(&self) -> i32 { self.x }
}

fn compute() -> i32 { 1 }

fn main() {
    let total = 1;
    let p = Point { x: 1, height: 2 };
    println("{}", totl);
    println("{}", compte());
    println("{}", p.hieght);
    println("{}", p.lenght());
    println("{}", "abc".trimm());
    println("{}", completely_unrelated);
    printn("x");
    let v: Vce<i32> = Vec::new();
}
"#,
    );
    assert_eq!(
        out,
        "src/main.ebe:13: Error: cannot find `totl` in this scope; did you mean `total`?\n\
         src/main.ebe:14: Error: cannot find `compte` in this scope; did you mean `compute`?\n\
         src/main.ebe:15: Error: no field `hieght` on type `Point`; did you mean `height`?\n\
         src/main.ebe:16: Error: no method `lenght` found for type `Point`; did you mean `length`?\n\
         src/main.ebe:17: Error: no method `trimm` found for type `str`; did you mean `trim`?\n\
         src/main.ebe:18: Error: cannot find `completely_unrelated` in this scope\n\
         src/main.ebe:19: Error: cannot find `printn` in this scope; did you mean `print`?\n\
         src/main.ebe:20: Error: cannot find type `Vce`; did you mean `Vec`?\n"
    );
}

#[test]
fn a_use_after_move_points_at_the_move() {
    let out = diagnostics(
        r#"
struct Job { name: String }

impl Job {
    fn finish(self) {}
}

fn consume(v: Vec<i32>) {}

fn main() {
    let a: Vec<i32> = Vec::new();
    consume(a);
    println("{}", a.len());

    let b: Vec<i32> = Vec::new();
    let c = b;
    let d = b;

    let job = Job { name: String::from("x") };
    job.finish();
    println("{}", job.name);

    let e: Vec<i32> = Vec::new();
    let mut i = 0;
    while i < 2 {
        consume(e);
        i += 1;
    }

    let f: Vec<i32> = Vec::new();
    if i == 2 { consume(f); }
    println("{}", f.len());

    let g: Vec<i32> = Vec::new();
    match Some(1) {
        Some(_) => consume(g),
        None => {}
    }
    consume(g);

    let mut h: Vec<i32> = Vec::new();
    consume(h);
    h = Vec::new();
    println("{}", h.len());

    let s: String;
    println("{}", s);
}
"#,
    );
    assert_eq!(
        out,
        "src/main.ebe:8: Warning: unused variable `v`; name it `_v` if that is intended\n\
         src/main.ebe:13: Error: use of moved value `a`\n\
         \x20 note at line 12: the value was moved here\n\
         src/main.ebe:16: Warning: unused variable `c`; name it `_c` if that is intended\n\
         src/main.ebe:17: Warning: unused variable `d`; name it `_d` if that is intended\n\
         src/main.ebe:17: Error: use of moved value `b`\n\
         \x20 note at line 16: the value was moved here\n\
         src/main.ebe:21: Error: use of moved value `job`\n\
         \x20 note at line 20: the value was moved here\n\
         src/main.ebe:26: Error: use of possibly moved value `e`: it is moved on another path or in a previous loop iteration\n\
         \x20 note at line 26: the value was moved here, the previous time around the loop\n\
         src/main.ebe:32: Error: use of possibly moved value `f`: it is moved on another path or in a previous loop iteration\n\
         \x20 note at line 31: the value was moved here\n\
         src/main.ebe:39: Error: use of possibly moved value `g`: it is moved on another path or in a previous loop iteration\n\
         \x20 note at line 36: the value was moved here\n\
         src/main.ebe:47: Error: `s` is used before it is initialised\n"
    );
}

#[test]
fn matches_must_cover_every_case() {
    let out = diagnostics(
        r#"
enum Shape { Circle(f64), Rect { w: f64, h: f64 }, Empty }
enum Wrapper { One(Option<Shape>), Two(bool) }
struct Pair { left: bool, right: Option<i32> }

fn main() {
    let shape = Shape::Empty;
    match &shape {
        Shape::Circle(_) => {}
        Shape::Rect { w, .. } => { println("{}", w); }
    }
    let flag = true;
    match flag {
        true => {}
    }
    let n = 3;
    match n {
        1 => {}
        2 => {}
    }
    let wrapped = Wrapper::Two(false);
    match &wrapped {
        Wrapper::One(Some(Shape::Empty)) => {}
        Wrapper::One(None) => {}
        Wrapper::Two(true) => {}
    }
    let pair = Pair { left: true, right: None };
    match &pair {
        Pair { left: true, .. } => {}
        Pair { right: Some(_), .. } => {}
    }
    match "text" {
        "a" => {}
    }
    match Some(1) {
        Some(_) => {}
        None => {}
        Some(2) => {}
        _ => {}
    }
    let Some(inner) = Some(1);
    println("{}", inner);
}
"#,
    );
    assert_eq!(
        out,
        "src/main.ebe:8: Error: non-exhaustive patterns: `Empty` is not covered\n\
         src/main.ebe:13: Error: non-exhaustive patterns: `false` is not covered\n\
         src/main.ebe:17: Error: non-exhaustive patterns: not all possible values are covered; add a `_` arm\n\
         src/main.ebe:22: Error: non-exhaustive patterns: `One(..)` is not covered\n\
         src/main.ebe:28: Error: non-exhaustive patterns: not all possible values are covered; add a `_` arm\n\
         src/main.ebe:32: Error: non-exhaustive patterns: not all possible values are covered; add a `_` arm\n\
         src/main.ebe:38: Warning: unreachable pattern: earlier arms already cover it\n\
         src/main.ebe:39: Warning: unreachable pattern: earlier arms already cover it\n\
         src/main.ebe:41: Error: refutable pattern in `let`; use `if let` or `match` instead\n"
    );
}

#[test]
fn warnings_are_for_the_project_not_for_its_libraries() {
    // the core library is compiled with every program and has its own unused parameters
    let out = diagnostics("fn main() {\n    println(\"{}\", \"a b\".split(\" \").count());\n}\n");
    assert_eq!(out, "");
}

#[test]
fn diagnostics_carry_codes_and_what_a_fix_needs() {
    use ebe_engine::{Code, View};
    let ws = common::Workspace::new(&[(
        "src/main.ebe",
        r#"
use core::Cell;

enum Shape { Dot, Circle(f64), Box { w: f64, h: f64 } }

fn area(s: Shape) -> f64 {
    match s {
        Shape::Dot => 0.0,
    }
}

fn main() {
    let x = 1;
    x = 2;
    let n: i32 = "text";
    let v = Vec::<i32>::new();
    v.nothing();
    let s: Mutex<i32> = undefined;
    println("{}", area(Shape::Dot));
}
"#,
    )]);
    let all = ws.engine().diagnostics(View::Disk);
    let diags: Vec<_> = all.values().flatten().collect();
    let find = |code: Code| {
        diags.iter().find(|d| d.code == Some(code)).unwrap_or_else(|| panic!("no {code:?} in {diags:#?}"))
    };
    let not_mut = find(Code::NotMut);
    assert_eq!(not_mut.data.as_ref().and_then(|d| d.name.clone()).as_deref(), Some("x"));
    assert!(not_mut.data.as_ref().and_then(|d| d.span).is_some());
    let missing = find(Code::NonExhaustive);
    assert_eq!(missing.data.as_ref().unwrap().items, ["Shape::Circle(_)", "Shape::Box { .. }"]);
    let mismatched = find(Code::MismatchedTypes);
    assert_eq!(mismatched.data.as_ref().unwrap().items, ["i32", "str"]);
    assert_eq!(find(Code::NoMethod).data.as_ref().and_then(|d| d.name.clone()).as_deref(), Some("nothing"));
    let unknown: Vec<_> = diags.iter().filter(|d| d.code == Some(Code::UnknownName)).filter_map(|d| d.data.as_ref()?.name.clone()).collect();
    assert!(unknown.contains(&"undefined".to_string()) && unknown.contains(&"Mutex".to_string()), "{unknown:?}");
    assert_eq!(find(Code::UnusedImport).data.as_ref().and_then(|d| d.name.clone()).as_deref(), Some("Cell"));
}
