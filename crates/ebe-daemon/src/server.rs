//! The daemon process: accept loop, command-line requests and lifecycle.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ebe_engine::{BuildOptions, Engine, FileDiagnostic, Progress, View};
use ebe_ide::IdeEngine;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinSet;

#[cfg(unix)]
use crate::configuration::still_at;
use crate::configuration::{
    Configuration, compiler_build, lifecycle_lock, remove_stale_endpoint_files,
};
use crate::proto::{Channel, Hello, HelloReply, ProgressFrame, Request, Response, WireDiagnostic};
use crate::transport::{self, Gate, Listener, StdStream, Stream};

pub(crate) struct Shared {
    pub engine: Arc<Engine>,
    pub version: String,
    config: Configuration,
    /// For a configured daemon, whose builds depend on what it was started in: the system
    /// version it builds for at least, which its build context has.
    context_minimum: Option<Option<String>>,
    connections: AtomicUsize,
    last_activity: Mutex<Instant>,
    shutdown: mpsc::UnboundedSender<Shutdown>,
    pub disk_revision: watch::Sender<u64>,
    pub refresh_requested: mpsc::UnboundedSender<oneshot::Sender<()>>,
    /// The log that stderr writes to, for a daemon started in the background.
    log: Option<PathBuf>,
}

impl Shared {
    fn touch(&self) {
        *self.last_activity.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
    }
}

fn idle_timeout() -> Duration {
    let secs =
        std::env::var("EBE_DAEMON_IDLE_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(900);
    Duration::from_secs(secs)
}

pub(crate) enum WorkspaceLock {
    Missing,
    Busy,
    Held(File),
}

/// The file whose lock says which process is the daemon of a compiler build for the
/// workspace.
///
/// On Unix it lives in the build's directory under `.ebe`. Windows cannot rename a directory
/// while a file in it is open, and clean renames `.ebe`, so there it sits beside the daemon's
/// endpoint.
fn lock_path(root: &Path, build_id: &str) -> PathBuf {
    #[cfg(unix)]
    {
        ebe_engine::state_dir(root, build_id).join("daemon.lock")
    }
    #[cfg(windows)]
    {
        transport::endpoint(root, build_id).with_extension("lock")
    }
}

/// Clean can detach the directory while a process is waiting to lock it. A lock
/// on that detached inode conveys no ownership of the current workspace.
pub(crate) fn try_lock_workspace(
    root: &Path,
    build_id: &str,
    create: bool,
) -> Result<WorkspaceLock, String> {
    let dir = ebe_engine::state_dir(root, build_id);
    if create {
        fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let path = lock_path(root, build_id);
    #[cfg(windows)]
    {
        if !create && !dir.exists() {
            return Ok(WorkspaceLock::Missing);
        }
        transport::secure_dir(&path)?;
    }
    let lock = match OpenOptions::new().create(true).truncate(false).write(true).open(&path) {
        Ok(lock) => lock,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(WorkspaceLock::Missing),
        Err(e) => return Err(format!("cannot open {}: {e}", path.display())),
    };
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(WorkspaceLock::Busy),
        Err(TryLockError::Error(e)) => return Err(format!("cannot lock {}: {e}", path.display())),
    }
    same_lock(lock, &path)
}

#[cfg(windows)]
fn same_lock(lock: File, _path: &Path) -> Result<WorkspaceLock, String> {
    // Clean never moves the lock file on Windows.
    Ok(WorkspaceLock::Held(lock))
}

#[cfg(unix)]
fn same_lock(lock: File, path: &Path) -> Result<WorkspaceLock, String> {
    match still_at(&lock, path).map_err(|e| format!("cannot stat {}: {e}", path.display()))? {
        Some(true) => Ok(WorkspaceLock::Held(lock)),
        Some(false) => Ok(WorkspaceLock::Busy),
        None => Ok(WorkspaceLock::Missing),
    }
}

/// What a client needs to stop a daemon it cannot reach at the endpoint its own environment
/// computes: the process, and where that process listens.
///
/// A daemon takes the environment of the terminal that started it, so `TMPDIR` and
/// `XDG_RUNTIME_DIR` differ from another terminal's. Its record says where it bound anyway.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct DaemonInfo {
    /// The process that holds the workspace lock.
    pub pid: u32,
    /// The socket (Unix) or endpoint file (Windows) the daemon binds.
    pub endpoint: PathBuf,
    /// Whether the daemon listens there now: not while it opens its workspace, and not once
    /// it has begun to stop. One that says it listens and cannot be connected to is lost.
    #[serde(default)]
    pub listening: bool,
}

/// The file in which the daemon of a compiler build records itself.
fn info_path(root: &Path, build_id: &str) -> PathBuf {
    ebe_engine::state_dir(root, build_id).join("daemon.info")
}

/// The record of the daemon that holds the workspace lock of `build_id`, if it left one. A
/// daemon that was killed outright leaves a stale record, which a client reads only while a
/// process still holds the lock.
pub fn read_daemon_info(root: &Path, build_id: &str) -> Option<DaemonInfo> {
    let text = fs::read_to_string(info_path(root, build_id)).ok()?;
    serde_json::from_str(&text).ok()
}

/// The record of this process as the daemon of a build, removed when the daemon releases its
/// workspace lock.
struct InfoFile {
    path: PathBuf,
    endpoint: PathBuf,
}

impl InfoFile {
    /// Write the record of this process, which does not listen yet.
    fn write(root: &Path, build_id: &str, endpoint: &Path) -> Option<InfoFile> {
        let file = InfoFile { path: info_path(root, build_id), endpoint: endpoint.to_owned() };
        file.store(false).ok()?;
        Some(file)
    }

