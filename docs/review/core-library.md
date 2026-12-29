# Core library

Part of the technical review of Ebe at commit 57414ae; see [README.md](README.md) for the method, the verdict scale and the index of all findings. Directory names such as `core1/fmod` are the reviewer's temporary probe projects; they are not kept, and every finding carries the sources it needs.

**Part 1: data and text.** Reviewed at commit 57414ae (`main`). Everything below was run with the compilers built from
that commit: `target/debug/ebe` (Cranelift, dev profile) and, where a row says "both back
ends", also `target/llvm-feature/debug/ebe build --release --backend llvm`. Probe projects are
under `core1/` (one directory per probe; `core1/data/` holds generated inputs and outputs).
The only `core/` files that changed between 30e6f6f and 57414ae are `core/env/env.ebe` and
`core/trace.ebe`, both outside this area; every reproduction filed here was re-run on 57414ae.

Overall: this part of the library is far more real than a skeptical reader would expect.
Collections, number formatting and parsing, UTF-8, the compressors, digests, zip, the five
serializers and the reflection library under them survived model checking, cross-checks
against Python/system tools and about 200,000 mutated inputs per format without one crash
or silently wrong result. The serious problems are few and specific: the float `%`
operator, one CSV reader rule, `Test::skip` hiding failures, and two ways to hang or crash
`core::glob` with a hostile pattern.

**Part 2: system, concurrency and networking.** Reviewed at commit 57414ae (`main`), on macOS (aarch64). Everything marked `ran` was run with
`target/debug/ebe` (Cranelift, dev profile); the thread/sync stress test and the TCP/UDP/Poller
tests were also run with `target/llvm-feature/debug/ebe build --release --backend llvm`.
Work directory: `core2/` (each probe is a project there; `core2/e` and `core2/el` are wrappers
that set a private `EBE_CACHE_DIR=core2/cache` and call the two compilers). Linux and Windows
behaviour was not run: where the table says so it is from reading the code.

Summary: this half of the core library is mostly real. Files, processes, threads, locks,
channels, sockets, the Poller, the HTTP parser and WebSocket all held up under adversarial
use, with no crash, hang, lost byte or leaked descriptor found. The weak points are at the
edges that a production program meets: `http::Server` can be stalled by a handful of idle
connections, header values are written unchecked, `fs::copy` and `fs::write_atomic` have
silent data/permission traps, and a panic leaves a raw terminal raw.

## Inventory and verdicts

**Part 1: data and text**

| Feature | Verdict | Checked | Findings | One-line note |
|---|---|---|---|---|
| `Vec<T>` and the `[T]` / `[mut T]` methods | Solid | ran | CORE-014 | Model-checked with a drop-counting element; every bad index is a clean panic; stable and unstable sorts agree on 300k elements. |
| `Map<K, V>`, `Set<T>` | Solid | ran | CORE-007 | 300k random operations against a model, no leak or double drop, ZST keys work. `Set` has no serialized form of its own. |
| `SortedMap`, `SortedSet` | Solid | ran | CORE-007 | Agree with `Map`/`Set` models; `range`, `pop_first/last`, `retain` fine. Not reflectable. |
| `Deque<T>`, `Heap<T>`, `Reverse` | Solid | ran | CORE-007 | 100k-operation model check (wrap-around, growth), heap order checked against a linear scan. |
| `Box`, `Cell`, `Option`, `Result`, `Ordering`, `core::swap/replace/min/max/clamp` | Solid | ran | CORE-007 | Every method the docs table lists exists and behaves as named. `Box<T>` cannot be a field of a `#[reflect]` type. |
| `Iterator` adapters, `Range`, `FromIterator`, `Default`/`One` | Usable, with gaps | ran | CORE-014, CORE-009 | All 40 documented adapters work; `sum()` over `iter()` of numbers and `flatten()` over `Vec` items do not compile; tuples have no `Default`. |
| `str` / `String` / `char` / `utf8` | Solid | ran | none | Multi-byte slicing panics cleanly, lossy decoding matches the usual "maximal subpart" rule; ASCII-only case and whitespace as documented. |
| Integer parsing and methods (`int`, `parse`) | Solid | ran | CORE-015 | Limits, radix, checked/saturating/overflowing, bit and byte-order methods all correct. |
| Float printing and `parse_float` (`float`, `num`) | Solid | ran | CORE-015 | 60,039 values: shortest round-trip, `{:e}`, `{:.3}`, `{:.0}` all identical to Python; parsing is `strtod_l`. |
| Float `%` operator | Broken | ran, both back ends | CORE-001 | Lowered as `a - trunc(a / b) * b`: `1e22 % 3.0` is `0.0`, `f64::MAX % 3.0` is `-inf`, `1.0 % inf` is `NaN`. |
| Float methods (`sqrt`, `sin`, `powf`, `rem_euclid`, casts) | Solid | ran, both back ends | none | about 35 inputs through every `f64`/`f32` method: correctly rounded or within 2 ulp of Python's libm; float-to-int casts saturate; identical on both back ends. |
| `core::math` (free functions) | Usable, with gaps | ran | CORE-016 | 17 thin wrappers over the `f64` methods plus `PI`; `math::min` and `f64::min` disagree on NaN. A one-test test file. |
| `fmt` (`{}` layout, padding, radix, `{:?}`) | Solid | ran | none | Width counts characters, zero padding and `#` prefixes combine correctly; no `{:+}` (not documented, rejected at compile time). |
| `hash`, `ops`, `traits`, `tuple`, `assert` | Solid | ran (through the rows above) | none | Derived `==`, ordering and hashing held up in every model check; `assert_eq` diff output is good. |
| Debug allocator API (`mem*`: leak report, double free, overrun, `leak_checkpoint`) | Usable, with gaps | ran | CORE-010 | Double free, write past the end and leaks at exit are reported with stacks; a write after free is reported only if 32 MiB are freed afterwards. |
| `core::rand` (`Rng`) | Usable, with gaps | ran, both back ends | CORE-012 | Deterministic and identical on both back ends, chi-square and shuffle sane, integer edge ranges right; float ranges are not validated. |
| `core::rand` (`ChaCha`) | Solid | ran | none | ChaCha20 with a zero seed gives the RFC 7539 keystream words; 14 tests carry `rand` 0.9 vectors (not re-derived here). |
| `core::digest` | Solid | ran | none | SHA-1, SHA-256 (one-shot and incremental with odd chunk sizes) and HMAC equal `shasum`/`openssl` on six files up to 3.6 MB. |
| `core::encoding` | Solid | ran | none | base64 equals Python's on 10 MB of data; malformed base64/hex/percent input gives `None`; strict (no whitespace in base64). |
| `core::compress` (deflate/zlib/gzip, inflate, crc32, adler32) | Solid | ran | none | `gzip -t`, `zlib.decompress` accept its output; it reads system output; sizes are within 0.2% of zlib's at level 9; 12,000 corrupted inputs per format never returned wrong data. In-memory only. |
| `core::zip` | Solid | ran | none | `unzip -t` and Python's `zipfile` accept its archives (UTF-8 names flagged); it reads `zip`'s archives; corrupt archives fail CRC. No timestamps, no zip64 (documented). |
| `core::glob` | Usable, with gaps | ran | CORE-004, CORE-005 | Semantics checked on about 40 pattern/path pairs, all right. Matching is exponential in the number of `*`, and deep `{` nesting overflows the stack. |
| `core::path` | Solid | ran | none | About 20 tricky paths agree with Rust's `Path` semantics (stem/extension of `..x`, `a/b.`, parents, normalize). |
| `core::url` | Solid | ran | none | The RFC 3986 section 5.4 reference-resolution examples are correct except `http:g` (rejected); good parse errors. No IDNA, no IPv6 zone ids. |
| `core::reflect` | Usable, with gaps | ran | CORE-007 | `Ref`/`Mut`/`Value`/`Builder` refuse every wrong type or out-of-range number without leaking; only `Vec`, `Map`, `Option`, `Result`, arrays and tuples are described usefully. |
| `core::json` reading | Solid | ran | CORE-018 | 70 malformed documents get precise errors; depth capped at 256 (no stack overflow at 1,000,000); 12.8 MB in 0.19 s (LLVM release). |
| `core::json` writing | Usable, with gaps | ran | CORE-006, CORE-008 | Round-trips a 28-field nested type; compact only: no pretty printer. `f32` is written with `f64` digits. |
| `core::json` without a type | Partial | ran | CORE-006 | There is no `json::Value` or `json::parse`: JSON whose shape is not known at compile time cannot be read. |
| `core::json` error reporting | Usable, with gaps | ran | CORE-006 | Messages are specific, position is a byte offset only (no line or column). |
| `core::ron` | Solid | ran | CORE-009 | Round-trips compact and pretty; 40 malformed inputs with line and column; nesting and comment depth safe. |
| `core::toml` parser and `Table`/`Value` | Solid | ran | none | 105 documents compared with Python's `tomllib`: every difference is a TOML 1.1 feature or the nesting cap. |
| `core::toml` typed reading/writing and attributes | Usable, with gaps | ran | CORE-017 | `tag`, `untagged`, `flatten`, `deny_unknown_fields`, `rename_all`, `skip_empty` all work; type errors name the key path but carry no line. |
| `core::csv` reader | Usable, with gaps | ran | CORE-002 | Typed rows, options and errors with line numbers are good; a quote inside an unquoted field silently merges rows. |
| `core::csv` writer | Solid | ran | none | Quotes what needs it; output reads back identically, including embedded newlines and quotes. |
| `core::msgpack` | Solid | ran | CORE-013, CORE-016 | Integer encodings are the minimal ones at every boundary; length bombs and 1,000,000-deep input give errors; 200k mutations clean. |
| `core::simd` | Solid | ran, both back ends | none | Every operation on 8 input sets matches scalar IEEE results (NaN, saturating conversions, unsigned compares); only `mul_add` differs between back ends (fused or not), as documented. |
| `core::math3d` | Solid | ran, both back ends | none | Spot checks against glam conventions (perspective, look-at, euler round trip, inverse) hold; back ends differ in the last bits only. |
| `core::time` formatting and parsing (`Date`, `DateTime`, `Duration`) | Usable, with gaps | ran | CORE-011, CORE-019 | RFC 3339 and calendar arithmetic correct (years 0 to 9999); about 15 common strftime codes are passed through as text. |
| `core::testing` | Usable, with gaps | ran | CORE-003 | Subtests, `golden` diffs, `temp_dir`, `cleanup`, leak failures all work well; `skip` after a recorded failure reports the test as skipped and the run as passed. |
| Docs: `docs/language/core-library.md` (rows of this area), `docs/language/reflection.md` | Solid | ran | CORE-013, CORE-008 | About 190 documented calls compiled and behaved as described; all seven `fn main` examples of `reflection.md` run and print what the page says, except one byte count. |
| Tests of these modules (`core/**/*_test.ebe`) | Usable, with gaps | read code only | CORE-001, CORE-002, CORE-003 | Real assertions, but few per module (`math` 1, `range` 1, `deque`/`heap`/`set` 2 each, `glob` 3); no test file for `fmt`, `parse`, `pattern`, `hash`, `tuple`, `box`, `reflect`, `testing` inside `core/`. |

**Part 2: system, concurrency and networking**

