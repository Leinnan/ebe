# wgpu in an SDL window

The [wgpu](../wgpu/README.md) surface of an [SDL 3](../sdl3/README.md) window, and a
`WindowSurface` that keeps it fitted to the window and hands out a texture for each frame.
In a browser the window is the page's canvas, and on a phone it is the screen: the same
program runs there.

```toml
[dependencies]
sdl3 = { path = "../../vendor/sdl3" }
wgpu = { path = "../../vendor/wgpu" }
wgpu_sdl3 = { path = "../../vendor/wgpu_sdl3" }
```

```rust
use sdl3;
use sdl3::{Event, Window};
use wgpu;
use wgpu_sdl3;
use wgpu_sdl3::WindowSurface;

fn run(window: Window) -> Result<(), wgpu::Error> {
    let instance = wgpu::Instance::new();
    let surface = wgpu_sdl3::create_surface(&instance, window)?;
    let adapter = instance.request_adapter(&wgpu::RequestAdapterOptions { compatible_surface: Some(&surface), ..wgpu::RequestAdapterOptions::new() })?;
    let device = adapter.request_device(&wgpu::DeviceDescriptor::new())?;
    let queue = device.queue();
    // true: passes write linear colours, the screen gets sRGB
    let mut screen = WindowSurface::new(surface, &adapter, &device, window, true);
    // .. pipelines whose target is screen.format() ..

    let mut running = true;
    while running {
        loop {
            match sdl3::poll_event() {
                Some(Event::Quit) => running = false,
                Some(_) => {}
                None => break,
            }
        }
        match screen.acquire() {
            Some(frame) => {
                let encoder = device.create_command_encoder("frame");
                {
                    let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor::new([wgpu::RenderPassColorAttachment::clear(&frame.view, wgpu::Color::black())].as_slice()));
                    // .. draw ..
                }
                queue.submit(encoder.finish());
                screen.present(frame);
            }
            // hidden, covered or minimised: there is nothing to draw to
            None => sdl3::delay(10),
        }
    }
    Ok(())
}

fn main() {
    sdl3::init(sdl3::INIT_VIDEO).unwrap();
    let window = Window::new("Game", 1280, 720, sdl3::WINDOW_RESIZABLE | sdl3::WINDOW_HIGH_PIXEL_DENSITY | wgpu_sdl3::window_flags()).unwrap();
    match run(window) {
        Ok(_) => {}
        Err(error) => eprintln("{}", error.message()),
    }
    window.destroy();
    sdl3::quit();
}
```

`examples/triangle` is this with a pipeline: `ebe run` there opens the window, and
`ebe run --target wasm32-emscripten` serves the page.

## What it does

- **`window_flags()`** is what the window must be made with: `WINDOW_METAL` on macOS and iOS,
  nothing elsewhere. Do not ask for `WINDOW_OPENGL`: the window is wgpu's.
- **`create_surface(&instance, window)`** makes the surface from what SDL knows of the
  window: its Metal layer on macOS and iOS, its `HWND` on Windows, its X11 window or Wayland
  surface on Linux (whichever SDL is running on), its native window on Android, the canvas
  in a browser. Ask for the adapter with
  `compatible_surface`, so that it is one that can draw to this window.
- **`WindowSurface::new(surface, &adapter, &device, window, srgb)`** configures the surface
  at the window's size in pixels, with vsync, in the system's 8-bit format (BGRA or RGBA:
  `format()` says which, and pipelines name it as their target). With `srgb` the views are
  sRGB, so a pass writes linear colours; without, colours are stored as written.
- **`acquire()`** gives the `Frame` to draw (`frame.view` to attach to a pass, `frame.texture`
  behind it), or `None` when there is nothing to draw to: the window is minimised, hidden or
  covered (macOS gives a window nobody can see no frames), or the system was late. A surface
  that no longer fits its window, or was lost, is configured again on the way. Wait a little
  on `None`, as nothing else paces the loop then.
- **On Android** the system takes away what the window draws to when the app leaves the
  screen, and gives another when it is back. `WindowSurface` follows that by itself: it
  makes a new surface of the new native window and configures it as the old one was, so the
  loop only sees `acquire()` give `None` for a while (SDL holds the loop in its event pump
  meanwhile). `surface()` is then another surface than before: do not keep it across frames.
- **`present(frame)`** shows it. On the desktop that waits for the screen when vsync is on;
  in a browser it waits for the page's next frame, which is also when the page shows the
  canvas and takes input. `next_frame()` is that wait alone, for a loop that skips a frame.
- **`resize()`** fits the surface to the window now; `acquire` does it by itself, and calling
  it on SDL's `EVENT_WINDOW_PIXEL_SIZE_CHANGED` follows a resize without a frame's delay.
  `set_vsync(false)` takes the system's fastest mode (`Immediate`, else `Mailbox`).

## Notes

- The window must outlive the surface, and the surface must be dropped before
  `window.destroy()`. In the example above `run` owns the surface and returns first.
- In a browser the loop is an ordinary `while`: `present` gives the page its turn (ASYNCIFY,
  which `vendor/sdl3` and `vendor/wgpu` link with), so nothing is rewritten as a callback.
- Built and tested here on macOS, in the iOS simulator, on the Android emulator (leaving the
  screen and coming back, and turning the phone) and in Chrome. The Windows and Linux paths
  have not been run yet.
