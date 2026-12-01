//! A scripted language-server session for the requests an editor makes while code is being
//! written: completion, signature help, the outline, references and rename.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use serde_json::{Value, json};

const EBE: &str = env!("CARGO_BIN_EXE_ebe");

struct Project {
    root: PathBuf,
}

impl Project {
    fn new(name: &str) -> Project {
        let base = std::env::temp_dir().join(format!("ebe-lsp-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let out = Command::new(EBE).args(["new", "demo"]).current_dir(&base).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        Project { root: dunce::canonicalize(base.join("demo")).unwrap() }
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = Command::new(EBE).args(["daemon", "stop"]).current_dir(&self.root).output();
        let _ = std::fs::remove_dir_all(self.root.parent().unwrap());
    }
}

struct Lsp {
    child: Child,
    stdin: ChildStdin,
    incoming: Receiver<Value>,
    next_id: i64,
}

impl Lsp {
    fn start(root: &Path) -> Lsp {
        let mut child = Command::new(EBE)
            .arg("lsp")
            .current_dir(root)
            .env("EBE_DAEMON_IDLE_SECS", "600")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        let (tx, incoming) = channel();
        std::thread::spawn(move || {
            loop {
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let line = line.trim();
                    if line.is_empty() {
                        break;
                    }
                    if let Some(v) = line.strip_prefix("Content-Length:") {
                        length = v.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0u8; length];
                if reader.read_exact(&mut body).is_err() {
                    return;
                }
                if tx.send(serde_json::from_slice(&body).unwrap()).is_err() {
                    return;
                }
            }
        });
        Lsp { child, stdin, incoming, next_id: 0 }
    }

    fn send(&mut self, message: Value) {
        let body = message.to_string();
        write!(self.stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        self.stdin.flush().unwrap();
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    /// The next notification of `method` the server sends.
    fn wait_for(&mut self, method: &str) -> Value {
        loop {
            let message = self.incoming.recv_timeout(Duration::from_secs(30)).expect("lsp notification");
            if message.get("method").and_then(|m| m.as_str()) == Some(method) {
                return message;
            }
        }
    }

    /// The whole reply to a request: `result` or `error`.
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let message = self.incoming.recv_timeout(Duration::from_secs(30)).expect("lsp reply");
            if message.get("id") == Some(&json!(id)) && message.get("method").is_none() {
                return message;
            }
        }
    }
}

const SOURCE: &str = "\
struct Point { x: i32, y: i32 }

fn dist(p: &Point, scale: i32) -> i32 {
    (p.x + p.y) * scale
}

fn main() {
    let origin = Point { x: 1, y: 2 };
    println(\"{}\", dist(&origin, 3));
}
";


/// A `file://` address for a path, as an editor sends it: `file:///C:/x` on Windows.
fn file_uri(path: &std::path::Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if text.starts_with('/') { format!("file://{text}") } else { format!("file:///{text}") }
}

#[test]
fn editing_session() {
    let p = Project::new("features");
    let uri = file_uri(&p.root.join("src").join("main.ebe"));
    let mut lsp = Lsp::start(&p.root);
    let init = lsp.request(
        "initialize",
        json!({"processId": null, "rootUri": file_uri(&p.root), "capabilities": {}}),
    );
    let caps = &init["result"]["capabilities"];
    assert_eq!(caps["documentSymbolProvider"], true);
    assert_eq!(caps["referencesProvider"], true);
    assert_eq!(caps["renameProvider"], true);
    assert_eq!(caps["completionProvider"]["triggerCharacters"], json!([".", ":"]));
    assert_eq!(caps["signatureHelpProvider"]["triggerCharacters"], json!(["(", ","]));
    lsp.notify("initialized", json!({}));
    lsp.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": SOURCE}}),
    );
    let doc = json!({"uri": uri});
    let at = |line: u32, character: u32| {
        json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}})
    };

    // outline
    let symbols = lsp.request("textDocument/documentSymbol", json!({"textDocument": doc}));
    let names: Vec<&str> =
        symbols["result"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Point", "dist", "main"]);
    assert_eq!(symbols["result"][0]["children"].as_array().unwrap().len(), 2);
    assert_eq!(symbols["result"][1]["selectionRange"]["start"], json!({"line": 2, "character": 3}));

    // references to `dist`, with its declaration
    let mut params = at(8, 19);
    params["context"] = json!({"includeDeclaration": true});
    let refs = lsp.request("textDocument/references", params);
    let lines: Vec<u64> = refs["result"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["range"]["start"]["line"].as_u64().unwrap())
        .collect();
    assert_eq!(lines, [2, 8]);

    // signature help at the second argument of `dist(&origin, 3)`
    let help = lsp.request("textDocument/signatureHelp", at(8, 32));
    assert_eq!(help["result"]["signatures"][0]["label"], "fn dist(p: &Point, scale: i32) -> i32");
    assert_eq!(help["result"]["activeParameter"], 1);

    // completion after a dot, in a buffer that does not parse yet
    let typing = SOURCE.replace("    println", "    origin.\n    println");
    lsp.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{"text": typing}]}),
    );
    let items = lsp.request("textDocument/completion", at(8, 11));
    let labels: Vec<&str> =
        items["result"].as_array().unwrap().iter().map(|i| i["label"].as_str().unwrap()).collect();
    assert_eq!(labels, ["clone", "x", "y"]);
    assert_eq!(items["result"][1]["detail"], "i32");

    // rename the field `x` everywhere it is written
    lsp.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 3}, "contentChanges": [{"text": SOURCE}]}),
    );
    let mut params = at(3, 7);
    params["newName"] = json!("across");
    let edit = lsp.request("textDocument/rename", params);
    let edits = edit["result"]["changes"][&uri].as_array().unwrap();
    let mut lines: Vec<u64> =
        edits.iter().map(|e| e["range"]["start"]["line"].as_u64().unwrap()).collect();
    lines.sort();
    assert_eq!(lines, [0, 3, 7]);
    assert!(edits.iter().all(|e| e["newText"] == "across"));

    // a name that is not one is an error the editor can show
    let mut params = at(3, 7);
    params["newName"] = json!("not a name");
    let refused = lsp.request("textDocument/rename", params);
    assert_eq!(refused["error"]["message"], "`not a name` is not a valid name");

    lsp.request("shutdown", Value::Null);
    lsp.notify("exit", Value::Null);
    drop(lsp.stdin);
    let _ = lsp.child.wait();
}

