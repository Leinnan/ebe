//! The raylib package and the example that uses it.
//!
//! The example is compiled from a copy in a temporary directory, so these tests never touch
//! `vendor/raylib/.ebe` or compete with a daemon that is serving it.

mod common;
mod raylib_bindings;

use std::collections::BTreeSet;
use std::path::PathBuf;

use common::{Workspace, render};
use ebe_engine::{Severity, View};

fn repo(path: &str) -> PathBuf {
    dunce::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)).unwrap()
}

fn read(path: &str) -> String {
    std::fs::read_to_string(repo(path)).unwrap().replace("\r\n", "\n")
}

fn bindings() -> raylib_bindings::Bindings {
    raylib_bindings::generate(
        &read("vendor/raylib/native/api/raylib_api.json"),
        &read("vendor/raylib/native/api/rlgl_api.json"),
    )
}

/// `src/ffi.ebe`, `src/structs.ebe` and `src/enums.ebe` are what the generator makes of
/// raylib's API description. With `UPDATE_EXPECT` set, the files are rewritten instead.
#[test]
fn the_bindings_are_generated_from_the_api_description() {
    let bindings = bindings();
    let files = [
        ("vendor/raylib/src/ffi.ebe", &bindings.ffi),
        ("vendor/raylib/src/structs.ebe", &bindings.structs),
        ("vendor/raylib/src/enums.ebe", &bindings.enums),
    ];
    if std::env::var_os("UPDATE_EXPECT").is_some() {
        for (path, text) in files {
            std::fs::write(
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path),
                text,
            )
            .unwrap();
        }
        return;
    }
    for (path, text) in files {
        assert!(
            read(path) == *text,
            "{path} is out of date: run `UPDATE_EXPECT=1 cargo test -p ebe-engine --test raylib`"
        );
    }
}

