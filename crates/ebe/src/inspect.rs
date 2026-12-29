//! `ebe inspect`: interactive architecture/flow/diff/trace web UI, CLI queries & exports,
//! architectural rule checking, and stdio MCP server.

use std::collections::HashMap;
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
    ErrorFlowGraph, FunctionFlow, InspectRequest, InspectResponse, InspectScope, LayoutQuery,
    LayoutSort, SemanticDiff, SliceDirection, SliceResult, TypeLayout, WorkspaceGraph,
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
    /// The whole graph: packages, files, symbols and every edge
    Json,
    Mermaid,
    Dot,
    /// Where each symbol is defined and used, as JSON shaped after SCIP's documents and
    /// occurrences. It is not a SCIP index (`index.scip` is protobuf); `scip` is its old name
    #[value(alias = "scip")]
    Occurrences,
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
pub enum CliSliceDirection {
    /// What the value depends on
    Backward,
    /// What depends on the value
    Forward,
    Both,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum OutputFormat {
    Pretty,
    Json,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum CliLayoutSort {
    /// Largest first
    Size,
    /// Most unused bytes first
    Padding,
    /// Most bytes that another field order would save first
    Avoidable,
    Name,
}

impl From<CliLayoutSort> for LayoutSort {
    fn from(sort: CliLayoutSort) -> Self {
        match sort {
            CliLayoutSort::Size => LayoutSort::Size,
            CliLayoutSort::Padding => LayoutSort::Padding,
            CliLayoutSort::Avoidable => LayoutSort::Avoidable,
            CliLayoutSort::Name => LayoutSort::Name,
        }
    }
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

const DEFAULT_PORT: u16 = 8766;

#[derive(Args)]
pub struct InspectArgs {
    /// Start the live-reloading local web inspector UI (default when no subcommand is given)
    #[arg(long)]
    pub serve: bool,
    /// Port for the local web inspector UI
    #[arg(long, default_value_t = DEFAULT_PORT)]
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
    /// Export the semantic workspace graph as JSON, Mermaid, Graphviz DOT, or symbol occurrences as JSON
    Graph {
        #[arg(long, value_enum, default_value = "mermaid")]
        format: GraphFormat,
        /// What a Mermaid or DOT diagram shows (default: packages). The JSON formats have everything
        #[arg(long, value_enum)]
        level: Option<CliDiagramLevel>,
        /// Write output to this file instead of standard output
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// Show transitive callers of a function or method. A call of a trait's method for a type parameter or a `dyn` value counts as a call of every impl; a function that drops a value reaches its destructor, one that uses a function as a value reaches that function, and one that uses a static reaches what its initializer calls. The answer says when calls of closures or function pointers, which are not followed, may hide more. Exits with 2 when the code has errors, as the answer then leaves out the functions with errors
    Callers {
        symbol: String,
        #[arg(long, default_value_t = 2)]
        depth: usize,
        #[arg(long, value_enum, default_value = "pretty")]
        format: OutputFormat,
    },
    /// Show transitive callees of a function or method. A call of a trait's method for a type parameter or a `dyn` value leads to every impl; the destructors of the values a function drops, the functions it uses as values and the statics it uses are listed with how they are reached. The answer says when calls of closures or function pointers, which are not followed, may hide more. Exits with 2 when the code has errors
    Callees {
        symbol: String,
        #[arg(long, default_value_t = 2)]
        depth: usize,
        #[arg(long, value_enum, default_value = "pretty")]
        format: OutputFormat,
    },
    /// Find the shortest call path from one symbol to another, through the impls a call of a trait's method may run. Exits with 0 when there is a path, 1 when there is none, and 2 when none was found but one may exist: calls of closures or function pointers on the way could not be followed, or the code has errors
    Path { from: String, to: String },
    /// Rank functions by `score = cc * (in + 1) + lines / 4`: `cc` is the cyclomatic complexity (the decisions in the function plus one), `in` the number of functions that call it or otherwise reach it
    Hotspots {
        /// The most functions to list; the output says how many were left out
        #[arg(long, default_value_t = 15)]
        limit: usize,
        #[arg(long, value_enum, default_value = "pretty")]
        format: OutputFormat,
    },
    /// Check `[inspect.rules]`: forbidden package dependencies, complexity limits, and size and padding budgets of types. Exits with 1 for violations and 2 when the code has errors
    Check {
        #[arg(long, value_enum, default_value = "pretty")]
        format: OutputFormat,
    },
    /// Compare the saved working tree with a commit: what changed in behaviour, who is affected, and what to review first
    Diff {
        /// The commit to compare with: a branch, a tag or a commit (default `HEAD~1`). The other side is always the working tree as saved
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
    /// Show the dataflow slice of a local variable: the lines its value there depends on, or that depend on it
    Slice {
        /// An occurrence of the variable, as `src/main.ebe:49:5` (line and column from 1, the column in characters)
        position: String,
        #[arg(long, value_enum, default_value = "both")]
        direction: CliSliceDirection,
        #[arg(long, value_enum, default_value = "pretty")]
        format: OutputFormat,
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
    /// Show how types lie in memory: size, alignment, field offsets, padding, and the field order that wastes least
    Layout {
        /// A type: a name, a path (`game::Particle`) or a written type (`"Option<Box<Node>>"`)
        ty: Option<String>,
        /// With `--line` and `--column`, or `--offset`: the type of what is written at that place
        #[arg(long, value_name = "FILE")]
        file: Option<String>,
        /// Line in `--file`, from 1
        #[arg(long)]
        line: Option<u32>,
        /// Column in `--line`, from 1, in characters
        #[arg(long)]
        column: Option<u32>,
        /// Byte offset in `--file`, instead of a line and a column
        #[arg(long)]
        offset: Option<u32>,
        /// List every struct and enum of `--scope`
        #[arg(long)]
        all: bool,
        /// What `--all` orders the list by
        #[arg(long, value_enum, default_value = "size")]
        sort: CliLayoutSort,
        /// The most types `--all` lists
        #[arg(long)]
        limit: Option<usize>,
        #[arg(long, value_enum, default_value = "pretty")]
        format: OutputFormat,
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

fn fetch_graph(
    root: &Path,
    scope: InspectScope,
    with_occurrences: bool,
) -> Result<WorkspaceGraph, String> {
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

fn fetch_call_outline(
    root: &Path,
    symbol: &str,
    scope: InspectScope,
) -> Result<ebe_inspect_model::CallOutline, String> {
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
    match daemon_inspect(root, InspectRequest::Slice { file: file.to_string(), offset, direction })?
    {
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

fn fetch_layout(root: &Path, query: &LayoutQuery) -> Result<Vec<TypeLayout>, String> {
    match daemon_inspect(root, InspectRequest::Layout { query: query.clone() })? {
        InspectResponse::Layout { layouts } => Ok(layouts),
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
    fn layout(&mut self, query: &LayoutQuery) -> Result<Vec<TypeLayout>, String> {
        fetch_layout(&self.root, query)
    }
    fn source(&mut self, file: &str) -> Result<String, String> {
        fetch_source(&self.root, file)
    }
}

/// Write to standard output. A reader that went away (`ebe inspect graph | head -1`) ends
/// the command quietly, as it does for other tools.
fn print_out(text: &str) {
    let mut stdout = std::io::stdout().lock();
    if let Err(error) = stdout.write_all(text.as_bytes()).and_then(|()| stdout.flush()) {
        if error.kind() != std::io::ErrorKind::BrokenPipe {
            eprintln!("error: cannot write to standard output: {error}");
            std::process::exit(1);
        }
        std::process::exit(0);
    }
}

fn print_json(value: &impl serde::Serialize) {
    print_out(&format!("{}\n", serde_json::to_string_pretty(value).unwrap_or_default()));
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
            print_out(text);
            Ok(())
        }
    }
}

/// The status of a command whose answer was made from code with errors.
const INCOMPLETE: u8 = 2;

/// Say on standard error that the answer is made from code with errors, and give the
/// status the command ends with: 2 then, so that a script does not take the answer as whole.
fn analysis_status(diagnostics: &[ebe_inspect_model::AnalysisDiagnostic]) -> ExitCode {
    match query::analysis_warning(diagnostics) {
        Some(warning) => {
            eprintln!("warning: {warning}");
            ExitCode::from(INCOMPLETE)
        }
        None => ExitCode::SUCCESS,
    }
}

fn print_call_search(
    found: &query::CallSearch,
    depth: usize,
    format: OutputFormat,
    callers: bool,
    graph: &WorkspaceGraph,
) {
    match format {
        OutputFormat::Json => print_json(&query::call_search_json(found, callers, graph)),
        OutputFormat::Pretty => print_out(&query::format_call_search(found, depth, callers)),
    }
}

/// `src/main.ebe:49:5` as a file, a line and a column.
fn parse_position(position: &str) -> Result<(&str, u32, u32), String> {
    let wrong = || {
        format!(
            "`{position}` is not a place in a file: write it as `src/main.ebe:49:5`, with the line and the column from 1"
        )
    };
    let (rest, column) = position.rsplit_once(':').ok_or_else(wrong)?;
    let (file, line) = rest.rsplit_once(':').ok_or_else(wrong)?;
    match (line.parse::<u32>(), column.parse::<u32>()) {
        (Ok(line), Ok(column)) if line > 0 && column > 0 && !file.is_empty() => {
            Ok((file, line, column))
        }
        _ => Err(wrong()),
    }
}

/// The lines of a slice with their text, the line of the variable asked about marked.
fn format_slice(slice: &SliceResult, source: &str, at_line: u32) -> String {
    let direction = match slice.direction {
        SliceDirection::Backward => "Backward slice",
        SliceDirection::Forward => "Forward slice",
        SliceDirection::Both => "Slice",
    };
    let mut out = format!(
        "{direction} of `{}` in {} ({}):\n",
        slice.target_name, slice.symbol_id, slice.file
    );
    let mut lines = std::collections::BTreeSet::new();
    for span in &slice.focus_spans {
        lines.extend(span.start_line..=span.end_line);
    }
    let text: Vec<&str> = source.lines().collect();
    for line in lines {
        let mark = if line == at_line { '>' } else { ' ' };
        out.push_str(&format!(
            "{mark}{line:>5} | {}\n",
            text.get(line as usize - 1).copied().unwrap_or("")
        ));
    }
    out
}

pub fn run(root: &Path, args: InspectArgs) -> Result<ExitCode, String> {
    let scope: InspectScope = args.scope.into();
    if args.command.is_some() {
        // these start or fill the web inspector: with a subcommand they would do nothing
        let given = [
            (args.serve, "--serve"),
            (args.open, "--open"),
            (args.port != DEFAULT_PORT, "--port"),
            (args.diff.is_some(), "--diff"),
            (args.trace.is_some(), "--trace"),
            (args.coverage.is_some(), "--coverage"),
        ];
        if let Some((_, flag)) = given.iter().find(|(given, _)| *given) {
            return Err(format!(
                "`{flag}` is for the web inspector (`ebe inspect` with no subcommand) and does nothing with a subcommand"
            ));
        }
    }
    match args.command {
        None => {
            serve(root, &args)?;
            Ok(ExitCode::SUCCESS)
        }
        Some(InspectCommand::Graph { format, level, out }) => {
            if level.is_some() && matches!(format, GraphFormat::Json | GraphFormat::Occurrences) {
                return Err("`--level` chooses what a `--format mermaid` or `--format dot` diagram shows; the JSON formats have every level".to_string());
            }
            let level = level.unwrap_or(CliDiagramLevel::Packages);
            let need_occ = matches!(format, GraphFormat::Occurrences);
            let graph = fetch_graph(root, scope, need_occ)?;
            let text = match format {
                GraphFormat::Json => format!("{}\n", export::to_json(&graph)),
                GraphFormat::Mermaid => export::to_mermaid(&graph, level.into()),
                GraphFormat::Dot => export::to_dot(&graph, level.into()),
                GraphFormat::Occurrences => format!("{}\n", export::to_scip_json(&graph)),
            };
            let status = analysis_status(&graph.analysis.diagnostics);
            emit_output(&text, out.as_deref())?;
            Ok(status)
        }
        Some(InspectCommand::Callers { symbol, depth, format }) => {
            let graph = fetch_graph(root, scope, false)?;
            let found = query::callers(&graph, &symbol, depth)?;
            let status = analysis_status(&graph.analysis.diagnostics);
            print_call_search(&found, depth, format, true, &graph);
            Ok(status)
        }
        Some(InspectCommand::Callees { symbol, depth, format }) => {
            let graph = fetch_graph(root, scope, false)?;
            let found = query::callees(&graph, &symbol, depth)?;
            let status = analysis_status(&graph.analysis.diagnostics);
            print_call_search(&found, depth, format, false, &graph);
            Ok(status)
        }
        Some(InspectCommand::Path { from, to }) => {
            let graph = fetch_graph(root, scope, false)?;
            let answer = query::shortest_path(&graph, &from, &to)?;
            // a path that was found is there, whatever else is missing
            let _ = analysis_status(&graph.analysis.diagnostics);
            print_out(&answer.describe(&from, &to));
            Ok(match answer.status {
                query::PathStatus::Found => ExitCode::SUCCESS,
                query::PathStatus::None => ExitCode::FAILURE,
                // not found, and not known to be absent
                query::PathStatus::Unknown => ExitCode::from(2),
            })
        }
        Some(InspectCommand::Hotspots { limit, format }) => {
            let graph = fetch_graph(root, scope, false)?;
            let status = analysis_status(&graph.analysis.diagnostics);
            match format {
                OutputFormat::Json => print_json(&query::hotspots_json(&graph, 0, limit)),
                OutputFormat::Pretty => print_out(&query::format_hotspots(&graph, limit)),
            }
            Ok(status)
        }
        Some(InspectCommand::Check { format }) => {
            let graph = fetch_graph(root, scope, false)?;
            match format {
                OutputFormat::Json => print_json(&query::check_json(&graph)),
                OutputFormat::Pretty => print_out(&query::format_violations(&graph)),
            }
            Ok(ExitCode::from(query::check_status(&graph).1))
        }
        Some(InspectCommand::Diff { base_ref, format }) => {
            let head = fetch_graph(root, scope, false)?;
            let diff = ebe_engine::inspect_diff::diff_git_ref(root, &base_ref, scope, &head)?;
            match format {
                DiffFormat::Pretty => print_out(&query::format_diff_pretty(&diff)),
                DiffFormat::Markdown => print_out(&export::diff_to_markdown(&diff)),
                DiffFormat::Json => print_json(&diff),
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(InspectCommand::Flow { symbol, format }) => {
            // the symbol `callers` would answer for, in the same scope
            let graph = fetch_graph(root, scope, false)?;
            let id = query::resolve_callable(&graph, &symbol)?.id.clone();
            let flow = fetch_flow(root, &id).inspect_err(|_| {
                let _ = analysis_status(&graph.analysis.diagnostics);
            })?;
            match format {
                FlowFormat::Pretty => print_out(&query::format_flow_pretty(&flow)),
                FlowFormat::Mermaid => print_out(&export::flow_to_mermaid(&flow)),
                FlowFormat::Json => print_json(&flow),
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(InspectCommand::Errors { format }) => {
            let ef = fetch_errors(root, scope)?;
            let status = analysis_status(&ef.diagnostics);
            match format {
                FlowFormat::Pretty => print_out(&query::format_error_flow_pretty(&ef)),
                FlowFormat::Mermaid => print_out(&export::error_flow_to_mermaid(&ef)),
                FlowFormat::Json => print_json(&ef),
            }
            Ok(status)
        }
        Some(InspectCommand::Slice { position, direction, format }) => {
            let (file, line, column) = parse_position(&position)?;
            let source = fetch_source(root, file)?;
            let offset = mcp::offset_of(&source, line, column)?;
            let direction = match direction {
                CliSliceDirection::Backward => SliceDirection::Backward,
                CliSliceDirection::Forward => SliceDirection::Forward,
                CliSliceDirection::Both => SliceDirection::Both,
            };
            let slice = fetch_slice(root, file, offset, direction).map_err(|error| {
                error.replace(
                    &format!("byte offset {offset}"),
                    &format!("line {line}, column {column}"),
                )
            })?;
            match format {
                OutputFormat::Json => print_json(&slice),
                OutputFormat::Pretty => print_out(&format_slice(&slice, &source, line)),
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
        Some(InspectCommand::Layout {
            ty,
            file,
            line,
            column,
            offset,
            all,
            sort,
            limit,
            format,
        }) => {
            let list = ty.is_none() && file.is_none();
            if list && !all {
                return Err("give a type, `--file` with `--line` and `--column`, or `--all` for every type of the project".to_string());
            }
            let query =
                LayoutQuery { ty, file, offset, line, column, scope, sort: sort.into(), limit };
            let layouts = fetch_layout(root, &query)?;
            match format {
                OutputFormat::Json => print_json(&layouts),
                OutputFormat::Pretty if list => {
                    print_out(&ebe_inspect::layout::format_layout_table(&layouts))
                }
                OutputFormat::Pretty => print_out(&ebe_inspect::layout::format_layouts(&layouts)),
            }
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
    let show = std::io::stderr().is_terminal()
        && std::fs::metadata(file).is_ok_and(|m| m.len() > 64 << 20);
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
fn export_trace(
    file: &Path,
    map: Option<&Path>,
    format: TraceFormat,
    out: Option<&Path>,
) -> Result<(), String> {
    let tmap = ebe_engine::trace::read_map(file, map)?;
    let stdout = std::io::stdout();
    let mut sink: Box<dyn Write> = match out {
        Some(path) => {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
            }
            let created = std::fs::File::create(path)
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            Box::new(std::io::BufWriter::with_capacity(1 << 20, created))
        }
        None if format == TraceFormat::Perfetto && stdout.is_terminal() => {
            return Err(
                "a Perfetto trace is binary: write it to a file with `-o trace.pftrace`".into()
            );
        }
        None => Box::new(std::io::BufWriter::with_capacity(1 << 20, stdout.lock())),
    };
    let events = match format {
        TraceFormat::Perfetto => {
            ebe_engine::trace::perfetto::write_perfetto(file, &tmap, &mut sink)?
        }
        _ => ebe_engine::trace::perfetto::write_chrome_json(file, &tmap, &mut sink)?,
    };
    drop(sink);
    if let Some(path) = out {
        let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        eprintln!("wrote {} ({events} events)", path.display());
        if format == TraceFormat::ChromeJson && size > 1 << 30 {
            eprintln!(
                "note: Perfetto cannot open JSON this large; export with `--format perfetto` instead"
            );
        }
        if format == TraceFormat::Perfetto && size > 2 << 30 {
            eprintln!(
                "note: ui.perfetto.dev holds about 2 GB in a tab; for more, open it through `trace_processor --httpd`"
            );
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

#[derive(Clone, serde::Serialize)]
struct DiffSelection {
    generation: u64,
    base_ref: String,
    scope: &'static str,
}

enum DiffState {
    Running { stage: String },
    Ready { diff: Arc<SemanticDiff> },
    Failed { status: u16, message: String },
}

struct DiffJob {
    generation: u64,
    base_ref: String,
    scope: InspectScope,
    state: DiffState,
}

#[derive(Default)]
struct DiffSession {
    active: Option<DiffJob>,
}

type BaseGraphCache = Arc<Mutex<HashMap<(String, InspectScope), Arc<WorkspaceGraph>>>>;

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
                        return Err(
                            "The trace and its map must be regular files inside .ebe/traces/."
                                .into(),
                        );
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
    state
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .active
        .as_ref()
        .map(|(selection, _)| selection.clone())
}

fn scope_name(scope: InspectScope) -> &'static str {
    match scope {
        InspectScope::Project => "project",
        InspectScope::WithDependencies => "deps",
        InspectScope::All => "all",
    }
}

fn parse_scope(
    params: &[(String, String)],
    default: InspectScope,
) -> Result<InspectScope, &'static str> {
    match query_param(params, "scope") {
        None => Ok(default),
        Some("project") => Ok(InspectScope::Project),
        Some("deps" | "with_dependencies") => Ok(InspectScope::WithDependencies),
        Some("all") => Ok(InspectScope::All),
        _ => Err("scope must be project, deps, or all"),
    }
}

fn run_diff_job(
    root: &Path,
    base_ref: &str,
    scope: InspectScope,
    cache: &BaseGraphCache,
    on_stage: &dyn Fn(&str),
) -> Result<SemanticDiff, String> {
    let head = fetch_graph(root, scope, false)?;
    ebe_engine::inspect_diff::ensure_complete(&head, "working tree")?;
    on_stage(&format!("Resolving {base_ref}"));
    let sha = ebe_engine::inspect_diff::resolve_base_commit(root, base_ref)?;
    let cached =
        cache.lock().unwrap_or_else(|e| e.into_inner()).get(&(sha.clone(), scope)).cloned();
    let base_graph = match cached {
        Some(graph) => graph,
        None => {
            let graph = Arc::new(ebe_engine::inspect_diff::base_graph_with_progress(
                root,
                &sha,
                scope,
                |stage| on_stage(stage),
            )?);
            cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert((sha.clone(), scope), graph.clone());
            graph
        }
    };
    on_stage("Computing semantic diff");
    ebe_engine::inspect_diff::diff_against_base(&base_graph, base_ref, &sha, &head)
}

fn run_sync_diff(
    root: &Path,
    base_ref: &str,
    scope: InspectScope,
    cache: &BaseGraphCache,
) -> Result<SemanticDiff, (u16, String)> {
    let result = std::thread::scope(|threads| {
        std::thread::Builder::new()
            .name("ebe-inspect-diff".into())
            .stack_size(16 << 20)
            .spawn_scoped(threads, || {
                ebe_engine::ice::catch(|| run_diff_job(root, base_ref, scope, cache, &|_| {}))
            })
            .map_err(|e| format!("Could not start the diff worker: {e}"))
            .and_then(|handle| handle.join().map_err(|_| "The diff worker panicked.".to_string()))
    });
    match result {
        Ok(Ok(Ok(diff))) => Ok(diff),
        Ok(Ok(Err(message))) => Err((400, message)),
        Ok(Err(ice)) => Err((500, ice.to_string())),
        Err(message) => Err((500, message)),
    }
}

fn start_diff_endpoint(
    root: &Path,
    params: &[(String, String)],
    default_scope: InspectScope,
    session: &Arc<Mutex<DiffSession>>,
    cache: &BaseGraphCache,
) -> Response<Cursor<Vec<u8>>> {
    let scope = match parse_scope(params, default_scope) {
        Ok(scope) => scope,
        Err(message) => return reply_bytes(400, "text/plain", message.as_bytes().to_vec()),
    };
    let base_ref = query_param(params, "base")
        .filter(|value| !value.is_empty())
        .unwrap_or("HEAD~1")
        .to_string();
    let (generation, selection) = {
        let mut session = session.lock().unwrap_or_else(|e| e.into_inner());
        let generation = session.active.as_ref().map_or(1, |job| job.generation + 1);
        let selection =
            DiffSelection { generation, base_ref: base_ref.clone(), scope: scope_name(scope) };
        session.active = Some(DiffJob {
            generation,
            base_ref: base_ref.clone(),
            scope,
            state: DiffState::Running { stage: format!("Resolving {base_ref}") },
        });
        (generation, selection)
    };
    let state = session.clone();
    let cache = cache.clone();
    let root = root.to_path_buf();
    let worker_ref = base_ref.clone();
    let worker = std::thread::Builder::new()
        .name("ebe-inspect-diff".into())
        .stack_size(16 << 20)
        .spawn(move || {
            let progress = state.clone();
            let on_stage = move |stage: &str| {
                let mut session = progress.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(job) = &mut session.active
                    && job.generation == generation
                    && matches!(&job.state, DiffState::Running { .. })
                {
                    job.state = DiffState::Running { stage: stage.to_string() };
                }
            };
            let outcome = ebe_engine::ice::catch(|| {
                run_diff_job(&root, &worker_ref, scope, &cache, &on_stage)
            });
            let next = match outcome {
                Ok(Ok(diff)) => DiffState::Ready { diff: Arc::new(diff) },
                Ok(Err(message)) => DiffState::Failed { status: 400, message },
                Err(ice) => DiffState::Failed { status: 500, message: ice.to_string() },
            };
            let mut session = state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(job) = &mut session.active
                && job.generation == generation
            {
                job.state = next;
            }
        });
    if let Err(error) = worker {
        let mut session = session.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(job) = &mut session.active
            && job.generation == generation
        {
            job.state = DiffState::Failed {
                status: 500,
                message: format!("Could not start the diff worker: {error}"),
            };
        }
    }
    reply_json(&selection).with_status_code(202)
}

fn diff_status_endpoint(
    params: &[(String, String)],
    session: &Mutex<DiffSession>,
) -> Response<Cursor<Vec<u8>>> {
    let session = session.lock().unwrap_or_else(|e| e.into_inner());
    let Some(job) = &session.active else {
        return reply_bytes(404, "text/plain", b"no diff computed".to_vec());
    };
    if let Some(expected) = query_param(params, "generation")
        && expected.parse::<u64>() != Ok(job.generation)
    {
        return reply_bytes(
            409,
            "text/plain",
            b"The active diff changed. Run the diff again.".to_vec(),
        );
    }
    match &job.state {
        DiffState::Running { stage } => {
            let body = serde_json::json!({
                "loading": true,
                "stage": stage,
                "base_ref": job.base_ref,
                "scope": scope_name(job.scope),
            });
            reply_json(&body).with_status_code(202)
        }
        DiffState::Ready { diff } => reply_json(diff.as_ref()),
        DiffState::Failed { status, message } => {
            reply_bytes(*status, "text/plain; charset=utf-8", message.clone().into_bytes())
        }
    }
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

fn load_trace_endpoint(
    root: &Path,
    params: &[(String, String)],
    state: &Arc<Mutex<TraceSession>>,
) -> Response<Cursor<Vec<u8>>> {
    let Some(name) = query_param(params, "file").filter(|name| !name.is_empty()) else {
        return reply_bytes(400, "text/plain", b"a recording is required".to_vec());
    };
    let files = match trace_catalog(root) {
        Ok(files) => files,
        Err(e) => return trace_catalog_error(e),
    };
    let Some((name, path)) = files.into_iter().find(|(file, _)| file == name) else {
        return reply_bytes(
            404,
            "text/plain",
            b"Recording unavailable. Refresh the trace list.".to_vec(),
        );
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

fn trace_endpoint(
    path: &str,
    params: &[(String, String)],
    state: &Mutex<TraceSession>,
) -> Response<Cursor<Vec<u8>>> {
    let (trace, report) = {
        let session = state.lock().unwrap_or_else(|e| e.into_inner());
        let Some((selection, status)) = &session.active else {
            return reply_bytes(404, "text/plain", b"no trace loaded".to_vec());
        };
        if let Some(expected) = query_param(params, "generation")
            && expected.parse::<u64>() != Ok(selection.generation)
        {
            return reply_bytes(
                409,
                "text/plain",
                b"The active recording changed. Refresh the trace list.".to_vec(),
            );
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
            let (Some(thread), Some(start), Some(end)) =
                (number("thread"), number("start"), number("end"))
            else {
                return reply_bytes(
                    400,
                    "text/plain",
                    b"timeline needs thread, start and end".to_vec(),
                );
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
                return reply_bytes(
                    400,
                    "text/plain",
                    b"the end must follow the start of the window".to_vec(),
                );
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
    let server =
        Server::http(&address).map_err(|e| format!("cannot listen on http://{address}: {e}"))?;
    let bound = server.server_addr().to_ip().map(|a| a.to_string()).unwrap_or(address);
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
    let diff = Arc::new(Mutex::new(DiffSession::default()));
    let cache: BaseGraphCache = Arc::new(Mutex::new(HashMap::new()));

    std::thread::scope(|workers| -> Result<(), String> {
        for _ in 0..4 {
            let server = &server;
            let trace = &trace;
            let diff = &diff;
            let cache = &cache;
            std::thread::Builder::new()
                .name("ebe-inspect-http".into())
                .stack_size(16 << 20)
                .spawn_scoped(workers, move || {
                    for request in server.incoming_requests() {
                        let response = match ebe_engine::ice::catch(|| {
                            serve_request(&request, root, args, trace, diff, cache)
                        }) {
                            Ok(response) => response,
                            Err(ice) => reply_bytes(
                                500,
                                "text/plain; charset=utf-8",
                                format!("internal error: {ice}").into_bytes(),
                            ),
                        };
                        let _ = request.respond(response);
                    }
                })
                .map_err(|error| format!("could not start an HTTP worker: {error}"))?;
        }
        Ok(())
    })?;
    Ok(())
}

fn serve_request(
    request: &tiny_http::Request,
    root: &Path,
    args: &InspectArgs,
    trace: &Arc<Mutex<TraceSession>>,
    diff: &Arc<Mutex<DiffSession>>,
    cache: &BaseGraphCache,
) -> Response<Cursor<Vec<u8>>> {
    let full_url = request.url().to_string();
    let (path, qs) = full_url.split_once('?').unwrap_or((&full_url, ""));
    let trusted_post =
        request.headers().iter().any(|h| h.field.equiv("X-Ebe-Inspect") && h.value.as_str() == "1");
    if request.method() == &Method::Post && path == "/api/trace/load" {
        return if trusted_post {
            load_trace_endpoint(root, &parse_query(qs), trace)
        } else {
            reply_bytes(403, "text/plain", b"missing inspector request header".to_vec())
        };
    }
    if request.method() == &Method::Post && path == "/api/diff" {
        return if trusted_post {
            start_diff_endpoint(root, &parse_query(qs), args.scope.into(), diff, cache)
        } else {
            reply_bytes(403, "text/plain", b"missing inspector request header".to_vec())
        };
    }
    if request.method() != &Method::Get {
        return reply_bytes(405, "text/plain", b"method not allowed".to_vec());
    }
    let params = parse_query(qs);
    let scope = match parse_scope(&params, args.scope.into()) {
        Ok(scope) => scope,
        Err(message) => return reply_bytes(400, "text/plain", message.as_bytes().to_vec()),
    };

    if let Some((mime, body)) = ebe_inspect::web::asset(path) {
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
                Ok(InspectResponse::Revision { revision, process_id }) => reply_json(
                    &serde_json::json!({ "revision": revision, "process_id": process_id }),
                ),
                Ok(_) => reply_bytes(500, "text/plain", b"unexpected inspect response".to_vec()),
                Err(e) => reply_bytes(500, "text/plain", e.into_bytes()),
            },
            "/api/graph" => match fetch_graph(root, scope, false) {
                Ok(g) => reply_json(&g),
                Err(e) => reply_bytes(500, "text/plain", e.into_bytes()),
            },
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
                let Some(offset) =
                    query_param(&params, "offset").and_then(|s| s.parse::<u32>().ok())
                else {
                    return reply_bytes(
                        400,
                        "text/plain",
                        b"offset must be a UTF-8 byte offset".to_vec(),
                    );
                };
                let dir = match query_param(&params, "direction").unwrap_or("both") {
                    "backward" => SliceDirection::Backward,
                    "forward" => SliceDirection::Forward,
                    "both" => SliceDirection::Both,
                    _ => {
                        return reply_bytes(
                            400,
                            "text/plain",
                            b"direction must be backward, forward, or both".to_vec(),
                        );
                    }
                };
                match fetch_slice(root, file, offset, dir) {
                    Ok(s) => reply_json(&s),
                    Err(e) => reply_bytes(400, "text/plain", e.into_bytes()),
                }
            }
            "/api/errors" => match fetch_errors(root, scope) {
                Ok(ef) => reply_json(&ef),
                Err(e) => reply_bytes(500, "text/plain", e.into_bytes()),
            },
            "/api/diff/status" => diff_status_endpoint(&params, diff),
            "/api/diff" => {
                let base = query_param(&params, "base")
                    .filter(|value| !value.is_empty())
                    .unwrap_or("HEAD~1");
                match run_sync_diff(root, base, scope, cache) {
                    Ok(d) => reply_json(&d),
                    Err((status, message)) => {
                        reply_bytes(status, "text/plain; charset=utf-8", message.into_bytes())
                    }
                }
            }
            "/api/source" => {
                let file = query_param(&params, "file").unwrap_or("");
                let contents = match query_param(&params, "base_commit") {
                    Some(base) => ebe_engine::inspect_diff::base_source(root, base, file),
                    None => fetch_source(root, file),
                };
                match contents {
                    Ok(contents) => {
                        reply_json(&serde_json::json!({ "file": file, "contents": contents }))
                    }
                    Err(e) => reply_bytes(404, "text/plain", e.into_bytes()),
                }
            }
            "/api/trace"
            | "/api/trace/flame"
            | "/api/trace/timeline"
            | "/api/trace/frames"
            | "/api/trace/regions" => trace_endpoint(path, &params, trace),
            "/api/traces" => match trace_catalog(root) {
                Ok(files) => reply_json(&serde_json::json!({
                    "files": files.into_iter().map(|(name, _)| name).collect::<Vec<_>>(),
                    "active": trace_selection(trace),
                })),
                Err(e) => trace_catalog_error(e),
            },
            "/api/coverage" => match &args.coverage {
                Some(cov_path) => match fetch_graph(root, scope, false)
                    .and_then(|g| ebe_engine::trace::load_coverage_overlay(cov_path, &g, root))
                {
                    Ok(cov) => reply_json(&cov),
                    Err(e) => reply_bytes(500, "text/plain", e.into_bytes()),
                },
                None => reply_bytes(404, "text/plain", b"no coverage loaded".to_vec()),
            },
            _ => reply_bytes(404, "text/plain", b"not found".to_vec()),
        }
    }
}

fn open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open")
        .arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open")
        .arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    #[cfg(windows)]
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}
