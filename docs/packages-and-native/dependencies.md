# Dependencies, features and profiles

This page shows how a project declares the packages it uses, how a package offers optional
parts through features, and how profiles set optimization and checks for each build. It is
for a programmer adding a library to a project or publishing one.
[Projects, packages and dependencies](../packages-and-native.md) defines the terms.

## Path dependencies

A dependency is declared under `[dependencies]` in `ebe.toml`. A `path` is relative to the
`ebe.toml` that declares it:

```toml
[package]
name = "game"
version = "0.1.0"

[dependencies]
geo = { path = "deps/geo" }
raylib = { vendor = true }
```

Code imports a dependency by its declared name. It can also import the packages under the
dependency's `src/` directory:

```ebe
use geo;
use geo::Point;
use geo::shapes::corner;

fn main() {
    let p = Point { x: 3, y: -4 };
    println("{} {}", p.manhattan(), corner(2));
}
```

Ebe enforces these boundaries between a project and its dependencies:

- Dependencies are not transitive. If `app` depends on `outer` and `outer` depends on
  `inner`, `app` can `use inner;` only if `app` also declares `inner` in its own
  `[dependencies]`.
- A dependency's private items stay private to that dependency.
- A dependency cannot import packages of the root project.
- An error inside a dependency points at the dependency's own source file and span.

## Vendor packages

The packages under `vendor/` in the Ebe repository, such as raylib, SDL3, Dear ImGui,
Box3D, ebegine and wgpu, come with the compiler. `vendor = true` selects one by its package
name, without a checkout of the repository beside the project:

```toml
[dependencies]
ebegine = { vendor = true }
box3d = { vendor = true }
```

`ebe add ebegine --vendor` writes the line. The `ebe` that builds looks for the vendor
packages in these places, in this order:

1. `EBE_VENDOR`, an absolute path to a directory of packages. For example, point it at a
   checkout's `vendor` directory to try a change to a package with an installed compiler.
2. The checkout that `ebe` was built from. An `ebe` built from the repository, with
   `cargo build` or `just install`, uses that checkout's `vendor/` directory. A change to a
   package there shows in every project at once.
3. The install. An `ebe` installed by the install script or unpacked from a release archive
   has the packages in `vendor/`, next to its `bin/` directory.

`ebe doctor` reports which place it uses.

Vendor packages are not written to `ebe.lock`. They have the version that comes with the
compiler, and installing another compiler moves them along with it.

Vendor packages depend on each other with `path = "../<name>"`. Such a path resolves to the
same package as a project's `vendor = true`. If a project names one package both with
`vendor = true` and with a `path` to another copy, Ebe reports the conflict.

## Git dependencies

A dependency can come from a Git repository instead of a directory. It names a `branch`, a
`tag` or a commit (`rev`). Without any of them, it follows the repository's default branch.
`dir` names the package's directory when the package is not at the top of the repository:

```toml
[dependencies]
json5 = { git = "https://github.com/someone/ebe-json5", tag = "v1.2.0" }
widgets = { git = "https://github.com/someone/ui", branch = "main", dir = "packages/widgets" }
pinned = { git = "https://github.com/someone/pinned", rev = "3f2c1a9b" }
```

Use a branch to receive updates from it. Use a commit ID, full or an unambiguous
abbreviation, to stay on one revision. These commands write the source fields to
`ebe.toml`, validate the package and pin the resolved commit:

```bash
ebe add https://example.com/ebe-ui.git --branch stable --dir packages/widgets
ebe add https://example.com/ebe-data.git --rev 3f2c1a9b
ebe update widgets
```

### Changing a ref

Run `ebe add` with the new branch, tag or commit. Ebe uses the selected package's declared
name and keeps the dependency's feature settings. A failed `ebe add` or `ebe update` leaves
`ebe.toml` and `ebe.lock` unchanged.

### Fetching

`ebe build`, `run`, `check`, `test` and `doc` first fetch the dependencies that are
missing. They run the `git` command and store the result in `$EBE_HOME/git`
(`~/.ebe/git` by default): one bare repository for each address and one checkout for each
commit, shared by every project. `ebe fetch` only fetches.

