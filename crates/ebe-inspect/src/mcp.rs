//! Lightweight read-only JSON-RPC 2.0 stdio MCP server (`ebe inspect mcp`) exposing
//! Ebe's semantic architecture, call graph, diff, CFG, slicing, and error flow tools to AI agents.

use std::io::{BufRead, Write};

use ebe_inspect_model::{
    ErrorFlowGraph, FunctionFlow, InspectScope, LayoutQuery, LayoutSort, SemanticDiff,
    SliceDirection, SliceResult, TypeLayout, WorkspaceGraph,
};
use serde_json::{Value, json};

use crate::query;

/// Abstract backend so the MCP server can run against the daemon or directly against an `Engine`.
pub trait InspectBackend {
    fn graph(&mut self, scope: InspectScope) -> Result<WorkspaceGraph, String>;
    fn flow(&mut self, symbol: &str) -> Result<FunctionFlow, String>;
    fn slice(
        &mut self,
        file: &str,
        offset: u32,
        direction: SliceDirection,
    ) -> Result<SliceResult, String>;
    fn error_flow(&mut self, scope: InspectScope) -> Result<ErrorFlowGraph, String>;
    fn diff(&mut self, base_ref: &str, scope: InspectScope) -> Result<SemanticDiff, String>;
    fn layout(&mut self, query: &LayoutQuery) -> Result<Vec<TypeLayout>, String>;
    /// The text of a source file of the project, by its path from the project's directory.
    fn source(&mut self, file: &str) -> Result<String, String>;
}

/// How many entries a list in a result has when the call gives no `limit`.
pub const DEFAULT_LIMIT: usize = 200;

/// The most bytes of text a result has when the call gives no `max_bytes`. A result that
/// would be larger is replaced by a short one that says how large it is.
pub const DEFAULT_MAX_BYTES: usize = 100_000;

/// What the server tells a client about itself: how symbols are named and how results are bounded.
const INSTRUCTIONS: &str = "Read-only queries over the compiler's view of an Ebe project. \
    A symbol is named by its id (`pkg::name`, `pkg::Type::method`, `pkg::Type::Trait::method`; the root package is `root`), \
    by its qualified name, or by a bare name when only one symbol has it; a name several symbols share is an error that lists them. \
    Lists are cut at `limit` entries (default 200) from `offset`, and say so with `total`, `truncated` and `omitted`. \
    A result larger than `max_bytes` (default 100000) is replaced by a note with its size. \
    When the code has errors, results carry `analysis.complete: false`: functions with errors have no calls in the graph.";

/// Run the stdio JSON-RPC 2.0 MCP loop until EOF.
pub fn serve_stdio<B: InspectBackend>(
    backend: &mut B,
    reader: impl BufRead,
    mut writer: impl Write,
) -> std::io::Result<()> {
    for line in reader.lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(trimmed) {
            Ok(req) => handle_jsonrpc(backend, &req),
            // the sender waits for an answer to what it sent, whatever that was
            Err(error) => Some(json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": { "code": -32700, "message": format!("parse error: {error}") }
            })),
        };
        if let Some(resp) = reply {
            writeln!(writer, "{resp}")?;
            writer.flush()?;
        }
    }
    Ok(())
}

/// Handle a single JSON-RPC 2.0 MCP message. Returns `None` for notifications.
pub fn handle_jsonrpc<B: InspectBackend>(backend: &mut B, req: &Value) -> Option<Value> {
    let invalid = |id: Value, message: &str| {
        Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32600, "message": message } }))
    };
    if req.is_array() {
        return invalid(
            Value::Null,
            "invalid request: batches are not supported, send one request a line",
        );
    }
    if !req.is_object() {
        return invalid(Value::Null, "invalid request: a request is a JSON object");
    }
    let id = req.get("id").cloned();
    let Some(method) = req.get("method").and_then(Value::as_str) else {
        return invalid(id.unwrap_or(Value::Null), "invalid request: `method` is missing");
    };
    let params = req.get("params").cloned().unwrap_or(Value::Null);

    // Notifications without an `id` expect no response.
    let id = id?;

    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": "2024-11-05",
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "ebe-inspect", "version": env!("CARGO_PKG_VERSION") },
            "instructions": INSTRUCTIONS
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_schemas() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match call_tool(backend, name, &args).and_then(|value| bounded(&value, &args)) {
                Ok(text) => Ok(json!({
                    "content": [{ "type": "text", "text": text }],
                    "isError": false
                })),
                Err(err) => Ok(json!({
                    "content": [{ "type": "text", "text": err }],
                    "isError": true
                })),
            }
        }
        _ => Err((-32601, format!("method not found: {method}"))),
    };

    Some(match result {
        Ok(res) => json!({ "jsonrpc": "2.0", "id": id, "result": res }),
        Err((code, message)) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": code, "message": message }
        }),
    })
}

/// A result as text, on one line. One that is larger than the call allows is replaced by a
/// note that says how large it is: half a JSON document is of no use to its reader.
fn bounded(value: &Value, args: &Value) -> Result<String, String> {
    let max = count(args, "max_bytes", DEFAULT_MAX_BYTES)?;
    let text = serde_json::to_string(value).map_err(|e| e.to_string())?;
    if text.len() <= max {
        return Ok(text);
    }
    Ok(json!({
        "truncated": true,
        "bytes": text.len(),
        "max_bytes": max,
        "note": "the result is larger than `max_bytes` and was left out: ask for less with `limit`, `offset`, `depth` or a narrower `scope`, or pass a larger `max_bytes`",
    })
    .to_string())
}

