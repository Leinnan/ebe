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
use std::path::Path;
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
    if options.skip.iter().any(|s| name.contains(s.as_str()))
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
    let mut summary = Summary { filtered: tests.len() - planned.len(), ..Summary::default() };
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
fn run_one(root: &Path, executable: &Path, test: &Planned, options: &RunOptions, scratch: &Path) -> Outcome {
    let started = Instant::now();
    let failed = |reason: String| Outcome {
        name: test.info.name.clone(),
        status: Status::Failed,
        output: String::new(),
        reason: Some(reason),
        duration: started.elapsed(),
        subtests: Vec::new(),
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
    let mut command = Command::new(executable);
    command.arg(test.index.to_string());
    if let Some(subtests) = &test.subtests {
        command.arg(subtests);
    }
    // the directory of the test's package, where its `testdata` is
    let dir = test.info.location.rsplit_once('/').map_or(".", |(dir, _)| dir);
    command
        .env("EBE_TEST_DIR", dir)
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(writer_too)
        .stderr(writer)
        .env("EBE_TEST_TEMP", scratch.join(test.index.to_string()))
        .env("EBE_TEST_EVENTS", &events);
    if options.update {
        command.env("EBE_UPDATE", "1");
    }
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
    let output = String::from_utf8_lossy(&buffer.lock().unwrap_or_else(|p| p.into_inner())).into_owned();
    let (mut status, mut reason) = match exit {
        Ok(exit) => verdict(test.info, exit, &output),
        Err(reason) => (Status::Failed, Some(reason)),
    };
    let reported = Events::read(&events);
    let _ = std::fs::remove_file(&events);
    if let Some(why) = reported.skipped
        && status == Status::Passed
    {
        status = Status::Skipped;
        reason = Some(why).filter(|r| !r.is_empty());
    }
    // a subtest that started and never ended is where the test stopped
    let subtests = reported
        .subtests
        .into_iter()
        .map(|(name, ended)| {
            let (status, duration) = ended.unwrap_or(match status {
                Status::Failed => (Status::Failed, Duration::ZERO),
                _ => (Status::Skipped, Duration::ZERO),
            });
            Subtest { name, status, duration }
        })
        .collect();
    Outcome { name: test.info.name.clone(), status, output, reason, duration, subtests }
}

/// What a test told the runner about itself, in the file it was given
/// (`core::testing` writes it): its subtests, and whether it skipped.
#[derive(Default)]
struct Events {
    /// Each subtest, with how it ended if it did.
    subtests: Vec<(String, Option<(Status, Duration)>)>,
    /// Set when the test skipped, with the reason.
    skipped: Option<String>,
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
                    let status = if event["status"] == "ok" { Status::Passed } else { Status::Failed };
                    let duration = Duration::from_secs_f64(event["exec_time"].as_f64().unwrap_or(0.0).max(0.0));
                    if let Some(entry) = events.subtests.iter_mut().rev().find(|(n, end)| *n == name && end.is_none()) {
                        entry.1 = Some((status, duration));
                    }
                }
                Some("skip") => events.skipped = Some(event["reason"].as_str().unwrap_or_default().to_string()),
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
                (Status::Failed, Some(format!("panicked, but the message does not contain `{expected}`")))
            };
        }
        if exit.success() {
            return (Status::Failed, Some(format!("did not panic; it should have panicked with `{expected}`")));
        }
        return (Status::Failed, Some(describe(exit, output).unwrap_or_else(|| "failed without panicking".into())));
    }
    if exit.success() {
        (Status::Passed, None)
    } else {
        (Status::Failed, describe(exit, output))
    }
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
        Some(code) if code as u32 == 0xC000_0005 => Some("crashed: access violation (0xC0000005)".into()),
        #[cfg(windows)]
        Some(code) if code as u32 == 0xC000_00FD => Some("crashed: stack overflow (0xC00000FD)".into()),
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
        let reason = match (&outcome.status, &outcome.reason) {
            (Status::Ignored | Status::Skipped, Some(reason)) => format!(", {reason}"),
            _ => String::new(),
        };
        let _ = writeln!(self.out, "test {} ... {verdict}{reason}", outcome.name);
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
        }
        let verdict = if summary.success() { self.paint("32", "ok") } else { self.paint("1;31", "FAILED") };
        let mut line = format!("\ntest result: {verdict}. {} passed; {} failed", summary.passed, summary.failed);
        for (count, what) in [(summary.ignored, "ignored"), (summary.skipped, "skipped"), (summary.filtered, "filtered out")] {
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
///   per test, with `"output"` when it printed something and `"reason"` when there is one,
///   after a `{"type":"subtest","event":..,"name":"test/sub","exec_time":secs}` for each of
///   its subtests (`"skipped"` for one the test stopped before);
/// - `{"type":"suite","event":"ok"|"failed","passed":..,"failed":..,"ignored":..,
///   "skipped":..,"filtered_out":..,"exec_time":secs}` last.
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
        let tests = [info("a::parse"), info("parse_all"), info("write"), TestInfo { ignore: Some(String::new()), ..info("slow") }];
        let names = |options: &RunOptions| select(&tests, options).iter().map(|t| t.name.clone()).collect::<Vec<_>>();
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
}
