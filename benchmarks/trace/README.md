# Runtime trace benchmark

`trace_bench` is a workload for `ebe run --trace`: recursive `fib` calls, most of them tiny,
on the main thread and on worker threads that call at the same time. `trace_bench <depth>
<threads>` computes `fib(depth)` on the main thread and on each of `threads` workers. That is
about `2 × fib(depth) × (threads + 1)` traced calls, and twice as many events.

`run.py` runs it untraced and traced, then reads the trace back. It reports:

- **Per event**: the extra wall time of the traced run, divided by the events recorded.
  Each run is a whole `ebe run`, so a fixed cost of about 20 ms (the build check and
  process start) is in both runs.
- **Trace**: the file size, and bytes per event.
- **Load**: the time and peak memory of `ebe inspect trace`, which reads the whole file
  and prints its report.
- **Perfetto export**: the time to write the `.pftrace` with `ebe inspect trace --format
  perfetto`, and its size.

## Running

From the repository root, with a release `ebe` built (`cargo build --release -p ebe`):

```sh
python3 benchmarks/trace/run.py
python3 benchmarks/trace/run.py --depth 37 --threads 2 --repeat 1 --no-perfetto   # about 700M events, 1 GiB
```

`--ebe` picks another binary, and `--limit` passes `--trace-limit` (the default, `0`, records
everything). `--no-perfetto` skips the export, whose file takes about 34 bytes per event.
`--json FILE` also writes the numbers as JSON.

## Results

On an Apple M5 Max (macOS, development builds with Cranelift), on 2026-12-08:

| Threads | Events | Untraced | Traced | Per event | Trace | Per event | Load | Load RSS | Perfetto export | Perfetto file |
|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 8,077,620 | 0.02 s | 0.14 s | 15.3 ns | 11.6 MiB | 1.51 B | 0.12 s | 10.9 MiB | 0.58 s | 258.1 MiB |
| 4 | 32,310,468 | 0.02 s | 0.32 s | 9.2 ns | 46.5 MiB | 1.51 B | 0.45 s | 13.4 MiB | 2.35 s | 1055.4 MiB |
| 3 (`fib(37)`) | 703,587,052 | 0.26 s | 6.38 s | 8.7 ns | 1013.5 MiB | 1.51 B | 9.61 s | 106.5 MiB | – | – |

The first two rows are the default run; the last is `--depth 37 --threads 2 --repeat 1
--no-perfetto`. The per-event cost is wall time, so threads that record in parallel lower it.
On one thread, most of the cost is reading the clock (`mach_absolute_time`, about 12 ns on
this machine). No events were dropped: when the writer falls behind, the recording threads
wait for it.

On the 1 GiB trace, `ebe inspect --serve` answers a timeline window or a flame graph zoom in
under 2 ms once the trace has loaded.
