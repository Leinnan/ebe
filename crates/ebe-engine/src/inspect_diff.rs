//! Semantic diffing and blast-radius analysis between two `WorkspaceGraph` snapshots
//! (typically a git base ref vs the current working tree).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use ebe_inspect_model::{
    BlastRadiusItem, CallEdge, CallKind, ChangeKind, InspectScope, PackageEdge, ReviewCluster,
    RuleViolation, SemanticDiff, SourceRange, SymbolChange, SymbolNode, WorkspaceGraph,
};

use crate::{Engine, View};

/// Compute the semantic diff, transitive blast radius, and review clusters between `base` and `head`.
pub fn diff_graphs(
    base: &WorkspaceGraph,
    head: &WorkspaceGraph,
    base_ref: &str,
    head_ref: &str,
) -> SemanticDiff {
    let base_syms: HashMap<&str, &SymbolNode> =
        base.symbols.iter().map(|s| (s.id.as_str(), s)).collect();
    let head_syms: HashMap<&str, &SymbolNode> =
        head.symbols.iter().map(|s| (s.id.as_str(), s)).collect();

    fn calls_by_from<'a>(edges: &'a [CallEdge]) -> HashMap<&'a str, BTreeSet<&'a str>> {
        let mut map: HashMap<&'a str, BTreeSet<&'a str>> = HashMap::new();
        for e in edges {
            // the impls of a trait are not calls its method makes: a new impl does not change it
            if e.kind.followed() && e.kind != CallKind::TraitImpl {
                map.entry(e.from.as_str()).or_default().insert(e.to.as_str());
            }
        }
        map
    }
    let base_calls = calls_by_from(&base.call_edges);
    let head_calls = calls_by_from(&head.call_edges);

    let mut symbol_changes = Vec::new();
    let mut cosmetic_collapsed = 0usize;
    let mut changed_ids: HashSet<String> = HashSet::new();

    // Check added & modified symbols
    for sym in &head.symbols {
        match base_syms.get(sym.id.as_str()) {
            None => {
                let added_calls: Vec<String> = head_calls
                    .get(sym.id.as_str())
                    .map(|s| s.iter().map(|x| (*x).to_string()).collect())
                    .unwrap_or_default();
                changed_ids.insert(sym.id.clone());
                symbol_changes.push(SymbolChange {
                    id: sym.id.clone(),
                    qualified: sym.qualified.clone(),
                    kind: sym.kind,
                    package: sym.package.clone(),
                    file: sym.file.clone(),
                    line: sym.start_line,
                    change: ChangeKind::Added,
                    old_signature: None,
                    new_signature: Some(sym.signature.clone()),
                    added_calls,
                    removed_calls: Vec::new(),
                    added_unchecked: sym.has_unchecked,
                    complexity_delta: sym.cyclomatic as i32,
                    base: None,
                    head: Some(SourceRange::of(sym)),
                });
            }
            Some(old) => {
                let old_c = base_calls.get(sym.id.as_str());
                let new_c = head_calls.get(sym.id.as_str());
                let added_calls: Vec<String> = new_c
                    .into_iter()
                    .flat_map(|s| s.iter())
                    .filter(|c| old_c.is_none_or(|o| !o.contains(*c)))
                    .map(|s| (*s).to_string())
                    .collect();
                let removed_calls: Vec<String> = old_c
                    .into_iter()
                    .flat_map(|s| s.iter())
                    .filter(|c| new_c.is_none_or(|n| !n.contains(*c)))
                    .map(|s| (*s).to_string())
                    .collect();
                let sig_changed = old.signature != sym.signature
                    || old.is_pub != sym.is_pub
                    || old.is_copy != sym.is_copy
                    || old.is_reflect != sym.is_reflect;
                let mir_changed = old.mir_hash != sym.mir_hash
                    || !added_calls.is_empty()
                    || !removed_calls.is_empty()
                    || old.unchecked_declaration != sym.unchecked_declaration
                    || old.unchecked_blocks != sym.unchecked_blocks;
                let cosmetic =
                    !sig_changed && !mir_changed && (old.doc != sym.doc || old.lines != sym.lines);

                if sig_changed || mir_changed {
                    let change = if sig_changed {
                        ChangeKind::SignatureChanged
                    } else {
                        ChangeKind::BehaviorChanged
                    };
                    changed_ids.insert(sym.id.clone());
                    symbol_changes.push(SymbolChange {
                        id: sym.id.clone(),
                        qualified: sym.qualified.clone(),
                        kind: sym.kind,
                        package: sym.package.clone(),
                        file: sym.file.clone(),
                        line: sym.start_line,
                        change,
                        old_signature: sig_changed.then(|| old.signature.clone()),
                        new_signature: sig_changed.then(|| sym.signature.clone()),
                        added_calls,
                        removed_calls,
                        added_unchecked: (!old.unchecked_declaration && sym.unchecked_declaration)
                            || sym.unchecked_blocks > old.unchecked_blocks,
                        complexity_delta: sym.cyclomatic as i32 - old.cyclomatic as i32,
                        base: Some(SourceRange::of(old)),
                        head: Some(SourceRange::of(sym)),
                    });
                } else if cosmetic {
                    cosmetic_collapsed += 1;
                    symbol_changes.push(SymbolChange {
                        id: sym.id.clone(),
                        qualified: sym.qualified.clone(),
                        kind: sym.kind,
                        package: sym.package.clone(),
                        file: sym.file.clone(),
                        line: sym.start_line,
                        change: ChangeKind::CosmeticOnly,
                        old_signature: None,
                        new_signature: None,
                        added_calls: Vec::new(),
                        removed_calls: Vec::new(),
                        added_unchecked: false,
                        complexity_delta: 0,
                        base: Some(SourceRange::of(old)),
                        head: Some(SourceRange::of(sym)),
                    });
                }
            }
        }
    }

    // Check removed symbols
    for old in &base.symbols {
        if !head_syms.contains_key(old.id.as_str()) {
            changed_ids.insert(old.id.clone());
            symbol_changes.push(SymbolChange {
                id: old.id.clone(),
                qualified: old.qualified.clone(),
                kind: old.kind,
                package: old.package.clone(),
                file: old.file.clone(),
                line: old.start_line,
                change: ChangeKind::Removed,
                old_signature: Some(old.signature.clone()),
                new_signature: None,
                added_calls: Vec::new(),
                removed_calls: Vec::new(),
                added_unchecked: false,
                complexity_delta: -(old.cyclomatic as i32),
                base: Some(SourceRange::of(old)),
                head: None,
            });
        }
    }

    symbol_changes.sort_by(|a, b| a.change.cmp(&b.change).then_with(|| a.id.cmp(&b.id)));

    // Package edges delta
    let base_pkg_edges: HashSet<(&str, &str)> =
        base.package_edges.iter().map(|e| (e.from.as_str(), e.to.as_str())).collect();
    let head_pkg_edges: HashSet<(&str, &str)> =
        head.package_edges.iter().map(|e| (e.from.as_str(), e.to.as_str())).collect();
    let new_package_edges: Vec<PackageEdge> = head
        .package_edges
        .iter()
        .filter(|e| !base_pkg_edges.contains(&(e.from.as_str(), e.to.as_str())))
        .cloned()
        .collect();
    let removed_package_edges: Vec<PackageEdge> = base
        .package_edges
        .iter()
        .filter(|e| !head_pkg_edges.contains(&(e.from.as_str(), e.to.as_str())))
        .cloned()
        .collect();

    // Call edges delta (by (from, to, kind))
    let base_call_set: HashSet<(&str, &str, CallKind)> =
        base.call_edges.iter().map(|e| (e.from.as_str(), e.to.as_str(), e.kind)).collect();
    let head_call_set: HashSet<(&str, &str, CallKind)> =
        head.call_edges.iter().map(|e| (e.from.as_str(), e.to.as_str(), e.kind)).collect();
    let new_call_edges: Vec<CallEdge> = head
        .call_edges
        .iter()
        .filter(|e| !base_call_set.contains(&(e.from.as_str(), e.to.as_str(), e.kind)))
        .cloned()
        .collect();
    let removed_call_edges: Vec<CallEdge> = base
        .call_edges
        .iter()
        .filter(|e| !head_call_set.contains(&(e.from.as_str(), e.to.as_str(), e.kind)))
        .cloned()
        .collect();

    // New rule violations
    let base_viol_keys: HashSet<(&str, &str, Option<&str>)> = base
        .violations
        .iter()
        .map(|v| (v.rule.as_str(), v.from.as_str(), v.to.as_deref()))
        .collect();
    let new_violations: Vec<RuleViolation> = head
        .violations
        .iter()
        .filter(|v| !base_viol_keys.contains(&(v.rule.as_str(), v.from.as_str(), v.to.as_deref())))
        .cloned()
        .collect();

    // A witness must exist in one snapshot. Traversing the union could splice
    // an old edge onto a new one and report a path that never existed.
    let mut review_clusters = build_review_clusters(&symbol_changes, base, head, &new_violations);
    let mut affected: BTreeMap<String, BlastRadiusItem> = BTreeMap::new();
    let snapshots = [(reverse_calls(head), "head"), (reverse_calls(base), "base")];
    for cluster in &mut review_clusters {
        let mut cluster_affected = BTreeSet::new();
        for (reverse_calls, label) in &snapshots {
            let mut visited: HashSet<&str> = cluster.symbols.iter().map(String::as_str).collect();
            let mut queue: VecDeque<_> =
                cluster.symbols.iter().map(|id| vec![id.as_str()]).collect();
            while let Some(path) = queue.pop_front() {
                for &(caller, declaration) in
                    reverse_calls.get(path.last().unwrap()).into_iter().flatten()
                {
                    if !visited.insert(caller) {
                        continue;
                    }
                    let mut next = path.clone();
                    next.push(caller);
                    // the method a trait declares is on the way to its callers, and is not
                    // itself affected by a change of an impl
                    if !declaration
                        && let Some(sym) = head_syms.get(caller)
                        && !changed_ids.contains(caller)
                    {
                        cluster_affected.insert(caller);
                        let distance = next.len() - 1;
                        if affected.get(caller).is_none_or(|item| item.distance > distance) {
                            affected.insert(
                                caller.to_string(),
                                BlastRadiusItem {
                                    symbol_id: sym.id.clone(),
                                    qualified: sym.qualified.clone(),
                                    package: sym.package.clone(),
                                    file: sym.file.clone(),
                                    line: sym.start_line,
                                    distance,
                                    via: next.iter().map(|id| id.to_string()).collect(),
                                    via_revision: label.to_string(),
                                },
                            );
                        }
                    }
                    queue.push_back(next);
                }
            }
        }
        cluster.blast_radius_count = cluster_affected.len();
        cluster.priority += cluster.blast_radius_count * 2;
        if cluster.blast_radius_count > 0 {
            cluster.reasons.push(counted(
                cluster.blast_radius_count,
                "unchanged function reaches it",
                "unchanged functions reach it",
            ));
        }
    }
    review_clusters
        .sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.symbols.cmp(&b.symbols)));
    let mut blast_radius: Vec<_> = affected.into_values().collect();
    blast_radius
        .sort_by(|a, b| a.distance.cmp(&b.distance).then_with(|| a.symbol_id.cmp(&b.symbol_id)));

    SemanticDiff {
        base_ref: base_ref.to_string(),
        head_ref: head_ref.to_string(),
        base_commit: None,
        head_revision: head.revision,
        scope: head.analysis.scope,
        unresolved_calls: base
            .call_edges
            .iter()
            .chain(&head.call_edges)
            .filter(|edge| edge.kind == CallKind::ClosureOrDyn)
            .count(),
        symbol_changes,
        new_package_edges,
        removed_package_edges,
        new_call_edges,
        removed_call_edges,
        blast_radius,
        new_violations,
        review_clusters,
        cosmetic_collapsed,
    }
}