The daemon and the editor never fetch. A dependency that is not fetched yet is an error in
`ebe.toml` that tells you to run `ebe fetch`. The editor picks the dependency up once it is
fetched.

Git asks for a password only when `ebe` runs in a terminal. Under an editor, Ebe tells Git
not to ask.

A path dependency inside a Git dependency is relative to the Git dependency's checkout.

### The lock file (`ebe.lock`)

Ebe writes the commit that each Git dependency resolved to into `ebe.lock`, next to
`ebe.toml`, with a hash of the dependency's files. Commit `ebe.lock` to version control.

Every build uses the commits in `ebe.lock`, even after a branch has moved on. A dependency
is resolved again only when its entry in `ebe.toml` changes or when the lock file is
deleted. The project's lock file also pins the Git dependencies of its dependencies.

`ebe update [names]` refreshes refs that can move, such as branches, without editing the
manifest.
A dependency selected by a commit ID stays on that commit.

- `--offline` uses only what was fetched before, and fails when something is missing.
- `--locked` fails when `ebe.lock` would have to change. Use it in CI.

Ebe compares the files of a checkout with the hash in `ebe.lock` when it makes the checkout,
in `ebe add`, `ebe update` and `ebe fetch`, and in every command with `--locked`. If the
files were changed, Ebe restores them from the commit and prints `Restored <name> <commit>`.

Other commands trust a checkout that was verified before. So an edit to a file in
`$EBE_HOME/git/checkouts`, where an editor goes for a definition in a dependency, is used
until one of the commands above runs. Set the environment variable `EBE_VERIFY_DEPS=1` to
make every command compare.

## Dev-dependencies (`[dev-dependencies]`)

`[dev-dependencies]` lists packages that only the package's examples, its tests
(`_test.ebe` files) and its doc tests use. An entry has the same form as in
`[dependencies]`: a `path`, `git` or `vendor = true`, and `features`.

```toml
[package]
name = "imgui"

[dev-dependencies]
imgui_sdl3 = { vendor = true }     # depends on imgui in turn
```

- The package's own code in `src/` cannot import a dev-dependency, except in its
  `_test.ebe` files.
- The package's program is built without its dev-dependencies.
- A project that depends on the package never gets the package's dev-dependencies.
- A test file's package cannot use a dev-dependency that uses that same package. The import
  would close a cycle, as it would for any test. Test such code from a package that the
  dev-dependency does not use.
- A dev-dependency may depend on the package itself, as `imgui_sdl3` depends on `imgui`
  above. Ebe treats that dependency as the package being worked on, not as a second copy.
- A dev-dependency may even name the package itself, as in `imgui = { path = "." }`, under
  the package's own name. A plain dependency on the project itself is an error.
- Ebe identifies packages by their directory. `vendor = true` and a `path` to the same
  directory are one package, in `[dependencies]` and `[dev-dependencies]` alike.
- A name that appears in both tables must refer to the same package in both.
- `ebe fetch` fetches a Git dev-dependency, and `ebe.lock` pins it, like any other
  dependency.
- Ebe neither fetches nor reads the dev-dependencies of the project's dependencies.
- A dev-dependency cannot be `optional`, and features can name only `[dependencies]`.

## Features (`[features]`)

A feature is an optional part of a package that a build turns on or leaves out.
`[features]` declares the features. Each feature lists the other features it turns on as
well. `default` lists the features that are on unless the build changes them:

```toml
[features]
default = ["sound"]
sound = []
editor = ["sound", "imgui/docking"]   # `dependency/feature` turns on a dependency's
online = ["dep:net"]                  # `dep:name` brings in an optional dependency

[dependencies]
imgui = { vendor = true, features = ["tables"], default-features = false }
net = { vendor = true, optional = true }
```

Code tests a feature with `#[cfg(feature = "editor")]`. The attribute goes on an item, a
field, an enum variant, an item of an `impl` or a `use`. `not(..)`, `any(..)` and `all(..)`
combine a feature with the other conditions that `#[cfg]` accepts (see
[Calling C](../language/calling-c.md)):

