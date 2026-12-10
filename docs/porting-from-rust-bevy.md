# Porting a game from Rust and Bevy

This guide uses [engine3d](../vendor/engine3d/README.md) for rendering and
[Box3D](../vendor/box3d/README.md) for physics. The repository examples use the raylib stack.
[On SDL3 and OpenGL](#on-sdl3-and-opengl) covers the SDL3 stack with physically based
lighting on GL 3.3 and WebGL 2.

The work is a translation, not a rewrite: the game's logic keeps its shape, and what changes
is the scaffolding around it. Bevy decides when a system runs and hands it the data it asks for. In the examples in this
guide, a tick calls systems in order with the parts of the game struct they need. The optional
[`world` package](../vendor/world/README.md) provides an ECS for games that use component queries.

## What replaces what

| Rust | Ebe |
|---|---|
| `bevy::app`, `bevy::ecs` | The game’s own structs and functions, or `world::Runner` and `world::World` (see [The ECS](#the-ecs)) |
| `Time`, `Time<Fixed>`, `FixedUpdate` | `engine3d::Time`, `engine3d::FixedStep` |
| `TransformInterpolation` | `engine3d::Interpolated<T>` |
| `States`, `OnEnter`, `OnExit`, `in_state` | `engine3d::States<S>` and a `match` |
| `glam` (`Vec3`, `Vec3A`, `Quat`, `Mat4`, `Affine3A`) | `core::math3d`, with glam's names and glam's split between plain and SIMD types |
| `Transform`, `GlobalTransform` | `core::math3d::Transform` |
| `bevy_pbr`, `bevy_core_pipeline` | `engine3d::Renderer` (sun with cascaded shadows, point lights, sky, fog, tone map), `PbrMaterial`, `PostProcess` (bloom, grading, FXAA) |
| `Mesh`, `Assets<Mesh>` | `engine3d::MeshBuilder`, `GpuMesh`, `DynamicMesh` |
| Custom `Material`s in WESL | GLSL surface functions given to `Renderer::add_surface` |
| `VisibilityRange`, instanced scenery | `engine3d::InstancedBatch` with distance ranges |
| `bevy_hanabi` | `engine3d::Emitter`, `engine3d::Snowfall` |
| Skinned meshes, `AnimationPlayer` | `engine3d::Pose`, `Animator`, `Renderer::draw_model`; on ebegine, `ebegine::anim` (no GPU, so a headless server poses too) |
| `AnimationGraph` blends and masks, retargeted libraries, parts skinned by bone name | `ebegine::anim`: `Animator::add_layer` with a `BoneMask`, additive layers, `Clip::retarget`, `Clip::extract_root_motion`, `SkinBinding` with `Model::draw_bound` |
| `bevy_mod_inverse_kinematics` | `engine3d::two_bone_ik`, `fabrik`, `Pose::two_bone_ik` |
| Several cameras into viewports | `engine3d::Camera` and `Viewport::split` |
| `avian3d` | `box3d` (`World`, `Body`, shapes, ray and shape casts, contact events) |
| Avian's debug gizmos | `box3d_raylib` |
| Ragdolls (`bevy_mev_ragdoll`) | `box3d_ragdoll` |
| `bevy_enhanced_input` | `gamekit::ActionMap`, `PlayerInput`, `LocalPlayers` |
| `bevy_ui`, `bevy_smud` | `gamekit::Ui`, `Focus`, `Row`, `Grid`, `anchored`, `wrap_text`, `Shapes` |
| `bevy_audio`, `bevy_kira_audio` | `gamekit::Mixer` (buses, voice pools, 3D pan, music crossfade) |
| `bevy_tweening` | `gamekit::Tween`, `Ease` |
| `serde` with `ron` | `#[reflect]` with `core::ron` |
| `serde_json` | `#[reflect]` with `core::json` |
| `rmp-serde` (MessagePack saves) | `#[reflect]` with `core::msgpack` |
| `if-addrs`, `sys-locale` / `bevy_device_lang`, `libc::malloc_trim` | `core::net::interfaces()`, `core::env::locale()`, `core::trim_heap()` |
| A `.pak` zip of the assets | `core::zip::Archive` and `raylib::set_file_source` |
| `bevy_egui` tools and inspectors | `vendor/imgui` and `imgui::inspect` |
| `tracing` spans for Tracy | `vendor/tracy` (`let _z = tracy::zone("name");`) |
| `rayon`, `AsyncComputeTaskPool` | `core::thread::Pool` |
| Cargo features | `[features]` in `ebe.toml` and `#[cfg(feature = "...")]` |
| `#[test]` in `mod tests` | `#[test]` functions in `_test.ebe` files, run by `ebe test` |

## Crates become packages

Each unmarked directory under `src/` forms a package, so
`vehicle_physics/src/handling/drift.rs` can become `src/physics/handling/drift.ebe` in
`physics::handling`. If its modules need to call one another in both directions, give
`src/physics/` the package and put a `mod.ebe` in each nested directory that should join
it. For example, `src/physics/handling/mod.ebe` makes `drift.ebe` part of `physics`.
Three things differ from Rust modules.

- **All files of a package share one namespace.** Two files cannot both have a private
  `fn clamp_speed`, and a function's name clashes with a type or a local of the same name in
  another file of the package. Rename while porting; prefixing helpers with the file's topic
  is usually enough.
- **Privacy is per package.** `pub(crate)` and `pub(super)` have no equivalent: an item used
  by another package is `pub`.
- **Packages cannot import each other in a cycle.** A crate graph that is already layered
  ports straight across; a cycle between two modules of one crate has to be broken, by moving
  the shared types down, as for crates.

Port from the bottom of the graph up, and finish each layer with its tests passing before
starting the next.

1. **Shared data.** Port settings, enums and game states.
2. **Pure logic.** Port curves, procedural geometry and AI. Read fixtures with `core::ron`
   and compare the results with the Rust implementation.
3. **Physics and rules.** Step Box3D at a fixed tick. Check that inputs and contacts still
   trigger the expected game events.
4. **Rendering and screens.** Bring up the world, then add particles, settings and menus.
5. **Tools.** Port editing and inspection tools last, behind a feature.

A headless slice early on pays for itself: steps 1 to 3 with one map and a scripted run,
printing a trace per tick, gives something to compare with the Rust game before anything is
drawn. `vendor/engine3d/examples/sled` has the shape of it, with `--simulate N` racing bots with no window.

## The ECS

Ebe’s vendored [`world` package](../vendor/world/README.md) provides generational entities,
components, resources, change filters, relationships, observers, schedules, and parallel
query systems. Port a Bevy movement query over `(&mut Position, &Velocity)` with explicit
access terms. The callback receives an entity and its scoped row, and writes through
`Mut<Position>` are tracked.

```ebe
use world::{Query, Read, World, Write};

struct Position { x: f32 }
struct Velocity { x: f32 }

fn movement(world: &mut World) {
    Query::<(Write<Position>, Read<Velocity>)>::new().for_each(world, |_world, _entity, row| {
        let (position, velocity) = row;
        position.x += velocity.x;
    });
}
```

Call `world.defer_insert` or `world.defer_despawn` on the callback’s world to queue
structural edits. A schedule applies them after the system returns.

| Bevy | `world` |
|---|---|
| `commands.spawn((A, B))` | `world.spawn_with((a, b))`; inside a query, `w.spawn()` then `w.defer_insert` |
| `Query<(&A, &mut B)>` | `Query::<(Read<A>, Write<B>)>::new().for_each(world, ..)` |
| `Option<&T>`, `Has<T>`, `Ref<T>` | `Opt<Read<T>>`, `Has<T>`, `Ref<T>` |
| `With<T>`, `Without<T>`, `Or<(With<A>, With<B>)>` | `.with::<T>()`, `.without::<T>()`, `.any_of::<(A, B)>()` |
| `Added<T>`, `Changed<T>`, `Spawned` | `.added::<T>()`, `.changed::<T>()`, `.spawned()` |
| `query.get(e)`, `query.single()` | `query.get(world, e, ..)`, `query.single(world, ..)` |
| `query.par_iter_mut()` | `query.par_for_each(world, &pool, ..)` |
| Contiguous query access | `world.group::<(A, B)>()`, then `query.for_each_slice(world, ..)` |
| `#[require(B)]` | `world.require::<A, B>(\|\| B { .. })` |
| `ChildOf`, `Children`, custom relationships | `set_parent`, or `impl Relationship` and `relate` |
| Component hooks, `On<Add, T>` observers | `on_add`, `on_insert`, `on_replace`, `on_remove`, `on_despawn`, `observe_add` and the others |
| `EntityEvent` propagation | `trigger_propagating::<E, ChildOf>(e, event)` |
| `App`, schedules, `run_if`, states | `Runner`, `Schedule`, `run_if`, `add_state` |
| Parallel executor | `schedule.add_par(..)` with `set_pool`, or `runner.set_threads(n)` |
| Ambiguity detection | Systems that say `reads::<T>()` and `writes::<T>()`, then `schedule.ambiguities()` |

Build ECS-heavy release builds with `--backend llvm`: query loops run several times faster
than with the default Cranelift backend. For a game with a few known entity types, use the
direct struct-based approach shown in the rest of this guide.

| Bevy | Ebe |
|---|---|
| A kind of entity (a sled, a checkpoint) | A struct holding what its components held, in a `Vec` |
| `Entity` | An index into that `Vec`, or a small `#[copy]` handle struct around one |
| `Res<T>`, `ResMut<T>` | A field of the `Game` struct |
| `Query<(&A, &mut B), With<C>>` | A loop over the `Vec`; `With<C>` becomes a field or a separate `Vec` |
| `Option<&T>` in a query | An `Option<T>` field |
| `Added<T>`, `Changed<T>` | A flag set where the change is made, or the work done right there |
| A system | A function taking `&mut Game`, or only the fields it touches |
| System sets and `.chain()` | The order of the calls in `tick` |
| `Commands::spawn`, `despawn` | `push`, and `swap_remove` or a `dead` flag swept at the end of the tick |
| Messages (`MessageWriter`, `MessageReader`) | A `Vec` of events on `Game`, pushed by one function and drained by the next |
| Observers | A direct call where the trigger happened |
| `Local<T>` | A field of whatever the system works on |

For example, a Bevy system that queries position and velocity can become a function that
works on a slice of actors:

```ebe
use core::math3d::Vec3;

struct Actor {
    position: Vec3,
    velocity: Vec3,
}

fn advance(actors: &mut [Actor], dt: f32) {
    for actor in actors.iter_mut() {
        actor.position += actor.velocity * dt;
    }
}
```

Writing the order down is most of the porting work for a schedule, and it is worth doing
from the Rust app before writing any Ebe: `bevy_mod_debugdump` or a log of system names per
tick gives it.

A function that needs two parts of `Game` mutably takes them as two arguments, as above,
instead of `&mut Game`; one that needs a sled and the world can take `&mut Sled` and
`&World` the same way.

## The frame

`engine3d` gives the clocks; the loop is the game's:

```ebe
game.time.update(raylib::frame_time());
while let Some(t) = game.states.transition() {
    if let Some(from) = t.from {
        exit(&mut game, from);
    }
    enter(&mut game, t.to);
}
for _ in 0..game.step.advance(game.time.delta) {
    tick(&mut game);
}
draw(&game, game.step.alpha());
```

`FixedStep` runs 64 ticks a second by default, as Bevy's `Time<Fixed>` does. Anything
drawn from the simulation keeps its last two ticks in an `Interpolated<T>` (`push` in
`tick`, `get(alpha)` in `draw`), which is what Avian's `TransformInterpolation` did. A
state's `OnEnter` and `OnExit` systems become the arms of `enter` and `exit`, and
`run_if(in_state(..))` becomes a `match` on `game.states.current()` in `tick` and `draw`.

## Rust to Ebe, line by line

Most of the language reads like Rust. These are the differences a port runs into most:

| Rust | Ebe |
|---|---|
| `#[derive(Clone, Copy)]` | `#[copy]` |
| `#[derive(Clone)]`, `PartialEq`, `Debug` | Nothing: every type has `.clone()`, `==` and `{}` formatting |
| `#[derive(Serialize, Deserialize)]`, `Reflect` | `#[reflect]` |
| `#[serde(default)]`, `#[serde(rename = "..")]` | `#[default]`, `#[ron(rename = "..")]` (and `#[json(..)]`) |
| `Foo { a: 1, ..default() }` | `Foo { a: 1, ..Default::default() }` |
| `impl Foo { const MAX: f32 = 2.0; }` | The same |
| `type Id = u32;` | The same; an alias, not a new type |
| `HashMap`, `HashSet`, `BTreeMap` | `Map`, `Set`, `SortedMap` |
| `VecDeque`, `BinaryHeap` | `Deque`, `Heap` |
| `vec![a, b, c]` | An array `[a, b, c]` where it can be one; else `Vec::new()` and `push` |
| `Rc<RefCell<T>>` | An index into a `Vec` the owner holds; `Cell` for a copy value |
| `Arc<Mutex<T>>` | `Arc`, `Mutex` from `core::sync` |
| `impl From<A> for B` | A named conversion: `B::from_a(a)` |
| `let S { mut a, .. } = s;` | `let S { a, .. } = s; let mut a = a;` |
| `let [a, b] = pair;` | `let a = pair[0]; let b = pair[1];` |
| Tuples of more than 8 | A struct |
| `x as u8` that wraps | The same: integer arithmetic wraps; `checked_*` says when it would not fit |
| `cfg!(debug_assertions)` | `debug_assertions()` |
| `println!`, `format!` | `println`, `format` (no `!`; the same `{}` placeholders) |
| `?`, `Option`, `Result`, `match`, `if let`, `let else` | The same |

Closures capture by move: a closure that uses `game` takes it, so borrow what it needs into
locals first, or pass the data as an argument. There are no macros; a `macro_rules!` that
saves typing becomes a function, and one that generates items becomes the items written
out.

Traits are there, generic functions and `dyn` too, but a few Rust patterns are not
(see [current limits](language/formatting-and-limits.md#current-limits)): an impl for
every type at once, constants in traits, `impl Trait` in signatures. Bevy-flavoured code
uses these mostly for its own plumbing, which the port drops anyway.

## Math

`core::math3d` has glam's types and method names, so most math ports by changing the
imports: `normalize_or_zero`, `length_squared`, `lerp`, `slerp`, `from_rotation_arc`,
`transform_point3`, `look_to_rh`, `Vec3::ZERO`, `Vec3::Y`. As in glam, `Vec3` is three plain
`f32`s and `Vec3A`, `Vec4`, `Quat`, `Mat4`, `Mat3A` and `Affine3A` sit on 128-bit SIMD lanes
(`core::simd`); use the `A` types in the hot loops, as the Rust code did.

`Transform` is Bevy's: translation, rotation, scale, with `forward()` down -Z,
`looking_at`, `mul_transform` and `transform_point`. raylib and Box3D have their own
vector types; `vendor/raylib` and `vendor/box3d` convert with `from_math3d` and
`to_math3d`, which cost nothing, since `Vec3` has the same layout as both.

## Physics

Avian's components become calls on a `box3d::Body`:

| Avian | Box3D |
|---|---|
| `RigidBody::Dynamic`, `Static`, `Kinematic` | `BodyDef::dynamic(position)`, `BodyDef::fixed(position)`, `body_type: KINEMATIC_BODY` |
| `Collider::cuboid`, `round_cuboid`, `sphere`, `capsule` | `ShapeDef` with `Body::add_box`, `add_sphere`, `add_capsule`, `add_hull` |
| `Collider::trimesh`, `heightfield` | `Mesh::from_buffers`, `HeightField::from_grid`, `add_mesh`, `add_height_field` |
| `LinearVelocity`, `AngularVelocity` | `linear_velocity()`, `set_linear_velocity()` and the angular pair |
| `Forces::apply_force`, `apply_torque`, impulses | `apply_force`, `apply_force_to_center`, `apply_torque`, `apply_linear_impulse` |
| `LinearDamping`, `AngularDamping`, `GravityScale` | `set_linear_damping`, `set_angular_damping`, `set_gravity_scale` |
| `ComputedMass` | `mass()`, `mass_data()` |
| `SpatialQuery::cast_ray`, `cast_shape` | `World::cast_ray_closest`, `cast_ray`, `cast_shape`, `overlap_shape` |
| `CollisionStart`, `CollidingEntities` | `World::contact_events()`, `Body::contacts()` |
| `Sensor` | `ShapeDef::enable_sensor_events` and `World::sensor_events()` |
| `CollisionLayers` | `ShapeDef::filter` (`category_bits`, `mask_bits`) and a `QueryFilter` for queries |
| Body state for respawns | `Body::capture_state`, `apply_state` |

Box3D steps when the game says so, `world.step(dt, substeps)`, inside the fixed tick.
Its friction, restitution and solver differ from Avian's, so tuning numbers carry over as a
starting point, not exactly; compare the headless traces and adjust. A height field's
heights are in rows along X, one row per Z (`iz * count_x + ix`).

## Rendering

engine3d draws a scene in three passes the game calls itself: shadows, the scene into the
post-processing target, and the post-processing onto the screen, once for each player's
viewport. A Bevy `StandardMaterial` maps onto `PbrMaterial` field by field. A custom
material becomes a surface function, GLSL that changes the surface before it is lit:

```glsl
// triplanar snow: the colour from three projections, blended by the normal
uniform sampler2D snowTexture;
void surface(inout Surface s) {
    vec3 w = abs(s.normal);
    w /= w.x + w.y + w.z;
    s.albedo = texture(snowTexture, s.position.zy * 0.2).rgb * w.x
        + texture(snowTexture, s.position.xz * 0.2).rgb * w.y
        + texture(snowTexture, s.position.xy * 0.2).rgb * w.z;
}
```

WESL ports to this mostly by changing types (`vec3<f32>` to `vec3`, `textureSample` to
`texture`) and moving bindings to uniforms; shared WESL modules become `ShaderLibrary`
snippets taken in with `#include "name"`. Vertex movement (wind, scrolling treads) goes in
`add_surface_with_vertex`. Shaders are GLSL 3.30 on the desktop and GLSL ES 3.00 in the
browser, so keep to what both have.

What engine3d does not have, and a port either drops or builds on top: screen-space
ambient occlusion and reflections, temporal anti-aliasing, volumetric light, shadows from
point lights, and meshes with more than 64 bones on the GPU.

## Assets

RON files read unchanged into the same structs marked `#[reflect]`:

```ebe
#[reflect]
pub struct Tricks {
    pub tricks: Vec<Trick>,
}

let text = core::fs::read_to_string("assets/tricks/example.ron")?;
let tricks: Tricks = core::ron::from_str(text.as_str())?;
```

`#[default]` gives missing fields their default, as `#[serde(default)]` did, and fields the
struct does not have are skipped. Enums, `Option`, maps and nested structs come across as
serde wrote them.

Shipped assets in one zip archive stay that way: open it with `core::zip::Archive` and give
raylib a file source, after which `load_texture`, `load_model`, `load_sound` and
`load_shader` read from the archive, glTF buffers included:

```ebe
use core::sync::Mutex;
use core::zip::Archive;
use raylib;

static PAK: Mutex<Option<Archive>> = Mutex::new(None);

fn from_pak(path: str) -> Option<Vec<u8>> {
    match PAK.lock().as_ref() {
        Some(pak) => pak.read_file(path).ok(),
        None => None,
    }
}

*PAK.lock() = Some(Archive::open("assets.pak")?);
raylib::set_file_source(from_pak);
```

A pak that `bevy_archive_reader` wrote with `obfuscate` on has every byte XOR-ed with `0x55`:
`core::zip::xor(bytes.as_mut_slice(), 0x55)` gives the archive back before `Archive::new`, and
ebegine's `Source::add_pak_xor(path, 0x55)` does both. `core::zip::Writer` writes paks
(entries stored or deflated), for a port of the tool that builds them.

Loading in the background is a `core::thread::Pool` job that reads and decodes, handing the
bytes back for the main thread to upload: raylib's GPU calls belong to the thread that
opened the window.

## Input, interface and sound

`gamekit::ActionMap` names actions (steer, throttle, brake, crouch, pause) and binds each
to keys, mouse buttons and gamepad buttons and axes, with dead zones. `PlayerInput` reads a
player's actions from their devices each frame, `LocalPlayers` lets up to four join with a
device each, and the map saves and loads as RON, so rebinding screens keep working.

Menus and the HUD are immediate mode: each frame draws what is on the screen and handles
what was pressed. `Focus` moves through a column or a grid with keys and gamepads, `Row`,
`Grid` and `anchored` lay things out, `wrap_text` breaks lines, and `Shapes` draws the
rounded and slanted panels, rings and arcs that `bevy_smud` drew. A retained `bevy_ui` tree
becomes a function per screen.

`gamekit::Mixer` plays sounds on buses (effects, music, announcer, voices) with a pool of
voices for each sound, positions them around a listener, changes a looping engine's pitch
and volume as it runs, and crossfades music.

## Features, tools and profiling

Cargo features move to `ebe.toml`:

```toml
[features]
default = []
dev = []
editor = ["dev"]
```

and code is switched with `#[cfg(feature = "editor")]` on items, `use` lines, impl items,
fields and variants, built with `ebe build --features editor`. `#[cfg]` cannot go on a
statement; put the code in a function and switch the function.

Editor and debug panels go to imgui, and `imgui::inspect` shows and edits any `#[reflect]`
value, in place of `bevy-inspector-egui`. `vendor/tracy` keeps a Tracy workflow: zones are
values that end when they are dropped, frames are marked once a frame.

`ebe watch --hot` reloads code changes into the running game, keeping its state; it suits
tuning handling and shaders the way Bevy's asset hot reloading did for data.

## Checking the port

- Port each layer's Rust tests with it, as `_test.ebe` files; `ebe test` runs them.
- Compare the headless simulation with the Rust game's for the same inputs: positions and
  speeds per tick, within a tolerance, since the physics engine differs.
- Build release with the LLVM backend (`ebe build --release --backend llvm`) to judge
  speed: it inlines across files and runs math-heavy code close to Rust (see
  [Benchmarks](benchmarks.md#running-speed)); the default Cranelift backend builds faster
  and runs slower.
- Build for the browser with `ebe build --target wasm32-emscripten` early if the game ships
  there; engine3d's shaders and instancing work on WebGL 2.

## On SDL3 and OpenGL

A port can leave raylib for SDL3 and OpenGL, either from the start or after it runs. The
packages keep raylib's and engine3d's shapes, so moving is mostly a change of imports:

| On raylib | On SDL3 and OpenGL |
|---|---|
| raylib's window, `begin_drawing`/`end_drawing`, `window_should_close` | [`gamekit_sdl`](../vendor/gamekit_sdl/README.md): `open_window` (an OpenGL context: 3.3 core on the desktop, ES 3.0 in the browser), `end_frame`, `window_should_close` |
| `raylib::is_key_down`, `KEY_*`, the mouse | `gamekit_sdl::is_key_down` and the rest, with raylib's key and button numbers mapped from SDL scancodes, so saved bindings still load |
| raylib gamepads and `set_gamepad_vibration` | `gamekit_sdl::Pads` / `poll_pads` / `rumble_pad`: SDL's gamepads by their real ids, with names and USB ids, buttons and axes numbered as raylib numbers them |
| `raylib::frame_time`, `time` | `gamekit_sdl::frame_tick`, `now` |
| `gamekit::ActionMap`, `PlayerInput`, `Mixer`, `Ui` | the same in `gamekit_sdl` (the mixer on SDL_mixer, loading from bytes) |
| `engine3d` | [`engine3d_sdl`](../vendor/engine3d_sdl/README.md), the same API on [`gl`](../vendor/gl/README.md), plus image-based lighting, sRGB textures, TonyMcMapface, MSAA and a depth texture |
| raylib `Color`, `Rectangle`, `Image`, `Texture` | [`gfx_core`](../vendor/gfx_core/README.md)'s `Color`, `Rect`, `Image`; `gl::Texture` |
| raylib's glTF loader | [`gltf`](../vendor/gltf/README.md) (from bytes, full materials) and `engine3d_sdl::Model::from_glb` |
| raylib 2D, text, `begin_shader_mode`, rlgl's 3D lines | [`canvas`](../vendor/canvas/README.md), raylib's names and text layout on GL |
| `box3d_raylib` | [`box3d_canvas`](../vendor/box3d_canvas/README.md) |
| `imgui_raylib` | [`imgui_sdl3_gl`](../vendor/imgui_sdl3_gl/README.md) |
| `raylib::set_file_source` | none needed: every loader takes bytes, so read them from the pak yourself |

The frame:

```ebe
gamekit_sdl::open_window("Sled", 1280, 720, gamekit_sdl::WindowOptions::default())?;
engine3d_sdl::set_flush(Some(canvas::flush)); // the 3D renderer flushes canvas's batch first
while !gamekit_sdl::window_should_close() {
    let (w, h) = (gamekit_sdl::render_width(), gamekit_sdl::render_height());
    engine3d_sdl::set_screen(w, h);
    canvas::set_screen(w, h, gamekit_sdl::screen_width() as f32, gamekit_sdl::screen_height() as f32);
    game.time.update(gamekit_sdl::frame_tick());
    // .. states, fixed ticks, the 3D frame, then the HUD with canvas ..
    canvas::flush();
    gamekit_sdl::end_frame();
}
```

[`vendor/gamekit_sdl/examples/physics`](../vendor/gamekit_sdl/examples/physics/main.ebe) is this frame in a small program:
Box3D bodies lit by `engine3d_sdl`, `box3d_canvas`'s debug drawing inside its camera and an
ImGui window from `imgui_sdl3_gl` on top.

- **Seam first, then swap.** SDL can take over pads, rumble, audio and time while raylib
  still owns the window, and `engine3d_sdl` can draw in raylib's context into its own
  targets, so each piece moves with the game running and its golden screenshots compared.
  The window and the keyboard move last, with raylib's removal.
- **Two batches in one context** (raylib's or canvas's 2D and the 3D renderer) need a flush
  hook each way, or one draws over the other out of order.
- **Colour:** textures that hold colour load as `Srgba8` and data as `Rgba8`; drop every
  `pow(2.2)` in the shaders. canvas still blends sRGB bytes as raylib did, so the UI looks
  the same.
- **The window:** without `high_dpi` the framebuffer is the window's logical size, as
  raylib's was; set `SDL_HINT_VIDEO_MAC_FULLSCREEN_SPACES` to 0 for raylib's fullscreen on
  macOS.
- **The browser:** link with `-sASYNCIFY` (SDL's GL swap yields to the browser), make the
  canvas fill the page (`WINDOW_FILL_DOCUMENT`), and leave the swap interval alone there.
  Real key presses can arrive down and up within one frame; `gamekit_sdl` holds such a tap
  for that frame so it is not lost.
