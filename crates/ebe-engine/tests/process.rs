//! `core::process`: exit codes, the output buffer, and the programs a program starts.

mod common;

use common::{errors, run, run_with};

#[test]
fn main_returns_an_exit_code() {
    let program = r#"
use core::process::ExitCode;

fn main(args: Vec<String>) -> ExitCode {
    if args.len() < 2 {
        return ExitCode::success();
    }
    match args[1].as_str() {
        "fail" => ExitCode::failure(),
        "usage" => ExitCode::new(2),
        _ => ExitCode::new(42),
    }
}
"#;
    assert_eq!(run_with(program, &[], "").code, 0);
    assert_eq!(run_with(program, &["fail"], "").code, 1);
    assert_eq!(run_with(program, &["usage"], "").code, 2);
    assert_eq!(run_with(program, &["other"], "").code, 42);
}

#[test]
fn main_returns_a_result_of_an_exit_code() {
    let program = r#"
use core::process::ExitCode;

fn main(args: Vec<String>) -> Result<ExitCode, String> {
    println("working");
    if args.len() > 1 {
        return Err(format("no such thing: {}", args[1]));
    }
    Ok(ExitCode::new(3))
}
"#;
    let out = run_with(program, &[], "");
    assert_eq!((out.stdout.as_str(), out.code), ("working\n", 3));
    let out = run_with(program, &["x"], "");
    assert_eq!(out.code, 1);
    assert_eq!(out.stderr, "Error: no such thing: x\n");
}

#[test]
fn main_with_another_return_type_is_an_error() {
    let out = errors("fn main() -> i32 { 0 }\n");
    assert!(out.contains("`process::ExitCode`"), "{out}");
}

#[test]
fn exit_writes_out_what_was_printed() {
    let out = run(
        r#"
use core::process;

fn main() {
    print("no newline");
    println(" and the rest");
    print("last");
    process::exit(7);
}
"#,
    );
    assert_eq!((out.stdout.as_str(), out.code), ("no newline and the rest\nlast", 7));
}

#[test]
fn println_and_stdout_keep_their_order() {
    let out = run(
        r#"
use core::io;
use core::io::Write;

fn main() {
    let mut out = io::stdout();
    print("1 ");
    out.write_str("2 ").unwrap();
    println("3");
    out.write_all("4\n".bytes()).unwrap();
    eprintln("to stderr");
    println("5");
}
"#,
    );
    assert_eq!(out.stdout, "1 2 3\n4\n5\n");
    assert_eq!(out.stderr, "to stderr\n");
}

#[test]
fn a_panic_comes_after_what_was_printed() {
    let out = run(
        r#"
fn main() {
    println("first");
    print("second");
    let items: Vec<i32> = Vec::new();
    println("{}", items[3]);
}
"#,
    );
    assert_eq!(out.stdout, "first\nsecond");
    assert!(out.stderr.starts_with("panic at"), "{}", out.stderr);
    assert_ne!(out.code, 0);
}

#[test]
fn a_panic_calls_the_hook_once_before_it_aborts() {
    let out = run(
        r#"
fn note(message: str, location: str) {
    eprintln("hook: {} at {}", message, location);
    panic("inside the hook");
}

fn main() {
    core::set_panic_hook(note);
    panic("the first {}", 1);
}
"#,
    );
    let first = out.stderr.find("panic at src/main.ebe:9: the first 1\n").expect(&out.stderr);
    let hook = out.stderr.find("hook: the first 1 at src/main.ebe:9\n").expect(&out.stderr);
    let second = out.stderr.find("panic at src/main.ebe:4: inside the hook\n").expect(&out.stderr);
    assert!(first < hook && hook < second, "{}", out.stderr);
    assert_eq!(out.stderr.matches("hook: ").count(), 1, "{}", out.stderr);
    assert_ne!(out.code, 0);
}

