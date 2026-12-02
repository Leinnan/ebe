//! End-to-end tests of the `ebe` binary: project creation, the daemon lifecycle, the
//! command-line clients and a scripted language-server session.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const EBE: &str = env!("CARGO_BIN_EXE_ebe");

struct Project {
    root: PathBuf,
}

impl Project {
    fn new(name: &str) -> Project {
        let base = std::env::temp_dir().join(format!("ebe-cli-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let out = Command::new(EBE).args(["new", "demo"]).current_dir(&base).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        Project { root: dunce::canonicalize(base.join("demo")).unwrap() }
    }

    fn ebe(&self, args: &[&str]) -> Output {
        Command::new(EBE)
            .args(args)
            .current_dir(&self.root)
            .env("EBE_DAEMON_IDLE_SECS", "600")
            .output()
            .unwrap()
    }

    fn write(&self, path: &str, text: &str) {
        let full = self.root.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        // Stage outside the project root and rename into place so a running `ebe watch`
        // never observes a truncated file mid-write.
        let staging = self.root.parent().unwrap().join(".write.tmp");
        std::fs::write(&staging, text).unwrap();
        std::fs::rename(&staging, &full).unwrap();
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = Command::new(EBE).args(["daemon", "stop"]).current_dir(&self.root).output();
        let _ = std::fs::remove_dir_all(self.root.parent().unwrap());
    }
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).to_string()
}


/// A `file://` address for a path, as an editor sends it: `file:///C:/x` on Windows.
fn file_uri(path: &std::path::Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if text.starts_with('/') { format!("file://{text}") } else { format!("file:///{text}") }
}

#[test]
fn new_run_check_fmt_and_daemon_lifecycle() {
    let p = Project::new("cli");
    assert!(stdout(&p.ebe(&["daemon", "status"])).contains("No daemon is running"));

    // the first command starts the daemon
    let out = p.ebe(&["run"]);
    assert_eq!(stdout(&out), "Hello, world!\n", "{}", stderr(&out));
    assert!(stdout(&p.ebe(&["daemon", "status"])).contains("serving"));
    // the cache belongs to this compiler build
    let builds: Vec<_> = std::fs::read_dir(p.root.join(".ebe/builds")).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(builds.len(), 1, "{builds:?}");
    assert!(builds[0].join("cache.redb").exists());

    // exit codes and arguments belong to the program
    p.write("src/main.ebe", "fn main() -> Result<(), str> {\n    Err(\"boom\")\n}\n");
    let out = p.ebe(&["run"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stderr(&out), "Error: boom\n");

    // diagnostics are rendered with source context
    p.write("src/main.ebe", "fn main() {\n    let x: i32 = true;\n}\n");
    let out = p.ebe(&["check"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("error: mismatched types: expected `i32`, found `bool`"), "{err}");
    assert!(err.replace('\\', "/").contains("--> src/main.ebe:2:18"), "{err}");
    assert!(err.contains("^^^^"), "{err}");
    assert!(!p.ebe(&["build"]).status.success());

    // formatting
    p.write("src/main.ebe", "fn main(){let x=1;println(\"{}\",x);}\n");
    let out = p.ebe(&["fmt", "--check"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stdout(&out).replace('\\', "/").contains("would reformat src/main.ebe"));
    assert!(stdout(&p.ebe(&["fmt"])).replace('\\', "/").contains("formatted src/main.ebe"));
    assert_eq!(
        std::fs::read_to_string(p.root.join("src/main.ebe")).unwrap(),
        "fn main() {\n    let x = 1;\n    println(\"{}\", x);\n}\n"
    );
    assert!(p.ebe(&["fmt", "--check"]).status.success());
    assert_eq!(stdout(&p.ebe(&["run"])), "1\n");

    // stopping and restarting keeps the cache
    assert!(stdout(&p.ebe(&["daemon", "stop"])).contains("Daemon stopped"));
    let deadline = Instant::now() + Duration::from_secs(5);
    while stdout(&p.ebe(&["daemon", "status"])).contains("serving") {
        assert!(Instant::now() < deadline, "daemon did not stop");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(stdout(&p.ebe(&["run"])), "1\n");
}

#[test]
fn selects_backend_and_profile_per_daemon_request() {
    let p = Project::new("backends");
    p.write(
        "src/main.ebe",
        r#"fn main(args: Vec<String>) { println("{}", args[1]); }"#,
    );
    let default = p.ebe(&["run", "--", "--release"]);
    assert!(default.status.success(), "{}", stderr(&default));
    assert_eq!(stdout(&default), "--release\n");
    assert!(p.root.join(format!(".ebe/build/demo{}", std::env::consts::EXE_SUFFIX)).is_file());

    let release = p.ebe(&["build", "--release"]);
    assert!(release.status.success(), "{}", stderr(&release));
    assert!(stdout(&release).replace('\\', "/").contains(".ebe/build-variants/release/cranelift/demo"));

    let llvm = p.ebe(&["run", "--release", "--backend", "llvm", "--", "--backend"]);
    if cfg!(feature = "llvm") {
        assert!(llvm.status.success(), "{}", stderr(&llvm));
        assert_eq!(stdout(&llvm), "--backend\n");
        assert!(p.root.join(format!(".ebe/build-variants/release/llvm/demo{}", std::env::consts::EXE_SUFFIX)).is_file());
    } else {
        assert!(!llvm.status.success());
        assert!(stderr(&llvm).contains("--features llvm"), "{}", stderr(&llvm));
    }

    let default = p.ebe(&["run", "plain", "--backend"]);
    assert!(default.status.success(), "{}", stderr(&default));
    assert_eq!(stdout(&default), "plain\n");
}

#[test]
fn idle_daemon_exits() {
    let p = Project::new("idle");
    let out = Command::new(EBE)
        .arg("check")
        .current_dir(&p.root)
        .env("EBE_DAEMON_IDLE_SECS", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    // Status requests count as activity, so wait without talking to the daemon.
    std::thread::sleep(Duration::from_millis(3500));
    assert!(stdout(&p.ebe(&["daemon", "status"])).contains("No daemon is running"));
}

#[test]
fn dependencies_and_native_code() {
    let p = Project::new("deps");
    let manifest = "[package]\nname = \"demo\"\n\n[dependencies]\nfast = { path = \"deps/fast\" }\n";
    p.write("ebe.toml", manifest);
    p.write("deps/fast/ebe.toml", "[package]\nname = \"fast\"\n\n[native]\nsources = [\"native/fast.c\"]\n");
    p.write("deps/fast/native/fast.c", "typedef struct { float x, y; } V2;\nfloat fast_dot(V2 a, V2 b) { return a.x * b.x + a.y * b.y; }\n");
    p.write(
        "deps/fast/src/fast.ebe",
        "#[copy]\npub struct V2 { pub x: f32, pub y: f32 }\n\nextern \"C\" {\n    fn fast_dot(a: V2, b: V2) -> f32;\n}\n\npub fn dot(a: V2, b: V2) -> f32 {\n    unchecked { fast_dot(a, b) }\n}\n",
    );
    let main = "use fast;\nuse fast::V2;\n\nfn main() {\n    println(\"{}\", fast::dot(V2 { x: 1.0, y: 2.0 }, V2 { x: 3.0, y: 4.0 }));\n}\n";
    p.write("src/main.ebe", main);

    // the first build compiles the dependency's C code and says so; the next one reuses it
    let out = p.ebe(&["run"]);
    assert_eq!(stdout(&out), "11.0\n", "{}", stderr(&out));
    assert!(stderr(&out).contains("compiled native library `fast` (1 file)"), "{}", stderr(&out));
    let out = p.ebe(&["run"]);
    assert_eq!(stdout(&out), "11.0\n");
    assert_eq!(stderr(&out), "");

    // formatting leaves the dependency alone
    p.write("deps/fast/src/extra.ebe", "pub fn untidy( ){}\n");
    assert!(p.ebe(&["fmt", "--check"]).status.success());

    // a broken manifest is reported against the manifest, by the running daemon
    p.write("ebe.toml", &manifest.replace("deps/fast", "deps/slow"));
    let out = p.ebe(&["build"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("error: dependency `fast`: directory `deps/slow` does not exist"), "{err}");
    assert!(err.contains("--> ebe.toml:1:1"), "{err}");
    p.write("ebe.toml", manifest);
    assert!(p.ebe(&["check"]).status.success());

    // the language server jumps into the dependency's own files
    let uri = file_uri(&p.root.join("src").join("main.ebe"));
    let mut lsp = Lsp::start(&p.root);
    lsp.request(
        "initialize",
        json!({"processId": null, "rootUri": file_uri(&p.root), "capabilities": {}}),
    );
    lsp.notify("initialized", json!({}));
    lsp.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": main}}),
    );
    let def = lsp.request(
        "textDocument/definition",
        json!({"textDocument": {"uri": uri}, "position": {"line": 4, "character": 25}}),
    );
    assert!(def["uri"].as_str().unwrap().ends_with("/deps/fast/src/fast.ebe"), "{def}");
    assert_eq!(def["range"]["start"], json!({"line": 7, "character": 7}));
    lsp.request("shutdown", Value::Null);
    lsp.notify("exit", Value::Null);
    drop(lsp.stdin);
    assert!(lsp.child.wait().unwrap().success());
}

// --- language server ------------------------------------------------------------------------

struct Lsp {
    child: Child,
    stdin: ChildStdin,
    incoming: Receiver<Value>,
    backlog: Vec<Value>,
    next_id: i64,
}

impl Lsp {
    fn start(root: &Path) -> Lsp {
        let mut child = Command::new(EBE)
            .arg("lsp")
            .current_dir(root)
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
        Lsp { child, stdin, incoming, backlog: Vec::new(), next_id: 0 }
    }

    fn send(&mut self, message: Value) {
        let body = message.to_string();
        write!(self.stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        self.stdin.flush().unwrap();
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let message = self.incoming.recv_timeout(Duration::from_secs(30)).expect("lsp reply");
            if message.get("id") == Some(&json!(id)) && message.get("method").is_none() {
                return message["result"].clone();
            }
            self.backlog.push(message);
        }
    }

    /// Wait for a `publishDiagnostics` notification matching the predicate.
    fn diagnostics(&mut self, uri: &str, accept: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let found = self.backlog.iter().position(|m| {
                m["method"] == "textDocument/publishDiagnostics"
                    && m["params"]["uri"] == uri
                    && accept(&m["params"]["diagnostics"])
            });
            if let Some(i) = found {
                return self.backlog.remove(i)["params"]["diagnostics"].clone();
            }
            assert!(Instant::now() < deadline, "timed out waiting for diagnostics");
            if let Ok(m) = self.incoming.recv_timeout(Duration::from_millis(100)) {
                self.backlog.push(m);
            }
        }
    }
}

const SOURCE: &str = "\
struct Point { x: i32, y: i32 }

fn dist(p: &Point) -> i32 {
    p.x + p.y
}

fn main() {
    let p = Point { x: 1, y: 2 };
    let n: bool = dist(&p);
    let v: Vec<i32> = Vec::new();
    println(\"{}\", v.len());
}
";

#[test]
fn language_server_session() {
    let p = Project::new("lsp");
    let uri = file_uri(&p.root.join("src").join("main.ebe"));
    let mut lsp = Lsp::start(&p.root);
    let init = lsp.request(
        "initialize",
        json!({"processId": null, "rootUri": file_uri(&p.root), "capabilities": {}}),
    );
    let caps = &init["capabilities"];
    assert_eq!(caps["hoverProvider"], true);
    assert_eq!(caps["definitionProvider"], true);
    assert_eq!(caps["documentFormattingProvider"], true);
    assert_eq!(caps["positionEncoding"], "utf-16");
    assert!(caps["semanticTokensProvider"]["legend"]["tokenTypes"].as_array().unwrap().len() > 10);
    lsp.notify("initialized", json!({}));

    // an unsaved buffer with a type error
    lsp.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": SOURCE}}),
    );
    let diags = lsp.diagnostics(&uri, |d| !d.as_array().unwrap().is_empty());
    assert_eq!(diags[0]["message"], "mismatched types: expected `bool`, found `i32`");
    assert_eq!(diags[0]["range"]["start"], json!({"line": 8, "character": 18}));

    // the command line keeps compiling what is on disk while the editor has unsaved changes
    let out = p.ebe(&["run"]);
    assert_eq!(stdout(&out), "Hello, world!\n", "{}", stderr(&out));

    let at = |line: u32, character: u32| {
        json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}})
    };
    let hover = lsp.request("textDocument/hover", at(8, 19));
    assert_eq!(hover["contents"]["value"], "```ebe\nfn dist(p: &Point) -> i32\n```");
    let hover = lsp.request("textDocument/hover", at(8, 25));
    assert_eq!(hover["contents"]["value"], "```ebe\nlet p: Point\n```");
    let hover = lsp.request("textDocument/hover", at(3, 6));
    assert_eq!(hover["contents"]["value"], "```ebe\nx: i32\n```");

    let def = lsp.request("textDocument/definition", at(8, 19));
    assert_eq!(def["uri"], uri);
    assert_eq!(def["range"]["start"], json!({"line": 2, "character": 3}));
    let def = lsp.request("textDocument/definition", at(9, 27));
    let core_file = def["uri"].as_str().unwrap();
    assert!(core_file.contains("/.ebe/builds/") && core_file.ends_with("/core/vec.ebe"), "{def}");

    let tokens = lsp.request("textDocument/semanticTokens/full", json!({"textDocument": {"uri": uri}}));
    let data = tokens["data"].as_array().unwrap();
    assert_eq!(data.len() % 5, 0);
    // `struct` keyword, then `Point` as a struct declaration
    assert_eq!(&data[..10], json!([0, 0, 6, 0, 0, 0, 7, 5, 6, 1]).as_array().unwrap().as_slice());

    // formatting returns one edit replacing the document
    let messy = SOURCE.replace("let p = Point { x: 1, y: 2 };", "let   p=Point{x:1,y:2};");
    lsp.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{"text": messy}]}),
    );
    let edits = lsp.request(
        "textDocument/formatting",
        json!({"textDocument": {"uri": uri}, "options": {"tabSize": 4, "insertSpaces": true}}),
    );
    assert_eq!(edits[0]["newText"], SOURCE);

    // fixing the error clears the diagnostics
    // (`_n`: an unused variable would leave a warning behind)
    let fixed = SOURCE.replace("let n: bool", "let _n: i32");
    lsp.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 3}, "contentChanges": [{"text": fixed}]}),
    );
    lsp.diagnostics(&uri, |d| d.as_array().unwrap().is_empty());

    // The server process must exit after shutdown + exit even while the editor keeps its end
    // of the pipe open (Zed waits for exactly that when it quits).
    lsp.send(json!({"jsonrpc": "2.0", "id": 9000, "method": "shutdown"}));
    lsp.send(json!({"jsonrpc": "2.0", "method": "exit"}));
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(status) = lsp.child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "`ebe lsp` did not exit after shutdown/exit");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success());
}

