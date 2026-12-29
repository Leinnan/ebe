//! `#[test]` functions and the executable that runs them.

mod common;

use std::process::Command;
use std::time::Duration;

use common::{Workspace, errors, render, run};
use ebe_engine::BuildOptions;
use ebe_engine::runner::{self, Collect, JsonLines, RunOptions, Status};

fn names(tests: &[ebe_engine::TestInfo]) -> Vec<&str> {
    tests.iter().map(|t| t.name.as_str()).collect()
}

fn assert_contains(output: &str, needle: &str) {
    assert!(output.contains(needle), "expected `{needle}` in:\n{output}");
}

const PROGRAM: &str = r#"
use shapes::area;

fn main() {
    println("{}", area(2, 3));
}

#[test]
fn area_of_a_rectangle() {
    assert_eq(area(2, 3), 6);
}

#[test]
fn wrong_on_purpose() {
    let names: Vec<str> = "a b".split(" ").collect();
    assert_eq(names, "a c".split(" ").collect::<Vec<_>>());
}

#[test]
fn a_test_may_return_a_result() -> Result<(), str> {
    Err("gave up")
}

#[test]
fn values_differ() {
    assert_ne(1, 2);
    assert_ne(String::from("x"), String::from("x"));
}
"#;

const SHAPES: &str = r#"
pub fn area(w: i32, h: i32) -> i32 { w * h }

#[test]
fn zero_sized() {
    assert_eq(area(0, 9), 0);
    assert(area(1, 1) == 1, "one by one");
}
"#;

#[test]
fn tests_are_collected_and_run_one_at_a_time() {
    let ws = Workspace::new(&[("src/main.ebe", PROGRAM), ("src/shapes/shapes.ebe", SHAPES)]);
    let engine = ws.engine();
    let result = engine.build_tests(BuildOptions::default());
    let exe = result.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &result)));
    assert_eq!(
        names(&result.tests),
        [
            "a_test_may_return_a_result",
            "area_of_a_rectangle",
            "shapes::zero_sized",
            "values_differ",
            "wrong_on_purpose"
        ]
    );
    assert_eq!(result.tests[1].location, "src/main.ebe:9");
    assert_eq!(result.tests[2].location, "src/shapes/shapes.ebe:5");
    assert!(
        exe.ends_with(format!(".ebe/test/dev/cranelift/app-test{}", std::env::consts::EXE_SUFFIX)),
        "{}",
        exe.display()
    );

    let run_test = |index: &str| {
        let out = Command::new(&exe).arg(index).env("EBE_BACKTRACE", "0").output().unwrap();
        (out.status.code(), String::from_utf8_lossy(&out.stderr).to_string())
    };
    assert_eq!(run_test("0"), (Some(1), "Error: gave up\n".to_string()));
    assert_eq!(run_test("1"), (Some(0), String::new()));
    assert_eq!(run_test("2"), (Some(0), String::new()));
    let (code, stderr) = run_test("3");
    assert_ne!(code, Some(0));
    assert_eq!(
        stderr,
        "panic at src/main.ebe:27: assertion `left != right` failed\n  left: \"x\"\n right: \"x\"\n"
    );
    let (code, stderr) = run_test("4");
    assert_ne!(code, Some(0));
    assert_eq!(
        stderr,
        "panic at src/main.ebe:16: assertion `left == right` failed\n  left: [\"a\", \"b\"]\n right: [\"a\", \"c\"]\n"
    );
    // no number, or one that names no test
    assert_eq!(run_test("99").0, Some(2));
    assert_eq!(Command::new(&exe).output().unwrap().status.code(), Some(2));

    // the program itself still builds and does not run the tests
    let program = engine.build();
    let out = Command::new(program.output.unwrap()).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "6\n");
}

#[test]
fn a_package_without_main_can_be_tested() {
    let ws = Workspace::new(&[(
        "src/lib.ebe",
        "pub fn twice(x: i32) -> i32 { x * 2 }\n\n#[test]\nfn doubles() {\n    assert_eq(twice(4), 8);\n}\n",
    )]);
    let engine = ws.engine();
    let result = engine.build_tests(BuildOptions::default());
    let exe = result.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &result)));
    assert_eq!(names(&result.tests), ["doubles"]);
    assert!(Command::new(&exe).arg("0").output().unwrap().status.success());
    assert!(engine.build().output.is_none());
}

