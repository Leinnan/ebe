# Benchmark history

This page keeps earlier compile-time measurements of Ebe, each with its date, newest first.
It is for readers who want to see how the numbers on [Benchmarks](../benchmarks.md)
developed. The current numbers are on that page. All measurements here were made on the
same Apple M5 Max (18 cores, Darwin 25.5.0 arm64).

## 2026-12-04 to 2026-12-15: more language and recovery

The language and core library grew between the 2026-12-04 run and the 2026-12-15 run.
Checks began validating generic instantiation, the checker covered more declarations and
const expressions, and the core library gained tracing, schemas, memory debugging and
more. The first 2026-12-15 run
([report](../../benchmarks/results/2026-12-15-apple-m5-max.md),
[JSON](../../benchmarks/results/2026-12-15-apple-m5-max.json)) showed the cost: on
`gen-wide-l`, a rebuild after an edit took 100.9 ms, a check after an edit 17.2 ms, an
unchanged build 13.1 ms, and a cold build 606 ms.

The latest run
([report](../../benchmarks/results/2026-12-15b-apple-m5-max.md),
[JSON](../../benchmarks/results/2026-12-15b-apple-m5-max.json)) followed changes to the
common rebuild path. Checks reuse instantiation results when an edit does not change the
generic calls it makes. Builds no longer rewrite the editor configuration file when the
selection has not changed. Link planning caches symbols and per-function settings instead
of recomputing them for every function. On `gen-wide-l`, the same edit now takes 87.1 ms
to build and 16.5 ms to check, an unchanged build takes 8.71 ms, and a cold build takes
629 ms. The remaining difference from 2026-12-04 is the larger language and core library,
not the fixed command overhead that the first run exposed.

| `gen-wide-l`, 233,589 lines | 2026-12-04 | 2026-12-15 | 2026-12-15, latest |
|---|---:|---:|---:|
| Cold build | 569 ms | 606 ms | 629 ms |
| Rebuild after an edit | 78.4 ms | 101 ms | 87.1 ms |
| Check after an edit | 13.3 ms | 17.2 ms | 16.5 ms |
| Unchanged build | 12.9 ms | 13.1 ms | 8.71 ms |

## After 2026-12-04: unchanged builds answered from the memo

These are spot measurements made after the 2026-12-04 run and before 2026-12-08. They are
not in `benchmarks/results`.

A daemon that has the project in memory now answers an unchanged build from the memo of
the last build, as a restarted daemon already did, instead of planning the link again.
With that change, an unchanged build of `gen-wide-l` went from 12.9 ms to 9.4 ms, and one
of `hello` from 6.7 ms to 5.8 ms. The "before" values come from the same spot
measurement. The 2026-12-04 run measured 6.39 ms for `hello`.

Of the 3.4 ms that the daemon then spent on `gen-wide-l`, 3.2 ms was the scan of the
project's 801 files. The rest of the 9.4 ms was starting the client and reaching the
daemon.

## 2026-12-02: `gen-game` measured alone

`gen-game` was measured alone on 2026-12-02, with three runs of each command:
[report](../../benchmarks/results/2026-12-02-gen-game-apple-m5-max.md),
[JSON](../../benchmarks/results/2026-12-02-gen-game-apple-m5-max.json). In this run the
Cranelift build is compared with Cargo without debug information (`dev-nodebug`). The
2026-12-04 run on [Benchmarks](../benchmarks.md) has newer checks and development builds.

| 168,189 lines | From nothing: Ebe | cargo | cargo ÷ Ebe | After an edit: Ebe | cargo | cargo ÷ Ebe |
|---|---:|---:|---:|---:|---:|---:|
| Check | 224 ms | 5.12 s | 22.8× | 18.7 ms | 1.57 s | 84× |
| Build (Cranelift : dev-nodebug) | 795 ms | 7.94 s | 9.98× | 91.2 ms | 2.29 s | 25× |
| Build (LLVM release : release) | 9.49 s | 13.27 s | 1.40× | 273 ms | 13.35 s | 49× |

