# Benchmarks

How long `ebe` takes to build and check a project, next to `cargo` on the same project
written in Rust. Only compile time is measured here, not how fast the compiled programs run.

- The projects, the method and what the numbers do not show:
  [benchmarks/README.md](../benchmarks/README.md).
- Every table and every single timing of this run:
  [the full report](../benchmarks/results/2026-11-28b-apple-m5-max.md) and its
  [JSON](../benchmarks/results/2026-11-28b-apple-m5-max.json).
- The run before it, from the same day and machine, which
  [What changed since the first run](#what-changed-since-the-first-run) compares with:
  [report](../benchmarks/results/2026-11-28-apple-m5-max.md),
  [JSON](../benchmarks/results/2026-11-28-apple-m5-max.json).

The numbers below are from 2026-11-28 on an Apple M5 Max (18 cores, Darwin 25.5.0 arm64), with Ebe
built with its LLVM backend from the change that follows commit `4c05e48`, and rustc 1.100.0
(0ef1bc386 2026-11-09). Each is the median of up to 7 runs of the command, timed from start
to exit. `hello`, `wordfreq`, `workspace` and `interp` are written by hand; the `gen-…`
projects are generated.

## Building while developing

`ebe build` (Cranelift) against `cargo build` without debug information, which Ebe did not
emit either. "After an edit" is a rebuild after changing a number inside one function.

| Project | Lines | From nothing: Ebe | cargo | cargo ÷ Ebe | After an edit: Ebe | cargo | cargo ÷ Ebe |
|---|---:|---:|---:|---:|---:|---:|---:|
| `hello` | 5 | 134 ms | 192 ms | 1.44× | 47.3 ms | 189 ms | 4.00× |
| `wordfreq` | 181 | 136 ms | 285 ms | 2.09× | 51.7 ms | 271 ms | 5.24× |
| `workspace` | 553 | 139 ms | 311 ms | 2.23× | 50.2 ms | 252 ms | 5.03× |
| `interp` | 1,685 | 147 ms | 357 ms | 2.42× | 56.9 ms | 280 ms | 4.91× |
| `gen-deps` | 5,269 | 145 ms | 353 ms | 2.44× | 54.0 ms | 263 ms | 4.86× |
| `gen-wide-s` | 5,873 | 146 ms | 366 ms | 2.50× | 55.1 ms | 248 ms | 4.50× |
| `gen-generic` | 9,665 | 237 ms | 2.40 s | 10.1× | 123 ms | 659 ms | 5.36× |
| `gen-wide-m` | 58,388 | 236 ms | 1.81 s | 7.67× | 78.0 ms | 758 ms | 9.73× |
| `gen-wide-l` | 233,588 | 694 ms | 6.58 s | 9.48× | 150 ms | 2.21 s | 14.7× |

Running the command again with nothing changed:

| Project | Lines | Nothing changed: Ebe | cargo | cargo ÷ Ebe |
|---|---:|---:|---:|---:|
| `hello` | 5 | 10.7 ms | 93.3 ms | 8.74× |
| `wordfreq` | 181 | 10.1 ms | 94.1 ms | 9.35× |
| `workspace` | 553 | 10.3 ms | 94.9 ms | 9.20× |
| `interp` | 1,685 | 10.5 ms | 94.2 ms | 8.97× |
| `gen-deps` | 5,269 | 10.5 ms | 100 ms | 9.59× |
| `gen-wide-s` | 5,873 | 10.4 ms | 94.3 ms | 9.04× |
| `gen-generic` | 9,665 | 10.3 ms | 94.5 ms | 9.21× |
| `gen-wide-m` | 58,388 | 13.3 ms | 98.7 ms | 7.43× |
| `gen-wide-l` | 233,588 | 27.1 ms | 107 ms | 3.95× |

## Checking

`ebe check` against `cargo check`.

| Project | Lines | From nothing: Ebe | cargo | cargo ÷ Ebe | After an edit: Ebe | cargo | cargo ÷ Ebe |
|---|---:|---:|---:|---:|---:|---:|---:|
| `hello` | 5 | 77.9 ms | 124 ms | 1.59× | 9.84 ms | 120 ms | 12.2× |
| `wordfreq` | 181 | 79.8 ms | 139 ms | 1.75× | 11.4 ms | 129 ms | 11.3× |
| `workspace` | 553 | 73.4 ms | 212 ms | 2.89× | 11.1 ms | 161 ms | 14.6× |
| `interp` | 1,685 | 79.7 ms | 191 ms | 2.39× | 13.1 ms | 136 ms | 10.4× |
| `gen-deps` | 5,269 | 80.6 ms | 270 ms | 3.35× | 12.0 ms | 197 ms | 16.5× |
| `gen-wide-s` | 5,873 | 81.1 ms | 242 ms | 2.98× | 12.3 ms | 152 ms | 12.3× |
| `gen-generic` | 9,665 | 82.2 ms | 828 ms | 10.1× | 18.5 ms | 271 ms | 14.6× |
| `gen-wide-m` | 58,388 | 103 ms | 1.26 s | 12.3× | 14.5 ms | 431 ms | 29.7× |
| `gen-wide-l` | 233,588 | 244 ms | 5.06 s | 20.8× | 27.2 ms | 1.51 s | 55.4× |

## Optimised builds

`ebe build --release --backend llvm` (LLVM O3) against `cargo build --release`.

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

A public function is added to the package that the rest of the project imports. In the
generated `gen-wide` projects that is a package every other package uses.

| Project | Lines | Development: Ebe | cargo | cargo ÷ Ebe | Optimised: Ebe | cargo | cargo ÷ Ebe |
|---|---:|---:|---:|---:|---:|---:|---:|
| `hello` | 5 | 47.8 ms | 189 ms | 3.95× | 55.3 ms | 189 ms | 3.42× |
| `wordfreq` | 181 | 53.6 ms | 262 ms | 4.88× | 106 ms | 336 ms | 3.18× |
| `workspace` | 553 | 55.4 ms | 279 ms | 5.04× | 121 ms | 451 ms | 3.74× |
| `interp` | 1,685 | 65.0 ms | 278 ms | 4.28× | 178 ms | 523 ms | 2.94× |
| `gen-deps` | 5,269 | 62.5 ms | 303 ms | 4.84× | 104 ms | 406 ms | 3.91× |
| `gen-wide-s` | 5,873 | 63.7 ms | 249 ms | 3.91× | 123 ms | 612 ms | 4.98× |
| `gen-generic` | 9,665 | 149 ms | 651 ms | 4.37× | 915 ms | 11.54 s | 12.6× |
| `gen-wide-m` | 58,388 | 155 ms | 789 ms | 5.08× | 940 ms | 2.31 s | 2.46× |
| `gen-wide-l` | 233,588 | 589 ms | 2.37 s | 4.03× | 3.73 s | 8.95 s | 2.40× |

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
project.** A rebuild after a change inside a function takes Ebe 50 to 150 ms at every size
measured, because one file is re-checked, one object is regenerated and the program is
linked again. Cargo recompiles the crate the function is in: 0.2 to 0.3 s for the
hand-written projects and 2.2 s for the 234,000-line one. `ebe check` after an edit stays
under 30 ms throughout.

**From nothing, Ebe is ahead at every size, by more the larger the project.** A cold
`ebe build` of `hello` takes 134 ms against cargo's 192 ms, although Ebe starts a daemon and
checks its core library from source where cargo has a standard library that is compiled
already. From a few hundred to a few thousand lines Ebe needs under half of cargo's time,
and at 58,000 and 234,000 lines an eighth to a tenth. `ebe check` reads, parses and checks
the 234,000 lines in a quarter of a second.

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
3. **Restarting the daemon is not free on a large project.** The first build after the
   daemon has stopped takes 126 ms on `gen-wide-l` with nothing changed, against 27 ms with
   the daemon running:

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
   to do takes 10 ms with it and about 3 ms without. All Ebe times on this page include
   those milliseconds.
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
