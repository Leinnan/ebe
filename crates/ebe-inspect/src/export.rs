//! Machine-readable and diagram exports for `ebe inspect`: JSON, Mermaid, Graphviz DOT,
//! SCIP JSON, and Markdown PR review briefings.

use std::collections::{BTreeMap, HashSet};

use ebe_inspect_model::{
    CallKind, CfgEdgeKind, ChangeKind, ErrorFlowGraph, ErrorFlowKind, FunctionFlow, SemanticDiff,
    SymbolKind, SymbolNode, TypeEdgeKind, WorkspaceGraph,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DiagramLevel {
    #[default]
    Packages,
    Calls,
    Types,
}

fn mermaid_id(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('n');
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out == "n" {
        out.push_str("root");
    }
    out
}

fn escape_label(raw: &str) -> String {
    raw.replace('"', "'").replace('\n', " ")
}

fn pkg_name(path: &str) -> &str {
    if path.is_empty() { "root" } else { path }
}

/// Pretty JSON serialization of a `WorkspaceGraph`.
pub fn to_json(graph: &WorkspaceGraph) -> String {
    serde_json::to_string_pretty(graph).unwrap_or_else(|_| "{}".to_string())
}

/// What a diagram of calls shows, whatever it is drawn with.
struct CallDiagram<'a> {
    /// The functions and methods that are not tests, and the statics that calls go through,
    /// each with the number of its calls through closures and function pointers, which
    /// have no arrow as what they call is not known.
    nodes: Vec<(&'a SymbolNode, usize)>,
    edges: Vec<DiagramEdge<'a>>,
}

/// One arrow for all the edges from one node to another.
struct DiagramEdge<'a> {
    from: &'a str,
    to: &'a str,
    /// How many places in `from` the edges are at.
    sites: usize,
    /// None of them is a call written in `from` that runs `to` for certain: a call through
    /// a trait, an impl of a trait's method, a drop, a function used as a value, a static.
    dashed: bool,
}

fn call_diagram(graph: &WorkspaceGraph) -> CallDiagram<'_> {
    let through: HashSet<&str> = graph
        .call_edges
        .iter()
        .filter(|e| e.kind.followed())
        .flat_map(|e| [e.from.as_str(), e.to.as_str()])
        .collect();
    let nodes: Vec<&SymbolNode> = graph
        .symbols
        .iter()
        .filter(|sym| {
            !sym.is_test
                && match sym.kind {
                    SymbolKind::Fn | SymbolKind::Method | SymbolKind::ExternFn => true,
                    SymbolKind::Static => through.contains(sym.id.as_str()),
                    _ => false,
                }
        })
        .collect();
    let declared: HashSet<&str> = nodes.iter().map(|sym| sym.id.as_str()).collect();
    let mut indirect: BTreeMap<&str, usize> = BTreeMap::new();
    let mut edges: BTreeMap<(&str, &str), (usize, bool)> = BTreeMap::new();
    for edge in &graph.call_edges {
        if edge.kind == CallKind::ClosureOrDyn {
            *indirect.entry(edge.from.as_str()).or_default() += 1;
        }
        if !edge.kind.followed()
            || !declared.contains(edge.from.as_str())
            || !declared.contains(edge.to.as_str())
        {
            continue;
        }
        let certain = edge.kind.written_call() && !edge.kind.dispatched();
        let entry = edges.entry((edge.from.as_str(), edge.to.as_str())).or_insert((0, true));
        entry.0 += 1;
        entry.1 &= !certain;
    }
    CallDiagram {
        nodes: nodes
            .into_iter()
            .map(|sym| (sym, indirect.get(sym.id.as_str()).copied().unwrap_or(0)))
            .collect(),
        edges: edges
            .into_iter()
            .map(|((from, to), (sites, dashed))| DiagramEdge { from, to, sites, dashed })
            .collect(),
    }
}

