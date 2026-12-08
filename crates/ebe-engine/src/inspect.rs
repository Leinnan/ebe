//! Compiler-backed semantic code inspection: workspace graphs, call & type graphs,
//! Tarjan SCC cycle detection, `[inspect.rules]` boundary checking, structured function
//! flows, dataflow slicing, and `Result`/`Option` error propagation graphs.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use ebe_inspect_model::{
    AnalysisDiagnostic, AnalysisStatus, CallEdge, CallKind, EntryKind, EntryPoint, ErrorFlowEdge, ErrorFlowGraph, ErrorFlowKind, ErrorFlowNode, FileNode,
    FunctionFlow, HotspotEntry, InspectScope, PackageEdge, PackageNode, RuleViolation,
    SliceDirection, SliceResult, SymbolKind, SymbolNode, SymbolOccurrence, TypeEdge, TypeEdgeKind,
    WorkspaceGraph, WorkspaceMetrics,
};
use ebe_mir as mir;
use ebe_mir::inspect::{body_error_events, cyclomatic_complexity, fallible_error_type, function_flow, slice_local};
use ebe_mir::mono::needs_drop;
use ebe_sema::Symbol;
use ebe_sema::scope::{AdtKind, Env, HeadKey, PackageScope, head_key, is_core_package};
use ebe_sema::ty::{DefId, FileId, Ty};
use serde::{Deserialize, Serialize};

use crate::{Engine, Session, View};

/// `[inspect]` section in `ebe.toml`.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InspectConfig {
    #[serde(default)]
    pub rules: InspectRules,
}

/// `[inspect.rules]` architectural boundary and complexity limits.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InspectRules {
    /// Fail `ebe inspect check` if any cycle exists between packages.
    #[serde(default)]
    pub no_package_cycles: bool,
    /// Fail `ebe inspect check` if any function exceeds this cyclomatic complexity.
    #[serde(default)]
    pub max_function_complexity: Option<usize>,
    /// Forbidden package dependency rules (`[[inspect.rules.deny]]`).
    #[serde(default)]
    pub deny: Vec<DenyRule>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DenyRule {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub reason: Option<String>,
}

/// Glob matcher for package paths (`game/logic/**`, `core/*`, `render::*`).
/// Normalises `::` to `/` so either Ebe module syntax or directory syntax works.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let pat = pattern.replace("::", "/");
    let pat = pat.trim_matches('/');
    let txt = text.replace("::", "/");
    let txt = txt.trim_matches('/');
    if pat == "**" || pat == "*" && !txt.contains('/') {
        return true;
    }
    let p_segs: Vec<&str> = if pat.is_empty() { vec![""] } else { pat.split('/').collect() };
    let t_segs: Vec<&str> = if txt.is_empty() { vec![""] } else { txt.split('/').collect() };
    glob_segs(&p_segs, &t_segs)
}

fn glob_segs(pat: &[&str], txt: &[&str]) -> bool {
    match (pat.first(), txt.first()) {
        (None, None) => true,
        (Some(&"**"), _) => {
            glob_segs(&pat[1..], txt) || (!txt.is_empty() && glob_segs(pat, &txt[1..]))
        }
        (Some(_), None) | (None, Some(_)) => false,
        (Some(p), Some(t)) => glob_part(p, t) && glob_segs(&pat[1..], &txt[1..]),
    }
}

fn glob_part(pat: &str, txt: &str) -> bool {
    let (p, t) = (pat.as_bytes(), txt.as_bytes());
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_p, mut star_t) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star_p = Some(pi);
            pi += 1;
            star_t = ti;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

struct LineIndex {
    starts: Vec<u32>,
    lines: usize,
}

impl LineIndex {
    fn new(text: &str) -> Self {
        let mut starts = vec![0u32];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                starts.push((i + 1) as u32);
            }
        }
        let lines = text.lines().count();
        LineIndex { starts, lines }
    }

    fn line_of(&self, offset: u32) -> u32 {
        let idx = self.starts.partition_point(|&s| s <= offset);
        idx.max(1) as u32
    }

    fn line_col(&self, offset: u32) -> (u32, u32) {
        let idx = self.starts.partition_point(|&s| s <= offset).saturating_sub(1);
        let line = (idx + 1) as u32;
        let col = offset.saturating_sub(self.starts[idx]);
        (line, col)
    }
}

fn pkg_label(pkg: &str) -> &str {
    if pkg.is_empty() { "root" } else { pkg }
}

fn pkg_prefix(pkg: &str) -> String {
    if pkg.is_empty() { "root".to_string() } else { pkg.replace('/', "::") }
}

fn collect_adt_refs(ty: &Ty, out: &mut BTreeSet<DefId>) {
    match ty {
        Ty::Adt(id, args) => {
            out.insert(*id);
            for a in args {
                collect_adt_refs(a, out);
            }
        }
        Ty::Ref(inner, _) | Ty::Ptr(inner) | Ty::Slice(inner, _) | Ty::Array(inner, _) => {
            collect_adt_refs(inner, out);
        }
        Ty::FnPtr(params, ret) => {
            for p in params {
                collect_adt_refs(p, out);
            }
            collect_adt_refs(ret, out);
        }
        Ty::Dyn(dyn_ty) => {
            out.insert(dyn_ty.trait_ref.trait_id);
            for a in &dyn_ty.trait_ref.args {
                collect_adt_refs(a, out);
            }
            for a in &dyn_ty.assoc {
                collect_adt_refs(a, out);
            }
        }
        Ty::Proj(proj) => {
            collect_adt_refs(&proj.self_ty, out);
            out.insert(proj.trait_ref.trait_id);
            for a in &proj.trait_ref.args {
                collect_adt_refs(a, out);
            }
        }
        _ => {}
    }
}

/// The programs of the project, in the order a viewer offers them: the root package's
/// `main` (primary), the `main` of each `[bin.<name>]` package by name, then `#[export]`
/// functions. `mains` maps a package path to the id of its top-level `fn main`.
fn entry_points(
    bins: &BTreeMap<String, crate::workspace::Bin>,
    mains: &HashMap<String, String>,
    mut exports: Vec<String>,
) -> Vec<EntryPoint> {
    let mut entries: Vec<EntryPoint> = Vec::new();
    if let Some(id) = mains.get("") {
        entries.push(EntryPoint { symbol_id: id.clone(), kind: EntryKind::Main, primary: false });
    }
    for (name, bin) in bins {
        let package = bin.package.as_deref().unwrap_or("").replace("::", "/");
        if let Some(id) = mains.get(package.trim_matches('/'))
            && !entries.iter().any(|entry| &entry.symbol_id == id)
        {
            entries.push(EntryPoint { symbol_id: id.clone(), kind: EntryKind::Bin { name: name.clone() }, primary: false });
        }
    }
    exports.sort();
    for id in exports {
        if !entries.iter().any(|entry| entry.symbol_id == id) {
            entries.push(EntryPoint { symbol_id: id, kind: EntryKind::Export, primary: false });
        }
    }
    if let Some(first) = entries.first_mut() {
        first.primary = true;
    }
    entries
}

