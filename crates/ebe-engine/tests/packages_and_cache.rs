mod common;

use common::{Workspace, render, run_workspace};
use ebe_engine::Counters;

const GEOMETRY: &str = r#"
#[copy]
pub struct Point { pub x: i32, pub y: i32 }

impl Point {
    pub fn manhattan(&self) -> i32 { abs(self.x) + abs(self.y) }
}

fn abs(v: i32) -> i32 { if v < 0 { 0 - v } else { v } }

pub fn origin() -> Point { Point { x: 0, y: 0 } }
"#;

const MAIN: &str = r#"
use geometry::Point;
use geometry;

fn helper() -> i32 { 1 }

fn main() {
    let p = Point { x: 3, y: -4 };
    println("{} {} {}", p.manhattan(), geometry::origin(), helper());
}
"#;

fn workspace() -> Workspace {
    Workspace::new(&[("src/main.ebe", MAIN), ("src/geometry/point.ebe", GEOMETRY)])
}

#[test]
fn packages_and_visibility() {
    let ws = workspace();
    let out = run_workspace(&ws);
    assert_eq!(out.stdout, "7 Point { x: 0, y: 0 } 1\n");

    ws.write("src/main.ebe", "use geometry;\nfn main() { println(\"{}\", geometry::abs(1)); }\n");
    let result = ws.engine().build();
    let text = render(&ws.root, &result);
    assert!(text.contains("`abs` is private to package `geometry`"), "{text}");
}

#[test]
fn incremental_rebuilds() {
    let ws = workspace();
    let engine = ws.engine();
    assert!(engine.build().output.is_some());
    let first = engine.counters();
    assert!(
        first.parse > 2 && first.checked > 2 && first.objects >= 2 && first.links == 1,
        "{first:?}"
    );

    // nothing changed: nothing is recomputed
    engine.reset_counters();
    assert!(engine.build().output.is_some());
    assert_eq!(engine.counters(), Counters::default());

    // editing one function body re-checks and re-generates exactly that file
    ws.write("src/main.ebe", &MAIN.replace("fn helper() -> i32 { 1 }", "fn helper() -> i32 { 2 }"));
    engine.reset_counters();
    let result = engine.build();
    assert!(result.output.is_some(), "{}", render(&ws.root, &result));
    let c = engine.counters();
    assert_eq!((c.parse, c.items, c.checked, c.objects, c.links), (1, 1, 1, 1, 1), "{c:?}");
    assert_eq!(c.instances, 0, "no generic instance changed: {c:?}");
    let out = std::process::Command::new(result.output.unwrap()).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "7 Point { x: 0, y: 0 } 2\n");

    // changing a type definition invalidates the package and its dependents, but not core
    ws.write(
        "src/geometry/point.ebe",
        &GEOMETRY
            .replace("pub y: i32 }", "pub y: i32, pub z: i32 }")
            .replace("y: 0 }", "y: 0, z: 0 }"),
    );
    ws.write("src/main.ebe", &MAIN.replace("y: -4 }", "y: -4, z: 9 }"));
    engine.reset_counters();
    let result = engine.build();
    assert!(result.output.is_some(), "{}", render(&ws.root, &result));
    let c = engine.counters();
    assert_eq!((c.parse, c.checked), (2, 2), "{c:?}");
}

#[test]
fn cache_survives_restart() {
    let ws = workspace();
    {
        let engine = ws.engine();
        assert!(engine.build().output.is_some());
    }
    // a fresh engine (as after a daemon restart) is served entirely from redb: its check
    // decodes what was stored (a build alone would be answered by the build memo)
    let engine = ws.engine();
    assert!(engine.diagnostics(ebe_engine::View::Disk).values().all(|d| d.is_empty()));
    let result = engine.build();
    assert!(result.output.is_some());
    let c = engine.counters();
    assert_eq!(
        (c.parse, c.items, c.packages, c.checked, c.objects, c.instances, c.links),
        (0, 0, 0, 0, 0, 0, 0),
        "{c:?}"
    );
    assert!(c.disk_hits > 0);
}

