# Project layout

This page shows how the files of an Ebe project are arranged and how one project builds
several programs, example programs and shared libraries. It is for a programmer setting up
a project. [Projects, packages and dependencies](../packages-and-native.md) defines the
terms.

## Package layout

An Ebe project is a directory that contains an `ebe.toml` manifest and a `src/` directory:

```text
app/
├── ebe.toml
└── src/
    ├── main.ebe          # root package (contains fn main)
    └── geometry/
        ├── point.ebe     # package `geometry`
        └── shapes.ebe    # shares one namespace with point.ebe
```

- The `name` in the manifest's `[package]` table must be a single file name. Ebe uses it as
  the name of the executable.
- `[package]` accepts `name`, `version` and `description`. An unknown key, or an unknown
  table such as a misspelled `[dependecies]`, is an error at its line, and the error
  suggests the closest known name.
- Every directory under `src/` is a package. The exception is a directory below a
  first-level package that contains `mod.ebe`. That directory is a group, and its files
  belong to the package above it (see [Projects and packages](../language/packages.md)).
- All `.ebe` files in the same package see each other's items without imports.
- Items and struct fields are private to their package unless they are marked `pub`.
- A file imports another package with `use`: `use geometry;`, `use geometry::Point;`,
  `use geometry::{Point, origin};` or `use geometry::Point as P;`.
- An import cycle between packages is a compile error. No package can import the root
  package.

## Several programs (`[bin]`)

By default a project builds one program. Its `fn main` is in the root package, and the
program has the project's name. Each `[bin.<name>]` table adds another program, built as
`<name>`. Its `package` key names a package under `src/` whose `fn main` starts that
program:

```toml
[package]
name = "game"

[bin.editor]
package = "tools/editor"     # src/tools/editor/, which has a `fn main`
```

- `ebe build` builds every program, here `.ebe/build/game` and `.ebe/build/editor`.
  `ebe build --bin editor` builds only `editor`.
- `ebe run` runs the root package's program, or the only program the project has.
  `ebe run --bin editor` runs the program named `editor`.
- A `[bin.<name>]` table without `package` renames the root package's program.
- The root package is a program only when it has a `fn main`, or when the project declares
  no other program.
- No package can import a program's package. Put code that several programs share in a
  separate package, which every program can import.
- `ebe test` runs the tests of every package, including the programs' packages.

## Examples (`[example]`)

A package's example programs live in an `examples/` directory beside `src/`. Ebe finds
them without a declaration, as Cargo does.

```text
imgui/
  ebe.toml
  src/
  examples/
    hello.ebe              # the example `hello`: one file with a `fn main`
    explorer/              # the example `explorer`: a directory, its own top package
      main.ebe
      panels/panels.ebe    # a package of the example, `use panels;`
      assets/font.ttf
```

`ebe check`, `ebe fmt` and the editor include the examples with the package. `ebe build`
and `ebe run` of the package's own program leave them out, so a broken example does not
stop that build.

- `ebe run --example hello` builds and runs one example.
- `ebe build --example hello` builds one example and `ebe build --examples` builds all of
  them, into `.ebe/build/examples/`.
- `--example` also works with `ebe watch`, `ebe bundle` and every `--target`.
- An example that is a directory runs with that directory as its working directory, so it
  opens `assets/font.ttf` by that relative path. An example that is a single file runs in
  the directory where `ebe` was started.
- `ebe test` builds every example after the tests. If an example's main file ends in an
  `// Output:` comment, as a doc example can, `ebe test` also runs the example and compares
  its standard output with that comment.
- In VS Code, a **Run example** link appears above an example's `fn main`.

### Examples in the documentation

`ebe doc` lists a package's examples on the package's page. Each entry shows the first
paragraph of the `//!` comment at the top of the example's main file, and the command that
runs the example.

Each example also gets its own page, `examples/<name>.html`. The page shows the whole
comment, every file of the example and what the example prints. The names that the files
import link to their pages.

Search finds examples by name. `ebe doc show examples::hello` prints one example, and
`ebe doc show imgui::examples::hello` prints an example of the dependency `imgui`. A doc
comment that shows a region of an example file links to that example's page.

### What an example can import

