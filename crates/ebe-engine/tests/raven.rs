//! The Raven package (`vendor/raven`).

mod c_bindings;
mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;

use c_bindings::{Config, dump};
use ebe_sema::target::{Arch, Env, Os, Target};

fn repo(path: &str) -> PathBuf {
    dunce::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)).unwrap()
}

fn read(path: &str) -> String {
    std::fs::read_to_string(repo(path)).unwrap().replace("\r\n", "\n")
}

/// The header the API description and the layout check include.
const INCLUDE: &str = "Raven.h";

/// How Raven's API becomes `vendor/raven`.
fn config() -> Config<'static> {
    Config {
        package: "raven",
        title: "Raven 0.3.1",
        // functions are `R<object>_<action>`, types `R<Name>`, constants `R_<NAME>`: the
        // prefix goes, as it does for SDL's `SDL_`
        renames: &[("R_", ""), ("R", "")],
        test: "raven",
        ..Default::default()
    }
}

fn bindings() -> c_bindings::Bindings {
    c_bindings::generate(&read("vendor/raven/native/api/raven_api.json"), &config())
}

/// `src/sys/ffi.ebe` and `src/enums.ebe` are what the generator makes of
/// `native/api/raven_api.json`. With `UPDATE_EXPECT` set, the files are rewritten instead.
#[test]
fn the_bindings_are_generated_from_the_api_description() {
    let bindings = bindings();
    let files = [
        ("vendor/raven/src/sys/ffi.ebe", &bindings.ffi),
        ("vendor/raven/src/enums.ebe", &bindings.enums),
    ];
    if std::env::var_os("UPDATE_EXPECT").is_some() {
        for (path, text) in files {
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        return;
    }
    for (path, text) in files {
        assert!(
            read(path) == *text,
            "{path} is out of date: run `UPDATE_EXPECT=1 cargo test -p ebe-engine --test raven`"
        );
    }
}

/// The functions Raven's headers declare with `RAVEN_API`, by header.
fn header_functions() -> Vec<(String, String)> {
    let dir = repo("vendor/raven/native/raven/include/raven");
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    let mut out = Vec::new();
    for file in files {
        let header = file.file_name().unwrap().to_string_lossy().to_string();
        // the two platform headers are not part of `Raven.h`: the package's own shims for
        // Android's NativeActivity and the browser's page call them
        if header == "raven_android.h" || header == "raven_emscripten.h" {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap();
        for line in text.lines() {
            let Some(rest) = line.trim_start().strip_prefix("RAVEN_API ") else { continue };
            let Some(open) = rest.find('(') else { continue };
            let name: String = rest[..open]
                .trim_end()
                .chars()
                .rev()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            let name: String = name.chars().rev().collect();
            if name.starts_with('R') {
                out.push((name, header.clone()));
            }
        }
    }
    out
}

/// Every public function of the umbrella header is declared.
#[test]
fn the_bindings_declare_every_function_of_the_headers() {
    let bindings = bindings();
    let header = header_functions();
    assert!(header.len() > 1600, "{}", header.len());
    assert!(bindings.skipped.is_empty(), "{:?}", bindings.skipped);
    let missing: Vec<String> = header
        .iter()
        .filter(|(name, _)| !bindings.functions.contains(name))
        .map(|(name, file)| format!("{name} ({file})"))
        .collect();
    assert!(missing.is_empty(), "declared in the headers but not bound: {missing:?}");
    let declared: BTreeSet<&str> = header.iter().map(|(n, _)| n.as_str()).collect();
    let extra: Vec<&String> =
        bindings.functions.iter().filter(|n| !declared.contains(n.as_str())).collect();
    assert!(extra.is_empty(), "bound but not declared in a header: {extra:?}");
}

/// All sources exist, appear once per target and match the keys of any per-source flags.
#[test]
fn the_manifest_lists_valid_sources_for_each_target() {
    let doc: toml::Table = read("vendor/raven/ebe.toml").parse().unwrap();
    let native: ebe_native::Native = doc.get("native").unwrap().clone().try_into().unwrap();
    let package = repo("vendor/raven");
    let desktops = [
        Target { arch: Arch::Aarch64, os: Os::Macos, env: Env::None },
        Target { arch: Arch::X86_64, os: Os::Linux, env: Env::Gnu },
        Target { arch: Arch::X86_64, os: Os::Windows, env: Env::Msvc },
    ];
    for target in desktops.into_iter().chain(Target::OTHERS) {
        let config = native.for_target(target);
        let name = target.triple();
        let mut sources = BTreeSet::new();
        for source in &config.sources {
            assert!(package.join(source).is_file(), "{name} names missing source `{source}`");
            assert!(sources.insert(source), "{name} lists `{source}` twice");
        }
        for source in config.source_cflags.keys() {
            assert!(
                sources.contains(source),
                "{name} gives flags to `{source}` without listing it in `sources`"
            );
        }
    }
}

/// A C program that prints the size, the alignment and the field offsets of every struct
/// the bindings lay out.
fn layout_in_c(bindings: &c_bindings::Bindings) -> String {
    let mut c = String::from("#include <stdio.h>\n#include <stddef.h>\n");
    c.push_str(&format!("#include <{INCLUDE}>\n"));
    c.push_str("int main(void) {\n");
    for s in &bindings.structs {
        c.push_str(&format!(
            "    printf(\"{0} %zu %zu\\n\", sizeof({0}), _Alignof({0}));\n",
            s.name
        ));
        for (field, _, member) in &s.fields {
            c.push_str(&format!(
                "    printf(\"{0}.{field} %zu\\n\", offsetof({0}, {member}));\n",
                s.name
            ));
        }
    }
    c.push_str("    return 0;\n}\n");
    c
}

/// The same, as Ebe sees the declarations in `sys/ffi.ebe`.
fn layout_in_ebe(bindings: &c_bindings::Bindings) -> String {
    let mut e = String::from(
        "use core::{alloc, dealloc};\nuse raven::sys;\n\nfn main() {\n    unchecked {\n",
    );
    for s in &bindings.structs {
        e.push_str(&format!(
            "        println(\"{0} {{}} {{}}\", size_of::<sys::{0}>(), align_of::<sys::{0}>());\n",
            s.name
        ));
        if s.fields.is_empty() {
            continue;
        }
        e.push_str(&format!("        let p = alloc::<sys::{}>(1);\n", s.name));
        for (field, ty, _) in &s.fields {
            e.push_str(&format!("        println(\"{0}.{field} {{}}\", (&(*p).{field}) as *{ty} as usize - p as usize);\n", s.name));
        }
        e.push_str("        dealloc(p);\n");
    }
    e.push_str("    }\n}\n");
    e
}

/// Every struct in `sys/ffi.ebe` has the size, the alignment and the field offsets the C
/// compiler gives it. Compiles Raven, so it runs on request:
/// `cargo test -p ebe-engine --test raven -- --ignored`.
#[test]
#[ignore = "compiles Raven from source"]
fn the_structs_are_laid_out_as_in_c() {
    let bindings = bindings();
    let dir = std::env::temp_dir().join(format!("ebe-raven-layout-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("layout.c");
    let exe = dir.join(format!("layout{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&source, layout_in_c(&bindings)).unwrap();
    let compiler = if cfg!(windows) { "clang" } else { "cc" };
    let out = std::process::Command::new(compiler)
        .arg("-I")
        .arg(repo("vendor/raven/native/raven/include"))
        .arg("-I")
        .arg(repo("vendor/raven/native/raven/third_party"))
        .arg(&source)
        .arg("-o")
        .arg(&exe)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let c = std::process::Command::new(&exe).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let c = String::from_utf8_lossy(&c.stdout).replace("\r\n", "\n");

    let manifest = format!(
        "[package]\nname = \"layout\"\n\n[dependencies]\nraven = {{ path = '{}' }}\n",
        repo("vendor/raven").display()
    );
    let ws =
        common::Workspace::with_manifest(&manifest, &[("src/main.ebe", &layout_in_ebe(&bindings))]);
    let ebe = common::run_workspace(&ws);
    assert_eq!(ebe.code, 0, "{}", ebe.stderr);
    let mismatches: Vec<String> = c
        .lines()
        .zip(ebe.stdout.lines())
        .filter(|(a, b)| a != b)
        .map(|(a, b)| format!("C: {a}   Ebe: {b}"))
        .collect();
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    assert_eq!(c.lines().count(), ebe.stdout.lines().count());
}

/// The safe API starts Raven headless, builds a window and its widgets, reads back what
/// Raven kept of them, and builds and reads an XML document. Compiles Raven, so it runs on
/// request: `cargo test -p ebe-engine --test raven -- --ignored`.
#[test]
#[ignore = "compiles Raven from source"]
fn the_safe_api_builds_and_reads_back_a_widget_tree() {
    let manifest = format!(
        "[package]\nname = \"smoke\"\n\n[dependencies]\nraven = {{ path = '{}' }}\n",
        repo("vendor/raven").display()
    );
    let main = r#"
use raven;
use raven::{Button, Checkbox, Label, Slider, TextInput, Window, hbox, vbox};

fn main() -> Result<(), String> {
    assert(!raven::on_ui_thread());
    raven::init_headless()?;
    assert(raven::on_ui_thread());
    let window = Window::new("Smoke", 320, 200);
    let content = vbox();
    content.set_spacing(8.0);
    window.set_content(content);

    let label = Label::new("Hello");
    content.add_child(label.widget()).set_halign(raven::HALIGN_CENTER);
    let row = content.add_child(hbox());
    let button = Button::new("Quit");
    row.add_child(button.widget());
    let check = Checkbox::new("On");
    check.set_checked(true);
    row.add_child(check.widget());
    let slider = Slider::new(0.0, 10.0);
    slider.set_value(4.0);
    row.add_child(slider.widget());
    let input = TextInput::new();
    input.set_text("typed");
    content.add_child(input.widget());

    println("label {}", label.text());
    println("check {}", check.checked());
    println("slider {:.1}", slider.value());
    println("input {}", input.text());
    println("children {} {}", content.child_count(), row.child_count());
    println("size {}x{}", window.size().0, window.size().1);
    println("found {}", window.find("none").is_valid());

    let document = raven::XmlDocument::parse("<VBox Spacing=\"4\"><Label Text=\"From XML\"/></VBox>");
    println("xml {} {}", document.is_valid(), document.root().tag());
    let built = document.create_widget();
    println("xml widget {}", built.is_valid());
    document.destroy();
    built.destroy();

    raven::on_action("inspect", |sender| println("action {}", sender.raw() == label.widget().raw()));
    raven::fire("inspect", label.widget());
    raven::on_frame(|_delta| println("frame"));
    assert(raven::draw());

    window.destroy();
    raven::shutdown();
    assert(!raven::on_ui_thread());
    Ok(())
}
"#;
    let ws = common::Workspace::with_manifest(&manifest, &[("src/main.ebe", main)]);
    let out = common::run_workspace(&ws);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "label Hello\ncheck true\nslider 4.0\ninput typed\nchildren 3 3\nsize 320x200\nfound false\n\
         xml true VBox\nxml widget true\naction true\nframe\n"
    );
}

/// Writes `native/api/raven_api.json` from the headers. Needs clang, and runs on macOS when
/// Raven is updated:
/// `EBE_DUMP_RAVEN_API=1 cargo test -p ebe-engine --test raven dump_api -- --ignored`.
#[test]
#[ignore = "describes Raven's headers anew, with clang"]
fn dump_api() {
    if std::env::var_os("EBE_DUMP_RAVEN_API").is_none() {
        return;
    }
    let scratch = std::env::temp_dir().join(format!("ebe-raven-dump-{}", std::process::id()));
    let include = repo("vendor/raven/native/raven/include");
    let lib = dump::Library {
        includes: &[INCLUDE],
        search: vec![include.clone(), repo("vendor/raven/native/raven/third_party")],
        headers: vec![include.join("raven")],
        prefixes: &["R"],
        // the build's own macros, not constants of the API
        platform: &["RAVEN_", "RVN_"],
        prologue: "",
        marker: "RAVEN_API",
        init_marker: "",
    };
    let json = dump::dump(&lib, &scratch);
    let dir = repo("vendor/raven/native").join("api");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("raven_api.json"), json).unwrap();
    let _ = std::fs::remove_dir_all(&scratch);
}
