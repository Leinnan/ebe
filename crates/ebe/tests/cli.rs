//! End-to-end tests of the `ebe` binary: project creation, the daemon lifecycle, the
//! command-line clients and a scripted language-server session.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const EBE: &str = env!("CARGO_BIN_EXE_ebe");

struct Project {
    root: PathBuf,
}

impl Project {
    fn new(name: &str) -> Project {
        let base = std::env::temp_dir().join(format!("ebe-cli-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let out = Command::new(EBE).args(["new", "demo"]).current_dir(&base).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        Project { root: dunce::canonicalize(base.join("demo")).unwrap() }
    }

    fn ebe(&self, args: &[&str]) -> Output {
        Command::new(EBE)
            .args(args)
            .current_dir(&self.root)
            .env("EBE_DAEMON_IDLE_SECS", "600")
            .output()
            .unwrap()
    }

    /// `ebe` with `EBE_PROGRESS` set, which says how a build's progress is shown.
    fn ebe_showing(&self, progress: &str, args: &[&str]) -> Output {
        Command::new(EBE)
            .args(args)
            .current_dir(&self.root)
            .env("EBE_DAEMON_IDLE_SECS", "600")
            .env("EBE_PROGRESS", progress)
            .output()
            .unwrap()
    }

    fn write(&self, path: &str, text: &str) {
        let full = self.root.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        // Stage outside the project root and rename into place so a running `ebe watch`
        // never observes a truncated file mid-write.
        let staging = self.root.parent().unwrap().join(".write.tmp");
        std::fs::write(&staging, text).unwrap();
        std::fs::rename(&staging, &full).unwrap();
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = Command::new(EBE).args(["daemon", "stop"]).current_dir(&self.root).output();
        let _ = std::fs::remove_dir_all(self.root.parent().unwrap());
    }
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).to_string()
}

/// A `file://` address for a path, as an editor sends it: `file:///C:/x` on Windows.
fn file_uri(path: &std::path::Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if text.starts_with('/') { format!("file://{text}") } else { format!("file:///{text}") }
}

#[test]
fn new_run_check_fmt_and_daemon_lifecycle() {
    let p = Project::new("cli");
    assert!(stdout(&p.ebe(&["daemon", "status"])).contains("No daemon is running"));

    // the first command starts the daemon
    let out = p.ebe(&["run"]);
    assert_eq!(stdout(&out), "Hello, world!\n", "{}", stderr(&out));
    assert!(stdout(&p.ebe(&["daemon", "status"])).contains("serving"));
    // the cache belongs to this compiler build
    let builds: Vec<_> =
        std::fs::read_dir(p.root.join(".ebe/builds")).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(builds.len(), 1, "{builds:?}");
    assert!(builds[0].join("cache.redb").exists());

    // exit codes and arguments belong to the program
    p.write("src/main.ebe", "fn main() -> Result<(), str> {\n    Err(\"boom\")\n}\n");
    let out = p.ebe(&["run"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stderr(&out), "Error: boom\n");

    // diagnostics are rendered with source context
    p.write("src/main.ebe", "fn main() {\n    let x: i32 = true;\n}\n");
    let out = p.ebe(&["check"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("error: mismatched types: expected `i32`, found `bool`"), "{err}");
    assert!(err.replace('\\', "/").contains("--> src/main.ebe:2:18"), "{err}");
    assert!(err.contains("^^^^"), "{err}");
    assert!(!p.ebe(&["build"]).status.success());

    // formatting
    p.write("src/main.ebe", "fn main(){let x=1;println(\"{}\",x);}\n");
    let out = p.ebe(&["fmt", "--check"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stdout(&out).replace('\\', "/").contains("would reformat src/main.ebe"));
    assert!(stdout(&p.ebe(&["fmt"])).replace('\\', "/").contains("formatted src/main.ebe"));
    assert_eq!(
        std::fs::read_to_string(p.root.join("src/main.ebe")).unwrap(),
        "fn main() {\n    let x = 1;\n    println(\"{}\", x);\n}\n"
    );
    assert!(p.ebe(&["fmt", "--check"]).status.success());
    assert_eq!(stdout(&p.ebe(&["run"])), "1\n");

    // stopping and restarting keeps the cache
    assert!(stdout(&p.ebe(&["daemon", "stop"])).contains("Daemon stopped"));
    let deadline = Instant::now() + Duration::from_secs(5);
    while stdout(&p.ebe(&["daemon", "status"])).contains("serving") {
        assert!(Instant::now() < deadline, "daemon did not stop");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(stdout(&p.ebe(&["run"])), "1\n");
}

/// `ebe fmt` reaches in one run what a second run leaves alone, in a project and for files
/// outside one: blocks on one line inside each other used to open one level a run, so that
/// `ebe fmt --check` failed right after `ebe fmt`.
#[test]
fn fmt_is_done_after_one_run() {
    let p = Project::new("fmt-once");
    let nested = "fn main() {\n    for i in 0..3 { if i == 1 { continue; } }\n}\n";
    let opened = "fn main() {\n    for i in 0..3 {\n        if i == 1 {\n            continue;\n        }\n    }\n}\n";
    p.write("src/main.ebe", nested);
    assert!(stdout(&p.ebe(&["fmt"])).replace('\\', "/").contains("formatted src/main.ebe"));
    assert_eq!(std::fs::read_to_string(p.root.join("src/main.ebe")).unwrap(), opened);
    let out = p.ebe(&["fmt", "--check"]);
    assert!(out.status.success(), "{}", stdout(&out));

    // a file of no project, which is formatted without the daemon
    let alone = std::env::temp_dir().join(format!("ebe-cli-{}-fmt-alone", std::process::id()));
    let _ = std::fs::remove_dir_all(&alone);
    std::fs::create_dir_all(&alone).unwrap();
    std::fs::write(alone.join("loose.ebe"), nested).unwrap();
    let fmt = |args: &[&str]| {
        Command::new(EBE).arg("fmt").args(args).current_dir(&alone).output().unwrap()
    };
    assert_eq!(stdout(&fmt(&["loose.ebe"])), "formatted loose.ebe\n");
    assert_eq!(std::fs::read_to_string(alone.join("loose.ebe")).unwrap(), opened);
    assert!(fmt(&["--check", "loose.ebe"]).status.success());
    let _ = std::fs::remove_dir_all(&alone);
}

/// `--lto` and `--target-cpu` do nothing in a Cranelift build, and say so: the build used
/// to succeed as if they had been taken.
/// `ebe run --leaks` sets what a leak does to the program that it starts.
#[test]
fn run_chooses_what_a_leak_does() {
    let p = Project::new("leaks");
    p.write(
        "src/main.ebe",
        "fn lose() { forget(format(\"lost {}\", 1)); }\nfn main() { lose(); println(\"done\"); }\n",
    );
    for (args, status, reported) in [
        (&["run"][..], 0, true),
        (&["run", "--leaks", "warn"], 0, true),
        (&["run", "--leaks", "off"], 0, false),
        (&["run", "--leaks", "fail"], 1, true),
        (&["run", "--leaks", "strict"], 1, true),
        (&["run", "--release", "--leaks", "fail"], 1, false),
    ] {
        let out = p.ebe(args);
        assert_eq!(
            (stdout(&out).as_str(), out.status.code()),
            ("done\n", Some(status)),
            "{args:?}: {}",
            stderr(&out)
        );
        assert_eq!(
            stderr(&out).contains("still allocated"),
            reported,
            "{args:?}: {}",
            stderr(&out)
        );
    }
    // the flag wins over the variable, which holds without it
    let with = |args: &[&str]| {
        Command::new(EBE).args(args).current_dir(&p.root).env("EBE_LEAKS", "fail").output().unwrap()
    };
    assert_eq!(with(&["run"]).status.code(), Some(1));
    assert_eq!(with(&["run", "--leaks", "off"]).status.code(), Some(0));
    assert!(!p.ebe(&["run", "--leaks", "maybe"]).status.success());
}

/// `ebe run --heap` has the program report its live memory when it ends.
#[test]
fn run_reports_the_live_memory() {
    let p = Project::new("heap");
    p.write(
        "src/main.ebe",
        "use core::process;\nfn main() {\n    let kept: Vec<u64> = Vec::with_capacity(100);\n    println(\"{}\", kept.len());\n    \
         process::exit(0);\n}\n",
    );
    let out = p.ebe(&["run"]);
    assert!(!stderr(&out).contains("ebe: heap"), "{}", stderr(&out));
    let out = p.ebe(&["run", "--heap", "--leaks", "fail"]);
    assert_eq!((stdout(&out).as_str(), out.status.code()), ("0\n", Some(0)), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("ebe: heap when the program ended: 800 bytes in 1 block live"),
        "{}",
        stderr(&out)
    );
    assert!(stderr(&out).contains("main  src/main.ebe:3"), "{}", stderr(&out));
    let out = p.ebe(&["run", "--release", "--heap"]);
    assert!(stderr(&out).contains("ebe: no heap report: a release build"), "{}", stderr(&out));
}

#[test]
fn flags_of_the_llvm_backend_are_refused_without_it() {
    let p = Project::new("llvm-flags");
    for (args, flag) in [
        (&["build", "--lto"][..], "--lto"),
        (&["build", "--release", "--target-cpu", "generic"][..], "--target-cpu"),
        (&["run", "--target-cpu", "native"][..], "--target-cpu"),
        (&["test", "--lto"][..], "--lto"),
    ] {
        let out = p.ebe(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}: {}", stderr(&out));
        let expected = format!(
            "error: `{flag}` is for the LLVM backend, and this build is made with Cranelift: add `--backend llvm`"
        );
        assert!(stderr(&out).contains(&expected), "{args:?}: {}", stderr(&out));
    }
    assert!(!p.root.join(".ebe/build").exists(), "nothing was built");
    // a profile's `cpu` and `lto` are for its LLVM builds, and a Cranelift build of it is made
    p.write(
        "ebe.toml",
        "[package]\nname = \"llvm-flags\"\n\n[profile.release]\ncpu = \"native\"\nlto = true\n",
    );
    let out = p.ebe(&["build", "--release"]);
    assert!(out.status.success(), "{}", stderr(&out));
}

/// `ebe fmt` with `args`, given `input` on standard input.
fn fmt_stdin(p: &Project, args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(EBE)
        .arg("fmt")
        .args(args)
        .current_dir(&p.root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

/// `--check` holds for standard input as for a file: text that is not formatted fails and
/// is not written out. It used to be printed formatted, with success.
#[test]
fn fmt_checks_standard_input() {
    let p = Project::new("fmt-stdin");
    let out = fmt_stdin(&p, &["--stdin"], b"fn  main( ){}\n");
    assert_eq!((stdout(&out).as_str(), out.status.code()), ("fn main() {}\n", Some(0)));
    let out = fmt_stdin(&p, &["--stdin", "--check"], b"fn  main( ){}\n");
    assert_eq!(
        (stdout(&out).as_str(), out.status.code()),
        ("would reformat <stdin>\n", Some(1)),
        "{}",
        stderr(&out)
    );
    let out = fmt_stdin(&p, &["--check", "-"], b"fn  main( ){}\n");
    assert_eq!(out.status.code(), Some(1));
    let out = fmt_stdin(&p, &["--stdin", "--check"], b"fn main() {}\n");
    assert_eq!((stdout(&out).as_str(), out.status.code()), ("", Some(0)), "{}", stderr(&out));
    // what does not parse fails either way, with the line
    let out = fmt_stdin(&p, &["--stdin", "--check"], b"fn main( {\n");
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).starts_with("<stdin>:1: error:"), "{}", stderr(&out));
}

/// A file that starts with a byte order mark, as some editors on Windows write it, is read
/// as if the mark were not there. The build used to fail with "expected an item" at a first
/// line that looked right, the mark being invisible.
#[test]
fn a_byte_order_mark_is_no_part_of_the_source() {
    let p = Project::new("bom");
    let bom = "\u{feff}fn main() {\r\n    println(\"bom\");\r\n}\r\n";
    p.write("src/main.ebe", bom);
    let out = p.ebe(&["run"]);
    assert_eq!(stdout(&out), "bom\n", "{}", stderr(&out));
    let out = p.ebe(&["check"]);
    assert!(out.status.success(), "{}", stderr(&out));
    // an error on the first line is where an editor shows it, the mark not counted
    p.write("src/main.ebe", "\u{feff}fn main() { let x: i32 = true; }\n");
    let err = stderr(&p.ebe(&["check"]));
    assert!(err.replace('\\', "/").contains("--> src/main.ebe:1:26"), "{err}");

    // the formatter takes such a file, and writes it without the mark
    p.write("src/main.ebe", bom);
    let out = p.ebe(&["fmt", "--check"]);
    assert_eq!(out.status.code(), Some(1), "{}{}", stdout(&out), stderr(&out));
    assert!(p.ebe(&["fmt"]).status.success());
    assert_eq!(
        std::fs::read_to_string(p.root.join("src/main.ebe")).unwrap(),
        bom.trim_start_matches('\u{feff}')
    );
    assert!(p.ebe(&["fmt", "--check"]).status.success());
    let out = fmt_stdin(&p, &["--stdin"], "\u{feff}fn main(){}\n".as_bytes());
    assert_eq!(
        (stdout(&out).as_str(), out.status.code()),
        ("fn main() {}\n", Some(0)),
        "{}",
        stderr(&out)
    );
}

#[test]
fn selects_backend_and_profile_per_daemon_request() {
    let p = Project::new("backends");
    p.write("src/main.ebe", r#"fn main(args: Vec<String>) { println("{}", args[1]); }"#);
    let default = p.ebe(&["run", "--", "--release"]);
    assert!(default.status.success(), "{}", stderr(&default));
    assert_eq!(stdout(&default), "--release\n");
    assert!(p.root.join(format!(".ebe/build/demo{}", std::env::consts::EXE_SUFFIX)).is_file());

    let release = p.ebe(&["build", "--release"]);
    assert!(release.status.success(), "{}", stderr(&release));
    assert!(
        stdout(&release).replace('\\', "/").contains(".ebe/build-variants/release/cranelift/demo")
    );

    let llvm = p.ebe(&["run", "--release", "--backend", "llvm", "--", "--backend"]);
    if cfg!(feature = "llvm") {
        assert!(llvm.status.success(), "{}", stderr(&llvm));
        assert_eq!(stdout(&llvm), "--backend\n");
        assert!(
            p.root
                .join(format!(
                    ".ebe/build-variants/release/llvm/demo{}",
                    std::env::consts::EXE_SUFFIX
                ))
                .is_file()
        );
    } else {
        assert!(!llvm.status.success());
        assert!(stderr(&llvm).contains("--features llvm"), "{}", stderr(&llvm));
    }

    let default = p.ebe(&["run", "plain", "--backend"]);
    assert!(default.status.success(), "{}", stderr(&default));
    assert_eq!(stdout(&default), "plain\n");

    // `--profile release` is `--release`; a profile of the project's own builds apart
    let release = p.ebe(&["build", "--profile", "release"]);
    assert!(release.status.success(), "{}", stderr(&release));
    assert!(
        stdout(&release).replace('\\', "/").contains(".ebe/build-variants/release/cranelift/demo")
    );
    let both = p.ebe(&["build", "--profile", "release", "--release"]);
    assert!(
        !both.status.success() && stderr(&both).contains("cannot be used with"),
        "{}",
        stderr(&both)
    );
    let unknown = p.ebe(&["build", "--profile", "fast"]);
    assert!(!unknown.status.success());
    assert!(stderr(&unknown).contains("there is no profile `fast`"), "{}", stderr(&unknown));
    let manifest = std::fs::read_to_string(p.root.join("ebe.toml")).unwrap();
    p.write(
        "ebe.toml",
        &format!("{manifest}\n[profile.fast]\ninherits = \"dev\"\nopt = \"speed\"\n"),
    );
    let fast = p.ebe(&["run", "--profile", "fast", "--", "quick"]);
    assert!(fast.status.success(), "{}", stderr(&fast));
    assert_eq!(stdout(&fast), "quick\n");
    assert!(
        p.root
            .join(format!(
                ".ebe/build-variants/fast/cranelift/demo{}",
                std::env::consts::EXE_SUFFIX
            ))
            .is_file()
    );
    let tests = p.ebe(&["test", "--profile", "fast"]);
    assert!(tests.status.success(), "{}{}", stdout(&tests), stderr(&tests));
}

#[test]
fn test_coverage_reports_the_lines_the_tests_ran() {
    let p = Project::new("coverage");
    p.write(
        "src/main.ebe",
        "fn sign(n: i32) -> i32 {\n    if n < 0 {\n        -1\n    } else {\n        1\n    }\n}\n\nfn main() {\n    println(\"{}\", sign(2));\n}\n",
    );
    p.write("src/main_test.ebe", "#[test]\nfn positive() {\n    assert_eq(sign(5), 1);\n}\n");
    let out = p.ebe(&["test", "--coverage"]);
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    let text = stdout(&out);
    // `-1` and `main` never run; the test file is not counted
    assert!(text.contains("src/main.ebe"), "{text}");
    assert!(text.contains("  3, 10\n"), "{text}");
    assert!(!text.contains("main_test.ebe"), "{text}");
    assert!(text.contains("wrote .ebe/coverage/lcov.info"), "{text}");
    let lcov = std::fs::read_to_string(p.root.join(".ebe/coverage/lcov.info")).unwrap();
    assert!(
        lcov.contains("DA:3,0\n") && lcov.contains("DA:5,1\n") && lcov.contains("FNDA:1,sign\n"),
        "{lcov}"
    );

    // the lines are those with code of their own: every statement and tail expression,
    // and no line that only closes a block or starts a function
    p.write(
        "src/main.ebe",
        "pub fn add(a: i32, b: i32) -> i32 {\n    if a > 1000 {\n        return a - b;\n    }\n    a + b\n}\n\n\
         pub fn never_called(x: i32) -> i32 {\n    let y = x * 2;\n    y + 1\n}\n\n\
         pub fn branchy(x: i32) -> str {\n    if x > 0 {\n        \"pos\"\n    } else if x < 0 {\n        \"neg\"\n    } else {\n        \"zero\"\n    }\n}\n\n\
         fn main() {}\n",
    );
    p.write("src/main_test.ebe", "#[test]\nfn runs() {\n    assert_eq(add(1, 2), 3);\n    assert_eq(branchy(1), \"pos\");\n}\n");
    let out = p.ebe(&["test", "--coverage"]);
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    let lcov = std::fs::read_to_string(p.root.join(".ebe/coverage/lcov.info")).unwrap();
    let lines: Vec<&str> = lcov.lines().filter_map(|line| line.strip_prefix("DA:")).collect();
    // (`main` is all on line 23, body included)
    assert_eq!(
        lines,
        ["2,1", "3,0", "5,1", "9,0", "10,0", "14,1", "15,1", "16,0", "17,0", "19,0", "23,0"],
        "{lcov}"
    );

    // a run without it builds apart and writes no table
    let plain = p.ebe(&["test"]);
    assert!(plain.status.success(), "{}", stderr(&plain));
    assert!(!stdout(&plain).contains("lcov.info"), "{}", stdout(&plain));
    let both = p.ebe(&["test", "--coverage", "--doc"]);
    assert!(
        !both.status.success() && stderr(&both).contains("cannot be used with"),
        "{}",
        stderr(&both)
    );
}

/// LLVM code generation reads no memory it has freed. Guard Malloc makes every freed page
/// unreadable, so a read after a free stops the build at once instead of now and then.
/// `--no-default-features` uses a configured daemon, where the variable reaches the compiler.
/// Guard Malloc spends pages on every allocation, more than the memory of the Intel Macs of CI
/// has, whose daemon then cannot start; Apple silicon is where it is run.
#[cfg(all(feature = "llvm", target_os = "macos", target_arch = "aarch64"))]
#[test]
fn llvm_builds_read_no_freed_memory() {
    let guard = "/usr/lib/libgmalloc.dylib";
    if !Path::new(guard).is_file() {
        return;
    }
    let p = Project::new("freed");
    for profile in [&["--backend", "llvm"][..], &["--backend", "llvm", "--release"]] {
        let out = Command::new(EBE)
            .arg("build")
            .args(profile)
            .arg("--no-default-features")
            .current_dir(&p.root)
            .env("DYLD_INSERT_LIBRARIES", guard)
            .output()
            .unwrap();
        assert!(out.status.success(), "{profile:?}: {:?}\n{}", out.status, stderr(&out));
    }
}

#[test]
fn idle_daemon_exits() {
    let p = Project::new("idle");
    let out = Command::new(EBE)
        .arg("check")
        .current_dir(&p.root)
        .env("EBE_DAEMON_IDLE_SECS", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    // Status requests count as activity, so wait without talking to the daemon.
    std::thread::sleep(Duration::from_millis(3500));
    assert!(stdout(&p.ebe(&["daemon", "status"])).contains("No daemon is running"));
}

/// Where the output is not a terminal a build says nothing of how far it is, unless it is
/// asked for the lines of a log: then where the build ended is always among them.
#[test]
fn a_build_says_how_far_it_is_when_asked() {
    let p = Project::new("progress");
    p.write("ebe.toml", "[package]\nname = \"demo\"\n\n[native]\nsources = [\"native/one.c\"]\n");
    p.write("native/one.c", "int one(void) { return 1; }\n");
    p.write("src/main.ebe", "extern \"C\" {\n    fn one() -> i32;\n}\n\nfn main() {\n    println(\"{}\", unchecked { one() });\n}\n");
    let out = p.ebe_showing("plain", &["build"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stderr(&out).contains("ebe: linking demo\n"), "{}", stderr(&out));
    assert!(stdout(&out).replace('\\', "/").contains("Built .ebe/build/demo"), "{}", stdout(&out));
    // nothing is left to do: there is no stage to speak of
    let out = p.ebe_showing("plain", &["build"]);
    assert_eq!(stderr(&out), "");

    // a change is built again; without being asked the build is as quiet as it was
    p.write("src/main.ebe", "extern \"C\" {\n    fn one() -> i32;\n}\n\nfn main() {\n    println(\"{}\", 1 + unchecked { one() });\n}\n");
    let out = p.ebe(&["run"]);
    assert_eq!(stdout(&out), "2\n", "{}", stderr(&out));
    assert_eq!(stderr(&out), "");
    p.write("src/main.ebe", "extern \"C\" {\n    fn one() -> i32;\n}\n\nfn main() {\n    println(\"{}\", 2 + unchecked { one() });\n}\n");
    let out = p.ebe_showing("never", &["run"]);
    assert_eq!(stdout(&out), "3\n", "{}", stderr(&out));
    assert_eq!(stderr(&out), "");
}

#[test]
fn dependencies_and_native_code() {
    let p = Project::new("deps");
    let manifest =
        "[package]\nname = \"demo\"\n\n[dependencies]\nfast = { path = \"deps/fast\" }\n";
    p.write("ebe.toml", manifest);
    p.write(
        "deps/fast/ebe.toml",
        "[package]\nname = \"fast\"\n\n[native]\nsources = [\"native/fast.c\"]\n",
    );
    p.write("deps/fast/native/fast.c", "typedef struct { float x, y; } V2;\nfloat fast_dot(V2 a, V2 b) { return a.x * b.x + a.y * b.y; }\n");
    p.write(
        "deps/fast/src/fast.ebe",
        "#[copy]\npub struct V2 { pub x: f32, pub y: f32 }\n\nextern \"C\" {\n    fn fast_dot(a: V2, b: V2) -> f32;\n}\n\npub fn dot(a: V2, b: V2) -> f32 {\n    unchecked { fast_dot(a, b) }\n}\n",
    );
    let main = "use fast;\nuse fast::V2;\n\nfn main() {\n    println(\"{}\", fast::dot(V2 { x: 1.0, y: 2.0 }, V2 { x: 3.0, y: 4.0 }));\n}\n";
    p.write("src/main.ebe", main);

    // The first build compiles the dependency and reports the native and link details.
    let out = Command::new(EBE)
        .args(["run", "--timings"])
        .current_dir(&p.root)
        .env("EBE_TIMING_DETAILS", "1")
        .output()
        .unwrap();
    assert_eq!(stdout(&out), "11.0\n", "{}", stderr(&out));
    let err = stderr(&out);
    for label in [
        "compiled native library `fast` (1 file)",
        "native compilers",
        "native archives",
        "link inputs",
        "platform linker",
    ] {
        assert!(err.contains(label), "{err}");
    }

    // Turning off detail reuses the same daemon and build.
    let daemon = stdout(&p.ebe(&["daemon", "status"]));
    let out = p.ebe(&["run"]);
    assert_eq!(stdout(&out), "11.0\n");
    assert_eq!(stderr(&out), "");
    assert_eq!(stdout(&p.ebe(&["daemon", "status"])), daemon);

    // formatting leaves the dependency alone
    p.write("deps/fast/src/extra.ebe", "pub fn untidy( ){}\n");
    assert!(p.ebe(&["fmt", "--check"]).status.success());

    // a broken manifest is reported against the manifest, by the running daemon
    p.write("ebe.toml", &manifest.replace("deps/fast", "deps/slow"));
    let out = p.ebe(&["build"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(
        err.contains("error: dependency `fast`: directory `deps/slow` does not exist"),
        "{err}"
    );
    assert!(err.contains("--> ebe.toml:5:1"), "{err}");
    p.write("ebe.toml", manifest);
    assert!(p.ebe(&["check"]).status.success());

    // the language server jumps into the dependency's own files
    let uri = file_uri(&p.root.join("src").join("main.ebe"));
    let mut lsp = Lsp::start(&p.root);
    lsp.request(
        "initialize",
        json!({"processId": null, "rootUri": file_uri(&p.root), "capabilities": {}}),
    );
    lsp.notify("initialized", json!({}));
    lsp.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": main}}),
    );
    let def = lsp.request(
        "textDocument/definition",
        json!({"textDocument": {"uri": uri}, "position": {"line": 4, "character": 25}}),
    );
    assert!(def["uri"].as_str().unwrap().ends_with("/deps/fast/src/fast.ebe"), "{def}");
    assert_eq!(def["range"]["start"], json!({"line": 7, "character": 7}));
    lsp.request("shutdown", Value::Null);
    lsp.notify("exit", Value::Null);
    drop(lsp.stdin);
    assert!(lsp.child.wait().unwrap().success());
}

// --- language server ------------------------------------------------------------------------

struct Lsp {
    child: Child,
    stdin: ChildStdin,
    incoming: Receiver<Value>,
    backlog: Vec<Value>,
    next_id: i64,
}

impl Lsp {
    fn start(root: &Path) -> Lsp {
        let mut child = Command::new(EBE)
            .arg("lsp")
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        let (tx, incoming) = channel();
        std::thread::spawn(move || {
            loop {
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let line = line.trim();
                    if line.is_empty() {
                        break;
                    }
                    if let Some(v) = line.strip_prefix("Content-Length:") {
                        length = v.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0u8; length];
                if reader.read_exact(&mut body).is_err() {
                    return;
                }
                if tx.send(serde_json::from_slice(&body).unwrap()).is_err() {
                    return;
                }
            }
        });
        Lsp { child, stdin, incoming, backlog: Vec::new(), next_id: 0 }
    }

    fn send(&mut self, message: Value) {
        let body = message.to_string();
        write!(self.stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        self.stdin.flush().unwrap();
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let message = self.incoming.recv_timeout(Duration::from_secs(30)).expect("lsp reply");
            if message.get("id") == Some(&json!(id)) && message.get("method").is_none() {
                return message["result"].clone();
            }
            self.backlog.push(message);
        }
    }

    /// Wait for a `publishDiagnostics` notification matching the predicate.
    fn diagnostics(&mut self, uri: &str, accept: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let found = self.backlog.iter().position(|m| {
                m["method"] == "textDocument/publishDiagnostics"
                    && m["params"]["uri"] == uri
                    && accept(&m["params"]["diagnostics"])
            });
            if let Some(i) = found {
                return self.backlog.remove(i)["params"]["diagnostics"].clone();
            }
            assert!(Instant::now() < deadline, "timed out waiting for diagnostics");
            if let Ok(m) = self.incoming.recv_timeout(Duration::from_millis(100)) {
                self.backlog.push(m);
            }
        }
    }
}

const SOURCE: &str = "\
struct Point { x: i32, y: i32 }

fn dist(p: &Point) -> i32 {
    p.x + p.y
}

fn main() {
    let p = Point { x: 1, y: 2 };
    let n: bool = dist(&p);
    let v: Vec<i32> = Vec::new();
    println(\"{}\", v.len());
}
";

#[test]
fn features_turn_code_on_and_off() {
    let p = Project::new("features");
    p.write(
        "ebe.toml",
        "[package]\nname = \"demo\"\n\n[dependencies]\nlib = { path = \"lib\", default-features = false }\n\n\
         [features]\ndefault = [\"fast\"]\nfast = []\neditor = [\"fast\", \"lib/extra\"]\n",
    );
    p.write(
        "lib/ebe.toml",
        "[package]\nname = \"lib\"\n\n[features]\ndefault = [\"extra\"]\nextra = []\n",
    );
    p.write(
        "lib/src/lib.ebe",
        "/// Whether `extra` is on.\n#[cfg(feature = \"extra\")]\npub fn extra() -> bool {\n    true\n}\n\n\
         /// Whether `extra` is on.\n#[cfg(not(feature = \"extra\"))]\npub fn extra() -> bool {\n    false\n}\n",
    );
    p.write(
        "src/main.ebe",
        "use lib;\n\nstruct Panel {\n    #[cfg(feature = \"editor\")]\n    width: i32,\n    height: i32,\n}\n\n\
         #[cfg(all(feature = \"fast\", not(feature = \"editor\")))]\nfn mode() -> str {\n    \"fast\"\n}\n\n\
         #[cfg(feature = \"editor\")]\nfn mode() -> str {\n    \"editor\"\n}\n\n\
         #[cfg(not(any(feature = \"fast\", feature = \"editor\")))]\nfn mode() -> str {\n    \"slow\"\n}\n\n\
         fn main() {\n    println(\"{} {} {} {}\", mode(), lib::extra(), size_of::<Panel>(), debug_assertions());\n}\n",
    );
    let run = |args: &[&str]| {
        let out = p.ebe(args);
        assert!(out.status.success(), "{args:?}: {}{}", stdout(&out), stderr(&out));
        stdout(&out).lines().last().unwrap_or_default().to_string()
    };
    assert_eq!(run(&["run"]), "fast false 4 true");
    assert_eq!(run(&["run", "--features", "editor"]), "editor true 8 true");
    assert_eq!(run(&["run", "--no-default-features"]), "slow false 4 true");
    assert_eq!(
        run(&["run", "--no-default-features", "--features", "lib/extra"]),
        "slow true 4 true"
    );
    assert_eq!(run(&["run", "--release"]), "fast false 4 false");
    // the daemon's defaults follow the manifest
    p.write(
        "ebe.toml",
        "[package]\nname = \"demo\"\n\n[dependencies]\nlib = { path = \"lib\" }\n\n\
         [features]\ndefault = [\"editor\"]\nfast = []\neditor = [\"fast\"]\n",
    );
    assert_eq!(run(&["run"]), "editor true 8 true");
    let out = p.ebe(&["run", "--features", "nope"]);
    assert!(!out.status.success());
    assert!(
        stdout(&out).contains("the project has no feature `nope`")
            || stderr(&out).contains("no feature `nope`"),
        "{}{}",
        stdout(&out),
        stderr(&out)
    );
}

/// A feature adds `-D` definitions to its own package's C sources, and only while it is on.
/// The Ebe side of the same feature sees the same choice.
#[test]
fn features_define_symbols_for_a_packages_c_sources() {
    let p = Project::new("native-features");
    p.write(
        "ebe.toml",
        "[package]\nname = \"demo\"\n\n[dependencies]\nlib = { path = \"lib\", default-features = false }\n",
    );
    p.write(
        "lib/ebe.toml",
        "[package]\nname = \"lib\"\n\n[features]\ndefault = [\"a\"]\na = []\nb = []\n\n\
         [native]\nsources = [\"native/calc.c\"]\n\n\
         [native.feature_defines]\na = [\"A=1\"]\nb = [\"B=2\"]\n\
          [native.feature_defines_off]\na = [\"A_OFF=1\"]\n",
    );
    p.write(
        "lib/native/calc.c",
        "#if defined(A) && defined(B)\nint calc_value(void) { return 3; }\n\
         #elif defined(A)\nint calc_value(void) { return 1; }\n\
         #elif defined(B)\nint calc_value(void) { return 2; }\n\
         #elif defined(A_OFF)\nint calc_value(void) { return 4; }\n\
          #else\nint calc_value(void) { return 0; }\n#endif\n",
    );
    p.write(
        "lib/src/lib.ebe",
        "extern \"C\" {\n    fn calc_value() -> i32;\n}\n\n\
         /// Whether feature `a` is on in Ebe.\n#[cfg(feature = \"a\")]\npub fn from_ebe() -> i32 { 1 }\n\n\
         /// Whether feature `a` is on in Ebe.\n#[cfg(not(feature = \"a\"))]\npub fn from_ebe() -> i32 { 0 }\n\n\
         /// What the C library was compiled with.\npub fn value() -> i32 { unchecked { calc_value() } }\n",
    );
    p.write(
        "src/main.ebe",
        "use lib;\n\nfn main() {\n    println(\"{} {}\", lib::value(), lib::from_ebe());\n}\n",
    );
    let run = |args: &[&str]| {
        let out = p.ebe(args);
        assert!(out.status.success(), "{args:?}: {}{}", stdout(&out), stderr(&out));
        stdout(&out).lines().last().unwrap_or_default().to_string()
    };
    // `default-features = false` leaves both features off: `a`'s off define is in effect
    assert_eq!(run(&["run"]), "4 0");
    assert_eq!(run(&["run", "--features", "lib/a"]), "1 1");
    assert_eq!(run(&["run", "--features", "lib/a,lib/b"]), "3 1");
    assert_eq!(run(&["run", "--features", "lib/b"]), "2 0");
    // Switching back reuses the archive the first selection compiled
    let again = p.ebe(&["run", "--features", "lib/a"]);
    assert!(stdout(&again).lines().last() == Some("1 1"));
    assert!(!stderr(&again).contains("compiled native library"), "{}", stderr(&again));
    // A dependency that does take its defaults gets `a`, both in C and in Ebe
    p.write("ebe.toml", "[package]\nname = \"demo\"\n\n[dependencies]\nlib = { path = \"lib\" }\n");
    assert_eq!(run(&["run"]), "1 1");
}

/// An optional dependency is part of a build only when a feature that is on names it, with
/// `dep:name` or with one of its features.
#[test]
fn an_optional_dependency_joins_the_build_with_a_feature() {
    let p = Project::new("optional");
    p.write(
        "ebe.toml",
        "[package]\nname = \"demo\"\n\n[dependencies]\nextra = { path = \"extra\", optional = true }\n\n\
         [features]\nwith_extra = [\"dep:extra\"]\nloud = [\"extra/loud\"]\n",
    );
    p.write("extra/ebe.toml", "[package]\nname = \"extra\"\n\n[dependencies]\ninner = { path = \"../inner\" }\n\n[features]\nloud = []\n");
    p.write(
        "extra/src/lib.ebe",
        "use inner;\n\n/// What the package says.\n#[cfg(feature = \"loud\")]\npub fn say() -> str {\n    inner::word().to_uppercase_static()\n}\n\n\
         /// What the package says.\n#[cfg(not(feature = \"loud\"))]\npub fn say() -> str {\n    inner::word()\n}\n",
    );
    p.write("inner/ebe.toml", "[package]\nname = \"inner\"\n");
    p.write("inner/src/lib.ebe", "/// A word.\npub fn word() -> str {\n    \"extra\"\n}\n");
    p.write(
        "src/main.ebe",
        "#[cfg(any(feature = \"with_extra\", feature = \"loud\"))]\nuse extra;\n\n\
         #[cfg(any(feature = \"with_extra\", feature = \"loud\"))]\nfn said() -> str {\n    extra::say()\n}\n\n\
         #[cfg(not(any(feature = \"with_extra\", feature = \"loud\")))]\nfn said() -> str {\n    \"plain\"\n}\n\n\
         fn main() {\n    println(\"{}\", said());\n}\n",
    );
    let run = |args: &[&str]| {
        let out = p.ebe(args);
        (out.status.success(), format!("{}{}", stdout(&out), stderr(&out)))
    };
    // `to_uppercase_static` does not exist: the loud half is checked only when it is on
    let (ok, text) = run(&["run"]);
    assert!(ok && text.lines().last() == Some("plain"), "{text}");
    let (ok, text) = run(&["run", "--features", "with_extra"]);
    assert!(ok && text.lines().last() == Some("extra"), "{text}");
    let (ok, text) = run(&["run", "--features", "loud"]);
    assert!(!ok && text.contains("to_uppercase_static"), "{text}");
    let (ok, text) = run(&["run", "--features", "extra/loud"]);
    assert!(!ok && text.contains("to_uppercase_static"), "{text}");

    // without the feature the dependency is no name to import
    p.write("src/main.ebe", "use extra;\n\nfn main() {\n    println(\"{}\", extra::say());\n}\n");
    let (ok, text) = run(&["run"]);
    assert!(!ok && text.contains("extra"), "{text}");
    let (ok, text) = run(&["run", "--features", "with_extra"]);
    assert!(ok && text.lines().last() == Some("extra"), "{text}");

    // `dep:` names an optional dependency, and nothing else
    p.write(
        "ebe.toml",
        "[package]\nname = \"demo\"\n\n[dependencies]\nextra = { path = \"extra\" }\n\n[features]\nwith_extra = [\"dep:extra\", \"dep:nothing\"]\n",
    );
    let (ok, text) = run(&["run"]);
    assert!(!ok, "{text}");
    assert!(text.contains("the dependency `extra` is not `optional`"), "{text}");
    assert!(text.contains("`nothing` is not a dependency of this package"), "{text}");
}

/// `ebe test` builds the tests with the features asked for, not the daemon's defaults, and
/// goes back to the defaults after.
#[test]
fn tests_are_built_with_the_features_asked_for() {
    let p = Project::new("test-features");
    p.write(
        "ebe.toml",
        "[package]\nname = \"demo\"\n\n[features]\ndefault = [\"fast\"]\nfast = []\neditor = []\n",
    );
    p.write(
        "src/main.ebe",
        "#[cfg(feature = \"editor\")]\nfn mode() -> str {\n    \"editor\"\n}\n\n\
         #[cfg(not(feature = \"editor\"))]\nfn mode() -> str {\n    \"game\"\n}\n\n\
         fn main() {\n    println(\"{}\", mode());\n}\n",
    );
    p.write(
        "src/main_test.ebe",
        "#[cfg(feature = \"editor\")]\n#[test]\nfn editor_only() {\n    assert_eq(mode(), \"editor\");\n}\n\n\
         #[cfg(feature = \"fast\")]\n#[test]\nfn fast_only() {\n    assert(mode().len() > 0);\n}\n\n\
         #[test]\nfn always() {\n    assert(mode().len() > 0);\n}\n",
    );
    let tests = |args: &[&str]| {
        let out = p.ebe(args);
        let text = format!("{}{}", stdout(&out), stderr(&out));
        assert!(out.status.success(), "{args:?}: {text}");
        let mut names: Vec<String> = text
            .lines()
            .filter_map(|l| l.strip_prefix("test ")?.strip_suffix(" ... ok"))
            .map(|n| n.rsplit("::").next().unwrap_or_default().to_string())
            .collect();
        names.sort();
        names.join(" ")
    };
    assert_eq!(tests(&["test"]), "always fast_only");
    assert_eq!(tests(&["test", "--features", "editor"]), "always editor_only fast_only");
    assert_eq!(tests(&["test", "--no-default-features"]), "always");
    assert_eq!(
        tests(&["test", "--no-default-features", "--features", "editor"]),
        "always editor_only"
    );
    assert_eq!(tests(&["test"]), "always fast_only");
    let out = p.ebe(&["test", "--features", "nope"]);
    assert!(!out.status.success());
    assert!(format!("{}{}", stdout(&out), stderr(&out)).contains("no feature `nope`"));
}

#[test]
fn language_server_session() {
    let p = Project::new("lsp");
    let uri = file_uri(&p.root.join("src").join("main.ebe"));
    let mut lsp = Lsp::start(&p.root);
    let init = lsp.request(
        "initialize",
        json!({"processId": null, "rootUri": file_uri(&p.root), "capabilities": {}}),
    );
    let caps = &init["capabilities"];
    assert_eq!(caps["hoverProvider"], true);
    assert_eq!(caps["definitionProvider"], true);
    assert_eq!(caps["documentFormattingProvider"], true);
    assert_eq!(caps["positionEncoding"], "utf-16");
    assert!(caps["semanticTokensProvider"]["legend"]["tokenTypes"].as_array().unwrap().len() > 10);
    lsp.notify("initialized", json!({}));

    // an unsaved buffer with a type error
    lsp.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": SOURCE}}),
    );
    let diags = lsp.diagnostics(&uri, |d| !d.as_array().unwrap().is_empty());
    assert_eq!(diags[0]["message"], "mismatched types: expected `bool`, found `i32`");
    assert_eq!(diags[0]["range"]["start"], json!({"line": 8, "character": 18}));

    // the command line keeps compiling what is on disk while the editor has unsaved changes
    let out = p.ebe(&["run"]);
    assert_eq!(stdout(&out), "Hello, world!\n", "{}", stderr(&out));

    let at = |line: u32, character: u32| json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}});
    let hover = lsp.request("textDocument/hover", at(8, 19));
    assert_eq!(hover["contents"]["value"], "```ebe\nfn dist(p: &Point) -> i32\n```");
    let hover = lsp.request("textDocument/hover", at(8, 25));
    assert_eq!(hover["contents"]["value"], "```ebe\nlet p: Point  // size 8, align 4\n```");
    let hover = lsp.request("textDocument/hover", at(3, 6));
    assert_eq!(hover["contents"]["value"], "```ebe\nx: i32  // offset 0, size 4, align 4\n```");

    let def = lsp.request("textDocument/definition", at(8, 19));
    assert_eq!(def["uri"], uri);
    assert_eq!(def["range"]["start"], json!({"line": 2, "character": 3}));
    let def = lsp.request("textDocument/definition", at(9, 27));
    let core_file = def["uri"].as_str().unwrap();
    assert!(core_file.contains("/.ebe/builds/") && core_file.ends_with("/core/vec.ebe"), "{def}");

    let tokens =
        lsp.request("textDocument/semanticTokens/full", json!({"textDocument": {"uri": uri}}));
    let data = tokens["data"].as_array().unwrap();
    assert_eq!(data.len() % 5, 0);
    // `struct` keyword, then `Point` as a struct declaration
    assert_eq!(&data[..10], json!([0, 0, 6, 0, 0, 0, 7, 5, 6, 1]).as_array().unwrap().as_slice());

    // formatting returns one edit replacing the document
    let messy = SOURCE.replace("let p = Point { x: 1, y: 2 };", "let   p=Point{x:1,y:2};");
    lsp.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{"text": messy}]}),
    );
    let edits = lsp.request(
        "textDocument/formatting",
        json!({"textDocument": {"uri": uri}, "options": {"tabSize": 4, "insertSpaces": true}}),
    );
    assert_eq!(edits[0]["newText"], SOURCE);

    // fixing the error clears the diagnostics
    // (`_n`: an unused variable would leave a warning behind)
    let fixed = SOURCE.replace("let n: bool", "let _n: i32");
    lsp.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 3}, "contentChanges": [{"text": fixed}]}),
    );
    lsp.diagnostics(&uri, |d| d.as_array().unwrap().is_empty());

    // The server process must exit after shutdown + exit even while the editor keeps its end
    // of the pipe open (Zed waits for exactly that when it quits).
    lsp.send(json!({"jsonrpc": "2.0", "id": 9000, "method": "shutdown"}));
    lsp.send(json!({"jsonrpc": "2.0", "method": "exit"}));
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(status) = lsp.child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "`ebe lsp` did not exit after shutdown/exit");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success());
}

