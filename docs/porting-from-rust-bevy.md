# Porting a game from Rust and Bevy

This guide is for developers who port a game written in Rust with Bevy to Ebe. It maps
Bevy crates and Rust idioms to Ebe packages and language features, and suggests an order
for the work.

## Choosing a renderer stack

Ebe offers three stacks for a game. Each stack has a window and input layer, a 3D renderer,
and a package of 2D game parts such as a game UI, tweens, sound and input actions.

| Stack | Packages | Choose it when |
|---|---|---|
| raylib | [`raylib`](../vendor/raylib/README.md), [`engine3d`](../vendor/engine3d/README.md), [`gamekit`](../vendor/gamekit/README.md) | You want to follow this guide directly. Its examples and the repository's examples use this stack, on the desktop and in the browser on WebGL 2. |
| SDL3 and OpenGL | [`gamekit_sdl`](../vendor/gamekit_sdl/README.md), [`engine3d_sdl`](../vendor/engine3d_sdl/README.md), [`canvas`](../vendor/canvas/README.md) | You want the engine3d API on OpenGL 3.3 and WebGL 2 without raylib. `engine3d_sdl` adds image-based lighting, sRGB textures, Tony McMapface tone mapping and MSAA. See [On SDL3 and OpenGL](#on-sdl3-and-opengl). |
| ebegine | [`ebegine`](../vendor/ebegine/README.md) | The game should run on iOS or Android phones or in a browser through WebGPU, or it needs effects that engine3d lacks, such as temporal anti-aliasing, point light shadows and volumetric fog. See [Moving a game to ebegine](ebegine.md). |

`engine3d` is a 3D runtime on raylib for games ported from engines such as Bevy. `gamekit`
holds what a small raylib game needs beside raylib itself: tweens, timers, a game UI, quad
batches, input actions and a sound mixer. `ebegine` is a separate engine on WebGPU and SDL3,
with an API shaped like WebGPU. The rest of this guide uses the raylib stack, with
[Box3D](../vendor/box3d/README.md) for physics.

## How the game's structure changes

The game's logic keeps its shape, and the code around it changes. Bevy decides when a
system runs and passes it the data it requests. In this guide's examples, a `tick` function
calls the systems in order and passes each one the parts of the game struct it needs. For
games that rely on component queries, the optional [`world` package](../vendor/world/README.md)
provides an ECS.

## Rust crates and their Ebe replacements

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
| Skinned meshes, `AnimationPlayer` | `engine3d::Pose`, `Animator`, `Renderer::draw_model`. On ebegine, `ebegine::anim`, which needs no GPU, so a headless server can pose skeletons too |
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

Each directory under `src/` that has no `mod.ebe` file forms a package, so
`vehicle_physics/src/handling/drift.rs` can become `src/physics/handling/drift.ebe` in
`physics::handling`. If its modules need to call one another in both directions, give
`src/physics/` the package and put a `mod.ebe` in each nested directory that should join
it. For example, `src/physics/handling/mod.ebe` makes `drift.ebe` part of `physics`.
Three things differ from Rust modules.

- **All files of a package share one namespace.** Two files cannot both have a private
  `fn clamp_speed`, and a function's name clashes with a type or a local of the same name in
  another file of the package. Rename while porting. Prefixing helpers with the file's topic
  is usually enough.
- **Privacy is per package.** `pub(crate)` and `pub(super)` have no equivalent. An item that
  another package uses must be `pub`.
- **Packages cannot import each other in a cycle.** A crate graph that is already layered
  ports directly. A cycle between two modules of one crate must be broken as it would be
  between crates, by moving the shared types into a lower package.

Port from the bottom of the graph up, and finish each layer with its tests passing before
starting the next.

1. **Shared data.** Port settings, enums and game states.
2. **Pure logic.** Port curves, procedural geometry and AI. Read fixtures with `core::ron`
   and compare the results with the Rust implementation.
3. **Physics and rules.** Step Box3D at a fixed tick. Check that inputs and contacts still
   trigger the expected game events.
4. **Rendering and screens.** Bring up the world, then add particles, settings and menus.
5. **Tools.** Port editing and inspection tools last, behind a feature.

Build a headless version of the game early. Steps 1 to 3 with one map and a scripted run,
printing a trace per tick, give you output to compare with the Rust game before anything is
drawn. `vendor/engine3d/examples/sled` is built this way: `sled --simulate N` runs N ticks
of a race between bots without a window and prints the race.

## The ECS

A port has two ways to replace Bevy's ECS. For a game with a few known entity types, use
plain structs in `Vec`s, as the rest of this guide does (see
[Entities as structs](#entities-as-structs)). For a game built on component queries, use
the vendored [`world` package](../vendor/world/README.md).

### The world package

`world` provides generational entities, components, resources, change filters,
relationships, observers, schedules, and parallel query systems. Build ECS-heavy release
builds with `--backend llvm`. Query loops run several times faster with it than with the
default Cranelift backend.

A Bevy movement query over `(&mut Position, &Velocity)` becomes a `Query` with explicit
access terms, `Write<Position>` and `Read<Velocity>`. The callback receives the world, the
entity and the entity's row of components. A write through `Mut<Position>` marks the
component as changed.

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

To queue structural changes, call `world.defer_insert` or `world.defer_despawn` on the
world that the callback receives. A schedule applies them after the system returns.

| Bevy | `world` |
|---|---|
| `commands.spawn((A, B))` | `world.spawn_with((a, b))`. Inside a query, `w.spawn()` then `w.defer_insert` |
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
| Ambiguity detection | Systems that declare `reads::<T>()` and `writes::<T>()`, then `schedule.ambiguities()` |

### Entities as structs

Without an ECS, each kind of entity is a struct, and the game holds its entities in `Vec`s.

| Bevy | Ebe |
|---|---|
| A kind of entity (a sled, a checkpoint) | A struct holding what its components held, in a `Vec` |
| `Entity` | An index into that `Vec`, or a small `#[copy]` handle struct around one |
| `Res<T>`, `ResMut<T>` | A field of the `Game` struct |
| `Query<(&A, &mut B), With<C>>` | A loop over the `Vec`. `With<C>` becomes a field or a separate `Vec` |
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

A function that needs mutable access to two parts of `Game` takes them as two arguments
instead of `&mut Game`, in the same way that `advance` takes only the slice it works on. A
function that needs one sled and the world can take `&mut Sled` and `&World`.

Most of the work of porting a schedule is writing down the order in which its systems run.
Do this from the Rust app before you write any Ebe. `bevy_mod_debugdump`, or a log of
system names per tick, shows the order.

## The frame

`engine3d` provides the clocks, and the game writes the loop itself:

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

`FixedStep` runs 64 ticks per second by default, as Bevy's `Time<Fixed>` does. Store each
value that is drawn from the simulation in an `Interpolated<T>`, which keeps its values from
the last two ticks. Call `push` in `tick` and `get(alpha)` in `draw`. This replaces Avian's
`TransformInterpolation`. A state's `OnEnter` and `OnExit` systems become the arms of
`enter` and `exit`, and `run_if(in_state(..))` becomes a `match` on `game.states.current()`
in `tick` and `draw`.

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
| `type Id = u32;` | The same. It declares an alias and does not create a new type |
| `HashMap`, `HashSet`, `BTreeMap` | `Map`, `Set`, `SortedMap` |
| `VecDeque`, `BinaryHeap` | `Deque`, `Heap` |
| `vec![a, b, c]` | An array `[a, b, c]` where an array works. Otherwise `Vec::new()` and `push` |
| `Rc<RefCell<T>>` | An index into a `Vec` that the owner holds. `Cell` for a copy value |
| `Arc<Mutex<T>>` | `Arc`, `Mutex` from `core::sync` |
| `impl From<A> for B` | A named conversion: `B::from_a(a)` |
| `let S { mut a, .. } = s;` | `let S { a, .. } = s; let mut a = a;` |
| `let [a, b] = pair;` | `let a = pair[0]; let b = pair[1];` |
| Tuples of more than 8 | A struct |
| `x as u8` that wraps | The same. Integer arithmetic wraps, and `checked_*` returns `None` when the result does not fit |
| `cfg!(debug_assertions)` | `debug_assertions()` |
| `println!`, `format!` | `println`, `format` (no `!`, and the same `{}` placeholders) |
| `?`, `Option`, `Result`, `match`, `if let`, `let else` | The same |

Closures capture by move. A closure that uses `game` takes ownership of it, so borrow what
the closure needs into locals first, or pass the data as an argument.

Ebe has no macros. A `macro_rules!` macro that saves typing becomes a function, and one that
generates items becomes those items written out.

Ebe has traits, generic functions and `dyn`. A few Rust patterns are not supported (see
[current limits](language/formatting-and-limits.md#current-limits)): an impl for every type
at once, constants in traits, and `impl Trait` in signatures. Bevy-style code uses these
mostly for its own plumbing, which the port drops anyway.

## Math

`core::math3d` has glam's types and method names, so most math ports by changing the
imports: `normalize_or_zero`, `length_squared`, `lerp`, `slerp`, `from_rotation_arc`,
`transform_point3`, `look_to_rh`, `Vec3::ZERO`, `Vec3::Y`. As in glam, `Vec3` is three plain
`f32` values, while `Vec3A`, `Vec4`, `Quat`, `Mat4`, `Mat3A` and `Affine3A` are stored in
128-bit SIMD lanes (`core::simd`). Use the `A` types in hot loops, as the Rust code did.

`Transform` matches Bevy's `Transform`. It holds a translation, a rotation and a scale, and
has `forward()` (along -Z), `looking_at`, `mul_transform` and `transform_point`. raylib and
Box3D have their own vector types. `vendor/raylib` and `vendor/box3d` convert to and from
them with `from_math3d` and `to_math3d`. These conversions cost nothing, because `Vec3` has
the same memory layout as both.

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

The game steps the Box3D world itself, by calling `world.step(dt, substeps)` inside the
fixed tick. Box3D's friction, restitution and solver differ from Avian's, so tuning values
from the Rust game are only a starting point. Compare the headless traces and adjust them.
A height field stores its heights in rows along X, one row per Z, so the height at column
`ix` of row `iz` is at index `iz * count_x + ix`.

## Rendering

engine3d draws a scene in three render passes, and the game calls each one: the shadow
pass, the scene pass into the post-processing target, and the post-processing pass onto the
screen. The game runs them once for each player's viewport. A Bevy `StandardMaterial` maps
onto `PbrMaterial` field by field.

A custom material becomes a surface function, which is GLSL code that changes the surface
before it is lit. This one textures snow from three projections:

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

To port WESL to GLSL, mostly change the types and functions (`vec3<f32>` to `vec3`,
`textureSample` to `texture`) and turn bindings into uniforms. Shared WESL modules become
`ShaderLibrary` snippets, included with `#include "name"`. Vertex animation (wind,
scrolling treads) goes in a surface added with `add_surface_with_vertex`. Shaders are
compiled as GLSL 3.30 on the desktop and GLSL ES 3.00 in the browser, so use only features
that both versions have.

engine3d lacks these features, so a port either drops them or builds them on top of
engine3d: screen-space ambient occlusion and reflections, temporal anti-aliasing,
volumetric light, shadows from point lights, and meshes with more than 64 bones on the
GPU.

## Assets

The game's RON files load unchanged into the same structs, marked `#[reflect]`:

```ebe
#[reflect]
pub struct Tricks {
    pub tricks: Vec<Trick>,
}

let text = core::fs::read_to_string("assets/tricks/example.ron")?;
let tricks: Tricks = core::ron::from_str(text.as_str())?;
```

`#[default]` fills a missing field with its default value, like `#[serde(default)]`. Fields
that the struct does not have are skipped. Enums, `Option`, maps and nested structs are read
in the format that serde wrote.

Assets shipped in one zip archive can stay in it. Open the archive with
`core::zip::Archive` and set it as raylib's file source. After that, `load_texture`,
`load_model`, `load_sound` and `load_shader` read from the archive, glTF buffers included:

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

A pak that `bevy_archive_reader` wrote with `obfuscate` enabled has every byte XOR-ed with
`0x55`. Call `core::zip::xor(bytes.as_mut_slice(), 0x55)` to restore the archive before
`Archive::new`. On ebegine, `Source::add_pak_xor(path, 0x55)` does both steps.
`core::zip::Writer` writes paks (with entries stored or deflated), for a port of the tool
that builds them.

To load assets in the background, run a `core::thread::Pool` job that reads and decodes a
file and returns the bytes. The main thread then uploads them, because raylib's GPU calls
must run on the thread that opened the window.

## Input, interface and sound

`gamekit::ActionMap` names actions (steer, throttle, brake, crouch, pause) and binds each
to keys, mouse buttons and gamepad buttons and axes, with dead zones. `PlayerInput` reads a
player's actions from their devices each frame. `LocalPlayers` lets up to four players
join, each with one device. The map saves and loads as RON, so rebinding screens keep
working.

Menus and the HUD use immediate mode. Each frame draws what is on the screen and handles
what was pressed. `Focus` moves the selection through a column or a grid with keys and
gamepads. `Row`, `Grid` and `anchored` lay out elements, and `wrap_text` breaks lines.
`Shapes` draws the rounded and slanted panels, rings and arcs that `bevy_smud` drew. A
retained `bevy_ui` tree becomes one function per screen.

`gamekit::Mixer` plays sounds on buses (effects, music, announcer, voices), with a pool of
voices for each sound. It positions sounds around a listener, changes the pitch and volume
of a looping engine sound while it plays, and crossfades music.

## Features, tools and profiling

Cargo features move to the `[features]` table of `ebe.toml`:

```toml
[features]
default = []
dev = []
editor = ["dev"]
```

Switch code on and off with `#[cfg(feature = "editor")]` on items, `use` lines, impl items,
fields and variants, and inside a body on statements, match arms and the fields of a struct
literal. Build with `ebe build --features editor`. `#[cfg]` cannot go on the expression that
is the value of a block. End it with `;`, or switch a function instead.

Editor and debug panels move to imgui. `imgui::inspect` shows and edits any `#[reflect]`
value, and replaces `bevy-inspector-egui`. `vendor/tracy` keeps an existing Tracy workflow.
A zone is a value that ends when it is dropped, and the game marks each frame once.

`ebe watch --hot` applies code changes to the running game and keeps its state. Use it to
tune handling and shaders, in the way that Bevy's asset hot reload is used for data.

## Checking the port

- Port each layer's Rust tests together with the layer, as `_test.ebe` files. `ebe test`
  runs them.
- Compare the headless simulation with the Rust game's for the same inputs: positions and
  speeds per tick, within a tolerance, since the physics engine differs.
- To judge speed, make a release build with the LLVM backend
  (`ebe build --release --backend llvm`). It inlines across files and runs math-heavy code
  at close to Rust's speed (see [Benchmarks](benchmarks.md#running-speed)). The default
  Cranelift backend builds faster, and its output runs slower.
- If the game ships in the browser, build with `ebe build --target wasm32-emscripten`
  early. engine3d's shaders and instancing work on WebGL 2.

## On SDL3 and OpenGL

A port can move from raylib to SDL3 and OpenGL, either from the start or after the raylib
version runs. The SDL3 packages keep the APIs of raylib and engine3d, so the move is mostly a
change of imports:

| On raylib | On SDL3 and OpenGL |
|---|---|
| raylib's window, `begin_drawing`/`end_drawing`, `window_should_close` | [`gamekit_sdl`](../vendor/gamekit_sdl/README.md): `open_window` (an OpenGL context: 3.3 core on the desktop, ES 3.0 in the browser), `end_frame`, `window_should_close` |
| `raylib::is_key_down`, `KEY_*`, the mouse | `gamekit_sdl::is_key_down` and the rest, with raylib's key and button numbers mapped from SDL scancodes, so saved bindings still load |
| raylib gamepads and `set_gamepad_vibration` | `gamekit_sdl::Pads` / `poll_pads` / `rumble_pad`: SDL's gamepads by their real ids, with names and USB ids, buttons and axes numbered as raylib numbers them |
| `raylib::frame_time`, `time` | `gamekit_sdl::frame_tick`, `now` |
| `gamekit::ActionMap`, `PlayerInput`, `Mixer`, `Ui` | the same in `gamekit_sdl` (the mixer on SDL_mixer, loading from bytes) |
| `engine3d` | [`engine3d_sdl`](../vendor/engine3d_sdl/README.md), the same API on [`gl`](../vendor/gl/README.md), plus image-based lighting, sRGB textures, Tony McMapface tone mapping, MSAA and a depth texture |
| raylib `Color`, `Rectangle`, `Image`, `Texture` | [`gfx_core`](../vendor/gfx_core/README.md)'s `Color`, `Rect`, `Image`; `gl::Texture` |
| raylib's glTF loader | [`gltf`](../vendor/gltf/README.md) (from bytes, full materials) and `engine3d_sdl::Model::from_glb` |
| raylib 2D, text, `begin_shader_mode`, rlgl's 3D lines | [`canvas`](../vendor/canvas/README.md), raylib's names and text layout on GL |
| `box3d_raylib` | [`box3d_canvas`](../vendor/box3d_canvas/README.md) |
| `imgui_raylib` | [`imgui_sdl3_gl`](../vendor/imgui_sdl3_gl/README.md) |
| `raylib::set_file_source` | Not needed. Every loader takes bytes, so read them from the pak yourself |

A frame on SDL3 looks like this:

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

[`vendor/gamekit_sdl/examples/physics`](../vendor/gamekit_sdl/examples/physics/main.ebe) uses
this frame in a small program. It draws Box3D bodies lit by `engine3d_sdl`, debug drawing
from `box3d_canvas` inside the program's camera, and an ImGui window from `imgui_sdl3_gl` on
top.

### Moving piece by piece

Move one piece at a time, and keep the game running. SDL can take over gamepads, rumble,
audio and time while raylib still owns the window. `engine3d_sdl` can draw inside raylib's
OpenGL context, into its own render targets. So each piece can move while the game runs,
and you can compare the game's golden screenshots after each step. The window and the
keyboard move last, when raylib is removed.

### Pitfalls when moving to SDL3

- Two batches in one OpenGL context (the 2D batch of raylib or canvas, and the 3D renderer)
  need a flush hook in each direction. Otherwise one draws over the other out of order.
- Textures that hold colors load as `Srgba8`, and textures that hold data load as `Rgba8`.
  Remove every `pow(2.2)` from the shaders. canvas still blends sRGB bytes like raylib, so
  the UI looks the same.
- Without `high_dpi`, the framebuffer has the window's logical size, as in raylib. Set
  `SDL_HINT_VIDEO_MAC_FULLSCREEN_SPACES` to 0 to get raylib's fullscreen behavior on macOS.
- In the browser, link with `-sASYNCIFY` (SDL's OpenGL swap yields to the browser), make the
  canvas fill the page (`WINDOW_FILL_DOCUMENT`), and leave the swap interval unchanged. A
  real key press can arrive down and up within one frame. `gamekit_sdl` holds such a tap for
  that frame so that it is not lost.