An example sees only the package's `pub` items, as a program that depends on the package
would. It may also use the package's dev-dependencies (see
[Dev-dependencies](dependencies.md#dev-dependencies-dev-dependencies)).

- An example imports the package by the package's name, such as `use imgui;` or
  `use imgui::table::Table;`. It cannot import the package's inner packages by their own
  names: `use table;` is an error in an example.
- An example's own packages are found from the example's directory. `use panels;` in
  `explorer/main.ebe` imports `explorer/panels/`.
- Nothing imports an example: neither the package's code nor another example.

### Settings for one example (`[example.<name>]`)

An `[example.<name>]` table holds the settings that one example needs beyond the defaults.
It has the same shape as `[bin.<name>]`:

```toml
[example.mcp-counter-bridge]
package = "mcp-counter/bridge"     # starts at vendor/mcp/examples/counter/bridge/, not the top package

[example.mcp-counter-bridge.metadata]
name = "Counter bridge"            # over [metadata], as [bin.<name>.metadata] is

[example.web-demo.native.emscripten]
link_args = ["-sASYNCIFY"]         # what [native.<target>] takes, for this example only
```

| Key | Meaning |
|---|---|
| `package` | The package inside `examples/` whose `fn main` starts the example. Its first path segment is the example's directory. Without `package`, the example starts in its top package. |
| `metadata` | A `[metadata]` layer, with sections for each target, laid over the package's `[metadata]`. |
| `native` | A `[native]` table, with the same target sections, added to the package's own `[native]` in a build of this example. |

The `metadata` layer works as described in
[Application metadata](shipping.md#application-metadata-metadata). An example is a
separate app, so it does not take the package's `id`. Unless the example's own layer sets
an `id`, the example's id is the package's id followed by the example's name:

- `dev.example.engine.cube` for the example `cube` of a package with the id
  `dev.example.engine`.
- `ebegine.cube` for a package named `ebegine` without an `id`.
- `com.example.ebegine.cube` on Android for that same package.

`ebe bundle --example cube` puts the program at the top of its app under the example's
name. An exported Xcode or Gradle project has a target or module with that name.

An example's `native` table accepts only `libs`, `frameworks`, `link_args`, `js_libraries`
and `pre_js`, because an example cannot have its own C sources.

An example and the package's tests link the `[native]` libraries of the package's
dev-dependencies. The package's own program does not.

Paths in these tables are relative to the package's directory, as everywhere in
`ebe.toml`. An example is built with its package as the project, so paths in `link_args`,
which are passed from the project's directory, start there too. For an example in
`examples/flappy/`:

- `icon = "examples/flappy/assets/icon.png"` sets the example's icon.
- `link_args = ["--preload-file", "examples/flappy/assets@assets"]` puts the example's files
  into its web page, where the program opens them as `assets/...`.
- `resources = ["examples/flappy/assets"]` puts the directory into a bundle or a phone's
  app, under its own name `assets`.

An unknown key is an error. The name of an example must be a single file name.

## Shared libraries (`[lib]`)

A project can build a dynamic library, a static library, or both for programs in other
languages. The library exports the `#[export]` functions of the project's root package
(see [Calling C](../language/calling-c.md#exporting-a-function-by-name)):

```toml
[package]
name = "shapes"

[lib]
kind = ["dynamic", "static"]   # "dynamic", "static", or both
name = "shapes"                # the package's name when not given
header = "include/shapes.h"    # optional C header copied by `ebe bundle`
exports = []                   # optional extra C symbols kept global in static archives
```

`ebe build` writes the libraries to `.ebe/build/`, with the project's native archives
linked in:

| System | Dynamic file | Static file |
| --- | --- | --- |
| macOS and iOS | `libshapes.dylib` (`@rpath/libshapes.dylib`) | `libshapes.a` |
| Linux and Android | `libshapes.so` (soname `libshapes.so`) | `libshapes.a` |
| Windows | `shapes.dll` | `shapes.lib` |

When `kind` includes `"static"`, Ebe performs a partial link on Unix targets to keep only
the `#[export]` symbols, `exports`, and non-`core` native archive symbols global before
archiving. On Windows, object files are packed directly into the static `.lib` archive.
`core` subpackages that contain C files compile them only when the program imports that
subpackage.

A root package that has a `fn main` is also built as a program.

The library contains its own copy of the core library. A program that loads it shares no
statics with it, so the library buffers its standard output separately from the program. Do
not pass values whose layout only Ebe knows, such as a `String` or a `Vec`, between the
library and the program. Pass numbers and pointers to plain C data.

An Ebe program loads a dynamic library with `core::dylib::Library`. A C program links with
`-L.ebe/build -lshapes`.

### Bundling libraries

`ebe bundle` packages `[lib]` outputs into a platform layout inside `.ebe/bundle/`:

| Target | Output |
| --- | --- |
| macOS, `ios`, `ios-sim` | `<name>.xcframework` in `apple/`, with one slice for each target bundled |
| `android` | `jniLibs/arm64-v8a/lib<name>.so` (and `include/<header>` when configured) |
| Windows | `<name>/` holding the `.dll`, `.lib`, and optional header |
| Linux | `lib/` and optional `include/<header>` |

The three Apple targets share one xcframework, `.ebe/bundle/apple/<profile>/<name>.xcframework`.
Each run of `ebe bundle` replaces the slice for its target and keeps the other slices, so run it
for each target after you change the library. Delete the xcframework to start again. A slice holds
the archive and, for a library with a `header`, the directory `Headers/<module>/` with the header
and `module.modulemap`, where `<module>` is the library name with every other character replaced
by `_`. Swift imports the library by that name.

When a project defines helper `[bin]` tools alongside `[lib]`, `ebe bundle` for `ios`,
`ios-sim`, and `android` bundles the library and skips those helper binaries.
