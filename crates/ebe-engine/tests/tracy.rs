//! `vendor/tracy`: the Tracy profiler's client, built from source, under a safe API.
//!
//! The tests that build a program with the package are ignored, as for the other packages
//! built from C or C++ source (`just test-vendor` runs them): Tracy's client takes some
//! seconds to compile. The programs run without a Tracy GUI connected, as on a machine that
//! only builds: the client records into memory and the program ends when it is done.
//! `TRACY_NO_EXIT=1` would make it wait for a GUI at exit, so the runs set it to `0` whatever
//! the environment says.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::{Workspace, render};
use ebe_engine::{Backend, BuildOptions, BuildProfile};

fn repo(path: &str) -> PathBuf {
    dunce::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)).unwrap()
}

/// A manifest for a program that depends on the tracy package.
fn manifest(name: &str) -> String {
    format!(
        "[package]\nname = \"{name}\"\n\n[dependencies]\ntracy = {{ path = '{}' }}\n",
        repo("vendor/tracy").display()
    )
}

fn read(path: &str) -> String {
    std::fs::read_to_string(repo(path)).unwrap().replace("\r\n", "\n")
}

/// The C functions `tracy::sys` declares, by the names `#[link_name]` gives them.
fn bound_functions() -> Vec<String> {
    let sys = read("vendor/tracy/src/sys/sys.ebe");
    let mut names: Vec<String> = sys
        .lines()
        .filter_map(|line| line.trim().strip_prefix("#[link_name(\""))
        .filter_map(|rest| rest.split_once('"'))
        .map(|(name, _)| name.to_string())
        .collect();
    names.sort();
    names
}

/// Every function `tracy::sys` declares is one `TracyC.h` declares, and one the browser's
/// empty stand-ins define, so that a program for the browser links.
#[test]
fn the_declarations_match_the_header_and_the_browser_stub() {
    let bound = bound_functions();
    assert!(bound.len() >= 25, "{bound:?}");
    let header = read("vendor/tracy/native/tracy/public/tracy/TracyC.h");
    let stub = read("vendor/tracy/native/stub/stub.c");
    // a definition starts at the start of a line and is not a declaration
    let definitions: Vec<&str> = stub
        .lines()
        .filter(|line| {
            line.starts_with(|c: char| c.is_ascii_alphabetic())
                && line.contains(" ___tracy_")
                && !line.ends_with(';')
        })
        .collect();
    for name in &bound {
        assert!(header.contains(&format!(" {name}(")), "TracyC.h declares no {name}");
        assert!(
            definitions.iter().any(|line| line.contains(&format!(" {name}("))),
            "stub.c defines no {name}"
        );
    }
    assert_eq!(
        definitions.len(),
        bound.len(),
        "stub.c defines functions tracy::sys does not declare: {definitions:#?}"
    );
}

struct Run {
    stdout: String,
    stderr: String,
    code: Option<i32>,
}

/// Run a built program with `args`, ended (and the test failed) after a minute.
fn run(exe: &Path, args: &[&str]) -> Run {
    let child = Command::new(exe)
        .args(args)
        .env("TRACY_NO_EXIT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let id = child.id();
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(child.wait_with_output());
    });
    let started = Instant::now();
    let Ok(output) = receive.recv_timeout(Duration::from_secs(60)) else {
        let _ = Command::new(if cfg!(windows) { "taskkill" } else { "kill" })
            .args(if cfg!(windows) {
                vec!["/F".to_string(), "/PID".to_string(), id.to_string()]
            } else {
                vec!["-9".to_string(), id.to_string()]
            })
            .status();
        panic!("{} did not finish within a minute", exe.display());
    };
    let output = output.unwrap();
    eprintln!("{} ran in {:?}", exe.display(), started.elapsed());
    Run {
        stdout: String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
        stderr: String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n"),
        code: output.status.code(),
    }
}

/// The ways the tests build a program: Cranelift, and LLVM unoptimised and optimised where
/// the compiler has LLVM.
fn variants() -> Vec<BuildOptions> {
    let mut out = vec![BuildOptions::default()];
    if cfg!(feature = "llvm") {
        for profile in [BuildProfile::Dev, BuildProfile::Release] {
            out.push(BuildOptions { backend: Backend::Llvm, profile, ..BuildOptions::default() });
        }
    }
    out
}

/// Build the program in `ws` each way and run it with `args`; every run gives the same
/// output, which is returned.
fn build_and_run(ws: &Workspace, args: &[&str]) -> Run {
    let engine = ws.engine();
    let mut first: Option<Run> = None;
    for options in variants() {
        let result = engine.build_with(options);
        let Some(exe) = &result.output else {
            panic!("build failed ({:?}):\n{}", options.backend, render(&ws.root, &result));
        };
        let run = run(exe, args);
        match &first {
            None => first = Some(run),
            Some(first) => {
                assert_eq!(run.stdout, first.stdout, "{:?} {:?}", options.backend, options.profile);
                assert_eq!(run.code, first.code, "{:?} {:?}", options.backend, options.profile);
            }
        }
    }
    first.unwrap()
}

