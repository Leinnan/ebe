//! The compiler engine: one object that owns the workspace state and the cache, and answers
//! every question the LSP server and the command line ask.
//!
//! Work is organised in stages (parse, item tree, package scope, check + MIR, object code,
//! link). Each stage result is memoised under a fingerprint of its inputs, first in memory and
//! then in the redb cache, so unchanged inputs are never recomputed, across requests and
//! across daemon restarts.

pub use ebe_bundle::{app, bundle, library, metadata, project, signing};
mod build;
mod const_values;
pub mod coverage;
mod dangling;
mod dead;
pub mod deps;
mod doc;
mod hidden;
pub mod ice;
mod include;
pub mod inspect;
mod inspect_calls;
pub mod inspect_diff;
mod inspect_hash;
pub mod inspect_layout;
mod lints;
pub mod openapi_provider;
mod par;
pub mod profile;
pub mod progress;
pub mod trace;
pub mod vendor;
pub use ebe_test_runner as runner;
mod workspace;

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, RwLock};
use std::time::{Duration, Instant};

use crate::const_values::BodyInputs;
use ebe_cache::{Cache, Entry, FileRecord, FileStamp, Fingerprint, Hash, Stage, StageReader};
use ebe_mir as mir;
use ebe_sema::dependencies::Dependencies;
use ebe_sema::item_tree::ItemTree;
use ebe_sema::scope::{Env, KnownConst, PackageInput, PackageScope};
use ebe_sema::ty::{DefId, Diagnostic, FileId};
use ebe_sema::{IdeRef, build_package, package_deps};
use ebe_syntax::Parse;
use serde::{Deserialize, Serialize};

pub use build::TestLens;
pub use build::{
    Bins, BuildResult, HotPatch, build_dir, core_doctest_build_dir, core_doctest_sources,
    core_test_build_dir, test_build_dir,
};
pub use ebe_codegen::{
    Backend, BuildOptions, BuildProfile, Instrument, Lto, ProfileName, TargetCpu, cc,
    emscripten_tool, toolchain,
};
pub use ebe_doc_model::{
    DocFile, DocImpl, DocItem, DocKind, DocLibrary, DocLink, DocMember, DocPackage, DocPiece,
    DocScope, DocSource, Docs, prim_page,
};
pub use ebe_native::rust_target;
pub use ebe_sema::target;
pub use ebe_sema::ty::{Code, DiagData, Severity, Span};
pub use lints::LintLevel;
pub use progress::{Progress, Snapshot};
pub use runner::TestInfo;
pub use workspace::{
    Bin, Binary, Dependency, FeatureSelection, Manifest, Native, Source, TestScope, Workspace,
    feature_directory, find_root, materialise_core, parse_manifest, read_manifest, select_features,
    selected_features,
};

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
    /// The C sources compiled for them.
    #[serde(default)]
    pub c_files: u32,
    /// Results loaded from the persistent cache.
    pub disk_hits: u32,
}

/// Wall-clock time each stage took while a request was answered, in microseconds. What a
/// stage spends waiting for another stage counts for that other stage only, so the fields
/// add up to the time the compiler was busy.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Timings {
    /// Waiting for a build that was running already. No stage of that build is counted.
    pub queued: u64,
    /// Looking for changed files and manifests.
    pub scan: u64,
    pub parse: u64,
    pub items: u64,
    pub packages: u64,
    /// Type checking, without lowering to MIR.
    pub check: u64,
    /// Lowering to MIR and the move analysis.
    pub mir: u64,
    /// Validating, reusing, or building native libraries.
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
    /// Durations inside the main stages. Concurrent activities can overlap.
    pub details: BuildTimingDetails,
}

/// Build stage details in microseconds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BuildTimingDetails {
    pub native_compile: u64,
    pub cargo: BTreeMap<String, u64>,
    pub native_archive: u64,
    pub dev_dylib: u64,
    pub link_inputs: u64,
    pub linker: u64,
}

impl Timings {
    /// The stages in the order they run, with their names.
    pub fn stages(&self) -> [(&'static str, u64); 13] {
        [
            ("queued", self.queued),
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
    /// An error. Warnings come from the checker, which gives each a code.
    pub fn error(span: Span, message: impl Into<String>) -> Self {
        FileDiagnostic {
            span,
            severity: Severity::Error,
            message: message.into(),
            notes: Vec::new(),
            code: None,
            data: None,
        }
    }

    /// Whether the diagnostic says that the code is broken, so that what follows from it
    /// cannot be trusted: an error, and not a warning that `[lints]` denies.
    pub fn is_broken(&self) -> bool {
        self.severity == Severity::Error && !self.code.is_some_and(Code::is_warning)
    }
}

/// The diagnostic of a syntax error. One about a construct that Ebe does not have carries
/// the edits that write it in Ebe, when there are such.
fn syntax_diagnostic(e: &ebe_syntax::SyntaxError) -> FileDiagnostic {
    let mut out =
        FileDiagnostic::error((e.range.start().into(), e.range.end().into()), e.message.clone());
    if let Some(foreign) = &e.foreign {
        out.code = Some(Code::Foreign);
        let edits = foreign
            .edits
            .iter()
            .map(|(r, t)| ((r.start().into(), r.end().into()), t.clone()))
            .collect();
        out.data = Some(Box::new(DiagData { edits, ..DiagData::default() }));
    }
    out
}

/// What the checker says of a name that is not there.
fn missing_name(name: &str) -> [String; 5] {
    [
        format!("cannot find `{name}`"),
        format!("cannot find type `{name}`"),
        format!("cannot find type or package `{name}`"),
        format!("cannot find trait `{name}`"),
        format!("`{name}::"),
    ]
}

/// The function around `at`, or the item of the file for what is in none.
fn item_around(parsed: &ebe_syntax::Parse, at: ebe_syntax::TextSize) -> Span {
    let root = parsed.syntax();
    let token = root.token_at_offset(at);
    let Some(token) = token.clone().right_biased().or_else(|| token.left_biased()) else {
        return (0, u32::MAX);
    };
    let item = token.parent_ancestors().find(|n| {
        n.kind() == ebe_syntax::SyntaxKind::FN
            || n.parent().is_some_and(|p| p.kind() == ebe_syntax::SyntaxKind::SOURCE_FILE)
    });
    let range = item.map_or(root.text_range(), |n| n.text_range());
    (range.start().into(), range.end().into())
}

/// The code of a diagnostic made from a message alone, as name resolution makes them:
/// "cannot find type `X`", "`x` is private to package `p`".
fn code_of_message(message: &str) -> Option<(Code, String)> {
    // a path of Rust's library where only a message comes back, as for a type
    if message.starts_with("Ebe has no `") {
        return Some((Code::Foreign, String::new()));
    }
    let quoted = |rest: &str| rest.split('`').next().map(str::to_string);
    if let Some(rest) = message
        .strip_prefix("cannot find type `")
        .or_else(|| message.strip_prefix("cannot find trait `"))
    {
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
        FileDiagnostic {
            span: d.span,
            severity: d.severity,
            message: d.message,
            notes: d.notes,
            code,
            data,
        }
    }
}

/// Result of the `checked` stage for one file (IDE metadata is computed lazily via
/// `Session::ide_info` so CLI builds do not build or persist editor tables).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Checked {
    pub diagnostics: Vec<Diagnostic>,
    /// MIR of every function that type-checked.
    pub mir: Vec<mir::Body>,
    /// The functions, by their place in `mir`, where what a called function does with its
    /// arguments could make a reference dangle.
    pub(crate) pending: Vec<u32>,
    /// The same for a reference that a change to its container could make stale.
    pub(crate) stale_pending: Vec<u32>,
    /// The files the file includes with `include_str` and `include_bytes`.
    pub(crate) includes: Vec<include::Included>,
    #[serde(skip)]
    mir_fingerprints: OnceLock<Vec<Hash>>,
    /// The bodies' code without where it is in the file, which a hot build compares its
    /// patches by; worked out once, when a hot build first asks.
    #[serde(skip)]
    code_hashes: OnceLock<Vec<Hash>>,
    /// The same, one body at a time, for the few whose summaries are asked for.
    #[serde(skip)]
    summarized: OnceLock<Box<[OnceLock<Hash>]>>,
    /// The symbol of each body compiled with its file, worked out once instead of on every
    /// link plan.
    #[serde(skip)]
    file_symbols: OnceLock<Vec<String>>,
    /// `#[optimize]` of each body, or of the function a closure is written in.
    #[serde(skip)]
    optimizes: OnceLock<Vec<Option<ebe_sema::item_tree::Optimize>>>,
    /// A fingerprint of the bodies that compiling can run: those of `const fn` functions and
    /// of the initializers of constants.
    #[serde(skip)]
    run_fingerprint: OnceLock<Hash>,
}

/// On-demand IDE tables for one file (references and expression types for hover, goto,
/// references and completion). Kept in memory only, never persisted to `redb`.
#[derive(Debug, Clone, Default)]
pub struct IdeInfo {
    pub refs: Vec<IdeRef>,
    pub types: Vec<(Span, ebe_sema::Ty)>,
    pub local_types: Vec<(Span, ebe_sema::Ty)>,
}

struct Tracked<T> {
    dependencies: Dependencies,
    value: T,
}

type CheckedRecord = Tracked<Arc<Checked>>;
type IdeRecord = Tracked<Arc<IdeInfo>>;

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
        self.mir_fingerprints.get_or_init(|| self.mir.iter().map(build::serialized_hash).collect())
            [index]
    }

    pub(crate) fn run_fingerprint(&self, env: &ebe_sema::Env) -> Hash {
        *self.run_fingerprint.get_or_init(|| {
            let mut fp = Fingerprint::new("run while compiling");
            for (index, body) in self.mir.iter().enumerate() {
                if env.fn_sig(body.def).is_some_and(|sig| sig.is_const)
                    || env.const_sig(body.def).is_some()
                {
                    fp.hash(&self.mir_fingerprint(index));
                }
            }
            fp.finish()
        })
    }

    /// The symbol of the body at `index` of `mir`, as compiled in its file.
    pub(crate) fn file_symbol(&self, index: usize, env: &ebe_sema::Env) -> &str {
        self.file_symbols.get_or_init(|| {
            self.mir
                .iter()
                .map(|body| ebe_mir::mono::Instance::Fn(body.def, Vec::new()).symbol(env))
                .collect()
        })[index]
            .as_str()
    }

    /// `#[optimize]` of the body at `index`, or of the function a closure is written in.
    pub(crate) fn body_optimize(
        &self,
        index: usize,
        env: &ebe_sema::Env,
    ) -> Option<ebe_sema::item_tree::Optimize> {
        self.optimizes.get_or_init(|| {
            self.mir
                .iter()
                .map(|body| {
                    let written_in = ebe_sema::hir::closure_owner(body.def).unwrap_or(body.def);
                    env.fn_sig(written_in).and_then(|sig| sig.optimize)
                })
                .collect()
        })[index]
    }

    /// [ebe_mir::stale::body_hash] of the body at `index`, wherever it is in the file.
    pub(crate) fn body_hash(&self, index: usize) -> Hash {
        let each =
            self.summarized.get_or_init(|| self.mir.iter().map(|_| OnceLock::new()).collect());
        *each[index].get_or_init(|| {
            ebe_cache::Hash::from(ebe_mir::stale::body_hash(&self.mir[index], None))
        })
    }

    /// [build::code_hash] of the body at `index`.
    pub(crate) fn code_hash(&self, index: usize) -> Hash {
        self.code_hashes.get_or_init(|| self.mir.iter().map(build::code_hash).collect())[index]
    }

