use std::collections::BTreeSet;
use std::fs::{self, OpenOptions, Permissions};
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};

use clap::{Args, ValueEnum};
use ebe_engine::deps::{GitCache, GitRef, LOCKFILE};

const PROJECT_NAME: &str = "{{project_name}}";
const MANIFEST: &str = "ebe.toml";

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Builtin {
    App,
    Lib,
}

#[derive(Args)]
pub struct TemplateArgs {
    /// Use the built-in library starter, with a function and a test
    #[arg(long)]
    lib: bool,
    /// Select a built-in starter (default: app)
    #[arg(long, value_enum, conflicts_with_all = ["lib", "template_path", "template_git"])]
    template: Option<Builtin>,
    /// Copy an Ebe project from a local directory
    #[arg(long, conflicts_with_all = ["lib", "template_git"])]
    template_path: Option<PathBuf>,
    /// Copy an Ebe project from a Git repository
    #[arg(long, conflicts_with = "lib")]
    template_git: Option<String>,
    /// Use this branch of the Git template
    #[arg(long, requires = "template_git", conflicts_with_all = ["tag", "rev"])]
    branch: Option<String>,
    /// Use this tag of the Git template
    #[arg(long, requires = "template_git", conflicts_with = "rev")]
    tag: Option<String>,
    /// Use this commit of the Git template
    #[arg(long, requires = "template_git")]
    rev: Option<String>,
    /// Use the template in this directory of the Git repository
    #[arg(long, requires = "template_git")]
    dir: Option<PathBuf>,
}

impl TemplateArgs {
    pub fn is_lib(&self) -> bool {
        self.lib || self.template == Some(Builtin::Lib)
    }

    pub fn copy_into(
        &self,
        root: &Path,
        name: &str,
        create: bool,
        offline: bool,
        prompt: bool,
    ) -> Result<bool, String> {
        if self.template_git.is_none()
            && (self.branch.is_some()
                || self.tag.is_some()
                || self.rev.is_some()
                || self.dir.is_some())
        {
            return Err("`--branch`, `--tag`, `--rev` and `--dir` require `--template-git`".into());
        }
        if let Some(path) = &self.template_path {
            copy_project(path, root, name, create, None)?;
        } else if let Some(url) = &self.template_git {
            let reference = GitRef::select(
                self.branch.as_deref(),
                self.tag.as_deref(),
                self.rev.as_deref(),
            )?;
            let dir = self.dir.as_deref().unwrap_or_else(|| Path::new(""));
            ebe_engine::deps::validate_git_dir(dir)?;
            let mut git = GitCache::new(offline, prompt);
            let checkout = git.checkout("git template", url, &reference, None)?;
            let (source, lock) = git.template_dir(&checkout, dir)?;
            copy_project(&source, root, name, create, lock.as_deref())?;
            println!(
                "Used git template {url} ({}, commit {})",
                reference.key(),
                checkout.commit
            );
        } else {
            return Ok(false);
        }
        Ok(true)
    }
}

enum Content {
    Directory,
    File {
        source: PathBuf,
        permissions: Permissions,
    },
}

struct Entry {
    path: PathBuf,
    content: Content,
}

fn copy_project(
    source: &Path,
    root: &Path,
    name: &str,
    create: bool,
    git_lock: Option<&[u8]>,
) -> Result<(), String> {
    if !metadata(source)?.is_some_and(|meta| is_directory(&meta)) {
        return Err(format!(
            "template directory {} must be a real directory",
            source.display()
        ));
    }
    let path = source.join(MANIFEST);
    if !metadata(&path)?.is_some_and(|meta| meta.is_file() && !is_link(&meta)) {
        return Err(format!(
            "template {} must contain a regular {MANIFEST} file",
            source.display()
        ));
    }
    let text =
        fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut doc: toml_edit::DocumentMut = text
        .replace(PROJECT_NAME, name)
        .parse()
        .map_err(|e| format!("invalid {}: {e}", path.display()))?;
    let package = doc
        .get_mut("package")
        .and_then(toml_edit::Item::as_table_like_mut)
        .ok_or_else(|| format!("invalid {}: missing `[package]`", path.display()))?;
    package.insert("name", toml_edit::value(name));
    let manifest = doc.to_string();
    ebe_engine::parse_manifest(&path, &manifest)?;

    let mut entries = Vec::new();
    let mut rendered_paths = BTreeSet::new();
    collect(
        source,
        Path::new(""),
        name,
        &mut entries,
        &mut rendered_paths,
    )?;

    if create && metadata(root)?.is_some() {
        return Err(format!("{} already exists", root.display()));
    }
    // Parent directories precede their children. Install the manifest last.
    let manifest_entry = entries
        .iter()
        .position(|entry| entry.path == Path::new(MANIFEST))
        .ok_or_else(|| format!("template {} has no {MANIFEST}", source.display()))?;
    let manifest_entry = entries.remove(manifest_entry);
    entries.push(manifest_entry);
    let destination_manifest = root.join(MANIFEST);
    let mut to_create = Vec::new();
    for entry in entries {
        let path = root.join(entry.path);
        match metadata(&path)? {
            None => to_create.push((path, entry.content)),
            Some(meta) if matches!(entry.content, Content::Directory) && is_directory(&meta) => {}
            Some(_) => return Err(format!("template would overwrite {}", path.display())),
        }
    }
    let mut created = Vec::new();
    let result = (|| {
        if create {
            create_directory(root, &mut created)?;
        }
        for (path, content) in to_create {
            match content {
                Content::Directory => create_directory(&path, &mut created)?,
                Content::File {
                    source,
                    permissions,
                } => {
                    let mut file = OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&path)
                        .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
                    created.push((path.clone(), false));
                    if path == destination_manifest {
                        file.write_all(manifest.as_bytes())
                            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
                    } else if path == root.join(LOCKFILE)
                        && let Some(lock) = git_lock
                    {
                        file.write_all(lock)
                            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
                    } else {
                        copy_file(&source, &mut file, name)?;
                    }
                    set_permissions(&file, permissions).map_err(|e| {
                        format!("cannot set permissions for {}: {e}", path.display())
                    })?;
                }
            }
        }
        Ok(())
    })();
    if result.is_err() {
        for (path, is_dir) in created.into_iter().rev() {
            let _ = if is_dir {
                fs::remove_dir(path)
            } else {
                fs::remove_file(path)
            };
        }
    }
    result
}