/// Who calls what, callee first. A method of an impl is called by the method its trait
/// declares (`true`): by whoever calls that for a type parameter or a `dyn` value.
fn reverse_calls(graph: &WorkspaceGraph) -> BTreeMap<&str, BTreeSet<(&str, bool)>> {
    let mut callers: BTreeMap<&str, BTreeSet<(&str, bool)>> = BTreeMap::new();
    for edge in &graph.call_edges {
        if edge.kind.followed() {
            callers
                .entry(&edge.to)
                .or_default()
                .insert((&edge.from, edge.kind == CallKind::TraitImpl));
        }
    }
    callers
}

/// `3 changed symbols`, `1 changed symbol`.
fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn build_review_clusters(
    changes: &[SymbolChange],
    base: &WorkspaceGraph,
    head: &WorkspaceGraph,
    new_violations: &[RuleViolation],
) -> Vec<ReviewCluster> {
    let meaningful: Vec<&SymbolChange> =
        changes.iter().filter(|c| c.change != ChangeKind::CosmeticOnly).collect();
    if meaningful.is_empty() {
        return Vec::new();
    }
    let change_map: HashMap<&str, &SymbolChange> =
        meaningful.iter().map(|c| (c.id.as_str(), *c)).collect();
    let base_syms: HashMap<&str, &SymbolNode> =
        base.symbols.iter().map(|s| (s.id.as_str(), s)).collect();
    let head_syms: HashMap<&str, &SymbolNode> =
        head.symbols.iter().map(|s| (s.id.as_str(), s)).collect();

    // Connect changed symbols when either snapshot contains a relationship.
    let mut adj: HashMap<&str, HashSet<&str>> = HashMap::new();
    for c in &meaningful {
        adj.entry(c.id.as_str()).or_default();
    }
    for e in base.call_edges.iter().chain(&head.call_edges) {
        if change_map.contains_key(e.from.as_str()) && change_map.contains_key(e.to.as_str()) {
            adj.entry(e.from.as_str()).or_default().insert(e.to.as_str());
            adj.entry(e.to.as_str()).or_default().insert(e.from.as_str());
        }
    }
    for edge in base.type_edges.iter().chain(&head.type_edges) {
        if change_map.contains_key(edge.from.as_str()) && change_map.contains_key(edge.to.as_str())
        {
            adj.entry(&edge.from).or_default().insert(&edge.to);
            adj.entry(&edge.to).or_default().insert(&edge.from);
        }
    }

    let mut seen: HashSet<&str> = HashSet::new();
    let mut clusters = Vec::new();
    for c in &meaningful {
        if !seen.insert(c.id.as_str()) {
            continue;
        }
        let mut comp = Vec::new();
        let mut queue = VecDeque::from([c.id.as_str()]);
        while let Some(cur) = queue.pop_front() {
            comp.push(cur);
            if let Some(nbrs) = adj.get(cur) {
                for &n in nbrs {
                    if seen.insert(n) {
                        queue.push_back(n);
                    }
                }
            }
        }
        comp.sort();
        let comp_set: HashSet<&str> = comp.iter().copied().collect();
        let packages: Vec<String> = comp
            .iter()
            .filter_map(|id| change_map.get(id).map(|ch| ch.package.clone()))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let unchecked_bonus: usize = comp
            .iter()
            .filter(|id| change_map.get(*id).is_some_and(|ch| ch.added_unchecked))
            .count()
            * 10;
        let sig_bonus: usize = comp
            .iter()
            .filter(|id| {
                change_map.get(*id).is_some_and(|ch| ch.change == ChangeKind::SignatureChanged)
            })
            .count()
            * 5;
        let viol_bonus: usize = new_violations
            .iter()
            .filter(|v| comp_set.contains(v.from.as_str()) || packages.contains(&v.from))
            .count()
            * 15;
        let priority = unchecked_bonus + sig_bonus + viol_bonus + comp.len();
        let mut reasons = vec![counted(comp.len(), "changed symbol", "changed symbols")];
        for (bonus, weight, one, many) in [
            (sig_bonus, 5, "signature changed", "signatures changed"),
            (unchecked_bonus, 10, "adds `unchecked` code", "add `unchecked` code"),
            (viol_bonus, 15, "new rule violation", "new rule violations"),
        ] {
            if bonus > 0 {
                reasons.push(counted(bonus / weight, one, many));
            }
        }
        // the changed symbol the most functions depend on names the cluster
        let lead = comp
            .iter()
            .filter_map(|id| head_syms.get(id).or_else(|| base_syms.get(id)))
            .max_by(|a, b| a.fan_in.cmp(&b.fan_in).then_with(|| b.id.cmp(&a.id)))
            .map_or_else(|| comp[0].to_string(), |sym| sym.qualified.clone());
        let pkg_title = if packages.is_empty() {
            "root".to_string()
        } else {
            packages
                .iter()
                .map(|p| if p.is_empty() { "root" } else { p.as_str() })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let title = match comp.len() {
            1 => format!("{pkg_title}: {lead}"),
            n => format!("{pkg_title}: {lead} and {} more", n - 1),
        };
        clusters.push(ReviewCluster {
            title,
            packages,
            symbols: comp.into_iter().map(str::to_string).collect(),
            blast_radius_count: 0,
            priority,
            reasons,
        });
    }
    // symbols of one name in different packages of a cluster's title: tell them apart by id
    let mut titles: HashMap<String, usize> = HashMap::new();
    for cluster in &clusters {
        *titles.entry(cluster.title.clone()).or_default() += 1;
    }
    for cluster in &mut clusters {
        if titles[&cluster.title] > 1 {
            cluster.title = format!("{} ({})", cluster.title, cluster.symbols[0]);
        }
    }
    clusters.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.title.cmp(&b.title)));
    clusters
}

