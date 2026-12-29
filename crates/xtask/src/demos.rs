//! `cargo xtask site-demos`: the WebAssembly demos of the website's showcase, built from
//! vendor packages' examples with a release `ebe` (which has LLVM) and the Emscripten SDK, packed as
//! `site-demos.tar.gz`. The nightly publishes it with the archives; the website's workflow
//! unpacks it into `site/public/demos/`, beside the pages that load them (committed there).

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::util::{self, Result};

/// The examples the showcase plays (site/src/lib/showcase.ts, WASM_DEMOS): the demo's name,
/// the vendor package, and its example of that name.
pub const DEMOS: &[(&str, &str)] = &[("sled", "ebegine"), ("physics", "box3d_raylib")];

/// Find `name` under `dir`, at any depth.
fn find(dir: &Path, name: &str) -> Option<PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.filter_map(|e| e.ok()) {
        let path = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            if let Some(found) = find(&path, name) {
                return Some(found);
            }
        } else if entry.file_name() == name {
            return Some(path);
        }
    }
    None
}

/// Build each demo with `ebe` and pack the `.js` and `.wasm` of each into `out`, with its
/// `.data` when the build preloads files.
pub fn build(ebe: &Path, out: &Path) -> Result<PathBuf> {
    let root = util::repo_root();
    if std::env::var_os("EMSDK").is_none() {
        return Err("set EMSDK to the Emscripten SDK: the demos are built for wasm32-emscripten"
            .to_string());
    }
    let stage = out.join("site-demos");
    util::fresh_dir(&stage)?;
    for (demo, package) in DEMOS {
        let dir = root.join("vendor").join(package);
        let mut command = Command::new(ebe);
        command
            .current_dir(&dir)
            .args(["build", "--release", "--example", demo, "--target", "wasm32-emscripten"])
            .env_remove("EBE_VENDOR");
        util::run(&mut command)?;
        let web = dir.join(".ebe").join("web");
        for ext in ["js", "wasm"] {
            let name = format!("{demo}.{ext}");
            let file = find(&web, &name).ok_or_else(|| {
                format!(
                    "`ebe build --example {demo}` in vendor/{package} made no {name} in {}",
                    web.display()
                )
            })?;
            util::copy_file(&file, &stage.join(demo).join(&name))?;
        }
        if let Some(data) = find(&web, &format!("{demo}.data")) {
            util::copy_file(&data, &stage.join(demo).join(format!("{demo}.data")))?;
        }
    }
    let file = out.join("site-demos.tar.gz");
    crate::archive::write_tar_gz(&stage, "demos", &file, util::commit_time())?;
    eprintln!("xtask: wrote {}", file.display());
    Ok(file)
}
