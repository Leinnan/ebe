//! Persistent compilation cache backed by a single redb database per workspace.
//!
//! Every compiler stage has its own table. Entries are keyed by path (file, package or shard)
//! and carry the fingerprint of the inputs they were computed from; a mismatching fingerprint
//! means the entry is stale and gets overwritten.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use redb::{
    CompactionMode, Database, Durability, ReadableDatabase, ReadableTable, TableDefinition,
    WriteTransaction,
};
use serde::{Deserialize, Serialize};

pub mod shared;

pub type Hash = [u8; 32];

pub fn hash(bytes: &[u8]) -> Hash {
    *blake3::hash(bytes).as_bytes()
}

pub fn hex(hash: &Hash) -> String {
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

/// Incremental hasher for building fingerprints out of several inputs.
#[derive(Default)]
pub struct Fingerprint(blake3::Hasher);

impl Fingerprint {
    pub fn new(domain: &str) -> Self {
        let mut f = Fingerprint(blake3::Hasher::new());
        f.str(domain);
        f
    }
    pub fn bytes(&mut self, bytes: &[u8]) -> &mut Self {
        self.0.update(&(bytes.len() as u64).to_le_bytes());
        self.0.update(bytes);
        self
    }
    pub fn str(&mut self, s: &str) -> &mut Self {
        self.bytes(s.as_bytes())
    }
    pub fn hash(&mut self, h: &Hash) -> &mut Self {
        self.0.update(h);
        self
    }
    pub fn finish(&self) -> Hash {
        *self.0.finalize().as_bytes()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Stage {
    /// Lossless syntax tree and parse errors, per file.
    Syntax,
    /// Item tree, per file.
    Items,
    /// Resolved package scope, per package.
    Packages,
    /// Diagnostics, IDE tables and MIR, per file.
    Checked,
    /// Object code of the non-generic functions of a file.
    Objects,
    /// Object code of one shard of monomorphised instances and glue.
    Instances,
    /// Marker that a linked output is current.
    Links,
    /// Parsed and lowered external OpenAPI specifications.
    OpenApi,
}

impl Stage {
    pub const COUNT: usize = 8;

    pub const ALL: [Stage; Self::COUNT] = [
        Stage::Syntax,
        Stage::Items,
        Stage::Packages,
        Stage::Checked,
        Stage::Objects,
        Stage::Instances,
        Stage::Links,
        Stage::OpenApi,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    /// The stage's name, as its table is called.
    pub fn name(self) -> &'static str {
        match self {
            Stage::Syntax => "syntax",
            Stage::Items => "items",
            Stage::Packages => "packages",
            Stage::Checked => "checked",
            Stage::Objects => "objects",
            Stage::Instances => "instances",
            Stage::Links => "links",
            Stage::OpenApi => "openapi",
        }
    }

    /// Whether what the stage keeps is decided by its key and fingerprint alone, wherever
    /// the project is, so that the machine-wide cache can hold it for every project: not a
    /// package's scope (which names the project's packages) nor a link (its outputs).
    pub fn shareable(self) -> bool {
        matches!(
            self,
            Stage::Syntax
                | Stage::Items
                | Stage::Checked
                | Stage::Objects
                | Stage::Instances
                | Stage::OpenApi
        )
    }

    fn table(self) -> TableDefinition<'static, &'static str, &'static [u8]> {
        TableDefinition::new(match self {
            Stage::Syntax => "syntax",
            Stage::Items => "items",
            Stage::Packages => "packages",
            Stage::Checked => "checked",
            Stage::Objects => "objects",
            Stage::Instances => "instances",
            Stage::Links => "links",
            Stage::OpenApi => "openapi",
        })
    }
}

const META: TableDefinition<&str, &[u8]> = TableDefinition::new("meta");
const FILES: TableDefinition<&str, &[u8]> = TableDefinition::new("files");

/// Bump when the on-disk format of any table changes.
const SCHEMA_VERSION: u32 = 48;

/// Identity and change timestamps from a single metadata read. On Windows `device` and
/// `inode` are zero and `changed` is the creation time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStamp {
    pub device: u64,
    pub inode: u64,
    pub size: u64,
    pub modified: (i64, i64),
    pub changed: (i64, i64),
}

pub fn file_stamp(path: &Path) -> std::io::Result<FileStamp> {
    std::fs::metadata(path).map(|meta| stamp_metadata(path, &meta))
}

#[cfg(unix)]
pub fn stamp_metadata(_path: &Path, meta: &std::fs::Metadata) -> FileStamp {
    use std::os::unix::fs::MetadataExt;
    FileStamp {
        device: meta.dev(),
        inode: meta.ino(),
        size: meta.len(),
        modified: (meta.mtime(), meta.mtime_nsec()),
        changed: (meta.ctime(), meta.ctime_nsec()),
    }
}

/// Windows keeps the identity of a file (its volume and its index there) and the time anything
/// about it last changed where only an open file can be asked, so `path` is opened to read
/// what the system knows about it, nothing else. When it cannot be, the creation time stands
/// in for the change time: a file renamed over another keeps its own.
#[cfg(windows)]
pub fn stamp_metadata(path: &Path, meta: &std::fs::Metadata) -> FileStamp {
    use std::os::windows::fs::MetadataExt;
    let split = |ticks: u64| ((ticks / 10_000_000) as i64, ((ticks % 10_000_000) * 100) as i64);
    let mut stamp = FileStamp {
        device: 0,
        inode: 0,
        size: meta.file_size(),
        modified: split(meta.last_write_time()),
        changed: split(meta.creation_time()),
    };
    if let Some((volume, index, changed)) = windows_identity(path) {
        stamp.device = volume;
        stamp.inode = index;
        stamp.changed = split(changed);
    }
    stamp
}

#[cfg(windows)]
fn windows_identity(path: &Path) -> Option<(u64, u64, u64)> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS, FileBasicInfo,
        GetFileInformationByHandle, GetFileInformationByHandleEx,
    };
    const FILE_READ_ATTRIBUTES: u32 = 0x80;
    let file = std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(7)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .ok()?;
    // SAFETY: both structures are plain data the calls fill in, for a handle that is open.
    unsafe {
        let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        if GetFileInformationByHandle(file.as_raw_handle(), &mut info) == 0 {
            return None;
        }
        let mut basic: FILE_BASIC_INFO = std::mem::zeroed();
        let size = std::mem::size_of::<FILE_BASIC_INFO>() as u32;
        if GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileBasicInfo,
            (&raw mut basic).cast(),
            size,
        ) == 0
        {
            return None;
        }
        let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
        Some((u64::from(info.dwVolumeSerialNumber), index, basic.ChangeTime as u64))
    }
}

