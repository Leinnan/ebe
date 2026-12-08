# Box3D on raylib

Draws a [box3d](../box3d/README.md) world with [raylib](../raylib/README.md), and converts
between the two packages' vectors and rotations.

```toml
[dependencies]
box3d = { path = "../vendor/box3d" }
box3d_raylib = { path = "../vendor/box3d_raylib" }
raylib = { path = "../vendor/raylib" }
```

```ebe
let mut draw = RaylibDraw::new(camera);
raylib::begin_mode_3d(camera);
world.draw(&mut draw, &DrawOptions::new());
raylib::end_mode_3d();
draw.draw_labels();
```

`RaylibDraw` draws spheres and capsules see-through with their outlines, hulls (boxes among
them) as their edges, and joints, contacts and bounds as lines. The triangles of meshes,
height fields and compounds' meshes are filled, shaded by how they face `light`, with their
edges on top; `fill_alpha` (0 for edges only) and `triangle_edges` change that. A shape's
triangles go to raylib in a few batches, so a terrain of thousands stays quick, and
`DrawOptions::around(camera_target, radius)` draws only those near the camera.

`vector3`, `vec3`, `quaternion` and `quat` convert values; `push_transform` and
`pop_transform` place what raylib draws next at a body's transform.
[`examples/physics`](examples/physics/main.ebe) and
[`examples/terrain`](examples/terrain/main.ebe) use it.

## Ragdolls of raylib models

With [box3d_ragdoll](../box3d_ragdoll/README.md), `skeleton_of(&model)` reads a model's bones
(names, parents and bind poses in the model's frame) as a `SkeletonDef` to bind a ragdoll
profile to, `model_pose(&model)` gives the pose the model is in now (to activate and animate a
ragdoll from), and `set_model_pose(&mut model, pose)` puts it in the ragdoll's pose, keeping
each bone's scale, and updates its bone matrices; skin it with `model.skin_on_cpu()` for
raylib's default shader. `raylib_transform` and `box3d_transform` convert single transforms.
[`vendor/box3d_ragdoll/examples/ragdoll`](../box3d_ragdoll/examples/ragdoll/main.ebe) uses them.

```ebe
let skeleton = box3d_raylib::skeleton_of(&model).unwrap();
let blueprint = Arc::new(RagdollBlueprint::new(&profile, skeleton, BoneBinding::ByName).unwrap());
// ...
box3d_raylib::set_model_pose(&mut model, ragdoll.model_pose(alpha).as_slice());
```
