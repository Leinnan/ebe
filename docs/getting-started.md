# Getting started with Ebe

This guide is for programmers trying Ebe for the first time. It shows how to install the
`ebe` compiler, create and run a project, rebuild it automatically while you edit, and use
the commands of the `ebe` command-line tool and a debugger.

## Requirements

- A supported host: macOS (arm64 or x86-64), Linux (arm64 or x86-64) or Windows (x86-64).
- A C compiler driver. Ebe uses it to link executables and to compile the optional
  `[native]` C, C++ and Objective-C dependencies of a package. On macOS and Linux this is
  `cc`. Set `CC` to use another driver.
- On Windows, install two things instead of `cc`:
  - The [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)
    with the "Desktop development with C++" workload. It provides the linker, the C library
    and the Windows SDK.
  - [LLVM](https://github.com/llvm/llvm-project/releases). Ebe uses its `clang` as the C
    compiler driver.

Once the compiler is installed, `ebe doctor` checks these tools and the optional ones
(pkg-config, Cargo, Emscripten, a debugger). `ebe doctor --target ios` or
`ebe doctor --target android` also checks what building for a phone needs.

## Install the compiler

The install script downloads the latest nightly build into `~/.ebe`. It checks the download
against the release's `SHA256SUMS` file and tells you how to add `~/.ebe/bin` to your
`PATH`. Run it again to update.

```bash
curl -fsSL https://ebe.mevlyshkin.com/install.sh | sh
```

On Windows, run this in PowerShell. The script also adds the directory to your `PATH`.

```powershell
irm https://ebe.mevlyshkin.com/install.ps1 | iex
```

A nightly contains three things:

- The compiler, with the LLVM backend built in. The LLVM backend is what builds for the
  browser and for phones.
- The vendor packages, which `{ vendor = true }` dependencies use.
- The licenses of the compiler and the vendor packages.

These environment variables change what the script installs:

| Variable | Effect |
|---|---|
| `EBE_VERSION` | Installs that release, for example `EBE_VERSION=nightly-2026-12-05`. |
| `EBE_CHANNEL=stable` | Installs the latest tagged release instead of the latest nightly. |
| `EBE_HOME` | Installs into that directory instead of `~/.ebe`. |
| `EBE_DIST_URL` | Downloads from a mirror. |

[Distribution](distribution.md) describes them in full.

Check that the compiler is on your `PATH`:

```bash
ebe --version
```

## Create and run your first project

`ebe new` creates a project in a new directory:

```bash
ebe new hello
cd hello
ebe run
```

`ebe new hello` creates these files:

```text
hello/
├── AGENTS.md       # Ebe commands and documentation for coding agents
├── .gitignore      # ignores .ebe/
├── ebe.toml        # package manifest ([package] name & version)
└── src/
    └── main.ebe    # root package with fn main()
```

The first `ebe run` starts a compiler daemon for the workspace in the background. The
daemon compiles `src/main.ebe` with Cranelift and caches the output of each stage in
`.ebe/builds/<build>/cache.redb`. Then it links `.ebe/build/hello` and runs it. Later runs
reuse the daemon's warm state and the `redb` cache.

## Project templates

`ebe new` creates a directory of the given name. `ebe init` turns the current directory
into a project and takes the project's name from the directory, unless you pass `--name`.
Both commands accept the same template options:

```bash
ebe new sample_lib --template lib
ebe new demo --template-path ./starters/app
ebe new demo --template-git https://example.com/ebe-starters.git --branch stable --dir starters/app
ebe init --name demo --template-git https://example.com/ebe-starters.git --rev 3f2c1a9b --dir starters/app
```

The built-in templates are `app` (the default) and `lib`. `--lib` is short for
`--template lib`.

A Git template uses the repository's default branch, unless you pass one of `--branch`,
`--tag` or `--rev`. Ebe prints the full commit it used. `--offline` uses only the Git refs
and objects that Ebe has already cached.

To make your own template, start from an Ebe project that has an `ebe.toml`. When Ebe
creates a project from it:

- Ebe sets `[package].name` to the new project's name.
- Ebe replaces `{{project_name}}` in file names, directory names and UTF-8 text files. If
  the token appears in an Ebe identifier, choose a project name with underscores.
- Ebe copies binary files and `ebe.lock` unchanged. If you ship an `ebe.lock`, write the
  dependency refs in it literally.
- Ebe skips Git metadata and Ebe caches. A template may contain only regular files and
  directories.
- With `ebe init`, an explicit local or Git template may add files to directories that
  already exist. If a file of the template conflicts with an existing file, the command
  fails before it copies anything.

Run `ebe fetch` to download the dependencies ahead of time, or let the first build fetch
them. Both use the pins in an `ebe.lock` that came with the template.

## Watching

`ebe watch` builds and runs the program, then watches the files the program is built from.
These are the sources of the project and its dependencies, `ebe.toml`, and the files that
`include_str` and `include_bytes` read. When one of them changes, `ebe watch` builds again
and replaces the running program with the new build. It works like `dotnet watch` and
`cargo watch -x run`.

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

- If a build fails, `ebe watch` prints the errors and leaves the running program alone.
  The next change tries again.
- A change that does not change the executable, such as an edit to a comment, does not
  restart the program.
- Files that are not part of the build are not watched, for example notes, or assets that
  the program loads at run time.
- If the program exits, the next change starts it again.
- To restart the program, `ebe watch` sends it `SIGTERM` and kills it if it is still
  running three seconds later. On Windows it ends the program at once.
- Ctrl-C stops the program and the watch.
- `--clear` clears the terminal before each build.
- Arguments after `--` go to the program. `--release`, `--profile`, `--backend`, `--bin`,
  [`--leaks`](language/debugging-memory.md#failing-a-program-that-leaks) and
  [`--heap`](language/debugging-memory.md#find-memory-that-grows) work as they do
  for `ebe run`.

The daemon does the watching. It uses the same file-system notifications that keep an
editor's diagnostics up to date, so a watch does not poll. In VS Code, the command
**Ebe: Watch (Run, and Restart on Changes)** runs `ebe watch` as a background task, and
the Problems panel shows the errors of the latest build.

### Keeping state across restarts

A restart starts the program from scratch. `core::hot` saves the values you do not want to
lose, such as the level a game is on or a half-filled form, and gives them to the next
build:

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

Call `hot::keep` once per iteration of the program's main loop for each value to keep:

1. The first call for a name reads the value that the last build saved under that name
   into the variable.
2. When `ebe watch` restarts the program, it first sends `SIGTERM`. After that, each call
   to `hot::keep` saves its value.
3. When a name comes round a second time, every value of the loop has been saved, and the
   program exits.

`ebe watch` reports which values it carried over:
`restarted game (built in 71 ms), keeping game`.

The kept type must be marked `#[reflect]`. Its value is saved as JSON and read back field
by field, so the struct may change between builds:

- A field the new build added keeps the value the new build gave it.
- The saved value of a field the new build removed is ignored.
- A field whose type changed keeps the new build's value, and Ebe prints a note on standard error.

Keep plain data. Handles to windows, textures and sockets mean nothing to the next build,
which creates them again. Outside `ebe watch`, and on Windows, `hot::keep` does nothing.

### Patching the running program (`--hot`)

`ebe watch --hot` changes the running program instead of restarting it, when it can. This
works on macOS and Linux.

With `--hot`, `ebe watch` makes a hot build. In a hot build, every function of the project
and of its path dependencies is called through a slot, a function pointer that can be changed while the program runs. An edit inside
function bodies is compiled into a patch: a small library linked against the running
program. A thread in the program loads the patch and points the slots of the changed
functions at the new code. The window, the program's state and its open sockets are kept.

```text
$ ebe watch --hot
ebe watch: started game (built in 212 ms)
ebe watch: a file changed; building
ebe watch: patched game: Player::jump, gravity (built in 48 ms)
```

Calls made after the patch run the new code. This includes direct calls, function pointers,
and methods of `dyn` values created before the patch. A call that is already running
finishes in the old code, so a loop that never returns keeps its old body. A closure created
before the patch keeps its old code, and the next closure created runs the new code.

Some changes cannot be patched. For these, `ebe watch` restarts the program as it does
without `--hot` (and `core::hot` keeps the values it keeps), and prints the reason:

- a change to the fields or variants of a type, or to the signature of a function
- a function or type added or removed before other items in its file (adding at the end of
  a file can be patched)
- a change to a generic function's code, to the value of a `static`, or to a constant that
  is not a number
- a change to `main`, to `ebe.toml`, or to native C code

By default a patch can arrive between any two calls. To take patches at a moment of its
choosing, a program calls `hot::poll()` there, for example once per frame in a game. From
the first call on, patches wait for `hot::poll()`. It returns whether a patch arrived, so
the program can reload whatever depends on the code.

A hot build is a development build made with Cranelift. `ebe build --hot` makes one in
`.ebe/build-hot/`.

## CLI reference

The build and check commands send their work to the workspace daemon. They connect over a
Unix socket, or over a loopback TCP port on Windows. Commands that create projects and
manage dependencies run in the `ebe` process itself.

`--offline` and `--locked` work with every command. `--offline` uses only the Git sources
Ebe has already cached. `--locked` fails when `ebe.lock` would have to change.

| Command | Description |
|---|---|
| `ebe new <name> [template options]` | Creates a project in a new directory from a [template](#project-templates). |
| `ebe init [--name <name>] [template options]` | Turns the current directory into a project from a [template](#project-templates), keeping existing files. |
| `ebe add <source> [--name <name>] [--tag <t> \| --branch <b> \| --rev <r>] [--dir <d>]` | Adds a dependency to `ebe.toml`. See [Dependencies](#dependencies). |
| `ebe update [names]` | Moves Git dependencies to the commits their branches and tags now point to, and records them in `ebe.lock`. |
| `ebe tree` | Shows the dependencies as a tree. Exits with status `1` when a dependency is missing or invalid. |
| `ebe fetch` | Downloads the missing [Git dependencies](packages-and-native/dependencies.md#git-dependencies) at the commits `ebe.lock` pins. |
| `ebe check [--format json]` | Parses, resolves names, checks types and checks moves, without linking an executable. |
| `ebe build [options]` | Compiles and links the executable. See [Builds](#builds). |
| `ebe run [options] [-- args]` | Builds and runs the executable, passing `args` to it. |
| `ebe bundle [options]` | Builds the programs and packages them the way their system installs applications. See [Bundles](#bundles). |
| `ebe watch [options] [--clear] [-- args]` | Builds and runs the program, and rebuilds and restarts it when a file changes. See [Watching](#watching). |
| `ebe test [filters] [options]` | Builds and runs the project's tests. See [Tests](#tests). |
| `ebe fmt [--check] [files]` | Formats Ebe sources. See [Formatting](#formatting). |
| `ebe doc [options]` | Writes HTML documentation of the project's packages to `.ebe/doc`. See [Documentation](#documentation). |
| `ebe clean` | Stops the workspace daemon and removes `.ebe/` (cache, build output, logs, documentation). |
| `ebe cache stats\|dir\|clean\|trim` | Manages the machine-wide cache that every project shares (`$EBE_CACHE_DIR`, or else `$EBE_HOME/cache`). |
| `ebe inspect` | Inspects code architecture, call graphs, semantic diffs, MIR flows, dataflow slices and runtime traces. |
| `ebe doctor [--format json]` | Checks the tools that builds use and reports what is missing. See [Checking the tools](#checking-the-tools). |
| `ebe lsp` | Runs the language server over standard input and output. Editors such as Zed and VS Code start it. |
| `ebe completions <shell>` | Prints a completion script for `bash`, `zsh`, `fish`, `elvish` or `powershell`, for example `ebe completions zsh > ~/.zfunc/_ebe`. |
| `ebe daemon start [--root <dir>]` | Runs the workspace daemon in the foreground. |
| `ebe daemon status` | Shows whether a daemon is running for the current workspace. |
| `ebe daemon stop` | Stops the running workspace daemon. |

### Dependencies

The `source` of `ebe add` is a directory or the address of a Git repository. For a
directory, Ebe writes its path relative to the project into `ebe.toml`. A Git repository is
fetched. The dependency is named after its package. With `--vendor`, `source` is the name
of a vendor package, as in `ebe add raylib --vendor`. `--tag`, `--branch` and `--rev` select a commit of a Git repository, and
`--dir` names the directory in the repository that holds the package.

`ebe update` re-resolves all Git dependencies, or only the ones you name. `ebe tree` shows
where each dependency comes from, and the commit each Git dependency is pinned to.

`build`, `run`, `check`, `test` and `doc` fetch missing dependencies first, so you need
`ebe fetch` only to download them ahead of time.

### Builds

`ebe build` and `ebe run` accept these options, among others:

| Option | Effect |
|---|---|
| `--release` | Builds with the `release` profile instead of `dev`. |
| `--profile <name>` | Builds with `dev`, `release` or one of the project's profiles (see [Profiles](packages-and-native/dependencies.md#profiles-profile)). |
| `--backend <backend>` | Selects the code generator: `cranelift` (the default) or `llvm`. |
| `--bin <name>` | Builds only that program of the package. |
| `--example <name>` | Builds or runs one of the package's [examples](packages-and-native/layout.md#examples-example) instead of the package's program. |
| `--examples` | Builds all of the package's examples (`ebe build` only). |
| `--format json` | Prints the diagnostics as JSON (`ebe build` and `ebe check`). See [Diagnostics for tools](#diagnostics-for-tools). |
| `--timings` | Prints how long each stage of the compiler took. |
| `--leaks <level>` | Sets what a [memory leak](language/debugging-memory.md#failing-a-program-that-leaks) does to the program (`ebe run` and `ebe watch`). |
| `--heap` | [Reports the live memory](language/debugging-memory.md#find-memory-that-grows) by allocation site when the program ends (`ebe run` and `ebe watch`). |

The default build writes `.ebe/build/<name>`. Builds with another profile or backend write
`.ebe/build-variants/<profile>/<backend>/<name>`, so a release build and a development
build can sit side by side. Examples are built into `.ebe/build/examples/`.

`ebe run` passes the arguments after `--` to the program. Use `--` before program flags
that have the same name as an Ebe flag. An example that is a directory runs inside that
directory, so it finds its `assets/`.

`--message-format json` is another name for `--format json`.

### Building for other targets

`--target <target>` on `check`, `build`, `run`, `test` and `bundle` builds for another
system, with the LLVM backend:

- `wasm32-emscripten` builds for the browser. See
  [*Building for the browser*](packages-and-native/shipping.md#building-for-the-browser).
- `ios`, `ios-sim` and `android` build for phones. For these, `ebe run` and `ebe test` start
  the program in the simulator or on the device, and `--device <name>` selects the device.
  See [*Building for iPhone and Android*](mobile.md).

### Bundles

`ebe bundle` builds the programs and lays them out the way their system installs them, with
the icon and metadata from `[metadata]`. It makes one of these, depending on the target:

- an application on macOS
- a directory tree and an AppImage on Linux
- a zip file on Windows
- a web page for the browser
- an iOS app or an Android package

`--export-project [dir]` writes an Xcode or Gradle project instead. `ebe bundle` accepts
`--release`, `--profile <name>` and `--target <target>`. See
[`ebe bundle`](packages-and-native/shipping.md#ebe-bundle).

### Tests

`ebe test` builds the project's `#[test]` functions and runs them. Each test runs in its
own process, and several run at the same time. Arguments that are not options are filters,
which select tests by name. See [Tests](language/tests-and-docs.md#tests) for how to write
them.

After the tests, `ebe test` runs the examples in doc comments (see
[Documentation](language/tests-and-docs.md#documentation)). Then it builds the package's
examples. If an example's main file ends in an `// Output:` comment, `ebe test` runs the
example and compares what it prints with that comment.

| Option | Effect |
|---|---|
| `--exact` | Filters must match whole test names (`shapes::area`). |
| `--skip <text>` | Leaves out the tests whose names contain the text. Repeat it to skip more. |
| `-j <n>` | Runs `n` tests at the same time. The default is one per core. |
| `--timeout <secs>` | Stops and fails a test that runs longer than this. The default is 60 seconds, and `0` means no limit. |
| `--list` | Lists the tests that would run, without running them. |
| `--format json` | Prints the results as JSON lines, for editors and other tools. |
| `--doc` | Runs only the examples in doc comments. |
| `--no-run` | Builds the tests and prints how to run each one alone: the program, its argument and its environment. Use it to start a test in a debugger. With `--format json`, it prints JSON. |
| `--coverage` | Reports which lines of the project's code the tests ran, and writes `.ebe/coverage/lcov.info`. |

### Formatting

`ebe fmt` formats Ebe sources. Without file arguments, it formats every file under `src/`
and `examples/`. `--check` changes nothing and exits with status `1` if a file needs
formatting. `ebe fmt -` (or `ebe fmt --stdin`) reads standard input and writes the
formatted source to standard output. With `--check` it instead prints
`would reformat <stdin>` and exits with status `1` if the input is not formatted. Files outside any project are formatted without a
daemon. See [Formatting](editor-setup.md#formatting-ebe-fmt) in the editor guide.

### Documentation

`ebe doc` writes HTML documentation of the project's packages to `.ebe/doc`:

| Option | Effect |
|---|---|
| `--deps` | Also documents the project's dependencies. |
| `--core` | Documents the core library instead, in `.ebe/doc-core`. |
| `--serve` | Serves the documentation at `http://127.0.0.1:8765/` and rebuilds it whenever a page is loaded. |
| `--port <port>` | Serves on another port. |
| `--open` | Opens the documentation in the browser. |

See [documentation](language/tests-and-docs.md#documentation) for how to write doc
comments.

### Checking the tools

`ebe doctor` checks the tools that builds call: the C compiler, the linker, pkg-config,
Git, Cargo, clang, zig, Emscripten and a debugger. It also checks the daemon and
`EBE_HOME`. For each missing tool, it reports which kind of project needs it. It fails only
when a tool that every build needs is missing.

The `zig` check looks for the Zig toolchain. `ebe doctor` lists it as needed for building
for another operating system, but no Ebe command uses it yet.

### Diagnostics for tools

`ebe check --format json` and `ebe build --format json` print one JSON object for each
diagnostic, then one object with the totals:

```json
{"type":"diagnostic","severity":"error","code":"not-mut","message":"cannot assign to `x`: it is not declared `mut`","file":"src/main.ebe","span":{"line":3,"column":5,"end_line":3,"end_column":6,"start":31,"end":32},"notes":[]}
{"type":"result","errors":1,"warnings":0,"output":null}
```

The `code` field identifies the kind of problem. Every warning has a code, and so do the
errors that a tool may want to act on. The `severity` field of a warning that
[`[lints]`](language/tests-and-docs.md#lint-levels-lints) denies is `error`. The language
server sends the same codes, together with the data a quick fix needs.

A diagnostic with a mechanical fix also has a `fix` field. It is a list of replacements, each
with a `span` and the `replacement` text. Apply them from the last to the first, so that the
earlier offsets stay valid.

| Code | Diagnostic |
|---|---|
| `unknown-name` | No item, variable, field or type of that name is in scope. |
| `not-mut` | A variable is changed but not declared `mut`. |
| `unneeded-mut` | A variable is declared `mut` and never changed. |
| `unused-variable`, `unused-import` | Nothing reads the variable, or uses the import. |
| `non-exhaustive` | A `match` does not cover every value. |
| `unreachable` | Code or a pattern that can never run. |
| `unused-result` | A `#[must_use]` value, such as a `Result`, is dropped. |
| `deprecated` | A use of a `#[deprecated]` item. |
| `mismatched-types` | A value of one type where another is expected. |
| `no-method` | The type has no method of that name. |
| `private` | An item, method or field that is not public where it is used. |
| `avoidable-padding` | A struct that another order of its fields would make at least a tenth smaller. The order is in the diagnostic's data. |
| `large-enum-variant` | An enum whose largest variant needs 200 bytes more than the next largest. |
| `not-in-ebe` | [Syntax of Rust or another language](language/formatting-and-limits.md#syntax-that-does-not-exist) that Ebe does not have. |

Other errors have no code (`null`).

## Example projects

The repository's `examples/` directory has several projects to read and run:

- `examples/inventory` uses several packages. It covers packages, structs, enums, `Result`
  error propagation with `?`, collections (`Vec`, `String`, `Map`), `drop` and `defer`.
- `examples/shapes` shows traits: impls, bounds, operators, iterators and trait objects.
- `examples/threads` shows threads: a loop spread over every processor, a thread pool,
  workers that report over a channel, a value behind a lock and a static counter.
- `examples/server` is a small TCP server that many clients can use at the same time.

```bash
cd examples/inventory
ebe run
```

Each package in `vendor/` keeps its examples in its own `examples/` directory. For example,
`vendor/raylib` has a game, and `vendor/imgui_sdl3` has a window of widgets. Run an example
from the package's directory:

```bash
cd vendor/raylib
ebe run --example flappy
```

## Debugging

Programs built with either backend carry DWARF debug information. With it, lldb and gdb
can stop at a line, step, and show a backtrace with source locations. They can also show
the values of variables (`frame variable` in lldb, `info locals` in gdb):

- numbers, structs, tuples and arrays
- `str` and slices, as an address and a length
- enums, as their tag and their variants

```bash
ebe build
lldb .ebe/build/hello          # or: gdb .ebe/build/hello
(lldb) breakpoint set --file main.ebe --line 4
(lldb) run
(lldb) bt
```

On Linux the debug information is in the program. On macOS it stays in the object files
(in archives) under `.ebe/builds/`, and the program points the debugger to them. To collect
it into a `.dSYM` that can be moved with the program, run `dsymutil` on the program.
`EBE_DEBUG_INFO=0` builds without debug information. Programs for Windows (whose debuggers
read CodeView) and for the browser get no debug information yet.

### Panics and backtraces

A panic prints the place where it happened. In a development build it also prints a
backtrace: the calls that led to the panic, innermost first, each with its file and line.
`EBE_BACKTRACE=0` leaves the backtrace out, and `EBE_BACKTRACE=1` prints it in a
`--release` build too:

```text
$ ebe run
panic at src/main.ebe:2: index out of bounds: the length is 1 but the index is 5
stack backtrace:
   0: inner   src/main.ebe:2
   1: middle  src/main.ebe:8
   2: main    src/main.ebe:12
```

The backtrace starts at the first function that is not in the core library, `core`. So
a panic inside `Option::unwrap` starts at the line that called it. It ends at `main`, or in
a thread at the thread's first function of your program. Calls of `core` in between stay,
such as `sort_by` calling a closure. `EBE_BACKTRACE=full` shows every frame.

Heap errors, stack overflows and [leak reports](language/debugging-memory.md#leak-reports)
show their stacks the same way. A path starts with `src/`, `core/` or the name of a
dependency, as in the location of a panic.

The files and lines come from a table in the program. Only a development build on macOS,
Linux or Windows that Cranelift made has the table. The following builds print function names only:

* a `--release` build, and a profile that inherits from `release`;
* a build with `--backend llvm`;
* a build with `EBE_DEBUG_INFO=0`.

A release build has names only. Optimized code, in a release build or in a package built
with `opt = "speed"`, can have functions inlined into their callers, so its backtrace can
list fewer functions.

To run your own code when the program panics, for example to save a crash report for the
next run to find, register a function with `core::set_panic_hook(hook)`. After the panic
prints its message and location, it calls the hook with the message and the location
(`file:line`). The hook runs on the thread that panicked, with the panicking call stack
still in place. When the hook returns, the program aborts. Only the first panic of a
program calls the hook.

```ebe
fn note(message: str, location: str) {
    save_report(message, location);
}

fn main() {
    core::set_panic_hook(note);
    ..
}
```

A development build on macOS and Linux reports a stack overflow in the same way. It happens
when calls nest too deeply for the thread's stack, as in a function that calls itself
without end:

```text
panic: stack overflow in `walk`: the calls are nested too deep for the thread's stack of 8372224 bytes
```

The backtrace then lists the innermost functions, and lists a function that calls itself
many times in a row once. In a release build, and in any build on Windows, the system ends
the program without a message.

### The debug allocator

A development build allocates memory through a debug allocator. It stops the program with
a report when `unchecked` code frees a block twice, writes past the end of a block, or
writes to a block after freeing it. When the program ends, it reports memory that nothing
refers to (leaks). [The debug allocator](language/debugging-memory.md#the-debug-allocator) lists
what it catches. `EBE_ALLOC=system` turns it off.

## Build the compiler from source

Building from source needs a Rust toolchain (`cargo` and `rustc`, with the Rust 2024
edition) in addition to the C compiler driver. Clone the repository and install the `ebe`
binary onto your `PATH`:

```bash
git clone https://github.com/Leinnan/ebe.git
cd ebe
cargo install --path crates/ebe
```

With [just](https://just.systems) installed, `just install` does the same. `just` with no
arguments lists the repository's other tasks.

### Build with the LLVM backend

A nightly has the LLVM backend built in. A compiler built from source with the commands
above has only Cranelift. To build it with LLVM, you need the LLVM 22.1 development
libraries and the matching `llvm-config`. Set `LLVM_SYS_221_PREFIX` to the directory that
contains `bin/llvm-config`.

On a Mac with Apple silicon, Homebrew provides the LLVM development libraries:

```bash
brew install llvm@22
export LLVM_SYS_221_PREFIX="$(brew --prefix llvm@22)"
cargo install --path crates/ebe --features llvm
```

`just install-llvm` does the same. When `LLVM_SYS_221_PREFIX` is not set, it finds the
LLVM 22 that Homebrew or apt.llvm.org installed. The compiler with LLVM replaces an `ebe`
installed without it.

On Windows, use an LLVM 22.1 build that includes `llvm-config` and point
`LLVM_SYS_221_PREFIX` at it. Two such builds are the
`clang+llvm-22.1.*-x86_64-pc-windows-msvc` archive of an LLVM release, and conda-forge's
`llvmdev` package.

On Linux, use your distribution's LLVM 22 development package. For example, with
`llvm-22-dev` from apt.llvm.org, set `LLVM_SYS_221_PREFIX=/usr/lib/llvm-22`. If Ebe links
LLVM dynamically, the Ebe compiler and daemon need the matching LLVM shared libraries on
the runtime library search path. The executables that Ebe compiles do not need LLVM: they
use the normal system linker and runtime.

Select the LLVM backend when you build or run a project:

```bash
ebe build --release --backend llvm
ebe run --release --backend llvm -- program-argument
```

With the release profile, the LLVM backend runs LLVM's O3 optimization pipeline on each
object unit. `--backend llvm` without `--release` uses O0. Cranelift remains the default
backend for both profiles, with its own optimization settings. Asking for LLVM with a
compiler built without it is an error.

## Next steps

- Read the [Language Reference](language/README.md) for types, ownership, `Result`,
  generics and the core library.
- Set up your editor with [Editor and LSP setup](editor-setup.md).
- Learn about path dependencies and calling C in
  [Packages, Dependencies and Native C](packages-and-native.md).
