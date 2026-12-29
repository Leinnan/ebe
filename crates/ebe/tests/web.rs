//! Programs built for the browser (`--target wasm32-emscripten`) and run under node, or in
//! headless Chrome where they need what only a browser has (WebGPU).
//!
//! They need the LLVM backend and the Emscripten SDK, so they run on request, with `EMSDK`
//! pointing at the SDK: `EMSDK=~/emsdk cargo test -p ebe --features llvm --test web -- --ignored`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn emsdk() -> PathBuf {
    PathBuf::from(std::env::var("EMSDK").expect("set EMSDK to the Emscripten SDK"))
}

/// node from the SDK, or the one on the `PATH`.
fn node() -> PathBuf {
    let sdk = emsdk().join("node");
    if let Ok(entries) = std::fs::read_dir(&sdk) {
        for entry in entries.filter_map(Result::ok) {
            let candidate = entry.path().join("bin").join("node");
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    PathBuf::from("node")
}

fn project(name: &str, main: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ebe-web-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("ebe.toml"), format!("[package]\nname = \"{name}\"\n")).unwrap();
    std::fs::write(dir.join("src/main.ebe"), main).unwrap();
    dir
}

/// Build `main` for the browser and run its script under node; its standard output.
fn run_web(name: &str, main: &str, args: &[&str]) -> String {
    let dir = project(name, main);
    let build = Command::new(env!("CARGO_BIN_EXE_ebe"))
        .args(["build", "--target", "wasm32-emscripten"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "build failed:\n{}{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let script = dir.join(".ebe/web/dev").join(format!("{name}.js"));
    assert!(script.is_file(), "no {}", script.display());
    assert!(dir.join(".ebe/web/dev").join(format!("{name}.wasm")).is_file());
    let run = Command::new(node()).arg(&script).args(args).current_dir(&dir).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    String::from_utf8(run.stdout).unwrap()
}

/// `threads = true` builds for shared memory: threads, jobs and parallel loops run on web
/// workers, and `#[cfg(threads)]` holds.
#[test]
#[ignore = "needs the LLVM backend and the Emscripten SDK"]
fn a_program_with_threads_runs_on_web_workers() {
    let dir = project(
        "threaded",
        r#"
use core::sync::{Arc, Atomic};
use core::thread;

#[cfg(threads)]
const KIND: str = "threads";

#[cfg(not(threads))]
const KIND: str = "no threads";

#[thread_local]
static SEEN: core::Cell<i32> = core::Cell::new(0);

fn main() {
    println("{} {}", KIND, thread::job_threads() > 0);
    let total = Arc::new(Atomic::new(0i64));
    let theirs = total.clone();
    let worker = thread::spawn(|| {
        for i in 0..1000 {
            let _ = theirs.fetch_add(i);
        }
        SEEN.set(7);
        thread::current_id()
    });
    let other = worker.join() != thread::current_id();
    println("{} {} {}", total.load(), other, SEEN.get());
    let items: Vec<i64> = (0i64..10000).collect();
    let squares = thread::par_map(items.as_slice(), |i| *i * *i);
    let sum: i64 = squares.iter().sum();
    println("{}", sum);
    println("done");
}
"#,
    );
    std::fs::write(
        dir.join("ebe.toml"),
        "[package]\nname = \"threaded\"\n\n[native.emscripten]\nthreads = true\n",
    )
    .unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_ebe"))
        .args(["build", "--target", "wasm32-emscripten"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
    let out = dir.join(".ebe/web-threads/dev");
    let expected = "threads true\n499500 true 0\n333283335000\ndone\n";
    let run = Command::new(node()).arg(out.join("threaded.js")).output().unwrap();
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(String::from_utf8_lossy(&run.stdout), expected);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "needs the LLVM backend and the Emscripten SDK"]
fn a_program_runs_as_webassembly() {
    let out = run_web(
        "hello",
        r#"
fn main(args: Vec<String>) {
    let mut v = Vec::new();
    for i in 0..5 {
        v.push(i * i);
    }
    let mut m: Map<String, usize> = Map::new();
    m.insert(String::from("five"), 5);
    println("{} {:?} {} {}", v, m.get(&String::from("five")), size_of::<usize>(), args.len());
    println("{} {:.3}", (2.0f64).sqrt(), (1.0f32).atan2(1.0));
}
"#,
        &["a", "b"],
    );
    assert_eq!(out, "[0, 1, 4, 9, 16] Some(5) 4 3\n1.4142135623730951 0.785\n");
}

#[test]
#[ignore = "needs the LLVM backend and the Emscripten SDK"]
fn pointers_and_c_structs_have_webassembly_s_sizes() {
    let out = run_web(
        "abi",
        r#"
#[copy]
struct V2 {
    x: f32,
    y: f32,
}

#[copy]
struct One {
    v: f64,
}

extern "C" {
    fn snprintf(buffer: *u8, size: usize, format: *u8, ...) -> i32;
}

struct Node {
    next: Option<Box<Node>>,
    value: i64,
}

fn main() {
    println("{} {} {} {}", size_of::<*u8>(), size_of::<&str>(), size_of::<Option<Box<Node>>>(), size_of::<V2>());
    let mut list: Option<Box<Node>> = None;
    for i in 0..1000 {
        list = Some(Box::new(Node { next: list, value: i }));
    }
    let mut total = 0;
    let mut at = &list;
    while let Some(node) = at {
        total += node.value;
        at = &node.next;
    }
    println("{} {}", total, usize::MAX);
    let mut buffer = [0u8; 64];
    let n = unchecked { snprintf(buffer.as_mut_slice().ptr(), 64, c"%d-%s-%lld", 42i32, c"wasm", 7i64) };
    println("{} {}", n, String::from_utf8_lossy(buffer.as_slice()[0..n as usize]));
    let s = Set::from_slice([3, 1, 2].as_slice());
    let mut h = Heap::from_iter(s.iter().map(|x: &i32| *x));
    println("{:?} {}", h.pop(), (0..10).map(|x: i32| x as i64 * 1000000000).sum());
    let _unused = One { v: 1.0 };
    let _v = V2 { x: 1.0, y: 2.0 };
}
"#,
        &[],
    );
    assert_eq!(out, "4 4 8 8\n499500 4294967295\n9 42-wasm-7\nSome(3) 45000000000\n");
}

#[test]
#[ignore = "needs the LLVM backend and the Emscripten SDK"]
fn the_browser_build_keeps_its_cache_apart() {
    let dir = project("apart", "fn main() {\n    println(\"hi\");\n}\n");
    let web = Command::new(env!("CARGO_BIN_EXE_ebe"))
        .args(["build", "--target", "wasm32-emscripten"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(web.status.success(), "{}", String::from_utf8_lossy(&web.stderr));
    // each build of ebe keeps its state in `.ebe/builds/<build>`; a browser build's cache is
    // in `web` there, beside the desktop one
    let builds: Vec<_> = std::fs::read_dir(Path::new(&dir).join(".ebe/builds"))
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .collect();
    assert_eq!(builds.len(), 1, "{builds:?}");
    assert!(builds[0].join("web/cache.redb").is_file(), "{}", builds[0].display());
    assert!(!builds[0].join("cache.redb").exists(), "a browser build wrote the desktop cache");
    assert!(Path::new(&dir).join(".ebe/web/dev/apart.html").is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

/// vendor/sdl3 built for the browser and run under node, which has no canvas: SDL starts
/// without subsystems, draws on a surface in memory, and its structs with pointers in them
/// have the sizes Emscripten's C compiler gives them (32 for `SDL_Surface`, and the 32-bit
/// variant of the union `SDL_HapticEffect`).
#[test]
#[ignore = "needs the LLVM backend and the Emscripten SDK"]
fn sdl3_runs_as_webassembly() {
    let sdl3 =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/sdl3").canonicalize().unwrap();
    let main = r#"
use sdl3;
use sdl3::sys;
use sdl3::{Color, Surface};

fn main() {
    sdl3::init(0).unwrap();
    println("{:?} {}", sdl3::version(), sdl3::platform());
    println("{} {} {} {}", size_of::<sys::SDL_Event>(), size_of::<sys::SDL_HapticEffect>(), size_of::<sys::SDL_Surface>(), size_of::<sys::SDL_DropEvent>());
    let s = Surface::new(8, 8, sdl3::PIXELFORMAT_RGBA32).unwrap();
    s.fill(None, Color::rgb(4, 5, 6));
    println("{:?}", s.read_pixel(3, 3));
    s.destroy();
    sdl3::quit();
}
"#;
    let dir = project("sdl", main);
    std::fs::write(
        dir.join("ebe.toml"),
        format!(
            "[package]\nname = \"sdl\"\n\n[dependencies]\nsdl3 = {{ path = '{}' }}\n",
            sdl3.display()
        ),
    )
    .unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_ebe"))
        .args(["build", "--target", "wasm32-emscripten"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(node())
        .arg(dir.join(".ebe/web/dev/sdl.js"))
        .current_dir(&dir)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "(3, 4, 20) Emscripten\n128 68 32 40\nSome(Color { r: 4, g: 5, b: 6, a: 255 })\n"
    );
}

/// Box3D builds for the browser with WebAssembly SIMD: a world steps on one thread whatever
/// it asks for, a box comes to rest where it does natively, and Box3D calls Ebe closures
/// that take structs by value (a ray cast's hits, the custom filter) through the WebAssembly
/// C ABI. The structs with pointers in them have the sizes Emscripten's C compiler gives them
/// (16 for `b3DebugShape`, 116 for `b3WorldDef`).
#[test]
#[ignore = "needs the LLVM backend and the Emscripten SDK"]
fn box3d_runs_as_webassembly() {
    let box3d =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/box3d").canonicalize().unwrap();
    let main = r#"
use box3d;
use box3d::{BodyDef, QueryFilter, ShapeDef, Vec3, World, WorldDef};

fn main() {
    let mut def = WorldDef::new();
    def.workers = 4;
    let world = World::new(&def).unwrap();
    let ground = world.create_body(&BodyDef::fixed(Vec3::new(0.0, -1.0, 0.0)));
    ground.add_box(&ShapeDef::new(), Vec3::new(20.0, 1.0, 20.0));
    let body = world.create_body(&BodyDef::dynamic(Vec3::new(0.0, 4.0, 0.0)));
    body.add_box(&ShapeDef::new(), Vec3::splat(0.5));
    let ghost = world.create_body(&BodyDef::dynamic(Vec3::new(3.0, 2.0, 0.0)));
    let mut ghost_def = ShapeDef::new();
    ghost_def.enable_custom_filtering = true;
    ghost_def.user_data = 7;
    ghost.add_sphere(&ghost_def, box3d::Sphere::new(Vec3::zero(), 0.5));
    world.set_custom_filter(|a, b| a.user_data() != 7 && b.user_data() != 7);
    for _ in 0..120 {
        world.step(1.0 / 60.0, 4);
    }
    let hits = world.cast_ray_all(Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, -20.0, 0.0), QueryFilter::new());
    println("{} worker, rest {:.2}, ghost fell {}, hits {} at {:.2}", world.workers(), body.position().y, ghost.position().y < -5.0, hits.len(), hits[0].point.y);
    println("{} {}", size_of::<box3d::sys::b3DebugShape>(), size_of::<box3d::sys::b3WorldDef>());
    world.destroy();
}
"#;
    let dir = project("physics", main);
    std::fs::write(
        dir.join("ebe.toml"),
        format!(
            "[package]\nname = \"physics\"\n\n[dependencies]\nbox3d = {{ path = '{}' }}\n",
            box3d.display()
        ),
    )
    .unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_ebe"))
        .args(["build", "--target", "wasm32-emscripten"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(node())
        .arg(dir.join(".ebe/web/dev/physics.js"))
        .current_dir(&dir)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "1 worker, rest 0.50, ghost fell true, hits 2 at 1.00\n16 116\n"
    );
}

#[test]
#[ignore = "needs the LLVM backend and the Emscripten SDK"]
fn the_page_has_the_name_and_icon_of_metadata() {
    let dir =
        project("titled", "use core::app;\nfn main() {\n    println(\"{}\", app::name());\n}\n");
    let icon = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icon/ebe-icon-256.png");
    std::fs::copy(icon, dir.join("icon.png")).unwrap();
    std::fs::write(
        dir.join("ebe.toml"),
        "[package]\nname = \"titled\"\n\n[metadata]\nname = \"On the desktop\"\nicon = \"icon.png\"\n\n\
         [metadata.emscripten]\nname = \"In the browser\"\n",
    )
    .unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_ebe"))
        .args(["build", "--target", "wasm32-emscripten"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
    let out = dir.join(".ebe/web/dev");
    let html = std::fs::read_to_string(out.join("titled.html")).unwrap();
    assert!(html.contains("<title>In the browser</title>"), "{html}");
    assert!(html.contains("<link rel=\"icon\" type=\"image/png\" href=\"titled-icon.png\">"));
    assert!(out.join("titled-icon.png").is_file());
    let run = Command::new(node()).arg(out.join("titled.js")).current_dir(&dir).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), "In the browser\n");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A package brings its own JavaScript: a library whose function its Ebe code calls, and a
/// script that runs before the program's. Both are named relative to the package, not to
/// the project the linker runs in; and a change to either links the program anew.
#[test]
#[ignore = "needs the LLVM backend and the Emscripten SDK"]
fn a_package_brings_its_javascript() {
    let dir = project(
        "scripted",
        "use jslib;\n\nfn main() {\n    println(\"{}\", jslib::twice(21));\n}\n",
    );
    std::fs::write(
        dir.join("ebe.toml"),
        "[package]\nname = \"scripted\"\n\n[dependencies]\njslib = { path = \"deps/jslib\" }\n",
    )
    .unwrap();
    let dep = dir.join("deps/jslib");
    std::fs::create_dir_all(dep.join("src")).unwrap();
    std::fs::create_dir_all(dep.join("web")).unwrap();
    std::fs::write(
        dep.join("ebe.toml"),
        "[package]\nname = \"jslib\"\n\n[native.emscripten]\njs_libraries = [\"web/lib.js\"]\npre_js = [\"web/pre.js\"]\n",
    )
    .unwrap();
    std::fs::write(
        dep.join("src/jslib.ebe"),
        "extern \"C\" {\n    fn jslib_twice(v: i32) -> i32;\n}\n\npub fn twice(v: i32) -> i32 {\n    unchecked { jslib_twice(v) }\n}\n",
    )
    .unwrap();
    let library = |factor: i32| {
        format!(
            "addToLibrary({{\n  jslib_twice: (v) => v * {factor} + (Module['jslibOffset'] | 0),\n}});\n"
        )
    };
    std::fs::write(dep.join("web/lib.js"), library(2)).unwrap();
    std::fs::write(dep.join("web/pre.js"), "Module['jslibOffset'] = 100;\n").unwrap();
    let run = || {
        let build = Command::new(env!("CARGO_BIN_EXE_ebe"))
            .args(["build", "--target", "wasm32-emscripten"])
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{}{}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new(node())
            .arg(dir.join(".ebe/web/dev/scripted.js"))
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
        String::from_utf8_lossy(&run.stdout).into_owned()
    };
    assert_eq!(run(), "142\n");
    std::fs::write(dep.join("web/lib.js"), library(3)).unwrap();
    assert_eq!(run(), "163\n");
    std::fs::write(dep.join("web/pre.js"), "Module['jslibOffset'] = 1;\n").unwrap();
    assert_eq!(run(), "64\n");

    // a file that is not there is named with its package
    std::fs::remove_file(dep.join("web/pre.js")).unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_ebe"))
        .args(["build", "--target", "wasm32-emscripten"])
        .current_dir(&dir)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    assert!(
        !build.status.success()
            && text.contains("cannot read the JavaScript file `web/pre.js` of package `jslib`"),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Build the project in `dir` for the browser and open its page in headless Chrome
/// (`tests/web/chrome.mjs`), for what node does not have; what the page wrote to the
/// console up to its line `done`.
fn run_in_chrome(dir: &Path, name: &str) -> String {
    run_in_chrome_with(dir, name, &[])
}

/// As [run_in_chrome], with more arguments for `tests/web/chrome.mjs`: the line to wait
/// for, the places of the canvas to print the colours of.
fn run_in_chrome_with(dir: &Path, name: &str, args: &[&str]) -> String {
    let build = Command::new(env!("CARGO_BIN_EXE_ebe"))
        .args(["build", "--target", "wasm32-emscripten"])
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(node())
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/web/chrome.mjs"))
        .arg(dir.join(".ebe/web/dev"))
        .arg(format!("{name}.html"))
        .args(args)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&run.stdout).into_owned();
    assert!(run.status.success(), "{out}{}", String::from_utf8_lossy(&run.stderr));
    out
}

/// WebGPU's C API in a page, through Dawn's emdawnwebgpu: its C++ file and JavaScript
/// libraries are linked from the package's manifest, a request is answered while the program
/// waits (`-sASYNCIFY`), and the answer is an Ebe function called with a struct by value.
/// The same program as on the desktop (`tests/wgpu.rs` of `ebe-engine`). Needs Chrome, which
/// has WebGPU without a window on macOS; `CHROME` names another one.
#[test]
#[ignore = "needs the LLVM backend, the Emscripten SDK and Chrome"]
fn wgpu_s_c_api_makes_a_device_in_a_browser() {
    let wgpu =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/wgpu").canonicalize().unwrap();
    let dir = project("gpu", include_str!("../../ebe-engine/tests/fixtures/wgpu_c_api.ebe"));
    std::fs::write(
        dir.join("ebe.toml"),
        format!(
            "[package]\nname = \"gpu\"\n\n[dependencies]\nwgpu = {{ path = '{}' }}\n",
            wgpu.display()
        ),
    )
    .unwrap();
    let out = run_in_chrome(&dir, "gpu");
    let _ = std::fs::remove_dir_all(&dir);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 6, "{out}");
    assert_eq!(lines[0], "adapter: status 1, found true");
    // the browser is the backend, and keeps the name of the device to itself
    assert!(lines[1].starts_with("backend 2, device `"), "{out}");
    assert_eq!(lines[2], "device: status 1, found true");
    assert!(lines[3].starts_with("limits: status 1, "), "{out}");
    assert_eq!(lines[4..], ["buffer of 256 bytes", "done"]);
}

/// The wgpu package's own layer in a page: the program of `a_program_draws_into_textures_and_reads_them_back`
/// (`tests/wgpu.rs` of `ebe-engine`) prints the same texels and numbers through the
/// browser's WebGPU, where every wait for an answer lets the page's events run.
#[test]
#[ignore = "needs the LLVM backend, the Emscripten SDK and Chrome"]
fn wgpu_draws_into_textures_in_a_browser() {
    let wgpu =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/wgpu").canonicalize().unwrap();
    let dir =
        project("offscreen", include_str!("../../ebe-engine/tests/fixtures/wgpu_offscreen.ebe"));
    std::fs::write(
        dir.join("ebe.toml"),
        format!(
            "[package]\nname = \"offscreen\"\n\n[dependencies]\nwgpu = {{ path = '{}' }}\n",
            wgpu.display()
        ),
    )
    .unwrap();
    let out = run_in_chrome(&dir, "offscreen");
    let _ = std::fs::remove_dir_all(&dir);
    // the adapter's names go to the console too: the page has one stream
    let said: Vec<&str> = out.lines().filter(|line| !line.starts_with("WebGPU `")).collect();
    let expected: Vec<&str> =
        include_str!("../../ebe-engine/tests/fixtures/wgpu_offscreen.txt").lines().collect();
    assert_eq!(said, expected, "{out}");
}

/// The engine's GPU layer past its portable profile in a page: the program of
/// `the_gpu_layer_goes_past_its_portable_profile` (`tests/ebegine.rs` of `ebe-engine`) says
/// the same through the browser's WebGPU and its WGSL compiler: compute shaders over a
/// storage buffer and a storage texture, a block of texels, one level of a texture, draws
/// from a buffer of numbers, depth tested and read at once, and BC blocks where the browser
/// has them.
#[test]
#[ignore = "needs the LLVM backend, the Emscripten SDK and Chrome"]
fn the_ebegine_gpu_layer_goes_past_its_portable_profile_in_a_browser() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let dir = project("high", include_str!("../../ebe-engine/tests/fixtures/ebegine_high.ebe"));
    std::fs::write(
        dir.join("ebe.toml"),
        format!(
            "[package]\nname = \"high\"\n\n[dependencies]\nebegine = {{ path = '{}' }}\n",
            repo.join("vendor/ebegine").display()
        ),
    )
    .unwrap();
    let out = run_in_chrome(&dir, "high");
    let _ = std::fs::remove_dir_all(&dir);
    let said: Vec<&str> = out
        .lines()
        .filter(|line| !line.starts_with("WebGPU `") && !line.starts_with("caps: "))
        .collect();
    let bc = !out.contains("caps: no BC here");
    let expected: Vec<&str> = include_str!("../../ebe-engine/tests/fixtures/ebegine_high.txt")
        .lines()
        .filter(|line| bc || !line.starts_with("compressed:"))
        .collect();
    assert_eq!(said, expected, "{out}");
}

/// `vendor/wgpu_sdl3/examples/triangle` on a page: an SDL window that is the canvas, its wgpu surface
/// (`vendor/wgpu_sdl3`), and a loop that waits for the page's frames. The canvas shows the
/// clear colour in its corner and the triangle in its middle, both as sRGB: the three
/// corners' colours meet there as a grey.
#[test]
#[ignore = "needs the LLVM backend, the Emscripten SDK and Chrome"]
fn the_wgpu_triangle_is_drawn_on_a_canvas() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let main =
        std::fs::read_to_string(repo.join("vendor/wgpu_sdl3/examples/triangle/main.ebe")).unwrap();
    let dir = project("triangle", &main);
    let vendor = |name: &str| {
        format!("{name} = {{ path = '{}' }}\n", repo.join("vendor").join(name).display())
    };
    std::fs::write(
        dir.join("ebe.toml"),
        format!(
            "[package]\nname = \"triangle\"\n\n[dependencies]\n{}{}{}",
            vendor("sdl3"),
            vendor("wgpu"),
            vendor("wgpu_sdl3")
        ),
    )
    .unwrap();
    let out = run_in_chrome_with(
        &dir,
        "triangle",
        &["--until", "drawing 800x600, 0 errors", "--pixels", "4,4 780,10 400,300"],
    );
    let _ = std::fs::remove_dir_all(&dir);
    let colors: Vec<Vec<i32>> = out
        .lines()
        .filter_map(|line| line.strip_prefix("pixel ")?.split_once(": "))
        .map(|(_, rgb)| rgb.split(' ').map(|n| n.parse().unwrap()).collect())
        .collect();
    assert_eq!(colors.len(), 3, "{out}");
    let near =
        |color: &[i32], wanted: [i32; 3]| color.iter().zip(wanted).all(|(a, b)| (a - b).abs() <= 3);
    // linear (0.02, 0.03, 0.06) and a third of each of red, green and blue
    assert!(near(&colors[0], [39, 48, 69]) && near(&colors[1], [39, 48, 69]), "{out}");
    assert!(near(&colors[2], [156, 156, 156]), "{out}");
}

/// `vendor/ebegine/examples/cube` on a page: the engine's app (the canvas as its window, the page's
/// frames as its loop), its GPU layer on the browser's WebGPU, and its shaders (the cube's
/// two modules and the one that makes mip levels) through the browser's WGSL compiler. The
/// canvas shows the clear colour in its corner and the turning cube's checkerboard, lit, in
/// its middle.
#[test]
#[ignore = "needs the LLVM backend, the Emscripten SDK and Chrome"]
fn the_ebegine_cube_is_drawn_on_a_canvas() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let main = std::fs::read_to_string(repo.join("vendor/ebegine/examples/cube/main.ebe")).unwrap();
    let dir = project("cube", &main);
    let vendor = |name: &str| {
        format!("{name} = {{ path = '{}' }}\n", repo.join("vendor").join(name).display())
    };
    std::fs::write(
        dir.join("ebe.toml"),
        format!(
            "[package]\nname = \"cube\"\n\n[dependencies]\n{}{}",
            vendor("ebegine"),
            vendor("sdl3")
        ),
    )
    .unwrap();
    let out = run_in_chrome_with(
        &dir,
        "cube",
        &["--until", "drawing 800x600, 0 errors", "--pixels", "4,4 400,300"],
    );
    let _ = std::fs::remove_dir_all(&dir);
    let colors: Vec<Vec<i32>> = out
        .lines()
        .filter_map(|line| line.strip_prefix("pixel ")?.split_once(": "))
        .map(|(_, rgb)| rgb.split(' ').map(|n| n.parse().unwrap()).collect())
        .collect();
    assert_eq!(colors.len(), 2, "{out}");
    assert!(colors[0].iter().zip([39, 48, 69]).all(|(a, b)| (a - b).abs() <= 3), "{out}");
    // orange or near white, never darker than its ambient share of the light
    let middle = &colors[1];
    assert!(middle[0] > 100 && middle[0] >= middle[1] && middle[1] + 8 >= middle[2], "{out}");
}

/// The engine's other halves on a page: files the page brought with it read through
/// `assets::Source`, what `app::web` says of the page, a file in the save directory that is
/// there on the second visit (the package's own `pre.js` mounts IndexedDB), and a mixer
/// playing a sound while the page goes on, whether the browser gives it a device or not.
#[test]
#[ignore = "needs the LLVM backend, the Emscripten SDK and Chrome"]
fn the_engine_reads_files_keeps_saves_and_plays_on_a_page() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let dir = project("page", PAGE);
    let vendor = |name: &str| {
        format!("{name} = {{ path = '{}' }}\n", repo.join("vendor").join(name).display())
    };
    std::fs::write(
        dir.join("ebe.toml"),
        format!(
            "[package]\nname = \"page\"\n\n[dependencies]\n{}{}\n[native.emscripten]\nlink_args = [\"--preload-file\", \"assets\"]\n",
            vendor("ebegine"),
            vendor("sdl3")
        ),
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("assets/words")).unwrap();
    std::fs::write(dir.join("assets/words/hello.txt"), "hello from a file\n").unwrap();
    let out = run_in_chrome_with(&dir, "page", &["--visits", "2"]);
    let _ = std::fs::remove_dir_all(&dir);
    let visit = |saved: &str| {
        format!(
            "words: hello from a file\nlisted: 1\nbrowser true, a phone's canvas 1298x600\nsaved before: {saved}\nplaying: true\ndone\n"
        )
    };
    assert_eq!(out, format!("{}{}", visit("nothing"), visit("a visit")));
}

/// `vendor/ebegine/examples/2d` on a page: the 2D batch's shader with and without an effect and the
/// gizmos' through the browser's WGSL compiler, a font that came with the page drawn from an
/// atlas filled as it is needed, and two passes a frame, the first with a depth buffer. The
/// canvas shows the sky, the ball in the middle of the world, the panel over the world and
/// the red end of a gradient in it.
#[test]
#[ignore = "needs the LLVM backend, the Emscripten SDK and Chrome"]
fn the_ebegine_2d_example_is_drawn_on_a_canvas() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let main = std::fs::read_to_string(repo.join("vendor/ebegine/examples/2d/main.ebe")).unwrap();
    let dir = project("two_d", &main);
    let vendor = |name: &str| {
        format!("{name} = {{ path = '{}' }}\n", repo.join("vendor").join(name).display())
    };
    std::fs::write(
        dir.join("ebe.toml"),
        format!(
            "[package]\nname = \"two_d\"\n\n[dependencies]\n{}{}\n[native.emscripten]\nlink_args = [\"--preload-file\", \"assets\"]\n",
            vendor("ebegine"),
            vendor("gfx_core")
        ),
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::copy(
        repo.join("vendor/ebegine/examples/2d/assets/DroidSans.ttf"),
        dir.join("assets/DroidSans.ttf"),
    )
    .unwrap();
    let out = run_in_chrome_with(
        &dir,
        "two_d",
        &["--until", "drawing 800x600, 0 errors", "--pixels", "796,4 400,270 70,480 44,225"],
    );
    let _ = std::fs::remove_dir_all(&dir);
    let colors: Vec<Vec<i32>> = out
        .lines()
        .filter_map(|line| line.strip_prefix("pixel ")?.split_once(": "))
        .map(|(_, rgb)| rgb.split(' ').map(|n| n.parse().unwrap()).collect())
        .collect();
    assert_eq!(colors.len(), 4, "{out}");
    let near =
        |color: &[i32], want: [i32; 3]| color.iter().zip(want).all(|(a, b)| (a - b).abs() <= 3);
    assert!(
        near(&colors[0], [39, 48, 69])
            && near(&colors[1], [90, 160, 220])
            && near(&colors[2], [20, 25, 38]),
        "{out}"
    );
    // mostly red, a little of the blue it runs to
    let red = &colors[3];
    assert!(red[0] > 200 && red[1] < 80 && red[2] < 110, "{out}");
}

/// `vendor/ebegine/examples/ui` on a page: the UI's panel, its buttons and its text in a font that
/// came with the page, magnified to the canvas. Nobody presses anything, so the focus stays
/// on the first button, which has the look of the one the focus is on.
#[test]
#[ignore = "needs the LLVM backend, the Emscripten SDK and Chrome"]
fn the_ebegine_ui_example_is_drawn_on_a_canvas() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let main = std::fs::read_to_string(repo.join("vendor/ebegine/examples/ui/main.ebe")).unwrap();
    let dir = project("ui", &main);
    let vendor = |name: &str| {
        format!("{name} = {{ path = '{}' }}\n", repo.join("vendor").join(name).display())
    };
    std::fs::write(
        dir.join("ebe.toml"),
        format!(
            "[package]\nname = \"ui\"\n\n[dependencies]\n{}{}\n[native.emscripten]\nlink_args = [\"--preload-file\", \"assets\"]\n",
            vendor("ebegine"),
            vendor("gfx_core")
        ),
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::copy(
        repo.join("vendor/ebegine/examples/ui/assets/DroidSans.ttf"),
        dir.join("assets/DroidSans.ttf"),
    )
    .unwrap();
    let out = run_in_chrome_with(
        &dir,
        "ui",
        &["--until", "drawing 800x600, 0 errors", "--pixels", "20,20 240,300 300,440 300,272"],
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert!(out.contains("health 100, 0 hits, 0 popups, banner false, focus 0"), "{out}");
    let colors: Vec<Vec<i32>> = out
        .lines()
        .filter_map(|line| line.strip_prefix("pixel ")?.split_once(": "))
        .map(|(_, rgb)| rgb.split(' ').map(|n| n.parse().unwrap()).collect())
        .collect();
    assert_eq!(colors.len(), 4, "{out}");
    let near =
        |color: &[i32], want: [i32; 3]| color.iter().zip(want).all(|(a, b)| (a - b).abs() <= 3);
    // the sky, the panel, a button at rest and the one the focus is on
    assert!(
        near(&colors[0], [39, 48, 69])
            && near(&colors[1], [28, 30, 44])
            && near(&colors[2], [52, 56, 84])
            && near(&colors[3], [220, 170, 70]),
        "{out}"
    );
}

/// `vendor/ebegine/examples/meshes` on a page: meshes with materials, a kind of material written
/// in WGSL, and pipelines made while the first frame is drawn, which must not wait for the
/// browser's word on them (the canvas texture of a frame does not outlive a wait). The
/// scene moves, so the checks are the sky above it and the blue sheet in the middle.
#[test]
#[ignore = "needs the LLVM backend, the Emscripten SDK and Chrome"]
fn the_ebegine_meshes_example_is_drawn_on_a_canvas() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let main =
        std::fs::read_to_string(repo.join("vendor/ebegine/examples/meshes/main.ebe")).unwrap();
    let dir = project("meshes", &main);
    let vendor = |name: &str| {
        format!("{name} = {{ path = '{}' }}\n", repo.join("vendor").join(name).display())
    };
    std::fs::write(
        dir.join("ebe.toml"),
        format!(
            "[package]\nname = \"meshes\"\n\n[dependencies]\n{}{}",
            vendor("ebegine"),
            vendor("gfx_core")
        ),
    )
    .unwrap();
    let out = run_in_chrome_with(
        &dir,
        "meshes",
        &["--until", "28 meshes in 5 draws, 0 left out", "--pixels", "20,20 400,20 400,330"],
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert!(out.contains("drawing 800x600, 0 errors"), "{out}");
    let colors: Vec<Vec<i32>> = out
        .lines()
        .filter_map(|line| line.strip_prefix("pixel ")?.split_once(": "))
        .map(|(_, rgb)| rgb.split(' ').map(|n| n.parse().unwrap()).collect())
        .collect();
    assert_eq!(colors.len(), 3, "{out}");
    let near =
        |color: &[i32], want: [i32; 3]| color.iter().zip(want).all(|(a, b)| (a - b).abs() <= 3);
    assert!(near(&colors[0], [39, 48, 69]) && near(&colors[1], [39, 48, 69]), "{out}");
    let sheet = &colors[2];
    assert!(sheet[2] > 180 && sheet[2] > sheet[0] + 60 && sheet[1] > sheet[0], "{out}");
}

/// `vendor/ebegine/examples/lights` on a page: surfaces lit by a sun and two lamps, whose shadow
/// maps (depth textures, an array of them and cubes, read through comparison samplers) the
/// browser's WebGPU draws and reads as the desktop's does. The sky at the top, the ground
/// in the light at the left, and a pillar's shadow in front, dark and blue from the sky.
#[test]
#[ignore = "needs the LLVM backend, the Emscripten SDK and Chrome"]
fn the_ebegine_lights_example_is_drawn_on_a_canvas() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let main =
        std::fs::read_to_string(repo.join("vendor/ebegine/examples/lights/main.ebe")).unwrap();
    // time stands still, as `--still` has it elsewhere: the camera turns with time, and a
    // page that is slow to start would look at the pillars from another side
    assert!(main.contains("still: false, night"));
    let main = main.replace("still: false, night", "still: true, night");
    let dir = project("lights", &main);
    let vendor = |name: &str| {
        format!("{name} = {{ path = '{}' }}\n", repo.join("vendor").join(name).display())
    };
    std::fs::write(
        dir.join("ebe.toml"),
        format!(
            "[package]\nname = \"lights\"\n\n[dependencies]\n{}{}",
            vendor("ebegine"),
            vendor("gfx_core")
        ),
    )
    .unwrap();
    let out = run_in_chrome_with(
        &dir,
        "lights",
        &["--until", "drawing 800x600, 0 errors", "--pixels", "400,12 20,300 100,470"],
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert!(out.contains("15 shadow maps"), "{out}");
    let colors: Vec<Vec<i32>> = out
        .lines()
        .filter_map(|line| line.strip_prefix("pixel ")?.split_once(": "))
        .map(|(_, rgb)| rgb.split(' ').map(|n| n.parse().unwrap()).collect())
        .collect();
    assert_eq!(colors.len(), 3, "{out}");
    let near =
        |color: &[i32], want: [i32; 3]| color.iter().zip(want).all(|(a, b)| (a - b).abs() <= 4);
    assert!(near(&colors[0], [183, 204, 225]), "{out}");
    let (ground, shadow) = (&colors[1], &colors[2]);
    assert!(ground[0] > 90 && ground[1] > 90, "{out}");
    assert!(shadow[0] < 60 && shadow[2] > shadow[0] + 15, "{out}");
}

/// `vendor/ebegine/examples/post` on a page: the scene drawn into half floats with four samples a
/// texel, resolved, and made the picture by the browser's WebGPU in the same eleven
/// passes. The camera and the lamps move, and a busy machine reads the picture later, so
/// the checks are the floor (lit, however far the lamps are: lighter than the corner), a
/// corner (dark, and blue from the shadows' tint) and the sky.
#[test]
#[ignore = "needs the LLVM backend, the Emscripten SDK and Chrome"]
fn the_ebegine_post_example_is_drawn_on_a_canvas() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let main = std::fs::read_to_string(repo.join("vendor/ebegine/examples/post/main.ebe")).unwrap();
    let dir = project("post", &main);
    let vendor = |name: &str| {
        format!("{name} = {{ path = '{}' }}\n", repo.join("vendor").join(name).display())
    };
    std::fs::write(
        dir.join("ebe.toml"),
        format!(
            "[package]\nname = \"post\"\n\n[dependencies]\n{}{}",
            vendor("ebegine"),
            vendor("gfx_core")
        ),
    )
    .unwrap();
    let out = run_in_chrome_with(
        &dir,
        "post",
        &["--until", "drawing 800x600, 0 errors", "--pixels", "400,430 6,6 400,20"],
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert!(out.contains("a scene of 800x600 in 11 passes"), "{out}");
    let colors: Vec<Vec<i32>> = out
        .lines()
        .filter_map(|line| line.strip_prefix("pixel ")?.split_once(": "))
        .map(|(_, rgb)| rgb.split(' ').map(|n| n.parse().unwrap()).collect())
        .collect();
    assert_eq!(colors.len(), 3, "{out}");
    let (floor, corner, sky) = (&colors[0], &colors[1], &colors[2]);
    assert!(corner.iter().all(|&c| c < 45) && corner[2] > corner[0], "{out}");
    assert!((0..3).all(|c| floor[c] > corner[c] + 10), "{out}");
    assert!(sky.iter().all(|&c| c < 60) && sky[2] > sky[0], "{out}");
}

/// `vendor/ebegine/examples/model` on a page: a glTF model that came with the page, its texture
/// decoded there, drawn bent by its bones (the shaders' skinned variants through the
/// browser's WGSL compiler, the bones in a fourth bind group) and unbent, with particles;
/// a small picture read back without waiting, and the passes timed where the browser has
/// timestamp queries. The figures move, so the checks are the walker's green body, the
/// brass statue and the sky.
#[test]
#[ignore = "needs the LLVM backend, the Emscripten SDK and Chrome"]
fn the_ebegine_model_example_is_drawn_on_a_canvas() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let main =
        std::fs::read_to_string(repo.join("vendor/ebegine/examples/model/main.ebe")).unwrap();
    let dir = project("model", &main);
    let vendor = |name: &str| {
        format!("{name} = {{ path = '{}' }}\n", repo.join("vendor").join(name).display())
    };
    std::fs::write(
        dir.join("ebe.toml"),
        format!(
            "[package]\nname = \"model\"\n\n[dependencies]\n{}{}\n[native.emscripten]\nlink_args = [\"--preload-file\", \"assets\"]\n",
            vendor("ebegine"),
            vendor("gfx_core")
        ),
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::copy(
        repo.join("vendor/ebegine/examples/model/assets/greenman.glb"),
        dir.join("assets/greenman.glb"),
    )
    .unwrap();
    let out = run_in_chrome_with(
        &dir,
        "model",
        &["--until", "the GPU has answered", "--pixels", "400,330 170,270 400,20"],
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert!(out.contains("a model of 1 meshes, 12 bones and 4 clips"), "{out}");
    assert!(out.contains("drawing 800x600, 0 errors"), "{out}");
    assert!(out.contains(" draws, 2 skins, "), "{out}");
    let bright: i32 = out
        .lines()
        .find_map(|line| {
            line.strip_prefix("the picture is ")?.strip_suffix("% bright")?.parse().ok()
        })
        .expect("no brightness");
    assert!((40..=60).contains(&bright), "{out}");
    let colors: Vec<Vec<i32>> = out
        .lines()
        .filter_map(|line| line.strip_prefix("pixel ")?.split_once(": "))
        .map(|(_, rgb)| rgb.split(' ').map(|n| n.parse().unwrap()).collect())
        .collect();
    assert_eq!(colors.len(), 3, "{out}");
    let (walker, statue, sky) = (&colors[0], &colors[1], &colors[2]);
    // green, brass, and the blue of the sky
    assert!(walker[1] > walker[0] + 15 && walker[1] > walker[2] + 30, "{out}");
    assert!(statue[0] > statue[2] + 30 && statue[1] > statue[2] + 15, "{out}");
    assert!(sky[2] > sky[0] + 20 && sky[2] > 150, "{out}");
}

// `vendor/ebegine/examples/showcase` on a page, its edges smoothed the way `edges` says (what its
// command line says elsewhere: a page has none), until it has printed what it drew, which
// ends with `drawn` (how many draws it took depends on where the lamps had swung to by
// then, which a page's clock decides), and how many lights lit it: the lamps, the spots
// and the small lights, all sorted into clusters, every shadow asked for drawn into the
// atlas. What the page printed, with the colours of the panel's title bar, the blue wall
// at the far end of the hall and the floor in the light.
fn showcase_on_a_canvas(name: &str, edges: i32, drawn: &str) -> String {
    let until = "30 lights, 0 without their shadows, 0 left out of full clusters";
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let main =
        std::fs::read_to_string(repo.join("vendor/ebegine/examples/showcase/main.ebe")).unwrap();
    assert!(main.contains("golden: None, edges: 0, "));
    let main = main.replace("golden: None, edges: 0, ", &format!("golden: None, edges: {edges}, "));
    let dir = project(name, &main);
    std::fs::copy(repo.join("vendor/ebegine/examples/showcase/hall.ebe"), dir.join("src/hall.ebe"))
        .unwrap();
    // the light the hall keeps, which the program holds as bytes, included from beside the main file
    std::fs::create_dir_all(dir.join("src/assets")).unwrap();
    std::fs::copy(
        repo.join("vendor/ebegine/examples/showcase/assets/hall.probes"),
        dir.join("src/assets/hall.probes"),
    )
    .unwrap();
    let vendor = |name: &str| {
        format!("{name} = {{ path = '{}' }}\n", repo.join("vendor").join(name).display())
    };
    let packages: String =
        ["ebegine", "ebegine_imgui", "imgui", "gfx_core"].iter().map(|name| vendor(name)).collect();
    std::fs::write(
        dir.join("ebe.toml"),
        format!("[package]\nname = \"{name}\"\n\n[dependencies]\n{packages}"),
    )
    .unwrap();
    let out = run_in_chrome_with(
        &dir,
        name,
        &["--size", "1280x720", "--until", until, "--pixels", "150,26 730,240 794,612"],
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert!(out.contains("drawing 1280x720, 0 errors"), "{out}");
    assert!(
        out.lines().any(|line| line.starts_with("tier high: ") && line.ends_with(drawn)),
        "{out}"
    );
    let colors: Vec<Vec<i32>> = out
        .lines()
        .filter_map(|line| line.strip_prefix("pixel ")?.split_once(": "))
        .map(|(_, rgb)| rgb.split(' ').map(|n| n.parse().unwrap()).collect())
        .collect();
    assert_eq!(colors.len(), 3, "{out}");
    let near =
        |color: &[i32], want: [i32; 3]| color.iter().zip(want).all(|(a, b)| (a - b).abs() <= 3);
    assert!(near(&colors[0], [41, 74, 122]), "{out}");
    // through mist that the lamps warm
    assert!(colors[1][2] > colors[1][1] + 10, "{out}");
    assert!(colors[2].iter().all(|&c| c > 100), "{out}");
    out
}

/// `vendor/ebegine/examples/showcase` on a page as it starts there: the hall lit by the sun,
/// three lamps and two spots with their shadows (the sun's three slices a pass each, the
/// twenty sides of the others in the one pass of the atlas) and twenty-four small lights,
/// drawn as light after a prepass, each frame moved by a part of a pixel and joined to the
/// ones before, made a picture with a glow and AgX and sharpened, under the panel of Dear
/// ImGui. Two passes more than the prepass alone. The shadows' edges widen with distance,
/// the small ones are found in a copy of the prepass's depth (`scene seen`, compute work
/// that also makes its smaller levels), the corners the light from all around is kept
/// out of are found there too (`scene ao`, `scene ao settle`), and so are what the floor
/// mirrors of the frame before (`scene ssr`, `scene ssr settle`) and the light that what
/// was lit in it throws back (`scene gi`, `scene gi settle`). The hall's mist is found in
/// two passes of compute work before all of that (`scene mist`, `scene mist gather`).
#[test]
#[ignore = "needs the LLVM backend, the Emscripten SDK and Chrome"]
fn the_ebegine_showcase_is_drawn_on_a_canvas() {
    showcase_on_a_canvas("showcase", 0, " draws from 24 views in 29 passes, 23 shadow maps");
}

/// The showcase on a page with four samples a texel, as a device of the Baseline tier
/// draws it: no prepass, and the samples resolved.
#[test]
#[ignore = "needs the LLVM backend, the Emscripten SDK and Chrome"]
fn the_ebegine_showcase_is_drawn_with_four_samples_on_a_canvas() {
    showcase_on_a_canvas(
        "showcase_samples",
        1,
        " draws from 24 views in 18 passes, 23 shadow maps",
    );
}

/// The showcase on a page with one sample a texel and nothing joined, which the High tier
/// draws after a prepass: depth from 1 at the near plane, normals and motion first, then
/// the colours of what is exactly as deep. Eight passes more than with four samples (the
/// prepass, and the seven that look through what it left), the solid things drawn twice,
/// and the same hall.
#[test]
#[ignore = "needs the LLVM backend, the Emscripten SDK and Chrome"]
fn the_ebegine_showcase_is_drawn_after_a_prepass_on_a_canvas() {
    showcase_on_a_canvas(
        "showcase_prepass",
        2,
        " draws from 24 views in 27 passes, 23 shadow maps",
    );
}

/// `vendor/ebegine_imgui/examples/tools` on a page: Box3D as WebAssembly stepping crates and balls,
/// drawn as the engine's gizmos, under a panel of Dear ImGui drawn through the engine's
/// GPU layer (its font atlas a texture of the page's WebGPU, a texture of the game's beside
/// it), the canvas's events reaching ImGui through its SDL backend. The checks are the sky,
/// the panel's title bar and body, and a dark square of the game's texture in the panel.
#[test]
#[ignore = "needs the LLVM backend, the Emscripten SDK and Chrome"]
fn the_ebegine_tools_example_is_drawn_on_a_canvas() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let main =
        std::fs::read_to_string(repo.join("vendor/ebegine_imgui/examples/tools/main.ebe")).unwrap();
    let dir = project("tools", &main);
    let vendor = |name: &str| {
        format!("{name} = {{ path = '{}' }}\n", repo.join("vendor").join(name).display())
    };
    let packages: String =
        ["ebegine", "ebegine_imgui", "ebegine_box3d", "imgui", "phosphor", "box3d", "gfx_core"]
            .iter()
            .map(|name| vendor(name))
            .collect();
    std::fs::write(
        dir.join("ebe.toml"),
        format!("[package]\nname = \"tools\"\n\n[dependencies]\n{packages}"),
    )
    .unwrap();
    let out = run_in_chrome_with(
        &dir,
        "tools",
        &[
            "--until",
            "19 bodies as 4484 vertices, 3 names, 2 textures",
            "--pixels",
            "796,4 250,30 296,60 40,250",
        ],
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert!(out.contains("drawing 800x600, 0 errors"), "{out}");
    let colors: Vec<Vec<i32>> = out
        .lines()
        .filter_map(|line| line.strip_prefix("pixel ")?.split_once(": "))
        .map(|(_, rgb)| rgb.split(' ').map(|n| n.parse().unwrap()).collect())
        .collect();
    assert_eq!(colors.len(), 4, "{out}");
    let near =
        |color: &[i32], want: [i32; 3]| color.iter().zip(want).all(|(a, b)| (a - b).abs() <= 3);
    assert!(near(&colors[0], [39, 48, 69]), "{out}");
    assert!(near(&colors[1], [41, 74, 122]), "{out}");
    assert!(near(&colors[2], [38, 38, 38]), "{out}");
    assert!(near(&colors[3], [40, 90, 200]), "{out}");
}

/// `vendor/ebegine/examples/torches` on a page: the corridor under its two torches, whose shadows
/// are drawn to cube maps, the fog, and the UI's button in a font that came with the page.
/// The torches flicker, so the floor is told loosely.
#[test]
#[ignore = "needs the LLVM backend, the Emscripten SDK and Chrome"]
fn the_ebegine_torches_example_is_drawn_on_a_canvas() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let main =
        std::fs::read_to_string(repo.join("vendor/ebegine/examples/torches/main.ebe")).unwrap();
    let dir = project("torches", &main);
    let vendor = |name: &str| {
        format!("{name} = {{ path = '{}' }}\n", repo.join("vendor").join(name).display())
    };
    std::fs::write(
        dir.join("ebe.toml"),
        format!(
            "[package]\nname = \"torches\"\n\n[dependencies]\n{}{}\n[native.emscripten]\nlink_args = [\"--preload-file\", \"assets\"]\n",
            vendor("ebegine"),
            vendor("gfx_core")
        ),
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::copy(
        repo.join("vendor/ebegine/examples/torches/assets/DroidSans.ttf"),
        dir.join("assets/DroidSans.ttf"),
    )
    .unwrap();
    let out = run_in_chrome_with(
        &dir,
        "torches",
        &[
            "--size",
            "960x600",
            "--until",
            "116 quads lit by 2 torches, 12 shadow maps, 18 draws",
            "--pixels",
            "950,10 30,30 480,400",
        ],
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert!(out.contains("drawing 960x600, 0 errors"), "{out}");
    let colors: Vec<Vec<i32>> = out
        .lines()
        .filter_map(|line| line.strip_prefix("pixel ")?.split_once(": "))
        .map(|(_, rgb)| rgb.split(' ').map(|n| n.parse().unwrap()).collect())
        .collect();
    assert_eq!(colors.len(), 3, "{out}");
    let near =
        |color: &[i32], want: [i32; 3]| color.iter().zip(want).all(|(a, b)| (a - b).abs() <= 3);
    assert!(near(&colors[0], [20, 20, 29]) && near(&colors[1], [79, 111, 82]), "{out}");
    let floor = &colors[2];
    assert!(floor[0] > 30 && floor[0] < 80 && floor[0] > floor[1] && floor[1] > floor[2], "{out}");
}

/// `vendor/ebegine/examples/sled` on a page: Box3D stepping the race as WebAssembly, and the
/// engine drawing it with the sun's shadows in slices, thousands of trees, snow, a
/// finished picture and the HUD. Snow falls through it, so the colours are told loosely.
#[test]
#[ignore = "needs the LLVM backend, the Emscripten SDK and Chrome"]
fn the_ebegine_sled_example_is_drawn_on_a_canvas() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let source = |name: &str| {
        std::fs::read_to_string(repo.join("vendor/ebegine/examples/sled").join(name)).unwrap()
    };
    let dir = project("sled", &source("main.ebe"));
    std::fs::write(dir.join("src/sim.ebe"), source("sim.ebe")).unwrap();
    std::fs::write(dir.join("src/view.ebe"), source("view.ebe")).unwrap();
    let vendor = |name: &str| {
        format!("{name} = {{ path = '{}' }}\n", repo.join("vendor").join(name).display())
    };
    std::fs::write(
        dir.join("ebe.toml"),
        format!(
            "[package]\nname = \"sled\"\n\n[dependencies]\n{}{}{}\n[native.emscripten]\nlink_args = [\"--preload-file\", \"assets\"]\n",
            vendor("ebegine"),
            vendor("box3d"),
            vendor("gfx_core")
        ),
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::copy(
        repo.join("vendor/ebegine/examples/sled/assets/DroidSans.ttf"),
        dir.join("assets/DroidSans.ttf"),
    )
    .unwrap();
    let out = run_in_chrome_with(
        &dir,
        "sled",
        &[
            "--size",
            "1280x720",
            "--until",
            "drawing 1280x720, 0 errors",
            "--pixels",
            "640,6 12,12 640,560",
        ],
    );
    let _ = std::fs::remove_dir_all(&dir);
    let colors: Vec<Vec<i32>> = out
        .lines()
        .filter_map(|line| line.strip_prefix("pixel ")?.split_once(": "))
        .map(|(_, rgb)| rgb.split(' ').map(|n| n.parse().unwrap()).collect())
        .collect();
    assert_eq!(colors.len(), 3, "{out}");
    let (sky, panel, snow) = (&colors[0], &colors[1], &colors[2]);
    assert!(sky.iter().all(|c| (130..250).contains(c)) && sky[2] >= sky[0], "{out}");
    assert!(panel.iter().all(|c| (50..130).contains(c)), "{out}");
    assert!(snow.iter().all(|c| *c > 140), "{out}");
}

const PAGE: &str = r#"use core::fs;
use ebegine::app::web;
use ebegine::assets::Source;
use ebegine::audio::Mixer;
use sdl3;

fn main() {
    // the files the page brought with it
    let files = Source::resources();
    println("words: {}", files.text("assets/words/hello.txt").unwrap().trim());
    println("listed: {}", files.list("assets/words").len());

    // what the game asks of its page
    let (width, height) = web::size_for(844.0, 390.0, 600.0);
    println("browser {}, a phone's canvas {}x{}", web::in_browser(), width, height);

    // a file in the save directory is there on the next visit
    let dir = web::save_dir().unwrap();
    let path = format("{}/visits.txt", dir);
    let before = match fs::read_to_string(path.as_str()) {
        Ok(text) => text,
        Err(_) => String::from("nothing"),
    };
    println("saved before: {}", before);
    fs::write(path.as_str(), "a visit".bytes()).unwrap();
    web::keep_saves();

    // a sound played while the page goes on, heard or not
    let mut mixer = Mixer::new_or_silent().unwrap();
    let mut samples: Vec<f32> = Vec::new();
    for i in 0..4800 {
        samples.push(if (i / 50) % 2 == 0 { 0.2 } else { -0.2 });
    }
    let beep = mixer.load_samples(samples.as_slice(), 48000, 1).unwrap();
    let voice = mixer.play(beep);
    println("playing: {}", mixer.is_silent() || mixer.is_playing(voice));
    for _ in 0..20 {
        mixer.update(0.016);
        sdl3::delay(16);
    }
    mixer.unload();
    println("done");
}
"#;
