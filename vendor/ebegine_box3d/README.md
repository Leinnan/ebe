# Box3D on the ebegine engine

What a [Box3D](../box3d) world holds, drawn as the gizmos of [ebegine](../ebegine), and
ragdolls ([box3d_ragdoll](../box3d_ragdoll)) of the engine's models. On the desktop and in a
browser.

```toml
[dependencies]
ebegine = { path = "../../vendor/ebegine" }
ebegine_box3d = { path = "../../vendor/ebegine_box3d" }
box3d = { path = "../../vendor/box3d" }
```

```rust
use ebegine_box3d::PhysicsDraw;

let mut physics_draw = PhysicsDraw::new();
// each frame, between `gizmos.begin()` and `gizmos.flush(..)`:
physics_draw.eye = eye;
physics_draw.draw(world, &mut gizmos, &DrawOptions::around(box3d::Vec3::from_math3d(eye), 40.0));
// the names and numbers Box3D wrote, with whatever the game writes text with:
for label in physics_draw.labels().iter() {
    if let Some(at) = camera.world_to_screen(label.at, viewport) {
        font.draw(&mut draw, label.text.as_str(), at, 16.0, 0.0, label.color);
    }
}
```

* `PhysicsDraw::draw(world, &mut gizmos, &options)` is `World::draw` onto an
  `ebegine::gizmos::Gizmos`: spheres and capsules filled see-through with their outlines,
  hulls as their edges, the triangles of meshes and height fields shaded by how they face
  `light`, with their edges a little toward `eye`. `fill_alpha`, `triangle_edges` and
  `axis_length` change how.
* `labels()` is the text of the last drawing, each with its place in the world and its
  colour.
* `color(rgb, alpha)` is a Box3D colour as `gfx_core::Color`. Vectors, rotations,
  transforms and boxes turn into those of `core::math3d` with Box3D's own `to_math3d` and
  `from_math3d`.
* `skeleton_of(&model)` is the skeleton of an `ebegine::render::Model` as `box3d_ragdoll`
  binds a profile to; `pose_of(&pose)` a `Pose` as a ragdoll is started from and follows;
  `set_pose(&mut pose, transforms)` puts a pose where a ragdoll is, each bone keeping its
  size. Draw the model with `model.draw_posed(..)` afterwards.

`vendor/ebegine_imgui/examples/tools` draws a pile of crates and balls this way; the tests are in
`tests/ebegine_extras`.
