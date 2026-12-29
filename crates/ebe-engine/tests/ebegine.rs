//! `vendor/ebegine`, the game engine on wgpu and SDL3: that it and its examples type-check
//! (fast, builds nothing), and, left out by default since they build wgpu with cargo and
//! SDL from source, its own tests and its examples running.
//!
//! The engine's tests are Ebe tests in the project `tests/ebegine`, not in the package: its
//! files name each other as `ebegine::gpu`, which only a program that depends on the package
//! can resolve.
//!
//! `EBE_CARGO_TARGET_DIR=target/wgpu-cargo cargo test -p ebe-engine --test ebegine -- --ignored`

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use ebe_engine::runner::{self, Collect, RunOptions};
use ebe_engine::{BuildOptions, Engine};

/// `path` in the repository; it need not exist (fetched assets may not have been).
fn repo(path: &str) -> PathBuf {
    dunce::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")).unwrap().join(path)
}

fn read(path: &str) -> String {
    std::fs::read_to_string(repo(path)).unwrap()
}

/// A manifest for a program on the engine, which also names SDL for its keys and gfx_core
/// for its colours.
fn manifest(name: &str) -> String {
    format!(
        "[package]\nname = \"{name}\"\n\n[dependencies]\nebegine = {{ path = '{}' }}\nsdl3 = {{ path = '{}' }}\ngfx_core = {{ path = '{}' }}\n",
        repo("vendor/ebegine").display(),
        repo("vendor/sdl3").display(),
        repo("vendor/gfx_core").display()
    )
}

fn cube() -> common::Workspace {
    common::Workspace::with_manifest(
        &manifest("cube"),
        &[("src/main.ebe", &read("vendor/ebegine/examples/cube/main.ebe"))],
    )
}

/// `vendor/ebegine/examples/2d`, with the font it reads beside it as in its own directory.
fn two_d() -> common::Workspace {
    let ws = common::Workspace::with_manifest(
        &manifest("two_d"),
        &[("src/main.ebe", &read("vendor/ebegine/examples/2d/main.ebe"))],
    );
    std::fs::create_dir_all(ws.path("assets")).unwrap();
    std::fs::copy(
        repo("vendor/ebegine/examples/2d/assets/DroidSans.ttf"),
        ws.path("assets/DroidSans.ttf"),
    )
    .unwrap();
    ws
}

/// `vendor/ebegine/examples/ui`, with the font it reads beside it as in its own directory.
fn ui() -> common::Workspace {
    let ws = common::Workspace::with_manifest(
        &manifest("ui"),
        &[("src/main.ebe", &read("vendor/ebegine/examples/ui/main.ebe"))],
    );
    std::fs::create_dir_all(ws.path("assets")).unwrap();
    std::fs::copy(
        repo("vendor/ebegine/examples/ui/assets/DroidSans.ttf"),
        ws.path("assets/DroidSans.ttf"),
    )
    .unwrap();
    ws
}

/// `vendor/ebegine/examples/widgets`, with the font it reads beside it as in its own directory.
fn widgets() -> common::Workspace {
    let ws = common::Workspace::with_manifest(
        &manifest("widgets"),
        &[("src/main.ebe", &read("vendor/ebegine/examples/widgets/main.ebe"))],
    );
    std::fs::create_dir_all(ws.path("assets")).unwrap();
    std::fs::copy(
        repo("vendor/ebegine/examples/widgets/assets/DroidSans.ttf"),
        ws.path("assets/DroidSans.ttf"),
    )
    .unwrap();
    ws
}

fn meshes() -> common::Workspace {
    common::Workspace::with_manifest(
        &manifest("meshes"),
        &[("src/main.ebe", &read("vendor/ebegine/examples/meshes/main.ebe"))],
    )
}

fn lights() -> common::Workspace {
    common::Workspace::with_manifest(
        &manifest("lights"),
        &[("src/main.ebe", &read("vendor/ebegine/examples/lights/main.ebe"))],
    )
}

fn post() -> common::Workspace {
    common::Workspace::with_manifest(
        &manifest("post"),
        &[("src/main.ebe", &read("vendor/ebegine/examples/post/main.ebe"))],
    )
}

/// `vendor/ebegine/examples/model`, with the model it reads beside it as in its own directory.
fn model() -> common::Workspace {
    let ws = common::Workspace::with_manifest(
        &manifest("model"),
        &[("src/main.ebe", &read("vendor/ebegine/examples/model/main.ebe"))],
    );
    std::fs::create_dir_all(ws.path("assets")).unwrap();
    std::fs::copy(
        repo("vendor/ebegine/examples/model/assets/greenman.glb"),
        ws.path("assets/greenman.glb"),
    )
    .unwrap();
    ws
}

/// `vendor/ebegine_imgui/examples/tools`, which also names the packages that put Dear ImGui and Box3D on
/// the engine, and the two libraries themselves.
fn tools() -> common::Workspace {
    let mut manifest = manifest("tools");
    for package in ["ebegine_imgui", "ebegine_box3d", "imgui", "phosphor", "box3d"] {
        manifest.push_str(&format!(
            "{package} = {{ path = '{}' }}\n",
            repo(&format!("vendor/{package}")).display()
        ));
    }
    common::Workspace::with_manifest(
        &manifest,
        &[("src/main.ebe", &read("vendor/ebegine_imgui/examples/tools/main.ebe"))],
    )
}

/// `vendor/ebegine_cloth/examples/cloth`, which also names the cloth package.
fn cloth() -> common::Workspace {
    let mut manifest = manifest("cloth");
    manifest.push_str(&format!(
        "ebegine_cloth = {{ path = '{}' }}\n",
        repo("vendor/ebegine_cloth").display()
    ));
    common::Workspace::with_manifest(
        &manifest,
        &[("src/main.ebe", &read("vendor/ebegine_cloth/examples/cloth/main.ebe"))],
    )
}

/// `vendor/ebegine/examples/torches`, with the font it reads beside it as in its own directory.
fn torches() -> common::Workspace {
    let ws = common::Workspace::with_manifest(
        &manifest("torches"),
        &[("src/main.ebe", &read("vendor/ebegine/examples/torches/main.ebe"))],
    );
    std::fs::create_dir_all(ws.path("assets")).unwrap();
    std::fs::copy(
        repo("vendor/ebegine/examples/torches/assets/DroidSans.ttf"),
        ws.path("assets/DroidSans.ttf"),
    )
    .unwrap();
    ws
}

/// `vendor/ebegine/examples/sled`: its three files, Box3D for the race, and the font of its HUD.
fn sled() -> common::Workspace {
    let mut manifest = manifest("sled");
    manifest.push_str(&format!("box3d = {{ path = '{}' }}\n", repo("vendor/box3d").display()));
    let (main, sim, view) = (
        read("vendor/ebegine/examples/sled/main.ebe"),
        read("vendor/ebegine/examples/sled/sim.ebe"),
        read("vendor/ebegine/examples/sled/view.ebe"),
    );
    let ws = common::Workspace::with_manifest(
        &manifest,
        &[("src/main.ebe", &main), ("src/sim.ebe", &sim), ("src/view.ebe", &view)],
    );
    std::fs::create_dir_all(ws.path("assets")).unwrap();
    std::fs::copy(
        repo("vendor/ebegine/examples/sled/assets/DroidSans.ttf"),
        ws.path("assets/DroidSans.ttf"),
    )
    .unwrap();
    ws
}

/// `vendor/ebegine/examples/showcase`, its two files and the light its hall keeps (which the
/// program holds as bytes), with the packages that put Dear ImGui on the engine.
fn showcase() -> common::Workspace {
    let mut manifest = manifest("showcase");
    for package in ["ebegine_imgui", "imgui"] {
        manifest.push_str(&format!(
            "{package} = {{ path = '{}' }}\n",
            repo(&format!("vendor/{package}")).display()
        ));
    }
    let (main, hall) = (
        read("vendor/ebegine/examples/showcase/main.ebe"),
        read("vendor/ebegine/examples/showcase/hall.ebe"),
    );
    let ws = common::Workspace::with_manifest(
        &manifest,
        &[("src/main.ebe", &main), ("src/hall.ebe", &hall)],
    );
    // included from beside the main file, as in the example's directory
    std::fs::create_dir_all(ws.path("src/assets")).unwrap();
    std::fs::copy(
        repo("vendor/ebegine/examples/showcase/assets/hall.probes"),
        ws.path("src/assets/hall.probes"),
    )
    .unwrap();
    ws
}

/// A program on the GPU layer alone, past its portable profile: see the fixture.
fn high() -> common::Workspace {
    common::Workspace::with_manifest(
        &manifest("high"),
        &[("src/main.ebe", include_str!("fixtures/ebegine_high.ebe"))],
    )
}