#[test]
fn check_and_build_report_json() {
    let p = Project::new("json");
    p.write("src/main.ebe", "fn main() {\n    let x = 1;\n    x = 2;\n}\n");
    let out = p.ebe(&["check", "--format", "json"]);
    assert!(!out.status.success());
    let lines: Vec<Value> = stdout(&out).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0]["type"], "diagnostic");
    assert_eq!(lines[0]["code"], "not-mut");
    assert_eq!(lines[0]["file"], "src/main.ebe");
    assert_eq!((lines[0]["span"]["line"].as_u64(), lines[0]["span"]["column"].as_u64()), (Some(3), Some(5)));
    assert_eq!(lines[1], json!({ "type": "result", "errors": 1, "warnings": 0, "output": null }));
    p.write("src/main.ebe", "fn main() {\n    let unused = 1;\n}\n");
    let out = p.ebe(&["build", "--message-format", "json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let lines: Vec<Value> = stdout(&out).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines[0]["code"], "unused-variable");
    assert_eq!(lines[1]["warnings"], 1);
    assert!(lines[1]["output"].as_str().is_some_and(|o| o.contains("json")), "{lines:?}");
}

#[test]
fn several_programs_build_together_and_run_one_by_one() {
    let p = Project::new("bins");
    p.write("ebe.toml", "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[bin.tool]\npackage = \"tool\"\n");
    p.write("src/tool/tool.ebe", "fn main() { println(\"tool ran\"); }\n");
    let built = p.ebe(&["build"]);
    assert!(built.status.success(), "{}", stderr(&built));
    let text = stdout(&built).replace('\\', "/");
    assert!(text.contains("Built .ebe/build/demo") && text.contains("Built .ebe/build/tool"), "{text}");
    let tool = p.ebe(&["run", "--bin", "tool"]);
    assert_eq!(stdout(&tool), "tool ran\n");
    let main = p.ebe(&["run"]);
    assert!(main.status.success(), "{}", stderr(&main));
    let only = p.ebe(&["build", "--bin", "tool"]);
    assert_eq!(stdout(&only).lines().count(), 1, "{}", stdout(&only));
}

#[test]
fn bundle_lays_out_the_programs_for_this_system() {
    let p = Project::new("bundle");
    let icon = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icon/ebe-icon-256.png");
    std::fs::copy(icon, p.root.join("icon.png")).unwrap();
    p.write("ebe.toml", "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[metadata]\nname = \"Demo\"\nicon = \"icon.png\"\nresources = [\"assets\"]\n");
    p.write("assets/hello.txt", "hello from the resources\n");
    p.write(
        "src/main.ebe",
        "use core::app;\nuse core::fs;\nfn main() { print(\"{}\", fs::read_to_string(app::resource_dir().unwrap().join(\"assets/hello.txt\")).unwrap()); }\n",
    );
    // the same path works under `ebe run`
    let ran = p.ebe(&["run"]);
    assert_eq!(stdout(&ran), "hello from the resources\n", "{}", stderr(&ran));
    let out = p.ebe(&["bundle"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out).replace('\\', "/");
    let (made, exe) = if cfg!(target_os = "macos") {
        assert!(text.contains("Bundled .ebe/bundle/macos/dev/Demo.app"), "{text}");
        let app = p.root.join(".ebe/bundle/macos/dev/Demo.app");
        (app.clone(), app.join("Contents/MacOS/demo"))
    } else if cfg!(windows) {
        let dir = p.root.join(".ebe/bundle/windows/dev/demo");
        (dir.clone(), dir.join("demo.exe"))
    } else {
        let tree = p.root.join(".ebe/bundle/linux/dev/demo");
        assert!(tree.join("share/applications/demo.desktop").is_file());
        (tree.clone(), tree.join("bin/demo"))
    };
    assert!(made.exists(), "{text}");
    // the bundled program finds its resources where the bundle put them, not in the project
    std::fs::write(p.root.join("assets/hello.txt"), "the project's copy\n").unwrap();
    let bundled = Command::new(&exe).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&bundled.stdout), "hello from the resources\n");
}

