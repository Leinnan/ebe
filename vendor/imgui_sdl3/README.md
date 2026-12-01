# Dear ImGui in an SDL window

[Dear ImGui](../imgui) with [SDL](../sdl3) for the window and the input and SDL's renderer for
drawing, through ImGui's own SDL3 and SDL_Renderer backends. `App` starts SDL, opens the
window, makes ImGui's context and runs each frame:

```toml
[dependencies]
imgui = { path = "../../vendor/imgui" }
imgui_sdl3 = { path = "../../vendor/imgui_sdl3" }
sdl3 = { path = "../../vendor/sdl3" }
```

```rust
use imgui;
use imgui_sdl3::App;

fn main() {
    let app = App::new("Tool", 1280, 800).unwrap();
    while app.begin_frame() {                   // false once the window is closed
        imgui::show_demo_window();
        app.end_frame(imgui::vec4(0.1, 0.1, 0.1, 1.0));
    }
}                                               // dropping `app` closes everything
```

* `App::new(title, width, height)` starts SDL's video and gamepads and opens a resizable
  window of that many points, scaled up on displays the system scales and with all the
  pixels of high-density screens, with a renderer that waits for the display. ImGui gets the
  dark style, keyboard and gamepad navigation, and sizes scaled to the display.
* `begin_frame()` reads the input, hands it to ImGui and starts an ImGui frame. It returns
  false when the window is to close; while the window is minimised it waits.
  `take_events()` gives the frame's events as `sdl3::Event`s, once: check
  `imgui::io().want_capture_mouse()` and `want_capture_keyboard()` before acting on them.
* `end_frame(clear)` clears the window, draws the frame and shows it. To draw under ImGui,
  draw with `renderer()` (in pixels) and end with `end_frame_over()`; `draw_ui()` draws ImGui
  without showing the frame, for a screenshot with `renderer().read_pixels(..)` before
  `renderer().present()`.
* `close()`, `set_title`, `window()` and `renderer()` are there for the rest.

It works in the browser too (`--target wasm32-emscripten`), where SDL's renderer draws with
WebGL. [`examples/sketch`](../../examples/sketch) is a complete program.

## The vendored files

* `vendor/imgui/native/imgui/backends/imgui_impl_sdl3` and `imgui_impl_sdlrenderer3`: ImGui
  1.93.1's backends (ocornut/imgui, tag `v1.93.1`), unmodified.
* `native/dcimgui`: `dcimgui_impl_sdl3` and `dcimgui_impl_sdlrenderer3` from the
  dear_bindings release `DearBindings_v0.29_ImGui_v1.93.1` (MIT), the C API of the two
  backends.
