# What vendor/raven builds, and how it was made

## `raven`

`LICENSE`, `NOTICE`, `THIRD_PARTY.md`, `include/`, `src/`, `third_party/` and `web/` of the
release archive of Raven 0.3.1 (oscar-soirey/Raven, tag `v0.3.1`, commit
`d9090971176214cc7b2dd43fbc825a6be2de5b7a`, 2026-11-28), unmodified: they were written out
of the tagged tree with `git archive v0.3.1` and unpacked here, so the bytes are Raven's.
Left out: the examples, the tests, the tools, the documentation, the CMake build and the
packaging scripts. The Vulkan shader headers Raven generates are already in
`src/render/vulkan/generated/`, so building needs no `glslangValidator`.

## `vulkan`

The Vulkan headers Raven's CMake downloads when it finds no Vulkan SDK
(`RAVEN_FETCH_VULKAN_HEADERS`): the C headers of Khronos Vulkan-Headers 1.3.290 (tag
`vulkan-sdk-1.3.290.0`, commit `b379292b2ab6df5771ba9870d53cf8b2c9295daf`), under
`include/vulkan/` and `include/vk_video/`, with the release's `LICENSE.md` and `LICENSES/`.
Apache-2.0 OR MIT.

Only the headers are needed: `src/render/vulkan/vk_loader.c` opens the Vulkan library when
the program runs, and the Linux, macOS and Windows packages therefore say
`RAVEN_BACKEND_VULKAN_ENABLED` without linking `libvulkan`. The Windows C library has no
`dlopen`: Raven's Windows Vulkan loader uses `LoadLibrary`, which the Windows build links
from `kernel32`.

## `android`

`android_native_app_glue.c` and `android_native_app_glue.h` are the Android NDK's glue
(NDK 29.0.13846066, `sources/android/native_app_glue/`), Apache-2.0, unmodified, with the
`NOTICE` that directory carries. Raven's Android window system is a `NativeActivity`, and
the glue is the small C layer between it and `android_main`; `[native.android]` compiles both
files and links them into the app.

## `shim`

The package's own code, not Raven's.

- `shim/ios.m` and `shim/ios.plist` are where an iOS app starts: UIKit does not call a
  program's `main`, so the package is linked with `ebe_ios_entry` as the place an app starts
  (`entry` in `[native.ios]`). That entry starts `UIApplicationMain`, and the scene delegate
  it names in the property list calls the program's `main` once the scene is connected. The
  program starts Raven and builds its windows (`raven::run` returns at once on iOS); a
  `CADisplayLink` then calls `Rwait_frame` for each frame, and the process ends when Raven
  says its last window closed. The entry shuts Raven down before exiting. Raven pauses the
  display link while it has nothing to draw.
  The property list is merged into the app's `Info.plist` by `ebe bundle`, under the
  project's own (`plist` in `[metadata.ios]`). A program outside an app (a test, or a tool
  started with `simctl spawn`) has no scene to connect: the entry calls `main` at once.
- `shim/android.c` is where an Android app's program starts: `NativeActivity` loads
  `libmain.so` and the NDK glue calls `android_main` on a thread of its own. It gives Raven
  the `android_app` (`Randroid_set_app`), which Raven needs before `Rinit`, and calls the
  program's `main`, which builds the windows and runs the frames. When `main` returns the
  activity is finished and the process ends: Android would otherwise keep the process and
  start the activity in it again with the statics of a program that is over. What the
  program prints is a pipe whose other end goes to the system's log, a line at a time,
  under the tag `ebe` (`ebe run` shows it). The activity loads `libmain.so` by default;
  nothing has to name it in the manifest.

  The two entry points the system finds by name, `ANativeActivity_onCreate` (the glue's)
  and `android_main`, are kept in the link with `-Wl,-u` (`link_args` in
  `[native.android]`).

## `ebe.toml`'s sources

Raven's CMake compiles the files of `src/` that a system uses: the common C files of
`core`, `platform` (the portable half), `render`, `resources`, `widget`, `widgets`, `xml`
and `script`, plus `web/src/`; then the window system's files; then the renderer's. The lists
in `ebe.toml` are those groups, in CMake's order, with these choices:

- `[native]` lists the platform-independent sources, including the null platform and
  renderer. Each target adds its own platform and renderer. Native targets also compile
  the optional `web/src/` sources from upstream.
- macOS: Cocoa (`cocoa_platform.m`, `cocoa_print.m`, `cocoa_spell.m`, the WebKit view) and
  Metal, with Vulkan too, as Raven's default build has both.
- Linux: X11, Wayland, AT-SPI, the status notifier and the Unix spell checker, with Vulkan.
  X11 is the window system the library is built against (`pkg_config = ["x11"]`); Wayland's
  libraries are opened while the program runs. The Vulkan library is opened at run time too.
- Windows: Win32, UI Automation, taskbar, spell checker, file transfer, the embedded WebView
  and Vulkan. `-DINITGUID` on `win32_uia.c` instantiates the interface GUIDs its providers use.
- iOS: UIKit (the window system and the services), the WebKit view, Metal and Vulkan. The
  Objective-C files Raven writes for automatic reference counting are compiled with
  `-fobjc-arc` in `[native.*.source_cflags]`; Cocoa's own files use manual retain/release.
- Android: the NativeActivity platform and Vulkan, with the NDK glue.
- The browser: the Emscripten platform, its services and accessibility, and the WebGL 2
  backend. `cflags` narrows the common C standard to `-std=gnu11` there, because Emscripten's
  `EM_ASM` macros compile only with extensions; `link_args` asks Emscripten for WebGL 2 and
  memory that grows with the document. Raven's browser loop is an animation-frame loop, so a
  program's `raven::run` starts it, ends the program's stack with
  `emscripten_exit_with_live_runtime` and never returns (Raven shuts down when its last
  window closes).

The defines are the ones Raven's CMake sets for each target (`RAVEN_PLATFORM_*`,
`RAVEN_BACKEND_*_ENABLED`, `_DARWIN_C_SOURCE`, `_WIN32_WINNT`/`WINVER` on Windows, the
Emscripten feature macros), and `RVN_VERSION_STRING="0.3.1"`. `RAVEN_WITH_STB_IMAGE` and
`RAVEN_WITH_SVG` enable image decoding with stb_image and nanosvg. `image_decode.c` retains
Raven's per-source sanitizer setting for the integer JPEG transform, and
`win32_manipulation.c` is compiled for Windows 8, which the SDK needs before it declares
Direct Manipulation. The manifest lists the libraries
and frameworks Raven links on each system.

## `api`

`api/raven_api.json` describes Raven's `Raven.h` for the generator of `src/sys/ffi.ebe` and
`src/enums.ebe` (`crates/ebe-engine/tests/c_bindings`). It is written by

```sh
EBE_DUMP_RAVEN_API=1 cargo test -p ebe-engine --test raven dump_api -- --ignored
```

on macOS: `clang -Xclang -ast-dump=json` gives the functions, structs, unions, enumerations
and typedefs whose names start with `R`, with the first paragraph of their documentation, and
a C program compiled against the headers prints the value of every enumeration constant and
of every object-like macro that is a constant. `raven_android.h` and `raven_emscripten.h`
are declared by hand for their respective targets in `src/sys/sys.ebe`.
