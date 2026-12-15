# Compile times: Ebe next to Rust, 2026-12-15

Wall-clock time of each command from start to exit, as the median of up to 7 runs. How the numbers are made and what they do not show is in [the benchmark README](../README.md).

- Machine: Apple M5 Max, 18 cores, Darwin 25.6.0 arm64
- Ebe: ebe 0.1.0 (78c96bd650ca 2026-12-15) at commit `ccc4a3d1`, LLVM backend not built in, so its columns are missing
- Rust: rustc 1.100.1 (20ddd0171 2026-11-25), cargo 1.100.1 (3acc79c0c 2026-11-05)

## Variants

- `ebe-check`: `ebe check`
- `cargo-check`: `cargo check`
- `ebe-cranelift`: `ebe build`, the default: Cranelift, with debug info
- `ebe-cranelift-nodebug`: `ebe build` with `EBE_DEBUG_INFO=0`: Cranelift without debug info
- `cargo-dev-nodebug`: `cargo build` with `CARGO_PROFILE_DEV_DEBUG=0`: no debug info
- `cargo-dev`: `cargo build` with its stock profile
- `cargo-release`: `cargo build --release`

## Projects

| Project | Ebe lines | Ebe files | Rust lines | Rust files |
| --- | ---: | ---: | ---: | ---: |
| `hello` | 5 | 1 | 6 | 1 |
| `wordfreq` | 180 | 1 | 184 | 1 |
| `workspace` | 553 | 8 | 572 | 14 |
| `interp` | 1,687 | 12 | 1,723 | 23 |
| `gen-deps` | 5,269 | 19 | 5,296 | 28 |
| `gen-wide-s` | 5,874 | 21 | 5,935 | 31 |
| `gen-generic` | 9,665 | 11 | 9,896 | 21 |
| `gen-wide-m` | 58,389 | 201 | 58,990 | 251 |
| `gen-game` | 168,189 | 241 | 169,150 | 261 |
| `gen-wide-l` | 233,589 | 801 | 235,990 | 1,001 |

Lines are counted without blank lines. Projects named `gen-…` are generated.

## Cold

Nothing is cached: no `.ebe/` directory and no running daemon for Ebe, no `target/` directory for cargo.

| Project | `ebe-check` | `cargo-check` | `ebe-cranelift` | `ebe-cranelift-nodebug` | `cargo-dev-nodebug` | `cargo-dev` | `cargo-release` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `hello` | 148 ms | 132 ms | 211 ms | 210 ms | 242 ms | 193 ms | 218 ms |
| `wordfreq` | 210 ms | 158 ms | 245 ms | 256 ms | 298 ms | 300 ms | 345 ms |
| `workspace` | 152 ms | 222 ms | 247 ms | 246 ms | 320 ms | 313 ms | 482 ms |
| `interp` | 188 ms | 195 ms | 252 ms | 252 ms | 361 ms | 377 ms | 535 ms |
| `gen-deps` | 189 ms | 280 ms | 253 ms | 255 ms | 362 ms | 349 ms | 421 ms |
| `gen-wide-s` | 190 ms | 272 ms | 255 ms | 255 ms | 380 ms | 384 ms | 636 ms |
| `gen-generic` | 220 ms | 847 ms | 335 ms | 330 ms | 2.44 s | 3.82 s | 11.66 s |
| `gen-wide-m` | 227 ms | 1.27 s | 320 ms | 320 ms | 1.87 s | 1.92 s | 2.20 s |
| `gen-game` | 443 ms | 5.17 s | 1.01 s | 773 ms | 8.12 s | 9.29 s | 13.54 s |
| `gen-wide-l` | 379 ms | 4.89 s | 629 ms | 615 ms | 6.63 s | 6.84 s | 9.03 s |

Cargo's time divided by Ebe's: above 1× Ebe is faster, below 1× cargo is.

