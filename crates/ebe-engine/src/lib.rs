//! The compiler engine: one object that owns the workspace state and the cache, and answers
//! every question the LSP server and the command line ask.
//!
//! Work is organised in stages (parse, item tree, package scope, check + MIR, object code,
//! link). Each stage result is memoised under a fingerprint of its inputs, first in memory and
//! then in the redb cache, so unchanged inputs are never recomputed, across requests and
//! across daemon restarts.

pub use ebe_bundle::{app, bundle, metadata};
mod build;
pub mod deps;
mod doc;
pub mod ice;
mod include;
mod par;
pub use ebe_test_runner as runner;
mod workspace;

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, RwLock};
use std::time::{Duration, Instant};

use ebe_cache::{Cache, Entry, FileStamp, Fingerprint, Hash, Stage};
use ebe_mir as mir;
use ebe_sema::dependencies::Dependencies;
use ebe_sema::item_tree::ItemTree;
use ebe_sema::scope::{Env, PackageInput, PackageScope};
use ebe_sema::ty::{Diagnostic, FileId};
use ebe_sema::{IdeRef, build_package, package_deps};
use ebe_syntax::Parse;
use serde::{Deserialize, Serialize};

pub use build::{Bins, BuildResult, HotPatch, build_dir, core_test_build_dir, test_build_dir};
pub use runner::TestInfo;
pub use ebe_doc_model::{
    DocFile, DocImpl, DocItem, DocKind, DocLibrary, DocLink, DocMember, DocPackage, DocPiece, DocScope, DocSource, Docs,
    prim_page,
};
pub use ebe_codegen::{Backend, BuildOptions, BuildProfile};
pub use ebe_sema::ty::{Code, DiagData, Severity, Span};
pub use build::TestLens;
pub use workspace::{Bin, Binary, Dependency, Manifest, Native, Source, TestScope, Workspace, find_root, read_manifest};

/// Which file contents a request sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// Files as saved on disk; used by `build`, `run` and `check`.
    Disk,
    /// Unsaved editor buffers override the files on disk.
    Editor,
}

/// Unsaved file contents captured for one editor query.
pub type EditorBuffers = HashMap<PathBuf, Arc<str>>;

/// How many times each stage actually ran (as opposed to being served from a cache).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counters {
    pub parse: u32,
    pub items: u32,
    pub packages: u32,
    pub checked: u32,
    pub objects: u32,
    pub instances: u32,
    pub links: u32,
    /// Builds that had to work out what the program consists of. A build of a program that
    /// is linked already, from sources that have not changed since, does not.
    pub plans: u32,
    /// Native libraries compiled from C sources.
    pub native: u32,
    /// Results loaded from the persistent cache.
    pub disk_hits: u32,
}

/// Wall-clock time each stage took while a request was answered, in microseconds. What a
/// stage spends waiting for another stage counts for that other stage only, so the fields
/// add up to the time the compiler was busy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Timings {
    /// Looking for changed files and manifests.
    pub scan: u64,
    pub parse: u64,
    pub items: u64,
    pub packages: u64,
    /// Type checking, without lowering to MIR.
    pub check: u64,
    /// Lowering to MIR and the move analysis.
    pub mir: u64,
    /// Compiling the C sources of native libraries.
    pub native: u64,
    /// Finding and instantiating what the program needs, and deciding what to compile.
    pub mono: u64,
    pub codegen: u64,
    pub link: u64,
    /// Reading stage results from the persistent cache.
    pub cache_read: u64,
    /// Encoding stage results for the persistent cache. Writing them happens behind the
    /// request and is not part of its time.
    pub cache_write: u64,
    /// The whole request as the daemon saw it.
    pub total: u64,
}

impl Timings {
    /// The stages in the order they run, with their names.
    pub fn stages(&self) -> [(&'static str, u64); 12] {
        [
            ("scan", self.scan),
            ("parse", self.parse),
            ("items", self.items),
            ("packages", self.packages),
            ("check", self.check),
            ("mir", self.mir),
            ("native", self.native),
            ("mono", self.mono),
            ("codegen", self.codegen),
            ("link", self.link),
            ("cache read", self.cache_read),
            ("cache write", self.cache_write),
        ]
    }
}

/// Picks the stage of `Timings` that some work counts for.
type Slot = fn(&mut Timings) -> &mut u64;

pub(crate) fn micros(time: Duration) -> u64 {
    time.as_micros() as u64
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiagnostic {
    pub span: Span,
    pub severity: Severity,
    pub message: String,
    /// Related places in the same file, each with what it has to do with the problem.
    pub notes: Vec<(Span, String)>,
    /// What kind of problem it is, for tools.
    pub code: Option<Code>,
    /// What a fix needs to know.
    pub data: Option<Box<DiagData>>,
}

impl FileDiagnostic {
    pub fn new(span: Span, severity: Severity, message: impl Into<String>) -> Self {
        FileDiagnostic { span, severity, message: message.into(), notes: Vec::new(), code: None, data: None }
    }
}

/// The code of a diagnostic made from a message alone, as name resolution makes them:
/// "cannot find type `X`", "`x` is private to package `p`".
fn code_of_message(message: &str) -> Option<(Code, String)> {
    let quoted = |rest: &str| rest.split('`').next().map(str::to_string);
    if let Some(rest) = message.strip_prefix("cannot find type `").or_else(|| message.strip_prefix("cannot find trait `")) {
        return Some((Code::UnknownName, quoted(rest)?));
    }
    if let Some(rest) = message.strip_prefix('`')
        && rest.contains("` is private to package `")
    {
        return Some((Code::Private, quoted(rest)?));
    }
    None
}

impl From<Diagnostic> for FileDiagnostic {
    fn from(d: Diagnostic) -> Self {
        let (mut code, mut data) = (d.code, d.data);
        if code.is_none()
            && let Some((c, name)) = code_of_message(&d.message)
        {
            code = Some(c);
            data = Some(Box::new(DiagData { name: Some(name), ..DiagData::default() }));
        }
        FileDiagnostic { span: d.span, severity: d.severity, message: d.message, notes: d.notes, code, data }
    }
}

/// Result of the `checked` stage for one file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Checked {
    pub diagnostics: Vec<Diagnostic>,
    pub refs: Vec<IdeRef>,
    /// Types of expressions by where they are written, for completion.
    pub types: Vec<(Span, ebe_sema::Ty)>,
    /// MIR of every function that type-checked.
    pub mir: Vec<mir::Body>,
    /// The files the file includes with `include_str` and `include_bytes`.
    pub(crate) includes: Vec<include::Included>,
    #[serde(skip)]
    mir_fingerprints: OnceLock<Vec<Hash>>,
}

struct Tracked<T> {
    dependencies: Dependencies,
    value: T,
}

type CheckedRecord = Tracked<Arc<Checked>>;

impl<T> Tracked<T> {
    fn fingerprint(&self, base: &Hash) -> Hash {
        let mut fp = Fingerprint::new("tracked");
        fp.hash(base).hash(self.dependencies.digest());
        fp.finish()
    }
}

impl Checked {
    /// A fingerprint of the MIR of the function at `index` of `mir`.
    pub(crate) fn mir_fingerprint(&self, index: usize) -> Hash {
        self.mir_fingerprints.get_or_init(|| self.mir.iter().map(build::serialized_hash).collect())[index]
    }
}

impl CheckedRecord {
    /// Also says which files were included, and what was in them.
    fn checked_fingerprint(&self, base: &Hash) -> Hash {
        let tracked = self.fingerprint(base);
        if self.value.includes.is_empty() {
            return tracked;
        }
        let mut fp = Fingerprint::new("checked with includes");
        fp.hash(&tracked);
        for file in &self.value.includes {
            fp.str(&file.path.to_string_lossy()).hash(&file.hash.unwrap_or_default());
        }
        fp.finish()
    }
}

pub struct ParseResult {
    pub parse: Parse,
    /// The parser panicked and this is an empty file standing in for it. It is never
    /// stored, and neither is anything made from it.
    pub failed: bool,
}

pub struct ItemsResult {
    pub tree: ItemTree,
    pub hash: Hash,
}

struct PackageResult {
    scope: Arc<PackageScope>,
}

/// All package scopes of the workspace plus the hashes derived from them.
pub struct Packages {
    pub env: Arc<Env>,
    /// Hash over every interface in the workspace.
    pub global: Hash,
    /// Problems that only show once every package is known, by the file they are in:
    /// two impls of one trait for the same type.
    pub conflicts: HashMap<FileId, Vec<FileDiagnostic>>,
}

fn decode_syntax(bytes: &[u8]) -> Option<ParseResult> {
    let (green, errors): (Vec<u8>, Vec<(String, u32, u32)>) = postcard::from_bytes(bytes).ok()?;
    let green = ebe_syntax::decode_green(&green)?;
    let errors = errors
        .into_iter()
        .map(|(message, a, b)| ebe_syntax::SyntaxError {
            message,
            range: ebe_syntax::TextRange::new(a.into(), b.into()),
        })
        .collect();
    Some(ParseResult { parse: Parse { green, errors }, failed: false })
}

fn encode_syntax(r: &ParseResult) -> Vec<u8> {
    let errors: Vec<(String, u32, u32)> = r
        .parse
        .errors
        .iter()
        .map(|e| (e.message.clone(), e.range.start().into(), e.range.end().into()))
        .collect();
    postcard::to_stdvec(&(ebe_syntax::encode_green(&r.parse.green), errors)).unwrap_or_default()
}

fn decode_items(bytes: &[u8]) -> Option<ItemsResult> {
    let tree: ItemTree = postcard::from_bytes(bytes).ok()?;
    Some(ItemsResult { tree, hash: ebe_cache::hash(bytes) })
}

/// Parse a file. A panic in the parser leaves the file empty, with one error that says so.
fn parse_source(key: &str, text: &str) -> ParseResult {
    let parsed = ice::catch(|| {
        let _doing = ice::enter(format!("parsing {key}"));
        ice::inject("parse", key);
        ebe_syntax::parse(text)
    });
    match parsed {
        Ok(parse) => ParseResult { parse, failed: false },
        Err(ice) => {
            let mut parse = ebe_syntax::parse("");
            parse.errors.push(ebe_syntax::SyntaxError { message: ice.to_string(), range: Default::default() });
            ParseResult { parse, failed: true }
        }
    }
}

fn encode_items(r: &ItemsResult) -> Vec<u8> {
    postcard::to_stdvec(&r.tree).unwrap_or_default()
}

fn lower_items(parsed: &ParseResult) -> ItemsResult {
    if parsed.failed {
        ice::taint();
    }
    let tree = ebe_sema::item_tree::lower(&parsed.parse.tree());
    let hash = ebe_cache::hash(&postcard::to_stdvec(&tree).unwrap_or_default());
    ItemsResult { tree, hash }
}

/// Type-check one file and lower its functions to MIR. Also says how much of the time went
/// into the lowering. A panic in the checker or the lowering becomes one error in the file.
/// Where a file being checked is, and what reads the files it includes.
#[derive(Clone, Copy)]
struct CheckFile<'a> {
    key: &'a str,
    id: FileId,
    abs: &'a Path,
    includes: &'a include::Includes,
}

