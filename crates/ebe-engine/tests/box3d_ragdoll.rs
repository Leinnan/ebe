//! The ragdoll package (`vendor/box3d_ragdoll`). Each test builds Box3D from source, so they
//! run on request: `cargo test -p ebe-engine --test box3d_ragdoll -- --ignored`.

mod common;

use std::path::PathBuf;

fn repo(path: &str) -> PathBuf {
    dunce::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)).unwrap()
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

/// Run `program` with `box3d` and `box3d_ragdoll`, and check what it prints.
fn run(name: &str, program: &str, expected: &str) {
    let ws = common::Workspace::with_manifest(
        &manifest(name, &["box3d", "box3d_ragdoll"]),
        &[("src/main.ebe", program)],
    );
    let out = common::run_workspace(&ws);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
}

/// Joint frames are square and right-handed, angles come back from their rotation, profiles
/// are checked and mirrored, and limits become the Box3D joint that measures them: a hinge
/// exactly, a ball as a cone about the middle of its ranges.
#[test]
#[ignore = "builds Box3D from source"]
fn limits_become_box3d_joints() {
    run("limits", LIMITS, LIMITS_EXPECTED);
}

const LIMITS: &str = r#"
use box3d::{Quat, Vec3};
use box3d_ragdoll::{AngleRange, BoneProfile, JointAngles, JointKind, JointLimits, MappedKind, ProfileError, RagdollProfile, joint_frame, map_limits};

fn orthonormal(q: Quat) -> f32 {
    let x = q.rotate(Vec3::x_axis());
    let y = q.rotate(Vec3::y_axis());
    let z = q.rotate(Vec3::z_axis());
    let mut e = (x.length() - 1.0).abs().max((y.length() - 1.0).abs()).max((z.length() - 1.0).abs());
    e = e.max(x.dot(y).abs()).max(y.dot(z).abs()).max(x.cross(y).distance(z));
    e
}

fn error_name(e: ProfileError) -> str {
    match e {
        ProfileError::Empty => "empty",
        ProfileError::Duplicate(_) => "duplicate",
        ProfileError::Mass(_) => "mass",
        ProfileError::Shape(_) => "shape",
        ProfileError::Range(_) => "range",
        ProfileError::Axis(_) => "axis",
        ProfileError::Parent(_) => "parent",
    }
}

fn check(p: RagdollProfile) -> str {
    match p.validate() {
        Ok(_) => "ok",
        Err(e) => error_name(e),
    }
}

fn deg(d: f32) -> f32 {
    d.to_radians()
}

fn arm() -> BoneProfile {
    BoneProfile::new("arm", 2.0).with_capsule(Vec3::zero(), Vec3::new(0.3, 0.0, 0.0), 0.05)
}

