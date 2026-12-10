//! `ebe inspect`: interactive architecture/flow/diff/trace web UI, CLI queries & exports,
//! architectural rule checking, and stdio MCP server.

use std::io::{Cursor, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};
use std::sync::{Arc, Mutex};

use ebe_engine::trace::{Trace, TracePageQuery};

use clap::{Args, Subcommand, ValueEnum};
use ebe_daemon::client;
use ebe_daemon::proto::Request;
use ebe_inspect::export::{self, DiagramLevel};
use ebe_inspect::mcp::{self, InspectBackend};
use ebe_inspect::query;
use ebe_inspect_model::{
    ErrorFlowGraph, FunctionFlow, InspectRequest, InspectResponse, InspectScope, SemanticDiff,
    SliceDirection, SliceResult, WorkspaceGraph,
};
use tiny_http::{Header, Method, Response, Server};

#[derive(Clone, Copy, ValueEnum)]
pub enum CliScope {
    Project,
    Deps,
    All,
}

impl From<CliScope> for InspectScope {
    fn from(s: CliScope) -> Self {
        match s {
            CliScope::Project => InspectScope::Project,
            CliScope::Deps => InspectScope::WithDependencies,
            CliScope::All => InspectScope::All,
        }
    }
}

impl CliScope {
    fn as_str(self) -> &'static str {
        match self {
            CliScope::Project => "project",
            CliScope::Deps => "deps",
            CliScope::All => "all",
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum GraphFormat {
    Json,
    Mermaid,
    Dot,
    Scip,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum CliDiagramLevel {
    Packages,
    Calls,
    Types,
}

impl From<CliDiagramLevel> for DiagramLevel {
    fn from(l: CliDiagramLevel) -> Self {
        match l {
            CliDiagramLevel::Packages => DiagramLevel::Packages,
            CliDiagramLevel::Calls => DiagramLevel::Calls,
            CliDiagramLevel::Types => DiagramLevel::Types,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum OutputFormat {
    Pretty,
    Json,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum DiffFormat {
    Pretty,
    Markdown,
    Json,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum FlowFormat {
    Pretty,
    Mermaid,
    Json,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum TraceFormat {
    /// A summary: the flame graph's biggest calls, the functions with the most self time
    Pretty,
    /// Perfetto's protobuf trace (`.pftrace`), for ui.perfetto.dev
    Perfetto,
    /// Chrome Trace Event JSON, for small recordings
    ChromeJson,
    /// The full report as JSON
    Json,
}

#[derive(Args)]
pub struct InspectArgs {
    /// Start the live-reloading local web inspector UI (default when no subcommand is given)
    #[arg(long)]
    pub serve: bool,
    /// Port for the local web inspector UI
    #[arg(long, default_value_t = 8766)]
    pub port: u16,
    /// Open the inspector in the default web browser
    #[arg(long)]
    pub open: bool,
    /// Which packages to include: `project`, `deps`, or `all` (with `core`)
    #[arg(long, value_enum, default_value = "project", global = true)]
    pub scope: CliScope,
    /// Pre-load a semantic diff against this git ref in `--serve` mode
    #[arg(long, value_name = "REF")]
    pub diff: Option<String>,
    /// Pre-load a runtime `.ebetrace` file in `--serve` mode
    #[arg(long, value_name = "FILE")]
    pub trace: Option<PathBuf>,
    /// Pre-load coverage data (`.ebe/coverage/lcov.info` or `.ebe/coverage/counted`) in `--serve` mode
    #[arg(long, value_name = "PATH")]
    pub coverage: Option<PathBuf>,
    #[command(subcommand)]
    pub command: Option<InspectCommand>,
}

#[derive(Subcommand)]
pub enum InspectCommand {
    /// Export the semantic workspace graph as JSON, Mermaid, Graphviz DOT, or SCIP JSON
    Graph {
        #[arg(long, value_enum, default_value = "mermaid")]
        format: GraphFormat,
        #[arg(long, value_enum, default_value = "packages")]
        level: CliDiagramLevel,
        /// Write output to this file instead of standard output
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// Show transitive callers of a function or method
    Callers {
        symbol: String,
        #[arg(long, default_value_t = 2)]
        depth: usize,
        #[arg(long, value_enum, default_value = "pretty")]
        format: OutputFormat,
    },
    /// Show transitive callees of a function or method
    Callees {
        symbol: String,
        #[arg(long, default_value_t = 2)]
        depth: usize,
        #[arg(long, value_enum, default_value = "pretty")]
        format: OutputFormat,
    },
    /// Find the shortest call path from one symbol to another
    Path {
        from: String,
        to: String,
    },
    /// Rank functions by cyclomatic complexity, fan-in, and size
    Hotspots {
        #[arg(long, default_value_t = 15)]
        limit: usize,
        #[arg(long, value_enum, default_value = "pretty")]
        format: OutputFormat,
    },
    /// Check `[inspect.rules]` architectural boundaries, package cycles, and complexity limits
    Check {
        #[arg(long, value_enum, default_value = "pretty")]
        format: OutputFormat,
    },
    /// Compute a semantic diff, blast radius, and review clusters against a git ref
    Diff {
        /// Git base ref (branch, tag, or commit; defaults to `HEAD~1`)
        #[arg(default_value = "HEAD~1")]
        base_ref: String,
        #[arg(long, value_enum, default_value = "pretty")]
        format: DiffFormat,
    },
    /// Inspect the structured MIR control-flow graph and ownership lifecycle of a function
    Flow {
        symbol: String,
        #[arg(long, value_enum, default_value = "pretty")]
        format: FlowFormat,
    },
    /// Inspect Result/Option error construction, `?` propagation, and handling across the workspace
    Errors {
        #[arg(long, value_enum, default_value = "pretty")]
        format: FlowFormat,
    },
    /// Summarize a `.ebetrace` recording, or export it for Perfetto (`--format perfetto -o x.pftrace`)
    Trace {
        file: PathBuf,
        /// Optional path to `trace-map.json` (auto-detected beside trace file by default)
        #[arg(long)]
        map: Option<PathBuf>,
        #[arg(long, value_enum, default_value = "pretty")]
        format: TraceFormat,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// Start a read-only stdio JSON-RPC 2.0 MCP server exposing `ebe inspect` tools
    Mcp,
}

fn daemon_inspect(root: &Path, req: InspectRequest) -> Result<InspectResponse, String> {
    let resp = client::request(root, &Request::Inspect { request: req })?;
    if let Some(err) = resp.error {
        return Err(err);
    }
    resp.inspect.ok_or_else(|| "daemon returned no inspect payload".to_string())
}

fn fetch_graph(root: &Path, scope: InspectScope, with_occurrences: bool) -> Result<WorkspaceGraph, String> {
    match daemon_inspect(root, InspectRequest::Graph { scope, with_occurrences })? {
        InspectResponse::Graph(g) => Ok(*g),
        _ => Err("unexpected daemon inspect response".to_string()),
    }
}

fn fetch_flow(root: &Path, symbol: &str) -> Result<FunctionFlow, String> {
    match daemon_inspect(root, InspectRequest::Flow { symbol: symbol.to_string() })? {
        InspectResponse::Flow(f) => Ok(*f),
        _ => Err("unexpected daemon inspect response".to_string()),
    }
}

fn fetch_call_outline(root: &Path, symbol: &str, scope: InspectScope) -> Result<ebe_inspect_model::CallOutline, String> {
    match daemon_inspect(root, InspectRequest::CallOutline { symbol: symbol.to_string(), scope })? {
        InspectResponse::CallOutline(o) => Ok(*o),
        _ => Err("unexpected daemon inspect response".to_string()),
    }
}

fn fetch_slice(
    root: &Path,
    file: &str,
    offset: u32,
    direction: SliceDirection,
) -> Result<SliceResult, String> {
    match daemon_inspect(
        root,
        InspectRequest::Slice { file: file.to_string(), offset, direction },
    )? {
        InspectResponse::Slice(s) => Ok(*s),
        _ => Err("unexpected daemon inspect response".to_string()),
    }
}

fn fetch_errors(root: &Path, scope: InspectScope) -> Result<ErrorFlowGraph, String> {
    match daemon_inspect(root, InspectRequest::ErrorFlow { scope })? {
        InspectResponse::ErrorFlow(e) => Ok(*e),
        _ => Err("unexpected daemon inspect response".to_string()),
    }
}

fn fetch_source(root: &Path, file: &str) -> Result<String, String> {
    match daemon_inspect(root, InspectRequest::Source { file: file.to_string() })? {
        InspectResponse::Source { contents, .. } => Ok(contents),
        _ => Err("unexpected daemon inspect response".to_string()),
    }
}

struct DaemonBackend {
    root: PathBuf,
}

impl InspectBackend for DaemonBackend {
    fn graph(&mut self, scope: InspectScope) -> Result<WorkspaceGraph, String> {
        fetch_graph(&self.root, scope, false)
    }
    fn flow(&mut self, symbol: &str) -> Result<FunctionFlow, String> {
        fetch_flow(&self.root, symbol)
    }
    fn slice(
        &mut self,
        file: &str,
        offset: u32,
        direction: SliceDirection,
    ) -> Result<SliceResult, String> {
        fetch_slice(&self.root, file, offset, direction)
    }
    fn error_flow(&mut self, scope: InspectScope) -> Result<ErrorFlowGraph, String> {
        fetch_errors(&self.root, scope)
    }
    fn diff(&mut self, base_ref: &str, scope: InspectScope) -> Result<SemanticDiff, String> {
        let head = fetch_graph(&self.root, scope, false)?;
        ebe_engine::inspect_diff::diff_git_ref(&self.root, base_ref, scope, &head)
    }
}

fn emit_output(text: &str, out: Option<&Path>) -> Result<(), String> {
    match out {
        Some(path) => {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
            }
            std::fs::write(path, text)
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            eprintln!("wrote {}", path.display());
            Ok(())
        }
        None => {
            print!("{text}");
            Ok(())
        }
    }
}

pub fn run(root: &Path, args: InspectArgs) -> Result<ExitCode, String> {
    let scope: InspectScope = args.scope.into();
    match args.command {
        None => {
            serve(root, &args)?;
            Ok(ExitCode::SUCCESS)
        }
        Some(InspectCommand::Graph { format, level, out }) => {
            let need_occ = matches!(format, GraphFormat::Scip);
            let graph = fetch_graph(root, scope, need_occ)?;
            let text = match format {
                GraphFormat::Json => format!("{}\n", export::to_json(&graph)),
                GraphFormat::Mermaid => export::to_mermaid(&graph, level.into()),
                GraphFormat::Dot => export::to_dot(&graph, level.into()),
                GraphFormat::Scip => format!("{}\n", export::to_scip_json(&graph)),
            };
            emit_output(&text, out.as_deref())?;
            Ok(ExitCode::SUCCESS)
        }
        Some(InspectCommand::Callers { symbol, depth, format }) => {
            let graph = fetch_graph(root, scope, false)?;
            let (id, list) = query::callers(&graph, &symbol, depth)?;
            match format {
                OutputFormat::Json => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({ "symbol": id, "callers": list }))
                            .unwrap_or_default()
                    );
                }
                OutputFormat::Pretty => {
                    println!("Callers of {id} (depth <= {depth}):");
                    if list.is_empty() {
                        println!("  (none)");
                    }
                    for c in list {
                        let site = match (c.in_loop, c.conditional) {
                            (true, true) => ", in a loop, conditional",
                            (true, false) => ", in a loop",
                            (false, true) => ", conditional",
                            (false, false) => "",
                        };
                        println!(
                            "  hop {}  {:<36}  {}:{}  ({:?}{site})",
                            c.depth, c.qualified, c.file, c.line, c.kind
                        );
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(InspectCommand::Callees { symbol, depth, format }) => {
            let graph = fetch_graph(root, scope, false)?;
            let (id, list) = query::callees(&graph, &symbol, depth)?;
            match format {
                OutputFormat::Json => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({ "symbol": id, "callees": list }))
                            .unwrap_or_default()
                    );
                }
                OutputFormat::Pretty => {
                    println!("Callees of {id} (depth <= {depth}):");
                    if list.is_empty() {
                        println!("  (none)");
                    }
                    for c in list {
                        let site = match (c.in_loop, c.conditional) {
                            (true, true) => ", in a loop, conditional",
                            (true, false) => ", in a loop",
                            (false, true) => ", conditional",
                            (false, false) => "",
                        };
                        println!(
                            "  hop {}  {:<36}  {}:{}  ({:?}{site})",
                            c.depth, c.qualified, c.file, c.line, c.kind
                        );
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(InspectCommand::Path { from, to }) => {
            let graph = fetch_graph(root, scope, false)?;
            match query::shortest_path(&graph, &from, &to)? {
                Some(path) => {
                    println!("{}", path.join(" -> "));
                    Ok(ExitCode::SUCCESS)
                }
                None => {
                    println!("no call path found from `{from}` to `{to}`");
                    Ok(ExitCode::FAILURE)
                }
            }
        }
        Some(InspectCommand::Hotspots { limit, format }) => {
            let graph = fetch_graph(root, scope, false)?;
            match format {
                OutputFormat::Json => {
                    let top: Vec<_> = graph.metrics.hotspots.iter().take(limit).collect();
                    println!("{}", serde_json::to_string_pretty(&top).unwrap_or_default());
                }
                OutputFormat::Pretty => print!("{}", query::format_hotspots(&graph, limit)),
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(InspectCommand::Check { format }) => {
            let graph = fetch_graph(root, scope, false)?;
            match format {
                OutputFormat::Json => println!("{}", serde_json::to_string_pretty(&query::check_json(&graph)).unwrap()),
                OutputFormat::Pretty => print!("{}", query::format_violations(&graph)),
            }
            Ok(ExitCode::from(query::check_status(&graph).1))
        }
        Some(InspectCommand::Diff { base_ref, format }) => {
            let head = fetch_graph(root, scope, false)?;
            let diff = ebe_engine::inspect_diff::diff_git_ref(root, &base_ref, scope, &head)?;
            match format {
                DiffFormat::Pretty => print!("{}", query::format_diff_pretty(&diff)),
                DiffFormat::Markdown => print!("{}", export::diff_to_markdown(&diff)),
                DiffFormat::Json => {
                    println!("{}", serde_json::to_string_pretty(&diff).unwrap_or_default());
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(InspectCommand::Flow { symbol, format }) => {
            let flow = fetch_flow(root, &symbol)?;
            match format {
                FlowFormat::Pretty => print!("{}", query::format_flow_pretty(&flow)),
                FlowFormat::Mermaid => print!("{}", export::flow_to_mermaid(&flow)),
                FlowFormat::Json => {
                    println!("{}", serde_json::to_string_pretty(&flow).unwrap_or_default());
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(InspectCommand::Errors { format }) => {
            let ef = fetch_errors(root, scope)?;
            match format {
                FlowFormat::Pretty => print!("{}", query::format_error_flow_pretty(&ef)),
                FlowFormat::Mermaid => print!("{}", export::error_flow_to_mermaid(&ef)),
                FlowFormat::Json => {
                    println!("{}", serde_json::to_string_pretty(&ef).unwrap_or_default());
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(InspectCommand::Trace { file, map, format, out }) => {
            if matches!(format, TraceFormat::Perfetto | TraceFormat::ChromeJson) {
                export_trace(&file, map.as_deref(), format, out.as_deref())?;
                return Ok(ExitCode::SUCCESS);
            }
            let trace = open_trace_showing_progress(&file, map.as_deref())?;
            let text = match format {
                TraceFormat::Json => {
                    #[derive(serde::Serialize)]
                    struct JsonTrace<'a> {
                        #[serde(flatten)]
                        report: ebe_inspect_model::TraceReport,
                        #[serde(skip_serializing_if = "Vec::is_empty")]
                        frames: Vec<&'a ebe_inspect_model::TraceFrame>,
                        #[serde(skip_serializing_if = "Vec::is_empty")]
                        regions: Vec<&'a ebe_inspect_model::TraceRegion>,
                    }
                    let data = JsonTrace {
                        report: trace.report(5000),
                        frames: trace.frames().collect(),
                        regions: trace.regions().collect(),
                    };
                    format!("{}\n", serde_json::to_string_pretty(&data).map_err(|e| e.to_string())?)
                }
                _ => query::format_trace_pretty_with_regions(&trace.report(400), trace.regions()),
            };
            emit_output(&text, out.as_deref())?;
            Ok(ExitCode::SUCCESS)
        }
        Some(InspectCommand::Mcp) => {
            let mut backend = DaemonBackend { root: root.to_path_buf() };
            let stdin = std::io::stdin();
            let stdout = std::io::stdout();
            mcp::serve_stdio(&mut backend, stdin.lock(), stdout.lock())
                .map_err(|e| format!("MCP server I/O error: {e}"))?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

/// Read a trace, saying on a terminal how far it is when that takes a while.
fn open_trace_showing_progress(file: &Path, map: Option<&Path>) -> Result<Trace, String> {
    let show = std::io::stderr().is_terminal() && std::fs::metadata(file).is_ok_and(|m| m.len() > 64 << 20);
    let trace = Trace::open(file, map, |read, total| {
        if show && total > 0 {
            eprint!("\rReading the trace: {}%", read * 100 / total);
        }
    });
    if show {
        eprint!("\r\x1b[2K");
    }
    trace
}

/// `ebe inspect trace --format perfetto|chrome-json`: written as the trace is read.
fn export_trace(file: &Path, map: Option<&Path>, format: TraceFormat, out: Option<&Path>) -> Result<(), String> {
    let tmap = ebe_engine::trace::read_map(file, map)?;
    let stdout = std::io::stdout();
    let mut sink: Box<dyn Write> = match out {
        Some(path) => {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
            }
            let created = std::fs::File::create(path).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            Box::new(std::io::BufWriter::with_capacity(1 << 20, created))
        }
        None if format == TraceFormat::Perfetto && stdout.is_terminal() => {
            return Err("a Perfetto trace is binary: write it to a file with `-o trace.pftrace`".into());
        }
        None => Box::new(std::io::BufWriter::with_capacity(1 << 20, stdout.lock())),
    };
    let events = match format {
        TraceFormat::Perfetto => ebe_engine::trace::perfetto::write_perfetto(file, &tmap, &mut sink)?,
        _ => ebe_engine::trace::perfetto::write_chrome_json(file, &tmap, &mut sink)?,
    };
    drop(sink);
    if let Some(path) = out {
        let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        eprintln!("wrote {} ({events} events)", path.display());
        if format == TraceFormat::ChromeJson && size > 1 << 30 {
            eprintln!("note: Perfetto cannot open JSON this large; export with `--format perfetto` instead");
        }
        if format == TraceFormat::Perfetto && size > 2 << 30 {
            eprintln!("note: ui.perfetto.dev holds about 2 GB in a tab; for more, open it through `trace_processor --httpd`");
        }
    }
    Ok(())
}

/// The current recording, read in the background while the inspector serves everything else.
enum TraceState {
    Loading { read: u64, total: u64 },
    Ready { trace: Arc<Trace>, report: Arc<Vec<u8>> },
    Failed(String),
}

#[derive(Clone, serde::Serialize)]
struct TraceSelection {
    generation: u64,
    name: String,
}

#[derive(Default)]
struct TraceSession {
    active: Option<(TraceSelection, TraceState)>,
}

fn load_in_background(
    state: &Arc<Mutex<TraceSession>>,
    path: PathBuf,
    name: String,
    catalog_root: Option<PathBuf>,
) -> Result<TraceSelection, String> {
    let mut session = state.lock().unwrap_or_else(|e| e.into_inner());
    if matches!(session.active, Some((_, TraceState::Loading { .. }))) {
        return Err("A recording is already loading.".into());
    }
    let selection = TraceSelection {
        generation: session.active.as_ref().map_or(1, |(selection, _)| selection.generation + 1),
        name,
    };
    session.active = Some((selection.clone(), TraceState::Loading { read: 0, total: 0 }));
    let state = state.clone();
    let worker = std::thread::Builder::new().spawn(move || {
        let progress_state = state.clone();
        let loaded = (|| {
            let map = ebe_engine::trace::find_map(&path, None);
            if let Some(root) = &catalog_root {
                for file in std::iter::once(&path).chain(map.iter()) {
                    if !file.symlink_metadata().is_ok_and(|m| m.is_file())
                        || !file.canonicalize().is_ok_and(|p| p.starts_with(root))
                    {
                        return Err("The trace and its map must be regular files inside .ebe/traces/.".into());
                    }
                }
            }
            Trace::open(&path, map.as_deref(), |read, total| {
                let mut session = progress_state.lock().unwrap_or_else(|e| e.into_inner());
                if let Some((_, status)) = &mut session.active {
                    *status = TraceState::Loading { read, total };
                }
            })
        })();
        let next = match loaded {
            Ok(trace) => {
                let report = serde_json::to_vec(&trace.report(3000)).unwrap_or_default();
                for warning in trace.warnings() {
                    eprintln!("trace: {warning}");
                }
                TraceState::Ready { trace: Arc::new(trace), report: Arc::new(report) }
            }
            Err(e) => {
                eprintln!("trace: {e}");
                TraceState::Failed(e)
            }
        };
        let mut session = state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, status)) = &mut session.active {
            *status = next;
        }
    });
    if let Err(e) = worker {
        let error = format!("Could not start loading the trace: {e}");
        session.active = Some((selection.clone(), TraceState::Failed(error)));
    }
    Ok(selection)
}

fn trace_selection(state: &Mutex<TraceSession>) -> Option<TraceSelection> {
    state.lock().unwrap_or_else(|e| e.into_inner()).active.as_ref().map(|(selection, _)| selection.clone())
}

/// Catalog IDs are slash-separated relative filenames, independent of the host path syntax.
fn trace_catalog(root: &Path) -> std::io::Result<Vec<(String, PathBuf)>> {
    let build = root.join(".ebe");
    let traces = build.join("traces");
    for path in [&build, &traces] {
        match path.symlink_metadata() {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Ok(Vec::new()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        }
    }
    let mut dirs = vec![(String::new(), traces)];
    let mut files = Vec::new();
    while let Some((prefix, dir)) = dirs.pop() {
        let entries = match dir.read_dir() {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let kind = match entry.file_type() {
                Ok(kind) => kind,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            if kind.is_dir() {
                dirs.push((format!("{prefix}{name}/"), entry.path()));
            } else if kind.is_file() && Path::new(name).extension() == Some("ebetrace".as_ref()) {
                files.push((format!("{prefix}{name}"), entry.path()));
            }
        }
    }
    files.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    Ok(files)
}

fn trace_catalog_error(error: std::io::Error) -> Response<Cursor<Vec<u8>>> {
    reply_bytes(500, "text/plain", format!("Could not list .ebe/traces/: {error}").into_bytes())
}

fn load_trace_endpoint(root: &Path, params: &[(String, String)], state: &Arc<Mutex<TraceSession>>) -> Response<Cursor<Vec<u8>>> {
    let Some(name) = query_param(params, "file").filter(|name| !name.is_empty()) else {
        return reply_bytes(400, "text/plain", b"a recording is required".to_vec());
    };
    let files = match trace_catalog(root) {
        Ok(files) => files,
        Err(e) => return trace_catalog_error(e),
    };
    let Some((name, path)) = files.into_iter().find(|(file, _)| file == name) else {
        return reply_bytes(404, "text/plain", b"Recording unavailable. Refresh the trace list.".to_vec());
    };
    let dir = match root.join(".ebe/traces").canonicalize() {
        Ok(dir) => dir,
        Err(e) => return trace_catalog_error(e),
    };
    match load_in_background(state, path, name, Some(dir)) {
        Ok(selection) => reply_json(&selection).with_status_code(202),
        Err(e) => reply_bytes(409, "text/plain", e.into_bytes()),
    }
}

fn trace_endpoint(path: &str, params: &[(String, String)], state: &Mutex<TraceSession>) -> Response<Cursor<Vec<u8>>> {
    let (trace, report) = {
        let session = state.lock().unwrap_or_else(|e| e.into_inner());
        let Some((selection, status)) = &session.active else {
            return reply_bytes(404, "text/plain", b"no trace loaded".to_vec());
        };
        if let Some(expected) = query_param(params, "generation")
            && expected.parse::<u64>() != Ok(selection.generation)
        {
            return reply_bytes(409, "text/plain", b"The active recording changed. Refresh the trace list.".to_vec());
        }
        match status {
            TraceState::Loading { read, total } => {
                let body = serde_json::json!({ "loading": true, "read": read, "total": total });
                return reply_json(&body).with_status_code(202);
            }
            TraceState::Failed(e) => return reply_bytes(500, "text/plain", e.clone().into_bytes()),
            TraceState::Ready { trace, report } => (trace.clone(), report.clone()),
        }
    };
    let number = |key: &str| query_param(params, key).and_then(|v| v.parse::<u64>().ok());
    match path {
        "/api/trace" => reply_bytes(200, "application/json; charset=utf-8", report.to_vec()),
        "/api/trace/flame" => {
            let node = number("node").map(|n| n as u32);
            let budget = number("budget").unwrap_or(3000).clamp(1, 20_000) as usize;
            reply_json(&trace.flame(node, budget, 0.0005))
        }
        "/api/trace/timeline" => {
            let (Some(thread), Some(start), Some(end)) = (number("thread"), number("start"), number("end")) else {
                return reply_bytes(400, "text/plain", b"timeline needs thread, start and end".to_vec());
            };
            let px = number("px").unwrap_or(1000).clamp(1, 20_000) as u32;
            match trace.timeline(thread as u32, start, end, px) {
                Ok(t) => reply_json(&t),
                Err(e) => reply_bytes(400, "text/plain", e.into_bytes()),
            }
        }
        "/api/trace/frames" | "/api/trace/regions" => {
            let Some(segment) = number("segment").and_then(|n| u32::try_from(n).ok()) else {
                return reply_bytes(400, "text/plain", b"a trace segment is required".to_vec());
            };
            let query = TracePageQuery {
                from: number("start").unwrap_or(0),
                to: number("end").unwrap_or(u64::MAX),
                minimum_ns: number("min_ns").unwrap_or(0),
                offset: number("offset").and_then(|n| usize::try_from(n).ok()).unwrap_or(0),
                limit: number("limit").unwrap_or(50).clamp(1, 2000) as usize,
            };
            if query.to < query.from {
                return reply_bytes(400, "text/plain", b"the end must follow the start of the window".to_vec());
            }
            let result = if path.ends_with("/frames") {
                let Some(stream) = number("stream") else {
                    return reply_bytes(400, "text/plain", b"a frame stream is required".to_vec());
                };
                trace.frame_page(segment, stream, number("region"), query).map(|p| reply_json(&p))
            } else {
                trace.region_page(segment, query).map(|p| reply_json(&p))
            };
            result.unwrap_or_else(|e| reply_bytes(400, "text/plain", e.into_bytes()))
        }
        _ => reply_bytes(404, "text/plain", b"not found".to_vec()),
    }
}

fn reply_bytes(status: u16, content_type: &str, body: Vec<u8>) -> Response<Cursor<Vec<u8>>> {
    let mut r = Response::from_data(body).with_status_code(status);
    if let Ok(h) = Header::from_bytes("Content-Type", content_type) {
        r = r.with_header(h);
    }
    if let Ok(h) = Header::from_bytes("Cache-Control", "no-store") {
        r = r.with_header(h);
    }
    r
}

fn reply_json(val: &impl serde::Serialize) -> Response<Cursor<Vec<u8>>> {
    match serde_json::to_vec(val) {
        Ok(bytes) => reply_bytes(200, "application/json; charset=utf-8", bytes),
        Err(e) => reply_bytes(500, "text/plain; charset=utf-8", e.to_string().into_bytes()),
    }
}

fn parse_query(raw: &str) -> Vec<(String, String)> {
    raw.split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (url_decode(k), url_decode(v))
        })
        .collect()
}

fn query_param<'a>(params: &'a [(String, String)], key: &str) -> Option<&'a str> {
    params.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

fn url_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Start the live-reloading local web UI server (`ebe inspect --serve`).
pub fn serve(root: &Path, args: &InspectArgs) -> Result<(), String> {
    let address = format!("127.0.0.1:{}", args.port);
    let server = Server::http(&address)
        .map_err(|e| format!("cannot listen on http://{address}: {e}"))?;
    let bound = server
        .server_addr()
        .to_ip()
        .map(|a| a.to_string())
        .unwrap_or(address);
    let url = format!("http://{bound}/");
    println!("Serving inspect at {url}");
    if args.open {
        open_browser(&url);
    }

    let trace = Arc::new(Mutex::new(TraceSession::default()));
    if let Some(path) = &args.trace {
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        load_in_background(&trace, path.clone(), name, None)?;
    }

    std::thread::scope(|workers| {
        for _ in 0..4 {
            let server = &server;
            let trace = &trace;
            workers.spawn(move || {
                for request in server.incoming_requests() {
                    serve_request(request, root, args, trace);
                }
            });
        }
    });
    Ok(())
}

fn serve_request(
    request: tiny_http::Request,
    root: &Path,
    args: &InspectArgs,
    trace: &Arc<Mutex<TraceSession>>,
) {
    let full_url = request.url().to_string();
    let (path, qs) = full_url.split_once('?').unwrap_or((&full_url, ""));
    if request.method() == &Method::Post && path == "/api/trace/load" {
        let response = if request.headers().iter().any(|h| h.field.equiv("X-Ebe-Inspect") && h.value.as_str() == "1") {
            load_trace_endpoint(root, &parse_query(qs), trace)
        } else {
            reply_bytes(403, "text/plain", b"missing inspector request header".to_vec())
        };
        let _ = request.respond(response);
        return;
    }
    if request.method() != &Method::Get {
        let _ = request.respond(reply_bytes(405, "text/plain", b"method not allowed".to_vec()));
        return;
    }
    let params = parse_query(qs);
    let scope = match query_param(&params, "scope") {
        None => args.scope.into(),
        Some("project") => InspectScope::Project,
        Some("deps" | "with_dependencies") => InspectScope::WithDependencies,
        Some("all") => InspectScope::All,
        _ => {
            let _ = request.respond(reply_bytes(400, "text/plain", b"scope must be project, deps, or all".to_vec()));
            return;
        }
    };

    let response = if let Some((mime, body)) = ebe_inspect::web::asset(path) {
        reply_bytes(200, mime, body.as_bytes().to_vec())
    } else {
        match path {
            "/api/meta" => {
                let active = trace_selection(trace);
                reply_json(&serde_json::json!({
                    "root": root.display().to_string(),
                    "scope": args.scope.as_str(),
                    "diff_ref": args.diff,
                    "has_trace": active.is_some(),
                    "active_trace": active,
                    "has_coverage": args.coverage.is_some(),
                }))
            }
            "/api/revision" => match daemon_inspect(root, InspectRequest::Revision) {
                Ok(InspectResponse::Revision { revision, process_id }) => reply_json(&serde_json::json!({ "revision": revision, "process_id": process_id })),
                Ok(_) => reply_bytes(500, "text/plain", b"unexpected inspect response".to_vec()),
                Err(e) => reply_bytes(500, "text/plain", e.into_bytes()),
            },
            "/api/graph" => {
                match fetch_graph(root, scope, false) {
                    Ok(g) => reply_json(&g),
                    Err(e) => reply_bytes(500, "text/plain", e.into_bytes()),
                }
            }
            "/api/flow" => {
                let sym = query_param(&params, "symbol").unwrap_or("");
                match fetch_flow(root, sym) {
                    Ok(f) => reply_json(&f),
                    Err(e) => reply_bytes(400, "text/plain", e.into_bytes()),
                }
            }
            "/api/calls" => {
                let sym = query_param(&params, "symbol").unwrap_or("");
                match fetch_call_outline(root, sym, scope) {
                    Ok(o) => reply_json(&o),
                    Err(e) => reply_bytes(400, "text/plain", e.into_bytes()),
                }
            }
            "/api/slice" => {
                let file = query_param(&params, "file").unwrap_or("");
                let Some(offset) = query_param(&params, "offset").and_then(|s| s.parse::<u32>().ok()) else {
                    let _ = request.respond(reply_bytes(400, "text/plain", b"offset must be a UTF-8 byte offset".to_vec()));
                    return;
                };
                let dir = match query_param(&params, "direction").unwrap_or("both") {
                    "backward" => SliceDirection::Backward,
                    "forward" => SliceDirection::Forward,
                    "both" => SliceDirection::Both,
                    _ => {
                        let _ = request.respond(reply_bytes(400, "text/plain", b"direction must be backward, forward, or both".to_vec()));
                        return;
                    }
                };
                match fetch_slice(root, file, offset, dir) {
                    Ok(s) => reply_json(&s),
                    Err(e) => reply_bytes(400, "text/plain", e.into_bytes()),
                }
            }
            "/api/errors" => {
                match fetch_errors(root, scope) {
                    Ok(ef) => reply_json(&ef),
                    Err(e) => reply_bytes(500, "text/plain", e.into_bytes()),
                }
            }
            "/api/diff" => {
                let base = query_param(&params, "base").unwrap_or("HEAD~1");
                match fetch_graph(root, scope, false)
                    .and_then(|head| ebe_engine::inspect_diff::diff_git_ref(root, base, scope, &head))
                {
                    Ok(d) => reply_json(&d),
                    Err(e) => reply_bytes(400, "text/plain", e.into_bytes()),
                }
            }
            "/api/source" => {
                let file = query_param(&params, "file").unwrap_or("");
                let contents = match query_param(&params, "base_commit") {
                    Some(base) => ebe_engine::inspect_diff::base_source(root, base, file),
                    None => fetch_source(root, file),
                };
                match contents {
                    Ok(contents) => reply_json(&serde_json::json!({ "file": file, "contents": contents })),
                    Err(e) => reply_bytes(404, "text/plain", e.into_bytes()),
                }
            }
            "/api/trace" | "/api/trace/flame" | "/api/trace/timeline" | "/api/trace/frames" | "/api/trace/regions" => {
                trace_endpoint(path, &params, trace)
            }
            "/api/traces" => match trace_catalog(root) {
                Ok(files) => reply_json(&serde_json::json!({
                    "files": files.into_iter().map(|(name, _)| name).collect::<Vec<_>>(),
                    "active": trace_selection(trace),
                })),
                Err(e) => trace_catalog_error(e),
            },
            "/api/coverage" => match &args.coverage {
                Some(cov_path) => match fetch_graph(root, scope, false)
                    .and_then(|g| ebe_engine::trace::load_coverage_overlay(cov_path, &g))
                {
                    Ok(cov) => reply_json(&cov),
                    Err(e) => reply_bytes(500, "text/plain", e.into_bytes()),
                },
                None => reply_bytes(404, "text/plain", b"no coverage loaded".to_vec()),
            },
            _ => reply_bytes(404, "text/plain", b"not found".to_vec()),
        }
    };
    let _ = request.respond(response);
}

fn open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(url).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    #[cfg(windows)]
    let _ = std::process::Command::new("cmd").args(["/C", "start", "", url]).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}