fn check_one(file: CheckFile, parsed: &ParseResult, env: &Env) -> (Checked, Duration) {
    let key = file.key;
    if parsed.failed {
        ice::taint();
    }
    let checked = ice::catch(|| {
        let _doing = ice::enter(format!("checking {key}"));
        ice::inject("check", key);
        check_one_unguarded(file, parsed, env)
    });
    checked.unwrap_or_else(|ice| {
        let error = Diagnostic::error((0, 0), ice.to_string());
        let checked = Checked {
            diagnostics: vec![error],
            refs: Vec::new(),
            types: Vec::new(),
            mir: Vec::new(),
            includes: Vec::new(),
            mir_fingerprints: OnceLock::new(),
        };
        (checked, Duration::ZERO)
    })
}

fn check_one_unguarded(file: CheckFile, parsed: &ParseResult, env: &Env) -> (Checked, Duration) {
    let CheckFile { key, id, .. } = file;
    let tree = parsed.parse.tree();
    let included = std::cell::RefCell::new(Vec::new());
    let reader = |written: &str| {
        let (seen, found) = file.includes.read(file.abs, written);
        let mut included = included.borrow_mut();
        if !included.contains(&seen) {
            included.push(seen);
        }
        found
    };
    let check = ebe_sema::check_file(id, &tree, env, &reader);
    let source = mir::Source::new(key, &ebe_syntax::ast::AstNode::syntax(&tree).text().to_string());
    let mut diagnostics = check.diagnostics;
    let mut bodies = Vec::new();
    let mut lowering = Duration::ZERO;
    for body in &check.bodies {
        if body.has_errors {
            continue;
        }
        let start = Instant::now();
        let (mir, diags) = mir::lower(body, env, &source);
        lowering += start.elapsed();
        let failed = diags.iter().any(|d| d.severity == Severity::Error);
        diagnostics.extend(diags);
        if !failed {
            bodies.push(mir);
        }
    }
    let mut refs = check.refs;
    refs.extend(ebe_sema::ide::static_refs(id, &tree, env));
    refs.sort_by_key(|r| r.span);
    (Checked {
        diagnostics, refs, types: check.types, mir: bodies, includes: included.into_inner(),
        mir_fingerprints: OnceLock::new(),
    }, lowering)
}

fn make_checked(
    cache: &Cache,
    persist: bool,
    (file, base): (CheckFile, Hash),
    syntax: &ParseResult,
    env: &Env,
) -> (Option<Made<CheckedRecord>>, Spent, Duration) {
    let key = file.key;
    let mut spent = Spent::default();
    let mut lowering = Duration::ZERO;
    let made = make(
        cache,
        persist,
        (Stage::Checked, key, base),
        |bytes| {
            let (dependencies, body) = postcard::take_from_bytes::<Dependencies>(bytes).ok()?;
            if !dependencies.matches(env) {
                return None;
            }
            let checked: Checked = postcard::from_bytes(body).ok()?;
            if !file.includes.unchanged(&checked.includes) {
                return None;
            }
            Some(Tracked { dependencies, value: Arc::new(checked) })
        },
        |checked| {
            postcard::to_stdvec(&(&checked.dependencies, checked.value.as_ref()))
                .expect("checked result serializes")
        },
        || {
            let ((checked, time), dependencies) =
                Dependencies::record(env, || check_one(file, syntax, env));
            lowering = time;
            Some(Tracked { dependencies, value: Arc::new(checked) })
        },
        &mut spent,
    );
    (made, spent, lowering)
}

/// A stage result made away from the session, by one of the threads of `Session::warm`.
struct Made<T> {
    value: Arc<T>,
    /// Came out of the persistent cache and not out of a computation.
    from_disk: bool,
    /// What to write to the persistent cache.
    payload: Option<Vec<u8>>,
}

/// Where a thread of `Session::warm` spent its time.
#[derive(Default, Clone, Copy)]
struct Spent {
    read: Duration,
    compute: Duration,
    write: Duration,
}

/// What `Session::memo` does for one result, without the session: look in the persistent
/// cache, compute as a last resort, and encode what was computed.
fn make<T>(
    cache: &Cache,
    persist: bool,
    (stage, key, fp): (Stage, &str, Hash),
    decode: impl FnOnce(&[u8]) -> Option<T>,
    encode: impl FnOnce(&T) -> Vec<u8>,
    compute: impl FnOnce() -> Option<T>,
    spent: &mut Spent,
) -> Option<Made<T>> {
    let start = Instant::now();
    let stored = cache.get(stage, key).filter(|(stored, _)| *stored == fp).and_then(|(_, bytes)| decode(&bytes));
    spent.read += start.elapsed();
    if let Some(value) = stored {
        return Some(Made { value: Arc::new(value), from_disk: true, payload: None });
    }
    let start = Instant::now();
    let (value, tainted) = ice::tainted(compute);
    let value = value?;
    spent.compute += start.elapsed();
    let start = Instant::now();
    let payload = (persist && !tainted).then(|| encode(&value));
    spent.write += start.elapsed();
    Some(Made { value: Arc::new(value), from_disk: false, payload })
}

pub(crate) struct FileEntry {
    pub id: FileId,
    pub abs: PathBuf,
    pub stamp: Option<FileStamp>,
    pub error: Option<String>,
    pub hash: Hash,
    pub text: Option<Arc<str>>,
}

type MemValue = Arc<dyn Any + Send + Sync>;

pub(crate) struct State {
    /// Source files by logical path (`src/...`, `core/...` or `<dependency>/...`).
    pub files: BTreeMap<String, FileEntry>,
    scan_errors: BTreeMap<PathBuf, String>,
    /// A scan filled `files` from the disk and the cache's file table.
    pub(crate) files_scanned: bool,
    disk_revision: u64,
    disk_packages: Option<Arc<Packages>>,
    pub overlays: HashMap<String, Arc<str>>,
    mem: HashMap<(Stage, String), Vec<(Hash, MemValue)>>,
    /// Access tick for `Stage::Objects` and `Stage::Instances` entries kept in `mem`, used
    /// to cap in-RAM object cache growth while `redb` remains the durable backing store.
    mem_lru: HashMap<(Stage, String), u64>,
    mem_tick: u64,
    /// The object files this daemon wrote or checked for a link, as it left them.
    pub(crate) object_files: HashMap<PathBuf, FileStamp>,
    /// The build memos this daemon wrote, by key: the disk revision and the programs' stamps
    /// they were written for.
    pub(crate) memos: HashMap<String, (u64, Vec<Option<FileStamp>>)>,
    /// What the last link plan's `mono::collect` worked out, for the next one.
    pub(crate) mono_cache: ebe_mir::mono::MonoCache,
    /// Links of programs whose own code calls frameworks that a C package's dev shared
    /// library carries, which therefore link the frameworks too.
    pub(crate) framework_links: std::collections::HashSet<String>,
    pending: Vec<Entry>,
    /// The fingerprint of each executable's last link and of the plan it was linked from.
    /// Also in the persistent cache, where it arrives a little later than here.
    pub links: HashMap<String, build::LinkRecord>,
    /// What the latest hot build of each program was linked from, for its patches.
    pub hot_bases: HashMap<String, build::HotBase>,
    pub counters: Counters,
    pub timings: Timings,
    /// Time already attributed to stages inside the one being timed; see `Session::timed`.
    nested: Duration,
    next_file_id: u32,
}