#[cfg(unix)]
#[test]
fn lines_from_two_threads_do_not_mix() {
    // Standard output goes into a pipe that a thread of the program reads and checks, so
    // that what the test sees does not depend on how the threads took turns.
    let out = run(
        r#"
use core::io;
use core::io::{BufRead, BufReader, Read, Write};
use core::os::Fd;
use core::thread;

extern "C" {
    fn pipe(fds: *i32) -> i32;
    fn dup(fd: i32) -> i32;
    fn dup2(fd: i32, target: i32) -> i32;
}

struct PipeEnd {
    fd: Fd,
}

impl Read for PipeEnd {
    fn read(&mut self, buffer: [mut u8]) -> Result<usize, io::Error> {
        match self.fd.read(buffer) {
            Ok(n) => Ok(n),
            Err(code) => Err(io::Error::from_code(code, "pipe")),
        }
    }
}

fn check(line: str) -> bool {
    let parts = line.split(' ').collect::<Vec<_>>();
    if parts.len() != 2 || parts[0].len() != 75 {
        return false;
    }
    let first = parts[0].bytes()[0];
    (first == b'a' || first == b'b') && parts[0].bytes().iter().all(|b| *b == first) && parts[1].parse_int().is_ok()
}

fn main() {
    let mut ends: [i32; 2] = [0; 2];
    let saved = unchecked { dup(1) };
    unchecked {
        pipe(ends.as_mut_slice().ptr());
        dup2(ends[1], 1);
    }
    let write_end = Fd::from_raw(ends[1]);
    let reader = thread::spawn_with(PipeEnd { fd: Fd::from_raw(ends[0]) }, |end| {
        let mut lines = BufReader::new(end);
        let mut good = 0;
        let mut bad = 0;
        while let Some(line) = lines.read_line().unwrap() {
            if check(line.as_str()) { good += 1; } else { bad += 1; }
        }
        (good, bad)
    });
    let a = thread::spawn(|| {
        let mut i = 0;
        while i < 2000 {
            println("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa {}", i);
            i += 1;
        }
    });
    let mut i = 0;
    while i < 2000 {
        println("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb {}", i);
        i += 1;
    }
    a.join();
    io::stdout().flush().unwrap();
    // the reader sees the end once both write ends are closed
    unchecked { dup2(saved, 1); }
    drop_end(write_end);
    let (good, bad) = reader.join();
    println("{} whole lines, {} mixed", good, bad);
}

fn drop_end(_end: Fd) {}
"#,
    );
    assert_eq!(out.stdout, "4000 whole lines, 0 mixed\n", "{}", out.stderr);
}

#[test]
fn a_prompt_shows_before_input_is_read() {
    let out = run_with(
        r#"
use core::io;
use core::io::BufRead;

fn main() {
    print("name? ");
    let mut input = io::stdin();
    let name = input.read_line().unwrap().unwrap();
    println("hello {}", name);
}
"#,
        &[],
        "Ada\n",
    );
    assert_eq!(out.stdout, "name? hello Ada\n");
}

