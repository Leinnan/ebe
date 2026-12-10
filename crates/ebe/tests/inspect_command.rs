//! End-to-end CLI, HTTP web server, runtime tracing, MCP server, and LSP hierarchy/slice
//! tests for `ebe inspect`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

const EBE: &str = env!("CARGO_BIN_EXE_ebe");

struct Project {
    root: PathBuf,
}

impl Project {
    fn new(name: &str) -> Project {
        let base = std::env::temp_dir().join(format!("ebe-inspect-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let out = Command::new(EBE).args(["new", "demo"]).current_dir(&base).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        Project { root: dunce::canonicalize(base.join("demo")).unwrap() }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(EBE);
        cmd.args(args)
            .current_dir(&self.root)
            .env("EBE_DAEMON_IDLE_SECS", "600");
        cmd
    }

    fn ebe(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn write(&self, path: &str, text: &str) {
        let full = self.root.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = Command::new(EBE)
            .args(["daemon", "stop"])
            .current_dir(&self.root)
            .output();
        let _ = std::fs::remove_dir_all(self.root.parent().unwrap());
    }
}

fn populate_sample(project: &Project) {
    project.write(
        "src/store/store.ebe",
        r#"pub trait Measurable {
    fn weight(&self) -> i64;
}

pub struct Entry {
    pub value: i64,
}

impl Measurable for Entry {
    fn weight(&self) -> i64 {
        self.value
    }
}

fn helper(x: i64) -> i64 {
    x * 2 + 1
}

pub fn make_entry(n: i64) -> Result<Entry, str> {
    if n < 0 {
        return Err("negative");
    }
    Ok(Entry { value: helper(n) })
}
"#,
    );
    project.write(
        "src/main.ebe",
        r#"use store;

fn run_once(n: i64) -> Result<i64, str> {
    let e = store::make_entry(n)?;
    Ok(e.value)
}

fn main() {
    match run_once(5) {
        Ok(v) => println("{}", v),
        Err(msg) => println("{}", msg),
    }
}
"#,
    );
}

#[test]
fn cli_subcommands_exports_trace_and_mcp() {
    let project = Project::new("cli");
    populate_sample(&project);

    // 1. Graph exports (Mermaid, DOT, JSON, SCIP)
    let mm = project.ebe(&["inspect", "graph", "--format", "mermaid"]);
    assert!(mm.status.success(), "{}", String::from_utf8_lossy(&mm.stderr));
    let mm_out = String::from_utf8_lossy(&mm.stdout);
    assert!(mm_out.contains("flowchart TD"), "{mm_out}");
    assert!(mm_out.contains("store"), "{mm_out}");

    let scip = project.ebe(&["inspect", "graph", "--format", "scip"]);
    assert!(scip.status.success(), "{}", String::from_utf8_lossy(&scip.stderr));
    let scip_json: Value = serde_json::from_slice(&scip.stdout).unwrap();
    assert!(scip_json["documents"].as_array().unwrap().len() >= 2);

    // 2. Callers, callees, path, hotspots, check, flow, errors
    let callers = project.ebe(&["inspect", "callers", "helper"]);
    assert!(callers.status.success(), "{}", String::from_utf8_lossy(&callers.stderr));
    assert!(String::from_utf8_lossy(&callers.stdout).contains("make_entry"));

    let path = project.ebe(&["inspect", "path", "main", "helper"]);
    assert!(path.status.success(), "{}", String::from_utf8_lossy(&path.stderr));
    let path_out = String::from_utf8_lossy(&path.stdout);
    assert!(path_out.contains("main") && path_out.contains("helper"), "{path_out}");

    let check = project.ebe(&["inspect", "check"]);
    assert!(check.status.success(), "{}", String::from_utf8_lossy(&check.stderr));

    let flow = project.ebe(&["inspect", "flow", "run_once", "--format", "mermaid"]);
    assert!(flow.status.success(), "{}", String::from_utf8_lossy(&flow.stderr));
    assert!(String::from_utf8_lossy(&flow.stdout).contains("flowchart TD"));

    let errors = project.ebe(&["inspect", "errors"]);
    assert!(errors.status.success(), "{}", String::from_utf8_lossy(&errors.stderr));
    assert!(String::from_utf8_lossy(&errors.stdout).contains("make_entry"));

    // 3. `ebe run --trace`, its summary and flags, and the exports of `ebe inspect trace`
    let run = project.ebe(&["run", "--trace"]);
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "11");
    let summary = String::from_utf8_lossy(&run.stderr);
    assert!(summary.contains("wrote trace .ebe/traces/demo.ebetrace (") && summary.contains(" events in "), "{summary}");
    assert!(!summary.contains("did not finish") && !summary.contains("limit"), "{summary}");
    let trace_path = project.root.join(".ebe/traces/demo.ebetrace");
    assert!(std::fs::read(&trace_path).unwrap().starts_with(b"EBETRACE"), "not a binary trace");
    let report = |args: &[&str]| -> Value {
        let out = project.ebe(&[&["inspect", "trace", trace_path.to_str().unwrap()], args].concat());
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let names = |report: &Value| -> Vec<String> {
        report["functions"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_string()).collect()
    };
    let full = report(&["--format", "json"]);
    assert!(names(&full).iter().any(|n| n == "run_once"), "{full}");
    assert_eq!(full["recording"]["capped"], false);

    let chrome = report(&["--format", "chrome-json"]);
    assert!(!chrome["traceEvents"].as_array().unwrap().is_empty());
    let pftrace = project.root.join("demo.pftrace");
    let perf = project.ebe(&["inspect", "trace", trace_path.to_str().unwrap(), "--format", "perfetto", "-o", pftrace.to_str().unwrap()]);
    assert!(perf.status.success(), "{}", String::from_utf8_lossy(&perf.stderr));
    // a protobuf `Trace`: a sequence of field 1 (`packet`), length-delimited
    let bytes = std::fs::read(&pftrace).unwrap();
    assert_eq!(bytes.first(), Some(&0x0a), "not a Perfetto protobuf trace");

    let run = project.ebe(&["run", "--trace", "--trace-exclude", "run_*", "--trace-limit", "64K"]);
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    let excluded = report(&["--format", "json"]);
    assert!(!names(&excluded).iter().any(|n| n == "run_once"), "{excluded}");
    assert!(names(&excluded).iter().any(|n| n == "main"), "{excluded}");
    let map: Value = serde_json::from_slice(&std::fs::read(project.root.join(".ebe/traces/demo.map.json")).unwrap()).unwrap();
    assert!(map["excluded"].as_array().unwrap().iter().any(|f| f.as_str().is_some_and(|f| f.contains("run_once"))), "{map}");
    let bad = project.ebe(&["run", "--trace", "--trace-limit", "lots"]);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("not a size"), "{}", String::from_utf8_lossy(&bad.stderr));
    let untraced = project.ebe(&["run", "--trace-limit", "1M"]);
    assert!(!untraced.status.success(), "--trace-limit needs --trace");

    // 4. `ebe inspect mcp` JSON-RPC 2.0 round-trip
    let mut mcp = project
        .command(&["inspect", "mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = mcp.stdin.take().unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":1,"method":"initialize"})).unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"inspect_callers","arguments":{"symbol":"helper"}}})).unwrap();
    }
    let mcp_out = mcp.wait_with_output().unwrap();
    assert!(mcp_out.status.success(), "{}", String::from_utf8_lossy(&mcp_out.stderr));
    let lines: Vec<Value> = String::from_utf8_lossy(&mcp_out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0]["result"]["serverInfo"]["name"], "ebe-inspect");
    assert_eq!(lines[1]["result"]["tools"].as_array().unwrap().len(), 10);
    assert!(lines[2]["result"]["content"][0]["text"].as_str().unwrap().contains("make_entry"));
}