impl State {
    /// Forget everything computed, keeping what was read: the files, their contents and the
    /// editor's buffers.
    fn reset_after_panic(&mut self) {
        self.mem.clear();
        self.mem_lru.clear();
        self.object_files.clear();
        self.mono_cache = Default::default();
        self.pending.clear();
        self.links.clear();
        self.hot_bases.clear();
        self.disk_packages = None;
        self.nested = Duration::ZERO;
    }

    /// Drop what is remembered about files and packages that no longer exist.
    pub(crate) fn forget_files(&mut self, present: &std::collections::BTreeSet<String>) {
        let packages: std::collections::BTreeSet<String> = present.iter().map(|p| package_of(p)).collect();
        self.mem.retain(|(stage, key), _| match stage {
            Stage::Objects => present.contains(key.split_once('\0').map_or(key.as_str(), |(path, _)| path)),
            Stage::Syntax | Stage::Items | Stage::Checked => present.contains(key),
            Stage::Packages => packages.contains(key),
            _ => true,
        });
        self.mem_lru.retain(|k, _| self.mem.contains_key(k));
    }
}

/// Writes stage results to the persistent cache behind the requests that computed them.
///
/// A request needs its results in memory, where they are the moment they exist. That they
/// are also on disk matters to the next daemon, so nobody waits for it: a thread takes the
/// batches in the order they were made.
struct Writer {
    queue: Mutex<Option<Sender<Vec<Entry>>>>,
    /// How many batches are handed over and not written yet.
    waiting: Arc<(Mutex<usize>, Condvar)>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Writer {
    fn start(cache: Arc<Cache>) -> Writer {
        let (queue, batches) = channel::<Vec<Entry>>();
        let waiting = Arc::new((Mutex::new(0usize), Condvar::new()));
        let done = waiting.clone();
        let thread = std::thread::Builder::new().name("cache writer".to_string()).spawn(move || {
            for batch in batches {
                // a panic here must not leave the count up, or `settle` would wait forever
                match ice::catch(|| cache.put_all(&batch)) {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => eprintln!("ebe: {e}"),
                    Err(ice) => eprintln!("ebe: {ice}"),
                }
                *done.0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
                done.1.notify_all();
            }
        });
        // without the thread the batches are written by whoever brings them
        let queue = thread.is_ok().then_some(queue);
        Writer { queue: Mutex::new(queue), waiting, thread: Mutex::new(thread.ok()) }
    }

    fn write(&self, cache: &Cache, batch: Vec<Entry>) {
        if batch.is_empty() {
            return;
        }
        let queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        let Some(sender) = queue.as_ref() else {
            if let Err(e) = cache.put_all(&batch) {
                eprintln!("ebe: {e}");
            }
            return;
        };
        *self.waiting.0.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        if sender.send(batch).is_err() {
            *self.waiting.0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        }
    }

    /// Wait until everything handed over so far is in the cache.
    fn settle(&self) {
        let mut waiting = self.waiting.0.lock().unwrap_or_else(|e| e.into_inner());
        while *waiting > 0 {
            waiting = self.waiting.1.wait(waiting).unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        // closing the queue lets the thread finish what it has and end
        drop(self.queue.lock().unwrap_or_else(|e| e.into_inner()).take());
        if let Some(thread) = self.thread.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = thread.join();
        }
    }
}

pub struct Engine {
    root: PathBuf,
    /// What belongs to this compiler build in the workspace: its cache, its copy of the
    /// core library, its object files. See `state_dir`.
    own: PathBuf,
    /// Replaced as a whole when a manifest changes. Lock order: `state` before `workspace`.
    workspace: RwLock<Arc<Workspace>>,
    cache: Arc<Cache>,
    writer: Writer,
    state: Mutex<State>,
    build_lock: Mutex<()>,
    /// Whose tests are read and built.
    scope: TestScope,
    /// The files included with `include_str` and `include_bytes` so far.
    includes: include::Includes,
}

/// Identifies the running compiler build: the package version plus a stamp of the
/// executable. A cache or daemon belonging to another build is discarded.
///
/// The stamp is a hash of the executable's contents, so copying or reinstalling the same
/// compiler keeps the cache, and two different builds never share one.
///
/// Hashing the executable takes longer than answering a request about a project in which
/// nothing changed, and every command needs the stamp to greet the daemon. So the workspace
/// at `root` remembers it in `.ebe/build-id`, next to the path, size and modification time of
/// the executable it belongs to (of the last few executables used there), and it is computed
/// again only when one of those differs.
pub fn build_id(root: &Path) -> String {
    static STAMP: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let stamp = STAMP.get_or_init(|| executable_stamp(root, true).unwrap_or_else(|| "unknown".to_string()));
    format!("{}-{stamp}{}", env!("CARGO_PKG_VERSION"), build_id_salt())
}

/// Compute the handshake version without creating workspace files.
pub fn client_build_id(root: &Path) -> String {
    let stamp = executable_stamp(root, false).unwrap_or_else(|| "unknown".to_string());
    format!("{}-{stamp}{}", env!("CARGO_PKG_VERSION"), build_id_salt())
}

/// For tests, which need two compiler builds and have one: `EBE_BUILD_ID_SALT` makes this
/// process count as another build. Only in builds with debug assertions.
fn build_id_salt() -> String {
    if !cfg!(debug_assertions) {
        return String::new();
    }
    match std::env::var("EBE_BUILD_ID_SALT") {
        Ok(salt) if !salt.is_empty() => {
            format!("-{}", salt.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>())
        }
        _ => String::new(),
    }
}

fn executable_stamp(root: &Path, persist: bool) -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let meta = std::fs::metadata(&exe).ok()?;
    let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    // one line for each executable seen lately: an editor's `ebe` and a terminal's may differ
    let identity = format!("{}\t{}\t{modified}\t", exe.display(), meta.len());
    let dir = root.join(".ebe");
    let memo = dir.join("build-id");
    let remembered = std::fs::read_to_string(&memo).unwrap_or_default();
    let valid = |stamp: &str| stamp.len() == 16 && stamp.bytes().all(|b| b.is_ascii_hexdigit());
    if let Some(stamp) = remembered.lines().find_map(|line| line.strip_prefix(identity.as_str()))
        && valid(stamp)
    {
        return Some(stamp.to_string());
    }
    let stamp = ebe_cache::hex(&ebe_cache::hash(&std::fs::read(&exe).ok()?))[..16].to_string();
    if !persist {
        return Some(stamp);
    }
    let path_prefix = format!("{}\t", exe.display());
    let mut lines = vec![format!("{identity}{stamp}")];
    lines.extend(
        remembered
            .lines()
            .filter(|line| !line.starts_with(&path_prefix) && line.matches('\t').count() == 3)
            .take(3)
            .map(str::to_string),
    );
    // Renamed into place, so the client never reads half a file.
    let temporary = dir.join(format!("build-id.{}", std::process::id()));
    if std::fs::create_dir_all(&dir).is_ok()
        && std::fs::write(&temporary, lines.join("\n") + "\n").is_ok()
        && std::fs::rename(&temporary, &memo).is_err()
    {
        let _ = std::fs::remove_file(&temporary);
    }
    Some(stamp)
}

/// The directory of `.ebe` that belongs to one compiler build: `.ebe/builds/<build id>`. Two
/// builds (an editor's and a terminal's `ebe`, say) each have their own daemon, cache, copy
/// of the core library and object files, so neither throws away what the other made.
pub fn state_dir(root: &Path, build_id: &str) -> PathBuf {
    let name: String =
        build_id.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' }).collect();
    root.join(".ebe").join("builds").join(name)
}

impl Engine {
    pub fn open(root: &Path) -> Result<Engine, String> {
        Engine::open_with(root, &build_id(root))
    }

    pub fn open_with(root: &Path, build_id: &str) -> Result<Engine, String> {
        Engine::open_scoped(root, build_id, TestScope::Project)
    }

