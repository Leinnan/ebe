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
    // the block a sampled one takes the place of
    ("mem_debug.ebe", "free(raw)"),
    ("mem_debug.ebe", "malloc(((*heap).live_count"),
    ("mem_sites.ebe", "malloc("),
    ("mem_sites.ebe", "calloc("),
    ("mem_sites.ebe", "free("),
    ("mem_leaks.ebe", "malloc(count"),
    ("mem_leaks.ebe", "free(blocks"),
    ("mem_leaks.ebe", "free(pending"),
    ("mem_report.ebe", "malloc("),
    ("mem_report.ebe", "calloc("),
    ("mem_report.ebe", "free("),
    ("mem_threads.ebe", "calloc("),
    ("mem_threads.ebe", "free("),
    ("rt.ebe", "malloc(OUT_CAPACITY)"),
    // panic cleanup stack and caught-panic strings must bypass core::mem to avoid recursion
    ("rt.ebe", "malloc(size_of::<PanicCleanupFrame>())"),
    ("rt.ebe", "realloc((*frame).extra"),
    ("rt.ebe", "free((*frame).extra"),
    ("rt.ebe", "free(frame"),
    ("panic/panic.ebe", "malloc(size: usize)"),
    ("panic/panic.ebe", "free(ptr: *u8)"),
    ("panic/panic.ebe", "malloc(bytes.len())"),
    ("panic/panic.ebe", "free(ptr)"),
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
                    let allowed = ALLOWED
                        .iter()
                        .any(|(file, what)| rel == *file && code[start..].starts_with(what));
                    if !allowed {
                        stray.push(format!("core/{rel}:{}: {}", n + 1, line.trim()));
                    }
                }
            }
        }
    }
    assert!(stray.is_empty(), "allocate through core::mem instead:\n{}", stray.join("\n"));
}

/// The files of `core/` whose code runs while the heap is locked or broken: the report of
/// leaks, the reports of heap errors, the report of live memory and the fault handlers.
const RUNS_IN_THE_HEAP: &[&str] = &[
    "backtrace.ebe",
    "mem_debug.ebe",
    "mem_graph.ebe",
    "mem_guard.ebe",
    "mem_leaks.ebe",
    "mem_report.ebe",
    "mem_sample.ebe",
    "mem_sites.ebe",
    "mem_threads.ebe",
    "stack_overflow.ebe",
];

/// Names that allocate through Ebe's allocator. A call of one while the heap is locked spins on
/// the lock forever.
const ALLOCATES: &[&str] = &[
    "Arc",
    "Box",
    "Deque",
    "Map",
    "Set",
    "String",
    "Vec",
    "alloc",
    "alloc_bytes",
    "alloc_described",
    "alloc_zeroed_bytes",
    "collect",
    "eprint",
    "eprintln",
    "format",
    "grow",
    "grow_bytes",
    "print",
    "println",
    "to_owned",
    "to_string",
];

/// A closure allocates its environment, and only the systems whose `cfg` compiles the code
/// would hang on it. So the whole syntax tree is read, every branch of it.
#[test]
fn what_runs_with_the_heap_locked_does_not_allocate() {
    let mut stray = Vec::new();
    for file in RUNS_IN_THE_HEAP {
        let text = std::fs::read_to_string(core_dir().join(file)).unwrap();
        let parse = ebe_syntax::parse(&text);
        assert!(parse.errors.is_empty(), "core/{file} did not parse: {:?}", parse.errors);
        let line = |at: usize| text[..at].matches('\n').count() + 1;
        for element in parse.syntax().descendants_with_tokens() {
            let what = match &element {
                ebe_syntax::NodeOrToken::Node(node)
                    if node.kind() == ebe_syntax::SyntaxKind::CLOSURE_EXPR =>
                {
                    "a closure"
                }
                ebe_syntax::NodeOrToken::Token(token)
                    if token.kind() == ebe_syntax::SyntaxKind::IDENT
                        && ALLOCATES.contains(&token.text()) =>
                {
                    token.text()
                }
                _ => continue,
            };
            stray
                .push(format!("core/{file}:{}: {what}", line(element.text_range().start().into())));
        }
    }
    assert!(stray.is_empty(), "this allocates while the heap may be locked:\n{}", stray.join("\n"));
}

/// Build `main` with `options` and run it with the environment variables `env`: what it
/// wrote to standard error, and whether it succeeded.
fn run_built(
    main: &str,
    options: BuildOptions,
    env: &[(&str, &str)],
) -> (String, std::process::ExitStatus) {
    let (_, stderr, status) = run_both(main, options, env);
    (stderr, status)
}

/// What the program printed to stdout and stderr, and how it ended.
fn run_both(
    main: &str,
    options: BuildOptions,
    env: &[(&str, &str)],
) -> (String, String, std::process::ExitStatus) {
    let ws = Workspace::single(main);
    let engine = ws.engine();
    let result = engine.build_with(options);
    let Some(exe) = result.output else { panic!("build failed:\n{}", render(&ws.root, &result)) };
    let mut command = Command::new(exe);
    command
        .env("EBE_BACKTRACE", "0")
        .env_remove("EBE_ALLOC")
        .env_remove("EBE_ALLOC_BREAK")
        .env_remove("EBE_LEAKS");
    command.env_remove("EBE_HEAP").env_remove("EBE_HEAP_EVERY");
    for (key, value) in env {
        command.env(key, value);
    }
    let out = command.output().unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (text(&out.stdout), text(&out.stderr), out.status)
}

/// A report without the file and line behind the name in each line of a stack.
fn names_only(report: &str) -> String {
    report
        .lines()
        .map(|line| format!("{}\n", line.split("  src/").next().unwrap_or(line).trim_end()))
        .collect()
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

/// A freed block of 100 bytes waits while 200,000 more are freed, also across one that is
/// larger than the whole quarantine, and has left it after 400,000.
#[test]
fn writing_to_a_freed_block_is_reported_when_it_leaves_the_quarantine() {
    let main = "use core::{alloc, dealloc};\n\
         fn churn() { for i in 0..200000 { unchecked { dealloc(alloc::<u8>(100)); } } }\n\
         fn main() { unchecked {\n\
             let p = alloc::<u8>(100);\n\
             dealloc(p);\n\
             dealloc(alloc::<u8>(200 << 20));\n\
             churn();\n\
             p.add(50).write(7);\n\
             println(\"still waiting\");\n\
             churn();\n\
             println(\"not reached\");\n\
         } }\n";
    let (stdout, stderr, status) = run_both(main, BuildOptions::default(), &[]);
    assert!(!status.success(), "{stderr}");
    assert_eq!(stdout, "still waiting\n", "{stderr}");
    assert!(
        stderr.contains("ebe: a block of 100 bytes was written to after it was freed"),
        "{stderr}"
    );
    assert!(stderr.contains("freed at:"), "{stderr}");
}

/// Small blocks that are freed give their memory back once they have waited: four million
/// boxes would take 900 MiB if all of them waited.
#[test]
fn freed_blocks_that_wait_take_a_bounded_amount_of_memory() {
    // Linux keeps the peak of `getrusage` across `exec`, so there it would be the peak of
    // this test's process
    let main = "#[cfg(os = \"linux\")]\n\
         use core::fs;\n\
         #[cfg(os = \"macos\")]\n\
         extern \"C\" { fn getrusage(who: i32, usage: *i64) -> i32; }\n\
         #[cfg(os = \"macos\")]\n\
         fn peak_mib() -> u64 {\n\
             let mut usage: [i64; 32] = [0; 32];\n\
             unchecked { getrusage(0, usage.as_mut_slice().ptr()); }\n\
             (usage[4] >> 20) as u64\n\
         }\n\
         #[cfg(os = \"linux\")]\n\
         fn peak_mib() -> u64 {\n\
             let status = fs::read_to_string(\"/proc/self/status\").unwrap();\n\
             for line in status.lines() {\n\
                 if line.starts_with(\"VmHWM:\") {\n\
                     let mut words = line.split_whitespace();\n\
                     words.next();\n\
                     return words.next().unwrap().parse_int().unwrap() as u64 >> 10;\n\
                 }\n\
             }\n\
             0\n\
         }\n\
         #[cfg(os = \"windows\")]\n\
         extern \"C\" {\n\
             fn GetCurrentProcess() -> isize;\n\
             fn K32GetProcessMemoryInfo(process: isize, counters: *usize, size: u32) -> i32;\n\
         }\n\
         #[cfg(os = \"windows\")]\n\
         fn peak_mib() -> u64 {\n\
             // a PROCESS_MEMORY_COUNTERS, whose second word is the peak of the working set\n\
             let mut counters: [usize; 9] = [0; 9];\n\
             unchecked { K32GetProcessMemoryInfo(GetCurrentProcess(), counters.as_mut_slice().ptr(), 72); }\n\
             (counters[1] >> 20) as u64\n\
         }\n\
         fn main() {\n\
             for i in 0..4000000 { let _kept = Box::new(i); }\n\
             println(\"{}\", peak_mib());\n\
         }\n";
    let (stdout, stderr, status) = run_both(main, BuildOptions::default(), &[]);
    assert!(status.success(), "{stderr}");
    let peak: u64 = stdout.trim().parse().unwrap_or_else(|_| panic!("{stdout}{stderr}"));
    assert!((50..160).contains(&peak), "{peak} MiB");
}

/// A program that never frees enough to push a block out of the quarantine is told of the
/// write when `main` returns.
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
    assert!(
        stderr.contains("ebe: a block of 100 bytes was written to after it was freed"),
        "{stderr}"
    );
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
    for mode in ["system", "debug", "guard", "guard-sample"] {
        let (stderr, status) = run_built(main, BuildOptions::default(), &[("EBE_ALLOC", mode)]);
        assert!(status.success() && stderr.is_empty(), "{mode}: {stderr}");
    }
    let (stderr, status) = run_built(main, BuildOptions::default(), &[("EBE_ALLOC", "fast")]);
    assert!(status.success(), "{stderr}");
    assert!(
        stderr.contains("EBE_ALLOC is `debug`, `guard`, `guard-sample` or `system`"),
        "{stderr}"
    );
}

