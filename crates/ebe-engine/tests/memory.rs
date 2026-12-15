//! How Ebe programs get their memory: every block Ebe code allocates comes from `core::mem`,
//! so that one place decides how memory is handed out.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::{Workspace, render};
use ebe_engine::{BuildOptions, BuildProfile};

fn core_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../core")
}

fn ebe_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            ebe_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "ebe") {
            out.push(path);
        }
    }
}

/// Calls of the C allocator that are allowed in `core/`: the funnel itself, the output
/// buffer (which must keep working while the allocator reports a problem), and memory that
/// C functions allocated and C's `free` gives back.
const ALLOWED: &[(&str, &str)] = &[
    ("mem.ebe", "malloc("),
    ("mem.ebe", "calloc("),
    ("mem.ebe", "realloc("),
    ("mem.ebe", "free("),
    ("mem_debug.ebe", "malloc(HEADER_BYTES"),
    ("mem_debug.ebe", "free((header"),
    ("mem_leaks.ebe", "malloc(count"),
    ("mem_leaks.ebe", "free(blocks"),
    ("mem_leaks.ebe", "free(pending"),
    ("rt.ebe", "malloc(OUT_CAPACITY)"),
    ("env/env.ebe", "free(resolved)"),
    ("env/env.ebe", "free(memory: *u8)"),
    ("fs/fs.ebe", "free(resolved)"),
    ("fs/fs.ebe", "free(memory: *u8)"),
];

#[test]
fn core_allocates_only_through_core_mem() {
    let core = core_dir();
    let mut files = Vec::new();
    ebe_files(&core, &mut files);
    let mut stray = Vec::new();
    for path in &files {
        let rel = path.strip_prefix(&core).unwrap().to_string_lossy().replace('\\', "/");
        if rel.ends_with("_test.ebe") {
            continue;
        }
        let text = std::fs::read_to_string(path).unwrap();
        for (n, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap();
            for call in ["malloc(", "calloc(", "realloc(", "free("] {
                let mut from = 0;
                while let Some(at) = code[from..].find(call) {
                    let start = from + at;
                    from = start + call.len();
                    // a word that merely ends in one of the names, as `dealloc_free(`
                    let before = code[..start].chars().next_back();
                    if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') {
                        continue;
                    }
                    let allowed = ALLOWED.iter().any(|(file, what)| rel == *file && code[start..].starts_with(what));
                    if !allowed {
                        stray.push(format!("core/{rel}:{}: {}", n + 1, line.trim()));
                    }
                }
            }
        }
    }
    assert!(stray.is_empty(), "allocate through core::mem instead:\n{}", stray.join("\n"));
}

/// Build `main` with `options` and run it with the environment variables `env`: what it
/// wrote to standard error, and whether it succeeded.
fn run_built(main: &str, options: BuildOptions, env: &[(&str, &str)]) -> (String, std::process::ExitStatus) {
    let (_, stderr, status) = run_both(main, options, env);
    (stderr, status)
}

/// What the program printed to stdout and stderr, and how it ended.
fn run_both(main: &str, options: BuildOptions, env: &[(&str, &str)]) -> (String, String, std::process::ExitStatus) {
    let ws = Workspace::single(main);
    let engine = ws.engine();
    let result = engine.build_with(options);
    let Some(exe) = result.output else { panic!("build failed:\n{}", render(&ws.root, &result)) };
    let mut command = Command::new(exe);
    command.env("EBE_BACKTRACE", "0").env_remove("EBE_ALLOC").env_remove("EBE_ALLOC_BREAK").env_remove("EBE_LEAKS");
    for (key, value) in env {
        command.env(key, value);
    }
    let out = command.output().unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (text(&out.stdout), text(&out.stderr), out.status)
}

/// What a development build of `main` wrote to standard error, which must be a failure.
fn heap_failure(main: &str) -> String {
    let (stderr, status) = run_built(main, BuildOptions::default(), &[]);
    assert!(!status.success(), "{stderr}");
    stderr
}

