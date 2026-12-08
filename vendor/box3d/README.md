# Box3D for Ebe

[Box3D](https://github.com/erincatto/box3d), Erin Catto's 3D physics engine for games,
compiled from its sources with the package: there is nothing to install. Upstream calls it
alpha software.

```toml
[dependencies]
box3d = { path = "../vendor/box3d" }
```

```ebe
use box3d::{BodyDef, ShapeDef, Vec3, World, WorldDef};

fn main() {
    let world = World::new(&WorldDef::new()).unwrap();
    let ground = world.create_body(&BodyDef::fixed(Vec3::new(0.0, -1.0, 0.0)));
    ground.add_box(&ShapeDef::new(), Vec3::new(20.0, 1.0, 20.0));

    let body = world.create_body(&BodyDef::dynamic(Vec3::new(0.0, 4.0, 0.0)));
    body.add_box(&ShapeDef::new(), Vec3::splat(0.5));

    for _ in 0..120 {
        world.step(1.0 / 60.0, 4);
    }
    println("the box rests at {:.2}", body.position().y);   // 0.50
    world.destroy();
}
```

## What is in it

- **Worlds, bodies, shapes.** A `World` from a `WorldDef`; bodies from a `BodyDef` (static,
  kinematic or dynamic); shapes from a `ShapeDef`: spheres, capsules, boxes, convex `Hull`s
  (from points, cylinders, cones, rocks), and for static bodies triangle `Mesh`es,
  `HeightField`s and baked `Compound`s. Each body, shape and world has the getters and setters
  of the C API under snake_case names (`b3Body_GetLinearVelocity` is
  `Body::linear_velocity`).
- **Level geometry.** `Mesh::from_buffers` makes a triangle mesh of plain buffers (`[f32]`
  positions, x, y, z after each other, and `[u32]` indices), as a level file or a renderer
  keeps one; `Mesh::new` takes `Vec3`s and `i32`s. Both check the indices, and find the edges
  between triangles so bodies slide across them without catching. `HeightField::from_grid`
  makes terrain of a row-major grid and a cell size (see below). `CompoundDef::add_mesh` puts
  meshes, placed, scaled and mirrored, into a compound beside spheres, capsules and hulls.
- **Contacts.** `Body::contacts` and `Shape::contacts` copy out the manifolds of what touches:
  per point the world `point`, `separation`, impulses, approach speed and the mesh
  `triangle_index`. `Body::contacts_seen_from_here` turns each so that `shape_a` is the
  body's and normals point away from it; `ContactData::seen_from`, `other`, `deepest` and
  `total_normal_impulse` help read one.
- **Body state.** `Body::capture_state` gives a `BodyState` (position, rotation, linear and
  angular velocity, awake) and `Body::apply_state` puts it back, for a respawn, a teleport or
  stepping again from a moment. Stepping again is the same to the bit for a body in the air;
  for one resting on something it is close, as contacts keep their impulses from the steps
  before.
- **Joints.** All thirteen kinds: distance, filter, motion lock, motor, mover, parallel, pogo,
  prismatic, revolute, spherical, tire, weld and wheel. Each has a definition with Box3D's
  defaults (`RevoluteJointDef::new(a, b)`), a `World::create_.._joint` method and a typed
  joint (`RevoluteJoint`) with its own methods; `Joint::as_revolute` and the others get one
  from a plain `Joint`.
- **Queries.** `World::cast_ray_closest`, `cast_ray` and `cast_ray_all`, `cast_shape`,
  `overlap_aabb` and `overlap_shape` (closures are called for each shape found), and for
  characters `cast_mover` and `collide_mover`.
- **Moving characters.** `solve_planes` slides a mover along the planes `collide_mover`
  found (`MoverPlane::rigid` / `soft` make `CollisionPlane`s), and `clip_vector` takes out
  of its velocity what drives into them. `HullCache` makes each cylinder hull once for the
  many shapes of one size.
- **Events and callbacks.** After each step: `contact_events` (began, ended, hits),
  `sensor_events`, `body_moves` and `joint_events`. `set_custom_filter` and `set_pre_solve`
  take closures, which run on the world's threads.
- **Debug drawing.** `World::draw` hands what is in the world to a `DebugDraw`: lines,
  solids, and the triangles of meshes, height fields and compounds' meshes. Only the triangles
  inside `DrawOptions::bounds` are handed out, so `DrawOptions::around(camera, 40.0)` keeps a
  large terrain cheap. `box3d_raylib` has a `DebugDraw` for raylib.
- **Recordings.** A `Recording` holds what was done to a world; `validate_replay` checks that
  it replays to the same results, and a `Player` steps through it.
- **Math.** `Vec3`, `Quat`, `Transform`, `Matrix3`, `AABB` and `Plane`, laid out as Box3D's,
  with operators.
- **The C API.** `box3d::sys` declares every function and struct of the headers under the C
  names; the constants are in `box3d` without `b3_` and `B3_` (`DYNAMIC_BODY`,
  `MAX_WORKERS`). Box3D's callbacks take structs by value (a ray cast's hit point and normal,
  a debug-draw table), which C can hand to Ebe functions directly.

