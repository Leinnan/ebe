//! The daemon as a process: where its socket lives, what happens when it cannot start, and
//! cleaning up after it.

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
#[cfg(unix)]
use std::process::Stdio;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

const EBE: &str = env!("CARGO_BIN_EXE_ebe");

struct Project {
    base: PathBuf,
    root: PathBuf,
    /// Stands in for `XDG_RUNTIME_DIR` (`LOCALAPPDATA` on Windows), so the test owns the
    /// directory of the daemon's endpoint.
    runtime: PathBuf,
}

impl Project {
    fn new(name: &str) -> Project {
        let base = std::env::temp_dir().join(format!("ebe-daemon-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let base = dunce::canonicalize(&base).unwrap();
        let out = Command::new(EBE).args(["new", "demo"]).current_dir(&base).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        // socket paths are short: the directory cannot sit deep inside the temporary one
        let runtime = if cfg!(unix) {
            PathBuf::from(format!("/tmp/ebe-t{}-{name}", std::process::id()))
        } else {
            base.with_extension("runtime")
        };
        let _ = std::fs::remove_dir_all(&runtime);
        std::fs::create_dir_all(&runtime).unwrap();
        Project { root: base.join("demo"), runtime, base }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(EBE);
        command
            .args(args)
            .current_dir(&self.root)
            .env("EBE_DAEMON_IDLE_SECS", "600")
            .env("XDG_RUNTIME_DIR", &self.runtime)
            .env("LOCALAPPDATA", &self.runtime);
        command
    }

    fn ebe(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = self.ebe(&["daemon", "stop"]);
        let _ = std::fs::remove_dir_all(&self.base);
        let _ = std::fs::remove_dir_all(&self.runtime);
    }
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).to_string()
}

#[cfg(unix)]
#[test]
fn the_socket_directory_is_private() {
    let p = Project::new("socket");
    // somebody left the directory open to everyone
    let dir = p.runtime.join("ebe");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();

    let out = p.ebe(&["run"]);
    assert_eq!(text(&out.stdout), "Hello, world!\n", "{}", text(&out.stderr));
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "one socket");

    // a file where the directory should be is refused rather than replaced
    let _ = p.ebe(&["daemon", "stop"]);
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::write(&dir, "not a directory").unwrap();
    let out = p.ebe(&["check"]);
    assert!(!out.status.success());
    assert!(text(&out.stderr).contains("refusing to use it for the daemon socket"), "{}", text(&out.stderr));
}

#[test]
fn a_daemon_that_cannot_start_says_why_at_once() {
    let p = Project::new("startup");
    std::fs::write(p.root.join("ebe.toml"), "[package\nname = ").unwrap();
    let started = Instant::now();
    let out = p.ebe(&["check"]);
    assert!(!out.status.success());
    let stderr = text(&out.stderr);
    assert!(stderr.contains("the Ebe daemon could not start:"), "{stderr}");
    assert!(stderr.contains("ebe.toml"), "{stderr}");
    assert!(started.elapsed() < Duration::from_secs(10), "took {:?}", started.elapsed());
}

#[test]
fn clean_removes_what_was_generated() {
    let p = Project::new("clean");
    let out = p.ebe(&["clean"]);
    assert_eq!(text(&out.stdout), "Nothing to remove.\n", "{}", text(&out.stderr));
    assert!(p.ebe(&["build"]).status.success());
    assert!(p.root.join(".ebe/build").join(format!("demo{}", std::env::consts::EXE_SUFFIX)).exists());
    assert!(text(&p.ebe(&["daemon", "status"]).stdout).contains("serving"));

    let out = p.ebe(&["clean"]);
    assert_eq!(text(&out.stdout), "Removed .ebe\n", "{}", text(&out.stderr));
    assert!(!p.root.join(".ebe").exists());
    assert!(text(&p.ebe(&["daemon", "status"]).stdout).contains("No daemon is running"));

    // and everything comes back
    assert_eq!(text(&p.ebe(&["run"]).stdout), "Hello, world!\n");
}