```ebe
#[cfg(feature = "editor")]
use imgui;

#[cfg(all(feature = "editor", not(arch = "wasm32")))]
fn draw_inspector(game: &Game) { .. }

#[cfg(not(feature = "editor"))]
fn draw_inspector(game: &Game) {}
```

### Selecting features

`ebe build`, `run`, `test` and `bundle` accept `--features` and `--no-default-features`.
With the manifest above, `--features editor,online` turns on `editor` and `online`.
`--features imgui/docking` turns on a feature of the dependency `imgui`.

A build with features other than the defaults runs in its own daemon and keeps its own
cache under `.ebe`. The editor checks code with the configuration of the last `ebe build`,
`ebe run` or `ebe bundle`, and with the host and the default features until then (see
[Editor configuration](../daemon-and-architecture.md#editor-configuration)). When
`default` changes in `ebe.toml`, the daemon and the editor follow the change.

A feature that `[features]` does not declare is an error, both in `#[cfg]` and on the
command line. A misspelled feature therefore cannot leave code out silently.

### Features of dependencies

A dependency's `default` features are on unless every package that depends on it sets
`default-features = false`. A feature that any of those packages turns on is on for all of
them.

### Optional dependencies

A build leaves out a dependency with `optional = true`, together with its native code and
the dependencies that only it uses. The dependency joins the build when a feature that is
on names it, either as `dep:name` or through one of its features (`name/feature`, in
`[features]` or after `--features`).

While an optional dependency is left out, its name cannot be imported. Put the code that
uses it behind `#[cfg(feature = "..")]` with the feature that brings it in.

If another package in the build depends on the same package without `optional`, the
package is part of the build regardless of features.

A feature can also set preprocessor definitions and frameworks for the package's C code.
[Features in native code](native.md#features-in-native-code) describes
`[native.feature_defines]` and the related tables.

### Development builds and `debug_assertions()`

Whether a build is a development build is decided only when its code is generated, so it
is not a `#[cfg]` condition. Code tests it at run time instead. `debug_assertions()`
returns `true` in a development build and `false` in a `--release` build:

```ebe
if debug_assertions() { check_invariants(&world); }
```

A profile can set `debug_assertions` to `false` for one package (see
[Profiles](#profiles-profile)). `development_build()` returns whether the program is built
with the `dev` profile or a profile that inherits from it, whatever its packages set.

## Profiles (`[profile]`)

Every build uses a profile. It is `dev` unless the command passes `--release` (the same as
`--profile release`) or `--profile <name>`. `dev` compiles fastest and checks the most.
`release` optimizes.

`[profile.<name>]` changes a built-in profile, or declares a new profile. A new profile
names the profile it starts from with `inherits`:

```toml
[profile.dev.package."*"]       # every dependency, and core: but not the project's own code
opt = "speed"

[profile.dev.package.ebegine]   # one dependency, by the name the project imports it as
opt = "speed"

[profile.dev.package.core]
opt = "none"

[profile.profiling]             # `ebe build --profile profiling`
inherits = "release"
opt = "size"
```

| Key | Values | Default |
|---|---|---|
| `opt` | `"none"`, `"speed"` or `"size"`: how much the code generator optimizes | `"none"` in `dev`, `"speed"` in `release` |
| `debug_assertions` | `true` or `false`: the value that `debug_assertions()` returns in the code | `true` in `dev`, `false` in `release` |
| `bounds_checks` | `true` or `false`: whether `v[i]` and `v[a..b]` check that they are in range | `true` |
| `overflow_checks` | `true` or `false`: whether integer arithmetic [panics on overflow](#overflow-checks) | `false` |
| `cpu` | `"generic"` or `"native"`: the processor that LLVM builds are made for, either a portable baseline or this machine's processor with its instruction set extensions. Not in a `package` table. | `"generic"` |
| `lto` | `true` or `false`: link-time optimization of the whole program in LLVM builds. Not in a `package` table. | `false` |
| `inherits` | `"dev"`, `"release"` or another profile of the project. Only in a profile the project declares. | none |

### Settings for one package

Keys directly in `[profile.<name>]` apply to all the code of the build. A table under
`package` changes them for some packages:

- `[profile.<name>.package."*"]` applies to every dependency and to the core library.
- `[profile.<name>.package.core]` or `[profile.<name>.package.<dependency>]` applies to one
  package, and wins over `."*"`.
- The project's own packages take the keys of the profile itself.

A generic function is compiled with its own package's settings, wherever it is used.
`Vec<Enemy>::push` follows the setting for `core`. `#[optimize(speed | size | none)]` on a
function wins over its package's `opt`.

For example, to debug the game and optimize the engine, use a `dev` build with
`[profile.dev.package."*"] opt = "speed"`. The project's own code stays quick to rebuild and
easy to follow in a debugger, while the engine and the core library run fast. Changing one
package's setting recompiles only that package's code.

### Turning off checks

`bounds_checks = false` removes the range checks of indexing and slicing. An index past the
end then reads or writes memory outside the value.

`debug_assertions = false` makes `debug_assertions()` return `false` in that code.

Neither key changes whether the build is a development build. `development_build()`
reports that for the whole program. The debug allocator, leak reports and backtraces on
panics follow `development_build()`, so `[profile.dev.package."*"] debug_assertions = false`
does not turn them off.

To skip the check in one hot loop rather than in a whole package, read with
`unchecked { *items.get_unchecked(i) }`, and write with `get_unchecked_mut`.

### Overflow checks

Integer arithmetic wraps on overflow: `i32::MAX + 1` is `i32::MIN`. With
`overflow_checks = true`, such an operation panics:

```toml
[profile.dev]
overflow_checks = true
```

```text
panic at src/main.ebe:12: integer overflow
```

The checks cover `+`, `-` and `*`, their compound forms such as `+=`, negation and
`MIN / -1`. Shifts and `as` conversions are not checked, and `MIN % -1` is 0.

The key can be set for [one package](#settings-for-one-package), and a function that is
inlined keeps the setting of its package. Set for the whole profile, it also checks the
dependencies and the core library.

Code that wraps on purpose, such as a hash or a random number generator, uses
`wrapping_add`, `wrapping_sub` and `wrapping_mul`. These methods wrap in every build. For a
dependency that wraps with the operators, turn the checks off in
`[profile.<name>.package.<dependency>]`.

Arithmetic in generic code and in `sum()` goes through the operator traits of `core`. A panic
there names a line of `core`, and the backtrace shows the caller.

### Settings for LLVM builds

`cpu` and `lto` apply to the whole program in builds with `--backend llvm`. Cranelift builds
ignore them. A program built with `cpu = "native"` may not run on another machine. It is
built in a separate directory, such as `.ebe/build-variants/release+native+lto/llvm`.

On the command line, `--target-cpu` and `--lto` do the same. `--target-cpu` wins over the
profile, so `--target-cpu generic` makes a portable build of a profile with
`cpu = "native"`. Both options are errors without `--backend llvm`.

### Build directories and rules

- Each profile has its own build directory and its own cache under `.ebe`
  (`.ebe/build-variants/<profile>/<backend>`), so switching profiles keeps what each one
  built.
- Only the project's own `ebe.toml` has profiles. Ebe does not read the profiles of
  dependencies.
- A name under `package` that is not a dependency, `core` or `"*"` is an error.
- A profile that the project declares must have `inherits`.

### Optimization by backend

Cranelift optimizes less than LLVM. For code built with `"speed"` or `"size"`, Ebe therefore
does two things before Cranelift compiles it. It inlines small functions, which means
replacing a call with the body of the called function. It also splits a struct local into one
local per field, when the code never takes the address of the struct, so that the fields stay
in registers. Calls inside loops are inlined more readily than other calls.

Both steps have costs. Inlined functions are missing from backtraces. A debugger does not
show the struct locals that were split. Optimized code takes longer to compile. A hot reload
build inlines nothing, so that a patch can replace a function.

LLVM marks code
built with `"none"` inside an optimized module with `optnone`, so that the code stays as
written and is never inlined. LLVM also optimizes `speed` code inside a module that is
otherwise unoptimized.
