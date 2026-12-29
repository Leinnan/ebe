# Daemon, stage cache and architecture

Ebe compiles in a background process, the daemon, which keeps the compiler's state between
commands and shares it with the editor. This page explains what the daemon does, how to
manage it, how the editor chooses a target, what a build shows while it runs, and which
environment variables change a build. It is for anyone who uses `ebe` from a terminal or
an editor.

[Compiler internals](daemon-and-architecture/internals.md) describes the pipeline, the
caches and the linker, and
[Audit a workspace with `ebe inspect`](daemon-and-architecture/inspect.md) is the guide to
`ebe inspect`.

## What the daemon is

The first command for a workspace starts a daemon in the background. The `ebe` command and
the editor connect to it, so a build in the terminal and the checks in the editor use the
same compiler state:

- Checking code in the editor warms the same in-memory structures and cache that
  `ebe run` uses in the terminal.
- A build decides what to compile while it holds the compiler state. It then generates
  code on every core and links without the state, so hover, completion and diagnostics keep
  responding during a build.
- While editors or watches are connected, the daemon follows the file system's change
  notifications and shares each new revision of the files with all connections. It also
  scans the files every 30 seconds, or every two seconds where notifications are not
  available. Saving in an editor requests an immediate scan.

The editor talks to the daemon through `ebe lsp`, a server for the Language Server
Protocol (LSP), which editors use to ask for diagnostics, hover text and completions.
Each LSP connection sees its own unsaved editor buffers. Queries and diagnostic positions
use the same snapshot of the files. Only results computed from files on disk are stored in
the cache. Builds always compile the files on disk.

`ebe watch` asks the daemon to respond once the files on disk are newer than the revision
of its last build. The request keeps the file system watch active, as an open editor does,
so the response comes as soon as a save lands. `ebe watch` then builds, and restarts the
program only when the executable changed.

If the daemon cannot start, for example because `ebe.toml` does not parse, the command that
started it prints the reason at once.

## Daemons per workspace configuration

A daemon serves one configuration of a workspace: one compiler build, one target and one
selection of features. A build for another target or with other features starts its own
daemon. Commands connect over a Unix domain socket, or over a loopback TCP port on Windows.

A build for the host with the default features runs in the workspace's default daemon,
which keeps the environment it was started with. A build for another target or with other
features is a configured build, and it uses the environment of the terminal that submitted
it. Ebe drains that configuration's daemon and starts a new one when either of these
changes:

- the environment variables that builds read, such as `PATH`, `CC`, `CFLAGS`,
  `PKG_CONFIG_PATH` and every `EBE_` variable, the variables that `[native.cargo]` tables
  name in `env`, and the directory the command runs in,
- the manifest's minimum system version for a phone (`min_os` or `min_sdk`).

### Lifecycle

A daemon exits after 15 idle minutes. `EBE_DAEMON_IDLE_SECS` sets another timeout, in
seconds.

The workspace records the hash of the compiler's executable in `.ebe/build-id`, so daemons
of different compiler builds can serve one workspace at the same time. Each daemon has its
own cache, objects and log under `.ebe/builds/`. It also keeps its own copy of the core
library's sources there when the [machine-wide cache](#machine-wide-cache-ebecache) is off.

When a daemon starts, it removes unused state older than a week. It keeps recent state for
up to three other compiler builds.

Each daemon writes a log to `.ebe/builds/<instance>/daemon.log`. Startup rotates a log
larger than 1 MiB.

### How clients connect

On macOS and Linux a client reaches the daemon through a Unix domain socket. The directory
of the socket depends only on the system and the user:

| System | Directory |
|---|---|
| macOS | `ebe-<uid>` in the per-user temporary directory that the system reports, usually under `/var/folders`. |
| Linux | `/run/user/<uid>/ebe`, or `/tmp/ebe-<uid>` when the system has no `/run/user/<uid>`. |

`TMPDIR` and `XDG_RUNTIME_DIR` do not change the directory. Terminals, editors and coding
agents often set them differently, and they all have to find the same daemon. The directory
also holds the locks that keep two commands from starting a daemon, cleaning a workspace or
changing its dependencies at the same time.

`EBE_RUNTIME_DIR` moves the directory to `$EBE_RUNTIME_DIR/ebe`. It takes an absolute path.
Set it in a sandbox that cannot write to the usual directory. Two commands with different
values still find each other's daemon, but they do not share locks.