| Feature | Verdict | Checked | Findings | One-line note |
|---|---|---|---|---|
| `io`: `Read`/`Write`/`BufRead`/`Seek`, `BufReader`, `BufWriter`, `Cursor`, `copy` | Solid | ran | none | 300 MB through odd-sized buffered writes and reads, byte-exact; `BufWriter` flushes on drop |
| `io::Error` / `ErrorKind` | Usable, with gaps | ran | CORE-109 | kinds and `path: reason` text are good; unmapped codes print `failed (error 24)` |
| `io::stdin` / `read_line` | Solid | ran | none | 5 MB line, CRLF, no final newline, EOF, invalid UTF-8 is an `InvalidData` error |
| stdout buffering (`print`, `println`, `io::stdout`) | Usable, with gaps | ran | CORE-107, CORE-108 | ordering with stderr, flush at exit/`process::exit`/panic all as documented; lock spins; write errors dropped |
| `io::Poller` / `Waker` (kqueue) | Solid | ran | none | 3000 connections on one thread, 30000 echoed messages, wake before/during wait, timeout |
| `fs`: whole-file functions, `File`, `OpenOptions`, seek, `set_len`, locks | Solid | ran | none | 5 GiB sparse offsets, advisory locks seen by a second process, error kinds right |
| `fs::copy` | Usable, with gaps | ran | CORE-103 | copying a file onto itself (or its hard link) empties it and returns `Ok(0)` |
| `fs::write_atomic` | Usable, with gaps | ran | CORE-104 | replaces the target's mode with 0600 and replaces a symlink with a file |
| `fs` metadata, permissions, symlinks, `canonicalize` | Solid | ran | none | dangling and looping links handled; `remove_dir_all` does not follow links |
| `fs` directories: `read_dir`, `list_dir`, `walk`, `create_dir_all`, `remove_dir_all` | Solid | ran | none | `walk` options and link-loop handling work as documented |
| `fs::TempDir` / `TempFile` | Solid | ran | none | removed on drop |
| Non-UTF-8 file names | Unverified | read code only | none | APFS refuses to create them; needs Linux |
| `path` as used with `fs` (`AsPath`) | Solid | ran | none | `str`, `String`, `Path`, `PathBuf` all accepted |
| `process::Command`, `Child`, `ExitStatus`, `Output` | Solid | ran | none | args verbatim, env, cwd, 20 MB on stdout+stderr at once, 50 MB through a child's stdin/stdout, timeouts, no fd or zombie leak over 300 iterations |
| `process::Pipeline`, `pipe()` | Solid | ran | none | three-stage pipeline, failure and missing-program reporting |
| `process::exit`, `ExitCode` | Solid | ran | none | flushes stdout |
| `env` (variables, dirs, `ProjectDirs`, `locale`, `hostname`, ...) | Solid | ran | none | macOS answers checked; Linux/Windows tables read only |
| `os` (`Fd`, errno constants, `usage`, `machine`) | Solid | ran | none | small and does what it says |
| `cli` derive (`#[reflect]` struct) and builder | Usable, with gaps | ran | CORE-106 | a real parser (clap-like help, errors, suggestions, env, counts, enums, subcommands); a required positional makes subcommands unreachable |
| `term`: terminal tests, size, colours, `wrap`/`display_width` | Solid | ran | CORE-114 | colours off when piped; no in-language tests |
| `term::RawMode`, `Keys` | Usable, with gaps | ran | CORE-105 | keys decoded correctly through a pty; restored on normal exit, not on panic or `process::exit` |
| `term::Pty` | Solid | ran | none | macOS; documented as unsupported on Windows |
| `signal`: `Signals`, `on_interrupt`, `ignore`, `raise` | Solid | ran | CORE-114 | several listeners, coalescing, default restored after drop, second Ctrl-C exits 130 |
| `shell`: `split`, `quote`, `join` | Solid | ran | none | round trip agrees with `/bin/sh` on nasty arguments |
| `time`: `Instant`, `SystemTime`, `sleep` | Solid | ran | none | monotonic, sleeps never short |
| `time::Duration` | Usable, with gaps | ran | CORE-110 | `+`/`-` saturate, `from_secs`/`from_millis`/`times` wrap silently |
| `time`: `DateTime`, `Date` | Solid | ran | none | light check only (RFC 3339 edge cases, leap day) |
| `thread`: `spawn`, `spawn_with`, `JoinHandle`, `Builder` | Solid | ran | none | 1000 threads at once, 5000 spawn/join, named threads and stack sizes; both back ends |
| `thread::Pool`, `par_map`, `par_for_each`, `par_chunks_mut` | Solid | ran | none | 20000 jobs, results in order, drop waits; both back ends |
| `sync::Mutex`, `RwLock`, `Condvar`, `Once` | Solid | ran | none | pthread-backed; invariants held under 16 threads; both back ends |
| `sync::Arc` | Usable, with gaps | ran | none | counts and single drop verified; no `Weak`, `get_mut` or `try_unwrap` (cycles leak, as documented) |
| `sync::Atomic` | Solid | ran | none | 3.2 M contended increments exact; both back ends |
| `sync::channel`, `bounded`, rendezvous | Solid | ran | none | 8 producers x 100000, order per producer, close semantics both ways, queued values dropped once; no `select` |
| `net`: `TcpListener`, `TcpStream` | Solid | ran | none | 200 concurrent 1 MiB echoes byte-exact, timeouts, refused/reset/broken pipe as error kinds, dual stack; both back ends |
| `net::UdpSocket` | Solid | ran | none | truncation, timeouts, empty datagrams, multicast join |
| `net`: `UnixListener`, `UnixStream` | Solid | ran | none | streams only (no datagram sockets) |
| `net::resolve`, addresses | Solid | ran | none | `localhost` gives `::1` and `127.0.0.1`; Internet names Unverified |
| `net::interfaces` | Unverified | read code only | none | not exercised |
| `http` parser (`parse_request_head`, framing, `BodyReader`, limits) | Solid | ran | CORE-113 | strict about smuggling shapes (CL+TE, duplicate CL, folded headers); a bad chunk size gets no 400 |
| `http::Server`, `serve_connection` | Partial | ran | CORE-101, CORE-102, CORE-111 | correct HTTP/1.1 for trusted clients; stalls when idle connections equal the thread count; no streaming, shutdown or upgrade |
| `http::Client`, `http::get`, `Streaming` | Usable, with gaps | ran | CORE-102, CORE-112 | keep-alive, redirects, chunked, 200 MB streamed download; per-read timeout only, no gzip, no cookies or proxy |
| `http::ws` (WebSocket client and server) | Usable, with gaps | ran | CORE-111 | protocol handling is thorough (19 malformed-frame cases answered with the right close code); one thread cannot send while another waits in `recv` |
| HTTPS through `vendor/tls` (`{ vendor = true }`) | Usable, with gaps | ran | none | loopback only: an Ebe TLS server and client with a self-signed root work, an untrusted certificate is refused; Internet hosts Unverified |
| `dylib::Library` | Solid | ran | none | `this_program`, `open`, `symbol`, missing library is an error |
| `hot`: `keep`/`restore`/`poll` | Solid | ran | none | state kept across an `ebe watch` restart; a function patched in place under `ebe watch --hot` |
| `app` (`name`, `id`, `version`, `project_dirs`, `resource_dir`) | Solid | ran | CORE-114 | reads `[metadata]`; no tests |
| `trace.ebe`, `trace_structure.ebe`, `coverage.ebe` public API | Unverified | read code only | none | left to the inspector reviewer |
| `rt.ebe` (entry, panic, `set_panic_hook`, stdout buffer) | Usable, with gaps | ran | CORE-107, CORE-108 | panics flush stdout and print a backtrace; see the stdout row |
| Linux and Windows variants of all of the above | Unverified | read code only | none | `Pty` is documented as unsupported on Windows; nothing else found by reading |

## Assessments

### Collections (`Vec`, `Map`, `Set`, `SortedMap`, `SortedSet`, `Deque`, `Heap`)

`core1/coll1` runs 300,000 random insert/remove/get/retain operations on a
`Map<String, D>` against an array model, where `D` counts constructions and drops, then
similar workloads for `Deque` (100k), `Heap` (20k), `SortedMap` (50k) and `SortedSet`
(20k). All agree with their models and the live count returns to zero at the end of each
(207,882 drops in total), and the debug allocator reports no leak. `core1/coll2` covers
zero-sized elements (a million `()` in a `Vec`, `Map<(), i32>`, `Set` of an empty struct),
partially consumed `into_iter`/`drain`, `Vec<Vec<D>>` overwrites and truncation, NaN keys
(two NaNs are two keys, `0.0` and `-0.0` one), sort stability on 200k pairs and comparators
that lie (no crash). `core1/edge1` drives 29 misuse cases (index, `drain`, `insert`,
`split_off`, `swap`, `chunks(0)`, `with_capacity(usize::MAX)`, `resize` to 2^62): each is a
panic with a message that names the index and the length; none is a crash. This is solid
work. The gaps are outside the containers themselves: only `Vec` and `Map` have a sensible
serialized form (CORE-007).

### Text and numbers

`core1/flt1` parses 60,039 decimal strings (random bit patterns, 1 to 25 digit mantissas
with exponents from -340 to 310, halfway cases, subnormals) and prints each value five
ways; a Python script compares bits and text. There was no mismatch in parsing, in the
shortest `{}` form, in the switch to scientific notation, or in `{:.3}`/`{:.0}` rounding.
Integer parsing reports overflow and bad digits separately and accepts the limits of each
type. `str` searching, splitting and trimming behave as Rust's on the 60 cases in
`core1/str2`, with these deliberate differences: `split("")` gives the whole text,
`lines()` treats a lone `\r` as a line end, whitespace and case are ASCII only (documented
for case and for `char`). Slicing or truncating inside a character is always a panic with
a clear message, and `get_slice` returns `None`.

`parse_float` hands the text to `strtod_l` in the C locale (`core/str.ebe:462`), which is
correct on this platform but means it accepts what C accepts (`0x1p3`, `nan(123)`,
`infinity`) and copies the text into a new `String` on each call (CORE-015).

The float `%` operator is the one real defect here (CORE-001).

### Serializers and reflection

All five formats round-trip a struct with 28 fields covering every integer width at its
limits, both floats, `char`, escapes, nested enums with unit/tuple/record variants,
`Option`, `Result`, tuples, arrays, nested `Vec`s, `Map`s with text and integer keys and a
generic struct nested in itself (`core1/ser1`, `core1/ser2`). Malformed input is handled
with care: `core1/json2` and `core1/ron1` feed about 110 broken documents and each error
names what was expected; numbers that do not fit their field are refused rather than
wrapped; nesting is capped (256 levels) for typed values, skipped values and comments, so
a million `[` do not overflow the stack. `core1/fuzz1` mutates valid documents (replace,
insert, delete, truncate, swap) 200,000 times per format and re-serializes whatever still
parses: no panic, no hang. The TOML parser was compared with Python's `tomllib` on 105
hand-written documents (duplicate keys, table/array-of-table conflicts, dotted keys,
date validity, escapes, underscores in numbers): the only differences are TOML 1.1
features Ebe documents (newlines and trailing commas in inline tables, `\e`, `\xHH`, times
without seconds), `u64`-range integers (Python accepts, Ebe refuses, as TOML says) and
the nesting cap. On a 12.8 MB document (52,000 records) a release build reads JSON in
0.19 s and writes it in 0.06 s; RON, TOML, MessagePack and CSV are all linear and within
a factor of five of that.

What is missing is breadth around JSON: no pretty printer, no untyped value, byte offsets
instead of lines (CORE-006), and several container types that cannot be fields of a
serialized struct (CORE-007). CSV has one rule that loses data (CORE-002).

### compress, zip, digest, encoding

`core1/codec` processes six files (758 KB of text, 1.5 MB random, 3 MB zeros, empty, one
byte, 3.6 MB of mixed runs). Digests and checksums equal `shasum`, `openssl dgst -hmac`
and Python's `zlib`. Every gzip stream at levels 0, 1, 6 and 9 passes `gzip -t` and
decompresses to the original with the system tool, and Ebe decompresses the system's gzip,
zlib and raw deflate output. Compressed sizes are at zlib's level (text: 190,588 bytes at
level 9 against 190,354 from `gzip -9`). The zip written by Ebe is accepted by `unzip -t`
and Python's `zipfile`, including a UTF-8 file name, and Ebe reads an archive made by
`zip` with stored and deflated entries and directories. `core1/fuzz2` corrupts gzip, zlib,
raw deflate, zip, base64 and percent-encoded input 12,000 times each: checksummed formats never returned different
data as success. Limits worth knowing: everything is in memory (no streaming reader or
writer), zip entries carry no timestamps, and there is no zip64 (the last two documented).

### glob, path, url

`path` and `url` agree with their references on every case tried (`core1/url1`). `glob`
gets the semantics right (hidden files, `**`, classes, escapes, braces) but its matcher is
a plain backtracking recursion and its brace expansion is recursive and eager, so a
pattern from outside the program can hang it or crash it (CORE-004, CORE-005).

### rand, math, simd, math3d

`Rng` gives the same sequence on both back ends and passes simple distribution checks
(chi-square 13.55 on 9 degrees of freedom for `below(10)` over a million draws, shuffle
first-slot counts within 2%). Integer ranges are validated with clear panics; float ranges
are not (CORE-012). `core::simd` was compared lane by lane with scalar results computed in
Python, on NaN, infinities, values beyond `i32`/`u32` (conversions saturate) and half-way
cases for `round_even`: no difference, and the dev and LLVM release outputs are identical
except `mul_add`. `core::math` is a thin module (CORE-016).

### time, testing, debug allocator

Dates are right over the whole range 0000 to 9999, including leap years and weekdays, and
RFC 3339 parsing is strict. `format` implements a subset of strftime and prints the rest
literally (CORE-011). The test framework is good in use: failures show the caller's line,
`golden` prints a line diff, a leaking test fails with the allocation stack. One rule is
wrong and matters for CI (CORE-003). The debug allocator caught a double free, a write past
the end and leaks in `core1/mem1`; a write after free is only found when the block leaves a
32 MiB quarantine (CORE-010).

### Files and streams (`io`, `fs`)
This is a complete file API, not a sketch: error kinds are right for every case tried
(missing parent, directory in place of a file, permission bits, `create_new`, non-empty
directory, link loops), messages name the path, and large data is exact (300 MB through
`BufWriter`/`BufReader` with co-prime chunk sizes, offsets past 4 GiB, `fs::read` of 300 MB).
`walk` with `sorted`, `follow_links` and loop detection behaves as documented, and
`remove_dir_all` left the target of a link inside the tree alone. Two convenience functions
have traps: `copy` (CORE-103) and `write_atomic` (CORE-104). `write_atomic` also does not
sync the file before the rename, which the docs do not promise but callers of an "atomic"
write usually assume. Error text for system codes that have no `ErrorKind` is a bare number
(CORE-109). Tests: 16 `#[test]` functions in `core/io` and `core/fs` plus engine tests; they
are real round trips, not smoke tests.

### Standard streams
Everything `docs/language/basics.md` says about the stdout buffer held: stdout is written
before stderr output, before a panic message, at `process::exit`, and before a child starts;
a `SIGPIPE` ends the program (exit 141) unless ignored. Two things it does not say: the lock
around the buffer is a `sched_yield` spin lock that is held across a blocking `write`
(CORE-107), and a failed write is dropped without a trace (CORE-108).

### Processes
`Command` is the strongest part reviewed. Arguments with spaces, quotes, `$HOME`, `*`, empty
strings and non-ASCII arrive verbatim; `output()` drains both pipes with `poll` so 20 MB on
each stream at once does not deadlock; a time limit kills a child that ignores `SIGTERM`
after the grace period and is not held up by a grandchild that keeps the pipe open; a missing
program, a missing working directory and a non-executable file are told apart; nothing but
the three standard streams reaches the child; 300 iterations of success, failure, timeout and
kill left no descriptors and no zombies. Messages repeat themselves a little
(`` `sh -c 'exit 2'`: exit status 2: failed ``, `program not found: not found`).

### Command-line parsing (`cli`)
A real parser in the manner of clap: derived from a `#[reflect]` struct or built by hand,
with grouped short flags, `-n5`/`--n=5`, `--`, counts, repeated options, enums with
"possible values", `#[env]` with range checks, typed errors, wrapped help and "did you
mean". Subcommands work when the parent has only options. The combination the documentation's
own builder example uses, a required positional plus a subcommand, cannot reach the
subcommand (CORE-106). The "similar argument" tip picked `--tag` for `--max` when
`--max-count` existed, and options of the parent are not accepted after the subcommand name.

### Terminals and signals
Through a pseudo-terminal, `Keys` decoded plain keys, arrows, F-keys and Ctrl-C, colours
were emitted on the terminal and dropped in a pipe, and `RawMode` put the settings back on a
normal exit. It does not on a panic or `process::exit` (CORE-105). `Pty` itself worked for
spawning a child and reading its screen. `Signals` delivered to two listeners, coalesced 1000
raises without losing the signal, restored the default action when dropped, and
`on_interrupt` gave a clean stop on the first Ctrl-C and exit 130 on the second. `core/term`,
`core/signal` have no `_test.ebe`; each has one engine test (CORE-114).

### Threads and synchronisation
Stress runs (16 threads x 200000 lock/increment pairs, readers and writers on an `RwLock`
invariant, 8 producers into unbounded, capacity-1, capacity-64 and rendezvous channels,
100000 condvar ping-pongs, 20000 pool jobs, 1000 live threads, 5000 spawn/join cycles, `Arc`
clone churn with a drop counter) passed with exact final counts on Cranelift dev and three
times on LLVM release. Close semantics are right in both directions (a blocked sender wakes
when the receiver goes, a blocked receiver when the last sender goes; values left in a
channel are dropped exactly once). The primitives sit directly on pthreads, which is why
they hold. What a Rust user will miss: `Weak`, `Arc::try_unwrap`, `RwLock::try_read`,
channel `select`, scoped threads, and any recovery from a panic in a thread (documented: a
panic ends the program).