fn main() {
    // frames are right-handed and square, x on the twist axis and y toward the hint
    let mut worst: f32 = 0.0;
    for axis in [Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, -1.0, 0.0), Vec3::new(-1.0, 0.0, 0.0)] {
        for hint in [Some(Vec3::new(0.0, 0.0, -1.0)), Some(axis), None] {
            let f = joint_frame(axis, hint);
            worst = worst.max(orthonormal(f)).max(f.rotate(Vec3::x_axis()).distance(axis.normalize()));
        }
    }
    let f = joint_frame(Vec3::new(0.0, -1.0, 0.0), Some(Vec3::new(1.0, 1.0, 0.0)));
    let y = f.rotate(Vec3::y_axis());
    println("frames square {}, y toward the hint {}", worst < 1.0e-5, y.x > 0.999);

    // the angles of a rotation come back from it
    let mut most: f32 = 0.0;
    let mut i = 0;
    while i < 9 {
        let mut j = 0;
        while j < 9 {
            let mut k = 0;
            while k < 9 {
                let a = JointAngles { twist: -2.8 + 0.7 * i as f32, swing: -2.8 + 0.7 * j as f32, tilt: -1.4 + 0.35 * k as f32 };
                let b = JointAngles::of(a.rotation());
                most = most.max((a.twist - b.twist).abs()).max((a.swing - b.swing).abs()).max((a.tilt - b.tilt).abs());
                k += 1;
            }
            j += 1;
        }
        i += 1;
    }
    println("angles round trip {}", most < 1.0e-3);
    let pure = JointAngles::of(Quat::from_axis_angle(Vec3::new(0.0, -1.0, 0.0), 0.5));
    println("a pure swing: twist {:.3} swing {:.3} tilt {:.3}", pure.twist, pure.swing, pure.tilt);
    let pure = JointAngles::of(Quat::from_axis_angle(Vec3::z_axis(), 0.5));
    println("a pure tilt: twist {:.3} swing {:.3} tilt {:.3}", pure.twist, pure.swing, pure.tilt);
    let limits = JointLimits::new(AngleRange::symmetric_degrees(10.0), AngleRange::degrees(-20.0, 30.0), AngleRange::symmetric_degrees(5.0));
    let c = JointAngles { twist: 1.0, swing: -1.0, tilt: 0.01 }.clamped(&limits);
    println("clamped {:.3} {:.3} {:.3}, within {} {}", c.twist, c.swing, c.tilt, c.within(&limits, 0.0), JointAngles { twist: 0.2, swing: 0.0, tilt: 0.0 }.within(&limits, 0.0));

    // ranges
    let r = AngleRange::degrees(30.0, -10.0);
    println("range {:.3} {:.3} mirrored {:.3} {:.3} contains {} {} clamp {:.3} free {} {}", r.min, r.max, r.mirrored().min, r.mirrored().max, r.contains(0.0), r.contains(1.0), r.clamp(1.0), r.is_free(), AngleRange::FREE.is_free());

    // validation
    println("valid {}", check(RagdollProfile::new("a").with_bone(arm())));
    println("no body {}", check(RagdollProfile::new("a").with_bone(BoneProfile::new("hand", 0.0))));
    println("twice {}", check(RagdollProfile::new("a").with_bone(arm()).with_bone(arm())));
    println("mass {}", check(RagdollProfile::new("a").with_bone(BoneProfile::new("arm", -1.0).with_sphere(Vec3::zero(), 0.1))));
    println("shape {}", check(RagdollProfile::new("a").with_bone(BoneProfile::new("arm", 1.0).with_sphere(Vec3::zero(), -0.1))));
    let mut bad = JointLimits::free();
    bad.swing = AngleRange { min: 1.0, max: -1.0 };
    println("range {}", check(RagdollProfile::new("a").with_bone(arm().with_joint(bad))));
    println("axis {}", check(RagdollProfile::new("a").with_bone(arm().with_joint(JointLimits::free().with_axes(Vec3::zero(), Vec3::y_axis())))));
    println("parent {}", check(RagdollProfile::new("a").with_bone(arm().with_parent("spine"))));

    // the right side from the left
    let left = BoneProfile::new("upperarm_l", 3.0).with_capsule(Vec3::new(-0.03, 0.0, 0.0), Vec3::new(-0.27, 0.0, 0.0), 0.05).with_parent("spine_l")
    .with_joint(JointLimits::new(AngleRange::symmetric_degrees(45.0), AngleRange::degrees(-45.0, 110.0), AngleRange::degrees(-80.0, 60.0))
        .with_axes(Vec3::new(-1.0, 0.0, 0.0), Vec3::y_axis()));
    let both = RagdollProfile::new("arms").with_bone(BoneProfile::new("spine_l", 1.0).with_sphere(Vec3::zero(), 0.1)).with_bone(left).mirror("_l", "_r");
    let right = both.bone("upperarm_r").unwrap();
    let j = right.joint.unwrap();
    println("mirrored: {} bones, {} jointed to {}, swing {:.0}..{:.0} tilt {:.0}..{:.0} axis {}", both.bones.len(), right.name, right.parent.clone().unwrap(), j.swing.min.to_degrees(), j.swing.max.to_degrees(), j.tilt.min.to_degrees(), j.tilt.max.to_degrees(), j.twist_axis.unwrap().x);
    println("mass {}", both.total_mass());

    // hinges and balls
    let knee = map_limits(&JointLimits::hinge(AngleRange::degrees(0.0, 120.0)));
    println("knee {} on tilt {} {:.0}..{:.0}", knee.kind, knee.hinge_on_tilt, knee.lower.to_degrees(), knee.upper.to_degrees());
    let side = map_limits(&JointLimits::new(AngleRange::LOCKED, AngleRange::LOCKED, AngleRange::degrees(-10.0, 70.0)));
    println("auto on tilt {} {} {:.0}..{:.0}", side.kind, side.hinge_on_tilt, side.lower.to_degrees(), side.upper.to_degrees());
    let hip = map_limits(&JointLimits::new(AngleRange::symmetric_degrees(20.0), AngleRange::degrees(-100.0, 25.0), AngleRange::degrees(-40.0, 15.0)));
    println("hip {} cone {:.1} covers {:.1} twist {:.0}..{:.0}", hip.kind, hip.cone_angle.to_degrees(), hip.cone_covers.to_degrees(), hip.lower.to_degrees(), hip.upper.to_degrees());
    let free = map_limits(&JointLimits::free().with_kind(JointKind::Ball));
    println("free cone {} twist {}", free.cone_enabled, free.limit_enabled);

    // the Box3D joints measure what the profile says
    let mut agree = true;
    let knee_angles: [f32; 4] = [0.0, 30.0, 60.0, 119.0];
    for s in knee_angles {
        let q = JointAngles { twist: 0.0, swing: s.to_radians(), tilt: 0.0 }.rotation();
        agree = agree && (knee.hinge_angle(q) - s.to_radians()).abs() < 1.0e-4 && knee.allows(q, 1.0e-4);
    }
    let over = JointAngles { twist: 0.0, swing: deg(125.0), tilt: 0.0 }.rotation();
    let back = JointAngles { twist: 0.0, swing: deg(-5.0), tilt: 0.0 }.rotation();
    println("knee angles agree {} over {} back {}", agree, knee.allows(over, 1.0e-4), knee.allows(back, 1.0e-4));
    let t = JointAngles { twist: 0.0, swing: 0.0, tilt: deg(50.0) }.rotation();
    println("side hinge at 50 {:.1}", side.hinge_angle(t).to_degrees());
    let ends = [JointAngles { twist: 0.0, swing: deg(-100.0), tilt: deg(-12.5) }, JointAngles { twist: 0.0, swing: deg(25.0), tilt: deg(-12.5) }];
    let past = [JointAngles { twist: 0.0, swing: deg(-105.0), tilt: deg(-12.5) }, JointAngles { twist: 0.0, swing: deg(30.0), tilt: deg(-12.5) }];
    println("hip ends {} {} past {} {}", hip.allows(ends[0].rotation(), 1.0e-3), hip.allows(ends[1].rotation(), 1.0e-3), hip.allows(past[0].rotation(), 1.0e-3), hip.allows(past[1].rotation(), 1.0e-3));
    let tw = JointAngles { twist: deg(19.0), swing: deg(-37.5), tilt: deg(-12.5) };
    let tw_past = JointAngles { twist: deg(25.0), swing: deg(-37.5), tilt: deg(-12.5) };
    println("hip twist {} past {}", hip.allows(tw.rotation(), 1.0e-3), hip.allows(tw_past.rotation(), 1.0e-3));
    println("kinds {} {}", MappedKind::Hinge == knee.kind, MappedKind::Ball == hip.kind);
}
"#;