#[cfg(unix)]
fn wait_until(description: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {description}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(unix)]
fn drains_blocked_link(name: &str, args: &[&str], expected: &str, clean: bool) {
    let project = Project::new(name);
    let cc = project.base.join("gated-cc");
    std::fs::write(&cc, r#"#!/bin/sh
touch "$EBE_TEST_LINK_GATE/entered"
i=0
while [ ! -f "$EBE_TEST_LINK_GATE/release" ]; do
    i=$((i + 1))
    [ "$i" -lt 400 ] || exit 99
    sleep 0.05
done
exec /usr/bin/cc "$@"
"#).unwrap();
    std::fs::set_permissions(&cc, std::fs::Permissions::from_mode(0o700)).unwrap();
    let build = project.command(&["build"])
        .env("CC", &cc)
        .env("EBE_TEST_LINK_GATE", &project.base)
        .stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().unwrap();
    wait_until("the linker", || project.base.join("entered").exists());
    let socket = std::fs::read_dir(project.runtime.join("ebe")).unwrap().next().unwrap().unwrap().path();

    let mut control = project.command(args)
        .stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().unwrap();
    wait_until("the daemon to stop listening", || UnixStream::connect(&socket).is_err());
    assert!(control.try_wait().unwrap().is_none(), "control replied before the build finished");
    assert!(project.root.join(".ebe").exists());

    std::fs::write(project.base.join("release"), "").unwrap();
    let built = build.wait_with_output().unwrap();
    assert!(built.status.success(), "{}", text(&built.stderr));
    let result = control.wait_with_output().unwrap();
    assert!(result.status.success(), "{}", text(&result.stderr));
    assert_eq!(text(&result.stdout), expected);
    assert_eq!(project.root.join(".ebe").exists(), !clean);
    let restarted = project.ebe(&["run"]);
    assert!(restarted.status.success(), "{}", text(&restarted.stderr));
    assert_eq!(text(&restarted.stdout), "Hello, world!\n");
}

#[cfg(unix)]
#[test]
fn stop_waits_for_an_active_build_and_allows_immediate_restart() {
    drains_blocked_link("stop-busy", &["daemon", "stop"], "Daemon stopped.\n", false);
}

#[cfg(unix)]
#[test]
fn clean_waits_for_an_active_build_and_allows_immediate_restart() {
    drains_blocked_link("clean-busy", &["clean"], "Removed .ebe\n", true);
}

/// A panic in the compiler reaches the command as an internal compiler error that names the
/// file, and the daemon serves the next command.
#[test]
fn an_internal_error_is_reported_and_the_daemon_carries_on() {
    if !cfg!(debug_assertions) {
        return;
    }
    let project = Project::new("ice");
    // the daemon this starts reads the variable for as long as it lives
    let out = project.command(&["check"]).env("EBE_TEST_PANIC", "check:src/main.ebe").output().unwrap();
    let all = format!("{}{}", text(&out.stdout), text(&out.stderr));
    assert!(!out.status.success());
    assert!(all.contains("internal compiler error while checking src/main.ebe"), "{all}");
    let status = project.ebe(&["daemon", "status"]);
    assert!(text(&status.stdout).contains("serving"), "{}", text(&status.stdout));
    let again = project.ebe(&["check"]);
    let all = format!("{}{}", text(&again.stdout), text(&again.stderr));
    assert!(all.contains("internal compiler error while checking src/main.ebe"), "{all}");
    // a daemon without the variable checks the same file cleanly: nothing was stored
    assert!(project.ebe(&["daemon", "stop"]).status.success());
    let clean = project.ebe(&["check"]);
    assert!(clean.status.success(), "{}{}", text(&clean.stdout), text(&clean.stderr));
}

/// The daemon's line in `ebe daemon status` for each compiler build that serves the project.
fn daemon_lines(project: &Project, salt: &str) -> Vec<String> {
    let out = project.command(&["daemon", "status"]).env("EBE_BUILD_ID_SALT", salt).output().unwrap();
    text(&out.stdout).lines().filter(|l| l.contains("serving")).map(str::to_string).collect()
}

/// Two compiler builds (an editor's `ebe` and a terminal's, say) each have a daemon of their
/// own, and neither stops the other's.
#[test]
fn two_compiler_builds_have_a_daemon_each() {
    if !cfg!(debug_assertions) {
        return;
    }
    let project = Project::new("builds");
    let first = project.command(&["check"]).output().unwrap();
    assert!(first.status.success(), "{}", text(&first.stderr));
    let before = daemon_lines(&project, "");
    assert_eq!(before.len(), 1, "{before:?}");

    let other = project.command(&["check"]).env("EBE_BUILD_ID_SALT", "other").output().unwrap();
    assert!(other.status.success(), "{}", text(&other.stderr));
    let both = daemon_lines(&project, "");
    assert_eq!(both.len(), 2, "{both:?}");
    assert_eq!(both.iter().filter(|l| l.contains("another compiler build")).count(), 1, "{both:?}");
    // the first daemon is the one that served before, not a new one
    assert!(both.contains(&before[0]), "{both:?} {before:?}");
    assert!(project.ebe(&["check"]).status.success());
    assert!(daemon_lines(&project, "").contains(&before[0]));
    assert_eq!(std::fs::read_dir(project.root.join(".ebe/builds")).unwrap().count(), 2);

    // stopping this build's daemon leaves the other's
    let stop = project.ebe(&["daemon", "stop"]);
    assert!(text(&stop.stdout).contains("Daemon stopped"), "{}", text(&stop.stdout));
    let left = daemon_lines(&project, "");
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(left[0].contains("another compiler build"), "{left:?}");

    // `--all` stops every build's
    assert!(project.ebe(&["check"]).status.success());
    let stop = project.ebe(&["daemon", "stop", "--all"]);
    assert!(text(&stop.stdout).contains("Daemon stopped"), "{}", text(&stop.stdout));
    assert!(daemon_lines(&project, "").is_empty());
}

/// `ebe clean` stops the daemons of every build before it removes what they made.
#[test]
fn clean_stops_the_daemons_of_every_build() {
    if !cfg!(debug_assertions) {
        return;
    }
    let project = Project::new("cleanall");
    assert!(project.ebe(&["check"]).status.success());
    assert!(project.command(&["check"]).env("EBE_BUILD_ID_SALT", "other").output().unwrap().status.success());
    assert_eq!(daemon_lines(&project, "").len(), 2);
    let out = project.ebe(&["clean"]);
    assert!(text(&out.stdout).contains("Removed .ebe"), "{}{}", text(&out.stdout), text(&out.stderr));
    assert!(!project.root.join(".ebe").exists());
    assert!(daemon_lines(&project, "").is_empty());
}

/// A daemon that starts removes the directories of builds that no daemon serves and that
/// have not been used for a week, and what the workspace held before builds had their own.
#[test]
fn old_builds_are_removed() {
    let project = Project::new("stale");
    let builds = project.root.join(".ebe/builds");
    let stale = builds.join("0.1.0-0000000000000000");
    let recent = builds.join("0.1.0-1111111111111111");
    for dir in [&stale, &recent] {
        std::fs::create_dir_all(dir.join("core")).unwrap();
        std::fs::write(dir.join("cache.redb"), b"").unwrap();
        std::fs::write(dir.join("last-used"), b"").unwrap();
    }
    let week_ago = std::time::SystemTime::now() - Duration::from_secs(8 * 24 * 60 * 60);
    std::fs::File::options().write(true).open(stale.join("last-used")).unwrap().set_modified(week_ago).unwrap();
    std::fs::create_dir_all(project.root.join(".ebe/core")).unwrap();
    std::fs::write(project.root.join(".ebe/cache.redb"), b"").unwrap();
    assert!(project.ebe(&["check"]).status.success());
    // Stale builds are pruned in the background. Stopping waits for the daemon's tasks.
    let stop = project.ebe(&["daemon", "stop"]);
    assert!(stop.status.success(), "{}", text(&stop.stderr));
    assert!(!stale.exists());
    assert!(recent.exists());
    assert!(!project.root.join(".ebe/core").exists());
    assert!(!project.root.join(".ebe/cache.redb").exists());
}
