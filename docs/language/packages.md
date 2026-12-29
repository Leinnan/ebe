# Projects and packages

This chapter covers how the source files of an Ebe project are organized: packages and
groups, imports and visibility, dependencies on other projects and on the packages that
come with the compiler, and C sources built with a package.

## Packages

An Ebe package is a directory of source files. A project looks like this:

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

* Each source directory is a **package**, unless it is a group (see the next item). `src/`
  itself is the root package. All files in a package share one namespace: each file sees
  the items of the other files without imports.
* Below a first-level package, a directory that contains a file named `mod.ebe` is a
  **group**. A group belongs to the package above it. For example,
  `src/game/rules/mod.ebe` makes every Ebe file directly in `src/game/rules/` part of the
  package `game`. To add a subdirectory such as `rules/weapons/` to the same package, give
  it a `mod.ebe` too. A subdirectory without a `mod.ebe` starts a new package, which can
  contain groups as well.
* A `mod.ebe` in `src/`, in a first-level directory such as `src/game/`, or in an example
  root such as `examples/demo/` is an ordinary source file and does not make a group.
* A source tree keeps the same package boundaries when another project uses it as a
  dependency.
* A binary or an example can name its package with an explicit `package` setting. When its
  `main` is in a group, give the path of the package that contains the group.

## Imports and visibility

* Items and struct fields are private to their package unless they are marked `pub`.
* A project whose `src/` has a `fn main` is a program, and no other project can use its `pub`
  items. The compiler therefore [warns about](tests-and-docs.md#code-that-is-not-used) a `pub`
  item that the program does not use. It does not warn about the `pub` items of a library.
* A file imports other packages with `use`. Each import applies to the file that contains
  it. The forms are `use geometry::Point;`, `use geometry::{Point, origin};`,
  `use geometry;` (then write `geometry::origin()`) and `use geometry::Point as P;`.
* Import cycles between packages are an error. The root package cannot be imported.
* `core` is the core library. `Option`, `Result`, `Vec`, `String`, `Map` and the variants
  `Some`, `None`, `Ok` and `Err` are in scope in every file. The packages inside `core` are
  imported explicitly: `use core::io;`, `use core::math::sqrt;`.

## Dependencies

A project can use packages that live outside it. A dependency is either a directory with
its own `ebe.toml` and `src/` tree, declared with `path`, or a vendor package, declared
with `vendor = true`. Vendor packages come with the compiler, and the Ebe repository keeps
them in `vendor/`. `vendor = true` takes the package of that name from the packages
installed with `ebe` (see [Vendor packages](../packages-and-native/dependencies.md#vendor-packages)).

```toml
[package]
name = "flappy"

[dependencies]
raylib = { vendor = true }
geo = { path = "../geo" }
```

* The name on the left is the import root and must match the dependency's
  `[package] name`. The dependency's `src/` is the package `raylib`, and its
  `src/shapes/` is `raylib::shapes`.
* A `path` is relative to the `ebe.toml` that declares it.
* A package can import only the dependencies that its own manifest declares. A dependency
  of a dependency is not visible until you list it yourself, and a dependency never sees
  your project's packages.
* Dependencies are compiled from source with the project. `ebe fmt` never changes them.
  Problems with a dependency's manifest are reported as errors on that `ebe.toml`.

### Vendor packages

These are some of the vendor packages:

| Packages | Use |
|---|---|
| `raylib`; `sdl3` with `sdl3_image`, `sdl3_ttf` and `sdl3_mixer` | Games and media. |
| `ebegine` | 2D and 3D games on WebGPU and SDL3. |
| `box3d`, with `box3d_raylib` | 3D physics. |
| `libui`, `raven` | Native windows and controls. |
| `imgui` | Tools with a Dear ImGui interface. |
| `tls` | Encrypted connections over OpenSSL. |
| `iroh` | Peer-to-peer QUIC connections, dialed by public key. |
| `zstd` | Zstandard compression. |
| `lua` | Sandboxed Lua 5.4 scripts that call the program. |
| `yarn` | Yarn Spinner dialogues. |
| `world`, with `world_imgui` | An entity store with queries and systems. `world_imgui` is an inspector for one. |
| `tracy` | Profiling with the Tracy profiler. |

The `vendor/` directory of the repository holds more, such as the `ebegine` engine and
`wgpu`. The API reference documents each vendor package.

## Lint levels

The `[lints]` table of `ebe.toml` sets the level of each warning in the project's own code to
`allow`, `warn` or `deny`. The keys are warning codes, and an unknown code is an error:

```toml
[lints]
unused-variable = "allow"
unused-result = "deny"
```

A dependency's `[lints]` table has no effect on your project. See
[warnings](tests-and-docs.md#warnings) for the codes, `#[allow]` and `--deny-warnings`.

## Native code in a package

A package can contain C sources. The system C compiler builds them the first time the
project is built. The result is cached under `.ebe/build/native/` and linked into the
executable:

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

* Paths are relative to the package.
* The library is rebuilt when the configuration changes, when a source file changes, or
  when any file next to the sources or under an `include` directory changes.
* `ebe check` and the language server never compile C.

The guide [Packages, dependencies and native C](../packages-and-native.md) covers
packages, dependencies and native builds in more depth.
