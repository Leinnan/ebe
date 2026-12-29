# Porting a game from Rust and Bevy

This guide is for developers who port a game written in Rust with Bevy to Ebe. It maps
Bevy crates and Rust idioms to Ebe packages and language features, and suggests an order
for the work.

## Choosing the packages

This guide uses [ebegine](../vendor/ebegine/README.md), a game engine on WebGPU and SDL3 that
runs on the desktop, on iOS and Android phones and in browsers. It provides the window and
input, a 3D renderer with physically based (PBR) materials, 2D sprites and text, a game UI
and sound. Physics is [Box3D](../vendor/box3d/README.md), and an entity component system
(ECS), when the game needs one, is the [`world` package](../vendor/world/README.md).

A game that needs only simple drawing can use [`raylib`](../vendor/raylib/README.md)
instead. [Moving a game to ebegine](ebegine.md) maps the raylib API to ebegine.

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
| `Time`, `Time<Fixed>`, `FixedUpdate` | `ebegine::kit::Time`, `FixedStep` |
| `TransformInterpolation` | `ebegine::kit::Interpolated<T>` |
| `States`, `OnEnter`, `OnExit`, `in_state` | `ebegine::kit::States<S>` and a `match` |
| `glam` (`Vec3`, `Vec3A`, `Quat`, `Mat4`, `Affine3A`) | `core::math3d`, with glam's names and glam's split between plain and SIMD types |
| `Transform`, `GlobalTransform` | `core::math3d::Transform` |
| `bevy_pbr`, `bevy_core_pipeline` | `ebegine::render` (`Renderer`, `Pbr`, `Lighting` with shadows, sky and fog) and `ebegine::post` (tone map, bloom, FXAA, temporal anti-aliasing) |
| `Mesh`, `Assets<Mesh>` | `ebegine::render`: `MeshBuilder`, `Mesh`, `DynamicMesh` |
| Custom `Material`s in WGSL or WESL | A material kind: a WGSL module registered with `renderer.kind` |
| `VisibilityRange`, instanced scenery | `DrawList::draw_instances`, with the game choosing each instance's level of detail |
| `bevy_hanabi` | `ebegine::render`: `Particles`, `Emitter`, `Snowfall` |
| Skinned meshes, `AnimationPlayer` | `ebegine::anim` (`Animator`, `Pose`) and `ebegine::render::Model`. `anim` needs no GPU, so a headless server can pose skeletons too |
| `AnimationGraph` blends and masks, retargeted libraries, parts skinned by bone name | `ebegine::anim`: `Animator::add_layer` with a `BoneMask`, additive layers, `Clip::retarget`, `Clip::extract_root_motion`, `SkinBinding` with `Model::draw_bound` |
| `bevy_mod_inverse_kinematics` | `ebegine::kit`: `two_bone_ik`, `fabrik`, and `Pose::two_bone_ik` |
| Several cameras into viewports | `ebegine::render`: `Camera` and `Viewport::split` |
| `avian3d` | `box3d` (`World`, `Body`, shapes, ray and shape casts, contact events) |
| Avian's debug gizmos | `ebegine_box3d` |
| Ragdolls (`bevy_mev_ragdoll`) | `box3d_ragdoll` |
| `bevy_enhanced_input` | `ebegine::input`: `ActionMap`, `PlayerInput`, `Devices` |
| `bevy_ui`, `bevy_smud` | `ebegine::ui` (`Ui`, and the retained `Tree`) and the shapes of `ebegine::draw2d` |
| `bevy_audio`, `bevy_kira_audio` | `ebegine::audio::Mixer` |
| `bevy_tweening` | `ebegine::kit`: `Tween`, `Ease` |
| `serde` with `ron` | `#[reflect]` with `core::ron` |
| `serde_json` | `#[reflect]` with `core::json` |
| `rmp-serde` (MessagePack saves) | `#[reflect]` with `core::msgpack` |
| `if-addrs`, `sys-locale` / `bevy_device_lang`, `libc::malloc_trim` | `core::net::interfaces()`, `core::env::locale()`, `core::trim_heap()` |
| A `.pak` zip of the assets | `ebegine::assets::Source::add_pak` |
| `bevy_egui` tools and inspectors | `ebegine_imgui`, `vendor/imgui` and `imgui::inspect` |
| `tracing` spans for Tracy | `vendor/tracy` (`let _z = tracy::zone("name");`) |
| `rayon`, `AsyncComputeTaskPool` | `core::thread::par_map` and `submit` |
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
drawn. `vendor/ebegine/examples/sled` is built this way: `sled --simulate N` runs N ticks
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

The game writes the frame loop itself. `App::frame` returns one frame at a time, and
`ebegine::kit` has the clocks:

```ebe
while let Some(frame) = app.frame() {
    keys.update(&app);
    game.time.update(frame.dt);
    while let Some(t) = game.states.transition() {
        if let Some(from) = t.from {
            exit(&mut game, from);
        }
        enter(&mut game, t.to);
    }
    for _ in 0..game.step.advance(game.time.delta) {
        tick(&mut game, &keys);
    }
    draw(&mut app, &frame, &game, game.step.alpha());
    app.finish(frame);
}
```

The state enum in this loop is marked `#[copy]`.

