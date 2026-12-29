//! End-to-end integration tests for `ebe inspect`:
//! semantic graph extraction, `[inspect.rules]` checking, MIR CFG & ownership timelines,
//! Flowistry-style dataflow slicing, `Result` `?` error propagation, semantic diffs,
//! and runtime call tracing (`Instrument::Trace`).

mod common;

use std::process::Command;

use common::{Workspace, render};
use ebe_engine::{Backend, BuildOptions, Instrument, View};
use ebe_inspect_model::{
    CallKind, CfgEdgeKind, ChangeKind, EntryKind, ErrorFlowKind, InspectScope, OwnershipKind,
    SliceDirection, SymbolKind, TypeEdgeKind,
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
    assert!(
        graph.package_edges.iter().any(|e| e.from == "logic" && e.to == "ui" && e.violates_rule)
    );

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
    assert!(
        graph.symbols.iter().any(|s| s.name == "Tag" && s.kind == SymbolKind::Struct && s.is_copy)
    );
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
    assert!(
        ef.edges
            .iter()
            .any(|e| e.kind == ErrorFlowKind::Constructs && e.from.contains("parse_positive"))
    );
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
            e.kind == ErrorFlowKind::Handles && e.from.contains("compute") && e.to.contains("main")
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

    assert!(
        diff.symbol_changes
            .iter()
            .any(|c| c.name_matches("helper") && c.change == ChangeKind::BehaviorChanged)
    );
    assert!(
        diff.symbol_changes
            .iter()
            .any(|c| c.name_matches("cosmetic") && c.change == ChangeKind::CosmeticOnly)
    );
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
        let options =
            BuildOptions { backend, instrument: Instrument::Trace, ..BuildOptions::default() };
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

        let trace = ebe_engine::trace::Trace::open(&trace_file, Some(&map_path), |_, _| {})
            .expect("load trace");
        let report = trace.report(1000);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(report.total_events, 26, "every call and return of main, 4 steps and 8 leaves");
        assert!(!report.flame.is_empty());
        assert!(!report.sequence.is_empty(), "expected root -> work package sequence");
        assert!(
            report
                .dynamic_edges
                .iter()
                .any(|e| e.from.contains("step") && e.to.contains("leaf") && e.calls == 8),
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
        assert_eq!(
            ebe_engine::trace::perfetto::write_perfetto(&trace_file, &map, &mut proto).unwrap(),
            26
        );
    }
}

/// Build `main` with call tracing and run it with `env`; the trace and its map.
fn traced_run(
    ws: &Workspace,
    env: &[(&str, &str)],
) -> (std::process::Output, std::path::PathBuf, std::path::PathBuf) {
    traced_run_with_backend(ws, env, Backend::Cranelift)
}

fn traced_run_with_backend(
    ws: &Workspace,
    env: &[(&str, &str)],
    backend: Backend,
) -> (std::process::Output, std::path::PathBuf, std::path::PathBuf) {
    let engine = ws.engine();
    let built = engine.build_with(BuildOptions {
        backend,
        instrument: Instrument::Trace,
        ..BuildOptions::default()
    });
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
    let trace = ebe_engine::trace::Trace::open(&trace_file, Some(&map_path), |_, _| {})
        .expect("load trace");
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
    let trace = ebe_engine::trace::Trace::open(&trace_file, Some(&map_path), |_, _| {})
        .expect("load capped trace");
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
    let report = ebe_engine::trace::Trace::open(&trace_file, Some(&map_path), |_, _| {})
        .unwrap()
        .report(100);
    assert!(!report.recording.unfinished, "{:?}", report.warnings);
    // nothing returned: the calls are shown ending with the recording
    assert!(
        report.warnings.iter().any(|w| w.contains("had not returned")),
        "{:?}",
        report.warnings
    );
    assert_eq!(report.functions.iter().find(|f| f.name == "deep").map(|f| f.calls), Some(6));

    let (out, trace_file, map_path) = traced_run(&ws, &[("PANIC", "1")]);
    assert!(!out.status.success());
    let report = ebe_engine::trace::Trace::open(&trace_file, Some(&map_path), |_, _| {})
        .unwrap()
        .report(100);
    assert!(!report.recording.unfinished, "{:?}", report.warnings);
    assert_eq!(report.functions.iter().find(|f| f.name == "deep").map(|f| f.calls), Some(6));
}

#[test]
fn runtime_trace_leaves_out_excluded_functions() {
    let ws = Workspace::new(&[
        (
            "src/main.ebe",
            "use noise;\n\nfn main() {\n    println(\"{}\", noise::hash(3) + noise::smooth(4));\n}\n",
        ),
        (
            "src/noise/noise.ebe",
            "pub fn hash(x: u64) -> u64 {\n    x * 31\n}\n\npub fn smooth(x: u64) -> u64 {\n    hash(x) + 1\n}\n",
        ),
    ]);
    let engine = ws.engine();
    engine.set_trace_exclude(vec!["noise::hash".into()]);
    let built = engine
        .build_with(BuildOptions { instrument: Instrument::Trace, ..BuildOptions::default() });
    assert!(built.error.is_none(), "build failed: {:?}", built.error);
    let exe = built.output.expect("exe");
    let map_path = exe.parent().unwrap().join(ebe_engine::trace::MAP_FILE);
    let map = ebe_engine::trace::read_map(&map_path, Some(&map_path)).unwrap();
    assert_eq!(map.excluded, ["noise::hash"]);
    assert!(map.functions.iter().all(|f| f.name != "hash"));
    let trace_file = ws.path("run.ebetrace");
    let out = Command::new(&exe)
        .current_dir(&ws.root)
        .env("EBE_TRACE_FILE", &trace_file)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "218");
    let report = ebe_engine::trace::Trace::open(&trace_file, Some(&map_path), |_, _| {})
        .unwrap()
        .report(100);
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
    let slice =
        engine.inspect_slice(View::Disk, "src/main.ebe", offset, SliceDirection::Backward).unwrap();
    assert_eq!(slice.target_name, "x");
    assert!(slice.focus_spans.iter().any(|span| span.start_line == 4));
    assert!(slice.focus_spans.iter().all(|span| span.end_line < 7));
    assert!(
        engine.inspect_slice(View::Disk, "src/main.ebe", offset - 1, SliceDirection::Both).is_err()
    );
    let errors = engine.inspect_error_flow(View::Disk, InspectScope::Project);
    assert!(
        errors
            .edges
            .iter()
            .any(|edge| edge.to.ends_with("::discard") && edge.kind == ErrorFlowKind::Discards)
    );

    let graph = engine.inspect_graph(View::Disk, InspectScope::Project, true);
    let main = graph.symbols.iter().find(|symbol| symbol.name == "main").unwrap();
    assert_eq!(main.unchecked_blocks, 1);
    assert!(!main.unchecked_declaration);
    assert_eq!(
        graph
            .occurrences
            .iter()
            .filter(|occ| occ.symbol_id == main.id && occ.is_definition)
            .count(),
        1
    );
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
    assert!(
        graph
            .package_edges
            .iter()
            .any(|edge| edge.from == "bravo" && edge.to == "charlie" && !edge.in_cycle)
    );
}