const LIMITS_EXPECTED: &str = "\
frames square true, y toward the hint true
angles round trip true
a pure swing: twist 0.000 swing 0.500 tilt 0.000
a pure tilt: twist 0.000 swing 0.000 tilt 0.500
clamped 0.175 -0.349 0.010, within true false
range -0.175 0.524 mirrored -0.524 0.175 contains true false clamp 0.524 free false true
valid ok
no body empty
twice duplicate
mass mass
shape shape
range range
axis axis
parent parent
mirrored: 4 bones, upperarm_r jointed to spine_r, swing -110..45 tilt -80..60 axis 1.0
mass 8.0
knee Hinge on tilt false 0..120
auto on tilt Hinge true -10..70
hip Ball cone 62.5 covers 35.0 twist -20..20
free cone false twist false
knee angles agree true over false back false
side hinge at 50 50.0
hip ends true true past false false
hip twist true past false
kinds true true
";

/// Skeletons order their bones and convert poses, profiles bind to them by name or index
/// (noting names that differ), bones without a body are jointed past, and both bodies hold
/// the same joint frame at the bind pose.
#[test]
#[ignore = "builds Box3D from source"]
fn profiles_bind_to_skeletons() {
    run("blueprint", BLUEPRINT, BLUEPRINT_EXPECTED);
}

const BLUEPRINT: &str = r#"
use box3d::{Quat, Transform, Vec3};
use box3d_ragdoll::{BlueprintError, BoneBinding, BoneProfile, JointLimits, RagdollBlueprint, RagdollProfile, SkeletonDef, normalized_bone_name};

fn names(list: [str]) -> Vec<String> {
    let mut v = Vec::new();
    for n in list {
        v.push(n.to_string());
    }
    v
}

fn error_name(e: BlueprintError) -> String {
    match e {
        BlueprintError::Lengths => "lengths".to_string(),
        BlueprintError::Parent(b) => format("parent {}", b),
        BlueprintError::Cycle(b) => format("cycle {}", b),
        BlueprintError::Profile(p) => format("profile: {}", p),
        BlueprintError::Unbound(b) => format("unbound {}", b),
    }
}

fn skeleton() -> SkeletonDef {
    // a quarter turn about z at the spine, so the frames are not the model's
    let turn = Quat::from_axis_angle(Vec3::z_axis(), 1.5707963);
    let local = [
        Transform::new(Vec3::new(0.0, 1.0, 0.0), Quat::identity()),
        Transform::new(Vec3::new(0.0, 0.2, 0.0), turn),
        Transform::new(Vec3::new(0.3, 0.0, 0.0), Quat::identity()),
        Transform::new(Vec3::new(0.3, 0.0, 0.0), Quat::identity()),
        Transform::new(Vec3::new(0.0, -0.1, 0.0), Quat::identity()),
    ].to_vec();
    SkeletonDef::from_local(names(["Pelvis", "HB_Spine", "hand", "mixamorig:Finger.01", "leg"].as_slice()), [-1, 0, 1, 2, 0].to_vec(), local).unwrap()
}

fn profile() -> RagdollProfile {
    RagdollProfile::new("test")
    .with_bone(BoneProfile::new("pelvis", 10.0).with_sphere(Vec3::zero(), 0.1))
    .with_bone(BoneProfile::new("spine", 5.0).with_capsule(Vec3::zero(), Vec3::new(0.2, 0.0, 0.0), 0.05))
    .with_bone(BoneProfile::new("hand", 0.0))
    .with_bone(BoneProfile::new("finger_01", 0.5).with_sphere(Vec3::new(0.05, 0.0, 0.0), 0.02).with_joint(JointLimits::free()))
    .with_bone(BoneProfile::new("leg", 4.0).with_capsule(Vec3::zero(), Vec3::new(0.0, -0.4, 0.0), 0.06))
}

