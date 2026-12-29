//! The Box3D package (`vendor/box3d`).

mod c_bindings;
mod common;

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
        assert!(
            read(path) == *text,
            "{path} is out of date: run `UPDATE_EXPECT=1 cargo test -p ebe-engine --test box3d`"
        );
    }
}

/// The functions the headers declare with `B3_API`, or define with `B3_INLINE`,
/// `B3_FORCE_INLINE` or `B3_ID_INLINE`.
fn header_functions() -> Vec<(String, String)> {
    let dir = repo("vendor/box3d/native/box3d/include/box3d");
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
    files.sort();
    let mut out = Vec::new();
    for file in files {
        let header = file.file_name().unwrap().to_string_lossy().to_string();
        let text = std::fs::read_to_string(&file).unwrap();
        for line in text.lines().map(str::trim_start) {
            let Some(rest) = ["B3_API ", "B3_INLINE ", "B3_FORCE_INLINE ", "B3_ID_INLINE "]
                .iter()
                .find_map(|m| line.strip_prefix(m))
            else {
                continue;
            };
            let Some(open) = rest.find('(') else { continue };
            let name: String = rest[..open]
                .trim_end()
                .chars()
                .rev()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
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
    let extra: Vec<&String> =
        bindings.functions.iter().filter(|n| !declared.contains(n.as_str())).collect();
    assert!(extra.is_empty(), "bound but not declared in a header: {extra:?}");
    assert!(bindings.skipped.len() < 10, "{:?}", bindings.skipped);
}

/// Box3D's macros that are no constants of its API: what depends on the length unit, which
/// a program sets (`b3SetLengthUnitsPerMeter`), and what depends on how it is compiled.
const PLATFORM_MACROS: &[&str] = &[
    "B3_HUGE",
    "B3_LINEAR_SLOP",
    "B3_MIN_CAPSULE_LENGTH",
    "B3_OVERLAP_SLOP",
    "B3_SPECULATIVE_DISTANCE",
    "B3_MESH_REST_OFFSET",
    "B3_CONTACT_RECYCLE_DISTANCE",
    "B3_MAX_AABB_MARGIN",
    "B3_ENABLE_VALIDATION",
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
        headers: vec![include.join("box3d")],
        prefixes: &["b3", "B3_"],
        platform: PLATFORM_MACROS,
        prologue: "",
        marker: "B3_",
        init_marker: "",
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
        text.push_str(&format!(
            "{package} = {{ path = '{}' }}\n",
            repo(&format!("vendor/{package}")).display()
        ));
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
        "use core::{alloc, dealloc};\nuse box3d::sys;\n\nfn main() {\n    unchecked {\n",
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

    let ws = common::Workspace::with_manifest(
        &manifest("layout", &["box3d"]),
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
            assert!(
                listed.contains(&format!("native/box3d/src/{name}")),
                "vendor/box3d does not list {name}"
            );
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
    let ws = common::Workspace::with_manifest(
        &manifest("physics", &["box3d"]),
        &[("src/main.ebe", PROGRAM)],
    );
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

    fn shape(&mut self, shape: box3d::Shape, transform: box3d::Transform, color: u32, bounds: box3d::AABB) {
        self.shapes += 1;
        box3d::draw_shape(self, shape, transform, color, bounds);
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

/// Debug drawing hands out the triangles of meshes, height fields (flat ones too) and
/// compounds' parts, in the world's frame (a mesh scaled on a turned body), and only those
/// near the drawing bounds; without a `triangle` of its own a drawer gets their edges.
/// Builds Box3D, so it runs on request: `cargo test -p ebe-engine --test box3d -- --ignored`.
#[test]
#[ignore = "builds Box3D from source"]
fn debug_drawing_gives_the_triangles_of_meshes_and_height_fields() {
    let ws = common::Workspace::with_manifest(
        &manifest("triangles", &["box3d"]),
        &[("src/main.ebe", TRIANGLES)],
    );
    let out = common::run_workspace(&ws);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(out.stdout, TRIANGLES_EXPECTED, "{}", out.stderr);
}

const TRIANGLES_EXPECTED: &str = "\
mesh: 1 shapes, 32 triangles from (-2.00, 1.00, -2.00) to (2.00, 1.00, 2.00)
mesh near: 1 shapes, 2 triangles from (0.00, 1.00, 0.00) to (1.00, 1.00, 1.00)
nothing near: 0 shapes, 0 triangles from (1000000000.00, 1000000000.00, 1000000000.00) to (-1000000000.00, -1000000000.00, -1000000000.00)
edges by default 96
turned: 1 shapes, 16 triangles from (28.00, 0.00, -4.00) to (32.00, 0.00, 4.00)
turned near: 1 shapes, 1 triangles from (30.00, 0.00, 2.00) to (32.00, 0.00, 4.00)
height field: 1 shapes, 98 triangles from (10.00, -1.91, 0.00) to (17.00, 1.90, 7.00)
height field near: 1 shapes, 2 triangles from (13.00, -1.13, 3.00) to (14.00, 0.59, 4.00)
flat: 1 shapes, 30 triangles from (0.00, -0.00, 0.00) to (10.00, -0.00, 3.00)
flat near: 1 shapes, 2 triangles from (2.00, -0.00, 1.00) to (4.00, -0.00, 2.00)
compound: 1 spheres, 1 capsules, 24 hull edges
";

const TRIANGLES: &str = r#"use box3d;
use box3d::{AABB, BodyDef, DebugDraw, DrawOptions, Quat, ShapeDef, Transform, Vec3, World, WorldDef};

/// What debug drawing hands out, and the box around the triangles' corners.
struct Tally {
    triangles: i32,
    segments: i32,
    spheres: i32,
    capsules: i32,
    shapes: i32,
    lower: Vec3,
    upper: Vec3,
}

impl DebugDraw for Tally {
    fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, _color: u32) {
        self.triangles += 1;
        self.lower = self.lower.min(a).min(b).min(c);
        self.upper = self.upper.max(a).max(b).max(c);
    }

    fn segment(&mut self, _p1: Vec3, _p2: Vec3, _color: u32) {
        self.segments += 1;
    }

    fn sphere(&mut self, _center: Vec3, _radius: f32, _color: u32, _alpha: f32) {
        self.spheres += 1;
    }

    fn capsule(&mut self, _p1: Vec3, _p2: Vec3, _radius: f32, _color: u32, _alpha: f32) {
        self.capsules += 1;
    }

    fn shape(&mut self, shape: box3d::Shape, transform: Transform, color: u32, bounds: AABB) {
        self.shapes += 1;
        box3d::draw_shape(self, shape, transform, color, bounds);
    }
}

fn tally(world: World, options: &DrawOptions) -> Tally {
    let mut t = Tally { triangles: 0, segments: 0, spheres: 0, capsules: 0, shapes: 0, lower: Vec3::splat(1.0e9), upper: Vec3::splat(-1.0e9) };
    world.draw(&mut t, options);
    t
}

fn report(name: str, t: &Tally) {
    println("{}: {} shapes, {} triangles from ({:.2}, {:.2}, {:.2}) to ({:.2}, {:.2}, {:.2})", name, t.shapes, t.triangles, t.lower.x, t.lower.y, t.lower.z, t.upper.x, t.upper.y, t.upper.z);
}

/// Wraps another drawer and draws nothing but triangles' edges: the default `triangle`.
struct Edges {
    segments: i32,
}

impl DebugDraw for Edges {
    fn segment(&mut self, _p1: Vec3, _p2: Vec3, _color: u32) {
        self.segments += 1;
    }
}

fn main() {
    // a grid mesh of 4 by 4 cells, centered on its body at (0, 1, 0)
    let world = World::new(&WorldDef::new()).unwrap();
    let level = world.create_body(&BodyDef::fixed(Vec3::new(0.0, 1.0, 0.0)));
    level.add_mesh(&ShapeDef::new(), &box3d::Mesh::grid(4, 4, 1.0).unwrap(), Vec3::one());
    report("mesh", &tally(world, &DrawOptions::new()));
    // only the cell around (0.5, 1, 0.5): its two triangles
    report("mesh near", &tally(world, &DrawOptions::around(Vec3::new(0.5, 1.0, 0.5), 0.2)));
    report("nothing near", &tally(world, &DrawOptions::around(Vec3::new(50.0, 1.0, 0.5), 0.2)));
    let mut edges = Edges { segments: 0 };
    world.draw(&mut edges, &DrawOptions::new());
    println("edges by default {}", edges.segments);
    world.destroy();

    // the same mesh scaled by 2 on a body turned 90 degrees about y at (30, 0, 0)
    let world = World::new(&WorldDef::new()).unwrap();
    let mut def = BodyDef::fixed(Vec3::new(30.0, 0.0, 0.0));
    def.rotation = Quat::from_axis_angle(Vec3::y_axis(), 1.5707964);
    let turned = world.create_body(&def);
    turned.add_mesh(&ShapeDef::new(), &box3d::Mesh::grid(4, 2, 1.0).unwrap(), Vec3::new(2.0, 1.0, 2.0));
    report("turned", &tally(world, &DrawOptions::new()));
    report("turned near", &tally(world, &DrawOptions::around(Vec3::new(30.5, 0.0, 3.0), 0.2)));
    world.destroy();

    // a height field of 8 by 8 points at (10, 0, 0): 7 by 7 cells of two triangles
    let world = World::new(&WorldDef::new()).unwrap();
    let ground = world.create_body(&BodyDef::fixed(Vec3::new(10.0, 0.0, 0.0)));
    ground.add_height_field(&ShapeDef::new(), &box3d::HeightField::wave(8, 8, Vec3::new(1.0, 2.0, 1.0), 0.1, 0.15).unwrap());
    report("height field", &tally(world, &DrawOptions::new()));
    report("height field near", &tally(world, &DrawOptions::around(Vec3::new(13.5, 0.0, 3.5), 0.2)));
    world.destroy();

    // a flat one, 5 by 3 cells of 2 by 1, with no height to its box
    let world = World::new(&WorldDef::new()).unwrap();
    let flat = world.create_body(&BodyDef::fixed(Vec3::zero()));
    flat.add_height_field(&ShapeDef::new(), &box3d::HeightField::grid(4, 6, Vec3::new(2.0, 1.0, 1.0), false).unwrap());
    report("flat", &tally(world, &DrawOptions::new()));
    report("flat near", &tally(world, &DrawOptions::around(Vec3::new(3.0, 0.0, 1.5), 0.2)));
    world.destroy();

    // a compound of a sphere, a capsule and a hull moved to (0, 5, 0)
    let world = World::new(&WorldDef::new()).unwrap();
    let mut parts = box3d::CompoundDef::new();
    parts.add_sphere(box3d::Sphere::new(Vec3::zero(), 0.5), box3d::SurfaceMaterial::new());
    parts.add_capsule(box3d::Capsule::new(Vec3::zero(), Vec3::y_axis(), 0.2), box3d::SurfaceMaterial::new());
    let hull = box3d::Hull::cylinder(1.0, 0.5, 0.0, 8).unwrap();
    parts.add_hull(&hull, Transform::from_position(Vec3::new(0.0, 5.0, 0.0)), box3d::SurfaceMaterial::new());
    let pile = world.create_body(&BodyDef::fixed(Vec3::zero()));
    pile.add_compound(&ShapeDef::new(), &box3d::Compound::new(&parts).unwrap());
    let c = tally(world, &DrawOptions::new());
    println("compound: {} spheres, {} capsules, {} hull edges", c.spheres, c.capsules, c.segments);
    world.destroy();
}
"#;

/// Level geometry: a height field of a row-major grid stands where its layout says (a ray
/// cast at known places on a field rising 1 per column and 10 per row finds the plane
/// through them, so rows and columns cannot be swapped), a mesh of plain `f32` and `u32`
/// buffers, indices outside the vertices refused, and a compound with a mesh in it twice,
/// moved and mirrored. Builds Box3D, so it runs on request:
/// `cargo test -p ebe-engine --test box3d -- --ignored`.
#[test]
#[ignore = "builds Box3D from source"]
fn level_geometry_is_made_of_grids_and_buffers() {
    let ws = common::Workspace::with_manifest(
        &manifest("geometry", &["box3d"]),
        &[("src/main.ebe", GEOMETRY)],
    );
    let out = common::run_workspace(&ws);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(out.stdout, GEOMETRY_EXPECTED, "{}", out.stderr);
}

const GEOMETRY_EXPECTED: &str = "\
field 4 by 3, scale 2.0 1.0 2.0, bounds 0.0 0.0 0.0 to 6.0 23.0 4.0
kept heights 0.00 3.00 20.00 12.00
cast at cells [\"2.75\", \"5.25\", \"17.75\", \"11.00\", \"17.85\"]
outside -999
too few heights: true
field triangles 12, from 100.0 0.0 50.0 to 106.0 23.0 54.0
near the corner 2
ramp 2 triangles, 4 vertices
bad index mesh index 9 is outside the 4 vertices
bad positions true
bad index of Mesh::new mesh index 3 is outside the 3 vertices
ramp at x 1, 3: 0.50 1.50
ramp normal -0.45 0.89 0.00, triangle true
ramp triangles 2
compound ramp 0.50, mirrored 10.50
compound triangles 4, spheres 1, from -4.0 0.0 -10.0 to 4.0 12.0 -6.0
";

const GEOMETRY: &str = r#"use box3d;
use box3d::{BodyDef, DebugDraw, DrawOptions, HeightField, Mesh, QueryFilter, ShapeDef, Transform, Vec3, World, WorldDef};

/// Counts what debug drawing hands out, and the box around the triangles' corners.
struct Triangles {
    count: i32,
    spheres: i32,
    segments: i32,
    lower: Vec3,
    upper: Vec3,
}

impl Triangles {
    fn new() -> Triangles {
        Triangles { count: 0, spheres: 0, segments: 0, lower: Vec3::splat(1.0e9), upper: Vec3::splat(-1.0e9) }
    }
}

impl DebugDraw for Triangles {
    fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, _color: u32) {
        self.count += 1;
        self.lower = self.lower.min(a).min(b).min(c);
        self.upper = self.upper.max(a).max(b).max(c);
    }

    fn segment(&mut self, _p1: Vec3, _p2: Vec3, _color: u32) {
        self.segments += 1;
    }

    fn sphere(&mut self, _center: Vec3, _radius: f32, _color: u32, _alpha: f32) {
        self.spheres += 1;
    }
}

/// The height under (x, z), by a ray cast down from high above.
fn height_at(world: World, x: f32, z: f32) -> f32 {
    match world.cast_ray_closest(Vec3::new(x, 100.0, z), Vec3::new(0.0, -200.0, 0.0), QueryFilter::new()) {
        Some(hit) => hit.point.y,
        None => -999.0,
    }
}

fn draw_all(world: World, options: &DrawOptions) -> Triangles {
    let mut t = Triangles::new();
    world.draw(&mut t, options);
    t
}

fn main() {
    // a height field of 4 columns (x) by 3 rows (z), 2 apart, at (100, 0, 50): heights rise
    // by 1 per column and by 10 per row, so the surface is the plane y = (x - 100) / 2 + 5 (z - 50)
    let mut heights: Vec<f32> = Vec::new();
    for iz in 0..3 {
        for ix in 0..4 {
            heights.push(ix as f32 + 10.0 * iz as f32);
        }
    }
    let field = HeightField::from_grid(heights.as_slice(), 4, 3, 2.0).unwrap();
    println("field {} by {}, scale {:.1} {:.1} {:.1}, bounds {:.1} {:.1} {:.1} to {:.1} {:.1} {:.1}", field.count_x(), field.count_z(), field.scale().x, field.scale().y, field.scale().z, field.bounds().lower.x, field.bounds().lower.y, field.bounds().lower.z, field.bounds().upper.x, field.bounds().upper.y, field.bounds().upper.z);
    println("kept heights {:.2} {:.2} {:.2} {:.2}", field.height(0, 0), field.height(3, 0), field.height(0, 2), field.height(2, 1));
    let world = World::new(&WorldDef::new()).unwrap();
    let terrain = world.create_body(&BodyDef::fixed(Vec3::new(100.0, 0.0, 50.0)));
    terrain.add_height_field(&ShapeDef::new(), &field);
    let mut cells = Vec::new();
    for (x, z) in [(0.5, 0.5), (5.5, 0.5), (0.5, 3.5), (2.0, 2.0), (4.7, 3.1)] {
        cells.push(format("{:.2}", height_at(world, 100.0 + x, 50.0 + z)));
    }
    println("cast at cells {:?}", cells);
    println("outside {:.0}", height_at(world, 99.0, 51.0));
    println("too few heights: {}", HeightField::from_grid(heights.as_slice(), 4, 4, 2.0).is_err());

    // its triangles: 3 by 2 cells, two each
    let all = draw_all(world, &DrawOptions::new());
    println("field triangles {}, from {:.1} {:.1} {:.1} to {:.1} {:.1} {:.1}", all.count, all.lower.x, all.lower.y, all.lower.z, all.upper.x, all.upper.y, all.upper.z);
    let near = draw_all(world, &DrawOptions::around(Vec3::new(100.5, 0.0, 50.5), 0.25));
    println("near the corner {}", near.count);
    world.destroy();

    // a ramp of plain buffers: a quad from (0, 0, 0) to (4, 2, 4), rising along x
    let positions = [0.0, 0.0, 0.0, 4.0, 2.0, 0.0, 4.0, 2.0, 4.0, 0.0, 0.0, 4.0];
    let indices: [u32; 6] = [0, 2, 1, 0, 3, 2];
    let ramp = Mesh::from_buffers(positions.as_slice(), indices.as_slice()).unwrap();
    println("ramp {} triangles, {} vertices", ramp.triangle_count(), ramp.vertex_count());
    let bad: [u32; 3] = [0, 1, 9];
    println("bad index {}", Mesh::from_buffers(positions.as_slice(), bad.as_slice()).err().unwrap());
    println("bad positions {}", Mesh::from_buffers(positions.as_slice()[0..10], indices.as_slice()).is_err());
    let corners = [Vec3::zero(), Vec3::x_axis(), Vec3::z_axis()];
    let wrong: [i32; 3] = [0, 2, 3];
    println("bad index of Mesh::new {}", Mesh::new(corners.as_slice(), wrong.as_slice()).err().unwrap());
    let world = World::new(&WorldDef::new()).unwrap();
    let level = world.create_body(&BodyDef::fixed(Vec3::zero()));
    level.add_mesh(&ShapeDef::new(), &ramp, Vec3::one());
    println("ramp at x 1, 3: {:.2} {:.2}", height_at(world, 1.0, 2.0), height_at(world, 3.0, 2.0));
    let hit = world.cast_ray_closest(Vec3::new(2.0, 10.0, 2.0), Vec3::new(0.0, -20.0, 0.0), QueryFilter::new()).unwrap();
    println("ramp normal {:.2} {:.2} {:.2}, triangle {}", hit.normal.x, hit.normal.y, hit.normal.z, hit.triangle_index >= 0);
    let drawn = draw_all(world, &DrawOptions::new());
    println("ramp triangles {}", drawn.count);
    world.destroy();

    // a compound with the ramp in it twice, the second moved up 10 and mirrored in x, and a sphere
    let mut parts = box3d::CompoundDef::new();
    parts.add_mesh(&ramp, Transform::identity(), Vec3::one(), box3d::SurfaceMaterial::new());
    parts.add_mesh(&ramp, Transform::from_position(Vec3::new(0.0, 10.0, 0.0)), Vec3::new(-1.0, 1.0, 1.0), box3d::SurfaceMaterial::new());
    parts.add_sphere(box3d::Sphere::new(Vec3::new(20.0, 0.0, 0.0), 1.0), box3d::SurfaceMaterial::new());
    let compound = box3d::Compound::new(&parts).unwrap();
    let world = World::new(&WorldDef::new()).unwrap();
    let level = world.create_body(&BodyDef::fixed(Vec3::new(0.0, 0.0, -10.0)));
    level.add_compound(&ShapeDef::new(), &compound);
    println("compound ramp {:.2}, mirrored {:.2}", height_at(world, 1.0, -8.0), height_at(world, -1.0, -8.0));
    let drawn = draw_all(world, &DrawOptions::new());
    println("compound triangles {}, spheres {}, from {:.1} {:.1} {:.1} to {:.1} {:.1} {:.1}", drawn.count, drawn.spheres, drawn.lower.x, drawn.lower.y, drawn.lower.z, drawn.upper.x, drawn.upper.y, drawn.upper.z);
    world.destroy();
}
"#;

/// Contacts of a crate resting on a mesh floor against a wall, seen from the crate: normals
/// point away from it, the world points lie on the floor and the wall, the other shape is
/// named, and seen from the floor the same contact is flipped. Builds Box3D, so it runs on
/// request: `cargo test -p ebe-engine --test box3d -- --ignored`.
#[test]
#[ignore = "builds Box3D from source"]
fn contacts_are_seen_from_a_body() {
    let ws = common::Workspace::with_manifest(
        &manifest("contacts", &["box3d"]),
        &[("src/main.ebe", CONTACTS)],
    );
    let out = common::run_workspace(&ws);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "contacts 2, on the floor true, on the wall true\nfrom the floor: shape_a is the floor true, normal up true\npoints true\n",
        "{}",
        out.stderr
    );
}

const CONTACTS: &str = r#"use box3d;
use box3d::{Body, BodyDef, Mesh, ShapeDef, Vec3, World, WorldDef};

fn step(world: World, steps: i32) {
    for _ in 0..steps {
        world.step(1.0 / 60.0, 4);
    }
}

/// A static floor mesh (y = 0) and a wall box along z at x = 2, with a crate between.
fn scene() -> (World, Body, box3d::Shape, box3d::Shape) {
    let world = World::new(&WorldDef::new()).unwrap();
    let level = world.create_body(&BodyDef::fixed(Vec3::zero()));
    let floor = level.add_mesh(&ShapeDef::new(), &Mesh::grid(20, 20, 1.0).unwrap(), Vec3::one());
    let wall = level.add_box_at(&ShapeDef::new(), Vec3::new(0.5, 2.0, 10.0), box3d::Transform::from_position(Vec3::new(2.5, 2.0, 0.0)));
    let mut def = BodyDef::dynamic(Vec3::new(1.0, 0.6, 0.0));
    def.linear_velocity = Vec3::new(4.0, 0.0, 0.0);
    let body = world.create_body(&def);
    let mut crate_def = ShapeDef::new();
    crate_def.enable_hit_events = true;
    body.add_box(&crate_def, Vec3::splat(0.5));
    (world, body, floor, wall)
}

fn main() {
    // contacts: the crate slides into the wall and rests on the floor
    let (world, body, floor, wall) = scene();
    step(world, 30);
    let contacts = body.contacts_seen_from_here();
    let mut on_floor = false;
    let mut on_wall = false;
    for c in contacts.iter() {
        let (deepest, normal) = c.deepest().unwrap();
        let mine = c.shape_a.body() == body;
        if c.other(body) == floor {
            // seen from the crate, the floor is below: the normal points down
            on_floor = mine && c.shape_b == floor && normal.y < -0.99 && deepest.point.y.abs() < 0.05 && deepest.triangle_index >= 0 && c.total_normal_impulse() > 0.0;
        }
        if c.other(body) == wall {
            on_wall = mine && normal.x > 0.99 && (deepest.point.x - 2.0).abs() < 0.05 && deepest.separation < 0.05;
        }
    }
    println("contacts {}, on the floor {}, on the wall {}", contacts.len(), on_floor, on_wall);
    // the same contacts from the floor's side: flipped
    let from_floor = floor.contacts();
    let flipped = from_floor[0].seen_from_shape(floor);
    let (_, n) = flipped.deepest().unwrap();
    println("from the floor: shape_a is the floor {}, normal up {}", flipped.shape_a == floor, n.y > 0.99);
    let raw = body.contacts();
    let mut points = 0;
    for c in raw.iter() {
        for m in c.manifolds.iter() {
            points += m.points.len();
        }
    }
    println("points {}", points > 0);
    world.destroy();
}
"#;

/// A body's state captured, stepped, put back and stepped again gives the same state to the
/// bit for a body in the air (determinism), and close to it on the ground; putting it back
/// asleep or awake does that. Builds Box3D, so it runs on request:
/// `cargo test -p ebe-engine --test box3d -- --ignored`.
#[test]
#[ignore = "builds Box3D from source"]
fn a_body_state_is_captured_and_applied() {
    let ws = common::Workspace::with_manifest(
        &manifest("state", &["box3d"]),
        &[("src/main.ebe", STATE)],
    );
    let out = common::run_workspace(&ws);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(out.stdout, STATE_EXPECTED, "{}", out.stderr);
}

const STATE_EXPECTED: &str = "\
applied true
in the air: the same again true, moved true
on the ground: close true (false)
asleep true, turned 0.48
awake true, moving 1.0
";

const STATE: &str = r#"use box3d;
use box3d::{Body, BodyDef, BodyState, Mesh, Quat, ShapeDef, Vec3, World, WorldDef};

fn step(world: World, steps: i32) {
    for _ in 0..steps {
        world.step(1.0 / 60.0, 4);
    }
}

/// Where a body is and how it moves, to compare to the bit.
fn same(a: BodyState, b: BodyState) -> bool {
    a.position == b.position && a.rotation == b.rotation && a.linear_velocity == b.linear_velocity && a.angular_velocity == b.angular_velocity && a.awake == b.awake
}

/// A static floor mesh (y = 0) and a wall box along z at x = 2, with a crate between.
fn scene() -> (World, Body, box3d::Shape, box3d::Shape) {
    let world = World::new(&WorldDef::new()).unwrap();
    let level = world.create_body(&BodyDef::fixed(Vec3::zero()));
    let floor = level.add_mesh(&ShapeDef::new(), &Mesh::grid(20, 20, 1.0).unwrap(), Vec3::one());
    let wall = level.add_box_at(&ShapeDef::new(), Vec3::new(0.5, 2.0, 10.0), box3d::Transform::from_position(Vec3::new(2.5, 2.0, 0.0)));
    let mut def = BodyDef::dynamic(Vec3::new(1.0, 0.6, 0.0));
    def.linear_velocity = Vec3::new(4.0, 0.0, 0.0);
    let body = world.create_body(&def);
    let mut crate_def = ShapeDef::new();
    crate_def.enable_hit_events = true;
    body.add_box(&crate_def, Vec3::splat(0.5));
    (world, body, floor, wall)
}

fn main() {
    // body state: a crate thrown spinning through the air
    let world = World::new(&WorldDef::new()).unwrap();
    let mut def = BodyDef::dynamic(Vec3::new(0.0, 20.0, 0.0));
    def.linear_velocity = Vec3::new(3.0, 8.0, -1.0);
    def.angular_velocity = Vec3::new(1.0, 4.0, 0.5);
    let flying = world.create_body(&def);
    flying.add_box(&ShapeDef::new(), Vec3::new(0.5, 0.25, 1.0));
    step(world, 10);
    let start = flying.capture_state();
    step(world, 40);
    let first = flying.capture_state();
    flying.apply_state(&start);
    println("applied {}", same(flying.capture_state(), start));
    step(world, 40);
    let second = flying.capture_state();
    println("in the air: the same again {}, moved {}", same(first, second), (first.position - start.position).length() > 1.0);

    // on the ground: close, though contacts remember their impulses
    let (world2, crate_body, _, _) = scene();
    step(world2, 20);
    let start = crate_body.capture_state();
    step(world2, 20);
    let first = crate_body.capture_state();
    crate_body.apply_state(&start);
    step(world2, 20);
    let second = crate_body.capture_state();
    println("on the ground: close {} ({})", (first.position - second.position).length() < 1.0e-3, same(first, second));

    // asleep and awake
    let resting = world.create_body(&BodyDef::dynamic(Vec3::new(50.0, 0.0, 0.0)));
    resting.add_sphere(&ShapeDef::new(), box3d::Sphere::new(Vec3::zero(), 0.5));
    let mut asleep = resting.capture_state();
    asleep.awake = false;
    asleep.linear_velocity = Vec3::zero();
    asleep.rotation = Quat::from_axis_angle(Vec3::y_axis(), 1.0);
    resting.apply_state(&asleep);
    println("asleep {}, turned {:.2}", !resting.is_awake(), resting.rotation().y);
    let mut awake = asleep;
    awake.awake = true;
    awake.linear_velocity = Vec3::new(0.0, 0.0, 1.0);
    resting.apply_state(&awake);
    println("awake {}, moving {:.1}", resting.is_awake(), resting.linear_velocity().z);
    world.destroy();
    world2.destroy();
}
"#;

/// The package's math types convert to and from `core::math3d`'s, and a body placed with a
/// `core::math3d::Transform` reports it back. Builds Box3D, so it runs on request.
#[test]
#[ignore = "builds Box3D from source"]
fn the_math_converts_to_and_from_core_math3d() {
    let ws = common::Workspace::with_manifest(
        &manifest("math", &["box3d"]),
        &[("src/main.ebe", MATH_PROGRAM)],
    );
    let out = common::run_workspace(&ws);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "vec3 true\nquat true\nmat3 true\naabb true\nplaced 1.0 2.0 3.0, turned true, scale 1.0\n",
        "{}",
        out.stderr
    );
}

const MATH_PROGRAM: &str = r#"use core::math3d;
use box3d;
use box3d::{BodyDef, ShapeDef, World, WorldDef};

fn main() {
    let v = math3d::Vec3::new(1.0, -2.0, 0.5);
    println("vec3 {}", box3d::Vec3::from_math3d(v).to_math3d() == v);
    let q = math3d::Quat::from_euler(math3d::EulerRot::YXZ, 0.4, -0.2, 0.9);
    println("quat {}", box3d::Quat::from_math3d(q).to_math3d() == q);
    let m = math3d::Mat3::from_quat(q);
    println("mat3 {}", box3d::Matrix3::from_math3d(m).to_math3d() == m);
    let b = math3d::Aabb3::new(math3d::Vec3::ZERO, v);
    let back = box3d::AABB::from_math3d(b).to_math3d();
    println("aabb {}", back.min == b.min && back.max == b.max);

    let world = World::new(&WorldDef::new()).unwrap();
    let t = math3d::Transform::from_xyz(1.0, 2.0, 3.0).with_rotation(q).with_scale(math3d::Vec3::splat(2.0));
    let mut def = BodyDef::fixed(box3d::Vec3::new(0.0, 0.0, 0.0));
    let placed = box3d::Transform::from_math3d(t);
    def.position = placed.p;
    def.rotation = placed.q;
    let body = world.create_body(&def);
    body.add_box(&ShapeDef::new(), box3d::Vec3::splat(0.5));
    let got = body.transform().to_math3d();
    let p = got.translation;
    println("placed {:.1} {:.1} {:.1}, turned {}, scale {:.1}", p.x, p.y, p.z, got.rotation.abs_diff_eq(q, 1e-6), got.scale.x);
    world.destroy();
}
"#;
