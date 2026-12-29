//! Commands that make and change packages: `ebe new`, `ebe init`, `ebe add`, `ebe update`
//! and `ebe tree`.

use std::path::{Component, Path, PathBuf};

use ebe_engine::deps::{self, GitCache, GitCheckout, GitRef, Lock, Project, SyncOptions};
use ebe_engine::{Source, Workspace};

use crate::templates::TemplateArgs;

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

fn write_new(path: &Path, text: &str) -> Result<(), String> {
    use std::io::{ErrorKind, Write};

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    match std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => {
            file.write_all(text.as_bytes())
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            Ok(())
        }
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(format!("cannot create {}: {e}", path.display())),
    }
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
- `ebe inspect layout <Type>`: the size of a type, the offset of every field and its padding;
  `--format json` adds the field order that takes the fewest bytes. Read it before you
  design or shrink a data structure.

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
        return Err(format!(
            "`{name}` is not a valid project name (use letters, digits, `_` and `-`)"
        ));
    }
    Ok(())
}

/// Make the files of a package called `name` in `root`: a program, or with `lib` a library
/// with a function and a test of it. Files that are there already are left alone.
fn scaffold(root: &Path, name: &str, lib: bool) -> Result<(), String> {
    write_new(
        &root.join("ebe.toml"),
        &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n"),
    )?;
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
        write_new(
            &root.join("src").join("main.ebe"),
            "fn main() {\n    println(\"Hello, world!\");\n}\n",
        )?;
    }
    Ok(())
}

/// `ebe new <name> [--lib]`: a package in a new directory.
pub fn new_project(
    name: &str,
    template: &TemplateArgs,
    offline: bool,
    prompt: bool,
) -> Result<(), String> {
    let root = PathBuf::from(name);
    if root.exists() {
        return Err(format!("`{name}` already exists"));
    }
    let lib = template.is_lib();
    check_name(name, lib)?;
    if template.copy_into(&root, name, true, offline, prompt)? {
        println!("Created project `{name}` from a template.");
        return Ok(());
    }
    std::fs::create_dir(&root).map_err(|e| format!("cannot create {}: {e}", root.display()))?;
    scaffold(&root, name, lib)?;
    let what = if lib { "library" } else { "project" };
    let next = if lib { "ebe test" } else { "ebe run" };
    println!("Created {what} `{name}`. Try: cd {name} && {next}");
    Ok(())
}

