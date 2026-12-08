# ebegine

A basic game engine on [wgpu](../wgpu) (WebGPU) and [SDL3](../sdl3): a window and a frame
loop, input, sound, assets, 2D drawing, text, a game UI, a renderer of lit meshes with
shadows, and post-processing. One program runs on the desktop (Vulkan, Metal, Direct3D 12),
on iPhones (Metal) and Android phones (Vulkan), and in a browser with WebGPU.

The API is shaped like WebGPU, not like raylib: a game makes its passes itself, fills a
list of what is drawn and hands it to the renderer inside them. Shaders are WGSL
everywhere.

```toml
[dependencies]
ebegine = { path = "../../vendor/ebegine" }
gfx_core = { path = "../../vendor/gfx_core" }
```

```rust
use core::math3d::{Mat4, Vec3};
use ebegine::app::{App, AppDesc};
use ebegine::gpu;
use ebegine::gpu::{ColorAttachment, DepthAttachment, PassDesc};
use ebegine::render::{Camera, DrawList, FrameGraph, Lighting, MaterialDesc, MeshBuilder, Pbr, Renderer, Target, Viewport};
use ebegine::shader::Library;
use gfx_core::Color;

fn main() {
    let mut app = App::new(&AppDesc::new("hello", 960, 600)).unwrap();
    let mut library = Library::new();
    let mut renderer = Renderer::new(app.gpu(), &mut library).unwrap();

    // a mesh, a material of the built-in lit kind, and the light of a clear day
    let mut builder = MeshBuilder::new();
    builder.cuboid(Vec3::ZERO, Vec3::ONE);
    let cube = builder.build(app.gpu(), "cube");
    let orange = Pbr::new(Color::rgb(230, 120, 40)).with_metal(0.0, 0.6);
    let paint = renderer.material(app.gpu(), &MaterialDesc::new(renderer.pbr()).with_params(gpu::bytes_of(orange.params().as_slice())));
    let light = Lighting::day(Vec3::new(-0.4, -1.0, -0.3));

    let mut graph = FrameGraph::new();
    let mut list = DrawList::new();
    loop {
        let frame = match app.frame() {
            Some(frame) => frame,
            None => break,
        };
        let time = frame.time as f32;
        let camera = Camera::perspective(0.8).looking_at(Vec3::new(2.0, 2.0, 4.0), Vec3::ZERO, Vec3::Y);
        let view = camera.seen_in(Viewport::new(frame.width(), frame.height()));

        // what is drawn this frame
        list.clear();
        list.draw(&cube, &paint, Mat4::from_rotation_y(time));

        // the frame: the sun's shadow maps, then one pass onto the window
        graph.begin();
        renderer.begin(app.gpu(), time);
        renderer.set_lighting(app.gpu(), &light, &view);
        renderer.draw_shadows(app.gpu(), frame.encoder(), &list);
        let depth = graph.depth(app.gpu(), "depth", frame.width(), frame.height(), 1);
        let colors = [ColorAttachment::clear(frame.view(), gpu::linear(Color::rgb(40, 50, 70)))];
        let mut pass = graph.pass(frame.encoder(), "scene", &PassDesc::with_depth(colors.as_slice(), DepthAttachment::clear(depth.view())));
        let target = Target::of(frame.view(), Some(depth.view()));
        renderer.draw_solid(app.gpu(), &pass, target, &view, &list);
        renderer.draw_sky(app.gpu(), &pass, target, &view);
        renderer.draw_blended(app.gpu(), &pass, target, &view, &list);
        pass.end();
        app.finish(frame);
    }
}
```

## Engine APIs

- Use `Model::from_source` to open GLB or glTF models from an asset source. The model
  can batch static copies with `draw_instances`, tint posed meshes with
  `draw_posed_tinted`, and place attachments with `bone_world` or `Pose::socket_world`.
  Load clips from another rig with `load_clips_from_glb` and `BoneAliasMap::humanoid`.
  `AnimGraph` applies persistent masked layers over its base state before one-shots.
- Use `Renderer::pbr_material`, `pbr_textured`, or `unlit_material` for standard
  materials. For stencil, give `Renderer::draw` a pass with a depth-stencil target
  such as `TextureDesc::depth_stencil`. Set the material's stencil operations and
  reference with `with_stencil` and `with_stencil_reference`. Use `with_order` to
  schedule writes before tests within a queue. `with_depth_compare` sets the exact
  GPU comparison, so choose it for the view's depth direction.
- Use `App::is_touch_device` or the first touch to enable on-screen controls. Arrange
  a `TouchPad` in the pixel safe area with `layout_twin_stick`, then pass it to
  `PlayerInput::update_with_touch` to read analog axes and button actions alongside
  keyboard, mouse, and gamepad bindings.
- Use `SoundBank` to shuffle variations for named cues with common playback options.
  The optional `run_game` and `run_screens` runners provide a `GameCtx` with
  source-backed sound and music loading, a touch-pad update hook, and a `Store` that
  flushes on suspend and clean exit. On the Web the runner also queues storage sync
  when saved values change.

