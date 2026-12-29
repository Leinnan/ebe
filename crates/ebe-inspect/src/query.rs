//! Graph queries (`callers`, `callees`, `path`) and human-readable CLI formatters.

use std::collections::{HashMap, HashSet, VecDeque};

use ebe_inspect_model::{
    AnalysisDiagnostic, CallEdge, CallKind, ChangeKind, ErrorFlowGraph, ErrorFlowKind,
    FunctionFlow, HotspotEntry, SemanticDiff, SymbolKind, SymbolNode, TraceReport, WorkspaceGraph,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallNeighbor {
    pub symbol_id: String,
    pub qualified: String,
    pub file: String,
    pub line: u32,
    pub depth: usize,
    pub kind: CallKind,
    /// The call that reached this symbol is inside a loop of the calling function.
    #[serde(default)]
    pub in_loop: bool,
    /// The call that reached this symbol is in an `if` branch or `match` arm.
    #[serde(default)]
    pub conditional: bool,
    /// Between the symbol asked about and this one there is a call whose callee is one of
    /// several candidates: a call of a trait's method for a type parameter or a `dyn`
    /// value, which may run any impl of the method.
    #[serde(default)]
    pub via_dispatch: bool,
}

/// Resolve a query (`id`, `qualified`, suffix `::name`, or bare `name`) against `graph.symbols`.
/// A query that names several symbols is an error that lists them, also when they share
/// their qualified name.
pub fn resolve_symbol<'a>(
    graph: &'a WorkspaceGraph,
    query: &str,
) -> Result<&'a SymbolNode, String> {
    one_of(&candidates(graph, query), query)
}

/// The symbols `query` may mean: the one with that id, else those with that qualified name,
/// else those whose name or the end of whose path it is.
fn candidates<'a>(graph: &'a WorkspaceGraph, query: &str) -> Vec<&'a SymbolNode> {
    let q = query.trim();
    if let Some(s) = graph.symbols.iter().find(|s| s.id == q) {
        return vec![s];
    }
    let exact: Vec<&SymbolNode> = graph.symbols.iter().filter(|s| s.qualified == q).collect();
    if !exact.is_empty() {
        return exact;
    }
    let suffix = format!("::{q}");
    graph
        .symbols
        .iter()
        .filter(|s| s.id.ends_with(&suffix) || s.qualified.ends_with(&suffix) || s.name == q)
        .collect()
}

fn one_of<'a>(matches: &[&'a SymbolNode], query: &str) -> Result<&'a SymbolNode, String> {
    let q = query.trim();
    match matches.len() {
        0 => Err(format!("no symbol matching `{q}`")),
        1 => Ok(matches[0]),
        _ => {
            let non_test: Vec<&SymbolNode> =
                matches.iter().copied().filter(|s| !s.is_test).collect();
            if non_test.len() == 1 {
                return Ok(non_test[0]);
            }
            let mut names: Vec<&str> = matches.iter().map(|s| s.id.as_str()).collect();
            names.sort_unstable();
            names.truncate(8);
            let more = if matches.len() > 8 {
                format!(", and {} more", matches.len() - 8)
            } else {
                String::new()
            };
            Err(format!("ambiguous symbol `{q}`; candidates: {}{more}", names.join(", ")))
        }
    }
}

/// What a symbol is, in an error message.
pub fn kind_name(kind: SymbolKind) -> &'static str {
    match kind {
        SymbolKind::Fn => "function",
        SymbolKind::Method => "method",
        SymbolKind::ExternFn => "extern function",
        SymbolKind::Struct => "struct",
        SymbolKind::Enum => "enum",
        SymbolKind::Trait => "trait",
        SymbolKind::Const => "constant",
        SymbolKind::Static => "static",
        SymbolKind::TypeAlias => "type alias",
    }
}

/// Whether a symbol has call edges: a function, a method, or a static (which the functions
/// that use it reach, and which calls what its initializer calls).
fn has_calls(kind: SymbolKind) -> bool {
    matches!(kind, SymbolKind::Fn | SymbolKind::Method | SymbolKind::ExternFn | SymbolKind::Static)
}

/// Resolve a query for `callers`, `callees`, `path` and `flow`: as [resolve_symbol], among
/// the functions, methods and statics. A query that only names a type, a trait or a
/// constant is an error that says what it names.
pub fn resolve_callable<'a>(
    graph: &'a WorkspaceGraph,
    query: &str,
) -> Result<&'a SymbolNode, String> {
    let all = candidates(graph, query);
    let callable: Vec<&SymbolNode> = all.iter().copied().filter(|s| has_calls(s.kind)).collect();
    match (callable.is_empty(), all.first()) {
        (true, Some(other)) => Err(format!(
            "`{}` is a {}, not a function: it has no callers or callees",
            other.id,
            kind_name(other.kind)
        )),
        _ => one_of(&callable, query),
    }
}

/// The answer of `callers` or `callees`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallSearch {
    /// The id of the symbol that was asked about.
    pub symbol: String,
    pub neighbors: Vec<CallNeighbor>,
    /// Call sites the search could not follow, as what they call is a value (a closure, a
    /// function pointer). For `callees` these are the sites in the functions it listed and
    /// in the symbol itself; for `callers` every such site of the graph, as any of them may
    /// call a function that was passed around as a value.
    pub indirect_sites: usize,
}

impl CallSearch {
    /// Whether the list is all there is to find within the depth asked for.
    pub fn complete(&self) -> bool {
        self.indirect_sites == 0
    }

    /// What a reader has to know about the list when it may not be complete.
    pub fn note(&self, callers: bool) -> Option<String> {
        let n = self.indirect_sites;
        if n == 0 {
            return None;
        }
        let sites = if n == 1 {
            "1 indirect call site".to_string()
        } else {
            format!("{n} indirect call sites")
        };
        Some(if callers {
            format!(
                "may be incomplete: {sites} (closures, function pointers) in the graph cannot be followed, \
                 and a function passed as a value is called from them"
            )
        } else {
            format!(
                "may be incomplete: {sites} (closures, function pointers) in these functions cannot be followed"
            )
        })
    }
}

/// One more hop costs nothing for an edge from the method a trait declares to an impl of it:
/// the call that reached the declaration is the call that runs the impl.
fn cost(kind: CallKind) -> usize {
    usize::from(kind != CallKind::TraitImpl)
}