`FixedStep::new(64.0)` runs 64 ticks per second, the default of Bevy's `Time<Fixed>`. Store
each value that is drawn from the simulation in an `Interpolated<T>`, which keeps its values
from the last two ticks. Call `push` in `tick` and `get(alpha)` in `draw`. This replaces
Avian's `TransformInterpolation`. A state's `OnEnter` and `OnExit` systems become the arms
of `enter` and `exit`, and `run_if(in_state(..))` becomes a `match` on
`game.states.current()` in `tick` and `draw`.

## Rust to Ebe, line by line

Most of the language reads like Rust. The compiler reports
[Rust syntax that Ebe does not have](language/formatting-and-limits.md#syntax-that-does-not-exist)
as one error per construct, with the Ebe form. These are the differences a port runs into most:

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
the closure needs into locals first, or pass the data as an argument. Rust's `FnOnce` is
the closure type [`once |A| -> R`](language/structs-enums-closures.md#closures-that-are-called-once).
`Fn` and `FnMut` are both `|A| -> R`.

Ebe has no macros. A `macro_rules!` macro that saves typing becomes a function, and one that
generates items becomes those items written out.

Ebe has traits, generic functions and `dyn`. A few Rust patterns are not supported (see
[current limits](language/formatting-and-limits.md#current-limits)): an impl for every type
at once, and `impl Trait` outside the result of a function. Bevy-style code uses these
mostly for its own plumbing, which the port drops anyway. `-> impl Iterator<Item = T>` needs
no change. For `-> impl Fn(A) -> R`, write the closure type, `-> |A| -> R`.

## Math

`core::math3d` has glam's types and method names, so most math ports by changing the
imports: `normalize_or_zero`, `length_squared`, `lerp`, `slerp`, `from_rotation_arc`,
`transform_point3`, `look_to_rh`, `Vec3::ZERO`, `Vec3::Y`. As in glam, `Vec3` is three plain
`f32` values, while `Vec3A`, `Vec4`, `Quat`, `Mat4`, `Mat3A` and `Affine3A` are stored in
128-bit SIMD lanes (`core::simd`). Use the `A` types in hot loops, as the Rust code did.

`Transform` matches Bevy's `Transform`. It holds a translation, a rotation and a scale, and
has `forward()` (along -Z), `looking_at`, `mul_transform` and `transform_point`. ebegine uses
these types. Box3D has its own vector types, which convert with `from_math3d` and
`to_math3d`. These conversions cost nothing, because the memory layouts are the same.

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

In ebegine the game begins each render pass and collects the meshes of a frame in a
`DrawList`. The renderer sorts, culls and draws the list,
once for the shadow maps and once for the scene, and `ebegine::post` writes the finished
image to the screen. A Bevy `StandardMaterial` maps onto `Pbr` field by field.

A custom material becomes a material kind, which is a WGSL module with a `surface` function.
The function changes the surface before it is lit. Bevy's shaders are already WGSL, so most
of a material's math ports unchanged. Rewrite the bindings and the imports.
[Porting a GLSL surface shader](ebegine.md#porting-a-glsl-surface-shader) shows a complete
module and how to register it. Vertex animation (wind, scrolling treads) goes in the
module's `displace` function.

On a GPU without compute shaders (the Baseline tier), a skinned mesh bends by its first 128
bones, and only the first 16 point lights and 8 spot lights are lit.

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

Assets shipped in one zip archive can stay in it. Add the archive to a
`ebegine::assets::Source`, which then reads files from the archive before the directory:

```ebe
use ebegine::assets::Source;

let mut files = Source::resources();
files.add_pak("assets.pak")?;
let hero = files.texture(app.gpu(), "assets/hero.png", true, true)?;
```

A pak that `bevy_archive_reader` wrote with `obfuscate` enabled has every byte XOR-ed with
`0x55`. `Source::add_pak_xor(path, 0x55)` restores the bytes and adds the archive.
`core::zip::Writer` writes paks (with entries stored or deflated), for a port of the tool
that builds them.

To load assets in the background, use an `AssetCache`. `load_texture_async` returns a handle
at once, and `poll` uploads the decoded textures on the thread that draws.

## Input, interface and sound

`ebegine::input::ActionMap` names actions (steer, throttle, brake, pause) and binds each to
keys, mouse buttons and gamepad buttons and axes, with dead zones. A `PlayerInput` reads one
player's actions from that player's `Devices` each frame. For several players on one screen,
give each `PlayerInput` its own gamepad. The map saves and loads as RON, so rebinding screens
keep working.

For menus and the HUD, `ebegine::ui` has two styles. With `Ui`, each frame draws what is on
the screen and handles what was pressed, and `Focus` moves the selection with keys and
gamepads. With `Tree`, the widgets are kept between frames and laid out with flexbox and
grid rules as `bevy_ui` lays out its tree. `ebegine::draw2d` draws the rounded panels, rings and arcs
that `bevy_smud` drew.

`ebegine::audio::Mixer` plays sounds on buses, with several voices for each sound. It
positions sounds around a listener and crossfades music.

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

Editor and debug panels move to Dear ImGui, which `ebegine_imgui` draws in an ebegine game.
`imgui::inspect` shows and edits any `#[reflect]` value, and replaces `bevy-inspector-egui`. `vendor/tracy` keeps an existing Tracy workflow.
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
  early. ebegine draws with WebGPU there, so test in each browser that the game supports.
