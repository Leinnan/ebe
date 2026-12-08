# The core library

| Item | Summary |
|---|---|
| `Vec<T>` | `new`, `with_capacity`, `len`, `is_empty`, `capacity`, `reserve`, `push`, `pop`, `insert`, `remove`, `swap_remove`, `dedup`, `Vec::concat(parts)`, `truncate`, `clear`, `resize`, `resize_with`, `extend` (from an iterator), `extend_from_slice`, `append`, `split_off`, `drain(range)`, `as_slice`, `as_mut_slice`, `retain`, `into_iter`; the methods of `[T]` and `[mut T]`; indexing, slicing and `for`. `drain` takes `a..b` or `a..=b` and removes those elements at once. |
| `String` | `new`, `from`, `from_utf8`, `from_utf8_lossy`, `with_capacity`, `capacity`, `reserve`, `push_str`, `push_char`, `push_byte`, `insert`, `insert_str`, `pop`, `remove`, `retain`, `as_str`, `into_bytes`, `len`, `is_empty`, `truncate`, `clear`, and the methods of `str`. |
| `[T]` | `len`, `is_empty`, indexing, slicing, `for`; `iter`, `get`, `first`, `last`, `contains`, `index_of`, `starts_with`, `ends_with`, `split_at`, `split_first`, `split_last`, `to_vec`, `is_sorted`, `binary_search`, `binary_search_by`, `binary_search_by_key`, `chunks`, `windows`. An array and a `Vec` have them too. |
| `[mut T]` | The methods of `[T]`, and `iter_mut`, `get_mut`, `first_mut`, `last_mut`, `swap`, `reverse`, `fill`, `sort`, `sort_by`, `sort_by_key`. A mutable array and a `Vec` have them too. |
| `str` | `from_utf8`, `is_empty`, `is_char_boundary`, `slice(start, end)`, `get_slice`, `find`, `rfind`, `contains`, `starts_with`, `ends_with`, `strip_prefix`, `strip_suffix`, `trim`, `trim_start`, `trim_end`, `trim_matches`, `trim_start_matches`, `trim_end_matches`, `split_once`, `rsplit_once`, `join`, `replace`, `repeat`, `to_upper`, `to_lower`, `eq_ignore_ascii_case`, `to_string`, `parse_int`, `parse_uint`, `parse_uint_radix`, `parse_float` (a `Result` whose error, `core::ParseIntError` with its `kind()` or `core::ParseFloatError`, says why); iterators: `split`, `splitn`, `rsplit`, `lines`, `split_whitespace`, `chars` (with `rev` and `rest`), `char_indices`. What is searched for is a `str` or a `char` (`core::Pattern`). Offsets count bytes. Case conversion is ASCII. |
| `char` | `is_digit`, `is_alphabetic`, `is_alphanumeric`, `is_whitespace`, `is_uppercase`, `is_lowercase`, `to_upper`, `to_lower`, `to_digit` (ASCII); `core::char_from(code)`. |
| `Map<K, V>` | Hash map: `new`, `with_capacity`, `reserve`, `from_iter` (and `collect`), `len`, `is_empty`, `insert`, `get`, `get_mut`, `get_or_insert`, `get_or_insert_with`, `contains_key`, `remove`, `retain`, `extend`, `clear`; iterators: `iter`, `iter_mut`, `keys`, `values`, `values_mut` (by reference), `into_iter`, `into_keys`, `into_values` (giving the map up). Keys are hashed with a seed chosen at random for each run, so the order of iteration differs between runs (and a program cannot be sent keys that all collide); `EBE_HASH_SEED=<number>` fixes the seed. |
| `Set<T>` | Hash set: `new`, `with_capacity`, `reserve`, `from_iter`, `from_slice`, `len`, `is_empty`, `insert`, `remove`, `contains`, `clear`, `extend`, `retain`, `iter`, `into_iter`, `to_vec`, `union`, `intersection`, `difference`, `is_subset`. |
| `SortedMap<K, V>` | A map that keeps its keys in order by `<`, in sorted vectors (a binary search to find a key; inserting moves the ones after it): `new`, `with_capacity`, `len`, `is_empty`, `insert`, `get`, `get_mut`, `get_or_insert_with`, `contains_key`, `remove`, `first`, `last`, `pop_first`, `pop_last`, `range(start, end)` (keys at least `start` and below `end`), `iter` (with `rev`), `keys`, `values`, `values_mut`, `into_iter`, `retain`, `extend`, `clear`, `collect`. `{}` prints it in order. |
| `SortedSet<T>` | A set kept in order the same way: `new`, `with_capacity`, `len`, `is_empty`, `insert`, `remove`, `contains`, `first`, `last`, `pop_first`, `pop_last`, `range(start, end)`, `iter`, `into_vec`, `union`, `intersection`, `difference`, `is_subset`, `retain`, `extend`, `clear`, `collect`; indexing, `for`, and the methods of `[T]`. |
| `Deque<T>` | Double-ended queue (a ring buffer): `new`, `with_capacity`, `from_iter`, `len`, `is_empty`, `push_back`, `push_front`, `pop_back`, `pop_front`, `front`, `back`, `get`, `get_mut`, `contains`, `append`, `clear`, `iter`, `into_vec`. |
| `Heap<T>` | Priority queue, greatest first by `<`: `new`, `from_iter`, `len`, `is_empty`, `push`, `pop`, `peek`, `clear`, `iter`, `into_sorted_vec`. `Reverse::new(value)` turns the order around, so a `Heap<Reverse<T>>` hands out the least first. |
| `Box<T>` | A value on the heap: `new`, `into_inner`, `as_ref`, `as_mut`, and what it holds through it. See [*Box*](generics-and-traits.md#box). |
| `Deref`, `DerefMut` | `deref`, `deref_mut`: what `*value` is, and where methods and fields are looked for next. See [*Deref*](generics-and-traits.md#deref-a-value-that-stands-for-another). |
| `Iterator` | `next`; `map`, `filter`, `filter_map`, `enumerate`, `zip`, `take`, `skip`, `step_by`, `chain`, `flat_map`, `flatten`, `take_while`, `skip_while`, `map_while`, `scan`, `inspect`, `cycle`, `peekable`; `fold`, `each`, `find`, `position`, `any`, `all`, `count`, `collect`, `partition`, `last`, `nth`, `min`, `max`, `min_by_key`, `max_by_key`, `min_by`, `max_by`, `sum`, `sum_from`, `product`: see [*Iterators*](generics-and-traits.md#iterators). `rev` on ranges and on `iter()` of a `Vec` or view. `core::unzip(pairs)`. |
| `FromIterator<A>` | `from_iter(items)`: what `collect` makes. `Vec`, `Set`, `Map` (of pairs), `Deque`, `Heap` and `String` (of `char`s or `str`s) implement it, so `Set::from_iter(items)` works as well. |
| `Default`, `One` | `T::default()`: zero, `false`, `""`, `'\0'`, `None` and empty collections; `core::default_of::<T>()` says the type. `T::one()` and `core::one_of::<T>()` for numbers, which `product` starts from. Neither is derived. |
| `core::Range`, `core::RangeInclusive` | What `a..b` and `a..=b` are outside a `for` header or an index: iterators over integers, with `len`, `is_empty`, `contains` and `rev`. |
| `Option<T>` | `is_some`, `is_none`, `unwrap`, `expect`, `unwrap_or`, `unwrap_or_else`, `unwrap_or_default`, `ok_or`, `ok_or_else`, `take`, `as_ref`, `as_mut`, `get_or_insert_with`, `map`, `map_or`, `map_or_else`, `and_then`, `or`, `or_else`, `xor`, `filter`, `zip`, `is_some_and`, `is_none_or`. |
| `Result<T, E>` | `is_ok`, `is_err`, `unwrap`, `expect`, `unwrap_err`, `expect_err`, `unwrap_or`, `unwrap_or_else`, `unwrap_or_default`, `ok`, `err`, `as_ref`, `map`, `map_err`, `map_or`, `map_or_else`, `and`, `and_then`, `or`, `or_else`, `is_ok_and`, `is_err_and`. |
| `core::io` | `stdin`, `stdout`, `stderr` (`Stdin`, `Stdout`, `Stderr`), `read_line`; the traits `Read`, `Write`, `BufRead`, `Seek` (`seek`, `rewind`, `stream_position`, with `SeekFrom`), `AsFd`; `BufReader`, `BufWriter`, `Cursor`, `copy`; `io::Error` (`kind`, `code`, `detail`, `new`, `from_code`, `last`, `is`) and `ErrorKind`; `Poller` (`new`, `add`, `modify`, `delete`, `add_fd`, `modify_fd`, `delete_fd`, `wait`, `waker`), `Interest`, `Event`, `Waker` (`wake`, `clone`). See *Text, bytes, and I/O* and *Many connections on one thread*. |
| `core::net` | `Ipv4Addr`, `Ipv6Addr`, `IpAddr`, `SocketAddr` (`parse`, `{}`), `resolve`; `TcpListener` (`bind`, `bind_addr`, `local_addr`, `port`, `accept`, `incoming`, `set_nonblocking`, `try_clone`), `TcpStream` (`connect`, `connect_timeout`, `connect_addr`, `connect_addr_timeout`, `shutdown`, `set_read_timeout`, `set_write_timeout`, `set_timeout`, `set_nodelay`, `set_keepalive`, `set_ttl`, `set_nonblocking`, `peek`, `try_clone`, `take_error`, `peer_addr`, `local_addr`, and `Read`/`Write`), `UdpSocket` (`bind`, `bind_addr`, `send_to`, `send_to_host`, `recv_from`, `connect`, `send`, `recv`, timeouts, `set_broadcast`, `set_ttl`, multicast), `UnixListener`, `UnixStream` (`connect`, `pair`), `Shutdown`; `interfaces()` and `Interface` (`prefix_len`): see *Networking*. |
| `core::url` | `Url` (`parse`, `join`, `scheme`, `username`, `password`, `host`, `port`, `port_or_default`, `path`, `query`, `fragment`, `query_pairs`, `query_value`, `add_query_pair`, `set_query`, `set_path`, `set_fragment`, `request_target`, `host_header`, `{}`), `ParseError`, `default_port`: see *URLs and HTTP*. |
| `core::app` | `name`, `id`, `version`, `icon_png`: what `[metadata]` in `ebe.toml` says about the running program; `resource_dir`: where its resources are, bundled or not (see [*Packages, Dependencies & Native C*](../packages-and-native.md)). |
| `core::encoding` | `base64_encode`, `base64_decode`, `base64url_encode`, `hex_encode`, `hex_decode`, `percent_encode`, `percent_encode_except`, `percent_decode`, `form_encode`, `form_decode`, `is_unreserved`. |
| `core::http` | `get`, `Client` (`new`, `get`, `send`, `open`, `timeout`, `connect_timeout`, `max_redirects`, `limits`, `user_agent`, `connector`), `Request`, `Response`, `Streaming`, `Method`, `Headers`, `Server` (`bind`, `serve`, `port`, `limits`, `timeout`), `serve_connection`, `Limits`, the traits `Stream` and `Connector`, `TcpConnector`, `Connection`, `connect_tcp`, the parsers and `BodyReader`, `format_date`, `reason_phrase`, `http::Error`: see *URLs and HTTP*. |
| `core::http::ws` | `connect`, `connect_with`, `accept`, `accept_head`, `handshake`, `accept_key`, `is_upgrade`, `WebSocket` (`send`, `send_text`, `send_binary`, `ping`, `recv`, `close`, `is_closed`, `set_max_message`), `Message`, close codes: see *WebSocket*. |
| `core::digest` | `sha1`, `sha256`, `Sha1`, `Sha256`, `hmac_sha256`, `equal_in_constant_time`. |
| `core::compress` | `inflate` (raw DEFLATE), `inflate_prefix`, `zlib_decompress`, `gzip_decompress` (checked with their checksums); `deflate(data, level)`, `zlib_compress`, `gzip_compress`, `DEFAULT_LEVEL` (levels 0 to 9 as zlib's, about zlib's sizes); `crc32`, `Crc32`, `adler32`, `compress::Error`. |
| `core::zip` | `Archive::open(path)`, `Archive::new(bytes)`, `entries`, `len`, `find`, `read(index)`, `read_file(name)`, `read_text(name)`; `Entry` (`name`, `method`, `size`, `compressed_size`, `crc32`, `is_dir`), `Method`, `zip::Error`; `Writer` (`new`, `set_level`, `add(name, bytes, method)`, `add_dir`, `finish`), `xor(bytes, key)`. Stored and DEFLATE entries, CRC-checked; written archives are the same bytes for the same entries; no zip64 or encryption. |
| `core::fs` | `read`, `read_to_string`, `write`, `write_str`, `append`, `write_atomic`; `File` (`open`, `create`, `create_new`, `append`, `options`, `from_fd`, `path`, `metadata`, `set_len`, `sync_all`, `set_permissions`, `lock`, `lock_shared`, `try_lock`, `try_lock_shared`, `unlock`, `try_clone`, `close`, `into_raw`, `into_fd`; `Read`, `Write`, `Seek`), `OpenOptions` (`read`, `write`, `append`, `truncate`, `create`, `create_new`, `mode`, `open`); `metadata`, `symlink_metadata`, `Metadata` (`file_type`, `is_file`, `is_dir`, `is_symlink`, `len`, `permissions`, `modified`, `accessed`, `changed`, `created`, `uid`, `gid`, `links`, `inode`, `device`, `blocks`), `FileType`, `Permissions` (`from_mode`, `mode`, `set_mode`, `readonly`, `set_readonly`, `{}` as `rw-r--r--`); `exists`, `try_exists`, `is_file`, `is_dir`, `set_permissions`, `set_times`, `set_modified`, `remove_file`, `rename`, `copy`, `hard_link`, `symlink`, `read_link`, `canonicalize`; `create_dir`, `create_dir_all`, `remove_dir`, `remove_dir_all`, `read_dir` (`ReadDir`, `DirEntry`: `path`, `into_path`, `file_name`, `file_type`, `metadata`), `list_dir`; `walk` (`Walk`: `max_depth`, `min_depth`, `follow_links`, `skip_hidden`, `sorted`, `prune`; `WalkEntry`: `path`, `into_path`, `file_name`, `depth`, `file_type`, `is_symlink`, `metadata`); `TempDir` (`new`, `new_in`, `path`, `join`, `keep`, `close`), `TempFile` (`new`, `new_in`, `with_prefix`, `path`, `file`, `persist`, `keep`). See *Files and directories*. |
| `core::path` | `Path` (`new`, `as_str`, `is_absolute`, `is_relative`, `is_empty`, `components`, `file_name`, `file_stem`, `extension`, `parent`, `ancestors`, `join`, `with_extension`, `with_file_name`, `starts_with`, `ends_with`, `strip_prefix`, `normalize`, `to_path_buf`), `PathBuf` (`new`, `from`, `from_string`, `push`, `pop`, `set_file_name`, `set_extension`, `as_path`, `into_string`, and the methods of `Path`), `Component`, `AsPath`: see *Paths*. |
| `core::env` | `var`, `has_var`, `vars`, `set_var` and `remove_var` (unchecked), `current_dir`, `set_current_dir`, `temp_dir`, `home_dir`, `cache_dir`, `config_dir`, `config_local_dir`, `data_dir`, `data_local_dir`, `executable_dir`, `preference_dir`, `runtime_dir`, `state_dir`, `audio_dir`, `desktop_dir`, `document_dir`, `download_dir`, `font_dir`, `picture_dir`, `public_dir`, `template_dir`, `video_dir`, `ProjectDirs` (`from`, `from_path`, `project_path`, `cache_dir`, `config_dir`, `config_local_dir`, `data_dir`, `data_local_dir`, `preference_dir`, `runtime_dir`, `state_dir`), `current_exe`, `hostname`, `username`, `locale`, `OS`, `ARCH`: see *The environment*. Arguments are a parameter of `main`. |
| `core::time` | `unix_seconds`, `unix_millis`, `unix_nanos`, `sleep(duration)`; `Duration` (`from_secs`, `from_millis`, `from_micros`, `from_nanos`, `from_secs_f64`, `zero`, `max`, `as_secs`, `as_millis`, `as_micros`, `as_nanos`, `as_secs_f64`, `subsec_nanos`, `is_zero`, `times`, `divided`, `+`, `-`, comparison, `{}` as `1.5s`); `Instant` (`now`, `elapsed`, `since`, `remaining`, `Instant + Duration`, `Instant - Instant`); `SystemTime` (`now`, `unix_epoch`, `from_unix`, `unix_seconds`, `subsec_nanos`, `duration_since`, `elapsed`, `to_utc`, `to_local`, `+` and `-` with a `Duration`, comparison, `{}` as RFC 3339 in UTC); `Date` (`new`, `from_days`, `parse`, `year`, `month`, `day`, `ordinal`, `weekday`, `days_since_epoch`, `add_days`, `days_until`, `at`), `DateTime` (`date`, `hour`, `minute`, `second`, `nanos`, `offset`; `from_system_time`, `to_system_time`, `to_offset`, `to_utc`, `to_local`, `weekday`, `parse_rfc3339`, `format`, `+`/`-` with a `Duration`), `Month`, `Weekday`, `now_utc`, `now_local`, `today`, `local_offset`, `is_leap_year`, `days_in_month`: see *Dates and times*. Every time limit in `core` is a `Duration`; arithmetic stops at zero. |
| `core::thread` | `spawn`, `spawn_with`, `Builder` (`new`, `name`, `stack_size`, `spawn` giving a `Result`), `JoinHandle` (`join`, `detach`, `is_finished`), `yield_now`, `current_id`, `current_name`, `available_parallelism`; `Pool` (`new`, `for_all_processors`, `run`, `run_with`, `submit`, `threads`, `for_each`, `chunks_mut`), `Task` (`wait`, `is_done`); `par_map`, `par_for_each`, `par_chunks_mut`: see [*Threads*](threads.md). |
| `core::sync` | `Atomic<T>`: `new`, `load`, `store`, `swap`, `compare_exchange`, `fetch_add`, `fetch_sub`, `fetch_and`, `fetch_or`, `fetch_xor`, `into_inner`. `Arc<T>`: `new`, `clone`, `share`, `strong_count`, `ptr_eq`, `as_ref`. `Mutex<T>`: `new`, `lock`, `try_lock`, `with`, `into_inner`. `RwLock<T>`: `new`, `read`, `write`, `into_inner`. `Condvar`: `new`, `wait`, `wait_timeout`, `notify_one`, `notify_all`. `Once`: `new`, `call`, `is_done`. `channel::<T>()`, `bounded::<T>(n)`, `Sender<T>`: `send`, `clone`; `Receiver<T>`: `recv`, `try_recv`, `recv_timeout`, `is_closed`, and `for`. See [*Threads*](threads.md). |
| `Cell<T>` | `core::Cell`: `new`, `get`, `set`, `replace`, `into_inner`; a value changed through `&`, on one thread. |
| `core::rand` | `Rng`: `new(seed)`, `from_time`, `from_entropy`, `next_u64`, `below`, `range`, `range_inclusive`, `index`, `float`, `range_f32`, `range_f64`, `next_bool`, `chance(p)`, `shuffle(view)`, `choose(view)`, `weighted_index(weights)`; `fill_entropy(buffer)` and `entropy_u64()`, bytes from the operating system that are fit for keys, as a `Result` (`from_entropy` panics without them). `ChaCha`, the numbers of Rust's `rand` 0.9 bit for bit: `std_rng(seed)` (`StdRng::seed_from_u64`), `chacha8`, `chacha20`, `seed_from_u64(seed, rounds)`, `from_seed(bytes, rounds)`, `next_u32`, `next_u64`, `fill_bytes`, and `rand`'s sampling: `range_i32`, `range_u32`, `range_i64`, `range_u64`, `range_usize` (each also `_inclusive`), `range_f32`, `range_f64`, `random_f32`, `random_f64`, `random_bool(p)`, `random_ratio(n, d)`, `index(len)`, `choose(view)`, `shuffle(view)`. |
| `core::cli` | `Command` (`new`, `about`, `version`, `after_help`, `arg`, `subcommand`, `subcommand_required`, `name`, `parse`, `parse_or_exit`, `usage`, `help`), `Arg` (`flag`, `count`, `option`, `positional`; `short`, `long`, `help`, `value_name`, `required`, `many`, `default`, `env`, `choices`, `hide`), `Matches` (`flag`, `count`, `value`, `values`, `is_given`, `int`, `uint`, `float`, `subcommand`), `Error` (`kind`, `message`, `new`, `exit_code`, `exit`), `ErrorKind`, `USAGE`; `parse::<T>`, `parse_or_exit::<T>`, `command_of::<T>` for a `#[reflect]` struct: see *Command-line arguments*. |
| `core::term` | `is_terminal`, `stdin_is_terminal`, `stdout_is_terminal`, `stderr_is_terminal`, `size`, `size_of_fd`, `width`, `Size`; `Style` (`new`, `fg`, `bg`, `bold`, `dim`, `italic`, `underline`, `reverse`, `paint`, `paint_for`, `prefix`), `Color` (16 named, `Ansi256`, `Rgb`; `paint`), `Painted`, `Stream`, `colors_enabled`; `RESET`, `CLEAR_SCREEN`, `CLEAR_LINE`, `CLEAR_BELOW`, `HIDE_CURSOR`, `SHOW_CURSOR`, `ENTER_ALT_SCREEN`, `LEAVE_ALT_SCREEN`, `LINE_START`, `move_to`, `move_up`; `display_width`, `char_width`, `wrap`, `pad`; `RawMode` (`enable`, `enable_fd`, `disable`), `Keys` (`new`, `from_fd`, `next`, `next_timeout`), `Key`, `decode_key`; `prompt`, `confirm`, `read_password`; `Pty` (`open`, `name`, `open_terminal`, `set_size`; `Read`, `Write`): see *Terminals*. |
| `core::signal` | `Signal` (`number`, `from_number`, `name`), `Signals` (`new`, `wait`, `try_next`, `wait_timeout`; `AsFd`), `on_interrupt`, `ignore`, `reset`, `raise`: see *Signals*. |
| `core::glob` | `Pattern` (`new`, `matches`, `is_literal`, `as_str`), `matches(pattern, path)`, `glob(pattern)`: see *Patterns and shell words*. |
| `core::shell` | `split(line)`, `quote(arg)`, `join(args)`: see *Patterns and shell words*. |
| `core::process` | `Command` (`new`, `from_line`, `arg`, `args`, `args_owned`, `push_arg`, `env`, `env_remove`, `env_clear`, `dir`, `stdin`, `stdout`, `stderr`, `process_group`, `timeout`, `spawn`, `status`, `output`, `run`, `read`), `Stdio` (`Inherit`, `Pipe`, `Null`, `File`, `Fd`, `from_child`), `Child` (`id`, `stdin`, `stdout`, `stderr`, `wait`, `try_wait`, `wait_timeout`, `kill`, `signal`, `wait_with_output`), `ChildStdin`, `ChildStdout`, `ChildStderr`, `ExitStatus` (`success`, `code`, `signal`, `check`), `Output` (`status`, `stdout`, `stderr`, `stdout_text`, `stderr_text`), `Pipeline` (`new`, `then`, `status`, `output`, `run`), `pipe()`, `id()`, `parent_id()`, `kill(pid, signal)`; `ExitCode` (`new`, `success`, `failure`, `code`, `is_success`), `exit(code)`, `abort()`: see *Running programs*. |
| `core::os` | `errno`, `set_errno`, the error codes (`ENOENT`, `EAGAIN`, `ECONNREFUSED`, …), `cstring(text)`, `c_bytes(ptr)` (unchecked), `Fd` (`from_raw`, `raw`, `into_raw`, `try_clone`, `read`, `write`, `write_all`, `close`): for code that calls the system itself. |
| `core::simd` | `F32x4`, `I32x4`, `U32x4`: four lanes worked on with one vector instruction (NEON, SSE, simd128): `new`, `splat`, `ZERO`, `ONE`, `from_array`, `to_array`, `lane`, `with_lane`, `+`, `-`, `*`, `/` and `-x` lane by lane (and by an `f32`), `min`, `max`, `clamp`, `abs`, `cmp_eq`, `cmp_ne`, `cmp_lt`, `cmp_le`, `cmp_gt`, `cmp_ge`, `select`, `reduce_sum`, `reduce_min`, `reduce_max`; for `F32x4` also `sqrt`, `recip`, `floor`, `ceil`, `trunc`, `round_even`, `fract`, `mul_add`, `lerp`, `dot`, `permute`, `is_nan`, `from_slice`, `write_to`, `to_i32x4` and `to_u32x4` (saturating), `to_bits`, `from_bits`; for the integer ones `and`, `or`, `xor`, `not` and conversions. `Mask32x4`, what comparisons give: `new`, `test`, `all`, `any`, `none`, `bitmask`, `and`, `or`, `xor`, `not`, `ALL`, `NONE`. The lanes are the fields `x`, `y`, `z`, `w`; a value is 16 bytes aligned to 16, and integer lanes wrap. |
| `core::math` | `sqrt`, `pow`, `exp`, `ln`, `log10`, `sin`, `cos`, `tan`, `atan2`, `floor`, `ceil`, `round`, `trunc`, `abs`, `min`, `max`, `clamp`, `PI`. |
| numbers | Methods of `f32` and `f64`: `sqrt`, `cbrt`, `powf`, `powi`, `exp`, `ln`, `log10`, `log2`, `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `sin_cos`, `hypot`, `floor`, `ceil`, `round`, `trunc`, `fract`, `abs`, `signum`, `min`, `max`, `clamp`, `lerp`, `rem_euclid`, `to_radians`, `to_degrees`, `is_nan`, `is_finite`, `is_infinite`, `to_bits`, `from_bits`; the `f32` ones compute in `f32`. Constants of both: `MIN`, `MAX`, `EPSILON`, `MIN_POSITIVE`, `INFINITY`, `NEG_INFINITY`, `NAN`, `PI`, `TAU`, `E`, `FRAC_PI_2`, `FRAC_PI_3`, `FRAC_PI_4`, `SQRT_2`, `LN_2`, `LN_10` (`f32::PI`). Methods of the integer types: `min`, `max`, `clamp`, `pow`, and for the signed ones `abs`, `signum`, `rem_euclid`, `div_euclid`. Arithmetic that says when it overflows: `checked_add`, `checked_sub`, `checked_mul`, `checked_div`, `checked_rem`, `checked_neg`, `checked_pow` (`None` when it does not fit), `overflowing_add`, `overflowing_sub`, `overflowing_mul` (the wrapped result and whether it wrapped), `saturating_add`, `saturating_sub`, `saturating_mul` (stopping at `MIN` or `MAX`), and `wrapping_add`, `wrapping_sub`, `wrapping_mul`, `wrapping_neg` for code that means to wrap. Bits: `leading_zeros`, `trailing_zeros`, `count_ones`, `count_zeros`, `leading_ones`, `trailing_ones`, `rotate_left`, `rotate_right`, `swap_bytes`; byte order: `to_be`, `to_le`, `from_be`, `from_le`; bytes: `to_le_bytes`, `to_be_bytes`, `to_ne_bytes`, `from_le_bytes`, `from_be_bytes`, `from_ne_bytes` (arrays of `u8`, for every type but `isize` and `usize`). For the unsigned ones also `is_power_of_two`, `next_power_of_two` and `widening_mul` (the whole product as low and high halves). |
| `core::reflect` | `TypeInfo`, `Ref`, `Mut`, `Value`, `Builder`: see [*Reflection*](reflection.md). |
| `core::math3d` | 3D math in `f32` with glam's names, right-handed, Y up, column-major: `Vec2`, `Vec3` (12 bytes, as raylib's `Vector3` and Box3D's `Vec3`), `Vec4`, `Vec3A` (a `Vec3` in four SIMD lanes), `IVec2`, `IVec3`, `UVec2`, `DVec2`, `DVec3`; `Quat`; `Mat3`, `Mat3A`, `Mat4`, `Affine3A`; `EulerRot`; Bevy's `Transform` (translation, rotation, scale, forward is -Z); `Plane`, `Ray3`, `Aabb3`, `Frustum`. Vectors have `ZERO`, `ONE`, `X`, `NEG_Z` and the like, operators with each other and with `f32` on either side, `dot`, `cross`, `length`, `normalize`, `normalize_or_zero`, `try_normalize`, `lerp`, `distance`, `project_onto`, `reject_from`, `clamp_length`, `angle_between`, swizzles such as `xz`, `abs_diff_eq`. Quaternions have `from_axis_angle`, `from_rotation_x`/`y`/`z`, `from_euler`/`to_euler`, `from_rotation_arc`, `from_mat3`, `look_to_rh`, `slerp`, `inverse`, `* Vec3`; matrices `from_scale_rotation_translation`, `look_at_rh`, `perspective_rh`, `perspective_rh_gl`, `orthographic_rh_gl`, `inverse`, `determinant`, `transform_point3`, `to_scale_rotation_translation`. `Vec4`, `Vec3A`, `Quat`, `Mat4`, `Mat3A` and `Affine3A` work on `core::simd` lanes. raylib and Box3D convert their types with `from_math3d` and `to_math3d`. |
| `core::json` | `to_string(&value)`, `from_str::<T>(text)`, `write(ref, &mut out)`, `read(text, info)`, `read_into(text, mut_ref)`, `json::Error`: see [*JSON*](reflection.md#json). |
| `core::ron` | `to_string(&value)`, `to_string_pretty(&value)`, `from_str::<T>(text)`, `write(ref, &mut out)`, `write_pretty`, `read(text, info)`, `read_into(text, mut_ref)`, `ron::Error` (with the `line` and `column`): RON as Rust's `ron` crate writes it, with `#[ron(rename)]`, `#[ron(skip)]` and `#[default]`; see [*RON*](reflection.md#ron). |
| `core::toml` | `parse(text)`, `write_table(&table, &style)`, `Table`, `Value`, `Style`, `to_string(&value)`, `to_string_styled`, `from_str::<T>(text)`, `to_value`, `from_value`, `write(ref, &style, &mut out)`, `read(text, info)`, `read_into(text, mut_ref)`, `toml::Error` (with the `line` and `column`): TOML 1.1 as Rust's `toml` crate reads and writes it, with `#[toml(rename, rename_all, skip, skip_empty, flatten, deny_unknown_fields, transparent, tag, untagged)]` and `#[default]`; see [*TOML*](reflection.md#toml). |
| `core::csv` | `Reader` (`new`, `with_options`, `headers`, an iterator of records), `records(text)`, `records_with(text, options)`, `Record`, `Options`, `Trim`, `Writer` (`write_record`, `write_field`, `end_record`, `finish`), `QuoteStyle`, `from_str::<T>(text)`, `from_str_with`, `to_string(rows)`, `write_rows`, `write_row`, `csv::Error` (with the `line`): CSV as Rust's `csv` crate reads and writes it, records into `#[reflect]` structs by column name with `#[csv(rename, rename_all, skip, transparent)]` and `#[default]`; see [*CSV*](reflection.md#csv). |
| `core::msgpack` | `to_vec(&value)`, `to_vec_named`, `write(ref, named, &mut out)`, `from_slice::<T>(bytes)`, `read(bytes, info)`, `read_from(&mut reader, info)`, `Value` (`parse(bytes)`, `get`, `at`, `as_*`, `write`, `to_bytes`), `Reader` (`head`, `skip`, `value`), `Head`, `write_nil`/`bool`/`int`/`uint`/`f32`/`f64`/`str`/`bin`/`array_len`/`map_len`/`ext`, `msgpack::Error`: MessagePack as Rust's `rmp-serde` writes `serde` types, structs as arrays (or maps), fields at the end defaulted when missing, with `#[msgpack(rename, rename_all, skip, skip_empty, transparent)]`; see [*MessagePack*](reflection.md#messagepack). |
| `core::dylib` | `Library` (`open(path)`, `this_program()`, `symbol(name)`): shared libraries loaded while the program runs, and the addresses of the names in them (`dlopen`/`dlsym`, `LoadLibraryA`/`GetProcAddress`). A library stays loaded until the program ends; an Ebe library is made with `[lib]` and `#[export]`. |
| `core::hot` | `keep(name, &mut value)`, `restore(name, &mut value)`, `active()`: values that live through the restarts of `ebe watch`; see [*Watching*](../getting-started.md#watching). |
| ordering | `core::min`, `core::max`, `core::clamp` for any type. |
| memory | `core::swap`, `core::replace`; `core::alloc`, `core::grow`, `core::dealloc` (unchecked); `core::SendPtr<T>`, a raw pointer that crosses between threads on your word; `core::trim_heap()`, which gives memory freed in bulk back to the system. |

`Vec::sort` puts the elements in ascending order and keeps equal ones in their order.
`sort_by(compare)` takes a closure `|&T, &T| -> Ordering` that says which of its arguments
comes first, as `cmp` does: `items.sort_by(|a, b| a.price.cmp(&b.price))`, and
`.then(..)` and `.reverse()` combine and turn such orders around. `Ordering` is `Less`,
`Equal` or `Greater`, with `is_lt`, `is_le`, `is_gt`, `is_ge`, `is_eq`, `is_ne`.
`sort_unstable`, `sort_unstable_by` and `sort_unstable_by_key` sort in place without
allocating, and may change the order of equal elements.

The sources are in `core/` and are readable Ebe; go-to-definition in an editor opens them.

## Text, bytes, and I/O

The methods that search a `str` take a `str` or a `char`, and the ones that take it apart
give an iterator, which does the work as it is asked for the next piece; `collect` keeps
the pieces:

```ebe
for line in text.lines() { .. }
let fields: Vec<str> = line.split(',').collect();
let (key, value) = entry.split_once('=')?;
let name = file.strip_suffix(".ebe").unwrap_or(file);
let initials: String = full.split_whitespace().filter_map(|w| w.chars().next()).collect();
```

The pieces are views of the text, so they are only good while it is; a loop over
`read_to_string(path)?.as_str().lines()` keeps the string until the loop ends.

Use `Vec<u8>` or a byte array to build binary data. Use `str::from_utf8` to borrow checked
text and `String::from_utf8` to copy it. A `core::Utf8Error` gives the byte offset of the first
malformed sequence. `String::from_utf8_lossy` replaces malformed sequences with U+FFFD.
Arguments to `main` and values from `env::var` use this replacement behavior.

`String::push_byte` accepts ASCII. Use `push_char` for other characters. String ranges and
`String::truncate` require UTF-8 character boundaries. Use `get_slice` when the offsets
might be invalid, or slice `text.bytes()` when the result should be bytes.

Reading and writing go through three traits of `core::io`, which files, standard streams,
sockets and memory share, so code written for one works with all of them:

* `Read`: `read(buffer)`, and with it `read_exact`, `read_to_end(&mut bytes)` and
  `read_to_string()`.
* `Write`: `write(bytes)` and `flush()`, and with them `write_all` and `write_str`.
* `BufRead`, a reader with a buffer: `fill_buf` and `consume`, and with them
  `read_until(byte, &mut bytes)` and `read_line()`.

Their methods are called where the traits are imported: `use core::io::{BufRead, Read,
Write};`. A `fs::File` reads and writes straight to the system; `BufReader::new(file)` reads
ahead in large pieces and gives `read_line`, and `BufWriter::new(file)` gathers small
writes and hands them on when it is flushed or dropped. `io::stdin()` comes wrapped that
way; `io::stdout()` writes through the buffer of `println`, and `io::stderr()` straight
to the system. `io::copy(&mut from, &mut to)` moves
everything from a reader to a writer, `Cursor` reads and writes bytes in memory, and a
`Vec<u8>` is a writer.

`read_line` returns `Result<Option<String>, io::Error>`. Use `?` for errors and handle
`None` as the end. An empty line is `Some` with an empty string.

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

`fs::read_to_string`, `Read::read_to_string`, and the line readers reject malformed UTF-8
with an error of kind `InvalidData`. Keep one buffered stdin reader while input is in use.

Every failure is an `io::Error`, for files and sockets alike. It has a `kind`, an
`ErrorKind` such as `NotFound`, `PermissionDenied`, `TimedOut` or `ConnectionRefused`; the
error `code` of the system when there was one; and a `detail`, the path or address it is
about. `{}` prints it as `notes.txt: not found`:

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

## Files and directories

`core::fs` is the file system. Every function that takes a path takes a `str`, `String`,
`Path` or `PathBuf` (see *Paths*), and fails with an `io::Error` that names the path.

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

* **Whole files:** `read`, `read_to_string`, `write(path, bytes)`, `write_str(path,
  text)`, `append(path, bytes)`. `write_atomic(path, bytes)` writes a temporary file next
  to the target and renames it over the target, so a reader sees the old contents or the
  new, never a mix of them.
* **Opening:** `File::open` reads, `create` replaces, `create_new` fails when the file
  exists, `append` adds at the end. `OpenOptions` combines `read`, `write`, `append`,
  `truncate`, `create`, `create_new` and the `mode` of a new file. A `File` is `Read`,
  `Write` and `Seek`; `set_len` cuts or extends it, `sync_all` makes sure it is on the
  disk, and `lock`, `lock_shared`, `try_lock` and `unlock` take advisory locks that
  other programs see.
* **What a path is:** `metadata(path)` follows links and `symlink_metadata(path)` does not.
  A `Metadata` has the `file_type()`, `len()`, `permissions()`, the times `modified()`,
  `accessed()`, `changed()` and `created()` (which Linux does not record), the owner and
  the inode. `exists`, `is_file` and `is_dir` answer the common questions;
  `try_exists` tells "not there" from "cannot tell".
* **Changing a file:** `set_permissions(path, Permissions::from_mode(0o640))`,
  `set_modified(path, time)`, `set_times`, `rename`, `copy` (contents and permissions),
  `remove_file`, `hard_link`, `symlink(target, link)`, `read_link`, and
  `canonicalize`, which follows every link to an absolute path.
* **Directories:** `create_dir`, `create_dir_all`, `remove_dir` (empty) and
  `remove_dir_all`. `remove_dir_all` removes a link inside the tree and never what it points
  at, even when a link is put in place of a directory while it runs. `read_dir(path)` lists
  `DirEntry`s with `file_name()`, `path()` and `file_type()`; `list_dir(path)` gives the
  sorted names.
* **Walking:** `fs::walk(root)` hands out `root` and everything under it, a directory before
  its contents:

  ```ebe
  for entry in fs::walk("src").sorted().skip_hidden().prune(|e| e.file_name() == "target") {
      let entry = entry?;
      if entry.path().extension() == Some("ebe") {
          println("{} {}", entry.depth(), entry.path());
      }
  }
  ```

  `max_depth` and `min_depth` limit the levels. Links are not followed unless
  `follow_links()` is called, and then a link back to a directory the walk is already in
  is reported as an error item rather than walked again. A directory that cannot be read is
  an error item too, and the walk goes on.
* **Temporary files:** `TempDir::new("prefix-")` makes a directory with a name no one else
  has, in `env::temp_dir()`, and removes it with its contents when it is dropped (`keep()`
  stops that). `TempFile::new_in(dir)` is an open file that is removed when dropped
  unless `persist(path)` renames it into place.

## Dates and times

`time::SystemTime` is a moment by the wall clock. As a calendar date and a time of day it is
a `DateTime`, in UTC or at the offset of the system's time zone:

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

* `{}` prints a `DateTime` as RFC 3339 says (`...Z` in UTC), and `parse_rfc3339` reads it
  back. `format` takes strftime's codes (`%Y`, `%m`, `%d`, `%H`, `%M`, `%S`, `%3f`, `%z`,
  `%A`, `%B`, `%j`, `%F`, `%T` and more), always in English.
* Two `DateTime`s compare by the moment they stand for, whatever their offsets.
  `to_offset(seconds)` shows the same moment elsewhere. Adding a `Duration` keeps the
  offset.
* UTC is worked out by arithmetic, for any year. Local time asks the system for the offset
  its time zone (`TZ`, or the system's setting) had at that moment, summer time included.
  Other named time zones are not supported.
* A `Date` is a day without a time: `new` checks that it exists, and it has `weekday`,
  `ordinal` (the day of the year), `add_days` and `days_until`.

## The environment

`core::env` is what a program finds around it when it starts:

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

* `var(name)` and `has_var(name)` read one variable, `vars()` all of them.
* `set_var` and `remove_var` change the environment of the program and of the programs it
  starts later. They are `unchecked`: a C library on another thread may be reading the
  environment at the same moment (the system's name lookup does), which can crash. Change
  variables at the start of `main`, before any thread starts, or give a started program
  variables of its own through `process::Command`.
* `current_dir()` and `set_current_dir(path)`: where relative paths start, for every
  thread at once.
* `home_dir()`, `temp_dir()`, and the places the system's conventions name, after the Rust
  crate `directories`. Each is an `Option<PathBuf>`, `None` where the system has no such
  place:

  | function | macOS | Linux | Windows |
  |---|---|---|---|
  | `cache_dir` | `~/Library/Caches` | `$XDG_CACHE_HOME` or `~/.cache` | local app data |
  | `config_dir` | `~/Library/Application Support` | `$XDG_CONFIG_HOME` or `~/.config` | roaming app data |
  | `config_local_dir` | as `config_dir` | as `config_dir` | local app data |
  | `data_dir` | `~/Library/Application Support` | `$XDG_DATA_HOME` or `~/.local/share` | roaming app data |
  | `data_local_dir` | as `data_dir` | as `data_dir` | local app data |
  | `executable_dir` | – | `$XDG_BIN_HOME` or `~/.local/bin` | – |
  | `preference_dir` | `~/Library/Preferences` | as `config_dir` | roaming app data |
  | `runtime_dir` | – | `$XDG_RUNTIME_DIR` | – |
  | `state_dir` | – | `$XDG_STATE_HOME` or `~/.local/state` | – |
  | `audio_dir`, `desktop_dir`, `document_dir`, `download_dir`, `picture_dir`, `public_dir`, `video_dir` | `~/Music`, `~/Desktop`, `~/Documents`, `~/Downloads`, `~/Pictures`, `~/Public`, `~/Movies` | from `user-dirs.dirs` in the config directory | the known folders |
  | `template_dir` | – | from `user-dirs.dirs` | Templates |
  | `font_dir` | `~/Library/Fonts` | `fonts` in `data_dir` | – |

  An XDG variable counts only when it holds an absolute path. On Windows the paths come
  from `SHGetKnownFolderPath`, so folders the user moved are found. In the browser the
  answers are Linux's, inside Emscripten's file system.
* `ProjectDirs` is one program's own place in each of these: `ProjectDirs::from("com",
  "Foo Corp", "Bar App")` is `com.Foo-Corp.Bar-App` on macOS, `barapp` on Linux and
  `Foo Corp\Bar App` (with `cache`, `config` and `data` inside) on Windows;
  `ProjectDirs::from_path` takes the name as it is. `core::app::project_dirs()` names it
  from `[metadata]`. Nothing is made on disk.
* `current_exe()`, `hostname()`, `username()`, and the constants `OS` (`"macos"` or
  `"linux"`) and `ARCH` (`"aarch64"` or `"x86_64"`).
* `locale()` is the language the user chose for the system, as a tag such as `pl-PL`, for
  picking a translation: the first preferred language on macOS, the user's locale on
  Windows, `navigator.language` in the browser, and on Linux `LC_ALL`, `LC_MESSAGES` or
  `LANG` without the encoding (`None` for `C`).

## Running programs

`process::Command` starts another program. It is built a step at a time, then run one of
several ways:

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

* **The ways to run it:** `status()` runs the program with this program's streams and
  waits; `run()` does the same and makes failure an error (`` `make -j8`: exit status 2
  ``); `output()` gathers standard output and error (reading both at once, so a program
  that writes much to both is never held up); `read()` gives standard output as text
  without its last newline, as `$(...)` does in a shell. `spawn()` starts the program and
  goes on, giving a `Child`.
* **Arguments reach the program as they are**: no shell splits or expands them.
  `Command::from_line("git log -n 3 --format='%h %s'")` splits a line into words as a shell
  would (see *Patterns and shell words*), still without a shell. A program
  without a `/` in its name is looked for in `PATH`, the child's own when `env` sets one;
  one that is not found is an error of kind `NotFound`.
* **What it gets:** `env(name, value)`, `env_remove`, `env_clear`, `dir(path)`, and
  `stdin`, `stdout`, `stderr` set to `Stdio::Inherit`, `Pipe`, `Null`, `File(file)` or
  `Fd(fd)`. The child gets only these three streams, never other files this program has
  open, and signals this program ignores are not ignored in the child.
* **A `Child`** has `stdin`, `stdout` and `stderr` (`Option`s, for the streams that are
  pipes: `child.stdin.take()`), `wait`, `try_wait`, `wait_timeout(limit)`, `kill`,
  `signal(Signal::Term)` and `wait_with_output`. Wait for every child: until something
  waits, a program that ended stays in the system's table.
* **`ExitStatus`** says how a program ended: `success()`, `code()` (`None` when a
  signal ended it) and `signal()`. `{}` prints `exit status 2` or `killed by SIGTERM`.
* `timeout(limit)` gives the program a time limit for `status`, `output`, `run` and `read`:
  then it gets `SIGTERM`, then `SIGKILL`, and the result is an error of kind `TimedOut`.
* A `Pipeline` runs commands as `a | b | c` does; its status is that of the first that
  failed. `process::pipe()` makes a pipe whose ends can be given to children with
  `Stdio::from_child`, as a child's `stdout` can.
* Before a child starts, what `println` gathered is written out, so the two keep their
  order. `process::id()`, `parent_id()` and `kill(pid, signal)` round it off.

## Command-line arguments

`core::cli` turns `main`'s `args` into what a program was asked to do, and makes `--help`,
`--version` and the error messages from the same description. The quickest way is a
`#[reflect]` struct:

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
    /// When to use colours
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
      --color <COLOR>          When to use colours [possible values: always, never, auto]
  -h, --help                   Print help
  -V, --version                Print version
```

* Each field is an argument named after it in kebab-case, with its `///` comment as help.
  A `bool` is a flag; an integer marked `#[count]` counts (`-vvv` is 3); a field marked
  `#[positional]` is given by its place. An `Option` may be left out, a `Vec` given many
  times (a positional `Vec` takes the rest), and anything else must be given unless it has
  a `#[default("..")]` or `#[env("VAR")]`. An enum of unit variants takes one of their
  names. Numbers, `char`, `String`, `PathBuf` and such enums can be arguments.
* `#[short("x")]`, `#[long("name")]`, `#[help("..")]` and `#[value_name("N")]` adjust an
  argument; on the struct, `#[name("..")]`, `#[about("..")]` (or the `///` comment) and
  `#[version("..")]` describe the program.
* A field marked `#[subcommand]` whose type is an enum (or an `Option` of one) makes each
  variant a subcommand (`pm add`, `pm remove`): its record fields, or the fields of the one
  struct it holds, are the subcommand's arguments.
* The rules are those of most programs: `-abc` is `-a -b -c`; `-n5`, `-n 5`, `--count 5`
  and `--count=5` are the same; `--` ends the options; `-5` is a value when no `-5` option
  exists. A mistake ends the program with status 2 (`cli::USAGE`) and a message that says
  what was wrong, with a "did you mean" for a misspelt option, and the usage.

The same can be built by hand when the arguments are only known when the program runs, or
to keep reflection out:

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

`parse` returns the `cli::Error` instead of ending the program; `{}` prints it as it would
be shown, and `exit()` shows it and ends the program.

## Terminals

`core::term` is for programs that talk to a person at a terminal.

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

* **Is it a terminal?** `stdout_is_terminal()` and the like, `is_terminal(&stream)`, and
  `size()` in columns and rows. `width()` is what to lay text out in: `COLUMNS`, the
  terminal's width, or 80.
* **Colours and styles:** a `Style` is built from `fg`, `bg`, `bold`, `dim`, `italic`,
  `underline` and `reverse`. `paint(text)` gives text that prints with the style when
  `colors_enabled(Stream::Stdout)` and plainly otherwise, so output into a file or a pipe has
  no escape sequences. `NO_COLOR` turns colours off, `CLICOLOR_FORCE` on, and `TERM=dumb`
  off. `Color` has the terminal's sixteen, `Ansi256(n)` and `Rgb(r, g, b)`.
* **The cursor and the screen:** constants such as `CLEAR_SCREEN`, `HIDE_CURSOR` and
  `ENTER_ALT_SCREEN`, and `move_to(row, col)`, to `print`.
* **Width:** `display_width(text)` counts wide East Asian characters and emoji as two
  columns and combining marks as none; `wrap(text, width)` and `pad(text, width)` lay text
  out by it.
* **Raw mode:** while a `RawMode` is alive, keys reach the program one at a time as they
  are pressed, without being shown, and Ctrl-C is a key rather than a signal. Dropping it
  puts the terminal back. `Keys` turns what arrives into `Key`s: `Char`, `Ctrl`, `Alt`,
  `Enter`, `Tab`, `Backspace`, the arrows, `Home`, `End`, `PageUp`, `PageDown`, `F(n)` and
  `Esc` (a lone Esc is told from the start of a sequence by a 25 ms wait). Resizing comes
  as `Signal::Winch` (see *Signals*).
* **Questions:** `prompt`, `confirm` (`[Y/n]`) and `read_password`, which does not show
  what is typed.
* **`Pty`** makes a pseudo-terminal: a program started with `open_terminal()` as its streams
  sees a terminal, and this program reads what it shows and types to it. It is how such
  programs are tested.

`examples/pick` is a full-screen picker in the manner of fzf: `ls | ebe run`.

## Patterns and shell words

`core::glob` matches paths against wildcard patterns, and finds the paths that match:

```ebe
use core::glob;
use core::glob::Pattern;

let sources = Pattern::new("src/**/*.{ebe,md}")?;
println("{}", sources.matches("src/net/tcp.ebe"));     // true
for path in &glob::glob("tests/**/*.ebe")? { println("{}", path); }
```

* `*` is any characters within one part of a path, `?` one character, `[a-z]` and `[!0-9]`
  one character from a set or not from it, `{a,b}` either of two patterns, and `**` as a
  whole part any number of directories. `\*` is a `*` itself.
* A name that starts with `.` is matched only by a part of the pattern that starts with
  `.`, as shells do: `*` does not match `.git`, and `**` does not go into it.
* `glob(pattern)` walks from the part of the pattern before its first wildcard, and gives
  the paths that exist, sorted.

`core::shell` reads and writes command lines as a POSIX shell does, without running one:

```ebe
use core::shell;

shell::split("grep -n 'two words' \"a \\\"b\\\"\" # comment")?;   // [grep, -n, two words, a "b"]
shell::quote("it's here");                                   // 'it'\''s here'
shell::join(["rm", "my file.txt"].as_slice());              // rm 'my file.txt'
```

`split` handles single and double quotes, backslashes and comments, and expands nothing
(`$HOME` and `*` stay as they are). `quote` and `join` write arguments so that a shell, or
`split`, reads them back unchanged, which is what a program that prints commands for a person
to paste needs.

`examples/seek` is a grep-like tool built from these pieces (a derived `cli`, `fs::walk`
with glob filters, `thread::par_map`, colours on a terminal), and `examples/tasks` a task
runner (`Command::from_line`, process groups, time limits, Ctrl-C passed on through
`Signals`, timestamps).

## Signals

The system sends a program a signal when the user presses Ctrl-C (`Int`), closes the
terminal (`Hup`) or resizes it (`Winch`), or another program asks it to stop (`Term`).
Most signals end the program unless it asks for them. Ebe never runs a program's code in
the middle of something else to handle a signal: the program asks for the signals it wants
with a `Signals`, and reads them when it is ready.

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
  waits at most `d`. A `Signals` has a descriptor (`AsFd`), so a `Poller` waits on it
  together with sockets and pipes.
* Several `Signals` may ask for the same signal, and each one sees it. While any asks for a
  signal, the signal does not do what it does by default; when the last one is dropped, it
  does again. `Kill` and `Stop` cannot be asked for.
* `signal::on_interrupt(|| STOP.store(true))` calls a closure on a thread of its own at
  the first Ctrl-C or `Term`, typically to set an `Atomic` flag that makes the work stop
  cleanly. A second one ends the program at once with status 130.
* `signal::ignore(Signal::Pipe)` makes a write to a closed pipe an error of kind
  `BrokenPipe` rather than the end of the program; `reset` gives a signal its default back,
  and `raise` sends one to the program itself.
* Windows has no signals, only the console's events, which arrive as signals: Ctrl-C is
  `Int`, Ctrl-Break `Quit`, closing the console window `Hup`, and logging off or shutting
  down `Term`. The other signals reach a `Signals` only from `raise`. A `Signals` cannot be
  waited on with a `Poller` there, `ignore` has an effect on `Int` alone, and a program
  started by this one can only be ended (`Child::kill`, or `signal(Signal::Term)`), not
  signalled.

## Paths

`core::path` works on paths as text, as the system writes them: on Unix parts are
separated by `/`, and a path that starts with `/` begins at the root. `Path` is a view of
text that belongs to something else, as `str` is, and `PathBuf` owns its text and grows a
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

* Paths compare, order and hash **part by part**: `a//b/` and `a/./b` are the same path as
  `a/b`. `starts_with("/usr")` is true for `/usr/lib` and false for `/usrx`.
* `components()` gives the parts: `RootDir`, `CurDir` (a `.` that starts the path),
  `ParentDir` and `Normal(name)`. `file_name()` is `None` for `/` and for a path that ends
  in `..`. The parent of a single relative name is the empty path.
* `extension()` is what follows the last `.`: `gz` for `archive.tar.gz`; `.bashrc` has
  none. `with_extension("")` takes it away.
* `normalize()` takes out `.` and each `..` with the name before it, from the text alone.
  When a part is a link, `fs::canonicalize` asks the file system instead.
* A `Path` has the methods of `str` too (`path.as_str()`, `path.contains("x")`); its own
  methods come first. A `PathBuf` has every method of `Path`.
* Functions that take a path take anything with `AsPath`: a `str`, `String`, `Path` or
  `PathBuf`. A `PathBuf` you keep is passed as `p.as_path()`, as a `String` is passed as
  `as_str()`.
* Paths are UTF-8, as all text in Ebe is.
* On Windows `\` separates parts as well as `/`, and what `push`, `join` and `normalize`
  put between parts is `\` (`path::SEPARATOR`). A path can start with a prefix, which
  `components()` gives first as `Prefix`: a drive (`C:`), a share (`\\server\share`), or a
  verbatim or device path (`\\?\C:`, `\\.\pipe`). `C:\x` and `\\server\share\x` are
  absolute; `\x` (the root of the current drive) and `C:x` (relative to that drive's
  working directory) are not. Joining a path that starts at the root keeps only the prefix:
  `C:\a` with `\b` is `C:\b`. Names are compared as they are written: `Path` does not fold
  case, though the file system does.

## Networking

`core::net` has TCP, UDP and Unix sockets through the sockets of the operating system.
Connections read and write with the traits of `core::io`, so everything said above about
readers and writers holds for them. Every call waits until it is done unless the socket is
set not to; a server gives each connection a thread, or hands it to a pool:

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

* **Addresses.** `Ipv4Addr`, `Ipv6Addr` and `IpAddr` are the address of a machine, and
  `SocketAddr` a port on one. Each has `parse` (`"10.0.0.1"`, `"::1"`, `"[::1]:8080"`) and
  prints in the usual way, IPv6 in its short form. `net::resolve(host, port)` lists the
  addresses a host name stands for.
* **Listening.** `TcpListener::bind(host, port)`: `"127.0.0.1"` for programs on this machine
  only, `""` for every address of the machine, IPv4 and IPv6. Port 0 lets the system pick,
  and `port()` or `local_addr()` tells which. `accept()` waits for the next connection, and
  `incoming()` gives them to a `for` loop. `bind_addr(address)` takes a `SocketAddr`.
* **Connecting.** `TcpStream::connect(host, port)` takes a name or a number and tries each
  address the name stands for. `connect_timeout(host, port, duration)` gives up in time;
  `connect_addr` and `connect_addr_timeout` take a `SocketAddr`.
* **A connection** is a `Read` and a `Write`. `shutdown(Shutdown::Write)` says that nothing
  more will be sent while the answer is still read. `set_read_timeout`, `set_write_timeout`
  and `set_timeout` take an `Option<Duration>`; a read or write that takes longer is an error
  of kind `TimedOut`. `try_clone()` gives a second handle, so that one thread reads while
  another writes. `set_nodelay`, `set_keepalive`, `set_ttl`, `peek`, `peer_addr` and
  `local_addr` do what their names say.
* **UDP.** `UdpSocket::bind(host, port)`; `send_to(bytes, address)` and `recv_from(buffer)`,
  which says how long the message was and where it came from. `send_to_host(bytes, host,
  port)` takes a name. After `connect(address)`, `send` and `recv` need no address.
  `set_broadcast`, `join_multicast_v4`, `join_multicast_v6` and their `leave_` partners, and
  the timeouts of a stream.
* **Interfaces.** `interfaces()` lists the addresses of this machine's network
  interfaces: each `Interface` has a `name`, `index`, `ip`, `netmask` (and `prefix_len()`),
  an IPv4 `broadcast` address where the interface has one, and whether it is `up` or
  `loopback`. A game finds the local networks to announce itself on this way. In the
  browser the list is empty.
* **Unix sockets** connect programs on this machine through a path: `UnixListener::bind(path)`
  and `accept()`, `UnixStream::connect(path)`, and `UnixStream::pair()` for two connected
  ends. The path stays when the listener is gone.
* **Failures** are an `io::Error` with a kind: `ConnectionRefused`, `AddressInUse`,
  `NotResolved`, `TimedOut`, `BrokenPipe` and others, and the address they are about as its
  detail (`127.0.0.1:8080: connection refused`). Writing to a connection the other side has
  closed is such an error; it does not end the program.
* Sockets are `Send`: a connection is handed to a thread with `spawn_with`, or to a pool
  with `run_with`, which give it to the closure as an argument.

`examples/server` is a small server built this way.

### Many connections on one thread

A `core::io::Poller` waits until one of many descriptors is ready, so that one thread can
serve any number of connections. Each source is added with a key and the interest it is
watched for; `wait` fills a list of events, each with the key of a source that is ready and
what it is ready for:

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

* The poller tells whenever a source is ready, until it is not: what is not read stays
  readable. Set sources not to wait with `set_nonblocking(true)`, and read or write until
  an error of kind `WouldBlock` says there is no more for now.
* `Interest::readable()`, `writable()` and `both()`. An `Event` has `key`, `readable`,
  `writable`, `hangup` (the other side has closed) and `error`; a source ready both ways
  may come as two events.
* `modify(&source, key, interest)` changes what a source is watched for, `delete(&source)`
  stops watching it. Anything with a descriptor can be watched: sockets, files, standard
  input; `add_fd` takes the number itself.
* `wait(&mut events, Some(duration))` gives up after a while and gives zero events.
* `poller.waker(key)` gives a `Waker`, which other threads use to end a wait early: the
  wait gives an event with that key. It can be cloned, and a wake before the wait is kept
  for it.

`examples/chat` is a chat room served this way, which also keeps what a slow reader cannot
take yet until the poller says there is room.

## URLs and HTTP

`core::url::Url` reads and writes URLs as RFC 3986 says. `Url::parse(text)` takes an
absolute URL and fails with a `url::ParseError` that says what is wrong; `join(reference)`
reads a link relative to it, as a browser does. Its parts keep their `%XX` escapes:

```ebe
let url = Url::parse("https://example.com/docs/intro?lang=en#start")?;
url.scheme();                  // "https"
url.host();                    // "example.com" (an IPv6 address comes without brackets)
url.port_or_default();         // Some(443)
url.path();                    // "/docs/intro"
url.query_value("lang");       // Some("en"), decoded; query_pairs() gives them all
url.join("../faq")?;           // https://example.com/faq
```

`core::encoding` has `base64_encode`/`base64_decode` (and `base64url_` for URLs and file
names), `hex_encode`/`hex_decode`, `percent_encode`/`percent_decode` and
`form_encode`/`form_decode`, where `+` stands for a space.

`core::http` speaks HTTP/1.1 over the connections of `core::net`. `http::get(url)` asks
once; a `Client` keeps a connection to each server for the next request, follows up to five
redirects, and has time limits for connecting and for each read:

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

* A `Request` has a `method`, a `url`, `headers` and a `body`; `Request::get`, `post`, `put`,
  `delete` and `head` start one, and `header`, `body_str`, `body_bytes` and `form` add to it.
  A `Response` has a `status`, a `reason`, `headers` and a `body`; `text_body()` reads the
  body as text.
* `client.open(request)` gives a `Streaming` response, whose body is still to be read: it is
  a `Read`, so `io::copy(&mut response, &mut file)` saves a download of any size.
* `Headers` compare names without their case: `get`, `get_all`, `set`, `add`, `remove`,
  `has_token("Connection", "close")`.
* `Client::new()` builders: `timeout`, `connect_timeout`, `max_redirects`, `limits`,
  `user_agent`, and `connector`, which opens the connections. The client's own connects
  over TCP and knows `http` and `ws`; `https` needs one that speaks TLS, from `vendor/tls`
  (see *Encrypted connections*).
* Failures are an `http::Error`: `Io(io::Error)` for the connection, so `?` turns an
  `io::Error` into one, and `BadUrl`, `Malformed`, `TooLarge`, `TooManyRedirects` and
  `Unsupported`.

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

* A connection carries one request after another (keep-alive) until the client closes it
  or asks to; HTTP/1.0 clients get one answer each.
* `Response::text`, `html`, `json`, `bytes(status, content_type, body)` and `redirect`, with
  `header` to add more. The server adds `Date`, `Content-Length` and `Connection: close`.
* Requests that break the protocol, or are larger than the server's `Limits` allow, are
  answered with 400, 413 or 431 and the connection is closed. `timeout` closes a connection
  that sends nothing for a while.
* For other ways of accepting connections, `http::serve_connection(stream, limits,
  &handler)` answers the requests of one connection, and `parse_request_head`,
  `parse_response_head`, `BodyReader`, `write_response` and `write_chunk` are the parts it
  is made of.

`vendor/tls/examples/fetch` is a small command-line client in the manner of curl.

### WebSocket

`core::http::ws` speaks WebSocket (RFC 6455): messages in both directions over one
connection, after an HTTP handshake. `ws::connect(url)` connects to a `ws:` URL;
`ws::accept(stream)` answers the handshake on a connection a server accepted, and
`ws::accept_head` does it when the head of the request was read already:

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

* `recv()` gives the next `Message` (`Text`, `Binary` or `Close(code, reason)`), and `None`
  once the socket is closed. Messages in pieces are put together, pings are answered, and
  pongs passed over.
* `send_text`, `send_binary`, `send(message)`, `ping(payload)`, and `close(code, reason)`,
  which waits for the other side to close too. `ws::NORMAL`, `GOING_AWAY`, `PROTOCOL_ERROR`,
  `TOO_BIG` and the other codes are constants.
* A side that breaks the protocol (an unmasked frame from a client, text that is not UTF-8,
  a message above `set_max_message`, 16 MiB at first) gets the socket closed with the code
  for it, and `recv` an error of kind `InvalidData`.
* `ws::connect_with(url, &connector)` takes a `Connector`, such as one of `vendor/tls` for
  `wss:` URLs.

### Encrypted connections: TLS and HTTPS

`vendor/tls` encrypts connections with OpenSSL 3, which it finds with `pkg-config`: install
it with `brew install openssl@3` on macOS (Homebrew's place is searched without any setup),
`dnf install openssl-devel` on Fedora, or `apt install libssl-dev` on Debian and Ubuntu. A
project depends on it as on any vendor package:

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

* `tls::https()` is a `Connector` for `http::Client` and `ws::connect_with`: `https:` and
  `wss:` URLs are encrypted, `http:` and `ws:` are not. It trusts the certificate
  authorities of the system.
* `tls::Connector::new()` trusts the system's authorities, `Connector::trusting(pem)` only
  those in a file (a private network, tests), and `add_root_pem` adds more.
  `connect(host, port)` opens an encrypted TCP connection; `wrap(stream, host)` encrypts one
  that is open already, of any kind. The server's certificate must be valid for `host` and
  signed by a trusted authority, or connecting fails and says why.
* `tls::Acceptor::from_pem(certificates, private_key)` is the server's side:
  `accept(stream)` encrypts a connection a listener accepted. An HTTPS server accepts, calls
  `accept`, and hands the result to `http::serve_connection`.
* A `TlsStream` is a `Read` and a `Write` and has an `fd()`, so it goes in a `BufReader`, in
  a `Poller`, and through `io::copy`. `version()` says what the two sides settled on
  (`TLSv1.3`); `shutdown()` sends TLS's close notice. TLS 1.2 is the oldest it speaks.
* `HttpsConnector::with(connector)` makes an `https()` that trusts what `connector` trusts.

### Digests

`core::digest` has `sha256(bytes)`, `sha1(bytes)` (broken for security, here for the
protocols that still name it), the incremental `Sha256` and `Sha1` (`new`, `update`,
`finish`), `hmac_sha256(key, message)` to sign tokens and messages, and
`equal_in_constant_time` to compare digests without telling an attacker anything by how
long it takes.
