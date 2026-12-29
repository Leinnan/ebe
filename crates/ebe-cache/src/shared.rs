//! The machine-wide cache, next to each project's own.
//!
//! A project's `.ebe` keeps what its builds made, in a redb database and in files, and looks
//! there first. What it does not find there it looks for here, in a store that every project
//! of this user shares: the archives of C packages and of Rust crates, the syntax, items and
//! checked files of the front end, and object code. A second checkout of a project, another
//! project on the same packages, or a worktree, then finds most of its build made already.
//!
//! The store is a tree of plain files, named after the fingerprint of what made them, under
//! `$EBE_CACHE_DIR` (else `$EBE_HOME/cache`, else `~/.ebe/cache`): `v1/<namespace>/<ab>/<hex>`.
//! A database would admit one process at a time, and every project has daemons of its own.
//! A file is written beside its place and renamed into it, so that no reader ever sees half
//! of one; a reader that finds nothing has missed, never failed. What a project takes from
//! here it copies into its own `.ebe` (a clone on APFS, so nearly free), so that a file this
//! store lets go of never breaks a project.
//!
//! Only what is named after everything that decides its bytes may be put here: the
//! namespaces of what the compiler makes carry its build id ([`SharedStore::compiler`]), so
//! that another compiler never reads them.
//!
//! The store is kept under a size (`EBE_CACHE_SIZE`, 10 GiB unless set): reading a file
//! marks it used, and at most once an hour a process lets go of the files used longest ago
//! until the store is under nine tenths of its size, and of the namespaces of compilers not
//! used for a week. `EBE_SHARED_CACHE=0` turns the store off.

use std::fs::{File, OpenOptions};
use std::io;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use crate::{Hash, hex};

/// Where the store's files go, apart from the root that `EBE_CACHE_DIR` names.
const LAYOUT: &str = "v1";

/// What a store holds unless `EBE_CACHE_SIZE` says otherwise.
pub const DEFAULT_SIZE: u64 = 10 << 30;

/// How often a store lets go of files it was holding beyond its size.
const GC_EVERY: Duration = Duration::from_secs(60 * 60);

/// How long the namespaces of a compiler that no build used are kept.
const COMPILER_KEPT: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Half-written files older than this belong to a process that is gone.
const STALE_PARTIAL: Duration = Duration::from_secs(24 * 60 * 60);

/// The file in a copy of the core library's sources that says how each file was when it
/// was last compared with what the compiler has built in: see `materialise_core` in the
/// engine, which writes and reads it.
pub const CORE_VERIFIED: &str = ".ready";

/// The prefix of the namespaces of one compiler's build.
const COMPILER_PREFIX: &str = "compiler-";

/// What `EBE_CACHE_DIR`, `EBE_HOME` and the home directory say the store's root is.
pub fn default_root() -> PathBuf {
    if let Some(dir) = std::env::var_os("EBE_CACHE_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    let home = match std::env::var_os("EBE_HOME").filter(|h| !h.is_empty()) {
        Some(home) => PathBuf::from(home),
        None => {
            let user = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .unwrap_or_default();
            PathBuf::from(user).join(".ebe")
        }
    };
    home.join("cache")
}

/// Whether `EBE_SHARED_CACHE` leaves the store on.
pub fn enabled() -> bool {
    !matches!(std::env::var("EBE_SHARED_CACHE").as_deref(), Ok("0" | "off" | "false" | "no"))
}

/// The size `EBE_CACHE_SIZE` asks for: bytes, or a number with `K`, `M`, `G` or `T` (powers
/// of 1024). `None` for text that is not one.
pub fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim();
    let upper = text.to_ascii_uppercase();
    let trimmed = upper.trim_end_matches("IB").trim_end_matches('B');
    let (number, shift) = match trimmed.chars().last()? {
        'K' => (&trimmed[..trimmed.len() - 1], 10),
        'M' => (&trimmed[..trimmed.len() - 1], 20),
        'G' => (&trimmed[..trimmed.len() - 1], 30),
        'T' => (&trimmed[..trimmed.len() - 1], 40),
        _ => (trimmed, 0),
    };
    let number: f64 = number.trim().parse().ok()?;
    (number.is_finite() && number >= 0.0).then(|| (number * (1u64 << shift) as f64) as u64)
}

