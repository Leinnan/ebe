//! Release tooling for Ebe, run as `cargo xtask <command>` (see docs/distribution.md). The
//! workflows on GitHub call these commands and nothing else, so a release can be made and
//! checked on any machine the same way.

mod archive;
mod demos;
mod dist;
mod inspect;
mod licenses;
mod llvm;
mod smoke;
mod util;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "cargo xtask", about = "Builds and checks the archives of an Ebe release")]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Build `ebe` for a release and pack it with the vendor packages and licences
    Dist {
        /// The Rust target to build for; this machine's when not given
        #[arg(long)]
        target: Option<String>,
        /// `nightly`, `stable` or `dev`: what `ebe --version` says it is
        #[arg(long, default_value = "dev")]
        channel: String,
        /// Link the LLVM installed at this prefix (static libraries only)
        #[arg(long, value_name = "PREFIX", conflicts_with_all = ["llvm_release", "no_llvm"])]
        llvm: Option<PathBuf>,
        /// Link the LLVM toolchain of this GitHub release (`toolchain-llvm-22.1`)
        #[arg(long, value_name = "TAG", conflicts_with = "no_llvm")]
        llvm_release: Option<String>,
        /// Build without LLVM: Cranelift only, no browser or phone targets
        #[arg(long)]
        no_llvm: bool,
        /// Where the staged directory and the archive go
        #[arg(long, default_value = "target/xtask/dist")]
        out: PathBuf,
        /// Without `cargo about`, write the archive with no notices of the Rust crates (never
        /// for a release)
        #[arg(long)]
        allow_missing_notices: bool,
        /// Do not build and run the smoke-test programs
        #[arg(long)]
        skip_smoke: bool,
        /// Accept a Linux `ebe` that needs a glibc newer than 2.35, for an archive to try on
        /// the machine that built it (never for a release)
        #[arg(long)]
        any_glibc: bool,
    },
    /// Write SHA256SUMS of the archives in a directory
    Checksums { dir: PathBuf },
    /// Write nightly.json of the archives in a directory (after `checksums`)
    Manifest {
        dir: PathBuf,
        /// The release the archives are published in
        #[arg(long)]
        tag: String,
        #[arg(long, default_value = "nightly")]
        channel: String,
    },
    /// Check what a built `ebe` loads and which systems it runs on
    Inspect {
        binary: PathBuf,
        #[arg(long)]
        target: Option<String>,
    },
    /// Write LICENSES/VENDOR.md, the index of the vendor packages' licences, to standard output
    VendorLicenses,
    /// The LLVM a release links in
    Llvm {
        #[command(subcommand)]
        command: LlvmCmd,
    },
    /// Build the website's WebAssembly demos with a release `ebe` into site-demos.tar.gz
    SiteDemos {
        /// The `ebe` to build them with (one with LLVM)
        #[arg(long)]
        ebe: PathBuf,
        #[arg(long, default_value = "target/xtask/dist")]
        out: PathBuf,
    },
    /// Install the archive in a directory with the install script, into a scratch EBE_HOME,
    /// twice (an install, then an update in place), and check that the result works
    TestInstall {
        /// The directory with the archive and SHA256SUMS
        #[arg(default_value = "target/xtask/dist")]
        dir: PathBuf,
    },
}

#[derive(Subcommand)]
enum LlvmCmd {
    /// Build LLVM for this machine and pack it as llvm-<version>-<target>.tar.gz
    Build {
        #[arg(long, default_value = "target/xtask/llvm")]
        out: PathBuf,
        /// Where the sources and the build go
        #[arg(long, default_value = "target/xtask/llvm-work")]
        work: PathBuf,
        #[arg(long)]
        jobs: Option<usize>,
    },
    /// Download and unpack the toolchain of a target from a GitHub release; prints its prefix
    Fetch {
        #[arg(long)]
        tag: String,
        #[arg(long)]
        target: Option<String>,
        #[arg(long, default_value = "target/xtask/llvm")]
        out: PathBuf,
    },
    /// The name of the toolchain archive of a target
    Name {
        #[arg(long)]
        target: Option<String>,
    },
}

fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() { path.to_path_buf() } else { util::repo_root().join(path) }
}

fn target_or_host(target: Option<String>) -> util::Result<String> {
    match target {
        Some(target) => Ok(target),
        None => util::host_triple(),
    }
}

