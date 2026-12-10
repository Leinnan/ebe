# Changelog

## Unreleased

- Package groups let a package span directories. Add `mod.ebe` below a first-level
  package to join that directory to its parent package. Groups can nest, and projects
  keep the same package boundaries when used as dependencies. Doctest names include
  the source path so examples in group files with the same basename can run together.
  See `docs/language/packages.md`.

- `raven`: native windows, widgets, dialogs, drawing and XML through Raven 0.3.1, a
  lightweight multithreaded GUI library in C, compiled from its sources with the package:
  AppKit and Metal on macOS, X11 and Wayland with Vulkan on Linux, Win32 with Vulkan on
  Windows, UIKit on iOS, NativeActivity on Android and WebGL in the browser. The safe API
  wraps the widget tree, the panels and controls, the per-frame loop, callbacks and the
  document format. `raven::sys` declares `Raven.h` and the Android and Emscripten APIs.
  The package includes iOS and Android entry points, the NDK's NativeActivity glue and
  the Vulkan headers. See `vendor/raven/native/README.md` for source provenance.

- `[native.source_cflags]` appends compiler flags to individual entries in `sources`.
  Target sections can add flags for the same file. Raven uses this to compile its Metal
  and WebKit sources with automatic reference counting alongside its Cocoa sources.

- Runtime traces (`ebe run --trace`, `ebe test --trace`) work for long, multi-threaded runs.
  Before, every event stayed in the traced program's memory under one global lock and was
  written as text at exit. A run of half a minute could leave a multi-gigabyte file that
  was cut off and could not be opened. Now each thread records into buffers of its own,
  and a writer thread streams them to the file as the program runs. The file uses a new
  binary `.ebetrace` format of about 1.5 bytes per event (`docs/trace-format.md`), and still
  loads after Ctrl‑C or a panic. On macOS the clock now has nanosecond resolution, not
  microsecond. **Traces recorded by earlier versions cannot be read; record them again.**
  - `--trace-limit <SIZE>` (default `1G`, `0` for none) stops recording at that size.
    `--trace-exclude <GLOB>` builds the matching functions without tracing.
    `--trace-paused` starts paused, and `core::trace_pause()` / `core::trace_resume()`
    control recording from the program.
  - After the run, `ebe run` prints the size, event count and duration of the trace. It
    says whether the trace stopped at its limit or did not finish, and suggests
    `--trace-exclude` flags when a few functions make most of the calls.
  - `ebe inspect trace` reads the file in one streaming pass with a little memory. It adds
    a table of functions by self time.
  - `ebe inspect --serve --trace` loads the trace in the background. It draws a timeline
    with one lane per thread (zoom and pan, served in windows) and a pruned flame graph
    whose bars zoom in, both on canvases, plus a sortable functions table.
  - `--format perfetto` writes a streamed Perfetto protobuf (`.pftrace`) instead of JSON.
    `--format chrome-json` keeps the JSON output, also streamed.

- Packages can configure the C library they compile with their features: `[native.feature_defines]`
  maps a feature declared in `[features]` to definitions passed as `-D` when it is on, with
  the same table in target sections such as `[native.linux.feature_defines]`. A feature thus
  turns Ebe code and C code on together; a build with different features compiles and caches
  a native archive of its own. `vendor/sdl3` uses this for its video, audio, camera and
  renderer drivers, which are all on by default and may be selected one by one with
  `--features sdl3/x11` or `default-features = false`.

- `[native.feature_defines_off]` adds `-D` definitions when a feature is off (for SDL-style
  macros whose presence means a driver is disabled), and `[native.feature_frameworks]` links
  macOS/iOS frameworks only while a feature is on. Both can also be written in target sections
  such as `[native.ios.feature_frameworks]`; `vendor/sdl3` uses them to make its iOS
  Bluetooth/HIDAPI backend an opt-in `bluetooth` feature, so a build without it neither links
  CoreBluetooth nor imports its APIs.

- `world`: making and running a query allocates nothing, and a run costs about a third
  less before its rows. The terms are described on the stack when a query runs instead of
  kept in a `Vec`; up to eight filters are kept in place in the query and in a run's
  plan; the plan is filled in place instead of returned by value; and a query whose
  `changed` or `added` filter nothing passed stops before the plan is made. With LLVM,
  `small_queries` (a query built and run 100,000 times over a handful of rows) went from
  28.4 to 17.8 ms, `small_systems` (48 one-query systems) from 24.9 to 15.3 ms, and
  `unchanged` from 0.81 to 0.43 ms; the other workloads are as fast as before. A term
  named twice, or a hierarchy component written, now panics where the query first runs
  rather than where it is made. A test, `a_query_run_allocates_nothing`, fails if the
  common forms of a run allocate again.

- `world`: `QueryWorld::world()` lends a query callback's world, read-only, to helpers that
  take a `&World`; its reads are checked against the visit's access as the callback's own are.

- `ebe inspect --serve`: the Call Explorer opens on the root package's `main` (it took the
  first `main` by name, such as `bench::main`). Its function picker searches and ranks by
  name, and with an empty search it lists entry points, recent picks, then each package in
  source order. The focus is kept in the address bar, with Back and Forward and a trail of
  recent functions. The graph gives each hop its own column, orders callees as the calls are
  written, and marks calls in a loop (↻), calls only in a branch (dashed) and repeated call
  sites (×N). A new Outline view nests the calls in the loops, branches and closures they
  are written in (`/api/calls`). The graph lists the programs as `entry_points`, and only
  those are `is_entry`. Calls written in closures are now calls of the enclosing function in
  the graph, the semantic diff (a change inside a closure is a behavior change), the LSP call
  hierarchy and `ebe inspect callers`/`callees`, which also say when a call is in a loop or
  a branch. Call edges carry `loop_depth`, `conditional` and `in_closure`.

- `world` 0.3.0. Queries take `Ref<T>`, `Opt<..>` and `Has<T>` terms, up to sixteen in all
  (eight a tuple, nested for more), and `any_of::<(A, B)>()` and `spawned()` filters;
  `Query::get`, `contains`, `for_each_of`, `single`, `entities` and
  `for_each_sorted_by_key` reach entities one at a time or in order. `World::group::<(A,
  B)>()` keeps tables in step, as EnTT's owning groups do, so queries over them need no
  lookups and `Query::for_each_slice` reads them as slices; `World::sort` orders a table.
  `spawn_with`, `insert_bundle` and `spawn_batch` give bundles, `require::<A, B>` adds
  required components, `clone_entity` copies an entity, and `QueryWorld::spawn` reserves
  one for deferred changes. Any component can be a `Relationship` kept in step with its
  target's list of sources (`relate`, `unrelate`, `sources`); `ChildOf` and `Children` are
  one. `on_replace` and `on_despawn` hooks join the others, observers hear lifecycle events
  (`observe_add` and the others, `Despawned`), take run conditions, are found by entity,
  and `trigger_propagating` sends an event up a relationship. Systems can say what they
  read and write, which is checked while they run and compared by
  `Schedule::ambiguities`; `Query::par_for_each`, `Schedule::add_par` and
  `Runner::set_threads` run rows and systems on a pool, with changes made in row order.
  `Schedule::remove`, `set_deferred_at_end`, `edit_resource` and `World::stats` are new.
  Query loops no longer call a function for each row in the common case (a dense join is
  about twice as fast with LLVM), `propagate` carries down only what changed, and
  messages no longer mark their resource changed.

- `ebe bundle --example <name>` lays the example's program at the top of its app under the
  example's own name (it was `examples/<name>` inside the app, which iOS would not start), and
  the Xcode and Gradle projects `--export-project` writes for an example have a target or a
  module of that name, whose build asks for `--example <name>`. An example's app id is the
  package's with the example's name after it (`ebegine.cube`) unless the example's own
  `[example.<name>.metadata]` gives one; it took the package's id, or the bare example name.

- ebegine's `Gpu::id()` is a number no other device made in the process has had, so a cache
  kept beyond one `Gpu` (a thread-local, a static) can tell that the device it filled its
  textures on is gone, and start over instead of binding views of a dropped device.

- ebegine's `DrawList::clear` keeps the materials drawn until the next clear and moves one
  back in when it is drawn again (a material never changes under its id), so a frame that
  draws the same materials as the one before copies none of them; a copy made each a list of
  its textures anew, one allocation a material a frame.

- ebegine's bake manifests have a `"skip"` rule kind: the files it matches are left out of the
  bake and the pak, so a rule can carve exceptions out of a wider one after it.

- ebegine's `AssetCache::unload_image(handle)` frees one cached `Image` (one still decoding is
  dropped when it is done), as `unload_texture` does for a texture.

- ebegine's `FrameGraph` keeps the strings of the pass names from frame to frame, writing a
  name over the one at its place only when it differs, so a frame of the same passes as the
  one before allocates none; the names of the shadow passes (`sun shadows 0`, `point
  shadows 0`, ..) and of auto exposure's `meter` targets are made once.

- ebegine's `Font::glyph_quads_into(text, size, spacing, zoom, &mut out)` and
  `Font::field_quads_into(text, size, spacing, &mut out)` lay text out into a `Vec` kept
  between frames. `Font::draw` and `Font::draw_decorated` (and so `Draw2d`'s and the UI's text)
  lay out into a buffer the font keeps, and no longer allocate a `Vec` for every text drawn.

- ebegine's `Source::add_pak_trusted(path)` adds a pak whose files are read without checking
  their CRC-32 (`zip::Archive::read_unverified`), for archives the program made itself, and
  `Source::add_archive(archive, trusted)` adds a `zip::Archive` opened some other way.

- ebegine's `AssetCache::load_image_async(name)` decodes a CPU `Image` on the workers that
  decode textures, with `image_state(handle)` and `get_image(handle)`; `poll` files the images
  that are done, and `poll_images()` does that without a GPU. In a browser it decodes at once.

- ebegine's `TextureOptions` has `max_size` (the longest side a texture may have; a larger image
  is scaled down before upload, keeping its shape) and `bleed` (steps of
  `Image::fill_transparent` for images with transparent pixels). Both are 0, off, in
  `color()`, `sprite()` and `data()`, and apply to `Source::texture_with` and to `AssetCache`'s
  textures, loaded now or in the background. Files without an alpha channel skip the look at
  each pixel. `assets::fit_size` and `assets::prepare_image` are the steps on their own.

- `sort_unstable`, `sort_unstable_by` and `sort_unstable_by_key` on views, arrays and `Vec`s:
  sorting in place without allocating (insertion sort for short views, quicksort on a median
  of three that turns to heapsort otherwise). `sort_by` keeps equal elements in order and
  allocates a scratch copy for that.

- `AppDesc.fullscreen` opens the window covering the display (`SDL_WINDOW_FULLSCREEN` at
  creation). On Android, switching a window to fullscreen after it opened waited up to half a
  second for a resize that an edge-to-edge window never gets; a phone game opening this way
  starts that much sooner.

- On Android, ebegine looks for a GPU through a Vulkan-only wgpu instance first, and through the
  instance of every backend only when that finds none (or when `EBE_WGPU_BACKEND` is set). The
  instance of every backend also started OpenGL ES, loading EGL and all of GL's functions, on
  phones that then used Vulkan.

- The examples that show a vendor package now live in it, under `vendor/<pkg>/examples/`, and
  run with `cd vendor/<pkg> && ebe run --example <name>`; what they use besides the package is
  in its `[dev-dependencies]`, and their settings in `[example.<name>]`. Names lose the
  package prefix (`ebegine-2d` is ebegine's `2d`, `lua-quest` is lua's `quest`), and a few
  are named for what they are: `netcode-sleds` is netcode_box3d's `sleds`, `netcode-world`
  netcode_world's `arena`, `physics-sdl` gamekit_sdl's `physics`, `world-inspector`
  world_imgui's `inspector`, `mcp-counter` mcp's `counter` (with `counter-bridge`). The
  examples that use only the core library (chat, inventory, pick, seek, server, shapes,
  tasks, threads) stay in `examples/`.

- `ebe doc` shows a package's examples: an Examples section on the package's page with the
  command that runs each, and a page per example with its description (the main file's
  `//!` comment), every file with the names it imports linked, and what it prints; search
  and `ebe doc show <pkg>::examples::<name>` find them. The Markdown files (`example.<name>.md`)
  and the JSON (`examples` of each library, with highlighted `html` per file) carry them too,
  and the website's API reference has a page per example (`/api/<pkg>/example.<name>/`).

- `ebe run --example <name>` (and `build`, `watch`, `bundle`) builds a package's example into
  `.ebe/build/examples/`; `ebe build --examples` builds them all. An example of a directory
  runs there, so it finds its `assets/`. `ebe test` builds every example after the tests and
  runs those whose main file ends in `// Output:`, checking what they print. `ebe fmt` formats
  `examples/` too, and VS Code shows **Run example** above an example's `main` and **Run doc
  test** at each doc example. `[example.<name>.native]` adds link arguments to one example.

- A package's examples in `examples/` (`<name>.ebe`, or `<name>/main.ebe` with packages of
  its own) are checked with it by `ebe check` and the editor: each uses the package by its
  name and sees only its `pub` items, and nothing imports one. `[dev-dependencies]` are
  loaded for them, for test files and for doc examples; one may depend on the package back
  (imgui_sdl3 for imgui), which is then the package itself, built once. The package's
  program is built without either. `use imgui;` then `imgui::sys::X` inside imgui works.

- wgpu_sdl3: a window on macOS no longer stays black for a whole run. wgpu's Metal surface
  gives no frame while AppKit says the window is covered (`occlusionState` without its
  Visible bit), and AppKit can say so of a window on the screen that it has not yet found
  visible: a program started from a terminal sometimes never got a frame drawn, its sound
  playing behind a black window. SDL's windows now say they are visible until AppKit has
  once found them so, and while one is the key window of the active program
  (`native/occlusion.m`); hidden and minimised windows are still covered.

