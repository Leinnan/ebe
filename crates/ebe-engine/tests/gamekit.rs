//! `vendor/gamekit`, the pieces a small game on raylib needs, `vendor/gamekit/examples/torches` and
//! `vendor/gamekit/examples/hud`.
//!
//! Programs are compiled from copies in temporary directories, so these tests never touch the
//! packages' or the example's `.ebe` directories.

mod common;

use std::path::PathBuf;

use common::Workspace;
use ebe_engine::View;

fn repo(path: &str) -> PathBuf {
    dunce::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)).unwrap()
}

fn manifest(name: &str) -> String {
    format!(
        "[package]\nname = \"{name}\"\n\n[dependencies]\nraylib = {{ path = '{}' }}\ngamekit = {{ path = '{}' }}\n",
        repo("vendor/raylib").display(),
        repo("vendor/gamekit").display()
    )
}

fn problems(ws: &Workspace) -> Vec<String> {
    let engine = ws.engine();
    let diagnostics = engine.diagnostics(View::Disk);
    diagnostics
        .iter()
        .flat_map(|(path, diags)| {
            diags.iter().map(move |d| format!("{}: {:?}: {}", path.display(), d.severity, d.message))
        })
        .collect()
}

/// The package and the example type-check. This needs no C compiler and no display.
#[test]
fn the_package_and_the_example_check_cleanly() {
    let main = std::fs::read_to_string(repo("vendor/gamekit/examples/torches/main.ebe")).unwrap();
    let ws = Workspace::with_manifest(&manifest("torches"), &[("src/main.ebe", &main)]);
    let problems = problems(&ws);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// `vendor/gamekit/examples/hud` type-checks: shapes, layout, a grid menu, a minimap and the mixer.
#[test]
fn the_hud_example_checks_cleanly() {
    let main = std::fs::read_to_string(repo("vendor/gamekit/examples/hud/main.ebe")).unwrap();
    let sounds = std::fs::read_to_string(repo("vendor/gamekit/examples/hud/sounds.ebe")).unwrap();
    let ws = Workspace::with_manifest(&manifest("hud"), &[("src/main.ebe", &main), ("src/sounds.ebe", &sounds)]);
    let problems = problems(&ws);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Easing, tweens, timers, atlases and batched quads, which need no window. Builds raylib, so
/// it runs on request: `cargo test -p ebe-engine --test gamekit -- --ignored`.
#[test]
#[ignore = "builds raylib from source; needs the system's windowing libraries"]
fn tweens_timers_atlases_and_quads() {
    let main = r#"
use gamekit::{Animation, Atlas, Ease, QuadBatch, Timer, Tween};
use raylib::{Color, Quaternion, Vector2, Vector3};

fn main() {
    println("{} {} {}", Ease::Linear.apply(0.25), Ease::QuadIn.apply(0.5), Ease::QuadOut.apply(0.5));
    println("{} {} {}", Ease::QuadInOut.apply(0.0), Ease::CubicOut.apply(1.0), Ease::BounceOut.apply(1.0));
    println("{} {}", Ease::QuadIn.apply(-1.0), Ease::QuadIn.apply(2.0));

    let mut t = Tween::new(0.0f32, 10.0, 2.0, Ease::Linear);
    println("{} {} {}", t.update(0.5), t.update(0.5), t.is_done());
    println("{} {}", t.update(5.0), t.is_done());
    t.retarget(0.0, 1.0, Ease::Linear);
    println("{} {}", t.update(0.5), t.from);
    let mut c = Tween::new(Color::rgb(0, 0, 0), Color::rgb(200, 100, 50), 1.0, Ease::Linear);
    let half = c.update(0.5);
    println("{} {} {}", half.r, half.g, half.b);
    let mut v = Tween::new(Vector3::zero(), Vector3::new(2.0, 4.0, 6.0), 1.0, Ease::Linear);
    println("{}", v.update(0.25).y);

    let mut once = Timer::once(1.0);
    println("{} {} {} {}", once.update(0.6), once.update(0.6), once.update(5.0), once.is_finished());
    let mut every = Timer::every(0.1);
    println("{} {}", every.update(0.05), every.update(0.36));

    let atlas = Atlas::grid(16, 16, 49, 22);
    let r = atlas.source(50);
    println("{} {} {} {}", r.x, r.y, r.width, r.height);
    let fire = Atlas::grid(58, 72, 3, 2);
    let f = fire.source(4);
    println("{} {}", f.x, f.y);
    let uv = Atlas::grid(16, 16, 4, 1).uv(1);
    println("{}", uv.x > 0.25 && uv.x < 0.2502 && uv.width < 0.25);
    let mut anim = Animation::starting_at(0, 5, 3);
    anim.step();
    let at4 = anim.frame();
    anim.step();
    println("{} {}", at4, anim.frame());

    let mut batch = QuadBatch::new();
    batch.push(Vector3::zero(), Quaternion::identity(), Vector2::one(), atlas.uv(0), Color::white());
    batch.push(Vector3::one(), Quaternion::from_rotation_x(-f32::FRAC_PI_2), Vector2::one(), atlas.uv(1), Color::white());
    println("{}", batch.len());
}
"#;
    let ws = Workspace::with_manifest(&manifest("logic"), &[("src/main.ebe", main)]);
    let out = common::run_workspace(&ws);
    assert_eq!(
        out.stdout,
        "0.25 0.25 0.75\n\
         0.0 1.0 1.0\n\
         0.0 1.0\n\
         2.5 5.0 false\n\
         10.0 true\n\
         5.0 10.0\n\
         100 50 25\n\
         1.0\n\
         0 1 0 true\n\
         0 4\n\
         16.0 16.0 16.0 16.0\n\
         58.0 72.0\n\
         true\n\
         4 0\n\
         2\n",
        "stderr: {}",
        out.stderr
    );
}

/// Delayed tweens, the new curves, timed clips, screen shake, meters and popups, without a
/// window. Builds raylib: `cargo test -p ebe-engine --test gamekit -- --ignored`.
#[test]
#[ignore = "builds raylib from source; needs the system's windowing libraries"]
fn clips_shake_meters_and_popups() {
    let main = r#"
use gamekit::{Anchor, Clip, Ease, Meter, Popups, Shake, Tween};
use raylib::{Camera3D, Color, Vector2, Vector3};

fn main() {
    println("{} {} {}", Ease::BackIn.apply(0.0), Ease::BackIn.apply(1.0), Ease::BackIn.apply(0.3) < 0.0);
    println("{} {} {}", Ease::ExpoOut.apply(0.0), Ease::ExpoOut.apply(1.0), Ease::ExpoOut.apply(0.5) > 0.96);

    let mut d = Tween::new(0.0f32, 10.0, 1.0, Ease::Linear).after(0.5);
    println("{} {} {}", d.update(0.25), d.is_waiting(), d.is_done());
    println("{} {}", d.update(0.75), d.is_waiting());
    println("{} {}", d.update(1.0), d.is_done());
    d.restart();
    println("{} {}", d.value(), d.is_waiting());
    d.finish();
    println("{} {}", d.value(), d.is_done());

    let mut once = Clip::once(10, 4, 10.0);
    once.update(0.15);
    let a = once.frame();
    once.update(1.0);
    println("{} {} {}", a, once.frame(), once.is_done());
    let mut looping = Clip::looping(0, 5, 10.0).starting_at(3);
    looping.update(0.25);
    println("{} {}", looping.frame(), looping.is_done());

    let mut shake = Shake::new(0.2, 0.01);
    println("{} {}", shake.is_still(), shake.offset().x);
    shake.add(0.7);
    shake.add(0.7);
    println("{} {}", shake.trauma, shake.strength());
    shake.update(0.25);
    println("{} {}", shake.trauma, shake.offset().length() <= 0.2 * 0.25 + 0.0001);
    let cam = Camera3D { position: Vector3::new(0.0, 5.0, -5.0), target: Vector3::zero(), up: Vector3::y_axis(), fovy: 45.0, projection: 0 };
    let moved = shake.apply(cam);
    let d1 = moved.target - cam.target;
    let d2 = moved.position - cam.position;
    println("{}", (d1 - d2).length() < 0.0001);
    shake.update(1.0);
    println("{}", shake.is_still());

    let mut m = Meter::new(1.0);
    m.set(0.5);
    println("{} {} {}", m.shown, m.ghost, m.is_settled());
    m.update(0.25);
    println("{} {}", m.ghost, m.is_settled());
    m.update(1.0);
    println("{} {}", m.ghost, m.is_settled());
    m.set(1.0);
    m.update(0.05);
    println("{} {}", m.shown > 0.5 && m.shown < 1.0, m.ghost == m.shown);
    m.update(2.0);
    println("{}", m.shown);

    let mut p = Popups::new(20.0);
    p.push(Anchor::Screen(Vector2::new(10.0, 10.0)), "-1", Color::red());
    p.push_big(Anchor::World(Vector3::zero()), "-8", Color::red());
    p.update(0.1);
    let first = &p.items[0];
    println("{} {} {}", p.len(), first.scale() > 1.0, first.alpha());
    println("{} {}", first.offset(80.0).y < 0.0, first.drift != p.items[1].drift);
    p.update(0.5);
    println("{}", p.items[0].alpha());
    p.update(1.0);
    println("{}", p.len());
}
"#;
    let ws = Workspace::with_manifest(&manifest("effects"), &[("src/main.ebe", main)]);
    let out = common::run_workspace(&ws);
    assert_eq!(
        out.stdout,
        "0.0 1.0 true\n\
         0.0 1.0 true\n\
         0.0 true false\n\
         5.0 false\n\
         10.0 true\n\
         0.0 true\n\
         10.0 true\n\
         11 13 true\n\
         0 false\n\
         true 0.0\n\
         1.0 1.0\n\
         0.5 true\n\
         true\n\
         true\n\
         0.5 1.0 false\n\
         0.85 false\n\
         0.5 true\n\
         true true\n\
         1.0\n\
         2 true 1.0\n\
         true true\n\
         1.0\n\
         0\n",
        "stderr: {}",
        out.stderr
    );
}
