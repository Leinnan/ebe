# canvas

Immediate drawing on OpenGL 3.3 / OpenGL ES 3.0 (WebGL 2): what raylib's 2D drawing and rlgl's
immediate 3D did, for a program that owns its GL context (SDL3) or shares one with a renderer.
The calls keep raylib's names and arguments, so a game moving off raylib changes `raylib::` to
`canvas::` and its colour and rectangle types to [`gfx_core`](../gfx_core)'s.

```ebe
canvas::set_screen(fb_width, fb_height, width as f32, height as f32);
canvas::clear_background(Color::black());
canvas::draw_rectangle_rec(Rect::new(10.0, 10.0, 200.0, 40.0), Color::rgb(30, 30, 40));
canvas::draw_text_ex(font, "Hello", Vec2::new(20.0, 18.0), 24.0, 1.0, Color::white());
canvas::flush();
```

- **One batch.** Every call adds to it; it is drawn when the texture, shader, blend, scissor,
  view or primitive changes, at `flush()`, or when another renderer asks first (hand
  `canvas::flush` to [`engine3d_sdl::set_flush`](../engine3d_sdl) so the two keep their order).
- **2D:** rectangles (rotated, gradients, outlines), circles and sectors, lines, triangles,
  textures (`draw_texture_pro` and the rest), in the window's logical pixels from its top left.
  `begin_view_2d` moves the origin to a split-screen view and clips to it; `begin_scissor_mode`
  and `begin_blend_mode` as in raylib.
- **Colours** are sRGB bytes, blended as they are, as raylib drew them.
- **Shaders** (`load_shader`, `begin_shader_mode`, `set_shader_value_*`) take raylib's inputs:
  `vertexPosition`, `vertexTexCoord`, `vertexColor`, `texture0`, `colDiffuse`, `mvp`. A source
  without a `#version` line gets the platform's.
- **Text:** TrueType fonts from bytes (`load_font_from_memory`, stb_truetype) laid out exactly
  as raylib's `DrawTextEx` and `MeasureTextEx`; `set_default_font` for `draw_text`.
- **3D** between `begin_3d(view, projection)` and `end_3d()`: lines, triangles, cubes, spheres,
  cylinders, capsules, bounding boxes and grids for gizmos and debug drawing, depth-tested
  unless `set_depth_test(false)`.
- **Capture:** `read_screen()` gives the framebuffer as a `gfx_core::Image`.

A GL context must be current on the thread; the state is per thread.

```toml
[dependencies]
canvas = { path = "../../vendor/canvas" }
```