/// The names of the functions a header declares with `RLAPI`.
fn header_functions(text: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for line in text.lines().filter(|l| l.starts_with("RLAPI ")) {
        let Some(open) = line.find('(') else { continue };
        let head = line[..open].trim_end();
        let name = head.rsplit(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap();
        names.insert(name.to_string());
    }
    names
}

/// Every function of `raylib.h` and `rlgl.h` is declared, except the few whose types Ebe
/// cannot say, and each of those has its reason.
#[test]
fn the_bindings_declare_every_function_of_the_headers() {
    let bindings = bindings();
    let mut header = header_functions(&read("vendor/raylib/native/raylib/src/raylib.h"));
    let rlgl = read("vendor/raylib/native/raylib/src/rlgl.h");
    let declarations = rlgl.split("RLGL IMPLEMENTATION").next().unwrap();
    header.extend(header_functions(declarations));
    assert!(header.len() > 750, "{}", header.len());
    let skipped: BTreeSet<String> = bindings.skipped.iter().map(|(n, _)| n.clone()).collect();
    assert!(skipped.len() < 10, "{:?}", bindings.skipped);
    let accounted: BTreeSet<String> = bindings.functions.union(&skipped).cloned().collect();
    let missing: Vec<&String> = header.difference(&accounted).collect();
    let extra: Vec<&String> = bindings.functions.difference(&header).collect();
    assert!(missing.is_empty(), "declared in the headers but not bound: {missing:?}");
    assert!(extra.is_empty(), "bound but not in the headers: {extra:?}");
}

/// Every struct has the size, the alignment and the field offsets the C compiler gives it:
/// a C program that includes `raylib.h` prints them, and so does an Ebe program.
#[test]
fn the_structs_are_laid_out_as_in_c() {
    let bindings = bindings();
    let dir = std::env::temp_dir().join(format!("ebe-raylib-layout-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut c = String::from(
        "#include <stdio.h>\n#include <stddef.h>\n#include \"raylib.h\"\nint main(void) {\n",
    );
    let mut e =
        String::from("use core::{alloc, dealloc};\nuse raylib;\n\nfn main() {\n    unchecked {\n");
    for s in &bindings.layouts {
        let cname = if s.name == "Quaternion" { "Vector4" } else { s.name.as_str() };
        c.push_str(&format!(
            "    printf(\"{0} %zu %zu\\n\", sizeof({1}), _Alignof({1}));\n",
            s.name, cname
        ));
        e.push_str(&format!("        println(\"{0} {{}} {{}}\", size_of::<raylib::{0}>(), align_of::<raylib::{0}>());\n", s.name));
        e.push_str(&format!("        let p = alloc::<raylib::{}>(1);\n", s.name));
        for (field, member, _) in &s.fields {
            c.push_str(&format!(
                "    printf(\"{0}.{field} %zu\\n\", offsetof({1}, {member}));\n",
                s.name, cname
            ));
            e.push_str(&format!(
                "        println(\"{0}.{field} {{}}\", (&(*p).{field}) as *u8 as usize - p as *u8 as usize);\n",
                s.name
            ));
        }
        e.push_str("        dealloc(p);\n");
    }
    c.push_str("    return 0;\n}\n");
    e.push_str("    }\n}\n");

    std::fs::write(dir.join("layout.c"), c).unwrap();
    let cc = std::env::var("CC")
        .unwrap_or_else(|_| if cfg!(windows) { "clang".into() } else { "cc".into() });
    let exe = dir.join(if cfg!(windows) { "layout.exe" } else { "layout" });
    let status = std::process::Command::new(cc)
        .arg("-I")
        .arg(repo("vendor/raylib/native/raylib/src"))
        .arg(dir.join("layout.c"))
        .arg("-o")
        .arg(&exe)
        .status()
        .unwrap();
    assert!(status.success());
    let expected = String::from_utf8(std::process::Command::new(&exe).output().unwrap().stdout)
        .unwrap()
        .replace("\r\n", "\n");

    // Verify both the generator's computed offsets and the Ebe compiler's actual struct layout
    // (using a stub raylib package with only the pure-Ebe declaration files, no C compilation).
    let mut computed = String::new();
    for s in &bindings.layouts {
        computed.push_str(&format!("{} {} {}\n", s.name, s.size, s.align));
        for (field, _, offset) in &s.fields {
            computed.push_str(&format!("{}.{field} {offset}\n", s.name));
        }
    }
    assert_eq!(computed, expected);

    let stub = dir.join("raylib_stub");
    std::fs::create_dir_all(stub.join("src")).unwrap();
    std::fs::write(stub.join("ebe.toml"), "[package]\nname = \"raylib\"\nversion = \"0.1.0\"\n")
        .unwrap();
    for file in ["structs.ebe", "enums.ebe"] {
        let src = repo(&format!("vendor/raylib/src/{file}"));
        if src.is_file() {
            std::fs::copy(&src, stub.join("src").join(file)).unwrap();
        }
    }
    let manifest = format!(
        "[package]\nname = \"raylib_layout\"\n\n[dependencies]\nraylib = {{ path = '{}' }}\n",
        stub.display()
    );
    let ws = Workspace::with_manifest(&manifest, &[("src/main.ebe", &e)]);
    let actual = common::run_workspace(&ws);
    assert_eq!(actual.code, 0, "{}", actual.stderr);
    assert_eq!(actual.stdout.replace("\r\n", "\n"), expected);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A copy of `vendor/raylib/examples/flappy` that points at the package in this repository.
fn example() -> Workspace {
    let manifest = format!(
        "[package]\nname = \"flappy\"\n\n[dependencies]\nraylib = {{ path = '{}' }}\n",
        repo("vendor/raylib").display()
    );
    let main = std::fs::read_to_string(repo("vendor/raylib/examples/flappy/main.ebe")).unwrap();
    Workspace::with_manifest(&manifest, &[("src/main.ebe", &main)])
}

/// The bindings and the game type-check. This needs no C compiler and no display.
#[test]
fn the_package_and_the_example_check_cleanly() {
    let ws = example();
    let engine = ws.engine();
    let diagnostics = engine.diagnostics(View::Disk);
    assert!(diagnostics.keys().any(|p| p.starts_with(repo("vendor/raylib/src"))));
    let problems: Vec<String> = diagnostics
        .iter()
        .flat_map(|(path, diags)| {
            diags
                .iter()
                .map(move |d| format!("{}: {:?}: {}", path.display(), d.severity, d.message))
        })
        .collect();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Compiles raylib from source and links the game, which proves every bound function exists
/// under that name. It needs the platform's windowing headers (Cocoa, or X11 and OpenGL on
/// Linux), so it only runs on request: `cargo test -p ebe-engine --test raylib -- --ignored`.
#[test]
#[ignore = "builds raylib from source; needs the system's windowing libraries"]
fn the_example_builds_and_links() {
    let ws = example();
    let engine = ws.engine();
    let result = engine.build();
    assert!(
        !result.diagnostics.values().flatten().any(|d| d.severity == Severity::Error),
        "{}",
        render(&ws.root, &result)
    );
    let Some(exe) = &result.output else {
        panic!("build failed:\n{}", render(&ws.root, &result));
    };
    assert!(exe.is_file());
    assert!(
        result.notes.iter().any(|n| n.contains("compiled native library `raylib`")),
        "{:?}",
        result.notes
    );
}

/// The package's vector, quaternion and matrix math, and `core::math3d`'s through the
/// package's conversions, agree with raymath's, whose C functions are compiled into raylib. Builds raylib, so it runs on request.
#[test]
#[ignore = "builds raylib from source; needs the system's windowing libraries"]
fn the_math_agrees_with_raymath() {
    let manifest = format!(
        "[package]\nname = \"math\"\n\n[dependencies]\nraylib = {{ path = '{}' }}\n",
        repo("vendor/raylib").display()
    );
    let main = read("crates/ebe-engine/tests/fixtures/raylib_math.ebe");
    let ws = Workspace::with_manifest(&manifest, &[("src/main.ebe", &main)]);
    let out = common::run_workspace(&ws);
    assert!(!out.stdout.contains("DIFFERENT"), "{}", out.stdout);
    assert_eq!(out.stdout.matches(" ok\n").count(), 21, "{}", out.stdout);
    assert!(out.stdout.ends_with("71 45 60 255\n5.0 5.0 -0.8\n"), "{}", out.stdout);
}
