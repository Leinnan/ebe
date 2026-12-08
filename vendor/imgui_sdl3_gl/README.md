# imgui_sdl3_gl

A [Dear ImGui](../imgui) backend for a game drawn with OpenGL in an SDL window: ImGui's own
`imgui_impl_sdl3` reads SDL's events and `imgui_impl_opengl3` draws its windows with OpenGL 3.3
(ES 3.0 / WebGL 2 in the browser) over whatever the game drew, in the same context. It takes
the place of [`imgui_raylib`](../imgui_raylib) for programs off raylib.

```ebe
// the window and its GL context are open (gamekit_sdl::open_window, say)
imgui_sdl3_gl::setup(gamekit_sdl::sdl_window().unwrap(), gamekit_sdl::gl_context().unwrap(), true)?;
gamekit_sdl::set_event_hook(Some(on_event)); // fn on_event(e: *sdl3::sys::SDL_Event) { imgui_sdl3_gl::process_event(e); }
while !gamekit_sdl::window_should_close() {
    // .. draw the game ..
    imgui_sdl3_gl::begin();
    if imgui::begin("Hello") {
        imgui::text("hi");
    }
    imgui::end();
    imgui_sdl3_gl::end();
    gamekit_sdl::end_frame();
}
imgui_sdl3_gl::shutdown();
```

`setup` applies the dark (or light) style and loads ImGui's default font at the window's pixel
density. A program drawing with [`canvas`](../canvas) calls `canvas::flush()` before
`imgui_sdl3_gl::end()`, so its batch lands under ImGui's windows.

```toml
[dependencies]
imgui = { path = "../../vendor/imgui" }
imgui_sdl3_gl = { path = "../../vendor/imgui_sdl3_gl" }
```
