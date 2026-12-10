# Projects and packages

```
hello/
  ebe.toml            [package] name = "hello"
  src/
    main.ebe          root package, contains `fn main`
    geometry/
      point.ebe       package `geometry`
      shapes.ebe      same package: shares one namespace with point.ebe
    game/
      plugin.ebe      package `game`
      rules/
        mod.ebe       a group: the files below are `game`'s too
        damage.ebe    package `game`, not `game/rules`
        weapons/
          mod.ebe     groups nest
          dagger.ebe  package `game`
```

* Each unmarked source directory is a **package**. All files in the package share a
  namespace and see each other's items without imports.
* Below a first-level package, a directory containing `mod.ebe` is a **group** and belongs to
  the package above it. For example, `src/game/rules/mod.ebe` makes every Ebe file directly
  in `src/game/rules/` part of `game`. Mark a subdirectory such as `rules/weapons/` to
  join it to the same package. An unmarked subdirectory starts its own package and can
  have groups of its own.
* A `mod.ebe` in `src/`, in a first-level directory such as `src/game/`, or in an
  example root such as `examples/demo/` is an ordinary source file. The same source tree
  keeps its package boundaries when another project uses it as a dependency.
* For a binary or example with an explicit `package` setting, use the enclosing package
  path if its `main` is in a group.
* Items and struct fields are private to their package unless marked `pub`.
* Other packages are imported per file: `use geometry::Point;`, `use geometry::{Point, origin};`,
  `use geometry;` (then `geometry::origin()`), `use geometry::Point as P;`.
* Import cycles between packages are an error. The root package cannot be imported.
* `core` is the standard library. `Option`, `Result`, `Vec`, `String`, `Map` and the variants
  `Some`, `None`, `Ok`, `Err` are always in scope. Sub-packages are imported explicitly:
  `use core::io;`, `use core::math::sqrt;`.

## Dependencies

A project can use packages that live outside it. A dependency is a directory with its own
`ebe.toml` and `src/` tree, declared by path, or one of the packages that come with the
compiler, declared with `vendor = true`:

```toml
[package]
name = "flappy"

[dependencies]
raylib = { vendor = true }
geo = { path = "../geo" }
```

* The name on the left is the import root and must match the dependency's `[package] name`.
  Its `src/` is the package `raylib`, and `src/shapes/` is `raylib::shapes`.
* Paths are relative to the `ebe.toml` that declares them.
* `vendor = true` takes the package of that name from those installed with `ebe`.
* A package can only import what its own manifest declares: a dependency of a dependency is
  not visible until you list it yourself, and a dependency never sees your project's packages.
* Dependencies are compiled from source with the project and are never touched by `ebe fmt`.
  Problems with a manifest are reported as errors on that `ebe.toml`.

`name = { vendor = true }` names one of the packages that come with the compiler, which the
Ebe repository keeps in `vendor/` (see
[Vendor packages](../packages-and-native.md#vendor-packages)):
`vendor/raylib` and `vendor/sdl3` (with `sdl3_image`, `sdl3_ttf` and `sdl3_mixer`) for games
and media, `vendor/gamekit` and `vendor/engine3d` for games on raylib, `vendor/box3d` (with
`box3d_raylib`) for 3D physics, `vendor/libui` and `vendor/raven` for native windows and
controls, `vendor/imgui` for tools, `vendor/tls` for encrypted connections over OpenSSL,
`vendor/iroh` for peer-to-peer
QUIC connections dialled by public key, `vendor/zstd` for Zstandard compression, `vendor/lua`
for sandboxed Lua 5.4 scripts that call the program, `vendor/yarn` for Yarn Spinner dialogues,
`vendor/world` for an entity store with queries and systems (with `world_imgui`, an
inspector over one), and `vendor/tracy` for
profiling with the Tracy profiler.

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
