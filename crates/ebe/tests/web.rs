//! Programs built for the browser (`--target wasm32-emscripten`) and run under node.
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
    let builds: Vec<_> = std::fs::read_dir(Path::new(&dir).join(".ebe/builds")).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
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
    let sdl3 = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/sdl3").canonicalize().unwrap();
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
    std::fs::write(dir.join("ebe.toml"), format!("[package]\nname = \"sdl\"\n\n[dependencies]\nsdl3 = {{ path = '{}' }}\n", sdl3.display())).unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_ebe")).args(["build", "--target", "wasm32-emscripten"]).current_dir(&dir).output().unwrap();
    assert!(build.status.success(), "{}{}", String::from_utf8_lossy(&build.stdout), String::from_utf8_lossy(&build.stderr));
    let run = Command::new(node()).arg(dir.join(".ebe/web/dev/sdl.js")).current_dir(&dir).output().unwrap();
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
    let box3d = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/box3d").canonicalize().unwrap();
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
    std::fs::write(dir.join("ebe.toml"), format!("[package]\nname = \"physics\"\n\n[dependencies]\nbox3d = {{ path = '{}' }}\n", box3d.display())).unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_ebe")).args(["build", "--target", "wasm32-emscripten"]).current_dir(&dir).output().unwrap();
    assert!(build.status.success(), "{}{}", String::from_utf8_lossy(&build.stdout), String::from_utf8_lossy(&build.stderr));
    let run = Command::new(node()).arg(dir.join(".ebe/web/dev/physics.js")).current_dir(&dir).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(String::from_utf8_lossy(&run.stdout), "1 worker, rest 0.50, ghost fell true, hits 2 at 1.00\n16 116\n");
}

#[test]
#[ignore = "needs the LLVM backend and the Emscripten SDK"]
fn the_page_has_the_name_and_icon_of_metadata() {
    let dir = project("titled", "use core::app;\nfn main() {\n    println(\"{}\", app::name());\n}\n");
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
