//! One editor connection that can be handed from one compiler daemon to another.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufReader, Write};
use std::net::Shutdown;
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tower_lsp::lsp_types::{
    DidChangeTextDocumentParams, DidCloseTextDocumentParams, DidOpenTextDocumentParams,
    TextDocumentItem, Url,
};

use crate::client::connect_as;
use crate::configuration::{Configuration, read_selection};
use crate::proto::Channel;
use crate::transport::StdStream;

const POLL: Duration = Duration::from_millis(500);
const IO_TIMEOUT: Duration = Duration::from_secs(5);

enum Event {
    Editor(Vec<u8>),
    EditorClosed,
    Daemon(u64, Vec<u8>),
    DaemonClosed(u64),
    Candidate(Configuration, Result<Candidate, String>),
}

struct Connection {
    generation: u64,
    writer: StdStream,
}

impl Connection {
    fn start(
        reader: BufReader<StdStream>,
        generation: u64,
        events: Sender<Event>,
    ) -> Result<Self, String> {
        let writer = reader.get_ref().try_clone().map_err(|error| error.to_string())?;
        std::thread::spawn(move || {
            let mut reader = reader;
            while let Some(body) = read_message(&mut reader) {
                if events.send(Event::Daemon(generation, body)).is_err() {
                    return;
                }
            }
            let _ = events.send(Event::DaemonClosed(generation));
        });
        Ok(Self { generation, writer })
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.writer.shutdown(Shutdown::Both);
    }
}

struct Candidate {
    reader: BufReader<StdStream>,
    initialized_reply: Option<Vec<u8>>,
}

impl Candidate {
    fn connect(
        root: &Path,
        config: &Configuration,
        initialize: Option<&Value>,
    ) -> Result<Self, String> {
        let stream = connect_as(root, config, Channel::Lsp, false)?;
        stream.set_write_timeout(Some(IO_TIMEOUT)).map_err(|error| error.to_string())?;
        stream.set_read_timeout(Some(IO_TIMEOUT)).map_err(|error| error.to_string())?;
        let mut reader = BufReader::new(stream);
        let mut initialized_reply = None;
        if let Some(initialize) = initialize {
            write_json(reader.get_mut(), initialize).map_err(|error| error.to_string())?;
            let reply =
                read_message(&mut reader).ok_or("the daemon closed during LSP initialization")?;
            let value: Value = serde_json::from_slice(&reply).map_err(|error| error.to_string())?;
            if value["id"] != initialize["id"] || value.get("result").is_none() {
                return Err("the daemon did not accept LSP initialization".into());
            }
            initialized_reply = Some(reply);
        }
        reader.get_ref().set_read_timeout(None).map_err(|error| error.to_string())?;
        Ok(Self { reader, initialized_reply })
    }