| Project | check | Cranelift nodebug : dev-nodebug | Cranelift : dev |
| --- | ---: | ---: | ---: |
| `hello` | 0.89× | 1.15× | 0.92× |
| `wordfreq` | 0.75× | 1.16× | 1.23× |
| `workspace` | 1.46× | 1.30× | 1.27× |
| `interp` | 1.04× | 1.43× | 1.49× |
| `gen-deps` | 1.49× | 1.42× | 1.38× |
| `gen-wide-s` | 1.43× | 1.49× | 1.51× |
| `gen-generic` | 3.85× | 7.37× | 11.4× |
| `gen-wide-m` | 5.58× | 5.84× | 5.99× |
| `gen-game` | 11.7× | 10.5× | 9.16× |
| `gen-wide-l` | 12.9× | 10.8× | 10.9× |
| **geometric mean** | **2.43×** | **2.76×** | **2.81×** |

## Nothing changed

The project is fully built and the command runs again.

| Project | `ebe-cranelift` | `ebe-cranelift-nodebug` | `cargo-dev-nodebug` | `cargo-dev` | `cargo-release` |
| --- | ---: | ---: | ---: | ---: | ---: |
| `hello` | 5.58 ms | 5.32 ms | 98.3 ms | 95.6 ms | 98.4 ms |
| `wordfreq` | 6.03 ms | 6.61 ms | 104 ms | 101 ms | 96.3 ms |
| `workspace` | 7.48 ms | 5.13 ms | 96.0 ms | 96.9 ms | 104 ms |
| `interp` | 5.47 ms | 7.38 ms | 97.9 ms | 95.4 ms | 96.7 ms |
| `gen-deps` | 6.81 ms | 6.34 ms | 100 ms | 100 ms | 104 ms |
| `gen-wide-s` | 6.20 ms | 8.04 ms | 98.0 ms | 103 ms | 97.4 ms |
| `gen-generic` | 7.58 ms | 6.98 ms | 94.8 ms | 97.0 ms | 102 ms |
| `gen-wide-m` | 6.04 ms | 7.06 ms | 95.3 ms | 110 ms | 110 ms |
| `gen-game` | 6.59 ms | 8.38 ms | 106 ms | 96.8 ms | 98.2 ms |
| `gen-wide-l` | 8.71 ms | 8.40 ms | 108 ms | 107 ms | 107 ms |

Cargo's time divided by Ebe's: above 1× Ebe is faster, below 1× cargo is.

| Project | Cranelift nodebug : dev-nodebug | Cranelift : dev |
| --- | ---: | ---: |
| `hello` | 18.5× | 17.1× |
| `wordfreq` | 15.7× | 16.7× |
| `workspace` | 18.7× | 13.0× |
| `interp` | 13.3× | 17.4× |
| `gen-deps` | 15.8× | 14.7× |
| `gen-wide-s` | 12.2× | 16.6× |
| `gen-generic` | 13.6× | 12.8× |
| `gen-wide-m` | 13.5× | 18.2× |
| `gen-game` | 12.7× | 14.7× |
| `gen-wide-l` | 12.8× | 12.3× |
| **geometric mean** | **14.5×** | **15.2×** |

## Nothing changed, daemon restarted

Ebe only. The project is fully built, the daemon is stopped and its cache on disk is kept: the first build after opening a project again.

| Project | `ebe-cranelift` | `ebe-cranelift-nodebug` |
| --- | ---: | ---: |
| `hello` | 21.9 ms | 22.5 ms |
| `wordfreq` | 22.5 ms | 22.6 ms |
| `workspace` | 22.1 ms | 22.3 ms |
| `interp` | 22.4 ms | 22.3 ms |
| `gen-deps` | 23.3 ms | 22.9 ms |
| `gen-wide-s` | 22.0 ms | 22.5 ms |
| `gen-generic` | 22.1 ms | 22.2 ms |
| `gen-wide-m` | 23.1 ms | 23.1 ms |
| `gen-game` | 23.6 ms | 23.3 ms |
| `gen-wide-l` | 29.0 ms | 29.1 ms |

## One function body edited

The project is fully built, then a number inside one function changes.

