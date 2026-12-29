//! `core` and the vendored packages are checked for iOS and Android: a function that
//! `#[cfg]` leaves out for a phone shows up here, on any machine, and not on the day
//! someone builds for one. Checking takes no Xcode and no Android NDK.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const EBE: &str = env!("CARGO_BIN_EXE_ebe");

const TARGETS: &[&str] = &["ios", "ios-sim", "android"];

/// Packages for desktops only: raylib and GLFW draw through desktop OpenGL here, and libui
/// wraps the desktop toolkits.
const DESKTOP_ONLY: &[&str] = &["raylib", "box3d_raylib", "imgui_raylib", "imgui_glfw", "libui"];

/// Packages that will build for phones and do not yet. An entry leaves this list with the
/// work that makes it build.
const NOT_YET: &[&str] = &[];

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

/// What `ebe check` with `args` said in `dir` when it found something, or `None`.
fn problems(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new(EBE).arg("check").args(args).current_dir(dir).output().unwrap();
    if out.status.success() {
        return None;
    }
    Some(format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    ))
}

/// Stops the daemons `ebe check` started in `dir`, one for each target: left running, the
/// daemons of every package add up to more memory than a CI runner has.
fn stop_daemons(dir: &Path) {
    let _ = Command::new(EBE).args(["daemon", "stop", "--all"]).current_dir(dir).output();
}

fn vendored() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(repository().join("vendor"))
        .unwrap()
        .flatten()
        .filter(|entry| entry.path().join("ebe.toml").is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn core_and_the_vendored_packages_check_for_phones() {
    let vendor = repository().join("vendor");
    let packages = vendored();
    for listed in DESKTOP_ONLY.iter().chain(NOT_YET) {
        assert!(
            packages.iter().any(|p| p == listed),
            "`{listed}` is listed here and is not in vendor/"
        );
    }
    // core is checked from any project
    let mut failures: Vec<String> = TARGETS
        .iter()
        .filter_map(|target| {
            let said = problems(&vendor.join("zstd"), &["--core", "--target", target])?;
            Some(format!("core for {target}:\n{said}"))
        })
        .collect();
    stop_daemons(&vendor.join("zstd"));
    // a package at a time for each thread, which keeps two checks out of one directory
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..std::thread::available_parallelism().map_or(2, |n| n.get()).min(8))
            .map(|_| {
                let (vendor, packages, next) = (&vendor, &packages, &next);
                scope.spawn(move || {
                    let mut failures: Vec<String> = Vec::new();
                    while let Some(package) = packages.get(next.fetch_add(1, Ordering::Relaxed)) {
                        if DESKTOP_ONLY.contains(&package.as_str()) {
                            continue;
                        }
                        for target in TARGETS {
                            let said = problems(&vendor.join(package), &["--target", target]);
                            match (said, NOT_YET.contains(&package.as_str())) {
                                (Some(said), false) => failures.push(format!("{package} for {target}:\n{said}")),
                                (None, true) => failures.push(format!(
                                    "{package} checks for {target} now: take it off the list of packages that do not"
                                )),
                                _ => {}
                            }
                        }
                        stop_daemons(&vendor.join(package));
                    }
                    failures
                })
            })
            .collect();
        for worker in workers {
            failures.extend(worker.join().unwrap());
        }
    });
    failures.sort();
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}