#[test]
fn editor_connections_have_separate_buffers_and_clear_removed_diagnostics() {
    let p = Project::new("separate-overlays");
    let uri = file_uri(&p.root.join("src").join("main.ebe"));
    let opened = |lsp: &mut Lsp, text: &str| {
        lsp.notify("textDocument/didOpen", json!({
            "textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": text}
        }));
    };
    let start = || {
        let mut lsp = Lsp::start(&p.root);
        lsp.request("initialize", json!({"rootUri": file_uri(&p.root), "capabilities": {}}));
        lsp.notify("initialized", json!({}));
        lsp
    };
    let symbols = |lsp: &mut Lsp| {
        lsp.request("textDocument/documentSymbol", json!({"textDocument": {"uri": uri}}))
    };
    let diagnostics = |lsp: &Lsp| {
        loop {
            let message = lsp.incoming.recv_timeout(Duration::from_secs(10)).expect("diagnostics");
            if message["method"] == "textDocument/publishDiagnostics" && message["params"]["uri"] == uri {
                break message["params"].clone();
            }
        }
    };

    let mut first = start();
    opened(&mut first, "fn first() { first_missing(); }");
    assert_eq!(symbols(&mut first)["result"][0]["name"], "first");

    let mut second = start();
    assert_eq!(symbols(&mut second)["result"][0]["name"], "main");
    opened(&mut second, "fn second() { second_missing(); }");
    assert_eq!(symbols(&mut second)["result"][0]["name"], "second");
    assert_eq!(symbols(&mut first)["result"][0]["name"], "first");

    // Closing one client's copy cannot remove the other client's buffer.
    first.notify("textDocument/didClose", json!({"textDocument": {"uri": uri}}));
    assert_eq!(symbols(&mut first)["result"][0]["name"], "main");
    // Force a fresh publication after the symbol requests, which may have consumed messages.
    for (version, missing) in [(2, "old_missing"), (4, "latest_missing"), (3, "out_of_order"), (4, "duplicate")] {
        second.notify("textDocument/didChange", json!({
            "textDocument": {"uri": uri, "version": version},
            "contentChanges": [{"text": format!("fn second() {{ {missing}(); }}")}]
        }));
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let params = diagnostics(&second);
        if let Some(d) = params["diagnostics"].as_array().unwrap().first()
            && d["message"].as_str().unwrap().contains("latest_missing")
        {
            assert_eq!(params["version"], 4);
            break;
        }
        assert!(std::time::Instant::now() < deadline, "latest overlay diagnostics were not published");
    }
    second.notify("textDocument/didChange", json!({
        "textDocument": {"uri": uri, "version": 5},
        "contentChanges": [{"text": "fn second() { latest_missing(); }"}]
    }));
    assert_eq!(diagnostics(&second)["version"], 5);
    std::fs::remove_file(p.root.join("src/main.ebe")).unwrap();
    second.notify("textDocument/didSave", json!({"textDocument": {"uri": uri}}));
    let cleared = diagnostics(&second);
    assert!(cleared["diagnostics"].as_array().unwrap().is_empty());
    assert_eq!(cleared["version"], 5);
    second.notify("textDocument/didClose", json!({"textDocument": {"uri": uri}}));

    for mut lsp in [first, second] {
        lsp.request("shutdown", Value::Null);
        lsp.notify("exit", Value::Null);
        drop(lsp.stdin);
        let _ = lsp.child.wait();
    }
}

