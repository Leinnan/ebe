# Tracy for Ebe

The client of the [Tracy profiler](https://github.com/wolfpld/tracy) 0.15.0, built from
source with the package. A program sends what it does to the Tracy GUI while it runs:
zones (spans of time on a thread), frame marks, plots, messages and memory events, which
the GUI draws on a timeline down to the nanosecond.

```toml
[dependencies]
tracy = { path = "../../vendor/tracy" }
```

```rust
use tracy;

fn update(world: &mut World) {
    let _zone = tracy::zone("update");        // ends when `_zone` goes out of scope
    for body in &mut world.bodies {
        let z = tracy::zone("integrate");
        z.value(body.id);
        body.step();
    }
}

fn main() {
    tracy::set_thread_name("main");
    let fps = tracy::Plot::new("fps");
    loop {
        update(&mut world);
        tracy::plot("bodies", world.bodies.len() as f64);
        fps.set(1.0 / dt);
        tracy::frame_mark();
    }
}
```

[`examples/demo`](examples/demo/main.ebe) is a particle simulation at
60 frames a second with nested zones on two threads, frame marks, plots, messages and memory
events: `ebe run` in that directory, then connect the GUI to it.

## The GUI: use Tracy 0.15

**Connect with the Tracy 0.15 GUI** (`tracy-profiler`, 0.15.0 or a later 0.15.x). The GUI
and the client speak a protocol that changes between minor versions (protocol 83 here), and
a GUI of another version refuses the connection ("incompatible protocol version"). Build
the GUI from the same release (`profiler/` in the source, with CMake), or take it from a
package manager whose version matches: on 2026-12-02 Homebrew's `tracy` was still 0.14.1,
which cannot connect.

Without a GUI, the release's command-line `tracy-capture` (`capture/` in the source) records
a trace to a file, to open in the GUI later or list with `tracy-csvexport`:

```bash
tracy-capture -o demo.tracy -a 127.0.0.1 &
TRACY_NO_EXIT=1 ebe run -- 600        # in examples/demo
tracy-csvexport demo.tracy            # one line per zone: name, file, line, count, times
```

The client starts with the program and listens on TCP port 8086 (the next free port up to
8105 when that one is taken, or `TRACY_PORT`), and announces itself on the local network, so
the GUI lists programs on this machine and on others nearby. Until a GUI connects, the client keeps
what it records in memory and sends it all on connecting.

| Environment variable | Effect |
|---|---|
| `TRACY_NO_EXIT=1` | At exit, the program waits until a GUI has connected and fetched the data: profiling a short program. Do not set it where nothing will connect, such as in tests. |
| `TRACY_PORT=<port>` | Listen on that port instead of 8086. |

## The API

| | |
|---|---|
| `tracy::zone(name)` | Begin a zone at the file and line of the call (`#[track_caller]`); the `Zone` it gives ends it when dropped. `zone_colored(name, 0xRRGGBB)`, `zone_with_callstack(name, depth)`. |
| `zone.text(s)`, `zone.name(s)`, `zone.value(n)`, `zone.color(c)` | Text, a name for this run of the zone, a number, a colour. |
| `tracy::frame_mark()` | End a frame of the main loop. |
| `tracy::frame_mark_named(name)` | End a frame of another set of frames that follow each other (physics steps). |
| `tracy::frame(name)` | Begin a frame of a set with gaps between frames; the `Frame` ends it when dropped. |
| `tracy::frame_image(pixels, w, h, offset, flip)` | A small picture of the frame, shown in the GUI. |
| `tracy::plot(name, value)`, `plot_int`, `plot_config`, `Plot` | Numbers over time. A `Plot` keeps the name looked up. |
| `tracy::message(text)`, `message_colored`, `app_info(text)` | Text on the timeline; a description of the program. |
| `tracy::set_thread_name(name)` | The name of the calling thread in the GUI. |
| `tracy::memory_alloc(address, size)`, `memory_free`, `*_named(.., pool)`, `memory_discard(pool)` | Allocations, for the memory views. Nothing is hooked by itself: record what matters. |
| `tracy::is_connected()` | Whether a GUI is connected. |
| `tracy::sys` | The part of `TracyC.h` the API stands on, for what it does not cover. |

A zone is ended on the thread that began it, so `Zone` is not `Send`, and zones end in the
reverse order of beginning, as leaving nested blocks does. Keep a zone in a named variable:
`let _ = tracy::zone("x")` would end it at once.

Each zone carries its name, file and line to the GUI, copied when it begins
(`___tracy_alloc_srcloc_name`), since Ebe has no per-call-site statics for Tracy's
`___tracy_source_location_data`. Bevy's Tracy support (`tracing-tracy`) does the same for
every span. Zones with the same name, file and line are one zone in the GUI's statistics.
The file is the path Ebe reports, relative to the project (`src/main.ebe`), and the name
stands for the function too.

The names of plots, named frames and memory pools have to stay at one address for Tracy,
which tells them apart by it: the package keeps one NUL-terminated copy of each name for the
rest of the program, found by a lookup behind a lock. A `Plot` does that lookup once.

## Switching profiling off

Every function checks `tracy::ENABLED` first and does nothing when it is false. The check
is on a constant, so it costs nothing, and what is left of a call is one that returns at
once (none at all where the optimiser inlines it). It is false in the browser and on iOS and Android, where Tracy
does not run (a program for `wasm32-emscripten`, `ios` or `android` links against empty C functions instead of Tracy).

**For now, Tracy is compiled in and runs whenever the package is a dependency:** the client
starts with the program (measuring its clock for 0.2 seconds first), takes a thread and a
port, and keeps what it records in memory until a GUI connects, even if the program never
calls the package. Until `#[cfg(feature = "..")]` and optional dependencies land, leave the
dependency out of a build that should not profile. When they land, `ENABLED` is the one
place that changes (`#[cfg(feature = "profiling")]`), together with making the native
sources depend on the same feature.

## How it is built

[`native/README.md`](native/README.md) says which files of Tracy are here. `ebe.toml`
compiles `TracyClient.cpp`, which includes the rest of the client, as C++17 with
`TRACY_ENABLE` and `TRACY_NO_CRASH_HANDLER`; the first build of a project takes about ten
seconds for it, later builds take it from the cache. Tracy's crash handler is left out
because it takes over `SIGABRT` and `SIGPIPE` on Linux, and an Ebe panic ends in `abort()`:
without it, a panic is reported by Ebe and ends the program at once.

Checked on macOS arm64 (Cranelift and LLVM, dev and release), on Linux x86-64, and in the
browser, the iOS simulator and the Android emulator (the empty stand-ins). Windows is built by CI.