Ebe creates the directory so that only its owner can access it. It refuses a directory that
belongs to someone else, and the daemon refuses connections from other users. A daemon that
starts removes locks and sockets that nothing has used for a week.

On Windows the daemon listens on a loopback port. It writes the port and a new random
secret to an endpoint file in `%LOCALAPPDATA%\ebe\daemons`, which only the user can read.
The client and the daemon each prove that they know the secret before they exchange
anything else. Another user therefore cannot use the daemon, and a stale endpoint file
cannot point a client at another program. The workspace lock is in the same directory,
because Windows cannot rename `.ebe` (as `ebe clean` does) while a file in it is open.

#### When the daemon is not where a command looks

While a daemon holds the workspace lock, it records its process and socket in
`.ebe/builds/<instance>/daemon.info`. On macOS and Linux a command reads that record when
its own socket does not answer. It then connects to the recorded socket, if the socket
belongs to the user and only the user can enter its directory.

A daemon can also lose its socket, for example to a program that cleans temporary files. On
macOS and Linux the next command stops such a daemon with `SIGTERM` and starts another one.
The daemon drains the signal the same way as a stop request. A command that is not
permitted to connect, as in some sandboxes, stops no daemon.

A command that cannot reach a daemon reports the daemon's process id, the sockets that it
tried and the path to the daemon's log. `ebe daemon stop` stops the daemon even then. A
daemon that still holds the lock 20 seconds after it was asked to stop is reported in the
same way.

## Managing the daemon

Ebe starts daemons when they are needed. These commands inspect and stop them:

```bash
ebe daemon status      # list configurations serving this workspace
ebe daemon stop        # stop this compiler build's configurations
ebe daemon stop --all  # stop all compiler builds in this workspace
ebe clean              # stop them and remove .ebe/, including the LSP selection
```

| Command | Effect |
|---|---|
| `ebe daemon status` | Lists the daemons that serve the workspace. |
| `ebe daemon stop` | Stops the daemons of this compiler build, in every configuration. |
| `ebe daemon stop --all` | Stops the daemons of every compiler build that serve the workspace. |
| `ebe daemon stop --everywhere` | Stops every daemon of this user, in any workspace and of any compiler build. It works outside a project, and installers run it before they replace `ebe`. |
| `ebe daemon start` | Runs the daemon in the foreground, for debugging. Commands normally start it in the background. |
| `ebe clean` | Stops the workspace's daemons and removes `.ebe/`, including the editor's configuration selection. |

`ebe daemon stop` and `ebe clean` wait until the compiler work that the daemon accepted has
finished and the cache is closed. `ebe clean` detaches the generated directory while it
holds the workspace lock, so a new daemon can start safely while the detached files are
being removed.

## Editor configuration

`ebe lsp` checks code for the target and features of the most recent `ebe run`,
`ebe build` or `ebe bundle` in the workspace. Before the first such command it uses the
host and the manifest's default features. A build that reaches compilation sets the
editor's configuration even if compilation fails. `ebe check`, `ebe test` and `ebe watch`
leave the editor's configuration unchanged. An editor session that follows the selection
switches automatically and keeps its unsaved buffers.

```bash
ebe lsp current --json
ebe lsp select ios-sim --features editor
ebe lsp select host
ebe lsp --target wasm32-emscripten --features editor
```

- `ebe lsp current` prints the selected configuration, and `--json` prints it as JSON.
- `ebe lsp select` sets the selection without running a build.
- Passing `--target` or `--features` to `ebe lsp` itself pins that editor session to the
  given configuration.

Editor support for another target needs only the Ebe compiler, so a project can be edited
before the target's SDK is installed.

## What a build shows while it runs

In a terminal, a build that takes longer than 200 ms shows one status line. The line is
redrawn in place and removed before anything else is printed. It shows the stage, how much
of the stage's work is done, what is being worked on and the time so far:

```text
⠹ native   compiling C 87/364  sdl3: SDL_blit.c                    12.4s
⠼ codegen  141/213  game-demo                                      66.1s
```

A command that took more than a second ends with a summary line, such as
`Built game-demo in 65.9 s (250 C files, 213 objects)`. Shorter builds print only their
usual output.

`ebe build`, `run`, `test`, `check`, `bundle` and the first build of `ebe watch` show the
status line. While a program that `ebe watch` started is running, later builds do not draw
over the program's output.

Where the output is not a terminal, such as a pipe, a log file or an editor's task, no
status line is shown. `EBE_PROGRESS` changes this:

