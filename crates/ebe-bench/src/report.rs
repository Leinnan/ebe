//! The result of a run, as data and as a page to read.

use std::collections::BTreeMap;
use std::fmt::Write;

use serde::{Deserialize, Serialize};

use crate::measure::{geometric_mean, median};
use crate::scenario::{SCENARIOS, applies};
use crate::tool::{Action, Lang, PAIRS, VARIANTS};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Meta {
    pub date: String,
    pub cpu: String,
    pub cores: usize,
    pub os: String,
    pub ebe: String,
    pub cargo: String,
    pub rustc: String,
    /// Commit of the Ebe repository the compiler and the projects come from.
    pub commit: String,
    /// Whether the checkout had changes that are not in that commit.
    pub modified: bool,
    pub llvm: bool,
    pub runs: usize,
    pub budget_seconds: f64,
    pub quick: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectReport {
    pub name: String,
    pub generated: bool,
    pub ebe_lines: usize,
    pub ebe_files: usize,
    pub rust_lines: usize,
    pub rust_files: usize,
    /// Size of the built program, by variant.
    pub program_bytes: BTreeMap<String, u64>,
    /// Why a variant could not be measured, by variant.
    pub failures: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct StageCounts {
    pub checked: u32,
    pub objects: u32,
    pub instances: u32,
}

impl StageCounts {
    pub(crate) fn from_timings(stderr: &str) -> Option<Self> {
        let counts = stderr.lines().find_map(|line| line.strip_prefix("stage counts: "))?;
        let mut fields = counts.split_whitespace();
        let mut count = |prefix| fields.next()?.strip_prefix(prefix)?.parse().ok();
        Some(Self {
            checked: count("checked=")?,
            objects: count("objects=")?,
            instances: count("instances=")?,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cell {
    pub project: String,
    pub variant: String,
    pub scenario: String,
    /// Wall-clock seconds of every run.
    pub seconds: Vec<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stage_counts: Vec<StageCounts>,
}

/// Cargo's time divided by Ebe's for one pairing of variants.
pub struct Speedup {
    pub pairing: &'static str,
    /// One entry per project of the report; `None` where either side was not measured.
    pub per_project: Vec<Option<f64>>,
    /// Geometric mean over the projects that have a value.
    pub mean: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub meta: Meta,
    pub projects: Vec<ProjectReport>,
    pub cells: Vec<Cell>,
}

/// A duration with three significant digits: `8.31 ms`, `412 ms`, `3.42 s`.
pub fn duration(seconds: f64) -> String {
    let ms = seconds * 1000.0;
    if ms < 10.0 {
        format!("{ms:.2} ms")
    } else if ms < 100.0 {
        format!("{ms:.1} ms")
    } else if ms < 1000.0 {
        format!("{ms:.0} ms")
    } else if seconds < 100.0 {
        format!("{seconds:.2} s")
    } else {
        format!("{seconds:.0} s")
    }
}

fn ratio(value: f64) -> String {
    if value >= 100.0 {
        format!("{value:.0}×")
    } else if value >= 10.0 {
        format!("{value:.1}×")
    } else {
        format!("{value:.2}×")
    }
}

fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn table(out: &mut String, header: &[String], rows: &[Vec<String>]) {
    let _ = writeln!(out, "| {} |", header.join(" | "));
    let rule: Vec<&str> =
        header.iter().enumerate().map(|(i, _)| if i == 0 { "---" } else { "---:" }).collect();
    let _ = writeln!(out, "| {} |", rule.join(" | "));
    for row in rows {
        let _ = writeln!(out, "| {} |", row.join(" | "));
    }
    out.push('\n');
}

impl Report {
    /// Median seconds of one measurement.
    pub fn median(&self, project: &str, variant: &str, scenario: &str) -> Option<f64> {
        self.cells
            .iter()
            .find(|c| c.project == project && c.variant == variant && c.scenario == scenario)
            .and_then(|c| median(&c.seconds))
    }

    fn has(&self, variant: &str) -> bool {
        self.cells.iter().any(|c| c.variant == variant)
    }

    /// How many times longer cargo takes than Ebe, for every pairing that was measured in a
    /// scenario.
    pub fn speedups(&self, scenario: &str) -> Vec<Speedup> {
        let mut out = Vec::new();
        for (ebe, cargo, name) in PAIRS {
            let per_project: Vec<Option<f64>> = self
                .projects
                .iter()
                .map(|p| {
                    let ebe = self.median(&p.name, ebe, scenario)?;
                    let cargo = self.median(&p.name, cargo, scenario)?;
                    (ebe > 0.0).then_some(cargo / ebe)
                })
                .collect();
            let known: Vec<f64> = per_project.iter().flatten().copied().collect();
            if !known.is_empty() {
                out.push(Speedup { pairing: name, per_project, mean: geometric_mean(&known) });
            }
        }
        out
    }

    pub fn markdown(&self) -> String {
        let m = &self.meta;
        let mut out = String::new();
        let _ = writeln!(out, "# Compile times: Ebe next to Rust, {}\n", m.date);
        let _ = writeln!(
            out,
            "Wall-clock time of each command from start to exit, as the median of up to {} runs{}. \
             How the numbers are made and what they do not show is in \
             [the benchmark README](../README.md).\n",
            m.runs,
            if m.quick { " (a quick run: treat the numbers as a smoke test)" } else { "" },
        );
        let _ = writeln!(out, "- Machine: {}, {} cores, {}", m.cpu, m.cores, m.os);
        let _ = writeln!(
            out,
            "- Ebe: {} at commit `{}`{}, LLVM backend {}",
            m.ebe,
            m.commit,
            if m.modified { " with uncommitted changes" } else { "" },
            if m.llvm { "included" } else { "not built in, so its columns are missing" },
        );
        let _ = writeln!(out, "- Rust: {}, {}\n", m.rustc, m.cargo);

        let _ = writeln!(out, "## Variants\n");
        for v in VARIANTS.iter().filter(|v| self.has(v.id)) {
            let _ = writeln!(out, "- `{}`: {}", v.id, v.summary);
        }
        out.push('\n');

        let _ = writeln!(out, "## Projects\n");
        let header =
            ["Project", "Ebe lines", "Ebe files", "Rust lines", "Rust files"].map(String::from);
        let rows: Vec<Vec<String>> = self
            .projects
            .iter()
            .map(|p| {
                vec![
                    format!("`{}`", p.name),
                    thousands(p.ebe_lines as u64),
                    thousands(p.ebe_files as u64),
                    thousands(p.rust_lines as u64),
                    thousands(p.rust_files as u64),
                ]
            })
            .collect();
        table(&mut out, &header, &rows);
        let _ = writeln!(
            out,
            "Lines are counted without blank lines. Projects named `gen-…` are generated.\n"
        );

        for scenario in &SCENARIOS {
            let variants: Vec<_> =
                VARIANTS.iter().filter(|v| applies(scenario.id, v) && self.has(v.id)).collect();
            if !self.cells.iter().any(|c| c.scenario == scenario.id) {
                continue;
            }
            let _ = writeln!(out, "## {}\n\n{}\n", scenario.title, scenario.summary);
            let mut header = vec!["Project".to_string()];
            header.extend(variants.iter().map(|v| format!("`{}`", v.id)));
            let rows: Vec<Vec<String>> = self
                .projects
                .iter()
                .map(|p| {
                    let mut row = vec![format!("`{}`", p.name)];
                    for v in &variants {
                        row.push(
                            self.median(&p.name, v.id, scenario.id)
                                .map_or("–".to_string(), duration),
                        );
                    }
                    row
                })
                .collect();
            table(&mut out, &header, &rows);

            let counts: Vec<_> = self
                .cells
                .iter()
                .filter(|cell| cell.scenario == scenario.id && !cell.stage_counts.is_empty())
                .map(|cell| {
                    let median_count = |field: fn(&StageCounts) -> u32| {
                        median(
                            &cell
                                .stage_counts
                                .iter()
                                .map(|counts| f64::from(field(counts)))
                                .collect::<Vec<_>>(),
                        )
                        .unwrap_or_default()
                        .to_string()
                    };
                    vec![
                        format!("`{}`", cell.project),
                        format!("`{}`", cell.variant),
                        median_count(|c| c.checked),
                        median_count(|c| c.objects + c.instances),
                    ]
                })
                .collect();
            if !counts.is_empty() {
                let _ = writeln!(
                    out,
                    "Median Ebe compiler work per measured build. Objects include generated shards.\n"
                );
                let header = ["Project", "Variant", "Files checked", "Objects regenerated"]
                    .map(str::to_string);
                table(&mut out, &header, &counts);
            }

            let speedups = self.speedups(scenario.id);
            if speedups.is_empty() {
                continue;
            }
            let _ = writeln!(
                out,
                "Cargo's time divided by Ebe's: above 1× Ebe is faster, below 1× cargo is.\n"
            );
            let mut header = vec!["Project".to_string()];
            header.extend(speedups.iter().map(|s| s.pairing.to_string()));
            let mut rows: Vec<Vec<String>> = self
                .projects
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let mut row = vec![format!("`{}`", p.name)];
                    row.extend(
                        speedups.iter().map(|s| s.per_project[i].map_or("–".to_string(), ratio)),
                    );
                    row
                })
                .collect();
            let mut mean = vec!["**geometric mean**".to_string()];
            mean.extend(
                speedups
                    .iter()
                    .map(|s| s.mean.map_or("–".to_string(), |g| format!("**{}**", ratio(g)))),
            );
            rows.push(mean);
            table(&mut out, &header, &rows);
        }

        // Lines per second only mean something for a build that compiles every line.
        let builds: Vec<_> = VARIANTS
            .iter()
            .filter(|v| self.cells.iter().any(|c| c.variant == v.id && c.scenario == "cold"))
            .collect();
        if !builds.is_empty() {
            let _ = writeln!(out, "## Cold throughput\n");
            let _ = writeln!(
                out,
                "Source lines of the project per second of a cold run. Small projects are \
                 dominated by fixed costs, so read this for the large ones.\n"
            );
            let mut header = vec!["Project".to_string()];
            header.extend(builds.iter().map(|v| format!("`{}`", v.id)));
            let rows: Vec<Vec<String>> = self
                .projects
                .iter()
                .map(|p| {
                    let mut row = vec![format!("`{}`", p.name)];
                    for v in &builds {
                        let lines = if v.lang == Lang::Ebe { p.ebe_lines } else { p.rust_lines };
                        let cell = self
                            .median(&p.name, v.id, "cold")
                            .filter(|s| *s > 0.0)
                            .map_or("–".to_string(), |s| {
                                thousands((lines as f64 / s).round() as u64)
                            });
                        row.push(cell);
                    }
                    row
                })
                .collect();
            table(&mut out, &header, &rows);
        }

        let sized: Vec<_> = VARIANTS
            .iter()
            .filter(|v| {
                v.action == Action::Build
                    && self.projects.iter().any(|p| p.program_bytes.contains_key(v.id))
            })
            .collect();
        if !sized.is_empty() {
            let _ = writeln!(out, "## Size of the program\n");
            let mut header = vec!["Project".to_string()];
            header.extend(sized.iter().map(|v| format!("`{}`", v.id)));
            let rows: Vec<Vec<String>> = self
                .projects
                .iter()
                .map(|p| {
                    let mut row = vec![format!("`{}`", p.name)];
                    for v in &sized {
                        row.push(p.program_bytes.get(v.id).map_or("–".to_string(), |b| {
                            format!("{} KiB", thousands(b.div_ceil(1024)))
                        }));
                    }
                    row
                })
                .collect();
            table(&mut out, &header, &rows);
        }

        if self.projects.iter().any(|p| !p.failures.is_empty()) {
            let _ = writeln!(out, "## Not measured\n");
            for p in &self.projects {
                for (variant, why) in &p.failures {
                    let first = why.lines().next().unwrap_or_default();
                    let _ = writeln!(out, "- `{}` with `{variant}`: {first}", p.name);
                }
            }
            out.push('\n');
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report() -> Report {
        let cell = |variant: &str, scenario: &str, seconds: &[f64]| Cell {
            project: "hello".into(),
            variant: variant.into(),
            scenario: scenario.into(),
            seconds: seconds.to_vec(),
            stage_counts: Vec::new(),
        };
        Report {
            meta: Meta {
                date: "2026-01-01".into(),
                cpu: "cpu".into(),
                cores: 8,
                os: "os".into(),
                ebe: "ebe 0.1.0".into(),
                cargo: "cargo 1".into(),
                rustc: "rustc 1".into(),
                commit: "abc".into(),
                modified: false,
                llvm: false,
                runs: 3,
                budget_seconds: 60.0,
                quick: false,
            },
            projects: vec![ProjectReport {
                name: "hello".into(),
                generated: false,
                ebe_lines: 100,
                ebe_files: 1,
                rust_lines: 110,
                rust_files: 1,
                program_bytes: BTreeMap::from([("ebe-cranelift".to_string(), 40_000)]),
                failures: BTreeMap::from([(
                    "cargo-release".to_string(),
                    "it broke\nlong story".to_string(),
                )]),
            }],
            cells: vec![
                cell("ebe-cranelift", "cold", &[0.5, 0.4, 0.6]),
                cell("cargo-dev", "cold", &[1.0, 1.0, 1.0]),
                cell("cargo-dev-nodebug", "cold", &[0.25]),
                cell("ebe-cranelift-nodebug", "cold", &[0.5]),
            ],
        }
    }

    #[test]
    fn durations_keep_three_digits() {
        assert_eq!(duration(0.00831), "8.31 ms");
        assert_eq!(duration(0.0456), "45.6 ms");
        assert_eq!(duration(0.412), "412 ms");
        assert_eq!(duration(3.417), "3.42 s");
        assert_eq!(duration(125.2), "125 s");
        assert_eq!(thousands(1234567), "1,234,567");
    }

    #[test]
    fn speedup_is_cargo_time_over_ebe_time() {
        let report = report();
        let speedups = report.speedups("cold");
        let names: Vec<_> = speedups.iter().map(|s| s.pairing).collect();
        assert_eq!(names, ["Cranelift nodebug : dev-nodebug", "Cranelift : dev"]);
        assert_eq!(speedups[0].per_project, [Some(0.5)]);
        assert_eq!(speedups[1].per_project, [Some(2.0)]);
        assert!((speedups[1].mean.unwrap() - 2.0).abs() < 1e-9);
        assert!(report.speedups("noop").is_empty());
    }

    #[test]
    fn the_page_shows_medians_sizes_and_failures() {
        let page = report().markdown();
        assert!(page.contains("| `hello` | 500 ms | 500 ms | 250 ms | 1.00 s |"), "{page}");
        assert!(page.contains("| `hello` | 0.50× | 2.00× |"), "{page}");
        assert!(page.contains("| `hello` | 40 KiB |"), "{page}");
        assert!(page.contains("- `hello` with `cargo-release`: it broke\n"), "{page}");
        assert!(!page.contains("## Nothing changed"), "{page}");
    }
}
