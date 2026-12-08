# engine3d

A 3D runtime on [raylib](../raylib) for games ported from engines such as Bevy, with its
math in `core::math3d` and the 2D pieces (tweens, UI, timers) in [gamekit](../gamekit).

| Module | |
|---|---|
| `time` | `Time`: the frame's clock (`delta`, `elapsed`, real time beside them, `scale` for slow motion, `paused`, and `max_delta` so a stall does not throw the game ahead). `FixedStep`: the simulation at a fixed rate, 64 ticks a second by default; `advance(dt)` says how many ticks to run this frame (at most `max_steps`, the rest dropped) and `alpha()` how far it is to the next. |
| `interpolated` | `Interpolated<T>`: a value at the last two ticks, `push` each tick and `get(alpha)` each frame, for anything `gamekit::Lerp` blends, `core::math3d`'s `Vec3`, `Quat` and `Transform` included; `snap` for a teleport. |
| `animation` | `Pose`: where each bone of a model's skeleton is, in the model's space; `sample` and `blend_clip` play raylib clips into it (looping or held at the end), `blend` mixes poses, and the procedural layer turns bones with their children (`rotate_about` in the model's space, `rotate_local` in the parent's, `set_rotation`) and solves IK on them (`two_bone_ik` with a pole, `fabrik` along a chain). `apply` sends it to the model and works out the bone matrices. `Animator`: the clips of a model, one playing with a speed, crossfading to the next. |
| `camera` | `Camera`: a `core::math3d::Transform` (looking down -Z, +Y up) and a `Projection`, perspective or orthographic, with its own near and far planes. `begin(viewport)` and `end()` draw the scene as it sees it into a `Viewport` of the window; `view`, `projection_matrix`, `view_projection`, `frustum` for culling, `ray_through` a pixel for picking, `world_to_screen`, and `to_raylib` for raylib's own drawing. `Viewport::split` lays out split screen for up to four players as snow does (all, side by side, quarters), `inset` leaves a border, and `begin_2d` draws a player's HUD inside their part. |
| `mesh` | `MeshBuilder`: vertices (position, normal, texture coordinates, colour) and triangles with 32-bit indices; `grid` from a height function, `cuboid`, `sphere`, `append` with a transform, `compute_normals`, `bounds`, and `split` into parts of at most 65,535 vertices. `build` gives a `GpuMesh` (parts, bounds, `draw`, `is_visible` in a frustum); `DynamicMesh` keeps room for a shape that changes each frame (`update`). |
| `shader` | `ShaderLibrary`: named GLSL snippets that sources take in with `#include "name"` (each once), composed behind the platform's `#version` line; `ShaderWatch` loads a shader from files again when they change, keeping the last one that compiled. |
| `ik` | `two_bone_ik`: the two turns that bring a limb's end to a target, bending toward a pole; `fabrik`: a chain's joints moved so its end reaches a target, the lengths kept. Plain `core::math3d`, for skeletons or anything else. |
| `instanced` | `InstancedBatch`: the transforms of many copies of one mesh, with a box for each; `Renderer::draw_instanced` draws the copies in view whose middle is within a distance range (one range a level of detail) in one call for each part of the mesh, lit and with the surface's vertex movement, and `draw_shadow_instanced` draws them into the shadows. |
| `light` | `Renderer`: a `Sun` with cascaded shadow maps (`Shadows`: 1 to 4 cascades in one depth atlas, stable as the camera moves, soft edges), up to 16 `PointLight`s, a `Sky` of three colours that is drawn behind everything and lights the scene from above and below (or a skybox cube map, also reflected), `Fog` by distance and low by height with a glow towards the sun, and a `Tonemap` (AgX, filmic, or clamped). `PbrMaterial`: glTF's metallic-roughness material with colour, metallic-roughness, normal (three-channel or BC5-style two-channel), occlusion and emissive maps, alpha cut-off, unlit and double-sided. `add_surface` adds a game's own GLSL `surface(inout Surface s)` shading that runs before the light, `add_surface_with_vertex` one that also moves vertices (wind), with uniforms and textures of its own. |
| `model` | `PbrMaterial::from_model`: the materials of a loaded glTF, OBJ or IQM model; `Renderer::draw_model` draws its meshes lit, skinned on the GPU by its bone matrices (up to 64 bones; `Pose::apply` skins larger skeletons on the CPU), and `draw_shadow_model` into the shadows. |
| `particles` | `Emitter`: particles started at a rate while it emits and in bursts, from a point, ball, box or disc (`EmitShape`), in a cone, with gravity, drag, spin, and size and colour over their life (`ParticleSettings`), simulated on the CPU. `Snowfall`: flakes falling with wind and sway in a box that follows the camera, faded at its walls (32,000 at well over 60 frames a second). `Renderer::draw_particles` and `draw_snowfall` draw them as camera-facing quads in one instanced call, with a `ParticleMaterial`: a texture or soft dots, alpha-blended or additive, lit by the sky and sun or glowing, in the fog and the tone map. |
| `post` | `PostProcess`: the scene drawn into a half-float texture (bytes where the GPU cannot), then `Bloom` (Jimenez's 13-tap downsample and tent upsample over up to 8 levels, mixed in to keep the picture's energy as Bevy does, or added past a threshold), the renderer's exposure and tone map, a `Grading` (temperature, tint, saturation, contrast, lift, gamma, gain), vignette, chromatic aberration, dithering, and FXAA, as `PostSettings` say. `Quality` (Low, Medium, High) picks presets for it and for `Shadows`. |
| `states` | `States<S>`: the current state of a game, an enum of its own, where Bevy has `States`; `set` asks for a change and `transition` hands out each change once, as a `Transition` with the state to leave and the one to enter. |

```toml
[dependencies]
engine3d = { path = "../../vendor/engine3d" }
```

A frame:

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

[`examples/sled`](examples/sled/main.ebe) puts it all together with Box3D: a height-field mountain with a road of Bézier curves cut in, sleds on raycast springs at a fixed 64 ticks a second drawn between ticks, cascaded shadows, instanced trees with two levels of detail, snowfall, spray, post-processing, split screen for up to four, and `--simulate` to race the bots without a window.