#[test]
fn ebe_alloc_break_stops_at_an_allocation() {
    let main = "fn main() { let s = String::from(\"x\"); println(\"{}\", s); }\n";
    let (stderr, status) = run_built(main, BuildOptions::default(), &[("EBE_ALLOC_BREAK", "1")]);
    assert!(stderr.contains("ebe: allocation #1, where EBE_ALLOC_BREAK stops"), "{stderr}");
    // a breakpoint trap, which a debugger stops at: SIGTRAP
    #[cfg(unix)]
    assert_eq!(std::os::unix::process::ExitStatusExt::signal(&status), Some(5), "{stderr}");
    // STATUS_BREAKPOINT
    #[cfg(windows)]
    assert_eq!(status.code(), Some(0x8000_0003_u32 as i32), "{stderr}");
}

// Leak reports.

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

#[test]
fn memory_nothing_refers_to_is_reported_where_it_was_allocated() {
    let (stdout, stderr, status) = run_both(LEAKY, BuildOptions::default(), &[]);
    assert!(status.success(), "a leak report does not change how the program ends\n{stderr}");
    // two strings of "lost n", and none of what a static, a thread-local, the stack or a
    // box on the stack still holds
    assert_eq!(
        stdout,
        "2 20\n2\nkept by a static kept by a thread-local held on the stack held through a box\n",
        "{stderr}"
    );
    assert!(stderr.contains("ebe: 2 blocks (20 bytes) allocated since the checkpoint are not referred to from anywhere"), "{stderr}");
    // calls from two lines of `main` are two places, and the stacks reach them
    assert!(
        stderr.matches("  1 block, 10 bytes: 10 x u8\n    the first allocation #").count() >= 2,
        "{stderr}"
    );
    assert!(names_only(&stderr).contains("      lose\n      main\n"), "{stderr}");
    assert!(!stderr.contains("debug_alloc") && !stderr.contains("alloc_bytes"), "{stderr}");
    assert!(stderr.contains("ebe: when the program ended, 3 blocks (30 bytes) were still allocated and nothing referred to them"), "{stderr}");
    assert!(stderr.contains("(EBE_LEAKS=0 leaves this report out)"), "{stderr}");
}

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

/// Prints what `check_leaks` finds. `keep` leaves memory that a running function still owns.
const CHECKS: &str = r#"
use core::{check_leaks, leak_checkpoint, leaks_since, LeakReport, LeakSkip};

struct Pair {
    left: Box<i32>,
    right: Option<String>,
}

fn show(name: str, report: LeakReport) {
    let why = match report.skipped {
        None => "searched",
        Some(LeakSkip::ReleaseBuild) => "release",
        Some(LeakSkip::SystemAllocator) => "system",
        Some(LeakSkip::Unsupported) => "unsupported",
        Some(LeakSkip::ThreadsNotStopped(_)) => "threads",
        Some(LeakSkip::OutOfMemory) => "memory",
    };
    println("{}: {} lost {} possible {}", name, why, report.lost.blocks, report.possible.blocks);
}

fn consume(pair: Pair) {
    forget(pair);
}

fn keep() {
    let from = leak_checkpoint();
    let mut held: Vec<String> = Vec::new();
    held.push(format("held {}", 1));
    show("held", check_leaks(from));
    println("{}", held.len());
}

fn main() {
    let from = leak_checkpoint();
    forget(Box::new(5));
    forget(Box::new(6));
    show("forgotten", check_leaks(from));
    let (blocks, _) = leaks_since(from);
    println("{}", blocks);

    // a named local and the parts of a value are dead once they are moved out of
    let from = leak_checkpoint();
    let named = Box::new(7);
    forget(named);
    let pair = Pair { left: Box::new(8), right: Some(format("right {}", 9)) };
    consume(pair);
    show("moved", check_leaks(from));

    keep();
}
"#;

#[test]
fn check_leaks_tells_lost_from_possible() {
    let (stdout, stderr, status) =
        run_both(CHECKS, BuildOptions::default(), &[("EBE_LEAKS", "off")]);
    assert_eq!(status.code(), Some(0), "{stderr}");
    let expected = "forgotten: searched lost 2 possible 0\n2\nmoved: searched lost 3 possible 0\nheld: searched lost 0 possible 2\n1\n";
    assert_eq!((stdout.as_str(), stderr.as_str()), (expected, ""));
}

#[test]
fn check_leaks_says_why_it_searched_nothing() {
    let skipped = |why: &str| {
        format!(
            "forgotten: {why} lost 0 possible 0\n0\nmoved: {why} lost 0 possible 0\nheld: {why} lost 0 possible 0\n1\n"
        )
    };
    let release = BuildOptions { profile: BuildProfile::Release, ..BuildOptions::default() };
    let (stdout, stderr, _) = run_both(CHECKS, release, &[]);
    assert_eq!(stdout, skipped("release"), "{stderr}");
    let (stdout, stderr, _) = run_both(CHECKS, BuildOptions::default(), &[("EBE_ALLOC", "system")]);
    assert_eq!(stdout, skipped("system"), "{stderr}");
}

/// A detached thread holds a string while `main` ends, by a return or by `process::exit`.
const HELD_AT_EXIT: &str = r#"
use core::{process, thread};
use core::sync::Atomic;
use core::time::{sleep, Duration};

static HOLDING: Atomic<bool> = Atomic::new(false);

fn lose() {
    forget(format("lost {}", 1));
}

