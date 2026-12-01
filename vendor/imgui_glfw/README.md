# Dear ImGui in a window of its own

[Dear ImGui](../imgui) with GLFW for the window and the input and ImGui's own OpenGL 3 backend
for drawing. `App` opens the window, makes ImGui's context and runs each frame:

```toml
[dependencies]
imgui = { path = "../../vendor/imgui" }
imgui_glfw = { path = "../../vendor/imgui_glfw" }
```

```rust
use imgui;
use imgui_glfw::App;

fn main() {
    let app = App::new("Tool", 1280, 800).unwrap();
    while app.begin_frame() {                   // false once the window is closed
        imgui::show_demo_window();
        app.end_frame(imgui::vec4(0.1, 0.1, 0.1, 1.0));
    }
}                                               // dropping `app` closes everything
```

* `App::new(title, width, height)` opens a window of that many points, scaled up on screens
  that the system scales, with OpenGL 3.2 core on macOS and 3.0 elsewhere, and vsync. It makes
  ImGui's context with the dark style, keyboard navigation on, and sizes scaled to the screen.
* `begin_frame()` reads the input and starts an ImGui frame. It returns false when the window
  is to close; while the window is minimised it waits. `end_frame(clear)` clears the window to
  `clear`, draws the frame and shows it.
* `close()` makes the next `begin_frame` return false. `set_title`, `framebuffer_size` and
  `window()` (the `GLFWwindow *`) are there for the rest.

[`examples/explorer`](../../examples/explorer) is a complete program.

A program uses this package or `vendor/raylib`, not both: raylib carries its own GLFW, and the
two would clash when the program is linked.

## On Linux

GLFW is built for X11 (Wayland desktops run it through XWayland). It opens the X libraries
while the program runs, but building needs their headers and OpenGL's: `libx11-dev
libxrandr-dev libxinerama-dev libxcursor-dev libxi-dev libgl-dev` on Debian and Ubuntu,
`libX11-devel libXrandr-devel libXinerama-devel libXcursor-devel libXi-devel mesa-libGL-devel`
on Fedora, and a C++ compiler (`g++`).

## The vendored libraries

* `native/glfw`: glfw/glfw at tag `3.5.1` (commit `d9d6f0f1f967807ffade6598ea9a631ebaf37a56`),
  under the zlib licence in `native/glfw/LICENSE.md`: `include/` and the sources of `src/` for
  Cocoa, X11 and Win32, unmodified. The Wayland sources, which need `wayland-scanner`, are left
  out. `ebe.toml` lists what GLFW's `src/CMakeLists.txt` builds on each system.
* `native/dcimgui`: `dcimgui_impl_glfw` and `dcimgui_impl_opengl3` from the dear_bindings
  release `DearBindings_v0.29_ImGui_v1.93.1` (MIT), the C API of the two backends. The
  backends themselves are compiled from `vendor/imgui/native/imgui/backends`.