/// Lines of a stream, as they come, through a channel.
#[cfg(unix)]
fn lines_of(stream: impl Read + Send + 'static) -> Receiver<String> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    rx
}

/// Wait for a line containing `text`; every line seen meanwhile goes into `seen`. Generous:
/// the first build of a test compiles the core library, beside the other tests.
#[cfg(unix)]
fn wait_for(lines: &Receiver<String>, seen: &mut Vec<String>, text: &str) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match lines.recv_timeout(left) {
            Ok(line) => {
                let found = line.contains(text);
                seen.push(line);
                if found {
                    return;
                }
            }
            Err(_) => break,
        }
    }
    panic!("no line with {text:?}; saw:\n{}", seen.join("\n"));
}

/// Like `wait_for`, for a line the program prints, which may come before the watch's own
/// line about starting it: the two write to the same stream, in no fixed order.
#[cfg(unix)]
fn wait_for_program(lines: &Receiver<String>, seen: &mut Vec<String>, text: &str) {
    if !seen.iter().any(|line| line.contains(text)) {
        wait_for(lines, seen, text);
    }
}

#[cfg(unix)]
#[test]
fn watch_rebuilds_and_restarts_the_program() {
    let p = Project::new("watch");
    let program = |version: &str| {
        format!(
            "use core::time;\n\nfn main() {{\n    let mut i = 0;\n    while i < 600 {{\n        eprintln(\"tick {{}} {version}\", i);\n        time::sleep(time::Duration::from_millis(100));\n        i += 1;\n    }}\n}}\n"
        )
    };
    p.write("src/main.ebe", &program("first"));
    let mut watch = Command::new(EBE)
        .args(["watch"])
        .current_dir(&p.root)
        .env("EBE_DAEMON_IDLE_SECS", "600")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = lines_of(watch.stderr.take().unwrap());
    let mut seen = Vec::new();
    wait_for(&lines, &mut seen, "started demo");
    wait_for(&lines, &mut seen, "tick 1 first");

    // an edit is built and the new program takes the old one's place
    p.write("src/main.ebe", &program("second"));
    wait_for(&lines, &mut seen, "restarted demo");
    wait_for_program(&lines, &mut seen, "tick 0 second");

    // a broken edit leaves the program running
    p.write("src/main.ebe", "fn main( {\n");
    wait_for(&lines, &mut seen, "keeps running the last build");
    wait_for(&lines, &mut seen, "second");

    // a file that is no source of the program changes nothing
    p.write("src/main.ebe", &program("third"));
    wait_for(&lines, &mut seen, "restarted demo");
    wait_for_program(&lines, &mut seen, "tick 1 third");
    p.write("notes.txt", "not a source file\n");
    std::thread::sleep(Duration::from_millis(600));

    // a program that ends is started again by the next change
    p.write("src/main.ebe", "fn main() -> Result<(), String> {\n    Err(\"done\".to_string())\n}\n");
    wait_for(&lines, &mut seen, "exited with code 1; waiting for a change");
    p.write("src/main.ebe", &program("fourth"));
    wait_for(&lines, &mut seen, "started demo");
    wait_for_program(&lines, &mut seen, "tick 1 fourth");
    assert_eq!(seen.iter().filter(|l| l.contains("a file changed")).count(), 5, "{}", seen.join("\n"));

    // Ctrl-C stops the program along with the watch
    let pid = watch.id().to_string();
    assert!(Command::new("kill").args(["-INT", &pid]).status().unwrap().success());
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = watch.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "ebe watch did not stop");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "{status}");
    // the program's stderr was the watch's pipe: it is closed once the program is gone too
    let deadline = Instant::now() + Duration::from_secs(10);
    while lines.recv_timeout(Duration::from_secs(1)) != Err(std::sync::mpsc::RecvTimeoutError::Disconnected) {
        assert!(Instant::now() < deadline, "the program outlived ebe watch");
    }
}

