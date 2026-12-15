# Benchmarks

This page reports how long `ebe` takes to build and check a project, next to `cargo` on
the same project written in Rust. How fast the compiled programs run is measured
separately, in [Running speed](#running-speed).

- The projects, the method and what the numbers do not show:
  [benchmarks/README.md](../benchmarks/README.md).
- Every table and every single timing of the latest run:
  [the full report](../benchmarks/results/2026-12-04-apple-m5-max.md) and its
  [JSON](../benchmarks/results/2026-12-04-apple-m5-max.json).
- The runs of 2026-11-28, the source of [Optimized builds](#optimized-builds) and of
  [What changed since the first run](benchmarks/history.md#what-changed-since-the-first-run):
  [report](../benchmarks/results/2026-11-28b-apple-m5-max.md) and
  [JSON](../benchmarks/results/2026-11-28b-apple-m5-max.json), and the run before it,
  [report](../benchmarks/results/2026-11-28-apple-m5-max.md) and
  [JSON](../benchmarks/results/2026-11-28-apple-m5-max.json).
- Earlier measurements, each with its date: [History](benchmarks/history.md).

Unless a section states another date, the numbers below are from 2026-12-04, on an Apple
M5 Max (18 cores, Darwin 25.5.0 arm64). Ebe was a release build at commit `9aee692`,
without the LLVM backend, as the installer ships it. Rust was rustc 1.100.0 (0ef1bc386
2026-11-09).

Each number is the median of five runs of the command, timed from start to exit. A
measurement stopped repeating once it had three runs and had taken 30 seconds, so the
slowest Cargo builds have three or four runs. `hello`, `wordfreq`,
`workspace` and `interp` are written by hand. The `gen-…` projects are generated.

## Building while developing

`ebe build` (Cranelift) against `cargo build`, both with debug information, as each builds
by default. "After an edit" is a rebuild after changing a number inside one function.

| Project | Lines | From nothing: Ebe | cargo | cargo ÷ Ebe | After an edit: Ebe | cargo | cargo ÷ Ebe |
|---|---:|---:|---:|---:|---:|---:|---:|
| `hello` | 5 | 166 ms | 188 ms | 1.13× | 31.2 ms | 183 ms | 5.86× |
| `wordfreq` | 180 | 164 ms | 293 ms | 1.78× | 33.9 ms | 267 ms | 7.89× |
| `workspace` | 553 | 180 ms | 313 ms | 1.74× | 33.3 ms | 246 ms | 7.40× |
| `interp` | 1,687 | 186 ms | 374 ms | 2.01× | 37.1 ms | 269 ms | 7.23× |
| `gen-deps` | 5,269 | 190 ms | 353 ms | 1.86× | 37.1 ms | 255 ms | 6.88× |
| `gen-wide-s` | 5,874 | 185 ms | 365 ms | 1.97× | 36.3 ms | 242 ms | 6.67× |
| `gen-generic` | 9,665 | 316 ms | 3.96 s | 12.5× | 60.1 ms | 619 ms | 10.3× |
| `gen-wide-m` | 58,389 | 267 ms | 1.91 s | 7.15× | 47.2 ms | 737 ms | 15.6× |
| `gen-game` | 168,189 | 758 ms | 9.95 s | 13.1× | 81.1 ms | 2.37 s | 29.2× |
| `gen-wide-l` | 233,589 | 569 ms | 7.31 s | 12.9× | 78.4 ms | 2.29 s | 29.2× |

## What the numbers say

### Rebuilding after an edit

Rebuilding after an edit is where Ebe is furthest ahead, and the gap grows with the
project. A rebuild after a change inside a function takes Ebe 30 to 80 ms at every size
measured, because one file is checked again, one object is generated again and the
program is linked again. Cargo recompiles the crate the function is in. That takes 0.2 to
0.3 s for the hand-written projects and 2.3 s for the 234,000-line project. `ebe check`
after an edit stays under 15 ms on every project.

### Building from nothing

From nothing, Ebe is ahead at every size, by more the larger the project. A cold
`ebe build` of `hello` takes 166 ms against 188 ms for Cargo. Ebe starts a daemon and checks
its core library from source, while Cargo has a standard library that is already
compiled. From a few hundred to a few thousand lines, Ebe needs about half of Cargo's time.
From 58,000 lines on, it needs a seventh to a thirteenth. `ebe check` reads, parses and
checks the 234,000 lines in about a quarter of a second.

Small projects take longer from nothing than they did on 2026-11-28, while large projects
got faster. [History](benchmarks/history.md#2026-11-28-to-2026-12-04-small-projects-slower-from-nothing)
compares the two runs.

### Optimized builds

Optimized builds follow the same pattern in the 2026-11-28 run. From nothing they take Ebe
about half of Cargo's time on most of the projects. Cargo's `release` profile does not
compile incrementally, so every edit costs a full build there. Ebe's LLVM builds still
generate code again only for what changed.

### Programs heavy in generic instances

`gen-generic` puts 200 struct types through the collections and the derived operations.
It is where the two compilers differ most in an optimized build: 9.52 times from nothing in
the 2026-11-28 run, against at most 2.86 times for the other projects. In a development
build from nothing it is 12.5 times, close to the two largest projects (13.1 times for
`gen-game` and 12.9 times for `gen-wide-l`), with 9,665 lines against their 168,189 and
233,589.

The likely reason, which these measurements do not prove, is that Rust compiles the derived
`Clone`, `PartialEq`, `Hash`, `Ord` and `Debug` code of every type through LLVM. Ebe
generates the same operations as small glue functions.

## Nothing changed

Running the command again with nothing changed:

| Project | Lines | Nothing changed: Ebe | cargo | cargo ÷ Ebe |
|---|---:|---:|---:|---:|
| `hello` | 5 | 6.39 ms | 102 ms | 16.0× |
| `wordfreq` | 180 | 5.52 ms | 97.1 ms | 17.6× |
| `workspace` | 553 | 7.59 ms | 96.4 ms | 12.7× |
| `interp` | 1,687 | 7.36 ms | 98.2 ms | 13.3× |
| `gen-deps` | 5,269 | 8.49 ms | 99.9 ms | 11.8× |
| `gen-wide-s` | 5,874 | 6.44 ms | 102 ms | 15.8× |
| `gen-generic` | 9,665 | 7.37 ms | 98.1 ms | 13.3× |
| `gen-wide-m` | 58,389 | 9.86 ms | 99.9 ms | 10.1× |
| `gen-game` | 168,189 | 7.51 ms | 104 ms | 13.8× |
| `gen-wide-l` | 233,589 | 12.9 ms | 112 ms | 8.65× |

Since this run, a daemon that has the project in memory answers an unchanged build from the
memo of the last build, as a restarted daemon already did. It no longer plans the link
again. `benchmarks/results` has no full run with this change yet.
[History](benchmarks/history.md#after-2026-12-04-unchanged-builds-answered-from-the-memo)
has the spot measurements.

## Debug information

Ebe writes DWARF debug information by default, and `EBE_DEBUG_INFO=0` leaves it out. Debug
information costs little time and adds about a fifth to the program's size:

| Project | Cold, with | without | After an edit, with | without | Program, with | without |
|---|---:|---:|---:|---:|---:|---:|
| `hello` | 166 ms | 167 ms | 31.2 ms | 32.2 ms | 83 KiB | 74 KiB |
| `wordfreq` | 164 ms | 164 ms | 33.9 ms | 34.1 ms | 118 KiB | 100 KiB |
| `workspace` | 180 ms | 183 ms | 33.3 ms | 33.2 ms | 146 KiB | 121 KiB |
| `interp` | 186 ms | 181 ms | 37.1 ms | 37.6 ms | 262 KiB | 221 KiB |
| `gen-deps` | 190 ms | 186 ms | 37.1 ms | 35.3 ms | 377 KiB | 310 KiB |
| `gen-wide-s` | 185 ms | 186 ms | 36.3 ms | 36.2 ms | 421 KiB | 348 KiB |
| `gen-generic` | 316 ms | 308 ms | 60.1 ms | 58.5 ms | 4607 KiB | 3817 KiB |
| `gen-wide-m` | 267 ms | 252 ms | 47.2 ms | 47.4 ms | 3392 KiB | 2763 KiB |
| `gen-game` | 758 ms | 684 ms | 81.1 ms | 78.8 ms | 18803 KiB | 15477 KiB |
| `gen-wide-l` | 569 ms | 504 ms | 78.4 ms | 75.7 ms | 13383 KiB | 10895 KiB |

Cargo without debug information (`CARGO_PROFILE_DEV_DEBUG=0`) is in the full report. The
comparisons barely move. Runs before 2026-12-04 compared Ebe, which already wrote debug
information, with Cargo without debug information.

## Checking

`ebe check` against `cargo check`.

| Project | Lines | From nothing: Ebe | cargo | cargo ÷ Ebe | After an edit: Ebe | cargo | cargo ÷ Ebe |
|---|---:|---:|---:|---:|---:|---:|---:|
| `hello` | 5 | 111 ms | 126 ms | 1.13× | 4.82 ms | 124 ms | 25.7× |
| `wordfreq` | 180 | 114 ms | 143 ms | 1.25× | 6.24 ms | 133 ms | 21.3× |
| `workspace` | 553 | 129 ms | 216 ms | 1.67× | 5.91 ms | 165 ms | 27.9× |
| `interp` | 1,687 | 127 ms | 194 ms | 1.53× | 7.66 ms | 137 ms | 17.9× |
| `gen-deps` | 5,269 | 131 ms | 276 ms | 2.12× | 7.54 ms | 197 ms | 26.2× |
| `gen-wide-s` | 5,874 | 128 ms | 245 ms | 1.92× | 6.56 ms | 153 ms | 23.4× |
| `gen-generic` | 9,665 | 130 ms | 839 ms | 6.46× | 10.1 ms | 282 ms | 28.1× |
| `gen-wide-m` | 58,389 | 156 ms | 1.30 s | 8.33× | 8.41 ms | 440 ms | 52.4× |
| `gen-game` | 168,189 | 221 ms | 5.01 s | 22.7× | 12.6 ms | 1.53 s | 122× |
| `gen-wide-l` | 233,589 | 268 ms | 5.08 s | 19.0× | 13.3 ms | 1.63 s | 123× |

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
| `hello` | 5 | 31.2 ms | 179 ms | 5.73× |
| `wordfreq` | 180 | 34.6 ms | 250 ms | 7.21× |
| `workspace` | 553 | 7.45 ms | 273 ms | 36.6× |
| `interp` | 1,687 | 32.3 ms | 264 ms | 8.19× |
| `gen-deps` | 5,269 | 9.90 ms | 292 ms | 29.5× |
| `gen-wide-s` | 5,874 | 36.4 ms | 239 ms | 6.57× |
| `gen-generic` | 9,665 | 78.5 ms | 616 ms | 7.85× |
| `gen-wide-m` | 58,389 | 51.7 ms | 785 ms | 15.2× |
| `gen-game` | 168,189 | 148 ms | 2.45 s | 16.5× |
| `gen-wide-l` | 233,589 | 95.9 ms | 2.55 s | 26.6× |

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

Cranelift trades running speed for build speed. It inlines nothing, so code made of many
small calls runs 3 to 8 times slower than Rust. The physics loop, which is all operators on
small structs, runs 29 times slower. Cranelift is the default for development builds,
where build speed matters more. Build with `--release --backend llvm` to judge how fast a
game will run.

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