/// What only shows when a generic function meets its types is found by `ebe check`, with
/// the call that asks for it, and by a build, which says the same.
#[test]
fn check_finds_what_cannot_be_instantiated() {
    let p = Project::new("instances");
    p.write(
        "src/main.ebe",
        "struct Handle { fd: i32 }\nimpl Drop for Handle { fn drop(&mut self) {} }\n\n\
         fn dup<T>(t: &T) -> T { t.clone() }\nfn dup_twice<T>(t: &T) -> (T, T) { (dup(t), dup(t)) }\n\n\
         fn main() {\n    let h = Handle { fd: 3 };\n    let pair = dup_twice(&h);\n    println(\"{}\", pair.0.fd);\n}\n",
    );
    for command in ["check", "build"] {
        let out = p.ebe(&[command]);
        assert_eq!(out.status.code(), Some(1), "{command}");
        let err = stderr(&out).replace('\\', "/");
        assert!(err.contains("error: cannot clone a value of type `Handle`: `Handle` has a destructor and no `impl Clone`\n"), "{err}");
        assert!(
            err.contains("  `dup_twice<Handle>` needs `dup<Handle>` at src/main.ebe:5\n"),
            "{err}"
        );
        assert!(err.contains("--> src/main.ebe:9:16"), "{err}");
        assert!(err.contains("error: build failed with 1 error"), "{err}");
    }
    let out = p.ebe(&["check", "--format", "json"]);
    let lines: Vec<Value> =
        stdout(&out).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines[0]["file"], "src/main.ebe");
    assert_eq!(lines[0]["span"]["line"].as_u64(), Some(9));
    assert_eq!(lines[1]["errors"], 1);
    p.write(
        "src/main.ebe",
        "fn dup<T>(t: &T) -> T { t.clone() }\n\nfn main() {\n    println(\"{}\", dup(&1));\n}\n",
    );
    assert!(p.ebe(&["check"]).status.success());
    assert_eq!(stdout(&p.ebe(&["run"])), "1\n");
    let _ = p.ebe(&["daemon", "stop"]);
}

