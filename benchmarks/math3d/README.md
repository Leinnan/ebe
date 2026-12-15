# Math runtime benchmarks

These measure operations that mesh and scene code repeats. Each workload keeps its result and
prints a checksum so that a release build cannot remove the work being timed. The inputs stay
finite; a workload that overflows to NaN hides useful differences between implementations.

Run a release build with each compiler backend:

```bash
ebe run --release
ebe run --release --backend llvm
```

On LLVM, compare the portable and native processor builds:

```bash
ebe run --release --backend llvm --cpu generic
ebe run --release --backend llvm --cpu native
```

Report nanoseconds per operation and the backend and processor with every result. Changes to one
workload do not establish a gain in another, and timings from different machines are not
comparable.