/// `ebe init [--lib] [--name <name>]`: make the current directory a package.
pub fn init(
    template: &TemplateArgs,
    name: Option<String>,
    offline: bool,
    prompt: bool,
) -> Result<(), String> {
    let root = std::env::current_dir().map_err(|e| e.to_string())?;
    if root.join("ebe.toml").exists() {
        return Err("this directory has an `ebe.toml` already".to_string());
    }
    let lib = template.is_lib();
    let name = match name {
        Some(name) => name,
        None => {
            let dir =
                root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if lib { dir.replace('-', "_") } else { dir }
        }
    };
    check_name(&name, lib)?;
    if !template.copy_into(&root, &name, false, offline, prompt)? {
        scaffold(&root, &name, lib)?;
    }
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
    /// `source` names one of the packages that come with the compiler.
    pub vendor: bool,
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

/// Change the source fields in place, keeping feature options and the rest of the manifest.
fn edit_dependency(
    doc: &mut toml_edit::DocumentMut,
    name: &str,
    source: toml_edit::InlineTable,
) -> Result<bool, String> {
    if !doc.contains_key("dependencies") {
        doc["dependencies"] = toml_edit::table();
    }
    let table = doc["dependencies"]
        .as_table_like_mut()
        .ok_or("`dependencies` in ebe.toml is not a table")?;
    let existed = table.contains_key(name);
    if let Some(dependency) = table.get_mut(name).and_then(toml_edit::Item::as_table_like_mut) {
        for key in ["path", "vendor", "git", "branch", "tag", "rev", "dir"] {
            if !source.contains_key(key) {
                dependency.remove(key);
            }
        }
        for (key, value) in source {
            dependency.insert(&key, toml_edit::Item::Value(value));
        }
    } else {
        table.insert(name, toml_edit::value(source));
    }
    Ok(existed)
}

/// `ebe add`: resolve a package and all of its Git pins before editing the project.
pub fn add(root: &Path, args: AddArgs, options: SyncOptions) -> Result<(), String> {
    let reference =
        GitRef::select(args.branch.as_deref(), args.tag.as_deref(), args.rev.as_deref())?;
    if let Some(name) = &args.name
        && !valid_name(name)
    {
        return Err(format!("`{name}` cannot name a dependency: use letters, digits and `_`"));
    }

    let _coordination = ebe_daemon::configuration::dependency_lock(root)?;
    let project = Project::open(root)?;
    let path = root.join("ebe.toml");
    let before = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut doc: toml_edit::DocumentMut =
        before.parse().map_err(|e| format!("invalid {}: {e}", path.display()))?;
    let mut entry = toml_edit::InlineTable::new();
    let mut git = GitCache::new(options.offline, options.prompt);
    let mut selected = None;

    let (name, from) = if args.vendor {
        let name = args.source.clone();
        if args.name.as_ref().is_some_and(|n| *n != name) {
            return Err("a vendor package is imported by its own name".to_string());
        }
        let vendor = ebe_engine::vendor::root()?;
        if !valid_name(&name) || !vendor.dir.join(&name).join("ebe.toml").is_file() {
            return Err(format!(
                "there is no vendor package `{name}` in `{}`; there are: {}",
                vendor.dir.display(),
                ebe_engine::vendor::packages(&vendor.dir).join(", ")
            ));
        }
        entry.insert("vendor", true.into());
        (name, format!("the vendor packages ({})", vendor.origin.describe()))
    } else if looks_like_git(&args.source) {
        entry.insert("git", args.source.clone().into());
        for (key, value) in
            [("branch", &args.branch), ("tag", &args.tag), ("rev", &args.rev), ("dir", &args.dir)]
        {
            if let Some(value) = value {
                entry.insert(key, value.as_str().into());
            }
        }
        let dir = Path::new(args.dir.as_deref().unwrap_or(""));
        deps::validate_git_dir(dir)?;
        let lock = if options.locked { Some(Lock::read(root)?) } else { None };
        let (checkout, name) =
            select_git_dependency(&mut git, &args, &reference, dir, lock.as_ref())?;
        let from =
            format!("{} ({}, commit {})", args.source, reference.key(), &checkout.commit[..12]);
        selected = Some(checkout);
        (name, from)
    } else {
        if reference != GitRef::Default {
            return Err("`--branch`, `--tag` and `--rev` are for a git repository; use a git address such as file:// for a local repository".into());
        }
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        let mut dir = cwd.join(&args.source);
        if let Some(d) = &args.dir {
            dir = dir.join(d);
        }
        let dir = dunce::canonicalize(&dir).map_err(|_| {
            let mut message = format!("there is no directory `{}`", dir.display());
            if args.dir.is_none()
                && valid_name(&args.source)
                && let Ok(vendor) = ebe_engine::vendor::root()
                && vendor.dir.join(&args.source).join("ebe.toml").is_file()
            {
                message.push_str(&format!(
                    "; `{0}` is a vendor package that comes with the compiler: `ebe add {0} --vendor`",
                    args.source
                ));
            }
            message
        })?;
        let manifest =
            ebe_engine::read_manifest(&dir).map_err(|e| format!("no package there: {e}"))?;
        let path = toml_path(&relative(&dir, root));
        entry.insert("path", path.as_str().into());
        (manifest.package.name, path)
    };
    if args.name.as_ref().is_some_and(|requested| *requested != name) {
        return Err(format!(
            "the selected package is called `{name}`, and a dependency has to be called as its package is"
        ));
    }
    if !valid_name(&name) || ["core", "src", "examples"].contains(&name.as_str()) {
        return Err(format!("the package `{name}` cannot be imported as a dependency"));
    }
    let replaced = edit_dependency(&mut doc, &name, entry)?;
    project.edit(
        &before,
        &doc.to_string(),
        &options,
        selected.as_ref().map(|checkout| (name.as_str(), checkout)),
        git,
    )?;
    let verb = if replaced { "Updated" } else { "Added" };
    println!("{verb} `{name}` from {from}");
    Ok(())
}

fn select_git_dependency(
    git: &mut GitCache,
    args: &AddArgs,
    reference: &GitRef,
    dir: &Path,
    lock: Option<&Lock>,
) -> Result<(GitCheckout, String), String> {
    let mut select = |commit: Option<&str>| {
        let label = args
            .name
            .as_ref()
            .map_or_else(|| "git dependency".into(), |name| format!("dependency `{name}`"));
        let checkout = git.checkout(&label, &args.source, reference, commit)?;
        let package = deps::repository_dir(&checkout.path, dir)?;
        let manifest = ebe_engine::read_manifest(&package)
            .map_err(|e| format!("the repository holds no readable package manifest there: {e}"))?;
        Ok::<_, String>((checkout, manifest.package.name))
    };
    let Some(lock) = lock else { return select(None) };
    let key = reference.key();
    let mut failure = None;
    for pin in &lock.packages {
        if pin.git != args.source
            || pin.reference != key
            || args.name.as_ref().is_some_and(|name| *name != pin.name)
        {
            continue;
        }
        match select(Some(&pin.commit)) {
            Ok((checkout, name)) if name == pin.name => return Ok((checkout, name)),
            Err(error) => failure = Some(error),
            _ => {}
        }
    }
    Err(failure.unwrap_or_else(|| {
        "the selected package is not pinned in ebe.lock, and `--locked` keeps it as it is".into()
    }))
}

/// `ebe update [names]`: resolve the branches and tags of git dependencies again.
pub fn update(root: &Path, names: Vec<String>, offline: bool, prompt: bool) -> Result<(), String> {
    let _coordination = ebe_daemon::configuration::dependency_lock(root)?;
    let report = deps::sync(
        root,
        &SyncOptions { offline, locked: false, verify: false, update: Some(names), prompt },
    )?;
    for fetched in &report.fetched {
        eprintln!("Fetched {fetched}");
    }
    if report.changed.is_empty() {
        println!(
            "{}",
            if report.any {
                "Every git dependency is up to date."
            } else {
                "The project has no git dependencies."
            }
        );
    }
    for change in &report.changed {
        println!("Updated {change}");
    }
    Ok(())
}

/// `ebe tree`: the dependencies, as a tree, and what is wrong with them.
pub fn tree(root: &Path) -> Result<(String, Vec<String>), String> {
    let _coordination = ebe_daemon::configuration::dependency_lock(root)?;
    Project::recover_pending(root)?;
    let ws = Workspace::load(root)?;
    let lock = Lock::read(root)?;
    let mut out = format!("{}\n", ws.manifest.package.name);
    let mut seen = Vec::new();
    branch(&ws, &lock, &ws.manifest, "", &mut seen, &mut out);
    let errors = ws
        .errors
        .iter()
        .map(|(path, error)| format!("error in {}: {error}", path.display()))
        .collect();
    Ok((out, errors))
}

fn branch(
    ws: &Workspace,
    lock: &Lock,
    manifest: &ebe_engine::Manifest,
    indent: &str,
    seen: &mut Vec<String>,
    out: &mut String,
) {
    let count = manifest.dependencies.len();
    for (i, (name, dep)) in manifest.dependencies.iter().enumerate() {
        let last = i + 1 == count;
        let (mark, more) = if last { ("└── ", "    ") } else { ("├── ", "│   ") };
        let from = match dep.source() {
            Ok(Source::Path(path)) => toml_path(&path),
            Ok(Source::Vendor) => "(vendor)".to_string(),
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
