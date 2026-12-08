//! Puts the commit the compiler is built from into `ebe --version`: `ebe 0.1.0 (3f2c1a9b0d4e
//! 2026-12-01)`. A build outside a git checkout, or without `git`, says only the version;
//! `EBE_COMMIT` set while building stands in for git (for packagers). `EBE_CHANNEL=nightly`
//! (set by `cargo xtask dist`) makes it `ebe 0.1.0-nightly (...)`.

use std::path::PathBuf;
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn main() {
    println!("cargo:rerun-if-env-changed=EBE_COMMIT");
    let commit = std::env::var("EBE_COMMIT").ok().filter(|c| !c.is_empty()).or_else(|| {
        let hash = git(&["rev-parse", "--short=12", "HEAD"])?;
        let date = git(&["log", "-1", "--format=%cs", "HEAD"]).unwrap_or_default();
        // build again when HEAD moves: it names a branch, whose ref file moves on commit, or a
        // commit; packed refs hold a branch that has not moved since it was packed
        for path in ["HEAD", "packed-refs"] {
            if let Some(file) = git(&["rev-parse", "--git-path", path]) {
                println!("cargo:rerun-if-changed={}", PathBuf::from(file).display());
            }
        }
        if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"])
            && let Some(file) = git(&["rev-parse", "--git-path", &branch])
        {
            println!("cargo:rerun-if-changed={}", PathBuf::from(file).display());
        }
        Some(if date.is_empty() { hash } else { format!("{hash} {date}") })
    });
    // the commit alone, for `ebe doctor` to compare with the toolchain it is installed with
    let hash = commit.as_deref().and_then(|c| c.split_whitespace().next()).unwrap_or_default();
    println!("cargo:rustc-env=EBE_COMMIT_HASH={hash}");
    // a release names its channel: `0.1.0-nightly`; `dev` and unset change nothing
    println!("cargo:rerun-if-env-changed=EBE_CHANNEL");
    let mut version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    match std::env::var("EBE_CHANNEL").as_deref() {
        Ok("nightly") => version.push_str("-nightly"),
        Ok("" | "dev" | "stable") | Err(_) => {}
        Ok(other) => panic!("EBE_CHANNEL is `nightly`, `stable` or `dev`, not `{other}`"),
    }
    let full = match commit {
        Some(commit) => format!("{version} ({commit})"),
        None => version,
    };
    println!("cargo:rustc-env=EBE_VERSION={full}");
}
