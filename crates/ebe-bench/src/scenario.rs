//! The situations a build or a check is measured in.

use std::process::{Command, Stdio};

use crate::measure::{Repeat, timed};
use crate::project::Project;
use crate::report::StageCounts;
use crate::tool::{Action, Lang, Tools, Variant};

pub struct Scenario {
    pub id: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
}

pub const SCENARIOS: [Scenario; 6] = [
    Scenario {
        id: "cold",
        title: "Cold",
        summary: "Nothing is cached: no `.ebe/` directory and no running daemon for Ebe, no \
                  `target/` directory for cargo.",
    },
    Scenario {
        id: "noop",
        title: "Nothing changed",
        summary: "The project is fully built and the command runs again.",
    },
    Scenario {
        id: "restart",
        title: "Nothing changed, daemon restarted",
        summary: "Ebe only. The project is fully built, the daemon is stopped and its cache on \
                  disk is kept: the first build after opening a project again.",
    },
    Scenario {
        id: "body",
        title: "One function body edited",
        summary: "The project is fully built, then a number inside one function changes.",
    },
    Scenario {
        id: "api",
        title: "A public function added",
        summary: "The project is fully built, then an unused public function is added to a package \
                  that others import.",
    },
    Scenario {
        id: "api-used",
        title: "A called public function changed",
        summary: "In the gen-wide projects, the length of the array returned by a function called across packages \
                  changes on each run. Call sites and program output stay the same.",
    },
];

/// Whether a scenario is measured for a variant. Checks are measured from cold and after a
/// body edit; only Ebe has a daemon to restart.
pub fn applies(scenario: &str, variant: &Variant) -> bool {
    match scenario {
        "cold" | "body" => true,
        "noop" | "api" | "api-used" => variant.action == Action::Build,
        "restart" => variant.action == Action::Build && variant.lang == Lang::Ebe,
        _ => false,
    }
}

pub struct Measured {
    /// Seconds per run, by scenario.
    pub samples: Vec<(&'static str, Vec<f64>)>,
    pub stage_counts: Vec<(&'static str, Vec<StageCounts>)>,
    /// Size of the program a build produced.
    pub program_bytes: Option<u64>,
}

pub struct Session<'a> {
    pub tools: &'a Tools,
    pub repeat: Repeat,
    /// Scenarios to record; the others still happen when a later one needs their result.
    pub scenarios: Vec<&'static str>,
    /// Number of the next source edit, so that no two edits are the same.
    pub edits: u64,
}

impl Session<'_> {
    fn wants(&self, scenario: &str, variant: &Variant) -> bool {
        self.scenarios.contains(&scenario) && applies(scenario, variant)
    }

    fn next_edit(&mut self) -> u64 {
        self.edits += 1;
        self.edits
    }

    /// Measure every wanted scenario of one variant on one project, and leave nothing behind.
    pub fn measure(
        &mut self,
        project: &mut Project,
        variant: &Variant,
    ) -> Result<Measured, String> {
        let result = self.measure_inner(project, variant);
        let dir = project.side(variant.lang).dir.clone();
        let restored = project.side(variant.lang).restore();
        let cleaned = self.tools.reset(variant.lang, &dir);
        let measured = result?;
        restored?;
        cleaned?;
        Ok(measured)
    }

    fn measure_inner(
        &mut self,
        project: &mut Project,
        variant: &Variant,
    ) -> Result<Measured, String> {
        let tools = self.tools;
        let repeat = self.repeat;
        let dir = project.side(variant.lang).dir.clone();
        let run = || timed(&mut tools.command(variant, &dir));
        let run_api = || {
            let mut command = tools.command(variant, &dir);
            if variant.lang == Lang::Ebe {
                command.arg("--timings");
            }
            timed(&mut command)
        };
        let mut samples = Vec::new();
        let mut stage_counts = Vec::new();
        project.side(variant.lang).restore()?;

        // Cold. Even when it is not recorded it is the way to a fully built project.
        let mut built = String::new();
        let cold =
            if self.wants("cold", variant) { repeat } else { Repeat { runs: 1, budget: 0.0 } };
        let cold_samples = cold.collect(|| {
            tools.reset(variant.lang, &dir)?;
            let run = run()?;
            built = run.stdout;
            Ok(run.seconds)
        })?;
        if self.wants("cold", variant) {
            samples.push(("cold", cold_samples));
        }

        // The program must be the one the project describes before its build times count.
        let mut program = None;
        let mut program_bytes = None;
        if variant.action == Action::Build {
            let path = tools.executable(variant, &dir, &built)?;
            program_bytes = std::fs::metadata(&path).ok().map(|m| m.len());
            let printed = output_of(&path)?;
            match &project.expected {
                Some(expected) if *expected != printed => {
                    return Err(format!(
                        "the program printed something else than expected:\n--- expected\n{expected}--- printed\n{printed}"
                    ));
                }
                Some(_) => {}
                None => project.expected = Some(printed),
            }
            program = Some(path);
        }

        if self.wants("noop", variant) {
            samples.push(("noop", repeat.collect(|| Ok(run()?.seconds))?));
        }

        if self.wants("restart", variant) {
            let restart = repeat.collect(|| {
                tools.stop_daemon(&dir)?;
                Ok(run()?.seconds)
            })?;
            samples.push(("restart", restart));
        }

        if self.wants("body", variant) {
            // One edit that is not recorded: the first rebuild after a cold build may still
            // be writing caches, and it proves the edit reaches the program.
            let n = self.next_edit();
            project.side(variant.lang).edit_body(n)?;
            run()?;
            if let Some(path) = &program
                && Some(output_of(path)?) == project.expected
            {
                return Err(
                    "editing the marked function body did not change what the program prints"
                        .into(),
                );
            }
            let body = repeat.collect(|| {
                let n = self.next_edit();
                project.side(variant.lang).edit_body(n)?;
                Ok(run()?.seconds)
            })?;
            samples.push(("body", body));
        }

        if self.wants("api", variant) {
            project.side(variant.lang).restore()?;
            run()?;
            let n = self.next_edit();
            project.side(variant.lang).edit_api(n)?;
            run()?;
            let mut counts = Vec::new();
            let api = repeat.collect(|| {
                let n = self.next_edit();
                project.side(variant.lang).edit_api(n)?;
                let run = run_api()?;
                counts.extend(StageCounts::from_timings(&run.stderr));
                Ok(run.seconds)
            })?;
            samples.push(("api", api));
            stage_counts.push(("api", counts));
        }

        let side = project.side(variant.lang);
        if self.wants("api-used", variant) && side.has_used_api() {
            side.restore()?;
            run()?;
            // Warm the path with one signature change before measuring it.
            let mut length = 2;
            side.edit_used_api(length)?;
            run()?;
            if let Some(path) = &program
                && Some(output_of(path)?) != project.expected
            {
                return Err(
                    "editing the called public function changed what the program prints".into()
                );
            }
            let mut counts = Vec::new();
            let api = repeat.collect(|| {
                length += 1;
                side.edit_used_api(length)?;
                let run = run_api()?;
                counts.extend(StageCounts::from_timings(&run.stderr));
                Ok(run.seconds)
            })?;
            samples.push(("api-used", api));
            stage_counts.push(("api-used", counts));
        }

        Ok(Measured { samples, stage_counts, program_bytes })
    }
}

/// What a program prints when it is run without arguments.
pub fn output_of(program: &std::path::Path) -> Result<String, String> {
    let out = Command::new(program)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run {}: {e}", program.display()))?;
    if !out.status.success() {
        return Err(format!(
            "{} failed: {}\n{}",
            program.display(),
            out.status,
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}
