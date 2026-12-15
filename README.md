<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/readme/hero-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="assets/readme/hero-light.png">
    <img alt="Ebe programming language: Alpine Ibex mascot and geometric icon" src="assets/readme/hero-light.png" width="840">
  </picture>
</p>

<p align="center">
  <img alt="Compiler: Rust 2024" src="https://img.shields.io/badge/compiler-Rust%202024-141923?style=flat-square&labelColor=202838&color=D95D39">
  <img alt="Backends: Cranelift and LLVM" src="https://img.shields.io/badge/backends-Cranelift%20%2B%20LLVM-141923?style=flat-square&labelColor=202838&color=F2A541">
  <img alt="Stage Cache: redb" src="https://img.shields.io/badge/cache-redb-141923?style=flat-square&labelColor=202838&color=D95D39">
  <img alt="Platforms: macOS, Linux and Windows" src="https://img.shields.io/badge/platforms-macOS%20%7C%20Linux%20%7C%20Windows-141923?style=flat-square&labelColor=202838&color=64748B">
</p>

<p align="center">
  <a href="#a-quick-taste">Tour</a> &middot;
  <a href="#quick-start">Quick start</a> &middot;
  <a href="#packages-dependencies-and-c">Packages and C</a> &middot;
  <a href="#editor-support">Editor support</a> &middot;
  <a href="#architecture">Architecture</a> &middot;
  <a href="docs/language/README.md">Language guide</a>
</p>

---