- Examples in doc comments are checked: `ebe test` runs them after the project's tests
  (`--doc` runs only them, and `--doc --core` those of the core library). An example reads as
  its users' code would: the package and its dependencies need no `use`, its items go before
  the test, and a `?` fails the test with the error. `expr // => value` checks a value as
  `{:?}` shows it, and a closing `// Output:` comment what the example prints; the pages of
  `ebe doc` and hovers show that output under the code. A fence such as
  ```` ```ebe file="examples/blink.ebe" region="open" ```` shows a region of a real file.
  Every example of core and of the vendored packages now compiles and passes.

- world: `World::set_system_spans` calls a `begin` and an `end` around every system a schedule
  runs, with the system's name: a profiler's zone per system (a game's Tracy capture shows
  each of its systems on the timeline, as Bevy's `trace` feature did).

- A pipeline cache kept between runs: `AppDesc::pipeline_cache` names a file (beside the
  game's saves, say) that the app reads before the first pipeline and writes when it leaves
  the screen, at its end and at a few frames. Where the GPU keeps such a cache (Vulkan:
  Android, Linux, Windows) the driver then stops compiling every shader at each start: a
  game's first frame on a Galaxy A05s came at 2.0 s instead of 3.9 s.
  `Gpu::set_pipeline_cache` and `Gpu::pipeline_cache_data` (and the same on `wgpu::Device`)
  for a program without an `App`. The vendored wgpu-native adds the two C functions this needs
  (`vendor/wgpu/native/VENDORED.md`).

- `ebe bundle` stores a file that deflates by less than a tenth (a game's pak, pictures)
  instead of compressing it: it was inflated whole at each read, a tenth of a second at a
  phone's start for a 22 MB pak, and Android reads a stored asset straight from the APK.

- `ui::Tree` and `Ui::panel` leave out a fill whose colour is clear (a layout box with no
  colour, a gradient between two clear colours): it covered its pixels for nothing, which
  a phone's GPU pays for. Borders, images and shadows are drawn as before.

- The 2D batch's fragment shader (`draw2d`, which also draws `ui::Tree`) does only the work
  of the quad's kind: a plain quad samples and tints, a round box adds its coverage, a mask,
  a distance field or a shape takes its own path. Before, every pixel went through all of
  them and kept one. Nothing drawn changes. On a phone's GPU the interface of a menu took
  a third of the time: 26 ms became 9.5 ms on an Adreno 610.

- Faster world queries. A query goes through the table of a `with::<C>()` when it is
  smaller than the tables the query names, so `query::<Transform>().with::<Player>()`
  looks at one entity instead of every one with a `Transform`. `with`, `without`,
  `changed` and `added` are tested from the table's index directly instead of through a
  closure per entity, and the query reads the slot of the table it goes through instead of
  looking it up. A game's filters took a tenth of its time on a phone.

- `Pool::for_each` and `Pool::chunks_mut`: `par_for_each` and `par_chunks_mut` on a pool's
  threads (and the calling one), for a loop that runs every tick and should not start
  threads each time. Called from one of the pool's jobs, they run on that thread alone.

- A program linked as a shared library on Linux and Android (an app's `libmain.so`) calls
  its own functions directly, with `-Bsymbolic-functions`, instead of through the
  procedure linkage table: those stubs were 6% of a game's time on an Android phone.

- `profileable = true` in `[metadata.android]` lets a shell's profiler (`simpleperf`,
  Android Studio's) into a release build of the app, for measuring one on a phone.

- `App::set_vsync` (and `Screen::set_vsync`, `WindowSurface::set_vsync`) takes effect with
  the next frame, as its documentation said, instead of configuring the surface at once.
  A program usually decides between `frame` and `finish`, while it holds the window's
  texture, and Vulkan on Android refused the configure then (`SurfaceOutput` must be
  dropped first), which aborted the program.

- SDKs that come as Apple xcframeworks or Maven libraries. `xcframeworks` in
  `[native.ios]` links them into an app, static or dynamic, with the slice for the device
  or the simulator, their headers on the search path and the Swift runtime's directories
  for those that carry Swift; resource bundles go into the app, a dynamic framework into
  `Frameworks/`, signed with it (the Xcode project does the same). `[native.android.gradle]`
  names the Java sources, Maven `dependencies` and `repositories` that only a Gradle build
  can give an app: the exported Gradle project has them, the package `ebe` makes says it
  goes without. `[metadata.android]` takes `meta_data`, the `<meta-data>` entries of the
  manifest's application, and `keystore`, the properties file the exported project signs
  its release variant with.

- What a game's services need of a build. A dependency can be `optional = true`: it is
  left out, with its native code, until a feature that is on names it (`dep:name`, or one
  of its features), so a library only a store build links costs the others nothing. A
  project written by `--export-project` builds with the features the export was asked for
  (`--features`, `--no-default-features`). `[native.cargo]` takes `env`, the environment
  variables the crate reads while it is built: a build with another value builds the
  archive anew. `core::set_panic_hook(hook)` has the first panic of a program call a
  function with its message and place before it aborts, on the stack that panicked: the
  place to write a crash report.

- `texenc` makes ASTC textures, for the GPUs of phones, which read no BC format.
  `encode_astc` and `decode_astc` are Arm's astcenc (its library sources vendored in
  `native/astcenc`) in blocks of 4 by 4, at the five `Quality` steps (`Quality::astc` gives
  astcenc's number); a level is encoded on every core and comes out the same on every
  machine. `Format::Astc4x4Srgb` and `Format::Astc4x4` go through `encode_level`, `ktx2_of`
  (Vulkan formats 158 and 157, the ASTC colour model in the descriptor) and `encode_ktx2`,
  with `Options::color_astc()` and `Options::data_astc()`. ebegine already read such files
  where the GPU has ASTC (`texture_from_ktx2`). `examples/texture-bake` takes `--gpu phone`.

- `ebegine::ui::Tree` read back, for a tool that judges an interface. `laid_text` gives a
  node's text as it is drawn (`LaidText`: the size of the laid-out text, its font size and
  each glyph's ink box with its colour, for plain text, rich spans and text fields), on
  `Font::glyph_boxes`, which needs no GPU. `blocks`, `is_interactive`, `state_scale` and
  `image_source` tell what the pointer makes of a node, how it scales when held and which
  part of which picture it shows. `set_text_shown(false)` draws the tree without its text
  (`text_shown`), for a capture of what lies behind the letters.

- Phones: what the engine could not ask a phone for. `App::haptic` taps the motor (UIKit's
  impact feedback; Android's predefined tick, click and heavy click, which need the
  `VIBRATE` permission). `App::accessibility` gives the system's Reduce Motion (on Android,
  animations turned off), Increase Contrast, bold text, whether a screen reader runs and the
  text size asked for. `App::set_display_rate` asks an Android display for a rate
  (`ANativeWindow_setFrameRate`, again for each surface the app is given). `App::screen_edges`
  is UIKit's own account of the safe area, the edges whose system gestures wait and the home
  indicator. `Mixer::set_session` says how an iPhone app's sound sits among other apps'
  (SDL's own session makes the user's music quieter). `input::KEY_BACK` is Android's Back
  for a program that trapped it; `KEY_COUNT` is 350. The functions are `sdl3`'s
  (`src/device.ebe`, over the iOS and Android shims), and do nothing on a desktop.
- Android: a window made to cover the display (`App::set_fullscreen(true)`, immersive) has
  a safe area clear of the camera cutout alone. SDL also counted the hidden bars' gesture
  strips, which put some 30 units of padding at the sides and the bottom of an immersive
  game.

- `vendor/mcp`: `Json` keeps whole numbers whole. A number written as digits alone is a
  `Json::Int`, or a `Json::UInt` above the largest `i64`, where every number used to be an
  `f64` and a 64-bit id came back rounded; `Json::int`, `Json::uint`, `Json::as_u64`,
  `Json::is_number` and `Call::opt_u64` go with them. A `match` on `Json::Number` alone no
  longer sees whole numbers: read them with `as_f64`, `as_i64` or `as_u64`. The bridge takes
  `--name NAME` (the server's name for the client), `--ready-timeout SECS` and `--idle-exit
  SECS` (it ends by itself, and stops what it started, after that long without a request),
  and `parse_bridge_args` reads them for a program with a `main` of its own.

- `ebegine::ui::Tree` under a finger. A finger drags the scroll view it is in (a press that
  moves 8 units along the view scrolls it and presses nothing; the view glides on when let
  go, unless motion is reduced), and so does the mouse after `set_drag_scroll(true)`;
  sliders, text fields and draggable nodes keep their own drags. Once a finger is lifted the
  pointer is on nothing, so the button it tapped does not stay hovered. A press no longer
  leaves the pressed button looking hovered either: the focus looks like a hover only while
  the keyboard or a gamepad moves or uses it (`set_focus_shown`, `focus_shown`), and on a
  text field.
- `ebegine::ui::Tree` looks: `Paint::with_gradient` (a flat look running to a second
  colour), `Prop::ShadowColor` (a glow that pulses), `set_shadows(false)` (no box shadows on
  a slow GPU), `set_image_radius` and `set_image_radius_percent` (a picture with round
  corners: `Draw2d::texture_rounded`, `Ui::icon_rounded`), `set_blend` (a node that adds its
  light), `set_press_transition` (a press faster than the hover; letting go fades at the
  hover's pace). `paint`, `background`, `text_color`, `text_style`, `image_tint`,
  `shadow_color` and `blend` read a node's look back, and `Draw2d::blend` the batch's.
- `world::Runner` updates the messages only once a fixed tick has run since the last update,
  as Bevy does. When frames came faster than ticks (a window with no frame cap, a headless
  run), a message a frame's system sent was dropped before a fixed system ran to read it.
- `ebegine::ui::Tree` cuts a moved node to where its clipping ancestor is drawn
  (`drawn_clip`). The cut used to move, turn and grow with the node itself, so a band
  sliding or leaning inside an `overflow: hidden` frame showed outside it.
- `ebegine::ui::Tree::accessible` lists what a screen reader would be told: each shown node
  with a `Role` (by its kind, or `set_role`), its name (`set_label`, or its text) and its
  state. Nothing hands it to VoiceOver or TalkBack yet.

- `ebe test --features NAME` and `ebe test --no-default-features` build the tests with those
  features. On this machine's own target the build went to the daemon, which builds with the
  default features, so the flags were read and then had no effect: the tests that ran were
  the default build's.

- A build says what it is doing. In a terminal, `ebe build`, `run`, `test`, `check` and
  `bundle` show one line while a build takes longer than a moment (the stage, how much of
  it is done, the file or program being worked on, the time so far) and end a command of
  more than a second with how long it took and what was compiled. C sources are counted as
  they compile and `cargo`'s lines are shown for a `[native.cargo]` library, which used to
  be minutes of silence. Where the output is not a terminal nothing changes;
  `EBE_PROGRESS=plain` prints a line per stage there and `EBE_PROGRESS=never` turns the
  line off. A command that waits for a build that is running already (one whose command
  was stopped with Ctrl-C keeps building in the daemon) shows that build's progress, and
  `--timings` has a `queued` row for the wait in place of the other build's stages, which
  could add up to more than the command's total. `--timings` also prints the stages of a
  build made in the command's own process (`--target`, `ebe test --core`).

- The repository no longer carries built files: the website's workflow builds the
  playground's WebAssembly (`npm run play:wasm`) and takes the showcase's demos from the
  latest nightly, which builds them with its own `ebe` (`cargo xtask site-demos`); a site
  built without them leaves the demos out. `vendor/basisu` compiles against the `zstd.h` of
  the Zstandard it links (1.5.7, vendor/zstd's) instead of the 1.4.9 header it carried.

- Nightlies: the `Nightly` workflow, started by hand (`just nightly`), builds every platform
  (macOS arm64 and x86-64, Linux x86-64 and arm64, Windows x86-64) with LLVM linked in
  statically, so web, iPhone and Android builds work from an installed `ebe`, and
  publishes the archives to a dated release, `nightly-YYYY-MM-DD`; the `nightly` release
  names the latest one, and the 14 newest are kept. The LLVM comes from the
  `toolchain-llvm-22.1` release, built once by the `LLVM toolchain` workflow (`cargo xtask
  llvm build`: LLVM 22.1.4, static, X86, AArch64 and WebAssembly only, nothing of the
  machine but its system). A tagged release builds the same archives. How it all works,
  and how to make one, is in `docs/distribution.md`.

- Releases are made by `cargo xtask` (the new `crates/xtask`), one code path for every
  platform and for a local try: `cargo xtask dist` builds `ebe` with the `dist` profile and
  packs it with the vendor packages and the licences into an archive that is also the
  layout of an install (`bin/ebe`, `vendor/`, `LICENSES/`, `toolchain.json`), after
  checking which shared libraries the executable loads, the oldest macOS and glibc it
  needs, that it carries no path of the build machine, and that the staged compiler builds
  and runs a program and one with a vendor package. `LICENSES/` holds Ebe's licence, the
  notices of the Rust crates built in (by `cargo about`, from `packaging/about.toml`),
  LLVM's, and an index of the licences in the vendor packages. `just dist` and `just
  dist-install` wrap it. A nightly says so: `ebe 0.1.0-nightly (...)`.

- The install scripts, now in `packaging/` and served from the website
  (`curl -fsSL https://ebe.mevlyshkin.com/install.sh | sh`), install the latest nightly by
  default: the compiler with the vendor packages and licences into `~/.ebe`, updating an
  earlier install in place (each part moved in by rename, daemons stopped first; on
  Windows a file in use is moved aside and deleted by the next run). `EBE_CHANNEL=stable`
  installs the latest tagged release and `EBE_VERSION=nightly-2026-12-05` pins one.

- A package's C archive and Rust archive are kept when its files are written again with
  the same bytes, as installing the compiler again does to its vendor packages: the build
  compares what the files hold when their dates and inodes changed, and neither compiles
  nor links anew. Archives made by an earlier `ebe` are built once more.

- `name = { vendor = true }` in `ebe.toml` takes a package from those that come with the
  compiler (everything under `vendor/` in the Ebe repository: raylib, SDL3, Dear ImGui,
  Box3D, ebegine, wgpu and the rest), so a project needs no checkout of the repository
  beside it. An installed `ebe` finds them in `vendor/` next to its `bin/`; an `ebe` built
  from a checkout uses that checkout's `vendor/`; `EBE_VENDOR`, an absolute path, names
  another directory. `ebe add <name> --vendor` writes the line, `ebe tree` marks such
  dependencies `(vendor)`, `ebe doctor` says where the packages are, and they are not
  written to `ebe.lock`. `ebe daemon stop --everywhere` stops every daemon of the user, from
  anywhere, as installers do before replacing `ebe`. An Android Studio project made by
  `ebe bundle --export-project` copies in the Java sources of packages outside the project
  instead of pointing at them.

- Ebe is licensed under MIT or Apache-2.0, at your option (`LICENSE-MIT`,
  `LICENSE-APACHE`). The installers, the README, the getting-started guide and the editor
  extensions name the repository it lives in, `github.com/Leinnan/ebe`.

- Programs build for iPhones and Android phones: `--target ios`, `--target ios-sim` (the
  simulator) and `--target android` on `ebe build`, `check`, `test` and `run`, with the
  LLVM backend, Xcode's iOS SDK and the Android NDK (found on their own; `ebe doctor
  --target ios|android` says what is there). iOS 16 and Android 9 (API 28) are the oldest
  systems, both on arm64. `ebe run` and `ebe test` start a plain program in the simulator
  or, through `adb`, on a connected Android device or a virtual one, which they start when
  none is up. `#[cfg]` knows `os = "ios"` and `os = "android"` and two words for what
  systems share: `apple` (macOS and iOS) and `linux_like` (Linux, Android and the
  browser). `core` runs on both: its tests pass in the simulator and on the emulator. An
  iOS program cannot start other programs; Android has no hard links. `ebe.toml` gains
  `[native.ios]`, `[native.android]` and `[native.apple]` (macOS and iOS); the vendored C
  and C++ packages (lua, zstd, box3d, meshopt, ufbx, basisu, texenc) build for both, and
  tracy is empty calls there.

- iOS apps. `vendor/sdl3` builds for iOS (UIKit, Metal, OpenGL ES, touch, game
  controllers), and with it `sdl3_image`, `sdl3_ttf`, `sdl3_mixer` and `imgui_sdl3`.
  `ebe bundle --target ios-sim` (or `ios`) makes `Name.app`: the program, an `Info.plist`
  from `[metadata]` and `[metadata.ios]`, the icon compiled by Xcode's `actool`, the
  resources, signed for this machine. `ebe run --target ios-sim` installs the app in the
  simulator and starts it, with its output in the terminal. A program is an app when a
  package it uses says how one starts: `entry` in `[native.ios]` names the C function the
  app starts in (SDL's calls `main` once the application is up, so `fn main` and its loop
  stay as they are), and `plist` there adds entries to `Info.plist`. `examples/sketch`
  runs in the simulator.

- Apps on an iPhone. `ebe bundle --target ios` signs the app as a development build of
  Xcode's is: with a certificate of the keychain, under the provisioning profile, among
  those Xcode keeps on the Mac, that covers the app's `id` (`team` and `profile` of
  `[metadata.ios]` choose among several, `entitlements` adds to what the app is signed
  with). `ebe run --target ios` installs the app on the iPhone that is paired and in
  reach and starts it with its output in the terminal; `--device <name>` says which of
  several, and names the simulator or the Android device for the other targets. When no
  profile fits, the error says which condition none met. `ebe doctor --target ios` shows
  who would sign and the phones in reach.

- Projects for Xcode and Android Studio. `ebe bundle --target ios --export-project` writes
  an Xcode project and `--target android --export-project` a Gradle project, in `ios/` and
  `android/` or in the directory given: a target or module for each program with the
  `Info.plist` or manifest, the icon and the settings `[metadata]` gives, and a build step
  that has `ebe` build the program and lay it down with its resources. Xcode signs,
  archives and uploads from there, Gradle makes the app bundle for Google Play; the
  program is the one `ebe build` makes.

