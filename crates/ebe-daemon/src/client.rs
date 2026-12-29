//! Blocking client side: connect to the workspace daemon, starting it when necessary.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use ebe_engine::Snapshot;

use crate::configuration::{Configuration, compiler_build, lifecycle_lock, named_lock};
use crate::proto::{Channel, Hello, HelloReply, ProgressFrame, Request, Response};
use crate::server::{
    DaemonInfo, WorkspaceLock, detach_generated, read_daemon_info, remove_detached,
    try_lock_workspace,
};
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

fn spawn_daemon(
    root: &Path,
    config: &Configuration,
    build: bool,
    editor: bool,
) -> Result<Child, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut command = Command::new(exe);
    command
        .args(["daemon", "start", "--background", "--root"])
        .arg(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if !config.is_default() {
        command
            .arg("--configuration")
            .arg(serde_json::to_string(config).map_err(|error| error.to_string())?);
    }
    if build {
        command.arg("--build-context");
    }
    if editor {
        command.arg("--editor");
    }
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
    command.spawn().map_err(|e| format!("could not start the Ebe daemon: {e}"))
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
        use windows_sys::Win32::Foundation::{
            GetHandleInformation, HANDLE_FLAG_INHERIT, SetHandleInformation,
        };
        use windows_sys::Win32::System::Console::{
            GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
        };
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
                if flags & HANDLE_FLAG_INHERIT != 0
                    && SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) != 0
                {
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
            unsafe {
                SetHandleInformation(handle, HANDLE_FLAG_INHERIT, flags & HANDLE_FLAG_INHERIT)
            };
        }
    }
}

fn greet(
    stream: &mut StdStream,
    version: &str,
    channel: Channel,
    progress: bool,
) -> std::io::Result<HelloReply> {
    let timeout = Some(Duration::from_secs(1));
    stream.set_read_timeout(timeout)?;
    stream.set_write_timeout(timeout)?;
    let hello = serde_json::to_string(&Hello { version: version.to_owned(), channel, progress })?;
    stream.write_all(format!("{hello}\n").as_bytes())?;
    let reply: HelloReply = serde_json::from_str(&read_line(stream)?)?;
    stream.set_read_timeout(None)?;
    stream.set_write_timeout(None)?;
    Ok(reply)
}

/// Connect to the default daemon of this compiler build.
pub fn connect(root: &Path, channel: Channel) -> Result<StdStream, String> {
    connect_as(root, &Configuration::default(), channel, false)
}

pub(crate) fn connect_as(
    root: &Path,
    config: &Configuration,
    channel: Channel,
    progress: bool,
) -> Result<StdStream, String> {
    let version = ebe_engine::client_build_id(root);
    let id = config.instance(&version);
    let socket = transport::endpoint(root, &id);
    transport::secure_dir(&socket)?;
    if let Ok((stream, _)) = open_daemon(root, &id, &socket, &version, channel, progress) {
        return Ok(stream);
    }
    let _handoff = named_lock(root, &format!("{id}.handoff"))?;
    start_or_connect(root, config, channel, progress, None)
}

fn open_channel(
    socket: &Path,
    version: &str,
    channel: Channel,
    progress: bool,
) -> io::Result<(StdStream, HelloReply)> {
    let mut stream = transport::connect(socket)?;
    let reply = greet(&mut stream, version, channel, progress)
        .map_err(|error| io::Error::other(format!("no reply to the handshake: {error}")))?;
    if !reply.ok {
        return Err(io::Error::other("the daemon there serves another compiler build"));
    }
    Ok((stream, reply))
}

/// The endpoints that were tried for a daemon, each with why it did not answer.
struct Unreached(Vec<(PathBuf, io::Error)>);

impl Unreached {
    /// Nothing listens at any of them.
    fn silent(&self) -> bool {
        self.0.iter().all(|(_, error)| {
            matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused)
        })
    }

    /// This process may not connect to one of them, as in a sandbox.
    fn denied(&self) -> bool {
        self.0.iter().any(|(_, error)| error.kind() == io::ErrorKind::PermissionDenied)
    }
}

