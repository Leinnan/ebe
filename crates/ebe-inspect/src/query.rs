//! Graph queries (`callers`, `callees`, `path`) and human-readable CLI formatters.

use std::collections::{HashMap, HashSet, VecDeque};

use ebe_inspect_model::{
    CallEdge, CallKind, ChangeKind, ErrorFlowGraph, ErrorFlowKind, FunctionFlow, SemanticDiff, SymbolNode,
    TraceReport, WorkspaceGraph,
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
}

/// Resolve a query (`id`, `qualified`, suffix `::name`, or bare `name`) against `graph.symbols`.
pub fn resolve_symbol<'a>(graph: &'a WorkspaceGraph, query: &str) -> Result<&'a SymbolNode, String> {
    let q = query.trim();
    if let Some(s) = graph.symbols.iter().find(|s| s.id == q || s.qualified == q) {
        return Ok(s);
    }
    let suffix = format!("::{q}");
    let matches: Vec<&SymbolNode> = graph
        .symbols
        .iter()
        .filter(|s| s.id.ends_with(&suffix) || s.qualified.ends_with(&suffix) || s.name == q)
        .collect();
    match matches.len() {
        0 => Err(format!("no symbol matching `{q}`")),
        1 => Ok(matches[0]),
        _ => {
            let non_test: Vec<&SymbolNode> = matches.iter().copied().filter(|s| !s.is_test).collect();
            if non_test.len() == 1 {
                return Ok(non_test[0]);
            }
            let names: Vec<&str> = matches.iter().take(8).map(|s| s.id.as_str()).collect();
            Err(format!("ambiguous symbol `{q}`; candidates: {}", names.join(", ")))
        }
    }
}

/// Transitive callers of `query` up to `max_depth` hops.
pub fn callers(
    graph: &WorkspaceGraph,
    query: &str,
    max_depth: usize,
) -> Result<(String, Vec<CallNeighbor>), String> {
    let target = resolve_symbol(graph, query)?;
    let sym_map: HashMap<&str, &SymbolNode> =
        graph.symbols.iter().map(|s| (s.id.as_str(), s)).collect();
    let mut rev: HashMap<&str, Vec<&CallEdge>> = HashMap::new();
    for e in &graph.call_edges {
        if matches!(e.kind, CallKind::Direct | CallKind::TraitDispatch | CallKind::ExternC) {
            rev.entry(e.to.as_str()).or_default().push(e);
        }
    }
    let mut visited = HashSet::from([target.id.as_str()]);
    let mut queue = VecDeque::from([(target.id.as_str(), 0usize)]);
    let mut out = Vec::new();
    while let Some((cur, depth)) = queue.pop_front() {
        if depth >= max_depth {
            continue;
        }
        if let Some(list) = rev.get(cur) {
            for e in list {
                let (caller, kind, file, line) = (e.from.as_str(), e.kind, e.file.as_str(), e.line);
                let (in_loop, conditional) = (e.loop_depth > 0, e.conditional);
                if visited.insert(caller) {
                    let qual = sym_map.get(caller).map_or(caller, |s| s.qualified.as_str());
                    out.push(CallNeighbor {
                        symbol_id: caller.to_string(),
                        qualified: qual.to_string(),
                        file: file.to_string(),
                        line,
                        depth: depth + 1,
                        kind,
                        in_loop,
                        conditional,
                    });
                    queue.push_back((caller, depth + 1));
                }
            }
        }
    }
    out.sort_by(|a, b| a.depth.cmp(&b.depth).then_with(|| a.symbol_id.cmp(&b.symbol_id)));
    Ok((target.id.clone(), out))
}

