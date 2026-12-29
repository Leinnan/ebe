# Raven for Ebe

[Raven](https://github.com/oscar-soirey/Raven) 0.3.1, a multithreaded GUI
library in C: windows, panels and a large set of widgets, dialogs, a text editor, drawing,
images and a document format in XML. It is AppKit and Metal on macOS, X11 and Wayland with
Vulkan on Linux, Win32 with Vulkan on Windows, UIKit on iOS, NativeActivity on Android and
WebGL in the browser. Ebe compiles the vendored Raven sources with your program.

```toml
[dependencies]
raven = { vendor = true }
```

```ebe
use raven;
use raven::{Button, Label, TextInput, Window, hbox, vbox};

fn main() -> Result<(), String> {
    raven::init()?;
    let window = Window::new("Hello", 440, 240);
    let content = vbox();
    content.set_spacing(12.0);
    content.set_padding(16.0, 16.0, 16.0, 16.0);
    window.set_content(content);

    let greeting = Label::new("Type a name, then say hello.");
    content.add_child(greeting.widget());
    let name = TextInput::new();
    name.set_placeholder("a name");
    content.add_child(name.widget());

    let row = content.add_child(hbox());
    row.set_spacing(8.0);
    let hello = Button::new("Say hello");
    hello.on_clicked(|| greeting.set_text(format("Hello, {}!", name.text()).as_str()));
    row.add_child(hello.widget());
    let quit = Button::new("Quit");
    quit.on_clicked(|| raven::quit(0));
    row.add_child(quit.widget());

    window.show();
    raven::run();
    Ok(())
}
```

[`examples/hello`](examples/hello) is that program; [`examples/xml`](examples/xml) builds
its window from a document and answers the actions the document fires.

## What is in it

* **The `Raven.h` C API, under the C names, in `raven::sys`.** `src/sys/ffi.ebe` declares the
  1600-odd functions of Raven's headers (`sys::Rwindow_create`, `sys::Rlabel_set_text`,
  `sys::Rxml_document_parse`), called in `unchecked`, and every struct, laid out as in C
  with C's field names. A struct Raven keeps to itself is a handle used through pointers.
  `src/sys/sys.ebe` adds the declarations from `raven_android.h` and
  `raven_emscripten.h` on their respective targets.
* **The constants without `R_`** are in `src/enums.ebe`, including `raven::WIDGET_LABEL`,
  `raven::HALIGN_CENTER` and `raven::BUTTON_PRIMARY`. Combine flags such as
  `raven::WINDOW_NO_RESIZE` and `raven::WINDOW_BORDERLESS` with `|`.

* **A safe API in snake case** for the common operations, with `str` for text and typed
  handles for windows and widgets. Initialization and XML window loading return
  `Result<_, String>` with Raven's error message.

  | File | What |
  |---|---|
  | `app.ebe` | `init`, `init_with`, `init_headless`, `shutdown`, `run`, `step`, `draw`, `quit`, `version`, `delta_time`, `on_frame`, `on_error`, `poll_events` |
  | `window.ebe` | `Window`: title, size, position, show and hide, focus, maximize, redraw, theme, `register_shortcut`, `unregister_shortcut`, `on_close`, `on_resize`, `find`; `Insets` |
  | `notification.ebe` | `show_notification`, `notifications_supported`, `notification_supports` |
  | `widget.ebe` | `Widget`, the general handle: the tree (`add_child`, `find`, `parent`), the slot (`set_halign`, `set_fill`, `set_grid`, `set_anchors`, ...), visibility, tooltips, focus, actions |
  | `layout.ebe` | panels: `vbox`, `hbox`, `grid`, `uniform_grid`, `overlay`, `border`, `size_box`, `spacer`, `scroll_box`, `splitter`, `wrap_box`, `canvas`, `switcher`, `tab_view`, `expander`, `background_blur`, with their methods |
  | `controls.ebe` | `Label`, `Button`, `Checkbox`, `Slider`, `ProgressBar`, `TextInput`, `SpinBox`, `ComboBox`, `ListView`, `Separator`, `Image`, `TextEditor` |
  | `xml.ebe` | `Window::from_xml`, `XmlDocument`, `XmlNode`, `on_action`, `fire`, `set_base_path`, live reload |

  The rest of the C API is in `raven::sys`, reached through a handle's `raw()`.