/// Resolve `base_ref` to the commit it names.
pub fn resolve_base_commit(root: &Path, base_ref: &str) -> Result<String, String> {
    if git_text(root, &["rev-parse", "--git-dir"]).is_err() {
        return Err(format!(
            "{} is not in a git repository: `ebe inspect diff` compares the saved working tree with a commit",
            root.display()
        ));
    }
    let resolve = |name: &str| {
        git_text(
            root,
            &["rev-parse", "--verify", "--end-of-options", &format!("{name}^{{commit}}")],
        )
    };
    resolve(base_ref).map_err(|error| {
        if base_ref == "HEAD~1" && resolve("HEAD").is_ok() {
            "cannot resolve the base ref `HEAD~1`: the repository has one commit. \
             Compare the working tree with that commit by `ebe inspect diff HEAD`".to_string()
        } else if resolve("HEAD").is_err() {
            format!("cannot resolve the base ref `{base_ref}`: the repository has no commit yet")
        } else {
            format!(
                "cannot resolve the base ref `{base_ref}` ({error}): pass a branch, a tag or a commit, as in `ebe inspect diff HEAD`"
            )
        }
    })
}

/// Extract and analyze the workspace at commit `sha` for `scope`, reporting progress through
/// `on_stage` as each step starts.
pub fn base_graph_with_progress(
    root: &Path,
    sha: &str,
    scope: InspectScope,
    on_stage: impl Fn(&str),
) -> Result<WorkspaceGraph, String> {
    on_stage(&format!("Extracting base commit {}", short_commit(sha)));
    let snapshot = base_workspace(root, sha)?;
    let snapshot_root = root.join(".ebe").join("inspect-base-v2").join(sha);
    let snapshot_root = dunce::canonicalize(&snapshot_root)
        .map_err(|error| format!("cannot resolve base snapshot path: {error}"))?;
    on_stage("Resolving base dependencies");
    validate_path_dependencies(&snapshot, &snapshot_root, &mut BTreeSet::new())?;
    crate::deps::sync(
        &snapshot,
        &crate::deps::SyncOptions { offline: true, locked: true, ..Default::default() },
    )
    .map_err(|error| {
        format!("cannot resolve pinned dependencies for base commit {}: {error}", short_commit(sha))
    })?;
    on_stage("Analyzing base workspace");
    let base_engine = Engine::open(&snapshot)
        .map_err(|e| format!("cannot open base snapshot `{}`: {e}", short_commit(sha)))?;
    Ok(base_engine.inspect_graph(View::Disk, scope, false))
}

