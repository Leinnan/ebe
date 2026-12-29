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
        self.ebe_with(dir, args, &[])
    }

    /// `ebe` with more variables set, such as `EBE_VENDOR` (never set in this process: the
    /// tests run side by side).
    fn ebe_with(&self, dir: &str, args: &[&str], vars: &[(&str, &Path)]) -> Output {
        let at = self.base.join(dir);
        std::fs::create_dir_all(&at).unwrap();
        let mut command = Command::new(EBE);
        command
            .args(args)
            .current_dir(at)
            .env("EBE_HOME", self.base.join("home"))
            .env("EBE_DAEMON_IDLE_SECS", "600");
        for (name, value) in vars {
            command.env(name, value);
        }
        command.output().unwrap()
    }

    /// A git repository in `dir` holding the package `greet` whose `hello` says `words`.
    fn repo(&self, dir: &str, words: &str) -> (PathBuf, String) {
        let work = self.base.join(dir);
        std::fs::create_dir_all(&work).unwrap();
        git(&work, &["init", "--quiet", "--initial-branch=main"]);
        commit(&work, words);
        let path = work.to_string_lossy().replace('\\', "/");
        let url = if path.starts_with('/') {
            format!("file://{path}")
        } else {
            format!("file:///{path}")
        };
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
    assert!(
        s.base.join("lib/src/lib.ebe").is_file() && s.base.join("lib/src/lib_test.ebe").is_file()
    );
    // what a coding agent working in the project is to know
    let agents = read(&s.base.join("lib/AGENTS.md"));
    assert!(agents.contains("Ebe looks like Rust but is a language of its own"), "{agents}");
    assert!(agents.contains("`ebe doc show <name>`"), "{agents}");
    let out = s.ebe("lib", &["test"]);
    assert!(out.status.success() && text(&out).contains("1 passed"), "{}", text(&out));
    let out = s.ebe("", &["new", "my-lib", "--lib"]);
    assert!(
        !out.status.success() && text(&out).contains("cannot name a library"),
        "{}",
        text(&out)
    );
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
    assert!(
        !out.status.success() && text(&out).contains("has an `ebe.toml` already"),
        "{}",
        text(&out)
    );
    let out = s.ebe("other-dir", &["init", "--lib"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(read(&s.base.join("other-dir/ebe.toml")).contains("name = \"other_dir\""));
    assert!(s.base.join("other-dir/src/other_dir.ebe").is_file());
}

#[test]
fn named_built_in_templates_select_the_same_starters() {
    let s = Scratch::new("built-in-templates");
    let out = s.ebe("", &["new", "app", "--template", "app"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(s.base.join("app/src/main.ebe").is_file());
    let out = s.ebe("here", &["init", "--template", "lib", "--name", "sample_lib"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(s.base.join("here/src/sample_lib_test.ebe").is_file());
    let out = s.ebe("", &["new", "conflict", "--lib", "--template", "app"]);
    assert!(!out.status.success() && !s.base.join("conflict").exists(), "{}", text(&out));
    let out = s.ebe("", &["new", "no_git", "--template", "app", "--branch", "main"]);
    assert!(!out.status.success() && !s.base.join("no_git").exists(), "{}", text(&out));
}

#[test]
fn local_templates_render_names_and_text_and_keep_assets_and_pins() {
    let s = Scratch::new("local-template");
    let source = s.base.join("starter");
    let manifest = "[package]\nname = \"starter\"\ndescription = \"From {{project_name}}\"\n";
    let main = "fn main() { println(\"Hello from {{project_name}}\"); }\n";
    let lock = "# Template lock for {{project_name}}\r\nversion = 1\r\n";
    let binary = b"\x00{{project_name}}\xff";
    write(&source.join("ebe.toml"), manifest);
    write(&source.join("ebe.lock"), lock);
    write(&source.join("src/main.ebe"), main);
    write(
        &source.join("assets/{{project_name}}/about-{{project_name}}.txt"),
        "This is {{project_name}}.\n",
    );
    std::fs::write(source.join("assets/blob"), binary).unwrap();
    write(&source.join(".git/config"), "metadata");
    write(&source.join("assets/.ebe/cache"), "cache");

    let out = s.ebe("", &["new", "app", "--template-path", "starter", "--offline"]);
    assert!(out.status.success(), "{}", text(&out));
    let app = s.base.join("app");
    assert!(read(&app.join("ebe.toml")).contains("name = \"app\"\ndescription = \"From app\""));
    assert_eq!(read(&app.join("assets/app/about-app.txt")), "This is app.\n");
    assert_eq!(std::fs::read(app.join("assets/blob")).unwrap(), binary);
    assert_eq!(read(&app.join("ebe.lock")), lock);
    assert!(!app.join(".git").exists() && !app.join("assets/.ebe").exists());
    assert_eq!(read(&source.join("src/main.ebe")), main);
    let out = s.ebe("app", &["run", "--locked", "--offline"]);
    assert!(out.status.success() && text(&out).contains("Hello from app"), "{}", text(&out));
}

#[test]
fn explicit_init_checks_collisions_before_copying() {
    let s = Scratch::new("template-collisions");
    let source = s.base.join("starter");
    write(&source.join("ebe.toml"), "[package]\nname = \"starter\"\n");
    write(&source.join("src/main.ebe"), "fn main() {}\n");
    write(&source.join("README.md"), "# {{project_name}}\n");
    let here = s.base.join("here");
    write(&here.join("src/main.ebe"), "existing");
    let out = s.ebe("here", &["init", "--template-path", "../starter"]);
    assert!(!out.status.success() && text(&out).contains("would overwrite"), "{}", text(&out));
    assert_eq!(read(&here.join("src/main.ebe")), "existing");
    assert!(!here.join("README.md").exists() && !here.join("ebe.toml").exists());

    std::fs::rename(here.join("src/main.ebe"), here.join("src/other.txt")).unwrap();
    let out = s.ebe("here", &["init", "--name", "sample", "--template-path", "../starter"]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(read(&here.join("README.md")), "# sample\n");
    assert_eq!(read(&here.join("src/other.txt")), "existing");

    write(&source.join("{{project_name}}.txt"), "first");
    write(&source.join("app.txt"), "second");
    let out = s.ebe("", &["new", "app", "--template-path", "starter"]);
    assert!(!out.status.success() && text(&out).contains("paths collide"), "{}", text(&out));
    assert!(!s.base.join("app").exists());
}

#[cfg(unix)]
#[test]
fn templates_reject_source_and_destination_links() {
    use std::os::unix::fs::symlink;

    let s = Scratch::new("template-links");
    let source = s.base.join("starter");
    let outside = s.base.join("outside");
    write(&source.join("ebe.toml"), "[package]\nname = \"starter\"\n");
    write(&outside.join("keep"), "original");
    symlink(&outside, source.join("src")).unwrap();
    let out = s.ebe("", &["new", "app", "--template-path", "starter"]);
    assert!(!out.status.success() && text(&out).contains("symbolic links"), "{}", text(&out));
    assert!(!s.base.join("app").exists());

    std::fs::remove_file(source.join("src")).unwrap();
    write(&source.join("src/main.ebe"), "fn main() {}\n");
    let here = s.base.join("here");
    std::fs::create_dir(&here).unwrap();
    symlink(&outside, here.join("src")).unwrap();
    let out = s.ebe("here", &["init", "--template-path", "../starter"]);
    assert!(!out.status.success() && text(&out).contains("would overwrite"), "{}", text(&out));
    assert!(!outside.join("main.ebe").exists() && !here.join("ebe.toml").exists());
}

#[test]
fn git_templates_select_refs_and_preserve_pinned_dependencies() {
    let s = Scratch::new("git-template");
    let (dependency, dependency_url) = s.repo("message-repo", "pinned greeting");
    let (repo, url) = s.repo("starter-repo", "root package");
    let template_dir = "starters/sample";
    let source = repo.join(template_dir);
    write(
        &source.join("ebe.toml"),
        &format!(
            "[package]\nname = \"starter\"\n\n[dependencies]\ngreet = {{ git = \"{dependency_url}\", branch = \"main\" }}\n"
        ),
    );
    write(&source.join("src/main.ebe"), USE_GREET);
    write(&source.join(".gitignore"), ".ebe/\n");
    write(&source.join(".gitattributes"), "* text=auto eol=lf\nebe.lock text eol=crlf\n");
    write(&source.join("README.md"), "Version one of {{project_name}}\n");
    let out = s.ebe("starter-repo/starters/sample", &["fetch"]);
    assert!(out.status.success(), "{}", text(&out));
    let lock = read(&source.join("ebe.lock"));
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-qm", "Add starter"]);
    let first = git(&repo, &["rev-parse", "HEAD"]);
    git(&repo, &["tag", "v1"]);
    git(&repo, &["checkout", "-qb", "release/current"]);
    write(&source.join("README.md"), "Version two of {{project_name}}\n");
    git(&repo, &["commit", "-qam", "Update starter"]);
    let second = git(&repo, &["rev-parse", "HEAD"]);
    let newer_greeting = commit(&dependency, "new greeting");
    assert!(!lock.contains(&newer_greeting), "{lock}");

    let out =
        s.ebe("", &["new", "uncached", "--template-git", &url, "--dir", template_dir, "--offline"]);
    assert!(
        !out.status.success() && text(&out).contains("`--offline` does not fetch"),
        "{}",
        text(&out)
    );
    assert!(!s.base.join("uncached").exists());

    let out = s.ebe(
        "",
        &[
            "new",
            "app",
            "--template-git",
            &url,
            "--dir",
            template_dir,
            "--branch",
            "release/current",
        ],
    );
    assert!(out.status.success() && text(&out).contains(&second), "{}", text(&out));
    let app = s.base.join("app");
    assert_eq!(read(&app.join("README.md")), "Version two of app\n");
    assert_eq!(read(&app.join("ebe.lock")), lock);
    assert!(!app.join(".ebe").exists() && !app.join(".ebe-checkout").exists());
    let out = s.ebe("app", &["run", "--offline", "--locked"]);
    assert!(out.status.success() && text(&out).contains("pinned greeting"), "{}", text(&out));

    std::fs::remove_dir_all(&repo).unwrap();
    let out = s.ebe(
        "here",
        &[
            "init",
            "--template-git",
            &url,
            "--dir",
            template_dir,
            "--rev",
            &first[..12],
            "--offline",
        ],
    );
    assert!(out.status.success() && text(&out).contains(&first), "{}", text(&out));
    assert_eq!(read(&s.base.join("here/README.md")), "Version one of here\n");
    let out = s.ebe(
        "",
        &[
            "new",
            "tagged",
            "--template-git",
            &url,
            "--dir",
            template_dir,
            "--tag",
            "v1",
            "--offline",
        ],
    );
    assert!(out.status.success() && text(&out).contains(&first), "{}", text(&out));
    let out = s.ebe(
        "",
        &[
            "new",
            "cached",
            "--template-git",
            &url,
            "--dir",
            template_dir,
            "--branch",
            "release/current",
            "--offline",
        ],
    );
    assert!(out.status.success() && text(&out).contains(&second), "{}", text(&out));
}

#[test]
fn creating_a_template_project_defers_dependency_resolution() {
    let s = Scratch::new("template-defer");
    write(
        &s.base.join("starter/ebe.toml"),
        "[package]\nname = \"starter\"\n[dependencies]\ngreet = { git = \"file:///missing-synthetic-repository\", branch = \"main\" }\n",
    );
    let out = s.ebe("", &["new", "app", "--template-path", "starter", "--offline"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(!s.base.join("app/ebe.lock").exists());
    let out = s.ebe("app", &["fetch", "--offline"]);
    assert!(
        !out.status.success() && text(&out).contains("`--offline` does not fetch"),
        "{}",
        text(&out)
    );
}

#[test]
fn add_declares_a_path_dependency() {
    let s = Scratch::new("addpath");
    assert!(s.ebe("", &["new", "app"]).status.success());
    assert!(s.ebe("", &["new", "lib", "--lib"]).status.success());
    write(
        &s.base.join("app/src/main.ebe"),
        "use lib;\n\nfn main() {\n    println(\"{}\", lib::greet(\"you\"));\n}\n",
    );
    // the path is given from where the command runs, and written from the project
    let out = s.ebe("app/src", &["add", "../../lib"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("Added `lib` from ../lib"), "{}", text(&out));
    assert!(
        read(&s.base.join("app/ebe.toml")).contains("lib = { path = \"../lib\" }"),
        "{}",
        read(&s.base.join("app/ebe.toml"))
    );
    let out = s.ebe("app", &["run"]);
    assert!(text(&out).contains("Hello, you!"), "{}", text(&out));
    let out = s.ebe("app", &["add", "../lib", "--name", "other"]);
    assert!(
        !out.status.success() && text(&out).contains("has to be called as its package is"),
        "{}",
        text(&out)
    );
    let out = s.ebe("app", &["tree"]);
    assert_eq!(text(&out), "app\n└── lib ../lib\n");
}

/// `ebe tree` fails when a dependency is missing or the dependencies go in a circle: it
/// printed the errors and exited with success. A build names a cycle as `ebe tree` does, by
/// its packages in order, where it gave one directory with `..` in it.
#[test]
fn tree_fails_when_it_reports_an_error() {
    let s = Scratch::new("tree-errors");
    let package = |name: &str, dependencies: &str| {
        write(
            &s.base.join(name).join("ebe.toml"),
            &format!("[package]\nname = \"{name}\"\n\n[dependencies]\n{dependencies}"),
        );
        let source =
            if name == "app" { "src/main.ebe".to_string() } else { format!("src/{name}.ebe") };
        write(
            &s.base.join(name).join(source),
            if name == "app" { "fn main() {}\n" } else { "pub fn here() {}\n" },
        );
    };
    package("app", "a = { path = \"../a\" }\ngone = { path = \"../gone\" }\n");
    package("a", "b = { path = \"../b\" }\n");
    package("b", "");
    let out = s.ebe("app", &["tree"]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(
        String::from_utf8_lossy(&out.stdout)
            .starts_with("app\n├── a ../a\n│   └── b ../b\n└── gone ../gone\n"),
        "{}",
        text(&out)
    );
    let errors = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(errors.contains("dependency `gone`: directory `../gone` does not exist"), "{errors}");
    // one cause, one error: not also that `gone` has no default features
    assert_eq!(errors.lines().filter(|line| line.starts_with("error in ")).count(), 1, "{errors}");
    let out = s.ebe("app", &["build"]);
    let errors = text(&out);
    assert!(
        !out.status.success()
            && errors.contains("ebe.toml:6:1")
            && !errors.contains("is not a dependency"),
        "{errors}"
    );

    package("app", "a = { path = \"../a\" }\n");
    let out = s.ebe("app", &["tree"]);
    assert_eq!(
        (out.status.code(), text(&out).as_str()),
        (Some(0), "app\n└── a ../a\n    └── b ../b\n")
    );
    package("b", "a = { path = \"../a\" }\n");
    let out = s.ebe("app", &["tree"]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(text(&out).contains("dependency cycle: a -> b -> a"), "{}", text(&out));
    let out = s.ebe("app", &["build"]);
    assert!(
        !out.status.success() && text(&out).contains("dependency cycle: a -> b -> a"),
        "{}",
        text(&out)
    );
    assert!(!text(&out).contains("cyclic dependency involving"), "{}", text(&out));
}

#[test]
fn vendor_dependencies_come_with_the_compiler() {
    let s = Scratch::new("vendor");
    // a vendor directory of our own: `loud` uses `greet` by a path beside it, as vendor
    // packages do
    let vendor = s.base.join("vendor");
    write(&vendor.join("greet/ebe.toml"), "[package]\nname = \"greet\"\n");
    write(
        &vendor.join("greet/src/greet.ebe"),
        "pub fn hello() -> str {\n    \"from the vendor\"\n}\n",
    );
    write(
        &vendor.join("loud/ebe.toml"),
        "[package]\nname = \"loud\"\n\n[dependencies]\ngreet = { path = \"../greet\" }\n",
    );
    write(
        &vendor.join("loud/src/loud.ebe"),
        "use greet;\n\npub fn shout() -> String {\n    format(\"{}!\", greet::hello())\n}\n",
    );
    let env: &[(&str, &Path)] = &[("EBE_VENDOR", &vendor)];
    assert!(s.ebe("", &["new", "app"]).status.success());
    write(
        &s.base.join("app/src/main.ebe"),
        "use greet;\nuse loud;\n\nfn main() {\n    println(\"{} {}\", greet::hello(), loud::shout());\n}\n",
    );
    for name in ["greet", "loud"] {
        let out = s.ebe_with("app", &["add", name, "--vendor"], env);
        assert!(out.status.success(), "{}", text(&out));
        assert!(
            text(&out)
                .contains(&format!("Added `{name}` from the vendor packages (from EBE_VENDOR)")),
            "{}",
            text(&out)
        );
    }
    let manifest = read(&s.base.join("app/ebe.toml"));
    assert!(
        manifest.contains("greet = { vendor = true }")
            && manifest.contains("loud = { vendor = true }"),
        "{manifest}"
    );
    // the project's `greet` and `loud`'s `../greet` are the same package
    let out = s.ebe_with("app", &["run"], env);
    assert!(text(&out).contains("from the vendor from the vendor!"), "{}", text(&out));
    assert!(!s.base.join("app/ebe.lock").exists(), "vendor dependencies are not pinned");
    let out = s.ebe_with("app", &["tree"], env);
    assert_eq!(
        text(&out),
        "app\n├── greet (vendor)\n└── loud (vendor)\n    └── greet ../greet (*)\n"
    );

    let out = s.ebe_with("app", &["add", "nope", "--vendor"], env);
    assert!(
        !out.status.success()
            && text(&out).contains("no vendor package `nope`")
            && text(&out).contains("greet, loud"),
        "{}",
        text(&out)
    );
    let out = s.ebe_with("app", &["add", "greet"], env);
    assert!(
        !out.status.success() && text(&out).contains("`ebe add greet --vendor`"),
        "{}",
        text(&out)
    );
    let out = s.ebe_with("app", &["add", "greet", "--vendor", "--tag", "v1"], env);
    assert!(!out.status.success(), "{}", text(&out));
    // the daemon and the command may not share a directory, so a relative path is refused
    let out = s.ebe_with("app", &["check"], &[("EBE_VENDOR", Path::new("vendor"))]);
    assert!(
        !out.status.success() && text(&out).contains("EBE_VENDOR has to be an absolute path"),
        "{}",
        text(&out)
    );
    let out = s.ebe_with("app", &["doctor"], env);
    assert!(
        text(&out).contains("2 packages in") && text(&out).contains("from EBE_VENDOR"),
        "{}",
        text(&out)
    );

    // an `ebe` built from a checkout of the repository finds the checkout's packages
    let out = s.ebe("app", &["add", "gltf", "--vendor"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("from the checkout this `ebe` was built from"), "{}", text(&out));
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
    assert!(
        manifest.contains(&format!("greet = {{ git = \"{url}\", branch = \"main\" }}")),
        "{manifest}"
    );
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
    assert!(
        !out.status.success() && text(&out).contains("no git dependency called `nope`"),
        "{}",
        text(&out)
    );
    let out = s.ebe("app", &["tree"]);
    assert!(
        text(&out).contains(&format!("└── greet {url} (branch main, {})", &second[..12])),
        "{}",
        text(&out)
    );
}

#[test]
fn failed_git_adds_and_updates_leave_the_manifest_and_pins_intact() {
    let s = Scratch::new("safe-git-workflow");
    let (repo, url) = s.repo("starter-repo", "first");
    let first = git(&repo, &["rev-parse", "HEAD"]);
    git(&repo, &["branch", "release/current"]);
    git(&repo, &["tag", "v1"]);
    git(&repo, &["symbolic-ref", "HEAD", "refs/heads/unset"]);
    let out = s.ebe("", &["new", "app"]);
    assert!(out.status.success(), "{}", text(&out));
    let app = s.base.join("app");
    let original = format!(
        "[package]\nname = \"app\"\n\n[dependencies.greet]\ngit = \"{url}\"\nbranch = \"release/current\"\noptional = true\ndefault-features = false\nfeatures = [\"extra\"]\n\n[dependencies.starter_repo]\npath = \"../local\"\n"
    );
    write(&s.base.join("local/ebe.toml"), "[package]\nname = \"starter_repo\"\n");
    write(&app.join("ebe.toml"), &original);
    let out = s.ebe("app", &["fetch"]);
    assert!(out.status.success(), "{}", text(&out));
    let old_lock = read(&app.join("ebe.lock"));
    assert!(old_lock.contains(&first), "{old_lock}");
    git(&repo, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    let second = commit(&repo, "second");
    git(&repo, &["branch", "-f", "release/current", &second]);

    let failures = [
        (vec!["add", &url, "--branch", "missing"], "has no branch missing"),
        (
            vec!["add", &url, "--rev", &first, "--name", "wrong"],
            "the selected package is called `greet`",
        ),
        (
            vec!["add", &url, "--rev", &first, "--dir", "missing"],
            "cannot open repository directory",
        ),
        (vec!["add", &url, "--rev", &first, "--dir", "../outside"], "inside the repository"),
        (vec!["add", &url, "--rev", &first, "--locked"], "not pinned in ebe.lock"),
        (vec!["update", "greet", "missing"], "no git dependency called `missing`"),
    ];
    for (args, error) in failures {
        let out = s.ebe("app", &args);
        assert!(!out.status.success() && text(&out).contains(error), "{}", text(&out));
        assert_eq!(read(&app.join("ebe.toml")), original);
        assert_eq!(read(&app.join("ebe.lock")), old_lock);
    }
    let invalid = original.replace("release/current", "release..current");
    write(&app.join("ebe.toml"), &invalid);
    let out = s.ebe("app", &["fetch"]);
    assert!(!out.status.success() && text(&out).contains("invalid git selector"), "{}", text(&out));
    assert_eq!(read(&app.join("ebe.toml")), invalid);
    assert_eq!(read(&app.join("ebe.lock")), old_lock);
    write(&app.join("ebe.toml"), &original);

    // The pinned commit remains usable offline after the branch has been deleted.
    git(&repo, &["branch", "-D", "release/current"]);
    let out = s.ebe("app", &["update", "greet"]);
    assert!(
        !out.status.success() && text(&out).contains("has no branch release/current"),
        "{}",
        text(&out)
    );
    assert_eq!(read(&app.join("ebe.lock")), old_lock);
    git(&repo, &["tag", "-d", "v1"]);
    let out = s.ebe("app", &["add", &url, "--tag", "v1"]);
    assert!(!out.status.success() && text(&out).contains("has no tag v1"), "{}", text(&out));
    assert_eq!(read(&app.join("ebe.toml")), original);
    assert_eq!(read(&app.join("ebe.lock")), old_lock);
    let out = s.ebe("app", &["fetch", "--offline", "--locked"]);
    assert!(out.status.success(), "{}", text(&out));

    let out = s.ebe("app", &["add", &url, "--rev", &first[..12]]);
    assert!(out.status.success(), "{}", text(&out));
    let manifest = read(&app.join("ebe.toml"));
    assert!(
        manifest.contains("optional = true\ndefault-features = false\nfeatures = [\"extra\"]"),
        "{manifest}"
    );
    assert!(manifest.contains("[dependencies.starter_repo]\npath = \"../local\""), "{manifest}");
    assert!(
        manifest.contains(&format!("rev = \"{}\"", &first[..12])) && !manifest.contains("branch"),
        "{manifest}"
    );
    let rev_lock = read(&app.join("ebe.lock"));
    let out = s.ebe("app", &["add", &url, "--rev", &first[..12], "--offline", "--locked"]);
    assert!(out.status.success(), "{}", text(&out));
    let out = s.ebe("app", &["update", "greet"]);
    assert!(out.status.success() && text(&out).contains("up to date"), "{}", text(&out));
    assert!(rev_lock.contains(&first) && !rev_lock.contains(&second), "{rev_lock}");
    assert_eq!(read(&app.join("ebe.lock")), rev_lock);
}

#[test]
fn a_failed_branch_refresh_rejects_a_commit_without_a_package() {
    let s = Scratch::new("missing-git-manifest");
    let (repo, url) = s.repo("starter-repo", "first");
    let out = s.ebe("", &["new", "app"]);
    assert!(out.status.success(), "{}", text(&out));
    let out = s.ebe("app", &["add", &url, "--branch", "main"]);
    assert!(out.status.success(), "{}", text(&out));
    let app = s.base.join("app");
    let manifest = read(&app.join("ebe.toml"));
    let lock = read(&app.join("ebe.lock"));
    git(&repo, &["rm", "ebe.toml"]);
    git(&repo, &["commit", "-qm", "Remove package manifest"]);
    let out = s.ebe("app", &["update"]);
    assert!(
        !out.status.success() && text(&out).contains("no readable package manifest"),
        "{}",
        text(&out)
    );
    assert_eq!(read(&app.join("ebe.toml")), manifest);
    assert_eq!(read(&app.join("ebe.lock")), lock);
}

#[test]
fn concurrent_adds_keep_both_edits_and_pins() {
    let s = Scratch::new("concurrent-git-adds");
    let (_, greet) = s.repo("greet-repo", "hello");
    let (second, other) = s.repo("other-repo", "hi");
    write(&second.join("ebe.toml"), "[package]\nname = \"other\"\n");
    git(&second, &["commit", "-qam", "Name the second package"]);
    let out = s.ebe("", &["new", "app"]);
    assert!(out.status.success(), "{}", text(&out));
    std::thread::scope(|scope| {
        let first = scope.spawn(|| s.ebe("app", &["add", &greet]));
        let second = s.ebe("app", &["add", &other]);
        let first = first.join().unwrap();
        assert!(
            first.status.success() && second.status.success(),
            "{}{}",
            text(&first),
            text(&second)
        );
    });
    let manifest = read(&s.base.join("app/ebe.toml"));
    let lock = read(&s.base.join("app/ebe.lock"));
    assert!(manifest.contains("greet =") && manifest.contains("other ="), "{manifest}");
    assert!(lock.contains("name = \"greet\"") && lock.contains("name = \"other\""), "{lock}");
    let out = s.ebe("app", &["fetch", "--offline", "--locked"]);
    assert!(out.status.success(), "{}", text(&out));
}

#[test]
fn interrupted_dependency_edits_recover_before_fetch_and_clean() {
    let s = Scratch::new("recover-git-edit");
    let (repo, url) = s.repo("greet-repo", "hello");
    let rev = git(&repo, &["rev-parse", "HEAD"]);
    let out = s.ebe("", &["new", "app"]);
    assert!(out.status.success(), "{}", text(&out));
    let out = s.ebe("app", &["add", &url, "--branch", "main"]);
    assert!(out.status.success(), "{}", text(&out));
    let app = s.base.join("app");
    let manifest = app.join("ebe.toml");
    let pins = app.join("ebe.lock");
    let old_manifest = read(&manifest);
    let old_lock = read(&pins);
    let out = s.ebe("app", &["add", &url, "--rev", &rev]);
    assert!(out.status.success(), "{}", text(&out));
    let new_manifest = read(&manifest);
    let new_lock = read(&pins);
    let journal = app.join(".ebe/dependencies-edit.toml");
    let mut pending = toml_edit::DocumentMut::new();
    pending["manifest"] = toml_edit::value(&new_manifest);
    pending["previous_lock"] = toml_edit::value(&old_lock);
    let pending = pending.to_string();

    // Both files were installed, but the writer was interrupted before deleting its journal.
    write(&journal, &pending);
    let out = s.ebe("app", &["fetch", "--offline", "--locked"]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(read(&pins), new_lock);
    assert!(!journal.exists());

    // The writer installed the pins and was interrupted before publishing the manifest.
    write(&manifest, &old_manifest);
    write(&journal, &pending);
    let out = s.ebe("app", &["clean"]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(read(&manifest), old_manifest);
    assert_eq!(read(&pins), old_lock);
    assert!(!journal.exists());
    let out = s.ebe("app", &["fetch", "--offline", "--locked"]);
    assert!(out.status.success(), "{}", text(&out));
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
    assert!(
        String::from_utf8_lossy(&out.stderr).starts_with("<stdin>:3: error:"),
        "{}",
        text(&out)
    );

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
    assert!(
        script.contains("_ebe") && script.contains("fetch") && script.contains("--offline"),
        "{script}"
    );
    assert!(s.ebe("", &["completions", "zsh"]).status.success());
}
