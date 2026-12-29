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
        Self::start_with(root, &[])
    }

    fn start_with(root: &Path, args: &[&str]) -> Lsp {
        let mut child = Command::new(EBE)
            .arg("lsp")
            .args(args)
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
        let mut frame = json!({"jsonrpc": "2.0", "method": method});
        if !params.is_null() {
            frame["params"] = params;
        }
        self.send(frame);
    }

    /// The next notification of `method` the server sends.
    fn wait_for(&mut self, method: &str) -> Value {
        loop {
            let message =
                self.incoming.recv_timeout(Duration::from_secs(30)).expect("lsp notification");
            if message.get("method").and_then(|m| m.as_str()) == Some(method) {
                return message;
            }
        }
    }

    /// The whole reply to a request: `result` or `error`.
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        let mut frame = json!({"jsonrpc": "2.0", "id": id, "method": method});
        if !params.is_null() {
            frame["params"] = params;
        }
        self.send(frame);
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
    let at = |line: u32, character: u32| json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}});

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
fn what_is_unused_is_faded() {
    let p = Project::new("unused-faded");
    let uri = file_uri(&p.root.join("src").join("main.ebe"));
    let mut lsp = Lsp::start(&p.root);
    lsp.request("initialize", json!({"rootUri": file_uri(&p.root), "capabilities": {}}));
    lsp.notify("initialized", json!({}));
    let text =
        "fn alone() {}\nfn main() {\n    let mut x = 1;\n    x = 2;\n    println(\"{}\", x);\n}\n";
    lsp.notify(
        "textDocument/didOpen",
        json!({
            "textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": text}
        }),
    );
    let published = loop {
        let message = lsp.wait_for("textDocument/publishDiagnostics");
        if message["params"]["uri"] == uri {
            break message;
        }
    };
    let found = published["params"]["diagnostics"].as_array().unwrap();
    for code in ["dead-code", "unused-assignment"] {
        let d = found
            .iter()
            .find(|d| d["code"] == code)
            .unwrap_or_else(|| panic!("{code}: {published}"));
        // `DiagnosticTag::Unnecessary`
        assert_eq!(d["tags"], json!([1]), "{d}");
    }
}

#[test]
fn editor_connections_have_separate_buffers_and_clear_removed_diagnostics() {
    let p = Project::new("separate-overlays");
    let uri = file_uri(&p.root.join("src").join("main.ebe"));
    let opened = |lsp: &mut Lsp, text: &str| {
        lsp.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": text}
            }),
        );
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
            if message["method"] == "textDocument/publishDiagnostics"
                && message["params"]["uri"] == uri
            {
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
    for (version, missing) in
        [(2, "old_missing"), (4, "latest_missing"), (3, "out_of_order"), (4, "duplicate")]
    {
        second.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {"uri": uri, "version": version},
                "contentChanges": [{"text": format!("fn second() {{ {missing}(); }}")}]
            }),
        );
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
        assert!(
            std::time::Instant::now() < deadline,
            "latest overlay diagnostics were not published"
        );
    }
    second.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": uri, "version": 5},
            "contentChanges": [{"text": "fn second() { latest_missing(); }"}]
        }),
    );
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
        lsp.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": uri, "languageId": "ebe", "version": 1,
                    "text": format!("fn {name}() {{}}")
                }
            }),
        );
        lsp
    };
    let mut first = open("first");
    let mut second = open("second");
    for (lsp, name) in [(&mut first, "first"), (&mut second, "second")] {
        let symbols =
            lsp.request("textDocument/documentSymbol", json!({"textDocument": {"uri": uri}}));
        assert_eq!(symbols["result"][0]["name"], name);
    }

    // An external edit triggers the shared refresh without a didSave notification.
    std::fs::write(changed, "fn changed() { externally_missing(); }").unwrap();
    for (lsp, name) in [(&mut first, "first"), (&mut second, "second")] {
        loop {
            let message =
                lsp.incoming.recv_timeout(Duration::from_secs(10)).expect("external diagnostics");
            if message["method"] == "textDocument/publishDiagnostics"
                && message["params"]["uri"] == changed_uri
            {
                let diagnostic = &message["params"]["diagnostics"][0]["message"];
                assert!(diagnostic.as_str().unwrap().contains("externally_missing"), "{message}");
                break;
            }
        }
        let symbols =
            lsp.request("textDocument/documentSymbol", json!({"textDocument": {"uri": uri}}));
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
    let source = format!("// CRLF\r\n{prefix}old(); }}\r\n");
    std::fs::write(&main, &source).unwrap();
    std::fs::write(&defs, "fn old() {}").unwrap();
    let main_uri = file_uri(&main);
    let defs_uri = file_uri(&defs);

    for (encoding, character) in
        [("utf-8", prefix.len()), ("utf-16", prefix.encode_utf16().count())]
    {
        let mut lsp = Lsp::start(&p.root);
        lsp.request(
            "initialize",
            json!({
                "rootUri": file_uri(&p.root),
                "capabilities": {
                    "general": {"positionEncodings": [encoding]},
                    "workspace": {"workspaceEdit": {"documentChanges": true}}
                }
            }),
        );
        lsp.notify("initialized", json!({}));
        lsp.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": {"uri": main_uri, "languageId": "ebe", "version": 7, "text": source}
            }),
        );
        let edit = lsp.request(
            "textDocument/rename",
            json!({
                "textDocument": {"uri": main_uri},
                "position": {"line": 1, "character": character + 1},
                "newName": "updated"
            }),
        );
        let changes =
            edit["result"]["documentChanges"].as_array().unwrap_or_else(|| panic!("{edit}"));
        assert_eq!(changes.len(), 2);
        let change = |uri: &str| changes.iter().find(|c| c["textDocument"]["uri"] == uri).unwrap();
        assert_eq!(change(&main_uri)["textDocument"]["version"], 7);
        assert_eq!(
            change(&main_uri)["edits"][0],
            json!({
                "range": {"start": {"line": 1, "character": character}, "end": {"line": 1, "character": character + 3}},
                "newText": "updated"
            })
        );
        assert_eq!(change(&defs_uri)["textDocument"]["version"], Value::Null);
        assert_eq!(change(&defs_uri)["edits"][0]["newText"], "updated");
        lsp.request("shutdown", Value::Null);
        lsp.notify("exit", Value::Null);
        drop(lsp.stdin);
        let _ = lsp.child.wait();
    }
}