struct InspectServer {
    child: Child,
    address: String,
}

impl InspectServer {
    fn start(project: &Project) -> Self {
        Self::with_options(project, &[])
    }

    fn with_options(project: &Project, options: &[&str]) -> Self {
        let mut child = project
            .command(&["inspect", "--serve", "--port", "0"])
            .args(options)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let address = line
            .strip_prefix("Serving inspect at http://")
            .and_then(|rest| rest.split('/').next())
            .unwrap_or_else(|| panic!("unexpected first line: {line:?}"))
            .to_string();
        InspectServer { child, address }
    }

    fn get(&self, path: &str) -> (u16, String) {
        self.request("GET", path, "")
    }

    fn request(&self, method: &str, path: &str, headers: &str) -> (u16, String) {
        let mut stream = TcpStream::connect(&self.address).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(stream, "{method} {path} HTTP/1.1\r\nHost: {}\r\n{headers}Connection: close\r\n\r\n", self.address).unwrap();
        let mut buf = String::new();
        stream.read_to_string(&mut buf).unwrap();
        let (head, body) = buf.split_once("\r\n\r\n").unwrap_or((&buf, ""));
        let status: u16 = head.lines().next().unwrap_or("").split_whitespace().nth(1).unwrap_or("0").parse().unwrap_or(0);
        (status, body.to_string())
    }
}