fn main() {
    println("names {} {} {}", normalized_bone_name("HB_Spine"), normalized_bone_name("mixamorig:Finger.01"), normalized_bone_name("hrsb_Calf"));

    let s = skeleton();
    let order = s.order();
    println("order {} {} {} {} {}", order[0], order[1], order[2], order[3], order[4]);
    let finger = s.bind(3);
    println("finger bind {:.2} {:.2} {:.2}", finger.p.x, finger.p.y, finger.p.z);
    // the pose in parents' frames and back
    let local = s.to_local(s.bind_pose().as_slice());
    let model = s.to_model(local.as_slice());
    println("local and back {}", model[3].p.distance(finger.p) < 1.0e-5 && local[2].p.distance(Vec3::new(0.3, 0.0, 0.0)) < 1.0e-5);

    match SkeletonDef::new(names(["a", "b"].as_slice()), [1, 0].to_vec(), [Transform::identity(), Transform::identity()].to_vec()) {
        Ok(_) => println("no cycle found"),
        Err(e) => println("{}", error_name(e)),
    }
    match SkeletonDef::new(names(["a", "b"].as_slice()), [-1].to_vec(), [Transform::identity(), Transform::identity()].to_vec()) {
        Ok(_) => println("no error"),
        Err(e) => println("{}", error_name(e)),
    }
    match SkeletonDef::new(names(["a"].as_slice()), [4].to_vec(), [Transform::identity()].to_vec()) {
        Ok(_) => println("no error"),
        Err(e) => println("{}", error_name(e)),
    }

    let p = profile();
    let b = RagdollBlueprint::new(&p, skeleton(), BoneBinding::ByName).unwrap();
    println("{} bodies, {} kg, notes {}", b.bodies.len(), b.total_mass(), b.notes.len());
    for body in &b.bodies {
        let parent = match body.parent {
            Some(i) => b.bodies[i].name.clone(),
            None => "-".to_string(),
        };
        print("{} on {}", body.name, parent);
        if let Some(j) = body.joint {
            let axis = j.limits.twist_axis.unwrap();
            print(" anchor {:.2} {:.2} {:.2} twist axis {:.2} {:.2} {:.2}", j.anchor_a.x, j.anchor_a.y, j.anchor_a.z, axis.x, axis.y, axis.z);
            // at the bind pose both bodies hold the same joint frame
            let parent_q = s.bind(b.bodies[body.parent.unwrap()].bone).q;
            let child_q = s.bind(body.bone).q;
            let same = (parent_q * j.basis_a).rotate(Vec3::x_axis()).distance((child_q * j.basis_b).rotate(Vec3::x_axis())) < 1.0e-5;
            let angles = j.angles(parent_q, child_q);
            print(" frames agree {} angles {:.3}", same, angles.twist.abs() + angles.swing.abs() + angles.tilt.abs());
        }
        println("");
    }
    println("hand has a body {}, finger's body {}", b.body_of_bone[2].is_some(), b.body_named("finger_01").unwrap());

    // by index: the same bones, names noted where they differ
    let mut renamed = profile();
    renamed.bones[1].name = "torso".to_string();
    let by_index = RagdollBlueprint::new(&renamed, skeleton(), BoneBinding::ByIndex).unwrap();
    println("by index {} bodies, notes:", by_index.bodies.len());
    for n in &by_index.notes {
        println("  {}", n);
    }

    // a bone with a body the skeleton does not have
    let missing = profile().with_bone(BoneProfile::new("tail", 1.0).with_sphere(Vec3::zero(), 0.1));
    match RagdollBlueprint::new(&missing, skeleton(), BoneBinding::ByName) {
        Ok(_) => println("bound"),
        Err(e) => println("{}", error_name(e)),
    }
    let wrong = profile().with_bone(BoneProfile::new("leg", 1.0));
    match RagdollBlueprint::new(&wrong, skeleton(), BoneBinding::ByName) {
        Ok(_) => println("bound"),
        Err(e) => println("{}", error_name(e)),
    }
    // a named parent: the leg jointed to the spine
    let rejointed = RagdollProfile::new("test")
    .with_bone(BoneProfile::new("pelvis", 10.0).with_sphere(Vec3::zero(), 0.1))
    .with_bone(BoneProfile::new("spine", 5.0).with_capsule(Vec3::zero(), Vec3::new(0.2, 0.0, 0.0), 0.05))
    .with_bone(BoneProfile::new("leg", 4.0).with_capsule(Vec3::zero(), Vec3::new(0.0, -0.4, 0.0), 0.06).with_parent("spine"));
    let r = RagdollBlueprint::new(&rejointed, skeleton(), BoneBinding::ByName).unwrap();
    let leg = &r.bodies[r.body_named("leg").unwrap()];
    let a = leg.joint.unwrap().anchor_a;
    println("leg on {} anchor {:.2} {:.2} {:.2}", r.bodies[leg.parent.unwrap()].name, a.x, a.y, a.z);
}
"#;

const BLUEPRINT_EXPECTED: &str = "\
names spine finger_01 calf
order 0 1 2 3 4
finger bind 0.00 1.80 0.00
local and back true
cycle a
lengths
parent a
4 bodies, 19.5 kg, notes 0
pelvis on -
spine on pelvis anchor 0.00 0.20 0.00 twist axis 0.00 1.00 0.00 frames agree true angles 0.000
finger_01 on spine anchor 0.60 0.00 0.00 twist axis 0.00 1.00 0.00 frames agree true angles 0.000
leg on pelvis anchor 0.00 -0.10 0.00 twist axis 0.00 -1.00 0.00 frames agree true angles 0.000
hand has a body false, finger's body 2
by index 4 bodies, notes:
  bone torso is HB_Spine in the skeleton
unbound tail
profile: two bones are named leg
leg on spine anchor -0.30 0.00 0.00
";

/// A humanoid dropped and hit stays above the ground, in its joints (within 1 cm, as Box3D's
/// joints give a little on landing) and within its limits, its bones on its bodies; it
/// settles and freezes. The budget freezes the oldest, limbs start as fast as they moved,
/// a ragdoll in the ground is lifted out, one off the world freezes, and ragdolls collide
/// with each other but not with themselves.
#[test]
#[ignore = "builds Box3D from source"]
fn ragdolls_fall_settle_and_freeze() {
    run("physics", PHYSICS, PHYSICS_EXPECTED);
}

const PHYSICS: &str = r#"
use core::sync::Arc;
use box3d::{BodyDef, ShapeDef, Transform, Vec3, World, WorldDef};
use box3d_ragdoll::{Activation, JointAngles, MappedKind, Ragdoll, RagdollEvent, RagdollSet, RagdollSettings, humanoid_blueprint};

const DT: f32 = 1.0 / 60.0;

fn deg(d: f32) -> f32 {
    d.to_radians()
}

fn ground(world: World) {
    let ground = world.create_body(&BodyDef::fixed(Vec3::new(0.0, -0.5, 0.0)));
    ground.add_box(&ShapeDef::new(), Vec3::new(20.0, 0.5, 20.0));
}

/// The lowest point of the ragdoll's shapes.
fn lowest(r: &Ragdoll) -> f32 {
    let mut y = f32::MAX;
    for (i, body) in r.blueprint().bodies.iter().enumerate() {
        let t = r.bodies()[i].transform();
        for s in &body.shapes {
            y = y.min(s.geometry.lowest(t.p, t.q));
        }
    }
    y
}

/// How far each joint's anchors are apart, at most.
fn drift(r: &Ragdoll) -> f32 {
    let mut most: f32 = 0.0;
    for (i, body) in r.blueprint().bodies.iter().enumerate() {
        if let (Some(p), Some(j)) = (body.parent, body.joint) {
            let a = r.bodies()[p].transform().apply(j.anchor_a);
            let b = r.bodies()[i].transform().apply(j.anchor_b);
            most = most.max(a.distance(b));
        }
    }
    most
}