/// Transitive callees of `query` up to `max_depth` hops.
pub fn callees(
    graph: &WorkspaceGraph,
    query: &str,
    max_depth: usize,
) -> Result<(String, Vec<CallNeighbor>), String> {
    let target = resolve_symbol(graph, query)?;
    let sym_map: HashMap<&str, &SymbolNode> =
        graph.symbols.iter().map(|s| (s.id.as_str(), s)).collect();
    let mut fwd: HashMap<&str, Vec<&CallEdge>> = HashMap::new();
    for e in &graph.call_edges {
        if matches!(e.kind, CallKind::Direct | CallKind::TraitDispatch | CallKind::ExternC) {
            fwd.entry(e.from.as_str()).or_default().push(e);
        }
    }
    let mut visited = HashSet::from([target.id.as_str()]);
    let mut queue = VecDeque::from([(target.id.as_str(), 0usize)]);
    let mut out = Vec::new();
    while let Some((cur, depth)) = queue.pop_front() {
        if depth >= max_depth {
            continue;
        }
        if let Some(list) = fwd.get(cur) {
            for e in list {
                let (callee, kind, file, line) = (e.to.as_str(), e.kind, e.file.as_str(), e.line);
                let (in_loop, conditional) = (e.loop_depth > 0, e.conditional);
                if visited.insert(callee) {
                    let (qual, cfile, cline) = sym_map.get(callee).map_or(
                        (callee, file, line),
                        |s| (s.qualified.as_str(), s.file.as_str(), s.start_line),
                    );
                    out.push(CallNeighbor {
                        symbol_id: callee.to_string(),
                        qualified: qual.to_string(),
                        file: cfile.to_string(),
                        line: cline,
                        depth: depth + 1,
                        kind,
                        in_loop,
                        conditional,
                    });
                    queue.push_back((callee, depth + 1));
                }
            }
        }
    }
    out.sort_by(|a, b| a.depth.cmp(&b.depth).then_with(|| a.symbol_id.cmp(&b.symbol_id)));
    Ok((target.id.clone(), out))
}

/// Shortest directed call path between two symbols (BFS).
pub fn shortest_path(
    graph: &WorkspaceGraph,
    from_query: &str,
    to_query: &str,
) -> Result<Option<Vec<String>>, String> {
    let start = resolve_symbol(graph, from_query)?;
    let goal = resolve_symbol(graph, to_query)?;
    if start.id == goal.id {
        return Ok(Some(vec![start.id.clone()]));
    }
    let mut fwd: HashMap<&str, Vec<&str>> = HashMap::new();
    for e in &graph.call_edges {
        if matches!(e.kind, CallKind::Direct | CallKind::TraitDispatch | CallKind::ExternC) {
            fwd.entry(e.from.as_str()).or_default().push(e.to.as_str());
        }
    }
    let mut visited = HashSet::from([start.id.as_str()]);
    let mut parent: HashMap<&str, &str> = HashMap::new();
    let mut queue = VecDeque::from([start.id.as_str()]);
    while let Some(cur) = queue.pop_front() {
        if let Some(nbrs) = fwd.get(cur) {
            for &next in nbrs {
                if visited.insert(next) {
                    parent.insert(next, cur);
                    if next == goal.id.as_str() {
                        let mut path = vec![next.to_string()];
                        let mut p = cur;
                        while let Some(&prev) = parent.get(p) {
                            path.push(p.to_string());
                            p = prev;
                        }
                        path.push(start.id.clone());
                        path.reverse();
                        return Ok(Some(path));
                    }
                    queue.push_back(next);
                }
            }
        }
    }
    Ok(None)
}

pub fn format_hotspots(graph: &WorkspaceGraph, limit: usize) -> String {
    let mut out = format!(
        "Hotspots in {} ({} packages, {} files, {} functions, {} cycles):\n",
        graph.name,
        graph.metrics.package_count,
        graph.metrics.file_count,
        graph.metrics.function_count,
        graph.metrics.cycle_count
    );
    out.push_str(&format!(
        "{:>5}  {:>4}  {:>4}  {:>4}  {:>5}  {:<36}  location\n",
        "score", "cc", "in", "out", "lines", "symbol"
    ));
    for h in graph.metrics.hotspots.iter().take(limit) {
        out.push_str(&format!(
            "{:>5}  {:>4}  {:>4}  {:>4}  {:>5}  {:<36}  {}:{}\n",
            h.score, h.cyclomatic, h.fan_in, h.fan_out, h.lines, h.qualified, h.file, h.start_line
        ));
    }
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
            out.push_str(&format!("  {}:{}: {}\n", diagnostic.file, diagnostic.line, diagnostic.message));
        }
    }
    if graph.analysis.active_rules.is_empty() {
        out.push_str("No architecture rules configured.\n");
    } else {
        out.push_str(&format!("Active rules: {}\n", graph.analysis.active_rules.join(", ")));
    }
    out.push_str(&format!(
        "{} package(s), {} cycle(s), {} observed rule violation(s)\n",
        graph.metrics.package_count, graph.metrics.cycle_count, graph.violations.len()
    ));
    for v in &graph.violations {
        let loc = match (&v.file, v.line) {
            (Some(f), Some(l)) => format!(" ({f}:{l})"),
            _ => String::new(),
        };
        out.push_str(&format!("  [{}] {}{loc}\n", v.rule, v.message));
    }
    out
}