#[test]
fn an_unchanged_project_after_a_restart_is_answered_without_planning() {
    let ws =
        Workspace::new(&[("src/main.ebe", "fn main() { let unused = 1; println(\"memo\"); }\n")]);
    let first = {
        let engine = ws.engine();
        let result = engine.build();
        assert!(result.output.is_some(), "{}", render(&ws.root, &result));
        result
    };
    // nothing changed: the first build of a fresh engine decodes nothing and links nothing,
    // and says what the last build said
    let engine = ws.engine();
    let result = engine.build();
    assert_eq!(result.output, first.output);
    assert_eq!(result.diagnostics, first.diagnostics);
    assert!(render(&ws.root, &result).contains("unused variable"), "{}", render(&ws.root, &result));
    let c = engine.counters();
    assert_eq!((c.parse, c.checked, c.plans, c.links, c.disk_hits), (0, 0, 0, 0, 0), "{c:?}");
    drop(engine);

    // a changed source is built as usual
    ws.write("src/main.ebe", "fn main() { println(\"memo changed\"); }\n");
    let engine = ws.engine();
    let result = engine.build();
    let run = std::process::Command::new(result.output.unwrap()).output().unwrap();
    assert_eq!(run.stdout, b"memo changed\n");
    assert!(engine.counters().links == 1);
    drop(engine);

    // and so is a program that was replaced
    let output = first.output.unwrap();
    std::fs::write(&output, b"not the program").unwrap();
    let engine = ws.engine();
    let result = engine.build();
    let run = std::process::Command::new(result.output.unwrap()).output().unwrap();
    assert_eq!(run.stdout, b"memo changed\n");
}

#[test]
fn an_unchanged_project_is_answered_without_planning_again() {
    let ws =
        Workspace::new(&[("src/main.ebe", "fn main() { let unused = 1; println(\"warm\"); }\n")]);
    let engine = ws.engine();
    let first = engine.build();
    assert!(first.output.is_some(), "{}", render(&ws.root, &first));

    // the engine has the project in memory, and still does not plan the link again
    engine.reset_counters();
    let result = engine.build();
    assert_eq!(result.output, first.output);
    assert_eq!(result.diagnostics, first.diagnostics);
    let c = engine.counters();
    assert_eq!((c.checked, c.plans, c.links, c.instances), (0, 0, 0, 0), "{c:?}");

    // a changed source is built as usual
    ws.write("src/main.ebe", "fn main() { println(\"warm changed\"); }\n");
    engine.reset_counters();
    let result = engine.build();
    let output = result.output.unwrap();
    assert_eq!(std::process::Command::new(&output).output().unwrap().stdout, b"warm changed\n");
    assert_eq!((engine.counters().plans, engine.counters().links), (1, 1));

    // and so is a program that was removed
    std::fs::remove_file(&output).unwrap();
    engine.reset_counters();
    let result = engine.build();
    assert_eq!(
        std::process::Command::new(result.output.unwrap()).output().unwrap().stdout,
        b"warm changed\n"
    );
    assert_eq!(engine.counters().links, 1);
}

/// A cache file that cannot be read is put aside, and the project builds from nothing.
#[test]
fn a_damaged_cache_is_replaced() {
    let ws = workspace();
    {
        let engine = ws.engine();
        assert!(engine.build().output.is_some());
    }
    std::fs::write(ws.own().join("cache.redb"), b"not a database at all").unwrap();
    let engine = ws.engine();
    assert!(engine.build().output.is_some());
    assert!(engine.counters().parse > 0);
    assert!(ws.own().join("cache.redb.corrupt").exists());
}

#[cfg(unix)]
#[test]
fn link_cache_recovers_replaced_modified_and_missing_executables() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let ws = Workspace::single("fn main() { println(\"correct executable\"); }");
    let engine = ws.engine();
    let output = engine.build().output.unwrap();
    let expect_relink = |engine: &ebe_engine::Engine| {
        engine.reset_counters();
        assert_eq!(engine.build().output.as_ref(), Some(&output));
        let c = engine.counters();
        assert_eq!((c.plans, c.links, c.objects, c.instances), (1, 1, 0, 0), "{c:?}");
        let run = Command::new(&output).output().unwrap();
        assert!(run.status.success());
        assert_eq!(run.stdout, b"correct executable\n");
        engine.reset_counters();
        assert_eq!(engine.build().output.as_ref(), Some(&output));
        let c = engine.counters();
        assert_eq!((c.plans, c.links), (0, 0), "{c:?}");
    };
    let replacement = ws.path("replacement");
    fs::write(&replacement, "#!/bin/sh\necho wrong executable\n").unwrap();
    fs::set_permissions(&replacement, fs::Permissions::from_mode(0o755)).unwrap();
    fs::rename(replacement, &output).unwrap();
    expect_relink(&engine);

    // Changing permissions updates change time without changing the executable bytes.
    fs::set_permissions(&output, fs::Permissions::from_mode(0o700)).unwrap();
    expect_relink(&engine);

    drop(engine);
    fs::remove_file(&output).unwrap();
    expect_relink(&ws.engine());
}

