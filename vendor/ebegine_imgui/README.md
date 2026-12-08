# Dear ImGui on the ebegine engine

[Dear ImGui](../imgui) drawn into a pass of a game made with [ebegine](../ebegine): an
inspector, a console, sliders for what is being tuned. On the desktop and in a browser.

```toml
[dependencies]
ebegine = { path = "../../vendor/ebegine" }
ebegine_imgui = { path = "../../vendor/ebegine_imgui" }
imgui = { path = "../../vendor/imgui" }
```

```rust
use ebegine_imgui::Imgui;
use imgui;

let mut tools = Imgui::new(&app)?;              // before the first frame
// each frame, after `app.frame()` and `input.update(&app)`:
tools.begin(&app, &frame);
tools.claim(&mut input);                        // what ImGui uses is not the game's
if imgui::begin("Tuning") {
    imgui::slider_f32("speed", &mut speed, 0.0, 10.0);
}
imgui::end();
// the last pass of the frame: one colour target, no depth
let over = [ColorAttachment::keep(frame.view())];
let mut pass = frame.encoder().render_pass(&PassDesc::new(over.as_slice()));
tools.draw(app.gpu(), &pass);
pass.end();
```

* `Imgui::new(&app)` makes ImGui's context with the dark style and sizes scaled as the
  display asks, for passes on the frame's own view; `Imgui::with(&app, format, samples)` for
  a target of the game's. Without a window (`AppDesc::headless`, or
  `Imgui::without_window(gpu, format, samples)` and `begin_sized`) the program gives ImGui
  its input itself, with `imgui::io().add_*_event`.
* `begin` hands ImGui the window's events through ImGui's own SDL3 backend and starts its
  frame; `draw` ends it and draws it; `skip` ends it without drawing.
* `wants_mouse()` and `wants_keyboard()` say what ImGui uses this frame, and `claim(&mut
  input)` tells an `ebegine::input::Input`, so that the game's actions leave it alone.
* `texture(gpu, view, filter)` makes a texture of the game known to ImGui, and
  `ebegine_imgui::image(it, size)` and `image_part` are the widgets that show it;
  `forget(it)` when it is gone.
* ImGui's colours are sRGB; for a target that takes linear light they are decoded, so what
  is opaque looks the same on every target. What is see-through is then mixed in linear
  light, a little lighter than ImGui mixes it.
* Keyboard and gamepad navigation are off, so that the keys stay the game's until a field
  is typed in. No `imgui.ini` is kept unless the program names one
  (`imgui::io().set_ini_filename(Some(path))`).
* Docked tools (`imgui::enable_docking`, `imgui::Workspaces` or a dock space over the
  window with its central node left clear): `dock_view(id)` is the room they leave, in
  pixels of the frame, for the game's camera and pass viewport. `layout()` and
  `save_layout(path)` give the windows' and dock spaces' arrangement as ini text;
  `load_layout(text)` and `load_layout_file(path)` put one back from the next `begin`
  (ImGui reads its settings only between frames).

The drawing is written in Ebe on `ebegine::gpu` (ImGui's vertices as they are, 16-bit
indices, a scissor a command, ImGui's textures made and updated as it asks since 1.92), so
it goes wherever the engine goes. The window's side is ImGui's `imgui_impl_sdl3.cpp`, the
same source [imgui_sdl3](../imgui_sdl3) builds: a program has one of the two packages, not
both.

`examples/tools` is a physics scene under a panel (`--docked`: the panel and a
list of the balls docked round it, `--layout file` to keep their arrangement); the tests are in
`tests/ebegine_extras`.
