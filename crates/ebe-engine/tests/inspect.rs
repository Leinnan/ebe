//! End-to-end integration tests for `ebe inspect`:
//! semantic graph extraction, `[inspect.rules]` checking, MIR CFG & ownership timelines,
//! Flowistry-style dataflow slicing, `Result` `?` error propagation, semantic diffs,
//! and runtime call tracing (`Instrument::Trace`).

mod common;

use std::process::Command;

use common::{Workspace, render};
use ebe_engine::{Backend, BuildOptions, Instrument, View};
use ebe_inspect_model::{
    CfgEdgeKind, ChangeKind, EntryKind, ErrorFlowKind, InspectScope, OwnershipKind, SliceDirection,
    SymbolKind, TypeEdgeKind,
};

#[test]
fn graph_extracts_packages_calls_types_occurrences_and_rule_violations() {
    let manifest = r#"[package]
name = "app"

[inspect.rules]
no_package_cycles = true
max_function_complexity = 2

[[inspect.rules.deny]]
from = "logic"
to = "ui"
reason = "logic must not depend on ui"
"#;
    let ws = Workspace::with_manifest(
        manifest,
        &[
            (
                "src/main.ebe",
                r#"use logic;
use ui;

fn main() {
    let item = logic::make_item(5);
    ui::show(&item);
}
"#,
            ),
            (
                "src/logic/logic.ebe",
                r#"use ui;

pub trait Named {
    fn label(&self) -> str;
}

pub struct Item {
    pub id: i64,
    pub tag: ui::Tag,
}

impl Named for Item {
    fn label(&self) -> str {
        "item"
    }
}

pub fn make_item(n: i64) -> Item {
    let mut x = n;
    if x < 0 {
        x = 0;
    } else if x == 1 {
        x = 2;
    } else if x == 2 {
        x = 3;
    }
    Item { id: x, tag: ui::Tag { code: 1 } }
}
"#,
            ),
            (
                "src/ui/ui.ebe",
                r#"use logic;

#[copy]
pub struct Tag {
    pub code: i64,
}

pub fn show(x: &logic::Item) {
    let _ = x.id;
}
"#,
            ),
        ],
    );

    let engine = ws.engine();
    let graph = engine.inspect_graph(View::Disk, InspectScope::Project, true);
    assert_eq!(graph.name, "app");
    assert_eq!(graph.packages.len(), 3);
    assert!(graph.metrics.cycle_count >= 1, "expected cycle between logic and ui");
    assert!(graph.package_edges.iter().any(|e| e.from == "logic" && e.to == "ui" && e.violates_rule));

    // Verify rule violations: cycle, deny rule, and complexity > 2 on `make_item`.
    assert!(graph.violations.iter().any(|v| v.rule == "no_package_cycles"));
    assert!(graph.violations.iter().any(|v| v.rule.starts_with("deny(")));
    assert!(graph.violations.iter().any(|v| v.rule.starts_with("max_function_complexity")));

    // Verify type edges (`FieldContains` Item -> Tag and `TraitImpl` Item -> Named).
    assert!(graph.type_edges.iter().any(|e| {
        e.kind == TypeEdgeKind::FieldContains && e.from.ends_with("Item") && e.to.ends_with("Tag")
    }));
    assert!(graph.type_edges.iter().any(|e| {
        e.kind == TypeEdgeKind::TraitImpl && e.from.ends_with("Item") && e.to.ends_with("Named")
    }));

    // Verify symbols and SCIP occurrences.
    assert!(graph.symbols.iter().any(|s| s.name == "Tag" && s.kind == SymbolKind::Struct && s.is_copy));
    assert!(!graph.occurrences.is_empty());
}

