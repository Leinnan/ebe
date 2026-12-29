# Benchmarks

This page reports how long `ebe` takes to build and check a project, next to `cargo` on
the same project written in Rust. How fast the compiled programs run is measured
separately, in [Running speed](#running-speed).

- The projects, the method and what the numbers do not show:
  [benchmarks/README.md](../benchmarks/README.md).
- Every table and every single timing of the latest run:
  [the full report](../benchmarks/results/2026-12-15b-apple-m5-max.md) and its
  [JSON](../benchmarks/results/2026-12-15b-apple-m5-max.json).
- The earlier run of 2026-12-15, before the latest rebuild-path changes:
  [report](../benchmarks/results/2026-12-15-apple-m5-max.md) and
  [JSON](../benchmarks/results/2026-12-15-apple-m5-max.json).
- The runs of 2026-11-28, the source of [Optimized builds](#optimized-builds) and of
  [What changed since the first run](benchmarks/history.md#what-changed-since-the-first-run):
  [report](../benchmarks/results/2026-11-28b-apple-m5-max.md) and
  [JSON](../benchmarks/results/2026-11-28b-apple-m5-max.json), and the run before it,
  [report](../benchmarks/results/2026-11-28-apple-m5-max.md) and
  [JSON](../benchmarks/results/2026-11-28-apple-m5-max.json).
- Earlier measurements, each with its date: [History](benchmarks/history.md).

Unless a section states another date, the numbers below are from 2026-12-15, on an Apple
M5 Max (18 cores, Darwin 25.6.0 arm64). Ebe was a release build at commit `78c96bd6`,
without the LLVM backend, as the installer ships it. Rust was rustc 1.100.1 (20ddd0171
2026-11-25).

Each number is the median of up to seven runs of the command, timed from start to exit. A
measurement stopped repeating once it had three runs and had taken 60 seconds, so the
slowest Cargo builds have fewer than seven runs. `hello`, `wordfreq`, `workspace` and
`interp` are written by hand. The `gen-…` projects are generated.

## Building while developing

`ebe build` (Cranelift) against `cargo build`, both with debug information, as each builds
by default. "After an edit" is a rebuild after changing a number inside one function.

| Project | Lines | From nothing: Ebe | cargo | cargo ÷ Ebe | After an edit: Ebe | cargo | cargo ÷ Ebe |
|---|---:|---:|---:|---:|---:|---:|---:|
| `hello` | 5 | 211 ms | 193 ms | 0.92× | 33.8 ms | 187 ms | 5.53× |
| `wordfreq` | 180 | 245 ms | 300 ms | 1.23× | 40.1 ms | 265 ms | 6.60× |
| `workspace` | 553 | 247 ms | 313 ms | 1.27× | 36.3 ms | 246 ms | 6.77× |
| `interp` | 1,687 | 252 ms | 377 ms | 1.49× | 42.9 ms | 265 ms | 6.17× |
| `gen-deps` | 5,269 | 253 ms | 349 ms | 1.38× | 41.5 ms | 259 ms | 6.25× |
| `gen-wide-s` | 5,874 | 255 ms | 384 ms | 1.51× | 40.9 ms | 251 ms | 6.13× |
| `gen-generic` | 9,665 | 335 ms | 3.82 s | 11.4× | 64.3 ms | 604 ms | 9.38× |
| `gen-wide-m` | 58,389 | 320 ms | 1.92 s | 5.99× | 51.2 ms | 803 ms | 15.7× |
| `gen-game` | 168,189 | 1.01 s | 9.29 s | 9.16× | 89.0 ms | 2.14 s | 24.0× |
| `gen-wide-l` | 233,589 | 629 ms | 6.84 s | 10.9× | 87.1 ms | 2.18 s | 25.0× |

## What the numbers say

### Rebuilding after an edit

Rebuilding after an edit is where Ebe is furthest ahead, and the gap grows with the
project. A rebuild after a change inside a function takes Ebe 34 to 89 ms across the
projects. One file is checked again, one object is generated again, and the program is
linked again. Cargo recompiles the crate the function is in. That takes 0.2 to 0.3 s for
the hand-written projects and 2.2 s for the 234,000-line project. `ebe check` after an edit
takes 5.5 to 16.5 ms.

### Building from nothing

From nothing, Ebe is faster on most projects and much faster on large ones. A cold
`ebe build` of `hello` takes 211 ms against 193 ms for Cargo. Ebe starts a daemon and
checks its core library from source. Cargo has a standard library that is already
compiled. From a few hundred to a few thousand lines, Ebe takes 75 to 85% of Cargo's time.
From 58,000 lines on, it needs one sixth to one eleventh. `ebe check` reads, parses and
checks 234,000 lines in about 0.38 s.

The small projects are slower from nothing than they were on 2026-12-04, and large
projects take longer too. The core library and language grew between the runs. The latest
changes recovered the unchanged-build path and part of the edit path, but a cold build
still parses and checks more library code. [History](benchmarks/history.md#2026-12-04-to-2026-12-15-more-language-and-recovery)
compares the runs.

### Programs heavy in generic instances

`gen-generic` puts 200 struct types through the collections and the derived operations.
In a development build from nothing it is 11.4 times faster than Cargo, close to the two
largest projects (9.16 times for `gen-game` and 10.9 times for `gen-wide-l`), with 9,665
lines against their 168,189 and 233,589.

The likely reason, which these measurements do not prove, is that Rust compiles the derived
`Clone`, `PartialEq`, `Hash`, `Ord` and `Debug` code of every type through LLVM. Ebe
generates the same operations as small glue functions.

## Nothing changed

Running the command again with nothing changed:

| Project | Lines | Nothing changed: Ebe | cargo | cargo ÷ Ebe |
|---|---:|---:|---:|---:|
| `hello` | 5 | 5.58 ms | 95.6 ms | 17.1× |
| `wordfreq` | 180 | 6.03 ms | 101 ms | 16.7× |
| `workspace` | 553 | 7.48 ms | 96.9 ms | 13.0× |
| `interp` | 1,687 | 5.47 ms | 95.4 ms | 17.4× |
| `gen-deps` | 5,269 | 6.81 ms | 100 ms | 14.7× |
| `gen-wide-s` | 5,874 | 6.20 ms | 103 ms | 16.6× |
| `gen-generic` | 9,665 | 7.58 ms | 97.0 ms | 12.8× |
| `gen-wide-m` | 58,389 | 6.04 ms | 110 ms | 18.2× |
| `gen-game` | 168,189 | 6.59 ms | 96.8 ms | 14.7× |
| `gen-wide-l` | 233,589 | 8.71 ms | 107 ms | 12.3× |

The daemon answers an unchanged build from the memo of the last build. It checks the
revision and the filesystem, then reports the executable already built. The latest changes
avoid rewriting the editor configuration file on every build, which had added several
milliseconds to the command.

## Debug information

Ebe writes DWARF debug information by default, and `EBE_DEBUG_INFO=0` leaves it out. Debug
information changes build time little and adds about a fifth to the program's size:

| Project | Cold, with | without | After an edit, with | without | Program, with | without |
|---|---:|---:|---:|---:|---:|---:|
| `hello` | 211 ms | 210 ms | 33.8 ms | 60.4 ms | 142 KiB | 121 KiB |
| `wordfreq` | 245 ms | 256 ms | 40.1 ms | 38.6 ms | 179 KiB | 148 KiB |
| `workspace` | 247 ms | 246 ms | 36.3 ms | 36.0 ms | 208 KiB | 170 KiB |
| `interp` | 252 ms | 252 ms | 42.9 ms | 42.5 ms | 326 KiB | 271 KiB |
| `gen-deps` | 253 ms | 255 ms | 41.5 ms | 40.7 ms | 441 KiB | 362 KiB |
| `gen-wide-s` | 255 ms | 255 ms | 40.9 ms | 40.5 ms | 487 KiB | 401 KiB |
| `gen-generic` | 335 ms | 330 ms | 64.3 ms | 62.9 ms | 4733 KiB | 3919 KiB |
| `gen-wide-m` | 320 ms | 320 ms | 51.2 ms | 50.4 ms | 3500 KiB | 2858 KiB |
| `gen-game` | 1.01 s | 773 ms | 89.0 ms | 84.8 ms | 19080 KiB | 15622 KiB |
| `gen-wide-l` | 629 ms | 615 ms | 87.1 ms | 83.5 ms | 13640 KiB | 11139 KiB |

Cargo without debug information (`CARGO_PROFILE_DEV_DEBUG=0`) is in the full report. Runs
before 2026-12-04 compared Ebe, which already wrote debug information, with Cargo without
debug information.

## Checking

`ebe check` against `cargo check`.

| Project | Lines | From nothing: Ebe | cargo | cargo ÷ Ebe | After an edit: Ebe | cargo | cargo ÷ Ebe |
|---|---:|---:|---:|---:|---:|---:|---:|
| `hello` | 5 | 148 ms | 132 ms | 0.89× | 5.54 ms | 126 ms | 22.8× |
| `wordfreq` | 180 | 210 ms | 158 ms | 0.75× | 9.10 ms | 145 ms | 16.0× |
| `workspace` | 553 | 152 ms | 222 ms | 1.46× | 6.11 ms | 184 ms | 30.2× |
| `interp` | 1,687 | 188 ms | 195 ms | 1.04× | 8.08 ms | 138 ms | 17.1× |
| `gen-deps` | 5,269 | 189 ms | 280 ms | 1.49× | 8.08 ms | 196 ms | 24.3× |
| `gen-wide-s` | 5,874 | 190 ms | 272 ms | 1.43× | 8.13 ms | 169 ms | 20.7× |
| `gen-generic` | 9,665 | 220 ms | 847 ms | 3.85× | 12.8 ms | 273 ms | 21.4× |
| `gen-wide-m` | 58,389 | 227 ms | 1.27 s | 5.58× | 9.72 ms | 427 ms | 44.0× |
| `gen-game` | 168,189 | 443 ms | 5.17 s | 11.7× | 14.0 ms | 1.54 s | 110× |
| `gen-wide-l` | 233,589 | 379 ms | 4.89 s | 12.9× | 16.5 ms | 1.51 s | 91.8× |

## Optimized builds

`ebe build --release --backend llvm` (LLVM O3) against `cargo build --release`, from the
2026-11-28 run. The latest run used an `ebe` without the LLVM backend.

| Project | Lines | From nothing: Ebe | cargo | cargo ÷ Ebe | After an edit: Ebe | cargo | cargo ÷ Ebe |
|---|---:|---:|---:|---:|---:|---:|---:|
| `hello` | 5 | 143 ms | 192 ms | 1.34× | 49.0 ms | 190 ms | 3.88× |
| `wordfreq` | 181 | 193 ms | 342 ms | 1.77× | 78.6 ms | 339 ms | 4.31× |
| `workspace` | 553 | 210 ms | 455 ms | 2.17× | 62.0 ms | 370 ms | 5.97× |
| `interp` | 1,685 | 268 ms | 527 ms | 1.97× | 99.1 ms | 522 ms | 5.26× |
| `gen-deps` | 5,269 | 194 ms | 411 ms | 2.12× | 82.1 ms | 354 ms | 4.32× |
| `gen-wide-s` | 5,873 | 216 ms | 617 ms | 2.86× | 83.5 ms | 613 ms | 7.34× |
| `gen-generic` | 9,665 | 1.21 s | 11.53 s | 9.52× | 255 ms | 11.61 s | 45.5× |
| `gen-wide-m` | 58,388 | 954 ms | 2.03 s | 2.13× | 107 ms | 2.16 s | 20.1× |
| `gen-wide-l` | 233,588 | 3.73 s | 9.00 s | 2.41× | 173 ms | 9.03 s | 52.1× |

## After a change that others can see

A public function is added to the package that the rest of the project imports, in a
development build. In the generated `gen-wide` projects, that is a package every other
package uses. `workspace` and `gen-deps` need no new object, because nothing calls the
function. Optimized builds after the same change, from 2026-11-28, are in that run's
report.

| Project | Lines | Development: Ebe | cargo | cargo ÷ Ebe |
|---|---:|---:|---:|---:|
| `hello` | 5 | 35.5 ms | 181 ms | 5.09× |
| `wordfreq` | 180 | 55.9 ms | 254 ms | 4.54× |
| `workspace` | 553 | 7.51 ms | 273 ms | 36.4× |
| `interp` | 1,687 | 36.6 ms | 265 ms | 7.25× |
| `gen-deps` | 5,269 | 11.0 ms | 297 ms | 26.9× |
| `gen-wide-s` | 5,874 | 41.6 ms | 242 ms | 5.82× |
| `gen-generic` | 9,665 | 83.7 ms | 604 ms | 7.21× |
| `gen-wide-m` | 58,389 | 57.6 ms | 840 ms | 14.6× |
| `gen-game` | 168,189 | 162 ms | 2.31 s | 14.3× |
| `gen-wide-l` | 233,589 | 105 ms | 2.34 s | 22.2× |

## A project the size of a ported game

`gen-game` generates about 170,000 lines across 20 packages of 12 files. Each package uses
a few of the packages below it. The project includes a vector type in `f32` with its
operators, a trait and a generic function that steps bodies through ticks, enums with data,
and maps. Its development builds and checks are in the tables above.

Its optimized build was measured alone on 2026-12-02, on the same machine, with three runs
of each command: [report](../benchmarks/results/2026-12-02-gen-game-apple-m5-max.md),
[JSON](../benchmarks/results/2026-12-02-gen-game-apple-m5-max.json). The same run's checks
and development builds are in [History](benchmarks/history.md#2026-12-02-gen-game-measured-alone).

| 168,189 lines | From nothing: Ebe | cargo | cargo ÷ Ebe | After an edit: Ebe | cargo | cargo ÷ Ebe |
|---|---:|---:|---:|---:|---:|---:|
| Build (LLVM release : release) | 9.49 s | 13.27 s | 1.40× | 273 ms | 13.35 s | 49× |

The optimized build from nothing is the exception among the large projects: 1.40 times
Cargo's speed, against 2.41 times for `gen-wide-l` in the 2026-11-28 run. Inlining across
files (see [Running speed](#running-speed)) gives LLVM a copy of every small function that
each object calls. That costs time on this project. In a separate pair of builds, the
optimized build from nothing took 9.0 s with the inlining and 5.2 s without it. The same
inlining makes math-heavy code run near Rust's speed. Importing one level of calls instead
of three saved 2% of the build time and lost much of the running speed, so the depth stays
at three.

The editor and `ebe watch --hot` were measured by hand on the same project on 2026-12-02,
with the release compiler.

- The language server (`ebe lsp`), started with nothing cached, returns its first hover
  0.3 s after it starts and the file is opened. After that, hover, go to definition and
  completion take 0.3 ms, all references to a function take 7 ms, and a hover right after
  an edit takes 2 ms. Diagnostics arrive 160 ms after an edit. Of that time, 150 ms is the
  pause the server waits for typing to stop.
- A patch with `ebe watch --hot`, after a function body is edited in a running program,
  takes 100 to 120 ms. The first change to a function of the package that every other
  package uses takes 190 ms.

## Running speed

[`benchmarks/runtime`](../benchmarks/runtime/) is one program, written in Ebe and in Rust,
that times the work a game does each frame. It covers these workloads:

- vector math through `core::math3d`, with `Vec3` and the SIMD-backed `Vec3A`,
- building a 256×256 terrain mesh,
- a fixed-step loop of eight bodies,
- pushing 50 million `u32` values into a `Vec`,
- a million keys in a hash map.

Each workload prints a checksum. The two ports agree on all of them except the last digits
of the physics loop.

The numbers are milliseconds, the best of three runs, on the same machine as above on
2026-12-02. Ebe was built from the commit that added this section, and Rust was rustc
1.100.0. Ebe built with `--release`, and Rust with `cargo build --release`.

| Benchmark | Cranelift | LLVM, without inlining across files | LLVM | Rust | LLVM ÷ Rust |
|---|--:|--:|--:|--:|--:|
| vec3 | 1105.3 | 542.7 | 325.6 | 283.0 | 1.15× |
| vec3a | 1176.4 | 585.4 | 329.8 | 282.7 | 1.17× |
| mesh | 85.1 | 49.5 | 30.1 | 11.1 | 2.7× |
| physics | 200.6 | 60.0 | 13.0 | 7.0 | 1.9× |
| push | 323.5 | 203.3 | 59.6 | 39.2 | 1.5× |
| map | 182.7 | 79.1 | 57.7 | 55.8 | 1.03× |

### LLVM and inlining across files

With LLVM, math-heavy code runs close to Rust. An LLVM release build gives each object
copies of the small functions it calls in other files (`available_externally`, to a depth
of three). The operators of `core::math3d`, `Vec` indexing and pushing, and `Map` lookups
therefore inline into the code that uses them, as Rust inlines across crates.

Without that inlining, shown in the third column, every `a + b` on vectors from the core
library was a call. Inlining made vector math 1.7 times faster, the physics loop 4.6 times
and pushing 3.4 times. `EBE_NO_CROSS_INLINE=1` turns it off.

### Cranelift

Cranelift trades running speed for build speed. It is the default backend. Build with
`--release --backend llvm` to judge how fast a game will run.

The table above was measured when Cranelift inlined nothing. Since 2026-12-25, Ebe inlines
small functions into optimized code before Cranelift compiles it, and splits struct locals
into one local per field. The next table compares a release build before and after that
change. It was measured on a 4-core x86-64 Linux machine, in milliseconds, the best of five
runs.

| Benchmark | Before | After | Speedup |
|---|--:|--:|--:|
| vec3 | 1500 | 368 | 4.1× |
| vec3a | 1868 | 1278 | 1.5× |
| mesh | 163 | 91 | 1.8× |
| physics | 209 | 54 | 3.9× |
| push | 651 | 489 | 1.3× |
| map | 387 | 320 | 1.2× |

The price is build time. On the same machine, a cold release build of an example that uses
`netcode_world` went from 0.72 s to 0.94 s. A development build that optimizes nothing
takes as long as before.

### Open questions

The mesh benchmark is still 2.7 times slower than Rust, and the cause has not been
investigated. For each vertex it reads one `Vec` and pushes into three. `Vec3A` is no
faster than `Vec3` in Ebe or in Rust here, probably because the square root and the
division of each step take most of its time.

## How far to trust a number

For the first run, on 2026-11-28, the suite was run twice in full on the same machine,
which was not otherwise idle. Between the two runs, the median of a measurement moved by
5% in the typical case and by up to a third in the worst. The ratios between Ebe and Cargo
were steadier. They moved by 3% in the typical case and by 10% or less for nine in ten,
and none changed sides.

Each table on this page comes from one run of the suite. Read a ratio near 1× as "about
the same", and the large ones as large.

The comparison has built-in asymmetries, described in
[benchmarks/README.md](../benchmarks/README.md). Ebe keeps a daemon warm between commands
and Cargo does not. The Rust ports are direct translations rather than idiomatic Rust. The
generated projects are repetitive code. Linux was not measured.

## Running them yourself

```bash
cargo build --release -p ebe
```

```bash
cargo run --release -p ebe-bench
```

A full run takes about half an hour on the machine above.
`cargo run --release -p ebe-bench -- --quick` finishes in a few minutes and is enough to
check that everything works.