| Project | `ebe-check` | `cargo-check` | `ebe-cranelift` | `ebe-cranelift-nodebug` | `cargo-dev-nodebug` | `cargo-dev` | `cargo-release` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `hello` | 5.54 ms | 126 ms | 33.8 ms | 60.4 ms | 201 ms | 187 ms | 255 ms |
| `wordfreq` | 9.10 ms | 145 ms | 40.1 ms | 38.6 ms | 285 ms | 265 ms | 343 ms |
| `workspace` | 6.11 ms | 184 ms | 36.3 ms | 36.0 ms | 260 ms | 246 ms | 380 ms |
| `interp` | 8.08 ms | 138 ms | 42.9 ms | 42.5 ms | 286 ms | 265 ms | 531 ms |
| `gen-deps` | 8.08 ms | 196 ms | 41.5 ms | 40.7 ms | 273 ms | 259 ms | 373 ms |
| `gen-wide-s` | 8.13 ms | 169 ms | 40.9 ms | 40.5 ms | 257 ms | 251 ms | 628 ms |
| `gen-generic` | 12.8 ms | 273 ms | 64.3 ms | 62.9 ms | 666 ms | 604 ms | 13.68 s |
| `gen-wide-m` | 9.72 ms | 427 ms | 51.2 ms | 50.4 ms | 763 ms | 803 ms | 2.05 s |
| `gen-game` | 14.0 ms | 1.54 s | 89.0 ms | 84.8 ms | 2.33 s | 2.14 s | 13.44 s |
| `gen-wide-l` | 16.5 ms | 1.51 s | 87.1 ms | 83.5 ms | 2.25 s | 2.18 s | 9.03 s |

Cargo's time divided by Ebe's: above 1× Ebe is faster, below 1× cargo is.

| Project | check | Cranelift nodebug : dev-nodebug | Cranelift : dev |
| --- | ---: | ---: | ---: |
| `hello` | 22.8× | 3.33× | 5.53× |
| `wordfreq` | 16.0× | 7.37× | 6.60× |
| `workspace` | 30.2× | 7.23× | 6.77× |
| `interp` | 17.1× | 6.72× | 6.17× |
| `gen-deps` | 24.3× | 6.70× | 6.25× |
| `gen-wide-s` | 20.7× | 6.36× | 6.13× |
| `gen-generic` | 21.4× | 10.6× | 9.38× |
| `gen-wide-m` | 44.0× | 15.1× | 15.7× |
| `gen-game` | 110× | 27.5× | 24.0× |
| `gen-wide-l` | 91.8× | 26.9× | 25.0× |
| **geometric mean** | **31.3×** | **9.51×** | **9.36×** |

## A public function added

The project is fully built, then an unused public function is added to a package that others import.

| Project | `ebe-cranelift` | `ebe-cranelift-nodebug` | `cargo-dev-nodebug` | `cargo-dev` | `cargo-release` |
| --- | ---: | ---: | ---: | ---: | ---: |
| `hello` | 35.5 ms | 49.9 ms | 198 ms | 181 ms | 283 ms |
| `wordfreq` | 55.9 ms | 39.0 ms | 269 ms | 254 ms | 343 ms |
| `workspace` | 7.51 ms | 7.64 ms | 286 ms | 273 ms | 454 ms |
| `interp` | 36.6 ms | 36.7 ms | 286 ms | 265 ms | 532 ms |
| `gen-deps` | 11.0 ms | 10.1 ms | 313 ms | 297 ms | 418 ms |
| `gen-wide-s` | 41.6 ms | 42.7 ms | 262 ms | 242 ms | 633 ms |
| `gen-generic` | 83.7 ms | 81.8 ms | 653 ms | 604 ms | 12.23 s |
| `gen-wide-m` | 57.6 ms | 57.1 ms | 805 ms | 840 ms | 2.29 s |
| `gen-game` | 162 ms | 155 ms | 2.48 s | 2.31 s | 13.62 s |
| `gen-wide-l` | 105 ms | 105 ms | 2.42 s | 2.34 s | 9.01 s |

Median Ebe compiler work per measured build. Objects include generated shards.

