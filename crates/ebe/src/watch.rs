//! `ebe watch`: build and run the program, then build it again whenever the files it is made
//! from change, and start the new build in place of the old one.
//!
//! The daemon notices changes (it already watches the workspace for editors) and answers a
//! `watch` request when the files are past the revision the last build was made from. This
//! process keeps the program as a child: a build that fails leaves the running program alone,
//! a build that leaves the executable as it was does not restart it, and a program that ends
//! is started again by the next change.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, ExitStatus};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant, SystemTime};

use ebe_daemon::client;
use ebe_daemon::proto::{Request, Response};
use ebe_engine::{Bins, BuildOptions};

use crate::Style;

/// How long a program has to end after it is asked to with SIGTERM, before it is killed: time
/// to save what it keeps with `core::hot`. (Elsewhere it is killed at once.)
#[cfg(unix)]
const GRACE: Duration = Duration::from_secs(3);

/// The directory where `core::hot` saves the values a program keeps for its next build
/// (`EBE_HOT_STATE`), removed when the watch ends.
struct StateDir(PathBuf);

impl StateDir {
    fn new(root: &Path) -> Result<StateDir, String> {
        let dir = root.join(".ebe").join("watch").join(std::process::id().to_string());
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        Ok(StateDir(dir))
    }

    /// The names of the values saved there, in order.
    fn kept(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().to_str()?.strip_suffix(".json").map(str::to_string))
            .collect();
        names.sort();
        names
    }
}

impl Drop for StateDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub struct Options {
    pub root: PathBuf,
    pub build: BuildOptions,
    pub bins: Bins,
    pub args: Vec<String>,
    /// Variables the program is started with, besides this process's.
    pub env: Vec<(String, String)>,
    pub clear: bool,
    pub timings: bool,
    pub json: bool,
}

/// What identifies one build of the executable: a link writes a new file in its place.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
    inode: u64,
}

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(&meta);
    #[cfg(not(unix))]
    let inode = 0;
    Some(Stamp { len: meta.len(), modified: meta.modified().ok(), inode })
}

/// The program as this process started it.
struct Program {
    child: Child,
    stamp: Option<Stamp>,
    /// How it ended, once it has and that was said.
    ended: Option<ExitStatus>,
    /// The connection to a hot build's runtime, which loads the patches sent down it.
    #[cfg(unix)]
    link: Option<std::os::unix::net::UnixStream>,
}

