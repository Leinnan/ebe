# Packages, Dependencies & Native C

Organise multi-package projects, import local or vendored dependencies, compile C/Objective-C libraries directly from `ebe.toml`, and pass structs across the C ABI by value.

## Package layout

An Ebe project is any directory containing an `ebe.toml` manifest and a `src/` tree:

```text
app/
├── ebe.toml
└── src/
    ├── main.ebe          # root package (contains fn main)
    └── geometry/
        ├── point.ebe     # package `geometry`
        └── shapes.ebe    # shares one namespace with point.ebe
```

- The manifest package name must be a single file name. Ebe uses it for the executable.
- Every directory under `src/` is a **package**. All `.ebe` files in the same directory see each other's items without imports.
- Items and struct fields are private to their package unless marked `pub`.
- Other packages are imported per file: `use geometry;`, `use geometry::Point;`, `use geometry::{Point, origin};`, or `use geometry::Point as P;`.
- Import cycles between packages are rejected at compile time. The root package cannot be imported.

## Several programs (`[bin]`)

A project builds the program whose `fn main` is in its root package, named after the
package. It can build more: each `[bin.<name>]` table names a package under `src/` whose
`main` is another program, built as `<name>`:

```toml
[package]
name = "game"

[bin.editor]
package = "tools/editor"     # src/tools/editor/, which has a `fn main`
```

- `ebe build` builds every program (`.ebe/build/game` and `.ebe/build/editor`);
  `ebe build --bin editor` only that one. `ebe run` runs the root package's program, or the
  only one there is; `ebe run --bin editor` the one named.
- A `[bin.<name>]` without `package` is the root package's program: it renames it. The root
  package is a program only when it has a `main`, or when no other program is declared.
- A program's package cannot be imported by another package: what programs share goes in
  a package of its own, which every program can use. `ebe test` runs the tests of every
  package, the programs' included.

## Shared libraries (`[lib]`)

