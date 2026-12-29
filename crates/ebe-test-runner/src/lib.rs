//! Running a test executable: every test in a process of its own, several at a time.
//!
//! A test executable runs the test whose number is its first argument (see
//! `glue::build_test_main`). This module chooses which tests to run, starts them, stops the
//! ones that take too long, and reports what happened: as text for people, or as JSON lines
//! for editors and other tools.
//!
//! A process per test is what lets a panic, which aborts, fail one test and not the run, and
//! it keeps tests from seeing each other's environment, working directory and statics.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// A test in a test executable.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestInfo {
    /// `package::function`, or the bare function name in the root package.
    pub name: String,
    /// Where the test is written: `src/shapes/area_test.ebe:12`.
    #[serde(default)]
    pub location: String,
    /// Set for `#[test(ignore)]`: the test runs only when asked for. Holds the reason given,
    /// which may be empty.
    #[serde(default)]
    pub ignore: Option<String>,
    /// Set for `#[test(panics = "..")]`: the test passes only by panicking with a message
    /// that contains this text.
    #[serde(default)]
    pub panics: Option<String>,
    /// Set for `#[test(allow_leaks = "..")]`: memory the test leaves allocated is not
    /// looked for. Holds the reason given.
    #[serde(default)]
    pub allow_leaks: Option<String>,
    /// Set for a doc example that ends in an `// Output:` comment: the test passes only when
    /// what it printed is these lines (spaces at line ends and empty lines at the end aside).
    #[serde(default)]
    pub expected_output: Option<String>,
    /// Set for a test the run leaves out without counting it: in a run of the doc examples,
    /// the tests the copy of the project holds.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub left_out: bool,
}

/// Which of the tests marked `#[test(ignore)]` to run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Ignored {
    /// None: they are reported as ignored.
    #[default]
    Skip,
    /// Only them.
    Only,
    /// Them as well as the others.
    Include,
}

/// What a test that passes but leaves memory nothing refers to comes to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Leaks {
    /// It fails.
    #[default]
    Fail,
    /// It fails, and every test also reports the blocks that only a stack or a register refers
    /// to, which fail nothing.
    Strict,
    /// It passes, with a warning and the report of what it leaked.
    Warn,
    /// Leaks are not looked for.
    Off,
}

/// How a program built for another machine is started from this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launcher {
    /// In the iOS simulator `device` (its identifier), which shares this machine's files:
    /// the program runs where it was built. `dyld` holds the `DYLD_..` variables the
    /// simulator gives its programs, which say where the simulated system is.
    Simulator { device: String, dyld: Vec<(String, String)> },
    /// On the Android phone or emulator `serial`, through `adb`. The device has files of
    /// its own: the program is copied to the directory `remote` there
    /// ([`Launcher::prepare`]) and runs in `remote/root`, with `remote/tmp` to write in.
    Adb { adb: PathBuf, serial: String, remote: String },
}

/// `text` as one word of a shell command.
fn shell_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// What a test's events are printed after, when they come back with its output.
const EVENTS_MARK: &str = "\u{1}ebe-test-events\u{1}";

impl Launcher {
    /// Get the other machine ready to run `program`, built from the project at `root`: an
    /// Android device gets a copy of it, and of the `testdata` of each directory of `data`
    /// (relative to `root`), where the program finds them as it would here.
    pub fn prepare(&self, program: &Path, root: &Path, data: &[String]) -> Result<(), String> {
        match self {
            Launcher::Simulator { .. } => Ok(()),
            Launcher::Adb { adb, serial, remote } => {
                let run = |args: &[&str]| -> Result<(), String> {
                    let out = Command::new(adb)
                        .args(["-s", serial])
                        .args(args)
                        .output()
                        .map_err(|e| format!("could not run {}: {e}", adb.display()))?;
                    if out.status.success() {
                        return Ok(());
                    }
                    let said = String::from_utf8_lossy(&out.stderr);
                    Err(format!("`adb {}` failed: {}", args.join(" "), said.trim()))
                };
                // what an earlier run left is not this one's
                let (files, scratch) = (format!("{remote}/root"), format!("{remote}/tmp"));
                run(&[
                    "shell",
                    &format!(
                        "rm -rf {0} {1} && mkdir -p {0} {1}",
                        shell_quoted(&files),
                        shell_quoted(&scratch)
                    ),
                ])?;
                let there = self.program_there(program);
                run(&["push", &program.to_string_lossy(), &there])?;
                run(&["shell", "chmod", "755", &there])?;
                for dir in data {
                    let here = root.join(dir).join("testdata");
                    if here.is_dir() {
                        let to = format!("{files}/{dir}");
                        run(&["shell", "mkdir", "-p", &to])?;
                        run(&["push", &here.to_string_lossy(), &to])?;
                    }
                }
                Ok(())
            }
        }
    }

    /// Where the other machine has the program this one has at `program`.
    fn program_there(&self, program: &Path) -> String {
        match self {
            Launcher::Simulator { .. } => program.to_string_lossy().into_owned(),
            Launcher::Adb { remote, .. } => {
                format!(
                    "{remote}/{}",
                    program
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                )
            }
        }
    }

    /// Where the other machine has the scratch file or directory this one has at `path`:
    /// the same place in a simulator, and `remote/tmp` by its name on an Android device.
    pub fn there(&self, path: &Path) -> String {
        match self {
            Launcher::Simulator { .. } => path.to_string_lossy().into_owned(),
            Launcher::Adb { remote, .. } => {
                format!(
                    "{remote}/tmp/{}",
                    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                )
            }
        }
    }

    /// Bring what the tests of a run counted for coverage into the directory `counted` of
    /// this machine. A simulator's tests wrote there themselves; an Android device has
    /// each test's file in its scratch directory, and they come back as one.
    pub fn fetch_coverage(&self, counted: &Path) -> Result<(), String> {
        match self {
            Launcher::Simulator { .. } => Ok(()),
            Launcher::Adb { adb, serial, remote } => {
                let script =
                    format!("cat {}/*.cov 2>/dev/null", shell_quoted(&format!("{remote}/tmp")));
                let out = Command::new(adb)
                    .args(["-s", serial, "exec-out", &script])
                    .output()
                    .map_err(|e| format!("could not run {}: {e}", adb.display()))?;
                let file = counted.join("device.cov");
                std::fs::write(&file, out.stdout)
                    .map_err(|e| format!("cannot write {}: {e}", file.display()))
            }
        }
    }

