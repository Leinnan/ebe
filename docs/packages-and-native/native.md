# Native code

This page shows how a package compiles C, C++ and Objective-C sources and links Rust
libraries and system libraries, all declared in `ebe.toml`. It is for a programmer who
wraps a native library for Ebe. [Calling C](../language/calling-c.md) describes how Ebe
code calls the library's functions.

## Native C and Objective-C builds (`[native]`)

The `[native]` table lets a project, or any path dependency, build native code with the
package. Ebe compiles the sources into a static archive, caches the archive and links it
into every program that uses the package. No separate build system is needed.

A package can list these sources:

- C (`.c`),
- C++ (`.cpp`, `.cc`, `.cxx`),
- Objective-C (`.m`), for macOS and iOS.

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

### Target sections

`[native]` applies to every build. Target sections add settings for some systems:

| Section | Applies to |
|---|---|
| `[native.desktop]` | macOS, Linux and Windows |
| `[native.apple]` | macOS and iOS |
| `[native.macos]`, `[native.linux]`, `[native.windows]` | one desktop system |
| `[native.ios]`, `[native.android]` | one phone system |
| `[native.emscripten]` | the browser |

A build uses the sections of the system it is built for (`--target`), the more general
ones first:

| Built for | Sections, in order |
|---|---|
| macOS | `native`, `native.desktop`, `native.apple`, `native.macos` |
| Linux | `native`, `native.desktop`, `native.linux` |
| Windows | `native`, `native.desktop`, `native.windows` |
| iOS and its simulator | `native`, `native.apple`, `native.ios` |
| Android | `native`, `native.android` |
| the browser | `native`, `native.emscripten` |

A build for the browser or a phone does not use `native.desktop` or the host's section.

## Supported `[native]` fields

Paths are relative to the package's directory, except where a row states another base.

### Compiling