    /// Write the record under another name and rename it, so that a client never reads half
    /// of it.
    fn store(&self, listening: bool) -> io::Result<()> {
        let info =
            DaemonInfo { pid: std::process::id(), endpoint: self.endpoint.clone(), listening };
        let text = serde_json::to_string(&info).map_err(io::Error::other)?;
        let partial = self.path.with_extension("partial");
        fs::write(&partial, text).and_then(|()| fs::rename(&partial, &self.path))
    }
}

impl Drop for InfoFile {
    fn drop(&mut self) {
        // A client that finds the lock busy has a record to read, so the record goes first.
        let _ = fs::remove_file(&self.path);
    }
}

pub(crate) fn detach_generated(root: &Path, _lock: &File) -> Result<PathBuf, String> {
    for sequence in 0.. {
        let detached = root.join(format!(".ebe-clean-{}-{sequence}", std::process::id()));
        #[cfg_attr(windows, allow(unused_mut))]
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        match builder.create(&detached) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("cannot create {}: {e}", detached.display())),
        }
        if let Err(e) = fs::rename(root.join(".ebe"), detached.join(".ebe")) {
            let _ = fs::remove_dir(&detached);
            return Err(format!("cannot detach .ebe: {e}"));
        }
        return Ok(detached);
    }
    unreachable!()
}

pub(crate) fn remove_detached(path: &Path) -> Result<(), String> {
    // with the core library's sources, which are read-only
    ebe_cache::shared::remove_tree(path)
        .map_err(|e| format!("cannot remove {}: {e}", path.display()))
}

/// Set when a signal asks the daemon to stop before its runtime waits for one: opening a large
/// workspace can take longer than the client that wants the daemon gone waits for it.
#[cfg(unix)]
static TERMINATION_REQUESTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Make `SIGTERM` ask this process to drain and exit before its runtime exists, so that a
/// client's stop request never kills a daemon that is still opening its workspace.
#[cfg(unix)]
fn handle_termination_early() {
    extern "C" fn on_signal(_: libc::c_int) {
        TERMINATION_REQUESTED.store(true, Ordering::SeqCst);
    }
    // SAFETY: the handler only stores to an atomic, which is async-signal-safe.
    unsafe { libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t) };
}

enum Shutdown {
    Exit,
    Stop(StdStream),
}

