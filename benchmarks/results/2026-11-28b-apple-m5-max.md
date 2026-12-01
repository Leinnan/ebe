# Compile times: Ebe next to Rust, 2026-11-28

Wall-clock time of each command from start to exit, as the median of up to 7 runs. How the numbers are made and what they do not show is in [the benchmark README](../README.md).

- Machine: Apple M5 Max, 18 cores, Darwin 25.5.0 arm64
- Ebe: ebe 0.1.0 at commit `4c05e48` with uncommitted changes, LLVM backend included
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
| `hello` | 5 | 1 | 6 | 1 |
| `wordfreq` | 181 | 1 | 184 | 1 |
| `workspace` | 553 | 8 | 572 | 14 |
| `interp` | 1,685 | 12 | 1,723 | 23 |
| `gen-deps` | 5,269 | 19 | 5,296 | 28 |
| `gen-wide-s` | 5,873 | 21 | 5,934 | 31 |
| `gen-generic` | 9,665 | 11 | 9,896 | 21 |
| `gen-wide-m` | 58,388 | 201 | 58,989 | 251 |
| `gen-wide-l` | 233,588 | 801 | 235,989 | 1,001 |

Lines are counted without blank lines. Projects named `gen-…` are generated.

## Cold

Nothing is cached: no `.ebe/` directory and no running daemon for Ebe, no `target/` directory for cargo.

| Project | `ebe-check` | `cargo-check` | `ebe-cranelift` | `ebe-llvm-dev` | `cargo-dev-nodebug` | `cargo-dev` | `ebe-llvm-release` | `cargo-release` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `hello` | 77.9 ms | 124 ms | 134 ms | 135 ms | 192 ms | 181 ms | 143 ms | 192 ms |
| `wordfreq` | 79.8 ms | 139 ms | 136 ms | 146 ms | 285 ms | 290 ms | 193 ms | 342 ms |
| `workspace` | 73.4 ms | 212 ms | 139 ms | 151 ms | 311 ms | 305 ms | 210 ms | 455 ms |
| `interp` | 79.7 ms | 191 ms | 147 ms | 162 ms | 357 ms | 368 ms | 268 ms | 527 ms |
| `gen-deps` | 80.6 ms | 270 ms | 145 ms | 159 ms | 353 ms | 340 ms | 194 ms | 411 ms |
| `gen-wide-s` | 81.1 ms | 242 ms | 146 ms | 162 ms | 366 ms | 358 ms | 216 ms | 617 ms |
| `gen-generic` | 82.2 ms | 828 ms | 237 ms | 332 ms | 2.40 s | 3.83 s | 1.21 s | 11.53 s |
| `gen-wide-m` | 103 ms | 1.26 s | 236 ms | 318 ms | 1.81 s | 1.84 s | 954 ms | 2.03 s |
| `gen-wide-l` | 244 ms | 5.06 s | 694 ms | 1.17 s | 6.58 s | 6.82 s | 3.73 s | 9.00 s |

Cargo's time divided by Ebe's: above 1× Ebe is faster, below 1× cargo is.

| Project | check | Cranelift : dev-nodebug | Cranelift : dev | LLVM dev : dev-nodebug | LLVM release : release |
| --- | ---: | ---: | ---: | ---: | ---: |
| `hello` | 1.59× | 1.44× | 1.35× | 1.42× | 1.34× |
| `wordfreq` | 1.75× | 2.09× | 2.13× | 1.95× | 1.77× |
| `workspace` | 2.89× | 2.23× | 2.19× | 2.07× | 2.17× |
| `interp` | 2.39× | 2.42× | 2.50× | 2.20× | 1.97× |
| `gen-deps` | 3.35× | 2.44× | 2.34× | 2.22× | 2.12× |
| `gen-wide-s` | 2.98× | 2.50× | 2.45× | 2.26× | 2.86× |
| `gen-generic` | 10.1× | 10.1× | 16.1× | 7.21× | 9.52× |
| `gen-wide-m` | 12.3× | 7.67× | 7.82× | 5.69× | 2.13× |
| `gen-wide-l` | 20.8× | 9.48× | 9.83× | 5.61× | 2.41× |
| **geometric mean** | **4.29×** | **3.47×** | **3.64×** | **2.90×** | **2.43×** |