#[test]
fn shutdown_waits_for_exit_and_exit_without_shutdown_fails() {
    let p = Project::new("shutdown");
    for shutdown in [true, false] {
        let mut lsp = Lsp::start(&p.root);
        lsp.request("initialize", json!({"rootUri": file_uri(&p.root), "capabilities": {}}));
        lsp.notify("initialized", json!({}));
        // A nested method string is ordinary request data.
        lsp.request("workspace/symbol", json!({"query": "", "data": {"method": "exit"}}));
        if shutdown {
            let reply = lsp.request("shutdown", Value::Null);
            assert_eq!(reply.get("result"), Some(&Value::Null), "{reply}");
            std::thread::sleep(Duration::from_millis(450));
            assert!(lsp.child.try_wait().unwrap().is_none());
            let reply = lsp.request("workspace/symbol", json!({"query": ""}));
            assert_eq!(reply["error"]["code"], -32600, "{reply}");
        }
        lsp.notify("exit", Value::Null);
        // The child's stdin remains open until the test finishes.
        assert_eq!(lsp.child.wait().unwrap().code(), Some(i32::from(!shutdown)));
    }
}

/// The daemon going away under an editor does not end the session: `ebe lsp` connects to a
/// new daemon, opens the documents the editor has open, and answers again.
#[test]
fn the_session_survives_the_daemon() {
    let p = Project::new("reconnect");
    let uri = file_uri(&p.root.join("src").join("main.ebe"));
    let mut lsp = Lsp::start(&p.root);
    lsp.request(
        "initialize",
        json!({"processId": null, "rootUri": file_uri(&p.root), "capabilities": {}}),
    );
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
    assert!(
        before["result"]["contents"]["value"].as_str().is_some_and(|v| v.contains("start: Point")),
        "{before}"
    );

    let stop = Command::new(EBE).args(["daemon", "stop"]).current_dir(&p.root).output().unwrap();
    assert!(String::from_utf8_lossy(&stop.stdout).contains("Daemon stopped"));
    let note = lsp.wait_for("window/logMessage");
    assert!(
        note["params"]["message"].as_str().unwrap().contains("connected to a new one"),
        "{note}"
    );
    let after = lsp.request("textDocument/hover", at);
    assert!(
        after["result"]["contents"]["value"].as_str().is_some_and(|v| v.contains("start: Point")),
        "{after}"
    );
    // a broken edit gets its diagnostics from the new daemon
    lsp.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 3}, "contentChanges": [{"text": "fn main() { let x: i32 = true; }\n"}]}),
    );
    loop {
        let published = lsp.wait_for("textDocument/publishDiagnostics");
        if published["params"]["version"] == json!(3) {
            assert!(
                !published["params"]["diagnostics"].as_array().unwrap().is_empty(),
                "{published}"
            );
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

#[cfg(unix)]
#[test]
fn daemon_loss_completes_an_in_flight_request_and_replays_accepted_versions() {
    let p = Project::new("in-flight");
    let mut lsp = Lsp::start(&p.root);
    lsp.request("initialize", json!({"rootUri": file_uri(&p.root), "capabilities": {}}));
    lsp.notify("initialized", json!({}));
    lsp.wait_for("ebe/lspConfiguration");
    let uri = file_uri(&p.root.join("src/main.ebe"));
    lsp.notify(
        "textDocument/didOpen",
        json!({
            "textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": SOURCE}
        }),
    );
    let status =
        Command::new(EBE).args(["daemon", "status"]).current_dir(&p.root).output().unwrap();
    let status = String::from_utf8(status.stdout).unwrap();
    let pid = status.split_once("(pid ").unwrap().1.split_once(')').unwrap().0;
    let signal = |kind| Command::new("kill").args([kind, pid]).status().unwrap().success();
    assert!(signal("-STOP"));
    let at = json!({"textDocument": {"uri": uri}, "position": {"line": 7, "character": 9}});
    lsp.send(json!({"jsonrpc": "2.0", "id": 99, "method": "textDocument/hover", "params": at}));
    let edited = SOURCE.replace("let origin", "let latest").replace("&origin", "&latest");
    for (version, text) in [(3, edited.as_str()), (2, SOURCE)] {
        lsp.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {"uri": uri, "version": version}, "contentChanges": [{"text": text}]
            }),
        );
    }
    // The bridge itself rejects this request, fencing all frames sent to the stopped daemon.
    let fence = lsp.request("shutdown", json!({}));
    assert!(signal("-KILL"));
    assert_eq!(fence["error"]["code"], -32602, "{fence}");
    loop {
        let reply = lsp.incoming.recv_timeout(Duration::from_secs(30)).unwrap();
        if reply["id"] == 99 {
            assert_eq!(reply["error"]["code"], -32801, "{reply}");
            break;
        }
    }
    lsp.wait_for("ebe/lspConfiguration");
    let hover = lsp.request("textDocument/hover", at);
    assert!(
        hover["result"]["contents"]["value"]
            .as_str()
            .is_some_and(|text| text.contains("latest: Point")),
        "{hover}"
    );
}

