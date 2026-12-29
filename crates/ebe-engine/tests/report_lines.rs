//! The file and line of each frame in the reports of a development build: panics, heap
//! errors, guard page faults, stack overflows and leaks.

mod common;

use std::process::Command;

use common::{Workspace, render};
use ebe_engine::{BuildOptions, BuildProfile};

const MANIFEST: &str = "[package]\nname = \"app\"\n\n[dependencies]\nutil = { path = \"util\" }\n";

/// The lines that the assertions below name are the lines of these files.
const MAIN: &str = r#"use core::env;
use core::thread;
use helper;
use util;

fn pick<T: Clone>(v: &Vec<T>, i: usize) -> T {
    v[i].clone()
}

fn deep(n: u64) -> u64 {
    deep(n + 1) + 1
}

fn lose(n: i32) {
    forget(format("lost {}", n));
}

fn make() -> *i64 {
    unchecked { core::alloc::<i64>(4) }
}

fn release(p: *i64) {
    unchecked { core::dealloc(p) }
}

fn past_the_end(p: *i64) -> i64 {
    unchecked { p.add(4).read() }
}

fn main() {
    let which = env::var("WHICH").unwrap_or(String::new());
    let empty: Vec<i32> = Vec::new();
    if which == "generic" {
        println("{}", pick(&empty, 1));
    } else if which == "closure" {
        let mut words: Vec<i32> = Vec::new();
        words.push(2);
        words.push(1);
        words.sort_by(|a, b| {
            println("{}", pick(&empty, 2));
            a.cmp(b)
        });
    } else if which == "file" {
        helper::fail();
    } else if which == "package" {
        util::fail();
    } else if which == "core" {
        let nothing: Option<i32> = None;
        println("{}", nothing.unwrap());
    } else if which == "thread" {
        let worker = thread::spawn(|| pick(&Vec::new(), 3) + 1i32);
        println("{}", worker.join());
    } else if which == "twice" {
        let p = make();
        release(p);
        release(p);
    } else if which == "past" {
        println("{}", past_the_end(make()));
    } else if which == "overflow" {
        println("{}", deep(0));
    } else {
        lose(1);
    }
}
"#;

const HELPER: &str =
    "pub fn fail() {\n    let v: Vec<i32> = Vec::new();\n    println(\"{}\", v[0]);\n}\n";
const UTIL: &str = "pub fn fail() {\n    panic(\"no\");\n}\n";

fn workspace() -> Workspace {
    Workspace::with_manifest(
        MANIFEST,
        &[
            ("src/main.ebe", MAIN),
            ("src/helper/helper.ebe", HELPER),
            ("util/ebe.toml", "[package]\nname = \"util\"\n"),
            ("util/src/util.ebe", UTIL),
        ],
    )
}

/// What the program writes to standard error with `WHICH` and the variables of `env` set.
fn report(ws: &Workspace, options: BuildOptions, which: &str, env: &[(&str, &str)]) -> String {
    let engine = ws.engine();
    let result = engine.build_with(options);
    let Some(exe) = result.output.clone() else {
        panic!("build failed:\n{}", render(&ws.root, &result))
    };
    let mut command = Command::new(exe);
    command
        .env("WHICH", which)
        .env_remove("EBE_ALLOC")
        .env_remove("EBE_LEAKS")
        .env_remove("EBE_BACKTRACE");
    command.envs(env.iter().copied());
    String::from_utf8_lossy(&command.output().unwrap().stderr).into_owned()
}

/// The lines of the stack that follows `heading`, each with single spaces.
fn stack(text: &str, heading: &str) -> Vec<String> {
    let mut lines = text.lines().skip_while(|line| !line.ends_with(heading));
    assert!(lines.next().is_some(), "no `{heading}` in:\n{text}");
    lines
        .take_while(|line| line.starts_with("   "))
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect()
}

fn panic_stack(ws: &Workspace, which: &str) -> Vec<String> {
    stack(&report(ws, BuildOptions::default(), which, &[]), "stack backtrace:")
}

/// The line of `MAIN` that holds `text`.
fn at(text: &str) -> usize {
    MAIN.lines()
        .position(|line| line.contains(text))
        .unwrap_or_else(|| panic!("no line with {text}"))
        + 1
}

#[test]
fn a_panic_names_the_file_and_line_of_each_call() {
    let ws = workspace();
    let pick = format!("src/main.ebe:{}", at("v[i].clone()"));
    assert_eq!(
        panic_stack(&ws, "generic"),
        [format!("0: pick {pick}"), format!("1: main src/main.ebe:{}", at("pick(&empty, 1)"))]
    );
    // the calls of core between the program's own stay
    let closure = panic_stack(&ws, "closure");
    assert_eq!(closure.len(), 4, "{closure:?}");
    assert_eq!(closure[0], format!("0: pick {pick}"));
    assert!(
        closure[1].ends_with(&format!(" src/main.ebe:{}", at("pick(&empty, 2)"))),
        "{closure:?}"
    );
    assert!(closure[2].starts_with("2: sort_by core/slice.ebe:"), "{closure:?}");
    assert_eq!(closure[3], format!("3: main src/main.ebe:{}", at("words.sort_by")));
    assert_eq!(
        panic_stack(&ws, "file"),
        [
            "0: fail src/helper/helper.ebe:3".to_string(),
            format!("1: main src/main.ebe:{}", at("helper::fail"))
        ]
    );
    assert_eq!(
        panic_stack(&ws, "package"),
        [
            "0: fail util/util.ebe:2".to_string(),
            format!("1: main src/main.ebe:{}", at("util::fail"))
        ]
    );
    // a panic inside core starts at the program's call
    assert_eq!(
        panic_stack(&ws, "core"),
        [format!("0: main src/main.ebe:{}", at("nothing.unwrap"))]
    );
    // a thread's stack ends with the program's last call, not with what started the thread
    let thread = panic_stack(&ws, "thread");
    assert_eq!(thread.len(), 2, "{thread:?}");
    assert!(thread[1].ends_with(&format!(" src/main.ebe:{}", at("thread::spawn"))), "{thread:?}");
}