/// How far past their Box3D limits the joints are, and how far past their ranges the hinges
/// are (which Box3D keeps exactly), in radians.
fn excess(r: &Ragdoll) -> (f32, f32) {
    let rotations = r.joint_rotations();
    let mut box3d: f32 = 0.0;
    let mut hinges: f32 = 0.0;
    for (i, body) in r.blueprint().bodies.iter().enumerate() {
        let (Some(q), Some(j)) = (rotations[i], body.joint) else { continue };
        let m = j.mapped;
        // the least slack the Box3D joint needs to allow the rotation
        let mut lo = 0.0;
        let mut hi = 1.0;
        while hi - lo > 0.001 {
            let mid = 0.5 * (lo + hi);
            if m.allows(q, mid) { hi = mid; } else { lo = mid; }
        }
        box3d = box3d.max(hi);
        if m.kind == MappedKind::Hinge {
            let angles = JointAngles::of(q);
            let past = if m.hinge_on_tilt { j.limits.tilt.excess(angles.tilt) } else { j.limits.swing.excess(angles.swing) };
            hinges = hinges.max(past);
        }
    }
    (box3d, hinges)
}

fn main() {
    let blueprint = Arc::new(humanoid_blueprint());
    let bind = blueprint.skeleton.bind_pose();
    println("humanoid: {} bones, {} bodies, {} kg", blueprint.skeleton.len(), blueprint.bodies.len(), blueprint.total_mass());

    // dropped and hit: it stays on the ground and in its joints, then settles and freezes
    {
        let world = World::new(&WorldDef::new()).unwrap();
        ground(world);
        let mut set = RagdollSet::new(RagdollSettings::default());
        let id = set.add(blueprint.clone());
        let root = Transform::from_position(Vec3::new(0.0, 0.3, 0.0));
        set.activate(world, id, bind.as_slice(), &Activation::new(root).with_impulse(Vec3::new(0.0, 0.0, -60.0), Vec3::new(0.0, 1.6, 0.0)));
        let mut low = f32::MAX;
        let mut most_drift: f32 = 0.0;
        let mut past_box3d: f32 = 0.0;
        let mut past_profile: f32 = 0.0;
        let mut on_bodies: f32 = 0.0;
        let mut settled = None;
        let mut frames = 0;
        while frames < 480 && settled.is_none() {
            world.step(DT, 8);
            set.step(DT);
            frames += 1;
            for e in set.take_events() {
                if let RagdollEvent::Settled(_, reason) = e {
                    settled = Some(reason);
                }
            }
            let r = set.get(id);
            if r.is_active() {
                low = low.min(lowest(r));
                most_drift = most_drift.max(drift(r));
                let (a, b) = excess(r);
                past_box3d = past_box3d.max(a);
                past_profile = past_profile.max(b);
                let pose = r.world_pose(1.0);
                for (i, body) in r.blueprint().bodies.iter().enumerate() {
                    on_bodies = on_bodies.max(pose[body.bone].p.distance(r.bodies()[i].transform().p));
                }
            }
        }
        let r = set.get(id);
        let head = r.world_pose(1.0)[2].p.y;
        println("above the ground {}", low > -0.05);
        println("in its joints {}, within Box3D's limits {}, hinges within their ranges {}", most_drift < 0.01, past_box3d < deg(5.0), past_profile < deg(3.0));
        println("bones on bodies {}", on_bodies < 1.0e-3);
        println("{} after {:.1} s, {}: {} bodies, head down {}", settled.unwrap(), frames as f32 * DT, r.state(), r.bodies().len(), head < 0.5);
        world.destroy();
    }

    // the budget: the third ragdoll freezes the first
    {
        let world = World::new(&WorldDef::new()).unwrap();
        ground(world);
        let mut settings = RagdollSettings::default();
        settings.max_active = 2;
        let mut set = RagdollSet::new(settings);
        let ids = [set.add(blueprint.clone()), set.add(blueprint.clone()), set.add(blueprint.clone())];
        for (k, id) in ids.iter().enumerate() {
            let root = Transform::from_position(Vec3::new(2.0 * k as f32, 0.0, 0.0));
            set.activate(world, *id, bind.as_slice(), &Activation::new(root));
        }
        print("budget:");
        for e in set.take_events() {
            match e {
                RagdollEvent::Started(id) => print(" started {}", id.index()),
                RagdollEvent::Settled(id, reason) => print(" {} {}", reason, id.index()),
            }
        }
        println(", {} active, first {}", set.active_count(), set.get(ids[0]).state());
        set.deactivate_all();
        world.destroy();
    }

    // limbs start as fast as they moved: 3 m/s along x
    {
        let world = World::new(&WorldDef::new()).unwrap();
        ground(world);
        let mut r = Ragdoll::new(blueprint.clone());
        let root = Transform::from_position(Vec3::new(0.0, 0.0, 0.0));
        let before = Transform::from_position(Vec3::new(-0.05, 0.0, 0.0));
        r.activate(world, bind.as_slice(), &Activation::new(root).with_previous(bind.as_slice(), before, DT));
        let mut fastest: f32 = 0.0;
        let mut slowest = f32::MAX;
        for b in r.bodies() {
            fastest = fastest.max(b.linear_velocity().x);
            slowest = slowest.min(b.linear_velocity().x);
        }
        println("tracked {} {}", (fastest - 3.0).abs() < 0.2, (slowest - 3.0).abs() < 0.2);
        // and the speed is capped
        let mut capped = Ragdoll::new(blueprint.clone());
        capped.activate(world, bind.as_slice(), &Activation::new(root).with_velocity(Vec3::new(0.0, 0.0, 100.0)));
        println("capped at {:.1}", capped.bodies()[0].linear_velocity().length());
        r.deactivate();
        capped.deactivate();
        world.destroy();
    }

    // lifted out of the ground when it starts in it, or not
    {
        let world = World::new(&WorldDef::new()).unwrap();
        ground(world);
        let sunk = Transform::from_position(Vec3::new(0.0, -0.1, 0.0));
        let mut r = Ragdoll::new(blueprint.clone());
        r.activate(world, bind.as_slice(), &Activation::new(sunk));
        let lifted = r.root().p.y;
        let feet = lowest(&r);
        r.deactivate();
        r.activate(world, bind.as_slice(), &Activation::new(sunk).without_lift());
        println("lift: root {:.2} feet {:.2}, without {:.2}", lifted, feet, r.root().p.y);
        r.deactivate();
        world.destroy();
    }

    // off the edge of the world: frozen once it fell too far
    {
        let world = World::new(&WorldDef::new()).unwrap();
        ground(world);
        let mut settings = RagdollSettings::default();
        settings.max_fall = 3.0;
        let mut r = Ragdoll::with_settings(blueprint.clone(), settings);
        r.activate(world, bind.as_slice(), &Activation::new(Transform::from_position(Vec3::new(100.0, 0.0, 0.0))));
        let mut frames = 0;
        let mut reason = None;
        while reason.is_none() && frames < 600 {
            world.step(DT, 8);
            reason = r.after_step(DT);
            frames += 1;
        }
        println("off the world: {} after {:.2} s", reason.unwrap(), frames as f32 * DT);
        world.destroy();
    }

    // two ragdolls collide with each other, a ragdoll never with itself
    {
        let world = World::new(&WorldDef::new()).unwrap();
        ground(world);
        let mut set = RagdollSet::new(RagdollSettings::default());
        let a = set.add(blueprint.clone());
        let b = set.add(blueprint.clone());
        set.activate(world, a, bind.as_slice(), &Activation::new(Transform::identity()));
        set.activate(world, b, bind.as_slice(), &Activation::new(Transform::from_position(Vec3::new(0.0, 2.0, 0.1))));
        let mut between = false;
        let mut within = false;
        for _ in 0..120 {
            world.step(DT, 8);
            set.step(DT);
            for id in [a, b] {
                for body in set.get(id).bodies() {
                    for c in &body.contacts() {
                        let touching = !c.manifolds.is_empty() && !c.manifolds[0].points.is_empty();
                        let (Some((ra, _)), Some((rb, _))) = (set.find_body(c.shape_a.body()), set.find_body(c.shape_b.body())) else { continue };
                        if touching {
                            if ra.index() == rb.index() { within = true; } else { between = true; }
                        }
                    }
                }
            }
        }
        println("contacts between ragdolls {}, within one {}, groups {} {}", between, within, set.get(a).group() != set.get(b).group(), set.get(a).group() < 0);
        set.deactivate_all();
        world.destroy();
    }
}
"#;

