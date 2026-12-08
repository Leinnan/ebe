# ECS runtime benchmarks

Workloads over the vendored [`world`](../../vendor/world/README.md) package. Run from the
repository root with `ebe` on your `PATH`; the first number is how many times to repeat
the workloads.

```sh
(cd benchmarks/ecs && ebe run --release --backend llvm -- 7)
(cd benchmarks/ecs && ebe run --release -- 7)            # the default Cranelift backend
(cd benchmarks/ecs && ebe run --release --backend llvm -- 7 --narrow)
```

Most workloads start from 20,000 entities generated from a fixed seed, each with a
`Position`, a `Velocity` and a `Mass`, and one in a hundred with a `Selected` marker. The
default also puts 32 extra component tables on an anchor entity; `--narrow` leaves them out
while keeping the entity IDs and the work. Every workload prints a checksum, which stays the
same across backends, thread counts and the two variants of a workload.

| Workload | What it does |
| --- | --- |
| `dense` | 50 passes of `(Write<Position>, Read<Velocity>)` |
| `single` | 50 passes of `Read<Position>` |
| `join3` | 50 passes of `(Write<Position>, Read<Velocity>, Read<Mass>)` |
| `selective` | 200 passes of `Read<Position>` with `with::<Selected>()` (1% of the entities) |
| `unchanged` | one change scan, then 10,000 schedule runs that find nothing changed |
| `sparse_changes` | 1,000 schedule runs, each editing 1% of the positions and counting the changes |
| `churn` | 20,000 spawn, insert and despawn cycles reusing one entity slot |
| `toggle` | five rounds adding and removing a marker on every entity |
| `messages` | 2,000 messages sent and read in each of 100 frames |
| `spawn5` | 20,000 entities given five components one by one, then despawned |
| `bundle5` | the same with `spawn_batch` and a bundle of five |
| `small_queries` | 100,000 runs of a query built anew each time, with a `with` and a `without` filter, over a world of six entities where it matches four |
| `small_systems` | 2,500 runs of a schedule of 48 such systems: a third visit the rows, a third count them, a third find nothing `added` |
| `shuffled` | `dense` over tables filled in different orders, so every row needs a lookup |
| `propagate_static` | `propagate` over 13,000 entities in 1,000 trees, 100 schedule runs, nothing moving |
| `propagate_moving` | the same, with a tenth of the roots moving before each run |
| `hooks` | 20,000 insertions and removals of a component with add and remove hooks |
| `observers` | 20,000 `trigger_on` among 1,000 entities that each have an observer |
| `grouped_rows` | `dense` over a world that groups `(Position, Velocity)` |
| `grouped_slices` | the same through `for_each_slice` |
| `heavy_one_thread`, `heavy_pool` | 20 passes of a join doing 64 rounds of integer mixing per row, with `for_each` and with `par_for_each` |
| `schedule_one_thread`, `schedule_pool` | 50 runs of a schedule of three `add_par` systems over different components, without and with a pool |

The parallel workloads use a pool of every processor but one.

The [Flecs comparison](compare/README.md) runs matched workloads through both Ebe packages.

## Results

Median milliseconds across seven repeats (five for Cranelift) on an Apple M5 Max (18
processors), with the Ebe compiler `0.1.0` and the default 32 extra tables.

| Workload | LLVM | Cranelift |
| --- | ---: | ---: |
| `dense` | 4.58 | 43.23 |
| `single` | 1.68 | 10.68 |
| `join3` | 5.89 | 59.09 |
| `selective` | 0.22 | 1.53 |
| `unchanged` | 0.43 | 2.32 |
| `sparse_changes` | 51.85 | 259.61 |
| `churn` | 1.34 | 6.51 |
| `toggle` | 7.46 | 32.16 |
| `messages` | 1.34 | 8.94 |
| `spawn5` | 6.70 | 24.99 |
| `bundle5` | 6.97 | 26.03 |
| `small_queries` | 17.83 | 119.02 |
| `small_systems` | 15.30 | 95.99 |
| `shuffled` | 7.44 | 61.98 |
| `propagate_static` | 4.18 | 22.97 |
| `propagate_moving` | 15.98 | 96.59 |
| `hooks` | 0.93 | 4.83 |
| `observers` | 0.59 | 2.70 |
| `grouped_rows` | 4.25 | 35.67 |
| `grouped_slices` | 0.21 | 3.26 |
| `heavy_one_thread` | 33.90 | 91.51 |
| `heavy_pool` | 9.10 | 17.46 |
| `schedule_one_thread` | 172.06 | 448.47 |
| `schedule_pool` | 17.62 | 31.68 |

What the numbers say:

- Query-heavy code runs five to ten times faster with the LLVM backend: Cranelift does not
  inline, so every small method in a query loop is a call.
- A row of `dense` costs about 4.6 ns with LLVM; a grouped table read through slices about
  0.2 ns, close to a loop over plain `Vec`s. Groups pay off where a join runs every frame.
- `shuffled` shows the cost of the sparse lookup when tables were filled in different
  orders, which a group removes.
- `propagate_static` does little more than check that nothing changed; propagation costs
  what moved.
- `heavy_pool` adds an atomic counter to every row; `schedule_pool` has none, and three
  systems share the pool.
- A bundle costs what the separate inserts do; it changes when hooks run, not the speed.
- `small_queries` is what a run of a query costs before its rows: about 180 ns with LLVM,
  allocating nothing in the query. Most of what is left is the callback's captures, which a
  capturing closure moves to the heap where it is made. A system that runs a query or two
  a frame pays this once for each; `small_systems` is about 130 ns a system.

Query callbacks are closures, and the work per row includes the call of one. Within a
callback, a loop that writes through a captured reference (`*total += ..`) is slower
than one that keeps a local and writes once at the end.