#[test]
fn test_functions_have_a_fixed_shape() {
    let out = errors(
        r#"
struct S { x: i32 }

impl S {
    #[test]
    fn method(&self) {}
}

#[test]
fn takes(x: i32) {}

#[test]
fn returns() -> i32 { 1 }

#[test]
fn generic<T>() {}

#[test]
fn fine() {}

fn main() {
    assert_eq(1, "one");
    assert_eq(1);
}
"#,
    );
    let shape = "Error: a test must take nothing or `t: &mut testing::Test`, and return `()` or `Result<(), E>`";
    assert_contains(
        &out,
        ":5: Error: `#[test]` is only allowed on functions outside `impl` and `extern` blocks",
    );
    assert_contains(&out, &format!(":10: {shape}"));
    assert_contains(&out, &format!(":13: {shape}"));
    assert_contains(&out, &format!(":16: {shape}"));
    assert_contains(&out, ":22: Error: mismatched types: expected `i32`, found `str`");
    assert_contains(
        &out,
        ":23: Error: `assert_eq` needs two values to compare, and can take a message after them",
    );
}

#[test]
fn assert_eq_evaluates_its_arguments_once() {
    let out = run(r#"
struct Counter { n: i32 }

impl Counter {
    fn next(&mut self) -> i32 {
        self.n += 1;
        self.n
    }
}

fn main() {
    let mut c = Counter { n: 0 };
    assert_eq(c.next(), 1);
    assert_ne(c.next(), 1);
    assert_eq(Some(String::from("a")), Some(String::from("a")));
    assert_eq((), ());
    println("{}", c.n);
}
"#);
    assert_eq!(out.stdout, "2\n", "stderr: {}", out.stderr);
}

const TROUBLE: &str = r#"
use core::process;
use core::time::{sleep, Duration};

#[test]
fn passes() {
    println("quiet");
}

#[test]
fn hangs() {
    sleep(Duration::from_secs(60));
}

#[test]
fn aborts() {
    process::abort();
}

#[test]
fn exits_with_three() {
    process::exit(3);
}

#[test]
fn interleaves() {
    println("one");
    eprintln("two");
    println("three");
    eprintln("four");
    panic("done");
}
"#;

#[test]
fn the_runner_stops_slow_tests_and_says_why_tests_failed() {
    let ws = Workspace::new(&[("src/lib.ebe", TROUBLE)]);
    let result = ws.engine().build_tests(BuildOptions::default());
    let exe = result.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &result)));
    // long enough for a program that does nothing on a busy machine, which may also look at
    // a new executable before it runs it
    let options = RunOptions { timeout: Some(Duration::from_secs(8)), ..RunOptions::default() };

    let mut collect = Collect::default();
    let started = std::time::Instant::now();
    let summary = runner::run(&ws.root, &exe, &result.tests, &options, &mut collect);
    // the tests ran side by side, and the slow one was stopped
    assert!(started.elapsed() < Duration::from_secs(25), "{:?}", started.elapsed());
    assert_eq!((summary.passed, summary.failed), (1, 4), "{}", collect.failures());
    let outcome = |name: &str| collect.outcomes.iter().find(|o| o.name == name).unwrap();
    // reported in the order of the list
    assert_eq!(
        collect.outcomes.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(),
        names(&result.tests)
    );

    assert_eq!(outcome("passes").status, Status::Passed);
    assert_eq!(outcome("passes").output, "quiet\n");
    assert_eq!(outcome("hangs").reason.as_deref(), Some("timed out after 8s"));
    assert_eq!(outcome("exits_with_three").reason.as_deref(), Some("exited with code 3"));
    #[cfg(unix)]
    assert_eq!(outcome("aborts").reason.as_deref(), Some("killed by signal 6 (SIGABRT)"));
    #[cfg(windows)]
    assert_eq!(outcome("aborts").reason.as_deref(), Some("exited with code 3"));
    // both streams arrive in the order they were written, and a panic needs no reason
    let interleaves = outcome("interleaves");
    assert_eq!(interleaves.output, "one\ntwo\nthree\nfour\npanic at src/lib.ebe:31: done\n");
    assert_eq!(interleaves.reason, None);

    // JSON lines for tools
    let mut json = Vec::new();
    let only = RunOptions { filters: vec!["passes".into(), "three".into()], ..options.clone() };
    runner::run(&ws.root, &exe, &result.tests, &only, &mut JsonLines::new(&mut json));
    let events: Vec<serde_json::Value> = String::from_utf8(json)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(events.len(), 4);
    assert_eq!(events[0]["event"], "started");
    assert_eq!(events[0]["test_count"], 2);
    assert_eq!(events[0]["filtered_out"], 3);
    assert_eq!(events[1]["name"], "exits_with_three");
    assert_eq!(events[1]["event"], "failed");
    assert_eq!(events[1]["reason"], "exited with code 3");
    assert_eq!(events[2]["name"], "passes");
    assert_eq!(events[2]["output"], "quiet\n");
    assert_eq!(events[3]["type"], "suite");
    assert_eq!(events[3]["event"], "failed");
    assert_eq!((events[3]["passed"].as_u64(), events[3]["failed"].as_u64()), (Some(1), Some(1)));

    // the tests a run would choose, without running them
    let exact = RunOptions {
        filters: vec!["passes".into(), "hang".into()],
        exact: true,
        ..RunOptions::default()
    };
    assert_eq!(runner::list(&result.tests, &exact, false), "passes\n");
    let listed: serde_json::Value =
        serde_json::from_str(runner::list(&result.tests, &exact, true).trim()).unwrap();
    assert_eq!(listed["location"], "src/lib.ebe:6");
}