/// What the cache remembers about a source file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRecord {
    /// Stable id, made from the file's logical path.
    pub id: u32,
    pub stamp: FileStamp,
    pub content_hash: Hash,
}

pub struct Entry {
    pub stage: Stage,
    pub key: String,
    pub fingerprint: Hash,
    pub payload: Vec<u8>,
}

pub struct Cache {
    db: RwLock<Database>,
    /// Monotonic generation incremented by every non-durable write transaction.
    dirty_gen: AtomicU64,
    /// Latest generation confirmed durable by a default-durability commit.
    synced_gen: AtomicU64,
    /// Entries were removed since the last compaction.
    pruned: AtomicBool,
    /// The machine-wide cache behind this one, for the stages it can hold.
    shared: Option<SharedTier>,
}

/// The machine-wide cache ([`shared`]) as a second tier of a project's: looked at when the
/// project's has nothing, and given what the project's is given.
#[derive(Clone)]
struct SharedTier {
    store: &'static shared::SharedStore,
    /// The namespace prefix of this compiler build.
    build_id: std::sync::Arc<str>,
}

impl SharedTier {
    fn of(build_id: &str) -> Option<SharedTier> {
        Some(SharedTier { store: shared::global()?, build_id: build_id.into() })
    }

    fn namespace(&self, stage: Stage) -> String {
        self.store.compiler(&self.build_id, stage.name())
    }

    /// Where an entry is in the store: what the project's cache keys it by, and the
    /// fingerprint it must have, which decides what it holds.
    fn key(stage: Stage, key: &str, fingerprint: &Hash) -> Hash {
        let mut fp = Fingerprint::new("shared entry");
        fp.str(stage.name()).str(key).hash(fingerprint);
        fp.finish()
    }