/// The symbols reached from `start` over followed edges within `max_depth` hops, each with
/// the edge that reached it first on a shortest way. `forward` walks from callers to
/// callees.
fn search<'a>(
    graph: &'a WorkspaceGraph,
    start: &'a str,
    max_depth: usize,
    forward: bool,
) -> Vec<(&'a str, &'a CallEdge, usize, bool)> {
    let mut next: HashMap<&str, Vec<&CallEdge>> = HashMap::new();
    for e in &graph.call_edges {
        if e.kind.followed() {
            next.entry(if forward { e.from.as_str() } else { e.to.as_str() }).or_default().push(e);
        }
    }
    // Hops are 0 or 1 long, so nodes are taken in order of distance with a deque.
    let mut best: HashMap<&str, (usize, &CallEdge, bool)> = HashMap::new();
    let mut done: HashSet<&str> = HashSet::new();
    let mut order: Vec<&str> = Vec::new();
    let mut queue: VecDeque<(&str, usize, bool)> = VecDeque::from([(start, 0usize, false)]);
    while let Some((cur, depth, dispatched)) = queue.pop_front() {
        if !done.insert(cur) {
            continue;
        }
        if cur != start {
            order.push(cur);
        }
        for e in next.get(cur).into_iter().flatten() {
            let other = if forward { e.to.as_str() } else { e.from.as_str() };
            let to_depth = depth + cost(e.kind);
            if other == start || done.contains(other) || to_depth > max_depth {
                continue;
            }
            if best.get(other).is_some_and(|(known, ..)| *known <= to_depth) {
                continue;
            }
            let via = dispatched || e.kind.dispatched();
            best.insert(other, (to_depth, e, via));
            if cost(e.kind) == 0 {
                queue.push_front((other, to_depth, via));
            } else {
                queue.push_back((other, to_depth, via));
            }
        }
    }
    order
        .into_iter()
        .map(|id| {
            let (depth, edge, via) = best[id];
            (id, edge, depth, via)
        })
        .collect()
}

fn indirect_sites_of(graph: &WorkspaceGraph, from: impl Fn(&str) -> bool) -> usize {
    graph.call_edges.iter().filter(|e| e.kind == CallKind::ClosureOrDyn && from(&e.from)).count()
}

/// Transitive callers of `query` up to `max_depth` hops. A call of a trait's method for a
/// type parameter or a `dyn` value is a call of every impl of the method.
pub fn callers(
    graph: &WorkspaceGraph,
    query: &str,
    max_depth: usize,
) -> Result<CallSearch, String> {
    let target = resolve_callable(graph, query)?;
    let sym_map: HashMap<&str, &SymbolNode> =
        graph.symbols.iter().map(|s| (s.id.as_str(), s)).collect();
    let mut out: Vec<CallNeighbor> = search(graph, &target.id, max_depth, false)
        .into_iter()
        .map(|(caller, e, depth, via_dispatch)| CallNeighbor {
            symbol_id: caller.to_string(),
            qualified: sym_map.get(caller).map_or(caller, |s| s.qualified.as_str()).to_string(),
            file: e.file.clone(),
            line: e.line,
            depth,
            kind: e.kind,
            in_loop: e.loop_depth > 0,
            conditional: e.conditional,
            via_dispatch,
        })
        .collect();
    out.sort_by(|a, b| a.depth.cmp(&b.depth).then_with(|| a.symbol_id.cmp(&b.symbol_id)));
    Ok(CallSearch {
        symbol: target.id.clone(),
        neighbors: out,
        indirect_sites: indirect_sites_of(graph, |_| true),
    })
}

/// Transitive callees of `query` up to `max_depth` hops. A call of a trait's method for a
/// type parameter or a `dyn` value leads to the method the trait declares and, in the same
/// hop, to every impl of it.
pub fn callees(
    graph: &WorkspaceGraph,
    query: &str,
    max_depth: usize,
) -> Result<CallSearch, String> {
    let target = resolve_callable(graph, query)?;
    let sym_map: HashMap<&str, &SymbolNode> =
        graph.symbols.iter().map(|s| (s.id.as_str(), s)).collect();
    let mut out: Vec<CallNeighbor> = search(graph, &target.id, max_depth, true)
        .into_iter()
        .map(|(callee, e, depth, via_dispatch)| {
            let (qual, file, line) =
                sym_map.get(callee).map_or((callee, e.file.as_str(), e.line), |s| {
                    (s.qualified.as_str(), s.file.as_str(), s.start_line)
                });
            CallNeighbor {
                symbol_id: callee.to_string(),
                qualified: qual.to_string(),
                file: file.to_string(),
                line,
                depth,
                kind: e.kind,
                in_loop: e.loop_depth > 0,
                conditional: e.conditional,
                via_dispatch,
            }
        })
        .collect();
    out.sort_by(|a, b| a.depth.cmp(&b.depth).then_with(|| a.symbol_id.cmp(&b.symbol_id)));
    // the sites of the functions whose own calls were looked at
    let looked_at: HashSet<&str> = std::iter::once(target.id.as_str())
        .chain(out.iter().filter(|n| n.depth < max_depth).map(|n| n.symbol_id.as_str()))
        .collect();
    let indirect_sites =
        if max_depth == 0 { 0 } else { indirect_sites_of(graph, |from| looked_at.contains(from)) };
    Ok(CallSearch { symbol: target.id.clone(), neighbors: out, indirect_sites })
}

/// The answer of `callers` (or `callees`) as the CLI and the MCP server give it: the list,
/// and whether it may be incomplete.
/// `complete` is false when the list may miss entries: for calls that cannot be followed
/// (`indirect_sites`), or for errors in the code (`analysis`).
pub fn call_search_json(
    found: &CallSearch,
    callers: bool,
    graph: &WorkspaceGraph,
) -> serde_json::Value {
    let analysis = analysis_json(&graph.analysis.diagnostics);
    let mut out = serde_json::json!({
        "symbol": found.symbol,
        "complete": found.complete() && analysis.is_none(),
        "indirect_sites": found.indirect_sites,
    });
    out[if callers { "callers" } else { "callees" }] = serde_json::json!(found.neighbors);
    if let Some(note) = found.note(callers) {
        out["note"] = serde_json::json!(note);
    }
    if let Some(analysis) = analysis {
        out["analysis"] = analysis;
    }
    out
}

/// What to tell a reader of an answer that was made from code with errors: a function
/// with an error has no body in the graph, so the calls it makes are missing.
pub fn analysis_warning(diagnostics: &[AnalysisDiagnostic]) -> Option<String> {
    let first = diagnostics.first()?;
    let count = if diagnostics.len() == 1 {
        "1 error".to_string()
    } else {
        format!("{} errors", diagnostics.len())
    };
    let more = if diagnostics.len() == 1 { "" } else { ", the first" };
    Some(format!(
        "analysis incomplete: {count}{more} at {}:{}: {}; the answer leaves out what the code with errors calls and uses",
        first.file, first.line, first.message
    ))
}

