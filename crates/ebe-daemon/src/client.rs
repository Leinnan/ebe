//! Blocking client side: connect to the workspace daemon, starting it when necessary.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::proto::{Channel, Hello, HelloReply, Request, Response};
use crate::server::{WorkspaceLock, detach_generated, remove_detached, try_lock_workspace};
use crate::transport::{self, StdStream};

fn read_line(stream: &mut StdStream) -> std::io::Result<String> {
    // byte-wise so nothing beyond the line is consumed
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        if stream.read(&mut byte)? == 0 || byte[0] == b'\n' {
            break;
        }
        line.push(byte[0]);
    }
    Ok(String::from_utf8_lossy(&line).to_string())
}

fn spawn_daemon(root: &Path) -> Result<Child, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut command = Command::new(exe);
    command
        .args(["daemon", "start", "--background", "--root"])
        .arg(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    // Own process group so the daemon outlives the terminal or editor.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    // On Windows also no console window of its own, so none flashes up and closing the
    // terminal's window does not take the daemon with it.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
    #[cfg(windows)]
    let _private = PrivateStdHandles::new();
    command
        .spawn()
        .map_err(|e| format!("could not start the Ebe daemon: {e}"))
}

/// Keeps this process's standard handles out of the processes it starts while it lives.
///
/// Windows hands every inheritable handle to a child, and the console or pipes this process
/// got its standard streams from are inheritable. A daemon holding the write end of the pipe
/// a shell reads `ebe check | grep ..` through would keep that pipeline from ever finishing.
#[cfg(windows)]
struct PrivateStdHandles(Vec<(windows_sys::Win32::Foundation::HANDLE, u32)>);

#[cfg(windows)]
impl PrivateStdHandles {
    fn new() -> Self {
        use windows_sys::Win32::Foundation::{GetHandleInformation, HANDLE_FLAG_INHERIT, SetHandleInformation};
        use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
        let mut changed = Vec::new();
        for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            // SAFETY: querying and changing the inherit flag of this process's own standard
            // handles; an invalid or absent one is left alone.
            unsafe {
                let handle = GetStdHandle(which);
                let mut flags = 0;
                if handle.is_null() || GetHandleInformation(handle, &mut flags) == 0 {
                    continue;
                }
                if flags & HANDLE_FLAG_INHERIT != 0 && SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) != 0 {
                    changed.push((handle, flags));
                }
            }
        }
        PrivateStdHandles(changed)
    }
}

#[cfg(windows)]
impl Drop for PrivateStdHandles {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
        for &(handle, flags) in &self.0 {
            // SAFETY: the handle was valid when its flag was cleared and is still owned by this
            // process's standard streams.
            unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, flags & HANDLE_FLAG_INHERIT) };
        }
    }
}

fn greet(stream: &mut StdStream, version: &str, channel: Channel) -> std::io::Result<bool> {
    let timeout = Some(Duration::from_secs(1));
    stream.set_read_timeout(timeout)?;
    stream.set_write_timeout(timeout)?;
    let hello = serde_json::to_string(&Hello { version: version.to_owned(), channel })?;
    stream.write_all(format!("{hello}\n").as_bytes())?;
    let reply: HelloReply = serde_json::from_str(&read_line(stream)?)?;
    stream.set_read_timeout(None)?;
    stream.set_write_timeout(None)?;
    Ok(reply.ok)
}

/// Connect to the daemon of this compiler build for `root` and complete the handshake.
pub fn connect(root: &Path, channel: Channel) -> Result<StdStream, String> {
    let version = ebe_engine::client_build_id(root);
    let socket = transport::endpoint(root, &version);
    transport::secure_dir(&socket)?;
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut last_spawn: Option<Instant> = None;
    let mut started: Option<Child> = None;
    // A daemon that was just started is usually listening within 5-25 ms, so poll finely
    // at first before backing off so we do not sleep past readiness.
    const PAUSES_US: [u64; 10] = [500, 1000, 1000, 1500, 2000, 2000, 4000, 8000, 16000, 30000];
    let mut pause_idx = 0usize;
    while Instant::now() < deadline {
        if let Ok(mut stream) = transport::connect(&socket) {
            if greet(&mut stream, &version, channel).unwrap_or(false) {
                return Ok(stream);
            }
            // a daemon that is already shutting down
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        // A daemon that cannot start says why and exits; waiting longer changes nothing. (One
        // that finds another daemon already serving the workspace exits without an error.)
        if let Some(child) = &mut started
            && let Ok(Some(status)) = child.try_wait()
        {
            if !status.success() {
                let mut error = String::new();
                if let Some(mut stderr) = child.stderr.take() {
                    let _ = stderr.read_to_string(&mut error);
                }
                let error = error.trim().strip_prefix("error: ").unwrap_or(error.trim());
                let reason = if error.is_empty() { status.to_string() } else { error.to_owned() };
                return Err(format!("the Ebe daemon could not start: {reason}"));
            }
            started = None;
        }
        if started.is_none() && last_spawn.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
            started = Some(spawn_daemon(root)?);
            last_spawn = Some(Instant::now());
        }
        std::thread::sleep(Duration::from_micros(PAUSES_US[pause_idx]));
        if pause_idx + 1 < PAUSES_US.len() {
            pause_idx += 1;
        }
    }
    let log = ebe_engine::state_dir(root, &version).join("daemon.log");
    Err(format!(
        "could not reach the Ebe daemon for {} (see {})",
        root.display(),
        log.strip_prefix(root).unwrap_or(&log).display()
    ))
}