impl Drop for InspectServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn inspect_serve_discovers_and_switches_recordings() {
    use ebe_engine::trace::format::{Event, SegmentHeader, Writer};

    let project = Project::new("trace-picker");
    let server = InspectServer::start(&project);
    let catalog = || {
        let (status, body) = server.get("/api/traces");
        assert_eq!(status, 200, "{body}");
        serde_json::from_str::<Value>(&body).unwrap()
    };
    assert_eq!(catalog(), json!({ "files": [], "active": null }));
    assert_eq!(server.get("/api/trace").0, 404);

    let record = |name, duration| {
        let path = project.root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut writer = Writer::new(std::fs::File::create(path).unwrap());
        writer.segment(&SegmentHeader::default()).unwrap();
        writer.events(1, &[(0, Event::Enter(1)), (duration, Event::Exit)]).unwrap();
    };
    record(".ebe/traces/first.ebetrace", 30);
    record(".ebe/traces/archive/second & third.ebetrace", 60);
    project.write(".ebe/traces/first.map.json", r#"{"functions":[]}"#);
    project.write(".ebe/traces/broken.ebetrace", "invalid trace");
    record(".ebe/other/outside.ebetrace", 90);
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink("../other/outside.ebetrace", project.root.join(".ebe/traces/link.ebetrace")).unwrap();
        symlink("../other", project.root.join(".ebe/traces/linked-dir")).unwrap();
    }
    let files = catalog();
    assert_eq!(files["files"], json!(["archive/second & third.ebetrace", "broken.ebetrace", "first.ebetrace"]));
    assert_eq!(files["active"], Value::Null);

    let post = |file: &str, headers| server.request("POST", &format!("/api/trace/load?file={file}"), headers);
    let load = |file| post(file, "X-Ebe-Inspect: 1\r\n");
    assert_eq!(post("first.ebetrace", "").0, 403);
    assert_eq!(load("%2E%2E%2Fother%2Foutside.ebetrace").0, 404);
    assert_eq!(load("link.ebetrace").0, 404);
    assert_eq!(load("linked-dir%2Foutside.ebetrace").0, 404);

    let select = |name| {
        let (status, body) = load(name);
        assert_eq!(status, 202, "{body}");
        let active: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(catalog()["active"], active);
        active["generation"].as_u64().unwrap()
    };
    let ready = |generation| {
        let endpoint = format!("/api/trace?generation={generation}");
        let until = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let result = server.get(&endpoint);
            if result.0 != 202 {
                return result;
            }
            assert!(std::time::Instant::now() < until, "recording stayed in loading state");
            std::thread::sleep(Duration::from_millis(10));
        }
    };

    let first = select("first.ebetrace");
    let (status, body) = ready(first);
    assert_eq!(status, 200, "{body}");
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["total_ns"], 30);
    let broken = select("broken.ebetrace");
    assert_eq!(ready(broken).0, 500);

    #[cfg(unix)]
    {
        let outside_map = ".ebe/other/outside.map.json";
        project.write(outside_map, "{}");
        let map_link = project.root.join(".ebe/traces/archive/second & third.map.json");
        std::os::unix::fs::symlink(project.root.join(outside_map), &map_link).unwrap();
        let (status, body) = ready(select("archive%2Fsecond%20%26%20third.ebetrace"));
        assert_eq!(status, 500);
        assert!(body.contains("regular files"), "{body}");
        std::fs::remove_file(map_link).unwrap();
    }

    let second = select("archive%2Fsecond%20%26%20third.ebetrace");
    let (status, body) = ready(second);
    assert_eq!(status, 200, "{body}");
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["total_ns"], 60);
    assert_eq!(server.get(&format!("/api/trace/flame?generation={first}")).0, 409);
    assert_eq!(server.get("/api/trace/flame").0, 200);
}