/// Reach the daemon of the instance `id`: at `socket`, which this environment computes, or
/// else where the daemon recorded that it listens, which differs when it was started with
/// another `EBE_RUNTIME_DIR` or by an earlier `ebe`.
fn open_daemon(
    root: &Path,
    id: &str,
    socket: &Path,
    version: &str,
    channel: Channel,
    progress: bool,
) -> Result<(StdStream, HelloReply), Unreached> {
    let mut tried = Vec::new();
    match open_channel(socket, version, channel, progress) {
        Ok(open) => return Ok(open),
        Err(error) => tried.push((socket.to_owned(), error)),
    }
    // Not on Windows: a record there names a file with the port and secret to trust, and the
    // record comes with the project.
    #[cfg(unix)]
    if let Some(info) = read_daemon_info(root, id)
        && info.endpoint != socket
    {
        match transport::check_recorded(&info.endpoint)
            .and_then(|()| open_channel(&info.endpoint, version, channel, progress))
        {
            Ok(open) => return Ok(open),
            Err(error) => tried.push((info.endpoint, error)),
        }
    }
    #[cfg(not(unix))]
    let _ = (root, id);
    Err(Unreached(tried))
}

/// A client's build context, given the variables the daemon's packages declare.
type ContextOf<'a> = &'a dyn Fn(&[String]) -> Option<String>;

/// How long a daemon that says it listens is silent before it is taken for lost.
const SILENT_GRACE: Duration = Duration::from_millis(500);

/// Called with the instance handoff lock held. The daemon itself takes the workspace
/// lifecycle lock before creating its state so clean can exclude even orphaned starters.
fn start_or_connect(
    root: &Path,
    config: &Configuration,
    channel: Channel,
    progress: bool,
    context: Option<ContextOf>,
) -> Result<StdStream, String> {
    let version = ebe_engine::client_build_id(root);
    let id = config.instance(&version);
    let socket = transport::endpoint(root, &id);
    transport::secure_dir(&socket)?;
    let deadline = Instant::now() + Duration::from_secs(20);
    // A daemon listens once it has opened the workspace, which for a large project on a busy
    // machine can take longer than that: one that holds the workspace lock, or one this
    // client started that still runs, is waited for, up to this.
    let limit = Instant::now() + Duration::from_secs(120);
    let mut last_spawn: Option<Instant> = None;
    let mut started: Option<Child> = None;
    // the daemon that says it listens and does not, and since when
    let mut silent: Option<(u32, Instant)> = None;
    let mut replaced = false;
    // A daemon that was just started is usually listening within 5-25 ms, so poll finely
    // at first before backing off so we do not sleep past readiness.
    const PAUSES_US: [u64; 10] = [500, 1000, 1000, 1500, 2000, 2000, 4000, 8000, 16000, 30000];
    let mut pause_idx = 0usize;
    loop {
        let unreached = match open_daemon(root, &id, &socket, &version, channel, progress) {
            Ok((stream, reply)) => {
                // the client's context, with the variables the daemon's packages declare
                let same = context.is_none_or(|context| {
                    reply.build_context.is_some()
                        && context(&reply.build_env) == reply.build_context
                });
                if same {
                    if let Some(mut child) = started {
                        std::thread::spawn(move || {
                            let _ = child.wait();
                        });
                    }
                    return Ok(stream);
                }
                drop(stream);
                if started.is_some() {
                    return Err(
                        "the daemon started with a different build context; retry the command"
                            .into(),
                    );
                }
                let _guard = lifecycle_lock(root)?;
                stop_instance(root, &id)?;
                continue;
            }
            Err(unreached) => unreached,
        };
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
        // Whether a daemon serves the workspace, listening or not: the lock is let go at once
        let held = matches!(try_lock_workspace(root, &id, false)?, WorkspaceLock::Busy);
        if held && cfg!(unix) && unreached.denied() {
            return Err(unreachable_daemon(root, &id, held, &unreached));
        }
        // A daemon that says it listens, with nothing listening, has lost its socket (a
        // cleaner of temporary files removes them) and would hold the workspace until idle.
        let lost = (held && cfg!(unix) && !replaced && unreached.silent())
            .then(|| read_daemon_info(root, &id))
            .flatten()
            .filter(|info| info.listening);
        match lost {
            Some(info) => {
                let since = match silent {
                    Some((pid, since)) if pid == info.pid => since,
                    _ => Instant::now(),
                };
                silent = Some((info.pid, since));
                if since.elapsed() >= SILENT_GRACE {
                    let _guard = lifecycle_lock(root)?;
                    // another command may have replaced it while this one waited
                    if open_daemon(root, &id, &socket, &version, channel, progress)
                        .is_err_and(|again| again.silent())
                    {
                        stop_instance(root, &id)?;
                    }
                    replaced = true;
                    last_spawn = None;
                    continue;
                }
            }
            None => silent = None,
        }
        if !held
            && started.is_none()
            && last_spawn.is_none_or(|t| t.elapsed() > Duration::from_secs(3))
        {
            started = Some(spawn_daemon(root, config, context.is_some(), channel == Channel::Lsp)?);
            last_spawn = Some(Instant::now());
        }
        let now = Instant::now();
        if now >= limit || (now >= deadline && !held && started.is_none()) {
            return Err(unreachable_daemon(root, &id, held, &unreached));
        }
        std::thread::sleep(Duration::from_micros(PAUSES_US[pause_idx]));
        if pause_idx + 1 < PAUSES_US.len() {
            pause_idx += 1;
        }
    }
}