/// `Command` on Windows, with this test's own program as the child: arguments that need
/// quoting, exit codes, standard streams, the environment, time limits, `PATH` and
/// `PATHEXT`, pipelines, and batch files.
#[cfg(windows)]
#[test]
fn commands_on_windows() {
    let out = run(
        r#"
use core::env;
use core::fs;
use core::io;
use core::io::{ErrorKind, Read, Write};
use core::process;
use core::process::{Command, Pipeline, Stdio};
use core::time::Duration;

fn child(args: Vec<String>) -> Result<(), io::Error> {
    let what = args[1].as_str();
    if what == "args" {
        let mut i = 2;
        while i < args.len() {
            println("[{}]", args[i]);
            i += 1;
        }
    } else if what == "upper" {
        let mut input = io::stdin();
        let text = input.read_to_string()?;
        print("{}", text.to_upper());
    } else if what == "exit" {
        process::exit(7);
    } else if what == "sleep" {
        core::time::sleep(Duration::from_secs(30));
    } else if what == "env" {
        println("{}", env::var("EBE_CHILD").unwrap_or(String::from("unset")));
    }
    Ok(())
}

fn main(args: Vec<String>) -> Result<(), io::Error> {
    if args.len() > 1 {
        return child(args);
    }
    let me = env::current_exe()?;
    let exe = me.as_str();
    println("ids {} {}", process::id() > 0, process::parent_id() > 0);

    let quoted = ["args", "two words", "say \"hi\"", "end\\", "", "a\\\\b", "x\\\"y"];
    print("{}", Command::new(exe).args(quoted.as_slice()).output()?.stdout_text());

    let status = Command::new(exe).arg("exit").status()?;
    println("{} {:?} {}", status, status.code(), status.success());

    let mut upper = Command::new(exe).arg("upper").stdin(Stdio::Pipe).stdout(Stdio::Pipe).spawn()?;
    upper.stdin.take().unwrap().write_str("through a pipe")?;
    println("{}", upper.wait_with_output()?.stdout_text());

    println("{}", Command::new(exe).arg("env").env("EBE_CHILD", "set").read()?);
    println("{}", Command::new(exe).arg("env").env_remove("EBE_CHILD").read()?);

    let slow = Command::new(exe).arg("sleep").timeout(Duration::from_millis(300)).status();
    println("{}", slow.err().unwrap().kind == ErrorKind::TimedOut);

    let mut sleeper = Command::new(exe).arg("sleep").spawn()?;
    println("{:?}", sleeper.try_wait()?.is_none());
    sleeper.kill()?;
    println("{:?}", sleeper.wait()?.code());

    println("{}", Command::new("cmd").args(["/C", "echo found on the path"].as_slice()).read()?);
    println("{}", Command::new("ebe-no-such-program").status().err().unwrap().kind == ErrorKind::NotFound);

    let piped = Pipeline::new().then(Command::new(exe).args(["args", "piped"].as_slice())).then(Command::new(exe).arg("upper")).output()?;
    print("{}", piped.stdout_text());

    fs::write_str("echo.cmd", "@echo %~1\r\n")?;
    println("{}", Command::new(".\\echo.cmd").arg("from a batch file").read()?);
    println("{}", Command::new(".\\echo.cmd").arg("a&b").read().err().unwrap().kind == ErrorKind::InvalidInput);
    Ok(())
}
"#,
    );
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "ids true true\n\
         [two words]\n[say \"hi\"]\n[end\\]\n[]\n[a\\\\b]\n[x\\\"y]\n\
         exit status 7 Some(7) false\n\
         THROUGH A PIPE\n\
         set\nunset\n\
         true\n\
         true\nSome(1)\n\
         found on the path\n\
         true\n\
         [PIPED]\n\
         from a batch file\n\
         true\n"
    );
}

