# Daemon, Stage Cache & Architecture

How Ebe shares compiler state between the terminal and editor, with one daemon per workspace configuration, a `redb` cache, and Cranelift or LLVM codegen.

## The 8-stage incremental pipeline

Every Ebe workspace compiles through eight explicit stages:

1. **Source** *(per-file)* — UTF-8 `.ebe` text from disk (for builds) or in-memory editor buffers (for LSP queries).
2. **Syntax tree** *(per-file)* — Lexer and error-recovering parser producing a lossless `rowan` concrete syntax tree and typed AST (`ebe-syntax`).
3. **Item tree** *(per-file)* — Top-level signatures, structs, enums, `impl` blocks, and imports extracted independently of function bodies (`ebe-sema`).
4. **Package scope** *(per-package)* — Package-wide namespace and an interface hash summarising public/package-visible signatures (`ebe-sema`).
5. **Typed HIR** *(per-file)* — Name resolution, local type inference, exhaustiveness checking, and diagnostics (`ebe-sema`).
6. **MIR** *(per-file)* — Control-flow graph lowering, single-owner move checking, `drop` and `defer` elaboration, monomorphisation, and derived glue (`ebe-mir`).
7. **Object** *(per-file + glue shards)* — Cranelift or LLVM native machine-code emission and C ABI lowering into `.o` object files (`ebe-codegen`), which the link takes in a static archive per package.
8. **Executable** *(workspace)* — System `cc` linking user objects, monomorphised/glue shards, `core/`, and any cached `[native]` static archives.

## Daemons per workspace configuration

The first command for a workspace, compiler build, target, and feature selection starts a background daemon. The CLI and editor connect over a Unix domain socket or a loopback TCP port on Windows. Configured builds use the submitting terminal’s environment. When that environment or the manifest’s mobile deployment minimum changes, Ebe drains and replaces that configuration’s daemon.