/// Compute the diff of `head` against an already-loaded base graph.
pub fn diff_against_base(
    base_graph: &WorkspaceGraph,
    base_ref: &str,
    sha: &str,
    head: &WorkspaceGraph,
) -> Result<SemanticDiff, String> {
    require_complete(head, "working tree")?;
    require_complete(base_graph, base_ref)?;
    let mut diff = diff_graphs(base_graph, head, base_ref, "WORKING_TREE");
    diff.base_commit = Some(sha.to_string());
    Ok(diff)
}

/// Check that `graph` was produced from a complete analysis, naming it `label` in the error.
pub fn ensure_complete(graph: &WorkspaceGraph, label: &str) -> Result<(), String> {
    require_complete(graph, label)
}

fn short_commit(sha: &str) -> &str {
    &sha[..sha.len().min(12)]
}

/// Compare the saved working tree with a committed workspace, reporting progress through `on_stage`.
pub fn diff_git_ref_with_progress(
    root: &Path,
    base_ref: &str,
    scope: InspectScope,
    head: &WorkspaceGraph,
    on_stage: impl Fn(&str),
) -> Result<SemanticDiff, String> {
    require_complete(head, "working tree")?;
    on_stage(&format!("Resolving {base_ref}"));
    let sha = resolve_base_commit(root, base_ref)?;
    let base_graph = base_graph_with_progress(root, &sha, scope, &on_stage)?;
    on_stage("Computing semantic diff");
    diff_against_base(&base_graph, base_ref, &sha, head)
}