#[test]
fn inspect_serve_http_ui_and_api_endpoints() {
    let project = Project::new("serve");
    populate_sample(&project);

    let server = InspectServer::start(&project);
    let (status, html) = server.get("/");
    assert_eq!(status, 200);
    assert!(html.contains("ebe inspect"));

    let (status, graph_body) = server.get("/api/graph?scope=project");
    assert_eq!(status, 200);
    let g: Value = serde_json::from_str(&graph_body).unwrap();
    assert_eq!(g["name"], "demo");
    assert!(g["packages"].as_array().unwrap().len() >= 2);

    let (status, body) = server.get("/api/revision");
    assert_eq!(status, 200);
    let revision: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(revision["revision"], g["revision"]);
    assert!(revision["process_id"].as_u64().unwrap() > 0);
    assert_eq!(server.get("/api/slice?file=src/main.ebe&offset=invalid").0, 400);
    assert_eq!(server.get("/api/graph?scope=invalid").0, 400);

    let (status, flow_body) = server.get("/api/flow?symbol=make_entry");
    assert_eq!(status, 200);
    let f: Value = serde_json::from_str(&flow_body).unwrap();
    assert!(!f["blocks"].as_array().unwrap().is_empty());

    // The primary entry point and the call outline of `main`: the `match` holds `run_once`
    // (its scrutinee) and then its arms.
    assert_eq!(g["entry_points"][0]["symbol_id"], "root::main");
    assert_eq!(g["entry_points"][0]["primary"], true);
    let (status, outline_body) = server.get("/api/calls?symbol=root::main&scope=project");
    assert_eq!(status, 200, "{outline_body}");
    let o: Value = serde_json::from_str(&outline_body).unwrap();
    assert_eq!(o["symbol_id"], "root::main");
    let matched = &o["nodes"][0];
    assert_eq!(matched["kind"], "match", "{outline_body}");
    let children = matched["children"].as_array().unwrap();
    assert_eq!(children[0]["target"], "root::run_once", "{outline_body}");
    assert!(children.iter().any(|a| a["kind"] == "match_arm" && a["pattern"] == "Ok(v)"), "{outline_body}");
    assert_eq!(server.get("/api/calls?symbol=no_such_fn").0, 400);

    let (status, src_body) = server.get("/api/source?file=src/main.ebe");
    assert_eq!(status, 200);
    let s: Value = serde_json::from_str(&src_body).unwrap();
    assert!(s["contents"].as_str().unwrap().contains("run_once"));
}