## Nothing changed

The project is fully built and the command runs again.

| Project | `ebe-cranelift` | `ebe-llvm-dev` | `cargo-dev-nodebug` | `cargo-dev` | `ebe-llvm-release` | `cargo-release` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `hello` | 10.7 ms | 9.97 ms | 93.3 ms | 94.1 ms | 10.4 ms | 94.5 ms |
| `wordfreq` | 10.1 ms | 10.0 ms | 94.1 ms | 93.9 ms | 9.95 ms | 93.3 ms |
| `workspace` | 10.3 ms | 10.2 ms | 94.9 ms | 94.4 ms | 10.7 ms | 94.4 ms |
| `interp` | 10.5 ms | 11.4 ms | 94.2 ms | 94.4 ms | 11.2 ms | 93.5 ms |
| `gen-deps` | 10.5 ms | 10.2 ms | 100 ms | 96.9 ms | 10.4 ms | 97.0 ms |
| `gen-wide-s` | 10.4 ms | 10.4 ms | 94.3 ms | 95.4 ms | 10.3 ms | 97.4 ms |
| `gen-generic` | 10.3 ms | 10.4 ms | 94.5 ms | 93.9 ms | 10.3 ms | 93.8 ms |
| `gen-wide-m` | 13.3 ms | 13.3 ms | 98.7 ms | 98.0 ms | 13.1 ms | 97.0 ms |
| `gen-wide-l` | 27.1 ms | 26.0 ms | 107 ms | 108 ms | 26.4 ms | 107 ms |

Cargo's time divided by Ebe's: above 1× Ebe is faster, below 1× cargo is.

| Project | Cranelift : dev-nodebug | Cranelift : dev | LLVM dev : dev-nodebug | LLVM release : release |
| --- | ---: | ---: | ---: | ---: |
| `hello` | 8.74× | 8.81× | 9.35× | 9.13× |
| `wordfreq` | 9.35× | 9.33× | 9.39× | 9.38× |
| `workspace` | 9.20× | 9.14× | 9.28× | 8.86× |
| `interp` | 8.97× | 8.99× | 8.27× | 8.31× |
| `gen-deps` | 9.59× | 9.27× | 9.84× | 9.36× |
| `gen-wide-s` | 9.04× | 9.15× | 9.03× | 9.42× |
| `gen-generic` | 9.21× | 9.15× | 9.06× | 9.07× |
| `gen-wide-m` | 7.43× | 7.38× | 7.41× | 7.41× |
| `gen-wide-l` | 3.95× | 4.00× | 4.12× | 4.08× |
| **geometric mean** | **8.15×** | **8.13×** | **8.19×** | **8.11×** |

## Nothing changed, daemon restarted

Ebe only. The project is fully built, the daemon is stopped and its cache on disk is kept: the first build after opening a project again.

| Project | `ebe-cranelift` | `ebe-llvm-dev` | `ebe-llvm-release` |
| --- | ---: | ---: | ---: |
| `hello` | 37.9 ms | 37.7 ms | 37.5 ms |
| `wordfreq` | 38.0 ms | 37.5 ms | 37.7 ms |
| `workspace` | 38.2 ms | 38.2 ms | 38.5 ms |
| `interp` | 39.0 ms | 38.6 ms | 39.1 ms |
| `gen-deps` | 39.5 ms | 39.5 ms | 39.5 ms |
| `gen-wide-s` | 39.9 ms | 39.9 ms | 40.0 ms |
| `gen-generic` | 40.6 ms | 40.6 ms | 40.4 ms |
| `gen-wide-m` | 58.5 ms | 58.8 ms | 58.8 ms |
| `gen-wide-l` | 126 ms | 124 ms | 125 ms |

## One function body edited

The project is fully built, then a number inside one function changes.

