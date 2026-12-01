//! The Box3D package (`vendor/box3d`).

mod common;
mod c_bindings;

use std::collections::BTreeSet;
use std::path::PathBuf;

use c_bindings::{Config, Inline, dump};

fn repo(path: &str) -> PathBuf {
    dunce::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)).unwrap()
}

fn read(path: &str) -> String {
    std::fs::read_to_string(repo(path)).unwrap().replace("\r\n", "\n")
}

/// The headers the API description, the inline functions' C file and the layout check
/// include.
const INCLUDES: &[&str] = &["box3d/box3d.h", "box3d/constants.h"];

/// How Box3D's API becomes `vendor/box3d`.
fn config() -> Config<'static> {
    Config {
        package: "box3d",
        title: "Box3D 0.1.0",
        renames: &[("b3_", ""), ("B3_", "")],
        test: "box3d",
        screaming: true,
        inline: Some(Inline { prefix: "ebe_", includes: INCLUDES }),
        ..Default::default()
    }
}

fn bindings() -> c_bindings::Bindings {
    c_bindings::generate(&read("vendor/box3d/native/api/box3d_api.json"), &config())
}

/// `src/sys/ffi.ebe`, `src/enums.ebe` and `native/shim/inline.c` are what the generator
/// makes of `native/api/box3d_api.json`. With `UPDATE_EXPECT` set, the files are rewritten
/// instead.
#[test]
fn the_bindings_are_generated_from_the_api_description() {
    let bindings = bindings();
    let files = [
        ("vendor/box3d/src/sys/ffi.ebe", &bindings.ffi),
        ("vendor/box3d/src/enums.ebe", &bindings.enums),
        ("vendor/box3d/native/shim/inline.c", bindings.inline.as_ref().unwrap()),
    ];
    for (path, text) in files {
        if std::env::var_os("UPDATE_EXPECT").is_some() {
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
            continue;
        }
        assert!(read(path) == *text, "{path} is out of date: run `UPDATE_EXPECT=1 cargo test -p ebe-engine --test box3d`");
    }
}

/// The functions the headers declare with `B3_API`, or define with `B3_INLINE`,
/// `B3_FORCE_INLINE` or `B3_ID_INLINE`.
fn header_functions() -> Vec<(String, String)> {
    let dir = repo("vendor/box3d/native/box3d/include/box3d");
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
    files.sort();
    let mut out = Vec::new();
    for file in files {
        let header = file.file_name().unwrap().to_string_lossy().to_string();
        let text = std::fs::read_to_string(&file).unwrap();
        for line in text.lines().map(str::trim_start) {
            let Some(rest) = ["B3_API ", "B3_INLINE ", "B3_FORCE_INLINE ", "B3_ID_INLINE "].iter().find_map(|m| line.strip_prefix(m)) else {
                continue;
            };
            let Some(open) = rest.find('(') else { continue };
            let name: String = rest[..open].trim_end().chars().rev().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            let name: String = name.chars().rev().collect();
            if name.starts_with("b3") {
                out.push((name, header.clone()));
            }
        }
    }
    out
}

/// Every function of the headers is declared, or left out for a reason the bindings give.
#[test]
fn the_bindings_declare_every_function_of_the_headers() {
    let bindings = bindings();
    let header = header_functions();
    assert!(header.len() > 400, "{}", header.len());
    let skipped: BTreeSet<&str> = bindings.skipped.iter().map(|(n, _)| n.as_str()).collect();
    let missing: Vec<String> = header
        .iter()
        .filter(|(name, _)| !bindings.functions.contains(name) && !skipped.contains(name.as_str()))
        .map(|(name, file)| format!("{name} ({file})"))
        .collect();
    assert!(missing.is_empty(), "declared in the headers but not bound: {missing:?}");
    let declared: BTreeSet<&str> = header.iter().map(|(n, _)| n.as_str()).collect();
    let extra: Vec<&String> = bindings.functions.iter().filter(|n| !declared.contains(n.as_str())).collect();
    assert!(extra.is_empty(), "bound but not declared in a header: {extra:?}");
    assert!(bindings.skipped.len() < 10, "{:?}", bindings.skipped);
}

/// Box3D's macros that are no constants of its API: what depends on the length unit, which
/// a program sets (`b3SetLengthUnitsPerMeter`), and what depends on how it is compiled.
const PLATFORM_MACROS: &[&str] = &[
    "B3_HUGE", "B3_LINEAR_SLOP", "B3_MIN_CAPSULE_LENGTH", "B3_OVERLAP_SLOP", "B3_SPECULATIVE_DISTANCE",
    "B3_MESH_REST_OFFSET", "B3_CONTACT_RECYCLE_DISTANCE", "B3_MAX_AABB_MARGIN", "B3_ENABLE_VALIDATION",
];