const PHYSICS_EXPECTED: &str = "\
humanoid: 13 bones, 11 bodies, 66.0 kg
above the ground true
in its joints true, within Box3D's limits true, hinges within their ranges true
bones on bodies true
Settled after 1.5 s, Frozen: 0 bodies, head down true
budget: started 0 started 1 Evicted 0 started 2, 2 active, first Frozen
tracked true true
capped at 25.0
lift: root -0.02 feet 0.00, without -0.10
off the world: Fell after 0.78 s
contacts between ragdolls true, within one false, groups true true
";

/// A powered ragdoll following its root keeps standing and bends its joints to the
/// animation's angles, then falls and settles when let go; a partial ragdoll simulates only
/// an arm while the rest follows the walking animation; a ragdoll recovers back to the
/// animation, its drawn pose blended over, and says so.
#[test]
#[ignore = "builds Box3D from source"]
fn powered_and_partial_ragdolls_follow_the_animation() {
    run("powered", POWERED, POWERED_EXPECTED);
}

const POWERED: &str = r#"
use core::sync::Arc;
use box3d::{BodyDef, Quat, ShapeDef, Transform, Vec3, World, WorldDef};
use box3d_ragdoll::{Activation, BoneMask, Ragdoll, RagdollEvent, RagdollSet, RagdollSettings, SettleReason, blend_poses, humanoid_blueprint};

const DT: f32 = 1.0 / 60.0;

fn world() -> World {
    let world = World::new(&WorldDef::new()).unwrap();
    let ground = world.create_body(&BodyDef::fixed(Vec3::new(0.0, -0.5, 0.0)));
    ground.add_box(&ShapeDef::new(), Vec3::new(20.0, 0.5, 20.0));
    world
}

/// Step `r` for `seconds`, handing it `pose` at `root` before each step.
fn run(world: World, r: &mut Ragdoll, root: Transform, pose: [Transform], seconds: f32) -> Option<SettleReason> {
    let mut t = 0.0;
    let mut last = None;
    while t < seconds {
        r.animate(root, pose, DT);
        world.step(DT, 8);
        if let Some(reason) = r.after_step(DT) {
            last = Some(reason);
        }
        t += DT;
    }
    last
}

