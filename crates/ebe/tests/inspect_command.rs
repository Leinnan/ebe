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
        cmd.args(args).current_dir(&self.root).env("EBE_DAEMON_IDLE_SECS", "600");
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
        let _ = Command::new(EBE).args(["daemon", "stop"]).current_dir(&self.root).output();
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
    assert!(
        summary.contains("wrote trace .ebe/traces/demo.ebetrace (")
            && summary.contains(" events in "),
        "{summary}"
    );
    assert!(!summary.contains("did not finish") && !summary.contains("limit"), "{summary}");
    let trace_path = project.root.join(".ebe/traces/demo.ebetrace");
    assert!(std::fs::read(&trace_path).unwrap().starts_with(b"EBETRACE"), "not a binary trace");
    let report = |args: &[&str]| -> Value {
        let out =
            project.ebe(&[&["inspect", "trace", trace_path.to_str().unwrap()], args].concat());
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let names = |report: &Value| -> Vec<String> {
        report["functions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap().to_string())
            .collect()
    };
    let full = report(&["--format", "json"]);
    assert!(names(&full).iter().any(|n| n == "run_once"), "{full}");
    assert_eq!(full["recording"]["capped"], false);

    let chrome = report(&["--format", "chrome-json"]);
    assert!(!chrome["traceEvents"].as_array().unwrap().is_empty());
    let pftrace = project.root.join("demo.pftrace");
    let perf = project.ebe(&[
        "inspect",
        "trace",
        trace_path.to_str().unwrap(),
        "--format",
        "perfetto",
        "-o",
        pftrace.to_str().unwrap(),
    ]);
    assert!(perf.status.success(), "{}", String::from_utf8_lossy(&perf.stderr));
    // a protobuf `Trace`: a sequence of field 1 (`packet`), length-delimited
    let bytes = std::fs::read(&pftrace).unwrap();
    assert_eq!(bytes.first(), Some(&0x0a), "not a Perfetto protobuf trace");

    let run = project.ebe(&["run", "--trace", "--trace-exclude", "run_*", "--trace-limit", "64K"]);
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    let excluded = report(&["--format", "json"]);
    assert!(!names(&excluded).iter().any(|n| n == "run_once"), "{excluded}");
    assert!(names(&excluded).iter().any(|n| n == "main"), "{excluded}");
    let map: Value = serde_json::from_slice(
        &std::fs::read(project.root.join(".ebe/traces/demo.map.json")).unwrap(),
    )
    .unwrap();
    assert!(
        map["excluded"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f.as_str().is_some_and(|f| f.contains("run_once"))),
        "{map}"
    );
    let bad = project.ebe(&["run", "--trace", "--trace-limit", "lots"]);
    assert!(!bad.status.success());
    assert!(
        String::from_utf8_lossy(&bad.stderr).contains("not a size"),
        "{}",
        String::from_utf8_lossy(&bad.stderr)
    );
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
    assert_eq!(lines[1]["result"]["tools"].as_array().unwrap().len(), 11);
    assert!(lines[2]["result"]["content"][0]["text"].as_str().unwrap().contains("make_entry"));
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

fn apply(f: |i64| -> i64, x: i64) -> i64 {
    f(x)
}

fn main() {
    let c = Circle { r: 1 };
    let s = Square { side: 2 };
    let a = static_area(&c) + static_area(&s) + dyn_area(&s);
    println("{}", apply(|x| x + 1, a));
}
"#;

#[test]
fn queries_follow_trait_dispatch_and_say_what_they_could_not_follow() {
    let project = Project::new("dispatch");
    project.write("src/main.ebe", SHAPES);
    let text = |out: &Output| {
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
    };

    // a path through a call for a type parameter or a `dyn` value
    let path = project.ebe(&["inspect", "path", "main", "square_area"]);
    let out = text(&path);
    assert_eq!(path.status.code(), Some(0), "{out}");
    assert!(
        out.contains("root::static_area -> root::Shape::area -> root::Square::Shape::area -> root::square_area")
            || out.contains("root::dyn_area -> root::Shape::area -> root::Square::Shape::area -> root::square_area"),
        "{out}"
    );
    assert!(out.contains("through trait dispatch: `root::Square::Shape::area` is one of the impls of `root::Shape::area`"), "{out}");

    // no path, and none can exist
    let none = project.ebe(&["inspect", "path", "circle_area", "square_area"]);
    assert_eq!(none.status.code(), Some(1), "{}", text(&none));
    assert_eq!(
        String::from_utf8_lossy(&none.stdout),
        "no call path found from `circle_area` to `square_area`\n"
    );
    // no path found, but `apply` calls a closure
    let unknown = project.ebe(&["inspect", "path", "apply", "square_area"]);
    let out = text(&unknown);
    assert_eq!(unknown.status.code(), Some(2), "{out}");
    assert!(out.contains("1 indirect call site(s)") && out.contains("a path may exist"), "{out}");

    let callers = project.ebe(&["inspect", "callers", "square_area", "--depth", "9"]);
    let out = text(&callers);
    assert!(callers.status.success(), "{out}");
    let line = |name: &str| {
        out.lines()
            .find(|l| l.split_whitespace().nth(2) == Some(name))
            .unwrap_or_else(|| panic!("no `{name}` in:\n{out}"))
            .to_string()
    };
    assert!(
        line("Square::Shape::area").contains("hop 1")
            && line("Square::Shape::area").ends_with("(Direct)"),
        "{out}"
    );
    assert!(
        line("static_area").contains("hop 2") && line("static_area").ends_with("(TraitDispatch)"),
        "{out}"
    );
    assert!(
        line("dyn_area").contains("hop 2") && line("dyn_area").ends_with("(DynDispatch)"),
        "{out}"
    );
    assert!(
        line("main").contains("hop 3")
            && line("main").ends_with("(Direct, through trait dispatch)"),
        "{out}"
    );
    assert!(out.contains("may be incomplete: 1 indirect call site"), "{out}");

    let json =
        project.ebe(&["inspect", "callers", "square_area", "--depth", "9", "--format", "json"]);
    let json: Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!((&json["complete"], &json["indirect_sites"]), (&json!(false), &json!(1)), "{json}");
    let main = json["callers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["symbol_id"] == "root::main")
        .unwrap();
    assert_eq!((&main["depth"], &main["via_dispatch"]), (&json!(3), &json!(true)), "{json}");

    let callees =
        project.ebe(&["inspect", "callees", "static_area", "--depth", "2", "--format", "json"]);
    let json: Value = serde_json::from_slice(&callees.stdout).unwrap();
    let ids: Vec<&str> = json["callees"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["symbol_id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "root::Circle::Shape::area",
            "root::Shape::area",
            "root::Square::Shape::area",
            "root::circle_area",
            "root::square_area"
        ]
    );
    assert_eq!(json["complete"], true, "{json}");

    // the methods of the two impls and the trait's own share a name
    let ambiguous = project.ebe(&["inspect", "callers", "area"]);
    let out = text(&ambiguous);
    assert!(!ambiguous.status.success(), "{out}");
    assert!(
        out.contains("ambiguous symbol `area`; candidates: root::Circle::Shape::area, root::Shape::area, root::Square::Shape::area"),
        "{out}"
    );
    let exact = project.ebe(&["inspect", "callers", "Square::Shape::area"]);
    assert!(exact.status.success(), "{}", text(&exact));

    let dot = project.ebe(&["inspect", "graph", "--format", "dot", "--level", "calls"]);
    let out = text(&dot);
    assert!(out.contains("\"root::Shape::area\" -> \"root::Square::Shape::area\""), "{out}");
    assert!(out.contains("\"root::dyn_area\" -> \"root::Shape::area\""), "{out}");

    // the MCP server gives the same answers
    let mut mcp = project
        .command(&["inspect", "mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = mcp.stdin.take().unwrap();
        let call = |id: u32, name: &str, arguments: Value| json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":arguments}});
        writeln!(stdin, "{}", call(1, "inspect_path", json!({"from":"main","to":"square_area"})))
            .unwrap();
        writeln!(stdin, "{}", call(2, "inspect_path", json!({"from":"apply","to":"square_area"})))
            .unwrap();
        writeln!(
            stdin,
            "{}",
            call(3, "inspect_path", json!({"from":"circle_area","to":"square_area"}))
        )
        .unwrap();
        writeln!(
            stdin,
            "{}",
            call(4, "inspect_callers", json!({"symbol":"square_area","depth":9}))
        )
        .unwrap();
    }
    let mcp_out = mcp.wait_with_output().unwrap();
    assert!(mcp_out.status.success(), "{}", String::from_utf8_lossy(&mcp_out.stderr));
    let answers: Vec<Value> = String::from_utf8_lossy(&mcp_out.stdout)
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .map(|reply| {
            serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
        })
        .collect();
    assert_eq!(answers.len(), 4);
    assert_eq!(
        (&answers[0]["status"], &answers[0]["via_dispatch"]),
        (&json!("found"), &json!(true)),
        "{}",
        answers[0]
    );
    assert_eq!(answers[0]["path"].as_array().unwrap().len(), 5, "{}", answers[0]);
    assert_eq!(
        (&answers[1]["status"], &answers[1]["path"], &answers[1]["indirect_sites"]),
        (&json!("unknown"), &Value::Null, &json!(1))
    );
    assert_eq!((&answers[2]["status"], &answers[2]["path"]), (&json!("none"), &Value::Null));
    assert_eq!(answers[3]["complete"], false, "{}", answers[3]);
    assert!(
        answers[3]["callers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["symbol_id"] == "root::static_area")
    );
}

#[test]
fn diff_after_a_new_impl_lists_only_what_was_added() {
    let project = Project::new("impl-diff");
    project.write("src/main.ebe", SHAPES);
    let git = |args: &[&str]| {
        let output = Command::new("git").current_dir(&project.root).args(args).output().unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["add", "src", "ebe.toml"]);
    git(&[
        "-c",
        "user.name=Example",
        "-c",
        "user.email=user@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-q",
        "-m",
        "base",
    ]);

    // a new impl in front of the two that are there
    let tri = "struct Tri {\n    b: i64,\n}\n\nimpl Shape for Tri {\n    fn area(&self) -> i64 {\n        self.b\n    }\n}\n\n";
    project.write(
        "src/main.ebe",
        &SHAPES.replacen("struct Circle {", &format!("{tri}struct Circle {{"), 1),
    );
    let diff = project.ebe(&["inspect", "diff", "HEAD", "--format", "json"]);
    assert!(diff.status.success(), "{}", String::from_utf8_lossy(&diff.stderr));
    let diff: Value = serde_json::from_slice(&diff.stdout).unwrap();
    let changes: Vec<(&str, &str)> = diff["symbol_changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["change"] != "cosmetic_only")
        .map(|c| (c["id"].as_str().unwrap(), c["change"].as_str().unwrap()))
        .collect();
    assert_eq!(changes, [("root::Tri", "added"), ("root::Tri::Shape::area", "added")], "{diff}");
    // the callers of the trait's method may now run the new impl
    let radius: Vec<&str> = diff["blast_radius"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["symbol_id"].as_str().unwrap())
        .collect();
    assert_eq!(radius, ["root::dyn_area", "root::static_area", "root::main"], "{diff}");
}

#[test]
fn layout_command_and_mcp_tool() {
    let project = Project::new("layout");
    project.write(
        "src/main.ebe",
        r#"struct Sample { flag: bool, next: *u8, small: u8 }

enum Event { Quit, Key(u8), At(f64) }

struct Pair<A, B> { first: A, second: B }

fn main() {
    let pair = Pair { first: 1u8, second: Event::Quit };
    println("{}", pair.first);
}
"#,
    );
    let run = |args: &[&str]| {
        let out = project.ebe(args);
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).to_string(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        )
    };
    // one type, as text and as JSON
    let (ok, text, err) = run(&["inspect", "layout", "Sample"]);
    assert!(ok, "{err}");
    assert_eq!(
        text,
        "struct Sample  root::Sample  (src/main.ebe:1)
  offset    size  align  field
       0       1      1  flag: bool
       1       7         (padding)
       8       8      8  next: *u8
      16       1      1  small: u8
      17       7         (padding)
size 24, align 8, padding 14 (58%)
reorder to 16 bytes: next, flag, small
with 4-byte pointers: size 12, align 4
"
    );
    let (ok, text, err) = run(&["inspect", "layout", "Sample", "--format", "json"]);
    assert!(ok, "{err}");
    let sample: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(sample[0]["size"], 24);
    assert_eq!(
        sample[0]["fields"][1],
        json!({"name": "next", "ty": "*u8", "offset": 8, "size": 8, "align": 8})
    );
    assert_eq!(sample[0]["padding"]["avoidable"], 8);
    assert_eq!(sample[0]["best_order"], json!({"fields": ["next", "flag", "small"], "size": 16}));
    assert_eq!(sample[0]["other_pointer"], json!({"pointer_bytes": 4, "size": 12, "align": 4}));
    // a written type, and the type of what is at a place
    let (_, text, err) = run(&["inspect", "layout", "Pair<u8, Event>"]);
    assert!(
        text.starts_with("struct Pair<u8, Event>  root::Pair  (src/main.ebe:5)\n"),
        "{text}{err}"
    );
    assert!(text.contains("       8      16      8  second: Event\n"), "{text}");
    let (_, text, err) =
        run(&["inspect", "layout", "--file", "src/main.ebe", "--line", "8", "--column", "9"]);
    assert!(text.starts_with("struct Pair<u8, Event>"), "{text}{err}");
    // every type of the project
    let (_, text, err) = run(&["inspect", "layout", "--all", "--sort", "avoidable"]);
    assert_eq!(
        text,
        "    size  align  padding  avoidable  type
      24      8       14          8  root::Sample
      16      8        4          0  root::Event
       ?      ?        ?          ?  root::Pair  (layout depends on A, B)
",
        "{err}"
    );
    let (ok, _, err) = run(&["inspect", "layout"]);
    assert!(!ok && err.contains("give a type"), "{err}");
    let (ok, _, err) = run(&["inspect", "layout", "Sampel"]);
    assert!(!ok && err.contains("cannot find type `Sampel`"), "{err}");

    // the same through `ebe inspect mcp`
    let mut mcp = project
        .command(&["inspect", "mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = mcp.stdin.take().unwrap();
        let call = |id: u32, arguments: Value| json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"inspect_layout","arguments":arguments}});
        writeln!(stdin, "{}", call(1, json!({"type": "Sample"}))).unwrap();
        writeln!(stdin, "{}", call(2, json!({"sort": "avoidable", "limit": 1}))).unwrap();
        writeln!(stdin, "{}", call(3, json!({"file": "src/main.ebe", "line": 8, "column": 9})))
            .unwrap();
    }
    let out = mcp.wait_with_output().unwrap();
    let replies: Vec<Value> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let payload = |reply: &Value| -> Value {
        assert_eq!(reply["result"]["isError"], false, "{reply}");
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    assert_eq!(payload(&replies[0]), sample);
    assert_eq!(
        payload(&replies[1]),
        json!({"sorted_by": "avoidable", "types": [{
            "type": "root::Sample", "kind": "struct", "summary": "size 24, align 8, padding 14 (58%)",
            "size": 24, "align": 8, "padding": 14, "avoidable": 8, "file": "src/main.ebe", "line": 1,
        }]})
    );
    assert_eq!(payload(&replies[2])[0]["name"], "Pair<u8, Event>");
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
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: {}\r\n{headers}Connection: close\r\n\r\n",
            self.address
        )
        .unwrap();
        let mut buf = String::new();
        stream.read_to_string(&mut buf).unwrap();
        let (head, body) = buf.split_once("\r\n\r\n").unwrap_or((&buf, ""));
        let status: u16 = head
            .lines()
            .next()
            .unwrap_or("")
            .split_whitespace()
            .nth(1)
            .unwrap_or("0")
            .parse()
            .unwrap_or(0);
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
        symlink("../other/outside.ebetrace", project.root.join(".ebe/traces/link.ebetrace"))
            .unwrap();
        symlink("../other", project.root.join(".ebe/traces/linked-dir")).unwrap();
    }
    let files = catalog();
    assert_eq!(
        files["files"],
        json!(["archive/second & third.ebetrace", "broken.ebetrace", "first.ebetrace"])
    );
    assert_eq!(files["active"], Value::Null);

    let post = |file: &str, headers| {
        server.request("POST", &format!("/api/trace/load?file={file}"), headers)
    };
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
    assert!(
        children.iter().any(|a| a["kind"] == "match_arm" && a["pattern"] == "Ok(v)"),
        "{outline_body}"
    );
    assert_eq!(server.get("/api/calls?symbol=no_such_fn").0, 400);

    let (status, src_body) = server.get("/api/source?file=src/main.ebe");
    assert_eq!(status, 200);
    let s: Value = serde_json::from_str(&src_body).unwrap();
    assert!(s["contents"].as_str().unwrap().contains("run_once"));
}

#[test]
fn inspect_serve_semantic_diff_runs_in_the_background_and_reuses_the_base() {
    let project = Project::new("serve-diff");
    populate_sample(&project);
    let git = |args: &[&str]| {
        let output = Command::new("git").current_dir(&project.root).args(args).output().unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["add", "src", "ebe.toml"]);
    git(&[
        "-c",
        "user.name=Example",
        "-c",
        "user.email=user@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-q",
        "-m",
        "base",
    ]);

    let server = InspectServer::start(&project);
    let post = |base: &str, headers: &str| {
        server.request("POST", &format!("/api/diff?base={base}&scope=project"), headers)
    };
    assert_eq!(post("HEAD", "").0, 403);
    assert_eq!(server.get("/api/diff/status").0, 404);

    let start = |base: &str| -> u64 {
        let (status, body) = post(base, "X-Ebe-Inspect: 1\r\n");
        assert_eq!(status, 202, "{body}");
        let job: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(job["base_ref"], base);
        assert_eq!(job["scope"], "project");
        job["generation"].as_u64().unwrap()
    };
    let ready = |generation: u64| -> (u16, String) {
        let endpoint = format!("/api/diff/status?generation={generation}");
        let until = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            let result = server.get(&endpoint);
            if result.0 != 202 {
                return result;
            }
            let status: Value = serde_json::from_str(&result.1).unwrap();
            assert_eq!(status["loading"], true, "{status}");
            assert!(status["stage"].as_str().is_some_and(|stage| !stage.is_empty()), "{status}");
            assert!(std::time::Instant::now() < until, "diff stayed in loading state");
            std::thread::sleep(Duration::from_millis(10));
        }
    };

    let (status, body) = ready(start("HEAD"));
    assert_eq!(status, 200, "{body}");
    let diff: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(diff["base_ref"], "HEAD");
    let commit = diff["base_commit"].as_str().unwrap().to_string();
    assert!(matches!(commit.len(), 40 | 64));

    let (status, body) = ready(start("no-such-ref"));
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("cannot resolve the base ref `no-such-ref`"), "{body}");

    let older = start("HEAD");
    let newer = start("HEAD");
    assert_eq!(server.get(&format!("/api/diff/status?generation={older}")).0, 409);
    let (status, body) = ready(newer);
    assert_eq!(status, 200, "{body}");

    // The synchronous endpoint still answers direct callers with the same result.
    let (status, body) = server.get("/api/diff?base=HEAD&scope=project");
    assert_eq!(status, 200, "{body}");
    let direct: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(direct["base_ref"], "HEAD");
    let (status, body) = server.get("/api/diff?base=no-such-ref&scope=project");
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("cannot resolve"), "{body}");

    project.write("src/main.ebe", "fn main() { missing_function(); }\n");
    let (status, body) = ready(start("HEAD"));
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("incomplete"), "{body}");

    // Once the base graph is cached, a later working-tree revision no longer reads the
    // extracted snapshot. Corruption there proves the cache served the new diff.
    let snapshot = project.root.join(".ebe/inspect-base-v2").join(&commit);
    assert!(snapshot.is_dir(), "the first diff extracted the base snapshot");
    project
        .write("src/main.ebe", "fn main() { println(\"ok\"); }\n// edited in the working tree\n");
    project.write(
        &format!(".ebe/inspect-base-v2/{commit}/src/main.ebe"),
        "fn main() { missing_function(); }\n",
    );
    let (status, body) = ready(start("HEAD"));
    assert_eq!(status, 200, "{body}");
    let cached: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(cached["base_commit"], commit);
}

