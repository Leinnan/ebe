# Flecs and world in Ebe

This benchmark runs the same deterministic workloads through the public
[`flecs`](../../../vendor/flecs/README.md) and [`world`](../../../vendor/world/README.md)
packages. Each pair is checked for equal logical results before its timings are reported.

## Reproduce

From the repository root, with an Ebe build that includes LLVM:

```sh
(cd benchmarks/ecs/compare && ebe run --release --backend llvm -- 7)
(cd benchmarks/ecs/compare && ebe run --release --backend cranelift -- 7)
```

The first run of each pair is a warm-up. The harness then alternates library order
and rebuilds the fixture before each sample. It keeps fixture construction, reusable
query creation, group setup, and worker creation outside the timed interval. The
parallel cases also keep the final checksum scan outside that interval. The reported
values are the median and the observed minimum and maximum in milliseconds.

Both large fixtures have 20,000 entities using the seed and component values from the
[existing ECS benchmark](../README.md). Every hundredth entity has `Selected`. The
`few` fixture has two populated matching archetypes in Flecs. In `many`, combinations
of five extra markers raise that number to 40 for the dense queries. Both libraries
receive the same markers, values, and insertion order.

| Workload | What is timed |
| --- | --- |
| `single` | 50 read passes over positions with slices in both packages |
| `dense_rows` | 50 two-component joins using each package's row callback |
| `dense_batch` | The same join through contiguous columns, with a `world` owning group |
| `join3` | 50 weighted joins through three contiguous columns, with a `world` owning group |
| `selective` | 200 scans of the 1% marked entities, using `world`'s filtered row query and Flecs batches |
| `toggle` | Five rounds of adding, counting, and removing a marker on every entity |
| `system_1`, `system_2`, `system_4` | 20 scheduler updates of one system doing 64 rounds of integer mixing per entity |
| `small_queries` | 100,000 fresh queries matching four of six entities, including query removal for Flecs |
| `churn` | 20,000 cycles of spawn, set, read back, and despawn in an initially empty world |

Reusable Flecs queries are cached. The fresh queries are uncached, and their native
creation and cleanup are timed. The parallel rows use one, two, or four execution
threads. The `world` pool has one fewer helper because the calling thread also works.
These are timings of the Ebe APIs, including their callback and FFI costs.

## Results

Apple M5 Max with 18 logical processors, macOS 26.5.1, Ebe 0.1.0
(`7292a9f37176`), and Apple Clang 21.0.0. Ebe used its release profile with the
default target CPU and without link-time optimization. The native Flecs archive was
built at `-O2` with `FLECS_NDEBUG` for both runs. Times are median [min, max] in ms
over seven samples. All 20 workload and fixture pairs produced identical checksums
with both compilers.


### LLVM 22.1

| Layout | Workload | world | flecs |
| --- | --- | ---: | ---: |
| few | `single` | 0.067 [0.065, 0.104] | 0.067 [0.066, 0.116] |
| few | `dense_rows` | 4.623 [4.353, 4.938] | 4.539 [4.414, 4.797] |
| few | `dense_batch` | 0.210 [0.196, 0.239] | 1.038 [1.008, 1.081] |
| few | `join3` | 0.253 [0.248, 0.263] | 1.393 [1.375, 1.438] |
| few | `selective` | 0.213 [0.201, 0.222] | 0.015 [0.014, 0.015] |
| few | `toggle` | 6.423 [6.349, 6.592] | 5.870 [5.828, 6.068] |
| few | `system_1` | 34.750 [34.159, 35.243] | 32.916 [32.364, 33.048] |
| few | `system_2` | 17.452 [17.314, 17.773] | 16.661 [16.320, 17.033] |
| few | `system_4` | 9.094 [8.863, 9.390] | 9.040 [8.557, 9.157] |
| many | `single` | 0.093 [0.093, 0.121] | 0.116 [0.114, 0.117] |
| many | `dense_rows` | 4.502 [4.109, 4.667] | 4.541 [4.390, 4.709] |
| many | `dense_batch` | 0.210 [0.170, 0.228] | 1.070 [1.031, 1.189] |
| many | `join3` | 0.253 [0.250, 0.292] | 1.451 [1.406, 1.539] |
| many | `selective` | 0.202 [0.201, 0.210] | 0.044 [0.034, 0.044] |
| many | `toggle` | 7.665 [7.537, 7.957] | 6.809 [6.590, 7.357] |
| many | `system_1` | 34.532 [33.918, 34.812] | 32.584 [32.425, 33.062] |
| many | `system_2` | 17.857 [17.459, 18.406] | 17.068 [16.492, 17.419] |
| many | `system_4` | 9.141 [8.921, 9.550] | 8.670 [8.364, 9.266] |
| small | `small_queries` | 17.085 [16.521, 22.732] | 72.739 [71.220, 110.988] |
| empty | `churn` | 2.023 [1.988, 2.079] | 1.352 [1.316, 1.393] |