#[test]
fn check_and_build_report_json() {
    let p = Project::new("json");
    p.write("src/main.ebe", "fn main() {\n    let x = 1;\n    x = 2;\n}\n");
    let out = p.ebe(&["check", "--format", "json"]);
    assert!(!out.status.success());
    let lines: Vec<Value> =
        stdout(&out).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0]["type"], "diagnostic");
    assert_eq!(lines[0]["code"], "not-mut");
    assert_eq!(lines[0]["file"], "src/main.ebe");
    assert_eq!(
        (lines[0]["span"]["line"].as_u64(), lines[0]["span"]["column"].as_u64()),
        (Some(3), Some(5))
    );
    assert_eq!(lines[1], json!({ "type": "result", "errors": 1, "warnings": 0, "output": null }));
    p.write("src/main.ebe", "fn main() {\n    let unused = 1;\n}\n");
    let out = p.ebe(&["build", "--message-format", "json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let lines: Vec<Value> =
        stdout(&out).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines[0]["code"], "unused-variable");
    assert_eq!(lines[1]["warnings"], 1);
    assert!(lines[1]["output"].as_str().is_some_and(|o| o.contains("json")), "{lines:?}");
}

#[test]
fn warnings_fail_a_command_when_they_are_denied() {
    let p = Project::new("denywarn");
    let main = "/// Adds.\n///\n/// ```\n/// let unread = 1;\n/// ```\nfn main() {\n    let unused = 1;\n}\n";
    p.write("src/main.ebe", main);
    let out = p.ebe(&["check"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("warning[unused-variable]: unused variable `unused`"),
        "{}",
        stderr(&out)
    );
    let out = p.ebe(&["check", "--deny-warnings"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("warning[unused-variable]: "), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("error: 1 warning, and `--deny-warnings` is set"),
        "{}",
        stderr(&out)
    );
    assert!(!stdout(&out).contains("No errors found"), "{}", stdout(&out));
    let out = p.ebe(&["check", "--deny-warnings", "--format", "json"]);
    assert_eq!(out.status.code(), Some(1));
    let line: Value = serde_json::from_str(stdout(&out).lines().next().unwrap()).unwrap();
    assert_eq!(
        (line["severity"].as_str(), line["code"].as_str()),
        (Some("warning"), Some("unused-variable"))
    );
    // the build goes through, and a second one that reuses it reports the warning again
    assert!(p.ebe(&["build"]).status.success());
    for _ in 0..2 {
        let out = p.ebe(&["build", "--deny-warnings"]);
        assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
        assert!(stdout(&out).contains("Built "), "{}", stdout(&out));
    }
    let out = p.ebe(&["test", "--deny-warnings"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert_eq!(stderr(&out).matches("`--deny-warnings` is set").count(), 1, "{}", stderr(&out));
    assert!(p.ebe(&["test"]).status.success());
    // `deny` takes effect in the running daemon, and on a build it could reuse
    p.write("ebe.toml", "[package]\nname = \"denywarn\"\n\n[lints]\nunused-variable = \"deny\"\n");
    for command in ["check", "build", "run"] {
        let out = p.ebe(&[command]);
        assert_eq!(out.status.code(), Some(1), "{command}: {}", stderr(&out));
        assert!(stderr(&out).contains("error[unused-variable]: "), "{command}: {}", stderr(&out));
    }
    // warnings in a doc example are dropped, denied or not
    let out = p.ebe(&["test"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(!stderr(&out).contains("unread"), "{}", stderr(&out));
    p.write("src/main.ebe", &main.replace("fn main", "#[allow(unused-variable)]\nfn main"));
    let out = p.ebe(&["test", "--deny-warnings"]);
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    p.write("ebe.toml", "[package]\nname = \"denywarn\"\n\n[lints]\nunused-variabel = \"deny\"\n");
    let out = p.ebe(&["check"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("did you mean `unused-variable`?"), "{}", stderr(&out));
    assert!(stderr(&out).contains("ebe.toml:5:1"), "{}", stderr(&out));
    let _ = p.ebe(&["daemon", "stop"]);
}

#[test]
fn several_programs_build_together_and_run_one_by_one() {
    let p = Project::new("bins");
    p.write(
        "ebe.toml",
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[bin.tool]\npackage = \"tool\"\n",
    );
    p.write("src/tool/tool.ebe", "fn main() { println(\"tool ran\"); }\n");
    let built = p.ebe(&["build"]);
    assert!(built.status.success(), "{}", stderr(&built));
    let text = stdout(&built).replace('\\', "/");
    assert!(
        text.contains("Built .ebe/build/demo") && text.contains("Built .ebe/build/tool"),
        "{text}"
    );
    let tool = p.ebe(&["run", "--bin", "tool"]);
    assert_eq!(stdout(&tool), "tool ran\n");
    let main = p.ebe(&["run"]);
    assert!(main.status.success(), "{}", stderr(&main));
    let only = p.ebe(&["build", "--bin", "tool"]);
    assert_eq!(stdout(&only).lines().count(), 1, "{}", stdout(&only));
}

#[test]
fn bundle_lays_out_the_programs_for_this_system() {
    let p = Project::new("bundle");
    let icon =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icon/ebe-icon-256.png");
    std::fs::copy(icon, p.root.join("icon.png")).unwrap();
    p.write("ebe.toml", "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[metadata]\nname = \"Demo\"\nicon = \"icon.png\"\nresources = [\"assets\"]\n");
    p.write("assets/hello.txt", "hello from the resources\n");
    p.write(
        "src/main.ebe",
        "use core::app;\nuse core::fs;\nfn main() { print(\"{}\", fs::read_to_string(app::resource_dir().unwrap().join(\"assets/hello.txt\")).unwrap()); }\n",
    );
    // the same path works under `ebe run`
    let ran = p.ebe(&["run"]);
    assert_eq!(stdout(&ran), "hello from the resources\n", "{}", stderr(&ran));
    let out = p.ebe(&["bundle"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out).replace('\\', "/");
    let (made, exe) = if cfg!(target_os = "macos") {
        assert!(text.contains("Bundled .ebe/bundle/macos/dev/Demo.app"), "{text}");
        let app = p.root.join(".ebe/bundle/macos/dev/Demo.app");
        (app.clone(), app.join("Contents/MacOS/demo"))
    } else if cfg!(windows) {
        let dir = p.root.join(".ebe/bundle/windows/dev/demo");
        (dir.clone(), dir.join("demo.exe"))
    } else {
        let tree = p.root.join(".ebe/bundle/linux/dev/demo");
        assert!(tree.join("share/applications/demo.desktop").is_file());
        (tree.clone(), tree.join("bin/demo"))
    };
    assert!(made.exists(), "{text}");
    // the bundled program finds its resources where the bundle put them, not in the project
    std::fs::write(p.root.join("assets/hello.txt"), "the project's copy\n").unwrap();
    let bundled = Command::new(&exe).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&bundled.stdout), "hello from the resources\n");
}

/// What a program is told of its package and where it looks for its resources, built each
/// way there is: without `[metadata]` and with it, in both profiles, bundled, and copied
/// away from the project.
#[test]
fn a_program_knows_its_metadata_and_resources_however_it_is_built() {
    let p = Project::new("appinfo");
    p.write("ebe.toml", "[package]\nname = \"demo\"\n");
    p.write("assets/hello.txt", "from the resources");
    p.write(
        "src/main.ebe",
        "use core::app;\n\
         use core::fs;\n\
         fn main() {\n    \
             let dirs = app::project_dirs().unwrap();\n    \
             println(\"{} | {} | {} | {:?} | {}\", app::name(), app::id(), app::version(), app::organization(), dirs.project_path());\n    \
             let resources = app::resource_dir().unwrap();\n    \
             println(\"{}\", fs::canonicalize(resources.as_path()).unwrap());\n    \
             println(\"{}\", fs::read_to_string(resources.join(\"assets/hello.txt\")).unwrap());\n\
         }\n",
    );
    let canonical = |path: &Path| dunce::canonicalize(path).unwrap();
    // the lines a program printed, the second of them as a path
    let told = |out: &std::process::Output| {
        assert!(out.status.success(), "{}", stderr(out));
        let lines: Vec<String> = stdout(out).lines().map(str::to_string).collect();
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert_eq!(lines[2], "from the resources");
        (lines[0].clone(), canonical(Path::new(&lines[1])))
    };
    // macOS names the directories by the id, Linux by the name, Windows by both
    let expected = |name: &str, id: &str, version: &str, organization: Option<&str>| {
        let path = if cfg!(target_os = "macos") {
            id.to_string()
        } else if cfg!(windows) {
            organization.map_or(name.to_string(), |organization| format!("{organization}\\{name}"))
        } else {
            name.replace(' ', "").to_lowercase()
        };
        let organization = organization.map_or("None".to_string(), |o| format!("Some(\"{o}\")"));
        format!("{name} | {id} | {version} | {organization} | {path}")
    };

    let plain = expected("demo", "demo", "0.0.0", None);
    let project = canonical(&p.root);
    for arguments in [&["run"][..], &["run", "--release"]] {
        assert_eq!(told(&p.ebe(arguments)), (plain.clone(), project.clone()), "{arguments:?}");
    }

    p.write(
        "ebe.toml",
        "[package]\nname = \"demo\"\nversion = \"1.2.3\"\n\n[metadata]\nname = \"Example Game\"\n\
         id = \"dev.example.game\"\norganization = \"Example Co\"\nresources = [\"assets\"]\n",
    );
    let full = expected("Example Game", "dev.example.game", "1.2.3", Some("Example Co"));
    for arguments in [&["run"][..], &["run", "--release"]] {
        assert_eq!(told(&p.ebe(arguments)), (full.clone(), project.clone()), "{arguments:?}");
    }

    for (profile, arguments) in [("dev", &["bundle"][..]), ("release", &["bundle", "--release"])] {
        let out = p.ebe(arguments);
        assert!(out.status.success(), "{}", stderr(&out));
        let into = p.root.join(".ebe/bundle");
        // what is bundled, the program in it and where its resources are
        let (made, program, resources) = if cfg!(target_os = "macos") {
            let app = into.join("macos").join(profile).join("Example Game.app");
            (app, "Contents/MacOS/demo", "Contents/Resources")
        } else if cfg!(windows) {
            (into.join("windows").join(profile).join("demo"), "demo.exe", "")
        } else {
            (into.join("linux").join(profile).join("demo"), "bin/demo", "share/demo")
        };
        let bundled = Command::new(made.join(program)).output().unwrap();
        assert_eq!(told(&bundled), (full.clone(), canonical(&made.join(resources))), "{profile}");

        // installed somewhere else, with nothing of the project around it
        let installed =
            std::env::temp_dir().join(format!("ebe-cli-appinfo-{profile}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&installed);
        copy_tree(&made, &installed);
        let moved = Command::new(installed.join(program)).output().unwrap();
        assert_eq!(
            told(&moved),
            (full.clone(), canonical(&installed.join(resources))),
            "{profile}"
        );
        std::fs::remove_dir_all(&installed).unwrap();
    }
}

/// Copies a directory and everything in it, with what the files may be used for.
fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let to = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), to).unwrap();
        }
    }
}

/// Lines of a stream, as they come, through a channel.
#[cfg(unix)]
fn lines_of(stream: impl Read + Send + 'static) -> Receiver<String> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    rx
}

/// Wait for a line containing `text`; every line seen meanwhile goes into `seen`. Generous:
/// the first build of a test compiles the core library, beside the other tests.
#[cfg(unix)]
fn wait_for(lines: &Receiver<String>, seen: &mut Vec<String>, text: &str) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match lines.recv_timeout(left) {
            Ok(line) => {
                let found = line.contains(text);
                seen.push(line);
                if found {
                    return;
                }
            }
            Err(_) => break,
        }
    }
    panic!("no line with {text:?}; saw:\n{}", seen.join("\n"));
}

/// Like `wait_for`, for a line the program prints, which may come before the watch's own
/// line about starting it: the two write to the same stream, in no fixed order.
#[cfg(unix)]
fn wait_for_program(lines: &Receiver<String>, seen: &mut Vec<String>, text: &str) {
    if !seen.iter().any(|line| line.contains(text)) {
        wait_for(lines, seen, text);
    }
}

#[cfg(unix)]
#[test]
fn watch_rebuilds_and_restarts_the_program() {
    let p = Project::new("watch");
    assert!(p.ebe(&["lsp", "select", "wasm"]).status.success());
    let program = |version: &str| {
        format!(
            "use core::time;\n\nfn main() {{\n    let mut i = 0;\n    while i < 600 {{\n        eprintln(\"tick {{}} {version}\", i);\n        time::sleep(time::Duration::from_millis(100));\n        i += 1;\n    }}\n}}\n"
        )
    };
    p.write("src/main.ebe", &program("first"));
    let mut watch = Command::new(EBE)
        .args(["watch"])
        .current_dir(&p.root)
        .env("EBE_DAEMON_IDLE_SECS", "600")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = lines_of(watch.stderr.take().unwrap());
    let mut seen = Vec::new();
    wait_for(&lines, &mut seen, "started demo");
    wait_for(&lines, &mut seen, "tick 1 first");

    // an edit is built and the new program takes the old one's place
    p.write("src/main.ebe", &program("second"));
    wait_for(&lines, &mut seen, "restarted demo");
    wait_for_program(&lines, &mut seen, "tick 0 second");

    // a broken edit leaves the program running
    p.write("src/main.ebe", "fn main( {\n");
    wait_for(&lines, &mut seen, "keeps running the last build");
    wait_for(&lines, &mut seen, "second");

    // a file that is no source of the program changes nothing
    p.write("src/main.ebe", &program("third"));
    wait_for(&lines, &mut seen, "restarted demo");
    wait_for_program(&lines, &mut seen, "tick 1 third");
    p.write("notes.txt", "not a source file\n");
    std::thread::sleep(Duration::from_millis(600));

    // a program that ends is started again by the next change
    p.write(
        "src/main.ebe",
        "fn main() -> Result<(), String> {\n    Err(\"done\".to_string())\n}\n",
    );
    wait_for(&lines, &mut seen, "exited with code 1; waiting for a change");
    p.write("src/main.ebe", &program("fourth"));
    wait_for(&lines, &mut seen, "started demo");
    wait_for_program(&lines, &mut seen, "tick 1 fourth");
    assert_eq!(
        seen.iter().filter(|l| l.contains("a file changed")).count(),
        5,
        "{}",
        seen.join("\n")
    );

    let selection = p.ebe(&["lsp", "current"]);
    assert_eq!(stdout(&selection).trim(), "wasm32-emscripten");

    // Ctrl-C stops the program along with the watch
    let pid = watch.id().to_string();
    assert!(Command::new("kill").args(["-INT", &pid]).status().unwrap().success());
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = watch.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "ebe watch did not stop");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "{status}");
    // the program's stderr was the watch's pipe: it is closed once the program is gone too
    let deadline = Instant::now() + Duration::from_secs(10);
    while lines.recv_timeout(Duration::from_secs(1))
        != Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
    {
        assert!(Instant::now() < deadline, "the program outlived ebe watch");
    }
}