#[test]
fn long_panic_messages_are_not_cut_short() {
    let out = run(r#"
fn main() {
    let mut long = String::new();
    for _ in 0..300 {
        long.push_str("word ");
    }
    long.push_str("end");
    panic("{}", long);
}
"#);
    assert!(
        out.stderr.ends_with("word word end\n"),
        "{}",
        &out.stderr[out.stderr.len().saturating_sub(100)..]
    );
    assert_eq!(out.stderr.len(), "panic at src/main.ebe:8: ".len() + 300 * 5 + 4);
}

const MARKED: &str = r#"
#[test(ignore = "needs a display")]
fn opens_a_window() {
    panic("no display here");
}

#[test(ignore)]
fn slow() {}

#[test(panics = "out of bounds")]
fn indexes_too_far() {
    let v: Vec<i32> = Vec::new();
    println("{}", v[3]);
}

#[test(panics = "out of bounds")]
fn panics_differently() {
    panic("something else");
}

#[test(panics = "out of bounds")]
fn does_not_panic() {}

#[test(panics = "out of bounds")]
fn returns_an_error() -> Result<(), str> {
    Err("no")
}
"#;

#[test]
fn ignored_tests_and_tests_that_must_panic() {
    let ws = Workspace::new(&[("src/lib.ebe", MARKED)]);
    let result = ws.engine().build_tests(BuildOptions::default());
    let exe = result.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &result)));
    let window = result.tests.iter().find(|t| t.name == "opens_a_window").unwrap();
    assert_eq!(window.ignore.as_deref(), Some("needs a display"));
    assert_eq!(result.tests.iter().find(|t| t.name == "slow").unwrap().ignore.as_deref(), Some(""));
    assert_eq!(
        result.tests.iter().find(|t| t.name == "does_not_panic").unwrap().panics.as_deref(),
        Some("out of bounds")
    );

    let run = |options: RunOptions| {
        let mut collect = Collect::default();
        let summary = runner::run(&ws.root, &exe, &result.tests, &options, &mut collect);
        (summary, collect.outcomes)
    };
    let (summary, outcomes) = run(RunOptions::default());
    assert_eq!((summary.passed, summary.failed, summary.ignored), (1, 3, 2));
    let outcome = |name: &str| outcomes.iter().find(|o| o.name == name).unwrap().clone();
    assert_eq!(outcome("opens_a_window").status, Status::Ignored);
    assert_eq!(outcome("opens_a_window").reason.as_deref(), Some("needs a display"));
    assert_eq!(outcome("slow").reason, None);
    assert_eq!(outcome("indexes_too_far").status, Status::Passed);
    assert_eq!(
        outcome("panics_differently").reason.as_deref(),
        Some("panicked, but the message does not contain `out of bounds`")
    );
    assert_eq!(
        outcome("does_not_panic").reason.as_deref(),
        Some("did not panic; it should have panicked with `out of bounds`")
    );
    assert_eq!(outcome("returns_an_error").status, Status::Failed);
    assert_eq!(outcome("returns_an_error").output, "Error: no\n");

    // the ignored ones only, or all of them
    let (summary, outcomes) =
        run(RunOptions { ignored: runner::Ignored::Only, ..RunOptions::default() });
    assert_eq!((summary.passed, summary.failed, summary.filtered), (1, 1, 4));
    assert_eq!(outcomes[0].output, "panic at src/lib.ebe:4: no display here\n");
    let (summary, _) =
        run(RunOptions { ignored: runner::Ignored::Include, ..RunOptions::default() });
    assert_eq!((summary.passed, summary.failed, summary.ignored), (2, 4, 0));
}

