# Daemon, Stage Cache & Architecture

How Ebe keeps the compiler and language server warm inside one per-workspace process backed by `redb` with Cranelift and optional LLVM codegen.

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

## One daemon per workspace

The first CLI or editor command inside a workspace spawns a background daemon bound to a workspace-scoped Unix domain socket (on Windows, a loopback TCP port). Commands such as `ebe check`, `ebe build`, `ebe run`, `ebe fmt`, and `ebe lsp` connect as thin clients.

- **Shared warm state:** Checking code in your editor warms the exact same in-memory structures and cache used when you run `ebe run` in your terminal.
- **Unsaved buffers stay in memory:** Each LSP connection sees its own unsaved buffers. Queries and diagnostic positions use the same snapshot, and only disk-backed results are eligible for persistence. Builds always compile on-disk files.
- **Lifecycle & upgrades:** The daemon exits automatically after 15 idle minutes (configurable with `EBE_DAEMON_IDLE_SECS`). Each build of `ebe` has a daemon of its own (the builds are told apart by a hash of the executable, which a workspace remembers in `.ebe/build-id` for as long as the executable's path, size and modification time stay the same), so an editor and a terminal that use different builds work side by side, each with its own cache, copy of `core/` and object files in `.ebe/builds/<build>/`. After an upgrade the new `ebe` starts a new daemon; the old one goes when it has been idle long enough. A daemon that starts removes the directories of builds no daemon serves once they are a week old, keeping the three most recent.
- **Builds do not block the editor:** A build decides what to compile while holding the compiler state, then generates code on every core and links without it, so hover, completion and diagnostics keep answering.
- **Builds use one workspace revision:** After preparing native inputs, the build rescans sources and manifests. If the revision changed, it checks diagnostics and prepares native inputs again before planning the link.
- **Watching:** `ebe watch` asks the daemon to answer when the files are past the revision its last build was made from. The request keeps the file-system watch active, like an open editor does, so the answer comes as soon as a save lands; the client then builds, and restarts the program only when the executable changed.
- **Hot builds and patches:** `ebe watch --hot` builds with `BuildOptions::hot`. Each function of the project is emitted as its code (`<symbol>$hot`), a writable slot holding the code's address (`<symbol>$slot`), and under its own name a thunk of a few instructions that jumps through the slot, so callers, function pointers and method tables need no change. The daemon remembers what the hot build was linked from (each patchable function's signature and position-free code hash, every generated function and static, the layout of every type of the project, every object's fingerprint). A `hot-patch` request plans the program as usual, then links only the objects that changed and the generated code the build did not have into a library against the running program (`-bundle -bundle_loader` on macOS, `-shared -Wl,-Bsymbolic` on Linux, without the native archives), and lists the functions it replaces beside it. The program's runtime (`core::hot::start`, called first by a hot build's `main`) loads it with `dlopen` and writes the slots. Anything else is answered with the reason to restart. On Linux a hot build writes its own `.eh_frame` with PC-relative addresses, which a shared library can carry.
- **Shared disk refreshes:** While editors or watches are connected, the daemon follows the file system's change notifications (with a scan every 30 seconds as a safety net, or every two seconds where notifications are not available) and shares each changed revision with all connections. Saving in an editor requests an immediate scan.
- **Private socket:** The socket lives in `$XDG_RUNTIME_DIR/ebe`, or in `ebe-<uid>` under the temporary directory. The directory is created for its owner only, a directory that belongs to someone else is refused, and the daemon turns away connections from other users.
- **Windows:** The daemon listens on a loopback port and writes the port, with a fresh random secret, to an endpoint file in `%LOCALAPPDATA%\ebe\daemons`, which only the user can read. Client and daemon each prove they know the secret before anything else is said, so another user cannot use the daemon, and a stale endpoint file cannot point a client at someone else's program. The workspace lock sits in the same directory, because Windows cannot rename `.ebe` (as `ebe clean` does) while a file in it is open.
- **Startup failures are reported:** If the daemon cannot start, for example because `ebe.toml` does not parse, the command that started it prints the reason at once. The full log is `.ebe/builds/<build>/daemon.log`; it is moved to `daemon.log.1` when a daemon starts and it is over 1 MiB.

Inspect or stop a workspace daemon at any time:

```bash
ebe daemon status      # the daemon of each build that serves the workspace
ebe daemon stop        # this build's daemon
ebe daemon stop --all  # every build's
ebe clean              # stop them all and remove .ebe/ (caches, build output, logs)
```

Both `daemon stop` and `clean` wait for accepted compiler work to finish and the cache to close. Cleanup detaches the generated directory while it holds the workspace lock, so a new daemon can safely start while the detached files are being removed.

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
- On macOS and Linux the linker gets the program's objects in static archives, one per package and one per generated shard, which it loads whole (`-force_load`, `--whole-archive`): Apple's linker maps hundreds of loose object files much more slowly than a few hundred archives. An archive is named after its members; one the daemon wrote and that is still as it left it is linked as it is, without its code being read back or taken from the cache. `EBE_ARCHIVE_OBJECTS=0` links loose object files instead, as Windows and the browser always do.
- On macOS the daemon runs the linker itself, with the arguments the C compiler driver would give it (asked once with `cc -###`), instead of going through `cc` for every link. Inputs only the driver understands, or a link that fails, go through `cc`. `EBE_LINK_DRIVER=cc` turns this off.
- A dev build on macOS links each C package as a shared library, made once beside the package's archive with the frameworks it needs (`.ebe/build/native/<package>-deps-<id>/lib<package>-dev-<id>.dylib`), and finds it by an absolute `rpath`. The program's link then reads no frameworks, which is most of what linking a program on raylib or SDL3 costs. The package's system libraries stay on the program's link, since its Ebe code may call them; a program that calls a framework itself is linked again with the frameworks, and from then on always with them. Release builds, `ebe bundle` and libraries link the archives, and `EBE_SHARED_NATIVE=0` turns this off.
- Program and test builds share compatible object code. Test executables and their linker inputs live in `.ebe/test/<profile>/<backend>/`.
- Backend and profile choices share stages through MIR and reuse the same native archives. Objects, generated shards, and links have their own cache entries and output locations for each configuration. LLVM optimizes one source unit or generated shard at a time.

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