#[test]
fn relinking_repairs_same_size_object_damage_after_restart() {
    let ws = Workspace::single("fn main() { println(\"correct executable\"); }");
    let engine = ws.engine();
    let output = engine.build().output.unwrap();
    drop(engine);

    let object_dir = ws.objects();
    let mut objects = Vec::new();
    for entry in std::fs::read_dir(object_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "o" || ext == "a") {
            let bytes = std::fs::read(&path).unwrap();
            std::fs::write(&path, vec![0; bytes.len()]).unwrap();
            objects.push((path, bytes));
        }
    }
    assert!(!objects.is_empty());
    std::fs::remove_file(&output).unwrap();

    let engine = ws.engine();
    let build = engine.build();
    assert_eq!(build.output.as_ref(), Some(&output), "{}", render(&ws.root, &build));
    let counts = engine.counters();
    assert_eq!((counts.objects, counts.instances, counts.links), (0, 0, 1), "{counts:?}");
    for (path, original) in objects {
        assert_eq!(std::fs::read(path).unwrap(), original);
    }
    let run = std::process::Command::new(output).output().unwrap();
    assert!(run.status.success());
    assert_eq!(run.stdout, b"correct executable\n");
}

#[test]
fn a_running_engine_repairs_object_files_damaged_behind_its_back() {
    // the engine trusts the object files it left only while they are as it left them
    let ws = Workspace::single("fn main() { println(\"first {}\", 1); }");
    let engine = ws.engine();
    let output = engine.build().output.unwrap();

    let mut objects = Vec::new();
    for entry in std::fs::read_dir(ws.objects()).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "o" || ext == "a") {
            let bytes = std::fs::read(&path).unwrap();
            std::fs::write(&path, vec![0; bytes.len()]).unwrap();
            objects.push((path, bytes));
        }
    }
    assert!(objects.len() > 1, "{objects:?}");

    ws.write("src/main.ebe", "fn main() { println(\"second {}\", 2); }");
    engine.reset_counters();
    let build = engine.build();
    assert_eq!(build.output.as_ref(), Some(&output), "{}", render(&ws.root, &build));
    let counts = engine.counters();
    assert_eq!((counts.objects, counts.links), (1, 1), "{counts:?}");
    for (path, original) in objects {
        if path.exists() {
            assert_eq!(std::fs::read(path).unwrap(), original);
        }
    }
    let run = std::process::Command::new(output).output().unwrap();
    assert!(run.status.success());
    assert_eq!(run.stdout, b"second 2\n");
}

#[test]
fn editor_overlays_do_not_affect_disk_builds() {
    let ws = workspace();
    let engine = ws.engine();
    engine.set_overlay(&ws.path("src/main.ebe"), "fn main() { let x: i32 = true; }".to_string());
    let editor = engine.diagnostics(ebe_engine::View::Editor);
    let main = editor.get(&ws.path("src/main.ebe")).unwrap();
    assert!(main.iter().any(|d| d.message.contains("mismatched types")), "{main:?}");
    let disk = engine.diagnostics(ebe_engine::View::Disk);
    assert!(disk.values().all(|d| d.is_empty()), "{disk:?}");
    assert!(engine.build().output.is_some());
}

