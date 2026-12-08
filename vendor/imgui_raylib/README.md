# Dear ImGui on raylib

[Dear ImGui](../imgui) in a raylib window, through
[rlImGui](https://github.com/raylib-extras/rlImGui): it feeds raylib's mouse, keyboard and
gamepad to ImGui and draws ImGui's vertices with rlgl, over whatever raylib drew first. Use it
for panels over a game or a visualisation.

```toml
[dependencies]
imgui = { path = "../../vendor/imgui" }
imgui_raylib = { path = "../../vendor/imgui_raylib" }
raylib = { path = "../../vendor/raylib" }
```

```rust
use imgui;
use imgui_raylib;
use raylib;
use raylib::Color;

fn main() {
    raylib::init_window(1280, 720, "Tool");
    imgui_raylib::setup(true);                  // after the window, before the first frame
    let mut radius: f32 = 40.0;
    while !raylib::window_should_close() {
        raylib::begin_drawing();
        raylib::clear_background(Color::black());
        raylib::draw_circle(640, 360, radius, Color::gold());
        imgui_raylib::begin();
        if imgui::begin("Circle") {
            imgui::slider_f32("Radius", &mut radius, 1.0, 300.0);
        }
        imgui::end();
        imgui_raylib::end();
        raylib::end_drawing();
    }
    imgui_raylib::shutdown();
    raylib::close_window();
}
```

While ImGui has the mouse or the keyboard (`imgui::io().want_capture_mouse()`,
`want_capture_keyboard()`), the rest of the program should leave them alone: a click on a
slider is not a click on the game. [`examples/particles`](examples/particles) does this.

`setup(dark)` makes ImGui's context, with the dark or the light style. `begin_delta(seconds)`
starts a frame with a time step of your own instead of raylib's frame time.

## The vendored library

`native/rlImGui` is raylib-extras/rlImGui at commit
`5c17e70e98ae9f50ca94bdcad0e3b3536b46a203` (9 November 2026), under the zlib licence in
`native/rlImGui/LICENSE`: `rlImGui.cpp`, `rlImGui.h`, `imgui_impl_raylib.h` and
`rlImGuiColors.h`, unmodified. It is compiled against the ImGui of `vendor/imgui` and the
raylib headers of `vendor/raylib`. `NO_FONT_AWESOME` is defined: the Font Awesome icons rlImGui
would merge into the default font are not vendored.

`native/shim/fonts.cpp` sets rlImGui up with the default font named explicitly. rlImGui adds
it with `AddFontDefault()`, which picks the bitmap or the vector font by a framebuffer scale
rlImGui has not set yet; ImGui 1.93 stops a program whose pick turns out wrong on its second
frame, as it does on macOS without a Retina window. The shim loads the same font at the same
size with the scale rlImGui then sets.

The image functions of rlImGui (`rlImGuiImage`, `rlImGuiImageSize`, `rlImGuiImageRect`, ...)
are not bound yet, though `vendor/raylib`'s `Texture` is the struct they take.