#[test]
fn flow_slicing_and_error_propagation() {
    let ws = Workspace::new(&[(
        "src/main.ebe",
        r#"fn parse_positive(x: i64) -> Result<i64, str> {
    if x < 0 {
        return Err("negative");
    }
    Ok(x)
}

fn compute(n: i64) -> Result<i64, str> {
    let base = parse_positive(n)?;
    let mut acc = base;
    let mut i = 0;
    while i < 4 {
        acc = acc + i;
        i = i + 1;
    }
    let label = String::from("done");
    let moved = label;
    let _ = moved.len();
    Ok(acc)
}

fn main() {
    match compute(3) {
        Ok(v) => println("{}", v),
        Err(e) => println("{}", e),
    }
}
"#,
    )]);

    let engine = ws.engine();
    let flow = engine.inspect_flow(View::Disk, "compute").expect("flow");
    assert!(flow.blocks.iter().any(|b| b.is_loop_header), "expected loop header in CFG");
    assert!(flow.edges.iter().any(|e| e.kind == CfgEdgeKind::LoopBack), "expected loop back edge");
    assert!(
        flow.ownership.iter().any(|o| o.name == "label" && o.kind == OwnershipKind::Moved),
        "expected move event for `label`: {:?}",
        flow.ownership
    );
    assert!(
        flow.ownership.iter().any(|o| o.name == "moved" && o.kind == OwnershipKind::Dropped),
        "expected drop event for `moved`: {:?}",
        flow.ownership
    );

    // Slice around `acc` inside `compute`.
    let src = engine.inspect_source(View::Disk, "src/main.ebe").unwrap();
    let acc_off = src.find("let mut acc").expect("acc") as u32 + 8;
    let slice = engine
        .inspect_slice(View::Disk, "src/main.ebe", acc_off, SliceDirection::Both)
        .expect("slice");
    assert_eq!(slice.target_name, "acc");
    assert!(!slice.focus_spans.is_empty());
    assert!(slice.blocks.len() >= 2);

    // Error propagation graph: `parse_positive` constructs Err, `compute` propagates `?`, `main` handles.
    let ef = engine.inspect_error_flow(View::Disk, InspectScope::Project);
    assert!(ef.edges.iter().any(|e| e.kind == ErrorFlowKind::Constructs && e.from.contains("parse_positive")));
    assert!(
        ef.edges.iter().any(|e| {
            e.kind == ErrorFlowKind::Propagates
                && e.from.contains("parse_positive")
                && e.to.contains("compute")
        }),
        "edges={:?}",
        ef.edges
    );
    assert!(
        ef.edges.iter().any(|e| {
            e.kind == ErrorFlowKind::Handles
                && e.from.contains("compute")
                && e.to.contains("main")
        }),
        "edges={:?}",
        ef.edges
    );
}

#[test]
fn semantic_diff_classifies_changes_and_blast_radius() {
    let base_ws = Workspace::new(&[(
        "src/main.ebe",
        r#"fn helper(x: i64) -> i64 {
    x + 1
}

fn middle(x: i64) -> i64 {
    helper(x) * 2
}

fn cosmetic() -> i64 {
    10
}

fn main() {
    println("{} {}", middle(3), cosmetic());
}
"#,
    )]);
    let head_ws = Workspace::new(&[(
        "src/main.ebe",
        r#"fn helper(x: i64) -> i64 {
    x + 2
}

fn middle(x: i64) -> i64 {
    helper(x) * 2
}

/// Only a comment and extra blank lines were added here.
fn cosmetic() -> i64 {

    10
}

fn main() {
    println("{} {}", middle(3), cosmetic());
}
"#,
    )]);

    let base_g = base_ws.engine().inspect_graph(View::Disk, InspectScope::Project, false);
    let head_g = head_ws.engine().inspect_graph(View::Disk, InspectScope::Project, false);
    let diff = ebe_engine::inspect_diff::diff_graphs(&base_g, &head_g, "base", "head");

    assert!(diff.symbol_changes.iter().any(|c| c.name_matches("helper") && c.change == ChangeKind::BehaviorChanged));
    assert!(diff.symbol_changes.iter().any(|c| c.name_matches("cosmetic") && c.change == ChangeKind::CosmeticOnly));
    assert_eq!(diff.cosmetic_collapsed, 1);
    assert!(diff.blast_radius.iter().any(|b| b.qualified.contains("middle") && b.distance == 1));
    assert!(diff.blast_radius.iter().any(|b| b.qualified.contains("main") && b.distance == 2));
}

trait NameMatch {
    fn name_matches(&self, needle: &str) -> bool;
}
impl NameMatch for ebe_inspect_model::SymbolChange {
    fn name_matches(&self, needle: &str) -> bool {
        self.id.ends_with(needle) || self.qualified.ends_with(needle)
    }
}

