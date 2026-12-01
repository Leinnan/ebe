//! What goes into a program: all of the project's own code, and of the core library and of
//! dependencies only what the program reaches.

mod common;

use std::collections::BTreeMap;
use std::path::Path;

use common::{Workspace, render};
use ebe_engine::Counters;

const APP: &str = "[package]\nname = \"app\"\n\n[dependencies]\ngeo = { path = \"deps/geo\" }\n";

const GEO_MANIFEST: &str = "[package]\nname = \"geo\"\nversion = \"0.1.0\"\n";

const GEO: &str = r#"
pub fn geo_used_directly() -> i32 { 1 }

pub fn geo_used_by_generic<T>(value: T) -> T {
    geo_behind_generic();
    value
}

fn geo_behind_generic() -> i32 { 2 }

pub fn geo_never_used() -> i32 { geo_only_from_unused() }

fn geo_only_from_unused() -> i32 { 3 }
"#;

const MAIN: &str = r#"
use geo;

fn own_never_used() -> i32 { 4 }

fn main() {
    println("{} {}", geo::geo_used_directly(), geo::geo_used_by_generic(5));
}
"#;

fn workspace() -> Workspace {
    Workspace::with_manifest(
        APP,
        &[
            ("src/main.ebe", MAIN),
            ("deps/geo/ebe.toml", GEO_MANIFEST),
            ("deps/geo/src/geo.ebe", GEO),
        ],
    )
}

/// Build the workspace and return the executable's bytes: the names of the functions it
/// defines are in its symbol table. A Windows executable keeps no symbol table: there it is
/// the object files it was linked from, which are all that the build directory keeps.
fn build(ws: &Workspace) -> Vec<u8> {
    let result = ws.engine().build();
    let Some(exe) = &result.output else { panic!("build failed:\n{}", render(&ws.root, &result)) };
    program_bytes(exe)
}