#[test]
fn external_edits_refresh_every_editor_without_replacing_its_buffers() {
    let project = Project::new("shared-refresh");
    let uri = file_uri(&project.root.join("src").join("main.ebe"));
    let changed = project.root.join("src/changed.ebe");
    let changed_uri = file_uri(&changed);
    let open = |name: &str| {
        let mut lsp = Lsp::start(&project.root);
        lsp.request("initialize", json!({"capabilities": {}}));
        lsp.notify("initialized", json!({}));
        lsp.notify("textDocument/didOpen", json!({
            "textDocument": {
                "uri": uri, "languageId": "ebe", "version": 1,
                "text": format!("fn {name}() {{}}")
            }
        }));
        lsp
    };
    let mut first = open("first");
    let mut second = open("second");
    for (lsp, name) in [(&mut first, "first"), (&mut second, "second")] {
        let symbols = lsp.request("textDocument/documentSymbol", json!({"textDocument": {"uri": uri}}));
        assert_eq!(symbols["result"][0]["name"], name);
    }

    // An external edit triggers the shared refresh without a didSave notification.
    std::fs::write(changed, "fn changed() { externally_missing(); }").unwrap();
    for (lsp, name) in [(&mut first, "first"), (&mut second, "second")] {
        loop {
            let message = lsp.incoming.recv_timeout(Duration::from_secs(10)).expect("external diagnostics");
            if message["method"] == "textDocument/publishDiagnostics" && message["params"]["uri"] == changed_uri {
                let diagnostic = &message["params"]["diagnostics"][0]["message"];
                assert!(diagnostic.as_str().unwrap().contains("externally_missing"), "{message}");
                break;
            }
        }
        let symbols = lsp.request("textDocument/documentSymbol", json!({"textDocument": {"uri": uri}}));
        assert_eq!(symbols["result"][0]["name"], name);
        lsp.request("shutdown", Value::Null);
        lsp.notify("exit", Value::Null);
    }
    for mut lsp in [first, second] {
        drop(lsp.stdin);
        assert!(lsp.child.wait().unwrap().success());
    }
}