/// Which part of a list a call asks for.
struct Page {
    offset: usize,
    limit: usize,
}

impl Page {
    fn of(args: &Value, default_limit: usize) -> Result<Page, String> {
        Ok(Page { offset: count(args, "offset", 0)?, limit: count(args, "limit", default_limit)? })
    }

    /// The entries of `items` on the page, and how many `items` has in all, written into
    /// `out` as `total`, `offset`, `truncated` and `omitted` (the entries after the page).
    fn take<T: serde::Serialize>(&self, items: &[T], out: &mut Value) -> Value {
        let shown: Vec<&T> = items.iter().skip(self.offset).take(self.limit).collect();
        let omitted = items.len().saturating_sub(self.offset + shown.len());
        out["total"] = json!(items.len());
        out["offset"] = json!(self.offset);
        out["truncated"] = json!(omitted > 0);
        out["omitted"] = json!(omitted);
        json!(shown)
    }
}

/// Cut every list directly in `value` to `limit` entries. The lists that were cut are named
/// in `omitted`, each with how many entries it lost; `truncated` says whether any was.
fn bound_lists(value: &mut Value, limit: usize) {
    let mut omitted = serde_json::Map::new();
    if let Some(fields) = value.as_object_mut() {
        for (name, field) in fields.iter_mut() {
            if let Some(list) = field.as_array_mut()
                && list.len() > limit
            {
                omitted.insert(name.clone(), json!(list.len() - limit));
                list.truncate(limit);
            }
        }
    }
    value["truncated"] = json!(!omitted.is_empty());
    if !omitted.is_empty() {
        value["omitted"] = Value::Object(omitted);
    }
}

fn parse_scope(args: &Value) -> Result<InspectScope, String> {
    match args.get("scope") {
        None => Ok(InspectScope::Project),
        Some(value) => match value.as_str() {
            Some("project") => Ok(InspectScope::Project),
            Some("deps" | "with_dependencies") => Ok(InspectScope::WithDependencies),
            Some("all") => Ok(InspectScope::All),
            _ => Err("scope must be project, deps, or all".into()),
        },
    }
}

fn parse_direction(args: &Value) -> Result<SliceDirection, String> {
    match args.get("direction") {
        None => Ok(SliceDirection::Both),
        Some(value) => match value.as_str() {
            Some("backward") => Ok(SliceDirection::Backward),
            Some("forward") => Ok(SliceDirection::Forward),
            Some("both") => Ok(SliceDirection::Both),
            _ => Err("direction must be backward, forward, or both".into()),
        },
    }
}

/// How many types a list from `inspect_layout` has when no `limit` is given: enough to see
/// the largest, few enough to read.
const LAYOUT_LIST_LIMIT: usize = 30;

fn text_arg(args: &Value, key: &str) -> Result<Option<String>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

fn number_arg(args: &Value, key: &str) -> Result<Option<u32>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| format!("{key} must be a nonnegative integer")),
    }
}

fn layout_query(args: &Value) -> Result<LayoutQuery, String> {
    let sort = match text_arg(args, "sort")?.as_deref() {
        None | Some("size") => LayoutSort::Size,
        Some("padding") => LayoutSort::Padding,
        Some("avoidable") => LayoutSort::Avoidable,
        Some("name") => LayoutSort::Name,
        Some(_) => return Err("sort must be size, padding, avoidable, or name".into()),
    };
    let mut query = LayoutQuery {
        ty: text_arg(args, "type")?,
        file: text_arg(args, "file")?,
        offset: number_arg(args, "offset")?,
        line: number_arg(args, "line")?,
        column: number_arg(args, "column")?,
        scope: parse_scope(args)?,
        sort,
        limit: None,
    };
    if query.ty.is_none() && query.file.is_none() {
        query.limit = Some(count(args, "limit", LAYOUT_LIST_LIMIT)?);
    }
    Ok(query)
}

/// A type in a list: what is needed to pick the ones worth asking about in full.
fn layout_row(layout: &TypeLayout) -> Value {
    let mut row = json!({
        "type": layout.path.as_deref().unwrap_or(&layout.name),
        "kind": layout.kind,
        "summary": layout.summary(),
    });
    if layout.is_known() {
        row["size"] = json!(layout.size);
        row["align"] = json!(layout.align);
        row["padding"] = json!(layout.padding.total);
        row["avoidable"] = json!(layout.padding.avoidable);
    }
    if let (Some(file), Some(line)) = (&layout.file, layout.line) {
        row["file"] = json!(file);
        row["line"] = json!(line);
    }
    row
}

fn count(args: &Value, key: &str, default: usize) -> Result<usize, String> {
    match args.get(key) {
        None => Ok(default),
        Some(value) => value
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| format!("{key} must be a nonnegative integer")),
    }
}

fn symbol_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key).and_then(Value::as_str).ok_or_else(|| format!("missing `{key}`"))
}

