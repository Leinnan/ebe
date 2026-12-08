# What vendor/sdl3 builds, and how it was made

## `SDL`

`LICENSE.txt`, `REVISION.txt`, `include/` and `src/` of the release archive
`SDL3-3.4.20.tar.gz` (libsdl-org/SDL, tag `release-3.4.20`, commit
`f00dc919ca35b9756316e86c4777392de442f9b2`), unmodified. Left out: the tests, the examples,
the Visual Studio and Xcode projects, the documentation and the build scripts. Of the
Android project only the Java sources are here, under `android/` (below).

## `config`

SDL's build writes a configuration header for the system it builds on; these are those
headers, made with SDL's CMake build and committed:

| Directory | System | How |
|---|---|---|
| `macos/` | macOS | CMake on macOS |
| `linux/` | Linux | CMake in a Debian trixie container (below) |
| `emscripten/` | the browser | `emcmake cmake` with the Emscripten SDK, `-DSDL_PTHREADS=OFF` |
| `ios/` | iPhone, iPad and the simulator | CMake on macOS for iOS (below) |
| `android/` | Android on arm64 | CMake with the Android NDK's toolchain file (below) |
| `revision/SDL3/` | all | `SDL_revision.h`, which CMake writes for every system |

Windows uses SDL's own `include/build_config/SDL_build_config_windows.h`, which its Visual
Studio project builds with. In `macos/` and `linux/` the `SDL_DISABLE_SSE..`, `AVX..`, `MMX`
and `NEON` lines are commented out, so that SDL picks its vector code from what the compiler
targets and one header serves x86-64 and arm64; the rest is as CMake wrote it (comparing the
headers of an arm64 and an x86-64 configuration shows no other difference).

`linux/wayland-generated-protocols/` is what `wayland-scanner` made of SDL's Wayland
protocols while building; the Linux build compiles its `.c` files and includes its headers.

The common options were `-DSDL_SHARED=OFF -DSDL_STATIC=ON -DSDL_TESTS=OFF -DSDL_EXAMPLES=OFF
-DSDL_TEST_LIBRARY=OFF -DCMAKE_EXPORT_COMPILE_COMMANDS=ON`. On Linux,
`tools/configure_linux.sh` runs in `debian:trixie` with the SDL sources at `/sdl` and an output
directory at `/out`:

```sh
docker run --rm -v "$PWD/SDL3-3.4.20:/sdl:ro" -v "$PWD/out:/out" \
    -v "$PWD/vendor/sdl3/native/tools:/scripts:ro" debian:trixie /scripts/configure_linux.sh
```

For iOS, on a Mac with Xcode:

```sh
cmake -S SDL3-3.4.20 -B ios -G "Unix Makefiles" -DCMAKE_SYSTEM_NAME=iOS \
    -DCMAKE_OSX_SYSROOT=iphoneos -DCMAKE_OSX_ARCHITECTURES=arm64 \
    -DCMAKE_OSX_DEPLOYMENT_TARGET=16.0 -DSDL_CAMERA=OFF  # and the common options
```

`-DCMAKE_OSX_SYSROOT=iphonesimulator` writes the same header and the same list of sources,
so one configuration serves the devices and the simulator. The iOS configuration disables
the camera subsystem so linking SDL for windowing or audio does not introduce camera
capture API references that can trigger an App Store camera purpose-string requirement.

For Android, with the NDK (29 here):

```sh
cmake -S SDL3-3.4.20 -B android -G "Unix Makefiles" \
    -DCMAKE_TOOLCHAIN_FILE=$ANDROID_NDK_ROOT/build/cmake/android.toolchain.cmake \
    -DANDROID_ABI=arm64-v8a -DANDROID_PLATFORM=android-28  # and the common options
```

The Linux script turns X11 and Wayland (without libdecor), ALSA, PulseAudio and udev on, each loaded
while the program runs, and D-Bus, IBus, PipeWire, JACK, sndio, OSS, KMS/DRM, liburing and
libusb off.

## `android`

`android/java/org/libsdl/app/` is `android-project/app/src/main/java/org/libsdl/app/` of the
same release archive, unmodified: the Java half of SDL on Android (`SDLActivity` and what
it uses), which calls into the C half and is called by it, so the two must be of one
release. `android/java/org/ebe/app/EbeActivity.java` is the package's own: SDL's activity
with the program as the one library it loads, the arguments `ebe run` passes, and the
directories a program keeps its files in. `[native.android]` names the directory in `java`
and the class in `activity`, and `ebe bundle` compiles them into the app.

## `ebe.toml`'s sources

`tools/sources.py` prints the sources of each section of `ebe.toml` from the
`compile_commands.json` the macOS, Linux, Emscripten, iOS and Android configurations write
and from the `ClCompile` items of `VisualC/SDL/SDL.vcxproj`:

