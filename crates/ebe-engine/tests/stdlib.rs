//! The parts of the core library a command-line program is made of that a test inside the
//! program cannot check: arguments, the environment it is given, standard input and output,
//! failures, and what the compiler rejects. The rest is tested in `core/**/*_test.ebe`.

mod common;

use common::{errors, run, run_with};

fn assert_contains(output: &str, needle: &str) {
    assert!(output.contains(needle), "expected `{needle}` in:\n{output}");
}

#[test]
fn arguments_and_environment() {
    let out = run_with(
        r#"
use core::env;

fn main(args: Vec<String>) {
    println("{}", args.len());
    let mut i = 1;
    while i < args.len() {
        println("{}: {}", i, args[i]);
        i += 1;
    }
    println("{} {}", env::var("EBE_TEST_VALUE"), env::var("EBE_SURELY_NOT_SET"));
}
"#,
        &["first", "second arg", "ünïcode"],
        "",
    );
    assert_eq!(
        out.stdout, "4\n1: first\n2: second arg\n3: ünïcode\nSome(from the environment) None\n",
        "stderr: {}",
        out.stderr
    );

    let out = errors("fn main(count: i32) {}\n");
    assert_contains(
        &out,
        "`main` must take no parameters or `args: Vec<String>`, and return `()`, \
         `process::ExitCode`, `Result<(), E>` or `Result<ExitCode, E>`",
    );
}

#[test]
fn standard_input() {
    let out = run_with(
        r#"
use core::io;

fn main() {
    let mut n = 0;
    loop {
        match io::read_line().unwrap() {
            Some(line) => {
                n += 1;
                println("{}: [{}]", n, line);
            }
            None => { break; }
        }
    }
}
"#,
        &[],
        "first\nsecond line\r\n\nlast without newline",
    );
    assert_eq!(out.stdout, "1: [first]\n2: [second line]\n3: []\n4: [last without newline]\n");

    let out = run_with(
        r#"
use core::io;
use core::io::BufRead;

fn main() {
    let mut input = io::stdin();
    let mut sum = 0;
    loop {
        match input.read_line().unwrap() {
            Some(line) => {
                match line.trim().parse_int() {
                    Ok(n) => { sum += n; }
                    Err(_) => { eprintln("skipping `{}`", line); }
                }
            }
            None => { break; }
        }
    }
    println("{}", sum);
}
"#,
        &[],
        "10\n 20 \nabc\n12\n",
    );
    assert_eq!(out.stdout, "42\n");
    assert_eq!(out.stderr, "skipping `abc`\n");
}

#[test]
fn failures_say_where_they_happened() {
    let panics = [
        ("fn main() {\n    panic(\"boom {}\", 1);\n}\n", "panic at src/main.ebe:2: boom 1\n"),
        (
            "fn main() {\n\n    assert(1 + 1 == 3, \"math\");\n}\n",
            "panic at src/main.ebe:3: math\n",
        ),
        ("fn main() {\n    assert(false);\n}\n", "panic at src/main.ebe:2: assertion failed\n"),
        (
            "fn main() {\n    let v: Vec<i32> = Vec::new();\n    println(\"{}\", v[3]);\n}\n",
            "panic at src/main.ebe:3: index out of bounds: the length is 0 but the index is 3\n",
        ),
        (
            "fn zero() -> i32 { 0 }\nfn main() {\n    println(\"{}\", 7 / zero());\n}\n",
            "panic at src/main.ebe:3: division by zero\n",
        ),
        (
            "fn zero() -> u8 { 0 }\nfn main() {\n    let mut n = 9u8;\n    n %= zero();\n}\n",
            "panic at src/main.ebe:4: division by zero\n",
        ),
    ];
    for (program, message) in panics {
        let out = run(program);
        assert_eq!(out.stderr, message, "program:\n{program}");
        assert_eq!(out.stdout, "");
        assert_ne!(out.code, 0);
    }
}

#[test]
fn format_into_checks_its_arguments() {
    let out = errors(
        r#"
fn main() {
    let s = String::new();
    format_into(&s, "x");
    format_into();
    let mut t = String::new();
    format_into(&mut t, "{} {}", 1);
}
"#,
    );
    assert_contains(&out, ":4: Error: mismatched types: expected `&mut String`, found `&String`");
    assert_contains(&out, ":5: Error: `format_into` needs the `&mut String` to append to");
    assert_contains(
        &out,
        ":7: Error: format string has 2 placeholder(s) but 1 argument(s) were supplied",
    );
}