#[cfg(unix)]
#[test]
fn watch_keeps_values_across_restarts() {
    let p = Project::new("watch-keep");
    let program = |fields: &str, made: &str, shown: &str| {
        format!(
            "use core::hot;\nuse core::time;\n\n#[reflect]\nstruct Game {{\n    score: i32,\n{fields}}}\n\nfn main() {{\n    let mut game = Game {{ score: 0{made} }};\n    loop {{\n        hot::keep(\"game\", &mut game);\n        game.score += 1;\n        eprintln(\"score {{}}{shown}\", game.score);\n        time::sleep(time::Duration::from_millis(50));\n    }}\n}}\n"
        )
    };
    p.write("src/main.ebe", &program("", "", ""));
    let mut watch = Command::new(EBE)
        .args(["watch"])
        .current_dir(&p.root)
        .env("EBE_DAEMON_IDLE_SECS", "600")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = lines_of(watch.stderr.take().unwrap());
    let mut seen = Vec::new();
    wait_for(&lines, &mut seen, "score 5");

    // a field added to the kept struct starts as the new build makes it; the rest goes on
    p.write("src/main.ebe", &program("    lives: i32,\n", ", lives: 3", " lives {}\", game.score, game.lives); //"));
    wait_for(&lines, &mut seen, "keeping game");
    wait_for_program(&lines, &mut seen, " lives 3");
    let score = seen.iter().find_map(|line| {
        line.strip_prefix("score ")?.strip_suffix(" lives 3")?.parse::<i32>().ok()
    });
    assert!(score.is_some_and(|score| score > 5), "{}", seen.join("\n"));

    let pid = watch.id().to_string();
    assert!(Command::new("kill").args(["-INT", &pid]).status().unwrap().success());
    assert!(watch.wait().unwrap().success());
    // the values kept for the program go with the watch
    let left: Vec<_> = std::fs::read_dir(p.root.join(".ebe/watch")).map(|d| d.flatten().collect()).unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
}