fn main(args: Vec<String>) {
    thread::spawn(|| {
        let held = format("held {}", 1);
        HOLDING.store(true);
        // bounded, so that a test that goes wrong does not hang
        sleep(Duration::from_secs(20));
        println("{}", held);
    })
    .detach();
    while !HOLDING.load() {
        sleep(Duration::from_millis(1));
    }
    if args[1].as_str() == "lose" {
        lose();
    } else if args[1].as_str() == "exit" {
        let own = format("own {}", 2);
        process::exit(0);
        println("{}", own);
    }
}
"#;

#[test]
fn ebe_leaks_strict_lists_what_is_possibly_leaked_and_fails_only_on_lost() {
    let (_ws, exe) = built(HELD_AT_EXIT, BuildOptions::default());
    let possible = "possibly leaked: only a stack slot or a register referred to";
    let failed = "ebe: the program fails because it leaked memory (EBE_LEAKS=strict)\n";
    for how in ["return", "exit"] {
        let (_, stderr, status) = run_with(&exe, how, &[("EBE_LEAKS", "strict")]);
        assert_eq!(status, Some(0), "{how}: {stderr}");
        assert!(
            stderr.contains(possible) && !stderr.contains("nothing referred to"),
            "{how}: {stderr}"
        );
        assert!(stderr.ends_with("(EBE_LEAKS=0 leaves this report out)\n"), "{how}: {stderr}");
        for value in ["warn", "fail"] {
            let (_, stderr, status) = run_with(&exe, how, &[("EBE_LEAKS", value)]);
            assert_eq!((stderr.as_str(), status), ("", Some(0)), "{how} {value}");
        }
    }
    let (_, stderr, status) = run_with(&exe, "lose", &[("EBE_LEAKS", "strict")]);
    assert_eq!(status, Some(1), "{stderr}");
    let lost = stderr.find("still allocated and nothing referred to them").expect(&stderr);
    assert!(
        stderr.find(possible).is_some_and(|at| at > lost) && stderr.ends_with(failed),
        "{stderr}"
    );
    assert_eq!(stderr.matches("leaves this report out").count(), 1, "{stderr}");

    let (_, stderr, status) =
        run_with(&exe, "return", &[("EBE_LEAKS", "strict"), ("EBE_ALLOC", "system")]);
    let system = "ebe: the program fails because leaks cannot be checked with EBE_ALLOC=system (EBE_LEAKS=strict)\n";
    assert_eq!((stderr.as_str(), status), (system, Some(1)));
}

#[test]
fn a_release_build_has_no_leak_report() {
    let main = r#"
fn main() {
    forget(String::from("lost"));
    println("done");
}
"#;
    let (stdout, stderr, status) = run_both(
        main,
        BuildOptions { profile: BuildProfile::Release, ..BuildOptions::default() },
        &[],
    );
    assert!(status.success(), "{stderr}");
    assert_eq!(stdout, "done\n");
    assert!(stderr.is_empty(), "{stderr}");
}

const DETACHED: &str = r#"
use core::{process, thread};
use core::time::{sleep, Duration};

fn lose() {
    forget(format("lost {}", 1));
}

fn main(args: Vec<String>) {
    let waits = if args[1].as_str() == "two" { 2 } else { 1 };
    for _ in 0..waits {
        thread::spawn(|| {
            let mine = format("held by {}", "a thread");
            // bounded, so that a test that goes wrong does not hang
            for _ in 0..600 {
                sleep(Duration::from_millis(100));
                if mine.len() == 0 {
                    break;
                }
            }
        })
        .detach();
    }
    lose();
    println("done");
    if args[1].as_str() == "exit" {
        process::exit(4);
    }
}
"#;

/// Builds `main` and returns its executable.
fn built(main: &str, options: BuildOptions) -> (Workspace, PathBuf) {
    let ws = Workspace::single(main);
    let result = ws.engine().build_with(options);
    let Some(exe) = result.output.clone() else {
        panic!("build failed:\n{}", render(&ws.root, &result))
    };
    (ws, exe)
}

/// Runs a built program with an argument: its stdout, its stderr and its exit code.
fn run_with(exe: &Path, arg: &str, env: &[(&str, &str)]) -> (String, String, Option<i32>) {
    let mut command = Command::new(exe);
    command.arg(arg).env_remove("EBE_ALLOC").env_remove("EBE_LEAKS").envs(env.iter().copied());
    let out = command.output().unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (text(&out.stdout), text(&out.stderr), out.status.code())
}

#[test]
fn a_program_that_ends_while_threads_run_is_checked_for_leaks() {
    let report = "ebe: when the program ended, 1 block (10 bytes) was still allocated";
    let (_ws, exe) = built(DETACHED, BuildOptions::default());
    for (arg, code) in [("return", 0), ("two", 0), ("exit", 4)] {
        let (stdout, stderr, status) = run_with(&exe, arg, &[]);
        assert_eq!((stdout.as_str(), status), ("done\n", Some(code)), "{arg}: {stderr}");
        // what the threads hold is not in it
        assert!(stderr.starts_with(report), "{arg}: {stderr}");
        assert!(names_only(&stderr).contains("      lose\n      main\n"), "{arg}: {stderr}");
    }
    let (_release_ws, release) =
        built(DETACHED, BuildOptions { profile: BuildProfile::Release, ..BuildOptions::default() });
    for (exe, env) in [
        (&exe, &[("EBE_LEAKS", "0")][..]),
        (&exe, &[("EBE_ALLOC", "system")][..]),
        (&release, &[][..]),
    ] {
        for arg in ["return", "exit"] {
            let (_, stderr, _) = run_with(exe, arg, env);
            assert_eq!(stderr, "", "{arg} {env:?}");
        }
    }
}

const EXITS: &str = r#"
use core::{process, thread};
use core::{alloc, dealloc};

struct Node {
    value: i64,
}

fn lose() {
    forget(format("lost {}", 1));
}

fn leave() {
    process::exit(7);
}

fn main(args: Vec<String>) {
    let how = args[1].as_str();
    let held = format("held by {}", "main");
    let boxed = Box::new(Node { value: 7 });
    let mut many: Vec<Box<Node>> = Vec::new();
    many.push(Box::new(Node { value: 8 }));
    println("{} {} {}", held, boxed.value, many[0].value);
    if how == "exit" {
        lose();
        leave();
    } else if how == "none" {
        leave();
    } else if how == "panic" {
        lose();
        panic("boom");
    } else if how == "abort" {
        lose();
        process::abort();
    } else if how == "stale" {
        unchecked {
            let p = alloc::<u64>(8);
            dealloc(p);
            p.write(1);
        }
        leave();
    } else if how == "worker" {
        let worker = thread::spawn(|| {
            lose();
            process::exit(5);
        });
        worker.join();
    }
}
"#;

#[test]
fn process_exit_runs_the_checks_of_a_return_from_main() {
    let (_ws, exe) = built(EXITS, BuildOptions::default());
    let exits = |how: &str| run_with(&exe, how, &[]);
    let report = "ebe: when the program ended, 1 block (10 bytes) was still allocated";

    let (stdout, stderr, status) = exits("exit");
    assert_eq!((stdout.as_str(), status), ("held by main 7 8\n", Some(7)), "{stderr}");
    assert_eq!(stderr.matches(report).count(), 1, "{stderr}");
    assert!(names_only(&stderr).contains("      lose\n      main\n"), "{stderr}");

    // what `main` still holds is no leak
    let (_, stderr, status) = exits("none");
    assert_eq!((stderr.as_str(), status), ("", Some(7)));

    let (_, stderr, status) = exits("stale");
    assert!(stderr.contains("was written to after it was freed"), "{stderr}");
    assert_ne!(status, Some(7), "{stderr}");

    for how in ["panic", "abort"] {
        let (_, stderr, _) = exits(how);
        assert!(
            !stderr.contains("when the program ended") && !stderr.contains("not checked"),
            "{how}: {stderr}"
        );
    }

    // from another thread the stack of `main` is searched too
    let (_, stderr, status) = exits("worker");
    assert_eq!(status, Some(5), "{stderr}");
    assert_eq!(
        stderr.matches("ebe: when the program ended, 1 block (10 bytes)").count(),
        1,
        "{stderr}"
    );
}