- Android apps. `vendor/sdl3` builds for Android with SDL's Java activity beside it, and
  `ebe bundle --target android` makes `Name.apk` without Gradle: a manifest from
  `[metadata]` and `[metadata.android]`, launcher icons, the Java code of the packages
  (`javac` and `d8`), the program as the library the activity loads, the resources as
  assets, aligned and signed with the Android debug key. `ebe run --target android`
  installs it on the device or the emulator, starts it with the arguments given, shows
  what it prints and returns when it ends; Ctrl-C stops it. A package names the app's
  activity and Java sources with `activity` and `java` in `[native.android]`. `ebe doctor
  --target android` also looks for the SDK's build tools, a platform and a Java kit.
  `examples/sketch` runs on the emulator, with touch.

- wgpu on phones. `[native.ios.cargo]` and `[native.android.cargo]` build a package's Rust
  crate for the phone: cargo cross-compiles with the Android NDK's tools or Xcode's SDK,
  and the build says which `rustup target add` is missing (`ebe doctor --target` looks
  too). `vendor/wgpu` builds that way, Metal on iOS and Vulkan on Android, and
  `vendor/wgpu_sdl3` makes the surface of the phone's screen: the Metal layer on iOS, the
  native window on Android, where `WindowSurface` makes a new surface each time the app
  comes back to the screen. `wgpu::Surface::instance()` gives the instance that made a
  surface, and `sdl3::hold_native_window()` keeps Android from taking a window's native
  window while a frame is set up on it. `examples/wgpu-triangle` runs in the simulator and
  on the emulator.

- ebegine on phones. A game on `vendor/ebegine` runs as an iOS and as an Android app with
  the `fn main` it has on a desktop. `App::safe_area()` is the part of a frame clear of
  the notch and the system's bars, `App::display_scale()` how big to draw. When the app
  leaves the screen one more frame has `App::suspending()` true, the frame to save in;
  the next `App::frame()` waits, with the sound stopped, until the app is back, and its
  frame has `App::resumed()`; `App::low_memory()` passes the system's request on.
  `ebegine::files` reads a program's own files by their paths, on Android out of the
  app's package, and `Source`, the mixer, models and shader libraries read through it, so
  `Source::resources()` is the same files on every system. `input::TouchPad` puts sticks
  (fixed, or appearing under a finger) and buttons on a touch screen that hold keys, and
  `ui::draw_touch_pad` draws them. In `vendor/sdl3`: `watch_lifecycle()` and
  `take_lifecycle()` for what a phone says of an app, which SDL does not queue as events;
  `load_file`, `is_file`, `is_dir` and `list_dir`, SDL's file functions, which reach an
  Android app's packed files; `pause_audio_off_screen`. `examples/ebegine-cube` (turned by
  a finger), `ebegine-2d` (fitted to the safe area) and `ebegine-swarm` (its player walked
  by a stick under a finger, or W, A, S and D) run in the simulator and on the emulator.

- Editor helpers, for porting Bevy games' egui editors to ImGui. `ebegine::kit::History<T>`
  keeps undo and redo steps of whole snapshots of a document: `record(before, edit, label,
  stamp)` joins edits with the same key in a row (a drag, typing in one field), `undo` and
  `redo` swap the current document with a kept one, and `next_stamp` with `latest` undoes
  across several histories in the order of their edits. `imgui::Timeline` draws bars in
  lanes with a ruler using the window's draw list: dragging moves a bar in time and between
  lanes, its ends stretch it, with snapping, a double click on no bar asks for a new one, the
  wheel zooms about the pointer and the right or middle button scrolls; the bars are left as
  they are and the change is reported. `imgui::pack_lanes` lays spans out in lanes as wave
  editors do. `ebegine_imgui::Preview` is a texture the game draws into (a `sprite::Scene2d`
  map preview) made again at the size a tool window gives it and shown there.
  `imgui::Io::mouse_wheel`.
- New package `vendor/collide2d`: collision for 2D games that move their own bodies, as
  avian2d is used for kinematic and static bodies and sensors. Circles, capsules
  (`capsule(radius, length)` and `capsule_endpoints`) and upright boxes in a `Space`, with
  avian's membership/filter `Layers`, a number of the game's own per body, enabling and
  disabling for pools. `step()` lists what each sensor (or `collecting()` body) touches
  (`colliding`, as `CollidingEntities`) and the contacts that started and stopped
  (`events`). `cast_ray`, `cast_ray_where`, `cast_shape`, `intersections` and `point` take a
  `Filter` of layers, sensors and excluded bodies. A uniform grid filled by a counting sort
  finds neighbours: 7,000 moving bodies take about 3 ms a step with Cranelift. No solver.
  `examples/volley` uses it.
  Also: doc comments on the public fields of `particles2d`, `ui::template` and the new
  `ui::Tree` paint types.
- `world` gains what Bevy games lean on besides systems. Observers: `observe::<E>` and
  `observe_entity::<E>(e, ..)` closures, given the world and an `On<E>` (the event, and
  `entity()` it was triggered on), run the moment `trigger(event)` or `trigger_on(e, event)`
  is called, nested triggers included; `unobserve`, `defer_trigger` and `defer_trigger_on`.
  Component hooks: `on_add::<C>`, `on_insert::<C>` and `on_remove::<C>` (also when an entity
  is despawned, while it still has the component). `Disabled` leaves an entity out of
  queries unless they name it or ask `with_disabled()`; `disable`, `enable`, `is_disabled`.
  `query5` and `query6`. `Runner::add_sub_state(parent, initial)` adds a state that exists
  only while its parent state is in `parent`, with its own `on_enter` and `on_exit` systems.
  A UI screen owned by an entity takes its nodes with it through an `on_remove` hook (see
  the README).
- `ebegine::ui` reads templates written in bevy_hui's markup and builds them into a `Tree`,
  so a Bevy game's `.html` UI files move over unchanged. `Template::parse` reads
  `<template>`, `<property name>` defaults, `node`, `text`, `button`, `image` and `slot`
  elements, comments and entities, and reports mistakes with their line. `Templates` keeps
  templates as components by name, plus the fonts and pictures `font` and `src` name by
  path. `build` / `build_named` turn bevy_hui's style attributes (two-value sides are
  horizontal then vertical, as in bevy_hui), `hover:`/`pressed:`/`active:` looks,
  `border_radius`, box and text shadows, `outline`, `delay`/`ease`, `display`, `pickable`
  and `{property}` substitution into layout styles, paints and text styles. A component's
  style attributes style its top node, the rest give it properties, and its children go
  where its `<slot/>` is. The `Built` it returns gives `id`s, `tag:` attributes,
  `spawned()` for `on_spawn`, `actions(events)` for `on_press`/`on_enter`/`on_exit`/
  `on_change`, `image_color` and `skin` for bevy_smud skins, and `set` / `set_on` to change
  a property and rebuild only the nodes that use it. `parse_color`, `parse_val`,
  `parse_edges`, `parse_seconds` and `parse_vec2` are public; `Style::set_property` is too.
- `ui::Tree` animates and transforms nodes as bevy_hui and bevy_ui games do.
  `Tree::animate(node, Prop, seconds, ease, delay)` moves opacity, offset, scale, rotation,
  background or text colour along any `Ease` after a delay, from where the property is when
  it starts (`fade_to` and `slide_to` are two of them); `set_reduce_motion` makes them jump.
  Scales, turns and offsets carry a node's children with it, the pointer finds nodes where
  they are drawn, and `drawn_rect` says where that is. `set_transition` gives a node
  bevy_hui's `delay` and `ease` for its hovered and held colours, `set_state_scale` a
  hovered and a held scale, `set_image_states` hovered and held tints of its picture.
  `Paint` gains `with_shadow` (`BoxShadow` with offset, blur, spread and a hovered colour),
  `with_outline`, `rounded_percent` and `skinned`: a node drawn by a draw2d shape program
  with parameters of its own, as bevy_smud's skins are. `Tree::image_named` shows a frame of
  a `PackedAtlas`. `Draw2d::transform` and `set_transform` give the matrix a camera sets.

- Outlines and soft shadows of text drawn from the distance fields of its glyphs, one quad
  a glyph for the fill and outline and one for the shadow, where `Ui::text_outlined` drew
  nine copies. `text::TextDecor` (`outlined`, `shadowed` with a softness) and
  `Font::draw_decorated`, `Font::field_quads` (always fields), `Draw2d::field_rect_outlined`,
  `Ui::text_decorated`, the tree's `TextStyle::with_outline` and `with_shadow` (bevy_ui's
  `TextShadow`), and the world's `Text2d::with_outline` and `with_soft_shadow`. Widths reach
  an eighth of the text's size, the room a field has round each glyph.

- `ebegine::particles2d`: particles of a 2D world as bevy_enoki makes them. An `Effect2d`
  is enoki's `Particle2dEffect` field for field, so `.particle.ron` files read unchanged
  (`Effect2d::from_ron`), with Bevy's easing names on curve points; an `Emitter2d` spawns
  on the effect's rate within its point or circle, moves particles by enoki's rules
  (damping and acceleration scaled by progress, gravity, attractors, relative
  positioning), follows the scale and colour curves, and stops after one spawning when
  `once`. Particles draw as sprites of a `Scene2d` in a `Look2d`: plain squares, a
  texture, a sprite sheet played over each life, or a material of the game's own, which
  reads the fraction of its life in `custom.x` and its whole life in `custom.y`.
  `TextureId::white` and `MaterialId::plain` name the two things every scene has first.

- A project's own sources may put its name before their paths, as code that uses it does:
  `use imgui::sys;` inside imgui, `use app;` and then `app::seven()` in app's root. So
  `ebe test --doc` builds the examples of packages such as box3d and imgui, whose sources
  say so (their examples build and pass now). A package of the workspace with the same
  name, such as a dependency, keeps it. `box3d::World::dump_shape_bounds` is gone: Box3D
  declares the function and defines it nowhere.

- `ebe test` fails a passing test that leaves memory allocated that nothing refers to, and
  shows where the memory was allocated. `--leaks warn` lets it pass with a warning,
  `--leaks off` does not look, and `#[test(allow_leaks = "reason")]` allows it for one test.
  JSON output gives `leaked` per test and in the totals. A core test that leaked was fixed,
  and wgpu's device error sink, which only the C library refers to, is marked with
  `keep_reachable`; the tests of core, `tests/lang`, the engine and the vendored packages
  leak nothing else.

- Leak reports: when `main` returns in a development build, blocks still allocated that
  no static, stack, thread-local value or reachable block refers to are reported, grouped
  by the functions they were allocated from, without changing the exit code (`EBE_LEAKS=0`
  leaves it out). `core::leak_checkpoint`, `leaks_since`, `report_leaks_since`,
  `report_leaks` and `keep_reachable` do the same from code. Allocation stacks are 12 frames
  deep, so they reach user code past formatting, and `_Eglue_` symbols in backtraces are
  shown by their short names.

- Development builds allocate through a debug allocator. A block freed twice or resized
  after freeing, a free of memory it did not hand out, writing past the end of a block and
  writing to a freed block (found when it leaves a 32 MiB quarantine) stop the program with
  a report that shows the stacks the block was allocated and freed from. Fresh memory is
  filled with 0xA5 and freed memory with 0xDD, and a resized block always moves.
  `EBE_ALLOC=system` turns it off; `EBE_ALLOC_BREAK=<n>` stops at allocation `n` with a
  breakpoint trap. Release builds are unchanged.

- A build with nothing changed is answered from the memo of the last build in a daemon
  that has the project in memory too, not only after a restart, so it no longer plans the
  link again: 12.9 to 9.4 ms on a 233 thousand line project, 6.7 to 5.8 ms for `hello`.

- `#[deprecated]` and `#[deprecated("note")]` on functions, types, traits, constants and
  statics: every use in a function body or a static's value outside deprecated code is a
  warning (code `deprecated`, struck through in editors), and `ebe doc` marks the item in
  HTML, Markdown and JSON. Uses only in signatures are not reported yet.

- `ebe doctor` checks the tools builds call (C compiler, linker, pkg-config, git, cargo,
  clang, zig, Emscripten, a debugger), the daemon and `EBE_HOME`, tells a missing tool
  from one that is there but does not run, and says what each is needed for.
  `--format json` gives the same as one object. On macOS the linker and the debugger are
  Xcode's, as `xcrun` finds them, not whatever comes first on the `PATH`.

- A panic in a development build prints a backtrace by default; `EBE_BACKTRACE=0` turns
  it off, and `EBE_BACKTRACE=1` still turns it on in `--release` builds.
  `core::capture_stack(out, skip)` records the return addresses of the calls on the stack
  by following frame pointers, within the thread's stack (macOS and Linux), and the new
  built-in `frame_address()` gives the frame pointer of the function it is written in.

- `#[must_use]` and `#[must_use("why")]` on functions, structs and enums: a call whose
  result is left unused, or an unused value of the type, is warned about, with the reason.
  `Result` is `#[must_use]`, with the same warning as before.

- `#[inline]` and `#[inline(never)]` on functions: hints for LLVM release builds
  (`inlinehint`, `noinline`). Cranelift does not inline and accepts them without effect.

- All memory Ebe code allocates goes through `core::alloc_bytes`, `alloc_zeroed_bytes`,
  `grow_bytes` and `dealloc_bytes`, which take a size and an alignment; `alloc`, `grow` and
  `dealloc` are typed wrappers of them. Alignments above 16 bytes are honoured (they were
  silently not), and reflection and thread-local values no longer call the C allocator
  themselves. A test keeps `core/` from calling `malloc` or `free` elsewhere.

- Compile times measured again (`benchmarks/results/2026-12-04-apple-m5-max.md`) and
  `docs/benchmarks.md` refreshed. `ebe-bench` gains `ebe-cranelift-nodebug`
  (`EBE_DEBUG_INFO=0`) and sets each Ebe build against the cargo build with the same debug
  information; runs before compared Ebe with debug information against cargo without.
  Small projects got slower from nothing since 2026-11-28 (a cold `hello` build 134 to
  166 ms) while large ones got faster.

- Cleanup after the tools work. `examples/yarn-village` takes its own messages from an i18n
  table, in English or Polish. `gltf::Image` keeps the `uri` of a picture that is a file, so
  a document read and written again still points at it, and data URIs are decoded; `Writer`
  gives textures of files one repeating sampler. `ufbx` leaves out meshes with no
  triangles, reports a skin cluster tied to no node, and weighs vertices a skin leaves out
  fully to the first joint. `imgui::Workspaces::submit` submits the shown dock space first,
  so its flags (the central node left clear for the game) hold whichever one is shown.
  `ebe test --doc` copies a folder afresh each run where it cannot link it. Every hand-written
  public item of the packages on the website now has documentation.

