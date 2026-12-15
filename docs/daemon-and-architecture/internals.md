# Compiler internals

This page describes how the Ebe compiler turns sources into a program. It covers the
stages of the pipeline, what the caches key on, how builds stay short, how programs are
linked, how hot reload patches a running program, and how the compiler's code and tests
are organized. It is for
contributors and for users who want to know why a build takes the time it takes.
[Daemon, stage cache and architecture](../daemon-and-architecture.md) covers the daemon
from a user's side.

## The 8-stage incremental pipeline

Every Ebe workspace compiles through eight stages. A stage marked "per file" runs once for
each source file, so an edit to one file reruns that stage for that file only.

1. **Source** (per file): the UTF-8 text of each `.ebe` file. Builds read it from disk.
   Queries from the editor's language server use the editor's unsaved buffers.
2. **Syntax tree** (per file): a lexer and a parser that recovers from errors produce a
   lossless concrete syntax tree (`rowan`) and a typed AST, in `ebe-syntax`.
3. **Item tree** (per file): the top-level signatures, structs, enums, `impl` blocks and
   imports, extracted without the function bodies, in `ebe-sema`.
4. **Package scope** (per package): the package's namespace, and an interface hash that
   summarizes its public signatures and the signatures visible inside the package, in
   `ebe-sema`.
5. **Typed HIR** (per file): the high-level intermediate representation (HIR), the source
   with names resolved and local types inferred. This stage also checks that `match` covers
   every case and reports diagnostics, in `ebe-sema`.
6. **MIR** (per file): the mid-level intermediate representation (MIR), a control-flow
   graph. This stage checks that every value has one owner and is not used after a move,
   inserts the `drop` and `defer` calls, monomorphizes generic code and generates glue, in
   `ebe-mir`. Glue is the code the compiler derives for each type, such as equality,
   ordering, hashing, formatting, cloning and dropping.
7. **Object** (per file, plus generated shards): Cranelift or LLVM emits machine code and
   lowers calls to the C ABI, in `ebe-codegen`. Each source file becomes one `.o` object
   file. The generic instances and the glue of the whole program go into separate objects
   called generated shards. The link takes each package's objects in a static archive.
8. **Executable** (per workspace): the system's `cc` links the project's objects, the
   generated shards, the core library and any cached `[native]` static archives.

### One workspace revision per build

A build works on one revision of the workspace. After it prepares the native inputs, the
build scans the sources and manifests again. If the revision has changed, it checks
diagnostics and prepares the native inputs again before it plans the link.

## Persistent stage cache (`.ebe/builds/<build>/cache.redb`)

Ebe serializes the result of each stage with `postcard` and stores it in the build's
`cache.redb` file (a `redb` database). Each entry's key is a `blake3` fingerprint of the
stage's inputs.

### What an edit recompiles

- Editing a function body parses and checks that file again. Code generation reuses the
  source objects and generated shards whose inputs still match.
- Changing a public signature or type updates the package's interface hash. Package scopes
  use the interfaces of all packages they depend on, directly or not, to check declarations
  such as nested types in C signatures.
- A cached check of a file stays valid while its name lookups, the declarations it reads
  and its other semantic inputs match. Failed lookups are tracked too. So adding a method
  can change the result for a caller that reported the method missing before.
- Objects and generated shards are validated separately, against their emitted symbols,
  their MIR, their static data, and the signatures and layouts that the code generator
  read.
- Deleting or renaming a source file removes what was cached about it.

### Stable definition IDs

A definition's ID, and with it the definition's symbol name, is computed from what the
definition is, not from where it is:

- its kind,
- the `impl` or trait that contains it,
- its name,
- how many definitions like it come before it in its file.

Adding or removing a definition therefore leaves the IDs of the others unchanged, so the
code that uses them is neither checked nor compiled again. A hot patch can also add a
function above others. Listings that follow the source, such as documentation and the
traits that a message names, order definitions by where they are written.

### Scans and file identity

Source and manifest scans track each file's identity and change time, as well as its size
and modification time. A source file that cannot be read, or that is not valid UTF-8, is an
error.

A link record also checks the executable's file identity and timestamps. If the output has
changed or disappeared, the build links it again from compatible cached objects. A relink
replaces changed object files with the cached bytes. Reuse of a native archive also checks
the archive's file identity and timestamps.

### Restarts and the build memo

Restarting the daemon, rebooting, or copying or reinstalling the same compiler serves
unchanged stages from `redb` without parsing or compiling again. A different build of the
compiler starts a new cache.

After a successful build of programs, the daemon keeps a memo of the build. The memo holds
fingerprints of:

- every source's contents, the manifests and the build options,
- the native libraries,
- the environment that the compiler and the linker see,
- the stamps of the files that the programs include, and of their icons,

as well as the programs the build made and its diagnostics. When all of these are
unchanged, a daemon's first build, which has nothing in memory, returns the result from the
memo. It does not decode the stored syntax trees and checked code. Hot builds, patches and
test builds always plan. `EBE_BUILD_MEMO=0` turns the memo off.

### Configurations

