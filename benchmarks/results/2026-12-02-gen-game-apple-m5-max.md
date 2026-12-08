# Compile times: Ebe next to Rust, 2026-12-02

Wall-clock time of each command from start to exit, as the median of up to 3 runs. How the numbers are made and what they do not show is in [the benchmark README](../README.md).

- Machine: Apple M5 Max, 18 cores, Darwin 25.5.0 arm64
- Ebe: ebe 0.1.0 (e2149396e13a 2026-12-02) at commit `e214939` with uncommitted changes, LLVM backend included
- Rust: rustc 1.100.0 (0ef1bc386 2026-11-09), cargo 1.100.0 (3acc79c0c 2026-11-05)

## Variants

- `ebe-check`: `ebe check`
- `cargo-check`: `cargo check`
- `ebe-cranelift`: `ebe build`, the default: Cranelift
- `ebe-llvm-dev`: `ebe build --backend llvm`: LLVM without optimisation
- `cargo-dev-nodebug`: `cargo build` without debug info, which Ebe does not emit either
- `cargo-dev`: `cargo build` with its stock profile
- `ebe-llvm-release`: `ebe build --release --backend llvm`: LLVM O3
- `cargo-release`: `cargo build --release`

## Projects

| Project | Ebe lines | Ebe files | Rust lines | Rust files |
| --- | ---: | ---: | ---: | ---: |
| `gen-game` | 168,189 | 241 | 169,150 | 261 |

Lines are counted without blank lines. Projects named `gen-…` are generated.

## Cold

Nothing is cached: no `.ebe/` directory and no running daemon for Ebe, no `target/` directory for cargo.

| Project | `ebe-check` | `cargo-check` | `ebe-cranelift` | `ebe-llvm-dev` | `cargo-dev-nodebug` | `cargo-dev` | `ebe-llvm-release` | `cargo-release` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `gen-game` | 224 ms | 5.12 s | 795 ms | 1.84 s | 7.94 s | 9.53 s | 9.49 s | 13.27 s |

Cargo's time divided by Ebe's: above 1× Ebe is faster, below 1× cargo is.

| Project | check | Cranelift : dev-nodebug | Cranelift : dev | LLVM dev : dev-nodebug | LLVM release : release |
| --- | ---: | ---: | ---: | ---: | ---: |
| `gen-game` | 22.8× | 9.98× | 12.0× | 4.32× | 1.40× |
| **geometric mean** | **22.8×** | **9.98×** | **12.0×** | **4.32×** | **1.40×** |

## Nothing changed

The project is fully built and the command runs again.

| Project | `ebe-cranelift` | `ebe-llvm-dev` | `cargo-dev-nodebug` | `cargo-dev` | `ebe-llvm-release` | `cargo-release` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `gen-game` | 15.8 ms | 16.7 ms | 102 ms | 96.3 ms | 17.7 ms | 94.8 ms |

Cargo's time divided by Ebe's: above 1× Ebe is faster, below 1× cargo is.

| Project | Cranelift : dev-nodebug | Cranelift : dev | LLVM dev : dev-nodebug | LLVM release : release |
| --- | ---: | ---: | ---: | ---: |
| `gen-game` | 6.47× | 6.10× | 6.12× | 5.37× |
| **geometric mean** | **6.47×** | **6.10×** | **6.12×** | **5.37×** |

## Nothing changed, daemon restarted

Ebe only. The project is fully built, the daemon is stopped and its cache on disk is kept: the first build after opening a project again.

| Project | `ebe-cranelift` | `ebe-llvm-dev` | `ebe-llvm-release` |
| --- | ---: | ---: | ---: |
| `gen-game` | 33.6 ms | 42.1 ms | 33.7 ms |

## One function body edited

The project is fully built, then a number inside one function changes.

| Project | `ebe-check` | `cargo-check` | `ebe-cranelift` | `ebe-llvm-dev` | `cargo-dev-nodebug` | `cargo-dev` | `ebe-llvm-release` | `cargo-release` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `gen-game` | 18.7 ms | 1.57 s | 91.2 ms | 109 ms | 2.29 s | 2.15 s | 273 ms | 13.35 s |