A check or a development build after an edit stayed under 100 ms, as for `gen-wide-l`.

Hot patches (`ebe watch --hot`, a function body edited in a running program) first took
270 to 340 ms on this project. A hot build hashed the code of every function in the
program on every build, to compare its patches against. A normal build takes 18 ms for the
same step. Hot builds now keep the hashes from one build to the next for the functions that
did not change. Since then, patches take 100 to 120 ms.

## 2026-11-28 to 2026-12-04: small projects slower from nothing

Small projects got slower from nothing between the 2026-11-28 run and the 2026-12-04 run.
A cold `ebe check` of `hello` took 77.9 ms on 2026-11-28 and 111 ms on 2026-12-04. A cold
build took 134 ms then and 166 ms on 2026-12-04, although the older `ebe` also spent about
7 ms loading LLVM.

Large projects got faster in the same time: a cold build of `gen-wide-l` went from 694 ms
to 569 ms. So the fixed part of a cold build grew. The most likely cause is the core
library, which gained threads, networking, processes, files and more in that time, and
which is checked again in every new project. This part was not profiled for the
2026-12-04 run.

Sources: [2026-11-28 JSON](../../benchmarks/results/2026-11-28b-apple-m5-max.json),
[2026-12-04 JSON](../../benchmarks/results/2026-12-04-apple-m5-max.json).

## Rebuilds with per-file dependency tracking

