//! The LLVM a release links in, statically: built once for each target by `cargo xtask llvm
//! build` (the `llvm-toolchain` workflow does it on GitHub's machines and publishes the
//! archives to the `toolchain-llvm-<version>` release), and fetched from there by `cargo
//! xtask dist --llvm-release`.
//!
//! The build is as small as Ebe needs: the X86, AArch64 and WebAssembly targets, static
//! libraries only, without zlib, zstd, libxml2, libedit, libffi or terminfo, so that `ebe`
//! needs nothing of the machine but its system. On Linux the C++ runtime, `libstdc++.a`, is
//! put beside the libraries, where the linker finds it before the shared one.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::util::{self, Result};

/// The LLVM release: the one `llvm-sys` 221.1 is made for.
pub const VERSION: &str = "22.1.4";
/// What `llvm-config --version` starts with for a usable LLVM.
const SERIES: &str = "22.1.";

/// The name of a toolchain archive (and its top directory, without the extension).
pub fn archive_name(target: &str) -> String {
    format!("llvm-{VERSION}-{target}")
}

fn llvm_config(prefix: &Path) -> PathBuf {
    let name = if cfg!(windows) { "llvm-config.exe" } else { "llvm-config" };
    prefix.join("bin").join(name)
}

/// Check that `prefix` holds an LLVM of the right version with static libraries only, so
/// that `llvm-sys` links them into `ebe` (it links shared libraries when there are any).
pub fn check_static(prefix: &Path) -> Result<()> {
    let config = llvm_config(prefix);
    if !config.is_file() {
        return Err(format!("no llvm-config in {}", prefix.join("bin").display()));
    }
    let version = util::output(Command::new(&config).arg("--version"))?.trim().to_string();
    if !version.starts_with(SERIES) {
        return Err(format!(
            "the LLVM at {} is {version}; Ebe links LLVM {SERIES}x",
            prefix.display()
        ));
    }
    let mode = util::output(Command::new(&config).arg("--shared-mode"))?.trim().to_string();
    if mode != "static" {
        return Err(format!(
            "the LLVM at {} has shared libraries ({mode}); a release links LLVM statically",
            prefix.display()
        ));
    }
    let libdir = prefix.join("lib");
    let shared = std::fs::read_dir(&libdir)
        .map_err(|e| format!("{}: {e}", libdir.display()))?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .find(|name| {
            name.starts_with("libLLVM") && (name.contains(".so") || name.ends_with(".dylib"))
        });
    if let Some(shared) = shared {
        return Err(format!(
            "the LLVM at {} has the shared library {shared}; a release links LLVM statically",
            prefix.display()
        ));
    }
    Ok(())
}

/// Download the toolchain of `target` from the GitHub release `tag` into `dir`, check it
/// against the release's checksums, and unpack it. Returns its prefix. An archive fetched
/// before is used again.
pub fn fetch(tag: &str, target: &str, dir: &Path) -> Result<PathBuf> {
    let name = archive_name(target);
    let prefix = dir.join(&name);
    if llvm_config(&prefix).is_file() {
        return Ok(prefix);
    }
    let base = format!("https://github.com/{}/releases/download/{tag}", util::github_repo());
    let archive = dir.join(format!("{name}.tar.gz"));
    let sums = dir.join(format!("{tag}-SHA256SUMS"));
    util::download(&format!("{base}/{name}.tar.gz"), &archive)?;
    util::download(&format!("{base}/SHA256SUMS"), &sums)?;
    let want = std::fs::read_to_string(&sums)
        .map_err(|e| e.to_string())?
        .lines()
        .find_map(|line| line.strip_suffix(&format!("  {name}.tar.gz")).map(str::to_string))
        .ok_or_else(|| format!("SHA256SUMS of {tag} has no line for {name}.tar.gz"))?;
    let got = util::sha256_file(&archive)?;
    if want != got {
        return Err(format!(
            "{name}.tar.gz has checksum {got}, where SHA256SUMS of {tag} says {want}"
        ));
    }
    crate::archive::extract_tar_gz(&archive, dir)?;
    let _ = std::fs::remove_file(&archive);
    Ok(prefix)
}