#[test]
fn rename_versions_open_documents_and_uses_negotiated_positions() {
    let p = Project::new("versioned-rename");
    let main = p.root.join("src/main.ebe");
    let defs = p.root.join("src/defs.ebe");
    let prefix = "fn main() { println(\"😀\"); ";
    let source = format!("{prefix}old(); }}");
    std::fs::write(&main, &source).unwrap();
    std::fs::write(&defs, "fn old() {}").unwrap();
    let main_uri = file_uri(&main);
    let defs_uri = file_uri(&defs);

    for (encoding, character) in [("utf-8", prefix.len()), ("utf-16", prefix.encode_utf16().count())] {
        let mut lsp = Lsp::start(&p.root);
        lsp.request("initialize", json!({
            "rootUri": file_uri(&p.root),
            "capabilities": {
                "general": {"positionEncodings": [encoding]},
                "workspace": {"workspaceEdit": {"documentChanges": true}}
            }
        }));
        lsp.notify("initialized", json!({}));
        lsp.notify("textDocument/didOpen", json!({
            "textDocument": {"uri": main_uri, "languageId": "ebe", "version": 7, "text": source}
        }));
        let edit = lsp.request("textDocument/rename", json!({
            "textDocument": {"uri": main_uri},
            "position": {"line": 0, "character": character + 1},
            "newName": "updated"
        }));
        let changes = edit["result"]["documentChanges"].as_array().unwrap_or_else(|| panic!("{edit}"));
        assert_eq!(changes.len(), 2);
        let change = |uri: &str| changes.iter().find(|c| c["textDocument"]["uri"] == uri).unwrap();
        assert_eq!(change(&main_uri)["textDocument"]["version"], 7);
        assert_eq!(change(&main_uri)["edits"][0], json!({
            "range": {"start": {"line": 0, "character": character}, "end": {"line": 0, "character": character + 3}},
            "newText": "updated"
        }));
        assert_eq!(change(&defs_uri)["textDocument"]["version"], Value::Null);
        assert_eq!(change(&defs_uri)["edits"][0]["newText"], "updated");
        lsp.request("shutdown", Value::Null);
        lsp.notify("exit", Value::Null);
        drop(lsp.stdin);
        let _ = lsp.child.wait();
    }
}

/// The daemon going away under an editor does not end the session: `ebe lsp` connects to a
/// new daemon, opens the documents the editor has open, and answers again.
#[test]
fn the_session_survives_the_daemon() {
    let p = Project::new("reconnect");
    let uri = file_uri(&p.root.join("src").join("main.ebe"));
    let mut lsp = Lsp::start(&p.root);
    lsp.request("initialize", json!({"processId": null, "rootUri": file_uri(&p.root), "capabilities": {}}));
    lsp.notify("initialized", json!({}));
    lsp.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": SOURCE}}),
    );
    // an unsaved change the new daemon has to hear about
    let edited = SOURCE.replace("let origin", "let start").replace("&origin", "&start");
    lsp.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{"text": edited}]}),
    );
    let at = json!({"textDocument": {"uri": uri}, "position": {"line": 7, "character": 9}});
    let before = lsp.request("textDocument/hover", at.clone());
    assert!(before["result"]["contents"]["value"].as_str().is_some_and(|v| v.contains("start: Point")), "{before}");

    let stop = Command::new(EBE).args(["daemon", "stop"]).current_dir(&p.root).output().unwrap();
    assert!(String::from_utf8_lossy(&stop.stdout).contains("Daemon stopped"));
    let note = lsp.wait_for("window/logMessage");
    assert!(note["params"]["message"].as_str().unwrap().contains("connected to a new one"), "{note}");
    let after = lsp.request("textDocument/hover", at);
    assert!(after["result"]["contents"]["value"].as_str().is_some_and(|v| v.contains("start: Point")), "{after}");
    // a broken edit gets its diagnostics from the new daemon
    lsp.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 3}, "contentChanges": [{"text": "fn main() { let x: i32 = true; }\n"}]}),
    );
    loop {
        let published = lsp.wait_for("textDocument/publishDiagnostics");
        if published["params"]["version"] == json!(3) {
            assert!(!published["params"]["diagnostics"].as_array().unwrap().is_empty(), "{published}");
            break;
        }
    }
    lsp.send(json!({"jsonrpc": "2.0", "id": 99, "method": "shutdown"}));
    loop {
        let reply = lsp.incoming.recv_timeout(Duration::from_secs(30)).expect("shutdown reply");
        if reply.get("id") == Some(&json!(99)) {
            assert!(reply.get("error").is_none(), "{reply}");
            break;
        }
    }
    lsp.send(json!({"jsonrpc": "2.0", "method": "exit"}));
    let status = lsp.child.wait().unwrap();
    assert!(status.success());
}