const SHAPES: &str = r#"trait Shape {
    fn area(&self) -> i64;
}

struct Circle {
    r: i64,
}

struct Square {
    side: i64,
}

impl Shape for Circle {
    fn area(&self) -> i64 {
        3 * self.r * self.r
    }
}

impl Shape for Square {
    fn area(&self) -> i64 {
        self.side * self.side
    }
}

fn helper(x: i64) -> i64 {
    x + 1
}

fn main() {
    let c = Circle { r: 1 };
    let s = Square { side: 2 };
    println("{}", c.area() + s.area() + helper(1));
}
"#;

#[test]
fn trait_impl_methods_are_named_by_their_type_and_trait() {
    let base_ws = Workspace::single(SHAPES);
    let base = base_ws.engine().inspect_graph(View::Disk, InspectScope::Project, false);
    let methods = |graph: &ebe_inspect_model::WorkspaceGraph| -> Vec<(String, SymbolKind, u32)> {
        let mut found: Vec<_> = graph
            .symbols
            .iter()
            .filter(|s| s.name == "area")
            .map(|s| (s.id.clone(), s.kind, s.start_line))
            .collect();
        found.sort();
        found
    };
    assert_eq!(
        methods(&base),
        [
            ("root::Circle::Shape::area".to_string(), SymbolKind::Method, 14),
            ("root::Shape::area".to_string(), SymbolKind::Method, 2),
            ("root::Square::Shape::area".to_string(), SymbolKind::Method, 20),
        ]
    );
    let circle = base.symbols.iter().find(|s| s.id == "root::Circle::Shape::area").unwrap();
    assert_eq!(circle.qualified, "Circle::Shape::area");
    assert!(!base.symbols.iter().any(|s| s.id.contains('#')), "no id needs a number");
    // a known receiver calls its impl directly
    assert!(base.call_edges.iter().any(|e| {
        e.from == "root::main" && e.to == "root::Square::Shape::area" && e.kind == CallKind::Direct
    }));

    // A new impl in front of the others: the methods that were there keep their ids, and
    // the diff is the new type and its method.
    let tri = "struct Tri {\n    b: i64,\n}\n\nimpl Shape for Tri {\n    fn area(&self) -> i64 {\n        self.b\n    }\n}\n\n";
    let head_ws = Workspace::single(&SHAPES.replacen(
        "struct Circle {",
        &format!("{tri}struct Circle {{"),
        1,
    ));
    let head = head_ws.engine().inspect_graph(View::Disk, InspectScope::Project, false);
    assert_eq!(
        methods(&head),
        [
            ("root::Circle::Shape::area".to_string(), SymbolKind::Method, 24),
            ("root::Shape::area".to_string(), SymbolKind::Method, 2),
            ("root::Square::Shape::area".to_string(), SymbolKind::Method, 30),
            ("root::Tri::Shape::area".to_string(), SymbolKind::Method, 10),
        ]
    );
    let diff = ebe_engine::inspect_diff::diff_graphs(&base, &head, "base", "head");
    let changes: Vec<(&str, ChangeKind)> = diff
        .symbol_changes
        .iter()
        .filter(|c| c.change != ChangeKind::CosmeticOnly)
        .map(|c| (c.id.as_str(), c.change))
        .collect();
    assert_eq!(
        changes,
        [("root::Tri", ChangeKind::Added), ("root::Tri::Shape::area", ChangeKind::Added)]
    );
    assert!(diff.blast_radius.is_empty(), "{:?}", diff.blast_radius);
}

#[test]
fn trait_impl_ids_tell_apart_generic_types_trait_arguments_and_built_in_types() {
    let ws = Workspace::new(&[
        (
            "src/main.ebe",
            r#"use other;

trait Total {
    fn total(&self) -> i64;
}

trait Conv<T> {
    fn conv(&self) -> T;
}

struct Wrap<T> {
    inner: T,
}

struct Money {
    cents: i64,
}

impl<T> Total for Wrap<T> {
    fn total(&self) -> i64 { 1 }
}

impl Total for Vec<i64> {
    fn total(&self) -> i64 { 2 }
}

impl Total for Vec<bool> {
    fn total(&self) -> i64 { 3 }
}

impl Total for i64 {
    fn total(&self) -> i64 { *self }
}

impl Conv<i64> for Money {
    fn conv(&self) -> i64 { self.cents }
}

impl Conv<bool> for Money {
    fn conv(&self) -> bool { self.cents != 0 }
}

impl Total for Money {
    fn total(&self) -> i64 { self.cents }
}

impl Total for other::Money {
    fn total(&self) -> i64 { self.units }
}

impl Money {
    fn total_twice(&self) -> i64 { self.cents * 2 }
}

fn main() {
    let w = Wrap { inner: 1 };
    let m = Money { cents: 5 };
    let yes: bool = m.conv();
    let n: i64 = m.conv();
    let far = other::Money { units: 9 };
    println("{} {} {} {} {}", w.total() + w.inner, 4i64.total() + m.total_twice(), yes, n, m.total() + far.total());
}
"#,
        ),
        ("src/other/other.ebe", "pub struct Money {\n    pub units: i64,\n}\n"),
    ]);
    let engine = ws.engine();
    let result = engine.build();
    assert!(result.output.is_some(), "{}", render(&ws.root, &result));
    let graph = engine.inspect_graph(View::Disk, InspectScope::Project, false);
    let mut ids: Vec<&str> = graph
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Method && s.file == "src/main.ebe")
        .map(|s| s.id.as_str())
        .collect();
    ids.sort();
    assert_eq!(
        ids,
        [
            "root::Conv::conv",
            "root::Money::Conv<bool>::conv",
            "root::Money::Conv<i64>::conv",
            "root::Money::Total::total",
            "root::Money::total_twice",
            "root::Total::total",
            "root::Vec<bool>::Total::total",
            "root::Vec<i64>::Total::total",
            "root::Wrap::Total::total",
            "root::i64::Total::total",
            // two types of one name: the one of another package is named with its package
            "root::other::Money::Total::total",
        ]
    );
}