| Project | Variant | Files checked | Objects regenerated |
| --- | ---: | ---: | ---: |
| `hello` | `ebe-cranelift` | 1 | 1 |
| `hello` | `ebe-cranelift-nodebug` | 1 | 1 |
| `wordfreq` | `ebe-cranelift` | 1 | 1 |
| `wordfreq` | `ebe-cranelift-nodebug` | 1 | 1 |
| `workspace` | `ebe-cranelift` | 1 | 0 |
| `workspace` | `ebe-cranelift-nodebug` | 1 | 0 |
| `interp` | `ebe-cranelift` | 1 | 1 |
| `interp` | `ebe-cranelift-nodebug` | 1 | 1 |
| `gen-deps` | `ebe-cranelift` | 1 | 0 |
| `gen-deps` | `ebe-cranelift-nodebug` | 1 | 0 |
| `gen-wide-s` | `ebe-cranelift` | 1 | 1 |
| `gen-wide-s` | `ebe-cranelift-nodebug` | 1 | 1 |
| `gen-generic` | `ebe-cranelift` | 1 | 1 |
| `gen-generic` | `ebe-cranelift-nodebug` | 1 | 1 |
| `gen-wide-m` | `ebe-cranelift` | 1 | 1 |
| `gen-wide-m` | `ebe-cranelift-nodebug` | 1 | 1 |
| `gen-game` | `ebe-cranelift` | 1 | 1 |
| `gen-game` | `ebe-cranelift-nodebug` | 1 | 1 |
| `gen-wide-l` | `ebe-cranelift` | 1 | 1 |
| `gen-wide-l` | `ebe-cranelift-nodebug` | 1 | 1 |

Cargo's time divided by Ebe's: above 1× Ebe is faster, below 1× cargo is.

| Project | Cranelift nodebug : dev-nodebug | Cranelift : dev |
| --- | ---: | ---: |
| `hello` | 3.97× | 5.09× |
| `wordfreq` | 6.90× | 4.54× |
| `workspace` | 37.4× | 36.4× |
| `interp` | 7.79× | 7.25× |
| `gen-deps` | 31.1× | 26.9× |
| `gen-wide-s` | 6.15× | 5.82× |
| `gen-generic` | 7.99× | 7.21× |
| `gen-wide-m` | 14.1× | 14.6× |
| `gen-game` | 16.0× | 14.3× |
| `gen-wide-l` | 23.1× | 22.2× |
| **geometric mean** | **12.0×** | **11.2×** |

## A called public function changed

In the gen-wide projects, the length of the array returned by a function called across packages changes on each run. Call sites and program output stay the same.

| Project | `ebe-cranelift` | `ebe-cranelift-nodebug` | `cargo-dev-nodebug` | `cargo-dev` | `cargo-release` |
| --- | ---: | ---: | ---: | ---: | ---: |
| `hello` | – | – | – | – | – |
| `wordfreq` | – | – | – | – | – |
| `workspace` | – | – | – | – | – |
| `interp` | – | – | – | – | – |
| `gen-deps` | – | – | – | – | – |
| `gen-wide-s` | 44.3 ms | 45.1 ms | 270 ms | 256 ms | 628 ms |
| `gen-generic` | – | – | – | – | – |
| `gen-wide-m` | 79.8 ms | 81.6 ms | 864 ms | 897 ms | 2.19 s |
| `gen-game` | 193 ms | 188 ms | 2.43 s | 2.34 s | 13.56 s |
| `gen-wide-l` | 231 ms | 193 ms | 2.86 s | 3.03 s | 9.02 s |

Median Ebe compiler work per measured build. Objects include generated shards.

| Project | Variant | Files checked | Objects regenerated |
| --- | ---: | ---: | ---: |
| `gen-wide-s` | `ebe-cranelift` | 10 | 10 |
| `gen-wide-s` | `ebe-cranelift-nodebug` | 10 | 10 |
| `gen-wide-m` | `ebe-cranelift` | 50 | 50 |
| `gen-wide-m` | `ebe-cranelift-nodebug` | 50 | 50 |
| `gen-game` | `ebe-cranelift` | 20 | 20 |
| `gen-game` | `ebe-cranelift-nodebug` | 20 | 20 |
| `gen-wide-l` | `ebe-cranelift` | 200 | 200 |
| `gen-wide-l` | `ebe-cranelift-nodebug` | 200 | 200 |