| Project | `ebe-check` | `cargo-check` | `ebe-cranelift` | `ebe-llvm-dev` | `cargo-dev-nodebug` | `cargo-dev` | `ebe-llvm-release` | `cargo-release` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `hello` | 9.84 ms | 120 ms | 47.3 ms | 47.7 ms | 189 ms | 176 ms | 49.0 ms | 190 ms |
| `wordfreq` | 11.4 ms | 129 ms | 51.7 ms | 56.1 ms | 271 ms | 251 ms | 78.6 ms | 339 ms |
| `workspace` | 11.1 ms | 161 ms | 50.2 ms | 52.0 ms | 252 ms | 239 ms | 62.0 ms | 370 ms |
| `interp` | 13.1 ms | 136 ms | 56.9 ms | 61.6 ms | 280 ms | 261 ms | 99.1 ms | 522 ms |
| `gen-deps` | 12.0 ms | 197 ms | 54.0 ms | 58.5 ms | 263 ms | 249 ms | 82.1 ms | 354 ms |
| `gen-wide-s` | 12.3 ms | 152 ms | 55.1 ms | 59.1 ms | 248 ms | 234 ms | 83.5 ms | 613 ms |
| `gen-generic` | 18.5 ms | 271 ms | 123 ms | 139 ms | 659 ms | 602 ms | 255 ms | 11.61 s |
| `gen-wide-m` | 14.5 ms | 431 ms | 78.0 ms | 82.8 ms | 758 ms | 719 ms | 107 ms | 2.16 s |
| `gen-wide-l` | 27.2 ms | 1.51 s | 150 ms | 158 ms | 2.21 s | 2.15 s | 173 ms | 9.03 s |

Cargo's time divided by Ebe's: above 1× Ebe is faster, below 1× cargo is.

| Project | check | Cranelift : dev-nodebug | Cranelift : dev | LLVM dev : dev-nodebug | LLVM release : release |
| --- | ---: | ---: | ---: | ---: | ---: |
| `hello` | 12.2× | 4.00× | 3.73× | 3.96× | 3.88× |
| `wordfreq` | 11.3× | 5.24× | 4.87× | 4.83× | 4.31× |
| `workspace` | 14.6× | 5.03× | 4.76× | 4.86× | 5.97× |
| `interp` | 10.4× | 4.91× | 4.59× | 4.54× | 5.26× |
| `gen-deps` | 16.5× | 4.86× | 4.62× | 4.49× | 4.32× |
| `gen-wide-s` | 12.3× | 4.50× | 4.24× | 4.19× | 7.34× |
| `gen-generic` | 14.6× | 5.36× | 4.90× | 4.76× | 45.5× |
| `gen-wide-m` | 29.7× | 9.73× | 9.23× | 9.16× | 20.1× |
| `gen-wide-l` | 55.4× | 14.7× | 14.3× | 14.0× | 52.1× |
| **geometric mean** | **16.7×** | **5.90×** | **5.55×** | **5.53×** | **9.74×** |

## A public function added

The project is fully built, then a public function is added to a package that others import.

| Project | `ebe-cranelift` | `ebe-llvm-dev` | `cargo-dev-nodebug` | `cargo-dev` | `ebe-llvm-release` | `cargo-release` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `hello` | 47.8 ms | 49.6 ms | 189 ms | 174 ms | 55.3 ms | 189 ms |
| `wordfreq` | 53.6 ms | 61.7 ms | 262 ms | 244 ms | 106 ms | 336 ms |
| `workspace` | 55.4 ms | 64.9 ms | 279 ms | 266 ms | 121 ms | 451 ms |
| `interp` | 65.0 ms | 75.1 ms | 278 ms | 258 ms | 178 ms | 523 ms |
| `gen-deps` | 62.5 ms | 71.4 ms | 303 ms | 289 ms | 104 ms | 406 ms |
| `gen-wide-s` | 63.7 ms | 74.2 ms | 249 ms | 235 ms | 123 ms | 612 ms |
| `gen-generic` | 149 ms | 220 ms | 651 ms | 607 ms | 915 ms | 11.54 s |
| `gen-wide-m` | 155 ms | 253 ms | 789 ms | 760 ms | 940 ms | 2.31 s |
| `gen-wide-l` | 589 ms | 1.14 s | 2.37 s | 2.32 s | 3.73 s | 8.95 s |