```sh
python3 vendor/sdl3/native/tools/sources.py macos/compile_commands.json \
    out/build/compile_commands.json emscripten/compile_commands.json \
    SDL3-3.4.20/VisualC/SDL/SDL.vcxproj ios/compile_commands.json \
    android/compile_commands.json
```

Files every system compiles go in `[native]`, those the three desktops share in
`[native.desktop]`, those macOS and iOS share in `[native.apple]`, the rest in each system's
section. The includes and defines are those
CMake passes (`SDL_BUILD_*_VERSION`, `SDL_STATIC_LIB`, `USING_GENERATED_CONFIG_H` where a
generated header is used); `src/video/khronos`, which CMake adds with `-idirafter`, is the
last `-I`. The frameworks and libraries are those of the `sdl3.pc` CMake writes.

`shim/web.c` is the package's own: in the browser, `Renderer::present` waits through it for
the page's next frame.

`shim/ios.m` is the package's own too. An iOS app starts in UIKit's run loop and not in
`main`, so programs that use this package are linked with `ebe_ios_entry` as the place they
start (`-Wl,-e,_ebe_ios_entry` in `[native.ios]`). It hands `main` to `SDL_RunApp`, which
starts the application and calls `main` once it has launched, and ends the process when
`main` returns. A program outside an app bundle (a test in the simulator) has no application
to start: there the shim calls `main` at once.

`shim/android.c` is where the program of an Android app starts (`EbeActivity` names its
function, and the link keeps it and SDL's `JNI_OnLoad` with `-Wl,-u`). It makes standard
output and standard error a terminal whose other end is copied to the system's log under
the tag `ebe`, runs `main` on a thread with a stack of 8 MiB, and when `main` returns
finishes the activity, runs what the program registered to run at exit and ends the
process. Not with `exit`: that would also end the system's libraries under the threads of
the app that still use them.

It also has the two functions behind `sdl3::hold_native_window()` and
`release_native_window()`, which take and give back the lock SDL keeps over the window's
native window (`Android_LockActivityMutex`, a function of SDL's sources and not of its API:
look at it again when SDL is updated). Two more are of the same kind: the listing of the
top directory of the files packed in the app (`Android_JNI_EnumerateAssetDirectory`, behind
`sdl3::list_dir("")`), and the stopping of every sound device as SDL does it for an app it
holds off the screen (`AAUDIO_PauseDevices`, `OPENSLES_PauseDevices` and their opposites,
behind `sdl3::pause_audio_off_screen`).

## `api`

`api/sdl3_api.json` describes SDL's headers for the generator of `src/sys/ffi.ebe` and
`src/enums.ebe` (`crates/ebe-engine/tests/c_bindings`). It is written by

```sh
EBE_DUMP_SDL_API=1 cargo test -p ebe-engine --test sdl3 dump_api -- --ignored
```

on macOS: `clang -Xclang -ast-dump=json` gives the functions, structs, unions, enumerations
and typedefs whose names start with `SDL_`, with the first paragraph of their documentation,
and a C program compiled against the headers prints the value of every enumeration constant
and of every object-like macro that is a constant (`clang -dM -E` lists them). The same run
describes SDL_image, SDL_ttf and SDL_mixer for their packages.

## Updating SDL

1. Replace `SDL/` with the new release's `LICENSE.txt`, `REVISION.txt`, `include/` and `src/`.
2. Make the configurations anew as above, copy each `SDL_build_config.h` (and
   `SDL_revision.h` and Linux's `wayland-generated-protocols/`) into `config/`, and comment out
   the vector lines again. Replace `android/java/org/libsdl/app/` with the new release's.
   Then take the `SDL_*_DRIVER_*` and `SDL_VIDEO_RENDER_*`/`SDL_VIDEO_OPENGL*` defines back out
   of each header: they are the features in `ebe.toml`'s `[native.feature_defines]` and its
   target sections, so leaving them in the header would make a feature unable to turn a driver
   or a renderer off. On iOS take `SDL_JOYSTICK_HIDAPI` and `SDL_HIDAPI_DISABLED` out too: they
   belong to the opt-in `bluetooth` feature's `[native.ios.feature_defines]` and
   `[native.ios.feature_defines_off]` (with CoreBluetooth in `feature_frameworks`), so a build
   need neither link nor import CoreBluetooth. Windows' copy is
   `config/windows/SDL_build_config.h`, made from SDL's own `build_config/` header.
3. Print the sources with `tools/sources.py` and replace the lists in `ebe.toml`, with the
   version in `[package]` and the `SDL_BUILD_*_VERSION` defines. Add any new drivers to
   `[features]` and `default` with their defines in step 2's sections.
4. Describe the headers anew (`dump_api`), regenerate the declarations
   (`UPDATE_EXPECT=1 cargo test -p ebe-engine --test sdl3`), and run
   `cargo test -p ebe-engine --test sdl3 -- --include-ignored`; fix the safe functions that
   no longer type-check.