#[cfg(unix)]
#[test]
fn watch_keeps_values_across_restarts() {
    let p = Project::new("watch-keep");
    let program = |fields: &str, made: &str, shown: &str| {
        format!(
            "use core::hot;\nuse core::time;\n\n#[reflect]\nstruct Game {{\n    score: i32,\n{fields}}}\n\nfn main() {{\n    let mut game = Game {{ score: 0{made} }};\n    loop {{\n        hot::keep(\"game\", &mut game);\n        game.score += 1;\n        eprintln(\"score {{}}{shown}\", game.score);\n        time::sleep(time::Duration::from_millis(50));\n    }}\n}}\n"
        )
    };
    p.write("src/main.ebe", &program("", "", ""));
    let mut watch = Command::new(EBE)
        .args(["watch"])
        .current_dir(&p.root)
        .env("EBE_DAEMON_IDLE_SECS", "600")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = lines_of(watch.stderr.take().unwrap());
    let mut seen = Vec::new();
    wait_for(&lines, &mut seen, "score 5");

    // a field added to the kept struct starts as the new build makes it; the rest goes on
    p.write(
        "src/main.ebe",
        &program("    lives: i32,\n", ", lives: 3", " lives {}\", game.score, game.lives); //"),
    );
    wait_for(&lines, &mut seen, "keeping game");
    wait_for_program(&lines, &mut seen, " lives 3");
    let score = seen.iter().find_map(|line| {
        line.strip_prefix("score ")?.strip_suffix(" lives 3")?.parse::<i32>().ok()
    });
    assert!(score.is_some_and(|score| score > 5), "{}", seen.join("\n"));

    let pid = watch.id().to_string();
    assert!(Command::new("kill").args(["-INT", &pid]).status().unwrap().success());
    assert!(watch.wait().unwrap().success());
    // the values kept for the program go with the watch
    let left: Vec<_> = std::fs::read_dir(p.root.join(".ebe/watch"))
        .map(|d| d.flatten().collect())
        .unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
}

