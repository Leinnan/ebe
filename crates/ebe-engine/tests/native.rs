//! C sources listed under `[native]` are compiled and linked into the program.

mod common;

use common::{Workspace, render, run_workspace};

const MANIFEST: &str = r#"
[package]
name = "app"

[native]
sources = ["native/calc.c"]
include = ["native/include"]
defines = ["OFFSET=100"]
"#;

const HEADER: &str = "#define SCALE 3\nint calc(int v);\n";

const CALC: &str = "#include \"calc.h\"\nint calc(int v) { return v * SCALE + OFFSET; }\n";

const MAIN: &str = r#"
extern "C" {
    fn calc(v: i32) -> i32;
}

fn main() {
    println("{}", unchecked { calc(5) });
}
"#;

fn workspace() -> Workspace {
    Workspace::with_manifest(
        MANIFEST,
        &[("src/main.ebe", MAIN), ("native/calc.c", CALC), ("native/include/calc.h", HEADER)],
    )
}

fn run_engine(ws: &Workspace, engine: &ebe_engine::Engine) -> String {
    let result = engine.build();
    let Some(exe) = &result.output else {
        panic!("build failed:\n{}", render(&ws.root, &result));
    };
    let out = std::process::Command::new(exe).output().unwrap();
    String::from_utf8_lossy(&out.stdout).to_string()
}

#[test]
fn project_sources_are_compiled_and_linked() {
    let ws = workspace();
    assert_eq!(run_workspace(&ws).stdout, "115\n");
}

#[test]
fn the_library_is_rebuilt_only_when_its_inputs_change() {
    let ws = workspace();
    let engine = ws.engine();
    let first = engine.build();
    assert!(first.output.is_some(), "{}", render(&ws.root, &first));
    assert_eq!(engine.counters().native, 1);
    assert!(
        first.notes.iter().any(|n| n.contains("compiled native library `app` (1 file)")),
        "{:?}",
        first.notes
    );

    // nothing changed: no C is compiled and nothing is linked
    engine.reset_counters();
    let again = engine.build();
    assert!(again.notes.is_empty(), "{:?}", again.notes);
    let counters = engine.counters();
    assert_eq!((counters.native, counters.links), (0, 0), "{counters:?}");

    // a source edit
    engine.reset_counters();
    ws.write(
        "native/calc.c",
        "#include \"calc.h\"\nint calc(int v) { return v * SCALE - OFFSET; }\n",
    );
    assert_eq!(run_engine(&ws, &engine), "-85\n");
    assert_eq!(engine.counters().native, 1);

    // a header edit
    engine.reset_counters();
    ws.write("native/include/calc.h", "#define SCALE 40\nint calc(int v);\n");
    assert_eq!(run_engine(&ws, &engine), "100\n");
    assert_eq!(engine.counters().native, 1);

    // a configuration edit
    engine.reset_counters();
    ws.write("ebe.toml", &MANIFEST.replace("OFFSET=100", "OFFSET=1"));
    assert_eq!(run_engine(&ws, &engine), "199\n");
    assert_eq!(engine.counters().native, 1);

    // only the newest archive is kept
    let kept = std::fs::read_dir(ws.path(".ebe/build/native")).unwrap().count();
    assert_eq!(kept, 1);

    // a new engine reuses the archive on disk
    drop(engine);
    let engine = ws.engine();
    assert_eq!(run_engine(&ws, &engine), "199\n");
    assert_eq!(engine.counters().native, 0);
}