/// Why no daemon could be reached: which one holds the workspace, where this command looked,
/// what to do, and where the daemon writes what it did.
fn unreachable_daemon(root: &Path, id: &str, held: bool, unreached: &Unreached) -> String {
    let mut message = format!("could not reach the Ebe daemon for {}", root.display());
    if held {
        let pid = read_daemon_info(root, id)
            .map(|info| format!(" (pid {})", info.pid))
            .unwrap_or_default();
        message
            .push_str(&format!("\nits daemon{pid} holds the workspace lock and does not answer"));
    }
    for (endpoint, error) in &unreached.0 {
        message.push_str(&format!("\n  {}: {error}", endpoint.display()));
    }
    if held {
        message.push_str("\nstop it with `ebe daemon stop`, and run the command again");
    }
    let log = ebe_engine::state_dir(root, id).join("daemon.log");
    message.push_str(&format!("\nits log is {}", log.strip_prefix(root).unwrap_or(&log).display()));
    message
}

/// Send one command-line request and wait for its response.
pub fn request(root: &Path, request: &Request) -> Result<Response, String> {
    exchange(connect(root, Channel::Cli)?, request, &mut |_| {})
}

/// Send one command-line request and wait for its response, telling `on` how far the work
/// is whenever the daemon has news of it: for a build, which can take minutes.
pub fn request_watching(
    root: &Path,
    request: &Request,
    on: &mut dyn FnMut(Snapshot),
) -> Result<Response, String> {
    exchange(connect_as(root, &Configuration::default(), Channel::Cli, true)?, request, on)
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

fn exchange(
    mut stream: StdStream,
    request: &Request,
    on: &mut dyn FnMut(Snapshot),
) -> Result<Response, String> {
    let line = serde_json::to_string(request).map_err(|e| e.to_string())?;
    stream.write_all(format!("{line}\n").as_bytes()).map_err(|e| e.to_string())?;
    // lines of progress, for a client that asked for them, and then the response
    let mut reader = BufReader::new(stream);
    let mut reply = String::new();
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            break;
        }
        match serde_json::from_str::<ProgressFrame>(line.trim()) {
            Ok(frame) => on(frame.progress),
            Err(_) => reply.push_str(&line),
        }
    }
    if reply.trim().is_empty() {
        return Err("the daemon closed the connection before replying".into());
    }
    serde_json::from_str(reply.trim()).map_err(|e| format!("invalid reply from the daemon: {e}"))
}