Program builds and test builds share compatible object code. Test executables and their
linker inputs live in `.ebe/test/<profile>/<backend>/`.

Builds with different backends and profiles share the stages up to MIR, and reuse the same
native archives. Objects, generated shards and links have their own cache entries and
output locations for each configuration. LLVM optimizes one source unit or generated shard
at a time.

## What the machine-wide cache keeps

The [machine-wide cache](../daemon-and-architecture.md#machine-wide-cache-ebecache) keeps
these results, each under a key that another project can match:

| Result | Key |
|---|---|
| C and C++ archives | The configuration, and the contents of the package's files by their path inside the package. Another copy of the package at another path finds the archive. |
| Rust archives (`[native.cargo]`, such as wgpu) | The toolchain, the crate's files and the inputs the build reads. A cache hit runs nothing in Cargo. |
| Development shared libraries | The contents of their archive. |
| Syntax trees, item trees, checked files and object code | The same key and fingerprint as in the project's cache, under the compiler's build ID, so another compiler never reads them. |
| The asset catalog that `actool` makes from an iOS app's icon | |

Headers outside a C package, including the system's headers, are recorded with their
contents at the time the archive was built, and must still have those contents. An SDK's
settings file stands for the SDK's headers. Sources are compiled with `-ffile-prefix-map`,
so an archive does not name the checkout it came from, except on Windows.

Development shared libraries are copied into the project, so their absolute `rpath` stays
inside the project.

A file's `FileId`, which symbol names contain, is computed from the file's logical path,
such as `core/vec.ebe` or `ebegine/app/app.ebe`, so it is the same in every project. The
compiler writes the core library's sources once per compiler build into the cache
(`compiler-<id>/core`). Their debug information therefore names the same files in every
project, and an object's fingerprint covers only the directory of the object's package. A
project's own files share objects only with checkouts at the same path.

The core library's sources in the cache are read-only. An editor opens them when you go to
a definition in `core`. Each compiler that starts checks that every file still has the size
and the times it was written with, and that no other source file is beside them. If not, it
compares all the files with its built-in library and rewrites those that differ. So an edit
made there never reaches a build.

## What keeps a build short

The cache decides how little there is to do. These choices decide how long the rest takes:

- **Every core, front to back.** The files of a project are parsed, summarized and checked
  independently of each other. A build with many files hands them out, largest first, one
  at a time to every core. Object code is generated the same way. The results are collected
  in file order, so the same sources always produce the same objects.
- **Reachability for libraries.** The project's own non-generic functions are emitted even
  if nothing calls them. From the core library and the dependencies, the compiler emits only
  the functions the program reaches. Every file is still checked.
- **Development builds are not optimized.** Cranelift runs without optimization for
  `ebe build` and with it for `ebe build --release`. The code generators check their own
  input only in the compiler's tests and when `EBE_VERIFY_IR` is set, not in every build.
- **Nothing changed, nothing planned.** When the sources, dependencies and options match
  the last link, a build returns the executable at once. It does not work out again which
  generic instances the program needs.
- **The cache is written after the response.** Results are returned from memory. A thread
  writes them to `redb` afterwards. They become durable within a second, when the daemon
  stops, and when it exits.
- **As many generated shards as there is use for.** A small program has one object for its
  generic instances and glue. A program full of generic code has up to 32, so that every
  core has one to compile.

[Where a build spends its time](../daemon-and-architecture.md#where-a-build-spends-its-time)
shows how to measure the stages of a build.

## Linking

### Object archives

On macOS and Linux, the linker receives the program's objects in static archives, one per
package and one per generated shard, and loads each archive whole (`-force_load`,
`--whole-archive`). Apple's linker maps hundreds of loose object files much more slowly
than the same objects packed in archives.

An archive is named after its members. An archive that the daemon wrote and that has not
changed since is linked directly, without its code being read back or taken from the cache.

On Windows the same is done only when `lld-link` is the linker. That is the case when
`lld-link` is on the `PATH` or beside the C compiler, the driver is clang, and `EBE_LD` is
not set. The archives are then passed with `/WHOLEARCHIVE`, and the driver receives
`-fuse-ld=lld`. Microsoft's `link.exe` is not known to accept archives without a symbol
table, so it still receives loose objects.

`EBE_ARCHIVE_OBJECTS=0` links loose object files instead. Browser builds always do.

### Calling the linker directly

On macOS the daemon runs the linker itself, with the arguments that the C compiler driver
would pass to it. It asks the driver for them once, with `cc -###`, instead of going
through `cc` for every link. Inputs that only the driver understands, and links that fail,
go through `cc`. `EBE_LINK_DRIVER=cc` turns this off.

### Shared libraries for C packages

A development build on macOS and Linux links each C package as a shared library. The
library is made once, beside the package's archive, with the frameworks or system libraries
it needs: `.ebe/build/native/<package>-deps-<id>/lib<package>-dev-<id>.dylib`, or `.so` on
Linux. The program finds it through an absolute `rpath`.

The program's link then reads no frameworks, which is most of the cost of linking a
program on raylib or SDL3. The package's system libraries stay on the program's link,
because its Ebe code may call them. A program that calls a framework itself is linked again
with the frameworks, and from then on always with them.

Release builds, `ebe bundle` and libraries link the archives. `EBE_SHARED_NATIVE=0` turns
the shared libraries off.

## Hot reload

`ebe watch --hot` builds the program with `BuildOptions::hot` and patches it while it runs.
A hot build emits each function of the project in three parts:

- the function's code, as `<symbol>$hot`,
- a writable slot that holds the code's address, as `<symbol>$slot`,
- under the function's own name, a thunk of a few instructions that jumps through the
  slot.

Callers, function pointers and method tables therefore need no change when a function is
replaced.

The daemon remembers what the hot build was linked from:

- each patchable function's signature and position-independent code hash,
- every generated function and static,
- the layout of every type of the project,
- every object's fingerprint.

A `hot-patch` request plans the program as usual. It then links only the objects that
changed, and the generated code that the hot build did not have, into a library against the
running program: `-bundle -bundle_loader` on macOS, `-shared -Wl,-Bsymbolic` on Linux,
without the native archives. Beside the library it lists the functions that the library
replaces.

The program's runtime, `core::hot::start`, which a hot build's `main` calls first, loads
the library with `dlopen` and writes the slots. Any other change returns the reason why the
program must restart.

On Linux, a hot build writes its own `.eh_frame` section with PC-relative addresses, which
a shared library can carry.

## Embedded `core/` library

The core library (`core/vec.ebe`, `core/string.ebe`, `core/map.ebe`, `core/option.ebe`,
`core/result.ebe`, `core/fmt.ebe`, `core/io/io.ebe`, `core/math/math.ebe`, `core/mem.ebe`,
`core/hash.ebe`, `core/rt.ebe` and more) is written in Ebe on top of `libc`, through
`extern "C"`. It is embedded into the `ebe` executable with `include_dir!`. Go to definition
in an editor opens the core library's Ebe sources.

## Workspace crate layout

| Crate | Responsibility |
|---|---|
| `ebe-syntax` | Lexer, error-recovering parser, lossless syntax tree (`rowan`), typed AST |
| `ebe-fmt` | Opinionated source formatter |
| `ebe-sema` | Item trees, package scopes, name resolution, type inference, exhaustiveness |
| `ebe-mir` | MIR lowering, move checking, `drop` and `defer` elaboration, monomorphization, derived glue |
| `ebe-codegen` | Cranelift and optional LLVM code generation, struct layout, platform C ABI lowering, linking |
| `ebe-cache` | `redb`-backed persistent stage cache |
| `ebe-target` | The machine that programs are built for |
| `ebe-native` | `[native]` C, C++ and Objective-C sources compiled into cached static archives, and `[native.cargo]` |
| `ebe-engine` | Workspace discovery, `[dependencies]`, stage orchestration: the object that answers every question of the language server and the command line |
| `ebe-ide` | Editor features on top of `ebe-engine`: hover, go to definition, completion, references, rename, quick fixes and more |
| `ebe-daemon` | Daemons for each workspace configuration, on a Unix socket (loopback TCP on Windows), `tower-lsp` server, wire protocol, client helpers |
| `ebe-bundle` | Application metadata, icon scaling, `.icns`, `.ico` and Windows `.res` files, and `ebe bundle` |
| `ebe-doc-model` | The data model of `ebe doc`, shared by the engine, the daemon and `ebe-doc` |
| `ebe-doc` | The HTML, JSON and Markdown output of `ebe doc`, from the engine's description of a project's packages |
| `ebe-inspect-model` | The data model of `ebe inspect`: code graphs, flows, semantic diffs, slices and traces |
| `ebe-inspect` | Renderers, graph queries, exporters, the web viewer and the MCP server of `ebe inspect` |
| `ebe-test-runner` | Runs a test executable, every test in its own process, several at a time |
| `ebe` | Command-line binary (`clap`) |
| `ebe-bench` | Measures how long Ebe and Cargo take to build the same projects |
| `xtask` | Release tooling: `cargo xtask dist`, `cargo xtask llvm` |

## Running the compiler test suite

```bash
cargo test --workspace
LLVM_SYS_221_PREFIX=/path/to/llvm-22 cargo test --workspace --features ebe/llvm
```

The suite includes:

- unit tests of the syntax, the formatter and the cache,
- programs that are compiled and run end to end (`crates/ebe-engine/tests/run.rs`),
- diagnostic snapshots (`tests/errors.rs`),
- incremental and persistent caching (`tests/packages_and_cache.rs`),
- path dependencies (`tests/dependencies.rs`),
- which parts of the core library and of dependencies end up in a program
  (`tests/reachability.rs`),
- native C and Objective-C compilation (`tests/native.rs`),
- structs passed by value through the C ABI, checked against `cc` (`tests/cabi.rs`),
- the command line, the daemon and the language server (`crates/ebe/tests/cli.rs`).

With LLVM enabled, the executable fixtures compare Cranelift's output with LLVM's at O0
and O3. The CI matrix runs the C ABI fixtures natively on arm64 and x86-64, on macOS and
Linux.
