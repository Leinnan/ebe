//! The `ebe` command line.
//!
//! Compiler commands use a workspace daemon for their target and features. `ebe lsp` forwards
//! the editor's language-server traffic to the selected configuration's daemon.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use clap::{Args, CommandFactory, Parser, Subcommand, ValueEnum};
use ebe_daemon::client;
use ebe_daemon::configuration::{self, Configuration};
use ebe_daemon::proto::{Request, Response, WireDiagnostic};
use ebe_engine::{Backend, Bins, BuildOptions, Progress, runner};

mod device;
mod doc;
mod doctest;
mod doctor;
mod inspect;
mod openapi;
mod pkg;
mod progress;
mod templates;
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
    /// Use only Git sources already cached by Ebe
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
        /// The project name and the directory to create
        name: String,
        #[command(flatten)]
        template: templates::TemplateArgs,
    },
    /// Make the current directory a project
    Init {
        #[command(flatten)]
        template: templates::TemplateArgs,
        /// The package's name; the directory's when not given
        #[arg(long)]
        name: Option<String>,
    },
    /// Declare a dependency on the package in a directory or a git repository, and fetch it
    Add {
        /// A directory, the address of a git repository, or a vendor package's name with `--vendor`
        source: String,
        /// The expected package name, inferred from its manifest when omitted
        #[arg(long)]
        name: Option<String>,
        /// A branch of the repository
        #[arg(long, conflicts_with_all = ["tag", "rev"])]
        branch: Option<String>,
        /// A tag of the repository
        #[arg(long, conflicts_with = "rev")]
        tag: Option<String>,
        /// A full or abbreviated commit ID
        #[arg(long)]
        rev: Option<String>,
        /// The directory inside the repository that holds the package
        #[arg(long)]
        dir: Option<String>,
        /// Take the package named SOURCE from those that come with the compiler
        #[arg(long, conflicts_with_all = ["branch", "tag", "rev", "dir"])]
        vendor: bool,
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
        /// Check the code another machine gets, as `ebe build --target` would build it:
        /// `wasm32-emscripten`, `ios`, `ios-sim` or `android`. Nothing of that machine's
        /// tools is needed.
        #[arg(long)]
        target: Option<String>,
        /// Check the core library and its tests instead of the project
        #[arg(long, hide = true)]
        core: bool,
        /// Exit with status 1 when a warning remains after `#[allow]` and `[lints]` of
        /// ebe.toml. The warnings are still reported as warnings
        #[arg(long)]
        deny_warnings: bool,
    },
    /// Compile and link the project
    Build {
        #[command(flatten)]
        build: BuildArgs,
        /// Exit with status 1 when a warning remains after `#[allow]` and `[lints]` of
        /// ebe.toml. The programs are built all the same
        #[arg(long)]
        deny_warnings: bool,
    },
    /// Build, then lay the programs out as the system installs them, with the icon and
    /// metadata of `[metadata]`: an application on macOS, a tree with desktop entries and an
    /// AppDir (or AppImage) on Linux, a directory and its zip on Windows, an app for
    /// `--target ios` (signed for a device) and `ios-sim`, a package for `--target android`;
    /// in `.ebe/bundle/`
    Bundle {
        #[command(flatten)]
        build: BuildArgs,
        /// With `--target ios` or `android`: write an Xcode or a Gradle project around the
        /// programs instead, in `ios/` or `android/` of the project or in the directory
        /// given; its build runs `ebe` for the program and adds what the store asks for
        #[arg(long, value_name = "DIR", num_args = 0..=1)]
        export_project: Option<Option<PathBuf>>,
        /// What an exported project's build asks for: only the program and its resources,
        /// laid out in this directory
        #[arg(long, value_name = "DIR", hide = true, conflicts_with = "export_project")]
        project_parts: Option<PathBuf>,
    },
    /// Build and run the project
    Run {
        #[command(flatten)]
        build: BuildArgs,
        /// With `--target`, the device to run on, by its name or identifier: a simulator,
        /// an iPhone, or an Android device's serial. Without it the one that is running
        /// or connected is used
        #[arg(long, value_name = "NAME")]
        device: Option<String>,
        /// Record a runtime call trace to `.ebe/traces/<program>.ebetrace` for `ebe inspect`
        #[arg(long)]
        trace: bool,
        #[command(flatten)]
        trace_options: TraceOptions,
        #[command(flatten)]
        memory: ProgramMemory,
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
        #[command(flatten)]
        memory: ProgramMemory,
        /// Arguments passed to the program
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Build the project and run its `#[test]` functions
    Test(TestArgs),
    /// Format source files (all files in `src/` and `examples/` when none are given; `-` reads
    /// standard input and writes standard output)
    Fmt {
        /// Only report files that would change; exit with 1 if there are any
        #[arg(long)]
        check: bool,
        /// Read the source from standard input and write it formatted to standard output
        /// (with `--check`, write nothing but `would reformat <stdin>` and exit with 1 when
        /// it is not formatted)
        #[arg(long)]
        stdin: bool,
        paths: Vec<PathBuf>,
    },
    /// Emit, diff, or validate OpenAPI 3.1 specifications
    Openapi {
        #[command(subcommand)]
        action: openapi::OpenApiCommand,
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
    /// Inspect code architecture, call graphs, semantic diffs, MIR flows, dataflow slices, and runtime traces
    Inspect(inspect::InspectArgs),
    /// Fetch the git dependencies that are not fetched yet, as `ebe.lock` pins them
    Fetch,
    /// Remove everything the compiler generated for this project (`.ebe/`)
    Clean,
    /// The machine-wide cache that every project shares (`$EBE_CACHE_DIR`, else
    /// `$EBE_HOME/cache`): C and Rust archives, the front end's results and object code
    Cache {
        #[command(subcommand)]
        command: CacheCommand,
    },
    /// Check which tools builds use are installed (C compiler, linker, pkg-config, git,
    /// cargo, Emscripten, ...) and say what is missing for which kind of project
    Doctor {
        /// How to report: a line per check, or one JSON object
        #[arg(long, value_enum, default_value = "pretty")]
        format: MessageFormat,
        /// Check also what building and running for this target takes: `ios`, `ios-sim`
        /// or `android`
        #[arg(long, value_name = "TARGET")]
        target: Option<String>,
    },
    /// Language server over stdio (started by editors)
    #[command(args_conflicts_with_subcommands = true)]
    Lsp {
        #[command(flatten)]
        pin: LspPin,
        #[command(subcommand)]
        command: Option<LspCommand>,
    },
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

#[derive(Clone, Copy, ValueEnum)]
enum CliTargetCpu {
    Generic,
    Native,
}

#[derive(Args)]
struct BuildArgs {
    /// Select the release build profile: `--profile release`
    #[arg(long)]
    release: bool,
    /// Build with this profile: `dev` (the default), `release`, or one `[profile.<name>]` of
    /// ebe.toml declares
    #[arg(long, value_name = "NAME", conflicts_with = "release")]
    profile: Option<String>,
    /// Select the code generation backend
    #[arg(long, value_enum, default_value = "cranelift")]
    backend: CliBackend,
    /// Print how long each stage of the compiler took
    #[arg(long)]
    timings: bool,
    /// Build for another machine, with the LLVM backend: `wasm32-emscripten` makes a page for
    /// the browser (with the Emscripten SDK), `ios` and `ios-sim` build for an iPhone and for
    /// the simulator (with Xcode), `android` for an Android phone (with the Android NDK)
    #[arg(long)]
    target: Option<String>,
    /// How to show the diagnostics: for people, or as a JSON object on each line
    #[arg(long, value_enum, default_value = "pretty", alias = "message-format")]
    format: MessageFormat,
    /// Only the program of this name, of those `[bin]` in ebe.toml declares
    #[arg(long)]
    bin: Option<String>,
    /// Only the package's example of this name: `examples/<name>.ebe` or `examples/<name>/`
    #[arg(long, value_name = "NAME", conflicts_with = "bin")]
    example: Option<String>,
    /// Every example of the package, instead of its programs
    #[arg(long, conflicts_with_all = ["bin", "example"])]
    examples: bool,
    /// Make a hot build, whose functions a patch can replace while it runs: with `watch`,
    /// edits inside functions go into the running program without restarting it
    #[arg(long)]
    hot: bool,
    /// Turn on these features of `[features]` in ebe.toml: `name`, or `dependency/name` for a
    /// dependency's; separated by commas or spaces
    #[arg(long, value_name = "FEATURES")]
    features: Vec<String>,
    /// Leave the project's `default` features off
    #[arg(long)]
    no_default_features: bool,
    /// Target CPU tuning for the LLVM backend (`--backend llvm`): `generic` (portable
    /// baseline) or `native` (this machine's CPU and instruction set extensions); over the
    /// profile's `cpu`
    #[arg(long, value_enum)]
    target_cpu: Option<CliTargetCpu>,
    /// Whole-program LLVM link-time optimisation across all modules of the program, for the
    /// LLVM backend (`--backend llvm`)
    #[arg(long)]
    lto: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum MessageFormat {
    /// Each diagnostic with the line it is about, underlined
    Pretty,
    /// A JSON object for each diagnostic, then one with the totals
    Json,
}

impl BuildArgs {
    /// The programs to build: the one `--bin` or `--example` names, the examples with
    /// `--examples`, or else `otherwise`.
    fn bins(&self, otherwise: Bins) -> Bins {
        if self.examples {
            return Bins::Examples;
        }
        if let Some(example) = &self.example {
            return Bins::Example(example.clone());
        }
        self.bin.clone().map_or(otherwise, Bins::Named)
    }

    /// Where the program runs: an example of a directory in its directory, so that its
    /// `assets/` are found as it names them; anything else where `ebe` was started.
    fn run_directory(&self, root: &Path) -> Option<PathBuf> {
        let name = self.example.as_deref()?;
        let manifest = ebe_engine::read_manifest(root).ok();
        let package = manifest
            .as_ref()
            .and_then(|m| m.example.get(name))
            .map(|e| e.package_path())
            .filter(|p| !p.is_empty());
        let dir = package.as_deref().map_or(name, |p| p.split('/').next().unwrap_or(p));
        Some(root.join("examples").join(dir)).filter(|d| d.is_dir())
    }

    fn configuration(&self, root: &Path) -> Result<Configuration, String> {
        let config =
            Configuration::parse(self.target.as_deref(), &self.features, self.no_default_features)?
                .for_project(root, self.example.as_deref());
        config.check_features(root)?;
        config.apply()?;
        config.apply_minimum(root)?;
        Ok(config)
    }
}

/// `--lto` and `--target-cpu` are for the LLVM backend: with Cranelift they did nothing,
/// and the build said nothing of it. (A profile's `lto` and `cpu` are for its LLVM builds,
/// and say nothing against a Cranelift build of it.)
fn llvm_only(backend: Backend, lto: bool, target_cpu: bool) -> Result<(), String> {
    let flag = match (backend, lto, target_cpu) {
        (Backend::Llvm, ..) | (_, false, false) => return Ok(()),
        (_, true, _) => "--lto",
        (_, false, true) => "--target-cpu",
    };
    Err(format!(
        "`{flag}` is for the LLVM backend, and this build is made with Cranelift: add `--backend llvm`"
    ))
}

impl BuildArgs {
    /// The options of the build these arguments ask for, of the project at `root`.
    fn options(&self, root: &Path) -> Result<BuildOptions, String> {
        let other_target = self
            .target
            .as_deref()
            .and_then(ebe_sema::target::Target::parse)
            .is_some_and(|t| !t.is_host());
        let (profile, custom_profile) =
            ebe_engine::profile::select(root, self.profile.as_deref(), self.release)?;
        let backend = match self.backend {
            // only LLVM generates code for another machine
            _ if other_target => Backend::Llvm,
            CliBackend::Cranelift => Backend::Cranelift,
            CliBackend::Llvm => Backend::Llvm,
        };
        llvm_only(backend, self.lto, self.target_cpu.is_some())?;
        Ok(BuildOptions {
            backend,
            profile,
            custom_profile,
            instrument: ebe_engine::Instrument::None,
            hot: self.hot,
            standalone: false,
            cpu: match self.target_cpu {
                Some(CliTargetCpu::Native) => ebe_engine::TargetCpu::Native,
                Some(CliTargetCpu::Generic) | None => ebe_engine::TargetCpu::Generic,
            },
            cpu_given: self.target_cpu.is_some(),
            lto: if self.lto { ebe_engine::Lto::Full } else { ebe_engine::Lto::None },
        })
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum TestFormat {
    /// A line per test, then the output of those that failed
    Pretty,
    /// JSON lines, one object per event, for editors and other tools
    Json,
}

#[derive(Clone, Copy, ValueEnum)]
enum CliLeaks {
    /// A leak fails: the test, or the program with status 1
    Fail,
    /// As `fail`, and possible leaks are listed: blocks that only a stack or a register refers to
    Strict,
    /// The report of what was leaked is written, and nothing fails
    Warn,
    /// Leaks are not looked for
    Off,
}

impl CliLeaks {
    /// What `EBE_LEAKS` tells a program that `ebe run` or `ebe watch` starts.
    fn variable(self) -> &'static str {
        match self {
            CliLeaks::Fail => "fail",
            CliLeaks::Strict => "strict",
            CliLeaks::Warn => "warn",
            CliLeaks::Off => "off",
        }
    }
}

/// `--leaks` and `--heap` of a program that `ebe` starts.
#[derive(Args, Clone, Copy)]
struct ProgramMemory {
    /// What memory the program leaves allocated, with nothing referring to it, comes to: `warn`
    /// (the default) reports it, `fail` also ends the program with status 1, `strict` also lists
    /// possible leaks, and `off` does not look. Sets `EBE_LEAKS` for the program
    #[arg(long, value_enum)]
    leaks: Option<CliLeaks>,
    /// When the program ends, report the memory still in use by the lines that allocated it,
    /// and the most that was in use at one time. Sets `EBE_HEAP` for the program.
    /// `EBE_HEAP_EVERY=<seconds>` also reports while the program runs
    #[arg(long)]
    heap: bool,
}

impl ProgramMemory {
    /// The variables to start the program with: none for a flag that was left out, so that
    /// `EBE_LEAKS` and `EBE_HEAP` of this environment hold.
    fn env(self) -> Vec<(String, String)> {
        let leaks = self.leaks.map(|leaks| ("EBE_LEAKS".to_string(), leaks.variable().to_string()));
        let heap = self.heap.then(|| ("EBE_HEAP".to_string(), "on".to_string()));
        leaks.into_iter().chain(heap).collect()
    }

    /// The first of the flags that was given.
    fn flag(self) -> Option<&'static str> {
        self.leaks.map(|_| "--leaks").or(self.heap.then_some("--heap"))
    }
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
    /// Run only the examples in the project's doc comments, which run after its tests
    /// otherwise (with `--core`, those of the core library)
    #[arg(long)]
    doc: bool,
    /// Count which lines of the project's own code the tests run: a table of each file, and
    /// `.ebe/coverage/lcov.info`
    #[arg(long, conflicts_with_all = ["core", "doc"])]
    coverage: bool,
    /// Record a runtime call trace of the tests to `.ebe/traces/tests.ebetrace`
    #[arg(long, conflicts_with_all = ["core", "doc", "coverage"])]
    trace: bool,
    #[command(flatten)]
    trace_options: TraceOptions,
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
    /// What a passing test that leaves memory allocated, with nothing referring to it, comes
    /// to (development builds on macOS and Linux)
    #[arg(long, value_enum, default_value = "fail")]
    leaks: CliLeaks,
    /// Select the release build profile: `--profile release`
    #[arg(long)]
    release: bool,
    /// Build the tests with this profile: `dev` (the default), `release`, or one
    /// `[profile.<name>]` of ebe.toml declares
    #[arg(long, value_name = "NAME", conflicts_with = "release")]
    profile: Option<String>,
    /// Select the code generation backend
    #[arg(long, value_enum, default_value = "cranelift")]
    backend: CliBackend,
    /// Run the tests of the core library instead of the project's (for work on the compiler)
    #[arg(long)]
    core: bool,
    /// Build the tests for another machine and run them there: `ios-sim` runs them in the
    /// iOS simulator (with the LLVM backend and Xcode)
    #[arg(long)]
    target: Option<String>,
    /// Turn on these features of `[features]` in ebe.toml: `name`, or `dependency/name` for a
    /// dependency's; separated by commas or spaces
    #[arg(long, value_name = "FEATURES")]
    features: Vec<String>,
    /// Leave the project's `default` features off
    #[arg(long)]
    no_default_features: bool,
    /// Target CPU tuning for the LLVM backend (`--backend llvm`): `generic` (portable
    /// baseline) or `native` (this machine's CPU and instruction set extensions); over the
    /// profile's `cpu`
    #[arg(long, value_enum)]
    target_cpu: Option<CliTargetCpu>,
    /// Whole-program LLVM link-time optimisation across all modules of the program, for the
    /// LLVM backend (`--backend llvm`)
    #[arg(long)]
    lto: bool,
    /// Exit with status 1 when building the tests left a warning, after `#[allow]` and
    /// `[lints]` of ebe.toml. The tests run all the same
    #[arg(long)]
    deny_warnings: bool,
}

impl TestArgs {
    fn build_options(&self, root: &Path) -> Result<BuildOptions, String> {
        let (profile, custom_profile) =
            ebe_engine::profile::select(root, self.profile.as_deref(), self.release)?;
        let backend = match self.backend {
            // only LLVM generates code for another machine
            _ if !ebe_sema::target::current().is_host() => Backend::Llvm,
            CliBackend::Cranelift => Backend::Cranelift,
            CliBackend::Llvm => Backend::Llvm,
        };
        llvm_only(backend, self.lto, self.target_cpu.is_some())?;
        Ok(BuildOptions {
            backend,
            profile,
            custom_profile,
            instrument: if self.coverage {
                ebe_engine::Instrument::Coverage
            } else if self.trace {
                ebe_engine::Instrument::Trace
            } else {
                ebe_engine::Instrument::None
            },
            hot: false,
            standalone: false,
            cpu: match self.target_cpu {
                Some(CliTargetCpu::Native) => ebe_engine::TargetCpu::Native,
                Some(CliTargetCpu::Generic) | None => ebe_engine::TargetCpu::Generic,
            },
            cpu_given: self.target_cpu.is_some(),
            lto: if self.lto { ebe_engine::Lto::Full } else { ebe_engine::Lto::None },
        })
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
            leaks: match self.leaks {
                CliLeaks::Fail => runner::Leaks::Fail,
                CliLeaks::Strict => runner::Leaks::Strict,
                CliLeaks::Warn => runner::Leaks::Warn,
                CliLeaks::Off => runner::Leaks::Off,
            },
            launcher: None,
            coverage: None,
            trace: None,
            trace_env: Vec::new(),
        }
    }

    /// Whether the package's examples are built after its tests, and those that say what
    /// they print run: a plain run of a package that has examples.
    fn runs_examples_too(&self, root: &Path) -> bool {
        let examples = root.join(ebe_sema::scope::EXAMPLES);
        if self.doc
            || self.core
            || self.coverage
            || self.trace
            || self.no_run
            || self.ignored
            || self.list
            || !examples.is_dir()
        {
            return false;
        }
        if self.filters.is_empty() {
            return true;
        }
        // their names, `examples::<name>`, as the filters see them
        let mut names: Vec<String> = std::fs::read_dir(&examples)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter_map(|path| path.file_stem().map(|n| n.to_string_lossy().into_owned()))
            .collect();
        names.extend(
            ebe_engine::read_manifest(root)
                .map(|m| m.example.into_keys().collect::<Vec<_>>())
                .unwrap_or_default(),
        );
        names.iter().map(|n| format!("examples::{n}")).any(|name| {
            self.filters
                .iter()
                .any(|f| if self.exact { name == *f } else { name.contains(f.as_str()) })
        })
    }

    /// Whether the examples of the project's doc comments run after its tests: a plain run of
    /// the project's tests, when it has examples to build and the filters can pick one.
    fn runs_doc_examples_too(&self, root: &Path) -> bool {
        if self.doc || self.core || self.coverage || self.trace || self.no_run || self.ignored {
            return false;
        }
        doctest::examples(root).iter().filter(|e| !e.ignore).any(|e| {
            let function = doctest::test_function(e);
            self.filters.is_empty()
                || self.filters.iter().any(|f| {
                    if self.exact {
                        f.rsplit("::").next() == Some(function.as_str())
                    } else {
                        function.contains(f.as_str())
                    }
                })
        })
    }
}

/// Build every example of the package, and run those whose main file ends in an `// Output:`
/// comment, comparing what they print with it. `false` when one did not build or failed.
fn run_examples(
    root: &Path,
    test: &TestArgs,
    options: BuildOptions,
    config: &Configuration,
) -> Result<bool, String> {
    let response = request_configured_shown(
        root,
        config,
        &Request::Build { options, bins: Bins::Examples, trace_exclude: Vec::new() },
    )?;
    if report(root, &response) > 0 {
        return Ok(false);
    }
    let mut programs = Vec::new();
    for (name, program) in &response.outputs {
        let Some(example) = name.strip_prefix("examples/") else { continue };
        let main = response
            .example_mains
            .get(name)
            .ok_or_else(|| format!("no entry source reported for example `{example}`"))?;
        let text = std::fs::read_to_string(root.join(main))
            .map_err(|error| format!("cannot read example entry source `{main}`: {error}"))?;
        let dir = match main.strip_prefix("examples/").and_then(|path| path.split_once('/')) {
            Some((top, _)) => root.join("examples").join(top),
            None => root.to_path_buf(),
        };
        if let (_, Some(expected)) = ebe_doc_model::examples::split_output(&text) {
            programs.push(runner::ProgramRun {
                name: format!("examples::{example}"),
                program: program.clone(),
                dir,
                expected_output: expected,
            });
        }
    }
    if programs.is_empty() {
        return Ok(true);
    }
    let run = test.run_options();
    let stdout = std::io::stdout();
    let summary = match test.format {
        TestFormat::Pretty => {
            println!("\nThe examples:");
            let mut reporter =
                runner::Pretty::new(stdout.lock(), stdout.is_terminal(), test.show_output);
            runner::run_programs(&programs, &run, &mut reporter)
        }
        TestFormat::Json => {
            let mut reporter = runner::JsonLines::new(stdout.lock());
            runner::run_programs(&programs, &run, &mut reporter)
        }
    };
    Ok(summary.success())
}

/// How a recording made with `--trace` is limited.
#[derive(Args, Clone, Default)]
struct TraceOptions {
    /// With `--trace`: stop recording when the trace reaches this size, such as `500M` or `2G`
    /// (`0` for no limit)
    #[arg(long, value_name = "SIZE", default_value = "1G", requires = "trace", value_parser = parse_size)]
    trace_limit: u64,
    /// With `--trace`: start the recording paused, for the program to resume with
    /// `core::trace_resume()`
    #[arg(long, requires = "trace")]
    trace_paused: bool,
    /// With `--trace`: leave functions out of the trace, by `package::function` or `function`,
    /// where `*` matches anything (repeatable)
    #[arg(long, value_name = "PATTERN", requires = "trace")]
    trace_exclude: Vec<String>,
}

impl TraceOptions {
    /// What the recorder is told besides the file.
    fn env(&self) -> Vec<(String, String)> {
        let mut env = vec![("EBE_TRACE_MAX_BYTES".to_string(), self.trace_limit.to_string())];
        if self.trace_paused {
            env.push(("EBE_TRACE_PAUSED".into(), "1".into()));
        }
        env
    }
}

/// A size in bytes: a number with an optional `K`, `M` or `G` (powers of 1024).
fn parse_size(text: &str) -> Result<u64, String> {
    let t = text.trim();
    let (digits, scale) = match t.char_indices().find(|(_, c)| !c.is_ascii_digit() && *c != '.') {
        None => (t, 1u64),
        Some((at, _)) => {
            let unit = t[at..].trim().to_ascii_uppercase();
            let scale = match unit.trim_end_matches("IB").trim_end_matches('B') {
                "" => 1,
                "K" => 1 << 10,
                "M" => 1 << 20,
                "G" => 1 << 30,
                _ => {
                    return Err(format!(
                        "`{text}` is not a size: use bytes, or a number with K, M or G"
                    ));
                }
            };
            (&t[..at], scale)
        }
    };
    let value: f64 = digits
        .parse()
        .map_err(|_| format!("`{text}` is not a size: use bytes, or a number with K, M or G"))?;
    Ok((value * scale as f64) as u64)
}

fn human_bytes(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 30 => format!("{:.1} GiB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{:.1} MiB", b as f64 / (1u64 << 20) as f64),
        b if b >= 1 << 10 => format!("{:.1} KiB", b as f64 / 1024.0),
        b => format!("{b} B"),
    }
}

fn human_duration(ns: u64) -> String {
    match ns {
        n if n >= 10_000_000_000 => format!("{:.0} s", n as f64 / 1e9),
        n if n >= 1_000_000_000 => format!("{:.1} s", n as f64 / 1e9),
        n if n >= 1_000_000 => format!("{:.0} ms", n as f64 / 1e6),
        n => format!("{:.2} ms", n as f64 / 1e6),
    }
}

/// What `--trace` recorded, in a line or two after the program ends: how much, whether it
/// stopped at its limit or did not finish, and which functions to leave out when a few make
/// most of the calls.
fn trace_summary(root: &Path, trace_file: &Path, options: &TraceOptions) -> String {
    let shown = trace_file
        .strip_prefix(root)
        .unwrap_or(trace_file)
        .display()
        .to_string()
        .replace('\\', "/");
    let Ok(rec) = ebe_engine::trace::format::scan(trace_file) else {
        return format!("wrote trace {shown}");
    };
    let kept: u64 = rec.ends.iter().map(|e| e.kept).sum();
    let mut line = format!("wrote trace {shown} ({}", human_bytes(rec.bytes));
    if !rec.ends.is_empty() {
        line.push_str(&format!(", {kept} events in {}", human_duration(rec.duration_ns)));
    }
    line.push(')');
    if rec.ends.iter().any(|e| e.capped) {
        line.push_str(&format!("\n  the recording stopped at the {} limit after {}; raise it with `--trace-limit`, or leave functions out with `--trace-exclude`", human_bytes(options.trace_limit), human_duration(rec.duration_ns)));
    }
    if rec.truncated || rec.ends.len() < rec.segments {
        line.push_str("\n  the recording did not finish: the program was stopped before it wrote the end of the trace");
    }
    let dropped: u64 = rec.ends.iter().map(|e| e.dropped).sum();
    if dropped > 0 {
        line.push_str(&format!("\n  {dropped} events were dropped: the program recorded faster than the trace could be written"));
    }
    // a few functions that make most of the calls
    let calls = kept / 2;
    let mut top: Vec<(u64, u64)> = rec.ends.iter().flat_map(|e| e.top.iter().copied()).collect();
    top.sort_by_key(|t| std::cmp::Reverse(t.1));
    top.truncate(3);
    top.retain(|t| t.1 * 20 >= calls);
    let top_calls: u64 = top.iter().map(|t| t.1).sum();
    if calls > 1_000_000 && top_calls * 10 >= calls * 3 {
        let map = ebe_engine::trace::read_map(trace_file, None).unwrap_or_default();
        let names: Vec<String> = top
            .iter()
            .filter_map(|(id, _)| map.functions.iter().find(|f| f.id == *id))
            .map(|f| {
                if f.package.is_empty() {
                    f.name.clone()
                } else {
                    format!("{}::{}", f.package, f.name)
                }
            })
            .collect();
        if !names.is_empty() {
            let flags: Vec<String> =
                names.iter().map(|n| format!("--trace-exclude '{n}'")).collect();
            line.push_str(&format!(
                "\n  {}% of the calls are to {}: to record longer, leave them out with {}",
                top_calls * 100 / calls,
                names.join(", "),
                flags.join(" ")
            ));
        }
    }
    line
}

fn clear_trace(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("cannot replace {}: {error}", path.display())),
    }
}