A project can be a library that programs in other languages load, made of its root package's
`#[export]` functions (see [*Calling C*](language/calling-c.md#exporting-a-function-by-name)):

```toml
[package]
name = "shapes"

[lib]
kind = "dynamic"     # a shared library
name = "shapes"      # the package's name when not given
```

- `ebe build` makes `.ebe/build/libshapes.dylib` on macOS (install name
  `@rpath/libshapes.dylib`), `libshapes.so` on Linux (soname `libshapes.so`) and
  `shapes.dll` on Windows, with the native archives of the project in it. A root package
  with a `main` is built as a program as well.
- The library has a copy of the core library of its own: a program that loads it shares no
  statics with it (its standard output is buffered apart, say), and values whose layout
  only Ebe knows (a `String`, a `Vec`) should not cross between them; pass numbers and
  pointers to plain C data.
- `core::dylib::Library` loads a library from an Ebe program; C links with
  `-L.ebe/build -lshapes`.

## Application metadata (`[metadata]`)

`[metadata]` says what a program is called and looks like to the system it runs on. It is
where `ebe bundle` and the build take the icon, the name and the version from, and what a
program reads about itself through `core::app`:

```toml
[metadata]
name = "Rouge Push"                # the name people see; the program's name when not given
id = "dev.example.rougepush"       # bundle id, desktop entry, Wayland app id; letters, digits, `.`, `-`
version = "0.3.0"                  # the package's version when not given
description = "A tiny roguelike"
copyright = "(c) 2026 Someone"
icon = "assets/icon.png"           # one square PNG of 256 pixels or more; 1024 is best
categories = ["Game"]              # of the Linux desktop entry
resources = ["assets"]             # what `ebe bundle` copies beside the program
windows_subsystem = "gui"          # "console" (the default) or "gui": no console window on Windows

[metadata.emscripten]
icon = "assets/icon-web.png"       # in the browser only

[bin.editor.metadata]              # the program `editor` (see `[bin]`)
name = "Rouge Push Editor"
icon = "assets/editor.png"
```

- **Layers.** What applies to a program is, from the least to the most specific:
  `[metadata]`, `[metadata.desktop]` (macOS, Linux and Windows), `[metadata.<macos|linux|windows|emscripten>]`,
  then the same under `[bin.<name>.metadata]`. Like `[native]`, a browser build takes
  neither `desktop` nor the host's section. A field set in a more specific layer replaces
  the one below, lists included: they are not joined.
- **Paths** are relative to `ebe.toml`. Every layer is checked, for every system: an icon
  that is missing, not a PNG, not square or smaller than 256 pixels is an error in
  `ebe.toml`.
- **The icon** is made into the sizes each system wants from the one PNG (scaled down, never
  up), kept in `.ebe/build/app/`.
- **In the browser** the page of each program is titled with its name and has its icon
  as a favicon (`<program>-icon.png` beside it, 192 pixels), from the `emscripten` layers.
- **At run time** `core::app::name()`, `id()`, `version()` and `icon_png()` (the icon at 256
  pixels, for a window) tell each program what its own metadata says.
- **On Windows** `ebe build` puts the icon (16 to 256 pixels) and a version resource (name,
  description, version, copyright, the file name) into each program's `.exe`, written by
  Ebe and handed to the linker, so no resource compiler is needed. Explorer shows them; the
  icon is the group `GLFW_ICON`, which the windows of `vendor/raylib`, `vendor/sdl3`,
  GLFW and `vendor/libui` pick up by themselves. `windows_subsystem = "gui"` starts the
  program without a console window (what it prints goes nowhere). A `CC` that names a GNU
  compiler leaves the resources out, with a note.

### The icon on windows

A window shows an icon only when the program gives it one at run time (on macOS the Dock
shows it, since windows have none of their own). The vendored libraries do it from
`[metadata]` with one call each:

```ebe
raylib::init_window(800, 450, "Gap Hopper");
raylib::use_app_icon();                     // or raylib::set_window_icon_png(png)

sdl3::use_app_metadata().unwrap();          // before sdl3::init: name, version, id
let window = Window::new("Sketch", 800, 600, 0).unwrap();
window.use_app_icon().unwrap();             // or window.set_icon_png(png)
```

They scale the icon down to 128 pixels for a window (X11 takes a window's icon in one
request, which a larger one does not fit in). On Wayland a window has no icon of its own:
the desktop entry named after the program's `id`, as `ebe bundle` writes, gives it one, and
`sdl3::use_app_metadata` makes `id` the window's app id. `examples/flappy` does all of this.

### `ebe bundle`

`ebe bundle` builds the programs (`--release`, `--bin` and `--target` as for `ebe build`) and
lays each out the way its system installs programs, under `.ebe/bundle/<system>/<profile>/`:

| System | What it makes |
|---|---|
| macOS | `The Game.app` for each program: `Contents/MacOS/<program>`, `Info.plist` (name, id, version, copyright), the icon as `Resources/<program>.icns`, the resources in `Resources/`. Signed for this machine with `codesign -s -` when it is there. |
| Linux | One tree for the project, to copy into `~/.local` or `/usr`: `bin/<program>`, `share/applications/<id>.desktop` (with `Terminal=true` unless `windows_subsystem = "gui"`), the icon at 16 to 512 pixels in `share/icons/hicolor/`, the resources in `share/<program>/`. |
| Windows | One directory with each `.exe`, which carries its icon already, and the resources beside it. |
| Browser | One directory for each program: the page as `index.html`, its `.js`, `.wasm` and `.data`, and the icon. |

`core::app::resource_dir()` is where a program finds its resources wherever it runs: in
`Contents/Resources` of its application, in `share/<program>` of the Linux tree, beside the
executable otherwise, and in the project's directory under `ebe run`, so
`resource_dir().join("assets/font.ttf")` works before and after bundling.

## Path dependencies

Declare local or vendored package dependencies under `[dependencies]` in `ebe.toml`. Paths are resolved relative to the manifest that declares them:

```toml
[package]
name = "game"
version = "0.1.0"

[dependencies]
geo = { path = "deps/geo" }
raylib = { path = "vendor/raylib" }
```

Import items from a dependency using its declared name (and any sub-packages under its `src/` tree):

```ebe
use geo;
use geo::Point;
use geo::shapes::corner;

fn main() {
    let p = Point { x: 3, y: -4 };
    println("{} {}", p.manhattan(), corner(2));
}
```

Dependency boundaries are strict:

- **Non-transitive:** If `app` depends on `outer` and `outer` depends on `inner`, `app` cannot `use inner;` unless `app` also declares `inner` in its own `[dependencies]`.
- **Encapsulated:** Private items inside a dependency remain private to that dependency, and a dependency cannot import packages from the root project.
- **Diagnostics:** Errors inside a dependency point directly at the dependency's source files and spans.

## Git dependencies

A dependency can come from a git repository instead of a directory. It names a branch, a
tag or a commit (`rev`), or none for the repository's default branch, and `dir` when the
package is not at the top of the repository:

```toml
[dependencies]
json5 = { git = "https://github.com/someone/ebe-json5", tag = "v1.2.0" }
widgets = { git = "https://github.com/someone/ui", branch = "main", dir = "packages/widgets" }
pinned = { git = "https://github.com/someone/pinned", rev = "3f2c1a9b" }
```

- **Fetching:** `ebe build`, `run`, `check`, `test` and `doc` fetch what is missing first,
  through the `git` command, into `$EBE_HOME/git` (`~/.ebe/git`): one bare repository for
  each address, and one checkout for each commit, shared by every project. `ebe fetch` does
  only that. The daemon and the editor never fetch: a dependency that is not fetched yet is
  an error in `ebe.toml` that says to run `ebe fetch`, and the editor picks the dependency
  up once it is.
- **`ebe.lock`:** the commit each git dependency was resolved to is written to `ebe.lock`
  next to `ebe.toml`, with a hash of its files. Commit it: every build uses those commits,
  also when the branch has moved on, until the dependency's entry in `ebe.toml` changes or
  the lock file is deleted. Git dependencies of dependencies are pinned in the project's
  lock file too.
- **`--offline`** uses only what was fetched before and fails when something is missing;
  **`--locked`** fails when `ebe.lock` would have to change (for CI).
- Git asks for a password only when `ebe` runs in a terminal; under an editor it is told not
  to. A path dependency inside a git dependency is relative to its checkout.

## Native C & Objective-C builds (`[native]`)

The C compiler records the headers it reads, including transitive headers found through
`cflags` or `pkg-config`. Changes to those headers invalidate the cached archive. The headers of a macOS SDK are not checked one by one: the SDK's `SDKSettings.json`, which changes when Xcode replaces the SDK, stands for them.

A project or any path dependency can bundle C (`.c`), C++ (`.cpp`, `.cc`, `.cxx`) and, on macOS, Objective-C (`.m`) sources directly in `ebe.toml` under `[native]`, with host-specific additions under `[native.macos]`, `[native.linux]` and `[native.windows]`, additions for all three under `[native.desktop]`, and those for the browser under `[native.emscripten]` (a browser build takes neither the desktop nor the host's section):

```toml
[package]
name = "app"

[native]
sources = ["native/calc.c"]
include = ["native/include"]
defines = ["OFFSET=100"]
cflags = ["-std=c99"]

[native.macos]
sources = ["native/platform_macos.m"]
frameworks = ["OpenGL", "Cocoa", "IOKit"]

[native.linux]
sources = ["native/platform_linux.c"]
libs = ["GL", "m", "pthread", "X11"]
```

### Building for the browser

`ebe build --target wasm32-emscripten` (and `ebe run --target wasm32-emscripten`, which
serves the page on `http://127.0.0.1:8080`; `-- --port N --no-open` change that) compiles
the program to WebAssembly with the LLVM backend and links it with
[Emscripten](https://emscripten.org): the result is `.ebe/web/<profile>/<name>.html` with its
`.js` and `.wasm` (and `.data`, when files are preloaded). It needs the Emscripten SDK:
`emcc` on the `PATH` (`source emsdk_env.sh`), or `EMSDK` pointing at the SDK, or `EMCC` and
`EMAR` naming the tools. The C sources of the packages are compiled with `emcc` and their
`[native.emscripten]` sections apply; `link_args` there are passed to `emcc`, from the
project's directory:

```toml
[native.emscripten]
link_args = ["--preload-file", "assets"]   # files the program opens, under `assets/`
```

`EBE_EMCC_FLAGS` adds flags to every browser link. A browser build keeps its own cache in
`.ebe/web/`, native archives included, and does not use the daemon. Threads, processes,
sockets, signals, terminals and `io::Poller` are not available in the browser;
`vendor/raylib`, `vendor/sdl3` and the packages built on them are (both draw with WebGL).

### Supported `[native]` fields

| Field | Purpose |
|---|---|
| `sources` | C (`.c`), C++ (`.cpp`, `.cc`, `.cxx`) and, on macOS, Objective-C (`.m`) source files relative to the package directory, listed one by one. |
| `include` | Header search directories (`-I`), relative to the package directory. |
| `defines` | Preprocessor definitions (`NAME` or `NAME=value`, passed as `-D`). |
| `cflags` | Extra flags forwarded to `cc` (`clang` on Windows). A `-std=` flag is given only to sources of its language: `-std=c99` to C, `-std=c++17` to C++. |
| `link_args` | Extra arguments for the linker driver, such as `-Wl,..` options. |
| `libs` | System libraries to link (`-l`). |
| `frameworks` | macOS frameworks to link (`-framework`, typically in `[native.macos]`). |
| `pkg_config` | System libraries looked up with `pkg-config`, which supplies their header directories and linker arguments. |
| `pkg_config_path` | Directories searched for `.pc` files before those `pkg-config` knows, for libraries installed where it does not look, such as Homebrew's keg-only `openssl@3`. Relative paths are relative to the package directory; directories that do not exist are skipped. |
| `pkg_config_hint` | What the error says when `pkg-config` cannot find the libraries: how to install them. |
| `cargo` | A table, `[native.cargo]` (or `[native.desktop.cargo]` and so on): a Rust crate built with `cargo` as a static library and linked with the package. See below. |

### System libraries through `pkg-config`

Some libraries are installed by the system rather than vendored, and their headers sit in
directories that differ from one distribution to the next. GTK is the usual example:

```toml
[native.linux]
pkg_config = ["gtk+-3.0"]
libs = ["m", "dl"]
```

At build time Ebe runs `pkg-config --cflags gtk+-3.0` and passes the answer to the C compiler
for every source of the package, and `pkg-config --libs gtk+-3.0` and passes that to the
linker. The names are those of the `.pc` files the library's development package installs
(`libgtk-3-dev` on Debian and Ubuntu, `gtk3-devel` on Fedora). A library that is not
installed stops the build with a message that names the package and the library.

`vendor/tls` uses this for OpenSSL: its manifest names the `openssl` library, adds
Homebrew's keg-only `openssl@3` to the search path on macOS, and says in its hint how to
install it on each system:

```toml
[native]
sources = ["native/shim.c"]
pkg_config = ["openssl"]
pkg_config_hint = "install OpenSSL's development files: `brew install openssl@3` on macOS, ..."

[native.macos]
pkg_config_path = ["/opt/homebrew/opt/openssl@3/lib/pkgconfig", "/usr/local/opt/openssl@3/lib/pkgconfig"]
```

`ebe check` and the language server never run `pkg-config`. The `PKG_CONFIG` environment
variable names another program to run in its place, and `PKG_CONFIG_PATH` works as usual.
Builds run in the workspace daemon, which keeps the environment it was started with: after
changing either variable, run `ebe daemon stop`.

### Rust libraries through `cargo`

A package can link a Rust crate that exports a C interface (`#[no_mangle] extern "C"`
functions, as a crate made for C does). `[native.cargo]` names the crate's manifest and its
library:

```toml
[native.desktop.cargo]
manifest = "native/iroh-c-ffi/Cargo.toml"   # relative to the package directory
lib = "iroh_c_ffi"                          # the library cargo makes: libiroh_c_ffi.a
features = []                               # cargo features to turn on
hint = "iroh is built from Rust source: install Rust from https://rustup.rs"
```

At build time Ebe runs `cargo rustc --lib --release --locked --crate-type staticlib` for the
host's target and links the archive after the package's C archive. The system libraries a
static Rust library needs are those `rustc` reports for it (`--print native-static-libs`), so
the manifest lists none. A `Cargo.lock` must sit next to the crate's manifest, and a crate
inside a directory that holds another Cargo workspace needs an empty `[workspace]` table of
its own.

- The build needs Rust (`cargo`, from the `PATH`, `$CARGO` or `~/.cargo/bin`) and, the first
  time, the crate's dependencies from crates.io. A crate as big as iroh takes minutes to
  build the first time. The archive is then reused until the crate's files, the features,
  the Rust toolchain or `RUSTFLAGS` change.
- cargo's target directory is `.ebe/build/native/<package>-deps-<id>/cargo-target/` in the
  root project. `EBE_CARGO_TARGET_DIR` names one that several projects share.
- One program links at most one Rust library: each would bring its own copy of Rust's
  standard library.
- There is no browser build of a Rust library, so put the table under `[native.desktop]`
  when the package also builds for the browser.

### Cached static archives

Ebe compiles each package's native sources into a static archive (`.a`; on Windows a `.lib`, made with `llvm-lib` unless `AR` names another archiver) stored under `.ebe/build/native/` in the root project (never mutating dependency directories). The archive is fingerprinted from its C/ObjC sources, included headers, and manifest flags, and is only rebuilt when one of those inputs changes. The sources of every package that needs building are compiled side by side in one pool, and the compiler runs in the package's directory, so where `ebe` was started does not matter. The daemons of different builds of `ebe` share these archives: each package's directory is locked while its archive is checked and built, so the first daemon compiles it and the others wait and reuse it.

## Passing structs to C by value

`extern "C"` declarations can take and return scalars, `bool`, pointers, references, and **by-value `#[copy]` structs** laid out identically to C on `arm64` and `x86-64` (macOS and Linux):

```ebe
#[copy]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

#[copy]
pub struct Vector2 {
    pub x: f32,
    pub y: f32,
}

extern "C" {
    fn DrawCircleV(center: Vector2, radius: f32, color: Color);
}
```

See the [Calling C section of the Language Reference](language/calling-c.md) for the exact C ABI rules and supported field shapes.

## Real-world example: vendored `raylib`

The repository ships a complete vendored `raylib` 6.2 package in `vendor/raylib/`:

- `vendor/raylib/ebe.toml` lists the unmodified C sources (`rcore.c`, `rshapes.c`, `rtextures.c`, `rtext.c`, `rmodels.c`, `raudio.c`), macOS Objective-C GLFW wrapper (`rglfw_macos.m`) with Cocoa/OpenGL/CoreAudio frameworks, and Linux X11/GL libraries.
- `vendor/raylib/src/ffi.ebe`, `structs.ebe` and `enums.ebe` declare all of `raylib.h` and `rlgl.h` under their C names (759 functions, every struct laid out as in C, the enumerations as constants). They are generated from `native/api/raylib_api.json` and `rlgl_api.json`, raylib's own description of its headers, by `crates/ebe-engine/tests/raylib_bindings`; a test compares every struct with what the C compiler makes of `raylib.h`.
- The other files are safe snake_case functions over them: the window, drawing, input and gamepads, images, textures, render textures and nine-patches, fonts, 3D (cameras, shapes, billboards, meshes, materials, models), shaders, audio, collisions, and vector, quaternion and matrix math with operators, written in Ebe. See [`vendor/raylib/README.md`](../vendor/raylib/README.md).
- The first build compiles `raylib` once into a cached archive; every subsequent Ebe edit skips C compilation and relinks instantly.

## Real-world example: vendored `libui`

`vendor/libui/` binds [libui](https://github.com/andlabs/libui), a native GUI toolkit, and
`examples/ledger/` is a small expense tracker written with it. Where raylib is only ever
called, libui calls back: a button click, a redraw and every cell a table shows are C calling
an Ebe function.

- `vendor/libui/ebe.toml` lists libui's sources by name: the common C files, the Objective-C
  ones under `[native.macos]` with the `Foundation` and `AppKit` frameworks, the GTK ones
  under `[native.linux]` with `pkg_config = ["gtk+-3.0"]`, and the C++ ones under
  `[native.windows]`, with the Windows libraries they use and `link_args` that embed the
  common controls' manifest in the program.
- `vendor/libui/src/ffi.ebe` declares the C functions. A callback parameter is written as a
  function pointer type, `fn uiButtonOnClicked(b: *u8, f: fn(*u8, *u8), data: *u8)`, and the
  compiler checks that C can call a function of that type.
- The wrappers take closures: `button.on_clicked(|| ..)`. The package moves the closure to
  the heap, passes its address as libui's `void *data`, and registers a named function that
  calls it. [C calling Ebe](language/calling-c.md#c-calling-ebe) describes the pattern.
- An area's drawing functions and a table model's data functions get no `data` argument,
  only the address of the table of function pointers. That table is the first field of a
  larger heap value which also holds the closures, so its address is theirs too.
- The rest of `vendor/libui/src/` is one file per group of controls; see
  [`vendor/libui/README.md`](../vendor/libui/README.md).

```bash
cd examples/ledger
ebe run
```

## Real-world example: vendored Dear ImGui

[Dear ImGui](https://github.com/ocornut/imgui) is C++, and it needs a backend to open a window
and draw. It comes as three packages:

- `vendor/imgui` builds ImGui and the C API that
  [dear_bindings](https://github.com/dearimgui/dear_bindings) generates for it (`dcimgui.cpp`),
  with `cflags = ["-std=c++17", "-fno-exceptions", "-fno-rtti"]`. Programs are linked by the
  C compiler driver, which leaves the C++ runtime out, so the manifest names it:
  `libs = ["c++"]` under `[native.macos]`, `libs = ["stdc++", "m"]` under `[native.linux]`.
- `vendor/imgui_raylib` depends on `imgui` and `raylib` and compiles
  [rlImGui](https://github.com/raylib-extras/rlImGui) against both of their headers, with
  include paths that leave the package: `include = ["../imgui/native/imgui",
  "../raylib/native/raylib/src"]`. Its archive is linked before theirs, as a dependent's
  always is.
- `vendor/imgui_glfw` builds GLFW and ImGui's own GLFW and OpenGL 3 backends, and gives a
  program a window of its own.

The declarations in `vendor/imgui/src/sys/ffi.ebe` are not written by hand: a generator in
the compiler's tests reads dear_bindings' description of the API (`dcimgui.json`) and writes
every function, struct and enumeration, and a test compiles a C program to check that every
struct has the size, alignment and field offsets in Ebe that it has in C. The rest of
`vendor/imgui/src/` wraps the functions programs use with `str` labels, `&mut` values and
constants; see [`vendor/imgui/README.md`](../vendor/imgui/README.md).

```bash
cd examples/explorer     # a file browser, on imgui_glfw
ebe run
cd ../particles          # a particle fountain with a control panel, on imgui_raylib
ebe run
```

## Real-world example: vendored SDL 3

[SDL](https://libsdl.org) is the largest of the vendored libraries: 250 to 310 C (and, on macOS,
Objective-C) files depending on the system, with a configuration header SDL's own build
writes for each system. `vendor/sdl3` builds it with nothing but `[native]`:

- The sources each system compiles are those of SDL's CMake build, read from its
  `compile_commands.json` on macOS, Linux and Emscripten and from its Visual Studio project
  on Windows. What all systems compile is in `[native]`, what the three desktops share in
  `[native.desktop]`, the rest in each system's section.
- The configuration headers CMake wrote are committed, one directory per system, and each
  system's section puts its directory on the include path (`include =
  ["native/config/linux"]`), so `#include "SDL_build_config.h"` finds the right one.
- On Linux SDL opens X11, Wayland, ALSA, PulseAudio and udev while the program runs, so the
  manifest links only `m dl pthread rt` and building needs only their headers; Wayland's
  protocol code, which SDL's build generates with `wayland-scanner`, is committed too.
- macOS adds `cflags = ["-fobjc-arc"]` for SDL's Objective-C and fifteen frameworks.
- The browser section adds `-sASYNCIFY` to the link, so that a program's `while` loop can
  give the page its turn, and a C file of the package's own that waits for the page's next
  frame when the program presents one.

The declarations are generated: a test describes SDL's headers with clang
(`-Xclang -ast-dump=json`, and a C program that prints the value of every constant macro)
into `native/api/sdl3_api.json`, and a generator turns that into `src/sys/ffi.ebe` (1200-odd
functions and every struct, a union as its bytes, a struct SDL keeps to itself as a typed
handle) and `src/enums.ebe` (the constants without `SDL_`). Another test compares every
struct's layout in Ebe with C's. The rest of `vendor/sdl3/src/` wraps windows, the renderer,
events, input, gamepads and audio; see [`vendor/sdl3/README.md`](../vendor/sdl3/README.md).
`vendor/sdl3_image`, `vendor/sdl3_ttf` (with FreeType) and `vendor/sdl3_mixer` are built and
generated the same way, their declarations naming SDL's types as `sdl3::sys::SDL_Surface`, and
`vendor/imgui_sdl3` runs Dear ImGui in an SDL window.

```bash
cd examples/sketch       # a drawing program on all of them
ebe run
ebe run --target wasm32-emscripten   # the same in the browser
```

## Real-world example: vendored iroh

[iroh](https://iroh.computer) is written in Rust; its C library,
[`iroh-c-ffi`](https://github.com/n0-computer/iroh-c-ffi), is a crate that exports blocking C
functions over opaque handles. `vendor/iroh` carries the crate's sources with its
`Cargo.lock` and builds it with `[native.desktop.cargo]` (see *Rust libraries through
`cargo`* above): the first build of a project that uses it runs cargo, which fetches iroh's
dependencies and takes a minute or more, and later builds reuse the archive. The system
libraries come from what `rustc` reports for the archive, so the manifest names none.

The declarations of `iroh::sys` are written by hand from the crate's header, `irohnet.h`:
handles are typed pointers (`*sys::Endpoint_t`), the crate's `#[repr(C)]` structs are
`#[copy]` structs passed by value (`EndpointAddr_t` goes to `endpoint_connect` whole), and
result enums are `u8` constants. Tests check that every function of the header is declared
and that each struct is laid out as C lays it out. The safe layer takes the shape of the Rust
crate (`Endpoint::builder().alpn(ALPN).bind()?`, `endpoint.connect(addr, ALPN)?`,
`iroh::protocol::Router`) with blocking calls in place of `async` ones; what the C API leaves
out, and how the rest maps, is in [`vendor/iroh/README.md`](../vendor/iroh/README.md).

```bash
cd examples/iroh-echo
ebe run -- accept                     # prints a ticket
ebe run -- connect <ticket> "hello"   # from another machine, or another terminal
```
