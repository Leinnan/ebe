# The core library

This chapter is a tour of `core`, the library that every Ebe program can use without
declaring a dependency. It lists the packages, then describes the collections, numbers,
text and I/O, files, time, processes, terminals and networking. The
[API reference](/api/core/) lists every type and function.

The sources are in `core/` and are written in plain Ebe. Go-to-definition in an editor opens
them.

## Packages

| Package | What it is for |
|---|---|
| [`core`](/api/core/) | Collections, `Option`, `Result`, `Box`, iterators, `Cell` and the methods of numbers and strings. |
| [`core::io`](/api/core/io/) | Reading and writing streams, buffering, I/O errors, and waiting on many connections at once. |
| [`core::path`](/api/core/path/) | Working with file paths as text. |
| [`core::fs`](/api/core/fs/) | Files, directories, metadata and temporary files. |
| [`core::time`](/api/core/time/) | Durations, clocks, dates and times. |
| [`core::env`](/api/core/env/) | Environment variables, standard directories, and facts about the system. |
| [`core::app`](/api/core/app/) | The running program's metadata and resource directory. |
| [`core::process`](/api/core/process/) | Starting other programs, pipes and exit codes. |
| [`core::cli`](/api/core/cli/) | Parsing command-line arguments. |
| [`core::term`](/api/core/term/) | Terminal colors, sizes, raw keyboard input and pseudo-terminals. |
| [`core::glob`](/api/core/glob/) | Matching paths against wildcard patterns. |
| [`core::shell`](/api/core/shell/) | Splitting and quoting command lines. |
| [`core::signal`](/api/core/signal/) | Receiving signals such as Ctrl-C. |
| [`core::net`](/api/core/net/) | TCP, UDP and Unix sockets, IP addresses and network interfaces. |
| [`core::url`](/api/core/url/) | Parsing and building URLs. |
| [`core::http`](/api/core/http/) | HTTP/1.1 clients and servers. |
| [`core::http::ws`](/api/core/http/ws/) | WebSocket clients and servers. |
| [`core::encoding`](/api/core/encoding/) | Base64, hex, percent and form encoding. |
| [`core::digest`](/api/core/digest/) | SHA-1, SHA-256 and HMAC. |
| [`core::compress`](/api/core/compress/) | DEFLATE, zlib and gzip compression, and checksums. |
| [`core::zip`](/api/core/zip/) | Reading and writing ZIP archives. |
| [`core::math`](/api/core/math/) | Math functions on `f64`. |
| [`core::simd`](/api/core/simd/) | Four-lane SIMD vectors. |
| [`core::math3d`](/api/core/math3d/) | Vectors, quaternions, matrices and transforms for 3D graphics. |
| [`core::rand`](/api/core/rand/) | Random numbers. |
| [`core::thread`](/api/core/thread/) | Threads, thread pools and parallel loops. |
| [`core::sync`](/api/core/sync/) | Atomics, `Arc`, `Weak`, locks and channels. |
| [`core::reflect`](/api/core/reflect/) | Descriptions of types, read while the program runs. |
| [`core::json`](/api/core/json/), [`core::ron`](/api/core/ron/), [`core::toml`](/api/core/toml/), [`core::csv`](/api/core/csv/), [`core::msgpack`](/api/core/msgpack/) | Data formats for `#[reflect]` types. |
| [`core::os`](/api/core/os/) | `errno`, C strings and file descriptors, for code that calls the system directly. |
| [`core::dylib`](/api/core/dylib/) | Loading shared libraries while the program runs. |
| [`core::hot`](/api/core/hot/) | Keeping values across the restarts of `ebe watch`. |

## Collections

The collection types are in the root package `core`, and a program can name them without a
`use` line.

| Type | What it is |
|---|---|
| `Vec<T>` | A growable array stored on the heap. |
| `[T]`, `[mut T]` | A slice: a read-only or writable view of elements stored in an array or a `Vec`. |
| `Map<K, V>` | A hash map. |
| `Set<T>` | A hash set. |
| `SortedMap<K, V>` | A map that keeps its keys sorted by `<`. |
| `SortedSet<T>` | A set that keeps its elements sorted by `<`. |
| `Deque<T>` | A double-ended queue, stored as a ring buffer. |
| `Heap<T>` | A priority queue that returns the greatest element first. |

### `Vec` and slices

A `Vec<T>` has the methods of `[T]` and `[mut T]`, and supports indexing, slicing and
`for`. Its own methods:

* Creating and sizing: `new`, `with_capacity`, `len`, `is_empty`, `capacity`, `reserve`,
  `truncate`, `clear`, `resize` and `resize_with`.
* Adding and removing: `push`, `pop`, `insert`, `remove`, `swap_remove`, `dedup`, `retain`,
  `extend` (from an iterator), `extend_from_slice`, `append`, `split_off` and
  `drain(range)`. `drain` takes `a..b` or `a..=b` and removes those elements at once.
* Converting: `Vec::concat(parts)`, `as_slice`, `as_mut_slice` and `into_iter`.

A slice `[T]` supports `len`, `is_empty`, indexing, slicing and `for`. Its methods are
`iter`, `get`, `first`, `last`, `contains`, `index_of`, `starts_with`, `ends_with`,
`split_at`, `split_first`, `split_last`, `to_vec`, `is_sorted`, `binary_search`,
`binary_search_by`, `binary_search_by_key`, `chunks` and `windows`. Arrays and `Vec`s have
these methods too.

A writable slice `[mut T]` has the methods of `[T]`, and also `iter_mut`, `get_mut`,
`first_mut`, `last_mut`, `swap`, `reverse`, `fill`, `sort`, `sort_by` and `sort_by_key`.
Mutable arrays and `Vec`s have these methods too.

### Sorting

`sort` puts the elements in ascending order, and keeps equal elements in their original
order (it is a stable sort). `sort_by(compare)` takes a closure `|&T, &T| -> Ordering` that
returns which of its two arguments comes first, as `cmp` does:

```ebe
items.sort_by(|a, b| a.price.cmp(&b.price))
```

`.then(..)` combines two orderings, and `.reverse()` reverses one. An `Ordering` is `Less`,
`Equal` or `Greater`, and has the methods `is_lt`, `is_le`, `is_gt`, `is_ge`, `is_eq` and
`is_ne`.

`sort_unstable`, `sort_unstable_by` and `sort_unstable_by_key` sort in place without
allocating, and may change the order of equal elements.

### Maps and sets

`Map<K, V>` is a hash map. It hashes keys with a seed chosen at random for each run, so the
order of iteration differs between runs, and an attacker cannot send keys that all collide.
Setting the environment variable `EBE_HASH_SEED=<number>` fixes the seed.

* Creating: `new`, `with_capacity`, `reserve`, and `from_iter` (or `collect`).
* Reading and changing: `len`, `is_empty`, `insert`, `get`, `get_mut`, `get_or_insert`,
  `get_or_insert_with`, `contains_key`, `remove`, `retain`, `extend` and `clear`.
* Iterating by reference: `iter`, `iter_mut`, `keys`, `values` and `values_mut`.
* Iterating by value, which consumes the map: `into_iter`, `into_keys` and `into_values`.

`Set<T>` is a hash set, with `new`, `with_capacity`, `reserve`, `from_iter`, `from_slice`,
`len`, `is_empty`, `insert`, `remove`, `contains`, `clear`, `extend`, `retain`, `iter`,
`into_iter`, `to_vec`, `union`, `intersection`, `difference` and `is_subset`.

`SortedMap<K, V>` keeps its keys in order by `<`, in sorted vectors. Finding a key is a
binary search, and inserting a key moves the keys after it. `{}` prints the map in order.
Its methods are `new`, `with_capacity`, `len`, `is_empty`, `insert`, `get`, `get_mut`,
`get_or_insert_with`, `contains_key`, `remove`, `first`, `last`, `pop_first`, `pop_last`,
`range(start, end)` (the keys at least `start` and below `end`), `iter` (with `rev`),
`keys`, `values`, `values_mut`, `into_iter`, `retain`, `extend`, `clear` and `collect`.

`SortedSet<T>` is a set kept in order the same way. It supports indexing, `for` and the
methods of `[T]`, and also has `new`, `with_capacity`, `len`, `is_empty`, `insert`,
`remove`, `contains`, `first`, `last`, `pop_first`, `pop_last`, `range(start, end)`,
`iter`, `into_vec`, `union`, `intersection`, `difference`, `is_subset`, `retain`, `extend`,
`clear` and `collect`.

### Queues

`Deque<T>` is a double-ended queue, stored as a ring buffer. Its methods are `new`,
`with_capacity`, `from_iter`, `len`, `is_empty`, `push_back`, `push_front`, `pop_back`,
`pop_front`, `front`, `back`, `get`, `get_mut`, `contains`, `append`, `clear`, `iter` and
`into_vec`.

`Heap<T>` is a priority queue that returns the greatest element first, by `<`. Its methods
are `new`, `from_iter`, `len`, `is_empty`, `push`, `pop`, `peek`, `clear`, `iter` and
`into_sorted_vec`. `Reverse::new(value)` reverses the order, so a `Heap<Reverse<T>>`
returns the least element first.

## Core types and traits

These types and traits are also in the root package `core`.

