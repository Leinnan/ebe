# SDL 3 for Ebe

[SDL](https://libsdl.org) 3.4.20, the library for windows, input, audio and graphics that games and
media programs are built on: windows on macOS, Linux (X11 and Wayland), Windows, iOS,
Android and in the browser, a 2D renderer on Metal, Direct3D, OpenGL, Vulkan or WebGL, keyboards, mice,
touch, pens and gamepads, audio streams, the GPU API, file dialogs, the clipboard, threads,
timers and more. It is built from the unmodified sources in `native/SDL` with the package;
there is nothing to install.

```toml
[dependencies]
sdl3 = { vendor = true }
```

SDL's drivers and renderers are chosen at compile time, so each is a feature of the package.
They are all on by default. A program that needs only some of them turns the defaults off and
names what it wants; its C library is compiled with just those drivers:

```toml
[dependencies]
sdl3 = { vendor = true, default-features = false, features = ["video-cocoa", "audio-coreaudio", "render"] }
```

`video-*` covers the windowing systems (`x11`, `wayland`, `cocoa`, `uikit`, `windows`,
`android`, `emscripten`, plus `dummy` and `offscreen`), `audio-*` the sound systems (`alsa`,
`pulseaudio`, `coreaudio`, `wasapi`, `dsound`, `aaudio`, `opensles`, `emscripten`, `disk`,
`dummy`), `camera-*` the cameras, and `render` the Metal/Direct3D/OpenGL/Vulkan backends.
A driver that is off is not defined in the C build, and its Ebe declarations are still there
because they name SDL's API and not the local configuration.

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
  | `misc.ebe` | the clipboard, message boxes, `open_url`, `base_path`, `pref_path`, displays, `power_info` |
  | `tray.ebe` | `Tray`, its menus and entries, with selection callbacks |
  | `hid.ebe` | `hid_devices`, `HidDevice` (output, input and feature reports, strings, the report descriptor), `HidTransport` and `HidRecorder` for tests |
  | `device.ebe` | what only a phone has: `haptic`, `accessibility`, `request_frame_rate` and `receive_broadcasts` (Android), `screen_edges` and `set_audio_session` (iOS); each does nothing, or answers `None`, elsewhere |
  | `types.ebe` | `Point`, `FPoint`, `Rect`, `FRect`, `Color`, `FColor`, `Vertex`, laid out as SDL's |

  The GPU API, cameras, dialogs, storage, processes, sensors and haptics are there in
  `sdl3::sys`. Tray icons need the video subsystem and calls on the main thread, and not
  every platform has a tray.

## Handles

`Window`, `Renderer`, `Texture`, `Surface`, `AudioStream`, `Gamepad` and `HidDevice` are handles, as in C:
copying one does not copy what it stands for, and each is released once, with `destroy`
(`close` for a gamepad or a HID device): textures before their renderer, renderers before their window.
`raw()` gives the C pointer for `sdl3::sys`, and `from_raw` makes a handle of one.

## HID devices

A HID device (human interface device) is a USB or Bluetooth device that exchanges short
messages called reports: keyboards, game controllers, macro pads, LED controllers. SDL
contains the hidapi library, and `hid.ebe` wraps it. It works on macOS, Linux and Windows,
without `init` and without a window.

```rust
use sdl3::{HidDevice, hid_devices, hid_init};

fn main() -> Result<(), String> {
    hid_init()?;
    for d in &hid_devices(0, 0) {
        println("{:04x}:{:04x} {} {}", d.vendor_id, d.product_id, d.manufacturer, d.product);
    }
    let pad = HidDevice::open(0x1234, 0x5678, None)?;
    pad.write([0u8, 0x05, 70].as_slice())?;       // report ID 0, then the report
    let mut buffer: Vec<u8> = Vec::new();
    buffer.resize(64, 0);
    let count = pad.read(buffer.as_mut_slice(), 100)?;   // 0 when nothing arrived in 100 ms
    pad.close();
    Ok(())
}
```

`hid_init` sets `HINT_HIDAPI_ENUMERATE_ONLY_CONTROLLERS` to `"0"`, because SDL otherwise
lists only game controllers. `hid_device_change_count` changes when a device is connected or
removed, so a program can poll it and list the devices again. A driver written against the
`HidTransport` trait runs on a `HidDevice` or on a `HidRecorder`, which records what the
driver sends and returns reports that a test queued.

On macOS, opening a keyboard makes the system ask the user for Input Monitoring permission.
On Linux, a user can open a device only when a udev rule grants access to its `hidraw` node,
for example `KERNEL=="hidraw*", ATTRS{idVendor}=="1234", MODE="0660", TAG+="uaccess"` in a
file under `/etc/udev/rules.d/`.

## Without a display

`sdl3::set_hint(sdl3::HINT_VIDEO_DRIVER, "dummy")` before `init` gives windows that are never
shown and a software renderer, which is how the package's tests draw and read pixels back
(`Renderer::read_pixels`) on machines without a screen; `HINT_AUDIO_DRIVER` `"dummy"` does the
same for audio. `Renderer::software(surface)` draws into a surface without any window.

## In the browser

`ebe run --target wasm32-emscripten` builds an SDL program for the browser and serves it
(see [Building for the browser](../../docs/packages-and-native/shipping.md#building-for-the-browser)).
SDL draws on the page's canvas with WebGL and plays sound with Web Audio. A `while` loop
works as on the desktop: the package links with Emscripten's ASYNCIFY, and
`Renderer::present` waits for the page's next frame, which gives the page its turn
(`set_vsync` does nothing there). A program that does not present waits with `sdl3::delay`.
There are no threads in the browser build, and sound starts after the user's first click or
key, as browsers require. Files the program opens go in with `--preload-file` in the
project's `[native.emscripten]` section.

## On iOS

`ebe run --target ios-sim` builds an SDL program for the iOS simulator, makes an app of it
and starts it there; `ebe bundle --target ios-sim` (or `ios`) only makes the app (see
[`ebe bundle`](../../docs/packages-and-native/shipping.md#ebe-bundle)). `fn main` and its loop are
what they are on a desktop: the app starts in a function of this package
(`native/shim/ios.m`), which has SDL start the application and call `main` once it is up,
and SDL gives the system its turn whenever the program polls for events. The process ends
when `main` returns. A window fills the screen whatever size it is asked for, so lay out
from `Window::size()`; fingers arrive as touch events and, as SDL does everywhere, as a
mouse as well. SDL makes the app's directory the current one, so the files named in
`resources` of `[metadata]` open by the paths they have in the project. Tests and other
programs without an app around them start in `main` directly.

When the app leaves the screen iOS says so and stops the whole program a few seconds
later; SDL does not queue what the system says of the app (see "Leaving the screen").

## On Android

`ebe run --target android` builds an SDL program for Android, makes an app of it
(`Name.apk`), installs it on the connected phone or the emulator and starts it;
`ebe bundle --target android` only makes the package. `fn main` and its loop are what they
are on a desktop. An Android app is a Java activity, and this package brings one: SDL's
own Java sources, of the same release, and `EbeActivity` over them, which loads the
program (linked as a library, with SDL in it) and starts it in a function of this package
(`native/shim/android.c`) that calls `main`. What the program prints goes to the system's
log under the tag `ebe`, which `ebe run` shows; `adb logcat -s ebe` shows it at any time.
When `main` returns the app is over, and so is its process. Leaving with the back button
arrives as `Event::Quit`.

The files named in `resources` of `[metadata]` are in the package and not on the disk:
SDL's own file functions open them by the path they have in the project (`sdl3_image`,
`sdl3_ttf` and `sdl3_mixer` load through those), `core::fs` does not. `sdl3::load_file`,
`is_file`, `is_dir` and `list_dir` are those functions for a program's own reading (a
relative path is looked for in the app's directory first, among the packed files second;
`list_dir("")` lists the top of the packed files). A window fills the
screen. `HOME` is the app's own directory, the one place it may write. Making the package
takes the Android SDK's build tools and platform and a Java kit; `ebe doctor --target
android` says which it found. Tests and other programs without an activity around them
run in `adb shell`.

While the app is off the screen SDL keeps the program inside its event pump, and Android
takes away what the window draws to; another comes when the app is back. SDL's renderer and
OpenGL contexts follow that by themselves. A program that draws to the window's native
window itself (`PROP_WINDOW_ANDROID_WINDOW_POINTER`) holds it with
`sdl3::hold_native_window()` while it reads the property and sets a frame up, and lets go
with `sdl3::release_native_window()`; `wgpu_sdl3` does.

## Leaving the screen

A phone tells an app that it leaves the screen, that it is back, that memory is short and
that it is being ended (`EVENT_WILL_ENTER_BACKGROUND` to `EVENT_DID_ENTER_FOREGROUND`,
`EVENT_LOW_MEMORY`, `EVENT_TERMINATING`). SDL hands these to a watcher at once, while the
system waits, and never puts them in the queue `poll_event` reads. `sdl3::watch_lifecycle()`
sets a watcher that notes them, and `sdl3::take_lifecycle()` gives what was noted since it
was last asked (`left`, `returned`, `low_memory`, `terminating`), for a loop to read once a
frame.

On Android SDL holds the program inside its reading of events from the moment the app
left until it is back, with the sound stopped, so the loop hears of both together. A
program that wants a frame in between, to save in, sets `HINT_ANDROID_BLOCK_ON_PAUSE` to
`"0"` before `init`, waits by itself (`SDL_WaitEventTimeout`) and stops the sound with
`sdl3::pause_audio_off_screen`; `ebegine::app` does.

## On Linux

SDL loads the libraries of the desktop while the program runs: X11 or Wayland, PulseAudio or
ALSA, and udev for gamepads. It takes Wayland when the compositor has the `fifo-v1` protocol
(GNOME 48 and KDE Plasma 6.3 onwards do), and X11, through XWayland, elsewhere. A
program starts on a system that lacks one of them and uses what there is. Building needs
their headers: `libx11-dev libxext-dev libxrandr-dev libxcursor-dev libxi-dev libxfixes-dev
libxss-dev libxtst-dev libwayland-dev libxkbcommon-dev libegl-dev libasound2-dev libpulse-dev
libudev-dev` on Debian and Ubuntu, `libX11-devel libXext-devel libXrandr-devel
libXcursor-devel libXi-devel libXfixes-devel libXScrnSaver-devel libXtst-devel wayland-devel
libxkbcommon-devel mesa-libEGL-devel alsa-lib-devel pulseaudio-libs-devel systemd-devel` on
Fedora. SDL is built without libdecor, so under GNOME's Wayland,
which leaves window decorations to programs, SDL's windows have no title bar (KDE draws them
itself); set `SDL_VIDEO_DRIVER=x11` in the environment, or
`sdl3::set_hint(sdl3::HINT_VIDEO_DRIVER, "x11")` before `init`, to go through XWayland, which
decorates them. Also left out: D-Bus (file dialogs then use `zenity`),
PipeWire (PulseAudio's API covers it), JACK, sndio and KMS/DRM.

## Building

The first build of a project compiles about 250 C files on macOS (300 on Linux, 230 on
Windows, 210 for the browser, 250 for iOS and for Android), in some seconds on a recent machine; later builds reuse the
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
* [`vendor/imgui_sdl3/examples/sketch`](../imgui_sdl3/examples/sketch): a drawing program on all of them.

SDL is under the zlib license (`native/SDL/LICENSE.txt`).