Ebe is a compiled systems programming language. Its syntax follows Rust's, and like
Odin it keeps the language small. It has ownership and moves without a borrow checker,
monomorphized generics (compiled once per type), traits, and `Result` built into the
language. The compiler and the language server run in one long-lived daemon per workspace.
Every compilation intermediate is cached in a [redb](https://www.redb.org) database, so
editors and the command line share the same warm state.

### What Ebe offers

- Single ownership with move checking. A type opts into copying with `#[copy]`.
  Destructors and scoped `defer` clean up, with no lifetime annotations and no borrow
  checker.
- Monomorphized generics, and traits that a package can implement for other packages'
  types. `==`, hashing and compile-time-checked `{}` formatting are derived for every type
  from its fields. `.clone()` is derived for every type without a destructor.
- `Result<T, E>`, `Option<T>` and `?`. When your error enum has exactly one variant that
  holds the error, `?` wraps the error in that variant.
- Reflection without a runtime. The compiler writes read-only tables for `#[reflect]`
  types. `core::reflect` reads, edits and builds values through them, and the `core::json`
  serializer is built on them alone.
- Native code from Cranelift or the optional LLVM backend. `extern "C"` functions follow
  the platform C ABI, including structs passed by value. The `[native]` section of
  `ebe.toml` compiles C, C++ and Objective-C sources.
- A core library written in Ebe, in [`core/`](core/): `Vec`, `String`, `Map`, `Option`,
  `Result`, formatting, math, I/O, threads, reflection and JSON.
- Networking in `core`: TCP, UDP and Unix sockets, a kqueue/epoll `Poller` for many
  connections on one thread, URLs, an HTTP/1.1 client and server, and WebSocket. HTTPS and
  secure WebSockets come from the vendored [tls](vendor/tls/) package over OpenSSL.
  Peer-to-peer QUIC connections, dialed by public key, come from the vendored
  [iroh](vendor/iroh/) package.
- Vendored [packages](#vendored-packages) for graphics, GUIs, physics, scripting and
  networking, among them raylib, SDL3, Dear ImGui, Box3D and wgpu.
- One daemon per workspace. `ebe check`, `ebe build`, `ebe run`, `ebe fmt` and `ebe lsp`
  talk to it, and it keeps its results in a `redb` cache.

---

## A quick taste

```ebe
use core::{fs, io};

enum AppError { Parse(ParseError), Io(io::Error) }
enum ParseError { Empty, BadDigit(u8) }

fn parse(s: str) -> Result<i32, ParseError> {
    if s.len() == 0 { return Err(ParseError::Empty); }
    let mut n = 0;
    for b in s.bytes() {
        if b < 48 || b > 57 { return Err(ParseError::BadDigit(b)); }
        n = n * 10 + (b - 48) as i32;
    }
    Ok(n)
}

fn main() -> Result<(), AppError> {
    let n = parse("123")?;                 // ParseError becomes AppError::Parse
    let mut v: Vec<i32> = Vec::new();
    defer println("done");
    v.push(n);
    println("n = {}, v = {}", n, v);
    fs::write_str("out.txt", "hi")?;       // io::Error becomes AppError::Io
    Ok(())
}
```

See [docs/language/](docs/language/README.md) for the full language reference, and
[`examples/inventory`](examples/inventory/) for a complete program with several packages.

---

## Quick start

Install the latest nightly into `~/.ebe`. Nightlies exist for macOS and Linux on x86-64
and arm64, and for Windows on x86-64. Ebe links programs with a C compiler driver: `cc` on
macOS and Linux, and `clang` with the Visual Studio Build Tools on Windows.

```bash
curl -fsSL https://ebe.mevlyshkin.com/install.sh | sh
```

```powershell
irm https://ebe.mevlyshkin.com/install.ps1 | iex
```

Create and run your first project:

```bash
ebe new hello
cd hello && ebe run
```

[Getting started](docs/getting-started.md) covers the requirements, the install options,
building from source with or without LLVM, `ebe watch`, and every command of the CLI.
[Distribution](docs/distribution.md) describes the release channels.

Working with a coding agent? [Use Ebe with your coding agent](docs/agents.md) covers the
Agent Skill in [`skills/ebe/`](skills/ebe/SKILL.md), `ebe doc show` and the documentation
as Markdown.

---

## Packages, dependencies and C

A project is a directory with an `ebe.toml` and a `src/` tree. Every directory under
`src/` is a package. All files in a directory share one namespace. Items and fields are
private to their package unless marked `pub`.

### Dependencies

A project imports sibling packages by path, packages from Git repositories, and the
packages that come with the compiler (everything under [`vendor/`](vendor/)) with
`vendor = true`. Imports are explicit and not transitive:

```toml
[package]
name = "game"
version = "0.1.0"

[dependencies]
raylib = { vendor = true }
geo = { path = "../geo" }
```

### C, C++ and Objective-C libraries (`[native]`)

Any package can declare in `ebe.toml` its C (`.c`), C++ (`.cpp`) or Objective-C (`.m`)
sources, headers, defines and flags. It can also declare system libraries (by name or
through `pkg-config`) and macOS frameworks. The sections `[native.macos]`,
`[native.linux]`, `[native.windows]`, `[native.ios]` and `[native.android]` override
these settings per system. Ebe compiles the sources into cached static archives (`.a`, or
`.lib` on Windows). It rebuilds an archive only when a source, a header or a manifest
option changes.

```toml
[native]
sources = ["native/calc.c"]
include = ["native/include"]
defines = ["OFFSET=100"]

[native.macos]
frameworks = ["OpenGL", "Cocoa"]

[native.linux]
libs = ["GL", "m", "X11"]
```

`extern "C"` functions can pass and return `#[copy]` structs by value, using the platform
C ABI. C can also call back into Ebe. You pass a named function wherever C expects a
function pointer, and closures travel behind the usual `void *data` argument. The
[`libui`](vendor/libui/README.md) package uses callbacks this way.
[Packages, dependencies and native C](docs/packages-and-native.md) has the details.

### Vendored packages

The packages in [`vendor/`](vendor/) wrap C, C++ and Rust libraries, or are written in Ebe.
A project uses one with `name = { vendor = true }`.

| Package | What it is | Example |
|---|---|---|
| [`raylib`](vendor/raylib/ebe.toml) | raylib 6.2, compiled from source and wrapped in Ebe. | [`flappy`](vendor/raylib/examples/flappy/) |
| [`libui`](vendor/libui/README.md) | A native GUI toolkit: AppKit on macOS, GTK 3 on Linux, Win32 on Windows. | [`ledger`](vendor/libui/examples/ledger/main.ebe), a small application |
| [`raven`](vendor/raven/README.md) | Raven 0.3.1, a small C GUI library, built from source for macOS, Linux, Windows, iOS, Android and the browser. | [`hello`](vendor/raven/examples/hello/main.ebe), a window with controls. [`xml`](vendor/raven/examples/xml/main.ebe) builds its window from a document. |
| [`imgui`](vendor/imgui/README.md) | Dear ImGui (a C++ library) through generated declarations, with backends on raylib and on GLFW. | [`explorer`](vendor/imgui_glfw/examples/explorer/main.ebe) on GLFW, [`particles`](vendor/imgui_raylib/examples/particles/main.ebe) on raylib |
| [`sdl3`](vendor/sdl3/README.md) | SDL3, built from source for macOS, Linux, Windows and the browser, with SDL_image, SDL_ttf, SDL_mixer and an ImGui backend. | [`sketch`](vendor/imgui_sdl3/examples/sketch/main.ebe) uses all of them |
| [`box3d`](vendor/box3d/README.md) | The Box3D physics engine, whose callbacks take structs by value. It steps its worlds on a pool of Ebe threads. | [`physics`](vendor/box3d_raylib/examples/physics/main.ebe) with raylib, [`physics`](vendor/gamekit_sdl/examples/physics/main.ebe) with SDL3 and OpenGL |
| [`engine3d`](vendor/engine3d/README.md) | A 3D runtime on raylib for games ported from engines such as Bevy: lighting with cascaded shadows, post-processing, instancing, particles, skinning, split screen. | [`sled`](vendor/engine3d/examples/sled/main.ebe), a sled race with Box3D, on the desktop and in the browser |
| [`wgpu`](vendor/wgpu/README.md) | WebGPU under one API shaped like Rust's wgpu. On the desktop it is wgpu, built from its Rust source. In a web page it is the browser's own WebGPU. | [`triangle`](vendor/wgpu_sdl3/examples/triangle/main.ebe) in an SDL window |
| [`ebegine`](vendor/ebegine/README.md) | A game engine on wgpu and SDL3, for the desktop and for browsers with WebGPU: frame loop, input, sound, 2D, text, game UI, lit meshes with shadows, post-processing. [Moving a game to ebegine](docs/ebegine.md) covers porting from raylib. | [`sled`](vendor/ebegine/examples/sled/main.ebe), the sled race |
| [`tracy`](vendor/tracy/README.md) | The Tracy profiler's client. A program shows its zones, frames and plots in the Tracy GUI while it runs. | [`demo`](vendor/tracy/examples/demo/main.ebe) |
| [`zstd`](vendor/zstd/README.md) | Zstandard compression, built from source. | [`squash`](vendor/zstd/examples/squash/main.ebe) |
| [`lua`](vendor/lua/README.md) | Lua 5.4, embedded and sandboxed. Scripts can call closures and handles, and Lua's errors stay out of Ebe's stack frames. | [`quest`](vendor/lua/examples/quest/main.ebe) |
| [`yarn`](vendor/yarn/README.md) | Runs Yarn Spinner dialogues compiled ahead of time by Yarn Spinner's own compiler, with options, commands, functions, variables and markup. | [`village`](vendor/yarn/examples/village/main.ebe) |
| [`i18n`](vendor/i18n/README.md) | Translations from CSV tables, with `{name}` placeholders, plural forms and the system's language. | [`phrasebook`](vendor/i18n/examples/phrasebook/main.ebe) |
| [`world`](vendor/world/README.md) | An entity store modeled on Bevy's ECS: entities with components of any type, queries, resources, messages, schedules, change detection and a hierarchy. Its registry saves and loads worlds by type description. | |
| [`world_imgui`](vendor/world_imgui/README.md) | Inspects a `world` with Dear ImGui. | [`inspector`](vendor/world_imgui/examples/inspector/main.ebe) |
| [`netcode_world`](vendor/netcode_world/README.md) | Replicates a `world` to clients over `vendor/netcode`, with predicted and interpolated entities, typed messages and a host client. | [`arena`](vendor/netcode_world/examples/arena/main.ebe) |
| [`mcp`](vendor/mcp/README.md) | Lets agents drive a running program over the Model Context Protocol. Tools get JSON Schemas made from `#[reflect]` types, are served over streamable HTTP and run on the program's own thread. A bridge serves clients that start servers on standard input and output. | [`counter`](vendor/mcp/examples/counter/main.ebe) |
| [`tls`](vendor/tls/) | HTTPS and secure WebSockets over OpenSSL. | [`fetch`](vendor/tls/examples/fetch/) |
| [`iroh`](vendor/iroh/README.md) | Peer-to-peer QUIC connections dialed by public key, built from iroh's Rust source. | [`echo`](vendor/iroh/examples/echo/) |

The second `physics` example (with SDL3 and OpenGL) uses the packages that a port moves
to when it leaves raylib (see
[docs/porting-from-rust-bevy.md](docs/porting-from-rust-bevy.md#on-sdl3-and-opengl)).
[Porting a game from Rust and Bevy](docs/porting-from-rust-bevy.md) maps Bevy, Avian, glam
and serde onto these packages. It covers both the vendored ECS and plain structs with
ordered system calls.

---

## Editor support

[`editors/zed`](editors/zed/) holds a Zed extension and [`editors/vscode`](editors/vscode/)
a VS Code extension. Any other editor with an LSP client works by starting `ebe lsp` in
the project directory. The language server provides live diagnostics, hover with types and
signatures, go to definition (including into `core/`), and completion. It also provides
signature help, document symbols, find references, rename, semantic tokens and formatting.
[Editor and LSP setup](docs/editor-setup.md) shows how to build and install the extensions
and configure them.

---

## Architecture

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/readme/pipeline-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/readme/pipeline-light.svg">
    <img alt="Ebe incremental compilation pipeline and shared warm daemon architecture" src="assets/readme/pipeline-light.svg" width="900">
  </picture>
</p>

- One daemon per workspace configuration. The first command in a workspace starts a daemon that owns the
  compiler state and its cache. It listens on a Unix socket, or on a loopback TCP port
  with a secret on Windows. `ebe build`, `ebe run`, `ebe check`, `ebe fmt` and `ebe lsp`
  are thin clients. A daemon serves one compiler build, one target and one selection of
  features, so `--target` or `--features` starts another daemon beside it. Each build of
  `ebe` has its own daemon and cache in `.ebe/builds/`, so an editor and a terminal that
  use different builds never stop each other's daemon. A daemon exits after 15 idle minutes
  (`EBE_DAEMON_IDLE_SECS` changes this). `ebe daemon status` lists the daemons, and
  `ebe daemon stop` stops them.
- A stage cache per file. Each stage result is keyed by a `blake3` fingerprint of its
  inputs. Semantic checks track the declarations and lookups they use, and objects track
  the MIR, layouts and signatures they compile. A restarted daemon resumes directly from
  `redb`.
- Unsaved buffers stay in memory. The language server analyzes live editor buffers without
  touching the disk. Builds always compile the files on disk, and only results for files
  on disk are stored in `redb`.
- Native backends and sharded glue code. Each source file compiles to one object file.
  Monomorphized generics and compiler-derived glue (`==`, hashing, formatting, `clone`,
  `drop`) go into shard objects. The system `cc` driver links them with any cached
  `[native]` archives.
- The core library in Ebe. [`core/`](core/) is embedded in the compiler binary and checked
  like user code, on top of `libc` through `extern "C"`. A program is linked with only the
  parts of `core` it uses.
- Every processor core. Files are parsed, checked and compiled in parallel. A build that
  takes a while shows its progress on one line of the terminal
  (`native   compiling C 87/364  sdl3: SDL_blit.c  12.4s`). `ebe build --timings` shows
  how long each stage took.

[Daemon, stage cache and architecture](docs/daemon-and-architecture.md) describes the
pipeline in detail.

### Workspace layout

| Crate | Role |
|---|---|
| [`ebe-syntax`](crates/ebe-syntax/) | Lexer, error-recovering parser, lossless syntax tree (`rowan`), typed AST |
| [`ebe-fmt`](crates/ebe-fmt/) | Source formatter with one fixed style |
| [`ebe-sema`](crates/ebe-sema/) | Item trees, package scopes, name resolution, type inference, exhaustiveness, IDE queries |
| [`ebe-mir`](crates/ebe-mir/) | MIR lowering, move checking, drop elaboration, monomorphization, derived glue |
| [`ebe-codegen`](crates/ebe-codegen/) | Cranelift and optional LLVM code generation, struct layout, C ABI lowering, linking |
| [`ebe-cache`](crates/ebe-cache/) | `redb`-backed persistent stage cache |
| [`ebe-engine`](crates/ebe-engine/) | Workspace discovery, path dependencies, `[native]` builds, stage orchestration |
| [`ebe-daemon`](crates/ebe-daemon/) | Daemon on a Unix socket (loopback TCP on Windows), `tower-lsp` server, thin-client protocol |
| [`ebe-doc`](crates/ebe-doc/) | The HTML pages of `ebe doc`: Markdown doc comments, highlighted declarations, search index |
| [`ebe`](crates/ebe/) | The `ebe` command-line binary |
| [`ebe-bench`](crates/ebe-bench/) | Compile-time benchmark runner: `ebe` next to `cargo` on the projects in [`benchmarks/`](benchmarks/) |

---

## Development

Run the full workspace test suite:

```bash
cargo test --workspace
```

The [`justfile`](justfile) has the common tasks, and `just` lists them:

- `just build`, `just test` and `just install` work on the compiler with Cranelift only.
- `just build-llvm`, `just test-llvm` and `just install-llvm` work on a compiler with the
  LLVM backend. It is built in `target/llvm-feature`, so the two builds do not replace each
  other. These recipes find LLVM 22 through `LLVM_SYS_221_PREFIX`, or where Homebrew and
  apt.llvm.org install it.
- `just test-vendor` runs the slow tests that build the vendored C libraries.
- `just lint` runs Clippy the way CI does.

The behavior of the language and the core library is tested in Ebe itself. The core
library's tests sit next to its code as `core/**/*_test.ebe` files, and `ebe test --core`
runs them from any project. The language's tests are in the project
[`tests/lang`](tests/lang/). [`tests/ebe_suites.rs`](crates/ebe-engine/tests/ebe_suites.rs)
runs both, with every backend the compiler is built with.

The Rust tests cover:

- the parser, the formatter and the cache
- programs that are compiled and run ([`tests/run.rs`](crates/ebe-engine/tests/run.rs))
- expected diagnostics ([`tests/errors.rs`](crates/ebe-engine/tests/errors.rs))
- incremental and persistent caching ([`tests/packages_and_cache.rs`](crates/ebe-engine/tests/packages_and_cache.rs))
- path dependencies ([`tests/dependencies.rs`](crates/ebe-engine/tests/dependencies.rs))
- native C and Objective-C builds ([`tests/native.rs`](crates/ebe-engine/tests/native.rs))
- C ABI struct passing, checked against `cc` ([`tests/cabi.rs`](crates/ebe-engine/tests/cabi.rs))
- the CLI end to end, the daemon's lifecycle and LSP sessions ([`tests/cli.rs`](crates/ebe/tests/cli.rs))

### Benchmarks

[`benchmarks/`](benchmarks/) holds the same projects written in Ebe and in Rust, from a
single `println` to a quarter of a million generated lines. [`ebe-bench`](crates/ebe-bench/)
times `ebe` against `cargo` on them: cold builds, rebuilds after an edit, and checks. See
[docs/benchmarks.md](docs/benchmarks.md) for the results and how to run them.

---

## Status and limits

- Programs build for the browser with `ebe build --target wasm32-emscripten` (see
  [Building for the browser](docs/packages-and-native/shipping.md#building-for-the-browser)).
- Programs build for iPhones and Android phones with `--target ios`, `ios-sim` and
  `android`, as plain programs or as apps that `ebe run` installs and starts (see
  [Building for iPhone and Android](docs/mobile.md)).
- Programs from both backends carry debug information for lldb and gdb: lines and local
  variables. Windows programs have none yet.

Not implemented yet: user-defined macros, cross-compilation between desktop systems, arm64
Windows, and pseudo-terminals (`term::Pty`) on Windows. See
[current limits](docs/language/formatting-and-limits.md#current-limits) for the language's
limits.

---

## License

Ebe is licensed under either the [Apache License, Version 2.0](LICENSE-APACHE) or the
[MIT license](LICENSE-MIT), at your option. The packages under [`vendor/`](vendor/) bundle
third-party libraries that keep their own licenses. Each license file sits next to the code
it covers.

---

<p align="center">
  <a href="assets/README.md">
    <img src="assets/icon/ebe-icon.svg" alt="Ebe geometric Alpine Ibex mark" width="44">
  </a>
  <br>
  <sub>Brand assets and mascot kit in <a href="assets/README.md"><code>assets/</code></a></sub>
</p>