const ENDINGS: &str = r#"
use core::{keep_reachable, leak, process, thread};
use core::process::ExitCode;
use core::time::{sleep, Duration};

struct Held {
    name: String,
}

// deep, so that no live frame still holds the address when the program ends
fn lose_at(depth: i32) {
    if depth == 0 {
        forget(format("lost {}", 1));
    } else {
        lose_at(depth - 1);
    }
}

fn lose() {
    lose_at(32);
}

fn leave(code: i32) {
    process::exit(code);
}

fn main(args: Vec<String>) -> ExitCode {
    let how = args[1].as_str();
    // what is kept on purpose, or held by C, is no leak in any of the runs
    let kept: &mut Vec<String> = leak(Vec::new());
    kept.push(format("kept {}", 1));
    let data = Box::into_raw(Box::new(Held { name: format("held {}", 2) }));
    unchecked {
        keep_reachable(data as *u8);
    }
    if how == "leak" {
        lose();
    } else if how == "taken" {
        forget(unchecked { Box::from_raw(data) });
    } else if how == "exit" {
        leave(0);
    } else if how == "exit_leak" {
        lose();
        leave(0);
    } else if how == "status" {
        lose();
        return ExitCode::new(3);
    } else if how == "exit_status" {
        lose();
        leave(4);
    } else if how == "threads" {
        thread::spawn(|| {
            // bounded, so that a test that goes wrong does not hang
            sleep(Duration::from_secs(20));
        })
        .detach();
    } else if how == "panic" {
        lose();
        panic("boom");
    }
    println("done");
    ExitCode::success()
}
"#;

#[test]
fn ebe_leaks_chooses_what_a_leak_does_to_the_run() {
    let (_ws, exe) = built(ENDINGS, BuildOptions::default());
    let report = "ebe: when the program ended, ";
    let failed = "ebe: the program fails because it leaked memory (EBE_LEAKS=fail)\n";
    // the way to end, whether it leaks, its status with `warn` and with `fail`
    let ways = [
        ("clean", false, 0, 0),
        ("leak", true, 0, 1),
        ("taken", true, 0, 1),
        ("exit", false, 0, 0),
        ("exit_leak", true, 0, 1),
        ("status", true, 3, 3),
        ("exit_status", true, 4, 4),
    ];
    for (how, leaks, warned, fails) in ways {
        for (value, status) in [("warn", warned), ("fail", fails), ("off", warned), ("0", warned)] {
            let (_, stderr, got) = run_with(&exe, how, &[("EBE_LEAKS", value)]);
            assert_eq!(got, Some(status), "{how} {value}: {stderr}");
            let reports = leaks && (value == "warn" || value == "fail");
            assert_eq!(stderr.contains(report), reports, "{how} {value}: {stderr}");
            assert_eq!(
                stderr.ends_with(failed),
                leaks && value == "fail",
                "{how} {value}: {stderr}"
            );
            if !reports {
                assert_eq!(stderr, "", "{how} {value}");
            }
        }
    }
    // unset is `warn`
    let (_, stderr, status) = run_with(&exe, "leak", &[]);
    assert!(stderr.contains(report) && status == Some(0), "{stderr}");

    // a thread that still runs does not keep the check from running
    let (_, stderr, status) = run_with(&exe, "threads", &[("EBE_LEAKS", "fail")]);
    assert_eq!((stderr.as_str(), status), ("", Some(0)));

    // a panic has its own status, and runs no check
    let (_, stderr, status) = run_with(&exe, "panic", &[("EBE_LEAKS", "fail")]);
    assert!(status != Some(0) && !stderr.contains("EBE_LEAKS"), "{status:?}: {stderr}");

    let (_, stderr, status) =
        run_with(&exe, "clean", &[("EBE_ALLOC", "system"), ("EBE_LEAKS", "fail")]);
    let system = "ebe: the program fails because leaks cannot be checked with EBE_ALLOC=system (EBE_LEAKS=fail)\n";
    assert_eq!((stderr.as_str(), status), (system, Some(1)));

    let (_, stderr, status) = run_with(&exe, "clean", &[("EBE_LEAKS", "Fail")]);
    assert_eq!(
        (stderr.as_str(), status),
        ("ebe: EBE_LEAKS is `strict`, `fail`, `warn` or `off`; using `warn`\n", Some(0))
    );
}

#[test]
fn a_release_build_asked_to_fail_on_leaks_says_it_cannot_check() {
    let (_ws, exe) =
        built(ENDINGS, BuildOptions { profile: BuildProfile::Release, ..BuildOptions::default() });
    let line = "ebe: the program fails because leaks cannot be checked in a release build (EBE_LEAKS=fail)\n";
    for (how, status) in
        [("clean", 1), ("leak", 1), ("exit", 1), ("threads", 1), ("status", 3), ("exit_status", 4)]
    {
        let (_, stderr, got) = run_with(&exe, how, &[("EBE_LEAKS", "fail")]);
        assert_eq!((stderr.as_str(), got), (line, Some(status)), "{how}");
        let (_, stderr, got) = run_with(&exe, how, &[("EBE_LEAKS", "warn")]);
        assert_eq!(
            (stderr.as_str(), got),
            ("", Some(if status == 1 { 0 } else { status })),
            "{how}"
        );
    }
}

// The check stops the other threads.

const HOLDERS: &str = r#"
use core::sync::{channel, Atomic, Sender};
use core::thread;
use core::time::{sleep, Duration};
use core::{alloc, dealloc, leak_checkpoint, leaks_since, Cell};

#[cfg(family = "unix")]
extern "C" {
    fn pthread_create(thread: *usize, attr: *u8, start: fn(*u8) -> *u8, arg: *u8) -> i32;
    fn pthread_join(thread: usize, result: **u8) -> i32;
}

#[cfg(os = "windows")]
extern "C" {
    fn CreateThread(attributes: *u8, stack: usize, start: fn(*u8) -> *u8, arg: *u8, flags: u32, id: *u32) -> usize;
    fn WaitForSingleObject(handle: usize, millis: u32) -> u32;
}

#[cfg(family = "unix")]
unchecked fn pthread_create_c(thread: *usize, start: fn(*u8) -> *u8, arg: *u8) -> i32 {
    pthread_create(thread, null(), start, arg)
}

#[cfg(family = "unix")]
unchecked fn join_c(thread: usize) {
    pthread_join(thread, null());
}

#[cfg(os = "windows")]
unchecked fn pthread_create_c(thread: *usize, start: fn(*u8) -> *u8, arg: *u8) -> i32 {
    thread.write(CreateThread(null(), 0, start, arg, 0, null()));
    (thread.read() == 0) as i32
}

#[cfg(os = "windows")]
unchecked fn join_c(thread: usize) {
    // INFINITE
    WaitForSingleObject(thread, 0xFFFF_FFFF);
}

static READY: Atomic<usize> = Atomic::new(0);
static DONE: Atomic<bool> = Atomic::new(false);

#[thread_local]
static MINE: Cell<Option<String>> = Cell::new(None);

/// Tells the main thread that this one holds what it has, and waits until the check is over.
fn hold() {
    READY.fetch_add(1);
    // bounded, so that a test that goes wrong does not hang
    for _ in 0..30000 {
        if DONE.load() {
            return;
        }
        sleep(Duration::from_millis(1));
    }
}

fn on_the_stack() {
    let text = format("on the stack of a thread {}", 1);
    let boxed = Box::new(7);
    let mut many: Vec<Box<i32>> = Vec::new();
    many.push(Box::new(8));
    hold();
    println("{} {} {}", text, boxed, many[0]);
}

fn in_a_thread_local() {
    MINE.set(Some(format("in a thread-local {}", 2)));
    hold();
}