/// What installing the compiler again does to its vendor packages: every file written anew,
/// with the same bytes. The archive is kept, and the program is not even linked again.
#[test]
fn files_written_again_with_the_same_bytes_keep_the_archive() {
    let ws = workspace();
    let engine = ws.engine();
    assert_eq!(run_engine(&ws, &engine), "115\n");
    let rewrite = |name: &str| {
        let path = ws.path(name);
        let bytes = std::fs::read(&path).unwrap();
        // a new file renamed over the old one: a new inode and new times
        let fresh = path.with_extension("fresh");
        std::fs::write(&fresh, &bytes).unwrap();
        std::fs::rename(&fresh, &path).unwrap();
    };
    rewrite("native/calc.c");
    rewrite("native/include/calc.h");
    engine.reset_counters();
    let again = engine.build();
    assert!(again.output.is_some(), "{}", render(&ws.root, &again));
    let counters = engine.counters();
    assert_eq!((counters.native, counters.links), (0, 0), "{counters:?}");
    // and the stamps are remembered: a new engine checks them without reading the files
    drop(engine);
    let engine = ws.engine();
    assert_eq!(run_engine(&ws, &engine), "115\n");
    assert_eq!(engine.counters().native, 0);
    // a real change still compiles
    engine.reset_counters();
    ws.write("native/include/calc.h", "#define SCALE 4\nint calc(int v);\n");
    assert_eq!(run_engine(&ws, &engine), "120\n");
    assert_eq!(engine.counters().native, 1);
}

#[test]
fn relinking_rebuilds_a_replaced_native_archive() {
    let ws = workspace();
    let engine = ws.engine();
    let first = engine.build();
    let output = first.output.unwrap();
    drop(engine);

    let family =
        std::fs::read_dir(ws.path(".ebe/build/native")).unwrap().next().unwrap().unwrap().path();
    let archive = std::fs::read_dir(family)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|ext| ext == "a" || ext == "lib"))
        .unwrap();
    let replacement = archive.with_extension("replacement");
    std::fs::write(&replacement, vec![0; std::fs::metadata(&archive).unwrap().len() as usize])
        .unwrap();
    std::fs::rename(replacement, archive).unwrap();
    std::fs::remove_file(output).unwrap();

    let engine = ws.engine();
    assert_eq!(run_engine(&ws, &engine), "115\n");
    assert_eq!(engine.counters().native, 1);
    engine.reset_counters();
    assert_eq!(run_engine(&ws, &engine), "115\n");
    assert_eq!((engine.counters().native, engine.counters().links), (0, 0));
}

#[test]
fn a_dependency_brings_its_own_native_library() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[dependencies]\nfast = { path = \"deps/fast\" }\n",
        &[
            ("src/main.ebe", "use fast;\nfn main() { println(\"{}\", fast::square(7)); }\n"),
            (
                "deps/fast/ebe.toml",
                "[package]\nname = \"fast\"\n\n[native]\nsources = [\"native/a.c\", \"native/b.c\"]\n",
            ),
            (
                "deps/fast/src/fast.ebe",
                "extern \"C\" {\n    fn fast_square(v: i32) -> i32;\n}\n\npub fn square(v: i32) -> i32 {\n    unchecked { fast_square(v) }\n}\n",
            ),
            (
                "deps/fast/native/a.c",
                "int fast_mul(int a, int b);\nint fast_square(int v) { return fast_mul(v, v); }\n",
            ),
            ("deps/fast/native/b.c", "int fast_mul(int a, int b) { return a * b; }\n"),
        ],
    );
    let engine = ws.engine();
    let result = engine.build();
    assert!(result.notes.iter().any(|n| n.contains("`fast` (2 files)")), "{:?}", result.notes);
    assert_eq!(run_engine(&ws, &engine), "49\n");
    // the archive lives in the project, not in the dependency
    assert!(!ws.path("deps/fast/.ebe").exists());
}

#[test]
fn host_sections_extend_the_common_one() {
    let os = if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    };
    let other = if cfg!(target_os = "macos") { "linux" } else { "macos" };
    let manifest = format!(
        "[package]\nname = \"app\"\n\n[native]\nsources = [\"native/calc.c\"]\ninclude = [\"native/include\"]\n\n\
         [native.{os}]\ndefines = [\"OFFSET=7\"]\n\n[native.{other}]\nsources = [\"native/missing.c\"]\ndefines = [\"OFFSET=9\"]\n"
    );
    let ws = workspace();
    ws.write("ebe.toml", &manifest);
    assert_eq!(run_workspace(&ws).stdout, "22\n");
}