/// Merge the recordings of the test processes into one trace: one after another, each
/// segment naming the test's number as its process.
fn merge_test_traces(recordings: &Path, trace: &Path, build_dir: &Path) -> Result<bool, String> {
    use std::io::{Read, Write};
    let merge = || -> std::io::Result<bool> {
        let mut files = std::fs::read_dir(recordings)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<Result<Vec<_>, _>>()?;
        files.sort_by_key(|file| {
            file.file_stem()
                .and_then(|name| name.to_str())
                .and_then(|name| name.parse::<u64>().ok())
        });
        let staging = recordings.join("merged");
        let mut output = std::io::BufWriter::new(std::fs::File::create(&staging)?);
        let mut any = false;
        for file in files {
            let Some(process) = file
                .file_stem()
                .and_then(|name| name.to_str())
                .and_then(|name| name.parse::<u64>().ok())
            else {
                continue;
            };
            let mut bytes = Vec::new();
            std::fs::File::open(&file)?.read_to_end(&mut bytes)?;
            // a test that made no traced call wrote nothing; one cut short reads up to the cut
            if bytes.len() < ebe_engine::trace::format::HEADER_LEN
                || &bytes[..8] != ebe_engine::trace::format::MAGIC
            {
                continue;
            }
            // the process ID in the segment's header
            bytes[16..24].copy_from_slice(&process.to_le_bytes());
            output.write_all(&bytes)?;
            any = true;
        }
        if !any {
            return Ok(false);
        }
        output.flush()?;
        std::fs::copy(
            build_dir.join(ebe_engine::trace::MAP_FILE),
            trace.with_extension("map.json"),
        )?;
        std::fs::rename(staging, trace)?;
        Ok(true)
    };
    merge().map_err(|error| format!("cannot collect test traces: {error}"))
}

