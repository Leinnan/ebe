//! Showing how far a build is while it runs, and how long it took once it is done.
//!
//! In a terminal that is one line, drawn again in place a few times a second and taken away
//! before anything else is printed: the stage, how much of its work is done, what is being
//! worked on and the time so far. It appears only once a build has taken a moment, so the
//! builds that take a tenth of a second show nothing, as before. Where the output is not a
//! terminal nothing is shown, unless `EBE_PROGRESS=plain` asks for a line per stage.

use std::io::{IsTerminal, Write};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ebe_engine::progress::Stage;
use ebe_engine::{Counters, Progress, Snapshot};

use crate::Style;

/// How a build's progress is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// One line of a terminal, drawn again in place.
    Live,
    /// A line per stage, for a log.
    Plain,
    Off,
}

/// What `EBE_PROGRESS` and the kind of output ask for: `never` shows nothing, `plain`
/// prints lines wherever the output goes, and otherwise a terminal gets the live line.
pub fn mode() -> Mode {
    let setting = std::env::var("EBE_PROGRESS").unwrap_or_default();
    let terminal = std::io::stderr().is_terminal()
        && std::env::var("TERM").map_or(true, |term| term != "dumb");
    choose(&setting, terminal)
}

fn choose(setting: &str, terminal: bool) -> Mode {
    match setting {
        "never" | "off" | "0" => Mode::Off,
        "plain" => Mode::Plain,
        _ if terminal => Mode::Live,
        _ => Mode::Off,
    }
}

/// A build that is over sooner than this shows no line at all.
const QUIET: Duration = Duration::from_millis(200);
/// How often the line is drawn again: the spinner turns and the time goes up.
const FRAME: Duration = Duration::from_millis(80);
/// How often a stage that goes on says so again, in a log.
const AGAIN: Duration = Duration::from_secs(10);
/// A command that took less than this ends without saying how long it took.
const WORTH_SAYING: Duration = Duration::from_secs(1);

const SPINNER: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

#[derive(Default)]
struct State {
    snapshot: Snapshot,
    /// A build in this process, which is asked how far it is; a daemon's build tells.
    source: Option<Progress>,
    done: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

/// The line that shows a build's progress, from `start` to `finish`.
pub struct Status {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Status {
    /// Start showing, as `mode` says. Nothing is drawn for the first moment.
    pub fn start(mode: Mode) -> Status {
        let shared = Arc::new(Shared::default());
        let thread = (mode != Mode::Off).then(|| {
            let shared = shared.clone();
            std::thread::spawn(move || show(&shared, mode))
        });
        Status { shared, thread }
    }

    /// The daemon said how far the build is.
    pub fn update(&self, snapshot: Snapshot) {
        self.shared.state.lock().unwrap_or_else(|e| e.into_inner()).snapshot = snapshot;
        self.shared.wake.notify_all();
    }

    /// Show a build of this process, which writes how far it is into `progress`.
    pub fn watch(&self, progress: &Progress) {
        self.shared.state.lock().unwrap_or_else(|e| e.into_inner()).source = Some(progress.clone());
    }