/// Send one command-line request and wait for its response.
pub fn request(root: &Path, request: &Request) -> Result<Response, String> {
    exchange(connect(root, Channel::Cli)?, request)
}

/// Wait until the workspace on disk is past revision `after`, which a build reported; the new
/// revision. Fails when the daemon goes away meanwhile (stopped, or replaced by a new build).
pub fn wait_for_change(root: &Path, after: u64) -> Result<u64, String> {
    let response = request(root, &Request::Watch { after })?;
    if let Some(error) = response.error {
        return Err(error);
    }
    response.revision.ok_or_else(|| "the daemon answered a watch without a revision".to_string())
}

fn exchange(mut stream: StdStream, request: &Request) -> Result<Response, String> {
    let line = serde_json::to_string(request).map_err(|e| e.to_string())?;
    stream.write_all(format!("{line}\n").as_bytes()).map_err(|e| e.to_string())?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply).map_err(|e| e.to_string())?;
    if reply.is_empty() {
        return Err("the daemon closed the connection before replying".into());
    }
    serde_json::from_str(reply.trim()).map_err(|e| format!("invalid reply from the daemon: {e}"))
}

/// Request that the daemon of this compiler build stop, without starting one.
pub fn stop(root: &Path) -> Result<bool, String> {
    control(root, false)
}

/// Stop the daemons of every compiler build that serve the workspace.
pub fn stop_all(root: &Path) -> Result<bool, String> {
    let own = ebe_engine::client_build_id(root);
    let others = stop_others(root, &own)?;
    Ok(control(root, false)? || others)
}

/// Stop the daemons of the other compiler builds, then detach the generated directory
/// through this build's daemon or under its lock.
pub fn clean(root: &Path) -> Result<bool, String> {
    let own = ebe_engine::client_build_id(root);
    stop_others(root, &own)?;
    control(root, true)
}

/// The compiler builds that have a directory in the workspace, by their build id.
fn builds(root: &Path) -> Vec<String> {
    let mut ids: Vec<String> = std::fs::read_dir(root.join(".ebe").join("builds"))
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    ids.sort();
    ids
}

/// Ask a daemon of any build something over its control channel.
fn ask(root: &Path, build_id: &str, request: &Request) -> Option<Response> {
    let socket = transport::endpoint(root, build_id);
    let mut stream = transport::connect(&socket).ok()?;
    let own = ebe_engine::client_build_id(root);
    if !greet(&mut stream, &own, Channel::Control).unwrap_or(false) {
        return None;
    }
    exchange(stream, request).ok()
}