#[test]
fn following_switches_target_and_features_but_a_pin_keeps_its_configuration() {
    let p = Project::new("follow");
    let manifest = p.root.join("ebe.toml");
    let mut contents = std::fs::read_to_string(&manifest).unwrap();
    contents.push_str("\n[features]\neditor = []\n");
    std::fs::write(&manifest, contents).unwrap();

    let mut following = Lsp::start(&p.root);
    let mut pinned = Lsp::start_with(&p.root, &["--target", "host"]);
    let uri = file_uri(&p.root.join("src/main.ebe"));
    let source = r#"#[cfg(all(arch = "wasm32", feature = "editor"))]
fn selected() -> i32 { 42 }
#[cfg(not(all(arch = "wasm32", feature = "editor")))]
fn selected() -> str { "host" }
fn main() {
    let unsaved: i32 = selected();
    println!("{}", unsaved);
}
"#;
    for (editor, mode) in [(&mut following, "follow"), (&mut pinned, "pinned")] {
        editor.request("initialize", json!({"rootUri": file_uri(&p.root), "capabilities": {}}));
        editor.notify("initialized", json!({}));
        let active = editor.wait_for("ebe/lspConfiguration");
        assert_eq!(active["params"]["mode"], mode, "{active}");
        assert_eq!(active["params"]["configuration"]["target"], "host", "{active}");
        editor.notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": source}}),
        );
        let diagnostics = editor.wait_for("textDocument/publishDiagnostics");
        assert!(
            !diagnostics["params"]["diagnostics"].as_array().unwrap().is_empty(),
            "{diagnostics}"
        );
    }

    let select = Command::new(EBE)
        .args(["lsp", "select", "wasm", "--features", "editor"])
        .current_dir(&p.root)
        .output()
        .unwrap();
    assert!(select.status.success(), "{}", String::from_utf8_lossy(&select.stderr));
    // The edit can arrive while the candidate is opening. The selected branch and latest
    // buffer must both be visible after cutover, with no toolchain installed for wasm.
    let edited = source.replace("unsaved", "live_edit");
    following.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{"text": edited}]}),
    );
    let cleared = following.wait_for("textDocument/publishDiagnostics");
    let cleared = if cleared["params"]["diagnostics"] == json!([]) {
        cleared
    } else {
        following.wait_for("textDocument/publishDiagnostics")
    };
    assert_eq!(cleared["params"]["uri"], uri);
    assert_eq!(cleared["params"]["diagnostics"], json!([]));
    assert_eq!(cleared["params"]["version"], 2);
    let active = following.wait_for("ebe/lspConfiguration");
    assert_eq!(active["params"]["configuration"]["target"], "wasm32-emscripten", "{active}");
    assert_eq!(active["params"]["configuration"]["features"], json!(["editor"]), "{active}");
    let hover =
        |editor: &mut Lsp, line, character| {
            editor.request("textDocument/hover", json!({
        "textDocument": {"uri": uri}, "position": {"line": line, "character": character},
    }))
        };
    let changed = hover(&mut following, 5, 25);
    assert!(
        changed["result"]["contents"]["value"]
            .as_str()
            .is_some_and(|text| text.contains("selected() -> i32")),
        "{changed}"
    );
    let changed = hover(&mut following, 6, 21);
    assert!(
        changed["result"]["contents"]["value"]
            .as_str()
            .is_some_and(|text| text.contains("live_edit: i32")),
        "{changed}"
    );
    let unchanged = hover(&mut pinned, 5, 24);
    assert!(
        unchanged["result"]["contents"]["value"]
            .as_str()
            .is_some_and(|text| text.contains("selected() -> str")),
        "{unchanged}"
    );

    std::fs::write(p.root.join(".ebe/lsp-selection.json"), b"invalid JSON").unwrap();
    let failure = following.wait_for("window/logMessage");
    assert!(failure["params"]["message"].as_str().unwrap().contains("keeping"), "{failure}");
    let still_active = hover(&mut following, 5, 25);
    assert!(
        still_active["result"]["contents"]["value"]
            .as_str()
            .is_some_and(|text| text.contains("selected() -> i32")),
        "{still_active}"
    );

    // A valid selection whose daemon cannot start also leaves the editor connected.
    let other = Project::new("blocked-config");
    let checked = Command::new(EBE)
        .args(["check", "--target", "ios"])
        .current_dir(&other.root)
        .output()
        .unwrap();
    assert!(checked.status.success(), "{}", String::from_utf8_lossy(&checked.stderr));
    let instance = std::fs::read_dir(other.root.join(".ebe/builds"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name();
    let obstacle = p.root.join(".ebe/builds").join(instance);
    std::fs::write(&obstacle, b"cannot create daemon state here").unwrap();
    let selected =
        Command::new(EBE).args(["lsp", "select", "ios"]).current_dir(&p.root).output().unwrap();
    assert!(selected.status.success(), "{}", String::from_utf8_lossy(&selected.stderr));
    let failure = following.wait_for("window/logMessage");
    assert!(
        failure["params"]["message"].as_str().unwrap().contains("cannot connect to ios"),
        "{failure}"
    );
    let unchanged = hover(&mut following, 5, 25);
    assert!(
        unchanged["result"]["contents"]["value"]
            .as_str()
            .is_some_and(|text| text.contains("selected() -> i32")),
        "{unchanged}"
    );
    std::fs::remove_file(obstacle).unwrap();

    for editor in [&mut following, &mut pinned] {
        assert!(editor.request("shutdown", Value::Null).get("error").is_none());
        editor.send(json!({"jsonrpc": "2.0", "method": "exit"}));
        assert!(editor.child.wait().unwrap().success());
    }
}

#[test]
fn quick_fixes_come_as_code_actions() {
    let p = Project::new("fixes");
    let uri = file_uri(&p.root.join("src").join("main.ebe"));
    let mut lsp = Lsp::start(&p.root);
    let init = lsp.request(
        "initialize",
        json!({"processId": null, "rootUri": file_uri(&p.root), "capabilities": {}}),
    );
    assert_eq!(
        init["result"]["capabilities"]["codeActionProvider"]["codeActionKinds"],
        json!(["quickfix", "refactor.rewrite", "source.organizeImports"])
    );
    assert_eq!(
        init["result"]["capabilities"]["executeCommandProvider"]["commands"],
        json!(["ebe.fetch"])
    );
    lsp.notify("initialized", json!({}));
    let text = "fn main() {\n    let x = 1;\n    x = 2;\n    println(\"{}\", x);\n}\n";
    lsp.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": text}}),
    );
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
fn prepare_rename_type_definition_auto_import_and_organize_imports() {
    let p = Project::new("editing-tools");
    for (package, definition) in [
        ("alpha", "pub struct Alpha { pub n: i32 }"),
        ("zoo", "pub struct Zulu {}"),
        ("tools", "pub struct Fork {}\nstruct ForkPrivate {}"),
        ("beta", "pub struct Beta {}"),
        ("delta", "pub struct Delta {}"),
    ] {
        let dir = p.root.join("src").join(package);
        std::fs::create_dir(dir.clone()).unwrap();
        std::fs::write(dir.join("lib.ebe"), definition).unwrap();
    }
    let text = concat!(
        "use zoo::Zulu;\n",
        "use alpha::Alpha;\n",
        "\n",
        "// keep with Delta\n",
        "use delta::Delta;\n",
        "use beta::Beta; // keep with Beta\n",
        "fn main() {\n",
        "    let item = Alpha { n: 1 };\n",
        "    let fork = Fo;\n",
        "    println(\"{}\", item.n);\n",
        "}\n",
        "#[cfg(arch = \"aarch64\")]\n",
        "use zoo::Zulu as PlatformZulu;\n",
        "use alpha::Alpha as OtherAlpha;\n",
    );
    let uri = file_uri(&p.root.join("src/main.ebe"));
    let mut lsp = Lsp::start(&p.root);
    let init = lsp.request("initialize", json!({
        "rootUri": file_uri(&p.root), "capabilities": {"textDocument": {"rename": {"prepareSupport": true}}}
    }));
    assert_eq!(init["result"]["capabilities"]["renameProvider"]["prepareProvider"], true);
    assert_eq!(init["result"]["capabilities"]["typeDefinitionProvider"], true);
    lsp.notify("initialized", json!({}));
    lsp.notify(
        "textDocument/didOpen",
        json!({
            "textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": text}
        }),
    );
    let at = |line, character| json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}});
    let rename = lsp.request("textDocument/prepareRename", at(7, 9));
    assert_eq!(
        rename["result"],
        json!({
            "start": {"line": 7, "character": 8}, "end": {"line": 7, "character": 12}
        }),
        "{rename}"
    );
    assert_eq!(lsp.request("textDocument/prepareRename", at(6, 1))["result"], Value::Null);
    let target = lsp.request("textDocument/typeDefinition", at(7, 9));
    assert_eq!(target["result"]["uri"], file_uri(&p.root.join("src/alpha/lib.ebe")), "{target}");
    let completions = lsp.request("textDocument/completion", at(8, 17));
    let items = completions["result"].as_array().unwrap_or_else(|| panic!("{completions}"));
    let fork =
        items.iter().find(|item| item["label"] == "Fork").unwrap_or_else(|| panic!("{items:?}"));
    assert_eq!(fork["additionalTextEdits"][0]["newText"], "use tools::Fork;\n");
    assert!(items.iter().all(|item| item["label"] != "ForkPrivate"));

    let actions =
        |lsp: &mut Lsp, only| {
            lsp.request("textDocument/codeAction", json!({
        "textDocument": {"uri": uri},
        "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}},
        "context": {"diagnostics": [], "only": [only]}
    }))
        };
    assert_eq!(actions(&mut lsp, "refactor")["result"], json!([]));
    let organize = actions(&mut lsp, "source");
    assert_eq!(organize["result"][0]["kind"], "source.organizeImports");
    let edits = organize["result"][0]["edit"]["changes"][&uri]
        .as_array()
        .unwrap_or_else(|| panic!("{organize}"));
    assert_eq!(edits.len(), 2);
    assert_eq!(edits[0]["newText"], "use alpha::Alpha;");
    assert_eq!(edits[1]["newText"], "use zoo::Zulu;");
    assert_eq!(edits[1]["range"]["start"]["line"], 1);
}