#[test]
fn runtime_trace_records_flamegraph_sequence_and_perfetto() {
    let ws = Workspace::new(&[
        (
            "src/main.ebe",
            r#"use work;

fn main() {
    let mut sum = 0;
    for i in 0..4 {
        sum = sum + work::step(i);
    }
    println("{}", sum);
}
"#,
        ),
        (
            "src/work/work.ebe",
            r#"fn leaf(x: i64) -> i64 {
    x * 3 + 1
}

pub fn step(x: i64) -> i64 {
    leaf(x) + leaf(x + 1)
}
"#,
        ),
    ]);

    let mut backends = vec![Backend::Cranelift];
    if cfg!(feature = "llvm") {
        backends.push(Backend::Llvm);
    }
    for backend in backends {
        let engine = ws.engine();
        let options = BuildOptions {
            backend,
            instrument: Instrument::Trace,
            ..BuildOptions::default()
        };
        let built = engine.build_with(options);
        assert!(built.error.is_none(), "build failed ({backend:?}): {:?}", built.error);
        let rendered = render(&ws.root, &built);
        assert!(rendered.is_empty(), "{rendered}");
        let exe = built.output.expect("exe");
        let build_dir = exe.parent().expect("build dir");
        let map_path = build_dir.join(ebe_engine::trace::MAP_FILE);
        assert!(map_path.exists(), "missing trace-map.json");

        let trace_file = ws.path(&format!("run-{backend:?}.ebetrace"));
        let _ = std::fs::remove_file(&trace_file);
        let out = Command::new(&exe)
            .current_dir(&ws.root)
            .env("EBE_TRACE_FILE", &trace_file)
            .output()
            .expect("run traced exe");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "56");

        let trace = ebe_engine::trace::Trace::open(&trace_file, Some(&map_path), |_, _| {}).expect("load trace");
        let report = trace.report(1000);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(report.total_events, 26, "every call and return of main, 4 steps and 8 leaves");
        assert!(!report.flame.is_empty());
        assert!(!report.sequence.is_empty(), "expected root -> work package sequence");
        assert!(
            report.dynamic_edges.iter().any(|e| e.from.contains("step") && e.to.contains("leaf") && e.calls == 8),
            "dynamic_edges={:?}",
            report.dynamic_edges
        );
        assert_eq!(report.thread_info.len(), 1);
        assert_eq!(report.thread_info[0].name, "main");
        let map = ebe_engine::trace::read_map(&trace_file, Some(&map_path)).unwrap();
        let mut json = Vec::new();
        ebe_engine::trace::perfetto::write_chrome_json(&trace_file, &map, &mut json).unwrap();
        let json = String::from_utf8(json).unwrap();
        assert!(json.contains("\"traceEvents\""));
        assert!(json.contains("\"leaf\""));
        let mut proto = Vec::new();
        assert_eq!(ebe_engine::trace::perfetto::write_perfetto(&trace_file, &map, &mut proto).unwrap(), 26);
    }
}

/// Build `main` with call tracing and run it with `env`; the trace and its map.
fn traced_run(ws: &Workspace, env: &[(&str, &str)]) -> (std::process::Output, std::path::PathBuf, std::path::PathBuf) {
    traced_run_with_backend(ws, env, Backend::Cranelift)
}

fn traced_run_with_backend(
    ws: &Workspace,
    env: &[(&str, &str)],
    backend: Backend,
) -> (std::process::Output, std::path::PathBuf, std::path::PathBuf) {
    let engine = ws.engine();
    let built = engine.build_with(BuildOptions { backend, instrument: Instrument::Trace, ..BuildOptions::default() });
    assert!(built.error.is_none(), "build failed: {:?}", built.error);
    let rendered = render(&ws.root, &built);
    assert!(rendered.is_empty(), "{rendered}");
    let exe = built.output.expect("exe");
    let map_path = exe.parent().unwrap().join(ebe_engine::trace::MAP_FILE);
    let trace_file = ws.path("run.ebetrace");
    let _ = std::fs::remove_file(&trace_file);
    let out = Command::new(&exe)
        .current_dir(&ws.root)
        .env("EBE_TRACE_FILE", &trace_file)
        .envs(env.iter().copied())
        .output()
        .expect("run traced exe");
    (out, trace_file, map_path)
}