/// The same for JSON answers: `{"complete": false, "errors": 3, "diagnostics": [the first 5]}`,
/// or nothing when the code has no errors.
pub fn analysis_json(diagnostics: &[AnalysisDiagnostic]) -> Option<serde_json::Value> {
    if diagnostics.is_empty() {
        return None;
    }
    Some(serde_json::json!({
        "complete": false,
        "errors": diagnostics.len(),
        "diagnostics": diagnostics.iter().take(5).collect::<Vec<_>>(),
        "note": "functions with errors have no body in the graph: what they call and use is missing",
    }))
}

/// The answer of `callers` (or `callees`) as text.
pub fn format_call_search(found: &CallSearch, depth: usize, callers: bool) -> String {
    let mut out = format!(
        "{} of {} (depth <= {depth}):\n",
        if callers { "Callers" } else { "Callees" },
        found.symbol
    );
    if found.neighbors.is_empty() {
        out.push_str("  (none)\n");
    }
    for c in &found.neighbors {
        out.push_str(&format!(
            "  hop {}  {:<36}  {}:{}  ({})\n",
            c.depth,
            c.qualified,
            c.file,
            c.line,
            describe_reach(c)
        ));
    }
    if let Some(note) = found.note(callers) {
        out.push_str(&format!("  {note}\n"));
    }
    out
}

/// How a neighbor was reached, for the text output: `Direct`, `TraitDispatch, in a loop`,
/// `Direct, through trait dispatch`.
pub fn describe_reach(c: &CallNeighbor) -> String {
    let mut out = format!("{:?}", c.kind);
    if let Some(what) = kind_note(c.kind) {
        out.push_str(": ");
        out.push_str(what);
    }
    if c.in_loop {
        out.push_str(", in a loop");
    }
    if c.conditional {
        out.push_str(", conditional");
    }
    if c.via_dispatch && !c.kind.dispatched() {
        out.push_str(", through trait dispatch");
    }
    out
}

/// What an edge that is not a call written at its place stands for.
fn kind_note(kind: CallKind) -> Option<&'static str> {
    match kind {
        CallKind::ImplicitDrop => Some("its destructor runs when a value is dropped there"),
        CallKind::FnValue => Some("used as a value there, not called"),
        CallKind::StaticUse => {
            Some("a use of the static, which its initializer makes at the first use")
        }
        _ => None,
    }
}

/// Whether there is a call path between two symbols.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathStatus {
    Found,
    /// No path, and every call on the way was followed.
    None,
    /// No path over the calls that can be followed, but calls of closures or function
    /// pointers were passed on the way, or the code has errors: a path may exist.
    Unknown,
}

/// The answer of `path`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathAnswer {
    pub status: PathStatus,
    /// The ids of the symbols on the path, the first calling the second and so on.
    pub path: Option<Vec<String>>,
    /// How each symbol of `path` after the first is reached from the one before it.
    pub hops: Vec<CallKind>,
    /// The path goes through a call whose callee is one of several candidates: a call of a
    /// trait's method for a type parameter or a `dyn` value.
    pub via_dispatch: bool,
    /// Calls of closures and function pointers in the functions reachable from the start,
    /// which the search could not follow. Counted when no path was found.
    pub indirect_sites: usize,
}

impl PathAnswer {
    /// The path on one line, and under it what a reader has to know about it.
    pub fn describe(&self, from: &str, to: &str) -> String {
        match (&self.path, self.status) {
            (Some(path), _) => {
                let mut out = format!("{}\n", path.join(" -> "));
                for (i, kind) in self.hops.iter().enumerate() {
                    match kind {
                        CallKind::TraitImpl => out.push_str(&format!(
                            "  through trait dispatch: `{}` is one of the impls of `{}` that the call may run\n",
                            path[i + 1], path[i]
                        )),
                        CallKind::DynDispatch => out.push_str(&format!(
                            "  `{}` calls `{}` on a `dyn` value\n",
                            path[i], path[i + 1]
                        )),
                        CallKind::ImplicitDrop => out.push_str(&format!(
                            "  `{}` drops a value whose destructor is `{}`\n",
                            path[i], path[i + 1]
                        )),
                        CallKind::FnValue => out.push_str(&format!(
                            "  `{}` uses `{}` as a value and does not call it there: a call through a function pointer or a closure may\n",
                            path[i], path[i + 1]
                        )),
                        CallKind::StaticUse => out.push_str(&format!(
                            "  `{}` uses the static `{}`, which its initializer makes at the first use\n",
                            path[i], path[i + 1]
                        )),
                        _ => {}
                    }
                }
                out
            }
            (None, PathStatus::Unknown) if self.indirect_sites == 0 => format!(
                "no call path found from `{from}` to `{to}`, but the code has errors and the functions with errors \
                 have no calls in the graph, so a path may exist\n"
            ),
            (None, PathStatus::Unknown) => format!(
                "no call path found from `{from}` to `{to}` over the calls that can be followed; \
                 {} indirect call site(s) (closures, function pointers) on the way were not followed, \
                 so a path may exist\n",
                self.indirect_sites
            ),
            (None, _) => format!("no call path found from `{from}` to `{to}`\n"),
        }
    }
}

/// Shortest directed call path between two symbols (BFS), through the impls a call of a
/// trait's method may run.
pub fn shortest_path(
    graph: &WorkspaceGraph,
    from_query: &str,
    to_query: &str,
) -> Result<PathAnswer, String> {
    let start = resolve_callable(graph, from_query)?;
    let goal = resolve_callable(graph, to_query)?;
    if start.id == goal.id {
        return Ok(PathAnswer {
            status: PathStatus::Found,
            path: Some(vec![start.id.clone()]),
            hops: Vec::new(),
            via_dispatch: false,
            indirect_sites: 0,
        });
    }
    let mut fwd: HashMap<&str, Vec<&CallEdge>> = HashMap::new();
    for e in &graph.call_edges {
        if e.kind.followed() {
            fwd.entry(e.from.as_str()).or_default().push(e);
        }
    }
    let mut visited = HashSet::from([start.id.as_str()]);
    let mut parent: HashMap<&str, &CallEdge> = HashMap::new();
    let mut queue = VecDeque::from([start.id.as_str()]);
    while let Some(cur) = queue.pop_front() {
        for &e in fwd.get(cur).into_iter().flatten() {
            let next = e.to.as_str();
            if !visited.insert(next) {
                continue;
            }
            parent.insert(next, e);
            if next == goal.id.as_str() {
                let mut path = vec![next.to_string()];
                let mut hops = Vec::new();
                let mut at = next;
                while let Some(e) = parent.get(at) {
                    hops.push(e.kind);
                    path.push(e.from.clone());
                    at = e.from.as_str();
                }
                path.reverse();
                hops.reverse();
                return Ok(PathAnswer {
                    status: PathStatus::Found,
                    via_dispatch: hops.iter().any(|kind| kind.dispatched()),
                    path: Some(path),
                    hops,
                    indirect_sites: 0,
                });
            }
            // a cheaper edge is followed first, so that an impl comes right after its trait
            if cost(e.kind) == 0 {
                queue.push_front(next);
            } else {
                queue.push_back(next);
            }
        }
    }
    let indirect_sites = indirect_sites_of(graph, |from| visited.contains(from));
    Ok(PathAnswer {
        status: if indirect_sites == 0 && graph.analysis.diagnostics.is_empty() {
            PathStatus::None
        } else {
            PathStatus::Unknown
        },
        path: None,
        hops: Vec::new(),
        via_dispatch: false,
        indirect_sites,
    })
}