#[test]
fn inlay_hints_show_types_and_parameter_names() {
    let p = Project::new("hints");
    let uri = file_uri(&p.root.join("src").join("main.ebe"));
    let mut lsp = Lsp::start(&p.root);
    let init = lsp.request(
        "initialize",
        json!({"processId": null, "rootUri": file_uri(&p.root), "capabilities": {}}),
    );
    assert_eq!(init["result"]["capabilities"]["inlayHintProvider"], true);
    lsp.notify("initialized", json!({}));
    let text = "fn area(width: i32, height: i32) -> i32 { width * height }\n\nfn main() {\n    let a = area(2, 3);\n    println(\"{}\", a);\n}\n";
    lsp.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": text}}),
    );
    let range = json!({"start": {"line": 0, "character": 0}, "end": {"line": 6, "character": 0}});
    let hints = lsp
        .request("textDocument/inlayHint", json!({"textDocument": {"uri": uri}, "range": range}));
    let hints = hints["result"].as_array().unwrap();
    let labels: Vec<&str> = hints.iter().map(|h| h["label"].as_str().unwrap()).collect();
    assert_eq!(labels, [": i32", "width:", "height:"]);
    assert_eq!(hints[0]["position"], json!({"line": 3, "character": 9}));
    assert_eq!(hints[0]["kind"], 1);
    assert_eq!(hints[1]["kind"], 2);
}