/// The byte offset of `line` and `column` (both from 1, the column in characters) in `text`.
pub fn offset_of(text: &str, line: u32, column: u32) -> Result<u32, String> {
    let mut start = 0usize;
    for _ in 1..line.max(1) {
        match text[start..].find('\n') {
            Some(end) => start += end + 1,
            None => return Err(format!("line {line} is past the end of the file")),
        }
    }
    let rest = &text[start..];
    let rest = &rest[..rest.find('\n').unwrap_or(rest.len())];
    let within =
        rest.char_indices().nth(column.max(1) as usize - 1).map_or(rest.len(), |(at, _)| at);
    u32::try_from(start + within).map_err(|_| "the file is too large".to_string())
}

fn call_tool<B: InspectBackend>(
    backend: &mut B,
    name: &str,
    args: &Value,
) -> Result<Value, String> {
    match name {
        "inspect_architecture" => {
            let limit = count(args, "limit", DEFAULT_LIMIT)?;
            let g = backend.graph(parse_scope(args)?)?;
            let mut metrics = json!(g.metrics);
            // `inspect_hotspots` lists them
            if let Some(metrics) = metrics.as_object_mut() {
                metrics.remove("hotspots");
            }
            let mut out = json!({
                "name": g.name,
                "scope": g.analysis.scope,
                "active_rules": g.analysis.active_rules,
                "metrics": metrics,
                "packages": g.packages,
                "package_edges": g.package_edges,
                "violations": g.violations,
            });
            bound_lists(&mut out, limit);
            out["analysis"] = query::analysis_json(&g.analysis.diagnostics)
                .unwrap_or_else(|| json!({ "complete": true }));
            Ok(out)
        }
        "inspect_callers" | "inspect_callees" => {
            let callers = name == "inspect_callers";
            let sym = symbol_arg(args, "symbol")?;
            let depth = count(args, "depth", 2)?;
            let page = Page::of(args, DEFAULT_LIMIT)?;
            let g = backend.graph(parse_scope(args)?)?;
            let found = if callers {
                query::callers(&g, sym, depth)?
            } else {
                query::callees(&g, sym, depth)?
            };
            let mut out = query::call_search_json(&found, callers, &g);
            out["depth"] = json!(depth);
            out[if callers { "callers" } else { "callees" }] =
                page.take(&found.neighbors, &mut out);
            Ok(out)
        }
        "inspect_path" => {
            let from = symbol_arg(args, "from")?;
            let to = symbol_arg(args, "to")?;
            let g = backend.graph(parse_scope(args)?)?;
            let answer = query::shortest_path(&g, from, to)?;
            let mut out = json!(answer);
            out["note"] = json!(answer.describe(from, to).trim_end());
            if let Some(analysis) = query::analysis_json(&g.analysis.diagnostics) {
                out["analysis"] = analysis;
            }
            Ok(out)
        }
        "inspect_hotspots" => {
            let page = Page::of(args, 15)?;
            let g = backend.graph(parse_scope(args)?)?;
            Ok(query::hotspots_json(&g, page.offset, page.limit))
        }
        "inspect_check" => {
            let scope = parse_scope(args)?;
            let limit = count(args, "limit", DEFAULT_LIMIT)?;
            let mut verdict = match backend.graph(scope) {
                Ok(graph) => query::check_json(&graph),
                Err(error) => {
                    json!({ "ok": false, "status": "incomplete", "scope": scope, "error": error, "violations": [] })
                }
            };
            bound_lists(&mut verdict, limit);
            Ok(verdict)
        }
        "inspect_diff" => {
            let base = args.get("base_ref").and_then(Value::as_str).unwrap_or("HEAD~1");
            let limit = count(args, "limit", DEFAULT_LIMIT)?;
            let diff = backend.diff(base, parse_scope(args)?)?;
            let mut out = json!(diff);
            bound_lists(&mut out, limit);
            Ok(out)
        }
        "inspect_flow" => {
            let sym = symbol_arg(args, "symbol")?;
            // the same symbol `inspect_callers` would answer for
            let g = backend.graph(parse_scope(args)?)?;
            let id = query::resolve_callable(&g, sym)?.id.clone();
            Ok(json!(backend.flow(&id)?))
        }
        "inspect_slice" => {
            let file = symbol_arg(args, "file")?;
            let offset = match (number_arg(args, "offset")?, number_arg(args, "line")?) {
                (Some(offset), _) => offset,
                (None, Some(line)) => {
                    let column = number_arg(args, "column")?.unwrap_or(1);
                    offset_of(&backend.source(file)?, line, column)?
                }
                (None, None) => {
                    return Err(
                        "give `line` and `column` (both from 1), or a UTF-8 byte `offset`".into()
                    );
                }
            };
            Ok(json!(backend.slice(file, offset, parse_direction(args)?)?))
        }
        "inspect_error_flow" => {
            let page = Page::of(args, DEFAULT_LIMIT)?;
            let ef = backend.error_flow(parse_scope(args)?)?;
            let mut out = json!({ "fallible_functions": ef.fallible_functions });
            let edges = page.take(&ef.edges, &mut out);
            // the functions the listed edges are between
            let shown: std::collections::HashSet<&str> = ef
                .edges
                .iter()
                .skip(page.offset)
                .take(page.limit)
                .flat_map(|edge| [edge.from.as_str(), edge.to.as_str()])
                .collect();
            out["nodes"] = json!(
                ef.nodes
                    .iter()
                    .filter(|node| shown.contains(node.symbol_id.as_str()))
                    .collect::<Vec<_>>()
            );
            out["edges"] = edges;
            if let Some(analysis) = query::analysis_json(&ef.diagnostics) {
                out["analysis"] = analysis;
            }
            Ok(out)
        }
        "inspect_layout" => {
            let query = layout_query(args)?;
            let layouts = backend.layout(&query)?;
            Ok(if query.ty.is_none() && query.file.is_none() {
                json!({ "sorted_by": query.sort, "types": layouts.iter().map(layout_row).collect::<Vec<_>>() })
            } else {
                json!(layouts)
            })
        }
        other => Err(format!("unknown tool `{other}`")),
    }
}