/// What `EBE_CACHE_SIZE` asks the store to stay under.
pub fn configured_size() -> u64 {
    std::env::var("EBE_CACHE_SIZE").ok().and_then(|s| parse_size(&s)).unwrap_or(DEFAULT_SIZE)
}

/// The store of this process, opened the first time it is asked for; `None` when it is
/// turned off or its directory cannot be made.
pub fn global() -> Option<&'static SharedStore> {
    STORE
        .get_or_init(|| {
            if !enabled() {
                return None;
            }
            let store = SharedStore::open(&default_root(), configured_size()).ok()?;
            store.collect_when_due();
            Some(store)
        })
        .as_ref()
}

/// The store of this process, once [`global`] opened it.
static STORE: OnceLock<Option<SharedStore>> = OnceLock::new();

/// Wait until what this process gave the store to write is written. A process that ends
/// without it loses those files, which is no error: they are made again.
pub fn flush() {
    if let Some(Some(store)) = STORE.get() {
        store.flush();
    }
}

/// What the background writer is given to do.
enum Job {
    Put { path: PathBuf, bytes: Vec<u8> },
    Touch(PathBuf),
    Flush(Sender<()>),
}

/// A machine-wide store of files named after their fingerprints.
pub struct SharedStore {
    /// `<root>/v1`.
    dir: PathBuf,
    size: u64,
    writer: Mutex<Option<Sender<Job>>>,
}

/// What a store holds, by namespace.
#[derive(Debug, Default, Clone)]
pub struct Stats {
    pub files: u64,
    pub bytes: u64,
    pub namespaces: Vec<(String, u64, u64)>,
}

/// What a collection let go of.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Collected {
    pub files: u64,
    pub bytes: u64,
    pub left: u64,
}

impl SharedStore {
    /// The store under `root`, which is made when it is not there.
    pub fn open(root: &Path, size: u64) -> io::Result<SharedStore> {
        let dir = root.join(LAYOUT);
        std::fs::create_dir_all(&dir)?;
        Ok(SharedStore { dir, size, writer: Mutex::new(None) })
    }

    /// The directory the store's files are in.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The size the store keeps under.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The namespace `name` of the compiler build `build_id`: what one compiler makes is
    /// never read by another. Marks the compiler used, for [`SharedStore::collect`].
    pub fn compiler(&self, build_id: &str, name: &str) -> String {
        let safe: String = build_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' })
            .collect();
        static MARKED: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let mut marked = MARKED.lock().unwrap_or_else(|e| e.into_inner());
        if !marked.contains(&safe) {
            let dir = self.dir.join(format!("{COMPILER_PREFIX}{safe}"));
            if std::fs::create_dir_all(&dir).is_ok() {
                let _ = touch_now(&dir.join(".used"), true);
            }
            marked.push(safe.clone());
        }
        format!("{COMPILER_PREFIX}{safe}/{name}")
    }

    /// Where the file of `key` in `namespace` is, with `extension` (empty for none).
    pub fn path(&self, namespace: &str, key: &Hash, extension: &str) -> PathBuf {
        let name = hex(key);
        let file = match extension {
            "" => name[2..].to_string(),
            ext => format!("{}.{ext}", &name[2..]),
        };
        self.dir.join(namespace).join(&name[..2]).join(file)
    }

    /// The bytes of `key` in `namespace`, marked used.
    pub fn get(&self, namespace: &str, key: &Hash) -> Option<Vec<u8>> {
        let path = self.path(namespace, key, "");
        let bytes = retry_while_replaced(|| std::fs::read(&path)).ok()?;
        self.send(Job::Touch(path));
        Some(bytes)
    }

