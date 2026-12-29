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
         src/main.ebe:17: Error: non-exhaustive patterns: `-2147483648` is not covered; add an arm for it or a `_` arm\n\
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
        diags
            .iter()
            .find(|d| d.code == Some(code))
            .unwrap_or_else(|| panic!("no {code:?} in {diags:#?}"))
    };
    let not_mut = find(Code::NotMut);
    assert_eq!(not_mut.data.as_ref().and_then(|d| d.name.clone()).as_deref(), Some("x"));
    assert!(not_mut.data.as_ref().and_then(|d| d.span).is_some());
    let missing = find(Code::NonExhaustive);
    assert_eq!(missing.data.as_ref().unwrap().items, ["Shape::Circle(_)", "Shape::Box { .. }"]);
    let mismatched = find(Code::MismatchedTypes);
    assert_eq!(mismatched.data.as_ref().unwrap().items, ["i32", "str"]);
    assert_eq!(
        find(Code::NoMethod).data.as_ref().and_then(|d| d.name.clone()).as_deref(),
        Some("nothing")
    );
    let unknown: Vec<_> = diags
        .iter()
        .filter(|d| d.code == Some(Code::UnknownName))
        .filter_map(|d| d.data.as_ref()?.name.clone())
        .collect();
    assert!(
        unknown.contains(&"undefined".to_string()) && unknown.contains(&"Mutex".to_string()),
        "{unknown:?}"
    );
    assert_eq!(
        find(Code::UnusedImport).data.as_ref().and_then(|d| d.name.clone()).as_deref(),
        Some("Cell")
    );
}

/// What the language does not have is one error that names it, where it was a run of
/// "expected an expression", and the checker says nothing of a function that did not parse.
#[test]
fn an_unsupported_construct_is_one_error_that_names_it() {
    let cases: [(&str, &str); 5] = [
        (
            "fn f(a: [i32; 2]) -> i32 {\n    match a { [1, x] => x, [_, _] => 0 }\n}\nfn main() { println(\"{}\", f([1, 2])); }\n",
            "src/main.ebe:2: Error: array patterns are not supported; index the array (`a[0]`) or compare it with `==`\n",
        ),
        (
            "fn main() {\n    static X: i32 = 1;\n    println(\"{}\", X);\n}\n",
            "src/main.ebe:2: Error: a static cannot be declared inside a function; declare it in the file\n",
        ),
        (
            "fn main() {\n    let async = 1;\n    println(\"{}\", async);\n}\n",
            "src/main.ebe:2: Error: `async` and `await` are reserved for a later version of the language and cannot be names\n",
        ),
        (
            "fn f(x: Option<i32>) -> i32 { match x { Some::<i32>(v) => v, None => 0 } }\nfn main() { println(\"{}\", f(Some(3))); }\n",
            "src/main.ebe:1: Error: type arguments cannot be written in a pattern; the type of the matched value gives them\n",
        ),
        (
            "struct R { lo: i32, hi: i32 }\nimpl R { fn count(&self) -> i32 { self.hi - self.lo } }\nfn main() {\n    for i in 0..R { lo: 1, hi: 4 }.count() { println(\"{}\", i); }\n}\n",
            "src/main.ebe:4: Error: a struct literal cannot stand here, before the `{` of a block; put it in parentheses: `(Point { x: 1 })`\n",
        ),
    ];
    for (program, expected) in cases {
        assert_eq!(common::diagnostics(program), expected, "{program}");
    }
}

/// A function that did not parse hides only what the checker says of it: a mistake in
/// another function of the file is still reported.
#[test]
fn a_syntax_error_in_one_function_leaves_the_errors_of_another() {
    let out = common::diagnostics(
        "fn a() {\n    static X: i32 = 1;\n    println(\"{}\", X);\n}\nfn b() -> i32 { \"text\" }\nfn main() { a(); b(); }\n",
    );
    assert_eq!(
        out,
        "src/main.ebe:2: Error: a static cannot be declared inside a function; declare it in the file\n\
         src/main.ebe:5: Error: mismatched types: expected `i32`, found `str`\n"
    );
}