/// The bytes the names of a program's functions are found in.
fn program_bytes(exe: &Path) -> Vec<u8> {
    if cfg!(windows) {
        let mut bytes = Vec::new();
        let root = exe.ancestors().find(|p| p.join("ebe.toml").is_file()).unwrap();
        let own = ebe_engine::state_dir(root, &ebe_engine::build_id(root));
        let mut objects: Vec<_> = std::fs::read_dir(own.join("obj").join("build"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        objects.sort();
        for object in objects {
            bytes.extend(std::fs::read(object).unwrap());
        }
        return bytes;
    }
    std::fs::read(exe).unwrap()
}

fn defines(executable: &[u8], function: &str) -> bool {
    executable.windows(function.len()).any(|window| window == function.as_bytes())
}

fn run(ws: &Workspace) -> String {
    let result = ws.engine().build();
    let exe = result.output.unwrap_or_else(|| panic!("build failed"));
    String::from_utf8_lossy(&std::process::Command::new(exe).output().unwrap().stdout).into_owned()
}

#[test]
fn a_dependency_gives_only_what_the_program_reaches() {
    let ws = workspace();
    let exe = build(&ws);
    assert_eq!(run(&ws), "1 5\n");
    assert!(defines(&exe, "geo_used_directly"));
    // reached through an instance of a generic function
    assert!(defines(&exe, "geo_behind_generic"));
    assert!(!defines(&exe, "geo_never_used"));
    assert!(!defines(&exe, "geo_only_from_unused"));
    // the project's own code is compiled whole
    assert!(defines(&exe, "own_never_used"));
}

#[test]
fn the_core_library_gives_only_what_the_program_reaches() {
    let ws = Workspace::single("fn main() { println(\"hi\"); }\n");
    let exe = build(&ws);
    assert!(!defines(&exe, "unix_millis"));
    assert!(!defines(&exe, "from_secs_f64"));

    ws.write("src/main.ebe", "use core::time;\nfn main() { println(\"{}\", time::unix_millis() > 0); }\n");
    let exe = build(&ws);
    assert_eq!(run(&ws), "true\n");
    assert!(defines(&exe, "unix_millis"));
    assert!(!defines(&exe, "from_secs_f64"));
}

#[test]
fn starting_to_use_a_function_compiles_it() {
    let ws = workspace();
    let engine = ws.engine();
    assert!(engine.build().output.is_some());

    // `geo.ebe` itself does not change, only how much of it the program has
    ws.write("src/main.ebe", &MAIN.replace("geo::geo_used_directly()", "geo::geo_never_used()"));
    engine.reset_counters();
    let result = engine.build();
    let Some(exe) = result.output.clone() else { panic!("build failed:\n{}", render(&ws.root, &result)) };
    let c = engine.counters();
    assert_eq!((c.parse, c.checked), (1, 1), "{c:?}");
    assert_eq!(c.objects, 2, "the edited file and the file whose share of the program changed: {c:?}");
    let out = std::process::Command::new(&exe).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "3 5\n");
    let exe = program_bytes(&exe);
    assert!(defines(&exe, "geo_only_from_unused"));
    assert!(!defines(&exe, "geo_used_directly"));
}

#[test]
fn a_build_in_which_nothing_changed_plans_nothing() {
    let ws = workspace();
    let engine = ws.engine();
    assert!(engine.build().output.is_some());
    assert_eq!(engine.counters().plans, 1);

    engine.reset_counters();
    assert!(engine.build().output.is_some());
    assert_eq!(engine.counters(), Counters::default());

    // neither does a daemon that starts on a project that is built already
    drop(engine);
    let engine = ws.engine();
    assert!(engine.build().output.is_some());
    let c = engine.counters();
    assert_eq!((c.plans, c.objects, c.instances, c.links), (0, 0, 0, 0), "{c:?}");

    // without the executable there is something to do again
    let result = engine.build();
    std::fs::remove_file(result.output.unwrap()).unwrap();
    engine.reset_counters();
    assert!(engine.build().output.is_some());
    let c = engine.counters();
    assert_eq!((c.plans, c.objects, c.links), (1, 0, 1), "{c:?}");
}

/// The object files of a build, by name, with the contents of their sections other than the
/// debug information (which names the directory the project is in). A name is the
/// fingerprint of what the object was compiled from.
fn objects(root: &Path) -> BTreeMap<String, Vec<(String, Vec<u8>)>> {
    use object::{Object, ObjectSection};
    std::fs::read_dir(ebe_engine::state_dir(root, &ebe_engine::build_id(root)).join("obj").join("build"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "o"))
        .map(|path| {
            let bytes = std::fs::read(&path).unwrap();
            let file = object::File::parse(&*bytes).unwrap();
            let sections = file
                .sections()
                .filter(|s| !s.name().unwrap_or_default().contains("debug"))
                .map(|s| (s.name().unwrap_or_default().to_string(), s.data().unwrap_or_default().to_vec()))
                .collect();
            (path.file_name().unwrap().to_string_lossy().into_owned(), sections)
        })
        .collect()
}

#[test]
fn the_same_sources_give_the_same_objects() {
    // enough files that they are parsed, checked and compiled side by side
    let mut files: Vec<(String, String)> = vec![(
        "src/main.ebe".to_string(),
        (0..12).map(|n| format!("use part{n};\n")).collect::<String>()
            + "fn main() {\n    let mut sum = 0;\n"
            + &(0..12).map(|n| format!("    sum = sum + part{n}::value({n});\n")).collect::<String>()
            + "    println(\"{}\", sum);\n}\n",
    )];
    for n in 0..12 {
        files.push((
            format!("src/part{n}/part{n}.ebe"),
            "pub fn value(start: i32) -> i32 {\n    let mut items: Vec<i32> = Vec::new();\n    for i in 0..3 {\n        items.push(start + i);\n    }\n    let mut sum = 0;\n    for item in items {\n        sum = sum + item;\n    }\n    sum\n}\n"
                .to_string(),
        ));
    }
    let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let (first, second) = (Workspace::new(&files), Workspace::new(&files));
    assert_eq!(run(&first), "234\n");
    assert_eq!(run(&second), "234\n");
    let (first, second) = (objects(&first.root), objects(&second.root));
    assert!(first.len() > 12, "{:?}", first.keys());
    // the names, fingerprints of what went in, differ by the directory, which the debug
    // information names; the code is the same
    let mut first: Vec<_> = first.into_values().collect();
    let mut second: Vec<_> = second.into_values().collect();
    first.sort();
    second.sort();
    assert!(first == second, "the objects differ");
}
