# Vendored WebGPU implementations

The package has two, behind one C API (`webgpu.h`): wgpu for the desktop and phones, and the
browser's own WebGPU for the browser, because wgpu cannot be built for Emscripten.

## `wgpu-native/`: the desktop, iOS and Android

wgpu's C library, version 29.0.1.1:

- repository: https://github.com/gfx-rs/wgpu-native
- tag `v29.0.1.1`, commit `6aed50955d934ac36049ba8d002034841633ae02`
- locks `wgpu-core`, `wgpu-hal`, `wgpu-types` and `naga` 29.0.1
- `ffi/webgpu-headers/` is its submodule https://github.com/webgpu-native/webgpu-headers at
  commit `673658bc2bd70ec39fc55ebe6bb0173cf6d0a603`

Copied: `Cargo.toml`, `Cargo.lock`, `build.rs`, `src/`, `ffi/wgpu.h`,
`ffi/webgpu-headers/{webgpu.h,webgpu.yml,LICENSE,README.md}`, `README.md`, `LICENSE.MIT`,
`LICENSE.APACHE`. Left out: the examples, CI files, `CHANGELOG.md`, `Makefile`, the
`meson.build` files, `checks.py`, `deny.toml`, `renovate.json`, what webgpu-headers generates
its header and documentation with, and `rust-toolchain.toml`.

One change, marked `Ebe:` in `src/lib.rs`: a pipeline cache for the device, which `wgpu.h`
has no word for. `WGPUDeviceImpl` keeps an optional `wgpu_core` pipeline cache that
`wgpuDeviceCreateRenderPipeline` and `wgpuDeviceCreateComputePipeline` pass on, and two
functions at the end of the file make it from saved bytes (`wgpuDeviceSetPipelineCacheEbe`)
and read its bytes back (`wgpuDevicePipelineCacheDataEbe`); `src/sys/pipeline_cache.ebe`
declares them. On a new version, carry the change over (search for `Ebe:`), or drop it once
wgpu-native has caches of its own.

A second change, also marked `Ebe:`: each thread has its own stack of error scopes, in
`ErrorSinkRaw`, as in wgpu's Rust API. In wgpu-native 29.0.1.1 one stack is shared, so a
thread that creates objects catches the errors of the others. Drop the change once
wgpu-native keeps them per thread.

A third change, marked `Ebe:` in `src/conv.rs`: the sizes of the memory blocks that buffers and
textures are placed in. wgpu's default, 128 to 256 MiB, costs a program on integrated graphics
tens of milliseconds at startup and again in the frame that needs the next block, because the
driver zeroes all of a block. The device asks for 32 to 128 MiB, and for wgpu's smallest on
Android.

Nothing else is changed. `rust-toolchain.toml` is left out on purpose: it pins a Rust version, and
a program that links the Rust libraries of several packages (this one and `vendor/iroh`, say)
needs them all built by one toolchain, the one on the machine. `Cargo.toml` has a
`[workspace]` table of its own, so cargo does not take the crate for a member of a workspace
in a directory above it.

The build script runs bindgen over the two headers, so building needs libclang beside Rust
(the package's `ebe.toml` says where to get it in its hint).

## `emdawnwebgpu/`: the browser

Dawn's implementation of `webgpu.h` on the browser's WebGPU, for Emscripten:

- releases: https://github.com/google/dawn/releases (`emdawnwebgpu_pkg-<tag>.zip`)
- tag `v20261202.174758`, Dawn at revision `2ec3ed59233cc649f6efafeda966d2215ed59e2c`

Copied from the package: `README.md`, `VERSION.txt`, `webgpu/include/webgpu/webgpu.h`,
`webgpu/src/` (`webgpu.cpp`, the four `library_webgpu*.js`, `webgpu-externs.js`, `LICENSE`).
Left out: `emdawnwebgpu.port.py` (the Emscripten port; the package's `ebe.toml` does what it
does: compiles `webgpu.cpp` as C++20 without exceptions and links the four JavaScript
libraries in its order), the C++ bindings `webgpu_cpp/`, and `webgpu_glfw.h`. Nothing is
changed.

Its README calls building the sources outside the port unsupported. It was checked with
Emscripten 4.0.10; a newer Dawn may ask for a newer Emscripten.

## `api/`: what the bindings are generated from

`api/wgpu_api.json` describes wgpu-native's `webgpu.h` and `wgpu.h`, and
`api/wgpu_web_api.json` emdawnwebgpu's `webgpu.h`. `src/sys/ffi.ebe` and `src/enums.ebe` are
generated from the two: what both headers declare alike is declared once, and what one has,
or what differs, is declared for the desktop or for the browser (`#[cfg]`).

## Updating

Update either side on its own; the C API is the same standard, at different dates.

1. Copy the files listed above from the new tag (wgpu-native) or the new package
   (emdawnwebgpu) over the old ones. Do not copy `rust-toolchain.toml`.
2. Describe the headers anew, on macOS with clang:
   `EBE_DUMP_WGPU_API=1 cargo test -p ebe-engine --test wgpu dump_api -- --ignored`.
3. Regenerate the bindings: `UPDATE_EXPECT=1 cargo test -p ebe-engine --test wgpu`.
4. `cargo test -p ebe-engine --test wgpu` then says what the two headers now declare
   differently (`the_two_sets_of_headers_differ_where_they_are_known_to`): look at each, see
   that the package's code uses the right one on each side, and update the list in the test.
   The same run checks that every function of the headers is declared and that the structs
   are laid out as in C.
5. `cargo test -p ebe-engine --test wgpu -- --ignored` builds wgpu-native and runs the
   package; `just test-web wgpu` runs it in a browser.
6. Read wgpu-native's `src/unimplemented.rs` and the `unimplemented!` calls in `src/lib.rs`:
   the package's code must not call those functions, and `src/sys/sys.ebe` lists them.
7. Update the versions and commits in `ebe.toml`, in `src/sys/sys.ebe`, in the `title` of
   `crates/ebe-engine/tests/wgpu.rs` and here.