/// Build deterministic, position-independent stable semantic IDs for all definitions in `env`.
pub(crate) fn build_symbol_ids(env: &Env) -> HashMap<DefId, (String, String)> {
    let mut raw: Vec<(DefId, String, String)> = Vec::new();
    for scope in env.scopes() {
        let prefix = pkg_prefix(&scope.path);
        for (&id, adt) in &scope.adts {
            let q = format!("{prefix}::{}", adt.name);
            raw.push((id, q.clone(), q));
        }
        for (&id, tr) in &scope.traits {
            let q = format!("{prefix}::{}", tr.name);
            raw.push((id, q.clone(), q));
        }
        for (&id, sig) in &scope.fns {
            let base = if let Some(parent) = sig.parent.and_then(|p| env.adt(p)) {
                if let Some(tr_id) = sig.trait_decl.or_else(|| {
                    sig.trait_impl.and_then(|imp| scope.impls.get(&imp).map(|i| i.trait_ref.trait_id))
                }) && let Some(tr) = env.trait_def(tr_id)
                {
                    format!("{prefix}::{}::{}::{}", parent.name, tr.name, sig.name)
                } else {
                    format!("{prefix}::{}::{}", parent.name, sig.name)
                }
            } else if let Some(prim) = &sig.prim_self {
                format!("{prefix}::{}::{}", env.display(prim, &[]), sig.name)
            } else if let Some(tr_id) = sig.trait_decl
                && let Some(tr) = env.trait_def(tr_id)
            {
                format!("{prefix}::{}::{}", tr.name, sig.name)
            } else {
                format!("{prefix}::{}", sig.name)
            };
            let qualified = base.strip_prefix("root::").unwrap_or(&base).to_string();
            raw.push((id, base, qualified));
        }
        for (&id, c) in &scope.consts {
            let q = format!("{prefix}::{}", c.name);
            raw.push((id, q.clone(), q));
        }
        for (&id, s) in &scope.statics {
            let q = format!("{prefix}::{}", s.name);
            raw.push((id, q.clone(), q));
        }
        for (&id, a) in &scope.aliases {
            let q = format!("{prefix}::{}", a.name);
            raw.push((id, q.clone(), q));
        }
    }
    raw.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));

    let mut counts: HashMap<String, usize> = HashMap::new();
    for (_, base, _) in &raw {
        *counts.entry(base.clone()).or_insert(0) += 1;
    }
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut map = HashMap::with_capacity(raw.len());
    for (id, base, qualified) in raw {
        let total = counts[&base];
        let stable = if total == 1 {
            base
        } else {
            let ord = seen.entry(base.clone()).or_insert(0);
            let s = format!("{base}#{ord}");
            *ord += 1;
            s
        };
        let q = qualified.strip_prefix("root::").unwrap_or(&qualified).to_string();
        map.insert(id, (stable, q));
    }
    map
}

/// Tarjan's strongly connected components algorithm on a directed package graph.
fn tarjan_scc(nodes: &[String], edges: &[(String, String)]) -> Vec<Vec<String>> {
    let mut adj: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for n in nodes {
        adj.entry(n.as_str()).or_default();
    }
    for (from, to) in edges {
        adj.entry(from.as_str()).or_default().push(to.as_str());
    }
    struct State<'a> {
        index: usize,
        indices: HashMap<&'a str, usize>,
        lowlink: HashMap<&'a str, usize>,
        stack: Vec<&'a str>,
        on_stack: HashSet<&'a str>,
        sccs: Vec<Vec<String>>,
    }
    fn strongconnect<'a>(
        v: &'a str,
        adj: &BTreeMap<&'a str, Vec<&'a str>>,
        st: &mut State<'a>,
    ) {
        st.indices.insert(v, st.index);
        st.lowlink.insert(v, st.index);
        st.index += 1;
        st.stack.push(v);
        st.on_stack.insert(v);
        if let Some(neighbors) = adj.get(v) {
            for &w in neighbors {
                if !st.indices.contains_key(w) {
                    strongconnect(w, adj, st);
                    let lw = st.lowlink[w];
                    let lv = st.lowlink.get_mut(v).unwrap();
                    if lw < *lv {
                        *lv = lw;
                    }
                } else if st.on_stack.contains(w) {
                    let iw = st.indices[w];
                    let lv = st.lowlink.get_mut(v).unwrap();
                    if iw < *lv {
                        *lv = iw;
                    }
                }
            }
        }
        if st.lowlink[v] == st.indices[v] {
            let mut comp = Vec::new();
            while let Some(w) = st.stack.pop() {
                st.on_stack.remove(w);
                comp.push(w.to_string());
                if w == v {
                    break;
                }
            }
            st.sccs.push(comp);
        }
    }
    let mut st = State {
        index: 0,
        indices: HashMap::new(),
        lowlink: HashMap::new(),
        stack: Vec::new(),
        on_stack: HashSet::new(),
        sccs: Vec::new(),
    };
    for n in nodes {
        if !st.indices.contains_key(n.as_str()) {
            strongconnect(n.as_str(), &adj, &mut st);
        }
    }
    st.sccs
}

/// Compute topological layer depth for each package: 0 = leaf with no outgoing dependencies.
fn package_layers(
    edges: &[(String, String)],
    components: &[Vec<String>],
) -> HashMap<String, usize> {
    let component_of: HashMap<_, _> = components.iter().enumerate()
        .flat_map(|(id, packages)| packages.iter().map(move |pkg| (pkg.as_str(), id)))
        .collect();
    let mut dependencies = vec![BTreeSet::new(); components.len()];
    for (from, to) in edges {
        let (from, to) = (component_of[from.as_str()], component_of[to.as_str()]);
        if from != to {
            dependencies[from].insert(to);
        }
    }
    // Tarjan emits a dependency before the components that depend on it.
    let mut depth = vec![0; components.len()];
    for (id, children) in dependencies.iter().enumerate() {
        depth[id] = children.iter().map(|&child| depth[child] + 1).max().unwrap_or(0);
    }
    component_of.into_iter().map(|(pkg, id)| (pkg.to_string(), depth[id])).collect()
}

pub(crate) struct CachedGraph {
    view: View,
    scope: InspectScope,
    occurrences: bool,
    revision: u64,
    overlays: Option<ebe_cache::Hash>,
    graph: WorkspaceGraph,
}