/// Run the daemon for `root` until it is stopped or idle. Returns immediately when another
/// daemon already serves the workspace.
pub fn run(
    root: &Path,
    config: Configuration,
    background: bool,
    build: bool,
    editor: bool,
) -> Result<(), String> {
    let root = dunce::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let startup = lifecycle_lock(&root)?;
    config.apply()?;
    // the variables the packages declare are in what a client compares (see `handshake`);
    // the fingerprints of builds have them where they matter, in a Rust archive's key
    let minimum = if config.is_default() { None } else { config.minimum(&root) };
    let build_context = if config.is_default() {
        None
    } else {
        match Configuration::set_minimum(minimum.as_deref()) {
            Ok(()) => Some(Configuration::build_context(minimum.as_deref(), &[])?),
            Err(error) if build => return Err(error),
            Err(_) => None,
        }
    };
    let version = ebe_engine::build_id(&root);
    let build_id = config.instance(&version);
    let socket = transport::endpoint(&root, &build_id);
    transport::secure_dir(&socket)?;
    #[cfg(unix)]
    handle_termination_early();
    let waiting = Instant::now();
    let lock = loop {
        if let WorkspaceLock::Held(lock) = try_lock_workspace(&root, &build_id, true)? {
            break lock;
        }
        // the daemon that has the lock may listen elsewhere than this process would
        let recorded = || {
            read_daemon_info(&root, &build_id)
                .is_some_and(|info| info.listening && transport::connect(&info.endpoint).is_ok())
        };
        if transport::connect(&socket).is_ok()
            || recorded()
            || waiting.elapsed() > Duration::from_secs(5)
        {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let own = ebe_engine::state_dir(&root, &build_id);
    // A client whose `TMPDIR` or `XDG_RUNTIME_DIR` differs from this daemon's cannot compute
    // the endpoint below, and stops the daemon by this record and a signal instead. It is
    // written at once, so that a record of a daemon that is gone is never read as this one's.
    let info = InfoFile::write(&root, &build_id, &socket);
    mark_used(&own);
    let log_path = background.then(|| own.join("daemon.log"));
    let mut log = if let Some(path) = &log_path {
        rotate_log(path);
        Some(
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .map_err(|e| format!("cannot open {}: {e}", path.display()))?,
        )
    } else {
        None
    };
    let opening = Instant::now();
    // an editor is served also when the manifest cannot be read: it shows what is wrong
    let open = if editor { Engine::open_instance_tolerant } else { Engine::open_instance };
    let engine = match open(&root, &version, &build_id, build_context.clone()) {
        Ok(engine) => Arc::new(engine),
        Err(error) => {
            if let Some(log) = &mut log {
                let _ = writeln!(log, "error: {error}");
            }
            return Err(error);
        }
    };
    let opened = opening.elapsed();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        // Compilation runs in `spawn_blocking` / `par::map`; a few async workers suffice
        // for socket accept, LSP forwarding and timers without spawning 16+ 16 MiB stacks
        // on daemon startup.
        .worker_threads(2)
        .enable_all()
        // requests are compiled on blocking threads, and the compiler recurses along the
        // nesting of the source, as far as the parser's limit
        .thread_stack_size(16 << 20)
        .build()
        .map_err(|e| e.to_string())?;
    let bound = transport::bind(&socket)?;
    if let Some(info) = &info {
        let _ = info.store(true);
    }
    drop(startup);
    let stale_root = root.clone();
    let stale_id = build_id.clone();
    let result = (|| {
        if let Some(log) = &log {
            redirect_log(log)?;
        }
        eprintln!("ebe daemon: listening on {}", socket.display());
        runtime.block_on(async {
            tokio::task::spawn_blocking(move || {
                remove_stale_builds(&stale_root, &stale_id);
                remove_stale_endpoint_files();
            });
            let listener = Listener::new(bound).map_err(|e| e.to_string())?;
            let context_minimum = build_context.is_some().then_some(minimum);
            Ok::<_, String>(
                serve(
                    engine.clone(),
                    listener,
                    info.as_ref(),
                    opened,
                    log_path.clone(),
                    config,
                    context_minimum,
                    version,
                )
                .await,
            )
        })
    })();
    transport::unbind(&socket);
    // Dropping the runtime also waits for any blocking editor query or cache sync
    // that outlived its async task.
    drop(runtime);
    let cache_result = engine.sync_cache();
    drop(engine);
    // what is still to be written to the machine-wide cache
    ebe_cache::shared::flush();
    mark_used(&own);
    let requests = result?;
    // Especially on Windows, release all state files before acknowledging the stop.
    #[cfg(windows)]
    release_log(log.take());
    drop(log);
    // The record goes before the lock: a client that finds the lock busy reads the record of
    // the daemon that holds it.
    drop(info);
    drop(lock);
    for command in requests {
        if let Shutdown::Stop(stream) = command {
            send_shutdown_reply(stream, &cache_result, "daemon stopped");
        }
    }
    cache_result
}

#[cfg(unix)]
fn redirect_log(log: &File) -> Result<(), String> {
    use std::os::fd::AsRawFd as _;
    // SAFETY: the file descriptor is live and dup2 makes stderr independently own it.
    if unsafe { libc::dup2(log.as_raw_fd(), libc::STDERR_FILENO) } == -1 {
        return Err(format!(
            "cannot redirect stderr to the daemon log: {}",
            io::Error::last_os_error()
        ));
    }
    Ok(())
}

/// The standard library looks up the standard error handle on every write, so replacing it
/// sends everything after to the log. The log stays open as long as `log` does.
#[cfg(windows)]
fn redirect_log(log: &File) -> Result<(), String> {
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::System::Console::{STD_ERROR_HANDLE, SetStdHandle};
    // SAFETY: the handle is live for as long as `log`, which outlives every write to stderr
    // until `release_log` puts the null handle back.
    if unsafe { SetStdHandle(STD_ERROR_HANDLE, log.as_raw_handle()) } == 0 {
        return Err(format!(
            "cannot redirect stderr to the daemon log: {}",
            io::Error::last_os_error()
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn release_log(log: Option<File>) {
    use windows_sys::Win32::System::Console::{STD_ERROR_HANDLE, SetStdHandle};
    if log.is_some() {
        // SAFETY: a null standard handle makes writes to stderr quietly do nothing.
        unsafe { SetStdHandle(STD_ERROR_HANDLE, std::ptr::null_mut()) };
    }
    drop(log);
}

fn send_shutdown_reply(mut stream: StdStream, result: &Result<(), String>, message: &str) {
    let response = match result {
        Ok(()) => Response { info: Some(message.to_owned()), ..Response::default() },
        Err(error) => Response { error: Some(error.clone()), ..Response::default() },
    };
    if let Ok(answer) = serde_json::to_string(&response) {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
        let _ = writeln!(stream, "{answer}");
    }
}

/// Resolves when the platform asks the daemon to stop: a client sends `SIGTERM` when it cannot
/// reach the daemon's control socket, which it may not be able to compute from its own
/// environment. The stop drains the same way as a `Request::Stop`.
#[cfg(unix)]
async fn termination_requested(signal: &mut Option<tokio::signal::unix::Signal>) {
    match signal {
        Some(signal) => {
            signal.recv().await;
        }
        None => std::future::pending::<()>().await,
    }
}

#[cfg(not(unix))]
async fn termination_requested(_signal: &mut ()) {
    std::future::pending::<()>().await
}

#[allow(clippy::too_many_arguments)]
async fn serve(
    engine: Arc<Engine>,
    listener: Listener,
    info: Option<&InfoFile>,
    opened: Duration,
    log: Option<PathBuf>,
    config: Configuration,
    context_minimum: Option<Option<String>>,
    version: String,
) -> Vec<Shutdown> {
    let (shutdown, mut commands) = mpsc::unbounded_channel();
    let (closing, _) = watch::channel(false);
    let (disk_revision, _) = watch::channel(engine.disk_revision());
    let (refresh_requested, saves) = mpsc::unbounded_channel();
    let shared = Arc::new(Shared {
        version,
        config,
        context_minimum,
        engine,
        connections: AtomicUsize::new(0),
        last_activity: Mutex::new(Instant::now()),
        shutdown,
        disk_revision,
        refresh_requested,
        log,
    });
    eprintln!(
        "ebe daemon {} serving {} (pid {}), opened in {:.1} ms",
        shared.version,
        shared.engine.root().display(),
        std::process::id(),
        opened.as_secs_f64() * 1000.0
    );

    let idle = tokio::spawn(maintain_cache(shared.clone()));
    let refresh = tokio::spawn(refresh_disk(shared.clone(), saves));
    #[cfg(unix)]
    let mut terminate =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
    #[cfg(not(unix))]
    let mut terminate = ();
    let mut clients = JoinSet::new();
    let first = loop {
        // A signal that arrived before this runtime could wait for one
        #[cfg(unix)]
        if TERMINATION_REQUESTED.load(Ordering::SeqCst) {
            eprintln!("ebe daemon: asked to stop by a signal, draining");
            break Shutdown::Exit;
        }
        tokio::select! {
            biased;
            Some(command) = commands.recv() => break command,
            _ = termination_requested(&mut terminate) => {
                eprintln!("ebe daemon: asked to stop by a signal, draining");
                break Shutdown::Exit;
            }
            Some(result) = clients.join_next(), if !clients.is_empty() => {
                if let Err(e) = result {
                    eprintln!("ebe daemon: {e}");
                }
            }
            accepted = listener.accept() => {
                let Ok(stream) = accepted else { continue };
                let shared = shared.clone();
                let closing = closing.subscribe();
                let gate = listener.gate();
                shared.connections.fetch_add(1, Ordering::SeqCst);
                clients.spawn(async move {
                    connection(stream, &gate, &shared, closing).await;
                    shared.connections.fetch_sub(1, Ordering::SeqCst);
                });
            }
        }
    };
    // Before the socket closes: draining can take as long as a build, and a client must not
    // take the daemon for a lost one meanwhile.
    if let Some(info) = info {
        let _ = info.store(false);
    }
    drop(listener);
    closing.send_replace(true);
    idle.abort();
    refresh.abort();
    while let Some(result) = clients.join_next().await {
        if let Err(e) = result {
            eprintln!("ebe daemon: {e}");
        }
    }
    let mut requests = vec![first];
    while let Ok(command) = commands.try_recv() {
        requests.push(command);
    }
    requests
}

/// A log larger than this is moved to `daemon.log.1` when a daemon starts.
const LOG_ROTATE_BYTES: u64 = 1 << 20;
/// A log that grows past this while a daemon runs is emptied.
const LOG_TRUNCATE_BYTES: u64 = 8 << 20;

/// Keep one earlier log, so that a long-lived workspace does not keep every log ever written.
fn rotate_log(path: &Path) {
    if fs::metadata(path).is_ok_and(|m| m.len() > LOG_ROTATE_BYTES) {
        let mut previous = path.as_os_str().to_owned();
        previous.push(".1");
        let _ = fs::rename(path, previous);
    }
}

/// Empty a log that has grown too large. stderr writes to it in append mode, so later lines
/// start at the new end rather than leaving a hole.
fn truncate_log(path: &Path) {
    if fs::metadata(path).is_ok_and(|m| m.len() > LOG_TRUNCATE_BYTES)
        && let Ok(file) = OpenOptions::new().write(true).open(path)
        && file.set_len(0).is_ok()
    {
        eprintln!("ebe daemon: the log grew past {} MiB and was emptied", LOG_TRUNCATE_BYTES >> 20);
    }
}

/// Note when a compiler build last served the workspace, for `remove_stale_builds`.
fn mark_used(own: &Path) {
    let _ = fs::create_dir_all(own);
    let _ = fs::write(own.join("last-used"), format!("{}\n", std::process::id()));
}

/// How long the directory of a compiler build that no daemon serves is kept.
const STALE_AFTER: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// How many directories of other compiler builds are kept however recent they are.
const KEEP_BUILDS: usize = 3;

/// Remove the directories of compiler builds that no daemon serves, once they are a week old
/// or more than a few, and what the workspace held before builds had directories of their
/// own.
fn remove_stale_builds(root: &Path, own_id: &str) {
    let builds = root.join(".ebe").join("builds");
    let mut others: Vec<(std::time::SystemTime, String, PathBuf)> = fs::read_dir(&builds)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let id = e.file_name().to_string_lossy().into_owned();
            let path = e.path();
            let used = fs::metadata(path.join("last-used"))
                .or_else(|_| fs::metadata(&path))
                .ok()?
                .modified()
                .ok()?;
            (id != own_id).then_some((used, id, path))
        })
        .collect();
    // newest first
    others.sort_by_key(|b| std::cmp::Reverse(b.0));
    let current_build = compiler_build(own_id);
    let mut recent = BTreeSet::new();
    for (_, id, _) in &others {
        if recent.len() == KEEP_BUILDS {
            break;
        }
        let build = compiler_build(id);
        if build != current_build {
            recent.insert(build);
        }
    }
    let now = std::time::SystemTime::now();
    for (used, id, path) in &others {
        let old = now.duration_since(*used).is_ok_and(|age| age > STALE_AFTER);
        let build = compiler_build(id);
        if !old && (build == current_build || recent.contains(build)) {
            continue;
        }
        // a build whose daemon still runs keeps its directory
        if let Ok(WorkspaceLock::Held(lock)) = try_lock_workspace(root, id, false) {
            let removed = ebe_cache::shared::remove_tree(path);
            drop(lock);
            if removed.is_ok() {
                eprintln!(
                    "ebe daemon: removed the files of compiler build {id}, unused since {}",
                    age_text(now, *used)
                );
            }
        }
    }
    // before each build had a directory of its own
    let dot_ebe = root.join(".ebe");
    for file in [
        "cache.redb",
        "cache.redb.corrupt",
        "daemon.log",
        "daemon.log.1",
        "core-test/cache.redb",
        "web/cache.redb",
    ] {
        let _ = fs::remove_file(dot_ebe.join(file));
    }
    for dir in ["core", "build/obj", "build/.objects"] {
        let _ = ebe_cache::shared::remove_tree(&dot_ebe.join(dir));
    }
    #[cfg(unix)]
    if let Ok(lock) = OpenOptions::new().write(true).open(dot_ebe.join("daemon.lock"))
        && lock.try_lock().is_ok()
    {
        let _ = fs::remove_file(dot_ebe.join("daemon.lock"));
    }
}

fn age_text(now: std::time::SystemTime, then: std::time::SystemTime) -> String {
    let days = now.duration_since(then).map_or(0, |d| d.as_secs() / 86_400);
    if days == 0 { "today".to_string() } else { format!("{days} days ago") }
}

async fn maintain_cache(shared: Arc<Shared>) {
    let limit = idle_timeout();
    let mut ticks = 0u64;
    loop {
        tokio::time::sleep(Duration::from_secs(1).min(limit)).await;
        ticks += 1;
        if ticks.is_multiple_of(30)
            && let Some(log) = &shared.log
        {
            truncate_log(log);
        }
        if shared.engine.cache_unsynced() {
            let engine = shared.engine.clone();
            match tokio::task::spawn_blocking(move || engine.sync_cache()).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => eprintln!("ebe daemon: {e}"),
                Err(e) => eprintln!("ebe daemon: {e}"),
            }
        }
        let quiet = shared.last_activity.lock().unwrap_or_else(|e| e.into_inner()).elapsed();
        if ticks.is_multiple_of(60) && quiet >= Duration::from_secs(60) {
            let engine = shared.engine.clone();
            let _ = tokio::task::spawn_blocking(move || engine.compact_cache()).await;
        }
        if shared.connections.load(Ordering::SeqCst) == 0 && quiet >= limit {
            let engine = shared.engine.clone();
            let _ = tokio::task::spawn_blocking(move || engine.compact_cache()).await;
            eprintln!("ebe daemon: idle, exiting");
            let _ = shared.shutdown.send(Shutdown::Exit);
            return;
        }
    }
}

/// Whether a filesystem event path should trigger a workspace refresh (ignores `.ebe` build
/// caches and `.git` internals).
fn watch_relevant(event: &notify::Event) -> bool {
    if matches!(event.kind, notify::EventKind::Access(_)) {
        return false;
    }
    if event.paths.is_empty() {
        return true;
    }
    event.paths.iter().any(|path| {
        !path.components().any(|c| matches!(c.as_os_str().to_str(), Some(".ebe" | ".git")))
    })
}

async fn refresh_disk(
    shared: Arc<Shared>,
    mut saves: mpsc::UnboundedReceiver<oneshot::Sender<()>>,
) {
    use notify::{RecursiveMode, Watcher};
    use std::collections::BTreeSet;

    let (fs_tx, mut fs_rx) = mpsc::unbounded_channel::<()>();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(event) = res
            && watch_relevant(&event)
        {
            let _ = fs_tx.send(());
        }
    })
    .ok();
    let mut watched: BTreeSet<PathBuf> = BTreeSet::new();
    let sync_watches = |watcher: &mut Option<notify::RecommendedWatcher>,
                        watched: &mut BTreeSet<PathBuf>| {
        let Some(w) = watcher.as_mut() else { return };
        for dir in shared.engine.watch_roots() {
            if !watched.contains(&dir) && w.watch(&dir, RecursiveMode::Recursive).is_ok() {
                watched.insert(dir);
            }
        }
    };
    sync_watches(&mut watcher, &mut watched);

    // With native OS watching active, polling is only a slow 30s safety net; if OS watching
    // failed to initialize, fall back to the 2s poll interval.
    let period = if watcher.is_some() { Duration::from_secs(30) } else { Duration::from_secs(2) };
    let mut ticks = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        let mut waiting = Vec::new();
        let mut from_watcher = false;
        tokio::select! {
            _ = ticks.tick() => {}
            Some(()) = fs_rx.recv() => { from_watcher = true; }
            Some(saved) = saves.recv() => waiting.push(saved),
        }
        if from_watcher && waiting.is_empty() {
            // Brief debounce so bursts of atomic-save renames coalesce into one disk scan.
            tokio::time::sleep(Duration::from_millis(50)).await;
            while fs_rx.try_recv().is_ok() {}
        }
        while let Ok(saved) = saves.try_recv() {
            waiting.push(saved);
        }
        if waiting.is_empty() && shared.disk_revision.receiver_count() == 0 {
            continue;
        }
        let engine = shared.engine.clone();
        match tokio::task::spawn_blocking(move || {
            engine.sync_disk();
            engine.disk_revision()
        })
        .await
        {
            Ok(revision) => {
                sync_watches(&mut watcher, &mut watched);
                shared.disk_revision.send_if_modified(|last| {
                    let changed = *last != revision;
                    *last = revision;
                    changed
                });
            }
            Err(e) => eprintln!("ebe daemon: {e}"),
        }
        for saved in waiting {
            let _ = saved.send(());
        }
    }
}