fn problems(engine: &Engine) -> Vec<String> {
    engine
        .diagnostics(ebe_engine::View::Disk)
        .iter()
        .flat_map(|(path, found)| {
            found
                .iter()
                .map(move |d| format!("{}: {:?}: {}", path.display(), d.severity, d.message))
        })
        .collect()
}

/// The engine's packages and its examples type-check for this system: `vendor/ebegine/examples/cube`
/// uses the app, the GPU layer and the shader library, `vendor/ebegine/examples/2d` the 2D batch,
/// text, gizmos, assets and input, `vendor/ebegine/examples/ui` the UI and gamepads,
/// `vendor/ebegine/examples/widgets` the retained UI and its layout,
/// `vendor/ebegine/examples/meshes` the renderer of meshes with materials, `vendor/ebegine/examples/lights`
/// its lights and shadows, `vendor/ebegine/examples/post` the post-processing,
/// `vendor/ebegine/examples/model` models, their clips and poses, and particles,
/// `vendor/ebegine_imgui/examples/tools` the packages `ebegine_imgui` and `ebegine_box3d`, and the
/// fixture `ebegine_high.ebe` what the GPU layer has past its portable profile;
/// `vendor/ebegine/examples/showcase` all of the renderer at once, the pictures kept and ImGui;
/// `vendor/ebegine_cloth/examples/cloth` the package `ebegine_cloth`.
#[test]
fn the_engine_and_its_examples_check_cleanly() {
    for example in [
        cube(),
        two_d(),
        ui(),
        widgets(),
        meshes(),
        lights(),
        post(),
        model(),
        tools(),
        torches(),
        sled(),
        high(),
        showcase(),
        cloth(),
    ] {
        let found = problems(&example.engine());
        assert!(found.is_empty(), "{}", found.join("\n"));
    }
}

/// Holds a project of tests for one test of this file at a time: a project's cache is a
/// database that one `Engine` has open, and the test that checks a project runs beside the
/// one that builds it.
fn alone_in(project: &str) -> std::sync::MutexGuard<'static, ()> {
    static ENGINES: std::sync::Mutex<()> = std::sync::Mutex::new(());
    static EXTRAS: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let lock = if project.ends_with("extras") { &EXTRAS } else { &ENGINES };
    lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The project of the engine's tests type-checks, so a change to the engine that breaks
/// what the tests use is seen without building wgpu.
#[test]
fn the_project_of_the_engines_tests_checks_cleanly() {
    let _alone = alone_in("tests/ebegine");
    let found = problems(&Engine::open(&repo("tests/ebegine")).unwrap());
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// So does the project of the tests of `ebegine_imgui`, `ebegine_box3d` and `ebegine_cloth`.
#[test]
fn the_project_of_the_extras_tests_checks_cleanly() {
    let _alone = alone_in("tests/ebegine_extras");
    let found = problems(&Engine::open(&repo("tests/ebegine_extras")).unwrap());
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// No file of the engine has tests of its own: `ebe test` in the package cannot resolve
/// `ebegine::..` (see the top of this file), so they would never run.
#[test]
fn the_engines_tests_are_in_their_own_project() {
    fn test_files(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                test_files(&path, found);
            } else if path.to_string_lossy().ends_with("_test.ebe") {
                found.push(path);
            }
        }
    }
    let mut inside = Vec::new();
    test_files(&repo("vendor/ebegine/src"), &mut inside);
    assert!(inside.is_empty(), "move to tests/ebegine: {inside:?}");
    let mut outside = Vec::new();
    test_files(&repo("tests/ebegine/src"), &mut outside);
    // every package of the engine that has behaviour of its own is tested
    for package in [
        "kit", "gpu", "shader", "app", "input", "audio", "assets", "draw2d", "text", "gizmos",
        "ui", "render", "post", "golden",
    ] {
        assert!(
            outside.iter().any(|path| path.parent().unwrap().ends_with(package)),
            "tests/ebegine has no tests of `{package}`"
        );
    }
}

/// The only package of the engine that names wgpu is `gpu`: the seam a second backend can
/// stand behind. Everything else draws through it, and so do the packages that put Dear
/// ImGui and Box3D on the engine.
#[test]
fn only_the_gpu_package_names_wgpu() {
    fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|e| e == "ebe") {
                found.push(path);
            }
        }
    }
    let root = repo("vendor/ebegine/src");
    let mut files = Vec::new();
    sources(&root, &mut files);
    assert!(files.len() >= 30, "{} files", files.len());
    sources(&repo("vendor/ebegine_imgui/src"), &mut files);
    sources(&repo("vendor/ebegine_box3d/src"), &mut files);
    sources(&repo("vendor/ebegine_cloth/src"), &mut files);
    for path in files {
        if path.parent().unwrap() == root.join("gpu") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for line in text.lines().filter(|line| !line.trim_start().starts_with("//")) {
            assert!(
                !line.contains("wgpu::")
                    && !line.contains("use wgpu")
                    && !line.contains("wgpu_sdl3"),
                "{}: {line}",
                path.display()
            );
        }
    }
}

/// The engine's own tests: the kit, shader composition, the GPU layer and the app drawing
/// into textures without a window, input fed with events, a mixer that sounds into memory,
/// files from directories, paks and memory, and the 2D batch, text and gizmos drawn into
/// textures and read back.
#[test]
#[ignore = "builds wgpu with cargo and SDL from source"]
fn the_engines_tests_pass() {
    let _alone = alone_in("tests/ebegine");
    let root = repo("tests/ebegine");
    let engine = Engine::open(&root).unwrap();
    let result = engine.build_tests(BuildOptions::default());
    let Some(exe) = result.output.clone() else {
        panic!("the engine's tests do not build:\n{}", common::render(&root, &result));
    };
    assert!(result.tests.len() >= 399, "{} tests", result.tests.len());
    let mut collect = Collect::default();
    let run = RunOptions { timeout: Some(Duration::from_secs(120)), ..RunOptions::default() };
    let summary = runner::run(&root, &exe, &result.tests, &run, &mut collect);
    assert!(
        summary.success(),
        "{} of {} tests failed:\n{}",
        summary.failed,
        result.tests.len(),
        collect.failures()
    );
}

/// What the GPU layer does past its portable profile, on a device of the High tier: a
/// compute shader over a storage buffer and over a storage texture, a block of texels drawn
/// to and sampled, one level of a texture alone, draws that read their numbers from a
/// buffer and count from a base vertex, depth tested and read in one pass, a texture of
/// compressed blocks. A device of the Baseline tier (OpenGL) says its tier and no more, and
/// one without BC textures leaves their line out. Then the same program with the device
/// held to the Baseline tier by `EBEGINE_TIER`.
#[test]
#[ignore = "builds wgpu with cargo and SDL from source"]
fn the_gpu_layer_goes_past_its_portable_profile() {
    let ws = high();
    let result = ws.engine().build_with(BuildOptions::default());
    let Some(exe) = result.output.clone() else {
        panic!("the program does not build:\n{}", common::render(&ws.path(""), &result));
    };
    let said = |tier: Option<&str>| -> (Vec<String>, bool) {
        let mut command = std::process::Command::new(&exe);
        if let Some(tier) = tier {
            command.env("EBEGINE_TIER", tier);
        }
        let out = command.output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
        assert!(out.status.success(), "{stdout}{}", String::from_utf8_lossy(&out.stderr));
        (
            stdout.lines().filter(|line| !line.starts_with("caps: ")).map(str::to_string).collect(),
            !stdout.contains("caps: no BC here"),
        )
    };
    let baseline = ["tier baseline", "0 errors", "done"];
    let (lines, bc) = said(None);
    if lines[0] != "tier baseline" {
        let mut expected: Vec<&str> = include_str!("fixtures/ebegine_high.txt")
            .lines()
            .filter(|line| bc || !line.starts_with("compressed:"))
            .collect();
        // Ultra has all of High, and the fixture asks for nothing past it
        if lines[0] == "tier ultra" {
            expected[0] = "tier ultra";
        }
        assert_eq!(lines, expected);
    } else {
        assert_eq!(lines, baseline);
    }
    assert_eq!(said(Some("baseline")).0, baseline);
    // a name that is no tier's leaves the device as it is
    assert_eq!(said(Some("best")).0, lines);
}