## Height fields

A height field lies in the x-z plane of its body, from the body's origin out to the far
corner. Its grid has `count_x` points along x (columns) and `count_z` along z (rows), and
the heights are given **row after row**: the point in column `ix` and row `iz` is
`heights[iz * count_x + ix]` and stands at `(ix * cell, height, iz * cell)`.

```ebe
// 3 rows of 4: the first 4 heights are the row at z = 0
let field = HeightField::from_grid(heights.as_slice(), 4, 3, 2.0).unwrap();
let size = field.bounds().upper;                     // (6, highest, 4)
let terrain = world.create_body(&BodyDef::fixed(center - Vec3::new(size.x, 0.0, size.z) * 0.5));
terrain.add_height_field(&ShapeDef::new(), &field);
```

A grid kept column-major, as `heights[ix][iz]` (parry's order), must be transposed first.
Box3D keeps each height in 16 bits between the lowest and the highest, so heights come back
within `(highest - lowest) / 65535`. `HeightField::new` takes a scale per axis instead of one
cell size.

## Handles

`World`, `Body`, `Shape`, `Joint` and `Contact` are ids: a copy refers to the same thing,
which is released once, with `destroy`; destroying a world destroys everything in it.
`raw()` gives the id for `box3d::sys` and `from_raw` makes a handle of one. A `Hull` is freed
when it is dropped, since a shape copies it; a `Mesh`, `HeightField` or `Compound` is shared
by the shapes made of it, and the world keeps each one it uses until it is destroyed.

## Examples

[`vendor/box3d_raylib/examples/physics`](../box3d_raylib/examples/physics/main.ebe) is a pyramid of crates to knock
over; [`vendor/box3d_raylib/examples/terrain`](../box3d_raylib/examples/terrain/main.ebe) a height-field hill, a road
with walls made of plain buffers and a compound with a mesh, drawn by `box3d_raylib`, with a
sled whose contacts are shown.
[`vendor/box3d_ragdoll/examples/ragdoll`](../box3d_ragdoll/examples/ragdoll/main.ebe) knocks over skinned characters and
powered dummies with [box3d_ragdoll](../box3d_ragdoll/README.md), ragdolls on Box3D's joints.

## Threads

`WorldDef::workers` above one steps the world on a pool of that many threads, which the world
makes for itself and stops in `destroy`. Box3D's results do not depend on the number of
threads or the platform, so a recording made anywhere replays anywhere.

## In the browser

With `ebe build --target wasm32-emscripten` Box3D is compiled to WebAssembly with SIMD, and a
world steps on one thread whatever `workers` says.

## Regenerating the declarations

`native/README.md` says which files of Box3D are vendored, and `native/api/README.md` how the
description of its headers, `src/sys/ffi.ebe`, `src/enums.ebe` and `native/shim/inline.c` are
made again when Box3D is updated.