- `vendor/imgui` is now Dear ImGui 1.93.1 from its docking branch (dear_bindings 0.29
  `-docking`), with `docking.ebe`: `enable_docking`, `dock_space`,
  `dock_space_over_viewport`, `set_next_window_dock_id`, `dock_central_rect`, `DockLayout`
  (a dock space split and filled by the program, through ImGui's dock builder in the shim)
  and `Workspaces` (several arrangements over the window, one shown, the others kept alive,
  each laid out once or after `reset`). The binding generator now declares C function
  pointers that take structs by value (the docking branch's `ImGuiPlatformIO`).
  `vendor/ebegine_imgui` gained `Imgui::dock_view` (the central node in frame pixels) and
  `layout`/`load_layout`/`save_layout`/`load_layout_file`, read before the next frame.
  `examples/ebegine-tools --docked [--layout file]` docks its panel and a list of the balls
  round the world.
- `vendor/phosphor`: Phosphor Icons 2.1 (Regular) as a font for Dear ImGui, a `str`
  constant for each of its 1530 icons under egui-phosphor's names, and `add_to` merging it
  into the font before it so icons go in any label. `vendor/imgui` gained
  `FontAtlas::add_font_from_bytes`/`merge_font_from_bytes` (for `include_bytes`),
  `add_font_default_sized` (the scalable default font with a size, which fonts merged into
  it need for glyph widths and offsets) and `Font::has_glyph`. `examples/ebegine-tools`
  puts icons on its buttons.
- `vendor/ufbx`: FBX (and OBJ) files read with ufbx 0.23.1. `Scene::load` (converted to Y up
  and metres, or as written; `LoadOptions::rig` without vertices), the node tree with
  pivots and rotation orders resolved, `Scene::evaluate`/`pose` at any time of a stack, and
  `Scene::to_document`: the scene as a `gltf::Document` (triangles per material, skins with
  four weights a vertex, PBR materials, textures, stacks baked into keys), which
  `Document::to_glb` writes. `examples/fbx-convert`. `gltf::Writer::image` writes an image
  without bytes as the file it names.

- `vendor/texenc`: textures for the GPU made by tools. BC7 through Basis Universal 2.5's
  bc7f encoder (five qualities, and its BC7 decoder), BC4 and BC5 in Ebe, mip chains
  (`MipKind::Linear`, `Srgb` in linear light, `Normal` renormalized, `Coverage` keeping what
  passes an alpha test), KTX2 files with a data format descriptor and Zstandard
  supercompression (`ktx2_of`, `encode_ktx2` with `Options::color`/`data`/`normal`), and PNG
  files in Ebe (`png_of`). Links beside vendor/basisu. `examples/texture-bake`.

- `gltf::Writer`: `.glb` files built from the package's own types: meshes with every
  attribute and morph targets, materials with the `KHR_materials_*` layers and
  `KHR_texture_transform` (an emissive brighter than 1 split into a colour and
  `KHR_materials_emissive_strength`), embedded or file images (KTX2 too), samplers, nodes,
  skins, animations and scenes; extras and extensions as JSON text on any part.
  `Document::to_glb` writes a document read, `glb_parts`/`glb_of` take a file apart and put
  it back. `Material::new`, `Primitive::new`, `Mesh::new`, `Node::new`, `TextureRef::of`,
  `Sampler::repeat`.

- `core::os::usage()` (memory held now and at most, user and system processor time) and
  `core::os::machine()` (system name and version, processor, physical and logical cores,
  memory), for benchmark reports; macOS, Linux and Windows.

- ebegine input: contexts for actions (`ActionMap::in_context`, `PlayerInput::enable`,
  `disable`, `switch_to`, `suspend`, `resume`; saved maps without them still load), keys F13
  to F24 (a Steam Deck's back grips under Steam's desktop layout), a pad's gyroscope,
  accelerometer and touchpad fingers in `PadSnapshot` (`gyro`, `accel`, `touches`,
  `touch`, `at_rest`), `on_steam_deck()`, `is_steam_virtual` and `pad_kind_on`, which takes
  Steam Input's virtual pad on a Deck for the Deck's controls.
- `ebegine::anim::morph_cycle`: weights for morph targets played in turn, each faded into
  the next, there and back or round.

- `vendor/ebegine_cloth`: cloth simulation on ebegine, based on bevy_silk.
  `Cloth` welds a mesh's seams, makes sticks of its edges (`Sticks::Quads`/`Triangles`,
  `StickMode::Fixed`/`Spring`), pins vertices to its place, to targets or to a skinned pose
  (`ClothSkin`) with soft weights (`pins_from_colors`), steps at a fixed rate with pins
  moved across the steps, snaps when a pin jumps, settles before its first frame and keeps
  out of tapered `ClothCapsule`s. `ClothShape`/`ClothMesh` draw it with smooth normals,
  tangents and a lining. Tests in tests/ebegine_extras, `examples/ebegine-cloth`.

- See-through ebegine kinds made `KindDesc::reading_depth` read how far the solid things
  behind them are (`depth_behind(in)`, `solid_distance(in.pixel)`, `view_distance(p)` in
  WGSL): a view that draws one keeps its prepass depth, on the High tier; elsewhere the
  functions say it is not known. `Material::reads_depth`.

- ebegine lays a game's own WGSL over the sky (`Renderer::set_sky_layer`, module
  `sky_layer`): drawn after the sky in the same pass, where nothing solid is, before
  what is see-through, premultiplied. `Renderer::set_clouds` with `CloudSettings` is the
  built-in layer: a 2.5D cloud deck raymarched between two heights with light taps,
  powder and three octaves of multiple scattering, stars turning about the pole, the
  moon's glow and a night-sky floor; `CloudSettings::cover_at` is the same coverage
  field on the CPU, for cloud shadows.

- `ebegine::post::FullscreenPass` draws a game's WGSL fragment shader over a whole
  target, with values of its own per draw (up to 16 a frame), pictures, depths and
  loaded textures as inputs, and `Laid::{Replace, Add, Over, Alpha}`. `GodRays` adds
  screen-space shafts from the sun or the moon through gaps against the sky (mask at
  half size, a 48-tap march towards the light, added to the light), and `Backdrop` blurs
  (24 golden-angle taps), drains and darkens the light behind a panel and dims the rest.

- ebegine particles take the modifiers of a GPU effects library on the CPU: `Ring` shape,
  `offset`, `scatter`, `jitter`, `lift`, `swirl` (tangent speed), `pull` and `whirl`
  (radial and tangent acceleration), `wander`, kill spheres (`kill_within`,
  `kill_beyond`), still particles (`moves: false`), size envelopes (`Growth::Envelope`),
  quads along the velocity with `stretch` and `width` (`Facing::Velocity`), and colour
  `Gradient`s brighter than 1. `Emitter` gets `tint`, `burst_over`, `emit`, `velocity`
  and `age`. `Trail` keeps a ribbon of where something was, drawn with
  `Particles::add_trail`; `Particles::add_strip` draws a bolt or beam through points.
  `QuadBatch::quad_with` gives each corner its own colour and data.

- `examples/netcode-world` now plays on `netcode_world`: a host and two clients in one
  process (`local`), alone with no socket (`solo`), or a keyed host and clients over UDP
  (`host`, `join <address|lan>`). `fight` runs a host and a client in two processes, finds
  the game by discovery and checks that hits judged at the client's view tick land; the
  `examples` Cargo test runs it.

- Lag compensation: `netcode::History<S>` keeps a thing's states on the last ticks, and
  `netcode::rewind_tick` reads the 16-bit tick a client showed when it acted near the
  server's tick, capped and never in the future. `netcode_world::ViewHistory<T>` records a
  component of every entity each tick, and `NetClient::view_tick` is what a client sends
  with its input.

- `vendor/netcode` keys servers and finds games on the local network.
  `Config::with_passphrase` makes a server take only clients that prove they have its key
  by answering a challenge with an HMAC-SHA256 (a wrong key ends in
  `DisconnectReason::Unauthorized`); `Server::silent_for` tells how long a client has been
  quiet. A `Responder` answers a `Browser`'s queries, broadcast to every network the
  machine is on, with what the game says about itself (`LobbyInfo` as JSON, with a session
  from `new_session_id` and the players away). `core::net::UdpSocket::bind_shared` binds a
  port other sockets may bind too (`SO_REUSEADDR` and `SO_REUSEPORT`), so several games on
  one machine each answer.

- `examples/ebegine-swarm`: a sprite benchmark with 5,000 actors steered
  through a grid at 64 steps a second (walk bob and hit flash in their material's vertex
  stage, y-sorted), 2,000 projectiles, 300 additive lights and damage numbers, timed per part
  of the frame and per GPU pass (`--frames N`, `--headless`, `--size`, `--scale`, `--samples`;
  in a browser from the page's address). Measured on 2026-12-04: macOS (Apple silicon) 1080p
  4x MSAA headless 97 fps with Cranelift (CPU 5.2 ms a frame), 102 fps with LLVM (CPU 2.9 ms);
  Chrome WebGPU at 720p holds 60 fps (CPU 4-5 ms, GPU 1.5-5 ms); Linux on an Intel HD 530
  59 fps at 1080p with a render scale of 0.67 and no MSAA, CPU and GPU one after the other.
- `ebegine::sprite::Scene2d` makes its glyphs' material with the scene: in a browser a
  pipeline made in the middle of a frame cost that frame its canvas.

- `ebegine::sprite::WorldTarget` draws the world at a fraction of the window's size (render
  scale 0.25 to 1) with 1 or 4 samples a pixel, resolved into a picture that `cover` stretches
  over the window in the screen's scene, under an interface drawn at full size.

- `ebegine::sprite::Scene2d::add_text` puts text in a 2D world as sprites of glyphs, upright in
  a view with `y` up: `Text2d` gives its place, depth, size in units, colour, anchor, turn and
  a shadow drawn under it; glyphs are of the size the text is seen at, or distance fields.
  `ebegine::text::Font::glyph_quads` and `Font::page` give laid-out glyphs to any renderer.

- `ebegine::sprite::Shape2d` and `Mesh2d`: triangles of a 2D world drawn among the sprites in
  depth order, placed like a sprite and in the same materials (a `vs_mesh` stage reaches the
  same `vertex2d`): `rect`, `disc`, mitred `ribbon`s for line renderers, trails, chains and
  beams, copied each frame with `Scene2d::add_shape` or kept on the GPU with `add_mesh`.

- `ebegine::sprite` draws thousands of sprites in a 2D world as instances: a `Scene2d` takes
  `Sprite`s (place, depth, turn, scale, size, anchor, part of a texture, mirroring, linear
  colour, a `u32` tag and four numbers of its own), orders them by depth, groups each depth by
  material and texture into one draw call (or by height with `set_y_sort`), and sends 96 bytes
  a sprite. `View2d` is a view with `y` up and a fixed height (Bevy's 2D camera) or the
  target's pixels with `y` down. Materials are WGSL modules with `vertex2d` (move corners:
  walk tilt, idle bob) and/or `fragment2d`, parameters and textures (2D arrays too) of their
  own per material, and any blend, custom ones included.

- `ebegine::kit::Store` keeps settings and progress between runs as bevy_pkv does: each
  `#[reflect]` value under a key in a JSON file of its own, in the program's settings
  directory (`core::app::project_dirs`) or the browser's storage. `save` writes atomically
  and only when the JSON changed, `load` / `load_or_default` read with `#[default]` fields
  filled in (a damaged file reads as absent), and `flush` hands the files to the browser.

- `vendor/i18n` reads translations from CSV tables as bevy_mev_i18n does (a key column, a
  column per language code, other columns ignored, cells trimmed, empty cells absent):
  `Catalog::from_csv` and `merge_csv` for layered tables, a `Translator` whose `t`, `t_args`
  (`{name}` slots) and `t_n` (CLDR plural forms: Polish, Russian and Ukrainian have three)
  fall back to the first language and then to the key, `Translator::missing` for
  translators, and `Translator::for_system` picking the system's or browser's language.

- `ebegine::kit::PackedAtlas` reads atlases packed with pictures of any size, found by name,
  as `rpack` (bevy_rpack) writes them in `name.rpack.json`: `source(key)` and `uv(key)`,
  `index_of` for hot loops, and `add` to build one by hand.

- `ebegine::kit::Ease` has Bevy's whole set of curves: quartic, quintic, circular,
  exponential in and in-out, back in-out, bounce in and in-out, elastic in and in-out,
  smoothstep and smootherstep with their halves, and `Steps(n)`. `Ease::from_name` reads
  Bevy's names (`QuadraticIn`) and snake case as bevy_hui templates write them
  (`cubic_out`).

- `core::math3d` has 2D types beside `Vec2`: `Rot2` (Bevy's: a rotation kept as cosine and
  sine, with `slerp`, `nlerp`, `angle_to`), `Mat2` and `Affine2` (glam's, with
  `from_scale_angle_translation` for placing a sprite) and `Aabb2` (overlaps, intersection,
  circles, transformed bounds).

- `ebegine::gpu::Blend` gains `Max` and `Min` (coverage masks), `Multiply2x`
  (`src·dst + dst·src`, a light map where 0.5 leaves a colour as it is) and
  `Custom(color, alpha)` with `BlendTerm`s of `BlendFactor`s and a `BlendOp`. `Draw2d`
  batches the three new fixed modes; a custom blend needs a pipeline of its own.

- `core::json` reads and writes the attributes `serde` data leans on: `#[default]` and
  `#[default(value)]` on a field and `#[default]` on a struct fill what the text leaves out
  (as `#[serde(default)]` does, the same attribute `core::ron`, `core::toml`, `core::csv`
  and `core::msgpack` read), `#[json(skip)]`, `#[json(alias = "old")]` for names a type
  used to have, and `#[json(rename_all = "camelCase")]` on a struct (its fields) or an enum
  (its variants). A missing field is now reported as `missing field `x` of `T``.

- `vendor/netcode_world` replicates a `vendor/world` World over `vendor/netcode`. A
  `Protocol` numbers the component and message types both sides know (`component`,
  `component_once`, `predict`, `interpolate`, `message`) and gives the netcode protocol id.
  On the server a `Replicate` component says who gets an entity (`Target::All`, `Only`,
  `AllExcept`, `Room`) and who predicts or interpolates it; `NetServer::replicate` sends
  each client what changed since what that client acknowledged, in snapshots packed by
  priority under a datagram budget, with spawns, despawns and removals, and values too
  large for a datagram sent reliably. A `NetClient` mirrors the server's entities in its
  own world (`Replicated`), changes the `Entity` values inside components and messages to
  its own, rolls predicted components back when the server disagrees
  (`take_rollback`, `record`) and blends interpolated ones in the past (`interpolate`).
  Messages are values in the receiving world (`FromClient<T>` on the server), and a
  listen-server's player is a host client sharing the server's world (`add_host`, `HOST`).
  `World::changed_tick` and `World::added_tick` read change ticks by type number.
  `examples/netcode-world` plays an arena with a host, two clients and wolves.
  `netcode::NullTransport` lets a game played alone run its server with no socket.

- `vendor/mcp` lets agents drive a running program over the Model Context Protocol. An
  `Mcp<C>` registry of tools and resources is served over the streamable HTTP transport
  (protocol versions 2025-06-18, 2025-03-26 and 2024-11-05, sessions, batches, loopback
  only and other origins refused) from a thread of its own, and `Mcp::drain` runs the calls
  on the program's thread with its state, once a frame; tools answer at once or later
  through a `Reply` (after frames), and an agent log keeps every call. `Tool::of::<T>()`
  makes a tool's JSON Schema from a `#[reflect]` type with its fields' doc comments, and
  `Call::decode` reads the arguments into it. `Json` is a value of any shape, `Client` an
  MCP client, and `Bridge`/`run_bridge` serve a program's endpoint on standard input and
  output, starting the program when nothing answers and keeping its tools for when it is
  not running. Checked against rmcp's client. `examples/mcp-counter` has tools and a bridge.

- `ebegine::audio`'s buses are a graph run on the audio thread (over SDL_mixer groups and
  their post-mix callbacks): the master bus, the four of `Bus`, and buses a game adds
  under any bus (`Mixer::add_bus`), each with a gain, a low-pass filter, a Freeverb
  (`Reverb`, `Freeverb`) and a limiter (`Limiter`, `PeakLimiter`), sends into other buses
  at levels that fade smoothly (`Mixer::set_send`), and pools of so many voices given up
  by `Play::priority` (`Mixer::set_bus_voices`). Sounds, music and streams go on any bus;
  meters read each bus's peak and limiting. Voices in the world can be muffled by distance
  and when behind the listener (`Mixer::muffle`). Bus volumes are now heard at once,
  smoothed over `RAMP_FRAMES`, rather than at the next `update`.

- `ebegine::draw2d` draws an interface's frames and markers by their distance:
  `Draw2d::shape` fills a rectangle with a `Shape` (boxes with a radius per corner,
  ellipses, arcs and rings, slanted panels, pills, chamfers, diamonds, triangles, chevrons,
  stars, polygons, crosses and ticks) in a `ShapeStyle` of a flat or linear `Fill`, a
  stroke inside the edge and a soft edge, in the same batch as the rest. A game's own
  shapes are shape programs (`Draw2d::shape_program`): WGSL `shape_sdf` and `shape_fill`
  functions given per-shape parameters, as bevy_smud's shapes and fills are.