| Field | Purpose |
|---|---|
| `sources` | Source files, listed one by one. |
| `include` | Header search directories (`-I`). |
| `defines` | Preprocessor definitions, `NAME` or `NAME=value`, passed as `-D`. |
| `cflags` | Extra flags for `cc` (`clang` on Windows). A `-std=` flag goes only to sources of its language: `-std=c99` to C, `-std=c++17` to C++. |
| `source_cflags` | A table keyed by exact entries of the effective `sources` list, with flags for those sources. See below. |
| `feature_defines` | A table from feature names to definitions passed as `-D` when that feature is on. See [Features in native code](#features-in-native-code). |
| `feature_defines_off` | The same, for definitions passed when the feature is off. |
| `feature_frameworks` | A table from feature names to frameworks passed as `-framework` when that feature is on. |

`source_cflags` adds flags for single sources. Flags for the same source accumulate from
the common section through the target sections, in the same order as `cflags`. They
follow `cflags` on that source's compile command. A key that is not in `sources` is an
error.

The three `feature_*` tables may also be written in a target section.

### Linking

| Field | Purpose |
|---|---|
| `libs` | System libraries to link (`-l`). |
| `frameworks` | macOS and iOS frameworks to link (`-framework`), in `[native.macos]`, `[native.ios]` or, for frameworks both systems have, `[native.apple]`. |
| `link_args` | Extra arguments for the linker driver, such as `-Wl,..` options. See [Link arguments](#link-arguments-link_args). |

### System libraries and Rust

| Field | Purpose |
|---|---|
| `pkg_config` | System libraries looked up with `pkg-config`, which supplies their header directories and linker arguments. |
| `pkg_config_path` | Directories searched for `.pc` files before the ones `pkg-config` knows. Directories that do not exist are skipped. |
| `pkg_config_hint` | The text of the error when `pkg-config` cannot find the libraries, such as how to install them. |
| `cargo` | A `[native.cargo]` table, or `[native.desktop.cargo]` and so on: a Rust crate built with Cargo as a static library and linked with the package. |

[System libraries through `pkg-config`](#system-libraries-through-pkg-config) and
[Rust libraries through `cargo`](#rust-libraries-through-cargo) describe these fields.

### Browser

| Field | Purpose |
|---|---|
| `threads` | In the program's `[native.emscripten]`: [threads in the browser](shipping.md#threads-in-the-browser). |
| `js_libraries` | JavaScript libraries of a browser build (`emcc --js-library`). Other builds ignore them. |
| `pre_js` | JavaScript that runs before the program's own JavaScript in a browser build (`emcc --pre-js`). Other builds ignore it. |

[Building for the browser](shipping.md#building-for-the-browser) shows both fields.

### Android

These fields belong in `[native.android]`.

| Field | Purpose |
|---|---|
| `java` | Java sources of an Android app: files, and directories taken whole. |
| `activity` | The full name of the Java class that Android starts the app with. `vendor/sdl3` and `vendor/raven` name one. |
| `gradle` | A `[native.android.gradle]` table with settings that only a Gradle build applies. See below. |

`[native.android.gradle]` accepts these keys:

- `java`: Java sources, as `java` above, compiled only by the Gradle project.
- `dependencies`: Maven coordinates, `group:name:version`.
- `repositories`: Maven repositories besides Google's and Maven Central, as URLs or as
  directories relative to the package.

The exported Gradle project (`--export-project`) has these settings. The package that
`ebe` makes by itself goes without them and reports that when it is made. The program then
finds out at run time that the classes are missing.

### iOS

These fields belong in `[native.ios]`.

| Field | Purpose |
|---|---|
| `entry` | The C function an iOS app starts in, instead of `main`. See below. |
| `plist` | A property list whose entries go into the `Info.plist` of an iOS app. |
| `xcframeworks` | Apple xcframeworks to link. See below. |
| `xcframeworks_hint` | The text of the error when an xcframework is missing, such as how to get it. Large SDKs are often downloaded rather than kept in the repository. |

The `entry` function starts the application, which calls `main` once it is running. A
program that uses a package with an `entry` is an app: `ebe bundle` bundles it, and
`ebe run` installs it. A program without one is a program for the shell. `vendor/sdl3` and
`vendor/raven` name an `entry`.

For each xcframework, Ebe picks the slice for the device or the simulator and puts its
headers on the compiler's search path, so `#import <Name/Name.h>` works. It links the
framework, and adds the Swift runtime's directories for frameworks that contain Swift. A
static framework's resource bundles go into the app. A dynamic framework goes into the
app's `Frameworks/` directory and is signed with the app.

## Link arguments (`link_args`)

`link_args` are extra arguments for the linker driver, the C compiler that links the
program. Pass options for the linker itself with the `-Wl,` prefix.

In a browser build the driver is `emcc`, and `link_args` are passed from the project's
directory. Paths in them are therefore relative to the project, not to the package (see
[Building for the browser](shipping.md#building-for-the-browser)).

An example program can add its own `link_args` in `[example.<name>.native]` (see
[Settings for one example](layout.md#settings-for-one-example-examplename)).

## System libraries through `pkg-config`

Some libraries are installed by the system rather than vendored, and their headers sit in
directories that differ from one distribution to the next. GTK is the usual example:

```toml
[native.linux]
pkg_config = ["gtk+-3.0"]
libs = ["m", "dl"]
```

At build time Ebe runs `pkg-config --cflags gtk+-3.0` and passes the output to the C
compiler for every source of the package. It runs `pkg-config --libs gtk+-3.0` and passes
that output to the linker.

The names are those of the `.pc` files that the library's development package installs:
`libgtk-3-dev` on Debian and Ubuntu, `gtk3-devel` on Fedora. A library that is not
installed stops the build with a message that names the package and the library.

`pkg-config` knows only the libraries of the machine that builds. A build for a phone
therefore refuses `pkg_config`. Keep it in the section of the system that has the
libraries.

`pkg_config_path` adds directories for libraries installed where `pkg-config` does not
look, such as Homebrew's keg-only `openssl@3`. `vendor/tls` uses it for OpenSSL. Its
manifest names the `openssl` library, adds Homebrew's directories on macOS, and explains
in its hint how to install OpenSSL on each system:

```toml
[native]
sources = ["native/shim.c"]
pkg_config = ["openssl"]
pkg_config_hint = "install OpenSSL's development files: `brew install openssl@3` on macOS, ..."

[native.macos]
pkg_config_path = ["/opt/homebrew/opt/openssl@3/lib/pkgconfig", "/usr/local/opt/openssl@3/lib/pkgconfig"]
```

`ebe check` and the language server never run `pkg-config`.

The `PKG_CONFIG` environment variable names a program to run instead of `pkg-config`, and
`PKG_CONFIG_PATH` works as usual. A build for the host with the default features runs in
the workspace daemon, which keeps the environment it was started with. After changing
either variable, run `ebe daemon stop`. A build for another target or with other features
runs in a daemon that Ebe replaces when these variables change (see
[Daemons per workspace configuration](../daemon-and-architecture.md#daemons-per-workspace-configuration)).

## Rust libraries through `cargo`

A package can link a Rust crate that exports a C interface, with `#[no_mangle] extern "C"`
functions, as a crate made for C does. `[native.cargo]` names the crate's manifest and its
library:

```toml
[native.desktop.cargo]
manifest = "native/iroh-c-ffi/Cargo.toml"   # relative to the package directory
lib = "iroh_c_ffi"                          # the library cargo makes: libiroh_c_ffi.a
features = []                               # cargo features to turn on
env = []                                    # environment variables the crate reads when built
hint = "iroh is built from Rust source: install Rust from https://rustup.rs"
```

At build time Ebe runs `cargo rustc --lib --release --locked --crate-type staticlib` for
the target the program is built for. It links the resulting archive after the package's C
archive.

The manifest lists no system libraries. A static Rust library needs the libraries that
`rustc` reports for it (`--print native-static-libs`), and Ebe links those.

A `Cargo.lock` must sit next to the crate's manifest. A crate inside a directory that holds
another Cargo workspace needs its own empty `[workspace]` table.

### Building the crate

The build needs Rust: `cargo` from the `PATH`, from `$CARGO` or from `~/.cargo/bin`. The
first build also needs the crate's dependencies from crates.io. A crate as large as iroh
takes minutes to build the first time.

Ebe then reuses the archive until one of these changes: the crate's files, the features,
the Rust toolchain or `RUSTFLAGS`.

Cargo's target directory is `.ebe/build/native/<package>-deps-<id>/cargo-target/` in the
root project. `EBE_CARGO_TARGET_DIR` names a target directory that several projects share.

### Environment variables (`env`)

`env` names the environment variables that the crate reads while it is built, with
`env!`, `option_env!` or in its build script. Typical examples are an address or a key that
a release build is built with and a development build is not.

Cargo receives the whole environment in either case. Naming a variable makes its value
part of the archive's inputs. A build with another value, or with no value, then builds the
crate again instead of reusing the archive.

A build for the host with the default features runs in the workspace daemon, which keeps
the environment it was started with. Run `ebe daemon stop` after changing a variable. A
build for another target or with other features runs in a daemon that Ebe replaces when a
variable in `env` changes.

### Several Rust libraries in one program

A program can link the Rust libraries of several packages. Each archive contains Rust's
standard library, but one toolchain builds them all, so the linker takes each of its
objects once. For that to hold, Ebe builds the crates without link-time optimization
(`CARGO_PROFILE_RELEASE_LTO=false`), whatever their profiles set. Two crates that export the
same C symbol still cannot be linked together.

### Targets for Rust libraries

There is no browser build of a Rust library. Put the table under `[native.desktop]` when
the package also builds for the browser.

For a phone, Cargo cross-compiles:

- `[native.ios.cargo]` builds the crate for `aarch64-apple-ios`, or
  `aarch64-apple-ios-sim` for the simulator.
- `[native.android.cargo]` builds the crate for `aarch64-linux-android`.

The Rust toolchain needs the target's standard library:

```bash
rustup target add aarch64-apple-ios aarch64-apple-ios-sim aarch64-linux-android
```

The build reports a missing target, and `ebe doctor --target` checks for it.

Ebe passes Cargo the settings it uses itself:

- On iOS, the oldest supported system (`IPHONEOS_DEPLOYMENT_TARGET`). `rustc` and the `cc`
  crate find Xcode's SDK.
- On Android, the NDK's compiler and archiver for crates that compile C (`CC_<target>`,
  `CFLAGS_<target>`, `AR_<target>`), the NDK's driver as the linker, and the NDK's headers
  for crates that read C headers with bindgen (`BINDGEN_EXTRA_CLANG_ARGS_<target>`).

The archive is built again when the SDK or NDK, or the oldest supported system, changes.

## Features in native code

A [feature](dependencies.md#features-features) can configure the package's C code.
`[native.feature_defines]` maps a feature to preprocessor definitions that are passed as
`-D` while the feature is on:

```toml
[features]
default = ["x11"]
x11 = []

[native]
sources = ["native/library.c"]

[native.feature_defines]
x11 = ["DRIVER_X11=1"]
```

The feature must be declared in `[features]` of the same package. A project selects it
with `features = ["x11"]` on the dependency, or with `--features library/x11`. That
package's C sources are then compiled with the extra definitions. Without the feature the
definitions are not passed, so a library can be built with only the drivers a program
needs.

`[native.feature_defines_off]` lists definitions that are passed while a feature is off.
It is for macros in the style of SDL, whose presence disables a driver: for example,
`SDL_HIDAPI_DISABLED=1` when `bluetooth` is off.

`[native.feature_frameworks]` maps a feature to frameworks that are passed as `-framework`
only while the feature is on:

```toml
[features]
bluetooth = []                     # opt in with --features sdl3/bluetooth

[native.ios.feature_defines]
bluetooth = ["SDL_JOYSTICK_HIDAPI=1"]

[native.ios.feature_defines_off]
bluetooth = ["SDL_HIDAPI_DISABLED=1"]

[native.ios.feature_frameworks]
bluetooth = ["CoreBluetooth"]
```

All three tables take feature names declared in the same package's `[features]`. All
three can be written in `[native]` or in a target section such as
`[native.linux.feature_defines]`, whose entries extend those of the common table.

A build with different features keeps its own native archive, so switching back reuses
what was compiled before.

## Cached static archives

Ebe compiles each package's native sources into a static archive: a `.a` file, or on
Windows a `.lib` file made with `llvm-lib` unless `AR` names another archiver. The archive
is stored under `.ebe/build/native/` in the root project. Ebe never writes into a
dependency's directory.

The archive's fingerprint covers its C, C++ and Objective-C sources, the headers they
include and the manifest's flags. Ebe rebuilds the archive only when one of those inputs
changes.

The C compiler records the headers it reads, including headers found through `cflags` or
`pkg-config` and the headers those include. A change to any of them invalidates the cached
archive. Ebe does not check the headers of a macOS SDK one by one. The SDK's
`SDKSettings.json` file, which changes when Xcode replaces the SDK, stands for them.

The sources of every package that needs building are compiled side by side in one pool.
The compiler runs in the package's directory, so the directory where `ebe` was started does
not matter.

The daemons of different compiler builds and configurations share these archives. Each
package's directory is locked while its archive is checked and built, so the first daemon
compiles it and the others wait and reuse it.

## Passing structs to C by value

`extern "C"` declarations can take and return scalars, `bool`, pointers, references and
`#[copy]` structs by value. A `#[copy]` struct has the same layout as in C on arm64 and
x86-64, on macOS and Linux:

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

[Calling C](../language/calling-c.md) has the exact C ABI rules and the supported field
types.

## Worked examples

The vendored packages in the Ebe repository show these settings on real libraries. Each
package's README has the details of its bindings.

### Vendored raylib

`vendor/raylib` is raylib 6.2, a C library that Ebe code only calls.

- `vendor/raylib/ebe.toml` lists raylib's unmodified C sources (`rcore.c`, `rshapes.c`,
  `rtextures.c`, `rtext.c`, `rmodels.c`, `raudio.c`). On macOS it adds an Objective-C GLFW
  wrapper (`rglfw_macos.m`) with the Cocoa, OpenGL and CoreAudio frameworks. On Linux it
  links the X11 and GL libraries.
- `src/ffi.ebe`, `structs.ebe` and `enums.ebe` declare all of `raylib.h` and `rlgl.h` under
  their C names: 759 functions, every struct with its C layout, and the enumerations as
  constants.
- These declarations are generated from raylib's own description of its headers
  (`native/api/raylib_api.json` and `rlgl_api.json`) by
  `crates/ebe-engine/tests/raylib_bindings`. A test compares every struct with the C
  compiler's layout from `raylib.h`.
- The other files are safe snake_case functions written in Ebe. They cover the window,
  drawing, input and gamepads, images, textures, render textures and nine-patches, fonts,
  3D, shaders, audio, collisions, and vector, quaternion and matrix math with operators.
  See [`vendor/raylib/README.md`](../../vendor/raylib/README.md).

The first build compiles raylib once into a cached archive. Later builds after an Ebe edit
skip C compilation and only link again.

### Vendored libui

`vendor/libui` binds [libui](https://github.com/andlabs/libui), a native GUI toolkit. Unlike
raylib, libui calls back into Ebe: a button click, a redraw and every cell that a table
shows are C calling an Ebe function.

- `vendor/libui/ebe.toml` lists libui's sources by name. The common C files are in
  `[native]`. The Objective-C files are in `[native.macos]` with the `Foundation` and
  `AppKit` frameworks. The GTK files are in `[native.linux]` with
  `pkg_config = ["gtk+-3.0"]`. The C++ files are in `[native.windows]`, with the Windows
  libraries they use and `link_args` that embed the common controls' manifest in the
  program.
- `src/ffi.ebe` declares the C functions. A callback parameter has a function pointer type,
  as in `fn uiButtonOnClicked(b: *u8, f: fn(*u8, *u8), data: *u8)`. The compiler checks
  that C can call a function of that type.
- The wrappers take closures, as in `button.on_clicked(|| ..)`. The package moves the
  closure to the heap, passes its address as libui's `void *data` argument, and registers a
  named function that calls the closure.
  [C calling Ebe](../language/calling-c.md#c-calling-ebe) describes the pattern.
- An area's drawing functions and a table model's data functions receive no `data`
  argument, only the address of the table of function pointers. That table is the first
  field of a larger heap value that also holds the closures, so the table's address is
  also the closures' address.
- The rest of `vendor/libui/src/` has one file per group of controls. See
  [`vendor/libui/README.md`](../../vendor/libui/README.md).

`vendor/libui/examples/ledger/` is a small expense tracker:

```bash
cd vendor/libui
ebe run --example ledger
```

### Vendored Dear ImGui

[Dear ImGui](https://github.com/ocornut/imgui) is written in C++, and it needs a backend to
open a window and draw. It comes as three packages:

- `vendor/imgui` builds ImGui and the C API that
  [dear_bindings](https://github.com/dearimgui/dear_bindings) generates for it
  (`dcimgui.cpp`), with `cflags = ["-std=c++17", "-fno-exceptions", "-fno-rtti"]`. Programs
  are linked by the C compiler driver, which leaves out the C++ runtime, so the manifest
  names it: `libs = ["c++"]` in `[native.macos]` and `libs = ["stdc++", "m"]` in
  `[native.linux]`.
- `vendor/imgui_raylib` depends on `imgui` and `raylib`, and compiles
  [rlImGui](https://github.com/raylib-extras/rlImGui) against both packages' headers. Its
  include paths point outside the package:
  `include = ["../imgui/native/imgui", "../raylib/native/raylib/src"]`. Its archive is linked
  before theirs, as a dependent package's archive always is.
- `vendor/imgui_glfw` builds GLFW and ImGui's own GLFW and OpenGL 3 backends, and opens its
  own window.

A generator in the compiler's tests writes the declarations in
`vendor/imgui/src/sys/ffi.ebe` from dear_bindings' description of the API
(`dcimgui.json`). A test compiles a C program to check that every struct has the same size,
alignment and field offsets in Ebe as in C. The rest of `vendor/imgui/src/` wraps the
functions with `str` labels, `&mut` values and constants. See
[`vendor/imgui/README.md`](../../vendor/imgui/README.md).

```bash
cd vendor/imgui_glfw          # a file browser, on imgui_glfw
ebe run --example explorer
cd ../imgui_raylib            # a particle fountain with a control panel, on imgui_raylib
ebe run --example particles
```

### Vendored SDL3

[SDL](https://libsdl.org) is the largest vendored library: 250 to 310 C files, depending on
the system, plus Objective-C files on macOS. SDL's own build writes a configuration header
for each system. `vendor/sdl3` builds SDL with `[native]` alone:

- The sources for each system are those of SDL's CMake build, read from its
  `compile_commands.json` on macOS, Linux and Emscripten and from its Visual Studio project
  on Windows. The sources all systems compile are in `[native]`, those the three desktop
  systems share are in `[native.desktop]`, and the rest are in each system's section.
- The configuration headers that CMake wrote are committed, one directory per system. Each
  system's section puts its directory on the include path, as in
  `include = ["native/config/linux"]`, so `#include "SDL_build_config.h"` finds the right
  header.
- The configuration headers leave out the driver and renderer macros that a program may
  choose. `[features]` declares one feature per driver and one for rendering,
  `[native.feature_defines]` lists the definitions each feature adds, and `default` turns
  on all of them. A project that selects some, with `default-features = false` and
  `features = ["video-x11", "render"]` or with `--features sdl3/video-x11,sdl3/render`,
  gets its own C archive for that choice. See
  [`vendor/sdl3/README.md`](../../vendor/sdl3/README.md).
- On Linux, SDL opens X11, Wayland, ALSA, PulseAudio and udev while the program runs. The
  manifest links only `m dl pthread rt`, and the build needs only those libraries' headers.
  Wayland's protocol code, which SDL's build generates with `wayland-scanner`, is committed
  too.
- macOS adds `cflags = ["-fobjc-arc"]` for SDL's Objective-C code, and fifteen frameworks.
- The browser section adds `-sASYNCIFY` to the link, so that a program's `while` loop can
  yield to the page. It also adds a C file of the package that waits for the page's next
  frame when the program presents one.
- iOS shares 52 files and ten frameworks with macOS in `[native.apple]`, and adds UIKit's
  in `[native.ios]`, with the configuration that CMake wrote for iOS. One configuration
  serves both devices and the simulator.
- An iOS app does not start in `main`. `entry = "ebe_ios_entry"` names a function in
  `native/shim/ios.m` that passes `main` to `SDL_RunApp`. A program's `fn main` and its
  loop are therefore the same on a phone. `plist` names SDL's scene delegate for the app's
  `Info.plist`.
- Android has a Java part: SDL's activity and the classes it uses, unmodified from the same
  release, with an `EbeActivity` class over them. `java` and `activity` in
  `[native.android]` name them, and `ebe bundle` compiles them into the app. The program is
  linked as the library the activity loads. `link_args` keeps `JNI_OnLoad`, which Java
  calls and nothing in the program does.

The declarations are generated. A test describes SDL's headers with clang
(`-Xclang -ast-dump=json`, and a C program that prints the value of every constant macro)
into `native/api/sdl3_api.json`. A generator turns that file into `src/sys/ffi.ebe` and
`src/enums.ebe`. `src/sys/ffi.ebe` has about 1,200 functions and every struct. A union
appears as its bytes, and a struct that SDL keeps private appears as a typed handle.
`src/enums.ebe` has the constants without the `SDL_` prefix. Another test compares each
struct's layout in Ebe with its layout in C.

The rest of `vendor/sdl3/src/` wraps windows, the renderer, events, input, gamepads and
audio. `vendor/sdl3_image`, `vendor/sdl3_ttf` (with FreeType) and `vendor/sdl3_mixer` are
built and generated the same way, and their declarations refer to SDL's types as
`sdl3::sys::SDL_Surface`. `vendor/imgui_sdl3` runs Dear ImGui in an SDL window.

```bash
cd vendor/imgui_sdl3     # a drawing program on all of them
ebe run --example sketch
ebe run --example sketch --target wasm32-emscripten   # the same in the browser
ebe run --example sketch --target ios-sim             # and as an app in the iOS simulator
ebe run --example sketch --target android             # and on an Android phone or emulator
```

### Vendored iroh

[iroh](https://iroh.computer) is written in Rust. Its C library,
[`iroh-c-ffi`](https://github.com/n0-computer/iroh-c-ffi), is a crate that exports blocking
C functions over opaque handles.

- `vendor/iroh` contains the crate's sources with its `Cargo.lock`, and builds it with
  `[native.desktop.cargo]` (see [Rust libraries through `cargo`](#rust-libraries-through-cargo)).
- The first build of a project that uses iroh runs Cargo, which downloads iroh's
  dependencies and takes a minute or more. Later builds reuse the archive.
- The manifest names no system libraries. They come from what `rustc` reports for the
  archive.
- The declarations of `iroh::sys` are written by hand from the crate's header, `irohnet.h`.
  Handles are typed pointers (`*sys::Endpoint_t`). The crate's `#[repr(C)]` structs are
  `#[copy]` structs passed by value, so `EndpointAddr_t` goes to `endpoint_connect` whole.
  Result enums are `u8` constants.
- Tests check that every function of the header is declared and that each struct has its
  C layout.
- The safe layer follows the Rust crate's API (`Endpoint::builder().alpn(ALPN).bind()?`,
  `endpoint.connect(addr, ALPN)?`, `iroh::protocol::Router`), with blocking calls instead
  of `async` ones. [`vendor/iroh/README.md`](../../vendor/iroh/README.md) lists what the C
  API leaves out and how the rest maps.

```bash
cd vendor/iroh
ebe run --example echo -- accept                     # prints a ticket
ebe run --example echo -- connect <ticket> "hello"   # from another machine, or another terminal
```

### Vendored wgpu

`vendor/wgpu` is [WebGPU](https://www.w3.org/TR/webgpu/), with two implementations behind
one C interface, `webgpu.h`.

- On the desktop it is [wgpu](https://wgpu.rs), through its C library
  [wgpu-native](https://github.com/gfx-rs/wgpu-native). wgpu-native is a Rust crate built
  with `[native.desktop.cargo]`, as iroh is.
- On phones the same crate is built with `[native.ios.cargo]` and
  `[native.android.cargo]`. It draws with Metal on iOS, and with Vulkan and OpenGL ES on
  Android.
- wgpu cannot be built for Emscripten. In a browser, `webgpu.h` is implemented by the
  browser's own WebGPU, through Dawn's emdawnwebgpu: one C++ file compiled as C++20 in
  `[native.emscripten]`, and four JavaScript libraries that the package lists in
  `js_libraries`.

```toml
[native.desktop.cargo]
manifest = "native/wgpu-native/Cargo.toml"
lib = "wgpu_native"
hint = "the wgpu package is built from Rust source, and its build reads C headers with libclang: ..."

[native.emscripten]
sources = ["native/emdawnwebgpu/webgpu/src/webgpu.cpp"]
include = ["native/emdawnwebgpu/webgpu/include"]
cflags = ["-std=c++20", "-fno-exceptions"]
js_libraries = ["native/emdawnwebgpu/webgpu/src/library_webgpu_enum_tables.js", "..."]
link_args = ["-sASYNCIFY"]
```

The two copies of `webgpu.h` are the same standard at different dates. The declarations
are generated from both headers, in the same way as SDL's declarations. Declarations that both
headers share appear once in `wgpu::sys`. A declaration that only one side has, or that
differs, is declared for its side with `#[cfg(arch = "wasm32")]` or its opposite. Examples
are how a surface is made from a window, and wgpu's extensions in `wgpu.h`.

Two tests guard the bindings. One lists the known differences between the headers and
fails when an update of either side adds one. The other reads wgpu-native's sources for the
functions it leaves unimplemented, which end the program when called, and checks that the
package calls none of them.

WebGPU returns the results of requests through callbacks. In a browser, a callback runs
only after the program has let the page run. The safe layer turns these requests into
ordinary calls, such as `instance.request_adapter(&options)?`, by waiting. On the desktop
the callback has run by the time the C call returns. In a browser the package sleeps
through Emscripten's ASYNCIFY until the callback has run.

The rest of the API follows Rust's wgpu crate.
[`vendor/wgpu/README.md`](../../vendor/wgpu/README.md) lists the mapping, the errors and
what the browser does differently. `vendor/wgpu_sdl3` makes the surface of an SDL window
from the handle that SDL has for it on each system.

```bash
cd vendor/wgpu_sdl3
ebe run --example triangle                              # needs Rust and libclang the first time
ebe run --example triangle --target wasm32-emscripten   # the same in a browser with WebGPU
```

### Vendored Tracy

`vendor/tracy` is the client of the [Tracy profiler](https://github.com/wolfpld/tracy)
0.15.0, a C++ library with a C API (`TracyC.h`).

- The manifest compiles a single file, `TracyClient.cpp`, which includes the rest of the
  client. It does so in `[native.desktop]`, with
  `defines = ["TRACY_ENABLE", "TRACY_NO_CRASH_HANDLER"]`, and links the C++ runtime for each
  system.
- A browser build uses neither the desktop section nor the host's. `[native.emscripten]`
  compiles a C file of empty functions with the same names instead.
- `tracy::ENABLED`, the constant that every wrapper checks, is `false` in the browser
  through `#[cfg(arch = "wasm32")]`.
- `tracy::zone(name)` is `#[track_caller]`, so `caller_location()` returns the file and line
  that Tracy shows for the zone. The `Zone` it returns ends the zone in its `Drop`.
- A null raw-pointer field keeps a `Zone` from being sent to another thread, because Tracy
  ends a zone on the thread that began it.
- Tracy needs some names at a fixed address, for plots and frames. The package interns them
  in a `static` `Mutex<Map<str, usize>>`.

```bash
cd vendor/tracy
ebe run --example demo          # then connect the Tracy 0.15 GUI to it
```