async fn read_line(stream: &mut Stream) -> Option<String> {
    // byte-wise: an LSP client may send its first message right behind the handshake
    let mut line = Vec::new();
    loop {
        let byte = stream.read_u8().await.ok()?;
        if byte == b'\n' {
            break;
        }
        line.push(byte);
        if line.len() > 4096 {
            return None;
        }
    }
    String::from_utf8(line).ok()
}

async fn connection(
    mut stream: Stream,
    gate: &Gate,
    shared: &Arc<Shared>,
    mut closing: watch::Receiver<bool>,
) {
    let admitted = tokio::select! {
        biased;
        _ = closing.changed() => return,
        admitted = gate.admit(&mut stream) => admitted,
    };
    if !admitted {
        eprintln!("ebe daemon: refused a connection from another user");
        return;
    }
    let channel = tokio::select! {
        biased;
        _ = closing.changed() => return,
        channel = handshake(&mut stream, shared) => channel,
    };
    match channel {
        Some((Channel::Lsp, _)) => {
            crate::lsp::serve(stream, shared.clone(), closing).await;
            shared.touch();
        }
        Some((channel @ (Channel::Cli | Channel::Control), watched)) => {
            let mut reader = BufReader::new(&mut stream);
            let mut line = String::new();
            tokio::select! {
                biased;
                _ = closing.changed() => return,
                read = reader.read_line(&mut line) => if read.is_err() { return; },
            }
            let Ok(request) = serde_json::from_str::<Request>(line.trim()) else { return };
            if channel == Channel::Control && !matches!(request, Request::Status | Request::Stop) {
                let response = Response {
                    error: Some(
                        "a client of another compiler build can only ask for the status or stop"
                            .into(),
                    ),
                    ..Response::default()
                };
                let text = serde_json::to_string(&response).unwrap_or_default();
                let _ = stream.write_all(format!("{text}\n").as_bytes()).await;
                return;
            }
            if matches!(request, Request::Stop) {
                if let Ok(stream) = stream.into_std() {
                    let _ = shared.shutdown.send(Shutdown::Stop(stream));
                }
                return;
            }

            if let Request::Watch { after } = request {
                // the answer waits for a change, for as long as the client is there to hear it
                let revision = tokio::select! {
                    biased;
                    _ = closing.changed() => return,
                    _ = stream.read_u8() => return,
                    revision = changed_since(shared, after) => revision,
                };
                let response = Response { revision: Some(revision), ..Response::default() };
                let text = serde_json::to_string(&response).unwrap_or_default();
                let _ = tokio::time::timeout(Duration::from_secs(5), async {
                    stream.write_all(format!("{text}\n").as_bytes()).await?;
                    stream.shutdown().await
                })
                .await;
                shared.touch();
                return;
            }

            let engine = shared.engine.clone();
            let version = shared.version.clone();
            let config = shared.config.clone();
            let progress = Progress::new();
            let reported = progress.clone();
            let mut work = tokio::task::spawn_blocking(move || {
                ebe_engine::ice::catch(|| handle(&engine, &version, &config, request, &reported))
                    .unwrap_or_else(|ice| Response {
                        error: Some(ice.to_string()),
                        ..Response::default()
                    })
            });
            // While the work goes on, a client that shows it is told how far it is: when
            // there is news, and not more often than it can show. The threads doing the
            // work only count; nothing is sent from them.
            let mut news = tokio::time::interval(PROGRESS_INTERVAL);
            news.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut listening = watched;
            let mut sent = progress.version();
            let joined = loop {
                tokio::select! {
                    biased;
                    joined = &mut work => break joined,
                    _ = news.tick(), if listening => {
                        if progress.version() != sent {
                            (sent, listening) = send_progress(&mut stream, &progress).await;
                        }
                    }
                }
            };
            // where the work ended, so that what the client showed last is not behind it
            if listening && progress.version() != sent {
                let _ = send_progress(&mut stream, &progress).await;
            }
            let response = joined.unwrap_or_else(|e| Response {
                error: Some(format!("internal compiler error: {e}")),
                ..Response::default()
            });
            let text = serde_json::to_string(&response).unwrap_or_default();
            let _ = tokio::time::timeout(Duration::from_secs(5), async {
                stream.write_all(format!("{text}\n").as_bytes()).await?;
                stream.shutdown().await
            })
            .await;
            shared.touch();
        }
        None => {}
    }
}

