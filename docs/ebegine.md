# Moving a game to ebegine

[`vendor/ebegine`](../vendor/ebegine/README.md) uses WebGPU and SDL3 on desktop and in
the browser. This guide maps APIs from raylib and [`gamekit`](../vendor/gamekit/README.md),
as well as from `engine3d`, `engine3d_sdl`, `gamekit_sdl`, `gl` and `canvas`, to their
ebegine equivalents. The [examples below](#examples-to-start-from) show the same scenes
on both renderers so you can compare render passes, draw lists, materials, and cameras.

## What is different in kind

* **The game makes its passes.** raylib has one implied target and `begin_drawing` /
  `end_drawing`; here a frame is `app.frame()` ... `app.finish(frame)`, and in between the
  game begins render passes on `frame.encoder()` and draws into them. Shadow maps, the
  scene, the finished picture and the UI are passes the game orders itself.
* **Nothing is drawn at once.** `draw_mesh`, `draw_billboard_pro` and `draw_cube` become
  entries of a `DrawList` (`list.draw(&mesh, &material, transform)`) that the renderer
  sorts, culls and draws inside a pass. Quads that change every frame go through a
  `QuadBatch`; 2D goes through a `Draw2d` or the `Ui`, flushed into a pass.
* **Shaders are WGSL**, the one language a browser takes. A lit surface is a *kind of
  material*: a module with `fn surface(in: SurfaceIn) -> Surface`. Uniforms set one by one
  (`set_shader_value_*`) become one struct of numbers handed over as bytes
  (`MaterialDesc::with_params`, `material.set_params`), and what differed for each thing
  drawn becomes the instance's tint and its four numbers (`Instance::with_tint`,
  `with_custom`): the tint is already in the shader's `in.color`, the numbers are
  `in.custom`.
* **Textures come with their samplers.** The filter and the wrap are a `Sampler` given
  where the texture is bound, not a state of the texture.