#[test]
fn interface_edits_follow_uses_and_definition_ids() {
    let declaration = "pub fn sides() -> [i32; 1] { [4; 1] }\n";
    let sources = [
        ("src/main.ebe", "use shapes;\nfn main() { println(\"{}\", shapes::sides()[0]); }\n"),
        ("src/shapes/shapes.ebe", declaration),
        ("src/shapes/other.ebe", "pub fn diameter() -> i32 { 9 }\n"),
        ("src/colours/colours.ebe", "use shapes;\npub fn count() -> i32 { shapes::diameter() }\n"),
    ];
    let ws = Workspace::new(&sources);
    let engine = ws.engine();
    let initial = engine.build();
    assert!(initial.output.is_some(), "{}", render(&ws.root, &initial));

    let appended = format!("{declaration}pub fn corners() -> i32 {{ 4 }}\n");
    let resized = appended.replace("[i32; 1] { [4; 1]", "[i32; 2] { [8; 2]");
    // Insert a definition before sides(): the others keep their IDs (an ID is made from what
    // a definition is, not where it is), so nothing that uses them is compiled again.
    let shifted = format!("pub fn first() -> i32 {{ 0 }}\n{resized}");
    for (source, work, expected) in
        [(&appended, 1, b"4\n"), (&resized, 2, b"8\n"), (&shifted, 1, b"8\n")]
    {
        ws.write("src/shapes/shapes.ebe", source);
        engine.reset_counters();
        let result = engine.build();
        assert!(!result.has_errors(), "{}", render(&ws.root, &result));
        let c = engine.counters();
        assert_eq!((c.parse, c.checked, c.objects, c.instances), (1, work, work, 0), "{c:?}");
        let run = std::process::Command::new(result.output.unwrap()).output().unwrap();
        assert!(run.status.success());
        assert_eq!(&run.stdout, expected);
    }
}

#[test]
fn absent_method_lookup_recovers_after_a_restart() {
    use ebe_engine::View;

    let main = r#"use shapes::Point;
fn main() { println("{}", Point { x: 7 }.read()); }
"#;
    let initial = "pub struct Point { pub x: i32 }\n";
    let with_method = format!("{initial}impl Point {{ pub fn read(&self) -> i32 {{ self.x }} }}\n");
    let ws = Workspace::new(&[("src/main.ebe", main), ("src/shapes/point.ebe", initial)]);
    {
        let engine = ws.engine();
        let stale = engine.build();
        assert!(render(&ws.root, &stale).contains("no method `read`"));
    }

    ws.write("src/shapes/point.ebe", &with_method);
    let engine = ws.engine();
    let clean = Workspace::new(&[("src/main.ebe", main), ("src/shapes/point.ebe", &with_method)]);
    let clean_result = clean.engine().build();
    let result = engine.build();
    assert_eq!(render(&ws.root, &result), render(&clean.root, &clean_result));
    assert!(result.output.is_some(), "{result:?}");
    let run = std::process::Command::new(result.output.unwrap()).output().unwrap();
    assert!(run.status.success());
    assert_eq!(run.stdout, b"7\n");

    let unsaved = [(ws.path("src/shapes/point.ebe"), initial.into())].into();
    let editor = engine.with_editor(&unsaved, |session| session.diagnostics());
    assert!(
        editor[&ws.path("src/main.ebe")].iter().any(|d| d.message.contains("no method `read`"))
    );
    assert!(engine.diagnostics(View::Disk).values().all(Vec::is_empty));
    assert!(engine.build().output.is_some());
}

#[test]
fn a_deleted_file_leaves_the_cache() {
    use ebe_cache::Stage;

    let ws = workspace();
    ws.write("src/extra/extra.ebe", "pub fn unused() -> i32 { 1 }\n");
    let engine = ws.engine();
    assert!(engine.build().output.is_some());
    let cached = |stage| engine.cache().keys(stage);
    for stage in [Stage::Syntax, Stage::Items, Stage::Checked, Stage::Objects] {
        assert!(cached(stage).contains(&"src/extra/extra.ebe".to_string()), "{stage:?}");
    }
    assert!(engine.cache().files().contains_key("src/extra/extra.ebe"));

    std::fs::remove_file(ws.path("src/extra/extra.ebe")).unwrap();
    assert!(engine.build().output.is_some());
    for stage in [Stage::Syntax, Stage::Items, Stage::Checked, Stage::Objects] {
        assert!(!cached(stage).contains(&"src/extra/extra.ebe".to_string()), "{stage:?}");
        assert!(cached(stage).contains(&"src/main.ebe".to_string()), "{stage:?}");
    }
    assert!(!engine.cache().files().contains_key("src/extra/extra.ebe"));
}