/// Build LLVM for this machine into `out/<archive name>`, and pack it as
/// `out/<archive name>.tar.gz`. `work` holds the sources and the build.
pub fn build(out: &Path, work: &Path, target: &str, jobs: Option<usize>) -> Result<PathBuf> {
    let name = archive_name(target);
    let prefix = out.join(&name);
    let source = work.join("llvm-project");
    if !source.join("llvm").join("CMakeLists.txt").is_file() {
        util::fresh_dir(&source)?;
        let tag = format!("llvmorg-{VERSION}");
        util::run(
            Command::new("git")
                .args([
                    "clone",
                    "--quiet",
                    "--depth",
                    "1",
                    "--filter=blob:none",
                    "--sparse",
                    "--branch",
                    &tag,
                ])
                .arg("https://github.com/llvm/llvm-project.git")
                .arg(&source),
        )?;
        util::run(Command::new("git").current_dir(&source).args([
            "sparse-checkout",
            "set",
            "llvm",
            "cmake",
            "third-party",
        ]))?;
    }
    let build = work.join(format!("build-{target}"));
    std::fs::create_dir_all(&build).map_err(|e| e.to_string())?;
    util::fresh_dir(&prefix)?;
    let mut cmake = Command::new("cmake");
    cmake.arg("-G").arg("Ninja").arg("-S").arg(source.join("llvm")).arg("-B").arg(&build);
    cmake.arg(format!("-DCMAKE_INSTALL_PREFIX={}", prefix.display()));
    for flag in [
        "-DCMAKE_BUILD_TYPE=Release",
        "-DLLVM_TARGETS_TO_BUILD=X86;AArch64;WebAssembly",
        "-DLLVM_ENABLE_PROJECTS=",
        "-DLLVM_ENABLE_RUNTIMES=",
        "-DLLVM_ENABLE_ZLIB=OFF",
        "-DLLVM_ENABLE_ZSTD=OFF",
        "-DLLVM_ENABLE_LIBXML2=OFF",
        "-DLLVM_ENABLE_LIBEDIT=OFF",
        "-DLLVM_ENABLE_LIBPFM=OFF",
        "-DLLVM_ENABLE_TERMINFO=OFF",
        "-DLLVM_ENABLE_FFI=OFF",
        "-DLLVM_ENABLE_Z3_SOLVER=OFF",
        "-DLLVM_ENABLE_CURL=OFF",
        "-DLLVM_ENABLE_HTTPLIB=OFF",
        "-DLLVM_ENABLE_BINDINGS=OFF",
        "-DLLVM_ENABLE_ASSERTIONS=OFF",
        "-DLLVM_ENABLE_PIC=ON",
        "-DLLVM_BUILD_LLVM_DYLIB=OFF",
        "-DLLVM_LINK_LLVM_DYLIB=OFF",
        "-DBUILD_SHARED_LIBS=OFF",
        "-DLLVM_BUILD_TOOLS=OFF",
        "-DLLVM_INCLUDE_TOOLS=ON",
        "-DLLVM_INCLUDE_UTILS=OFF",
        "-DLLVM_INSTALL_UTILS=OFF",
        "-DLLVM_INCLUDE_TESTS=OFF",
        "-DLLVM_INCLUDE_EXAMPLES=OFF",
        "-DLLVM_INCLUDE_BENCHMARKS=OFF",
        "-DLLVM_INCLUDE_DOCS=OFF",
        "-DLLVM_BUILD_DOCS=OFF",
    ] {
        cmake.arg(flag);
    }
    if target.contains("apple") {
        cmake.arg("-DCMAKE_OSX_DEPLOYMENT_TARGET=11.0");
        let arch = if target.starts_with("aarch64") { "arm64" } else { "x86_64" };
        cmake.arg(format!("-DCMAKE_OSX_ARCHITECTURES={arch}"));
    }
    if target.contains("windows") {
        // the C runtime as a DLL, as Rust links it; and no path of the build machine's Visual
        // Studio in what llvm-config says to link
        cmake.arg("-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreadedDLL").arg("-DLLVM_ENABLE_DIA_SDK=OFF");
    }
    util::run(&mut cmake)?;
    let mut ninja = Command::new("cmake");
    ninja.arg("--build").arg(&build).args(["--target", "install"]);
    if let Some(jobs) = jobs {
        ninja.arg("--parallel").arg(jobs.to_string());
    }
    util::run(&mut ninja)?;
    // llvm-config is a tool, which this build leaves out of `install`
    let mut config = Command::new("cmake");
    config.arg("--build").arg(&build).args(["--target", "llvm-config"]);
    util::run(&mut config)?;
    let config_name = if cfg!(windows) { "llvm-config.exe" } else { "llvm-config" };
    util::copy_file(&build.join("bin").join(config_name), &prefix.join("bin").join(config_name))?;
    // what goes with it: LLVM's licence, and on Linux the C++ runtime and its licence
    let licences = prefix.join("LICENSES");
    util::copy_file(&source.join("llvm").join("LICENSE.TXT"), &licences.join("LLVM-LICENSE.txt"))?;
    if target.contains("linux") {
        let libstdcxx = util::output(Command::new("g++").arg("-print-file-name=libstdc++.a"))?
            .trim()
            .to_string();
        let libstdcxx = PathBuf::from(libstdcxx);
        if !libstdcxx.is_absolute() || !libstdcxx.is_file() {
            return Err("g++ does not know where libstdc++.a is: install the static C++ runtime (libstdc++-dev)".to_string());
        }
        util::copy_file(&libstdcxx, &prefix.join("lib").join("libstdc++.a"))?;
        let notice = [
            "/usr/share/doc/libstdc++6/copyright",
            "/usr/share/doc/gcc-12-base/copyright",
            "/usr/share/doc/gcc-11-base/copyright",
        ]
        .iter()
        .map(Path::new)
        .find(|p| p.is_file())
        .ok_or("no copyright file of libstdc++ to ship with it (looked in /usr/share/doc)")?;
        util::copy_file(notice, &licences.join("LIBSTDCXX-COPYRIGHT.txt"))?;
    }
    check_static(&prefix)?;
    let archive = out.join(format!("{name}.tar.gz"));
    crate::archive::write_tar_gz(&prefix, &name, &archive, 0)?;
    eprintln!("xtask: wrote {}", archive.display());
    Ok(archive)
}