const DISPATCH: &str = r#"trait Shape {
    fn area(&self) -> i64;
}

struct Circle {
    r: i64,
}

struct Square {
    side: i64,
}

impl Shape for Circle {
    fn area(&self) -> i64 {
        circle_area(self.r)
    }
}

impl Shape for Square {
    fn area(&self) -> i64 {
        square_area(self.side)
    }
}

fn circle_area(r: i64) -> i64 {
    3 * r * r
}

fn square_area(s: i64) -> i64 {
    s * s
}

fn static_area<T: Shape>(s: &T) -> i64 {
    s.area()
}

fn dyn_area(s: &dyn Shape) -> i64 {
    s.area()
}

fn boxed_area(s: Box<dyn Shape>) -> i64 {
    s.area()
}

fn apply(f: |i64| -> i64, x: i64) -> i64 {
    f(x)
}

fn main() {
    let c = Circle { r: 1 };
    let s = Square { side: 2 };
    let a = static_area(&c) + static_area(&s) + dyn_area(&s) + boxed_area(Box::new(Circle { r: 2 }));
    println("{}", apply(|x| x + 1, a));
}
"#;

#[test]
fn calls_through_traits_and_dyn_lead_to_the_impls() {
    let ws = Workspace::single(DISPATCH);
    let engine = ws.engine();
    let result = engine.build();
    assert!(result.output.is_some(), "{}", render(&ws.root, &result));
    let graph = engine.inspect_graph(View::Disk, InspectScope::Project, false);
    let edges: Vec<(&str, &str, CallKind, u32)> = graph
        .call_edges
        .iter()
        .filter(|e| {
            e.from.starts_with("root::") && (e.to.starts_with("root::") || e.to == "<indirect>")
        })
        .map(|e| (e.from.as_str(), e.to.as_str(), e.kind, e.line))
        .collect();
    let expected = [
        ("root::Circle::Shape::area", "root::circle_area", CallKind::Direct, 15),
        // from the method the trait declares to each impl, at the impl
        ("root::Shape::area", "root::Circle::Shape::area", CallKind::TraitImpl, 14),
        ("root::Shape::area", "root::Square::Shape::area", CallKind::TraitImpl, 20),
        ("root::Square::Shape::area", "root::square_area", CallKind::Direct, 21),
        // a closure: what runs is not known
        ("root::apply", "<indirect>", CallKind::ClosureOrDyn, 46),
        // a `dyn` value: the method is known, the impl is not
        ("root::boxed_area", "root::Shape::area", CallKind::DynDispatch, 42),
        ("root::dyn_area", "root::Shape::area", CallKind::DynDispatch, 38),
        ("root::static_area", "root::Shape::area", CallKind::TraitDispatch, 34),
    ];
    for edge in expected {
        assert!(edges.contains(&edge), "missing {edge:?} in {edges:#?}");
    }
    assert_eq!(
        edges.iter().filter(|e| e.2 == CallKind::ClosureOrDyn).count(),
        1,
        "only the closure call is indirect: {edges:#?}"
    );
    // an impl is not a call: the trait's method is called from three places
    let fan = |id: &str| {
        graph.symbols.iter().find(|s| s.id == id).map(|s| (s.fan_in, s.fan_out)).unwrap()
    };
    assert_eq!(fan("root::Shape::area"), (3, 0));
    assert_eq!(fan("root::Square::Shape::area"), (0, 1));

    let outline =
        engine.inspect_call_outline(View::Disk, "dyn_area", InspectScope::Project).unwrap();
    assert!(
        matches!(
            &outline.nodes[..],
            [ebe_inspect_model::OutlineNode {
                kind: ebe_inspect_model::OutlineKind::Call { target, call_kind: CallKind::DynDispatch, .. },
                ..
            }] if target == "root::Shape::area"
        ),
        "{:?}",
        outline.nodes
    );
}