    /// An engine whose tests are those of `scope`: `TestScope::Core` reads the test files of
    /// the core library, which the project's engine leaves out, and builds them. It keeps a
    /// cache of its own, as it sees other files.
    pub fn open_scoped(root: &Path, build_id: &str, scope: TestScope) -> Result<Engine, String> {
        ice::install_hook();
        let root = dunce::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
        let state = state_dir(&root, build_id);
        let workspace = Workspace::load(&root)?.with_core(state.join("core"));
        workspace::materialise_core(&workspace.core)?;
        // a build for another target keeps a cache of its own: what `#[cfg]` keeps and how big
        // a `usize` is differ
        let own_dir = if scope == TestScope::Core {
            state.join("core-test")
        } else if ebe_sema::target::current().is_wasm() {
            state.join("web")
        } else {
            state.clone()
        };
        std::fs::create_dir_all(&own_dir).map_err(|e| format!("{}: {e}", own_dir.display()))?;
        let cache_path = own_dir.join("cache.redb");
        let cache = Arc::new(Cache::open(&cache_path, build_id)?);
        let next_file_id = cache.next_file_id();
        let engine = Engine {
            root,
            own: state,
            workspace: RwLock::new(Arc::new(workspace)),
            writer: Writer::start(cache.clone()),
            cache,
            build_lock: Mutex::new(()),
            includes: include::Includes::default(),
            scope,
            state: Mutex::new(State {
                files: BTreeMap::new(),
                scan_errors: BTreeMap::new(),
                files_scanned: false,
                disk_revision: 0,
                disk_packages: None,
                overlays: HashMap::new(),
                mem: HashMap::new(),
                mem_lru: HashMap::new(),
                object_files: HashMap::new(),
                framework_links: Default::default(),
                mono_cache: Default::default(),
                memos: HashMap::new(),
                mem_tick: 0,
                pending: Vec::new(),
                links: HashMap::new(),
                hot_bases: HashMap::new(),
                counters: Counters::default(),
                timings: Timings::default(),
                nested: Duration::ZERO,
                next_file_id,
            }),
        };
        engine.sync_disk();
        Ok(engine)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The directory of this compiler build in the workspace; see `state_dir`.
    pub fn state_dir(&self) -> &Path {
        &self.own
    }

    /// The persistent stage cache, for inspection, with everything in it that the requests
    /// so far have computed.
    pub fn cache(&self) -> &Cache {
        self.writer.settle();
        &self.cache
    }

    /// Whether the persistent cache holds something that a crash would lose.
    pub fn cache_unsynced(&self) -> bool {
        self.cache.unsynced()
    }

    /// Make everything computed so far survive the process.
    pub fn sync_cache(&self) -> Result<(), String> {
        self.writer.settle();
        self.cache.sync()
    }

    /// Compact the persistent cache database if entries were pruned since last compaction.
    pub fn compact_cache(&self) -> Result<bool, String> {
        self.writer.settle();
        self.cache.compact_if_pruned()
    }

    /// Directories to watch for external file edits: the workspace root, dependency roots,
    /// and any directories holding `include_str`/`include_bytes` files outside them.
    pub fn watch_roots(&self) -> Vec<PathBuf> {
        let mut roots = BTreeSet::new();
        roots.insert(self.root.clone());
        let ws = self.workspace();
        for dep in ws.deps.values() {
            roots.insert(dep.root.clone());
        }
        for dir in self.includes.dirs() {
            if dir.is_dir() && !roots.iter().any(|r| dir.starts_with(r)) {
                roots.insert(dir);
            }
        }
        roots.into_iter().collect()
    }

    /// The manifest and resolved dependencies as of the last `sync_disk`.
    pub fn workspace(&self) -> Arc<Workspace> {
        self.workspace.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn manifest(&self) -> Manifest {
        self.workspace().manifest.clone()
    }

    /// The state of the engine. A request that panicked while holding it may have left it
    /// half updated, so what it computed and remembered is dropped; the files and the
    /// editor's buffers stay.
    fn lock(&self) -> MutexGuard<'_, State> {
        match self.state.lock() {
            Ok(state) => state,
            Err(poisoned) => {
                let mut state = poisoned.into_inner();
                state.reset_after_panic();
                self.state.clear_poison();
                eprintln!("ebe: a request failed with an internal error; what it computed is forgotten");
                state
            }
        }
    }

    pub fn counters(&self) -> Counters {
        self.lock().counters
    }

    /// Where the time went since the counters were last reset.
    pub fn timings(&self) -> Timings {
        self.lock().timings
    }

    pub fn reset_counters(&self) {
        let mut st = self.lock();
        st.counters = Counters::default();
        st.timings = Timings::default();
    }

    /// Logical path (`src/...`, `core/...`, `<dependency>/...`) of an absolute path inside
    /// the workspace.
    pub fn logical(&self, abs: &Path) -> Option<String> {
        self.workspace().logical(&self.root, abs)
    }

    pub fn absolute(&self, logical: &str) -> PathBuf {
        self.workspace().absolute(&self.root, logical)
    }

    /// Replace the contents of a file with an unsaved editor buffer.
    pub fn set_overlay(&self, abs: &Path, text: String) {
        if let Some(logical) = self.logical(abs) {
            self.lock().overlays.insert(logical, Arc::from(text));
        }
    }

    pub fn clear_overlay(&self, abs: &Path) {
        if let Some(logical) = self.logical(abs) {
            self.lock().overlays.remove(&logical);
        }
    }

    /// Bring the manifests and the file table up to date with the file system. Returns
    /// whether anything changed.
    pub fn sync_disk(&self) -> bool {
        self.sync_disk_locked(&mut self.lock())
    }

    fn sync_disk_locked(&self, st: &mut State) -> bool {
        let start = Instant::now();
        let mut ws = self.workspace();
        let mut changed = false;
        if ws.is_stale() {
            ws = Arc::new(ws.reload(&self.root));
            *self.workspace.write().unwrap_or_else(|e| e.into_inner()) = ws.clone();
            changed = true;
        }
        let settle = || self.writer.settle();
        let changed = workspace::scan(&self.root, &ws, &self.cache, &settle, st, self.scope) || changed;
        let changed = self.includes.rescan() || changed;
        if changed {
            st.disk_revision += 1;
            st.disk_packages = None;
        }
        st.timings.scan += micros(start.elapsed());
        changed
    }

    /// Revision of the most recent disk scan that observed a workspace change.
    pub fn disk_revision(&self) -> u64 {
        self.lock().disk_revision
    }

    pub fn session(&self, view: View) -> Session<'_> {
        self.session_with(view, None)
    }

    pub(crate) fn refreshed_disk_session(&self) -> Session<'_> {
        let mut st = self.lock();
        self.sync_disk_locked(&mut st);
        self.session_from_state(st, View::Disk, None)
    }

    /// Run an editor query against one buffer snapshot and one disk view.
    pub fn with_editor<T>(&self, buffers: &EditorBuffers, query: impl FnOnce(&mut Session<'_>) -> T) -> T {
        let mut session = self.session_with(View::Editor, Some(buffers));
        let result = query(&mut session);
        session.flush();
        result
    }

    fn session_with<'a>(&'a self, view: View, buffers: Option<&'a EditorBuffers>) -> Session<'a> {
        self.session_from_state(self.lock(), view, buffers)
    }

    fn session_from_state<'a>(
        &'a self,
        st: MutexGuard<'a, State>,
        view: View,
        buffers: Option<&'a EditorBuffers>,
    ) -> Session<'a> {
        let ws = self.workspace();
        let mut session = Session {
            engine: self, st, ws, view, buffers, persist: true, packages: None, speculative: None,
        };
        // Results are persisted only when they describe what is on disk.
        session.persist = match buffers {
            Some(buffers) => buffers.iter().all(|(path, text)| {
                session.logical(path).is_some_and(|logical| session.matches_disk(&logical, text))
            }),
            None => view == View::Disk || session.st.overlays.iter().all(|(logical, text)| {
                session.matches_disk(logical, text)
            }),
        };
        session
    }

    /// Diagnostics for every file in the workspace, and for the manifests.
    pub fn diagnostics(&self, view: View) -> BTreeMap<PathBuf, Vec<FileDiagnostic>> {
        let mut s = self.session(view);
        let out = s.diagnostics();
        s.flush();
        out
    }

    /// Absolute paths of the workspace's own source files (not the core library).
    pub fn source_files(&self) -> Vec<PathBuf> {
        let st = self.lock();
        st.files
            .iter()
            .filter(|(logical, _)| logical.starts_with("src/"))
            .map(|(_, f)| f.abs.clone())
            .collect()
    }

    /// The `#[test]` functions of a project file.
    pub fn tests_in(&self, path: &Path) -> Vec<TestLens> {
        self.session(View::Editor).tests_in(path)
    }

    /// Source text of a file as seen by a view.
    pub fn source(&self, abs: &Path, view: View) -> Option<Arc<str>> {
        self.session(view).source(abs)
    }
}