    pub(crate) fn has_mir_fingerprints(&self) -> bool {
        self.mir_fingerprints.get().is_some()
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
            fp.str(&file.written).hash(&file.hash.unwrap_or_default());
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

type PackageRecord = Tracked<Arc<PackageScope>>;

/// A package to build, and what it is built from.
pub(crate) struct PackageJob {
    pkg: String,
    fp: Hash,
    input: Option<PackageInputOwned>,
}

struct PackageInputOwned {
    files: Vec<(FileId, Arc<ItemsResult>)>,
    owner: String,
    visible_roots: BTreeSet<String>,
    test_files: BTreeSet<FileId>,
    binaries: BTreeMap<String, String>,
    features: ebe_sema::cfg::Features,
    dev_roots: BTreeSet<String>,
    names_project: bool,
    openapi_imports: BTreeMap<(FileId, String), String>,
}

impl PackageJob {
    fn input(&self, known: BTreeMap<DefId, KnownConst>) -> PackageInput<'_> {
        let owned = self.input.as_ref().expect("inputs of a package to build");
        PackageInput {
            path: self.pkg.clone(),
            files: owned.files.iter().map(|(id, items)| (*id, &items.tree)).collect(),
            owner: owned.owner.clone(),
            visible_roots: Some(owned.visible_roots.clone()),
            test_files: owned.test_files.clone(),
            binaries: owned.binaries.clone(),
            features: owned.features.clone(),
            dev_roots: owned.dev_roots.clone(),
            names_project: owned.names_project,
            openapi_imports: owned.openapi_imports.clone(),
            known,
        }
    }
}

/// All active package scopes of the workspace plus the hashes derived from them.
pub struct Packages {
    pub env: Arc<Env>,
    /// Hash over every active interface in the workspace.
    pub global: Hash,
    /// Problems that only show once every package is known, by the file they are in:
    /// two impls of one trait for the same type.
    pub conflicts: HashMap<FileId, Vec<FileDiagnostic>>,
    /// Files belonging to active packages (all project/dependency files plus transitively
    /// imported `core/` packages).
    pub active_paths: Vec<String>,
}

fn decode_syntax(bytes: &[u8]) -> Option<ParseResult> {
    let err_len = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    let err_bytes = bytes.get(4..4 + err_len)?;
    let green_bytes = bytes.get(4 + err_len..)?;
    let errors: Vec<EncodedError> =
        if err_len == 0 { Vec::new() } else { postcard::from_bytes(err_bytes).ok()? };
    let green = ebe_syntax::decode_green(green_bytes)?;
    let errors = errors
        .into_iter()
        .map(|(message, a, b, foreign)| ebe_syntax::SyntaxError {
            message,
            range: ebe_syntax::TextRange::new(a.into(), b.into()),
            foreign: foreign.map(|(edits, hides, local, partial)| {
                let edits = edits
                    .into_iter()
                    .map(|(a, b, text)| (ebe_syntax::TextRange::new(a.into(), b.into()), text))
                    .collect();
                Box::new(ebe_syntax::Foreign { edits, hides, local, partial })
            }),
        })
        .collect();
    Some(ParseResult { parse: Parse { green, errors }, failed: false })
}

/// A syntax error as it is kept in the cache: the message, its range, and the edits, hidden
/// messages and reach of one about a construct that Ebe does not have.
type EncodedForeign = (Vec<(u32, u32, String)>, Vec<String>, Vec<String>, bool);
type EncodedError = (String, u32, u32, Option<EncodedForeign>);

fn encode_syntax(r: &ParseResult) -> Vec<u8> {
    let err_bytes = if r.parse.errors.is_empty() {
        Vec::new()
    } else {
        let errors: Vec<EncodedError> = r
            .parse
            .errors
            .iter()
            .map(|e| {
                let foreign = e.foreign.as_deref().map(|f| {
                    let edits = f
                        .edits
                        .iter()
                        .map(|(r, t)| (r.start().into(), r.end().into(), t.clone()))
                        .collect();
                    (edits, f.hides.clone(), f.local.clone(), f.partial)
                });
                (e.message.clone(), e.range.start().into(), e.range.end().into(), foreign)
            })
            .collect();
        postcard::to_stdvec(&errors).unwrap_or_default()
    };
    let green = ebe_syntax::encode_green(&r.parse.green);
    let mut out = Vec::with_capacity(4 + err_bytes.len() + green.len());
    out.extend_from_slice(&(err_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&err_bytes);
    out.extend_from_slice(&green);
    out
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
            parse.errors.push(ebe_syntax::SyntaxError {
                message: ice.to_string(),
                range: Default::default(),
                foreign: None,
            });
            ParseResult { parse, failed: true }
        }
    }
}

fn lower_items_with_bytes(
    parsed: &ParseResult,
    features: &ebe_sema::cfg::Features,
) -> (ItemsResult, Vec<u8>) {
    if parsed.failed {
        ice::taint();
    }
    let tree = ebe_sema::item_tree::lower(&parsed.parse.tree(), features);
    let bytes = postcard::to_stdvec(&tree).unwrap_or_default();
    let hash = ebe_cache::hash(&bytes);
    (ItemsResult { tree, hash }, bytes)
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
            mir: Vec::new(),
            pending: Vec::new(),
            stale_pending: Vec::new(),
            includes: Vec::new(),
            mir_fingerprints: OnceLock::new(),
            code_hashes: OnceLock::new(),
            summarized: OnceLock::new(),
            file_symbols: OnceLock::new(),
            run_fingerprint: OnceLock::new(),
            optimizes: OnceLock::new(),
        };
        (checked, Duration::ZERO)
    })
}

fn mir_source_from_green(label: &str, green: &ebe_syntax::GreenNodeData) -> mir::Source {
    fn walk(node: &ebe_syntax::GreenNodeData, offset: &mut u32, starts: &mut Vec<u32>) {
        for child in node.children() {
            match child {
                ebe_syntax::NodeOrToken::Node(n) => walk(n, offset, starts),
                ebe_syntax::NodeOrToken::Token(t) => {
                    let bytes = t.text().as_bytes();
                    let base = *offset;
                    for (i, &b) in bytes.iter().enumerate() {
                        if b == b'\n' {
                            starts.push(base + i as u32 + 1);
                        }
                    }
                    *offset = base + bytes.len() as u32;
                }
            }
        }
    }
    let mut starts = vec![0u32];
    let mut offset = 0u32;
    walk(green, &mut offset, &mut starts);
    mir::Source::from_line_starts(label, starts)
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
    let source = mir_source_from_green(key, &parsed.parse.green);
    let lang = mir::LangItems::find(env);
    let mut diagnostics = check.diagnostics;
    let mut bodies = Vec::new();
    let mut lowering = Duration::ZERO;
    let mut pending = Vec::new();
    let mut stale_pending = Vec::new();
    for body in &check.bodies {
        if body.has_errors {
            continue;
        }
        let start = Instant::now();
        let (mir, diags, more) = mir::lower_with_lang(body, env, &source, lang.as_ref());
        lowering += start.elapsed();
        let failed = diags.iter().any(|d| d.severity == Severity::Error);
        diagnostics.extend(diags);
        if !failed {
            // only the project's own files are told about warnings
            if key.starts_with("src/") {
                let found = ebe_mir::assignments::unused(&mir, env);
                diagnostics
                    .extend(found.into_iter().filter_map(|d| dead::assignment(&parsed.parse, d)));
            }
            if more.borrows {
                pending.push(bodies.len() as u32);
            }
            if more.stale {
                stale_pending.push(bodies.len() as u32);
            }
            bodies.push(mir);
        }
    }
    (
        Checked {
            diagnostics,
            mir: bodies,
            pending,
            stale_pending,
            includes: included.into_inner(),
            mir_fingerprints: OnceLock::new(),
            code_hashes: OnceLock::new(),
            summarized: OnceLock::new(),
            file_symbols: OnceLock::new(),
            run_fingerprint: OnceLock::new(),
            optimizes: OnceLock::new(),
        },
        lowering,
    )
}