- **Shared warm state:** Checking code in your editor warms the exact same in-memory structures and cache used when you run `ebe run` in your terminal.
- **Unsaved buffers stay in memory:** Each LSP connection sees its own unsaved buffers. Queries and diagnostic positions use the same snapshot, and only disk-backed results are eligible for persistence. Builds always compile on-disk files.
- **Lifecycle and upgrades:** Daemons exit after 15 idle minutes. Set `EBE_DAEMON_IDLE_SECS` to change the timeout. The workspace remembers the executable hash in `.ebe/build-id`, so distinct compiler builds can coexist. Each daemon has its own cache, objects, and log under `.ebe/builds/`, and its own core sources there when the machine-wide cache (below) is off. Startup prunes unused state older than a week and retains recent state for up to three other compiler builds.
- **Builds do not block the editor:** A build decides what to compile while holding the compiler state, then generates code on every core and links without it, so hover, completion and diagnostics keep answering.
- **Builds use one workspace revision:** After preparing native inputs, the build rescans sources and manifests. If the revision changed, it checks diagnostics and prepares native inputs again before planning the link.
- **Watching:** `ebe watch` asks the daemon to answer when the files are past the revision its last build was made from. The request keeps the file-system watch active, like an open editor does, so the answer comes as soon as a save lands; the client then builds, and restarts the program only when the executable changed.
- **Hot builds and patches:** `ebe watch --hot` builds with `BuildOptions::hot`. Each function of the project is emitted as its code (`<symbol>$hot`), a writable slot holding the code's address (`<symbol>$slot`), and under its own name a thunk of a few instructions that jumps through the slot, so callers, function pointers and method tables need no change. The daemon remembers what the hot build was linked from (each patchable function's signature and position-free code hash, every generated function and static, the layout of every type of the project, every object's fingerprint). A `hot-patch` request plans the program as usual, then links only the objects that changed and the generated code the build did not have into a library against the running program (`-bundle -bundle_loader` on macOS, `-shared -Wl,-Bsymbolic` on Linux, without the native archives), and lists the functions it replaces beside it. The program's runtime (`core::hot::start`, called first by a hot build's `main`) loads it with `dlopen` and writes the slots. Anything else is answered with the reason to restart. On Linux a hot build writes its own `.eh_frame` with PC-relative addresses, which a shared library can carry.
- **Shared disk refreshes:** While editors or watches are connected, the daemon follows the file system's change notifications (with a scan every 30 seconds as a safety net, or every two seconds where notifications are not available) and shares each changed revision with all connections. Saving in an editor requests an immediate scan.
- **Private socket:** The socket lives in `$XDG_RUNTIME_DIR/ebe`, or in `ebe-<uid>` under the temporary directory. The directory is created for its owner only, a directory that belongs to someone else is refused, and the daemon turns away connections from other users.
- **Windows:** The daemon listens on a loopback port and writes the port, with a fresh random secret, to an endpoint file in `%LOCALAPPDATA%\ebe\daemons`, which only the user can read. Client and daemon each prove they know the secret before anything else is said, so another user cannot use the daemon, and a stale endpoint file cannot point a client at someone else's program. The workspace lock sits in the same directory, because Windows cannot rename `.ebe` (as `ebe clean` does) while a file in it is open.
- **Startup failures are reported:** If the daemon cannot start, for example because `ebe.toml` does not parse, the command that started it prints the reason at once. Find the instance log at `.ebe/builds/<instance>/daemon.log`. Startup rotates logs over 1 MiB.

Inspect or stop a workspace daemon at any time:

```bash
ebe daemon status      # list configurations serving this workspace
ebe daemon stop        # stop this compiler build's configurations
ebe daemon stop --all  # stop all compiler builds in this workspace
ebe clean              # stop them and remove .ebe/, including the LSP selection
```

Both `daemon stop` and `clean` wait for accepted compiler work to finish and the cache to close. Cleanup detaches the generated directory while it holds the workspace lock, so a new daemon can safely start while the detached files are being removed.

## Editor configuration

`ebe lsp` follows the target and feature flags from the most recent `ebe run`, `ebe build`, or `ebe bundle` submitted in the workspace. It starts with the host and manifest default features. A build that reaches compilation still selects its configuration if compilation fails. `ebe check`, `ebe test`, and `ebe watch` leave the editor selection in place. Following sessions switch automatically and carry their unsaved buffers along.

```bash
ebe lsp current --json
ebe lsp select ios-sim --features editor
ebe lsp select host
ebe lsp --target wasm --features editor
```

`select` sets the preference without running a build. Passing target or feature flags directly to `ebe lsp` pins that editor session. Cross-target editor support needs only the Ebe compiler, so a project can be edited before installing its target SDK.

## Persistent stage cache (`.ebe/builds/<build>/cache.redb`)

Each compilation stage result is serialised with `postcard` and stored in the build's `cache.redb` under a `blake3` fingerprint of its inputs:

- Editing a **function body** re-parses and checks its file. Code generation reuses source objects and generated shards whose inputs still match.
- Changing a **public signature or type** updates the package's interface hash. Package scopes use transitive interfaces to validate declarations such as nested types in C signatures. A cached file check stays valid while its name lookups, declaration reads, and other semantic inputs match. Failed lookups are tracked too, so adding a method can change the result for a caller that previously reported it missing.
- Objects and generated shards are validated separately against their emitted symbols, MIR, static data, and the signatures and layouts read by the backend.
- A definition's ID (and with it its symbol) is made from what it is: its kind, the impl or trait it is in, its name, and how many definitions like it come before it in its file, not from its position. Adding or removing a definition leaves the others' IDs as they were, so the code that uses them is neither checked nor compiled again, and a hot patch can add a function above others. Listings that follow the source (documentation, the traits a message names) order definitions by where they are written.
- Source and manifest scans track file identity and change time as well as size and modification time. Unreadable or invalid UTF-8 source files produce errors.
- Restarting the daemon, rebooting, or copying or reinstalling the same compiler serves unchanged stages directly from `redb` without reparsing or recompiling. A different build of the compiler starts a fresh cache.
- After a successful build of programs the daemon keeps a memo of it: a fingerprint of every source's contents, the manifests, the options, the native libraries and the environment the compiler and the linker see, the stamps of the files the programs include and their icons, the programs it made, and its diagnostics. A daemon's first build, while it has nothing in memory, answers from the memo when all of that is unchanged, without decoding the stored syntax and checked code. Hot builds, patches and test builds always plan. `EBE_BUILD_MEMO=0` turns it off.
- Deleting or renaming a source file removes what was cached about it.
- A link record also checks the executable's file identity and timestamps. If the output has changed or disappeared, the build links it again using compatible cached objects. A relink repairs changed object files from cached bytes. Native archive reuse also checks file identity and timestamps.
- On macOS and Linux the linker gets the program's objects in static archives, one per package and one per generated shard, which it loads whole (`-force_load`, `--whole-archive`): Apple's linker maps hundreds of loose object files much more slowly than a few hundred archives. An archive is named after its members; one the daemon wrote and that is still as it left it is linked as it is, without its code being read back or taken from the cache. On Windows this is done only when `lld-link` is the linker (found on `PATH` or beside the C compiler, the driver is clang, and `EBE_LD` is not set): the archives are passed with `/WHOLEARCHIVE`, and `-fuse-ld=lld` is given to the driver. Microsoft's `link.exe` is not known to accept archives without a symbol table and still gets loose objects. `EBE_ARCHIVE_OBJECTS=0` links loose object files instead, as the browser always does.
- On macOS the daemon runs the linker itself, with the arguments the C compiler driver would give it (asked once with `cc -###`), instead of going through `cc` for every link. Inputs only the driver understands, or a link that fails, go through `cc`. `EBE_LINK_DRIVER=cc` turns this off.
- A dev build on macOS and Linux links each C package as a shared library, made once beside the package's archive with the frameworks or system libraries it needs (`.ebe/build/native/<package>-deps-<id>/lib<package>-dev-<id>.dylib`, `.so` on Linux), and finds it by an absolute `rpath`. The program's link then reads no frameworks, which is most of what linking a program on raylib or SDL3 costs. The package's system libraries stay on the program's link, since its Ebe code may call them; a program that calls a framework itself is linked again with the frameworks, and from then on always with them. Release builds, `ebe bundle` and libraries link the archives, and `EBE_SHARED_NATIVE=0` turns this off.
- Program and test builds share compatible object code. Test executables and their linker inputs live in `.ebe/test/<profile>/<backend>/`.
- Backend and profile choices share stages through MIR and reuse the same native archives. Objects, generated shards, and links have their own cache entries and output locations for each configuration. LLVM optimizes one source unit or generated shard at a time.

## Machine-wide cache (`~/.ebe/cache`)

Behind each project's cache there is one that all of the user's projects share, in `$EBE_CACHE_DIR` (else `$EBE_HOME/cache`, else `~/.ebe/cache`). A project looks there for what its own cache does not have, and puts there what it builds. A second checkout, a worktree, or another project on the same packages then finds most of its first build already done:

- **C and C++ archives.** An archive is named after its configuration and the contents of the package's files, by their place in the package, so another copy of the package at another path finds it. Headers outside the package, the system's included, are recorded with what they held when the archive was built, and must still hold that. SDK headers are represented by the SDK's settings file. Sources are compiled with `-ffile-prefix-map`, so an archive does not name the checkout it came from (except on Windows).
- **Rust archives** (`[native.cargo]`, such as wgpu) are named after the toolchain, the crate's files and what the build reads. A hit asks nothing of cargo.
- **Dev shared libraries** are named after their archive's contents and copied into the project, so the absolute `rpath` stays inside the project.
- **Syntax, items, checked files and object code** are kept by the same key and fingerprint as in the project's cache, under the build id of the compiler, so another compiler never reads them. A file's `FileId`, which symbol names carry, is made from its logical path (`core/vec.ebe`, `ebegine/app/app.ebe`), so it is the same in every project. The core library's sources are written once per compiler build into the cache (`compiler-<id>/core`). Their debug information therefore names the same files in every project, and an object's fingerprint covers only the directory of its own package. A project's own files share objects only with checkouts at the same path.
- **What `actool` makes of an iOS app's icon.**

What a project takes from the shared cache it copies into its own `.ebe` (a clone on APFS), so nothing the shared cache lets go of can break a project. The shared cache stays under `EBE_CACHE_SIZE` (10 GiB by default; `500M`, `20G` and so on). Every read marks a file used, and at most once an hour a build lets go of the files used longest ago, down to nine tenths of the size, and of the files of compilers unused for a week. `ebe cache stats` shows what the cache holds, `ebe cache trim` trims it now, `ebe cache clean` empties it, and `ebe cache dir` prints where it is. `EBE_SHARED_CACHE=0` turns it off; the compiler's own test suite runs with it off (`.cargo/config.toml`).

## What keeps a build short

The cache decides how little there is to do. These decide how long the rest takes:

- **Every core, front to back.** The files of a project are parsed, summarised and checked independently of each other, so a build that has many of them to do hands them out one at a time to every core, largest first. Object code is generated the same way. The results are taken in the order of the files, so the same sources always give the same objects.
- **Reachability for libraries.** The project's own nongeneric functions are emitted even if they are unused. For the core library and dependencies, the compiler emits the functions the program reaches. Every file is checked.
- **A development build is compiled, not optimised.** Cranelift runs without optimisation for `ebe build` and with it for `ebe build --release`. The backends' checks of their own input run in the compiler's tests and wherever `EBE_VERIFY_IR` is set, not in every build.
- **Nothing changed, nothing planned.** A build whose sources, dependencies and options are what the executable was last linked from returns it at once, without working out again which generic instances the program needs.
- **The cache is written behind the request.** Results are answered from memory. A thread writes them to `redb` afterwards, and they are made durable within a second, when the daemon stops, and when it exits.
- **Generated instances in as many objects as there is use for.** A small program has one object for its generic instances and glue; a program full of them has up to 32, so that every core has one to compile.

To see where a command spent its time, stage by stage:

```bash
ebe build --timings
ebe check --timings
```

A `queued` row is the time the command waited for a build that was running already; that build's own stages are not in the table.

Set `EBE_TIMING_DETAILS=1` when running `ebe build --timings` to see the C, C++, and
Objective-C compiler batch, each package's Cargo invocations, and native archive preparation
inside `native`. The detail also shows development shared-library preparation inside
`mono`, and link input preparation and the platform linker inside `link`. These rows
break down the main stages. Native jobs can run concurrently, so their times can overlap.

Local checkouts already share the machine-wide cache. CI jobs can persist its native
archive directories (`v1/native`, `v1/cargo`, and `v1/native-dylib` under `EBE_CACHE_DIR`)
between compatible runners. Ebe checks the toolchain and build inputs before reusing
these entries.

## What a build shows while it runs

In a terminal, a build that takes longer than a moment (200 ms) shows one line, drawn again in place and taken away before anything else is printed: the stage, how much of its work is done, what is being worked on and the time so far.

```text
⠹ native   compiling C 87/364  sdl3: SDL_blit.c                    12.4s
⠼ codegen  141/213  game-demo                                      66.1s
```

A command that took more than a second ends with one line that says so, such as `Built game-demo in 65.9 s (250 C files, 213 objects)`. Builds that are over sooner print what they always did. `ebe build`, `run`, `test`, `check`, `bundle` and the first build of `ebe watch` show the line; while a program started by `ebe watch` runs, its builds do not write over the program's output.

- **Where the output is not a terminal** (a pipe, a log, an editor's task) nothing is shown. `EBE_PROGRESS=plain` prints a line per stage instead (`ebe: compiling C sources (364 files)`, again every ten seconds while the stage goes on), and `EBE_PROGRESS=never` shows nothing in a terminal either.
- **Ctrl-C ends the command, not the build.** The daemon finishes what it started, so the next command finds the C libraries built. A command that arrives meanwhile waits its turn and shows the running build's progress: `waiting  for the build already running · compiling C 116/364`.
- **How it reaches the terminal.** The build counts its work in a few atomics. A command-line client that asked for it in its handshake is sent a line of JSON with the stage and the counts at most every 50 ms, when they changed, before the one line that is the response. A build in the command's own process (`--target`, `ebe test --core`) is read the same way without the socket.

## Embedded `core/` library

Ebe's standard library (`core/vec.ebe`, `core/string.ebe`, `core/map.ebe`, `core/option.ebe`, `core/result.ebe`, `core/fmt.ebe`, `core/io/io.ebe`, `core/math/math.ebe`, `core/mem.ebe`, `core/hash.ebe`, `core/rt.ebe`) is written in Ebe on top of `libc` via `extern "C"` and embedded directly into the `ebe` compiler binary via `include_dir!`. Go-to-definition in your editor opens the readable Ebe sources directly.

## Workspace crate layout

| Crate | Responsibility |
|---|---|
| `ebe-syntax` | Lexer, error-recovering parser, lossless syntax tree (`rowan`), typed AST |
| `ebe-fmt` | Opinionated source formatter |
| `ebe-sema` | Item trees, package scopes, name resolution, type inference, exhaustiveness, IDE queries |
| `ebe-mir` | MIR lowering, move checking, drop/defer elaboration, monomorphisation, derived glue |
| `ebe-codegen` | Cranelift and optional LLVM codegen, struct layout, platform C ABI lowering, linking |
| `ebe-cache` | `redb`-backed persistent stage cache |
| `ebe-engine` | Workspace discovery, `[dependencies]`, `[native]` archive caching, stage orchestration |
| `ebe-daemon` | Daemon on a Unix socket (loopback TCP on Windows), `tower-lsp` server, wire protocol, thin client helpers |
| `ebe-doc` | HTML pages of `ebe doc` from the engine's description of a project's packages |
| `ebe` | Command-line binary (`clap`) |

## Running the compiler test suite

```bash
cargo test --workspace
LLVM_SYS_221_PREFIX=/path/to/llvm-22 cargo test --workspace --features ebe/llvm
```

The suite covers syntax/formatter/cache unit tests, end-to-end compile-and-run programs (`crates/ebe-engine/tests/run.rs`), diagnostic snapshots (`tests/errors.rs`), incremental and persistent caching (`tests/packages_and_cache.rs`), path dependencies (`tests/dependencies.rs`), what of the core library and of dependencies ends up in a program (`tests/reachability.rs`), native C/ObjC compilation (`tests/native.rs`), C ABI by-value struct interop verified against `cc` (`tests/cabi.rs`), and CLI/daemon/LSP integration (`crates/ebe/tests/cli.rs`).

With LLVM enabled, the executable fixtures compare Cranelift output against LLVM at O0 and O3. The CI matrix is configured to run C ABI fixtures natively on arm64 and x86-64 on macOS and Linux.

## Audit a workspace with `ebe inspect`

Start from the [inventory example](../examples/inventory) in a Git checkout. Run these commands
from the repository root. The report goes under the example’s generated `.ebe/` directory.

```sh
cd examples/inventory
base=$(git rev-parse HEAD)
ebe inspect check
ebe inspect --serve --open
```

Add the following rules to `examples/inventory/ebe.toml`, then change the quantity passed to
`store.take` in `checkout` to see a behavior change and its callers.

```toml
[inspect.rules]
no_package_cycles = true
max_function_complexity = 20

[[inspect.rules.deny]]
from = "store"
to = ""
reason = "The store package must remain independent of the application."
```

`ebe inspect check --format json` reports the effective scope, active rules, violations, and
diagnostics. CI can distinguish a complete pass (exit 0), a rule violation (exit 1), and an
incomplete audit or invalid configuration (exit 2). The default scope is the project's own
code. Use `--scope deps` to include dependencies or `--scope all` to include core.

```sh
ebe inspect diff "$base" --format markdown > .ebe/inventory-review.md
ebe inspect callers checkout
ebe inspect flow checkout
ebe inspect errors
```

The semantic diff compares the selected commit with the saved working tree. Git dependencies
must already be available at their pinned revisions. A path dependency must be present in the
same committed repository. Blast radius follows statically resolved calls. Use the source and
runtime trace to investigate indirect calls and trait implementation choices.

The viewer's **Call Explorer** opens on the program's entry point: the root package's `main`,
or else the first `[bin.<name>]` program. Search for another function in the picker; with an
empty search it lists the entry points, your recent picks, and then every function by package
in source order. The address bar keeps the focused function, so a reload or **Back** returns to it.
**Graph** puts each hop of callers and callees in its own column, with callees in the order
the calls are written. A loop arrow (↻) marks calls made inside a loop, a dashed line marks
calls made only in a branch, and ×N counts call sites. **Outline** lists the function's calls in
order, nested in the loops, `if` and `match` branches, and closures they are written in. Calls
written inside a closure count as calls of the function that contains it. Calls into core,
such as the printing a `println` does, appear only with **Core calls** turned on.
`ebe inspect callers` and `callees` say which calls are in a loop or a branch.

In the viewer, open the diff, choose a changed function, and select **Inspect CFG & Slice**.
Choose a local name in the source or a declaration chip, then choose the slice direction.
In VS Code, place the cursor on a local name and run **Ebe: Focus Dataflow Slice**. The editor
uses its open document. The web inspector uses saved files. Slices follow intrafunction MIR
dependencies and approximate effects through references and calls.

On a native host, record the example and open its trace. The example deliberately returns an
error after attempting to take an unknown item. The trace includes the calls made before that
error. You can also load coverage from an Ebe project that has tests.

```sh
ebe run --trace
ebe inspect trace .ebe/traces/inventory.ebetrace
ebe inspect --serve --open
# In an Ebe project with tests:
ebe test --coverage
ebe inspect --serve --coverage .ebe/coverage/lcov.info
```

In **Trace & Coverage**, select a recording from `.ebe/traces/` and click **Load**. The
picker includes subdirectories. Click **Refresh** to find recordings created while the
inspector is open, or pass `--trace .ebe/traces/inventory.ebetrace` to preload a recording
at startup.

The coverage input can also be `.ebe/coverage/counted`. Use a recording from the source
revision you are reviewing. Trace files can be opened outside an Ebe workspace. Keep each
trace with its adjacent `.map.json` file, or pass that file explicitly with `--map`.

### Recording long runs

`--trace` records every call of the root package's functions, on every thread. Each thread
writes into buffers of its own, and a writer thread streams them to the file while the
program runs. Memory use stays small, and a program that is stopped with Ctrl‑C or that
panics still leaves a file that loads. The file is binary, about 1.5 bytes per event; its
layout is in [trace-format.md](trace-format.md). After the run, `ebe run` prints a summary:
the file size, the event count and the duration, and whether the recording stopped early.

```sh
ebe run --trace --trace-limit 4G                 # the default limit is 1G; 0 means none
ebe run --trace --trace-exclude 'noise::*' --trace-exclude 'hash'
ebe run --trace --trace-paused                   # record only between trace_resume() and trace_pause()
```

- `--trace-limit <SIZE>` stops recording when the file reaches that size, and the program
  carries on at full speed. Sizes take `K`, `M` and `G` suffixes.
- `--trace-exclude <GLOB>` builds the matching functions without tracing. The pattern is
  matched against `package::function` and against the bare function name, and `*` matches
  any run of characters. When a few small functions make most of the calls, the summary
  suggests the flags that leave them out.
- `--trace-paused` starts with recording paused. Call `core::trace_resume()` and
  `core::trace_pause()` from the program, from a hotkey for example, to record only the
  part you are interested in.

`ebe test --trace` takes the same flags. If the program records calls faster than they can
be written, its threads wait for the writer instead of losing events. So a traced program
runs slower than usual; each call costs a few tens of nanoseconds more.

The inspector loads the selected recording in the background and shows its progress. The
**Trace & Coverage** tab shows:

- a timeline with one lane per thread. Scroll to zoom, drag to pan, and double-click a call
  to zoom to it. Calls shorter than a pixel are left out, so the view stays fast at any zoom.
- a **Frames & Regions** section when the recording contains annotations. Select a frame
  for its duration and heap activity, or select a region to filter frames and compare
  median frame time and heap measurements across streams.
- a flame graph of the call tree. Small calls are merged into one "(N smaller)" bar, and
  clicking a bar zooms into it.
- a sortable table of functions by calls, self time and inclusive time.

Clicking a call shows its details and links to the function in the Call Explorer.

### Frames and regions

For a custom loop, call `core::trace_frame("Game")` at the start of each iteration and call
`finish()` on the returned guard when the frame ends. Use a separate stream name for
work with its own cadence, such as a simulation running alongside rendering. A stream
accepts one open frame at a time. Drop a `core::trace_region("Gameplay")` guard or call its
`finish()` method to end the region. A frame belongs to the regions active at its start,
even if a region ends before the frame does.
A pause leaves any open frames incomplete. Regions still in scope when tracing resumes
appear again from the resume point.

Ebegine records the main `ebegine` stream through presentation and frame-rate pacing.
Its `run_game` runner also marks initialization as `Startup`. Games can annotate their own
phases, and can record additional frame streams alongside the engine's stream.

The heap measurements cover requested bytes allocated through Ebe's core allocator
across all threads. Each completed frame has live bytes at its end, peak live bytes during
the frame, bytes allocated, and allocation count. A successful resize contributes its
full requested new size and one allocation. Overlapping streams can report the same
heap activity in their respective time windows. Region medians use completed frames,
and heap medians use completed frames with valid heap measurements.

Try a recording with three regions and two streams from the repository root.

```sh
cd examples/trace_frames
ebe run --trace
ebe inspect trace .ebe/traces/trace_frames.ebetrace
ebe inspect --serve --trace .ebe/traces/trace_frames.ebetrace
```

### Exports

For other viewers, export the trace:

```sh
ebe inspect trace .ebe/traces/app.ebetrace --format perfetto -o app.pftrace
ebe inspect trace .ebe/traces/app.ebetrace --format chrome-json -o app.json
```

The Perfetto file is a streamed protobuf, about 34 bytes per event. Open it at
<https://ui.perfetto.dev>. The browser UI cannot open traces larger than about 2 GB. For
those, run `trace_processor --httpd app.pftrace` from the Perfetto releases and open the UI,
which then uses that process. Chrome JSON is larger, and Perfetto refuses JSON past about
1 GB. Use it for tools that need JSON.