#[test]
fn runtime_trace_records_every_thread_and_stops_at_its_limit() {
    let ws = Workspace::new(&[(
        "src/main.ebe",
        r#"use core::thread;

fn leaf(x: u64) -> u64 {
    x + 1
}

fn spin(n: u64) -> u64 {
    let mut s = 0;
    for i in 0..n {
        s += leaf(i);
    }
    s
}

fn main() {
    let a = thread::spawn(|| spin(30000));
    let b = thread::spawn(|| spin(30000));
    let total = spin(30000) + a.join() + b.join();
    println("{}", total);
}
"#,
    )]);
    let (out, trace_file, map_path) = traced_run(&ws, &[]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let trace = ebe_engine::trace::Trace::open(&trace_file, Some(&map_path), |_, _| {}).expect("load trace");
    let report = trace.report(1000);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    // main, two closures, three spins and 90000 leaves: each a call and a return
    assert_eq!(report.total_events, 2 * (1 + 2 + 3 + 90_000));
    assert_eq!(report.thread_info.len(), 3);
    let leaf = report.functions.iter().find(|f| f.name == "leaf").unwrap();
    assert_eq!(leaf.calls, 90_000);
    let rec = ebe_engine::trace::format::scan(&trace_file).unwrap();
    assert_eq!(rec.ends.len(), 1);
    assert_eq!(rec.ends[0].kept, report.total_events);
    assert!(!rec.ends[0].capped);

    // a limit far below what the program records: the trace stops there and says so
    let (out, trace_file, map_path) = traced_run(&ws, &[("EBE_TRACE_MAX_BYTES", "20000")]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let size = std::fs::metadata(&trace_file).unwrap().len();
    assert!(size <= 20000, "{size} bytes");
    let rec = ebe_engine::trace::format::scan(&trace_file).unwrap();
    assert!(rec.ends[0].capped);
    let trace = ebe_engine::trace::Trace::open(&trace_file, Some(&map_path), |_, _| {}).expect("load capped trace");
    let report = trace.report(1000);
    assert!(report.recording.capped);
    assert!(report.total_events > 0 && report.total_events < 2 * 90_000);
}

#[test]
fn runtime_trace_is_written_by_exit_and_by_a_panic() {
    let ws = Workspace::new(&[(
        "src/main.ebe",
        r#"use core::env;
use core::process;

fn deep(n: u64) {
    if n == 0 {
        if env::var("PANIC").is_some() {
            panic("stop here");
        }
        process::exit(3);
    }
    deep(n - 1);
}

fn main() {
    deep(5);
}
"#,
    )]);
    let (out, trace_file, map_path) = traced_run(&ws, &[]);
    assert_eq!(out.status.code(), Some(3), "{}", String::from_utf8_lossy(&out.stderr));
    let report = ebe_engine::trace::Trace::open(&trace_file, Some(&map_path), |_, _| {}).unwrap().report(100);
    assert!(!report.recording.unfinished, "{:?}", report.warnings);
    // nothing returned: the calls are shown ending with the recording
    assert!(report.warnings.iter().any(|w| w.contains("had not returned")), "{:?}", report.warnings);
    assert_eq!(report.functions.iter().find(|f| f.name == "deep").map(|f| f.calls), Some(6));

    let (out, trace_file, map_path) = traced_run(&ws, &[("PANIC", "1")]);
    assert!(!out.status.success());
    let report = ebe_engine::trace::Trace::open(&trace_file, Some(&map_path), |_, _| {}).unwrap().report(100);
    assert!(!report.recording.unfinished, "{:?}", report.warnings);
    assert_eq!(report.functions.iter().find(|f| f.name == "deep").map(|f| f.calls), Some(6));
}

#[test]
fn runtime_trace_leaves_out_excluded_functions() {
    let ws = Workspace::new(&[
        ("src/main.ebe", "use noise;\n\nfn main() {\n    println(\"{}\", noise::hash(3) + noise::smooth(4));\n}\n"),
        ("src/noise/noise.ebe", "pub fn hash(x: u64) -> u64 {\n    x * 31\n}\n\npub fn smooth(x: u64) -> u64 {\n    hash(x) + 1\n}\n"),
    ]);
    let engine = ws.engine();
    engine.set_trace_exclude(vec!["noise::hash".into()]);
    let built = engine.build_with(BuildOptions { instrument: Instrument::Trace, ..BuildOptions::default() });
    assert!(built.error.is_none(), "build failed: {:?}", built.error);
    let exe = built.output.expect("exe");
    let map_path = exe.parent().unwrap().join(ebe_engine::trace::MAP_FILE);
    let map = ebe_engine::trace::read_map(&map_path, Some(&map_path)).unwrap();
    assert_eq!(map.excluded, ["noise::hash"]);
    assert!(map.functions.iter().all(|f| f.name != "hash"));
    let trace_file = ws.path("run.ebetrace");
    let out = Command::new(&exe).current_dir(&ws.root).env("EBE_TRACE_FILE", &trace_file).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "218");
    let report = ebe_engine::trace::Trace::open(&trace_file, Some(&map_path), |_, _| {}).unwrap().report(100);
    let names: Vec<&str> = report.functions.iter().map(|f| f.name.as_str()).collect();
    assert!(names.contains(&"smooth") && !names.contains(&"hash"), "{names:?}");
}

#[test]
fn audit_evidence_tracks_the_selected_occurrence() {
    let source = r#"fn produce() -> Result<i64, str> { Ok(1) }
fn discard() { let _ = produce(); }
fn values() -> i64 {
    let mut x = 1;
    // Unicode before the use: 東京
    let saved = x;
    x = 9;
    saved + x
}
fn main() { unchecked { discard(); } println("{}", values()); }
"#;
    let project = Workspace::new(&[("src/main.ebe", source)]);
    let engine = project.engine();
    let offset = source.find("= x;").unwrap() as u32 + 2;
    let slice = engine.inspect_slice(View::Disk, "src/main.ebe", offset, SliceDirection::Backward).unwrap();
    assert_eq!(slice.target_name, "x");
    assert!(slice.focus_spans.iter().any(|span| span.start_line == 4));
    assert!(slice.focus_spans.iter().all(|span| span.end_line < 7));
    assert!(engine.inspect_slice(View::Disk, "src/main.ebe", offset - 1, SliceDirection::Both).is_err());
    let errors = engine.inspect_error_flow(View::Disk, InspectScope::Project);
    assert!(errors.edges.iter().any(|edge| edge.to.ends_with("::discard") && edge.kind == ErrorFlowKind::Discards));

    let graph = engine.inspect_graph(View::Disk, InspectScope::Project, true);
    let main = graph.symbols.iter().find(|symbol| symbol.name == "main").unwrap();
    assert_eq!(main.unchecked_blocks, 1);
    assert!(!main.unchecked_declaration);
    assert_eq!(graph.occurrences.iter().filter(|occ| occ.symbol_id == main.id && occ.is_definition).count(), 1);
}

#[test]
fn package_cycle_marks_only_edges_within_the_same_component() {
    let project = Workspace::with_manifest(
        "[package]\nname = \"sample\"\n[inspect.rules]\nno_package_cycles = true\n",
        &[
            ("src/main.ebe", "use alpha;\nfn main() {}\n"),
            ("src/alpha/item.ebe", "use bravo;\n"),
            ("src/bravo/item.ebe", "use alpha;\nuse charlie;\n"),
            ("src/charlie/item.ebe", "use delta;\n"),
            ("src/delta/item.ebe", "use charlie;\n"),
        ],
    );
    let graph = project.engine().inspect_graph(View::Disk, InspectScope::Project, false);
    assert_eq!(graph.metrics.cycle_count, 2);
    assert_eq!(graph.violations.len(), 4);
    assert!(graph.violations.iter().all(|v| v.file.is_some() && v.line.is_some()));
    assert!(graph.package_edges.iter().any(|edge| edge.from == "bravo" && edge.to == "charlie" && !edge.in_cycle));
}

#[test]
fn call_sites_know_their_loops_branches_closures_and_entry_points() {
    let manifest = "[package]\nname = \"app\"\n\n[bin.bench]\npackage = \"bench\"\n";
    let main = r#"fn setup() -> i64 {
    3
}

fn step(n: i64) -> i64 {
    n + 1
}

fn draw(n: i64) {
    let _ = n;
}

fn apply(x: i64, f: |i64| -> i64) -> i64 {
    f(x)
}

fn main() {
    let mut total = setup();
    for i in 0..setup() {
        total = step(total);
        if i > 1 {
            draw(total);
        } else {
            draw(0);
        }
    }
    let doubled = apply(total, |x| step(x));
    while total < 100 {
        total = step(total);
    }
    match total {
        0 => draw(1),
        _ => {}
    }
    draw(doubled);
}
"#;
    let ws = Workspace::with_manifest(
        manifest,
        &[
            ("src/main.ebe", main),
            ("src/bench/main.ebe", "fn main() {\n    let _ = 1;\n}\n"),
            ("src/tool/tool.ebe", "fn main() {\n    let _ = 2;\n}\n"),
        ],
    );
    let engine = ws.engine();
    let graph = engine.inspect_graph(View::Disk, InspectScope::Project, false);

    // The root package's `main` is the primary entry even though `bench::main` sorts first.
    let entries: Vec<(&str, bool)> = graph.entry_points.iter().map(|e| (e.symbol_id.as_str(), e.primary)).collect();
    assert_eq!(entries, [("root::main", true), ("bench::main", false)]);
    assert!(matches!(&graph.entry_points[1].kind, EntryKind::Bin { name } if name == "bench"));
    let entry = |id: &str| graph.symbols.iter().find(|s| s.id == id).map(|s| s.is_entry);
    assert_eq!(entry("tool::main"), Some(false), "a package the manifest does not run is no program");
    assert_eq!(entry("bench::main"), Some(true));

    let edges = |to: &str| -> Vec<(u32, u8, bool, bool)> {
        graph.call_edges.iter()
            .filter(|e| e.from == "root::main" && e.to == to)
            .map(|e| (e.line, e.loop_depth, e.conditional, e.in_closure))
            .collect()
    };
    // `setup()` in the `for` iterable runs once; `step` in the loop body, the closure and the
    // `while` loop; `draw` in branches, a match arm and unconditionally at the end.
    assert_eq!(edges("root::setup"), [(18, 0, false, false), (19, 0, false, false)]);
    assert_eq!(edges("root::step"), [(20, 1, false, false), (27, 0, false, true), (29, 1, false, false)]);
    assert_eq!(edges("root::draw"), [(22, 1, true, false), (24, 1, true, false), (32, 0, true, false), (35, 0, false, false)]);
    let step = graph.symbols.iter().find(|s| s.id == "root::step").unwrap();
    assert_eq!(step.fan_in, 1, "the closure's call counts as one from `main`");

    let outline = engine.inspect_call_outline(View::Disk, "main", InspectScope::Project).unwrap();
    assert_eq!(outline.symbol_id, "root::main");
    let rendered = render_outline(&outline.nodes);
    assert_eq!(
        rendered,
        "setup@18\n\
         setup@19\n\
         loop for i in 0..setup()@19\n\
         \x20 step@20\n\
         \x20 if if i > 1@21\n\
         \x20   draw@22\n\
         \x20 else@23\n\
         \x20   draw@24\n\
         apply@27\n\
         closure |x|@27\n\
         \x20 step@27\n\
         loop while total < 100@28\n\
         \x20 step@29\n\
         match match total@31\n\
         \x20 arm 0@32\n\
         \x20   draw@32\n\
         draw@35\n",
    );
}

