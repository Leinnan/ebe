//! Git dependencies: the lock file that pins each to a commit, where their checkouts live,
//! and fetching them.
//!
//! A dependency `name = { git = "https://..", tag = "v1" }` is fetched by the command line
//! (`ebe fetch`, and before `ebe build`, `run`, `check`, `test` and `doc`) into
//! `$EBE_HOME/git`: a bare repository for each address under `db/`, and one tree for each
//! commit under `checkouts/`. `ebe.lock`, next to the project's `ebe.toml`, records the
//! commit each one was resolved to, so that every build of the project uses the same code
//! until `ebe update`. The daemon never fetches: it reads the lock file and finds the
//! checkout, or reports that the dependency is not fetched yet.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::workspace::{Manifest, read_manifest};

mod project;
pub use project::Project;

/// The lock file, next to `ebe.toml`.
pub const LOCKFILE: &str = "ebe.lock";

/// What marks a finished checkout: written last, so a checkout without it is incomplete.
const MARKER: &str = ".ebe-checkout";

/// Cached `(commit, tree_hash, dir_mtime)` so normal CLI commands do not re-hash every byte
/// of every git dependency before talking to the daemon.
const STAMP_FILE: &str = ".ebe-tree-stamp";

/// Where Ebe keeps what it fetched: `$EBE_HOME`, else `~/.ebe`.
pub fn ebe_home() -> PathBuf {
    if let Some(home) = std::env::var_os("EBE_HOME").filter(|h| !h.is_empty()) {
        return PathBuf::from(home);
    }
    let user =
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
    PathBuf::from(user).join(".ebe")
}

/// Which commit of a repository a dependency asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitRef {
    /// What the repository's `HEAD` names: its default branch.
    Default,
    Branch(String),
    Tag(String),
    Rev(String),
}

impl GitRef {
    pub fn select(
        branch: Option<&str>,
        tag: Option<&str>,
        rev: Option<&str>,
    ) -> Result<Self, String> {
        let reference = match (branch, tag, rev) {
            (None, None, None) => Self::Default,
            (Some(branch), None, None) => Self::Branch(branch.into()),
            (None, Some(tag), None) => Self::Tag(tag.into()),
            (None, None, Some(rev)) => Self::Rev(rev.into()),
            _ => return Err("select one of `branch`, `tag` and `rev`".into()),
        };
        reference.validate()?;
        Ok(reference)
    }

    fn validate(&self) -> Result<(), String> {
        let valid = match self {
            Self::Default => true,
            Self::Branch(name) => valid_ref_name(name) && !name.starts_with('-') && name != "HEAD",
            Self::Tag(name) => valid_ref_name(name),
            Self::Rev(rev) => {
                !rev.trim().is_empty()
                    && !rev.starts_with('-')
                    && !rev.chars().any(char::is_control)
            }
        };
        if valid { Ok(()) } else { Err(format!("invalid git selector: {}", self.key())) }
    }

    /// How the lock file writes it: `branch main`, `tag v1.0`, `rev 3f2c1a9`, `default`.
    pub fn key(&self) -> String {
        match self {
            GitRef::Default => "default".to_string(),
            GitRef::Branch(b) => format!("branch {b}"),
            GitRef::Tag(t) => format!("tag {t}"),
            GitRef::Rev(r) => format!("rev {r}"),
        }
    }

    /// What to ask `git rev-parse` for in the bare repository, after a fetch.
    fn spec(&self) -> String {
        match self {
            GitRef::Default => "refs/remotes/origin/HEAD".to_string(),
            GitRef::Branch(b) => format!("refs/remotes/origin/{b}"),
            GitRef::Tag(t) => format!("refs/tags/{t}"),
            GitRef::Rev(r) => r.clone(),
        }
    }
}

