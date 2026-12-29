//! `cargo xtask dist`: build `ebe` for a release and pack it with what it needs, as an
//! archive that is also the layout of an install:
//!
//! ```text
//! ebe-<target>/
//!   bin/ebe[.exe]     the compiler, with LLVM linked in
//!   vendor/<name>/    the packages `vendor = true` names
//!   LICENSES/         Ebe's licence, the notices of what is built in, the vendor index
//!   toolchain.json    channel, version, commit, date, target
//!   README.md  CHANGELOG.md
//! ```

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::util::{self, Result};
use crate::{archive, inspect, licenses, llvm, smoke};

/// Where the LLVM to link in comes from.
pub enum Llvm {
    /// None: `ebe` generates code with Cranelift only.
    None,
    /// An LLVM built and installed at this prefix (static libraries only).
    Prefix(PathBuf),
    /// The toolchain archive of the target in this GitHub release.
    Release(String),
}

pub struct Options {
    pub target: Option<String>,
    pub channel: String,
    pub llvm: Llvm,
    pub out: PathBuf,
    /// Write the archive without the notices of the Rust crates when `cargo about` is not
    /// installed: for an archive to try out, never for a release.
    pub allow_missing_notices: bool,
    pub skip_smoke: bool,
    /// Accept a Linux binary that needs a newer glibc than Ubuntu 22.04's: for an archive to
    /// try on the machine that built it, never for a release.
    pub any_glibc: bool,
}

/// The archive of the target: `.zip` on Windows, `.tar.gz` elsewhere.
pub fn archive_file(target: &str) -> String {
    if target.contains("windows") {
        format!("ebe-{target}.zip")
    } else {
        format!("ebe-{target}.tar.gz")
    }
}

/// Build, stage, check and pack. Returns the archive.
pub fn dist(options: Options) -> Result<PathBuf> {
    let root = util::repo_root();
    let target = match &options.target {
        Some(target) => target.clone(),
        None => util::host_triple()?,
    };
    if !matches!(options.channel.as_str(), "nightly" | "stable" | "dev") {
        return Err(format!(
            "the channel is `nightly`, `stable` or `dev`, not `{}`",
            options.channel
        ));
    }
    for file in ["LICENSE-MIT", "LICENSE-APACHE"] {
        if !root.join(file).is_file() {
            return Err(format!("{file} is missing at the top of the repository"));
        }
    }
    std::fs::create_dir_all(&options.out).map_err(|e| e.to_string())?;
    let out = util::canonical(&options.out);
    let prefix = match &options.llvm {
        Llvm::None => None,
        Llvm::Prefix(prefix) => Some(util::canonical(prefix)),
        Llvm::Release(tag) => {
            Some(llvm::fetch(tag, &target, &root.join("target").join("xtask").join("llvm"))?)
        }
    };
    if let Some(prefix) = &prefix {
        llvm::check_static(prefix)?;
    }

    let binary = build(&root, &target, &options.channel, prefix.as_deref())?;
    let report = inspect::check(&binary, &target, options.any_glibc)?;
    eprintln!("xtask: {} loads {}", binary.display(), report.libraries.join(", "));
    if inspect::mentions(&binary, &root.to_string_lossy())? {
        return Err(format!(
            "{} carries the path of the repository, {}",
            binary.display(),
            root.display()
        ));
    }

    let top = format!("ebe-{target}");
    let stage = out.join(&top);
    util::fresh_dir(&stage)?;
    util::copy_file(&binary, &stage.join("bin").join(util::exe("ebe", &target)))?;
    stage_vendor(&root, &stage.join("vendor"))?;
    licenses::write(
        &stage.join("LICENSES"),
        &target,
        prefix.as_deref(),
        options.allow_missing_notices,
    )?;
    for file in ["README.md", "CHANGELOG.md"] {
        util::copy_file(&root.join(file), &stage.join(file))?;
    }
    let (commit, date) = util::commit()?;
    let toolchain = serde_json::json!({
        "channel": options.channel,
        "version": version(&root)?,
        "commit": commit,
        "date": date,
        "target": target,
        "llvm": prefix.as_ref().map(|_| llvm::VERSION),
    });
    std::fs::write(
        stage.join("toolchain.json"),
        serde_json::to_string_pretty(&toolchain).unwrap() + "\n",
    )
    .map_err(|e| e.to_string())?;

    if !options.skip_smoke {
        smoke::run(
            &stage,
            &target,
            &options.channel,
            prefix.is_some(),
            &out.join(format!("smoke-{target}")),
        )?;
    }

    let file = out.join(archive_file(&target));
    if target.contains("windows") {
        archive::write_zip(&stage, &top, &file)?;
    } else {
        archive::write_tar_gz(&stage, &top, &file, util::commit_time())?;
    }
    eprintln!(
        "xtask: wrote {} ({} MB)",
        file.display(),
        std::fs::metadata(&file).map(|m| m.len() / 1_000_000).unwrap_or(0)
    );
    Ok(file)
}