#[test]
fn a_hover_on_a_type_shows_its_layout() {
    let p = Project::new("layouts");
    let uri = file_uri(&p.root.join("src").join("main.ebe"));
    let mut lsp = Lsp::start(&p.root);
    lsp.request(
        "initialize",
        json!({"processId": null, "rootUri": file_uri(&p.root), "capabilities": {}}),
    );
    lsp.notify("initialized", json!({}));
    let text = "struct Sample { flag: bool, total: u64, small: u8 }\n\nfn main() {\n    let s = Sample { flag: true, total: 1, small: 2 };\n    println(\"{}\", s.total);\n}\n";
    lsp.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": text}}),
    );
    // the diagnostics come once the document is checked: taken before any request, whose
    // wait for its reply lets notifications go by
    let published = loop {
        let published = lsp.wait_for("textDocument/publishDiagnostics");
        if published["params"]["diagnostics"] != json!([]) {
            break published;
        }
    };
    let mut hover = |line: u32, character: u32| {
        let reply = lsp.request("textDocument/hover", json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}}));
        reply["result"]["contents"]["value"]
            .as_str()
            .unwrap_or_else(|| panic!("{reply}"))
            .to_string()
    };
    assert_eq!(
        hover(0, 9),
        "```ebe\nstruct Sample {  // size 24, align 8\n    flag: bool,  // offset 0, size 1\n                 // 7 bytes padding\n    total: u64,  // offset 8, size 8\n    small: u8,   // offset 16, size 1\n                 // 7 bytes padding\n}\n```\n\nsize 24, align 8, padding 14 (58%)\n\nreorder to 16 bytes: total, flag, small"
    );
    assert_eq!(hover(3, 8), "```ebe\nlet s: Sample  // size 24, align 8\n```");
    assert_eq!(hover(4, 21), "```ebe\ntotal: u64  // offset 8, size 8, align 8\n```");

    // the padding is warned about, and the warning has a fix
    let warning = &published["params"]["diagnostics"][0];
    assert_eq!(warning["code"], "avoidable-padding", "{published}");
    assert_eq!(warning["severity"], 2);
    assert_eq!(warning["range"]["start"], json!({"line": 0, "character": 7}));
    assert_eq!(warning["data"]["items"], json!(["total", "flag", "small"]));
    let mut actions = |only: Value| {
        let mut context = json!({"diagnostics": []});
        if !only.is_null() {
            context["only"] = only;
        }
        let range =
            json!({"start": {"line": 0, "character": 9}, "end": {"line": 0, "character": 9}});
        lsp.request(
            "textDocument/codeAction",
            json!({"textDocument": {"uri": uri}, "range": range, "context": context}),
        )
    };
    let listed = actions(Value::Null);
    let action = &listed["result"][0];
    assert_eq!(action["title"], "Reorder fields to save 8 bytes (24 → 16)", "{listed}");
    assert_eq!(action["kind"], "quickfix");
    assert_eq!(action["isPreferred"], Value::Null);
    assert_eq!(action["diagnostics"][0]["message"], warning["message"]);
    let edit = &action["edit"]["changes"][uri.as_str()][0];
    assert_eq!(edit["newText"], "{ total: u64, flag: bool, small: u8 }");
    assert_eq!(
        edit["range"],
        json!({"start": {"line": 0, "character": 14}, "end": {"line": 0, "character": 51}})
    );
    // it is the fix of a warning here, and not a refactoring
    assert_eq!(actions(json!(["refactor"]))["result"], json!([]));
    assert_eq!(actions(json!(["quickfix"]))["result"], listed["result"]);

    // the whole description, for an editor to draw: of a type's name, and of what has a type
    let mut layout = |line: u32, character: u32| {
        lsp.request("ebe/typeLayout", json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}}))
    };
    let described = layout(0, 9);
    let sample = &described["result"];
    assert_eq!(
        (&sample["name"], &sample["kind"], &sample["size"], &sample["align"]),
        (&json!("Sample"), &json!("struct"), &json!(24), &json!(8)),
        "{described}"
    );
    assert_eq!(sample["status"], json!({"state": "known"}));
    assert_eq!(
        sample["fields"][1],
        json!({"name": "total", "ty": "u64", "offset": 8, "size": 8, "align": 8})
    );
    assert_eq!(sample["padding"]["holes"][0], json!({"after": "flag", "offset": 1, "size": 7}));
    assert_eq!(sample["best_order"], json!({"fields": ["total", "flag", "small"], "size": 16}));
    assert_eq!(layout(3, 8)["result"]["name"], "Sample");
    assert_eq!(layout(4, 21)["result"]["name"], "u64");
    assert_eq!(layout(2, 1)["result"], Value::Null);
}

#[test]
fn navigation_requests() {
    let p = Project::new("navigation");
    let uri = file_uri(&p.root.join("src").join("main.ebe"));
    let text = "trait Area {\n    fn area(&self) -> f64;\n}\n\nstruct Square { side: f64 }\n\nimpl Area for Square {\n    fn area(&self) -> f64 { self.side }\n}\n\nfn main() {\n    let s = Square { side: 2.0 };\n    println(\"{}\", s.area());\n}\n";
    std::fs::write(p.root.join("src").join("main.ebe"), text).unwrap();
    let mut lsp = Lsp::start(&p.root);
    let init = lsp.request(
        "initialize",
        json!({"processId": null, "rootUri": file_uri(&p.root), "capabilities": {}}),
    );
    let caps = &init["result"]["capabilities"];
    for cap in [
        "workspaceSymbolProvider",
        "implementationProvider",
        "documentHighlightProvider",
        "foldingRangeProvider",
        "selectionRangeProvider",
    ] {
        assert_eq!(caps[cap], true, "{cap}");
    }
    lsp.notify("initialized", json!({}));
    lsp.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": text}}),
    );
    let symbols = lsp.request("workspace/symbol", json!({"query": "squ"}));
    assert_eq!(symbols["result"][0]["name"], "Square");
    assert_eq!(
        symbols["result"][0]["location"]["range"]["start"],
        json!({"line": 4, "character": 7})
    );
    let impls = lsp.request(
        "textDocument/implementation",
        json!({"textDocument": {"uri": uri}, "position": {"line": 0, "character": 7}}),
    );
    assert_eq!(impls["result"][0]["range"]["start"]["line"], 6);
    let marks = lsp.request(
        "textDocument/documentHighlight",
        json!({"textDocument": {"uri": uri}, "position": {"line": 11, "character": 8}}),
    );
    assert_eq!(marks["result"].as_array().unwrap().len(), 2);
    assert_eq!(marks["result"][0]["kind"], 3);
    let folds = lsp.request("textDocument/foldingRange", json!({"textDocument": {"uri": uri}}));
    assert!(
        folds["result"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["startLine"] == 10 && f["endLine"] == 13)
    );
    let ranges = lsp.request(
        "textDocument/selectionRange",
        json!({"textDocument": {"uri": uri}, "positions": [{"line": 7, "character": 34}]}),
    );
    assert_eq!(
        ranges["result"][0]["range"],
        json!({"start": {"line": 7, "character": 33}, "end": {"line": 7, "character": 37}})
    );
    assert_eq!(
        ranges["result"][0]["parent"]["range"]["start"],
        json!({"line": 7, "character": 28})
    );
}

/// What a client that has the commands of the lenses and of the fetch quick fix says so
/// with, as the VS Code extension does.
fn client_options() -> Value {
    json!({
        "clientCommands": ["ebe.runTest", "ebe.debugTest", "ebe.runExample", "ebe.runDocTest", "ebe.fetchDependencies"],
        "codicons": true,
    })
}

const MISSING_DEPENDENCY: &str =
    "\n[dependencies]\nabsent = { git = \"https://example.invalid/absent.git\", tag = \"v1\" }\n";

/// The fetch quick fix on the first line of the manifest's diagnostic, once it is there.
fn fetch_fix(lsp: &mut Lsp, root: &Path) -> Value {
    let uri = file_uri(&root.join("ebe.toml"));
    let range = loop {
        let message = lsp.wait_for("textDocument/publishDiagnostics");
        if message["params"]["uri"] == uri
            && !message["params"]["diagnostics"].as_array().unwrap().is_empty()
        {
            break message["params"]["diagnostics"][0]["range"].clone();
        }
    };
    let actions = lsp.request(
        "textDocument/codeAction",
        json!({
            "textDocument": {"uri": uri}, "range": range, "context": {"diagnostics": []},
        }),
    );
    actions["result"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["title"] == "Fetch the git dependencies")
        .unwrap_or_else(|| panic!("no fetch fix in {actions}"))
        .clone()
}