fn render_outline(nodes: &[ebe_inspect_model::OutlineNode]) -> String {
    use ebe_inspect_model::OutlineKind;
    fn walk(nodes: &[ebe_inspect_model::OutlineNode], depth: usize, out: &mut String) {
        for node in nodes {
            let label = match &node.kind {
                OutlineKind::Call { target, call_kind, .. } if *call_kind == ebe_inspect_model::CallKind::Direct =>
                    target.rsplit("::").next().unwrap().to_string(),
                OutlineKind::Call { .. } => continue,
                OutlineKind::Loop { header, .. } => format!("loop {header}"),
                OutlineKind::If { cond } => format!("if {cond}"),
                OutlineKind::Else => "else".into(),
                OutlineKind::Match { scrutinee } => format!("match {scrutinee}"),
                OutlineKind::MatchArm { pattern } => format!("arm {pattern}"),
                OutlineKind::Closure { params } => format!("closure {params}"),
            };
            out.push_str(&format!("{}{label}@{}\n", "  ".repeat(depth), node.line));
            walk(&node.children, depth + 1, out);
        }
    }
    let mut out = String::new();
    walk(nodes, 0, &mut out);
    out
}

#[test]
fn a_change_inside_a_closure_changes_the_function_it_is_written_in() {
    let source = |op: &str| format!(
        "fn apply(x: i64, f: |i64| -> i64) -> i64 {{\n    f(x)\n}}\n\nfn main() {{\n    let y = apply(2, |x| x {op} 1);\n    let _ = y;\n}}\n"
    );
    let base = Workspace::new(&[("src/main.ebe", &source("+"))]);
    let head = Workspace::new(&[("src/main.ebe", &source("-"))]);
    let base_g = base.engine().inspect_graph(View::Disk, InspectScope::Project, false);
    let head_g = head.engine().inspect_graph(View::Disk, InspectScope::Project, false);
    let diff = ebe_engine::inspect_diff::diff_graphs(&base_g, &head_g, "base", "head");
    assert!(
        diff.symbol_changes.iter().any(|c| c.name_matches("main") && c.change == ChangeKind::BehaviorChanged),
        "{:?}",
        diff.symbol_changes
    );
}