#[test]
fn a_block_freed_twice_is_reported_with_both_stacks() {
    let stderr = heap_failure(
        "use core::{alloc, dealloc, grow};\n\
         fn make() -> *u8 { unchecked { alloc::<u8>(40) } }\n\
         fn release(p: *u8) { unchecked { dealloc(p); } }\n\
         fn main() { let p = make(); release(p); release(p); }\n",
    );
    assert!(stderr.contains("ebe: a block of 40 bytes was freed after it was freed"), "{stderr}");
    #[cfg(unix)]
    {
        let allocated = stderr.split("allocated at:").nth(1).unwrap();
        assert!(allocated.trim_start().starts_with("make"), "{stderr}");
        let freed = stderr.split("freed at:").nth(1).unwrap();
        assert!(freed.trim_start().starts_with("release"), "{stderr}");
        assert!(stderr.contains("found at:"), "{stderr}");
    }
}

#[test]
fn memory_the_allocator_did_not_hand_out_is_refused() {
    let stderr = heap_failure(
        "use core::{alloc, dealloc};\n\
         fn main() { unchecked { let p = alloc::<u64>(8); dealloc(p.add(2)); } }\n",
    );
    assert!(stderr.contains("did not come from `core::alloc_bytes`"), "{stderr}");
}

#[test]
fn writing_past_the_end_of_a_block_is_reported_when_it_is_freed() {
    let stderr = heap_failure(
        "use core::{alloc, dealloc};\n\
         fn main() { unchecked { let p = alloc::<u8>(10); p.add(10).write(1); dealloc(p); } }\n",
    );
    assert!(stderr.contains("ebe: a block of 10 bytes was written past its end"), "{stderr}");
}

#[test]
fn writing_to_a_freed_block_is_reported_when_it_leaves_the_quarantine() {
    // the big block pushes the small one out of the 32 MiB quarantine
    let stderr = heap_failure(
        "use core::{alloc, dealloc};\n\
         fn main() { unchecked {\n\
             let p = alloc::<u8>(100);\n\
             dealloc(p);\n\
             p.add(50).write(7);\n\
             let big = alloc::<u8>(40 << 20);\n\
             dealloc(big);\n\
         } }\n",
    );
    assert!(stderr.contains("ebe: a block of 100 bytes was written to after it was freed"), "{stderr}");
    #[cfg(unix)]
    assert!(stderr.contains("freed at:"), "{stderr}");
}

/// A program that never frees the 32 MiB that push a block out of the quarantine is told of
/// the write when `main` returns.
#[test]
fn writing_to_a_freed_block_is_reported_when_main_returns() {
    let stderr = heap_failure(
        "use core::{alloc, dealloc};\n\
         fn main() { unchecked {\n\
             let p = alloc::<u8>(100);\n\
             dealloc(p);\n\
             p.add(50).write(7);\n\
         } }\n",
    );
    assert!(stderr.contains("ebe: a block of 100 bytes was written to after it was freed"), "{stderr}");
}

#[test]
fn fresh_and_freed_memory_have_recognisable_bytes() {
    let main = "use core::{alloc, dealloc, grow};\n\
        fn main() { unchecked {\n\
            let p = alloc::<u8>(16);\n\
            let fresh = p.read();\n\
            let q = grow(p, 1000);\n\
            println(\"{} {} {}\", fresh, p.read(), q == p);\n\
            dealloc(q);\n\
        } }\n";
    let ws = Workspace::single(main);
    let exe = ws.engine().build().output.unwrap();
    let out = Command::new(exe).env_remove("EBE_ALLOC").output().unwrap();
    // fresh memory is 0xA5, and a resized block moves and leaves 0xDD behind
    assert_eq!(String::from_utf8_lossy(&out.stdout), "165 221 false\n");
}

