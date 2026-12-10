<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/readme/hero-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="assets/readme/hero-light.png">
    <img alt="Ebe programming language — Alpine Ibex mascot and geometric icon" src="assets/readme/hero-light.png" width="840">
  </picture>
</p>

<p align="center">
  <img alt="Compiler: Rust 2024" src="https://img.shields.io/badge/compiler-Rust%202024-141923?style=flat-square&labelColor=202838&color=D95D39">
  <img alt="Backends: Cranelift and LLVM" src="https://img.shields.io/badge/backends-Cranelift%20%2B%20LLVM-141923?style=flat-square&labelColor=202838&color=F2A541">
  <img alt="Stage Cache: redb" src="https://img.shields.io/badge/cache-redb-141923?style=flat-square&labelColor=202838&color=D95D39">
  <img alt="Platforms: macOS, Linux & Windows" src="https://img.shields.io/badge/platforms-macOS%20%7C%20Linux%20%7C%20Windows-141923?style=flat-square&labelColor=202838&color=64748B">
</p>

<p align="center">
  <a href="#a-quick-taste">Tour</a> &middot;
  <a href="#getting-started">Getting Started</a> &middot;
  <a href="#packages-dependencies--native-c-interop">Native &amp; C ABI</a> &middot;
  <a href="#editor-support">Editor Support</a> &middot;
  <a href="#architecture">Architecture</a> &middot;
  <a href="docs/language/README.md">Language Guide</a>
</p>

---