/// Compare the saved working tree with a committed workspace.
pub fn diff_git_ref(
    root: &Path,
    base_ref: &str,
    scope: InspectScope,
    head: &WorkspaceGraph,
) -> Result<SemanticDiff, String> {
    diff_git_ref_with_progress(root, base_ref, scope, head, |_| {})
}

fn validate_path_dependencies(
    project: &Path,
    snapshot: &Path,
    visited: &mut BTreeSet<PathBuf>,
) -> Result<(), String> {
    let snapshot = dunce::canonicalize(snapshot)
        .map_err(|error| format!("base snapshot is unavailable: {error}"))?;
    validate_path_dependencies_inner(project, &snapshot, visited)
}

fn validate_path_dependencies_inner(
    project: &Path,
    snapshot: &Path,
    visited: &mut BTreeSet<PathBuf>,
) -> Result<(), String> {
    let manifest = crate::read_manifest(project)?;
    for (name, dependency) in manifest.dependencies.iter().chain(&manifest.dev_dependencies) {
        let Some(path) = &dependency.path else { continue };
        let local = dunce::canonicalize(project.join(path))
            .map_err(|error| format!("base path dependency `{name}` is unavailable: {error}"))?;
        if !local.starts_with(snapshot) {
            return Err(format!("base path dependency `{name}` is outside the committed snapshot"));
        }
        if visited.insert(local.clone()) {
            validate_path_dependencies_inner(&local, snapshot, visited)?;
        }
    }
    Ok(())
}