#[test]
fn a_changed_impl_method_affects_the_callers_of_the_trait_method() {
    let base_ws = Workspace::single(DISPATCH);
    let head_ws = Workspace::single(
        &DISPATCH.replace("square_area(self.side)", "square_area(self.side) + circle_area(0)"),
    );
    let base = base_ws.engine().inspect_graph(View::Disk, InspectScope::Project, false);
    let head = head_ws.engine().inspect_graph(View::Disk, InspectScope::Project, false);
    let diff = ebe_engine::inspect_diff::diff_graphs(&base, &head, "base", "head");
    let changes: Vec<(&str, ChangeKind)> =
        diff.symbol_changes.iter().map(|c| (c.id.as_str(), c.change)).collect();
    assert_eq!(changes, [("root::Square::Shape::area", ChangeKind::BehaviorChanged)]);
    let radius: Vec<(&str, usize)> =
        diff.blast_radius.iter().map(|b| (b.symbol_id.as_str(), b.distance)).collect();
    // the method the trait declares is on the way, and is not itself listed
    assert_eq!(
        radius,
        [
            ("root::boxed_area", 2),
            ("root::dyn_area", 2),
            ("root::static_area", 2),
            ("root::main", 3)
        ]
    );
    let via = &diff.blast_radius.iter().find(|b| b.symbol_id == "root::static_area").unwrap().via;
    assert_eq!(via, &["root::Square::Shape::area", "root::Shape::area", "root::static_area"]);
    // only the closure call cannot be followed, once in each snapshot
    assert_eq!(diff.unresolved_calls, 2);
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
    let entries: Vec<(&str, bool)> =
        graph.entry_points.iter().map(|e| (e.symbol_id.as_str(), e.primary)).collect();
    assert_eq!(entries, [("root::main", true), ("bench::main", false)]);
    assert!(matches!(&graph.entry_points[1].kind, EntryKind::Bin { name } if name == "bench"));
    let entry = |id: &str| graph.symbols.iter().find(|s| s.id == id).map(|s| s.is_entry);
    assert_eq!(
        entry("tool::main"),
        Some(false),
        "a package the manifest does not run is no program"
    );
    assert_eq!(entry("bench::main"), Some(true));

    let edges = |to: &str| -> Vec<(u32, u8, bool, bool)> {
        graph
            .call_edges
            .iter()
            .filter(|e| e.from == "root::main" && e.to == to)
            .map(|e| (e.line, e.loop_depth, e.conditional, e.in_closure))
            .collect()
    };
    // `setup()` in the `for` iterable runs once; `step` in the loop body, the closure and the
    // `while` loop; `draw` in branches, a match arm and unconditionally at the end.
    assert_eq!(edges("root::setup"), [(18, 0, false, false), (19, 0, false, false)]);
    assert_eq!(
        edges("root::step"),
        [(20, 1, false, false), (27, 0, false, true), (29, 1, false, false)]
    );
    assert_eq!(
        edges("root::draw"),
        [(22, 1, true, false), (24, 1, true, false), (32, 0, true, false), (35, 0, false, false)]
    );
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
                OutlineKind::Call { target, call_kind, .. }
                    if *call_kind == ebe_inspect_model::CallKind::Direct =>
                {
                    target.rsplit("::").next().unwrap().to_string()
                }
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
    let source = |op: &str| {
        format!(
            "fn apply(x: i64, f: |i64| -> i64) -> i64 {{\n    f(x)\n}}\n\nfn main() {{\n    let y = apply(2, |x| x {op} 1);\n    let _ = y;\n}}\n"
        )
    };
    let base = Workspace::new(&[("src/main.ebe", &source("+"))]);
    let head = Workspace::new(&[("src/main.ebe", &source("-"))]);
    let base_g = base.engine().inspect_graph(View::Disk, InspectScope::Project, false);
    let head_g = head.engine().inspect_graph(View::Disk, InspectScope::Project, false);
    let diff = ebe_engine::inspect_diff::diff_graphs(&base_g, &head_g, "base", "head");
    assert!(
        diff.symbol_changes
            .iter()
            .any(|c| c.name_matches("main") && c.change == ChangeKind::BehaviorChanged),
        "{:?}",
        diff.symbol_changes
    );
}

/// Functions whose code holds the place a panic reports: `/`, `%`, an index, an assertion,
/// an `unwrap()` and a call of a `#[track_caller]` function.
const PANIC_SITES: &str = r#"fn rem(a: i32, b: i32) -> i32 {
    a % b
}

fn div(a: i32, b: i32) -> i32 {
    a / b
}

fn pick(v: &Vec<i32>) -> i32 {
    v[0]
}

fn checked(n: i32) -> i32 {
    assert(n > 0, "{} is not positive", n);
    n
}

fn first(v: &Vec<i32>) -> i32 {
    *v.first().unwrap()
}

#[track_caller]
fn percentage(p: i32) -> i32 {
    assert(p >= 0 && p <= 100, "{} is not a percentage", p);
    p
}

fn half() -> i32 {
    percentage(50)
}

fn add(a: i32, b: i32) -> i32 {
    a + b
}

fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(7);
    println("{} {} {} {}", rem(7, 2), div(7, 2), pick(&v), checked(1));
    println("{} {} {}", first(&v), half(), add(1, 2));
}
"#;

fn diff_of(base: &Workspace, head: &Workspace) -> ebe_inspect_model::SemanticDiff {
    let base_g = base.engine().inspect_graph(View::Disk, InspectScope::Project, false);
    let head_g = head.engine().inspect_graph(View::Disk, InspectScope::Project, false);
    assert!(
        base_g.analysis.complete && head_g.analysis.complete,
        "{:?} {:?}",
        base_g.analysis,
        head_g.analysis
    );
    ebe_engine::inspect_diff::diff_graphs(&base_g, &head_g, "base", "head")
}

fn meaningful(diff: &ebe_inspect_model::SemanticDiff) -> Vec<(&str, ChangeKind)> {
    diff.symbol_changes
        .iter()
        .filter(|c| c.change != ChangeKind::CosmeticOnly)
        .map(|c| (c.id.as_str(), c.change))
        .collect()
}

#[test]
fn lines_added_above_and_inside_functions_that_can_panic_change_nothing() {
    let base = Workspace::single(PANIC_SITES);
    // a comment above everything: every function moves down a line
    let above = Workspace::single(&format!("// a comment\n\n{PANIC_SITES}"));
    let diff = diff_of(&base, &above);
    assert_eq!(meaningful(&diff), [], "{:?}", diff.symbol_changes);
    assert_eq!(diff.blast_radius, []);

    // blank lines and comments inside the functions, in front of what can panic
    let inside = PANIC_SITES
        .replace("    a % b\n", "\n    // the remainder\n    a % b\n")
        .replace("    v[0]\n", "    // the first\n\n    v[0]\n")
        .replace("    assert(n > 0", "\n    assert(n > 0")
        .replace("    percentage(50)\n", "    // half\n    percentage(50)\n");
    assert_ne!(inside, PANIC_SITES);
    let diff = diff_of(&base, &Workspace::single(&inside));
    assert_eq!(meaningful(&diff), [], "{:?}", diff.symbol_changes);
    assert_eq!(diff.blast_radius, []);
    assert_eq!(diff.cosmetic_collapsed, 4);

    // what a function does is still compared
    let changed = Workspace::single(
        &PANIC_SITES.replace("a % b", "a / b").replace("assert(n > 0,", "assert(n > 1,"),
    );
    let diff = diff_of(&base, &changed);
    assert_eq!(
        meaningful(&diff),
        [
            ("root::checked", ChangeKind::BehaviorChanged),
            ("root::rem", ChangeKind::BehaviorChanged)
        ]
    );
    // and so is a string that only looks like the place of a panic
    let text = "fn where_() -> str {\n    \"src/main.ebe:7\"\n}\n\nfn main() {\n    println(\"{}\", where_());\n}\n";
    let diff =
        diff_of(&Workspace::single(text), &Workspace::single(&text.replace("ebe:7", "ebe:8")));
    assert_eq!(meaningful(&diff), [("root::where_", ChangeKind::BehaviorChanged)]);
}