/// Writes `native/api/box3d_api.json` from the headers. Needs clang, and runs on macOS when
/// Box3D is updated: `EBE_DUMP_BOX3D_API=1 cargo test -p ebe-engine --test box3d dump_api -- --ignored`.
#[test]
#[ignore = "describes Box3D's headers anew, with clang"]
fn dump_api() {
    if std::env::var_os("EBE_DUMP_BOX3D_API").is_none() {
        return;
    }
    let scratch = std::env::temp_dir().join(format!("ebe-box3d-dump-{}", std::process::id()));
    let include = repo("vendor/box3d/native/box3d/include");
    let lib = dump::Library {
        includes: INCLUDES,
        search: vec![include.clone()],
        headers: include.join("box3d"),
        prefixes: &["b3", "B3_"],
        platform: PLATFORM_MACROS,
        prologue: "",
        marker: "B3_",
    };
    let json = dump::dump(&lib, &scratch);
    let dir = repo("vendor/box3d/native").join("api");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("box3d_api.json"), json).unwrap();
    let _ = std::fs::remove_dir_all(&scratch);
}

/// A manifest for a program that depends on the named packages of `vendor/`.
fn manifest(name: &str, packages: &[&str]) -> String {
    let mut text = format!("[package]\nname = \"{name}\"\n\n[dependencies]\n");
    for package in packages {
        text.push_str(&format!("{package} = {{ path = '{}' }}\n", repo(&format!("vendor/{package}")).display()));
    }
    text
}

/// A C program that prints the size and alignment of every struct the bindings lay out, and
/// the offset of every field.
fn layout_in_c(bindings: &c_bindings::Bindings) -> String {
    let mut c = String::from("#include <stdio.h>\n#include <stddef.h>\n");
    for include in INCLUDES {
        c.push_str(&format!("#include <{include}>\n"));
    }
    c.push_str("int main(void) {\n");
    for s in &bindings.structs {
        c.push_str(&format!("    printf(\"{0} %zu %zu\\n\", sizeof({0}), _Alignof({0}));\n", s.name));
        for (field, _, member) in &s.fields {
            c.push_str(&format!("    printf(\"{0}.{field} %zu\\n\", offsetof({0}, {member}));\n", s.name));
        }
    }
    c.push_str("    return 0;\n}\n");
    c
}

/// The same, as Ebe sees the declarations in `sys/ffi.ebe`.
fn layout_in_ebe(bindings: &c_bindings::Bindings) -> String {
    let mut e = String::from("use core::alloc;\nuse box3d::sys;\n\nfn main() {\n    unchecked {\n");
    for s in &bindings.structs {
        e.push_str(&format!("        println(\"{0} {{}} {{}}\", size_of::<sys::{0}>(), align_of::<sys::{0}>());\n", s.name));
        if s.fields.is_empty() {
            continue;
        }
        e.push_str(&format!("        let p = alloc::<sys::{}>(1);\n", s.name));
        for (field, ty, _) in &s.fields {
            e.push_str(&format!("        println(\"{0}.{field} {{}}\", (&(*p).{field}) as *{ty} as usize - p as usize);\n", s.name));
        }
    }
    e.push_str("    }\n}\n");
    e
}