/// The disk revision, once it is not `after`.
///
/// Scans run only while someone listens for revisions, so a change made since the build that
/// reported `after` may not have been looked at: a scan is asked for first.
async fn changed_since(shared: &Arc<Shared>, after: u64) -> u64 {
    let mut revisions = shared.disk_revision.subscribe();
    let (done, scanned) = oneshot::channel();
    if shared.refresh_requested.send(done).is_ok() {
        let _ = scanned.await;
    }
    loop {
        let current = *revisions.borrow_and_update();
        if current != after {
            return current;
        }
        if revisions.changed().await.is_err() {
            // the daemon is closing; the connection goes with it
            std::future::pending::<()>().await;
        }
    }
}

/// How often a client that shows a build's progress is told of it, at most.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(50);

/// Tell the client how far the work is; the version of what was sent, and whether the
/// client is still there to be told more. The work goes on either way.
async fn send_progress(stream: &mut Stream, progress: &Progress) -> (u64, bool) {
    let version = progress.version();
    let frame = ProgressFrame { progress: progress.snapshot() };
    let text = serde_json::to_string(&frame).unwrap_or_default();
    let written = tokio::time::timeout(
        Duration::from_secs(1),
        stream.write_all(format!("{text}\n").as_bytes()),
    )
    .await;
    (version, matches!(written, Ok(Ok(()))))
}