#[test]
fn compile_errors_and_bad_sources_fail_the_build() {
    let ws = workspace();
    ws.write("native/calc.c", "int calc(int v) { return undeclared_thing; }\n");
    let result = ws.engine().build();
    let text = render(&ws.root, &result);
    assert!(result.output.is_none());
    assert!(
        text.contains("error: compiling native source `native/calc.c` of package `app` failed:")
            && text.contains("undeclared_thing"),
        "{text}"
    );

    ws.write("ebe.toml", "[package]\nname = \"app\"\n\n[native]\nsources = [\"native/nope.c\"]\n");
    let text = render(&ws.root, &ws.engine().build());
    assert!(
        text.contains("native source `native/nope.c` of package `app` does not exist"),
        "{text}"
    );

    ws.write("ebe.toml", "[package]\nname = \"app\"\n\n[native]\nsources = [\"native/calc.rs\"]\n");
    let text = render(&ws.root, &ws.engine().build());
    assert!(
        text.contains("native source `native/calc.rs` of package `app` is not a `.c`"),
        "{text}"
    );

    ws.write("ebe.toml", "[package]\nname = \"app\"\n\n[native]\nsauces = [\"native/calc.c\"]\n");
    let error = ebe_engine::Engine::open(&ws.root).err().expect("unknown key");
    assert!(error.contains("sauces"), "{error}");
}

#[test]
fn checking_never_compiles_c() {
    let ws = workspace();
    ws.write("native/calc.c", "this is not C\n");
    let engine = ws.engine();
    let diagnostics = engine.diagnostics(ebe_engine::View::Disk);
    assert!(diagnostics.values().all(|d| d.is_empty()), "{diagnostics:?}");
    assert!(!ws.path(".ebe/build/native").exists());
}

#[test]
fn headers_resolved_from_cflags_invalidate_the_archive() {
    let ws = workspace();
    let include = ws.path("outside headers");
    let manifest = MANIFEST.replace(
        "include = [\"native/include\"]",
        // a TOML literal string, which takes a Windows path as it is
        &format!("cflags = ['-I{}']", include.display()),
    );
    ws.write("ebe.toml", &manifest);
    ws.write("outside headers/calc.h", "#include \"scale.h\"\n");
    ws.write("outside headers/scale.h", "#define SCALE 3\n");
    let engine = ws.engine();
    assert_eq!(run_engine(&ws, &engine), "115\n");
    ws.write("outside headers/scale.h", "#define SCALE 4\n");
    assert_eq!(run_engine(&ws, &engine), "120\n");
    std::fs::remove_file(include.join("scale.h")).unwrap();
    let failed = engine.build();
    assert!(failed.output.is_none());
    assert!(failed.error.unwrap().contains("scale.h"));
    ws.write("outside headers/scale.h", "#define SCALE 5\n");
    assert_eq!(run_engine(&ws, &engine), "125\n");
    drop(engine);
    let engine = ws.engine();
    assert_eq!(run_engine(&ws, &engine), "125\n");
    assert_eq!(engine.counters().native, 0);
}

/// The project's own C plus two dependencies with C of their own.
fn three_libraries() -> Workspace {
    Workspace::with_manifest(
        &MANIFEST.replace("[native]", "[dependencies]\nfast = { path = \"deps/fast\" }\nslow = { path = \"deps/slow\" }\n\n[native]"),
        &[
            ("src/main.ebe", "use fast;\nuse slow;\n\nextern \"C\" {\n    fn calc(v: i32) -> i32;\n}\n\nfn main() {\n    println(\"{} {} {}\", unchecked { calc(5) }, fast::square(7), slow::twice(4));\n}\n"),
            ("native/calc.c", CALC),
            ("native/include/calc.h", HEADER),
            ("deps/fast/ebe.toml", "[package]\nname = \"fast\"\n\n[native]\nsources = [\"native/a.c\", \"native/b.c\"]\n"),
            (
                "deps/fast/src/fast.ebe",
                "extern \"C\" {\n    fn fast_square(v: i32) -> i32;\n}\n\npub fn square(v: i32) -> i32 {\n    unchecked { fast_square(v) }\n}\n",
            ),
            ("deps/fast/native/a.c", "int fast_mul(int a, int b);\nint fast_square(int v) { return fast_mul(v, v); }\n"),
            ("deps/fast/native/b.c", "int fast_mul(int a, int b) { return a * b; }\n"),
            ("deps/slow/ebe.toml", "[package]\nname = \"slow\"\n\n[native]\nsources = [\"native/twice.c\"]\n"),
            (
                "deps/slow/src/slow.ebe",
                "extern \"C\" {\n    fn slow_twice(v: i32) -> i32;\n}\n\npub fn twice(v: i32) -> i32 {\n    unchecked { slow_twice(v) }\n}\n",
            ),
            ("deps/slow/native/twice.c", "int slow_twice(int v) { return 2 * v; }\n"),
        ],
    )
}