**Ebe** is a small systems programming language with **Rust's syntax** and **Odin's simplicity**: ownership and moves without a borrow checker, monomorphised generics, traits, and `Result` built into the language. The compiler and the language server are **one long-lived per-workspace daemon**, and every compilation intermediate is cached in a [redb](https://www.redb.org) database, so editors and the command line share the same warm state.

### Why Ebe

- **Value semantics & deterministic cleanup** — Single ownership, move checking, `#[copy]` opt-in, destructors, and scoped `defer` without lifetime annotations or a borrow checker.
- **Simple generics & structural defaults** — Monomorphised generics, and traits that any package can implement for any type; `==`, hashing, `.clone()`, and compile-time-checked `{}` formatting are derived structurally for every type.
- **Reflection without a runtime** — `#[reflect]` types are described by read-only tables the compiler writes; `core::reflect` reads, edits and builds values through them, and `core::json` is a serializer written on nothing else.
- **Built-in error handling** — `Result<T, E>`, `Option<T>`, and `?` with automatic single-variant error wrapping into your own error enums.
- **One warm daemon for CLI & LSP** — `ebe check`, `ebe build`, `ebe run`, `ebe fmt`, and `ebe lsp` talk to one per-workspace daemon backed by a `redb` cache.
- **Native speed & direct C/ObjC interop** — Cranelift and optional LLVM native codegen, full C ABI by-value struct passing, path dependencies, and `[native]` C/Objective-C compilation built right into `ebe.toml` (including vendored [raylib](vendor/raylib/), [SDL 3](vendor/sdl3/), [libui](vendor/libui/), [Raven](vendor/raven/), [Dear ImGui](vendor/imgui/), [Box3D](vendor/box3d/) and [tls](vendor/tls/) bindings).
- **Readable core library** — `Vec`, `String`, `Map`, `Option`, `Result`, formatting, math, I/O, threads, reflection and JSON live in [`core/`](core/) and are written in Ebe itself.
- **Networking in the box** — TCP, UDP and Unix sockets, a kqueue/epoll `Poller` for many connections on one thread, URLs, an HTTP/1.1 client and server and WebSocket in `core`; HTTPS and WSS through the vendored [tls](vendor/tls/) package over OpenSSL; peer-to-peer QUIC connections dialled by public key through the vendored [iroh](vendor/iroh/) package, built from iroh's Rust source.

---

## A quick taste

```ebe
use core::io;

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
    fs::write_str("/tmp/out.txt", "hi")?; // io::Error becomes AppError::Io
    Ok(())
}
```

See [docs/language/](docs/language/README.md) for the full language reference, and [`examples/inventory`](examples/inventory/) for a complete multi-package program.

---

## Getting started

**Requirements:** a C compiler driver for linking: `cc` on macOS and Linux, `clang` with the Visual Studio Build Tools on Windows (x86-64).

Install the latest nightly (macOS and Linux on x86-64 and arm64, Windows on x86-64) into `~/.ebe`: the compiler, with the LLVM backend built in, and the [vendor packages](docs/packages-and-native.md#vendor-packages) that `{ vendor = true }` dependencies use. The script checks the download against the release's `SHA256SUMS`; run it again to update:

```bash
curl -fsSL https://ebe.mevlyshkin.com/install.sh | sh
```

```powershell
irm https://ebe.mevlyshkin.com/install.ps1 | iex
```

`EBE_VERSION=nightly-2026-12-05` pins a nightly, `EBE_CHANNEL=stable` installs the latest tagged release, and `EBE_HOME` picks another directory (see [docs/distribution.md](docs/distribution.md)). To build from source instead, with a Rust toolchain:

```bash
cargo install --path crates/ebe
```

To enable LLVM, follow the [LLVM installation instructions](docs/getting-started.md#optional-llvm-backend). With [just](https://just.systems), `just install` and `just install-llvm` do the same.

Create and run your first project:

```bash
ebe new hello
cd hello && ebe run
```

### CLI commands

| Command | What it does |
|---|---|
| `ebe new <name>` | Create a project. `ebe init` uses the current directory. Both support `--lib`, `--template <app\|lib>`, `--template-path`, and `--template-git`. See [project templates](docs/getting-started.md#project-templates). |
| `ebe add <dir or git address> [--tag/--branch/--rev] [--dir]` | Declare a dependency in `ebe.toml` and pin Git sources in `ebe.lock`. `ebe update [names]` refreshes moving refs, and `ebe tree` shows the current pins. See [Git dependencies](docs/packages-and-native.md#git-dependencies). |
| `ebe check` | Report errors and warnings without linking an executable. |
| `ebe build` | Compile to `.ebe/build/<name>` with Cranelift. |
| `ebe build --release --backend llvm` | Build with LLVM O3 when the compiler is installed with LLVM support. |
| `ebe run [args]` | Build and run, forwarding arguments to the binary. |
| `ebe watch [args]` | Build and run, then build again and restart the program whenever a source file changes, like `dotnet watch`. |
| `ebe fetch` | Fetch the git dependencies `ebe.lock` pins (the build commands do it first by themselves). `--offline` and `--locked` work with every command. |
| `ebe test [filters]` | Build and run the `#[test]` functions, each in its own process, several at a time. |
| `ebe fmt [--check] [files]` | Format Ebe sources (defaults to all files under `src/`). |
| `ebe doc [--serve] [--open]` | Write HTML documentation of the project's packages to `.ebe/doc`; `--serve` serves it on this machine and keeps it up to date. |
| `ebe clean` | Stop the daemon and remove everything generated (`.ebe/`). |
| `ebe lsp` | Run the language server over stdio, for editors. |
| `ebe daemon start\|stop\|status` | Inspect or control the workspace background daemon. |

Working with a coding agent? [Use Ebe with your coding agent](docs/agents.md) covers the Agent Skill in [`skills/ebe/`](skills/ebe/SKILL.md), `ebe doc show` and the documentation as Markdown.

---

## Packages, dependencies & native C interop

A project is a directory with an `ebe.toml` and a `src/` tree. Every directory under `src/` is a **package**; all files in a directory share one namespace, and items/fields are package-private unless marked `pub`.

### Dependencies

Projects import sibling packages by path, packages from git repositories, and the packages that come with the compiler (everything under [`vendor/`](vendor/)) with `vendor = true`. Imports are explicit and non-transitive:

```toml
[package]
name = "game"
version = "0.1.0"

[dependencies]
raylib = { vendor = true }
geo = { path = "../geo" }
```

### Native C & Objective-C libraries (`[native]`)

Any package can declare C (`.c`), C++ (`.cpp`) or Objective-C (`.m`) sources, headers, defines, flags, system libraries (by name or through `pkg-config`), and macOS frameworks directly in `ebe.toml` — with optional `[native.macos]`, `[native.linux]`, `[native.windows]`, `[native.ios]` and `[native.android]` overrides. Ebe compiles them into cached static archives (`.a`, `.lib` on Windows) and only rebuilds when a source, header, or manifest option changes.

`extern "C"` functions support passing and returning `#[copy]` structs **by value** using the platform C ABI. For a complete real-world example, see [`vendor/raylib/`](vendor/raylib/ebe.toml), which compiles raylib 6.2 from source and wraps it in idiomatic Ebe.

C can call back into Ebe as well: a named function is passed wherever C expects a function pointer, and closures travel behind the usual `void *data`. [`vendor/libui/`](vendor/libui/README.md) builds a native GUI toolkit this way (AppKit on macOS, GTK 3 on Linux, Win32 on Windows), and [`vendor/libui/examples/ledger/`](vendor/libui/examples/ledger/main.ebe) is a small application written with it. [`vendor/raven/`](vendor/raven/README.md) builds Raven 0.3.1, a lightweight C GUI library, for macOS, Linux, Windows, iOS, Android and the browser, from its sources; [`vendor/raven/examples/hello/`](vendor/raven/examples/hello/main.ebe) is a small window with controls, and [`vendor/raven/examples/xml/`](vendor/raven/examples/xml/main.ebe) builds its window from a document. [`vendor/imgui/`](vendor/imgui/README.md) binds Dear ImGui, a C++ library, through generated declarations, with backends on raylib and on GLFW; [`vendor/imgui_glfw/examples/explorer/`](vendor/imgui_glfw/examples/explorer/main.ebe) and [`vendor/imgui_raylib/examples/particles/`](vendor/imgui_raylib/examples/particles/main.ebe) use them. [`vendor/sdl3/`](vendor/sdl3/README.md) builds SDL 3 from source for macOS, Linux, Windows and the browser, with SDL_image, SDL_ttf, SDL_mixer and an ImGui backend beside it; [`vendor/imgui_sdl3/examples/sketch/`](vendor/imgui_sdl3/examples/sketch/main.ebe) uses all of them. [`vendor/box3d/`](vendor/box3d/README.md) builds the Box3D physics engine, whose callbacks take structs by value, and steps its worlds on a pool of Ebe threads; [`vendor/box3d_raylib/examples/physics/`](vendor/box3d_raylib/examples/physics/main.ebe) draws one with raylib, and [`vendor/gamekit_sdl/examples/physics/`](vendor/gamekit_sdl/examples/physics/main.ebe) on SDL3 and OpenGL, with the packages a port moves to off raylib ([docs/porting-from-rust-bevy.md](docs/porting-from-rust-bevy.md#on-sdl3-and-opengl)). [`vendor/engine3d/`](vendor/engine3d/README.md) is a 3D runtime on raylib for games ported from engines such as Bevy (lighting with cascaded shadows, post-processing, instancing, particles, skinning, split screen); [`vendor/engine3d/examples/sled/`](vendor/engine3d/examples/sled/main.ebe) races sleds down a mountain with it and Box3D, on the desktop and in the browser. [`vendor/wgpu/`](vendor/wgpu/README.md) is WebGPU: wgpu, built from its Rust source, on the desktop and the browser's own in a page, under one API shaped like Rust's wgpu; [`vendor/wgpu_sdl3/examples/triangle/`](vendor/wgpu_sdl3/examples/triangle/main.ebe) draws with it in an SDL window. [`vendor/ebegine/`](vendor/ebegine/README.md) is a game engine on it and SDL 3 (a frame loop, input, sound, 2D, text, a game UI, lit meshes with shadows, post-processing) for the desktop and for browsers with WebGPU; [`vendor/ebegine/examples/sled/`](vendor/ebegine/examples/sled/main.ebe) is the sled race on it, and [docs/ebegine.md](docs/ebegine.md) says how a game moves to it from raylib. [`vendor/tracy/`](vendor/tracy/README.md) builds the Tracy profiler's client, so a program shows its zones, frames and plots in the Tracy GUI while it runs ([`vendor/tracy/examples/demo/`](vendor/tracy/examples/demo/main.ebe)). [`vendor/zstd/`](vendor/zstd/README.md) builds Zstandard compression from source ([`vendor/zstd/examples/squash/`](vendor/zstd/examples/squash/main.ebe)). [`vendor/lua/`](vendor/lua/README.md) embeds Lua 5.4, sandboxed, with closures and handles scripts call and Lua's errors kept out of Ebe's frames ([`vendor/lua/examples/quest/`](vendor/lua/examples/quest/main.ebe)). [`vendor/yarn/`](vendor/yarn/README.md) runs Yarn Spinner dialogues compiled ahead by Yarn Spinner's own compiler, with options, commands, functions, variables and markup ([`vendor/yarn/examples/village/`](vendor/yarn/examples/village/main.ebe)). [`vendor/i18n/`](vendor/i18n/README.md) reads translations from CSV tables, with `{name}` slots, plural forms and the system's language ([`vendor/i18n/examples/phrasebook/`](vendor/i18n/examples/phrasebook/main.ebe)). [`vendor/world/`](vendor/world/README.md) is an entity store after Bevy's ECS: entities with components of any types, queries, resources, messages, schedules, change detection and a hierarchy, with a registry that saves and loads by description; [`vendor/world_imgui/`](vendor/world_imgui/README.md) inspects one with Dear ImGui ([`vendor/world_imgui/examples/inspector/`](vendor/world_imgui/examples/inspector/main.ebe)), and [`vendor/netcode_world/`](vendor/netcode_world/README.md) replicates one to clients over `vendor/netcode`, with predicted and interpolated entities, typed messages and a host client ([`vendor/netcode_world/examples/arena/`](vendor/netcode_world/examples/arena/main.ebe)). [`vendor/mcp/`](vendor/mcp/README.md) lets agents drive a running program over the Model Context Protocol: tools with JSON Schemas made from `#[reflect]` types, served over streamable HTTP and run on the program's own thread, and a bridge for clients that start servers on standard input and output ([`vendor/mcp/examples/counter/`](vendor/mcp/examples/counter/main.ebe)).

[Porting a game from Rust and Bevy](docs/porting-from-rust-bevy.md) maps Bevy, Avian, glam and serde onto these packages. It covers both the vendored ECS and plain structs with ordered system calls.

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

---

## Editor support

Run `just build-extensions` from the repository root to build both extensions, or use the individual commands below.

[`editors/zed`](editors/zed/) is a Zed extension. `just build-zed` builds `editors/zed/extension.wasm` and requires the `wasm32-wasip2` Rust target (`rustup target add wasm32-wasip2`). Install it with **zed: install dev extension** and select `editors/zed`. Zed builds the Tree-sitter grammar during installation. Keep `ebe` on your `PATH`. For compiler-accurate highlighting, enable semantic tokens in Zed's settings:

```json
{
  "languages": {
    "Ebe": {
      "semantic_tokens": "combined"
    }
  }
}
```

Zed follows the target and features from the workspace’s most recent `ebe run`, `ebe build`, or
`ebe bundle`. To pin Zed to a configuration, add this to the project’s `.zed/settings.json`
and restart the language server:

```json
{
  "lsp": {
    "ebe": {
      "settings": {
        "configuration": {
          "target": "ios-sim",
          "features": ["editor"],
          "noDefaultFeatures": true
        }
      }
    }
  }
}
```

Omitted fields use the host target and manifest default features. Set `configuration` to
`null` to resume following builds. From the project directory, `ebe lsp current` shows the
workspace selection and `ebe lsp select` changes it without building.

[`editors/vscode`](editors/vscode/) is a VS Code extension. Build it with `just build-vscode` and install it with `code --install-extension editors/vscode/ebe-0.1.0.vsix` (`ebe` must be on your `PATH`, or set `ebe.path`). Besides the language server it adds Run/Build/Check/Test commands and tasks, and a **Run test** lens above `#[test]` functions.

Any other LSP-capable editor works by launching `ebe lsp` in the project directory. The language server provides live diagnostics, hover types/signatures, go-to-definition (including into `core/`), completion, signature help, document symbols, find references, rename, semantic tokens, and formatting.

---

## Architecture

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/readme/pipeline-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/readme/pipeline-light.svg">
    <img alt="Ebe incremental compilation pipeline and shared warm daemon architecture" src="assets/readme/pipeline-light.svg" width="900">
  </picture>
</p>

- **One daemon per workspace.** The first command in a workspace starts a daemon that owns the compiler state and its cache, listening on a Unix socket (a loopback TCP port with a secret on Windows). `ebe build`, `ebe run`, `ebe check`, `ebe fmt`, and `ebe lsp` are thin clients. The daemon exits after 15 idle minutes (`EBE_DAEMON_IDLE_SECS`). Each build of `ebe` has its own daemon and cache in `.ebe/builds/`, so an editor and a terminal using different builds never stop each other's.
- **Per-file stage cache.** Each stage result is keyed by a `blake3` fingerprint of its inputs. Semantic checks track the declarations and lookups they use, and objects track the MIR, layouts, and signatures they compile. A restarted daemon resumes directly from `redb`.
- **Unsaved buffers stay in memory.** The language server analyses live editor buffers without touching disk; builds always compile on-disk files, and only on-disk results are persisted to `redb`.
- **Native backends & sharded glue.** Each source file compiles to one object file; monomorphised generics and compiler-derived glue (`==`, hashing, formatting, `clone`, `drop`) are emitted into shard objects and linked with the system `cc` driver alongside any cached `[native]` archives.
- **Core library in Ebe.** [`core/`](core/) is embedded in the compiler binary and checked like user code, on top of `libc` via `extern "C"`. A program is linked with the part of it that it uses.
- **Every core.** Files are parsed, checked and compiled side by side. A build that takes a while shows what it is doing on one line of the terminal (`native   compiling C 87/364  sdl3: SDL_blit.c  12.4s`), and `ebe build --timings` shows where the time of a command went.

### Workspace layout

| Crate | Role |
|---|---|
| [`ebe-syntax`](crates/ebe-syntax/) | Lexer, error-recovering parser, lossless syntax tree (`rowan`), typed AST |
| [`ebe-fmt`](crates/ebe-fmt/) | Opinionated source formatter |
| [`ebe-sema`](crates/ebe-sema/) | Item trees, package scopes, name resolution, type inference, exhaustiveness, IDE queries |
| [`ebe-mir`](crates/ebe-mir/) | MIR lowering, move checking, drop elaboration, monomorphisation, derived glue |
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

The [`justfile`](justfile) has the common tasks; `just` lists them. `just build`, `just test`
and `just install` work on the Cranelift-only compiler, and `just build-llvm`,
`just test-llvm` and `just install-llvm` on one with the LLVM backend, built in
`target/llvm-feature` so the two builds do not replace each other. The LLVM recipes find
LLVM 22 through `LLVM_SYS_221_PREFIX`, or where Homebrew and apt.llvm.org install it.
`just test-vendor` runs the slow tests that build the vendored C libraries, `just lint` runs
clippy as CI does.

The behaviour of the language and the core library is tested in Ebe itself: the core
library's tests sit next to its code as `core/**/*_test.ebe` files (`ebe test --core` runs
them from any project), and the language's in the project [`tests/lang`](tests/lang/).
[`tests/ebe_suites.rs`](crates/ebe-engine/tests/ebe_suites.rs) runs both, with every backend
the compiler is built with.

The Rust tests cover the parser, formatter, and cache; compile-and-run programs ([`tests/run.rs`](crates/ebe-engine/tests/run.rs)); expected diagnostics ([`tests/errors.rs`](crates/ebe-engine/tests/errors.rs)); incremental and persistent caching ([`tests/packages_and_cache.rs`](crates/ebe-engine/tests/packages_and_cache.rs)); path dependencies ([`tests/dependencies.rs`](crates/ebe-engine/tests/dependencies.rs)); native C/ObjC builds ([`tests/native.rs`](crates/ebe-engine/tests/native.rs)); C ABI struct passing checked against `cc` ([`tests/cabi.rs`](crates/ebe-engine/tests/cabi.rs)); and end-to-end CLI, daemon lifecycle, and LSP sessions ([`tests/cli.rs`](crates/ebe/tests/cli.rs)).

### Benchmarks

[`benchmarks/`](benchmarks/) holds the same projects written in Ebe and in Rust, from a single `println` to a quarter of a million generated lines, and [`ebe-bench`](crates/ebe-bench/) times `ebe` against `cargo` on them: cold builds, rebuilds after an edit, and checks. See [docs/benchmarks.md](docs/benchmarks.md) for the results and how to run them.

---

## Status and limits

Programs build for the browser with `ebe build --target wasm32-emscripten` (see [Building for the browser](docs/packages-and-native.md#building-for-the-browser)), and for iPhones and Android phones with `--target ios`, `ios-sim` and `android`, as plain programs or as apps that `ebe run` installs and starts (see [Building for iPhone and Android](docs/mobile.md)). Programs carry debug information for lldb and gdb: lines and local variables, from both backends (none on Windows yet). Not implemented yet: user-defined macros, cross-compilation between desktop systems, ARM64 Windows, and pseudo-terminals (`term::Pty`) on Windows. See [current limits](docs/language/formatting-and-limits.md#current-limits) for current language details.

---

## License

Ebe is licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option. The packages under [`vendor/`](vendor/) bundle third-party libraries that keep their own licences; each sits next to the code it covers.

---

<p align="center">
  <a href="assets/README.md">
    <img src="assets/icon/ebe-icon.svg" alt="Ebe geometric Alpine Ibex mark" width="44">
  </a>
  <br>
  <sub>Brand assets &amp; mascot kit in <a href="assets/README.md"><code>assets/</code></a></sub>
</p>