Cargo's time divided by Ebe's: above 1× Ebe is faster, below 1× cargo is.

| Project | Cranelift nodebug : dev-nodebug | Cranelift : dev |
| --- | ---: | ---: |
| `hello` | – | – |
| `wordfreq` | – | – |
| `workspace` | – | – |
| `interp` | – | – |
| `gen-deps` | – | – |
| `gen-wide-s` | 5.99× | 5.79× |
| `gen-generic` | – | – |
| `gen-wide-m` | 10.6× | 11.2× |
| `gen-game` | 12.9× | 12.1× |
| `gen-wide-l` | 14.8× | 13.1× |
| **geometric mean** | **10.5×** | **10.1×** |

## Cold throughput

Source lines of the project per second of a cold run. Small projects are dominated by fixed costs, so read this for the large ones.

| Project | `ebe-check` | `cargo-check` | `ebe-cranelift` | `ebe-cranelift-nodebug` | `cargo-dev-nodebug` | `cargo-dev` | `cargo-release` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `hello` | 34 | 45 | 24 | 24 | 25 | 31 | 28 |
| `wordfreq` | 857 | 1,161 | 736 | 702 | 618 | 613 | 533 |
| `workspace` | 3,630 | 2,571 | 2,242 | 2,247 | 1,786 | 1,828 | 1,188 |
| `interp` | 8,984 | 8,819 | 6,683 | 6,684 | 4,776 | 4,573 | 3,222 |
| `gen-deps` | 27,921 | 18,889 | 20,867 | 20,661 | 14,629 | 15,163 | 12,584 |
| `gen-wide-s` | 30,873 | 21,859 | 23,070 | 22,998 | 15,618 | 15,460 | 9,338 |
| `gen-generic` | 44,011 | 11,690 | 28,849 | 29,245 | 4,064 | 2,592 | 849 |
| `gen-wide-m` | 256,998 | 46,554 | 182,192 | 182,297 | 31,510 | 30,715 | 26,787 |
| `gen-game` | 379,295 | 32,688 | 165,753 | 217,504 | 20,836 | 18,198 | 12,492 |
| `gen-wide-l` | 616,506 | 48,243 | 371,636 | 379,575 | 35,605 | 34,518 | 26,129 |

## Size of the program

| Project | `ebe-cranelift` | `ebe-cranelift-nodebug` | `cargo-dev-nodebug` | `cargo-dev` | `cargo-release` |
| --- | ---: | ---: | ---: | ---: | ---: |
| `hello` | 143 KiB | 121 KiB | 427 KiB | 465 KiB | 426 KiB |
| `wordfreq` | 180 KiB | 149 KiB | 571 KiB | 680 KiB | 465 KiB |
| `workspace` | 208 KiB | 171 KiB | 559 KiB | 670 KiB | 465 KiB |
| `interp` | 326 KiB | 272 KiB | 670 KiB | 812 KiB | 521 KiB |
| `gen-deps` | 441 KiB | 362 KiB | 673 KiB | 761 KiB | 519 KiB |
| `gen-wide-s` | 487 KiB | 402 KiB | 686 KiB | 778 KiB | 514 KiB |
| `gen-generic` | 4,733 KiB | 3,919 KiB | 12,268 KiB | 15,500 KiB | 3,502 KiB |
| `gen-wide-m` | 3,501 KiB | 2,858 KiB | 2,939 KiB | 3,573 KiB | 1,259 KiB |
| `gen-game` | 19,081 KiB | 15,623 KiB | 16,126 KiB | 20,710 KiB | 4,635 KiB |
| `gen-wide-l` | 13,640 KiB | 11,140 KiB | 10,444 KiB | 12,585 KiB | 3,732 KiB |

