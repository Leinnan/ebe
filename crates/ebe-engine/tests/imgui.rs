//! The Dear ImGui packages (`vendor/imgui`, `vendor/imgui_raylib`, `vendor/imgui_glfw`) and
//! the examples that use them.
//!
//! Programs are compiled from copies in temporary directories, so these tests never touch the
//! packages' or the examples' `.ebe` directories.

mod common;
mod imgui_bindings;

use std::collections::BTreeSet;
use std::path::PathBuf;

use common::Workspace;
use ebe_engine::View;

fn repo(path: &str) -> PathBuf {
    dunce::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)).unwrap()
}

fn read(path: &str) -> String {
    std::fs::read_to_string(repo(path)).unwrap().replace("\r\n", "\n")
}

/// A manifest for a program that depends on the named packages of `vendor/`.
fn manifest(name: &str, packages: &[&str]) -> String {
    let mut text = format!("[package]\nname = \"{name}\"\n\n[dependencies]\n");
    for package in packages {
        text.push_str(&format!(
            "{package} = {{ path = '{}' }}\n",
            repo(&format!("vendor/{package}")).display()
        ));
    }
    text
}

/// The diagnostics of a workspace, one per line.
fn problems(ws: &Workspace) -> Vec<String> {
    let engine = ws.engine();
    let diagnostics = engine.diagnostics(View::Disk);
    diagnostics
        .iter()
        .flat_map(|(path, diags)| {
            diags
                .iter()
                .map(move |d| format!("{}: {:?}: {}", path.display(), d.severity, d.message))
        })
        .collect()
}

/// `src/sys/ffi.ebe` and `src/enums.ebe` are what the generator makes of `dcimgui.json`.
/// With `UPDATE_EXPECT` set, the files are rewritten instead.
#[test]
fn the_bindings_are_generated_from_dear_bindings() {
    let bindings = imgui_bindings::generate(&read("vendor/imgui/native/dcimgui/dcimgui.json"));
    let files = [
        ("vendor/imgui/src/sys/ffi.ebe", &bindings.ffi),
        ("vendor/imgui/src/enums.ebe", &bindings.enums),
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
            "{path} is out of date: run `UPDATE_EXPECT=1 cargo test -p ebe-engine --test imgui`"
        );
    }
}

/// The names of the functions `dcimgui.h` declares.
fn header_functions(text: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for line in text.lines().filter(|l| l.starts_with("CIMGUI_API ")) {
        let Some(open) = line.find('(') else { continue };
        let head = line[..open].trim_end();
        let name = head.rsplit(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap();
        names.insert(name.to_string());
    }
    names
}

/// Every function of the C API is bound, except those that take a `va_list` and those the
/// package's defines compile out.
#[test]
fn the_bindings_declare_every_function_of_the_header() {
    let bindings = imgui_bindings::generate(&read("vendor/imgui/native/dcimgui/dcimgui.json"));
    let header = header_functions(&read("vendor/imgui/native/dcimgui/dcimgui.h"));
    assert!(header.len() > 700, "{}", header.len());
    for (name, why) in &bindings.skipped {
        assert_eq!(why, "takes a `va_list`", "{name}");
        assert!(name.ends_with('V') || name.ends_with("VPtr") || name.ends_with("fv"), "{name}");
    }
    let skipped: BTreeSet<String> = bindings.skipped.iter().map(|(n, _)| n.clone()).collect();
    let accounted: BTreeSet<String> =
        bindings.functions.iter().chain(&skipped).chain(&bindings.inactive).cloned().collect();
    let missing: Vec<&String> = header.difference(&accounted).collect();
    let extra: Vec<&String> = bindings.functions.difference(&header).collect();
    assert!(missing.is_empty(), "declared in dcimgui.h but not bound: {missing:?}");
    assert!(extra.is_empty(), "bound but not in dcimgui.h: {extra:?}");
}

fn manifest_sources(manifest: &str) -> BTreeSet<String> {
    manifest
        .lines()
        .map(str::trim)
        .filter_map(|l| l.strip_prefix('"').and_then(|l| l.split('"').next()))
        .filter(|s| s.ends_with(".c") || s.ends_with(".cpp") || s.ends_with(".m"))
        .map(str::to_string)
        .collect()
}

fn files_in(dir: &str, exts: &[&str]) -> BTreeSet<String> {
    std::fs::read_dir(repo(dir))
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| exts.iter().any(|ext| n.ends_with(ext)))
        .collect()
}

