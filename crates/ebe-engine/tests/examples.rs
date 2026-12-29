//! Every example in this repository checks without errors, and so does every vendored
//! package, through the examples that use it; the examples that need no C library build.
//!
//! The examples of a vendored package (`vendor/<pkg>/examples/`) are checked with the
//! package, in place, by an engine with a build id of its own: its cache sits apart from a
//! daemon's under `.ebe/builds/`, and is removed after. The projects of the top-level
//! `examples/`, which use only the core library, are checked from a copy in a temporary
//! directory. The lists come from the disk: a new example or package is covered without a
//! change here.

mod common;

use std::path::{Path, PathBuf};

use common::{Workspace, render};
use ebe_engine::{Bins, BuildOptions, Engine, Severity, View};

fn repo() -> PathBuf {
    dunce::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")).unwrap()
}

/// The projects (directories with an `ebe.toml`) in a directory of the repository.
fn projects(group: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(repo().join(group))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.join("ebe.toml").is_file())
        .collect();
    found.sort();
    assert!(!found.is_empty(), "no projects in {group}");
    found
}

/// The manifest of `project` with every relative `path` of a dependency made absolute.
fn manifest(project: &Path) -> String {
    let text = std::fs::read_to_string(project.join("ebe.toml")).unwrap();
    let mut doc: toml::Table = text.parse().unwrap();
    for table in ["dependencies", "dev-dependencies"] {
        let Some(toml::Value::Table(deps)) = doc.get_mut(table) else { continue };
        for (_, dep) in deps.iter_mut() {
            if let Some(toml::Value::String(path)) = dep.get_mut("path") {
                let absolute = dunce::canonicalize(project.join(&*path)).unwrap();
                *path = absolute.display().to_string();
            }
        }
    }
    toml::to_string(&doc).unwrap()
}

/// Copy the sources under `from` into `ws`, as `prefix/...`.
fn copy_sources(from: &Path, prefix: &str, ws: &Workspace) {
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let name = format!("{prefix}/{}", entry.file_name().to_string_lossy());
        if entry.file_type().unwrap().is_dir() {
            copy_sources(&path, &name, ws);
        } else if path.extension().is_some_and(|e| e == "ebe") {
            ws.write(&name, &std::fs::read_to_string(&path).unwrap());
        } else {
            // what a source includes (`include_str("quest.lua")`)
            let to = ws.path(&name);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::copy(&path, to).unwrap();
        }
    }
}

/// A copy of a project's manifest and sources. Native C sources stay where they are: the
/// copy is only checked or built when it has none.
fn copy(project: &Path) -> Workspace {
    let ws = Workspace::with_manifest(&manifest(project), &[]);
    std::fs::remove_dir_all(ws.path("src")).unwrap();
    copy_sources(&project.join("src"), "src", &ws);
    // what a program reads at run time or includes, such as a font or a compiled dialogue,
    // sits in directories beside its sources
    for entry in std::fs::read_dir(project).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().to_string();
        if entry.file_type().unwrap().is_dir()
            && !["src", ".ebe", "target"].contains(&name.as_str())
            && !name.starts_with('.')
        {
            symlink_dir(&entry.path(), &ws.path(&name));
        }
    }
    ws
}

#[cfg(unix)]
fn symlink_dir(from: &Path, to: &Path) {
    std::os::unix::fs::symlink(from, to).unwrap();
}

#[cfg(windows)]
fn symlink_dir(from: &Path, to: &Path) {
    // a junction needs no special rights, unlike a symbolic link
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(to)
        .arg(from)
        .output()
        .unwrap()
        .status;
    assert!(status.success());
}

/// An engine for a vendored package in place, with a cache of its own that goes away with it.
struct InPlace {
    engine: Option<Engine>,
    state: PathBuf,
}

impl InPlace {
    fn open(package: &Path) -> InPlace {
        // tests run side by side, and two may open the same package
        static OPENED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = OPENED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = format!("examples-test-{}-{n}", std::process::id());
        let engine = Engine::open_with(package, &id).unwrap();
        InPlace { engine: Some(engine), state: package.join(".ebe").join("builds").join(id) }
    }