    fn get_if<T>(
        &self,
        stage: Stage,
        key: &str,
        expected: Hash,
        decode: impl FnOnce(&[u8]) -> Option<T>,
    ) -> Option<T> {
        if !stage.shareable() {
            return None;
        }
        let bytes = self.store.get(&self.namespace(stage), &Self::key(stage, key, &expected))?;
        let value = decode(&bytes)?;
        SHARED_HITS.fetch_add(1, Ordering::Relaxed);
        Some(value)
    }

    fn put(&self, entries: &[Entry]) {
        for entry in entries.iter().filter(|e| e.stage.shareable()) {
            // what a build computes replaces what the store held under the same key, which
            // the build found wanting (a checked file whose dependencies are not this
            // project's) or did not find
            self.store.put(
                &self.namespace(entry.stage),
                &Self::key(entry.stage, &entry.key, &entry.fingerprint),
                entry.payload.clone(),
            );
        }
    }
}

/// How many entries this process took from the machine-wide cache.
static SHARED_HITS: AtomicU64 = AtomicU64::new(0);

/// How many entries this process has taken from the machine-wide cache so far.
pub fn shared_hits() -> u64 {
    SHARED_HITS.load(Ordering::Relaxed)
}

fn err<E: std::fmt::Display>(e: E) -> String {
    format!("cache error: {e}")
}

/// Why a database file could not be opened.
enum Opened {
    Failed(redb::DatabaseError),
    /// redb checks some of what it reads with assertions, which panic in builds with debug
    /// assertions instead of returning an error.
    Panicked(String),
}

impl Opened {
    /// The file is not a database this redb can read, as opposed to one that is busy, out
    /// of reach or on a full disk.
    fn damaged(&self) -> bool {
        use redb::{DatabaseError, StorageError};
        match self {
            Opened::Panicked(_) => true,
            Opened::Failed(DatabaseError::RepairAborted | DatabaseError::UpgradeRequired(_)) => {
                true
            }
            Opened::Failed(DatabaseError::Storage(StorageError::Corrupted(_))) => true,
            Opened::Failed(DatabaseError::Storage(StorageError::Io(e))) => {
                matches!(
                    e.kind(),
                    std::io::ErrorKind::InvalidData | std::io::ErrorKind::UnexpectedEof
                )
            }
            Opened::Failed(_) => false,
        }
    }

    fn message(&self) -> String {
        match self {
            Opened::Failed(e) => err(e),
            Opened::Panicked(why) => format!("cache error: {why}"),
        }
    }
}

fn create_database(path: &Path) -> Result<Database, Opened> {
    match std::panic::catch_unwind(|| Database::create(path)) {
        Ok(result) => result.map_err(Opened::Failed),
        Err(payload) => {
            let why = payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_else(|| "redb panicked".to_string());
            Err(Opened::Panicked(why))
        }
    }
}

