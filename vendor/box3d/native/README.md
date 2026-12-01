# What vendor/box3d builds, and how it was made

## `box3d`

`LICENSE`, `include/box3d/` and the C sources of `src/` (with the `.inl` files they include)
of erincatto/box3d at commit `c49bcc63b0a4adabab43042cdcafd6cf9d5cedf3` on `main`
(2026-11-30, "fix wayland display scale"), which is Box3D 0.1.0 and the fixes after it,
unmodified. Left out: `src/CMakeLists.txt`, `box3d.natvis` and `box3d.pc.in`, and the
samples, benchmarks, tests, documentation and data. Upstream calls this alpha software.

`ebe.toml` compiles every `src/*.c`, in single precision (`BOX3D_DOUBLE_PRECISION` would
rename `b3CreateWorld` and change `b3Pos`), with the flags its CMake build gives them:
`-std=gnu17` and `-ffp-contract=off`, so that results do not depend on the platform. The SIMD
code is chosen as Box3D's own build chooses it: SSE2 or NEON from what the compiler targets,
and AVX2 at run time, `wide8.c` turning it on per function with `#pragma` (clang and GCC;
Windows builds with clang too).

To update, copy the same files of a newer commit over these, list any new `.c` file in
`ebe.toml` (a test checks the list), describe the headers again and regenerate (see
`api/README.md`).

## `shim/inline.c`

Box3D's headers define about 130 functions inline (`b3Add`, `b3MulTransforms`,
`b3GetHullVertices`, ...), which the compiled library has no symbol for. This file, which the
binding generator writes, defines `ebe_b3Add` and so on, each calling the inline function;
`src/sys/ffi.ebe` binds them under the C names with `#[link_name]`.

## `api`

`box3d_api.json`, the description of the headers that the bindings are generated from.