/// A thread that C made: no list of Ebe's has it.
fn made_by_c(arg: *u8) -> *u8 {
    let own = format("of a thread of C {}", 3);
    let passed = unchecked { (arg as usize ^ 0x5555) as *u64 };
    hold();
    println("{} {}", own, unchecked { passed.read() });
    unchecked {
        dealloc(passed);
    }
    null::<u8>()
}

/// Makes a block and returns its address in a form that the check does not take for it.
fn hidden_block() -> usize {
    unchecked {
        let block: *u64 = alloc(1);
        block.write(99);
        block as usize ^ 0x5555
    }
}

fn lose() {
    forget(format("lost {}", 4));
}

fn main() {
    let from = leak_checkpoint();
    let stack = thread::spawn(on_the_stack);
    thread::spawn(in_a_thread_local).detach();
    let mut c: usize = 0;
    let started = unchecked { pthread_create_c(&mut c as *usize, made_by_c, hidden_block() as *u8) };
    assert(started == 0);
    let (to, inbox) = channel::<String>();
    let receiver = thread::spawn(|| {
        READY.fetch_add(1);
        while let Some(text) = inbox.recv() {
            println("{}", text);
        }
    });
    while READY.load() < 4 {
        sleep(Duration::from_millis(1));
    }
    let (blocks, _) = leaks_since(from);
    println("held: {}", blocks);
    lose();
    let (blocks, _) = leaks_since(from);
    println("lost: {}", blocks);
    // the check from another thread, with this one stopped
    let held = format("held by main {}", 5);
    let worker = thread::spawn(|| {
        let (blocks, _) = leaks_since(from);
        blocks
    });
    println("from a worker: {}", worker.join());
    println("{}", held);
    DONE.store(true);
    close(to);
    stack.join();
    receiver.join();
    unchecked {
        join_c(c);
    }
}

fn close(_to: Sender<String>) {}
"#;

#[test]
fn what_any_thread_holds_is_not_leaked() {
    let (_ws, exe) = built(HOLDERS, BuildOptions::default());
    for mode in ["debug", "guard", "guard-sample"] {
        let (stdout, stderr, status) = run_with(&exe, "", &[("EBE_ALLOC", mode)]);
        assert_eq!(status, Some(0), "{mode}: {stdout}{stderr}");
        for line in ["held: 0\n", "lost: 1\n", "from a worker: 1\n"] {
            assert!(stdout.contains(line), "{mode}: {line}{stdout}{stderr}");
        }
        // the report at the end has the one block that was lost
        assert!(
            stderr.starts_with("ebe: when the program ended, 1 block (10 bytes)"),
            "{mode}: {stderr}"
        );
    }
}

/// Eight threads allocate, free, lock and wait while the main thread checks for leaks over
/// and over: at least `ROUNDS` times and for `MILLIS`. No check may report more than the
/// blocks that were lost between the checks. A check may miss a few of them, when words that
/// happen to point into them are on a stack or in a block at that moment.
const CHURN: &str = r#"
use core::sync::{channel, Arc, Atomic, Mutex, Sender};
use core::thread;
use core::time::{sleep, Duration, Instant};
use core::{env, leak_checkpoint, leaks_since};

static STOP: Atomic<bool> = Atomic::new(false);
static LOCKED: Mutex<u64> = Mutex::new(0);

fn churn(id: u64, to: Sender<String>) -> u64 {
    let mut kept: Vec<String> = Vec::new();
    let mut boxes: Vec<Box<u64>> = Vec::new();
    let mut n = 0u64;
    while !STOP.load() {
        n += 1;
        boxes.push(Box::new(n));
        if boxes.len() > 8 {
            boxes.clear();
        }
        let text = format("item {} of {}", n, id);
        if n % 64 == 0 {
            kept.push(text);
            if kept.len() > 16 {
                kept = Vec::new();
            }
        }
        *LOCKED.lock() += 1;
        if n % 256 == 0 {
            let shared = Arc::new(Mutex::new(Vec::<u64>::new()));
            shared.lock().push(n);
            let _ = to.send(format("from {}", id));
            sleep(Duration::from_micros(50));
        }
        // short-lived threads come and go while the threads are stopped
        if n % 4096 == 0 {
            let name = format("short {}", n);
            thread::spawn(|| name.len()).join();
        }
    }
    n
}

fn number(name: str, otherwise: usize) -> usize {
    match env::var(name) {
        Some(value) => value.as_str().parse_int().unwrap() as usize,
        None => otherwise,
    }
}

// of a size that no other block has, so that no stale pointer to an earlier one is in it
fn lose() {
    let bytes: Vec<u8> = Vec::with_capacity(50000);
    forget(bytes);
}

fn main() {
    let rounds = number("ROUNDS", 1000);
    let millis = number("MILLIS", 2000);
    let from = leak_checkpoint();
    let (to, inbox) = channel::<String>();
    let reader = thread::spawn(|| {
        let mut read = 0u64;
        while let Some(text) = inbox.recv() {
            read += text.len() as u64;
        }
        read
    });
    let mut workers = Vec::new();
    for id in 0..8u64 {
        let mine = to.clone();
        workers.push(thread::spawn_with(mine, |mine| churn(id, mine)));
    }
    let started = Instant::now();
    let mut checks = 0;
    let mut lost = 0;
    let mut wrong = 0;
    let mut near = 0;
    while checks < rounds || started.elapsed() < Duration::from_millis(millis as u64) {
        if checks % 500 == 250 {
            lose();
            lost += 1;
        }
        let (blocks, _) = leaks_since(from);
        // few of the lost blocks are missed
        if blocks + 1 + lost / 10 >= lost {
            near += 1;
        }
        if blocks > lost {
            wrong += 1;
            println("check {}: {} blocks, {} lost", checks, blocks, lost);
        }
        checks += 1;
    }
    STOP.store(true);
    while let Some(worker) = workers.pop() {
        worker.join();
    }
    drop_sender(to);
    reader.join();
    println("{} checks, {} wrong", checks, wrong);
    println("leaks found: {}", near * 10 > checks * 9);
    println("done {}", lost);
}

fn drop_sender(_to: Sender<String>) {}
"#;

/// `EBE_LEAK_STRESS_ROUNDS` makes the run longer.
#[test]
fn checks_while_threads_allocate_and_lock_neither_hang_nor_report_what_is_held() {
    let (_ws, exe) = built(CHURN, BuildOptions::default());
    let rounds = std::env::var("EBE_LEAK_STRESS_ROUNDS").unwrap_or_else(|_| "1000".into());
    for mode in ["debug", "guard"] {
        let env = [("EBE_ALLOC", mode), ("ROUNDS", rounds.as_str()), ("EBE_LEAKS", "off")];
        let (stdout, stderr, status) = run_with(&exe, "", &env);
        assert_eq!(status, Some(0), "{mode}: {stdout}{stderr}");
        assert!(stdout.contains(" 0 wrong\nleaks found: true\n"), "{mode}: {stdout}{stderr}");
        assert_eq!(stderr, "", "{mode}");
    }
}

/// A thread that blocks every signal cannot be stopped on Linux, so nothing is searched.
/// Elsewhere every thread can be stopped.
#[cfg(target_os = "linux")]
const UNSTOPPABLE: &str = r#"
use core::{check_leaks, leak_checkpoint, leaks_since, LeakSkip};
use core::sync::Atomic;
use core::thread;
use core::time::{sleep, Duration};

extern "C" {
    fn sigfillset(set: *u64) -> i32;
    fn pthread_sigmask(how: i32, set: *u64, old: *u64) -> i32;
}

static BLOCKED: Atomic<bool> = Atomic::new(false);

