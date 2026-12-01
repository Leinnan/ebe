# Changelog

## Unreleased

- `vendor/box3d` builds Erin Catto's Box3D 3D physics engine (0.1.0 and later, alpha) from
  source. `box3d::sys` is its whole C API, generated from the headers (inline functions
  included, through a small generated C file); the safe API has worlds, bodies, shapes
  (spheres, capsules, boxes, hulls, meshes, height fields, compounds), all thirteen kinds of
  joint, ray and shape casts, overlap tests, the character mover, contact, sensor and move
  events, custom filter and pre-solve closures, debug drawing through a `DebugDraw` trait,
  and recordings that replay. `WorldDef::workers` steps a world on a pool of threads, with
  the same results as on one. `vendor/box3d_raylib` draws a world with raylib, and
  `examples/physics` is a playground on both. The binding generator of the SDL packages is
  now `crates/ebe-engine/tests/c_bindings` and serves Box3D too.

- C can call Ebe functions that take and return `#[copy]` structs by value, through function
  pointers, as C libraries' callbacks do (ray-cast results, debug-draw tables). A function
  pointer whose type passes a struct is called with C's convention from both sides: taking
  the address of an Ebe function of that type gives a C entry for it, and calling through the
  pointer in Ebe passes the arguments as C does, so the address of an extern function that
  passes structs can now be taken too. Closures and `dyn` methods are unchanged.

- `ebe watch` builds and runs the program, then builds it again whenever a file it is made
  from changes and restarts it with the new build, as `dotnet watch` does. A failed build
  leaves the running program alone, a change that leaves the executable as it was does not
  restart it, and a program that ends is started again by the next change. Ctrl-C stops
  both; `--clear` clears the terminal before each build. VS Code has **Ebe: Watch** and an
  `ebe` task with `"command": "watch"`, a background task whose problems are those of the
  latest build.

- `#[export]` and `#[export("name")]` give a function the name C finds it by, and a
  `[lib] kind = "dynamic"` table in `ebe.toml` builds the root package's exported functions
  into a shared library (`lib<name>.dylib`, `lib<name>.so`, `<name>.dll`) for C and other
  languages to load. Exports must take and return what C can pass.

- `ebe watch --hot` patches the running program instead of restarting it: an edit inside
  functions is compiled into a library linked against the program, which loads it and
  points the changed functions' slots at the new code, keeping its windows, state and
  sockets. Changes a patch cannot carry (fields of a type, a signature, generic code,
  `main`, native code) restart the program and say why. macOS and Linux, Cranelift
  development builds; `ebe build --hot` makes such a build, and `hot::poll()` lets a program
  take patches between frames.

- `core::dylib::Library` loads shared libraries while the program runs and finds names in
  them (`open`, `this_program`, `symbol`).

- `core::hot` keeps values across the restarts of `ebe watch`: `hot::keep("game", &mut game)`
  in the program's loop restores the value the last build saved, and saves it when the
  watch asks the program to stop. The type is `#[reflect]` and may change between builds;
  fields are matched by name. `json::read_into(text, reflect::of_mut(&mut value))` reads
  JSON into a value that is already there, leaving the fields the text does not mention.

- `ebe doc` documents traits (with their required and provided methods and the types that
  implement them), the traits each type implements, and the methods `core` gives built-in
  types (`str`, `i32`, `[T]`, ...), each on a page of its own. Declarations keep their
  bounds and `where` clauses and link to the traits and built-in types they name; every
  item says the file and line it is declared at and the `#[cfg(..)]` it is kept under.
  The `//!` comment of the file named after a package (`shapes/shapes.ebe`) is what the
  package is about; the other files' comments introduce those files. The comments of
  generated bindings are not searched for links.

- `ebe doc --format markdown` writes the documentation as linked Markdown files, and
  `--format json` as a description a website lays out its own pages from (ids in place of
  addresses; see `crates/ebe-doc/src/json.rs`). `--out` says where, several `--format`s
  write side by side, `--libraries` documents core and the dependencies without the
  project, `--core --deps` everything, and `--deny-warnings` fails on a link that names
  nothing. `ebe doc show core::Vec::push` prints the documentation of one thing as
  Markdown, for people and coding agents in a terminal.

- `ebe new` and `ebe init` write an `AGENTS.md` that tells coding agents that Ebe is not
  Rust, which commands to run, and how to read the documentation offline. The repository
  has an Agent Skill for Ebe in `skills/ebe/SKILL.md`, whose examples are tested.

- `[package] description = ".."` in `ebe.toml` says what a package is for; the
  documentation shows it. Every vendored package has one.

- Every package of `core` and of `vendor/` has an overview, and every public item a doc
  comment.

- The website publishes the API reference of the core library and of every vendored
  package in its own design, with a package catalog and one search over names and text,
  and is readable by programs: every page has a Markdown twin, `llms.txt` and
  `llms-full.txt` list them, and pages carry structured data. The language reference is
  split into chapters, and Ebe code in the guides is coloured as Ebe.

- Windows show the program's icon: `raylib::use_app_icon()` / `set_window_icon_png` (the
  Dock icon on macOS, where GLFW has no window icons) and SDL's `Window::use_app_icon()` /
  `set_icon_png` and `sdl3::use_app_metadata()`, all from `[metadata]`.
  `examples/flappy` has `[metadata]` and an icon.

- A browser build titles each program's page with the name in `[metadata]` and gives it
  the icon as a favicon, in place of Emscripten's "Emscripten-Generated Code".

- `ebe bundle` lays the programs out as their system installs them, from `[metadata]`: a
  signed `.app` with an `.icns` icon on macOS, a tree with desktop entries and hicolor icons
  on Linux, a directory on Windows, a page directory for the browser, each with the
  program's `resources`. `core::app::resource_dir()` finds those resources in every one of
  them, and in the project under `ebe run`.

- On Windows each program's `.exe` carries the icon and version information of its
  `[metadata]`, as resources Ebe writes itself (checked byte for byte against `llvm-rc`),
  and `windows_subsystem = "gui"` starts it without a console. raylib, SDL, GLFW and
  libui windows show the icon on their own.

- `[metadata]` in `ebe.toml` describes the programs: name, id, version, description,
  copyright, icon (one square PNG, scaled to every size a system wants), Linux categories,
  resources and the Windows subsystem. It is layered like `[native]`, by system
  (`[metadata.windows]`, ...) and by program (`[bin.<name>.metadata]`), and checked in every
  layer. `core::app` tells a program what its own metadata says, its icon included.

- A project can build several programs: `[bin.<name>] package = "tools/editor"` in
  `ebe.toml` makes the `fn main` of that package a program of its own. `ebe build` builds
  them all, and `--bin <name>` on `build` and `run` picks one; the VS Code **Run** command
  asks which. A program's package cannot be imported.

- `include_str("path")` and `include_bytes("path")` put the contents of a file in the
  program when it is built, as a `str` or a `[u8]`, with the path relative to the file the
  call is in. Editing the included file rebuilds what includes it; the contents never go
  into the build cache, the code generator reads them by their hash.

- Native libraries build faster from scratch: the C of every package that needs it is
  compiled in one pool, not one package after another, and raylib is compiled at `-O1`, as
  its own Makefile does for the desktop. A cold build of a game on raylib and Dear ImGui went
  from 6.2 s to 3.1 s, and one on SDL 3 from 12.0 s to 10.3 s. Where `ebe` was started no
  longer makes native archives stale, and the daemons of two builds of `ebe` no longer
  compile the same archive at once, the second clobbering the first: one compiles it, the
  other waits and reuses it.

- Doc comments link by name: `[Circle]`, `[shapes::Circle]` and `[Circle::area]` become
  links to their pages, and `ebe doc` warns about a bracketed path that names nothing
  documented. `ebe doc --deps` documents the dependencies along with the project and
  `ebe doc --core` the core library, which the website now publishes under `/api/core/`.