## Packages

Each directory under `src/` is a package; a game imports the ones it uses.

| Package | What it holds |
|---|---|
| `ebegine::app` | `App`: the window, the GPU and the frame loop (`app.frame()`, `app.finish(frame)`); sizes, fullscreen, vsync, a frame cap, a mode without a window, screenshots, locking the pointer; on a phone, the part of the screen nothing covers (`safe_area`), how big to draw (`display_scale`), leaving and coming back to the screen (`suspending`, `resumed`, `low_memory`), a tap of its motor (`haptic`), the system's accessibility settings (`accessibility`), the rate its display is asked for (`set_display_rate`) and what UIKit says of the edges (`screen_edges`). `app::web`: what a page needs (the canvas's size, fullscreen, touch screens, saves kept in the browser). |
| `ebegine::gpu` | The GPU, shaped like WebGPU: `Gpu`, `Texture`, `Sampler`, `Buffer`, `Shader`, `BindLayout`, `BindGroup`, `Pipeline`, `Encoder`, `RenderPass`, reading textures back, timing passes. The only package that names wgpu. |
| `ebegine::shader` | `Library`: WGSL put together from named modules with `#import`, `#define` and `#ifdef`, errors told by module and line, files watched on the desktop. |
| `ebegine::input` | `Input` (keys, mouse, touches, typed text), `TouchPad` (sticks and buttons on a touch screen that press keys), `Pads` (gamepads, rumble, and `PadKind` for the names and pictures of their buttons), and actions: `ActionMap`, `Binding`, `PlayerInput`. |
| `ebegine::audio` | `Mixer` on SDL_mixer: sounds with voices, sounds at places in the world (muffled by distance and direction), music that fades across, raw streams, on a graph of buses with sends, Freeverb, low-pass filters, limiters, meters and pools of voices. |
| `ebegine::files` | Files by their paths wherever a program's own files are kept: `read`, `read_text`, `is_file`, `list_dir`, which on Android also find the files packed in the app. The engine's loaders go through them. |
| `ebegine::assets` | `Source`: files from directories, zip paks, memory, the page or a phone's app; images, textures (KTX2 too, transcoded to the block format the GPU reads), cube maps, glTF, shaders. |
| `ebegine::draw2d` | `Draw2d`: one batch of rectangles, gradients, circles, lines, textures, nine-patches, rounded shapes, distance fields and shapes drawn by their distance (with shape programs of a game's own), with blend modes, a scissor, a 2D camera and effects written in WGSL. |
| `ebegine::text` | `Font`: TrueType text with measuring and wrapping, kerning, fallback fonts and distance-field glyphs for big text; `Span`s of rich text laid out on shared baselines (`lay_out`) and made from tagged text (`markup`). |
| `ebegine::ui` | `Ui`: an immediate game UI (panels, buttons, text styles, meters, layout, focus by keys and pad), and `Banner`, `Popups`, `Transition`. `Tree`: a retained UI on `ebegine::layout`, with `Paint` per state (normal, hover, press, selected, disabled) fading between them, `Theme`, builders for `button`, `checkbox`, `slider`, `text_input` (`EditStarted`/`EditEnded` for on-screen keyboards), `scroll_view` (wheel, scroll bar, and dragged by a finger or with `set_drag_scroll` by the mouse, gliding on when let go), `list`, `tabs`, `rich_label`; `UiEvent`s, Tab focus and spatial focus by arrows and gamepads (`move_focus`, `navigate`, `turn_page`; the focus looks hovered only while keys or a gamepad use it, `set_focus_shown`), hold to choose (`set_hold`), modal scopes, drag and drop, tooltips, `fade_to`/`slide_to`, `animate` of opacity, offset, scale, turn and the colours of box, text and shadow. Looks: `Paint::with_gradient`, `with_shadow` (`set_shadows(false)` leaves them out on a slow GPU), outlines, shape-program skins, pictures with round corners (`set_image_radius`), nodes that add their light (`set_blend`), a press timed apart from the hover (`set_press_transition`). `accessible()` lists what a screen reader would be told (`Role`, `set_label`); `background`, `text_color`, `shadow_color`, `image_tint` and `paint` read a node's look back. |
| `ebegine::gizmos` | `Gizmos`: lines and solids for debugging in a 3D pass. |
| `ebegine::render` | `Renderer`, `Mesh`/`MeshBuilder`, materials and kinds of material written in WGSL, `DrawList`, `FrameGraph`, `Camera`/`OrbitCamera`, `Lighting` (a sun with shadows in slices, point lights and spots with shadows, sky, fog, light from an environment), instances, `QuadBatch`, `Model` (`Model::open` for a `.glb` or `.gltf` file) with skeletons (`model.pose()`, `model.clips()`, `draw_posed`, `draw_bound`), `Emitter`/`Snowfall`/`Particles`. |
| `ebegine::post` | `Post`: a scene of half floats finished into a picture: tone maps, bloom, grading (and tables of it, `GradingTable`), lens flares (`LensFlare`), tints, vignette, grain, FXAA, sharpening, big pixels. `Smaa`: edges smoothed by their shapes. `Taa`: the frames of a view joined over time, and into a bigger picture (High tier). `Meter`: exposure that follows the light. `Focus`: depth of field, `MotionBlur`: motion blur (High tier). |
| `ebegine::layout` | No GPU: a retained tree of nodes with a `Style` (CSS properties and defaults, or `Style::css("width: 50%; gap: 8px")`), laid out by flexbox and CSS grid as Bevy's UI is (checked against taffy 0.14 on 79 trees): `Val` in px, %, vw/vh/vmin/vmax; `Track`s with `fr`, `minmax`, `repeat`; `GridPlacement` lines and spans; absolute insets; `Overflow` clipping and scrolling; `z_index` and `global_z_index`; `Measure` closures for text. `rect`, `content_rect`, `clip`, `visible_rect`, `set_scroll`, `paint_order`, `pick`. |
| `ebegine::anim` | No GPU: `Skeleton`, `Clip` (keys relative to each bone's parent, from glTF, made in code or retargeted by bone names; `RootMotion`), `Pose`, `BoneMask`, `Animator` (crossfades and layers, blended or added), `SkinBinding` (parts skinned to another skeleton, bent by bones of the same names). `ebegine::render` names the same types. |
| `ebegine::kit` | No GPU: `Ease`, `Tween`, `Timer`, `Shake`, `Meter`, `Atlas`, `Animation`, noise, `FixedStep`, `States`, `Interpolated`, inverse kinematics. |

Two more packages put other libraries on the engine: [ebegine_imgui](../ebegine_imgui)
(Dear ImGui) and [ebegine_box3d](../ebegine_box3d) (Box3D's debug drawing and ragdolls).
[ebegine_cloth](../ebegine_cloth) is cloth on it: Verlet points and sticks from a mesh, soft
and skinned pins, capsules, drawn as a mesh that changes every frame.

## How a frame goes

* `app.frame()` gives a `Frame` (its encoder, the view of the window's texture, its size,
  `dt` and `time`) or `None` when the program should end; `app.finish(frame)` shows it.
* A game makes its own passes: `frame.encoder().render_pass(..)`, or `graph.pass(..)` of a
  `FrameGraph`, which also lends targets by name (`graph.color`, `graph.depth`,
  `graph.multisampled`) and gives them back when no frame asks for them.
* With lights: `renderer.begin`, `renderer.set_lighting` for the view the frame is seen
  from, `renderer.draw_shadows` between passes, then in the scene's pass `draw_solid`,
  `draw_sky` and `draw_blended`. A screen split between players does that once for each
  view.
* Or all of that in one call: `renderer.render_view(gpu, frame.encoder(), &mut graph,
  ViewId::MAIN, &view, &lighting, &list, &SceneSettings::new())` sets the light, draws the
  shadow maps and the scene through the graph (so every pass is named and timed), and
  gives back the textures it drew into; `scene.color` is what `Post` takes. It is where
  the High tier's extra passes go, so a game that uses it gets them without a change. A
  screen split between players calls it once for each, with a `ViewId` of its own.
* On the High tier, with one sample a texel, `render_view` draws the view after a
  prepass: the solid things' depth first, with their normals and roughness
  (`scene.normal`) and how far each texel moved since the frame before (`scene.motion`,
  in parts of the target), then the colours of exactly what is in front. The depth is a
  float that runs from 1 at the near plane to 0 far away (`scene.reversed`; a shader
  reads which from `view.depth`), which keeps far things in order, and shaders can read
  it. `SceneSettings { prepass: false, .. }` draws the plain way.
* A thing is known to have moved when the game says which thing it is:
  `list.key(player.id)` before its draws and `list.key(0)` after, or
  `Instance::with_key`. Without a key a drawing is taken to have been where it is, which
  is right for what stands still.
* Edges are smoothed over time on the High tier: `SceneSettings::new().jittered()` draws
  each frame moved by another part of a pixel (`scene.jitter`; eight places, then the
  same again), and `taa.resolve(gpu, encoder, &mut graph, ViewId::MAIN, &scene,
  &TaaSettings::new())` joins it to what it remembers of the frames before and gives the
  light `Post` takes in place of `scene.color`. What is remembered follows the motion of
  each texel and is pulled back to this frame's colours where it no longer fits them, so
  nothing trails behind what moves. `PostSettings { sharpen: 0.5, .. }` gives back the
  crispness joining costs. A view without a prepass (the Baseline tier, several samples
  a texel) comes back from `resolve` as it is, so a game calls it either way.
* The graph also keeps a target together with what the frame before drew into it
  (`graph.history(gpu, name, &desc)`), and a shader's `view` has where the camera was a
  frame ago (`view.clip_from_world_before`).
* 2D and the UI are batches flushed into a pass: `draw.flush(gpu, &pass)`,
  `ui.flush(gpu, &pass)`. A pass with a depth target takes only what was made for one,
  so the UI usually gets a last pass of its own (`ColorAttachment::keep(frame.view())`).

## Good to know

* Colours are `gfx_core::Color` (sRGB bytes); what the GPU layer takes as numbers is
  linear light (`gpu::linear(color)`). The window's texture is sRGB unless
  `AppDesc::srgb` says otherwise.
* A material is a kind plus its values. A kind is a WGSL module with
  `fn surface(in: SurfaceIn) -> Surface` and, if it wants, `displace` and `fog`; `unlit`
  and `pbr` are built in. `renderer.kind(..)` compiles it and tells what is wrong with it.
  [docs/ebegine.md](../../docs/ebegine.md) has one written out.
* A kind is compiled more than once: with holes, blended, for shadow maps, with bones.
  Each is a `Variant`, a set of `#define`s, and `renderer.kind(..)` compiles those every
  material may need with one wait for the GPU. A kind can have switches of its own
  (`KindDesc::with_features("WET FLAKES")`, asked about with `#ifdef WET`), which a
  material turns on (`MaterialDesc::with_features(renderer.feature(kind, "WET"))`); the
  shaders that takes are compiled by `renderer.prepare(gpu, &library)` between frames,
  and until then the material is drawn without them.
* On the High tier the instances and bones of a list are sent to the GPU once a frame,
  into storage buffers, however many views and shadow maps draw the list: a pass sends
  only which of them it draws. Nothing changes for a game, except that a skin has as
  many bones as it was given (the Baseline tier bends by the first 128) and that skinned
  draws of one mesh with one material are one draw call. A tier's shaders are the
  variants `renderer.drawn_as(variant)` names.
* Lights at points and spots (`Lighting::points`, `spots`) are looped over on the
  Baseline tier: the first 16 points and 8 spots light, the first 4 points that ask cast
  shadows, each into a cube of maps of its own, and spots cast none. On the High tier
  they are sorted into clusters of the view, so that a texel reads only the lights that
  reach it: 256 of them light, and those that ask cast shadows into squares of one atlas
  (`Shadows::atlas_size`), drawn in one pass, while it has room: six squares of
  `point_size` a point, one of `spot_size` a spot, 64 squares at most.
  `renderer.lamp_stats()` says what was left out. With few lights both tiers draw the
  same picture.
* An `EnvironmentFilter` makes the `Environment` of an image of everything around on
  the GPU: `filter.of_hdr(gpu, "sky", &decode_hdr(bytes)?, 256)` for a Radiance picture,
  `of_panorama` for any picture laid out flat, `of_cube` for a cube texture, which may
  be one drawn a moment ago. Its levels are blurred as rougher and rougher surfaces
  mirror the image, and one holds the soft light; `renderer.set_environment` takes it as
  any other.
* On the High tier a room mirrors itself: `renderer.set_probes(gpu, [Probe::room(center,
  size)].as_slice(), 128)` names the places the scene is looked at from and the box each
  stands for, and `renderer.capture_probe(gpu, &filter, 0, &lighting, &list)` draws one,
  once or whenever the room changes. Surfaces in a probe's box mirror its image where
  the mirrored ray leaves the box, so walls are mirrored where they stand; outside every
  box they mirror the environment.
* The sky can be the one air makes: `SkyMaker::new(gpu, &mut library, 128)?` draws the
  sky of `Atmosphere::earth()` for where the sun is (`maker.draw(gpu, &air, 0.2,
  sun.direction, light)`), `maker.environment(gpu, &filter, 64)` is that sky as the
  scene's environment (`renderer.set_environment(gpu, Some(..), true)` to see it too),
  and `air.sun_below(0.2, sun)` is the sun as the air leaves it, red when it is low. On
  every tier, and drawn again whenever the sun has moved.
* Exposure that follows the light, as a camera's does, on every tier:
  `let exposure = meter.measure(gpu, encoder, &mut graph, ViewId::MAIN, &scene.color,
  &AutoExposure::new(), dt)` each frame, with a `Meter::new(gpu, &mut library)?`, is what
  to give `PostSettings::exposure`: the scene's middle brightness brought to grey,
  followed quickly into the light and slowly into the dark.
* Depth of field, on the High tier: `focus.blur(gpu, encoder, &mut graph, ViewId::MAIN,
  &light, &scene, &view, &FocusSettings::new(4.0).with_stop(1.4))`, with a
  `Focus::new(gpu, &mut library)?`, is `light` as through a lens set 4 metres off and open
  at f/1.4: sharp there, blurred before and behind as that lens would blur it.
* Motion blur, on the High tier: `smear.blur(gpu, encoder, &mut graph, ViewId::MAIN,
  &light, &scene, &view, &MotionBlurSettings::new())`, with a
  `MotionBlur::new(gpu, &mut library)?`, smears what moved since the frame before along
  the way it went, as a shutter open half the frame would.
* Temporal upscaling, on the High tier: draw the view at
  `post::scaled_size(width, height, 0.67)` and join its frames with
  `TaaSettings::new().upscaled_to(width, height)`: a picture of the full size for less than
  half the lighting. `DynamicScale::new(16.0)` finds the scale that keeps a frame within
  16 ms, from `scale.update(graph.total_ms())` each frame.
* A colourist's look: `post.set_grading_table(gpu, &post::parse_cube(text)?)` with
  `PostSettings { graded: 1.0, .. }` looks the picture up in a table from a grading tool's
  `.cube` file (or `GradingTable::from_strip` for slices painted side by side).
* Lens flares: `light = flare.apply(gpu, encoder, &mut graph, ViewId::MAIN, &light,
  &FlareSettings::new())` before the post-processing, with a `LensFlare::new(gpu, &mut
  library)?`, leaves ghosts and a halo of the brightest lights; `flare.set_dirt(gpu,
  &image)` puts dirt on the lens where they are brighter.
* SMAA: make the picture into a target of bytes (`graph.color(gpu, "picture", width,
  height, Format::Rgba8)`), then `smaa.apply(gpu, encoder, &mut graph, &picture,
  frame.view())` with a `Smaa::new(gpu, &mut library)?` smooths its edges onto the screen.
* Lights with a size and lights with a pattern, on the High tier:
  `light.areas.push(AreaLight::facing(center, Vec3::NEG_Y, 4.0, 1.5, color, 5.0, 14.0))`
  is a rectangle that glows, which lights softly what is near it and is mirrored as a
  rectangle (draw a glowing rectangle there for it to be seen itself; no shadows), and
  `spot.with_cookie(renderer.add_cookie(gpu, &image))` is a spot that shines through a
  picture. Below that tier the rectangle is a light at a point and the spot is plain.
* Mist that the lights light (volumetric fog), on the High tier: `light.mist =
  Mist::new(0.04).with_height(1.5, 0.5)` fills the air with mist that the sun, the lamps
  and the light from all around light, with their shadows falling through it;
  `light.mist_boxes.push(MistBox::new(center, extent, 0.3))` puts more in a box and
  `MistBox::clearing(center, extent)` takes it out of one. `Renderer::render_view` finds
  it in two compute passes and everything it draws is seen through it. `Fog` is the fog
  of every tier.
* Surfaces with layers, on every tier: `renderer.add_layered(gpu, &mut library)?` makes
  the kind `layered`, whose values are a `Layered`:
  `Layered::of(pbr).with_clearcoat(1.0, 0.05)` is car paint, `.with_sheen(color, 0.5)`
  velvet, `.with_anisotropy(0.8, 0.0)` brushed metal (along the tangent),
  `.with_ior(2.4)` and `.with_specular(strength, color)` set how much a dielectric
  mirrors. `.with_transmission(1.0).with_volume(0.1, tint, 0.5)` is glass, drawn with
  `MaterialDesc::with_refraction()` so that the High tier shows what is behind it bent
  and blurred by its roughness (the surroundings elsewhere); `.with_diffuse_transmission`
  lets light through a leaf or a lampshade, and `.with_subsurface(0.5, red)` carries it
  round under skin. A `Model` draws glTF materials with `KHR_materials_clearcoat`,
  `_sheen`, `_anisotropy`, `_specular`, `_ior`, `_transmission`, `_volume` or
  `_diffuse_transmission` with it once the renderer has it.
* Relief, on every tier: `Pbr::new(color).with_normal_map(1.0).with_parallax(0.02, true)`
  reads the normal map's alpha as a height (1 at the surface, 0 two centimetres down) and
  moves the textures as the view slants through it, the relief shading itself from the
  sun; the outline, depth and shadows of the surface stay flat.
* Decals: `let mark = renderer.decal(gpu, &DecalDesc::new(Color::white()).with_normal_map(1.0),
  picture.view(), Some(bumps.view()), &sampler);` and `list.decal(&mark, place)` lay a picture
  down a box onto what is in it, before it is lit. The High tier lays them in their own pass
  after the prepass, onto bent surfaces as well as flat ones; elsewhere each is a flat
  picture across the middle of its box.
* See-through things in any order: `SceneSettings { transparency: Transparency::Weighted,
  soft_edges: 0.3, .. }` sums a view's see-through things whatever their order and puts
  the sums over the picture after (one sample a texel, every tier), and fades them into
  the solid things just behind them (High, after a prepass). Call
  `renderer.prepare(gpu, &library)` between frames: until it has compiled the shaders
  that sum, the view is drawn sorted. With several samples a texel, materials with holes
  cut them by their alpha as coverage.
* Particles by the hundred thousand, on the High tier: a `GpuParticles` takes an
  `Emitter`'s `ParticleSettings` and moves its particles on the GPU
  (`sparks.simulate(gpu, encoder, &mut graph, dt); sparks.draw(&mut list);`), bouncing
  them off what the view saw once it is told `sparks.collide_with(&scene, &view)`.
* Faces that smile, on the High tier: a mesh built with `builder.morph_target(deltas,
  normals)` is moved towards each target by weights given with each drawing
  (`list.draw_morphed(&face, &skin, world, [0.8, 0.1].as_slice())`), before its bones
  bend it. A `Model` reads glTF morph targets and draws them at the file's weights, or at
  an animation's (`model.draw_weighted(&mut list, world, model.weights_at(0, t).as_slice(),
  None)`). Below High a morphed mesh is drawn as built.
* Thousands of things culled by the GPU: `SceneSettings { gpu_culling: true, .. }` has
  `render_view` test the solid things of a view in a compute pass and draw what it kept
  indirectly, one draw for each mesh of each material, from vertex and index buffers the
  meshes share. What it cannot draw that way (see-through, ordered, skinned, morphed) is
  drawn as before, and so is the picture. With `occlusion_culling: true` as well, what
  stood behind something in the frame before is left out, unless the prepass shows that it
  no longer does.
* Materials without a bind between them, on the Ultra tier: after
  `renderer.set_bindless(gpu, true)` (and the next `prepare`) the `pbr` and `unlit`
  materials are read from one table of all of them, bound once a pass, and each instance
  finds its own there by a number. The picture is the same. With `SceneSettings {
  gpu_culling: true, multi_draw: true, .. }` as well, what the GPU culled is drawn in one
  call for each pipeline.
* Detail where it can be seen: `MeshLods::build(gpu, "rock", &builder, &LodDesc::new())`
  simplifies a mesh with meshoptimizer (`vendor/meshopt`) into levels of the same
  vertices, and `list.draw_lods(&lods, &material, world)` draws each instance at the
  simplest level whose error covers under a pixel of its view
  (`renderer.set_lod_error(pixels)`); `model.make_lods(gpu, &LodDesc::new())` does it for
  a whole glTF scene. With `renderer.set_lod_fade(0.5)`, on High, a level fades into the
  next through a pattern of pixels instead of changing at once. `list.set_range(Some(
  VisibilityRange::new(0.0, 50.0).with_fades(0.0, 5.0)))` has the draws that follow seen
  only up to 50 units away, fading out over the next 5 as whatever has a range that fades
  in there fades in.
* Textures that come in as they are needed: `renderer.stream_texture(gpu, "rock",
  TextureSource::Ktx2 { bytes, srgb: true })` keeps the small levels of a texture, and a
  material made with `renderer.streamed_material(gpu, &desc, [(0, rock, sampler)])` gets
  the larger ones, a level a frame, as it is drawn larger, within a budget of memory
  (`StreamSettings`), letting them go again once it is no longer seen.
* Light baked in the tool a scene was made in is read on every tier:
  `MaterialDesc::new(renderer.pbr()).with_lightmap(light.view(), &sampler)` is a material
  whose light from all around is an image, read with a mesh's second texture coordinates
  (`decode_hdr(bytes)?.lightmap(gpu, "hall", 1.0)` makes one of a Radiance picture, and
  `Instance::with_lightmap_part(scale, offset)` names a thing's part of an atlas). The
  sun and the lamps are added to it as to any surface.
* And a room keeps its light: `renderer.set_irradiance(gpu,
  [IrradianceVolume::room(center, size, 2.0)].as_slice())` puts a place about every two
  units through a box of the scene, and a `Baker` looks from each for the light that
  arrives there by way of everything else, a few places a frame
  (`baker.step(&mut renderer, gpu, &filter, &lighting, &list, 16)`), as many times over
  as light is followed from surface to surface. What it finds is the light from all
  around of every surface in the box, written by `renderer.irradiance_bytes(gpu)` and
  read again by `renderer.set_irradiance_from(gpu, bytes)`.
* `SceneSettings::bouncing()` has what is lit in the picture light what is beside it on
  the High tier: `render_view` follows rays every way a surface faces through what its
  prepass left, one for every fourth texel a frame, and what they land on gives its
  light of the frame before in place of the light from all around (`Bounce`: how far, how
  many steps, how much of it is added). What is not in the picture throws nothing.
* `SceneSettings::mirroring()` has smooth surfaces mirror what else is in the picture on
  the High tier: `render_view` follows each texel's mirrored ray through what its prepass
  left, and takes what it lands on from the frame before (`Reflections`: how far, how
  rough, how many steps). What is not in the picture is mirrored from the environment as
  before.
* `SceneSettings::occluded()` keeps the light from all around out of corners and creases
  on the High tier: `render_view` looks through what its prepass left for what stands in
  that light's way around each texel (`Occlusion`: how far, how many directions), and
  joins what it finds over the frames. The depth it looks through
  (`SceneTargets::seen`) is kept at every smaller level, the nearest of what each texel
  covers.
* `Shadows::softened()` asks the High tier for its best shadows: edges that widen with
  the distance to what casts them (`sun_size`, `lamp_size`), the sun's slices mixed where
  they meet (`blend`), and the small shadows of what lies on other things, found in the
  picture itself (`contact`; `render_view` after a prepass). Each is a number of
  `Shadows`, 0 for off, and the Baseline tier draws its shadows as it did.
* Everything drawn is an instance with a tint and four numbers of its own
  (`Instance::with_tint`, `with_custom`), so thousands of the same mesh are one draw.
* In a browser, make pipelines before the first frame (`Post::prepare`, materials made
  at start): waiting for the browser's word on a shader loses the frame being drawn.
* Files that come with a program are read through `Source::resources()`; for a page add
  `[native.emscripten] link_args = ["--preload-file", "assets"]` to the program's
  `ebe.toml`, and for a bundle or a phone's app `resources = ["assets"]` under
  `[metadata]`. An Android app's files are inside its package, where `core::fs` does not
  reach: `Source`, the mixer's, a model's and a shader library's files are read through
  `ebegine::files`, which does, so `"assets/hero.png"` is the same file everywhere.
* On a phone (see "On phones" below) a window is the whole screen. Keep what is read or
  touched inside `app.safe_area()`, size it by `app.display_scale()`, and save in the
  frame in which `app.suspending()` is true: the next `app.frame()` returns when the
  player is back.
* The renderer keeps to what OpenGL ES 3 could also do (at most 4 bind groups, textures
  bound with their samplers, no compute), and only `ebegine::gpu` names wgpu, so that a
  WebGL backend can be added behind it later. There is none today: a browser without
  WebGPU cannot run it.
* What is past that is said by the device's tier (`gpu.tier()`, `gpu.caps()`): `Baseline`
  is the profile above; `High` is every desktop GPU and every browser with WebGPU, and has
  compute shaders, storage buffers and textures, textures bound alone, and draws that read
  their numbers from a buffer; `Ultra` is for what only the desktop's wgpu has: binding
  arrays of textures (`LayoutEntry::TextureArray`) and many indirect draws in one call
  (`caps.multi_draw`, and `caps.multi_draw_count` on Vulkan and Direct3D 12). A program
  asks before it uses one (`gpu.supports(format, Use::Storage)`, `caps.bc`), and
  `AppDesc.max_tier` or the environment variable `EBEGINE_TIER=baseline` holds a device
  down, to see what a game looks like on the least of them.
* Where loading time goes: run with `EBEGINE_LOAD_LOG=1` and the engine writes how many
  milliseconds each shader, pipeline, kind of material, texture upload and model took
  (`totals` keeps the totals without the lines); a game times its own steps with
  `kit::LoadTimer` and writes the totals with `kit::print_load_totals`. On Metal, Vulkan and
  in browsers the first start after shaders change compiles every pipeline (about half a
  second each for a material's on Metal); later starts find them in the system's shader
  cache.

## On phones

`ebe run --target ios-sim` and `ebe run --target android` build a game for the iOS
simulator or an Android phone, make an app of it and start it ([SDL3](../sdl3) has how an
app starts; [wgpu_sdl3](../wgpu_sdl3) the screen's surface). The game's `fn main` and its
loop are the desktop's. What differs:

* **The screen.** The window fills the screen whatever size `AppDesc` asks for, and turns
  with the phone (`orientations` under `[metadata]` says which ways). `app.safe_area()` is
  the part of a frame clear of the notch, the rounded corners and the system's bars: draw
  the picture over the whole frame and the HUD inside the safe area. `app.display_scale()`
  is how many pixels a thing one pixel big on an ordinary screen should take (about 3 on
  phones): `Ui::set_scale` takes it.
* **Leaving the screen.** When the player goes to the home screen or another app, or a
  call comes, one more frame is drawn with `app.suspending()` true: save there, as the
  system may end an app it does not show without another word. The next `app.frame()`
  then waits, with the sound stopped, until the app is shown again, and gives a frame
  with `app.resumed()` true and an ordinary `dt`. `app.low_memory()` is true in a frame
  before which the system asked for memory back (Android asks each time an app leaves the
  screen). On Android the picture's surface is made anew on return; the engine does that.
* **Touch.** `Input::touches()` has every finger. SDL also tells the first finger as the
  mouse with its left button, so `ui::Ui` and `ui::Tree` work under a finger as they do
  under a pointer. A `TouchPad` puts sticks and buttons on the screen that hold keys
  through `Input::inject_key`, so a game's keys and its `ActionMap` need no second way
  in; `ui::draw_touch_pad` draws one. A text field shows the on-screen keyboard when the
  game calls `start_text_input` of `app.window()` on `Event::EditStarted`, as it does for
  typing on a desktop.
* **The system's bars.** An iPhone app has none. An Android app keeps its status and
  navigation bars until `app.set_fullscreen(true)`, which hides them until a swipe from an
  edge (immersive) and lets the picture run under the camera cutout; `app.safe_area()` is
  then clear of the cutout alone, where with the bars shown it is also clear of them and of
  the strips at the sides in which the system's Back gesture begins.
* **Back.** Android's Back button, or the swipe that stands for it, closes the app unless
  the program asks for it before the window opens (`sdl3::set_hint(
  sdl3::HINT_ANDROID_TRAP_BACK_BUTTON, "1")`); it is then the key `input::KEY_BACK`.
* **The motor.** `app.haptic(Haptic::Light)` taps it once (`Light`, `Medium`, `Heavy`:
  UIKit's impact feedback, Android's tick, click and heavy click). An Android app asks for
  `android.permission.VIBRATE` under `[metadata.android] permissions`.
* **What the user asked the system for.** `app.accessibility()` gives the system's Reduce
  Motion (on Android, animations turned off), Increase Contrast, bold text, whether a
  screen reader runs and the size of text asked for; `None` on a desktop. The settings
  change while a game runs: ask about once a second, and hand Reduce Motion to
  `Tree::set_reduce_motion`.
* **The display's rate.** `app.set_display_rate(60.0)` asks an Android display that does
  90 or 120 Hz for 60 (Android 11 and later), which paces frames evenly where a cap alone
  does not.
* **Sound among other apps.** A new `Mixer` on an iPhone plays over the user's own music
  and makes it quieter; `mixer.set_session(false, true, false)` leaves the music as loud
  as it was, and `(true, false, false)` makes the game silent under the Ring/Silent
  switch.
* **Files.** See `Source::resources()` above; a game's saves go to `kit::Store` or a
  directory of `core::app`.
* **The GPU.** An iPhone is the High tier; an Android phone's tier is what its Vulkan
  driver can do, and the emulator's is a software one. There is no OpenGL ES backend yet,
  so a phone without Vulkan cannot run a game.

## Building

The desktop build compiles wgpu from Rust source the first time (a few minutes; it needs
Rust and libclang, see [wgpu](../wgpu)) and SDL3 from C. The browser build needs the
Emscripten SDK:

```sh
ebe run                                # a window
ebe build --target wasm32-emscripten   # a page under .ebe/web/dev
```

## Examples and tests

| Example | What it shows |
|---|---|
| `examples/cube` | the app, the GPU layer and a shader of its own |
| `examples/2d` | shapes, text, an effect, gizmos |
| `examples/ui` | the UI steered by keys and a gamepad |
| `examples/widgets` | the retained UI: tabs, an inventory with drag and drop and tooltips, a checkbox, sliders, a text field, a list and a modal dialog, rich text, gamepad steering and hold to choose |
| `examples/meshes` | meshes, materials, a kind of material, instances |
| `examples/lights` | the sun, point lights, shadows, sky and fog |
| `examples/post` | post-processing |
| `examples/model` | a glTF model, its skeleton and clips, particles |
| `vendor/ebegine_imgui/examples/tools` | Dear ImGui and Box3D's debug drawing |
| `examples/torches` | a small lit level of quads with an orbit camera and a button |
| `examples/sled` | a whole small game: Box3D, a landscape, split views |
| `examples/showcase` | all of the renderer in one hall, a panel that turns each part on and off and times every pass, `--tier`, `--scene file.glb` |

Each takes `--frames N`, `--headless` (no window) and `--screenshot file.png`.

With `ebe run --trace`, `App::frame` and `App::finish` record an `ebegine` frame
stream in the Ebe inspector. Frame time includes presentation and frame-rate pacing.
`run_game` records a `Startup` region, and games can mark phases such as `Menu` and
`Gameplay` with `core::trace_region`.

The engine's tests are a project of their own, `tests/ebegine` (`ebe test` there; they
draw without a window), and `tests/ebegine_extras` for the two glue packages.

Some of them compare whole pictures: `ebegine::golden` keeps a PNG beside a test
(`testdata/` in the test's package) and says whether what is drawn now is that picture,
near enough for another GPU's rounding. A game's own tests can do the same:

```rust
Golden::beside_tests().check("yard", &image)?;   // `ebe test --update` keeps a new one
```

The showcase checks its own frame against `examples/showcase/golden`, one
picture a tier (`--golden DIR`; `UPDATE_GOLDEN=1` keeps what is drawn). Look at a
picture before committing it.
[docs/ebegine.md](../../docs/ebegine.md) says what replaces what for a game that comes
from raylib, gamekit or engine3d.


## Graphics backend roadmap

A WebGL 2 / OpenGL ES 3 fallback remains a separate milestone for browsers without
WebGPU and Android devices without Vulkan. Its scope is the Baseline tier behind
`ebegine::gpu`, including feature reporting and shader compatibility.