    /// Whether the store has `key` in `namespace` with `extension`.
    pub fn contains(&self, namespace: &str, key: &Hash, extension: &str) -> bool {
        self.path(namespace, key, extension).is_file()
    }

    /// Keep `bytes` as `key` in `namespace`, in place of what was there, written in the
    /// background.
    pub fn put(&self, namespace: &str, key: &Hash, bytes: Vec<u8>) {
        let path = self.path(namespace, key, "");
        self.send(Job::Put { path, bytes });
    }

    /// Keep `bytes` as `key` in `namespace` now.
    pub fn put_now(&self, namespace: &str, key: &Hash, bytes: &[u8]) -> io::Result<()> {
        write_whole(&self.path(namespace, key, ""), bytes)
    }

    /// Copy the file of `key` in `namespace` to `dest`, whole or not at all; whether there
    /// was one.
    pub fn fetch_file(&self, namespace: &str, key: &Hash, extension: &str, dest: &Path) -> bool {
        let path = self.path(namespace, key, extension);
        if !path.is_file() {
            return false;
        }
        if copy_whole(&path, dest).is_err() {
            return false;
        }
        self.send(Job::Touch(path));
        true
    }

    /// Keep a copy of `source` as `key` in `namespace`.
    pub fn store_file(
        &self,
        namespace: &str,
        key: &Hash,
        extension: &str,
        source: &Path,
    ) -> io::Result<()> {
        let path = self.path(namespace, key, extension);
        if path.is_file() {
            self.send(Job::Touch(path));
            return Ok(());
        }
        copy_whole(source, &path)
    }

    /// Hold the lock of `key` in `namespace`, when no other process holds it: the process
    /// that has it makes what the key names, and the others make it as well or wait for it.
    /// Never waits, so that two builds that each hold some locks cannot wait for each other.
    pub fn try_lock(&self, namespace: &str, key: &Hash) -> Option<File> {
        let path = self.path(namespace, key, "lock");
        std::fs::create_dir_all(path.parent()?).ok()?;
        let file = OpenOptions::new().create(true).truncate(false).write(true).open(&path).ok()?;
        file.try_lock().ok()?;
        Some(file)
    }

    /// Wait for the lock of `key` in `namespace`, for work no other lock is held around.
    pub fn lock(&self, namespace: &str, key: &Hash) -> Option<File> {
        let path = self.path(namespace, key, "lock");
        std::fs::create_dir_all(path.parent()?).ok()?;
        let file = OpenOptions::new().create(true).truncate(false).write(true).open(&path).ok()?;
        file.lock().ok()?;
        Some(file)
    }

    fn send(&self, job: Job) {
        let mut writer = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        let sender = writer.get_or_insert_with(|| {
            let (sender, receiver) = channel();
            let _ = std::thread::Builder::new()
                .name("ebe shared cache".to_string())
                .spawn(move || write_jobs(receiver));
            sender
        });
        if let Err(error) = sender.send(job) {
            // the writer is gone: do the job here
            *writer = None;
            run_job(error.0);
        }
    }

    /// Wait until the background writer has written everything it was given.
    pub fn flush(&self) {
        let sender = self.writer.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(sender) = sender {
            let (done, wait) = channel();
            if sender.send(Job::Flush(done)).is_ok() {
                let _ = wait.recv();
            }
        }
    }

