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
    /// Stands in for `EBE_RUNTIME_DIR` (`LOCALAPPDATA` on Windows), so the test owns the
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
            .env("EBE_RUNTIME_DIR", &self.runtime)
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
    let sockets = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "sock"));
    assert_eq!(sockets.count(), 1, "one socket");

    // a file where the directory should be is refused rather than replaced
    let _ = p.ebe(&["daemon", "stop"]);
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::write(&dir, "not a directory").unwrap();
    let out = p.ebe(&["check"]);
    assert!(!out.status.success());
    assert!(
        text(&out.stderr).contains("refusing to use it for the daemon socket"),
        "{}",
        text(&out.stderr)
    );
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
    assert!(
        p.root.join(".ebe/build").join(format!("demo{}", std::env::consts::EXE_SUFFIX)).exists()
    );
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
fn drains_blocked_link(name: &str, args: &[&str], expected: &str, clean: bool, race_start: bool) {
    let project = Project::new(name);
    let cc = project.base.join("gated-cc");
    std::fs::write(
        &cc,
        r#"#!/bin/sh
touch "$EBE_TEST_LINK_GATE/entered"
i=0
while [ ! -f "$EBE_TEST_LINK_GATE/release" ]; do
    i=$((i + 1))
    [ "$i" -lt 400 ] || exit 99
    sleep 0.05
done
exec /usr/bin/cc "$@"
"#,
    )
    .unwrap();
    std::fs::set_permissions(&cc, std::fs::Permissions::from_mode(0o700)).unwrap();
    let build_args: &[&str] =
        if race_start { &["build", "--no-default-features"] } else { &["build"] };
    let build = project
        .command(build_args)
        .env("CC", &cc)
        .env("EBE_TEST_LINK_GATE", &project.base)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    wait_until("the linker", || project.base.join("entered").exists());
    let socket = std::fs::read_dir(project.runtime.join("ebe"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "sock"))
        .unwrap();

    let mut control =
        project.command(args).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    wait_until("the daemon to stop listening", || UnixStream::connect(&socket).is_err());
    assert!(control.try_wait().unwrap().is_none(), "control replied before the build finished");
    assert!(project.root.join(".ebe").exists());

    let queued = race_start.then(|| {
        project
            .command(&["check", "--target", "wasm"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    });
    std::fs::write(project.base.join("release"), "").unwrap();
    let built = build.wait_with_output().unwrap();
    assert!(built.status.success(), "{}", text(&built.stderr));
    let result = control.wait_with_output().unwrap();
    assert!(result.status.success(), "{}", text(&result.stderr));
    assert_eq!(text(&result.stdout), expected);
    if let Some(queued) = queued {
        let checked = queued.wait_with_output().unwrap();
        assert!(checked.status.success(), "{}", text(&checked.stderr));
        let running = daemon_lines(&project, "");
        assert_eq!(running.len(), 1, "{running:?}");
        assert!(running[0].contains("wasm32-emscripten"), "{running:?}");
        assert_eq!(text(&project.ebe(&["lsp", "current"]).stdout).trim(), "host");
    } else {
        assert_eq!(project.root.join(".ebe").exists(), !clean);
    }
    let restarted = project.ebe(&["run"]);
    assert!(restarted.status.success(), "{}", text(&restarted.stderr));
    assert_eq!(text(&restarted.stdout), "Hello, world!\n");
}

#[cfg(unix)]
#[test]
fn stop_waits_for_an_active_build_and_allows_immediate_restart() {
    drains_blocked_link("stop-busy", &["daemon", "stop"], "Daemon stopped.\n", false, false);
}

#[cfg(unix)]
#[test]
fn clean_waits_for_an_active_build_and_allows_immediate_restart() {
    drains_blocked_link("clean-busy", &["clean"], "Removed .ebe\n", true, false);
}

#[cfg(unix)]
#[test]
fn clean_drains_configured_builds_while_a_new_configuration_starts() {
    drains_blocked_link("clean-race", &["clean"], "Removed .ebe\n", true, true);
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
    let out =
        project.command(&["check"]).env("EBE_TEST_PANIC", "check:src/main.ebe").output().unwrap();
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
    let out =
        project.command(&["daemon", "status"]).env("EBE_BUILD_ID_SALT", salt).output().unwrap();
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

/// A feature the project does not have is refused before a daemon is started for it: one
/// would only wait out its idle time.
#[test]
fn a_feature_the_project_lacks_starts_no_daemon() {
    let project = Project::new("nofeature");
    std::fs::write(
        project.root.join("ebe.toml"),
        "[package]\nname = \"demo\"\n\n[features]\ndefault = [\"loud\"]\nloud = []\n",
    )
    .unwrap();
    for command in ["build", "run", "test"] {
        let out = project.ebe(&[command, "--features", "nope"]);
        assert!(!out.status.success());
        assert_eq!(text(&out.stderr), "error: the project has no feature `nope`\n", "{command}");
    }
    assert!(daemon_lines(&project, "").is_empty(), "{:?}", daemon_lines(&project, ""));
    // one it has gets a daemon of its own, beside the default's
    let out = project.ebe(&["build", "--features", "loud", "--no-default-features"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let lines = daemon_lines(&project, "");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("features=loud"), "{lines:?}");
    assert!(project.ebe(&["daemon", "stop", "--all"]).status.success());
}

/// `ebe clean` stops the daemons of every build before it removes what they made.
#[test]
fn clean_stops_the_daemons_of_every_build() {
    if !cfg!(debug_assertions) {
        return;
    }
    let project = Project::new("cleanall");
    assert!(project.ebe(&["check"]).status.success());
    assert!(
        project
            .command(&["check"])
            .env("EBE_BUILD_ID_SALT", "other")
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(daemon_lines(&project, "").len(), 2);
    let out = project.ebe(&["clean"]);
    assert!(
        text(&out.stdout).contains("Removed .ebe"),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    assert!(!project.root.join(".ebe").exists());
    assert!(daemon_lines(&project, "").is_empty());
}

/// The sockets in `dir/ebe`.
#[cfg(unix)]
fn sockets(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir.join("ebe"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "sock"))
        .collect()
}

/// The process of the daemon that `ebe daemon status` lists, which is the only one.
#[cfg(unix)]
fn daemon_pid(project: &Project) -> String {
    let lines = daemon_lines(project, "");
    assert_eq!(lines.len(), 1, "{lines:?}");
    lines[0].split_once("(pid ").and_then(|(_, rest)| rest.split_once(')')).unwrap().0.to_owned()
}

/// A daemon started by a command with a runtime directory of its own (an agent in a sandbox)
/// serves the commands that compute another socket: they read where it listens.
#[cfg(unix)]
#[test]
fn a_command_reaches_a_daemon_that_listens_elsewhere() {
    let p = Project::new("elsewhere");
    let other = p.runtime.join("other");
    let started = p.command(&["check"]).env("EBE_RUNTIME_DIR", &other).output().unwrap();
    assert!(started.status.success(), "{}", text(&started.stderr));
    assert_eq!(sockets(&other).len(), 1);
    let pid = daemon_pid(&p);

    let waiting = Instant::now();
    let out = p.ebe(&["run"]);
    assert_eq!(text(&out.stdout), "Hello, world!\n", "{}", text(&out.stderr));
    assert!(waiting.elapsed() < Duration::from_secs(60), "took {:?}", waiting.elapsed());
    assert_eq!(daemon_pid(&p), pid, "the same daemon served");
    assert!(sockets(&p.runtime).is_empty());
}

/// Neither `TMPDIR` nor `XDG_RUNTIME_DIR` chooses the directory of the socket, so commands
/// that differ in them find one daemon and take the same locks.
#[cfg(unix)]
#[test]
fn the_temporary_and_runtime_directories_do_not_move_the_socket() {
    let p = Project::new("fixed-dir");
    let one = p.runtime.join("one");
    let two = p.runtime.join("two");
    std::fs::create_dir_all(&one).unwrap();
    std::fs::create_dir_all(&two).unwrap();
    // in the user's own directory, as a command without the override has it
    let command = |args: &[&str], dir: &Path| {
        p.command(args)
            .env_remove("EBE_RUNTIME_DIR")
            .env("TMPDIR", dir)
            .env("XDG_RUNTIME_DIR", dir)
            .output()
            .unwrap()
    };
    let first = command(&["check"], &one);
    let status = command(&["daemon", "status"], &two);
    let stop = command(&["daemon", "stop"], &two);
    assert!(first.status.success(), "{}", text(&first.stderr));
    assert_eq!(
        text(&status.stdout).lines().filter(|l| l.contains("serving")).count(),
        1,
        "{}",
        text(&status.stdout)
    );
    assert!(text(&stop.stdout).contains("Daemon stopped"), "{}", text(&stop.stdout));
    for dir in [&one, &two] {
        assert_eq!(
            std::fs::read_dir(dir).unwrap().count(),
            0,
            "nothing was put in {}",
            dir.display()
        );
    }
}

/// A daemon keeps the `EBE_RUNTIME_DIR` of the command that started it. `ebe clean` without
/// it computes another socket, and still stops that daemon.
#[cfg(unix)]
#[test]
fn clean_stops_a_daemon_started_with_another_runtime_dir() {
    let p = Project::new("clean-runtime");
    let other = p.runtime.join("other");
    let started = p.command(&["check"]).env("EBE_RUNTIME_DIR", &other).output().unwrap();
    assert!(started.status.success(), "{}", text(&started.stderr));
    assert_eq!(sockets(&other).len(), 1, "the daemon listens in the other runtime directory");

    let out = p.ebe(&["clean"]);
    assert!(out.status.success(), "{} {}", text(&out.stdout), text(&out.stderr));
    assert_eq!(text(&out.stdout), "Removed .ebe\n", "{}", text(&out.stderr));
    assert!(!p.root.join(".ebe").exists());
}

/// A daemon whose socket file is gone holds its workspace lock where nothing can reach it.
/// The next command stops it and starts another.
#[cfg(unix)]
#[test]
fn a_command_replaces_a_daemon_whose_socket_is_gone() {
    let p = Project::new("replaced");
    let out = p.ebe(&["check"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let pid = daemon_pid(&p);
    let [socket] = &sockets(&p.runtime)[..] else { panic!("one socket") };
    std::fs::remove_file(socket).unwrap();

    let waiting = Instant::now();
    let out = p.ebe(&["run"]);
    assert_eq!(text(&out.stdout), "Hello, world!\n", "{}", text(&out.stderr));
    assert!(waiting.elapsed() < Duration::from_secs(60), "took {:?}", waiting.elapsed());
    assert_ne!(daemon_pid(&p), pid);
}

/// A command that may not connect to the daemon, as in a sandbox, says at once which daemon
/// it is and where it listens, and leaves it running.
#[cfg(unix)]
#[test]
fn a_daemon_that_may_not_be_reached_is_reported_and_left_running() {
    // SAFETY: `geteuid` has no preconditions. The superuser may connect to any socket.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let p = Project::new("denied");
    let out = p.ebe(&["check"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let pid = daemon_pid(&p);
    let [socket] = &sockets(&p.runtime)[..] else { panic!("one socket") };
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o000)).unwrap();

    let waiting = Instant::now();
    let out = p.ebe(&["check"]);
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!out.status.success());
    let stderr = text(&out.stderr);
    for part in [
        "could not reach the Ebe daemon",
        &format!("(pid {pid})"),
        &socket.display().to_string(),
        "ebe daemon stop",
        "daemon.log",
    ] {
        assert!(stderr.contains(part), "no {part:?} in {stderr}");
    }
    assert!(waiting.elapsed() < Duration::from_secs(30), "took {:?}", waiting.elapsed());
    assert!(p.ebe(&["check"]).status.success());
    assert_eq!(daemon_pid(&p), pid);
}

/// A daemon whose socket file is gone holds its workspace lock where nothing can reach it.
/// `ebe clean` stops it by signal.
#[cfg(unix)]
#[test]
fn clean_stops_a_daemon_whose_socket_is_gone() {
    let p = Project::new("clean-no-socket");
    let out = p.ebe(&["check"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let dir = p.runtime.join("ebe");
    let sockets: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "sock"))
        .collect();
    assert_eq!(sockets.len(), 1);
    // the daemon still holds its workspace lock, and nothing reaches it any more
    std::fs::remove_file(&sockets[0]).unwrap();

    let out = p.ebe(&["clean"]);
    assert!(out.status.success(), "{} {}", text(&out.stdout), text(&out.stderr));
    assert_eq!(text(&out.stdout), "Removed .ebe\n", "{}", text(&out.stderr));
    assert!(!p.root.join(".ebe").exists());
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
    std::fs::File::options()
        .write(true)
        .open(stale.join("last-used"))
        .unwrap()
        .set_modified(week_ago)
        .unwrap();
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

/// What an installer runs before it replaces `ebe`: every daemon of the user stops, of any
/// workspace and build, from wherever the command runs.
#[test]
fn stop_everywhere_stops_every_build_from_outside_a_project() {
    let p = Project::new("everywhere");
    let out = p.ebe(&["check"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    // a second build (in tests, a salt stands in for another compiler)
    let out = p.command(&["check"]).env("EBE_BUILD_ID_SALT", "other").output().unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    let out = p.ebe(&["daemon", "status"]);
    assert_eq!(text(&out.stdout).lines().count(), 2, "{}", text(&out.stdout));
    let out = p.command(&["daemon", "stop", "--everywhere"]).current_dir(&p.base).output().unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "Stopped 2 daemons.\n");
    let out = p.ebe(&["daemon", "status"]);
    assert_eq!(text(&out.stdout), "No daemon is running for this workspace.\n");
    let out = p.command(&["daemon", "stop", "--everywhere"]).current_dir(&p.base).output().unwrap();
    assert_eq!(text(&out.stdout), "No daemon is running.\n");
}

#[test]
fn explicit_and_recent_build_configurations_are_workspace_state() {
    let p = Project::new("lsp-config");
    let manifest = p.root.join("ebe.toml");
    let mut contents = std::fs::read_to_string(&manifest).unwrap();
    contents.push_str("\n[features]\nfast = []\neditor = []\n");
    std::fs::write(&manifest, contents).unwrap();
    let current = || -> serde_json::Value {
        let out = p.ebe(&["lsp", "current", "--json"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        serde_json::from_slice(&out.stdout).unwrap()
    };
    assert_eq!(current()["target"], "host");
    let selected = p.ebe(&[
        "lsp",
        "select",
        "web",
        "--features",
        "fast,editor",
        "--features",
        "fast",
        "--no-default-features",
    ]);
    assert!(selected.status.success(), "{}", text(&selected.stderr));
    let selected = current();
    assert_eq!(
        selected,
        serde_json::json!({
            "target": "wasm32-emscripten", "features": ["editor", "fast"], "noDefaultFeatures": true,
        })
    );
    assert!(daemon_lines(&p, "").is_empty());

    assert!(p.ebe(&["check", "--target", "wasm"]).status.success());
    assert!(p.ebe(&["test", "--features", "fast", "--no-run"]).status.success());
    assert_eq!(current(), selected);
    let build = p.ebe(&["build", "--no-default-features", "--features", "editor,fast"]);
    assert!(build.status.success(), "{}", text(&build.stderr));
    assert_eq!(current()["target"], "host");
    assert_eq!(current()["features"], selected["features"]);
    let before = daemon_lines(&p, "");
    assert_eq!(before.len(), 3, "{before:?}");

    let build =
        p.ebe(&["build", "--features", "fast", "--features", "editor", "--no-default-features"]);
    assert!(build.status.success(), "{}", text(&build.stderr));
    assert_eq!(daemon_lines(&p, ""), before);
    std::fs::write(p.root.join("src/main.ebe"), "fn main() { let x: i32 = true; }").unwrap();
    assert!(!p.ebe(&["run"]).status.success());
    assert_eq!(
        current(),
        serde_json::json!({"target": "host", "features": [], "noDefaultFeatures": false})
    );
    assert!(!p.ebe(&["bundle", "--features", "editor"]).status.success());
    assert_eq!(current()["features"], serde_json::json!(["editor"]));
    assert!(p.ebe(&["daemon", "stop"]).status.success());
    assert!(daemon_lines(&p, "").is_empty());
    assert_eq!(current()["features"], serde_json::json!(["editor"]));
    assert!(p.ebe(&["clean"]).status.success());
    assert_eq!(current()["features"], serde_json::json!([]));
}

#[cfg(unix)]
#[test]
fn configured_builds_use_the_submitting_terminals_linker_environment() {
    let p = Project::new("lsp-context");
    let args = ["build", "--no-default-features"];
    let first = p.ebe(&args);
    assert!(first.status.success(), "{}", text(&first.stderr));
    let before = daemon_lines(&p, "");
    assert_eq!(before.len(), 1);
    let broken_cc = p.base.join("broken-cc");
    std::fs::write(&broken_cc, "#!/bin/sh\necho configured-linker-was-used >&2\nexit 19\n")
        .unwrap();
    std::fs::set_permissions(&broken_cc, std::fs::Permissions::from_mode(0o700)).unwrap();
    let second = p.command(&args).env("CC", &broken_cc).output().unwrap();
    assert!(!second.status.success());
    assert!(
        text(&second.stderr).contains("configured-linker-was-used"),
        "{}",
        text(&second.stderr)
    );
    let after = daemon_lines(&p, "");
    assert_eq!(after.len(), 1);
    assert_ne!(before, after);
    let third = p.ebe(&args);
    assert!(third.status.success(), "{}", text(&third.stderr));
}

/// What a terminal, an editor or a benchmark tool sets besides is no part of a build: the
/// configured daemon keeps serving, and its builds stay as they were.
#[cfg(unix)]
#[test]
fn configured_builds_keep_their_daemon_when_another_variable_changes() {
    let p = Project::new("other-variable");
    let args = ["build", "--no-default-features"];
    let first = p.ebe(&args);
    assert!(first.status.success(), "{}", text(&first.stderr));
    let before = daemon_lines(&p, "");
    assert_eq!(before.len(), 1);
    for run in ["1", "2"] {
        let again = p
            .command(&args)
            .env("HYPERFINE_RANDOMIZED_ENVIRONMENT_OFFSET", run)
            .env("TERM_SESSION_ID", run)
            .output()
            .unwrap();
        assert!(again.status.success(), "{}", text(&again.stderr));
    }
    assert_eq!(daemon_lines(&p, ""), before);
}

#[test]
fn different_feature_selections_build_side_by_side() {
    let p = Project::new("configurations");
    let manifest = p.root.join("ebe.toml");
    let mut contents = std::fs::read_to_string(&manifest).unwrap();
    contents.push_str("\n[features]\neditor = []\n");
    std::fs::write(&manifest, contents).unwrap();

    let build = |features: &[&str]| {
        p.command(&["build", "--format", "json"])
            .args(features)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    };
    let default = build(&[]);
    let configured = build(&["--features", "editor"]);
    let executable = |build: std::process::Child| {
        let out = build.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", text(&out.stderr));
        let output = text(&out.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .find_map(|line| line["output"].as_str().map(PathBuf::from))
            .unwrap();
        assert!(output.is_file(), "{}", output.display());
        output
    };
    assert_ne!(executable(default), executable(configured));
    assert_eq!(daemon_lines(&p, "").len(), 2);
}