impl Cache {
    /// Open (or create) the cache. A cache written by a different compiler build or schema is
    /// discarded, and so is one that cannot be read: everything in it can be computed again.
    /// A damaged file is kept beside the new one as `<name>.corrupt`, for a bug report.
    pub fn open(path: &Path, build_id: &str) -> Result<Cache, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(err)?;
        }
        let stamp = format!("{SCHEMA_VERSION}:{build_id}");
        // A daemon that is stopping may still be closing the file when the next one opens
        // it. That takes it milliseconds, so the file is asked for again before giving up.
        let create = || {
            let patience = std::time::Instant::now();
            loop {
                match create_database(path) {
                    Err(Opened::Failed(redb::DatabaseError::DatabaseAlreadyOpen))
                        if patience.elapsed() < std::time::Duration::from_secs(2) =>
                    {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    result => {
                        return result.map(|db| Cache {
                            db: RwLock::new(db),
                            dirty_gen: AtomicU64::new(0),
                            synced_gen: AtomicU64::new(0),
                            pruned: AtomicBool::new(false),
                            shared: SharedTier::of(build_id),
                        });
                    }
                }
            }
        };
        // Creating a database is the slow part of starting on a new project, so a file that
        // is not there yet is created once, not created, found empty and created again.
        if path.exists() {
            match create() {
                Ok(cache) => {
                    if cache.meta("stamp").as_deref() == Some(stamp.as_bytes()) {
                        return Ok(cache);
                    }
                    drop(cache);
                    let _ = std::fs::remove_file(path);
                }
                Err(opened) if opened.damaged() => {
                    let mut aside = path.as_os_str().to_owned();
                    aside.push(".corrupt");
                    eprintln!(
                        "ebe: the cache {} could not be read ({}); starting a new one and keeping the old as {}",
                        path.display(),
                        opened.message(),
                        Path::new(&aside).display()
                    );
                    if std::fs::rename(path, &aside).is_err() {
                        std::fs::remove_file(path).map_err(err)?;
                    }
                }
                Err(opened) => return Err(opened.message()),
            }
        }
        let cache = create().map_err(|opened| opened.message())?;
        cache.init(&stamp)?;
        Ok(cache)
    }

    /// Start a transaction whose commit does not wait for the disk.
    ///
    /// Everything in the cache can be computed again, so a commit is only made to last by
    /// `sync`, off the path of the request that caused it. The database on disk is always
    /// the state as of some `sync`, never a mixture.
    fn db(&self) -> std::sync::RwLockReadGuard<'_, Database> {
        self.db.read().unwrap_or_else(|e| e.into_inner())
    }

    fn begin(&self) -> Result<WriteTransaction, String> {
        let mut txn = self.db().begin_write().map_err(err)?;
        txn.set_durability(Durability::None).map_err(err)?;
        self.dirty_gen.fetch_add(1, Ordering::Release);
        Ok(txn)
    }

    /// Whether there is something `sync` would write.
    pub fn unsynced(&self) -> bool {
        self.dirty_gen.load(Ordering::Acquire) != self.synced_gen.load(Ordering::Acquire)
    }

    /// Make everything committed so far survive the process.
    pub fn sync(&self) -> Result<(), String> {
        let target = self.dirty_gen.load(Ordering::Acquire);
        if target == self.synced_gen.load(Ordering::Acquire) {
            return Ok(());
        }
        // an empty commit with the default durability carries the earlier ones with it;
        // only advance `synced_gen` after the commit succeeds so failures retry later
        self.db().begin_write().map_err(err)?.commit().map_err(err)?;
        self.synced_gen.fetch_max(target, Ordering::Release);
        Ok(())
    }

    /// Compact the underlying `redb` database if entries have been pruned since the last
    /// compaction. Returns `true` when pages were moved/freed.
    pub fn compact_if_pruned(&self) -> Result<bool, String> {
        if !self.pruned.load(Ordering::Acquire) {
            return Ok(false);
        }
        self.sync()?;
        let mut db = self.db.write().unwrap_or_else(|e| e.into_inner());
        let compacted = db.compact(CompactionMode::Balanced).map_err(err)?;
        self.pruned.store(false, Ordering::Release);
        Ok(compacted)
    }

    fn init(&self, stamp: &str) -> Result<(), String> {
        let txn = self.begin()?;
        {
            let mut meta = txn.open_table(META).map_err(err)?;
            meta.insert("stamp", stamp.as_bytes()).map_err(err)?;
            txn.open_table(FILES).map_err(err)?;
            for stage in Stage::ALL {
                txn.open_table(stage.table()).map_err(err)?;
            }
        }
        txn.commit().map_err(err)
    }

    fn meta(&self, key: &str) -> Option<Vec<u8>> {
        let txn = self.db().begin_read().ok()?;
        let table = txn.open_table(META).ok()?;
        table.get(key).ok()?.map(|v| v.value().to_vec())
    }

    /// Open a single read transaction to serve multiple lookups without repeating
    /// transaction setup.
    pub fn read_session(&self) -> Option<ReadSession> {
        Some(ReadSession { txn: self.db().begin_read().ok()?, shared: self.shared.clone() })
    }

    /// Look up an entry and decode its payload in place when its fingerprint matches `expected`.
    pub fn get_if<T>(
        &self,
        stage: Stage,
        key: &str,
        expected: Hash,
        decode: impl Fn(&[u8]) -> Option<T>,
    ) -> Option<T> {
        let txn = self.db().begin_read().ok()?;
        let table = txn.open_table(stage.table()).ok()?;
        get_if_tiered(&table, self.shared.as_ref(), stage, key, expected, decode)
    }

    /// Look up an entry; returns its fingerprint and payload.
    pub fn get(&self, stage: Stage, key: &str) -> Option<(Hash, Vec<u8>)> {
        let txn = self.db().begin_read().ok()?;
        let table = txn.open_table(stage.table()).ok()?;
        let guard = table.get(key).ok()??;
        let bytes = guard.value();
        if bytes.len() < 32 {
            return None;
        }
        let mut fp = [0u8; 32];
        fp.copy_from_slice(&bytes[..32]);
        Some((fp, bytes[32..].to_vec()))
    }

    /// Fingerprint of an entry without copying its payload.
    pub fn fingerprint(&self, stage: Stage, key: &str) -> Option<Hash> {
        let txn = self.db().begin_read().ok()?;
        let table = txn.open_table(stage.table()).ok()?;
        let guard = table.get(key).ok()??;
        let bytes = guard.value();
        let mut fp = [0u8; 32];
        fp.copy_from_slice(bytes.get(..32)?);
        Some(fp)
    }

    /// Write a batch of entries in one transaction.
    pub fn put_all(&self, entries: &[Entry]) -> Result<(), String> {
        if entries.is_empty() {
            return Ok(());
        }
        let txn = self.begin()?;
        let mut buf: Vec<u8> = Vec::new();
        for stage in Stage::ALL {
            if !entries.iter().any(|e| e.stage == stage) {
                continue;
            }
            let mut table = txn.open_table(stage.table()).map_err(err)?;
            for e in entries.iter().filter(|e| e.stage == stage) {
                buf.clear();
                buf.reserve(32 + e.payload.len());
                buf.extend_from_slice(&e.fingerprint);
                buf.extend_from_slice(&e.payload);
                table.insert(e.key.as_str(), buf.as_slice()).map_err(err)?;
            }
        }
        txn.commit().map_err(err)?;
        if let Some(shared) = &self.shared {
            shared.put(entries);
        }
        Ok(())
    }

    pub fn keys(&self, stage: Stage) -> Vec<String> {
        let Ok(txn) = self.db().begin_read() else { return Vec::new() };
        let Ok(table) = txn.open_table(stage.table()) else { return Vec::new() };
        let Ok(iter) = table.iter() else { return Vec::new() };
        iter.filter_map(|r| r.ok()).map(|(k, _)| k.value().to_string()).collect()
    }

    /// Remove entries whose key is not accepted by `keep`.
    pub fn retain(&self, stage: Stage, keep: &dyn Fn(&str) -> bool) -> Result<(), String> {
        let stale: Vec<String> = self.keys(stage).into_iter().filter(|k| !keep(k)).collect();
        if stale.is_empty() {
            return Ok(());
        }
        let txn = self.begin()?;
        {
            let mut table = txn.open_table(stage.table()).map_err(err)?;
            for key in &stale {
                table.remove(key.as_str()).map_err(err)?;
            }
        }
        txn.commit().map_err(err)?;
        self.pruned.store(true, Ordering::Release);
        Ok(())
    }

    /// Forget the files `keep` rejects: their records, and the results of every per-file
    /// stage, all in one atomic write transaction.
    pub fn retain_files(&self, keep: &dyn Fn(&str) -> bool) -> Result<(), String> {
        let stale_stages: [(Stage, Vec<String>); 4] = [
            (Stage::Syntax, self.keys(Stage::Syntax).into_iter().filter(|k| !keep(k)).collect()),
            (Stage::Items, self.keys(Stage::Items).into_iter().filter(|k| !keep(k)).collect()),
            (Stage::Checked, self.keys(Stage::Checked).into_iter().filter(|k| !keep(k)).collect()),
            (
                Stage::Objects,
                self.keys(Stage::Objects)
                    .into_iter()
                    .filter(|k| !keep(k.split_once('\0').map_or(k.as_str(), |(path, _)| path)))
                    .collect(),
            ),
        ];
        let stale_files: Vec<String> =
            self.files().into_keys().filter(|path| !keep(path)).collect();
        if stale_files.is_empty() && stale_stages.iter().all(|(_, keys)| keys.is_empty()) {
            return Ok(());
        }
        let txn = self.begin()?;
        {
            for (stage, keys) in &stale_stages {
                if !keys.is_empty() {
                    let mut table = txn.open_table(stage.table()).map_err(err)?;
                    for key in keys {
                        table.remove(key.as_str()).map_err(err)?;
                    }
                }
            }
            if !stale_files.is_empty() {
                let mut table = txn.open_table(FILES).map_err(err)?;
                for path in &stale_files {
                    table.remove(path.as_str()).map_err(err)?;
                }
            }
        }
        txn.commit().map_err(err)?;
        self.pruned.store(true, Ordering::Release);
        Ok(())
    }

    // --- file records -----------------------------------------------------------------------

    pub fn files(&self) -> BTreeMap<String, FileRecord> {
        let mut out = BTreeMap::new();
        let Ok(txn) = self.db().begin_read() else { return out };
        let Ok(table) = txn.open_table(FILES) else { return out };
        let Ok(iter) = table.iter() else { return out };
        for (k, v) in iter.filter_map(|r| r.ok()) {
            if let Ok(record) = postcard::from_bytes::<FileRecord>(v.value()) {
                out.insert(k.value().to_string(), record);
            }
        }
        out
    }

    pub fn put_files(&self, records: &[(String, FileRecord)]) -> Result<(), String> {
        self.put_files_and_id(records, None)
    }

    /// Write file records and optionally advance `next_file_id` in one transaction.
    pub fn put_files_and_id(
        &self,
        records: &[(String, FileRecord)],
        next_file_id: Option<u32>,
    ) -> Result<(), String> {
        if records.is_empty() && next_file_id.is_none() {
            return Ok(());
        }
        let txn = self.begin()?;
        {
            if !records.is_empty() {
                let mut table = txn.open_table(FILES).map_err(err)?;
                for (path, record) in records {
                    let bytes = postcard::to_stdvec(record).map_err(err)?;
                    table.insert(path.as_str(), bytes.as_slice()).map_err(err)?;
                }
            }
            if let Some(id) = next_file_id {
                let mut meta = txn.open_table(META).map_err(err)?;
                meta.insert("next_file_id", id.to_le_bytes().as_slice()).map_err(err)?;
            }
        }
        txn.commit().map_err(err)
    }

    /// Next unused file id (ids are never reused, even after a file is deleted).
    pub fn next_file_id(&self) -> u32 {
        self.meta("next_file_id")
            .and_then(|b| b.try_into().ok())
            .map(u32::from_le_bytes)
            .unwrap_or(0)
    }

    pub fn set_next_file_id(&self, id: u32) -> Result<(), String> {
        let txn = self.begin()?;
        {
            let mut meta = txn.open_table(META).map_err(err)?;
            meta.insert("next_file_id", id.to_le_bytes().as_slice()).map_err(err)?;
        }
        txn.commit().map_err(err)
    }
}

