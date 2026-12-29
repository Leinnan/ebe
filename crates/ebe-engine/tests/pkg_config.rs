//! `pkg_config` under `[native]`: the compiler and linker arguments of system libraries come
//! from `pkg-config`.
//!
//! One test in a process of its own: it points `PKG_CONFIG` at a script.
#![cfg(unix)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::process::Command;

use common::{Workspace, render, run_workspace};

const MAIN: &str = r#"
extern "C" {
    fn calc(v: i32) -> i32;
}

fn main() {
    println("{}", unchecked { calc(5) });
}
"#;

const CALC: &str = "#include \"scale.h\"\nint extra(int v);\nint calc(int v) { return extra(v) * SCALE + OFFSET; }\n";

fn manifest(module: &str) -> String {
    manifest_with(module, "")
}

fn manifest_with(module: &str, more: &str) -> String {
    // the section of the other system must never be looked up
    let other = if cfg!(target_os = "macos") { "linux" } else { "macos" };
    format!(
        "[package]\nname = \"app\"\n\n[native]\nsources = [\"native/calc.c\"]\n\
         pkg_config = [\"{module}\"]\n{more}\n[native.{other}]\npkg_config = [\"never\"]\n"
    )
}

/// A stand-in for `pkg-config` that knows one library, `extra`, and logs how it is called.
fn write_script(ws: &Workspace, offset: i32) {
    let root = ws.root.display();
    let script = format!(
        "#!/bin/sh\n\
         echo \"$@ path=$PKG_CONFIG_PATH\" >> '{root}/tools/log'\n\
         mode=\"$1\"\n\
         shift\n\
         for module in \"$@\"; do\n\
         \x20   if [ \"$module\" != extra ]; then\n\
         \x20       echo \"Package $module was not found in the pkg-config search path.\" >&2\n\
         \x20       exit 1\n\
         \x20   fi\n\
         done\n\
         case \"$mode\" in\n\
         \x20   --cflags) echo '-DOFFSET={offset} -I{root}/sys\\ include' ;;\n\
         \x20   --libs) echo '-L{root}/sys\\ lib -lextra' ;;\n\
         esac\n"
    );
    ws.write("tools/pkg-config", &script);
    let path = ws.path("tools/pkg-config");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// The system library the script describes: `sys lib/libextra.a`.
fn build_library(ws: &Workspace) {
    ws.write("sys lib/extra.c", "int extra(int v) { return v + 1; }\n");
    let cc = std::env::var("CC").unwrap_or_else(|_| "cc".to_string());
    let dir = ws.path("sys lib");
    let status =
        Command::new(&cc).current_dir(&dir).args(["-c", "extra.c", "-o", "extra.o"]).status();
    assert!(status.unwrap().success());
    let status =
        Command::new("ar").current_dir(&dir).args(["rcs", "libextra.a", "extra.o"]).status();
    assert!(status.unwrap().success());
}

fn log(ws: &Workspace) -> String {
    std::fs::read_to_string(ws.path("tools/log")).unwrap_or_default()
}

#[test]
fn system_libraries_are_found_with_pkg_config() {
    let ws = Workspace::with_manifest(
        &manifest("extra"),
        &[
            ("src/main.ebe", MAIN),
            ("native/calc.c", CALC),
            ("sys include/scale.h", "#define SCALE 3\n"),
        ],
    );
    write_script(&ws, 100);
    build_library(&ws);
    // SAFETY: this is the only test of the process, and nothing else reads the environment
    // while it is being changed.
    unsafe { std::env::set_var("PKG_CONFIG", ws.path("tools/pkg-config")) };

    // checking asks nothing of the system
    let diagnostics = ws.engine().diagnostics(ebe_engine::View::Disk);
    assert!(diagnostics.values().all(|d| d.is_empty()), "{diagnostics:?}");
    assert_eq!(log(&ws), "");

    // the compiler gets the `--cflags` (a definition and a directory with a blank in its
    // name) and the linker the `--libs`
    assert_eq!(run_workspace(&ws).stdout, "118\n");
    let calls = log(&ws);
    assert!(
        calls.contains("--cflags extra path=") && calls.contains("--libs extra path="),
        "{calls}"
    );
    assert!(!calls.contains("never"), "{calls}");

    // a different answer is a different library
    let engine = ws.engine();
    assert!(engine.build().output.is_some());
    assert_eq!(engine.counters().native, 0);
    write_script(&ws, 200);
    engine.reset_counters();
    let result = engine.build();
    let Some(exe) = &result.output else { panic!("build failed:\n{}", render(&ws.root, &result)) };
    let out = Command::new(exe).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "218\n");
    assert_eq!(engine.counters().native, 1);

    // The header also invalidates the archive when the pkg-config answers are unchanged.
    ws.write("sys include/scale.h", "#define SCALE 4\n");
    engine.reset_counters();
    let result = engine.build();
    let out = Command::new(result.output.unwrap()).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "224\n");
    assert_eq!(engine.counters().native, 1);
    drop(engine);

    // a library the system does not have
    ws.write("ebe.toml", &manifest("missing"));
    let text = render(&ws.root, &ws.engine().build());
    assert!(text.contains("package `app` needs the system libraries `missing`"), "{text}");
    assert!(text.contains("Package missing was not found"), "{text}");
    assert!(text.contains("install their development packages"), "{text}");

    // directories of `pkg_config_path` that exist are searched first, and the hint is what
    // the error says to do
    ws.write("pc/placeholder.pc", "");
    unsafe { std::env::set_var("PKG_CONFIG_PATH", "/from/environment") };
    ws.write(
        "ebe.toml",
        &manifest_with(
            "missing",
            "pkg_config_path = [\"pc\", \"absent\"]\npkg_config_hint = \"run the installer\"\n",
        ),
    );
    let text = render(&ws.root, &ws.engine().build());
    assert!(text.contains("run the installer"), "{text}");
    assert!(!text.contains("install their development packages"), "{text}");
    let searched = format!("path={}:/from/environment", ws.path("pc").display());
    assert!(log(&ws).contains(&searched), "{}", log(&ws));
    assert!(!log(&ws).contains("absent"), "{}", log(&ws));

    // something that is not a library name
    ws.write("ebe.toml", &manifest("--version"));
    let text = render(&ws.root, &ws.engine().build());
    assert!(
        text.contains("`--version` in `pkg_config` of package `app` is not a library name"),
        "{text}"
    );

    // no pkg-config at all
    ws.write("ebe.toml", &manifest("extra"));
    unsafe { std::env::set_var("PKG_CONFIG", ws.path("tools/no-such-program")) };
    let text = render(&ws.root, &ws.engine().build());
    assert!(text.contains("package `app` needs `pkg-config` to find `extra`"), "{text}");
    assert!(text.contains("install pkg-config or set `PKG_CONFIG`"), "{text}");
}