/// The channel a client asks for, and whether it shows the progress of what it asks.
async fn handshake(stream: &mut Stream, shared: &Shared) -> Option<(Channel, bool)> {
    let hello: Hello = serde_json::from_str(&read_line(stream).await?).ok()?;
    // a client of another build has a daemon of its own; it reaches this one only to ask
    // how it is or to stop it
    let ok = hello.version == shared.version || hello.channel == Channel::Control;
    let (build_context, build_env) = match &shared.context_minimum {
        Some(minimum) => {
            let declared = shared.engine.workspace().declared_env();
            (Configuration::build_context(minimum.as_deref(), &declared).ok(), declared)
        }
        None => (None, Vec::new()),
    };
    let reply = serde_json::to_string(&HelloReply {
        ok,
        version: shared.version.clone(),
        build_context,
        build_env,
    })
    .ok()?;
    stream.write_all(format!("{reply}\n").as_bytes()).await.ok()?;
    shared.touch();
    if ok {
        Some((hello.channel, hello.progress && hello.channel == Channel::Cli))
    } else {
        eprintln!("ebe daemon: turned away a client of build {}", hello.version);
        None
    }
}

/// A response with what the engine counted and timed since `start`, when it was opened for
/// one request of this process.
fn measured(engine: &Engine, start: Instant) -> Response {
    let mut timings = engine.timings();
    timings.total = start.elapsed().as_micros() as u64;
    Response { counters: Some(engine.counters()), timings: Some(timings), ..Response::default() }
}

