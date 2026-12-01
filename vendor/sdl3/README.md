# SDL 3 for Ebe

[SDL](https://libsdl.org) 3.4.20, the library for windows, input, audio and graphics that games and
media programs are built on: windows on macOS, Linux (X11 and Wayland), Windows and in the
browser, a 2D renderer on Metal, Direct3D, OpenGL, Vulkan or WebGL, keyboards, mice,
touch, pens and gamepads, audio streams, the GPU API, file dialogs, the clipboard, threads,
timers and more. It is built from the unmodified sources in `native/SDL` with the package;
there is nothing to install.

```toml
[dependencies]
sdl3 = { path = "../../vendor/sdl3" }
```

```rust
use sdl3;
use sdl3::{Color, Event, FRect, Renderer, Window};

fn main() {
    sdl3::init(sdl3::INIT_VIDEO).unwrap();
    let window = Window::new("Hello", 640, 360, sdl3::WINDOW_RESIZABLE).unwrap();
    let renderer = Renderer::new(window).unwrap();
    renderer.set_vsync(1);
    let mut x = 0.0;
    let mut running = true;
    while running {
        while let Some(event) = sdl3::poll_event() {
            match event {
                Event::Quit => running = false,
                Event::KeyDown { key, .. } => {
                    if key == sdl3::KEY_ESCAPE { running = false; }
                }
                _ => {}
            }
        }
        renderer.set_draw_color(Color::rgb(20, 30, 60));
        renderer.clear();
        renderer.set_draw_color(Color::rgb(255, 160, 0));
        renderer.fill_rect(FRect::new(x, 140.0, 80.0, 80.0));
        renderer.set_draw_color(Color::white());
        renderer.debug_text(10.0, 10.0, "Escape quits");
        renderer.present();
        x = (x + 2.0) % 640.0;
    }
    renderer.destroy();
    window.destroy();
    sdl3::quit();
}
```

## What is in it

* **All of the C API, under the C names, in `sdl3::sys`.** `src/sys/ffi.ebe` declares the
  1200-odd functions of SDL's headers (`sys::SDL_CreateWindow`, `sys::SDL_RenderGeometry`,
  `sys::SDL_CreateGPUDevice`), called in `unchecked`, and every struct, laid out as in C with
  C's field names (`event.windowID`; `type` and `mod` are `type_` and `mod_`). A struct SDL
  keeps to itself is a handle used through pointers (`*sys::SDL_Window`). A union is its bytes
  (`sys::SDL_Event { data: [u64; 16] }`), read through a pointer to the member's struct:
  `*(&event as *sys::SDL_Event as *sys::SDL_KeyboardEvent)`. Not declared: the header's inline
  functions (rewritten in Ebe where the safe layer needs them), functions taking a `va_list`
  or a C `long`, and those of other systems than the one the declarations come from (Android,
  iOS, Xbox, and a few for Windows or Linux only). The list is at the end of `ffi.ebe`.
* **The constants without `SDL_`,** in `src/enums.ebe`: `SDL_WINDOW_RESIZABLE` is
  `sdl3::WINDOW_RESIZABLE`, `SDL_EVENT_QUIT` is `sdl3::EVENT_QUIT`, `SDL_SCANCODE_W` is
  `sdl3::SCANCODE_W`, and keys are `KEY_..`: `SDLK_ESCAPE` is `sdl3::KEY_ESCAPE`. Hints and
  property names are `str` constants (`sdl3::HINT_RENDER_VSYNC`). Integers keep C's type:
  window flags are `u64`, init flags `u32`, enumerations `i32`; combine flags with `|`.