#[test]
fn test_attributes_take_known_arguments() {
    let out = errors(
        r#"
#[test(sometimes)]
fn unknown() {}

#[test(panics)]
fn no_text() {}

#[test(panics = "")]
fn empty_text() {}

#[test(ignore, panics = "boom")]
fn fine() {}

#[test(allow_leaks = "")]
fn no_reason() {}

fn main() {}
"#,
    );
    assert_contains(
        &out,
        ":2: Error: `#[test]` takes `ignore`, `ignore = \"reason\"`, `panics = \"text of the message\"` and \
         `allow_leaks = \"reason\"`",
    );
    assert_contains(&out, ":5: Error: `panics` needs text the panic message must contain");
    assert_contains(&out, ":8: Error: `panics` needs text the panic message must contain");
    assert!(!out.contains(":11:"), "{out}");
    assert_contains(&out, ":14: Error: `allow_leaks` needs the reason the test may leak memory");
}

// Leaks are looked for where the program's static data is found: macOS and Linux.
const THREADED: &str = r#"
use core::testing::Test;
use core::{process, thread};
use core::sync::Atomic;
use core::time::{sleep, Duration};

fn lose() {
    forget(format("lost {}", 1));
}

// the process of the test ends long before the thread does
fn linger() {
    thread::spawn(|| sleep(Duration::from_secs(20))).detach();
}

#[test]
fn alone() {
    lose();
}

#[test]
fn with_a_thread() {
    linger();
    lose();
}

static HOLDING: Atomic<bool> = Atomic::new(false);

/// What a thread that still runs holds is not leaked, on its stack or in a thread-local.
#[test]
fn a_thread_holds_memory() {
    thread::spawn(|| {
        let held = format("held {}", 1);
        let boxed = Box::new(7);
        HOLDING.store(true);
        sleep(Duration::from_secs(20));
        println("{} {}", held, boxed);
    })
    .detach();
    while !HOLDING.load() {
        sleep(Duration::from_millis(1));
    }
}

#[test(allow_leaks = "on purpose")]
fn allowed() {
    linger();
    lose();
}

#[test]
fn skips(t: &mut Test) {
    linger();
    t.skip("not here");
}

#[test]
fn exits() {
    lose();
    process::exit(0);
}

#[test]
fn exits_on_another_thread() {
    let worker = thread::spawn(|| {
        lose();
        process::exit(0);
    });
    worker.join();
}
"#;

#[test]
fn a_test_is_checked_for_leaks_while_its_threads_run() {
    let ws = Workspace::new(&[("src/lib.ebe", THREADED)]);
    let result = ws.engine().build_tests(BuildOptions::default());
    let exe = result.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &result)));
    let mut collect = Collect::default();
    let summary = runner::run(&ws.root, &exe, &result.tests, &RunOptions::default(), &mut collect);
    let outcome = |name: &str| collect.outcomes.iter().find(|o| o.name == name).unwrap();
    for name in ["alone", "with_a_thread", "exits", "exits_on_another_thread"] {
        let o = outcome(name);
        assert_eq!(
            (o.status, o.leaked.map(|l| l.0)),
            (Status::Failed, Some(1)),
            "{name}: {}",
            o.output
        );
        assert_eq!(o.output.matches("not referred to").count(), 1, "{name}: {}", o.output);
        assert!(!o.output.contains("when the program ended"), "{name}: {}", o.output);
    }
    for name in ["a_thread_holds_memory", "allowed", "skips"] {
        let o = outcome(name);
        assert_eq!((o.status != Status::Failed, o.leaked), (true, None), "{name}: {}", o.output);
    }
    assert_eq!(summary.leaks_unchecked, 0, "{}", collect.failures());

    // `--leaks strict` adds what only the stack of a running thread refers to
    let strict = RunOptions { leaks: runner::Leaks::Strict, ..RunOptions::default() };
    let mut json = Vec::new();
    runner::run(&ws.root, &exe, &result.tests, &strict, &mut JsonLines::new(&mut json));
    let events: Vec<serde_json::Value> = String::from_utf8(json)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let event = |name: &str| events.iter().find(|e| e["name"] == name).unwrap();
    assert_eq!(event("a_thread_holds_memory")["event"], "ok");
    assert!(
        event("a_thread_holds_memory")["possibly_leaked"]["blocks"].as_u64() >= Some(2),
        "{events:?}"
    );
    assert_eq!(event("alone")["event"], "failed");
    assert_eq!(event("alone")["possibly_leaked"], serde_json::Value::Null);
    assert_eq!(event("allowed")["possibly_leaked"], serde_json::Value::Null);
    let suite = events.last().unwrap();
    assert!(suite["possibly_leaked"].as_u64() >= Some(1), "{suite}");

    let mut pretty = Vec::new();
    let only = RunOptions { filters: vec!["a_thread_holds_memory".into()], ..strict };
    let summary = runner::run(
        &ws.root,
        &exe,
        &result.tests,
        &only,
        &mut runner::Pretty::new(&mut pretty, false, false),
    );
    assert_eq!((summary.passed, summary.failed, summary.possibly_leaked), (1, 0, 1));
    let pretty = String::from_utf8(pretty).unwrap();
    assert_contains(&pretty, "test a_thread_holds_memory ... ok, possibly leaked ");
    assert_contains(&pretty, "possibly leaked: only a stack slot or a register refers to");
    assert_contains(&pretty, "; 1 possibly leaked;");
}