- `ebegine::ui::Tree` is steered without the pointer: `Tree::move_focus` (and the arrows)
  move the focus to the nearest focusable node that way by its laid out box, within the
  modal scope, with sliders and lists taking the steps along them; `Tree::navigate` takes a
  gamepad's `Nav` (`Nav::pads`), with a stick that repeats, choose, back, and the shoulder
  buttons turning the page of the tabs the focus is in (`Tree::turn_page`);
  `Tree::set_hold` makes a node chosen only by holding it, filling as it is held.
  `ebegine::input::PadSnapshot::kind` says what kind of pad it is (`SDL_GetGamepadType`, the
  Steam Deck by its ids), `PadKind::button_name` what its buttons are called ("A", "Cross",
  "ZR") and `PadKind::glyphs` which set of button pictures to show. `Nav` gains `hold` and
  `page`.

- `ebegine::text` gains what a game's interface writes with: kerning (`Font::kerning`, from
  GPOS pair adjustments or the `kern` table; off by default, as raylib lays text out),
  fallback fonts for the characters a font lacks (`Font::add_fallback`, on the same
  baseline), glyphs drawn from distance fields above a size (`Font::set_field`, sharp at any
  size from one set of 64-pixel glyphs, drawn by the new `Draw2d::field_rect`), and rich
  text: `Span`s of their own size, colour and family laid out on shared baselines and
  wrapped by `text::lay_out`, made from `[color=#ffcc00]tagged[/color]` text by
  `text::markup`, and drawn by `Font::draw_laid`, `Ui::rich_text` and `Tree::rich_label`.

- `ebegine::ui::Tree` is a retained UI on `ebegine::layout`, as Bevy's UI is retained: nodes
  with a `Paint` per state (fading between normal, hovered and held, and selected or
  disabled), text measured by its font (`Font::measurer` keeps a copy that needs no GPU),
  pictures, and builders for buttons, checkboxes, sliders, text fields, scroll views (wheel
  and a draggable scroll bar), lists and tabs in the looks of a `Theme`. `Tree::update`
  works them with the pointer, the keys and the wheel and reports `UiEvent`s (`Clicked`,
  `Changed`, `Submitted`, `EditStarted` for showing an on-screen keyboard, `DragStarted`,
  `Dropped(slot)`, `Cancelled`); Tab moves the focus, modal scopes keep the pointer and the
  focus in a dialog, draggable nodes drop on drop targets, tooltips show where the pointer
  rests, and `fade_to`/`slide_to` tween a node. `examples/ebegine-widgets` is an inventory,
  settings and a journal built with it.

- `ebegine::layout` lays out a retained tree of UI nodes by flexbox and CSS grid as Bevy's
  UI does (taffy's rules, checked against taffy 0.14 on 79 trees by a small Rust program in
  `tests/layout_oracle`): a `Style` with CSS's properties and defaults (`Style::css` reads
  CSS-like text), sizes in px, percentages and viewport units, grid tracks with `fr`,
  `minmax` and `repeat`, line and span placement, absolute insets, roots placed in the
  viewport as Bevy places them, edges rounded to whole pixels, `Measure` closures for text,
  then clipping by `Overflow`, scrolling, paint order by `z_index`/`global_z_index` and
  picking. No GPU: tools and servers lay out the same.

- `vendor/yarn` runs Yarn Spinner dialogues: a machine in Ebe for programs compiled ahead
  of time by Yarn Spinner's own compiler (a small `yarn-compile` program over the
  `yarnspinner` crate writes them as JSON), so `.yarn` files run unchanged. `Project` with
  translations by line id, `Dialogue` with `set_node`, `advance` returning `Event`s,
  `select_option` (options whose condition failed offered as unavailable), variables in a
  `#[reflect]` `MemoryStorage` or the game's own `Storage`, the standard functions plus the
  game's, commands split as Yarn Spinner splits them, and markup with `character`,
  `select`, `plural` and `ordinal` (CLDR plural rules for English, Polish, Russian and
  more) and `nomarkup`. `examples/yarn-village` plays a dialogue in the terminal.

- `vendor/lua` is Lua 5.4.8 built from source, sandboxed (no files, operating system,
  modules or debug library; `load` takes text only; `math.random` and string hashes
  seeded, so runs repeat), with a layer that keeps Lua's errors out of Ebe's frames: every
  registered closure is called through one C dispatcher that raises the error it returns
  once its frame has returned, and what can run a metamethod runs protected. `State`,
  `Value`, `Table`, `Function`, `Lua::register("World.rand", doc, f)` with a `Call` for
  the arguments, kinds of handles with methods, getters and setters
  (`location:set_known()`, `location.st = 5`), `Data` for saves, `to_lua`/`from_lua` for
  `#[reflect]` values, an instruction limit, and LuaLS definitions of what is registered.
  `examples/lua-quest` runs a quest with it.

- `ebegine::anim` is skeletal animation without a GPU, for games, tools and dedicated
  servers: a `Skeleton` apart from any model, `Clip`s of keys relative to each bone's
  parent (from glTF, from frames in the model's space, or retargeted to another skeleton by
  bone names), root motion taken out of a clip, `Pose`s sampled relative to the parents and
  placed in the model's space once, `BoneMask`s, and an `Animator` with layers that fade in
  and out through a mask, blended or added. `SkinBinding` bends a part skinned to another
  skeleton (a helmet, boots) by the bones of the same names (`Model::draw_bound`).
  `ebegine::render` names the same types. Changed: clips are sampled in seconds, not
  frames; `Pose::new` takes a `Skeleton` (`model.pose()`), `Clip::from_model(&m)` is
  `m.clips()`, `pose.skin(&m, list)` is `m.skin(&pose, list)`, `Clip::new` of frames is
  `Clip::from_frames`, and `CLIP_FPS` and `Animator::fps` are gone.