### Sockets and the Poller
TCP, UDP, Unix streams and the kqueue `Poller` behaved like their Rust `std`/`mio`
counterparts in every case tried, on both back ends, including partial reads and writes,
read/write/connect timeouts, reset and broken-pipe as error values rather than signals,
dual-stack listening, and 3000 non-blocking connections on one thread. No descriptor leaked
over 3000 iterations of connect/accept/clone/failed connect/resolve/pair/poller. The README
claim "Networking in the box" is accurate for this layer.

### HTTP and WebSocket
The message layer is careful: request smuggling shapes are rejected, limits give 413/431,
`100-continue`, chunked bodies with extensions and trailers, pipelining, HTTP/1.0, HEAD and
byte-at-a-time delivery all work, and 2000 requests from 64 parallel clients all returned
200. The client handles keep-alive (with one silent retry of an idempotent request on a
stale connection), redirects with method and credential rules, chunked and
read-until-close bodies, and streamed a 200 MB download exactly. WebSocket handles
fragmentation, interleaved pings, masking rules, UTF-8 across fragments, size limits and the
close handshake correctly in both roles.

What makes `http::Server` "Partial" rather than usable is the model around that parser: one
pool thread per connection for as long as the connection lives, so idle keep-alive
connections equal to the thread count stop the server (CORE-101); header values are not
checked for line breaks on either side (CORE-102); the handler is `&Request -> Response`
with whole bodies in memory, with no streaming response, no way to stop `serve`, and no way
to upgrade to the WebSocket implementation that sits next to it (CORE-111). A handler panic
ends the whole server (documented language behaviour). It is a good server for local tools
and tests, and not one to put on a network. The client lacks an overall deadline (a server
that drips a byte per interval is never timed out), response decompression, cookies and
proxies; a POST on a kept connection that the server closed meanwhile fails instead of being
retried on a new connection.

### `dylib`, `hot`, `app`, `env`, `os`, `shell`, `time`
Small modules that do what their docs say. `hot::keep` restored a struct across an
`ebe watch` restart and `ebe watch --hot` patched a function in the running program.
`Duration` constructors wrap on overflow while its operators saturate (CORE-110).

## Findings

### CORE-001: Float `%` gives wrong results for large quotients and infinite divisors

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes. Both back ends were run.
- Severity: critical
- Kind: bug
- Feature: Float `%` operator
- Checked: ran (both back ends)

**Evidence**

`fmod/src/main.ebe`:

```ebe
fn main() {
    let big = 1e22;
    let max = f64::MAX;
    let inf = f64::INFINITY;
    let one = 1.0;
    println("1e22 % 3.0      = {}   (fmod: 1)", big % 3.0);
    println("f64::MAX % 3.0  = {}   (fmod: 2)", max % 3.0);
    println("1.0 % inf       = {}   (fmod: 1)", one % inf);
    println("1.0 % 0.1       = {}   (fmod: 0.09999999999999995)", one % 0.1);
    println("1e17 % 3.0      = {}   (fmod: 1)", 1e17 % 3.0);
    println("rem_euclid      = {} {} {}", big.rem_euclid(3.0), max.rem_euclid(3.0), one.rem_euclid(0.1));
    let f: f32 = 1e10;
    println("1e10f32 % 3.0   = {}   (fmodf: 1)", f % 3.0);
}
```

`ebe run` (Cranelift, dev) and `ebe run --release --backend llvm` print the same:

```text
1e22 % 3.0      = 0.0   (fmod: 1)
f64::MAX % 3.0  = -inf   (fmod: 2)
1.0 % inf       = NaN   (fmod: 1)
1.0 % 0.1       = 0.0   (fmod: 0.09999999999999995)
1e17 % 3.0      = 0.0   (fmod: 1)
rem_euclid      = 1.0 2.0 0.09999999999999995
1e10f32 % 3.0   = 0.0   (fmodf: 1)
```

Cause: `crates/ebe-codegen/src/lower.rs:1335` lowers the float remainder as
`a - trunc(a / b) * b`, and `crates/ebe-codegen/src/llvm/function.rs:1130` copies that
("Match Cranelift's a - trunc(a / b) * b, including non-finite operands"). The quotient is
rounded before it is truncated, so the result is wrong whenever `a / b` is not exact, far
off once the quotient passes 2^53, infinite when `trunc(a / b) * b` overflows, and NaN for
an infinite divisor. `f64::rem_euclid` calls C's `fmod` (`core/num.ebe:262`) and is right,
so `x % y` and `x.rem_euclid(y)` disagree for positive operands. The language guide does
not describe `%` on floats.

**Expected**

The exact remainder of the division truncated toward zero, as C's `fmod`, Rust's `%` and
LLVM's `frem` give: `1e22 % 3.0 == 1.0`, `x % inf == x` for finite `x`, a result that is
always smaller in magnitude than the divisor.

**Suggested direction**

Lower float `%` to a call of `fmod`/`fmodf` on Cranelift (the runtime already links libm
for `rem_euclid`) and to `frem` on LLVM; keep constant evaluation in step.

**Acceptance criteria**

- The program above prints the `fmod` value on every line, on both back ends, for `f64` and `f32`.
- `x % y == x.rem_euclid(y)` for a table of positive operands including `1e300 % 7.0`, `f64::MAX % 0.5`, `5e-324 % inf`.
- `(-0.0) % 1.0` is `-0.0` and `x % 0.0` is NaN.
- A test in the language suite pins these values.

**Size**: S

**Related**: none

### CORE-002: CSV reader treats a quote inside an unquoted field as the start of a quoted part and merges rows

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: high
- Kind: bug
- Feature: `core::csv` reader
- Checked: ran

**Evidence**

`csvquote/src/main.ebe`:

```ebe
use core::csv;

fn main() {
    let text = "id,size,qty\n1,5\" nail,3\n2,3\" nail,4\n3,plain,5\n";
    let records = csv::records_with(text, csv::Options::new().flexible()).unwrap();
    for r in records.iter() {
        print("{} fields:", r.len());
        for i in 0..r.len() { print(" {:?}", r.get(i).unwrap()); }
        println("");
    }
    println("{:?}", csv::records(text).err());
}
```

`ebe run` (Cranelift, dev):

```text
3 fields: "1" "5 nail,3\n2,3 nail" "4"
3 fields: "3" "plain" "5"
None
```

