//! The commands that are measured, and how to put a project into a known state for them.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Ebe,
    Rust,
}

impl Lang {
    /// Directory of this language's port inside a benchmark project.
    pub fn dir(self) -> &'static str {
        match self {
            Lang::Ebe => "ebe",
            Lang::Rust => "rust",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Lang::Ebe => "ebe",
            Lang::Rust => "rs",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Build,
    Check,
}

/// One way of building or checking a project.
pub struct Variant {
    pub id: &'static str,
    pub lang: Lang,
    pub action: Action,
    pub args: &'static [&'static str],
    pub env: &'static [(&'static str, &'static str)],
    pub llvm: bool,
    pub summary: &'static str,
}

pub const VARIANTS: [Variant; 9] = [
    Variant {
        id: "ebe-check",
        lang: Lang::Ebe,
        action: Action::Check,
        args: &["check"],
        env: &[],
        llvm: false,
        summary: "`ebe check`",
    },
    Variant {
        id: "cargo-check",
        lang: Lang::Rust,
        action: Action::Check,
        args: &["check", "--offline"],
        env: &[],
        llvm: false,
        summary: "`cargo check`",
    },
    Variant {
        id: "ebe-cranelift",
        lang: Lang::Ebe,
        action: Action::Build,
        args: &["build"],
        env: &[],
        llvm: false,
        summary: "`ebe build`, the default: Cranelift, with debug info",
    },
    Variant {
        id: "ebe-cranelift-nodebug",
        lang: Lang::Ebe,
        action: Action::Build,
        args: &["build"],
        env: &[("EBE_DEBUG_INFO", "0")],
        llvm: false,
        summary: "`ebe build` with `EBE_DEBUG_INFO=0`: Cranelift without debug info",
    },
    Variant {
        id: "ebe-llvm-dev",
        lang: Lang::Ebe,
        action: Action::Build,
        args: &["build", "--backend", "llvm"],
        env: &[],
        llvm: true,
        summary: "`ebe build --backend llvm`: LLVM without optimisation",
    },
    Variant {
        id: "cargo-dev-nodebug",
        lang: Lang::Rust,
        action: Action::Build,
        args: &["build", "--offline"],
        env: &[("CARGO_PROFILE_DEV_DEBUG", "0")],
        llvm: false,
        summary: "`cargo build` with `CARGO_PROFILE_DEV_DEBUG=0`: no debug info",
    },
    Variant {
        id: "cargo-dev",
        lang: Lang::Rust,
        action: Action::Build,
        args: &["build", "--offline"],
        env: &[],
        llvm: false,
        summary: "`cargo build` with its stock profile",
    },
    Variant {
        id: "ebe-llvm-release",
        lang: Lang::Ebe,
        action: Action::Build,
        args: &["build", "--release", "--backend", "llvm"],
        env: &[],
        llvm: true,
        summary: "`ebe build --release --backend llvm`: LLVM O3",
    },
    Variant {
        id: "cargo-release",
        lang: Lang::Rust,
        action: Action::Build,
        args: &["build", "--offline", "--release"],
        env: &[],
        llvm: false,
        summary: "`cargo build --release`",
    },
];

/// Which Ebe variant is set against which cargo variant, with a short name for the pairing.
pub const PAIRS: [(&str, &str, &str); 5] = [
    ("ebe-check", "cargo-check", "check"),
    ("ebe-cranelift-nodebug", "cargo-dev-nodebug", "Cranelift nodebug : dev-nodebug"),
    ("ebe-cranelift", "cargo-dev", "Cranelift : dev"),
    ("ebe-llvm-dev", "cargo-dev-nodebug", "LLVM dev : dev-nodebug"),
    ("ebe-llvm-release", "cargo-release", "LLVM release : release"),
];

pub fn variant(id: &str) -> Option<&'static Variant> {
    VARIANTS.iter().find(|v| v.id == id)
}

/// Name of the executable every benchmark project builds.
pub const PROGRAM: &str = "app";

pub struct Tools {
    pub ebe: PathBuf,
    pub cargo: PathBuf,
}

impl Tools {
    fn ebe(&self, dir: &Path, args: &[&str]) -> Command {
        let mut cmd = Command::new(&self.ebe);
        cmd.args(args).current_dir(dir);
        // A daemon left behind by an interrupted run goes away by itself soon after.
        cmd.env("EBE_DAEMON_IDLE_SECS", "300");
        // Measure the compiler, not the machine-wide cache across repeated cold builds.
        cmd.env("EBE_SHARED_CACHE", "0");
        cmd
    }