| Value | Effect |
|---|---|
| `plain` | Prints one line per stage, such as `ebe: compiling C sources (364 files)`, and repeats it every ten seconds while the stage runs. |
| `never` | Shows nothing, in a terminal too. |

Ctrl-C ends the command but not the build. The daemon finishes the work it started, so the
next command finds the C libraries built. A command that arrives during a build waits for
its turn and shows the running build's progress:
`waiting  for the build already running · compiling C 116/364`.

The build counts its work in a few atomic counters. A command-line client that asks for
progress in its handshake receives a line of JSON with the stage and the counts, at most
every 50 ms and only when they change. The response follows as one final line. A build
that runs in the command's own process, such as `ebe test --core`, is read the same way
without the socket.

## Where a build spends its time

`--timings` prints the time a command spent in each stage:

```bash
ebe build --timings
ebe check --timings
```

A `queued` row is the time the command waited for a build that was already running. That
build's own stages are not in the table.

With `EBE_TIMING_DETAILS=1`, `ebe build --timings` also breaks down the main stages:

- inside `native`: the C, C++ and Objective-C compiler batch, each package's Cargo
  invocations, and the preparation of native archives,
- inside `mono`: the preparation of development shared libraries,
- inside `link`: the preparation of link inputs, and the platform linker.

Native jobs can run at the same time, so their times can overlap.

## Machine-wide cache (`~/.ebe/cache`)