#[test]
fn a_closure_that_gives_away_a_capture_is_told_why() {
    let out = diagnostics(
        r#"
struct S { name: String }
fn call(f: || -> String) -> String { f() }
fn pass(s: String) -> String { s }

fn main() {
    let tail = String::from("a");
    call(|| tail);
    let argument = String::from("a");
    call(|| pass(argument));
    let local = String::from("a");
    call(|| { let t = local; t });
    let returned = String::from("a");
    call(|| { return returned; });
    let receiver = Some(String::from("a"));
    call(|| receiver.unwrap());
    let matched = Some(String::from("a"));
    call(|| match matched { Some(t) => t, None => String::new() });
    let tested = Some(String::from("a"));
    call(|| if let Some(t) = tested { t } else { String::new() });
    let field = S { name: String::from("a") };
    call(|| field.name);
    let taken_apart = S { name: String::from("a") };
    call(|| { let S { name } = taken_apart; name });
    let deep = String::from("a");
    call(|| { let again = deep.clone(); call(|| again) });
}
"#,
    );
    let advice = "parameter `f` of `call` is `|| -> String`, so it may call the closure more than once; if \
                  it calls it at most once, declare it as a `once` closure; otherwise use `.clone()`, pass \
                  the value to the closure as an argument, or keep it in an `Option` and call `take()`";
    let whole = |line: u32, name: &str| {
        format!("src/main.ebe:{line}: Error: a closure cannot give away `{name}`: {advice}\n")
    };
    let pattern = |line: u32, name: &str| {
        format!(
            "src/main.ebe:{line}: Error: a closure cannot give away a value out of `{name}`: {advice}, or \
             match on `&{name}`\n"
        )
    };
    let field = format!(
        "src/main.ebe:22: Error: a closure cannot give away a value of type `String` out of `field`: {advice}\n"
    );
    let expected = [
        whole(8, "tail"),
        whole(10, "argument"),
        whole(12, "local"),
        whole(14, "returned"),
        whole(16, "receiver"),
        pattern(18, "matched"),
        pattern(20, "tested"),
        field,
        whole(24, "taken_apart"),
        whole(26, "again"),
    ];
    assert_eq!(out, expected.concat());
}

#[test]
fn a_move_out_of_a_reference_in_a_closure_is_still_about_the_reference() {
    let out = diagnostics(
        r#"
struct S { name: String }
fn call(f: || -> String) -> String { f() }

fn main() {
    let s = String::from("a");
    let r = &s;
    call(|| *r);
    let v: Vec<String> = Vec::new();
    call(|| v[0]);
    let owner = S { name: String::from("a") };
    let by_ref = &owner;
    call(|| by_ref.name);
}
"#,
    );
    let expected: String = [8, 10, 13]
        .iter()
        .map(|line| {
            format!(
                "src/main.ebe:{line}: Error: cannot move a value of type `String` out of borrowed content; \
                 use `.clone()` or take a reference with `&`\n"
            )
        })
        .collect();
    assert_eq!(out, expected);
}

const LET_CHAIN: &str = "a `let` cannot be combined with `&&`; test the rest in a nested `if`, \
                         or use a `match` with a guard";

#[test]
fn a_let_chain_is_one_error() {
    let programs = [
        "let a = Some(1);\n    if let Some(x) = a && x > 0 { println(\"{}\", x); }",
        "let a = Some(1);\n    let v: i32 = if let Some(x) = a && x > 0 && x < 9 { x } else { 0 };",
        "let mut a = Vec::<i32>::new();\n    while let Some(x) = a.pop() && x > 0 { println(\"{}\", x + 1); }",
        "let a = Some(1);\n    if let None = a && true {}",
        "let a = (1, 2);\n    if let (x, y) = a && x > y { println(\"{}\", x); }",
        "let a = Some(1);\n    if true && let Some(x) = a { println(\"{}\", x); }",
        "let a = Some(1);\n    if let Some(x) = a && let Some(y) = a && y > x { println(\"{} {}\", x, y); }",
        "let a = Some(1);\n    while true && let Some(x) = a { println(\"{}\", x); }",
    ];
    for body in programs {
        let program = format!("fn main() {{\n    {body}\n}}\n");
        assert_eq!(
            diagnostics(&program),
            format!("src/main.ebe:3: Error: {LET_CHAIN}\n"),
            "{program}"
        );
    }
}

#[test]
fn a_let_that_matches_a_bool_expression_is_not_a_chain() {
    let out = diagnostics(
        r#"
fn main() {
    let a = true;
    let b = false;
    if let x = (a && b) { println("{}", x); }
    if let y = a && b { println("{}", y); }
    if let true = a && b {}
    if let false | true = a && b && a {}
    while let true = a && b {}
}
"#,
    );
    assert_eq!(out, "");
}

#[test]
fn a_tuple_struct_is_constructed_and_matched_with_all_of_its_fields() {
    let out = common::diagnostics(
        "struct Meters(f64);\nstruct Pair(i32, i32);\nfn main() {\n    let m = Meters(1.0, 2.0);\n    let x = Meters(3.0).1;\n    let Pair(a) = Pair(1, 2);\n    println(\"{}\", a);\n}\n",
    );
    assert_eq!(
        out,
        "src/main.ebe:4: Error: `Meters` takes 1 value(s) but 2 were supplied\n\
         src/main.ebe:5: Error: no field `1` on type `Meters`; did you mean `0`?\n\
         src/main.ebe:6: Error: `Pair` has 2 field(s) but the pattern has 1\n"
    );
}

#[test]
fn flatten_of_items_that_are_no_iterators_says_what_to_write() {
    let out = common::diagnostics(
        "fn main() {\n    let v: Vec<Vec<i32>> = Vec::new();\n    let flat: Vec<i32> = v.into_iter().flatten().collect();\n    println(\"{}\", flat.len());\n}\n",
    );
    assert_eq!(
        out,
        "src/main.ebe:3: Error: `flatten` needs items that are iterators, and `Vec<i32>` is not one; write `.flat_map(|v| v.into_iter())`\n"
    );
}