#[test]
fn quick_fixes_come_as_code_actions() {
    let p = Project::new("fixes");
    let uri = file_uri(&p.root.join("src").join("main.ebe"));
    let mut lsp = Lsp::start(&p.root);
    let init = lsp.request("initialize", json!({"processId": null, "rootUri": file_uri(&p.root), "capabilities": {}}));
    assert_eq!(init["result"]["capabilities"]["codeActionProvider"]["codeActionKinds"], json!(["quickfix"]));
    assert_eq!(init["result"]["capabilities"]["executeCommandProvider"]["commands"], json!(["ebe.fetch"]));
    lsp.notify("initialized", json!({}));
    let text = "fn main() {\n    let x = 1;\n    x = 2;\n    println(\"{}\", x);\n}\n";
    lsp.notify("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": text}}));
    let published = lsp.wait_for("textDocument/publishDiagnostics");
    assert_eq!(published["params"]["diagnostics"][0]["code"], "not-mut");
    assert_eq!(published["params"]["diagnostics"][0]["data"]["name"], "x");
    let range = json!({"start": {"line": 2, "character": 4}, "end": {"line": 2, "character": 5}});
    let actions = lsp.request(
        "textDocument/codeAction",
        json!({"textDocument": {"uri": uri}, "range": range, "context": {"diagnostics": []}}),
    );
    let action = &actions["result"][0];
    assert_eq!(action["title"], "Make `x` mutable");
    assert_eq!(action["kind"], "quickfix");
    assert_eq!(action["isPreferred"], true);
    let edit = &action["edit"]["changes"][uri.as_str()][0];
    assert_eq!(edit["newText"], "mut ");
    assert_eq!(edit["range"]["start"], json!({"line": 1, "character": 8}));
}

#[test]
fn inlay_hints_show_types_and_parameter_names() {
    let p = Project::new("hints");
    let uri = file_uri(&p.root.join("src").join("main.ebe"));
    let mut lsp = Lsp::start(&p.root);
    let init = lsp.request("initialize", json!({"processId": null, "rootUri": file_uri(&p.root), "capabilities": {}}));
    assert_eq!(init["result"]["capabilities"]["inlayHintProvider"], true);
    lsp.notify("initialized", json!({}));
    let text = "fn area(width: i32, height: i32) -> i32 { width * height }\n\nfn main() {\n    let a = area(2, 3);\n    println(\"{}\", a);\n}\n";
    lsp.notify("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": text}}));
    let range = json!({"start": {"line": 0, "character": 0}, "end": {"line": 6, "character": 0}});
    let hints = lsp.request("textDocument/inlayHint", json!({"textDocument": {"uri": uri}, "range": range}));
    let hints = hints["result"].as_array().unwrap();
    let labels: Vec<&str> = hints.iter().map(|h| h["label"].as_str().unwrap()).collect();
    assert_eq!(labels, [": i32", "width:", "height:"]);
    assert_eq!(hints[0]["position"], json!({"line": 3, "character": 9}));
    assert_eq!(hints[0]["kind"], 1);
    assert_eq!(hints[1]["kind"], 2);
}

#[test]
fn navigation_requests() {
    let p = Project::new("navigation");
    let uri = file_uri(&p.root.join("src").join("main.ebe"));
    let text = "trait Area {\n    fn area(&self) -> f64;\n}\n\nstruct Square { side: f64 }\n\nimpl Area for Square {\n    fn area(&self) -> f64 { self.side }\n}\n\nfn main() {\n    let s = Square { side: 2.0 };\n    println(\"{}\", s.area());\n}\n";
    std::fs::write(p.root.join("src").join("main.ebe"), text).unwrap();
    let mut lsp = Lsp::start(&p.root);
    let init = lsp.request("initialize", json!({"processId": null, "rootUri": file_uri(&p.root), "capabilities": {}}));
    let caps = &init["result"]["capabilities"];
    for cap in ["workspaceSymbolProvider", "implementationProvider", "documentHighlightProvider", "foldingRangeProvider", "selectionRangeProvider"] {
        assert_eq!(caps[cap], true, "{cap}");
    }
    lsp.notify("initialized", json!({}));
    lsp.notify("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": text}}));
    let symbols = lsp.request("workspace/symbol", json!({"query": "squ"}));
    assert_eq!(symbols["result"][0]["name"], "Square");
    assert_eq!(symbols["result"][0]["location"]["range"]["start"], json!({"line": 4, "character": 7}));
    let impls = lsp.request("textDocument/implementation", json!({"textDocument": {"uri": uri}, "position": {"line": 0, "character": 7}}));
    assert_eq!(impls["result"][0]["range"]["start"]["line"], 6);
    let marks = lsp.request("textDocument/documentHighlight", json!({"textDocument": {"uri": uri}, "position": {"line": 11, "character": 8}}));
    assert_eq!(marks["result"].as_array().unwrap().len(), 2);
    assert_eq!(marks["result"][0]["kind"], 3);
    let folds = lsp.request("textDocument/foldingRange", json!({"textDocument": {"uri": uri}}));
    assert!(folds["result"].as_array().unwrap().iter().any(|f| f["startLine"] == 10 && f["endLine"] == 13));
    let ranges = lsp.request("textDocument/selectionRange", json!({"textDocument": {"uri": uri}, "positions": [{"line": 7, "character": 34}]}));
    assert_eq!(ranges["result"][0]["range"], json!({"start": {"line": 7, "character": 33}, "end": {"line": 7, "character": 37}}));
    assert_eq!(ranges["result"][0]["parent"]["range"]["start"], json!({"line": 7, "character": 28}));
}