impl Session<'_> {
    /// Extract the complete semantic workspace graph for `scope`.
    pub fn inspect_graph(&mut self, scope: InspectScope, with_occurrences: bool) -> WorkspaceGraph {
        if scope == InspectScope::All {
            self.require_all_core();
        }
        let revision = self.st.disk_revision;
        let overlays = (self.view == View::Editor).then(|| {
            let mut hash = ebe_cache::Fingerprint::new("inspect editor buffers");
            for path in self.paths() {
                if let Some(text) = self.overlay(&path) {
                    hash.hash(&ebe_cache::hash(path.as_bytes())).hash(&ebe_cache::hash(text.as_bytes()));
                }
            }
            hash.finish()
        });
        if self.speculative.is_none()
            && let Some(entry) = self.st.inspect_graphs.iter().find(|entry| {
                entry.view == self.view && entry.scope == scope && entry.occurrences == with_occurrences
                    && entry.revision == revision && entry.overlays == overlays
            })
        {
            return entry.graph.clone();
        }
        let project_name = self.ws.manifest.package.name.clone();
        let rules = self
            .ws
            .manifest
            .inspect
            .as_ref()
            .map(|c| c.rules.clone())
            .unwrap_or_default();

        let packages = self.packages();
        let env = packages.env.clone();
        let symbol_ids = build_symbol_ids(&env);

        // 1. Gather packages & files in scope.
        type ScopedFile = (FileId, String, bool);
        let mut scoped_pkgs: Vec<(&PackageScope, Vec<ScopedFile>)> = Vec::new();
        let mut file_to_pkg: HashMap<FileId, String> = HashMap::new();
        let mut file_to_logical: HashMap<FileId, String> = HashMap::new();
        let mut pkg_set: BTreeSet<String> = BTreeSet::new();

        for pkg in env.scopes() {
            let mut files: Vec<(FileId, String, bool)> = pkg
                .files
                .iter()
                .filter_map(|&id| {
                    let logical = self.logical_of(id)?;
                    let is_test = pkg.test_files.contains(&id);
                    Some((id, logical, is_test))
                })
                .filter(|(_, logical, _)| scope.wants(logical))
                .collect();
            if !files.is_empty() {
                files.sort_by(|a, b| a.1.cmp(&b.1));
                for (id, logical, _) in &files {
                    file_to_pkg.insert(*id, pkg.path.clone());
                    file_to_logical.insert(*id, logical.clone());
                }
                pkg_set.insert(pkg.path.clone());
                scoped_pkgs.push((pkg, files));
            }
        }
        scoped_pkgs.sort_by(|a, b| a.0.path.cmp(&b.0.path));

        // 2. Read file texts, line indices, module docs, and MIR bodies.
        let mut line_indices: HashMap<FileId, LineIndex> = HashMap::new();
        let mut file_docs: HashMap<FileId, Option<String>> = HashMap::new();
        let mut unchecked_blocks: HashMap<FileId, Vec<u32>> = HashMap::new();
        let mut mir_by_def: HashMap<DefId, (mir::Body, String)> = HashMap::new();
        // The closures written in each function: their calls are the function's calls.
        let mut closures_by_owner: HashMap<DefId, Vec<(mir::Body, String)>> = HashMap::new();
        let mut file_regions: HashMap<FileId, Vec<crate::inspect_calls::Region>> = HashMap::new();
        let mut file_nodes: Vec<FileNode> = Vec::new();

        for (pkg, files) in &scoped_pkgs {
            for (fid, logical, is_test) in files {
                let text = self.text(logical).map(|(t, _)| t).unwrap_or_else(|| "".into());
                let li = LineIndex::new(&text);
                let parse = self.parse(logical);
                let doc = parse.as_ref().and_then(|p| p.parse.tree().module_doc());
                file_docs.insert(*fid, doc);
                if let Some(parse) = parse {
                    file_regions.insert(*fid, crate::inspect_calls::control_regions(&parse.parse.syntax(), &text));
                    unchecked_blocks.insert(*fid, parse.parse.syntax().descendants()
                        .filter(|node| node.kind() == ebe_syntax::SyntaxKind::UNCHECKED_EXPR)
                        .map(|node| node.text_range().start().into())
                        .collect());
                }
                file_nodes.push(FileNode {
                    path: logical.clone(),
                    package: pkg.path.clone(),
                    lines: li.lines,
                    symbols: 0,
                    is_test: *is_test,
                });
                line_indices.insert(*fid, li);

                if let Some((checked, _)) = self.checked(logical) {
                    for (idx, body) in checked.mir.iter().enumerate() {
                        let hash_hex = if body.locals.iter().any(|local| local.name.is_some()) {
                            let mut normalized = body.clone();
                            for local in &mut normalized.locals {
                                local.name = None;
                            }
                            ebe_cache::hex(&crate::build::code_hash(&normalized))
                        } else {
                            ebe_cache::hex(&checked.code_hash(idx))
                        };
                        if let Some(owner) = ebe_sema::hir::closure_owner(body.def) {
                            closures_by_owner.entry(owner).or_default().push((body.clone(), hash_hex.clone()));
                        }
                        mir_by_def.insert(body.def, (body.clone(), hash_hex));
                    }
                }
            }
        }

        // 3. Emit SymbolNodes, TypeEdges, CallEdges, and PackageEdges.
        let mut symbols: Vec<SymbolNode> = Vec::new();
        let mut def_to_symbol_idx: HashMap<DefId, usize> = HashMap::new();
        let mut symbol_id_to_idx: HashMap<String, usize> = HashMap::new();
        let mut call_edges: Vec<CallEdge> = Vec::new();
        let mut type_edges: Vec<TypeEdge> = Vec::new();
        let mut pkg_edge_stats: BTreeMap<(String, String), (usize, usize)> = BTreeMap::new();
        let mut package_edge_sites = BTreeMap::new();
        let mut file_symbol_counts: HashMap<String, usize> = HashMap::new();
        let mut mains: HashMap<String, String> = HashMap::new();
        let mut exports: Vec<String> = Vec::new();

        for (pkg, files) in &scoped_pkgs {
            let scoped_fids: HashSet<FileId> = files.iter().map(|(id, _, _)| *id).collect();
            let span_of = |def: DefId| -> (u32, u32) {
                pkg.def_info.get(&def).map_or((0, 0), |d| d.name_span)
            };
            let doc_of = |def: DefId| -> Option<String> {
                pkg.def_info.get(&def).and_then(|d| d.doc.clone())
            };
            let lines_for = |def: DefId, span: (u32, u32)| -> (String, u32, u32) {
                let file = file_to_logical.get(&def.file).cloned().unwrap_or_default();
                let (s, e) = line_indices
                    .get(&def.file)
                    .map_or((0, 0), |li| (li.line_of(span.0), li.line_of(span.1)));
                (file, s, e)
            };

            // Import-based package edges (ignoring test-only files for cleaner dependency graphs).
            for (fid, logical, is_test) in files {
                if *is_test {
                    continue;
                }
                if let Some(imports) = pkg.imports.get(fid) {
                    for imp in imports.values() {
                        let target_pkg = imp
                            .package
                            .clone()
                            .or_else(|| imp.ty.and_then(|d| env.adt(d).map(|a| a.package.clone()).or_else(|| env.trait_def(d).map(|t| t.package.clone()))))
                            .or_else(|| imp.value.and_then(|d| env.fn_sig(d).map(|f| f.package.clone())));
                        if let Some(to) = target_pkg
                            && to != pkg.path
                            && pkg_set.contains(&to)
                        {
                            let key = (pkg.path.clone(), to);
                            package_edge_sites.entry(key.clone()).or_insert_with(|| {
                                (logical.clone(), line_indices[fid].line_of(imp.span.0))
                            });
                            pkg_edge_stats.entry(key).or_default().0 += 1;
                        }
                    }
                }
            }

            // ADTs (structs & enums)
            for (&def, adt) in &pkg.adts {
                if !scoped_fids.contains(&def.file) {
                    continue;
                }
                let Some((id, qualified)) = symbol_ids.get(&def).cloned() else { continue };
                let span = span_of(def);
                let (file, start_line, end_line) = lines_for(def, span);
                let kind = match &adt.kind {
                    AdtKind::Struct(_) => SymbolKind::Struct,
                    AdtKind::Enum(_) => SymbolKind::Enum,
                };
                let generics_s = if adt.generics.is_empty() {
                    String::new()
                } else {
                    format!("<{}>", adt.generics.join(", "))
                };
                let kw = if adt.is_enum() { "enum" } else { "struct" };
                let fields = |fields: &[ebe_sema::scope::FieldDef]| fields.iter().map(|field| {
                    format!("{}{}: {}", if field.is_pub { "pub " } else { "" }, field.name, env.display(&field.ty, &adt.generics))
                }).collect::<Vec<_>>().join(", ");
                let members = match &adt.kind {
                    AdtKind::Struct(members) => fields(members),
                    AdtKind::Enum(variants) => variants.iter().map(|variant| {
                        format!("{} {:?} ({}) = {}", variant.name, variant.kind, fields(&variant.fields), variant.value)
                    }).collect::<Vec<_>>().join(", "),
                };
                let signature = format!("{}{kw} {}{generics_s} {{ {members} }}", if adt.is_pub { "pub " } else { "" }, adt.name);
                let adt_ty = Ty::Adt(def, (0..adt.generics.len() as u32).map(Ty::Param).collect());
                let idx = symbols.len();
                *file_symbol_counts.entry(file.clone()).or_default() += 1;
                def_to_symbol_idx.insert(def, idx);
                symbol_id_to_idx.insert(id.clone(), idx);
                symbols.push(SymbolNode {
                    id: id.clone(),
                    name: adt.name.clone(),
                    qualified,
                    kind,
                    package: pkg.path.clone(),
                    file,
                    start_line,
                    end_line,
                    span,
                    is_pub: adt.is_pub,
                    signature,
                    doc: adt.doc.clone().or_else(|| doc_of(def)),
                    is_generic: !adt.generics.is_empty(),
                    is_copy: adt.copy,
                    needs_drop: needs_drop(&adt_ty, &env),
                    is_reflect: adt.reflect,
                    has_unchecked: false,
                    unchecked_declaration: false,
                    unchecked_blocks: 0,
                    returns_result: false,
                    is_test: pkg.test_files.contains(&def.file),
                    is_entry: false,
                    lines: end_line.saturating_sub(start_line) as usize + 1,
                    blocks: 0,
                    cyclomatic: 0,
                    fan_in: 0,
                    fan_out: 0,
                    mir_hash: None,
                    identifier_span: span_of(def),
                });

                // Field & variant type containment edges
                match &adt.kind {
                    AdtKind::Struct(fields) => {
                        for f in fields {
                            let mut refs = BTreeSet::new();
                            collect_adt_refs(&f.ty, &mut refs);
                            for target in refs {
                                if let Some((to_id, _)) = symbol_ids.get(&target) {
                                    type_edges.push(TypeEdge {
                                        from: id.clone(),
                                        to: to_id.clone(),
                                        kind: TypeEdgeKind::FieldContains,
                                        label: f.name.clone(),
                                    });
                                }
                            }
                        }
                    }
                    AdtKind::Enum(variants) => {
                        for v in variants {
                            for f in &v.fields {
                                let mut refs = BTreeSet::new();
                                collect_adt_refs(&f.ty, &mut refs);
                                for target in refs {
                                    if let Some((to_id, _)) = symbol_ids.get(&target) {
                                        type_edges.push(TypeEdge {
                                            from: id.clone(),
                                            to: to_id.clone(),
                                            kind: TypeEdgeKind::VariantContains,
                                            label: if f.name.is_empty() {
                                                v.name.clone()
                                            } else {
                                                format!("{}.{}", v.name, f.name)
                                            },
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Traits
            for (&def, tr) in &pkg.traits {
                if !scoped_fids.contains(&def.file) {
                    continue;
                }
                let Some((id, qualified)) = symbol_ids.get(&def).cloned() else { continue };
                let span = span_of(def);
                let (file, start_line, end_line) = lines_for(def, span);
                let mut signature = format!("{}trait {}", if tr.is_pub { "pub " } else { "" }, tr.name);
                if tr.generics.len() > 1 {
                    signature.push_str(&format!("<{}>", tr.generics[1..].join(", ")));
                }
                if !tr.supertraits.is_empty() {
                    let bounds = tr.supertraits.iter().map(|bound| env.display_trait(bound, &tr.generics))
                        .collect::<Vec<_>>().join(" + ");
                    signature.push_str(&format!(": {bounds}"));
                }
                let associated = tr.assoc_types.iter().enumerate().map(|(index, name)| {
                    format!("type {name}{}", if tr.assoc_unsized.contains(&(index as u32)) { ": ?Sized" } else { "" })
                });
                let methods = tr.method_order.iter().filter_map(|&def| env.fn_sig(def)).map(|sig| env.display_sig(sig));
                let members = associated.chain(methods).collect::<Vec<_>>().join("; ");
                signature.push_str(&format!(" {{ {members} }}"));
                let idx = symbols.len();
                *file_symbol_counts.entry(file.clone()).or_default() += 1;
                def_to_symbol_idx.insert(def, idx);
                symbol_id_to_idx.insert(id.clone(), idx);
                symbols.push(SymbolNode {
                    id,
                    name: tr.name.clone(),
                    qualified,
                    kind: SymbolKind::Trait,
                    package: pkg.path.clone(),
                    file,
                    start_line,
                    end_line,
                    span,
                    is_pub: tr.is_pub,
                    signature,
                    doc: tr.doc.clone().or_else(|| doc_of(def)),
                    is_generic: tr.generics.len() > 1,
                    is_copy: false,
                    needs_drop: false,
                    is_reflect: false,
                    has_unchecked: false,
                    unchecked_declaration: false,
                    unchecked_blocks: 0,
                    returns_result: false,
                    is_test: pkg.test_files.contains(&def.file),
                    is_entry: false,
                    lines: end_line.saturating_sub(start_line) as usize + 1,
                    blocks: 0,
                    cyclomatic: 0,
                    fan_in: 0,
                    fan_out: 0,
                    mir_hash: None,
                    identifier_span: span_of(def),
                });
            }

            // Trait impl edges
            for imp in pkg.impls.values() {
                if !scoped_fids.contains(&imp.id.file) {
                    continue;
                }
                if let Some(HeadKey::Adt(adt_id)) = head_key(&imp.self_ty)
                    && let (Some((from_id, _)), Some((to_id, _))) =
                        (symbol_ids.get(&adt_id), symbol_ids.get(&imp.trait_ref.trait_id))
                {
                    type_edges.push(TypeEdge {
                        from: from_id.clone(),
                        to: to_id.clone(),
                        kind: TypeEdgeKind::TraitImpl,
                        label: env.display_trait(&imp.trait_ref, &imp.generics),
                    });
                }
            }

            // Functions, methods, extern fns
            for (&def, sig) in &pkg.fns {
                if !scoped_fids.contains(&def.file) {
                    continue;
                }
                let Some((id, qualified)) = symbol_ids.get(&def).cloned() else { continue };
                let body_info = mir_by_def.get(&def);
                let span = body_info.map_or_else(|| span_of(def), |(b, _)| b.span);
                let (file, start_line, end_line) = lines_for(def, span);
                let kind = if sig.is_extern {
                    SymbolKind::ExternFn
                } else if sig.parent.is_some() || sig.prim_self.is_some() || sig.trait_decl.is_some() {
                    SymbolKind::Method
                } else {
                    SymbolKind::Fn
                };
                let closures = closures_by_owner.get(&def).map_or(&[][..], Vec::as_slice);
                let (blocks, cyclomatic, mir_hash) = match body_info {
                    Some((body, hash_hex)) if closures.is_empty() => (body.blocks.len(), cyclomatic_complexity(body), Some(hash_hex.clone())),
                    // A change inside a closure is a change of the function it is written in.
                    Some((body, hash_hex)) => {
                        let mut all = hash_hex.clone();
                        let mut inner: Vec<&(mir::Body, String)> = closures.iter().collect();
                        inner.sort_by_key(|(b, _)| b.def);
                        for (_, h) in inner {
                            all.push(':');
                            all.push_str(h);
                        }
                        (body.blocks.len(), cyclomatic_complexity(body), Some(ebe_cache::hex(&ebe_cache::hash(all.as_bytes()))))
                    }
                    None => (0, if sig.has_body { 1 } else { 0 }, None),
                };
                let unchecked_count = body_info.map_or(0, |(body, _)| {
                    unchecked_blocks.get(&def.file).into_iter().flatten()
                        .filter(|&&start| body.span.0 <= start && start < body.span.1)
                        .count()
                });
                let returns_result = fallible_error_type(&sig.ret, &sig.generics, &env).is_some();
                let is_test = sig.test.is_some() || pkg.test_files.contains(&def.file);
                // Entries are settled once every package is seen, from the manifest's programs.
                if !is_test && sig.parent.is_none() && sig.prim_self.is_none() && sig.trait_decl.is_none() {
                    if sig.name == "main" {
                        mains.insert(pkg.path.clone(), id.clone());
                    }
                    if sig.export.is_some() {
                        exports.push(id.clone());
                    }
                }
                let is_entry = false;
                let signature = format!("{}{}", if sig.is_pub { "pub " } else { "" }, env.display_sig(sig));

                let idx = symbols.len();
                *file_symbol_counts.entry(file.clone()).or_default() += 1;
                def_to_symbol_idx.insert(def, idx);
                symbol_id_to_idx.insert(id.clone(), idx);
                symbols.push(SymbolNode {
                    id: id.clone(),
                    name: sig.name.clone(),
                    qualified,
                    kind,
                    package: pkg.path.clone(),
                    file: file.clone(),
                    start_line,
                    end_line,
                    span,
                    is_pub: sig.is_pub,
                    signature,
                    doc: doc_of(def),
                    is_generic: !sig.generics.is_empty(),
                    is_copy: false,
                    needs_drop: false,
                    is_reflect: false,
                    has_unchecked: sig.unchecked || unchecked_count > 0,
                    unchecked_declaration: sig.unchecked,
                    unchecked_blocks: unchecked_count,
                    returns_result,
                    is_test,
                    is_entry,
                    lines: end_line.saturating_sub(start_line) as usize + 1,
                    blocks,
                    cyclomatic,
                    fan_in: 0,
                    fan_out: 0,
                    mir_hash,
                    identifier_span: span_of(def),
                });

                // Signature type refs
                let mut param_refs = BTreeSet::new();
                for (_, pty) in &sig.params {
                    collect_adt_refs(pty, &mut param_refs);
                }
                for target in param_refs {
                    if let Some((to_id, _)) = symbol_ids.get(&target) {
                        type_edges.push(TypeEdge {
                            from: id.clone(),
                            to: to_id.clone(),
                            kind: TypeEdgeKind::ParamRef,
                            label: "param".to_string(),
                        });
                    }
                }
                let mut ret_refs = BTreeSet::new();
                collect_adt_refs(&sig.ret, &mut ret_refs);
                for target in ret_refs {
                    if let Some((to_id, _)) = symbol_ids.get(&target) {
                        type_edges.push(TypeEdge {
                            from: id.clone(),
                            to: to_id.clone(),
                            kind: TypeEdgeKind::ReturnRef,
                            label: "return".to_string(),
                        });
                    }
                }

                // MIR CallEdges: the function's own calls and those of its closures.
                if let Some((body, _)) = body_info {
                    let regions = file_regions.get(&def.file).map_or(&[][..], Vec::as_slice);
                    let bodies = std::iter::once((body, false)).chain(closures.iter().map(|(b, _)| (b, true)));
                    for (b, in_closure) in bodies {
                        for (target, span) in crate::inspect_calls::body_calls(b, &env) {
                            let call_line = b.lines.line_of(span.0);
                            let (loop_depth, conditional) = crate::inspect_calls::site_context(regions, span.0);
                            let (to, kind) = match target {
                                crate::inspect_calls::CallTarget::Def(target_def, kind) => {
                                    let Some((to_id, _)) = symbol_ids.get(&target_def) else { continue };
                                    if matches!(kind, CallKind::Direct | CallKind::ExternC)
                                        && !is_test
                                        && let Some(target_sig) = env.fn_sig(target_def)
                                        && target_sig.package != pkg.path
                                        && pkg_set.contains(&target_sig.package)
                                    {
                                        let key = (pkg.path.clone(), target_sig.package.clone());
                                        package_edge_sites.entry(key.clone()).or_insert_with(|| (file.clone(), call_line));
                                        pkg_edge_stats.entry(key).or_default().1 += 1;
                                    }
                                    (to_id.clone(), kind)
                                }
                                crate::inspect_calls::CallTarget::Indirect => ("<indirect>".to_string(), CallKind::ClosureOrDyn),
                                crate::inspect_calls::CallTarget::Glue(name) => (name, CallKind::DerivedGlue),
                            };
                            call_edges.push(CallEdge {
                                from: id.clone(),
                                to,
                                kind,
                                file: file.clone(),
                                line: call_line,
                                span,
                                loop_depth,
                                conditional,
                                in_closure,
                            });
                        }
                    }
                }
            }

            // Consts, statics, type aliases
            for (&def, c) in &pkg.consts {
                if !scoped_fids.contains(&def.file) {
                    continue;
                }
                let Some((id, qualified)) = symbol_ids.get(&def).cloned() else { continue };
                let span = span_of(def);
                let (file, start_line, end_line) = lines_for(def, span);
                let signature = format!(
                    "{}const {}: {}",
                    if c.is_pub { "pub " } else { "" },
                    c.name,
                    env.display(&c.ty, &[])
                );
                let idx = symbols.len();
                *file_symbol_counts.entry(file.clone()).or_default() += 1;
                def_to_symbol_idx.insert(def, idx);
                symbol_id_to_idx.insert(id.clone(), idx);
                symbols.push(SymbolNode {
                    id,
                    name: c.name.clone(),
                    qualified,
                    kind: SymbolKind::Const,
                    package: pkg.path.clone(),
                    file,
                    start_line,
                    end_line,
                    span,
                    is_pub: c.is_pub,
                    signature,
                    doc: doc_of(def),
                    is_generic: false,
                    is_copy: true,
                    needs_drop: false,
                    is_reflect: false,
                    has_unchecked: false,
                    unchecked_declaration: false,
                    unchecked_blocks: 0,
                    returns_result: false,
                    is_test: pkg.test_files.contains(&def.file),
                    is_entry: false,
                    lines: 1,
                    blocks: 0,
                    cyclomatic: 0,
                    fan_in: 0,
                    fan_out: 0,
                    mir_hash: Some(ebe_cache::hex(&crate::build::serialized_hash(&(&c.value, &c.aggregate)))),
                    identifier_span: span_of(def),
                });
            }
            for (&def, s) in &pkg.statics {
                if !scoped_fids.contains(&def.file) {
                    continue;
                }
                let Some((id, qualified)) = symbol_ids.get(&def).cloned() else { continue };
                let span = span_of(def);
                let (file, start_line, end_line) = lines_for(def, span);
                let signature = format!(
                    "{}static {}: {}",
                    if s.is_pub { "pub " } else { "" },
                    s.name,
                    env.display(&s.ty, &[])
                );
                let idx = symbols.len();
                *file_symbol_counts.entry(file.clone()).or_default() += 1;
                def_to_symbol_idx.insert(def, idx);
                symbol_id_to_idx.insert(id.clone(), idx);
                symbols.push(SymbolNode {
                    id,
                    name: s.name.clone(),
                    qualified,
                    kind: SymbolKind::Static,
                    package: pkg.path.clone(),
                    file,
                    start_line,
                    end_line,
                    span,
                    is_pub: s.is_pub,
                    signature,
                    doc: doc_of(def),
                    is_generic: false,
                    is_copy: false,
                    needs_drop: needs_drop(&s.ty, &env),
                    is_reflect: false,
                    has_unchecked: false,
                    unchecked_declaration: false,
                    unchecked_blocks: 0,
                    returns_result: false,
                    is_test: pkg.test_files.contains(&def.file),
                    is_entry: false,
                    lines: 1,
                    blocks: 0,
                    cyclomatic: 0,
                    fan_in: 0,
                    fan_out: 0,
                    mir_hash: mir_by_def.get(&s.init.id).map(|(_, hash)| hash.clone()),
                    identifier_span: span_of(def),
                });
            }
            for (&def, a) in &pkg.aliases {
                if !scoped_fids.contains(&def.file) {
                    continue;
                }
                let Some((id, qualified)) = symbol_ids.get(&def).cloned() else { continue };
                let span = span_of(def);
                let (file, start_line, end_line) = lines_for(def, span);
                let signature = format!(
                    "{}type {} = {}",
                    if a.is_pub { "pub " } else { "" },
                    a.name,
                    env.display(&a.ty, &a.generics)
                );
                let idx = symbols.len();
                *file_symbol_counts.entry(file.clone()).or_default() += 1;
                def_to_symbol_idx.insert(def, idx);
                symbol_id_to_idx.insert(id.clone(), idx);
                symbols.push(SymbolNode {
                    id,
                    name: a.name.clone(),
                    qualified,
                    kind: SymbolKind::TypeAlias,
                    package: pkg.path.clone(),
                    file,
                    start_line,
                    end_line,
                    span,
                    is_pub: a.is_pub,
                    signature,
                    doc: doc_of(def),
                    is_generic: !a.generics.is_empty(),
                    is_copy: false,
                    needs_drop: false,
                    is_reflect: false,
                    has_unchecked: false,
                    unchecked_declaration: false,
                    unchecked_blocks: 0,
                    returns_result: false,
                    is_test: pkg.test_files.contains(&def.file),
                    is_entry: false,
                    lines: 1,
                    blocks: 0,
                    cyclomatic: 0,
                    fan_in: 0,
                    fan_out: 0,
                    mir_hash: None,
                    identifier_span: span_of(def),
                });
            }
        }

        for f in &mut file_nodes {
            f.symbols = file_symbol_counts.get(&f.path).copied().unwrap_or(0);
        }

        let entry_points = entry_points(&self.ws.manifest.bin, &mains, exports);
        for entry in &entry_points {
            if let Some(&idx) = symbol_id_to_idx.get(&entry.symbol_id) {
                symbols[idx].is_entry = true;
            }
        }

        // Deduplicate call edges and type edges deterministically.
        call_edges.sort_by(|a, b| {
            a.from
                .cmp(&b.from)
                .then_with(|| a.to.cmp(&b.to))
                .then_with(|| a.line.cmp(&b.line))
                .then_with(|| a.kind.cmp(&b.kind))
        });
        call_edges.dedup();

        type_edges.sort_by(|a, b| {
            a.from
                .cmp(&b.from)
                .then_with(|| a.to.cmp(&b.to))
                .then_with(|| a.kind.cmp(&b.kind))
                .then_with(|| a.label.cmp(&b.label))
        });
        type_edges.dedup();

        // Compute symbol fan-in / fan-out from call edges.
        let mut fan_in_sets: HashMap<&str, HashSet<&str>> = HashMap::new();
        let mut fan_out_sets: HashMap<&str, HashSet<&str>> = HashMap::new();
        for edge in &call_edges {
            if edge.kind == CallKind::DerivedGlue || edge.kind == CallKind::ClosureOrDyn {
                continue;
            }
            fan_out_sets.entry(edge.from.as_str()).or_default().insert(edge.to.as_str());
            fan_in_sets.entry(edge.to.as_str()).or_default().insert(edge.from.as_str());
        }
        for sym in &mut symbols {
            sym.fan_in = fan_in_sets.get(sym.id.as_str()).map_or(0, HashSet::len);
            sym.fan_out = fan_out_sets.get(sym.id.as_str()).map_or(0, HashSet::len);
        }

        // 4. Tarjan SCC + topological layers + architectural rule checks on PackageEdges.
        let pkg_names: Vec<String> = scoped_pkgs.iter().map(|(p, _)| p.path.clone()).collect();
        let raw_pkg_edges: Vec<(String, String)> = pkg_edge_stats.keys().cloned().collect();
        let sccs = tarjan_scc(&pkg_names, &raw_pkg_edges);
        let mut components = HashMap::new();
        let mut cycle_count = 0;
        for comp in sccs.iter().filter(|comp| comp.len() > 1) {
            for name in comp {
                components.insert(name.clone(), cycle_count);
            }
            cycle_count += 1;
        }
        let layers = package_layers(&raw_pkg_edges, &sccs);

        let mut violations: Vec<RuleViolation> = Vec::new();
        let mut package_edges: Vec<PackageEdge> = Vec::new();
        let mut pkg_fan_in: HashMap<String, usize> = HashMap::new();
        let mut pkg_fan_out: HashMap<String, usize> = HashMap::new();

        for ((from, to), (import_count, call_count)) in &pkg_edge_stats {
            let in_cycle = components.get(from).is_some_and(|id| Some(id) == components.get(to));
            let (file, line) = package_edge_sites.get(&(from.clone(), to.clone()))
                .map_or((None, None), |(file, line)| (Some(file.clone()), Some(*line)));
            *pkg_fan_out.entry(from.clone()).or_default() += 1;
            *pkg_fan_in.entry(to.clone()).or_default() += 1;
            let mut violates = false;
            if rules.no_package_cycles && in_cycle {
                violates = true;
                violations.push(RuleViolation {
                    rule: "no_package_cycles".to_string(),
                    message: format!(
                        "package cycle between `{}` and `{}`",
                        pkg_label(from),
                        pkg_label(to)
                    ),
                    from: from.clone(),
                    to: Some(to.clone()),
                    file: file.clone(),
                    line,
                });
            }
            for deny in &rules.deny {
                if glob_match(&deny.from, from) && glob_match(&deny.to, to) {
                    violates = true;
                    let reason = deny.reason.as_deref().unwrap_or("forbidden by [inspect.rules.deny]");
                    violations.push(RuleViolation {
                        rule: format!("deny({} -> {})", deny.from, deny.to),
                        message: format!(
                            "`{}` must not depend on `{}`: {reason}",
                            pkg_label(from),
                            pkg_label(to)
                        ),
                        from: from.clone(),
                        to: Some(to.clone()),
                        file: file.clone(),
                        line,
                    });
                }
            }
            package_edges.push(PackageEdge {
                from: from.clone(),
                to: to.clone(),
                import_count: *import_count,
                call_count: *call_count,
                in_cycle,
                violates_rule: violates,
            });
        }

        if let Some(limit) = rules.max_function_complexity {
            for sym in &symbols {
                if matches!(sym.kind, SymbolKind::Fn | SymbolKind::Method)
                    && !sym.is_test
                    && sym.cyclomatic > limit
                {
                    violations.push(RuleViolation {
                        rule: format!("max_function_complexity({limit})"),
                        message: format!(
                            "`{}` has cyclomatic complexity {} (limit {limit})",
                            sym.qualified, sym.cyclomatic
                        ),
                        from: sym.id.clone(),
                        to: None,
                        file: Some(sym.file.clone()),
                        line: Some(sym.start_line),
                    });
                }
            }
        }

        // 5. Build PackageNodes.
        let mut package_nodes = Vec::new();
        for (pkg, files) in &scoped_pkgs {
            let pkg_syms: Vec<&SymbolNode> =
                symbols.iter().filter(|s| s.package == pkg.path).collect();
            let total_complexity: usize = pkg_syms.iter().map(|s| s.cyclomatic).sum();
            let max_complexity: usize = pkg_syms.iter().map(|s| s.cyclomatic).max().unwrap_or(0);
            let lines: usize = files
                .iter()
                .map(|(fid, _, _)| line_indices.get(fid).map_or(0, |l| l.lines))
                .sum();
            let has_unchecked = pkg_syms.iter().any(|s| s.has_unchecked);
            let doc = files
                .iter()
                .find_map(|(fid, _, _)| file_docs.get(fid).and_then(|d| d.clone()));
            let owner = if is_core_package(&pkg.path) {
                "core".to_string()
            } else {
                pkg.owner.clone()
            };
            package_nodes.push(PackageNode {
                path: pkg.path.clone(),
                owner,
                files: files.len(),
                symbols: pkg_syms.len(),
                lines,
                total_complexity,
                max_complexity,
                fan_in: pkg_fan_in.get(&pkg.path).copied().unwrap_or(0),
                fan_out: pkg_fan_out.get(&pkg.path).copied().unwrap_or(0),
                layer: layers.get(&pkg.path).copied().unwrap_or(0),
                in_cycle: components.contains_key(&pkg.path),
                has_unchecked,
                doc,
            });
        }

        // 6. Hotspots & workspace summary metrics.
        let mut hotspots: Vec<HotspotEntry> = symbols
            .iter()
            .filter(|s| matches!(s.kind, SymbolKind::Fn | SymbolKind::Method) && !s.is_test)
            .map(|s| {
                let score = s.cyclomatic.saturating_mul(s.fan_in + 1) + s.lines / 4;
                HotspotEntry {
                    symbol_id: s.id.clone(),
                    qualified: s.qualified.clone(),
                    file: s.file.clone(),
                    start_line: s.start_line,
                    lines: s.lines,
                    cyclomatic: s.cyclomatic,
                    fan_in: s.fan_in,
                    fan_out: s.fan_out,
                    score,
                }
            })
            .collect();
        hotspots.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.symbol_id.cmp(&b.symbol_id)));
        hotspots.truncate(50);

        let metrics = WorkspaceMetrics {
            package_count: package_nodes.len(),
            file_count: file_nodes.len(),
            symbol_count: symbols.len(),
            function_count: symbols
                .iter()
                .filter(|s| matches!(s.kind, SymbolKind::Fn | SymbolKind::Method | SymbolKind::ExternFn))
                .count(),
            total_lines: file_nodes.iter().map(|f| f.lines).sum(),
            cycle_count,
            unchecked_functions: symbols.iter().filter(|s| s.has_unchecked).count(),
            hotspots,
        };

        // 7. Optional occurrences for SCIP export.
        let mut occurrences = Vec::new();
        if with_occurrences {
            for sym in &symbols {
                if let Some((fid, _)) = file_to_logical.iter().find(|(_, p)| *p == &sym.file)
                    && let Some(li) = line_indices.get(fid)
                    && sym.identifier_span.1 > sym.identifier_span.0
                {
                    let (line, col) = li.line_col(sym.identifier_span.0);
                    let (end_line, end_col) = li.line_col(sym.identifier_span.1);
                    occurrences.push(SymbolOccurrence {
                        file: sym.file.clone(),
                        symbol_id: sym.id.clone(),
                        line,
                        col,
                        end_line,
                        end_col,
                        is_definition: true,
                    });
                }
            }
            for (_, files) in &scoped_pkgs {
                for (fid, logical, _) in files {
                    let Some(li) = line_indices.get(fid) else { continue };
                    let Some(info) = self.ide_info(logical) else { continue };
                    for r in &info.refs {
                        if !r.decl
                            && let Symbol::Def(def) = r.symbol
                            && let Some((sym_id, _)) = symbol_ids.get(&def)
                            && r.span.1 > r.span.0
                        {
                            let (line, col) = li.line_col(r.span.0);
                            let (end_line, end_col) = li.line_col(r.span.1);
                            occurrences.push(SymbolOccurrence {
                                file: logical.clone(),
                                symbol_id: sym_id.clone(),
                                line,
                                col,
                                end_line,
                                end_col,
                                is_definition: r.decl,
                            });
                        }
                    }
                }
            }
            occurrences.sort_by(|a, b| {
                a.file
                    .cmp(&b.file)
                    .then_with(|| a.line.cmp(&b.line))
                    .then_with(|| a.col.cmp(&b.col))
                    .then_with(|| a.symbol_id.cmp(&b.symbol_id))
            });
            occurrences.dedup();
        }

        symbols.sort_by(|a, b| a.id.cmp(&b.id));
        file_nodes.sort_by(|a, b| a.path.cmp(&b.path));

        let mut active_rules = Vec::new();
        if rules.no_package_cycles {
            active_rules.push("no_package_cycles".into());
        }
        if let Some(limit) = rules.max_function_complexity {
            active_rules.push(format!("max_function_complexity({limit})"));
        }
        active_rules.extend(rules.deny.iter().map(|deny| format!("deny({} -> {})", deny.from, deny.to)));
        let mut diagnostics = Vec::new();
        for (path, problems) in self.manifest_diagnostics() {
            let file = path.strip_prefix(self.engine.root()).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            diagnostics.extend(problems.into_iter().map(|problem| AnalysisDiagnostic {
                file: file.clone(), line: 1, message: problem.message,
            }));
        }
        for path in self.paths().into_iter().filter(|path| scope.wants(path)) {
            let index = self.file_id(&path).and_then(|id| line_indices.get(&id));
            diagnostics.extend(self.file_diagnostics(&path).into_iter()
                .filter(|d| d.severity == crate::Severity::Error)
                .map(|d| AnalysisDiagnostic {
                    file: path.clone(),
                    line: index.map_or(1, |index| index.line_of(d.span.0)),
                    message: d.message,
                }));
        }
        let analysis = AnalysisStatus { scope, complete: diagnostics.is_empty(), active_rules, diagnostics };
        let graph = WorkspaceGraph {
            name: project_name,
            revision,
            analysis,
            packages: package_nodes,
            files: file_nodes,
            symbols,
            package_edges,
            call_edges,
            type_edges,
            metrics,
            violations,
            entry_points,
            occurrences,
        };
        if self.speculative.is_none() {
            self.st.inspect_graphs.retain(|entry| {
                entry.revision == revision
                    && (entry.view != self.view || entry.scope != scope || entry.occurrences != with_occurrences)
            });
            self.st.inspect_graphs.push(CachedGraph {
                view: self.view, scope, occurrences: with_occurrences, revision, overlays, graph: graph.clone(),
            });
        }
        graph
    }

    /// Resolve a user-provided symbol name/id to its `(DefId, stable_id, qualified, logical_file)`.
    pub(crate) fn resolve_symbol(&mut self, query: &str) -> Result<(DefId, String, String, String), String> {
        let packages = self.packages();
        let env = packages.env.clone();
        let symbol_ids = build_symbol_ids(&env);

        let mut exact = Vec::new();
        let mut suffix = Vec::new();
        let q_norm = query.trim();

        for (&def, (id, qualified)) in &symbol_ids {
            if env.fn_sig(def).is_none() {
                continue;
            }
            let Some(logical) = self.logical_of(def.file) else { continue };
            if id == q_norm || qualified == q_norm {
                exact.push((def, id.clone(), qualified.clone(), logical));
            } else if id.ends_with(&format!("::{q_norm}"))
                || qualified.ends_with(&format!("::{q_norm}"))
                || env.fn_sig(def).is_some_and(|s| s.name == q_norm)
            {
                suffix.push((def, id.clone(), qualified.clone(), logical));
            }
        }
        let mut matches = if !exact.is_empty() { exact } else { suffix };
        matches.sort_by(|a, b| a.1.cmp(&b.1));
        match matches.len() {
            0 => Err(format!("no function matching `{query}` found")),
            1 => Ok(matches.remove(0)),
            _ => {
                // Prefer project's own files over core/deps when unambiguous in project.
                let own: Vec<_> = matches.iter().filter(|m| m.3.starts_with("src/")).cloned().collect();
                if own.len() == 1 {
                    return Ok(own[0].clone());
                }
                let list: Vec<&str> = matches.iter().take(8).map(|m| m.1.as_str()).collect();
                Err(format!("ambiguous symbol `{query}`; matches: {}", list.join(", ")))
            }
        }
    }

    /// Extract structured CFG, locals, and ownership timeline for a function symbol.
    pub fn inspect_flow(&mut self, symbol: &str) -> Result<FunctionFlow, String> {
        let (def, stable_id, qualified, logical) = self.resolve_symbol(symbol)?;
        let packages = self.packages();
        let env = packages.env.clone();
        let (checked, _) = self
            .checked(&logical)
            .ok_or_else(|| format!("cannot type-check `{logical}`"))?;
        let body = checked
            .mir
            .iter()
            .find(|b| b.def == def)
            .ok_or_else(|| format!("function `{qualified}` has no MIR body"))?;
        let mut flow = function_flow(body, &stable_id, &qualified, &env);
        if let Some(info) = self.ide_info(&logical) {
            let locals: HashSet<_> = body.locals.iter().filter(|local| local.name.is_some()).map(|local| local.span).collect();
            flow.local_occurrences = info.refs.iter().filter_map(|reference| {
                let Symbol::Local { decl, .. } = reference.symbol else { return None };
                (locals.contains(&decl) && body.span.0 <= reference.span.0 && reference.span.1 <= body.span.1)
                    .then_some(reference.span)
            }).collect::<BTreeSet<_>>().into_iter().collect();
        }
        Ok(flow)
    }

    /// Compute a Flowistry-style program slice at byte `offset` in `file`.
    pub fn inspect_slice(
        &mut self,
        file: &str,
        offset: u32,
        direction: SliceDirection,
    ) -> Result<SliceResult, String> {
        let logical = self.normalize_logical(file);
        let packages = self.packages();
        let env = packages.env.clone();
        let symbol_ids = build_symbol_ids(&env);
        let (checked, _) = self
            .checked(&logical)
            .ok_or_else(|| format!("cannot inspect file `{logical}`"))?;
        let body = checked.mir.iter()
            .filter(|body| body.span.0 <= offset && offset < body.span.1)
            .min_by_key(|body| body.span.1 - body.span.0)
            .ok_or_else(|| format!("no function body at byte offset {offset} in `{logical}`"))?;
        let info = self.ide_info(&logical);
        let selection = info.as_ref().and_then(|info| {
            let mut candidates = info.refs.iter().filter_map(|reference| {
                let Symbol::Local { decl, .. } = reference.symbol else { return None };
                (reference.span.0 <= offset && offset < reference.span.1)
                    .then_some((decl, reference.span, reference.decl))
            });
            let one = candidates.next()?;
            candidates.all(|candidate| candidate == one).then_some(one)
        });
        let Some((decl, occurrence, declaration)) = selection else {
            return Err(format!("select a local variable at byte offset {offset} in `{logical}`"));
        };
        let local = body.locals.iter().position(|local| local.name.is_some() && local.span == decl)
            .ok_or_else(|| "selected variable has no MIR local in this function".to_string())?;
        let stable_id = symbol_ids.get(&body.def)
            .map_or_else(|| body.name.clone(), |(id, _)| id.clone());
        slice_local(body, &stable_id, local as u32, occurrence, declaration, direction, &env)
            .ok_or_else(|| "no dataflow evidence for this variable occurrence".to_string())
    }

    /// Extract the cross-function `Result`/`Option` error propagation graph for `scope`.
    pub fn inspect_error_flow(&mut self, scope: InspectScope) -> ErrorFlowGraph {
        if scope == InspectScope::All {
            self.require_all_core();
        }
        let packages = self.packages();
        let env = packages.env.clone();
        let symbol_ids = build_symbol_ids(&env);

        let mut nodes_map: BTreeMap<String, ErrorFlowNode> = BTreeMap::new();
        let mut edges: Vec<ErrorFlowEdge> = Vec::new();

        let mut files: Vec<(FileId, String, String)> = Vec::new();
        for pkg in env.scopes() {
            for &fid in &pkg.files {
                if let Some(logical) = self.logical_of(fid)
                    && scope.wants(&logical)
                {
                    files.push((fid, logical, pkg.path.clone()));
                }
            }
        }

        for (_, logical, pkg_path) in files {
            let Some((checked, _)) = self.checked(&logical) else { continue };
            let try_spans = self.parse(&logical).map_or_else(BTreeSet::new, |parse| {
                parse.parse.syntax().descendants()
                    .filter(|node| node.kind() == ebe_syntax::SyntaxKind::TRY_EXPR)
                    .map(|node| {
                        let range = node.text_range();
                        (range.start().into(), range.end().into())
                    }).collect()
            });
            for body in &checked.mir {
                let Some((from_id, from_q)) = symbol_ids.get(&body.def).cloned() else { continue };
                let summary = body_error_events(body, &env, &try_spans);
                if summary.return_error_type.is_none()
                    && summary.constructs.is_empty()
                    && summary.propagates.is_empty()
                    && summary.handles.is_empty()
                    && summary.discards.is_empty()
                    && summary.unresolved.is_empty()
                {
                    continue;
                }
                let line = body.lines.line_of(body.span.0);
                nodes_map.insert(from_id.clone(), ErrorFlowNode {
                    symbol_id: from_id.clone(),
                    qualified: from_q.clone(),
                    package: pkg_path.clone(),
                    file: logical.clone(),
                    line,
                    error_type: summary.return_error_type.clone().unwrap_or_else(|| "handled".into()),
                });
                for (err_ty, err_line) in summary.constructs {
                    edges.push(ErrorFlowEdge {
                        from: from_id.clone(),
                        to: from_id.clone(),
                        kind: ErrorFlowKind::Constructs,
                        error_type: err_ty,
                        line: err_line,
                    });
                }
                for (callee_def, err_ty, call_line) in summary.propagates {
                    if let Some((to_id, to_q)) = symbol_ids.get(&callee_def).cloned() {
                        let to_pkg = env.fn_sig(callee_def).map_or_else(String::new, |s| s.package.clone());
                        let to_file = self.logical_of(callee_def.file).unwrap_or_default();
                        nodes_map.entry(to_id.clone()).or_insert_with(|| ErrorFlowNode {
                            symbol_id: to_id.clone(),
                            qualified: to_q,
                            package: to_pkg,
                            file: to_file,
                            line: 0,
                            error_type: err_ty.clone(),
                        });
                        edges.push(ErrorFlowEdge {
                            from: to_id,
                            to: from_id.clone(),
                            kind: ErrorFlowKind::Propagates,
                            error_type: err_ty,
                            line: call_line,
                        });
                    }
                }
                for (kind, (callee_def, err_ty, call_line)) in summary.handles.into_iter()
                    .map(|event| (ErrorFlowKind::Handles, event))
                    .chain(summary.discards.into_iter().map(|event| (ErrorFlowKind::Discards, event)))
                    .chain(summary.unresolved.into_iter().map(|event| (ErrorFlowKind::Unresolved, event)))
                {
                    if let Some((to_id, to_q)) = symbol_ids.get(&callee_def).cloned() {
                        let to_pkg = env.fn_sig(callee_def).map_or_else(String::new, |s| s.package.clone());
                        let to_file = self.logical_of(callee_def.file).unwrap_or_default();
                        nodes_map.entry(to_id.clone()).or_insert_with(|| ErrorFlowNode {
                            symbol_id: to_id.clone(),
                            qualified: to_q,
                            package: to_pkg,
                            file: to_file,
                            line: 0,
                            error_type: err_ty.clone(),
                        });
                        edges.push(ErrorFlowEdge {
                            from: to_id,
                            to: from_id.clone(),
                            kind,
                            error_type: err_ty,
                            line: call_line,
                        });
                    }
                }
            }
        }

        edges.sort_by(|a, b| {
            a.from
                .cmp(&b.from)
                .then_with(|| a.to.cmp(&b.to))
                .then_with(|| a.line.cmp(&b.line))
        });
        edges.dedup();

        ErrorFlowGraph { nodes: nodes_map.into_values().collect(), edges }
    }

    /// Return the source text for a logical or absolute workspace file path.
    pub fn inspect_source(&mut self, file: &str) -> Result<String, String> {
        let logical = self.normalize_logical(file);
        self.text(&logical)
            .map(|(t, _)| t.to_string())
            .ok_or_else(|| format!("source file `{logical}` not found"))
    }

    fn normalize_logical(&self, file: &str) -> String {
        let p = Path::new(file);
        if p.is_absolute()
            && let Some(logical) = self.engine.logical(p)
        {
            return logical;
        }
        file.replace('\\', "/")
    }
}

impl Engine {
    pub fn inspect_graph(&self, view: View, scope: InspectScope, with_occurrences: bool) -> WorkspaceGraph {
        let mut s = self.session(view);
        let out = s.inspect_graph(scope, with_occurrences);
        s.flush();
        out
    }

    pub fn inspect_flow(&self, view: View, symbol: &str) -> Result<FunctionFlow, String> {
        let mut s = self.session(view);
        let out = s.inspect_flow(symbol);
        s.flush();
        out
    }

    /// The calls of the function `symbol`, nested in its loops, branches and closures.
    pub fn inspect_call_outline(&self, view: View, symbol: &str, scope: InspectScope) -> Result<ebe_inspect_model::CallOutline, String> {
        let mut s = self.session(view);
        let out = s.inspect_call_outline(symbol, scope);
        s.flush();
        out
    }

    pub fn inspect_slice(
        &self,
        view: View,
        file: &str,
        offset: u32,
        direction: SliceDirection,
    ) -> Result<SliceResult, String> {
        let mut s = self.session(view);
        let out = s.inspect_slice(file, offset, direction);
        s.flush();
        out
    }

    pub fn inspect_error_flow(&self, view: View, scope: InspectScope) -> ErrorFlowGraph {
        let mut s = self.session(view);
        let out = s.inspect_error_flow(scope);
        s.flush();
        out
    }

    pub fn inspect_source(&self, view: View, file: &str) -> Result<String, String> {
        let mut s = self.session(view);
        let out = s.inspect_source(file);
        s.flush();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_matching_rules() {
        assert!(glob_match("game/logic/**", "game/logic"));
        assert!(glob_match("game/logic/**", "game/logic/ai"));
        assert!(glob_match("game/logic/**", "game/logic/ai/path"));
        assert!(!glob_match("game/logic/**", "game/render"));
        assert!(glob_match("game::render::*", "game/render/gl"));
        assert!(!glob_match("game::render::*", "game/render/gl/shader"));
        assert!(glob_match("**", "anything/at/all"));
    }

    #[test]
    fn tarjan_detects_cycles() {
        let nodes = vec!["a".into(), "b".into(), "c".into(), "d".into()];
        let edges = vec![
            ("a".into(), "b".into()),
            ("b".into(), "a".into()),
            ("b".into(), "c".into()),
            ("c".into(), "d".into()),
        ];
        let sccs = tarjan_scc(&nodes, &edges);
        assert!(sccs.iter().any(|c| c.len() == 2 && c.contains(&"a".into()) && c.contains(&"b".into())));
    }
}