### Cranelift

| Layout | Workload | world | flecs |
| --- | --- | ---: | ---: |
| few | `single` | 0.746 [0.646, 0.814] | 0.709 [0.614, 0.779] |
| few | `dense_rows` | 48.078 [43.828, 51.842] | 14.621 [13.587, 18.618] |
| few | `dense_batch` | 3.303 [3.230, 3.431] | 1.509 [1.499, 1.596] |
| few | `join3` | 3.783 [2.722, 4.069] | 1.872 [1.719, 2.461] |
| few | `selective` | 2.357 [1.873, 2.908] | 0.078 [0.068, 0.121] |
| few | `toggle` | 36.287 [34.956, 37.207] | 9.641 [9.581, 10.843] |
| few | `system_1` | 106.777 [96.383, 122.289] | 71.535 [66.680, 88.155] |
| few | `system_2` | 56.091 [50.588, 65.342] | 39.011 [37.019, 42.805] |
| few | `system_4` | 29.462 [24.726, 57.845] | 20.576 [19.314, 46.023] |
| many | `single` | 0.816 [0.639, 0.848] | 0.877 [0.841, 0.932] |
| many | `dense_rows` | 53.265 [48.618, 59.378] | 16.617 [15.392, 17.457] |
| many | `dense_batch` | 3.365 [3.276, 4.274] | 2.129 [1.720, 2.660] |
| many | `join3` | 4.374 [3.877, 5.199] | 2.858 [2.465, 3.383] |
| many | `selective` | 1.999 [1.877, 2.274] | 0.177 [0.153, 0.199] |
| many | `toggle` | 46.868 [42.531, 48.545] | 12.507 [12.394, 12.995] |
| many | `system_1` | 114.744 [103.929, 117.690] | 71.128 [66.784, 83.568] |
| many | `system_2` | 58.391 [54.814, 61.938] | 40.812 [38.595, 45.526] |
| many | `system_4` | 29.284 [24.679, 31.125] | 20.863 [20.146, 30.376] |
| small | `small_queries` | 148.314 [141.668, 153.294] | 137.265 [124.442, 159.764] |
| empty | `churn` | 10.982 [10.543, 11.848] | 2.581 [2.492, 2.920] |

### What the measurements show

- LLVM dense row joins were close. With contiguous batches, `world`'s owning groups
  finished the two- and three-component joins about five times faster on these fixtures.
  Group creation was outside the timer.
- Flecs's cached queries scanned the marked 1% about 14 times faster with few archetypes
  and about 4.6 times faster with many. This workload compares the packages' available
  filtered iteration paths. Each Flecs batch contains matching rows, while `world` uses
  the sparse set of the marker to drive a row query.
- With LLVM, `world`'s fresh small queries took about a quarter of Flecs's time. Flecs
  used about two-thirds of `world`'s time in the spawn, set, read, and despawn loop.
- The four-thread movement workload took about 9 ms with LLVM in both libraries on
  the few-archetype fixture, roughly one quarter of their single-thread times.
- The backend changed the comparison. With Cranelift, Flecs led both contiguous joins
  and both row joins. Changing the Ebe backend recompiles `world`, the binding, and
  the workload's loops. The C archive is shared by the two builds.

## Storage and integration

| Area | `world` | `flecs` |
| --- | --- | --- |
| Component storage | A sparse set per component type. Owning groups keep selected tables aligned for batch access. | Matching component sets share an archetype. Iteration visits contiguous columns per table. Adding or removing a tag can move an entity to another archetype. |
| Query lifetime | A lightweight Ebe query descriptor can be reused across worlds or built on each call. | A query belongs to its world. A cached query keeps matching tables, and an uncached query avoids maintaining that cache. |
| Change tracking | Added and changed ticks are tracked per entity and component. | Upstream Flecs tracks changes per table and component for enabled cached queries. The Ebe package exposes lifecycle observers in this release. |
| Game code | Ebe-owned components, resources, typed message cursors, and access declarations in schedules. Existing Ebe engine integrations use these interfaces. | Reference-free, copyable components in native storage, built-in relationship pairs, lifecycle observers, and update systems that can process disjoint batches in parallel. |
| Deploying | Pure Ebe package. | Bundled C compiled by Ebe on each target. The browser pipeline uses one thread. |

See the upstream [query manual](https://github.com/SanderMertens/flecs/blob/v4.2.0/docs/Queries.md),
[relationship manual](https://github.com/SanderMertens/flecs/blob/v4.2.0/docs/Relationships.md),
and [systems manual](https://github.com/SanderMertens/flecs/blob/v4.2.0/docs/Systems.md).
Change detection, event delivery, and schedule ordering have different guarantees, so
the timed workloads focus on operations whose outcomes can be checked directly.