#[test]
fn tests_get_lenses_to_run_and_debug_them() {
    let p = Project::new("lenses");
    let test_file = p.root.join("src").join("main_test.ebe");
    let text = "#[test]\nfn adds() {\n    assert_eq(1 + 1, 2);\n}\n\n#[test(ignore)]\nfn slow() {}\n";
    std::fs::write(&test_file, text).unwrap();
    let uri = file_uri(&test_file);
    let mut lsp = Lsp::start(&p.root);
    let init = lsp.request("initialize", json!({"processId": null, "rootUri": file_uri(&p.root), "capabilities": {}}));
    assert_eq!(init["result"]["capabilities"]["codeLensProvider"]["resolveProvider"], false);
    lsp.notify("initialized", json!({}));
    lsp.notify("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": text}}));
    let lenses = lsp.request("textDocument/codeLens", json!({"textDocument": {"uri": uri}}));
    let lenses = lenses["result"].as_array().unwrap();
    let commands: Vec<(&str, &str, u64)> = lenses
        .iter()
        .map(|l| (l["command"]["command"].as_str().unwrap(), l["command"]["arguments"][1].as_str().unwrap(), l["range"]["start"]["line"].as_u64().unwrap()))
        .collect();
    assert_eq!(commands, [("ebe.runTest", "adds", 1), ("ebe.debugTest", "adds", 1), ("ebe.runTest", "slow", 6), ("ebe.debugTest", "slow", 6)]);
    assert_eq!(lenses[2]["command"]["title"], "$(play) Run ignored test");
    assert_eq!(lenses[0]["command"]["arguments"][0], p.root.to_string_lossy().as_ref());
}

#[test]
fn editing_an_included_file_on_disk_refreshes_diagnostics() {
    let project = Project::new("include-refresh");
    let main = project.root.join("src").join("main.ebe");
    std::fs::write(&main, "fn main() { print(\"{}\", include_str(\"words.txt\")); }\n").unwrap();
    let words = project.root.join("src").join("words.txt");
    std::fs::write(&words, "fine").unwrap();
    let uri = file_uri(&main);
    let mut lsp = Lsp::start(&project.root);
    lsp.request("initialize", json!({"capabilities": {}}));
    lsp.notify("initialized", json!({}));
    let wait_for = |lsp: &mut Lsp, broken: bool| loop {
        let message = lsp.incoming.recv_timeout(Duration::from_secs(10)).expect("diagnostics");
        if message["method"] == "textDocument/publishDiagnostics" && message["params"]["uri"] == uri {
            let text = message["params"]["diagnostics"].to_string();
            if text.contains("is not UTF-8") == broken {
                break;
            }
        }
    };
    // the file has been checked, and the included file read, once the server can say what
    // the path in the call is
    let hover = lsp.request("textDocument/hover", json!({
        "textDocument": {"uri": uri}, "position": {"line": 0, "character": 40}
    }));
    assert!(hover["result"]["contents"].to_string().contains("words.txt"), "{hover}");
    std::fs::write(&words, [0xff, 0xfe]).unwrap();
    wait_for(&mut lsp, true);
    std::fs::write(&words, "fine again").unwrap();
    wait_for(&mut lsp, false);
    lsp.request("shutdown", Value::Null);
    lsp.notify("exit", Value::Null);
    drop(lsp.stdin);
    assert!(lsp.child.wait().unwrap().success());
}
