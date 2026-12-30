# Changelog

This page lists the changes to Ebe that affect users of the language, the tools and the
vendored packages, by month, newest first.

## December 2026

### Breaking

- ebegine: `kit::WorkPool` is removed. Call `core::thread::par_chunks_mut`.
- ebegine: `gpu::bytes_of` and `bytes_of_one` take only `Plain` types: numbers, and structs
  and arrays of them without padding, whose fields are all `pub`. Make the fields of a
  uniform struct `pub` and replace `bool`, `usize` and enum fields with sized integers.
- Tools: `ebe test` runs tests and examples with `EBE_ALLOC=guard-sample` when the variable
  is not set. A test that reads freed memory can now fail. Set `EBE_ALLOC=debug` for the
  previous behavior. See [tests and documentation](docs/language/tests-and-docs.md#reads-of-freed-memory-fail-a-test).
- `vendor/`: the packages `gamekit`, `engine3d`, `gamekit_sdl`, `engine3d_sdl`, `canvas`,
  `box3d_canvas`, `gl` and `imgui_sdl3_gl` are removed. Move games to ebegine with
  [Moving a game to ebegine](docs/ebegine.md). `raylib` and `sdl3` stay.
- ebegine: `ScreenStack<S>`, `Screen<S>` and `ScreenAction<S>` have a type parameter for what
  the screens share, such as settings or a UI. The stack owns the value and passes it to each
  method. `ScreenStack::new` and `run_screens` take it. A game whose screens share nothing
  uses `()`.
- Language: a bound on a type parameter that nothing settles is an error when `()` does not
  meet it, such as `S { v: None }.n()` for `impl<T: Named> S<T>`. It compiled before, with
  `()` in the place of the type, or failed later with an error about `()`. Give the value a
  type, or write it as in `f::<i32>()`.
- Language: a closure passed to a method that calls it at most once, such as `Option::map`,
  cannot return a reference into a value that it owns. It compiled before, and the reference
  was dangling.
- Language: integer overflow in a `const fn`, a `const` block or a constant of a generic impl
  is an error while compiling. The value wrapped before. Use the `wrapping_` methods, which
  are now `const fn`, where wrapping is meant.
- Language: returning a reference into a local variable, a temporary or a by-value parameter
  is an error. So is returning a value that holds such a reference. It compiled before, and
  the reference was dangling.
- Language: a method that changes the `self` it takes by value must declare `mut self`. A
  `let` that gets its value later can be assigned twice only with `mut`.
- Language: writing through a `&` to a `&mut` is an error. So are two parameters, or two
  bindings of one pattern, with the same name.
- Language: moving a value twice in one statement, such as `take(d, d)`, is an error. It
  compiled before, and the value was dropped twice.
- Language: a float literal too large for its type, such as `1e400`, is an error instead of
  infinity.
- Language: type arguments on an enum variant apply to the enum, so `Some::<i64>(5)` is an
  `Option<i64>`. They were ignored before. Arguments that do not fit, or that a built-in
  method does not have, are errors.
- Language: an enum that contains itself with a larger type argument each time, such as
  `enum L<T> { N(T, Box<L<Vec<T>>>), E }`, is an error at its declaration. Using one made
  the compiler run out of memory.
- Language: the bounds on an impl of `Eq`, `Ord`, `Hash`, `Fmt` or `Clone` are enforced.
  Comparing two values whose type arguments do not meet them is an error at the comparison.
- CLI: `ebe check` reports errors that appear only when a generic function meets its types,
  at the code that causes them. Code that nothing calls is checked too, so a project that
  passed before can fail.
- CLI: an unknown table in `ebe.toml`, or an unknown key in `[package]`, is an error that
  suggests the closest known name. Such entries were ignored.
- CLI: `--lto` and `--target-cpu` are errors without `--backend llvm`, where they had no
  effect. `--target-cpu generic` wins over a profile with `cpu = "native"`. See [settings
  for LLVM builds](docs/packages-and-native/dependencies.md#settings-for-llvm-builds).
- CLI: `ebe tree` exits with status 1 when it reports an error.
- Core: `parse_float` accepts only decimal numbers. `"0x10"` and `"nan(123)"` are errors. A
  lone sign is `InvalidDigit` instead of `Empty`.
- Core: `Rng::range_f64` and `range_f32` panic when `low > high` or when a bound is not
  finite.
- Core: reading a number too large for its type is an error in MessagePack and CSV. It was
  stored as infinity.
- Core: `json::Error` has a `line` and a `column`, and prints them instead of the byte
  position.
- Core: `reflect::Kind` has the new variant `Box`. A `match` on `Kind` without a `_` arm
  needs an arm for it.
- Core: `Pattern::new` in `core::glob` returns an error for braces nested more than 256
  deep, or that expand to more than 4096 patterns.
- Core: `core::cli` panics for a command that no command line can satisfy, such as a
  required positional argument beside a required subcommand. Make the positional an `Option`
  or give it a `#[default]`.
- Tools: `ebe inspect` counts cyclomatic complexity as the decisions written in a function,
  plus one. Most numbers change, and with them the results of `max_function_complexity`. See
  [checking rules](docs/daemon-and-architecture/inspect.md#checking-rules).
- Tools: in `[[inspect.rules.deny]]`, a `from` or `to` that matches no package is a
  violation. Write `root` for the root package.
- Tools: `ebe inspect` commands end with status 2 when the code has errors. A name that
  several symbols share is an error that lists them.
- Tools: the ids of methods in trait impls name their type and trait
  (`shapes::Circle::Shape::area`). Update saved graphs and scripts.
- Tools: `ebe inspect hotspots --format json` and the list tools of `ebe inspect mcp` return
  an object that contains the list. `inspect_architecture` no longer includes the hotspots.
  Use `inspect_hotspots`.
- CLI: traces from `ebe run --trace` and `ebe test --trace` use a new binary `.ebetrace`
  format. Record traces made by earlier versions again. See
  [trace format](docs/trace-format.md).
- CLI: `ebe test` fails a passing test that leaves unreachable memory allocated, and shows
  where it was allocated. Pass `--leaks warn` or `--leaks off`, or mark one test
  `#[test(allow_leaks = "reason")]`. See [leak reports](docs/language/debugging-memory.md#leak-reports).
- CLI: the examples of vendor packages moved into the packages and lost their prefix. Run
  `cd vendor/ebegine && ebe run --example 2d` instead of `ebegine-2d`. Examples that use only
  the core library stay in `examples/`. See [examples](docs/packages-and-native/layout.md#examples-example).
- CLI: `ebe bundle --example <name>` puts the example's program at the top of the app, and
  the app id is the package id followed by the example name (`ebegine.cube`). Set `id` in
  `[example.<name>.metadata]` to choose another.
- Language: `TypeInfo.id` now equals `type_id::<T>()`, so the ids of types in the root
  package and in `core` changed. Regenerate data stored by type id.
- Core: `Map` and `Set` hash with a seed chosen at random when the program starts, so
  iteration order differs between runs. Set `EBE_HASH_SEED=<number>` to fix the order.
- Core: floats print with the fewest digits that read back as the same number:
  `0.1 + 0.2` prints `0.30000000000000004`, and `1e16` replaces `1.0e16`. `{:.0}` of
  `2.5` is `2`. Update expected output. See
  [how floats print](docs/language/equality-and-formatting.md#how-floats-print).
- Core: `parse_int`, `parse_uint`, `parse_uint_radix` and `parse_float` return a `Result`
  with a `ParseIntError` or `ParseFloatError` instead of an `Option`. Add `.ok()` where an
  `Option` is needed.
- Core: `str::split`, `lines`, `split_whitespace` and `chars` return iterators instead of
  a `Vec`. `for` loops work as before. Use `.collect::<Vec<_>>()` to index the pieces and
  `count()` instead of `len()`.
- Core: `Vec::extend` takes an iterator, such as `v.extend(0..n)`. Add a vector or a slice
  with `extend_from_slice`.
- Core: `collect` builds any collection that implements `FromIterator`, so name the type
  where it used to make a `Vec`: `let v: Vec<i32> = it.collect();`.
- Core: comparisons return an `Ordering` (`Less`, `Equal`, `Greater`) instead of a number.
  `impl Ord` returns one, and the closures of `sort_by`, `min_by` and `max_by` return one:
  `items.sort_by(|a, b| a.price.cmp(&b.price))`.
- Core: `Map::keys` and `values` return iterators of references instead of a `Vec`.
  `Map::entries` and `core::Entry` are gone. Write `for (key, value) in map.iter()`.
- Core: `time::Month` numbers its variants 1 to 12, so `month as u32` is the month's
  number.
- Core: `rand::fill_entropy` and `rand::entropy_u64` return a `Result`.
- Core: the prelude trait `ViewIter` is gone. `iter()` on a slice is now a method of `[T]`.
- `box3d`: `World::dump_shape_bounds` is removed, because Box3D declares the function but
  does not define it.
- `ebegine`: animation clips are sampled in seconds, not frames. `Pose::new` takes a
  `Skeleton` (`model.pose()`), `Clip::from_model(&m)` is `m.clips()`, `Clip::new` of frames
  is `Clip::from_frames`, and `CLIP_FPS` and `Animator::fps` are gone.
- `ebegine`: `pose.skin(&m, list)` is now `m.skin(&pose, list)`.
- `mcp`: `Json` keeps whole numbers as `Json::Int`, or `Json::UInt` above the largest
  `i64`, instead of `f64`. A `match` on `Json::Number` alone no longer sees them. Read
  numbers with `as_f64`, `as_i64` or `as_u64`.

### Added

- shellcore: `vendor/shellcore` shares one Ebe application core between Swift, Kotlin and C#
  apps. The generated bindings perform HTTP requests and server-sent event streams and keep a
  view model current. Core-side handlers run timers and storage. A panic starts the core again
  and keeps a recording that `replay` runs in a test. See [shellcore](docs/shellcore.md).
- Examples: `examples/feed_reader` is a `vendor/shellcore` app for macOS, iOS, Android and
  Windows with a local server. `examples/notes_core` checks the C, Swift, Kotlin and C#
  bindings.
- Core: `core::panic::catch` runs a closure and returns `Err(Panic)` instead of aborting.
  Locks in `core::sync` are released and static initializers in progress reset. Skipped
  destructors leak. See [Catching panics](docs/language/errors.md#catching-panics).
- Core: `core::library_init`, `core::set_log_hook`, and `core::clear_log_hook` prepare a
  hosted library without process-wide signal handlers and forward logs and panic text. See
  [Initializing a hosted library](docs/language/calling-c.md#initializing-a-hosted-library).
- Language: `core::sync::Arc<T>` supports reflection, `#[reflect(skip)]` exempts a field
  or variant from reflectability checks, and `#[msgpack(bytes)]` writes `Vec<u8>` as
  MessagePack binary data. See [Reflection](docs/language/reflection.md).
- CLI: `[lib]` accepts `kind = "dynamic"`, `"static"`, or both, plus `header` and
  `exports`. `ebe bundle` packages libraries into `.xcframework`, Android `jniLibs`,
  Windows folders, or Linux `lib/`. The macOS, iOS and iOS simulator builds are added to one
  `.xcframework` in `.ebe/bundle/apple/`. See
  [Shared libraries](docs/packages-and-native/layout.md#shared-libraries-lib).
- Web: threads. With `threads = true` in `[native.emscripten]`, a browser build runs jobs,
  parallel loops and `thread::spawn` on web workers that share memory. `#[cfg(threads)]`
  holds where a program can start threads. `ebe run` sends the headers that make the page
  cross-origin isolated. See
  [threads in the browser](docs/packages-and-native/shipping.md#threads-in-the-browser).
- ebegine: `AppDesc::splash` is a color that the window shows as soon as the GPU device is
  ready.
- ebegine: `ebegine::load::Loading` loads a level over several frames. Jobs read and decode,
  and the main thread commits their results within a time budget. See
  [loading a level](docs/ebegine.md#loading-a-level).
- ebegine: `ModelData::from_document` decodes a parsed glTF document on a job. With
  `ModelData::set_texture` a model uses a texture that is on the GPU already, so that models
  that show the same picture share one texture. `render::packs_pictures` names the materials
  whose pictures a model still reads itself.
- ebegine: `assets::TextureData` and `render::ModelData` decode a texture or a model on a
  job, for the main thread to upload.
- ebegine: `AssetCache::set_budget` keeps released textures on the GPU for a later load.
  `release_texture`, `release_all`, `find_texture`, `insert_texture` and `memory_used` are
  new, and so is `gpu::Texture::byte_size`.
- ebegine records the pipelines a game makes and compiles them ahead on threads in the next
  run: `Gpu::record_pipelines`, `Gpu::precache_pipelines`, `Gpu::pipeline_when_ready`, and the
  `EBEGINE_RECORD_PIPELINES` variable for an `App`.
- `Renderer::set_skip_unready_pipelines` leaves a mesh out of a frame instead of waiting for
  its pipeline to compile.
- ebegine: `Renderer::set_deferred_shaders` and `Renderer::prepare_within` compile the
  shaders of materials a few at a time, so that a level can load while a menu is drawn.
- Language: the marker trait `Plain` holds for types whose values are only their bytes. The
  compiler derives it. See [plain data](docs/language/memory-layout.md#plain-data).
- Core: `core::bytes` views bytes as a slice of a `Plain` type without copying, with `view`
  and `view_mut`, and gives the bytes of a slice with `bytes_of`.
- Language: the data of `include_bytes` starts at a multiple of 16.
- ebegine: the load log records a timeline of the start, the time spent on worker threads
  and the bytes read, and writes them as JSON when `EBEGINE_LOAD_REPORT` is set.
  `App::interactive` marks the moment the player can act. `examples/loading` measures
  loading with synthetic assets.
- ebegine: `AssetCache::wait_texture` and `wait_image` finish one background load at once.
- ebegine: `Renderer::warm` makes the pipelines of materials before they are drawn, and
  `Renderer::compile_variants` compiles every shader of materials without features.
- ebegine and sdl3_mixer: `load_sound_streamed` keeps a sound file and decodes it as it
  plays.
- Core: `fs::Mapping` maps a file, or a part of one, into memory, so that reading it copies
  nothing. In the browser it reads the bytes.
- ebegine: `Gpu` is `Clone`, and a clone is the same device, so a job can create textures,
  buffers, shaders and pipelines. The handles of `vendor/wgpu` are `Send` and `Sync`.
- vendor/wgpu: each thread has its own error scopes, so a shader that fails on one thread
  does not fail a call on another.
- ebegine: `Gpu::submitted` marks a point in the GPU's work, and `Gpu::wait_for` waits for
  it.
- CLI: `[assets] cook` in ebe.toml names an example that `ebe run` and `ebe bundle` run
  before the build, to make the files the program loads. See
  [cooking assets](docs/packages-and-native/shipping.md#cooking-assets-assets).
- ebegine: cooked models. `render::cook_model` stores the vertices of a glTF file as the
  GPU reads them, and `Model::from_glb` and `from_source` know such a file by its first
  bytes.
- ebegine_bake: the rule kinds `emodel`, `emodel_astc` and `emodel_plain` cook a GLB model
  and compress its textures. `ktx2_color` and `ktx2_astc_color` give transparent texels the
  color of their neighbors before making mipmaps.
- ebegine: a bake manifest has `order`, a list of the pak's entries in the order the game
  reads them, and the load report lists the files read.
- Core: `zip::Writer::set_alignment` starts stored entries at a multiple of a number of
  bytes, and `zip::Archive::data_range` returns the position and length of an entry's bytes.
- Core: `core::thread::submit` runs a job on the program's shared threads, with priorities,
  dependencies, groups with progress and cancellation, and a queue for the main thread. See
  [jobs](docs/language/threads.md#jobs).
- Core: `zip::Archive::open_ranged` indexes an archive and reads each entry when asked.
- Profiles: `overflow_checks = true` makes integer `+`, `-`, `*` and negation panic on
  overflow. It is off by default and can be set for one package. See [overflow
  checks](docs/packages-and-native/dependencies.md#overflow-checks).
- Examples: `examples/outpost` is a 3D shooter seen from above, built on ebegine. It has
  two missions, deathmatch and team deathmatch against bots, and runs on desktop, web, iOS
  and Android. On desktop and mobile, players on one local network can play together.
- netcode: `join_address` reads the address that a player types, and `local_addresses`
  lists the addresses of a host.
- sdl3 and ebegine: `receive_broadcasts` lets an Android app that hosts a server receive the
  broadcasts of players who look for it.
- netcode_world: `NetServer::set_visible` hides an entity from one client, and
  `NetClient::visual` eases a corrected prediction into place instead of letting it jump.
- Language: tuple structs, such as `struct PlayerId(u32);`. The name constructs the value
  and matches it in a pattern, and fields are read as `.0`. The data formats write and read
  a tuple struct of one field as the value of its field. They were an error before.
- Language: the type expected of `sum` or `product` over a range of numbers decides the type
  of the numbers, as in `let n: i64 = (0..4).sum();`. It was a type mismatch before.
- Language: `flatten` over items that are not iterators, such as `Vec`s, is an error at the
  call, and the message suggests `flat_map`.
- Tools: `ebe fmt` keeps the space between `>` and a `(` after it. It joined them before.
- Vendor: `NavGrid::visibility_polygon` in `vendor/nav` returns the outline of what can be
  seen from a point, within a range and a view angle. `NavGrid::ray_distance` returns how far
  a ray goes before it meets a blocked cell.
- Vendor: `ebegine::post::FogOfWar` darkens the ground outside outlines that the game passes,
  such as the one from `NavGrid::visibility_polygon`. It works for a top-down view.
- Tools: on Windows on x86-64, development builds record where each block was allocated.
  Panics and heap errors show a backtrace with names, files and lines. `ebe run --leaks`,
  `ebe test` and `--heap` report leaks and live memory, and `EBE_ALLOC=guard` and
  `guard-sample` work. See [debugging memory](docs/language/debugging-memory.md).
- Core: `signal::raise` no longer blocks on Windows when about 4096 signals are unread.
- Core: a `toml::Error` for a value that does not fit its type has its line and column, from
  `toml::from_str`, `read` and `read_into`. See [TOML](docs/language/data-formats.md#toml).
- Language: bounds such as `I: Iterator<Item = T>` on an impl take part in inference, so
  `Window { inner: it, prev: None }.collect()` finds `T`. See [generics and
  traits](docs/language/generics-and-traits.md#inference-from-bounds).
- Diagnostics: a type that nothing settles is reported as not inferred, with the field or
  argument to give a type. Messages showed such a type as `()`.
- Diagnostics: `<Type as Trait>::Name` and `Pairs<i32>::Name` each give one error. It
  explains that an associated type is named through a type parameter.
- Language: a `once |A| -> R` closure is called at most once, so its body can move out what
  it captured. `send once |A| -> R` can also cross threads. See [closures that are called
  once](docs/language/structs-enums-closures.md#closures-that-are-called-once).
- Core: `thread::spawn`, `Pool::submit`, the `Option` and `Result` methods such as `map` and
  `unwrap_or_else`, `Once::call` and `Arc::new_cyclic` take `once` closures. So
  `thread::spawn(|| consume(name))` compiles.
- Language: a function or inherent method can return `impl Trait`, such as
  `-> impl Iterator<Item = i32>`. The compiler infers the hidden type from the body. See
  [returning `impl Trait`](docs/language/generics-and-traits.md#returning-impl-trait).
- Language: a trait can declare constants, such as `const SIDES: i32;`, with or without a
  default. An impl gives the value, and `Square::SIDES` or `T::SIDES` reads it.
- Language: a `dyn` value converts to a `dyn` value of a supertrait, for example
  `Box<dyn Sub>` to `Box<dyn Super>`. See [converting to a
  supertrait](docs/language/generics-and-traits.md#converting-to-a-supertrait).
- CLI: `ebe run --heap` and `ebe watch --heap` report the live memory by allocation site,
  and the peak, when the program ends. `EBE_HEAP_EVERY=<seconds>` also reports while it
  runs. See [find memory that grows](docs/language/debugging-memory.md#find-memory-that-grows).
- Core: `core::heap_snapshot()` returns the live blocks and bytes by allocation site.
  `later.since(&earlier)` returns what each site gained and lost, so a cache that is never
  emptied shows with its file and line.
- Debugging: `EBE_ALLOC=guard-sample` (macOS, Linux) puts some blocks on their own pages, so
  that a use after free of one traps at the access. It takes about 1.1 times as long as the
  default. It samples the first block of each stack of calls, then one in
  `EBE_ALLOC_SAMPLE` (1000). `EBE_ALLOC_SEED` repeats a choice. See [sampled guard
  pages](docs/language/debugging-memory.md#sampled-guard-pages).
- Debugging: a development build fills a local with `0xDD` when its scope ends, if the
  program took its address. A reference left behind no longer reads the old value. See
  [locals whose scope ended](docs/language/debugging-memory.md#locals-whose-scope-ended).
- Language: the compiler warns about code that does nothing. `dead-code` is an item that
  nothing uses, `unused-field` a field that nothing reads, and `unused-variant` a variant that
  nothing constructs. `unused-assignment` is a value that nothing reads. See [code that is not
  used](docs/language/tests-and-docs.md#code-that-is-not-used). A project that passes
  `--deny-warnings` can fail.
- Language: the warning `stale-reference` reports a reference into a collection that is used
  after a call may have moved or freed its memory, such as `push` or `clear`. See
  [references across a change](docs/language/ownership.md#references-across-a-change).
- Language: Rust syntax that Ebe does not have, such as lifetimes, `x: impl Trait`, `Fn` traits,
  `mod` and `name!(..)`, is one error with the Ebe form. See [syntax that does not
  exist](docs/language/formatting-and-limits.md#syntax-that-does-not-exist).
- Language: a `use` or a path of Rust's `std` is one error that names the `core` path.
- Diagnostics: an operator on a reference is one error with the dereference to write, `**x`. A `&` in
  front of a slice that is expected gets a quick fix.
- Tools: editors offer a quick fix for such an error where the rewrite is mechanical, and
  `ebe check --format json` lists the replacements in `fix`.
- Core: `core::sync::Weak<T>` refers to the value of an `Arc` without owning it. `Arc` has
  `downgrade`, `weak_count` and `new_cyclic`. Use a `Weak` for [parent
  links](docs/language/ownership.md#parent-links-weak). The leak report suggests it for a cycle.
- Core: `core::check_leaks(checkpoint)` returns a `LeakReport` with the blocks that are lost,
  those that are possibly leaked, and why nothing was searched. A possibly leaked block is
  one that only a stack slot or a register refers to. See [checking for leaks from
  code](docs/language/debugging-memory.md#checking-for-leaks-from-code).
- CLI: `--leaks strict`, for `ebe test`, `ebe run` and `ebe watch`, and `EBE_LEAKS=strict`
  list the possibly leaked blocks. See [lost and possibly leaked
  blocks](docs/language/debugging-memory.md#lost-and-possibly-leaked-blocks).
- Tools: the leak check finds a value that was just moved out of or passed to `forget`. A
  development build zeroes its stack slot, and the check leaves out its own stack frames.
  `leaks_since` returned 0 for such a leak.
- CLI: `ebe run --leaks fail` and `ebe watch --leaks fail` make a program that leaks, or that
  cannot be checked, exit with status 1. A built program reads `EBE_LEAKS`. See [failing a
  program that leaks](docs/language/debugging-memory.md#failing-a-program-that-leaks).
- Core: `core::leak` keeps a value for the life of the program, and the leak check does not
  report it. See [memory that stays allocated on
  purpose](docs/language/debugging-memory.md#memory-that-stays-allocated-on-purpose).
- Core: `Box::into_raw` and `Box::from_raw` pass a box to C and take it back. See [memory
  that C holds](docs/language/debugging-memory.md#memory-that-c-holds).
- Tools: a leak report lists the leaked blocks that no other leaked block refers to, and
  counts what only they reach. It reports cycles, such as two `Arc` values that own each
  other. See [leak reports](docs/language/debugging-memory.md#leak-reports).
- Tools: leak reports and heap errors of a development build name the type in a block, such
  as `Box<Node>` or `4 x Node`. A leak report writes the calls of a recursion once.
- Core: `alloc_described` allocates a block and records its type for those reports. See [the
  debug allocator](docs/language/debugging-memory.md#the-debug-allocator).
- Tools: panics, heap errors, stack overflows and leak reports of a development build show
  the file and line of each frame on macOS and Linux. Reports start at your code, and
  `EBE_BACKTRACE=full` shows every frame. See [panics and
  backtraces](docs/getting-started.md#panics-and-backtraces).
- Language: a use of a reference after its value was moved, dropped or replaced is the
  warning `dangling-reference`. The compiler reports only what the code proves. See
  [dangling references](docs/language/ownership.md#dangling-references-that-the-compiler-reports).
- Language: every warning has a code, and `#[allow(code, reason = "..")]` turns warnings off
  for an item or a statement. See [warnings](docs/language/tests-and-docs.md#warnings).
- CLI: `[lints]` in `ebe.toml` sets a warning to `allow`, `warn` or `deny`, and
  `--deny-warnings` makes `check`, `build` and `test` fail on warnings. See
  [lint levels](docs/language/tests-and-docs.md#lint-levels-lints).
- Core: `sum` and `product` accept references to a copy type, so `v.iter().sum()` on a
  `Vec<i32>` returns an `i32`. See
  [sums and products](docs/language/generics-and-traits.md#sums-and-products).
- Language: `==`, `!=` and the ordering operators compare the text of a `String` and a `str`,
  so `args[1] == "exit"` compiles. See
  [comparing text](docs/language/equality-and-formatting.md#comparing-a-string-with-a-str).
- Core: a job of a `thread::Pool` can hold the last reference to the pool. Dropping it on one
  of the pool's own threads ended the program with `a thread ended without a result`. The
  captured values of a job given to `submit` are now dropped before `wait` returns.
- Core: the leak check works while threads run. It stops them and searches their stacks and
  registers, so a program or a test with a detached thread reports its leaks. Memory that a
  running thread holds is no longer reported. See [programs with
  threads](docs/language/debugging-memory.md#programs-with-threads).
- Tooling: `ebe test` marks a passing test that could not be checked for leaks because a
  thread could not be stopped, and counts such tests. `--format json` has the reason in
  `leaks_unchecked`. See [tests](docs/language/tests-and-docs.md#leaked-memory-fails-a-test).
- Core: in a development build, `process::exit` checks for writes to freed blocks and for
  leaks, as a return from `main` does. See
  [leak reports](docs/language/debugging-memory.md#leak-reports).
- Core: the float methods, `core::math` and the angle-based constructors of
  `core::math3d` can run in `const fn` and constant initializers. Common math operations
  lower to hardware instructions or LLVM intrinsics at run time. See [`core::math`](docs/language/core-library.md#numbers).
- Language: `#[cfg(..)]` can go on a statement, a match arm and a field of a struct literal.
  See [`#[cfg]` inside a function
  body](docs/language/calling-c.md#cfg-inside-a-function-body).
- Language: a pointer converts to a `dyn` pointer inside `Some(..)`, `Ok(..)`, struct, array
  and tuple literals, and function results, as in `Some(Box::new(circle))`. See [trait
  objects](docs/language/generics-and-traits.md#trait-objects).
- Language: a `match` on an integer or a `char` needs no `_` arm when its literals and
  ranges cover every value. Otherwise the error names the first missing value.
- Language: an `f32` or an `f64` can be an extra argument of a variadic C function.
- Language: a trait method can be used as a value, as in `shapes.iter().map(Shape::sides)`.
- Language: the compiler warns about structs that waste padding and enums with one large
  variant. `#[keep_order]` marks a field order as deliberate. See [memory
  layout](docs/language/memory-layout.md#padding-the-compiler-warns-about).
- CLI: a stack overflow in a development build on macOS and Linux reports the function and a
  backtrace. See [panics](docs/getting-started.md#panics-and-backtraces).
- CLI: `ebe build --locked` and `ebe fetch` compare Git dependencies with `ebe.lock` and
  restore changed files. `EBE_VERIFY_DEPS=1` makes every command do so. See [the lock
  file](docs/packages-and-native/dependencies.md#the-lock-file-ebelock).
- Core: `json::to_string_pretty` writes indented JSON, and `json::parse` reads text of
  unknown shape into a `json::Value`. See [JSON of unknown
  shape](docs/language/data-formats.md#json-of-unknown-shape).
- Core: reflection and the data formats support `Box`, `Deque`, `Set`, `SortedSet`, `Heap`
  and `SortedMap`, so a `#[reflect]` type can contain itself through a `Box`. See
  [collections and boxes](docs/language/reflection.md#collections-and-boxes).
- Core: `http::Server` has `idle_timeout`, `head_timeout` and `max_connections`. `handle()`
  returns a `ServerHandle` that stops the server from another thread. See [HTTP
  servers](docs/language/core-library.md#http-servers).
- Core: `Iterator::cloned()` yields a copy of each item of an iterator over references.
- Core: `core::stdout_failed()` returns whether a write to standard output failed. See
  [output buffering](docs/language/basics.md#output-buffering).
- Core: `strftime` supports `%D %R %u %w %V %G %C %U %W %n %t`. Tuples whose types implement
  `Default` implement it too. `core::signal_stack_begin()` sets up, for a thread that C started, a
  stack for fault reports.
- Tools: `ebe inspect layout` prints the memory layout of a type, and hover shows it.
  `ebe inspect mcp` serves it as `inspect_layout`. See [memory
  layout](docs/language/memory-layout.md).
- Tools: `[inspect.rules]` limits the size and the avoidable padding of types. See
  [budgets](docs/language/memory-layout.md#budgets).
- Tools: `ebe inspect slice <file>:<line>:<column>` prints the dataflow slice of a local
  variable.
- Tools: the call graph of `ebe inspect` includes calls through traits, destructors,
  functions passed as values, and statics. See [the call
  graph](docs/daemon-and-architecture/inspect.md#the-call-graph).
- Tools: in the `ebe inspect` viewer, **Semantic Diff** compares the text of a symbol,
  source panes show coverage, and the package map zooms and searches. See [reviewing a
  change](docs/daemon-and-architecture/inspect.md#reviewing-a-change).
- Tools: completion offers missing struct fields, `use` paths and missing trait methods. It
  reaches members through `Box`, `dyn` values and bounds, and lists the nearest names first.
  See [completion](docs/editor-setup.md#completion).
- Tools: the language server reorders struct fields to save padding, as a quick fix and a
  refactoring. VS Code draws layouts with **Ebe: Show Memory Layout**.
- Language: package groups let a package span directories. A `mod.ebe` below a first-level package joins its directory to
  the parent package, and groups can nest. See [packages](docs/language/packages.md).
- Language: `type Name = Type;` and `type Name<T> = Type;` declare type aliases, which can
  be `pub` and imported.
- Language: an impl block can declare constants, such as `impl Vec3 { pub const ZERO: Vec3 = ..; }`,
  usable wherever a constant can be, including array lengths and patterns.
- Language: constants can be structs, enums, tuples and arrays made of numbers, `bool`,
  `char` and `str`.
- Language: struct literals take the fields they do not name from another value with
  `..base`, as in `Tuning { speed: 2.0, ..Default::default() }`.
- Language: loops can have labels for `break 'rows` and `continue 'rows`, and a `loop`
  returns a value with `break value`.
- Language: float literals can be patterns, and `_` stands for a type to infer inside a
  body, as in `let v: Vec<_> = ..`.
- Language: a fieldless enum is made from its number with `E::from_number(n)`, which
  returns `None` for a number that no variant has.
- Language: `2.0 * v` works where `impl Mul<Vec3> for f32` exists, and an untyped float
  literal tries `f32` before `f64`.
- Language: a closure can capture any number of variables.
- Language: `type_id::<T>()` returns a `u64` that names a type and is the same in every
  build, and `type_name::<T>()` returns the type's name with its packages.
- Language: the built-ins `needs_drop::<T>()` and `is_copy::<T>()` are constants once the
  type is known.
- Language: `#[deprecated]` and `#[deprecated("note")]` warn at every use of a function,
  type, trait, constant or static in a body. Uses only in signatures are not reported yet.
- Language: `#[must_use]` and `#[must_use("why")]` on functions, structs and enums warn when
  a result or value is left unused.
- Language: `#[inline]` and `#[inline(never)]` are hints for LLVM release builds.
- Language: `include_str("path")` and `include_bytes("path")` put a file's contents in the
  program at build time. See
  [include_str and include_bytes](docs/language/basics.md#files-in-the-program-include_str-and-include_bytes).
- Language: `#[export]` and `#[export("name")]` give a function a C symbol name, and
  `[lib] kind = "dynamic"` builds the exported functions into a shared library. See
  [exporting a function](docs/language/calling-c.md#exporting-a-function-by-name).
- Language: C can call Ebe functions that take and return `#[copy]` structs by value
  through function pointers, which C libraries use for callbacks.
- Language: a package's own sources can name the package in paths, such as `use imgui::sys;`
  inside imgui.
- Core: integer types gain methods for overflow (`checked_add`, `overflowing_add`, `saturating_add`,
  `wrapping_add` and the others) and for bits (`leading_zeros`, `count_ones`,
  `rotate_left` and more). `+`, `-` and `*` still wrap.
- Core: integer types have `to_le_bytes`, `to_be_bytes`, `to_ne_bytes` and the matching
  `from_*_bytes`, except `isize` and `usize`.
- Core: `{:e}`, `{:.Ne}` and `{:E}` format numbers in scientific notation, and `{:.N}` takes
  any number of decimals.
- Core: `str` gains `rfind`, `rsplit_once`, `strip_prefix`, `strip_suffix`, the
  `trim_*_matches` methods, `splitn`, `rsplit` and `char_indices`. Searching methods take a
  `str` or a `char`.
- Core: `String` gains `insert`, `insert_str`, `pop`, `remove`, `retain`, `reserve` and
  `capacity`. `Vec` gains `drain(range)`, `split_off`, `resize` and `resize_with`.
- Core: slices gain `get`, `first`, `last`, `contains`, `split_at`, `binary_search`,
  `chunks`, `windows`, `iter_mut`, `swap`, `reverse`, `fill` and more. Arrays and `Vec`
  have them too.
- Core: `sort_unstable`, `sort_unstable_by` and `sort_unstable_by_key` sort slices, arrays
  and vectors in place without allocating.
- Core: `Iterator` gains `filter_map`, `flatten`, `skip_while`, `map_while`, `scan`,
  `inspect`, `cycle`, `partition` and `product`.
- Core: `Option` gains `or`, `xor`, `filter`, `zip`, `map_or`, `ok_or_else` and
  `unwrap_or_default`, among others. `Result` gains `and`, `or`, `map_or`, `unwrap_err`,
  `is_ok_and` and others.
- Core: the new prelude traits `Default` and `One` provide a type's default value and its
  one, also through `default_of::<T>()` and `one_of::<T>()`.
- Core: `SortedMap` and `SortedSet` keep their keys in order. `Map` and `Set` gain
  `with_capacity`, `reserve` and `into_iter`, and `Map` gains `into_keys` and `into_values`.
- Core: `thread::Builder` starts a thread with a name and a stack size, and returns an
  error where `thread::spawn` panics. `bounded(0)` makes a rendezvous channel.
- Core: `Pool::for_each` and `Pool::chunks_mut` run parallel loops on a pool's threads, for
  work that runs every tick.
- Core: `core::math3d` is 3D and 2D math in `f32` (right-handed, Y up) with glam's names:
  vectors, `Quat`, matrices, `Transform`, `Rot2`, `Affine2`, planes, rays, boxes and
  frustums. `raylib` and `box3d` convert to and from these types.
- Core: `core::simd` has `F32x4`, `I32x4`, `U32x4` and `Mask32x4`, which use the 128-bit
  vector unit: NEON on arm64, SSE on x86-64 and simd128 in the browser.
- Core: `core::compress` compresses and decompresses DEFLATE, zlib and gzip data.
  `core::zip` reads and writes zip archives.
- Core: `core::toml`, `core::csv` and `core::msgpack` read and write `#[reflect]` values
  in the same form as Rust's `toml`, `csv` and `rmp-serde` crates. See
  [data formats](docs/language/data-formats.md).
- Core: `core::json` reads `#[default]`, `#[json(skip)]`, `#[json(alias = "old")]` and
  `#[json(rename_all = "camelCase")]`.
- Core: `core::rand::ChaCha` produces the same numbers as Rust's `rand` 0.9 for the same
  seed.
- Core: `core::env` has every directory of the Rust crate `directories`, and
  `core::app::project_dirs()` names a program's directories from `[metadata]`, including
  the new `organization` field.
- Core: `env::locale()` returns the user's language tag, `net::interfaces()` lists network
  interfaces, and `os::usage()` and `os::machine()` report memory, processor time and
  system details.
- Core: `UdpSocket::bind_shared` binds a port that other sockets may bind too, and
  `trim_heap()` returns freed memory to the system.
- Core: `core::dylib::Library` loads shared libraries at run time.
- Core: `core::set_panic_hook(hook)` calls a function with the first panic's message and
  location before the program aborts, for crash reports.
- Core: development builds use a debug allocator that stops the program with both stacks
  on a double free, a use after free or a write past a block. `EBE_ALLOC=system` turns it
  off. See [the debug allocator](docs/language/debugging-memory.md#the-debug-allocator).
- Core: development builds report leaked memory when `main` returns, grouped by where it
  was allocated. `EBE_LEAKS=0` turns this off, and `core::leaks_since` checks from code.
- CLI: panics in development builds print a backtrace. `EBE_BACKTRACE=0` turns it off and
  `EBE_BACKTRACE=1` turns it on in release builds. See
  [panics and backtraces](docs/getting-started.md#panics-and-backtraces).
- CLI: both backends write debug information, so lldb and gdb stop at lines, step, and
  show local variables with their types. `EBE_DEBUG_INFO=0` leaves it out. Windows has
  none yet.
- CLI: `ebe build`, `run`, `test`, `check` and `bundle` show a progress line in a terminal
  and end with the time taken. `EBE_PROGRESS=plain` or `never` changes it.
- CLI: `--trace-limit`, `--trace-exclude` and `--trace-paused` control trace size, and
  `core::trace_pause()` and `trace_resume()` control recording from the program. Traces
  stream to disk and survive Ctrl-C.
- CLI: `ebe inspect trace` reads large traces in one pass, and `--format perfetto` writes
  a Perfetto trace.
- CLI: `ebe watch` rebuilds and restarts the program when a source file changes.
  `ebe watch --hot` patches the running program instead (macOS and Linux, Cranelift), and
  `core::hot::keep` keeps values across restarts. See [watching](docs/getting-started.md#watching).
- CLI: a project can build several programs with `[bin.<name>]`, and `--bin <name>` picks
  one. See [several programs](docs/packages-and-native/layout.md#several-programs-bin).
- CLI: `[metadata]` in `ebe.toml` describes programs (name, id, version, icon, resources),
  layered by system and by program. `core::app` reads it. See
  [application metadata](docs/packages-and-native/shipping.md#application-metadata-metadata).
- CLI: `ebe bundle` lays programs out for install: a signed `.app` on macOS, an AppDir and
  an AppImage on Linux, a zipped directory on Windows, and a page for the browser.
  `core::app::resource_dir()` finds the resources. See
  [ebe bundle](docs/packages-and-native/shipping.md#ebe-bundle).
- CLI: Windows executables carry the icon and version from `[metadata]`, and
  `windows_subsystem = "gui"` starts them without a console. raylib and SDL windows can
  show the icon, and browser builds use it as the favicon.
- CLI: `[features]` declares optional parts of a package, `#[cfg(feature = "..")]` tests
  them, and `--features` and `--no-default-features` choose them. See
  [features](docs/packages-and-native/dependencies.md#features-features).
- CLI: a dependency can be `optional = true`, left out with its native code until a
  feature turns it on. `[native.feature_defines]` and related tables pass C definitions and
  frameworks by feature.
- CLI: package examples in `examples/` run with `ebe run --example <name>`, are checked
  by `ebe check` and the editor, and run under `ebe test` when they end in `// Output:`.
  `[dev-dependencies]` serve examples and tests.
- CLI: `ebe test` runs the examples in doc comments, checking `// =>` values and
  `// Output:` comments. `ebe test --doc` runs only those. See
  [tests and documentation](docs/language/tests-and-docs.md).
- CLI: dependencies can come from Git (`name = { git = "..", tag = "v1" }`), pinned to a
  commit in `ebe.lock`. `ebe fetch`, `--offline` and `--locked` control fetching. See
  [git dependencies](docs/packages-and-native/dependencies.md#git-dependencies).
- CLI: `name = { vendor = true }` takes a package that comes with the compiler, so a
  project needs no checkout of the Ebe repository. `ebe add <name> --vendor` writes the
  line. See [vendor packages](docs/packages-and-native/dependencies.md#vendor-packages).
- CLI: `ebe init`, `ebe add`, `ebe update`, `ebe tree`, `ebe completions` and
  `ebe new --lib` are new commands. `ebe fmt -` formats standard input.
- CLI: `ebe doctor` checks the tools that builds call, the daemon and `EBE_HOME`, and
  reports what each tool is needed for. On macOS it checks the tools Xcode provides.
  `--format json` prints the report as JSON.
- CLI: `ebe daemon stop --everywhere` stops every daemon of the user.
- CLI: `ebe check --format json` and `ebe build --format json` print diagnostics as JSON
  lines, and diagnostics have codes such as `unused-variable`. See
  [diagnostics for tools](docs/getting-started.md#diagnostics-for-tools).
- CLI: `ebe test --no-run` builds the tests and prints how to run each one.
- CLI: `ebe doc` documents traits, the methods of built-in types, aliases, impl constants
  and package examples, links `[Name]` in doc comments, and writes Markdown or JSON.
  `ebe doc show core::Vec::push` prints one item.
- CLI: `ebe new` and `ebe init` write an `AGENTS.md` for coding agents, and the repository
  has an Agent Skill in `skills/ebe/SKILL.md`. See [agents](docs/agents.md).
- CLI: `[package] description` sets a one-line summary of a package, which the
  documentation shows.
- CLI: `[native.source_cflags]` adds compiler flags to single C sources, and
  `[native.emscripten]` takes `js_libraries` and `pre_js`.
- CLI: a program can link several packages built with `[native.cargo]`, and
  `[native.cargo]` takes `env` for variables the crate reads at build time.
- Tools: nightly builds and tagged releases are published for macOS (arm64, x86-64), Linux (x86-64,
  arm64) and Windows (x86-64), with LLVM built in so web and phone targets work. See
  [distribution](docs/distribution.md).
- Tools: `curl -fsSL https://ebe.mevlyshkin.com/install.sh | sh` installs the latest
  nightly with the vendor packages into `~/.ebe`, updating in place. `EBE_CHANNEL=stable`
  and `EBE_VERSION` choose another release.
- Tools: the website publishes the API reference of the core library and every vendored
  package, with search, a page per package example, a Markdown twin of every page and
  `llms.txt`.
- Tools: `ebe inspect --serve` shows a trace timeline per thread, a flame graph and a
  table of functions. Its Call Explorer opens on the root package's `main` and has an
  Outline view.
- Tools: [porting from Rust and Bevy](docs/porting-from-rust-bevy.md) is a guide to
  porting a Bevy game by hand.
- Editors: the language server shows **Run test** and **Debug** lenses above tests, and
  VS Code shows **Run example** and **Run doc test**. **Debug** starts the test under
  CodeLLDB.
- Editors: the language server adds workspace symbols, go to implementation, highlighting
  of the symbol under the cursor, folding ranges and expanding selection.
- Editors: inlay hints show inferred variable types and parameter names at calls.
- Editors: quick fixes import a missing name or trait, add or remove `mut`, rename an
  unused variable, remove an unused import, and add missing `match` arms.
- Editors: VS Code has **Ebe: Watch** and a `watch` task.
- Platforms: programs build for iPhone and Android with `--target ios`, `ios-sim` and
  `android`. `ebe run` and `ebe test` start them in the simulator or on a device. See
  [mobile](docs/mobile.md).
- Platforms: `ebe bundle` makes signed iOS apps and Android APKs from `[metadata]`, and
  `ebe run --target ios` installs an app on a paired iPhone.
- Platforms: `ebe bundle --export-project` writes an Xcode project or a Gradle project
  that builds the program with `ebe`.
- Platforms: `[native.ios]` links xcframeworks, and `[native.android.gradle]` adds Java
  sources and Maven dependencies. `[metadata.android]` takes `meta_data`, `keystore` and
  `profileable`.
- Platforms: `[native.ios.cargo]` and `[native.android.cargo]` cross-compile a package's
  Rust crate for phones.
- `basisu`: reads KTX2 files and transcodes Basis Universal data to BC, ASTC and ETC2
  formats.
- `box3d`: the new package builds Erin Catto's Box3D 3D physics engine, with a safe API, a
  character mover and stepping on a thread pool. `box3d_raylib` draws a world.
- `box3d_ragdoll`: the new package makes ragdolls of skeletons in a Box3D world, including
  powered and partial ragdolls that blend back into animation.
- `collide2d`: the new package detects collisions of 2D bodies that a game moves itself:
  circles, capsules and boxes, with layers, sensors, contact events, and ray and shape
  casts. It has no solver.
- `ebegine`: the new game engine runs on wgpu and SDL3 on the desktop, phones and browsers
  with WebGPU. It has a frame loop, input, audio, assets, 2D drawing, text, UI and a lit 3D
  renderer.
  See [ebegine](docs/ebegine.md).
- `ebegine`: devices report a tier: `Baseline`, `High` (compute, storage buffers, indirect
  draws, compressed formats) or `Ultra` (binding arrays, multi-draw). `AppDesc.max_tier`
  or `EBEGINE_TIER` limits it.
- `ebegine`: `Renderer::render_view` draws a lit view in one call, with named and timed
  passes. On the High tier it adds a depth prepass with normals and motion vectors.
- `ebegine`: the renderer has spot lights, up to 256 clustered lights with a shadow atlas
  on the High tier, rectangular area lights, light cookies, soft and contact shadows, and
  custom light functions per material kind.
- `ebegine`: scenes take environment light from cube maps, panoramas and `.hdr` files, a
  physically based sky with clouds, reflection probes, baked irradiance volumes and
  lightmaps.
- `ebegine`: the High tier adds ambient occlusion, screen-space reflections, one-bounce
  global illumination and volumetric fog.
- `ebegine`: post-processing offers temporal anti-aliasing and upscaling, dynamic
  resolution, SMAA, auto exposure, depth of field, motion blur, lens flares, god rays and
  color grading from `.cube` files.
- `ebegine`: materials can have layers (clear coat, sheen, anisotropy, transmission,
  subsurface), read from glTF `KHR_materials_*`, and parallax occlusion mapping. Decals and
  order-independent transparency are new.
- `ebegine`: the renderer adds GPU particles, morph targets, GPU frustum and occlusion
  culling, multi-draw, bindless materials on Ultra, crowds, levels of detail and visibility
  ranges.
- `ebegine`: textures can be streamed, read from KTX2 files, sampled anisotropically,
  limited in size, and loaded and unloaded in the background.
- `ebegine`: skeletal animation runs without a GPU, with skeletons, clips, retargeting,
  root motion, masks, a layered animator and inverse kinematics helpers.
- `ebegine`: 2D worlds draw instanced sprites with WGSL materials, shapes, meshes, text and
  particles that read `.particle.ron` effects, at a render scale. Atlases packed by `rpack`
  load by name.
- `ebegine`: `Draw2d::shape` draws distance-field shapes for interfaces, and games can add
  their own as WGSL shape programs.
- `ebegine`: CPU particles gain ring shapes, swirl and pull forces, kill spheres,
  velocity-aligned quads and color gradients, and `Trail` draws ribbons.
- `ebegine`: `layout` lays out UI nodes by flexbox and CSS grid without a GPU, and
  `ui::Tree` is a retained UI with widgets, focus, drag and drop, tooltips and animations.
- `ebegine`: `ui::Tree` supports gamepad navigation, touch scrolling, gradients, shadows,
  rounded images, templates in bevy_hui's markup and a screen-reader description of the
  tree (`Tree::accessible`).
- `ebegine`: text supports kerning, fallback fonts, distance-field glyphs, rich text markup,
  outlines and soft shadows.
- `ebegine`: audio buses form a graph with gain, low-pass filter, reverb, limiter, sends,
  voice limits and meters.
- `ebegine`: input adds action contexts, keys F13 to F24, gamepad gyroscope and touchpad,
  Steam Deck detection, button names and glyphs per pad kind, and on-screen touch sticks.
- `ebegine`: on phones, games can read safe areas, display scale, suspend and resume,
  low-memory events and accessibility settings, and use haptics, refresh rates and the
  Android Back key.
- `ebegine`: `kit::History` keeps undo and redo steps, `kit::Store` saves settings between
  runs, and `kit::Ease` adds quartic, circular, bounce, elastic and step curves.
- `ebegine`: `AppDesc::pipeline_cache` keeps compiled shaders between runs on Vulkan. A
  game's first frame on a Galaxy A05s came at 2.0 s instead of 3.9 s.
- `ebegine`: games can add full-screen WGSL passes, a custom sky layer, materials that read
  scene depth, and texture slots for arrays, cubes and 3D textures.
- `ebegine`: `golden` compares rendered images with ones kept beside the tests, and
  `FrameGraph::time_passes` times every pass on the GPU. The `showcase` example turns each
  renderer feature on and off.
- `ebegine_cloth`: the new package simulates cloth, based on bevy_silk.
- `ebegine_imgui`: docking layouts can be saved and loaded, and `Preview` shows a texture
  the game draws into in a tool window.
- `engine3d`: the new 3D runtime on raylib has fixed steps, cameras, a lit renderer with
  cascaded shadows, post-processing, instancing, particles, skinned models and split
  screen.
- `gamekit`: input actions support rebinding and up to four local players. Gamepad focus,
  distance-field HUD shapes, layout rows and grids, text wrapping and an audio mixer are
  new.
- `gltf`: reads `.gltf` files with external buffers, and `Writer` writes `.glb` files.
- `i18n`: the new package reads translations from CSV tables, with plural forms and
  fallback to the first language.
- `lua`: the new package embeds Lua 5.4.8, built from source and sandboxed, with handles,
  `#[reflect]` conversion, an instruction limit and LuaLS definitions.
- `mcp`: the new package lets agents drive a running program over the Model Context
  Protocol. The bridge takes `--name`, `--ready-timeout` and `--idle-exit`.
- `meshopt`: the new package simplifies and optimizes meshes with meshoptimizer 1.3.
- `netcode`: the new package connects games to an authoritative server, with reliable and
  unreliable messages, tick sync, interpolation, prediction, lag compensation, server
  passphrases and local network discovery.
- `netcode_box3d` and `netcode_iroh`: the new packages replicate Box3D bodies over
  `netcode` and carry `netcode` over iroh's QUIC datagrams.
- `netcode_world`: the new package replicates a `world` over `netcode`, with prediction,
  interpolation, rooms and a host client.
- `phosphor`: the new package adds Phosphor Icons 2.1 to Dear ImGui as a font.
- `raven`: the new package provides native windows, widgets, dialogs, drawing and XML
  documents through the Raven 0.3.1 GUI library, built from source on every platform Ebe
  supports.
- `raylib`: `set_file_source` loads raylib's files from an archive or other source.
- `sdl3`: builds for iOS and Android. Its drivers are features, all on by default, and
  Bluetooth on iOS is the opt-in `bluetooth` feature.
- `texenc`: the new package makes GPU textures in tools: BC7, BC4, BC5 and ASTC, mip
  chains, and KTX2 and PNG files.
- `tracy`: the new package builds the Tracy profiler 0.15.0 client, with zones, frame marks
  and plots.
- `ufbx`: the new package reads FBX and OBJ files with ufbx 0.23.1 and converts them to
  glTF.
- `wgpu` and `wgpu_sdl3`: the new packages provide WebGPU on the desktop, phones and the
  browser, in an API shaped like Rust's wgpu.
- `world`: the new package is an entity store modeled on Bevy's ECS, with queries, change
  detection, resources, messages, schedules, states, and saving and loading as
  MessagePack.
- `world`: worlds support observers, component hooks, relationships, disabled entities,
  sub-states, required components, groups, and parallel queries and systems.
- `world`: `World::set_system_spans` calls a function before and after every system, for
  profiler zones.
- `world_imgui`: the new package inspects a `world` in Dear ImGui.
- `yarn`: the new package runs Yarn Spinner dialogues compiled ahead of time.
- `zstd`: the new package builds Zstandard 1.5.7 from source.

### Changed

- CLI: `TMPDIR` and `XDG_RUNTIME_DIR` no longer choose the directory of the daemon's socket
  on macOS and Linux. Set `EBE_RUNTIME_DIR` to move it.
- CLI: a program that ends with status 0 after a failed write to standard output exits with
  status 1 and prints an error.
- CLI: `ebe test --coverage` counts only lines where a statement or the last expression of a
  block starts.
- Core: `json::read_into` and `ron::read_into` check the whole text before they change
  anything.
- Core: `Duration` arithmetic and constructors stop at the limits instead of wrapping, and
  `Date::from_days` stops at the years an `i32` holds. `parse_rfc3339` rejects offsets past
  `23:59`.
- Core: `parse_uint` accepts a leading `+`. `math::min` and `math::max` treat a NaN as
  `f64::min` and `f64::max` do. JSON writes an `f32` with its own shortest digits.
- Tools: references and rename treat a trait's method and the methods that implement it as
  one. The outline lists each `impl` with its methods.
- Tools: the list tools of `ebe inspect mcp` accept `limit` and `offset`, and report what
  they left out.
- `tls`: the README explains how to install OpenSSL on each system.
- Language: temporaries made in a `let` are dropped at the end of the `let` when the
  variable cannot point into them, so `let n = *counter.lock();` releases the lock at once.
- Core: `core::json` reports a missing field as ``missing field `x` of `T` ``.
- Tools: in `ebe inspect` and the language server's call hierarchy, calls written in
  closures count as calls of the enclosing function.
- Tools: Ebe is licensed under MIT or Apache-2.0, at your option.
- `imgui`: Dear ImGui comes from its docking branch, which adds `DockLayout` and
  `Workspaces`. A `Timeline` widget and fonts loaded from bytes are new.
- `world`: a query that names a term twice panics where it first runs instead of where it
  is made.

### Fixed

- Tools: a project with a dynamic library and a `fn main` no longer fails to link with
  `library not found` when both are linked again, such as after their files are removed.
- ebegine: on macOS, a program started from a terminal requests focus instead of opening
  behind it. On desktop platforms, the window appears once the GPU device exists.
- imgui_sdl3: on macOS, a program started from a terminal requests focus instead of opening
  behind it.
- ebegine: an app without a window draws again after `App::recover_device`. It ended
  with a GPU validation error when it waited for a frame of the old device.
- ebegine_bake: a `ktx2_*` rule reports a picture whose sides are not multiples of 4. It wrote a
  texture that failed to load.
- ebegine: `TextureOptions::max_size` also limits a KTX2 texture, by leaving out its mip levels
  over the limit. It had no effect on KTX2 files.
- ebegine: a two-channel (BC5) normal map, as `ktx2_normal` bakes it, lights a surface as
  the full map does. The built-in materials read a blue channel that it does not have.
- `core::os`: on Apple platforms, `memory_usage` no longer writes past a local variable. A dev
  build made with the LLVM backend returned `None`.
- Debugging: the backtrace of an LLVM release build ends at `main`. It also listed the C
  runtime's `start` when `main` was inlined into the C entry point.
- Debugging: on macOS, a debugger finds the lines and functions of a file whose first
  function uses a string. It found nothing in such a file.
- CLI: with the machine-wide cache, `include_str` and `include_bytes` could put another
  project's file in a program. A copied project directory could also run the original's
  executable.
- `raven`: the package builds and links on Windows again.
- ebegine: the examples that read fonts or models run from the repository again. They looked
  for the files in the package's directory.
- ebegine: a device without arrays of cube textures, such as the iOS Simulator, now gets the
  Baseline tier. It got the High tier, and `Renderer::new` failed with a shader error.
- sdl3: `orientations` in `[metadata]` now holds on Android. SDL replaced it with every
  orientation when the window could be resized.
- CLI: `ebe fmt` no longer puts a space before the bracket of an index on a tuple field, a
  string literal or a `?`. It wrote `t.1 [0]`.
- ebegine: `run_game` with a fixed time step hands each press to one `update`. A press in a
  frame without an update was lost, and a frame with several updates reported it to each.
  Typed text, mouse movement and gamepad presses follow the same rule. `draw` still sees what
  the frame brought.
- Core: when `signal::Signals::new` failed, a signal that it had not yet taken over lost the
  setting from `signal::ignore` and got its default action.
- CLI: a build could accept a `use` of an item after its package had removed `pub` from it. A
  cold build rejected it.
- CLI: the compiler daemon could accept a full path into a `core` package after its `use` was
  removed.
- Core: a `json::Error` for an unknown member, or for a missing field of an enum variant,
  pointed at the blanks before it. It could name the previous line.
- Language: `<`, `<=`, `>` and `>=` return `false` when the order of two structs, tuples, arrays or
  other values depends on a NaN. `cmp` and sorting keep their
  [total order](docs/language/equality-and-formatting.md#values-that-hold-a-nan).
- Language: an array length that names a constant computed by a `const fn` or by `size_of` is
  the value of that constant. It was 0 in some programs.
- Build: editing a `const fn` updates all that calls it while compiling. A cached build could
  keep the old value of a `const` block, a trait default or a constant of a generic impl.
- Language: `const_assert` accepts a condition that calls a `const fn`.
- Language: calling a trait function without `self` for a `dyn` type is a compile error. The
  compiler reported an internal error.
- Diagnostics: a constant that depends on itself, or whose array length is not known, is
  reported once.
- Language: printing or comparing `*p` no longer crashes when `p` is an `Arc<dyn ..>` or
  a pointer type you wrote that derefs to a `dyn` value. The same applies to `&*p`.
- Language: `dangling-reference` and `stale-reference` report a method call on a `dyn` value.
- Language: a `Cell`, or another value that can change through a `&`, is not said to still
  hold a reference that it held before. Returning a `Cell` after `set` gave it a reference
  that lives long enough was an error.
- Language: `dangling-reference` reports a use of a reference into a `Box` after that box
  became a `Box<dyn ..>` and was moved or dropped. The move was lost in the conversion.
- Language: returning `Box::new(..)` of a reference to a local, or of a value that holds one,
  is an error. It compiled before, and the reference was dangling.
- Language: a generic function that converts a `&T` or a `Box<T>` to a `dyn` value compiles
  when `T` is a `dyn` type. It failed with an internal error.
- `core::net`: on macOS and iOS, a socket for every address with port 0 no longer gets a port
  that an IPv4 socket of another program has. Local connections went to that program.
- Core: the debug allocator counts the headers of freed blocks against the size of its
  quarantine. A program that made and dropped many small blocks could use gigabytes of memory
  in a development build. The quarantine now takes up to 96 MiB. A freed block larger than
  that no longer pushes the other blocks out.
- `core::fs`: `disk_space` returns the right sizes on macOS and iOS. It returned the largest
  `u64` for all three.
- CLI: the leak check on Linux no longer misses lost blocks now and then. It read the line
  table of the program, whose numbers can look like addresses of blocks.
- `box3d`, `imgui`, `wgpu`: the leak check no longer reports memory that only the C library
  refers to.
- Language: `assert_eq` and `assert_ne` view a `String` as text after the second value has
  run. A second value that grew the `String` made them read freed memory.
- Language: moving a captured variable out of a closure names the variable and explains
  that the closure owns it and may be called more than once. It reported a move "out of
  borrowed content" or out of a field.
- Language: a `let` combined with `&&` or `||` in a condition or in `let .. else` is one
  error that suggests what to write. It reported several type errors.
- CLI: `ebe clean` and `ebe daemon stop` stop a daemon whose socket they cannot reach,
  because it was started with another `TMPDIR` or `XDG_RUNTIME_DIR`, or because the socket
  file is gone. A daemon records its process and endpoint in `daemon.info`, and one that
  answers on neither endpoint stops on `SIGTERM`. See [how clients
  connect](docs/daemon-and-architecture.md#how-clients-connect).
- CLI: `ebe clean` and `ebe daemon stop` stop a daemon whose socket they cannot reach. A
  daemon records its process and endpoint in `daemon.info`, and one that answers on neither
  endpoint stops on `SIGTERM`.
- CLI: a daemon that does not stop within 20 seconds is reported with its process id and the
  path to its log, instead of only the instance name.
- Language: `%` on floats returns the exact remainder, as C's `fmod` does. `1.0 % 0.1` was
  `0.0`.
- Language: two `#[export]`s with the same name in a program are reported by `ebe check`
  instead of causing an internal compiler error.
- CLI: an edit to the core library's sources in the machine-wide cache no longer reaches
  builds. The files are read-only, and each compiler checks them when it starts.
- CLI: a dependency reached through a symbolic link is rebuilt when the link points to
  another directory.
- CLI: one run of `ebe fmt` is enough for `ebe fmt --check` to pass.
  `ebe fmt --stdin --check` reports unformatted input.
- CLI: source files that start with a UTF-8 byte order mark compile.
- CLI: errors in `ebe.toml` are reported at the line that causes them. An unknown feature in
  `--features` fails at once.
- CLI: the debug allocator checks freed blocks when `main` returns or a test ends, so a late
  write to freed memory is always reported.
- CLI: backtraces of LLVM builds name the right function for a call that does not return.
- Core: `fs::write_atomic` keeps the permissions of the file it replaces, and follows a
  symbolic link instead of replacing it.
- Core: `fs::copy` rejects copying a file onto itself. It emptied the file before.
- Core: a panic or `process::exit` while `term::RawMode` is active restores the terminal.
- Core: in `core::cli`, a command with a required positional argument and subcommands
  accepts its subcommands.
- Core: idle or slow connections no longer take all the threads of an `http::Server`.
- Core: `core::http` never sends a header that contains a line break or a NUL byte, and
  rejects a received head with a bare carriage return. Text from outside the program can no
  longer add headers.
- Core: malformed chunk sizes and signed `Content-Length` headers are answered with 400
  instead of 500.
- Core: `core::csv` treats a quote inside an unquoted field as part of the field, as in
  `5" nail`.
- Core: `Test::skip` no longer hides a failure that the test already recorded.
- Core: `io::Error` shows the system's message for an error code without a kind, such as
  `no space left on device`.
- Tools: `ebe inspect diff` no longer reports a function as changed when lines are added
  above it or when it moves within its package.
- Tools: `ebe inspect` trace tables name methods and generic functions in full, and count
  the time of a recursive call once.
- Tools: several Ebe projects in one VS Code window each get a working language server.
- Tools: `ebe lsp` starts when `ebe.toml` cannot be read, and shows the error in that file.
- Tools: typing in an opened core library file no longer produces errors across the project.
- CLI: LLVM builds no longer hang now and then.
- CLI: `ebe test --features` and `--no-default-features` take effect.
- CLI: two daemons of different `ebe` builds no longer compile the same native archive at
  once, and the directory `ebe` starts in no longer makes native archives stale.
- Language: the values a `while let` looked at are dropped in each round of the loop
  instead of once after it.
- Core: allocations aligned to more than 16 bytes get their alignment.
- `ebegine`: `App::set_vsync` takes effect with the next frame. Calling it during a frame
  aborted the program on Android.
- `ebegine`: the safe area of an immersive Android window no longer adds padding for the
  hidden system bars.
- `ebegine`: a node moved inside an `overflow: hidden` frame no longer shows outside it.
- `ebegine`: a frame with more than 256 views no longer reads past the end of a buffer.
- `ebegine`: text in a 2D scene no longer loses a frame in the browser.
- `gltf`: a document read and written again keeps the file paths of its images, and data
  URIs are decoded.
- `ufbx`: meshes without triangles are left out, and vertices without skin weights are
  bound to the first joint.
- `imgui`: `Workspaces` applies its dock flags whichever workspace is shown.
- `raylib`: `end_texture_mode`, `begin_drawing` and `end_drawing` reset the drawing size
  to the window's.
- `wgpu_sdl3`: a window on macOS no longer stays black for a whole run.
- `world`: messages sent in a frame reach fixed-tick systems when frames are faster than
  ticks.

### Faster

- Tools: `ebe bundle` and `ebe run` store `.pak` and `.zip` resources without compression in
  an Android package, so a game reads one in ranges without inflating it from the start.
- ebegine: a model's pictures are decoded side by side.
- A first launch, before the GPU driver has compiled anything, is up to three times faster.
  The renderer compiles the pipelines of its effects on threads and waits only for those a
  frame uses. `Renderer::warm` compiles a level's pipelines side by side.
- Jobs of `Priority::Low` never occupy every shared thread, so work submitted later does not
  wait behind them.
- Core: the parallel loops run on threads that already exist instead of starting threads at
  each call, and a loop inside a job or another loop is parallel too.
- ebegine: an app without a window, or with a window that gets no frames, stays at most two
  frames ahead of the GPU. It ran as far ahead as it could record, and a later frame waited
  for all of that work, so loading screens in headless runs stalled for hundreds of
  milliseconds.
- vendor/wgpu: buffers and textures are placed in memory blocks of 32 to 128 MiB instead of
  128 to 256 MiB. On integrated graphics the driver zeroes a block when it is first used, so
  startup takes less time and the frames that need a new block stall for less.
- ebegine: background loads unpack KTX2 files on the loading threads.
- ebegine: background loads read files on the loading threads, one fewer than the
  processors, and not on the main thread.
- ebegine: a pak is indexed when added, and each file is read when asked for, so a pak takes
  no memory of its size.
- ebegine: a material kind compiles one shader when it is made and the others when first
  drawn, which takes most of the time out of `Renderer::new`.
- Core: `zip::Archive::find` looks a name up in an index instead of comparing every entry.
- Builds: optimized code that Cranelift compiles runs faster. Ebe now inlines small
  functions into it and keeps the fields of struct locals in registers. In the benchmarks of
  `benchmarks/runtime`, vector math and the physics loop run about 4 times as fast. A cold
  release build takes 30 to 40% longer, and its backtraces can list fewer functions.
- CLI: programs that allocate a lot run faster in development builds. The debug allocator
  adds 20 to 45% less time than before, and a leak check of many blocks takes about half as
  long.
- Core: matching in `core::glob` takes time proportional to the length of the pattern times
  the length of the name. Patterns with several `*` took exponential time.
- Core: a thread that waits to print sleeps instead of spinning.
- Core: some structs of `core` and the vendored packages have a new field order and take
  fewer bytes.
- CLI: a build with nothing changed went from 12.9 ms to 9.4 ms on a 233,000-line project.
- CLI: a hot patch after a function body edit went from 280 ms to 100 ms on a
  168,000-line project.
- CLI: C libraries of all packages compile in one pool. A cold build of a game on raylib
  and Dear ImGui went from 6.2 s to 3.1 s.
- CLI: native archives are kept when their files are written again with the same bytes,
  as reinstalling the compiler does.
- CLI: LLVM release builds inline small functions across files, which made vector math
  1.7 times faster and a physics loop 4.6 times faster.
- CLI: `ebe bundle` stores files that do not compress, such as paks, so a phone reads them
  without inflating them.
- Platforms: shared libraries on Linux and Android call their own functions directly. The
  indirect calls took 6% of a game's time on an Android phone.
- `ebegine`: the 2D shader does only the work each quad needs, and invisible fills are
  skipped. A menu took 9.5 ms instead of 26 ms on an Adreno 610.
- `ebegine`: a frame that repeats the previous frame's materials, passes and text
  allocates nothing.
- `ebegine`: `AppDesc.fullscreen` opens the window covering the display, which starts an
  Android game up to half a second sooner. On Android, ebegine tries Vulkan before loading
  OpenGL ES.
- `world`: queries run through the smallest table they name, test filters directly and
  allocate nothing. A dense join is about twice as fast.

## November 2026 and earlier

The repository's history starts on 1 December 2026, so the changes below are not dated
individually.

### Breaking

- Language: `trait`, `dyn`, `where`, `static`, `async` and `await` are reserved words.
  Rename identifiers that use them.
- Language: destructors, custom clones and `str` and slice views are trait impls:
  `impl Drop`, `impl Clone`, `impl AsStr` and `impl AsSlice`. The old `fn drop` forms are
  errors that show the impl to write.
- Language: changing what a `Box` holds needs a mutable box. Declare the variable `mut`, or
  take a `&mut Box<T>`.
- Core: the closure methods of `Vec` that went over the whole list (`map`, `filter`,
  `fold`, `count` and others) are gone. Write `v.iter().map(f).collect()`. `retain` and
  `sort_by` stay.
- Core: reading and writing go through the `Read`, `Write` and `BufRead` traits, and
  failures are one `io::Error`. `read_line` is a `BufRead` method, so wrap a `File` in
  `BufReader::new(file)`.
- Core: time limits are a `Duration`. `time::sleep(duration)` replaces `sleep_millis`, and
  `Instant::elapsed()` replaces `elapsed_millis`, `elapsed_seconds` and `elapsed_nanos`.
- Core: `File` and the whole-file functions moved from `core::io` to `core::fs`.
  `io::read_file` is `fs::read_to_string`, `io::write_file` is `fs::write_str`, and
  `io::read_bytes` and `write_bytes` are `fs::read` and `fs::write`. See
  [files and directories](docs/language/core-library.md#files-and-directories).
- Core: `io::write_file_atomic` is `fs::write_atomic`, `io::list_dir` is `fs::list_dir`,
  `io::current_dir` is `env::current_dir`, and `File::sync` is `sync_all`.
- Core: `path::join`, `path::parent` and `path::file_name` are replaced by methods of
  `Path` and `PathBuf`. See [paths](docs/language/core-library.md#paths).
- Core: `core::exit_process` is replaced by `process::exit`.
- Core: `io::stdout()` is an `io::Stdout` that shares the buffer of `println`, instead of a
  `BufWriter<File>`.
- Core: strings enforce UTF-8, and line reads return `Result<Option<String>, io::Error>`.
  Use `Vec<u8>` for arbitrary bytes. See
  [text, bytes, and I/O](docs/language/core-library.md#text-bytes-and-io).
- Core: `{:?}` shows strings and characters quoted and escaped, as in `Some("a b")`.
  Update expected output.
- `libui`: `queue_main` takes a `send` closure. Carry controls to another thread with
  `libui::MainThread<T>`.

### Added

- Language: types can implement traits, from any package, with bounds and `where` clauses,
  default methods, supertraits, type parameters and associated types. See
  [traits](docs/language/generics-and-traits.md#traits).
- Language: types implement `Eq`, `Ord`, `Hash` and `Fmt` to change `==`, ordering,
  hashing and `{}`, and the operator traits `Add`, `Sub`, `Mul`, `Div`, `Rem`, `Neg`,
  `Index` and `IndexMut`. See [operators](docs/language/generics-and-traits.md#operators).
- Language: `for` loops over any `Iterator`, which has `map`, `filter`, `zip`,
  `take`, `sum`, `collect` and more. See
  [iterators](docs/language/generics-and-traits.md#iterators).
- Language: ranges are values, so `(0..n).map(..)` works.
- Language: trait objects (`&dyn Shape`) and `Box<T>`, including `Box<dyn Trait>`, are new. See
  [trait objects](docs/language/generics-and-traits.md#trait-objects).
- Language: the traits `Deref` and `DerefMut` let a type stand for another value.
  See [Deref](docs/language/generics-and-traits.md#deref-a-value-that-stands-for-another).
- Language: the compiler checks `Send` and `Sync` for values that cross threads, and the
  closure types `send |A| -> R` and `sync |A| -> R` can cross them. See [threads](docs/language/threads.md).
- Language: `static` declares a value made on first use. With `#[thread_local]`, each
  thread has its own value. See
  [statics](docs/language/basics.md#statics).
- Language: `let pattern = value else { .. };` binds the pattern or runs a block that must
  not finish.
- Language: `&&T` and `&&x` are references to references.
- Language: an `extern "C"` function can end its parameters with `...`.
- Language: `#[track_caller]` makes a function's panics report the caller's line, and
  `unreachable()` and `todo()` panic with a message.
- Language: `main` may return a `process::ExitCode` or a `Result<ExitCode, E>`.
- Core: `thread::spawn` runs a closure on a system thread, with `Arc`, `Mutex`, `RwLock`,
  `Condvar`, `Once`, `Cell` and atomics for sharing values. See [threads](docs/language/threads.md).
- Core: `sync::channel` and `bounded` make channels between threads. See
  [channels](docs/language/threads.md#channels).
- Core: `thread::Pool` runs queued jobs, and `par_map`, `par_for_each` and
  `par_chunks_mut` spread a loop over every processor. See [pools and parallel loops](docs/language/threads.md#pools-and-parallel-loops).
- Core: `core::net` provides TCP, UDP and Unix sockets, IP address types and
  `net::resolve`.
  See [networking](docs/language/core-library.md#networking).
- Core: `core::io::Poller` waits on many connections at once on one thread. See
  [many connections on one thread](docs/language/core-library.md#many-connections-on-one-thread).
- Core: `core::url` reads and resolves URLs, `core::encoding` handles base64, hex and
  percent-encoding, and `core::http` is an HTTP/1.1 client and server. See
  [URLs and HTTP](docs/language/core-library.md#urls-and-http).
- Core: `core::http::ws` provides WebSocket clients and servers, and `core::digest`
  computes SHA-1, SHA-256 and HMAC-SHA-256. See [WebSocket](docs/language/core-library.md#websocket).
- Core: `core::fs` handles open options, metadata, permissions, links, directory walking
  and temporary files.
- Core: `Path` and `PathBuf` hold paths, and the `AsPath` trait lets a function take any
  kind of path.
- Core: `core::process` runs programs and pipelines. See
  [running programs](docs/language/core-library.md#running-programs).
- Core: `core::signal` receives signals such as Ctrl-C without running code inside a
  signal handler. See [signals](docs/language/core-library.md#signals).
- Core: `core::cli` parses command-line arguments into a `#[reflect]` struct, with help
  from doc comments. See
  [command-line arguments](docs/language/core-library.md#command-line-arguments).
- Core: `core::term` handles terminal size, colors, raw mode, keys, prompts and
  pseudo-terminals. See [terminals](docs/language/core-library.md#terminals).
- Core: `core::time` adds calendar dates and times, with time zones, strftime formatting
  and RFC 3339. See [dates and times](docs/language/core-library.md#dates-and-times).
- Core: `core::glob` matches file patterns, and `core::shell` splits and quotes shell
  words. See
  [patterns and shell words](docs/language/core-library.md#patterns-and-shell-words).
- Core: `core::env` gains functions to set and remove variables, the home and config
  directories, `current_exe`, `hostname` and `username`. See
  [the environment](docs/language/core-library.md#the-environment).
- Core: `core::os` provides `errno`, error codes and `Fd`, and `rand::fill_entropy` reads
  random bytes from the system.
- Core: the prelude adds the collections `Set`, `Deque` and `Heap`, and `Map` gains
  methods such as `retain` and `iter_mut`.
- Core: number types gain methods such as `sqrt`, `sin`, `clamp` and `lerp` and constants
  such as `f32::PI`. `Rng` and `Vec` gain methods such as `shuffle` and `dedup`.
- Core: `#[reflect]` types can carry their own attributes, read with `TypeInfo::attr`.
- Core: `str::split_once`, `str::parse_uint`, `str::eq_ignore_ascii_case`, `Map::clear` and
  `String::into_bytes` are new.
- Core: `assert_eq` and `assert_ne` take a message, show both values with `{:?}` and mark
  where long values differ.
- CLI: `ebe test` runs tests in parallel, with a timeout, filters, `--list` and JSON output.
  `#[test(panics = "..")]` and `#[test(ignore)]` mark tests. See
  [tests](docs/language/tests-and-docs.md#tests).
- CLI: files ending in `_test.ebe` hold test-only code, which `ebe build` leaves out along
  with `#[test]` functions.
- CLI: a test can take `t: &mut testing::Test` for subtests, logs, skips, cleanups,
  temporary directories and golden files.
- CLI: `ebe test --core` runs the tests of the core library.
- CLI: `ebe doc` writes HTML documentation with search, and `ebe doc --serve` serves it.
  See [documentation](docs/language/tests-and-docs.md#documentation).
- CLI: `[native]` takes `pkg_config_path` and `pkg_config_hint`.
- Editors: a VS Code extension adds syntax colors, commands, tasks and a **Run test** lens.
  See [editor setup](docs/editor-setup.md#vs-code-extension).
- Platforms: Ebe runs on Windows x86-64 with `clang` and the Microsoft linker.
  `#[cfg(family = "windows")]` selects code for it, and `raylib`, `tls` and `libui` build
  there.
- Platforms: programs build for the browser with `--target wasm32-emscripten`. Threads,
  processes, sockets, signals and terminals are not available there.
- Tools: `examples/` gains `shapes` (traits), `threads`, `server`, `chat`, `seek`, `tasks`
  and `pick`.
- `gamekit`: the new package provides the pieces of a small game on raylib: easing, tweens, sprite animation,
  cameras, an immediate-mode UI, lighting with fog and shadows, camera shake, meters and
  damage numbers.
- `imgui`: the new package builds Dear ImGui 1.93.1, with backends for raylib and GLFW.
  `imgui::inspect` edits any `#[reflect]` value. See [Dear ImGui](vendor/imgui/README.md).
- `raylib`: declares all of raylib and rlgl, with safe functions and math on its vector
  types. Its structs are `#[reflect]`, so an inspector can show them.
- `sdl3`: the new package builds SDL3 (version 3.4.20) from source, with `sdl3_image`,
  `sdl3_ttf`, `sdl3_mixer` and `imgui_sdl3`.
- `tls`: the new package makes encrypted connections over OpenSSL and adds `https:` and
  `wss:` to the HTTP and WebSocket clients. See
  [encrypted connections](docs/language/core-library.md#encrypted-connections-tls-and-https).

### Changed

- Language: a derived `.clone()` checks the fields of a type instead of its type arguments,
  so a struct that holds an `Arc<Queue<T>>` can be cloned for any `T`.
- Language: `return;` in a closure without a declared return type returns nothing.
- CLI: each build of `ebe` runs its own daemon for a project, so an editor and a terminal
  that use different builds no longer stop each other. `ebe daemon status` lists them.
- Core: `print` and `println` write a line at a time to a terminal and in 8 KiB pieces
  to files and pipes, flushing before standard error, panics and reads from standard
  input.

### Fixed

- CLI: a command reaches a daemon that was started with another `TMPDIR` or
  `XDG_RUNTIME_DIR`, for example by a coding agent. It failed after two minutes with "could
  not reach the Ebe daemon".
- CLI: a command replaces a daemon whose socket file is gone. A command that cannot reach a
  daemon reports its process id and the sockets that it tried. See [how clients
- Language: an import cycle is one error at each `use` on it, showing the whole cycle.
- Language: `add(1, 2)` with a `T::Output` return type is an `i32` at once.
- CLI: code nested more than 512 levels deep is an error instead of a crash.
- CLI: a panic in the compiler is an internal compiler error that names the file and the
  step, and the daemon keeps serving.
- CLI: a damaged cache no longer stops the daemon from starting.
- CLI: `ebe fmt` no longer turns `& &x` into code that does not parse.
- Editors: `ebe lsp` reconnects to a new daemon instead of ending.
- Core: `println` no longer loses output when the system takes only part of a write, and
  panic messages are no longer cut at 1024 bytes.
- Core: JSON numbers no longer depend on the locale, and encoding checks overflow and
  nesting.
- Editors: code blocks in doc comments keep their indentation on hover.
- Platforms: browser builds keep the native archives of their packages apart from desktop
  builds.

### Faster

- Core: printing a million lines into a pipe went from 0.65 s to 0.15 s.
- Core: maps reuse deleted slots before growing.