#[test]
fn the_system_allocator_can_be_asked_for() {
    let main = "fn main() { let mut v: Vec<String> = Vec::new(); v.push(String::from(\"kept\")); println(\"{}\", v[0]); }\n";
    // guard pages are made on macOS and Linux only; elsewhere `guard` says it uses `debug`
    let modes: &[&str] = if cfg!(any(target_os = "macos", target_os = "linux")) { &["system", "debug", "guard"] } else { &["system", "debug"] };
    for &mode in modes {
        let (stderr, status) = run_built(main, BuildOptions::default(), &[("EBE_ALLOC", mode)]);
        assert!(status.success() && stderr.is_empty(), "{mode}: {stderr}");
    }
    let (stderr, status) = run_built(main, BuildOptions::default(), &[("EBE_ALLOC", "fast")]);
    assert!(status.success(), "{stderr}");
    assert!(stderr.contains("EBE_ALLOC is `debug`, `guard` or `system`"), "{stderr}");
}

#[cfg(unix)]
#[test]
fn ebe_alloc_break_stops_at_an_allocation() {
    use std::os::unix::process::ExitStatusExt;
    let main = "fn main() { let s = String::from(\"x\"); println(\"{}\", s); }\n";
    let (stderr, status) = run_built(main, BuildOptions::default(), &[("EBE_ALLOC_BREAK", "1")]);
    assert!(stderr.contains("ebe: allocation #1, where EBE_ALLOC_BREAK stops"), "{stderr}");
    // SIGTRAP, which a debugger stops at
    assert_eq!(status.signal(), Some(5), "{stderr}");
}

// Leak reports. Static data is found on macOS and Linux only, so elsewhere nothing is
// reported, and these tests say nothing there.

#[cfg(any(target_os = "macos", target_os = "linux"))]
const LEAKY: &str = r#"
use core::sync::Mutex;
use core::{leak_checkpoint, leaks_since, report_leaks_since};

static NAMES: Vec<String> = make();

#[thread_local]
static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn make() -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    v.push(String::from("kept by a static"));
    v
}

fn lose(n: i32) {
    forget(format("lost {}", n));
}