fn make_checked(
    reader: Option<&StageReader>,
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
        reader,
        cache,
        persist,
        (Stage::Checked, key, base),
        |bytes| {
            let (dependencies, body) = postcard::take_from_bytes::<Dependencies>(bytes).ok()?;
            if !dependencies.matches(env) {
                return None;
            }
            let mut checked: Checked = postcard::from_bytes(body).ok()?;
            if !file.includes.found_again(file.abs, &mut checked.includes) {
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
#[allow(clippy::too_many_arguments)]
fn make<T>(
    reader: Option<&StageReader>,
    cache: &Cache,
    persist: bool,
    (stage, key, fp): (Stage, &str, Hash),
    decode: impl Fn(&[u8]) -> Option<T>,
    encode: impl FnOnce(&T) -> Vec<u8>,
    compute: impl FnOnce() -> Option<T>,
    spent: &mut Spent,
) -> Option<Made<T>> {
    let start = Instant::now();
    let stored = match reader {
        Some(reader) => reader.get_if(key, fp, decode),
        None => cache.get_if(stage, key, fp, decode),
    };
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
    /// The directories that are groups of their package (`GROUP_FILE`), from the last scan.
    pub(crate) groups: Groups,
    scan_errors: BTreeMap<PathBuf, String>,
    /// A scan filled `files` from the disk and the cache's file table.
    pub(crate) files_scanned: bool,
    /// The immutable `core/` directory has been scanned into `files` already.
    pub(crate) core_scanned: bool,
    disk_revision: u64,
    inspect_graphs: Vec<inspect::CachedGraph>,
    disk_packages: Option<Arc<Packages>>,
    /// Each file's `ItemTree` hash when `disk_packages` was built, so pure body edits that
    /// leave item trees unchanged reuse `disk_packages` and `Env.revision` in O(1).
    disk_packages_items: HashMap<String, Hash>,
    disk_packages_dirty: BTreeSet<String>,
    disk_packages_stale: bool,
    /// The `required_core` and `all_core_required` of the session that built
    /// `disk_packages`, which only a session that asks for the same may take.
    disk_packages_required: (BTreeSet<String>, bool),
    /// What the constants of `disk_packages` were worked out from.
    disk_packages_bodies: BodyInputs,
    /// Cached global trait-impl overlap diagnostics keyed by `env.global_impls_hash()`.
    last_conflicts: Option<(Hash, HashMap<FileId, Vec<FileDiagnostic>>)>,
    /// Lazily computed IDE tables (`IdeRef` + expression types) by logical path.
    ide_cache: HashMap<String, Vec<(Hash, Arc<IdeRecord>)>>,
    /// Source-map origin of synthesized virtual OpenAPI files, for LSP go-to-definition.
    pub(crate) openapi_origins: HashMap<FileId, openapi_provider::OpenApiOrigin>,
    pub overlays: HashMap<String, Arc<str>>,
    mem: [HashMap<String, Vec<(Hash, MemValue)>>; Stage::COUNT],
    /// Access tick for `Stage::Objects` and `Stage::Instances` entries kept in `mem`, used
    /// to cap in-RAM object cache growth while `redb` remains the durable backing store.
    mem_lru: HashMap<(Stage, String), u64>,
    mem_tick: u64,
    /// The object files this daemon wrote or checked for a link, as it left them.
    pub(crate) object_files: HashMap<PathBuf, FileStamp>,
    /// Link keys whose persisted `object_files` stamps were loaded from `redb` already.
    pub(crate) loaded_object_dirs: std::collections::HashSet<PathBuf>,
    /// The build memos this daemon wrote, by key, with the disk revision and the programs'
    /// stamps they were written for.
    #[allow(clippy::type_complexity)]
    pub(crate) memos: HashMap<String, ((u64, Vec<Option<FileStamp>>), Arc<build::BuildMemo>)>,
    /// What the last link plan's `mono::collect` worked out, for the next one.
    pub(crate) mono_cache: ebe_mir::mono::MonoCache,
    /// The same for a check, which starts from all of the project's code rather than from
    /// one program, and what the last check found by it, with the fingerprint of everything
    /// it was worked out from.
    pub(crate) check_mono_cache: ebe_mir::mono::MonoCache,
    pub(crate) check_instances: Option<(Hash, BTreeMap<String, Vec<FileDiagnostic>>)>,
    /// What checking instantiation found for each file's own functions, under a key made
    /// from the instances its generic calls name. A body edit keeps that key, so the rest
    /// of the project are not instantiated again.
    pub(crate) check_instance_files: HashMap<String, (Hash, Vec<(String, FileDiagnostic)>)>,
    pub(crate) check_instance_world: Option<Hash>,
    /// Source fingerprints validated clean at that world. An unchanged file needs no
    /// instantiation check; a file with its own cache entry uses that entry's key instead.
    pub(crate) check_instance_baseline: HashMap<String, Hash>,
    /// Links of programs whose own code calls frameworks that a C package's dev shared
    /// library carries, which therefore link the frameworks too.
    pub(crate) framework_links: std::collections::HashSet<String>,
    pending: Vec<Entry>,
    /// The references that dangle across calls, by file.
    dangling: HashMap<String, dangling::Kept>,
    /// What each file declares and names, for the warnings about unused items.
    dead_facts: dead::Known,
    /// What the dead code warnings saw in the code of each checked file.
    dead_notes: dead::NotedFiles,
    dead_project: dead::KnownProject,
    /// The fingerprint of each executable's last link and of the plan it was linked from.
    /// Also in the persistent cache, where it arrives a little later than here.
    pub links: HashMap<String, build::LinkRecord>,
    /// What the latest hot build of each program was linked from, for its patches.
    pub hot_bases: HashMap<String, build::HotBase>,
    pub counters: Counters,
    pub timings: Timings,
    /// Time already attributed to stages inside the one being timed; see `Session::timed`.
    nested: Duration,
}

impl State {
    pub(crate) fn mem_stage(&self, stage: Stage) -> &HashMap<String, Vec<(Hash, MemValue)>> {
        &self.mem[stage.index()]
    }

    /// Forget everything computed, keeping what was read: the files, their contents and the
    /// editor's buffers.
    fn reset_after_panic(&mut self) {
        for map in &mut self.mem {
            map.clear();
        }
        self.mem_lru.clear();
        self.object_files.clear();
        self.loaded_object_dirs.clear();
        self.mono_cache = Default::default();
        self.check_mono_cache = Default::default();
        self.check_instances = None;
        self.check_instance_files.clear();
        self.check_instance_world = None;
        self.check_instance_baseline.clear();
        self.memos.clear();
        self.pending.clear();
        self.dangling.clear();
        self.dead_facts.clear();
        self.dead_notes.clear();
        self.dead_project = None;
        self.links.clear();
        self.hot_bases.clear();
        self.disk_packages = None;
        self.disk_packages_items.clear();
        self.disk_packages_dirty.clear();
        self.disk_packages_stale = true;
        self.last_conflicts = None;
        self.ide_cache.clear();
        self.nested = Duration::ZERO;
    }

    /// Drop what is remembered about files and packages that no longer exist.
    pub(crate) fn forget_files(&mut self, present: &std::collections::BTreeSet<String>) {
        let packages: std::collections::BTreeSet<String> =
            present.iter().map(|p| self.groups.package_of(p)).collect();
        self.mem[Stage::Objects.index()].retain(|key, _| {
            present.contains(key.split_once('\0').map_or(key.as_str(), |(path, _)| path))
        });
        for stage in [Stage::Syntax, Stage::Items, Stage::Checked] {
            self.mem[stage.index()].retain(|key, _| present.contains(key));
        }
        self.dangling.retain(|key, _| present.contains(key));
        self.dead_facts.retain(|key, _| present.contains(key));
        self.dead_notes.retain(|key, _| present.contains(key) || key.starts_with("core/"));
        self.mem[Stage::Packages.index()].retain(|key, _| packages.contains(key));
        self.ide_cache.retain(|key, _| present.contains(key));
        self.mem_lru.retain(|(stage, key), _| self.mem[stage.index()].contains_key(key));
    }
}

enum WriteOp {
    Entries(Vec<Entry>),
    Files(Vec<(String, FileRecord)>, Option<u32>),
}

/// Writes stage results to the persistent cache behind the requests that computed them.
///
/// A request needs its results in memory, where they are the moment they exist. That they
/// are also on disk matters to the next daemon, so nobody waits for it: a thread takes the
/// batches in the order they were made.
struct Writer {
    queue: Mutex<Option<Sender<WriteOp>>>,
    /// How many batches are handed over and not written yet.
    waiting: Arc<(Mutex<usize>, Condvar)>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Writer {
    fn start(cache: Arc<Cache>) -> Writer {
        let (queue, batches) = channel::<WriteOp>();
        let waiting = Arc::new((Mutex::new(0usize), Condvar::new()));
        let done = waiting.clone();
        let thread =
            std::thread::Builder::new().name("cache writer".to_string()).spawn(move || {
                for op in batches {
                    // a panic here must not leave the count up, or `settle` would wait forever
                    let res = ice::catch(|| match op {
                        WriteOp::Entries(batch) => cache.put_all(&batch),
                        WriteOp::Files(records, next_id) => {
                            cache.put_files_and_id(&records, next_id)
                        }
                    });
                    match res {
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

    fn send(&self, cache: &Cache, op: WriteOp) {
        let queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        let Some(sender) = queue.as_ref() else {
            let res = match op {
                WriteOp::Entries(batch) => cache.put_all(&batch),
                WriteOp::Files(records, next_id) => cache.put_files_and_id(&records, next_id),
            };
            if let Err(e) = res {
                eprintln!("ebe: {e}");
            }
            return;
        };
        *self.waiting.0.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        if sender.send(op).is_err() {
            *self.waiting.0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        }
    }

    fn write(&self, cache: &Cache, batch: Vec<Entry>) {
        if batch.is_empty() {
            return;
        }
        self.send(cache, WriteOp::Entries(batch));
    }

    fn write_files(&self, cache: &Cache, records: Vec<(String, FileRecord)>, next_id: Option<u32>) {
        if records.is_empty() && next_id.is_none() {
            return;
        }
        self.send(cache, WriteOp::Files(records, next_id));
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
    build_context: Option<String>,
    /// Replaced as a whole when a manifest changes. Lock order: `state` before `workspace`.
    workspace: RwLock<Arc<Workspace>>,
    cache: Arc<Cache>,
    writer: Writer,
    state: Mutex<State>,
    build_lock: Mutex<()>,
    /// The progress of the build that holds `build_lock`, for the requests waiting for it.
    active: progress::Active,
    /// Whose tests are read and built.
    scope: TestScope,
    /// The files included with `include_str` and `include_bytes` so far.
    includes: include::Includes,
    /// Functions a traced build leaves out (`--trace-exclude`): `package::function` globs.
    trace_exclude: Mutex<Vec<String>>,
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
    let stamp =
        STAMP.get_or_init(|| executable_stamp(root, true).unwrap_or_else(|| "unknown".to_string()));
    format!("{}-{stamp}{}{}", env!("CARGO_PKG_VERSION"), build_id_salt(), vendor::build_id_salt())
}

/// Compute the handshake version without creating workspace files.
pub fn client_build_id(root: &Path) -> String {
    let stamp = executable_stamp(root, false).unwrap_or_else(|| "unknown".to_string());
    format!("{}-{stamp}{}{}", env!("CARGO_PKG_VERSION"), build_id_salt(), vendor::build_id_salt())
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
    let name: String = build_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' })
        .collect();
    root.join(".ebe").join("builds").join(name)
}

impl Engine {
    /// Leave the functions `patterns` match out of the next traced builds: globs over
    /// `package::function` (`function` for the root package), where `*` matches anything.
    pub fn set_trace_exclude(&self, patterns: Vec<String>) {
        *self.trace_exclude.lock().unwrap_or_else(|e| e.into_inner()) = patterns;
    }

    pub(crate) fn trace_exclude(&self) -> Vec<String> {
        self.trace_exclude.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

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
        Self::open_instance_scoped(root, build_id, build_id, scope, None, false)
    }

    /// Open a project engine with private state for this daemon instance.
    pub fn open_instance(
        root: &Path,
        build_id: &str,
        instance: &str,
        build_context: Option<String>,
    ) -> Result<Engine, String> {
        Self::open_instance_scoped(
            root,
            build_id,
            instance,
            TestScope::Project,
            build_context,
            false,
        )
    }

    /// [`Engine::open_instance`] for a daemon an editor starts: a project whose manifest
    /// cannot be read is opened all the same, with what is wrong with the manifest among
    /// its diagnostics (see [`Workspace::load_tolerant`]).
    pub fn open_instance_tolerant(
        root: &Path,
        build_id: &str,
        instance: &str,
        build_context: Option<String>,
    ) -> Result<Engine, String> {
        Self::open_instance_scoped(
            root,
            build_id,
            instance,
            TestScope::Project,
            build_context,
            true,
        )
    }

    fn open_instance_scoped(
        root: &Path,
        build_id: &str,
        instance: &str,
        scope: TestScope,
        build_context: Option<String>,
        tolerant: bool,
    ) -> Result<Engine, String> {
        ice::install_hook();
        let root = dunce::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
        let state = state_dir(&root, instance);
        let workspace = if scope == TestScope::CoreDoc {
            // the copy with the examples' test files, which `ebe test --doc --core` wrote
            Workspace::load(&root)?.with_core(build::core_doctest_sources(&root))
        } else {
            // In the machine-wide cache when it is on: the core library's files are then in
            // the same place for every project, which is what their debug information names,
            // so that projects share their objects.
            let shared = ebe_cache::shared::global();
            let core = match shared {
                Some(store) => store.dir().join(store.compiler(build_id, "core")),
                None => state.join("core"),
            };
            let loaded =
                if tolerant { Workspace::load_tolerant(&root) } else { Workspace::load(&root) };
            let workspace = loaded?.with_core(core);
            // one process writes it out at a time
            let _lock = shared
                .and_then(|store| store.lock(&store.compiler(build_id, "core-lock"), &[0; 32]));
            workspace::materialise_core(&workspace.core)?;
            workspace
        };
        // a build for another target keeps a cache of its own: what `#[cfg]` keeps and how big
        // a `usize` is differ
        let other = build::other_target_dir();
        let own_dir = match (scope.is_core(), other) {
            (true, _) if scope == TestScope::CoreDoc => state.join("core-doctest"),
            (true, None) => state.join("core-test"),
            // the browser's tests of `core` have shared the host's directory so far
            (true, Some(_)) if ebe_sema::target::current().is_wasm() => state.join("core-test"),
            (true, Some(other)) => state.join(other).join("core-test"),
            (false, Some(other)) => state.join(other),
            (false, None) => state.clone(),
        };
        // so does a build with other features than the defaults, which the daemon builds with
        let own_dir = feature_directory(own_dir);
        std::fs::create_dir_all(&own_dir).map_err(|e| format!("{}: {e}", own_dir.display()))?;
        let cache_path = own_dir.join("cache.redb");
        // The project keeps a cache for each target and choice of features in a directory of
        // its own, but the machine-wide cache behind it is one store: what was checked with
        // one target's `#[cfg]` must not be found by a build for another, whose items differ.
        let variant = own_dir
            .strip_prefix(&state)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let cache_id =
            if variant.is_empty() { build_id.to_string() } else { format!("{build_id}/{variant}") };
        let cache = Arc::new(Cache::open(&cache_path, &cache_id)?);
        let engine = Engine {
            root,
            own: state,
            build_context,
            workspace: RwLock::new(Arc::new(workspace)),
            writer: Writer::start(cache.clone()),
            cache,
            build_lock: Mutex::new(()),
            active: progress::Active::default(),
            includes: include::Includes::default(),
            trace_exclude: Mutex::new(Vec::new()),
            scope,
            state: Mutex::new(State {
                files: BTreeMap::new(),
                groups: Groups::default(),
                scan_errors: BTreeMap::new(),
                files_scanned: false,
                core_scanned: false,
                disk_revision: 0,
                inspect_graphs: Vec::new(),
                disk_packages: None,
                disk_packages_items: HashMap::new(),
                disk_packages_dirty: BTreeSet::new(),
                disk_packages_stale: true,
                disk_packages_required: Default::default(),
                disk_packages_bodies: BodyInputs::default(),
                last_conflicts: None,
                ide_cache: HashMap::new(),
                openapi_origins: HashMap::new(),
                overlays: HashMap::new(),
                mem: std::array::from_fn(|_| HashMap::new()),
                mem_lru: HashMap::new(),
                object_files: HashMap::new(),
                loaded_object_dirs: std::collections::HashSet::new(),
                framework_links: Default::default(),
                mono_cache: Default::default(),
                check_mono_cache: Default::default(),
                check_instances: None,
                check_instance_files: HashMap::new(),
                check_instance_world: None,
                check_instance_baseline: HashMap::new(),
                memos: HashMap::new(),
                mem_tick: 0,
                pending: Vec::new(),
                dangling: HashMap::new(),
                dead_facts: HashMap::new(),
                dead_notes: HashMap::new(),
                dead_project: None,
                links: HashMap::new(),
                hot_bases: HashMap::new(),
                counters: Counters::default(),
                timings: Timings::default(),
                nested: Duration::ZERO,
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
                eprintln!(
                    "ebe: a request failed with an internal error; what it computed is forgotten"
                );
                state
            }
        }
    }

    pub fn counters(&self) -> Counters {
        self.lock().counters
    }

    /// Where the time went since the counters were last reset.
    pub fn timings(&self) -> Timings {
        self.lock().timings.clone()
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

    /// Replace the contents of a file with an unsaved editor buffer. Not those of a file of
    /// the core library, which is the compiler's own: the copy an editor opens by going to a
    /// definition is there to be read, and a keystroke in it would otherwise change what
    /// every file of the project is checked against for as long as the buffer is open.
    pub fn set_overlay(&self, abs: &Path, text: String) {
        if let Some(logical) = self.logical(abs).filter(|logical| !logical.starts_with("core/")) {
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
        let mut ws_changed = false;
        if ws.is_stale() {
            ws = Arc::new(ws.reload(&self.root));
            *self.workspace.write().unwrap_or_else(|e| e.into_inner()) = ws.clone();
            ws_changed = true;
            st.disk_packages_stale = true;
        }
        let settle = || self.writer.settle();
        let write_files = |records, next_id| self.writer.write_files(&self.cache, records, next_id);
        let scan =
            workspace::scan(&self.root, &ws, &self.cache, &settle, &write_files, st, self.scope);
        if scan.structure_changed {
            st.disk_packages_stale = true;
        }
        st.disk_packages_dirty.extend(scan.changed_files);
        let inc_changed = self.includes.rescan();
        let changed = scan.changed || ws_changed || inc_changed;
        if changed {
            st.disk_revision += 1;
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
    pub fn with_editor<T>(
        &self,
        buffers: &EditorBuffers,
        query: impl FnOnce(&mut Session<'_>) -> T,
    ) -> T {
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
            engine: self,
            st,
            ws,
            view,
            buffers,
            persist: true,
            packages: None,
            speculative: None,
            progress: None,
            summaries: Default::default(),
            changes: Default::default(),
            dead: None,
            required_core: BTreeSet::new(),
            all_core_required: false,
        };
        // Results are persisted only when they describe what is on disk.
        session.persist = match buffers {
            Some(buffers) => buffers.iter().all(|(path, text)| {
                session.logical(path).is_some_and(|logical| session.matches_disk(&logical, text))
            }),
            None => {
                view == View::Disk
                    || session
                        .st
                        .overlays
                        .iter()
                        .all(|(logical, text)| session.matches_disk(logical, text))
            }
        };
        session
    }

    /// Diagnostics for every file in the workspace, and for the manifests.
    pub fn diagnostics(&self, view: View) -> BTreeMap<PathBuf, Vec<FileDiagnostic>> {
        self.diagnostics_reporting(view, &Progress::new())
    }

    /// `diagnostics`, saying in `progress` how far the checking is.
    pub fn diagnostics_reporting(
        &self,
        view: View,
        progress: &Progress,
    ) -> BTreeMap<PathBuf, Vec<FileDiagnostic>> {
        let mut s = self.session(view);
        s.progress = Some(progress.clone());
        progress.begin(progress::Stage::Check, 0);
        let out = s.diagnostics();
        s.flush();
        out
    }

    /// Absolute paths of the workspace's own source files, `src/` and its examples (not the
    /// core library's, nor its dependencies').
    pub fn source_files(&self) -> Vec<PathBuf> {
        let st = self.lock();
        st.files
            .iter()
            .filter(|(logical, _)| logical.starts_with("src/") || logical.starts_with("examples/"))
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
    summaries: dangling::Solved<ebe_mir::borrows::Summary>,
    changes: dangling::Solved<ebe_mir::stale::Summary>,
    /// What nothing in the project uses, once it has been asked for.
    dead: Option<Arc<dead::Findings>>,
    /// The `core/*` packages this request needs beside those the program imports, such as
    /// `core/hot`. The daemon must not keep them for the next request: code that names one
    /// without importing it would be accepted.
    required_core: BTreeSet<String>,
    /// Whether this request needs every `core/*` package, as `ebe doc --core` does.
    all_core_required: bool,
    /// Where a build says how far it is. An editor's session has none.
    pub(crate) progress: Option<Progress>,
}

pub fn package_of(logical: &str) -> String {
    let dir = match logical.rfind('/') {
        Some(i) => &logical[..i],
        None => "",
    };
    if dir == "src" {
        return String::new();
    }
    // an example of a single file is a package of its own: `examples/blink.ebe` is
    // `examples/blink`
    if dir == ebe_sema::scope::EXAMPLES {
        let stem =
            logical[dir.len() + 1..].strip_suffix(".ebe").unwrap_or(&logical[dir.len() + 1..]);
        let stem = stem.strip_suffix("_test").unwrap_or(stem);
        return format!("{dir}/{stem}");
    }
    dir.strip_prefix("src/").unwrap_or(dir).to_string()
}

/// A source file that makes an eligible directory part of its enclosing package.
pub const GROUP_FILE: &str = "mod.ebe";

/// The group directories of a workspace, as logical paths.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Groups {
    dirs: BTreeSet<String>,
}

impl Groups {
    /// Collect the markers below package roots.
    pub fn of<'a>(paths: impl IntoIterator<Item = &'a str>) -> Groups {
        let dirs = paths
            .into_iter()
            .filter_map(|path| path.rsplit_once('/'))
            .filter(|(dir, name)| *name == GROUP_FILE && can_group(dir))
            .map(|(dir, _)| dir.to_string())
            .collect();
        Groups { dirs }
    }

    pub fn is_empty(&self) -> bool {
        self.dirs.is_empty()
    }

    pub fn dirs(&self) -> impl Iterator<Item = &str> {
        self.dirs.iter().map(String::as_str)
    }

    /// The package of a file, following consecutive marked directories up to their owner.
    pub fn package_of(&self, logical: &str) -> String {
        if let Some((dir, _)) = logical.rsplit_once('/')
            && let Some(owner) = self.owner_directory(dir)
        {
            return owner.strip_prefix("src/").unwrap_or(owner).to_string();
        }
        package_of(logical)
    }

    /// The enclosing package directory, if `dir` is a group.
    pub(crate) fn owner_directory<'a>(&self, dir: &'a str) -> Option<&'a str> {
        if !self.dirs.contains(dir) {
            return None;
        }
        let mut owner = dir;
        while self.dirs.contains(owner) {
            owner = owner.rsplit_once('/')?.0;
        }
        Some(owner)
    }
}

/// Project and dependency sources keep their first-level packages in either view.
/// The standard library has a named, importable root. Each example has its own root.
fn can_group(dir: &str) -> bool {
    match dir.split_once('/') {
        Some(("core", _)) => true,
        Some((_, rest)) => rest.contains('/'),
        None => false,
    }
}

fn always_active_package(pkg: &str) -> bool {
    !ebe_sema::scope::is_core_package(pkg)
        || matches!(pkg, ebe_sema::scope::CORE | ebe_sema::scope::REFLECT)
        // The Windows runtime in `core` calls through to `core/os`.
        || (ebe_sema::target::current().is_windows() && pkg == "core/os")
}

/// Whose features a file sees: `""` for a file of the project, else the first segment of
/// its logical path (a dependency's name, or `core`).
fn file_owner(logical: &str) -> &str {
    match logical.split('/').next().unwrap_or(logical) {
        "src" => "",
        first => first,
    }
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
            // at the entry or the line it is about, when that can be told; else at the top
            let (span, message) =
                workspace::place_in_manifest(&path, &message).unwrap_or(((0, 0), message));
            out.entry(path).or_default().push(FileDiagnostic::error(span, message));
        }
        for (path, message) in &self.st.scan_errors {
            out.entry(path.clone()).or_default().push(FileDiagnostic::error((0, 0), message));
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

    /// The package a logical path belongs to, with the workspace's groups applied: a file
    /// under a directory with a `mod.ebe` belongs to the package above it.
    pub fn package_of(&self, logical: &str) -> String {
        self.st.groups.package_of(logical)
    }

    pub fn logical(&self, abs: &Path) -> Option<String> {
        self.ws.logical(&self.engine.root, abs)
    }

    /// Whether a package is in a project's import roots for this source file.
    pub fn project_can_import(&self, logical: &str, scope: &ebe_sema::scope::PackageScope) -> bool {
        if !logical.starts_with("src/") || scope.path.is_empty() {
            return false;
        }
        if scope.owner.is_empty() {
            return !self.ws.manifest.bin.values().any(|bin| bin.package_path() == scope.path);
        }
        scope.owner == ebe_sema::scope::CORE
            || self.ws.direct_deps(None).contains(&scope.owner)
            || (logical.ends_with("_test.ebe") && self.ws.dev_roots().contains(&scope.owner))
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
        let summaries = std::mem::take(&mut self.summaries);
        let dead = self.dead.take();
        let result = query(self);
        self.dead = dead;
        self.summaries = summaries;
        self.speculative = original;
        self.persist = persist;
        self.packages = packages;
        result
    }

    pub fn source(&mut self, abs: &Path) -> Option<Arc<str>> {
        let logical = self.logical(abs)?;
        self.text(&logical).map(|t| t.0)
    }

    /// Diagnostics for every file and for the manifests, with what a build could not
    /// instantiate when nothing else is wrong.
    pub fn diagnostics(&mut self) -> BTreeMap<PathBuf, Vec<FileDiagnostic>> {
        let mut out = self.checked_diagnostics();
        if !out.values().flatten().any(FileDiagnostic::is_broken) {
            let found = self.timed(|t| &mut t.mono, |s| s.instantiation_errors());
            for (logical, diagnostics) in found {
                let list = out.entry(self.absolute(&logical)).or_default();
                list.extend(diagnostics);
                list.sort_by_key(|d| (d.span, d.message.clone()));
            }
        }
        out
    }

    /// Diagnostics for every file and for the manifests, as checking each file gives them.
    pub(crate) fn checked_diagnostics(&mut self) -> BTreeMap<PathBuf, Vec<FileDiagnostic>> {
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
                Ok(text) if ebe_cache::hash(text.as_bytes()) == entry.hash => {
                    entry.text = Some(text)
                }
                result => {
                    entry.error =
                        Some(result.err().unwrap_or_else(|| {
                            "source file changed since the last scan".to_string()
                        }));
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
        decode: impl Fn(&[u8]) -> Option<T>,
        encode: impl FnOnce(&T) -> Vec<u8>,
        compute: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<Arc<T>, String> {
        if let Some(value) = self.remembered(stage, key, fp) {
            return Ok(value);
        }
        let value: Option<T> = self.timed(
            |t| &mut t.cache_read,
            |s| {
                let value = s.engine.cache.get_if(stage, key, fp, decode);
                if value.is_some() {
                    s.st.counters.disk_hits += 1;
                }
                value
            },
        );
        let value = match value {
            Some(v) => v,
            None => {
                let (v, tainted) = ice::tainted(|| match stage {
                    Stage::Syntax => self.timed(|t| &mut t.parse, compute),
                    Stage::Items => self.timed(|t| &mut t.items, compute),
                    Stage::Packages => self.timed(|t| &mut t.packages, compute),
                    Stage::Checked => self.timed(|t| &mut t.check, compute),
                    // object code is compiled outside the session; see `LinkPlan::run`
                    Stage::Objects | Stage::Instances | Stage::Links | Stage::OpenApi => {
                        compute(self)
                    }
                });
                let v = v?;
                self.count(stage);
                if self.persist && !tainted {
                    let payload = self.timed(|t| &mut t.cache_write, |_| encode(&v));
                    self.st.pending.push(Entry {
                        stage,
                        key: key.to_string(),
                        fingerprint: fp,
                        payload,
                    });
                }
                v
            }
        };
        let arc = Arc::new(value);
        self.remember(stage, key, fp, arc.clone());
        Ok(arc)
    }

    /// A stage result that is in memory already.
    fn remembered<T: Send + Sync + 'static>(
        &self,
        stage: Stage,
        key: &str,
        fp: Hash,
    ) -> Option<Arc<T>> {
        self.remembered_where(stage, key, fp, |_| true)
    }

    fn remembered_where<T: Send + Sync + 'static>(
        &self,
        stage: Stage,
        key: &str,
        fp: Hash,
        valid: impl Fn(&T) -> bool,
    ) -> Option<Arc<T>> {
        let entries = self.st.mem[stage.index()].get(key)?;
        entries
            .iter()
            .filter(|(h, _)| *h == fp)
            .find_map(|(_, value)| value.clone().downcast::<T>().ok().filter(|value| valid(value)))
    }

    /// Keep a stage result in memory, with the one it replaces: an editor goes back and
    /// forth between two versions of a file. Compiled object/instance buffers are bounded in
    /// RAM (with `redb` backing evicted entries) so long-lived daemons do not grow unbounded.
    fn remember<T: Send + Sync + 'static>(
        &mut self,
        stage: Stage,
        key: &str,
        fp: Hash,
        value: Arc<T>,
    ) {
        const MAX_MEM_OBJECTS: usize = 256;
        let stage_map = &mut self.st.mem[stage.index()];
        let entries = match stage_map.get_mut(key) {
            Some(entries) => entries,
            None => stage_map.entry(key.to_string()).or_default(),
        };
        entries.insert(0, (fp, value as MemValue));
        entries.truncate(2);
        if matches!(stage, Stage::Objects | Stage::Instances) {
            self.st.mem_tick = self.st.mem_tick.wrapping_add(1);
            let tick = self.st.mem_tick;
            self.st.mem_lru.insert((stage, key.to_string()), tick);
            if self.st.mem_lru.len() > MAX_MEM_OBJECTS {
                let overflow = self.st.mem_lru.len() - MAX_MEM_OBJECTS;
                let mut oldest: Vec<((Stage, String), u64)> =
                    self.st.mem_lru.iter().map(|(k, &t)| (k.clone(), t)).collect();
                oldest.sort_by_key(|(_, t)| *t);
                for (evict, _) in oldest.into_iter().take(overflow) {
                    self.st.mem_lru.remove(&evict);
                    // what says an object is still right stays, without its code
                    let Some(entries) = self.st.mem[evict.0.index()].get_mut(&evict.1) else {
                        continue;
                    };
                    entries.retain_mut(|(_, value)| {
                        match value.clone().downcast::<build::Object>().map(|object| object.stub())
                        {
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
            Stage::OpenApi => {}
        }
    }

    /// Take over a result that `make` produced on another thread, as `memo` would have.
    fn adopt<T: Send + Sync + 'static>(
        &mut self,
        stage: Stage,
        key: &str,
        fp: Hash,
        made: Made<T>,
    ) {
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
            *slot(&mut self.st.timings) +=
                micros(wall.mul_f64(time.as_secs_f64() / total.as_secs_f64()));
        }
        self.st.nested += wall;
    }

    /// Ensure a `core/*` package is included in the active package set of this request.
    pub fn require_core(&mut self, pkg: &str) {
        if always_active_package(pkg) {
            return;
        }
        if self.all_core_required || self.required_core.contains(pkg) {
            return;
        }
        self.required_core.insert(pkg.to_string());
        self.packages = None;
    }

    /// Ensure every optional `core/*` package is loaded (used by docs and IDE auto-import fixes).
    pub fn require_all_core(&mut self) {
        if self.all_core_required {
            return;
        }
        self.all_core_required = true;
        self.packages = None;
    }

    /// The logical path of a file that an editor asks about, with its package loaded.
    pub fn queried(&mut self, path: &Path) -> Option<String> {
        let logical = self.logical(path)?;
        self.require_package_of(&logical);
        Some(logical)
    }

    /// Ensure the package of a file that is asked about is loaded. Only a file of `core`
    /// that the program does not import needs anything.
    fn require_package_of(&mut self, logical: &str) {
        if !logical.starts_with("core/") {
            return;
        }
        let pkg = self.st.groups.package_of(logical);
        if self.packages().env.package_scope(&pkg).is_some() {
            return;
        }
        self.require_core(&pkg);
    }

    /// Bring the per-file stages up to date for every active file at once, on every core.
    ///
    /// Each file is parsed, summarised and checked on its own, and reads nothing but the
    /// file and the package scopes, so the files of a project are independent work. After
    /// this the stage functions below find every result in memory. With fewer than two files
    /// to do, they do the work themselves.
    pub(crate) fn warm(&mut self) {
        let load_all_core = self.engine.scope.is_core() || self.all_core_required;
        let initial_paths: Vec<String> = if load_all_core {
            self.paths()
        } else {
            self.st
                .files
                .keys()
                .filter(|path| {
                    let pkg = self.st.groups.package_of(path);
                    always_active_package(&pkg) || self.required_core.contains(&pkg)
                })
                .cloned()
                .collect()
        };
        self.warm_syntax(&initial_paths);
        let packages = self.packages();
        self.warm_checked(&packages.active_paths);
    }

    fn warm_syntax(&mut self, paths: &[String]) {
        struct Job {
            key: String,
            hash: Hash,
            size: u64,
            /// The text when it is in memory; read from `abs` otherwise, if it is needed.
            text: Option<Arc<str>>,
            abs: PathBuf,
            syntax: Option<Arc<ParseResult>>,
            items: bool,
            items_fp: Hash,
            features: ebe_sema::cfg::Features,
        }
        let mut jobs: Vec<Job> = Vec::new();
        for path in paths {
            let Some(hash) = self.content_hash(path) else { continue };
            let (items_fp, features) = self.items_inputs(path, hash);
            let syntax = self.remembered::<ParseResult>(Stage::Syntax, path, hash);
            let items = self.remembered::<ItemsResult>(Stage::Items, path, items_fp).is_some();
            if syntax.is_some() && items {
                continue;
            }
            let overlay = self.overlay(path);
            let Some(entry) = self.st.files.get(path) else { continue };
            let size = overlay
                .as_ref()
                .map_or_else(|| entry.stamp.map_or(0, |s| s.size), |t| t.len() as u64);
            let text = overlay.or_else(|| entry.text.clone());
            jobs.push(Job {
                key: path.clone(),
                hash,
                size,
                text,
                abs: entry.abs.clone(),
                syntax,
                items,
                items_fp,
                features,
            });
        }
        if jobs.len() < 2 {
            return;
        }
        jobs.sort_by_key(|job| std::cmp::Reverse(job.size));
        let (cache, persist) = (&self.engine.cache, self.persist);
        let progress = self.progress.as_ref();
        if let Some(progress) = progress {
            progress.begin(progress::Stage::Parse, jobs.len());
        }
        let start = Instant::now();
        let made = par::map_with(
            &jobs,
            || {
                let session = cache.read_session();
                let syntax = session.as_ref().and_then(|s| s.stage(Stage::Syntax));
                let items = session.as_ref().and_then(|s| s.stage(Stage::Items));
                (syntax, items)
            },
            |(syntax_reader, items_reader), job| {
                let (mut parsing, mut lowering) = (Spent::default(), Spent::default());
                let mut made_syntax = None;
                let syntax = job.syntax.clone().or_else(|| {
                    let made = make(
                        syntax_reader.as_ref(),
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
                    let read_start = Instant::now();
                    let stored = match items_reader.as_ref() {
                        Some(reader) => reader.get_if(&job.key, job.items_fp, decode_items),
                        None => cache.get_if(Stage::Items, &job.key, job.items_fp, decode_items),
                    };
                    lowering.read += read_start.elapsed();
                    if let Some(value) = stored {
                        Some(Made { value: Arc::new(value), from_disk: true, payload: None })
                    } else if let Some(parsed) = syntax.as_deref() {
                        let comp_start = Instant::now();
                        let ((value, bytes), tainted) =
                            ice::tainted(|| lower_items_with_bytes(parsed, &job.features));
                        lowering.compute += comp_start.elapsed();
                        let payload = (persist && !tainted).then_some(bytes);
                        Some(Made { value: Arc::new(value), from_disk: false, payload })
                    } else {
                        None
                    }
                };
                if let Some(progress) = progress {
                    progress.tick();
                }
                (made_syntax, made_items, parsing, lowering)
            },
        );
        let wall = start.elapsed();
        let mut spent = [Duration::ZERO; 4];
        for (job, (syntax, items, parsing, lowering)) in jobs.iter().zip(made) {
            if let Some(made) = syntax {
                self.adopt(Stage::Syntax, &job.key, job.hash, made);
            }
            if let Some(made) = items {
                self.adopt(Stage::Items, &job.key, job.items_fp, made);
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
        if paths.len() > 32 {
            type CheckedCandidate = (usize, FileId, Hash, Hash, Vec<Arc<CheckedRecord>>);
            let mut candidates: Vec<CheckedCandidate> = Vec::with_capacity(paths.len());
            for (idx, path) in paths.iter().enumerate() {
                let Some((id, content, fp)) = self.checked_inputs(path) else { continue };
                let records: Vec<Arc<CheckedRecord>> = self.st.mem[Stage::Checked.index()]
                    .get(path.as_str())
                    .into_iter()
                    .flatten()
                    .filter(|(h, _)| *h == fp)
                    .filter_map(|(_, value)| value.clone().downcast::<CheckedRecord>().ok())
                    .collect();
                candidates.push((idx, id, content, fp, records));
            }
            let env = &packages.env;
            let includes = &self.engine.includes;
            let val_start = Instant::now();
            let valid = par::map(&candidates, |(_, _, _, _, records)| {
                records.iter().any(|rec| {
                    rec.dependencies.matches(env) && includes.unchanged(&rec.value.includes)
                })
            });
            self.st.timings.cache_read += micros(val_start.elapsed());
            for ((idx, id, content, fp, _), ok) in candidates.into_iter().zip(valid) {
                if ok {
                    continue;
                }
                let path = &paths[idx];
                let Some(syntax) = self.remembered::<ParseResult>(Stage::Syntax, path, content)
                else {
                    continue;
                };
                jobs.push(Job { key: path.clone(), fp, id, abs: self.absolute(path), syntax });
            }
        } else {
            for path in paths {
                let Some((id, content, fp)) = self.checked_inputs(path) else { continue };
                if self.remembered_checked(path, fp, &packages.env).is_some() {
                    continue;
                }
                // without a tree there is nothing to do here; `checked` will say what is wrong
                let Some(syntax) = self.remembered::<ParseResult>(Stage::Syntax, path, content)
                else {
                    continue;
                };
                jobs.push(Job { key: path.clone(), fp, id, abs: self.absolute(path), syntax });
            }
        }
        if jobs.len() < 2 {
            return;
        }
        // the largest files first: one of them should not be what everything waits for
        jobs.sort_by_key(|job| std::cmp::Reverse(u32::from(job.syntax.parse.green.text_len())));
        let (cache, persist, env) = (&self.engine.cache, self.persist, &packages.env);
        let includes = &self.engine.includes;
        let progress = self.progress.as_ref();
        if let Some(progress) = progress {
            progress.begin(progress::Stage::Check, jobs.len());
        }
        let start = Instant::now();
        let made = par::map_with(
            &jobs,
            || cache.read_session().and_then(|s| s.stage(Stage::Checked)),
            |reader, job| {
                let file = CheckFile { key: &job.key, id: job.id, abs: &job.abs, includes };
                let made =
                    make_checked(reader.as_ref(), cache, persist, (file, job.fp), &job.syntax, env);
                if let Some(progress) = progress {
                    progress.tick();
                }
                made
            },
        );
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

    /// The fingerprint of a file's item tree, and the features it is lowered with: those of
    /// the package that owns the file, which only count when its manifest declares any.
    fn items_inputs(&self, logical: &str, content: Hash) -> (Hash, ebe_sema::cfg::Features) {
        let ws = self.engine.workspace();
        let features = ws.features_of(file_owner(logical));
        if features.declared.is_empty() {
            return (content, features.clone());
        }
        let mut fp = Fingerprint::new("items with features v1");
        fp.hash(&content).bytes(&postcard::to_stdvec(features).unwrap_or_default());
        (fp.finish(), features.clone())
    }

    /// The source inputs to checking. Environment reads are validated separately.
    fn checked_inputs(&mut self, logical: &str) -> Option<(FileId, Hash, Hash)> {
        let content = self.content_hash(logical)?;
        let (content, _) = self.items_inputs(logical, content);
        let id = self.file_id(logical)?;
        let mut fp = Fingerprint::new("checked dependencies v1");
        fp.hash(&content).bytes(&id.0.to_le_bytes());
        Some((id, content, fp.finish()))
    }

    fn remembered_checked(
        &mut self,
        key: &str,
        base: Hash,
        env: &Env,
    ) -> Option<Arc<CheckedRecord>> {
        self.timed(
            |t| &mut t.cache_read,
            |s| {
                s.remembered_where(Stage::Checked, key, base, |record: &CheckedRecord| {
                    record.dependencies.matches(env)
                        && s.engine.includes.unchanged(&record.value.includes)
                })
            },
        )
    }

    // --- stages -----------------------------------------------------------------------------

    pub fn parse(&mut self, logical: &str) -> Option<Arc<ParseResult>> {
        let hash = self.content_hash(logical)?;
        let key = logical.to_string();
        self.memo(Stage::Syntax, logical, hash, decode_syntax, encode_syntax, |s| {
            let (text, _) = s.text(&key).ok_or("file disappeared")?;
            Ok(parse_source(&key, &text))
        })
        .ok()
    }

    pub fn items(&mut self, logical: &str) -> Option<Arc<ItemsResult>> {
        let content = self.content_hash(logical)?;
        let (hash, features) = self.items_inputs(logical, content);
        if let Some(value) = self.remembered::<ItemsResult>(Stage::Items, logical, hash) {
            return Some(value);
        }
        let stored: Option<ItemsResult> = self.timed(
            |t| &mut t.cache_read,
            |s| {
                let value = s.engine.cache.get_if(Stage::Items, logical, hash, decode_items);
                if value.is_some() {
                    s.st.counters.disk_hits += 1;
                }
                value
            },
        );
        let value = match stored {
            Some(v) => v,
            None => {
                let parsed = self.parse(logical)?;
                let ((v, bytes), tainted) = ice::tainted(|| {
                    self.timed(|t| &mut t.items, |_| lower_items_with_bytes(&parsed, &features))
                });
                self.count(Stage::Items);
                if self.persist && !tainted {
                    self.st.pending.push(Entry {
                        stage: Stage::Items,
                        key: logical.to_string(),
                        fingerprint: hash,
                        payload: bytes,
                    });
                }
                v
            }
        };
        let arc = Arc::new(value);
        self.remember(Stage::Items, logical, hash, arc.clone());
        Some(arc)
    }

    fn body_inputs_unchanged(&mut self) -> bool {
        let read = self.st.disk_packages_bodies.clone();
        self.engine.includes.unchanged(&read.includes)
            && read.files.iter().all(|(logical, hash)| self.content_hash(logical) == Some(*hash))
            && self.hidden_types_unchanged()
    }

    /// Resolve every package of the workspace, dependencies first.
    pub fn packages(&mut self) -> Arc<Packages> {
        if let Some(p) = &self.packages {
            return p.clone();
        }
        // constants and the types behind `impl Trait` were worked out from function bodies
        // and included files, which the item trees say nothing of
        let same_needs = self.st.disk_packages_required.0 == self.required_core
            && self.st.disk_packages_required.1 == self.all_core_required;
        let bodies_stay =
            !self.st.disk_packages_stale && same_needs && self.body_inputs_unchanged();
        if self.persist
            && bodies_stay
            && let Some(packages) = self.st.disk_packages.clone()
        {
            if self.st.disk_packages_dirty.is_empty() {
                self.packages = Some(packages.clone());
                return packages;
            }
            let dirty = std::mem::take(&mut self.st.disk_packages_dirty);
            let mut unchanged = true;
            for path in &dirty {
                let current = self.items(path).map(|it| it.hash);
                if current.is_none() || self.st.disk_packages_items.get(path) != current.as_ref() {
                    unchanged = false;
                    break;
                }
            }
            if unchanged {
                self.packages = Some(packages.clone());
                return packages;
            }
        }
        if self.persist {
            self.st.disk_packages = None;
            self.st.disk_packages_stale = false;
            self.st.disk_packages_dirty.clear();
        }
        // Load manifest-level `[openapi]` specs as virtual packages (`src/<alias>/api.ebe`).
        let manifest_openapi: Vec<(String, PathBuf)> = self
            .ws
            .manifest
            .openapi
            .iter()
            .map(|(alias, cfg)| {
                (
                    alias.clone(),
                    openapi_provider::resolve_spec_path(
                        &self.engine.root,
                        &cfg.path.to_string_lossy(),
                        true,
                    ),
                )
            })
            .collect();
        for (alias, spec_path) in manifest_openapi {
            let logical = format!("src/{alias}/api.ebe");
            let _ = self.load_openapi_virtual(&logical, &spec_path, "Api");
        }
        let mut members: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for path in self.paths() {
            members.entry(self.st.groups.package_of(&path)).or_default().push(path);
        }
        let mut names: BTreeSet<String> = members.keys().cloned().collect();
        // Which import roots each package may name: its own, `core`, and what the manifest
        // that owns it declares.
        let mut own_roots: BTreeSet<String> = members
            .iter()
            .filter(|(_, files)| files.iter().any(|f| f.starts_with("src/")))
            .map(|(pkg, _)| pkg.split('/').next().unwrap_or(pkg).to_string())
            .collect();
        let ws = self.ws.clone();
        // the name the project's own sources may give themselves (`use imgui::sys;` inside
        // imgui), unless a package of the workspace, a dependency say, has it
        let self_name_owned = Some(ws.manifest.package.name.clone())
            .filter(|n| !n.is_empty() && !names.contains(n.as_str()));
        let self_name = self_name_owned.as_deref();
        let dev_roots = ws.dev_roots();
        let mut trees: HashMap<String, Arc<ItemsResult>> = HashMap::new();
        let mut deps: HashMap<String, BTreeSet<String>> = HashMap::new();
        // what the files other than tests import, to tell a cycle that only a test makes
        let mut program_deps: HashMap<String, BTreeSet<String>> = HashMap::new();
        let mut openapi_imports: BTreeMap<(FileId, String), String> = BTreeMap::new();
        let load_all_core = self.engine.scope.is_core() || self.all_core_required;
        let mut active_pkgs: BTreeSet<String> = BTreeSet::new();
        let mut core_queue: Vec<String> = Vec::new();
        let mut any_schemas = false;
        let load_pkg = |this: &mut Self,
                        pkg: &str,
                        members: &BTreeMap<String, Vec<String>>,
                        names: &BTreeSet<String>,
                        trees: &mut HashMap<String, Arc<ItemsResult>>,
                        deps: &mut HashMap<String, BTreeSet<String>>,
                        program_deps: &mut HashMap<String, BTreeSet<String>>|
         -> (BTreeSet<String>, bool, bool) {
            let Some(files) = members.get(pkg) else {
                return (BTreeSet::new(), false, false);
            };
            let mut has_tests = false;
            let mut has_schemas = false;
            for f in files {
                if let Some(items) = this.items(f) {
                    for d in &items.tree.defs {
                        match &d.kind {
                            ebe_sema::item_tree::DefKind::Fn(fn_d) if fn_d.test.is_some() => {
                                has_tests = true
                            }
                            ebe_sema::item_tree::DefKind::SchemaNewtype(_)
                            | ebe_sema::item_tree::DefKind::Api(_)
                            | ebe_sema::item_tree::DefKind::OpenApiImport(_) => has_schemas = true,
                            ebe_sema::item_tree::DefKind::Struct(s) if s.is_schema => {
                                has_schemas = true
                            }
                            ebe_sema::item_tree::DefKind::Enum(e) if e.is_schema => {
                                has_schemas = true
                            }
                            _ => {}
                        }
                    }
                    trees.insert(f.clone(), items);
                }
            }
            let mut pkg_trees = Vec::new();
            let mut program_trees = Vec::new();
            for f in files {
                if let Some(items) = trees.get(f) {
                    pkg_trees.push(&items.tree);
                    if !workspace::is_test_file(f) {
                        program_trees.push(&items.tree);
                    }
                }
            }
            // the project's own sources may put its name before their paths, and so may its
            // examples and the dependencies that depend on it back
            let names_it =
                files.iter().any(|f| f.starts_with("src/") || f.starts_with("examples/"))
                    || ws.names_project.contains(pkg.split('/').next().unwrap_or(pkg));
            let own = names_it.then_some(self_name).flatten();
            let pkg_deps = package_deps(pkg, &pkg_trees, names, own);
            deps.insert(pkg.to_string(), pkg_deps.clone());
            program_deps.insert(pkg.to_string(), package_deps(pkg, &program_trees, names, own));
            (pkg_deps, has_tests, has_schemas)
        };
        if load_all_core {
            let snapshot: Vec<String> = names.iter().cloned().collect();
            for pkg in &snapshot {
                active_pkgs.insert(pkg.clone());
                let _ =
                    load_pkg(self, pkg, &members, &names, &mut trees, &mut deps, &mut program_deps);
            }
        } else {
            let mut any_tests = false;
            let snapshot: Vec<String> = names.iter().cloned().collect();
            for pkg in &snapshot {
                if always_active_package(pkg) || self.required_core.contains(pkg) {
                    active_pkgs.insert(pkg.clone());
                    let (pkg_deps, has_tests, has_schemas) = load_pkg(
                        self,
                        pkg,
                        &members,
                        &names,
                        &mut trees,
                        &mut deps,
                        &mut program_deps,
                    );
                    any_tests |= has_tests;
                    any_schemas |= has_schemas;
                    for d in pkg_deps {
                        if ebe_sema::scope::is_core_package(&d) && !active_pkgs.contains(&d) {
                            core_queue.push(d);
                        }
                    }
                }
            }
            if any_tests
                && names.contains(ebe_sema::scope::TESTING)
                && !active_pkgs.contains(ebe_sema::scope::TESTING)
            {
                core_queue.push(ebe_sema::scope::TESTING.to_string());
            }
            if any_schemas
                && names.contains(ebe_sema::scope::SCHEMA)
                && !active_pkgs.contains(ebe_sema::scope::SCHEMA)
            {
                core_queue.push(ebe_sema::scope::SCHEMA.to_string());
            }
            // Transitively expand any imported optional `core/*` packages in parallel waves.
            while !core_queue.is_empty() {
                let mut wave: Vec<String> = Vec::new();
                for pkg in std::mem::take(&mut core_queue) {
                    if names.contains(&pkg) && active_pkgs.insert(pkg.clone()) {
                        wave.push(pkg);
                    }
                }
                if wave.is_empty() {
                    break;
                }
                let wave_paths: Vec<String> =
                    wave.iter().filter_map(|p| members.get(p)).flatten().cloned().collect();
                self.warm_syntax(&wave_paths);
                for pkg in wave {
                    let (pkg_deps, _, _) = load_pkg(
                        self,
                        &pkg,
                        &members,
                        &names,
                        &mut trees,
                        &mut deps,
                        &mut program_deps,
                    );
                    for d in pkg_deps {
                        if ebe_sema::scope::is_core_package(&d) && !active_pkgs.contains(&d) {
                            core_queue.push(d);
                        }
                    }
                }
            }
        }
        // Discover file-level `openapi <alias> from "<path>";` imports and synthesize virtual packages.
        let mut discovered_openapi: Vec<(String, String, FileId, String, String)> = Vec::new();
        for (pkg, files) in &members {
            for f in files {
                let Some(items) = trees.get(f) else { continue };
                let Some(fid) = self.file_id(f) else { continue };
                for def in &items.tree.defs {
                    if let ebe_sema::item_tree::DefKind::OpenApiImport(decl) = &def.kind {
                        discovered_openapi.push((
                            pkg.clone(),
                            f.clone(),
                            fid,
                            def.name.clone(),
                            decl.path.clone(),
                        ));
                    }
                }
            }
        }
        if !discovered_openapi.is_empty() {
            if names.contains(ebe_sema::scope::SCHEMA)
                && !active_pkgs.contains(ebe_sema::scope::SCHEMA)
            {
                active_pkgs.insert(ebe_sema::scope::SCHEMA.to_string());
                let (sdeps, _, _) = load_pkg(
                    self,
                    ebe_sema::scope::SCHEMA,
                    &members,
                    &names,
                    &mut trees,
                    &mut deps,
                    &mut program_deps,
                );
                for d in sdeps {
                    if ebe_sema::scope::is_core_package(&d) && active_pkgs.insert(d.clone()) {
                        let _ = load_pkg(
                            self,
                            &d,
                            &members,
                            &names,
                            &mut trees,
                            &mut deps,
                            &mut program_deps,
                        );
                    }
                }
            }
            for (declaring_pkg, file_logical, fid, alias, rel_path) in discovered_openapi {
                let base_abs = self
                    .st
                    .files
                    .get(&file_logical)
                    .map(|e| e.abs.clone())
                    .unwrap_or_else(|| self.engine.root.clone());
                let spec_path = openapi_provider::resolve_spec_path(&base_abs, &rel_path, false);
                let vpkg = openapi_provider::virtual_pkg_name(&alias, &spec_path);
                let vlogical = format!("src/{vpkg}/api.ebe");
                if self.load_openapi_virtual(&vlogical, &spec_path, "Api").is_ok() {
                    openapi_imports.insert((fid, alias), vpkg.clone());
                    own_roots.insert(vpkg.clone());
                    if names.insert(vpkg.clone()) {
                        members.entry(vpkg.clone()).or_default().push(vlogical.clone());
                        active_pkgs.insert(vpkg.clone());
                        let _ = load_pkg(
                            self,
                            &vpkg,
                            &members,
                            &names,
                            &mut trees,
                            &mut deps,
                            &mut program_deps,
                        );
                    }
                    deps.entry(declaring_pkg.clone()).or_default().insert(vpkg.clone());
                    if !workspace::is_test_file(&file_logical) {
                        program_deps.entry(declaring_pkg).or_default().insert(vpkg);
                    }
                }
            }
        }
        let visibility = |pkg: &str, files: &[String]| -> (String, BTreeSet<String>) {
            let from_src = files.iter().any(|f| f.starts_with("src/"));
            let owner = package_owner(pkg, &ws, from_src);
            // an example sees the package as its users do: by its name, not its packages'
            let example = ebe_sema::scope::example_root(pkg).is_some() && !from_src;
            let mut roots: BTreeSet<String> = match owner {
                None if example => dev_roots.clone(),
                None => own_roots.clone(),
                Some(name) => BTreeSet::from([name.to_string()]),
            };
            roots.insert(ebe_sema::scope::CORE.to_string());
            if owner != Some(ebe_sema::scope::CORE) {
                roots.extend(ws.direct_deps(owner));
            }
            (owner.unwrap_or_default().to_string(), roots)
        };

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
        for pkg in &active_pkgs {
            visit(pkg, &deps, &mut state, &mut order, &mut path, &mut cycles);
        }

        let mut env = Env::new(names.clone());
        env.set_self_name(self_name_owned.clone());
        // Code sees the impls of its own project or dependency, of what that depends on,
        // and of `core`.
        let mut owners: HashMap<String, BTreeSet<String>> = HashMap::new();
        for owner in std::iter::once(None).chain(ws.deps.keys().map(|name| Some(name.as_str()))) {
            let mut seen: BTreeSet<String> = BTreeSet::new();
            let mut todo = vec![owner.unwrap_or_default().to_string()];
            while let Some(name) = todo.pop() {
                let mut deps = ws.direct_deps((!name.is_empty()).then_some(name.as_str()));
                if name.is_empty() {
                    // the project's examples and tests use its dev-dependencies
                    deps.extend(ws.dev_roots());
                } else if ws.names_project.contains(&name) {
                    deps.insert(String::new());
                }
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
        let cycle_entries: Vec<(Vec<String>, bool)> =
            cycles.iter().map(|c| (c.clone(), through_tests(c))).collect();
        let mut cycles_fp = Fingerprint::new("package cycles");
        for (cycle, through_test) in &cycle_entries {
            cycles_fp.str(&cycle.join(">")).bytes(&[u8::from(*through_test)]);
        }
        let cycles_hash = cycles_fp.finish();
        env.set_cycles(cycle_entries);
        // The packages by level: a package's dependencies are all on earlier levels (an
        // import that closes a cycle aside), so the packages of one level are built side by
        // side, each against what the earlier levels put in `env`.
        let mut level_of: HashMap<&str, usize> = HashMap::new();
        let mut levels: Vec<Vec<&String>> = Vec::new();
        for pkg in &order {
            let level = deps
                .get(pkg)
                .into_iter()
                .flatten()
                .filter_map(|d| level_of.get(d.as_str()))
                .max()
                .map_or(0, |l| l + 1);
            level_of.insert(pkg, level);
            if levels.len() <= level {
                levels.resize_with(level + 1, Vec::new);
            }
            levels[level].push(pkg);
        }
        let mut body_inputs = BodyInputs::default();
        for level in levels {
            let mut jobs: Vec<PackageJob> = Vec::new();
            for pkg in level {
                let files = &members[pkg];
                let (owner, visible_roots) = visibility(pkg, files);
                // the programs of the project, which its other packages cannot import
                let binaries: BTreeMap<String, String> = if owner.is_empty() {
                    ws.manifest
                        .bin
                        .iter()
                        .map(|(name, bin)| (bin.package_path(), name.clone()))
                        .filter(|(package, _)| !package.is_empty())
                        .collect()
                } else {
                    BTreeMap::new()
                };
                // Track only this package's own inputs in `fp`; cross-package reads
                // (including indirect types in extern signatures and package existence)
                // are validated via recorded `Dependencies`.
                let mut fp = Fingerprint::new("package dependencies v2");
                fp.str(pkg).str(&owner).hash(&cycles_hash);
                let features = ws.features_of(&owner).clone();
                fp.bytes(&postcard::to_stdvec(&features).unwrap_or_default());
                for (package, name) in &binaries {
                    fp.str(package).str(name);
                }
                fp.str(&visible_roots.iter().cloned().collect::<Vec<_>>().join(","));
                // the project's packages may name its dev-dependencies in their test files
                let pkg_dev_roots =
                    if owner.is_empty() { dev_roots.clone() } else { BTreeSet::new() };
                let names_project = !owner.is_empty() && ws.names_project.contains(&owner);
                fp.str(&pkg_dev_roots.iter().cloned().collect::<Vec<_>>().join(","))
                    .bytes(&[u8::from(names_project)]);
                let mut inputs: Vec<(FileId, Arc<ItemsResult>)> = Vec::new();
                let mut test_files: BTreeSet<FileId> = BTreeSet::new();
                let mut pkg_openapi_imports: BTreeMap<(FileId, String), String> = BTreeMap::new();
                for f in files {
                    let (Some(id), Some(items)) = (self.file_id(f), trees.get(f)) else { continue };
                    fp.str(f).bytes(&id.0.to_le_bytes()).hash(&items.hash);
                    inputs.push((id, items.clone()));
                    if workspace::is_test_file(f) {
                        test_files.insert(id);
                    }
                    for ((ofid, alias), vpkg) in &openapi_imports {
                        if *ofid == id {
                            fp.str(alias).str(vpkg);
                            pkg_openapi_imports.insert((*ofid, alias.clone()), vpkg.clone());
                        }
                    }
                }
                jobs.push(PackageJob {
                    pkg: pkg.clone(),
                    fp: fp.finish(),
                    input: Some(PackageInputOwned {
                        files: inputs,
                        owner,
                        visible_roots,
                        test_files,
                        binaries,
                        features,
                        dev_roots: pkg_dev_roots,
                        names_project,
                        openapi_imports: pkg_openapi_imports,
                    }),
                });
            }
            // what memory or the cache has already
            let mut found: Vec<Option<Arc<PackageRecord>>> = Vec::with_capacity(jobs.len());
            let mut pkg_reader: Option<StageReader> = None;
            let mut reader_tried = false;
            for job in &jobs {
                if let Some(result) = self.remembered_where(
                    Stage::Packages,
                    &job.pkg,
                    job.fp,
                    |record: &PackageRecord| record.dependencies.matches(&env),
                ) {
                    found.push(Some(result));
                    continue;
                }
                if !reader_tried {
                    reader_tried = true;
                    pkg_reader =
                        self.engine.cache.read_session().and_then(|s| s.stage(Stage::Packages));
                }
                let stored = self.timed(
                    |t| &mut t.cache_read,
                    |s| {
                        let decode = |payload: &[u8]| {
                            let (dependencies, body) =
                                postcard::take_from_bytes::<Dependencies>(payload).ok()?;
                            if !dependencies.matches(&env) {
                                return None;
                            }
                            let scope: PackageScope = postcard::from_bytes(body).ok()?;
                            Some(Tracked { dependencies, value: Arc::new(scope) })
                        };
                        let record = match pkg_reader.as_ref() {
                            Some(reader) => reader.get_if(&job.pkg, job.fp, decode)?,
                            None => {
                                s.engine.cache.get_if(Stage::Packages, &job.pkg, job.fp, decode)?
                            }
                        };
                        s.st.counters.disk_hits += 1;
                        Some(Arc::new(record))
                    },
                );
                if let Some(result) = &stored {
                    self.remember(Stage::Packages, &job.pkg, job.fp, result.clone());
                }
                found.push(stored);
            }
            drop(pkg_reader);
            // the rest, built on every core
            let missing: Vec<usize> = (0..jobs.len()).filter(|i| found[*i].is_none()).collect();
            if !missing.is_empty() {
                let env_ref = &env;
                let jobs_ref = &jobs;
                let persist = self.persist;
                let start = Instant::now();
                let built = par::map(&missing, |index| {
                    let job = &jobs_ref[*index];
                    let input = job.input(BTreeMap::new());
                    let comp_start = Instant::now();
                    let ((scope, dependencies), tainted) = ice::tainted(|| {
                        Dependencies::record(env_ref, || build_package(&input, env_ref))
                    });
                    let comp_time = comp_start.elapsed();
                    let enc_start = Instant::now();
                    let payload = (persist && !tainted)
                        .then(|| postcard::to_stdvec(&(&dependencies, &scope)).unwrap_or_default());
                    let enc_time = enc_start.elapsed();
                    (Tracked { dependencies, value: Arc::new(scope) }, payload, comp_time, enc_time)
                });
                let wall = start.elapsed();
                let (mut comp_sum, mut enc_sum) = (Duration::ZERO, Duration::ZERO);
                for (index, (record, payload, comp_time, enc_time)) in
                    missing.into_iter().zip(built)
                {
                    let job = &jobs[index];
                    comp_sum += comp_time;
                    enc_sum += enc_time;
                    self.count(Stage::Packages);
                    if let Some(payload) = payload {
                        self.st.pending.push(Entry {
                            stage: Stage::Packages,
                            key: job.pkg.clone(),
                            fingerprint: job.fp,
                            payload,
                        });
                    }
                    let result = Arc::new(record);
                    self.remember(Stage::Packages, &job.pkg, job.fp, result.clone());
                    found[index] = Some(result);
                }
                self.account(
                    wall,
                    &[(|t| &mut t.packages, comp_sum), (|t| &mut t.cache_write, enc_sum)],
                );
            }
            for result in found.into_iter().flatten() {
                env.insert(result.value.clone());
            }
            // the types behind `impl Trait` first: a constant may run a function that has one
            let mut hidden = self.work_out_hidden(&jobs, &mut env, &mut body_inputs);
            if self.work_out_constants(&jobs, &mut env, &mut body_inputs, &hidden)
                && !hidden.is_empty()
            {
                hidden = self.work_out_hidden(&jobs, &mut env, &mut body_inputs);
            }
        }
        let mut global = Fingerprint::new("global");
        let mut active_paths: Vec<String> = Vec::new();
        for pkg in &active_pkgs {
            if let Some(scope) = env.package_scope(pkg) {
                global.str(pkg).hash(&scope.interface_hash);
            }
            if let Some(files) = members.get(pkg) {
                active_paths.extend(files.iter().cloned());
            }
        }
        active_paths.sort();
        let impls_hash = env.global_impls_hash();
        let conflicts: HashMap<FileId, Vec<FileDiagnostic>> = if let Some((cached_hash, cached)) =
            &self.st.last_conflicts
            && *cached_hash == impls_hash
        {
            cached.clone()
        } else {
            let mut conflicts: HashMap<FileId, Vec<FileDiagnostic>> = HashMap::new();
            for overlap in ebe_sema::traits::overlapping_impls(&env) {
                let (Some(imp), Some(span)) = (env.impl_def(overlap.at), env.impl_span(overlap.at))
                else {
                    continue;
                };
                let name = env.trait_def(overlap.trait_id).map_or("?", |t| t.name.as_str());
                let mut message = format!(
                    "conflicting implementations of `{name}` for `{}`",
                    env.display(&imp.self_ty, &imp.generics)
                );
                let mut diagnostic = if overlap.other.file == overlap.at.file {
                    let mut d = FileDiagnostic::error(span, message);
                    if let Some(other) = env.impl_span(overlap.other) {
                        d.notes.push((other, "the other implementation".to_string()));
                    }
                    d
                } else {
                    let other = self.logical_of(overlap.other.file).unwrap_or_default();
                    message.push_str(&format!(": the other one is in `{other}`"));
                    FileDiagnostic::error(span, message)
                };
                diagnostic.notes.dedup();
                conflicts.entry(overlap.at.file).or_default().push(diagnostic);
            }
            if self.persist {
                self.st.last_conflicts = Some((impls_hash, conflicts.clone()));
            }
            conflicts
        };
        // Two functions exported for C under one name, wherever they are: the linker would
        // have one symbol for both. The packages of two different programs of the project
        // (`[bin]`, the examples) are never linked together, so they may share a name.
        let mut conflicts = conflicts;
        let programs: Vec<String> = {
            let (declared, _) = self.ws.manifest.declared_binaries();
            declared
                .into_iter()
                .filter(|b| !b.package.is_empty())
                .map(|b| format!("src/{}/", b.package))
                .collect()
        };
        let program_of = |logical: &str| -> Option<String> {
            if let Some(rest) = logical.strip_prefix("examples/") {
                let name = rest.split('/').next().unwrap_or(rest);
                return Some(format!("examples/{}", name.strip_suffix(".ebe").unwrap_or(name)));
            }
            programs.iter().find(|prefix| logical.starts_with(prefix.as_str())).cloned()
        };
        let mut exported: BTreeMap<&str, Vec<(String, Span, FileId)>> = BTreeMap::new();
        for scope in env.scopes() {
            for sig in scope.fns.values() {
                let Some(export) = &sig.export else { continue };
                let Some(logical) = self
                    .logical_of(sig.id.file)
                    .filter(|path| active_paths.binary_search(path).is_ok())
                else {
                    continue;
                };
                let span = scope.def_info.get(&sig.id).map_or((0, 0), |d| d.name_span);
                exported.entry(export.as_str()).or_default().push((logical, span, sig.id.file));
            }
        }
        for (name, mut places) in exported {
            if places.len() < 2 {
                continue;
            }
            places.sort();
            for (index, (path, span, file)) in places.iter().enumerate().skip(1) {
                let program = program_of(path);
                // the first export before this one that a link can meet it in
                let Some((other_path, other_span, _)) =
                    places[..index].iter().find(|(other, _, _)| {
                        let theirs = program_of(other);
                        program.is_none() || theirs.is_none() || program == theirs
                    })
                else {
                    continue;
                };
                let diagnostic = if path == other_path {
                    let mut d = FileDiagnostic::error(*span, format!("`{name}` is exported twice"));
                    d.notes.push((*other_span, "the other export of the name".to_string()));
                    d
                } else {
                    let message = format!(
                        "`{name}` is exported twice: the other export is in `{other_path}`"
                    );
                    FileDiagnostic::error(*span, message)
                };
                conflicts.entry(*file).or_default().push(diagnostic);
            }
        }
        let packages = Arc::new(Packages {
            env: Arc::new(env),
            global: global.finish(),
            conflicts,
            active_paths,
        });
        if self.persist {
            self.st.disk_packages = Some(packages.clone());
            self.st.disk_packages_required = (self.required_core.clone(), self.all_core_required);
            self.st.disk_packages_bodies = body_inputs;
            self.st.disk_packages_items = trees.into_iter().map(|(k, v)| (k, v.hash)).collect();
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
                let file =
                    CheckFile { key: logical, id, abs: &abs, includes: &self.engine.includes };
                let (made, spent, lowering) = make_checked(
                    None,
                    &self.engine.cache,
                    self.persist,
                    (file, base),
                    &syntax,
                    &packages.env,
                );
                self.account_checked(start.elapsed(), spent, lowering);
                let made = made?;
                let record = made.value.clone();
                self.adopt(Stage::Checked, logical, base, made);
                record
            }
        };
        Some((record.value.clone(), record.checked_fingerprint(&base)))
    }

    /// Lazily compute IDE reference and expression-type tables for one file, cached in memory
    /// while the file and its semantic dependencies match.
    pub fn ide_info(&mut self, logical: &str) -> Option<Arc<IdeInfo>> {
        self.require_package_of(logical);
        let packages = self.packages();
        let (id, _, base) = self.checked_inputs(logical)?;
        if let Some(entries) = self.st.ide_cache.get(logical)
            && let Some(record) = entries
                .iter()
                .filter(|(h, _)| *h == base)
                .find_map(|(_, r)| r.dependencies.matches(&packages.env).then_some(r))
        {
            return Some(record.value.clone());
        }
        let syntax = self.parse(logical)?;
        let abs = self.absolute(logical);
        let includes = &self.engine.includes;
        let tree = syntax.parse.tree();
        let env = &packages.env;
        let (info, dependencies) = Dependencies::record(env, || {
            let reader = |written: &str| includes.read(&abs, written).1;
            let check = ebe_sema::check_file_for_ide(id, &tree, env, &reader);
            let mut refs = check.refs;
            refs.extend(ebe_sema::ide::static_refs(id, &tree, env));
            refs.sort_by_key(|r| r.span);
            Arc::new(IdeInfo { refs, types: check.types, local_types: check.local_types })
        });
        let record = Arc::new(Tracked { dependencies, value: info.clone() });
        let entries = self.st.ide_cache.entry(logical.to_string()).or_default();
        entries.insert(0, (base, record));
        entries.truncate(2);
        Some(info)
    }

    /// All diagnostics of one file: syntax, declarations and bodies.
    pub fn file_diagnostics(&mut self, logical: &str) -> Vec<FileDiagnostic> {
        self.require_package_of(logical);
        let mut out: Vec<FileDiagnostic> = Vec::new();
        // The functions that did not parse, each from its first syntax error to its end: what
        // the checker says of that part follows from the syntax error, and would bury it.
        // What it says of the code before the error stands, except in the same arm of a
        // `match`; and a `match` with an arm that did not parse is not told which values it
        // leaves out.
        let mut unparsed: Vec<Span> = Vec::new();
        let mut matches: Vec<Span> = Vec::new();
        // the messages that would only follow from a construct that Ebe does not have, and
        // where they would
        let mut hidden: Vec<(Span, String)> = Vec::new();
        let mut syntax_errors = 0;
        if let Some(parsed) = self.parse(logical) {
            for e in &parsed.parse.errors {
                out.push(syntax_diagnostic(e));
                if let Some(foreign) = &e.foreign {
                    hidden.extend(foreign.hides.iter().map(|m| ((0, u32::MAX), m.clone())));
                    if !foreign.local.is_empty() {
                        let item = item_around(&parsed.parse, e.range.start());
                        hidden.extend(foreign.local.iter().map(|m| (item, m.clone())));
                    }
                }
            }
            syntax_errors = out.len();
            if !parsed.failed && !parsed.parse.errors.is_empty() {
                let root = parsed.parse.syntax();
                // where the parser read such a construct as what was meant, all of the function
                // can be checked
                for e in parsed
                    .parse
                    .errors
                    .iter()
                    .filter(|e| e.foreign.as_ref().is_none_or(|f| f.partial))
                {
                    let token = root.token_at_offset(e.range.start());
                    let Some(token) = token.clone().right_biased().or_else(|| token.left_biased())
                    else {
                        continue;
                    };
                    let function =
                        token.parent_ancestors().find(|n| n.kind() == ebe_syntax::SyntaxKind::FN);
                    if let Some(function) = function {
                        let end = function.text_range().end();
                        unparsed.push((e.range.start().into(), end.into()));
                        let inner = token
                            .parent_ancestors()
                            .take_while(|n| n.kind() != ebe_syntax::SyntaxKind::FN);
                        let inner =
                            inner.filter(|n| n.kind() == ebe_syntax::SyntaxKind::MATCH_EXPR);
                        matches.extend(
                            inner.map(|n| {
                                (n.text_range().start().into(), n.text_range().end().into())
                            }),
                        );
                        let arm = token
                            .parent_ancestors()
                            .find(|n| n.kind() == ebe_syntax::SyntaxKind::MATCH_ARM);
                        if let Some(arm) = arm
                            .filter(|arm| arm.text_range().start() >= function.text_range().start())
                        {
                            unparsed.push((arm.text_range().start().into(), end.into()));
                        }
                    }
                }
            }
        }
        let packages = self.packages();
        // the `use`s that failed, whose own diagnostics stay
        let mut imports: Vec<Span> = Vec::new();
        if let Some(id) = self.file_id(logical)
            && let Some(scope) = packages.env.scope_of(id)
        {
            out.extend(
                scope.diagnostics.iter().filter(|(f, _)| *f == id).map(|(_, d)| d.clone().into()),
            );
            for (_, name, span) in scope.failed_imports.iter().filter(|(f, ..)| *f == id) {
                imports.push(*span);
                hidden.extend(missing_name(name).into_iter().map(|m| ((0, u32::MAX), m)));
            }
        }
        if let Some(id) = self.file_id(logical)
            && let Some(conflicts) = packages.conflicts.get(&id)
        {
            out.extend(conflicts.iter().cloned());
        }
        if let Some((checked, _)) = self.checked(logical) {
            let inside = |d: &FileDiagnostic| {
                unparsed.iter().any(|(start, end)| *start <= d.span.0 && d.span.0 < *end)
                    || (d.message.starts_with("non-exhaustive patterns")
                        && matches.iter().any(|(start, end)| *start <= d.span.0 && d.span.0 < *end))
            };
            out.extend(checked.diagnostics.iter().cloned().map(Into::into).filter(|d| !inside(d)));
            for d in self.dangling_across_calls(logical, &checked).iter() {
                let d = FileDiagnostic::from(d.clone());
                if !inside(&d)
                    && !out.iter().any(|seen| seen.span == d.span && seen.message == d.message)
                {
                    out.push(d);
                }
            }
        }
        if self.overlay(logical).is_none()
            && let Some(error) = self.st.files.get(logical).and_then(|file| file.error.as_ref())
        {
            out.push(FileDiagnostic::error((0, 0), error));
        }
        if logical.starts_with("src/") {
            out.extend(
                self.dead_code().get(logical).into_iter().flatten().cloned().map(Into::into),
            );
        }
        if !hidden.is_empty() {
            let mut seen = 0;
            out.retain(|d| {
                seen += 1;
                let of_an_import = |(start, end): &Span| *start <= d.span.0 && d.span.1 <= *end;
                seen <= syntax_errors
                    || imports.iter().any(of_an_import)
                    || !hidden.iter().any(|((start, end), message)| {
                        *start <= d.span.0 && d.span.0 < *end && d.message.contains(message)
                    })
            });
        }
        // `#[allow]` is read from the file as it is now, after what was checked comes out of
        // the cache: the levels of warnings are no part of any cached result
        let mut allows = Vec::new();
        if self.text(logical).is_some_and(|(text, _)| text.contains("allow"))
            && let Some(parsed) = self.parse(logical)
        {
            allows = lints::allows(&parsed.parse.syntax(), &mut out);
        }
        // Warnings are advice to whoever owns the code: none for the core library or for
        // dependencies.
        if logical.starts_with("src/") {
            lints::apply(&mut out, &allows, &self.ws.manifest.lints);
        } else {
            out.retain(|d| d.severity == Severity::Error);
        }
        out.sort_by_key(|d| (d.span, d.message.clone()));
        out.dedup();
        out
    }

    pub(crate) fn all_diagnostics(&mut self) -> BTreeMap<String, Vec<FileDiagnostic>> {
        self.warm();
        let packages = self.packages();
        let mut out = BTreeMap::new();
        for path in &packages.active_paths {
            out.insert(path.clone(), self.file_diagnostics(path));
        }
        out
    }

    /// Synthesize and register an in-memory Ebe file from an external OpenAPI 3.1 spec.
    fn load_openapi_virtual(
        &mut self,
        logical: &str,
        spec_path: &Path,
        api_name: &str,
    ) -> Result<FileId, String> {
        // Track the spec file in `engine.includes` so the daemon's watcher invalidates on edit.
        let _ = self.engine.includes.read(spec_path, &spec_path.to_string_lossy());
        let loaded = openapi_provider::load_spec(&self.engine.cache, spec_path, api_name)?;
        if let Some(entry) = loaded.pending_entry
            && self.persist
        {
            self.st.pending.push(entry);
        }
        let text: Arc<str> = Arc::from(loaded.synthesized.source);
        let hash = ebe_cache::hash(text.as_bytes());
        let stamp = workspace::file_stamp(spec_path).ok();
        let id = if let Some(existing) = self.st.files.get(logical) {
            existing.id
        } else {
            let taken: std::collections::HashSet<u32> =
                self.st.files.values().map(|e| e.id.0).collect();
            FileId(workspace::stable_file_id(logical, |candidate| taken.contains(&candidate)))
        };
        self.st.files.insert(
            logical.to_string(),
            FileEntry {
                id,
                abs: spec_path.to_path_buf(),
                stamp,
                error: None,
                hash,
                text: Some(text),
            },
        );
        self.st.openapi_origins.insert(
            id,
            openapi_provider::OpenApiOrigin {
                spec_path: spec_path.to_path_buf(),
                source_map: loaded.synthesized.source_map,
            },
        );
        Ok(id)
    }

    /// Map a synthesized OpenAPI file + byte offset back to `(spec_path, spec_span)` for LSP go-to-def.
    pub fn openapi_origin(&self, file: FileId, offset: u32) -> Option<(PathBuf, Span)> {
        let origin = self.st.openapi_origins.get(&file)?;
        let span = origin.source_map.lookup(offset).unwrap_or((0, 0));
        Some((origin.spec_path.clone(), span))
    }

    /// Export a resolved `api` contract from the workspace as OpenAPI 3.1.0 JSON or YAML.
    pub fn emit_openapi(&mut self, api_name: Option<&str>, yaml: bool) -> Result<String, String> {
        let packages = self.packages();
        let env = &packages.env;
        let apis = env.all_apis();
        let chosen = match api_name {
            Some(wanted) => apis
                .into_iter()
                .find(|a| {
                    a.name == wanted
                        || format!("{}::{}", a.package.replace('/', "::"), a.name) == wanted
                })
                .ok_or_else(|| format!("no `api` contract named `{wanted}` found in workspace"))?,
            None => match apis.as_slice() {
                [] => return Err("no `api` contract declarations found in workspace".to_string()),
                [only] => *only,
                many => {
                    let names: Vec<&str> = many.iter().map(|a| a.name.as_str()).collect();
                    return Err(format!(
                        "multiple `api` contracts found ({}); specify one by name",
                        names.join(", ")
                    ));
                }
            },
        };
        let doc = ebe_sema::schema_check::export_api_doc(env, chosen.id)
            .ok_or_else(|| format!("failed to export OpenAPI document for `{}`", chosen.name))?;
        Ok(if yaml { ebe_openapi::emit_yaml(&doc) } else { ebe_openapi::emit_json(&doc) })
    }

    /// Compare an existing OpenAPI spec file against either another spec file or an Ebe `api` contract.
    pub fn diff_openapi(
        &mut self,
        old_spec: &Path,
        new_target: &str,
    ) -> Result<ebe_openapi::DiffReport, String> {
        let old_src = std::fs::read_to_string(old_spec)
            .map_err(|e| format!("could not read `{}`: {e}", old_spec.display()))?;
        let old_doc = ebe_openapi::parse_openapi(&old_src)
            .map_err(|e| format!("invalid OpenAPI spec `{}`: {}", old_spec.display(), e.message))?
            .doc;

        let new_path = Path::new(new_target);
        let new_doc = if new_path.exists() && new_path.is_file() {
            let src = std::fs::read_to_string(new_path)
                .map_err(|e| format!("could not read `{}`: {e}", new_path.display()))?;
            ebe_openapi::parse_openapi(&src)
                .map_err(|e| {
                    format!("invalid OpenAPI spec `{}`: {}", new_path.display(), e.message)
                })?
                .doc
        } else {
            let packages = self.packages();
            let env = &packages.env;
            let chosen =
                env.all_apis().into_iter().find(|a| a.name == new_target).ok_or_else(|| {
                    format!("neither a file nor an `api` named `{new_target}` was found")
                })?;
            ebe_sema::schema_check::export_api_doc(env, chosen.id)
                .ok_or_else(|| format!("failed to export OpenAPI document for `{new_target}`"))?
        };
        Ok(ebe_openapi::diff_docs(&old_doc, &new_doc))
    }
}