* **Handles are small copyable values.** `Window`, `Widget`, `Label` and the others name
  what Raven owns: copying one does not copy what it stands for, and destroying a window
  destroys everything in it. `raw()` gives the id the C API takes, and `Widget::from_raw`
  (and each type's `widget()`) cross between the two.

* **Callbacks are closures.** `button.on_clicked(|| ..)`, `slider.on_changed(|value| ..)`,
  `window.on_close(|| -> bool ..)`, `raven::on_action("save", |sender| ..)`. A closure
  captures what it names by value, which is what you want for the copyable handles. Raven
  never says when it is done with a callback, so a closure set on a widget, a window or an
  action lives for the rest of the program: register callbacks once, when the window is
  built.

* **Documents.** `Window::from_xml` and `Window::from_xml_file` build a window from Raven's
  XML, which has an element for each widget, `Name` for `find`, and `OnClicked`,
  `OnChanged` and the like for actions that `on_action` binds. `XmlDocument` and `XmlNode`
  read and write a document from code.

## The loop

Raven has no loop of its own: `run` waits for something to do, lays out, draws a frame and
returns when the program quits or its last window closes. An idle program costs nothing,
because a frame is drawn only when something changed. `step(timeout)` does one frame after
waiting up to `timeout` seconds (negative: no limit), and `draw` does one without waiting,
for a program with a loop of its own. `quit(code)` ends them, and `is_running` says whether
they will draw another; `on_frame` runs a closure with the seconds since the last frame.

On iOS and in the browser the system owns the loop: `run` returns at once on iOS, where the
package's entry drives the frames, and in the browser it hands the page to Raven's
animation-frame loop and never returns. The iOS entry and browser loop shut Raven down.
On desktop and Android, call `shutdown` after `run` to release resources if the program
needs to continue.

## Headless

`raven::init_headless()` starts Raven without a window system and with the backend that
draws nothing. Windows made then are Raven's alone and never shown, which is how the
package's tests build and inspect a widget tree on a machine with no screen.

## On macOS, Linux and Windows

The package compiles Raven with the program, so `ebe run` needs no installed Raven. macOS
uses Cocoa and Metal, and Vulkan as well; Linux uses X11 and Wayland with Vulkan, and needs
the X11 development files (`libx11-dev` on Debian and Ubuntu, `libX11-devel` on Fedora),
because X11 is the window system it is built against; Wayland's and Vulkan's libraries are
opened while the program runs, so they are not linked. Windows uses Win32 and Vulkan, with
the Windows SDK. Linux and Windows need a Vulkan driver at runtime. Register a `send`
closure with `raven::on_error` to receive diagnostics from Raven's UI and worker threads.

## On iOS

`ebe run --target ios-sim` builds a Raven program for the simulator, makes an app of it and
starts it there; `ebe bundle --target ios-sim` (or `ios`) only makes the app. UIKit owns the
main thread and does not call `main`, so the package is linked with its own entry
(`native/shim/ios.m` and `native/shim/ios.plist`): it starts the application, calls the
program's `main` once the scene is connected, and a `CADisplayLink` draws the frames with
`Rwait_frame` until Raven says its last window closed. The program's `run` returns at once
there. A window fills the screen, so lay out from its size.

## On Android

`ebe run --target android` builds a Raven program, makes an app of it (`Name.apk`), installs
it on the connected phone or the emulator and starts it; `ebe bundle --target android` only
makes the package. Raven's window system is a `NativeActivity`; the package's entry
(`native/shim/android.c`) gives Raven the activity, calls `main`, and ends the process when
it returns. What the program prints goes to the system's log under the tag `ebe`, which
`ebe run` shows (`adb logcat -s ebe` shows it at any time). The package brings the Java
half of Raven's Android support (its on-screen keyboard and the dialogs that need an
activity) and the NDK's `android_native_app_glue`, compiled into the app. The activity
loads `libmain.so`, which is the default; nothing has to name it in the manifest.

Raven's device services on Android (asking for a permission, the camera, the pickers,
exporting a file) start a helper activity and share files through a provider, and the app's
manifest has to declare them: `raven.android.RavenRequestActivity` (transparent, not
exported) and `raven.android.RavenFileProvider` (not exported, with the authority
`<the app's id>.raven.files`). A program that uses those services writes its own manifest
and names it with `manifest` in `[metadata.android]` (see
[Building for iPhone and Android](../../docs/mobile.md)); the window, its widgets and the
on-screen keyboard need none of that.

## In the browser

`ebe run --target wasm32-emscripten` builds a Raven program for the browser and serves it.
Raven draws with WebGL 2. The page owns the loop: `run` asks Raven to draw from the browser's
animation frames, ends the program's stack and keeps the page alive, so it never returns.
Raven shuts down when its loop ends; a program that calls `shutdown` itself would stop the
page, so it does not. A window is the page's canvas.

## How it was made

`native/raven` holds Raven 0.3.1 unmodified, `native/vulkan` the Vulkan headers its CMake
would fetch, and `native/android` the NDK's glue; `native/shim` is the package's own iOS
and Android entries. `native/README.md` says how the source lists, the defines and
`native/api/raven_api.json` were taken from Raven's CMake and headers.