#[test]
fn a_function_moved_within_its_package_or_its_file_is_not_a_change() {
    let helper = "fn helper(x: i64) -> i64 {\n    x / 2 + SHIFT\n}\n";
    let rest = "static SHIFT: i64 = shift();\n\nfn shift() -> i64 {\n    1\n}\n\nfn caller() -> i64 {\n    let twice = |x: i64| helper(x) * 2;\n    twice(1)\n}\n\nfn main() {\n    println(\"{}\", caller());\n}\n";
    let base = Workspace::single(&format!("{helper}\n{rest}"));

    // to another file of the package
    let moved = Workspace::new(&[("src/main.ebe", rest), ("src/helper.ebe", helper)]);
    let diff = diff_of(&base, &moved);
    assert_eq!(meaningful(&diff), [], "{:?}", diff.symbol_changes);
    assert_eq!(diff.blast_radius, []);

    // to the end of its file, behind the functions that call it
    let reordered = Workspace::single(&format!("{rest}\n{helper}"));
    let diff = diff_of(&base, &reordered);
    assert_eq!(meaningful(&diff), [], "{:?}", diff.symbol_changes);
    assert_eq!(diff.blast_radius, []);

    // moved and changed is a change, of the function alone
    let changed = Workspace::new(&[
        ("src/main.ebe", rest),
        ("src/helper.ebe", &helper.replace("x / 2", "x / 3")),
    ]);
    let diff = diff_of(&base, &changed);
    assert_eq!(meaningful(&diff), [("root::helper", ChangeKind::BehaviorChanged)]);
    let radius: Vec<&str> = diff.blast_radius.iter().map(|b| b.symbol_id.as_str()).collect();
    assert_eq!(radius, ["root::caller", "root::main"]);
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
        assert_eq!(
            (base.allocated_bytes, base.allocations, base.peak_bytes),
            (0, 0, base.live_bytes)
        );
        let measured = frames[1].memory.unwrap();
        assert_eq!(
            (measured.live_bytes, measured.peak_bytes),
            (base.live_bytes - 19, base.live_bytes + 67)
        );
        assert_eq!((measured.allocated_bytes, measured.allocations), (98, 3));
        assert!(!frames[2].complete && frames[2].memory.is_none());
        let resumed = frames[3].memory.unwrap();
        assert_eq!(
            (resumed.live_bytes, resumed.allocated_bytes, resumed.allocations),
            (base.live_bytes + 4, 0, 0)
        );
        assert!(!frames[4].complete && frames[4].memory.is_none());
        let step = trace.frames().find(|f| f.stream_id == simulation.id).unwrap();
        let step_memory = step.memory.unwrap();
        assert_eq!(
            (step_memory.live_bytes, step_memory.peak_bytes),
            (base.live_bytes - 16, base.live_bytes + 67)
        );
        assert_eq!((step_memory.allocated_bytes, step_memory.allocations), (67, 2));

        let regions: Vec<_> = trace.regions().collect();
        assert_eq!(
            regions.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["Startup", "Playing", "Update", "Playing", "During pause"]
        );
        assert!(regions[0].streams.is_empty());
        assert_eq!(regions[1].streams.len(), 2);
        assert!(!regions[1].complete);
        assert_eq!(step.region_id, Some(regions[2].id));
        assert_eq!(regions[2].parent_id, Some(regions[1].id));
        assert_eq!(regions[2].streams[0].median_memory, Some(step_memory));
        assert_eq!(regions[4].parent_id, Some(regions[3].id));
        assert_eq!(gameplay.stats.complete_frames, 3);
        assert_eq!(gameplay.stats.median_memory.unwrap().live_bytes, base.live_bytes);

        let page = trace
            .frame_page(
                0,
                gameplay.id,
                Some(regions[1].id),
                ebe_engine::trace::TracePageQuery {
                    from: 0,
                    to: u64::MAX,
                    minimum_ns: 0,
                    offset: 1,
                    limit: 1,
                },
            )
            .unwrap();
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

const DROPS_VALUES_AND_STATICS: &str = r#"struct Guard {
    id: i64,
}

fn drop_hook(id: i64) {
    println("dropped {}", id);
}

impl Drop for Guard {
    fn drop(&mut self) {
        drop_hook(self.id);
    }
}

struct Holder {
    guards: Vec<Guard>,
}

fn uses_guard() {
    let g = Guard { id: 1 };
    println("holding {}", g.id);
}

fn holds() {
    let mut h = Holder { guards: Vec::new() };
    h.guards.push(Guard { id: 2 });
}

fn init_limit() -> i64 {
    10
}

static LIMIT: i64 = init_limit();

fn double(x: i64) -> i64 {
    x * 2
}

fn apply_ptr(f: fn(i64) -> i64, x: i64) -> i64 {
    f(x)
}

fn never_used() -> i64 {
    3
}

fn main() {
    uses_guard();
    holds();
    println("{}", apply_ptr(double, 2) + LIMIT);
}
"#;