/// Every function and method of the graph that is not a test, ranked by
/// [HotspotEntry::score_of], the highest first. (`graph.metrics.hotspots` is the first 50.)
pub fn hotspots(graph: &WorkspaceGraph) -> Vec<HotspotEntry> {
    let mut all: Vec<HotspotEntry> = graph
        .symbols
        .iter()
        .filter(|s| matches!(s.kind, SymbolKind::Fn | SymbolKind::Method) && !s.is_test)
        .map(|s| HotspotEntry {
            symbol_id: s.id.clone(),
            qualified: s.qualified.clone(),
            file: s.file.clone(),
            start_line: s.start_line,
            lines: s.lines,
            cyclomatic: s.cyclomatic,
            fan_in: s.fan_in,
            fan_out: s.fan_out,
            score: HotspotEntry::score_of(s.cyclomatic, s.fan_in, s.lines),
        })
        .collect();
    all.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.symbol_id.cmp(&b.symbol_id)));
    all
}

/// The first `limit` hotspots after `offset`, with how many there are in all.
pub fn hotspots_json(graph: &WorkspaceGraph, offset: usize, limit: usize) -> serde_json::Value {
    let all = hotspots(graph);
    let shown: Vec<&HotspotEntry> = all.iter().skip(offset).take(limit).collect();
    let mut out = serde_json::json!({
        "total": all.len(),
        "offset": offset,
        "truncated": offset + shown.len() < all.len(),
        "omitted": all.len().saturating_sub(offset + shown.len()),
        "score": "cyclomatic * (fan_in + 1) + lines / 4",
        "hotspots": shown,
    });
    if let Some(analysis) = analysis_json(&graph.analysis.diagnostics) {
        out["analysis"] = analysis;
    }
    out
}

pub fn format_hotspots(graph: &WorkspaceGraph, limit: usize) -> String {
    let all = hotspots(graph);
    let mut out = format!(
        "Hotspots in {} ({} packages, {} files, {} functions):\n",
        graph.name,
        graph.metrics.package_count,
        graph.metrics.file_count,
        graph.metrics.function_count,
    );
    out.push_str(&format!(
        "{:>5}  {:>4}  {:>4}  {:>4}  {:>5}  {:<36}  location\n",
        "score", "cc", "in", "out", "lines", "symbol"
    ));
    for h in all.iter().take(limit) {
        out.push_str(&format!(
            "{:>5}  {:>4}  {:>4}  {:>4}  {:>5}  {:<36}  {}:{}\n",
            h.score, h.cyclomatic, h.fan_in, h.fan_out, h.lines, h.qualified, h.file, h.start_line
        ));
    }
    if all.len() > limit {
        out.push_str(&format!(
            "showing {limit} of {} functions; {} left out (raise `--limit` to see them)\n",
            all.len(),
            all.len() - limit
        ));
    }
    out.push_str("score = cc * (in + 1) + lines / 4; cc: decisions + 1; in/out: functions that call it / that it calls\n");
    out
}

pub fn check_status(graph: &WorkspaceGraph) -> (&'static str, u8) {
    if !graph.analysis.complete {
        ("incomplete", 2)
    } else if graph.violations.is_empty() {
        ("pass", 0)
    } else {
        ("violations", 1)
    }
}

pub fn check_json(graph: &WorkspaceGraph) -> serde_json::Value {
    let (status, exit_code) = check_status(graph);
    serde_json::json!({
        "ok": exit_code == 0,
        "status": status,
        "analysis": graph.analysis,
        "cycle_count": graph.metrics.cycle_count,
        "violations": graph.violations,
    })
}

pub fn format_violations(graph: &WorkspaceGraph) -> String {
    let mut out = String::new();
    if !graph.analysis.complete {
        out.push_str("Audit incomplete. Resolve these diagnostics before using the verdict.\n");
        for diagnostic in &graph.analysis.diagnostics {
            out.push_str(&format!(
                "  {}:{}: {}\n",
                diagnostic.file, diagnostic.line, diagnostic.message
            ));
        }
    }
    if graph.analysis.active_rules.is_empty() {
        out.push_str("No architecture rules configured.\n");
    } else {
        out.push_str(&format!("Active rules: {}\n", graph.analysis.active_rules.join(", ")));
    }
    out.push_str(&format!(
        "{} package(s), {} observed rule violation(s)\n",
        graph.metrics.package_count,
        graph.violations.len()
    ));
    for v in &graph.violations {
        let loc = match (&v.file, v.line) {
            (Some(f), Some(l)) => format!(" ({f}:{l})"),
            (Some(f), None) => format!(" ({f})"),
            _ => String::new(),
        };
        out.push_str(&format!("  [{}] {}{loc}\n", v.rule, v.message));
    }
    out
}

pub fn format_diff_pretty(diff: &SemanticDiff) -> String {
    let mut out = format!("Semantic diff: {} -> {}\n", diff.base_ref, diff.head_ref);
    out.push_str(&format!(
        "  Base commit {}, saved revision {}, scope {:?}\n",
        diff.base_commit.as_deref().unwrap_or(&diff.base_ref),
        diff.head_revision,
        diff.scope
    ));
    out.push_str(&format!("  Impact follows direct calls, calls through traits to every impl, drops, functions used as values and statics, in both snapshots ({} indirect call sites of closures and function pointers across both snapshots are not followed).\n",
        diff.unresolved_calls));
    let meaningful: Vec<_> =
        diff.symbol_changes.iter().filter(|c| c.change != ChangeKind::CosmeticOnly).collect();
    out.push_str(&format!(
        "  {} meaningful symbol change(s), {} cosmetic-only collapsed, {} blast-radius caller(s), {} new violation(s)\n",
        meaningful.len(),
        diff.cosmetic_collapsed,
        diff.blast_radius.len(),
        diff.new_violations.len()
    ));
    for ch in &meaningful {
        let tag = match ch.change {
            ChangeKind::Added => "+",
            ChangeKind::Removed => "-",
            ChangeKind::SignatureChanged => "S",
            ChangeKind::BehaviorChanged => "M",
            ChangeKind::CosmeticOnly => ".",
        };
        out.push_str(&format!(
            "  [{tag}] {:<36} {}:{} (cc {:+})\n",
            ch.qualified, ch.file, ch.line, ch.complexity_delta
        ));
    }
    if diff.review_clusters.len() > 1 {
        out.push_str("\nReview order:\n");
        for (i, cluster) in diff.review_clusters.iter().enumerate() {
            out.push_str(&format!(
                "  {}. {} ({})\n",
                i + 1,
                cluster.title,
                cluster.reasons.join(", ")
            ));
        }
    }
    if !diff.blast_radius.is_empty() {
        out.push_str("\nBlast radius:\n");
        for b in diff.blast_radius.iter().take(20) {
            out.push_str(&format!(
                "  hop {}  {:<34} {}:{}  via {} ({})\n",
                b.distance,
                b.qualified,
                b.file,
                b.line,
                b.via.join(" <- "),
                b.via_revision
            ));
        }
    }
    out
}