/// A single `redb` read transaction reused across many stage lookups.
pub struct ReadSession {
    txn: redb::ReadTransaction,
    shared: Option<SharedTier>,
}

impl ReadSession {
    pub fn stage(&self, stage: Stage) -> Option<StageReader> {
        Some(StageReader {
            table: self.txn.open_table(stage.table()).ok()?,
            stage,
            shared: self.shared.clone(),
        })
    }

    pub fn get_if<T>(
        &self,
        stage: Stage,
        key: &str,
        expected: Hash,
        decode: impl Fn(&[u8]) -> Option<T>,
    ) -> Option<T> {
        let table = self.txn.open_table(stage.table()).ok()?;
        get_if_tiered(&table, self.shared.as_ref(), stage, key, expected, decode)
    }
}

/// A single opened stage table within a `ReadSession`.
pub struct StageReader {
    table: redb::ReadOnlyTable<&'static str, &'static [u8]>,
    stage: Stage,
    shared: Option<SharedTier>,
}

impl StageReader {
    pub fn get_if<T>(
        &self,
        key: &str,
        expected: Hash,
        decode: impl Fn(&[u8]) -> Option<T>,
    ) -> Option<T> {
        get_if_tiered(&self.table, self.shared.as_ref(), self.stage, key, expected, decode)
    }
}