/// Each manifest builds every source vendored with it, and lists no source that is not there.
#[test]
fn the_manifests_build_every_vendored_source() {
    let core = manifest_sources(&read("vendor/imgui/ebe.toml"));
    for file in files_in("vendor/imgui/native/imgui", &[".cpp"]) {
        assert!(
            core.contains(&format!("native/imgui/{file}")),
            "vendor/imgui does not build {file}"
        );
    }
    let glfw = manifest_sources(&read("vendor/imgui_glfw/ebe.toml"));
    for file in files_in("vendor/imgui_glfw/native/glfw/src", &[".c", ".m"]) {
        assert!(
            glfw.contains(&format!("native/glfw/src/{file}")),
            "vendor/imgui_glfw does not build {file}"
        );
    }
    let raylib = manifest_sources(&read("vendor/imgui_raylib/ebe.toml"));
    for (package, sources) in [("imgui", &core), ("imgui_glfw", &glfw), ("imgui_raylib", &raylib)] {
        for source in sources {
            assert!(
                repo(&format!("vendor/{package}")).join(source).is_file(),
                "vendor/{package} lists {source}"
            );
        }
    }
}

/// A C program that prints the size and alignment of every struct the bindings lay out, and
/// the offset of every field.
fn layout_in_c(bindings: &imgui_bindings::Bindings) -> String {
    let mut c = String::from(
        "#include <stdio.h>\n#include <stddef.h>\n#include \"dcimgui.h\"\nint main(void) {\n",
    );
    for s in &bindings.structs {
        c.push_str(&format!(
            "    printf(\"{0} %zu %zu\\n\", sizeof({0}), _Alignof({0}));\n",
            s.name
        ));
        for (field, _, member, _) in &s.fields {
            if let Some(member) = member {
                c.push_str(&format!(
                    "    printf(\"{0}.{field} %zu\\n\", offsetof({0}, {member}));\n",
                    s.name
                ));
            }
        }
    }
    c.push_str("    return 0;\n}\n");
    c
}

/// The same, as Ebe sees the declarations in `sys/ffi.ebe`.
fn layout_in_ebe(bindings: &imgui_bindings::Bindings) -> String {
    let mut e = String::from(
        "use core::{alloc, dealloc};\nuse imgui::sys;\n\nfn main() {\n    unchecked {\n",
    );
    for s in &bindings.structs {
        e.push_str(&format!(
            "        println(\"{0} {{}} {{}}\", size_of::<sys::{0}>(), align_of::<sys::{0}>());\n",
            s.name
        ));
        let typed: Vec<_> = s.fields.iter().filter(|f| f.2.is_some()).collect();
        if typed.is_empty() {
            continue;
        }
        e.push_str(&format!("        let p = alloc::<sys::{}>(1);\n", s.name));
        for (field, ty, _, _) in typed {
            let ty = if ty.starts_with('*')
                || ty.starts_with('[')
                || ty.starts_with("fn")
                || ty.contains("::")
            {
                ty.clone()
            } else if ty.chars().next().unwrap().is_uppercase() {
                format!("sys::{ty}")
            } else {
                ty.clone()
            };
            let ty = qualify(&ty);
            e.push_str(&format!(
                "        println(\"{0}.{field} {{}}\", (&(*p).{field}) as *{ty} as usize - p as usize);\n",
                s.name
            ));
        }
        e.push_str("        dealloc(p);\n");
    }
    e.push_str("    }\n}\n");
    e
}

/// `sys::` before the names of the bindings' own types in an Ebe type.
fn qualify(ty: &str) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        if word.starts_with("Im") && !out.ends_with("sys::") {
            out.push_str("sys::");
        }
        out.push_str(word);
        word.clear();
    };
    for c in ty.chars() {
        if c.is_alphanumeric() || c == '_' {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            out.push(c);
        }
    }
    flush(&mut word, &mut out);
    out
}