#[test]
fn lsp_call_hierarchy_type_hierarchy_and_ebe_slice() {
    let project = Project::new("lsp");
    populate_sample(&project);

    let mut child = project
        .command(&["lsp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());

    let send = |stdin: &mut std::process::ChildStdin, msg: &Value| {
        let body = serde_json::to_string(msg).unwrap();
        write!(stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
        stdin.flush().unwrap();
    };
    let recv_id = |reader: &mut BufReader<std::process::ChildStdout>, want_id: i64| -> Value {
        loop {
            let mut len = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let t = line.trim();
                if t.is_empty() {
                    break;
                }
                if let Some(v) = t.strip_prefix("Content-Length:") {
                    len = v.trim().parse().unwrap();
                }
            }
            let mut buf = vec![0u8; len];
            reader.read_exact(&mut buf).unwrap();
            let val: Value = serde_json::from_slice(&buf).unwrap();
            if val.get("id").and_then(Value::as_i64) == Some(want_id) {
                return val;
            }
        }
    };

    let root_uri = format!("file://{}", project.root.display());
    send(&mut stdin, &json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "rootUri": root_uri, "capabilities": {} }
    }));
    let init = recv_id(&mut reader, 1);
    assert_eq!(init["result"]["capabilities"]["callHierarchyProvider"], true);

    send(&mut stdin, &json!({"jsonrpc":"2.0","method":"initialized","params":{}}));

    let store_path = project.root.join("src/store/store.ebe");
    let store_text = std::fs::read_to_string(&store_path).unwrap();
    let store_uri = format!("file://{}", store_path.display());
    send(&mut stdin, &json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": store_uri, "languageId": "ebe", "version": 1, "text": store_text } }
    }));

    // Call hierarchy on `helper` (line 14, col 4 -> 0-based line 14)
    let helper_line = store_text.lines().position(|l| l.contains("fn helper")).unwrap() as u32;
    send(&mut stdin, &json!({
        "jsonrpc": "2.0", "id": 2, "method": "textDocument/prepareCallHierarchy",
        "params": { "textDocument": { "uri": store_uri }, "position": { "line": helper_line, "character": 4 } }
    }));
    let prep = recv_id(&mut reader, 2);
    let item = prep["result"].as_array().unwrap()[0].clone();
    assert!(item["name"].as_str().unwrap().contains("helper"));

    send(&mut stdin, &json!({
        "jsonrpc": "2.0", "id": 3, "method": "callHierarchy/incomingCalls",
        "params": { "item": item }
    }));
    let incoming = recv_id(&mut reader, 3);
    let callers = incoming["result"].as_array().unwrap();
    assert!(callers.iter().any(|c| c["from"]["name"].as_str().unwrap().contains("make_entry")));

    // Type hierarchy on `Entry`
    let entry_line = store_text.lines().position(|l| l.contains("pub struct Entry")).unwrap() as u32;
    send(&mut stdin, &json!({
        "jsonrpc": "2.0", "id": 4, "method": "textDocument/prepareTypeHierarchy",
        "params": { "textDocument": { "uri": store_uri }, "position": { "line": entry_line, "character": 12 } }
    }));
    let tprep = recv_id(&mut reader, 4);
    let titem = tprep["result"].as_array().unwrap()[0].clone();
    assert!(titem["name"].as_str().unwrap().contains("Entry"));

    send(&mut stdin, &json!({
        "jsonrpc": "2.0", "id": 5, "method": "typeHierarchy/supertypes",
        "params": { "item": titem }
    }));
    let supers = recv_id(&mut reader, 5);
    assert!(supers["result"].as_array().unwrap().iter().any(|t| t["name"].as_str().unwrap().contains("Measurable")));

    // Custom `ebe/slice` on `n` in `make_entry`
    let (make_line, signature) = store_text.lines().enumerate()
        .find(|(_, line)| line.contains("pub fn make_entry")).unwrap();
    let param_column = signature.find("(n:").unwrap() + 1;
    send(&mut stdin, &json!({
        "jsonrpc": "2.0", "id": 6, "method": "ebe/slice",
        "params": { "textDocument": { "uri": store_uri }, "position": { "line": make_line, "character": param_column }, "direction": "both" }
    }));
    let slice_resp = recv_id(&mut reader, 6);
    assert_eq!(slice_resp["result"]["targetName"], "n");
    assert!(!slice_resp["result"]["focusRanges"].as_array().unwrap().is_empty());

    // Put a multibyte string before a use in an unsaved overlay. LSP's cursor is in UTF-16.
    let edited = store_text.replace(
        "    if n < 0 {",
        "    let _ = \"🧪\"; let amount = n;\n    if n < 0 {",
    );
    let (use_line, edited_line) = edited.lines().enumerate()
        .find(|(_, line)| line.contains("amount = n")).unwrap();
    let byte = edited_line.find("= n").unwrap() + 2;
    let column = edited_line[..byte].encode_utf16().count();
    send(&mut stdin, &json!({
        "jsonrpc": "2.0", "method": "textDocument/didChange",
        "params": { "textDocument": { "uri": store_uri, "version": 2 }, "contentChanges": [{ "text": edited }] }
    }));
    send(&mut stdin, &json!({
        "jsonrpc": "2.0", "id": 8, "method": "ebe/slice",
        "params": { "textDocument": { "uri": store_uri }, "position": { "line": use_line, "character": column }, "direction": "backward" }
    }));
    let overlay_slice = recv_id(&mut reader, 8);
    assert_eq!(overlay_slice["result"]["targetName"], "n");

    send(&mut stdin, &json!({"jsonrpc":"2.0","id":7,"method":"shutdown","params":null}));
    let _ = recv_id(&mut reader, 7);
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn audit_verdict_and_committed_sibling_dependency() {
    let project = Project::new("audit-verdict");
    let repository = project.root.parent().unwrap();
    let git = |args: &[&str]| {
        let output = Command::new("git").current_dir(repository).args(args).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    };
    let manifest = "[package]\nname = \"demo\"\n[dependencies]\nhelper = { path = \"../helper\" }\n";
    project.write("ebe.toml", manifest);
    project.write("../helper/ebe.toml", "[package]\nname = \"helper\"\n");
    project.write("../helper/src/lib.ebe", "pub fn number() -> i64 { 7 }\n");
    let source = "use helper;\npub struct Record { value: i64 }\npub const LIMIT: i64 = 10;\nfn main() { let count = helper::number(); println(\"{}\", count); }\n";
    project.write("src/main.ebe", source);
    git(&["init", "-q"]);
    git(&["add", "demo", "helper"]);
    git(&["-c", "user.name=Example", "-c", "user.email=user@example.invalid", "-c", "commit.gpgsign=false",
        "commit", "-qm", "Synthetic baseline"]);

    let args = ["inspect", "--scope", "deps", "diff", "HEAD", "--format", "json"];
    let mut children = Vec::new();
    for _ in 0..2 {
        children.push(project.command(&args).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap());
    }
    for child in children {
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let diff: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(diff["symbol_changes"], json!([]));
        assert!(matches!(diff["base_commit"].as_str().unwrap().len(), 40 | 64));
    }

    project.write("src/main.ebe", &source.replace("value: i64", "value: bool").replace("= 10", "= 20")
        .replace("count", "quantity"));
    let output = project.ebe(&args);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let diff: Value = serde_json::from_slice(&output.stdout).unwrap();
    let changes = diff["symbol_changes"].as_array().unwrap();
    assert_eq!(changes.len(), 2, "{changes:?}");
    assert!(changes.iter().any(|change| change["qualified"] == "Record" && change["change"] == "signature_changed"));
    assert!(changes.iter().any(|change| change["qualified"] == "LIMIT" && change["change"] == "behavior_changed"));

    {
        let viewer = InspectServer::start(&project);
        let commit = diff["base_commit"].as_str().unwrap();
        let (status, body) = viewer.get(&format!("/api/source?file=src/main.ebe&base_commit={commit}"));
        assert_eq!(status, 200, "{body}");
        let snapshot: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(snapshot["contents"], source);
    }

    project.write("src/main.ebe", "fn main() { missing_function(); }\n");
    let check = ["inspect", "check", "--format", "json"];
    let output = project.ebe(&check);
    assert_eq!(output.status.code(), Some(2));
    let verdict: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(verdict["status"], "incomplete");
    assert_eq!(verdict["ok"], false);
    assert!(!verdict["analysis"]["diagnostics"].as_array().unwrap().is_empty());

    project.write("ebe.toml", &format!("{manifest}\n[inspect.rules]\nno_package_cycle = true\n"));
    let output = project.ebe(&check);
    assert_eq!(output.status.code(), Some(2));
    let verdict: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(verdict["status"], "incomplete");
}

