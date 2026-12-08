//! Lightweight read-only JSON-RPC 2.0 stdio MCP server (`ebe inspect mcp`) exposing
//! Ebe's semantic architecture, call graph, diff, CFG, slicing, and error flow tools to AI agents.

use std::io::{BufRead, Write};

use ebe_inspect_model::{
    ErrorFlowGraph, FunctionFlow, InspectScope, SemanticDiff, SliceDirection, SliceResult,
    WorkspaceGraph,
};
use serde_json::{Value, json};

use crate::query;

/// Abstract backend so the MCP server can run against the daemon or directly against an `Engine`.
pub trait InspectBackend {
    fn graph(&mut self, scope: InspectScope) -> Result<WorkspaceGraph, String>;
    fn flow(&mut self, symbol: &str) -> Result<FunctionFlow, String>;
    fn slice(&mut self, file: &str, offset: u32, direction: SliceDirection) -> Result<SliceResult, String>;
    fn error_flow(&mut self, scope: InspectScope) -> Result<ErrorFlowGraph, String>;
    fn diff(&mut self, base_ref: &str, scope: InspectScope) -> Result<SemanticDiff, String>;
}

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
        let Ok(req) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if let Some(resp) = handle_jsonrpc(backend, &req) {
            writeln!(writer, "{resp}")?;
            writer.flush()?;
        }
    }
    Ok(())
}

/// Handle a single JSON-RPC 2.0 MCP message. Returns `None` for notifications.
pub fn handle_jsonrpc<B: InspectBackend>(backend: &mut B, req: &Value) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or(Value::Null);

    // Notifications without an `id` expect no response.
    let id = id?;

    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": "2024-11-05",
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "ebe-inspect", "version": env!("CARGO_PKG_VERSION") }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_schemas() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match call_tool(backend, name, &args) {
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

fn count(args: &Value, key: &str, default: usize) -> Result<usize, String> {
    match args.get(key) {
        None => Ok(default),
        Some(value) => value.as_u64().and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| format!("{key} must be a nonnegative integer")),
    }
}

fn call_tool<B: InspectBackend>(backend: &mut B, name: &str, args: &Value) -> Result<String, String> {
    match name {
        "inspect_architecture" => {
            let g = backend.graph(parse_scope(args)?)?;
            serde_json::to_string_pretty(&json!({
                "name": g.name,
                "analysis": g.analysis,
                "metrics": g.metrics,
                "packages": g.packages,
                "package_edges": g.package_edges,
                "violations": g.violations,
            }))
            .map_err(|e| e.to_string())
        }
        "inspect_callers" => {
            let sym = args.get("symbol").and_then(Value::as_str).ok_or("missing `symbol`")?;
            let depth = count(args, "depth", 2)?;
            let g = backend.graph(parse_scope(args)?)?;
            let (id, list) = query::callers(&g, sym, depth)?;
            serde_json::to_string_pretty(&json!({ "symbol": id, "callers": list }))
                .map_err(|e| e.to_string())
        }
        "inspect_callees" => {
            let sym = args.get("symbol").and_then(Value::as_str).ok_or("missing `symbol`")?;
            let depth = count(args, "depth", 2)?;
            let g = backend.graph(parse_scope(args)?)?;
            let (id, list) = query::callees(&g, sym, depth)?;
            serde_json::to_string_pretty(&json!({ "symbol": id, "callees": list }))
                .map_err(|e| e.to_string())
        }
        "inspect_path" => {
            let from = args.get("from").and_then(Value::as_str).ok_or("missing `from`")?;
            let to = args.get("to").and_then(Value::as_str).ok_or("missing `to`")?;
            let g = backend.graph(parse_scope(args)?)?;
            let path = query::shortest_path(&g, from, to)?;
            serde_json::to_string_pretty(&json!({ "path": path })).map_err(|e| e.to_string())
        }
        "inspect_hotspots" => {
            let limit = count(args, "limit", 15)?;
            let g = backend.graph(parse_scope(args)?)?;
            let top: Vec<_> = g.metrics.hotspots.iter().take(limit).collect();
            serde_json::to_string_pretty(&top).map_err(|e| e.to_string())
        }
        "inspect_check" => {
            let scope = parse_scope(args)?;
            let verdict = match backend.graph(scope) {
                Ok(graph) => query::check_json(&graph),
                Err(error) => json!({ "ok": false, "status": "incomplete", "scope": scope, "error": error, "violations": [] }),
            };
            serde_json::to_string_pretty(&verdict).map_err(|e| e.to_string())
        }
        "inspect_diff" => {
            let base = args.get("base_ref").and_then(Value::as_str).unwrap_or("HEAD~1");
            let diff = backend.diff(base, parse_scope(args)?)?;
            serde_json::to_string_pretty(&diff).map_err(|e| e.to_string())
        }
        "inspect_flow" => {
            let sym = args.get("symbol").and_then(Value::as_str).ok_or("missing `symbol`")?;
            let flow = backend.flow(sym)?;
            serde_json::to_string_pretty(&flow).map_err(|e| e.to_string())
        }
        "inspect_slice" => {
            let file = args.get("file").and_then(Value::as_str).ok_or("missing `file`")?;
            let offset = args.get("offset").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok())
                .ok_or("offset must be a UTF-8 byte offset between 0 and 4294967295")?;
            let slice = backend.slice(file, offset, parse_direction(args)?)?;
            serde_json::to_string_pretty(&slice).map_err(|e| e.to_string())
        }
        "inspect_error_flow" => {
            let ef = backend.error_flow(parse_scope(args)?)?;
            serde_json::to_string_pretty(&ef).map_err(|e| e.to_string())
        }
        other => Err(format!("unknown tool `{other}`")),
    }
}

