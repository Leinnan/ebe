//! Pure serialisable data model for `ebe inspect`: semantic code graphs, architectural
//! boundary violations, structured control/error/ownership flows, program slices, semantic
//! diffs, coverage overlays, and runtime call traces.
//!
//! Shared between `ebe-engine`, `ebe-daemon`, `ebe-inspect`, and the `ebe` CLI without
//! pulling compiler internals into renderers or exporters.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub mod layout;
pub use layout::{LayoutQuery, LayoutSort, TypeLayout};

/// Which packages `ebe inspect` includes in its graph.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InspectScope {
    /// Only the project's own packages (`src/`).
    #[default]
    Project,
    /// The project and its declared dependencies (excluding `core/`).
    WithDependencies,
    /// Everything: the project, its dependencies, and `core/`.
    All,
}

impl InspectScope {
    /// Whether a logical file path belongs to this scope.
    pub fn wants(self, file: &str) -> bool {
        if file.starts_with("examples/") {
            return false;
        }
        match self {
            InspectScope::Project => file.starts_with("src/"),
            InspectScope::WithDependencies => !file.starts_with("core/"),
            InspectScope::All => true,
        }
    }
}

/// Complete compiler-backed semantic graph of a workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceGraph {
    pub name: String,
    pub revision: u64,
    #[serde(default)]
    pub analysis: AnalysisStatus,
    pub packages: Vec<PackageNode>,
    pub files: Vec<FileNode>,
    pub symbols: Vec<SymbolNode>,
    pub package_edges: Vec<PackageEdge>,
    pub call_edges: Vec<CallEdge>,
    pub type_edges: Vec<TypeEdge>,
    pub metrics: WorkspaceMetrics,
    pub violations: Vec<RuleViolation>,
    /// The programs the manifest declares: the root package's `main`, each `[bin.<name>]`
    /// package's `main`, and `#[export]` functions. The `primary` one is where a viewer starts.
    #[serde(default)]
    pub entry_points: Vec<EntryPoint>,
    /// Optional symbol occurrences populated for SCIP export.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub occurrences: Vec<SymbolOccurrence>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalysisStatus {
    pub scope: InspectScope,
    pub complete: bool,
    pub active_rules: Vec<String>,
    pub diagnostics: Vec<AnalysisDiagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryPoint {
    pub symbol_id: String,
    #[serde(flatten)]
    pub kind: EntryKind,
    /// The program a plain `ebe run` starts: the root package's `main` when it has one.
    pub primary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EntryKind {
    /// The root package's `fn main`.
    Main,
    /// The `fn main` of a `[bin.<name>]` package.
    Bin { name: String },
    /// An `#[export]` function of the root package.
    Export,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalysisDiagnostic {
    pub file: String,
    pub line: u32,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageNode {
    /// Package path (`""` for root, `"inventory/store"`, `"core"`, etc.).
    pub path: String,
    /// Owning library (`""` for the project, `"core"`, or dependency name).
    pub owner: String,
    pub files: usize,
    pub symbols: usize,
    pub lines: usize,
    pub total_complexity: usize,
    pub max_complexity: usize,
    pub fan_in: usize,
    pub fan_out: usize,
    /// Topological layer depth (0 = leaf with no outgoing package deps).
    pub layer: usize,
    pub in_cycle: bool,
    pub has_unchecked: bool,
    pub doc: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileNode {
    /// Logical path (`src/main.ebe`, `core/vec.ebe`, etc.).
    pub path: String,
    pub package: String,
    pub lines: usize,
    pub symbols: usize,
    pub is_test: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SymbolKind {
    Fn,
    Method,
    ExternFn,
    Struct,
    Enum,
    Trait,
    Const,
    Static,
    TypeAlias,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolNode {
    /// Position-independent stable semantic key (`pkg::Type::method#0`).
    pub id: String,
    pub name: String,
    pub qualified: String,
    pub kind: SymbolKind,
    pub package: String,
    pub file: String,
    pub start_line: u32,
    pub end_line: u32,
    pub span: (u32, u32),
    pub is_pub: bool,
    pub signature: String,
    pub doc: Option<String>,
    /// Type/item metadata badges.
    pub is_generic: bool,
    pub is_copy: bool,
    pub needs_drop: bool,
    pub is_reflect: bool,
    pub has_unchecked: bool,
    #[serde(default)]
    pub unchecked_declaration: bool,
    #[serde(default)]
    pub unchecked_blocks: usize,
    pub returns_result: bool,
    pub is_test: bool,
    pub is_entry: bool,
    /// Structural metrics.
    pub lines: usize,
    pub blocks: usize,
    pub cyclomatic: usize,
    pub fan_in: usize,
    pub fan_out: usize,
    /// Position-free Blake3 hex digest of MIR body (for semantic diffing).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mir_hash: Option<String>,
    #[serde(default)]
    pub identifier_span: (u32, u32),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageEdge {
    pub from: String,
    pub to: String,
    pub import_count: usize,
    pub call_count: usize,
    pub in_cycle: bool,
    pub violates_rule: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallKind {
    Direct,
    /// A call of a trait's method for a type parameter: the edge ends at the method the
    /// trait declares, and [CallKind::TraitImpl] edges lead on to the impls.
    TraitDispatch,
    /// A call through a value: a closure or a function pointer. It ends at `<indirect>`;
    /// what it runs is not known.
    ClosureOrDyn,
    ExternC,
    DerivedGlue,
    /// A call of a method of a `dyn` value: the edge ends at the method the trait declares,
    /// as a [CallKind::TraitDispatch] edge does.
    DynDispatch,
    /// Not a call site: from the method a trait declares to the method of an impl of the
    /// trait, which a call of the trait's method for a type parameter or a `dyn` value may
    /// run. `file` and `line` are the impl's method.
    TraitImpl,
    /// Not written as a call: the destructor (`impl Drop`) of a value the function drops,
    /// when the value goes out of scope or is assigned over, or of a value inside it (a
    /// field, an element of a `Vec`). Only destructors of the graph's scope have such edges,
    /// and the drop of a value whose type is a type parameter or a `dyn` type has none.
    ImplicitDrop,
    /// Not a call: the function is used as a value (passed, stored, returned), so that a
    /// call through a function pointer or a closure elsewhere may run it.
    FnValue,
    /// A use of a `static`: the edge ends at the static, whose value its initializer makes
    /// the first time the static is used. The calls of the initializer are edges from the
    /// static.
    StaticUse,
}

impl CallKind {
    /// Whether the edge leads to a symbol that the function runs or may cause to run, so
    /// that `callers`, `callees`, `path` and the blast radius of a diff follow it.
    pub fn followed(self) -> bool {
        matches!(
            self,
            CallKind::Direct
                | CallKind::TraitDispatch
                | CallKind::DynDispatch
                | CallKind::TraitImpl
                | CallKind::ExternC
                | CallKind::ImplicitDrop
                | CallKind::FnValue
                | CallKind::StaticUse
        )
    }

    /// Whether the edge is a call written at its place: not a drop, not a use of a function
    /// as a value or of a static, and not the link from a trait's method to an impl.
    pub fn written_call(self) -> bool {
        !matches!(
            self,
            CallKind::TraitImpl | CallKind::ImplicitDrop | CallKind::FnValue | CallKind::StaticUse
        )
    }

    /// Whether which code runs is decided by a type that the call site does not name: the
    /// callee is one of the candidates, not a certainty.
    pub fn dispatched(self) -> bool {
        matches!(self, CallKind::TraitDispatch | CallKind::DynDispatch | CallKind::TraitImpl)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallEdge {
    pub from: String,
    pub to: String,
    pub kind: CallKind,
    pub file: String,
    pub line: u32,
    #[serde(default)]
    pub span: (u32, u32),
    /// How many loops of the calling function the call site is inside (`for` bodies,
    /// `while` conditions and bodies, `loop` bodies).
    #[serde(default)]
    pub loop_depth: u8,
    /// The call site is in an `if` branch or a `match` arm, so it may not run.
    #[serde(default)]
    pub conditional: bool,
    /// The call site is in a closure written in the calling function.
    #[serde(default)]
    pub in_closure: bool,
}

/// The calls of one function in source order, nested in the loops, branches and closures
/// they are written in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallOutline {
    pub symbol_id: String,
    pub qualified: String,
    pub file: String,
    pub start_line: u32,
    pub end_line: u32,
    pub nodes: Vec<OutlineNode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutlineNode {
    pub line: u32,
    pub span: (u32, u32),
    #[serde(flatten)]
    pub kind: OutlineKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<OutlineNode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OutlineKind {
    /// A call site. `target` is a symbol id, or `<indirect>` / `glue::…` for calls with no
    /// symbol; `in_scope` says whether the graph of the requested scope has the target.
    Call {
        target: String,
        target_qualified: String,
        call_kind: CallKind,
        in_scope: bool,
    },
    Loop {
        loop_kind: LoopKind,
        header: String,
    },
    If {
        cond: String,
    },
    Else,
    Match {
        scrutinee: String,
    },
    MatchArm {
        pattern: String,
    },
    Closure {
        params: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopKind {
    For,
    While,
    Loop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TypeEdgeKind {
    FieldContains,
    VariantContains,
    TraitImpl,
    ParamRef,
    ReturnRef,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeEdge {
    pub from: String,
    pub to: String,
    pub kind: TypeEdgeKind,
    pub label: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceMetrics {
    pub package_count: usize,
    pub file_count: usize,
    pub symbol_count: usize,
    pub function_count: usize,
    pub total_lines: usize,
    pub cycle_count: usize,
    pub unchecked_functions: usize,
    pub hotspots: Vec<HotspotEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotspotEntry {
    pub symbol_id: String,
    pub qualified: String,
    pub file: String,
    pub start_line: u32,
    pub lines: usize,
    pub cyclomatic: usize,
    pub fan_in: usize,
    pub fan_out: usize,
    pub score: usize,
}

impl HotspotEntry {
    /// What hotspots are ranked by: `cyclomatic × (fan_in + 1) + lines / 4`. A function that
    /// is hard to follow counts once for itself and once for each function that depends on
    /// it, and long functions come before short ones of the same weight.
    pub fn score_of(cyclomatic: usize, fan_in: usize, lines: usize) -> usize {
        cyclomatic.saturating_mul(fan_in + 1) + lines / 4
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleViolation {
    pub rule: String,
    pub message: String,
    pub from: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolOccurrence {
    pub file: String,
    pub symbol_id: String,
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    pub end_col: u32,
    pub is_definition: bool,
}

// --- Phase 2: Semantic Diff & Blast Radius --------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Removed,
    SignatureChanged,
    BehaviorChanged,
    CosmeticOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolChange {
    pub id: String,
    pub qualified: String,
    pub kind: SymbolKind,
    pub package: String,
    pub file: String,
    pub line: u32,
    pub change: ChangeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_signature: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_signature: Option<String>,
    pub added_calls: Vec<String>,
    pub removed_calls: Vec<String>,
    pub added_unchecked: bool,
    pub complexity_delta: i32,
    /// Where the symbol is written at the base revision; `None` for an added symbol.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<SourceRange>,
    /// Where the symbol is written in the working tree; `None` for a removed symbol.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<SourceRange>,
}

/// The lines of a file that a symbol's declaration takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRange {
    pub file: String,
    pub start_line: u32,
    pub end_line: u32,
}

impl SourceRange {
    pub fn of(symbol: &SymbolNode) -> Self {
        SourceRange {
            file: symbol.file.clone(),
            start_line: symbol.start_line,
            end_line: symbol.end_line,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlastRadiusItem {
    pub symbol_id: String,
    pub qualified: String,
    pub package: String,
    pub file: String,
    pub line: u32,
    pub distance: usize,
    pub via: Vec<String>,
    #[serde(default)]
    pub via_revision: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewCluster {
    /// The cluster's packages and the changed symbol most functions depend on, as
    /// `shapes: Square::area and 3 more`. No two clusters of a diff share a title.
    pub title: String,
    pub packages: Vec<String>,
    pub symbols: Vec<String>,
    pub blast_radius_count: usize,
    /// What clusters are ordered by, the highest first: 1 for each changed symbol, 5 for
    /// each changed signature, 10 for each symbol that adds `unchecked` code, 15 for each
    /// new rule violation and 2 for each unchanged function that reaches the cluster.
    pub priority: usize,
    /// The parts of `priority` that are not zero, in words: `2 signatures changed`.
    #[serde(default)]
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticDiff {
    pub base_ref: String,
    pub head_ref: String,
    #[serde(default)]
    pub base_commit: Option<String>,
    #[serde(default)]
    pub head_revision: u64,
    #[serde(default)]
    pub scope: InspectScope,
    #[serde(default)]
    pub unresolved_calls: usize,
    pub symbol_changes: Vec<SymbolChange>,
    pub new_package_edges: Vec<PackageEdge>,
    pub removed_package_edges: Vec<PackageEdge>,
    pub new_call_edges: Vec<CallEdge>,
    pub removed_call_edges: Vec<CallEdge>,
    pub blast_radius: Vec<BlastRadiusItem>,
    pub new_violations: Vec<RuleViolation>,
    pub review_clusters: Vec<ReviewCluster>,
    pub cosmetic_collapsed: usize,
}

// --- Phase 3: Control, Error & Ownership Flow + Slicing -------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSpan {
    pub file: String,
    pub start_byte: u32,
    pub end_byte: u32,
    pub start_line: u32,
    pub end_line: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CfgEdgeKind {
    Fallthrough,
    BranchTrue,
    BranchFalse,
    SwitchCase,
    LoopBack,
    DropCleanup,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CfgBlock {
    pub id: u32,
    pub start_line: u32,
    pub end_line: u32,
    pub summary: Vec<String>,
    pub terminator: String,
    pub is_loop_header: bool,
    pub is_cleanup: bool,
    pub is_diverging: bool,
    pub calls: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CfgEdge {
    pub from: u32,
    pub to: u32,
    pub kind: CfgEdgeKind,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnershipKind {
    Created,
    Mutated,
    Cloned,
    Moved,
    DropFlag,
    Dropped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnershipEvent {
    pub local: u32,
    pub name: String,
    pub ty: String,
    pub kind: OwnershipKind,
    pub line: u32,
    pub span: (u32, u32),
    pub block: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionFlow {
    pub symbol_id: String,
    pub qualified: String,
    pub file: String,
    pub start_line: u32,
    pub end_line: u32,
    pub locals: Vec<LocalInfo>,
    #[serde(default)]
    pub local_occurrences: Vec<(u32, u32)>,
    pub blocks: Vec<CfgBlock>,
    pub edges: Vec<CfgEdge>,
    pub ownership: Vec<OwnershipEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalInfo {
    pub index: u32,
    pub name: String,
    pub ty: String,
    pub is_arg: bool,
    pub needs_drop: bool,
    pub line: u32,
    pub span: (u32, u32),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SliceDirection {
    Backward,
    Forward,
    #[default]
    Both,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SliceResult {
    pub symbol_id: String,
    pub file: String,
    pub target_local: u32,
    pub target_name: String,
    pub direction: SliceDirection,
    pub focus_spans: Vec<SourceSpan>,
    pub move_spans: Vec<SourceSpan>,
    pub drop_spans: Vec<SourceSpan>,
    pub blocks: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorFlowKind {
    Constructs,
    Propagates,
    Handles,
    Discards,
    Unresolved,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorFlowNode {
    pub symbol_id: String,
    pub qualified: String,
    pub package: String,
    pub file: String,
    pub line: u32,
    pub error_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorFlowEdge {
    pub from: String,
    pub to: String,
    pub kind: ErrorFlowKind,
    pub error_type: String,
    pub line: u32,
    /// For a `?` that wraps the error it passes on: the error type of the function it
    /// returns from, when that is not `error_type`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub into: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorFlowGraph {
    pub nodes: Vec<ErrorFlowNode>,
    pub edges: Vec<ErrorFlowEdge>,
    /// How many functions of the scope return a `Result` or an `Option`. `nodes` also has
    /// the functions that only handle or discard what such a function returns.
    #[serde(default)]
    pub fallible_functions: usize,
    /// The errors of the files in scope. A function with an error has no body to look at,
    /// so its part of the graph is missing when there are any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<AnalysisDiagnostic>,
}

// --- Phase 4: Runtime Trace & Coverage Overlays ---------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlameNode {
    pub symbol_id: String,
    pub name: String,
    pub package: String,
    pub file: String,
    pub line: u32,
    pub calls: u64,
    pub inclusive_ns: u64,
    pub exclusive_ns: u64,
    pub children: Vec<FlameNode>,
    /// The node's ID in the full call tree, to ask for its subtree; `u32::MAX` for a node
    /// that stands for the calls too small to show.
    #[serde(default)]
    pub node: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SequenceStep {
    pub from_package: String,
    pub to_package: String,
    pub symbol_id: String,
    pub name: String,
    pub count: u64,
    pub total_ns: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicCallEdge {
    pub from: String,
    pub to: String,
    pub calls: u64,
    /// Time inside the calls of the edge, summed over the threads. A call inside another
    /// call of the same edge (recursion) is counted in that one, not again.
    pub total_ns: u64,
}

/// One traced function's totals over the whole recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionStat {
    /// The function's index, which timeline calls refer to it by.
    pub index: u32,
    pub symbol_id: String,
    pub name: String,
    pub package: String,
    pub file: String,
    pub line: u32,
    pub calls: u64,
    /// Time inside the function, counting a recursive call once.
    pub inclusive_ns: u64,
    /// Time inside the function but not in the traced functions it called.
    pub self_ns: u64,
    pub max_ns: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceThreadInfo {
    /// The thread's index, which timeline requests name it by.
    pub index: u32,
    pub process_id: u64,
    pub thread_id: u64,
    pub name: String,
    pub events: u64,
    /// Nanoseconds from the start of the trace.
    pub start_ns: u64,
    pub end_ns: u64,
}

/// What the recorder said about the recording.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingInfo {
    pub bytes: u64,
    /// Whether it stopped at its size limit.
    pub capped: bool,
    /// Whether the file ends before the recording did: the program was killed or crashed.
    pub unfinished: bool,
    /// Events the program dropped because the writer could not keep up.
    pub dropped: u64,
    /// Returns without their call.
    pub unmatched: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceReport {
    pub total_ns: u64,
    pub total_events: u64,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub processes: Vec<u64>,
    pub threads: Vec<u64>,
    pub flame: Vec<FlameNode>,
    pub sequence: Vec<SequenceStep>,
    pub dynamic_edges: Vec<DynamicCallEdge>,
    /// Every traced function that ran, by self time.
    #[serde(default)]
    pub functions: Vec<FunctionStat>,
    #[serde(default)]
    pub thread_info: Vec<TraceThreadInfo>,
    #[serde(default)]
    pub recording: RecordingInfo,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frame_segments: Vec<TraceFrameSegment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceFrameMemory {
    pub live_bytes: u64,
    pub peak_bytes: u64,
    pub allocated_bytes: u64,
    pub allocations: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceFrame {
    pub segment: u32,
    pub stream_id: u64,
    pub number: u64,
    pub region_id: Option<u64>,
    pub start_ns: u64,
    pub end_ns: u64,
    pub complete: bool,
    pub memory: Option<TraceFrameMemory>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceFrameStats {
    pub stream_id: u64,
    pub frames: usize,
    pub complete_frames: usize,
    pub measured_frames: usize,
    pub median_duration_ns: Option<u64>,
    pub median_memory: Option<TraceFrameMemory>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceRegion {
    pub segment: u32,
    pub id: u64,
    pub parent_id: Option<u64>,
    pub name: String,
    pub depth: usize,
    pub start_ns: u64,
    pub end_ns: u64,
    pub complete: bool,
    pub streams: Vec<TraceFrameStats>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceFrameStream {
    pub id: u64,
    pub name: String,
    pub stats: TraceFrameStats,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceFrameSegment {
    pub segment: u32,
    pub process_id: u64,
    pub region_count: usize,
    pub streams: Vec<TraceFrameStream>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TracePage<T> {
    pub total: usize,
    pub items: Vec<T>,
}

/// A call drawn on the timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineCall {
    /// Nanoseconds from the start of the trace.
    pub start_ns: u64,
    pub dur_ns: u64,
    pub depth: u16,
    /// Index into [TraceReport::functions] by [FunctionStat::index].
    pub func: u32,
    /// Whether the call had not returned when the part of the trace read ended.
    #[serde(default)]
    pub open: bool,
}

/// The calls of one thread in a window of time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceTimeline {
    pub thread: u32,
    pub start_ns: u64,
    pub end_ns: u64,
    pub calls: Vec<TimelineCall>,
    /// Only calls longer than this many nanoseconds were included.
    pub min_ns: u64,
    /// Whether calls were left out to keep the answer small.
    pub truncated: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoverageOverlay {
    /// Maximum recorded line count per symbol with mapped coverage.
    pub symbol_hits: BTreeMap<String, u64>,
    /// Execution counts per logical file -> line -> hits.
    pub file_lines: BTreeMap<String, BTreeMap<u32, u64>>,
    pub covered_lines: usize,
    pub total_lines: usize,
}

// --- Daemon IPC Request/Response ------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum InspectRequest {
    Revision,
    Graph {
        scope: InspectScope,
        #[serde(default)]
        with_occurrences: bool,
    },
    Flow {
        symbol: String,
    },
    CallOutline {
        symbol: String,
        #[serde(default)]
        scope: InspectScope,
    },
    Slice {
        file: String,
        offset: u32,
        #[serde(default)]
        direction: SliceDirection,
    },
    ErrorFlow {
        scope: InspectScope,
    },
    Source {
        file: String,
    },
    Layout {
        query: LayoutQuery,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum InspectResponse {
    Revision {
        revision: u64,
        process_id: u32,
    },
    Graph(Box<WorkspaceGraph>),
    Flow(Box<FunctionFlow>),
    CallOutline(Box<CallOutline>),
    Slice(Box<SliceResult>),
    ErrorFlow(Box<ErrorFlowGraph>),
    Source {
        file: String,
        contents: String,
    },
    /// A struct variant: a tagged enum cannot hold a bare list.
    Layout {
        layouts: Vec<TypeLayout>,
    },
}
