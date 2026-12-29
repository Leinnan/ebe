# Ragdolls for Box3D

Ragdolls of skeletons in a [box3d](../box3d/README.md) world: a character that is hit or dies
falls as a chain of bodies jointed within its joints' limits, settles and freezes, and can get
up again. A ragdoll can also be **powered**, its joints pulled toward an animation's pose so
that it keeps standing and still reacts to hits, or **partial**, an arm simulated while the
rest of the character follows the animation.

It covers what [`bevy_mev_ragdoll`](https://github.com/Leinnan/bevy_mev_toolkit) does for
Avian, with the same profile format and defaults, and adds powered and partial ragdolls (see
"Compared with bevy_mev_ragdoll" below). It depends only on `box3d`;
[ebegine_box3d](../ebegine_box3d/README.md) reads an ebegine model's skeleton and pose for it,
and [box3d_raylib](../box3d_raylib/README.md) a raylib model's.

```toml
[dependencies]
box3d = { vendor = true }
box3d_ragdoll = { vendor = true }
```

## Quick start

```ebe
use core::sync::Arc;
use box3d_ragdoll::{Activation, BoneBinding, RagdollBlueprint, RagdollSet, RagdollSettings};

// once: the profile bound to the model's skeleton
let blueprint = Arc::new(RagdollBlueprint::new(&profile, skeleton, BoneBinding::ByName).unwrap());
let mut ragdolls = RagdollSet::new(RagdollSettings::default());
let id = ragdolls.add(blueprint.clone());

// when the character is hit: from its pose now (one transform a bone, in the model's frame)
let activation = Activation::new(root)
    .with_previous(last_pose.as_slice(), last_root, dt) // keep the limbs' speeds
    .with_impulse(direction * 120.0, hit_point);
ragdolls.activate(world, id, pose.as_slice(), &activation);

// every frame
world.step(dt, 8);
ragdolls.step(dt);
for event in ragdolls.take_events() { /* Started, Settled(id, reason) */ }
let pose = ragdolls.get(id).model_pose(alpha); // draw the model in this pose at its root
```

`humanoid()` and `humanoid_skeleton()` make a 66 kg humanoid in a T-pose without a model, for
tests and dummies and as a start for a profile of your own.

## Profiles

A `RagdollProfile` is a list of `BoneProfile`s: a bone's name, its mass in kilograms, its
shapes (capsules, spheres and boxes in the bone's frame) and its joint's `JointLimits`. The
limits are three asymmetric `AngleRange`s in the joint's frame, whose x axis is the
`twist_axis` and y axis the `tilt_axis` (in the model's frame at the bind pose, or found from
the bone's shape and children when left out):

- **swing** turns the bone's x axis toward z (bending forward and back),
- **tilt** turns it toward y (bending sideways),
- **twist** turns the bone about its own x axis.

A bone with no mass and no shapes has no body: the bodies below it are jointed to the body
above it, past it, and it keeps its place relative to its parent while the ragdoll falls.
`mirror("_l", "_r")` adds the right side from the left; `validate()` says what is wrong with
a profile. Every type is reflected, so a profile and the settings load from RON or JSON,
fields left out taking their defaults:

```ron
(name: "stick", bones: [
    (name: "root", mass: 2.0),
    (name: "tip", mass: 1.0, parent: Some("root"),
     shapes: [(geometry: Sphere(center: (x: 0.0, y: 0.1, z: 0.0), radius: 0.05))]),
])
```

`RagdollBlueprint::new` binds a profile to a `SkeletonDef` (bone names, parents and bind poses
in the model's frame), by index or by name. Names are compared normalized: lowercase,
without a `prefix:` and without `hrsb_` or `hb_`, with `.` as `_`. The blueprint's `notes` say
which names did not match.

## Joint limits on Box3D's joints

Box3D's own joints hold the limits; nothing in Box3D is patched.

- A joint becomes a **revolute joint** when its kind is `JointKind::Hinge`, or when its twist
  range and at least one of its swing and tilt ranges are 5° wide or less (a knee, an elbow).
  The joint turns through the wider of swing and tilt, with that range as its limits: about the
  tilt axis for swing, or about the axis perpendicular to the twist and tilt axes for tilt. The
  other two angles are fixed at the middle of their ranges.
- Every other joint becomes a **spherical joint**. Its cone points at the middle of the swing
  and tilt ranges and is as wide as the wider half of them, so it covers both ranges and a
  little more where they differ. Its twist limits are the twist range.

`map_limits` returns a `MappedJoint` that says which joint was chosen and how much further
than the narrower range the cone lets a ball go (`cone_covers`, in radians). Box3D measures a spherical joint's twist from the
cone's middle. That equals the profile's twist at the bind pose, but drifts from it when the
joint is far from there, as a shoulder raised high is. Each joint also has friction: a motor
with no speed and `joint_friction` of torque, so a ragdoll settles rather than wobbles.

Box3D's joints are soft, at 60 Hz with a damping ratio of 2 (`joint_hertz` and
`joint_damping_ratio`). A ragdoll hit hard can pass its limits by a few degrees for a step,
and its joints can drift apart by millimetres. Step with 8 substeps (`world.step(dt, 8)`).

## The life of a ragdoll

`Ragdoll::activate` (or `RagdollSet::activate`) creates a body for each physical bone. Its
density comes from the bone's mass and shapes' volume, at least `min_body_mass`. The bodies
start where the pose puts them, moving as the pose moved since `with_previous`, plus
`with_velocity`, at most `max_speed`. An impulse at a point pushes the body nearest it.
Unless `without_lift`, a ragdoll whose lowest point is in the ground is lifted out of it
first, at most `max_lift`.

A ragdoll never collides with itself, but does with other ragdolls: each takes a negative
collision group of its own. `after_step` (or `RagdollSet::step`) freezes a limp ragdoll once
it has been still for `settle_seconds`, after `max_sim_seconds`, when it has fallen
`max_fall` below where it started, or when its bodies' transforms are no longer numbers.
Freezing removes the bodies and keeps the last pose. A `RagdollSet` simulates at most
`max_active` at once and freezes the oldest to make room. `world_pose`, `model_pose` and
`local_pose` read the pose back, interpolated by `alpha` between the last two steps.

`draw_limits` draws each joint's ranges (orange swing and cyan tilt arcs, the yellow cone,
magenta hinge arcs) and the child's twist (white) and tilt (green) axes with any `DebugDraw`.
`draw_skeleton` draws a pose.

## Powered and partial ragdolls

- `Activation::powered(strength, follow)`, or `set_strength` and `set_follow` later, makes a
  ragdoll follow the pose that `animate(root, pose, dt)` hands it before each step. Each
  joint's spring pulls toward the animation's rotation at `drive_hertz` × strength × the
  bone's `strength`. With `follow`, a motor joint pulls the root body to the animation's root
  through a kinematic anchor, so the character keeps standing.
- `with_mask(BoneMask::subtree("upperarm_l"))` simulates only the bones below that one. The
  others are kinematic bodies moved to the animation, which still push what they touch.
- `recover(seconds)` goes back to the animation. The springs strengthen while
  `physics_weight` falls from 1 to 0; draw `blended_model_pose(alpha, animation)` meanwhile.
  At the end the bodies are removed and `after_step` says `SettleReason::Recovered`.
  `rest_root()` is where the model stands up: under the root body, turned as it is.

Only a limp ragdoll (not powered, not following, every bone simulated) settles or times out
by itself.

## Compared with bevy_mev_ragdoll

| bevy_mev_ragdoll | box3d_ragdoll |
|---|---|
| `RagdollProfile`, bones with capsules and spheres, `JointLimits` (twist, swing, tilt) | the same, plus boxes, `JointKind`, a bone `strength` and `mirror` |
| `SkeletonDef`, `RagdollBlueprint`, by index or by normalized name, bodiless bones | the same |
| one custom XPBD joint with exact asymmetric limits | Box3D's revolute joints (exact) and spherical joints (a cone over the ranges) |
| no self-collision, ragdolls collide with each other, at most 16 at once by collision bits | the same with collision groups, with no limit on how many |
| activation with velocity, impulse at a point, tracked limb velocity, ground lift | the same |
| freezes when settled, timed out, fallen or not finite; `max_active` evicts the oldest | the same, with events in a `RagdollSet` |
| interpolated writeback | `world_pose`, `model_pose`, `local_pose` |
| limit gizmos | `draw_limits` and `draw_skeleton` for any `DebugDraw` |
| no motors | powered ragdolls with a followed root, partial ragdolls, blending and recovering |
| | `humanoid()` and its skeleton; profiles and settings from RON or JSON |

## Example

[`examples/ragdoll`](examples/ragdoll/main.ebe) has walking greenmen (a skinned
glTF model, its skeleton read with `ebegine_box3d::skeleton_of`) to knock over or hit in one
limb, powered humanoid dummies to push or knock out, the limits drawn, and G to get everything
up again.