/// Execute a request against an explicit configuration. Configured builds serialize an
/// environment handoff until the request finishes (or the submitting client goes away).
pub fn request_configured(
    root: &Path,
    config: &Configuration,
    request: &Request,
    progress: Option<&mut dyn FnMut(Snapshot)>,
) -> Result<Response, String> {
    let watched = progress.is_some();
    let mut ignore = |_: Snapshot| {};
    let progress = progress.unwrap_or(&mut ignore);
    if config.is_default() || !matches!(request, Request::Build { .. } | Request::Test { .. }) {
        return exchange(connect_as(root, config, Channel::Cli, watched)?, request, progress);
    }
    let id = config.instance(&ebe_engine::client_build_id(root));
    let _handoff = named_lock(root, &format!("{id}.handoff"))?;
    let minimum = config.minimum(root);
    Configuration::build_context(minimum.as_deref(), &[])?;
    let context =
        |declared: &[String]| Configuration::build_context(minimum.as_deref(), declared).ok();
    let stream = start_or_connect(root, config, Channel::Cli, watched, Some(&context))?;
    exchange(stream, request, progress)
}

/// Stop every configuration of the current compiler build.
pub fn stop(root: &Path) -> Result<bool, String> {
    let _guard = lifecycle_lock(root)?;
    let own = ebe_engine::client_build_id(root);
    stop_instances(root, |id| compiler_build(id) == own)
}

pub fn stop_all(root: &Path) -> Result<bool, String> {
    let _guard = lifecycle_lock(root)?;
    stop_instances(root, |_| true)
}