impl Program {
    /// Start the program; a hot build with a connection for its patches (`EBE_HOT_FD`).
    fn start(output: &Path, options: &Options, state: &StateDir) -> Result<Program, String> {
        let mut command = Command::new(output);
        command
            .args(&options.args)
            .envs(options.env.iter().cloned())
            .env("EBE_HOT_STATE", &state.0);
        let failed = |e: std::io::Error| format!("cannot run {}: {e}", output.display());
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let mut link = None;
            let mut their_end = None;
            if options.build.hot {
                let (ours, theirs) = std::os::unix::net::UnixStream::pair().map_err(failed)?;
                // SAFETY: clears close-on-exec on a descriptor this process owns, so that the
                // program inherits it; this process closes its copy once the program started.
                unsafe { libc::fcntl(theirs.as_raw_fd(), libc::F_SETFD, 0) };
                command.env("EBE_HOT_FD", theirs.as_raw_fd().to_string());
                link = Some(ours);
                their_end = Some(theirs);
            }
            let child = command.spawn().map_err(failed)?;
            drop(their_end);
            Ok(Program { child, stamp: stamp(output), ended: None, link })
        }
        #[cfg(not(unix))]
        {
            let child = command.spawn().map_err(failed)?;
            Ok(Program { child, stamp: stamp(output), ended: None })
        }
    }

    /// Whether a patch can be sent to the program.
    fn patchable(&self) -> bool {
        #[cfg(unix)]
        return self.running() && self.link.is_some();
        #[cfg(not(unix))]
        return false;
    }

    /// Have the running program load a patch; how many functions it replaced.
    #[cfg(unix)]
    fn load(&mut self, library: &Path) -> Result<String, String> {
        use std::io::{Read, Write};
        let link = self.link.as_mut().ok_or("the program takes no patches")?;
        let lost = |e: std::io::Error| format!("the program did not answer: {e}");
        writeln!(link, "load {}", library.display()).map_err(lost)?;
        link.set_read_timeout(Some(Duration::from_secs(10))).map_err(lost)?;
        let mut answer = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            match link.read(&mut byte).map_err(lost)? {
                0 => return Err("the program closed its connection".to_string()),
                _ if byte[0] == b'\n' => break,
                _ => answer.push(byte[0]),
            }
        }
        let answer = String::from_utf8_lossy(&answer).into_owned();
        match answer.split_once(' ') {
            Some(("ok", count)) => Ok(count.to_string()),
            Some(("error", why)) => Err(why.to_string()),
            _ => Err(format!("the program answered `{answer}`")),
        }
    }

    #[cfg(not(unix))]
    fn load(&mut self, _library: &Path) -> Result<String, String> {
        Err("patches need macOS or Linux".to_string())
    }

    fn running(&self) -> bool {
        self.ended.is_none()
    }

    /// How the program ended, the first time this is asked after it did.
    fn just_ended(&mut self) -> Option<ExitStatus> {
        if self.ended.is_some() {
            return None;
        }
        let status = self.child.try_wait().ok().flatten()?;
        self.ended = Some(status);
        Some(status)
    }

    /// Ask the program to end (SIGTERM on Unix), and kill it when it has not after a while.
    fn stop(&mut self) {
        if self.ended.is_some() || matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        #[cfg(unix)]
        {
            // SAFETY: sends a signal to the child this process started and has not reaped yet,
            // so the pid is still that child's.
            unsafe { libc::kill(self.child.id() as libc::pid_t, libc::SIGTERM) };
            let deadline = Instant::now() + GRACE;
            while Instant::now() < deadline {
                if let Ok(Some(status)) = self.child.try_wait() {
                    self.ended = Some(status);
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let _ = self.child.kill();
        self.ended = self.child.wait().ok();
    }
}

/// How a program ended, in words.
fn ending(name: &str, status: ExitStatus) -> String {
    if status.success() {
        return format!("{name} exited");
    }
    if let Some(code) = status.code() {
        return format!("{name} exited with code {code}");
    }
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return format!("{name} was ended by signal {signal}");
    }
    format!("{name} ended: {status}")
}

pub fn watch(options: Options) -> Result<ExitCode, String> {
    interrupt::install();
    let style = Style { color: std::io::stderr().is_terminal() };
    let say = |text: &str| eprintln!("{} {text}", style.paint("1;35", "ebe watch:"));
    let root = &options.root;
    let build_dir = ebe_engine::build_dir(root, options.build);
    let state = StateDir::new(root)?;
    let mut program: Option<Program> = None;
    let mut name = String::from("the program");
    let (changes_tx, changes) = mpsc::channel::<Result<u64, String>>();
    say("builds and runs the program again when its files change; Ctrl-C stops");
    let mut first = true;
    // whether files changed since the last build, rather than the daemon going away
    let mut changed = true;
    loop {
        if options.clear && !first && std::io::stderr().is_terminal() {
            eprint!("\x1b[2J\x1b[3J\x1b[H");
        }
        // A hot build's change goes into the running program, when it can.
        let mut patched_at = None;
        if options.build.hot
            && changed
            && !first
            && program.as_ref().is_some_and(Program::patchable)
        {
            let started = Instant::now();
            let request = Request::HotPatch { options: options.build, bins: options.bins.clone() };
            let response = match client::request(root, &request) {
                Ok(response) => response,
                Err(error) => {
                    if let Some(mut running) = program.take() {
                        running.stop();
                    }
                    return Err(error);
                }
            };
            let errors = report(root, &response, &options, started);
            let revision = response.revision.unwrap_or_default();
            let took = format!("built in {} ms", started.elapsed().as_millis());
            if errors > 0 {
                say(&format!("the build failed; {name} keeps running the last build"));
                patched_at = Some(revision);
            } else if let Some(patch) = response.patch {
                let running = program.as_mut().expect("a running program");
                match running.load(&patch.library) {
                    Ok(_) => {
                        let what = if patch.changed.is_empty() {
                            String::new()
                        } else {
                            format!(": {}", patch.changed.join(", "))
                        };
                        say(&format!("patched {name}{what} ({took})"));
                        patched_at = Some(revision);
                    }
                    Err(why) => say(&format!("could not patch {name} ({why}); building it whole")),
                }
            } else if let Some(reason) = response.restart {
                say(&format!("{reason}; building {name} whole"));
            } else {
                say(&format!("{name} has this code already ({took})"));
                patched_at = Some(revision);
            }
        }
        let revision = match patched_at {
            Some(revision) => revision,
            None => {
                let started = Instant::now();
                let request = Request::Build {
                    options: options.build,
                    bins: options.bins.clone(),
                    trace_exclude: Vec::new(),
                };
                // a program that runs writes to the same terminal: the build's line stays out of it
                let built = if program.as_ref().is_some_and(Program::running) {
                    client::request(root, &request)
                } else {
                    crate::request_shown(root, &request)
                };
                let response = match built {
                    Ok(response) => response,
                    Err(error) => {
                        if let Some(mut running) = program.take() {
                            running.stop();
                        }
                        return Err(error);
                    }
                };
                let errors = report(root, &response, &options, started);
                let revision = response.revision.unwrap_or_default();
                if errors == 0 {
                    let output =
                        crate::built_executable(&build_dir, response.output, "executable")?;
                    name = output.file_stem().map_or(name, |n| n.to_string_lossy().into_owned());
                    let built = stamp(&output);
                    let took = format!("built in {} ms", started.elapsed().as_millis());
                    // a program that ended is started again by a change, or by a new executable when
                    // the build was only made again for a new daemon
                    let unchanged = program.as_ref().is_some_and(|p| p.stamp == built);
                    let ended = program.as_ref().is_some_and(|p| !p.running());
                    match &mut program {
                        Some(running) if running.running() && unchanged => {
                            say(&format!("{name} did not change and keeps running ({took})"));
                        }
                        Some(_) if ended && unchanged && !changed => {
                            say("waiting for a change to start the program again");
                        }
                        _ => {
                            let restarting = program.as_ref().is_some_and(Program::running);
                            if let Some(mut old) = program.take() {
                                old.stop();
                            }
                            // The new program can consume the saved values as soon as it starts.
                            let kept = state.kept();
                            let started_program = Program::start(&output, &options, &state)?;
                            let verb = if restarting { "restarted" } else { "started" };
                            if kept.is_empty() {
                                say(&format!("{verb} {name} ({took})"));
                            } else {
                                say(&format!(
                                    "{verb} {name} ({took}), keeping {}",
                                    kept.join(", ")
                                ));
                            }
                            program = Some(started_program);
                        }
                    }
                } else if program.as_ref().is_some_and(Program::running) {
                    say(&format!("the build failed; {name} keeps running the last build"));
                } else {
                    say("the build failed; waiting for a change");
                }
                revision
            }
        };
        first = false;

        let tx = changes_tx.clone();
        let watched = root.clone();
        std::thread::spawn(move || {
            let _ = tx.send(client::wait_for_change(&watched, revision));
        });
        loop {
            if interrupt::requested() {
                if let Some(mut running) = program.take() {
                    running.stop();
                }
                return Ok(ExitCode::SUCCESS);
            }
            match changes.recv_timeout(Duration::from_millis(100)) {
                Ok(Ok(_)) => {
                    say("a file changed; building");
                    changed = true;
                    break;
                }
                Ok(Err(_)) => {
                    // the daemon went away (stopped, or replaced): the next build starts one
                    say("the compiler daemon went away; building with a new one");
                    changed = false;
                    std::thread::sleep(Duration::from_millis(500));
                    break;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err("lost the watch of the files".to_string());
                }
            }
            if let Some(running) = &mut program
                && let Some(status) = running.just_ended()
            {
                say(&format!("{}; waiting for a change to start it again", ending(&name, status)));
            }
        }
    }
}

/// Print a build's notes, timings and diagnostics; the number of errors.
fn report(root: &Path, response: &Response, options: &Options, started: Instant) -> usize {
    if let Some(notes) = &response.info {
        eprintln!("{notes}");
    }
    if options.timings {
        crate::report_timings(response, started);
    }
    if options.json {
        crate::report_json(root, response, response.output.as_deref())
    } else {
        crate::report(root, response)
    }
}

/// Ctrl-C (and being told to stop) ends the watch: the program is stopped first, so that it
/// does not outlive the command that started it.
pub(crate) mod interrupt {
    use std::sync::atomic::{AtomicBool, Ordering};

    static REQUESTED: AtomicBool = AtomicBool::new(false);

    pub fn requested() -> bool {
        REQUESTED.load(Ordering::SeqCst)
    }

    #[cfg(unix)]
    pub fn install() {
        extern "C" fn on_signal(_: libc::c_int) {
            REQUESTED.store(true, Ordering::SeqCst);
        }
        for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            // SAFETY: the handler only stores to an atomic, which is async-signal-safe.
            unsafe { libc::signal(signal, on_signal as *const () as libc::sighandler_t) };
        }
    }

    #[cfg(windows)]
    pub fn install() {
        unsafe extern "system" {
            fn SetConsoleCtrlHandler(handler: *const std::ffi::c_void, add: i32) -> i32;
        }
        unsafe extern "system" fn on_control(_: u32) -> i32 {
            REQUESTED.store(true, Ordering::SeqCst);
            1
        }
        // SAFETY: registers a handler that only stores to an atomic.
        unsafe { SetConsoleCtrlHandler(on_control as *const std::ffi::c_void, 1) };
    }
}