fn run(cli: Cli) -> util::Result<()> {
    match cli.command {
        Cmd::Dist {
            target,
            channel,
            llvm,
            llvm_release,
            no_llvm,
            out,
            allow_missing_notices,
            skip_smoke,
            any_glibc,
        } => {
            let llvm = match (llvm, llvm_release, no_llvm) {
                (Some(prefix), _, _) => dist::Llvm::Prefix(absolute(&prefix)),
                (_, Some(tag), _) => dist::Llvm::Release(tag),
                (_, _, true) => dist::Llvm::None,
                _ => return Err(
                    "say which LLVM to link: --llvm <prefix>, --llvm-release <tag>, or --no-llvm"
                        .to_string(),
                ),
            };
            let file = dist::dist(dist::Options {
                target,
                channel,
                llvm,
                out: absolute(&out),
                allow_missing_notices,
                skip_smoke,
                any_glibc,
            })?;
            println!("{}", file.display());
        }
        Cmd::Checksums { dir } => {
            let file = dist::checksums(&absolute(&dir))?;
            print!("{}", std::fs::read_to_string(file).unwrap_or_default());
        }
        Cmd::Manifest { dir, tag, channel } => {
            let file = dist::manifest(&absolute(&dir), &tag, &channel)?;
            print!("{}", std::fs::read_to_string(file).unwrap_or_default());
        }
        Cmd::Inspect { binary, target } => {
            let target = target_or_host(target)?;
            let report = inspect::check(&absolute(&binary), &target, false)?;
            println!("loads: {}", report.libraries.join(", "));
            if let Some((major, minor)) = report.glibc {
                println!("glibc: {major}.{minor}");
            }
            if let Some((major, minor)) = report.macos_minimum {
                println!("macOS: {major}.{minor}");
            }
        }
        Cmd::VendorLicenses => {
            print!("{}", licenses::vendor_index(&util::repo_root().join("vendor"))?)
        }
        Cmd::Llvm { command } => match command {
            LlvmCmd::Build { out, work, jobs } => {
                let target = util::host_triple()?;
                let out = absolute(&out);
                std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
                let archive = llvm::build(&util::canonical(&out), &absolute(&work), &target, jobs)?;
                println!("{}", archive.display());
            }
            LlvmCmd::Fetch { tag, target, out } => {
                let target = target_or_host(target)?;
                println!("{}", llvm::fetch(&tag, &target, &absolute(&out))?.display());
            }
            LlvmCmd::Name { target } => {
                println!("{}", llvm::archive_name(&target_or_host(target)?))
            }
        },
        Cmd::SiteDemos { ebe, out } => {
            let out = absolute(&out);
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            println!("{}", demos::build(&absolute(&ebe), &util::canonical(&out))?.display());
        }
        Cmd::TestInstall { dir } => test_install(&absolute(&dir))?,
    }
    Ok(())
}

/// Install from `dir` as a user would, into a scratch home, then again over it.
fn test_install(dir: &Path) -> util::Result<()> {
    let root = util::repo_root();
    let dir = util::canonical(dir);
    let home = dir.join("test-install-home");
    util::fresh_dir(&home)?;
    let url = {
        let text = dir.to_string_lossy().replace('\\', "/");
        if text.starts_with('/') { format!("file://{text}") } else { format!("file:///{text}") }
    };
    let install = || -> util::Result<()> {
        let mut command = if cfg!(windows) {
            let mut c = Command::new("powershell");
            c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                .arg(root.join("packaging").join("install.ps1"));
            c
        } else {
            let mut c = Command::new("sh");
            c.arg(root.join("packaging").join("install.sh"));
            c
        };
        command
            .env("EBE_DIST_URL", &url)
            .env("EBE_HOME", &home)
            .env_remove("EBE_VERSION")
            .env_remove("EBE_CHANNEL");
        // a test run leaves the user's PATH alone
        command.env("EBE_NO_MODIFY_PATH", "1");
        util::run(&mut command)
    };
    install()?;
    // again, over the first: an update in place
    install()?;
    let ebe = home.join("bin").join(if cfg!(windows) { "ebe.exe" } else { "ebe" });
    let version = util::output(Command::new(&ebe).arg("--version"))?;
    let doctor =
        util::output(Command::new(&ebe).arg("doctor").env_remove("EBE_VENDOR").current_dir(&home))?;
    if !doctor.contains("installed with this `ebe`") {
        return Err(format!("the installed `ebe` does not find its vendor packages:\n{doctor}"));
    }
    for needed in ["vendor/zstd/ebe.toml", "LICENSES/LICENSE-MIT", "toolchain.json"] {
        if !home.join(needed).is_file() {
            return Err(format!("the install has no {needed}"));
        }
    }
    let leftovers: Vec<String> = std::fs::read_dir(&home)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".install") || n.contains(".old"))
        .collect();
    if !leftovers.is_empty() {
        return Err(format!("the install left {} behind", leftovers.join(", ")));
    }
    println!("installed {} in {}", version.trim(), home.display());
    Ok(())
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("xtask: error: {message}");
            ExitCode::FAILURE
        }
    }
}