/// A thread that blocks every signal cannot be stopped on Linux, so nothing is searched and
/// the test is marked. Elsewhere every thread can be stopped.
#[cfg(target_os = "linux")]
const UNSTOPPABLE: &str = r#"
use core::sync::Atomic;
use core::thread;
use core::time::{sleep, Duration};

extern "C" {
    fn sigfillset(set: *u64) -> i32;
    fn pthread_sigmask(how: i32, set: *u64, old: *u64) -> i32;
}

static BLOCKED: Atomic<bool> = Atomic::new(false);

fn linger() {
    thread::spawn(|| {
        let mut all: [u64; 16] = [0; 16];
        unchecked {
            sigfillset(all.as_mut_slice().ptr());
            // SIG_BLOCK
            pthread_sigmask(0, all.as_mut_slice().ptr(), null());
        }
        BLOCKED.store(true);
        sleep(Duration::from_secs(20));
    })
    .detach();
    while !BLOCKED.load() {
        sleep(Duration::from_millis(1));
    }
}

#[test]
fn with_a_thread_that_cannot_be_stopped() {
    linger();
    forget(format("lost {}", 1));
}
"#;

#[cfg(target_os = "linux")]
#[test]
fn a_test_that_could_not_be_checked_for_leaks_is_marked() {
    let ws = Workspace::new(&[("src/lib.ebe", UNSTOPPABLE)]);
    let result = ws.engine().build_tests(BuildOptions::default());
    let exe = result.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &result)));
    let why = "1 thread could not be stopped";
    let mut pretty = Vec::new();
    let options = RunOptions::default();
    let summary = runner::run(
        &ws.root,
        &exe,
        &result.tests,
        &options,
        &mut runner::Pretty::new(&mut pretty, false, false),
    );
    assert_eq!(summary.leaks_unchecked, 1);
    let pretty = String::from_utf8(pretty).unwrap();
    assert_contains(
        &pretty,
        &format!("test with_a_thread_that_cannot_be_stopped ... ok (leaks not checked: {why})\n"),
    );
    assert_contains(&pretty, "test result: ok. 1 passed; 0 failed; 1 not checked for leaks;");
    let mut json = Vec::new();
    runner::run(&ws.root, &exe, &result.tests, &options, &mut JsonLines::new(&mut json));
    let events: Vec<serde_json::Value> = String::from_utf8(json)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(events[1]["event"], "ok");
    assert_eq!(events[1]["leaks_unchecked"], why);
    assert_eq!(events[2]["leaks_unchecked"], 1);
}

const LEAKING: &str = r#"
use core::testing::Test;

fn lose(n: i32) {
    forget(format("lost {}", n));
}

#[test]
fn frees_what_it_allocates() {
    let mut kept: Vec<String> = Vec::new();
    kept.push(format("kept {}", 1));
    assert_eq(kept.len(), 1);
}

#[test]
fn leaks() {
    lose(1);
    lose(2);
}

#[test(allow_leaks = "on purpose")]
fn leaks_on_purpose() {
    lose(3);
}

#[test]
fn leaks_and_fails() {
    lose(4);
    panic("no");
}

#[test]
fn leaks_and_skips(t: &mut Test) {
    lose(5);
    t.skip("not here");
}
"#;