/// Mermaid diagram export (`flowchart TD` for packages/calls, `classDiagram` for types).
pub fn to_mermaid(graph: &WorkspaceGraph, level: DiagramLevel) -> String {
    let mut out = String::new();
    match level {
        DiagramLevel::Packages => {
            out.push_str("flowchart TD\n");
            for pkg in &graph.packages {
                let id = mermaid_id(&pkg.path);
                let label =
                    format!("{} ({} files, {} syms)", pkg_name(&pkg.path), pkg.files, pkg.symbols);
                out.push_str(&format!("    {id}[\"{}\"]\n", escape_label(&label)));
                if pkg.in_cycle {
                    out.push_str(&format!("    style {id} stroke:#e11d48,stroke-width:2px\n"));
                }
            }
            for edge in &graph.package_edges {
                let from = mermaid_id(&edge.from);
                let to = mermaid_id(&edge.to);
                let arrow = if edge.violates_rule || edge.in_cycle { "-.->" } else { "-->" };
                let label = if edge.call_count > 0 {
                    format!("{} calls", edge.call_count)
                } else {
                    format!("{} imports", edge.import_count)
                };
                out.push_str(&format!("    {from} {arrow}|\"{label}\"| {to}\n"));
            }
        }
        DiagramLevel::Calls => {
            out.push_str("flowchart LR\n");
            let diagram = call_diagram(graph);
            for (sym, indirect) in &diagram.nodes {
                let id = mermaid_id(&sym.id);
                let label = match indirect {
                    0 => sym.qualified.clone(),
                    n => format!("{} ({n} indirect)", sym.qualified),
                };
                out.push_str(&format!("    {id}[\"{}\"]\n", escape_label(&label)));
            }
            for edge in &diagram.edges {
                let from = mermaid_id(edge.from);
                let to = mermaid_id(edge.to);
                let arrow = if edge.dashed { "-.->" } else { "-->" };
                match edge.sites {
                    1 => out.push_str(&format!("    {from} {arrow} {to}\n")),
                    n => out.push_str(&format!("    {from} {arrow}|\"{n}\"| {to}\n")),
                }
            }
        }
        DiagramLevel::Types => {
            out.push_str("classDiagram\n");
            for sym in &graph.symbols {
                if matches!(sym.kind, SymbolKind::Struct | SymbolKind::Enum | SymbolKind::Trait) {
                    let id = mermaid_id(&sym.id);
                    out.push_str(&format!(
                        "    class {id}[\"{}\"]\n",
                        escape_label(&sym.qualified)
                    ));
                }
            }
            for edge in &graph.type_edges {
                let from = mermaid_id(&edge.from);
                let to = mermaid_id(&edge.to);
                match edge.kind {
                    TypeEdgeKind::TraitImpl => {
                        out.push_str(&format!("    {to} <|.. {from} : impl\n"));
                    }
                    TypeEdgeKind::FieldContains | TypeEdgeKind::VariantContains => {
                        out.push_str(&format!(
                            "    {from} --> {to} : {}\n",
                            escape_label(&edge.label)
                        ));
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

/// Graphviz DOT export for packages, calls, or types.
pub fn to_dot(graph: &WorkspaceGraph, level: DiagramLevel) -> String {
    let mut out = String::from(
        "digraph ebe_inspect {\n    rankdir=TB;\n    node [shape=box, fontname=\"Helvetica\"];\n",
    );
    match level {
        DiagramLevel::Packages => {
            for pkg in &graph.packages {
                let color = if pkg.in_cycle { " color=\"#e11d48\" penwidth=2" } else { "" };
                out.push_str(&format!(
                    "    \"{}\" [label=\"{}\\n{} files · {} syms\"{}];\n",
                    escape_label(pkg_name(&pkg.path)),
                    escape_label(pkg_name(&pkg.path)),
                    pkg.files,
                    pkg.symbols,
                    color
                ));
            }
            for edge in &graph.package_edges {
                let style = if edge.violates_rule || edge.in_cycle {
                    " color=\"#e11d48\" style=dashed"
                } else {
                    ""
                };
                out.push_str(&format!(
                    "    \"{}\" -> \"{}\" [label=\"{}c/{}i\"{}];\n",
                    escape_label(pkg_name(&edge.from)),
                    escape_label(pkg_name(&edge.to)),
                    edge.call_count,
                    edge.import_count,
                    style
                ));
            }
        }
        DiagramLevel::Calls => {
            let diagram = call_diagram(graph);
            for (sym, indirect) in &diagram.nodes {
                let indirect = match indirect {
                    0 => String::new(),
                    n => format!("\\n{n} indirect"),
                };
                // a static has no complexity
                let cc = match sym.kind {
                    SymbolKind::Static => String::new(),
                    _ => format!("\\ncc={}", sym.cyclomatic),
                };
                out.push_str(&format!(
                    "    \"{}\" [label=\"{}{cc}{indirect}\"];\n",
                    escape_label(&sym.id),
                    escape_label(&sym.qualified),
                ));
            }
            for edge in &diagram.edges {
                let mut attributes = Vec::new();
                if edge.sites > 1 {
                    attributes.push(format!("label=\"{}\"", edge.sites));
                }
                if edge.dashed {
                    attributes.push("style=dashed".to_string());
                }
                let attributes = if attributes.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", attributes.join(" "))
                };
                out.push_str(&format!(
                    "    \"{}\" -> \"{}\"{attributes};\n",
                    escape_label(edge.from),
                    escape_label(edge.to)
                ));
            }
        }
        DiagramLevel::Types => {
            for sym in &graph.symbols {
                if matches!(sym.kind, SymbolKind::Struct | SymbolKind::Enum | SymbolKind::Trait) {
                    out.push_str(&format!(
                        "    \"{}\" [label=\"{}\"];\n",
                        escape_label(&sym.id),
                        escape_label(&sym.qualified)
                    ));
                }
            }
            for edge in &graph.type_edges {
                if matches!(
                    edge.kind,
                    TypeEdgeKind::FieldContains
                        | TypeEdgeKind::VariantContains
                        | TypeEdgeKind::TraitImpl
                ) {
                    out.push_str(&format!(
                        "    \"{}\" -> \"{}\" [label=\"{}\"];\n",
                        escape_label(&edge.from),
                        escape_label(&edge.to),
                        escape_label(&edge.label)
                    ));
                }
            }
        }
    }
    out.push_str("}\n");
    out
}

/// SCIP-compatible structured JSON index (`metadata`, `documents` with `occurrences` & `symbols`).
pub fn to_scip_json(graph: &WorkspaceGraph) -> String {
    let mut docs_map: BTreeMap<&str, (Vec<serde_json::Value>, Vec<serde_json::Value>)> =
        BTreeMap::new();
    for f in &graph.files {
        docs_map.entry(f.path.as_str()).or_default();
    }
    for sym in &graph.symbols {
        let scip_sym = format!("scip-ebe local {} {} .", graph.name, sym.id.replace("::", "/"));
        let entry = docs_map.entry(sym.file.as_str()).or_default();
        entry.1.push(serde_json::json!({
            "symbol": scip_sym,
            "documentation": sym.doc.iter().cloned().collect::<Vec<_>>(),
            "signature_documentation": { "text": sym.signature },
            "kind": format!("{:?}", sym.kind),
        }));
    }
    for occ in &graph.occurrences {
        let scip_sym =
            format!("scip-ebe local {} {} .", graph.name, occ.symbol_id.replace("::", "/"));
        let entry = docs_map.entry(occ.file.as_str()).or_default();
        // SCIP range uses 0-based lines/columns: [start_line, start_col, end_line, end_col]
        let range = if occ.line == occ.end_line {
            vec![occ.line.saturating_sub(1), occ.col, occ.end_col]
        } else {
            vec![occ.line.saturating_sub(1), occ.col, occ.end_line.saturating_sub(1), occ.end_col]
        };
        entry.0.push(serde_json::json!({
            "range": range,
            "symbol": scip_sym,
            "symbol_roles": if occ.is_definition { 1 } else { 0 },
        }));
    }
    let documents: Vec<serde_json::Value> = docs_map
        .into_iter()
        .map(|(path, (occurrences, symbols))| {
            serde_json::json!({
                "language": "ebe",
                "relative_path": path,
                "occurrences": occurrences,
                "symbols": symbols,
            })
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::json!({
        "metadata": {
            "version": 0,
            "tool_info": { "name": "ebe-inspect", "version": env!("CARGO_PKG_VERSION") },
            "project_root": graph.name,
            "text_document_encoding": "UTF8"
        },
        "documents": documents
    }))
    .unwrap_or_else(|_| "{}".to_string())
}

/// Render a `FunctionFlow` CFG as a Mermaid flowchart.
pub fn flow_to_mermaid(flow: &FunctionFlow) -> String {
    let mut out = String::from("flowchart TD\n");
    for block in &flow.blocks {
        let mut label = format!("bb{} (L{}-L{})", block.id, block.start_line, block.end_line);
        if block.is_loop_header {
            label.push_str(" [loop]");
        }
        if block.is_cleanup {
            label.push_str(" [drop]");
        }
        if !block.terminator.is_empty() {
            label.push_str(&format!(" · {}", block.terminator));
        }
        out.push_str(&format!("    bb{}[\"{}\"]\n", block.id, escape_label(&label)));
    }
    for edge in &flow.edges {
        let arrow = match edge.kind {
            CfgEdgeKind::LoopBack => "==>",
            CfgEdgeKind::DropCleanup => "-.->",
            _ => "-->",
        };
        if edge.label.is_empty() {
            out.push_str(&format!("    bb{} {arrow} bb{}\n", edge.from, edge.to));
        } else {
            out.push_str(&format!(
                "    bb{} {arrow}|\"{}\"| bb{}\n",
                edge.from,
                escape_label(&edge.label),
                edge.to
            ));
        }
    }
    out
}

/// Render an `ErrorFlowGraph` as a Mermaid flowchart.
pub fn error_flow_to_mermaid(graph: &ErrorFlowGraph) -> String {
    let mut out = String::from("flowchart LR\n");
    for node in &graph.nodes {
        let id = mermaid_id(&node.symbol_id);
        out.push_str(&format!(
            "    {id}[\"{} ({})\"]\n",
            escape_label(&node.qualified),
            escape_label(&node.error_type)
        ));
    }
    for edge in &graph.edges {
        let from = mermaid_id(&edge.from);
        let to = mermaid_id(&edge.to);
        let label = match edge.kind {
            ErrorFlowKind::Constructs => format!("Err({}) L{}", edge.error_type, edge.line),
            ErrorFlowKind::Propagates => match &edge.into {
                Some(into) => format!("? ({} into {into}) L{}", edge.error_type, edge.line),
                None => format!("? ({}) L{}", edge.error_type, edge.line),
            },
            ErrorFlowKind::Handles => format!("handles L{}", edge.line),
            ErrorFlowKind::Discards => format!("discards L{}", edge.line),
            ErrorFlowKind::Unresolved => format!("unresolved L{}", edge.line),
        };
        let arrow = match edge.kind {
            ErrorFlowKind::Handles => "-.->",
            _ => "-->",
        };
        out.push_str(&format!("    {from} {arrow}|\"{}\"| {to}\n", escape_label(&label)));
    }
    out
}

/// Generate a PR-ready Markdown semantic diff & review briefing.
pub fn diff_to_markdown(diff: &SemanticDiff) -> String {
    let mut out = format!("# Semantic Diff: `{}` -> `{}`\n\n", diff.base_ref, diff.head_ref);
    out.push_str(&format!(
        "Base commit `{}`, saved revision `{}`, scope `{:?}`. Impact follows direct calls and calls through traits, to every impl, in both snapshots ({} indirect call sites of closures and function pointers across both snapshots are not followed).\n\n",
        diff.base_commit.as_deref().unwrap_or(&diff.base_ref), diff.head_revision, diff.scope, diff.unresolved_calls
    ));
    let meaningful: Vec<_> =
        diff.symbol_changes.iter().filter(|c| c.change != ChangeKind::CosmeticOnly).collect();
    out.push_str(&format!(
        "- **Changed symbols**: {} ({} cosmetic-only collapsed)\n- **Blast radius (unchanged callers affected)**: {}\n- **New package edges**: {} | **Removed**: {}\n- **New rule violations**: {}\n\n",
        meaningful.len(),
        diff.cosmetic_collapsed,
        diff.blast_radius.len(),
        diff.new_package_edges.len(),
        diff.removed_package_edges.len(),
        diff.new_violations.len(),
    ));

    if !diff.new_violations.is_empty() {
        out.push_str("## New Architecture Violations\n\n");
        for v in &diff.new_violations {
            out.push_str(&format!("- **[{}]** {}\n", v.rule, v.message));
        }
        out.push('\n');
    }

    if !diff.review_clusters.is_empty() {
        out.push_str("## Suggested Review Order\n\n");
        out.push_str("Priority: 1 for each changed symbol, 5 for each changed signature, 10 for each symbol that adds `unchecked` code, 15 for each new rule violation, 2 for each unchanged function that reaches the change.\n\n");
        for (i, cl) in diff.review_clusters.iter().enumerate() {
            out.push_str(&format!(
                "{}. **{}** — {} (priority {})\n",
                i + 1,
                cl.title,
                cl.reasons.join(", "),
                cl.priority
            ));
            for sym in &cl.symbols {
                out.push_str(&format!("   - `{sym}`\n"));
            }
        }
        out.push('\n');
    }

    if !meaningful.is_empty() {
        out.push_str(
            "## Symbol Changes\n\n| Change | Symbol | Location | Notes |\n|---|---|---|---|\n",
        );
        for ch in &meaningful {
            let tag = match ch.change {
                ChangeKind::Added => "Added",
                ChangeKind::Removed => "Removed",
                ChangeKind::SignatureChanged => "Signature",
                ChangeKind::BehaviorChanged => "Behavior",
                ChangeKind::CosmeticOnly => "Cosmetic",
            };
            let mut notes = Vec::new();
            if ch.added_unchecked {
                notes.push("added `unchecked`".to_string());
            }
            if ch.complexity_delta != 0 {
                notes.push(format!("cc {:+}", ch.complexity_delta));
            }
            if !ch.added_calls.is_empty() {
                notes.push(format!("+{} calls", ch.added_calls.len()));
            }
            if !ch.removed_calls.is_empty() {
                notes.push(format!("-{} calls", ch.removed_calls.len()));
            }
            out.push_str(&format!(
                "| {tag} | `{}` | `{}:{}` | {} |\n",
                ch.qualified,
                ch.file,
                ch.line,
                notes.join(", ")
            ));
        }
        out.push('\n');
    }

    if !diff.blast_radius.is_empty() {
        out.push_str("## Transitive Blast Radius (Top 20)\n\n");
        for b in diff.blast_radius.iter().take(20) {
            out.push_str(&format!(
                "- (hop {}) `{}` at `{}:{}` via `{}` ({})\n",
                b.distance,
                b.qualified,
                b.file,
                b.line,
                b.via.join(" <- "),
                b.via_revision
            ));
        }
        out.push('\n');
    }

    if !diff.new_package_edges.is_empty() || !diff.removed_package_edges.is_empty() {
        out.push_str("## Package Dependency Delta\n\n```mermaid\nflowchart TD\n");
        for e in &diff.new_package_edges {
            out.push_str(&format!(
                "    {} -->|\"+new\"| {}\n",
                mermaid_id(&e.from),
                mermaid_id(&e.to)
            ));
        }
        for e in &diff.removed_package_edges {
            out.push_str(&format!(
                "    {} -.->|\"-removed\"| {}\n",
                mermaid_id(&e.from),
                mermaid_id(&e.to)
            ));
        }
        out.push_str("```\n");
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ebe_inspect_model::{PackageEdge, PackageNode, SymbolNode};

    #[test]
    fn exports_mermaid_dot_and_scip() {
        let graph = WorkspaceGraph {
            name: "sample".into(),
            packages: vec![
                PackageNode {
                    path: "".into(),
                    owner: "".into(),
                    files: 1,
                    symbols: 1,
                    lines: 10,
                    total_complexity: 1,
                    max_complexity: 1,
                    fan_in: 0,
                    fan_out: 1,
                    layer: 1,
                    in_cycle: false,
                    has_unchecked: false,
                    doc: None,
                },
                PackageNode {
                    path: "store".into(),
                    owner: "".into(),
                    files: 1,
                    symbols: 1,
                    lines: 20,
                    total_complexity: 2,
                    max_complexity: 2,
                    fan_in: 1,
                    fan_out: 0,
                    layer: 0,
                    in_cycle: false,
                    has_unchecked: false,
                    doc: None,
                },
            ],
            package_edges: vec![PackageEdge {
                from: "".into(),
                to: "store".into(),
                import_count: 1,
                call_count: 2,
                in_cycle: false,
                violates_rule: false,
            }],
            symbols: vec![SymbolNode {
                id: "store::add".into(),
                name: "add".into(),
                qualified: "store::add".into(),
                kind: SymbolKind::Fn,
                package: "store".into(),
                file: "src/store/store.ebe".into(),
                start_line: 3,
                end_line: 9,
                span: (10, 40),
                is_pub: true,
                signature: "pub fn add()".into(),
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
                lines: 7,
                blocks: 2,
                cyclomatic: 2,
                fan_in: 1,
                fan_out: 0,
                mir_hash: Some("deadbeef".into()),
                identifier_span: (0, 0),
            }],
            ..WorkspaceGraph::default()
        };

        let mm = to_mermaid(&graph, DiagramLevel::Packages);
        assert!(mm.contains("flowchart TD"));
        assert!(mm.contains("2 calls"));

        let dot = to_dot(&graph, DiagramLevel::Packages);
        assert!(dot.contains("digraph ebe_inspect"));
        assert!(dot.contains("\"root\" -> \"store\""));

        let scip = to_scip_json(&graph);
        assert!(scip.contains("scip-ebe"));
        assert!(scip.contains("store/add"));
    }
}