#[test]
fn commands_of_the_client_are_used_only_when_it_says_it_has_them() {
    let p = Project::new("client-commands");
    let test_file = p.root.join("src").join("main_test.ebe");
    let text = "#[test]\nfn adds() {\n    assert_eq(1 + 1, 2);\n}\n";
    std::fs::write(&test_file, text).unwrap();
    let manifest = std::fs::read_to_string(p.root.join("ebe.toml")).unwrap();
    std::fs::write(p.root.join("ebe.toml"), format!("{manifest}{MISSING_DEPENDENCY}")).unwrap();
    // the dependency is not fetched, and the server is not to try (`--offline`)
    let uri = file_uri(&test_file);
    let open =
        json!({"textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": text}});

    // a client that says nothing: no lenses, whose commands only an extension has, and the
    // one command the server runs itself, which the quick fix names
    let mut lsp = Lsp::start_with(&p.root, &["--offline"]);
    let init = lsp.request(
        "initialize",
        json!({"processId": null, "rootUri": file_uri(&p.root), "capabilities": {}}),
    );
    let caps = &init["result"]["capabilities"];
    assert_eq!(caps["executeCommandProvider"]["commands"], json!(["ebe.fetch"]));
    assert!(caps.get("codeLensProvider").is_none(), "{caps}");
    // the type hierarchy is offered where clients look for it
    assert_eq!(caps["typeHierarchyProvider"], true);
    assert!(caps.get("experimental").is_none(), "{caps}");
    lsp.notify("initialized", json!({}));
    lsp.notify("textDocument/didOpen", open.clone());
    let lenses = lsp.request("textDocument/codeLens", json!({"textDocument": {"uri": uri}}));
    assert_eq!(lenses["result"].as_array().map(Vec::len).unwrap_or(0), 0, "{lenses}");
    let fix = fetch_fix(&mut lsp, &p.root);
    assert_eq!(fix["command"]["command"], "ebe.fetch");
    assert!(fix["command"].get("arguments").is_none(), "{fix}");
    lsp.request("shutdown", Value::Null);
    lsp.notify("exit", Value::Null);
    lsp.child.wait().unwrap();

    // a client with the commands: the server registers none, so that a second server in
    // the same editor does not register the same command again, and the fix says which
    // project it is for
    let mut lsp = Lsp::start_with(&p.root, &["--offline"]);
    let init = lsp.request("initialize", json!({
        "processId": null, "rootUri": file_uri(&p.root), "capabilities": {}, "initializationOptions": client_options(),
    }));
    let caps = &init["result"]["capabilities"];
    assert!(caps.get("executeCommandProvider").is_none(), "{caps}");
    assert_eq!(caps["codeLensProvider"]["resolveProvider"], false);
    lsp.notify("initialized", json!({}));
    lsp.notify("textDocument/didOpen", open.clone());
    let lenses = lsp.request("textDocument/codeLens", json!({"textDocument": {"uri": uri}}));
    assert_eq!(lenses["result"][0]["command"]["title"], "$(play) Run test");
    let fix = fetch_fix(&mut lsp, &p.root);
    assert_eq!(fix["command"]["command"], "ebe.fetchDependencies");
    assert_eq!(fix["command"]["arguments"], json!([p.root.to_string_lossy()]));
    lsp.request("shutdown", Value::Null);
    lsp.notify("exit", Value::Null);
    lsp.child.wait().unwrap();

    // a client with some of the commands and no icon font
    let mut lsp = Lsp::start_with(&p.root, &["--offline"]);
    lsp.request(
        "initialize",
        json!({
            "processId": null, "rootUri": file_uri(&p.root), "capabilities": {},
            "initializationOptions": {"clientCommands": ["ebe.runTest"]},
        }),
    );
    lsp.notify("initialized", json!({}));
    lsp.notify("textDocument/didOpen", open);
    let lenses = lsp.request("textDocument/codeLens", json!({"textDocument": {"uri": uri}}));
    let lenses = lenses["result"].as_array().unwrap();
    assert_eq!(lenses.len(), 1, "{lenses:?}");
    assert_eq!(lenses[0]["command"]["title"], "Run test");
    assert_eq!(lenses[0]["command"]["command"], "ebe.runTest");
}

#[test]
fn completions_come_sorted_by_how_near_the_name_is() {
    let p = Project::new("completion-order");
    let uri = file_uri(&p.root.join("src").join("main.ebe"));
    let text = "struct Point { x: i32 }\n\nfn main() {\n    let origin = Point { x: 1 };\n    \n    println(\"{}\", origin.x);\n}\n";
    let mut lsp = Lsp::start(&p.root);
    lsp.request(
        "initialize",
        json!({"processId": null, "rootUri": file_uri(&p.root), "capabilities": {}}),
    );
    lsp.notify("initialized", json!({}));
    lsp.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": text}}),
    );
    let items = lsp.request(
        "textDocument/completion",
        json!({"textDocument": {"uri": uri}, "position": {"line": 4, "character": 4}}),
    );
    let items = items["result"].as_array().unwrap();
    let sort = |label: &str| {
        let item =
            items.iter().find(|i| i["label"] == label).unwrap_or_else(|| panic!("no {label}"));
        item["sortText"].as_str().unwrap().to_string()
    };
    // a variable, an item of the file, a name of the prelude, a keyword, a built-in function
    let order = [sort("origin"), sort("Point"), sort("Vec"), sort("while"), sort("println")];
    assert_eq!(order, ["0origin", "1Point", "2Vec", "3while", "4println"]);
    assert!(!items.iter().any(|i| i["label"].as_str().unwrap().starts_with("atomic_")));
}

const DISPATCH: &str = "\
trait Shape {
    fn area(&self) -> f64;
}

struct Circle { r: f64 }

struct Rect { w: f64, h: f64 }

impl Shape for Circle {
    fn area(&self) -> f64 { 3.0 * self.r * self.r }
}

impl Shape for Rect {
    fn area(&self) -> f64 { self.w * self.h }
}

struct Guard { id: i32 }