#[test]
fn lsp_call_hierarchy_type_hierarchy_and_ebe_slice() {
    let project = Project::new("lsp");
    populate_sample(&project);

    let mut child =
        project.command(&["lsp"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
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
    send(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "rootUri": root_uri, "capabilities": {} }
        }),
    );
    let init = recv_id(&mut reader, 1);
    assert_eq!(init["result"]["capabilities"]["callHierarchyProvider"], true);

    send(&mut stdin, &json!({"jsonrpc":"2.0","method":"initialized","params":{}}));

    let store_path = project.root.join("src/store/store.ebe");
    let store_text = std::fs::read_to_string(&store_path).unwrap();
    let store_uri = format!("file://{}", store_path.display());
    send(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0", "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": store_uri, "languageId": "ebe", "version": 1, "text": store_text } }
        }),
    );

    // Call hierarchy on `helper` (line 14, col 4 -> 0-based line 14)
    let helper_line = store_text.lines().position(|l| l.contains("fn helper")).unwrap() as u32;
    send(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0", "id": 2, "method": "textDocument/prepareCallHierarchy",
            "params": { "textDocument": { "uri": store_uri }, "position": { "line": helper_line, "character": 4 } }
        }),
    );
    let prep = recv_id(&mut reader, 2);
    let item = prep["result"].as_array().unwrap()[0].clone();
    assert!(item["name"].as_str().unwrap().contains("helper"));

    send(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0", "id": 3, "method": "callHierarchy/incomingCalls",
            "params": { "item": item }
        }),
    );
    let incoming = recv_id(&mut reader, 3);
    let callers = incoming["result"].as_array().unwrap();
    assert!(callers.iter().any(|c| c["from"]["name"].as_str().unwrap().contains("make_entry")));

    // Type hierarchy on `Entry`
    let entry_line =
        store_text.lines().position(|l| l.contains("pub struct Entry")).unwrap() as u32;
    send(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0", "id": 4, "method": "textDocument/prepareTypeHierarchy",
            "params": { "textDocument": { "uri": store_uri }, "position": { "line": entry_line, "character": 12 } }
        }),
    );
    let tprep = recv_id(&mut reader, 4);
    let titem = tprep["result"].as_array().unwrap()[0].clone();
    assert!(titem["name"].as_str().unwrap().contains("Entry"));

    send(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0", "id": 5, "method": "typeHierarchy/supertypes",
            "params": { "item": titem }
        }),
    );
    let supers = recv_id(&mut reader, 5);
    assert!(
        supers["result"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"].as_str().unwrap().contains("Measurable"))
    );

    // Custom `ebe/slice` on `n` in `make_entry`
    let (make_line, signature) = store_text
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("pub fn make_entry"))
        .unwrap();
    let param_column = signature.find("(n:").unwrap() + 1;
    send(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0", "id": 6, "method": "ebe/slice",
            "params": { "textDocument": { "uri": store_uri }, "position": { "line": make_line, "character": param_column }, "direction": "both" }
        }),
    );
    let slice_resp = recv_id(&mut reader, 6);
    assert_eq!(slice_resp["result"]["targetName"], "n");
    assert!(!slice_resp["result"]["focusRanges"].as_array().unwrap().is_empty());

    // Put a multibyte string before a use in an unsaved overlay. LSP's cursor is in UTF-16.
    let edited =
        store_text.replace("    if n < 0 {", "    let _ = \"🧪\"; let amount = n;\n    if n < 0 {");
    let (use_line, edited_line) =
        edited.lines().enumerate().find(|(_, line)| line.contains("amount = n")).unwrap();
    let byte = edited_line.find("= n").unwrap() + 2;
    let column = edited_line[..byte].encode_utf16().count();
    send(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0", "method": "textDocument/didChange",
            "params": { "textDocument": { "uri": store_uri, "version": 2 }, "contentChanges": [{ "text": edited }] }
        }),
    );
    send(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0", "id": 8, "method": "ebe/slice",
            "params": { "textDocument": { "uri": store_uri }, "position": { "line": use_line, "character": column }, "direction": "backward" }
        }),
    );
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
    let manifest =
        "[package]\nname = \"demo\"\n[dependencies]\nhelper = { path = \"../helper\" }\n";
    project.write("ebe.toml", manifest);
    project.write("../helper/ebe.toml", "[package]\nname = \"helper\"\n");
    project.write("../helper/src/lib.ebe", "pub fn number() -> i64 { 7 }\n");
    let source = "use helper;\npub struct Record { value: i64 }\npub const LIMIT: i64 = 10;\nfn main() { let count = helper::number(); println(\"{}\", count); }\n";
    project.write("src/main.ebe", source);
    git(&["init", "-q"]);
    git(&["add", "demo", "helper"]);
    git(&[
        "-c",
        "user.name=Example",
        "-c",
        "user.email=user@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-qm",
        "Synthetic baseline",
    ]);

    let args = ["inspect", "--scope", "deps", "diff", "HEAD", "--format", "json"];
    let mut children = Vec::new();
    for _ in 0..2 {
        children.push(
            project.command(&args).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap(),
        );
    }
    for child in children {
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let diff: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(diff["symbol_changes"], json!([]));
        assert!(matches!(diff["base_commit"].as_str().unwrap().len(), 40 | 64));
    }

    project.write(
        "src/main.ebe",
        &source
            .replace("value: i64", "value: bool")
            .replace("= 10", "= 20")
            .replace("count", "quantity"),
    );
    let output = project.ebe(&args);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let diff: Value = serde_json::from_slice(&output.stdout).unwrap();
    let changes = diff["symbol_changes"].as_array().unwrap();
    assert_eq!(changes.len(), 2, "{changes:?}");
    assert!(
        changes.iter().any(
            |change| change["qualified"] == "Record" && change["change"] == "signature_changed"
        )
    );
    assert!(
        changes
            .iter()
            .any(|change| change["qualified"] == "LIMIT" && change["change"] == "behavior_changed")
    );
    // each side of a change says which lines of which file hold the symbol, for a viewer
    // that puts the base's text beside the working tree's
    let record = changes.iter().find(|change| change["qualified"] == "Record").unwrap();
    let range = json!({ "file": "src/main.ebe", "start_line": 2, "end_line": 2 });
    assert_eq!(record["base"], range);
    assert_eq!(record["head"], range);

    {
        let viewer = InspectServer::start(&project);
        let commit = diff["base_commit"].as_str().unwrap();
        let (status, body) =
            viewer.get(&format!("/api/source?file=src/main.ebe&base_commit={commit}"));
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
    project.write(
        "src/main_test.ebe",
        r#"#[test]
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
"#,
    );
    let output = project.ebe(&["test", "--trace", "-j", "2"]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let trace = project.root.join(".ebe/traces/tests.ebetrace");
    let outside = project.root.parent().unwrap();
    let output = Command::new(EBE)
        .current_dir(outside)
        .args(["inspect", "trace"])
        .arg(&trace)
        .args(["--format", "json"])
        .output()
        .unwrap();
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
    let duration =
        |frame: &Value| frame["end_ns"].as_u64().unwrap() - frame["start_ns"].as_u64().unwrap();
    let frames = report["frames"].as_array().unwrap();
    assert_eq!(
        report["regions"][1]["streams"][0]["median_duration_ns"],
        (duration(&frames[1]) + duration(&frames[2])) / 2
    );
    let trace_path = trace.to_str().unwrap();
    let server = InspectServer::with_options(&project, &["--trace", trace_path]);
    let mut status = 202;
    let mut body = String::new();
    let region = report["regions"][1]["id"].as_u64().unwrap();
    let stream = segments[1]["streams"][0]["id"].as_u64().unwrap();
    let endpoint =
        format!("/api/trace/frames?segment=1&stream={stream}&region={region}&offset=1&limit=1");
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
    assert_eq!(
        events.iter().filter(|e| e["cat"] == "frame" && e["args"]["allocations"] == 0).count(),
        3
    );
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
    assert!(
        String::from_utf8_lossy(&old.stderr).contains("record it again"),
        "{}",
        String::from_utf8_lossy(&old.stderr)
    );
    let bytes = std::fs::read(&trace).unwrap();
    std::fs::write(project.root.join(".ebe/traces/truncated.ebetrace"), &bytes[..bytes.len() - 3])
        .unwrap();
    std::fs::copy(
        project.root.join(".ebe/traces/tests.map.json"),
        project.root.join(".ebe/traces/truncated.map.json"),
    )
    .unwrap();
    let truncated =
        project.ebe(&["inspect", "trace", ".ebe/traces/truncated.ebetrace", "--format", "json"]);
    assert!(truncated.status.success(), "{}", String::from_utf8_lossy(&truncated.stderr));
    let partial: Value = serde_json::from_slice(&truncated.stdout).unwrap();
    assert_eq!(partial["recording"]["unfinished"], true, "{partial}");
    assert!(
        partial["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("did not finish")),
        "{partial}"
    );
    let missing_map = project.ebe(&[
        "inspect",
        "trace",
        ".ebe/traces/truncated.ebetrace",
        "--map",
        "missing.json",
    ]);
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

fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

const ONE_ERROR: &str = r#"fn leaf() -> i64 {
    1
}

fn a() -> i64 {
    leaf()
}

fn b() -> i64 {
    let x: i64 = "not a number";
    leaf() + x
}

fn main() {
    println("{}", a() + b());
}
"#;

/// A function with a compile error has no calls in the graph. Every answer made from such
/// a graph says so and where the error is, and the command ends with 2.
#[test]
fn answers_made_from_code_with_errors_say_so_and_exit_with_2() {
    let project = Project::new("with-errors");
    project.write("src/main.ebe", ONE_ERROR);
    let warning = "warning: analysis incomplete: 1 error at src/main.ebe:10: mismatched types";

    for (args, status, shown) in [
        (&["callers", "leaf"][..], 2, "hop 1  a "),
        (&["callees", "b"], 2, "(none)"),
        // a path that was found is there whatever else is missing
        (&["path", "main", "leaf"], 0, "root::main -> root::a -> root::leaf"),
        (&["path", "b", "leaf"], 2, "the code has errors"),
        (&["hotspots"], 2, "Hotspots in demo"),
        (&["graph"], 2, "flowchart"),
        (&["graph", "--format", "json"], 2, "\"call_edges\""),
        (&["errors"], 2, "No Result/Option error flows"),
    ] {
        let out = project.ebe(&[&["inspect"], args].concat());
        let (stdout, stderr) = (text_of(&out.stdout), text_of(&out.stderr));
        assert_eq!(out.status.code(), Some(status), "{args:?}: {stdout}{stderr}");
        assert!(stderr.contains(warning), "{args:?}: {stderr}");
        assert!(stdout.contains(shown), "{args:?}: {stdout}");
        assert!(
            !stdout.contains("analysis incomplete"),
            "the warning is not part of the answer: {stdout}"
        );
    }

    let out = project.ebe(&["inspect", "callers", "leaf", "--format", "json"]);
    assert_eq!(out.status.code(), Some(2));
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        (&json["complete"], &json["analysis"]["complete"]),
        (&json!(false), &json!(false)),
        "{json}"
    );
    assert_eq!(
        json["analysis"]["diagnostics"][0],
        json!({"file": "src/main.ebe", "line": 10, "message": "mismatched types: expected `i64`, found `str`"})
    );
    let out = project.ebe(&["inspect", "hotspots", "--format", "json"]);
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        (out.status.code(), &json["analysis"]["complete"]),
        (Some(2), &json!(false)),
        "{json}"
    );

    // the MCP tools carry the same
    let replies = mcp_replies(&project, &[
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"inspect_callees","arguments":{"symbol":"b"}}}).to_string(),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"inspect_path","arguments":{"from":"b","to":"leaf"}}}).to_string(),
    ]);
    let callees: Value =
        serde_json::from_str(replies[0]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        (&callees["complete"], &callees["analysis"]["errors"]),
        (&json!(false), &json!(1)),
        "{callees}"
    );
    let path: Value =
        serde_json::from_str(replies[1]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        (&path["status"], &path["analysis"]["complete"]),
        (&json!("unknown"), &json!(false)),
        "{path}"
    );

    // with the error gone the same commands end with 0 and warn of nothing
    project.write("src/main.ebe", &ONE_ERROR.replace("\"not a number\"", "2"));
    let out = project.ebe(&["inspect", "callees", "b"]);
    assert_eq!(
        (out.status.code(), text_of(&out.stderr).as_str()),
        (Some(0), ""),
        "{}",
        text_of(&out.stdout)
    );
    assert!(text_of(&out.stdout).contains("hop 1  leaf"), "{}", text_of(&out.stdout));
}