#[test]
fn ebe_backtrace_full_shows_the_runtime_too() {
    let ws = workspace();
    let full = report(&ws, BuildOptions::default(), "generic", &[("EBE_BACKTRACE", "full")]);
    let full = stack(&full, "stack backtrace:");
    assert!(full.iter().any(|line| line.contains(" panic_str core/rt.ebe:")), "{full:?}");
    assert!(full.iter().any(|line| line.contains(" pick src/main.ebe:")), "{full:?}");
    let leak = report(&ws, BuildOptions::default(), "", &[("EBE_BACKTRACE", "full")]);
    assert!(leak.contains(" core/string.ebe:") || leak.contains(" core/vec.ebe:"), "{leak}");
}

#[test]
fn a_leak_starts_at_the_line_of_the_program() {
    let ws = workspace();
    let text = report(&ws, BuildOptions::default(), "", &[]);
    assert_eq!(
        stack(&text, "allocated at:"),
        [
            format!("lose src/main.ebe:{}", at("forget(format")),
            format!("main src/main.ebe:{}", at("lose(1)"))
        ]
    );
    // the build again, its objects taken from the cache, reports the same
    let main = MAIN.replace("lose(1);", "lose(1); ");
    ws.write("src/main.ebe", &main);
    ws.write("src/main.ebe", MAIN);
    assert_eq!(report(&ws, BuildOptions::default(), "", &[]), text);
}

#[test]
fn a_heap_error_names_the_lines_it_was_allocated_freed_and_found_at() {
    let ws = workspace();
    for alloc in ["debug", "guard"] {
        let text = report(&ws, BuildOptions::default(), "twice", &[("EBE_ALLOC", alloc)]);
        assert!(text.contains("was freed after it was freed"), "{text}");
        let second = at("fn main()") + text_line_of_second_release();
        let make = format!("make src/main.ebe:{}", at("core::alloc::<i64>"));
        let release = format!("release src/main.ebe:{}", at("core::dealloc"));
        assert_eq!(
            stack(&text, "allocated at:"),
            [make, format!("main src/main.ebe:{}", at("let p = make()"))]
        );
        assert_eq!(
            stack(&text, "freed at:"),
            [release.clone(), format!("main src/main.ebe:{}", second - 1)]
        );
        assert_eq!(stack(&text, "found at:"), [release, format!("main src/main.ebe:{second}")]);
    }
    let text = report(&ws, BuildOptions::default(), "past", &[("EBE_ALLOC", "guard")]);
    assert!(text.contains("past its end"), "{text}");
    assert_eq!(
        stack(&text, "found at:"),
        [
            format!("past_the_end src/main.ebe:{}", at("p.add(4)")),
            format!("main src/main.ebe:{}", at("past_the_end(make"))
        ]
    );
}

/// How far below `fn main()` the second `release(p)` is.
fn text_line_of_second_release() -> usize {
    let second = MAIN.lines().enumerate().filter(|(_, line)| line.trim() == "release(p);").nth(1);
    second.expect("two calls").0 + 1 - at("fn main()")
}

/// A value dropped at the end of its scope is freed from several calls down, in `core` and in
/// code that the compiler made.
#[test]
fn a_free_by_drop_glue_names_the_line_of_the_program() {
    let ws = Workspace::single(
        "struct Node { name: String }\n\
         fn build() -> *u8 {\n\
         \x20   let mut n = Node { name: String::new() };\n\
         \x20   n.name.push_str(\"hello\");\n\
         \x20   unchecked { n.name.as_str().bytes().ptr() as *u8 }\n\
         }\n\
         fn main() {\n\
         \x20   let p = build();\n\
         \x20   unchecked { println(\"{}\", p.read()); }\n\
         }\n",
    );
    let text = report(&ws, BuildOptions::default(), "", &[("EBE_ALLOC", "guard")]);
    let freed = stack(&text, "freed at:");
    assert!(freed[0].starts_with("build src/main.ebe:"), "{text}");
}

// a stack overflow is reported on macOS and Linux
#[cfg(unix)]
#[test]
fn a_stack_overflow_names_the_line_that_recurses() {
    let ws = workspace();
    let text = report(&ws, BuildOptions::default(), "overflow", &[]);
    assert!(text.starts_with("panic: stack overflow in `deep`"), "{text}");
    let frames = stack(&text, "stack backtrace:");
    // the fault is in the call, or in the entry of the function, which makes its frame
    let (entry, call) = (at("fn deep"), at("deep(n + 1)"));
    assert!(
        [entry, call].iter().any(|line| frames[0] == format!("0: deep src/main.ebe:{line}")),
        "{text}"
    );
}

#[test]
fn a_release_build_has_names_only() {
    let ws = workspace();
    let options = BuildOptions { profile: BuildProfile::Release, ..BuildOptions::default() };
    let text = report(&ws, options, "generic", &[("EBE_BACKTRACE", "1")]);
    // `pick` is inlined into `main`
    assert_eq!(stack(&text, "stack backtrace:"), ["0: main"], "{text}");
}