fn collect(
    source: &Path,
    parent: &Path,
    name: &str,
    entries: &mut Vec<Entry>,
    paths: &mut BTreeSet<PathBuf>,
) -> Result<(), String> {
    for entry in
        fs::read_dir(source).map_err(|e| format!("cannot read {}: {e}", source.display()))?
    {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", source.display()))?;
        let path = entry.path();
        let filename = entry.file_name();
        let filename = filename
            .to_str()
            .ok_or_else(|| format!("template path {} is not UTF-8", path.display()))?;
        if excluded(filename) {
            continue;
        }
        let rendered = filename.replace(PROJECT_NAME, name);
        if excluded(&rendered)
            || !matches!(Path::new(&rendered).components().next(), Some(Component::Normal(part)) if part == rendered.as_str())
        {
            return Err(format!("invalid rendered template filename `{rendered}`"));
        }
        let target = parent.join(rendered);
        if !paths.insert(target.clone()) {
            return Err(format!("template paths collide at {}", target.display()));
        }
        let meta = fs::symlink_metadata(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        if is_directory(&meta) {
            entries.push(Entry {
                path: target.clone(),
                content: Content::Directory,
            });
            collect(&path, &target, name, entries, paths)?;
        } else if meta.is_file() && !is_link(&meta) {
            entries.push(Entry {
                path: target,
                content: Content::File {
                    source: path,
                    permissions: meta.permissions(),
                },
            });
        } else {
            return Err(format!(
                "template entry {} must be a regular file or directory; symbolic links are unsupported",
                path.display()
            ));
        }
    }
    Ok(())
}

fn copy_file(source: &Path, file: &mut fs::File, name: &str) -> Result<(), String> {
    let bytes = fs::read(source).map_err(|e| format!("cannot read {}: {e}", source.display()))?;
    let result = if source
        .file_name()
        .is_none_or(|filename| filename != LOCKFILE)
        && !bytes.contains(&0)
        && let Ok(text) = std::str::from_utf8(&bytes)
        && text.contains(PROJECT_NAME)
    {
        file.write_all(text.replace(PROJECT_NAME, name).as_bytes())
    } else {
        file.write_all(&bytes)
    };
    result.map_err(|e| format!("cannot copy {}: {e}", source.display()))
}

fn excluded(name: &str) -> bool {
    [".git", ".ebe", ".ebe-checkout", ".ebe-tree-stamp"]
        .iter()
        .any(|entry| name.eq_ignore_ascii_case(entry))
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot inspect {}: {e}", path.display())),
    }
}

fn is_directory(meta: &fs::Metadata) -> bool {
    meta.is_dir() && !is_link(meta)
}

fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & REPARSE_POINT != 0 {
            return true;
        }
    }
    meta.is_symlink()
}

fn create_directory(path: &Path, created: &mut Vec<(PathBuf, bool)>) -> Result<(), String> {
    fs::create_dir(path).map_err(|e| format!("cannot create {}: {e}", path.display()))?;
    created.push((path.to_owned(), true));
    Ok(())
}

#[cfg(unix)]
fn set_permissions(file: &fs::File, permissions: Permissions) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(Permissions::from_mode(permissions.mode() & 0o777))
}

#[cfg(not(unix))]
fn set_permissions(_file: &fs::File, _permissions: Permissions) -> std::io::Result<()> {
    Ok(())
}