/// What `ebe inspect mcp` answers to the lines given, one reply a line.
fn mcp_replies(project: &Project, lines: &[String]) -> Vec<Value> {
    let mut mcp = project
        .command(&["inspect", "mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = mcp.stdin.take().unwrap();
        for line in lines {
            writeln!(stdin, "{line}").unwrap();
        }
    }
    let out = mcp.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", text_of(&out.stderr));
    text_of(&out.stdout).lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

const DROPS: &str = r#"struct Guard {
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

fn uses_guard() {
    let g = Guard { id: 1 };
    println("holding {}", g.id);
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

fn guards(n: i64) -> i64 {
    if n == 1 { return 10; }
    if n == 2 { return 20; }
    if n == 3 { return 30; }
    0
}

fn slice_me(a: i64, b: i64, c: i64) -> i64 {
    let x = a + 1;
    let y = b * 2;
    let z = c - 3;
    let mut w = x;
    if y > 10 {
        w = w + z;
    }
    let unrelated = b + c;
    println("{}", unrelated);
    w
}

fn main() {
    uses_guard();
    println("{}", apply_ptr(double, 2) + LIMIT + guards(2) + slice_me(1, 2, 3));
}
"#;

#[test]
fn destructors_function_values_and_statics_are_reached_from_main() {
    let project = Project::new("reached");
    project.write("src/main.ebe", DROPS);
    let inspect = |args: &[&str]| {
        let out = project.ebe(&[&["inspect"], args].concat());
        (out.status.code(), text_of(&out.stdout), text_of(&out.stderr))
    };

    // the three ways a function runs without a call of it being written
    for target in ["drop_hook", "double", "init_limit"] {
        let (status, stdout, stderr) = inspect(&["path", "main", target]);
        assert_eq!(status, Some(0), "main -> {target}: {stdout}{stderr}");
        assert!(stdout.starts_with("root::main -> "), "{stdout}");
    }
    let (_, stdout, _) = inspect(&["path", "main", "drop_hook"]);
    assert!(
        stdout.starts_with(
            "root::main -> root::uses_guard -> root::Guard::Drop::drop -> root::drop_hook\n"
        ),
        "{stdout}"
    );
    let (_, stdout, _) = inspect(&["path", "main", "init_limit"]);
    assert!(stdout.starts_with("root::main -> root::LIMIT -> root::init_limit\n"), "{stdout}");

    let (status, stdout, _) = inspect(&["callers", "drop_hook", "--depth", "9"]);
    assert_eq!(status, Some(0));
    assert!(
        stdout.contains("uses_guard")
            && stdout.contains("(ImplicitDrop: its destructor runs when a value is dropped there)"),
        "{stdout}"
    );
    assert!(stdout.contains("hop 3  main"), "{stdout}");
    let (_, stdout, _) = inspect(&["callers", "double"]);
    assert!(
        stdout.contains("hop 1  main")
            && stdout.contains("(FnValue: used as a value there, not called)"),
        "{stdout}"
    );
    let (_, stdout, _) = inspect(&["callers", "init_limit"]);
    assert!(
        stdout.contains("hop 1  LIMIT")
            && stdout.contains("hop 2  main")
            && stdout.contains("(StaticUse"),
        "{stdout}"
    );
    let out = project.ebe(&["inspect", "callees", "uses_guard", "--format", "json"]);
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    let drop = json["callees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["symbol_id"] == "root::Guard::Drop::drop")
        .expect("the destructor");
    assert_eq!((&drop["kind"], &drop["depth"]), (&json!("implicit_drop"), &json!(1)), "{json}");

    // no function that runs has a fan-in of 0, and three early returns count as three decisions
    let out = project.ebe(&["inspect", "hotspots", "--format", "json", "--limit", "100"]);
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    let row = |name: &str| {
        json["hotspots"]
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["qualified"] == name)
            .unwrap_or_else(|| panic!("no {name}: {json}"))
            .clone()
    };
    for name in ["drop_hook", "double", "init_limit", "Guard::Drop::drop"] {
        assert!(row(name)["fan_in"].as_u64().unwrap() >= 1, "{name}: {json}");
    }
    assert_eq!((&row("guards")["cyclomatic"], &row("main")["fan_in"]), (&json!(4), &json!(0)));

    // both diagrams of the calls have the same functions and the same arrows
    let (_, mermaid, _) = inspect(&["graph", "--level", "calls"]);
    let (_, dot, _) = inspect(&["graph", "--level", "calls", "--format", "dot"]);
    let mermaid_nodes = mermaid.lines().filter(|l| l.contains("[\"")).count();
    let mermaid_edges = mermaid.lines().filter(|l| l.contains("-->") || l.contains("-.->")).count();
    let dot_nodes = dot.lines().filter(|l| l.contains("[label=") && !l.contains(" -> ")).count();
    let dot_edges = dot.lines().filter(|l| l.contains(" -> ")).count();
    assert_eq!((mermaid_nodes, mermaid_edges), (dot_nodes, dot_edges), "{mermaid}\n{dot}");
    assert!(mermaid_nodes >= 9 && mermaid_edges >= 8, "{mermaid}");
    // the function that calls a function pointer is marked in both, and a use that is not a call is dashed
    assert!(
        mermaid.contains("apply_ptr (1 indirect)") && dot.contains("apply_ptr\\ncc=1\\n1 indirect"),
        "{mermaid}\n{dot}"
    );
    assert!(
        mermaid.contains("nroot__main -.-> nroot__double")
            && dot.contains("\"root::main\" -> \"root::double\" [style=dashed]"),
        "{mermaid}\n{dot}"
    );

    // `slice` takes the place an editor shows
    let line = DROPS[..DROPS.find("\n    w\n").unwrap()].lines().count() + 1;
    let (status, stdout, stderr) =
        inspect(&["slice", &format!("src/main.ebe:{line}:5"), "--direction", "backward"]);
    assert_eq!(status, Some(0), "{stderr}");
    assert!(
        stdout.starts_with("Backward slice of `w` in root::slice_me (src/main.ebe):\n"),
        "{stdout}"
    );
    assert!(
        stdout.contains("|     let mut w = x;") && stdout.contains("|     if y > 10 {"),
        "{stdout}"
    );
    assert!(stdout.contains(&format!(">{line:>5} |     w")), "{stdout}");
    assert!(!stdout.contains("unrelated"), "{stdout}");
    let out =
        project.ebe(&["inspect", "slice", &format!("src/main.ebe:{line}:5"), "--format", "json"]);
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!((&json["target_name"], &json["direction"]), (&json!("w"), &json!("both")), "{json}");
    let (status, _, stderr) = inspect(&["slice", "src/main.ebe"]);
    assert_eq!(status, Some(1));
    assert!(stderr.contains("write it as `src/main.ebe:49:5`"), "{stderr}");
    let (status, _, stderr) = inspect(&["slice", "src/main.ebe:1:1"]);
    assert_eq!(status, Some(1));
    assert!(stderr.contains("line 1, column 1"), "{stderr}");
    // the tool of the MCP server takes the same line and column
    let replies = mcp_replies(&project, &[
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"inspect_slice","arguments":{"file":"src/main.ebe","line":line,"column":5,"direction":"backward"}}}).to_string(),
    ]);
    let slice: Value =
        serde_json::from_str(replies[0]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(slice["target_name"], "w", "{slice}");
}

#[test]
fn commands_agree_on_names_bound_their_output_and_refuse_what_they_would_ignore() {
    let project = Project::new("names");
    let many: String =
        (0..60).map(|at| format!("fn f{at:02}(x: i64) -> i64 {{\n    x + {at}\n}}\n\n")).collect();
    let calls: Vec<String> = (0..60).map(|at| format!("f{at:02}(1)")).collect();
    let source = format!("{SHAPES}\n{many}fn sum() -> i64 {{\n    {}\n}}\n", calls.join(" + "));
    project.write("src/main.ebe", &source);
    let inspect = |args: &[&str]| {
        let out = project.ebe(&[&["inspect"], args].concat());
        (out.status.code(), text_of(&out.stdout), text_of(&out.stderr))
    };

    // a name two impls share: every command refuses it the same way
    let ambiguous = "error: ambiguous symbol `area`; candidates: root::Circle::Shape::area, root::Shape::area, root::Square::Shape::area\n";
    for command in ["callers", "callees", "flow"] {
        assert_eq!(
            inspect(&[command, "area"]),
            (Some(1), String::new(), ambiguous.to_string()),
            "{command}"
        );
    }
    assert_eq!(inspect(&["path", "main", "area"]), (Some(1), String::new(), ambiguous.to_string()));
    let (status, _, stderr) = inspect(&["callers", "Circle"]);
    assert_eq!(
        (status, stderr.as_str()),
        (
            Some(1),
            "error: `root::Circle` is a struct, not a function: it has no callers or callees\n"
        )
    );
    // what `callers` knows, `flow` knows: the id, and nothing outside the scope
    let (status, stdout, stderr) = inspect(&["flow", "root::Circle::Shape::area"]);
    assert_eq!(status, Some(0), "{stderr}");
    assert!(stdout.contains("Circle::Shape::area"), "{stdout}");
    for command in ["callers", "flow"] {
        let (status, _, stderr) = inspect(&[command, "push_str"]);
        assert_eq!(
            (status, stderr.as_str()),
            (Some(1), "error: no symbol matching `push_str`\n"),
            "{command}"
        );
        let (status, _, stderr) = inspect(&["--scope", "all", command, "core::String::push_str"]);
        assert_eq!(status, Some(0), "{command}: {stderr}");
    }

    // every function can be listed, and a list that is cut says by how much
    // the declaration of the trait's method is one of them
    let functions = source.matches("\nfn ").count() + source.matches("\n    fn ").count();
    let (status, stdout, _) = inspect(&["hotspots", "--limit", "500"]);
    assert_eq!(status, Some(0));
    assert_eq!(
        stdout.lines().filter(|l| l.contains("src/main.ebe:")).count(),
        functions,
        "{stdout}"
    );
    assert!(functions > 60 && !stdout.contains("left out"), "{stdout}");
    let (_, stdout, _) = inspect(&["hotspots"]);
    assert_eq!(stdout.lines().filter(|l| l.contains("src/main.ebe:")).count(), 15, "{stdout}");
    assert!(
        stdout
            .contains(&format!("showing 15 of {functions} functions; {} left out", functions - 15)),
        "{stdout}"
    );
    let out = project.ebe(&["inspect", "hotspots", "--limit", "500", "--format", "json"]);
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        (json["hotspots"].as_array().unwrap().len(), &json["total"], &json["truncated"]),
        (functions, &json!(functions), &json!(false))
    );
    let (_, help, _) = inspect(&["hotspots", "--help"]);
    assert!(help.contains("score = cc * (in + 1) + lines / 4"), "{help}");

    // flags of the web inspector do nothing with a subcommand, and `--level` nothing for JSON
    for flags in [
        &["--port", "9999"][..],
        &["--serve"],
        &["--open"],
        &["--diff", "HEAD"],
        &["--trace", "x.ebetrace"],
        &["--coverage", "x.info"],
    ] {
        let (status, stdout, stderr) = inspect(&[flags, &["callers", "main"]].concat());
        assert_eq!((status, stdout.as_str()), (Some(1), ""), "{flags:?}: {stderr}");
        assert!(stderr.contains(&format!("`{}` is for the web inspector", flags[0])), "{stderr}");
    }
    let (status, _, stderr) = inspect(&["graph", "--format", "json", "--level", "calls"]);
    assert_eq!(status, Some(1));
    assert!(
        stderr.contains(
            "`--level` chooses what a `--format mermaid` or `--format dot` diagram shows"
        ),
        "{stderr}"
    );

    // the occurrences are JSON, under a name that says so; the old name still works
    let (status, occurrences, _) = inspect(&["graph", "--format", "occurrences"]);
    assert_eq!(status, Some(0));
    let json: Value = serde_json::from_str(&occurrences).unwrap();
    assert!(!json["documents"].as_array().unwrap().is_empty(), "{occurrences}");
    assert_eq!(inspect(&["graph", "--format", "scip"]).1, occurrences);
    let (_, help, _) = inspect(&["graph", "--help"]);
    assert!(help.contains("not a SCIP index"), "{help}");

    // a reader that stops reading ends the command quietly
    let mut child = project
        .command(&["inspect", "--scope", "all", "graph", "--format", "json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut first = [0u8; 1];
    child.stdout.take().unwrap().read_exact(&mut first).unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(
        (out.status.code(), text_of(&out.stderr).as_str()),
        (Some(0), ""),
        "a closed pipe is not a failure"
    );

    // `diff` says what is wrong with where it is run and with the ref it is given
    let (status, _, stderr) = inspect(&["diff"]);
    assert_eq!(status, Some(1));
    assert!(stderr.contains("is not in a git repository"), "{stderr}");
    let git = |args: &[&str]| {
        let output = Command::new("git").current_dir(&project.root).args(args).output().unwrap();
        assert!(output.status.success(), "git {args:?}: {}", text_of(&output.stderr));
    };
    git(&["init", "-q"]);
    let (_, _, stderr) = inspect(&["diff"]);
    assert!(stderr.contains("the repository has no commit yet"), "{stderr}");
    git(&["add", "src", "ebe.toml"]);
    git(&[
        "-c",
        "user.name=Example",
        "-c",
        "user.email=user@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-q",
        "-m",
        "base",
    ]);
    let (status, _, stderr) = inspect(&["diff"]);
    assert_eq!(status, Some(1));
    assert!(
        stderr.contains("the repository has one commit")
            && stderr.contains("`ebe inspect diff HEAD`"),
        "{stderr}"
    );
    assert!(!stderr.contains("fatal:"), "{stderr}");
    let (status, _, stderr) = inspect(&["diff", "no-such-ref"]);
    assert_eq!(status, Some(1));
    assert!(
        stderr.contains("cannot resolve the base ref `no-such-ref`")
            && stderr.contains("pass a branch, a tag or a commit"),
        "{stderr}"
    );
    assert_eq!(inspect(&["diff", "HEAD"]).0, Some(0));

    // the MCP server answers every line, and cuts what is long
    let replies = mcp_replies(&project, &[
        "this is not json".to_string(),
        json!([{"jsonrpc":"2.0","id":7,"method":"ping"}]).to_string(),
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"inspect_callees","arguments":{"symbol":"sum","limit":5}}}).to_string(),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"inspect_callees","arguments":{"symbol":"sum","max_bytes":300}}}).to_string(),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"inspect_flow","arguments":{"symbol":"area"}}}).to_string(),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"inspect_hotspots","arguments":{"limit":2,"offset":1}}}).to_string(),
    ]);
    assert_eq!(replies.len(), 6, "{replies:?}");
    assert_eq!((&replies[0]["error"]["code"], &replies[0]["id"]), (&json!(-32700), &Value::Null));
    assert_eq!(replies[1]["error"]["code"], -32600);
    let text = |reply: &Value| -> Value {
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    let callees = text(&replies[2]);
    assert_eq!(
        (
            callees["callees"].as_array().unwrap().len(),
            &callees["total"],
            &callees["truncated"],
            &callees["omitted"]
        ),
        (5, &json!(60), &json!(true), &json!(55)),
        "{callees}"
    );
    let cut = text(&replies[3]);
    assert_eq!((&cut["truncated"], &cut["max_bytes"]), (&json!(true), &json!(300)), "{cut}");
    assert!(cut["bytes"].as_u64().unwrap() > 300);
    assert_eq!(replies[4]["result"]["isError"], true);
    assert_eq!(
        format!("error: {}\n", replies[4]["result"]["content"][0]["text"].as_str().unwrap()),
        ambiguous
    );
    let hot = text(&replies[5]);
    assert_eq!(
        (hot["hotspots"].as_array().unwrap().len(), &hot["total"], &hot["offset"]),
        (2, &json!(functions), &json!(1)),
        "{hot}"
    );
}