/// Stop every daemon of this user, of any workspace and compiler build.
pub fn stop_everywhere() -> usize {
    let mut stopped = Vec::new();
    for socket in transport::endpoints() {
        if let Ok((stream, _)) = open_channel(&socket, "", Channel::Control, false)
            && exchange(stream, &Request::Stop, &mut |_| {})
                .is_ok_and(|response| response.error.is_none())
        {
            stopped.push(socket);
        }
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline
        && stopped.iter().any(|socket| transport::connect(socket).is_ok())
    {
        std::thread::sleep(Duration::from_millis(50));
    }
    stopped.len()
}

/// Keep daemon startup excluded until the drained state has been detached.
pub fn clean(root: &Path) -> Result<bool, String> {
    let dependencies = crate::configuration::dependency_lock(root)?;
    let guard = lifecycle_lock(root)?;
    stop_instances(root, |_| true)?;
    if !root.join(".ebe").exists() {
        return Ok(false);
    }
    // Recover any interrupted edit before discarding its workspace state.
    ebe_engine::deps::Project::recover_pending(root)?;
    let detached = detach_generated(root, &guard)?;
    drop(guard);
    drop(dependencies);
    remove_detached(&detached)?;
    Ok(true)
}

fn instances(root: &Path) -> Vec<String> {
    let mut ids: Vec<_> = std::fs::read_dir(root.join(".ebe").join("builds"))
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    ids.sort();
    ids
}

fn stop_instances(root: &Path, includes: impl Fn(&str) -> bool) -> Result<bool, String> {
    let mut stopped = false;
    for id in instances(root).into_iter().filter(|id| includes(id)) {
        stopped |= stop_instance(root, &id)?;
    }
    Ok(stopped)
}

/// The endpoints a daemon of `id` may listen on: the one this environment computes, and the
/// one the daemon recorded, which differs when it was started with another `TMPDIR` or
/// `XDG_RUNTIME_DIR`.
fn daemon_endpoints(socket: PathBuf, info: Option<&DaemonInfo>) -> Vec<PathBuf> {
    let recorded = info.map(|info| info.endpoint.clone()).filter(|endpoint| *endpoint != socket);
    std::iter::once(socket).chain(recorded).collect()
}

/// The socket can close before the build and cache have drained. Wait for the instance lock
/// even if another client has already asked it to stop.
///
/// A daemon keeps the `TMPDIR` and `XDG_RUNTIME_DIR` of the terminal that started it, so this
/// environment may compute another endpoint than the one the daemon bound. The daemon's record
/// names the endpoint it bound, and a daemon that answers on neither endpoint is asked to stop
/// by signal.
fn stop_instance(root: &Path, id: &str) -> Result<bool, String> {
    let info = read_daemon_info(root, id);
    let endpoints = daemon_endpoints(transport::endpoint(root, id), info.as_ref());
    let deadline = Instant::now() + STOP_TIMEOUT;
    // A daemon that is still opening its workspace, or one that is already exiting, needs this
    // much before it answers again. Neither is signalled before it.
    let grace = Instant::now() + STOP_GRACE;
    let mut stopped = false;
    let mut signalled = false;
    loop {
        let mut reached = false;
        for endpoint in &endpoints {
            if let Ok((stream, _)) = open_channel(endpoint, "", Channel::Control, false) {
                reached = true;
                let response = exchange(stream, &Request::Stop, &mut |_| {})?;
                if let Some(error) = response.error {
                    return Err(error);
                }
                stopped = true;
            }
        }
        match try_lock_workspace(root, id, false)? {
            WorkspaceLock::Held(_) | WorkspaceLock::Missing => return Ok(stopped),
            WorkspaceLock::Busy => stopped = true,
        }
        if !reached && !signalled && Instant::now() >= grace {
            signalled = true;
            if let Some(pid) = info.as_ref().map(|info| info.pid) {
                signal_daemon(pid);
            }
        }
        if Instant::now() > deadline {
            return Err(stop_timeout(root, id, info.as_ref(), !reached));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// How long `stop_instance` waits for a daemon to release its workspace lock.
const STOP_TIMEOUT: Duration = Duration::from_secs(20);

/// How long `stop_instance` waits for a daemon that answers on neither endpoint before it
/// sends `SIGTERM`.
const STOP_GRACE: Duration = Duration::from_secs(2);

/// Ask a daemon that answers on neither endpoint to stop. It drains the same way a
/// `Request::Stop` does: it ends its builds, flushes the machine-wide cache and releases its
/// lock. `SIGKILL` is not used, because a daemon killed outright writes no cache.
#[cfg(unix)]
fn signal_daemon(pid: u32) {
    // A record of a daemon that is gone can name a process id that this client now has
    if pid == std::process::id() {
        return;
    }
    // SAFETY: sends a signal to a process, and does nothing but fail when it is gone.
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
}

#[cfg(not(unix))]
fn signal_daemon(_pid: u32) {}

/// Why a daemon still holds its workspace lock after `STOP_TIMEOUT`: what this process knows
/// about it and where to read what it did.
fn stop_timeout(root: &Path, id: &str, info: Option<&DaemonInfo>, unreachable: bool) -> String {
    let daemon = match info {
        Some(info) => format!("daemon {id} (pid {})", info.pid),
        None => format!("daemon {id}"),
    };
    let state = if !unreachable {
        "it was asked to stop and still holds the workspace lock"
    } else if info.is_some() {
        "it answers on neither its recorded endpoint nor the one computed here"
    } else {
        "it does not answer on its control socket"
    };
    let log = ebe_engine::state_dir(root, id).join("daemon.log");
    format!(
        "{daemon} did not stop within {} s, because {state}. Its log is {}",
        STOP_TIMEOUT.as_secs(),
        log.strip_prefix(root).unwrap_or(&log).display()
    )
}

/// Report the daemons that answer on their control channel, including older compiler builds.
pub fn statuses(root: &Path) -> Vec<(String, bool, String)> {
    let own = ebe_engine::client_build_id(root);
    instances(root)
        .into_iter()
        .filter_map(|id| {
            let endpoints = daemon_endpoints(
                transport::endpoint(root, &id),
                read_daemon_info(root, &id).as_ref(),
            );
            let (stream, _) = endpoints
                .into_iter()
                .find_map(|endpoint| open_channel(&endpoint, "", Channel::Control, false).ok())?;
            let info = exchange(stream, &Request::Status, &mut |_| {}).ok()?.info?;
            Some((id.clone(), compiler_build(&id) == own, info))
        })
        .collect()
}

/// Whether the daemon of this compiler build is listening for `root` (does not start one).
pub fn is_running(root: &Path) -> bool {
    let id = ebe_engine::client_build_id(root);
    open_daemon(root, &id, &transport::endpoint(root, &id), &id, Channel::Control, false).is_ok()
}

pub use crate::lsp_bridge::{lsp_bridge, lsp_without_project};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recorded_endpoint_is_tried_beside_the_computed_one() {
        let computed = PathBuf::from("/run/user/1000/ebe/0123456789abcdef.sock");
        let elsewhere = PathBuf::from("/tmp/ebe-1000/0123456789abcdef.sock");
        let recorded = DaemonInfo { pid: 7, endpoint: elsewhere.clone(), listening: true };
        assert_eq!(
            daemon_endpoints(computed.clone(), Some(&recorded)),
            vec![computed.clone(), elsewhere]
        );
        // the daemon was started in this environment after all
        let same = DaemonInfo { pid: 7, endpoint: computed.clone(), listening: true };
        assert_eq!(daemon_endpoints(computed.clone(), Some(&same)), vec![computed.clone()]);
        assert_eq!(daemon_endpoints(computed.clone(), None), vec![computed]);
    }

    #[test]
    fn only_an_endpoint_nothing_listens_at_is_silent() {
        let tried = |kinds: &[io::ErrorKind]| {
            Unreached(
                kinds
                    .iter()
                    .map(|&kind| (PathBuf::from("/x.sock"), io::Error::from(kind)))
                    .collect(),
            )
        };
        assert!(tried(&[io::ErrorKind::NotFound, io::ErrorKind::ConnectionRefused]).silent());
        // a daemon that is slow to reply, or one this process may not talk to, is not lost
        for kind in
            [io::ErrorKind::Other, io::ErrorKind::WouldBlock, io::ErrorKind::PermissionDenied]
        {
            assert!(!tried(&[io::ErrorKind::NotFound, kind]).silent(), "{kind:?}");
        }
        assert!(tried(&[io::ErrorKind::NotFound, io::ErrorKind::PermissionDenied]).denied());
    }

    #[test]
    fn the_timeout_names_the_process_and_the_log() {
        let root = Path::new("/work/demo");
        let info = DaemonInfo {
            pid: 42,
            endpoint: PathBuf::from("/tmp/ebe-1000/0123456789abcdef.sock"),
            listening: true,
        };
        let message = stop_timeout(root, "0.1.0-0123456789abcdef", Some(&info), true);
        assert!(message.contains("(pid 42)"), "{message}");
        let log =
            Path::new(".ebe").join("builds").join("0.1.0-0123456789abcdef").join("daemon.log");
        assert!(message.contains(&log.display().to_string()), "{message}");
        assert!(message.contains("answers on neither"), "{message}");

        // a daemon that left no record is reported without a process
        let message = stop_timeout(root, "0.1.0-0123456789abcdef", None, true);
        assert!(message.starts_with("daemon 0.1.0-0123456789abcdef did not stop"), "{message}");
        assert!(message.contains("does not answer on its control socket"), "{message}");
        assert!(!message.contains("pid"), "{message}");
    }
}