/// Check the core library and its tests using the separate core-test cache.
pub fn check_core_in_process(root: &Path, progress: &Progress) -> Result<Response, String> {
    let start = Instant::now();
    let engine =
        Engine::open_scoped(root, &ebe_engine::build_id(root), ebe_engine::TestScope::Core)?;
    let diagnostics = ebe_engine::ice::catch(|| {
        engine.sync_disk();
        engine.diagnostics_reporting(View::Disk, progress)
    })
    .map_err(|ice| ice.to_string())?;
    Ok(Response { diagnostics: wire(diagnostics), ..measured(&engine, start) })
}

/// Build the project generated for a single doc-test invocation.
pub fn build_tests_in_process(
    root: &Path,
    options: BuildOptions,
    progress: &Progress,
) -> Result<Response, String> {
    build_scoped_tests_in_process(root, options, progress, ebe_engine::TestScope::Project)
}

/// Build the core library's tests in their separate cache.
pub fn build_core_tests_in_process(
    root: &Path,
    options: BuildOptions,
    progress: &Progress,
) -> Result<Response, String> {
    build_scoped_tests_in_process(root, options, progress, ebe_engine::TestScope::Core)
}

/// The examples in the core library's doc comments as tests, from the copy of the library
/// that `ebe test --doc --core` wrote under `.ebe/core-doctest/core`.
pub fn build_core_doc_tests_in_process(
    root: &Path,
    options: BuildOptions,
    progress: &Progress,
) -> Result<Response, String> {
    build_scoped_tests_in_process(root, options, progress, ebe_engine::TestScope::CoreDoc)
}

fn build_scoped_tests_in_process(
    root: &Path,
    options: BuildOptions,
    progress: &Progress,
    scope: ebe_engine::TestScope,
) -> Result<Response, String> {
    let start = Instant::now();
    let engine = Engine::open_scoped(root, &ebe_engine::build_id(root), scope)?;
    let result = ebe_engine::ice::catch(|| engine.build_tests_reporting(options, progress))
        .map_err(|ice| ice.to_string())?;
    Ok(Response {
        diagnostics: wire(result.diagnostics),
        output: result.output,
        error: result.error,
        info: (!result.notes.is_empty()).then(|| result.notes.join("\n")),
        tests: result.tests,
        ..measured(&engine, start)
    })
}

fn wire(
    diagnostics: impl IntoIterator<Item = (PathBuf, Vec<FileDiagnostic>)>,
) -> Vec<WireDiagnostic> {
    diagnostics
        .into_iter()
        .flat_map(|(path, diags)| {
            diags.into_iter().map(move |d| WireDiagnostic {
                path: path.clone(),
                span: d.span,
                error: d.severity == ebe_engine::Severity::Error,
                message: d.message,
                notes: d.notes,
                code: d.code.map(|c| c.as_str().to_string()),
                fix: d.data.map(|data| data.edits).unwrap_or_default(),
            })
        })
        .collect()
}