#[cfg(unix)]
#[test]
fn watch_hot_patches_the_running_program() {
    let p = Project::new("watch-hot");
    let program = |value: &str| {
        format!(
            "use core::time;\n\ntrait Shape {{\n    fn sides(&self) -> i32;\n}}\n\nstruct Square {{}}\n\nimpl Shape for Square {{\n    fn sides(&self) -> i32 {{\n        4\n    }}\n}}\n\nfn value() -> {value}\n\nfn main() {{\n    let shape: Box<dyn Shape> = Box::new(Square {{}});\n    let measure: fn() -> i32 = value;\n    let mut count = 0;\n    loop {{\n        count += 1;\n        eprintln(\"count {{}} value {{}} {{}} sides {{}}\", count, value(), measure(), shape.sides());\n        time::sleep(time::Duration::from_millis(50));\n    }}\n}}\n"
        )
    };
    p.write("src/main.ebe", &program("i32 {\n    1\n}"));
    let mut watch = Command::new(EBE)
        .args(["watch", "--hot"])
        .current_dir(&p.root)
        .env("EBE_DAEMON_IDLE_SECS", "600")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = lines_of(watch.stderr.take().unwrap());
    let mut seen = Vec::new();
    wait_for(&lines, &mut seen, "count 5 value 1 1 sides 4");

    // a function's new code reaches the running program: direct calls, a function pointer
    // taken before the patch, and a method through a table made before it
    p.write("src/main.ebe", &program("i32 {\n    2\n}").replace("        4\n", "        5\n"));
    wait_for(&lines, &mut seen, "patched demo: Square::sides, value");
    wait_for(&lines, &mut seen, "value 2 2 sides 5");
    let count = |line: &str| line.split(' ').nth(1).and_then(|n| n.parse::<i32>().ok()).unwrap_or(0);
    assert!(count(seen.last().unwrap()) > 5, "the program started again:\n{}", seen.join("\n"));
    assert!(!seen.iter().any(|l| l.contains("restarted")), "{}", seen.join("\n"));

    // what a patch cannot change starts the program again
    p.write("src/main.ebe", &program("i64 {\n    3\n}").replace("fn() -> i32", "fn() -> i64"));
    wait_for(&lines, &mut seen, "the signature of `value` changed; building demo whole");
    wait_for(&lines, &mut seen, "restarted demo");
    wait_for_program(&lines, &mut seen, "count 1 value 3 3 sides 4");

    let pid = watch.id().to_string();
    assert!(Command::new("kill").args(["-INT", &pid]).status().unwrap().success());
    assert!(watch.wait().unwrap().success());
}

