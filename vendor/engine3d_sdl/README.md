# engine3d_sdl

[engine3d](../engine3d)'s 3D runtime on OpenGL 3.3 and WebGL 2 ([`gl`](../gl)) instead of
raylib, with the same public API, so a game moves over mostly by changing imports. Its math is
`core::math3d`, its colours and images [`gfx_core`](../gfx_core)'s, its models glTF files read
by [`gltf`](../gltf). It draws in whatever GL context is current: the window of
[`gamekit_sdl`](../gamekit_sdl), or another program's while a game moves off it (`set_flush`
keeps a 2D batch such as [`canvas`](../canvas) in order with it; `set_screen` gives the
framebuffer size each frame).

| Module | |
|---|---|
| `time`, `interpolated`, `states` | `Time` (scale, pause, `max_delta`), `FixedStep` (64 ticks a second by default, `alpha()` to the next), `Interpolated<T>` for anything `gfx_core::Lerp` blends, `States<S>` handing out each `Transition` once. As in engine3d. |
| `camera` | `Camera`: a `Transform` (looking down -Z) and a `Projection`; `begin(viewport)`/`end()`, `view`, `projection_matrix`, `view_projection`, `frustum`, `ray_through` a pixel, `world_to_screen`. `Viewport::split` lays out up to four players; `inset`, `begin_2d`. |
| `mesh` | `MeshBuilder` (grids, cuboids, spheres, `append`, `compute_normals`, `split` at 65,535 vertices), `build` into a `GpuMesh` with 32-bit indices; `DynamicMesh` for shapes that change each frame. `Material` draws with a program of the game's own, unlit. |
| `light` | `Renderer`: a `Sun` with cascaded shadow maps (`Shadows`, compared in hardware with `sampler2DShadow` and 2×2 PCF taps), up to 16 `PointLight`s, a `Sky` (three colours or a skybox cube), `Fog` by distance and height, and a `Tonemap` (TonyMcMapface, AgX, filmic, clamped). `PbrMaterial`: glTF's metallic-roughness material (colour, metallic-roughness, normal, occlusion and emissive maps; factors, normal scale, alpha cut-off, double-sided, unlit). `add_surface` / `add_surface_with_vertex` add a game's GLSL `surface(inout Surface s)` shading and vertex movement. |
| `ibl`, `luts`, `cubemap` | Image-based lighting: `Ibl::from_snowcubes` (a diffuse cube as 9 SH coefficients, a prefiltered specular cube as RGBA16F with mips), split-sum with a GGX BRDF table made at start-up (`brdf_lut`), multiscatter compensation and specular occlusion from AO; set `Renderer::ibl`. `lut_atlas` packs the BRDF table and TonyMcMapface's slices into one texture for shaders that draw straight to the window. `load_cubemap` reads a six-face image. |
| `post` | `PostProcess`: the scene in a half-float target with a depth *texture* (`scene_depth`), MSAA when `PostSettings::msaa` asks (resolved before the rest), then `Bloom` (Bevy's), exposure and the tone map (TonyMcMapface's 48³ table as an RGB9E5 3D texture, `load_tonemap_lut`; AgX without it), `Grading`, vignette, chromatic aberration, FXAA. `Quality` presets for it and `Shadows`. |
| `instanced` | `InstancedBatch` and `Renderer::draw_instanced`: many copies of one mesh in one call, by distance range (levels of detail), lit, with the surface's shading; `draw_shadow_instanced`. |
| `particles` | `Emitter`, `Snowfall`, `ParticleMaterial`; `Renderer::draw_particles` and `draw_snowfall` as instanced camera-facing quads. |
| `animation`, `ik`, `model` | `Pose`, `Animator`, `two_bone_ik`, `fabrik`. `Model::from_glb(bytes)`: a glTF file on the GPU (one mesh a primitive, as raylib's loader laid it out); `Renderer::draw_model` (GPU skinning), `draw_model_parts`, `draw_shadow_model`; `PbrMaterial::from_model`. |

Colour is linear end to end: colour textures are `Srgba8` (the GPU linearises before it
filters), data textures `Rgba8`, and the exact sRGB curve is applied after the tone map.

```toml
[dependencies]
engine3d_sdl = { path = "../../vendor/engine3d_sdl" }
```

A lit frame:

```ebe
renderer.prepare(camera, viewport.aspect());
for c in 0..renderer.shadow_cascades() {
    renderer.begin_shadow(c);
    renderer.draw_shadow(&mesh, &material, transform);
    renderer.end_shadow();
}
gl::clear(0.0, 0.0, 0.0, 1.0);
camera.begin(viewport);
renderer.draw_sky(camera);
renderer.draw(&mesh, &material, transform);
Camera::end();
```

With post-processing the scene goes into the `PostProcess` instead (see its documentation).