    /// The command that runs `program` with `args` and the variables `env` added to its
    /// environment, in the directory `dir` where the other machine has this one's files.
    pub fn command(
        &self,
        program: &Path,
        dir: &Path,
        args: &[String],
        env: &[(String, String)],
    ) -> Command {
        match self {
            Launcher::Simulator { device, dyld } => {
                // `simctl spawn` starts programs in the device's own directory, so this
                // machine's shell changes it first. The shell is a protected program, which
                // the system starts without the `DYLD_..` variables: they are given anew.
                let mut script = "cd \"$0\" &&".to_string();
                for (name, value) in dyld {
                    script.push_str(&format!(" {name}={}", shell_quoted(value)));
                }
                script.push_str(" exec \"$@\"");
                let mut command = Command::new("/usr/bin/xcrun");
                command.args(["simctl", "spawn", device, "/bin/sh", "-c", &script]);
                command.arg(dir).arg(program).args(args);
                // `simctl spawn` hands on the variables named `SIMCTL_CHILD_..`, without the prefix
                for (name, value) in env {
                    command.env(format!("SIMCTL_CHILD_{name}"), value);
                }
                command
            }
            Launcher::Adb { adb, serial, remote } => {
                let mut run = String::new();
                for (name, value) in env {
                    run.push_str(&format!("{name}={} ", shell_quoted(value)));
                }
                run.push_str(&shell_quoted(&self.program_there(program)));
                for arg in args {
                    run.push_str(&format!(" {}", shell_quoted(arg)));
                }
                let there = shell_quoted(&format!("{remote}/root"));
                let script = match env.iter().find(|(name, _)| name == "EBE_TEST_EVENTS") {
                    None => format!("cd {there} && {run}"),
                    // A test's events come back after its output, which is then one stream,
                    // as the test wrote it. The device's shell says in words that a signal
                    // ended a program, where the program's own errors go: the test runs in
                    // a shell of its own, whose errors go nowhere.
                    Some((_, events)) => {
                        let events = shell_quoted(events);
                        let script = format!(
                            "cd {there} && ({run} 2>&1); code=$?; printf '\\n%s\\n' {}; cat {events}; rm -f {events}; exit $code",
                            shell_quoted(EVENTS_MARK)
                        );
                        format!("sh -c {} 2>/dev/null", shell_quoted(&script))
                    }
                };
                let mut command = Command::new(adb);
                command.args(["-s", serial, "shell", &script]);
                command
            }
        }
    }

    /// The status the program itself ended with, from the status of what started it, and
    /// `output` without what the starter added to it; the events of a test that came back
    /// in its output are written to `events`. A program a signal ended comes back as the
    /// exit code 128 + the signal, as from a shell.
    pub fn relayed(
        &self,
        exit: ExitStatus,
        output: &mut String,
        events: Option<&Path>,
    ) -> ExitStatus {
        match self {
            Launcher::Simulator { .. } => {
                // `Child process terminated with signal 6: Abort trap`
                if let Some(at) = output.rfind("Child process terminated with signal ")
                    && (at == 0 || output[..at].ends_with('\n'))
                    && output[at..].trim_end().lines().count() == 1
                {
                    output.truncate(at);
                }
            }
            Launcher::Adb { .. } => {
                if let Some(at) = output.rfind(EVENTS_MARK) {
                    let said =
                        output[at + EVENTS_MARK.len()..].trim_start_matches('\n').to_string();
                    // the line break before the mark is the script's own
                    output.truncate(output[..at].strip_suffix('\n').map_or(at, str::len));
                    if let Some(events) = events
                        && !said.is_empty()
                    {
                        let _ = std::fs::write(events, said);
                    }
                }
            }
        }
        signalled(exit)
    }
}

/// An exit code of 128 + a signal's number as that signal's end of the process.
#[cfg(unix)]
fn signalled(exit: ExitStatus) -> ExitStatus {
    use std::os::unix::process::ExitStatusExt;
    match exit.code() {
        // a wait status whose low seven bits are a signal says the signal ended the process
        Some(code @ 129..=159) => ExitStatus::from_raw(code - 128),
        _ => exit,
    }
}

#[cfg(windows)]
fn signalled(exit: ExitStatus) -> ExitStatus {
    exit
}

/// The `EBE_ALLOC` a test on this machine runs with when the caller set none: guard pages for
/// some of the blocks, so that a use after free can stop a test at the access. `None` also on a
/// system without guard pages, where the program would print a warning.
fn default_allocator() -> Option<(&'static str, &'static str)> {
    let guard_pages = cfg!(any(unix, all(windows, target_arch = "x86_64")));
    (guard_pages && std::env::var_os("EBE_ALLOC").is_none())
        .then_some(("EBE_ALLOC", "guard-sample"))
}

#[derive(Debug, Clone)]
pub struct RunOptions {
    /// Run the tests whose name contains one of these; all of them when there are none.
    pub filters: Vec<String>,
    /// The filters must match whole names.
    pub exact: bool,
    /// Leave out the tests whose name contains one of these.
    pub skip: Vec<String>,
    pub ignored: Ignored,
    /// Tests run at the same time; 0 means one per core.
    pub jobs: usize,
    /// How long a test may run before it is stopped and fails.
    pub timeout: Option<Duration>,
    /// Let tests rewrite the files they compare their results with.
    pub update: bool,
    /// What leaked memory does to a test that passes.
    pub leaks: Leaks,
    /// How the test executable starts when it was built for another machine.
    pub launcher: Option<Launcher>,
    /// For an executable built to count coverage: the directory each test process writes
    /// what it counted to, a file named after the test's number.
    pub coverage: Option<PathBuf>,
    /// For an executable built with `Instrument::Trace`: the directory test processes write separate trace
    /// events to (`EBE_TRACE_FILE`).
    pub trace: Option<PathBuf>,
    /// With `trace`: what the recorder is told besides the file (`EBE_TRACE_MAX_BYTES`,
    /// `EBE_TRACE_PAUSED`).
    pub trace_env: Vec<(String, String)>,
}