#[test]
fn check_reports_rules_that_can_never_be_violated() {
    let project = Project::new("deny");
    project.write("src/ui/ui.ebe", "pub fn show() -> i64 {\n    1\n}\n");
    project.write("src/main.ebe", "use ui;\n\nfn main() {\n    println(\"{}\", ui::show());\n}\n");
    let manifest = std::fs::read_to_string(project.root.join("ebe.toml")).unwrap();
    let check = |rules: &str| {
        project.write("ebe.toml", &format!("{manifest}\n{rules}"));
        let out = project.ebe(&["inspect", "check"]);
        (out.status.code(), text_of(&out.stdout))
    };
    let (status, stdout) = check("[[inspect.rules.deny]]\nfrom = \"root\"\nto = \"ui\"\n");
    assert_eq!(status, Some(1), "{stdout}");
    assert!(stdout.contains("[deny(root -> ui)] `root` must not depend on `ui`"), "{stdout}");
    // `main` is no package: the rule would have passed for ever
    let (status, stdout) = check("[[inspect.rules.deny]]\nfrom = \"main\"\nto = \"ui\"\n");
    assert_eq!(status, Some(1), "{stdout}");
    assert!(
        stdout.contains("`from = \"main\"` matches no package")
            && stdout.contains("the root package is written `root`"),
        "{stdout}"
    );
    assert!(stdout.contains("(ebe.toml)"), "{stdout}");
    let (status, stdout) = check("[[inspect.rules.deny]]\nfrom = \"ui\"\nto = \"root\"\n");
    assert_eq!(status, Some(0), "{stdout}");
    assert!(!stdout.contains("cycle"), "a count that is always 0 is not shown: {stdout}");
    let out = project.ebe(&["inspect", "check", "--help"]);
    assert!(!text_of(&out.stdout).contains("cycle"), "{}", text_of(&out.stdout));
}