    /// Take the line away. What is printed after this is on a line of its own.
    pub fn finish(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        self.shared.state.lock().unwrap_or_else(|e| e.into_inner()).done = true;
        self.shared.wake.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Status {
    fn drop(&mut self) {
        self.stop();
    }
}

fn show(shared: &Shared, mode: Mode) {
    let started = Instant::now();
    let style = Style { color: true };
    let mut drawn = false;
    let mut frame = 0usize;
    // for a log: the last stage that got a line (and whether its work was counted yet,
    // and whether it was another build's), and when
    let mut said: Option<((Stage, bool, bool), Instant)> = None;
    let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        let done = state.done;
        let snapshot = match &state.source {
            Some(progress) => progress.snapshot(),
            None => state.snapshot.clone(),
        };
        drop(state);
        match mode {
            Mode::Live if done => {
                if drawn {
                    let mut err = std::io::stderr().lock();
                    let _ = write!(err, "\r\x1b[2K");
                    let _ = err.flush();
                }
            }
            Mode::Live => {
                if started.elapsed() >= QUIET {
                    let text = line(&snapshot, started.elapsed(), terminal_width(), frame, &style);
                    let mut err = std::io::stderr().lock();
                    // the line is cut to the terminal's width; should the width be wrong, the
                    // terminal cuts it too instead of wrapping it onto a line that would stay
                    let _ = write!(err, "\r\x1b[2K\x1b[?7l{text}\x1b[?7h");
                    let _ = err.flush();
                    drawn = true;
                    frame += 1;
                }
            }
            Mode::Plain => {
                let key = (snapshot.stage, snapshot.total > 0, snapshot.queued);
                let news = match said {
                    Some((last, _)) if last != key => true,
                    Some((_, at)) => at.elapsed() >= AGAIN,
                    None => true,
                };
                if news && let Some(text) = plain(&snapshot) {
                    eprintln!("ebe: {text}");
                    said = Some((key, Instant::now()));
                }
            }
            Mode::Off => {}
        }
        if done {
            break;
        }
        state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state.done {
            state = if mode == Mode::Live {
                // the live line keeps its own pace, whenever the news comes
                shared
                    .wake
                    .wait_timeout_while(state, FRAME, |state| !state.done)
                    .unwrap_or_else(|e| e.into_inner())
                    .0
            } else {
                // a log's line follows the news at once
                shared
                    .wake
                    .wait_timeout(state, Duration::from_millis(250))
                    .unwrap_or_else(|e| e.into_inner())
                    .0
            };
        }
    }
}

/// The name of a stage, as the timings name it.
fn stage_name(stage: Stage) -> &'static str {
    match stage {
        Stage::Idle => "",
        Stage::Scan => "scan",
        Stage::Parse => "parse",
        Stage::Check => "check",
        Stage::Native => "native",
        Stage::Plan => "plan",
        Stage::Codegen => "codegen",
        Stage::Link => "link",
    }
}

/// What a stage is doing: how much of its work is done, and on what it is working.
fn doing(snapshot: &Snapshot) -> String {
    let counted = snapshot.total > 0;
    let count = format!("{}/{}", snapshot.done.min(snapshot.total), snapshot.total);
    let with_detail = |text: String| match snapshot.detail.is_empty() {
        true => text,
        false if text.is_empty() => snapshot.detail.clone(),
        false => format!("{text}  {}", snapshot.detail),
    };
    match snapshot.stage {
        Stage::Idle => String::new(),
        Stage::Scan => "looking for changes".to_string(),
        Stage::Parse | Stage::Check if counted => format!("{count} files"),
        Stage::Parse | Stage::Check => String::new(),
        Stage::Native if counted => with_detail(format!("compiling C {count}")),
        Stage::Native if snapshot.detail.is_empty() => "native libraries".to_string(),
        Stage::Native | Stage::Plan | Stage::Link => with_detail(String::new()),
        Stage::Codegen if counted => with_detail(count),
        Stage::Codegen => with_detail(String::new()),
    }
}

/// The time so far, short: `12.4s`, `1m05s`.
fn clock(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    if seconds < 60 {
        format!("{:.1}s", elapsed.as_secs_f64())
    } else {
        format!("{}m{:02}s", seconds / 60, seconds % 60)
    }
}

/// The live line for `snapshot`, no wider than `width` columns.
fn line(
    snapshot: &Snapshot,
    elapsed: Duration,
    width: usize,
    frame: usize,
    style: &Style,
) -> String {
    let spinner = SPINNER[frame % SPINNER.len()].to_string();
    let time = clock(elapsed);
    let (name, text) = if snapshot.queued {
        // the build that runs is another request's; what it does is what there is to show
        let theirs = match doing(snapshot) {
            text if text.is_empty() => stage_name(snapshot.stage).to_string(),
            text => text,
        };
        let text = if theirs.is_empty() { String::new() } else { format!(" · {theirs}") };
        ("waiting  ".to_string(), format!("for the build already running{text}"))
    } else if snapshot.stage == Stage::Idle {
        // nothing was heard of the build yet
        ("waiting  ".to_string(), "for the compiler daemon".to_string())
    } else {
        (format!("{:<8} ", stage_name(snapshot.stage)), doing(snapshot))
    };
    // spinner, space, name, text, two spaces, time; one column is left free, since a
    // terminal may wrap when its last column is written
    let room = width.saturating_sub(1).min(100);
    let fixed = 2 + name.chars().count() + 2 + time.chars().count();
    let text = cut(&text, room.saturating_sub(fixed));
    let used = fixed + text.chars().count();
    let pad = " ".repeat(room.min(72).saturating_sub(used));
    if room < fixed {
        // too narrow for anything but the time
        return format!("{} {time}", style.paint("36", &spinner));
    }
    format!(
        "{} {}{text}{pad}  {}",
        style.paint("36", &spinner),
        style.paint("1", &name),
        style.paint("2", &time)
    )
}

/// `text` in at most `columns` characters, the end replaced by `…` when it is longer.
fn cut(text: &str, columns: usize) -> String {
    if text.chars().count() <= columns {
        return text.to_string();
    }
    let mut kept: String = text.chars().take(columns.saturating_sub(1)).collect();
    if columns > 0 {
        kept.push('…');
    }
    kept
}

/// The line a log gets for `snapshot`, when its stage is worth one.
fn plain(snapshot: &Snapshot) -> Option<String> {
    if snapshot.queued {
        return Some("waiting for the build already running".to_string());
    }
    let counted = snapshot.total > 0;
    let progress = || match snapshot.done {
        0 => format!("{} files", snapshot.total),
        done => format!("{}/{} files", done.min(snapshot.total), snapshot.total),
    };
    Some(match snapshot.stage {
        // over too soon to be news, or not known yet to be any work at all
        Stage::Idle | Stage::Scan | Stage::Plan => return None,
        Stage::Parse if counted => format!("parsing ({})", progress()),
        Stage::Check if counted => format!("checking ({})", progress()),
        Stage::Parse | Stage::Check => return None,
        Stage::Native if counted => format!("compiling C sources ({})", progress()),
        Stage::Native if snapshot.detail.is_empty() => return None,
        Stage::Native => format!("building native libraries: {}", snapshot.detail),
        Stage::Codegen if counted => {
            format!(
                "generating code ({}/{} objects)",
                snapshot.done.min(snapshot.total),
                snapshot.total
            )
        }
        Stage::Codegen => "generating code".to_string(),
        Stage::Link if snapshot.detail.is_empty() => "linking".to_string(),
        Stage::Link => format!("linking {}", snapshot.detail),
    })
}

/// How wide the terminal is, in columns.
fn terminal_width() -> usize {
    #[cfg(unix)]
    {
        // SAFETY: `winsize` is plain numbers, and the call only writes into the one given
        let mut size: libc::winsize = unsafe { std::mem::zeroed() };
        if unsafe { libc::ioctl(libc::STDERR_FILENO, libc::TIOCGWINSZ, &mut size) } == 0
            && size.ws_col > 0
        {
            return size.ws_col as usize;
        }
    }
    std::env::var("COLUMNS")
        .ok()
        .and_then(|columns| columns.parse().ok())
        .filter(|columns| *columns > 0)
        .unwrap_or(80)
}

/// What a command that took a while ends with: `what` (`Built app`, `Finished`), how long
/// it took, and the work that was done for it.
pub fn summary(mode: Mode, what: &str, elapsed: Duration, counters: Option<&Counters>) {
    if mode == Mode::Off || elapsed < WORTH_SAYING {
        return;
    }
    let style = Style { color: mode == Mode::Live };
    eprintln!("{}", summary_line(what, elapsed, counters, &style));
}

fn summary_line(
    what: &str,
    elapsed: Duration,
    counters: Option<&Counters>,
    style: &Style,
) -> String {
    let (verb, rest) = what.split_once(' ').unwrap_or((what, ""));
    let mut parts = Vec::new();
    if let Some(counters) = counters {
        let plural =
            |n: u32, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        if counters.c_files > 0 {
            parts.push(plural(counters.c_files, "C file", "C files"));
        }
        if counters.checked > 0 {
            parts.push(format!("{} checked", plural(counters.checked, "file", "files")));
        }
        let objects = counters.objects + counters.instances;
        if objects > 0 {
            parts.push(plural(objects, "object", "objects"));
        }
    }
    let work = if parts.is_empty() { String::new() } else { format!(" ({})", parts.join(", ")) };
    let rest = if rest.is_empty() { String::new() } else { format!(" {rest}") };
    format!("   {}{rest} in {:.1} s{work}", style.paint("1;32", verb), elapsed.as_secs_f64())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Style = Style { color: false };

    fn at(stage: Stage, done: u32, total: u32, detail: &str) -> Snapshot {
        Snapshot { stage, done, total, detail: detail.to_string(), queued: false }
    }

    #[test]
    fn the_output_and_the_setting_choose_the_mode() {
        assert_eq!(choose("", true), Mode::Live);
        assert_eq!(choose("", false), Mode::Off);
        assert_eq!(choose("plain", false), Mode::Plain);
        assert_eq!(choose("plain", true), Mode::Plain);
        assert_eq!(choose("never", true), Mode::Off);
    }

    #[test]
    fn the_line_says_the_stage_its_work_and_the_time() {
        let native = at(Stage::Native, 87, 250, "sdl3: SDL_blit.c");
        let shown = line(&native, Duration::from_millis(12_400), 120, 2, &PLAIN);
        assert!(
            shown.starts_with("⠹ native   compiling C 87/250  sdl3: SDL_blit.c  "),
            "{shown:?}"
        );
        // the time ends the line, in the same column whatever the stage says
        assert!(shown.ends_with("  12.4s"), "{shown:?}");
        assert_eq!(shown.chars().count(), 72);
        let codegen = at(Stage::Codegen, 141, 213, "game-demo");
        let shown = line(&codegen, Duration::from_secs(66), 120, 0, &PLAIN);
        assert!(shown.starts_with("⠋ codegen  141/213  game-demo  "), "{shown:?}");
        assert!(shown.ends_with("  1m06s"), "{shown:?}");
        assert_eq!(shown.chars().count(), 72);
        let link = at(Stage::Link, 0, 0, "game-demo");
        assert!(
            line(&link, Duration::from_secs(1), 120, 0, &PLAIN)
                .starts_with("⠋ link     game-demo ")
        );
        let check = at(Stage::Check, 120, 377, "");
        assert!(
            line(&check, Duration::from_secs(1), 120, 0, &PLAIN)
                .starts_with("⠋ check    120/377 files ")
        );
    }

    #[test]
    fn the_line_fits_the_terminal() {
        let native = at(
            Stage::Native,
            87,
            250,
            "sdl3: src/video/a/very/long/path/to/a/source/file/SDL_blit_auto.c",
        );
        for width in [0, 1, 5, 12, 20, 40, 60, 80, 200] {
            let text = line(&native, Duration::from_secs(5), width, 0, &PLAIN);
            assert!(text.chars().count() < width.max(8), "{width}: {text:?}");
        }
        let narrow = line(&native, Duration::from_secs(5), 40, 0, &PLAIN);
        assert_eq!(narrow, "⠋ native   compiling C 87/250  s…  5.0s");
    }

    #[test]
    fn a_request_that_waits_says_what_it_waits_for() {
        let nothing_yet = Snapshot::default();
        assert!(
            line(&nothing_yet, Duration::from_secs(1), 120, 0, &PLAIN)
                .starts_with("⠋ waiting  for the compiler daemon ")
        );
        let queued = Snapshot { queued: true, ..at(Stage::Native, 3, 9, "sdl3: SDL_blit.c") };
        assert!(line(&queued, Duration::from_secs(1), 120, 0, &PLAIN).starts_with(
            "⠋ waiting  for the build already running · compiling C 3/9  sdl3: SDL_blit.c "
        ));
        // between that build and this one's turn
        let between = Snapshot { queued: true, ..Snapshot::default() };
        assert!(
            line(&between, Duration::from_secs(1), 120, 0, &PLAIN)
                .starts_with("⠋ waiting  for the build already running  ")
        );
        let checking = Snapshot { queued: true, ..at(Stage::Check, 0, 0, "") };
        assert!(
            line(&checking, Duration::from_secs(1), 120, 0, &PLAIN)
                .starts_with("⠋ waiting  for the build already running · check ")
        );
        assert_eq!(plain(&queued).as_deref(), Some("waiting for the build already running"));
    }

    #[test]
    fn a_log_gets_a_line_for_the_stages_that_take_time() {
        assert_eq!(plain(&at(Stage::Scan, 0, 0, "")), None);
        assert_eq!(plain(&at(Stage::Plan, 0, 0, "app")), None);
        // a stage that may find nothing to do
        assert_eq!(plain(&at(Stage::Check, 0, 0, "")), None);
        assert_eq!(plain(&at(Stage::Native, 0, 0, "")), None);
        assert_eq!(plain(&at(Stage::Check, 0, 12, "")).as_deref(), Some("checking (12 files)"));
        assert_eq!(
            plain(&at(Stage::Native, 0, 250, "")).as_deref(),
            Some("compiling C sources (250 files)")
        );
        assert_eq!(
            plain(&at(Stage::Native, 87, 250, "x")).as_deref(),
            Some("compiling C sources (87/250 files)")
        );
        assert_eq!(
            plain(&at(Stage::Native, 0, 0, "cargo (iroh): Compiling tokio v1.40.0")).as_deref(),
            Some("building native libraries: cargo (iroh): Compiling tokio v1.40.0")
        );
        assert_eq!(
            plain(&at(Stage::Codegen, 213, 213, "app")).as_deref(),
            Some("generating code (213/213 objects)")
        );
        assert_eq!(plain(&at(Stage::Link, 0, 0, "app")).as_deref(), Some("linking app"));
    }

    #[test]
    fn the_summary_says_what_was_done() {
        let counters =
            Counters { c_files: 250, objects: 180, instances: 33, ..Counters::default() };
        assert_eq!(
            summary_line("Built game-demo", Duration::from_millis(65_900), Some(&counters), &PLAIN),
            "   Built game-demo in 65.9 s (250 C files, 213 objects)"
        );
        let checked = Counters { checked: 1, objects: 1, ..Counters::default() };
        assert_eq!(
            summary_line("Finished", Duration::from_millis(1_240), Some(&checked), &PLAIN),
            "   Finished in 1.2 s (1 file checked, 1 object)"
        );
        assert_eq!(
            summary_line("Finished", Duration::from_secs(2), None, &PLAIN),
            "   Finished in 2.0 s"
        );
    }
}