impl Default for RunOptions {
    fn default() -> Self {
        RunOptions {
            filters: Vec::new(),
            exact: false,
            skip: Vec::new(),
            ignored: Ignored::Skip,
            jobs: 0,
            timeout: Some(Duration::from_secs(60)),
            update: false,
            leaks: Leaks::Fail,
            launcher: None,
            coverage: None,
            trace: None,
            trace_env: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Passed,
    Failed,
    Ignored,
    Skipped,
}

/// What happened to one test.
#[derive(Debug, Clone)]
pub struct Outcome {
    pub name: String,
    pub status: Status,
    /// What the test printed, standard output and standard error in the order written.
    pub output: String,
    /// Why the test failed when its output does not say (it timed out, a signal killed it,
    /// it exited with an unusual code), or why it was ignored or skipped.
    pub reason: Option<String>,
    pub duration: Duration,
    /// The subtests it ran (`Test::run`), in the order they started.
    pub subtests: Vec<Subtest>,
    /// For a test that passed and left memory allocated that nothing refers to: how many
    /// blocks, and how many bytes. A test that fails for it has it too.
    pub leaked: Option<(usize, usize)>,
    /// With `Leaks::Strict`, for a test whose own code passed: the blocks, and their bytes,
    /// that only a stack or a register refers to. They do not fail it.
    pub possibly_leaked: Option<(usize, usize)>,
    /// For a test that passed but whose leak check could not run: why, such as
    /// `1 thread could not be stopped`.
    pub leaks_unchecked: Option<String>,
}

/// What happened to a subtest.
#[derive(Debug, Clone, PartialEq)]
pub struct Subtest {
    /// `test/subtest`, with a `/name` for each level.
    pub name: String,
    pub status: Status,
    pub duration: Duration,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub passed: usize,
    pub failed: usize,
    pub ignored: usize,
    pub skipped: usize,
    /// Tests the filters left out.
    pub filtered: usize,
    /// Tests that passed but leaked memory, with `Leaks::Warn`.
    pub leaked: usize,
    /// Tests that passed with blocks only a stack or a register refers to, with
    /// `Leaks::Strict`.
    pub possibly_leaked: usize,
    /// Tests that passed without the leak check they were to have.
    pub leaks_unchecked: usize,
    pub duration: Duration,
}

impl Summary {
    pub fn success(&self) -> bool {
        self.failed == 0
    }
}

/// Where the results of a run go. `result` is called once per test, in the order of the
/// list, whatever order the tests finish in.
pub trait Reporter {
    fn start(&mut self, _count: usize, _filtered: usize) {}
    fn result(&mut self, outcome: &Outcome);
    fn finish(&mut self, outcomes: &[Outcome], summary: &Summary);
}

/// A test chosen to be reported on, whether it is run, and which of its subtests.
struct Planned<'a> {
    index: usize,
    info: &'a TestInfo,
    run: bool,
    /// What the subtests to run must contain, level by level: `empty` of `parse/empty`.
    subtests: Option<String>,
}

/// The filter that chooses a test, if one does: a filter is a test name, or part of one,
/// with what its subtests must contain after a `/` (`parse/empty`).
fn chosen<'a>(info: &TestInfo, options: &'a RunOptions) -> Option<Option<&'a str>> {
    let name = info.name.as_str();
    if info.left_out
        || options.skip.iter().any(|s| name.contains(s.as_str()))
        || (options.ignored == Ignored::Only && info.ignore.is_none())
    {
        return None;
    }
    if options.filters.is_empty() {
        return Some(None);
    }
    options.filters.iter().find_map(|filter| {
        let (test, sub) = match filter.split_once('/') {
            Some((test, sub)) => (test, Some(sub)),
            None => (filter.as_str(), None),
        };
        let matches = if options.exact { name == test } else { name.contains(test) };
        matches.then_some(sub)
    })
}

fn plan<'a>(tests: &'a [TestInfo], options: &RunOptions) -> Vec<Planned<'a>> {
    tests
        .iter()
        .enumerate()
        .filter_map(|(index, info)| {
            let subtests = chosen(info, options)?;
            Some(Planned {
                index,
                info,
                run: info.ignore.is_none() || options.ignored != Ignored::Skip,
                subtests: subtests.map(str::to_string),
            })
        })
        .collect()
}

/// The tests a run with these options would report on, in order.
pub fn select<'a>(tests: &'a [TestInfo], options: &RunOptions) -> Vec<&'a TestInfo> {
    tests.iter().filter(|info| chosen(info, options).is_some()).collect()
}

/// The directories of the packages `tests` are in, relative to the project, and the
/// project's own: where each keeps its `testdata`, and where tests that name a file by its
/// path from the project look. For [`Launcher::prepare`].
pub fn data_dirs(tests: &[TestInfo]) -> Vec<String> {
    let mut dirs: Vec<String> = tests
        .iter()
        .map(|t| t.location.rsplit_once('/').map_or(".", |(dir, _)| dir).to_string())
        .collect();
    dirs.push(".".to_string());
    dirs.sort();
    dirs.dedup();
    dirs
}

