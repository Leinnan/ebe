# Benchmarks

How long `ebe` takes to build and check a project, next to `cargo` on the same project
written in Rust. How fast the compiled programs run is measured separately, in
[Running speed](#running-speed).

- The projects, the method and what the numbers do not show:
  [benchmarks/README.md](../benchmarks/README.md).
- Every table and every single timing of the latest run:
  [the full report](../benchmarks/results/2026-12-04-apple-m5-max.md) and its
  [JSON](../benchmarks/results/2026-12-04-apple-m5-max.json).
- The runs of 2026-11-28, the source of [Optimised builds](#optimised-builds) and of
  [What changed since the first run](#what-changed-since-the-first-run):
  [report](../benchmarks/results/2026-11-28b-apple-m5-max.md) and
  [JSON](../benchmarks/results/2026-11-28b-apple-m5-max.json), and the one before it,
  [report](../benchmarks/results/2026-11-28-apple-m5-max.md) and
  [JSON](../benchmarks/results/2026-11-28-apple-m5-max.json).

Unless a section says otherwise, the numbers below are from 2026-12-04 on an Apple M5 Max
(18 cores, Darwin 25.5.0 arm64), with a release build of Ebe at commit `9aee692` without
the LLVM backend, as the installer ships it, and rustc 1.100.0 (0ef1bc386 2026-11-09).
Each is the median of 5 runs of the command, timed from start to exit. `hello`,
`wordfreq`, `workspace` and `interp` are written by hand; the `gen-…` projects are
generated.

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

Since these runs a daemon that has the project in memory answers an unchanged build from
the memo of the last one, as a restarted daemon already did, instead of planning the link
again: `gen-wide-l` went from 12.9 to 9.4 ms and `hello` from 6.7 to 5.8 ms
(`benchmarks/results` has no full run with it yet). Of the 3.4 ms the daemon now spends on
`gen-wide-l`, 3.2 ms is the scan of its 801 files; the rest of the 9.4 ms is starting the
client and reaching the daemon.

## Debug information

Ebe writes DWARF by default; `EBE_DEBUG_INFO=0` leaves it out. It costs little time and
about a fifth of the program's size:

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

Cargo without debug information (`CARGO_PROFILE_DEV_DEBUG=0`) is in the full report; the
comparisons barely move. Runs before 2026-12-04 compared Ebe with cargo without debug
information on both sides, although Ebe already wrote it.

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

## Optimised builds

`ebe build --release --backend llvm` (LLVM O3) against `cargo build --release`, from the
2026-11-28 run: the latest run used an `ebe` without the LLVM backend.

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
development build. In the generated `gen-wide` projects that is a package every other
package uses; `workspace` and `gen-deps` need no new object, because nothing calls the
function. Optimised builds after the same change, from 2026-11-28, are in that run's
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

## Incremental reliability rerun

These are seven-run medians from the Apple M5 Max using Cranelift builds. Both compiler
binaries included LLVM support and ran the same fixtures. The `gen-wide-l` fixture now
includes a function whose return type the `api-used` scenario edits across runs.

| Project | Build scenario | Before reliability changes | After reliability changes |
|---|---|---:|---:|
| `hello` | No change | 9.90 ms | 10.6 ms |
| `hello` | Function body edit | 47.7 ms | 47.4 ms |
| `hello` | Unused declaration added | 47.8 ms | 47.5 ms |
| `gen-wide-l` | No change | 27.0 ms | 26.0 ms |
| `gen-wide-l` | Function body edit | 158 ms | 152 ms |
| `gen-wide-l` | Unused declaration added | 594 ms | 634 ms |
| `gen-wide-l` | Called function signature changed | 628 ms | 638 ms |

Both interface edits on `gen-wide-l` rechecked all 801 project files and regenerated 802
objects, including one generated shard. The timings are from one run of the comparison.

```bash
target/release/ebe-bench --filter hello,gen-wide-l --variants ebe-cranelift \
  --scenarios noop,body,api,api-used --runs 7
```

## Rebuilds with per-file dependency tracking

Seven-run medians on an Apple M5 Max, using release builds of the compiler with LLVM
support enabled and Cranelift selected for the benchmarks. The baseline includes the
build and editor reliability changes.

| Scenario | `hello` before → after | `gen-wide-l` before → after |
|---|---:|---:|
| Cold build | 139 → 132 ms | 687 → 666 ms |
| No change | 13.0 → 12.3 ms | 27.6 → 21.2 ms |
| Function body edit | 50.9 → 49.4 ms | 163 → 161 ms |
| Unused public declaration added | 51.2 → 49.3 ms | 540 → 186 ms |
| Called function signature changed | — | 632 → 272 ms |

Each unused declaration edit on `gen-wide-l` now checks one file and emits one object.
Each signature edit checks and emits the declaration file and its 199 callers.
Both scenarios reuse the generated shard. The baseline checked 801 files and emitted
802 objects in each scenario.

## What the numbers say

**Rebuilding after an edit is where Ebe is furthest ahead, and the gap grows with the
project.** A rebuild after a change inside a function takes Ebe 30 to 80 ms at every size
measured, because one file is re-checked, one object is regenerated and the program is
linked again. Cargo recompiles the crate the function is in: 0.2 to 0.3 s for the
hand-written projects and 2.3 s for the 234,000-line one. `ebe check` after an edit stays
under 15 ms throughout.

**From nothing, Ebe is ahead at every size, by more the larger the project.** A cold
`ebe build` of `hello` takes 166 ms against cargo's 188 ms, although Ebe starts a daemon and
checks its core library from source where cargo has a standard library that is compiled
already. From a few hundred to a few thousand lines Ebe needs about half of cargo's time,
and from 58,000 lines on a seventh to a thirteenth. `ebe check` reads, parses and checks
the 234,000 lines in about a quarter of a second.

**Small projects got slower from nothing since 2026-11-28.** A cold `ebe check` of `hello`
took 78 ms then and 111 ms now, a cold build 134 ms then and 166 ms now, although the
older `ebe` also paid about 7 ms to load LLVM. Large projects got faster in the same time
(`gen-wide-l` from 694 to 569 ms), so the fixed part of a cold build grew: most likely the
core library, which gained threads, networking, processes, files and more since and is
checked again in every new project. Phase S8 of the improvement plan, checking the core
library when the compiler is built, is aimed at exactly that part; it was not profiled
for this run.

**Optimised builds follow the same pattern.** From nothing they take Ebe about half of
cargo's time on most of the projects. Cargo's `release`
profile does not compile incrementally, so every edit costs a full build there; Ebe's LLVM
builds still regenerate only what changed.

**Programs heavy in generic instances favour Ebe most.** `gen-generic` puts 200 struct
types through the collections and the derived operations, and is where the two differ
most: ten times from nothing, in a development build and in an optimised one. The likely
reason, which these measurements do not prove, is that Rust compiles the derived `Clone`,
`PartialEq`, `Hash`, `Ord` and `Debug` code of every type through LLVM, while Ebe
generates the same operations as small glue functions.

## Where the time went in the original runs

The original runs exposed the following costs. Use `ebe build --timings` to measure the stages
on your own project.

1. **A change to a widely imported package rebuilds almost everything.** Adding one public
   function to the package all others import costs 0.59 s of the 0.69 s that a cold build of
   `gen-wide-l` takes. That is a quarter of cargo's time, but every package that imports
   the changed one is still checked and compiled again, whether or not it uses what changed.
2. **Linking is the largest single step of a large build.** Of a cold build of `gen-wide-l`
   about a quarter is the link: half of that writing its 800 object files, which a file
   system does one at a time however many threads bring them, and half the system linker.
   For `hello` the linker's 40 ms are a third of the build.
3. **Restarting the daemon was not free on a large project.** The first build after the
   daemon had stopped took 126 ms on `gen-wide-l` with nothing changed, against 27 ms with
   the daemon running. Since a daemon remembers the last build it answered, that is 27 ms
   against 13 ms (16 ms against 6 ms for `hello`); the table is from 2026-11-28:

| Project | Lines | Nothing changed | Daemon restarted |
|---|---:|---:|---:|
| `hello` | 5 | 10.7 ms | 37.9 ms |
| `wordfreq` | 181 | 10.1 ms | 38.0 ms |
| `workspace` | 553 | 10.3 ms | 38.2 ms |
| `interp` | 1,685 | 10.5 ms | 39.0 ms |
| `gen-deps` | 5,269 | 10.5 ms | 39.5 ms |
| `gen-wide-s` | 5,873 | 10.4 ms | 39.9 ms |
| `gen-generic` | 9,665 | 10.3 ms | 40.6 ms |
| `gen-wide-m` | 58,388 | 13.3 ms | 58.5 ms |
| `gen-wide-l` | 233,588 | 27.1 ms | 126 ms |

4. **Fixed costs.** A cold build of `hello` takes 134 ms: starting a daemon, creating its
   cache, checking the core library and linking. An `ebe` built with the LLVM backend also
   loads the LLVM library in every command, including the thin client: a build with nothing
   to do took 10 ms with it on 2026-11-28. The 2026-12-04 numbers are from an `ebe`
   without LLVM, as the installer ships it, and a build with nothing to do takes 6 to 13 ms.
5. **LLVM is slower than Cranelift once there is much to compile.** `ebe build --backend
   llvm` without optimisation takes the same time as Cranelift on the small projects, and
   1.2 s against 0.7 s for a cold build of `gen-wide-l`. Optimised, the same build takes
   3.7 s.
6. **Development builds are not optimised.** Cranelift compiles them as they are written,
   which is what makes them quick to produce: the programs are larger than optimised ones
   (see the sizes in the full report) and slower, by how much was not measured here.
   `ebe build --release` optimises.
7. **Finding the generic instances a program needs is done on one core.** It is 50 ms of a
   cold build of `gen-generic` and of `gen-wide-l`, and the one step of a build that does
   not get shorter with more cores.

## What changed since the first run

The first run measured Ebe at commit `4fa8680`. Its findings, and a look at what makes the
Odin and Jai compilers fast, led to the changes measured above:

- Files are parsed, summarised and checked on every core. Before, only code generation was
  spread over the cores, and on `gen-wide-l` about 70% of a cold build was spent in the part
  before it.
- Of the core library and of dependencies, only what the program reaches is compiled.
- Development builds are compiled by Cranelift without optimisation, and the backends no
  longer verify their own input in every build.
- A build with nothing to do no longer works out the program's generic instances again.
- The compiler uses an allocator made for many small allocations on many threads.
- The cache is written behind the request, not waited for; a new project's cache file is
  created once, not twice; and a command no longer hashes the compiler's executable to
  greet the daemon.

How they work is in [Daemon, Stage Cache & Architecture](daemon-and-architecture.md#what-keeps-a-build-short).
Ebe's times before and after, with the default backend:

| Project | `check` from nothing | `build` from nothing | Nothing changed | Daemon restarted | After an edit | After a visible change |
|---|---:|---:|---:|---:|---:|---:|
| `hello` | 168 ms → 77.9 ms | 226 ms → 134 ms | 21.8 ms → 10.7 ms | 61.5 ms → 37.9 ms | 72.5 ms → 47.3 ms | 73.9 ms → 47.8 ms |
| `wordfreq` | 170 ms → 79.8 ms | 228 ms → 136 ms | 21.5 ms → 10.1 ms | 63.2 ms → 38.0 ms | 81.8 ms → 51.7 ms | 86.0 ms → 53.6 ms |
| `workspace` | 177 ms → 73.4 ms | 239 ms → 139 ms | 21.5 ms → 10.3 ms | 63.9 ms → 38.2 ms | 76.1 ms → 50.2 ms | 84.9 ms → 55.4 ms |
| `interp` | 188 ms → 79.7 ms | 264 ms → 147 ms | 24.7 ms → 10.5 ms | 68.1 ms → 39.0 ms | 91.7 ms → 56.9 ms | 98.1 ms → 65.0 ms |
| `gen-deps` | 218 ms → 80.6 ms | 297 ms → 145 ms | 22.3 ms → 10.5 ms | 70.7 ms → 39.5 ms | 84.9 ms → 54.0 ms | 133 ms → 62.5 ms |
| `gen-wide-s` | 222 ms → 81.1 ms | 305 ms → 146 ms | 22.6 ms → 10.4 ms | 71.8 ms → 39.9 ms | 85.9 ms → 55.1 ms | 144 ms → 63.7 ms |
| `gen-generic` | 297 ms → 82.2 ms | 931 ms → 237 ms | 110 ms → 10.3 ms | 178 ms → 40.6 ms | 207 ms → 123 ms | 423 ms → 149 ms |
| `gen-wide-m` | 659 ms → 103 ms | 912 ms → 236 ms | 34.1 ms → 13.3 ms | 162 ms → 58.5 ms | 112 ms → 78.0 ms | 623 ms → 155 ms |
| `gen-wide-l` | 2.12 s → 244 ms | 3.03 s → 694 ms | 78.7 ms → 27.1 ms | 496 ms → 126 ms | 187 ms → 150 ms | 2.30 s → 589 ms |

And with LLVM, from nothing:

| Project | LLVM, no optimisation, from nothing | LLVM O3, from nothing |
|---|---:|---:|
| `hello` | 223 ms → 135 ms | 258 ms → 143 ms |
| `wordfreq` | 232 ms → 146 ms | 263 ms → 193 ms |
| `workspace` | 240 ms → 151 ms | 274 ms → 210 ms |
| `interp` | 264 ms → 162 ms | 331 ms → 268 ms |
| `gen-deps` | 304 ms → 159 ms | 395 ms → 194 ms |
| `gen-wide-s` | 314 ms → 162 ms | 399 ms → 216 ms |
| `gen-generic` | 947 ms → 332 ms | 2.30 s → 1.21 s |
| `gen-wide-m` | 935 ms → 318 ms | 1.69 s → 954 ms |
| `gen-wide-l` | 2.97 s → 1.17 s | 6.01 s → 3.73 s |

Cargo's times moved by a tenth or less between the two runs, which is the noise of the
machine. One thing got worse on purpose: a development build's program is no longer
optimised, so it is larger (14.6 MiB against 11.5 MiB for `gen-wide-l`) where the part of
the core library it does not use no longer makes up for it (36 KiB against 80 KiB for
`hello`).

## Found along the way

Two defects in Ebe turned up while the suite was built. Neither affects the numbers above.

- **A build right after `ebe daemon stop` could fail** with `the Ebe daemon could not start:
  Database already open. Cannot acquire lock.` The stopped daemon let go of its lock before
  it had closed its cache, and a daemon started in that moment could not open it. It happened
  once in several hundred restarts in the first run, and every time once daemons started
  faster. It is fixed: a daemon closes its cache before it gives up the lock, and one that
  is starting waits for the one that is stopping.
- **`{:.3}` rounds differently from Rust.** `18622.0 / 4000.0` prints as `4.656` in Ebe and
  `4.655` in Rust, which rounds the value the float actually holds. `wordfreq` prints its
  average with whole numbers for that reason.

## A project the size of a ported game

`gen-game` generates about 170,000 lines across 20 packages of 12 files. Each package
uses a few of the ones below it. The fixture includes a vector type in
`f32` and its operators, a trait and a generic function stepping bodies through ticks, enums
with data and maps. It was measured alone, on 2026-12-02 and the same machine, with 3 runs
of each command: [report](../benchmarks/results/2026-12-02-gen-game-apple-m5-max.md),
[JSON](../benchmarks/results/2026-12-02-gen-game-apple-m5-max.json).

| 168,189 lines | From nothing: Ebe | cargo | cargo ÷ Ebe | After an edit: Ebe | cargo | cargo ÷ Ebe |
|---|---:|---:|---:|---:|---:|---:|
| Check | 224 ms | 5.12 s | 22.8× | 18.7 ms | 1.57 s | 84× |
| Build (Cranelift : dev-nodebug) | 795 ms | 7.94 s | 9.98× | 91.2 ms | 2.29 s | 25× |
| Build (LLVM release : release) | 9.49 s | 13.27 s | 1.40× | 273 ms | 13.35 s | 49× |

The development numbers sit with `gen-wide-l`'s above: a check or a build after an edit
stays under 100 ms. The optimised build from nothing is the exception, at 1.4 times
cargo's speed instead of 2.4: inlining across files (see [Running speed](#running-speed))
hands LLVM a copy of every small function each object calls, which costs 5.2 s against
9.0 s from nothing on this project and is what makes math-heavy code run near Rust's speed.
Importing one level of calls instead of three saved 2% of the time and lost much of the
speed, so it stays at three.

The editor and `ebe watch --hot` were measured on the same project by hand, with the
release compiler:

- **The language server** (`ebe lsp`), started with nothing cached, answers its first
  hover 0.3 s after it is started and the file opened. Then hover, go to definition and
  completion take 0.3 ms, all references to a function 7 ms, and a hover right after an
  edit 2 ms. Diagnostics after an edit arrive 160 ms after it, 150 ms of which is the
  pause the server waits for typing to stop.
- **Hot patches** (`ebe watch --hot`, a function body edited in a running program) took
  270 to 340 ms. A hot build hashed the code of every function in the program on every
  build, to compare its patches against, where a normal build takes 18 ms for the same
  step; the hashes are now kept from one build to the next for the functions that did not
  change. Patches take 100 to 120 ms since, and the first change to a function of the
  package every other one uses, 190 ms.

## Running speed

[`benchmarks/runtime`](../benchmarks/runtime/) is one program written in Ebe and in Rust that
times the work a game does each frame: vector math through `core::math3d` (`Vec3`, and the
SIMD-backed `Vec3A`), building a 256×256 terrain mesh, a fixed-step loop of eight bodies,
pushing 50 million `u32`s into a `Vec`, and a million keys in a hash map. Each line prints
a checksum; the ports agree on all of them except the physics loop's last digits.

The numbers are milliseconds, the best of three runs, on the same machine as above on
2026-12-02, with Ebe from the commit that adds this section and rustc 1.100.0. Ebe built
with `--release`; Rust with `cargo build --release`.

| Benchmark | Cranelift | LLVM, without inlining across files | LLVM | Rust | LLVM ÷ Rust |
|---|--:|--:|--:|--:|--:|
| vec3 | 1105.3 | 542.7 | 325.6 | 283.0 | 1.15× |
| vec3a | 1176.4 | 585.4 | 329.8 | 282.7 | 1.17× |
| mesh | 85.1 | 49.5 | 30.1 | 11.1 | 2.7× |
| physics | 200.6 | 60.0 | 13.0 | 7.0 | 1.9× |
| push | 323.5 | 203.3 | 59.6 | 39.2 | 1.5× |
| map | 182.7 | 79.1 | 57.7 | 55.8 | 1.03× |

**With LLVM, math-heavy code runs close to Rust.** An LLVM release build gives each object
copies of the small functions it calls in other files (`available_externally`, to a depth
of three), so the operators of `core::math3d`, `Vec` indexing and pushing, and `Map`
lookups inline into the code that uses them, as Rust inlines across crates. Without that,
the third column, every `a + b` on vectors from core was a call: inlining made vector math
1.7 times faster, the physics loop 4.6 times and pushing 3.4 times.
`EBE_NO_CROSS_INLINE=1` turns it off.

**Cranelift trades running speed for build speed.** It inlines nothing, so code made of
many small calls runs 3 to 8 times slower than Rust, and the physics loop, all operators on
small structs, 29 times. That is the default for development builds, where how fast the
program is built matters more; build with `--release --backend llvm` to judge how fast a
game will run.

**What is left.** The mesh benchmark is still 2.7 times slower than Rust, which has not
been looked into; for each vertex it reads one `Vec` and pushes into three. `Vec3A` is no
faster than `Vec3` in Ebe or in Rust here, probably because each step's square root and
division take most of its time.

## How far to trust a number

For the first run the suite was run twice in full on the same machine, which was not
otherwise idle. Between the two the median of a measurement moved by 5% in the middle case
and by up to a third in the worst. The ratios between Ebe and cargo were steadier: they
moved by 3% in the middle case, by 10% or less for nine in ten, and none changed sides.
The numbers on this page are from one run. Read a ratio near 1× as "about the same", and
the large ones as large.

The comparison has built-in asymmetries, described in
[benchmarks/README.md](../benchmarks/README.md): Ebe keeps a daemon warm between commands
and cargo does not, the Rust ports are direct translations rather than idiomatic Rust, and
the generated projects are repetitive code. Linux was not measured.

## Running them yourself

```bash
cargo build --release -p ebe
```

```bash
cargo run --release -p ebe-bench
```

A full run takes about half an hour on the machine above. `cargo run --release -p ebe-bench
-- --quick` finishes in a few minutes and is enough to see that everything works.