- Doc tests: `ebe test --doc` builds and runs the Ebe code blocks of the project's doc
  comments as tests, each in the package it documents, with `ignore`, `no_run` and
  `should_panic` after the fence and `# ` lines that are built but not shown on the page
  (`ebe doc` leaves them out). Errors in an example are reported at its line in the
  comment.

- The language server puts **Run test** and **Debug** lenses above each `#[test]`
  function, naming tests as `ebe test` does, in place of the VS Code extension's own
  search for them. **Debug** builds the test and starts it under CodeLLDB.
  `ebe test --no-run` builds the tests and prints how to run each one alone.

- Editor navigation: workspace symbols, go to implementation (a trait's impls, the methods
  of a trait method's impls, the impls for a type), highlighting the uses of the symbol at
  the cursor, folding ranges and expanding the selection through the syntax tree.

- Inlay hints in the editor: the types of variables whose type is not written, and the
  names of parameters at calls where the argument does not already say what it is for.

- Quick fixes in the editor: import a name or a trait that would make the code compile,
  add a missing `mut` or remove one that is not needed, name an unused variable `_x`,
  remove an unused import, add the missing arms of a `match` with `todo()`, and fetch git
  dependencies that are not fetched yet through the new `ebe.fetch` command.

- Diagnostics have codes for tools (`unknown-name`, `not-mut`, `unneeded-mut`,
  `unused-variable`, `unused-import`, `non-exhaustive`, `unreachable`, `mismatched-types`,
  `no-method`, `private`) and the data a fix needs: the variable, the missing arms of a
  `match` (all of them), the expected and found types. The language server sends the
  codes, the notes as related information, and marks what is unused or unreachable as
  unnecessary. `ebe check --format json` and `ebe build --format json` (or
  `--message-format json`) print the diagnostics as JSON lines.

- New commands: `ebe new --lib` makes a library with a function and a test of it; `ebe init
  [--lib]` makes the current directory a project; `ebe add <dir or git address>` declares a
  dependency in `ebe.toml` (keeping the rest of the file as it is), named after its
  package, and fetches it; `ebe update [names]` moves git dependencies on to what their
  branch or tag names now; `ebe tree` shows the dependencies; `ebe completions <shell>`
  prints a completion script. `ebe fmt -` formats standard input, and `ebe fmt` formats
  files that belong to no project without a daemon.

- Git dependencies: `name = { git = "..", tag = "v1" }` (or `branch`, `rev`, or the
  default branch), with `dir` for a package inside the repository. The command line fetches
  them through `git` into `$EBE_HOME/git` (`~/.ebe/git`) before `build`, `run`, `check`,
  `test` and `doc`, or with the new `ebe fetch`, and pins each to a commit in `ebe.lock`.
  `--offline` and `--locked` keep it from fetching or from changing the lock file. The
  daemon never fetches: an unfetched dependency is an error in `ebe.toml` until it is.

- Releases: a tag `vX.Y.Z` builds `ebe` for macOS (arm64, x86-64), Linux (x86-64, arm64)
  and Windows (x86-64), checks that each builds and runs a program, and publishes the
  archives with `SHA256SUMS`, build provenance and the VS Code extension; the notes come
  from the version's section of this file. `install.sh` and `install.ps1` install a
  release into `~/.ebe/bin` after checking its checksum. `ebe --version` names the commit
  it was built from. `cargo build --profile dist` builds what is released.

- Floats print with the fewest digits that read back as the same number, where `{}` gave
  at most six decimals: `0.1 + 0.2` prints `0.30000000000000004` and `1e-7` no longer
  prints `0.0`. An `f32` prints with the fewest digits that read back as the `f32`
  (`0.1f32` is `0.1`). Numbers from 1e-5 up to 1e16 are written out and the others in
  scientific notation (`1e16`, `1.5e-7`, where `1.0e16` was printed before). `-0.0` keeps
  its sign. `{:.N}` gives any number of decimals, rounded half to even from the exact value
  (`{:.0}` of `2.5` is `2`), where it stopped at fifteen; `{:e}`, `{:.Ne}` and `{:E}` give
  scientific notation. The digits are worked out in Ebe, exactly, so they are the same on
  every system.

- `thread::Builder` starts a thread with a name and a stack size of its own, and its
  `spawn` returns a `Result` with the system's `io::Error` where `thread::spawn` panics;
  `thread::current_name()` gives the name inside the thread. `bounded(0)` makes a
  rendezvous channel, whose `send` waits until the receiver has taken the value, instead
  of panicking. `rand::fill_entropy` and `entropy_u64` return a `Result`;
  `Rng::from_entropy` still panics when the system has no random bytes.

- `Map::keys` and `values` give iterators over references instead of a `Vec` of copies,
  and `Map::entries` and `core::Entry` are gone: `for (key, value) in map.iter()` walks the
  entries. `Map` gains `with_capacity`, `reserve`, `into_iter`, `into_keys` and
  `into_values`; `Set` gains `with_capacity`, `reserve` and `into_iter`. New prelude types
  `SortedMap` and `SortedSet` keep their keys in order in sorted vectors, with `range`,
  `first`, `last`, `pop_first` and `pop_last`.

- `parse_int`, `parse_uint`, `parse_uint_radix` and `parse_float` return a `Result`
  instead of an `Option`: a `core::ParseIntError` says why the text is not a number
  (`kind()` is `Empty`, `InvalidDigit`, `PosOverflow` or `NegOverflow`), a
  `core::ParseFloatError` whether it was empty, and `{}` says it in words. `.ok()` gives
  the `Option` back. A radix outside 2 to 36 panics. The integer types gain
  `to_le_bytes`, `to_be_bytes`, `to_ne_bytes` and the `from_*_bytes` that undo them,
  except `isize` and `usize`.

- `str::split`, `lines`, `split_whitespace` and `chars` give iterators instead of a `Vec`:
  `for` loops over them as before, and `.collect::<Vec<_>>()` keeps the pieces where they
  were indexed or counted (`count()` replaces `.len()`). New iterators `splitn`, `rsplit`
  and `char_indices`; `chars().rev()` walks from the end. The searching methods (`find`,
  `contains`, `starts_with`, `ends_with`, `split`, `split_once`, `replace`, ..) take a
  `str` or a `char`, through the new trait `core::Pattern`. `str` gains `rfind`,
  `rsplit_once`, `strip_prefix`, `strip_suffix`, `trim_matches`, `trim_start_matches` and
  `trim_end_matches`; `String` gains `insert`, `insert_str`, `pop`, `remove`, `retain`,
  `reserve` and `capacity`, and `Vec` gains `set_len` (unchecked). A `Vec` method asked
  of an iterator says how to keep the items.

- `Vec::extend` takes an iterator (`v.extend(0..n)`); a vector or a view is added with
  `extend_from_slice` (`w.extend_from_slice(v.as_slice())`), as `extend(&v)` did before.
  `Vec` gains `drain(range)`, which takes the elements of `a..b` or `a..=b` out at once
  and hands them over, `split_off`, `resize` and `resize_with`; `fill` comes from
  `[mut T]`. An open part of a bounded type is settled by the only impl that fits for
  traits without type arguments too, so the numbers in `v.drain(1..3)` are `usize`.

- Views gain the methods they lacked: `[T]` has `get`, `first`, `last`, `contains`,
  `index_of`, `starts_with`, `ends_with`, `split_at`, `split_first`, `split_last`, `to_vec`,
  `is_sorted`, `binary_search` (and `_by`, `_by_key`, giving `Ok(index)` or the
  `Err(index)` to insert at), `chunks` and `windows`; `[mut T]` has `iter_mut`, `get_mut`,
  `first_mut`, `last_mut`, `swap`, `reverse`, `fill` and the sorts. An array has them, and
  so does a `Vec`, whose own copies of them are gone. A type borrows the `[mut T]` methods
  through the new prelude trait `AsMutSlice`, which `Vec::as_mut_slice` now comes from.

- `collect` builds any collection that implements the new prelude trait `FromIterator`:
  `Vec`, `Set`, `Map` (from pairs), `Deque`, `Heap`, and `String` from `char`s or `str`s.
  Where it made a `Vec` and nothing says which collection is wanted, write the type:
  `let v: Vec<i32> = it.collect();` or `it.collect::<Vec<_>>()`. The `from_iter`
  functions of `Map`, `Set`, `Deque` and `Heap` are their impls of `FromIterator` now.
  A `_` inside a type argument is worked out from the only impl that fits.

- `Iterator` gains `filter_map`, `flatten`, `skip_while`, `map_while`, `scan`, `inspect`,
  `cycle`, `partition` and `product`, with `core::unzip` for pairs. `Option` gains `or`,
  `or_else`, `xor`, `filter`, `zip`, `map_or`, `map_or_else`, `ok_or_else`, `as_mut`,
  `get_or_insert_with`, `unwrap_or_default` and `is_none_or`; `Result` gains `and`, `or`,
  `or_else`, `map_or`, `map_or_else`, `as_ref`, `unwrap_err`, `expect_err`,
  `unwrap_or_default`, `is_ok_and` and `is_err_and`.

- New prelude traits `Default` (numbers, `bool`, `char`, `str`, `Option`, `String` and the
  collections; `core::default_of::<T>()`) and `One` (numbers; `core::one_of::<T>()`),
  which `product` starts from. `Default` is separate from `Zero` and is not derived.

- Comparing two values gives an `Ordering` (`Less`, `Equal`, `Greater`), not a number:
  `Ord::cmp` returns one, and so do the derived comparisons of every type. `sort_by`,
  `min_by` and `max_by` take a closure that returns one, as `cmp` does
  (`items.sort_by(|a, b| a.price.cmp(&b.price))`), where they took one that said whether
  its first argument came first. `Ordering` has `reverse`, `then`, `then_with` and `is_lt`
  and the like, and is in the prelude. An `impl Ord` returns an `Ordering` now.

- `core` gives views their methods as it gives `str` its own, with `impl<T> [T] { .. }` and
  `impl<T> [mut T] { .. }`: a `[mut T]` has those of a `[T]` too, and an array or a type that
  views itself as a `[T]` (`Vec`) borrows them. `[T].iter()` is such a method now; the
  prelude trait `ViewIter` that gave it is gone.

- A pattern can be a float literal (`0.5 =>`, `-1.0 =>`), which matches the number it equals
  (`-0.0` matches `0.0`, and `NaN` matches none). `_` stands for a type to be worked out in
  a body: `let v: Vec<_> = ..`, `Option::<_>::None`; a signature that leaves one open is an
  error.

- An enum whose variants hold nothing is made from its number with `E::from_number(n)`,
  which gives `None` for a number no variant has, from any integer type. An enum with a
  `from_number` of its own keeps it. `time::Month` now numbers its variants 1 to 12, so
  `month as u32` is its number, and its hand-written `from_number` is gone.

- Constants can be structs, enums, tuples and arrays made of numbers, `bool`, `char` and
  `str`: `const ORIGIN: Point = Point { x: 0, y: 0 };`, `const POWERS: [u32; 4] = [1, 10,
  100, 1000];`, `const NONE: Option<i32> = None;`. They are written into the program as
  read-only data: indexing reads in place, and each use of the value is a copy. One that
  would hold a `String`, a `Vec` or a pointer is an error that suggests a `static`.

- Temporaries made in a `let` go at the end of the `let` when the variable's type cannot
  point into them (numbers, `String`, `Vec`, structs of such): `let n = *counter.lock();`
  lets go of the lock at once, where it used to hold it to the end of the block. A
  variable of a type that may (a reference, `str`, a slice, a closure, a type parameter)
  keeps them to the end of the block as before. Each round of a loop now lets go of what it
  made: the values `while let` looked at were only dropped once, after the loop.

- Loops can have labels (`'rows: for r in 0..n { .. }`), which `break 'rows` and
  `continue 'rows` name to leave or go on with a loop around the innermost one, and a `loop`
  gives the value it is left with: `let found = loop { .. break n; };`. `break value` out of
  a `while` or `for`, a label no loop around has, and a `break` without a value out of a
  loop that others leave with one are errors.

- The LLVM backend writes the same debug information as Cranelift, through LLVM's
  `DIBuilder`: a subprogram for each function, a location for each statement, and the named
  locals with their types, in dev and release builds.

- Debuggers show the values of variables: each named local and parameter of a function is
  described with its place in the frame and its type, numbers, pointers, structs and
  tuples with their fields, arrays, `str` and slices as an address and a length, enums with
  their tag and each variant laid over the others, fieldless enums by their variants' names.

- `EBE_BACKTRACE=1` makes a panic list the functions it happened in, innermost first,
  after the message, on macOS and Linux. Code keeps its frame pointers, Cranelift writes
  `.eh_frame` on Linux, and programs on Linux export their functions' names (`-rdynamic`)
  for the system to find. Windows and the browser say they have none.

- Programs carry debug information: Cranelift builds write DWARF line tables and a
  subprogram for each function, so lldb and gdb stop at a line (`breakpoint set --file
  main.ebe --line 4`, `break main.ebe:4`), step, and show backtraces with places in the
  source. On Linux the information is linked into the program; on macOS it stays in the
  object files, which now live in `.ebe/builds/<build>/obj/`, and the debugger finds them
  through the program. It costs about 3% of code generation; `EBE_DEBUG_INFO=0` leaves it
  out. Not yet: local variables, the LLVM backend, Windows.

- `Map` and `Set` hash their keys with a seed chosen at random when a program starts, so a
  server that puts what clients send it in a map cannot be sent keys that all collide, and
  keys that differ only in their high bits (`i << 40`) or share a long beginning no longer
  pile up in a few slots: the mixer behind `hash_of` folds a 128-bit product, and text is
  hashed eight bytes at a time. The order of iteration now differs between runs;
  `EBE_HASH_SEED=<number>` fixes it. A `Map` is 8 bytes bigger.

- The integer types can say when arithmetic overflows: `checked_add`, `checked_sub`,
  `checked_mul`, `checked_div`, `checked_rem`, `checked_neg` and `checked_pow` give `None`,
  `overflowing_add`, `overflowing_sub` and `overflowing_mul` give the wrapped result and
  whether it wrapped, `saturating_add`, `saturating_sub` and `saturating_mul` stop at `MIN`
  or `MAX`, and `wrapping_add` and the like say that wrapping is meant. They work on bits
  too (`leading_zeros`, `trailing_zeros`, `count_ones`, `count_zeros`, `leading_ones`,
  `trailing_ones`, `rotate_left`, `rotate_right`, `swap_bytes`, `to_be`, `to_le`, `from_be`,
  `from_le`), and the unsigned ones have `is_power_of_two`, `next_power_of_two` and
  `widening_mul`. Each is one or a few instructions, through new built-ins
  (`int_add_overflows`, `int_count_ones`, ...) on both backends. `+`, `-` and `*` still wrap.

- `ebe lsp` outlives its daemon. When the daemon goes away while the editor still talks to
  it, the bridge connects to a new one, repeats what the editor said at the start, opens the
  documents the editor has open with their unsaved text, and answers what the old daemon
  left unanswered with "content modified", which editors ask again. It used to end, and the
  editor's language features with it.

- Each build of `ebe` has a daemon of its own for a project, with its own cache, copy of
  `core/` and object files in `.ebe/builds/<build>/`. An editor and a terminal that use
  different builds used to stop each other's daemon at every command, which ended the
  editor's language server; now they work side by side. `ebe daemon status` lists the daemon
  of every build, `ebe daemon stop --all` stops them all, and `ebe clean` stops them all
  before removing `.ebe`. A daemon that starts removes the files of builds that no daemon
  serves once they are a week old, keeping the three most recent, and what projects held
  before (`.ebe/cache.redb`, `.ebe/core`, `.ebe/daemon.log`).

- An import cycle is one error at each `use` on it, showing the whole cycle (`import cycle:
  `a` → `b` → `a``), and nothing else: the names reached through the import that closes it
  no longer give an error each. A cycle that only a test file's import makes is reported at
  that import alone, says that a test of a package cannot use a package that uses it, and no
  longer stops the program from building.

- An associated type of the type of a literal is known as soon as the call that makes it is:
  with `fn add<T: Add<T>>(a: T, b: T) -> T::Output`, `add(1, 2)` is an `i32` that can be
  added to or multiplied, where it used to stay `i32::Output` until the end of the function.

- Code nested more than 512 levels deep (parentheses, blocks, types, patterns, or a chain
  like `a + b + c` thousands of links long) is one error that says so, instead of a stack
  overflow that took the daemon down. The daemon's request threads have 16 MiB of stack.

- A panic in the compiler is an internal compiler error that says what the compiler was
  doing and where: `internal compiler error while checking src/main.ebe: ... (at
  crates/ebe-sema/src/check.rs:120:9)`. It used to be caught only while generating code,
  and with no detail. The other files of the project are still checked, the daemon serves
  the next command, the language server writes the error to the editor's log instead of
  dropping it, and nothing the panic touched is kept in the cache.

- A cache that cannot be read, cut short or damaged, no longer stops the daemon from
  starting: it is kept as `.ebe/cache.redb.corrupt` and a new one is built. `.ebe/daemon.log`
  is moved to `daemon.log.1` when a daemon starts and it is over 1 MiB, and emptied when it
  grows past 8 MiB while the daemon runs.

- `&&x` in an expression is a reference to a reference, as `&&T` already was in a type.
  `ebe fmt` used to turn `& &x` into `&&x`, which did not parse, and `& &T` into `&&T` and
  then `&& T`; both now come out as `&&x` and `&&T` and stay that way. A new test formats
  every shipped file again after adding spaces between its tokens.

- `vendor/sdl3` builds SDL 3.4.20 from source for macOS, Linux (X11 and Wayland), Windows
  and the browser. All of SDL's C API is generated into `sdl3::sys`, its constants into
  `sdl3` without `SDL_` (`sdl3::WINDOW_RESIZABLE`, `sdl3::KEY_ESCAPE`), and safe functions
  cover windows, the 2D renderer and textures, surfaces, `Event`s, the keyboard, the mouse,
  gamepads, audio streams, the clipboard and displays. `vendor/sdl3_image`,
  `vendor/sdl3_ttf` (with FreeType) and `vendor/sdl3_mixer` load and save images, draw text
  and mix sounds beside it, and `vendor/imgui_sdl3` runs Dear ImGui in an SDL window.
  `examples/sketch` is a drawing program on all of them, on the desktop and in the browser.
- A browser build keeps the native archives of its packages apart from the desktop's, and
  a long list of objects reaches the archiver through a response file.
- gamekit's `Lighting` can make a world look alive, all of it off until asked for. A
  `Mist` lies low and pools in hollows (thicker below its base, in its own deep colour, as
  a pit's glow), drifts in banks of noise, and parts where `mist_clears` say. `fog_scatter`
  lets lit surfaces brighten the fog in front of them, so torches glow through the haze,
  shadows and all. `texel_snap` works light, shadows and fog out per texel of the pixel
  art. `Lighting::with_surface` takes GLSL that shades the surfaces before they are lit
  (colour, gloss for glints, light given off, how much mist covers them), with `time`, a
  noise texture (`set_noise`) and up to three textures of its own (`set_texture`).
  `noise_texture` bakes a small tiling noise texture, and `draw_without_depth_write` draws
  see-through things without hiding what comes after. With none of it set, the shader
  works out exactly what it did before.
- gamekit has what a game needs to animate its moves and show its hit points. A `Tween`
  can wait before it moves (`Tween::new(..).after(0.2)`, `is_waiting`, `finish`), and
  `Ease` gained `BackIn` and `ExpoOut`. `Clip` plays frames of an atlas over time, looping
  or once. `Shake` shakes a `Camera3D` by trauma, which hits add and time wears off.
  `Meter` is a bar whose loss lingers as a ghost that drains away, drawn by `Ui::meter`.
  `Popups` are floating texts over a point of the world or the screen that pop in, rise
  and fade, as damage numbers do; `project` is `world_to_screen` without the points
  behind the camera. `Ui` keeps the time (`time()`), draws shadowed text and shades the
  screen's edges (`vignette`). The rougepush port uses them for its moves, hits and hearts.
- `ebe test` runs tests side by side (`-j N`), stops a test after 60 seconds
  (`--timeout`), keeps the order of what a test wrote to its two streams, and says when a
  signal killed a test or it exited with an unusual code. It takes several filters,
  `--exact`, `--skip`, `--list`, `--show-output`, `--release`, `--backend` and `--format
  json` (JSON lines for tools). A panic message is no longer cut short at 1024 bytes.
- `#[test(panics = "text")]` passes only when the test panics with a message containing the
  text; `#[test(ignore)]` and `#[test(ignore = "reason")]` leave a test out unless
  `ebe test --ignored` or `--include-ignored` asks for it. Other arguments to `#[test]` are
  errors. The language's own tests start moving into Ebe, in `tests/lang`, which
  `cargo test` runs with every backend.
- `#[track_caller]` on a function or an inherent method makes its panics report the line
  that called it, and `caller_location()` gives that place as a `str`. `unwrap` and `expect`
  on `Option` and `Result`, and `Vec`'s `insert`, `remove`, `swap` and `swap_remove`, are
  marked, so their panics no longer point into `core`. New builtins `unreachable()` and
  `todo()` panic with a message that says why, optionally formatted.
- `{:?}` shows strings and characters quoted and escaped wherever they are in a value
  (`Some("a b")`, `["x", "y"]`); it used to print the same as `{}`. `debug_into` appends
  that form to a `String`. `assert_eq` and `assert_ne` take a message after the values, show
  both values as `{:?}` does, compare text that spans lines line by line, mark where long
  values start to differ, and compare a `String` with a `str` as text.
- Files whose name ends in `_test.ebe` hold code for tests only: they belong to their
  directory's package, but `ebe build` and `ebe run` leave them out, as they leave out
  `#[test]` functions, which are no longer compiled into programs; an error in a test file
  no longer stops a build. Only tests may use test code, and an impl in a test file must be
  about a type or trait of the tests. Directories named `testdata` are skipped. The test
  files of `core` and of dependencies are not compiled with a project.
- A test can take `t: &mut testing::Test`: `error` reports a failure and goes on, `fatal`
  ends the test, `log` adds a line of output, `skip` skips it, `run` runs a subtest that is
  reported on its own and chosen with `ebe test test/sub`, `cleanup` runs a closure when the
  test ends, `temp_dir` makes a scratch directory and `golden` compares text with a file in
  `testdata`, which `ebe test --update` writes.
- The VS Code **Run test** lens runs its test alone, by its whole name with the package
  (`ebe test --exact shapes::area`), and finds `#[test(..)]` and `unchecked fn` tests too.
- `ebe test --core` runs the tests of the core library, which live next to its code as
  `core/**/*_test.ebe` files; `cargo test` runs them with every backend, as it runs
  `tests/lang`.
- The compiler's tests of how the core library and the language behave are written in Ebe
  now: 177 tests next to the code in `core/**/*_test.ebe` and 143 in `tests/lang`, in place
  of about 160 Rust tests that built a program each and compared what it printed. Each runs
  with Cranelift and both LLVM profiles. Diagnostics, tooling and whole-program behaviour
  (exit codes, standard input, native code) are still tested from Rust. The engine's tests
  take about 40% less time.
- Programs build for the browser: `ebe build --target wasm32-emscripten` compiles to
  WebAssembly with the LLVM backend and links with Emscripten into a page, its script and
  its module in `.ebe/web/`; `ebe run --target wasm32-emscripten` serves them. In
  WebAssembly a pointer and a `usize` are four bytes and C structs pass by WebAssembly's
  rules. `#[cfg(arch = "wasm32")]` picks items for the browser, which is otherwise Linux to
  `#[cfg]`. Manifests gained `[native.desktop]` (macOS, Linux and Windows together) and
  `[native.emscripten]`; `vendor/raylib` builds for the browser on WebGL 2, and gamekit's
  shaders compile as GLSL ES 3.00 there. `examples/flappy` and the rougepush port run in a
  browser. Threads, processes, sockets, signals and terminals are not available in it.
- `&&T` in a type is a reference to a reference, as in `|p: &&Piece| p.alive`. The structs of
  `vendor/raylib`, gamekit's value types and `rand::Rng` are `#[reflect]`, so an inspector
  can show them. gamekit's `Ui` takes more sizes of a font (`add_font`) and draws each size
  of text with the nearest, which keeps pixel fonts sharp; raylib has `image_format`.
- `let pattern = value else { .. };`: the pattern's variables are bound for the rest of the
  block when it matches; otherwise the block runs, and it must not finish (`return`,
  `break`, `continue`, `panic`).
- `imgui::inspect(label, reflect::of_mut(&mut value))` shows any `#[reflect]` value as widgets
  that edit it: drags for numbers (sliders for a field with `#[range(min = .., max = ..)]`),
  check boxes, text fields for `String`, combo boxes for enums of names, and trees for structs,
  tuples, enums with fields, `Option`, `Vec`, arrays and `Map`. `#[hide]` leaves a field out
  and `#[readonly]` shows it without editing. `imgui::inspect_ref` only shows.
- Added `vendor/gamekit`, the pieces a small game on raylib needs: easing curves, `Tween`,
  `Timer`, sprite `Atlas` and `Animation`, an `OrbitCamera` that turns with the mouse and
  zooms with the wheel, `QuadBatch` (a tile map's floors and walls in a few meshes), an
  immediate-mode `Ui` with fonts, nine-patch panels and animated buttons, and `Lighting`: up
  to 16 point lights with cube-map shadows for the 4 nearest, linear fog and AgX tone
  mapping, for meshes and billboards. Added `examples/torches`, a corridor lit by flickering
  torches. raylib's `MATERIAL_MAP_DIFFUSE` and its other alias constants are declared too.
- `vendor/raylib` declares all of raylib and rlgl: every function of `raylib.h` and `rlgl.h`
  but four (each listed with its reason) under its C name, every struct laid out as in C, and
  the enumerations as constants, generated from raylib's own API description
  (`native/api/*.json`) by `crates/ebe-engine/tests/raylib_bindings`. Safe functions cover
  images, the window icon, textures, render textures, nine-patches, TTF fonts, 3D cameras,
  shapes, billboards, meshes built from Ebe buffers, materials and models, shaders and their
  uniforms, blend and scissor modes, audio, the cursor, mouse movement and gamepads; and
  `Vector2`, `Vector3`, `Vector4`, `Quaternion`, `Matrix`, `Transform`, `Rectangle` and
  `Color` have math and helpers, with operators, written in Ebe and checked against raymath.
  `Vector2::new`, `Rectangle::new`, the `Color` constructors and the key, mouse, flag and log
  constants are as before.
- The number types have methods: `f32` and `f64` have `sqrt`, `powi`, `sin`, `atan2`, `floor`,
  `abs`, `signum`, `min`, `max`, `clamp`, `lerp`, `rem_euclid`, `to_radians` and more (the
  `f32` ones compute in `f32`), and the integer types `min`, `max`, `clamp`, `pow`, `abs`,
  `signum`, `rem_euclid` and `div_euclid`. `f32::PI`, `TAU`, `E`, `FRAC_PI_2`, `NEG_INFINITY`
  and other constants are new. `Rng` gained `range_inclusive`, `index`, `range_f32`,
  `range_f64`, `chance`, `shuffle`, `choose` and `weighted_index`; `Vec` gained
  `sort_by_key`, `dedup` and `Vec::concat`.
- Ranges are values: `a..b` and `a..=b` outside a `for` header or an index are a `core::Range`
  and a `core::RangeInclusive`, iterators over integers with `len`, `contains` and `rev`, so
  `(0..n).map(..)` works. `Iterator` gained `zip`, `take`, `skip`, `step_by`, `chain`,
  `flat_map`, `take_while`, `peekable`, `last`, `nth`, `min`, `max`, `min_by_key`,
  `max_by_key`, `min_by`, `max_by`, `sum` and `sum_from`, and `iter()` of a `Vec` or a view has
  `rev`. `core::Zero` gives a number type's zero.
- The prelude has three more collections: `Set<T>`, a hash set; `Deque<T>`, a double-ended
  queue; and `Heap<T>`, a priority queue that hands out the greatest element first, with
  `Reverse` to hand out the least. `Map` gained `get_or_insert_with`, `retain`, `iter_mut`,
  `values_mut`, `extend` and `Map::from_iter`. A type of the program's own with one of these
  names wins over the prelude's.
- Added vendored [Dear ImGui](vendor/imgui/README.md) 1.93.1, built from source. `vendor/imgui`
  holds the library and all of its C API (from dear_bindings) as `imgui::sys`, generated from
  `dcimgui.json` with every struct's layout checked against C, and wraps what programs use
  every day: windows, layout, widgets, drags and sliders, text fields over a growable
  `TextBuffer`, menus, popups, tables with sorting, tab bars, trees, plots, draw lists, fonts,
  styles, input and the clipboard, with ImGui's enumerations as constants. Two backends:
  `vendor/imgui_raylib` (rlImGui, ImGui over a raylib window) and `vendor/imgui_glfw` (GLFW 3.5.1
  and ImGui's OpenGL 3 backend, a window of its own, `App`). Added `examples/explorer`, a file
  browser, and `examples/particles`, a particle fountain with a control panel.
- A VS Code extension in `editors/vscode`. It starts `ebe lsp` (one server per `ebe.toml`, so a
  folder of several projects works), colours files with a TextMate grammar until semantic
  tokens arrive, and adds Run, Build, Check and Test commands and `ebe` tasks with a problem
  matcher for compiler errors, a Run test lens above `#[test]` functions, and an `ebe.path`
  setting. Build it with `npm run package` and install the VSIX. See
  [editor setup](docs/editor-setup.md#vs-code-extension).
- Ebe runs on Windows (x86-64, with `clang` and the Microsoft linker and C library). `core`
  calls the Windows API directly; programs get their arguments as Unicode, write UTF-16 to
  the console, and are named `.exe`. `#[cfg(os = "windows")]` and the new
  `#[cfg(family = "unix")]` and `#[cfg(family = "windows")]` choose items by system. On
  Windows `os::Fd` holds a handle (sockets too), errors are translated to the Unix codes
  `io::ErrorKind` knows, paths take `\` and prefixes (`C:`, `\\server\share`,
  `path::Component::Prefix`), `fs::Permissions` is the read-only attribute, `Poller` waits on
  sockets only, `Signals` sees the console's Ctrl-C, Ctrl-Break and close events, and
  `Child::signal` can only end a program. `term::Pty` is not available on Windows yet. The
  daemon talks to its clients over loopback TCP with a shared secret. The C ABI passes
  structs by value with Windows' rules, and `[native.windows]`, `link_args` and C++ sources
  are new in `ebe.toml`. `raylib`, `tls` and `libui` build on Windows; libui's Win32 backend (C++, from the same
  upstream commit) is vendored.
- `os::EOPNOTSUPP` is new, and `io::ErrorKind::Unsupported` comes from it.
- Added `core::glob` (`*`, `?`, `[...]`, `{a,b}`, `**`, with hidden names left out as shells
  do; `Pattern::matches` and `glob::glob`) and `core::shell` (`split`, `quote`, `join`:
  POSIX shell words without a shell). `Command::from_line` makes a command from a line of
  text, and commands in error messages are quoted so they can be pasted. Added
  `examples/seek`, a grep-like tool, and `examples/tasks`, a task runner. See
  [patterns and shell words](docs/language.md#patterns-and-shell-words).
- `core::time` has calendar dates: `Date`, `DateTime` (a date and time at an offset from
  UTC), `Month` and `Weekday`. `SystemTime::to_utc` and `to_local` (the system's time zone,
  summer time included), `time::now_utc`, `now_local` and `today`; `DateTime::format`
  with strftime's codes, RFC 3339 printing and `parse_rfc3339`, offsets, comparison by the
  moment, and arithmetic with `Duration`. See [dates and times](docs/language.md#dates-and-times).
- Added `core::cli`, command-line arguments. `cli::parse_or_exit::<Args>(args)` fills in a
  `#[reflect]` struct: fields are flags, counts, options and positional arguments, with
  defaults, environment variables, choices from enums and subcommands from an enum field,
  and `///` comments become the help. The same is available as a builder (`Command`,
  `Arg`, `Matches`). Both make `--help`, `--version` and error messages with suggestions,
  and end the program with status 2 on a mistake. See
  [command-line arguments](docs/language.md#command-line-arguments).
- A `#[reflect]` type may carry attributes of its own, which `TypeInfo::attrs` and
  `TypeInfo::attr` read. `Path` and `PathBuf` are `#[reflect]`.
- Added `core::term`: whether a stream is a terminal and its size; `Style` and `Color`
  (sixteen colours, 256 and RGB) that print plainly when output is not a terminal or
  `NO_COLOR` is set; escape sequences for the cursor and the screen; `display_width`,
  `wrap` and `pad`; `RawMode`, and `Keys`, which decodes keys and escape sequences into
  `Key`s; `prompt`, `confirm` and `read_password`; and `Pty`, a pseudo-terminal to run a
  program on. Added `examples/pick`, a full-screen fuzzy picker. See
  [terminals](docs/language.md#terminals).
- `core::process` runs programs. `Command` sets the arguments, environment, working
  directory, standard streams (`Stdio::Inherit`, `Pipe`, `Null`, `File`, `Fd`), process
  group and a time limit, and runs the program with `status`, `run` (failure is an error),
  `output` (both streams gathered at once), `read` (like `$(...)`) or `spawn`. A `Child`
  can be written to, read from, waited for with or without a limit, and signalled. Also
  `ExitStatus`, `Output`, `Pipeline`, `process::pipe`, `id`, `parent_id` and `kill`.
  Programs start through `posix_spawn`, get only the three standard streams, and do not
  inherit ignored signals. See [running programs](docs/language.md#running-programs).
- Added `core::signal`. A `Signals` asks for signals (Ctrl-C, `SIGTERM`, `SIGHUP`,
  `SIGWINCH`, …) and hands them out with `wait`, `try_next` and `wait_timeout`, or through
  a `Poller`. The system's handler only notes a signal, so no program code runs in the middle
  of other code. `signal::on_interrupt(handler)` calls a closure at the first Ctrl-C and ends
  the program with status 130 at the second; `ignore`, `reset` and `raise` round it off. See
  [signals](docs/language.md#signals).
- `core::env` gains `has_var`, `vars`, `set_var` and `remove_var` (both `unchecked`: C code
  on another thread may read the environment), `set_current_dir`, `home_dir`,
  `config_dir`, `cache_dir`, `data_dir`, `current_exe`, `hostname`, `username`, and the
  constants `OS` and `ARCH`. See [the environment](docs/language.md#the-environment).
- Added `core::fs`, the file system. **Breaking:** `File` and the whole-file functions move
  there from `core::io` (`io::read_file` is `fs::read_to_string`, `io::write_file` is
  `fs::write_str`, `io::read_bytes`/`write_bytes` are `fs::read`/`fs::write`,
  `io::write_file_atomic` is `fs::write_atomic`, `io::list_dir` is `fs::list_dir`, which
  sorts, and `io::current_dir` is `env::current_dir`); `File::sync` is `sync_all`. New:
  `OpenOptions` (with `create_new` and `mode`), `Seek`, `set_len`, advisory locks,
  `metadata`/`symlink_metadata` with file type, size, permissions, owner and times,
  `set_permissions`, `set_times`, `copy`, `hard_link`, `symlink`, `read_link`,
  `canonicalize`, `create_dir_all`, `remove_dir_all` (which never follows a link out of
  the tree), `read_dir` with `DirEntry`, `fs::walk` with depth limits, sorting, pruning and
  link-loop detection, and `TempDir`/`TempFile`. `io::stdin()` is a `BufReader<Stdin>` and
  `io::stderr()` an `io::Stderr`. Added `time::SystemTime` and `env::temp_dir`. See
  [files and directories](docs/language.md#files-and-directories).
- **Breaking:** `core::path` has the types `Path` (a view, as `str` is) and `PathBuf` (owned),
  which compare part by part and have `components`, `file_name`, `file_stem`,
  `extension`, `parent`, `ancestors`, `join`, `with_extension`, `with_file_name`,
  `starts_with`, `ends_with`, `strip_prefix`, `normalize`, `push`, `pop`,
  `set_file_name` and `set_extension`. The trait `AsPath` lets a function take a `str`,
  `String`, `Path` or `PathBuf`. The functions `path::join`, `path::parent` and
  `path::file_name` are replaced by these methods. See [paths](docs/language.md#paths).
- `main` may return a `core::process::ExitCode` or a `Result<ExitCode, E>`, for programs
  that end with a status other than 0 or 1. Added `process::exit(code)` and
  `process::abort()`. **Breaking:** `core::exit_process` is replaced by `process::exit`.
- `print` and `println` gather their output and write it a line at a time to a terminal
  and in 8 KB pieces to a file or a pipe (a million lines into a pipe went from 0.65 s to
  0.15 s). What is gathered is written out when the program ends, before standard error
  is written to, before a panic message and before standard input is read. **Breaking:**
  `io::stdout()` is an `io::Stdout` that writes through the same buffer, so it mixes with
  `println`, instead of a `BufWriter<File>`.
- Added `vendor/tls`, encrypted connections over OpenSSL: `tls::Connector` checks the
  server's certificate against the authorities the system trusts (or those of a file),
  `tls::Acceptor` is the server's side, and a `TlsStream` reads and writes over any
  connection, waiting or not. `tls::https()` gives `http::Client` and `ws::connect_with`
  `https:` and `wss:` URLs. `examples/fetch` now speaks HTTPS. See
  [encrypted connections](docs/language.md#encrypted-connections-tls-and-https).
- `[native]` sections take `pkg_config_path`, directories searched for `.pc` files before
  the usual ones (Homebrew's keg-only libraries), and `pkg_config_hint`, what the error says
  when a library is missing.
- Added `core::http::ws`, WebSocket clients and servers: `ws::connect(url)`,
  `ws::accept(stream)`, messages put together from their pieces, pings answered, the close
  handshake, and a socket closed with the right code when the other side breaks the
  protocol. Added `core::digest` with SHA-1, SHA-256 and HMAC-SHA-256. See
  [WebSocket](docs/language.md#websocket).
- Added `core::url`, `core::encoding` and `core::http`. `Url` reads, resolves and writes
  URLs as RFC 3986 says. `encoding` has base64, hex and percent-encoding. `http` speaks
  HTTP/1.1: `http::get(url)`, a `Client` that keeps connections, follows redirects, has time
  limits and can give a body still to be read (`open`), and a `Server` that answers requests
  with a `sync` handler on a pool of threads, keeps connections alive, and answers broken or
  oversized requests with 400, 413 or 431. The parser reads heads as bytes arrive, and
  `BodyReader` reads bodies in every framing, chunked too. Connections come from a
  `Connector`, so that `vendor/tls` can add `https`. Added `examples/fetch`, a command-line
  client in the manner of curl. See [URLs and HTTP](docs/language.md#urls-and-http).
- Added `core::io::Poller`, which waits on many descriptors at once (kqueue on macOS, epoll
  on Linux), so that one thread serves any number of connections: sources are added with a
  key and an `Interest`, and `wait` gives the `Event`s of those that are ready. A `Waker`
  ends a wait from another thread. Added `examples/chat`, a chat room on one thread. See
  [many connections on one thread](docs/language.md#many-connections-on-one-thread).
- **Breaking:** `core::net` is rebuilt on `core::io`. Connections are `Read` and `Write`
  (wrap one in a `BufReader` for `read_line`), failures are an `io::Error` whose detail is
  the address, and `net::Error` is gone. Added the address types `Ipv4Addr`, `Ipv6Addr`,
  `IpAddr` and `SocketAddr` with parsing and printing, and `net::resolve`. `TcpStream` gains
  `connect_timeout`, `connect_addr`, `shutdown`, separate read and write timeouts,
  `set_nodelay`, `set_keepalive`, `set_ttl`, `set_nonblocking`, `peek`, `try_clone`,
  `take_error`, `peer_addr` and `local_addr`; `finish_writing`, `peer` and `local_port` are
  replaced by them. `TcpListener::bind("", port)` takes IPv4 and IPv6 connections, and
  `incoming()` gives connections to a `for` loop. `UdpSocket` sends to a `SocketAddr`
  (`send_to_host` takes a name), can be connected, and has broadcast and multicast. Added
  Unix sockets: `UnixListener`, `UnixStream` and `UnixStream::pair()`. Programs this one
  starts no longer inherit its sockets.
- **Breaking:** reading and writing go through the traits `Read`, `Write` and `BufRead` of
  `core::io`, which files, standard streams, sockets and memory share, so code written for
  one works with all of them. `BufReader` and `BufWriter` add the buffering, `Cursor` reads
  and writes bytes in memory, `Vec<u8>` is a writer, and `io::copy` moves everything from a
  reader to a writer. `File` now reads and writes straight to the system; `read_line` is a
  method of `BufRead`, so `BufReader::new(file)` gives it, and `io::stdin()` and
  `io::stdout()` come buffered. `io::Error` is one struct for every failure, with a `kind`
  (`ErrorKind::NotFound`, `TimedOut`, …), the system's error `code` and a `detail`, and
  prints as `notes.txt: not found`. `println` no longer loses output when the system takes
  only part of a write.
- An `extern "C"` function can end its parameters with `...`, as C's `printf`, `open` and
  `fcntl` do. The extra arguments are integers of 32 bits or more and pointers, passed the
  way each platform's C passes them. `os::Fd` gains `set_nonblocking`, `is_nonblocking` and
  `set_cloexec`, and `try_clone` gives a descriptor that started programs do not inherit.
- **Breaking:** time limits are a `core::time::Duration` everywhere: `time::sleep(duration)`
  replaces `sleep_millis`, and `Condvar::wait_timeout`, `Receiver::recv_timeout` and
  `set_timeout` of the sockets take one. `Instant` gives a `Duration` with `elapsed()`,
  `since` and `remaining`, takes `+ Duration`, and `Instant - Instant` is the time between;
  `elapsed_millis`, `elapsed_seconds` and `elapsed_nanos` are gone. Added `time::unix_nanos`.
- Added `core::os`: the system's error code (`errno`), the error codes by name, `cstring`,
  and `Fd`, a descriptor that is closed when it is dropped. `core::io`, `core::net` and
  `core::env` use it instead of declaring the same things each.
- Added `rand::fill_entropy` and `rand::entropy_u64`, random bytes from the operating
  system, and `Rng::from_entropy`. `Rng::from_time` now uses the nanoseconds of the clock.
- Added `Vec::extend_from_slice`, `[T]::iter`, `String::into_bytes`,
  `str::parse_uint_radix` and `str::eq_ignore_ascii_case`.
- Added `core::net`: `TcpListener`, `TcpStream` and `UdpSocket` over the sockets of the
  operating system, with the reading and writing methods of a `File`, timeouts, and
  `net::Error` for what goes wrong. Calls wait until they are done; a server hands each
  connection to a thread or a pool. Added `Pool::run_with`, which hands a value over to a
  job, and `examples/server`. See [networking](docs/language.md#networking).
- `async` and `await` are now reserved words, kept for a later version of the language.
- **Breaking:** `libui::queue_main` takes a `send` closure, since it is the one function of
  the package that other threads call. `libui::MainThread<T>` carries a control to another
  thread and back, and gives it out only on the thread of the event loop;
  `libui::on_ui_thread()` says whether the caller is on it. Added `examples/threads`.
- Added `core::thread::Pool`, a fixed number of threads that run queued jobs (`run`, and
  `submit` for a job with a result), and the parallel loops `par_map`, `par_for_each` and
  `par_chunks_mut`, which spread a loop over every processor and take `sync` closures. See
  [pools and parallel loops](docs/language.md#pools-and-parallel-loops).
- Added statics: `static NAME: Type = value;` is a value that lives as long as the program
  and can be used from anywhere. Its value is any expression and is made the first time
  the static is used, on whichever thread that is. A static is not assigned to and its type
  has to be `Sync`; what changes goes into an `Atomic` or a `Mutex`.
  `#[thread_local] static` gives every thread a value of its own, dropped when the thread
  ends. `static` is now a reserved word. See [statics](docs/language.md#statics).
- Added channels: `core::sync::channel::<T>()` gives a `Sender<T>`, which can be cloned,
  and a `Receiver<T>`, which is an iterator over what is sent and ends when every sender is
  gone. `bounded::<T>(n)` makes one whose `send` waits while `n` values are on their way.
  See [channels](docs/language.md#channels).
- A `.clone()` that the compiler derives is now judged by the fields of the type, not by
  its type arguments: a struct that holds an `Arc<Queue<T>>` can be cloned whatever `T` is.
- `return;` in a closure that has not said what it returns makes it return nothing, where
  it was an error before.
- Added `core::sync::Arc<T>`, a value on the heap with several owners on any thread, and
  the locks `Mutex<T>`, `RwLock<T>`, `Condvar` and `Once`. A lock gives a guard through
  which its value is used and which releases the lock when it is dropped. Added
  `core::Cell<T>`, a value replaced through `&` on one thread. Indexing and slicing now
  look behind a value whose type implements `Deref`. See
  [sharing a value](docs/language.md#sharing-a-value-arc) and [locks](docs/language.md#locks).
- Added threads: `core::thread::spawn(|| ..)` runs a `send` closure on a thread of the
  operating system and gives a `JoinHandle`, whose `join()` waits and takes what the closure
  returned. A handle that is dropped waits for its thread; `detach()` lets it run on.
  `spawn_with(value, |value| ..)` hands a value over to the thread. Also `yield_now`,
  `current_id` and `available_parallelism`. A panic in any thread ends the program, and
  its message is written in one piece. See [threads](docs/language.md#threads).
- Added closures that cross between threads: the types `send |A| -> R`, a closure whose
  captures are all `Send`, and `sync |A| -> R`, one whose captures are `Send` and `Sync`
  and whose body only reads them, so several threads can call it at once. A closure is of
  such a type where it is written for one, and its captures are checked there. Both serve
  as a plain closure. `send` and `sync` are not reserved words. See
  [closures that cross threads](docs/language.md#closures-that-cross-threads).
- Added the traits `Deref` and `DerefMut` in `core`: a type that implements them stands for
  another value it gives access to. `*value` is that value, and methods and fields the type
  does not have itself are looked for there. `Box` is such a type like any other; a struct
  that is one pointer to its `?Sized` type parameter becomes one of a `dyn` type where that
  is expected, as a `Box` does. A trait can declare an associated type `?Sized`
  (`type Target: ?Sized;`). See [`Deref`](docs/language.md#deref-a-value-that-stands-for-another).
- **Breaking:** what a `Box` holds is changed through a box that can itself be changed.
  `let b = Box::new(point); b.x = 5;` and writing through a `&Box<T>` are now errors:
  declare the variable `mut`, or take a `&mut Box<T>`.
- Added the traits `Send` and `Sync` in `core`, which say what may cross between threads.
  They have no methods; the compiler works them out from what a type is made of. A raw
  pointer is neither, a `&T` is `Send` when `T` is `Sync`, and a `&mut T` never is. A type
  that owns what its pointers point at promises so with `unchecked impl Send for Type {}`,
  and one that changes through `&self` takes itself out with `impl !Sync for Type {}`.
  `Vec`, `Box`, `Map`, `io::File` and `Atomic` say what they are. Generic code asks with a
  bound (`T: Send`), and a trait with a supertrait (`trait Job: Send`). See
  [`Send` and `Sync`](docs/language.md#send-and-sync).
- Added atomic operations: `core::sync::Atomic<T>` for a number, a `bool` or a raw pointer
  that several threads read and change at once, with `load`, `store`, `swap`,
  `compare_exchange` and `fetch_add`, `fetch_sub`, `fetch_and`, `fetch_or`, `fetch_xor`.
  Underneath are the built-in functions `atomic_load`, `atomic_store`, `atomic_swap`,
  `atomic_cas`, `atomic_add`, `atomic_sub`, `atomic_and`, `atomic_or` and `atomic_xor` on
  raw pointers, for unchecked code. See [atomics](docs/language.md#atomics).
- Added traits: `trait Shape { fn area(&self) -> f64; }` and `impl Shape for Circle { .. }`,
  for structs, enums, built-in types and `[T]`, from any package. A trait's methods are
  called with a dot where the trait is in scope, or as `Shape::area(&value)`. Two impls of
  a trait for the same type are an error anywhere in the program. See
  [traits](docs/language.md#traits).
- Added bounds on type parameters, `fn total<T: Shape>(..)` and `where` clauses: generic
  code can call the methods of the traits its type parameters are bound by, and is checked
  against its bounds where it is written. Functions, methods and impls take bounds
  (`impl<T: Shape> Shape for Vec<T>`).
- A trait can give a method a body, which impls may leave out, and can name supertraits
  (`trait Shape: Named`).
- Traits take type parameters (`trait Scale<By>`), so a type can implement one several
  times; the arguments of a call say which impl is meant. Traits declare associated types
  (`type Item;`), named `Item` or `Self::Item` inside and `T::Item` through a bound, which
  can also say what they are: `I: Iter<Item = i32>`.
- **Breaking:** what a type asked of the language by the name of a method is now an impl
  of a trait in `core`. A destructor is `impl Drop for File { fn drop(&mut self) { .. } }`,
  a clone of your own is `impl Clone`, the `str` view of a type is `impl AsStr`, and the
  slice view that gives indexing and `for` is `impl AsSlice { type Item = ..; .. }`. The
  old forms (`fn drop`, `fn clone`, `fn as_str`, `fn as_slice` in an `impl Type` block) are
  errors that show the impl to write.
- Types can now say what `==`, ordering, hashing and `{}` do for them by implementing
  `Eq`, `Ord`, `Hash` and `Fmt`; the impl is used everywhere, also inside other values and
  in generic code. Every type still has all of them without an impl, and their methods can
  be called on any value: `a.cmp(&b)`. A type that implements `Eq` needs `Hash` as well to
  be hashed. See [the traits the language knows](docs/language.md#the-traits-the-language-knows).
- Added operator traits in `core`: `Add`, `Sub`, `Mul`, `Div`, `Rem`, `Neg`, `Index` and
  `IndexMut`. `a + b` on a type of your own is `Add::add`, `a += b` assigns what it gives
  back, and `a[i]` is `Index::index` (or `index_mut` where the element is written). The
  number types implement them, so `fn sum<T: Add<T, Output = T>>` works for numbers too.
  See [operators](docs/language.md#operators).
- Added iterators: the trait `Iterator` in `core` with `next` and, for every iterator,
  `map`, `filter`, `enumerate`, `fold`, `each`, `find`, `position`, `any`, `all`, `count`
  and `collect`. `for` loops over any iterator. `Vec` has `iter`, `iter_mut` and
  `into_iter`, `Map` has `iter`. See [iterators](docs/language.md#iterators).
- **Breaking:** the closure methods of `Vec` that made a new list or went over the whole
  one (`map`, `filter`, `fold`, `each`, `find`, `position`, `any`, `all`, `count`) are gone
  in favour of the iterator: `v.map(f)` is `v.iter().map(f).collect()`, and
  `v.count(test)` is `v.iter().filter(test).count()`. `retain` and `sort_by` stay.
- Added trait objects: `&dyn Shape` and `&mut dyn Shape` are references to some value
  that implements `Shape`, with its methods looked up when the program runs. A `&Circle`
  becomes a `&dyn Shape` wherever one is expected, so a `Vec<&dyn Shape>` holds values of
  different types. See [trait objects](docs/language.md#trait-objects).
- Added `Box<T>`, a value on the heap that the box owns, in scope everywhere. The methods
  and fields of what it holds are reached through it. `Box<dyn Shape>` owns a trait
  object, and a `Box<dyn Iterator<Item = i32>>` is an iterator, so a function can give
  one back without naming its type. `T: ?Sized` lets a type parameter stand for a `dyn`
  type. See [Box](docs/language.md#box).
- New example: [`examples/shapes`](examples/shapes/), a tour of traits.
- `trait`, `dyn` and `where` are reserved words.
- Added `ebe doc`, which writes HTML documentation of the project's packages to `.ebe/doc`
  from their `///` and `//!` comments, with search. `ebe doc --serve` serves the pages on
  this machine and brings them up to date whenever one is loaded. See
  [documentation](docs/language.md#documentation).
- Doc comments keep the indentation of their lines, so a code block inside one keeps its
  layout on hover and in the `doc` of a type's description.
- Strings enforce UTF-8 at construction, byte-range slicing, and truncation. Use ASCII
  with `String::push_byte` and use `Vec<u8>` for arbitrary bytes.
- Line reads now return `Result<Option<String>, io::Error>`. Binary file operations,
  explicit close, path helpers, and atomic text replacement are available.
- JSON uses locale-independent numbers, checks floating-point overflow and nesting, and
  leaves the output string intact after an encode error.
- Added `str::split_once`, `str::parse_uint`, and `Map::clear`. Maps reclaim deleted slots
  before growing when live entries still fit.

See [text, bytes, and file I/O](docs/language.md#text-bytes-and-io) for migration examples.