fn main() {
    let from = leak_checkpoint();
    thread::spawn(|| {
        let mut all: [u64; 16] = [0; 16];
        unchecked {
            sigfillset(all.as_mut_slice().ptr());
            // SIG_BLOCK
            pthread_sigmask(0, all.as_mut_slice().ptr(), null());
        }
        BLOCKED.store(true);
        // bounded, so that a test that goes wrong does not hang
        sleep(Duration::from_secs(20));
    })
    .detach();
    while !BLOCKED.load() {
        sleep(Duration::from_millis(1));
    }
    forget(format("lost {}", 1));
    // twice: the signal of the first check is still pending when the second one starts
    let (first, _) = leaks_since(from);
    let (second, _) = leaks_since(from);
    println("{} {}", first, second);
    if let Some(LeakSkip::ThreadsNotStopped(threads)) = check_leaks(from).skipped {
        println("not stopped: {}", threads);
    }
}
"#;

#[cfg(target_os = "linux")]
#[test]
fn a_thread_that_cannot_be_stopped_is_said_to_leave_leaks_unchecked() {
    let (_ws, exe) = built(UNSTOPPABLE, BuildOptions::default());
    let line = "ebe: leaks were not checked because 1 thread could not be stopped";
    let (stdout, stderr, status) = run_with(&exe, "", &[("EBE_LEAKS", "fail")]);
    let asked = format!("{line}\n{line}\n");
    let at_exit = format!("{line}, so the program fails (EBE_LEAKS=fail)\n");
    assert_eq!(
        (stdout.as_str(), stderr, status),
        ("0 0\nnot stopped: 1\n", asked + &at_exit, Some(1))
    );
}