Behind each project's cache there is a cache that all of the user's projects share. A
project looks there for results that its own cache does not have, and stores there what it
builds. A second checkout, a worktree, or another project that uses the same packages then
finds most of its first build already done.
[What the machine-wide cache keeps](daemon-and-architecture/internals.md#what-the-machine-wide-cache-keeps)
lists its contents.

The cache is in `$EBE_CACHE_DIR`, or else `$EBE_HOME/cache`, or else `~/.ebe/cache`. A
project copies what it takes from the shared cache into its own `.ebe` directory, as a
clone on APFS. So nothing that the shared cache deletes can break a project.

The shared cache stays under `EBE_CACHE_SIZE`, which is 10 GiB by default and accepts
values such as `500M` and `20G`. Every read marks a file as used. At most once an hour, a
build deletes the files that were used longest ago, until the cache is at nine tenths of
its size. It also deletes the files of compilers that were not used for a week.

| Command | Effect |
|---|---|
| `ebe cache stats` | Shows the cache's location, its size and what it holds. |
| `ebe cache trim` | Trims the cache to its size now. |
| `ebe cache clean` | Empties the cache. The core library's sources stay, because running daemons read them. The next compiler to start compares each of them with its built-in copy. |
| `ebe cache dir` | Prints the cache's directory. |

`EBE_SHARED_CACHE=0` turns the shared cache off. The compiler's own test suite runs with it
off (see `.cargo/config.toml`).

CI jobs can keep the native archive directories of the cache between compatible runners:
`v1/native`, `v1/cargo` and `v1/native-dylib` under `EBE_CACHE_DIR`. Ebe checks the
toolchain and the build inputs before it reuses these entries. Local checkouts already
share the cache.

## Environment variables

These variables change how the daemon and builds behave. Unless a row states that the
command reads it, a variable is read by the daemon. The default daemon keeps the value it
started with, so run `ebe daemon stop` after changing the variable. A configured build
starts a new daemon when the value changes.

| Variable | Effect | More |
|---|---|---|
| `EBE_ALLOC` | `debug` (the default), `guard-sample`, `guard` or `system` chooses the allocator of a development build. Read by the program. | [Debugging memory](language/debugging-memory.md#which-mode-to-use) |
| `EBE_ALLOC_SAMPLE` | With `guard-sample`, one block in this many gets guard pages. The default is 1000. Read by the program. | [Sampled guard pages](language/debugging-memory.md#sampled-guard-pages) |
| `EBE_ALLOC_SEED` | With `guard-sample`, repeats the choice of blocks of an earlier run. Read by the program. | [Sampled guard pages](language/debugging-memory.md#sampled-guard-pages) |
| `EBE_ALLOC_BREAK` | Stops the program at the allocation with this number. Read by the program. | [Debugging memory](language/debugging-memory.md#cost-and-settings) |
| `EBE_LEAKS` | `warn` (the default), `fail`, `strict` or `off` (or `0`) sets what leaked memory does to a program. Read by the program when it ends. | [Leak reports](language/debugging-memory.md#failing-a-program-that-leaks) |
| `EBE_HEAP` | `on` (or `1`) reports the live memory when the program ends. `off` (or `0`) is the default. Read by the program. | [Find memory that grows](language/debugging-memory.md#find-memory-that-grows) |
| `EBE_HEAP_EVERY` | The seconds between two reports of the live memory while the program runs. Read by the program. | [A program that does not end](language/debugging-memory.md#a-program-that-does-not-end) |
| `EBE_DAEMON_IDLE_SECS` | Seconds of inactivity after which a daemon exits. The default is 900 (15 minutes). | [Lifecycle](#lifecycle) |
| `EBE_RUNTIME_DIR` | The directory that holds the sockets and locks of daemons, on macOS and Linux. | [How clients connect](#how-clients-connect) |
| `EBE_PROGRESS` | `plain` prints a line per stage, and `never` shows no progress. Read by the command. | [What a build shows](#what-a-build-shows-while-it-runs) |
| `EBE_TIMING_DETAILS` | `1` breaks down the stages in `--timings`. Read by the command. | [Where a build spends its time](#where-a-build-spends-its-time) |
| `EBE_HOME` | Ebe's home directory, `~/.ebe` by default. It holds Git dependencies and, by default, the machine-wide cache. | [Git dependencies](packages-and-native/dependencies.md#git-dependencies) |
| `EBE_CACHE_DIR` | The directory of the machine-wide cache. | [Machine-wide cache](#machine-wide-cache-ebecache) |
| `EBE_CACHE_SIZE` | The size limit of the machine-wide cache, 10 GiB by default. | [Machine-wide cache](#machine-wide-cache-ebecache) |
| `EBE_SHARED_CACHE` | `0` turns the machine-wide cache off. | [Machine-wide cache](#machine-wide-cache-ebecache) |
| `EBE_BUILD_MEMO` | `0` turns off the memo that answers an unchanged first build. | [Internals](daemon-and-architecture/internals.md#persistent-stage-cache-ebebuildsbuildcacheredb) |
| `EBE_ARCHIVE_OBJECTS` | `0` links loose object files instead of per-package archives. | [Linking](daemon-and-architecture/internals.md#linking) |
| `EBE_LINK_DRIVER` | `cc` makes macOS links go through the C compiler driver instead of calling the linker directly. | [Linking](daemon-and-architecture/internals.md#linking) |
| `EBE_SHARED_NATIVE` | `0` links C packages as archives in development builds, instead of as shared libraries. | [Linking](daemon-and-architecture/internals.md#linking) |
| `EBE_LD` | When set, Ebe does not choose `lld-link` on Windows, or `mold`, `wild` or `ld.lld` on Linux, by itself. | [Linking](daemon-and-architecture/internals.md#linking) |
| `EBE_VERIFY_IR` | When set, the code generators check their own input in every build. | [What keeps a build short](daemon-and-architecture/internals.md#what-keeps-a-build-short) |
| `EBE_DEBUG_INFO` | `0` leaves debug information and the line table out of programs. | [Benchmarks](benchmarks.md#debug-information) |
| `EBE_NO_CROSS_INLINE` | `1` turns off inlining across files in LLVM release builds. | [Benchmarks](benchmarks.md#running-speed) |
| `EBE_VENDOR` | A directory of vendor packages to use instead of the ones that come with the compiler. | [Vendor packages](packages-and-native/dependencies.md#vendor-packages) |
| `EBE_CARGO_TARGET_DIR` | A Cargo target directory that several projects share. | [Rust libraries](packages-and-native/native.md#rust-libraries-through-cargo) |
| `EBE_EMCC_FLAGS` | Flags added to every browser link. | [Building for the browser](packages-and-native/shipping.md#building-for-the-browser) |
| `EBE_IOS_DEVICE` | The iPhone that `ebe run --target ios` uses, by name or identifier. Read by the command. | [Running on an iPhone](packages-and-native/shipping.md#running-on-an-iphone) |

## Pages about the compiler

1. [Compiler internals](daemon-and-architecture/internals.md): the eight stages of the
   pipeline, the stage cache and its keys, what keeps a build short, linking, hot reload,
   the embedded core library, the crate layout and the test suite.
2. [Audit a workspace with `ebe inspect`](daemon-and-architecture/inspect.md): rules,
   semantic diffs, callers and data flow, and recording and viewing traces.