fn valid_ref_name(name: &str) -> bool {
    !name.is_empty()
        && !name.ends_with('.')
        && !name.contains("..")
        && !name.contains("@{")
        && !name.bytes().any(|b| b <= b' ' || b == 127 || b"~^:?*[\\".contains(&b))
        && name
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}

fn object_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn validate_git_dir(dir: &Path) -> Result<(), String> {
    if dir.components().all(|part| matches!(part, Component::Normal(_) | Component::CurDir)) {
        Ok(())
    } else {
        Err("`dir` names a directory inside the repository".into())
    }
}

fn git_relative_dir(dir: &Path) -> PathBuf {
    dir.components()
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name),
            _ => None,
        })
        .collect()
}

/// One dependency pinned by the lock file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Locked {
    pub name: String,
    pub git: String,
    #[serde(rename = "ref")]
    pub reference: String,
    pub commit: String,
    /// A hash of every file of the checkout, to notice one that was changed.
    pub tree: String,
}

/// `ebe.lock`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lock {
    #[serde(default = "lock_version")]
    pub version: u32,
    #[serde(default, rename = "package")]
    pub packages: Vec<Locked>,
}

fn lock_version() -> u32 {
    1
}

impl Lock {
    /// The project's lock file; an empty one when there is none.
    pub fn read(root: &Path) -> Result<Lock, String> {
        let path = root.join(LOCKFILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::parse(&path, &text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Ok(Lock { version: 1, packages: Vec::new() })
            }
            Err(e) => Err(format!("cannot read {}: {e}", path.display())),
        }
    }

    fn parse(path: &Path, text: &str) -> Result<Self, String> {
        let lock: Self =
            toml::from_str(text).map_err(|e| format!("invalid {}: {e}", path.display()))?;
        if let Some(pin) = lock.packages.iter().find(|pin| !object_id(&pin.commit)) {
            return Err(format!(
                "invalid {}: invalid commit for dependency `{}`",
                path.display(),
                pin.name
            ));
        }
        Ok(lock)
    }

    fn render(&self) -> Result<String, String> {
        let body = toml::to_string(self).map_err(|e| e.to_string())?;
        Ok(format!(
            "# Written by `ebe`: the commit each git dependency is pinned to. Commit this file.\n\n{body}"
        ))
    }

    /// The pin of dependency `name`, when it was made for the same address and reference.
    pub fn find(&self, name: &str, url: &str, reference: &GitRef) -> Option<&Locked> {
        self.packages
            .iter()
            .find(|p| p.name == name && p.git == url && p.reference == reference.key())
    }
}

/// A short name for a repository, readable and unique: its last part and a hash of the
/// whole address.
fn slug(url: &str) -> String {
    let last = url.trim_end_matches('/').rsplit(['/', ':', '\\']).next().unwrap_or("repo");
    let last = last.strip_suffix(".git").unwrap_or(last);
    let clean: String = last
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let hash = blake3::hash(url.as_bytes()).to_hex();
    format!("{}-{}", if clean.is_empty() { "repo" } else { &clean }, &hash[..16])
}

/// The bare repository fetched from `url`.
fn db_dir(url: &str) -> PathBuf {
    ebe_home().join("git").join("db").join(slug(url))
}

/// Where the tree of `commit` of the repository at `url` is checked out.
pub fn checkout_dir(url: &str, commit: &str) -> PathBuf {
    ebe_home().join("git").join("checkouts").join(slug(url)).join(&commit[..commit.len().min(12)])
}

/// Whether the checkout at `dir` is complete.
pub fn is_checked_out(dir: &Path) -> bool {
    dir.join(MARKER).is_file()
}

/// What `sync` is to do.
#[derive(Debug, Clone, Default)]
pub struct SyncOptions {
    /// Use only what was fetched before; fail when something is missing.
    pub offline: bool,
    /// Fail when the lock file would change.
    pub locked: bool,
    /// Hash the files of every checkout and compare with the lock file, instead of
    /// trusting a checkout that was verified before; one that differs is checked out anew.
    pub verify: bool,
    /// Resolve these dependencies again, ignoring their pins: `Some(empty)` for all of them.
    pub update: Option<Vec<String>>,
    /// Let git ask for a password or a passphrase on the terminal. Off under an editor,
    /// where nobody would see the question.
    pub prompt: bool,
}

