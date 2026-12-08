use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{GitCache, GitCheckout, LOCKFILE, Lock, SyncOptions, SyncReport, resolve_project};
use crate::workspace::{MANIFEST, parse_manifest, read_manifest};

const JOURNAL: &str = "dependencies-edit.toml";

/// Serializes changes to a project's manifest and dependency pins.
pub struct Project<'a> {
    root: &'a Path,
    state: PathBuf,
    _lock: File,
}

/// The manifest is installed last. Its contents tell recovery whether to keep the new pins.
#[derive(Serialize, Deserialize)]
struct PendingEdit {
    manifest: String,
    previous_lock: Option<String>,
}

impl<'a> Project<'a> {
    pub fn open(root: &'a Path) -> Result<Self, String> {
        let state = root.join(".ebe");
        fs::create_dir_all(&state)
            .map_err(|e| format!("cannot create {}: {e}", state.display()))?;
        let path = state.join("dependencies.lock");
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
        lock.lock()
            .map_err(|e| format!("cannot lock {}: {e}", path.display()))?;
        let project = Self {
            root,
            state,
            _lock: lock,
        };
        project.recover()?;
        Ok(project)
    }

    pub fn recover_pending(root: &'a Path) -> Result<(), String> {
        let journal = root.join(".ebe").join(JOURNAL);
        if journal
            .try_exists()
            .map_err(|e| format!("cannot inspect {}: {e}", journal.display()))?
        {
            Self::open(root)?;
        }
        Ok(())
    }

    pub fn sync(&self, options: &SyncOptions) -> Result<SyncReport, String> {
        let manifest = match read_manifest(self.root) {
            Ok(manifest) => manifest,
            // Builds continue to let the daemon report errors in the manifest.
            Err(_) if options.update.is_none() => return Ok(SyncReport::default()),
            Err(error) => return Err(error),
        };
        let old = Lock::read(self.root)?;
        let git = GitCache::new(options.offline, options.prompt);
        let (new, report) = resolve_project(self.root, &manifest, &old, options, None, git)?;
        if let Change::Replace(text) = lock_change(&old, &new, options)? {
            self.write_lock(text.as_deref())?;
        }
        Ok(report)
    }

    /// Validate the prospective project and install an optional new lockfile with its manifest.
    pub fn edit(
        &self,
        before: &str,
        manifest: &str,
        options: &SyncOptions,
        selection: Option<(&str, &GitCheckout)>,
        git: GitCache,
    ) -> Result<(), String> {
        let manifest_path = self.root.join(MANIFEST);
        let parsed = parse_manifest(&manifest_path, manifest)?;
        let lock_path = self.root.join(LOCKFILE);
        let previous_lock = read_optional(&lock_path)?;
        let old = match &previous_lock {
            Some(text) => Lock::parse(&lock_path, text)?,
            None => Lock {
                version: 1,
                packages: Vec::new(),
            },
        };
        let (new, _) = resolve_project(self.root, &parsed, &old, options, selection, git)?;
        let change = lock_change(&old, &new, options)?;
        if read_optional(&manifest_path)?.as_deref() != Some(before)
            || read_optional(&lock_path)? != previous_lock
        {
            return Err(
                "ebe.toml or ebe.lock changed while resolving dependencies; retry the edit".into(),
            );
        }
        if before == manifest {
            if let Change::Replace(text) = change {
                self.write_lock(text.as_deref())?;
            }
            return Ok(());
        }

        let staged_manifest = self.stage("dependencies-manifest.tmp", manifest)?;
        if let Change::Replace(text) = change {
            let staged_lock = text
                .as_deref()
                .map(|text| self.stage("dependencies-pin.tmp", text))
                .transpose()?;
            let pending = PendingEdit {
                manifest: manifest.to_string(),
                previous_lock,
            };
            let journal = toml::to_string(&pending).map_err(|e| e.to_string())?;
            let staged_journal = self.stage("dependencies-journal.tmp", &journal)?;
            install(&staged_journal, &self.journal())?;
            let result = publish_lock(staged_lock.as_deref(), &lock_path)
                .and_then(|()| install(&staged_manifest, &manifest_path));
            if let Err(error) = result {
                self.recover()
                    .map_err(|e| format!("{error}; could not recover the dependency edit: {e}"))?;
                return Err(error);
            }
            // The edit is committed. A journal left by an interrupted cleanup is harmless.
            let _ = fs::remove_file(self.journal());
        } else {
            install(&staged_manifest, &manifest_path)?;
        }
        Ok(())
    }

    fn stage(&self, name: &str, text: &str) -> Result<PathBuf, String> {
        let path = self.state.join(name);
        let write = || {
            let mut file = File::create(&path)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()
        };
        write().map_err(|e| format!("cannot prepare {}: {e}", path.display()))?;
        Ok(path)
    }

    fn write_lock(&self, text: Option<&str>) -> Result<(), String> {
        let staged = text
            .map(|text| self.stage("dependencies-pin.tmp", text))
            .transpose()?;
        publish_lock(staged.as_deref(), &self.root.join(LOCKFILE))
    }

    fn journal(&self) -> PathBuf {
        self.state.join(JOURNAL)
    }

    fn recover(&self) -> Result<(), String> {
        let journal = self.journal();
        let Some(text) = read_optional(&journal)? else {
            return Ok(());
        };
        let pending: PendingEdit =
            toml::from_str(&text).map_err(|e| format!("invalid {}: {e}", journal.display()))?;
        if read_optional(&self.root.join(MANIFEST))?.as_deref() != Some(&pending.manifest) {
            self.write_lock(pending.previous_lock.as_deref())?;
        }
        fs::remove_file(&journal).map_err(|e| format!("cannot remove {}: {e}", journal.display()))
    }
}

enum Change {
    Keep,
    Replace(Option<String>),
}

fn lock_change(old: &Lock, new: &Lock, options: &SyncOptions) -> Result<Change, String> {
    if new == old || (new.packages.is_empty() && old.packages.is_empty()) {
        return Ok(Change::Keep);
    }
    if options.locked {
        return Err(format!(
            "{LOCKFILE} is not up to date with ebe.toml, and `--locked` keeps it as it is"
        ));
    }
    let pins = if new.packages.is_empty() {
        None
    } else {
        Some(new.render()?)
    };
    Ok(Change::Replace(pins))
}

fn read_optional(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

fn install(from: &Path, to: &Path) -> Result<(), String> {
    fs::rename(from, to).map_err(|e| format!("cannot write {}: {e}", to.display()))
}

fn publish_lock(staged: Option<&Path>, path: &Path) -> Result<(), String> {
    if let Some(staged) = staged {
        return install(staged, path);
    }
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("cannot remove {}: {e}", path.display())),
    }
}