#[test]
fn same_size_edits_with_preserved_mtime_rebuild_warm_and_after_restart() {
    use std::fs::{File, FileTimes};

    let ws = Workspace::single("fn main() { println(\"first\"); }\n");
    let path = ws.path("src/main.ebe");
    let time = std::fs::metadata(&path).unwrap().modified().unwrap();
    let check_output = |engine: &ebe_engine::Engine, expected: &str| {
        let result = engine.build();
        let out = std::process::Command::new(result.output.unwrap()).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
    };
    let edit = |text: &str| {
        ws.write("src/main.ebe", text);
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(FileTimes::new().set_modified(time))
            .unwrap();
    };
    let engine = ws.engine();
    check_output(&engine, "first\n");
    edit("fn main() { println(\"after\"); }\n");
    check_output(&engine, "after\n");
    drop(engine);
    edit("fn main() { println(\"third\"); }\n");
    check_output(&ws.engine(), "third\n");
}

#[test]
fn invalid_utf8_blocks_check_and_build_until_the_file_is_fixed() {
    let ws = Workspace::single("fn main() {}");
    let path = ws.path("src/extra.ebe");
    let engine = ws.engine();
    assert!(engine.build().output.is_some());

    for seed_valid_file in [false, true] {
        if seed_valid_file {
            ws.write("src/extra.ebe", "fn helper() {}");
            assert!(engine.build().output.is_some());
        }
        std::fs::write(&path, [0xff]).unwrap();
        assert!(engine.sync_disk());
        let diagnostics = engine.diagnostics(ebe_engine::View::Disk);
        assert!(diagnostics[&path].iter().any(|d| d.message.contains("valid UTF-8")));
        let failed = engine.build();
        assert!(failed.output.is_none());
        assert!(failed.diagnostics[&path].iter().any(|d| d.message.contains("valid UTF-8")));
        ws.write("src/extra.ebe", "fn helper() {}");
        let result = engine.build();
        assert!(result.output.is_some(), "{}", render(&ws.root, &result));
        std::fs::remove_file(&path).unwrap();
        engine.sync_disk();
    }
}

#[test]
fn changed_nested_c_layout_and_reflection_match_a_clean_build() {
    use ebe_engine::{Backend, BuildOptions, BuildProfile, Engine};

    const MANIFEST: &str = "[package]\nname = \"app\"\n[native]\nsources = [\"echo.c\"]\n";
    const SOURCES: &[(&str, &str)] = &[
        (
            "src/main.ebe",
            r#"
use bridge;
use core::reflect::TypeInfo;

extern "C" { fn c_echo(value: bridge::Outer) -> bridge::Outer; }
fn describe<T>(value: &T) -> &TypeInfo { type_info::<T>() }

fn main() {
    let value = unchecked { c_echo(bridge::make()) };
    println("{} {} {} {}", bridge::first(&value), measured_size(),
        describe(&value).size, bridge::WIDTH);
}
"#,
        ),
        (
            "src/measure.ebe",
            r#"
use bridge;
fn measured_size() -> usize { size_of::<bridge::Outer>() }
"#,
        ),
        (
            "src/bridge/bridge.ebe",
            r#"
use layout;
pub const WIDTH: usize = layout::WIDTH;
#[copy]
#[reflect]
pub struct Outer { inner: layout::Inner }

pub fn make() -> Outer { Outer { inner: layout::make() } }
pub fn first(value: &Outer) -> i32 { layout::first(&value.inner) }
"#,
        ),
        (
            "src/layout/layout.ebe",
            r#"
use limits;
pub const WIDTH: usize = limits::WIDTH;
#[copy]
#[reflect]
pub struct Inner { slots: [i32; WIDTH] }

pub fn make() -> Inner { Inner { slots: [42; WIDTH] } }
pub fn first(value: &Inner) -> i32 { value.slots[0] }
"#,
        ),
    ];
    fn edit(ws: &Workspace, width: u32) {
        ws.write("src/limits/width.ebe", &format!("pub const WIDTH: usize = {width};\n"));
        ws.write(
            "echo.c",
            &format!(
                "#include <stdint.h>\n\
             typedef struct {{ int32_t slots[{width}]; }} Inner;\n\
             typedef struct {{ Inner inner; }} Outer;\n\
             Outer c_echo(Outer input) {{ input.inner.slots[0] += {width}; return input; }}\n"
            ),
        );
    }
    let run = |ws: &Workspace, engine: &Engine, options| {
        let result = engine.build_with(options);
        assert!(!result.has_errors(), "{}", render(&ws.root, &result));
        let diagnostics = render(&ws.root, &result);
        let run = std::process::Command::new(result.output.unwrap()).output().unwrap();
        assert!(run.status.success(), "{run:?}");
        (diagnostics, String::from_utf8(run.stdout).unwrap())
    };

    let options = [
        BuildOptions {
            backend: Backend::Cranelift,
            profile: BuildProfile::Dev,
            ..BuildOptions::default()
        },
        #[cfg(feature = "llvm")]
        BuildOptions {
            backend: Backend::Llvm,
            profile: BuildProfile::Dev,
            ..BuildOptions::default()
        },
        #[cfg(feature = "llvm")]
        BuildOptions {
            backend: Backend::Llvm,
            profile: BuildProfile::Release,
            ..BuildOptions::default()
        },
    ];
    let ws = Workspace::with_manifest(MANIFEST, SOURCES);
    edit(&ws, 2);
    {
        let engine = ws.engine();
        for option in options {
            assert_eq!(run(&ws, &engine, option).1, "44 8 8 2\n");
        }
    }

    edit(&ws, 6);
    let engine = ws.engine();
    let clean = Workspace::with_manifest(MANIFEST, SOURCES);
    edit(&clean, 6);
    let clean_engine = clean.engine();
    for option in options {
        let incremental = run(&ws, &engine, option);
        assert_eq!(incremental.1, "48 24 24 6\n");
        assert_eq!(incremental, run(&clean, &clean_engine, option));
    }
}