/// One request against the engine. Holds the state lock for its whole lifetime.
pub struct Session<'e> {
    pub(crate) engine: &'e Engine,
    pub(crate) st: MutexGuard<'e, State>,
    /// The workspace this request sees, fixed for its whole lifetime.
    pub(crate) ws: Arc<Workspace>,
    view: View,
    buffers: Option<&'e EditorBuffers>,
    persist: bool,
    packages: Option<Arc<Packages>>,
    speculative: Option<BTreeMap<String, Arc<str>>>,
}

pub fn package_of(logical: &str) -> String {
    let dir = match logical.rfind('/') {
        Some(i) => &logical[..i],
        None => "",
    };
    if dir == "src" {
        return String::new();
    }
    dir.strip_prefix("src/").unwrap_or(dir).to_string()
}

/// The dependency that owns a package, or `None` for the project's own packages.
fn package_owner<'a>(pkg: &'a str, ws: &Workspace, from_src: bool) -> Option<&'a str> {
    if from_src {
        return None;
    }
    let first = pkg.split('/').next().unwrap_or(pkg);
    (first == ebe_sema::scope::CORE || ws.deps.contains_key(first)).then_some(first)
}

impl Session<'_> {
    /// Write the results computed by this request to the persistent cache.
    pub(crate) fn flush(&mut self) {
        let pending = std::mem::take(&mut self.st.pending);
        self.engine.writer.write(&self.engine.cache, pending);
    }

    /// The fingerprint of an executable's last link and of the plan it was linked from.
    pub(crate) fn last_link(&self, key: &str) -> Option<build::LinkRecord> {
        if let Some(link) = self.st.links.get(key) {
            return Some(*link);
        }
        let (link, payload) = self.engine.cache.get(Stage::Links, key)?;
        let (plan, output) = postcard::from_bytes(&payload).ok()?;
        Some(build::LinkRecord { link, plan, output })
    }

    /// Run `f` and add the time it takes to one stage, less what stages timed inside it
    /// already claimed.
    pub(crate) fn timed<R>(&mut self, slot: Slot, f: impl FnOnce(&mut Self) -> R) -> R {
        let outer = std::mem::take(&mut self.st.nested);
        let start = Instant::now();
        let result = f(self);
        let elapsed = start.elapsed();
        *slot(&mut self.st.timings) += micros(elapsed.saturating_sub(self.st.nested));
        self.st.nested = outer + elapsed;
        result
    }

    pub fn absolute(&self, logical: &str) -> PathBuf {
        self.ws.absolute(&self.engine.root, logical)
    }

    /// Problems with the manifests, as diagnostics on the `ebe.toml` they belong to.
    pub fn manifest_diagnostics(&self) -> BTreeMap<PathBuf, Vec<FileDiagnostic>> {
        let mut out: BTreeMap<PathBuf, Vec<FileDiagnostic>> = BTreeMap::new();
        for (path, message) in self.ws.problems(&self.engine.root, self.st.files.keys()) {
            out.entry(path).or_default().push(FileDiagnostic::new((0, 0), Severity::Error, message));
        }
        for (path, message) in &self.st.scan_errors {
            out.entry(path.clone()).or_default().push(FileDiagnostic::new((0, 0), Severity::Error, message));
        }
        out
    }

    pub fn file_id(&self, logical: &str) -> Option<FileId> {
        self.st.files.get(logical).map(|f| f.id)
    }

    pub fn logical_of(&self, id: FileId) -> Option<String> {
        self.st.files.iter().find(|(_, f)| f.id == id).map(|(p, _)| p.clone())
    }

    pub fn paths(&self) -> Vec<String> {
        self.st.files.keys().cloned().collect()
    }

    pub fn logical(&self, abs: &Path) -> Option<String> {
        self.ws.logical(&self.engine.root, abs)
    }

    fn matches_disk(&self, logical: &str, text: &str) -> bool {
        self.st.files.get(logical).is_some_and(|file| {
            file.error.is_none() && ebe_cache::hash(text.as_bytes()) == file.hash
        })
    }

    fn overlay(&self, logical: &str) -> Option<Arc<str>> {
        if let Some(text) = self.speculative.as_ref().and_then(|files| files.get(logical)) {
            return Some(text.clone());
        }
        if self.view == View::Disk {
            return None;
        }
        match self.buffers {
            Some(buffers) => match self.st.files.get(logical) {
                Some(entry) => buffers.get(&entry.abs).cloned(),
                None => buffers.get(&self.absolute(logical)).cloned(),
            },
            None => self.st.overlays.get(logical).cloned(),
        }
    }

    pub fn with_speculative_sources<T>(
        &mut self,
        sources: BTreeMap<String, Arc<str>>,
        query: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let original = self.speculative.replace(sources);
        let persist = std::mem::replace(&mut self.persist, false);
        let packages = self.packages.take();
        let result = query(self);
        self.speculative = original;
        self.persist = persist;
        self.packages = packages;
        result
    }

    pub fn source(&mut self, abs: &Path) -> Option<Arc<str>> {
        let logical = self.logical(abs)?;
        self.text(&logical).map(|t| t.0)
    }

    pub fn diagnostics(&mut self) -> BTreeMap<PathBuf, Vec<FileDiagnostic>> {
        let files = self.all_diagnostics();
        let mut out = self.manifest_diagnostics();
        for (logical, diagnostics) in files {
            out.entry(self.absolute(&logical)).or_default().extend(diagnostics);
        }
        out
    }

    /// Text and content hash of a file.
    pub fn text(&mut self, logical: &str) -> Option<(Arc<str>, Hash)> {
        if let Some(text) = self.overlay(logical) {
            let hash = ebe_cache::hash(text.as_bytes());
            return Some((text, hash));
        }
        let entry = self.st.files.get_mut(logical)?;
        if entry.error.is_some() {
            return None;
        }
        if entry.text.is_none() {
            match workspace::read_source(&entry.abs) {
                Ok(text) if ebe_cache::hash(text.as_bytes()) == entry.hash => entry.text = Some(text),
                result => {
                    entry.error = Some(result.err().unwrap_or_else(|| "source file changed since the last scan".to_string()));
                    return None;
                }
            }
        }
        Some((entry.text.clone()?, entry.hash))
    }

    /// Content hash without loading the text when the cache already knows it.
    fn content_hash(&mut self, logical: &str) -> Option<Hash> {
        if let Some(text) = self.overlay(logical) {
            return Some(ebe_cache::hash(text.as_bytes()));
        }
        self.st.files.get(logical).filter(|f| f.error.is_none()).map(|f| f.hash)
    }

    /// Look a stage result up in memory, then on disk, and compute it as a last resort.
    fn memo<T: Send + Sync + 'static>(
        &mut self,
        stage: Stage,
        key: &str,
        fp: Hash,
        decode: impl FnOnce(&[u8]) -> Option<T>,
        encode: impl FnOnce(&T) -> Vec<u8>,
        compute: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<Arc<T>, String> {
        if let Some(value) = self.remembered(stage, key, fp) {
            return Ok(value);
        }
        let value: Option<T> = self.timed(|t| &mut t.cache_read, |s| {
            let (stored, payload) = s.engine.cache.get(stage, key)?;
            let value = if stored == fp { decode(&payload) } else { None };
            if value.is_some() {
                s.st.counters.disk_hits += 1;
            }
            value
        });
        let value = match value {
            Some(v) => v,
            None => {
                let (v, tainted) = ice::tainted(|| match stage {
                    Stage::Syntax => self.timed(|t| &mut t.parse, compute),
                    Stage::Items => self.timed(|t| &mut t.items, compute),
                    Stage::Packages => self.timed(|t| &mut t.packages, compute),
                    Stage::Checked => self.timed(|t| &mut t.check, compute),
                    // object code is compiled outside the session; see `LinkPlan::run`
                    Stage::Objects | Stage::Instances | Stage::Links => compute(self),
                });
                let v = v?;
                self.count(stage);
                if self.persist && !tainted {
                    let payload = self.timed(|t| &mut t.cache_write, |_| encode(&v));
                    self.st.pending.push(Entry { stage, key: key.to_string(), fingerprint: fp, payload });
                }
                v
            }
        };
        let arc = Arc::new(value);
        self.remember(stage, key, fp, arc.clone());
        Ok(arc)
    }

    /// A stage result that is in memory already.
    fn remembered<T: Send + Sync + 'static>(&self, stage: Stage, key: &str, fp: Hash) -> Option<Arc<T>> {
        self.remembered_where(stage, key, fp, |_| true)
    }

    fn remembered_where<T: Send + Sync + 'static>(
        &self,
        stage: Stage,
        key: &str,
        fp: Hash,
        valid: impl Fn(&T) -> bool,
    ) -> Option<Arc<T>> {
        let entries = self.st.mem.get(&(stage, key.to_string()))?;
        entries.iter().filter(|(h, _)| *h == fp).find_map(|(_, value)| {
            value.clone().downcast::<T>().ok().filter(|value| valid(value))
        })
    }

    /// Keep a stage result in memory, with the one it replaces: an editor goes back and
    /// forth between two versions of a file. Compiled object/instance buffers are bounded in
    /// RAM (with `redb` backing evicted entries) so long-lived daemons do not grow unbounded.
    fn remember<T: Send + Sync + 'static>(&mut self, stage: Stage, key: &str, fp: Hash, value: Arc<T>) {
        const MAX_MEM_OBJECTS: usize = 256;
        let map_key = (stage, key.to_string());
        let entries = self.st.mem.entry(map_key.clone()).or_default();
        entries.insert(0, (fp, value as MemValue));
        entries.truncate(2);
        if matches!(stage, Stage::Objects | Stage::Instances) {
            self.st.mem_tick = self.st.mem_tick.wrapping_add(1);
            let tick = self.st.mem_tick;
            self.st.mem_lru.insert(map_key, tick);
            if self.st.mem_lru.len() > MAX_MEM_OBJECTS {
                let overflow = self.st.mem_lru.len() - MAX_MEM_OBJECTS;
                let mut oldest: Vec<((Stage, String), u64)> =
                    self.st.mem_lru.iter().map(|(k, &t)| (k.clone(), t)).collect();
                oldest.sort_by_key(|(_, t)| *t);
                for (evict, _) in oldest.into_iter().take(overflow) {
                    self.st.mem_lru.remove(&evict);
                    // what says an object is still right stays, without its code
                    let Some(entries) = self.st.mem.get_mut(&evict) else { continue };
                    entries.retain_mut(|(_, value)| {
                        match value.clone().downcast::<build::Object>().map(|object| object.stub()) {
                            Ok(Some(stub)) => *value = Arc::new(stub),
                            Ok(None) => {}
                            Err(_) => return false,
                        }
                        true
                    });
                }
            }
        }
    }

    /// Note that a stage ran.
    fn count(&mut self, stage: Stage) {
        let c = &mut self.st.counters;
        match stage {
            Stage::Syntax => c.parse += 1,
            Stage::Items => c.items += 1,
            Stage::Packages => c.packages += 1,
            Stage::Checked => c.checked += 1,
            Stage::Objects => c.objects += 1,
            Stage::Instances => c.instances += 1,
            Stage::Links => c.links += 1,
        }
    }

    /// Take over a result that `make` produced on another thread, as `memo` would have.
    fn adopt<T: Send + Sync + 'static>(&mut self, stage: Stage, key: &str, fp: Hash, made: Made<T>) {
        if made.from_disk {
            self.st.counters.disk_hits += 1;
        } else {
            self.count(stage);
        }
        if let Some(payload) = made.payload {
            self.st.pending.push(Entry { stage, key: key.to_string(), fingerprint: fp, payload });
        }
        self.remember(stage, key, fp, made.value);
    }

    /// Add the time a parallel step took to the stages it worked on, in proportion to what
    /// its threads spent on each.
    fn account(&mut self, wall: Duration, parts: &[(Slot, Duration)]) {
        let total: Duration = parts.iter().map(|(_, time)| *time).sum();
        if total.is_zero() {
            return;
        }
        for (slot, time) in parts {
            *slot(&mut self.st.timings) += micros(wall.mul_f64(time.as_secs_f64() / total.as_secs_f64()));
        }
        self.st.nested += wall;
    }

    /// Bring the per-file stages up to date for every file at once, on every core.
    ///
    /// Each file is parsed, summarised and checked on its own, and reads nothing but the
    /// file and the package scopes, so the files of a project are independent work. After
    /// this the stage functions below find every result in memory. With fewer than two files
    /// to do, they do the work themselves.
    pub(crate) fn warm(&mut self) {
        let paths = self.paths();
        self.warm_syntax(&paths);
        self.warm_checked(&paths);
    }

    fn warm_syntax(&mut self, paths: &[String]) {
        struct Job {
            key: String,
            hash: Hash,
            /// The text when it is in memory; read from `abs` otherwise, if it is needed.
            text: Option<Arc<str>>,
            abs: PathBuf,
            syntax: Option<Arc<ParseResult>>,
            items: bool,
        }
        let mut jobs: Vec<Job> = Vec::new();
        for path in paths {
            let Some(hash) = self.content_hash(path) else { continue };
            let syntax = self.remembered::<ParseResult>(Stage::Syntax, path, hash);
            let items = self.remembered::<ItemsResult>(Stage::Items, path, hash).is_some();
            if syntax.is_some() && items {
                continue;
            }
            let overlay = self.overlay(path);
            let Some(entry) = self.st.files.get(path) else { continue };
            let text = overlay.or_else(|| entry.text.clone());
            jobs.push(Job { key: path.clone(), hash, text, abs: entry.abs.clone(), syntax, items });
        }
        if jobs.len() < 2 {
            return;
        }
        let (cache, persist) = (&self.engine.cache, self.persist);
        let start = Instant::now();
        let made = par::map(&jobs, |job| {
            let (mut parsing, mut lowering) = (Spent::default(), Spent::default());
            let mut made_syntax = None;
            let syntax = job.syntax.clone().or_else(|| {
                let made = make(
                    cache,
                    persist,
                    (Stage::Syntax, &job.key, job.hash),
                    decode_syntax,
                    encode_syntax,
                    || {
                        let text = match &job.text {
                            Some(text) => text.clone(),
                            None => {
                                let text = workspace::read_source(&job.abs).ok()?;
                                if ebe_cache::hash(text.as_bytes()) != job.hash {
                                    return None;
                                }
                                text
                            }
                        };
                        Some(parse_source(&job.key, &text))
                    },
                    &mut parsing,
                )?;
                let value = made.value.clone();
                made_syntax = Some(made);
                Some(value)
            });
            let made_items = if job.items {
                None
            } else {
                make(
                    cache,
                    persist,
                    (Stage::Items, &job.key, job.hash),
                    decode_items,
                    encode_items,
                    || Some(lower_items(syntax.as_deref()?)),
                    &mut lowering,
                )
            };
            (made_syntax, made_items, parsing, lowering)
        });
        let wall = start.elapsed();
        let mut spent = [Duration::ZERO; 4];
        for (job, (syntax, items, parsing, lowering)) in jobs.iter().zip(made) {
            if let Some(made) = syntax {
                self.adopt(Stage::Syntax, &job.key, job.hash, made);
            }
            if let Some(made) = items {
                self.adopt(Stage::Items, &job.key, job.hash, made);
            }
            spent[0] += parsing.read + lowering.read;
            spent[1] += parsing.compute;
            spent[2] += lowering.compute;
            spent[3] += parsing.write + lowering.write;
        }
        self.account(
            wall,
            &[
                (|t| &mut t.cache_read, spent[0]),
                (|t| &mut t.parse, spent[1]),
                (|t| &mut t.items, spent[2]),
                (|t| &mut t.cache_write, spent[3]),
            ],
        );
    }

    fn warm_checked(&mut self, paths: &[String]) {
        struct Job {
            key: String,
            fp: Hash,
            id: FileId,
            abs: PathBuf,
            syntax: Arc<ParseResult>,
        }
        let packages = self.packages();
        let mut jobs: Vec<Job> = Vec::new();
        for path in paths {
            let Some((id, content, fp)) = self.checked_inputs(path) else { continue };
            if self.remembered_checked(path, fp, &packages.env).is_some() {
                continue;
            }
            // without a tree there is nothing to do here; `checked` will say what is wrong
            let Some(syntax) = self.remembered::<ParseResult>(Stage::Syntax, path, content) else { continue };
            jobs.push(Job { key: path.clone(), fp, id, abs: self.absolute(path), syntax });
        }
        if jobs.len() < 2 {
            return;
        }
        // the largest files first: one of them should not be what everything waits for
        jobs.sort_by_key(|job| std::cmp::Reverse(u32::from(job.syntax.parse.green.text_len())));
        let (cache, persist, env) = (&self.engine.cache, self.persist, &packages.env);
        let includes = &self.engine.includes;
        let start = Instant::now();
        let made = par::map(&jobs, |job| {
            let file = CheckFile { key: &job.key, id: job.id, abs: &job.abs, includes };
            make_checked(cache, persist, (file, job.fp), &job.syntax, env)
        });
        let wall = start.elapsed();
        let mut spent = Spent::default();
        let mut lowering = Duration::ZERO;
        for (job, (made, time, mir)) in jobs.iter().zip(made) {
            if let Some(made) = made {
                self.adopt(Stage::Checked, &job.key, job.fp, made);
            }
            spent.read += time.read;
            spent.compute += time.compute;
            spent.write += time.write;
            lowering += mir;
        }
        self.account_checked(wall, spent, lowering);
    }

    fn account_checked(&mut self, wall: Duration, spent: Spent, lowering: Duration) {
        self.account(
            wall,
            &[
                (|t| &mut t.cache_read, spent.read),
                (|t| &mut t.check, spent.compute.saturating_sub(lowering)),
                (|t| &mut t.mir, lowering),
                (|t| &mut t.cache_write, spent.write),
            ],
        );
    }

    /// The source inputs to checking. Environment reads are validated separately.
    fn checked_inputs(&mut self, logical: &str) -> Option<(FileId, Hash, Hash)> {
        let content = self.content_hash(logical)?;
        let id = self.file_id(logical)?;
        let mut fp = Fingerprint::new("checked dependencies v1");
        fp.hash(&content).bytes(&id.0.to_le_bytes());
        Some((id, content, fp.finish()))
    }

    fn remembered_checked(&mut self, key: &str, base: Hash, env: &Env) -> Option<Arc<CheckedRecord>> {
        self.timed(|t| &mut t.cache_read, |s| {
            s.remembered_where(Stage::Checked, key, base, |record: &CheckedRecord| {
                record.dependencies.matches(env) && s.engine.includes.unchanged(&record.value.includes)
            })
        })
    }

    // --- stages -----------------------------------------------------------------------------

    pub fn parse(&mut self, logical: &str) -> Option<Arc<ParseResult>> {
        let hash = self.content_hash(logical)?;
        let key = logical.to_string();
        self.memo(
            Stage::Syntax,
            logical,
            hash,
            decode_syntax,
            encode_syntax,
            |s| {
                let (text, _) = s.text(&key).ok_or("file disappeared")?;
                Ok(parse_source(&key, &text))
            },
        )
        .ok()
    }

    pub fn items(&mut self, logical: &str) -> Option<Arc<ItemsResult>> {
        let hash = self.content_hash(logical)?;
        let key = logical.to_string();
        self.memo(
            Stage::Items,
            logical,
            hash,
            decode_items,
            encode_items,
            |s| Ok(lower_items(&*s.parse(&key).ok_or("file disappeared")?)),
        )
        .ok()
    }

    /// Resolve every package of the workspace, dependencies first.
    pub fn packages(&mut self) -> Arc<Packages> {
        if let Some(p) = &self.packages {
            return p.clone();
        }
        if self.persist && let Some(packages) = &self.st.disk_packages {
            self.packages = Some(packages.clone());
            return packages.clone();
        }
        let mut members: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for path in self.paths() {
            members.entry(package_of(&path)).or_default().push(path);
        }
        let names: BTreeSet<String> = members.keys().cloned().collect();
        // Which import roots each package may name: its own, `core`, and what the manifest
        // that owns it declares.
        let own_roots: BTreeSet<String> = members
            .iter()
            .filter(|(_, files)| files.iter().any(|f| f.starts_with("src/")))
            .map(|(pkg, _)| pkg.split('/').next().unwrap_or(pkg).to_string())
            .collect();
        let ws = self.ws.clone();
        let visibility = |pkg: &str, files: &[String]| -> (String, BTreeSet<String>) {
            let from_src = files.iter().any(|f| f.starts_with("src/"));
            let owner = package_owner(pkg, &ws, from_src);
            let mut roots: BTreeSet<String> = match owner {
                None => own_roots.clone(),
                Some(name) => BTreeSet::from([name.to_string()]),
            };
            roots.insert(ebe_sema::scope::CORE.to_string());
            if owner != Some(ebe_sema::scope::CORE) {
                roots.extend(ws.direct_deps(owner));
            }
            (owner.unwrap_or_default().to_string(), roots)
        };
        let mut trees: HashMap<String, Arc<ItemsResult>> = HashMap::new();
        let mut deps: HashMap<String, BTreeSet<String>> = HashMap::new();
        // what the files other than tests import, to tell a cycle that only a test makes
        let mut program_deps: HashMap<String, BTreeSet<String>> = HashMap::new();
        for (pkg, files) in &members {
            let mut pkg_trees = Vec::new();
            let mut program_trees = Vec::new();
            for f in files {
                if let Some(items) = self.items(f) {
                    trees.insert(f.clone(), items);
                }
            }
            for f in files {
                if let Some(items) = trees.get(f) {
                    pkg_trees.push(&items.tree);
                    if !workspace::is_test_file(f) {
                        program_trees.push(&items.tree);
                    }
                }
            }
            deps.insert(pkg.clone(), package_deps(pkg, &pkg_trees, &names));
            program_deps.insert(pkg.clone(), package_deps(pkg, &program_trees, &names));
        }

        // topological order; an edge that closes a cycle is left out of it, and the cycle is
        // noted for the scope builder to report at each of its imports
        let mut order: Vec<String> = Vec::new();
        let mut state: HashMap<String, u8> = HashMap::new();
        let mut cycles: Vec<Vec<String>> = Vec::new();
        let mut path: Vec<String> = Vec::new();
        fn visit(
            pkg: &str,
            deps: &HashMap<String, BTreeSet<String>>,
            state: &mut HashMap<String, u8>,
            order: &mut Vec<String>,
            path: &mut Vec<String>,
            cycles: &mut Vec<Vec<String>>,
        ) {
            match state.get(pkg) {
                // still being visited: the packages from it to here import each other round
                Some(1) => {
                    if let Some(at) = path.iter().position(|p| p == pkg) {
                        cycles.push(path[at..].to_vec());
                    }
                    return;
                }
                Some(_) => return,
                None => {}
            }
            state.insert(pkg.to_string(), 1);
            path.push(pkg.to_string());
            for d in deps.get(pkg).into_iter().flatten() {
                visit(d, deps, state, order, path, cycles);
            }
            path.pop();
            state.insert(pkg.to_string(), 2);
            order.push(pkg.to_string());
        }
        for pkg in &names {
            visit(pkg, &deps, &mut state, &mut order, &mut path, &mut cycles);
        }

        let mut env = Env::new(names.clone());
        let cycles_of = |pkg: &str| -> String {
            let on: Vec<String> =
                cycles.iter().filter(|c| c.iter().any(|p| p == pkg)).map(|c| c.join(">")).collect();
            on.join(";")
        };
        // Code sees the impls of its own project or dependency, of what that depends on,
        // and of `core`.
        let mut owners: HashMap<String, BTreeSet<String>> = HashMap::new();
        for owner in std::iter::once(None).chain(ws.deps.keys().map(|name| Some(name.as_str()))) {
            let mut seen: BTreeSet<String> = BTreeSet::new();
            let mut todo = vec![owner.unwrap_or_default().to_string()];
            while let Some(name) = todo.pop() {
                let deps = ws.direct_deps((!name.is_empty()).then_some(name.as_str()));
                if seen.insert(name) {
                    todo.extend(deps);
                }
            }
            seen.insert(ebe_sema::scope::CORE.to_string());
            owners.insert(owner.unwrap_or_default().to_string(), seen);
        }
        let core = ebe_sema::scope::CORE.to_string();
        owners.insert(core.clone(), BTreeSet::from([core]));
        env.set_owners(owners);
        // a cycle that a test file's import closes is the test's to answer for: the programs
        // are built without it
        let through_tests = |cycle: &Vec<String>| {
            (0..cycle.len()).any(|i| {
                let (from, to) = (&cycle[i], &cycle[(i + 1) % cycle.len()]);
                !program_deps.get(from).is_some_and(|d| d.contains(to))
            })
        };
        env.set_cycles(cycles.iter().map(|c| (c.clone(), through_tests(c))).collect());
        let mut interfaces = HashMap::new();
        let all_names = names.iter().cloned().collect::<Vec<_>>().join(",");
        // The packages by level: a package's dependencies are all on earlier levels (an
        // import that closes a cycle aside), so the packages of one level are built side by
        // side, each against what the earlier levels put in `env`.
        let mut level_of: HashMap<&str, usize> = HashMap::new();
        let mut levels: Vec<Vec<&String>> = Vec::new();
        for pkg in &order {
            let level = deps.get(pkg).into_iter().flatten()
                .filter_map(|d| level_of.get(d.as_str()))
                .max()
                .map_or(0, |l| l + 1);
            level_of.insert(pkg, level);
            if levels.len() <= level {
                levels.resize_with(level + 1, Vec::new);
            }
            levels[level].push(pkg);
        }
        struct Job {
            pkg: String,
            fp: Hash,
            dependencies: Hash,
            input: Option<PackageInputOwned>,
        }
        struct PackageInputOwned {
            files: Vec<(FileId, Arc<ItemsResult>)>,
            owner: String,
            visible_roots: BTreeSet<String>,
            test_files: BTreeSet<FileId>,
            binaries: BTreeMap<String, String>,
        }
        for level in levels {
            let mut jobs: Vec<Job> = Vec::new();
            for pkg in level {
                let files = &members[pkg];
                let (owner, visible_roots) = visibility(pkg, files);
                // the programs of the project, which its other packages cannot import
                let binaries: BTreeMap<String, String> = if owner.is_empty() {
                    ws.manifest.bin.iter()
                        .map(|(name, bin)| (bin.package_path(), name.clone()))
                        .filter(|(package, _)| !package.is_empty())
                        .collect()
                } else {
                    BTreeMap::new()
                };
                let mut fp = Fingerprint::new("package transitive inputs");
                fp.str(pkg).str(&all_names).str(&owner).str(&cycles_of(pkg));
                for (package, name) in &binaries {
                    fp.str(package).str(name);
                }
                fp.str(&visible_roots.iter().cloned().collect::<Vec<_>>().join(","));
                let mut inputs: Vec<(FileId, Arc<ItemsResult>)> = Vec::new();
                let mut test_files: BTreeSet<FileId> = BTreeSet::new();
                for f in files {
                    let (Some(id), Some(items)) = (self.file_id(f), trees.get(f)) else { continue };
                    fp.str(f).bytes(&id.0.to_le_bytes()).hash(&items.hash);
                    inputs.push((id, items.clone()));
                    if workspace::is_test_file(f) {
                        test_files.insert(id);
                    }
                }
                // Package validation can traverse types from indirect dependencies, for
                // example when checking an extern signature that contains nested structs.
                let mut dependencies = Fingerprint::new("package dependencies");
                for d in deps.get(pkg).into_iter().flatten() {
                    if let Some(interface) = interfaces.get(d) {
                        dependencies.str(d).hash(interface);
                    }
                }
                let dependencies = dependencies.finish();
                fp.hash(&dependencies);
                jobs.push(Job {
                    pkg: pkg.clone(),
                    fp: fp.finish(),
                    dependencies,
                    input: Some(PackageInputOwned { files: inputs, owner, visible_roots, test_files, binaries }),
                });
            }
            // what memory or the cache has already
            let mut found: Vec<Option<Arc<PackageResult>>> = Vec::with_capacity(jobs.len());
            for job in &jobs {
                if let Some(result) = self.remembered::<PackageResult>(Stage::Packages, &job.pkg, job.fp) {
                    found.push(Some(result));
                    continue;
                }
                let stored = self.timed(|t| &mut t.cache_read, |s| {
                    let (stored, payload) = s.engine.cache.get(Stage::Packages, &job.pkg)?;
                    let scope: PackageScope = if stored == job.fp { postcard::from_bytes(&payload).ok()? } else { return None };
                    s.st.counters.disk_hits += 1;
                    Some(Arc::new(PackageResult { scope: Arc::new(scope) }))
                });
                if let Some(result) = &stored {
                    self.remember(Stage::Packages, &job.pkg, job.fp, result.clone());
                }
                found.push(stored);
            }
            // the rest, built on every core
            let missing: Vec<usize> = (0..jobs.len()).filter(|i| found[*i].is_none()).collect();
            if !missing.is_empty() {
                let env_ref = &env;
                let jobs_ref = &jobs;
                let built = self.timed(|t| &mut t.packages, |_| {
                    par::map(&missing, |index| {
                        let job = &jobs_ref[*index];
                        let owned = job.input.as_ref().expect("inputs of a package to build");
                        let input = PackageInput {
                            path: job.pkg.clone(),
                            files: owned.files.iter().map(|(id, items)| (*id, &items.tree)).collect(),
                            owner: owned.owner.clone(),
                            visible_roots: Some(owned.visible_roots.clone()),
                            test_files: owned.test_files.clone(),
                            binaries: owned.binaries.clone(),
                        };
                        ice::tainted(|| build_package(&input, env_ref))
                    })
                });
                for (index, (scope, tainted)) in missing.into_iter().zip(built) {
                    let job = &jobs[index];
                    self.count(Stage::Packages);
                    if self.persist && !tainted {
                        let payload = self.timed(|t| &mut t.cache_write, |_| postcard::to_stdvec(&scope).unwrap_or_default());
                        self.st.pending.push(Entry { stage: Stage::Packages, key: job.pkg.clone(), fingerprint: job.fp, payload });
                    }
                    let result = Arc::new(PackageResult { scope: Arc::new(scope) });
                    self.remember(Stage::Packages, &job.pkg, job.fp, result.clone());
                    found[index] = Some(result);
                }
            }
            for (job, result) in jobs.iter().zip(found) {
                let Some(result) = result else { continue };
                let mut interface = Fingerprint::new("transitive package interface");
                interface.hash(&result.scope.interface_hash).hash(&job.dependencies);
                interfaces.insert(job.pkg.clone(), interface.finish());
                env.insert(result.scope.clone());
            }
        }
        let mut global = Fingerprint::new("global");
        for pkg in &names {
            if let Some(scope) = env.package_scope(pkg) {
                global.str(pkg).hash(&scope.interface_hash);
            }
        }
        let mut conflicts: HashMap<FileId, Vec<FileDiagnostic>> = HashMap::new();
        for overlap in ebe_sema::traits::overlapping_impls(&env) {
            let (Some(imp), Some(span)) = (env.impl_def(overlap.at), env.impl_span(overlap.at)) else {
                continue;
            };
            let name = env.trait_def(overlap.trait_id).map_or("?", |t| t.name.as_str());
            let mut message = format!(
                "conflicting implementations of `{name}` for `{}`",
                env.display(&imp.self_ty, &imp.generics)
            );
            let mut diagnostic = if overlap.other.file == overlap.at.file {
                let mut d = FileDiagnostic::new(span, Severity::Error, message);
                if let Some(other) = env.impl_span(overlap.other) {
                    d.notes.push((other, "the other implementation".to_string()));
                }
                d
            } else {
                let other = self.logical_of(overlap.other.file).unwrap_or_default();
                message.push_str(&format!(": the other one is in `{other}`"));
                FileDiagnostic::new(span, Severity::Error, message)
            };
            diagnostic.notes.dedup();
            conflicts.entry(overlap.at.file).or_default().push(diagnostic);
        }
        let packages =
            Arc::new(Packages { env: Arc::new(env), global: global.finish(), conflicts });
        if self.persist {
            self.st.disk_packages = Some(packages.clone());
        }
        self.packages = Some(packages.clone());
        packages
    }

    /// Type-check a file and lower its functions to MIR. Also returns the fingerprint.
    pub fn checked(&mut self, logical: &str) -> Option<(Arc<Checked>, Hash)> {
        let packages = self.packages();
        let (id, _, base) = self.checked_inputs(logical)?;
        let record = match self.remembered_checked(logical, base, &packages.env) {
            Some(record) => record,
            None => {
                let syntax = self.parse(logical)?;
                let start = Instant::now();
                let abs = self.absolute(logical);
                let file = CheckFile { key: logical, id, abs: &abs, includes: &self.engine.includes };
                let (made, spent, lowering) =
                    make_checked(&self.engine.cache, self.persist, (file, base), &syntax, &packages.env);
                self.account_checked(start.elapsed(), spent, lowering);
                let made = made?;
                let record = made.value.clone();
                self.adopt(Stage::Checked, logical, base, made);
                record
            }
        };
        Some((record.value.clone(), record.checked_fingerprint(&base)))
    }

    /// All diagnostics of one file: syntax, declarations and bodies.
    pub fn file_diagnostics(&mut self, logical: &str) -> Vec<FileDiagnostic> {
        let mut out: Vec<FileDiagnostic> = Vec::new();
        if let Some(parsed) = self.parse(logical) {
            for e in &parsed.parse.errors {
                out.push(FileDiagnostic::new(
                    (e.range.start().into(), e.range.end().into()),
                    Severity::Error,
                    e.message.clone(),
                ));
            }
        }
        let packages = self.packages();
        if let Some(id) = self.file_id(logical)
            && let Some(scope) = packages.env.scope_of(id) {
                out.extend(
                    scope.diagnostics.iter().filter(|(f, _)| *f == id).map(|(_, d)| d.clone().into()),
                );
            }
        if let Some(id) = self.file_id(logical)
            && let Some(conflicts) = packages.conflicts.get(&id)
        {
            out.extend(conflicts.iter().cloned());
        }
        if let Some((checked, _)) = self.checked(logical) {
            out.extend(checked.diagnostics.iter().cloned().map(Into::into));
        }
        if self.overlay(logical).is_none()
            && let Some(error) = self.st.files.get(logical).and_then(|file| file.error.as_ref())
        {
            out.push(FileDiagnostic::new((0, 0), Severity::Error, error));
        }
        // Warnings are advice to whoever owns the code: none for the core library or for
        // dependencies.
        if !logical.starts_with("src/") {
            out.retain(|d| d.severity == Severity::Error);
        }
        out.sort_by_key(|d| (d.span, d.message.clone()));
        out.dedup();
        out
    }

    pub(crate) fn all_diagnostics(&mut self) -> BTreeMap<String, Vec<FileDiagnostic>> {
        self.warm();
        let mut out = BTreeMap::new();
        for path in self.paths() {
            out.insert(path.clone(), self.file_diagnostics(&path));
        }
        out
    }
}