#[test]
fn cfg_names_only_known_targets() {
    let out = errors(
        r#"
#[cfg(os = "beos")]
fn a() {}

#[cfg(windows)]
fn b() {}

#[cfg(arch = "x86_64", os = "linux")]
fn c() {}

#[cfg(family = "unix")]
fn d() {}

#[cfg(os = "windows", arch = "x86_64")]
fn e() {}

fn main() {}
"#,
    );
    // `windows` and `unix` stand for `family = ".."`
    assert_contains(
        &out,
        ":2: Error: unknown `os` `\"beos\"`; it is one of `\"macos\"`, `\"linux\"`, `\"windows\"`",
    );
    assert_eq!(out.matches("Error").count(), 1, "{out}");
}

#[test]
fn methods_of_built_in_types_belong_to_core() {
    let out = errors(
        r#"
impl str {
    fn shout(self) -> String { self.to_upper() }
}

fn main() {
    let n = "x".nope();
}
"#,
    );
    assert_contains(
        &out,
        ":2: Error: impl blocks are only allowed for structs and enums defined in the same package",
    );
    assert_contains(&out, ":7: Error: no method `nope` found for type `str`");
}

#[test]
fn a_stdout_handle_is_flushed_at_exit_and_leaves_stdout_open() {
    let out = run(r#"
use core::io;
use core::io::Write;

fn main() -> Result<(), io::Error> {
    {
        let mut out = io::stdout();
        out.write_str("flushed\n")?;
        out.flush()?;
    }
    println("still open");
    let mut out = io::stdout();
    out.write_str("buffered\n")?;
    Ok(())
}
"#);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(out.stdout, "flushed\nstill open\nbuffered\n");
}

#[cfg(unix)]
#[test]
fn failed_buffered_writes_preserve_the_ledger_save() {
    let ws = common::Workspace::with_manifest(
        "[package]\nname = \"app\"\n[native]\nsources = [\"limit.c\"]\n",
        &[
            ("src/ledger.ebe", include_str!("../../../vendor/libui/examples/ledger/ledger.ebe")),
            (
                "limit.c",
                r#"
#include <signal.h>
#include <sys/resource.h>

int limit_file_size(int blocked) {
    static struct rlimit original;
    if (!blocked) {
        return setrlimit(RLIMIT_FSIZE, &original);
    }
    if (signal(SIGXFSZ, SIG_IGN) == SIG_ERR ||
        getrlimit(RLIMIT_FSIZE, &original) != 0) {
        return -1;
    }
    struct rlimit zero = original;
    zero.rlim_cur = 0;
    return setrlimit(RLIMIT_FSIZE, &zero);
}
"#,
            ),
            (
                "src/main.ebe",
                r#"
use core::fs;
use core::io;
use core::io::Write;

extern "C" { fn limit_file_size(blocked: i32) -> i32; }

fn main() -> Result<(), io::Error> {
    let mut ledger = Ledger { expenses: Vec::new() };
    ledger.expenses.push(Expense { description: String::from("Café, lunch"), amount: 42, category: 0 });
    ledger.save("ledger.csv")?;
    ledger.expenses.push(Expense { description: String::from("Train"), amount: 21, category: 1 });
    ledger.save("ledger.csv")?;
    let mut file = io::BufWriter::new(fs::File::create("ordinary")?);
    assert(unchecked { limit_file_size(1) } == 0);
    file.write_str("buffered")?;
    assert(file.flush().is_err());
    assert(fs::write_str("ordinary", "failed").is_err());
    ledger.expenses.clear();
    ledger.expenses.push(Expense { description: String::from("Bus"), amount: 5, category: 1 });
    assert(ledger.save("ledger.csv").is_err());
    assert(unchecked { limit_file_size(0) } == 0);
    let loaded = Ledger::open("ledger.csv")?;
    assert(loaded.expenses.len() == 2);
    assert(loaded.expenses[0].description.as_str() == "Café, lunch");
    assert(loaded.expenses[1].description.as_str() == "Train");
    assert(loaded.total() == 63 && loaded.total_of(1) == 21);
    assert(fs::read_to_string("ledger.csv")?.as_str() == "42,0,Café, lunch\n21,1,Train\n");
    let entries = fs::list_dir(".")?;
    for entry in &entries {
        assert(!entry.starts_with(".ebe-write-"));
    }
    println("ok");
    Ok(())
}
"#,
            ),
        ],
    );
    let out = common::run_workspace(&ws);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(out.stdout, "ok\n");
}

/// A map's order differs from run to run, as its keys are hashed with a seed of the run, and
/// `EBE_HASH_SEED` fixes the seed for runs that must repeat.
#[test]
fn the_order_of_a_map_follows_the_seed_of_the_run() {
    let ws = common::Workspace::single(
        "fn main() {\n    let mut m: Map<i32, i32> = Map::new();\n    for i in 0..40 {\n        m.insert(i, i);\n    }\n    let mut order = String::new();\n    for (k, _) in m.iter() {\n        order.push_str(format(\"{} \", k).as_str());\n    }\n    println(\"{}\", order);\n}\n",
    );
    let exe = ws.engine().build().output.expect("builds");
    let run = |seed: Option<&str>| {
        let mut command = std::process::Command::new(&exe);
        match seed {
            Some(seed) => command.env("EBE_HASH_SEED", seed),
            None => command.env_remove("EBE_HASH_SEED"),
        };
        String::from_utf8(command.output().unwrap().stdout).unwrap()
    };
    assert_eq!(run(Some("7")), run(Some("7")));
    assert_ne!(run(Some("7")), run(Some("8")));
    // unseeded runs differ; four in a row with the same order of forty keys would be chance
    let orders: std::collections::BTreeSet<String> = (0..4).map(|_| run(None)).collect();
    assert!(orders.len() > 1, "{orders:?}");
}

/// Bounds a float range cannot be drawn from are a panic that names them, as for integers.
#[test]
fn a_float_range_refuses_bounds_it_cannot_use() {
    let programs = [
        (
            "r.range_f64(5.0, 1.0)",
            "`Rng::range_f64` needs finite bounds with `low <= high`, got 5.0..1.0",
        ),
        (
            "r.range_f64(0.0, f64::INFINITY)",
            "`Rng::range_f64` needs finite bounds with `low <= high`, got 0.0..inf",
        ),
        (
            "r.range_f32(0.0, f32::INFINITY)",
            "`Rng::range_f32` needs finite bounds with `low <= high`, got 0.0..inf",
        ),
        (
            "r.range_f32(f32::NAN, 1.0)",
            "`Rng::range_f32` needs finite bounds with `low <= high`, got NaN..1.0",
        ),
    ];
    for (call, message) in programs {
        let out = run(&format!(
            "use core::rand::Rng;\nfn main() {{\n    let mut r = Rng::new(1);\n    println(\"{{}}\", {call});\n}}\n"
        ));
        assert_contains(&out.stderr, message);
        assert_ne!(out.code, 0);
    }
}

/// A program whose standard output cannot be written does not end as if all went well: it
/// can ask, and a status of 0 becomes 1 with a line on standard error.
#[cfg(unix)]
#[test]
fn output_that_cannot_be_written_is_a_failure() {
    use std::process::{Command, Stdio};
    let ws = common::Workspace::single(
        r#"
use core::process;

fn main(args: Vec<String>) {
    let mut i = 0;
    while i < 3000 {
        println("line {}", i);
        i += 1;
    }
    eprintln("failed: {}", core::stdout_failed());
    if args.len() > 1 {
        process::exit(args[1].as_str().parse_int().unwrap() as i32);
    }
}
"#,
    );
    let result = ws.engine().build();
    let exe =
        result.output.clone().unwrap_or_else(|| panic!("{}", common::render(&ws.root, &result)));
    // a descriptor opened for reading: every write to it fails
    let closed = || Stdio::from(std::fs::File::open(&exe).unwrap());
    let run = |args: &[&str], stdout: Stdio| {
        let out =
            Command::new(&exe).args(args).stdout(stdout).env("EBE_LEAKS", "0").output().unwrap();
        (out.status.code(), String::from_utf8_lossy(&out.stderr).to_string())
    };
    let said = "failed: true\nebe: could not write to standard output\n".to_string();
    assert_eq!(run(&[], closed()), (Some(1), said.clone()));
    assert_eq!(run(&["0"], closed()), (Some(1), said));
    // the program's own failure status stays
    assert_eq!(run(&["3"], closed()), (Some(3), "failed: true\n".to_string()));
    assert_eq!(run(&[], Stdio::piped()), (Some(0), "failed: false\n".to_string()));
}