impl Drop for Guard {
    fn drop(&mut self) { println(\"dropped {}\", self.id); }
}

static LIMIT: i32 = limit();

fn limit() -> i32 { 3 }

fn twice(x: i32) -> i32 { x * 2 }

fn apply(f: fn(i32) -> i32, x: i32) -> i32 { f(x) }

fn total(items: &Vec<Box<dyn Shape>>) -> f64 {
    let mut sum = 0.0;
    for item in &items {
        sum += item.area();
    }
    sum
}

fn main() {
    let guard = Guard { id: 1 };
    let mut items: Vec<Box<dyn Shape>> = Vec::new();
    items.push(Box::new(Circle { r: 1.0 }));
    items.push(Box::new(Rect { w: 1.0, h: 2.0 }));
    println(\"{} {} {} {}\", total(&items), apply(twice, 2), LIMIT, guard.id);
}
";

#[test]
fn a_trait_method_stands_for_its_impls_in_references_rename_and_calls() {
    let p = Project::new("dispatch");
    let main = p.root.join("src").join("main.ebe");
    std::fs::write(&main, DISPATCH).unwrap();
    let uri = file_uri(&main);
    let mut lsp = Lsp::start(&p.root);
    lsp.request(
        "initialize",
        json!({"processId": null, "rootUri": file_uri(&p.root), "capabilities": {}}),
    );
    lsp.notify("initialized", json!({}));
    lsp.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": DISPATCH}}),
    );
    let line_of = |needle: &str| DISPATCH.lines().position(|l| l.contains(needle)).unwrap() as u64;
    let at = |needle: &str, nth: usize, into: usize| {
        let (line, text) =
            DISPATCH.lines().enumerate().filter(|(_, l)| l.contains(needle)).nth(nth).unwrap();
        json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": text.find(needle).unwrap() + into}})
    };

    // references of the trait's method: its declaration, both impls and the call
    let mut params = at("fn area", 0, 4);
    params["context"] = json!({"includeDeclaration": true});
    let refs = lsp.request("textDocument/references", params);
    let mut lines: Vec<u64> = refs["result"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["range"]["start"]["line"].as_u64().unwrap())
        .collect();
    lines.sort();
    assert_eq!(lines, [1, 9, 13, line_of("item.area()")]);

    // renaming it from an impl renames all four, and is offered
    let prepared = lsp.request("textDocument/prepareRename", at("fn area", 1, 4));
    assert!(prepared["result"].is_object(), "{prepared}");
    let mut params = at("fn area", 1, 4);
    params["newName"] = json!("surface");
    let edit = lsp.request("textDocument/rename", params);
    let edits = edit["result"]["changes"][&uri].as_array().unwrap_or_else(|| panic!("{edit}"));
    let mut lines: Vec<u64> =
        edits.iter().map(|e| e["range"]["start"]["line"].as_u64().unwrap()).collect();
    lines.sort();
    assert_eq!(lines, [1, 9, 13, line_of("item.area()")]);
    assert!(edits.iter().all(|e| e["newText"] == "surface"));

    // the calls: one through a `dyn` value is a call of the trait's method, which leads on
    // to the methods of the impls, each named with its type
    let mut calls = |needle: &str| -> (String, Vec<String>, Vec<String>) {
        let items = lsp.request("textDocument/prepareCallHierarchy", at(needle, 0, 4));
        let item = items["result"][0].clone();
        let names = |reply: Value, end: &str| -> Vec<String> {
            reply["result"]
                .as_array()
                .map(|calls| {
                    calls.iter().map(|c| c[end]["name"].as_str().unwrap().to_string()).collect()
                })
                .unwrap_or_default()
        };
        let incoming =
            names(lsp.request("callHierarchy/incomingCalls", json!({"item": item})), "from");
        let outgoing =
            names(lsp.request("callHierarchy/outgoingCalls", json!({"item": item})), "to");
        (item["name"].as_str().unwrap().to_string(), incoming, outgoing)
    };
    assert_eq!(
        calls("fn total"),
        ("total".into(), vec!["main".into()], vec!["Shape::area".into()])
    );
    assert_eq!(
        calls("fn area"),
        (
            "Shape::area".into(),
            vec!["total".into()],
            vec!["Circle::Shape::area".into(), "Rect::Shape::area".into()]
        )
    );
    // what is no call is not shown as one: the destructor that runs when `guard` is
    // dropped, the function that is passed as a value, the static that is read
    assert_eq!(calls("fn main"), ("main".into(), vec![], vec!["apply".into(), "total".into()]));
    assert_eq!(calls("fn drop").1, [""; 0]);
    assert_eq!(calls("fn twice").1, [""; 0]);
}

#[test]
fn a_manifest_that_cannot_be_read_is_reported_by_a_server_that_starts() {
    let p = Project::new("broken-manifest");
    let manifest = p.root.join("ebe.toml");
    let good = std::fs::read_to_string(&manifest).unwrap();
    let main = p.root.join("src").join("main.ebe");
    let text = "fn main() {\n    let n: str = 1;\n}\n";
    std::fs::write(&main, text).unwrap();
    // no daemon serves the project yet, and none can be started for a build
    let _ = Command::new(EBE).args(["daemon", "stop"]).current_dir(&p.root).output();
    std::fs::write(&manifest, "[package\nname = \"demo\"\n").unwrap();
    let check = Command::new(EBE).arg("check").current_dir(&p.root).output().unwrap();
    assert!(!check.status.success());

    let mut lsp = Lsp::start(&p.root);
    let init = lsp.request(
        "initialize",
        json!({"processId": null, "rootUri": file_uri(&p.root), "capabilities": {}}),
    );
    assert_eq!(init["result"]["capabilities"]["hoverProvider"], true, "{init}");
    lsp.notify("initialized", json!({}));
    lsp.notify("textDocument/didOpen", json!({"textDocument": {"uri": file_uri(&main), "languageId": "ebe", "version": 1, "text": text}}));
    let mut diagnostics = |of: &Path, empty: bool| loop {
        let message = lsp.wait_for("textDocument/publishDiagnostics");
        let found = message["params"]["diagnostics"].as_array().unwrap();
        if message["params"]["uri"] == file_uri(of) && found.is_empty() == empty {
            break found.clone();
        }
    };
    // what is wrong, in one line, where it is: line 1, column 9
    let found = diagnostics(&manifest, false);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["range"]["start"], json!({"line": 0, "character": 8}));
    let message = found[0]["message"].as_str().unwrap();
    assert!(
        message.ends_with("unclosed table, expected `]`") && !message.contains('\n'),
        "{message}"
    );
    // the sources are served meanwhile
    let found = diagnostics(&main, false);
    assert!(found[0]["message"].as_str().unwrap().contains("mismatched types"), "{found:?}");

    // and the manifest put right is taken up without a restart
    std::fs::write(&manifest, good).unwrap();
    diagnostics(&manifest, true);
    let hover = lsp.request(
        "textDocument/hover",
        json!({"textDocument": {"uri": file_uri(&main)}, "position": {"line": 1, "character": 8}}),
    );
    assert!(
        hover["result"]["contents"]["value"].as_str().unwrap().contains("let n: str"),
        "{hover}"
    );
}

#[test]
fn outside_a_project_the_server_starts_and_says_so() {
    let base = std::env::temp_dir().join(format!("ebe-lsp-{}-no-project", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    std::fs::write(base.join("loose.ebe"), "fn main() {}\n").unwrap();
    let mut lsp = Lsp::start(&base);
    let init = lsp.request(
        "initialize",
        json!({"processId": null, "rootUri": file_uri(&base), "capabilities": {}}),
    );
    assert_eq!(init["result"]["capabilities"], json!({}), "{init}");
    lsp.notify("initialized", json!({}));
    let shown = lsp.wait_for("window/showMessage");
    assert!(
        shown["params"]["message"].as_str().unwrap().contains("no `ebe.toml` found"),
        "{shown}"
    );
    let hover = lsp.request("textDocument/hover", json!({
        "textDocument": {"uri": file_uri(&base.join("loose.ebe"))}, "position": {"line": 0, "character": 4},
    }));
    assert_eq!(hover["error"]["code"], -32601, "{hover}");
    assert_eq!(lsp.request("shutdown", Value::Null)["result"], Value::Null);
    lsp.notify("exit", Value::Null);
    assert!(lsp.child.wait().unwrap().success());
    // nothing of a project was made
    assert!(!base.join(".ebe").exists());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn tests_get_lenses_to_run_and_debug_them() {
    let p = Project::new("lenses");
    let test_file = p.root.join("src").join("main_test.ebe");
    let text =
        "#[test]\nfn adds() {\n    assert_eq(1 + 1, 2);\n}\n\n#[test(ignore)]\nfn slow() {}\n";
    std::fs::write(&test_file, text).unwrap();
    let uri = file_uri(&test_file);
    let mut lsp = Lsp::start(&p.root);
    let init = lsp.request("initialize", json!({
        "processId": null, "rootUri": file_uri(&p.root), "capabilities": {}, "initializationOptions": client_options(),
    }));
    assert_eq!(init["result"]["capabilities"]["codeLensProvider"]["resolveProvider"], false);
    lsp.notify("initialized", json!({}));
    lsp.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": text}}),
    );
    let lenses = lsp.request("textDocument/codeLens", json!({"textDocument": {"uri": uri}}));
    let lenses = lenses["result"].as_array().unwrap();
    let commands: Vec<(&str, &str, u64)> = lenses
        .iter()
        .map(|l| {
            (
                l["command"]["command"].as_str().unwrap(),
                l["command"]["arguments"][1].as_str().unwrap(),
                l["range"]["start"]["line"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        commands,
        [
            ("ebe.runTest", "adds", 1),
            ("ebe.debugTest", "adds", 1),
            ("ebe.runTest", "slow", 6),
            ("ebe.debugTest", "slow", 6)
        ]
    );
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
        if message["method"] == "textDocument/publishDiagnostics" && message["params"]["uri"] == uri
        {
            let text = message["params"]["diagnostics"].to_string();
            if text.contains("is not UTF-8") == broken {
                break;
            }
        }
    };
    // the file has been checked, and the included file read, once the server can say what
    // the path in the call is
    let hover = lsp.request(
        "textDocument/hover",
        json!({
            "textDocument": {"uri": uri}, "position": {"line": 0, "character": 40}
        }),
    );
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

#[test]
fn examples_and_doc_examples_get_lenses_to_run_them() {
    let p = Project::new("example-lenses");
    std::fs::create_dir_all(p.root.join("src/geo")).unwrap();
    std::fs::create_dir_all(p.root.join("examples")).unwrap();
    let geo = p.root.join("src/geo/geo.ebe");
    let geo_text = "/// Half way.\n///\n/// ```\n/// demo::geo::middle(2, 4) // => 3\n/// ```\n///\n/// ```ignore\n/// not code\n/// ```\npub fn middle(a: i32, b: i32) -> i32 { (a + b) / 2 }\n";
    std::fs::write(&geo, geo_text).unwrap();
    let hello = p.root.join("examples/hello.ebe");
    let hello_text = "use demo::geo;\n\nfn main() {\n    println(\"{}\", geo::middle(1, 3));\n}\n";
    std::fs::write(&hello, hello_text).unwrap();
    let mut lsp = Lsp::start(&p.root);
    lsp.request("initialize", json!({
        "processId": null, "rootUri": file_uri(&p.root), "capabilities": {}, "initializationOptions": client_options(),
    }));
    lsp.notify("initialized", json!({}));
    let mut lenses = |path: &std::path::Path, text: &str| -> Vec<(String, String, String, u64)> {
        let uri = file_uri(path);
        lsp.notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": text}}),
        );
        let lenses = lsp.request("textDocument/codeLens", json!({"textDocument": {"uri": uri}}));
        lenses["result"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| {
                (
                    l["command"]["title"].as_str().unwrap().to_string(),
                    l["command"]["command"].as_str().unwrap().to_string(),
                    l["command"]["arguments"][1].as_str().unwrap().to_string(),
                    l["range"]["start"]["line"].as_u64().unwrap(),
                )
            })
            .collect()
    };
    // the example's `main`, as `ebe run --example` names it
    assert_eq!(
        lenses(&hello, hello_text),
        [("$(play) Run example".into(), "ebe.runExample".into(), "hello".into(), 2)]
    );
    // the doc example at its opening fence, as `ebe test --doc --exact` names it; not the
    // `ignore` one
    assert_eq!(
        lenses(&geo, geo_text),
        [(
            "$(play) Run doc test".into(),
            "ebe.runDocTest".into(),
            "geo::doc_geo__geo_line_3".into(),
            2
        )]
    );
}
