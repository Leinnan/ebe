//! Closures that are called once, `once || -> R`, and may give away what they captured.

mod common;

use common::{Workspace, diagnostics, run_built, run_workspace};
use ebe_engine::{BuildOptions, BuildProfile};

/// What every case starts with: `Noisy` prints its name when it is dropped, so the output of
/// a case shows each value dropped, how often and when.
const PRELUDE: &str = r#"
use core::sync::{Arc, Once, Weak};
use core::thread;
use core::thread::Pool;

struct Noisy {
    name: String,
}

impl Drop for Noisy {
    fn drop(&mut self) {
        println("drop {}", self.name);
    }
}

fn noisy(name: str) -> Noisy {
    Noisy { name: String::from(name) }
}

fn take(n: Noisy) {
    println("take {}", n.name);
}

fn call(f: once ||) {
    f();
}

fn ignore(_f: once ||) {
    println("ignored");
}

fn maybe(yes: bool, f: once ||) {
    if yes {
        f();
    }
    println("after");
}

struct Job {
    other: Noisy,
    run: once ||,
}

impl Job {
    fn go(self) {
        (self.run)();
        println("gone");
    }
}

struct Later {
    run: Option<once ||>,
}

impl Later {
    fn go(&mut self) {
        if let Some(run) = self.run.take() {
            run();
        }
    }
}

fn run_generic<R>(f: once || -> R) -> R {
    f()
}

fn returned(flag: bool) -> once || {
    let a = noisy("a");
    let b = noisy("b");
    if flag { || take(a) } else { || take(b) }
}

fn name_it(n: Noisy) {
    println("named {}", n.name);
}

fn early(stop: bool, f: once |bool| -> Option<i32>) {
    println("{:?}", f(stop));
}
"#;