/// The tests of `vendor/ebegine_imgui` and `vendor/ebegine_box3d` pass: ImGui's windows,
/// widgets and textures drawn into a texture and read back, the pointer pressing a button,
/// a physics world drawn as gizmos, and a model's skeleton and poses as a ragdoll's.
#[test]
#[ignore = "builds wgpu with cargo and SDL, Dear ImGui and Box3D from source"]
fn the_extras_tests_pass() {
    let _alone = alone_in("tests/ebegine_extras");
    let root = repo("tests/ebegine_extras");
    let engine = Engine::open(&root).unwrap();
    let result = engine.build_tests(BuildOptions::default());
    let Some(exe) = result.output.clone() else {
        panic!("the tests do not build:\n{}", common::render(&root, &result));
    };
    assert!(result.tests.len() >= 29, "{} tests", result.tests.len());
    let mut collect = Collect::default();
    let run = RunOptions { timeout: Some(Duration::from_secs(120)), ..RunOptions::default() };
    let summary = runner::run(&root, &exe, &result.tests, &run, &mut collect);
    assert!(
        summary.success(),
        "{} of {} tests failed:\n{}",
        summary.failed,
        result.tests.len(),
        collect.failures()
    );
}

/// `vendor/ebegine/examples/cube` without a window: the frame is the clear colour in its corner
/// (linear 0.02, 0.03, 0.06 as sRGB) and the cube's checkerboard, lit, in its middle.
#[test]
#[ignore = "builds wgpu with cargo and SDL from source"]
fn the_cube_example_draws_without_a_window() {
    let out = common::run_workspace_with(&cube(), &["--headless", "--still", "--frames", "4"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 3, "{}{}", out.stdout, out.stderr);
    assert_eq!(lines[0], "drawing 800x600, 0 errors");
    let (corner, middle) = lines[1]
        .strip_prefix("corner ")
        .and_then(|rest| rest.split_once(", middle "))
        .expect(lines[1]);
    let rgb = |text: &str| -> Vec<i32> { text.split(' ').map(|n| n.parse().unwrap()).collect() };
    let (corner, middle) = (rgb(corner), rgb(middle));
    assert!(corner.iter().zip([39, 48, 69]).all(|(a, b)| (a - b).abs() <= 2), "{}", lines[1]);
    // a square of the checkerboard: orange or near white, never darker than its ambient share
    assert!(
        middle[0] > 100 && middle[0] >= middle[1] && middle[1] + 8 >= middle[2],
        "{}",
        lines[1]
    );
    assert_eq!(lines[2], "done");
}

/// `vendor/ebegine/examples/cube` in a window. A window that is covered or on another desktop gets
/// no frames from the system; the app then draws to its own texture, so the example says the
/// same either way.
#[test]
#[ignore = "builds wgpu with cargo and SDL from source, and opens a window"]
fn the_cube_example_opens_a_window() {
    let out = common::run_workspace_with(&cube(), &["--frames", "10"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{}{}", out.stdout, out.stderr);
    assert!(
        lines[0].starts_with("drawing ") && lines[0].ends_with(", 0 errors"),
        "{}{}",
        out.stdout,
        out.stderr
    );
    assert_eq!(lines[1], "done");
}

/// `vendor/ebegine/examples/2d` without a window: the sky in a corner, the ball the gizmos draw in
/// the middle of the world (hidden things behind it, the depth buffer at work), a plain
/// rectangle of the 2D batch in its own colour, and the title's glyphs where it was written.
#[test]
#[ignore = "builds wgpu with cargo and SDL from source"]
fn the_2d_example_draws_without_a_window() {
    let out = common::run_workspace_with(&two_d(), &["--headless", "--still", "--frames", "4"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 4, "{}{}", out.stdout, out.stderr);
    assert_eq!(lines[0], "drawing 800x600, 0 errors");
    let colors: Vec<Vec<i32>> = lines[1]
        .split(", ")
        .map(|part| part.split(' ').skip(1).map(|n| n.parse().unwrap()).collect())
        .collect();
    let near =
        |color: &[i32], want: [i32; 3]| color.iter().zip(want).all(|(a, b)| (a - b).abs() <= 2);
    assert!(
        near(&colors[0], [39, 48, 69])
            && near(&colors[1], [90, 160, 220])
            && near(&colors[2], [200, 80, 40]),
        "{}",
        lines[1]
    );
    assert_eq!(lines[2], "the title has ink: true");
    assert_eq!(lines[3], "done");
}

/// `vendor/ebegine/examples/2d` in a window, whatever its size in pixels.
#[test]
#[ignore = "builds wgpu with cargo and SDL from source, and opens a window"]
fn the_2d_example_opens_a_window() {
    let out = common::run_workspace_with(&two_d(), &["--frames", "10"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{}{}", out.stdout, out.stderr);
    assert!(
        lines[0].starts_with("drawing ") && lines[0].ends_with(", 0 errors"),
        "{}{}",
        out.stdout,
        out.stderr
    );
    assert_eq!(lines[1], "done");
}

/// `vendor/ebegine/examples/ui` without a window, pressing its own keys: Enter on the first button
/// takes a hit, Down and Enter on the second heals, which shows a number and a banner. The
/// picture has the sky, the panel, a button at rest and the one the focus is on in the
/// colours they were given, and the title's glyphs.
#[test]
#[ignore = "builds wgpu with cargo and SDL from source"]
fn the_ui_example_is_steered_by_keys_without_a_window() {
    let out = common::run_workspace_with(&ui(), &["--headless", "--script", "--frames", "13"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 5, "{}{}", out.stdout, out.stderr);
    assert_eq!(lines[0], "drawing 800x600, 0 errors");
    assert_eq!(lines[1], "health 100, 1 hits, 2 popups, banner true, focus 1");
    let colors: Vec<Vec<i32>> = lines[2]
        .split(", ")
        .map(|part| part.split(' ').skip(1).map(|n| n.parse().unwrap()).collect())
        .collect();
    let near =
        |color: &[i32], want: [i32; 3]| color.iter().zip(want).all(|(a, b)| (a - b).abs() <= 2);
    assert!(
        near(&colors[0], [39, 48, 69])
            && near(&colors[1], [28, 30, 44])
            && near(&colors[2], [52, 56, 84])
            && near(&colors[3], [220, 170, 70]),
        "{}",
        lines[2]
    );
    assert_eq!(lines[3], "the title has ink: true");
    assert_eq!(lines[4], "done");
}

/// `vendor/ebegine/examples/widgets` without a window, working itself on each tab: an item dragged
/// to the eighth slot shows its tooltip, a name typed and the music slider dragged down, the
/// second quest chosen, and Escape opening the dialog that asks to quit.
#[test]
#[ignore = "builds wgpu with cargo and SDL from source"]
fn the_widgets_example_works_itself_without_a_window() {
    let ws = widgets();
    let runs = [
        (
            vec!["--headless", "--script", "--tab", "0", "--frames", "41"],
            "tab 0, first item in slot 7, tooltip Iron sword, music 80, name , quest none, dialog false",
        ),
        (
            vec!["--headless", "--script", "--tab", "1", "--frames", "41"],
            "tab 1, first item in slot 0, tooltip none, music 30, name Mira of the ford, quest none, dialog false",
        ),
        (
            vec!["--headless", "--script", "--tab", "2", "--frames", "41"],
            "tab 2, first item in slot 0, tooltip none, music 80, name , quest 1, dialog false",
        ),
        (
            vec!["--headless", "--dialog", "--frames", "41"],
            "tab 0, first item in slot 0, tooltip none, music 80, name , quest none, dialog true",
        ),
    ];
    for (args, want) in runs {
        let out = common::run_workspace_with(&ws, &args, "");
        assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
        let lines: Vec<&str> = out.stdout.lines().collect();
        assert_eq!(
            lines,
            ["drawing 800x600, 0 errors", want],
            "{args:?}: {}{}",
            out.stdout,
            out.stderr
        );
    }
}

/// `vendor/ebegine/examples/meshes` without a window, with its clock stopped: 24 crates from one
/// mesh, a sheet, the trees and the sparks are five draws into a multisampled target, and
/// the picture has the sky, a tree's leaves and the sheet in their colours.
#[test]
#[ignore = "builds wgpu with cargo and SDL from source"]
fn the_meshes_example_draws_without_a_window() {
    let out =
        common::run_workspace_with(&meshes(), &["--headless", "--still", "--frames", "4"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 4, "{}{}", out.stdout, out.stderr);
    assert_eq!(lines[0], "drawing 800x600, 0 errors");
    assert_eq!(lines[1], "28 meshes in 5 draws, 0 left out");
    let colors: Vec<Vec<i32>> = lines[2]
        .split(", ")
        .map(|part| part.split(' ').skip(1).map(|n| n.parse().unwrap()).collect())
        .collect();
    let near =
        |color: &[i32], want: [i32; 3]| color.iter().zip(want).all(|(a, b)| (a - b).abs() <= 3);
    assert!(
        near(&colors[0], [39, 48, 69])
            && near(&colors[1], [40, 153, 60])
            && near(&colors[2], [115, 167, 227]),
        "{}",
        lines[2]
    );
    assert_eq!(lines[3], "done");
}

/// `vendor/ebegine/examples/meshes` in a window, whatever its size in pixels: the same draws.
#[test]
#[ignore = "builds wgpu with cargo and SDL from source, and opens a window"]
fn the_meshes_example_opens_a_window() {
    let out = common::run_workspace_with(&meshes(), &["--still", "--frames", "5"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 3, "{}{}", out.stdout, out.stderr);
    assert!(
        lines[0].starts_with("drawing ") && lines[0].ends_with(", 0 errors"),
        "{}{}",
        out.stdout,
        out.stderr
    );
    assert_eq!(lines[1], "28 meshes in 5 draws, 0 left out");
    assert_eq!(lines[2], "done");
}

/// The colours a line such as `sky 1 2 3, ground 4 5 6` names.
fn colors_of(line: &str) -> Vec<Vec<i32>> {
    line.split(", ")
        .map(|part| part.split(' ').skip(1).map(|n| n.parse().unwrap()).collect())
        .collect()
}

/// `vendor/ebegine/examples/lights` without a window, with its clock stopped. By day the sun's
/// shadows are drawn in three slices and each lamp's to six sides; the picture has the sky
/// at the top, the ground lit in front, and a pillar's shadow dark and blue from the sky.
/// By night there is no sun: twelve shadow maps, a dark sky, and the ground in front in a
/// lamp's warm light.
#[test]
#[ignore = "builds wgpu with cargo and SDL from source"]
fn the_lights_example_draws_without_a_window() {
    let out =
        common::run_workspace_with(&lights(), &["--headless", "--still", "--frames", "4"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 4, "{}{}", out.stdout, out.stderr);
    assert_eq!(lines[0], "drawing 800x600, 0 errors");
    assert_eq!(lines[1], "41 draws from 14 views, 15 shadow maps");
    let colors = colors_of(lines[2]);
    let near =
        |color: &[i32], want: [i32; 3]| color.iter().zip(want).all(|(a, b)| (a - b).abs() <= 4);
    assert!(
        near(&colors[0], [183, 204, 225])
            && near(&colors[1], [118, 124, 114])
            && near(&colors[2], [18, 34, 53]),
        "{}",
        lines[2]
    );
    assert_eq!(lines[3], "done");

    let out = common::run_workspace_with(
        &lights(),
        &["--headless", "--still", "--night", "--frames", "4"],
        "",
    );
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 4, "{}{}", out.stdout, out.stderr);
    assert_eq!(lines[0], "drawing 800x600, 0 errors");
    assert_eq!(lines[1], "31 draws from 11 views, 12 shadow maps");
    let colors = colors_of(lines[2]);
    assert!(near(&colors[0], [11, 14, 20]) && near(&colors[1], [39, 27, 17]), "{}", lines[2]);
}

/// `vendor/ebegine/examples/lights` in a window, whatever its size in pixels: the same draws.
#[test]
#[ignore = "builds wgpu with cargo and SDL from source, and opens a window"]
fn the_lights_example_opens_a_window() {
    let out = common::run_workspace_with(&lights(), &["--still", "--frames", "5"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 3, "{}{}", out.stdout, out.stderr);
    assert!(
        lines[0].starts_with("drawing ") && lines[0].ends_with(", 0 errors"),
        "{}{}",
        out.stdout,
        out.stderr
    );
    assert_eq!(lines[1], "41 draws from 14 views, 15 shadow maps");
    assert_eq!(lines[2], "done");
}

/// `vendor/ebegine/examples/post` without a window, with its clock stopped. The scene is drawn as
/// light into half floats and made the picture in eleven passes: the glow's prefilter, four
/// halvings, four blurs mixed back up, and the picture itself. The warm lamp, twelve times
/// brighter than white, is nearly white with a warm glow in the dark beside it; without
/// the look (two passes) it is clamped to white and the dark beside it is dark. In big
/// pixels the scene is a third of the window each way, and with FXAA there is one pass
/// more.
#[test]
#[ignore = "builds wgpu with cargo and SDL from source"]
fn the_post_example_draws_without_a_window() {
    let run = |args: &[&str]| -> Vec<String> {
        let mut all = vec!["--headless", "--still", "--frames", "4"];
        all.extend_from_slice(args);
        let out = common::run_workspace_with(&post(), &all, "");
        assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
        let lines: Vec<String> = out.stdout.lines().map(str::to_string).collect();
        assert_eq!(lines.len(), 4, "{}{}", out.stdout, out.stderr);
        assert_eq!(lines[0], "drawing 800x600, 0 errors");
        assert_eq!(lines[3], "done");
        lines
    };
    let near =
        |color: &[i32], want: [i32; 3]| color.iter().zip(want).all(|(a, b)| (a - b).abs() <= 8);

    let lines = run(&[]);
    assert_eq!(lines[1], "a scene of 800x600 in 11 passes");
    let colors = colors_of(&lines[2]);
    assert!(
        near(&colors[0], [249, 232, 207])
            && near(&colors[1], [119, 104, 105])
            && near(&colors[2], [13, 16, 24]),
        "{}",
        lines[2]
    );

    let lines = run(&["--plain"]);
    assert_eq!(lines[1], "a scene of 800x600 in 2 passes");
    let colors = colors_of(&lines[2]);
    assert!(near(&colors[0], [255, 255, 255]) && near(&colors[1], [43, 52, 68]), "{}", lines[2]);

    let lines = run(&["--pixels", "3"]);
    assert_eq!(lines[1], "a scene of 266x200 in 11 passes");
    let colors = colors_of(&lines[2]);
    assert!(near(&colors[0], [248, 232, 206]) && near(&colors[1], [119, 105, 106]), "{}", lines[2]);

    let lines = run(&["--fxaa"]);
    assert_eq!(lines[1], "a scene of 800x600 in 12 passes");
    let colors = colors_of(&lines[2]);
    assert!(near(&colors[0], [249, 233, 206]) && near(&colors[1], [118, 104, 104]), "{}", lines[2]);
}

/// `vendor/ebegine/examples/post` in a window, whatever its size in pixels: the same passes, into
/// the window's own format.
#[test]
#[ignore = "builds wgpu with cargo and SDL from source, and opens a window"]
fn the_post_example_opens_a_window() {
    let out = common::run_workspace_with(&post(), &["--still", "--frames", "5"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 3, "{}{}", out.stdout, out.stderr);
    assert!(
        lines[0].starts_with("drawing ") && lines[0].ends_with(", 0 errors"),
        "{}{}",
        out.stdout,
        out.stderr
    );
    assert!(
        lines[1].starts_with("a scene of ") && lines[1].ends_with(" in 11 passes"),
        "{}{}",
        out.stdout,
        out.stderr
    );
    assert_eq!(lines[2], "done");
}

/// The line of `vendor/ebegine/examples/model` that counts what it drew. The two characters'
/// meshes are a call each mesh where the GPU keeps every skin's bones in one buffer (the
/// High tier), and a call each character otherwise. Sparks are thrown along sines and
/// cosines of the C library, which differ in the last bit from system to system, so one may
/// land on the other side of the edge of the view.
fn assert_model_stats(line: &str) {
    let stats: Vec<&str> = line.split(", ").collect();
    assert!(
        stats.len() == 4
            && (stats[0] == "27 draws" || stats[0] == "31 draws")
            && stats[1] == "2 skins"
            && stats[3] == "1513 dots",
        "{line}"
    );
    let sparks: i32 = stats[2]
        .strip_suffix(" sparks")
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("{line}"));
    assert!((67..=69).contains(&sparks), "{line}");
}

/// `vendor/ebegine/examples/model` without a window, with its clock stopped: a glTF model read from
/// a file beside the program, drawn bent by two poses (a clip's, and one changed by hand)
/// and once in brass as it was modelled, with sparks, smoke and snow as particles. The
/// picture has the walker's green body in the middle, the brass statue on the left and the
/// ball over the waving figure in its own colour. A small picture of the scene read back
/// without waiting says how bright it is, and where the GPU times passes it says so.
#[test]
#[ignore = "builds wgpu with cargo and SDL from source"]
fn the_model_example_draws_without_a_window() {
    let out =
        common::run_workspace_with(&model(), &["--headless", "--still", "--frames", "12"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert!(lines.len() == 7 || lines.len() == 8, "{}{}", out.stdout, out.stderr);
    assert_eq!(lines[0], "a model of 1 meshes, 12 bones and 4 clips");
    assert_eq!(lines[1], "drawing 800x600, 0 errors");
    assert_model_stats(lines[2]);
    let colors = colors_of(lines[3]);
    let near =
        |color: &[i32], want: [i32; 3]| color.iter().zip(want).all(|(a, b)| (a - b).abs() <= 8);
    assert!(
        near(&colors[0], [78, 111, 40])
            && near(&colors[1], [113, 93, 49])
            && near(&colors[2], [255, 137, 108]),
        "{}",
        lines[3]
    );
    let bright: i32 = lines
        .iter()
        .find_map(|line| {
            line.strip_prefix("the picture is ")?.strip_suffix("% bright")?.parse().ok()
        })
        .expect("no brightness");
    assert!((45..=55).contains(&bright), "{}", out.stdout);
    // a line more where the GPU has timestamp queries
    assert_eq!(lines.len() == 8, lines.contains(&"the GPU timed its passes"), "{}", out.stdout);
    assert_eq!(lines[lines.len() - 2], "the GPU has answered");
    assert_eq!(lines[lines.len() - 1], "done");
}

/// `vendor/ebegine/examples/model` in a window, whatever its size in pixels: the same model and
/// the same skins.
#[test]
#[ignore = "builds wgpu with cargo and SDL from source, and opens a window"]
fn the_model_example_opens_a_window() {
    let out = common::run_workspace_with(&model(), &["--still", "--frames", "12"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert!(lines.len() == 6 || lines.len() == 7, "{}{}", out.stdout, out.stderr);
    assert_eq!(lines[0], "a model of 1 meshes, 12 bones and 4 clips");
    assert!(
        lines[1].starts_with("drawing ") && lines[1].ends_with(", 0 errors"),
        "{}{}",
        out.stdout,
        out.stderr
    );
    assert_model_stats(lines[2]);
    assert_eq!(lines[lines.len() - 2], "the GPU has answered");
    assert_eq!(lines[lines.len() - 1], "done");
}

/// `vendor/ebegine_imgui/examples/tools` without a window, a frame a sixtieth of a second: a floor, fifteen
/// crates and three balls stepped by Box3D and drawn as gizmos, the balls' names written
/// with ImGui's font, and over them a panel of ImGui that shows a texture of the game's
/// beside its own font. The picture has the sky in a corner and the dark style's title bar
/// and body where the panel is.
#[test]
#[ignore = "builds wgpu with cargo and SDL, Dear ImGui and Box3D from source"]
fn the_tools_example_draws_without_a_window() {
    let out =
        common::run_workspace_with(&tools(), &["--headless", "--still", "--frames", "90"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 5, "{}{}", out.stdout, out.stderr);
    assert_eq!(lines[0], "drawing 800x600, 0 errors");
    assert_eq!(lines[1], "19 bodies as 4484 vertices, 3 names, 2 textures");
    let colors = colors_of(lines[2]);
    let near =
        |color: &[i32], want: [i32; 3]| color.iter().zip(want).all(|(a, b)| (a - b).abs() <= 3);
    assert!(
        near(&colors[0], [39, 48, 69])
            && near(&colors[1], [41, 74, 122])
            && near(&colors[2], [38, 38, 38]),
        "{}",
        lines[2]
    );
    assert!(
        lines[3].ends_with(" draws of the tools, 0 errors") && !lines[3].starts_with("0 "),
        "{}",
        lines[3]
    );
    assert_eq!(lines[4], "done");
}

/// `vendor/ebegine_imgui/examples/tools` docked: the panel left and a list of the balls below, the world
/// drawn in the room they leave, and their arrangement written to a file on quitting. A
/// second run reads that file and arranges them the same way without laying them out.
#[test]
#[ignore = "builds wgpu with cargo and SDL, Dear ImGui and Box3D from source"]
fn the_tools_example_docks_its_windows_round_the_world() {
    let ws = tools();
    let layout = ws.path("tools.ini");
    let args = [
        "--headless",
        "--still",
        "--frames",
        "90",
        "--docked",
        "--layout",
        layout.to_str().unwrap(),
    ];
    let out = common::run_workspace_with(&ws, &args, "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 6, "{}{}", out.stdout, out.stderr);
    assert_eq!(lines[0], "drawing 800x600, 0 errors");
    let colors = colors_of(lines[2]);
    let near =
        |color: &[i32], want: [i32; 3]| color.iter().zip(want).all(|(a, b)| (a - b).abs() <= 3);
    // the sky over the world, the docked panel's tab and its body
    assert!(
        near(&colors[0], [39, 48, 69])
            && near(&colors[1], [35, 67, 108])
            && near(&colors[2], [38, 38, 38]),
        "{}",
        lines[2]
    );
    assert_eq!(lines[3], "the world in 511x448 at 289, 0");
    let ini = std::fs::read_to_string(&layout).unwrap();
    assert!(ini.contains("[Docking][Data]") && ini.contains("CentralNode=1"), "{ini}");
    // the arrangement read back, the left pane made wider in the file
    std::fs::write(
        &layout,
        ini.replace("SizeRef=287,600", "SizeRef=400,600")
            .replace("SizeRef=511,600", "SizeRef=398,600"),
    )
    .unwrap();
    let again = common::run_workspace_with(&ws, &args, "");
    assert_eq!(again.code, 0, "{}{}", again.stdout, again.stderr);
    assert_eq!(
        again.stdout.lines().nth(3),
        Some("the world in 398x448 at 402, 0"),
        "{}",
        again.stdout
    );
}

/// `vendor/ebegine_imgui/examples/tools` in a window, whatever its size in pixels: ImGui reads the
/// window's events through its SDL backend there, and draws at the screen's density.
#[test]
#[ignore = "builds wgpu with cargo and SDL, Dear ImGui and Box3D from source, and opens a window"]
fn the_tools_example_opens_a_window() {
    let out = common::run_workspace_with(&tools(), &["--still", "--frames", "40"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 4, "{}{}", out.stdout, out.stderr);
    assert!(
        lines[0].starts_with("drawing ") && lines[0].ends_with(", 0 errors"),
        "{}{}",
        out.stdout,
        out.stderr
    );
    assert_eq!(lines[1], "19 bodies as 4484 vertices, 3 names, 2 textures");
    assert!(
        lines[2].ends_with(" draws of the tools, 0 errors") && !lines[2].starts_with("0 "),
        "{}",
        lines[2]
    );
    assert_eq!(lines[3], "done");
}

/// `vendor/ebegine/examples/showcase` without a window or its panel, time standing still, at a
/// quarter of its size: the hall under the sun, three lamps and two spots, all with shadows
/// (three slices, eighteen sides, and on the High tier the spots' two), drawn as light with
/// four samples a texel and made a picture with a glow and AgX. The High tier sorts its
/// lights into clusters, so it lights the hall with twenty-four small lights more, and
/// draws the lamps' and spots' shadows into one atlas in one pass where the Baseline tier
/// has a pass a side. The frame is the picture kept in the example's `golden` directory
/// for the device's tier, near enough for another GPU's rounding; then the same with the
/// device held to the Baseline tier, against that tier's picture; and where the device is
/// of the High tier, with one sample a texel, which that tier draws after a prepass (a
/// pass more, and the solid things drawn twice), against the picture kept of that; and
/// with the frames joined over time and sharpened (two passes more), which is what that
/// tier does when it is not told, after enough frames for every edge to have been joined
/// from all eight places in its texels.
/// On the High tier the shadows' edges widen with the distance to what casts them, and
/// after a prepass more is found by looking through what the view saw before its colours
/// are drawn: the small shadows of what lies on other things, in a copy of its depth
/// (`scene seen`, a pass of compute work), how much of the light from all around
/// reaches each corner (`scene ao`, `scene ao settle`), what the polished floor and
/// the balls mirror of the frame before (`scene ssr`, `scene ssr settle`), and the light
/// that what was lit in it throws onto what is beside it (`scene gi`,
/// `scene gi settle`), and the emblem on the floor and the soot on the far end wall are
/// laid on what it saw (`scene decals`). Eight passes more; without a prepass the two are
/// drawn as flat pictures, two draws more. And with or without a prepass the hall's mist is
/// found after the shadow maps, in two passes of compute work (`scene mist`,
/// `scene mist gather`). A panel under the beams glows there, one light and one draw more,
/// and the first spot shines through the bars of a window.
/// `UPDATE_GOLDEN=1` keeps what is drawn instead, to be looked at before it is committed.
#[test]
#[ignore = "builds wgpu with cargo and SDL and Dear ImGui from source"]
fn the_showcase_draws_the_pictures_kept_for_each_tier() {
    let golden = repo("vendor/ebegine/examples/showcase/golden");
    let ws = showcase();
    let mut high = false;
    for (held, way) in [(None, "4"), (Some("baseline"), "4"), (None, "1"), (None, "taa")] {
        if way != "4" && !high {
            break;
        }
        let mut args = vec![
            "--headless",
            "--still",
            "--no-panel",
            "--size",
            "480x270",
            "--golden",
            golden.to_str().unwrap(),
        ];
        if way == "taa" {
            args.extend(["--frames", "14", "--taa"]);
        } else {
            args.extend(["--frames", "6", "--samples", way]);
        }
        if let Some(tier) = held {
            args.extend(["--tier", tier]);
        }
        let out = common::run_workspace_with(&ws, &args, "");
        assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
        let lines: Vec<&str> = out.stdout.lines().collect();
        assert_eq!(lines.len(), 7, "{}{}", out.stdout, out.stderr);
        assert_eq!(lines[0], "drawing 480x270, 0 errors");
        let (tier, drawn) =
            lines[1].strip_prefix("tier ").and_then(|rest| rest.split_once(": ")).expect(lines[1]);
        assert!(held.is_none() || held == Some(tier), "{}", lines[1]);
        high = high || tier != "baseline";
        let want = match (way, tier) {
            ("4", "baseline") => "156 draws from 22 views in 33 passes, 21 shadow maps",
            ("4", _) => "184 draws from 24 views in 18 passes, 23 shadow maps",
            ("1", _) => "204 draws from 24 views in 27 passes, 23 shadow maps",
            _ => "204 draws from 24 views in 29 passes, 23 shadow maps",
        };
        assert_eq!(drawn, want);
        // a loop over the lights takes the lamps and the spots, and gives a spot no shadow
        let lit = if tier == "baseline" {
            "5 lights, 2 without their shadows, 0 left out of full clusters"
        } else {
            "30 lights, 0 without their shadows, 0 left out of full clusters"
        };
        assert_eq!(lines[2], lit);
        let lines = &lines[1..];
        let colors = colors_of(lines[2]);
        // the red wall, the blue wall (through mist the lamps warm, on the High tier),
        // and the floor in the light
        assert!(
            colors[0][0] > colors[0][2] + 20
                && colors[1][2] > colors[1][1] + 10
                && colors[2].iter().all(|&c| c > 100),
            "{}",
            lines[2]
        );
        // Ultra draws what High draws, and keeps its pictures under High's name
        let named = if tier == "ultra" { "high" } else { tier };
        let kept = match way {
            "4" => format!("hall_{named}"),
            "1" => format!("hall_{named}_prepass"),
            _ => format!("hall_{named}_taa"),
        };
        assert_eq!(
            lines[3],
            format!("the picture is the one kept as {kept}"),
            "{}{}",
            out.stdout,
            out.stderr
        );
        assert_eq!(lines[4], "0 errors at the end");
        assert_eq!(lines[5], "done");
    }
}

/// `vendor/ebegine/examples/showcase` without a window, with its panel: Dear ImGui over the
/// picture, and the passes of the frame timed on the GPU by the frame graph, each under
/// its name, where the GPU has timestamp queries. A device of the High tier joins the
/// frames over time: a prepass before the scene, the pass that joins after it, and the
/// one that sharpens after the picture is made; and it draws the shadow maps of its lamps
/// and spots into one atlas, in one pass. Between the prepass and the scene it copies the
/// view's depth into floats, finds the corners the light from all around is kept out of,
/// what is mirrored of the frame before, and what light it throws back.
#[test]
#[ignore = "builds wgpu with cargo and SDL and Dear ImGui from source"]
fn the_showcase_shows_its_panel_and_times_its_passes() {
    let out = common::run_workspace_with(
        &showcase(),
        &["--headless", "--still", "--frames", "20", "--timings"],
        "",
    );
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    // the times themselves differ from run to run
    let lines: Vec<&str> = out.stdout.lines().filter(|line| !line.starts_with("  ")).collect();
    assert_eq!(lines.len(), 7, "{}{}", out.stdout, out.stderr);
    assert_eq!(lines[0], "drawing 960x540, 0 errors");
    let joined = !lines[1].starts_with("tier baseline");
    let passes = if joined { 29 } else { 33 };
    assert!(
        lines[1].ends_with(if joined {
            ": 204 draws from 24 views in 29 passes, 23 shadow maps"
        } else {
            ": 156 draws from 22 views in 33 passes, 21 shadow maps"
        }),
        "{}",
        lines[1]
    );
    assert!(
        lines[2].starts_with(if joined { "30 lights, 0 without" } else { "5 lights, 2 without" }),
        "{}",
        lines[2]
    );
    let lines = &lines[1..];
    let timed: usize = lines[3].strip_suffix(" passes timed").expect(lines[3]).parse().unwrap();
    assert!(timed == 0 || timed == passes, "{}", lines[3]);
    let times: Vec<&str> = out.stdout.lines().filter(|line| line.starts_with("  ")).collect();
    assert_eq!(times.len(), timed, "{}", out.stdout);
    if timed > 0 {
        // the shadow maps first, then the scene: the sun's slices a pass each, and the
        // lamps' sides a pass each or all in the atlas's one, which the mist is found after
        assert!(
            times[0].starts_with("  sun shadows 0: ") && times[0].ends_with(" ms"),
            "{}",
            times[0]
        );
        if joined {
            assert!(
                times[2].starts_with("  sun shadows 2: ")
                    && times[3].starts_with("  shadow atlas: "),
                "{}",
                out.stdout
            );
            assert!(
                times[4].starts_with("  scene mist: ")
                    && times[5].starts_with("  scene mist gather: "),
                "{}",
                out.stdout
            );
            assert!(
                times[6].starts_with("  scene prepass: ") && times[7].starts_with("  scene seen: "),
                "{}",
                out.stdout
            );
            assert!(times[8].starts_with("  scene decals: "), "{}", out.stdout);
            assert!(
                times[9].starts_with("  scene ao: ")
                    && times[10].starts_with("  scene ao settle: "),
                "{}",
                out.stdout
            );
            assert!(
                times[11].starts_with("  scene ssr: ")
                    && times[12].starts_with("  scene ssr settle: "),
                "{}",
                out.stdout
            );
            assert!(
                times[13].starts_with("  scene gi: ")
                    && times[14].starts_with("  scene gi settle: "),
                "{}",
                out.stdout
            );
            assert!(
                times[15].starts_with("  scene: ") && times[16].starts_with("  taa: "),
                "{}",
                out.stdout
            );
            assert!(
                times[26].starts_with("  post: ")
                    && times[27].starts_with("  sharpen: ")
                    && times[28].starts_with("  panel: "),
                "{}",
                out.stdout
            );
        } else {
            assert!(
                times[3].starts_with("  point shadows 0: ")
                    && times[20].starts_with("  point shadows 17: "),
                "{}",
                out.stdout
            );
            assert!(times[21].starts_with("  scene: "), "{}", times[21]);
            assert!(
                times[31].starts_with("  post: ") && times[32].starts_with("  panel: "),
                "{}",
                out.stdout
            );
        }
    }
    assert_eq!(lines[4], "0 errors at the end");
    assert_eq!(lines[5], "done");
}

/// `vendor/ebegine/examples/showcase` with an exposure that follows the light (`--follow`): a
/// pass more a frame (`meter`) draws how bright the scene is into a small picture, which
/// comes back from the GPU some frames later, and the hall, brighter than middle grey,
/// is taken down.
#[test]
#[ignore = "builds wgpu with cargo and SDL and Dear ImGui from source"]
fn the_showcase_follows_the_light() {
    let out = common::run_workspace_with(
        &showcase(),
        &["--headless", "--still", "--no-panel", "--size", "480x270", "--frames", "24", "--follow"],
        "",
    );
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 7, "{}{}", out.stdout, out.stderr);
    let passes = if lines[1].starts_with("tier baseline") {
        " in 34 passes, 21 shadow maps"
    } else {
        " in 30 passes, 23 shadow maps"
    };
    assert!(lines[1].ends_with(passes), "{}", lines[1]);
    let times: f32 = lines[4]
        .strip_prefix("the exposure followed the light to ")
        .and_then(|rest| rest.strip_suffix(" times"))
        .expect(lines[4])
        .parse()
        .unwrap();
    assert!(times > 0.2 && times < 0.8, "{}", lines[4]);
    // darker than it is drawn without: the floor in the light
    let floor = colors_of(lines[3])[2].clone();
    assert!(floor.iter().all(|&c| c > 90 && c < 190), "{}", lines[3]);
    assert_eq!(lines[5], "0 errors at the end");
    assert_eq!(lines[6], "done");
}

/// `vendor/ebegine/examples/showcase` through a lens (`--focus`) and a shutter (`--smear`): sharp
/// where the camera looks, before and behind it blurred, in four passes more a frame on
/// the High tier (`focus circles`, `focus gather`, `focus smooth`, `focus`), and what moves
/// smeared, in three more (`motion tiles`, `motion tiles around`, `motion blur`), which
/// leave a hall that stands still as it is. A device of the Baseline tier has no prepass
/// to go by and draws the hall as it does without.
#[test]
#[ignore = "builds wgpu with cargo and SDL and Dear ImGui from source"]
fn the_showcase_blurs_what_it_does_not_look_at_and_what_moves() {
    let out = common::run_workspace_with(
        &showcase(),
        &["--headless", "--still", "--no-panel", "--frames", "20", "--focus", "--smear"],
        "",
    );
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 6, "{}{}", out.stdout, out.stderr);
    let passes = if lines[1].starts_with("tier baseline") {
        " in 33 passes, 21 shadow maps"
    } else {
        " in 36 passes, 23 shadow maps"
    };
    assert!(lines[1].ends_with(passes), "{}", lines[1]);
    let colors = colors_of(lines[3]);
    // the walls and the floor keep their colours, blurred
    assert!(
        colors[0][0] > colors[0][2] + 20
            && colors[1][2] > colors[1][1] + 10
            && colors[2].iter().all(|&c| c > 100),
        "{}",
        lines[3]
    );
    assert_eq!(lines[4], "0 errors at the end");
    assert_eq!(lines[5], "done");
}

/// `vendor/ebegine/examples/showcase` with its picture made into a target of its own and its edges
/// smoothed by their shapes onto the screen (`--smaa`): three more passes on every tier,
/// and the colours as they were.
#[test]
#[ignore = "builds wgpu with cargo and SDL and Dear ImGui from source"]
fn the_showcase_smooths_its_edges_by_their_shapes() {
    let out = common::run_workspace_with(
        &showcase(),
        &["--headless", "--still", "--no-panel", "--frames", "20", "--smaa"],
        "",
    );
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 6, "{}{}", out.stdout, out.stderr);
    assert_eq!(lines[0], "drawing 960x540, 0 errors");
    let high = !lines[1].starts_with("tier baseline");
    let passes =
        if high { " in 32 passes, 23 shadow maps" } else { " in 36 passes, 21 shadow maps" };
    assert!(lines[1].ends_with(passes), "{}", lines[1]);
    let colors = colors_of(lines[3]);
    assert!(
        colors[0][0] > colors[0][2] + 20
            && colors[1][2] > colors[1][1] + 10
            && colors[2].iter().all(|&c| c > 100),
        "{}",
        lines[3]
    );
    assert_eq!(lines[4], "0 errors at the end");
    assert_eq!(lines[5], "done");
}

/// `vendor/ebegine/examples/showcase` with the glints its lens throws back of its brightest
/// lights (`--flare`): four more passes of pictures on every tier, and none of them wrong.
#[test]
#[ignore = "builds wgpu with cargo and SDL and Dear ImGui from source"]
fn the_showcase_throws_glints_off_its_lens() {
    let out = common::run_workspace_with(
        &showcase(),
        &["--headless", "--still", "--no-panel", "--frames", "20", "--flare"],
        "",
    );
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 6, "{}{}", out.stdout, out.stderr);
    assert_eq!(lines[0], "drawing 960x540, 0 errors");
    let high = !lines[1].starts_with("tier baseline");
    let passes =
        if high { " in 33 passes, 23 shadow maps" } else { " in 37 passes, 21 shadow maps" };
    assert!(lines[1].ends_with(passes), "{}", lines[1]);
    let colors = colors_of(lines[3]);
    assert!(colors[0][0] > colors[0][2] + 20 && colors[2].iter().all(|&c| c > 100), "{}", lines[3]);
    assert_eq!(lines[4], "0 errors at the end");
    assert_eq!(lines[5], "done");
}

/// `vendor/ebegine/examples/showcase` with its picture looked up in a colourist's table
/// (`--look`): light towards orange, so the pale floor comes out warmer than it is drawn.
/// The High tier looks it up in a 3D texture and the Baseline tier in slices side by side,
/// in no more passes than without it.
#[test]
#[ignore = "builds wgpu with cargo and SDL and Dear ImGui from source"]
fn the_showcase_grades_its_picture_by_a_table() {
    let out = common::run_workspace_with(
        &showcase(),
        &["--headless", "--still", "--no-panel", "--frames", "20", "--look"],
        "",
    );
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 6, "{}{}", out.stdout, out.stderr);
    assert_eq!(lines[0], "drawing 960x540, 0 errors");
    let high = !lines[1].starts_with("tier baseline");
    let passes =
        if high { " in 29 passes, 23 shadow maps" } else { " in 33 passes, 21 shadow maps" };
    assert!(lines[1].ends_with(passes), "{}", lines[1]);
    let colors = colors_of(lines[3]);
    // the floor, drawn about 200 194 184, comes out near 224 214 192
    assert!(colors[2][0] > colors[2][2] + 24 && colors[2][0] > 210, "{}", lines[3]);
    assert_eq!(lines[4], "0 errors at the end");
    assert_eq!(lines[5], "done");
}

/// `vendor/ebegine/examples/showcase` on the Sponza palace (`--scene`, a `.gltf` whose buffer and 69
/// images are files beside it), at a quarter of its size, against the pictures kept of it:
/// on the device's tier with its frames joined, and held to the Baseline tier. The palace is
/// not kept in the repository: `vendor/ebegine/examples/showcase/fetch-assets.sh` fetches it, and
/// without it this passes having drawn nothing.
#[test]
#[ignore = "builds wgpu with cargo and SDL and Dear ImGui from source"]
fn the_showcase_draws_sponza_as_kept_for_each_tier() {
    let scene = repo("vendor/ebegine/examples/showcase/assets/fetched/Sponza/Sponza.gltf");
    if !scene.exists() {
        eprintln!(
            "Sponza was not fetched (vendor/ebegine/examples/showcase/fetch-assets.sh): nothing drawn"
        );
        return;
    }
    let golden = repo("vendor/ebegine/examples/showcase/golden");
    let ws = showcase();
    for held in [None, Some("baseline")] {
        let mut args = vec![
            "--headless",
            "--still",
            "--no-panel",
            "--size",
            "480x270",
            "--frames",
            "14",
            "--scene",
            scene.to_str().unwrap(),
            "--golden",
            golden.to_str().unwrap(),
        ];
        if let Some(tier) = held {
            args.extend(["--tier", tier]);
        }
        let out = common::run_workspace_with(&ws, &args, "");
        assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
        let lines: Vec<&str> = out.stdout.lines().collect();
        assert_eq!(lines.len(), 7, "{}{}", out.stdout, out.stderr);
        assert_eq!(lines[0], "drawing 480x270, 0 errors");
        let (tier, drawn) =
            lines[1].strip_prefix("tier ").and_then(|rest| rest.split_once(": ")).expect(lines[1]);
        let (want, kept) = if tier == "baseline" {
            ("1038 draws from 22 views in 33 passes, 21 shadow maps", "sponza_baseline")
        } else {
            ("1260 draws from 24 views in 28 passes, 23 shadow maps", "sponza_high_taa")
        };
        assert_eq!(drawn, want);
        assert_eq!(
            lines[4],
            format!("the picture is the one kept as {kept}"),
            "{}{}",
            out.stdout,
            out.stderr
        );
        assert_eq!(lines[5], "0 errors at the end");
        assert_eq!(lines[6], "done");
    }
}

/// `vendor/ebegine/examples/showcase` with the models of glTF's newer materials standing in its
/// hall (`--gallery`): a chair with sheen, a lamp of brushed metal and car paint under a
/// clear coat, drawn with the kind `layered`, against the pictures kept of them on each
/// tier. The models are not kept in the repository: `fetch-assets.sh` fetches them, and
/// without them this passes having drawn nothing.
#[test]
#[ignore = "builds wgpu with cargo and SDL and Dear ImGui from source"]
fn the_showcase_draws_the_gallery_of_layered_materials_as_kept_for_each_tier() {
    let fetched = repo("vendor/ebegine/examples/showcase/assets/fetched");
    if !fetched.join("SheenChair/SheenChair.glb").exists() {
        eprintln!(
            "the gallery was not fetched (vendor/ebegine/examples/showcase/fetch-assets.sh): nothing drawn"
        );
        return;
    }
    let golden = repo("vendor/ebegine/examples/showcase/golden");
    let ws = showcase();
    for held in [None, Some("baseline")] {
        let mut args = vec![
            "--headless",
            "--still",
            "--no-panel",
            "--size",
            "480x270",
            "--frames",
            "14",
            "--gallery",
            fetched.to_str().unwrap(),
            "--golden",
            golden.to_str().unwrap(),
        ];
        if let Some(tier) = held {
            args.extend(["--tier", tier]);
        }
        let out = common::run_workspace_with(&ws, &args, "");
        assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
        let lines: Vec<&str> = out.stdout.lines().collect();
        assert_eq!(lines.len(), 7, "{}{}", out.stdout, out.stderr);
        assert_eq!(lines[0], "drawing 480x270, 0 errors");
        let kept = if lines[1].starts_with("tier baseline") {
            "gallery_baseline"
        } else {
            "gallery_high_taa"
        };
        assert_eq!(
            lines[4],
            format!("the picture is the one kept as {kept}"),
            "{}{}",
            out.stdout,
            out.stderr
        );
        assert_eq!(lines[5], "0 errors at the end");
        assert_eq!(lines[6], "done");
    }
}

/// `vendor/ebegine/examples/showcase` drawn at half the picture's size each way (`--scale 0.5`)
/// and its frames joined into the whole picture, which the High tier does in the pass that
/// joins them (`taa`), so it takes the passes it takes at full size. A device of the
/// Baseline tier joins no frames and draws the whole size.
#[test]
#[ignore = "builds wgpu with cargo and SDL and Dear ImGui from source"]
fn the_showcase_draws_its_scene_smaller_and_joins_it_into_the_whole() {
    let out = common::run_workspace_with(
        &showcase(),
        &["--headless", "--still", "--no-panel", "--frames", "20", "--scale", "0.5"],
        "",
    );
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    let high = !lines[1].starts_with("tier baseline");
    assert_eq!(lines.len(), if high { 7 } else { 6 }, "{}{}", out.stdout, out.stderr);
    assert_eq!(lines[0], "drawing 960x540, 0 errors");
    let passes =
        if high { " in 29 passes, 23 shadow maps" } else { " in 33 passes, 21 shadow maps" };
    assert!(lines[1].ends_with(passes), "{}", lines[1]);
    let colors = colors_of(lines[3]);
    assert!(
        colors[0][0] > colors[0][2] + 20
            && colors[1][2] > colors[1][1] + 10
            && colors[2].iter().all(|&c| c > 100),
        "{}",
        lines[3]
    );
    if high {
        assert_eq!(lines[4], "the scene was drawn at 480x270");
    }
    assert_eq!(lines[lines.len() - 2], "0 errors at the end");
    assert_eq!(lines[lines.len() - 1], "done");
}

/// `vendor/ebegine/examples/showcase` in a window, whatever its size in pixels.
#[test]
#[ignore = "builds wgpu with cargo and SDL and Dear ImGui from source, and opens a window"]
fn the_showcase_opens_a_window() {
    let out = common::run_workspace_with(&showcase(), &["--still", "--frames", "30"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 5, "{}{}", out.stdout, out.stderr);
    assert!(
        lines[0].starts_with("drawing ") && lines[0].ends_with(", 0 errors"),
        "{}{}",
        out.stdout,
        out.stderr
    );
    let drawn = if lines[1].starts_with("tier baseline") {
        ": 156 draws from 22 views in 33 passes, 21 shadow maps"
    } else {
        ": 204 draws from 24 views in 29 passes, 23 shadow maps"
    };
    assert!(lines[1].ends_with(drawn), "{}", lines[1]);
    assert!(lines[2].ends_with(" left out of full clusters"), "{}", lines[2]);
    assert_eq!(lines[3], "0 errors at the end");
    assert_eq!(lines[4], "done");
}

/// `vendor/ebegine/examples/torches` without a window, time standing still: a corridor of quads
/// lit by two torches that cast shadows to every side (six maps each), a figure and the
/// flames as quads facing the camera that orbits the figure, fog, and a button of the UI
/// over it. The picture has the fog where the corridor ends, the lit floor by the figure
/// and the button's own colour.
#[test]
#[ignore = "builds wgpu with cargo and SDL from source"]
fn the_torches_example_draws_without_a_window() {
    let out =
        common::run_workspace_with(&torches(), &["--headless", "--still", "--frames", "31"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 4, "{}{}", out.stdout, out.stderr);
    assert_eq!(lines[0], "drawing 960x600, 0 errors");
    assert_eq!(lines[1], "116 quads lit by 2 torches, 12 shadow maps, 18 draws");
    let colors = colors_of(lines[2]);
    let near =
        |color: &[i32], want: [i32; 3]| color.iter().zip(want).all(|(a, b)| (a - b).abs() <= 4);
    assert!(
        near(&colors[0], [20, 20, 29])
            && near(&colors[1], [50, 33, 21])
            && near(&colors[2], [79, 111, 82]),
        "{}",
        lines[2]
    );
    assert_eq!(lines[3], "done");
}

/// `vendor/ebegine/examples/torches` in a window, whatever its size in pixels.
#[test]
#[ignore = "builds wgpu with cargo and SDL from source, and opens a window"]
fn the_torches_example_opens_a_window() {
    let out = common::run_workspace_with(&torches(), &["--still", "--frames", "31"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 3, "{}{}", out.stdout, out.stderr);
    assert!(
        lines[0].starts_with("drawing ") && lines[0].ends_with(", 0 errors"),
        "{}{}",
        out.stdout,
        out.stderr
    );
    assert_eq!(lines[1], "116 quads lit by 2 torches, 12 shadow maps, 18 draws");
    assert_eq!(lines[2], "done");
}

/// `vendor/ebegine/examples/sled` without a window, two seconds of frames a sixtieth of a second
/// with bots on every sled: the race stepped by Box3D, and the land, the road, 2600 trees
/// in two levels of detail, the sleds, their spray and the falling snow lit by a sun whose
/// shadows are in four slices, the picture finished and the HUD written over it. Then the
/// same split between two players, each view with its own light and shadow maps.
#[test]
#[ignore = "builds wgpu with cargo and SDL and Box3D from source"]
fn the_sled_example_draws_without_a_window() {
    let ws = sled();
    let out = common::run_workspace_with(&ws, &["--headless", "--frames", "120"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 5, "{}{}", out.stdout, out.stderr);
    assert_eq!(lines[0], "drawing 1280x720, 0 errors");
    assert!(
        lines[1].starts_with("1 view of 4 sleds among 2600 trees, ")
            && lines[1].ends_with(", 4 shadow maps"),
        "{}",
        lines[1]
    );
    let down: i32 = lines[2]
        .strip_prefix("the leader is ")
        .and_then(|rest| rest.split(' ').next())
        .unwrap()
        .parse()
        .unwrap();
    assert!((15..40).contains(&down), "{}", lines[2]);
    // snow falls through the picture, so the colours are told loosely: a pale sky, paler
    // snow under it, and the dark panel of the HUD
    let colors = colors_of(lines[3]);
    let (sky, snow, panel) = (&colors[0], &colors[1], &colors[2]);
    assert!(sky.iter().all(|c| (130..250).contains(c)) && sky[2] >= sky[0], "{}", lines[3]);
    assert!(snow.iter().all(|c| *c > 150), "{}", lines[3]);
    assert!(panel.iter().all(|c| (50..130).contains(c)), "{}", lines[3]);
    assert_eq!(lines[4], "done");

    let out = common::run_workspace_with(
        &ws,
        &["--headless", "--split", "2", "--quality", "low", "--frames", "20"],
        "",
    );
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 5, "{}{}", out.stdout, out.stderr);
    assert_eq!(lines[0], "drawing 1280x720, 0 errors");
    assert!(
        lines[1].starts_with("2 views of 4 sleds among 2600 trees, ")
            && lines[1].ends_with(", 4 shadow maps"),
        "{}",
        lines[1]
    );

    // the race alone, without the engine
    let out = common::run_workspace_with(&ws, &["--simulate", "640"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    assert!(out.stdout.starts_with("road 238 m to the finish, 4 sleds\n"), "{}", out.stdout);
}

/// `vendor/ebegine/examples/sled` in a window, whatever its size in pixels, drawn straight onto
/// the window's texture.
#[test]
#[ignore = "builds wgpu with cargo and SDL and Box3D from source, and opens a window"]
fn the_sled_example_opens_a_window() {
    let out = common::run_workspace_with(&sled(), &["--frames", "40", "--no-post"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 4, "{}{}", out.stdout, out.stderr);
    assert!(
        lines[0].starts_with("drawing ") && lines[0].ends_with(", 0 errors"),
        "{}{}",
        out.stdout,
        out.stderr
    );
    assert!(lines[1].starts_with("1 view of 4 sleds among 2600 trees, "), "{}", lines[1]);
    assert_eq!(lines[3], "done");
}

/// `vendor/ebegine/examples/ui` in a window, whatever its size in pixels: the keys it presses do
/// the same there.
#[test]
#[ignore = "builds wgpu with cargo and SDL from source, and opens a window"]
fn the_ui_example_opens_a_window() {
    let out = common::run_workspace_with(&ui(), &["--script", "--frames", "14"], "");
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 3, "{}{}", out.stdout, out.stderr);
    assert!(
        lines[0].starts_with("drawing ") && lines[0].ends_with(", 0 errors"),
        "{}{}",
        out.stdout,
        out.stderr
    );
    assert_eq!(lines[1], "health 100, 1 hits, 2 popups, banner true, focus 1");
    assert_eq!(lines[2], "done");
}
