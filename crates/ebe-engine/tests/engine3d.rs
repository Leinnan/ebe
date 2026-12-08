//! `vendor/engine3d`, the 3D runtime on raylib.
//!
//! Programs are compiled from copies in temporary directories, so these tests never touch the
//! packages' `.ebe` directories.

mod common;

use std::path::PathBuf;

use common::Workspace;
use ebe_engine::View;

fn repo(path: &str) -> PathBuf {
    dunce::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)).unwrap()
}

fn manifest(name: &str) -> String {
    format!(
        "[package]\nname = \"{name}\"\n\n[dependencies]\nengine3d = {{ path = '{}' }}\nraylib = {{ path = '{}' }}\n",
        repo("vendor/engine3d").display(),
        repo("vendor/raylib").display()
    )
}

/// The package type-checks with programs that use it. This needs no C compiler and no
/// display.
#[test]
fn the_package_checks_cleanly() {
    for program in [CLOCK, MESHES, LIT, POST, INSTANCED, PARTICLES, SKINNED, SPLIT] {
        let ws = Workspace::with_manifest(&manifest("clock"), &[("src/main.ebe", program)]);
        let engine = ws.engine();
        let problems: Vec<String> = engine
            .diagnostics(View::Disk)
            .iter()
            .flat_map(|(path, diags)| diags.iter().map(move |d| format!("{}: {}", path.display(), d.message)))
            .collect();
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }
}

/// `vendor/engine3d/examples/sled`, the engine's integration example: Box3D, engine3d and raylib together.
fn sled_workspace() -> Workspace {
    let manifest = format!(
        "[package]\nname = \"sled\"\n\n[dependencies]\nbox3d = {{ path = '{}' }}\nengine3d = {{ path = '{}' }}\nraylib = {{ path = '{}' }}\n",
        repo("vendor/box3d").display(),
        repo("vendor/engine3d").display(),
        repo("vendor/raylib").display()
    );
    let files = [
        ("src/main.ebe", include_str!("../../../vendor/engine3d/examples/sled/main.ebe")),
        ("src/sim.ebe", include_str!("../../../vendor/engine3d/examples/sled/sim.ebe")),
        ("src/view.ebe", include_str!("../../../vendor/engine3d/examples/sled/view.ebe")),
    ];
    Workspace::with_manifest(&manifest, &files)
}