Rows 1 and 2 are merged into one record with the right number of fields, the quote
characters are dropped, and the strict reader (`csv::records`, last line) reports no error.
Python's `csv` module gives `['1', '5" nail', '3']`, `['2', '3" nail', '4']`, and Rust's
`csv` crate, which the documentation names as the model ("CSV as Rust's `csv` crate reads
and writes it"), also keeps a quote that does not start a field as an ordinary character.
Cause: `core/csv/csv.ebe:331` in `read_field` enters `read_quoted` whenever it meets the
quote byte, at any position of the field, and the scan of unquoted text stops at a quote
(`core/csv/csv.ebe:339`).

**Expected**

A quote that is not the first byte of a field is data: three data records, with
`5" nail` and `3" nail` as their second fields.

**Suggested direction**

Only treat the quote byte as opening a quoted part at the start of a field (after optional
trimming when `Trim` asks for it); inside an unquoted field copy it through.

**Acceptance criteria**

- The program above prints three data records with `"5\" nail"` and `"3\" nail"`.
- `a,"b"c,d` still reads as `a`, `bc`, `d` (text after a closing quote), as the `csv` crate does.
- A round trip of fields containing a quote in the middle (written quoted by `csv::Writer`) is unchanged.
- A test in `core/csv/csv_test.ebe` covers a mid-field quote.

**Size**: S

**Related**: none

### CORE-003: `Test::skip` after a recorded failure reports the test as skipped and the run as passed

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: high
- Kind: bug
- Feature: `core::testing`
- Checked: ran

**Evidence**

`tskip/src/main_test.ebe` (next to the generated `src/main.ebe`):

```ebe
use core::testing::Test;

#[test]
fn error_then_skip(t: &mut Test) {
    t.error("this check failed");
    t.skip("the rest needs a network");
}

#[test]
fn failed_subtest_then_skip(t: &mut Test) {
    t.run("first", |t| { t.error("first failed"); });
    t.run("second", |t| { t.skip("not today"); });
}
```

`ebe test; echo "exit status: $?"` (Cranelift, dev):

```text
running 2 tests
test error_then_skip ... skipped, the rest needs a network
test failed_subtest_then_skip ... skipped, not today
    failed_subtest_then_skip/first ... FAILED

test result: ok. 0 passed; 0 failed; 2 skipped; finished in 0.30s
exit status: 0
```

`ebe test --format json` ends with
`{"event":"ok", ... "failed":0, ... "skipped":2,"type":"suite"}`.

A failure recorded with `error` (or a failed subtest, shown as FAILED on its own line) is
lost when `skip` runs later: the suite is `ok` and the exit status is 0, so CI passes.
Cause: `core/testing/testing.ebe:123` (`skip`) writes the skip event and calls `end(0)`
without looking at `self.failed`; a subtest's `skip` ends the whole test process the same
way, without the parent's `failed` flag. In Go, whose `testing.T` this follows, a test that
calls `Error` and then `Skip` fails.

**Expected**

A test with a recorded failure fails whatever it does next; the run is `FAILED` with a
non-zero exit status.

**Suggested direction**

Keep the failed state where `skip` can see it for the whole test (the root `Test` and its
subtests share one process), and end with the failure status when it is set; in the
runner, let a `failed` subtest event outweigh a `skip` event.

**Acceptance criteria**

- Both tests above are reported `FAILED`, the summary counts 2 failed, exit status is non-zero.
- `skip` in a test with no recorded failure is still reported as skipped.
- The JSON `suite` event has `"event":"failed"` and `"failed":2` for the program above.
- `crates/ebe/tests/test_command.rs` gains a case for error-then-skip and failed-subtest-then-skip.

**Size**: S

**Related**: none

### CORE-004: `glob::Pattern::matches` takes exponential time in the number of `*`

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: medium
- Kind: performance
- Feature: `core::glob`
- Checked: ran

**Evidence**

`globslow/src/main.ebe`:

```ebe
use core::glob;
use core::time::Instant;

fn main(args: Vec<String>) {
    let c = args[1].as_str().parse_int().unwrap();
    let t = Instant::now();
    if c <= 4 {
        // "*a" repeated k times then "b", against a run of 'a's: can never match
        let k = [0usize, 4, 6, 8, 10][c as usize];
        let mut p = String::new();
        for _i in 0..k { p.push_str("*a"); }
        p.push_str("*b");
        let path = "a".repeat(60);
        let pat = glob::Pattern::new(p.as_str()).unwrap();
        println("k={} matches={} in {}", k, pat.matches(path.as_str()), t.elapsed());
    }
    if c == 5 {
        let mut deep = String::new();
        for _i in 0..20000 { deep.push_str("{a,"); }
        for _i in 0..20000 { deep.push_str("}"); }
        println("{:?} in {}", glob::Pattern::new(deep.as_str()).is_ok(), t.elapsed());
    }
    if c == 6 {
        let mut p = String::new();
        for _i in 0..12 { p.push_str("{a,b}"); }
        let pat = glob::Pattern::new(p.as_str()).unwrap();
        println("{} in {}", pat.matches("abababababab"), t.elapsed());
    }
}
```

`ebe build`, then `.ebe/build/globslow 1`, `2`, `3` (Cranelift, dev):

```text
k=4 matches=false in 27.52ms
k=6 matches=false in 2.138397s
k=8 matches=false in 90.284015s
```

(`4`, k=10, was stopped after 13 minutes without finishing; `5` is CORE-005: exit status 139.) One 60-character file name and
a pattern such as `*a*a*a*a*a*a*a*a*b` keep a core busy for a minute and a half; each two
more stars multiply the time by about 40. Cause: `core/glob/glob.ebe:458` (`match_tokens`)
tries every split for each `Star` recursively, with no memory of positions that already
failed. Case `6` (`true in 55.786ms`) shows the related cost of braces: `{a,b}` twelve times is
expanded into 4,096 patterns up front; thirty of them would be 2^30 patterns.

**Expected**

Matching in time proportional to pattern length times name length, as the usual
two-pointer wildcard algorithm (or a small table of visited `(token, position)` pairs)
gives.

**Suggested direction**

Replace the recursion for `Star` with the iterative "remember the last star and the
position after it" algorithm, which is valid inside one path part because `*` does not
cross `/`. Cap the number of alternatives brace expansion may produce and return a
`glob::Error` beyond it.

**Acceptance criteria**

- Case `3` above (k=8) and k=30 against a 1,000-character name finish in under 10 ms in a dev build.
- The pattern/path results of `core1/url1` are unchanged.
- A pattern whose braces would expand to more than a set limit is an `Err`, not a long allocation.

**Size**: S

**Related**: CORE-005

### CORE-005: `glob::Pattern::new` crashes with a stack overflow on deeply nested braces

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: medium
- Kind: bug
- Feature: `core::glob`
- Checked: ran

**Evidence**

`globdeep/src/main.ebe`:

```ebe
use core::glob;

fn main(args: Vec<String>) {
    let depth = args[1].as_str().parse_uint().unwrap();
    let mut deep = String::new();
    for _i in 0..depth { deep.push_str("{a,"); }
    for _i in 0..depth { deep.push_str("}"); }
    match glob::Pattern::new(deep.as_str()) {
        Ok(p) => println("depth {}: ok, matches(\"a\") = {}", depth, p.matches("a")),
        Err(e) => println("depth {}: error {}", depth, e),
    }
}
```

`ebe build`, then `.ebe/build/globdeep N; echo "[exit $?]"` (Cranelift, dev):

```text
depth 100: ok, matches("a") = true
[exit 0]
depth 3000: ok, matches("a") = true
[exit 0]
depth 10000:        (no output)
[exit 139]
```

Exit status 139 is SIGSEGV: the process dies without a panic message. The pattern is 40 KB
of text and needs no `unchecked` code. Cause: `core/glob/glob.ebe:250` (`expand_braces`)
recurses once per nesting level and copies the text at each level. Every serializer in
`core` caps nesting and returns an error instead ("the text is nested too deeply").

**Expected**

`Err(glob::Error)` saying the pattern is nested too deeply.

**Suggested direction**

Count the nesting depth in `expand_braces` and fail above a fixed limit (the serializers
use 256), or expand iteratively.

**Acceptance criteria**

- Depths 10,000 and 1,000,000 print `depth N: error ...` with exit status 0.
- Depth 100 still matches.
- A test in `core/glob/glob_test.ebe` covers the limit.

**Size**: S

**Related**: CORE-004

### CORE-006: `core::json` has no pretty printer, no untyped value and no line numbers in errors

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes. The 70 malformed inputs are not in the repository and were not run.
- Severity: medium
- Kind: missing capability
- Feature: `core::json` writing; `core::json` without a type; `core::json` error reporting
- Checked: ran

**Evidence**

`jsongaps/src/main.ebe`:

```ebe
use core::json;

#[reflect]
struct P { name: String }

fn main() {
    let p = P { name: String::from("a") };
    println("{}", json::to_string_pretty(&p).unwrap());
    let v: json::Value = json::parse("{\"any\": [1, 2]}").unwrap();
}
```

`ebe run` (Cranelift, dev):

```text
error: cannot find `to_string_pretty` in package `core::json`
 --> src/main.ebe:8:25
...
error: cannot find type `Value` in `core::json`
 --> src/main.ebe:9:12
...
error: cannot find `parse` in package `core::json`
 --> src/main.ebe:9:32
```

The public API of `core/json/json.ebe` is `to_string`, `write`, `read`, `read_into`,
`from_str` and `Error { message, offset }`. So:

- Output is always one line. `core::ron` has `to_string_pretty`, `core::toml` has `Style`.
- A document can only be read into a `#[reflect]` type (or a `reflect::Value` of a known
  `TypeInfo`). There is no way to read JSON whose shape is not known when the program is
  compiled: a response with free-form members, a JSON-RPC `params`, "give me the key
  `a.b[2]`". `core::toml` has `Table`/`Value` with `at("item[3].stats.hp")` and
  `core::msgpack` has `Value` with `get`/`at`; JSON, the most common of the five formats,
  has neither.
- An error is `expected a number at byte 28`. For a file of any size the reader has to
  count bytes; `ron::Error` and `toml::Error` carry `line` and `column`.

These are stated accurately in `docs/language/reflection.md` (it promises only what
exists), so this is a capability gap and not a documentation error.

**Expected**

What a user of `serde_json` or Go's `encoding/json` uses weekly: an indented writer, a
dynamic value (`Null`, `Bool`, `Number`, `String`, `Array`, `Object`) with `parse`,
`get`/`at` and a writer, usable as a field of a typed struct, and line and column in
errors.

**Suggested direction**

Mirror what the neighbours already have: `json::Value` shaped like `msgpack::Value`, with
the path lookup of `toml::Table::at`; `to_string_pretty` like RON's; compute line and
column from the offset when an `Error` is made (the text is at hand).

**Acceptance criteria**

- `json::to_string_pretty(&value)` writes indented JSON that `json::from_str` reads back equal.
- `json::parse(text)` returns a `json::Value`; `value.get("any")`, `value.at(0)`, `as_str`/`as_f64`/`as_bool` work; `Value` can be a field of a `#[reflect]` struct and round-trips.
- `json::Error` has `line` and `column` and prints them.
- The existing 70 malformed-input cases of `core1/json2` still fail with the same messages.

**Size**: M

**Related**: CORE-007

### CORE-007: `Box`, `SortedMap` and `SortedSet` cannot be fields of a `#[reflect]` type; `Set`, `Deque` and `Heap` serialize as their private fields or not at all

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: medium
- Kind: missing capability
- Feature: `core::reflect` (and every serializer built on it)
- Checked: ran

**Evidence**

`reflbox/src/main.ebe`:

```ebe
use core::json;

#[reflect]
struct Tree { value: i32, left: Option<Box<Tree>>, right: Option<Box<Tree>> }

fn main() {
    let t = Tree { value: 1, left: None, right: None };
    println("{}", json::to_string(&t).unwrap());
}
```

`ebe run`:

```text
error: `#[reflect]` type `Tree` has a field that cannot be described: `left` holds a `Box`, which is not marked `#[reflect]`
 --> src/main.ebe:4:8
(the same for `right`)
```

`reflcoll/src/main.ebe` (a struct with `q: Deque<i32>, s: SortedSet<i32>,
m: SortedMap<String, i32>, h: Heap<i32>, b: Box<i32>`) gives the same error for `b`, `m`
and `s`; `Deque` and `Heap` are accepted.

`setjson/src/main.ebe`:

```ebe
use core::{json, ron, msgpack, toml};

#[reflect]
struct Tags { tags: Set<i32> }

fn main() {
    let mut tags: Set<i32> = Set::new();
    tags.insert(1);
    tags.insert(3);
    let t = Tags { tags: tags };
    println("{}", json::to_string(&t).unwrap());
    println("{}", ron::to_string(&t).unwrap());
    println("{:?}", toml::to_string(&t));
    println("{:?}", msgpack::to_vec(&t).map(|b| b.len()));
    println("{:?}", json::from_str::<Tags>("{\"tags\":[1,3]}").err().map(|e| format("{}", e)));
}
```

```text
{"tags":{"map":{"1":null,"3":null}}}
(tags:(map:{1:(),3:()}))
Err(`()` has no TOML form)
Ok(7)
Some("expected `{` at byte 8")
```

`dequejson/src/main.ebe` (a struct with one `Deque<i32>` field, written with
`json::to_string(..).unwrap()`):

```text
panic at src/main.ebe:11: called `Result::unwrap()` on an `Err` value: a `*i32` cannot be written as JSON
```

So a recursive type built with `Box` (the only way to build one, apart from `Vec`) cannot
be serialized or inspected at all; a `Set` is written as the private `map` field of its
implementation, which no other program would read and which TOML cannot write; a `Deque`
or `Heap` compiles as a field and then fails when the program runs. `reflection.md` lists
what can always be described ("`String`, `Vec`, `Map`, `Option` and `Result`") and is
silent about the rest.

**Expected**

`Box<T>` is described as `T` (serde's behaviour); `Set`, `SortedSet`, `Deque` and `Heap`
are lists; `SortedMap` is a map. A container that cannot be described is rejected at
compile time like `Box` is today, never accepted and then failed at run time.

**Suggested direction**

Give the compiler's reflection the same special cases it has for `Vec` and `Map`
(`Kind::List`, `Kind::Map`) for these core types, and make `Box<T>` transparent. Until
then, stop marking `Deque`/`Heap`/`Set` in a way that exposes their fields.

**Acceptance criteria**

- `reflbox` prints `{"value":1,"left":null,"right":null}` and a three-level tree round-trips through JSON, RON, TOML and MessagePack.
- `setjson` prints `{"tags":[1,3]}` (sorted) and reads it back; RON writes `[1,3]`; TOML writes an array.
- `Deque`, `Heap`, `SortedSet` round-trip as arrays and `SortedMap` as a map in all formats.
- `reflection.md` lists the containers that are described.

**Size**: M

**Related**: CORE-006

### CORE-008: JSON writes an `f32` with the digits of the `f64` it widens to

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: docs mismatch
- Feature: `core::json` writing
- Checked: ran

**Evidence**

`jsonf32/src/main.ebe`:

```ebe
use core::{json, ron};

#[reflect]
struct P { x: f32, y: f64 }

fn main() {
    let p = P { x: 0.1, y: 0.1 };
    println("{}", json::to_string(&p).unwrap());
    println("{}", ron::to_string(&p).unwrap());
    println("{}", p.x);
}
```

```text
{"x":0.10000000149011612,"y":0.1}
(x:0.1,y:0.1)
0.1
```

`docs/language/reflection.md` says of JSON: "A float is written with the fewest digits
that read back as exactly the same number." RON and `{}` do that for an `f32`; JSON
writes 17 digits. The value survives a round trip, so nothing is lost, but files grow and
look wrong (a `Vec<f32>` of positions more than doubles in size).

**Expected**

`{"x":0.1,"y":0.1}`.

**Suggested direction**

Format an `f32` field with the `f32` shortest form, as `core::ron` does.

**Acceptance criteria**

- The program prints `{"x":0.1,"y":0.1}`.
- For 10,000 random `f32` values, the JSON text read back as `f32` has the same bits and at most 9 significant digits.

**Size**: S

**Related**: none

### CORE-009: `#[default]` on a field whose type has no `Default` is only reported when a document omits the field

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: usability
- Feature: `Iterator` adapters, `Range`, `FromIterator`, `Default`/`One`; `core::ron`
- Checked: ran

**Evidence**

`deftuple/src/main.ebe`:

```ebe
use core::ron;

#[reflect]
struct P { name: String, #[default] pos: (i32, f32) }

fn main() {
    println("{:?}", ron::from_str::<P>("(name: \"a\", pos: (1, 2.0))"));
    match ron::from_str::<P>("(name: \"a\")") {
        Ok(p) => println("{:?}", p),
        Err(e) => println("error: {}", e),
    }
}
```

`ebe run` (no compile-time diagnostic):

```text
Ok(P { name: "a", pos: (1, 2.0) })
error: field `pos` is `#[default]`, but `(i32, f32)` does not implement `Default` at line 1, column 1
```

Two things combine: tuples (and arrays) of `Default` types have no `Default`, which is
surprising, and the mistake is found only on the first input that leaves the field out,
which may be long after the program shipped. Everything needed to reject it is known when
the struct is compiled. The position reported (line 1, column 1) is also not where the
problem is.

**Expected**

Either `(i32, f32)::default()` exists, or `#[default]` on such a field is a compile error
at the attribute.

**Suggested direction**

Check a bare `#[default]` against the field type's `Default` impl where `#[reflect]` is
processed; consider implementing `Default` for tuples and arrays of `Default` types.

**Acceptance criteria**

- The struct above either fails to compile with a message at `#[default]`, or the second read gives `pos: (0, 0.0)`.
- The same holds for `core::json`, `core::toml`, `core::csv` and `core::msgpack`, which share the attribute.

**Size**: S

**Related**: none

### CORE-010: The debug allocator misses a write after free unless 32 MiB are freed afterwards

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: bug
- Feature: Debug allocator API
- Checked: ran

**Evidence**

`waf/src/main.ebe`:

```ebe
use core;

fn main(args: Vec<String>) {
    let megabytes = args[1].as_str().parse_uint().unwrap();
    let p = unchecked { core::alloc::<u8>(10) };
    unchecked {
        core::dealloc(p);
        *p = 1; // write after free
    }
    // free `megabytes` MiB afterwards, so the block may leave the quarantine
    for _i in 0..megabytes {
        let v: Vec<u8> = Vec::with_capacity(1 << 20);
        println("{}", v.capacity());
    }
    println("done");
}
```

`ebe build`, then `.ebe/build/waf 1; echo "[exit $?]"` and `.ebe/build/waf 40; ...`:

```text
1048576
done
[exit 0]
```

```text
1048576        (10 lines shown, the report follows on stderr)
...
[exit 134]
```

With 1 MiB freed after the bad write the program ends normally with no report; with
40 MiB it is stopped. `core/mem_debug.ebe:8` and `:15` explain why: freed blocks wait in a
32 MiB quarantine and a write is "found when it leaves the quarantine". Nothing checks the
blocks still in the quarantine when `main` returns, although the leak report runs then.
`skills/ebe/SKILL.md` states without this condition that development builds stop "on ...
a write after free". Most small programs and most tests never free 32 MiB, so for them the
check does not exist.

**Expected**

A write after free is reported at the latest when the program (or a test) ends.

**Suggested direction**

When `main` returns (where the leak report runs) and at the end of each test, verify the
`0xDD` fill of every block still in the quarantine.

**Acceptance criteria**

- `.ebe/build/waf 1` ends with the "written after it was freed" report and a failing status.
- A `#[test]` that writes after free fails.
- The cost at exit is bounded by the quarantine size (32 MiB to scan).

**Size**: S

**Related**: none

### CORE-011: `DateTime::format` prints unsupported strftime codes literally

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: missing capability
- Feature: `core::time` formatting and parsing
- Checked: ran

**Evidence**

`strf/src/main.ebe`:

```ebe
use core::time::DateTime;

fn main() {
    let dt = DateTime::parse_rfc3339("2026-03-05T07:08:09+05:30").unwrap();
    println("{}", dt.format("%Y-%m-%d %H:%M | %D | %R | %u %w | %U %W %V %G | %C | %P | %c | %x %X | [%n] [%t] | %Q"));
}
```

```text
2026-03-05 07:08 | %D | %R | %u %w | %U %W %V %G | %C | %P | %c | %x %X | [%n] [%t] | %Q
```

`docs/language/core-library.md` says "`format` takes strftime's codes (`%Y`, `%m`, `%d`,
`%H`, `%M`, `%S`, `%3f`, `%z`, `%A`, `%B`, `%j`, `%F`, `%T` and more)". The ones that work
are `%Y %y %m %d %e %H %I %M %S %f %3f %6f %9f %z %:z %Z %A %a %B %b %j %p %s %F %T %%`.
Standard codes for the ISO week (`%V`, `%G`), the weekday number (`%u`, `%w`), the week of
the year (`%U`, `%W`), `%D`, `%R`, `%C`, `%c`, `%x`, `%X`, `%n` and `%t` come out as
written, with no error, so a log line or file name silently contains `%V`.
(`core/time/date.ebe:455`, the `match` on the code; the fall-through arm copies the two
characters.)

**Expected**

The ISO week and weekday-number codes at least, and a documented list of what is
supported. An unknown code should not look like success.

**Suggested direction**

Add `%u %w %V %G %U %W %D %R %C %n %t`; list the full set in the doc comment of `format`;
consider a `try_format` that returns an error for an unknown code.

**Acceptance criteria**

- The program prints `2026-03-05 07:08 | 03/05/26 | 07:08 | 4 4 | 09 09 10 2026 | 20 | ...` for the codes that are added.
- The doc comment of `DateTime::format` lists every code.
- A test compares the output for each code with a fixed date.

**Size**: S

**Related**: CORE-019

### CORE-012: `Rng::range_f64` and `range_f32` do not validate their bounds and can return a value outside them

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: bug
- Feature: `core::rand` (`Rng`)
- Checked: ran

**Evidence**

`rngf/src/main.ebe`:

```ebe
use core::rand::Rng;

fn main() {
    let mut r = Rng::new(1);
    println("{}", r.range_f64(-1e308, 1e308));
    println("{}", r.range_f64(5.0, 1.0));
    println("{}", r.range_f32(0.0, f32::INFINITY));
}
```

```text
inf
2.0168729709491955
0.0
```

The first result is outside the range (`high - low` overflows, `core/rand/rand.ebe:152`);
the second accepts `low > high` silently although the integer `range` panics with
"`Rng::range` needs `low < high`"; the third always gives `low`.