Measured between 2026-11-28 and 2026-12-01, after the
[incremental reliability rerun](#incremental-reliability-rerun). The figures are
seven-run medians, from release builds of the compiler with LLVM support enabled and
Cranelift selected for the benchmarks. The baseline ("before") includes the build and
editor reliability changes.

| Scenario | `hello` before → after | `gen-wide-l` before → after |
|---|---:|---:|
| Cold build | 139 → 132 ms | 687 → 666 ms |
| No change | 13.0 → 12.3 ms | 27.6 → 21.2 ms |
| Function body edit | 50.9 → 49.4 ms | 163 → 161 ms |
| Unused public declaration added | 51.2 → 49.3 ms | 540 → 186 ms |
| Called function signature changed | none | 632 → 272 ms |

The baseline checked 801 files and emitted 802 objects in both interface scenarios. With
per-file dependency tracking, each unused declaration edit on `gen-wide-l` checks one file
and emits one object. Each signature edit checks and emits the declaration's file and its
199 callers. Both scenarios reuse the generated shard.

## Incremental reliability rerun

Measured between 2026-11-28 and 2026-12-01. These are seven-run medians of Cranelift builds.
Both compiler binaries included LLVM support and ran the same fixtures. For this rerun the
`gen-wide-l` fixture gained a function whose return type the `api-used` scenario edits
across runs.

| Project | Build scenario | Before reliability changes | After reliability changes |
|---|---|---:|---:|
| `hello` | No change | 9.90 ms | 10.6 ms |
| `hello` | Function body edit | 47.7 ms | 47.4 ms |
| `hello` | Unused declaration added | 47.8 ms | 47.5 ms |
| `gen-wide-l` | No change | 27.0 ms | 26.0 ms |
| `gen-wide-l` | Function body edit | 158 ms | 152 ms |
| `gen-wide-l` | Unused declaration added | 594 ms | 634 ms |
| `gen-wide-l` | Called function signature changed | 628 ms | 638 ms |

Both interface edits on `gen-wide-l` checked all 801 project files again and generated 802
objects again, including one generated shard. All the figures come from one invocation of
this command:

```bash
target/release/ebe-bench --filter hello,gen-wide-l --variants ebe-cranelift \
  --scenarios noop,body,api,api-used --runs 7
```

## Where the time went in the original runs

The runs of 2026-11-28 exposed the following costs. Figures are from those runs unless a
paragraph gives another date. Use `ebe build --timings` to measure the stages of a
project.

### A change to a widely imported package rebuilt almost everything

Adding one public function to the package that all others import cost 0.59 s of the
0.69 s that a cold build of `gen-wide-l` took. That was a quarter of Cargo's time. But
every package that imported the changed package was still checked and compiled again,
whether or not it used what changed.

### Linking was the largest single step of a large build

About a quarter of a cold build of `gen-wide-l` was the link. Half of that was writing its
800 object files, which a file system does one at a time however many threads write them.
The other half was the system linker. For `hello`, the linker's 40 ms were a third of the
build.

### Restarting the daemon was not free on a large project

The first build after the daemon had stopped took 126 ms on `gen-wide-l` with nothing
changed, against 27 ms with the daemon running. A daemon has since learned to remember the
last build it answered. In the 2026-12-04 run the same comparison is 26.7 ms against
12.9 ms for `gen-wide-l`, and 16.1 ms against 6.39 ms for `hello`. The table is from
2026-11-28:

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

### Fixed costs

A cold build of `hello` took 134 ms: starting a daemon, creating its cache, checking the
core library and linking. An `ebe` built with the LLVM backend also loads the LLVM library
in every command, including the thin client. On 2026-11-28 a build with nothing to do took
10 ms with it. The 2026-12-04 run used an `ebe` without LLVM, as the installer ships it,
and a build with nothing to do took 6 to 13 ms.

### LLVM was slower than Cranelift once there was much to compile

`ebe build --backend llvm` without optimization took the same time as Cranelift on the
small projects. For a cold build of `gen-wide-l` it took 1.2 s against 0.7 s. Optimized,
the same build took 3.7 s.

### Development builds are not optimized

Cranelift compiles development builds without optimization, which is what makes them quick
to produce. The programs are larger than optimized ones (see the sizes in the full report)
and slower, by an amount that was not measured here. `ebe build --release` optimizes.

### Finding the generic instances ran on one core

Finding the generic instances that a program needs took 50 ms of a cold build of
`gen-generic` and of `gen-wide-l`. It was the one step of a build that did not get shorter
with more cores.

## What changed since the first run

The first run, on 2026-11-28, measured Ebe at commit `4fa8680`. Its findings, and a study
of what makes the Odin and Jai compilers fast, led to these changes, measured in the second
run of 2026-11-28 (commit `4c05e48`):

- Files are parsed, summarized and checked on every core. Before, only code generation was
  spread over the cores, and on `gen-wide-l` about 70% of a cold build was spent in the part
  before it.
- From the core library and the dependencies, only the code the program reaches is
  compiled.
- Development builds are compiled by Cranelift without optimization, and the code
  generators no longer check their own input in every build.
- A build with nothing to do no longer works out the program's generic instances again.
- The compiler uses an allocator made for many small allocations on many threads.
- The cache is written after the response instead of before it. A new project's cache file
  is created once instead of twice. A command no longer hashes the compiler's executable to
  greet the daemon.

[What keeps a build short](../daemon-and-architecture/internals.md#what-keeps-a-build-short)
describes how these work. Ebe's times before and after, with the default backend:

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

With LLVM, from nothing:

| Project | LLVM, no optimization, from nothing | LLVM O3, from nothing |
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
machine.

One thing got worse on purpose. A development build's program is no longer optimized, so
it is larger: 14.6 MiB against 11.5 MiB for `gen-wide-l`. For `hello` it is smaller
(36 KiB against 80 KiB), because the part of the core library that the program does not use
is no longer compiled, which outweighs the missing optimization.

## Found along the way

Two defects in Ebe turned up while the suite was built for the first run, on 2026-11-28.
Neither affects the numbers on these pages.

### A build right after `ebe daemon stop` could fail

The build failed with `the Ebe daemon could not start: Database already open. Cannot
acquire lock.` The stopped daemon released its lock before it had closed its cache, and a
daemon started in that moment could not open the cache. It happened once in several
hundred restarts in the first run, and every time once daemons started faster.

It is fixed. A daemon closes its cache before it releases the lock, and a starting daemon
waits for the stopping one.

### `{:.3}` rounds differently from Rust

`18622.0 / 4000.0` prints as `4.656` in Ebe and as `4.655` in Rust, which rounds the value
that the float actually holds. `wordfreq` prints its average with whole numbers for that
reason.