fn main() {
    SEEN.lock().push(String::from("kept by a thread-local"));
    let held = String::from("held on the stack");
    let mut inner: Vec<String> = Vec::new();
    inner.push(String::from("held through a box"));
    let boxed = Box::new(inner);
    let start = leak_checkpoint();
    lose(1);
    lose(2);
    let (blocks, bytes) = leaks_since(start);
    println("{} {}", blocks, bytes);
    println("{}", report_leaks_since(start));
    println("{} {} {} {}", NAMES[0], SEEN.lock()[0], held, boxed[0]);
    lose(3);
}
"#;

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn memory_nothing_refers_to_is_reported_where_it_was_allocated() {
    let (stdout, stderr, status) = run_both(LEAKY, BuildOptions::default(), &[]);
    assert!(status.success(), "a leak report does not change how the program ends\n{stderr}");
    // two strings of "lost n", and none of what a static, a thread-local, the stack or a
    // box on the stack still holds
    assert_eq!(stdout, "2 20\n2\nkept by a static kept by a thread-local held on the stack held through a box\n", "{stderr}");
    assert!(stderr.contains("ebe: 2 blocks (20 bytes) allocated since the checkpoint are not referred to from anywhere"), "{stderr}");
    // calls from two lines of `main` are one place, and the stack reaches them
    assert!(stderr.contains("  2 blocks, 20 bytes, the first allocation #"), "{stderr}");
    assert!(stderr.contains("    lose\n    main\n"), "{stderr}");
    assert!(!stderr.contains("debug_alloc") && !stderr.contains("alloc_bytes"), "{stderr}");
    assert!(stderr.contains("ebe: when the program ended, 3 blocks (30 bytes) were still allocated and nothing referred to them"), "{stderr}");
    assert!(stderr.contains("(EBE_LEAKS=0 leaves this report out)"), "{stderr}");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn ebe_leaks_0_leaves_the_report_at_exit_out() {
    let (stdout, stderr, status) = run_both(LEAKY, BuildOptions::default(), &[("EBE_LEAKS", "0")]);
    assert!(status.success(), "{stderr}");
    assert!(stdout.starts_with("2 20\n"), "{stdout}");
    // what the program asked for is still reported
    assert!(stderr.contains("allocated since the checkpoint"), "{stderr}");
    assert!(!stderr.contains("when the program ended"), "{stderr}");
}

#[test]
fn a_program_that_frees_everything_reports_nothing() {
    let main = r#"
use core::{leak_checkpoint, leaks_since, report_leaks};

fn main() {
    let start = leak_checkpoint();
    let mut words: Vec<String> = Vec::new();
    for i in 0..100 {
        words.push(format("word {}", i));
    }
    let mut map: Map<String, i32> = Map::new();
    map.insert(String::from("one"), 1);
    words.clear();
    map.clear();
    let (blocks, bytes) = leaks_since(start);
    println("{} {} {}", blocks, bytes, report_leaks());
}
"#;
    let (stdout, stderr, status) = run_both(main, BuildOptions::default(), &[]);
    assert!(status.success(), "{stderr}");
    assert_eq!(stdout, "0 0 0\n", "{stderr}");
    assert!(!stderr.contains("ebe:"), "{stderr}");
}

#[test]
fn the_exit_code_of_main_is_kept_with_a_leak() {
    let main = r#"
use core::process::ExitCode;

fn main() -> ExitCode {
    forget(String::from("lost"));
    ExitCode::new(3)
}
"#;
    let (_, stderr, status) = run_both(main, BuildOptions::default(), &[]);
    assert_eq!(status.code(), Some(3), "{stderr}");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn keep_reachable_marks_a_block_as_a_root() {
    let main = r#"
use core::{alloc, keep_reachable, leak_checkpoint, leaks_since};

fn main() {
    let start = leak_checkpoint();
    unchecked {
        let lone: *u64 = alloc(1);
        keep_reachable(lone as *u8);
        // what the kept block points to is reachable too
        let inner: *u64 = alloc(1);
        lone.write(inner as u64);
    }
    let (blocks, _) = leaks_since(start);
    println("{}", blocks);
}
"#;
    let (stdout, stderr, status) = run_both(main, BuildOptions::default(), &[]);
    assert!(status.success(), "{stderr}");
    assert_eq!(stdout, "0\n", "{stderr}");
    assert!(!stderr.contains("when the program ended"), "{stderr}");
}

#[test]
fn a_release_build_has_no_leak_report() {
    let main = r#"
fn main() {
    forget(String::from("lost"));
    println("done");
}
"#;
    let (stdout, stderr, status) = run_both(main, BuildOptions { profile: BuildProfile::Release, ..BuildOptions::default() }, &[]);
    assert!(status.success(), "{stderr}");
    assert_eq!(stdout, "done\n");
    assert!(stderr.is_empty(), "{stderr}");
}

#[test]
fn there_is_no_report_at_exit_while_another_thread_runs() {
    let main = r#"
use core::thread;
use core::time::{sleep, Duration};

fn main() {
    let ready = thread::spawn(|| {
        let mine = format("held by {}", "a thread");
        loop {
            sleep(Duration::from_millis(100));
            if mine.len() == 0 {
                break;
            }
        }
    });
    forget(ready);
    sleep(Duration::from_millis(50));
    println("done");
}
"#;
    let (stdout, stderr, status) = run_both(main, BuildOptions::default(), &[]);
    assert!(status.success(), "{stderr}");
    assert_eq!(stdout, "done\n");
    assert!(!stderr.contains("when the program ended"), "{stderr}");
}

// Guard pages, `EBE_ALLOC=guard`: macOS and Linux.

#[cfg(any(target_os = "macos", target_os = "linux"))]
const GUARDED: &str = r#"
use core::{alloc, dealloc};

fn make() -> *u64 {
    unchecked { alloc(4) }
}

fn release(p: *u64) {
    unchecked { dealloc(p); }
}

fn read_late(p: *u64) -> u64 {
    unchecked { p.read() }
}

fn write_past(p: *u64) {
    unchecked { p.add(4).write(1); }
}

fn main(args: Vec<String>) {
    let which = args[1].as_str();
    let mut words: Vec<String> = Vec::new();
    for i in 0..200 {
        words.push(format("word {}", i));
    }
    let p = make();
    if which == "after" {
        release(p);
        println("{}", read_late(p));
    } else if which == "past" {
        write_past(p);
    } else if which == "twice" {
        release(p);
        release(p);
    } else if which == "elsewhere" {
        println("{}", read_late(0usize as *u64));
    } else {
        release(p);
        forget(format("lost {}", 1));
        println("{}", words[199]);
    }
}
"#;

/// Run the guarded program with an argument, under `EBE_ALLOC=guard`.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn guarded(which: &str) -> (String, String, std::process::ExitStatus) {
    let ws = Workspace::single(GUARDED);
    let result = ws.engine().build_with(BuildOptions::default());
    let Some(exe) = result.output.clone() else { panic!("build failed:\n{}", render(&ws.root, &result)) };
    let out = Command::new(exe)
        .arg(which)
        .env("EBE_BACKTRACE", "0")
        .env("EBE_ALLOC", "guard")
        .env_remove("EBE_ALLOC_BREAK")
        .env_remove("EBE_LEAKS")
        .output()
        .unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (text(&out.stdout), text(&out.stderr), out.status)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn guard_pages_stop_a_read_of_a_freed_block_where_it_happens() {
    let (_, stderr, status) = guarded("after");
    assert!(!status.success(), "{stderr}");
    assert!(stderr.contains("ebe: a block of 32 bytes was used after it was freed\n"), "{stderr}");
    assert!(stderr.contains("  allocated at:\n    make\n    main\n"), "{stderr}");
    assert!(stderr.contains("  freed at:\n    release\n    main\n"), "{stderr}");
    // the function that read it, from the state the system saved
    assert!(stderr.contains("  found at:\n    read_late\n    main\n"), "{stderr}");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn guard_pages_stop_a_write_past_the_end_of_a_block() {
    let (_, stderr, status) = guarded("past");
    assert!(!status.success(), "{stderr}");
    assert!(stderr.contains("ebe: a block of 32 bytes was read or written past its end\n"), "{stderr}");
    assert!(stderr.contains("  found at:\n    write_past\n    main\n"), "{stderr}");
    assert!(!stderr.contains("freed at"), "{stderr}");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn guard_pages_keep_the_checks_of_the_debug_allocator() {
    let (_, stderr, status) = guarded("twice");
    assert!(!status.success(), "{stderr}");
    assert!(stderr.contains("ebe: a block of 32 bytes was freed after it was freed\n"), "{stderr}");
    assert!(stderr.contains("  freed at:\n    release\n    main\n"), "{stderr}");
    // and the report of leaks at exit
    let (stdout, stderr, status) = guarded("fine");
    assert!(status.success(), "{stderr}");
    assert_eq!(stdout, "word 199\n");
    assert!(stderr.contains("ebe: when the program ended, 1 block (10 bytes) was still allocated"), "{stderr}");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn a_fault_that_is_no_blocks_is_left_to_the_system() {
    use std::os::unix::process::ExitStatusExt;
    let (_, stderr, status) = guarded("elsewhere");
    assert!(matches!(status.signal(), Some(11) | Some(10) | Some(7)), "{status:?} {stderr}");
    assert!(!stderr.contains("ebe:"), "{stderr}");
}

// A stack that is used up, in a development build: macOS and Linux.

#[cfg(any(target_os = "macos", target_os = "linux"))]
const DEEP: &str = r#"
use core::thread;

fn rec(n: i64) -> i64 { if n == 0 { 0 } else { 1 + rec(n - 1) } }
fn ping(n: i64) -> i64 { if n == 0 { 0 } else { 1 + pong(n - 1) } }
fn pong(n: i64) -> i64 { if n == 0 { 0 } else { 2 + ping(n - 1) } }

fn main(args: Vec<String>) {
    println("start");
    let which = args[1].as_str();
    if which == "main" {
        println("{}", rec(100000000));
    } else if which == "thread" {
        let worker = thread::spawn(|| ping(100000000));
        println("{}", worker.join());
    } else if which == "null" {
        let p: *i32 = null();
        println("{}", unchecked { p.read() });
    } else {
        let worker = thread::spawn(|| ping(1000));
        println("{} {}", worker.join(), rec(1000));
    }
}
"#;

/// Run the program above with an argument and what `EBE_ALLOC` is to be, built with
/// `options`: what it printed to stdout and stderr, and how it ended.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn deep(which: &str, alloc: Option<&str>, options: BuildOptions) -> (String, String, std::process::ExitStatus) {
    let ws = Workspace::single(DEEP);
    let result = ws.engine().build_with(options);
    let Some(exe) = result.output.clone() else { panic!("build failed:\n{}", render(&ws.root, &result)) };
    let mut command = Command::new(exe);
    command.arg(which).env("EBE_BACKTRACE", "1").env_remove("EBE_ALLOC").env_remove("EBE_LEAKS");
    if let Some(alloc) = alloc {
        command.env("EBE_ALLOC", alloc);
    }
    let out = command.output().unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (text(&out.stdout), text(&out.stderr), out.status)
}

/// A panic ends a program with SIGABRT, and so does a stack overflow.
#[cfg(any(target_os = "macos", target_os = "linux"))]
const SIGABRT: i32 = 6;

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn a_stack_overflow_is_reported_after_what_was_printed() {
    use std::os::unix::process::ExitStatusExt;
    let mut builds = vec![BuildOptions::default()];
    if cfg!(feature = "llvm") {
        builds.push(BuildOptions { backend: ebe_engine::Backend::Llvm, ..BuildOptions::default() });
    }
    for options in builds {
        // in `main`, with each of the allocators a development build has
        for alloc in [None, Some("system"), Some("guard")] {
            let (stdout, stderr, status) = deep("main", alloc, options);
            assert_eq!(stdout, "start\n", "{alloc:?} {stderr}");
            assert!(stderr.starts_with("panic: stack overflow in `rec`: the calls are nested too deep"), "{alloc:?} {stderr}");
            // the function that calls itself is listed once
            assert!(stderr.contains("\nstack backtrace:\n   0: rec\n   ...\n"), "{alloc:?} {stderr}");
            assert_eq!(status.signal(), Some(SIGABRT), "{alloc:?} {stderr}");
        }
        // in a thread, which has a stack of its own to report on
        let (stdout, stderr, status) = deep("thread", None, options);
        assert_eq!(stdout, "start\n", "{stderr}");
        assert!(stderr.starts_with("panic: stack overflow in `p"), "{stderr}");
        assert!(stderr.contains("ping\n") && stderr.contains("pong\n"), "{stderr}");
        assert_eq!(status.signal(), Some(SIGABRT), "{stderr}");
        // calls that are not too deep are none of its business
        let (stdout, stderr, status) = deep("fine", None, options);
        assert_eq!((stdout.as_str(), stderr.as_str()), ("start\n1500 1000\n", ""));
        assert!(status.success());
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn a_fault_that_is_no_stack_overflow_is_left_to_the_system() {
    use std::os::unix::process::ExitStatusExt;
    let (_, stderr, status) = deep("null", None, BuildOptions::default());
    assert!(matches!(status.signal(), Some(11) | Some(10) | Some(7)), "{status:?} {stderr}");
    assert_eq!(stderr, "");
}