/// Every struct in `sys/ffi.ebe` has the size, the alignment and the field offsets the C
/// compiler gives it. Builds Box3D, so it runs on request:
/// `cargo test -p ebe-engine --test box3d -- --ignored`.
#[test]
#[ignore = "builds Box3D from source"]
fn the_structs_are_laid_out_as_in_c() {
    let bindings = bindings();
    let dir = std::env::temp_dir().join(format!("ebe-box3d-layout-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("layout.c");
    let exe = dir.join(format!("layout{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&source, layout_in_c(&bindings)).unwrap();
    let compiler = if cfg!(windows) { "clang" } else { "cc" };
    let out = std::process::Command::new(compiler)
        .arg("-I")
        .arg(repo("vendor/box3d/native/box3d/include"))
        .arg(&source)
        .arg("-o")
        .arg(&exe)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let c = std::process::Command::new(&exe).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let c = String::from_utf8_lossy(&c.stdout).replace("\r\n", "\n");

    let ws = common::Workspace::with_manifest(&manifest("layout", &["box3d"]), &[("src/main.ebe", &layout_in_ebe(&bindings))]);
    let ebe = common::run_workspace(&ws);
    assert_eq!(ebe.code, 0, "{}", ebe.stderr);
    let mismatches: Vec<String> =
        c.lines().zip(ebe.stdout.lines()).filter(|(a, b)| a != b).map(|(a, b)| format!("C: {a}   Ebe: {b}")).collect();
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    assert_eq!(c.lines().count(), ebe.stdout.lines().count());
}

/// The manifest lists every C file of Box3D's `src/`, and only files that are there.
#[test]
fn the_manifest_lists_every_source() {
    let manifest = read("vendor/box3d/ebe.toml");
    let listed: BTreeSet<String> = manifest
        .lines()
        .filter_map(|line| line.trim().strip_prefix('"').and_then(|l| l.split('"').next()))
        .filter(|source| source.ends_with(".c"))
        .map(str::to_string)
        .collect();
    for source in &listed {
        assert!(repo("vendor/box3d").join(source).is_file(), "vendor/box3d lists {source}");
    }
    let dir = repo("vendor/box3d/native/box3d/src");
    for entry in std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()) {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.ends_with(".c") {
            assert!(listed.contains(&format!("native/box3d/src/{name}")), "vendor/box3d does not list {name}");
        }
    }
}

/// A program that uses the safe API: bodies at rest, the custom filter and pre-solve
/// callbacks, contact, sensor and move events, queries, debug drawing, every kind of geometry
/// and joint, steps on a pool of four threads giving what one thread gives, and a recording
/// that replays. Builds Box3D, so it runs on request:
/// `cargo test -p ebe-engine --test box3d -- --ignored`.
#[test]
#[ignore = "builds Box3D from source"]
fn a_program_uses_the_safe_api() {
    let ws = common::Workspace::with_manifest(&manifest("physics", &["box3d"]), &[("src/main.ebe", PROGRAM)]);
    let out = common::run_workspace(&ws);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(out.stdout, EXPECTED, "{}", out.stderr);
}

const EXPECTED: &str = "rest 0.50\nghost fell through true\ntouches true, sensed true, moved true\npre-solve true\ncontacts 1\nclosest 1.00 true\nall 2 true\noverlaps 1\nshape cast 1.00\ndrawn 5 shapes, edges true, spheres 2\nhull volume 0.167, shapes [3, 3, 4, 2, 1, 0], on the level 6\njoints [5, 1, 3, 9, 10, 2, 0, 11, 4, 6, 12, 7, 8], on a 13, revolute true\nmotor speed 2.0\nworkers 4\npyramid 21 boxes, the same on 1 and 4 threads: true\nrecorded true, replays true\nplayed 60 of 60 frames, diverged false\n";

const PROGRAM: &str = r#"use core::sync::Atomic;
use box3d;
use box3d::{BodyDef, DebugDraw, DrawOptions, QueryFilter, ShapeDef, Vec3, World, WorldDef};

static PRE_SOLVES: Atomic<i32> = Atomic::new(0);

fn step(world: World, steps: i32) {
    for _ in 0..steps {
        world.step(1.0 / 60.0, 4);
    }
}

fn ground(world: World) -> box3d::Shape {
    let body = world.create_body(&BodyDef::fixed(Vec3::new(0.0, -1.0, 0.0)));
    body.add_box(&ShapeDef::new(), Vec3::new(20.0, 1.0, 20.0))
}

/// A pyramid of boxes falling over: the transforms of its boxes after two seconds.
fn pyramid(workers: u32) -> Vec<box3d::Transform> {
    let mut def = WorldDef::new();
    def.workers = workers;
    let world = World::new(&def).unwrap();
    ground(world);
    let mut bodies = Vec::new();
    for row in 0..6 {
        for i in 0..(6 - row) {
            let x = (i as f32) * 1.05 - (6 - row) as f32 * 0.5 + 0.3;
            let body = world.create_body(&BodyDef::dynamic(Vec3::new(x, 0.5 + row as f32 * 1.0, (row as f32) * 0.1)));
            body.add_box(&ShapeDef::new(), Vec3::splat(0.5));
            bodies.push(body);
        }
    }
    if workers > 1 {
        println("workers {}", world.workers());
    }
    step(world, 120);
    let mut out = Vec::new();
    for b in bodies.iter() {
        out.push(b.transform());
    }
    world.destroy();
    out
}

struct Counter {
    segments: i32,
    spheres: i32,
    shapes: i32,
}

impl DebugDraw for Counter {
    fn segment(&mut self, _p1: Vec3, _p2: Vec3, _color: u32) {
        self.segments += 1;
    }

    fn sphere(&mut self, _center: Vec3, _radius: f32, _color: u32, _alpha: f32) {
        self.spheres += 1;
    }

    fn shape(&mut self, shape: box3d::Shape, transform: box3d::Transform, color: u32) {
        self.shapes += 1;
        box3d::draw_shape(self, shape, transform, color);
    }
}

fn main() {
    let world = World::new(&WorldDef::new()).unwrap();
    let floor = ground(world);

    // a box falls and comes to rest on the ground
    let crate_body = world.create_body(&BodyDef::dynamic(Vec3::new(0.0, 4.0, 0.0)));
    let mut crate_def = ShapeDef::new();
    crate_def.enable_contact_events = true;
    crate_def.enable_pre_solve_events = true;
    let crate_shape = crate_body.add_box(&crate_def, Vec3::splat(0.5));
    world.set_pre_solve(|_a, _b, _point, _normal| {
            PRE_SOLVES.fetch_add(1);
            true
        });

    // a sphere that the custom filter lets fall through everything
    let ghost = world.create_body(&BodyDef::dynamic(Vec3::new(3.0, 2.0, 0.0)));
    let mut ghost_def = ShapeDef::new();
    ghost_def.enable_custom_filtering = true;
    ghost_def.user_data = 7;
    ghost.add_sphere(&ghost_def, box3d::Sphere::new(Vec3::zero(), 0.5));
    world.set_custom_filter(|a, b| a.user_data() != 7 && b.user_data() != 7);

    // a sensor in the path of a falling ball
    let sensor_body = world.create_body(&BodyDef::fixed(Vec3::new(-3.0, 2.0, 0.0)));
    let mut sensor_def = ShapeDef::new();
    sensor_def.is_sensor = true;
    sensor_def.enable_sensor_events = true;
    sensor_body.add_box(&sensor_def, Vec3::splat(1.0));
    let ball = world.create_body(&BodyDef::dynamic(Vec3::new(-3.0, 6.0, 0.0)));
    let mut ball_def = ShapeDef::new();
    ball_def.enable_sensor_events = true;
    ball.add_sphere(&ball_def, box3d::Sphere::new(Vec3::zero(), 0.25));

    let mut touches = 0;
    let mut sensed = 0;
    let mut moves = 0;
    for _ in 0..120 {
        world.step(1.0 / 60.0, 4);
        touches += world.contact_events().begin.len();
        sensed += world.sensor_events().begin.len();
        moves += world.body_moves().len();
    }
    println("rest {:.2}", crate_body.position().y);
    println("ghost fell through {}", ghost.position().y < -5.0);
    println("touches {}, sensed {}, moved {}", touches > 0, sensed > 0, moves > 0);
    println("pre-solve {}", PRE_SOLVES.load() > 0);
    println("contacts {}", crate_body.contacts().len());

    // queries
    let hit = world.cast_ray_closest(Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, -20.0, 0.0), QueryFilter::new()).unwrap();
    println("closest {:.2} {}", hit.point.y, hit.shape == crate_shape);
    let all = world.cast_ray_all(Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, -20.0, 0.0), QueryFilter::new());
    println("all {} {}", all.len(), all[1].shape == floor);
    let mut found = 0;
    let slot = &mut found;
    world.overlap_aabb(box3d::AABB::around(Vec3::new(0.0, 0.5, 0.0), Vec3::splat(0.1)), QueryFilter::new(), |_shape| {
            *slot += 1;
            true
        });
    println("overlaps {}", found);
    let mut cast = 0.0;
    let into = &mut cast;
    world.cast_shape(&box3d::ShapeProxy::sphere(Vec3::zero(), 0.25), Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, -20.0, 0.0), QueryFilter::new(), |hit| {
            *into = hit.point.y;
            hit.fraction
        });
    println("shape cast {:.2}", cast);

    // debug drawing
    let mut counter = Counter { segments: 0, spheres: 0, shapes: 0 };
    world.draw(&mut counter, &DrawOptions::new());
    println("drawn {} shapes, edges {}, spheres {}", counter.shapes, counter.segments > 0, counter.spheres);

    // geometry
    let level = world.create_body(&BodyDef::fixed(Vec3::new(0.0, -20.0, 0.0)));
    let points = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
    let hull = box3d::Hull::new(points.as_slice()).unwrap();
    let cylinder = box3d::Hull::cylinder(1.0, 0.5, 0.0, 12).unwrap();
    let mesh = box3d::Mesh::grid(4, 4, 1.0).unwrap();
    let field = box3d::HeightField::wave(8, 8, Vec3::new(1.0, 0.5, 1.0), 1.0, 2.0).unwrap();
    let mut parts = box3d::CompoundDef::new();
    parts.add_sphere(box3d::Sphere::new(Vec3::zero(), 0.5), box3d::SurfaceMaterial::new());
    parts.add_capsule(box3d::Capsule::new(Vec3::zero(), Vec3::new(0.0, 1.0, 0.0), 0.2), box3d::SurfaceMaterial::new());
    parts.add_hull(&hull, box3d::Transform::identity(), box3d::SurfaceMaterial::new());
    let compound = box3d::Compound::new(&parts).unwrap();
    let kinds = [
        level.add_hull(&ShapeDef::new(), &hull).shape_type(),
        level.add_hull(&ShapeDef::new(), &cylinder).shape_type(),
        level.add_mesh(&ShapeDef::new(), &mesh, Vec3::one()).shape_type(),
        level.add_height_field(&ShapeDef::new(), &field).shape_type(),
        level.add_compound(&ShapeDef::new(), &compound).shape_type(),
        level.add_capsule(&ShapeDef::new(), box3d::Capsule::new(Vec3::zero(), Vec3::y_axis(), 0.1)).shape_type(),
    ];
    println("hull volume {:.3}, shapes {:?}, on the level {}", hull.volume(), kinds, level.shapes().len());

    // joints of every kind
    let a = world.create_body(&BodyDef::dynamic(Vec3::new(10.0, 2.0, 0.0)));
    let b = world.create_body(&BodyDef::dynamic(Vec3::new(11.0, 2.0, 0.0)));
    a.add_box(&ShapeDef::new(), Vec3::splat(0.25));
    b.add_box(&ShapeDef::new(), Vec3::splat(0.25));
    let mut revolute = box3d::RevoluteJointDef::new(a, b);
    revolute.base.set_world_frame(Vec3::new(10.5, 2.0, 0.0), box3d::Quat::identity());
    revolute.enable_motor = true;
    revolute.max_motor_torque = 10.0;
    let r = world.create_revolute_joint(&revolute);
    r.set_motor_speed(2.0);
    let joints = [
        r.joint().joint_type(),
        world.create_distance_joint(&box3d::DistanceJointDef::new(a, b)).joint().joint_type(),
        world.create_motor_joint(&box3d::MotorJointDef::new(a, b)).joint().joint_type(),
        world.create_mover_joint(&box3d::MoverJointDef::new(a, b)).joint().joint_type(),
        world.create_pogo_joint(&box3d::PogoJointDef::new(a, b)).joint().joint_type(),
        world.create_filter_joint(&box3d::FilterJointDef::new(a, b)).joint().joint_type(),
        world.create_parallel_joint(&box3d::ParallelJointDef::new(a, b)).joint().joint_type(),
        world.create_motion_lock_joint(&box3d::MotionLockJointDef::new(a, b)).joint().joint_type(),
        world.create_prismatic_joint(&box3d::PrismaticJointDef::new(a, b)).joint().joint_type(),
        world.create_spherical_joint(&box3d::SphericalJointDef::new(a, b)).joint().joint_type(),
        world.create_tire_joint(&box3d::TireJointDef::new(a, b)).joint().joint_type(),
        world.create_weld_joint(&box3d::WeldJointDef::new(a, b)).joint().joint_type(),
        world.create_wheel_joint(&box3d::WheelJointDef::new(a, b)).joint().joint_type(),
    ];
    println("joints {:?}, on a {}, revolute {}", joints, a.joints().len(), r.joint().as_revolute().is_some());
    step(world, 10);
    println("motor speed {:.1}", r.motor_speed());
    world.destroy();

    // the same pyramid on one thread and on four
    let one = pyramid(1);
    let four = pyramid(4);
    let mut same = one.len() == four.len();
    for i in 0..one.len() {
        same = same && one[i] == four[i];
    }
    println("pyramid {} boxes, the same on 1 and 4 threads: {}", one.len(), same);

    // recording and replay
    let world = World::new(&WorldDef::new()).unwrap();
    let recording = box3d::Recording::new();
    world.start_recording(&recording);
    ground(world);
    let body = world.create_body(&BodyDef::dynamic(Vec3::new(0.0, 3.0, 0.0)));
    body.add_sphere(&ShapeDef::new(), box3d::Sphere::new(Vec3::zero(), 0.5));
    step(world, 60);
    world.stop_recording();
    let bytes = recording.bytes();
    println("recorded {}, replays {}", bytes.len() > 0, box3d::validate_replay(bytes.as_slice()));
    let mut player = box3d::Player::new(bytes.as_slice(), 1).unwrap();
    let mut frames = 0;
    while player.step() {
        frames += 1;
    }
    println("played {} of {} frames, diverged {}", frames, player.frame_count(), player.has_diverged());
    world.destroy();
}
"#;
