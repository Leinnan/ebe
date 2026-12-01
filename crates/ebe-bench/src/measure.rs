//! Timing a command and summarising repeated timings.

use std::process::{Command, Stdio};
use std::time::Instant;

pub struct Run {
    pub seconds: f64,
    pub stdout: String,
    pub stderr: String,
}

/// Run a command to completion and report how long it took from start to exit.
pub fn timed(cmd: &mut Command) -> Result<Run, String> {
    cmd.stdin(Stdio::null());
    let start = Instant::now();
    let out = cmd.output().map_err(|e| format!("cannot run {cmd:?}: {e}"))?;
    let seconds = start.elapsed().as_secs_f64();
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let tail: Vec<&str> = stderr.lines().rev().take(30).collect();
        let tail: Vec<&str> = tail.into_iter().rev().collect();
        return Err(format!("{cmd:?} failed:\n{}", tail.join("\n")));
    }
    Ok(Run {
        seconds,
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    })
}

/// How often a measurement is repeated.
#[derive(Debug, Clone, Copy)]
pub struct Repeat {
    pub runs: usize,
    /// Once a measurement has three samples and has used this many seconds, it stops early.
    pub budget: f64,
}

impl Repeat {
    /// Collect samples from `one`, which returns the seconds one run took.
    pub fn collect(self, mut one: impl FnMut() -> Result<f64, String>) -> Result<Vec<f64>, String> {
        let mut samples = Vec::new();
        let mut spent = 0.0;
        while samples.len() < self.runs.max(1) {
            let seconds = one()?;
            spent += seconds;
            samples.push(seconds);
            if samples.len() >= 3 && spent > self.budget {
                break;
            }
        }
        Ok(samples)
    }
}

pub fn median(samples: &[f64]) -> Option<f64> {
    if samples.is_empty() {
        return None;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    Some(if sorted.len() % 2 == 1 { sorted[mid] } else { (sorted[mid - 1] + sorted[mid]) / 2.0 })
}

pub fn geometric_mean(values: &[f64]) -> Option<f64> {
    if values.is_empty() || values.iter().any(|v| *v <= 0.0) {
        return None;
    }
    Some((values.iter().map(|v| v.ln()).sum::<f64>() / values.len() as f64).exp())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn median_of_odd_and_even_counts() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), Some(2.5));
        assert_eq!(median(&[]), None);
    }

    #[test]
    fn geometric_mean_of_ratios() {
        let mean = geometric_mean(&[2.0, 8.0]).unwrap();
        assert!((mean - 4.0).abs() < 1e-9);
        assert_eq!(geometric_mean(&[]), None);
    }

    #[test]
    fn a_slow_measurement_stops_after_three_samples() {
        let repeat = Repeat { runs: 7, budget: 1.0 };
        assert_eq!(repeat.collect(|| Ok(0.6)).unwrap().len(), 3);
        assert_eq!(repeat.collect(|| Ok(0.01)).unwrap().len(), 7);
    }
}