    /// When the last collection was an hour ago or more, collect in the background.
    pub fn collect_when_due(&self) {
        let stamp = self.dir.join(".collected");
        let due = std::fs::metadata(&stamp)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|at| SystemTime::now().duration_since(at).ok())
            .is_none_or(|age| age >= GC_EVERY);
        if !due {
            return;
        }
        let dir = self.dir.clone();
        let size = self.size;
        let _ = std::thread::Builder::new().name("ebe shared cache collection".to_string()).spawn(
            move || {
                let Ok(lock) = OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(dir.join(".collect.lock"))
                else {
                    return;
                };
                if lock.try_lock().is_err() {
                    return;
                }
                let _ = touch_now(&stamp, true);
                let _ = collect_in(&dir, size);
            },
        );
    }

    /// Let go of the namespaces of compilers unused for a week, of half-written files left
    /// by processes that are gone, and then of the files used longest ago until the store
    /// is under nine tenths of its size.
    pub fn collect(&self) -> io::Result<Collected> {
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join(".collect.lock"))?;
        lock.lock()?;
        let _ = touch_now(&self.dir.join(".collected"), true);
        collect_in(&self.dir, self.size)
    }

    /// Let go of everything, but for the core library's sources of each compiler, which
    /// running daemons read (and which are small). Those lose the record that says they are
    /// as the compiler wrote them, so that the next one to start compares every file with
    /// what it has built in and writes anew what differs.
    pub fn clean(&self) -> io::Result<()> {
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join(".collect.lock"))?;
        lock.lock()?;
        for entry in std::fs::read_dir(&self.dir)?.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir())
                && entry.file_name().to_string_lossy().starts_with(COMPILER_PREFIX)
            {
                for inner in std::fs::read_dir(&path)?.flatten() {
                    let inner_path = inner.path();
                    if !inner.file_type().is_ok_and(|t| t.is_dir()) {
                        continue;
                    }
                    if is_core_copy(&inner_path) {
                        let _ = remove_file(&inner_path.join(CORE_VERIFIED));
                    } else {
                        remove_tree(&inner_path)?;
                    }
                }
            } else if entry.file_type().is_ok_and(|t| t.is_dir()) {
                // renamed away first, so that no process writes into what is being removed
                let gone = self.dir.join(format!(".gone-{}-{}", std::process::id(), unique()));
                match std::fs::rename(&path, &gone) {
                    Ok(()) => remove_tree(&gone)?,
                    Err(_) => remove_tree(&path)?,
                }
            }
        }
        Ok(())
    }

    /// How many files and bytes the store holds, by namespace (a compiler's namespaces
    /// counted together).
    pub fn stats(&self) -> io::Result<Stats> {
        let mut stats = Stats::default();
        let mut tops: Vec<_> = std::fs::read_dir(&self.dir)?
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .collect();
        tops.sort_by_key(|e| e.file_name());
        for top in tops {
            let name = top.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let mut files = Vec::new();
            list_files(&top.path(), &mut files);
            let bytes: u64 = files.iter().map(|f| f.size).sum();
            stats.files += files.len() as u64;
            stats.bytes += bytes;
            stats.namespaces.push((name, files.len() as u64, bytes));
        }
        Ok(stats)
    }
}

/// A file of the store, as a collection sees it.
struct Listed {
    path: PathBuf,
    size: u64,
    used: SystemTime,
}

/// The files under `dir`, but for the core library's sources that a compiler writes out in
/// its namespace (`compiler-<id>/core`): projects read them as long as that compiler is
/// used, and they go with its namespaces only.
fn list_files(dir: &Path, out: &mut Vec<Listed>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        let path = entry.path();
        if kind.is_dir() {
            if is_core_copy(&path) {
                continue;
            }
            list_files(&path, out);
        } else if kind.is_file() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.ends_with(".lock") || name == ".used" {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            out.push(Listed {
                path,
                size: meta.len(),
                used: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            });
        }
    }
}

/// Whether `path` is where a compiler wrote out the core library.
fn is_core_copy(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n == "core")
        && path
            .parent()
            .and_then(|p| p.file_name())
            .is_some_and(|n| n.to_string_lossy().starts_with(COMPILER_PREFIX))
}