    fn replay(&mut self, editor: &Editor) -> std::io::Result<()> {
        if editor.initialized {
            write_json(self.reader.get_mut(), &notification("initialized", json!({})))?;
            for doc in editor.documents.values() {
                write_json(
                    self.reader.get_mut(),
                    &notification("textDocument/didOpen", json!({ "textDocument": doc })),
                )?;
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct Editor {
    initialize: Option<Value>,
    initialize_answered: bool,
    initialized: bool,
    shutdown_id: Option<Value>,
    shutdown_complete: bool,
    documents: BTreeMap<String, TextDocumentItem>,
    waiting: Vec<Value>,
    diagnostics: BTreeSet<String>,
}

impl Editor {
    fn shutting_down(&self) -> bool {
        self.shutdown_id.is_some() || self.shutdown_complete
    }

    fn finish_shutdown(&mut self, stdout: &mut impl Write) -> std::io::Result<()> {
        if let Some(id) = self.shutdown_id.take() {
            write_json(stdout, &json!({ "jsonrpc": "2.0", "id": id, "result": null }))?;
            self.shutdown_complete = true;
        }
        Ok(())
    }

    fn sent(&mut self, frame: &Value) {
        let Some(method) = frame["method"].as_str() else {
            return;
        };
        let params = &frame["params"];
        match method {
            "initialize" => self.initialize = Some(frame.clone()),
            "initialized" => self.initialized = true,
            "textDocument/didOpen" => {
                if let Ok(params) =
                    serde_json::from_value::<DidOpenTextDocumentParams>(params.clone())
                {
                    let doc = params.text_document;
                    self.documents.entry(buffer_uri(&doc.uri)).or_insert(doc);
                }
            }
            "textDocument/didChange" => {
                // The server negotiates full document synchronization.
                if let Ok(params) =
                    serde_json::from_value::<DidChangeTextDocumentParams>(params.clone())
                    && let Some(doc) =
                        self.documents.get_mut(&buffer_uri(&params.text_document.uri))
                    && params.text_document.version > doc.version
                    && let Some(change) = params
                        .content_changes
                        .into_iter()
                        .last()
                        .filter(|change| change.range.is_none())
                {
                    doc.text = change.text;
                    doc.version = params.text_document.version;
                }
            }
            "textDocument/didClose" => {
                if let Ok(params) =
                    serde_json::from_value::<DidCloseTextDocumentParams>(params.clone())
                {
                    self.documents.remove(&buffer_uri(&params.text_document.uri));
                }
            }
            _ => {}
        }
        if let Some(id) = frame.get("id").filter(|_| method != "initialize" && method != "shutdown")
        {
            self.waiting.push(id.clone());
        }
    }

    fn received(&mut self, frame: &Value) {
        if frame["method"] == "textDocument/publishDiagnostics"
            && let Some(uri) = frame["params"]["uri"].as_str()
            && let Some(diagnostics) = frame["params"]["diagnostics"].as_array()
        {
            if diagnostics.is_empty() {
                self.diagnostics.remove(uri);
            } else {
                self.diagnostics.insert(uri.into());
            }
        }
        if frame.get("method").is_none()
            && let Some(id) = frame.get("id")
        {
            if self.shutdown_id.as_ref() == Some(id) {
                self.shutdown_id = None;
                self.shutdown_complete = frame.get("result") == Some(&Value::Null);
            }
            if self.initialize.as_ref().and_then(|initialize| initialize.get("id")) == Some(id) {
                self.initialize_answered = true;
            }
            self.waiting.retain(|pending| pending != id);
        }
    }

    fn retired(&mut self, stdout: &mut impl Write) -> std::io::Result<()> {
        for id in self.waiting.drain(..) {
            request_error(stdout, &id, -32801, "the compiler daemon changed; ask again")?;
        }
        for uri in std::mem::take(&mut self.diagnostics) {
            let mut params = json!({ "uri": uri, "diagnostics": [] });
            if let Some(doc) =
                Url::parse(&uri).ok().and_then(|uri| self.documents.get(&buffer_uri(&uri)))
            {
                params["version"] = json!(doc.version);
            }
            write_json(stdout, &notification("textDocument/publishDiagnostics", params))?;
        }
        Ok(())
    }
}

fn buffer_uri(uri: &Url) -> String {
    uri.to_file_path()
        .ok()
        .and_then(|path| dunce::canonicalize(path).ok())
        .and_then(|path| Url::from_file_path(path).ok())
        .as_ref()
        .unwrap_or(uri)
        .to_string()
}

fn request_error(
    stdout: &mut impl Write,
    id: &Value,
    code: i32,
    message: &str,
) -> std::io::Result<()> {
    write_json(
        stdout,
        &json!({
            "jsonrpc": "2.0", "id": id,
            "error": { "code": code, "message": message },
        }),
    )
}

fn notification(method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "method": method, "params": params })
}

fn announce(stdout: &mut impl Write, config: &Configuration, pinned: bool) -> std::io::Result<()> {
    write_json(
        stdout,
        &notification(
            "ebe/lspConfiguration",
            json!({
                "configuration": config,
                "mode": if pinned { "pinned" } else { "follow" },
                "label": config.to_string(),
            }),
        ),
    )
}

fn warn(stdout: &mut impl Write, message: &str) -> std::io::Result<()> {
    write_json(stdout, &notification("window/logMessage", json!({ "type": 2, "message": message })))
}

fn write_json(writer: &mut impl Write, value: &Value) -> std::io::Result<()> {
    write_message(writer, value.to_string().as_bytes())
}

fn selected(root: &Path, pin: &Option<Configuration>) -> Result<Configuration, String> {
    pin.clone().map_or_else(|| read_selection(root), Ok)
}

/// Forward editor traffic on one thread so a cutover and its document snapshot are ordered
/// with respect to both new edits and old daemon responses.
pub fn lsp_bridge(root: &Path, pin: Option<Configuration>) -> Result<ExitCode, String> {
    let (events, incoming) = mpsc::channel();
    let mut read_error = None;
    let mut failed_switch = None;
    let mut config = selected(root, &pin).unwrap_or_else(|error| {
        eprintln!("ebe lsp: {error}; using host with default features");
        read_error = Some(error);
        Configuration::default()
    });
    let mut desired = config.clone();
    let mut initial_failed = false;
    let initial = match Candidate::connect(root, &config, None) {
        Ok(candidate) => candidate,
        Err(error) if pin.is_none() && !config.is_default() => {
            eprintln!(
                "ebe lsp: cannot connect to {config}: {error}; using host with default features"
            );
            failed_switch = Some(config.clone());
            initial_failed = true;
            config = Configuration::default();
            Candidate::connect(root, &config, None)?
        }
        Err(error) => return Err(error),
    };
    let mut generation = 0;
    let mut active = Some(Connection::start(initial.reader, generation, events.clone())?);
    let from_editor = events.clone();
    std::thread::spawn(move || {
        let mut stdin = BufReader::new(std::io::stdin().lock());
        while let Some(body) = read_message(&mut stdin) {
            if from_editor.send(Event::Editor(body)).is_err() {
                return;
            }
        }
        let _ = from_editor.send(Event::EditorClosed);
    });

    let mut stdout = std::io::stdout().lock();
    let mut editor = Editor::default();
    let mut exit: Option<Vec<u8>> = None;
    let mut candidate_pending = false;
    let mut next_poll = Instant::now();
    let mut retry_at =
        Instant::now() + if initial_failed { Duration::from_secs(1) } else { Duration::ZERO };
    let mut backoff = Duration::from_secs(1);
    let mut losses: Vec<Instant> = Vec::new();

    let result = (|| -> std::io::Result<ExitCode> {
        loop {
            if editor.shutdown_id.is_none()
                && let Some(body) = exit.take()
            {
                if let Some(connection) = &mut active {
                    let _ = write_message(&mut connection.writer, &body);
                }
                return Ok(if editor.shutdown_complete {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                });
            }
            let now = Instant::now();
            if now >= next_poll {
                next_poll = now + POLL;
                if !editor.shutting_down() && (editor.initialized || active.is_none()) {
                    match selected(root, &pin) {
                        Ok(selection) => {
                            read_error = None;
                            if selection != desired {
                                desired = selection;
                                failed_switch = None;
                                backoff = Duration::from_secs(1);
                                retry_at = now;
                            }
                        }
                        Err(error) => {
                            if editor.initialized && read_error.as_deref() != Some(&error) {
                                warn(&mut stdout, &format!("ebe lsp: {error}; keeping {config}"))?;
                                read_error = Some(error);
                            }
                            desired = config.clone();
                        }
                    }
                    if !candidate_pending
                        && now >= retry_at
                        && (active.is_none() || config != desired)
                    {
                        let events = events.clone();
                        let root = root.to_path_buf();
                        let desired = desired.clone();
                        let initialize = editor.initialize.clone();
                        candidate_pending = true;
                        std::thread::spawn(move || {
                            let candidate =
                                Candidate::connect(&root, &desired, initialize.as_ref());
                            let _ = events.send(Event::Candidate(desired, candidate));
                        });
                    }
                }
            }

            let event =
                match incoming.recv_timeout(next_poll.saturating_duration_since(Instant::now())) {
                    Ok(event) => event,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(ExitCode::SUCCESS),
                };
            match event {
                Event::Editor(body) => {
                    let frame: Value = serde_json::from_slice(&body).unwrap_or_default();
                    let method = frame["method"].as_str();
                    let id = frame.get("id").filter(|id| id.is_string() || id.is_i64());
                    if frame["jsonrpc"] == "2.0" {
                        if method == Some("exit")
                            && frame.get("id").is_none()
                            && frame.get("params").is_none()
                        {
                            // Some clients send shutdown and exit together. Deliver the
                            // outstanding shutdown reply before closing either stream.
                            exit = Some(body);
                            continue;
                        }
                        if method == Some("exit") {
                            if let Some(id) = id {
                                request_error(
                                    &mut stdout,
                                    id,
                                    -32600,
                                    "exit must be a notification",
                                )?;
                            }
                            continue;
                        }
                        if editor.shutting_down() {
                            if method.is_some()
                                && let Some(id) = id
                            {
                                request_error(
                                    &mut stdout,
                                    id,
                                    -32600,
                                    "the language server is shut down",
                                )?;
                            }
                            continue;
                        }
                        if method == Some("shutdown") {
                            let Some(id) = id else { continue };
                            if frame.get("params").is_some() {
                                request_error(
                                    &mut stdout,
                                    id,
                                    -32602,
                                    "shutdown takes no parameters",
                                )?;
                                continue;
                            }
                            editor.shutdown_id = Some(id.clone());
                            if active.is_none() {
                                editor.finish_shutdown(&mut stdout)?;
                                continue;
                            }
                        }
                    }
                    if active.is_none()
                        && method.is_some()
                        && method != Some("initialize")
                        && let Some(id) = id
                    {
                        request_error(
                            &mut stdout,
                            id,
                            -32801,
                            "the compiler daemon is reconnecting; ask again",
                        )?;
                        continue;
                    }
                    if frame["jsonrpc"] == "2.0" {
                        editor.sent(&frame);
                    }
                    if let Some(connection) = &mut active {
                        if write_message(&mut connection.writer, &body).is_err() {
                            let _ = events.send(Event::DaemonClosed(connection.generation));
                        } else if frame["method"] == "initialized" {
                            announce(&mut stdout, &config, pin.is_some())?;
                        }
                    }
                }
                Event::EditorClosed if exit.is_none() => return Ok(ExitCode::SUCCESS),
                Event::EditorClosed => {}
                Event::Daemon(id, body)
                    if active.as_ref().is_some_and(|connection| connection.generation == id) =>
                {
                    if let Ok(frame) = serde_json::from_slice(&body) {
                        editor.received(&frame);
                    }
                    write_message(&mut stdout, &body)?;
                }
                Event::DaemonClosed(id)
                    if active.as_ref().is_some_and(|connection| connection.generation == id) =>
                {
                    active = None;
                    editor.retired(&mut stdout)?;
                    if editor.shutting_down() {
                        editor.finish_shutdown(&mut stdout)?;
                        continue;
                    }
                    let now = Instant::now();
                    losses.retain(|time| now.duration_since(*time) < Duration::from_secs(60));
                    losses.push(now);
                    if losses.len() > 5 {
                        return Err(std::io::Error::other(
                            "the Ebe daemon keeps going away; giving up",
                        ));
                    }
                    next_poll = now;
                    retry_at = now;
                }
                Event::Candidate(target, candidate) => {
                    candidate_pending = false;
                    if editor.shutting_down() {
                        continue;
                    }
                    let latest = selected(root, &pin).unwrap_or_else(|_| config.clone());
                    if target != latest {
                        next_poll = Instant::now();
                        continue;
                    }
                    let ready = candidate.and_then(|mut candidate| {
                        // The editor may have started initialization while the connection was down.
                        if candidate.initialized_reply.is_none() && editor.initialize.is_some() {
                            return Err("editor initialization changed while connecting".into());
                        }
                        candidate.replay(&editor).map_err(|error| error.to_string())?;
                        generation += 1;
                        let connection =
                            Connection::start(candidate.reader, generation, events.clone())?;
                        Ok((connection, candidate.initialized_reply))
                    });
                    match ready {
                        Ok((connection, reply)) => {
                            let recovered = active.is_none();
                            active = Some(connection);
                            config = target;
                            editor.retired(&mut stdout)?;
                            if !editor.initialize_answered
                                && let Some(reply) = reply
                            {
                                editor.initialize_answered = true;
                                write_message(&mut stdout, &reply)?;
                            }
                            if editor.initialized {
                                announce(&mut stdout, &config, pin.is_some())?;
                                if recovered {
                                    write_json(
                                        &mut stdout,
                                        &notification(
                                            "window/logMessage",
                                            json!({
                                                "type": 3,
                                                "message": "ebe lsp: the compiler daemon went away; connected to a new one",
                                            }),
                                        ),
                                    )?;
                                }
                            }
                            failed_switch = None;
                            backoff = Duration::from_secs(1);
                        }
                        Err(error) => {
                            if failed_switch.as_ref() != Some(&target) {
                                let message = format!(
                                    "ebe lsp: cannot connect to {target}: {error}; retrying"
                                );
                                if editor.initialized {
                                    warn(&mut stdout, &message)?;
                                } else {
                                    eprintln!("{message}");
                                }
                                failed_switch = Some(target);
                            }
                            retry_at = Instant::now() + backoff;
                            backoff = (backoff * 2).min(Duration::from_secs(10));
                        }
                    }
                }
                Event::Daemon(..) | Event::DaemonClosed(_) => {}
            }
        }
    })();
    match result {
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(ExitCode::SUCCESS),
        result => result.map_err(|error| error.to_string()),
    }
}

/// One message of the LSP framing: its body, or `None` at the end of the stream.
/// The language server for a directory that is in no project, which has no daemon to
/// forward to: it answers the editor's handshake with nothing it can do and shows `problem`
/// (there is no `ebe.toml` here or above), where a process that ends before the handshake
/// is to the editor a server that crashes, started again and again. It serves until the
/// editor ends the session; a project made meanwhile is served by the next one.
pub fn lsp_without_project(problem: &str) -> Result<ExitCode, String> {
    let mut stdin = BufReader::new(std::io::stdin().lock());
    let mut stdout = std::io::stdout().lock();
    let mut shut_down = false;
    while let Some(body) = read_message(&mut stdin) {
        let Ok(frame) = serde_json::from_slice::<Value>(&body) else { continue };
        let method = frame["method"].as_str().unwrap_or_default();
        let sent = match (method, frame.get("id")) {
            ("exit", _) => {
                return Ok(if shut_down { ExitCode::SUCCESS } else { ExitCode::FAILURE });
            }
            ("initialize", Some(id)) => write_json(
                &mut stdout,
                &json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": { "capabilities": {}, "serverInfo": { "name": "ebe", "version": env!("CARGO_PKG_VERSION") } },
                }),
            ),
            ("initialized", _) => write_json(
                &mut stdout,
                &notification(
                    "window/showMessage",
                    json!({ "type": 2, "message": format!("Ebe: {problem}") }),
                ),
            ),
            ("shutdown", Some(id)) => {
                shut_down = true;
                write_json(&mut stdout, &json!({ "jsonrpc": "2.0", "id": id, "result": null }))
            }
            // a request for what was not offered
            (method, Some(id)) if !method.is_empty() => {
                request_error(&mut stdout, id, -32601, problem)
            }
            _ => Ok(()),
        };
        if sent.is_err() {
            break;
        }
    }
    Ok(ExitCode::FAILURE)
}

fn read_message(reader: &mut impl std::io::BufRead) -> Option<Vec<u8>> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            if length.is_some() {
                break;
            }
            continue;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let mut body = vec![0u8; length?];
    reader.read_exact(&mut body).ok()?;
    Some(body)
}

fn write_message(writer: &mut impl Write, body: &[u8]) -> std::io::Result<()> {
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(body)?;
    writer.flush()
}
