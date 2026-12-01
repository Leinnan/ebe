//! Every example in this repository checks without errors, and so does every vendored
//! package, through the examples that use it; the examples that need no C library build.
//!
//! Each example is checked from a copy of its manifest and sources in a temporary directory,
//! with its path dependencies pointed at this repository, so these tests never touch the
//! `.ebe` directory of a project or compete with a daemon serving it. The lists come from
//! the disk: a new example or package is covered without a change here. (A vendored package
//! names its own packages through its name, `use sdl3_ttf::sys;`, so it is checked as the
//! dependency it is made to be, not as a project of its own.)

mod common;

use std::path::{Path, PathBuf};

use common::{Workspace, render};
use ebe_engine::{BuildOptions, Severity, View};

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
    if let Some(toml::Value::Table(deps)) = doc.get_mut("dependencies") {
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
        }
    }
}

/// A copy of a project's manifest and sources. Native C sources stay where they are: the
/// copy is only checked or built when it has none.
fn copy(project: &Path) -> Workspace {
    let ws = Workspace::with_manifest(&manifest(project), &[]);
    std::fs::remove_dir_all(ws.path("src")).unwrap();
    copy_sources(&project.join("src"), "src", &ws);
    // what a program reads at run time, such as a font, sits beside its sources
    for extra in ["assets", "native"] {
        if project.join(extra).exists() {
            symlink_dir(&project.join(extra), &ws.path(extra));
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

/// The errors of checking `project`, one line each, and the files that were checked.
fn errors(project: &Path) -> (Vec<String>, Vec<PathBuf>) {
    let ws = copy(project);
    let engine = ws.engine();
    let diagnostics = engine.diagnostics(View::Disk);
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
    for project in projects("examples") {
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
