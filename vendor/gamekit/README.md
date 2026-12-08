# gamekit

What a small game on [raylib](../raylib) needs and raylib leaves to it, in Ebe:

| Module | |
|---|---|
| `ease` | `Ease`: linear, quadratic, cubic, sine, back (in and out), bounce, elastic and exponential curves; `ease.apply(t)`. |
| `tween` | `Tween<T>`: a value moving from one end to another over a time along a curve, after an optional delay (`after(seconds)`, `update(dt)`, `value`, `retarget`, `finish`); `Lerp` for `f32`, vectors, `Quaternion` (slerp), `Color` and `Rectangle`, and for `core::math3d`'s vectors, `Quat` (slerp) and `Transform`. |
| `timer` | `Timer::once(seconds)` and `Timer::every(seconds)`; `update(dt)` says how many times it fired. |
| `atlas` | `Atlas`: a texture cut into a grid of tiles, with each tile's `source` rectangle in pixels and `uv` rectangle for meshes; `Animation` steps through frames, and `Clip` plays them over time at a rate, looping or once. |
| `orbit_camera` | `OrbitCamera`: a third-person camera around a target. A key (Space) locks the cursor to turn it with the mouse, the wheel zooms between two distances, and it follows its target smoothly. |
| `quads` | `QuadBatch`: many textured quads (floors and walls of a tile map) in a few meshes, drawn with `draw_meshes`. |
| `input` | `ActionMap`: named actions (`button`, `axis`, `axis2`) bound to keys, key pairs, mouse buttons, gamepad buttons, stick halves and triggers, with dead zones; `rebind` and `capture` for a rebinding menu, `to_ron` and `merge_saved` to keep a player's bindings. `PlayerInput` reads them from one player's `Devices` (`down`, `pressed`, `released`, `value`, `vector`, `rumble`); `LocalPlayers` lets up to four join, each with the keyboard or a gamepad of their own. |
| `ui` | `Ui`: an immediate-mode UI with text in several typefaces (`add_family`, `use_family`, each at several sizes for sharp pixel fonts), panels (flat or nine-patch, with `panel_shadowed`), icons from atlases, and buttons that grow in, swell under the pointer and shrink while pressed, with a hover look and an icon; shadowed and outlined text, text revealed a letter at a time (`text_reveal`), meters and a vignette for the screen's edges. `Focus` and `menu_button` drive a column or grid of buttons (`update_grid`) with the keyboard, a d-pad or a stick, and say when B or Escape asks to go `back`; `alpha` fades a whole screen. `Column`, `Row`, `Grid`, `centered`, `anchored` (to a `Corner` of the screen) and `inset` lay them out; `wrap_text` and `text_wrapped` break text to a width. |
| `shapes` | `Shapes`: antialiased shapes from a signed-distance shader, for HUD chrome: rectangles with rounded corners (each its own), slanted panels, circles, rings and arcs with round ends, each with a `Style` of `Fill` (solid, linear or radial gradient, or none), a stroke inside the edge and a soft edge for glows. |
| `audio` | `Mixer`: sounds on buses (`Bus::Sfx`, `Music`, `Announcer`, `Voice`) under a master volume, each with a pool of voices on sound aliases that steals the oldest when full; `play_with` a `Play` of volume, pitch with a random spread, pan or a place in the world, and looping; a playing's `VoiceId` changes its volume, pitch and place while it plays, as an engine's drone. Sounds in the world fade with distance (`Falloff`) and pan around a `Listener`; music crossfades at equal power (`play_music`, `fade_out_music`). `wav_bytes` makes a WAV file of samples made in code. |
| `banner` | `Banner`: a large line with a smaller one under it on a band across the screen, which sweeps in, holds and sweeps out, one at a time from a queue, as for "Area 2". |
| `transition` | `Transition`: the screen fades to a colour or an iris closes on a point; `update` is true in the frame it is fully covered, for swapping screens, and it opens again. |
| `particles` | `Particles`: a fixed pool of billboard particles (speed, gravity, drag, sway, size and colour over life, fading with distance as into fog) filled by `burst`s and single particles, with random numbers of its own. |
| `post` | `PostFx`: the 3D scene drawn into a texture at the window's size or a fraction of it for big pixels, then over the window through a shader that grades its colours (shadows lifted towards one, highlights towards another), darkens the corners, and on demand drains the colour, parts the channels, adds grain, darkens or flashes. |
| `shake` | `Shake`: screen shake by trauma; hits `add` trauma, which wears off, and `apply` moves and rolls a `Camera3D` by its square. |
| `meter` | `Meter`: a bar for health and the like whose loss lingers as a pale ghost that drains away, drawn with `Ui::meter` in a `MeterStyle` (segments, a pulse when low). |
| `popups` | `Popups`: floating text such as damage numbers over a point of the world or the screen, which pops in, rises and fades; `project` is `world_to_screen` that leaves out points behind the camera. |
| `light` | `Lighting`: up to 16 point lights, the 4 nearest the camera with cube-map shadows, linear distance fog and AgX tone mapping, in one shader for meshes (`material`) and billboards (between `begin` and `end`; `MODE_SPRITE` lights a flat sprite from every side, `MODE_UNLIT` leaves a flame as it is). |
| | On request: `Mist` that lies low, pools in hollows in a deep colour, drifts in banks and parts around `mist_clears`; `fog_scatter`, light on surfaces glowing in the fog in front of them; `texel_snap`, light and fog in the pixel art's own squares; and `with_surface`, GLSL of the game's own that shades surfaces before the light (colour, gloss, glow, mist), with `time`, a noise texture (`set_noise`) and textures of its own (`set_texture`). `draw_without_depth_write` draws particles and halos without hiding what follows. |
| `noise` | `noise_texture`: a small square of smooth noise that tiles, four different noises in its channels, for drifting fog and shimmering surfaces; `noise_pixels` gives its bytes. |

```toml
[dependencies]
raylib = { path = "../../vendor/raylib" }
gamekit = { path = "../../vendor/gamekit" }
```

A frame with lighting:

```rust
lighting.update(camera, &lights);                 // pick the lights near the camera
let level = &meshes;                              // closures take what they use by value
lighting.render_shadows(|_depth: raylib::Shader| {
    gamekit::draw_meshes(level, depth_material);  // whatever casts shadows
});
raylib::begin_drawing();
raylib::begin_mode_3d(camera);
lighting.begin();
gamekit::draw_meshes(&meshes, material);
lighting.set_mode(gamekit::MODE_SPRITE);
raylib::draw_billboard_pro(..);
lighting.end();
raylib::end_mode_3d();
raylib::end_drawing();
```

[`examples/torches`](examples/torches) is a lit corridor with all of it, and
[`examples/hud`](examples/hud) a racing game's HUD and menu: shapes, layout, a minimap
and a grid menu driven by a gamepad, with sounds made in code through the mixer.