#[test]
fn the_libraries_of_several_packages_are_compiled_together() {
    let ws = three_libraries();
    let engine = ws.engine();
    let result = engine.build();
    assert!(result.output.is_some(), "{}", render(&ws.root, &result));
    assert_eq!(engine.counters().native, 3);
    for note in ["`app` (1 file)", "`fast` (2 files)", "`slow` (1 file)"] {
        assert!(result.notes.iter().any(|n| n.contains(note)), "{note} in {:?}", result.notes);
    }
    assert_eq!(run_engine(&ws, &engine), "115 49 8\n");
    let families = std::fs::read_dir(ws.path(".ebe/build/native")).unwrap().count();
    assert_eq!(families, 3);

    // an edit in one package compiles only that package again
    engine.reset_counters();
    ws.write("deps/slow/native/twice.c", "int slow_twice(int v) { return 3 * v; }\n");
    assert_eq!(run_engine(&ws, &engine), "115 49 12\n");
    assert_eq!(engine.counters().native, 1);
}

#[test]
fn the_first_failure_in_link_order_is_reported() {
    let ws = three_libraries();
    ws.write("deps/slow/native/twice.c", "int slow_twice(int v) { return undeclared_twice; }\n");
    let text = render(&ws.root, &ws.engine().build());
    assert!(
        text.contains("compiling native source `native/twice.c` of package `slow` failed:"),
        "{text}"
    );
    assert!(text.contains("undeclared_twice"), "{text}");

    // the project comes before its dependencies
    ws.write("native/calc.c", "int calc(int v) { return undeclared_calc; }\n");
    let text = render(&ws.root, &ws.engine().build());
    assert!(
        text.contains("compiling native source `native/calc.c` of package `app` failed:"),
        "{text}"
    );
    assert!(!text.contains("undeclared_twice"), "{text}");
}

#[test]
fn builds_in_two_processes_compile_a_library_once() {
    // Two builds of `ebe` have a daemon each and share the project's native archives. Two
    // engines of different builds stand in for them: separate opens of a lock file exclude
    // each other in one process as well.
    let ws = three_libraries();
    let results: Vec<(bool, u32)> = std::thread::scope(|scope| {
        let builders: Vec<_> = ["build-a", "build-b"]
            .into_iter()
            .map(|id| {
                let ws = &ws;
                scope.spawn(move || {
                    let engine = ebe_engine::Engine::open_with(&ws.root, id).unwrap();
                    let result = engine.build();
                    (result.output.is_some(), engine.counters().native)
                })
            })
            .collect();
        builders.into_iter().map(|b| b.join().unwrap()).collect()
    });
    assert!(results.iter().all(|(built, _)| *built), "{results:?}");
    let compiled: u32 = results.iter().map(|(_, native)| native).sum();
    assert_eq!(compiled, 3, "each library is compiled by one of the builds: {results:?}");
}