#[test]
fn recorded_test_processes_and_coverage_inputs() {
    let project = Project::new("audit-recordings");
    project.write("src/main.ebe", "fn measured() -> i32 { 3 }\nfn main() {}\n");
    project.write("src/main_test.ebe", r#"#[test]
fn first() {
    let region = core::trace_region("First");
    let frame = core::trace_frame("Test");
    let _ = measured();
    frame.finish();
    region.finish();
}

#[test]
fn second() {
    let region = core::trace_region("Second");
    core::trace_frame("Test").finish();
    core::trace_frame("Test").finish();
    region.finish();
}
"#);
    let output = project.ebe(&["test", "--trace", "-j", "2"]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let trace = project.root.join(".ebe/traces/tests.ebetrace");
    let outside = project.root.parent().unwrap();
    let output = Command::new(EBE).current_dir(outside).args(["inspect", "trace"])
        .arg(&trace).args(["--format", "json"]).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["processes"].as_array().unwrap().len(), 2, "{report}");
    assert_eq!(report["warnings"], json!([]));
    let segments = report["frame_segments"].as_array().unwrap();
    assert_eq!(segments.len(), 2);
    assert_eq!(segments[0]["streams"][0]["id"], segments[1]["streams"][0]["id"]);
    assert_eq!(segments[0]["streams"][0]["stats"]["frames"], 1);
    assert_eq!(segments[1]["streams"][0]["stats"]["frames"], 2);
    assert_eq!(report["regions"][1]["name"], "Second");
    let duration = |frame: &Value| frame["end_ns"].as_u64().unwrap() - frame["start_ns"].as_u64().unwrap();
    let frames = report["frames"].as_array().unwrap();
    assert_eq!(report["regions"][1]["streams"][0]["median_duration_ns"], (duration(&frames[1]) + duration(&frames[2])) / 2);
    let trace_path = trace.to_str().unwrap();
    let server = InspectServer::with_options(&project, &["--trace", trace_path]);
    let mut status = 202;
    let mut body = String::new();
    let region = report["regions"][1]["id"].as_u64().unwrap();
    let stream = segments[1]["streams"][0]["id"].as_u64().unwrap();
    let endpoint = format!("/api/trace/frames?segment=1&stream={stream}&region={region}&offset=1&limit=1");
    for _ in 0..50 {
        (status, body) = server.get(&endpoint);
        if status != 202 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(status, 200, "{body}");
    let page: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(page["total"], 2);
    assert_eq!(page["items"][0]["number"], 2);
    let (status, body) = server.get("/api/trace/regions?segment=1");
    assert_eq!(status, 200, "{body}");
    let page: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(page["items"][0]["name"], "Second");
    assert_eq!(server.get("/api/trace/regions?segment=1&start=20&end=10").0, 400);
    drop(server);

    let chrome = project.ebe(&["inspect", "trace", trace_path, "--format", "chrome-json"]);
    assert!(chrome.status.success());
    let chrome: Value = serde_json::from_slice(&chrome.stdout).unwrap();
    let events = chrome["traceEvents"].as_array().unwrap();
    assert_eq!(events.iter().filter(|e| e["cat"] == "frame" && e["args"]["allocations"] == 0).count(), 3);
    assert_eq!(events.iter().filter(|e| e["cat"] == "region").count(), 2);

    let perfetto = project.ebe(&["inspect", "trace", trace_path, "--format", "perfetto"]);
    assert!(perfetto.status.success());
    for name in [b"Frame 1".as_slice(), b"Second", b"peak_bytes"] {
        assert!(perfetto.stdout.windows(name.len()).any(|field| field == name));
    }
    // a text trace from an older ebe is refused; a binary one cut short loads up to the cut
    project.write(".ebe/traces/old.ebetrace", "E 1 1 1\nX 1 2 1\n");
    let old = project.ebe(&["inspect", "trace", ".ebe/traces/old.ebetrace", "--format", "json"]);
    assert!(!old.status.success());
    assert!(String::from_utf8_lossy(&old.stderr).contains("record it again"), "{}", String::from_utf8_lossy(&old.stderr));
    let bytes = std::fs::read(&trace).unwrap();
    std::fs::write(project.root.join(".ebe/traces/truncated.ebetrace"), &bytes[..bytes.len() - 3]).unwrap();
    std::fs::copy(project.root.join(".ebe/traces/tests.map.json"), project.root.join(".ebe/traces/truncated.map.json")).unwrap();
    let truncated = project.ebe(&["inspect", "trace", ".ebe/traces/truncated.ebetrace", "--format", "json"]);
    assert!(truncated.status.success(), "{}", String::from_utf8_lossy(&truncated.stderr));
    let partial: Value = serde_json::from_slice(&truncated.stdout).unwrap();
    assert_eq!(partial["recording"]["unfinished"], true, "{partial}");
    assert!(partial["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("did not finish")), "{partial}");
    let missing_map = project.ebe(&["inspect", "trace", ".ebe/traces/truncated.ebetrace", "--map", "missing.json"]);
    assert!(!missing_map.status.success());

    let output = project.ebe(&["test", "--coverage"]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(project.root.join(".ebe/coverage/counted/coverage-map.json").is_file());
    assert!(project.root.join(".ebe/coverage/lcov.info").is_file());
    let load_coverage = |path| {
        let server = InspectServer::with_options(&project, &["--coverage", path]);
        let (status, body) = server.get("/api/coverage?scope=project");
        assert_eq!(status, 200, "{body}");
        serde_json::from_str::<Value>(&body).unwrap()
    };
    let lcov = load_coverage(".ebe/coverage/lcov.info");
    assert!(lcov["covered_lines"].as_u64().unwrap() > 0);
    assert_eq!(lcov, load_coverage(".ebe/coverage/counted"));
}