#[test]
fn a_library_exports_functions_that_another_program_loads() {
    let lib = Project::new("dylib");
    lib.write("ebe.toml", "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[lib]\nkind = \"dynamic\"\nname = \"shapes\"\n");
    lib.write(
        "src/main.ebe",
        "#[export]\nfn shapes_area(w: f64, h: f64) -> f64 {\n    w * h\n}\n\n#[export(\"shapes_sides\")]\nfn sides(n: i32) -> i32 {\n    n * 2\n}\n",
    );
    let built = lib.ebe(&["build"]);
    assert!(built.status.success(), "{}", stderr(&built));
    let file = if cfg!(target_os = "macos") { "libshapes.dylib" } else if cfg!(windows) { "shapes.dll" } else { "libshapes.so" };
    assert!(stdout(&built).replace('\\', "/").contains(&format!("Built .ebe/build/{file}")), "{}", stdout(&built));
    let library = lib.root.join(".ebe/build").join(file).to_string_lossy().replace('\\', "/");

    let app = Project::new("dylib-user");
    app.write(
        "src/main.ebe",
        &format!(
            "use core::dylib::Library;\n\nfn main() {{\n    let library = Library::open(\"{library}\").unwrap();\n    let area = unchecked {{ library.symbol(\"shapes_area\").unwrap() as fn(f64, f64) -> f64 }};\n    let sides = unchecked {{ library.symbol(\"shapes_sides\").unwrap() as fn(i32) -> i32 }};\n    println(\"{{}} {{}}\", area(2.0, 3.5), sides(4));\n    assert(library.symbol(\"sides\").is_none());\n}}\n"
        ),
    );
    let ran = app.ebe(&["run"]);
    assert_eq!(stdout(&ran), "7.0 8\n", "{}", stderr(&ran));

    // what cannot be called from C is not exported
    lib.write("src/main.ebe", "#[export]\nfn named(text: String) -> i32 {\n    0\n}\n");
    let rejected = lib.ebe(&["build"]);
    assert!(stderr(&rejected).contains("`named` is exported for C, and a function called from C can only take"), "{}", stderr(&rejected));
}