/// An entry from the project's cache, else from the machine-wide one. `decode` is given the
/// project's entry when the fingerprint matches; when it rejects that, or there is none, it
/// is given the machine-wide cache's.
fn get_if_tiered<T>(
    table: &redb::ReadOnlyTable<&'static str, &'static [u8]>,
    shared: Option<&SharedTier>,
    stage: Stage,
    key: &str,
    expected: Hash,
    decode: impl Fn(&[u8]) -> Option<T>,
) -> Option<T> {
    if let Some(value) = get_if_from_table(table, key, expected, &decode) {
        return Some(value);
    }
    shared?.get_if(stage, key, expected, decode)
}

fn get_if_from_table<T>(
    table: &redb::ReadOnlyTable<&'static str, &'static [u8]>,
    key: &str,
    expected: Hash,
    decode: impl FnOnce(&[u8]) -> Option<T>,
) -> Option<T> {
    let guard = table.get(key).ok()??;
    let bytes = guard.value();
    if bytes.len() < 32 || bytes[..32] != expected {
        return None;
    }
    decode(&bytes[32..])
}

impl Drop for Cache {
    fn drop(&mut self) {
        if let Err(e) = self.sync() {
            eprintln!("ebe: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_invalidation() {
        let dir = std::env::temp_dir().join(format!("ebe-cache-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("cache.redb");
        {
            let cache = Cache::open(&path, "build-a").unwrap();
            assert!(cache.get(Stage::Syntax, "src/main.ebe").is_none());
            cache
                .put_all(&[Entry {
                    stage: Stage::Syntax,
                    key: "src/main.ebe".into(),
                    fingerprint: hash(b"x"),
                    payload: vec![1, 2, 3],
                }])
                .unwrap();
            cache.set_next_file_id(7).unwrap();
        }
        {
            let cache = Cache::open(&path, "build-a").unwrap();
            let (fp, payload) = cache.get(Stage::Syntax, "src/main.ebe").unwrap();
            assert_eq!(fp, hash(b"x"));
            assert_eq!(payload, vec![1, 2, 3]);
            assert_eq!(cache.next_file_id(), 7);
            assert_eq!(cache.keys(Stage::Syntax), vec!["src/main.ebe".to_string()]);
            cache.retain(Stage::Syntax, &|_| false).unwrap();
            assert!(cache.get(Stage::Syntax, "src/main.ebe").is_none());
        }
        // a different compiler build wipes the cache
        let cache = Cache::open(&path, "build-b").unwrap();
        assert_eq!(cache.next_file_id(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file that is not a database, or what is left of one cut short, is set aside and
    /// replaced by a new cache.
    #[test]
    fn a_damaged_file_is_replaced() {
        let dir = std::env::temp_dir().join(format!("ebe-cache-damaged-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cache.redb");
        let aside = dir.join("cache.redb.corrupt");

        std::fs::write(&path, b"this is not a database, only some text that ended up here")
            .unwrap();
        let cache = Cache::open(&path, "build-a").unwrap();
        cache.set_next_file_id(3).unwrap();
        cache.sync().unwrap();
        drop(cache);
        assert!(aside.exists());
        assert_eq!(Cache::open(&path, "build-a").unwrap().next_file_id(), 3);

        // the first half of a real cache
        let bytes = std::fs::read(&path).unwrap();
        std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
        let cache = Cache::open(&path, "build-a").unwrap();
        assert_eq!(cache.next_file_id(), 0);
        drop(cache);

        // zeros where the header should be
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[..64].fill(0);
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(Cache::open(&path, "build-a").unwrap().next_file_id(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A cache another process holds open is not damaged, and is never replaced.
    #[test]
    fn a_cache_in_use_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("ebe-cache-busy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("cache.redb");
        let held = Cache::open(&path, "build-a").unwrap();
        held.set_next_file_id(5).unwrap();
        let started = std::time::Instant::now();
        assert!(Cache::open(&path, "build-a").is_err());
        assert!(started.elapsed() >= std::time::Duration::from_secs(1));
        assert!(!dir.join("cache.redb.corrupt").exists());
        assert_eq!(held.next_file_id(), 5);
        drop(held);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
