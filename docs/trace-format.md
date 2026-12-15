# The `.ebetrace` format

This page specifies the binary `.ebetrace` file, for people who write a tool that reads
or writes Ebe traces. It describes version 1 of the format.

`ebe run --trace` and `ebe test --trace` record calls of the project's functions into a
`.ebetrace` file, together with any frames and regions the program annotates. The recorder
is in `core/trace.ebe` and `core/trace_structure.ebe`. The reader, and a writer used by the
tests, are in `crates/ebe-engine/src/trace/format.rs`.

A program annotates its trace with `trace_frame` and `trace_region` from
`core/trace_structure.ebe`. These terms are used throughout the page:

- A *frame stream* (or *stream*) is a named sequence of frames that belongs to the whole
  process, for example one per render loop. Frames on different streams may overlap.
- A *frame* is one numbered unit of work on a stream. It starts at `trace_frame(stream)` and
  ends at `TraceFrame::finish` or `TraceFrame::discard`.
- A *region* is a named span of time that applies to every frame stream, for example the
  loading of a level. Regions nest. A frame belongs to the region it began in and to that
  region's ancestors.

All integers are little-endian. A *varint* is an unsigned LEB128 integer: seven bits per byte,
lowest first, and the high bit set on every byte except the last.

## Segments

A file is one or more **segments**, one per recorded process. Each segment starts with a
48-byte header:

| Offset | Size | Field |
|---|---|---|
| 0 | 8 | magic `EBETRACE` |
| 8 | 4 | version, `1` |
| 12 | 4 | flags, `0` |
| 16 | 8 | process id |
| 24 | 8 | tick numerator |
| 32 | 8 | tick denominator |
| 40 | 8 | start tick |

A tick lasts *numerator / denominator* nanoseconds. On Linux the recorder reads
`CLOCK_MONOTONIC` in nanoseconds (1 / 1). On Apple platforms it reads `mach_absolute_time`
and stores the timebase. On Windows it reads `QueryPerformanceCounter` (10⁹ / frequency).

A segment ends where the next header starts or at the end of the file. Joining files
end to end therefore gives a valid trace of several processes. `ebe test --trace` merges
the traces of its test processes this way, and sets each segment's process id to the test's
index.

## Blocks

After the header come blocks. Each block is laid out as:

| Size | Field |
|---|---|
| 1 | kind |
| 4 | payload length *n* |
| *n* | payload |

Readers skip block kinds they do not know. If the last block is cut short (the program was
killed while it was being written), readers ignore it and report the recording as
unfinished. Everything before that block still loads.

### 1: thread

`tid: u64`, then the thread's name in UTF-8 (the rest of the payload). The recorder gives the
first thread that records an event the name `main`. On Unix, `tid` is the `pthread_t` value.

### 2: events

| Size | Field |
|---|---|
| 8 | `tid` |
| 8 | first tick |
| 4 | event count |
| … | events |

Each event starts with `varint(delta << 2 | kind)`. *delta* is the number of ticks since the
previous event of the block, or since the first tick for the block's first event.

- **kind 0, enter.** A function reference follows. A byte `r` from 0 to 253 refers to slot
  `r`. The byte `255` defines a slot: it is followed by the slot number (one byte, 0 to
  253) and the function's 64-bit id, and it also counts as a reference to that function.
  The byte `254` is not used, and the reader rejects it as a slot out of range. Each block
  starts with every slot empty. The recorder uses slot `id % 254`.
- **kind 1, exit.** Returns from the innermost open call of the thread.

Event kinds 2 and 3 are reserved. The reader rejects a block that contains them.

The recorder writes only events that pair up. It resolves a return that skips stack
frames (for example, an unwinding panic) into one exit per stack frame. It leaves out
returns that have no call, and calls made while the recording is paused. A call can stay open across blocks, and is
still open at the end of the file if the program exited inside it.

Function ids are the low 63 bits of a hash of the function's linker symbol (see
`trace_fn_id` in `crates/ebe-mir/src/passes.rs`). The `<name>.map.json` file written next to
the trace maps each id to its name, package, file and line, and lists the functions that
`--trace-exclude` left out.

### 3: gap

`tid: u64`, `dropped: u64`: events of this thread were lost. Readers close the calls that
were open on the thread.

### 4: end

| Size | Field |
|---|---|
| 8 | events seen by the writer |
| 8 | events written |
| 8 | events dropped |
| 8 | returns without a call |
| 1 | `1` if the recording stopped at its size limit |
| 8 | end tick |
| 1 | *n*, the number of top functions |
| 16 × *n* | function id (`u64`) and number of calls written (`u64`), most called first |

The end block closes a segment. If a segment has no end block, the program did not get to
write it. If an annotation could not be recorded, an optional byte after the top functions
has bit 0 set.

### 5–9: frame streams, frames, and regions

Stream and region IDs are local to the segment. Frame numbers start at 1 in each
stream. A `region` or `parent` ID of 0 means no region. Each name is the remaining
payload as UTF-8. Timestamps use the segment's clock.

| Kind | Payload fields in order |
|---|---|
| 5, stream | `stream: u64`, name |
| 6, frame begin | `stream: u64`, `number: u64`, `tick: u64`, `region: u64` |
| 7, frame end | `stream: u64`, `number: u64`, `tick: u64`, live bytes (`u64`), peak bytes (`u64`), allocated bytes (`u64`), allocations (`u64`), status (`u8`) |
| 8, region begin | `id: u64`, `parent: u64`, `tick: u64`, name |
| 9, region end | `id: u64`, `tick: u64`, complete (`u8`) |

Frame status 0 means incomplete, 1 complete with unavailable memory, 2 complete with
valid memory, and 3 discarded. The four allocation fields are valid only with status 2.
Region end uses 1 for complete and 0 for incomplete. Readers show a span whose begin
has no matching end as incomplete through the last recorded tick of its segment.
Annotations are independent of per-thread call blocks. A reader can encounter a call
earlier in time after it has already read a frame or region marker.

## Size

A call costs two events: an enter of about 2–3 bytes and a 1-byte exit. A new function in a
block costs 10 more bytes. The `benchmarks/trace` workload records about 1.5 bytes per event.
