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
- **Joints.** All thirteen kinds: distance, filter, motion lock, motor, mover, parallel, pogo,
  prismatic, revolute, spherical, tire, weld and wheel. Each has a definition with Box3D's
  defaults (`RevoluteJointDef::new(a, b)`), a `World::create_.._joint` method and a typed
  joint (`RevoluteJoint`) with its own methods; `Joint::as_revolute` and the others get one
  from a plain `Joint`.
- **Queries.** `World::cast_ray_closest`, `cast_ray` and `cast_ray_all`, `cast_shape`,
  `overlap_aabb` and `overlap_shape` (closures are called for each shape found), and for
  characters `cast_mover` and `collide_mover`.
- **Events and callbacks.** After each step: `contact_events` (began, ended, hits),
  `sensor_events`, `body_moves` and `joint_events`. `set_custom_filter` and `set_pre_solve`
  take closures, which run on the world's threads.
- **Debug drawing.** `World::draw` hands what is in the world to a `DebugDraw`;
  `box3d_raylib` has one for raylib.
- **Recordings.** A `Recording` holds what was done to a world; `validate_replay` checks that
  it replays to the same results, and a `Player` steps through it.
- **Math.** `Vec3`, `Quat`, `Transform`, `Matrix3`, `AABB` and `Plane`, laid out as Box3D's,
  with operators.
- **The C API.** `box3d::sys` declares every function and struct of the headers under the C
  names; the constants are in `box3d` without `b3_` and `B3_` (`DYNAMIC_BODY`,
  `MAX_WORKERS`). Box3D's callbacks take structs by value (a ray cast's hit point and normal,
  a debug-draw table), which C can hand to Ebe functions directly.

## Handles

`World`, `Body`, `Shape`, `Joint` and `Contact` are ids: a copy refers to the same thing,
which is released once, with `destroy`; destroying a world destroys everything in it.
`raw()` gives the id for `box3d::sys` and `from_raw` makes a handle of one. A `Hull` is freed
when it is dropped, since a shape copies it; a `Mesh`, `HeightField` or `Compound` is shared
by the shapes made of it, and the world keeps each one it uses until it is destroyed.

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
