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

## Skeletal animation

`load_model_animations(path)` reads a glTF, IQM or M3D file's clips into a `Vec<ModelAnimation>`
(each with `name()` and `frame_count()`), freed with `unload_model_animations`.
`update_model_animation(model, clip, frame)` poses and skins a model as raylib does, and
`update_model_animation_blend(model, a, frame_a, b, frame_b, blend)` mixes two clips.

The skeleton is read through the model: `bone_count()`, `bone_name(i)`, `bone_parent(i)`,
`find_bone(name)` and `bind_pose(i)`. The current pose can be written from Ebe for procedural
animation and inverse kinematics: `local_pose()` gives each bone relative to its parent,
`set_local_pose(pose)` puts the pose back and recomputes the bone matrices in Ebe, and
`set_pose_from_animation(clip, frame)` starts from a clip. raylib's default shader skins on the
CPU, which `model.skin_on_cpu()` does after a pose written in Ebe; a shader with
`vertexBoneIndices`, `vertexBoneWeights` and `uniform mat4 boneMatrices[N]` skins on the GPU,
and `draw_model` hands it the matrices. `examples/skinned` shows both.

## Meshes, instancing and render targets

* **Changing meshes.** `mesh.vertex_data()`, `normal_data()`, `color_data()`, `index_data()`
  and the rest view a mesh's own buffers for writing; `update_mesh_buffer_f32(mesh,
  MESH_BUFFER_POSITIONS, data, first)`, `update_mesh_buffer` (bytes) and
  `update_mesh_indices` send them to the GPU into the room the mesh was uploaded with.
  `gen_mesh_tangents(&mut mesh)` computes tangents for normal maps. Indices are 16 bits as in
  raylib, so an indexed mesh reaches vertex 65,535 at most.
* **Instancing.** `draw_mesh_instanced(mesh, material, transforms)` draws a copy for each
  matrix in one draw call; the shader reads them as `in mat4 instanceTransform`.
  `load_mesh_attribute(mesh, location, components, data, dynamic)` adds a vertex buffer of the
  program's own and `load_mesh_instance_attribute` one with a value for each copy (as a colour),
  fed to `layout(location = 13)` and up. `examples/instancing` draws 4,096 cubes this way.
* **Textures and targets.** `load_texture_cubemap(image, layout)` for skies and reflections;
  `load_render_texture_depth(w, h)`, a depth-only render texture whose `depth` a shader samples,
  as for a shadow map (with `current_view_matrix() * current_projection_matrix()` for the light's
  matrix); `load_render_texture_mrt(w, h, formats)` with `begin_texture_mode_mrt`, which fills up
  to four colour textures from one draw.

## Gamepads and audio

* **Gamepads.** `gamepad_axis_count(pad)`, `set_gamepad_mappings(text)` (SDL's
  `gamecontrollerdb.txt` format) and `set_gamepad_vibration(pad, left, right, seconds)`. Rumble
  works in the browser only: raylib's desktop backend, GLFW, has none.
* **Voices and panning.** `load_sound_alias(sound)` is another voice of a sound sharing its
  samples, for an effect that plays several times at once; free it with `unload_sound_alias`.
  `set_sound_pan`, `set_music_pan` and `set_audio_stream_pan` take -1.0 (left) to 1.0 (right).
* **From memory.** `load_wave_from_memory(".wav", bytes)` (then `load_sound_from_wave`) and
  `load_music_stream_from_memory(".ogg", bytes)` read files out of an archive; the music keeps a
  copy of the bytes, freed by `unload_music_stream`.
* **Files from an archive.** `set_file_source(read)` sends every file raylib loads (images,
  textures, models and the buffers and textures of glTF files, fonts, waves and sounds,
  shaders) through `read(path) -> Option<Vec<u8>>` first, falling back to the disk when it
  gives `None`; with `core::zip::Archive` in a `static`, a game's assets load from one file.
  `clear_file_source` goes back to the disk. Music streams read their own files.
* **Streams.** `load_audio_stream(rate, bits, channels)` plays samples the program makes:
  feed it with `update_audio_stream_f32` or `update_audio_stream_i16` while
  `is_audio_stream_processed(stream)`, and control it with `play_audio_stream`,
  `stop_audio_stream`, `set_audio_stream_volume` and `set_audio_stream_pitch`.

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