Cargo's time divided by Ebe's: above 1× Ebe is faster, below 1× cargo is.

| Project | check | Cranelift : dev-nodebug | Cranelift : dev | LLVM dev : dev-nodebug | LLVM release : release |
| --- | ---: | ---: | ---: | ---: | ---: |
| `gen-game` | 84.0× | 25.1× | 23.6× | 21.0× | 48.9× |
| **geometric mean** | **84.0×** | **25.1×** | **23.6×** | **21.0×** | **48.9×** |

## A public function added

The project is fully built, then an unused public function is added to a package that others import.

| Project | `ebe-cranelift` | `ebe-llvm-dev` | `cargo-dev-nodebug` | `cargo-dev` | `ebe-llvm-release` | `cargo-release` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `gen-game` | 158 ms | 187 ms | 2.49 s | 2.32 s | 349 ms | 13.22 s |

Median Ebe compiler work per measured build. Objects include generated shards.

| Project | Variant | Files checked | Objects regenerated |
| --- | ---: | ---: | ---: |
| `gen-game` | `ebe-cranelift` | 1 | 1 |
| `gen-game` | `ebe-llvm-dev` | 1 | 1 |
| `gen-game` | `ebe-llvm-release` | 1 | 1 |

Cargo's time divided by Ebe's: above 1× Ebe is faster, below 1× cargo is.

| Project | Cranelift : dev-nodebug | Cranelift : dev | LLVM dev : dev-nodebug | LLVM release : release |
| --- | ---: | ---: | ---: | ---: |
| `gen-game` | 15.8× | 14.7× | 13.3× | 37.9× |
| **geometric mean** | **15.8×** | **14.7×** | **13.3×** | **37.9×** |

## A called public function changed

In the gen-wide projects, the length of the array returned by a function called across packages changes on each run. Call sites and program output stay the same.

| Project | `ebe-cranelift` | `ebe-llvm-dev` | `cargo-dev-nodebug` | `cargo-dev` | `ebe-llvm-release` | `cargo-release` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `gen-game` | 189 ms | 256 ms | 2.57 s | 2.37 s | 762 ms | 13.28 s |

Median Ebe compiler work per measured build. Objects include generated shards.

| Project | Variant | Files checked | Objects regenerated |
| --- | ---: | ---: | ---: |
| `gen-game` | `ebe-cranelift` | 20 | 20 |
| `gen-game` | `ebe-llvm-dev` | 20 | 20 |
| `gen-game` | `ebe-llvm-release` | 20 | 20 |

Cargo's time divided by Ebe's: above 1× Ebe is faster, below 1× cargo is.

| Project | Cranelift : dev-nodebug | Cranelift : dev | LLVM dev : dev-nodebug | LLVM release : release |
| --- | ---: | ---: | ---: | ---: |
| `gen-game` | 13.6× | 12.5× | 10.0× | 17.4× |
| **geometric mean** | **13.6×** | **12.5×** | **10.0×** | **17.4×** |

## Cold throughput

Source lines of the project per second of a cold run. Small projects are dominated by fixed costs, so read this for the large ones.

| Project | `ebe-check` | `cargo-check` | `ebe-cranelift` | `ebe-llvm-dev` | `cargo-dev-nodebug` | `cargo-dev` | `ebe-llvm-release` | `cargo-release` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `gen-game` | 749,483 | 33,009 | 211,487 | 91,455 | 21,306 | 17,744 | 17,717 | 12,746 |

## Size of the program

| Project | `ebe-cranelift` | `ebe-llvm-dev` | `cargo-dev-nodebug` | `cargo-dev` | `ebe-llvm-release` | `cargo-release` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `gen-game` | 18,803 KiB | 24,578 KiB | 16,126 KiB | 20,710 KiB | 18,470 KiB | 4,635 KiB |