**Expected**

A finite value in `low..high`, and a panic like the integer methods' for `low >= high`
or bounds that are not finite.

**Suggested direction**

Assert `low < high` and finiteness; compute `low * (1 - t) + high * t` when the width
overflows.

**Acceptance criteria**

- `range_f64(-1e308, 1e308)` returns finite values inside the range over a million draws.
- `range_f64(5.0, 1.0)` and an infinite bound panic with a message naming the bounds.

**Size**: S

**Related**: none

### CORE-013: The MessagePack example in `reflection.md` states the wrong size

- Status: fixed. Checked at 6415328d on 2026-12-22. The example, now in `data-formats.md`, states 10 bytes.
- Severity: low
- Kind: docs mismatch
- Feature: Docs: `docs/language/reflection.md`
- Checked: ran

**Evidence**

`core1/doc6/src/main.ebe` is the `fn main` example of the MessagePack section of
`docs/language/reflection.md`, unchanged. The page says:

```ebe
    println("{} bytes", old.len());                       // 8 bytes
```

`ebe run` prints:

```text
10 bytes
Zacisze ""
```

`HeaderV1 { version: 1, label: "Zacisze" }` is a 2-element array (1 byte), the integer 1
(1 byte) and a 7-byte string with its 1-byte head: 10 bytes. The other six runnable
examples of the page print exactly what their comments say.

**Expected**

The comment says `// 10 bytes`.

**Suggested direction**

Fix the comment; the doc-example runner could compare `// value` comments in guide pages
as it does in doc comments.

**Acceptance criteria**

- The page says 10 bytes.

**Size**: S

**Related**: none

### CORE-014: `sum()` does not accept the items of `iter()`, and `flatten()` does not accept `Vec` items

- Status: partly fixed. Checked at 6415328d on 2026-12-22. `sum` and `product` accept references. `flatten()` over `Vec` items still fails, and the error gives no rewrite.
- Severity: low
- Kind: usability
- Feature: `Iterator` adapters, `Range`, `FromIterator`, `Default`/`One`
- Checked: ran

**Evidence**

`sumrefs/src/main.ebe`:

```ebe
fn main() {
    let v: Vec<i32> = (1..4).collect();
    let total: i32 = v.iter().sum();
    let nested: Vec<Vec<i32>> = Vec::new();
    let flat: Vec<i32> = nested.into_iter().flatten().collect();
    println("{} {}", total, flat.len());
}
```

`ebe run`:

```text
error: `&i32` does not implement `Add<&i32>`, which `sum` asks of `Self::Item`
 --> src/main.ebe:3:22
error: `&i32` does not implement `Zero`, which `sum` asks of `Self::Item`
error: mismatched types: expected `i32`, found `&i32`
error: `Flattened<VecIntoIter<Vec<i32>>, Vec<i32>>` does not implement `Iterator`: `Vec<i32>` does not implement `Iterator`
 --> src/main.ebe:5:26
error: `Vec<i32>` does not implement `FromIterator<Vec<i32>::Item>`, which `collect` asks of `C`
```

The two most common uses of these adapters (`numbers.iter().sum()`, flattening a list of
lists) need a workaround: `.map(|x| *x).sum()` and `.map(|v| v.into_iter()).flatten()`
(or `flat_map`). The guide's wording is accurate ("its items are numbers", "items of
iterators that are themselves the items"), and the messages are clear, but none suggests
the fix. `product`, `min`/`max` on references are fine.

**Expected**

`v.iter().sum()` gives `6`; `flatten` accepts anything that can be iterated.

**Suggested direction**

A `copied()` adapter plus a hint in the diagnostic, or `Sum` over references to numbers;
an `IntoIterator`-like trait that `flatten` and `flat_map` accept (`Vec`, `Option`,
arrays).

**Acceptance criteria**

- The program above compiles and prints `6 0`, or the two errors each carry a note with the rewrite.

**Size**: M

**Related**: none

### CORE-015: `parse_float` accepts C-only notations and `parse_uint` rejects a leading `+` that `parse_int` accepts

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes. The 60,039-line corpus is not in the repository and was not run.
- Severity: low
- Kind: usability
- Feature: Float printing and `parse_float`; Integer parsing and methods
- Checked: ran

**Evidence**

`parsef/src/main.ebe`:

```ebe
fn main() {
    println("{:?} {:?} {:?} {:?}", "0x1p3".parse_float(), "0X.8".parse_float(), "nan(123)".parse_float(), "infinity".parse_float());
    println("{:?} {:?} {:?}", "+5".parse_int(), "+5".parse_uint(), "-".parse_int());
}
```

```text
Ok(8.0) Ok(0.5) Ok(NaN) Ok(inf)
Ok(5) Err(invalid digit found in the text) Err(cannot parse an integer from empty text)
```