#[test]
fn extern_diagnostics_follow_indirect_type_changes() {
    let main = r#"
use bridge;
extern "C" { fn c_echo(value: bridge::Outer) -> bridge::Outer; }
fn main() {}
"#;
    let bridge = r#"
use layout;
#[copy]
pub struct Outer { inner: layout::Inner }
"#;
    let initial = "#[copy]\npub struct Inner { slots: [i32; 2] }\n";
    let invalid = "#[copy]\npub struct Inner { slots: [i32; 0] }\n";
    let ws = Workspace::new(&[
        ("src/main.ebe", main),
        ("src/bridge/bridge.ebe", bridge),
        ("src/layout/layout.ebe", initial),
    ]);
    let engine = ws.engine();
    let first = engine.build();
    assert!(first.output.is_some(), "{}", render(&ws.root, &first));

    ws.write("src/layout/layout.ebe", invalid);
    let clean = Workspace::new(&[
        ("src/main.ebe", main),
        ("src/bridge/bridge.ebe", bridge),
        ("src/layout/layout.ebe", invalid),
    ]);
    let result = engine.build();
    assert!(result.output.is_none());
    let diagnostics = render(&ws.root, &result);
    assert!(diagnostics.contains("cannot be passed to C by value"), "{diagnostics}");
    assert_eq!(diagnostics, render(&clean.root, &clean.engine().build()));
}

#[test]
fn static_signature_changes_invalidate_cached_dependents() {
    let ws = Workspace::new(&[
        ("src/shared/shared.ebe", "pub static COUNT: i32 = 42;\n"),
        (
            "src/main.ebe",
            "use shared;\nfn main() {\n    let x: i32 = shared::COUNT;\n    println(\"{}\", x);\n}\n",
        ),
    ]);
    let engine = ws.engine();
    let first = engine.build();
    assert!(first.output.is_some(), "{}", render(&ws.root, &first));

    // Change the static's type without changing its name: cached dependents must recheck.
    ws.write("src/shared/shared.ebe", "pub static COUNT: i64 = 42;\n");
    let second = engine.build();
    assert!(second.output.is_none(), "expected type error after static type change");
    let text = render(&ws.root, &second);
    assert!(text.contains("expected `i32`, found `i64`"), "{text}");

    // Change visibility to private: cached dependents must fail too.
    ws.write("src/shared/shared.ebe", "static COUNT: i32 = 42;\n");
    let third = engine.build();
    assert!(third.output.is_none(), "expected visibility error after static became private");
}