pub fn tool_schemas() -> Vec<Value> {
    vec![
        json!({
            "name": "inspect_architecture",
            "description": "Return Ebe workspace packages, dependency edges, cycle counts, metrics, and architectural rule violations.",
            "inputSchema": {
                "type": "object",
                "properties": { "scope": { "type": "string", "enum": ["project", "deps", "all"] } }
            }
        }),
        json!({
            "name": "inspect_callers",
            "description": "Find transitive callers of an Ebe function or method.",
            "inputSchema": {
                "type": "object",
                "required": ["symbol"],
                "properties": {
                    "symbol": { "type": "string" },
                    "depth": { "type": "integer", "default": 2 },
                    "scope": { "type": "string", "enum": ["project", "deps", "all"] }
                }
            }
        }),
        json!({
            "name": "inspect_callees",
            "description": "Find transitive callees of an Ebe function or method.",
            "inputSchema": {
                "type": "object",
                "required": ["symbol"],
                "properties": {
                    "symbol": { "type": "string" },
                    "depth": { "type": "integer", "default": 2 },
                    "scope": { "type": "string", "enum": ["project", "deps", "all"] }
                }
            }
        }),
        json!({
            "name": "inspect_path",
            "description": "Find the shortest call path between two Ebe symbols.",
            "inputSchema": {
                "type": "object",
                "required": ["from", "to"],
                "properties": {
                    "from": { "type": "string" },
                    "to": { "type": "string" },
                    "scope": { "type": "string", "enum": ["project", "deps", "all"] }
                }
            }
        }),
        json!({
            "name": "inspect_hotspots",
            "description": "List the highest-complexity, highest-fan-in functions in the workspace.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "limit": { "type": "integer", "default": 15 },
                    "scope": { "type": "string", "enum": ["project", "deps", "all"] }
                }
            }
        }),
        json!({
            "name": "inspect_check",
            "description": "Evaluate [inspect.rules] architectural boundaries, package cycles, and complexity limits.",
            "inputSchema": {
                "type": "object",
                "properties": { "scope": { "type": "string", "enum": ["project", "deps", "all"] } }
            }
        }),
        json!({
            "name": "inspect_diff",
            "description": "Compute a semantic diff, blast radius, and review clusters against a git ref.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "base_ref": { "type": "string", "default": "HEAD~1" },
                    "scope": { "type": "string", "enum": ["project", "deps", "all"] }
                }
            }
        }),
        json!({
            "name": "inspect_flow",
            "description": "Return the structured MIR control-flow graph, locals, and ownership timeline for a function.",
            "inputSchema": {
                "type": "object",
                "required": ["symbol"],
                "properties": { "symbol": { "type": "string" } }
            }
        }),
        json!({
            "name": "inspect_slice",
            "description": "Compute a Flowistry-style backward/forward dataflow slice at a byte offset in a file.",
            "inputSchema": {
                "type": "object",
                "required": ["file", "offset"],
                "properties": {
                    "file": { "type": "string" },
                    "offset": { "type": "integer" },
                    "direction": { "type": "string", "enum": ["backward", "forward", "both"] }
                }
            }
        }),
        json!({
            "name": "inspect_error_flow",
            "description": "Return the workspace Result/Option error construction, ? propagation, and handling graph.",
            "inputSchema": {
                "type": "object",
                "properties": { "scope": { "type": "string", "enum": ["project", "deps", "all"] } }
            }
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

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
            Ok(SemanticDiff { base_ref: base.into(), head_ref: "HEAD".into(), ..SemanticDiff::default() })
        }
    }

    #[test]
    fn mcp_initialize_list_and_call() {
        let mut backend = Dummy;
        let init = handle_jsonrpc(&mut backend, &json!({"jsonrpc":"2.0","id":1,"method":"initialize"})).unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "ebe-inspect");

        let list = handle_jsonrpc(&mut backend, &json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 10);

        let call = handle_jsonrpc(&mut backend, &json!({
            "jsonrpc":"2.0","id":3,"method":"tools/call",
            "params":{"name":"inspect_architecture","arguments":{"scope":"project"}}
        })).unwrap();
        assert_eq!(call["result"]["isError"], false);
        assert!(call["result"]["content"][0]["text"].as_str().unwrap().contains("\"demo\""));
    }
}
