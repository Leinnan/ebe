# gamekit_sdl

What a game on SDL3 needs beside its renderer, in plain Ebe on top of [`sdl3`](../sdl3),
`sdl3_mixer` and [`canvas`](../canvas), with no native code of its own. It is what
[`gamekit`](../gamekit) and raylib's window and input were for a raylib game, with the same
shapes, so a game moves over by changing its imports.

| | |
|---|---|
| Window (`window`) | `open_window(title, w, h, WindowOptions)` opens one window with an OpenGL context (3.3 core, ES 3.0 in the browser), MSAA if asked (falling back to none) and vsync. The loop is raylib's: `while !window_should_close() { ..; end_frame(); }`, where `end_frame` swaps, paces to `set_target_fps` and reads the events. `screen_width`/`render_width`, `window_scale_dpi`, `set_window_size`, `toggle_fullscreen`, `toggle_borderless_windowed`, `set_vsync`, the clipboard, and `set_event_hook` to hand each SDL event to ImGui. |
| Keyboard and mouse (`input`, `keys`) | `is_key_down`, `is_key_pressed`, `is_key_pressed_repeat`, `is_key_released`, `char_pressed`, `mouse_position`, `mouse_delta`, `mouse_wheel_move`, `is_mouse_button_*`, `is_window_focused`, with raylib's numbers (`KEY_W`, `MOUSE_BUTTON_LEFT`) mapped from SDL scancodes, so saved bindings keep their meaning. A key pressed and let go within one frame still counts as down for that frame; losing focus lets go of everything. |
| Actions (`actions`) | `ActionMap` and `PlayerInput` bind named actions (buttons and axes) to keys, mouse buttons, pad buttons and axes, with `dead_zone` and `radial_dead_zone`. |
| Gamepads (`pads`) | `Pads` opens every gamepad SDL knows and reads each frame as a `PadSnapshot` (buttons and axes numbered as raylib numbers them, `PAD_BUTTON_RIGHT_FACE_DOWN`, `PAD_AXIS_LEFT_X`), with names and USB ids, and rumbles a pad by its SDL id. `poll_pads`, `rumble_pad` and `close_pads` share one `Pads` per thread. |
| Time (`clock`) | `now()` in seconds; `FrameClock`, and `frame_tick`, `frame_dt`, `frame_fps` on the thread's own. |
| Text (`text_ui`) | `Ui` draws text in `Family`s of fonts of several sizes through canvas; `wrap_text`; `Ease` curves. |
| Sound (`mixer`, `audio`) | `Mixer` plays sounds on `Bus`es through pools of voices, places them around a `Listener` with a `Falloff`, loops and modulates them by `VoiceId`, pauses and resumes, and crossfades `Music`. Sounds load from bytes (`load_bytes`), so they can come from an archive; `wav_bytes` makes sounds in code. |

```ebe
use canvas;
use gamekit_sdl;

fn main() {
    gamekit_sdl::open_window("Hello", 1280, 720, gamekit_sdl::WindowOptions::default()).unwrap();
    gamekit_sdl::set_target_fps(60);
    while !gamekit_sdl::window_should_close() {
        let dt = gamekit_sdl::frame_tick();
        if gamekit_sdl::is_key_pressed(gamekit_sdl::KEY_ESCAPE) {
            gamekit_sdl::request_close();
        }
        // .. update with dt, draw with engine3d_sdl and canvas ..
        canvas::flush();
        gamekit_sdl::end_frame();
    }
    gamekit_sdl::close_window();
}
```

In the browser the build links SDL3's Emscripten port with `-sASYNCIFY`: the swap yields to
the browser each frame, so the same loop runs there.

```toml
[dependencies]
gamekit_sdl = { path = "../../vendor/gamekit_sdl" }
```