- `ebegine::kit` has more inverse kinematics, after `bevy_mev_ik`: `soft_reach` (a limb
  straightens without popping), `bend_pole`, `swing_two_bone` (keeps a clip's twist),
  `arc`, `partial`, `limited_arc`, `look_angles` within `LookLimits` and `look_rotation`, a
  critically damped `Spring` and `approach`. `Pose::two_bone_ik_soft` and `Pose::look_at` use
  them.
- A material kind's textures can be other shapes than 2D images: `KindDesc::with_slot`
  makes one a stack of layers (a terrain's), a block, a cube or an array of cubes, and
  `KindDesc::with_loaded_slot` one read with `textureLoad` alone (floats not filtered, or
  whole numbers) on the High tier. A slot a material leaves empty reads white of its shape,
  or zeros.
- A lit material kind can light its surface its own way: made `KindDesc::with_light`, its
  `fn light(s, l, v, radiance)` is what the sun and the lamps give on both tiers. The scene
  module has `standard_light`, `highlight_light`, `wrapped_light` (skin: light wrapping past
  the edge by `Surface.subsurface`, thin parts glowing from behind) and `strand_light`
  (hair: Kajiya and Kay with two moved highlights) to build one from.
- `DrawList::draw_crowd` draws copies of one mesh without an instance each (grass,
  pebbles) in every pass of a view: shadow maps, prepass and colours. A `Crowd` says how
  many, or reads the count from a buffer a game's compute pass wrote (`Crowd::indirect`,
  `crowd_args`), and the box they stay in; the kind's `fn displace` places each copy by
  the new `Vertex.copy`. Kinds made `KindDesc::in_crowds` compile those shaders up front.
- `vendor/box3d` has the move-and-slide half of character movement: `solve_planes`
  (Box3D's `b3SolvePlanes`) over `CollisionPlane`s made from what `collide_mover` found,
  `clip_vector` (`b3ClipVector`), and a `HullCache` that makes each cylinder hull once.
  Shape and mover casts are tested against kinematic capsules, for stepping onto moving
  platforms.
- `vendor/world` is a small entity store after Bevy's ECS, in Ebe: entities with
  generations, a sparse-set table for each component type, `query` to `query4` with
  `with`/`without`/`matching` filters, `Mut` access that marks changes, resources, messages
  read through cursors, and deferred inserts, removals and despawns. Systems are closures
  over the world: a `Schedule` orders them by sets, `before`, `after` and `chain` and runs
  them when their conditions (`in_state`, `resource_exists`, `on_message`, ...) say yes,
  and a `Runner` runs Bevy's stages each frame with a fixed-rate clock and states with
  `on_enter` and `on_exit` systems. Components carry change ticks, so a system can ask
  for what changed or was added since it last ran (`changed::<C>()`, `added::<C>()`,
  `Mut::is_changed`) and read which entities lost a component; `ChildOf`/`Children` make
  a hierarchy that despawns with its root, and `propagate` carries transforms down it.
  `register::<T>()` lets a world reach `#[reflect]` components and resources by
  description, by type number or name, and `save`/`load` write and read entities as
  MessagePack, giving loaded entities new numbers and mapping every `Entity` inside their
  components (`map_entities`). `vendor/world_imgui` is a Dear ImGui inspector over a world:
  the entity tree, and each component as an editor that marks it changed
  (`examples/world-inspector`).
- `ebe bundle` makes an `AppDir` for each program on Linux and packs it into an AppImage
  when `appimagetool` is installed, and says which glibc the programs need at least. On
  Windows it zips the directory it makes as well.
- `core::net::interfaces()` lists the machine's network interfaces with their addresses,
  netmasks, broadcast addresses and flags (`getifaddrs`, or `GetAdaptersAddresses` on
  Windows). `core::env::locale()` is the user's language as a tag such as `pl-PL`, and
  `core::trim_heap()` gives memory freed in bulk back to the system (`malloc_trim` and its
  relatives).
- `core::compress` compresses too: `deflate(data, level)`, `zlib_compress` and
  `gzip_compress`, with zlib's levels and about zlib's sizes. `core::zip::Writer` writes zip
  archives (stored or deflated entries, the same bytes for the same entries) and
  `core::zip::xor` hides or uncovers one behind a key; ebegine's `Source::add_pak_xor` opens
  paks hidden that way, as `bevy_archive_reader` writes them with `obfuscate`.
- `core::msgpack` writes and reads `#[reflect]` values as MessagePack, byte for byte as
  Rust's `rmp-serde` does: structs as arrays (`to_vec`) or maps (`to_vec_named`), fields at
  the end of a struct defaulted when older data lacks them, unknown ones skipped, and
  `#[msgpack(rename, rename_all, skip, skip_empty, transparent)]`. `msgpack::Value` and
  `msgpack::Reader` read any MessagePack.
- `vendor/zstd` is Zstandard 1.5.7 built from source: `compress` and `decompress` of whole
  buffers (always with a limit), `Compressor` and `Decompressor` that keep their context, an
  `Encoder` for streams, and `content_size`. Frames read and write as the `zstd` command's
  do. `examples/squash` compresses files with it.
- `core::rand::ChaCha` draws the same numbers as Rust's `rand` 0.9 for the same seed:
  ChaCha with 8, 12 (`StdRng`) or 20 rounds, seeded as `seed_from_u64`, with `rand`'s
  algorithms for integer and float ranges, booleans, choices and shuffles. Its tests are
  generated from `rand` itself (`tests/rand_vectors`).
- `core::csv` reads and writes CSV as Rust's `csv` crate does: a `Reader` of records with
  headers, delimiters, quotes, trimming, comments and flexible lengths, a `Writer` that
  quotes only where needed, and records read into and written from `#[reflect]` structs by
  column name (`from_str::<T>`, `to_string(rows)`, `#[csv(rename, rename_all, skip)]`).
- `core::toml` reads and writes TOML 1.1 for `#[reflect]` types, as Rust's `toml` crate does
  for `serde` types, with `#[toml(..)]` for `serde`'s rename, rename_all, skip, flatten,
  deny_unknown_fields, transparent, tag and untagged, and as a tree of `toml::Value`s.
  `toml::Style` says how written text is laid out (headers, inline tables, arrays one
  element to a line). `reflect::recase(name, case)` renames as `serde`'s `rename_all` does.
- `type_id::<T>()` is a `u64` naming any type, the same in every build and different for
  every type, for tables keyed by type; `type_name::<T>()` is the type's text with its
  packages. Both are decided for each type a generic function is compiled for.
  `TypeInfo.id` equals `type_id`, and is now made from a key that names the root package
  and `core` too, so the ids of root-package and `core` types changed.
- `vendor/wgpu` is WebGPU for the desktop and the browser under one API shaped like Rust's
  wgpu: wgpu itself through wgpu-native, built from its Rust source, and the browser's own
  WebGPU through Dawn's emdawnwebgpu. `vendor/wgpu_sdl3` makes a surface of an SDL window.
- `vendor/ebegine` is a game engine on wgpu and SDL3 for the desktop and for browsers with
  WebGPU: a frame loop, input and actions, a mixer, assets, 2D drawing, text, a game UI,
  gizmos, a renderer of lit meshes (kinds of material in WGSL, a sun with shadows in
  slices, point lights with shadows to every side, sky, fog, light from an environment,
  instances, skinned models, particles) and post-processing. `vendor/ebegine_imgui` and
  `vendor/ebegine_box3d` put Dear ImGui and Box3D's debug drawing on it. Ten examples
  (`examples/ebegine-*`), among them the torches and the sled race of the raylib examples;
  docs/ebegine.md says what replaces what for a game that moves to it.
- `ebegine::gpu` says what tier a device is on (`Tier::Baseline`, `High`, `Ultra`; `Caps`;
  `Gpu::supports(format, use)`) and has what the High tier adds to its portable profile:
  compute pipelines and passes, storage buffers and storage textures, textures bound
  without a sampler, 3D textures and arrays of cubes, views of some levels or layers of a
  texture, draws whose numbers come from a buffer, indexed draws from a base vertex, depth
  that a pass tests and reads at once, buffers of several uses, and the BC, ETC2 and ASTC
  formats where the GPU has them. `AppDesc.max_tier` or `EBEGINE_TIER` holds a device down.
- `Renderer::render_view` draws a whole lit view in one call (the light, the shadow maps,
  the solid things, the sky, the see-through things) into targets a `FrameGraph` keeps for
  each `ViewId`, every pass named and timed; `SceneSettings` says how and `SceneTargets`
  is what it drew into. `Renderer::draw_shadows_in` does the shadow maps alone that way.
  `FrameGraph::history` keeps a target with what the frame before drew into it, and
  `FrameGraph::compute_pass` names and times compute passes. A shader's `view` is twice
  the size: where the camera was a frame ago, the matrices without the frame's jitter,
  which way depth runs, and the frame's number.
- On the High tier `Renderer::render_view` draws a view of one sample a texel after a
  prepass: depth as a float from 1 at the near plane (`SceneTargets::reversed`,
  `view.depth` in shaders), normals with roughness (`SceneTargets::normal`) and how far
  each texel moved since the frame before (`SceneTargets::motion`), then the colours of
  what is exactly as deep. `DrawList::key` and `Instance::with_key` say which thing a
  draw is of, so that it is known to have moved, bones and all. `SceneSettings::prepass`
  turns it off; the showcase has `--samples 1` and a picture kept of it.
- `ebegine::post::Taa` joins the frames of a view over time on the High tier:
  `SceneSettings::jitter` moves each frame by another part of a pixel
  (`SceneTargets::jitter`, `render::jitter_of`), and `Taa::resolve` mixes it with what it
  remembers, read where each texel was a frame ago (`SceneTargets::motion`, and
  `SceneTargets::clip_before_from_clip` for the sky) and kept within the colours around
  it. `PostSettings::sharpen` is a last pass that sharpens as far as the contrast at each
  texel allows. The showcase on the High tier now starts this way (`--taa`; `--samples 4`
  for four samples a texel), with a picture kept of it.
- `ebegine::render::SpotLight` and `Lighting::spots`: light from a point into a cone, soft
  between an inner and an outer angle. On the High tier the lights at points and the
  spots of a scene are sorted into the clusters of the view they reach (16 across, 9 down,
  24 deep; `build_clusters`, `Clusters`), so that 256 of them light a scene where the
  Baseline tier loops over 16 lights at points and 8 spots; and their shadow maps are
  squares of one atlas (`Shadows::atlas_size`, `spot_size`; `pack_tiles`, `lamps_of`)
  drawn in one pass, `shadow atlas`, for as many lights as it has room for, spots among
  them, where the Baseline tier has a cube of maps for each of 4 lights at points and
  none for spots. `Renderer::lamp_stats` says how many lights lit the scene, how many
  cast no shadow though they asked, and how often a full cluster left one out. A scene of
  few lights is the same picture on both tiers. The showcase has two spots, and on the
  High tier twenty-four small lights along its walls.
- `ebegine::render::EnvironmentFilter` makes an `Environment` of an image of everything
  around by drawing, on every tier: of a cube texture (`of_cube`), of a picture laid out
  flat (`of_panorama`), or of a Radiance picture (`of_hdr`). Each level of the
  environment's cube is the image as a surface of that level's roughness mirrors it (the
  GGX lobe, 64 directions a texel, each read from a level of the image small enough not
  to sparkle), where `Environment::from_faces` halves; and the light a surface that
  scatters gathers is drawn into the level of four texels on a side
  (`Environment::soft_level`), which the scene's shaders read in place of the nine
  coefficients. Nothing is read back, so the image may be one the GPU has just drawn.
  `Environment::levels` says how many levels are for roughness. `decode_hdr` reads a
  Radiance picture (`.hdr`: runs, plain texels, either way up) into an `HdrImage` of
  floats, and `HdrImage::texture` makes half floats of it. The showcase filters its sky.
- `ebegine::render::Probe`, `Renderer::set_probes` and `Renderer::capture_probe`: on the
  High tier a scene has up to 32 places it is mirrored from. A probe is the scene drawn
  from its place to six sides by `render_view` (lit, with the sky and shadows; the lamps'
  atlas once for the six), blurred for rougher surfaces by an `EnvironmentFilter`
  (`EnvironmentFilter::draw_into`) into six layers of one array of cubes, and it stands
  for a box of the scene, the room. A surface in the box mirrors the probe's image in
  place of the environment, read where the mirrored ray leaves the box, so that walls are
  mirrored where they stand; beyond the box the probe gives way over `Probe::fade`, and
  where boxes meet each probe has its part. What the picture itself mirrors
  (`SceneSettings::reflections`) still comes first. A probe is drawn and sent at once,
  outside the frame's passes, and waits for nothing; drawn again, it shows what mirrors
  it. The showcase has one for its hall (`--without probe`, and "look again" in its
  panel).
- `ebegine::render::Atmosphere` and `ebegine::render::SkyMaker`: the sky as air makes
  it, on every tier. An `Atmosphere` is what a planet's air does to light by the
  kilometre (`Atmosphere::earth()`, `with_haze`); a `SkyMaker` draws the sky it gives
  for a sun in some direction into a cube of half floats, after Hillaire (2020): a table
  of how much light gets through the air along every ray, one of the light scattered
  more than once, and a march through the air for each texel. `SkyMaker::environment`
  makes the cube the scene's `Environment` through an `EnvironmentFilter`, so one sky is
  seen, lights the scene and is mirrored in it, and `Atmosphere::sun_below` gives the sun
  as the air leaves it: white from overhead, dim and red when low, gone under the
  horizon. Nothing waits for the GPU, so the sky can be drawn again whenever the sun has
  moved. An environment made `with_sun_disc` has the sun's disc drawn over it where it
  is the sky. The showcase's sky is one (`--without air` for the sky of three colours;
  "the sky that air makes" and "haze" in its panel), and its four pictures are kept
  again.
- `ebegine::post::Meter` and `AutoExposure`: exposure that follows the light, on every
  tier. Each frame `Meter::measure` draws how bright a view's scene is into a picture of
  64 by 36 texels (a pass named `meter`), which comes back from the GPU a few frames
  later without the frame waiting, and gives what to multiply the light by now
  (`PostSettings::exposure`). How bright the scene is taken to be is the mean of that
  picture in stops, without its darker half and its brightest twentieth and with the
  middle counting for more (`AutoExposure::darkest`, `brightest`, `center`), so that
  neither a dark corner nor a lamp in view decides; the exposure brings that to middle
  grey within bounds (`least`, `most`, `compensation`, and `night` for dark scenes left
  dark) and follows it three stops a second towards the light and one towards the dark
  (`to_light`, `to_dark`). `measured_stops`, `wanted_stops` and `followed_stops` are the
  sums on their own. The showcase has it as "exposure follows the light" in its panel
  and as `--follow`.
- `ebegine::post::Focus` and `FocusSettings`: depth of field, on the High tier. Only what
  is as far away as the lens is set to (`FocusSettings::distance`) is sharp; nearer and
  farther a point is drawn as a circle, as wide as a lens of that stop (`stop`, f/2.8 by
  default) before film of that height (`film`, 24 mm) makes it, the lens as long as
  gives the film the view's angle (`post::lens_length`, `post::circle_of`). `Focus::blur`
  works from the depth a prepass leaves in four passes at half size and one at full
  (`focus circles`, `focus gather`, `focus smooth`, `focus`): what is behind the sharp
  distance is gathered apart from what is before it, so that nothing behind bleeds over
  something sharp in front of it and what is before spreads over what is behind. Without
  a prepass (Baseline, or several samples a texel) the light comes back as it is. The
  showcase has it as "only what is looked at is sharp" and `--focus`, focused where the
  camera orbits.
- `ebegine::post::MotionBlur` and `MotionBlurSettings`: motion blur, on the High tier.
  What moves while the shutter is open (`shutter`, half the frame by default) is smeared
  along the way it went, as far as the prepass's motion says and no further than `most`
  (`post::trail_of`); the camera's own turning smears the sky too. `MotionBlur::blur`
  takes three passes (McGuire et al. 2012): the longest trail of each tile of the picture
  (`motion tiles`), of each tile and those around it (`motion tiles around`), and each
  texel gathering along that trail with what is in front over what is behind (`motion
  blur`), so a thing that moves smears over what is behind it and not over what stands
  still in front of it. Without a prepass, or with the shutter shut, the light comes
  back. The showcase has it as "what moves smeared" and `--smear`.
- Temporal upscaling, on the High tier: `TaaSettings::upscaled_to(width, height)` joins
  the frames of a scene drawn smaller into a picture of that size (`taa upscale`). Each
  frame's texels were taken at other places of the bigger picture, as each frame is moved
  by another part of a texel; a texel of the picture takes the nine around it, each for
  how near its place is, and more of this frame the nearer the nearest is.
  `post::scaled_size` is the size to draw at for a scale, and `DynamicScale` finds the
  scale that keeps a frame within its time on the GPU (`FrameGraph::total_ms`), in steps.
  `Focus` and `MotionBlur` take light bigger than the scene's depth and motion. The
  showcase has it as "drawn at" and "within ... ms a frame" in its panel and as
  `--scale 0.5`.
- `ebegine::post::GradingTable`: a colourist's look, as a table of colours each colour
  becomes. `parse_cube` reads the `.cube` files grading tools write (`LUT_3D_SIZE`,
  `DOMAIN_MIN`, `DOMAIN_MAX`), `GradingTable::from_strip` a picture of slices side by side
  as painted over a screenshot, and `Post::set_grading_table` looks the finished picture up
  in it, as much as `PostSettings::graded` says (0 by default, 1 for all of it). On the High
  tier the table, and Tony's tone map, are 3D textures, read with one filtered look-up; the
  Baseline tier keeps them as slices side by side, read from two. The showcase has it as
  "a colourist's look" and `--look`.
- `ebegine::post::LensFlare`: the glints a camera's lens throws back of a bright light,
  on every tier. From the light itself (after John Chapman, 2013): its bright parts at a
  quarter of its size, past `FlareSettings::threshold` (`flare bright`); for each texel,
  ghosts of what lies on the line through the middle and a halo round it, their colours
  parted (`flare ghosts`); smoothed (`flare smooth`); and laid over the light (`flare`).
  `LensFlare::set_dirt` puts dust and smears on the lens, where the glints are brighter
  (the flare only, not the bloom). The showcase has it as "glints of the lens" and
  `--flare`.
- `gltf::Document::from_gltf` reads a `.gltf` whose buffer and images are files beside it,
  from a closure that opens them, and `ebegine::render::Model::open` a model from a `.glb`
  or `.gltf` file. `examples/ebegine-showcase/fetch-assets.sh` fetches the Sponza palace and
  four models of the newer kinds of material from the Khronos glTF sample assets, at a fixed
  commit, into a folder git ignores; the showcase draws Sponza with
  `--scene assets/fetched/Sponza/Sponza.gltf` from a view down its atrium, and keeps a
  picture of it for each tier (`sponza_high_taa`, `sponza_baseline`).
- `ebegine::post::Smaa`: edges smoothed by their shapes, the anti-aliasing for a picture
  whose frames are not joined, on every tier. From the finished picture (after Jimenez et
  al., 2012): where the edges are (`smaa edges`), how far each runs and how it steps at
  its ends, so how much of each texel beside it lies across the line it stands for
  (`smaa weights`), and each texel mixed by that much with the one across (`smaa`). The
  areas are worked out in the shader, where SMAA reads them from tables made ahead of
  time. The showcase has it as "SMAA" and `--smaa`.
- `ebegine::render::Layered` and the kind `layered` (`Renderer::add_layered`): surfaces
  with layers, on every tier. Over what `pbr` draws: a clear coat with its own roughness,
  which mirrors over what is under it and takes from it what it mirrors; sheen, the soft
  light at the edges of cloth (Charlie's distribution, Neubelt's visibility, and what it
  takes from the surface under it); anisotropy, highlights stretched along a way from the
  tangent; and how much a dielectric mirrors, from its index of refraction and
  `KHR_materials_specular`'s strength and colour. The light from all around is mirrored
  by each layer too. Without any layer it draws exactly as `pbr` does. Six textures:
  colour; occlusion, roughness and metalness in one; normals; light given off; the coat,
  its roughness, the sheen's roughness and the specular strength in one; and the way
  highlights stretch or the sheen's colour (`Lobe`). Its texture coordinates are turned
  as `KHR_texture_transform` says. On the High tier its textures and the scene's leave no
  room for baked light (`Renderer::takes_lightmap`), which its materials then go without.
- `gltf::Material` reads the textures of `KHR_materials_clearcoat` and all of
  `KHR_materials_sheen`, `_anisotropy` and `_specular`, and says whether a material has
  any layers (`layered`). `Model` draws such a material with the kind `layered` once a
  renderer has it, packing the file's separate images into the textures it reads (an
  occlusion image apart from roughness and metalness, or the coat's, sheen's and specular
  images, stretched to the biggest); before, as `pbr` without its layers. The showcase
  makes the kind and stands the fetched chair with sheen, lamp of brushed metal and
  coated car paint in its hall with `--gallery assets/fetched`, and keeps a picture of
  them for each tier (`gallery_high_taa`, `gallery_baseline`).
- Light that passes through surfaces, in the kind `layered`: `Layered::with_transmission`
  (glass, water) shows what is behind in place of what the surface would scatter, bent by
  its index of refraction through `with_volume`'s thickness, blurred by its roughness,
  and tinted by its colour and by what the volume keeps of light over a distance;
  `with_diffuse_transmission` lets what a thin surface scatters through to its other side
  (leaves, paper, lampshades); `with_subsurface` carries light round under the surface
  past where it reaches, in its own colour (wrapped lighting: skin, wax). A material made
  `MaterialDesc::with_refraction` is drawn after the other solid things and the sky; on
  the High tier, after a prepass, `render_view` keeps their picture at every size in a
  third layer of the view's pictures for it to read (pass `scene refracting`), and
  elsewhere it shows the surroundings bent. `gltf::Material` reads
  `KHR_materials_transmission`, `_volume` and `_diffuse_transmission`; `Model` packs the
  transmission texture beside the light given off and the thickness beside roughness, and
  makes such materials refract. `Gpu::generate_mips_in`, `draw_texture_in` and
  `prepare_mips` record mip levels and copies between formats into a frame's encoder.
  The showcase's gallery has the fetched transmission test.
- Relief on every tier: `Pbr::with_parallax(depth, shadows)` reads the normal map's alpha
  as a height, 1 at the surface and 0 `depth` below it in the world's units, and moves what
  is seen of the material's textures as the view slants down through it (parallax
  occlusion mapping, the kinds `pbr` and `layered`); with `shadows` the relief shades
  itself from the sun. Texture coordinates are followed across the surface by how they
  change from pixel to pixel, so the relief needs no tangents. Both kinds now read their
  textures with the change of their coordinates across a pixel given. The showcase hall's
  floor has sunk joints with rounded edges.
- Decals: `renderer.decal(gpu, &DecalDesc::new(tint), picture, normal, &sampler)` makes a
  picture (and normal map) that `list.decal(&decal, place)` lays down the box `place`
  makes onto the solid surfaces in it that face up it, changing their colour and the way
  they face before they are lit; `DecalDesc` says how steep a surface may be and how it
  fades at the ends of the box. On the High tier, after a prepass, `render_view` lays them
  in a pass of their own (`scene decals`) into two more layers of the view's pictures,
  which the scene's solid shaders read (`view.frame.z`); elsewhere each is a flat picture
  across the middle of its box. `RenderPass::draw_instances_from` draws instances from a
  first one. The showcase hall has a brass emblem on the floor and soot on the far end
  wall, with a `decals` switch.
- See-through things on every tier: `SceneSettings::transparency` puts a view's
  `Queue::Transparent` things over what is behind them one by one from the farthest
  (`Transparency::Sorted`, as before) or all at once (`Transparency::Weighted`,
  weighted blended order-independent transparency): `render_view` adds them into two
  targets of their own (`scene weighted`) and puts the sums over the picture in a pass
  after (`scene weighted over`), where `Queue::Additive` things are drawn too; with one
  sample a texel, and sorted until the shaders that sum are compiled (`Variant::WEIGHTED`,
  asked of `Renderer::prepare`). `SceneSettings::soft_edges` fades see-through things
  into the solid things that close behind them, in the world's units, on the High tier
  after a prepass. A `Queue::Masked` material drawn with several samples a texel cuts its
  holes by its alpha as coverage (`Variant::COVERAGE`), so that leaves and fences are
  smooth at their edges. `ebegine::gpu::Blend::Sum` adds colour and alpha. The showcase
  has `glass summed` and `soft edges` (`--weighted`, `--soft-edges 0.3`), and compiles
  between frames the shaders a frame asked for.