/// What `sync` did.
#[derive(Debug, Clone, Default)]
pub struct SyncReport {
    /// Dependencies newly checked out, as `name commit`.
    pub fetched: Vec<String>,
    /// Checkouts whose files differed from the lock file and were checked out anew, as
    /// `name commit`.
    pub restored: Vec<String>,
    /// Pins that changed, as `name old -> new`.
    pub changed: Vec<String>,
    /// Whether the project has any git dependency.
    pub any: bool,
}

/// Fetch and check out the git dependencies of the project at `root` and of its
/// dependencies, and bring `ebe.lock` up to date.
pub fn sync(root: &Path, options: &SyncOptions) -> Result<SyncReport, String> {
    Project::open(root)?.sync(options)
}

fn resolve_project(
    root: &Path,
    manifest: &Manifest,
    old: &Lock,
    options: &SyncOptions,
    selected: Option<(&str, &GitCheckout)>,
    git: GitCache,
) -> Result<(Lock, SyncReport), String> {
    let mut sync = Sync {
        options,
        old,
        pins: BTreeMap::new(),
        visiting: BTreeSet::new(),
        chain: Vec::new(),
        report: SyncReport::default(),
        selected,
        git,
        project: None,
    };
    sync.visit(root, manifest)?;
    // the project's dev-dependencies, which may depend back on it; not those of its
    // dependencies, which only their own examples and tests use
    sync.project = Some(dunce::canonicalize(root).unwrap_or_else(|_| root.to_path_buf()));
    sync.visit_deps(root, &manifest.dev_dependencies)?;
    let packages: Vec<Locked> = sync.pins.into_values().map(|(pin, _)| pin).collect();
    let new = Lock { version: 1, packages };
    if let Some(names) = &options.update
        && let Some(name) =
            names.iter().find(|name| !new.packages.iter().any(|pin| &pin.name == *name))
    {
        return Err(format!("there is no git dependency called `{name}`"));
    }
    let mut report = sync.report;
    report.any = !new.packages.is_empty();
    for p in &new.packages {
        if let Some(before) = old.packages.iter().find(|o| o.name == p.name)
            && before.commit != p.commit
        {
            report.changed.push(format!(
                "{} {} -> {}",
                p.name,
                short(&before.commit),
                short(&p.commit)
            ));
        }
    }
    Ok((new, report))
}

fn short(commit: &str) -> &str {
    &commit[..commit.len().min(12)]
}

struct Sync<'a> {
    options: &'a SyncOptions,
    old: &'a Lock,
    pins: BTreeMap<String, (Locked, PathBuf)>,
    /// Canonical directories currently on the recursion stack, to reject path-dep cycles.
    visiting: BTreeSet<PathBuf>,
    /// The packages on the recursion stack, outermost first, each with its directory: what
    /// a cycle is named by.
    chain: Vec<(PathBuf, String)>,
    report: SyncReport,
    selected: Option<(&'a str, &'a GitCheckout)>,
    git: GitCache,
    /// The project's canonical directory, once its own dependencies are done: what its
    /// dev-dependencies reach of it again is not visited twice.
    project: Option<PathBuf>,
}