#[test]
fn the_sled_example_checks_cleanly() {
    let ws = sled_workspace();
    let engine = ws.engine();
    let problems: Vec<String> = engine
        .diagnostics(View::Disk)
        .iter()
        .flat_map(|(path, diags)| diags.iter().map(move |d| format!("{}: {}", path.display(), d.message)))
        .collect();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The sled race run headless by bots: every sled gets down the mountain without being put
/// back on the road. Builds raylib and Box3D, so it runs on request.
#[test]
#[ignore = "builds raylib and Box3D from source"]
fn the_sled_example_races_headless() {
    let ws = sled_workspace();
    let out = common::run_workspace_with(&ws, &["--simulate", "1600"], "");
    assert_eq!(out.code, 0, "{}\n{}", out.stdout, out.stderr);
    assert_eq!(out.stdout.matches("finished in").count(), 4, "{}", out.stdout);
    assert_eq!(out.stdout.matches(", 0 respawns").count(), 4, "{}", out.stdout);
}

/// The fixed step, the frame clock, interpolation and game states. Builds raylib, so it runs
/// on request: `cargo test -p ebe-engine --test engine3d -- --ignored`.
#[test]
#[ignore = "builds raylib from source; needs the system's windowing libraries"]
fn the_clocks_interpolation_and_states() {
    let ws = Workspace::with_manifest(&manifest("clock"), &[("src/main.ebe", CLOCK)]);
    let out = common::run_workspace(&ws);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(out.stdout, CLOCK_EXPECTED, "{}", out.stderr);
}

const CLOCK_EXPECTED: &str = "ticks 1 1 alpha 0.133\na second of frames 64 ticks, 66 in all\nslow frame 8 ticks, alpha 0.0\ntime 0.274 real 5.048 frames 4 delta 0.25\nlerp 0.0 2.5 10.0\ntransform 1.00 true\nsnap 1.0\nstates [\"->menu\", \"menu>race\", \"race>results\"]\n";

const CLOCK: &str = r#"use core::math3d::{Quat, Transform, Vec3};
use engine3d::{FixedStep, Interpolated, States, Time};

#[copy]
enum Screen {
    Menu,
    Race,
    Results,
}

fn main() {
    let mut step = FixedStep::new(64.0);
    let a = step.advance(1.0 / 60.0);
    let b = step.advance(1.0 / 60.0);
    println("ticks {} {} alpha {:.3}", a, b, step.alpha());
    let mut total = 0;
    for _ in 0..60 {
        total += step.advance(1.0 / 60.0);
    }
    println("a second of frames {} ticks, {} in all", total, step.ticks());
    println("slow frame {} ticks, alpha {:.1}", step.advance(1.0), step.alpha());

    let mut time = Time::new();
    time.update(0.016);
    time.scale = 0.5;
    time.update(0.016);
    time.paused = true;
    time.update(0.016);
    time.paused = false;
    time.scale = 1.0;
    time.update(5.0);
    println("time {:.3} real {:.3} frames {} delta {:.2}", time.elapsed, time.real_elapsed, time.frame, time.delta);

    let mut x = Interpolated::new(0.0f32);
    x.push(10.0);
    println("lerp {} {} {}", x.get(0.0), x.get(0.25), x.get(1.0));
    let mut t = Interpolated::new(Transform::IDENTITY);
    t.push(Transform::from_xyz(2.0, 0.0, 0.0).with_rotation(Quat::from_rotation_y(1.0)));
    let mid = t.get(0.5);
    println("transform {:.2} {}", mid.translation.x, mid.rotation.abs_diff_eq(Quat::from_rotation_y(0.5), 1e-5));
    t.snap(Transform::from_translation(Vec3::Y));
    println("snap {}", t.get(0.3).translation.y);

    let mut states = States::new(Screen::Menu);
    states.set(Screen::Race);
    let mut log = Vec::new();
    for _ in 0..4 {
        while let Some(tr) = states.transition() {
            let from = match tr.from {
                Some(s) => name(s),
                None => "-",
            };
            log.push(format("{}>{}", from, name(tr.to)));
        }
        states.set(Screen::Results);
    }
    println("states {:?}", log);
}

fn name(s: Screen) -> str {
    match s {
        Screen::Menu => "menu",
        Screen::Race => "race",
        Screen::Results => "results",
    }
}
"#;

/// Meshes built in code and split for raylib's 16-bit indices, shader includes, and the
/// camera's projections, which need no window. Builds raylib, so it runs on request.
#[test]
#[ignore = "builds raylib from source; needs the system's windowing libraries"]
fn meshes_shaders_and_cameras() {
    let ws = Workspace::with_manifest(&manifest("meshes"), &[("src/main.ebe", MESHES)]);
    let out = common::run_workspace(&ws);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(out.stdout, MESHES_EXPECTED, "{}", out.stderr);
}

const MESHES_EXPECTED: &str = "grid 25 vertices 32 triangles, normal up true\nbounds -5.0 5.0 0.0\nbig 90601 vertices in 2 parts, 180000 triangles kept true, largest true\nappend 5.0 1.0\ncomposed 4 lines, util once true\nmissing true\ncenter 400.0 300.0\nbehind true\nray 0.000 0.000 -1.000\nfrustum true false\nraylib fovy 57.30 target z 9.0\n";

const MESHES: &str = r##"use core::math3d::{Mat4, Vec2, Vec3};
use engine3d::{Camera, MeshBuilder, ShaderLibrary, Viewport};

fn main() {
    let mut b = MeshBuilder::new();
    b.grid(Vec2::new(10.0, 10.0), 4, 4, |x: f32, z: f32| -> f32 { 0.0 * x * z });
    println("grid {} vertices {} triangles, normal up {}", b.vertex_count(), b.triangle_count(), b.normals[7].abs_diff_eq(Vec3::Y, 1e-6));
    let bb = b.bounds().unwrap();
    println("bounds {} {} {}", bb.min.x, bb.max.z, bb.max.y);

    let mut big = MeshBuilder::new();
    big.grid(Vec2::new(100.0, 100.0), 300, 300, |x: f32, z: f32| -> f32 { (x * 0.1).sin() + (z * 0.1).cos() });
    let parts = big.split(65535);
    let mut tris = 0;
    let mut most = 0;
    for p in parts.iter() {
        tris += p.triangle_count();
        if p.vertex_count() > most {
            most = p.vertex_count();
        }
    }
    println("big {} vertices in {} parts, {} triangles kept {}, largest {}", big.vertex_count(), parts.len(), tris, tris == big.triangle_count(), most <= 65535);

    let mut c = MeshBuilder::new();
    c.append(&b, Mat4::from_translation(Vec3::new(0.0, 5.0, 0.0)));
    println("append {} {}", c.positions[0].y, c.normals[0].y);

    let mut lib = ShaderLibrary::new();
    lib.add("light", "float light() { return 1.0; }\n#include \"util\"");
    lib.add("util", "float util() { return 2.0; }");
    let s = lib.compose("#include \"light\"\n  #include \"util\"\nvoid main() {}").unwrap();
    println("composed {} lines, util once {}", s.lines().count(), s.as_str().split("util()").count() == 2);
    println("missing {}", lib.compose("#include \"nope\"").is_err());

    let cam = Camera::perspective(1.0).looking_at(Vec3::new(0.0, 2.0, 10.0), Vec3::new(0.0, 2.0, 0.0), Vec3::Y);
    let vp = Viewport { x: 0, y: 0, width: 800, height: 600 };
    let center = cam.world_to_screen(Vec3::new(0.0, 2.0, 0.0), vp).unwrap();
    println("center {} {}", center.x, center.y);
    println("behind {}", cam.world_to_screen(Vec3::new(0.0, 2.0, 20.0), vp).is_none());
    let ray = cam.ray_through(Vec2::new(400.0, 300.0), vp);
    println("ray {:.3} {:.3} {:.3}", ray.direction.x, ray.direction.y, ray.direction.z);
    let f = cam.frustum(vp.aspect());
    println("frustum {} {}", f.contains_point(Vec3::new(0.0, 2.0, 0.0)), f.contains_point(Vec3::new(0.0, 2.0, 20.0)));
    let rl = cam.to_raylib();
    println("raylib fovy {:.2} target z {}", rl.fovy, rl.target.z);
}
"##;

/// A lit scene: a sun with shadow cascades, a point light, fog, a sky, and materials with a
/// surface of the game's own. It needs a window, so it is only type-checked here; the
/// examples draw it.
const LIT: &str = r##"use core::math3d::{Mat4, Vec2, Vec3};
use engine3d::{Camera, Fog, MeshBuilder, PbrMaterial, PointLight, Renderer, Viewport};
use raylib;
use raylib::Color;

const STRIPES: str = "
uniform float stripes;
void surface(inout Surface s) {
    s.albedo *= 0.6 + 0.4 * step(0.5, fract(s.position.x * stripes));
}
";

const SWAY: str = "
void displace(inout vec3 position, inout vec3 normal, vec2 uv, vec4 color) {
    position.x += sin(time + position.z) * 0.1 * uv.y;
}
";

fn main() {
    raylib::init_window(960, 540, "lit");
    let mut r = Renderer::new().unwrap();
    r.fog = Fog::distance(Color::rgb(185, 205, 225), 40.0, 140.0);
    r.lights.push(PointLight::new(Vec3::new(4.0, 1.0, 3.0), Color::rgb(255, 120, 40), 30.0, 12.0));
    let striped = r.add_surface(STRIPES).unwrap();
    let swaying = r.add_surface_with_vertex("void surface(inout Surface s) {}", SWAY).unwrap();
    raylib::set_shader_value_f32(r.shader(striped), raylib::shader_location(r.shader(striped), "stripes"), 2.0);
    let mut b = MeshBuilder::new();
    b.grid(Vec2::new(100.0, 100.0), 50, 50, |x: f32, z: f32| -> f32 { (x * 0.1).sin() * (z * 0.1).cos() });
    let ground = b.build();
    let mut s = MeshBuilder::new();
    s.sphere(Vec3::ZERO, 1.0, 16, 32);
    let sphere = s.build();
    let snow = PbrMaterial::new(Color::rgb(235, 240, 250)).with_surface(striped);
    let gold = PbrMaterial::new(Color::rgb(220, 180, 60)).with_metal(1.0, 0.3).with_surface(swaying);
    let camera = Camera::perspective(0.9).looking_at(Vec3::new(-6.0, 5.0, 12.0), Vec3::ZERO, Vec3::Y);
    while !raylib::window_should_close() {
        r.time += raylib::frame_time();
        let viewport = Viewport::full();
        r.prepare(camera, viewport.aspect());
        for c in 0..r.shadow_cascades() {
            r.begin_shadow(c);
            let f = r.shadow_frustum(c);
            if sphere.is_visible(f, Mat4::IDENTITY) {
                r.draw_shadow(&sphere, &gold, Mat4::IDENTITY);
            }
            r.draw_shadow(&ground, &snow, Mat4::IDENTITY);
            r.end_shadow();
        }
        raylib::begin_drawing();
        raylib::clear_background(Color::black());
        camera.begin(viewport);
        r.draw_sky(camera);
        r.draw(&ground, &snow, Mat4::IDENTITY);
        r.draw(&sphere, &gold, Mat4::from_translation(Vec3::Y));
        Camera::end();
        raylib::end_drawing();
    }
    ground.unload();
    sphere.unload();
    r.unload();
    raylib::close_window();
}
"##;

const POST: &str = r##"use core::math3d::{Mat4, Vec2, Vec3};
use engine3d::{Bloom, Camera, MeshBuilder, PbrMaterial, PostProcess, PostSettings, Quality, Renderer, Shadows, Viewport};
use raylib;
use raylib::Color;

fn main() {
    raylib::init_window(960, 540, "post");
    let mut r = Renderer::new().unwrap();
    r.shadows = Shadows::preset(Quality::Medium);
    let mut settings = PostSettings::preset(Quality::High);
    settings.grading.temperature = 0.3;
    settings.grading.contrast = 1.1;
    settings.vignette = 0.4;
    settings.chromatic_aberration = 1.5;
    settings.bloom = Bloom { threshold: 1.0, intensity: 0.4, additive: true, ..Bloom::new() };
    let mut post = PostProcess::new(settings).unwrap();
    let mut b = MeshBuilder::new();
    b.grid(Vec2::new(100.0, 100.0), 50, 50, |x: f32, z: f32| -> f32 { (x * 0.1).sin() * (z * 0.1).cos() });
    let ground = b.build();
    let mut s = MeshBuilder::new();
    s.sphere(Vec3::ZERO, 1.0, 16, 32);
    let sphere = s.build();
    let snow = PbrMaterial::new(Color::rgb(235, 240, 250));
    let lamp = PbrMaterial { emissive: Color::rgb(255, 140, 60), emissive_strength: 8.0, ..PbrMaterial::new(Color::black()) };
    let camera = Camera::perspective(0.9).looking_at(Vec3::new(-2.0, 2.5, 4.0), Vec3::Y, Vec3::Y);
    let mut frames = 0;
    while !raylib::window_should_close() && frames < 3 {
        frames += 1;
        let viewport = Viewport::full();
        r.prepare(camera, viewport.aspect());
        for c in 0..r.shadow_cascades() {
            r.begin_shadow(c);
            r.draw_shadow(&ground, &snow, Mat4::IDENTITY);
            r.end_shadow();
        }
        post.begin(&mut r, viewport);
        camera.begin(post.viewport());
        r.draw_sky(camera);
        r.draw(&ground, &snow, Mat4::IDENTITY);
        r.draw(&sphere, &lamp, Mat4::from_translation(Vec3::Y));
        Camera::end();
        post.end(&mut r);
        raylib::begin_drawing();
        post.draw(viewport);
        raylib::end_drawing();
    }
    println("hdr {}", post.is_hdr());
    ground.unload();
    sphere.unload();
    post.unload();
    r.unload();
    raylib::close_window();
}
"##;

const INSTANCED: &str = r##"use core::math3d::{Mat4, Quat, Vec2, Vec3};
use core::rand::Rng;
use engine3d::{Camera, Fog, InstancedBatch, MeshBuilder, PbrMaterial, Renderer, Viewport};
use raylib;
use raylib::Color;

const WIND: str = "
void displace(inout vec3 position, inout vec3 normal, vec2 uv, vec4 color) {
    position.x += sin(time * 2.0 + position.z * 0.3) * 0.15 * max(position.y - 1.0, 0.0);
}
";

fn tree(rings: u32, segments: u32) -> MeshBuilder {
    let mut b = MeshBuilder::new();
    b.cuboid(Vec3::new(0.0, 0.75, 0.0), Vec3::new(0.25, 1.5, 0.25));
    b.sphere(Vec3::new(0.0, 2.2, 0.0), 1.0, rings, segments);
    b
}

fn main() {
    raylib::init_window(960, 540, "instanced");
    let mut r = Renderer::new().unwrap();
    r.fog = Fog::distance(Color::rgb(185, 205, 225), 60.0, 200.0);
    let windy = r.add_surface_with_vertex("void surface(inout Surface s) {}", WIND).unwrap();
    let mut g = MeshBuilder::new();
    g.grid(Vec2::new(300.0, 300.0), 60, 60, |x: f32, z: f32| -> f32 { 0.0 * x * z });
    let ground = g.build();
    let near = tree(12, 16).build();
    let far = tree(4, 6).build();
    let snow = PbrMaterial::new(Color::rgb(235, 240, 250));
    let leaves = PbrMaterial::new(Color::rgb(40, 110, 50)).with_surface(windy);
    let far_leaves = PbrMaterial::new(Color::rgb(160, 60, 40)).with_surface(windy);
    let mut trees = InstancedBatch::new(near.bounds);
    let mut rng = Rng::new(7);
    for _ in 0..2000 {
        let p = Vec3::new(rng.range_f32(-140.0, 140.0), 0.0, rng.range_f32(-140.0, 140.0));
        let s = Vec3::new(rng.range_f32(0.7, 1.3), rng.range_f32(0.8, 2.0), rng.range_f32(0.7, 1.3));
        let q = Quat::from_rotation_y(rng.range_f32(0.0, 6.28));
        trees.push(Mat4::from_scale_rotation_translation(s, q, p));
    }
    let camera = Camera::perspective(0.9).looking_at(Vec3::new(0.0, 6.0, 30.0), Vec3::new(0.0, 2.0, 0.0), Vec3::Y);
    let mut frame = 0;
    while !raylib::window_should_close() {
        frame += 1;
        r.time += raylib::frame_time();
        let viewport = Viewport::full();
        r.prepare(camera, viewport.aspect());
        for c in 0..r.shadow_cascades() {
            r.begin_shadow(c);
            r.draw_shadow(&ground, &snow, Mat4::IDENTITY);
            r.draw_shadow_instanced(&near, &leaves, &mut trees, 0.0, 40.0);
            r.draw_shadow_instanced(&far, &leaves, &mut trees, 40.0, 1000.0);
            r.end_shadow();
        }
        raylib::begin_drawing();
        raylib::clear_background(Color::black());
        camera.begin(viewport);
        r.draw_sky(camera);
        r.draw(&ground, &snow, Mat4::IDENTITY);
        let a = r.draw_instanced(&near, &leaves, &mut trees, 0.0, 40.0);
        let b = r.draw_instanced(&far, &far_leaves, &mut trees, 40.0, 1000.0);
        // the same mesh drawn on its own after an instanced draw
        r.draw(&near, &leaves, Mat4::from_translation(Vec3::new(2.0, 0.0, 22.0)) * Mat4::from_scale(Vec3::splat(1.5)));
        Camera::end();
        raylib::draw_fps(10, 10);
        raylib::end_drawing();
        if frame == 3 {
            println("near {} far {} of {}", a, b, trees.len());
            break;
        }
    }
    ground.unload();
    near.unload();
    far.unload();
    r.unload();
    raylib::close_window();
}
"##;

const PARTICLES: &str = r##"use core::math3d::{Mat4, Vec2, Vec3};
use engine3d::{Camera, EmitShape, Emitter, Fog, MeshBuilder, ParticleMaterial, ParticleSettings, PbrMaterial, PostProcess, PostSettings, Quality, Renderer, Snowfall, Viewport};
use raylib;
use raylib::Color;

fn main() {
    raylib::init_window(960, 540, "particles");
    let mut r = Renderer::new().unwrap();
    r.fog = Fog::distance(Color::rgb(185, 205, 225), 30.0, 120.0);
    let mut post = PostProcess::new(PostSettings::preset(Quality::High)).unwrap();
    let mut g = MeshBuilder::new();
    g.grid(Vec2::new(200.0, 200.0), 40, 40, |x: f32, z: f32| -> f32 { 0.0 * x * z });
    let ground = g.build();
    let snow_mat = PbrMaterial::new(Color::rgb(235, 240, 250));
    let mut snowfall = Snowfall::new(32000, Vec3::new(40.0, 20.0, 40.0), 1);
    snowfall.wind = Vec3::new(1.0, 0.0, 0.3);
    let mut spray = Emitter::new(ParticleSettings {
            rate: 300.0,
            max: 2000,
            shape: EmitShape::Disc(0.3),
            direction: Vec3::new(0.0, 1.0, 0.6),
            spread: 0.5,
            speed: Vec2::new(3.0, 6.0),
            lifetime: Vec2::new(0.6, 1.2),
            gravity: Vec3::new(0.0, -9.0, 0.0),
            drag: 0.5,
            size: Vec2::new(0.15, 0.4),
            size_jitter: 0.3,
            color_start: Color::rgba(255, 255, 255, 220),
            color_end: Color::rgba(255, 255, 255, 0),
            ..ParticleSettings::new()
        }, 2);
    spray.transform = Mat4::from_translation(Vec3::new(-2.0, 0.0, 0.0));
    let mut sparks = Emitter::new(ParticleSettings {
            rate: 0.0,
            max: 500,
            shape: EmitShape::Sphere(0.2),
            spread: 3.14,
            speed: Vec2::new(2.0, 7.0),
            lifetime: Vec2::new(0.4, 1.0),
            gravity: Vec3::new(0.0, -6.0, 0.0),
            size: Vec2::new(0.12, 0.02),
            color_start: Color::rgb(255, 200, 80),
            color_end: Color::rgba(255, 60, 10, 0),
            intensity: 6.0,
            ..ParticleSettings::new()
        }, 3);
    sparks.transform = Mat4::from_translation(Vec3::new(2.5, 1.5, -1.0));
    let camera = Camera::perspective(0.9).looking_at(Vec3::new(0.0, 2.5, 8.0), Vec3::new(0.0, 1.0, 0.0), Vec3::Y);
    let mut frame = 0;
    let mut since = 1.0;
    while !raylib::window_should_close() {
        frame += 1;
        let dt = 1.0 / 60.0;
        r.time += dt;
        since += dt;
        if since >= 0.5 {
            sparks.burst(150);
            since = 0.0;
        }
        snowfall.update(dt, camera.position());
        spray.update(dt);
        sparks.update(dt);
        let viewport = Viewport::full();
        r.prepare(camera, viewport.aspect());
        for c in 0..r.shadow_cascades() {
            r.begin_shadow(c);
            r.draw_shadow(&ground, &snow_mat, Mat4::IDENTITY);
            r.end_shadow();
        }
        post.begin(&mut r, viewport);
        camera.begin(post.viewport());
        r.draw_sky(camera);
        r.draw(&ground, &snow_mat, Mat4::IDENTITY);
        r.draw_snowfall(&snowfall, &ParticleMaterial::new());
        r.draw_particles(&spray, &ParticleMaterial::new());
        r.draw_particles(&sparks, &ParticleMaterial::glowing());
        Camera::end();
        post.end(&mut r);
        raylib::begin_drawing();
        post.draw(viewport);
        raylib::draw_fps(10, 10);
        raylib::end_drawing();
        if frame == 40 {
            println("flakes {} spray {} sparks {}", snowfall.len(), spray.len(), sparks.len());
            break;
        }
    }
    ground.unload();
    post.unload();
    r.unload();
    raylib::close_window();
}
"##;

/// Three skinned characters: clips crossfading, two-bone IK toward a moving point, and a
/// FABRIK chain under arms turned in their parents' space; lit and in the shadows.
const SKINNED: &str = r##"use core::math3d::{Mat4, Quat, Vec2, Vec3};
use engine3d::{Animator, Camera, MeshBuilder, PbrMaterial, Pose, Renderer, Viewport};
use raylib;
use raylib::Color;

const MODEL: str = "assets/greenman.glb";

fn main() {
    raylib::init_window(960, 540, "skinned");
    let mut r = Renderer::new().unwrap();
    let mut played = raylib::load_model(MODEL).unwrap();
    let mut reaching = raylib::load_model(MODEL).unwrap();
    let mut chained = raylib::load_model(MODEL).unwrap();
    let clips = raylib::load_model_animations(MODEL).unwrap();
    let materials = PbrMaterial::from_model(&played);
    let mut animator = Animator::new(clips.as_slice());
    let idle = animator.find("1_idle").unwrap();
    let walk = animator.find("2_move").unwrap();
    let attack = animator.find("3_attack").unwrap();
    let mut idler = Animator::new(clips.as_slice());
    idler.play(idle, true);
    let mut pose = Pose::new(&played);
    let mut pose2 = Pose::new(&reaching);
    let mut pose3 = Pose::new(&chained);
    let mut g = MeshBuilder::new();
    g.grid(Vec2::new(30.0, 30.0), 10, 10, |x: f32, z: f32| -> f32 { 0.0 * x * z });
    let ground = g.build();
    let snow = PbrMaterial::new(Color::rgb(220, 228, 240));
    let camera = Camera::perspective(0.8).looking_at(Vec3::new(0.0, 2.6, 7.0), Vec3::new(0.0, 1.0, 0.0), Vec3::Y);
    let places = [Mat4::from_translation(Vec3::new(-2.6, 0.0, 0.0)), Mat4::IDENTITY, Mat4::from_translation(Vec3::new(2.6, 0.0, 0.0))];
    let mut frame = 0;
    while !raylib::window_should_close() {
        let dt = raylib::frame_time();
        frame += 1;
        if frame % 90 == 0 {
            let next = match (frame / 90) % 3 {
                0 => idle,
                1 => walk,
                _ => attack,
            };
            animator.crossfade(next, 0.4, next != attack);
        }
        animator.update(dt);
        animator.sample(&mut pose);
        pose.apply(&mut played);

        idler.update(dt);
        idler.sample(&mut pose2);
        let t = raylib::time() as f32;
        let to_model = (places[1] * reaching.transform.to_math3d()).inverse();
        let target = to_model.transform_point3(Vec3::new(0.7 * (t * 1.3).sin(), 1.6, 0.6));
        pose2.two_bone_ik(1, 2, 3, target, pose2.position(2) + Vec3::new(0.0, 0.0, -1.0));
        pose2.apply(&mut reaching);

        pose3.reset(&chained);
        pose3.rotate_local(4, Quat::from_rotation_z(0.6 * (t * 5.0).sin()));
        let chain = [0usize, 1, 2, 3];
        let _ = pose3.fabrik(chain.as_slice(), Vec3::new(0.8 * t.cos(), 1.4, 0.0), 0.01, 12);
        pose3.apply(&mut chained);

        let viewport = Viewport::full();
        r.prepare(camera, viewport.aspect());
        for c in 0..r.shadow_cascades() {
            r.begin_shadow(c);
            r.draw_shadow_model(&played, materials.as_slice(), places[0]);
            r.draw_shadow_model(&reaching, materials.as_slice(), places[1]);
            r.draw_shadow_model(&chained, materials.as_slice(), places[2]);
            r.draw_shadow(&ground, &snow, Mat4::IDENTITY);
            r.end_shadow();
        }
        raylib::begin_drawing();
        raylib::clear_background(Color::black());
        camera.begin(viewport);
        r.draw_sky(camera);
        r.draw(&ground, &snow, Mat4::IDENTITY);
        r.draw_model(&played, materials.as_slice(), places[0]);
        r.draw_model(&reaching, materials.as_slice(), places[1]);
        r.draw_model(&chained, materials.as_slice(), places[2]);
        Camera::end();
        raylib::end_drawing();
    }
    ground.unload();
    r.unload();
    raylib::unload_model_animations(clips);
    raylib::unload_model(played);
    raylib::unload_model(reaching);
    raylib::unload_model(chained);
    raylib::close_window();
}
"##;

/// Four players in split screen, each with shadows, snowfall and a HUD of their own, drawn
/// straight to the screen or through a post-processing chain each.
const SPLIT: &str = r##"use core::math3d::{Mat4, Vec2, Vec3};
use engine3d::{Camera, GpuMesh, Fog, InstancedBatch, MeshBuilder, ParticleMaterial, PbrMaterial, PostProcess, PostSettings, Quality, Renderer, Shadows, Snowfall, Viewport};
use raylib;
use raylib::Color;

fn main(args: Vec<String>) {
    let post_on = args.len() > 1 && args[1].as_str() == "post";
    let players = 4;
    raylib::set_trace_log_level(raylib::LOG_WARNING);
    raylib::init_window(1280, 720, "split");
    let mut r = Renderer::new().unwrap();
    r.shadows = Shadows::preset(Quality::Medium);
    r.fog = Fog::distance(Color::rgb(190, 205, 225), 30.0, 120.0);
    let mut g = MeshBuilder::new();
    g.grid(Vec2::new(200.0, 200.0), 60, 60, |x: f32, z: f32| -> f32 { (x * 0.08).sin() * (z * 0.07).cos() * 1.5 });
    let ground = g.build();
    let mut t = MeshBuilder::new();
    t.cuboid(Vec3::new(0.0, 1.5, 0.0), Vec3::new(0.6, 3.0, 0.6));
    let tree = t.build();
    let mut b = MeshBuilder::new();
    b.sphere(Vec3::ZERO, 1.0, 16, 32);
    let ball = b.build();
    let snow = PbrMaterial::new(Color::rgb(230, 236, 245));
    let bark = PbrMaterial::new(Color::rgb(90, 60, 40));
    let mut red = PbrMaterial::new(Color::rgb(230, 40, 30)).with_metal(0.0, 0.4);
    red.emissive = Color::rgb(255, 80, 40);
    red.emissive_strength = 3.0;
    let mut trees = InstancedBatch::new(tree.bounds);
    for i in 0..400 {
        let a = i as f32 * 2.399;
        let d = 6.0 + (i as f32).sqrt() * 4.0;
        trees.push(Mat4::from_translation(Vec3::new(a.cos() * d, 0.0, a.sin() * d)));
    }
    let mut posts: Vec<PostProcess> = Vec::new();
    let mut flakes: Vec<Snowfall> = Vec::new();
    for i in 0..players {
        posts.push(PostProcess::new(PostSettings::preset(Quality::Medium)).unwrap());
        flakes.push(Snowfall::new(6000, Vec3::new(30.0, 20.0, 30.0), i as u64 + 1));
    }
    let flake = ParticleMaterial::new();
    let mut time = 0.0;
    while !raylib::window_should_close() {
        let dt = 1.0 / 60.0;
        time += dt;
        r.time = time;
        let mut cameras: Vec<Camera> = Vec::new();
        for i in 0..players {
            let a = time * 0.3 + i as f32 * 1.57;
            let eye = Vec3::new(a.cos() * (8.0 + i as f32 * 4.0), 3.0 + i as f32 * 2.0, a.sin() * (8.0 + i as f32 * 4.0));
            cameras.push(Camera::perspective(1.0).looking_at(eye, Vec3::new(0.0, 1.0, 0.0), Vec3::Y));
            flakes[i].update(dt, eye);
        }
        let views = (0..players).map(|i: usize| -> Viewport { Viewport::full().split(i, players).inset(2) }).collect::<Vec<_>>();
        if post_on {
            for i in 0..players {
                let view = views[i];
                r.prepare(cameras[i], view.aspect());
                shadows(&mut r, &ground, &tree, &ball, &snow, &bark, &red, &mut trees);
                posts[i].begin(&mut r, view);
                let inner = posts[i].viewport();
                scene(&mut r, cameras[i], inner, &ground, &ball, &snow, &bark, &red, &mut trees, &flakes[i], flake, &tree);
                posts[i].end(&mut r);
            }
            raylib::begin_drawing();
            raylib::clear_background(Color::rgb(20, 20, 24));
            for i in 0..players {
                posts[i].draw(views[i]);
            }
        } else {
            raylib::begin_drawing();
            raylib::clear_background(Color::rgb(20, 20, 24));
            for i in 0..players {
                let view = views[i];
                r.prepare(cameras[i], view.aspect());
                shadows(&mut r, &ground, &tree, &ball, &snow, &bark, &red, &mut trees);
                scene(&mut r, cameras[i], view, &ground, &ball, &snow, &bark, &red, &mut trees, &flakes[i], flake, &tree);
            }
        }
        for i in 0..players {
            views[i].begin_2d();
            raylib::draw_rectangle(-10, -10, 2000, 50, Color::rgba(0, 0, 0, 120));
            raylib::draw_text(format("player {}", i + 1).as_str(), 10, 8, 24, Color::white());
            raylib::draw_circle(views[i].width, views[i].height, 60.0, Color::gold());
            Viewport::end_2d();
        }
        raylib::draw_fps(600, 350);
        raylib::end_drawing();
    }
    r.unload();
    raylib::close_window();
}

fn shadows(r: &mut Renderer, ground: &GpuMesh, tree: &GpuMesh, ball: &GpuMesh, snow: &PbrMaterial, bark: &PbrMaterial, red: &PbrMaterial, trees: &mut InstancedBatch) {
    for c in 0..r.shadow_cascades() {
        r.begin_shadow(c);
        r.draw_shadow(ground, snow, Mat4::IDENTITY);
        r.draw_shadow(ball, red, Mat4::from_translation(Vec3::new(0.0, 1.5, 0.0)));
        r.draw_shadow_instanced(tree, bark, trees, 0.0, 200.0);
        r.end_shadow();
    }
}

fn scene(r: &mut Renderer, camera: Camera, view: Viewport, ground: &GpuMesh, ball: &GpuMesh, snow: &PbrMaterial, bark: &PbrMaterial, red: &PbrMaterial, trees: &mut InstancedBatch, flakes: &Snowfall, flake: ParticleMaterial, tree: &GpuMesh) {
    camera.begin(view);
    r.draw_sky(camera);
    r.draw(ground, snow, Mat4::IDENTITY);
    r.draw(ball, red, Mat4::from_translation(Vec3::new(0.0, 1.5, 0.0)));
    r.draw_instanced(tree, bark, trees, 0.0, 200.0);
    r.draw_snowfall(flakes, &flake);
    Camera::end();
}
"##;
