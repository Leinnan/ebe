//! What the debug allocator of a development build costs: the programs of `benchmarks/alloc`
//! timed with C's allocator (`EBE_ALLOC=system`), with the debug allocator, and with guard
//! pages on some blocks (`EBE_ALLOC=guard-sample`).

use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

use crate::measure::{median, timed};
use crate::report::duration;
use crate::tool::{Tools, variant};

/// The first argument of the program, and what it does.
pub const PROGRAMS: [(&str, &str); 3] = [
    ("format", "200,000 strings formatted and dropped"),
    ("box", "1,000,000 boxes, one for each round of a loop"),
    ("live", "300,000 strings kept to the end"),
];

/// The values of `EBE_ALLOC` that are compared.
pub const ALLOCATORS: [&str; 3] = ["system", "debug", "guard-sample"];

/// The seconds of each run of one program, for each of [ALLOCATORS].
pub struct Samples {
    pub program: &'static str,
    pub seconds: [Vec<f64>; 3],
}

impl Samples {
    fn median(&self, allocator: usize) -> f64 {
        median(&self.seconds[allocator]).unwrap_or(0.0)
    }
}

/// Builds the project in `dir` as a development build and runs each program `runs` times with
/// each allocator. The allocators take turns, so that load on the machine falls on all alike.
pub fn measure(tools: &Tools, dir: &Path, runs: usize) -> Result<Vec<Samples>, String> {
    let build = variant("ebe-cranelift").expect("known variant");
    let built = timed(&mut tools.command(build, dir))?;
    let program = tools.executable(build, dir, &built.stdout)?;
    let mut all = Vec::new();
    for (name, _) in PROGRAMS {
        let mut samples = Samples { program: name, seconds: Default::default() };
        let mut printed: Option<String> = None;
        for _ in 0..runs.max(1) {
            for (i, allocator) in ALLOCATORS.iter().enumerate() {
                let mut command = Command::new(&program);
                command.arg(name).env("EBE_ALLOC", allocator);
                // settings of the calling shell that change what is measured
                for setting in ["EBE_LEAKS", "EBE_ALLOC_SAMPLE", "EBE_ALLOC_SEED", "EBE_HEAP_EVERY"]
                {
                    command.env_remove(setting);
                }
                let run = timed(&mut command)?;
                if printed.get_or_insert_with(|| run.stdout.clone()) != &run.stdout {
                    return Err(format!(
                        "`{name}` printed something else with EBE_ALLOC={allocator}"
                    ));
                }
                samples.seconds[i].push(run.seconds);
            }
        }
        all.push(samples);
    }
    Ok(all)
}

/// The Markdown table of the medians, with the two ratios.
pub fn table(all: &[Samples]) -> String {
    let mut out = String::from(
        "| Program | `system` | `debug` | `guard-sample` | debug / system | guard-sample / debug |\n\
         |---|---:|---:|---:|---:|---:|\n",
    );
    for samples in all {
        let (system, debug, sampled) = (samples.median(0), samples.median(1), samples.median(2));
        let _ = writeln!(
            out,
            "| `{}` | {} | {} | {} | {:.1}× | {:.1}× |",
            samples.program,
            duration(system),
            duration(debug),
            duration(sampled),
            debug / system,
            sampled / debug,
        );
    }
    out
}