impl Sync<'_> {
    /// Fetch what the dependencies of the package at `dir` need. What is wrong with a
    /// manifest is left to the daemon, which reports it where it is.
    fn visit(&mut self, dir: &Path, manifest: &Manifest) -> Result<(), String> {
        let canonical = dunce::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        if self.project.as_ref() == Some(&canonical) {
            return Ok(());
        }
        let name = manifest.package.name.clone();
        if !self.visiting.insert(canonical.clone()) {
            // from the package that is met again, in the order they depend on each other,
            // as the daemon and `ebe tree` say it
            let from = self.chain.iter().position(|(dir, _)| *dir == canonical).unwrap_or(0);
            let mut names: Vec<&str> =
                self.chain[from..].iter().map(|(_, name)| name.as_str()).collect();
            names.push(&name);
            return Err(format!("dependency cycle: {}", names.join(" -> ")));
        }
        self.chain.push((canonical.clone(), name));
        let result = self.visit_deps(dir, &manifest.dependencies);
        self.chain.pop();
        self.visiting.remove(&canonical);
        result
    }

    fn visit_deps(
        &mut self,
        dir: &Path,
        dependencies: &BTreeMap<String, crate::workspace::Dependency>,
    ) -> Result<(), String> {
        for (name, dep) in dependencies {
            let source = match dep.source() {
                Ok(source) => source,
                Err(error) if dep.git.is_some() => {
                    return Err(format!(
                        "dependency `{name}` in {}: {error}",
                        dir.join(crate::workspace::MANIFEST).display()
                    ));
                }
                Err(_) => continue,
            };
            match source {
                crate::workspace::Source::Path(path) => {
                    let target = dir.join(path);
                    if let Ok(nested) = read_manifest(&target) {
                        self.visit(&target, &nested)?;
                    }
                }
                // not pinned in the lock file: it comes with the compiler, but what it asks
                // for from git is fetched like any other
                crate::workspace::Source::Vendor => {
                    if let Ok(root) = crate::vendor::root() {
                        let target = root.dir.join(name);
                        if let Ok(nested) = read_manifest(&target) {
                            self.visit(&target, &nested)?;
                        }
                    }
                }
                crate::workspace::Source::Git { url, reference, dir: inner } => {
                    let inner = git_relative_dir(&inner);
                    if let Some((pinned, previous_dir)) = self.pins.get(name) {
                        if pinned.git != url
                            || pinned.reference != reference.key()
                            || *previous_dir != inner
                        {
                            return Err(format!(
                                "dependency `{name}` is asked for from two places: `{}` ({}, dir `{}`) and `{url}` ({}, dir `{}`)",
                                pinned.git,
                                pinned.reference,
                                previous_dir.display(),
                                reference.key(),
                                inner.display(),
                            ));
                        }
                        continue;
                    }
                    let update = self
                        .options
                        .update
                        .as_ref()
                        .is_some_and(|names| names.is_empty() || names.contains(name));
                    let previous = self.old.find(name, &url, &reference);
                    let pinned = previous.filter(|pin| {
                        !update || matches!(&reference, GitRef::Rev(rev)
                            if rev.len() >= 4 && rev.bytes().all(|byte| byte.is_ascii_hexdigit())
                                && pin.commit.get(..rev.len()).is_some_and(|prefix| prefix.eq_ignore_ascii_case(rev)))
                    });
                    let selected = self.selected.filter(|(selected_name, source)| {
                        *selected_name == name && source.url == url && source.reference == reference
                    });
                    let commit = match (selected, pinned) {
                        (Some((_, source)), _) => source.commit.clone(),
                        (_, Some(pin)) => pin.commit.clone(),
                        _ => {
                            if self.options.locked {
                                return Err(format!(
                                    "dependency `{name}` is not pinned in {LOCKFILE}, and `--locked` keeps it as it is"
                                ));
                            }
                            self.git.resolve(&format!("dependency `{name}`"), &url, &reference)?
                        }
                    };
                    let label = format!("dependency `{name}`");
                    let (checkout, fetched) = self.git.check_out(&label, &url, &commit)?;
                    if fetched {
                        self.report.fetched.push(format!("{name} {}", short(&commit)));
                    }
                    let verify = self.options.verify
                        || self.options.update.is_some()
                        || selected.is_some()
                        || std::env::var_os("EBE_VERIFY_DEPS").is_some();
                    let verified_pin = previous.filter(|pin| pin.commit == commit);
                    let tree = if !verify
                        && let Some(pin) = verified_pin
                        && stamp_matches(&checkout, &commit, &pin.tree)
                    {
                        pin.tree.clone()
                    } else {
                        self.git.hold()?;
                        let mut tree = tree_hash(&checkout)?;
                        if verified_pin.is_some_and(|pin| pin.tree != tree) {
                            std::fs::remove_dir_all(&checkout).map_err(|e| {
                                format!("cannot remove {}: {e}", checkout.display())
                            })?;
                            let (again, repaired) = self.git.check_out(&label, &url, &commit)?;
                            if repaired && !fetched {
                                self.report.restored.push(format!("{name} {}", short(&commit)));
                            }
                            tree = tree_hash(&again)?;
                        }
                        let _ = write_stamp(&checkout, &commit, &tree);
                        tree
                    };
                    let package =
                        repository_dir(&checkout, &inner).map_err(|e| format!("{label}: {e}"))?;
                    let nested = read_manifest(&package)
                        .map_err(|e| format!("{label}: no readable package manifest: {e}"))?;
                    if nested.package.name != *name {
                        return Err(format!(
                            "{label} points at package `{}`; the dependency name must match the package name",
                            nested.package.name
                        ));
                    }
                    self.pins.insert(
                        name.clone(),
                        (
                            Locked {
                                name: name.clone(),
                                git: url,
                                reference: reference.key(),
                                commit,
                                tree,
                            },
                            inner,
                        ),
                    );
                    self.visit(&package, &nested)?;
                }
            }
        }
        Ok(())
    }
}