fn handle(
    engine: &Engine,
    version: &str,
    config: &Configuration,
    request: Request,
    progress: &Progress,
) -> Response {
    engine.reset_counters();
    let start = std::time::Instant::now();
    let mut response = match request {
        Request::Check => {
            engine.sync_disk();
            Response {
                diagnostics: wire(engine.diagnostics_reporting(View::Disk, progress)),
                ..Response::default()
            }
        }
        Request::Build { options, bins, trace_exclude } => {
            engine.set_trace_exclude(trace_exclude);
            let result = engine.build_bins_reporting(options, &bins, progress);
            let (phone, phone_error) =
                if ebe_engine::target::current().is_mobile() && !result.has_errors() {
                    match engine.phone() {
                        Ok(phone) => (phone, None),
                        Err(error) => (None, Some(error)),
                    }
                } else {
                    (None, None)
                };
            Response {
                diagnostics: wire(result.diagnostics),
                output: result.output,
                outputs: result.outputs,
                example_mains: result.example_mains,
                libraries: result.libraries,
                phone,
                error: result.error.or(phone_error),
                info: (!result.notes.is_empty()).then(|| result.notes.join("\n")),
                revision: Some(result.revision),
                ..Response::default()
            }
        }
        Request::HotPatch { options, bins } => {
            let result = engine.build_hot_patch_reporting(options, &bins, progress);
            Response {
                diagnostics: wire(result.diagnostics),
                error: result.error,
                info: (!result.notes.is_empty()).then(|| result.notes.join("\n")),
                revision: Some(result.revision),
                patch: result.patch,
                restart: result.restart,
                ..Response::default()
            }
        }
        Request::Test { options, trace_exclude } => {
            engine.set_trace_exclude(trace_exclude);
            let result = engine.build_tests_reporting(options, progress);
            Response {
                diagnostics: wire(result.diagnostics),
                output: result.output,
                error: result.error,
                info: (!result.notes.is_empty()).then(|| result.notes.join("\n")),
                tests: result.tests,
                ..Response::default()
            }
        }
        Request::Fmt { paths, check } => {
            engine.sync_disk();
            let paths = if paths.is_empty() { engine.source_files() } else { paths };
            let mut response = Response::default();
            for path in paths {
                let Some(current) = engine.source(&path, View::Disk) else {
                    response.error =
                        Some(format!("{} is not part of this workspace", path.display()));
                    continue;
                };
                match engine.format(&path, View::Disk) {
                    Some(formatted) if formatted != *current => {
                        if !check && let Err(e) = std::fs::write(&path, formatted) {
                            response.error = Some(format!("cannot write {}: {e}", path.display()));
                            continue;
                        }
                        response.changed.push(path);
                    }
                    Some(_) => {}
                    None => response.diagnostics.extend(wire(
                        engine
                            .diagnostics(View::Disk)
                            .into_iter()
                            .filter(|(p, _)| *p == path)
                            .map(|(p, d)| (p, d.into_iter().take(1).collect())),
                    )),
                }
            }
            if !check {
                engine.sync_disk();
            }
            response
        }
        Request::Doc { scope } => {
            engine.sync_disk();
            Response { docs: Some(engine.docs_of(View::Disk, scope)), ..Response::default() }
        }
        Request::Inspect { request } => {
            use ebe_inspect_model::{InspectRequest, InspectResponse};
            engine.sync_disk();
            let disk_revision = engine.disk_revision();
            let revision = Some(disk_revision);
            match request {
                InspectRequest::Revision => Response {
                    inspect: Some(InspectResponse::Revision {
                        revision: disk_revision,
                        process_id: std::process::id(),
                    }),
                    revision,
                    ..Response::default()
                },
                InspectRequest::Graph { scope, with_occurrences } => Response {
                    inspect: Some(InspectResponse::Graph(Box::new(engine.inspect_graph(
                        View::Disk,
                        scope,
                        with_occurrences,
                    )))),
                    revision,
                    ..Response::default()
                },
                InspectRequest::Flow { symbol } => match engine.inspect_flow(View::Disk, &symbol) {
                    Ok(flow) => Response {
                        inspect: Some(InspectResponse::Flow(Box::new(flow))),
                        revision,
                        ..Response::default()
                    },
                    Err(error) => Response { error: Some(error), revision, ..Response::default() },
                },
                InspectRequest::CallOutline { symbol, scope } => {
                    match engine.inspect_call_outline(View::Disk, &symbol, scope) {
                        Ok(outline) => Response {
                            inspect: Some(InspectResponse::CallOutline(Box::new(outline))),
                            revision,
                            ..Response::default()
                        },
                        Err(error) => {
                            Response { error: Some(error), revision, ..Response::default() }
                        }
                    }
                }
                InspectRequest::Slice { file, offset, direction } => {
                    match engine.inspect_slice(View::Disk, &file, offset, direction) {
                        Ok(slice) => Response {
                            inspect: Some(InspectResponse::Slice(Box::new(slice))),
                            revision,
                            ..Response::default()
                        },
                        Err(error) => {
                            Response { error: Some(error), revision, ..Response::default() }
                        }
                    }
                }
                InspectRequest::ErrorFlow { scope } => Response {
                    inspect: Some(InspectResponse::ErrorFlow(Box::new(
                        engine.inspect_error_flow(View::Disk, scope),
                    ))),
                    revision,
                    ..Response::default()
                },
                InspectRequest::Layout { query } => match engine.inspect_layout(View::Disk, &query)
                {
                    Ok(layouts) => Response {
                        inspect: Some(InspectResponse::Layout { layouts }),
                        revision,
                        ..Response::default()
                    },
                    Err(error) => Response { error: Some(error), revision, ..Response::default() },
                },
                InspectRequest::Source { file } => match engine.inspect_source(View::Disk, &file) {
                    Ok(contents) => Response {
                        inspect: Some(InspectResponse::Source { file, contents }),
                        revision,
                        ..Response::default()
                    },
                    Err(error) => Response { error: Some(error), revision, ..Response::default() },
                },
            }
        }
        Request::Status => Response {
            info: Some(format!(
                "daemon {version} (pid {}) serving {} · {config}",
                std::process::id(),
                engine.root().display()
            )),
            ..Response::default()
        },
        Request::Stop | Request::Watch { .. } => {
            unreachable!("lifecycle commands and watches are handled before compilation")
        }
    };
    response.counters = Some(engine.counters());
    let mut timings = engine.timings();
    timings.total = start.elapsed().as_micros() as u64;
    response.timings = Some(timings);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_record_of_a_daemon_names_its_process_and_endpoint() {
        let root = std::env::temp_dir().join(format!("ebe-daemon-info-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(ebe_engine::state_dir(&root, "0.1.0-test")).unwrap();
        let endpoint = Path::new("/run/user/1000/ebe/0123456789abcdef.sock");
        let written = InfoFile::write(&root, "0.1.0-test", endpoint).unwrap();
        let info = read_daemon_info(&root, "0.1.0-test").unwrap();
        assert_eq!(info.pid, std::process::id());
        assert_eq!(info.endpoint, endpoint);
        assert!(!info.listening);
        written.store(true).unwrap();
        assert!(read_daemon_info(&root, "0.1.0-test").unwrap().listening);
        // no half-written file is left beside it
        assert!(!info_path(&root, "0.1.0-test").with_extension("partial").exists());

        drop(written);
        assert!(read_daemon_info(&root, "0.1.0-test").is_none());
        // a record another program truncated is not one to act on
        fs::write(info_path(&root, "0.1.0-test"), "{").unwrap();
        assert!(read_daemon_info(&root, "0.1.0-test").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn logs_are_rotated_and_emptied() {
        let dir = std::env::temp_dir().join(format!("ebe-daemon-log-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let log = dir.join("daemon.log");
        fs::write(&log, "short\n").unwrap();
        rotate_log(&log);
        assert!(log.exists() && !dir.join("daemon.log.1").exists());
        fs::write(&log, vec![b'x'; LOG_ROTATE_BYTES as usize + 1]).unwrap();
        rotate_log(&log);
        assert!(!log.exists());
        assert_eq!(fs::metadata(dir.join("daemon.log.1")).unwrap().len(), LOG_ROTATE_BYTES + 1);

        let mut writer = OpenOptions::new().create(true).append(true).open(&log).unwrap();
        writer.write_all(&vec![b'y'; LOG_TRUNCATE_BYTES as usize + 1]).unwrap();
        truncate_log(&log);
        assert_eq!(fs::metadata(&log).unwrap().len(), 0);
        writer.write_all(b"after\n").unwrap();
        assert_eq!(fs::read_to_string(&log).unwrap(), "after\n");
        let _ = fs::remove_dir_all(&dir);
    }
}