fn collect_in(dir: &Path, size: u64) -> io::Result<Collected> {
    let mut collected = Collected::default();
    let now = SystemTime::now();
    let old = |at: SystemTime, age: Duration| now.duration_since(at).is_ok_and(|d| d >= age);
    // the namespaces of compilers no build used for a week
    for entry in std::fs::read_dir(dir)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        if name.starts_with(".gone-") {
            let _ = remove_tree(&path);
            continue;
        }
        if !name.starts_with(COMPILER_PREFIX) {
            continue;
        }
        let used = std::fs::metadata(path.join(".used"))
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        if old(used, COMPILER_KEPT) {
            let mut files = Vec::new();
            list_files(&path, &mut files);
            let gone = dir.join(format!(".gone-{}-{}", std::process::id(), unique()));
            if std::fs::rename(&path, &gone).is_ok() && remove_tree(&gone).is_ok() {
                collected.files += files.len() as u64;
                collected.bytes += files.iter().map(|f| f.size).sum::<u64>();
            }
        }
    }
    let mut files = Vec::new();
    list_files(dir, &mut files);
    // half-written files of processes that are gone
    files.retain(|file| {
        let partial =
            file.path.file_name().is_some_and(|n| n.to_string_lossy().contains(".partial-"));
        if partial && old(file.used, STALE_PARTIAL) && std::fs::remove_file(&file.path).is_ok() {
            collected.files += 1;
            collected.bytes += file.size;
            return false;
        }
        !partial
    });
    let mut total: u64 = files.iter().map(|f| f.size).sum();
    if total > size {
        let goal = size / 10 * 9;
        files.sort_by_key(|f| f.used);
        for file in files {
            if total <= goal {
                break;
            }
            if std::fs::remove_file(&file.path).is_ok() {
                total = total.saturating_sub(file.size);
                collected.files += 1;
                collected.bytes += file.size;
            }
        }
    }
    collected.left = total;
    Ok(collected)
}

fn write_jobs(jobs: Receiver<Job>) {
    for job in jobs {
        run_job(job);
    }
}

fn run_job(job: Job) {
    match job {
        Job::Put { path, bytes } => {
            let _ = write_whole(&path, &bytes);
        }
        Job::Touch(path) => {
            let _ = touch_now(&path, false);
        }
        Job::Flush(done) => {
            let _ = done.send(());
        }
    }
}

/// A number no other file of this process was named with.
fn unique() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The name a file is written under before it is renamed to `path`.
fn partial_of(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(format!(".partial-{}-{}", std::process::id(), unique()));
    path.with_file_name(name)
}

/// Write `bytes` to `path` whole or not at all.
fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let partial = partial_of(path);
    let written = std::fs::write(&partial, bytes)
        .and_then(|()| retry_while_replaced(|| std::fs::rename(&partial, path)));
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    written
}

/// Write `bytes` to `path` whole or not at all, as a file that is not to be written to: the
/// sources of the core library, which an editor opens when it goes to a definition there.
/// It replaces what is at `path`, a read-only file too. That the file system has no such
/// permission is no error.
pub fn write_read_only(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let partial = partial_of(path);
    // On Unix the partial file is read-only from the moment it exists. Its handle, opened
    // for writing, still writes it, so rename leaves a finished read-only file without a
    // second permission change.
    let written = (|| -> io::Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o444);
        }
        let mut file = options.open(&partial)?;
        file.write_all(bytes)?;
        drop(file);
        retry_while_replaced(|| {
            // Windows does not put a file in the place of a read-only one
            #[cfg(windows)]
            make_writable(path);
            std::fs::rename(&partial, path)
        })
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
        return written;
    }
    // after the rename: a file of this name is whole from the start, and Windows renames a
    // read-only file no more readily than it replaces one
    #[cfg(not(unix))]
    let _ = set_read_only(path);
    Ok(())
}

/// Take the permission to write to the file at `path` from everyone.
pub fn set_read_only(path: &Path) -> io::Result<()> {
    let mut permissions = std::fs::metadata(path)?.permissions();
    if !permissions.readonly() {
        permissions.set_readonly(true);
        std::fs::set_permissions(path, permissions)?;
    }
    Ok(())
}