fn main() {
    let blueprint = Arc::new(humanoid_blueprint());
    let bind = blueprint.skeleton.bind_pose();
    let root = Transform::identity();
    let head = 2;

    // powered, following its root: it keeps standing; limp, it falls
    {
        let world = world();
        let mut r = Ragdoll::new(blueprint.clone());
        r.activate(world, bind.as_slice(), &Activation::new(root).powered(1.0, true));
        let reason = run(world, &mut r, root, bind.as_slice(), 3.0);
        let pose = r.world_pose(1.0);
        println("powered: limp {} following {}, after 3 s {} {:?}, head up {}", r.is_limp(), r.is_following(), r.state(), reason, pose[head].p.y > 1.4);
        // the strength taken away, the root let go: it falls and settles
        r.set_strength(0.0);
        r.set_follow(false);
        let reason = run(world, &mut r, root, bind.as_slice(), 6.0);
        println("let go: {:?}, head down {}", reason, r.world_pose(1.0)[head].p.y < 0.6);
        world.destroy();
    }

    // powered toward a pose: the elbow bends to the animation's angle
    {
        let world = world();
        let mut r = Ragdoll::new(blueprint.clone());
        let mut bent = bind.clone();
        let elbow = blueprint.skeleton.find("forearm_l").unwrap();
        let hand = blueprint.skeleton.find("hand_l").unwrap();
        // the forearm turned forward (toward -z) by 90 degrees about the elbow
        let turn = Quat::from_axis_angle(Vec3::y_axis(), -1.5707963);
        bent[elbow].q = turn;
        bent[hand] = Transform::new(bent[elbow].p + turn.rotate(bind[hand].p - bind[elbow].p), turn);
        r.activate(world, bind.as_slice(), &Activation::new(root).powered(1.0, true));
        run(world, &mut r, root, bent.as_slice(), 2.0);
        let i = blueprint.body_named("forearm_l").unwrap();
        let p = blueprint.bodies[i].parent.unwrap();
        let j = blueprint.bodies[i].joint.unwrap();
        let angle = j.mapped.hinge_angle(j.rotation(r.bodies()[p].rotation(), r.bodies()[i].rotation())).to_degrees();
        println("elbow driven to {} (target 90)", (angle - 90.0).abs() < 10.0);
        world.destroy();
    }

    // a partial ragdoll: the left arm hangs, the rest follows the animation
    {
        let world = world();
        let mut r = Ragdoll::new(blueprint.clone());
        r.activate(world, bind.as_slice(), &Activation::new(root).with_mask(BoneMask::subtree("upperarm_l")));
        let mut simulated = 0;
        for i in 0..blueprint.bodies.len() {
            if r.is_dynamic(i) {
                simulated += 1;
            }
        }
        // the animation walks the root along x
        let mut t = 0.0;
        let mut at = root;
        while t < 1.5 {
            at = Transform::from_position(Vec3::new(t, 0.0, 0.0));
            r.animate(at, bind.as_slice(), DT);
            world.step(DT, 8);
            r.after_step(DT);
            t += DT;
        }
        let pose = r.model_pose(1.0);
        let shoulder = blueprint.skeleton.find("upperarm_l").unwrap();
        let elbow_l = blueprint.skeleton.find("forearm_l").unwrap();
        let elbow_r = blueprint.skeleton.find("forearm_r").unwrap();
        let spine = blueprint.body_named("spine").unwrap();
        println("partial: {} simulated, limp {}, {}, spine with the animation {}", simulated, r.is_limp(), r.state(), r.bodies()[spine].position().distance(at.apply(bind[1].p)) < 0.02);
        println("left elbow hangs {}, right stays {}", pose[elbow_l].p.y < pose[shoulder].p.y - 0.2, (pose[elbow_r].p.y - bind[elbow_r].p.y).abs() < 0.02);
        world.destroy();
    }

    // blending poses, and recovering back to the animation
    {
        let a = [Transform::from_position(Vec3::zero())];
        let b = [Transform::new(Vec3::new(2.0, 0.0, 0.0), Quat::from_axis_angle(Vec3::z_axis(), 1.0))];
        let m = blend_poses(a.as_slice(), b.as_slice(), 0.5);
        println("blend {:.2} {:.3}", m[0].p.x, 2.0 * m[0].q.z.atan2(m[0].q.w));

        let world = world();
        let mut set = RagdollSet::new(RagdollSettings::default());
        let id = set.add(blueprint.clone());
        set.activate(world, id, bind.as_slice(), &Activation::new(root).with_impulse(Vec3::new(0.0, 0.0, -40.0), Vec3::new(0.0, 1.5, 0.0)));
        let mut t = 0.0;
        while t < 1.0 {
            world.step(DT, 8);
            set.step(DT);
            t += DT;
        }
        let lying = set.get(id).rest_root();
        println("rest root on the ground {}, weight {}", lying.p.y.abs() < 0.15, set.get(id).physics_weight());
        set.get_mut(id).recover(0.5);
        let mut weights = Vec::new();
        let mut frames = 0;
        while set.get(id).is_active() && frames < 120 {
            set.get_mut(id).animate(lying, bind.as_slice(), DT);
            world.step(DT, 8);
            set.step(DT);
            frames += 1;
            if frames % 10 == 0 {
                weights.push(set.get(id).physics_weight());
            }
        }
        let mut falling = true;
        for k in 1..weights.len() {
            falling = falling && weights[k] < weights[k - 1];
        }
        let drawn = set.get(id).blended_model_pose(1.0, bind.as_slice());
        print("recover: {} after {} frames, weight falling {}, then {} with {} bodies, drawn as the animation {};", set.get(id).state(), frames, falling, set.get(id).physics_weight(), set.get(id).bodies().len(), drawn[head].p.distance(bind[head].p) < 1.0e-6);
        for e in set.take_events() {
            match e {
                RagdollEvent::Started(_) => print(" started"),
                RagdollEvent::Settled(_, reason) => print(" {}", reason),
            }
        }
        println("");
        world.destroy();
    }
}
"#;

const POWERED_EXPECTED: &str = "\
powered: limp false following true, after 3 s Active None, head up true
let go: Some(Settled), head down true
elbow driven to true (target 90)
partial: 2 simulated, limp false, Active, spine with the animation true
left elbow hangs true, right stays true
blend 1.00 0.500
rest root on the ground true, weight 1.0
recover: Animated after 30 frames, weight falling true, then 0.0 with 0 bodies, drawn as the animation true; started Recovered
";

/// Each joint's arcs, the cone, the axes and the skeleton reach the DebugDraw.
#[test]
#[ignore = "builds Box3D from source"]
fn debug_draw_shows_limits_and_skeleton() {
    run("ragdoll_debug", DEBUG, DEBUG_EXPECTED);
}

const DEBUG: &str = r#"
use core::sync::Arc;
use box3d::{BodyDef, DebugDraw, ShapeDef, Transform, Vec3, World, WorldDef};
use box3d_ragdoll::{Activation, AXIS_COLOR, CONE_COLOR, HINGE_COLOR, Ragdoll, SWING_COLOR, TILT_COLOR, TWIST_COLOR, draw_limits, draw_skeleton, humanoid_blueprint};

