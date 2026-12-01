# raylib for Ebe

[raylib](https://www.raylib.com) 6.2, a library for games and graphics programs: a window,
2D and 3D drawing, textures, fonts, shaders, models, input and audio. It is built from the
unmodified sources in `native/raylib` with the package; there is nothing to install.

```toml
[dependencies]
raylib = { path = "../../vendor/raylib" }
```

```rust
use raylib;
use raylib::{Camera3D, Color, Vector3};

fn main() {
    raylib::init_window(800, 450, "Hello");
    raylib::set_target_fps(60);
    let camera = Camera3D::perspective(Vector3::new(4.0, 4.0, 4.0), Vector3::zero(), 45.0);
    while !raylib::window_should_close() {
        raylib::begin_drawing();
        raylib::clear_background(Color::ray_white());
        raylib::begin_mode_3d(camera);
        raylib::draw_cube(Vector3::zero(), 1.0, 1.0, 1.0, Color::red());
        raylib::draw_grid(10, 1.0);
        raylib::end_mode_3d();
        raylib::draw_text("a red cube", 10, 10, 20, Color::dark_gray());
        raylib::end_drawing();
    }
    raylib::close_window();
}
```

## What is in it

* **All of the C API, under the C names.** `src/ffi.ebe` declares every function of
  `raylib.h` and `rlgl.h` (`raylib::DrawTexturePro`, `raylib::rlLoadFramebuffer`), called in
  `unchecked`; `src/structs.ebe` the structs, laid out as in C, with fields in snake case
  (`mesh.vertex_count`); `src/enums.ebe` the enumerations as constants under their C names
  (`raylib::KEY_SPACE`, `raylib::TEXTURE_FILTER_POINT`). `Texture2D` is `Texture`,
  `RenderTexture2D` is `RenderTexture`, `Camera` is `Camera3D`. Not declared:
  `SetTraceLogCallback` (a `va_list`), `GetFileModTime` (a C `long`) and two functions that
  pass rlgl's render batch by value.
* **Safe functions in snake case** for what programs use every day, without `unchecked` and
  with `str` for text: `load_texture(path)` returns a `Result`, `draw_texture_pro(..)`,
  `load_font_ex(path, size)`, `draw_text_ex(..)`, `begin_mode_3d(camera)`,
  `draw_billboard_pro(..)`, `load_shader_from_memory(vs, fs)`, `set_shader_value_vec3(..)`,
  `play_sound(..)`. Getters drop the `Get`: `frame_time()`, `mouse_delta()`.
* **Math in Ebe.** `Vector2`, `Vector3` and `Vector4` add, subtract and scale with operators
  and have `dot`, `cross`, `length`, `normalize`, `lerp`, `distance`; `Quaternion`
  (`from_axis_angle`, `from_rotation_y`, `from_euler`, `slerp`, `rotate`, `*`), `Matrix`
  (`translate`, `rotate`, `scale`, `look_at`, `perspective`, `*`) and `Transform` follow
  raymath's conventions, and a test checks them against raymath. `Color` has `hex`,
  `from_hsv`, `lerp`, `with_alpha` and the named colours (`Color::ray_white()`).

## In the browser

`ebe run --target wasm32-emscripten` builds a raylib program for the browser and serves it
(see [Building for the browser](../../docs/packages-and-native.md#building-for-the-browser)).
raylib draws with WebGL 2 there, and a `while !raylib::window_should_close()` loop works as
on the desktop: the package links with Emscripten's ASYNCIFY, so each frame gives the
browser its turn. Files the program loads go in with `--preload-file` in the project's
`[native.emscripten]` section. GLSL for both sides needs its `#version` line chosen per
target (`#version 330` on the desktop, `#version 300 es` with precisions in the browser),
as gamekit's `light::glsl` does.

## Handles

Images, textures, fonts, shaders, meshes, models and sounds are handles, as in C: copying one
does not copy what it stands for, and each is unloaded once with its `unload_` function.
Unload GPU resources before `close_window`.

## Regenerating the declarations

`src/ffi.ebe`, `src/structs.ebe` and `src/enums.ebe` come from `native/api/*.json` (see the
README there). After changing raylib, run `UPDATE_EXPECT=1 cargo test -p ebe-engine --test
raylib`; `cargo test -p ebe-engine --test raylib -- --ignored` builds raylib, links it and
checks the math against raymath.