`parse_float` is `strtod_l` in the C locale (`core/str.ebe:462`; the doc comment says "in
the notation the C locale accepts"), so hexadecimal floats and `nan(...)` are numbers, and
the accepted set is whatever the platform's C library takes (`_strtod_l` on Windows). A
validator written with `parse_float` lets `0x1p3` through; `json` and `ron` are not
affected (they scan their own grammar first). Each call also copies the text into a new
`String` to add the terminating zero. Separately, `"+5"` is an integer for `parse_int` and
an error for `parse_uint`, and `"-"` is reported as empty text.

**Expected**

A decimal grammar defined by Ebe (`[+-]digits[.digits][e[+-]digits]`, `inf`, `nan`), the
same on every platform; `parse_uint("+5") == Ok(5)`; `"-"` is an invalid digit.

**Suggested direction**

Check the text against the decimal grammar before calling `strtod_l` (and use a stack
buffer for short inputs); accept `+` in `parse_uint_radix`.

**Acceptance criteria**

- `"0x1p3".parse_float()` and `"nan(123)".parse_float()` are `Err`.
- The 60,039-line corpus of `core1/data/floats.txt` still parses to the same bits.
- `"+5".parse_uint()` is `Ok(5)`; `"-".parse_int()` reports an invalid digit.

**Size**: S

**Related**: none

### CORE-016: Small inconsistencies in number handling across modules (`math::min` and NaN, out-of-range floats in CSV and MessagePack)

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: usability
- Feature: `core::math` (free functions); `core::msgpack`; `core::csv` reader
- Checked: ran

**Evidence**

From `core1/math1` (output in `core1/data/math_dev.txt`, lines `min`/`mmin`): for
`x = 0.0`, `y = NaN` (printed as bit patterns), `x.min(y)` is `0.0` and
`core::math::min(x, y)` is `NaN` (line 113 `min 0 7ff8000000000000 0` against line 117
`mmin 0 7ff8000000000000 7ff8000000000000`). `core::math` is 17 free
functions that repeat methods of `f64`, with one test
(`core/math/math_test.ebe`, 8 lines), so the two spellings should not differ.

From `core1/mp1`: reading the `f64` 8.98e307 into an `f32` gives `Ok(inf)`:

```ebe
    let big: [u8; 9] = [0xcb, 0x7f, 0xe0, 0, 0, 0, 0, 0, 0];
    println("{:?} {:?}", msgpack::from_slice::<f32>(big.as_slice()), msgpack::from_slice::<i32>(big.as_slice()));
```

```text
Ok(inf) Err(expected `i32`, found a float)
```

From `core1/csv1`: a cell `1e400` read into an `f64` field gives `inf`
(`... w: inf ...`), while `core::json` and `core::ron` refuse the same number with "the
number does not fit in a `f64`" (`core1/json2`, `core1/ron1`).

**Expected**

One rule in all five readers (refuse a finite number that overflows the destination, as
JSON and RON do and as `reflection.md` documents for JSON), and `math::min/max` equal to
the methods.

**Suggested direction**

Define `math::min/max` as calls of the methods; share the "fits the destination float"
check between the serializers.

**Acceptance criteria**

- `core::math::min(0.0, f64::NAN) == 0.0`, as `0.0.min(f64::NAN)`.
- CSV `1e400` into `f64` and MessagePack 8.98e307 into `f32` are errors that name the type.

**Size**: S

**Related**: none

### CORE-017: Typed TOML errors have no line or column

- Status: fixed on 2026-12-23. The reproduction was run again and passes. A `Table` keeps no positions, so `toml::from_value` still reports none.
- Severity: low
- Kind: usability
- Feature: `core::toml` typed reading/writing and attributes
- Checked: ran

**Evidence**

`tomlline/src/main.ebe`:

```ebe
use core::toml;

#[reflect]
struct Cfg { name: String, port: u16 }

fn main() {
    println("{}", toml::from_str::<Cfg>("name = \"a\"\n\n\nport = \"80\"\n").err().unwrap());
    println("{}", toml::from_str::<Cfg>("name = \"a\"\n\n\nport = 70000\n").err().unwrap());
    println("{}", toml::from_str::<Cfg>("name = \"a\"\n\n\nport = \n").err().unwrap());
}
```

```text
port: expected `u16`, found a string
port: the number does not fit in a `u16`
expected a value at line 4, column 8
```

`core-library.md` describes `toml::Error` as "(with the `line` and `column`)". That holds
for syntax errors only. A wrong type or a number out of range, the usual mistakes in a
configuration file, come with the key path and `line == 0`, because the text is parsed
into a `Table` first and the positions are dropped. The path is useful (`effects[0]: ...`),
so this is a gap and not a failure; `ron` reports line and column for the same mistakes.

**Expected**

`port: expected `u16`, found a string at line 4, column 8`.

**Suggested direction**

Keep the position of each value in the parsed tree (a span beside each `Entry`) and attach
it when mapping to a type fails.

**Acceptance criteria**

- The first two lines above end with `at line 4, column 8`.
- `toml::Error.line` is non-zero for every error from `toml::from_str`.

**Size**: M

**Related**: CORE-006

### CORE-018: `json::read_into` leaves the target half updated when the text is malformed

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes. `ron::read_into` and `toml::read_into` were run too.
- Severity: low
- Kind: usability
- Feature: `core::json` reading
- Checked: ran

**Evidence**

From `attr1/src/main.ebe` (the relevant part; `WithDefault` is
`#[reflect] struct WithDefault { a: i32, b: String }`):

```ebe
    let mut target = WithDefault { a: 1, b: String::from("keep") };
    let misfit = json::read_into("{\"a\": \"wrong\", \"b\": \"new\", \"zzz\": 1}", reflect::of_mut(&mut target));
    println("{:?} {:?}", target, misfit);
    println("{:?}", json::read_into("{\"a\": 5, ", reflect::of_mut(&mut target)).err().map(|e| format("{}", e)));
    println("{:?}", target);
```

```text
WithDefault { a: 1, b: "new" } Ok(["a: expected a number at byte 6"])
Some("expected a string at byte 9")
WithDefault { a: 5, b: "new" }
```

The first call behaves as documented (a member that does not fit is left alone and
listed). The second returns `Err` for truncated text, but `a` has already been changed to
5. `reflection.md` says of `json::write` that an error "leaves the original contents ...
intact"; for `read_into` it says nothing, and the function is used by `core::hot` to carry
state across rebuilds, where a half-applied state is the worst outcome.

**Expected**

Either the target is unchanged when `read_into` returns `Err`, or the documentation says
that members before the error have been applied.

**Suggested direction**

Validate the syntax of the whole text first (the skipping scanner already exists), then
apply.

**Acceptance criteria**

- After the second call above, `target.a` is still 1; or the doc comment of `read_into` in `core/json/json.ebe` and `reflection.md` state the partial update.
- The same for `ron::read_into` and `toml::read_into`.

**Size**: S

**Related**: none

### CORE-019: `Duration` saturates at about 584 years and `Date::from_days` prints nonsense years for large inputs

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: usability
- Feature: `core::time` formatting and parsing
- Checked: ran

**Evidence**

From `core1/time1` (`ebe run`), the relevant lines of source and output:

```ebe
    println("{} {}", Date::from_days(i64::MAX / 2), Date::from_days(-1000000000000));
    println("{} {} {} {} {}", Duration::from_millis(1500), Duration::from_nanos(1), Duration::zero(), Duration::from_secs(90061), Duration::max());
    println("{} {} {}", Duration::from_secs_f64(1e30), Duration::from_secs(1) - Duration::from_secs(5), Duration::max() + Duration::max());
```

```text
+1132267967-04-14 +1557062259-01-05
1.5s 1ns 0ns 90061s 18446744073.709551615s
18446744073.709551615s 0ns 18446744073.709551615s
```

A `Duration` is a `u64` of nanoseconds, so its maximum is 18,446,744,073 seconds (584
years) and anything longer becomes exactly that with no sign of it: `from_secs(u64::MAX)`,
the difference of two far-apart `SystemTime`s, `from_secs_f64(1e30)`. The table in
`core-library.md` says "arithmetic stops at zero" but not that it stops at the top.
`Date::from_days` with a day count beyond what an `i32` year holds wraps to an unrelated
year (a negative count prints a positive year) where `Date::new` would return `None`.
Also seen in the same probe: `parse_rfc3339` accepts the offset `+25:00` and rejects a
leap second (`23:59:60`), and `Date::parse`/`parse_rfc3339` return `Option`, so a caller
cannot say why a date was refused.

**Expected**

Documented limits, and constructors that refuse values outside them (`Date::from_days`
returning `Option` or clamping, with a doc line).

**Suggested direction**

Document the 584-year ceiling on `Duration`; make `Date::from_days` checked; bound RFC 3339
offsets to 23:59.

**Acceptance criteria**

- `Duration`'s doc comment and the guide state the maximum and that arithmetic saturates there.
- `Date::from_days(i64::MAX / 2)` does not print a wrapped year.
- `DateTime::parse_rfc3339("2026-11-30T10:11:00+25:00")` is `None`.

**Size**: S

**Related**: CORE-011

### CORE-101: `http::Server` stops answering while idle connections occupy its threads, and a slow request is never cut off
- Status: fixed. Checked at 6415328d on 2026-12-22. Tests `connections_that_send_nothing_take_no_thread`, `a_request_that_takes_too_long_to_arrive_is_closed` and `a_server_has_room_for_so_many_connections` pass.
- Severity: high
- Kind: bug
- Feature: `http::Server`, `serve_connection`
- Checked: ran

**Evidence**

`r-http-stall/src/main.ebe` (the documentation's server, 4 threads):

```ebe
use core::http::{Response, Server};

fn main() {
    let server = Server::bind("127.0.0.1", 18451).unwrap();
    let _ = server.serve(4, |_request| Response::text(200, "hello\n"));
}
```

`r-http-stall/stall.py` (client side; any TCP client does the same):

```python
import socket, subprocess, time
PORT = 18451
def curl():
    t = time.time()
    r = subprocess.run(["curl", "-s", "-m", "8", "-o", "/dev/null", "-w", "%{http_code}", "http://127.0.0.1:%d/" % PORT], capture_output=True, text=True)
    return "status %s, curl exit %d, %.1f s" % (r.stdout, r.returncode, time.time() - t)
print("no idle connections:      ", curl())
idle = [socket.create_connection(("127.0.0.1", PORT)) for _ in range(4)]   # connect, send nothing
time.sleep(0.2)
print("4 idle connections open:  ", curl())
for s in idle: s.close()
time.sleep(0.3)
print("idle connections closed:  ", curl())
# one header line every 2 s: each read is within the 30 s timeout, so the request is never cut off
s = socket.create_connection(("127.0.0.1", PORT)); t = time.time()
s.sendall(b"GET / HTTP/1.1\r\nHost: x\r\n")
for i in range(20):
    s.sendall(b"X-%d: y\r\n" % i); time.sleep(2)
s.sendall(b"\r\n")
print("request head sent over %.0f s:" % (time.time() - t), s.recv(100)[:15])
```

Commands (Cranelift dev build): `ebe build`, `./.ebe/build/r-http-stall &`, `python3 stall.py`,
then kill the server. Output:

```text
no idle connections:       status 200, curl exit 0, 0.0 s
4 idle connections open:   status 000, curl exit 28, 8.0 s
idle connections closed:   status 200, curl exit 0, 0.0 s
request head sent over 40 s: b'HTTP/1.1 200 OK'
```

With as many open-but-silent connections as the server has threads, a normal request gets no
answer (curl gave up after its 8 s limit; the server's own limit is 30 s per connection, and
the idle clients can simply reconnect). Browsers and HTTP libraries keep several idle
keep-alive connections open as a matter of course, so this happens without an attacker.
The last line shows the second half: a request whose head arrives one line every 2 s is
served after 40 s, because the 30 s `timeout` is applied to each read and not to the request.

Cause: `core/http/server.ebe:71` (`Server::serve`) hands every accepted connection to
`pool.run_with` (line 89), and the job runs `serve_connection` until the connection closes,
so a pool thread belongs to one connection for its whole life, including the time between
requests. The queue of accepted connections behind the pool is unbounded. The only time
limit is `stream.set_timeout(timeout)` (line 91), a per-read socket timeout.

**Expected**

A server with N threads keeps answering new requests while other connections sit idle, and a request that does not arrive within a stated time is dropped.

**Suggested direction**

Do not hold a worker for an idle connection: wait for the next request of kept connections with the `Poller` on the accepting thread and hand a connection to the pool only when it is readable; or, as a smaller step, use a short idle timeout between requests (separate from the read timeout inside a request), close kept connections when the queue is not empty, and add a deadline for a whole request head and body. Document the model and the limits either way.

**Acceptance criteria**

- With `serve(4, ..)` and 100 idle connections open, a new request is answered in under a second.
- A request head that takes longer than a configurable deadline in total is closed (408 or plain close), however its bytes are spaced.
- The number of connections waiting for a thread is bounded or the excess is refused.
- A test covers the idle-connection case.

**Size**: L

**Related**: CORE-111

### CORE-102: HTTP header values with line breaks are written as they are: response splitting in the server, header injection in the client
- Status: fixed. Checked at 6415328d on 2026-12-22. Tests `a_response_whose_headers_would_split_it_is_not_sent` and `a_request_whose_headers_would_split_it_is_not_sent` pass.
- Severity: high
- Kind: bug
- Feature: `http::Server`, `http::Client` (`Headers`, `Response::header`, `Request::header`)
- Checked: ran

**Evidence**

`r-http-inject/src/main.ebe` (server and client in one program, loopback only):

```ebe
use core::{http, thread};
use core::http::{Client, Request, Response, Server};
use core::io::{Read, Write};
use core::net::TcpStream;

fn main() -> Result<(), http::Error> {
    let server = Server::bind("127.0.0.1", 0)?;
    let port = server.port();
    thread::spawn_with(server, |server| {
        let _ = server.serve(4, |request| {
            if request.path() == "/hop" {
                let n = request.url.query_value("n").unwrap().as_str().parse_uint().unwrap();
                let next = if n > 1 { format("/hop?n={}", n - 1) } else { String::from("/end") };
                return Response::redirect(302, next.as_str());
            }
            if request.path() == "/headers" {
                let mut seen = String::new();
                for header in request.headers.iter() { seen.push_str(format("{}: {}\n", header.name, header.value).as_str()); }
                return Response::text(200, seen.as_str());
            }
            // a value that came from the request, put into a response header as it is
            let name = request.url.query_value("name").unwrap_or(String::from("you"));
            Response::text(200, "hello\n").header("X-Greeted", name.as_str())
        });
    }).detach();

    // 1. the server writes a header value with a line break in it as two header lines
    let mut raw = TcpStream::connect("127.0.0.1", port)?;
    raw.write_all("GET /?name=a%0d%0aSet-Cookie:%20session=attacker HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n".bytes())?;
    println("--- response of the server:\n{}", raw.read_to_string()?);

    // 2. so does the client
    let client = Client::new();
    let reply = client.send(Request::get(format("http://127.0.0.1:{}/headers", port).as_str())?.header("X-Note", "a\r\nX-Injected: yes"))?;
    println("--- headers the server received from the client:\n{}", reply.text_body()?);

    // 3. redirects: the limit and what the error says
    for hops in [5u64, 6] {
        match client.get(format("http://127.0.0.1:{}/hop?n={}", port, hops).as_str()) {
            Ok(reply) => println("{} redirects: followed, status {}", hops, reply.status),
            Err(e) => println("{} redirects: {}", hops, e),
        }
    }
    Ok(())
}
```

`ebe run` (Cranelift dev build) prints (first two parts; the third belongs to CORE-112):

```text
--- response of the server:
HTTP/1.1 200 OK
Date: Fri, 11 Dec 2026 15:25:44 GMT
Content-Length: 6
Connection: close
Content-Type: text/plain; charset=utf-8
X-Greeted: a
Set-Cookie: session=attacker

hello

--- headers the server received from the client:
Host: 127.0.0.1:55600
User-Agent: ebe
Accept: */*
X-Note: a
X-Injected: yes
```

A value taken from the request (`?name=a%0d%0aSet-Cookie:...`, decoded by `query_value`)
and put in a response header becomes a second header chosen by the requester; with one more
`%0d%0a` it would be a body. The same holds for `Response::redirect(302, location)` with a
location built from input, and for the client's request headers.

Cause: `Headers::write_to` (`core/http/message.ebe:241`) copies `entry.value` between `": "`
and `"\r\n"` unchecked, and nothing on the way in (`Headers::add`/`set`,
`Response::header` at line 429, `Request::header` at line 326) rejects CR, LF or NUL. The
parser on the receiving side does reject such names and values, so only the writing side is
open.

**Expected**

A header name or value that contains CR, LF or NUL never reaches the wire.

**Suggested direction**

Validate where headers are written (`write_to`, used by `write_response` at `core/http/server.ebe:220` and by `request_bytes` at `core/http/client.ebe:405`): fail the write with an error, or check in `Headers::add`/`set` and the `header` builders. Names should be checked against the token grammar the parser already enforces. Apply the same to the request target and the reason phrase.

**Acceptance criteria**

- The program above prints no `Set-Cookie` line and no `X-Injected` line; the server answers 500 (or drops the header) and the client's `send` returns an error.
- Tests cover CR, LF and NUL in names and values on both sides, and in `Response::redirect`.

**Size**: S

**Related**: none

### CORE-103: `fs::copy` of a file onto itself, or onto its hard link, empties the file and reports success
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: high
- Kind: bug
- Feature: `fs::copy`
- Checked: ran

**Evidence**

`r-copy-self/src/main.ebe`:

```ebe
use core::{fs, io};

fn main() -> Result<(), io::Error> {
    fs::write_str("data.txt", "precious contents")?;
    println("copy onto itself: {:?}", fs::copy("data.txt", "data.txt"));
    println("data.txt now holds {:?}", fs::read_to_string("data.txt")?);

    fs::write_str("a.txt", "precious contents")?;
    let _ = fs::remove_file("b.txt");
    fs::hard_link("a.txt", "b.txt")?;
    println("copy onto its hard link: {:?}", fs::copy("a.txt", "b.txt"));
    println("a.txt now holds {:?}", fs::read_to_string("a.txt")?);

    fs::write_str("c.txt", "precious contents")?;
    let _ = fs::remove_file("c-link");
    fs::symlink("c.txt", "c-link")?;
    println("copy onto a symlink to itself: {:?}", fs::copy("c.txt", "c-link"));
    println("c.txt now holds {:?}", fs::read_to_string("c.txt")?);
    Ok(())
}
```

`ebe run` (Cranelift dev build):

```text
copy onto itself: Ok(0)
data.txt now holds ""
copy onto its hard link: Ok(0)
a.txt now holds ""
copy onto a symlink to itself: Ok(0)
c.txt now holds ""
```

Cause: `core/fs/fs.ebe:1147`: the source is opened, then the destination is opened with
`truncate(true)` (line 1153), which empties the source when both are the same file, and
`io::copy` then copies nothing. The contents are gone and the call returns
`Ok(0)`. Rated high rather than critical because it takes a caller that passes the same file
twice (a backup or sync tool whose two paths collide does), and because some other standard
libraries share the flaw; `cp` refuses.

**Expected**

`copy` leaves the file as it was: either `Ok(len)` or an error of kind `InvalidInput` ("are the same file").

**Suggested direction**

After opening the source, `stat` the destination path if it exists and compare device and inode with the source's (`Metadata` already carries the inode); on Windows compare the file index of the two handles. Only then open with `truncate`.

**Acceptance criteria**

- The program above prints the original contents twice.
- A test covers same path, hard link and symlink to the source.

**Size**: S

**Related**: none

### CORE-104: `fs::write_atomic` replaces the target's permissions with 0600 and turns a symlink into a regular file
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: medium
- Kind: bug
- Feature: `fs::write_atomic`
- Checked: ran

**Evidence**

`r-atomic/src/main.ebe`:

```ebe
use core::{fs, io};
use core::fs::Permissions;

fn main() -> Result<(), io::Error> {
    fs::write_str("script.sh", "#!/bin/sh\necho one\n")?;
    fs::set_permissions("script.sh", Permissions::from_mode(0o755))?;
    println("before: {}", fs::metadata("script.sh")?.permissions());
    fs::write_atomic("script.sh", "#!/bin/sh\necho two\n".bytes())?;
    println("after write_atomic: {}", fs::metadata("script.sh")?.permissions());
    fs::write_atomic("fresh.txt", "x".bytes())?;
    println("new file via write_atomic: {}", fs::metadata("fresh.txt")?.permissions());
    fs::write_str("plain.txt", "x")?;
    println("new file via write_str:    {}", fs::metadata("plain.txt")?.permissions());
    // through a symlink: is the link replaced by a regular file?
    fs::write_str("real.txt", "old")?;
    fs::symlink("real.txt", "link.txt")?;
    fs::write_atomic("link.txt", "new".bytes())?;
    println("link still a link: {:?}; real.txt = {:?}", fs::symlink_metadata("link.txt")?.file_type(), fs::read_to_string("real.txt")?);
    Ok(())
}
```

`ebe run` (Cranelift dev build):

```text
before: rwxr-xr-x
after write_atomic: rw-------
new file via write_atomic: rw-------
new file via write_str:    rw-r--r--
link still a link: File; real.txt = "old"
```

A script loses its execute bit, a file other users or a web server read becomes unreadable
to them, a new file ignores the umask, and a symlinked config file (a common dotfiles
set-up) is replaced by a regular file while the real file keeps the old contents. None of
this is in the documentation, which says only that a reader sees the old contents or the new.

Cause: `core/fs/fs.ebe:575`: the data is written to a `TempFile` (made with permissions for
its owner only, `core/fs/temp.ebe:135`) and `persist` renames it over the target. Nothing
copies the target's mode, and the rename replaces a link rather than what it points at. The
file is also not synced before the rename, so after a crash the new name can hold an empty
file.

**Expected**

The file at `path` keeps its permissions when it exists and gets the usual `0666 & ~umask` when it does not; a symlink at `path` keeps pointing at the (rewritten) file, or the behaviour is documented.

**Suggested direction**

Before the rename: if the target exists, `fchmod` the temporary file to the target's mode (and resolve a symlink target with `canonicalize` so the rename lands on the real file); otherwise apply the umask default. Call `sync_all` before `persist`, or say in the docs that durability is not promised.

**Acceptance criteria**

- The program above prints `rwxr-xr-x` after `write_atomic`, `rw-r--r--` (under umask 022) for a new file, and `Symlink` with `real.txt = "new"`.
- Tests cover existing mode, new file and symlink target.

**Size**: S

**Related**: none

### CORE-105: A panic (or `process::exit`) while `RawMode` is alive leaves the user's terminal in raw mode
- Status: fixed. Checked at 6415328d on 2026-12-22. Test `a_program_that_ends_in_raw_mode_puts_the_terminal_back` passes.
- Severity: medium
- Kind: bug
- Feature: `term::RawMode`
- Checked: ran

**Evidence**

`r-raw-panic/src/main.ebe`:

```ebe
use core::io;
use core::term::{Key, Keys, RawMode};

fn main() -> Result<(), io::Error> {
    println("ready");
    let _raw = RawMode::enable()?;
    let mut keys = Keys::new();
    loop {
        match keys.next()? {
            Key::Char('q') => break,
            Key::Char('p') => {
                let empty: Vec<i32> = Vec::new();
                println("{}", empty[3]);            // a bug: panics while the terminal is raw
            }
            key => print("{}\n", key),
        }
    }
    Ok(())
}
```

`r-raw-panic/drive.py` runs a program on a pseudo-terminal, reads what it prints, types the
keys given as its first argument, and compares `stty -a` of the terminal before and after:

```python
import pty, os, sys, time, subprocess, select
keys = sys.argv[1].encode().decode('unicode_escape').encode('latin1')
m, s = pty.openpty()
before = subprocess.run(['stty','-a'], stdin=s, capture_output=True, text=True).stdout.replace('-pendin','pendin')
p = subprocess.Popen(sys.argv[2:], stdin=s, stdout=s, stderr=s)
out0=b''
end=time.time()+1
while time.time()<end:
    r,_,_=select.select([m],[],[],0.1)
    if r: out0+=os.read(m,4096)
print('pre',out0)
os.write(m, keys)
out = b''
end = time.time()+5
while time.time() < end and p.poll() is None:
    r,_,_ = select.select([m],[],[],0.1)
    if r: out += os.read(m, 4096)
r,_,_ = select.select([m],[],[],0.3)
if r: out += os.read(m, 65536)
print("rc", p.poll(), "out", out)
after = subprocess.run(['stty','-a'], stdin=s, capture_output=True, text=True).stdout.replace('-pendin','pendin')
print("restored:", before == after)
if before != after:
    import difflib
    print('changed flags:', ' '.join(l for l in difflib.unified_diff(before.split(), after.split(), lineterm='', n=0) if l[0] in '+-' and l[1] not in '+-'))
if p.poll() is None: p.kill()
```

Commands (Cranelift dev build): `ebe build`, then
`python3 drive.py q ./.ebe/build/r-raw-panic` and `python3 drive.py p ./.ebe/build/r-raw-panic`:

```text
== key q
pre b'ready\r\n'
rc 0 out b''
restored: True
== key p
pre b'ready\r\n'
rc -6 out b'panic at src/main.ebe:13: index out of bounds: the length is 0 but the index is 3\r\nstack backtrace:\r\n   0: main\r\n'
restored: False
changed flags: -icanon -isig -iexten -echo -echoe -icrnl -ixon -imaxbel -brkint +ignbrk
```

After the panic the terminal has lost `icanon`, `isig`, `echo`, `icrnl` and the rest: in a
real shell the user gets a prompt that shows nothing they type and ignores Ctrl-C, until
they type `reset` blind. `process::exit(5)` from inside the loop does the same (checked in
`core2/termp`). Any out-of-bounds index or failed `unwrap` in a full-screen program does
this, and `examples/pick` is such a program.

Cause: the settings are put back only by `impl Drop for RawMode` (`core/term/raw.ebe:153`).
A panic aborts without running destructors (`core/rt.ebe:182`, `panic_str`), and so does
`process::exit`. The doc comment on `RawMode` (line 101) says the settings are put back
"also when the program panics no further than there", which is at best unclear and is not
what happens. `core::set_panic_hook` exists (`core/rt.ebe:243`) but takes a plain function
with no captures, and `RawMode` does not use it.

**Expected**

The terminal is put back when the program ends by a panic or by `process::exit` while a `RawMode` is alive.

**Suggested direction**

Keep the saved settings of the active `RawMode` in a static (fd plus the termios bytes, cleared on drop) and restore from it in the panic path before the abort and in an `atexit` handler, as the stdout buffer is already flushed there. Restoring is one `tcsetattr`, safe to do in both places. Also leave the alternate screen and show the cursor if the program is known to have changed them, or document that it must.

**Acceptance criteria**

- `python3 drive.py p ...` prints `restored: True`.
- The same holds for a program that calls `process::exit` inside the loop.
- The doc comment says what is guaranteed.
- An engine test on a `Pty` covers the panic case.

**Size**: S

**Related**: none

### CORE-106: `cli`: a command with a required positional can never reach its subcommands (the documentation's builder example)
- Status: fixed. Checked at 6415328d on 2026-12-22. Tests `a_subcommand_stands_in_for_required_positionals` and `a_derived_subcommand_beside_positionals` pass.
- Severity: medium
- Kind: bug
- Feature: `cli` derive and builder
- Checked: ran

**Evidence**

`r-cli-sub/src/main.ebe` (the builder example of `docs/language/core-library.md`,
"Command-line arguments", made into a program):

```ebe
use core::cli;
use core::cli::Arg;

fn main(args: Vec<String>) {
    // the builder example of docs/language/core-library.md, "Command-line arguments"
    let cli = cli::Command::new("seek")
        .about("Search files for text")
        .arg(Arg::flag("ignore-case").short('i').help("Match without regard to case"))
        .arg(Arg::option("max-count").short('m').value_name("N").default("100"))
        .arg(Arg::positional("pattern").required())
        .subcommand(cli::Command::new("index").about("Build the index"));
    let found = cli.parse_or_exit(args.as_slice());
    match found.subcommand() {
        Some((name, _)) => println("subcommand {}", name),
        None => println("pattern {:?}", found.value("pattern")),
    }
}
```

After `ebe build` (Cranelift dev build), with `seek` standing for `./.ebe/build/r-cli-sub`:

```text
$ seek --help
Search files for text

Usage: seek [OPTIONS] <PATTERN> [COMMAND]

Commands:
  index                Build the index
...
$ seek index
error: the following required argument was not provided:
  <PATTERN>

Usage: seek [OPTIONS] <PATTERN> [COMMAND]

For more information, try '--help'.
rc=2
$ seek todo index
error: unexpected argument 'index' found

Usage: seek [OPTIONS] <PATTERN> [COMMAND]

For more information, try '--help'.
rc=2
```

The usage line shows `<PATTERN> [COMMAND]`, but written that way `index` is "unexpected",
and written first the parent's required positional is reported missing. No command line
runs `index`. The derived form behaves the same (a `#[positional]` field without a default
next to a `#[subcommand]` field; tried in `core2/clip`).

Cause: `core/cli/cli.ebe:472` recognises a subcommand name only while no positional has been
taken (`next_positional == 0`), which is documented on `Command::subcommand` ("chosen by its
name before any positional argument"), and after the subcommand is parsed the parent's
required arguments are still checked (the `MissingArgument` error near line 524).

**Expected**

Either `seek index` runs the subcommand (a subcommand satisfies or skips the parent's required positionals, as in clap's `subcommand_negates_reqs`), or `seek todo index` does, in line with the usage text; and the example in the docs works.

**Suggested direction**

Decide the grammar and make the three places agree: skip the parent's required-positional check when a subcommand was matched (simplest, and what the docs' example needs), print the usage as `seek [OPTIONS] <PATTERN>` / `seek [OPTIONS] <COMMAND>`, and reject at build time (a panic in `Command::arg`/`subcommand`, or a derive error) combinations that cannot be parsed.

**Acceptance criteria**

- `seek index` prints `subcommand index`; `seek todo` prints `pattern Some("todo")`.
- The usage line no longer advertises an order the parser refuses.
- A test in `core/cli/cli_test.ebe` covers positional plus subcommand, built and derived.

**Size**: S

**Related**: none

### CORE-107: Threads that print while standard output is blocked spin at full CPU
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: performance
- Feature: stdout buffering (`print`, `println`, `io::stdout`)
- Checked: ran

**Evidence**

`r-print-spin/src/main.ebe`:

```ebe
use core::thread;
use core::thread::JoinHandle;

fn main() {
    let mut workers: Vec<JoinHandle<()>> = Vec::new();
    for id in 0..4 {
        workers.push(thread::spawn(|| {
            let mut i = 0;
            while i < 200000 {
                println("thread {} line {} ........................................", id, i);
                i += 1;
            }
        }));
    }
    for worker in workers.into_iter() { worker.join(); }
}
```

After `ebe build` (Cranelift dev build), once with a reader that reads at once and once with
one that waits 6 s first (zsh or bash):

```sh
for s in 0 6; do ( /usr/bin/time -p ./.ebe/build/r-print-spin 2> time.txt ) | ( sleep $s; wc -l ); echo "reader sleeps $s s first:" $(cat time.txt); done
```

```text
  800000
reader sleeps 0 s first: real 2.21 user 6.03 sys 1.35
  800000
reader sleeps 6 s first: real 7.87 user 16.06 sys 6.20
```

Six seconds in which nothing can be written cost about 15 more CPU-seconds: three threads
at 100 % while the fourth sits in `write`. Output is correct (800000 whole lines). The same
happens when output goes to a pager, a slow terminal or `ssh`.

Cause: the lock of the stdout buffer is a spin lock, `out_lock` at `core/rt.ebe:69`
(`while atomic_cas(..) != 0 { sched_yield(); }`), and it is held across the blocking `write`
of `out_drain`.

**Expected**

Threads waiting to print sleep until the lock is free.

**Suggested direction**

Use a real mutex for the buffer (a `pthread_mutex_t`/SRW lock in static storage; the comment in `rt.ebe` explains why the buffer avoids the allocator, which a statically initialised system mutex also does). Keep the panic path able to print when the lock is held by the panicking thread.

**Acceptance criteria**

- With the 6 s reader, user+sys time is within 20 % of the run with the fast reader.
- Panic output still appears when a thread panics while another prints.

**Size**: S

**Related**: CORE-108

### CORE-108: `print`/`println` drop write errors: a program whose output cannot be written exits 0
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: usability
- Feature: stdout buffering (`print`, `println`, `io::stdout`)
- Checked: ran

**Evidence**

`r-println-closed/src/main.ebe`:

```ebe
fn main() {
    let mut i = 0;
    while i < 100000 {
        println("line {}", i);
        i += 1;
    }
    eprintln("wrote 100000 lines without noticing a failure");
}
```

After `ebe build` (Cranelift dev build), with standard output closed (`EBADF` on every
write; a full disk behind a redirect behaves the same way):

```text
$ ./.ebe/build/r-println-closed >&- ; echo "rc=$?"
wrote 100000 lines without noticing a failure
rc=0
```

The same shows with `signal::ignore(Signal::Pipe)` and a reader that goes away
(`prog | head -1`): the program runs on to the end printing into nothing (tried in
`core2/sig`, mode `pipe`).

Cause: `write_whole` (`core/rt.ebe:164`) gives up on an error and returns nothing, and
`out_drain`, `flush_stdout` and the `atexit` flush have no way to report. `io::stdout()`
does return the error from `write`/`flush`, but nothing tells a program that only uses
`println`, and the exit status of `ebe-built-tool > file` is 0 when the file is incomplete.
C behaves like this; Rust panics, Go returns the error.

**Expected**

A failed write to standard output is not silent: at the least the exit status is non-zero when the final flush (or any earlier one) failed, and `BrokenPipe` with the signal ignored ends the loop in some observable way.

**Suggested direction**

Remember the first write error in the buffer's state; at exit, if one was recorded, write a line to standard error and exit with a failure status (as `git` and coreutils do with their close-stdout check). Give programs `core::stdout_failed()` or have `flush_stdout` return a `Result`. Document the choice in `docs/language/basics.md`.

**Acceptance criteria**

- The command above exits non-zero and says why on standard error.
- The docs state what happens when standard output cannot be written.

**Size**: S

**Related**: CORE-107

### CORE-109: `io::Error` prints `failed (error N)` for every system code without an `ErrorKind`
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: usability
- Feature: `io::Error` / `ErrorKind`
- Checked: ran

**Evidence**

`r-errtext/src/main.ebe`:

```ebe
use core::{fs, io};
use core::fs::File;
use core::io::Write;
use core::net::UdpSocket;

fn show<T>(what: str, r: Result<T, io::Error>) {
    match r {
        Ok(_) => println("{}: ok", what),
        Err(e) => println("{}: kind={:?} -> {}", what, e.kind, e),
    }
}

fn main() -> Result<(), io::Error> {
    fs::write_str("file.txt", "x")?;
    let _ = fs::remove_file("loop");
    fs::symlink("loop", "loop")?;
    show("link loop", fs::metadata("loop"));
    show("name too long", File::create("n".repeat(300).as_str()));
    show("write to a file opened for reading", { let mut f = File::open("file.txt")?; f.write_all("x".bytes()) });
    let a = UdpSocket::bind("127.0.0.1", 0)?;
    let big: Vec<u8> = (0..70000usize).map(|i| i as u8).collect();
    show("datagram too large", a.send_to(big.as_slice(), a.local_addr()?));
    let mut files: Vec<File> = Vec::new();
    loop {
        match File::open("file.txt") {
            Ok(f) => files.push(f),
            Err(e) => { println("too many open files: kind={:?} -> {}", e.kind, e); break; }
        }
        if files.len() > 5000 { println("no limit reached"); break; }
    }
    Ok(())
}
```

`ebe build` (Cranelift dev build), then `(ulimit -n 256; ./.ebe/build/r-errtext)`; the long
file name is shortened here:

```text
link loop: kind=Other -> loop: failed (error 62)
name too long: kind=Other -> nnnn...nnnn: failed (error 63)
write to a file opened for reading: kind=Other -> file.txt: failed (error 9)
datagram too large: kind=Other -> 127.0.0.1:50420: failed (error 40)
too many open files: kind=Other -> file.txt: failed (error 24)
```

"Too many open files", "no space left on device", "file name too long", "read-only file
system" and "resource busy" are errors users of real programs see, and a bare number (which
differs between macOS and Linux) is what they get.

Cause: `Error::fmt` (`core/io/error.ebe:192`) prints `ErrorKind::describe()` and, for
`Other`, the code; `ErrorKind::from_code` (line 64) knows about twenty codes.

**Expected**

The message carries the system's text for the code (`loop: too many levels of symbolic links`), and the common cases have a kind to match on.

**Suggested direction**

For `Other`, append `strerror_r(code)` (`FormatMessageW` on Windows) instead of the number, or after it. Consider kinds for `ENOSPC` (`StorageFull`), `EMFILE`/`ENFILE`, `ENAMETOOLONG`, `EROFS`, `ELOOP`, `EBUSY`, `EXDEV` (`CrossesDevices`), which callers do handle.

**Acceptance criteria**

- The program above prints the system's words for all five cases.
- `e.code` and `e.kind` are unchanged for existing kinds.

**Size**: S

**Related**: none

### CORE-110: `Duration::from_secs`, `from_millis`, `from_micros` and `times` wrap around silently
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes. Test `durations_and_instants` covers it.
- Severity: low
- Kind: bug
- Feature: `time::Duration`
- Checked: ran

**Evidence**

`r-duration/src/main.ebe`:

```ebe
use core::time::Duration;

fn main() {
    let thousand_years = Duration::from_secs(1000 * 365 * 86400);
    println("from_secs(1000 years) = {} s", thousand_years.as_secs());
    println("from_millis(u64 max)  = {} s", Duration::from_millis(18446744073709551615).as_secs());
    println("300 years * 4         = {} s", Duration::from_secs(300 * 365 * 86400).times(4).as_secs());
    println("max + 1 s saturates   = {}", Duration::max() + Duration::from_secs(1) == Duration::max());
}
```

`ebe run` (Cranelift dev build):

```text
from_secs(1000 years) = 13089255926 s
from_millis(u64 max)  = 18446744073 s
300 years * 4         = 949711852 s
max + 1 s saturates   = true
```

A thousand years (31536000000 s) comes back as 415 years, and 300 years times 4 as 30
years. A `Duration` is a `u64` of nanoseconds (584 years at most): `+` and `-` saturate on
purpose (`core/time/time.ebe`, `impl Add<Duration> for Duration`), but `from_secs`
(line 172), `from_millis`, `from_micros` and `times` (line 235) multiply with wrapping
arithmetic. Code that builds "practically forever" as `from_secs(u64 max)` happens to land
near the maximum; other large values land anywhere, including near zero, which turns a long
timeout into an immediate one.

**Expected**

Constructors and `times` saturate at `Duration::max()` as the operators do (or the limit is documented and checked constructors exist).

**Suggested direction**

Use `saturating_mul` in the four functions; say in the type's docs that the range is 584 years.

**Acceptance criteria**

- The program prints 18446744073 for all three large values.
- Tests in `core/time/clock_test.ebe` cover overflow of each constructor and `times`.

**Size**: S

**Related**: none

### CORE-111: `http::Server` and `ws::WebSocket` lack what a long-lived service needs: streaming responses, shutdown, upgrade, and sending while receiving
- Status: partly fixed. Checked at 6415328d on 2026-12-22. `stop()` ends `serve`. A `Server` still cannot stream a response or upgrade to a WebSocket, and a `WebSocket` cannot send while it receives.
- Severity: medium
- Kind: missing capability
- Feature: `http::Server`, `serve_connection`; `http::ws`
- Checked: read code only (the API surface), ran (the behaviour of what exists)

**Evidence**

From the public API at `core/http/server.ebe` and `core/http/ws/ws.ebe` (57414ae):

- A handler is `sync |&Request| -> Response` (`Server::serve`, line 71) and `Response.body`
  is a `Vec<u8>` written in one piece by `write_response` (line 207). There is no way to
  stream a response (a large file, server-sent events, a long poll that writes as it goes);
  `write_chunk` exists but a handler has no connection to call it on. Request bodies are
  read whole into memory up to `Limits.body_bytes` before the handler runs.
- `Server::serve` loops until `accept` fails; there is no handle to stop it, no graceful
  shutdown, and it never returns `Ok`.
- A handler cannot take over the connection, so a `Server` cannot serve WebSocket on one of
  its paths although `ws::accept_head` exists for exactly that: the program has to give up
  `Server` and run its own accept loop over `serve_connection`/`read_request_head`.
- `WebSocket::recv` and `send` both take `&mut self` and the type has no `try_clone` or
  split, so a thread blocked in `recv` owns the socket: a server cannot push a message to a
  client until that client sends something (or a read timeout set through `get_ref` fires).
  The chat-style use the docs lead with needs exactly this.
- A panic in a handler ends the whole process (confirmed: `curl /panic` on `core2/httpd`
  killed the server). This is the documented rule for panics, but for a server it means one
  bad request path takes down every connection.

None of this is promised by the docs; it is listed because the question was what a real
program would be missing.

**Expected**

A server API in which a handler can write a body in pieces, the accept loop can be stopped, a request can be upgraded to a WebSocket, and a WebSocket can be written from a thread other than the one reading it.

**Suggested direction**

In order of value: (1) a writer half for `WebSocket` (`try_clone` on the underlying stream plus a mutex around frame writes, so pings answered by `recv` do not interleave with `send`); (2) a `Responder`/`Upgrade` variant of the handler that receives the connection, covering both streaming and `ws::accept_head`; (3) a `ServerHandle::stop()` that closes the listener and lets `serve` return `Ok(())` after running jobs finish.

**Acceptance criteria**

- A documented example streams a response of unknown length from a `Server` handler.
- A documented example serves `GET /ws` as a WebSocket and other paths as HTTP from one `Server`.
- One thread can `recv` while another sends on the same WebSocket, with a test.
- `serve` returns after `stop()` is called from another thread.

**Size**: L

**Related**: CORE-101

### CORE-112: `http::Client`: the redirect error names the wrong number, and there is no overall time limit
- Status: partly fixed. Checked at 6415328d on 2026-12-22. The redirect count and the `ftp:` error are fixed. There is still no time limit for a whole request.
- Severity: low
- Kind: docs mismatch
- Feature: `http::Client`
- Checked: ran

**Evidence**

The third part of the program of CORE-102 (`core2/r-http-inject`, full source there)
follows chains of 5 and 6 redirects with a default `Client`:

```text
5 redirects: followed, status 200
6 redirects: more than 6 redirects
```

The docs say the client "follows up to five redirects" and the default is 5
(`core/http/client.ebe:178`), which is what happens; the error for the sixth is built as
`Error::TooManyRedirects(count + 1)` (line 273) and so says "more than 6".

In `core2/httpc` (client in `src/main.ebe`, a Python test server in `srv.py`, started with
`/usr/bin/python3 srv.py 18434`, then `./.ebe/build/httpc 18434`) a `Client` with
`timeout(Some(1 s))` fetched a 20-byte body sent one byte every 0.3 s:

```text
drip (20 bytes over 6s, 1s timeout): 200 OK len 20 body "dddddddddddddddddddd"
  took 5.77658s
```

`timeout` is the limit for each read, as the docs say ("time limits for connecting and for
each read"); there is no way to bound a whole request, so a slow or hostile server holds a
caller for as long as it likes. Also seen there: a response with `Content-Encoding: gzip` is
returned compressed (the client sends no `Accept-Encoding`, so this only matters for servers
that compress regardless), a non-`http` scheme such as `ftp:` is reported as "ftp needs a
connector that speaks TLS", and a POST sent on a kept connection that the server has closed
fails with "the connection closed before a response" instead of being sent on a new
connection (nothing had been received, so a retry would be safe).

**Expected**

The error says "more than 5 redirects"; a client can be given a deadline for a whole exchange.

**Suggested direction**

Report `self.max_redirects` in the error. Add `Client::deadline(Duration)` (checked between reads, shrinking the socket timeout to what is left). Give unknown schemes their own message. Retry any request once when a reused connection fails before a single response byte arrived.

**Acceptance criteria**

- The 6-redirect case prints "more than 5 redirects".
- With a 1 s deadline the drip request fails with `TimedOut` after about 1 s.
- `ftp://` gives "unsupported scheme".

**Size**: S

**Related**: CORE-102

### CORE-113: A request with a malformed chunk size is dropped without a 400
- Status: fixed. Checked at 6415328d on 2026-12-22. Test `bad_requests_are_answered` passes.
- Severity: low
- Kind: bug
- Feature: `http` parser / `serve_connection`
- Checked: ran

**Evidence**

With the server of `core2/httpd` (`src/main.ebe`; any `Server` will do, the request never
reaches the handler) started as `./.ebe/build/httpd 18431 8`, `python3 raw.py 18431` sends
raw requests and prints the answers. Among them:

```text
## CL + TE -> b'HTTP/1.1 400 Bad Request|...|malformed HTTP: both Transfer-Encoding and Content-Length\n'
## neg CL -> b'HTTP/1.1 400 Bad Request|...|malformed HTTP: `-1` is not a length\n'
## bad chunk -> b''
```

The "bad chunk" request is

```text
POST /echo HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\nabc\r\n0\r\n\r\n
```

Every other protocol error tried is answered with 400, 413 or 431 as the docs say
("Requests that break the protocol ... are answered with 400"); this one closes the
connection with no response. Cause: the chunk parser in `BodyReader` reports the bad size
as an `io::Error` of kind `InvalidData` (`core/http/parse.ebe:392`), `read_body` wraps it as
`Error::Io` (line 474), and
`answer_failure` (`core/http/server.ebe:193`) writes nothing for `Error::Io` (line 197).

**Expected**

`400 Bad Request` with a body that says the chunk size is malformed, then close.

**Suggested direction**

Have `read_body` turn an `io::Error` of kind `InvalidData` from the body reader into `Error::Malformed`, or let `answer_failure` answer 400 for `Io` errors of kind `InvalidData`.

**Acceptance criteria**

- The request above gets a 400.
- A test in `core/http/server_test.ebe` covers a bad chunk size and a chunk without its CRLF.

**Size**: S

**Related**: none

### CORE-114: `core/term`, `core/signal` and `core/app` have no tests of their own
- Status: fixed on 2026-12-23. `core/term`, `core/signal` and `core/app` have tests of their own, and `decode_key` has a case for every `Key` variant. Tests of signals that end a program, and of `resource_dir` in each layout, are in the engine and command line tests. The command line test was run on macOS only, and the others on macOS and Linux. None was run on Windows.
- Severity: low
- Kind: test gap
- Feature: `term`, `signal`, `app`
- Checked: read code only

**Evidence**

Counting `#[test]` functions in `core/<module>/*_test.ebe` at 57414ae: `thread` 26, `net`
20, `http` 15 (+6 for `ws`), `env` 13, `sync` 10, `fs` 9, `process` 9, `time` 8, `io` 7,
`cli` 7, `path` 4, `os` 3, `hot` 3, `shell` 2, `dylib` 2, and none for `term`, `signal` and
`app` (there are no `_test.ebe` files in those directories). The tests that exist are real:
they check values, not that something ran.

`term` and `signal` are covered from the Rust side by `crates/ebe-engine/tests/term.rs` (one
test: a program on a pseudo-terminal) and `crates/ebe-engine/tests/signal.rs` (three). The
pure functions of `term` that need no terminal, `decode_key`, `display_width`, `char_width`,
`wrap`, `pad`, `Style::prefix`, and the `NO_COLOR`/`CLICOLOR_FORCE` rules of
`colors_enabled`, have no table-driven test anywhere, and they are the kind of code
(escape-sequence decoding, East Asian widths) that regresses quietly. `app` is untested
(it worked in `core2/misc`: `project_dirs()` follows `[metadata] id`).

**Expected**

Table tests for the pure parts of `term`, and at least one test of `app` against a fixture `[metadata]`.

**Suggested direction**

Add `core/term/term_test.ebe` with `decode_key` cases for every `Key` variant (including partial sequences and UTF-8), widths for CJK, emoji and combining marks, and `wrap` edge cases; add `core/app/app_test.ebe`.

**Acceptance criteria**

- `ebe test` in the core suites runs tests in `core/term` and `core/app`.
- Each `Key` variant has at least one decode case.

**Size**: S

**Related**: none

## Not covered

- Windows and Linux behaviour of everything here (no remote machines): in particular
  `parse_float` through `_strtod_l`, `core::path` with `\` and drive prefixes, and local
  time offsets. All results are from macOS on arm64. Unverified.
- wasm32, iOS and Android targets for these modules. Unverified.
- `ChaCha`'s claim of bit-for-bit agreement with Rust's `rand` 0.9 sampling (`range_*`,
  `shuffle`, `random_bool`): only the raw ChaCha20 keystream was checked against RFC 7539;
  the repository's vectors in `core/rand/chacha_test.ebe` and `tests/rand_vectors` were
  read, not re-derived with Rust (no network installs).
- Byte-for-byte compatibility of `core::msgpack` with `rmp-serde`, of `core::ron` with the
  `ron` crate and of `core::csv` with the `csv` crate, beyond the integer encodings, the
  format rules stated in the docs and the one CSV difference found: no Rust reference was
  run.
- `core::simd` on x86-64 (SSE) and wasm (simd128); only NEON was run. Whether the dev
  build emits vector instructions was not inspected; results are correct either way.
- `Map` hashing: the per-run seed and `EBE_HASH_SEED`, and resistance to chosen-collision
  keys, were not tested.
- `glob::glob` walking a real directory tree (only `Pattern` matching was tested), and
  `zip::Archive::from_ranges`.
- `core::time` local-time conversion across daylight-saving changes, and the clock
  functions (the other core reviewer's area).
- Throughput of digests and compression (only correctness and output size were measured),
  and peak memory of the serializers on large documents.
- `fmt` layout of user types with their own `Fmt` impl under padding, and `debug_into`.
- The cargo-side test suites were not run (as instructed); the note on test coverage comes
  from reading `core/**/*_test.ebe` and counting `#[test]` functions.
- An incident during the review, not a finding of this area: for a short time another
  reviewer's experiment had overwritten the extracted `core/` sources in the shared
  `work directory/cache`; after the files were restored, `core1/ser1` kept reporting parse
  errors in `core/*.ebe` until `ebe daemon stop` and `ebe clean` were run in that project.
  A daemon serving stale front-end results after its inputs change back may be worth a
  look by the tooling reviewer; it was not investigated here.

- **Linux and Windows behaviour** of every module: not run (no remote machines). Read for
  stubs only; the one "not supported" return found, `Pty` on Windows, is documented in the
  module's docs.
- **Non-UTF-8 file names**: the macOS file system refuses to create them, so what
  `read_dir`/`walk` do with one (the docs say paths are UTF-8) is Unverified; needs Linux.
- **Internet-dependent paths**: DNS beyond `localhost`, HTTPS to public hosts with the
  system's certificate store, IPv6 beyond loopback. HTTPS was checked on loopback only.
- **`net::interfaces`**, multicast delivery, broadcast: not exercised.
- **`trace.ebe`, `trace_structure.ebe`, `coverage.ebe`**: public surface read only (left to
  the inspector reviewer); `rt.ebe` checked only for stdout, panic and exit behaviour.
- **`time` calendar code** (`DateTime::format`, local offsets, DST): a light check only.
- **`hot`**: one restart with a kept struct and one patched function; type changes between
  builds, patches under threads and `hot::poll` pacing were not tried.
- **`ebe watch`, `ebe test` machinery, the daemon**: other reviewers' areas.
- **wasm/Emscripten, iOS and Android variants** of these modules: not built.
- **The first half of the session ran on 30e6f6f**; `git diff 30e6f6f 57414ae -- core`
  touches only `core/env/env.ebe` (doc comments for `locale`) and `core/trace.ebe` in this
  area. Every reproduction in the findings above, the thread/sync stress test (both back
  ends) and the TCP/UDP/Poller tests (both back ends) were built and run again with the
  57414ae binaries; the outputs pasted are from those runs. The exploratory probes of `fs`, `process`
  and stdin (projects `fsio`, `big`, `stdio`, `proc`) were also built and run again on
  57414ae with the same results. Nothing was fixed between the two commits, so no finding
  was dropped.
- Three observations outside this area, for whoever owns the language: a tuple field is not
  reached through `Deref` (`guard.0` on a `MutexGuard<(u64, u64)>` is "not a tuple"); a
  closure parameter written `|_|` did not parse; and `app::project_dirs().map(|d| d.config_dir())`
  compiles and prints freed memory (`config_dir` returns a view into `d`, which the closure
  drops), the documented price of unchecked references, but an easy one to pay with this API.
- An incident note: midway, files under the shared `work directory/cache` extraction of `core/`
  held the text `junk` (not my doing), which broke every build; from then on this review
  used a private cache under `core2/cache`.