* **Colours.** `gfx_core::Color` is sRGB bytes as raylib's was. Numbers given to the GPU
  layer (a clear colour, a material's values) are linear light: `gpu::linear(color)`.
  2D is blended in linear light on an sRGB target, so see-through things come out a
  little lighter than raylib mixed them.
* **Light.** A point light's intensity is what a surface a unit away gets, not divided by
  π as `engine3d_sdl` had it: its intensities are divided by π when they move over.
  gamekit's intensities move over as they are.
* **Nothing is unloaded by hand.** Textures, meshes, buffers and sounds free themselves
  when they go out of scope.
* **The browser.** Run the build in a browser with WebGPU enabled. Create materials
  and call `Post::prepare` before the first frame to avoid waiting on shader compilation
  during drawing. Bundle resources with `--preload-file` and read them through
  `Source::resources()`.

## raylib

| raylib | ebegine |
|---|---|
| `init_window`, `set_config_flags`, `window_should_close`, `close_window` | `App::new(&AppDesc::new(title, width, height))`, `app.frame()` giving `None`, dropping the `App` |
| `FLAG_MSAA_4X_HINT` | A multisampled target of the game's: `graph.multisampled(..)` and `ColorAttachment::resolved` (see `vendor/ebegine/examples/torches`), or FXAA in `Post` |
| `FLAG_VSYNC_HINT`, `set_target_fps` | `AppDesc::vsync`, `app.set_vsync`, `app.set_fps_cap` |
| `frame_time`, `time`, `fps` | `frame.dt`, `frame.time`, `app.fps()` |
| `screen_width`, `screen_height`, `set_window_size`, `toggle_fullscreen` | `frame.width()`, `frame.height()` (pixels), `app.set_size`, `app.set_fullscreen`; `app.scale()` is pixels a unit of the window |
| `set_window_min_size`, the window's icon | `app.window()` is the `sdl3::Window` |
| `begin_drawing`, `clear_background`, `end_drawing` | A pass with `ColorAttachment::clear(frame.view(), gpu::linear(color))`, then `app.finish(frame)` |
| `take_screenshot` | `app.screenshot(path)` (the next frame); `app.capture_next()` and `app.captured()` for the pixels |
| `is_key_down`, `is_key_pressed`, `is_key_released`, `KEY_*` | `Input`: `key_down`, `key_pressed`, `key_released`, `input::KEY_*` with raylib's numbers, so saved bindings stay good |
| `mouse_position`, `mouse_delta`, `mouse_wheel_move`, `is_mouse_button_*` | `input.mouse()`, `mouse_delta()`, `wheel()`, `mouse_down/pressed/released` (in pixels of the frame) |
| `disable_cursor`, `enable_cursor` | `app.set_mouse_locked(true/false)` |
| `GetTouchPointCount`, `GetTouchPosition` | `input.touches()` |
| `is_gamepad_*`, `gamepad_axis_movement` | `Pads::poll()` giving `PadSnapshot`s, or actions: `ActionMap`, `Binding`, `PlayerInput` |
| `set_clipboard_text` | `input::set_clipboard` |
| `load_sound`, `LoadSoundAlias`, `play_sound`, `set_sound_volume/pitch` | `Mixer::load_sound_file`, `set_sound_voices` (how many play at once), `play`, `play_with(id, Play { .. })` |
| `load_music_stream`, `play_music_stream`, `update_music_stream`, `set_music_volume` | `mixer.load_music_file`, `play_music(id, seconds)` (fading across from the one before), `mixer.update(dt)`, `set_music_gain` |
| `load_texture`, `load_texture_from_image`, `gen_texture_mipmaps` | `Source::texture(gpu, path, srgb, mips)`, `assets::texture_from_image`, `gpu.texture_from_rgba` |
| `update_texture` | `gpu.write_texture` / `write_texture_part` |
| `set_texture_filter`, `set_texture_wrap` | `gpu.sampler(&SamplerDesc::nearest() / linear() / repeat())`, given with the texture |
| `load_font_ex`, `draw_text_ex`, `measure_text_ex` | `Font::new(gpu, bytes)`, `font.draw(&mut draw, ..)`, `font.measure`; one font draws every size, `set_sizes` naming the ones kept sharp |
| `draw_rectangle*`, `draw_triangle`, `draw_circle*`, `draw_line*`, `draw_texture_pro`, `draw_texture_npatch` | `Draw2d`: `rect`, `rect_gradient_h/v`, `triangle`, `circle`, `ring`, `line`, `texture_pro`, `nine_patch` |
| `begin_scissor_mode`, `begin_blend_mode`, `begin_mode_2d` | `draw.push_scissor`, `draw.set_blend`, `draw.set_camera(Camera2d)` |
| `begin_shader_mode` with a fragment shader | A `Draw2d` effect, a WGSL module of the `Library`: `draw.effect(gpu, &mut library, module, params_size, textures)`, `set_effect`, `set_effect_params`, `set_effect_texture` |
| `begin_mode_3d(camera)`, `Camera3D` | `Camera::perspective(fov_y).looking_at(eye, target, up).seen_in(Viewport)` gives the `View` a pass is drawn from; the field of view is in radians |
| `gen_mesh_*`, `upload_mesh`, `draw_mesh` | `MeshBuilder` (`plane`, `cuboid`, `sphere`, `cylinder`, `grid`, vertices by hand), `builder.build(gpu, label)`, `list.draw` |
| `draw_billboard_pro` | `QuadBatch::billboard` / `billboard_upright`, uploaded once a frame and drawn as a mesh |
| `draw_cube`, `draw_plane`, `draw_cylinder` | A mesh made once and drawn with a transform and a tint; for debugging, `Gizmos` |
| `BLEND_ADDITIVE` | The material's queue: `Queue::Additive` |
| `load_shader_from_memory`, `shader_location`, `set_shader_value_*` | A kind of material (`renderer.kind`) and its numbers (`with_params`, `set_params`) |
| `load_render_texture`, `begin_texture_mode` | A target from `FrameGraph` (or `gpu.texture(&TextureDesc::target(..))`) as a pass's attachment |
| `rlgl` | Nothing: what needed it is in `ebegine::gpu` or the renderer |

## gamekit

Most of gamekit moved over under its own names; the drawing changed its arguments.

| gamekit | ebegine |
|---|---|
| `Ease`, `Tween`, `Timer`, `Shake`, `Meter`, `Atlas`, `Animation`, noise | `ebegine::kit`, the same; `Shake` gives an offset and a roll (`offset_3d`, `roll`) for the game's camera |
| `noise_texture(size, seed)` | `kit::noise_pixels(size, seed)` into `gpu.texture_from_rgba` |
| `Ui::new(font)`, `ui.begin(dt)`, `ui.end()` | `Ui::new(gpu, format, font)`, `ui.begin(gpu, &input, width, height, dt)`, `ui.end()`, then `ui.flush(gpu, &pass)` |
| `ui.text`, `text_centered`, `text_outlined`, `text_reveal`, `measure`, `panel`, `block`, `icon`, `meter`, `vignette`, `button`, `menu_button`, `fade`, `alpha`, `time` | The same on `ebegine::ui::Ui` |
| `ui.add_family`, `use_family`, `Family` | The same; a family is one `Font`, which draws every size, not a font loaded once for each size |
| `Look::flat`, `Look::sliced`, `with_border`, `ButtonStyle`, `MeterStyle` | The same; a sliced look takes a `ui::Image` from `ui.add_image(view)` |
| `screen_rect()`, `centered`, `Column`, `Row`, `Grid` | `ui.screen_rect()`, `ui::centered`, the same |
| `Focus`, `focus.update(count, dt)` | `Focus` with a `Nav` read from the input: `focus.update(&Nav::read(&input, pads), count, dt)` |
| `Banner`, `Popups`, `Anchor`, `Transition`, `TransitionKind` | `ebegine::ui`, the same; `popups.draw` takes the camera's matrix |
| `project(position, camera)` | `camera.world_to_screen(position, viewport)` |
| `OrbitCamera` | `render::OrbitCamera`; `update(&mut app, &input, dt)`, `set_locked(&mut app, bool)`, `camera()` gives a `Camera`, the field of view in radians |
| `QuadBatch::new()`, `push`, `build()`, `draw_meshes` | `QuadBatch::new(label)`, `push`, `build(gpu)` giving one `Mesh` for `list.draw` |
| `PointLight::new(..).with_shadows()` | The same, in a `Lighting`'s `points` |
| `Lighting::new()`, `update(camera, &lights)`, `render_shadows(closure)`, `begin()`, `end()` | `Renderer` with a `Lighting` value: `set_lighting`, `draw_shadows(gpu, encoder, &list)`, `draw_solid` / `draw_blended` in a pass |
| `lighting.material(texture)`, `depth_material` | `renderer.material(gpu, &MaterialDesc::new(renderer.pbr()).with_texture(0, view, &sampler))`; shadows need no material of their own |
| `lighting.set_mode(MODE_SPRITE / MODE_UNLIT)` | Materials: a `pbr` one in `Queue::Masked` with `Cull::None` for cut-out sprites, an `unlit` one for what lights itself |
| `Lighting::with_surface(glsl)`, `lighting.shader`, `set_texture(name, texture)` | A kind of material: `renderer.kind(gpu, &mut library, &KindDesc::new(module).with(params_size, textures).lit())`, textures by slot with `with_texture` |
| `fog_color`, `fog_start`, `fog_end`, `ambient`, `ambient_strength` | `Lighting::fog` (`Fog::distance`), `Lighting::ambient` |
| `Mist`, `mist_clears`, `fog_scatter`, `texel_snap` | `Fog::with_height` for fog that lies low; anything more (patches, clearings, a wind) is the kind's own `fog` function with its own numbers (`KindDesc::with_fog`) |
| `draw_without_depth_write(closure)` | `MaterialDesc::with_depth_write(false)`, or a see-through queue |
| `PostFx::new()`, `begin(clear)`, `end()`, `draw(dt)` | The scene drawn into a target of half floats, then `post.apply(gpu, encoder, &mut graph, &scene, frame.view(), &settings, time)` |
| `PostFx` fields: `shadow_tint`, `highlight_tint`, `grade`, `vignette`, `grain`, `aberration`, `flash`, `flash_amount`, `desaturate`, `darken` | Fields of `PostSettings` with the same names, but `grade`, which is `tints`; the look is applied to the finished picture as gamekit's was |
| `PostFx::scale` (big pixels) | The scene drawn at `post::scaled(size, scale)` and `PostSettings::pixelated` |
| `Particles`, `Particle`, `Burst` | `render::Specks`, `Speck`, `Burst`: the same pools (`burst`, `emit`, `update`, `random`), drawn into a `QuadBatch` with `specks.draw(&view, &mut batch, uv)`. A steady stream from settings is `render::Emitter` |
| `Mixer` (`gamekit_sdl`), `ActionMap`, `PlayerInput`, pads | `ebegine::audio::Mixer`, `ebegine::input`, the same |

## engine3d, engine3d_sdl, gamekit_sdl, canvas

| Before | ebegine |
|---|---|
| `Time`, `FixedStep`, `States`, `Interpolated`, the IK functions | `ebegine::kit`, the same |
| `Camera`, `Viewport` (`full`, `split`, `inset`) | `render::Camera`, `Viewport::new(width, height)`, the same `split` and `inset`; a pass's viewport is the view's |
| `MeshBuilder`, `GpuMesh`, `builder.build()` | `MeshBuilder`, `Mesh`, `builder.build(gpu, label)`; `DynamicMesh` for one rebuilt often |
| `PbrMaterial::new(color).with_metal(..)` | `Pbr::new(color).with_metal(..)` as the numbers of a material of the kind `renderer.pbr()` |
| `Renderer::new()`, `renderer.sun`, `.fog`, `.shadows`, `.exposure` | `Renderer::new(gpu, &mut library)`; the light is a `Lighting` value (`sun`, `sky`, `fog`, `shadows`, `points`) set each frame; exposure is `PostSettings::exposure` |
| `prepare(camera, aspect)`, `begin_shadow(i)` ... `end_shadow()`, `draw_shadow` | `set_lighting(gpu, &lighting, &view)` and `draw_shadows(gpu, encoder, &list)`: the renderer finds what each slice sees in the list |
| `renderer.draw(&mesh, &material, matrix)` between `camera.begin` and `Camera::end` | `list.draw(..)`, then `draw_solid`, `draw_sky`, `draw_blended` in the scene's pass |
| `InstancedBatch`, `draw_instanced(mesh, material, batch, near, far)` | `list.draw_instances(&mesh, &material, instances)`; the game picks which instances get which level of detail (see `vendor/ebegine/examples/sled`) |
| `PostProcess::new(settings)`, `begin`, `end`, `draw(area)` | `Post` and `PostSettings`, once for the whole target; several views share one scene target |
| `Emitter`, `ParticleSettings`, `Snowfall`, `ParticleMaterial`, `draw_particles`, `draw_snowfall` | Use `Particles::add` and `Particles::add_snow` to collect quads for the current view, then `Particles::draw` to append them to the draw list. Set `particles.light` for lighting |
| `Model`, `renderer.draw_model*`, `Pose::apply` | `Model::from_glb`, `model.draw`, `draw_posed`, `draw_with`; `Pose::matrices` / `Model::skin` (poses and clips are `ebegine::anim`'s, which needs no GPU) |
| Environment lighting | Create a `render::Environment` with `from_faces` for six images or `from_snowcubes` for a prefiltered `.snowcube` pair, then call `renderer.set_environment` |
| Tony McMapface's table | Load the lookup table with `post.set_lut(gpu, bytes)` and select `Tonemap::TonyMcMapface` |
| `gamekit_sdl` pads, mixer, clock | `input::Pads`, `audio::Mixer`, `kit::Time` |
| `canvas` | `Draw2d` and `Font` |
| `gl` | Nothing to call: `ebegine::gpu` |
| `imgui_raylib`, `imgui_sdl3` + a GL backend | [`ebegine_imgui`](../vendor/ebegine_imgui/README.md): `Imgui::new(&app)`, `begin(&app, &frame)`, `draw(gpu, &pass)` |
| `box3d_raylib`: `RaylibDraw`, `model_pose`, `set_model_pose` | [`ebegine_box3d`](../vendor/ebegine_box3d/README.md): `PhysicsDraw` onto `Gizmos`, `pose_of`, `set_pose`, `skeleton_of` |

## A GLSL surface as a kind of material

Replace a GLSL surface function passed to gamekit's `Lighting::with_surface` with a WGSL
module that returns a `Surface`. This material takes a tint from a uniform and uses a
shader feature for an optional glossy finish.

```wgsl
struct MaterialParams {
    tint: vec4f,
}
@group(2) @binding(0) var<uniform> params: MaterialParams;

fn surface(in: SurfaceIn) -> Surface {
    var s = surface_of(in);
    s.color *= params.tint.rgb;
#ifdef GLOSSY
    s.roughness = 0.2;
#endif
    return s;
}
```

With the WGSL source in `material_wgsl`, register the module and prepare the glossy
variant before drawing.

```ebe
library.add("tint", material_wgsl);
let desc = KindDesc::new("tint").with(16, 0).lit().with_features("GLOSSY");
let kind = renderer.kind(gpu, &mut library, &desc)?;
let tint = [0.2f32, 0.5, 0.8, 1.0];
let material = renderer.material(gpu, &MaterialDesc::new(kind)
    .with_params(gpu::bytes_of(tint.as_slice()))
    .with_features(renderer.feature(kind, "GLOSSY")));
renderer.want(&material);
renderer.prepare(gpu, &library)?;
```

In bind group 2, the material uniform uses binding 0, texture slot `n` uses binding
`1 + 2n`, and its sampler uses binding `2 + 2n`. For values that vary per draw, use
`QuadBatch::set_data` to pass two numbers per quad as `in.uv1`, or use `in.custom` for
per-instance values. Texture slots default to 2D. `.with_slot(1, TextureKind::Array)`
makes texture 1 a `texture_2d_array<f32>`, and `TextureKind::D3` and
`TextureKind::Cube` work alike; `.with_loaded_slot(0, TextureKind::D2, Sample::Uint)` is a
`texture_2d<u32>` read with `textureLoad`, without a sampler (High tier only).
[The renderer's shaders](../vendor/ebegine/src/render/shaders.ebe) define `SurfaceIn`,
`Surface`, and the built-in `unlit` and `pbr` kinds. The
[Meshes example](../vendor/ebegine/examples/meshes/main.ebe) shows a complete custom
material using a procedural texture.

A kind can also change how the sun and the lamps light it, for skin or hair, with
`.with_light()` and a `fn light(s: Surface, l: vec3f, v: vec3f, radiance: vec3f) -> vec3f`
in its module. `wrapped_light(s, l, v, radiance)` is skin (light wrapping round by
`s.subsurface`), `strand_light(s, l, v, radiance, shift)` hair along
`s.anisotropy_direction`, and `standard_light` what every other kind has.

Many copies of one small mesh, such as blades of grass, are a crowd:
`list.draw_crowd(&blade, &grass, &Crowd::new(count, bounds))` draws them in the shadow
maps, the prepass and the colours with no instance each, and the kind's `fn displace`
places copy `v.copy` from what it reads (a storage buffer of the material's, its values,
the time). On the High tier `Crowd::indirect(&buffer, offset, bounds)` takes the count
from a buffer that a compute pass of the game's, begun before `render_view`, wrote.

For materials created during the frame loop, `renderer.pending()` reports the shader
variants requested while drawing. Call `renderer.prepare` between frames to compile
them. The renderer uses the base variant until the requested one is ready.

## How to go about it

1. **The platform first.** The window, the loop, keys, sound, files and saves: the game
   runs with nothing drawn but a cleared pass. Its rules and its tests do not change.
2. **2D next.** The UI, the HUD and the menus on `Ui`, `Draw2d` and `Font`. These are
   near to gamekit's, and screenshots of the staged screens can be compared.
3. **3D.** Meshes and materials, then the light, then the game's own surface as a kind
   of material. Draw calls become entries of a list.
4. **The picture.** Post-processing, transitions, the debug tools on `ebegine_imgui`.
5. **The browser.** The WebGPU build, the page's files, and the old libraries out of
   `ebe.toml`.

## Examples to start from

* Compare [Torches on ebegine](../vendor/ebegine/examples/torches/main.ebe) with
  [Torches on gamekit](../vendor/gamekit/examples/torches/main.ebe) for point lights,
  shadows, and a procedural texture. Gather immediate draw calls into draw lists. Use
  explicit material order when layers must stay in submission order. Group successive
  quads that share a texture and blend mode into a batch.
* Compare [Sled on ebegine](../vendor/ebegine/examples/sled/main.ebe) with
  [Sled on engine3d](../vendor/engine3d/examples/sled/main.ebe) for procedural terrain,
  post-processing, and split-screen views. Start with one view, then set the camera
  and viewport for each additional view. Check lighting and shadows in each view.
* If the old renderer blended in display space, compare a reference frame before
  choosing the colour pipeline. When a shader already produces display-colour
  output, `Tonemap::Display` passes that output through. Check the browser build
  independently, including canvas resizing and saves through `ebegine::app::web`.