#[test]
fn a_passing_test_that_leaks_is_flagged() {
    let ws = Workspace::new(&[("src/lib.ebe", LEAKING)]);
    let result = ws.engine().build_tests(BuildOptions::default());
    let exe = result.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &result)));
    let allowed = result.tests.iter().find(|t| t.name == "leaks_on_purpose").unwrap();
    assert_eq!(allowed.allow_leaks.as_deref(), Some("on purpose"));
    let run = |leaks: runner::Leaks| {
        let mut collect = Collect::default();
        let summary = runner::run(
            &ws.root,
            &exe,
            &result.tests,
            &RunOptions { leaks, ..RunOptions::default() },
            &mut collect,
        );
        (summary, collect.outcomes)
    };

    // a warning: the test passes, with the report in its output
    let (summary, outcomes) = run(runner::Leaks::Warn);
    let outcome = |name: &str| outcomes.iter().find(|o| o.name == name).unwrap().clone();
    assert_eq!((summary.passed, summary.failed, summary.skipped, summary.leaked), (3, 1, 1, 1));
    let leaks = outcome("leaks");
    assert_eq!((leaks.status, leaks.leaked), (Status::Passed, Some((2, 20))), "{}", leaks.output);
    assert_contains(&leaks.output, "  1 block, 10 bytes: 10 x u8\n    the first allocation #");
    assert_contains(&leaks.output, "      lose   src/lib.ebe:5\n      leaks  src/lib.ebe:17\n");
    // a test that fails, skips or may leak is not looked at
    for name in
        ["frees_what_it_allocates", "leaks_on_purpose", "leaks_and_fails", "leaks_and_skips"]
    {
        assert_eq!(outcome(name).leaked, None, "{name}: {}", outcome(name).output);
        assert!(
            !outcome(name).output.contains("not referred to"),
            "{name}: {}",
            outcome(name).output
        );
    }

    // a failure, by default
    assert_eq!(RunOptions::default().leaks, runner::Leaks::Fail);
    let (summary, outcomes) = run(runner::Leaks::Fail);
    assert_eq!((summary.passed, summary.failed, summary.leaked), (2, 2, 0));
    let leaks = outcomes.iter().find(|o| o.name == "leaks").unwrap();
    assert_eq!(leaks.status, Status::Failed);
    assert_eq!(leaks.reason.as_deref(), Some("leaked 2 blocks (20 bytes)"));

    let (summary, outcomes) = run(runner::Leaks::Off);
    assert_eq!((summary.passed, summary.leaked), (3, 0));
    assert!(outcomes.iter().all(|o| o.leaked.is_none() && !o.output.contains("not referred to")));

    // what people and tools see
    let mut pretty = Vec::new();
    let only = RunOptions {
        filters: vec!["leaks".into()],
        exact: true,
        leaks: runner::Leaks::Warn,
        ..RunOptions::default()
    };
    runner::run(
        &ws.root,
        &exe,
        &result.tests,
        &only,
        &mut runner::Pretty::new(&mut pretty, false, false),
    );
    let pretty = String::from_utf8(pretty).unwrap();
    assert_contains(&pretty, "test leaks ... ok, leaked 2 blocks (20 bytes)\n");
    assert_contains(&pretty, "---- leaks ----\nebe: 2 blocks (20 bytes)");
    assert_contains(
        &pretty,
        "warning: the test passed, but left memory allocated that nothing refers to",
    );
    assert_contains(&pretty, "test result: ok. 1 passed; 0 failed; 1 leaked;");
    let mut json = Vec::new();
    runner::run(&ws.root, &exe, &result.tests, &only, &mut JsonLines::new(&mut json));
    let events: Vec<serde_json::Value> = String::from_utf8(json)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(events[1]["leaked"], serde_json::json!({ "blocks": 2, "bytes": 20 }));
    assert_eq!(events[2]["leaked"], 1);
}

#[test]
fn failed_assertions_show_their_message_and_where_values_differ() {
    let program = r#"
fn main(args: Vec<String>) {
    let which = args[1].as_str();
    if which == "message" {
        assert_eq(2 + 2, 5, "adding {} and {}", 2, 2);
    }
    if which == "lines" {
        assert_eq("first\nsecond\nthird", "first\nsecond!\nthird\nfourth");
    }
    if which == "long" {
        assert_eq("the quick brown fox", "the quick brawn fox");
    }
    if which == "lazy" {
        let mut made = 0;
        assert_eq(1, 1, "{}", { made += 1; made });
        assert_ne(1, 2, "{}", { made += 1; made });
        println("{}", made);
    }
}
"#;
    let stderr = |which: &str| common::run_with(program, &[which], "").stderr;
    assert_eq!(
        stderr("message"),
        "panic at src/main.ebe:5: assertion `left == right` failed: adding 2 and 2\n  left: 4\n right: 5\n"
    );
    assert_eq!(
        stderr("lines"),
        "panic at src/main.ebe:8: assertion `left == right` failed\n  left: \"first\\nsecond\\nthird\"\n \
         right: \"first\\nsecond!\\nthird\\nfourth\"\n\nline by line (- left, + right):\n  first\n- second\n\
         + second!\n  third\n+ fourth\n"
    );
    assert_eq!(
        stderr("long"),
        "panic at src/main.ebe:11: assertion `left == right` failed\n  left: \"the quick brown fox\"\n \
         right: \"the quick brawn fox\"\n                     ^ from here\n"
    );
    // a message is only made when the assertion fails
    assert_eq!(common::run_with(program, &["lazy"], "").stdout, "0\n");
}