- Particles on the GPU, on the High tier: `GpuParticles::new(gpu, &mut renderer, &mut
  library, "sparks", settings, 65536, None, true)?` keeps that many particles in a buffer
  that `simulate(gpu, encoder, &mut graph, dt)` moves in a compute pass (`particles
  sparks`) as an `Emitter`'s `ParticleSettings` say, and `draw(&mut list)` draws in one
  draw, a quad for each that its vertex shader places (the kind `gpu_particles`). After
  `collide_with(&scene, &view)` they bounce off what that view's prepass saw, keeping
  `bounce` of their speed. A kind may now read a storage buffer of its materials
  (`KindDesc::with_storage`, `MaterialDesc::with_storage`, binding 28 of its group) on
  the High tier. The showcase has a fountain of sparks on the hall's emblem (`sparks on
  the GPU`, `--sparks`).
- KTX2 textures: `vendor/basisu` reads the KTX2 container in Ebe (`basisu::Ktx2`) and
  transcodes its Basis Universal data (ETC1S, UASTC) with Basis Universal 1.16's
  transcoder to BC7, BC3, BC1, BC4, BC5, ASTC 4×4, ETC2 or RGBA (`Ktx2::transcode`);
  other data is given as stored, Zstandard-decompressed. `ebegine::assets::
  texture_from_ktx2(gpu, label, bytes, srgb)` makes a texture with the file's levels,
  layers and faces, in the best format `Caps` offers (`ktx2_target`); `Source::texture`
  and `Source::image` read `.ktx2` files, and `Model` reads glTF textures of
  `KHR_texture_basisu` (`gltf` takes their `source`, and knows `image/ktx2`).
- Morph targets, on the High tier: `MeshBuilder::morph_target(positions, normals)` adds a
  shape a mesh is moved towards, kept in a storage buffer of its own (`Mesh::morph`,
  `morph_targets()`), and `DrawList::draw_morphed(mesh, material, world, weights)` /
  `draw_morphed_skinned(.., skin, weights)` draw it moved by weights of that drawing's
  own, before the bones bend it. The vertex shader reads the deltas from a pool of the
  renderer's (binding 5 of the instance group) by `vertex_index`. Below High a morphed
  mesh is drawn as built; motion vectors leave the morph out, and tangents are not
  moved. `gltf` reads `Primitive::targets`, `Mesh::weights` and `Path::Weights`
  channels (`Channel::weights`); `Model` builds the targets, draws at
  `Model::mesh_weights`, and gives an animation's with `weights_at(animation, seconds)`
  for `draw_weighted`.
- Culling on the GPU, on the High tier where the device draws indirectly from any first
  instance (`Caps::indirect_first_instance`): with `SceneSettings { gpu_culling: true, .. }`
  `render_view` tests the view's solid, unordered, unskinned, unmorphed things against it
  in a compute pass (`scene cull`) and draws each mesh of each material with
  `draw_indexed_indirect` from counts the GPU wrote, out of shared vertex and index
  buffers (`MeshPool`). See-through, ordered, decal, skinned, morphed and dynamic meshes
  stay with the CPU, as does every shadow map. The picture is the same texel for texel;
  `Stats::gpu_tested` counts what the GPU tested and `Renderer::gpu_culled_counts` reads
  back what it kept. The showcase has `culled on the GPU` (`--gpu-culling`).
- Occlusion culling on the GPU: with `SceneSettings::occlusion_culling` as well, what is
  hidden behind other solid things is left out in two turns. The first tests each thing
  against the farthest depth of each part of the frame before (`scene hzb`, a history of
  every level), and what was hidden then waits. The prepass draws the rest, its depth makes
  this frame's `hzb`, and what waited is tested against that (`scene cull late`) and drawn
  after it (`scene prepass late`), so what comes out from behind something is never
  missing. `Renderer::gpu_late_counts` reads back what the second turn found. The
  showcase has `hidden ones too` (`--occlusion-culling`).
- Streamed textures, on every tier: `Renderer::stream_texture(gpu, label, source)` keeps
  a texture's levels of `StreamSettings::tail` texels and smaller (64), and each frame
  `Renderer::begin` gives it its next larger level once a material that reads it
  (`Renderer::streamed_material(gpu, &desc, [(slot, texture, sampler)])`) is drawn large
  enough to show it, while the textures fit `StreamSettings::budget`. What has not been
  seen for `forget` frames is taken back to its tail. A `TextureSource` is a KTX2 file
  (its levels transcoded on threads of a `core::thread::Pool`, at once in the browser),
  RGBA texels (levels made on the CPU), or levels already made. `Renderer::stream_stats`
  and `streamed_level` say what is kept. `Encoder::copy_texture_level` copies a level
  into another of the same size.
- A list of many thousands of instances is tested against the view on several threads
  (`core::thread::par_map`, from 8192 instances; not in the browser).
- The Ultra tier is reached: a desktop device is on it when it has binding arrays of
  textures indexed per pixel (Metal, Vulkan, Direct3D 12). `ebegine::gpu`'s
  `LayoutEntry::TextureArray { binding, stages, count }` and `Bind::views(binding, views)`
  bind them (`binding_array<texture_2d<f32>, N>`), and `RenderPass::multi_draw_indexed_indirect`
  and `multi_draw_indexed_indirect_count` make many indirect draws in one call. `Caps` says
  `binding_arrays`, `max_binding_array`, `multi_draw` and `multi_draw_count`; Metal never has
  the count. `vendor/wgpu` gains `NativeLimits` (`DeviceDescriptor::required_native_limits`,
  `Adapter::native_limits`), `BindGroupLayoutEntry::with_count`,
  `BindingResource::TextureViews` and `Samplers`, and the two multi-draw calls. Ultra draws
  the pictures High draws, so the showcase's goldens keep High's names.
- Bindless materials on the Ultra tier: `Renderer::set_bindless(gpu, true)` keeps the
  values and textures of every `pbr` and `unlit` material in one table (at most
  `BINDLESS_TEXTURES` textures and `BINDLESS_SAMPLERS` samplers, each kept once, and
  `BINDLESS_MATERIALS` materials), bound once a pass; each instance finds its material
  there by a number in its record, which grows to 112 bytes. The picture is the same, by
  the forward path, after a prepass, and culled on the GPU. Materials with baked light or
  streamed textures, of a kind of the game's own, or that do not fit keep their own group.
  The shaders that read the table are compiled by the next `prepare`. Off at first, or on
  with `EBEGINE_BINDLESS=1`; `can_draw_bindless(gpu)` says whether a device can. The
  showcase has `bindless materials` (`--bindless`). `ebegine::gpu` gains
  `LayoutEntry::SamplerArray`, `Bind::samplers`, `Caps::max_sampler_array` and
  `Sampler::id`; uniform buffers can be copied from.
- Culled draws in runs: with `SceneSettings { gpu_culling: true, multi_draw: true, .. }`
  on a device with `Caps::multi_draw`, the draws the GPU fills that follow each other with
  one pipeline and one group are made in one `multi_draw_indexed_indirect` call: the
  meshes of one material, or with bindless materials everything of one pipeline. Culled
  draws are now ordered by kind before material, for runs to be long. The picture is the
  same; `Stats::draws` counts the calls. Metal makes a call's draws one by one; the count
  buffer of Vulkan and Direct3D 12 (`multi_draw_indexed_indirect_count`), which would skip
  draws the GPU left empty, is not used yet. The showcase has `in runs` (`--multi-draw`).
- `vendor/meshopt`: meshoptimizer 1.3 (MIT) built from source with the package, on every
  target: `simplify` (with attributes, sloppy), `simplify_scale`, `optimize_vertex_cache`,
  `optimize_overdraw`, `optimize_vertex_fetch` and joining copies of a vertex.
- Levels of detail: `MeshLods::build(gpu, label, &builder, &LodDesc::new())` simplifies a
  mesh into up to six levels of the same vertices, each about half the one before and
  knowing its error in the mesh's units, and `DrawList::draw_lods` /
  `draw_lods_instances` draw one. Each view draws every instance at the simplest level
  whose error covers at most `Renderer::set_lod_error` pixels (one at first), measured to
  the nearest point of its box; shadow maps take the levels the last view of colours
  chose. `Renderer::set_lod_fade(0.5)` has a level fade into the next through a 4 by 4
  pattern of the screen's pixels where instances are stored (High), each of the two drawn
  where the other is not (the `DITHERED` variant, compiled by the next `prepare`); below
  High levels change at once. `Model::make_lods(gpu, &desc)` makes levels of every mesh
  bones and morph targets do not move, sharing its vertices, and `Model::draw` uses them.
  `MeshLods::from_levels` takes levels made elsewhere; `Mesh::with_indices` is a mesh of
  the same vertices with other triangles; `pixels_per_unit(view, distance)`. Draws with
  levels or a range are drawn by the CPU path, not culled on the GPU. Sponza at 480 by
  270 draws 2.0 million triangles instead of 3.5 million, the picture the same. The
  showcase has `--lods`, a `level error` slider and `levels fade`.
- Visibility ranges: `DrawList::set_range(Some(VisibilityRange::new(near, far)
  .with_fades(near_fade, far_fade)))` has the draws that follow seen only between those
  distances from the camera, to the middle of their box. Where one range's far fade is
  another's near fade the two cross there: through the same pattern on High (each texel
  of one or the other), at once halfway through below.
- `ebegine::gpu::SamplerDesc::surface()`: blended, repeating, and up to 8 samples along a
  surface seen at a slant (`SURFACE_ANISOTROPY`), so that a floor stays sharp far off.
  `Model` reads its blended textures through it.
- `ebegine::render::AreaLight` and `Cookie`: lights that are not points, on the High
  tier. An `AreaLight` (in `Lighting::areas`) is a rectangle that glows: a window, a
  screen, a panel in a ceiling. Its light on a surface is worked out for all of its face
  at once by linearly transformed cosines (Heitz, Dupuy, Hill and Neubelt, 2016), so
  what is near it is lit softly, a smooth surface mirrors it as a rectangle, and what
  lies under a surface's horizon does not light it; it casts no shadows, shines to one
  side or to both (`AreaLight::both_sides`), is sorted into clusters with the lamps, and
  lights mist as a point as bright as all of it. The two tables the method reads were
  fitted to the lobe this engine's lamps are mirrored by (`assets/ltc_fit.c` wrote
  `assets/ltc.bin`, which is part of the program) and reach the GPU when a scene first
  has an area light. Below the High tier an area light is a light at a point in its
  middle (`AreaLight::as_point`), after the lights at points while there are places. A
  `Cookie` is a picture a spot shines through, the bars of a window or the leaves of a
  tree: `Renderer::add_cookie` keeps up to thirteen, 256 texels a side, and
  `SpotLight::with_cookie` puts one across a spot's cone, on what it lights and in the
  mist. The tables, the cookies and the table an environment is mirrored by are layers
  of one texture on that tier, since its fragments already read sixteen. The showcase's
  hall has a panel that glows under its beams and its first spot shines through bars
  ("panel that glows" and "spot through bars" in its panel, `--without panel`,
  `--without bars`): its three pictures of the High tier and the light it keeps
  (`assets/hall.probes`) are made again.
- `ebegine::render::Mist` and `MistBox`: volumetric fog on the High tier, in
  `Lighting::mist` and `Lighting::mist_boxes`. `Renderer::render_view` cuts what the
  camera sees into cells (one for every eight pixels, 64 deep, the thinner the nearer)
  and finds in two compute passes (`scene mist`, `scene mist gather`) what the mist in
  each scatters towards the camera: the sun's light where its shadow maps let it through,
  each lamp's of the cell's cluster through its squares of the atlas, and the light from
  all around or what an irradiance volume keeps for the place. Everything drawn, the sky
  and the see-through things too, then reads what the mist before it adds and lets
  through. A `Mist` has a thickness, a height it thins above, a colour, how much more it
  scatters onwards than back, and how far it is drawn; a `MistBox` adds mist of its own
  to a box of the world or clears it. Each cell is looked at in another place each frame
  and joined with what the frame before found (`Mist::blend`; `Mist::still` for one
  frame). `SceneSettings::mist` turns it off for a view and `SceneTargets::mist` is the
  block of cells. `Fog` stays as it is on every tier. What a view mirrors of its own
  picture and the light thrown back in it are now read from one texture of two layers,
  which freed the binding the mist's cells are read through. The showcase's hall has
  mist ("mist the lights light" and "thick" in its panel, `--without mist`), and its
  three pictures of the High tier are kept again.
- `ebegine::render::MaterialDesc::with_lightmap`: light baked ahead of time for what a
  material of a lit kind is drawn on, on every tier. The image is read with a mesh's
  second texture coordinates (the whole of it, or the part of an atlas a draw names with
  `Instance::with_lightmap_part`, kept in `Instance::custom`), and a texel is the light
  that falls there from all around, over pi. It takes the place of `Lighting::ambient`,
  the sky's light, the environment's soft light and what the scene's volumes keep; the
  sun and the lamps still light the surface, and it still mirrors what is around it. The
  shader that reads it (`Variant::LIGHTMAP`) is compiled when asked for, as a kind's
  features are (`Renderer::want`, `Renderer::prepare`), and a material's group has the
  image at bindings 30 and 31. `HdrImage::lightmap` makes a texture of a Radiance picture
  in four bytes a texel (`Format::Rgb9e5`; `render::rgb9e5_bits`, `render::rgb9e5_color`),
  and `Model::lightmapped` gives a model's materials again with light baked for it.
  Nothing in the engine bakes such an image: it comes from the tool a scene was made in.
- `ebegine::render::IrradianceVolume`, `Renderer::set_irradiance`,
  `Renderer::bake_irradiance` and `ebegine::render::Baker`: on the High tier a scene
  keeps the light that comes by way of everything else (the sky through a window, a
  floor in the sun, a red wall) at places in rows through up to 8 boxes of it. A place
  is looked from by drawing the scene to six small sides, and what is seen is gathered
  on the GPU (`EnvironmentFilter::gather_into`) into four half floats a colour: how much
  light there is and which way most of it comes from. A surface in a box takes the light
  of the places around it, read a little way off the surface, in place of
  `Lighting::ambient`, the sky's light and the environment's soft light, by a
  reconstruction that is never less than nothing; beyond the box a volume gives way over
  `IrradianceVolume::fade`. Going through the places once gives the light that comes by
  way of one surface, and each further time a surface more. A `Baker` does that a few
  places a frame and then draws the scene's probes; `Renderer::irradiance_bytes` and
  `Renderer::set_irradiance_from` write and read what was found. The volumes' light is
  one block of texels, bound at 25 with their boxes at 26.
  `ebegine::gpu::Sample::Filtered` is a texture that shares another's sampler. The
  showcase reads the light of its hall from `assets/hall.probes`, which
  `ebegine-showcase --bake FILE` made (`--without volume`, and "look for it again" in its
  panel).
- Fixed: a frame drawn from more views than it has places for (256) left the next view
  out, as it says, but drew the one after from a place past the end of the views' buffer
  when that view was drawn twice.
- `SceneSettings::bounce` (`SceneSettings::bouncing()`, a `Bounce` of how far a ray is
  followed, steps, thickness and how much of what is found is added): on the High tier,
  where `Renderer::render_view` draws after a prepass, what is lit in the picture lights
  what is beside it, so a floor takes the colour of the wall in the sun next to it. From
  every fourth texel a ray goes some way its surface faces, another each frame, through
  what the view saw, as a mirrored one does; what it lands on gives its light of the
  frame before, and stands in the way of as much of the light from all around. What is
  found is spread over the texels as deep that face the same way and joined over many
  frames (passes `scene gi` and `scene gi settle`, `SceneTargets::bounced`). It knows
  nothing of what is not in the picture. The showcase's High tier has it on, and
  `--without bounce` (or `candles`, `soft`, `corners`, `mirrors`) starts the showcase
  with a part off.
- `SceneSettings::reflections` (`SceneSettings::mirroring()`, a `Reflections` of how far
  a ray is followed, how rough a surface may be, steps and thickness): on the High tier,
  where `Renderer::render_view` draws after a prepass, smooth surfaces mirror what else
  is in the picture, and not only the environment. The mirrored ray of each texel is
  followed through the levels of what the view saw (`SceneTargets::seen`) to the texel it
  lands on, whose light is taken from the frame before; rough surfaces spread their rays,
  and what is found is joined over the frames (passes `scene ssr` and `scene ssr settle`,
  `SceneTargets::reflections`). Where a ray leaves the picture the environment and the
  sky are mirrored as before. A view that mirrors keeps its light in two textures that
  take turns, so `SceneTargets::color` is another one each frame. The showcase's High
  tier has it on.
- `SceneSettings::occlusion` (`SceneSettings::occluded()`, an `Occlusion` of a radius, a
  power, and how many directions and places are looked at): on the High tier, where
  `Renderer::render_view` draws after a prepass, the light from all around (the ambient
  light, the sky's, the environment's) is kept out of corners and creases. What stands in
  its way is looked for from each texel in what the view itself saw, smoothed, and joined
  to what the frames before found (passes `scene ao` and `scene ao settle`,
  `SceneTargets::occlusion`); what is scattered is dimmed by it, less on light surfaces,
  what is mirrored by more, and the scattered light is taken from the side left open. For
  that the copy of the prepass's depth (`SceneTargets::seen`) now has every smaller level,
  each texel the nearest of those it covers, made with the copy in one pass of compute
  work. The showcase's High tier has it on.
- Shadows at the High tier's best, each asked for in `Shadows` (`Shadows::softened()` asks
  for all): edges that are sharp where a shadow begins and widen with the distance to what
  casts it, under a sun of `sun_size` and lamps of `lamp_size`; the last part of each of
  the sun's slices mixed with the next (`blend`); and with `contact`, where
  `Renderer::render_view` draws after a prepass, the small shadows of things that lie on
  other things, found by looking a little way towards the sun through what the view saw.
  For that the prepass's depth is copied into floats the scene's shaders read
  (`SceneTargets::seen`, a pass named `scene seen`). The showcase's High tier has them on.
- On the High tier the renderer keeps a frame's instances and bones in storage buffers:
  a list is sent once a frame for every view and shadow map that draws it, a pass sends
  only the order it draws them in, a skin has as many bones as it is given (128 on the
  Baseline tier), and skinned draws of one mesh with one material are one call.
  `Renderer::drawn_as` gives a variant with what the tier adds to it;
  `RenderPass::draw_indexed_instances_from` draws from a first instance.
- `ebegine::render::Variant`: the shaders of a kind of material are a table from sets of
  switches to compiled WGSL, compiled with one wait for the GPU a kind where there were
  twelve (`Gpu::shaders`, `Library::build_all`, `wgpu::Device::pop_error_scopes`). A kind
  can have features of its own (`KindDesc::with_features`, `MaterialDesc::with_features`,
  `Renderer::feature`), compiled between frames by `Renderer::prepare`. `Surface` has
  room for a clear coat, sheen, anisotropy, transmission and subsurface light, which
  `surface_of(in)` fills and the light does not read yet.
- `ebegine::golden` keeps pictures beside tests and compares what is drawn with them
  (`Golden::beside_tests().check(name, &image)`, `ebe test --update` keeps new ones), near
  enough for another GPU's rounding. `FrameGraph::time_passes` times every pass begun
  through the graph on the GPU, the engine's own among them. `examples/ebegine-showcase`
  is all of the renderer in one hall, with a Dear ImGui panel that turns each part on and
  off and shows what each pass costs; it takes `--tier`, `--scene file.glb` and `--golden`.
- A program may link several packages built with `[native.cargo]` (cargo builds them
  without fat LTO, which made each carry Rust's standard library whole).
- `[native.emscripten]` takes `js_libraries` and `pre_js`, paths in the package, so a
  vendored package can bring its own JavaScript to the browser build.

- `core::env` has every directory of the Rust crate `directories`: besides `home_dir`,
  `config_dir`, `cache_dir` and `data_dir`, now `config_local_dir`, `data_local_dir`,
  `executable_dir`, `preference_dir`, `runtime_dir`, `state_dir` and the user's folders
  (`audio_dir`, `desktop_dir`, `document_dir`, `download_dir`, `font_dir`, `picture_dir`,
  `public_dir`, `template_dir`, `video_dir`; on Linux from `user-dirs.dirs`). `ProjectDirs`
  is one program's own place in each, named as each system names programs. On Windows they
  come from `SHGetKnownFolderPath`, so moved folders are found; `home_dir` falls back to the
  Profile known folder instead of `HOMEDRIVE` and `HOMEPATH`.
- `[metadata]` takes `organization`: `core::app::organization()`, the company in a Windows
  `.exe`'s version resource, and the folder above the program's own in
  `core::app::project_dirs()`, which names a program's directories from its metadata.

- LLVM builds no longer hang now and then: each object freed its LLVM context before its
  target machine, which still pointed at the context's debug locations and read them while
  it was freed. A test builds with Guard Malloc on macOS, which catches such reads every time.

- docs/porting-from-rust-bevy.md is a guide to hand-porting a Bevy game: which package
  replaces Bevy, Avian, glam and serde, how crates become packages, how an ECS becomes
  plain structs updated in order, and Rust idioms next to their Ebe forms.

- Hot builds keep the hashes of each function's code from one build to the next instead of
  hashing every function of the program again: on a 168,000-line project a hot patch after
  a function body edit went from 280 ms to 100 ms.
- `ebe-bench` generates `gen-game`, 20 packages with game workloads (vector
  math, a trait with a generic function, enums, maps, layered imports), about 170,000
  lines in each language. Its measurements, with the language server and hot patches beside
  them, are in docs/benchmarks.md.

- Release builds with the LLVM backend inline small functions across files: each object
  gets `available_externally` copies of the small bodies its functions call (to a depth of
  three), so LLVM can inline core's vector math, `Vec` indexing and `Map` lookups into a
  game's code. `EBE_NO_CROSS_INLINE=1` turns it off. On the new runtime benchmark this made
  vector math 1.7× faster and a fixed-step physics loop 4.6× faster.
- `needs_drop::<T>()` and `is_copy::<T>()` are new built-ins, folded to a constant once the
  type is known. `Vec` uses them: `clear` and `truncate` of elements without a destructor
  only set the length, `extend_from_slice`, `clone` and `resize` copy `#[copy]` elements in
  one go, and `push` checks for room before calling the growth path, which is now a
  separate function.
