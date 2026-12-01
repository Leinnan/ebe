# Projects and packages

```
hello/
  ebe.toml            [package] name = "hello"
  src/
    main.ebe          root package, contains `fn main`
    geometry/
      point.ebe       package `geometry`
      shapes.ebe      same package: shares one namespace with point.ebe
```

* Every directory under `src/` is a **package**. All files in a directory see each other's
  items without imports.
* Items and struct fields are private to their package unless marked `pub`.
* Other packages are imported per file: `use geometry::Point;`, `use geometry::{Point, origin};`,
  `use geometry;` (then `geometry::origin()`), `use geometry::Point as P;`.
* Import cycles between packages are an error. The root package cannot be imported.
* `core` is the standard library. `Option`, `Result`, `Vec`, `String`, `Map` and the variants
  `Some`, `None`, `Ok`, `Err` are always in scope. Sub-packages are imported explicitly:
  `use core::io;`, `use core::math::sqrt;`.

## Dependencies

A project can use packages that live outside it. A dependency is a directory with its own
`ebe.toml` and `src/` tree, declared by path:

```toml
[package]
name = "flappy"

[dependencies]
raylib = { path = "../../vendor/raylib" }
```

* The name on the left is the import root and must match the dependency's `[package] name`.
  Its `src/` is the package `raylib`, and `src/shapes/` is `raylib::shapes`.
* Paths are relative to the `ebe.toml` that declares them.
* A package can only import what its own manifest declares: a dependency of a dependency is
  not visible until you list it yourself, and a dependency never sees your project's packages.
* Dependencies are compiled from source with the project and are never touched by `ebe fmt`.
  Problems with a manifest are reported as errors on that `ebe.toml`.

`vendor/` in the Ebe repository holds packages maintained alongside the compiler:
`vendor/raylib` and `vendor/sdl3` (with `sdl3_image`, `sdl3_ttf` and `sdl3_mixer`) for games
and media, `vendor/box3d` (with `box3d_raylib`) for 3D physics, `vendor/libui` for native
windows and controls, `vendor/imgui` for tools, `vendor/tls` for encrypted connections
over OpenSSL, and `vendor/iroh` for peer-to-peer QUIC connections dialled by public key.

## Native code in a package

A package can carry C sources. They are compiled with the system C compiler the first time
the project is built, cached under `.ebe/build/native/`, and linked into the executable:

```toml
[native]
sources = ["native/shim.c"]        # .c, or .m for Objective-C
include = ["native/include"]       # header search directories
defines = ["USE_FAST_PATH", "LEVEL=2"]
cflags = ["-std=c99"]
libs = ["m"]                       # system libraries to link
frameworks = []                    # macOS frameworks to link
pkg_config = []                    # system libraries found with pkg-config

[native.macos]                     # added on macOS; [native.linux] likewise
frameworks = ["Cocoa"]
```

Paths are relative to the package. The library is rebuilt when the configuration, a source
file, or any file next to the sources or under an `include` directory changes. `ebe check` and
the language server never compile C.