/// Stop the daemons of the compiler builds other than `own`, and wait until they are gone.
fn stop_others(root: &Path, own: &str) -> Result<bool, String> {
    let mut stopped = false;
    for id in builds(root).into_iter().filter(|id| id != own) {
        if ask(root, &id, &Request::Stop).is_none() {
            continue;
        }
        stopped = true;
        let deadline = Instant::now() + Duration::from_secs(20);
        while matches!(try_lock_workspace(root, &id, false)?, WorkspaceLock::Busy) {
            if Instant::now() > deadline {
                return Err(format!("timed out waiting for the daemon of build {id} to stop"));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    Ok(stopped)
}

/// What the daemon of each compiler build that serves the workspace says about itself, with
/// whether it is this build's.
pub fn statuses(root: &Path) -> Vec<(String, bool, String)> {
    let own = ebe_engine::client_build_id(root);
    builds(root)
        .into_iter()
        .filter_map(|id| {
            let info = ask(root, &id, &Request::Status)?.info.unwrap_or_default();
            Some((id.clone(), id == own, info))
        })
        .collect()
}

fn control(root: &Path, clean: bool) -> Result<bool, String> {
    let request = if clean { Request::Clean } else { Request::Stop };
    let version = ebe_engine::client_build_id(root);
    let socket = transport::endpoint(root, &version);
    let mut saw_daemon = false;
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        // If the daemon is draining, its lock is still held after the socket stops answering.
        if let Ok(mut stream) = transport::connect(&socket) {
            transport::secure_dir(&socket)?;
            saw_daemon = true;
            if greet(&mut stream, &version, Channel::Cli).unwrap_or(false)
                && let Ok(response) = exchange(stream, &request)
            {
                return response.error.map_or(Ok(true), Err);
            }
        }
        if !root.join(".ebe").exists() {
            return Ok(!clean && saw_daemon);
        }
        // with no daemon of this build, clean takes the build's lock itself
        match try_lock_workspace(root, &version, clean)? {
            WorkspaceLock::Missing => {
                if !clean {
                    return Ok(saw_daemon);
                }
            }
            WorkspaceLock::Held(lock) => {
                if !clean {
                    return Ok(saw_daemon);
                }
                let detached = detach_generated(root, &lock)?;
                drop(lock);
                remove_detached(&detached)?;
                return Ok(true);
            }
            WorkspaceLock::Busy => saw_daemon = true,
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if clean {
        Err("timed out waiting for the workspace to be available for cleaning".into())
    } else {
        Err("timed out waiting for the daemon to stop".into())
    }
}

/// Whether the daemon of this compiler build is listening for `root` (does not start one).
pub fn is_running(root: &Path) -> bool {
    transport::connect(&transport::endpoint(root, &ebe_engine::client_build_id(root))).is_ok()
}

/// Bridge stdin/stdout to the daemon's LSP channel. This is all `ebe lsp` does.
///
/// The bridge reads the messages as they pass. When the daemon goes away while the editor
/// still talks to it (stopped by `ebe daemon stop`, say), the bridge connects again (starting
/// a daemon), says to the new one what the editor said at the start, opens the documents the
/// editor has open with their latest text, and answers the requests the old daemon left
/// unanswered with "content modified", which editors ask again. Five losses in a minute and
/// it gives up.
pub fn lsp_bridge(root: &Path) -> Result<(), String> {
    use std::sync::{Arc, Mutex};

    let stream = connect(root, Channel::Lsp)?;
    let shared = Arc::new(Mutex::new(Bridge::default()));
    let daemon: Arc<Mutex<Option<StdStream>>> = Arc::new(Mutex::new(Some(stream.try_clone().map_err(|e| e.to_string())?)));
    let pending: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let upstream = {
        let (shared, daemon, pending) = (shared.clone(), daemon.clone(), pending.clone());
        std::thread::spawn(move || {
            let mut stdin = std::io::BufReader::new(std::io::stdin().lock());
            while let Some(body) = read_message(&mut stdin) {
                shared.lock().unwrap_or_else(|e| e.into_inner()).heard(&body);
                let mut slot = daemon.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(stream) = slot.as_mut() {
                    // a failed write is a daemon that went away: what the message said is in
                    // `Bridge` for the next one
                    let _ = write_message(stream, &body);
                } else {
                    // Daemon is currently reconnecting: buffer edits so nothing arriving
                    // between `replay()` and reconnect completion is silently dropped.
                    pending.lock().unwrap_or_else(|e| e.into_inner()).push(body);
                }
            }
            // the editor is gone
            shared.lock().unwrap_or_else(|e| e.into_inner()).exiting = true;
            if let Some(stream) = daemon.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                let _ = stream.shutdown(std::net::Shutdown::Write);
            }
        })
    };
    let mut stdout = std::io::stdout().lock();
    let mut from_daemon = std::io::BufReader::new(stream);
    let mut losses: Vec<Instant> = Vec::new();
    loop {
        while let Some(body) = read_message(&mut from_daemon) {
            if !shared.lock().unwrap_or_else(|e| e.into_inner()).passes(&body) {
                continue;
            }
            if write_message(&mut stdout, &body).is_err() {
                return Ok(());
            }
        }
        if shared.lock().unwrap_or_else(|e| e.into_inner()).exiting {
            break;
        }
        // the daemon went away under an editor that still talks to it
        losses.retain(|t| t.elapsed() < Duration::from_secs(60));
        losses.push(Instant::now());
        if losses.len() > 5 {
            return Err("the Ebe daemon keeps going away; giving up".into());
        }
        *daemon.lock().unwrap_or_else(|e| e.into_inner()) = None;
        pending.lock().unwrap_or_else(|e| e.into_inner()).clear();
        let stream = connect(root, Channel::Lsp)?;
        let mut writer = stream.try_clone().map_err(|e| e.to_string())?;
        from_daemon = std::io::BufReader::new(stream);
        let (initialize, rest, unanswered) = shared.lock().unwrap_or_else(|e| e.into_inner()).replay();
        // Clear anything already captured in `replay()`, then only queue frames arriving after.
        pending.lock().unwrap_or_else(|e| e.into_inner()).clear();
        // the server takes nothing else until it has answered `initialize`
        if let Some(body) = initialize {
            write_message(&mut writer, &body).map_err(|e| e.to_string())?;
            while let Some(reply) = read_message(&mut from_daemon) {
                if !shared.lock().unwrap_or_else(|e| e.into_inner()).passes(&reply) {
                    break;
                }
                let _ = write_message(&mut stdout, &reply);
            }
        }
        for body in &rest {
            write_message(&mut writer, body).map_err(|e| e.to_string())?;
        }
        for id in unanswered {
            let reply = serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": -32801, "message": "the compiler daemon restarted; ask again"},
            });
            let _ = write_message(&mut stdout, reply.to_string().as_bytes());
        }
        let note = serde_json::json!({
            "jsonrpc": "2.0",
            "method": "window/logMessage",
            "params": {"type": 3, "message": "ebe lsp: the compiler daemon went away; connected to a new one"},
        });
        let _ = write_message(&mut stdout, note.to_string().as_bytes());
        let mut slot = daemon.lock().unwrap_or_else(|e| e.into_inner());
        let queued = std::mem::take(&mut *pending.lock().unwrap_or_else(|e| e.into_inner()));
        for body in &queued {
            let _ = write_message(&mut writer, body);
        }
        *slot = Some(writer);
    }
    drop(upstream);
    Ok(())
}

/// What the editor said that a new daemon needs to hear, and what it is still waiting for.
#[derive(Default)]
struct Bridge {
    /// The editor's `initialize` request, as it sent it.
    initialize: Option<serde_json::Value>,
    initialized: bool,
    /// The open documents by address: the `textDocument` of their `didOpen`, with the text and
    /// version of the latest change.
    documents: std::collections::BTreeMap<String, serde_json::Value>,
    /// The ids of the editor's requests that have no answer yet.
    waiting: Vec<serde_json::Value>,
    /// The ids of the requests the bridge made itself, whose answers the editor must not see.
    own: Vec<serde_json::Value>,
    /// The editor said `shutdown` or `exit`, or went away.
    exiting: bool,
    replays: u64,
}

impl Bridge {
    /// Note a message from the editor.
    fn heard(&mut self, body: &[u8]) {
        let Ok(message) = serde_json::from_slice::<serde_json::Value>(body) else { return };
        let method = message.get("method").and_then(|m| m.as_str()).unwrap_or_default();
        let params = &message["params"];
        match method {
            "initialize" => self.initialize = Some(message.clone()),
            "initialized" => self.initialized = true,
            "shutdown" | "exit" => self.exiting = true,
            "textDocument/didOpen" => {
                if let Some(uri) = params["textDocument"]["uri"].as_str() {
                    self.documents.insert(uri.to_string(), params["textDocument"].clone());
                }
            }
            "textDocument/didChange" => {
                let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
                // the server asks for whole texts, so the last change is the whole document
                if let (Some(document), Some(text)) = (
                    self.documents.get_mut(uri),
                    params["contentChanges"].as_array().and_then(|c| c.last()).and_then(|c| c["text"].as_str()),
                ) {
                    document["text"] = serde_json::Value::from(text);
                    document["version"] = params["textDocument"]["version"].clone();
                }
            }
            "textDocument/didClose" => {
                if let Some(uri) = params["textDocument"]["uri"].as_str() {
                    self.documents.remove(uri);
                }
            }
            _ => {}
        }
        if !method.is_empty() && let Some(id) = message.get("id") {
            self.waiting.push(id.clone());
        }
    }

    /// Note a message from the daemon; false when the editor is not to see it.
    fn passes(&mut self, body: &[u8]) -> bool {
        let Ok(message) = serde_json::from_slice::<serde_json::Value>(body) else { return true };
        if message.get("method").is_some() {
            return true;
        }
        let Some(id) = message.get("id") else { return true };
        if let Some(at) = self.own.iter().position(|own| own == id) {
            self.own.remove(at);
            return false;
        }
        self.waiting.retain(|waiting| waiting != id);
        true
    }

    /// What to send a new daemon (its `initialize` first, then the rest), and the requests to
    /// answer for the old one.
    #[allow(clippy::type_complexity)]
    fn replay(&mut self) -> (Option<Vec<u8>>, Vec<Vec<u8>>, Vec<serde_json::Value>) {
        let mut out = Vec::new();
        let initialize = self.initialize.clone().map(|mut initialize| {
            self.replays += 1;
            let id = serde_json::Value::from(format!("ebe-lsp-bridge-{}", self.replays));
            initialize["id"] = id.clone();
            self.own.push(id);
            initialize.to_string().into_bytes()
        });
        if self.initialized {
            out.push(serde_json::json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}).to_string().into_bytes());
        }
        for document in self.documents.values() {
            let open = serde_json::json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {"textDocument": document}});
            out.push(open.to_string().into_bytes());
        }
        (initialize, out, std::mem::take(&mut self.waiting))
    }
}

/// One message of the LSP framing: its body, or `None` at the end of the stream.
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
