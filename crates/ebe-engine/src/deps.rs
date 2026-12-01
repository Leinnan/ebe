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
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::workspace::{Manifest, read_manifest};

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
    let user = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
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
            Ok(text) => toml::from_str(&text).map_err(|e| format!("invalid {}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Lock { version: 1, packages: Vec::new() }),
            Err(e) => Err(format!("cannot read {}: {e}", path.display())),
        }
    }

    fn write(&self, root: &Path) -> Result<(), String> {
        let path = root.join(LOCKFILE);
        let body = toml::to_string(self).map_err(|e| e.to_string())?;
        let text = format!("# Written by `ebe`: the commit each git dependency is pinned to. Commit this file.\n\n{body}");
        let tmp = root.join(format!(".{LOCKFILE}.tmp"));
        std::fs::write(&tmp, text).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &path).map_err(|e| format!("cannot write {}: {e}", path.display()))
    }

    /// The pin of dependency `name`, when it was made for the same address and reference.
    pub fn find(&self, name: &str, url: &str, reference: &GitRef) -> Option<&Locked> {
        self.packages.iter().find(|p| p.name == name && p.git == url && p.reference == reference.key())
    }
}

/// A short name for a repository, readable and unique: its last part and a hash of the
/// whole address.
fn slug(url: &str) -> String {
    let last = url.trim_end_matches('/').rsplit(['/', ':', '\\']).next().unwrap_or("repo");
    let last = last.strip_suffix(".git").unwrap_or(last);
    let clean: String = last.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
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
    /// Resolve these dependencies again, ignoring their pins: `Some(empty)` for all of them.
    pub update: Option<Vec<String>>,
    /// Let git ask for a password or a passphrase on the terminal. Off under an editor,
    /// where nobody would see the question.
    pub prompt: bool,
}

/// Whether git may ask on the terminal; set by `sync`.
static PROMPT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What `sync` did.
#[derive(Debug, Clone, Default)]
pub struct SyncReport {
    /// Dependencies newly checked out, as `name commit`.
    pub fetched: Vec<String>,
    /// Pins that changed, as `name old -> new`.
    pub changed: Vec<String>,
    /// Whether the project has any git dependency.
    pub any: bool,
}

/// Fetch and check out the git dependencies of the project at `root` and of its
/// dependencies, and bring `ebe.lock` up to date.
pub fn sync(root: &Path, options: &SyncOptions) -> Result<SyncReport, String> {
    PROMPT.store(options.prompt, std::sync::atomic::Ordering::Relaxed);
    // a manifest that cannot be read is for the daemon to report, where it is wrong
    let Ok(manifest) = read_manifest(root) else { return Ok(SyncReport::default()) };
    let old = Lock::read(root)?;
    let mut sync = Sync {
        options,
        old: &old,
        pins: BTreeMap::new(),
        visiting: BTreeSet::new(),
        report: SyncReport::default(),
        lock: None,
    };
    sync.visit(root, &manifest)?;
    let packages: Vec<Locked> = sync.pins.into_values().collect();
    let new = Lock { version: 1, packages };
    let mut report = sync.report;
    report.any = !new.packages.is_empty();
    for p in &new.packages {
        if let Some(before) = old.packages.iter().find(|o| o.name == p.name)
            && before.commit != p.commit
        {
            report.changed.push(format!("{} {} -> {}", p.name, short(&before.commit), short(&p.commit)));
        }
    }
    let exists = root.join(LOCKFILE).is_file();
    if new != old && (exists || !new.packages.is_empty()) {
        if options.locked {
            return Err(format!("{LOCKFILE} is not up to date with ebe.toml, and `--locked` keeps it as it is"));
        }
        if new.packages.is_empty() {
            std::fs::remove_file(root.join(LOCKFILE)).map_err(|e| e.to_string())?;
        } else {
            new.write(root)?;
        }
    }
    Ok(report)
}

fn short(commit: &str) -> &str {
    &commit[..commit.len().min(12)]
}

struct Sync<'a> {
    options: &'a SyncOptions,
    old: &'a Lock,
    pins: BTreeMap<String, Locked>,
    /// Canonical directories currently on the recursion stack, to reject path-dep cycles.
    visiting: BTreeSet<PathBuf>,
    report: SyncReport,
    /// Held while git runs, so that two `ebe` processes do not fetch into the same place.
    lock: Option<std::fs::File>,
}