* **Safe functions in snake case** for what most programs use, without `unchecked`, with
  `str` for text and `Result<_, String>` (SDL's message) for what can fail:

  | File | What |
  |---|---|
  | `init.ebe` | `init`, `quit`, hints, `set_app_metadata`, `version`, `platform`, `log`, `ticks`, `delay`, the performance counter |
  | `window.ebe` | `Window`: size, pixel density, position, title, fullscreen, show and hide, relative mouse mode, text input |
  | `render.ebe` | `Renderer` (clear, points, lines, rectangles, `texture`, `texture_rotated`, `geometry`, `debug_text`, render targets, logical presentation, `read_pixels`, `present`) and `Texture` |
  | `surface.ebe` | `Surface`: pixels in memory, BMP files, `read_pixel`, `fill`, `blit`, `convert` |
  | `event.ebe` | `Event` (quit, window, keys, text, mouse, wheel, gamepads, dropped files, the program's own), `poll_event`, `wait_event`, `poll_raw` for the rest |
  | `input.ebe` | the keyboard and the mouse as they are now, key names, the cursor |
  | `gamepad.ebe` | `Gamepad`: buttons, axes, rumble |
  | `audio.ebe` | `AudioSpec`, `AudioStream` (`open_playback`, `put_f32`, `put_i16`, `queued`, `resume`), `load_wav` |
  | `misc.ebe` | the clipboard, message boxes, `open_url`, `base_path`, `pref_path`, displays |
  | `types.ebe` | `Point`, `FPoint`, `Rect`, `FRect`, `Color`, `FColor`, `Vertex`, laid out as SDL's |

  The GPU API, cameras, dialogs, the tray, storage, processes, HID, sensors and haptics are
  there in `sdl3::sys`.

## Handles

`Window`, `Renderer`, `Texture`, `Surface`, `AudioStream` and `Gamepad` are handles, as in C:
copying one does not copy what it stands for, and each is released once, with `destroy`
(`close` for a gamepad): textures before their renderer, renderers before their window.
`raw()` gives the C pointer for `sdl3::sys`, and `from_raw` makes a handle of one.

## Without a display

`sdl3::set_hint(sdl3::HINT_VIDEO_DRIVER, "dummy")` before `init` gives windows that are never
shown and a software renderer, which is how the package's tests draw and read pixels back
(`Renderer::read_pixels`) on machines without a screen; `HINT_AUDIO_DRIVER` `"dummy"` does the
same for audio. `Renderer::software(surface)` draws into a surface without any window.

## In the browser

`ebe run --target wasm32-emscripten` builds an SDL program for the browser and serves it
(see [Building for the browser](../../docs/packages-and-native.md#building-for-the-browser)).
SDL draws on the page's canvas with WebGL and plays sound with Web Audio. A `while` loop
works as on the desktop: the package links with Emscripten's ASYNCIFY, and
`Renderer::present` waits for the page's next frame, which gives the page its turn
(`set_vsync` does nothing there). A program that does not present waits with `sdl3::delay`.
There are no threads in the browser build, and sound starts after the user's first click or
key, as browsers require. Files the program opens go in with `--preload-file` in the
project's `[native.emscripten]` section.

## On Linux

SDL loads the libraries of the desktop while the program runs: X11 or Wayland, PulseAudio or
ALSA, and udev for gamepads. It takes Wayland when the compositor has the `fifo-v1` protocol
(GNOME 48 and KDE Plasma 6.3 onwards do), and X11, through XWayland, elsewhere. A
program starts on a system that lacks one of them and uses what there is. Building needs
their headers: `libx11-dev libxext-dev libxrandr-dev libxcursor-dev libxi-dev libxfixes-dev
libxss-dev libxtst-dev libwayland-dev libxkbcommon-dev libegl-dev libasound2-dev libpulse-dev
libudev-dev` on Debian and Ubuntu. SDL is built without libdecor, so under GNOME's Wayland,
which leaves window decorations to programs, SDL's windows have no title bar (KDE draws them
itself); set `SDL_VIDEO_DRIVER=x11` in the environment, or
`sdl3::set_hint(sdl3::HINT_VIDEO_DRIVER, "x11")` before `init`, to go through XWayland, which
decorates them. Also left out: D-Bus (file dialogs then use `zenity`),
PipeWire (PulseAudio's API covers it), JACK, sndio and KMS/DRM.

## Building

The first build of a project compiles about 250 C files on macOS (300 on Linux, 230 on
Windows, 210 for the browser), in some seconds on a recent machine; later builds reuse the
archive. `native/README.md` says where the sources and the configuration of each system come
from and how to update SDL.

## Regenerating the declarations

`src/sys/ffi.ebe` and `src/enums.ebe` come from `native/api/sdl3_api.json`, a description of
SDL's headers made with clang (see `native/README.md`). After changing it, run
`UPDATE_EXPECT=1 cargo test -p ebe-engine --test sdl3`; `cargo test -p ebe-engine --test sdl3
-- --ignored` builds SDL, compares every struct's layout with C's and runs a program on all
the SDL packages without a display.

## Related packages

* [`vendor/sdl3_image`](../sdl3_image): loading and saving images.
* [`vendor/sdl3_ttf`](../sdl3_ttf): TrueType text.
* [`vendor/sdl3_mixer`](../sdl3_mixer): sounds and music.
* [`vendor/imgui_sdl3`](../imgui_sdl3): Dear ImGui in an SDL window.
* [`examples/sketch`](../../examples/sketch): a drawing program on all of them.

SDL is under the zlib licence (`native/SDL/LICENSE.txt`).