fn require_complete(graph: &WorkspaceGraph, label: &str) -> Result<(), String> {
    if graph.analysis.complete {
        return Ok(());
    }
    let details = graph
        .analysis
        .diagnostics
        .iter()
        .take(5)
        .map(|d| format!("{}:{}: {}", d.file, d.line, d.message))
        .collect::<Vec<_>>()
        .join("\n");
    Err(format!("analysis for {label} is incomplete\n{details}"))
}

fn git_text(dir: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|e| format!("failed to run git: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim_end_matches(['\r', '\n']).to_string())
}

fn read_pipe(pipe: impl Read + Send + 'static) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut pipe = pipe;
        let mut text = String::new();
        let _ = pipe.read_to_string(&mut text);
        text
    })
}

fn base_workspace(root: &Path, sha: &str) -> Result<PathBuf, String> {
    if !(sha.len() == 40 || sha.len() == 64) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("expected a resolved base commit".into());
    }
    let prefix = git_text(root, &["rev-parse", "--show-prefix"])?;
    let repo = git_text(root, &["rev-parse", "--show-toplevel"])?;
    let cache = root.join(".ebe").join("inspect-base-v2");
    let snapshot = cache.join(sha);
    if !snapshot.is_dir() {
        std::fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
        static NEXT_SNAPSHOT: AtomicU64 = AtomicU64::new(0);
        let stage = loop {
            let path = cache.join(format!(
                ".stage-{}-{}",
                std::process::id(),
                NEXT_SNAPSHOT.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&path) {
                Ok(()) => break path,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        };
        let result = (|| -> Result<(), String> {
            // the files as committed: with `core.autocrlf` set, as Windows' Git sets it, the
            // archive would have the line endings of a checkout on this machine instead
            let mut archive = Command::new("git")
                .args(["-c", "core.autocrlf=false", "archive", "--format=tar", sha])
                .current_dir(repo)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| e.to_string())?;
            let archive_errors = archive.stderr.take().map(read_pipe);
            let extraction = Command::new("tar")
                .args(["-xf", "-"])
                .current_dir(&stage)
                .stdin(archive.stdout.take().unwrap())
                .stderr(Stdio::piped())
                .spawn();
            let (extracted, tar_errors) = match extraction {
                Ok(mut tar) => {
                    let tar_errors = tar.stderr.take().map(read_pipe);
                    let status = tar.wait();
                    let errors =
                        tar_errors.and_then(|reader| reader.join().ok()).unwrap_or_default();
                    (status, errors)
                }
                Err(error) => (Err(error), String::new()),
            };
            let archived = archive.wait().map_err(|e| e.to_string())?;
            let archive_errors =
                archive_errors.and_then(|reader| reader.join().ok()).unwrap_or_default();
            let extracted = extracted.map_err(|e| e.to_string())?;
            if !archived.success() || !extracted.success() {
                let mut details = Vec::new();
                if !archived.success() {
                    let message = archive_errors.trim();
                    details.push(if message.is_empty() {
                        "git archive failed".to_string()
                    } else {
                        format!("git archive failed: {message}")
                    });
                }
                if !extracted.success() {
                    let message = tar_errors.trim();
                    details.push(if message.is_empty() {
                        "tar failed".to_string()
                    } else {
                        format!("tar failed: {message}")
                    });
                }
                return Err(format!("could not extract base commit {sha}: {}", details.join("; ")));
            }
            if let Err(error) = std::fs::rename(&stage, &snapshot)
                && !snapshot.is_dir()
            {
                return Err(format!("could not publish base snapshot: {error}"));
            }
            Ok(())
        })();
        if stage.exists() {
            let _ = std::fs::remove_dir_all(&stage);
        }
        result?;
    }
    Ok(snapshot.join(prefix))
}

