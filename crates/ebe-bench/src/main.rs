use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use clap::Parser;
use ebe_bench::measure::{Repeat, median};
use ebe_bench::project::{self, Project};
use ebe_bench::report::{Cell, Meta, ProjectReport, Report, duration};
use ebe_bench::scenario::{SCENARIOS, Session};
use ebe_bench::tool::{Lang, Tools, VARIANTS, quiet};
use ebe_bench::{alloc, generate};

/// Measure how long Ebe and cargo take to build and check the same projects.
#[derive(Parser)]
#[command(name = "ebe-bench")]
struct Cli {
    /// The `ebe` binary to measure [default: target/release/ebe of this repository]
    #[arg(long)]
    ebe: Option<PathBuf>,
    /// Only measure projects whose name contains one of these
    #[arg(long, value_delimiter = ',')]
    filter: Vec<String>,
    /// Only measure these variants (see --list)
    #[arg(long, value_delimiter = ',')]
    variants: Vec<String>,
    /// Only record these scenarios (see --list)
    #[arg(long, value_delimiter = ',')]
    scenarios: Vec<String>,
    /// How often each measurement is repeated
    #[arg(long, default_value_t = 7)]
    runs: usize,
    /// Seconds after which a measurement with three samples stops repeating
    #[arg(long, default_value_t = 60.0)]
    budget: f64,
    /// One run of everything and only the small generated projects: checks that the suite works
    #[arg(long)]
    quick: bool,
    /// Directory the report is written to [default: benchmarks/results]
    #[arg(long)]
    out: Option<PathBuf>,
    /// Name of the report files, without extension [default: the date and the processor]
    #[arg(long)]
    name: Option<String>,
    /// Keep the temporary copies of the projects
    #[arg(long)]
    keep: bool,
    /// Measure what the debug allocator costs at run time instead of compile times
    #[arg(long)]
    alloc: bool,
    /// Print the projects, variants and scenarios and exit
    #[arg(long)]
    list: bool,
}

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn first_line(cmd: &mut Command) -> String {
    quiet(cmd)
        .ok()
        .and_then(|out| out.lines().next().map(str::to_string))
        .unwrap_or_else(|| "unknown".into())
}

fn processor() -> String {
    if cfg!(windows) {
        return std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_else(|_| "unknown".into());
    }
    if cfg!(target_os = "macos") {
        return first_line(Command::new("sysctl").args(["-n", "machdep.cpu.brand_string"]));
    }
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|info| {
            info.lines()
                .find(|line| line.starts_with("model name"))
                .and_then(|line| line.split_once(':'))
                .map(|(_, name)| name.trim().to_string())
        })
        .unwrap_or_else(|| "unknown".into())
}

fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

fn pick<'a>(
    wanted: &[String],
    known: impl Iterator<Item = &'a str>,
    what: &str,
) -> Result<Vec<&'a str>, String> {
    let known: Vec<&str> = known.collect();
    if let Some(bad) = wanted.iter().find(|w| !known.contains(&w.as_str())) {
        return Err(format!("unknown {what} `{bad}`; known: {}", known.join(", ")));
    }
    Ok(known.into_iter().filter(|k| wanted.is_empty() || wanted.iter().any(|w| w == k)).collect())
}

