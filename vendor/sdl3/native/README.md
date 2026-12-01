# What vendor/sdl3 builds, and how it was made

## `SDL`

`LICENSE.txt`, `REVISION.txt`, `include/` and `src/` of the release archive
`SDL3-3.4.20.tar.gz` (libsdl-org/SDL, tag `release-3.4.20`, commit
`f00dc919ca35b9756316e86c4777392de442f9b2`), unmodified. Left out: the tests, the examples,
the Visual Studio and Xcode projects, the Android project, the documentation and the build
scripts.

## `config`

SDL's build writes a configuration header for the system it builds on; these are those
headers, made with SDL's CMake build and committed:

| Directory | System | How |
|---|---|---|
| `macos/` | macOS | CMake on macOS |
| `linux/` | Linux | CMake in a Debian trixie container (below) |
| `emscripten/` | the browser | `emcmake cmake` with the Emscripten SDK, `-DSDL_PTHREADS=OFF` |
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

It turns X11 and Wayland (without libdecor), ALSA, PulseAudio and udev on, each loaded
while the program runs, and D-Bus, IBus, PipeWire, JACK, sndio, OSS, KMS/DRM, liburing and
libusb off.

## `ebe.toml`'s sources

`tools/sources.py` prints the sources of each section of `ebe.toml` from the
`compile_commands.json` the macOS, Linux and Emscripten configurations write and from the
`ClCompile` items of `VisualC/SDL/SDL.vcxproj`:

```sh
python3 vendor/sdl3/native/tools/sources.py macos/compile_commands.json \
    out/build/compile_commands.json emscripten/compile_commands.json \
    SDL3-3.4.20/VisualC/SDL/SDL.vcxproj
```

Files every system compiles go in `[native]`, those the three desktops share in
`[native.desktop]`, the rest in each system's section. The includes and defines are those
CMake passes (`SDL_BUILD_*_VERSION`, `SDL_STATIC_LIB`, `USING_GENERATED_CONFIG_H` where a
generated header is used); `src/video/khronos`, which CMake adds with `-idirafter`, is the
last `-I`. The frameworks and libraries are those of the `sdl3.pc` CMake writes.

`shim/web.c` is the package's own: in the browser, `Renderer::present` waits through it for
the page's next frame.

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
   the vector lines again.
3. Print the sources with `tools/sources.py` and replace the lists in `ebe.toml`, with the
   version in `[package]` and the `SDL_BUILD_*_VERSION` defines.
4. Describe the headers anew (`dump_api`), regenerate the declarations
   (`UPDATE_EXPECT=1 cargo test -p ebe-engine --test sdl3`), and run
   `cargo test -p ebe-engine --test sdl3 -- --include-ignored`; fix the safe functions that
   no longer type-check.