#[test]
fn test_files_belong_to_their_package_but_not_to_programs() {
    let ws = Workspace::new(&[
        ("src/main.ebe", "use shapes::area;\n\nfn main() {\n    println(\"{}\", area(2, 3));\n}\n"),
        (
            "src/shapes/shapes.ebe",
            "pub struct Rect { pub w: i32, pub h: i32 }\n\npub fn area(w: i32, h: i32) -> i32 { w * h }\n\nfn secret() -> i32 { 7 }\n",
        ),
        (
            "src/shapes/area_test.ebe",
            "struct Fixture { r: Rect }\n\nfn fixture() -> Fixture { Fixture { r: Rect { w: 2, h: 5 } } }\n\n\
             #[test]\nfn uses_private_items() {\n    assert_eq(secret(), 7);\n    let f = fixture();\n    assert_eq(area(f.r.w, f.r.h), 10);\n}\n",
        ),
        // what tests read is not code, even when it looks like it
        ("src/shapes/testdata/broken.ebe", "fn not_code( {\n"),
    ]);
    let engine = ws.engine();
    let tests = engine.build_tests(BuildOptions::default());
    let exe = tests.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &tests)));
    assert_eq!(names(&tests.tests), ["shapes::uses_private_items"]);
    assert!(Command::new(&exe).arg("0").output().unwrap().status.success());

    // an error in a test file does not stop the program, only the tests
    ws.write("src/shapes/broken_test.ebe", "#[test]\nfn broken() {\n    let x: i32 = \"no\";\n}\n");
    let program = engine.build();
    let out = Command::new(
        program.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &program))),
    )
    .output()
    .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "6\n");
    let tests = engine.build_tests(BuildOptions::default());
    assert!(tests.output.is_none());
    assert_contains(&render(&ws.root, &tests), "broken_test.ebe:3: Error: mismatched types");
}

#[test]
fn only_tests_use_test_code() {
    let ws = Workspace::new(&[
        (
            "src/main.ebe",
            "fn main() {\n    println(\"{}\", helper());\n    inline();\n}\n\n#[test]\nfn inline() {}\n",
        ),
        (
            "src/main_test.ebe",
            "pub fn helper() -> i32 { 1 }\n\npub struct Probe;\n\nimpl Fmt for Probe {\n    fn fmt(&self, w: &mut String) { w.push_str(\"probe\"); }\n}\n",
        ),
        ("src/shapes/shapes.ebe", "pub struct Rect { pub w: i32 }\n"),
        (
            "src/shapes/rect_test.ebe",
            "impl Fmt for Rect {\n    fn fmt(&self, w: &mut String) { w.push_str(\"rect\"); }\n}\n",
        ),
    ]);
    let out = render(&ws.root, &ws.engine().build_tests(BuildOptions::default()));
    let rule = "Error: this is test code, written in a `_test.ebe` file or as a `#[test]`, and only tests can use it";
    assert_contains(&out, &format!("main.ebe:2: {rule}"));
    assert_contains(&out, &format!("main.ebe:3: {rule}"));
    assert_contains(
        &out,
        "rect_test.ebe:1: Error: an impl in a test file must be for a type or of a trait the tests define",
    );
    // an impl for a type of the tests is fine
    assert!(!out.contains("main_test.ebe:5:"), "{out}");
}

const CONTEXT: &str = r#"
use core::testing::Test;

#[test]
fn table(t: &mut Test) {
    for text in ["1", "x", "2"] {
        t.run(text, |sub: &mut Test| {
            if text.parse_int().is_err() {
                sub.error(format("{:?} is not a number", text));
            }
        });
    }
    println("the table went on");
}

#[test]
fn fatal(t: &mut Test) {
    t.cleanup(|| println("cleaned up"));
    t.fatal("cannot go on");
}

#[test]
fn skips(t: &mut Test) {
    t.cleanup(|| println("cleaned up"));
    t.skip("no network here");
}

#[test]
fn stops_in_a_subtest(t: &mut Test) {
    t.run("first", |_sub: &mut Test| {});
    t.run("second", |_sub: &mut Test| { panic("boom"); });
    t.run("third", |_sub: &mut Test| {});
}

#[test]
fn golden(t: &mut Test) {
    t.golden("out.txt", "one\ntwo\n");
}