pub fn format_flow_pretty(flow: &FunctionFlow) -> String {
    let mut out = format!(
        "Flow for {} ({}:{}-{})\n",
        flow.qualified, flow.file, flow.start_line, flow.end_line
    );
    out.push_str(&format!("Blocks ({}):\n", flow.blocks.len()));
    for b in &flow.blocks {
        let mut flags = Vec::new();
        if b.is_loop_header {
            flags.push("loop");
        }
        if b.is_cleanup {
            flags.push("drop");
        }
        if b.is_diverging {
            flags.push("diverging");
        }
        let flag_s =
            if flags.is_empty() { String::new() } else { format!(" [{}]", flags.join(",")) };
        out.push_str(&format!(
            "  bb{} (L{}-L{}){flag_s}: {}\n",
            b.id, b.start_line, b.end_line, b.terminator
        ));
        for s in &b.summary {
            out.push_str(&format!("      {s}\n"));
        }
    }
    if !flow.ownership.is_empty() {
        out.push_str(&format!("\nOwnership events ({}):\n", flow.ownership.len()));
        for ev in flow.ownership.iter().take(40) {
            out.push_str(&format!(
                "  L{:<4} bb{:<2} {:<8} {}: {}\n",
                ev.line,
                ev.block,
                format!("{:?}", ev.kind),
                ev.name,
                ev.ty
            ));
        }
    }
    out
}

pub fn format_error_flow_pretty(graph: &ErrorFlowGraph) -> String {
    if graph.nodes.is_empty() {
        return "No Result/Option error flows found in scope.\n".to_string();
    }
    let mut out = format!(
        "Error flow ({} fallible functions, {} edges):\n",
        graph.fallible_functions,
        graph.edges.len()
    );
    for e in &graph.edges {
        let verb = match e.kind {
            ErrorFlowKind::Constructs => "constructs",
            ErrorFlowKind::Propagates => "propagates ? ->",
            ErrorFlowKind::Handles => "handled by ->",
            ErrorFlowKind::Discards => "discarded by ->",
            ErrorFlowKind::Unresolved => "unresolved in ->",
        };
        let ty = match &e.into {
            Some(into) => format!("{} wrapped into {into}", e.error_type),
            None => e.error_type.clone(),
        };
        out.push_str(&format!("  {} {verb} {} ({ty}, L{})\n", e.from, e.to, e.line));
    }
    out
}

pub fn format_trace_pretty(report: &TraceReport) -> String {
    format_trace_pretty_with_regions(report, std::iter::empty())
}