fn run(cli: Cli) -> Result<(), String> {
    let repo = dunce::canonicalize(repository())
        .map_err(|e| format!("cannot find the repository: {e}"))?;
    let projects_dir = repo.join("benchmarks").join("projects");
    let shapes = generate::shapes(cli.quick);

    if cli.list {
        println!("projects:");
        for name in project::list(&projects_dir)? {
            println!("  {name}");
        }
        for shape in &shapes {
            println!("  {} (generated)", shape.name);
        }
        println!("variants:");
        for v in &VARIANTS {
            println!("  {:<18} {}", v.id, v.summary);
        }
        println!("scenarios:");
        for s in &SCENARIOS {
            println!("  {:<8} {}", s.id, s.title);
        }
        return Ok(());
    }

    let ebe = cli.ebe.clone().unwrap_or_else(|| {
        repo.join("target").join("release").join(format!("ebe{}", std::env::consts::EXE_SUFFIX))
    });
    let ebe = dunce::canonicalize(&ebe).map_err(|_| {
        format!(
            "{} does not exist; build it with `cargo build --release -p ebe` (add `--features llvm` \
             for the LLVM columns) or pass --ebe",
            ebe.display()
        )
    })?;
    let tools = Tools { ebe, cargo: PathBuf::from("cargo") };
    if cli.alloc {
        return run_alloc(&cli, &repo, &tools);
    }
    let variants = pick(&cli.variants, VARIANTS.iter().map(|v| v.id), "variant")?;
    let scenarios = pick(&cli.scenarios, SCENARIOS.iter().map(|s| s.id), "scenario")?;
    let runs = if cli.quick { 1 } else { cli.runs };

    // Every project is copied out of the repository: builds leave nothing behind in it, and
    // the daemon of a copy is not the one an editor has open on the repository.
    let work = std::env::temp_dir().join(format!("ebe-bench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let work = dunce::canonicalize(work).map_err(|e| e.to_string())?;

    let wanted =
        |name: &str| cli.filter.is_empty() || cli.filter.iter().any(|f| name.contains(f.as_str()));
    let mut projects = Vec::new();
    for name in project::list(&projects_dir)? {
        if wanted(&name) {
            let root = work.join(&name);
            project::copy_tree(&projects_dir.join(&name), &root)?;
            projects.push(Project::open(&name, &root, false)?);
        }
    }
    for shape in &shapes {
        if wanted(shape.name) {
            let root = work.join(shape.name);
            generate::write(shape, &root)?;
            projects.push(Project::open(shape.name, &root, true)?);
        }
    }
    if projects.is_empty() {
        return Err("no project matches --filter".into());
    }
    projects.sort_by_key(|p| p.ebe.lines);

    let llvm = tools.has_llvm(&projects[0].ebe.dir)?;
    if !llvm {
        eprintln!("note: this ebe has no LLVM backend; its variants are skipped");
    }
    let status = quiet(Command::new("git").args(["status", "--porcelain"]).current_dir(&repo))
        .unwrap_or_default();
    let meta = Meta {
        date: first_line(Command::new("date").arg("+%Y-%m-%d")),
        cpu: processor(),
        cores: std::thread::available_parallelism().map_or(0, |n| n.get()),
        os: if cfg!(windows) {
            first_line(Command::new("cmd").args(["/C", "ver"])).trim().to_string()
        } else {
            first_line(Command::new("uname").arg("-srm"))
        },
        ebe: first_line(Command::new(&tools.ebe).arg("--version")),
        cargo: first_line(Command::new(&tools.cargo).arg("--version")),
        rustc: first_line(Command::new("rustc").arg("--version")),
        commit: first_line(
            Command::new("git").args(["rev-parse", "--short", "HEAD"]).current_dir(&repo),
        ),
        modified: !status.trim().is_empty(),
        llvm,
        runs,
        budget_seconds: cli.budget,
        quick: cli.quick,
    };

    let mut session =
        Session { tools: &tools, repeat: Repeat { runs, budget: cli.budget }, scenarios, edits: 0 };
    let mut report = Report { meta, projects: Vec::new(), cells: Vec::new() };
    for project in &mut projects {
        let mut entry = ProjectReport {
            name: project.name.clone(),
            generated: project.generated,
            ebe_lines: project.ebe.lines,
            ebe_files: project.ebe.files,
            rust_lines: project.rust.lines,
            rust_files: project.rust.files,
            program_bytes: BTreeMap::new(),
            failures: BTreeMap::new(),
        };
        eprintln!(
            "{}: {} lines of Ebe in {} files, {} lines of Rust in {} files",
            project.name, entry.ebe_lines, entry.ebe_files, entry.rust_lines, entry.rust_files
        );
        for variant in VARIANTS.iter().filter(|v| variants.contains(&v.id) && (llvm || !v.llvm)) {
            match session.measure(project, variant) {
                Ok(measured) => {
                    let mut line = format!("  {:<18}", variant.id);
                    for (scenario, seconds) in measured.samples {
                        line.push_str(&format!(
                            " {scenario} {}",
                            duration(median(&seconds).unwrap_or(0.0))
                        ));
                        report.cells.push(Cell {
                            project: project.name.clone(),
                            variant: variant.id.to_string(),
                            scenario: scenario.to_string(),
                            seconds,
                            stage_counts: measured
                                .stage_counts
                                .iter()
                                .find(|(id, _)| *id == scenario)
                                .map(|(_, counts)| counts.clone())
                                .unwrap_or_default(),
                        });
                    }
                    if let Some(bytes) = measured.program_bytes {
                        entry.program_bytes.insert(variant.id.to_string(), bytes);
                    }
                    eprintln!("{line}");
                }
                Err(why) => {
                    eprintln!("  {:<18} FAILED: {why}", variant.id);
                    entry.failures.insert(variant.id.to_string(), why);
                }
            }
        }
        // Nothing of this project is needed again; stop its daemon before the next one starts.
        tools.reset(Lang::Ebe, &project.ebe.dir)?;
        report.projects.push(entry);
    }

    let out = cli.out.unwrap_or_else(|| repo.join("benchmarks").join("results"));
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let name =
        cli.name.unwrap_or_else(|| format!("{}-{}", report.meta.date, slug(&report.meta.cpu)));
    let json = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    for (extension, text) in [("json", json + "\n"), ("md", report.markdown())] {
        let path = out.join(format!("{name}.{extension}"));
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        println!("wrote {}", path.display());
    }
    if cli.keep {
        println!("kept {}", work.display());
    } else {
        let _ = std::fs::remove_dir_all(&work);
    }
    if report.projects.iter().any(|p| !p.failures.is_empty()) {
        return Err("some measurements failed; see `Not measured` in the report".into());
    }
    Ok(())
}

/// Times the programs of `benchmarks/alloc` with each allocator, and writes the table to the
/// report directory when `--name` or `--out` names one.
fn run_alloc(cli: &Cli, repo: &Path, tools: &Tools) -> Result<(), String> {
    let work = std::env::temp_dir().join(format!("ebe-bench-alloc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    project::copy_tree(&repo.join("benchmarks").join("alloc"), &work)?;
    let runs = if cli.quick { 1 } else { cli.runs };
    let measured = alloc::measure(tools, &work, runs);
    tools.reset(Lang::Ebe, &work)?;
    let _ = std::fs::remove_dir_all(&work);
    let text = alloc::table(&measured?);
    print!("{text}");
    if cli.out.is_some() || cli.name.is_some() {
        let out = cli.out.clone().unwrap_or_else(|| repo.join("benchmarks").join("results"));
        std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        let name = cli.name.clone().unwrap_or_else(|| format!("alloc-{}", slug(&processor())));
        let path = out.join(format!("{name}.md"));
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        println!("wrote {}", path.display());
    }
    Ok(())
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}