/// Run the chosen tests of `executable`, each in a process of its own, with `root` as the
/// working directory.
pub fn run(
    root: &Path,
    executable: &Path,
    tests: &[TestInfo],
    options: &RunOptions,
    reporter: &mut dyn Reporter,
) -> Summary {
    let started = Instant::now();
    let planned = plan(tests, options);
    let left_out = tests.iter().filter(|t| t.left_out).count();
    let mut summary =
        Summary { filtered: tests.len() - left_out - planned.len(), ..Summary::default() };
    reporter.start(planned.len(), summary.filtered);
    // scratch space for the tests: a directory each may use, and the file it reports to
    let scratch = root.join(".ebe").join("test-tmp").join(std::process::id().to_string());
    let _ = std::fs::remove_dir_all(&scratch);
    let _ = std::fs::create_dir_all(&scratch);
    let jobs = match options.jobs {
        0 => std::thread::available_parallelism().map_or(1, |n| n.get()),
        n => n,
    }
    .clamp(1, planned.len().max(1));

    let next = AtomicUsize::new(0);
    let mut outcomes: Vec<Outcome> = Vec::with_capacity(planned.len());
    std::thread::scope(|scope| {
        let (sender, receiver) = mpsc::channel::<(usize, Outcome)>();
        for _ in 0..jobs {
            let sender = sender.clone();
            let (planned, next, scratch) = (&planned, &next, &scratch);
            scope.spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(test) = planned.get(i) else { break };
                    let outcome = if test.run {
                        run_one(root, executable, test, options, scratch)
                    } else {
                        Outcome {
                            name: test.info.name.clone(),
                            status: Status::Ignored,
                            output: String::new(),
                            reason: test.info.ignore.clone().filter(|r| !r.is_empty()),
                            duration: Duration::ZERO,
                            subtests: Vec::new(),
                            leaked: None,
                            possibly_leaked: None,
                            leaks_unchecked: None,
                        }
                    };
                    if sender.send((i, outcome)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(sender);
        // report in the order of the list, holding back what finishes early
        let mut waiting: BTreeMap<usize, Outcome> = BTreeMap::new();
        for (i, outcome) in receiver {
            waiting.insert(i, outcome);
            while let Some(outcome) = waiting.remove(&outcomes.len()) {
                reporter.result(&outcome);
                outcomes.push(outcome);
            }
        }
    });
    let _ = std::fs::remove_dir_all(&scratch);
    if let Some(parent) = scratch.parent() {
        // gone when no other run is using it
        let _ = std::fs::remove_dir(parent);
    }
    for outcome in &outcomes {
        if outcome.status == Status::Passed && outcome.leaked.is_some() {
            summary.leaked += 1;
        }
        if outcome.status == Status::Passed && outcome.possibly_leaked.is_some() {
            summary.possibly_leaked += 1;
        }
        if outcome.leaks_unchecked.is_some() {
            summary.leaks_unchecked += 1;
        }
        match outcome.status {
            Status::Passed => summary.passed += 1,
            Status::Failed => summary.failed += 1,
            Status::Ignored => summary.ignored += 1,
            Status::Skipped => summary.skipped += 1,
        }
    }
    summary.duration = started.elapsed();
    reporter.finish(&outcomes, &summary);
    summary
}

/// Run one test and decide what its exit means.
fn run_one(
    root: &Path,
    executable: &Path,
    test: &Planned,
    options: &RunOptions,
    scratch: &Path,
) -> Outcome {
    let started = Instant::now();
    let failed = |reason: String| Outcome {
        name: test.info.name.clone(),
        status: Status::Failed,
        output: String::new(),
        reason: Some(reason),
        duration: started.elapsed(),
        subtests: Vec::new(),
        leaked: None,
        possibly_leaked: None,
        leaks_unchecked: None,
    };
    // one pipe for both streams keeps what the test wrote in the order it wrote it
    let (reader, writer) = match std::io::pipe() {
        Ok(pipe) => pipe,
        Err(error) => return failed(format!("cannot make a pipe: {error}")),
    };
    let writer_too = match writer.try_clone() {
        Ok(writer) => writer,
        Err(error) => return failed(format!("cannot make a pipe: {error}")),
    };
    let events = scratch.join(format!("{}.events", test.index));
    let launcher = options.launcher.as_ref();
    // where the other machine has a file of this one
    let there = |path: &Path| match launcher {
        Some(launcher) => launcher.there(path),
        None => path.to_string_lossy().into_owned(),
    };
    let mut args = vec![test.index.to_string()];
    if let Some(subtests) = &test.subtests {
        args.push(subtests.clone());
    }
    let mut env: Vec<(String, String)> = Vec::new();
    // a failing test says where it failed; the functions above that are the runner's, so a
    // backtrace is shown only when `EBE_BACKTRACE` asks for one
    match std::env::var("EBE_BACKTRACE") {
        Err(_) => env.push(("EBE_BACKTRACE".into(), "0".into())),
        // a program on another machine does not see this one's environment
        Ok(asked) if launcher.is_some() => env.push(("EBE_BACKTRACE".into(), asked)),
        Ok(_) => {}
    }
    // a test on another machine runs with the debug allocator's own default
    if let (None, Some((name, value))) = (launcher, default_allocator()) {
        env.push((name.into(), value.into()));
    }
    // the directory of the test's package, where its `testdata` is
    let dir = test.info.location.rsplit_once('/').map_or(".", |(dir, _)| dir);
    env.push(("EBE_TEST_DIR".into(), dir.to_string()));
    env.push(("EBE_TEST_TEMP".into(), there(&scratch.join(test.index.to_string()))));
    env.push(("EBE_TEST_EVENTS".into(), there(&events)));
    if options.update {
        env.push(("EBE_UPDATE".into(), "1".into()));
    }
    // `core::testing` looks for leaks when the test passes
    let leaks = options.leaks != Leaks::Off && test.info.allow_leaks.is_none();
    let asked = match options.leaks {
        _ if !leaks => "0",
        Leaks::Strict => "strict",
        _ => "1",
    };
    env.push(("EBE_TEST_LEAKS".into(), asked.into()));
    if let Some(dir) = &options.coverage {
        env.push(("EBE_COVERAGE_FILE".into(), there(&dir.join(format!("{}.cov", test.index)))));
    }
    if let Some(trace_dir) = &options.trace {
        env.push((
            "EBE_TRACE_FILE".into(),
            there(&trace_dir.join(format!("{}.ebetrace", test.index))),
        ));
        env.extend(options.trace_env.iter().cloned());
    }
    let mut command = match launcher {
        Some(launcher) => launcher.command(executable, root, &args, &env),
        None => {
            let mut command = Command::new(executable);
            command
                .args(&args)
                .envs(env.iter().map(|(name, value)| (name, value)))
                .current_dir(root);
            command
        }
    };
    command.stdin(Stdio::null()).stdout(writer_too).stderr(writer);
    let spawned = command.spawn();
    // the command holds this process's ends of the pipe: without dropping it, reading
    // would never come to an end
    drop(command);
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => return failed(format!("cannot run {}: {error}", executable.display())),
    };
    let buffer = Arc::new(Mutex::new(Vec::new()));
    let reading = {
        let buffer = buffer.clone();
        let mut reader = reader;
        std::thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            while let Ok(n) = reader.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                buffer.lock().unwrap_or_else(|p| p.into_inner()).extend_from_slice(&chunk[..n]);
            }
        })
    };
    let mut pause = Duration::from_millis(1);
    let exit = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => {}
            Err(error) => break Err(format!("cannot wait for the test: {error}")),
        }
        if let Some(limit) = options.timeout
            && started.elapsed() >= limit
        {
            let _ = child.kill();
            let _ = child.wait();
            break Err(format!("timed out after {}", seconds(limit)));
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(20));
    };
    let duration = started.elapsed();
    // A process the test started may hold the pipe open after the test ended; its output
    // is not waited for long.
    let patience = Instant::now() + Duration::from_secs(2);
    while !reading.is_finished() && Instant::now() < patience {
        std::thread::sleep(Duration::from_millis(2));
    }
    if reading.is_finished() {
        let _ = reading.join();
    }
    let mut output =
        String::from_utf8_lossy(&buffer.lock().unwrap_or_else(|p| p.into_inner())).into_owned();
    // what started the test on the other machine tells of a signal in words and an exit code
    let exit = match launcher {
        Some(launcher) => exit.map(|exit| launcher.relayed(exit, &mut output, Some(&events))),
        None => exit,
    };
    let (mut status, mut reason) = match exit {
        Ok(exit) => verdict(test.info, exit, &output),
        Err(reason) => (Status::Failed, Some(reason)),
    };
    let reported = Events::read(&events);
    let _ = std::fs::remove_file(&events);
    // a failure outweighs a skip: a test that skipped after one of its subtests failed, or
    // that did not exit cleanly, is not reported as skipped
    let skipped = reported.skipped.is_some();
    let subtest_failed =
        reported.subtests.iter().any(|(_, ended)| matches!(ended, Some((Status::Failed, _))));
    if let Some(why) = reported.skipped
        && status == Status::Passed
    {
        if subtest_failed {
            status = Status::Failed;
            reason = Some("a subtest failed before the test skipped".to_string());
        } else {
            status = Status::Skipped;
            reason = Some(why).filter(|r| !r.is_empty());
        }
    }
    let leaked = reported.leaked.filter(|_| status == Status::Passed);
    if let Some((blocks, bytes)) = leaked
        && matches!(options.leaks, Leaks::Fail | Leaks::Strict)
    {
        status = Status::Failed;
        reason = Some(format!("leaked {} ({})", plural(blocks, "block"), plural(bytes, "byte")));
    }
    // a test that fails for what it lost still has the other count
    let possibly_leaked =
        reported.possibly_leaked.filter(|_| status == Status::Passed || leaked.is_some());
    let leaks_unchecked = reported.leaks_unchecked.filter(|_| status == Status::Passed).map(
        |threads| match threads {
            // why is not known
            0 => "the other threads could not be stopped".to_string(),
            _ => format!("{} could not be stopped", plural(threads, "thread")),
        },
    );
    // a subtest that started and never ended is where the test stopped: where it failed,
    // unless it stopped by skipping
    let subtests = reported
        .subtests
        .into_iter()
        .map(|(name, ended)| {
            let (status, duration) = ended.unwrap_or(match status {
                Status::Failed if !skipped => (Status::Failed, Duration::ZERO),
                _ => (Status::Skipped, Duration::ZERO),
            });
            Subtest { name, status, duration }
        })
        .collect();
    Outcome {
        name: test.info.name.clone(),
        status,
        output,
        reason,
        duration,
        subtests,
        leaked,
        possibly_leaked,
        leaks_unchecked,
    }
}