/// `vendor/tracy/examples/demo` runs a few frames, with zones on two threads, frame marks, plots,
/// messages and memory events, and ends with no GUI connected.
#[test]
#[ignore = "builds Tracy from source"]
fn the_demo_runs_a_few_frames_without_a_profiler() {
    let main = std::fs::read_to_string(repo("vendor/tracy/examples/demo/main.ebe")).unwrap();
    let ws = Workspace::with_manifest(&manifest("tracy-demo"), &[("src/main.ebe", &main)]);
    let out = build_and_run(&ws, &["5"]);
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 3, "{}", out.stdout);
    assert_eq!(lines[0], "tracy enabled: true");
    assert!(lines[1].starts_with("5 frames, 500 particles, "), "{}", out.stdout);
    assert_eq!(lines[2], "jobs ran: true");
}

/// The rest of the API, called the way a program would; none of it fails without a GUI.
const API: &str = r#"
use tracy;
use tracy::{Plot, PlotFormat, Zone};

static FPS: Plot = Plot::new("fps");

fn nested(depth: u32) {
    let zone = tracy::zone("nested");
    zone.value(depth as u64);
    if depth > 0 {
        nested(depth - 1);
    }
}

fn located() -> Zone {
    tracy::zone("located")
}

fn main() {
    tracy::set_thread_name("api test");
    tracy::app_info("built by the engine tests");
    println("connected: {}", tracy::is_connected());
    {
        let zone = tracy::zone_with_callstack("outer", 8);
        zone.text("some text");
        zone.text(format("made at {}", "run time").as_str());
        zone.name("renamed");
        zone.color(0x102030);
        println("active: {}", zone.is_active());
        nested(3);
        let _inner = tracy::zone_colored("inner", 0xff0000);
        let _dynamic = tracy::zone(format("zone {}", 7).as_str());
        let _empty = tracy::zone("");
    }
    {
        let _z = located();
    }
    for i in 0..3 {
        let _frame = tracy::frame("loading");
        tracy::frame_mark_named("physics");
        tracy::plot("value", i as f64 * 0.5);
        tracy::plot_int("count", i as i64);
        FPS.set(60.0);
        FPS.set_int(60);
        tracy::frame_mark();
    }
    tracy::plot_config("value", PlotFormat::Percentage, true, true, 0x00ff00);
    let memory = Plot::with_config("heap", PlotFormat::Memory, false, false, 0);
    memory.set_int(1 << 20);
    tracy::message("hello");
    tracy::message_colored("red", 0xff0000);
    let block: Vec<u8> = Vec::with_capacity(64);
    tracy::memory_alloc(block.as_ptr() as usize, 64);
    tracy::memory_free(block.as_ptr() as usize);
    tracy::memory_alloc_named(block.as_ptr() as usize, 64, "arena");
    tracy::memory_discard("arena");
    let mut pixels: Vec<u8> = Vec::new();
    pixels.resize(8 * 4 * 4, 0);
    tracy::frame_image(pixels.as_slice(), 8, 4, 0, false);
    println("done");
}
"#;

#[test]
#[ignore = "builds Tracy from source"]
fn every_function_runs_without_a_profiler() {
    let ws = Workspace::with_manifest(&manifest("api"), &[("src/main.ebe", API)]);
    let out = build_and_run(&ws, &[]);
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    assert_eq!(out.stdout, "connected: false\nactive: true\ndone\n");
}

/// Tracy's crash handler is left out: a panic in a program that profiles ends it the way
/// it ends any other, with Ebe's report (Tracy's handler would take the `abort` over on
/// Linux, wait for a GUI to fetch a crash report and end the program from its own thread).
#[test]
#[ignore = "builds Tracy from source"]
fn a_panic_is_reported_by_ebe() {
    let main = "use tracy;\n\nfn main() {\n    let _zone = tracy::zone(\"doomed\");\n    let v: Vec<i32> = Vec::new();\n    println(\"{}\", v[3]);\n}\n";
    let ws = Workspace::with_manifest(&manifest("doomed"), &[("src/main.ebe", main)]);
    let result = ws.engine().build_with(BuildOptions::default());
    let Some(exe) = &result.output else {
        panic!("build failed:\n{}", render(&ws.root, &result));
    };
    let out = run(exe, &[]);
    assert!(out.stderr.starts_with("panic at src/main.ebe:6"), "{}", out.stderr);
    assert_ne!(out.code, Some(0));
}