    fn engine(&self) -> &Engine {
        self.engine.as_ref().unwrap()
    }
}

impl Drop for InPlace {
    fn drop(&mut self) {
        drop(self.engine.take());
        let _ = std::fs::remove_dir_all(&self.state);
    }
}

/// The errors of checking `project`, one line each, and the files that were checked: a
/// vendored package with its examples in place, any other project from a copy.
fn errors(project: &Path) -> (Vec<String>, Vec<PathBuf>) {
    let diagnostics = if project.parent().is_some_and(|p| p.ends_with("vendor")) {
        InPlace::open(project).engine().diagnostics(View::Disk)
    } else {
        copy(project).engine().diagnostics(View::Disk)
    };
    let mut out = Vec::new();
    for (path, diags) in &diagnostics {
        for d in diags.iter().filter(|d| d.severity == Severity::Error) {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            let line = text[..(d.span.0 as usize).min(text.len())].matches('\n').count() + 1;
            out.push(format!("{}:{line}: {}", path.display(), d.message));
        }
    }
    (out, diagnostics.into_keys().collect())
}

/// Whether `project` or anything it depends on compiles C, C++ or Objective-C.
fn needs_native(project: &Path) -> bool {
    let ws = ebe_engine::Workspace::load(project).unwrap();
    assert!(ws.errors.is_empty(), "{}: {:?}", project.display(), ws.errors);
    let text = std::fs::read_to_string(project.join("ebe.toml")).unwrap();
    text.contains("[native") || ws.deps.values().any(|dep| needs_native(&dep.root))
}

#[test]
fn every_example_and_package_checks_cleanly() {
    let mut failures = Vec::new();
    let mut checked: Vec<PathBuf> = Vec::new();
    let with_examples = projects("vendor").into_iter().filter(|p| p.join("examples").is_dir());
    for project in projects("examples").into_iter().chain(with_examples) {
        let (errors, files) = errors(&project);
        if !errors.is_empty() {
            failures.push(format!("{}:\n  {}", project.display(), errors.join("\n  ")));
        }
        checked.extend(files);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    // every vendored package is used by an example, and so has been checked with it
    for package in projects("vendor") {
        let src = package.join("src");
        assert!(
            checked.iter().any(|f| f.starts_with(&src)),
            "no example uses {}, so nothing checks it; add one that does",
            package.display()
        );
    }
}

/// The examples that use only the core library build into programs.
#[test]
fn examples_without_native_code_build() {
    let mut built = Vec::new();
    for project in projects("examples").into_iter().filter(|p| !needs_native(p)) {
        let ws = copy(&project);
        let result = ws.engine().build_with(BuildOptions::default());
        assert!(
            result.output.is_some(),
            "{} does not build:\n{}{}",
            project.display(),
            render(&ws.root, &result),
            result.error.unwrap_or_default()
        );
        built.push(project.file_name().unwrap().to_string_lossy().into_owned());
    }
    for name in ["chat", "inventory", "server", "threads"] {
        assert!(built.iter().any(|b| b == name), "{name} was not built: {built:?}");
    }
}

/// `ebe run --example arena -- fight` in vendor/netcode_world: a host in one process and a
/// client in another, which finds it by discovery, connects with its key over UDP on this
/// machine, plays, and lands hits the server judges against what the client showed. It exits
/// 0 when all of that happened.
#[test]
fn a_replicated_fight_runs_across_two_processes() {
    let package = InPlace::open(&repo().join("vendor/netcode_world"));
    let result =
        package.engine().build_bins(BuildOptions::default(), &Bins::Example("arena".to_string()));
    let exe = result.output.clone().unwrap_or_else(|| {
        panic!(
            "the arena does not build:\n{}",
            render(&repo().join("vendor/netcode_world"), &result)
        )
    });
    let out = std::process::Command::new(&exe).args(["fight", "8"]).output().unwrap();
    let text =
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && text.contains("fight: as it should be"), "{text}");
}