impl Sync<'_> {
    /// Fetch what the dependencies of the package at `dir` need. What is wrong with a
    /// manifest is left to the daemon, which reports it where it is.
    fn visit(&mut self, dir: &Path, manifest: &Manifest) -> Result<(), String> {
        let canonical = dunce::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        if !self.visiting.insert(canonical.clone()) {
            return Err(format!("cyclic dependency involving `{}`", dir.display()));
        }
        let result = self.visit_inner(dir, manifest);
        self.visiting.remove(&canonical);
        result
    }

    fn visit_inner(&mut self, dir: &Path, manifest: &Manifest) -> Result<(), String> {
        for (name, dep) in &manifest.dependencies {
            let Ok(source) = dep.source() else { continue };
            match source {
                crate::workspace::Source::Path(path) => {
                    let target = dir.join(path);
                    if let Ok(nested) = read_manifest(&target) {
                        self.visit(&target, &nested)?;
                    }
                }
                crate::workspace::Source::Git { url, reference, dir: inner } => {
                    if let Some(pinned) = self.pins.get(name) {
                        if pinned.git != url || pinned.reference != reference.key() {
                            return Err(format!(
                                "dependency `{name}` is asked for from two places: `{}` ({}) and `{url}` ({})",
                                pinned.git,
                                pinned.reference,
                                reference.key()
                            ));
                        }
                        continue;
                    }
                    let update = self.options.update.as_ref().is_some_and(|names| names.is_empty() || names.contains(name));
                    let pinned = if update { None } else { self.old.find(name, &url, &reference).cloned() };
                    let commit = match &pinned {
                        Some(p) => p.commit.clone(),
                        None => {
                            if self.options.locked {
                                return Err(format!(
                                    "dependency `{name}` is not pinned in {LOCKFILE}, and `--locked` keeps it as it is"
                                ));
                            }
                            self.resolve(name, &url, &reference)?
                        }
                    };
                    let checkout = self.check_out(name, &url, &commit)?;
                    let verify = self.options.update.is_some()
                        || std::env::var_os("EBE_VERIFY_DEPS").is_some();
                    let mut tree = if !verify
                        && let Some(p) = &pinned
                        && stamp_matches(&checkout, &commit, &p.tree)
                    {
                        p.tree.clone()
                    } else {
                        let computed = tree_hash(&checkout)?;
                        let _ = write_stamp(&checkout, &commit, &computed);
                        computed
                    };
                    if let Some(p) = &pinned
                        && p.tree != tree
                    {
                        // something changed the files of the checkout: check it out again
                        std::fs::remove_dir_all(&checkout).map_err(|e| format!("cannot remove {}: {e}", checkout.display()))?;
                        let again = self.check_out(name, &url, &commit)?;
                        tree = tree_hash(&again)?;
                        let _ = write_stamp(&again, &commit, &tree);
                    }
                    self.pins.insert(
                        name.clone(),
                        Locked { name: name.clone(), git: url.clone(), reference: reference.key(), commit, tree },
                    );
                    let package = checkout.join(&inner);
                    if let Ok(nested) = read_manifest(&package) {
                        self.visit(&package, &nested)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Hold the lock of `$EBE_HOME/git` from now on.
    fn hold(&mut self) -> Result<(), String> {
        if self.lock.is_some() {
            return Ok(());
        }
        let dir = ebe_home().join("git");
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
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
    fn resolve(&mut self, name: &str, url: &str, reference: &GitRef) -> Result<String, String> {
        self.hold()?;
        let db = db_dir(url);
        if !db.join("HEAD").is_file() {
            if self.options.offline {
                return Err(format!("dependency `{name}` was never fetched from `{url}`, and `--offline` does not fetch"));
            }
            std::fs::create_dir_all(&db).map_err(|e| format!("cannot create {}: {e}", db.display()))?;
            git(&db, &["init", "--quiet", "--bare"])?;
        }
        if !self.options.offline {
            fetch(&db, url, &["+refs/heads/*:refs/remotes/origin/*", "+refs/tags/*:refs/tags/*", "+HEAD:refs/remotes/origin/HEAD"])
                .map_err(|e| format!("dependency `{name}`: cannot fetch `{url}`: {e}"))?;
        }
        match git(&db, &["rev-parse", "--verify", "--quiet", &format!("{}^{{commit}}", reference.spec())]) {
            Ok(commit) => Ok(commit),
            Err(_) => {
                if let GitRef::Rev(rev) = reference
                    && !self.options.offline
                {
                    // a commit no branch or tag reaches: ask for it by itself
                    fetch(&db, url, &[rev]).map_err(|e| format!("dependency `{name}`: `{url}` has no {}: {e}", reference.key()))?;
                    return git(&db, &["rev-parse", "--verify", "--quiet", "FETCH_HEAD^{commit}"])
                        .map_err(|_| format!("dependency `{name}`: `{url}` has no {}", reference.key()));
                }
                Err(format!("dependency `{name}`: `{url}` has no {}", reference.key()))
            }
        }
    }

    /// The checkout of `commit`, made first when there is none.
    fn check_out(&mut self, name: &str, url: &str, commit: &str) -> Result<PathBuf, String> {
        let dir = checkout_dir(url, commit);
        if is_checked_out(&dir) {
            return Ok(dir);
        }
        self.hold()?;
        if is_checked_out(&dir) {
            return Ok(dir);
        }
        let db = db_dir(url);
        let present = db.join("HEAD").is_file() && git(&db, &["cat-file", "-e", &format!("{commit}^{{commit}}")]).is_ok();
        if !present {
            if self.options.offline {
                return Err(format!("dependency `{name}`: commit {} was never fetched, and `--offline` does not fetch", short(commit)));
            }
            if !db.join("HEAD").is_file() {
                std::fs::create_dir_all(&db).map_err(|e| format!("cannot create {}: {e}", db.display()))?;
                git(&db, &["init", "--quiet", "--bare"])?;
            }
            fetch(&db, url, &[commit]).map_err(|e| format!("dependency `{name}`: cannot fetch `{url}`: {e}"))?;
        }
        let parent = dir.parent().ok_or("no parent directory")?;
        std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        let tmp = parent.join(format!(".tmp-{}-{}", short(commit), std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let made = (|| {
            run_git(None, &["clone", "--quiet", "--shared", "--no-checkout", &path_arg(&db), &path_arg(&tmp)])?;
            run_git(Some(&tmp), &["-c", "advice.detachedHead=false", "checkout", "--quiet", "--detach", commit])?;
            std::fs::remove_dir_all(tmp.join(".git")).map_err(|e| e.to_string())?;
            let mut marker = std::fs::File::create(tmp.join(MARKER)).map_err(|e| e.to_string())?;
            writeln!(marker, "{url}\n{commit}").map_err(|e| e.to_string())?;
            Ok::<(), String>(())
        })();
        if let Err(e) = made {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(format!("dependency `{name}`: cannot check out {}: {e}", short(commit)));
        }
        if std::fs::rename(&tmp, &dir).is_err() {
            // made by another process meanwhile
            let _ = std::fs::remove_dir_all(&tmp);
            if !is_checked_out(&dir) {
                return Err(format!("dependency `{name}`: cannot move the checkout to {}", dir.display()));
            }
        }
        self.report.fetched.push(format!("{name} {}", short(commit)));
        Ok(dir)
    }
}

/// A path as git takes it on the command line.
fn path_arg(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Fetch `refspecs` from `url` into the bare repository `db`.
fn fetch(db: &Path, url: &str, refspecs: &[&str]) -> Result<(), String> {
    let mut args = vec!["fetch", "--quiet", "--force", "--no-tags", url];
    args.extend_from_slice(refspecs);
    git(db, &args).map(|_| ())
}

/// Run git on the bare repository `db`, giving back what it printed.
fn git(db: &Path, args: &[&str]) -> Result<String, String> {
    let mut all = vec!["--git-dir".to_string(), path_arg(db)];
    all.extend(args.iter().map(|a| a.to_string()));
    let refs: Vec<&str> = all.iter().map(String::as_str).collect();
    run_git(None, &refs)
}

fn run_git(dir: Option<&Path>, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");
    command.args(args);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    // never wait for a password nobody is there to type
    if !PROMPT.load(std::sync::atomic::Ordering::Relaxed) {
        command.env("GIT_TERMINAL_PROMPT", "0");
    }
    let out = command.output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "git dependencies need the `git` command, which was not found".to_string()
        } else {
            format!("cannot run git: {e}")
        }
    })?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if text.is_empty() { format!("git {} failed", args.first().unwrap_or(&"")) } else { text });
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// A hash of the files of a checkout: their paths and contents, in order.
fn tree_hash(dir: &Path) -> Result<String, String> {
    let mut files = Vec::new();
    collect(dir, dir, &mut files)?;
    files.sort();
    let mut hasher = blake3::Hasher::new();
    for rel in &files {
        let bytes = std::fs::read(dir.join(rel)).map_err(|e| format!("cannot read {}: {e}", dir.join(rel).display()))?;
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
    let entries = std::fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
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