/// A whole program to run as a test: a package's example that says what it prints.
#[derive(Debug, Clone)]
pub struct ProgramRun {
    /// How it is reported: `examples::hello`.
    pub name: String,
    pub program: PathBuf,
    /// The directory it runs in.
    pub dir: PathBuf,
    /// What its standard output must be (spaces at line ends and empty lines at the end
    /// aside), from its `// Output:` comment.
    pub expected_output: String,
}

/// Run each program, `options.jobs` at a time, stopping those that take longer than
/// `options.timeout`: one passes when it exits successfully having printed what it says it
/// prints. Filters choose programs by name as they choose tests.
pub fn run_programs(
    programs: &[ProgramRun],
    options: &RunOptions,
    reporter: &mut dyn Reporter,
) -> Summary {
    let started = Instant::now();
    let chosen: Vec<&ProgramRun> = programs
        .iter()
        .filter(|p| {
            let info = TestInfo { name: p.name.clone(), ..TestInfo::default() };
            chosen(&info, options).is_some()
        })
        .collect();
    let mut summary = Summary { filtered: programs.len() - chosen.len(), ..Summary::default() };
    reporter.start(chosen.len(), summary.filtered);
    let jobs = if options.jobs == 0 {
        std::thread::available_parallelism().map_or(1, |n| n.get())
    } else {
        options.jobs
    };
    let mut outcomes: Vec<Outcome> = Vec::new();
    for batch in chosen.chunks(jobs.max(1)) {
        let done: Vec<Outcome> = std::thread::scope(|scope| {
            let running: Vec<_> =
                batch.iter().map(|p| scope.spawn(|| run_program(p, options.timeout))).collect();
            running.into_iter().map(|r| r.join().expect("a program's runner")).collect()
        });
        for outcome in done {
            match outcome.status {
                Status::Passed => summary.passed += 1,
                Status::Failed => summary.failed += 1,
                Status::Ignored => summary.ignored += 1,
                Status::Skipped => summary.skipped += 1,
            }
            reporter.result(&outcome);
            outcomes.push(outcome);
        }
    }
    summary.duration = started.elapsed();
    reporter.finish(&outcomes, &summary);
    summary
}

fn run_program(run: &ProgramRun, timeout: Option<Duration>) -> Outcome {
    let started = Instant::now();
    let outcome = |status: Status, output: String, reason: Option<String>| Outcome {
        name: run.name.clone(),
        status,
        output,
        reason,
        duration: started.elapsed(),
        subtests: Vec::new(),
        leaked: None,
        possibly_leaked: None,
        leaks_unchecked: None,
    };
    let mut child = match Command::new(&run.program)
        .envs(default_allocator())
        .current_dir(&run.dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            return outcome(
                Status::Failed,
                String::new(),
                Some(format!("cannot run {}: {error}", run.program.display())),
            );
        }
    };
    let read = |stream: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            if let Some(mut stream) = stream {
                let _ = stream.read_to_end(&mut text);
            }
            String::from_utf8_lossy(&text).into_owned()
        })
    };
    let stdout = read(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let stderr = read(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let mut pause = Duration::from_millis(1);
    let exit = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => {}
            Err(error) => break Err(format!("cannot wait for the program: {error}")),
        }
        if let Some(limit) = timeout
            && started.elapsed() >= limit
        {
            let _ = child.kill();
            let _ = child.wait();
            break Err(format!("timed out after {}", seconds(limit)));
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(20));
    };
    let printed = stdout.join().unwrap_or_default();
    let errors = stderr.join().unwrap_or_default();
    let output = format!("{printed}{errors}");
    match exit {
        Err(reason) => outcome(Status::Failed, output, Some(reason)),
        Ok(exit) if !exit.success() => {
            let reason = describe(exit, &output).unwrap_or_else(|| format!("exited with {exit}"));
            outcome(Status::Failed, output, Some(reason))
        }
        Ok(_) if !ebe_doc_model::examples::same_output(&printed, &run.expected_output) => {
            outcome(Status::Failed, output, Some(output_difference(&printed, &run.expected_output)))
        }
        Ok(_) => outcome(Status::Passed, output, None),
    }
}

/// What a test told the runner about itself, in the file it was given
/// (`core::testing` writes it): its subtests, and whether it skipped.
#[derive(Default)]
struct Events {
    /// Each subtest, with how it ended if it did.
    subtests: Vec<(String, Option<(Status, Duration)>)>,
    /// Set when the test skipped, with the reason.
    skipped: Option<String>,
    /// Set when the test passed and left memory nothing refers to: blocks and bytes.
    leaked: Option<(usize, usize)>,
    /// Set in a strict run when only a stack or a register refers to some blocks.
    possibly_leaked: Option<(usize, usize)>,
    /// Set when the test passed but could not be checked for leaks: how many threads could not
    /// be stopped for it, or 0 where that is not known.
    leaks_unchecked: Option<usize>,
}

impl Events {
    fn read(path: &Path) -> Events {
        let mut events = Events::default();
        let Ok(text) = std::fs::read_to_string(path) else { return events };
        for line in text.lines() {
            let Ok(event) = serde_json::from_str::<serde_json::Value>(line) else { continue };
            let name = event["name"].as_str().unwrap_or_default().to_string();
            match event["event"].as_str() {
                Some("start") => events.subtests.push((name, None)),
                Some("end") => {
                    let status =
                        if event["status"] == "ok" { Status::Passed } else { Status::Failed };
                    let duration = Duration::from_secs_f64(
                        event["exec_time"].as_f64().unwrap_or(0.0).max(0.0),
                    );
                    if let Some(entry) = events
                        .subtests
                        .iter_mut()
                        .rev()
                        .find(|(n, end)| *n == name && end.is_none())
                    {
                        entry.1 = Some((status, duration));
                    }
                }
                Some("skip") => {
                    events.skipped = Some(event["reason"].as_str().unwrap_or_default().to_string())
                }
                Some(kind @ ("leaks" | "possible_leaks")) => {
                    let count = |key: &str| event[key].as_u64().unwrap_or(0) as usize;
                    let found = Some((count("blocks"), count("bytes")));
                    if kind == "leaks" {
                        events.leaked = found;
                    } else {
                        events.possibly_leaked = found;
                    }
                }
                Some("leaks_unchecked") => {
                    events.leaks_unchecked = Some(event["threads"].as_u64().unwrap_or(1) as usize)
                }
                _ => {}
            }
        }
        events
    }
}