/// A function that runs is reached from `main` in the graph: through the destructor of a
/// value that is dropped, as a value that is passed on, or as the initializer of a static.
#[test]
fn drops_function_values_and_static_initializers_are_edges() {
    let ws = Workspace::single(DROPS_VALUES_AND_STATICS);
    let graph = ws.engine().inspect_graph(View::Disk, InspectScope::Project, false);
    assert!(graph.analysis.complete, "{:?}", graph.analysis);
    let edges: Vec<(&str, &str, CallKind)> = graph
        .call_edges
        .iter()
        .filter(|e| e.to.starts_with("root::") && e.kind != CallKind::Direct)
        .map(|e| (e.from.as_str(), e.to.as_str(), e.kind))
        .collect();
    for expected in [
        ("root::uses_guard", "root::Guard::Drop::drop", CallKind::ImplicitDrop),
        // a `Vec<Guard>` in a field drops its `Guard`s
        ("root::holds", "root::Guard::Drop::drop", CallKind::ImplicitDrop),
        ("root::main", "root::double", CallKind::FnValue),
        ("root::main", "root::LIMIT", CallKind::StaticUse),
    ] {
        assert!(edges.contains(&expected), "no edge {expected:?} in {edges:#?}");
    }
    // the initializer's calls are the static's
    assert!(
        graph.call_edges.iter().any(|e| e.from == "root::LIMIT"
            && e.to == "root::init_limit"
            && e.kind == CallKind::Direct),
        "{:#?}",
        graph.call_edges.iter().filter(|e| e.from == "root::LIMIT").collect::<Vec<_>>()
    );
    // each of them is followed, and only `never_used` has nothing coming in
    assert!(
        [CallKind::ImplicitDrop, CallKind::FnValue, CallKind::StaticUse]
            .iter()
            .all(|kind| kind.followed())
    );
    let fan_in = |id: &str| {
        graph.symbols.iter().find(|s| s.id == id).unwrap_or_else(|| panic!("no {id}")).fan_in
    };
    assert_eq!(
        [
            "root::drop_hook",
            "root::Guard::Drop::drop",
            "root::double",
            "root::init_limit",
            "root::never_used",
            "root::main"
        ]
        .map(fan_in),
        [1, 2, 1, 1, 0, 0]
    );
    // a drop is not a call that is written: the outline of `main` has none of these
    assert!(
        graph
            .call_edges
            .iter()
            .filter(|e| e.kind == CallKind::ImplicitDrop)
            .all(|e| !e.kind.written_call())
    );
}

const DECISIONS: &str = r#"// three guard clauses with early returns: 3 decisions
fn guards(n: i64) -> i64 {
    if n == 1 { return 10; }
    if n == 2 { return 20; }
    if n == 3 { return 30; }
    0
}

// the same 3 decisions without early returns
fn chain(n: i64) -> i64 {
    let mut r = 0;
    if n == 1 { r = 10; }
    if n == 2 { r = 20; }
    if n == 3 { r = 30; }
    r
}

fn parse(n: i64) -> Result<i64, i64> {
    if n < 0 { return Err(n); }
    Ok(n)
}

// each `?` is a way out
fn tries(n: i64) -> Result<i64, i64> {
    let a = parse(n)?;
    let b = parse(a - 1)?;
    Ok(a + b)
}

// what the compiler adds decides nothing: a bounds check, a division check, a drop
fn checked(v: &Vec<i64>, d: i64) -> i64 {
    let copy = v.clone();
    copy[0] / d
}

fn kinds(n: i64, ok: bool) -> i64 {
    let mut total = 0;
    for i in 0..n {
        total += i;
    }
    while total > 100 && ok {
        total -= 7;
    }
    match total {
        0 => 1,
        1 if ok => 2,
        _ => 3,
    }
}

fn main() {
    println("{} {} {}", guards(2), chain(2), kinds(3, true));
    let mut v = Vec::new();
    v.push(4);
    println("{}", checked(&v, 2));
    match tries(1) {
        Ok(v) => println("{}", v),
        Err(e) => println("err {}", e),
    }
}
"#;

#[test]
fn complexity_counts_the_decisions_however_the_function_returns() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[inspect.rules]\nmax_function_complexity = 2\n",
        &[("src/main.ebe", DECISIONS)],
    );
    let graph = ws.engine().inspect_graph(View::Disk, InspectScope::Project, false);
    assert!(graph.analysis.complete, "{:?}", graph.analysis);
    let cc = |name: &str| {
        graph
            .symbols
            .iter()
            .find(|s| s.qualified == name)
            .unwrap_or_else(|| panic!("no {name}"))
            .cyclomatic
    };
    assert_eq!(
        ["guards", "chain", "parse", "tries", "checked", "main"].map(cc),
        [4, 4, 2, 3, 1, 2],
    );
    // `for`, `while`, `&&`, two more arms and a guard
    assert_eq!(cc("kinds"), 7);
    let mut flagged: Vec<&str> = graph
        .violations
        .iter()
        .filter(|v| v.rule.starts_with("max_function_complexity"))
        .map(|v| v.from.rsplit("::").next().unwrap())
        .collect();
    flagged.sort_unstable();
    assert_eq!(flagged, ["chain", "guards", "kinds", "tries"], "{:#?}", graph.violations);
    let guards = graph
        .metrics
        .hotspots
        .iter()
        .find(|h| h.qualified == "guards")
        .expect("guards is a hotspot");
    assert_eq!((guards.cyclomatic, guards.fan_in), (4, 1));
    assert_eq!(guards.score, ebe_inspect_model::HotspotEntry::score_of(4, 1, guards.lines));
}