#[test]
fn runtime_trace_frames_measure_heap_across_threads_and_regions() {
    let ws = Workspace::new(&[(
        "src/main.ebe",
        r#"use core::sync::Atomic;
use core::thread;
use core::{SendPtr, trace_frame, trace_region};

static READY: Atomic<usize> = Atomic::new(0);
static FREE: Atomic<usize> = Atomic::new(0);
static FREED: Atomic<usize> = Atomic::new(0);
static STOP: Atomic<usize> = Atomic::new(0);

fn main() {
    let startup = trace_region("Startup");
    let ptr = SendPtr { ptr: unchecked { core::alloc_bytes(19, 16) } };
    let worker = thread::spawn_with(ptr, |ptr: SendPtr<u8>| {
        READY.store(1);
        while FREE.load() == 0 { thread::yield_now(); }
        unchecked { core::dealloc(ptr.ptr); }
        FREED.store(1);
        while STOP.load() == 0 { thread::yield_now(); }
    });
    while READY.load() == 0 { thread::yield_now(); }
    startup.finish();

    trace_frame("Gameplay").finish();
    let region = trace_region("Playing");
    let frame = trace_frame("Gameplay");
    let p = unchecked { core::alloc_bytes(31, 32) };
    let nested = trace_region("Update");
    let simulation = trace_frame("Simulation");
    trace_frame("Simulation").finish(); // already open on this stream
    let p = unchecked { core::grow_bytes(p, 0, 64, 32) };
    let zeroed = unchecked { core::alloc_zeroed_bytes(3, 16) };
    unchecked { core::dealloc_bytes(p, 0, 32); }
    FREE.store(1);
    while FREED.load() == 0 { thread::yield_now(); }
    nested.finish();
    simulation.finish(); // remains in Update
    unchecked { core::dealloc(zeroed); }
    frame.finish();

    let interrupted = trace_frame("Gameplay");
    core::trace_pause();
    let dormant = trace_region("During pause");
    trace_frame("Gameplay").finish();
    let other = unchecked { core::alloc_bytes(23, 16) };
    core::trace_resume();
    interrupted.finish();
    trace_frame("Gameplay").finish();
    dormant.finish();
    trace_frame("Gameplay").discard();
    {
        let _abandoned = trace_frame("Gameplay");
    }
    unchecked { core::dealloc(other); }
    region.finish();
    STOP.store(1);
    worker.join();
}
"#,
    )]);

    let mut cases = vec![(Backend::Cranelift, "system"), (Backend::Cranelift, "debug")];
    if cfg!(feature = "llvm") {
        cases.push((Backend::Llvm, "system"));
    }
    for (backend, heap) in cases {
        let (out, file, map) = traced_run_with_backend(&ws, &[("EBE_ALLOC", heap)], backend);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let trace = ebe_engine::trace::Trace::open(&file, Some(&map), |_, _| {}).unwrap();
        let report = trace.report(100);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        let segment = &report.frame_segments[0];
        let gameplay = &segment.streams[0];
        let simulation = &segment.streams[1];
        assert_eq!((&*gameplay.name, &*simulation.name), ("Gameplay", "Simulation"));
        let frames: Vec<_> = trace.frames().filter(|f| f.stream_id == gameplay.id).collect();
        assert_eq!(frames.iter().map(|f| f.number).collect::<Vec<_>>(), [1, 2, 3, 4, 6]);
        let base = frames[0].memory.unwrap();
        assert_eq!((base.allocated_bytes, base.allocations, base.peak_bytes), (0, 0, base.live_bytes));
        let measured = frames[1].memory.unwrap();
        assert_eq!((measured.live_bytes, measured.peak_bytes), (base.live_bytes - 19, base.live_bytes + 67));
        assert_eq!((measured.allocated_bytes, measured.allocations), (98, 3));
        assert!(!frames[2].complete && frames[2].memory.is_none());
        let resumed = frames[3].memory.unwrap();
        assert_eq!((resumed.live_bytes, resumed.allocated_bytes, resumed.allocations), (base.live_bytes + 4, 0, 0));
        assert!(!frames[4].complete && frames[4].memory.is_none());
        let step = trace.frames().find(|f| f.stream_id == simulation.id).unwrap();
        let step_memory = step.memory.unwrap();
        assert_eq!((step_memory.live_bytes, step_memory.peak_bytes), (base.live_bytes - 16, base.live_bytes + 67));
        assert_eq!((step_memory.allocated_bytes, step_memory.allocations), (67, 2));

        let regions: Vec<_> = trace.regions().collect();
        assert_eq!(regions.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Startup", "Playing", "Update", "Playing", "During pause"]);
        assert!(regions[0].streams.is_empty());
        assert_eq!(regions[1].streams.len(), 2);
        assert!(!regions[1].complete);
        assert_eq!(step.region_id, Some(regions[2].id));
        assert_eq!(regions[2].parent_id, Some(regions[1].id));
        assert_eq!(regions[2].streams[0].median_memory, Some(step_memory));
        assert_eq!(regions[4].parent_id, Some(regions[3].id));
        assert_eq!(gameplay.stats.complete_frames, 3);
        assert_eq!(gameplay.stats.median_memory.unwrap().live_bytes, base.live_bytes);

        let page = trace.frame_page(0, gameplay.id, Some(regions[1].id), ebe_engine::trace::TracePageQuery {
            from: 0, to: u64::MAX, minimum_ns: 0, offset: 1, limit: 1,
        }).unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(page.items[0].number, 3);
    }
}

#[test]
fn runtime_trace_preserves_open_spans_at_cap_and_truncation() {
    let ws = Workspace::new(&[(
        "src/main.ebe",
        r#"fn main() {
    let region = core::trace_region("R");
    core::trace_frame("S").finish();
    region.finish();
}
"#,
    )]);
    let read = |file: &std::path::Path, map: &std::path::Path, capped: bool| {
        let trace = ebe_engine::trace::Trace::open(file, Some(map), |_, _| {}).unwrap();
        let recording = trace.report(20).recording;
        assert_eq!(recording.capped, capped);
        assert_eq!(recording.unfinished, !capped);
        let frame = trace.frames().next().unwrap();
        assert!(!frame.complete && frame.memory.is_none());
        assert!(!trace.regions().next().unwrap().complete);
    };
    let (out, file, map) = traced_run(&ws, &[("EBE_TRACE_MAX_BYTES", "650")]);
    assert!(out.status.success());
    assert!(std::fs::metadata(&file).unwrap().len() <= 650);
    read(&file, &map, true);

    let (out, file, map) = traced_run(&ws, &[]);
    assert!(out.status.success());
    let bytes = std::fs::read(&file).unwrap();
    let mut reader = ebe_engine::trace::format::Reader::new(&bytes[..]);
    let cut = loop {
        let at = reader.offset() as usize;
        let item = reader.next_item().unwrap().expect("frame end marker");
        use ebe_engine::trace::format::{Item, Marker};
        if matches!(item, Item::Marker(Marker::FrameEnd { .. })) {
            break at + 8;
        }
    };
    std::fs::write(&file, &bytes[..cut]).unwrap();
    read(&file, &map, false);
}