/// The workspace version, from the root manifest.
fn version(root: &Path) -> Result<String> {
    let text = std::fs::read_to_string(root.join("Cargo.toml")).map_err(|e| e.to_string())?;
    let mut in_package = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[workspace.package]";
        } else if in_package && let Some(value) = line.strip_prefix("version = ") {
            return Ok(value.trim_matches('"').to_string());
        }
    }
    Err("Cargo.toml has no version in [workspace.package]".to_string())
}

/// `cargo build --profile dist` of `ebe` for the target. Returns the executable.
fn build(root: &Path, target: &str, channel: &str, llvm: Option<&Path>) -> Result<PathBuf> {
    let target_dir = root.join("target").join(if llvm.is_some() { "dist-llvm" } else { "dist" });
    let mut cargo = Command::new("cargo");
    cargo.current_dir(root).args([
        "build",
        "--locked",
        "--profile",
        "dist",
        "-p",
        "ebe",
        "--target",
        target,
    ]);
    cargo.arg("--target-dir").arg(&target_dir);
    // a release finds its vendor packages beside itself, and names its channel
    cargo.env("EBE_DIST", "1").env("EBE_CHANNEL", channel);
    if let Some(prefix) = llvm {
        cargo.args(["--features", "llvm"]).env("LLVM_SYS_221_PREFIX", prefix);
    }
    if target.contains("apple") {
        cargo.env("MACOSX_DEPLOYMENT_TARGET", "11.0");
    }
    // no path of this machine in panic messages
    let mut rustflags = std::env::var("RUSTFLAGS").unwrap_or_default();
    let home = std::env::var("CARGO_HOME")
        .ok()
        .or_else(|| std::env::var("HOME").ok().map(|h| format!("{h}/.cargo")));
    for (from, to) in [(Some(root.to_string_lossy().into_owned()), "/ebe"), (home, "/cargo")] {
        if let Some(from) = from {
            rustflags.push_str(&format!(" --remap-path-prefix={from}={to}"));
        }
    }
    cargo.env("RUSTFLAGS", rustflags.trim());
    util::run(&mut cargo)?;
    let binary = target_dir.join(target).join("dist").join(util::exe("ebe", target));
    if !binary.is_file() {
        return Err(format!("cargo built no {}", binary.display()));
    }
    Ok(binary)
}

/// The vendor packages as the repository has them: tracked files only, none of what a build
/// left beside them.
fn stage_vendor(root: &Path, into: &Path) -> Result<()> {
    let listed = util::output(
        Command::new("git").current_dir(root).args(["ls-files", "-z", "--", "vendor"]),
    )?;
    let mut count = 0;
    for file in listed.split('\0').filter(|f| !f.is_empty()) {
        let relative = Path::new(file).strip_prefix("vendor").map_err(|e| e.to_string())?;
        let from = root.join(file);
        if !from.is_file() {
            // deleted in the working tree and not committed yet
            continue;
        }
        util::copy_file(&from, &into.join(relative))?;
        count += 1;
    }
    if count == 0 {
        return Err("git lists no files under vendor/".to_string());
    }
    eprintln!("xtask: staged {count} vendor files");
    Ok(())
}

/// `SHA256SUMS` of the archives in `dir`, in the format `sha256sum -c` reads.
pub fn checksums(dir: &Path) -> Result<PathBuf> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("ebe-") && (n.ends_with(".tar.gz") || n.ends_with(".zip")))
        .collect();
    names.sort();
    if names.is_empty() {
        return Err(format!("no archives in {}", dir.display()));
    }
    let mut text = String::new();
    for name in &names {
        text.push_str(&format!("{}  {name}\n", util::sha256_file(&dir.join(name))?));
    }
    let file = dir.join("SHA256SUMS");
    std::fs::write(&file, text).map_err(|e| e.to_string())?;
    Ok(file)
}

/// `nightly.json`: what a nightly release holds, for installers and the website.
pub fn manifest(dir: &Path, tag: &str, channel: &str) -> Result<PathBuf> {
    let (commit, date) = util::commit()?;
    let mut archives = serde_json::Map::new();
    let sums =
        std::fs::read_to_string(dir.join("SHA256SUMS")).map_err(|e| format!("SHA256SUMS: {e}"))?;
    for line in sums.lines() {
        let Some((sha, name)) = line.split_once("  ") else { continue };
        let target =
            name.trim_start_matches("ebe-").trim_end_matches(".tar.gz").trim_end_matches(".zip");
        let size = std::fs::metadata(dir.join(name)).map(|m| m.len()).unwrap_or(0);
        archives.insert(
            target.to_string(),
            serde_json::json!({ "file": name, "sha256": sha, "size": size }),
        );
    }
    let manifest = serde_json::json!({
        "channel": channel,
        "tag": tag,
        "version": version(&util::repo_root())?,
        "commit": commit,
        "date": date,
        "llvm": llvm::VERSION,
        "archives": archives,
    });
    let file = dir.join("nightly.json");
    std::fs::write(&file, serde_json::to_string_pretty(&manifest).unwrap() + "\n")
        .map_err(|e| e.to_string())?;
    Ok(file)
}
