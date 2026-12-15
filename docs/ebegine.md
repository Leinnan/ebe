# Moving a game to ebegine

ebegine is the game engine in [`vendor/ebegine`](../vendor/ebegine/README.md), built on
WebGPU and SDL3. One program runs on the desktop, on iOS and Android phones, and in a
browser with WebGPU. This guide is for developers who have a game on raylib,
[`gamekit`](../vendor/gamekit/README.md), `engine3d`, `engine3d_sdl`, `gamekit_sdl`, `gl` or
`canvas` and want to move it to ebegine, for example to run it on phones or in browsers
with WebGPU. It maps each of their APIs to the ebegine equivalent. The [example pairs](#examples-to-start-from) show the same scenes on both
renderers, so you can compare render passes, draw lists, materials and cameras.

The guide uses four terms:

- **Render pass**: a group of draw calls that write to the same color and depth targets.
  In ebegine the game begins each render pass itself.
- **Draw list**: a `DrawList`, which collects the meshes to draw in a frame. The renderer
  sorts, culls and draws its entries inside a render pass.
- **Kind of material**: a material type, defined by a WGSL module that has a
  `fn surface(in: SurfaceIn) -> Surface` and registered once with `renderer.kind`. A
  material is a kind together with its parameters and textures. The built-in kinds are
  `unlit` and `pbr`.
- **High tier**: `Tier::High`, the level that `Caps::tier` reports for a GPU with all of
  WebGPU: compute shaders, storage buffers and textures, and indirect draws. Every desktop
  GPU and every browser with WebGPU is on it. Below it, `Tier::Baseline` has only the
  portable profile.

## Order of the work

Port the game in this order:

1. Port the platform layer: the window, the frame loop, keyboard and gamepad input, sound,
   files and saves. At the end of this step the game runs and draws only a cleared render
   pass. The game's rules and tests do not change.
2. Move the 2D parts (the UI, the HUD and the menus) to `Ui`, `Draw2d` and `Font`. These
   APIs are close to gamekit's, so you can compare screenshots of the same staged screens
   before and after.
3. Port the 3D parts: meshes and materials, then lighting, then the game's own surface
   shaders as kinds of material. Each immediate draw call becomes an entry in a draw list.
4. Port post-processing, screen transitions, and the debug tools (on `ebegine_imgui`).
5. Make the WebGPU build for the browser, add the files the web page needs, and remove the
   old libraries from `ebe.toml`.

## How ebegine differs from raylib

### The game creates its render passes

raylib draws to one implicit target between `begin_drawing` and `end_drawing`. In ebegine
a frame runs from `app.frame()` to `app.finish(frame)`. In between, the game begins render
passes on `frame.encoder()` and draws into them. Shadow maps, the scene, post-processing
of the final image, and the UI are separate render passes, and the game decides their
order.

### Draw calls go into a draw list

Nothing is drawn immediately. `draw_mesh`, `draw_billboard_pro` and `draw_cube` become
entries in a `DrawList`, added with `list.draw(&mesh, &material, transform)`. The renderer
sorts, culls and draws the entries inside a render pass. Quads that change every frame go
through a `QuadBatch`. 2D drawing goes through a `Draw2d` or the `Ui`, which is then
flushed into a render pass.

### Shaders are WGSL

WGSL is the only shading language that browsers accept. A lit surface is a kind of
material: a WGSL module with `fn surface(in: SurfaceIn) -> Surface`.

raylib sets uniforms one at a time with `set_shader_value_*`. In ebegine a material's
uniforms are one struct, passed as bytes with `MaterialDesc::with_params` or
`material.set_params`. Values that differ for each object drawn become the instance's tint
and four custom numbers (`Instance::with_tint`, `with_custom`). The tint is already
multiplied into the shader's `in.color`, and the four numbers arrive in `in.custom`.

### Textures are bound with their samplers

The filter and the wrap mode belong to a `Sampler`, which is passed where the texture is
bound. They are not state of the texture.

### Color spaces

`gfx_core::Color` holds sRGB bytes, like raylib's `Color`. Colors passed to the GPU layer
(a clear color, a material's parameters) are in linear color space. Convert them with
`gpu::linear(color)`. 2D drawing is blended in linear color space on an sRGB render target,
so semi-transparent shapes look a little lighter than when raylib blended them.

### Point light intensity

A point light's `intensity` is the light that reaches a surface one unit away.
`engine3d_sdl` divided this intensity by π, so divide intensities from `engine3d_sdl` by π
when you port them. Intensities from gamekit need no change.

### Resources free themselves

Textures, meshes, buffers and sounds are freed when they go out of scope. There are no
unload calls.

### The browser build

Run the browser build in a browser with WebGPU enabled. Create materials and call
`Post::prepare` before the first frame, so that drawing does not wait for shader
compilation. Bundle resources with `--preload-file` and read them through
`Source::resources()`.

## raylib

| raylib | ebegine |
|---|---|
| `init_window`, `set_config_flags`, `window_should_close`, `close_window` | `App::new(&AppDesc::new(title, width, height))`, `app.frame()` returning `None`, dropping the `App` |
| `FLAG_MSAA_4X_HINT` | A multisampled render target that the game creates: `graph.multisampled(..)` and `ColorAttachment::resolved` (see `vendor/ebegine/examples/torches`), or FXAA in `Post` |
| `FLAG_VSYNC_HINT`, `set_target_fps` | `AppDesc::vsync`, `app.set_vsync`, `app.set_fps_cap` |
| `frame_time`, `time`, `fps` | `frame.dt`, `frame.time`, `app.fps()` |
| `screen_width`, `screen_height`, `set_window_size`, `toggle_fullscreen` | `frame.width()`, `frame.height()` (in pixels), `app.set_size`, `app.set_fullscreen`. `app.scale()` returns the number of frame pixels per window unit |
| `set_window_min_size`, the window's icon | `app.window()` returns the `sdl3::Window` |
| `begin_drawing`, `clear_background`, `end_drawing` | A render pass with `ColorAttachment::clear(frame.view(), gpu::linear(color))`, then `app.finish(frame)` |
| `take_screenshot` | `app.screenshot(path)` (saves the next frame). `app.capture_next()` and `app.captured()` for the pixels |
| `is_key_down`, `is_key_pressed`, `is_key_released`, `KEY_*` | `Input`: `key_down`, `key_pressed`, `key_released`, and `input::KEY_*` with raylib's key codes, so saved bindings still work |
| `mouse_position`, `mouse_delta`, `mouse_wheel_move`, `is_mouse_button_*` | `input.mouse()`, `mouse_delta()`, `wheel()`, `mouse_down/pressed/released` (in pixels of the frame) |
| `disable_cursor`, `enable_cursor` | `app.set_mouse_locked(true/false)` |
| `GetTouchPointCount`, `GetTouchPosition` | `input.touches()` |
| `is_gamepad_*`, `gamepad_axis_movement` | `Pads::poll()`, which returns `PadSnapshot`s, or actions: `ActionMap`, `Binding`, `PlayerInput` |
| `set_clipboard_text` | `input::set_clipboard` |
| `load_sound`, `LoadSoundAlias`, `play_sound`, `set_sound_volume/pitch` | `Mixer::load_sound_file`, `set_sound_voices` (the number of copies that can play at once), `play`, `play_with(id, Play { .. })` |
| `load_music_stream`, `play_music_stream`, `update_music_stream`, `set_music_volume` | `mixer.load_music_file`, `play_music(id, seconds)` (crossfades from the previous track), `mixer.update(dt)`, `set_music_gain` |
| `load_texture`, `load_texture_from_image`, `gen_texture_mipmaps` | `Source::texture(gpu, path, srgb, mips)`, `assets::texture_from_image`, `gpu.texture_from_rgba` |
| `update_texture` | `gpu.write_texture` / `write_texture_part` |
| `set_texture_filter`, `set_texture_wrap` | `gpu.sampler(&SamplerDesc::nearest() / linear() / repeat())`, passed with the texture |
| `load_font_ex`, `draw_text_ex`, `measure_text_ex` | `Font::new(gpu, bytes)`, `font.draw(&mut draw, ..)`, `font.measure`. One font draws every size, and `set_sizes` names the sizes to keep sharp |
| `draw_rectangle*`, `draw_triangle`, `draw_circle*`, `draw_line*`, `draw_texture_pro`, `draw_texture_npatch` | `Draw2d`: `rect`, `rect_gradient_h/v`, `triangle`, `circle`, `ring`, `line`, `texture_pro`, `nine_patch` |
| `begin_scissor_mode`, `begin_blend_mode`, `begin_mode_2d` | `draw.push_scissor`, `draw.set_blend`, `draw.set_camera(Camera2d)` |
| `begin_shader_mode` with a fragment shader | A `Draw2d` effect, which is a WGSL module of the `Library`: `draw.effect(gpu, &mut library, module, params_size, textures)`, `set_effect`, `set_effect_params`, `set_effect_texture` |
| `begin_mode_3d(camera)`, `Camera3D` | `Camera::perspective(fov_y).looking_at(eye, target, up).seen_in(Viewport)` returns the `View` that a render pass is drawn from. The field of view is in radians |
| `gen_mesh_*`, `upload_mesh`, `draw_mesh` | `MeshBuilder` (`plane`, `cuboid`, `sphere`, `cylinder`, `grid`, or vertices by hand), `builder.build(gpu, label)`, `list.draw` |
| `draw_billboard_pro` | `QuadBatch::billboard` / `billboard_upright`, uploaded once per frame and drawn as a mesh |
| `draw_cube`, `draw_plane`, `draw_cylinder` | A mesh built once and drawn with a transform and a tint. For debug drawing, `Gizmos` |
| `BLEND_ADDITIVE` | The material's queue: `Queue::Additive` |
| `load_shader_from_memory`, `shader_location`, `set_shader_value_*` | A kind of material (`renderer.kind`) and its parameters (`with_params`, `set_params`) |
| `load_render_texture`, `begin_texture_mode` | A render target from `FrameGraph` (or `gpu.texture(&TextureDesc::target(..))`) used as a render pass attachment |
| `rlgl` | No equivalent. What `rlgl` was used for is in `ebegine::gpu` or the renderer |

## gamekit

Most of gamekit is in ebegine under the same names. The drawing functions take different
arguments.

| gamekit | ebegine |
|---|---|
| `Ease`, `Tween`, `Timer`, `Shake`, `Meter`, `Atlas`, `Animation`, noise | The same, in `ebegine::kit`. `Shake` returns an offset and a roll (`offset_3d`, `roll`) for the game's camera |
| `noise_texture(size, seed)` | `kit::noise_pixels(size, seed)` passed to `gpu.texture_from_rgba` |
| `Ui::new(font)`, `ui.begin(dt)`, `ui.end()` | `Ui::new(gpu, format, font)`, `ui.begin(gpu, &input, width, height, dt)`, `ui.end()`, then `ui.flush(gpu, &pass)` |
| `ui.text`, `text_centered`, `text_outlined`, `text_reveal`, `measure`, `panel`, `block`, `icon`, `meter`, `vignette`, `button`, `menu_button`, `fade`, `alpha`, `time` | The same, on `ebegine::ui::Ui` |
| `ui.add_family`, `use_family`, `Family` | The same. A family is one `Font` that draws every size, instead of one font loaded per size |
| `Look::flat`, `Look::sliced`, `with_border`, `ButtonStyle`, `MeterStyle` | The same. A sliced look takes a `ui::Image` from `ui.add_image(view)` |
| `screen_rect()`, `centered`, `Column`, `Row`, `Grid` | `ui.screen_rect()`, `ui::centered`, and the same `Column`, `Row` and `Grid` |
| `Focus`, `focus.update(count, dt)` | `Focus` with a `Nav` read from the input: `focus.update(&Nav::read(&input, pads), count, dt)` |
| `Banner`, `Popups`, `Anchor`, `Transition`, `TransitionKind` | The same, in `ebegine::ui`. `popups.draw` takes the camera's matrix |
| `project(position, camera)` | `camera.world_to_screen(position, viewport)` |
| `OrbitCamera` | `render::OrbitCamera` with `update(&mut app, &input, dt)`, `set_locked(&mut app, bool)` and `camera()`, which returns a `Camera`. The field of view is in radians |
| `QuadBatch::new()`, `push`, `build()`, `draw_meshes` | `QuadBatch::new(label)`, `push`, and `build(gpu)`, which returns one `Mesh` for `list.draw` |
| `PointLight::new(..).with_shadows()` | The same, in the `points` of a `Lighting` |
| `Lighting::new()`, `update(camera, &lights)`, `render_shadows(closure)`, `begin()`, `end()` | `Renderer` with a `Lighting` value: `set_lighting`, `draw_shadows(gpu, encoder, &list)`, and `draw_solid` / `draw_blended` in a render pass |
| `lighting.material(texture)`, `depth_material` | `renderer.material(gpu, &MaterialDesc::new(renderer.pbr()).with_texture(0, view, &sampler))`. Shadows need no separate material |
| `lighting.set_mode(MODE_SPRITE / MODE_UNLIT)` | Materials: a `pbr` material in `Queue::Masked` with `Cull::None` for cut-out sprites, and an `unlit` material for objects that emit their own light |
| `Lighting::with_surface(glsl)`, `lighting.shader`, `set_texture(name, texture)` | A kind of material: `renderer.kind(gpu, &mut library, &KindDesc::new(module).with(params_size, textures).lit())`, with textures set by slot through `with_texture` |
| `fog_color`, `fog_start`, `fog_end`, `ambient`, `ambient_strength` | `Lighting::fog` (`Fog::distance`), `Lighting::ambient` |
| `Mist`, `mist_clears`, `fog_scatter`, `texel_snap` | `Fog::with_height` for low-lying fog. For anything more (patches, clearings, wind), give the kind its own `fog` function and parameters (`KindDesc::with_fog`) |
| `draw_without_depth_write(closure)` | `MaterialDesc::with_depth_write(false)`, or a transparent queue |
| `PostFx::new()`, `begin(clear)`, `end()`, `draw(dt)` | Draw the scene into a 16-bit float render target, then call `post.apply(gpu, encoder, &mut graph, &scene, frame.view(), &settings, time)` |
| `PostFx` fields: `shadow_tint`, `highlight_tint`, `grade`, `vignette`, `grain`, `aberration`, `flash`, `flash_amount`, `desaturate`, `darken` | Fields of `PostSettings` with the same names, except that `grade` is `tints`. Like gamekit, ebegine applies these effects to the final image |
| `PostFx::scale` (big pixels) | Draw the scene at `post::scaled(size, scale)` and set `PostSettings::pixelated` |
| `Particles`, `Particle`, `Burst` | `render::Specks`, `Speck`, `Burst`: the same particle pools (`burst`, `emit`, `update`, `random`), drawn into a `QuadBatch` with `specks.draw(&view, &mut batch, uv)`. For a continuous stream configured by settings, use `render::Emitter` |
| `Mixer` (`gamekit_sdl`), `ActionMap`, `PlayerInput`, pads | The same, in `ebegine::audio::Mixer` and `ebegine::input` |

## engine3d, engine3d_sdl, gamekit_sdl, canvas

| Before | ebegine |
|---|---|
| `Time`, `FixedStep`, `States`, `Interpolated`, the IK functions | The same, in `ebegine::kit` |
| `Camera`, `Viewport` (`full`, `split`, `inset`) | `render::Camera`, `Viewport::new(width, height)`, and the same `split` and `inset`. A render pass uses the viewport of the view it draws |
| `MeshBuilder`, `GpuMesh`, `builder.build()` | `MeshBuilder`, `Mesh`, `builder.build(gpu, label)`. `DynamicMesh` for a mesh that is rebuilt often |
| `PbrMaterial::new(color).with_metal(..)` | `Pbr::new(color).with_metal(..)`, used as the parameters of a material of the `renderer.pbr()` kind |
| `Renderer::new()`, `renderer.sun`, `.fog`, `.shadows`, `.exposure` | `Renderer::new(gpu, &mut library)`. The light is a `Lighting` value (`sun`, `sky`, `fog`, `shadows`, `points`) set each frame. Exposure is `PostSettings::exposure` |
| `prepare(camera, aspect)`, `begin_shadow(i)` ... `end_shadow()`, `draw_shadow` | `set_lighting(gpu, &lighting, &view)` and `draw_shadows(gpu, encoder, &list)`. The renderer works out which entries of the list each shadow map slice sees |
| `renderer.draw(&mesh, &material, matrix)` between `camera.begin` and `Camera::end` | `list.draw(..)`, then `draw_solid`, `draw_sky` and `draw_blended` in the scene's render pass |
| `InstancedBatch`, `draw_instanced(mesh, material, batch, near, far)` | `list.draw_instances(&mesh, &material, instances)`. The game chooses the level of detail for each instance (see `vendor/ebegine/examples/sled`) |
| `PostProcess::new(settings)`, `begin`, `end`, `draw(area)` | `Post` and `PostSettings`, applied once to the whole target. Several views share one scene target |
| `Emitter`, `ParticleSettings`, `Snowfall`, `ParticleMaterial`, `draw_particles`, `draw_snowfall` | Use `Particles::add` and `Particles::add_snow` to collect quads for the current view, then `Particles::draw` to append them to the draw list. Set `particles.light` for lighting |
| `Model`, `renderer.draw_model*`, `Pose::apply` | `Model::from_glb`, `model.draw`, `draw_posed`, `draw_with`, and `Pose::matrices` / `Model::skin` (poses and clips come from `ebegine::anim`, which needs no GPU) |
| Environment lighting | Create a `render::Environment` with `from_faces` for six images or `from_snowcubes` for a prefiltered `.snowcube` pair, then call `renderer.set_environment` |
| Tony McMapface lookup table | Load the lookup table with `post.set_lut(gpu, bytes)` and select `Tonemap::TonyMcMapface` |
| `gamekit_sdl` pads, mixer, clock | `input::Pads`, `audio::Mixer`, `kit::Time` |
| `canvas` | `Draw2d` and `Font` |
| `gl` | No equivalent to call. Use `ebegine::gpu` |
| `imgui_raylib`, `imgui_sdl3` + a GL backend | [`ebegine_imgui`](../vendor/ebegine_imgui/README.md): `Imgui::new(&app)`, `begin(&app, &frame)`, `draw(gpu, &pass)` |
| `box3d_raylib`: `RaylibDraw`, `model_pose`, `set_model_pose` | [`ebegine_box3d`](../vendor/ebegine_box3d/README.md): `PhysicsDraw` onto `Gizmos`, `pose_of`, `set_pose`, `skeleton_of` |

## Porting a GLSL surface shader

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

### Bindings and per-draw values

In bind group 2, the material uniform uses binding 0, texture slot `n` uses binding
`1 + 2n`, and its sampler uses binding `2 + 2n`. For values that vary per draw, use
`QuadBatch::set_data` to pass two numbers per quad as `in.uv1`, or use `in.custom` for
per-instance values.

Texture slots are 2D textures by default. `.with_slot(1, TextureKind::Array)` makes
texture 1 a `texture_2d_array<f32>`, and `TextureKind::D3` and `TextureKind::Cube` work the
same way. `.with_loaded_slot(0, TextureKind::D2, Sample::Uint)` makes texture 0 a
`texture_2d<u32>` that the shader reads with `textureLoad`, without a sampler. Loaded slots
need the High tier.

[The renderer's shaders](../vendor/ebegine/src/render/shaders.ebe) define `SurfaceIn`,
`Surface`, and the built-in `unlit` and `pbr` kinds. The
[Meshes example](../vendor/ebegine/examples/meshes/main.ebe) shows a complete custom
material that uses a procedural texture.

### Custom lighting for skin and hair

A kind can change how the sun and the other lights light its surface, for example for skin
or hair. Call `.with_light()` on its `KindDesc`, and define
`fn light(s: Surface, l: vec3f, v: vec3f, radiance: vec3f) -> vec3f` in its module. The
module can call these lighting functions:

- `wrapped_light(s, l, v, radiance)` for skin: the light wraps past the shadow edge by
  `s.subsurface`.
- `strand_light(s, l, v, radiance, shift)` for hair, with highlights along
  `s.anisotropy_direction`.
- `standard_light`, the lighting that every other kind uses.

### Crowds of small meshes

To draw many copies of one small mesh, such as blades of grass, use a crowd:
`list.draw_crowd(&blade, &grass, &Crowd::new(count, bounds))`. The renderer draws a crowd in
the shadow maps, the depth prepass and the color pass, without an `Instance` for each copy.
The kind's `fn displace` places copy number `v.copy` from the data it reads, such as a
storage buffer of the material, the material's parameters, or the time.

On the High tier, `Crowd::indirect(&buffer, offset, bounds)` reads the number of copies
from a buffer. A compute pass of the game writes that buffer, and the game must begin that
pass before `render_view`.

### Shader variants created during the frame loop

For materials created during the frame loop, `renderer.pending()` returns the number of
shader variants that drawing requested and that are not compiled yet. Call
`renderer.prepare` between frames to compile them. The renderer uses the base variant until
the requested one is ready.

## Examples to start from

Each ebegine example has a counterpart that draws the same scene on an older renderer.

| ebegine example | Same scene on the old renderer | What it shows |
|---|---|---|
| [Torches on ebegine](../vendor/ebegine/examples/torches/main.ebe) | [Torches on gamekit](../vendor/gamekit/examples/torches/main.ebe) | Point lights, shadows and a procedural texture |
| [Sled on ebegine](../vendor/ebegine/examples/sled/main.ebe) | [Sled on engine3d](../vendor/engine3d/examples/sled/main.ebe) | Procedural terrain, post-processing and split-screen views |

## Porting tips

- Gather immediate draw calls into draw lists. When layers must stay in the order they
  were submitted, give their materials an explicit order with `MaterialDesc::with_order`.
- Group consecutive quads that share a texture and a blend mode into one batch.
- For split screen, start with one view, then set the camera and the viewport for each
  additional view. Check lighting and shadows in each view.
- If the old renderer blended in display (sRGB) space, compare a reference frame before
  you choose the color pipeline. When a shader already writes display colors,
  `Tonemap::Display` passes that output through with no tone mapping. Only the other
  post-processing effects apply.
- Test the browser build on its own, including canvas resizing and saves through
  `ebegine::app::web`.