fn seconds(duration: Duration) -> String {
    let secs = duration.as_secs_f64();
    if secs.fract() == 0.0 { format!("{secs}s") } else { format!("{secs:.2}s") }
}

/// The message of the last panic in what a test printed, with whatever followed it (the
/// two sides of a failed assertion are on the lines after).
fn panic_message(output: &str) -> Option<&str> {
    let at = output.rfind("panic at ")?;
    let rest = &output[at + "panic at ".len()..];
    let colon = rest.find(": ")?;
    Some(&rest[colon + 2..])
}

/// Whether the process ended the way a panic ends it: an abort, after the message.
fn panicked(exit: ExitStatus, output: &str) -> bool {
    panic_message(output).is_some() && aborted(exit)
}

#[cfg(unix)]
fn aborted(exit: ExitStatus) -> bool {
    use std::os::unix::process::ExitStatusExt;
    exit.signal() == Some(6)
}

/// A panic on Windows aborts with exit code 3 (see `quiet_abort` in `core/rt_windows.ebe`).
#[cfg(windows)]
fn aborted(exit: ExitStatus) -> bool {
    exit.code() == Some(3)
}

fn verdict(info: &TestInfo, exit: ExitStatus, output: &str) -> (Status, Option<String>) {
    if let Some(expected) = &info.panics {
        if panicked(exit, output) {
            let message = panic_message(output).unwrap_or_default();
            return if message.contains(expected.as_str()) {
                (Status::Passed, None)
            } else {
                (
                    Status::Failed,
                    Some(format!("panicked, but the message does not contain `{expected}`")),
                )
            };
        }
        if exit.success() {
            return (
                Status::Failed,
                Some(format!("did not panic; it should have panicked with `{expected}`")),
            );
        }
        return (
            Status::Failed,
            Some(describe(exit, output).unwrap_or_else(|| "failed without panicking".into())),
        );
    }
    if exit.success() {
        match &info.expected_output {
            Some(expected) if !ebe_doc_model::examples::same_output(output, expected) => {
                (Status::Failed, Some(output_difference(output, expected)))
            }
            _ => (Status::Passed, None),
        }
    } else {
        (Status::Failed, describe(exit, output))
    }
}

/// Why what a test printed is not what its `// Output:` comment says.
fn output_difference(printed: &str, expected: &str) -> String {
    let mut text =
        String::from("printed other lines than its `// Output:` comment says\n  expected:\n");
    for line in expected.lines() {
        text.push_str(&format!("    {line}\n"));
    }
    text.push_str("  printed:\n");
    for line in printed.lines() {
        text.push_str(&format!("    {line}\n"));
    }
    text.trim_end().to_string()
}

/// Why a process failed, when what it printed does not tell: a panic and a test that
/// reported its own failure (exit code 1) say so themselves.
fn describe(exit: ExitStatus, output: &str) -> Option<String> {
    if panicked(exit, output) {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = exit.signal() {
            return Some(match signal_name(signal) {
                Some(name) => format!("killed by signal {signal} ({name})"),
                None => format!("killed by signal {signal}"),
            });
        }
    }
    match exit.code() {
        Some(1) | None => None,
        #[cfg(windows)]
        Some(code) if code as u32 == 0xC000_0005 => {
            Some("crashed: access violation (0xC0000005)".into())
        }
        #[cfg(windows)]
        Some(code) if code as u32 == 0xC000_00FD => {
            Some("crashed: stack overflow (0xC00000FD)".into())
        }
        #[cfg(windows)]
        Some(code) if code < 0 => Some(format!("exited with code {:#010X}", code as u32)),
        Some(code) => Some(format!("exited with code {code}")),
    }
}

#[cfg(unix)]
fn signal_name(signal: i32) -> Option<&'static str> {
    Some(match signal {
        1 => "SIGHUP",
        2 => "SIGINT",
        3 => "SIGQUIT",
        4 => "SIGILL",
        5 => "SIGTRAP",
        6 => "SIGABRT",
        8 => "SIGFPE",
        9 => "SIGKILL",
        11 => "SIGSEGV",
        13 => "SIGPIPE",
        14 => "SIGALRM",
        15 => "SIGTERM",
        #[cfg(target_os = "linux")]
        7 => "SIGBUS",
        #[cfg(not(target_os = "linux"))]
        10 => "SIGBUS",
        _ => return None,
    })
}

/// The chosen tests, one name per line, or as JSON lines with what is known of each.
pub fn list(tests: &[TestInfo], options: &RunOptions, json: bool) -> String {
    let mut out = String::new();
    for info in select(tests, options) {
        if json {
            let line = serde_json::json!({
                "type": "test",
                "event": "discovered",
                "name": info.name,
                "location": info.location,
                "ignore": info.ignore,
                "panics": info.panics,
            });
            out.push_str(&line.to_string());
        } else {
            out.push_str(&info.name);
        }
        out.push('\n');
    }
    out
}

/// Text for people: a line per test, then what the failed tests printed, then a summary.
pub struct Pretty<W: Write> {
    out: W,
    color: bool,
    /// Also show what passing tests printed.
    show_output: bool,
}

impl<W: Write> Pretty<W> {
    pub fn new(out: W, color: bool, show_output: bool) -> Self {
        Pretty { out, color, show_output }
    }

    fn paint(&self, code: &str, text: &str) -> String {
        if self.color { format!("\x1b[{code}m{text}\x1b[0m") } else { text.to_string() }
    }
}

fn plural(n: usize, one: &str) -> String {
    if n == 1 { format!("{n} {one}") } else { format!("{n} {one}s") }
}

impl<W: Write> Reporter for Pretty<W> {
    fn start(&mut self, count: usize, _filtered: usize) {
        let _ = writeln!(self.out, "running {}", plural(count, "test"));
        let _ = self.out.flush();
    }