/// The body of a function, and what running it prints.
const CASES: &[(&str, &str)] = &[
    // the captured value is given away by the call
    (r#"let a = noisy("a"); call(|| take(a)); println("back");"#, "take a\ndrop a\nback\n"),
    // never called: dropped with the closure
    (r#"let a = noisy("a"); ignore(|| take(a));"#, "ignored\ndrop a\n"),
    (r#"let a = noisy("a"); maybe(false, || take(a));"#, "after\ndrop a\n"),
    (r#"let a = noisy("a"); maybe(true, || take(a));"#, "take a\ndrop a\nafter\n"),
    // what is not given away is dropped when the call returns, the first captured first
    (
        r#"let a = noisy("a"); let b = noisy("b"); let c = noisy("c");
    maybe(true, || { println("{} {} {}", a.name, b.name, c.name); take(b); println("end"); });"#,
        "a b c\ntake b\ndrop b\nend\ndrop a\ndrop c\nafter\n",
    ),
    // given away in one branch only
    (
        r#"for yes in [true, false] {
        let a = noisy("a");
        call(|| { if yes { take(a); } println("end {}", yes); });
    }"#,
        "take a\ndrop a\nend true\nend false\ndrop a\n",
    ),
    // `?` leaves the body before the value is given away, or after it
    (
        r#"for stop in [true, false] {
        let a = noisy("a");
        let b = noisy("b");
        early(stop, |stop| {
            let go: Option<i32> = if stop { None } else { Some(1) };
            let n = go?;
            take(a);
            println("has {}", b.name);
            Some(n)
        });
    }"#,
        "drop a\ndrop b\nNone\ntake a\ndrop a\nhas b\ndrop b\nSome(1)\n",
    ),
    // more captured variables than one tuple holds
    (
        r#"let a = noisy("a"); let b = noisy("b"); let c = noisy("c"); let d = noisy("d");
    let e = noisy("e"); let f = noisy("f"); let g = noisy("g"); let h = noisy("h");
    let i = noisy("i"); let j = noisy("j");
    call(|| {
        let n = a.name.len() + b.name.len() + c.name.len() + d.name.len() + e.name.len();
        take(i);
        println("{}", n + f.name.len() + g.name.len() + h.name.len() + j.name.len());
    });"#,
        "take i\ndrop i\n9\ndrop a\ndrop b\ndrop c\ndrop d\ndrop e\ndrop f\ndrop g\ndrop h\ndrop j\n",
    ),
    // a `once` closure inside another
    (r#"let a = noisy("a"); call(|| call(|| take(a)));"#, "take a\ndrop a\n"),
    // an ordinary closure where a `once` one is expected
    (
        r#"let a = noisy("a"); let f: || = || println("has {}", a.name); call(f); println("back");"#,
        "has a\ndrop a\nback\n",
    ),
    (
        r#"let a = noisy("a"); let f: || = || println("{}", a.name); ignore(f);"#,
        "ignored\ndrop a\n",
    ),
    // a named function
    (
        r#"let v = Some(noisy("a")).map(name_it); println("{}", v.is_some());"#,
        "named a\ndrop a\ntrue\n",
    ),
    // a variable of the type, dropped without a call
    (r#"let a = noisy("a"); let _f: once || = || take(a); println("end");"#, "end\ndrop a\n"),
    // a field, which takes the struct apart; the other fields outlive the call
    (
        r#"let a = noisy("a");
    let job = Job { other: noisy("other"), run: || take(a) };
    job.go();"#,
        "take a\ndrop a\ndrop other\ngone\n",
    ),
    (
        r#"let a = noisy("a");
    let job = Job { other: noisy("other"), run: || take(a) };
    println("end {}", job.other.name);"#,
        "end other\ndrop other\ndrop a\n",
    ),
    // taken out of an `Option`, and called once however often that is asked
    (
        r#"let a = noisy("a");
    let mut later = Later { run: Some(|| take(a)) };
    later.go(); later.go();"#,
        "take a\ndrop a\n",
    ),
    (
        r#"let a = noisy("a"); let _later = Later { run: Some(|| take(a)) }; println("end");"#,
        "end\ndrop a\n",
    ),
    // taken out of a collection, and left in one
    (
        r#"let a = noisy("a"); let b = noisy("b");
    let mut jobs: Vec<once ||> = Vec::new();
    jobs.push(|| take(a)); jobs.push(|| take(b));
    if let Some(job) = jobs.pop() { job(); }
    println("end");"#,
        "take b\ndrop b\nend\ndrop a\n",
    ),
    // a box, which is freed by the call
    (
        r#"let a = noisy("a");
    let f: once || = || take(a);
    let boxed = Box::new(f);
    (*boxed)();
    println("end");"#,
        "take a\ndrop a\nend\n",
    ),
    // generic, returned, and a result
    (r#"let a = noisy("a"); println("{}", run_generic(|| a.name.len()));"#, "drop a\n1\n"),
    // the variable that the closure did not capture is dropped where it was declared
    (r#"returned(true)();"#, "drop b\ntake a\ndrop a\n"),
    (r#"let _f = returned(false); println("end");"#, "drop a\nend\ndrop b\n"),
    // a field of a field, a `match`, a `defer`, and a variable given a new closure
    (
        r#"let a = noisy("a");
    let outer = (Job { other: noisy("other"), run: || take(a) }, noisy("beside"));
    (outer.0.run)();"#,
        "take a\ndrop a\ndrop beside\ndrop other\n",
    ),
    (
        r#"let a = noisy("a");
    let mut slot: Option<once ||> = Some(|| take(a));
    match slot.take() { Some(run) => run(), None => {} }
    println("end");"#,
        "take a\ndrop a\nend\n",
    ),
    (
        r#"let a = noisy("a"); let run: once || = || take(a);
    defer run();
    println("end");"#,
        "end\ntake a\ndrop a\n",
    ),
    (
        r#"let a = noisy("a"); let b = noisy("b");
    let mut run: once || = || take(a);
    run();
    run = || take(b);
    run();"#,
        "take a\ndrop a\ntake b\ndrop b\n",
    ),
    // the core library
    (
        r#"let a = noisy("a"); let none: Option<Noisy> = None;
    let got = none.unwrap_or_else(|| a);
    println("{}", got.name);"#,
        "a\ndrop a\n",
    ),
    (
        r#"let a = noisy("a"); let some = Some(noisy("b"));
    let got = some.unwrap_or_else(|| a);
    println("{}", got.name);"#,
        "drop a\nb\ndrop b\n",
    ),
    (
        r#"let a = noisy("a"); let ok: Result<i32, str> = Ok(1);
    println("{:?}", ok.map_err(|_e| take(a)));"#,
        "drop a\nOk(1)\n",
    ),
    (
        r#"let once = Once::new();
    let a = noisy("a"); let b = noisy("b");
    once.call(|| take(a));
    once.call(|| take(b));
    println("end");"#,
        "take a\ndrop a\ndrop b\nend\n",
    ),
    (
        r#"let a = noisy("a");
    let shared: Arc<usize> = Arc::new_cyclic(|_me: &Weak<usize>| { take(a); 7 });
    println("{}", *shared);"#,
        "take a\ndrop a\n7\n",
    ),
    // threads
    (r#"let a = noisy("a"); thread::spawn(|| take(a)).join();"#, "take a\ndrop a\n"),
    (
        r#"let a = noisy("a"); thread::spawn(|| thread::spawn(|| take(a)).join()).join();"#,
        "take a\ndrop a\n",
    ),
    (r#"let a = noisy("a"); thread::spawn_with(a, take).join();"#, "take a\ndrop a\n"),
    (
        r#"let pool = Pool::new(1);
    let a = noisy("a");
    let task = pool.submit(|| { take(a); 1 });
    println("{}", task.wait());"#,
        "take a\ndrop a\n1\n",
    ),
    (
        r#"let a = noisy("a"); let b = noisy("b");
    {
        let pool = Pool::new(1);
        pool.run(|| take(a));
        pool.run_with(b, take);
    }"#,
        "take a\ndrop a\ntake b\ndrop b\n",
    ),
];

#[test]
fn each_captured_value_is_dropped_once() {
    let mut program = PRELUDE.to_string();
    let mut main = String::from("fn main() {\n");
    let mut expected = String::new();
    for (i, (body, printed)) in CASES.iter().enumerate() {
        program.push_str(&format!("\nfn case{i}() {{\n    {body}\n}}\n"));
        main.push_str(&format!("    println(\"case {i}\");\n    case{i}();\n"));
        expected.push_str(&format!("case {i}\n{printed}"));
    }
    program.push_str(&main);
    program.push_str("}\n");
    let ws = Workspace::single(&program);
    // a development build, which checks for leaks; with the `llvm` feature also both
    // profiles of that backend
    let out = run_workspace(&ws);
    assert_eq!((out.code, out.stdout.as_str()), (0, expected.as_str()), "{}", out.stderr);
    let release = BuildOptions { profile: BuildProfile::Release, ..BuildOptions::default() };
    assert_eq!(run_built(&ws, release).stdout, expected);
}

#[test]
fn a_panic_in_the_body_ends_the_program_with_nothing_dropped_twice() {
    let program = format!(
        "{PRELUDE}
fn main() {{
    let a = noisy(\"a\");
    let b = noisy(\"b\");
    call(|| {{
        take(a);
        if b.name.len() == 1 {{
            panic(\"stop\");
        }}
    }});
}}
"
    );
    let out = common::run(&program);
    assert_ne!(out.code, 0);
    assert_eq!(out.stdout, "take a\ndrop a\n");
    assert!(out.stderr.contains("stop"), "{}", out.stderr);
}

#[test]
fn what_a_once_closure_refuses() {
    let out = diagnostics(
        r#"
fn take(_s: String) {}
fn twice(f: ||) {
    f();
    f();
}
fn call(f: once ||) {
    f();
}
fn give() -> once || {
    let n = String::from("x");
    || take(n)
}
struct Job {
    run: once ||,
}
impl Job {
    fn peek(&self) {
        (self.run)();
    }
}

fn main() {
    let a = String::from("a");
    twice(|| take(a));
    let b = String::from("b");
    let plain = || take(b);
    call(plain);
    let f = give();
    f();
    f();
    let g = give();
    for _i in 0..3 {
        g();
    }
    let jobs: Vec<once ||> = Vec::new();
    (jobs[0])();
    let c = String::from("c");
    let outer = || call(|| take(c));
    outer();
}
"#,
    );
    let reference = "calling a `once` closure uses it up, which needs the closure itself and not a \
                     reference to it or an element of a collection; keep it in an `Option` and call \
                     `take()`, or remove it from the collection";
    let other = "use `.clone()`, pass the value to the closure as an argument, or keep it in an \
                 `Option` and call `take()`";
    assert_eq!(
        out,
        format!(
            "src/main.ebe:19: Error: {reference}\n\
             src/main.ebe:25: Error: a closure cannot give away `a`: parameter `f` of `twice` is `||`, so it \
             may call the closure more than once; if it calls it at most once, declare it as a `once` closure; \
             otherwise {other}\n\
             src/main.ebe:27: Error: a closure cannot give away `b`: it owns what it captured and may be called \
             more than once; if it is called at most once, give it a `once` type, as in \
             `let f: once || = ..`; otherwise {other}\n\
             src/main.ebe:31: Error: use of moved value `f`\n  \
             note at line 30: this call of the `once` closure used it up\n\
             src/main.ebe:34: Error: use of possibly moved value `g`: it is moved on another path or in a \
             previous loop iteration\n  \
             note at line 34: this call of the `once` closure used it up, the previous time around the loop\n\
             src/main.ebe:37: Error: {reference}\n\
             src/main.ebe:39: Error: a closure inside a closure cannot take `c` with it: the outer closure owns \
             it and may be called more than once. Capture a reference or a clone instead, or give the outer \
             closure a `once` type\n"
        )
    );
}

#[test]
fn a_once_closure_is_not_an_ordinary_one() {
    let out = diagnostics(
        r#"
fn twice(f: ||) {
    f();
    f();
}

fn main() {
    let a: once || = || {};
    twice(a);
    let b: once || = || {};
    let _c: || = b;
    let d: sync once || = || {};
    let e: once send || = || {};
}
"#,
    );
    assert_eq!(
        out,
        "src/main.ebe:9: Error: mismatched types: expected `||`, found `once ||`; this closure can be called \
         one time only, and parameter `f` of `twice` is `||`, which may call it more than once\n\
         src/main.ebe:11: Error: mismatched types: expected `||`, found `once ||`; a `once` closure can be \
         called one time only, and this type allows more calls\n\
         src/main.ebe:12: Error: of `send`, `sync` and `once`, only `send` and `once` go together, as \
         `send once`\n\
         src/main.ebe:13: Error: write `send once`, not `once send`\n"
    );
}

#[test]
fn threads_ask_send_of_a_once_closure() {
    let out = diagnostics(
        r#"
use core::thread;

fn main() {
    let mut n = 0;
    let p = &mut n;
    thread::spawn(|| { *p += 1; });
}
"#,
    );
    assert!(out.starts_with("src/main.ebe:7: Error: `&mut i32` is not `Send`"), "{out}");
}

#[test]
fn the_body_is_checked_as_a_function_that_owns_its_captures() {
    let out = diagnostics(
        r#"
fn use_ref(f: once || -> &String) {
    println("{}", f());
}

fn main() {
    let a = String::from("a");
    use_ref(|| &a);
    let mut count = 0;
    let none: Option<i32> = None;
    println("{}", none.unwrap_or_else(|| {
        count += 1;
        2
    }));
    let mut values: Vec<i32> = Vec::new();
    values.push(1);
    let t: once || = || {
        let first = &values[0];
        values.push(2);
        println("{}", first);
    };
    t();
}
"#,
    );
    for wanted in [
        "src/main.ebe:8: Error: returns a reference to `a`, which is dropped when the closure returns",
        "src/main.ebe:12: Warning: the value assigned to `count` is never read",
        "src/main.ebe:20: Warning: `first` points into `values`",
    ] {
        assert!(out.contains(wanted), "{wanted}\n{out}");
    }
}

#[test]
fn once_is_still_a_name() {
    let out = common::run(
        r#"
struct Flags {
    once: bool,
}

fn once(send: i32) -> i32 {
    send + 1
}

fn main() {
    let f = Flags { once: true };
    let g: once |i32| -> i32 = once;
    println("{} {}", f.once, g(1));
}
"#,
    );
    assert_eq!((out.code, out.stdout.as_str()), (0, "true 2\n"), "{}", out.stderr);
}