    fn cargo(&self, dir: &Path, args: &[&str]) -> Command {
        let mut cmd = Command::new(&self.cargo);
        cmd.args(args).current_dir(dir);
        // Measure the compiler, not a compilation cache or settings of the calling shell.
        cmd.env("RUSTC_WRAPPER", "").env("CARGO_BUILD_RUSTC_WRAPPER", "");
        for name in
            ["CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS"]
        {
            cmd.env_remove(name);
        }
        // Integer arithmetic wraps in Ebe; make the Rust ports the same program.
        cmd.env("CARGO_PROFILE_DEV_OVERFLOW_CHECKS", "false");
        cmd.env("CARGO_TERM_COLOR", "never");
        // Ebe gives the main thread of a Windows program 8 MiB, as Linux does; Rust's would
        // have 1 MiB, which the recursion of a debug build overflows.
        if cfg!(windows) {
            cmd.env("RUSTFLAGS", "-C link-arg=/STACK:8388608");
        }
        cmd
    }

    /// The command a variant stands for, ready to run in a project directory.
    pub fn command(&self, variant: &Variant, dir: &Path) -> Command {
        let mut cmd = match variant.lang {
            Lang::Ebe => self.ebe(dir, variant.args),
            Lang::Rust => self.cargo(dir, variant.args),
        };
        for (name, value) in variant.env {
            cmd.env(name, value);
        }
        cmd
    }

    /// Forget everything a tool has produced for a project: no build output, no cache and,
    /// for Ebe, no daemon.
    pub fn reset(&self, lang: Lang, dir: &Path) -> Result<(), String> {
        match lang {
            Lang::Ebe => {
                quiet(&mut self.ebe(dir, &["clean"]))?;
                let deadline = Instant::now() + Duration::from_secs(10);
                while daemon_process_exists(dir) && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Ok(())
            }
            Lang::Rust => {
                let target = dir.join("target");
                if target.exists() {
                    std::fs::remove_dir_all(&target)
                        .map_err(|e| format!("cannot remove {}: {e}", target.display()))?;
                }
                Ok(())
            }
        }
    }

    /// Stop a project's daemon and keep what it wrote to disk.
    pub fn stop_daemon(&self, dir: &Path) -> Result<(), String> {
        quiet(&mut self.ebe(dir, &["daemon", "stop"]))?;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let status = quiet(&mut self.ebe(dir, &["daemon", "status"]))?;
            if status.contains("No daemon is running") && !daemon_process_exists(dir) {
                return Ok(());
            }
            if Instant::now() > deadline {
                return Err(format!("the daemon for {} did not stop", dir.display()));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Where a successful build put the program.
    pub fn executable(
        &self,
        variant: &Variant,
        dir: &Path,
        stdout: &str,
    ) -> Result<PathBuf, String> {
        let path = match variant.lang {
            Lang::Ebe => {
                let built = stdout
                    .lines()
                    .find_map(|line| line.strip_prefix("Built "))
                    .ok_or_else(|| format!("`ebe build` did not say what it built:\n{stdout}"))?;
                dir.join(built.trim())
            }
            Lang::Rust => {
                let profile = if variant.args.contains(&"--release") { "release" } else { "debug" };
                dir.join("target")
                    .join(profile)
                    .join(format!("{PROGRAM}{}", std::env::consts::EXE_SUFFIX))
            }
        };
        if path.is_file() { Ok(path) } else { Err(format!("{} was not produced", path.display())) }
    }

    /// Whether the `ebe` binary was built with its LLVM backend.
    pub fn has_llvm(&self, dir: &Path) -> Result<bool, String> {
        let variant = variant("ebe-llvm-dev").expect("known variant");
        let out = self
            .command(variant, dir)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("cannot run {}: {e}", self.ebe.display()))?;
        let text = String::from_utf8_lossy(&out.stderr);
        let available = out.status.success();
        self.reset(Lang::Ebe, dir)?;
        if available || text.contains("LLVM backend is unavailable") {
            Ok(available)
        } else {
            Err(format!("probing the LLVM backend failed:\n{text}"))
        }
    }
}

/// Whether the daemon of a project is still a process. A daemon stops answering before it
/// has closed its cache, and a daemon started in that moment cannot open the cache.
fn daemon_process_exists(dir: &Path) -> bool {
    let mut pattern = String::from("daemon start --root ");
    for c in dir.to_string_lossy().chars() {
        if !c.is_ascii_alphanumeric() && c != '/' {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern.push('$');
    // without `pgrep` there is no way to tell; the build that follows then takes its chances
    Command::new("pgrep").args(["-f", &pattern]).output().is_ok_and(|out| out.status.success())
}

/// Run a helper command that is not measured and return what it printed.
pub fn quiet(cmd: &mut Command) -> Result<String, String> {
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| format!("cannot run {cmd:?}: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "{cmd:?} failed:\n{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}