#[test]
fn deny_rules_name_the_root_package_and_report_a_side_that_matches_nothing() {
    let files = [
        ("src/main.ebe", "use ui;\n\nfn main() {\n    println(\"{}\", ui::show());\n}\n"),
        ("src/ui/ui.ebe", "pub fn show() -> i64 {\n    1\n}\n"),
    ];
    let rule = |from: &str, to: &str| {
        let manifest = format!(
            "[package]\nname = \"app\"\n\n[[inspect.rules.deny]]\nfrom = \"{from}\"\nto = \"{to}\"\n"
        );
        let ws = Workspace::with_manifest(&manifest, &files);
        let graph = ws.engine().inspect_graph(View::Disk, InspectScope::Project, false);
        assert!(graph.analysis.complete, "{:?}", graph.analysis);
        graph
            .violations
            .iter()
            .map(|v| (v.message.clone(), v.file.clone(), v.line))
            .collect::<Vec<_>>()
    };
    // the root package is `root`, as every message names it, and still `""`
    for from in ["root", ""] {
        let found = rule(from, "ui");
        assert_eq!(found.len(), 1, "{from:?}: {found:?}");
        assert!(found[0].0.starts_with("`root` must not depend on `ui`"), "{found:?}");
        assert_eq!((found[0].1.as_deref(), found[0].2), (Some("src/main.ebe"), Some(1)));
    }
    // a name no package has can never be violated: that is reported, not passed
    for (from, to, side, pattern) in [
        ("main", "ui", "from", "main"),
        ("uii", "ui", "from", "uii"),
        ("ui", "storage/**", "to", "storage/**"),
    ] {
        let found = rule(from, to);
        assert_eq!(found.len(), 1, "{from} -> {to}: {found:?}");
        assert!(
            found[0].0.starts_with(&format!("`{side} = \"{pattern}\"` matches no package"))
                && found[0].0.contains("`root`"),
            "{found:?}"
        );
        assert_eq!(found[0].1.as_deref(), Some("ebe.toml"));
    }
    // rules that hold: about packages there are, and about the core library
    assert_eq!(rule("ui", "root"), []);
    assert_eq!(rule("ui", "core/fs"), []);
}

const ERRORS: &str = r#"struct ParseError {
    at: i64,
}

enum StoreError {
    Parse(ParseError),
    Missing,
}

fn parse(n: i64) -> Result<i64, ParseError> {
    if n < 0 {
        return Err(ParseError { at: n });
    }
    Ok(n)
}

fn load(n: i64) -> Result<i64, StoreError> {
    let v = parse(n)?;
    if v == 0 {
        return Err(StoreError::Missing);
    }
    Ok(v + 1)
}

struct Countdown {
    left: i64,
}

impl Iterator for Countdown {
    type Item = i64;
    fn next(&mut self) -> Option<i64> {
        self.left -= 1;
        Some(self.left)
    }
}

fn total() -> i64 {
    let mut sum = 0;
    let down = Countdown { left: 3 };
    for n in down {
        if n < 0 {
            break;
        }
        sum += n;
    }
    sum
}

fn main() {
    println("{}", total());
    match load(1) {
        Ok(v) => println("{}", v),
        Err(_) => println("failed"),
    }
}
"#;

#[test]
fn error_flow_counts_functions_and_has_only_what_is_written() {
    let ws = Workspace::single(ERRORS);
    let engine = ws.engine();
    let flow = engine.inspect_error_flow(View::Disk, InspectScope::Project);
    assert!(flow.diagnostics.is_empty(), "{:?}", flow.diagnostics);
    let edges: Vec<(&str, &str, ErrorFlowKind, &str, Option<&str>)> = flow
        .edges
        .iter()
        .map(|e| (e.from.as_str(), e.to.as_str(), e.kind, e.error_type.as_str(), e.into.as_deref()))
        .collect();
    // `load` passes a `ParseError` on as a `StoreError`: the edge says both. The `?`
    // constructs nothing in `load`, and the `for` over `Countdown` handles no error.
    let mut expected = vec![
        ("root::parse", "root::parse", ErrorFlowKind::Constructs, "ParseError", None),
        ("root::parse", "root::load", ErrorFlowKind::Propagates, "ParseError", Some("StoreError")),
        ("root::load", "root::load", ErrorFlowKind::Constructs, "StoreError", None),
        ("root::load", "root::main", ErrorFlowKind::Handles, "StoreError", None),
    ];
    let mut found = edges.clone();
    found.sort_by_key(|e| (e.0, e.1, e.3));
    expected.sort_by_key(|e| (e.0, e.1, e.3));
    assert_eq!(found, expected);
    // `parse` and `load` return a `Result` and `next` an `Option`; `main` and `total` do not
    assert_eq!(flow.fallible_functions, 3);

    // code with errors: the flow says that it is not whole
    let broken = Workspace::single(&ERRORS.replace("Ok(v + 1)", "Ok(missing + 1)"));
    let flow = broken.engine().inspect_error_flow(View::Disk, InspectScope::Project);
    assert!(
        flow.diagnostics.iter().any(|d| d.file == "src/main.ebe" && d.message.contains("missing")),
        "{:?}",
        flow.diagnostics
    );
}

#[test]
fn review_clusters_have_titles_of_their_own_and_say_why_they_rank() {
    let files = |one: &str, two: &str, sig: &str| {
        vec![
            (
                "src/main.ebe".to_string(),
                format!(
                    "use alpha;\n\nfn first() -> i64 {{\n    {one}\n}}\n\nfn second() -> i64 {{\n    {two}\n}}\n\nfn scaled() -> i64 {{\n    alpha::scale(2{sig})\n}}\n\nfn main() {{\n    println(\"{{}}\", first() + second() + scaled());\n}}\n"
                ),
            ),
            (
                "src/alpha/alpha.ebe".to_string(),
                format!(
                    "pub fn scale(x: i64{}) -> i64 {{\n    x * 2\n}}\n",
                    if sig.is_empty() { "" } else { ", by: i64" }
                ),
            ),
        ]
    };
    let workspace = |files: Vec<(String, String)>| {
        let borrowed: Vec<(&str, &str)> =
            files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        Workspace::new(&borrowed)
    };
    let diff = diff_of(&workspace(files("1", "2", "")), &workspace(files("10", "20", ", 3")));
    let titles: Vec<&str> = diff.review_clusters.iter().map(|c| c.title.as_str()).collect();
    let unique: std::collections::BTreeSet<&str> = titles.iter().copied().collect();
    assert_eq!(unique.len(), titles.len(), "{titles:?}");
    assert_eq!(titles.len(), 3, "`first`, `second`, and `scale` with its caller: {titles:?}");
    assert!(titles.contains(&"root: first") && titles.contains(&"root: second"), "{titles:?}");
    // the order is by priority, and each cluster says what its priority is made of
    assert!(diff.review_clusters.windows(2).all(|pair| pair[0].priority >= pair[1].priority));
    assert!(
        diff.review_clusters.iter().all(|c| !c.reasons.is_empty()),
        "{:#?}",
        diff.review_clusters
    );
    let lead = &diff.review_clusters[0];
    assert!(lead.symbols.iter().any(|id| id == "alpha::scale"), "{lead:?}");
    assert!(lead.reasons.iter().any(|r| r == "1 signature changed"), "{lead:?}");
    let first = diff.review_clusters.iter().find(|c| c.title == "root: first").unwrap();
    assert_eq!(first.reasons[0], "1 changed symbol");
}