struct Counter {
    segments: Vec<(Vec3, Vec3, u32)>,
    points: i32,
}

impl DebugDraw for Counter {
    fn segment(&mut self, p1: Vec3, p2: Vec3, color: u32) {
        self.segments.push((p1, p2, color));
    }

    fn point(&mut self, _p: Vec3, _size: f32, _color: u32) {
        self.points += 1;
    }
}

impl Counter {
    fn count(&self, color: u32) -> i32 {
        let mut n = 0;
        for s in self.segments.iter() {
            if s.2 == color {
                n += 1;
            }
        }
        n
    }

    fn finite(&self) -> bool {
        for s in self.segments.iter() {
            let d = s.1 - s.0;
            if !(s.0.x.is_finite() && s.0.y.is_finite() && s.0.z.is_finite() && d.length().is_finite()) {
                return false;
            }
        }
        true
    }
}

fn main() {
    let blueprint = Arc::new(humanoid_blueprint());
    let bind = blueprint.skeleton.bind_pose();
    let world = World::new(&WorldDef::new()).unwrap();
    let ground = world.create_body(&BodyDef::fixed(Vec3::new(0.0, -0.5, 0.0)));
    ground.add_box(&ShapeDef::new(), Vec3::new(20.0, 0.5, 20.0));
    let mut r = Ragdoll::new(blueprint.clone());

    // nothing to draw before it is simulated
    let mut c = Counter { segments: Vec::new(), points: 0 };
    draw_limits(&r, &mut c, 0.2);
    println("inactive: {} segments", c.segments.len());

    r.activate(world, bind.as_slice(), &Activation::new(Transform::identity()));
    let mut c = Counter { segments: Vec::new(), points: 0 };
    draw_limits(&r, &mut c, 0.2);
    // 4 hinges (knees, elbows) and 6 balls, one arc of 16 steps plus two spokes each
    println("hinge {} swing {} tilt {} cone {} twist {} axis {}", c.count(HINGE_COLOR), c.count(SWING_COLOR), c.count(TILT_COLOR), c.count(CONE_COLOR), c.count(TWIST_COLOR), c.count(AXIS_COLOR));

    // every spoke is the radius long, the twist axis 1.4 times it
    let mut spokes = true;
    for s in c.segments.iter() {
        let l = (s.1 - s.0).length();
        if s.2 == TWIST_COLOR && (l - 0.28).abs() > 1.0e-4 {
            spokes = false;
        }
        if s.2 == AXIS_COLOR && (l - 0.1).abs() > 1.0e-4 {
            spokes = false;
        }
    }
    println("lengths right: {}", spokes);

    // at the bind pose the knee's twist axis points down, and the knee's arc starts there
    let calf = blueprint.body_named("calf_l").unwrap();
    let mut twists = Vec::new();
    for s in c.segments.iter() {
        if s.2 == TWIST_COLOR {
            twists.push((s.1 - s.0).normalize());
        }
    }
    // the root body has no joint, so joint k is body k + 1
    let joint = calf - 1;
    let down = twists[joint];
    println("calf twist axis down: {}", down.y < -0.999);

    for _ in 0..90 {
        world.step(1.0 / 60.0, 8);
        r.after_step(1.0 / 60.0);
    }
    let mut c = Counter { segments: Vec::new(), points: 0 };
    draw_limits(&r, &mut c, 0.2);
    println("after falling: {} segments, finite {}", c.segments.len(), c.finite());

    let mut c = Counter { segments: Vec::new(), points: 0 };
    let pose = r.world_pose(1.0);
    draw_skeleton(&blueprint.skeleton, pose.as_slice(), &mut c, 0xffffff);
    println("skeleton: {} segments, {} points", c.segments.len(), c.points);
}
"#;

const DEBUG_EXPECTED: &str = "\
inactive: 0 segments
hinge 72 swing 108 tilt 108 cone 192 twist 10 axis 10
lengths right: true
calf twist axis down: true
after falling: 500 segments, finite true
skeleton: 12 segments, 13 points
";

/// A profile and settings written with core::ron read back, and missing fields take their defaults.
#[test]
#[ignore = "builds Box3D from source"]
fn profiles_and_settings_load_from_ron() {
    run("ragdoll_ron", RON, RON_EXPECTED);
}

const RON: &str = r#"
use core::ron;
use box3d_ragdoll::{RagdollProfile, RagdollSettings, humanoid};

fn main() {
    let profile = humanoid();
    let text = ron::to_string_pretty(&profile).unwrap();
    let back: RagdollProfile = ron::from_str(text.as_str()).unwrap();
    let again = ron::to_string_pretty(&back).unwrap();
    println("bones {} mass {} same text {} valid {}", back.bones.len(), back.total_mass(), text == again, back.validate().is_ok());
    println("names {} {}", back.bones[0].name, back.bones[back.bones.len() - 1].name);

    // a profile written by hand: missing fields take their defaults
    let small: RagdollProfile = ron::from_str("(name: \"stick\", bones: [(name: \"root\", mass: 2.0), (name: \"tip\", mass: 1.0, shapes: [(geometry: Sphere(center: (x: 0.0, y: 0.1, z: 0.0), radius: 0.05))], parent: Some(\"root\"))])").unwrap();
    println("stick: {} bones, tip strength {}, tip joint {}", small.bones.len(), small.bones[1].strength, small.bones[1].joint.is_none());

    let settings: RagdollSettings = ron::from_str("(max_active: 4)").unwrap();
    println("settings: max_active {} max_sim_seconds {}", settings.max_active, settings.max_sim_seconds);
}
"#;

const RON_EXPECTED: &str = "\
bones 13 mass 66.0 same text true valid true
names pelvis hand_r
stick: 2 bones, tip strength 1.0, tip joint true
settings: max_active 4 max_sim_seconds 6.0
";