#[cfg(unix)]
#[test]
fn commands() {
    let out = run(
        r#"
use core::fs;
use core::fs::{File, TempDir};
use core::io;
use core::io::{AsFd, ErrorKind, Read, Write};
use core::process;
use core::process::{Command, Pipeline, Stdio};
use core::signal;
use core::signal::Signal;
use core::time::Duration;

fn main() -> Result<(), io::Error> {
    println("ids {} {}", process::id() > 0, process::parent_id() > 0);

    // output, read, run
    let out = Command::new("echo").args(["one", "two"].as_slice()).output()?;
    println("{} [{}] {}", out.status, out.stdout_text(), out.stderr.len());
    println("[{}]", Command::new("printf").arg("line\n").read()?);
    let failed = Command::new("false").run().err().unwrap();
    println("{}", failed);
    let status = Command::new("sh").args(["-c", "exit 3"].as_slice()).status()?;
    println("{} {} {}", status, status.code(), status.success());
    println("{}", status.check().is_err());

    // a missing program
    let missing = Command::new("no-such-program-anywhere").status().err().unwrap();
    println("{} {}", missing.kind == ErrorKind::NotFound, missing);
    let missing_path = Command::new("./no/such/thing").status().err().unwrap();
    println("{}", missing_path.kind == ErrorKind::NotFound);

    // stdin in, stdout out
    let mut cat = Command::new("cat").stdin(Stdio::Pipe).stdout(Stdio::Pipe).spawn()?;
    let mut input = cat.stdin.take().unwrap();
    input.write_str("through cat\n")?;
    drop_it(input);
    let mut echoed = String::new();
    let mut output = cat.stdout.take().unwrap();
    echoed = output.read_to_string()?;
    println("[{}] {}", echoed.trim(), cat.wait()?);

    // a lot on both streams at once
    let big = Command::new("sh").args(["-c", "head -c 1000000 /dev/zero; head -c 700000 /dev/zero >&2"].as_slice()).output()?;
    println("{} {} {}", big.stdout.len(), big.stderr.len(), big.status);

    // environment and directory
    let clean = Command::new("sh").args(["-c", "echo \"$A-$HOME-$B\""].as_slice()).env_clear().env("A", "1").env("B", "2").env_remove("B").read()?;
    println("[{}]", clean);
    println("[{}]", Command::new("pwd").dir("/").read()?);
    let nowhere = Command::new("pwd").dir("/no/such/dir").status().err().unwrap();
    println("{}", nowhere.kind == ErrorKind::NotFound);

    // signals and time limits
    let killed = Command::new("sh").args(["-c", "kill -TERM $$"].as_slice()).status()?;
    println("{} {} {}", killed, killed.code(), killed.signal());
    let mut sleeper = Command::new("sleep").arg("5").spawn()?;
    println("{}", sleeper.wait_timeout(Duration::from_millis(100))?);
    sleeper.kill()?;
    println("{}", sleeper.wait()?);
    let late = Command::new("sleep").arg("5").timeout(Duration::from_millis(200)).status().err().unwrap();
    println("{} {}", late.kind == ErrorKind::TimedOut, late);
    let quick = Command::new("sleep").arg("0").spawn()?.wait_timeout(Duration::from_secs(5))?;
    println("{}", quick);

    // pipelines
    let counted = Pipeline::new()
        .then(Command::new("printf").arg("b\\na\\nb\\n"))
        .then(Command::new("sort"))
        .then(Command::new("uniq").arg("-c"))
        .output()?;
    let mut lines: Vec<String> = Vec::new();
    for line in counted.stdout_text().as_str().lines() {
        lines.push(String::from(line.trim()));
    }
    println("{} {}", lines, counted.status);
    println("{}", Pipeline::new().then(Command::new("true")).then(Command::new("false")).then(Command::new("cat")).run().is_err());

    // streams to files
    let scratch = TempDir::new("ebe-process-")?;
    let log = scratch.join("log.txt");
    Command::new("echo").arg("to a file").stdout(Stdio::File(File::create(log.as_path())?)).status()?;
    println("[{}]", fs::read_to_string(log.as_path())?.trim());
    let (reader, writer) = process::pipe()?;
    Command::new("echo").arg("through a pipe").stdout(Stdio::from_child(writer)).status()?;
    let mut reader = reader;
    let mut got: [u8; 64] = [0; 64];
    let n = reader.read(got.as_mut_slice())?;
    println("[{}]", String::from_utf8_lossy(got.as_slice()[0..n]).trim());

    // only the standard streams reach a child
    let mut open: Vec<File> = Vec::new();
    while open.len() < 20 {
        open.push(File::open(log.as_path())?);
    }
    let high = open[19].fd();
    let probe = format("if [ -e /dev/fd/{} ]; then echo open; else echo closed; fi", high);
    println("fd {} in the child: {}", high > 12, Command::new("sh").args(["-c", probe.as_str()].as_slice()).read()?);

    // a signal this program ignores is not ignored in the child
    signal::ignore(Signal::Pipe)?;
    let piped = Command::new("sh").args(["-c", "yes | head -1"].as_slice()).output()?;
    println("[{}] [{}]", piped.stdout_text().trim(), piped.stderr_text());

    let mut forwarded: Vec<String> = Vec::new();
    forwarded.push(String::from("a b"));
    forwarded.push(String::from("c"));
    println("[{}]", Command::new("printf").arg("%s|").args_owned(forwarded.as_slice()).read()?);
    Ok(())
}

fn drop_it<T>(_value: T) {}
"#,
    );
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(out.stdout, EXPECTED_COMMANDS);
}

#[cfg(unix)]
const EXPECTED_COMMANDS: &str = "\
ids true true
exit status 0 [one two
] 0
[line]
`false`: exit status 1: failed
exit status 3 Some(3) false
true
true no-such-program-anywhere: program not found: not found
true
[through cat] exit status 0
1000000 700000 exit status 0
[1--]
[/]
true
killed by SIGTERM None Some(SIGTERM)
None
killed by SIGKILL
true `sleep 5`: no end after 200ms: timed out
Some(exit status 0)
[1 a, 2 b] exit status 0
true
[to a file]
[through a pipe]
fd true in the child: closed
[y] []
[a b|c|]
";
