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
them) as their edges, and joints, contacts and bounds as lines. `vector3`, `vec3`,
`quaternion` and `quat` convert values; `push_transform` and `pop_transform` place what raylib
draws next at a body's transform. [`examples/physics`](../../examples/physics/src/main.ebe)
uses it.