/// Read a project source file as it appeared in an already-resolved Git base.
pub fn base_source(root: &Path, sha: &str, file: &str) -> Result<String, String> {
    let snapshot = base_workspace(root, sha)?;
    let engine = Engine::open(&snapshot)?;
    engine.inspect_source(View::Disk, file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ebe_inspect_model::{SymbolKind, WorkspaceMetrics};

    fn sym(id: &str, sig: &str, hash: &str, lines: usize) -> SymbolNode {
        SymbolNode {
            id: id.into(),
            name: id.rsplit("::").next().unwrap_or(id).into(),
            qualified: id.into(),
            kind: SymbolKind::Fn,
            package: "app".into(),
            file: "src/app.ebe".into(),
            start_line: 1,
            end_line: lines as u32,
            span: (0, 10),
            is_pub: true,
            signature: sig.into(),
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
            lines,
            blocks: 1,
            cyclomatic: 1,
            fan_in: 0,
            fan_out: 0,
            mir_hash: Some(hash.into()),
            identifier_span: (0, 0),
        }
    }

    #[test]
    fn classifies_behavior_signature_cosmetic_and_blast_radius() {
        let base = WorkspaceGraph {
            name: "demo".into(),
            symbols: vec![
                sym("app::leaf", "pub fn leaf() -> i64", "aaa", 5),
                sym("app::mid", "pub fn mid() -> i64", "bbb", 5),
                sym("app::top", "pub fn top() -> i64", "ccc", 5),
                sym("app::fmt_only", "pub fn fmt_only()", "ddd", 3),
            ],
            call_edges: vec![
                CallEdge {
                    from: "app::mid".into(),
                    to: "app::leaf".into(),
                    kind: CallKind::Direct,
                    file: "src/app.ebe".into(),
                    line: 2,
                    span: (0, 0),
                    loop_depth: 0,
                    conditional: false,
                    in_closure: false,
                },
                CallEdge {
                    from: "app::top".into(),
                    to: "app::mid".into(),
                    kind: CallKind::Direct,
                    file: "src/app.ebe".into(),
                    line: 3,
                    span: (0, 0),
                    loop_depth: 0,
                    conditional: false,
                    in_closure: false,
                },
            ],
            metrics: WorkspaceMetrics::default(),
            ..WorkspaceGraph::default()
        };
        let head = WorkspaceGraph {
            name: "demo".into(),
            symbols: vec![
                sym("app::leaf", "pub fn leaf() -> i64", "aaa_v2", 6),
                sym("app::mid", "pub fn mid() -> i64", "bbb", 5),
                sym("app::top", "pub fn top() -> i64", "ccc", 5),
                sym("app::fmt_only", "pub fn fmt_only()", "ddd", 8), // same mir_hash -> cosmetic
            ],
            call_edges: base.call_edges.clone(),
            metrics: WorkspaceMetrics::default(),
            ..WorkspaceGraph::default()
        };
        let diff = diff_graphs(&base, &head, "main", "HEAD");
        assert_eq!(diff.cosmetic_collapsed, 1);
        assert!(
            diff.symbol_changes
                .iter()
                .any(|c| c.id == "app::leaf" && c.change == ChangeKind::BehaviorChanged)
        );
        assert!(
            diff.symbol_changes
                .iter()
                .any(|c| c.id == "app::fmt_only" && c.change == ChangeKind::CosmeticOnly)
        );
        assert_eq!(diff.blast_radius.len(), 2);
        assert_eq!(diff.blast_radius[0].symbol_id, "app::mid");
        assert_eq!(diff.blast_radius[0].distance, 1);
        assert_eq!(diff.blast_radius[1].symbol_id, "app::top");
        assert_eq!(diff.blast_radius[1].distance, 2);
    }

    #[test]
    fn base_path_dependencies_survive_symlinked_root_and_snapshot() {
        let base = std::env::temp_dir().join(format!("ebe-inspect-symlink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let actual = base.join("repo");
        let snapshot = actual.join(".ebe/inspect-base-v2/abc");
        let project = snapshot.join("demo");
        let helper = snapshot.join("helper");
        std::fs::create_dir_all(&helper).unwrap();
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(
            project.join("ebe.toml"),
            "[package]\nname = \"demo\"\n[dependencies]\nhelper = { path = \"../helper\" }\n",
        )
        .unwrap();
        std::fs::write(helper.join("ebe.toml"), "[package]\nname = \"helper\"\n").unwrap();
        validate_path_dependencies(&project, &snapshot, &mut BTreeSet::new()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let linked = base.join("link");
            symlink(&actual, &linked).unwrap();
            let linked_snapshot = linked.join(".ebe/inspect-base-v2/abc");
            let linked_project = linked_snapshot.join("demo");
            validate_path_dependencies(&linked_project, &linked_snapshot, &mut BTreeSet::new())
                .unwrap();
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_change_says_where_the_symbol_is_written_on_each_side() {
        let graph =
            |symbols| WorkspaceGraph { name: "demo".into(), symbols, ..WorkspaceGraph::default() };
        let mut moved = sym("app::kept", "pub fn kept()", "v2", 9);
        moved.start_line = 4;
        moved.end_line = 12;
        let base = graph(vec![
            sym("app::kept", "pub fn kept()", "v1", 5),
            sym("app::gone", "pub fn gone()", "g", 3),
        ]);
        let head = graph(vec![moved, sym("app::new", "pub fn new()", "n", 2)]);
        let diff = diff_graphs(&base, &head, "main", "HEAD");
        let ranges = |id: &str| {
            let change = diff.symbol_changes.iter().find(|c| c.id == id).unwrap();
            let lines = |r: &Option<SourceRange>| {
                r.as_ref().map(|r| (r.file.clone(), r.start_line, r.end_line))
            };
            (lines(&change.base), lines(&change.head))
        };
        let file = || "src/app.ebe".to_string();
        assert_eq!(ranges("app::kept"), (Some((file(), 1, 5)), Some((file(), 4, 12))));
        assert_eq!(ranges("app::gone"), (Some((file(), 1, 3)), None));
        assert_eq!(ranges("app::new"), (None, Some((file(), 1, 2))));
    }
}