pub fn format_diff_pretty(diff: &SemanticDiff) -> String {
    let mut out = format!("Semantic diff: {} -> {}\n", diff.base_ref, diff.head_ref);
    out.push_str(&format!("  Base commit {}, saved revision {}, scope {:?}\n",
        diff.base_commit.as_deref().unwrap_or(&diff.base_ref), diff.head_revision, diff.scope));
    out.push_str(&format!("  Impact follows resolved static calls in both snapshots ({} indirect or trait-dispatch sites across both snapshots).\n",
        diff.unresolved_calls));
    let meaningful: Vec<_> = diff
        .symbol_changes
        .iter()
        .filter(|c| c.change != ChangeKind::CosmeticOnly)
        .collect();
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
        let flag_s = if flags.is_empty() { String::new() } else { format!(" [{}]", flags.join(",")) };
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
        graph.nodes.len(),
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
        out.push_str(&format!(
            "  {} {verb} {} ({}, L{})\n",
            e.from, e.to, e.error_type, e.line
        ));
    }
    out
}

pub fn format_trace_pretty(report: &TraceReport) -> String {
    format_trace_pretty_with_regions(report, std::iter::empty())
}

pub fn format_trace_pretty_with_regions<'a>(report: &TraceReport, regions: impl Iterator<Item = &'a ebe_inspect_model::TraceRegion>) -> String {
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
        let duration = stats.median_duration_ns.map_or("—".into(), |ns| format!("{:.3} ms", ns as f64 / 1e6));
        out.push_str(&format!("    {name}  {} complete / {} frames, median {duration}", stats.complete_frames, stats.frames));
        if let Some(m) = stats.median_memory {
            out.push_str(&format!(
                ", {} B live, {} B peak, {} B allocated, {} allocations ({} measured)",
                m.live_bytes, m.peak_bytes, m.allocated_bytes, m.allocations, stats.measured_frames
            ));
        }
        out.push('\n');
    };
    for segment in &report.frame_segments {
        out.push_str(&format!("\nFrame streams in process {} (segment {})\n", segment.process_id, segment.segment));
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
                "  ".repeat(region.depth.min(16)), region.name, (region.end_ns - region.start_ns) as f64 / 1e6,
                if region.complete { "" } else { " (incomplete)" }, region.segment,
            ));
            if region.streams.is_empty() {
                out.push_str("    No frame samples\n");
            }
            for stats in &region.streams {
                let name = report.frame_segments.iter().find(|s| s.segment == region.segment)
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
mod tests {
    use super::*;
    use ebe_inspect_model::{CallEdge, SymbolKind};

    fn test_graph() -> WorkspaceGraph {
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
                CallEdge { from: "p::a".into(), to: "p::b".into(), kind: CallKind::Direct, file: "src/p.ebe".into(), line: 2, span: (0, 0), loop_depth: 0, conditional: false, in_closure: false },
                CallEdge { from: "p::b".into(), to: "p::c".into(), kind: CallKind::Direct, file: "src/p.ebe".into(), line: 4, span: (0, 0), loop_depth: 0, conditional: false, in_closure: false },
            ],
            ..WorkspaceGraph::default()
        }
    }

    #[test]
    fn callers_callees_and_shortest_path() {
        let g = test_graph();
        let (_, c_callers) = callers(&g, "c", 3).unwrap();
        assert_eq!(c_callers.len(), 2);
        assert_eq!(c_callers[0].symbol_id, "p::b");
        assert_eq!(c_callers[1].symbol_id, "p::a");

        let (_, a_callees) = callees(&g, "a", 1).unwrap();
        assert_eq!(a_callees.len(), 1);
        assert_eq!(a_callees[0].symbol_id, "p::b");

        let path = shortest_path(&g, "a", "c").unwrap().unwrap();
        assert_eq!(path, vec!["p::a", "p::b", "p::c"]);
    }
}