#[cfg(unix)]
#[test]
fn watch_hot_patches_the_running_program() {
    let p = Project::new("watch-hot");
    let program = |value: &str| {
        format!(
            "use core::time;\n\ntrait Shape {{\n    fn sides(&self) -> i32;\n}}\n\nstruct Square {{}}\n\nimpl Shape for Square {{\n    fn sides(&self) -> i32 {{\n        4\n    }}\n}}\n\nfn value() -> {value}\n\nfn main() {{\n    let shape: Box<dyn Shape> = Box::new(Square {{}});\n    let measure: fn() -> i32 = value;\n    let mut count = 0;\n    loop {{\n        count += 1;\n        eprintln(\"count {{}} value {{}} {{}} sides {{}}\", count, value(), measure(), shape.sides());\n        time::sleep(time::Duration::from_millis(50));\n    }}\n}}\n"
        )
    };
    p.write("src/main.ebe", &program("i32 {\n    1\n}"));
    let mut watch = Command::new(EBE)
        .args(["watch", "--hot"])
        .current_dir(&p.root)
        .env("EBE_DAEMON_IDLE_SECS", "600")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = lines_of(watch.stderr.take().unwrap());
    let mut seen = Vec::new();
    wait_for(&lines, &mut seen, "count 5 value 1 1 sides 4");

    // a function's new code reaches the running program: direct calls, a function pointer
    // taken before the patch, and a method through a table made before it
    p.write("src/main.ebe", &program("i32 {\n    2\n}").replace("        4\n", "        5\n"));
    wait_for(&lines, &mut seen, "patched demo: Square::sides, value");
    wait_for(&lines, &mut seen, "value 2 2 sides 5");
    let count =
        |line: &str| line.split(' ').nth(1).and_then(|n| n.parse::<i32>().ok()).unwrap_or(0);
    assert!(count(seen.last().unwrap()) > 5, "the program started again:\n{}", seen.join("\n"));
    assert!(!seen.iter().any(|l| l.contains("restarted")), "{}", seen.join("\n"));

    // what a patch cannot change starts the program again
    p.write("src/main.ebe", &program("i64 {\n    3\n}").replace("fn() -> i32", "fn() -> i64"));
    wait_for(&lines, &mut seen, "the signature of `value` changed; building demo whole");
    wait_for(&lines, &mut seen, "restarted demo");
    wait_for_program(&lines, &mut seen, "count 1 value 3 3 sides 4");

    let pid = watch.id().to_string();
    assert!(Command::new("kill").args(["-INT", &pid]).status().unwrap().success());
    assert!(watch.wait().unwrap().success());
}

