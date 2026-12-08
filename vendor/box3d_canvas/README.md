# box3d_canvas

[Box3D](../box3d)'s debug drawing on [`canvas`](../canvas): `CanvasDraw` is a
`box3d::DebugDraw` that draws a physics world (shapes, joints, contacts, bounds) with canvas's
immediate 3D, for programs on SDL3 and OpenGL. It draws what `box3d_raylib::RaylibDraw` draws,
with the same segment counts. [`vendor/gamekit_sdl/examples/physics`](../gamekit_sdl/examples/physics/main.ebe)
draws a world with it, in a gamekit_sdl window with an ImGui panel.

```ebe
let vp = camera.view_projection(aspect);
let mut draw = CanvasDraw::new(eye, vp, viewport_rect);
canvas::begin_3d(camera.view(), camera.projection_matrix(aspect));
world.draw(&mut draw, &options);
canvas::end_3d();
draw.draw_labels(); // the text, in 2D, after the 3D
```

```toml
[dependencies]
box3d_canvas = { path = "../../vendor/box3d_canvas" }
```