    fn result(&mut self, outcome: &Outcome) {
        let verdict = match outcome.status {
            Status::Passed => self.paint("32", "ok"),
            Status::Failed => self.paint("1;31", "FAILED"),
            Status::Ignored => self.paint("33", "ignored"),
            Status::Skipped => self.paint("33", "skipped"),
        };
        let reason = match (&outcome.status, &outcome.reason, outcome.leaked) {
            (Status::Ignored | Status::Skipped, Some(reason), _) => format!(", {reason}"),
            (Status::Passed, _, Some((blocks, bytes))) => self.paint(
                "33",
                &format!(", leaked {} ({})", plural(blocks, "block"), plural(bytes, "byte")),
            ),
            (Status::Passed, ..) => match &outcome.leaks_unchecked {
                Some(why) => self.paint("33", &format!(" (leaks not checked: {why})")),
                None => String::new(),
            },
            _ => String::new(),
        };
        let possible = match outcome.possibly_leaked {
            Some((blocks, bytes)) => self.paint(
                "33",
                &format!(
                    ", possibly leaked {} ({})",
                    plural(blocks, "block"),
                    plural(bytes, "byte")
                ),
            ),
            None => String::new(),
        };
        let _ = writeln!(self.out, "test {} ... {verdict}{reason}{possible}", outcome.name);
        // the subtests that failed, or all of them when output is shown
        for sub in &outcome.subtests {
            let shown = match sub.status {
                Status::Failed => true,
                _ => self.show_output,
            };
            if shown {
                let verdict = match sub.status {
                    Status::Passed => self.paint("32", "ok"),
                    Status::Failed => self.paint("1;31", "FAILED"),
                    Status::Ignored | Status::Skipped => self.paint("33", "not run"),
                };
                let _ = writeln!(self.out, "    {} ... {verdict}", sub.name);
            }
        }
        let _ = self.out.flush();
    }

    fn finish(&mut self, outcomes: &[Outcome], summary: &Summary) {
        for outcome in outcomes {
            let shown = match outcome.status {
                Status::Failed => true,
                // the report of what leaked is in what it printed
                Status::Passed if outcome.leaked.is_some() || outcome.possibly_leaked.is_some() => {
                    true
                }
                _ => self.show_output && !outcome.output.is_empty(),
            };
            if !shown {
                continue;
            }
            let _ = writeln!(self.out, "\n---- {} ----", outcome.name);
            let _ = write!(self.out, "{}", outcome.output);
            if !outcome.output.is_empty() && !outcome.output.ends_with('\n') {
                let _ = writeln!(self.out);
            }
            if outcome.status == Status::Failed
                && let Some(reason) = &outcome.reason
            {
                let _ = writeln!(self.out, "{}: test {reason}", self.paint("1", "note"));
            }
            if outcome.status == Status::Passed && outcome.leaked.is_some() {
                let _ = writeln!(
                    self.out,
                    "{}: the test passed, but left memory allocated that nothing refers to \
                     (`--leaks fail` fails it, `#[test(allow_leaks = \"why\")]` allows it)",
                    self.paint("1;33", "warning"),
                );
            }
        }
        let verdict =
            if summary.success() { self.paint("32", "ok") } else { self.paint("1;31", "FAILED") };
        let mut line = format!(
            "\ntest result: {verdict}. {} passed; {} failed",
            summary.passed, summary.failed
        );
        for (count, what) in [
            (summary.ignored, "ignored"),
            (summary.skipped, "skipped"),
            (summary.leaked, "leaked"),
            (summary.possibly_leaked, "possibly leaked"),
            (summary.leaks_unchecked, "not checked for leaks"),
            (summary.filtered, "filtered out"),
        ] {
            if count > 0 {
                line.push_str(&format!("; {count} {what}"));
            }
        }
        line.push_str(&format!("; finished in {:.2}s", summary.duration.as_secs_f64()));
        let _ = writeln!(self.out, "{line}");
        let _ = self.out.flush();
    }
}

/// JSON lines for tools, one object per line:
///
/// - `{"type":"suite","event":"started","test_count":N,"filtered_out":N}` first;
/// - `{"type":"test","event":"ok"|"failed"|"ignored"|"skipped","name":..,"exec_time":secs}`
///   per test, with `"output"` when it printed something, `"reason"` when there is one,
///   `"leaked":{"blocks":..,"bytes":..}` when it left memory nothing refers to,
///   `"possibly_leaked":{"blocks":..,"bytes":..}` when a strict run found memory that only
///   a stack or a register refers to, and
///   `"leaks_unchecked":why` when it passed without being checked for that,
///   after a `{"type":"subtest","event":..,"name":"test/sub","exec_time":secs}` for each of
///   its subtests (`"skipped"` for one the test stopped before);
/// - `{"type":"suite","event":"ok"|"failed","passed":..,"failed":..,"ignored":..,
///   "skipped":..,"leaked":..,"possibly_leaked":..,"leaks_unchecked":..,"filtered_out":..,
///   "exec_time":secs}` last.
///
/// Fields may be added; none will be removed or change meaning.
pub struct JsonLines<W: Write> {
    out: W,
}

impl<W: Write> JsonLines<W> {
    pub fn new(out: W) -> Self {
        JsonLines { out }
    }

    fn line(&mut self, value: serde_json::Value) {
        let _ = writeln!(self.out, "{value}");
        let _ = self.out.flush();
    }
}

impl<W: Write> Reporter for JsonLines<W> {
    fn start(&mut self, count: usize, filtered: usize) {
        self.line(serde_json::json!({ "type": "suite", "event": "started", "test_count": count, "filtered_out": filtered }));
    }

    fn result(&mut self, outcome: &Outcome) {
        for sub in &outcome.subtests {
            self.line(serde_json::json!({
                "type": "subtest",
                "event": event_name(sub.status),
                "name": sub.name,
                "exec_time": sub.duration.as_secs_f64(),
            }));
        }
        let event = event_name(outcome.status);
        let mut value = serde_json::json!({
            "type": "test",
            "event": event,
            "name": outcome.name,
            "exec_time": outcome.duration.as_secs_f64(),
        });
        if !outcome.output.is_empty() {
            value["output"] = outcome.output.clone().into();
        }
        if let Some(reason) = &outcome.reason {
            value["reason"] = reason.clone().into();
        }
        if let Some((blocks, bytes)) = outcome.leaked {
            value["leaked"] = serde_json::json!({ "blocks": blocks, "bytes": bytes });
        }
        if let Some((blocks, bytes)) = outcome.possibly_leaked {
            value["possibly_leaked"] = serde_json::json!({ "blocks": blocks, "bytes": bytes });
        }
        if let Some(why) = &outcome.leaks_unchecked {
            value["leaks_unchecked"] = why.clone().into();
        }
        self.line(value);
    }

    fn finish(&mut self, _outcomes: &[Outcome], summary: &Summary) {
        self.line(serde_json::json!({
            "type": "suite",
            "event": if summary.success() { "ok" } else { "failed" },
            "passed": summary.passed,
            "failed": summary.failed,
            "ignored": summary.ignored,
            "skipped": summary.skipped,
            "leaked": summary.leaked,
            "possibly_leaked": summary.possibly_leaked,
            "leaks_unchecked": summary.leaks_unchecked,
            "filtered_out": summary.filtered,
            "exec_time": summary.duration.as_secs_f64(),
        }));
    }
}

