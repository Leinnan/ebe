//! Commands that make and change packages: `ebe new`, `ebe init`, `ebe add`, `ebe update`
//! and `ebe tree`.

use std::path::{Component, Path, PathBuf};

use ebe_engine::deps::{self, GitRef, Lock, SyncOptions};
use ebe_engine::{Source, Workspace};

/// Whether `name` can be a package's name: a dependency is imported by it, so it is an
/// identifier.
fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Whether `name` can name a program: what `valid_name` allows, and `-`.
fn valid_program_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && !name.starts_with('-')
}

fn write_new(path: &Path, text: &str) -> Result<bool, String> {
    if path.exists() {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(true)
}

/// What a new project tells the coding agents that work in it: that Ebe is not Rust, the
/// commands, and where the documentation of exactly the compiler and libraries in use is.
const AGENTS: &str = "\
# Notes for coding agents

This is an Ebe project. Ebe looks like Rust but is a language of its own: look things up
instead of guessing from Rust.

## Commands

- `ebe check`: report errors and warnings; `ebe check --format json` gives one JSON object a line.
- `ebe run`, `ebe build`: build and run the program, or only build it.
- `ebe test`: run the `#[test]` functions.
- `ebe fmt`: format the sources. Run it before you finish.

## Documentation, offline and exact

- `ebe doc show <name>` prints the documentation of one thing as Markdown:
  `ebe doc show core::Vec`, `ebe doc show core::Vec::push`, `ebe doc show core::fs`.
  It knows this project, its dependencies and the core library, as installed.
- `ebe doc --core --deps --format markdown` writes all of it to `.ebe/doc-md/` to read or search.
- The language guide: https://ebe.mevlyshkin.com/llms.txt

## Not like Rust

- Every directory under `src/` is a package, and all its files share one namespace. There
  is no `mod` and no `pub use`. Import with `use core::fs;` or `use core::fs::File;`.
- `println`, `format` and `assert_eq` are functions, not macros: `println(\"{}\", x)`.
  There are no macros at all.
- Calls into C go in an `unchecked { }` block.
- Tests are `#[test]` functions, often in a `*_test.ebe` file of the package they test.
";

/// What is wrong with `name` as the name of a library (`lib`) or a program.
fn check_name(name: &str, lib: bool) -> Result<(), String> {
    if lib && !valid_name(name) {
        return Err(format!(
            "`{name}` cannot name a library, which is imported by its name: use letters, digits and `_`"
        ));
    }
    if !lib && !valid_program_name(name) {
        return Err(format!("`{name}` is not a valid project name (use letters, digits, `_` and `-`)"));
    }
    Ok(())
}

/// Make the files of a package called `name` in `root`: a program, or with `lib` a library
/// with a function and a test of it. Files that are there already are left alone.
fn scaffold(root: &Path, name: &str, lib: bool) -> Result<(), String> {
    check_name(name, lib)?;
    write_new(&root.join("ebe.toml"), &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n"))?;
    let ignore = root.join(".gitignore");
    let current = std::fs::read_to_string(&ignore).unwrap_or_default();
    if !current.lines().any(|l| l.trim() == ".ebe/" || l.trim() == ".ebe") {
        let sep = if current.is_empty() || current.ends_with('\n') { "" } else { "\n" };
        std::fs::write(&ignore, format!("{current}{sep}.ebe/\n")).map_err(|e| e.to_string())?;
    }
    write_new(&root.join("AGENTS.md"), AGENTS)?;
    if lib {
        write_new(
            &root.join("src").join(format!("{name}.ebe")),
            "/// Says hello to `name`.\npub fn greet(name: str) -> String {\n    format(\"Hello, {}!\", name)\n}\n",
        )?;
        write_new(
            &root.join("src").join(format!("{name}_test.ebe")),
            "#[test]\nfn greets_by_name() {\n    assert_eq(greet(\"Ebe\"), \"Hello, Ebe!\");\n}\n",
        )?;
    } else {
        write_new(&root.join("src").join("main.ebe"), "fn main() {\n    println(\"Hello, world!\");\n}\n")?;
    }
    Ok(())
}

/// `ebe new <name> [--lib]`: a package in a new directory.
pub fn new_project(name: &str, lib: bool) -> Result<(), String> {
    let root = PathBuf::from(name);
    if root.exists() {
        return Err(format!("`{name}` already exists"));
    }
    check_name(name, lib)?;
    scaffold(&root, name, lib)?;
    let what = if lib { "library" } else { "project" };
    let next = if lib { "ebe test" } else { "ebe run" };
    println!("Created {what} `{name}`. Try: cd {name} && {next}");
    Ok(())
}

/// `ebe init [--lib] [--name <name>]`: make the current directory a package.
pub fn init(lib: bool, name: Option<String>) -> Result<(), String> {
    let root = std::env::current_dir().map_err(|e| e.to_string())?;
    if root.join("ebe.toml").exists() {
        return Err("this directory has an `ebe.toml` already".to_string());
    }
    let name = match name {
        Some(name) => name,
        None => {
            let dir = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if lib { dir.replace('-', "_") } else { dir }
        }
    };
    scaffold(&root, &name, lib)?;
    let what = if lib { "library" } else { "project" };
    println!("Made `{name}` an Ebe {what}.");
    Ok(())
}

/// What `ebe add` was told.
pub struct AddArgs {
    pub source: String,
    pub name: Option<String>,
    pub branch: Option<String>,
    pub tag: Option<String>,
    pub rev: Option<String>,
    pub dir: Option<String>,
}

fn looks_like_git(source: &str) -> bool {
    source.contains("://") || source.starts_with("git@") || source.ends_with(".git")
}

/// `target` as a path from `base`, both absolute: `../lib/x`.
fn relative(target: &Path, base: &Path) -> PathBuf {
    let t: Vec<Component> = target.components().collect();
    let b: Vec<Component> = base.components().collect();
    let common = t.iter().zip(&b).take_while(|(x, y)| x == y).count();
    if common == 0 {
        return target.to_path_buf();
    }
    let mut out = PathBuf::new();
    for _ in common..b.len() {
        out.push("..");
    }
    for c in &t[common..] {
        out.push(c.as_os_str());
    }
    if out.as_os_str().is_empty() { PathBuf::from(".") } else { out }
}

/// A path as `ebe.toml` writes it: with `/`.
fn toml_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Write the dependency `name` into the project's manifest, keeping the rest of it as it is.
fn write_dependency(root: &Path, name: &str, entry: toml_edit::InlineTable, replace: Option<&str>) -> Result<bool, String> {
    let path = root.join("ebe.toml");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("invalid {}: {e}", path.display()))?;
    if !doc.contains_key("dependencies") {
        doc["dependencies"] = toml_edit::table();
    }
    let table = doc["dependencies"].as_table_mut().ok_or("`dependencies` in ebe.toml is not a table")?;
    if let Some(old) = replace {
        table.remove(old);
    }
    let existed = table.contains_key(name);
    table[name] = toml_edit::value(entry);
    std::fs::write(&path, doc.to_string()).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(existed)
}

/// `ebe add`: declare a dependency on a package in a directory or a git repository, and
/// fetch it.
pub fn add(root: &Path, args: AddArgs, offline: bool, prompt: bool) -> Result<(), String> {
    let refs = [&args.branch, &args.tag, &args.rev].iter().filter(|r| r.is_some()).count();
    if refs > 1 {
        return Err("give one of `--branch`, `--tag` and `--rev`".to_string());
    }
    if let Some(name) = &args.name
        && !valid_name(name)
    {
        return Err(format!("`{name}` cannot name a dependency: use letters, digits and `_`"));
    }
    let mut entry = toml_edit::InlineTable::new();
    if looks_like_git(&args.source) {
        entry.insert("git", args.source.clone().into());
        if let Some(b) = &args.branch {
            entry.insert("branch", b.clone().into());
        }
        if let Some(t) = &args.tag {
            entry.insert("tag", t.clone().into());
        }
        if let Some(r) = &args.rev {
            entry.insert("rev", r.clone().into());
        }
        if let Some(d) = &args.dir {
            entry.insert("dir", d.clone().into());
        }
        // a first guess at the name, from the address, until the package says its own
        let guess = args.name.clone().unwrap_or_else(|| {
            let tail = args.dir.as_deref().unwrap_or(&args.source);
            let last = tail.trim_end_matches('/').rsplit(['/', ':', '\\']).next().unwrap_or("dependency");
            let last = last.strip_suffix(".git").unwrap_or(last);
            last.replace('-', "_")
        });
        let replaced = write_dependency(root, &guess, entry.clone(), None)?;
        let options = SyncOptions { offline, locked: false, update: Some(vec![guess.clone()]), prompt };
        deps::sync(root, &options)?;
        let lock = Lock::read(root)?;
        let reference = match (&args.branch, &args.tag, &args.rev) {
            (Some(b), _, _) => GitRef::Branch(b.clone()),
            (_, Some(t), _) => GitRef::Tag(t.clone()),
            (_, _, Some(r)) => GitRef::Rev(r.clone()),
            _ => GitRef::Default,
        };
        let pinned = lock.find(&guess, &args.source, &reference).ok_or("the dependency was not fetched")?.clone();
        let package = deps::checkout_dir(&args.source, &pinned.commit).join(args.dir.as_deref().unwrap_or(""));
        let manifest = ebe_engine::read_manifest(&package).map_err(|e| format!("the repository holds no package there: {e}"))?;
        let mut name = guess.clone();
        if manifest.package.name != guess {
            if args.name.is_some() {
                return Err(format!(
                    "the package in the repository is called `{}`, and a dependency has to be called as its package is",
                    manifest.package.name
                ));
            }
            name = manifest.package.name.clone();
            write_dependency(root, &name, entry, Some(&guess))?;
            deps::sync(root, &SyncOptions { offline, locked: false, update: Some(vec![name.clone()]), prompt })?;
        }
        let verb = if replaced { "Updated" } else { "Added" };
        println!("{verb} `{name}` from {} ({}, commit {})", args.source, reference.key(), &pinned.commit[..12]);
    } else {
        if refs > 0 {
            return Err("`--branch`, `--tag` and `--rev` are for a git repository".to_string());
        }
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        let mut dir = cwd.join(&args.source);
        if let Some(d) = &args.dir {
            dir = dir.join(d);
        }
        let dir = dunce::canonicalize(&dir).map_err(|_| format!("there is no directory `{}`", dir.display()))?;
        let manifest = ebe_engine::read_manifest(&dir).map_err(|e| format!("no package there: {e}"))?;
        let name = args.name.clone().unwrap_or_else(|| manifest.package.name.clone());
        if name != manifest.package.name {
            return Err(format!(
                "the package there is called `{}`, and a dependency has to be called as its package is",
                manifest.package.name
            ));
        }
        if !valid_name(&name) {
            return Err(format!("the package `{name}` cannot be imported by its name: it is not an identifier"));
        }
        let path = relative(&dir, root);
        entry.insert("path", toml_path(&path).into());
        let replaced = write_dependency(root, &name, entry, None)?;
        let verb = if replaced { "Updated" } else { "Added" };
        println!("{verb} `{name}` from {}", toml_path(&path));
    }
    Ok(())
}

/// `ebe update [names]`: resolve the branches and tags of git dependencies again.
pub fn update(root: &Path, names: Vec<String>, offline: bool, prompt: bool) -> Result<(), String> {
    let report = deps::sync(root, &SyncOptions { offline, locked: false, update: Some(names.clone()), prompt })?;
    let lock = Lock::read(root)?;
    for name in &names {
        if !lock.packages.iter().any(|p| &p.name == name) {
            return Err(format!("there is no git dependency called `{name}`"));
        }
    }
    for fetched in &report.fetched {
        eprintln!("Fetched {fetched}");
    }
    if report.changed.is_empty() {
        println!("{}", if report.any { "Every git dependency is up to date." } else { "The project has no git dependencies." });
    }
    for change in &report.changed {
        println!("Updated {change}");
    }
    Ok(())
}

/// `ebe tree`: the dependencies, as a tree.
pub fn tree(root: &Path) -> Result<String, String> {
    let ws = Workspace::load(root)?;
    let lock = Lock::read(root)?;
    let mut out = format!("{}\n", ws.manifest.package.name);
    let mut seen = Vec::new();
    branch(&ws, &lock, &ws.manifest, "", &mut seen, &mut out);
    for (path, error) in &ws.errors {
        out.push_str(&format!("error in {}: {error}\n", path.display()));
    }
    Ok(out)
}

fn branch(ws: &Workspace, lock: &Lock, manifest: &ebe_engine::Manifest, indent: &str, seen: &mut Vec<String>, out: &mut String) {
    let count = manifest.dependencies.len();
    for (i, (name, dep)) in manifest.dependencies.iter().enumerate() {
        let last = i + 1 == count;
        let (mark, more) = if last { ("└── ", "    ") } else { ("├── ", "│   ") };
        let from = match dep.source() {
            Ok(Source::Path(path)) => toml_path(&path),
            Ok(Source::Git { url, reference, .. }) => match lock.find(name, &url, &reference) {
                Some(pinned) => format!("{url} ({}, {})", reference.key(), &pinned.commit[..12]),
                None => format!("{url} ({}, not fetched)", reference.key()),
            },
            Err(e) => e,
        };
        let again = seen.contains(name);
        out.push_str(&format!("{indent}{mark}{name} {from}{}\n", if again { " (*)" } else { "" }));
        if again {
            continue;
        }
        seen.push(name.clone());
        if let Some(resolved) = ws.deps.get(name) {
            branch(ws, lock, &resolved.manifest, &format!("{indent}{more}"), seen, out);
        }
    }
}