| Item | What it is |
|---|---|
| `Option<T>` | An optional value: `Some(value)` or `None`. |
| `Result<T, E>` | A value or an error: `Ok(value)` or `Err(error)`. |
| `Box<T>` | A value on the heap (see [`Box`](generics-and-traits.md#box)). |
| `Deref`, `DerefMut` | The traits behind `*value`, and behind finding methods and fields through a wrapper (see [`Deref`](generics-and-traits.md#deref-a-value-that-stands-for-another)). |
| `Iterator` | The trait of iterators, which yield values one at a time (see [Iterators](generics-and-traits.md#iterators)). |
| `FromIterator<A>` | The trait behind `collect`. |
| `Default`, `One` | Traits for a type's default value and its value one. |
| `core::Range`, `core::RangeInclusive` | The types of `a..b` and `a..=b`. |
| `core::Cell<T>` | A value changed through a `&` reference, on one thread. |

`Option<T>` has `is_some`, `is_none`, `unwrap`, `expect`, `unwrap_or`, `unwrap_or_else`,
`unwrap_or_default`, `ok_or`, `ok_or_else`, `take`, `as_ref`, `as_mut`,
`get_or_insert_with`, `map`, `map_or`, `map_or_else`, `and_then`, `or`, `or_else`, `xor`,
`filter`, `zip`, `is_some_and` and `is_none_or`.

`Result<T, E>` has `is_ok`, `is_err`, `unwrap`, `expect`, `unwrap_err`, `expect_err`,
`unwrap_or`, `unwrap_or_else`, `unwrap_or_default`, `ok`, `err`, `as_ref`, `map`,
`map_err`, `map_or`, `map_or_else`, `and`, `and_then`, `or`, `or_else`, `is_ok_and` and
`is_err_and`.

`Box<T>` has `new`, `into_inner`, `as_ref` and `as_mut`, and the value it holds can be used
through it. `Box::into_raw` and `Box::from_raw` pass a box to C and take it back (see
[memory that C holds](debugging-memory.md#memory-that-c-holds)). `Deref` and `DerefMut` have the methods `deref` and `deref_mut`.

### Iterators

`Iterator` has one required method, `next`. The adapters, which return new iterators, are
`map`, `filter`, `filter_map`, `enumerate`, `zip`, `take`, `skip`, `step_by`, `chain`,
`flat_map`, `flatten`, `take_while`, `skip_while`, `map_while`, `scan`, `inspect`, `cycle`
and `peekable`. The methods that consume an iterator are `fold`, `each`, `find`,
`position`, `any`, `all`, `count`, `collect`, `partition`, `last`, `nth`, `min`, `max`,
`min_by_key`, `max_by_key`, `min_by`, `max_by`, `sum`, `sum_from` and `product`.

`sum` and `product` also accept references to a copy type, so `v.iter().sum()` on a
`Vec<i32>` returns an `i32` (see
[Sums and products](generics-and-traits.md#sums-and-products)).

`rev` works on ranges and on the `iter()` of a `Vec` or a slice. `core::unzip(pairs)` splits
an iterator of pairs into two collections.

`FromIterator<A>` has one method, `from_iter(items)`, which builds the value that `collect`
returns. `Vec`, `Set`, `Map` (of pairs), `Deque`, `Heap` and `String` (of `char`s or
`str`s) implement it, so `Set::from_iter(items)` also works.

### Defaults, ranges and cells

`T::default()` returns zero, `false`, `""`, `'\0'`, `None` or an empty collection.
`core::default_of::<T>()` does the same with the type written as a type argument. `T::one()`
and `core::one_of::<T>()` return the value one for numbers, which `product` starts from.
Neither `Default` nor `One` is derived automatically.

`core::Range` and `core::RangeInclusive` are the types of `a..b` and `a..=b` outside a `for`
header or an index. They are iterators over integers, with `len`, `is_empty`, `contains`
and `rev`.

`core::Cell<T>` holds a value that is changed through a `&` reference, on one thread only
(see [Locks](threads.md#locks)). Its methods are `new`, `get`, `set`, `replace` and
`into_inner`. Unlike the collections, it must be named `core::Cell` or imported with
`use core::Cell`.

### Ordering and memory functions

* `core::min`, `core::max` and `core::clamp` work for any type that `<` orders.
* `core::swap(a, b)` exchanges two values. `core::replace(dest, value)` puts `value` in
  `dest` and returns the old value.
* `core::alloc`, `core::grow` and `core::dealloc` allocate, grow and free memory. They are
  unchecked.
* `core::SendPtr<T>` is a raw pointer that may cross between threads, on the programmer's
  promise that this is safe.
* `core::leak(value)` moves a value into memory that lives as long as the program, and
  returns a `&mut` to it (see [memory that stays allocated on
  purpose](debugging-memory.md#memory-that-stays-allocated-on-purpose)).
* `core::heap_snapshot()` returns the live memory by allocation site, and
  `later.since(&earlier)` returns what grew (see [find memory that
  grows](debugging-memory.md#find-memory-that-grows)).
* `core::trim_heap()` releases memory that was freed in bulk back to the system.

## Numbers

Methods of `f32` and `f64`:

| Group | Methods |
|---|---|
| Roots and powers | `sqrt`, `cbrt`, `powf`, `powi`, `exp`, `ln`, `log10`, `log2` |
| Trigonometry | `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `sin_cos`, `hypot`, `to_radians`, `to_degrees` |
| Rounding | `floor`, `ceil`, `round`, `trunc`, `fract` |
| Other | `abs`, `signum`, `min`, `max`, `clamp`, `lerp`, `rem_euclid`, `is_nan`, `is_finite`, `is_infinite`, `to_bits`, `from_bits` |
| Constants | `MIN`, `MAX`, `EPSILON`, `MIN_POSITIVE`, `INFINITY`, `NEG_INFINITY`, `NAN`, `PI`, `TAU`, `E`, `FRAC_PI_2`, `FRAC_PI_3`, `FRAC_PI_4`, `SQRT_2`, `LN_2`, `LN_10`, written as `f32::PI` |

The `f32` methods compute in `f32` precision.

Methods of the integer types:

| Group | Methods |
|---|---|
| All integers | `min`, `max`, `clamp`, `pow` |
| Signed integers | `abs`, `signum`, `rem_euclid`, `div_euclid` |
| Checked arithmetic, returning `None` when the result does not fit | `checked_add`, `checked_sub`, `checked_mul`, `checked_div`, `checked_rem`, `checked_neg`, `checked_pow` |
| Overflowing arithmetic, returning the wrapped result and whether it wrapped | `overflowing_add`, `overflowing_sub`, `overflowing_mul` |
| Saturating arithmetic, stopping at `MIN` or `MAX` | `saturating_add`, `saturating_sub`, `saturating_mul` |
| Wrapping arithmetic, for code that intends to wrap | `wrapping_add`, `wrapping_sub`, `wrapping_mul`, `wrapping_neg` |
| Bits | `leading_zeros`, `trailing_zeros`, `count_ones`, `count_zeros`, `leading_ones`, `trailing_ones`, `rotate_left`, `rotate_right`, `swap_bytes` |
| Byte order | `to_be`, `to_le`, `from_be`, `from_le` |
| Bytes, as arrays of `u8` (every type except `isize` and `usize`) | `to_le_bytes`, `to_be_bytes`, `to_ne_bytes`, `from_le_bytes`, `from_be_bytes`, `from_ne_bytes` |
| Unsigned integers | `is_power_of_two`, `next_power_of_two`, `widening_mul` (the whole product as low and high halves) |

`core::math` has the same operations as free functions on `f64`, for code that reads better
with the function form. These are `sqrt`, `pow`, `exp`, `ln`, `log10`, `sin`, `cos`, `tan`,
`atan2`, `fma`, `floor`, `ceil`, `round`, `trunc`, `abs`, `min`, `max`, `clamp`, and the constants
`PI`, `TAU`, `E`, `FRAC_PI_2` and `LN_2`.

The float methods and these functions can run during compilation, so a constant angle,
rotation or transform needs no calculation when the program starts. `sqrt`, `floor`, `ceil`,
`round`, `trunc` and `abs` have the same bits at compile time and run time. A function whose
result comes from a mathematical approximation, such as `sin` or `exp`, is within a few
units in the last place of the exact result. It may differ by that much between platforms
or between a compile-time and a run-time call. At run time, common operations use hardware
instructions or LLVM intrinsics where the target has an equivalent.

### SIMD vectors

`core::simd` has `F32x4`, `I32x4` and `U32x4`: four lanes that one vector instruction works
on (NEON, SSE or WebAssembly's simd128). The lanes are the fields `x`, `y`, `z` and `w`. A
value is 16 bytes, aligned to 16, and integer lanes wrap on overflow.

* All three types have `new`, `splat`, `ZERO`, `ONE`, `from_array`, `to_array`, `lane` and
  `with_lane`. They support `+`, `-`, `*`, `/` and `-x` lane by lane, also with an `f32`.
  They have `min`, `max`, `clamp`, `abs`, `cmp_eq`, `cmp_ne`, `cmp_lt`, `cmp_le`, `cmp_gt`,
  `cmp_ge`, `select`, `reduce_sum`, `reduce_min` and `reduce_max`.
* `F32x4` also has `sqrt`, `recip`, `floor`, `ceil`, `trunc`, `round_even`, `fract`,
  `mul_add`, `lerp`, `dot`, `permute`, `is_nan`, `from_slice`, `write_to`, `to_bits`,
  `from_bits`, and `to_i32x4` and `to_u32x4`, which saturate.
* The integer types also have `and`, `or`, `xor`, `not` and conversions.
* Comparisons return a `Mask32x4`, which has `new`, `test`, `all`, `any`, `none`,
  `bitmask`, `and`, `or`, `xor`, `not`, `ALL` and `NONE`.

### 3D math

`core::math3d` is 3D math in `f32`, right-handed, with Y up and column-major matrices. Its
types and functions use the names of the Rust library glam, so code ported from Rust keeps
its names.

* Vectors: `Vec2`, `Vec3`, `Vec4`, `Vec3A` (a `Vec3` stored in four SIMD lanes), `IVec2`,
  `IVec3`, `UVec2`, `DVec2` and `DVec3`. A `Vec3` is 12 bytes, the same layout as raylib's
  `Vector3` and Box3D's `Vec3`.
* Rotations and matrices: `Quat`, `Mat3`, `Mat3A`, `Mat4`, `Affine3A` and `EulerRot`.
* `Transform` holds a translation, a rotation and a scale, with forward along -Z, as Bevy's
  `Transform` does.
* Geometry: `Plane`, `Ray3`, `Aabb3` and `Frustum`.

Vectors have constants such as `ZERO`, `ONE`, `X` and `NEG_Z`, and operators with each other
and with an `f32` on either side. Their methods include `dot`, `cross`, `length`,
`normalize`, `normalize_or_zero`, `try_normalize`, `lerp`, `distance`, `project_onto`,
`reject_from`, `clamp_length`, `angle_between`, `abs_diff_eq`, and swizzles such as `xz`.

Quaternions have `from_axis_angle`, `from_rotation_x`, `from_rotation_y`,
`from_rotation_z`, `from_euler`, `to_euler`, `from_rotation_arc`, `from_mat3`,
`look_to_rh`, `slerp`, `inverse` and `* Vec3`. Matrices have
`from_scale_rotation_translation`, `look_at_rh`, `perspective_rh`, `perspective_rh_gl`,
`orthographic_rh_gl`, `inverse`, `determinant`, `transform_point3` and
`to_scale_rotation_translation`.

`Vec4`, `Vec3A`, `Quat`, `Mat4`, `Mat3A` and `Affine3A` are computed with `core::simd` lanes.
The raylib and Box3D packages convert their own types with `from_math3d` and `to_math3d`.

### Random numbers

`core::rand::Rng` is a random number generator. Create one with `new(seed)`, `from_time` or
`from_entropy`. It has `next_u64`, `below`, `range`, `range_inclusive`, `index`, `float`,
`range_f32`, `range_f64`, `next_bool`, `chance(p)`, `shuffle(slice)`, `choose(slice)` and
`weighted_index(weights)`.

`fill_entropy(buffer)` and `entropy_u64()` return bytes from the operating system that are
suitable for keys, as a `Result`. `Rng::from_entropy` panics when the system provides none.

`core::rand::ChaCha` produces the same numbers as version 0.9 of the Rust crate `rand`, bit
for bit, so a seeded simulation ported from Rust gives the same results:

* Creating: `std_rng(seed)` (which matches `StdRng::seed_from_u64`), `chacha8`,
  `chacha20`, `seed_from_u64(seed, rounds)` and `from_seed(bytes, rounds)`.
* Raw output: `next_u32`, `next_u64` and `fill_bytes`.
* Sampling, as `rand` samples: `range_i32`, `range_u32`, `range_i64`, `range_u64` and
  `range_usize` (each also with `_inclusive`), `range_f32`, `range_f64`, `random_f32`,
  `random_f64`, `random_bool(p)`, `random_ratio(n, d)`, `index(len)`, `choose(slice)` and
  `shuffle(slice)`.

## Text, bytes, and I/O

### Strings and characters

`String` is a growable, owned UTF-8 string. It has the methods of `str`, and also `new`,
`from`, `from_utf8`, `from_utf8_lossy`, `with_capacity`, `capacity`, `reserve`,
`push_str`, `push_char`, `push_byte`, `insert`, `insert_str`, `pop`, `remove`, `retain`,
`as_str`, `into_bytes`, `len`, `is_empty`, `truncate` and `clear`.

`str` is borrowed UTF-8 text. Offsets into it count bytes. Its methods:

* Checking and slicing: `from_utf8`, `is_empty`, `is_char_boundary`, `slice(start, end)`
  and `get_slice`.
* Searching: `find`, `rfind`, `contains`, `starts_with`, `ends_with`, `strip_prefix` and
  `strip_suffix`. The pattern is a `str` or a `char` (the trait `core::Pattern`).
* Trimming: `trim`, `trim_start`, `trim_end`, `trim_matches`, `trim_start_matches` and
  `trim_end_matches`.
* Splitting and joining: `split_once`, `rsplit_once`, `join`, `replace` and `repeat`.
* Case: `to_upper`, `to_lower` and `eq_ignore_ascii_case`. Case conversion handles ASCII
  letters only.
* Converting: `to_string`, `parse_int`, `parse_uint`, `parse_uint_radix` and `parse_float`.
  The parsers return a `Result` whose error says why parsing failed: a
  `core::ParseIntError`, with its `kind()`, or a `core::ParseFloatError`.
* Iterators: `split`, `splitn`, `rsplit`, `lines`, `split_whitespace`, `chars` (with `rev`
  and `rest`) and `char_indices`.

`char` has `is_digit`, `is_alphabetic`, `is_alphanumeric`, `is_whitespace`,
`is_uppercase`, `is_lowercase`, `to_upper`, `to_lower` and `to_digit`, which handle ASCII
only. `core::char_from(code)` converts a number to a `char`.

The methods that search a `str` take a `str` or a `char`. The methods that split it return
an iterator, which finds each piece only when the next piece is requested. `collect` keeps
the pieces:

```ebe
for line in text.lines() { .. }
let fields: Vec<str> = line.split(',').collect();
let (key, value) = entry.split_once('=')?;
let name = file.strip_suffix(".ebe").unwrap_or(file);
let initials: String = full.split_whitespace().filter_map(|w| w.chars().next()).collect();
```

The pieces are slices of the original text, so they are valid only while the text is. A
loop over `read_to_string(path)?.as_str().lines()` keeps the string alive until the loop
ends.

### Bytes and UTF-8

Use `Vec<u8>` or a byte array to build binary data. Use `str::from_utf8` to borrow checked
text and `String::from_utf8` to copy it. A `core::Utf8Error` returns the byte offset of the
first malformed sequence. `String::from_utf8_lossy` replaces malformed sequences with
U+FFFD. Arguments to `main` and values from `env::var` use this replacement behavior.

`String::push_byte` accepts ASCII. Use `push_char` for other characters. String ranges and
`String::truncate` require UTF-8 character boundaries. Use `get_slice` when the offsets
might be invalid, or slice `text.bytes()` when the result should be bytes.

### Readers and writers

Reading and writing go through three traits of `core::io`. Files, standard streams,
sockets and memory buffers all implement them, so code written for one works with all of
them:

| Trait | Required methods | Methods built on them |
|---|---|---|
| `Read` | `read(buffer)` | `read_exact`, `read_to_end(&mut bytes)`, `read_to_string()` |
| `Write` | `write(bytes)`, `flush()` | `write_all`, `write_str` |
| `BufRead` (a reader with a buffer) | `fill_buf`, `consume` | `read_until(byte, &mut bytes)`, `read_line()` |

A trait's methods can be called only where the trait is imported:
`use core::io::{BufRead, Read, Write};`. `core::io` also has the trait `Seek`, with `seek`,
`rewind` and `stream_position` (using `SeekFrom`), and `AsFd`, for types that have a file
descriptor.

* A `fs::File` reads and writes directly through the system.
* `BufReader::new(file)` reads ahead in large blocks, and provides `read_line`.
* `BufWriter::new(file)` collects small writes and passes them on when it is flushed or
  dropped.
* `io::stdin()` returns standard input, already buffered this way. `io::stdout()` writes
  through the same buffer as `println`, and `io::stderr()` writes directly to the system.
  `io::read_line` reads one line from standard input without keeping a buffer between
  calls, so it takes nothing after the line from the input.
* `io::copy(&mut from, &mut to)` moves everything from a reader to a writer.
* `Cursor` reads and writes bytes in memory, and a `Vec<u8>` is a writer.

`read_line` returns `Result<Option<String>, io::Error>`. Use `?` for errors, and treat
`None` as the end of the input. An empty line is `Some` with an empty string.

```ebe
use core::{fs, io};
use core::io::BufRead;

fn main() -> Result<(), io::Error> {
    let bytes = fs::read("input.bin")?;
    fs::write("copy.bin", bytes.as_slice())?;

    let mut input = io::stdin();
    while let Some(line) = input.read_line()? {
        println("{}", line);
    }
    Ok(())
}
```

`fs::read_to_string`, `Read::read_to_string` and the line readers reject malformed UTF-8
with an error of kind `InvalidData`. Keep one buffered stdin reader for as long as input is
read.

### I/O errors

Every I/O failure is an `io::Error`, for files and sockets alike. It has these fields:

* `kind`, an `ErrorKind` such as `NotFound`, `PermissionDenied`, `TimedOut` or
  `ConnectionRefused`
* `code`, the system's error code, when there was one
* `detail`, the path or address the error is about

`io::Error` also has `new`, `from_code`, `last` and `is`. `{}` prints an error as
`notes.txt: not found`:

```ebe
match File::open("notes.txt") {
    Ok(file) => read_notes(file)?,
    Err(e) => {
        if e.kind != ErrorKind::NotFound {
            return Err(e);
        }
        println("no notes yet");
    }
}
```

## Paths

`core::path` works on paths as text, in the form the system writes them. On Unix, parts are
separated by `/`, and a path that starts with `/` begins at the root. A `Path` borrows text
that belongs to another value, as `str` does. A `PathBuf` owns its text and can grow one
part at a time:

```ebe
use core::path::{Path, PathBuf};

fn main() {
    let source = Path::new("src/net/tcp.ebe");
    println("{} {} {}", source.file_name(), source.extension(), source.parent());
    // Some(tcp.ebe) Some(ebe) Some(src/net)

    let mut log = PathBuf::from("/var/log");
    log.push("app");
    log.push("today.log");
    log.set_extension("old");                    // /var/log/app/today.old
    println("{}", log.strip_prefix("/var"));     // Some(log/app/today.old)
    println("{}", Path::new("a/./b/../c").normalize());   // a/c
}
```

* `Path` has `new`, `as_str`, `is_absolute`, `is_relative`, `is_empty`, `components`,
  `file_name`, `file_stem`, `extension`, `parent`, `ancestors`, `join`, `with_extension`,
  `with_file_name`, `starts_with`, `ends_with`, `strip_prefix`, `normalize` and
  `to_path_buf`.
* `PathBuf` has every method of `Path`, and also `new`, `from`, `from_string`, `push`,
  `pop`, `set_file_name`, `set_extension`, `as_path` and `into_string`.
* Paths compare, order and hash **part by part**, so `a//b/` and `a/./b` are the same path
  as `a/b`. `starts_with("/usr")` is true for `/usr/lib` and false for `/usrx`.
* `components()` returns the parts as `Component`s: `RootDir`, `CurDir` (a `.` at the start
  of the path), `ParentDir` and `Normal(name)`.
* `file_name()` is `None` for `/` and for a path that ends in `..`. The parent of a single
  relative name is the empty path.
* `extension()` returns the text after the last `.`, such as `gz` for `archive.tar.gz`.
  `.bashrc` has no extension. `with_extension("")` removes the extension.
* `normalize()` removes each `.`, and each `..` together with the name before it, working on
  the text alone. When a part may be a link, use `fs::canonicalize`, which asks the file
  system instead.
* A `Path` also has the methods of `str`, such as `path.as_str()` and `path.contains("x")`.
  Its own methods take precedence.
* Functions that take a path accept any type that implements `AsPath`: a `str`, `String`,
  `Path` or `PathBuf`. Pass a `PathBuf` that you keep as `p.as_path()`, as you pass a
  `String` as `as_str()`.
* Paths are UTF-8, as all text in Ebe is.

### Paths on Windows

On Windows, `\` separates parts as well as `/`, and `push`, `join` and `normalize` put `\`
between parts (the constant `path::SEPARATOR`).

* A path can start with a prefix, which `components()` returns first as `Prefix`. A prefix
  is a drive (`C:`), a share (`\\server\share`), or a verbatim or device path (`\\?\C:`,
  `\\.\pipe`).
* `C:\x` and `\\server\share\x` are absolute. `\x` (the root of the current drive) and
  `C:x` (relative to that drive's working directory) are not.
* Joining a path that starts at the root keeps only the prefix: `C:\a` joined with `\b` is
  `C:\b`.
* Names are compared as they are written. `Path` does not fold case, even though the file
  system does.

## Files and directories

`core::fs` works with the file system. Every function that takes a path accepts a `str`,
`String`, `Path` or `PathBuf` (see [Paths](#paths)). Every failure is an `io::Error` that
names the path.

```ebe
use core::{fs, io};
use core::fs::{File, OpenOptions};
use core::io::{BufRead, BufReader, Write};

fn main() -> Result<(), io::Error> {
    fs::create_dir_all("out/logs")?;
    fs::write_str("out/notes.txt", "one\ntwo\n")?;
    let text = fs::read_to_string("out/notes.txt")?;

    let mut log = File::append("out/logs/run.log")?;
    log.write_str("started\n")?;
    let mut lines = BufReader::new(File::open("out/notes.txt")?);
    while let Some(line) = lines.read_line()? { println("{}", line); }

    let info = fs::metadata("out/notes.txt")?;
    println("{} bytes, {}, changed {}", info.len(), info.permissions(), info.modified());
    // 8 bytes, rw-r--r--, changed 2026-11-30T10:11:00.5Z
    fs::remove_dir_all("out")
}
```

### Reading and writing whole files

`read`, `read_to_string`, `write(path, bytes)`, `write_str(path, text)` and
`append(path, bytes)` read or write a whole file in one call. `write_atomic(path, bytes)`
writes a temporary file next to the target, and renames it over the target once the data is
on the disk. A reader sees either the old contents or the new, never a mix. An existing file
keeps its permissions. When the path is a symbolic link, the link stays and the file it
points to is replaced.

### Opening files

* `File::open` opens a file for reading. `File::create` creates or replaces a file,
  `File::create_new` fails when the file exists, and `File::append` adds to the end.
* `OpenOptions` combines `read`, `write`, `append`, `truncate`, `create`, `create_new` and
  the `mode` of a new file, then `open` opens the file.
* A `File` implements `Read`, `Write` and `Seek`. `set_len` truncates or extends it, and
  `sync_all` makes sure its data is on the disk.
* `lock`, `lock_shared`, `try_lock`, `try_lock_shared` and `unlock` take and release
  advisory locks that other programs see.
* A `File` also has `options`, `from_fd`, `path`, `metadata`, `set_permissions`,
  `try_clone`, `close`, `into_raw` and `into_fd`.

### Metadata

`metadata(path)` follows symbolic links, and `symlink_metadata(path)` does not. A `Metadata`
has `file_type()`, `is_file()`, `is_dir()`, `is_symlink()`, `len()` and `permissions()`. It
has the times `modified()`, `accessed()`, `changed()` and `created()`. Linux does not
record the creation time. It also has the owner (`uid`, `gid`) and `links`, `inode`,
`device` and `blocks`.

`Permissions` has `from_mode`, `mode`, `set_mode`, `readonly` and `set_readonly`, and `{}`
prints it as `rw-r--r--`.

`exists`, `is_file` and `is_dir` answer the common questions directly. `try_exists`
distinguishes a path that does not exist from one whose existence cannot be checked.

### Changing files

* `set_permissions(path, Permissions::from_mode(0o640))`, `set_modified(path, time)` and
  `set_times` change a file's attributes.
* `rename`, `copy` (which copies the contents and the permissions) and `remove_file` move,
  copy and delete files. Copying a file onto itself, under any of its names, is an
  `InvalidInput` error and leaves the file unchanged.
* `hard_link`, `symlink(target, link)` and `read_link` create and read links.
* `canonicalize` follows every link and returns an absolute path.

### Directories

* `create_dir`, `create_dir_all`, `remove_dir` (for an empty directory) and `remove_dir_all`
  create and remove directories.
* `remove_dir_all` removes a link inside the tree, and never what the link points to. This
  holds even when a link replaces a directory while `remove_dir_all` runs.
* `read_dir(path)` returns an iterator of `DirEntry`s, each with `file_name()`, `path()`,
  `into_path()`, `file_type()` and `metadata()`.
* `list_dir(path)` returns the sorted names of the entries.

### Walking a directory tree

`fs::walk(root)` yields `root` and everything under it, each directory before its
contents:

```ebe
for entry in fs::walk("src").sorted().skip_hidden().prune(|e| e.file_name() == "target") {
    let entry = entry?;
    if entry.path().extension() == Some("ebe") {
        println("{} {}", entry.depth(), entry.path());
    }
}
```

* `max_depth` and `min_depth` limit the levels.
* Links are not followed unless `follow_links()` is called. With it, a link back to a
  directory that the walk is already inside is reported as an error item and not walked
  again.
* A directory that cannot be read is also reported as an error item, and the walk
  continues.
* Each `WalkEntry` has `path`, `into_path`, `file_name`, `depth`, `file_type`, `is_symlink`
  and `metadata`.

### Temporary files

* `TempDir::new("prefix-")` creates a directory with a unique name in `env::temp_dir()`, and
  removes it with its contents when it is dropped. `keep()` prevents the removal.
  `TempDir` also has `new_in`, `path`, `join` and `close`.
* `TempFile::new_in(dir)` creates an open file that is removed when it is dropped, unless
  `persist(path)` renames it into place. `TempFile` also has `new`, `with_prefix`, `path`,
  `file` and `keep`.

## Dates and times

`time::SystemTime` is a moment measured by the wall clock. As a calendar date and a time of
day, a moment is a `DateTime`, in UTC or at the offset of the system's time zone:

```ebe
use core::time;
use core::time::{Date, DateTime, Duration};

fn main() {
    let now = time::now_local();                        // 2026-11-30T10:11:00.5+01:00
    println("{}", now.format("%A %e %B %Y, %H:%M"));    // Monday 30 November 2026, 10:11
    println("{}", now.to_utc());                        // 2026-11-30T09:11:00.5Z
    let due = now + Duration::from_secs(14 * 86400);
    let stamp = DateTime::parse_rfc3339("2026-11-30T10:11:00+01:00").unwrap();
    let day = Date::new(2026, 12, 24).unwrap();
    println("{} days to go, a {}", time::today().days_until(day), day.weekday());
}
```

* `{}` prints a `DateTime` in the RFC 3339 format (ending in `Z` in UTC), and
  `parse_rfc3339` reads it back.
* `format` takes strftime's codes (`%Y`, `%m`, `%d`, `%H`, `%M`, `%S`, `%3f`, `%z`, `%A`,
  `%B`, `%j`, `%F`, `%T`, the weekday numbers `%u` and `%w`, the ISO week `%V` and its year
  `%G`, and more), and always writes names in English. Its documentation lists them all. A
  code that it does not support, such as the locale's `%c`, is copied as written.
* Two `DateTime`s compare by the moment they represent, whatever their offsets.
  `to_offset(seconds)` shows the same moment at another offset. Adding a `Duration` keeps
  the offset.
* UTC is computed by arithmetic, for any year. For local time, Ebe asks the system for the
  offset that its time zone (`TZ`, or the system's setting) had at that moment, including
  daylight saving time. Other named time zones are not supported.
* A `Date` is a day without a time. `Date::new` checks that the day exists. A `Date` has
  `weekday`, `ordinal` (the day of the year), `add_days` and `days_until`.
* `Date::from_days` stops at the first and the last day that a year of type `i32` can have.
  `parse_rfc3339` accepts offsets up to `23:59`.

### Time types and functions

| Item | Methods and notes |
|---|---|
| free functions | `unix_seconds`, `unix_millis`, `unix_nanos`, `sleep(duration)`, `now_utc`, `now_local`, `today`, `local_offset`, `is_leap_year`, `days_in_month` |
| `Duration` | `from_secs`, `from_millis`, `from_micros`, `from_nanos`, `from_secs_f64`, `zero`, `max`, `as_secs`, `as_millis`, `as_micros`, `as_nanos`, `as_secs_f64`, `subsec_nanos`, `is_zero`, `times`, `divided`, `+`, `-` and comparison. `{}` prints `1.5s`. Holds at most 18,446,744,073 seconds, about 584 years. Arithmetic and constructors stop at `Duration::max()` and at zero instead of overflowing. |
| `Instant` | A point on a monotonic clock: `now`, `elapsed`, `since`, `remaining`, `Instant + Duration` and `Instant - Instant`. |
| `SystemTime` | `now`, `unix_epoch`, `from_unix`, `unix_seconds`, `subsec_nanos`, `duration_since`, `elapsed`, `to_utc`, `to_local`, `+` and `-` with a `Duration`, and comparison. `{}` prints RFC 3339 in UTC. |
| `Date` | `new`, `from_days`, `parse`, `year`, `month`, `day`, `ordinal`, `weekday`, `days_since_epoch`, `add_days`, `days_until`, `at` |
| `DateTime` | `date`, `hour`, `minute`, `second`, `nanos`, `offset`, `from_system_time`, `to_system_time`, `to_offset`, `to_utc`, `to_local`, `weekday`, `parse_rfc3339`, `format`, and `+` and `-` with a `Duration` |
| `Month`, `Weekday` | The months and the days of the week. |

Every time limit in `core` is a `Duration`.

## The environment

`core::env` describes the environment that a program finds when it starts:

```ebe
use core::{app, env, fs, io};

fn main() -> Result<(), io::Error> {
    let editor = env::var("EDITOR").unwrap_or(String::from("vi"));
    let settings = app::project_dirs().unwrap().config_dir().join("settings.json");
    if fs::exists(settings.as_path()) { println("using {}", settings); }
    println("{} on {} {} as {}", env::current_exe()?, env::OS, env::ARCH, env::username().unwrap());
    Ok(())
}
```

Command-line arguments are not in `core::env`. They are a parameter of `main` (see
[Command-line arguments](#command-line-arguments)).

### Environment variables

* `var(name)` and `has_var(name)` read one variable, and `vars()` returns all of them.
* `set_var` and `remove_var` change the environment of the program, and of the programs it
  starts later. They are `unchecked`, because a C library on another thread may be reading
  the environment at the same moment, which can crash the program. The system's host name
  lookup is one such reader. Change variables at the start of `main`, before any thread
  starts, or give a started program its own variables through `process::Command`.
* `current_dir()` returns the directory where relative paths start, and
  `set_current_dir(path)` changes it for every thread at once.

### Standard directories

`home_dir()` and `temp_dir()` return the user's home directory and the directory for
temporary files. The functions below return the directories that the system's conventions
name, following the Rust crate `directories`. Each returns an `Option<PathBuf>`, which is
`None` where the system has no such directory:

| Function | macOS | Linux | Windows |
|---|---|---|---|
| `cache_dir` | `~/Library/Caches` | `$XDG_CACHE_HOME` or `~/.cache` | local app data |
| `config_dir` | `~/Library/Application Support` | `$XDG_CONFIG_HOME` or `~/.config` | roaming app data |
| `config_local_dir` | as `config_dir` | as `config_dir` | local app data |
| `data_dir` | `~/Library/Application Support` | `$XDG_DATA_HOME` or `~/.local/share` | roaming app data |
| `data_local_dir` | as `data_dir` | as `data_dir` | local app data |
| `executable_dir` | none | `$XDG_BIN_HOME` or `~/.local/bin` | none |
| `preference_dir` | `~/Library/Preferences` | as `config_dir` | roaming app data |
| `runtime_dir` | none | `$XDG_RUNTIME_DIR` | none |
| `state_dir` | none | `$XDG_STATE_HOME` or `~/.local/state` | none |
| `audio_dir`, `desktop_dir`, `document_dir`, `download_dir`, `picture_dir`, `public_dir`, `video_dir` | `~/Music`, `~/Desktop`, `~/Documents`, `~/Downloads`, `~/Pictures`, `~/Public`, `~/Movies` | from `user-dirs.dirs` in the config directory | the known folders |
| `template_dir` | none | from `user-dirs.dirs` | Templates |
| `font_dir` | `~/Library/Fonts` | `fonts` in `data_dir` | none |

* An XDG variable counts only when it holds an absolute path.
* On Windows, the paths come from `SHGetKnownFolderPath`, so folders that the user moved
  are found.
* In the browser, the functions return Linux's answers, inside Emscripten's file system.

A `ProjectDirs` holds one program's own directory inside each of these:

* `ProjectDirs::from("com", "Foo Corp", "Bar App")` names the directory
  `com.Foo-Corp.Bar-App` on macOS, `barapp` on Linux, and `Foo Corp\Bar App` on Windows
  (with `cache`, `config` and `data` inside).
* `ProjectDirs::from_path` takes the directory name unchanged.
* `core::app::project_dirs()` builds the name from `[metadata]` in `ebe.toml`.
* A `ProjectDirs` has `project_path`, `cache_dir`, `config_dir`, `config_local_dir`,
  `data_dir`, `data_local_dir`, `preference_dir`, `runtime_dir` and `state_dir`.
* Creating a `ProjectDirs` creates nothing on disk.

### The system and the program

* `current_exe()`, `hostname()` and `username()` return the program's path, the machine's
  name and the user's name.
* `env::OS` is the system the program was built for: `"macos"`, `"linux"`, `"windows"`,
  `"ios"` or `"android"`. A program built for the browser has `OS` set to `"linux"` (see
  [`#[cfg]`](calling-c.md#conditional-compilation-with-cfg)).
* `env::ARCH` is the processor the program was built for: `"aarch64"` or `"x86_64"`. A
  program built for the browser has no `ARCH` constant.
* `locale()` returns the language the user chose for the system, as a tag such as `pl-PL`,
  for picking a translation. It is the first preferred language on macOS, the user's locale
  on Windows, and `navigator.language` in the browser. On Linux it is `LC_ALL`,
  `LC_MESSAGES` or `LANG` without the encoding, and `None` for `C`.

`core::app` describes the running program from `[metadata]` in `ebe.toml`: `name`, `id`,
`version`, `organization` and `icon_png`. `resource_dir` returns the directory of the
program's resources, whether the program is bundled or not (see
[Reading metadata at run time](../packages-and-native/shipping.md#reading-metadata-at-run-time)).

## Running programs

`process::Command` starts another program. A `Command` is built one step at a time, then
run in one of several ways:

```ebe
use core::io;
use core::process::{Command, Pipeline, Stdio};
use core::time::Duration;

fn main() -> Result<(), io::Error> {
    Command::new("make").arg("-j8").dir("build").run()?;   // an error unless it succeeds
    let head = Command::new("git").args(["rev-parse", "HEAD"].as_slice()).read()?;

    let out = Command::new("cc").arg("--version").output()?;
    if out.status.success() {
        print("{}", out.stdout_text());
    } else {
        eprint("{}: {}", out.status, out.stderr_text());
    }

    let tests = Command::new("./run-tests").env("CI", "1").timeout(Duration::from_secs(60));
    println("{}", tests.status()?);        // exit status 0, or killed by SIGTERM

    let counts = Pipeline::new()
        .then(Command::new("sort").arg("words.txt"))
        .then(Command::new("uniq").arg("-c"))
        .output()?;
    println("{} {}", head, counts.stdout_text());
    Ok(())
}
```

### Ways to run a command

| Method | Effect |
|---|---|
| `status()` | Runs the program with this program's standard streams, waits, and returns its `ExitStatus`. |
| `run()` | Does the same, and returns an error when the program fails: ``` `make -j8`: exit status 2 ```. |
| `output()` | Collects standard output and standard error. It reads both at once, so a program that writes a lot to both never blocks. |
| `read()` | Returns standard output as text without its last newline, as `$(...)` does in a shell. |
| `spawn()` | Starts the program and returns a `Child` without waiting. |

### Arguments and environment

* Arguments reach the program unchanged. No shell splits or expands them.
* `Command::from_line("git log -n 3 --format='%h %s'")` splits a line into words as a shell
  would (see [Patterns and shell words](#patterns-and-shell-words)), still without running
  a shell.
* A program name without a `/` is looked up in `PATH`, using the child's own `PATH` when
  `env` sets one. A program that is not found is an error of kind `NotFound`.
* `arg`, `args`, `args_owned` and `push_arg` add arguments.
* `env(name, value)`, `env_remove` and `env_clear` set the child's environment, and
  `dir(path)` sets its working directory.
* `stdin`, `stdout` and `stderr` each take `Stdio::Inherit`, `Pipe`, `Null`, `File(file)` or
  `Fd(fd)`.
* The child receives only these three streams, never other files this program has open.
  Signals that this program ignores are not ignored in the child.
* `process_group(group)` puts the child in a process group, or in a new group for 0. Then a
  terminal's Ctrl-C does not reach it, and `process::kill(-pid, ..)` reaches it and the
  programs it starts.

### Children and exit status

* A `Child` has `id`, and `stdin`, `stdout` and `stderr`, which are `Option`s holding the
  streams that are pipes: `child.stdin.take()`. Its methods are `wait`, `try_wait`,
  `wait_timeout(limit)`, `kill`, `signal(Signal::Term)` and `wait_with_output`. The pipe
  ends are of the types `ChildStdin`, `ChildStdout` and `ChildStderr`.
* Wait for every child. Until a program waits for it, a child that ended stays in the
  system's process table.
* An `ExitStatus` describes how a program ended: `success()`, `code()` (`None` when a signal
  ended it), `signal()` and `check()`. `{}` prints `exit status 2` or `killed by SIGTERM`.
* An `Output` has `status`, `stdout`, `stderr`, `stdout_text` and `stderr_text`.
* `timeout(limit)` sets a time limit on the program for `status`, `output`, `run` and `read`.
  When the limit passes, the program gets `SIGTERM`, then `SIGKILL`, and the result is an
  error of kind `TimedOut`.

### Pipelines and other functions

* A `Pipeline` runs commands connected as `a | b | c`. Its status is that of the first
  command that failed. It has `new`, `then`, `status`, `output` and `run`.
* `process::pipe()` creates a pipe whose ends can be given to children with
  `Stdio::from_child`, as a child's `stdout` can.
* Before a child starts, the output that `println` buffered is written out, so the outputs
  of the two programs stay in order.
* `process::id()`, `parent_id()` and `kill(pid, signal)` return this program's id and its
  parent's id, and send a signal to a process.
* `ExitCode` (`new`, `success`, `failure`, `code`, `is_success`) is a status for `main` to
  return. `exit(code)` ends the program with a status, and `abort()` ends it at once.

## Command-line arguments

`core::cli` turns the `args` of `main` into what the user asked the program to do. It
generates `--help`, `--version` and the error messages from the same description. The
quickest way is a `#[reflect]` struct:

```ebe
use core::cli;
use core::path::PathBuf;

/// Search files for text.
#[reflect]
#[version("0.1.0")]
struct Args {
    /// Match without regard to case
    #[short("i")]
    ignore_case: bool,
    /// Say more; twice for even more
    #[short("v")]
    #[count]
    verbose: u8,
    /// Stop after this many matches
    #[short("m")]
    #[default("100")]
    max_count: u64,
    /// When to use colors
    color: Option<When>,
    /// What to look for
    #[positional]
    pattern: String,
    /// Where to look
    #[positional]
    paths: Vec<PathBuf>,
}

#[reflect]
enum When { Always, Never, Auto }

fn main(args: Vec<String>) {
    let args: Args = cli::parse_or_exit(args.as_slice());   // seek -iv -m5 todo src lib
}
```

```
$ seek --help
Search files for text.

Usage: seek [OPTIONS] <PATTERN> [PATHS]...

Arguments:
  <PATTERN>                    What to look for
  [PATHS]...                   Where to look

Options:
  -i, --ignore-case            Match without regard to case
  -v, --verbose...             Say more; twice for even more
  -m, --max-count <MAX_COUNT>  Stop after this many matches [default: 100]
      --color <COLOR>          When to use colors [possible values: always, never, auto]
  -h, --help                   Print help
  -V, --version                Print version
```

* Each field is an argument named after the field in kebab-case, with its `///` comment as
  the help text.
* A `bool` field is a flag. An integer field marked `#[count]` counts how often the flag is
  given (`-vvv` is 3). A field marked `#[positional]` is given by its position.
* An `Option` field may be left out. A `Vec` field may be given many times, and a positional
  `Vec` takes the remaining arguments. Any other field must be given, unless it has a
  `#[default("..")]` or an `#[env("VAR")]`.
* A field can have a number, `char`, `String` or `PathBuf` type, or an enum of unit
  variants, which takes one of the variants' names.
* `#[short("x")]`, `#[long("name")]`, `#[help("..")]` and `#[value_name("N")]` adjust an
  argument. On the struct, `#[name("..")]`, `#[about("..")]` (or the `///` comment) and
  `#[version("..")]` describe the program.
* A field marked `#[subcommand]` whose type is an enum, or an `Option` of one, makes each
  variant a subcommand, as in `pm add` and `pm remove`. The variant's record fields, or the
  fields of the one struct it holds, are the subcommand's arguments.
* The syntax follows the conventions of most programs. `-abc` is `-a -b -c`. `-n5`, `-n 5`,
  `--count 5` and `--count=5` are the same. `--` ends the options. `-5` is a value when no
  `-5` option exists.
* An error in the arguments ends the program with status 2 (`cli::USAGE`). The message describes the error,
  suggests the closest option for a misspelled one, and shows the usage.
* `cli::parse::<T>`, `cli::parse_or_exit::<T>` and `cli::command_of::<T>` work with any
  `#[reflect]` struct.

The same description can be built by hand, when the arguments are known only while the
program runs, or to avoid reflection:

```ebe
let cli = cli::Command::new("seek")
    .about("Search files for text")
    .arg(Arg::flag("ignore-case").short('i').help("Match without regard to case"))
    .arg(Arg::option("max-count").short('m').value_name("N").default("100"))
    .arg(Arg::positional("pattern").required())
    .subcommand(cli::Command::new("index").about("Build the index"));
let found = cli.parse_or_exit(args.as_slice());
let limit = found.uint("max-count")?.unwrap();          // a cli::Error when it is not a number
if found.flag("ignore-case") { ... }
if let Some((name, sub)) = found.subcommand() { ... }
```

| Type | Methods |
|---|---|
| `Command` | `new`, `about`, `version`, `after_help`, `arg`, `subcommand`, `subcommand_required`, `name`, `parse`, `parse_or_exit`, `usage`, `help` |
| `Arg` | `flag`, `count`, `option` and `positional` create one. `short`, `long`, `help`, `value_name`, `required`, `many`, `default`, `env`, `choices` and `hide` adjust it. |
| `Matches` | `flag`, `count`, `value`, `values`, `is_given`, `int`, `uint`, `float`, `subcommand` |
| `Error` | `kind` (an `ErrorKind`), `message`, `new`, `exit_code`, `exit` |

A command that has both positional arguments and subcommands takes one or the other, and
its usage shows both forms (`seek [OPTIONS] <PATTERN>` and `seek [OPTIONS] <COMMAND>`).
`seek index` runs the subcommand without requiring the pattern, `seek todo` searches for
"todo", and `seek -- index` searches for "index".

So in a `#[reflect]` struct with a `#[subcommand]` field, the `#[positional]` fields must be
optional, and the subcommand must be an `Option`. A struct or a command that no command line
could satisfy panics the first time it is parsed.

`parse` returns the `cli::Error` instead of ending the program. `{}` prints the error as it
would be shown, and `exit()` shows it and ends the program.

## Terminals

`core::term` is for programs that interact with a person at a terminal.

```ebe
use core::io;
use core::term;
use core::term::{Color, Key, Keys, RawMode, Style};

fn main() -> Result<(), io::Error> {
    let error = Style::new().bold().fg(Color::Red);
    eprintln("{} no config found", error.paint_for(term::Stream::Stderr, "error:"));
    for line in term::wrap("a long help text, broken to the width of the terminal", term::width()) {
        println("{}", line);
    }
    let name = term::prompt("name? ")?;
    let password = term::read_password("password: ")?;
    if !term::confirm("continue?", true)? { return Ok(()); }

    let _raw = RawMode::enable()?;            // keys one at a time, until dropped
    let mut keys = Keys::new();
    loop {
        match keys.next()? {
            Key::Char('q') | Key::Esc => break,
            key => print("{}\n", key),          // Up, Ctrl+C, F5, é ...
        }
    }
    Ok(())
}
```

### Detecting a terminal

`stdin_is_terminal()`, `stdout_is_terminal()`, `stderr_is_terminal()` and
`is_terminal(&stream)` return whether a stream is a terminal. `size()` returns the
terminal's `Size` in columns and rows, and `size_of_fd` does the same for a descriptor.
`width()` returns the width to lay text out in: `COLUMNS`, the terminal's width, or 80.

### Colors and styles

A `Style` is built from `fg`, `bg`, `bold`, `dim`, `italic`, `underline` and `reverse`.
`paint(text)` returns a `Painted` value that prints with the style when
`colors_enabled(Stream::Stdout)` is true, and plainly otherwise. So output into a file or a
pipe has no escape sequences. `paint_for` does the same for another `Stream`, and `prefix`
returns the escape sequence alone.

* `NO_COLOR` turns colors off, `CLICOLOR_FORCE` turns them on, and `TERM=dumb` turns them
  off.
* `Color` has the terminal's sixteen named colors, `Ansi256(n)` and `Rgb(r, g, b)`, and its
  own `paint`.

### The cursor, the screen and text width

* Constants such as `RESET`, `CLEAR_SCREEN`, `CLEAR_LINE`, `CLEAR_BELOW`, `HIDE_CURSOR`,
  `SHOW_CURSOR`, `ENTER_ALT_SCREEN`, `LEAVE_ALT_SCREEN` and `LINE_START`, and the functions
  `move_to(row, col)` and `move_up`, return escape sequences to `print`.
* `display_width(text)` counts wide East Asian characters and emoji as two columns, and
  combining marks as zero. `char_width` does the same for one character. `wrap(text, width)`
  and `pad(text, width)` lay text out by this width.

### Raw mode and keys

While a `RawMode` value is alive, keys reach the program one at a time as they are pressed,
without being echoed, and Ctrl-C is a key rather than a signal. Dropping the `RawMode` puts
the terminal back, and so does a panic or `process::exit` while it is alive. These restore
only the settings. A hidden cursor or the alternate screen stays as the program left it.
`RawMode` has `enable`, `enable_fd` and `disable`.

`Keys` (with `new`, `from_fd`, `next` and `next_timeout`) turns the incoming bytes into
`Key`s: `Char`, `Ctrl`, `Alt`, `Enter`, `Tab`, `Backspace`, the arrows, `Home`, `End`,
`PageUp`, `PageDown`, `F(n)` and `Esc`. A lone Esc is told apart from the start of an escape
sequence by waiting 25 ms. `decode_key` decodes a key from bytes. A terminal resize arrives
as `Signal::Winch` (see [Signals](#signals)).

### Prompts and pseudo-terminals

`prompt`, `confirm` (`[Y/n]`) and `read_password` ask the user a question.
`read_password` does not show what is typed.

`Pty` creates a pseudo-terminal. A program started with `open_terminal()` as its streams
sees a terminal, and this program reads what it shows and types into it. This is how
terminal programs are tested. `Pty` also has `open`, `name` and `set_size`, and implements
`Read` and `Write`.

`examples/pick` is a full-screen fuzzy picker built with `core::term`: run it as
`ls | ebe run`.

## Patterns and shell words

`core::glob` matches paths against wildcard patterns, and finds the paths that match:

```ebe
use core::glob;
use core::glob::Pattern;

let sources = Pattern::new("src/**/*.{ebe,md}")?;
println("{}", sources.matches("src/net/tcp.ebe"));     // true
for path in &glob::glob("tests/**/*.ebe")? { println("{}", path); }
```

| Pattern | Matches |
|---|---|
| `*` | any characters within one part of a path |
| `?` | one character |
| `[a-z]`, `[!0-9]` | one character from a set, or not from it |
| `{a,b}` | either of two patterns |
| `**` (as a whole part) | any number of directories |
| `\*` | a literal `*` |

* A name that starts with `.` is matched only by a pattern part that starts with `.`, as in
  shells. So `*` does not match `.git`, and `**` does not descend into it.
* `glob(pattern)` walks from the part of the pattern before its first wildcard, and returns
  the existing paths that match, sorted.
* A `Pattern` has `new`, `matches`, `is_literal` and `as_str`, and `glob::matches(pattern,
  path)` matches without creating one.

`core::shell` reads and writes command lines as a POSIX shell does, without running one:

```ebe
use core::shell;

shell::split("grep -n 'two words' \"a \\\"b\\\"\" # comment")?;   // [grep, -n, two words, a "b"]
shell::quote("it's here");                                   // 'it'\''s here'
shell::join(["rm", "my file.txt"].as_slice());              // rm 'my file.txt'
```

`split` handles single and double quotes, backslashes and comments, and expands nothing:
`$HOME` and `*` stay unchanged. `quote` and `join` write arguments so that a shell, or
`split`, reads them back unchanged. A program that prints commands for a person to paste
needs this.

`examples/seek` is a grep-like tool built from these pieces: a `#[reflect]` argument
struct, `fs::walk` with glob filters, `thread::par_map` and colors on a terminal.
`examples/tasks` is a task runner that uses `Command::from_line`, process groups, time
limits, Ctrl-C passed on through `Signals`, and timestamps.

## Signals

The system sends a program a signal when the user presses Ctrl-C (`Int`), closes the
terminal (`Hup`) or resizes it (`Winch`), or when another program asks it to stop (`Term`).
Most signals end the program unless it asks to receive them. Ebe never interrupts a
program's code to run a signal handler. Instead, the program requests the signals it wants
with a `Signals` value, and reads them when it is ready.

```ebe
use core::io;
use core::signal::{Signal, Signals};

fn main() -> Result<(), io::Error> {
    let mut signals = Signals::new([Signal::Int, Signal::Term, Signal::Hup].as_slice())?;
    loop {
        match signals.wait() {
            Signal::Hup => println("reloading"),
            other => {
                println("stopping on {}", other);
                return Ok(());
            }
        }
    }
}
```

* `wait()` waits for the next signal, `try_next()` does not wait, and `wait_timeout(d)`
  waits at most `d`.
* A `Signals` has a file descriptor (it implements `AsFd`), so a `Poller` can wait on it
  together with sockets and pipes.
* Several `Signals` values may request the same signal, and each one receives it. While any
  of them requests a signal, the signal's default action is suspended. When the last one is
  dropped, the default action applies again. `Kill` and `Stop` cannot be requested.
* `signal::on_interrupt(|| STOP.store(true))` calls a closure on a separate thread at the
  first Ctrl-C or `Term`. Typically the closure sets an `Atomic` flag that makes the work
  stop cleanly. A second Ctrl-C or `Term` ends the program at once with status 130.
* `signal::ignore(Signal::Pipe)` makes a write to a closed pipe an error of kind
  `BrokenPipe`, instead of ending the program. `reset` restores a signal's default action,
  and `raise` sends a signal to the program itself.
* A `Signal` has `number`, `from_number` and `name`.

### Signals on Windows

Windows has no signals, only console events, which arrive as signals:

| Console event | Signal |
|---|---|
| Ctrl-C | `Int` |
| Ctrl-Break | `Quit` |
| closing the console window | `Hup` |
| logging off or shutting down | `Term` |

Other signals reach a `Signals` only from `raise`. On Windows, a `Poller` cannot wait on a
`Signals`, and `ignore` affects only `Int`. A program started by this one can only be ended
(with `Child::kill` or `signal(Signal::Term)`), not sent a signal.

## Networking

`core::net` provides TCP, UDP and Unix sockets through the sockets of the operating system.
Connections read and write with the traits of `core::io`, so everything in
[Readers and writers](#readers-and-writers) applies to them. Every call waits until it is
done, unless the socket is set to non-blocking mode. A server gives each connection a
thread, or passes it to a pool:

```ebe
use core::io;
use core::io::{BufRead, BufReader, Write};
use core::net::{TcpListener, TcpStream};
use core::thread::Pool;

fn serve(client: TcpStream) -> Result<(), io::Error> {
    let mut client = BufReader::new(client);         // lines, and still written through
    while let Some(line) = client.read_line()? {
        client.write_str(format("you said {}\n", line).as_str())?;
    }
    Ok(())                                           // the connection closes when it is dropped
}

fn main() -> Result<(), io::Error> {
    let listener = TcpListener::bind("127.0.0.1", 8080)?;
    let pool = Pool::new(8);
    loop {
        let client = listener.accept()?;
        pool.run_with(client, |client| { let _ = serve(client); });
    }
}
```

### Addresses

`Ipv4Addr`, `Ipv6Addr` and `IpAddr` are the addresses of machines, and a `SocketAddr` is a
port on a machine. Each has `parse` (for `"10.0.0.1"`, `"::1"` or `"[::1]:8080"`) and prints
in the usual form, IPv6 in its short form. `net::resolve(host, port)` lists the addresses
that a host name resolves to.

### TCP

* `TcpListener::bind(host, port)` listens for connections. `"127.0.0.1"` accepts programs on
  this machine only, and `""` accepts every address of the machine, IPv4 and IPv6. Port 0
  lets the system pick a port, and `port()` or `local_addr()` returns it.
* `accept()` waits for the next connection, and `incoming()` yields connections to a `for`
  loop. `bind_addr(address)` takes a `SocketAddr`. A listener also has `set_nonblocking` and
  `try_clone`.
* `TcpStream::connect(host, port)` takes a name or a number, and tries each address the name
  resolves to. `connect_timeout(host, port, duration)` fails after the duration.
  `connect_addr` and `connect_addr_timeout` take a `SocketAddr`.
* A connection implements `Read` and `Write`. `shutdown(Shutdown::Write)` signals that
  nothing more will be sent, while the reply can still be read.
* `set_read_timeout`, `set_write_timeout` and `set_timeout` take an `Option<Duration>`. A
  read or write that takes longer fails with an error of kind `TimedOut`.
* `try_clone()` returns a second handle, so one thread can read while another writes.
* `set_nodelay`, `set_keepalive`, `set_ttl`, `set_nonblocking`, `peek`, `take_error`,
  `peer_addr` and `local_addr` do what their names say.

### UDP

* `UdpSocket::bind(host, port)` creates a socket. `bind_addr` takes a `SocketAddr`.
* `send_to(bytes, address)` sends a message. `recv_from(buffer)` receives one, and returns
  its length and its sender. `send_to_host(bytes, host, port)` takes a host name.
* After `connect(address)`, `send` and `recv` need no address.
* `set_broadcast`, `set_ttl`, `join_multicast_v4`, `join_multicast_v6` and their `leave_`
  counterparts set socket options. A UDP socket has the same timeouts as a stream.

### Interfaces and Unix sockets

* `interfaces()` lists the addresses of this machine's network interfaces. Each `Interface`
  has a `name`, `index`, `ip` and `netmask` (and `prefix_len()`), an IPv4 `broadcast`
  address where the interface has one, and whether it is `up` or `loopback`. A game can
  find the local networks to announce itself on this way. In the browser, the list is
  empty.
* Unix sockets connect programs on this machine through a path. `UnixListener::bind(path)`
  and `accept()` accept connections, `UnixStream::connect(path)` connects, and
  `UnixStream::pair()` creates two connected ends. The path remains after the listener is
  gone.

### Network errors

Failures are an `io::Error` with a kind, such as `ConnectionRefused`, `AddressInUse`,
`NotResolved`, `TimedOut` or `BrokenPipe`. The error's detail is the address it is about
(`127.0.0.1:8080: connection refused`). Writing to a connection that the other side has
closed returns such an error, and does not end the program.

Sockets are `Send`. A closure passed to `thread::spawn` or `Pool::run` can capture a
connection and give it away. `spawn_with` and `run_with` pass it as an argument instead.

`examples/server` is a small server built this way.

### Many connections on one thread

A `core::io::Poller` waits until one of many file descriptors is ready, so that one thread
can serve any number of connections. Each source is added with a key and the readiness it
is watched for, its `Interest`. `wait` fills a list of events, each with the key of a source
that is ready and what it is ready for:

```ebe
use core::io;
use core::io::{ErrorKind, Event, Interest, Poller, Read, Write};
use core::net::{TcpListener, TcpStream};

fn main() -> Result<(), io::Error> {
    let listener = TcpListener::bind("127.0.0.1", 8080)?;
    listener.set_nonblocking(true)?;
    let poller = Poller::new()?;
    poller.add(&listener, 0, Interest::readable())?;
    let mut clients: Vec<Option<TcpStream>> = Vec::new();
    clients.push(None);                              // key 0 is the listener
    let mut events: Vec<Event> = Vec::new();
    loop {
        poller.wait(&mut events, None)?;
        for event in events.iter() {
            if event.key == 0 {
                let client = listener.accept()?;
                client.set_nonblocking(true)?;
                poller.add(&client, clients.len(), Interest::readable())?;
                clients.push(Some(client));
            } else if let Some(client) = &mut clients[event.key] {
                let mut room: [u8; 1024] = [0; 1024];
                match client.read(room.as_mut_slice()) {
                    Ok(0) => { clients[event.key] = None; }      // gone: dropping closes it
                    Ok(n) => client.write_all(room.as_slice()[0..n])?,
                    Err(e) => if e.kind != ErrorKind::WouldBlock { return Err(e); },
                }
            }
        }
    }
}
```

* The poller reports a source whenever it is ready, until it is no longer ready. Data that
  is not read stays readable. Set sources to non-blocking with `set_nonblocking(true)`, and
  read or write until an error of kind `WouldBlock` signals that there is no more for now.
* `Interest::readable()`, `writable()` and `both()` set what a source is watched for.
* An `Event` has `key`, `readable`, `writable`, `hangup` (the other side has closed) and
  `error`. A source that is ready both ways may produce two events.
* `modify(&source, key, interest)` changes what a source is watched for, and
  `delete(&source)` stops watching it.
* Anything with a file descriptor can be watched: sockets, files and standard input.
  `add_fd`, `modify_fd` and `delete_fd` take the descriptor number itself.
* `wait(&mut events, Some(duration))` stops waiting after the duration and returns zero
  events.
* `poller.waker(key)` returns a `Waker`, which other threads use to end a wait early. The
  wait then returns an event with that key. A `Waker` can be cloned, and a `wake` that comes
  before the wait is kept for that wait.

`examples/chat` is a chat room served this way. It also holds the data that a slow reader
cannot take yet, until the poller reports room.

## URLs and HTTP

`core::url::Url` reads and writes URLs as RFC 3986 defines them. `Url::parse(text)` takes
an absolute URL and fails with a `url::ParseError` that describes the problem.
`join(reference)` resolves a link relative to the URL, as a browser does. The parts keep
their `%XX` escapes:

```ebe
let url = Url::parse("https://example.com/docs/intro?lang=en#start")?;
url.scheme();                  // "https"
url.host();                    // "example.com" (an IPv6 address comes without brackets)
url.port_or_default();         // Some(443)
url.path();                    // "/docs/intro"
url.query_value("lang");       // Some("en"), decoded; query_pairs() gives them all
url.join("../faq")?;           // https://example.com/faq
```

A `Url` also has `username`, `password`, `port`, `query`, `fragment`, `add_query_pair`,
`set_query`, `set_path`, `set_fragment`, `request_target`, `host_header` and `{}`.
`url::default_port` returns the default port of a scheme.

`core::encoding` encodes text for URLs and other uses (see
[Encoding, digests and compression](#encoding-digests-and-compression)).

### HTTP clients

`core::http` implements HTTP/1.1 over the connections of `core::net`. `http::get(url)` makes
one request. A `Client` keeps a connection to each server open for the next request,
follows up to five redirects, and has time limits for connecting and for each read:

```ebe
use core::http;
use core::http::{Client, Request};

fn main() -> Result<(), http::Error> {
    let page = http::get("http://example.com/")?;
    println("{} {}", page.status, page.text_body()?);

    let client = Client::new();
    let reply = client.send(Request::post("http://localhost:8080/notes")?
        .header("Content-Type", "text/plain")
        .body_str("remember the milk"))?;
    println("{}", reply.status);
    Ok(())
}
```

* A `Request` has a `method`, a `url`, `headers` and a `body`. `Request::get`, `post`,
  `put`, `delete` and `head` start one, and `header`, `body_str`, `body_bytes` and `form` add
  to it.
* A `Response` has a `status`, a `reason`, `headers` and a `body`. `text_body()` reads the
  body as text.
* `client.open(request)` returns a `Streaming` response, whose body has not been read yet.
  It implements `Read`, so `io::copy(&mut response, &mut file)` saves a download of any
  size.
* `Headers` compare names without regard to case. They have `get`, `get_all`, `set`, `add`,
  `remove` and `has_token("Connection", "close")`.
* `Client::new()` returns a client whose settings are changed with `timeout`,
  `connect_timeout`, `max_redirects`, `limits`, `user_agent` and `connector`. A client also
  has `get` and `send`.
* The connector opens the connections. The client's own connector connects over TCP and
  supports `http` and `ws` URLs. `https` needs a connector that speaks TLS (see
  [Encrypted connections](#encrypted-connections-tls-and-https)).
* Failures are an `http::Error`: `Io(io::Error)` for the connection (so `?` converts an
  `io::Error` into one), and `BadUrl`, `Malformed`, `TooLarge`, `TooManyRedirects` and
  `Unsupported`.
* A header is never sent when its value contains a line break or a NUL byte, or when its name
  is not a token. So text from outside the program cannot add headers. The client fails with
  `Malformed` before it sends anything, and a server answers 500 instead of sending the
  handler's response.

### HTTP servers

A `Server` answers requests with a handler, a `sync` closure from a `&Request` to a
`Response`, on a pool of threads:

```ebe
use core::http::{Response, Server};

fn main() {
    let server = Server::bind("127.0.0.1", 8080).unwrap();
    let _ = server.serve(8, |request| {
        if request.path() == "/hello" {
            let name = request.url.query_value("name").unwrap_or(String::from("you"));
            return Response::text(200, format("hello {}", name).as_str());
        }
        Response::text(404, "nothing here")
    });
}
```

* A connection carries one request after another (keep-alive) until the client closes it or
  asks to close it. HTTP/1.0 clients get one response per connection.
* `Response::text`, `html`, `json`, `bytes(status, content_type, body)` and `redirect`
  create responses, and `header` adds headers. The server adds `Date`, `Content-Length` and
  `Connection: close`.
* A request that breaks the protocol, or is larger than the server's `Limits` allow, is
  answered with 400, 413 or 431, and the connection is closed. A head that contains a NUL
  byte, or a carriage return that does not end a line, breaks the protocol. The client
  applies the same rule to responses.
* `Server::from_listener` uses an existing listener. `port` and `local_addr` return where
  the server listens.
* `server.handle()` returns a `ServerHandle` for another thread. After `stop()`, `serve`
  finishes the requests it is answering and returns `Ok(())`, as in
  `signal::on_interrupt(|| handle.stop())`. `is_stopped()` returns whether it was stopped.
* For other ways of accepting connections, `http::serve_connection(stream, limits,
  &handler)` answers the requests of one connection. It is built from
  `parse_request_head`, `parse_response_head`, `BodyReader`, `write_response` and
  `write_chunk`, which are public too.
* `core::http` also has the traits `Stream` and `Connector`, `TcpConnector`, `Connection`,
  `connect_tcp`, `Method`, `format_date` and `reason_phrase`.

#### Connections and time limits

A thread of the pool is busy with a connection only while it reads and answers a request.
The thread that calls `serve` holds the waiting connections, and passes one to the pool when
the whole head of a request has arrived. So connections that send nothing, or send slowly,
do not keep a thread from the others. A body that arrives slowly, or a slow handler, does
keep its thread for that time.

| Setting | Default | Effect |
|---|---|---|
| `idle_timeout` | 60 s | Closes a connection that waits this long between requests. |
| `head_timeout` | 10 s | Answers 408 when a head is not complete this long after its first byte. |
| `timeout` | 30 s | Limits each read of a body and each write of a response. |
| `max_connections` | 1024 | Limits the open connections. One more closes the connection that has waited longest between requests, or is answered with 503 when none is waiting. |

### WebSocket

`core::http::ws` implements WebSocket (RFC 6455): messages in both directions over one
connection, after an HTTP handshake. `ws::connect(url)` connects to a `ws:` URL.
`ws::accept(stream)` answers the handshake on a connection that a server accepted, and
`ws::accept_head` does the same when the head of the request was already read:

```ebe
use core::http;
use core::http::ws;
use core::http::ws::Message;
use core::net::TcpListener;
use core::thread;

fn main() -> Result<(), http::Error> {
    let listener = TcpListener::bind("127.0.0.1", 9001)?;
    loop {
        let stream = listener.accept()?;
        thread::spawn_with(stream, |stream| {
            let mut socket = ws::accept(stream).unwrap();
            while let Ok(Some(message)) = socket.recv() {
                match message {
                    Message::Text(text) => { let _ = socket.send_text(format("echo {}", text).as_str()); }
                    Message::Binary(bytes) => { let _ = socket.send_binary(bytes.as_slice()); }
                    Message::Close(_, _) => {}
                }
            }
        }).detach();
    }
}
```

* `recv()` returns the next `Message` (`Text`, `Binary` or `Close(code, reason)`), and
  `None` once the socket is closed. It joins messages that arrive in pieces, answers pings,
  and ignores pongs.
* `send_text`, `send_binary`, `send(message)` and `ping(payload)` send messages.
  `close(code, reason)` closes the socket and waits for the other side to close too.
  `is_closed` returns whether the socket is closed.
* `ws::NORMAL`, `GOING_AWAY`, `PROTOCOL_ERROR`, `TOO_BIG` and the other close codes are
  constants.
* When the other side breaks the protocol, the socket is closed with the matching code and
  `recv` returns an error of kind `InvalidData`. Examples are an unmasked frame from a
  client, text that is not UTF-8, and a message larger than `set_max_message` allows
  (16 MiB by default).
* `ws::connect_with(url, &connector)` takes a `Connector`, such as the one from the `tls`
  package for `wss:` URLs.
* `ws` also has `handshake`, `accept_key` and `is_upgrade`, for handling the handshake by
  hand.

### Encrypted connections: TLS and HTTPS

`core` has no TLS. HTTPS and `wss:` URLs need the vendor package `tls`, which encrypts
connections with OpenSSL 3 and provides a `Connector` for `http::Client` and
`ws::connect_with`. A project depends on it as on any
[vendor package](../packages-and-native/dependencies.md#vendor-packages):

```toml
[dependencies]
tls = { vendor = true }
```

```ebe
use core::http;
use core::http::Client;
use tls;

fn main() -> Result<(), http::Error> {
    let client = Client::new().connector(tls::https()?);
    let page = client.get("https://example.com/")?;
    println("{}", page.status);
    Ok(())
}
```

The [`tls` API reference](/api/tls/) describes the connector, the server-side `Acceptor`
and how to install OpenSSL. `vendor/tls/examples/fetch` is a small command-line HTTP client.

## Encoding, digests and compression

`core::encoding` has `base64_encode` and `base64_decode` (and `base64url_encode` for URLs
and file names), `hex_encode` and `hex_decode`, `percent_encode`, `percent_encode_except`
and `percent_decode`, and `form_encode` and `form_decode`, in which `+` stands for a space.
`is_unreserved` returns whether a byte stands for itself anywhere in a URL: a letter, a
digit, `-`, `.`, `_` or `~`.

`core::digest` has these functions:

* `sha256(bytes)`, and `sha1(bytes)`, which is broken for security and is provided for the
  protocols that still require it
* the incremental `Sha256` and `Sha1`, with `new`, `update` and `finish`
* `hmac_sha256(key, message)`, for signing tokens and messages
* `equal_in_constant_time`, which compares digests without revealing anything to an
  attacker through how long the comparison takes

`core::compress` has these functions:

* `inflate` (raw DEFLATE), `inflate_prefix`, `zlib_decompress` and `gzip_decompress`, which
  verify the data with its checksum
* `deflate(data, level)`, `zlib_compress` and `gzip_compress`, with levels 0 to 9 as in zlib
  and output about the size zlib produces, and the constant `DEFAULT_LEVEL`
* the checksums `crc32`, `Crc32` and `adler32`
* the error type `compress::Error`

`core::zip` reads and writes ZIP archives with stored and DEFLATE entries, checked with
CRC-32:

* `Archive::open(path)` and `Archive::new(bytes)` open an archive. An `Archive` has
  `entries`, `len`, `find`, `read(index)`, `read_file(name)` and `read_text(name)`.
* An `Entry` has `name`, `method` (a `Method`), `size`, `compressed_size`, `crc32` and
  `is_dir`.
* A `Writer` has `new`, `set_level`, `add(name, bytes, method)`, `add_dir` and `finish`. The
  same entries always produce the same bytes.
* `zip::xor(bytes, key)` XORs every byte with a one-byte key, in place. Some games do this
  to their archives so that they do not open as ZIP files at a glance. Applying it twice
  restores the bytes.
* Failures are a `zip::Error`.
* zip64 and encryption are not supported.

## Threads and synchronization

[Threads](threads.md) describes `core::thread` and `core::sync`. Their main items:

* `core::thread`: `spawn`, `spawn_with`, `Builder` (`new`, `name`, `stack_size`, and
  `spawn`, which returns a `Result`), `JoinHandle` (`join`, `detach`, `is_finished`),
  `yield_now`, `current_id`, `current_name` and `available_parallelism`.
* Jobs on the shared threads: `submit`, `JobBuilder` (`new`, `priority`, `after`, `group`,
  `submit`), `Job` (`wait`, `is_done`, `cancel`), `JobGroup` (`new`, `total`, `finished`,
  `progress`, `is_done`, `wait`, `cancel`, `is_cancelled`), `Priority`, `job_cancelled`,
  `job_threads`, `on_main_thread` and `run_main_jobs`. The parallel loops are `par_map`,
  `par_for_each` and `par_chunks_mut`.
* Pools: `Pool` (`new`, `for_all_processors`, `run`, `run_with`, `submit`, `threads`,
  `for_each`, `chunks_mut`) and `Task` (`wait`, `is_done`).
* `Atomic<T>`: `new`, `load`, `store`, `swap`, `compare_exchange`, `fetch_add`, `fetch_sub`,
  `fetch_and`, `fetch_or`, `fetch_xor` and `into_inner`.
* `Arc<T>`: `new`, `new_cyclic`, `clone`, `share`, `downgrade`, `strong_count`,
  `weak_count`, `ptr_eq` and `as_ref`.
* `Weak<T>`: `new`, `upgrade`, `clone`, `share` and `ptr_eq`.
* Locks: `Mutex<T>` (`new`, `lock`, `try_lock`, `with`, `into_inner`), `RwLock<T>` (`new`,
  `read`, `write`, `into_inner`), `Condvar` (`new`, `wait`, `wait_timeout`, `notify_one`,
  `notify_all`) and `Once` (`new`, `call`, `is_done`).
* Channels: `channel::<T>()` and `bounded::<T>(n)`, `Sender<T>` (`send`, `clone`) and
  `Receiver<T>` (`recv`, `try_recv`, `recv_timeout`, `is_closed`, and `for`).

## Calling the system

* `core::os` is for code that calls the system directly. It has `errno` and `set_errno`,
  the error codes (`ENOENT`, `EAGAIN`, `ECONNREFUSED` and others), `cstring(text)`, the
  unchecked `c_bytes(ptr)`, and `Fd` (`from_raw`, `raw`, `into_raw`, `try_clone`, `read`,
  `write`, `write_all`, `close`).
* `core::dylib::Library` loads a shared library while the program runs and finds the
  addresses of the names in it, with `open(path)`, `this_program()` and `symbol(name)`. It
  uses `dlopen` and `dlsym`, or `LoadLibraryA` and `GetProcAddress` on Windows. A library
  stays loaded until the program ends. An Ebe library is built with `[lib]` and `#[export]`
  (see [Exporting a function by name](calling-c.md#exporting-a-function-by-name)).
* `core::hot` keeps values alive across the restarts of `ebe watch`, with
  `keep(name, &mut value)`, `restore(name, &mut value)` and `active()` (see
  [Watching](../getting-started.md#watching)).