- `benchmarks/runtime` measures how fast compiled Ebe runs (vector math, mesh building, a
  physics loop, a growing `Vec`, a `Map`, inflating) next to the same program in Rust; the
  numbers are in docs/benchmarks.md.

- `vendor/box3d_ragdoll` makes ragdolls of skeletons in a Box3D world, with what
  `bevy_mev_ragdoll` does for Avian: profiles of bones with capsules, spheres or boxes, masses
  and asymmetric twist, swing and tilt limits (reflected, so they load from RON or JSON);
  blueprints binding a profile to a skeleton's bind pose by index or by normalized name,
  jointing past bones without bodies; limits on Box3D's revolute joints (exact) and spherical
  joints (a cone over the ranges); no self-collision while ragdolls collide with each other;
  activation with tracked limb speeds, an impulse at a point and a lift out of the ground;
  freezing once settled, timed out, fallen or not finite, under a budget that freezes the
  oldest; interpolated poses and debug drawing of the limits. Beyond it, ragdolls can be
  powered (joints' springs pull toward an animation and a motor joint keeps the root on the
  animation's root), partial (a subtree simulated while the rest follows as kinematic
  bodies) and recover into the animation with a blend. `humanoid()` is a ready profile and
  skeleton. `box3d_raylib` reads a raylib model's skeleton and pose for it and writes the
  ragdoll's pose back, and `examples/ragdoll` knocks over skinned greenmen and powered
  dummies.
- `vendor/engine3d` begins a 3D runtime on raylib for games ported from engines such as
  Bevy: `Time` (scaled, pausable, with a cap on long frames), `FixedStep` for a simulation
  at a fixed rate with the `alpha` to draw between ticks, `Interpolated<T>` for the values of
  the last two ticks, and `States<S>`, a game's state machine handing out each change once to
  leave one state and enter the next. gamekit's `Lerp` now blends `core::math3d`'s vectors,
  quaternions and transforms. For drawing: `Camera` (a transform and a perspective or
  orthographic projection with its own near and far planes, drawn into a `Viewport`, with
  its frustum, picking rays and `world_to_screen`), `MeshBuilder` for meshes made in code,
  built into a `GpuMesh` split at raylib's 65,535-vertex limit, `DynamicMesh` for shapes that
  change each frame, and `ShaderLibrary`, which composes shaders from GLSL snippets with
  `#include "name"`, with `ShaderWatch` to reload a shader when its files change. Its
  `Renderer` lights scenes: a sun with cascaded shadow maps, point lights, a sky that is drawn
  and lights from above and below (or a skybox), distance and height fog, AgX or filmic tone
  mapping, and glTF-style metallic-roughness `PbrMaterial`s with normal, occlusion and
  emissive maps; a game adds its own surface shading, and vertex movement, as GLSL hooks.
  `PostProcess` puts the lit scene through HDR post-processing: bloom, exposure and tone
  mapping, colour grading, vignette, chromatic aberration and FXAA, with `Quality` presets for
  it and for the shadows. `InstancedBatch` draws many copies of a mesh in one call, leaving
  out those out of view, with distance ranges for levels of detail, in the light and the
  shadows. `Emitter` and `Snowfall` are particles simulated on the CPU and drawn in one
  instanced call each, for spray, sparks and smoke, and for snow that follows the camera.
  `Renderer::draw_model` draws loaded models lit and skinned on the GPU, with their materials
  from `PbrMaterial::from_model`; a `Pose` takes clips played and crossfaded by an `Animator`,
  procedural turns of bones on top, and two-bone or FABRIK inverse kinematics.
  `Viewport::split` lays out split screen for up to four players, each view drawn with its
  own shadows and post-processing, and `Viewport::begin_2d` draws a HUD inside a view.
  `examples/sled` races sleds down a Box3D mountain drawn with engine3d, on the desktop and
  in the browser, with split screen and a headless `--simulate`.
- gamekit has input actions: an `ActionMap` of buttons, axes and 2D axes bound to keys, mouse
  buttons and gamepad buttons, sticks and triggers, with dead zones, rebinding (`capture`) and
  saving as RON; a `PlayerInput` reads them from one player's devices, and `LocalPlayers`
  lets up to four join with a keyboard or a gamepad each, with rumble.
- gamekit's `Focus` follows d-pads and sticks (with repeat) as well as the keyboard, moves
  through grids of buttons (`update_grid`) and says when B or Escape asks to go `back`.
  `Shapes` draws antialiased signed-distance shapes for HUDs: rounded rectangles (a radius per
  corner), slanted panels, circles, rings and arcs, filled flat or with linear or radial
  gradients, with strokes and soft edges. Layout gains `Row`, `Grid`, `anchored` to a
  `Corner`, `inset`, and text wrapping (`wrap_text`, `Ui::text_wrapped`). `examples/hud` is a
  racing game's HUD and course menu with a minimap.
- A closure can capture any number of variables; past eight they travel as nested tuples.
- `core::compress` decompresses DEFLATE data, raw (`inflate`), as zlib streams and as gzip
  files, checked with `adler32` and `crc32`; `core::zip` reads zip archives held in memory
  (`Archive::open`, `entries`, `read_file`), stored or deflated entries checked against their
  CRC-32. `raylib::set_file_source` puts a function in front of the disk for every file
  raylib loads (images, models and their glTF buffers, fonts, sounds, shaders), so a game's
  assets can live in an archive.
- gamekit has an audio `Mixer`: buses with volumes (sound effects, music, announcer, voice),
  a pool of voices per sound on raylib's sound aliases that steals the oldest, sounds placed
  in the world that fade with distance and pan around a listener, looped sounds whose volume,
  pitch and place change while they play, random pitch spread, and music that crossfades at
  equal power. `wav_bytes` makes WAV files of samples made in code; `examples/hud` plays its
  menu blips, engines and music that way.
- `vendor/raylib`: `end_texture_mode`, `begin_drawing` and `end_drawing` set the size rlgl
  reports for what is drawn into (`rlGetFramebufferWidth`) back to the window's; raylib left
  it at the last render texture's, and at the old size after the window was resized.
- `core::math3d` is 3D math in `f32` with glam's names and Bevy's conventions (right-handed,
  Y up, forward is -Z), so math ported from Rust keeps its calls: `Vec2`, `Vec3`, `Vec4`,
  `Vec3A`, integer and `f64` vectors, `Quat`, `Mat3`, `Mat4`, `Mat3A`, `Affine3A`, `EulerRot`,
  a `Transform` like Bevy's, and `Plane`, `Ray3`, `Aabb3` and `Frustum` for picking and
  culling. `Vec4`, `Vec3A`, `Quat`, `Mat4`, `Mat3A` and `Affine3A` keep their numbers in
  `core::simd` lanes. `vendor/raylib` and `vendor/box3d` convert their own vectors,
  quaternions, matrices, transforms and boxes with `from_math3d` and `to_math3d`, and raylib
  gains `Matrix::invert`, `Matrix::determinant`, `Quaternion::inverse` and
  `Quaternion::from_to`.
- A number on the left of an operator whose right operand is a struct or an enum uses the
  number type's impl, so `2.0 * v` works where `impl Mul<Vec3> for f32` exists; an untyped
  float literal tries `f32` before `f64`.

- `vendor/netcode` is netcode for games with an authoritative server, in Ebe alone. It has
  transports (UDP, and a loopback network in the process that delays, jitters, loses and
  doubles datagrams as told), and connections with a handshake, keepalives and timeouts
  that carry reliable messages (in order, of any size, fragmented and sent again until
  acknowledged) and unreliable ones. A `Writer` and `Reader` quantize floats and pack
  rotations in 4 bytes. Above that is game time: `FixedTicks` for fixed steps and
  `TickSync`, which keeps a client's ticks just far enough ahead for its inputs to reach the
  server in time. `InputSender` sends each input several times over and `InputQueue` hands
  inputs out by tick; `SnapshotBuffer` and `InterpolationClock` show remote objects a
  moment in the past, and `Predictor` rolls back a predicted state. Nothing waits or starts
  threads.
  `vendor/netcode_box3d` does the same for Box3D bodies: body states in 17 to 29 bytes,
  snapshots split to fit datagrams (`Replicator` on the server, `Mirror` on clients), a
  `Rewinder` that puts the client's simulated bodies back to the tick the server corrected,
  and a `CorrectionBlend` that slides what is drawn to the corrected place or snaps when it
  is far. `vendor/netcode_iroh` is a transport over iroh's QUIC datagrams.
  `examples/netcode-sleds` plays it headless: a server and two bot clients over a poor
  network in one process, or across machines over UDP or iroh. The tests of vendored
  packages run with `ebe_suites`. `f32` and `f64` have `to_bits` and `from_bits`.
- `core::simd` has `F32x4`, `I32x4`, `U32x4` and `Mask32x4`, four 32-bit lanes that
  arithmetic, comparisons, `select`, `min`/`max`, `sqrt`, rounding, `mul_add` and conversions
  work on with one instruction of the processor's 128-bit vector unit: NEON on ARM, SSE on
  x86-64, and simd128 in the browser, which builds for the web now turn on. The lanes are
  plain fields `x`, `y`, `z`, `w`, so reflection and C see four numbers; values are aligned
  to 16 bytes. The core library builds them on a `#[simd]` attribute and `simd_*` built-in
  functions of its own.
- `vendor/tracy` builds the client of the Tracy profiler 0.15.0 from source and wraps its C
  API: `tracy::zone("name")` begins a zone at the caller's file and line and ends it when the
  returned `Zone` is dropped, with text, names, values and colours on it; frame marks (main,
  named, and frames with gaps), frame images, plots, messages, app info, thread names and
  memory events. Every wrapper checks the constant `tracy::ENABLED`, false in the browser,
  where the package links against empty functions; elsewhere Tracy is compiled in whenever
  the package is a dependency, until packages have features. `examples/tracy-demo` is a
  particle simulation to look at in the Tracy 0.15 GUI.
- `[features]` in `ebe.toml` declares optional parts of a package, with `default` ones and
  features that turn on others or a dependency's (`"dep/name"`); dependencies take
  `features = [..]` and `default-features = false`. `ebe build`, `run`, `test` and `bundle`
  take `--features` and `--no-default-features`. `#[cfg]` asks `feature = ".."`, combines
  questions with `not(..)`, `any(..)` and `all(..)`, knows `unix` and `windows`, and goes on
  struct fields and enum variants too. `debug_assertions()` says whether the build is a
  development one.
- `type Name = Type;` and `type Name<T> = Type;` give a type another name, which stands for
  it everywhere: in signatures, constants, array lengths, and where values are made, matched
  and called (`Alias { .. }`, `Alias::new()`, `Alias::CONST`). Aliases can be `pub` and
  imported, and `ebe doc` lists them.
- The impl of a struct or an enum can declare constants, `impl Vec3 { pub const ZERO: Vec3 =
  ..; }`, used as `Vec3::ZERO` (or `Self::ZERO` inside the impl) wherever a constant can be,
  array lengths and patterns included. `ebe doc` lists them with the type's functions.
- Struct literals take the fields they do not name from another value with `..base`, as in
  `Tuning { speed: 2.0, ..Default::default() }`. Owned fields move out of the base and its
  values of the named fields are dropped; a base that only gives copy fields stays usable.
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
  screen's edges (`vignette`).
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
  shaders compile as GLSL ES 3.00 there. `examples/flappy` runs in a browser. Threads, processes, sockets, signals and terminals are not available in it.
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