/// A selection made before editing the manifest, so resolution and validation use one commit.
pub struct GitCheckout {
    pub path: PathBuf,
    pub commit: String,
    url: String,
    reference: GitRef,
}

/// An operation using the shared Git cache. It holds the cache lock while changing the cache.
pub struct GitCache {
    offline: bool,
    prompt: bool,
    lock: Option<std::fs::File>,
    refreshed: BTreeSet<String>,
}

impl GitCache {
    pub fn new(offline: bool, prompt: bool) -> Self {
        Self { offline, prompt, lock: None, refreshed: BTreeSet::new() }
    }

    pub fn checkout(
        &mut self,
        label: &str,
        url: &str,
        reference: &GitRef,
        pinned: Option<&str>,
    ) -> Result<GitCheckout, String> {
        reference.validate()?;
        self.hold()?;
        let commit = match pinned {
            Some(commit) => commit.to_string(),
            None => self.resolve(label, url, reference)?,
        };
        let (path, _) = self.check_out(label, url, &commit)?;
        Ok(GitCheckout { path, commit, url: url.into(), reference: reference.clone() })
    }

    /// Also detect links from the Git tree on systems that check them out as plain files.
    pub fn template_dir(
        &self,
        checkout: &GitCheckout,
        dir: &Path,
    ) -> Result<(PathBuf, Option<Vec<u8>>), String> {
        let path = repository_dir(&checkout.path, dir)?;
        let relative = path
            .strip_prefix(dunce::canonicalize(&checkout.path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        let relative = relative
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        let mut args = vec!["--literal-pathspecs", "ls-tree", "-r", "-z", &checkout.commit, "--"];
        if !relative.is_empty() {
            args.push(&relative);
        }
        let db = db_dir(&checkout.url);
        let entries = self.git(&db, &args)?;
        if let Some(entry) = entries
            .split('\0')
            .find(|entry| entry.starts_with("120000 ") || entry.starts_with("160000 "))
        {
            let name = entry.split_once('\t').map_or(entry, |(_, name)| name);
            return Err(format!("git template entry `{name}` is a symbolic link or a submodule"));
        }
        // Take the lockfile from the commit, even if Git applies a working-tree filter.
        let lock_path = if relative.is_empty() {
            LOCKFILE.to_string()
        } else {
            format!("{relative}/{LOCKFILE}")
        };
        let lock = entries
            .split('\0')
            .any(|entry| entry.split_once('\t').is_some_and(|(_, name)| name == lock_path))
            .then(|| {
                self.git_bytes(
                    &db,
                    &["cat-file", "blob", &format!("{}:{lock_path}", checkout.commit)],
                )
            })
            .transpose()?;
        Ok((path, lock))
    }

    /// Hold the lock of `$EBE_HOME/git` from now on.
    fn hold(&mut self) -> Result<(), String> {
        if self.lock.is_some() {
            return Ok(());
        }
        let dir = ebe_home().join("git");
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(".lock"))
            .map_err(|e| e.to_string())?;
        file.lock().map_err(|e| format!("cannot lock {}: {e}", dir.display()))?;
        self.lock = Some(file);
        Ok(())
    }

    /// The commit `reference` names in the repository at `url`, fetching it first unless
    /// offline.
    fn resolve(&mut self, label: &str, url: &str, reference: &GitRef) -> Result<String, String> {
        self.hold()?;
        let db = db_dir(url);
        if !db.join("HEAD").is_file() {
            if self.offline {
                return Err(format!(
                    "{label} was never fetched from `{url}`, and `--offline` does not fetch"
                ));
            }
            std::fs::create_dir_all(&db)
                .map_err(|e| format!("cannot create {}: {e}", db.display()))?;
            self.git(&db, &["init", "--quiet", "--bare"])?;
        }
        let spec = format!("{}^{{commit}}", reference.spec());
        let parse = |spec: &str| {
            self.git(&db, &["rev-parse", "--verify", "--quiet", "--end-of-options", spec])
        };
        if matches!(reference, GitRef::Rev(rev) if object_id(rev))
            && let Ok(commit) = parse(&spec)
        {
            return Ok(commit);
        }
        if !self.offline && !self.refreshed.contains(url) {
            let refs = [
                "+refs/heads/*:refs/remotes/origin/*",
                "+refs/tags/*:refs/tags/*",
                "+HEAD:refs/remotes/origin/HEAD",
            ];
            let mut fetched = self.fetch(&db, url, &refs, true);
            if fetched.is_err() && *reference != GitRef::Default {
                // A repository can have branches and tags while its HEAD is unset.
                fetched = self.fetch(&db, url, &refs[..2], true).or(fetched);
            }
            fetched.map_err(|e| format!("{label}: cannot fetch `{url}`: {e}"))?;
            self.refreshed.insert(url.to_string());
        }
        let parse = |spec: &str| {
            self.git(&db, &["rev-parse", "--verify", "--quiet", "--end-of-options", spec])
        };
        if let Ok(commit) = parse(&spec) {
            return Ok(commit);
        }
        let missing = format!("{label}: `{url}` has no {}", reference.key());
        if let GitRef::Rev(rev) = reference
            && !self.offline
            && valid_ref_name(rev)
            && !rev.starts_with(['+', '-'])
        {
            // Ask for a commit that no advertised branch or tag reaches.
            self.fetch(&db, url, &[rev], false).map_err(|e| format!("{missing}: {e}"))?;
            return parse("FETCH_HEAD^{commit}").map_err(|_| missing);
        }
        Err(if self.offline {
            format!("{missing} in the cache, and `--offline` does not fetch")
        } else {
            missing
        })
    }

    /// The checkout of `commit`, made first when there is none.
    fn check_out(
        &mut self,
        label: &str,
        url: &str,
        commit: &str,
    ) -> Result<(PathBuf, bool), String> {
        if !object_id(commit) {
            return Err(format!("{label}: invalid Git commit ID"));
        }
        let dir = checkout_dir(url, commit);
        if is_checked_out(&dir) {
            return Ok((dir, false));
        }
        self.hold()?;
        if is_checked_out(&dir) {
            return Ok((dir, false));
        }
        let db = db_dir(url);
        let present = db.join("HEAD").is_file()
            && self.git(&db, &["cat-file", "-e", &format!("{commit}^{{commit}}")]).is_ok();
        if !present {
            if self.offline {
                return Err(format!(
                    "{label}: commit {} was never fetched, and `--offline` does not fetch",
                    short(commit)
                ));
            }
            if !db.join("HEAD").is_file() {
                std::fs::create_dir_all(&db)
                    .map_err(|e| format!("cannot create {}: {e}", db.display()))?;
                self.git(&db, &["init", "--quiet", "--bare"])?;
            }
            self.fetch(&db, url, &[commit], false)
                .map_err(|e| format!("{label}: cannot fetch `{url}`: {e}"))?;
        }
        let parent = dir.parent().ok_or("no parent directory")?;
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        let tmp = parent.join(format!(".tmp-{}-{}", short(commit), std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let made = (|| {
            self.run_git(
                None,
                &["clone", "--quiet", "--shared", "--no-checkout", &path_arg(&db), &path_arg(&tmp)],
            )?;
            self.run_git(
                Some(&tmp),
                &["-c", "advice.detachedHead=false", "checkout", "--quiet", "--detach", commit],
            )?;
            std::fs::remove_dir_all(tmp.join(".git")).map_err(|e| e.to_string())?;
            let mut marker = std::fs::File::create(tmp.join(MARKER)).map_err(|e| e.to_string())?;
            writeln!(marker, "{url}\n{commit}").map_err(|e| e.to_string())?;
            Ok::<(), String>(())
        })();
        if let Err(e) = made {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(format!("{label}: cannot check out {}: {e}", short(commit)));
        }
        if std::fs::rename(&tmp, &dir).is_err() {
            // made by another process meanwhile
            let _ = std::fs::remove_dir_all(&tmp);
            if !is_checked_out(&dir) {
                return Err(format!("{label}: cannot move the checkout to {}", dir.display()));
            }
        }
        Ok((dir, true))
    }

    fn fetch(&self, db: &Path, url: &str, refspecs: &[&str], prune: bool) -> Result<(), String> {
        let mut args = vec!["fetch", "--quiet", "--force", "--no-tags"];
        if prune {
            args.push("--prune");
        }
        args.extend(["--", url]);
        args.extend_from_slice(refspecs);
        self.git(db, &args).map(|_| ())
    }

    fn git(&self, db: &Path, args: &[&str]) -> Result<String, String> {
        self.git_bytes(db, args).map(|out| String::from_utf8_lossy(&out).trim().to_string())
    }

    fn git_bytes(&self, db: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
        let path = path_arg(db);
        let mut all = vec!["--git-dir", &path];
        all.extend_from_slice(args);
        self.run_git(None, &all)
    }

    fn run_git(&self, dir: Option<&Path>, args: &[&str]) -> Result<Vec<u8>, String> {
        let mut command = Command::new("git");
        command.args(args);
        if let Some(dir) = dir {
            command.current_dir(dir);
        }
        if !self.prompt {
            command.env("GIT_TERMINAL_PROMPT", "0");
        }
        let out = command.output().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "Git dependencies and templates need the `git` command, which was not found"
                    .to_string()
            } else {
                format!("cannot run git: {e}")
            }
        })?;
        if !out.status.success() {
            let text = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if text.is_empty() {
                format!("git {} failed", args.first().unwrap_or(&""))
            } else {
                text
            });
        }
        Ok(out.stdout)
    }
}