/// Remove the file at `path`, a read-only one too, which Windows does not delete as it is.
pub fn remove_file(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    make_writable(path);
    std::fs::remove_file(path)
}

/// Remove the directory at `path` with all it holds, read-only files too: the core
/// library's sources are written out read-only, and Windows does not delete such a file as
/// it is.
pub fn remove_tree(path: &Path) -> io::Result<()> {
    let removed = std::fs::remove_dir_all(path);
    #[cfg(windows)]
    if removed.as_ref().is_err_and(|e| e.kind() != io::ErrorKind::NotFound) {
        make_tree_writable(path);
        return std::fs::remove_dir_all(path);
    }
    removed
}

/// Clear the read-only attribute of the file at `path`, when it is there and has it.
#[cfg(windows)]
// the attribute is all there is to clear on Windows: no file becomes writable by others
#[allow(clippy::permissions_set_readonly_false)]
fn make_writable(path: &Path) {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return };
    if meta.file_type().is_symlink() {
        return;
    }
    let mut permissions = meta.permissions();
    if permissions.readonly() {
        permissions.set_readonly(false);
        let _ = std::fs::set_permissions(path, permissions);
    }
}

/// [`make_writable`] for everything under `path`, links not followed.
#[cfg(windows)]
fn make_tree_writable(path: &Path) {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return };
    if meta.file_type().is_symlink() {
        return;
    }
    if meta.is_dir()
        && let Ok(entries) = std::fs::read_dir(path)
    {
        for entry in entries.flatten() {
            make_tree_writable(&entry.path());
        }
    }
    make_writable(path);
}

/// Runs `op` again, a few times, when it fails for a reason other than the file not being
/// there. On Windows a file cannot be opened while another process replaces it, nor replaced
/// while another has it open, and both end in a moment. The wait doubles on each attempt, from
/// a millisecond to 64, so a short clash costs little and a longer one is given about a second.
fn retry_while_replaced<T>(mut op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut attempt = 0;
    loop {
        match op() {
            Err(error) if error.kind() != io::ErrorKind::NotFound && attempt < 16 => {
                std::thread::sleep(Duration::from_millis(1 << attempt.min(6)));
                attempt += 1;
            }
            result => return result,
        }
    }
}

/// Copy `source` to `dest` whole or not at all: a clone where the file system makes them.
pub fn copy_whole(source: &Path, dest: &Path) -> io::Result<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let partial = partial_of(dest);
    let copied = std::fs::copy(source, &partial).and_then(|_| std::fs::rename(&partial, dest));
    if copied.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    copied
}

