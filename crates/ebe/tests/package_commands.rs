//! `ebe new --lib`, `ebe init`, `ebe add`, `ebe update`, `ebe tree`, `ebe fmt -` and
//! `ebe completions`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const EBE: &str = env!("CARGO_BIN_EXE_ebe");

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" })
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn text(out: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

/// A directory of its own for one test, with a `$EBE_HOME` in it.
struct Scratch {
    base: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Scratch {
        let base = std::env::temp_dir().join(format!("ebe-pkg-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        Scratch { base: dunce::canonicalize(base).unwrap() }
    }

    fn ebe(&self, dir: &str, args: &[&str]) -> Output {
        let at = self.base.join(dir);
        std::fs::create_dir_all(&at).unwrap();
        Command::new(EBE)
            .args(args)
            .current_dir(at)
            .env("EBE_HOME", self.base.join("home"))
            .env("EBE_DAEMON_IDLE_SECS", "600")
            .output()
            .unwrap()
    }

    /// A git repository in `dir` holding the package `greet` whose `hello` says `words`.
    fn repo(&self, dir: &str, words: &str) -> (PathBuf, String) {
        let work = self.base.join(dir);
        std::fs::create_dir_all(&work).unwrap();
        git(&work, &["init", "--quiet", "--initial-branch=main"]);
        commit(&work, words);
        let path = work.to_string_lossy().replace('\\', "/");
        let url = if path.starts_with('/') { format!("file://{path}") } else { format!("file:///{path}") };
        (work, url)
    }
}

fn commit(work: &Path, words: &str) -> String {
    write(&work.join("ebe.toml"), "[package]\nname = \"greet\"\n");
    write(&work.join("src/greet.ebe"), &format!("pub fn hello() -> str {{\n    \"{words}\"\n}}\n"));
    git(work, &["add", "-A"]);
    git(work, &["commit", "--quiet", "-m", words]);
    git(work, &["rev-parse", "HEAD"])
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for dir in ["app", "lib", "here"] {
            if self.base.join(dir).join("ebe.toml").is_file() {
                let _ = self.ebe(dir, &["daemon", "stop", "--all"]);
            }
        }
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

const USE_GREET: &str = "use greet;\n\nfn main() {\n    println(\"{}\", greet::hello());\n}\n";

#[test]
fn a_new_library_has_a_function_and_a_test() {
    let s = Scratch::new("lib");
    let out = s.ebe("", &["new", "lib", "--lib"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("Created library `lib`"), "{}", text(&out));
    assert!(s.base.join("lib/src/lib.ebe").is_file() && s.base.join("lib/src/lib_test.ebe").is_file());
    // what a coding agent working in the project is to know
    let agents = read(&s.base.join("lib/AGENTS.md"));
    assert!(agents.contains("Ebe looks like Rust but is a language of its own"), "{agents}");
    assert!(agents.contains("`ebe doc show <name>`"), "{agents}");
    let out = s.ebe("lib", &["test"]);
    assert!(out.status.success() && text(&out).contains("1 passed"), "{}", text(&out));
    let out = s.ebe("", &["new", "my-lib", "--lib"]);
    assert!(!out.status.success() && text(&out).contains("cannot name a library"), "{}", text(&out));
    assert!(!s.base.join("my-lib").exists());
}

#[test]
fn init_makes_the_current_directory_a_project() {
    let s = Scratch::new("init");
    write(&s.base.join("here/.gitignore"), "target");
    write(&s.base.join("here/src/main.ebe"), "fn main() {\n    println(\"kept\");\n}\n");
    write(&s.base.join("here/AGENTS.md"), "mine");
    let out = s.ebe("here", &["init"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(read(&s.base.join("here/ebe.toml")).contains("name = \"here\""));
    assert_eq!(read(&s.base.join("here/.gitignore")), "target\n.ebe/\n");
    // a file that is there already is left alone
    assert_eq!(read(&s.base.join("here/AGENTS.md")), "mine");
    let out = s.ebe("here", &["run"]);
    assert!(text(&out).contains("kept"), "{}", text(&out));
    let out = s.ebe("here", &["init"]);
    assert!(!out.status.success() && text(&out).contains("has an `ebe.toml` already"), "{}", text(&out));
    let out = s.ebe("other-dir", &["init", "--lib"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(read(&s.base.join("other-dir/ebe.toml")).contains("name = \"other_dir\""));
    assert!(s.base.join("other-dir/src/other_dir.ebe").is_file());
}

#[test]
fn add_declares_a_path_dependency() {
    let s = Scratch::new("addpath");
    assert!(s.ebe("", &["new", "app"]).status.success());
    assert!(s.ebe("", &["new", "lib", "--lib"]).status.success());
    write(&s.base.join("app/src/main.ebe"), "use lib;\n\nfn main() {\n    println(\"{}\", lib::greet(\"you\"));\n}\n");
    // the path is given from where the command runs, and written from the project
    let out = s.ebe("app/src", &["add", "../../lib"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("Added `lib` from ../lib"), "{}", text(&out));
    assert!(read(&s.base.join("app/ebe.toml")).contains("lib = { path = \"../lib\" }"), "{}", read(&s.base.join("app/ebe.toml")));
    let out = s.ebe("app", &["run"]);
    assert!(text(&out).contains("Hello, you!"), "{}", text(&out));
    let out = s.ebe("app", &["add", "../lib", "--name", "other"]);
    assert!(!out.status.success() && text(&out).contains("has to be called as its package is"), "{}", text(&out));
    let out = s.ebe("app", &["tree"]);
    assert_eq!(text(&out), "app\n└── lib ../lib\n");
}

#[test]
fn add_and_update_a_git_dependency() {
    let s = Scratch::new("addgit");
    let (work, url) = s.repo("greet-repo", "first");
    assert!(s.ebe("", &["new", "app"]).status.success());
    write(&s.base.join("app/src/main.ebe"), USE_GREET);
    // the name comes from the package, not from the repository's address
    let out = s.ebe("app", &["add", &url, "--branch", "main"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("Added `greet`"), "{}", text(&out));
    let manifest = read(&s.base.join("app/ebe.toml"));
    assert!(manifest.contains(&format!("greet = {{ git = \"{url}\", branch = \"main\" }}")), "{manifest}");
    assert!(!manifest.contains("greet_repo"), "{manifest}");
    let out = s.ebe("app", &["run"]);
    assert!(text(&out).contains("first"), "{}", text(&out));

    let second = commit(&work, "second");
    let out = s.ebe("app", &["run"]);
    assert!(text(&out).contains("first"), "{}", text(&out));
    let out = s.ebe("app", &["update", "greet"]);
    assert!(out.status.success() && text(&out).contains("Updated greet"), "{}", text(&out));
    assert!(read(&s.base.join("app/ebe.lock")).contains(&second));
    let out = s.ebe("app", &["run"]);
    assert!(text(&out).contains("second"), "{}", text(&out));
    let out = s.ebe("app", &["update"]);
    assert!(text(&out).contains("Every git dependency is up to date"), "{}", text(&out));
    let out = s.ebe("app", &["update", "nope"]);
    assert!(!out.status.success() && text(&out).contains("no git dependency called `nope`"), "{}", text(&out));
    let out = s.ebe("app", &["tree"]);
    assert!(text(&out).contains(&format!("└── greet {url} (branch main, {})", &second[..12])), "{}", text(&out));
}

#[test]
fn fmt_reads_standard_input_and_files_outside_a_project() {
    let s = Scratch::new("fmt");
    let mut child = Command::new(EBE)
        .args(["fmt", "-"])
        .current_dir(&s.base)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"fn main(){println(\"x\");}").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "fn main() {\n    println(\"x\");\n}\n");

    let mut child = Command::new(EBE)
        .args(["fmt", "--stdin"])
        .current_dir(&s.base)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"fn main() {\n\n    let = ;\n}\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).starts_with("<stdin>:3: error:"), "{}", text(&out));

    let loose = s.base.join("loose.ebe");
    write(&loose, "fn f( ) -> i32 {1}\n");
    let out = s.ebe("", &["fmt", "--check", "loose.ebe"]);
    assert!(!out.status.success() && text(&out).contains("would reformat"), "{}", text(&out));
    let out = s.ebe("", &["fmt", "loose.ebe"]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(read(&loose), "fn f() -> i32 { 1 }\n");
}

#[test]
fn completions_for_a_shell() {
    let s = Scratch::new("completions");
    let out = s.ebe("", &["completions", "bash"]);
    assert!(out.status.success());
    let script = String::from_utf8_lossy(&out.stdout);
    assert!(script.contains("_ebe") && script.contains("fetch") && script.contains("--offline"), "{script}");
    assert!(s.ebe("", &["completions", "zsh"]).status.success());
}
