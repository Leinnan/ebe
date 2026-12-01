# Getting Started with Ebe

Install the `ebe` compiler, create your first project, and learn the core CLI commands.

## Prerequisites

- A **Rust toolchain** (`cargo` / `rustc`, Rust 2024 edition), only to build the compiler from source.
- A **C compiler driver** for linking executables and compiling optional `[native]` C/C++/Objective-C dependencies: `cc` on macOS and Linux. On Windows, install the [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) (the "Desktop development with C++" workload, for the linker, the C library and the Windows SDK) and [LLVM](https://github.com/llvm/llvm-project/releases), whose `clang` Ebe uses as its driver. `CC` picks another driver.
- **Supported hosts:** macOS (`arm64` / `x86-64`), Linux (`arm64` / `x86-64`) and Windows (`x86-64`).

## Install the compiler

Install a release into `~/.ebe/bin` (the script checks the download against the release's
`SHA256SUMS`, and says how to put the directory on your `PATH`):

```bash
curl -fsSL https://raw.githubusercontent.com/ebe-lang/ebe/main/install.sh | sh
```

On Windows, in PowerShell (this also adds the directory to your `PATH`):

```powershell
irm https://raw.githubusercontent.com/ebe-lang/ebe/main/install.ps1 | iex
```

`EBE_VERSION` installs a given version (`EBE_VERSION=0.2.0`), `EBE_HOME` installs somewhere
other than `~/.ebe`, and `EBE_DIST_URL` downloads from a mirror. Release binaries generate
code with Cranelift; for the LLVM backend, and for the browser target, build from source as
below.

Or clone the repository and install the `ebe` binary onto your `PATH` from source:

```bash
git clone https://github.com/ebe-lang/ebe.git
cd ebe
cargo install --path crates/ebe
```

With [just](https://just.systems) installed, `just install` does the same (`just` lists the
other tasks of the repository).

Verify the installation:

```bash
ebe --version
```

## Optional LLVM backend

Enable the LLVM backend when installing Ebe from this repository. It needs LLVM 22.1 development libraries and the matching `llvm-config`. Set `LLVM_SYS_221_PREFIX` to the directory containing `bin/llvm-config`.

On Apple Silicon, Homebrew provides the required LLVM development libraries.

```bash
brew install llvm@22
export LLVM_SYS_221_PREFIX="$(brew --prefix llvm@22)"
cargo install --path crates/ebe --features llvm
```

Or `just install-llvm`, which finds Homebrew's or apt.llvm.org's LLVM 22 by itself when
`LLVM_SYS_221_PREFIX` is unset. The LLVM-enabled `ebe` replaces one installed without it.

On Windows, use an LLVM 22.1 build that includes `llvm-config` (the `clang+llvm-22.1.*-x86_64-pc-windows-msvc` archive of a release, or conda-forge's `llvmdev`) and point `LLVM_SYS_221_PREFIX` at it.

Use the corresponding LLVM 22 development package on Linux. For example, with `llvm-22-dev` from apt.llvm.org, use `LLVM_SYS_221_PREFIX=/usr/lib/llvm-22`. If Ebe links LLVM dynamically, the Ebe compiler and daemon need the matching LLVM shared libraries on the runtime library search path. The compiled Ebe executable uses the normal system linker and runtime.

Select LLVM explicitly when building or running an Ebe project.

```bash
ebe build --release --backend llvm
ebe run --release --backend llvm -- program-argument
```

The LLVM release profile runs LLVM's O3 optimization pipeline on each object unit. `--backend llvm` by itself uses O0. Cranelift remains the default for both profiles and uses its existing optimization settings. An explicit LLVM request requires an LLVM-enabled compiler.

The default build writes `.ebe/build/<name>`. Other profiles and backends write `.ebe/build-variants/<profile>/<backend>/<name>`, so a release build can sit beside a development build in the same workspace.

## Create and run your first project

Scaffold a new workspace with `ebe new`:

```bash
ebe new hello
cd hello
ebe run
```

`ebe new hello` creates three files:

```text
hello/
├── .gitignore      # ignores .ebe/
├── ebe.toml        # package manifest ([package] name & version)
└── src/
    └── main.ebe    # root package with fn main()
```

The first `ebe run` automatically starts a background per-workspace compiler daemon, compiles `src/main.ebe` via Cranelift, caches the stage outputs in `.ebe/builds/<build>/cache.redb`, links `.ebe/build/hello`, and executes it. Subsequent runs reuse warm state from the daemon and `redb` cache.

## Watching

`ebe watch` builds and runs the program, and goes on watching the files it is made from: the
sources of the project and of its dependencies, `ebe.toml`, and the files `include_str` and
`include_bytes` read. When one changes it builds again and starts the new program in place of
the old one, much as `dotnet watch` and `cargo watch -x run` do:

```text
$ ebe watch
ebe watch: builds and runs the program again when its files change; Ctrl-C stops
ebe watch: started hello (built in 52 ms)
Hello, world!
ebe watch: hello exited; waiting for a change to start it again
ebe watch: a file changed; building
ebe watch: started hello (built in 47 ms)
Hello, Ebe!
```

- A build that fails prints its errors and leaves the running program alone; the next change
  tries again.
- A change that leaves the executable as it was, such as a comment, does not restart the
  program. Files that are no part of the build (notes, assets the program loads itself) are
  not watched.
- A program that ends is started again by the next change.
- To restart, the old program is sent `SIGTERM` and killed if it is still running three
  seconds later (on Windows it is ended at once).
- Ctrl-C stops the program and the watch. `--clear` clears the terminal before each build.
  Arguments after `--` go to the program, and `--release`, `--backend` and `--bin` work as
  for `ebe run`.

### Keeping state across restarts

A restart starts the program from nothing. `core::hot` keeps what it should not lose (the
level a game is on, a form half filled in) for the next build:

```ebe
use core::hot;

#[reflect]
struct Game { level: i32, score: i32, player: Vec2 }

fn main() {
    let mut game = Game::new();
    while !raylib::window_should_close() {
        hot::keep("game", &mut game);
        // ... update and draw a frame
    }
}
```

The first `hot::keep` of a name reads into the value what the last build saved under that
name. When `ebe watch` restarts the program it asks it to stop (with `SIGTERM`); the next
calls of `hot::keep` save each value, and the program ends once a name comes round again,
when everything kept in a round of the loop is saved. `ebe watch` says what it carried over:
`restarted game (built in 71 ms), keeping game`.

The kept type is `#[reflect]` and goes through JSON field by field, so the struct may change
between builds: a new field starts with the value the new build gives it, a removed one is
forgotten, and one whose type changed keeps its new value, with a note on standard error.
Keep plain data; handles to windows, textures and sockets mean nothing to the next build,
which makes them again. Outside `ebe watch`, and on Windows, `hot::keep` does nothing.

### Patching the running program (`--hot`)

`ebe watch --hot` changes the running program instead of restarting it, when it can. On macOS
and Linux it makes a hot build, in which every function of the project and of its path
dependencies is called through a slot. An edit inside functions is compiled into a patch, a
small library linked against the running program, which the program loads on a thread of its
own; the slots of the changed functions are then pointed at the new code. The window, the
state and the open sockets stay as they were:

```text
$ ebe watch --hot
ebe watch: started game (built in 212 ms)
ebe watch: a file changed; building
ebe watch: patched game: Player::jump, gravity (built in 48 ms)
```

Calls made after the patch run the new code: direct calls, function pointers and the methods
of `dyn` values made before it alike. A call already running finishes in the old code, so a
loop that never returns keeps its old body, and `main` is restarted when it changes. A
closure made before the patch keeps its old code; the next one made runs the new.

What a patch cannot change starts the program again, as `ebe watch` does without `--hot`
(with `core::hot` keeping what it keeps), and says why:

- the fields or variants of a type, or the signature of a function;
- a function or a type added or removed before others in its file (adding at the end of a
  file patches);
- a generic function's code, the value of a `static` or of a constant that is not a number;
- `main`, `ebe.toml`, or the native C code.

A program that would rather take patches at a moment of its choosing calls `hot::poll()`
there, once a frame for a game; from then on patches wait for it, and it says whether one
came, for reloading what depends on the code. A hot build is a development build made with
Cranelift; `ebe build --hot` makes one in `.ebe/build-hot/`.

The daemon does the watching, with the same file-system notifications that keep an editor's
diagnostics up to date, so a watch adds no polling. In VS Code, **Ebe: Watch** runs it as a
background task whose problems are those of the latest build.

## CLI reference

Every command except `new` is a thin client talking to the workspace daemon over a Unix socket (a loopback TCP port on Windows):

| Command | Description |
|---|---|
| `ebe new <name> [--lib]` | Create a new project directory (`ebe.toml`, `.gitignore`, `src/main.ebe`); `--lib` makes a library, `src/<name>.ebe` with a function and `src/<name>_test.ebe` with a test of it. |
| `ebe init [--lib] [--name <name>]` | Make the current directory a project, keeping the files that are there. |
| `ebe add <source> [--name <name>] [--tag <t> \| --branch <b> \| --rev <r>] [--dir <d>]` | Add a dependency to `ebe.toml`: `source` is a directory (written relative to the project) or a git address, which is fetched. The dependency is named after its package. |
| `ebe update [names]` | Resolve the branches and tags of git dependencies (all of them, or those named) again and record the new commits in `ebe.lock`. |
| `ebe tree` | Show the dependencies as a tree, with where each comes from and the commit a git one is pinned to. |
| `ebe check [--format json]` | Parse, resolve, type-check, and move-check without linking an executable. `--format json` (also on `build`, and as `--message-format json`) prints the diagnostics as JSON; see below. |
| `ebe build [--release] [--backend <backend>]` | Compile and link the executable. The backend is `cranelift` or `llvm`. |
| `ebe run [--release] [--backend <backend>] [-- args]` | Build and run the executable, forwarding `args`. Use `--` before program flags that match Ebe flags. |
| `ebe watch [--release] [--backend <backend>] [--clear] [-- args]` | Build and run the program, then build it again whenever a file it is made from changes and restart it with the new build. See [Watching](#watching). |
| `ebe test [filters] [--exact] [--skip <text>] [-j <n>] [--timeout <secs>] [--list] [--format json]` | Build and run the project's `#[test]` functions, each in its own process and several at a time; filters select tests by name. See [tests](language/tests-and-docs.md#tests). `--no-run` builds them and prints how to run each one alone (the program, its argument and environment; JSON with `--format json`), for a debugger. `--doc` runs the examples in doc comments instead (see [documentation](language/tests-and-docs.md#documentation)). |
| `ebe fmt [--check] [files]` | Format Ebe sources (defaults to all files under `src/`; `--check` exits with `1` if changes are needed). `ebe fmt -` (or `--stdin`) formats standard input to standard output, and files outside any project are formatted without a daemon. |
| `ebe doc [--serve] [--port <port>] [--open] [--deps \| --core]` | Write HTML documentation of the project's packages to `.ebe/doc` (`--deps` adds its dependencies; `--core` documents the core library in `.ebe/doc-core`). `--serve` serves it at `http://127.0.0.1:8765/` and brings it up to date whenever a page is loaded; `--open` shows it in the browser. See [documentation](language/tests-and-docs.md#documentation). |
| `ebe fetch` | Fetch the [git dependencies](packages-and-native.md#git-dependencies) that are missing, as `ebe.lock` pins them. `build`, `run`, `check`, `test` and `doc` do this first by themselves; `--offline` and `--locked` (for any command) keep them from fetching or from changing `ebe.lock`. |
| `ebe clean` | Stop the workspace daemon and remove `.ebe/` (cache, build output, logs, documentation). |
| `ebe lsp` | Run the language server over stdio (launched by editors such as Zed and VS Code). |
| `ebe completions <shell>` | Print a completion script for `bash`, `zsh`, `fish`, `elvish` or `powershell`: `ebe completions zsh > ~/.zfunc/_ebe`. |
| `ebe daemon start [--root <dir>]` | Run the workspace daemon in the foreground. |
| `ebe daemon status` | Show whether a daemon is running for the current workspace. |
| `ebe daemon stop` | Stop the running workspace daemon. |

### Diagnostics for tools

`ebe check --format json` and `ebe build --format json` print one JSON object for each
diagnostic, then one with the totals:

```json
{"type":"diagnostic","severity":"error","code":"not-mut","message":"cannot assign to `x`: it is not declared `mut`","file":"src/main.ebe","span":{"line":3,"column":5,"end_line":3,"end_column":6,"start":31,"end":32},"notes":[]}
{"type":"result","errors":1,"warnings":0,"output":null}
```

The `code` says what kind of problem it is, for the diagnostics a tool may want to act on
(the language server sends the same codes, with what a quick fix needs):

| Code | Diagnostic |
|---|---|
| `unknown-name` | No item, variable, field or type of that name is in scope. |
| `not-mut` | A variable is changed but not declared `mut`. |
| `unneeded-mut` | A variable is declared `mut` and never changed. |
| `unused-variable`, `unused-import` | Nothing reads the variable, or uses the import. |
| `non-exhaustive` | A `match` does not cover every value. |
| `unreachable` | Code or a pattern that can never run. |
| `mismatched-types` | A value of one type where another is expected. |
| `no-method` | The type has no method of that name. |
| `private` | An item, method or field that is not public where it is used. |

Other diagnostics have no code (`null`).

## Explore the multi-package example

`examples/shapes` is a tour of traits: impls, bounds, operators, iterators and trait objects.

`examples/threads` is a tour of threads: a loop spread over every processor, a pool, workers
that report over a channel, a value behind a lock and a static counter. `examples/server` is
a small TCP server that many clients can talk to at once.

The repository includes a multi-package tour in `examples/inventory` covering packages, structs, enums, `Result` error propagation with `?`, collections (`Vec`, `String`, `Map`), `drop`, and `defer`:

```bash
cd examples/inventory
ebe run
```

## Debugging

Programs carry DWARF debug information, from either backend, so lldb and gdb can stop at a
line, step, show a backtrace with the places in the source, and show the values of
variables (`frame variable` in lldb, `info locals` in gdb): numbers, structs, tuples, arrays,
`str` and slices as an address and a length, enums as their tag and their variants.

```bash
ebe build
lldb .ebe/build/hello          # or: gdb .ebe/build/hello
(lldb) breakpoint set --file main.ebe --line 4
(lldb) run
(lldb) bt
```

On Linux the information is in the program; on macOS it stays in the object files (in archives) under
`.ebe/builds/`, which the program points the debugger to (run `dsymutil` on the program to
gather it into a `.dSYM` that can be moved with it). `EBE_DEBUG_INFO=0` builds without it.
Windows, whose debuggers read CodeView, and the browser get none yet.

A panic says where it happened. With `EBE_BACKTRACE=1` it also lists the functions it
happened in, innermost first:

```text
$ EBE_BACKTRACE=1 ebe run
panic at src/main.ebe:2: index out of bounds: the length is 1 but the index is 5
stack backtrace:
   0: inner
   1: middle
   2: main
```

A release build has inlined some functions into others, so it lists fewer.

## Next steps

- Read the [Language Reference](language/README.md) for types, ownership, `Result`, generics, and `core/`.
- Configure your editor in [Editor & LSP Setup](editor-setup.md).
- Learn about path dependencies and C interop in [Packages, Dependencies & Native C](packages-and-native.md).
