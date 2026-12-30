//! The licences that go with a release, in its `LICENSES/` directory: Ebe's own, those of
//! the Rust crates built into `ebe` (written by `cargo about`), LLVM's (and, on Linux, that
//! of the C++ runtime linked with it), and an index of the licences the vendor packages
//! carry next to their third-party code.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::util::{self, Result};

/// Vendor packages with native code and no licence file of their own, and why that is
/// right. A package that gains third-party code without a licence fails the release.
const FIRST_PARTY: &[(&str, &str)] = &[
    (
        "ebegine",
        "Ebe's own C and JavaScript, and stb_truetype.h, whose licence is at the end of the header",
    ),
    ("input_sim", "Ebe's own C and Objective-C over the system's input interfaces"),
    ("shellcore", "Ebe's own C shim, header, and Android JNI bridge"),
    ("tls", "Ebe's own C shim over the system's OpenSSL"),
    ("wgpu_sdl3", "Ebe's own JavaScript"),
];

fn is_licence(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    // source files named after licences (`license.ebe`) are code, not licences
    let source = [".EBE", ".C", ".H", ".CPP", ".HPP", ".RS", ".JS", ".TS", ".PY", ".ZIG"];
    if source.iter().any(|ext| upper.ends_with(ext)) {
        return false;
    }
    ["LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE"]
        .iter()
        .any(|word| upper.starts_with(word) || upper.contains(&format!("-{word}")))
        || upper.ends_with("LICENSE.TXT")
        || upper.ends_with("LICENSE.MD")
}

fn licence_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            licence_files(&path, out);
        } else if is_licence(&entry.file_name().to_string_lossy()) {
            out.push(path);
        }
    }
}

/// `LICENSES/VENDOR.md`: each vendor package, with the licence files in it.
pub fn vendor_index(vendor: &Path) -> Result<String> {
    let mut text = String::from(
        "# Licences of the vendor packages\n\n\
         The packages in `vendor/` are Ebe's (MIT OR Apache-2.0, as Ebe itself), and most of them\n\
         bundle a third-party library under `native/`, which keeps its own licence. Each one is\n\
         listed here with the licence files it carries, as paths inside `vendor/`.\n\n",
    );
    let mut missing = Vec::new();
    let mut packages: Vec<_> = std::fs::read_dir(vendor)
        .map_err(|e| format!("{}: {e}", vendor.display()))?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().join("ebe.toml").is_file())
        .collect();
    packages.sort_by_key(|e| e.file_name());
    for package in packages {
        let name = package.file_name().to_string_lossy().into_owned();
        let mut files = Vec::new();
        licence_files(&package.path(), &mut files);
        text.push_str(&format!("## {name}\n\n"));
        if files.is_empty() {
            let first_party = FIRST_PARTY.iter().find(|(n, _)| *n == name).map(|(_, why)| *why);
            match first_party {
                Some(why) => text.push_str(&format!("{why}.\n\n")),
                None if package.path().join("native").is_dir() => missing.push(name),
                None => text.push_str("Ebe code only.\n\n"),
            }
            continue;
        }
        for file in files {
            let relative = file.strip_prefix(vendor).unwrap();
            let shown = relative
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            text.push_str(&format!("- `{shown}`\n"));
        }
        text.push('\n');
    }
    if !missing.is_empty() {
        return Err(format!(
            "vendor packages with native code carry no licence file: {} (add the library's licence next to it, or, for \
             code of Ebe's own, list the package in FIRST_PARTY in crates/xtask/src/licenses.rs)",
            missing.join(", ")
        ));
    }
    Ok(text)
}

/// The notices of the Rust crates built into `ebe`, by `cargo about`.
fn rust_notices(out: &Path, target: &str, llvm: bool, allow_missing: bool) -> Result<()> {
    let root = util::repo_root();
    let have = Command::new("cargo")
        .args(["about", "--version"])
        .output()
        .is_ok_and(|o| o.status.success());
    if !have {
        if allow_missing {
            eprintln!(
                "xtask: cargo-about is not installed: the archive has no notices of the Rust crates"
            );
            return std::fs::write(
                out,
                "Not written: this archive was made for testing, without cargo-about.\n",
            )
            .map_err(|e| e.to_string());
        }
        return Err("`cargo about` is not installed: `cargo install cargo-about --locked --features cli` (or pass --allow-missing-notices for a test archive)".to_string());
    }
    let mut command = Command::new("cargo");
    command
        .current_dir(&root)
        .args([
            "about",
            "generate",
            "--fail",
            "--locked",
            "--manifest-path",
            "crates/ebe/Cargo.toml",
            "--target",
            target,
        ])
        .args(["-c", "packaging/about.toml", "packaging/about.hbs", "-o"])
        .arg(out);
    if llvm {
        command.args(["--features", "llvm"]);
    }
    util::run(&mut command)
}

/// Write `LICENSES/` of a release.
pub fn write(
    dir: &Path,
    target: &str,
    llvm_prefix: Option<&Path>,
    allow_missing: bool,
) -> Result<()> {
    let root = util::repo_root();
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    for file in ["LICENSE-MIT", "LICENSE-APACHE"] {
        let from = root.join(file);
        if !from.is_file() {
            return Err(format!(
                "{file} is missing at the top of the repository: a release carries Ebe's licence"
            ));
        }
        util::copy_file(&from, &dir.join(file))?;
    }
    rust_notices(
        &dir.join("THIRD-PARTY-NOTICES.txt"),
        target,
        llvm_prefix.is_some(),
        allow_missing,
    )?;
    if let Some(prefix) = llvm_prefix {
        // the toolchain archive brings its licences along (see llvm.rs)
        let licences = prefix.join("LICENSES");
        if licences.is_dir() {
            util::copy_tree(&licences, &dir.join("llvm"))?;
        } else if !allow_missing {
            return Err(format!(
                "the LLVM at {} has no LICENSES directory: build it with `cargo xtask llvm build`",
                prefix.display()
            ));
        }
    }
    let index = vendor_index(&root.join("vendor"))?;
    std::fs::write(dir.join("VENDOR.md"), index).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn licence_files_are_recognised() {
        for name in [
            "LICENSE",
            "LICENSE.txt",
            "LICENSE-MIT",
            "COPYING",
            "LICENSE.md",
            "NOTICE",
            "LICENSE-DroidSans.txt",
            "zlib-LICENSE.txt",
        ] {
            assert!(is_licence(name), "{name}");
        }
        for name in ["README.md", "license.ebe", "ebe.toml"] {
            assert!(!is_licence(name), "{name}");
        }
    }

    #[test]
    fn every_vendor_package_with_native_code_has_a_licence() {
        let index = vendor_index(&util::repo_root().join("vendor")).unwrap();
        assert!(index.contains("## sdl3\n"), "{index}");
    }
}