// Guard pages, `EBE_ALLOC=guard`: macOS and Linux.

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
fn guarded(which: &str) -> (String, String, std::process::ExitStatus) {
    let ws = Workspace::single(GUARDED);
    let result = ws.engine().build_with(BuildOptions::default());
    let Some(exe) = result.output.clone() else {
        panic!("build failed:\n{}", render(&ws.root, &result))
    };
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

#[test]
fn guard_pages_stop_a_read_of_a_freed_block_where_it_happens() {
    let (_, stderr, status) = guarded("after");
    assert!(!status.success(), "{stderr}");
    assert!(stderr.contains("ebe: a block of 32 bytes was used after it was freed\n"), "{stderr}");
    assert!(names_only(&stderr).contains("  allocated at:\n    make\n    main\n"), "{stderr}");
    assert!(names_only(&stderr).contains("  freed at:\n    release\n    main\n"), "{stderr}");
    // the function that read it, from the state the system saved
    assert!(names_only(&stderr).contains("  found at:\n    read_late\n    main\n"), "{stderr}");
}

#[test]
fn guard_pages_stop_a_write_past_the_end_of_a_block() {
    let (_, stderr, status) = guarded("past");
    assert!(!status.success(), "{stderr}");
    assert!(
        stderr.contains("ebe: a block of 32 bytes was read or written past its end\n"),
        "{stderr}"
    );
    assert!(names_only(&stderr).contains("  found at:\n    write_past\n    main\n"), "{stderr}");
    assert!(!stderr.contains("freed at"), "{stderr}");
}

#[test]
fn guard_pages_keep_the_checks_of_the_debug_allocator() {
    let (_, stderr, status) = guarded("twice");
    assert!(!status.success(), "{stderr}");
    assert!(stderr.contains("ebe: a block of 32 bytes was freed after it was freed\n"), "{stderr}");
    assert!(names_only(&stderr).contains("  freed at:\n    release\n    main\n"), "{stderr}");
    // and the report of leaks at exit
    let (stdout, stderr, status) = guarded("fine");
    assert!(status.success(), "{stderr}");
    assert_eq!(stdout, "word 199\n");
    assert!(
        stderr.contains("ebe: when the program ended, 1 block (10 bytes) was still allocated"),
        "{stderr}"
    );
}

#[test]
fn a_fault_that_is_no_blocks_is_left_to_the_system() {
    let (_, stderr, status) = guarded("elsewhere");
    #[cfg(unix)]
    assert!(
        matches!(
            std::os::unix::process::ExitStatusExt::signal(&status),
            Some(11) | Some(10) | Some(7)
        ),
        "{status:?} {stderr}"
    );
    // STATUS_ACCESS_VIOLATION
    #[cfg(windows)]
    assert_eq!(status.code(), Some(0xC000_0005_u32 as i32), "{stderr}");
    assert!(!stderr.contains("ebe:"), "{stderr}");
}

// A stack that is used up, in a development build: macOS and Linux.

#[cfg(unix)]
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
#[cfg(unix)]
fn deep(
    which: &str,
    alloc: Option<&str>,
    options: BuildOptions,
) -> (String, String, std::process::ExitStatus) {
    let ws = Workspace::single(DEEP);
    let result = ws.engine().build_with(options);
    let Some(exe) = result.output.clone() else {
        panic!("build failed:\n{}", render(&ws.root, &result))
    };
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
#[cfg(unix)]
const SIGABRT: i32 = 6;

#[cfg(unix)]
#[test]
fn a_stack_overflow_is_reported_after_what_was_printed() {
    use std::os::unix::process::ExitStatusExt;
    let mut builds = vec![BuildOptions::default()];
    if cfg!(feature = "llvm") {
        builds.push(BuildOptions { backend: ebe_engine::Backend::Llvm, ..BuildOptions::default() });
    }
    for options in builds {
        // in `main`, with each of the allocators a development build has
        for alloc in [None, Some("system"), Some("guard"), Some("guard-sample")] {
            let (stdout, stderr, status) = deep("main", alloc, options);
            assert_eq!(stdout, "start\n", "{alloc:?} {stderr}");
            assert!(
                stderr.starts_with("panic: stack overflow in `rec`: the calls are nested too deep"),
                "{alloc:?} {stderr}"
            );
            // the function that calls itself is listed once
            assert!(
                names_only(&stderr).contains("\nstack backtrace:\n   0: rec\n   ...\n"),
                "{alloc:?} {stderr}"
            );
            assert_eq!(status.signal(), Some(SIGABRT), "{alloc:?} {stderr}");
        }
        // in a thread, which has a stack of its own to report on
        let (stdout, stderr, status) = deep("thread", None, options);
        assert_eq!(stdout, "start\n", "{stderr}");
        assert!(stderr.starts_with("panic: stack overflow in `p"), "{stderr}");
        assert!(
            names_only(&stderr).contains("ping\n") && names_only(&stderr).contains("pong\n"),
            "{stderr}"
        );
        assert_eq!(status.signal(), Some(SIGABRT), "{stderr}");
        // calls that are not too deep are none of its business
        let (stdout, stderr, status) = deep("fine", None, options);
        assert_eq!((stdout.as_str(), stderr.as_str()), ("start\n1500 1000\n", ""));
        assert!(status.success());
    }
}

#[cfg(unix)]
#[test]
fn a_fault_that_is_no_stack_overflow_is_left_to_the_system() {
    use std::os::unix::process::ExitStatusExt;
    let (_, stderr, status) = deep("null", None, BuildOptions::default());
    assert!(matches!(status.signal(), Some(11) | Some(10) | Some(7)), "{status:?} {stderr}");
    assert_eq!(stderr, "");
}

/// The leak check meets threads at every stage of their end.
#[test]
fn threads_that_are_ending_do_not_keep_leaks_from_being_checked() {
    let source = r#"
use core::thread;
use core::{leak_checkpoint, leaks_since};

fn main() {
    let from = leak_checkpoint();
    let mut lost = 0;
    for _round in 0..3000 {
        thread::spawn(|| {}).detach();
        let (blocks, _) = leaks_since(from);
        lost += blocks;
    }
    println("{}", lost);
}
"#;
    let ws = Workspace::new(&[("src/main.ebe", source)]);
    let result = ws.engine().build();
    let exe = result.output.clone().unwrap_or_else(|| panic!("{}", render(&ws.root, &result)));
    for mode in ["debug", "guard", "guard-sample"] {
        let (stdout, stderr, status) = run_with(&exe, "", &[("EBE_ALLOC", mode)]);
        assert_eq!((stdout.as_str(), stderr.as_str(), status), ("0\n", "", Some(0)), "{mode}");
    }
}

// Sampled guard pages, `EBE_ALLOC=guard-sample`: macOS and Linux.

/// Runs a program with `which` in the sampled mode, with the variables `env` as well.
fn sampled(exe: &Path, which: &str, env: &[(&str, &str)]) -> (String, String, Option<i32>) {
    let mut all = vec![("EBE_ALLOC", "guard-sample"), ("EBE_BACKTRACE", "0")];
    all.extend_from_slice(env);
    run_with(exe, which, &all)
}

#[test]
fn guard_pages_of_a_sample_report_what_guard_pages_do() {
    let (_ws, exe) = built(GUARDED, BuildOptions::default());
    // every block, and by default the first block of each stack of calls
    for env in [&[("EBE_ALLOC_SAMPLE", "1")][..], &[]] {
        let (_, stderr, status) = sampled(&exe, "after", env);
        assert_ne!(status, Some(0), "{stderr}");
        assert!(
            stderr.contains("ebe: a block of 32 bytes was used after it was freed\n"),
            "{stderr}"
        );
        assert!(names_only(&stderr).contains("  allocated at:\n    make\n    main\n"), "{stderr}");
        assert!(names_only(&stderr).contains("  freed at:\n    release\n    main\n"), "{stderr}");
        assert!(names_only(&stderr).contains("  found at:\n    read_late\n    main\n"), "{stderr}");
        assert!(stderr.contains("  EBE_ALLOC=guard-sample EBE_ALLOC_SEED="), "{stderr}");

        let (_, stderr, status) = sampled(&exe, "past", env);
        assert_ne!(status, Some(0), "{stderr}");
        assert!(
            stderr.contains("ebe: a block of 32 bytes was read or written past its end\n"),
            "{stderr}"
        );

        let (_, stderr, status) = sampled(&exe, "twice", env);
        assert_ne!(status, Some(0), "{stderr}");
        assert!(
            stderr.contains("ebe: a block of 32 bytes was freed after it was freed\n"),
            "{stderr}"
        );

        let (stdout, stderr, status) = sampled(&exe, "fine", env);
        assert_eq!((stdout.as_str(), status), ("word 199\n", Some(0)), "{stderr}");
        assert!(
            stderr.contains("ebe: when the program ended, 1 block (10 bytes) was still allocated"),
            "{stderr}"
        );
    }
}

/// Prints which of its blocks have guard pages: those end where a page does.
const CHOSEN: &str = r#"
use core::{alloc, dealloc};

#[cfg(family = "unix")]
extern "C" {
    fn getpagesize() -> i32;
}

#[cfg(family = "unix")]
unchecked fn ends_at_a_guard_page(end: usize) -> bool {
    end % (getpagesize() as usize) == 0
}

// the C heap of Windows places its blocks anew in each run, so that a block of its own can
// end at a page boundary too: the page behind it has to be closed
#[cfg(os = "windows")]
extern "C" {
    fn VirtualQuery(address: usize, information: *usize, size: usize) -> usize;
}

#[cfg(os = "windows")]
unchecked fn ends_at_a_guard_page(end: usize) -> bool {
    // a MEMORY_BASIC_INFORMATION, whose fifth word holds the state and the protection
    let mut information: [usize; 6] = [0; 6];
    VirtualQuery(end, information.as_mut_slice().ptr(), 48);
    // MEM_COMMIT and PAGE_READWRITE
    end % 4096 == 0 && information[4] != (0x1000 | 4 << 32)
}

fn main() {
    for i in 0..3000 {
        unchecked {
            let p: *u64 = alloc(2);
            if ends_at_a_guard_page(p as usize + 16) {
                print("{} ", i);
            }
            dealloc(p);
        }
    }
    println("");
}
"#;

#[test]
fn a_seed_chooses_the_same_blocks_again() {
    let (_ws, exe) = built(CHOSEN, BuildOptions::default());
    let chosen = |seed: &str, rate: &str| -> Vec<u32> {
        let (stdout, stderr, status) =
            sampled(&exe, "", &[("EBE_ALLOC_SEED", seed), ("EBE_ALLOC_SAMPLE", rate)]);
        assert_eq!(status, Some(0), "{stderr}");
        stdout.split_whitespace().map(|i| i.parse().unwrap()).collect()
    };
    let first = chosen("7", "100");
    // one in a hundred on average, and the first of them all
    assert!((10..90).contains(&first.len()) && first[0] == 0, "{first:?}");
    assert_eq!(chosen("7", "100"), first);
    assert_ne!(chosen("8", "100"), first);
    // not one in a fixed number
    let gaps: std::collections::HashSet<u32> = first.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(gaps.len() > 3, "{first:?}");
    assert_eq!(chosen("7", "1").len(), 3000);
}

/// Blocks of both kinds in one heap: threads allocate, resize and free them, and two leak.
const MIXED: &str = r#"
use core::{leak_checkpoint, leaks_since};
use core::thread;

fn work(seed: usize) -> usize {
    let mut total = 0;
    for round in 0..150 {
        let mut words: Vec<String> = Vec::new();
        for i in 0..(seed + round) % 20 {
            let mut word = format("{}", i);
            for _ in 0..i {
                word.push_str("x");
            }
            words.push(word);
        }
        for word in words.iter() {
            total += word.len();
        }
    }
    total
}

#[inline(never)]
fn lose() {
    let mut v: Vec<u64> = Vec::new();
    for i in 0..100 {
        v.push(i);
    }
    forget(v);
    forget(Box::new([7u8; 100000]));
}

fn main() {
    let from = leak_checkpoint();
    let mut workers = Vec::new();
    for i in 0..8 {
        workers.push(thread::spawn(|| work(i)));
    }
    let mut total = 0;
    while let Some(worker) = workers.pop() {
        total += worker.join();
    }
    lose();
    let (blocks, bytes) = leaks_since(from);
    println("{} {} {}", total, blocks, bytes);
}
"#;

#[test]
fn blocks_with_and_without_guard_pages_live_in_one_heap() {
    let (_ws, exe) = built(MIXED, BuildOptions::default());
    let (expected, stderr, status) = run_with(&exe, "", &[("EBE_LEAKS", "off")]);
    assert_eq!(status, Some(0), "{stderr}");
    assert!(expected.contains(" 2 "), "{expected}");
    for rate in ["1", "3", "1000"] {
        let (stdout, stderr, status) =
            sampled(&exe, "", &[("EBE_ALLOC_SAMPLE", rate), ("EBE_LEAKS", "off")]);
        assert_eq!((&stdout, stderr.as_str(), status), (&expected, "", Some(0)), "{rate}");
    }
}

/// References into locals whose scope has ended, which the compiler cannot follow through a
/// function pointer.
const DEAD: &str = r#"
fn same(x: &i64) -> &i64 {
    x
}

fn returned() -> &i64 {
    let v: i64 = 7;
    let pick: fn(&i64) -> &i64 = same;
    pick(&v)
}

struct Guard {
    seen: i64,
}

impl Drop for Guard {
    fn drop(&mut self) {
        println("guard {}", self.seen);
    }
}

fn main() {
    let pick: fn(&i64) -> &i64 = same;
    let other = 1i64;
    let mut kept = &other;
    {
        let inner: i64 = 7;
        kept = pick(&inner);
        println("inside {}", *kept);
    }
    println("after the block {}", *kept);
    let r = returned();
    let read = *r;
    println("after the return {}", read);
    // what is still in scope is as it was: in `defer`, in a destructor and in each round
    let mut sum = 0;
    for i in 0..3 {
        let item: i64 = i;
        defer println("deferred {}", *pick(&item));
        let _guard = Guard { seen: *pick(&item) };
        sum += *pick(&item);
    }
    println("sum {}", sum);
}
"#;

#[test]
fn a_local_whose_scope_ended_reads_as_a_pattern_in_a_development_build() {
    let mut builds = vec![BuildOptions::default()];
    if cfg!(feature = "llvm") {
        builds.push(BuildOptions { backend: ebe_engine::Backend::Llvm, ..BuildOptions::default() });
    }
    for options in builds {
        let (_ws, exe) = built(DEAD, options);
        let (stdout, stderr, status) = run_with(&exe, "", &[]);
        assert_eq!(status, Some(0), "{stderr}");
        // 0xDD in every byte
        let dead = i64::from_ne_bytes([0xDD; 8]);
        let rounds: String = (0..3).map(|i| format!("guard {i}\ndeferred {i}\n")).collect();
        assert_eq!(
            stdout,
            format!("inside 7\nafter the block {dead}\nafter the return {dead}\n{rounds}sum 3\n")
        );
    }
}

/// A cache that is never emptied, next to work that frees what it allocates.
const CACHE: &str = r#"use core::{env, heap_snapshot, process};
use core::sync::Mutex;

static PAGES: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn render(id: u32) -> String {
    let mut page = String::with_capacity(1000);
    page.push_str(format("page {}", id).as_str());
    page
}

fn churn() {
    for i in 0..100 {
        let _text = format("item {}", i);
    }
}

fn main() {
    PAGES.lock().reserve(100);
    let before = heap_snapshot();
    for id in 0..20 {
        PAGES.lock().push(render(id));
    }
    let after = heap_snapshot();
    println("{}", after.since(&before));
    churn();
    println("{}", heap_snapshot().since(&after));
    if env::var("END").is_some() {
        process::exit(0);
    }
}
"#;

/// The first row of the table in `text`, with the lines of its stack.
fn first_site(text: &str) -> String {
    let rows = text.split_once("type and stack\n").unwrap_or_else(|| panic!("no table:\n{text}")).1;
    let mut lines = rows.lines();
    let mut first = vec![lines.next().unwrap()];
    first.extend(lines.take_while(|line| line.starts_with("                         ")));
    first.join("\n") + "\n"
}

#[test]
fn a_cache_that_is_never_emptied_is_the_largest_site() {
    let (ws, exe) = built(CACHE, BuildOptions::default());
    let run = |env: &[(&str, &str)]| {
        let mut command = Command::new(&exe);
        command
            .env_remove("EBE_ALLOC")
            .env_remove("EBE_LEAKS")
            .env_remove("EBE_HEAP")
            .env_remove("EBE_HEAP_EVERY");
        command.env_remove("END").envs(env.iter().copied());
        let out = command.output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        (text(&out.stdout), text(&out.stderr))
    };
    let (quiet_stdout, quiet_stderr) = run(&[]);
    assert_eq!(quiet_stderr, "", "a report that nothing asked for");
    let row = |first: &str| {
        format!(
            "{first}\n                         render  src/main.ebe:7\n                         main    src/main.ebe:22\n"
        )
    };
    {
        // the difference of two snapshots, and then nothing after the work that frees
        assert!(quiet_stdout.starts_with("+20000 bytes in +20 blocks\n"), "{quiet_stdout}");
        assert_eq!(first_site(&quiet_stdout), row("      +20000      +20  u8"));
        assert!(quiet_stdout.ends_with("\n0 bytes in 0 blocks\n"), "{quiet_stdout}");
    }
    let ends: [&[(&str, &str)]; 2] = [&[("EBE_HEAP", "on")], &[("EBE_HEAP", "1"), ("END", "exit")]];
    for env in ends {
        let (stdout, stderr) = run(env);
        assert_eq!(stdout, quiet_stdout);
        assert!(stderr.starts_with("ebe: heap when the program ended: "), "{stderr}");
        assert!(stderr.contains(" bytes in ") && stderr.contains(" live, peak "), "{stderr}");
        assert!(stderr.ends_with("  (EBE_HEAP=0 leaves this report out)\n"), "{stderr}");
        {
            assert_eq!(first_site(&stderr), row("       20000       20  u8"));
        }
    }
    // both kinds of block with guard pages, and the sizes the program asked for
    {
        let debug = run(&[("EBE_HEAP", "on")]);
        let sampled =
            [("EBE_HEAP", "on"), ("EBE_ALLOC", "guard-sample"), ("EBE_ALLOC_SAMPLE", "2")];
        for env in [&[("EBE_HEAP", "on"), ("EBE_ALLOC", "guard")][..], &sampled[..]] {
            let other = run(env);
            assert_eq!(other.0, debug.0, "{env:?}");
            assert_eq!(other.1, debug.1, "{env:?}");
        }
    }
    // without the debug allocator there is one line, and no numbers
    let (stdout, stderr) = run(&[("EBE_HEAP", "on"), ("EBE_ALLOC", "system")]);
    assert_eq!(stderr, "ebe: no heap report: EBE_ALLOC=system turns the debug allocator off\n");
    let none = "no heap growth: EBE_ALLOC=system turns the debug allocator off\n";
    assert_eq!(stdout, format!("{none}{none}"));
    let (_, stderr) = run(&[("EBE_HEAP", "yes")]);
    assert_eq!(stderr, "ebe: EBE_HEAP is `on` or `off`; using `off`\n");
    drop(ws);
}

#[test]
fn a_release_build_says_that_it_has_no_heap_report() {
    let options = BuildOptions { profile: BuildProfile::Release, ..BuildOptions::default() };
    let (stdout, stderr, status) = run_both(CACHE, options, &[("EBE_HEAP", "on")]);
    assert!(status.success(), "{stderr}");
    assert_eq!(stderr, "ebe: no heap report: a release build has no debug allocator\n");
    let none = "no heap growth: a release build has no debug allocator\n";
    assert_eq!(stdout, format!("{none}{none}"));
}

/// The report of lost blocks comes first, then that of the live ones. A panic writes neither.
#[test]
fn a_heap_report_follows_the_leak_report() {
    let main = "use core::env;\n\
         fn lose() { forget(Box::new(7u64)); }\n\
         fn main() { lose(); if env::var(\"END\").is_some() { panic(\"stop\"); } }\n";
    let (stderr, status) =
        run_built(main, BuildOptions::default(), &[("EBE_HEAP", "on"), ("EBE_LEAKS", "fail")]);
    assert_eq!(status.code(), Some(1), "{stderr}");
    let lost = stderr.find("still allocated").unwrap_or_else(|| panic!("{stderr}"));
    let live =
        stderr.find("ebe: heap when the program ended: ").unwrap_or_else(|| panic!("{stderr}"));
    assert!(lost < live, "{stderr}");
    // a leaked block is live too
    assert!(stderr[live..].contains("Box<u64>"), "{stderr}");
    let (stderr, status) =
        run_built(main, BuildOptions::default(), &[("EBE_HEAP", "on"), ("END", "panic")]);
    assert!(!status.success() && !stderr.contains("ebe: heap"), "{stderr}");
}

/// A program that runs for long reports on the way, at an allocation.
#[test]
fn a_running_program_reports_at_the_interval() {
    let main = "use core::time;\n\
         fn main() {\n\
             let mut log: Vec<String> = Vec::new();\n\
             let start = time::Instant::now();\n\
             while start.elapsed().as_millis() < 2500 {\n\
                 log.push(String::from(\"request\"));\n\
                 time::sleep(time::Duration::from_millis(20));\n\
             }\n\
             println(\"{}\", log.len() > 0);\n\
         }\n";
    let (_ws, exe) = built(main, BuildOptions::default());
    let run = |env: &[(&str, &str)]| {
        let mut command = Command::new(&exe);
        command.env_remove("EBE_ALLOC").env_remove("EBE_LEAKS").env_remove("EBE_HEAP");
        let out = command.envs(env.iter().copied()).output().unwrap();
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stderr).into_owned()
    };
    let stderr = run(&[("EBE_HEAP_EVERY", "1")]);
    assert!(stderr.matches("ebe: heap of the running program: ").count() >= 1, "{stderr}");
    assert!(stderr.contains("ebe: heap when the program ended: "), "{stderr}");
    assert_eq!(run(&[("EBE_HEAP_EVERY", "1"), ("EBE_HEAP", "off")]), "");
}