#[test]
fn a_function_passed_as_a_value_is_not_a_call_of_it() {
    let ws = Workspace::new(&[(
        "src/main.ebe",
        r#"fn triple(x: i64) -> i64 {
    x * 3
}

fn double(x: i64) -> i64 {
    x * 2
}

fn apply(f: |i64| -> i64, x: i64) -> i64 {
    f(x)
}

fn apply_fn(f: fn(i64) -> i64, x: i64) -> i64 {
    f(x)
}

fn main() {
    let a = apply(triple, 1);
    let b = apply_fn(double, 2);
    let c = apply(|x| triple(x), 3);
    println("{}", a + b + c);
}
"#,
    )]);
    let engine = ws.engine();
    let graph = engine.inspect_graph(View::Disk, InspectScope::Project, false);
    let edges = |to: &str| -> Vec<(u32, CallKind, bool)> {
        graph
            .call_edges
            .iter()
            .filter(|e| e.from == "root::main" && e.to == to)
            .map(|e| (e.line, e.kind, e.in_closure))
            .collect()
    };
    // `triple` where a closure is taken and `double` where a function pointer is: both are
    // passed. Only the closure written on line 20 calls `triple`.
    assert_eq!(
        edges("root::triple"),
        [(18, CallKind::FnValue, false), (20, CallKind::Direct, true)]
    );
    assert_eq!(edges("root::double"), [(19, CallKind::FnValue, false)]);

    let outline = engine.inspect_call_outline(View::Disk, "main", InspectScope::Project).unwrap();
    let mut passed = Vec::new();
    fn walk(nodes: &[ebe_inspect_model::OutlineNode], passed: &mut Vec<(String, u32, CallKind)>) {
        for node in nodes {
            if let ebe_inspect_model::OutlineKind::Call { target, call_kind, .. } = &node.kind
                && matches!(target.as_str(), "root::triple" | "root::double")
            {
                passed.push((target.clone(), node.line, *call_kind));
            }
            walk(&node.children, passed);
        }
    }
    walk(&outline.nodes, &mut passed);
    assert_eq!(
        passed,
        [
            ("root::triple".to_string(), 18, CallKind::FnValue),
            ("root::double".to_string(), 19, CallKind::FnValue),
            ("root::triple".to_string(), 20, CallKind::Direct),
        ],
        "the outline says the same as the graph",
    );
}

#[test]
fn an_enum_is_printed_as_it_is_declared() {
    let ws = Workspace::new(&[(
        "src/main.ebe",
        r#"struct ParseError {
    text: String,
}

enum AppError {
    Parse(ParseError),
    Missing { name: String, line: i64 },
    Unknown,
}

enum Level {
    Low,
    High = 10,
    Higher,
}

fn main() {
    let _ = AppError::Unknown;
    let _ = Level::Low;
}
"#,
    )]);
    let graph = ws.engine().inspect_graph(View::Disk, InspectScope::Project, false);
    let signature =
        |id: &str| graph.symbols.iter().find(|s| s.id == id).map(|s| s.signature.clone()).unwrap();
    assert_eq!(
        signature("root::AppError"),
        "enum AppError { Parse(ParseError), Missing { name: String, line: i64 }, Unknown }"
    );
    assert_eq!(signature("root::Level"), "enum Level { Low, High = 10, Higher }");
}

#[test]
fn a_trace_names_methods_by_their_type_and_generic_functions_by_their_arguments() {
    let ws = Workspace::new(&[(
        "src/main.ebe",
        r#"trait Shape {
    fn area(&self) -> i64;
    fn twice(&self) -> i64 {
        self.area() * 2
    }
}

struct Circle {
    r: i64,
}

struct Rect {
    w: i64,
}

impl Shape for Circle {
    fn area(&self) -> i64 {
        self.r * 3
    }
}

impl Shape for Rect {
    fn area(&self) -> i64 {
        self.w
    }
}

impl Rect {
    fn grown(&self) -> i64 {
        self.w + 1
    }
}

fn largest<T: Ord>(a: T, b: T) -> T {
    if a > b { a } else { b }
}

fn again(n: u64) -> u64 {
    if n == 0 { 0 } else { again(n - 1) + 1 }
}

fn main() {
    let c = Circle { r: 2 };
    let r = Rect { w: 5 };
    println("{} {} {} {}", c.area(), r.area(), c.twice(), r.grown());
    println("{} {} {}", largest(1, 2), largest(1.5, 0.5), again(40));
}
"#,
    )]);
    let (out, trace_file, map_path) = traced_run(&ws, &[]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let trace = ebe_engine::trace::Trace::open(&trace_file, Some(&map_path), |_, _| {})
        .expect("load trace");
    let report = trace.report(1000);
    let mut names: Vec<&str> = report.functions.iter().map(|f| f.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "Circle::Shape::area",
            "Rect::Shape::area",
            "Rect::grown",
            "Shape::twice<Circle>",
            "again",
            "largest<f64>",
            "largest<i32>",
            "main"
        ],
        "the two `area`s and the two `largest`s are told apart",
    );
    // every end of an edge is a function of the table, so a viewer can name it
    for edge in &report.dynamic_edges {
        for end in [&edge.from, &edge.to] {
            assert!(
                report.functions.iter().any(|f| &f.symbol_id == end),
                "{end} is not in the functions table"
            );
        }
    }
    // 40 calls of `again` inside one another take no longer than the first of them
    let again = report.functions.iter().find(|f| f.name == "again").unwrap();
    let recursive = report
        .dynamic_edges
        .iter()
        .find(|e| e.from == again.symbol_id && e.to == again.symbol_id)
        .unwrap();
    assert_eq!(recursive.calls, 40);
    assert!(
        recursive.total_ns <= again.inclusive_ns,
        "{} > {}",
        recursive.total_ns,
        again.inclusive_ns
    );
    assert!(recursive.total_ns <= report.total_ns);
}