#[test]
fn leaves_no_scratch(t: &mut Test) {
    let dir = t.temp_dir();
    println("{}", dir);
}
"#;

#[test]
fn tests_with_a_context_report_without_stopping_and_clean_up() {
    let ws = Workspace::new(&[("src/lib_test.ebe", CONTEXT)]);
    let result = ws.engine().build_tests(BuildOptions::default());
    let exe = result.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &result)));
    let run = |options: RunOptions| {
        let mut collect = Collect::default();
        runner::run(&ws.root, &exe, &result.tests, &options, &mut collect);
        collect.outcomes
    };
    let outcomes = run(RunOptions::default());
    let outcome = |name: &str| outcomes.iter().find(|o| o.name == name).unwrap().clone();

    let table = outcome("table");
    assert_eq!(table.status, Status::Failed);
    assert_eq!(table.output, "src/lib_test.ebe:9: \"x\" is not a number\nthe table went on\n");
    let subs: Vec<(String, Status)> =
        table.subtests.iter().map(|s| (s.name.clone(), s.status)).collect();
    assert_eq!(
        subs,
        [
            ("table/1".into(), Status::Passed),
            ("table/x".into(), Status::Failed),
            ("table/2".into(), Status::Passed)
        ]
    );

    assert_eq!(outcome("fatal").output, "src/lib_test.ebe:19: cannot go on\ncleaned up\n");
    assert_eq!(outcome("skips").status, Status::Skipped);
    assert_eq!(outcome("skips").reason.as_deref(), Some("no network here"));
    assert_eq!(outcome("skips").output, "cleaned up\n");

    // the subtest a panic stopped in fails, and the ones after it never start
    let stopped = outcome("stops_in_a_subtest");
    let subs: Vec<(String, Status)> =
        stopped.subtests.iter().map(|s| (s.name.clone(), s.status)).collect();
    assert_eq!(
        subs,
        [
            ("stops_in_a_subtest/first".into(), Status::Passed),
            ("stops_in_a_subtest/second".into(), Status::Failed)
        ]
    );

    // a golden file that is missing, then written, then out of date
    let golden = outcome("golden");
    assert_eq!(golden.status, Status::Failed);
    assert_contains(&golden.output.replace('\\', "/"), "src/testdata/out.txt: ");
    assert_contains(&golden.output, "run `ebe test --update` to write it");
    run(RunOptions { filters: vec!["golden".into()], update: true, ..RunOptions::default() });
    assert_eq!(std::fs::read_to_string(ws.path("src/testdata/out.txt")).unwrap(), "one\ntwo\n");
    assert_eq!(
        run(RunOptions { filters: vec!["golden".into()], ..RunOptions::default() })[0].status,
        Status::Passed
    );
    ws.write("src/testdata/out.txt", "one\nthree\n");
    let golden = &run(RunOptions { filters: vec!["golden".into()], ..RunOptions::default() })[0];
    assert_contains(
        &golden.output.replace('\\', "/"),
        "src/testdata/out.txt differs from what the test made (- expected, + actual):\n  one\n- three\n+ two\n",
    );

    // scratch directories are gone when the test is
    let scratch = outcome("leaves_no_scratch").output;
    assert!(!std::path::Path::new(scratch.trim()).exists(), "{scratch}");

    // a filter after `/` chooses subtests
    let only_x = run(RunOptions { filters: vec!["table/x".into()], ..RunOptions::default() });
    assert_eq!(only_x.len(), 1);
    assert_eq!(only_x[0].subtests.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["table/x"]);
}

/// A test that writes to memory it freed fails when it ends, with the report of the debug
/// allocator: the block is still in the quarantine then.
#[test]
fn a_test_that_writes_after_free_fails() {
    let ws = Workspace::new(&[(
        "src/main.ebe",
        "use core::{alloc, dealloc};\n\
         fn main() {}\n\
         #[test]\n\
         fn writes_late() { unchecked { let p = alloc::<u8>(100); dealloc(p); p.add(50).write(7); } }\n\
         #[test]\n\
         fn behaves() { unchecked { let p = alloc::<u8>(100); p.add(50).write(7); dealloc(p); } }\n",
    )]);
    let result = ws.engine().build_tests(BuildOptions::default());
    let exe = result.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &result)));
    assert_eq!(names(&result.tests), ["behaves", "writes_late"]);
    let out = Command::new(&exe).arg("0").output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let out = Command::new(&exe).arg("1").output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{stderr}");
    assert!(
        stderr.contains("ebe: a block of 100 bytes was written to after it was freed"),
        "{stderr}"
    );
}
