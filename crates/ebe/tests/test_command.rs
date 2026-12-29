//! End-to-end test of `ebe test`.

use std::path::PathBuf;
use std::process::{Command, Output};

const EBE: &str = env!("CARGO_BIN_EXE_ebe");

struct Project {
    root: PathBuf,
}

impl Project {
    fn new(name: &str) -> Project {
        let base = std::env::temp_dir().join(format!("ebe-test-cmd-{}-{name}", std::process::id()));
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
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = Command::new(EBE).args(["daemon", "stop"]).current_dir(&self.root).output();
        let _ = std::fs::remove_dir_all(self.root.parent().unwrap());
    }
}

/// Standard output, without the run's duration (`; finished in 0.12s`).
fn stdout(out: &Output) -> String {
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    match text.find("; finished in ") {
        Some(at) => {
            let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
            format!("{}{}", &text[..at], &text[end..])
        }
        None => text,
    }
}

#[test]
fn test_command_runs_reports_and_filters() {
    let p = Project::new("tests");

    // a new project has no tests yet
    let out = p.ebe(&["test"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(stdout(&out), "running 0 tests\n\ntest result: ok. 0 passed; 0 failed\n");

    std::fs::write(
        p.root.join("src/main.ebe"),
        "fn double(x: i32) -> i32 { x * 2 }\n\n\
         fn main() {\n    println(\"{}\", double(2));\n}\n\n\
         #[test]\nfn doubles_small_numbers() {\n    assert_eq(double(2), 4);\n}\n\n\
         #[test]\nfn doubles_wrongly() {\n    println(\"checking\");\n    assert_eq(double(2), 5);\n}\n\n\
         #[test]\nfn crashes() {\n    let v: Vec<i32> = Vec::new();\n    println(\"{}\", v[1]);\n}\n",
    )
    .unwrap();

    let out = p.ebe(&["test"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        stdout(&out),
        "running 3 tests\n\
         test crashes ... FAILED\n\
         test doubles_small_numbers ... ok\n\
         test doubles_wrongly ... FAILED\n\
         \n---- crashes ----\n\
         panic at src/main.ebe:21: index out of bounds: the length is 0 but the index is 1\n\
         \n---- doubles_wrongly ----\n\
         checking\n\
         panic at src/main.ebe:15: assertion `left == right` failed\n\
         \x20 left: 4\n\
         \x20right: 5\n\
         \ntest result: FAILED. 1 passed; 2 failed\n"
    );

    let out = p.ebe(&["test", "small"]);
    assert!(out.status.success());
    assert_eq!(
        stdout(&out),
        "running 1 test\ntest doubles_small_numbers ... ok\n\ntest result: ok. 1 passed; 0 failed; 2 filtered out\n"
    );

    // several filters, whole names, leaving some out, one at a time
    let out = p.ebe(&[
        "test",
        "-j",
        "1",
        "--exact",
        "crashes",
        "doubles",
        "doubles_wrongly",
        "--skip",
        "wrong",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stdout(&out).starts_with("running 1 test\ntest crashes ... FAILED\n"),
        "{}",
        stdout(&out)
    );
    assert!(stdout(&out).ends_with("1 failed; 2 filtered out\n"), "{}", stdout(&out));

    // listing runs nothing
    let out = p.ebe(&["test", "--list", "doubles"]);
    assert!(out.status.success());
    assert_eq!(stdout(&out), "doubles_small_numbers\ndoubles_wrongly\n");

    // what passing tests printed, on request
    let out = p.ebe(&["test", "--show-output", "doubles"]);
    assert!(stdout(&out).contains("---- doubles_wrongly ----\nchecking\n"));

    // JSON lines
    let out = p.ebe(&["test", "--format", "json", "small"]);
    assert!(out.status.success());
    let events: Vec<serde_json::Value> =
        stdout(&out).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(events.len(), 3);
    assert_eq!(events[1]["name"], "doubles_small_numbers");
    assert_eq!(events[2]["event"], "ok");

    // the release profile builds a test executable of its own
    let out = p.ebe(&["test", "--release", "small"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(p.root.join(".ebe/test/release/cranelift").exists());

    // the program is unaffected
    assert_eq!(stdout(&p.ebe(&["run"])), "4\n");

    // a compile error is reported instead of running anything
    std::fs::write(
        p.root.join("src/main.ebe"),
        "fn main() {}\n\n#[test]\nfn broken() {\n    nope();\n}\n",
    )
    .unwrap();
    let out = p.ebe(&["test"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "");
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot find `nope` in this scope"));
}

#[test]
fn renaming_a_program_to_the_previous_test_name_runs_the_program() {
    let p = Project::new("renamed");
    std::fs::write(
        p.root.join("src/main.ebe"),
        "fn main() { println(\"program\"); }\n#[test] fn smoke() {}\n",
    )
    .unwrap();
    assert!(p.ebe(&["test"]).status.success());
    std::fs::write(p.root.join("ebe.toml"), "[package]\nname = \"demo-test\"\n").unwrap();
    for _ in 0..2 {
        let out = p.ebe(&["run"]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(stdout(&out), "program\n");
        let tests = p.ebe(&["test"]);
        assert!(tests.status.success(), "{tests:?}");
        assert!(stdout(&tests).contains("test smoke ... ok"));
    }
}

#[test]
fn a_skip_does_not_hide_a_failure() {
    let p = Project::new("skip");
    std::fs::write(
        p.root.join("src/main_test.ebe"),
        "use core::testing::Test;\n\n\
         #[test]\nfn error_then_skip(t: &mut Test) {\n    t.error(\"this check failed\");\n    t.skip(\"the rest needs a network\");\n}\n\n\
         #[test]\nfn failed_subtest_then_skip(t: &mut Test) {\n    t.run(\"first\", |t| { t.error(\"first failed\"); });\n    t.run(\"second\", |t| { t.skip(\"not today\"); });\n}\n\n\
         #[test]\nfn only_skips(t: &mut Test) {\n    t.run(\"fine\", |_t| {});\n    t.skip(\"nothing to do here\");\n}\n",
    )
    .unwrap();

    let out = p.ebe(&["test"]);
    assert_eq!(out.status.code(), Some(1), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(
        stdout(&out),
        "running 3 tests\n\
         test error_then_skip ... FAILED\n\
         test failed_subtest_then_skip ... FAILED\n\
         \x20   failed_subtest_then_skip/first ... FAILED\n\
         test only_skips ... skipped, nothing to do here\n\
         \n---- error_then_skip ----\n\
         src/main_test.ebe:5: this check failed\n\
         skipped after a failure: the rest needs a network\n\
         \n---- failed_subtest_then_skip ----\n\
         src/main_test.ebe:11: first failed\n\
         skipped after a failure: not today\n\
         \ntest result: FAILED. 0 passed; 2 failed; 1 skipped\n"
    );

    let out = p.ebe(&["test", "--format", "json"]);
    assert_eq!(out.status.code(), Some(1));
    let events: Vec<serde_json::Value> =
        stdout(&out).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let of = |kind: &str, name: &str| {
        events.iter().find(|e| e["type"] == kind && e["name"] == name).unwrap()["event"].clone()
    };
    assert_eq!(of("test", "error_then_skip"), "failed");
    assert_eq!(of("test", "failed_subtest_then_skip"), "failed");
    assert_eq!(of("subtest", "failed_subtest_then_skip/first"), "failed");
    // the subtest that skipped did not fail: it is where the test stopped
    assert_eq!(of("subtest", "failed_subtest_then_skip/second"), "skipped");
    assert_eq!(of("test", "only_skips"), "skipped");
    let suite = events.last().unwrap();
    assert_eq!(suite["type"], "suite");
    assert_eq!(suite["event"], "failed");
    assert_eq!((suite["failed"].as_u64(), suite["skipped"].as_u64()), (Some(2), Some(1)));

    // a skip with nothing failed is still a skip, and the run passes
    let out = p.ebe(&["test", "only"]);
    assert!(out.status.success());
    assert_eq!(
        stdout(&out),
        "running 1 test\ntest only_skips ... skipped, nothing to do here\n\ntest result: ok. 0 passed; 0 failed; 1 skipped; 2 filtered out\n"
    );
}

/// Guard pages exist on these systems only.
#[cfg(any(unix, all(windows, target_arch = "x86_64")))]
#[test]
fn tests_run_with_sampled_guard_pages_unless_the_caller_chose_an_allocator() {
    let p = Project::new("guard-sample");
    std::fs::write(
        p.root.join("src/main_test.ebe"),
        "use core::{alloc, dealloc};\n\n\
         #[test]\nfn reads_a_freed_block() {\n    \
         let p: *u64 = unchecked { alloc(4) };\n    \
         unchecked { dealloc(p); }\n    \
         println(\"{}\", unchecked { p.read() });\n}\n",
    )
    .unwrap();
    std::fs::create_dir_all(p.root.join("examples")).unwrap();
    std::fs::write(
        p.root.join("examples/allocator.ebe"),
        "use core::env;\n\n\
         fn main() {\n    println(\"{}\", env::var(\"EBE_ALLOC\").unwrap_or(String::from(\"unset\")));\n}\n\n\
         // Output:\n// guard-sample\n",
    )
    .unwrap();
    let test = |allocator: Option<&str>| {
        let mut command = Command::new(EBE);
        command
            .arg("test")
            .current_dir(&p.root)
            .env("EBE_DAEMON_IDLE_SECS", "600")
            // every block is sampled, so that the result does not depend on a choice
            .env("EBE_ALLOC_SAMPLE", "1")
            .env_remove("EBE_ALLOC");
        if let Some(allocator) = allocator {
            command.env("EBE_ALLOC", allocator);
        }
        command.output().unwrap()
    };

    let out = test(None);
    let text = stdout(&out);
    assert!(!out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("a block of 32 bytes was used after it was freed"), "{text}");

    // the caller's choice stands: nothing faults, and the example sees what was asked for
    let out = test(Some("debug"));
    let text = stdout(&out);
    assert!(text.contains("test reads_a_freed_block ... ok"), "{text}");
    assert!(text.contains("  printed:\n    debug"), "{text}");
}

#[test]
fn a_slow_test_is_stopped() {
    let p = Project::new("slow");
    std::fs::write(
        p.root.join("src/main.ebe"),
        "use core::time::{sleep, Duration};\n\nfn main() {}\n\n#[test]\nfn sleeps() {\n    sleep(Duration::from_secs(20));\n}\n",
    )
    .unwrap();
    let out = p.ebe(&["test", "--timeout", "1"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        stdout(&out),
        "running 1 test\ntest sleeps ... FAILED\n\n---- sleeps ----\nnote: test timed out after 1s\n\ntest result: FAILED. 0 passed; 1 failed\n"
    );
}

#[test]
fn no_run_says_how_to_run_one_test() {
    let p = Project::new("norun");
    std::fs::create_dir_all(p.root.join("src/shapes")).unwrap();
    std::fs::write(p.root.join("src/shapes/shapes.ebe"), "pub fn side() -> i32 { 2 }\n").unwrap();
    std::fs::write(
        p.root.join("src/shapes/shapes_test.ebe"),
        "#[test]\nfn passes() {\n    assert_eq(side(), 2);\n}\n\n#[test]\nfn fails() {\n    assert_eq(side(), 3);\n}\n",
    )
    .unwrap();
    let out = p.ebe(&["test", "--exact", "shapes::fails", "--no-run", "--format", "json"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let lines: Vec<serde_json::Value> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    let test = &lines[0];
    assert_eq!(test["name"], "shapes::fails");
    assert_eq!(test["env"]["EBE_TEST_DIR"], "src/shapes");
    // what it prints runs that test, and only that one
    let mut command = Command::new(test["program"].as_str().unwrap());
    command
        .args(test["args"].as_array().unwrap().iter().map(|a| a.as_str().unwrap()))
        .current_dir(test["cwd"].as_str().unwrap());
    for (key, value) in test["env"].as_object().unwrap() {
        command.env(key, value.as_str().unwrap());
    }
    let ran = command.output().unwrap();
    assert!(!ran.status.success());
    assert!(
        String::from_utf8_lossy(&ran.stderr).contains("shapes_test.ebe:8"),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let out = p.ebe(&["test", "--no-run"]);
    assert_eq!(String::from_utf8_lossy(&out.stdout).lines().count(), 2);
}

#[test]
fn doc_examples_run_as_tests() {
    let p = Project::new("doctests");
    std::fs::write(
        p.root.join("src/main.ebe"),
        "/// Twice `x`.\n///\n/// ```\n/// # let base = 3;\n/// assert_eq(double(base), 6);\n/// ```\n///\n/// ```should_panic\n/// assert_eq(double(1), 3);\n/// ```\n///\n/// ```ignore\n/// not code\n/// ```\n///\n/// ```no_run\n/// loop {}\n/// ```\nfn double(x: i32) -> i32 { x * 2 }\n\nfn main() {\n    println(\"{}\", double(2));\n}\n\n#[test]\nfn an_ordinary_test() {}\n",
    )
    .unwrap();
    let out = p.ebe(&["test", "--doc"]);
    assert!(out.status.success(), "{}{}", stdout(&out), String::from_utf8_lossy(&out.stderr));
    let text = stdout(&out);
    assert!(text.contains("test doc_main_line_3 ... ok"), "{text}");
    assert!(text.contains("test doc_main_line_8 ... ok"), "{text}");
    assert!(text.contains("test doc_main_line_16 ... ok"), "{text}");
    assert!(!text.contains("line_12") && !text.contains("an_ordinary_test ... ok"), "{text}");

    // an example that does not compile is reported where it is written
    std::fs::write(p.root.join("src/main.ebe"), "/// ```\n/// let s: str = double(1);\n/// ```\nfn double(x: i32) -> i32 { x * 2 }\n\nfn main() {}\n").unwrap();
    let out = p.ebe(&["test", "--doc"]);
    assert!(!out.status.success());
    let errors = String::from_utf8_lossy(&out.stderr);
    assert!(errors.contains("mismatched types") && errors.contains("src/main.ebe:2:"), "{errors}");
    // a plain run runs the project's tests, then its examples, which this one stops
    let out = p.ebe(&["test"]);
    assert!(!out.status.success());
    assert!(stdout(&out).contains("running 0 tests"), "{}", stdout(&out));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("src/main.ebe:2:"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // an example names the package without a `use`, declares items, and uses `?`
    std::fs::create_dir_all(p.root.join("src/geo")).unwrap();
    std::fs::write(
        p.root.join("src/geo/geo.ebe"),
        "/// The middle of two numbers.\n///\n/// ```\n/// use demo::geo;\n///\n/// struct Pair { a: i32, b: i32 }\n///\n/// let p = Pair { a: 2, b: 4 };\n/// assert_eq(geo::middle(p.a, p.b)?, 3);\n/// ```\npub fn middle(a: i32, b: i32) -> Result<i32, str> { Ok((a + b) / 2) }\n",
    )
    .unwrap();
    std::fs::write(p.root.join("src/main.ebe"), "/// ```\n/// use demo::geo;\n/// assert_eq(geo::middle(1, 3).unwrap(), 2);\n/// ```\nfn main() {}\n").unwrap();
    let out = p.ebe(&["test", "--doc"]);
    assert!(out.status.success(), "{}{}", stdout(&out), String::from_utf8_lossy(&out.stderr));
    let text = stdout(&out);
    assert!(
        text.contains("test geo::doc_geo__geo_line_3 ... ok")
            && text.contains("test doc_main_line_1 ... ok"),
        "{text}"
    );

    // `// =>` checks a value as `{:?}` shows it, and `// Output:` what the example prints
    std::fs::remove_dir_all(p.root.join("src/geo")).unwrap();
    let checked = "/// ```\n/// double(2)          // => 4\n/// let s = \"a\\\"b\"; // => \"a\\\"b\"\n/// println(\"{}\", double(3));\n/// // Output:\n/// // 6\n/// ```\nfn double(x: i32) -> i32 { x * 2 }\n\nfn main() {}\n";
    std::fs::write(p.root.join("src/main.ebe"), checked).unwrap();
    let out = p.ebe(&["test", "--doc"]);
    assert!(out.status.success(), "{}{}", stdout(&out), String::from_utf8_lossy(&out.stderr));
    assert!(stdout(&out).contains("test doc_main_line_1 ... ok"), "{}", stdout(&out));
    std::fs::write(
        p.root.join("src/main.ebe"),
        checked.replace("// => 4", "// => 5").replace("// // 6", "// // 7"),
    )
    .unwrap();
    let out = p.ebe(&["test", "--doc"]);
    assert!(!out.status.success());
    let text = stdout(&out);
    assert!(
        text.contains("left: \"4\"")
            && text.contains("right: \"5\"")
            && text.contains("the value at src/main.ebe:2"),
        "{text}"
    );
    std::fs::write(p.root.join("src/main.ebe"), checked.replace("// // 6", "// // 7")).unwrap();
    let out = p.ebe(&["test", "--doc"]);
    assert!(!out.status.success());
    let text = stdout(&out);
    assert!(
        text.contains("printed other lines than its `// Output:` comment says")
            && text.contains("    7\n  printed:\n    6"),
        "{text}"
    );

    // a plain run runs the examples after the tests, unless its filters pick none of them
    std::fs::write(
        p.root.join("src/main.ebe"),
        format!("{checked}\n#[test]\nfn an_ordinary_test() {{}}\n"),
    )
    .unwrap();
    let out = p.ebe(&["test"]);
    assert!(out.status.success(), "{}{}", stdout(&out), String::from_utf8_lossy(&out.stderr));
    let text = stdout(&out);
    let (tests, examples) = text.split_once("The examples in doc comments:\n").expect(&text);
    assert!(
        tests.contains("test an_ordinary_test ... ok") && !tests.contains("doc_main"),
        "{text}"
    );
    assert!(
        examples.contains("test doc_main_line_1 ... ok")
            && !examples.contains("an_ordinary_test ... ok"),
        "{text}"
    );
    let out = p.ebe(&["test", "ordinary"]);
    assert!(out.status.success() && !stdout(&out).contains("doc comments"), "{}", stdout(&out));
}

#[test]
fn examples_run_build_and_are_tested() {
    let p = Project::new("examples");
    std::fs::create_dir_all(p.root.join("src/geo")).unwrap();
    std::fs::create_dir_all(p.root.join("examples/shelf/assets")).unwrap();
    std::fs::create_dir_all(p.root.join("examples/shelf/count")).unwrap();
    std::fs::write(
        p.root.join("src/geo/geo.ebe"),
        "pub fn middle(a: i32, b: i32) -> i32 { (a + b) / 2 }\n",
    )
    .unwrap();
    // an example of a file, which says what it prints
    std::fs::write(
        p.root.join("examples/hello.ebe"),
        "use demo::geo;\n\nfn main() {\n    println(\"{}\", geo::middle(2, 4));\n}\n\n// Output:\n// 3\n",
    )
    .unwrap();
    // one of a directory, which reads its own assets, and has a second program
    std::fs::write(p.root.join("examples/shelf/assets/books.txt"), "7\n").unwrap();
    std::fs::write(
        p.root.join("examples/shelf/main.ebe"),
        "use core::fs;\n\nfn main() {\n    println(\"{} books\", fs::read_to_string(\"assets/books.txt\").unwrap().trim());\n}\n",
    )
    .unwrap();
    std::fs::write(
        p.root.join("examples/shelf/count/count.ebe"),
        "fn main() {\n    println(\"counting\");\n}\n",
    )
    .unwrap();
    let manifest = std::fs::read_to_string(p.root.join("ebe.toml")).unwrap();
    std::fs::write(
        p.root.join("ebe.toml"),
        format!("{manifest}\n[example.shelf-count]\npackage = \"shelf/count\"\n"),
    )
    .unwrap();

    let out = p.ebe(&["run", "--example", "hello"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "3\n");
    // a directory example runs in its directory
    let out = p.ebe(&["run", "--example", "shelf"]);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "7 books\n",
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = p.ebe(&["run", "--example", "shelf-count"]);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "counting\n",
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = p.ebe(&["run", "--example", "nope"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(
            "this package has no example `nope`; its examples are `hello`, `shelf`, `shelf-count`"
        ),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let out = p.ebe(&["build", "--examples"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(
        p.root
            .join(".ebe/build/examples")
            .join(format!("shelf-count{}", std::env::consts::EXE_SUFFIX))
            .is_file()
    );

    // `ebe test` builds them all and runs the ones that say what they print
    let out = p.ebe(&["test"]);
    assert!(out.status.success(), "{}{}", stdout(&out), String::from_utf8_lossy(&out.stderr));
    let text = stdout(&out);
    assert!(text.contains("The examples:\nrunning 1 test\ntest examples::hello ... ok"), "{text}");
    std::fs::write(
        p.root.join("examples/hello.ebe"),
        "use demo::geo;\n\nfn main() {\n    println(\"{}\", geo::middle(2, 4));\n}\n\n// Output:\n// 4\n",
    )
    .unwrap();
    let out = p.ebe(&["test"]);
    assert!(!out.status.success());
    assert!(stdout(&out).contains("note: test printed other lines than its `// Output:` comment says\n  expected:\n    4\n  printed:\n    3"), "{}", stdout(&out));
    // and one that does not build fails the run
    std::fs::write(p.root.join("examples/hello.ebe"), "fn main() {\n    let x: i32 = \"no\";\n}\n")
        .unwrap();
    let out = p.ebe(&["test"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).replace('\\', "/").contains("examples/hello.ebe:2"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // `ebe fmt` formats them with the package
    std::fs::write(p.root.join("examples/hello.ebe"), "fn main()   {\n}\n").unwrap();
    let out = p.ebe(&["fmt", "--check"]);
    assert!(
        stdout(&out).replace('\\', "/").contains("would reformat examples/hello.ebe"),
        "{}",
        stdout(&out)
    );
}

#[test]
fn grouped_example_output_is_checked_after_reusing_a_build() {
    let p = Project::new("grouped-example");
    let group = p.root.join("examples/sample/entry");
    std::fs::create_dir_all(&group).unwrap();
    std::fs::write(group.join("mod.ebe"), "// Example group.\n").unwrap();
    std::fs::write(
        group.join("main.ebe"),
        "fn main() { println(\"actual\"); }\n\n// Output:\n// expected\n",
    )
    .unwrap();

    let build = p.ebe(&["build", "--examples"]);
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
    assert!(p.ebe(&["daemon", "stop"]).status.success());
    let out = p.ebe(&["test", "--exact", "examples::sample"]);
    assert!(!out.status.success(), "{}", stdout(&out));
    assert!(stdout(&out).contains("test examples::sample ... FAILED"), "{}", stdout(&out));
}

#[test]
fn doc_examples_on_group_markers_keep_distinct_names_and_expectations() {
    let p = Project::new("grouped-doctests");
    for (group, output) in [("alpha", "one"), ("beta", "two")] {
        let dir = p.root.join("src/game").join(group);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("mod.ebe"),
            format!("/// Example.\n/// ```\n/// println(\"{output}\");\n/// // Output:\n/// // {output}\n/// ```\npub fn {group}() {{}}\n"),
        )
        .unwrap();
    }
    let out = p.ebe(&["test", "--doc"]);
    assert!(out.status.success(), "{}{}", stdout(&out), String::from_utf8_lossy(&out.stderr));
    for name in ["game::doc_game__alpha__mod_line_2", "game::doc_game__beta__mod_line_2"] {
        assert!(stdout(&out).contains(&format!("test {name} ... ok")), "{}", stdout(&out));
    }
}

/// `--leaks strict` fails a test for what it lost, and lists what is only possibly leaked.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn leaks_strict_counts_what_is_possibly_leaked() {
    let p = Project::new("strict");
    std::fs::write(
        p.root.join("src/main.ebe"),
        "use core::thread;\nuse core::sync::Atomic;\nuse core::time::{sleep, Duration};\n\n\
         fn main() {}\n\n\
         static HOLDING: Atomic<bool> = Atomic::new(false);\n\n\
         #[test]\nfn holds() {\n\
         \x20   thread::spawn(|| {\n\
         \x20       let held = format(\"held {}\", 1);\n\
         \x20       HOLDING.store(true);\n\
         \x20       sleep(Duration::from_secs(20));\n\
         \x20       println(\"{}\", held);\n\
         \x20   })\n\
         \x20   .detach();\n\
         \x20   while !HOLDING.load() {\n        sleep(Duration::from_millis(1));\n    }\n\
         }\n\n\
         #[test]\nfn loses() {\n    forget(format(\"lost {}\", 1));\n}\n",
    )
    .unwrap();

    let out = p.ebe(&["test", "--leaks", "strict"]);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let text = stdout(&out);
    assert!(text.contains("test holds ... ok, possibly leaked "), "{text}");
    assert!(text.contains("test loses ... FAILED\n"), "{text}");
    assert!(
        text.contains("test result: FAILED. 1 passed; 1 failed; 1 possibly leaked\n"),
        "{text}"
    );

    let out = p.ebe(&["test", "--leaks", "strict", "--format", "json", "holds"]);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(text.contains("\"possibly_leaked\":{\"blocks\":"), "{text}");
    assert!(text.contains("\"possibly_leaked\":1"), "{text}");

    // by default nothing is said of it
    let out = p.ebe(&["test", "holds"]);
    assert_eq!(stdout(&out).matches("possibly").count(), 0, "{}", stdout(&out));
}
