# Dear ImGui for Ebe

[Dear ImGui](https://github.com/ocornut/imgui) 1.93.1, from its docking branch, an immediate-mode GUI: each frame the
program says which windows and widgets there are, and ImGui draws them and reports what was
clicked. It suits tools, editors, debug panels and overlays on games. The library is built
from source with the package; there is nothing to install.

This package has no backend: it does not open a window or draw. Pick one of the two that
come with it:

| Package | What it does | Use it for |
|---|---|---|
| [`vendor/imgui_raylib`](../imgui_raylib) | ImGui inside a raylib window, through [rlImGui](https://github.com/raylib-extras/rlImGui) | panels over a raylib game or visualisation |
| [`vendor/imgui_glfw`](../imgui_glfw) | a window of its own: GLFW and ImGui's OpenGL 3 backend | a standalone tool |

A program uses one of them. Both carry GLFW, so `imgui_glfw` and `raylib` cannot be linked
into the same program.

```toml
[dependencies]
imgui = { path = "../../vendor/imgui" }
imgui_glfw = { path = "../../vendor/imgui_glfw" }
```

```rust
use imgui;
use imgui_glfw::App;

fn main() {
    let app = App::new("Hello", 800, 600).unwrap();
    let mut clicks = 0;
    let mut speed: f32 = 1.0;
    while app.begin_frame() {
        if imgui::begin("Hello") {
            if imgui::button("Click me") {
                clicks += 1;
            }
            imgui::same_line();
            imgui::text(format("{} clicks", clicks).as_str());
            imgui::slider_f32("Speed", &mut speed, 0.0, 10.0);
        }
        imgui::end();
        app.end_frame(imgui::vec4(0.1, 0.1, 0.1, 1.0));
    }
}
```

[`vendor/imgui_glfw/examples/explorer`](../imgui_glfw/examples/explorer) (GLFW) and
[`vendor/imgui_raylib/examples/particles`](../imgui_raylib/examples/particles) (raylib) are complete programs.

## How it is used

* **Functions, not objects.** ImGui's API is a set of functions on the current context, and so
  is this one: `imgui::button("OK")`, `imgui::slider_f32("Speed", &mut speed, 0.0, 10.0)`.
  A widget that changes something returns true in the frame it does, and edits the value it
  was given a `&mut` to. Names are ImGui's in snake case; the type goes in the name where
  ImGui overloads (`drag_f32`, `drag_i32x3`, `input_f64`).
* **Short and `_ex` forms.** The short form takes ImGui's default arguments; `_ex` takes all of
  them, like the `…Ex` functions of the C API: `begin(name)` and `begin_ex(name, flags)`,
  `slider_f32(..)` and `slider_f32_ex(.., format, flags)`. Where C takes an optional `bool *`
  for a close button there is a `_closable` form: `begin_closable(name, &mut open, flags)`.
* **Begin and end come in pairs**, as in ImGui. `begin`/`end` and `begin_child`/`end_child`
  always pair, whatever `begin` returned; the others (`begin_menu`, `begin_table`,
  `begin_popup`, `begin_tab_bar`, `tree_node`, `begin_combo`, …) pair only when they returned
  true. `defer` keeps an unconditional pair together:

  ```rust
  imgui::begin("Settings");
  defer imgui::end();
  ```

  There are no closure-taking helpers such as `window(name, || ..)`: an Ebe closure captures
  by value and at most eight variables, so a closure body that set `speed` would set its own
  copy.
* **Strings are `str`.** The package copies labels into a buffer of its own to add the NUL
  ImGui wants, so a widget allocates nothing. Text is shown as it is: `text` is
  `TextUnformatted`, never a `printf` format. Build text with `format(..)`.
* **Labels are IDs.** Two widgets with the same label in one window are the same widget to
  ImGui. Tell them apart with `##`, which is not shown (`"Delete##3"`), or with `push_id`/
  `pop_id`, as in a loop.
* **Text fields edit a `TextBuffer`**, which grows as the user types and has the methods of
  `str`. Keep it across frames.
* **Handles for ImGui's structs.** `io()`, `style()`, `main_viewport()`, `window_draw_list()`
  and the font functions return small copyable handles over ImGui's own structs. Each has
  methods for what is used most and `raw()` for the rest.
* **Constants for the enumerations**, named from ImGui's: `ImGuiWindowFlags_NoTitleBar` is
  `imgui::WINDOW_FLAGS_NO_TITLE_BAR`, `ImGuiCol_Text` is `COL_TEXT`, `ImGuiKey_Escape` is
  `KEY_ESCAPE`. Combine flags with `|`.
* **Colours** are `Vec4` (components 0 to 1) or packed `u32` from `rgba(r, g, b, a)`; the draw
  list takes the packed kind.
* **One thread.** ImGui's context belongs to the thread that made it.

| File | What it wraps |
|---|---|
| `context.ebe` | the context, `new_frame`/`render`/`draw_data`, the demo, metrics, about and style editor windows |
| `io.ebe`, `style.ebe`, `font.ebe` | `Io` (configuration, input events, what ImGui wants), `Style` and push/pop of colours and sizes, `FontAtlas` and `Font` |
| `window.ebe`, `layout.ebe` | windows, child windows, scrolling, `Viewport`; lines, spacing, groups, the cursor, item widths, the ID stack |
| `widgets.ebe` | text, buttons, check boxes, radio buttons, progress bars, combo boxes, list boxes, selectables, trees, colour editors, plots |
| `drag_slider.ebe`, `input.ebe` | drags and sliders; `TextBuffer` and the text and number fields |
| `menu.ebe`, `table.ebe` | menus, tooltips, popups; tables, sorting, tab bars |
| `docking.ebe` | docking: `enable_docking`, dock spaces, `DockLayout` (a dock space's first arrangement, split by the program), `Workspaces` (several arrangements, one shown) |
| `query.ebe` | the last item, the keyboard and the mouse, focus, the clipboard, settings, drag and drop, clipping |
| `draw_list.ebe`, `helpers.ebe` | `DrawList`: shapes, text and paths; `ListClipper` for long lists, `TextFilter` |
| `support.ebe` | `Vec2`, `Vec4`, colours |
| `enums.ebe` | every enumeration as constants (generated) |
| `sys/ffi.ebe` | the whole C API (generated): `imgui::sys` |

## The whole API: `imgui::sys`

The wrappers cover what programs use day to day. All of the C API is in `imgui::sys`, under
the C names, with ImGui's structs laid out as in C:

```rust
use imgui::sys;

let io = imgui::io().raw();
unchecked {
    (*io).ConfigWindowsMoveFromTitleBarOnly = true;
    sys::ImGui_SetNextWindowBgAlpha(0.5);
}
```

`sys/ffi.ebe` and `enums.ebe` are generated from the description of the C API that
[dear_bindings](https://github.com/dearimgui/dear_bindings) writes (`native/dcimgui/dcimgui.json`),
by `crates/ebe-engine/tests/imgui_bindings`. Every function of `dcimgui.h` is declared except
the 15 that take a `va_list`, and those `IMGUI_DISABLE_OBSOLETE_FUNCTIONS` compiles out.
C's `char *` is `*u8`, flags and enumerations are `i32`, a struct C never shows is `*u8`, a
bitfield is the integer that holds it and an anonymous union the integer of its size.

`native/shim/shim.cpp` adds what the C API lacks: the constructors of `ImFontConfig`,
`ImGuiListClipper` and `ImGuiTextFilter`, which set defaults a struct made in Ebe would miss,
and the dock builder of `imgui_internal.h` that `DockLayout` wraps.

## Docking

`enable_docking(true)` lets windows be dragged into one another (as tabs) and into dock
spaces. A dock space is submitted each frame before the windows it holds, over the whole
window with `dock_space_over_viewport` or inside one with `dock_space`;
`DOCK_NODE_FLAGS_PASSTHRU_CENTRAL_NODE` leaves its middle clear for the game, and
`dock_central_rect(id)` says where that is. What the user arranges is kept with ImGui's
settings (`save_ini_settings_to_memory`, the `[Docking]` part of `imgui.ini`).

A program gives a dock space its first arrangement with a `DockLayout`, when
`dock_node_exists(id)` says the settings have none:

```ebe
let id = imgui::get_id("editor");
if !imgui::dock_node_exists(id) {
    let layout = imgui::DockLayout::over_viewport(id);
    let (left, center) = layout.split(layout.root(), imgui::DIR_LEFT, 0.2);
    let (bottom, _view) = layout.split(center, imgui::DIR_DOWN, 0.25);
    layout.dock("Outliner", left);
    layout.dock("Log", bottom);
    layout.finish();
}
imgui::dock_space_over_viewport(id, imgui::DOCK_NODE_FLAGS_PASSTHRU_CENTRAL_NODE);
```

`Workspaces` keeps several such arrangements over the window, one shown at a time (an
editor's modes): `needs_layout()` gives the shown one's id when it wants laying out (never
seen, or `reset`), `submit()` shows it and keeps the others alive unseen. A window docks in
one place only, so a pane in two workspaces has a title of its own in each
(`Outliner###edit.outliner`). Multi-viewports (windows dragged out of the main one) are
not used: no backend here makes platform windows for ImGui.

## Upgrading ImGui

1. Replace `native/imgui` with the files of the new release's `-docking` tag (the ones
   listed below), and `native/dcimgui` with the matching dear_bindings `-docking` release's
   `dcimgui.h`, `dcimgui.cpp` and `dcimgui.json` (and the backend files in
   `vendor/imgui_glfw/native/dcimgui` and `vendor/imgui_sdl3/native/dcimgui`).
2. `UPDATE_EXPECT=1 cargo test -p ebe-engine --test imgui` regenerates the bindings.
3. `cargo test -p ebe-engine --test imgui -- --include-ignored` builds everything, compares
   every struct's layout with the C compiler's and runs the programs; fix the wrappers that no
   longer type-check.

## The vendored library

* `native/imgui`: ocornut/imgui at tag `v1.93.1-docking` (commit
  `144727fad6ded3055d388dadc4072c9c25ee1891`, 27 November 2026), the docking branch, under the MIT licence in
  `native/imgui/LICENSE.txt`: `imgui.cpp`, `imgui_demo.cpp`, `imgui_draw.cpp`,
  `imgui_tables.cpp`, `imgui_widgets.cpp`, their headers, and from `backends/` the GLFW and
  OpenGL 3 backends that `vendor/imgui_glfw` builds. Unmodified. The other backends, the
  examples, `docs/` and `misc/` are left out.
* `native/dcimgui`: dear_bindings release `DearBindings_v0.29_ImGui_v1.93.1-docking` (MIT,
  `native/dcimgui/LICENSE.txt`), unmodified.

The C++ is compiled with `-std=c++17 -fno-exceptions -fno-rtti`. Ebe links programs with the
C compiler driver, so the manifest names the C++ runtime (`c++` on macOS, `stdc++` on Linux).

To check the package: `cargo test -p ebe-engine --test imgui`, and with `-- --ignored` to
build ImGui, compare the struct layouts with C, drive ImGui without a backend, and open a
window with each backend (under `xvfb-run` where there is no screen).

## Inspecting values

`imgui::inspect` shows any `#[reflect]` value as widgets that edit it, as a debug panel over a
game shows its state:

```rust
#[reflect]
struct Torch {
    #[range(min = 0, max = 50000)]
    intensity: f32,
    lit: bool,
    #[hide]
    cache: Vec<f32>,
}

if imgui::begin("Inspector") {
    imgui::inspect("torch", reflect::of_mut(&mut torch));
}
imgui::end();
```

Each field is a row of a two-column table, its name on the left and its value on the right; the
tables of every inspector in one window share their column widths. A field's `///` comment is
the tooltip of its name.

* Numbers get drags, or sliders with `#[range(min = .., max = ..)]`. Integers are edited as 64
  bits, so a `u64` keeps its whole range.
* `bool` gets a check box, `String` a text field, an enum of names a combo box.
* A struct of two to four numbers (a vector, a grid position) is one row of drags, and a struct
  of `u8` fields named `r`, `g`, `b` and maybe `a` is a colour: a swatch that opens a picker.
  `#[inspect(tree)]` on the type or the field opens it as a tree instead.
* An `Option` has a check box for `Some`. Ticking it makes a value of the inner type from zeros,
  empty text and collections, `None` and first variants, when one can be made.
* Other structs, tuples, enums with fields, `Vec`, arrays and `Map` open as trees, with a short
  summary beside them: the type, the variant, or how many elements. A collection longer than
  64 shows 64 at a time under a page slider, and an element with a `kind` or `name` field is
  summed up by it (`[3]  Leshy`).
* `#[hide]` leaves a field out; `#[readonly]` shows it greyed, without editing it.
  `inspect_ref` shows a whole value that way.

`inspect_filtered` takes a `TextFilter` too, and shows only the fields whose names pass it,
with the trees that lead to them opened. It looks six levels down and does not look inside
collections longer than a page:

```rust
let filter = imgui::TextFilter::new(); // kept across frames
// each frame:
filter.draw_with_hint("##filter", "filter fields");
imgui::inspect_filtered("world", reflect::of_mut(&mut world), &filter);
```