const SYMBOL: &str = "A function, method or static: its id (`pkg::name`, `pkg::Type::method`, `pkg::Type::Trait::method`; the root package is `root`), its qualified name, or a bare name if only one symbol has it. A name several symbols share is an error that lists them.";
const SCOPE: &str = "Which packages the graph has: `project` (default: the project's own), `deps` (and its dependencies), `all` (and the core library). Calls into packages outside the scope are listed, but not followed further.";
const LIMIT: &str = "The most entries of a list to return (default 200). `total`, `truncated` and `omitted` say what was left out.";
const OFFSET: &str = "How many entries of the list to skip, to read on after a truncated result.";
const MAX_BYTES: &str = "The most bytes of text the result may have (default 100000). A larger result is replaced by a note with its size.";
const EDGES: &str = "Followed: direct calls; calls of a trait's method for a type parameter or a `dyn` value, to every impl (`via_dispatch`: the callee is one candidate of several); destructors of dropped values (`implicit_drop`); functions used as values (`fn_value`: passed or stored, not called there); statics a function uses and what their initializers call (`static_use`). Not followed: calls through closures and function pointers (counted in `indirect_sites`), drops of values whose type is a type parameter or `dyn`, and the bodies of functions with compile errors (`analysis.complete: false`).";

pub fn tool_schemas() -> Vec<Value> {
    let scope =
        || json!({ "type": "string", "enum": ["project", "deps", "all"], "description": SCOPE });
    let symbol = || json!({ "type": "string", "description": SYMBOL });
    let limit =
        |default: usize| json!({ "type": "integer", "default": default, "description": LIMIT });
    let offset = || json!({ "type": "integer", "default": 0, "description": OFFSET });
    let max_bytes =
        || json!({ "type": "integer", "default": DEFAULT_MAX_BYTES, "description": MAX_BYTES });
    vec![
        json!({
            "name": "inspect_architecture",
            "description": "The packages of an Ebe project with their sizes and layers, the dependencies between packages (imports and direct calls), summary metrics, and the violations of the `[inspect.rules]` of `ebe.toml`. `analysis.complete` is false when the code has errors.",
            "inputSchema": {
                "type": "object",
                "properties": { "scope": scope(), "limit": limit(DEFAULT_LIMIT), "max_bytes": max_bytes() }
            }
        }),
        json!({
            "name": "inspect_callers",
            "description": format!("The functions that call a function, directly or through others, up to `depth` hops (default 2: raise it to see further). Each entry has the hop it is at and the kind of the edge that reached it. `complete` is false when the list may miss callers: `indirect_sites` counts the calls through closures and function pointers of the graph, any of which may call a function that was passed as a value. {EDGES}"),
            "inputSchema": {
                "type": "object",
                "required": ["symbol"],
                "properties": {
                    "symbol": symbol(),
                    "depth": { "type": "integer", "default": 2, "description": "How many hops to follow." },
                    "scope": scope(),
                    "limit": limit(DEFAULT_LIMIT),
                    "offset": offset(),
                    "max_bytes": max_bytes()
                }
            }
        }),
        json!({
            "name": "inspect_callees",
            "description": format!("The functions a function calls, directly or through others, up to `depth` hops (default 2: raise it to see further). Each entry has the hop it is at and the kind of the edge that reached it. `complete` is false when the list may miss callees: `indirect_sites` counts the calls through closures and function pointers in the functions that were looked at. {EDGES}"),
            "inputSchema": {
                "type": "object",
                "required": ["symbol"],
                "properties": {
                    "symbol": symbol(),
                    "depth": { "type": "integer", "default": 2, "description": "How many hops to follow." },
                    "scope": scope(),
                    "limit": limit(DEFAULT_LIMIT),
                    "offset": offset(),
                    "max_bytes": max_bytes()
                }
            }
        }),
        json!({
            "name": "inspect_path",
            "description": format!("The shortest way from one function to another over the edges that are followed. `status` is `found` (`path` and the kind of each hop in `hops`), `none` (there is no path and every call on the way was followed) or `unknown` (no path was found, but `indirect_sites` calls through closures or function pointers on the way were not followed, or the code has errors, so one may exist). `note` says the same in words. {EDGES}"),
            "inputSchema": {
                "type": "object",
                "required": ["from", "to"],
                "properties": { "from": symbol(), "to": symbol(), "scope": scope(), "max_bytes": max_bytes() }
            }
        }),
        json!({
            "name": "inspect_hotspots",
            "description": "The functions of the scope ranked by `score = cyclomatic * (fan_in + 1) + lines / 4`, the highest first; tests are left out. `cyclomatic` is the number of decisions in the function plus one (each `if`, loop, `match` arm beyond the first, `&&`, `||` and `?`; checks the compiler adds are not counted). `fan_in` and `fan_out` count the functions with a followed edge to and from it. `total` is the number of functions ranked.",
            "inputSchema": {
                "type": "object",
                "properties": { "limit": limit(15), "offset": offset(), "scope": scope(), "max_bytes": max_bytes() }
            }
        }),
        json!({
            "name": "inspect_check",
            "description": "Evaluate the `[inspect.rules]` of `ebe.toml`: forbidden package dependencies (`deny`, where the root package is written `root`), `max_function_complexity`, and the size and padding budgets of types. `status` is `pass`, `violations`, or `incomplete` when the code has errors and the verdict cannot be trusted. A `deny` pattern that matches no package is a violation.",
            "inputSchema": {
                "type": "object",
                "properties": { "scope": scope(), "limit": limit(DEFAULT_LIMIT), "max_bytes": max_bytes() }
            }
        }),
        json!({
            "name": "inspect_diff",
            "description": "Compare the saved working tree with a commit (`base_ref`, default `HEAD~1`), by what the code does: symbols added and removed, signatures changed, behaviour changed (`behavior_changed`), and changes of comments and layout only (`cosmetic_only`). Moving a function within its file or to another file of its package, and adding lines around it, is not a change. `blast_radius` lists the unchanged functions that reach a changed one over the followed edges, in either snapshot. Fails when either side has compile errors or `base_ref` is not a commit. Each list is cut at `limit`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "base_ref": { "type": "string", "default": "HEAD~1", "description": "A branch, tag or commit." },
                    "scope": scope(),
                    "limit": limit(DEFAULT_LIMIT),
                    "max_bytes": max_bytes()
                }
            }
        }),
        json!({
            "name": "inspect_flow",
            "description": "The control-flow graph of one function as the compiler sees it (MIR): its blocks with their source lines and what they do, the edges between them, its locals, and where values are created, moved, borrowed and dropped. A function with a compile error has no flow.",
            "inputSchema": {
                "type": "object",
                "required": ["symbol"],
                "properties": { "symbol": symbol(), "scope": scope(), "max_bytes": max_bytes() }
            }
        }),
        json!({
            "name": "inspect_slice",
            "description": "The dataflow slice of a local variable inside its function: the source spans that its value at the given place depends on (`backward`), that depend on it (`forward`), or `both` (default). The place is an occurrence of the variable, given as `line` and `column` (from 1, the column in characters) or as a UTF-8 byte `offset`. The slice does not leave the function.",
            "inputSchema": {
                "type": "object",
                "required": ["file"],
                "properties": {
                    "file": { "type": "string", "description": "A source file by its path from the project's directory, as `src/main.ebe`." },
                    "line": { "type": "integer", "description": "From 1." },
                    "column": { "type": "integer", "description": "From 1, in characters." },
                    "offset": { "type": "integer", "description": "A byte offset, instead of line and column." },
                    "direction": { "type": "string", "enum": ["backward", "forward", "both"] },
                    "max_bytes": max_bytes()
                }
            }
        }),
        json!({
            "name": "inspect_layout",
            "description": "Memory layout of Ebe types: size, alignment, the offset and size of every field, where the padding is, and the field order that wastes the least. Give `type` (a name, a path such as game::Particle, or a written type such as Option<Box<Node>>), or `file` with `line` and `column` (or a byte `offset`) for the type of what is written there. With neither, lists the structs and enums of `scope`, sorted, one row each. Ebe keeps fields in the order they are declared, so reordering them as `best_order` says saves `padding.avoidable` bytes per value; `order_fixed` says when the order must stay. Sizes are for the project's target; `other_pointer` gives them for the other pointer width.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "type": { "type": "string" },
                    "file": { "type": "string" },
                    "line": { "type": "integer", "description": "From 1." },
                    "column": { "type": "integer", "description": "From 1, in characters." },
                    "offset": { "type": "integer", "description": "A byte offset, instead of line and column." },
                    "scope": scope(),
                    "sort": { "type": "string", "enum": ["size", "padding", "avoidable", "name"] },
                    "limit": { "type": "integer", "default": 30 },
                    "max_bytes": max_bytes()
                }
            }
        }),
        json!({
            "name": "inspect_error_flow",
            "description": "How `Result` and `Option` failures travel between the functions of the scope, as edges: `constructs` (an `Err(..)` or `None` written in the function; `from` and `to` are that function), `propagates` (a `?` passes the failure of `from` on to the caller `to`; `into` is set when the `?` wraps it into another error type), `handles` (`to` branches on what `from` returned), `discards` (`to` ignores it) and `unresolved` (the value goes somewhere this does not follow, such as into another call). `fallible_functions` counts the functions that return a `Result` or an `Option`. Calls through closures and function pointers are not seen.",
            "inputSchema": {
                "type": "object",
                "properties": { "scope": scope(), "limit": limit(DEFAULT_LIMIT), "offset": offset(), "max_bytes": max_bytes() }
            }
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use ebe_inspect_model::{CallKind, ErrorFlowEdge, ErrorFlowKind, ErrorFlowNode, SymbolKind};

    struct Dummy;
    impl InspectBackend for Dummy {
        fn graph(&mut self, _: InspectScope) -> Result<WorkspaceGraph, String> {
            Ok(WorkspaceGraph { name: "demo".into(), ..WorkspaceGraph::default() })
        }
        fn flow(&mut self, _: &str) -> Result<FunctionFlow, String> {
            Err("none".into())
        }
        fn slice(&mut self, _: &str, _: u32, _: SliceDirection) -> Result<SliceResult, String> {
            Err("none".into())
        }
        fn error_flow(&mut self, _: InspectScope) -> Result<ErrorFlowGraph, String> {
            Ok(ErrorFlowGraph::default())
        }
        fn diff(&mut self, base: &str, _: InspectScope) -> Result<SemanticDiff, String> {
            Ok(SemanticDiff {
                base_ref: base.into(),
                head_ref: "HEAD".into(),
                ..SemanticDiff::default()
            })
        }
        fn source(&mut self, _: &str) -> Result<String, String> {
            Ok("fn main() {\n    let żółw = 1;\n}\n".into())
        }
        fn layout(&mut self, query: &LayoutQuery) -> Result<Vec<TypeLayout>, String> {
            let named = |name: &str, size| TypeLayout {
                name: name.into(),
                path: Some(format!("root::{name}")),
                size,
                align: 8,
                ..TypeLayout::default()
            };
            match (&query.ty, query.limit) {
                (Some(name), _) => Ok(vec![named(name, 48)]),
                (None, limit) => Ok([named("Big", 64), named("Small", 8)]
                    .into_iter()
                    .take(limit.unwrap_or(9))
                    .collect()),
            }
        }
    }

    #[test]
    fn mcp_initialize_list_and_call() {
        let mut backend = Dummy;
        let init =
            handle_jsonrpc(&mut backend, &json!({"jsonrpc":"2.0","id":1,"method":"initialize"}))
                .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "ebe-inspect");

        let list =
            handle_jsonrpc(&mut backend, &json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
                .unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 11);

        let call = handle_jsonrpc(
            &mut backend,
            &json!({
                "jsonrpc":"2.0","id":3,"method":"tools/call",
                "params":{"name":"inspect_architecture","arguments":{"scope":"project"}}
            }),
        )
        .unwrap();
        assert_eq!(call["result"]["isError"], false);
        assert!(call["result"]["content"][0]["text"].as_str().unwrap().contains("\"demo\""));
    }

    #[test]
    fn a_layout_is_given_in_full_for_a_type_and_as_rows_for_a_list() {
        let mut backend = Dummy;
        let mut call = |arguments: Value| {
            let reply = handle_jsonrpc(
                &mut backend,
                &json!({
                    "jsonrpc":"2.0","id":1,"method":"tools/call",
                    "params":{"name":"inspect_layout","arguments":arguments}
                }),
            )
            .unwrap();
            let text = reply["result"]["content"][0]["text"].as_str().unwrap().to_string();
            (reply["result"]["isError"].as_bool().unwrap(), text)
        };
        let (failed, text) = call(json!({"type": "Particle"}));
        let full: Value = serde_json::from_str(&text).unwrap();
        assert!(!failed);
        assert_eq!(
            (&full[0]["name"], &full[0]["size"], &full[0]["status"]["state"]),
            (&json!("Particle"), &json!(48), &json!("known"))
        );
        let (_, text) = call(json!({"sort": "padding", "limit": 1}));
        let list: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            list,
            json!({
                "sorted_by": "padding",
                "types": [{"type": "root::Big", "kind": "struct", "summary": "size 64, align 8", "size": 64, "align": 8, "padding": 0, "avoidable": 0}],
            })
        );
        assert_eq!(
            call(json!({"sort": "weight"})),
            (true, "sort must be size, padding, avoidable, or name".to_string())
        );
        assert_eq!(call(json!({"type": 3})), (true, "type must be a string".to_string()));
    }

    /// A project of `functions` functions, `f000` calling each of the others, with as many
    /// error edges.
    struct Chain {
        functions: usize,
        /// The symbol `flow` was asked for.
        flow_of: Option<String>,
        /// The offset `slice` was asked for.
        sliced_at: Option<u32>,
    }

    impl Chain {
        fn new(functions: usize) -> Chain {
            Chain { functions, flow_of: None, sliced_at: None }
        }
        fn ids(&self) -> Vec<String> {
            (0..self.functions).map(|at| format!("p::f{at:03}")).collect()
        }
    }

    impl InspectBackend for Chain {
        fn graph(&mut self, _: InspectScope) -> Result<WorkspaceGraph, String> {
            let ids = self.ids();
            let mut symbols: Vec<(&str, SymbolKind)> =
                ids.iter().map(|id| (id.as_str(), SymbolKind::Fn)).collect();
            symbols.push(("p::Shape", SymbolKind::Trait));
            symbols.push(("p::One::Shape::area", SymbolKind::Method));
            symbols.push(("p::Two::Shape::area", SymbolKind::Method));
            let edges: Vec<(&str, &str, CallKind)> = ids[1..]
                .iter()
                .map(|id| (ids[0].as_str(), id.as_str(), CallKind::Direct))
                .collect();
            Ok(query::tests::graph_of(&symbols, &edges))
        }
        fn flow(&mut self, symbol: &str) -> Result<FunctionFlow, String> {
            self.flow_of = Some(symbol.to_string());
            Err(format!("asked for `{symbol}`"))
        }
        fn slice(
            &mut self,
            _: &str,
            offset: u32,
            _: SliceDirection,
        ) -> Result<SliceResult, String> {
            self.sliced_at = Some(offset);
            Err("no local variable there".into())
        }
        fn error_flow(&mut self, _: InspectScope) -> Result<ErrorFlowGraph, String> {
            let ids = self.ids();
            Ok(ErrorFlowGraph {
                nodes: ids
                    .iter()
                    .map(|id| ErrorFlowNode {
                        symbol_id: id.clone(),
                        qualified: id.clone(),
                        package: "p".into(),
                        file: "src/p.ebe".into(),
                        line: 1,
                        error_type: "E".into(),
                    })
                    .collect(),
                edges: ids[1..]
                    .iter()
                    .map(|id| ErrorFlowEdge {
                        from: id.clone(),
                        to: ids[0].clone(),
                        kind: ErrorFlowKind::Propagates,
                        error_type: "E".into(),
                        line: 2,
                        into: None,
                    })
                    .collect(),
                fallible_functions: ids.len(),
                diagnostics: Vec::new(),
            })
        }
        fn diff(&mut self, _: &str, _: InspectScope) -> Result<SemanticDiff, String> {
            Err("none".into())
        }
        fn source(&mut self, _: &str) -> Result<String, String> {
            Ok("fn main() {\n    let żółw = 1;\n}\n".into())
        }
        fn layout(&mut self, _: &LayoutQuery) -> Result<Vec<TypeLayout>, String> {
            Err("none".into())
        }
    }

    /// What a tool answers: whether it failed, and its text.
    fn call(backend: &mut impl InspectBackend, tool: &str, arguments: Value) -> (bool, String) {
        let reply = handle_jsonrpc(
            backend,
            &json!({
                "jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name":tool,"arguments":arguments}
            }),
        )
        .unwrap();
        (
            reply["result"]["isError"].as_bool().unwrap(),
            reply["result"]["content"][0]["text"].as_str().unwrap().to_string(),
        )
    }

    fn answer(backend: &mut impl InspectBackend, tool: &str, arguments: Value) -> Value {
        let (failed, text) = call(backend, tool, arguments);
        assert!(!failed, "{text}");
        assert!(!text.contains('\n'), "results are one line of JSON");
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn every_line_gets_an_answer_that_names_what_is_wrong_with_it() {
        let input = "this is not json\n\n[{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"ping\"}]\n{\"jsonrpc\":\"2.0\",\"id\":6}\n\"text\"\n{\"jsonrpc\":\"2.0\",\"id\":8,\"method\":\"ping\"}\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n";
        let mut output = Vec::new();
        serve_stdio(&mut Dummy, input.as_bytes(), &mut output).unwrap();
        let replies: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let seen: Vec<(Value, Value)> = replies
            .iter()
            .map(|reply| (reply["id"].clone(), reply["error"]["code"].clone()))
            .collect();
        assert_eq!(
            seen,
            [
                (Value::Null, json!(-32700)),
                (Value::Null, json!(-32600)),
                (json!(6), json!(-32600)),
                (Value::Null, json!(-32600)),
                (json!(8), Value::Null),
            ],
            "{replies:?}"
        );
        assert!(
            replies[0]["error"]["message"].as_str().unwrap().starts_with("parse error"),
            "{replies:?}"
        );
        assert!(
            replies[1]["error"]["message"].as_str().unwrap().contains("batches are not supported"),
            "{replies:?}"
        );
        assert!(replies.iter().all(|reply| reply["jsonrpc"] == "2.0"));
    }

    #[test]
    fn long_lists_are_cut_and_say_so() {
        let mut backend = Chain::new(501);

        let all = answer(
            &mut backend,
            "inspect_callees",
            json!({"symbol": "f000", "depth": 5, "limit": 1000}),
        );
        assert_eq!(
            (all["callees"].as_array().unwrap().len(), &all["total"], &all["truncated"]),
            (500, &json!(500), &json!(false))
        );

        // the default is a bound too
        let default =
            answer(&mut backend, "inspect_callees", json!({"symbol": "f000", "depth": 5}));
        assert_eq!(default["callees"].as_array().unwrap().len(), DEFAULT_LIMIT);
        assert_eq!(
            (&default["total"], &default["truncated"], &default["omitted"]),
            (&json!(500), &json!(true), &json!(300))
        );

        let page = answer(
            &mut backend,
            "inspect_callees",
            json!({"symbol": "f000", "depth": 5, "limit": 2, "offset": 498}),
        );
        let listed: Vec<&str> = page["callees"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["symbol_id"].as_str().unwrap())
            .collect();
        assert_eq!(listed, ["p::f499", "p::f500"]);
        assert_eq!(
            (&page["total"], &page["offset"], &page["truncated"], &page["omitted"]),
            (&json!(500), &json!(498), &json!(false), &json!(0))
        );

        let hot = answer(&mut backend, "inspect_hotspots", json!({"limit": 3}));
        assert_eq!(
            (hot["hotspots"].as_array().unwrap().len(), &hot["total"], &hot["truncated"]),
            (3, &json!(503), &json!(true))
        );
        assert_eq!(hot["score"], "cyclomatic * (fan_in + 1) + lines / 4");

        let errors = answer(&mut backend, "inspect_error_flow", json!({"limit": 2}));
        assert_eq!(
            (errors["edges"].as_array().unwrap().len(), &errors["total"], &errors["truncated"]),
            (2, &json!(500), &json!(true))
        );
        // the nodes are those of the edges that are listed
        assert_eq!(errors["nodes"].as_array().unwrap().len(), 3);
        assert_eq!(errors["fallible_functions"], 501);

        // a result that is still too large is left out, and its size given
        let (failed, text) = call(
            &mut backend,
            "inspect_callees",
            json!({"symbol": "f000", "limit": 1000, "max_bytes": 2000}),
        );
        let note: Value = serde_json::from_str(&text).unwrap();
        assert!(!failed && text.len() < 2000, "{text}");
        assert_eq!((&note["truncated"], &note["max_bytes"]), (&json!(true), &json!(2000)));
        assert!(
            note["bytes"].as_u64().unwrap() > 2000
                && note["note"].as_str().unwrap().contains("`limit`"),
            "{text}"
        );

        assert!(call(&mut backend, "inspect_callees", json!({"symbol": "f000", "limit": -1})).0);
    }

    #[test]
    fn tools_resolve_names_as_the_command_line_does_and_take_lines_and_columns() {
        let mut backend = Chain::new(3);
        // `flow` asks the compiler for the symbol the graph resolved, by its id
        let (failed, text) = call(&mut backend, "inspect_flow", json!({"symbol": "f001"}));
        assert_eq!(
            (failed, text.as_str(), backend.flow_of.as_deref()),
            (true, "asked for `p::f001`", Some("p::f001"))
        );
        let ambiguous =
            "ambiguous symbol `area`; candidates: p::One::Shape::area, p::Two::Shape::area";
        for tool in ["inspect_flow", "inspect_callers", "inspect_callees"] {
            assert_eq!(
                call(&mut backend, tool, json!({"symbol": "area"})),
                (true, ambiguous.to_string()),
                "{tool}"
            );
        }
        assert_eq!(
            call(&mut backend, "inspect_callers", json!({"symbol": "Shape"})),
            (
                true,
                "`p::Shape` is a trait, not a function: it has no callers or callees".to_string()
            )
        );

        // line 2, column 12 is the `w` of `żółw`: 3 characters of 2 bytes before it
        assert_eq!(offset_of("fn main() {\n    let żółw = 1;\n}\n", 2, 12), Ok(12 + 4 + 4 + 6));
        let _ = call(
            &mut backend,
            "inspect_slice",
            json!({"file": "src/main.ebe", "line": 2, "column": 12}),
        );
        assert_eq!(backend.sliced_at, Some(26));
        let _ = call(&mut backend, "inspect_slice", json!({"file": "src/main.ebe", "offset": 5}));
        assert_eq!(backend.sliced_at, Some(5));
        assert_eq!(
            call(&mut backend, "inspect_slice", json!({"file": "src/main.ebe"})),
            (true, "give `line` and `column` (both from 1), or a UTF-8 byte `offset`".to_string())
        );
        assert!(offset_of("one\n", 3, 1).unwrap_err().contains("past the end"));

        // a path that was not found says why in words
        let path = answer(&mut backend, "inspect_path", json!({"from": "f001", "to": "f002"}));
        assert_eq!(
            (&path["status"], &path["note"]),
            (&json!("none"), &json!("no call path found from `f001` to `f002`"))
        );
        let path = answer(&mut backend, "inspect_path", json!({"from": "f000", "to": "f002"}));
        assert_eq!(path["note"], "p::f000 -> p::f002");
    }

    #[test]
    fn tool_descriptions_say_what_is_followed_and_what_bounds_a_result() {
        let init =
            handle_jsonrpc(&mut Dummy, &json!({"jsonrpc":"2.0","id":1,"method":"initialize"}))
                .unwrap();
        assert!(init["result"]["instructions"].as_str().unwrap().contains("max_bytes"), "{init}");
        let tools = tool_schemas();
        let tool = |name: &str| tools.iter().find(|tool| tool["name"] == name).unwrap();
        for name in ["inspect_callers", "inspect_callees", "inspect_path"] {
            let text = tool(name)["description"].as_str().unwrap();
            for word in [
                "implicit_drop",
                "fn_value",
                "static_use",
                "indirect_sites",
                "every impl",
                "compile errors",
            ] {
                assert!(text.contains(word), "{name} does not mention {word}: {text}");
            }
        }
        for name in ["inspect_callers", "inspect_callees", "inspect_hotspots", "inspect_error_flow"]
        {
            let properties = &tool(name)["inputSchema"]["properties"];
            assert!(properties["limit"].is_object() && properties["offset"].is_object(), "{name}");
        }
        assert!(
            tools.iter().all(|tool| tool["inputSchema"]["properties"]["max_bytes"].is_object())
        );
        let slice = &tool("inspect_slice")["inputSchema"]["properties"];
        assert!(
            slice["line"].is_object() && slice["column"].is_object() && slice["offset"].is_object()
        );
    }
}