/// Mark `path` used now; a file that is not there is made only when `create` says so.
fn touch_now(path: &Path, create: bool) -> io::Result<()> {
    let file = OpenOptions::new().write(true).create(create).truncate(false).open(path)?;
    file.set_modified(SystemTime::now())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ebe-shared-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn what_is_put_is_got_and_nothing_else() {
        let root = temp("roundtrip");
        let store = SharedStore::open(&root, DEFAULT_SIZE).unwrap();
        let key = crate::hash(b"one");
        assert_eq!(store.get("syntax", &key), None);
        store.put("syntax", &key, b"payload".to_vec());
        store.flush();
        assert_eq!(store.get("syntax", &key).as_deref(), Some(&b"payload"[..]));
        assert_eq!(store.get("items", &key), None);
        assert_eq!(store.get("syntax", &crate::hash(b"two")), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn files_are_copied_in_and_out_whole() {
        let root = temp("files");
        let store = SharedStore::open(&root, DEFAULT_SIZE).unwrap();
        let source = root.join("source.a");
        std::fs::write(&source, b"archive").unwrap();
        let key = crate::hash(b"archive key");
        let dest = root.join("project").join("lib.a");
        assert!(!store.fetch_file("native", &key, "a", &dest));
        store.store_file("native", &key, "a", &source).unwrap();
        assert!(store.contains("native", &key, "a"));
        assert!(store.fetch_file("native", &key, "a", &dest));
        assert_eq!(std::fs::read(&dest).unwrap(), b"archive");
        // what the project holds is its own: the store letting go does not take it away
        store.clean().unwrap();
        assert!(!store.contains("native", &key, "a"));
        assert_eq!(std::fs::read(&dest).unwrap(), b"archive");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn writers_of_one_key_at_once_leave_one_whole_file() {
        let root = temp("contention");
        let store = SharedStore::open(&root, DEFAULT_SIZE).unwrap();
        let key = crate::hash(b"contended");
        let payload: Vec<u8> = (0..200_000u32).map(|i| i as u8).collect();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    for _ in 0..20 {
                        store.put_now("objects", &key, &payload).unwrap();
                        let read = store.get("objects", &key).unwrap();
                        assert_eq!(read.len(), payload.len());
                        assert_eq!(read, payload);
                    }
                });
            }
        });
        let mut left = Vec::new();
        list_files(&root, &mut left);
        assert_eq!(
            left.len(),
            1,
            "no half-written files are left: {:?}",
            left.iter().map(|f| &f.path).collect::<Vec<_>>()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_collection_lets_go_of_the_files_used_longest_ago() {
        let root = temp("collect");
        let store = SharedStore::open(&root, 10_000).unwrap();
        let mut keys = Vec::new();
        for i in 0..10u8 {
            let key = crate::hash(&[i]);
            store.put_now("objects", &key, &[i; 2000]).unwrap();
            // the files were used one after another, the first longest ago
            let file = File::options().write(true).open(store.path("objects", &key, "")).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(1000 - u64::from(i) * 10))
                .unwrap();
            keys.push(key);
        }
        let collected = store.collect().unwrap();
        assert!(collected.left <= 9_000, "{collected:?}");
        assert_eq!(collected.files, 6);
        for (i, key) in keys.iter().enumerate() {
            assert_eq!(store.get("objects", key).is_some(), i >= 6, "file {i}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_namespaces_of_a_compiler_unused_for_a_week_go() {
        let root = temp("compilers");
        let store = SharedStore::open(&root, DEFAULT_SIZE).unwrap();
        let old = store.compiler("0.1.0-old", "objects");
        let new = store.compiler("0.1.0-new", "objects");
        let key = crate::hash(b"x");
        store.put_now(&old, &key, b"old").unwrap();
        store.put_now(&new, &key, b"new").unwrap();
        let used = store.dir().join("compiler-0.1.0-old").join(".used");
        File::options()
            .write(true)
            .open(&used)
            .unwrap()
            .set_modified(SystemTime::now() - COMPILER_KEPT - Duration::from_secs(60))
            .unwrap();
        store.collect().unwrap();
        assert_eq!(store.get(&old, &key), None);
        assert_eq!(store.get(&new, &key).as_deref(), Some(&b"new"[..]));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sizes_are_read_with_their_units() {
        assert_eq!(parse_size("1024"), Some(1024));
        assert_eq!(parse_size("10G"), Some(10 << 30));
        assert_eq!(parse_size("200M"), Some(200 << 20));
        assert_eq!(parse_size("1.5k"), Some(1536));
        assert_eq!(parse_size("2GiB"), Some(2 << 30));
        assert_eq!(parse_size("lots"), None);
    }

    #[test]
    fn stats_count_by_namespace() {
        let root = temp("stats");
        let store = SharedStore::open(&root, DEFAULT_SIZE).unwrap();
        store.put_now("native", &crate::hash(b"a"), &[0; 100]).unwrap();
        store.put_now("native", &crate::hash(b"b"), &[0; 50]).unwrap();
        let ns = store.compiler("id", "syntax");
        store.put_now(&ns, &crate::hash(b"c"), &[0; 10]).unwrap();
        let stats = store.stats().unwrap();
        assert_eq!(stats.files, 3);
        assert_eq!(stats.bytes, 160);
        assert_eq!(stats.namespaces.len(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }
}