Cargo's time divided by Ebe's: above 1× Ebe is faster, below 1× cargo is.

| Project | Cranelift : dev-nodebug | Cranelift : dev | LLVM dev : dev-nodebug | LLVM release : release |
| --- | ---: | ---: | ---: | ---: |
| `hello` | 3.95× | 3.65× | 3.81× | 3.42× |
| `wordfreq` | 4.88× | 4.56× | 4.24× | 3.18× |
| `workspace` | 5.04× | 4.80× | 4.31× | 3.74× |
| `interp` | 4.28× | 3.98× | 3.70× | 2.94× |
| `gen-deps` | 4.84× | 4.62× | 4.24× | 3.91× |
| `gen-wide-s` | 3.91× | 3.69× | 3.35× | 4.98× |
| `gen-generic` | 4.37× | 4.07× | 2.96× | 12.6× |
| `gen-wide-m` | 5.08× | 4.89× | 3.12× | 2.46× |
| `gen-wide-l` | 4.03× | 3.94× | 2.07× | 2.40× |
| **geometric mean** | **4.46×** | **4.22×** | **3.45×** | **3.82×** |

## Cold throughput

Source lines of the project per second of a cold run. Small projects are dominated by fixed costs, so read this for the large ones.

| Project | `ebe-check` | `cargo-check` | `ebe-cranelift` | `ebe-llvm-dev` | `cargo-dev-nodebug` | `cargo-dev` | `ebe-llvm-release` | `cargo-release` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `hello` | 64 | 48 | 37 | 37 | 31 | 33 | 35 | 31 |
| `wordfreq` | 2,269 | 1,321 | 1,328 | 1,238 | 645 | 634 | 939 | 538 |
| `workspace` | 7,531 | 2,693 | 3,967 | 3,673 | 1,837 | 1,876 | 2,638 | 1,256 |
| `interp` | 21,133 | 9,024 | 11,440 | 10,392 | 4,829 | 4,680 | 6,296 | 3,270 |
| `gen-deps` | 65,384 | 19,616 | 36,312 | 33,123 | 14,983 | 15,581 | 27,153 | 12,884 |
| `gen-wide-s` | 72,379 | 24,526 | 40,209 | 36,313 | 16,219 | 16,574 | 27,170 | 9,611 |
| `gen-generic` | 117,643 | 11,958 | 40,715 | 29,087 | 4,130 | 2,586 | 7,986 | 858 |
| `gen-wide-m` | 568,985 | 46,669 | 247,770 | 183,757 | 32,651 | 32,004 | 61,230 | 29,067 |
| `gen-wide-l` | 958,644 | 46,597 | 336,596 | 198,973 | 35,855 | 34,603 | 62,605 | 26,218 |

## Size of the program

| Project | `ebe-cranelift` | `ebe-llvm-dev` | `cargo-dev-nodebug` | `cargo-dev` | `ebe-llvm-release` | `cargo-release` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `hello` | 36 KiB | 35 KiB | 427 KiB | 465 KiB | 35 KiB | 426 KiB |
| `wordfreq` | 78 KiB | 93 KiB | 571 KiB | 680 KiB | 60 KiB | 465 KiB |
| `workspace` | 99 KiB | 112 KiB | 559 KiB | 670 KiB | 80 KiB | 465 KiB |
| `interp` | 211 KiB | 203 KiB | 670 KiB | 812 KiB | 138 KiB | 521 KiB |
| `gen-deps` | 362 KiB | 373 KiB | 673 KiB | 761 KiB | 179 KiB | 519 KiB |
| `gen-wide-s` | 400 KiB | 408 KiB | 686 KiB | 778 KiB | 198 KiB | 514 KiB |
| `gen-generic` | 4,312 KiB | 4,619 KiB | 12,285 KiB | 15,500 KiB | 2,533 KiB | 3,502 KiB |
| `gen-wide-m` | 3,738 KiB | 3,697 KiB | 2,939 KiB | 3,557 KiB | 1,595 KiB | 1,261 KiB |
| `gen-wide-l` | 14,923 KiB | 14,725 KiB | 10,428 KiB | 12,585 KiB | 6,284 KiB | 3,732 KiB |