fn event_name(status: Status) -> &'static str {
    match status {
        Status::Passed => "ok",
        Status::Failed => "failed",
        Status::Ignored => "ignored",
        Status::Skipped => "skipped",
    }
}

/// Keeps the outcomes, for a caller that looks at them itself.
#[derive(Debug, Default)]
pub struct Collect {
    pub outcomes: Vec<Outcome>,
}

impl Collect {
    /// The failed tests with what they printed and why they failed, ready to show.
    pub fn failures(&self) -> String {
        let mut text = String::new();
        for outcome in self.outcomes.iter().filter(|o| o.status == Status::Failed) {
            text.push_str(&format!("---- {} ----\n{}", outcome.name, outcome.output));
            if !outcome.output.is_empty() && !outcome.output.ends_with('\n') {
                text.push('\n');
            }
            if let Some(reason) = &outcome.reason {
                text.push_str(&format!("note: test {reason}\n"));
            }
        }
        text
    }
}

impl Reporter for Collect {
    fn result(&mut self, outcome: &Outcome) {
        self.outcomes.push(outcome.clone());
    }

    fn finish(&mut self, _outcomes: &[Outcome], _summary: &Summary) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(name: &str) -> TestInfo {
        TestInfo { name: name.into(), ..TestInfo::default() }
    }

    #[test]
    fn filters_choose_tests() {
        let tests = [
            info("a::parse"),
            info("parse_all"),
            info("write"),
            TestInfo { ignore: Some(String::new()), ..info("slow") },
        ];
        let names = |options: &RunOptions| {
            select(&tests, options).iter().map(|t| t.name.clone()).collect::<Vec<_>>()
        };
        assert_eq!(names(&RunOptions::default()), ["a::parse", "parse_all", "write", "slow"]);
        let filters = RunOptions { filters: vec!["parse".into()], ..RunOptions::default() };
        assert_eq!(names(&filters), ["a::parse", "parse_all"]);
        let exact = RunOptions { exact: true, ..filters.clone() };
        assert!(names(&exact).is_empty());
        let skip = RunOptions { skip: vec!["all".into()], ..filters };
        assert_eq!(names(&skip), ["a::parse"]);
        let only = RunOptions { ignored: Ignored::Only, ..RunOptions::default() };
        assert_eq!(names(&only), ["slow"]);
    }

    #[test]
    fn panic_messages_are_found() {
        assert_eq!(panic_message("x\npanic at src/a.ebe:3: oh no\n"), Some("oh no\n"));
        assert_eq!(
            panic_message("panic at src/a.ebe:3: assertion failed\n  left: 1\n right: 2\n"),
            Some("assertion failed\n  left: 1\n right: 2\n")
        );
        assert_eq!(panic_message("all fine\n"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_simulator_takes_the_signal_out_of_what_started_the_program() {
        use std::os::unix::process::ExitStatusExt;
        let simulator = Launcher::Simulator {
            device: "D".into(),
            dyld: vec![("DYLD_ROOT_PATH".into(), "/it's".into())],
        };
        let command = simulator.command(
            Path::new("/p/test"),
            Path::new("/p"),
            &["3".into()],
            &[("EBE_X".into(), "1".into())],
        );
        let args: Vec<String> =
            command.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args[..5], ["simctl", "spawn", "D", "/bin/sh", "-c"]);
        assert_eq!(args[5], r#"cd "$0" && DYLD_ROOT_PATH='/it'\''s' exec "$@""#);
        assert_eq!(args[6..], ["/p", "/p/test", "3"]);
        assert!(
            command
                .get_envs()
                .any(|(name, value)| name == "SIMCTL_CHILD_EBE_X" && value == Some("1".as_ref()))
        );
        // exit code 134 is 128 + SIGABRT
        let mut output =
            "panic at a.ebe:1: no\nChild process terminated with signal 6: Abort trap\n"
                .to_string();
        let exit = simulator.relayed(ExitStatus::from_raw(134 << 8), &mut output, None);
        assert_eq!((exit.code(), exit.signal()), (None, Some(6)));
        assert_eq!(output, "panic at a.ebe:1: no\n");
        let mut output = "fine\n".to_string();
        assert_eq!(
            simulator.relayed(ExitStatus::from_raw(3 << 8), &mut output, None).code(),
            Some(3)
        );
        assert_eq!(output, "fine\n");
    }

    #[cfg(unix)]
    #[test]
    fn an_android_device_sends_a_tests_events_after_its_output() {
        use std::os::unix::process::ExitStatusExt;
        let device = Launcher::Adb {
            adb: "/sdk/adb".into(),
            serial: "emulator-5554".into(),
            remote: "/data/local/tmp/ebe/p".into(),
        };
        assert_eq!(
            device.there(Path::new("/p/.ebe/test-tmp/9/4.events")),
            "/data/local/tmp/ebe/p/tmp/4.events"
        );
        let run =
            device.command(Path::new("/p/.ebe/build/hello"), Path::new("/p"), &["a b".into()], &[]);
        let args: Vec<String> = run.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(
            args,
            [
                "-s",
                "emulator-5554",
                "shell",
                "cd '/data/local/tmp/ebe/p/root' && '/data/local/tmp/ebe/p/hello' 'a b'"
            ]
        );
        let env =
            [("EBE_TEST_EVENTS".to_string(), "/data/local/tmp/ebe/p/tmp/4.events".to_string())];
        let test =
            device.command(Path::new("/p/.ebe/build/tests"), Path::new("/p"), &["4".into()], &env);
        let script =
            test.get_args().last().map(|a| a.to_string_lossy().into_owned()).unwrap_or_default();
        assert!(script.starts_with("sh -c '") && script.ends_with("' 2>/dev/null"), "{script}");
        assert!(script.contains("EBE_TEST_EVENTS="), "{script}");

        let dir = std::env::temp_dir().join(format!("ebe-runner-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let events = dir.join("4.events");
        let mut output =
            format!("said\nmore\n{EVENTS_MARK}\n{{\"event\":\"skip\",\"reason\":\"why\"}}\n");
        let exit = device.relayed(ExitStatus::from_raw(139 << 8), &mut output, Some(&events));
        assert_eq!(exit.signal(), Some(11));
        assert_eq!(output, "said\nmore");
        assert_eq!(Events::read(&events).skipped.as_deref(), Some("why"));
        let _ = std::fs::remove_dir_all(&dir);
        // nothing after the mark: no file
        let mut output = format!("x\n\n{EVENTS_MARK}\n");
        device.relayed(ExitStatus::from_raw(0), &mut output, Some(&events));
        assert_eq!(output, "x\n");
        assert!(!events.exists());
    }
}