pub fn repository_dir(checkout: &Path, dir: &Path) -> Result<PathBuf, String> {
    validate_git_dir(dir)?;
    let checkout = dunce::canonicalize(checkout)
        .map_err(|e| format!("cannot open checkout {}: {e}", checkout.display()))?;
    let dir = git_relative_dir(dir);
    if dir.as_os_str().is_empty() {
        return Ok(checkout);
    }
    let mut path = checkout.clone();
    for component in dir.components() {
        path.push(component);
        let kind = std::fs::symlink_metadata(&path)
            .map_err(|e| format!("cannot open repository directory `{}`: {e}", dir.display()))?;
        if !kind.is_dir() {
            return Err(format!("`{}` must name a directory inside the repository", dir.display()));
        }
    }
    let path = dunce::canonicalize(&path)
        .map_err(|e| format!("cannot open repository directory `{}`: {e}", dir.display()))?;
    if path.starts_with(checkout) {
        Ok(path)
    } else {
        Err(format!("`{}` must name a directory inside the repository", dir.display()))
    }
}

/// A path as git takes it on the command line.
fn path_arg(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// A hash of the files of a checkout: their paths and contents, in order.
fn tree_hash(dir: &Path) -> Result<String, String> {
    let mut files = Vec::new();
    collect(dir, dir, &mut files)?;
    files.sort();
    let mut hasher = blake3::Hasher::new();
    for rel in &files {
        let bytes = std::fs::read(dir.join(rel))
            .map_err(|e| format!("cannot read {}: {e}", dir.join(rel).display()))?;
        hasher.update(rel.as_bytes());
        hasher.update(&[0]);
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

fn dir_mtime_key(dir: &Path) -> Option<String> {
    let stamp = ebe_cache::file_stamp(dir).ok()?;
    Some(format!("{}:{}", stamp.modified.0, stamp.modified.1))
}

fn stamp_matches(dir: &Path, commit: &str, tree: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(dir.join(STAMP_FILE)) else { return false };
    let Some(mtime) = dir_mtime_key(dir) else { return false };
    text.trim() == format!("{commit} {tree} {mtime}")
}

fn write_stamp(dir: &Path, commit: &str, tree: &str) -> std::io::Result<()> {
    let Some(mtime) = dir_mtime_key(dir) else { return Ok(()) };
    std::fs::write(dir.join(STAMP_FILE), format!("{commit} {tree} {mtime}\n"))
}

fn collect(base: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), String> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let name = entry.file_name();
        // what Ebe writes into a package it builds is not part of the package
        if dir == base && (name == MARKER || name == STAMP_FILE || name == ".ebe") {
            continue;
        }
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if kind.is_dir() {
            collect(base, &path, out)?;
        } else if kind.is_file() {
            let rel = path.strip_prefix(base).map_err(|e| e.to_string())?;
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_are_readable_and_tell_addresses_apart() {
        let a = slug("https://github.com/ebe-lang/json.git");
        let b = slug("https://gitlab.com/ebe-lang/json.git");
        assert!(a.starts_with("json-") && b.starts_with("json-"), "{a} {b}");
        assert_ne!(a, b);
        assert!(slug("file:///tmp/x y/repo").starts_with("repo-"));
        assert!(slug("git@host:team/pkg").starts_with("pkg-"));
    }

    #[test]
    fn references_have_keys_for_the_lock_file() {
        assert_eq!(GitRef::Tag("v1".into()).key(), "tag v1");
        assert_eq!(GitRef::Default.key(), "default");
        let lock = Lock {
            version: 1,
            packages: vec![Locked {
                name: "json".into(),
                git: "u".into(),
                reference: "tag v1".into(),
                commit: "c".repeat(40),
                tree: "t".into(),
            }],
        };
        let text = toml::to_string(&lock).unwrap();
        assert!(text.contains("[[package]]") && text.contains("ref = \"tag v1\""), "{text}");
        assert_eq!(toml::from_str::<Lock>(&text).unwrap(), lock);
        assert!(lock.find("json", "u", &GitRef::Tag("v1".into())).is_some());
        assert!(lock.find("json", "u", &GitRef::Tag("v2".into())).is_none());
    }
}