#[test]
fn a_dev_build_links_c_through_a_shared_library_and_keeps_what_ebe_calls() {
    // A dev build links the C code as a shared library that carries its frameworks; the
    // program's own calls into a framework still link (the link is tried again with them).
    if !cfg!(target_os = "macos") {
        return;
    }
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[native]\nsources = [\"value.c\"]\n\n[native.macos]\nframeworks = [\"CoreFoundation\"]\n",
        &[
            ("value.c", "int c_val(void) { return 7; }\n"),
            (
                "src/main.ebe",
                "extern \"C\" {\n    fn c_val() -> i32;\n    fn CFAbsoluteTimeGetCurrent() -> f64;\n}\nfn main() {\n    let now = unchecked { CFAbsoluteTimeGetCurrent() };\n    println(\"{} {}\", unchecked { c_val() }, now > 0.0);\n}\n",
            ),
        ],
    );
    let engine = ws.engine();
    assert_eq!(run_engine(&ws, &engine), "7 true\n");
    let program = engine.build().output.unwrap();
    let libraries = std::process::Command::new("otool").arg("-L").arg(&program).output().unwrap();
    let libraries = String::from_utf8_lossy(&libraries.stdout);
    assert!(libraries.contains("@rpath/libapp-dev-"), "{libraries}");

    // later builds link the framework at once, and the program still runs
    ws.write("value.c", "int c_val(void) { return 8; }\n");
    assert_eq!(run_engine(&ws, &engine), "8 true\n");
}

#[test]
fn source_cflags_apply_to_the_named_source_only() {
    let manifest = "[package]\nname = \"app\"\n\n[native]\nsources = [\"native/a.c\", \"native/b.c\"]\n\n\
                    [native.source_cflags]\n\"native/a.c\" = [\"-DWITH_FLAG=1\"]\n";
    let ws = Workspace::with_manifest(
        manifest,
        &[
            (
                "native/a.c",
                "#ifdef WITH_FLAG\nint a(void) { return 1; }\n#else\nint a(void) { return 10; }\n#endif\n",
            ),
            (
                "native/b.c",
                "#ifdef WITH_FLAG\nint b(void) { return 2; }\n#else\nint b(void) { return 20; }\n#endif\n",
            ),
            (
                "src/main.ebe",
                "extern \"C\" {\n    fn a() -> i32;\n    fn b() -> i32;\n}\nfn main() { println(\"{} {}\", unchecked { a() }, unchecked { b() }); }\n",
            ),
        ],
    );
    assert_eq!(run_workspace(&ws).stdout, "1 20\n");
    ws.write("ebe.toml", &manifest.replace("\"native/a.c\" =", "\"native/b.c\" ="));
    assert_eq!(run_workspace(&ws).stdout, "10 2\n");
}

#[test]
fn source_cflags_names_a_listed_source() {
    let ws = workspace();
    ws.write(
        "ebe.toml",
        "[package]\nname = \"app\"\n\n[native]\nsources = [\"native/calc.c\"]\n\n\
         [native.source_cflags]\n\"native/other.c\" = [\"-DX=1\"]\n",
    );
    let text = render(&ws.root, &ws.engine().build());
    assert!(text.contains("names `native/other.c`, which is not one of its `sources`"), "{text}");
}

#[test]
fn root_c_source_does_not_rebuild_on_ebe_edit() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[native]\nsources = [\"value.c\"]\n",
        &[
            ("value.c", "int c_val(void) { return 7; }\n"),
            (
                "src/main.ebe",
                "extern \"C\" { fn c_val() -> i32; }\nfn main() { println(\"{}\", unchecked { c_val() }); }\n",
            ),
        ],
    );
    let engine = ws.engine();
    assert_eq!(run_engine(&ws, &engine), "7\n");
    assert_eq!(engine.counters().native, 1);

    // Editing an Ebe source or unrelated file must NOT invalidate the root C archive.
    engine.reset_counters();
    ws.write(
        "src/main.ebe",
        "extern \"C\" { fn c_val() -> i32; }\nfn main() { println(\"{}\", unchecked { c_val() } + 1); }\n",
    );
    ws.write("README.md", "updated docs\n");
    assert_eq!(run_engine(&ws, &engine), "8\n");
    assert_eq!(engine.counters().native, 0);
}