/// Every struct in `sys/ffi.ebe` has the size, the alignment and the field offsets the C
/// compiler gives it. Builds Dear ImGui, so it runs on request:
/// `cargo test -p ebe-engine --test imgui -- --ignored`.
#[test]
#[ignore = "builds Dear ImGui from source (C++)"]
fn the_structs_are_laid_out_as_in_c() {
    let bindings = imgui_bindings::generate(&read("vendor/imgui/native/dcimgui/dcimgui.json"));

    let dir = std::env::temp_dir().join(format!("ebe-imgui-layout-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("layout.c");
    let exe = dir.join(format!("layout{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&source, layout_in_c(&bindings)).unwrap();
    let compiler = if cfg!(windows) { "clang" } else { "cc" };
    let out = std::process::Command::new(compiler)
        .arg("-DIMGUI_DISABLE_OBSOLETE_FUNCTIONS")
        .arg("-I")
        .arg(repo("vendor/imgui/native/dcimgui"))
        .arg("-I")
        .arg(repo("vendor/imgui/native/imgui"))
        .arg(&source)
        .arg("-o")
        .arg(&exe)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let c = std::process::Command::new(&exe).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let c = String::from_utf8_lossy(&c.stdout).replace("\r\n", "\n");

    let ws = Workspace::with_manifest(
        &manifest("layout", &["imgui"]),
        &[("src/main.ebe", &layout_in_ebe(&bindings))],
    );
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
    assert!(c.lines().count() > 500);
}

/// Feeds ImGui a window's worth of input by hand, with no backend and no display: a click on
/// a button, text in a field, a table and a plot. Builds Dear ImGui, so it runs on request.
const HEADLESS: &str = r#"
use imgui;
use imgui::vec2;

struct State {
    name: imgui::TextBuffer,
    typed: imgui::TextBuffer,
    clicks: i32,
    value: f32,
    choice: i32,
    typed_at: imgui::Vec2,
    ticked: bool,
    menu: bool,
}

fn frame(state: &mut State) {
    imgui::new_frame();
    imgui::set_next_window_pos(vec2(10.0, 10.0), 0);
    imgui::set_next_window_size(vec2(400.0, 400.0), 0);
    if imgui::begin_ex("Smoke", imgui::WINDOW_FLAGS_MENU_BAR) {
        if imgui::begin_menu_bar() {
            if imgui::begin_menu("File") {
                state.menu = true;
                imgui::end_menu();
            }
            imgui::end_menu_bar();
        }
        if imgui::button("Press") {
            state.clicks += 1;
        }
        imgui::same_line();
        imgui::checkbox("Tick", &mut state.ticked);
        imgui::slider_f32("Value", &mut state.value, 0.0, 10.0);
        imgui::combo("Choice", &mut state.choice, ["one", "two", "three"].as_slice());
        imgui::input_text("Name", &mut state.name);
        imgui::input_text_with_hint("Typed", "type here", &mut state.typed, 0);
        state.typed_at = imgui::item_rect_min().add(vec2(5.0, 5.0));
        imgui::text(format("clicks {}", state.clicks).as_str());
        if imgui::begin_table("t", 2, imgui::TABLE_FLAGS_BORDERS) {
            imgui::table_setup_column("A", 0);
            imgui::table_setup_column("B", 0);
            imgui::table_headers_row();
            imgui::table_next_row();
            imgui::table_next_column();
            imgui::text("a");
            imgui::table_next_column();
            imgui::text("b");
            imgui::end_table();
        }
        let values = [1.0f32, 3.0, 2.0];
        imgui::plot_lines("plot", values.as_slice());
        let draw = imgui::window_draw_list();
        let at = imgui::cursor_screen_pos();
        draw.add_circle_filled(at.add(vec2(20.0, 20.0)), 10.0, imgui::rgb(255, 0, 0), 0);
        imgui::dummy(vec2(40.0, 40.0));
    }
    imgui::end();
    imgui::render();
}

fn main() {
    let ctx = imgui::create_context();
    let io = imgui::io();
    io.set_ini_filename(None);
    io.set_display_size(vec2(800.0, 600.0));
    io.set_delta_time(1.0 / 60.0);
    io.set_backend_flags(io.backend_flags() | imgui::BACKEND_FLAGS_RENDERER_HAS_TEXTURES);
    let mut state = State {
        clicks: 0,
        ticked: false,
        value: 2.5,
        choice: 1,
        name: imgui::TextBuffer::from("zażółć gęślą jaźń"),
        typed: imgui::TextBuffer::new(),
        typed_at: imgui::Vec2::zero(),
        menu: false,
    };

    frame(&mut state);
    // the button is the first widget below the title and menu bars
    let pad = imgui::style().window_padding();
    let x = 10.0 + pad.x + 10.0;
    let y = 10.0 + 2.0 * imgui::frame_height() + pad.y + 5.0;
    io.add_mouse_pos_event(x, y);
    frame(&mut state);
    io.add_mouse_button_event(imgui::MOUSE_BUTTON_LEFT, true);
    frame(&mut state);
    io.add_mouse_button_event(imgui::MOUSE_BUTTON_LEFT, false);
    frame(&mut state);
    frame(&mut state);

    // click into the empty field and type more than its buffer holds at first
    io.add_mouse_pos_event(state.typed_at.x, state.typed_at.y);
    frame(&mut state);
    io.add_mouse_button_event(imgui::MOUSE_BUTTON_LEFT, true);
    frame(&mut state);
    io.add_mouse_button_event(imgui::MOUSE_BUTTON_LEFT, false);
    frame(&mut state);
    io.add_input_characters("The quick brown fox jumps over the lazy dog, zażółć gęślą jaźń.");
    frame(&mut state);
    frame(&mut state);

    let data = imgui::draw_data();
    let vertices = unchecked { (*data).TotalVtxCount };
    println("clicks {}", state.clicks);
    println("drawn {}", vertices > 100);
    println("name {}", state.name.as_str());
    println("typed {} {}", state.typed.len(), state.typed.as_str());
    println("menu {}", state.menu);
    println("frames {}", imgui::frame_count());
    println("version {}", imgui::VERSION);
    ctx.destroy();
}
"#;

#[test]
#[ignore = "builds Dear ImGui from source (C++)"]
fn a_program_drives_imgui_without_a_backend() {
    let ws =
        Workspace::with_manifest(&manifest("headless", &["imgui"]), &[("src/main.ebe", HEADLESS)]);
    let out = common::run_workspace(&ws);
    assert_eq!(
        out.stdout,
        "clicks 1\ndrawn true\nname zażółć gęślą jaźń\ntyped 72 The quick brown fox jumps over the lazy dog, zażółć gęślą jaźń.\nmenu false\nframes 10\nversion 1.93.1\n",
        "stderr: {}",
        out.stderr
    );
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
}

/// The package type-checks without a C compiler.
#[test]
fn the_package_checks_cleanly() {
    let ws =
        Workspace::with_manifest(&manifest("check", &["imgui"]), &[("src/main.ebe", HEADLESS)]);
    let found = problems(&ws);
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// The examples type-check against the packages in this repository. No C compiler needed.
#[test]
fn the_examples_check_cleanly() {
    let particles = include_str!("../../../vendor/imgui_raylib/examples/particles/main.ebe");
    let explorer = include_str!("../../../vendor/imgui_glfw/examples/explorer/main.ebe");
    for (name, packages, main) in [
        ("particles", &["imgui", "imgui_raylib", "raylib"][..], particles),
        ("explorer", &["imgui", "imgui_glfw"][..], explorer),
    ] {
        let ws = Workspace::with_manifest(&manifest(name, packages), &[("src/main.ebe", main)]);
        let found = problems(&ws);
        assert!(found.is_empty(), "{name}:\n{}", found.join("\n"));
    }
}

/// A raylib window with ImGui in it, which closes itself.
const RAYLIB_WINDOW: &str = r#"
use imgui;
use imgui_raylib;
use raylib;
use raylib::Color;

fn main() {
    raylib::set_trace_log_level(raylib::LOG_WARNING);
    raylib::init_window(640, 480, "imgui on raylib");
    imgui_raylib::setup(true);
    imgui::io().set_ini_filename(None);
    let mut frames = 0;
    let mut value: f32 = 0.5;
    while !raylib::window_should_close() && frames < 30 {
        raylib::begin_drawing();
        raylib::clear_background(Color::dark_gray());
        imgui_raylib::begin();
        if imgui::begin("Hello") {
            imgui::text("from Ebe");
            imgui::slider_f32("value", &mut value, 0.0, 1.0);
        }
        imgui::end();
        imgui::show_demo_window();
        imgui_raylib::end();
        raylib::end_drawing();
        frames += 1;
    }
    let drawn = imgui::io().metrics_render_vertices() > 100;
    imgui_raylib::shutdown();
    raylib::close_window();
    println("frames {} drawn {}", frames, drawn);
}
"#;

/// `cargo test -p ebe-engine --test imgui -- --ignored` (under `xvfb-run` where there is no
/// screen).
#[test]
#[ignore = "opens a window; builds raylib and Dear ImGui from source"]
fn the_raylib_backend_opens_a_window() {
    let ws = Workspace::with_manifest(
        &manifest("rlwindow", &["imgui", "imgui_raylib", "raylib"]),
        &[("src/main.ebe", RAYLIB_WINDOW)],
    );
    let out = common::run_workspace(&ws);
    assert_eq!(out.stdout, "frames 30 drawn true\n", "stderr: {}", out.stderr);
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
}

/// A GLFW window with ImGui in it, which closes itself.
const GLFW_WINDOW: &str = r#"
use imgui;
use imgui_glfw::App;

fn main() {
    let app = App::new("imgui on GLFW", 640, 480).unwrap();
    imgui::io().set_ini_filename(None);
    let mut frames = 0;
    let mut value: f32 = 0.5;
    let mut drawn = false;
    while app.begin_frame() {
        if imgui::begin("Hello") {
            imgui::text("from Ebe");
            imgui::slider_f32("value", &mut value, 0.0, 1.0);
        }
        imgui::end();
        imgui::show_demo_window();
        app.end_frame(imgui::vec4(0.2, 0.25, 0.3, 1.0));
        drawn = imgui::io().metrics_render_vertices() > 100;
        frames += 1;
        if frames == 30 {
            app.close();
        }
    }
    println("frames {} drawn {}", frames, drawn);
}
"#;

#[test]
#[ignore = "opens a window; builds GLFW and Dear ImGui from source"]
fn the_glfw_backend_opens_a_window() {
    let ws = Workspace::with_manifest(
        &manifest("glwindow", &["imgui", "imgui_glfw"]),
        &[("src/main.ebe", GLFW_WINDOW)],
    );
    let out = common::run_workspace(&ws);
    assert_eq!(out.stdout, "frames 30 drawn true\n", "stderr: {}", out.stderr);
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
}

/// Both backends compile and link, without running: for machines with no OpenGL 3 to open a
/// window with, such as CI's Windows runners.
#[test]
#[ignore = "builds raylib, GLFW and Dear ImGui from source"]
fn the_backends_build_and_link() {
    for (name, packages, main) in [
        ("rlbuild", &["imgui", "imgui_raylib", "raylib"][..], RAYLIB_WINDOW),
        ("glbuild", &["imgui", "imgui_glfw"][..], GLFW_WINDOW),
    ] {
        let ws = Workspace::with_manifest(&manifest(name, packages), &[("src/main.ebe", main)]);
        let engine = ws.engine();
        let result = engine.build();
        let Some(exe) = &result.output else {
            panic!("{name} did not build:\n{}", common::render(&ws.root, &result));
        };
        assert!(exe.is_file());
        for package in packages {
            assert!(
                result
                    .notes
                    .iter()
                    .any(|n| n.contains(&format!("compiled native library `{package}`"))),
                "{:?}",
                result.notes
            );
        }
    }
}

/// `imgui::inspect` shows a `#[reflect]` value as widgets and edits it: a click on the check
/// box it makes for a `bool` field, in the value column of its table, changes the field, and the
/// fields it is not asked to change (a `u64` beyond 32 bits, a one-row grid position, an
/// `Option`) stay as they were. Builds Dear ImGui, so it runs on request.
const INSPECT: &str = r#"
use core::reflect;
use imgui;
use imgui::vec2;

#[reflect]
enum Mood {
    Calm,
    Angry,
}

#[reflect]
struct Cell {
    x: i32,
    y: i32,
}

#[reflect]
struct Piece {
    alive: bool,
    #[range(min = 0, max = 10)]
    health: i32,
    speed: f32,
    name: String,
    mood: Mood,
    #[hide]
    secret: u64,
    path: Vec<i32>,
    seed: u64,
    at: Cell,
    best: Option<u32>,
}

fn frame(piece: &mut Piece) -> bool {
    imgui::new_frame();
    imgui::set_next_window_pos(vec2(0.0, 0.0), 0);
    imgui::set_next_window_size(vec2(400.0, 400.0), 0);
    let mut changed = false;
    if imgui::begin("Inspector") {
        imgui::set_next_item_open(true, 0);
        changed = imgui::inspect("piece", reflect::of_mut(piece));
        let filter = imgui::TextFilter::new();
        changed = imgui::inspect_filtered("filtered", reflect::of_mut(piece), &filter) || changed;
        imgui::inspect_ref("shown", reflect::of(piece));
    }
    imgui::end();
    imgui::render();
    changed
}

fn main() {
    let ctx = imgui::create_context();
    let io = imgui::io();
    io.set_ini_filename(None);
    io.set_display_size(vec2(800.0, 600.0));
    io.set_delta_time(1.0 / 60.0);
    io.set_backend_flags(io.backend_flags() | imgui::BACKEND_FLAGS_RENDERER_HAS_TEXTURES);
    let mut path = Vec::new();
    path.push(3);
    let mut piece = Piece { alive: false, health: 3, speed: 1.5, name: String::from("Player"), mood: Mood::Calm, secret: 7, path, seed: 1 << 40, at: Cell { x: 4, y: -2 }, best: None };
    let quiet = frame(&mut piece);
    // the check box for `alive` starts the value column of the row under the tree node's
    let pad = imgui::style().window_padding();
    let x = pad.x + (400.0 - 2.0 * pad.x) * 0.42 + 12.0;
    let y = imgui::frame_height() + pad.y + imgui::text_line_height() + 4.0 + imgui::frame_height() * 0.5 + 2.0;
    io.add_mouse_pos_event(x, y);
    frame(&mut piece);
    io.add_mouse_button_event(imgui::MOUSE_BUTTON_LEFT, true);
    frame(&mut piece);
    io.add_mouse_button_event(imgui::MOUSE_BUTTON_LEFT, false);
    let clicked = frame(&mut piece);
    frame(&mut piece);
    println("{} {} {} {} {} {} {} {}", quiet, clicked, piece.alive, piece.health, piece.seed, piece.at.x, piece.at.y, piece.best.is_none());
    ctx.destroy();
}
"#;

#[test]
#[ignore = "builds Dear ImGui from source (C++)"]
fn the_inspector_edits_a_reflected_value() {
    let ws =
        Workspace::with_manifest(&manifest("inspect", &["imgui"]), &[("src/main.ebe", INSPECT)]);
    let out = common::run_workspace(&ws);
    assert_eq!(out.stdout, "false true true 3 1099511627776 4 -2 true\n", "stderr: {}", out.stderr);
}

/// The inspector type-checks without a C compiler.
#[test]
fn the_inspector_checks_cleanly() {
    let ws = Workspace::with_manifest(&manifest("check", &["imgui"]), &[("src/main.ebe", INSPECT)]);
    let found = problems(&ws);
    assert!(found.is_empty(), "{}", found.join("\n"));
}
