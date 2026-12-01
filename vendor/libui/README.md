# libui for Ebe

Native windows, controls, menus, dialogs, drawing and tables, through
[libui](https://github.com/andlabs/libui): AppKit on macOS, GTK 3 on Linux, Win32 on
Windows. The library is built from source with the package; there is nothing to install on
macOS or Windows.

```toml
[dependencies]
libui = { path = "../../vendor/libui" }
```

```rust
use libui;
use libui::{Button, Label, Window};

fn main() {
    libui::init().unwrap();
    let mut clicks = 0;
    let count = &mut clicks;

    let window = Window::new("Hello", 320, 120, false);
    window.set_margined(true);
    let column = libui::Box::vertical();
    column.set_padded(true);
    let label = Label::new("Not clicked yet");
    let button = Button::new("Click me");
    button.on_clicked(|| {
            *count += 1;
            label.set_text(format("Clicked {} times", *count).as_str());
        });
    column.append(label.control(), false);
    column.append(button.control(), false);
    window.set_child(column.control());
    window.on_closing(|| -> bool {
            libui::quit();
            true
        });
    window.show();
    libui::run();
}
```

[`examples/ledger`](../../examples/ledger) is a complete program: a form, a table over the
program's own data, a chart it draws itself, and a File menu with the system's file dialogs.

## On Windows

The Windows backend is C++, compiled with `clang` like the rest of the package, against the
Windows SDK that comes with the Visual Studio Build Tools. libui is linked statically, so the
program itself carries the manifest that asks for version 6 of the common controls, which
libui is written for: the package's `link_args` embed it.

## On Linux

GTK 3 comes from the system and is found with `pkg-config`, so its development files have to
be installed: `libgtk-3-dev` on Debian and Ubuntu, `gtk3-devel` on Fedora.

## How it is used

* **Controls are handles.** `Button`, `Label`, `Window` and the rest are small copyable
  values that name a control libui owns. `control()` gives the general `Control`, which is
  what containers take and what shows, hides, enables and destroys.
* **Containers own what is put in them.** Destroying a window destroys everything in it.
  Only a control without a parent can be destroyed directly.
* **Callbacks are closures.** `button.on_clicked(|| ..)`, `window.on_closing(|| -> bool ..)`.
  A closure captures by value, so share state by capturing a reference to it; the reference
  stays valid because `main` does not return before `libui::run()` does. Controls are copied
  into the closure, which is what you want.
* **A registered closure lives for the rest of the program.** libui never says when it is
  done with a callback, so the package cannot release it. Register callbacks once, when the
  window is built.
* **One thread.** Everything is called from the thread that called `init`, which on macOS has
  to be the one `main` runs on. `queue_main` is the exception: any thread may call it, and
  the closure it is given runs on the thread of the event loop. Controls are not `Send`, so
  the compiler stops one from being handed to another thread; a `MainThread<T>` carries a
  control there and back, and gives it out only on the thread of the event loop:

  ```rust
  let status = libui::MainThread::new(label);
  let worker = thread::spawn(|| {
      let total = add_it_all_up();                  // off the thread of the event loop
      libui::queue_main(|| status.get().set_text(format("{}", total).as_str()));
  });
  ```
* **Enumerations are constants**: `libui::ALIGN_FILL`, `libui::TEXT_WEIGHT_BOLD`,
  `libui::EXT_KEY_ESCAPE` and so on, as plain `u32` values.
* **`uninit` is optional.** It stops the program if any control is still alive, which is
  libui's leak check. A program that is about to exit can skip it.

| File | What it wraps |
|---|---|
| `app.ebe` | `init`, `run`, `quit`, `main_steps`/`main_step`, `queue_main`, `MainThread`, `on_ui_thread`, `timer`, `on_should_quit` |
| `control.ebe`, `window.ebe` | `Control`, `Window` |
| `containers.ebe` | `Box`, `Group`, `Tab`, `Form`, `Grid` |
| `controls.ebe` | `Button`, `Label`, `Entry`, `MultilineEntry`, `Checkbox`, `Spinbox`, `Slider`, `ProgressBar`, `Separator`, `Combobox`, `EditableCombobox`, `RadioButtons` |
| `menu.ebe`, `dialog.ebe` | `Menu`, `MenuItem`; `open_file`, `save_file`, `msg_box`, `msg_box_error` |
| `area.ebe`, `draw.ebe` | `Area` and its handler, mouse and key events; `Path`, `Brush`, `StrokeParams`, `Matrix`, `DrawContext` |
| `text.ebe` | `Attribute`, `OpenTypeFeatures`, `AttributedString`, `FontDescriptor`, `TextLayout` |
| `pickers.ebe`, `image.ebe` | `FontButton`, `ColorButton`, `DateTimePicker`; `Image` |
| `table.ebe` | `TableValue`, `TableModel` and its handler, `Table` |
| `ffi.ebe` | the C declarations and the functions libui calls back through |

All of `ui.h` is bound except the five functions that exist for implementing a new kind of
control in C (`uiAllocControl`, `uiFreeControl`, `uiControlVerifySetParent`,
`uiControlEnabledToUser`, `uiUserBugCannotSetParentOnToplevel`).

## The vendored library

`native/libui` is andlabs/libui at commit `fea45b2d5b75839be0af9acc842a147c5cba9295`
(2 January 2021, the head of `master`), under the MIT licence in `native/libui/LICENSE`.
It holds `ui.h`, `ui_darwin.h`, `ui_unix.h` and the `common`, `darwin` and `unix`
directories, unmodified. The Windows backend (C++, which Ebe does not build), the examples,
the tests and upstream's notes are left out.

`ebe.toml` lists the sources upstream's own build compiles; the `OLD_*` files in those
directories are not among them. Two small files of the package sit beside the library:

* `native/shim_macos.m` brings the program to the front when its event loop starts. libui
  does not, so a program started from a terminal would open behind it.
* `native/undocumented_macos.m` compiles `darwin/undocumented.m` with a debugging `NSLog`
  switched off, which otherwise prints a line every time a program starts.

To check the package: `cargo test -p ebe-engine --test libui`, and with `-- --ignored` to
build the library and run a program that opens a window and presses its own button.
