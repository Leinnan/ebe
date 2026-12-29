//! What a release must do on the machine it was built on, run from its staged directory as
//! an install leaves it, with no repository to fall back on: say its version, build and run a
//! program with each backend, and build a program with a vendor package found beside it.

use std::path::Path;
use std::process::{Command, Output};

use crate::util::{self, Result};

const ZSTD_MAIN: &str = r#"use zstd;

fn main() {
    let mut data: Vec<u8> = Vec::new();
    for i in 0..4096 {
        data.push((i % 7) as u8);
    }
    let packed = zstd::compress(data.as_slice(), 3).unwrap();
    let back = zstd::decompress(packed.as_slice(), 8192).unwrap();
    println("round trip: {}", back.as_slice() == data.as_slice() && packed.len() < data.len());
}
"#;

struct Ebe<'a> {
    exe: std::path::PathBuf,
    home: &'a Path,
}

impl Ebe<'_> {
    fn run(&self, dir: &Path, args: &[&str]) -> Result<Output> {
        let mut command = Command::new(&self.exe);
        command
            .args(args)
            .current_dir(dir)
            .env_remove("EBE_VENDOR")
            .env("EBE_HOME", self.home)
            .env("EBE_DAEMON_IDLE_SECS", "120");
        command.output().map_err(|e| format!("cannot run {}: {e}", self.exe.display()))
    }

    /// Run `ebe` and expect it to succeed, printing `expect`.
    fn expect(&self, dir: &Path, args: &[&str], expect: &str) -> Result<String> {
        eprintln!("xtask: smoke: ebe {}", args.join(" "));
        let out = self.run(dir, args)?;
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        if !out.status.success() || !text.contains(expect) {
            return Err(format!(
                "`ebe {}` in {} did not print `{expect}`:\n{text}",
                args.join(" "),
                dir.display()
            ));
        }
        Ok(text)
    }
}

pub fn run(stage: &Path, target: &str, channel: &str, llvm: bool, work: &Path) -> Result<()> {
    util::fresh_dir(work)?;
    let home = work.join("home");
    let ebe = Ebe { exe: stage.join("bin").join(util::exe("ebe", target)), home: &home };
    let result = checks(&ebe, work, channel, llvm);
    // the daemons of the projects made here
    for project in ["hello", "packed"] {
        let dir = work.join(project);
        if dir.join("ebe.toml").is_file() {
            let _ = ebe.run(&dir, &["daemon", "stop", "--all"]);
        }
    }
    result
}

fn checks(ebe: &Ebe, work: &Path, channel: &str, llvm: bool) -> Result<()> {
    let version = ebe.expect(work, &["--version"], "ebe ")?;
    if channel == "nightly" && !version.contains("-nightly") {
        return Err(format!("a nightly says it is `{}`", version.trim()));
    }
    ebe.expect(work, &["new", "hello"], "hello")?;
    let hello = work.join("hello");
    ebe.expect(&hello, &["run"], "Hello")?;
    if llvm {
        ebe.expect(&hello, &["run", "--backend", "llvm"], "Hello")?;
        ebe.expect(&hello, &["run", "--release", "--backend", "llvm"], "Hello")?;
    }
    let doctor = ebe.expect(&hello, &["doctor"], "installed with this `ebe`")?;
    if llvm && !doctor.contains("Cranelift and LLVM") {
        return Err(format!("`ebe doctor` names no LLVM backend:\n{doctor}"));
    }
    // a vendor package with C in it, found beside the executable
    ebe.expect(work, &["new", "packed"], "packed")?;
    let packed = work.join("packed");
    ebe.expect(&packed, &["add", "zstd", "--vendor"], "installed with this `ebe`")?;
    std::fs::write(packed.join("src").join("main.ebe"), ZSTD_MAIN).map_err(|e| e.to_string())?;
    ebe.expect(&packed, &["run"], "round trip: true")?;
    Ok(())
}
