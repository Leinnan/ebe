//! The `ebe` command line.
//!
//! Every command except `new` and `dump-cst` is a thin client of the per-workspace daemon,
//! which owns the compiler state and the redb cache. `ebe lsp` is the same kind of client: it
//! only forwards the editor's language-server traffic to the daemon.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use clap::{Args, CommandFactory, Parser, Subcommand, ValueEnum};
use ebe_engine::{Backend, Bins, BuildOptions, BuildProfile, runner};
use ebe_daemon::client;
use ebe_daemon::proto::{Request, Response, WireDiagnostic};

mod doc;
mod doctest;
mod pkg;
mod watch;
mod web;

/// The compiler builds its trees and types out of many small allocations, on every core at
/// once. With this allocator in place of the system's, checking a large project took about a
/// third less time and generating code for one full of generic instances about 40% less.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[derive(Parser)]
#[command(name = "ebe", version = env!("EBE_VERSION"), about = "The Ebe programming language")]
struct Cli {
    #[command(subcommand)]
    command: Command,
    /// Use only git dependencies fetched before; fail when one is missing
    #[arg(long, global = true)]
    offline: bool,
    /// Fail when `ebe.lock` would have to change
    #[arg(long, global = true)]
    locked: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Create a new project in a directory of the given name
    New {
        name: String,
        /// Make a library, with a function and a test of it, instead of a program
        #[arg(long)]
        lib: bool,
    },
    /// Make the current directory a project
    Init {
        /// Make a library instead of a program
        #[arg(long)]
        lib: bool,
        /// The package's name; the directory's when not given
        #[arg(long)]
        name: Option<String>,
    },
    /// Declare a dependency on the package in a directory or a git repository, and fetch it
    Add {
        /// A directory, or the address of a git repository
        source: String,
        /// What the dependency is imported as; the package's own name when not given
        #[arg(long)]
        name: Option<String>,
        /// A branch of the repository
        #[arg(long)]
        branch: Option<String>,
        /// A tag of the repository
        #[arg(long)]
        tag: Option<String>,
        /// A commit of the repository
        #[arg(long)]
        rev: Option<String>,
        /// The directory inside the repository that holds the package
        #[arg(long)]
        dir: Option<String>,
    },
    /// Move git dependencies on to what their branch or tag names now, in `ebe.lock`
    Update {
        /// The dependencies to update; all of them when none are given
        names: Vec<String>,
    },
    /// Show the dependencies as a tree
    Tree,
    /// Report errors and warnings without producing an executable
    Check {
        /// Print how long each stage of the compiler took
        #[arg(long)]
        timings: bool,
        /// How to show the diagnostics: for people, or as a JSON object on each line
        #[arg(long, value_enum, default_value = "pretty", alias = "message-format")]
        format: MessageFormat,
    },
    /// Compile and link the project
    Build(BuildArgs),
    /// Build, then lay the programs out as the system installs them, with the icon and
    /// metadata of `[metadata]`: an application on macOS, a tree with desktop entries on
    /// Linux, a directory on Windows; in `.ebe/bundle/`
    Bundle(BuildArgs),
    /// Build and run the project
    Run {
        #[command(flatten)]
        build: BuildArgs,
        /// Arguments passed to the program
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Build and run the project, then build it again and restart it whenever a file it is
    /// made from changes; a failed build leaves the running program alone
    Watch {
        #[command(flatten)]
        build: BuildArgs,
        /// Clear the terminal before each build
        #[arg(long)]
        clear: bool,
        /// Arguments passed to the program
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Build the project and run its `#[test]` functions
    Test(TestArgs),
    /// Format source files (all files in `src/` when none are given; `-` reads standard input
    /// and writes standard output)
    Fmt {
        /// Only report files that would change; exit with 1 if there are any
        #[arg(long)]
        check: bool,
        /// Read the source from standard input and write it formatted to standard output
        #[arg(long)]
        stdin: bool,
        paths: Vec<PathBuf>,
    },
    /// Write documentation of the project's packages: HTML pages in `.ebe/doc`, or a JSON
    /// description, or Markdown files
    Doc {
        #[command(subcommand)]
        action: Option<DocCommand>,
        /// Serve the documentation to this machine, bringing it up to date whenever a page is loaded
        #[arg(long)]
        serve: bool,
        /// Port to serve on (0 picks a free one)
        #[arg(long, default_value_t = 8765, requires = "serve")]
        port: u16,
        /// Show the documentation in the browser
        #[arg(long)]
        open: bool,
        /// Document the core library instead, in `.ebe/doc-core`; with `--deps`, everything
        #[arg(long)]
        core: bool,
        /// Document the project's dependencies along with it
        #[arg(long)]
        deps: bool,
        /// Document the libraries the project can use, core and its dependencies, without the
        /// project itself
        #[arg(long, conflicts_with_all = ["core", "deps"])]
        libraries: bool,
        /// What to write: `html` pages to browse, a `json` description for a website, or
        /// `markdown` files for people and programs to read; repeat for more than one
        #[arg(long = "format", value_enum)]
        formats: Vec<DocFormat>,
        /// Where to write, in place of `.ebe/doc...`; with several formats, a directory for
        /// each below it
        #[arg(long, conflicts_with = "serve")]
        out: Option<PathBuf>,
        /// Fail when a link in a doc comment names nothing that is documented
        #[arg(long)]
        deny_warnings: bool,
        /// Merge descriptions that `--format raw` wrote on several systems, in place of
        /// describing this project, and write the formats asked for to `--out`: an item that
        /// only some systems have says which
        #[arg(long, num_args = 1.., value_name = "DOCS_JSON", requires = "out", conflicts_with_all = ["serve", "core", "deps", "libraries"])]
        merge: Vec<PathBuf>,
    },
    /// Fetch the git dependencies that are not fetched yet, as `ebe.lock` pins them
    Fetch,
    /// Remove everything the compiler generated for this project (`.ebe/`)
    Clean,
    /// Language server over stdio (started by editors)
    Lsp,
    /// Print a script that completes `ebe` commands in a shell
    Completions {
        /// The shell: bash, zsh, fish, elvish or powershell
        shell: clap_complete::Shell,
    },
    /// Manage the background compiler daemon of this workspace
    Daemon {
        #[command(subcommand)]
        command: DaemonCommand,
    },
    /// Print the syntax tree of a file
    #[command(hide = true)]
    DumpCst { file: PathBuf },
}

#[derive(Clone, Copy, ValueEnum)]
enum CliBackend {
    Cranelift,
    Llvm,
}

#[derive(Args)]
struct BuildArgs {
    /// Select the release build profile
    #[arg(long)]
    release: bool,
    /// Select the code generation backend
    #[arg(long, value_enum, default_value = "cranelift")]
    backend: CliBackend,
    /// Print how long each stage of the compiler took
    #[arg(long)]
    timings: bool,
    /// Build for another machine: `wasm32-emscripten` makes a page for the browser (with the
    /// LLVM backend and the Emscripten SDK)
    #[arg(long)]
    target: Option<String>,
    /// How to show the diagnostics: for people, or as a JSON object on each line
    #[arg(long, value_enum, default_value = "pretty", alias = "message-format")]
    format: MessageFormat,
    /// Only the program of this name, of those `[bin]` in ebe.toml declares
    #[arg(long)]
    bin: Option<String>,
    /// Make a hot build, whose functions a patch can replace while it runs: with `watch`,
    /// edits inside functions go into the running program without restarting it
    #[arg(long)]
    hot: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum MessageFormat {
    /// Each diagnostic with the line it is about, underlined
    Pretty,
    /// A JSON object for each diagnostic, then one with the totals
    Json,
}

impl BuildArgs {
    /// The programs to build: the one `--bin` names, or else `otherwise`.
    fn bins(&self, otherwise: Bins) -> Bins {
        self.bin.clone().map_or(otherwise, Bins::Named)
    }

    /// The target asked for, now set for this process; `true` when it is not the host.
    fn select_target(&self) -> Result<bool, String> {
        let Some(name) = &self.target else { return Ok(false) };
        let target = ebe_sema::target::Target::parse(name)
            .ok_or_else(|| format!("unknown target `{name}`; the targets are `host` and `wasm32-emscripten`"))?;
        ebe_sema::target::set(target)?;
        Ok(!target.is_host())
    }
}

impl From<BuildArgs> for BuildOptions {
    fn from(args: BuildArgs) -> Self {
        let other_target = args.target.as_deref().is_some_and(|t| t != "host");
        Self {
            backend: match args.backend {
                // only LLVM generates code for another machine
                _ if other_target => Backend::Llvm,
                CliBackend::Cranelift => Backend::Cranelift,
                CliBackend::Llvm => Backend::Llvm,
            },
            profile: if args.release { BuildProfile::Release } else { BuildProfile::Dev },
            hot: args.hot,
            standalone: false,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum TestFormat {
    /// A line per test, then the output of those that failed
    Pretty,
    /// JSON lines, one object per event, for editors and other tools
    Json,
}

#[derive(Args)]
struct TestArgs {
    /// Run only the tests whose name contains one of these
    filters: Vec<String>,
    /// Filters must match whole test names (`shapes::area`)
    #[arg(long)]
    exact: bool,
    /// Leave out the tests whose name contains this; may be given more than once
    #[arg(long, value_name = "TEXT")]
    skip: Vec<String>,
    /// Run only the tests marked `#[test(ignore)]`
    #[arg(long, conflicts_with = "include_ignored")]
    ignored: bool,
    /// Run the tests marked `#[test(ignore)]` as well as the others
    #[arg(long)]
    include_ignored: bool,
    /// List the tests that would run instead of running them
    #[arg(long)]
    list: bool,
    /// Build the tests and print how to run each one that would run (as JSON with
    /// `--format json`), for a debugger, instead of running them
    #[arg(long)]
    no_run: bool,
    /// Run the examples in the project's doc comments instead of its tests
    #[arg(long, conflicts_with = "core")]
    doc: bool,
    /// How many tests run at the same time (default: one per core)
    #[arg(short = 'j', long, value_name = "N")]
    jobs: Option<usize>,
    /// Seconds a test may run before it is stopped and fails; 0 for no limit
    #[arg(long, value_name = "SECS", default_value_t = 60)]
    timeout: u64,
    /// Show what passing tests printed too
    #[arg(long)]
    show_output: bool,
    /// How to report the results
    #[arg(long, value_enum, default_value = "pretty")]
    format: TestFormat,
    /// Let tests rewrite the golden files they compare their results with
    #[arg(long)]
    update: bool,
    /// Select the release build profile
    #[arg(long)]
    release: bool,
    /// Select the code generation backend
    #[arg(long, value_enum, default_value = "cranelift")]
    backend: CliBackend,
    /// Run the tests of the core library instead of the project's (for work on the compiler)
    #[arg(long)]
    core: bool,
}

impl TestArgs {
    fn build_options(&self) -> BuildOptions {
        BuildOptions {
            backend: match self.backend {
                CliBackend::Cranelift => Backend::Cranelift,
                CliBackend::Llvm => Backend::Llvm,
            },
            profile: if self.release { BuildProfile::Release } else { BuildProfile::Dev },
            hot: false,
            standalone: false,
        }
    }

    fn run_options(&self) -> runner::RunOptions {
        runner::RunOptions {
            filters: self.filters.clone(),
            exact: self.exact,
            skip: self.skip.clone(),
            ignored: if self.ignored {
                runner::Ignored::Only
            } else if self.include_ignored {
                runner::Ignored::Include
            } else {
                runner::Ignored::Skip
            },
            jobs: self.jobs.unwrap_or(0),
            timeout: (self.timeout > 0).then(|| std::time::Duration::from_secs(self.timeout)),
            update: self.update,
        }
    }
}

#[derive(Subcommand)]
enum DocCommand {
    /// Print the documentation of one thing as Markdown: a package (`core::http`), a type
    /// (`core::Vec`, or `Vec` when only one thing is called that), or a function, method,
    /// field or variant (`core::Vec::push`). The project, its dependencies and the core
    /// library are all looked in.
    Show {
        /// The name, as code outside its package writes it
        name: String,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum DocFormat {
    Html,
    Json,
    Markdown,
    /// The description the others are made from, with the system it was made on, for `--merge`
    #[value(hide = true)]
    Raw,
}

#[derive(Subcommand)]
enum DaemonCommand {
    /// Run the daemon in the foreground (normally started automatically)
    Start {
        #[arg(long)]
        root: Option<PathBuf>,
        #[arg(long, hide = true)]
        background: bool,
    },
    /// Stop the daemon of this compiler build
    Stop {
        /// Stop the daemons of every compiler build that serve the workspace
        #[arg(long)]
        all: bool,
    },
    /// Show the daemons that serve the workspace, one for each compiler build
    Status,
}

/// Fetch what the git dependencies of the project need before the daemon, which never
/// fetches, looks at them; and say what was fetched.
fn sync_dependencies(root: &Path, offline: bool, locked: bool, prompt: bool) -> Result<ebe_engine::deps::SyncReport, String> {
    let options = ebe_engine::deps::SyncOptions { offline, locked, update: None, prompt };
    let report = ebe_engine::deps::sync(root, &options)?;
    for fetched in &report.fetched {
        eprintln!("Fetched {fetched}");
    }
    Ok(report)
}

/// How to run each test the filters choose, by hand or under a debugger: the program, its
/// arguments, the directory and the environment, as the runner would.
fn print_test_commands(root: &Path, program: &Path, tests: &[runner::TestInfo], args: &TestArgs) {
    let chosen = |name: &str| {
        args.filters.is_empty()
            || args.filters.iter().any(|f| if args.exact { name == f } else { name.contains(f.as_str()) })
    };
    for (index, info) in tests.iter().enumerate().filter(|(_, t)| chosen(&t.name)) {
        let dir = info.location.rsplit_once('/').map_or(".", |(dir, _)| dir);
        let scratch = std::env::temp_dir().join(format!("ebe-test-{}-{index}", std::process::id()));
        let env = [
            ("EBE_TEST_DIR", dir.to_string()),
            ("EBE_TEST_TEMP", scratch.to_string_lossy().into_owned()),
            ("EBE_TEST_EVENTS", scratch.with_extension("events").to_string_lossy().into_owned()),
        ];
        if matches!(args.format, TestFormat::Json) {
            let env: serde_json::Map<String, serde_json::Value> = env.iter().map(|(k, v)| (k.to_string(), serde_json::json!(v))).collect();
            println!(
                "{}",
                serde_json::json!({
                    "type": "test",
                    "name": info.name,
                    "program": program,
                    "args": [index.to_string()],
                    "cwd": root,
                    "env": env,
                })
            );
        } else {
            let vars: Vec<String> = env.iter().map(|(k, v)| format!("{k}={v}")).collect();
            println!("{}: {} {} {index}", info.name, vars.join(" "), program.display());
        }
    }
}

/// The source on standard input, formatted, on standard output.
fn format_stdin() -> Result<ExitCode, String> {
    use std::io::Read;
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).map_err(|e| format!("cannot read standard input: {e}"))?;
    match format_text(&text) {
        Ok(formatted) => {
            print!("{formatted}");
            Ok(ExitCode::SUCCESS)
        }
        Err(e) => {
            eprintln!("<stdin>:{e}");
            Ok(ExitCode::FAILURE)
        }
    }
}

/// `text` formatted, or the first syntax error in it as `line: message`.
fn format_text(text: &str) -> Result<String, String> {
    let parse = ebe_syntax::parse(text);
    if let Some(error) = parse.errors.first() {
        let line = text[..usize::from(error.range.start()).min(text.len())].matches('\n').count() + 1;
        return Err(format!("{line}: error: {}", error.message));
    }
    Ok(ebe_fmt::format(&parse.syntax()))
}

/// Format files that belong to no project, in this process.
fn format_files(paths: &[PathBuf], check: bool) -> Result<ExitCode, String> {
    let mut failed = false;
    for path in paths {
        let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        match format_text(&text) {
            Ok(formatted) if formatted != text => {
                if check {
                    println!("would reformat {}", path.display());
                    failed = true;
                } else {
                    std::fs::write(path, formatted).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
                    println!("formatted {}", path.display());
                }
            }
            Ok(_) => {}
            Err(e) => {
                eprintln!("{}:{e}", path.display());
                failed = true;
            }
        }
    }
    Ok(if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}

fn workspace_root() -> Result<PathBuf, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    ebe_engine::find_root(&cwd).ok_or_else(|| {
        "no `ebe.toml` found in this directory or any parent; run `ebe new <name>` to create a project"
            .to_string()
    })
}

struct Style {
    color: bool,
}

impl Style {
    fn paint(&self, code: &str, text: &str) -> String {
        if self.color { format!("\x1b[{code}m{text}\x1b[0m") } else { text.to_string() }
    }
}

/// Print one diagnostic with the offending source line underlined, then the places it
/// refers to.
fn render(root: &Path, d: &WireDiagnostic, style: &Style) {
    let (label, code) = if d.error { ("error", "1;31") } else { ("warning", "1;33") };
    eprintln!("{}{}", style.paint(code, label), style.paint("1", &format!(": {}", d.message)));
    let text = std::fs::read_to_string(&d.path).unwrap_or_default();
    snippet(root, &d.path, &text, d.span, code, style);
    for (span, message) in &d.notes {
        eprintln!("{}{}", style.paint("1;36", "note"), style.paint("1", &format!(": {message}")));
        snippet(root, &d.path, &text, *span, "1;36", style);
    }
    eprintln!();
}

/// Print the line `span` starts on, with the spanned part underlined in the colour `code`.
fn snippet(root: &Path, path: &Path, text: &str, span: (u32, u32), code: &str, style: &Style) {
    let start = text.floor_char_boundary((span.0 as usize).min(text.len()));
    let end = text.ceil_char_boundary((span.1 as usize).clamp(start, text.len()));
    let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[start..].find('\n').map_or(text.len(), |i| start + i);
    let line_no = text[..start].matches('\n').count() + 1;
    let column = text[line_start..start].chars().count() + 1;
    let shown = path.strip_prefix(root).unwrap_or(path);
    let gutter = " ".repeat(line_no.to_string().len());
    let bar = style.paint("1;34", "|");
    eprintln!("{gutter}{} {}:{line_no}:{column}", style.paint("1;34", "-->"), shown.display());
    eprintln!("{gutter} {bar}");
    eprintln!("{} {bar} {}", style.paint("1;34", &line_no.to_string()), &text[line_start..line_end]);
    let width = text[start..end.min(line_end)].chars().count().max(1);
    eprintln!(
        "{gutter} {bar} {}{}",
        " ".repeat(column - 1),
        style.paint(code, &"^".repeat(width))
    );
}

/// Print a response's diagnostics; returns the number of errors.
fn report(root: &Path, response: &Response) -> usize {
    let style = Style { color: std::io::stderr().is_terminal() };
    let mut diagnostics: Vec<&WireDiagnostic> = response.diagnostics.iter().collect();
    diagnostics.sort_by_key(|d| (d.path.clone(), d.span));
    for d in &diagnostics {
        render(root, d, &style);
    }
    let mut errors = diagnostics.iter().filter(|d| d.error).count();
    if let Some(e) = &response.error {
        eprintln!("{}: {e}", style.paint("1;31", "error"));
        errors += 1;
    }
    let warnings = diagnostics.iter().filter(|d| !d.error).count();
    if errors > 0 {
        eprintln!(
            "{}: build failed with {errors} error{}{}",
            style.paint("1;31", "error"),
            if errors == 1 { "" } else { "s" },
            if warnings > 0 { format!(" and {warnings} warning{}", if warnings == 1 { "" } else { "s" }) } else { String::new() }
        );
    }
    errors
}

/// Line and column (from 1, the column in characters) of a byte offset.
fn line_column(text: &str, offset: u32) -> (usize, usize) {
    let at = text.floor_char_boundary((offset as usize).min(text.len()));
    let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    (text[..at].matches('\n').count() + 1, text[line_start..at].chars().count() + 1)
}

/// The diagnostics as JSON, one object on each line, then one with the totals; the number
/// of errors.
fn report_json(root: &Path, response: &Response, output: Option<&Path>) -> usize {
    let mut diagnostics: Vec<&WireDiagnostic> = response.diagnostics.iter().collect();
    diagnostics.sort_by_key(|d| (d.path.clone(), d.span));
    let place = |text: &str, span: (u32, u32)| {
        let (line, column) = line_column(text, span.0);
        let (end_line, end_column) = line_column(text, span.1);
        serde_json::json!({ "line": line, "column": column, "end_line": end_line, "end_column": end_column, "start": span.0, "end": span.1 })
    };
    for d in &diagnostics {
        let text = std::fs::read_to_string(&d.path).unwrap_or_default();
        let notes: Vec<serde_json::Value> = d
            .notes
            .iter()
            .map(|(span, message)| serde_json::json!({ "message": message, "span": place(&text, *span) }))
            .collect();
        let value = serde_json::json!({
            "type": "diagnostic",
            "severity": if d.error { "error" } else { "warning" },
            "code": d.code,
            "message": d.message,
            "file": d.path.strip_prefix(root).unwrap_or(&d.path).to_string_lossy().replace('\\', "/"),
            "span": place(&text, d.span),
            "notes": notes,
        });
        println!("{value}");
    }
    let mut errors = diagnostics.iter().filter(|d| d.error).count();
    if let Some(e) = &response.error {
        println!("{}", serde_json::json!({ "type": "error", "message": e }));
        errors += 1;
    }
    let warnings = diagnostics.iter().filter(|d| !d.error).count();
    let output = output.map(|o| o.to_string_lossy().into_owned());
    println!("{}", serde_json::json!({ "type": "result", "errors": errors, "warnings": warnings, "output": output }));
    errors
}

/// Print where a request spent its time: the daemon's stages, then the whole command as this
/// process saw it, which adds starting up and reaching the daemon.
fn report_timings(response: &Response, started: Instant) {
    let ms = |micros: u64| format!("{:>9.2} ms", micros as f64 / 1000.0);
    if let Some(timings) = &response.timings {
        for (name, micros) in timings.stages() {
            if micros > 0 {
                eprintln!("{name:>14} {}", ms(micros));
            }
        }
        eprintln!("{:>14} {}", "daemon total", ms(timings.total));
    }
    if let Some(counters) = &response.counters {
        eprintln!("stage counts: checked={} objects={} instances={}", counters.checked, counters.objects, counters.instances);
    }
    eprintln!("{:>14} {}", "command total", ms(started.elapsed().as_micros() as u64));
}

/// The program a build reported, which must be where builds put programs: this process is
/// about to run it.
fn built_executable(
    build_dir: &Path,
    output: Option<PathBuf>,
    what: &str,
) -> Result<PathBuf, String> {
    let output = output.ok_or_else(|| format!("the build produced no {what}"))?;
    if !output.starts_with(build_dir) {
        return Err(format!("the daemon reported an {what} outside this workspace: {}", output.display()));
    }
    Ok(output)
}

/// Replace this process with the program, so it owns the terminal and its exit status.
#[cfg(unix)]
fn run_program(program: &Path, args: &[String]) -> Result<ExitCode, String> {
    use std::os::unix::process::CommandExt;
    let error = std::process::Command::new(program).args(args).exec();
    Err(format!("cannot run {}: {error}", program.display()))
}

/// Windows cannot replace a process, so this one waits for the program and leaves with its
/// exit status. Ctrl-C goes to every process on the console; this one lets the program decide
/// what it means.
#[cfg(windows)]
fn run_program(program: &Path, args: &[String]) -> Result<ExitCode, String> {
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(handler: *const std::ffi::c_void, add: i32) -> i32;
    }
    let mut child = std::process::Command::new(program)
        .args(args)
        .spawn()
        .map_err(|error| format!("cannot run {}: {error}", program.display()))?;
    // SAFETY: a null handler with `add` set makes this process ignore Ctrl-C; nothing else.
    unsafe { SetConsoleCtrlHandler(std::ptr::null(), 1) };
    let status = child.wait().map_err(|error| format!("cannot run {}: {error}", program.display()))?;
    // Exit codes are 32 bits on Windows, more than `ExitCode` carries.
    std::process::exit(status.code().unwrap_or(1))
}

fn run() -> Result<ExitCode, String> {
    let started = Instant::now();
    let cli = Cli::parse();
    let (offline, locked) = (cli.offline, cli.locked);
    let interactive = std::io::stdin().is_terminal();
    let sync = |root: &Path| sync_dependencies(root, offline, locked, interactive).map(|_| ());
    match cli.command {
        Command::New { name, lib } => {
            pkg::new_project(&name, lib)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Init { lib, name } => {
            pkg::init(lib, name)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Add { source, name, branch, tag, rev, dir } => {
            let root = workspace_root()?;
            pkg::add(&root, pkg::AddArgs { source, name, branch, tag, rev, dir }, offline, interactive)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Update { names } => {
            let root = workspace_root()?;
            if locked {
                return Err("`ebe update` changes ebe.lock, which `--locked` keeps as it is".to_string());
            }
            pkg::update(&root, names, offline, interactive)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Tree => {
            let root = workspace_root()?;
            print!("{}", pkg::tree(&root)?);
            Ok(ExitCode::SUCCESS)
        }
        Command::Completions { shell } => {
            clap_complete::generate(shell, &mut Cli::command(), "ebe", &mut std::io::stdout());
            Ok(ExitCode::SUCCESS)
        }
        Command::DumpCst { file } => {
            let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            print!("{}", ebe_syntax::parse(&text).debug_tree());
            Ok(ExitCode::SUCCESS)
        }
        Command::Check { timings, format } => {
            let root = workspace_root()?;
            sync(&root)?;
            let response = client::request(&root, &Request::Check)?;
            if timings {
                report_timings(&response, started);
            }
            if matches!(format, MessageFormat::Json) {
                let errors = report_json(&root, &response, None);
                return Ok(if errors == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE });
            }
            let errors = report(&root, &response);
            if errors == 0 {
                println!("No errors found.");
            }
            Ok(if errors == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE })
        }
        Command::Build(build) => {
            let root = workspace_root()?;
            sync(&root)?;
            let timings = build.timings;
            let json = matches!(build.format, MessageFormat::Json);
            let in_process = build.select_target()?;
            let bins = build.bins(Bins::All);
            let options: BuildOptions = build.into();
            let response = if in_process {
                ebe_daemon::server::build_in_process(&root, options, Some(&bins))?
            } else {
                client::request(&root, &Request::Build { options, bins })?
            };
            if let Some(notes) = &response.info {
                eprintln!("{notes}");
            }
            if timings {
                report_timings(&response, started);
            }
            if json {
                let errors = report_json(&root, &response, response.output.as_deref());
                return Ok(if errors == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE });
            }
            if report(&root, &response) > 0 {
                return Ok(ExitCode::FAILURE);
            }
            for output in response.outputs.iter().map(|(_, o)| o).chain(&response.libraries) {
                println!("Built {}", output.strip_prefix(&root).unwrap_or(output).display());
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Bundle(build) => {
            let root = workspace_root()?;
            sync(&root)?;
            let timings = build.timings;
            let in_process = build.select_target()?;
            let bins = build.bins(Bins::All);
            // a bundle runs away from the project: its C packages are linked into it
            let options = BuildOptions { standalone: true, ..build.into() };
            let response = if in_process {
                ebe_daemon::server::build_in_process(&root, options, Some(&bins))?
            } else {
                client::request(&root, &Request::Build { options, bins })?
            };
            if let Some(notes) = &response.info {
                eprintln!("{notes}");
            }
            if timings {
                report_timings(&response, started);
            }
            if report(&root, &response) > 0 {
                return Ok(ExitCode::FAILURE);
            }
            let manifest = ebe_engine::read_manifest(&root)?;
            let target = ebe_engine::metadata::MetadataTarget::for_target(ebe_sema::target::current().is_wasm());
            let system = match target {
                ebe_engine::metadata::MetadataTarget::MacOs => "macos",
                ebe_engine::metadata::MetadataTarget::Linux => "linux",
                ebe_engine::metadata::MetadataTarget::Windows => "windows",
                ebe_engine::metadata::MetadataTarget::Emscripten => "web",
            };
            let into = root.join(".ebe").join("bundle").join(system).join(options.profile_name());
            let bundled = ebe_engine::bundle::bundle(&root, &manifest, &response.outputs, target, &into)?;
            for note in &bundled.notes {
                eprintln!("note: {note}");
            }
            let mut shown = std::collections::BTreeSet::new();
            for (_, made) in &bundled.made {
                if shown.insert(made.clone()) {
                    println!("Bundled {}", made.strip_prefix(&root).unwrap_or(made).display());
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Run { build, args } => {
            let root = workspace_root()?;
            sync(&root)?;
            let timings = build.timings;
            let in_process = build.select_target()?;
            let bins = build.bins(Bins::Default);
            let options: BuildOptions = build.into();
            let response = if in_process {
                ebe_daemon::server::build_in_process(&root, options, Some(&bins))?
            } else {
                client::request(&root, &Request::Build { options, bins })?
            };
            if let Some(notes) = &response.info {
                eprintln!("{notes}");
            }
            if timings {
                report_timings(&response, started);
            }
            if report(&root, &response) > 0 {
                return Ok(ExitCode::FAILURE);
            }
            let output = built_executable(&ebe_engine::build_dir(&root, options), response.output, "executable")?;
            if ebe_sema::target::current().is_wasm() {
                // a page for the browser: serve it, on the port given as `--port N`
                let port = match args.iter().position(|a| a == "--port") {
                    Some(i) => args.get(i + 1).and_then(|p| p.parse().ok()).ok_or("`--port` needs a number")?,
                    None => 8080,
                };
                let page = output.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                web::serve(output.parent().unwrap_or(&root), &page, port, !args.iter().any(|a| a == "--no-open"))?;
                return Ok(ExitCode::SUCCESS);
            }
            run_program(&output, &args)
        }
        Command::Watch { build, clear, args } => {
            let root = workspace_root()?;
            if build.target.as_deref().is_some_and(|t| t != "host") {
                return Err("`ebe watch` runs the program on this machine; it takes no `--target`".to_string());
            }
            if build.hot && !cfg!(unix) {
                return Err("`ebe watch --hot` patches programs on macOS and Linux; leave out `--hot` here".to_string());
            }
            sync(&root)?;
            let (timings, json) = (build.timings, matches!(build.format, MessageFormat::Json));
            let bins = build.bins(Bins::Default);
            watch::watch(watch::Options { root, build: build.into(), bins, args, clear, timings, json })
        }
        Command::Test(test) => {
            let root = workspace_root()?;
            if !test.core {
                sync(&root)?;
            }
            let options = test.build_options();
            // where the tests are built and run from: a copy of the project for doc tests
            let mut run_root = root.clone();
            let (response, build_dir) = if test.core {
                let response = ebe_daemon::server::build_core_tests_in_process(&root, options)?;
                (response, ebe_engine::core_test_build_dir(&root, options))
            } else if test.doc {
                let examples = doctest::examples(&root);
                let (dir, mapping) = doctest::prepare(&root, &examples)?;
                let mut response = ebe_daemon::server::build_tests_in_process(&dir, options)?;
                response.diagnostics = std::mem::take(&mut response.diagnostics)
                    .into_iter()
                    .filter_map(|d| doctest::map_back(&root, &dir, &mapping, d))
                    .collect();
                // only the examples run, not a test a copied file holds; it keeps its place,
                // which is how the test program knows each test
                let panicking: Vec<String> =
                    examples.iter().filter(|e| e.should_panic && !e.ignore).map(doctest::test_function).collect();
                for t in &mut response.tests {
                    let function = t.name.rsplit("::").next().unwrap_or_default().to_string();
                    if !function.starts_with("doc_") {
                        t.ignore = Some("not a doc test".to_string());
                    } else if panicking.contains(&function) {
                        // any panic will do
                        t.panics = Some(String::new());
                    }
                }
                run_root = dir.clone();
                (response, ebe_engine::test_build_dir(&dir, options))
            } else {
                (client::request(&root, &Request::Test { options })?, ebe_engine::test_build_dir(&root, options))
            };
            if let Some(notes) = &response.info {
                eprintln!("{notes}");
            }
            if report(&root, &response) > 0 {
                return Ok(ExitCode::FAILURE);
            }
            let output = built_executable(&build_dir, response.output, "test executable")?;
            let run = test.run_options();
            if test.no_run {
                print_test_commands(&run_root, &output, &response.tests, &test);
                return Ok(ExitCode::SUCCESS);
            }
            if test.list {
                print!("{}", runner::list(&response.tests, &run, matches!(test.format, TestFormat::Json)));
                return Ok(ExitCode::SUCCESS);
            }
            let stdout = std::io::stdout();
            let summary = match test.format {
                TestFormat::Pretty => {
                    let mut reporter = runner::Pretty::new(stdout.lock(), stdout.is_terminal(), test.show_output);
                    runner::run(&run_root, &output, &response.tests, &run, &mut reporter)
                }
                TestFormat::Json => {
                    let mut reporter = runner::JsonLines::new(stdout.lock());
                    runner::run(&run_root, &output, &response.tests, &run, &mut reporter)
                }
            };
            Ok(if summary.success() { ExitCode::SUCCESS } else { ExitCode::FAILURE })
        }
        Command::Fmt { check, stdin, paths } => {
            if stdin || paths.iter().any(|p| p.as_os_str() == "-") {
                return format_stdin();
            }
            // files outside any project are formatted here, without a daemon
            let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
            if ebe_engine::find_root(&cwd).is_none() && !paths.is_empty() {
                return format_files(&paths, check);
            }
            let root = workspace_root()?;
            let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
            let paths = paths.into_iter().map(|p| if p.is_absolute() { p } else { cwd.join(p) }).collect();
            let response = client::request(&root, &Request::Fmt { paths, check })?;
            let errors = report(&root, &response);
            for path in &response.changed {
                let shown = path.strip_prefix(&root).unwrap_or(path).display();
                if check {
                    println!("would reformat {shown}");
                } else {
                    println!("formatted {shown}");
                }
            }
            let failed = errors > 0 || (check && !response.changed.is_empty());
            Ok(if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS })
        }
        Command::Doc { action, serve, port, open, core, deps, libraries, formats, out, deny_warnings, merge } => {
            let mut formats: Vec<doc::Format> = formats
                .iter()
                .map(|f| match f {
                    DocFormat::Html => doc::Format::Html,
                    DocFormat::Json => doc::Format::Json,
                    DocFormat::Markdown => doc::Format::Markdown,
                    DocFormat::Raw => doc::Format::Raw,
                })
                .collect();
            formats.dedup();
            if formats.is_empty() {
                formats.push(doc::Format::Html);
            }
            if let (false, Some(out)) = (merge.is_empty(), &out) {
                let written = doc::merge_formats(&merge, &formats, out)?;
                for (_, dir) in &written.dirs {
                    println!("Generated {}", dir.display());
                }
                if deny_warnings && written.warnings > 0 {
                    eprintln!("error: {} link(s) in doc comments name nothing that is documented", written.warnings);
                    return Ok(ExitCode::FAILURE);
                }
                return Ok(ExitCode::SUCCESS);
            }
            let root = workspace_root()?;
            sync(&root)?;
            if let Some(DocCommand::Show { name }) = action {
                return match doc::show(&root, &name) {
                    Ok(text) => {
                        print!("{text}");
                        Ok(ExitCode::SUCCESS)
                    }
                    Err(message) => {
                        eprintln!("error: {message}");
                        Ok(ExitCode::FAILURE)
                    }
                };
            }
            let scope = match (core, deps, libraries) {
                (_, _, true) => ebe_engine::DocScope::Libraries,
                (true, true, _) => ebe_engine::DocScope::All,
                (true, false, _) => ebe_engine::DocScope::Core,
                (false, true, _) => ebe_engine::DocScope::WithDependencies,
                (false, false, _) => ebe_engine::DocScope::Project,
            };
            if serve {
                if formats != [doc::Format::Html] {
                    return Err("`--serve` serves HTML pages only".to_string());
                }
                doc::serve(&root, port, open, scope)?;
                return Ok(ExitCode::SUCCESS);
            }
            let written = doc::generate_formats(&root, scope, &formats, out.as_deref())?;
            for (format, dir) in &written.dirs {
                let shown = dir.strip_prefix(&root).unwrap_or(dir);
                match format {
                    doc::Format::Html => println!("Generated {}", shown.join("index.html").display()),
                    _ => println!("Generated {}", shown.display()),
                }
            }
            if open && let Some((_, dir)) = written.dirs.iter().find(|(f, _)| *f == doc::Format::Html) {
                doc::open(&dir.join("index.html").to_string_lossy());
            }
            if deny_warnings && written.warnings > 0 {
                eprintln!("error: {} link(s) in doc comments name nothing that is documented", written.warnings);
                return Ok(ExitCode::FAILURE);
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Fetch => {
            let root = workspace_root()?;
            let report = sync_dependencies(&root, offline, locked, interactive)?;
            if !report.any {
                println!("The project has no git dependencies.");
            } else if report.fetched.is_empty() {
                println!("Every git dependency is fetched.");
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Clean => {
            let root = workspace_root()?;
            if client::clean(&root)? {
                println!("Removed .ebe");
            } else {
                println!("Nothing to remove.");
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Lsp => {
            let root = workspace_root()?;
            // an editor shows what is not fetched as an error in ebe.toml; nobody is there to
            // answer git, and a failure here must not keep the editor from starting
            if let Err(e) = sync_dependencies(&root, offline, locked, false) {
                eprintln!("ebe: {e}");
            }
            client::lsp_bridge(&root)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Daemon { command } => match command {
            DaemonCommand::Start { root, background } => {
                let root = match root {
                    Some(r) => r,
                    None => workspace_root()?,
                };
                if background {
                    ebe_daemon::server::run_background(&root)?;
                } else {
                    ebe_daemon::server::run(&root)?;
                }
                Ok(ExitCode::SUCCESS)
            }
            DaemonCommand::Stop { all } => {
                let root = workspace_root()?;
                let stopped = if all { client::stop_all(&root)? } else { client::stop(&root)? };
                if stopped {
                    println!("Daemon stopped.");
                } else if all {
                    println!("No daemon is running for this workspace.");
                } else {
                    println!("No daemon of this compiler build is running for this workspace.");
                }
                Ok(ExitCode::SUCCESS)
            }
            DaemonCommand::Status => {
                let root = workspace_root()?;
                let daemons = client::statuses(&root);
                if daemons.is_empty() {
                    println!("No daemon is running for this workspace.");
                }
                for (_, own, info) in daemons {
                    let mark = if own { "" } else { " (another compiler build)" };
                    println!("{info}{mark}");
                }
                Ok(ExitCode::SUCCESS)
            }
        },
    }
}

fn main() -> ExitCode {
    ebe_engine::ice::install_hook();
    match run() {
        Ok(code) => code,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}
