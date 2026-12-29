//! Running programs, hashing files, and where things are.

use std::path::{Path, PathBuf};
use std::process::Command;

pub type Result<T> = std::result::Result<T, String>;

/// The repository this tool belongs to.
pub fn repo_root() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    canonical(&root)
}

/// A path without `..` and, on Windows, without the `\\?\` prefix that tools trip on.
pub fn canonical(path: &Path) -> PathBuf {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => path,
    }
}

fn shown(command: &Command) -> String {
    let mut text = command.get_program().to_string_lossy().into_owned();
    for arg in command.get_args() {
        text.push(' ');
        text.push_str(&arg.to_string_lossy());
    }
    text
}

/// Run a program, showing it, with its output going where this tool's goes.
pub fn run(command: &mut Command) -> Result<()> {
    eprintln!("xtask: {}", shown(command));
    let status = command.status().map_err(|e| format!("cannot run `{}`: {e}", shown(command)))?;
    if !status.success() {
        return Err(format!("`{}` failed ({status})", shown(command)));
    }
    Ok(())
}

/// Run a program and keep what it prints on standard output; what it says on standard
/// error is part of the error when it fails.
pub fn output(command: &mut Command) -> Result<String> {
    let out = command.output().map_err(|e| format!("cannot run `{}`: {e}", shown(command)))?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() {
        return Err(format!(
            "`{}` failed ({}):\n{}{}",
            shown(command),
            out.status,
            stdout,
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(stdout)
}

/// The SHA-256 of a file, as hexadecimal.
pub fn sha256_file(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The Rust target this machine is.
pub fn host_triple() -> Result<String> {
    let text = output(Command::new("rustc").arg("-vV"))?;
    text.lines()
        .find_map(|line| line.strip_prefix("host: "))
        .map(str::to_string)
        .ok_or_else(|| "`rustc -vV` names no host".to_string())
}

/// What a program is called on the target.
pub fn exe(name: &str, target: &str) -> String {
    if target.contains("windows") { format!("{name}.exe") } else { name.to_string() }
}

/// A directory that is there and empty.
pub fn fresh_dir(dir: &Path) -> Result<()> {
    if dir.exists() {
        std::fs::remove_dir_all(dir)
            .map_err(|e| format!("cannot remove {}: {e}", dir.display()))?;
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))
}

/// Copy a file, making the directory it goes in, and keep whether it is executable.
pub fn copy_file(from: &Path, to: &Path) -> Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    std::fs::copy(from, to)
        .map_err(|e| format!("cannot copy {} to {}: {e}", from.display(), to.display()))?;
    Ok(())
}

/// Copy a directory tree.
pub fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let into = to.join(entry.file_name());
        if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
            copy_tree(&path, &into)?;
        } else {
            copy_file(&path, &into)?;
        }
    }
    Ok(())
}

/// The commit the repository is at, and its date (`YYYY-MM-DD`).
pub fn commit() -> Result<(String, String)> {
    let root = repo_root();
    let hash = output(Command::new("git").current_dir(&root).args(["rev-parse", "HEAD"]))?
        .trim()
        .to_string();
    let date =
        output(Command::new("git").current_dir(&root).args(["log", "-1", "--format=%cs", "HEAD"]))?
            .trim()
            .to_string();
    Ok((hash, date))
}

/// When the commit was made, in seconds since 1970: the time every file of an archive
/// carries, so that building the same commit twice makes the same archive.
pub fn commit_time() -> u64 {
    let root = repo_root();
    output(Command::new("git").current_dir(&root).args(["log", "-1", "--format=%ct", "HEAD"]))
        .ok()
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or(0)
}

/// The GitHub repository releases are published to.
pub fn github_repo() -> String {
    std::env::var("GITHUB_REPOSITORY")
        .ok()
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| "Leinnan/ebe".to_string())
}

/// Download a URL into a file, with `curl` (on every system GitHub runs, and on Windows 10
/// and later).
pub fn download(url: &str, to: &Path) -> Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    run(Command::new("curl")
        .args(["--proto", "=https,file", "--tlsv1.2", "-fsSL", "--retry", "3", url, "-o"])
        .arg(to))
}
