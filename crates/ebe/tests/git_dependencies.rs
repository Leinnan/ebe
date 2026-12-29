//! Git dependencies: fetching them from `file://` repositories into a `$EBE_HOME` of each
//! test, pinning them in `ebe.lock`, and what happens when they cannot be fetched.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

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

/// A directory of its own for one test: repositories, the project and `$EBE_HOME`.
struct Scratch {
    base: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Scratch {
        let base = std::env::temp_dir().join(format!("ebe-git-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        Scratch { base: dunce::canonicalize(base).unwrap() }
    }

    fn home(&self) -> PathBuf {
        self.base.join("home")
    }

    /// A repository holding the package `greet`, whose `hello` says `words`, at `dir` inside
    /// it; one commit, tagged `v1`.
    fn repo(&self, name: &str, dir: &str, words: &str) -> Repo {
        let work = self.base.join(name);
        std::fs::create_dir_all(&work).unwrap();
        git(&work, &["init", "--quiet", "--initial-branch=main"]);
        let repo = Repo { work, dir: dir.to_string() };
        repo.commit(words);
        git(&repo.work, &["tag", "v1"]);
        repo
    }

    fn project(&self, dependency: &str) -> Project {
        let root = self.base.join("app");
        write(
            &root.join("ebe.toml"),
            &format!("[package]\nname = \"app\"\n\n[dependencies]\ngreet = {dependency}\n"),
        );
        write(
            &root.join("src/main.ebe"),
            "use greet;\n\nfn main() {\n    println(\"{}\", greet::hello());\n}\n",
        );
        Project { root, home: self.home() }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let app = self.base.join("app");
        if app.is_dir() {
            let _ = Command::new(EBE)
                .args(["daemon", "stop", "--all"])
                .current_dir(&app)
                .env("EBE_HOME", self.home())
                .output();
        }
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

struct Repo {
    work: PathBuf,
    dir: String,
}

impl Repo {
    fn url(&self) -> String {
        let path = self.work.to_string_lossy().replace('\\', "/");
        if path.starts_with('/') { format!("file://{path}") } else { format!("file:///{path}") }
    }

    /// Commit a version of the package whose `hello` says `words`; its commit.
    fn commit(&self, words: &str) -> String {
        let at = if self.dir.is_empty() { self.work.clone() } else { self.work.join(&self.dir) };
        write(&at.join("ebe.toml"), "[package]\nname = \"greet\"\n");
        write(
            &at.join("src/greet.ebe"),
            &format!("pub fn hello() -> str {{\n    \"{words}\"\n}}\n"),
        );
        git(&self.work, &["add", "-A"]);
        git(&self.work, &["commit", "--quiet", "-m", words]);
        git(&self.work, &["rev-parse", "HEAD"])
    }
}

struct Project {
    root: PathBuf,
    home: PathBuf,
}

impl Project {
    fn ebe(&self, args: &[&str]) -> Output {
        Command::new(EBE)
            .args(args)
            .current_dir(&self.root)
            .env("EBE_HOME", &self.home)
            .env("EBE_DAEMON_IDLE_SECS", "600")
            .output()
            .unwrap()
    }

    fn lock(&self) -> String {
        std::fs::read_to_string(self.root.join("ebe.lock")).unwrap_or_default()
    }
}

fn text(out: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

#[test]
fn a_git_dependency_is_fetched_pinned_and_used() {
    let scratch = Scratch::new("pinned");
    let repo = scratch.repo("greet", "", "hello from v1");
    let first = git(&repo.work, &["rev-parse", "HEAD"]);
    let project = scratch.project(&format!("{{ git = \"{}\", branch = \"main\" }}", repo.url()));

    let out = project.ebe(&["run"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("Fetched greet"), "{}", text(&out));
    assert!(text(&out).contains("hello from v1"), "{}", text(&out));
    let lock = project.lock();
    assert!(lock.contains(&first) && lock.contains("ref = \"branch main\""), "{lock}");

    // a new commit on the branch changes nothing while the lock file pins the old one
    repo.commit("hello from v2");
    let out = project.ebe(&["run"]);
    assert!(
        text(&out).contains("hello from v1") && !text(&out).contains("Fetched"),
        "{}",
        text(&out)
    );
    let out = project.ebe(&["fetch"]);
    assert!(text(&out).contains("Every git dependency is fetched"), "{}", text(&out));

    // without the pin, the branch is resolved again
    std::fs::remove_file(project.root.join("ebe.lock")).unwrap();
    let out = project.ebe(&["run"]);
    assert!(text(&out).contains("hello from v2"), "{}", text(&out));
    assert!(!project.lock().contains(&first));
}

/// The files of a checkout are compared with the hash in `ebe.lock` by `--locked` and by
/// `ebe fetch`: one that was edited is restored.
#[test]
fn a_changed_checkout_is_restored_by_locked_and_fetch() {
    let scratch = Scratch::new("restored");
    let repo = scratch.repo("greet", "", "hello from v1");
    let project = scratch.project(&format!("{{ git = \"{}\", tag = \"v1\" }}", repo.url()));
    let out = project.ebe(&["run"]);
    assert!(text(&out).contains("hello from v1"), "{}", text(&out));

    let edit = || {
        let checkouts = scratch.home().join("git/checkouts");
        let mut found = Vec::new();
        for repo in std::fs::read_dir(&checkouts).unwrap() {
            for commit in std::fs::read_dir(repo.unwrap().path()).unwrap() {
                found.push(commit.unwrap().path().join("src/greet.ebe"));
            }
        }
        assert_eq!(found.len(), 1, "{found:?}");
        let source = std::fs::read_to_string(&found[0]).unwrap();
        std::fs::write(&found[0], source.replace("hello from v1", "edited")).unwrap();
    };
    // `--locked` compares, and restores
    edit();
    let out = project.ebe(&["--locked", "run"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("Restored greet ")
            && text(&out).contains("its files differed from ebe.lock"),
        "{}",
        text(&out)
    );
    assert!(text(&out).contains("hello from v1"), "{}", text(&out));
    // and so does `ebe fetch`
    edit();
    let out = project.ebe(&["fetch"]);
    assert!(text(&out).contains("Restored greet "), "{}", text(&out));
    let out = project.ebe(&["run"]);
    assert!(
        text(&out).contains("hello from v1") && !text(&out).contains("Restored"),
        "{}",
        text(&out)
    );
    let out = project.ebe(&["fetch"]);
    assert!(
        !text(&out).contains("Restored") && text(&out).contains("Every git dependency is fetched"),
        "{}",
        text(&out)
    );
}

#[test]
fn tags_revisions_and_directories_inside_a_repository() {
    let scratch = Scratch::new("refs");
    let repo = scratch.repo("mono", "packages/greet", "tagged");
    let tagged = git(&repo.work, &["rev-parse", "HEAD"]);
    let later = repo.commit("later");
    let project = scratch.project(&format!(
        "{{ git = \"{}\", tag = \"v1\", dir = \"packages/greet\" }}",
        repo.url()
    ));
    let out = project.ebe(&["run"]);
    assert!(text(&out).contains("tagged"), "{}", text(&out));
    assert!(project.lock().contains(&tagged));

    // the same package at a commit named by its hash
    let project = scratch.project(&format!(
        "{{ git = \"{}\", rev = \"{}\", dir = \"packages/greet\" }}",
        repo.url(),
        &later[..10]
    ));
    let out = project.ebe(&["run"]);
    assert!(text(&out).contains("later"), "{}", text(&out));
    assert!(
        project.lock().contains(&later)
            && project.lock().contains(&format!("rev {}", &later[..10]))
    );
}

#[test]
fn offline_and_locked_builds_say_what_is_missing() {
    let scratch = Scratch::new("offline");
    let repo = scratch.repo("greet", "", "hi");
    let project = scratch.project(&format!("{{ git = \"{}\", tag = \"v1\" }}", repo.url()));

    let out = project.ebe(&["build", "--offline"]);
    assert!(!out.status.success());
    assert!(text(&out).contains("`--offline` does not fetch"), "{}", text(&out));
    let out = project.ebe(&["build", "--locked"]);
    assert!(!out.status.success());
    assert!(text(&out).contains("not pinned in ebe.lock"), "{}", text(&out));
    assert!(!project.root.join("ebe.lock").exists());

    // once fetched, both work without the repository
    let out = project.ebe(&["fetch"]);
    assert!(out.status.success(), "{}", text(&out));
    std::fs::remove_dir_all(&repo.work).unwrap();
    let out = project.ebe(&["run", "--offline", "--locked"]);
    assert!(out.status.success() && text(&out).contains("hi"), "{}", text(&out));
}

#[test]
fn a_git_dev_dependency_is_fetched_and_pinned_too() {
    let scratch = Scratch::new("dev");
    let repo = scratch.repo("greet", "", "hi");
    let root = scratch.base.join("app");
    write(
        &root.join("ebe.toml"),
        &format!(
            "[package]\nname = \"app\"\n\n[dev-dependencies]\ngreet = {{ git = \"{}\", tag = \"v1\" }}\n",
            repo.url()
        ),
    );
    write(&root.join("src/main.ebe"), "fn main() {\n    println(\"app\");\n}\n");
    let project = Project { root, home: scratch.home() };
    let out = project.ebe(&["fetch"]);
    assert!(out.status.success() && text(&out).contains("Fetched greet"), "{}", text(&out));
    assert!(
        project.lock().contains(&git(&repo.work, &["rev-parse", "HEAD"])),
        "{}",
        project.lock()
    );
    // found where the lock file says, with nothing to complain about
    let out = project.ebe(&["check"]);
    assert!(out.status.success(), "{}", text(&out));
}

#[test]
fn a_dependency_that_is_not_fetched_is_an_error_in_the_manifest() {
    let scratch = Scratch::new("unfetched");
    let repo = scratch.repo("greet", "", "hi");
    let project = scratch.project(&format!("{{ git = \"{}\" }}", repo.url()));
    // what the daemon sees when nothing fetched the dependency: it never fetches itself
    let ws = ebe_engine::Workspace::load(&project.root).unwrap();
    let errors: Vec<String> = ws.errors.iter().map(|(_, e)| e.clone()).collect();
    assert!(errors.iter().any(|e| e.contains("is not fetched yet; run `ebe fetch`")), "{errors:?}");
}

#[test]
fn a_dependency_says_where_it_comes_from_once() {
    let scratch = Scratch::new("manifest");
    let project = scratch.project("{ path = \"x\", git = \"y\" }");
    let out = project.ebe(&["check"]);
    assert!(text(&out).contains("from a `path` or from `git`, not both"), "{}", text(&out));
    let project = scratch.project("{ git = \"y\", tag = \"a\", branch = \"b\" }");
    let out = project.ebe(&["check"]);
    assert!(text(&out).contains("one of `branch`, `tag` and `rev`"), "{}", text(&out));
    let project = scratch.project("{ path = \"x\", dir = \"y\" }");
    let out = project.ebe(&["check"]);
    assert!(text(&out).contains("are for a `git` dependency"), "{}", text(&out));
}