/// Put the map of a build that counts coverage, in `build_dir`, together with what the test
/// processes counted, in the files in `counted`: write `.ebe/coverage/lcov.info` and give
/// the table of each file's lines that ran.
fn report_coverage(root: &Path, build_dir: &Path, counted: &Path) -> Result<String, String> {
    use ebe_engine::coverage;
    let map_path = build_dir.join(coverage::MAP_FILE);
    let map: coverage::CoverageMap = std::fs::read(&map_path)
        .map_err(|e| e.to_string())
        .and_then(|bytes| serde_json::from_slice(&bytes).map_err(|e| e.to_string()))
        .map_err(|e| format!("cannot read {}: {e}", map_path.display()))?;
    let mut texts = Vec::new();
    for entry in
        std::fs::read_dir(counted).map_err(|e| format!("cannot read {}: {e}", counted.display()))?
    {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.extension().is_some_and(|e| e == "cov") {
            texts.push(
                std::fs::read_to_string(&path)
                    .map_err(|e| format!("cannot read {}: {e}", path.display()))?,
            );
        }
    }
    let mut files = coverage::collect(&map, &texts);
    coverage::keep_code_lines(&map, &mut files, |file| {
        std::fs::read_to_string(
            file.split('/').fold(root.to_path_buf(), |path, part| path.join(part)),
        )
        .ok()
    });
    let lcov = root.join(".ebe").join("coverage").join("lcov.info");
    std::fs::write(&lcov, coverage::lcov(root, &files))
        .map_err(|e| format!("cannot write {}: {e}", lcov.display()))?;
    let shown = lcov.strip_prefix(root).unwrap_or(&lcov).display().to_string().replace('\\', "/");
    Ok(format!("{}\nwrote {shown}\n", coverage::summary(&files)))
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

#[derive(Args)]
struct LspFeatures {
    /// Enable these manifest features; separate names with commas or spaces
    #[arg(long, value_name = "FEATURES")]
    features: Vec<String>,
    /// Leave the project's default features off
    #[arg(long)]
    no_default_features: bool,
}

#[derive(Args)]
struct LspPin {
    /// Pin the editor session to this target
    #[arg(long)]
    target: Option<String>,
    #[command(flatten)]
    features: LspFeatures,
}

#[derive(Subcommand)]
enum LspCommand {
    /// Set the configuration followed by editors in this workspace
    Select {
        #[arg(value_name = "TARGET")]
        target: Option<String>,
        #[command(flatten)]
        features: LspFeatures,
    },
    /// Show the configuration followed by editors in this workspace
    Current {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum CacheCommand {
    /// Say where the cache is, how large it is and what it holds
    Stats,
    /// Print the cache's directory
    Dir,
    /// Remove everything the cache holds. The core library's sources stay, and the next
    /// build compares each with the compiler's own and writes anew what differs
    Clean,
    /// Let go now of what the cache holds beyond its size (`EBE_CACHE_SIZE`), which builds
    /// do on their own at most once an hour
    Trim,
}

#[derive(Subcommand)]
enum DaemonCommand {
    /// Run the daemon in the foreground (normally started automatically)
    Start {
        #[arg(long)]
        root: Option<PathBuf>,
        #[arg(long, hide = true)]
        background: bool,
        #[arg(long, hide = true, requires = "background")]
        configuration: Option<String>,
        #[arg(long, hide = true, requires = "background")]
        build_context: bool,
        /// Started by `ebe lsp`: serve the project also when its manifest cannot be read
        #[arg(long, hide = true, requires = "background")]
        editor: bool,
    },
    /// Stop the daemon of this compiler build
    Stop {
        /// Stop the daemons of every compiler build that serve the workspace
        #[arg(long)]
        all: bool,
        /// Stop every daemon of this user, of any workspace and compiler build (works outside
        /// a project; installers run it before they replace `ebe`)
        #[arg(long, conflicts_with = "all")]
        everywhere: bool,
    },
    /// Show the daemons that serve the workspace, one for each compiler build
    Status,
}

/// Fetch what the git dependencies of the project need before the daemon, which never
/// fetches, looks at them; and say what was fetched.
/// With `verify`, and always with `--locked`, the files of each checkout are compared with
/// the hash in `ebe.lock`, and a checkout that was changed is restored.
fn sync_dependencies(
    root: &Path,
    offline: bool,
    locked: bool,
    verify: bool,
    prompt: bool,
) -> Result<ebe_engine::deps::SyncReport, String> {
    let _coordination = configuration::dependency_lock(root)?;
    let options = ebe_engine::deps::SyncOptions {
        offline,
        locked,
        verify: verify || locked,
        update: None,
        prompt,
    };
    let report = ebe_engine::deps::sync(root, &options)?;
    for fetched in &report.fetched {
        eprintln!("Fetched {fetched}");
    }
    for restored in &report.restored {
        eprintln!("Restored {restored}: its files differed from ebe.lock");
    }
    Ok(report)
}

/// How to run each test the filters choose, by hand or under a debugger: the program, its
/// arguments, the directory and the environment, as the runner would.
fn print_test_commands(root: &Path, program: &Path, tests: &[runner::TestInfo], args: &TestArgs) {
    let chosen = |name: &str| {
        args.filters.is_empty()
            || args
                .filters
                .iter()
                .any(|f| if args.exact { name == f } else { name.contains(f.as_str()) })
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
            let env: serde_json::Map<String, serde_json::Value> =
                env.iter().map(|(k, v)| (k.to_string(), serde_json::json!(v))).collect();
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
fn format_stdin(check: bool) -> Result<ExitCode, String> {
    use std::io::Read;
    let mut text = String::new();
    std::io::stdin()
        .read_to_string(&mut text)
        .map_err(|e| format!("cannot read standard input: {e}"))?;
    match format_text(&text) {
        // as for a file: say so and fail, and write nothing else to standard output
        Ok(formatted) if check && formatted != text => {
            println!("would reformat <stdin>");
            Ok(ExitCode::FAILURE)
        }
        Ok(_) if check => Ok(ExitCode::SUCCESS),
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
        let line =
            text[..usize::from(error.range.start()).min(text.len())].matches('\n').count() + 1;
        return Err(format!("{line}: error: {}", error.message));
    }
    Ok(ebe_fmt::format(&parse.syntax()))
}

/// Format files that belong to no project, in this process.
fn format_files(paths: &[PathBuf], check: bool) -> Result<ExitCode, String> {
    let mut failed = false;
    for path in paths {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        match format_text(&text) {
            Ok(formatted) if formatted != text => {
                if check {
                    println!("would reformat {}", path.display());
                    failed = true;
                } else {
                    std::fs::write(path, formatted)
                        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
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
    // the code of a warning is what `[lints]` and `#[allow]` name it by, denied or not
    let label = match d.code.as_deref().filter(|c| ebe_engine::Code::warning_named(c).is_ok()) {
        Some(lint) => format!("{label}[{lint}]"),
        None => label.to_string(),
    };
    eprintln!("{}{}", style.paint(code, &label), style.paint("1", &format!(": {}", d.message)));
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
    // the first line starts after a byte order mark, which editors neither show nor count
    let mark = if text.starts_with(ebe_syntax::BYTE_ORDER_MARK) {
        ebe_syntax::BYTE_ORDER_MARK.len_utf8().min(start)
    } else {
        0
    };
    let line_start = text[..start].rfind('\n').map_or(mark, |i| i + 1);
    let line_end = text[start..].find('\n').map_or(text.len(), |i| start + i);
    let line_no = text[..start].matches('\n').count() + 1;
    let column = text[line_start..start].chars().count() + 1;
    let shown = path.strip_prefix(root).unwrap_or(path);
    let gutter = " ".repeat(line_no.to_string().len());
    let bar = style.paint("1;34", "|");
    eprintln!("{gutter}{} {}:{line_no}:{column}", style.paint("1;34", "-->"), shown.display());
    eprintln!("{gutter} {bar}");
    eprintln!(
        "{} {bar} {}",
        style.paint("1;34", &line_no.to_string()),
        &text[line_start..line_end]
    );
    let width = text[start..end.min(line_end)].chars().count().max(1);
    eprintln!("{gutter} {bar} {}{}", " ".repeat(column - 1), style.paint(code, &"^".repeat(width)));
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
            if warnings > 0 {
                format!(" and {warnings} warning{}", if warnings == 1 { "" } else { "s" })
            } else {
                String::new()
            }
        );
    }
    errors
}

fn warnings(response: &Response) -> usize {
    response.diagnostics.iter().filter(|d| !d.error).count()
}

/// What `--deny-warnings` makes of `count` warnings: whether the command fails, saying why.
fn warnings_denied(count: usize, deny: bool) -> bool {
    let denied = deny && count > 0;
    if denied {
        let s = if count == 1 { "" } else { "s" };
        eprintln!("error: {count} warning{s}, and `--deny-warnings` is set");
    }
    denied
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
        let source = std::fs::read_to_string(&d.path).unwrap_or_default();
        let notes: Vec<serde_json::Value> = d
            .notes
            .iter()
            .map(|(span, message)| serde_json::json!({ "message": message, "span": place(&source, *span) }))
            .collect();
        let mut value = serde_json::json!({
            "type": "diagnostic",
            "severity": if d.error { "error" } else { "warning" },
            "code": d.code,
            "message": d.message,
            "file": d.path.strip_prefix(root).unwrap_or(&d.path).to_string_lossy().replace('\\', "/"),
            "span": place(&source, d.span),
            "notes": notes,
        });
        if !d.fix.is_empty() {
            let edits = d.fix.iter().map(|(span, text)| serde_json::json!({ "span": place(&source, *span), "replacement": text }));
            value["fix"] = edits.collect();
        }
        println!("{value}");
    }
    let mut errors = diagnostics.iter().filter(|d| d.error).count();
    if let Some(e) = &response.error {
        println!("{}", serde_json::json!({ "type": "error", "message": e }));
        errors += 1;
    }
    let warnings = diagnostics.iter().filter(|d| !d.error).count();
    let output = output.map(|o| o.to_string_lossy().into_owned());
    println!(
        "{}",
        serde_json::json!({ "type": "result", "errors": errors, "warnings": warnings, "output": output })
    );
    errors
}

/// Ask the daemon for what can take a while (a build, a check), showing how far it is.
fn request_shown(root: &Path, request: &Request) -> Result<Response, String> {
    let mode = progress::mode();
    if mode == progress::Mode::Off {
        return client::request(root, request);
    }
    let status = progress::Status::start(mode);
    let response = client::request_watching(root, request, &mut |snapshot| status.update(snapshot));
    status.finish();
    response
}

fn request_configured_shown(
    root: &Path,
    config: &Configuration,
    request: &Request,
) -> Result<Response, String> {
    if config.is_default() {
        return request_shown(root, request);
    }
    let mode = progress::mode();
    if mode == progress::Mode::Off {
        return client::request_configured(root, config, request, None);
    }
    let status = progress::Status::start(mode);
    let response = client::request_configured(
        root,
        config,
        request,
        Some(&mut |snapshot| status.update(snapshot)),
    );
    status.finish();
    response
}

fn request_selected_build(
    root: &Path,
    config: &Configuration,
    options: BuildOptions,
    bins: Bins,
) -> Result<Response, String> {
    request_traced_build(root, config, options, bins, Vec::new())
}

fn request_traced_build(
    root: &Path,
    config: &Configuration,
    options: BuildOptions,
    bins: Bins,
    trace_exclude: Vec<String>,
) -> Result<Response, String> {
    configuration::write_selection(root, config)?;
    request_configured_shown(root, config, &Request::Build { options, bins, trace_exclude })
}

/// Do in this process what can take a while, showing how far it is: `work` says so in the
/// progress it is given.
fn shown(work: impl FnOnce(&Progress) -> Result<Response, String>) -> Result<Response, String> {
    let progress = Progress::new();
    let status = progress::Status::start(progress::mode());
    status.watch(&progress);
    let response = work(&progress);
    status.finish();
    response
}

/// `ebe cache`: what the machine-wide cache holds, and letting go of it.
fn cache_command(command: CacheCommand) -> Result<ExitCode, String> {
    use ebe_cache::shared;
    let root = shared::default_root();
    if matches!(command, CacheCommand::Dir) {
        println!("{}", root.display());
        return Ok(ExitCode::SUCCESS);
    }
    let size = shared::configured_size();
    let store = shared::SharedStore::open(&root, size)
        .map_err(|e| format!("cannot open the cache {}: {e}", root.display()))?;
    let gib = |bytes: u64| format!("{:.2} GiB", bytes as f64 / (1u64 << 30) as f64);
    match command {
        CacheCommand::Dir => unreachable!(),
        CacheCommand::Stats => {
            let stats = store
                .stats()
                .map_err(|e| format!("cannot read the cache {}: {e}", root.display()))?;
            println!("{}", root.display());
            if !shared::enabled() {
                println!("off: EBE_SHARED_CACHE turns it off");
            }
            println!("{} in {} files, kept under {}", gib(stats.bytes), stats.files, gib(size));
            for (name, files, bytes) in &stats.namespaces {
                println!("{:>12}  {:>8} files  {name}", gib(*bytes), files);
            }
        }
        CacheCommand::Clean => {
            store.clean().map_err(|e| format!("cannot clean the cache {}: {e}", root.display()))?;
            println!("Removed what {} held", root.display());
        }
        CacheCommand::Trim => {
            let collected = store
                .collect()
                .map_err(|e| format!("cannot trim the cache {}: {e}", root.display()))?;
            println!(
                "Let go of {} in {} files; {} left",
                gib(collected.bytes),
                collected.files,
                gib(collected.left)
            );
        }
    }
    Ok(ExitCode::SUCCESS)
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
        if std::env::var("EBE_TIMING_DETAILS").as_deref() == Ok("1") {
            let details = &timings.details;
            let mut rows = vec![("native compilers".to_string(), details.native_compile)];
            rows.extend(
                details
                    .cargo
                    .iter()
                    .map(|(package, elapsed)| (format!("cargo ({package})"), *elapsed)),
            );
            rows.extend([
                ("native archives".to_string(), details.native_archive),
                ("dev shared libraries".to_string(), details.dev_dylib),
                ("link inputs".to_string(), details.link_inputs),
                ("platform linker".to_string(), details.linker),
            ]);
            for (name, elapsed) in rows.into_iter().filter(|(_, elapsed)| *elapsed > 0) {
                eprintln!("  {name:>22} {}", ms(elapsed));
            }
        }
        eprintln!("{:>14} {}", "daemon total", ms(timings.total));
    }
    if let Some(counters) = &response.counters {
        eprintln!(
            "stage counts: checked={} objects={} instances={}",
            counters.checked, counters.objects, counters.instances
        );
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
        return Err(format!(
            "the daemon reported an {what} outside this workspace: {}",
            output.display()
        ));
    }
    Ok(output)
}

/// Replace this process with the program, so it owns the terminal and its exit status.
#[cfg(unix)]
fn run_program(
    program: &Path,
    args: &[String],
    env: Vec<(String, String)>,
) -> Result<ExitCode, String> {
    use std::os::unix::process::CommandExt;
    let error = std::process::Command::new(program).args(args).envs(env).exec();
    Err(format!("cannot run {}: {error}", program.display()))
}

/// Windows cannot replace a process, so this one waits for the program and leaves with its
/// exit status. Ctrl-C goes to every process on the console; this one lets the program decide
/// what it means.
#[cfg(windows)]
fn run_program(
    program: &Path,
    args: &[String],
    env: Vec<(String, String)>,
) -> Result<ExitCode, String> {
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(handler: *const std::ffi::c_void, add: i32) -> i32;
    }
    let mut child = std::process::Command::new(program)
        .args(args)
        .envs(env)
        .spawn()
        .map_err(|error| format!("cannot run {}: {error}", program.display()))?;
    // SAFETY: a null handler with `add` set makes this process ignore Ctrl-C; nothing else.
    unsafe { SetConsoleCtrlHandler(std::ptr::null(), 1) };
    let status =
        child.wait().map_err(|error| format!("cannot run {}: {error}", program.display()))?;
    // Exit codes are 32 bits on Windows, more than `ExitCode` carries.
    std::process::exit(status.code().unwrap_or(1))
}

/// Lay out the programs built as the system they were built for installs them, under
/// `.ebe/bundle`, and say what there is to say about it.
fn bundle_programs(
    root: &Path,
    options: BuildOptions,
    outputs: &[(String, PathBuf)],
    phone: Option<&ebe_engine::bundle::Phone>,
) -> Result<ebe_engine::bundle::Bundled, String> {
    let manifest = ebe_engine::read_manifest(root)?;
    let machine = ebe_sema::target::current();
    let target = ebe_engine::metadata::MetadataTarget::for_target(machine);
    // a phone and its simulator are bundled side by side
    let system = if machine.is_simulator() { "ios-sim" } else { target.name() };
    let into = ebe_engine::feature_directory(
        root.join(".ebe").join("bundle").join(system).join(options.profile_name()),
    );
    // a development build, or one of a profile that begins as one, is one a debugger may
    // attach to
    let debuggable = options.profile == ebe_engine::BuildProfile::Dev;
    let phone = phone.map(|phone| ebe_engine::bundle::Phone { debuggable, ..phone.clone() });
    let bundled =
        ebe_engine::bundle::bundle(root, &manifest, outputs, target, phone.as_ref(), &into)?;
    for note in &bundled.notes {
        eprintln!("note: {note}");
    }
    Ok(bundled)
}

/// Write the Xcode or the Gradle project of the programs just built for a phone, under
/// `into` or else `ios/` or `android/` of the project.
fn export_project_of(
    root: &Path,
    response: &ebe_daemon::proto::Response,
    into: Option<&Path>,
) -> Result<ebe_engine::project::Exported, String> {
    let machine = ebe_sema::target::current();
    if !machine.is_mobile() {
        return Err("`--export-project` writes an Xcode project with `--target ios` and a Gradle project with `--target android`".to_string());
    }
    let system = if machine.is_ios() { "ios" } else { "android" };
    let Some(phone) = &response.phone else {
        return Err(format!(
            "this project builds a program for {system} and not an app: none of its packages starts one (`sdl3` does)"
        ));
    };
    let manifest = ebe_engine::read_manifest(root)?;
    let names: Vec<String> = response.outputs.iter().map(|(name, _)| name.clone()).collect();
    let into = match into {
        Some(dir) if dir.is_absolute() => dir.to_path_buf(),
        Some(dir) => std::env::current_dir().map_err(|e| e.to_string())?.join(dir),
        None => root.join(system),
    };
    // the projects run this `ebe` again, wherever they are built from
    let ebe = std::env::current_exe().map_err(|e| format!("cannot tell where `ebe` is: {e}"))?;
    // and with the features this export was asked for
    let selection = ebe_engine::selected_features();
    let features =
        ebe_engine::project::feature_arguments(&selection.features, selection.no_default);
    if machine.is_ios() {
        ebe_engine::project::export_xcode(root, &manifest, &names, phone, &ebe, &features, &into)
    } else {
        let sdk = ebe_engine::toolchain::android_sdk();
        ebe_engine::project::export_gradle(
            root,
            &manifest,
            &names,
            phone,
            &ebe,
            &features,
            sdk.as_deref(),
            &into,
        )
    }
}

/// Run the example that `[assets] cook` names, which writes the files the program loads, for
/// the system the build is for. It runs on this machine as `ebe run --example`, which cooks
/// nothing itself.
fn cook_assets(root: &Path, build: &BuildArgs, offline: bool, locked: bool) -> Result<(), String> {
    if build.example.is_some() || build.examples {
        return Ok(());
    }
    let Some(assets) = ebe_engine::read_manifest(root)?.assets else {
        return Ok(());
    };
    let target = build.target.as_deref().and_then(ebe_sema::target::Target::parse);
    let system = match target {
        Some(t) if t.is_ios() => "ios",
        Some(t) if t.is_android() => "android",
        Some(t) if t.is_wasm() => "web",
        _ => "desktop",
    };
    let ebe = std::env::current_exe().map_err(|e| format!("cannot tell where `ebe` is: {e}"))?;
    let mut command = std::process::Command::new(ebe);
    command.current_dir(root);
    if offline {
        command.arg("--offline");
    }
    if locked {
        command.arg("--locked");
    }
    command.args(["run", "--release", "--example", &assets.cook, "--", system]);
    let status = command.status().map_err(|e| format!("cannot run `ebe` to cook: {e}"))?;
    if !status.success() {
        return Err(format!(
            "`[assets] cook`: the example `{}` failed to make the files for {system}",
            assets.cook
        ));
    }
    Ok(())
}

fn run() -> Result<ExitCode, String> {
    let started = Instant::now();
    let cli = Cli::parse();
    let (offline, locked) = (cli.offline, cli.locked);
    let interactive = std::io::stdin().is_terminal();
    let sync =
        |root: &Path| sync_dependencies(root, offline, locked, false, interactive).map(|_| ());
    match cli.command {
        Command::New { name, template } => {
            pkg::new_project(&name, &template, offline, interactive)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Init { template, name } => {
            pkg::init(&template, name, offline, interactive)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Add { source, name, branch, tag, rev, dir, vendor } => {
            let root = workspace_root()?;
            let options = ebe_engine::deps::SyncOptions {
                offline,
                locked,
                verify: false,
                update: None,
                prompt: interactive,
            };
            pkg::add(&root, pkg::AddArgs { source, name, branch, tag, rev, dir, vendor }, options)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Update { names } => {
            let root = workspace_root()?;
            if locked {
                return Err(
                    "`ebe update` changes ebe.lock, which `--locked` keeps as it is".to_string()
                );
            }
            pkg::update(&root, names, offline, interactive)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Tree => {
            let root = workspace_root()?;
            let (tree, errors) = pkg::tree(&root)?;
            print!("{tree}");
            for error in &errors {
                eprintln!("{error}");
            }
            // a tree with a dependency that is missing or wrong is not one to rely on
            Ok(if errors.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE })
        }
        Command::Completions { shell } => {
            clap_complete::generate(shell, &mut Cli::command(), "ebe", &mut std::io::stdout());
            Ok(ExitCode::SUCCESS)
        }
        Command::DumpCst { file } => {
            let text =
                std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            print!("{}", ebe_syntax::parse(&text).debug_tree());
            Ok(ExitCode::SUCCESS)
        }
        Command::Check { timings, format, target, core, deny_warnings } => {
            let root = workspace_root()?;
            if !core {
                sync(&root)?;
            }
            let config = Configuration::parse(target.as_deref(), &[], false)?;
            let config = if core { config } else { config.for_project(&root, None) };
            let response = if core {
                config.apply()?;
                config.apply_minimum(&root)?;
                shown(|progress| ebe_daemon::server::check_core_in_process(&root, progress))?
            } else {
                request_configured_shown(&root, &config, &Request::Check)?
            };
            if timings {
                report_timings(&response, started);
            }
            if matches!(format, MessageFormat::Json) {
                let errors = report_json(&root, &response, None);
                let denied = warnings_denied(warnings(&response), deny_warnings);
                return Ok(if errors == 0 && !denied {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                });
            }
            let errors = report(&root, &response);
            let denied = warnings_denied(warnings(&response), deny_warnings);
            if errors == 0 && !denied {
                println!("No errors found.");
            }
            Ok(if errors == 0 && !denied { ExitCode::SUCCESS } else { ExitCode::FAILURE })
        }
        Command::Build { build, deny_warnings } => {
            let root = workspace_root()?;
            sync(&root)?;
            let timings = build.timings;
            let json = matches!(build.format, MessageFormat::Json);
            let config = build.configuration(&root)?;
            let bins = build.bins(Bins::All);
            let options = build.options(&root)?;
            let response = request_selected_build(&root, &config, options, bins)?;
            if let Some(notes) = &response.info {
                eprintln!("{notes}");
            }
            if timings {
                report_timings(&response, started);
            }
            if json {
                let errors = report_json(&root, &response, response.output.as_deref());
                let denied = warnings_denied(warnings(&response), deny_warnings);
                return Ok(if errors == 0 && !denied {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                });
            }
            if report(&root, &response) > 0 {
                return Ok(ExitCode::FAILURE);
            }
            progress::summary(
                progress::mode(),
                "Finished",
                started.elapsed(),
                response.counters.as_ref(),
            );
            for output in response.outputs.iter().map(|(_, o)| o).chain(&response.libraries) {
                println!("Built {}", output.strip_prefix(&root).unwrap_or(output).display());
            }
            let denied = warnings_denied(warnings(&response), deny_warnings);
            Ok(if denied { ExitCode::FAILURE } else { ExitCode::SUCCESS })
        }
        Command::Bundle { build, export_project, project_parts } => {
            let root = workspace_root()?;
            sync(&root)?;
            cook_assets(&root, &build, offline, locked)?;
            let timings = build.timings;
            let config = build.configuration(&root)?;
            let bins = build.bins(Bins::All);
            // a bundle runs away from the project: its C packages are linked into it
            let options = BuildOptions { standalone: true, ..build.options(&root)? };
            let response = request_selected_build(&root, &config, options, bins)?;
            if let Some(notes) = &response.info {
                eprintln!("{notes}");
            }
            if timings {
                report_timings(&response, started);
            }
            if report(&root, &response) > 0 {
                return Ok(ExitCode::FAILURE);
            }
            if let Some(into) = &project_parts {
                let manifest = ebe_engine::read_manifest(&root)?;
                let target =
                    ebe_engine::metadata::MetadataTarget::for_target(ebe_sema::target::current());
                ebe_engine::project::parts(
                    &root,
                    &manifest,
                    &response.outputs,
                    target,
                    response.phone.as_ref(),
                    into,
                )?;
                return Ok(ExitCode::SUCCESS);
            }
            if let Some(into) = &export_project {
                let exported = export_project_of(&root, &response, into.as_deref())?;
                for note in &exported.notes {
                    eprintln!("note: {note}");
                }
                println!(
                    "Exported {}",
                    exported.project.strip_prefix(&root).unwrap_or(&exported.project).display()
                );
                return Ok(ExitCode::SUCCESS);
            }
            let mut made = Vec::new();
            let manifest = ebe_engine::read_manifest(&root)?;
            let machine = ebe_sema::target::current();
            let target = ebe_engine::metadata::MetadataTarget::for_target(machine);
            let lib_only_phone = manifest.lib.is_some()
                && !response.libraries.is_empty()
                && response.phone.is_none()
                && matches!(
                    target,
                    ebe_engine::metadata::MetadataTarget::Ios
                        | ebe_engine::metadata::MetadataTarget::Android
                );
            if !response.outputs.is_empty() && !lib_only_phone {
                let bundled =
                    bundle_programs(&root, options, &response.outputs, response.phone.as_ref())?;
                made.extend(bundled.made);
            }
            if !response.libraries.is_empty() {
                // one xcframework holds the slices of every Apple target
                let system = match target {
                    ebe_engine::metadata::MetadataTarget::Ios
                    | ebe_engine::metadata::MetadataTarget::MacOs => "apple",
                    _ => target.name(),
                };
                let into = ebe_engine::feature_directory(
                    root.join(".ebe").join("bundle").join(system).join(options.profile_name()),
                );
                let lib_name = manifest
                    .lib
                    .as_ref()
                    .and_then(|l| l.name.clone())
                    .unwrap_or_else(|| manifest.package.name.clone());
                let header =
                    manifest.lib.as_ref().and_then(|l| l.header.as_deref()).map(|h| root.join(h));
                let arch = match machine.arch {
                    ebe_sema::target::Arch::X86_64 => "x86_64",
                    _ => "aarch64",
                };
                let bundled = ebe_engine::library::bundle_libraries(
                    &lib_name,
                    header.as_deref(),
                    &response.libraries,
                    target,
                    machine.is_simulator(),
                    arch,
                    &into,
                )?;
                for note in &bundled.notes {
                    eprintln!("note: {note}");
                }
                made.extend(bundled.made);
            }
            progress::summary(
                progress::mode(),
                "Finished",
                started.elapsed(),
                response.counters.as_ref(),
            );
            let mut listed = std::collections::BTreeSet::new();
            for (_, path) in &made {
                if listed.insert(path.clone()) {
                    println!("Bundled {}", path.strip_prefix(&root).unwrap_or(path).display());
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Run { build, device, trace, trace_options, memory, args } => {
            let root = workspace_root()?;
            if let Some(device) = &device {
                if build.target.as_deref().is_none_or(|t| t == "host") {
                    return Err("`--device` names a phone or a simulator, which `--target ios`, `ios-sim` or `android` builds for".to_string());
                }
                device::ask_for(device);
            }
            if build.examples {
                return Err("`ebe run` runs one program; name the example with `--example <name>`"
                    .to_string());
            }
            sync(&root)?;
            cook_assets(&root, &build, offline, locked)?;
            let timings = build.timings;
            let config = build.configuration(&root)?;
            let bins = build.bins(Bins::Default);
            let mut options = build.options(&root)?;
            if trace {
                if !ebe_sema::target::current().is_host() {
                    return Err("`ebe run --trace` currently requires a native host target".into());
                }
                options.instrument = ebe_engine::Instrument::Trace;
            }
            let run_in = build.run_directory(&root);
            let exclude = if trace { trace_options.trace_exclude.clone() } else { Vec::new() };
            let response = request_traced_build(&root, &config, options, bins, exclude)?;
            if let Some(notes) = &response.info {
                eprintln!("{notes}");
            }
            if timings {
                report_timings(&response, started);
            }
            if report(&root, &response) > 0 {
                return Ok(ExitCode::FAILURE);
            }
            let build_dir = ebe_engine::build_dir(&root, options);
            let output = built_executable(&build_dir, response.output, "executable")?;
            let name =
                output.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            progress::summary(
                progress::mode(),
                &format!("Built {name}"),
                started.elapsed(),
                response.counters.as_ref(),
            );
            if trace {
                let traces_dir = root.join(".ebe").join("traces");
                std::fs::create_dir_all(&traces_dir)
                    .map_err(|e| format!("cannot create {}: {e}", traces_dir.display()))?;
                let trace_file = traces_dir.join(format!("{name}.ebetrace"));
                clear_trace(&trace_file)?;
                std::fs::copy(
                    build_dir.join(ebe_engine::trace::MAP_FILE),
                    trace_file.with_extension("map.json"),
                )
                .map_err(|e| format!("cannot copy trace map: {e}"))?;
                if let Some(dir) = &run_in {
                    std::env::set_current_dir(dir)
                        .map_err(|e| format!("cannot run in {}: {e}", dir.display()))?;
                }
                let status = std::process::Command::new(&output)
                    .args(&args)
                    .env("EBE_TRACE_FILE", &trace_file)
                    .envs(trace_options.env())
                    .envs(memory.env())
                    .status()
                    .map_err(|error| format!("cannot run {}: {error}", output.display()))?;
                let shown = trace_file.strip_prefix(&root).unwrap_or(&trace_file).display();
                if trace_file.is_file() {
                    eprintln!("{}", trace_summary(&root, &trace_file, &trace_options));
                } else {
                    eprintln!("no trace was recorded at {shown}");
                    if status.success() {
                        return Ok(ExitCode::FAILURE);
                    }
                }
                return Ok(ExitCode::from(status.code().unwrap_or(1) as u8));
            }
            // an app and a page in a browser are not started with variables of this environment
            if (response.phone.is_some() || ebe_sema::target::current().is_wasm())
                && let Some(flag) = memory.flag()
            {
                return Err(format!(
                    "`{flag}` is for a program that `ebe run` starts itself, not for an app or a web page"
                ));
            }
            if let Some(phone) = &response.phone {
                // an app: it is installed and started as one
                let built: Vec<(String, PathBuf)> =
                    response.outputs.into_iter().filter(|(_, path)| *path == output).collect();
                let (name, _) = built.first().ok_or("the program built has no name")?;
                let meta = ebe_engine::metadata::resolve(
                    &ebe_engine::read_manifest(&root)?,
                    &root,
                    name,
                    ebe_engine::metadata::MetadataTarget::for_target(ebe_sema::target::current()),
                );
                // an iPhone takes an app signed for it: which phone is known before signing
                let machine = ebe_sema::target::current();
                let mut phone = phone.clone();
                if machine.is_ios() && !machine.is_simulator() {
                    phone.device = Some(device::iphone()?.udid);
                }
                let bundled = bundle_programs(&root, options, &built, Some(&phone))?;
                let (_, app) = bundled.made.first().ok_or("no app was made")?;
                return device::run_app(app, &meta.id, phone.activity.as_deref(), &args);
            }
            if ebe_sema::target::current().is_wasm() {
                // a page for the browser: serve it, on the port given as `--port N`
                let port = match args.iter().position(|a| a == "--port") {
                    Some(i) => args
                        .get(i + 1)
                        .and_then(|p| p.parse().ok())
                        .ok_or("`--port` needs a number")?,
                    None => 8080,
                };
                let page = output
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                web::serve(
                    output.parent().unwrap_or(&root),
                    &page,
                    port,
                    !args.iter().any(|a| a == "--no-open"),
                )?;
                return Ok(ExitCode::SUCCESS);
            }
            if let Some(dir) = &run_in {
                std::env::set_current_dir(dir)
                    .map_err(|e| format!("cannot run in {}: {e}", dir.display()))?;
            }
            if let Some(launcher) = device::launcher()? {
                // where it was started from, as a program of this machine would be
                let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
                launcher.prepare(&output, &root, &[])?;
                let status = launcher
                    .command(&output, &cwd, &args, &memory.env())
                    .status()
                    .map_err(|error| format!("cannot run {}: {error}", output.display()))?;
                return Ok(ExitCode::from(status.code().unwrap_or(1) as u8));
            }
            run_program(&output, &args, memory.env())
        }
        Command::Watch { build, clear, memory, args } => {
            let root = workspace_root()?;
            if build.target.as_deref().is_some_and(|t| t != "host") {
                return Err("`ebe watch` runs the program on this machine; it takes no `--target`"
                    .to_string());
            }
            if !build.features.is_empty() || build.no_default_features {
                return Err("`ebe watch` builds with the default features; set `default` in `[features]` of ebe.toml to change them".to_string());
            }
            if build.hot && !cfg!(unix) {
                return Err(
                    "`ebe watch --hot` patches programs on macOS and Linux; leave out `--hot` here"
                        .to_string(),
                );
            }
            if build.examples {
                return Err(
                    "`ebe watch` runs one program; name the example with `--example <name>`"
                        .to_string(),
                );
            }
            sync(&root)?;
            let (timings, json) = (build.timings, matches!(build.format, MessageFormat::Json));
            let bins = build.bins(Bins::Default);
            let options = build.options(&root)?;
            if let Some(dir) = build.run_directory(&root) {
                std::env::set_current_dir(&dir)
                    .map_err(|e| format!("cannot run in {}: {e}", dir.display()))?;
            }
            watch::watch(watch::Options {
                root,
                build: options,
                bins,
                args,
                env: memory.env(),
                clear,
                timings,
                json,
            })
        }
        Command::Test(test) => {
            let root = workspace_root()?;
            let mut config = Configuration::parse(
                test.target.as_deref(),
                &test.features,
                test.no_default_features,
            )?;
            if !test.core {
                config = config.for_project(&root, None);
            }
            if !test.core {
                config.check_features(&root)?;
            }
            config.apply()?;
            config.apply_minimum(&root)?;
            if test.trace && !ebe_sema::target::current().is_host() {
                return Err("`ebe test --trace` currently requires a native host target".into());
            }
            // said before the build, which would be for nothing
            let launcher = if test.no_run || test.list { None } else { device::launcher()? };
            if !test.core {
                sync(&root)?;
            }
            let options = test.build_options(&root)?;
            // the tests, then the examples of the doc comments when they would run too
            let mut passes = vec![test.doc];
            if launcher.is_none() && test.runs_doc_examples_too(&root) {
                passes.push(true);
            }
            let examples_too = launcher.is_none() && test.runs_examples_too(&root);
            let mut launcher = launcher;
            let mut failed = false;
            // each pass builds the project's code again, and finds the same warnings in it
            let mut warned = 0;
            for (pass, doc) in passes.into_iter().enumerate() {
                if pass > 0 && matches!(test.format, TestFormat::Pretty) {
                    println!("\nThe examples in doc comments:");
                }
                // where the tests are built and run from: a copy of the project for doc tests
                let mut run_root = root.clone();
                let (response, build_dir) = if test.core && !doc {
                    let response = shown(|progress| {
                        ebe_daemon::server::build_core_tests_in_process(&root, options, progress)
                    })?;
                    (response, ebe_engine::core_test_build_dir(&root, options))
                } else if doc {
                    // the examples, where their files are, and where the generated tests are
                    let (examples, originals, dir, mapping, mut response, build_dir) = if test.core
                    {
                        let (examples, originals, dir, mapping) = doctest::prepare_core(&root)?;
                        let response = shown(|progress| {
                            ebe_daemon::server::build_core_doc_tests_in_process(
                                &root, options, progress,
                            )
                        })?;
                        (
                            examples,
                            originals,
                            dir,
                            mapping,
                            response,
                            ebe_engine::core_doctest_build_dir(&root, options),
                        )
                    } else {
                        let examples = doctest::examples(&root);
                        let (dir, mapping) = doctest::prepare(&root, &examples)?;
                        let response = shown(|progress| {
                            ebe_daemon::server::build_tests_in_process(&dir, options, progress)
                        })?;
                        let build_dir = ebe_engine::test_build_dir(&dir, options);
                        (examples, root.clone(), dir, mapping, response, build_dir)
                    };
                    response.diagnostics = std::mem::take(&mut response.diagnostics)
                        .into_iter()
                        .filter_map(|d| doctest::map_back(&originals, &dir, &mapping, d))
                        .collect();
                    let staged: std::collections::BTreeMap<_, _> = mapping
                        .iter()
                        .zip(examples.iter().filter(|example| !example.ignore))
                        .map(|((path, _), example)| {
                            (path.as_str(), (doctest::test_function(example), example))
                        })
                        .collect();
                    for t in &mut response.tests {
                        let example = t
                            .location
                            .rsplit_once(':')
                            .and_then(|(file, _)| staged.get(file))
                            .filter(|(function, _)| {
                                t.name.rsplit("::").next() == Some(function.as_str())
                            });
                        if let Some((_, example)) = example {
                            if example.should_panic {
                                t.panics = Some(String::new());
                            }
                            if !example.no_run {
                                t.expected_output.clone_from(&example.output);
                            }
                        } else {
                            t.left_out = true;
                        }
                    }
                    if !test.core {
                        run_root = dir.clone();
                    }
                    (response, build_dir)
                } else {
                    (
                        request_configured_shown(
                            &root,
                            &config,
                            &Request::Test {
                                options,
                                trace_exclude: if test.trace {
                                    test.trace_options.trace_exclude.clone()
                                } else {
                                    Vec::new()
                                },
                            },
                        )?,
                        ebe_engine::test_build_dir(&root, options),
                    )
                };
                if let Some(notes) = &response.info {
                    eprintln!("{notes}");
                }
                if report(&root, &response) > 0 {
                    return Ok(ExitCode::FAILURE);
                }
                warned = warned.max(warnings(&response));
                let output = built_executable(&build_dir, response.output, "test executable")?;
                progress::summary(
                    progress::mode(),
                    "Built the tests",
                    started.elapsed(),
                    response.counters.as_ref(),
                );
                let mut run =
                    runner::RunOptions { launcher: launcher.take(), ..test.run_options() };
                if test.no_run {
                    print_test_commands(&run_root, &output, &response.tests, &test);
                    continue;
                }
                if test.list {
                    print!(
                        "{}",
                        runner::list(
                            &response.tests,
                            &run,
                            matches!(test.format, TestFormat::Json)
                        )
                    );
                    continue;
                }
                if let Some(launcher) = &run.launcher {
                    launcher.prepare(&output, &run_root, &runner::data_dirs(&response.tests))?;
                }
                let counted = root.join(".ebe").join("coverage").join("counted");
                if test.coverage {
                    // what earlier runs counted is not this run's
                    let _ = std::fs::remove_dir_all(&counted);
                    std::fs::create_dir_all(&counted)
                        .map_err(|e| format!("cannot create {}: {e}", counted.display()))?;
                    std::fs::copy(
                        build_dir.join(ebe_engine::coverage::MAP_FILE),
                        counted.join(ebe_engine::coverage::MAP_FILE),
                    )
                    .map_err(|error| format!("cannot copy coverage map: {error}"))?;
                    run.coverage = Some(counted.clone());
                }
                let trace_file = root.join(".ebe").join("traces").join("tests.ebetrace");
                if test.trace {
                    let recordings =
                        trace_file.with_extension(format!("parts-{}", std::process::id()));
                    std::fs::create_dir_all(&recordings)
                        .map_err(|error| format!("cannot create test trace directory: {error}"))?;
                    run.trace = Some(recordings);
                    run.trace_env = test.trace_options.env();
                }
                let stdout = std::io::stdout();
                let summary = match test.format {
                    TestFormat::Pretty => {
                        let mut reporter = runner::Pretty::new(
                            stdout.lock(),
                            stdout.is_terminal(),
                            test.show_output,
                        );
                        runner::run(&run_root, &output, &response.tests, &run, &mut reporter)
                    }
                    TestFormat::Json => {
                        let mut reporter = runner::JsonLines::new(stdout.lock());
                        runner::run(&run_root, &output, &response.tests, &run, &mut reporter)
                    }
                };
                if test.coverage {
                    if let Some(launcher) = &run.launcher {
                        launcher.fetch_coverage(&counted)?;
                    }
                    let table = report_coverage(&root, &build_dir, &counted)?;
                    // the table is for people: JSON lines on standard output stay JSON lines
                    match test.format {
                        TestFormat::Pretty => print!("\n{table}"),
                        TestFormat::Json => eprint!("{table}"),
                    }
                }
                if let Some(recordings) = &run.trace {
                    let merged = merge_test_traces(recordings, &trace_file, &build_dir);
                    let _ = std::fs::remove_dir_all(recordings);
                    if merged? {
                        eprintln!("\n{}", trace_summary(&root, &trace_file, &test.trace_options));
                    } else {
                        clear_trace(&trace_file)?;
                        eprintln!("no test trace was recorded");
                        failed |= summary.passed + summary.failed > 0;
                    }
                }
                failed |= !summary.success();
            }
            if examples_too && !run_examples(&root, &test, options, &config)? {
                failed = true;
            }
            failed |= warnings_denied(warned, test.deny_warnings);
            Ok(if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS })
        }
        Command::Fmt { check, stdin, paths } => {
            if stdin || paths.iter().any(|p| p.as_os_str() == "-") {
                return format_stdin(check);
            }
            // files outside any project are formatted here, without a daemon
            let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
            if ebe_engine::find_root(&cwd).is_none() && !paths.is_empty() {
                return format_files(&paths, check);
            }
            let root = workspace_root()?;
            let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
            let paths =
                paths.into_iter().map(|p| if p.is_absolute() { p } else { cwd.join(p) }).collect();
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
        Command::Openapi { action } => openapi::run(action),
        Command::Doc {
            action,
            serve,
            port,
            open,
            core,
            deps,
            libraries,
            formats,
            out,
            deny_warnings,
            merge,
        } => {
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
                    eprintln!(
                        "error: {} warning(s) about doc comments: links that name nothing documented, or example files that are not there",
                        written.warnings
                    );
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
                    doc::Format::Html => {
                        println!("Generated {}", shown.join("index.html").display())
                    }
                    _ => println!("Generated {}", shown.display()),
                }
            }
            if open
                && let Some((_, dir)) = written.dirs.iter().find(|(f, _)| *f == doc::Format::Html)
            {
                doc::open(&dir.join("index.html").to_string_lossy());
            }
            if deny_warnings && written.warnings > 0 {
                eprintln!(
                    "error: {} warning(s) about doc comments: links that name nothing documented, or example files that are not there",
                    written.warnings
                );
                return Ok(ExitCode::FAILURE);
            }
            Ok(if written.denied == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE })
        }
        Command::Inspect(args) => {
            if matches!(args.command, Some(inspect::InspectCommand::Trace { .. })) {
                return inspect::run(Path::new("."), args);
            }
            let check_format = match &args.command {
                Some(inspect::InspectCommand::Check { format }) => Some(*format),
                _ => None,
            };
            let result = (|| {
                let root = workspace_root()?;
                if !matches!(args.command, Some(inspect::InspectCommand::Mcp)) {
                    sync(&root)?;
                }
                inspect::run(&root, args)
            })();
            if let (Err(error), Some(format)) = (&result, check_format) {
                match format {
                    inspect::OutputFormat::Json => println!(
                        "{}",
                        serde_json::json!({
                            "ok": false, "status": "incomplete", "error": error, "violations": [],
                        })
                    ),
                    inspect::OutputFormat::Pretty => eprintln!("Audit incomplete: {error}"),
                }
                return Ok(ExitCode::from(2));
            }
            result
        }
        Command::Fetch => {
            let root = workspace_root()?;
            let report = sync_dependencies(&root, offline, locked, true, interactive)?;
            if !report.any {
                println!("The project has no git dependencies.");
            } else if report.fetched.is_empty() {
                println!("Every git dependency is fetched.");
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Cache { command } => cache_command(command),
        Command::Clean => {
            let root = workspace_root()?;
            if client::clean(&root)? {
                println!("Removed .ebe");
            } else {
                println!("Nothing to remove.");
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Doctor { format, target } => {
            let root = std::env::current_dir().ok().and_then(|cwd| ebe_engine::find_root(&cwd));
            let config = Configuration::parse(target.as_deref(), &[], false)?;
            config.apply()?;
            if let Some(root) = &root {
                config.apply_minimum(root)?;
            }
            let healthy = doctor::run(matches!(format, MessageFormat::Json), root.as_deref())?;
            Ok(if healthy { ExitCode::SUCCESS } else { ExitCode::FAILURE })
        }
        Command::Lsp { pin, command } => {
            let root = match workspace_root() {
                Ok(root) => root,
                // an editor that opened a file of no project is told so, by a server that
                // starts; the commands about a project's configuration have none to speak of
                Err(error) if command.is_none() => return client::lsp_without_project(&error),
                Err(error) => return Err(error),
            };
            match command {
                Some(LspCommand::Select { target, features }) => {
                    let config = Configuration::parse(
                        target.as_deref(),
                        &features.features,
                        features.no_default_features,
                    )?;
                    configuration::write_selection(&root, &config)?;
                    println!("{config}");
                    return Ok(ExitCode::SUCCESS);
                }
                Some(LspCommand::Current { json }) => {
                    let config = configuration::read_selection(&root).unwrap_or_else(|error| {
                        eprintln!("ebe: {error}; using host with default features");
                        Configuration::default()
                    });
                    if json {
                        println!(
                            "{}",
                            serde_json::to_string(&config).map_err(|error| error.to_string())?
                        );
                    } else {
                        println!("{config}");
                    }
                    return Ok(ExitCode::SUCCESS);
                }
                None => {}
            }
            let pin = if pin.target.is_some()
                || !pin.features.features.is_empty()
                || pin.features.no_default_features
            {
                Some(Configuration::parse(
                    pin.target.as_deref(),
                    &pin.features.features,
                    pin.features.no_default_features,
                )?)
            } else {
                None
            };
            // an editor shows what is not fetched as an error in ebe.toml; nobody is there to
            // answer git, and a failure here must not keep the editor from starting
            if let Err(e) = sync_dependencies(&root, offline, locked, false, false) {
                eprintln!("ebe: {e}");
            }
            client::lsp_bridge(&root, pin)
        }
        Command::Daemon { command } => match command {
            DaemonCommand::Start { root, background, configuration, build_context, editor } => {
                let root = match root {
                    Some(r) => r,
                    None => workspace_root()?,
                };
                let config = configuration
                    .as_deref()
                    .map(Configuration::decode)
                    .transpose()?
                    .unwrap_or_default();
                ebe_daemon::server::run(&root, config, background, build_context, editor)?;
                Ok(ExitCode::SUCCESS)
            }
            DaemonCommand::Stop { everywhere: true, .. } => {
                let stopped = client::stop_everywhere();
                match stopped {
                    0 => println!("No daemon is running."),
                    1 => println!("Stopped 1 daemon."),
                    n => println!("Stopped {n} daemons."),
                }
                Ok(ExitCode::SUCCESS)
            }
            DaemonCommand::Stop { all, .. } => {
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
    let result = run();
    // a build done in this process (for a phone, the browser, tests) gave the machine-wide
    // cache files to write in the background
    ebe_cache::shared::flush();
    match result {
        Ok(code) => code,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}