/// A patch is a library of its own, whose line table the report has to find.
#[cfg(unix)]
#[test]
fn a_panic_in_patched_code_names_the_new_line() {
    let p = Project::new("watch-hot-panic");
    let program = |body: &str| {
        format!(
            "use core::time;\n\nfn value() -> i32 {{\n{body}}}\n\nfn main() {{\n    loop {{\n        eprintln(\"value {{}}\", value());\n        time::sleep(time::Duration::from_millis(50));\n    }}\n}}\n"
        )
    };
    p.write("src/main.ebe", &program("    1\n"));
    let mut watch = Command::new(EBE)
        .args(["watch", "--hot"])
        .current_dir(&p.root)
        .env("EBE_DAEMON_IDLE_SECS", "600")
        .env("EBE_BACKTRACE", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = lines_of(watch.stderr.take().unwrap());
    let mut seen = Vec::new();
    wait_for(&lines, &mut seen, "value 1");
    p.write("src/main.ebe", &program("\n    let v: Vec<i32> = Vec::new();\n    v[0]\n"));
    wait_for_program(&lines, &mut seen, "stack backtrace:");
    // Linux reads the table of a patch from its file, which is not tested here yet
    if cfg!(target_os = "macos") {
        wait_for_program(&lines, &mut seen, "value  src/main.ebe:6");
    }
    let pid = watch.id().to_string();
    assert!(Command::new("kill").args(["-INT", &pid]).status().unwrap().success());
    watch.wait().unwrap();
}

#[test]
fn a_library_exports_functions_that_another_program_loads() {
    let lib = Project::new("dylib");
    lib.write("ebe.toml", "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[lib]\nkind = \"dynamic\"\nname = \"shapes\"\n");
    lib.write(
        "src/main.ebe",
        "#[export]\nfn shapes_area(w: f64, h: f64) -> f64 {\n    w * h\n}\n\n#[export(\"shapes_sides\")]\nfn sides(n: i32) -> i32 {\n    n * 2\n}\n",
    );
    let built = lib.ebe(&["build"]);
    assert!(built.status.success(), "{}", stderr(&built));
    let file = if cfg!(target_os = "macos") {
        "libshapes.dylib"
    } else if cfg!(windows) {
        "shapes.dll"
    } else {
        "libshapes.so"
    };
    assert!(
        stdout(&built).replace('\\', "/").contains(&format!("Built .ebe/build/{file}")),
        "{}",
        stdout(&built)
    );
    let library = lib.root.join(".ebe/build").join(file).to_string_lossy().replace('\\', "/");

    let app = Project::new("dylib-user");
    app.write(
        "src/main.ebe",
        &format!(
            "use core::dylib::Library;\n\nfn main() {{\n    let library = Library::open(\"{library}\").unwrap();\n    let area = unchecked {{ library.symbol(\"shapes_area\").unwrap() as fn(f64, f64) -> f64 }};\n    let sides = unchecked {{ library.symbol(\"shapes_sides\").unwrap() as fn(i32) -> i32 }};\n    println(\"{{}} {{}}\", area(2.0, 3.5), sides(4));\n    assert(library.symbol(\"sides\").is_none());\n}}\n"
        ),
    );
    let ran = app.ebe(&["run"]);
    assert_eq!(stdout(&ran), "7.0 8\n", "{}", stderr(&ran));

    // what cannot be called from C is not exported
    lib.write("src/main.ebe", "#[export]\nfn named(text: String) -> i32 {\n    0\n}\n");
    let rejected = lib.ebe(&["build"]);
    assert!(
        stderr(&rejected)
            .contains("`named` is exported for C, and a function called from C can only take"),
        "{}",
        stderr(&rejected)
    );
}

/// Each link deletes what it did not ask for from its object directory, so the program and
/// the two libraries must not share one.
#[test]
fn a_program_and_both_library_kinds_are_linked_again_after_they_are_removed() {
    let p = Project::new("both-kinds");
    p.write(
        "ebe.toml",
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[lib]\nkind = [\"dynamic\", \"static\"]\nname = \"shapes\"\n",
    );
    p.write(
        "src/main.ebe",
        "#[export]\nfn shapes_sides(n: i32) -> i32 {\n    n * 2\n}\n\nfn main() {\n    println(\"{}\", shapes_sides(4));\n}\n",
    );
    let built = p.ebe(&["build"]);
    assert!(built.status.success(), "{}", stderr(&built));

    std::fs::remove_dir_all(p.root.join(".ebe/build")).unwrap();
    let again = p.ebe(&["build"]);
    assert!(again.status.success(), "{}", stderr(&again));
}

/// `ebe doctor` works outside a project, names the compiler and the C compiler, and gives
/// every check a status that tools can read.
#[test]
fn doctor_reports_the_tools() {
    let dir = std::env::temp_dir().join(format!("ebe-doctor-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out =
        Command::new(EBE).args(["doctor", "--format", "json"]).current_dir(&dir).output().unwrap();
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let checks = report["checks"].as_array().unwrap();
    let names: Vec<&str> = checks.iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"ebe") && names.contains(&"C compiler"), "{names:?}");
    assert!(!names.contains(&"daemon"), "outside a project there is no daemon to ask about");
    for check in checks {
        assert!(
            ["ok", "optional", "missing"].contains(&check["status"].as_str().unwrap()),
            "{check}"
        );
    }
    assert_eq!(out.status.success(), report["healthy"].as_bool().unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}