pub fn format_trace_pretty_with_regions<'a>(
    report: &TraceReport,
    regions: impl Iterator<Item = &'a ebe_inspect_model::TraceRegion>,
) -> String {
    let mut out = format!(
        "Runtime trace: {:.3} ms total, {} events, {} thread(s)\n",
        report.total_ns as f64 / 1_000_000.0,
        report.total_events,
        report.threads.len()
    );
    fn walk(nodes: &[ebe_inspect_model::FlameNode], depth: usize, out: &mut String) {
        for n in nodes.iter().take(20) {
            let indent = "  ".repeat(depth);
            out.push_str(&format!(
                "{indent}{}  calls={}  incl={:.3}ms  excl={:.3}ms  ({}:{})\n",
                n.name,
                n.calls,
                n.inclusive_ns as f64 / 1_000_000.0,
                n.exclusive_ns as f64 / 1_000_000.0,
                n.file,
                n.line
            ));
            walk(&n.children, depth + 1, out);
        }
    }
    for warning in &report.warnings {
        out.push_str(&format!("  Warning: {warning}\n"));
    }
    let stats_line = |out: &mut String, name: &str, stats: &ebe_inspect_model::TraceFrameStats| {
        let duration = stats
            .median_duration_ns
            .map_or("—".into(), |ns| format!("{:.3} ms", ns as f64 / 1e6));
        out.push_str(&format!(
            "    {name}  {} complete / {} frames, median {duration}",
            stats.complete_frames, stats.frames
        ));
        if let Some(m) = stats.median_memory {
            out.push_str(&format!(
                ", {} B live, {} B peak, {} B allocated, {} allocations ({} measured)",
                m.live_bytes, m.peak_bytes, m.allocated_bytes, m.allocations, stats.measured_frames
            ));
        }
        out.push('\n');
    };
    for segment in &report.frame_segments {
        out.push_str(&format!(
            "\nFrame streams in process {} (segment {})\n",
            segment.process_id, segment.segment
        ));
        for stream in &segment.streams {
            stats_line(&mut out, &stream.name, &stream.stats);
        }
    }
    let region_count: usize = report.frame_segments.iter().map(|s| s.region_count).sum();
    let mut regions = regions.peekable();
    if regions.peek().is_some() {
        out.push_str("\nRegions\n");
        for region in regions.take(50) {
            out.push_str(&format!(
                "  {}{}  {:.3} ms{} (segment {})\n",
                "  ".repeat(region.depth.min(16)),
                region.name,
                (region.end_ns - region.start_ns) as f64 / 1e6,
                if region.complete { "" } else { " (incomplete)" },
                region.segment,
            ));
            if region.streams.is_empty() {
                out.push_str("    No frame samples\n");
            }
            for stats in &region.streams {
                let name = report
                    .frame_segments
                    .iter()
                    .find(|s| s.segment == region.segment)
                    .and_then(|s| s.streams.iter().find(|stream| stream.id == stats.stream_id))
                    .map_or("Frame stream", |stream| stream.name.as_str());
                stats_line(&mut out, name, stats);
            }
        }
        if region_count > 50 {
            out.push_str(&format!("  {} more regions in JSON output\n", region_count - 50));
        }
    }
    walk(&report.flame, 1, &mut out);
    if !report.functions.is_empty() {
        out.push_str("\nFunctions by self time:\n");
        for f in report.functions.iter().take(15) {
            out.push_str(&format!(
                "  {:>10.3}ms self  {:>10.3}ms incl  {:>10} calls  {}  ({}:{})\n",
                f.self_ns as f64 / 1_000_000.0,
                f.inclusive_ns as f64 / 1_000_000.0,
                f.calls,
                f.name,
                f.file,
                f.line
            ));
        }
    }
    if !report.sequence.is_empty() {
        out.push_str("\nPackage sequence:\n");
        for s in report.sequence.iter().take(25) {
            let from = if s.from_package.is_empty() { "root" } else { &s.from_package };
            let to = if s.to_package.is_empty() { "root" } else { &s.to_package };
            out.push_str(&format!(
                "  {from} -> {to} :: {} (x{}, {:.3}ms)\n",
                s.name,
                s.count,
                s.total_ns as f64 / 1_000_000.0
            ));
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ebe_inspect_model::{CallEdge, SymbolKind};
    use serde_json::json;

    pub(crate) fn test_graph() -> WorkspaceGraph {
        let mk = |id: &str| SymbolNode {
            id: id.into(),
            name: id.rsplit("::").next().unwrap_or(id).into(),
            qualified: id.into(),
            kind: SymbolKind::Fn,
            package: "p".into(),
            file: "src/p.ebe".into(),
            start_line: 1,
            end_line: 5,
            span: (0, 10),
            is_pub: true,
            signature: format!("fn {id}()"),
            doc: None,
            is_generic: false,
            is_copy: false,
            needs_drop: false,
            is_reflect: false,
            has_unchecked: false,
            unchecked_declaration: false,
            unchecked_blocks: 0,
            returns_result: false,
            is_test: false,
            is_entry: false,
            lines: 5,
            blocks: 1,
            cyclomatic: 1,
            fan_in: 0,
            fan_out: 0,
            mir_hash: None,
            identifier_span: (0, 0),
        };
        WorkspaceGraph {
            name: "t".into(),
            symbols: vec![mk("p::a"), mk("p::b"), mk("p::c")],
            call_edges: vec![
                CallEdge {
                    from: "p::a".into(),
                    to: "p::b".into(),
                    kind: CallKind::Direct,
                    file: "src/p.ebe".into(),
                    line: 2,
                    span: (0, 0),
                    loop_depth: 0,
                    conditional: false,
                    in_closure: false,
                },
                CallEdge {
                    from: "p::b".into(),
                    to: "p::c".into(),
                    kind: CallKind::Direct,
                    file: "src/p.ebe".into(),
                    line: 4,
                    span: (0, 0),
                    loop_depth: 0,
                    conditional: false,
                    in_closure: false,
                },
            ],
            ..WorkspaceGraph::default()
        }
    }

    #[test]
    fn callers_callees_and_shortest_path() {
        let g = test_graph();
        let c_callers = callers(&g, "c", 3).unwrap();
        assert_eq!(c_callers.neighbors.len(), 2);
        assert_eq!(c_callers.neighbors[0].symbol_id, "p::b");
        assert_eq!(c_callers.neighbors[1].symbol_id, "p::a");
        assert!(c_callers.complete() && c_callers.note(true).is_none());

        let a_callees = callees(&g, "a", 1).unwrap();
        assert_eq!(a_callees.neighbors.len(), 1);
        assert_eq!(a_callees.neighbors[0].symbol_id, "p::b");

        let answer = shortest_path(&g, "a", "c").unwrap();
        assert_eq!(answer.status, PathStatus::Found);
        assert_eq!(answer.path.unwrap(), vec!["p::a", "p::b", "p::c"]);
        assert!(!answer.via_dispatch);
        assert_eq!(shortest_path(&g, "c", "a").unwrap().status, PathStatus::None);
    }

    /// `generic` calls `T::run` for a type parameter and `object` on a `dyn` value; `One`
    /// and `Two` implement `T`, and their methods call `one_leaf` and `two_leaf`. `caller`
    /// calls a closure and nothing else.
    fn dispatch_graph() -> WorkspaceGraph {
        let mut g = test_graph();
        let base = g.symbols[0].clone();
        let names = [
            "p::main",
            "p::generic",
            "p::object",
            "p::T::run",
            "p::One::T::run",
            "p::Two::T::run",
            "p::one_leaf",
            "p::two_leaf",
            "p::caller",
        ];
        g.symbols = names
            .iter()
            .map(|id| SymbolNode {
                id: (*id).into(),
                name: id.rsplit("::").next().unwrap().into(),
                qualified: id.trim_start_matches("p::").into(),
                ..base.clone()
            })
            .collect();
        let edge = |from: &str, to: &str, kind: CallKind, line: u32| CallEdge {
            from: from.into(),
            to: to.into(),
            kind,
            file: "src/p.ebe".into(),
            line,
            span: (0, 0),
            loop_depth: 0,
            conditional: false,
            in_closure: false,
        };
        g.call_edges = vec![
            edge("p::main", "p::generic", CallKind::Direct, 1),
            edge("p::main", "p::object", CallKind::Direct, 2),
            edge("p::generic", "p::T::run", CallKind::TraitDispatch, 3),
            edge("p::object", "p::T::run", CallKind::DynDispatch, 4),
            edge("p::T::run", "p::One::T::run", CallKind::TraitImpl, 5),
            edge("p::T::run", "p::Two::T::run", CallKind::TraitImpl, 6),
            edge("p::One::T::run", "p::one_leaf", CallKind::Direct, 7),
            edge("p::Two::T::run", "p::two_leaf", CallKind::Direct, 8),
            edge("p::caller", "<indirect>", CallKind::ClosureOrDyn, 9),
        ];
        g
    }

    #[test]
    fn calls_through_traits_reach_every_impl() {
        let g = dispatch_graph();

        let answer = shortest_path(&g, "main", "two_leaf").unwrap();
        assert_eq!(answer.status, PathStatus::Found);
        assert_eq!(
            answer.path.clone().unwrap(),
            ["p::main", "p::generic", "p::T::run", "p::Two::T::run", "p::two_leaf"]
        );
        assert_eq!(
            answer.hops,
            [CallKind::Direct, CallKind::TraitDispatch, CallKind::TraitImpl, CallKind::Direct]
        );
        assert!(answer.via_dispatch);
        let text = answer.describe("main", "two_leaf");
        assert!(
            text.starts_with(
                "p::main -> p::generic -> p::T::run -> p::Two::T::run -> p::two_leaf\n"
            ),
            "{text}"
        );
        assert!(
            text.contains(
                "through trait dispatch: `p::Two::T::run` is one of the impls of `p::T::run`"
            ),
            "{text}"
        );

        // the impl is reached in the hop that calls the trait's method
        let found = callers(&g, "two_leaf", 9).unwrap();
        let listed: Vec<(&str, usize, CallKind, bool)> = found
            .neighbors
            .iter()
            .map(|n| (n.symbol_id.as_str(), n.depth, n.kind, n.via_dispatch))
            .collect();
        assert_eq!(
            listed,
            [
                ("p::T::run", 1, CallKind::TraitImpl, true),
                ("p::Two::T::run", 1, CallKind::Direct, false),
                ("p::generic", 2, CallKind::TraitDispatch, true),
                ("p::object", 2, CallKind::DynDispatch, true),
                ("p::main", 3, CallKind::Direct, true),
            ]
        );
        let text = format_call_search(&found, 9, true);
        assert!(text.contains("generic") && text.contains("(TraitDispatch)"), "{text}");
        assert!(text.contains("(DynDispatch)"), "{text}");
        assert!(text.contains("(Direct, through trait dispatch)"), "{text}");
        assert!(
            !callers(&g, "two_leaf", 1)
                .unwrap()
                .neighbors
                .iter()
                .any(|n| n.symbol_id == "p::generic")
        );

        let found = callees(&g, "generic", 1).unwrap();
        let listed: Vec<&str> = found.neighbors.iter().map(|n| n.symbol_id.as_str()).collect();
        assert_eq!(listed, ["p::One::T::run", "p::T::run", "p::Two::T::run"]);
        let found = callees(&g, "main", 9).unwrap();
        let leaf = found.neighbors.iter().find(|n| n.symbol_id == "p::one_leaf").unwrap();
        assert_eq!((leaf.depth, leaf.via_dispatch), (3, true));
        assert!(found.complete(), "`main` reaches no indirect call site");
    }

    #[test]
    fn answers_say_when_indirect_calls_were_not_followed() {
        let g = dispatch_graph();

        // `caller` calls a closure: what it reaches is not known
        let answer = shortest_path(&g, "caller", "one_leaf").unwrap();
        assert_eq!((answer.status, answer.indirect_sites), (PathStatus::Unknown, 1));
        assert!(answer.path.is_none());
        let text = answer.describe("caller", "one_leaf");
        assert!(
            text.contains("1 indirect call site(s)") && text.contains("a path may exist"),
            "{text}"
        );
        assert_eq!(serde_json::to_value(&answer).unwrap()["status"], "unknown");

        // no indirect site on the way: there is no path
        let answer = shortest_path(&g, "one_leaf", "two_leaf").unwrap();
        assert_eq!((answer.status, answer.indirect_sites), (PathStatus::None, 0));
        assert_eq!(
            answer.describe("one_leaf", "two_leaf"),
            "no call path found from `one_leaf` to `two_leaf`\n"
        );

        let found = callees(&g, "caller", 2).unwrap();
        assert!(found.neighbors.is_empty());
        assert!(!found.complete());
        let json = call_search_json(&found, false, &g);
        assert_eq!(
            (json["complete"].as_bool(), json["indirect_sites"].as_u64()),
            (Some(false), Some(1))
        );
        assert!(json["note"].as_str().unwrap().contains("may be incomplete"), "{json}");
        assert!(
            format_call_search(&found, 2, false)
                .contains("may be incomplete: 1 indirect call site")
        );

        // any function may be passed to the closure call as a value
        let found = callers(&g, "one_leaf", 9).unwrap();
        assert_eq!(found.indirect_sites, 1);
        let json = call_search_json(&found, true, &g);
        assert_eq!(json["complete"], false);
        assert_eq!(json["callers"].as_array().unwrap().len(), 5);
        assert_eq!(
            (&json["callers"][4]["symbol_id"], &json["callers"][4]["via_dispatch"]),
            (&json!("p::main"), &json!(true))
        );
    }

    /// `test_graph` with other symbols: `(id, kind)`, the name being the last part of the id.
    pub(crate) fn graph_of(
        symbols: &[(&str, SymbolKind)],
        edges: &[(&str, &str, CallKind)],
    ) -> WorkspaceGraph {
        let mut g = test_graph();
        let base = g.symbols[0].clone();
        g.symbols = symbols
            .iter()
            .map(|(id, kind)| SymbolNode {
                id: (*id).into(),
                name: id.rsplit("::").next().unwrap().into(),
                qualified: id.trim_start_matches("p::").into(),
                kind: *kind,
                ..base.clone()
            })
            .collect();
        g.call_edges = edges
            .iter()
            .enumerate()
            .map(|(at, (from, to, kind))| CallEdge {
                from: (*from).into(),
                to: (*to).into(),
                kind: *kind,
                file: "src/p.ebe".into(),
                line: at as u32 + 1,
                span: (0, 0),
                loop_depth: 0,
                conditional: false,
                in_closure: false,
            })
            .collect();
        g
    }

    #[test]
    fn a_name_several_symbols_share_is_refused_and_a_type_has_no_callers() {
        let g = graph_of(
            &[
                ("p::Circle", SymbolKind::Struct),
                ("p::Circle::Shape::area", SymbolKind::Method),
                ("p::Square::Shape::area", SymbolKind::Method),
                ("p::Shape::area", SymbolKind::Method),
                ("p::main", SymbolKind::Fn),
                ("p::LIMIT", SymbolKind::Static),
            ],
            &[("p::main", "p::Circle::Shape::area", CallKind::Direct)],
        );
        // every way to ask refuses the same way, and names what the name could mean
        let asked = [
            callers(&g, "area", 2).err(),
            callees(&g, "area", 2).err(),
            shortest_path(&g, "main", "area").err(),
            resolve_callable(&g, "area").err(),
        ];
        for error in asked {
            let error = error.expect("`area` names three methods");
            assert_eq!(
                error,
                "ambiguous symbol `area`; candidates: p::Circle::Shape::area, p::Shape::area, p::Square::Shape::area"
            );
        }
        // the id, and a qualified name only one symbol has, name one
        assert_eq!(
            callers(&g, "p::Circle::Shape::area", 2).unwrap().neighbors[0].symbol_id,
            "p::main"
        );
        assert_eq!(
            resolve_callable(&g, "Circle::Shape::area").unwrap().id,
            "p::Circle::Shape::area"
        );
        assert_eq!(resolve_callable(&g, "LIMIT").unwrap().id, "p::LIMIT");

        let error = callers(&g, "Circle", 2).unwrap_err();
        assert_eq!(error, "`p::Circle` is a struct, not a function: it has no callers or callees");
        assert_eq!(callees(&g, "Circle", 2).unwrap_err(), error);
        assert_eq!(shortest_path(&g, "Circle", "main").unwrap_err(), error);
        assert_eq!(callers(&g, "nothing", 2).unwrap_err(), "no symbol matching `nothing`");
    }

    #[test]
    fn drops_function_values_and_statics_are_followed_and_named() {
        let fns =
            |ids: &[&'static str]| ids.iter().map(|id| (*id, SymbolKind::Fn)).collect::<Vec<_>>();
        let mut symbols = fns(&[
            "p::main",
            "p::uses_guard",
            "p::Guard::Drop::drop",
            "p::drop_hook",
            "p::double",
            "p::init_limit",
        ]);
        symbols.push(("p::LIMIT", SymbolKind::Static));
        let g = graph_of(
            &symbols,
            &[
                ("p::main", "p::uses_guard", CallKind::Direct),
                ("p::uses_guard", "p::Guard::Drop::drop", CallKind::ImplicitDrop),
                ("p::Guard::Drop::drop", "p::drop_hook", CallKind::Direct),
                ("p::main", "p::double", CallKind::FnValue),
                ("p::main", "p::LIMIT", CallKind::StaticUse),
                ("p::LIMIT", "p::init_limit", CallKind::Direct),
            ],
        );
        let reach = |symbol: &str| -> Vec<(String, usize, CallKind)> {
            callers(&g, symbol, 9)
                .unwrap()
                .neighbors
                .iter()
                .map(|n| (n.symbol_id.clone(), n.depth, n.kind))
                .collect()
        };
        assert_eq!(
            reach("drop_hook"),
            [
                ("p::Guard::Drop::drop".to_string(), 1, CallKind::Direct),
                ("p::uses_guard".to_string(), 2, CallKind::ImplicitDrop),
                ("p::main".to_string(), 3, CallKind::Direct),
            ]
        );
        assert_eq!(reach("double"), [("p::main".to_string(), 1, CallKind::FnValue)]);
        assert_eq!(
            reach("init_limit"),
            [
                ("p::LIMIT".to_string(), 1, CallKind::Direct),
                ("p::main".to_string(), 2, CallKind::StaticUse)
            ]
        );
        let text = format_call_search(&callers(&g, "drop_hook", 9).unwrap(), 9, true);
        assert!(
            text.contains("(ImplicitDrop: its destructor runs when a value is dropped there)"),
            "{text}"
        );
        let json = call_search_json(&callers(&g, "double", 9).unwrap(), true, &g);
        assert_eq!(json["callers"][0]["kind"], "fn_value");

        let answer = shortest_path(&g, "main", "drop_hook").unwrap();
        assert_eq!(answer.status, PathStatus::Found);
        assert_eq!(answer.hops, [CallKind::Direct, CallKind::ImplicitDrop, CallKind::Direct]);
        let text = answer.describe("main", "drop_hook");
        assert!(text.contains("drop"), "{text}");
        let answer = shortest_path(&g, "main", "init_limit").unwrap();
        assert_eq!(answer.path.unwrap(), ["p::main", "p::LIMIT", "p::init_limit"]);
    }

    #[test]
    fn answers_from_code_with_errors_are_not_complete() {
        let mut g = test_graph();
        assert_eq!(analysis_warning(&g.analysis.diagnostics), None);
        assert_eq!(call_search_json(&callers(&g, "c", 3).unwrap(), true, &g)["complete"], true);
        assert_eq!(shortest_path(&g, "c", "a").unwrap().status, PathStatus::None);

        g.analysis.diagnostics.push(ebe_inspect_model::AnalysisDiagnostic {
            file: "src/main.ebe".into(),
            line: 10,
            message: "mismatched types".into(),
        });
        let warning = analysis_warning(&g.analysis.diagnostics).unwrap();
        assert!(
            warning
                .starts_with("analysis incomplete: 1 error at src/main.ebe:10: mismatched types"),
            "{warning}"
        );
        let json = call_search_json(&callers(&g, "c", 3).unwrap(), true, &g);
        assert_eq!(
            (&json["complete"], &json["analysis"]["complete"], &json["analysis"]["errors"]),
            (&json!(false), &json!(false), &json!(1))
        );
        assert_eq!(json["analysis"]["diagnostics"][0]["line"], 10);
        // a path that was not found may be there: the functions with errors have no calls
        let answer = shortest_path(&g, "c", "a").unwrap();
        assert_eq!(answer.status, PathStatus::Unknown);
        assert!(
            answer.describe("c", "a").contains("the code has errors"),
            "{}",
            answer.describe("c", "a")
        );
        assert_eq!(shortest_path(&g, "a", "c").unwrap().status, PathStatus::Found);
        assert_eq!(hotspots_json(&g, 0, 1)["analysis"]["complete"], false);
    }

    #[test]
    fn hotspots_are_all_ranked_and_a_cut_list_says_what_it_leaves_out() {
        let ids: Vec<String> = (0..61).map(|at| format!("p::f{at:02}")).collect();
        let symbols: Vec<(&str, SymbolKind)> =
            ids.iter().map(|id| (id.as_str(), SymbolKind::Fn)).collect();
        let mut g = graph_of(&symbols, &[]);
        g.symbols[60].cyclomatic = 7;
        g.symbols[60].fan_in = 2;
        g.symbols[60].lines = 9;
        // whatever the graph's own short list holds
        g.metrics.hotspots.clear();

        assert_eq!(hotspots(&g).len(), 61);
        let first = &hotspots(&g)[0];
        assert_eq!((first.symbol_id.as_str(), first.score), ("p::f60", 7 * 3 + 9 / 4));

        let text = format_hotspots(&g, 100);
        assert_eq!(text.lines().filter(|line| line.contains("src/p.ebe:")).count(), 61, "{text}");
        assert!(!text.contains("left out"), "{text}");
        assert!(text.contains("score = cc * (in + 1) + lines / 4"), "{text}");
        let text = format_hotspots(&g, 15);
        assert_eq!(text.lines().filter(|line| line.contains("src/p.ebe:")).count(), 15, "{text}");
        assert!(text.contains("showing 15 of 61 functions; 46 left out"), "{text}");

        let json = hotspots_json(&g, 0, 100);
        assert_eq!(
            (json["hotspots"].as_array().unwrap().len(), &json["total"], &json["truncated"]),
            (61, &json!(61), &json!(false))
        );
        let json = hotspots_json(&g, 50, 5);
        assert_eq!(json["hotspots"].as_array().unwrap().len(), 5);
        assert_eq!(
            (&json["total"], &json["offset"], &json["truncated"], &json["omitted"]),
            (&json!(61), &json!(50), &json!(true), &json!(6))
        );
    }
}
