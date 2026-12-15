# Audit a workspace with `ebe inspect`

`ebe inspect` checks a project against architecture rules, compares two revisions by
meaning, follows calls and data flow, and shows recordings of a running program. This page
walks through these tools on an example program from the repository. It is for a
programmer who reviews changes or investigates how a program behaves.

## Checking rules

Start from the [inventory example](../../examples/inventory) in a Git checkout. Run these
commands from the repository root. The report goes under the example's generated `.ebe/`
directory.

```sh
cd examples/inventory
base=$(git rev-parse HEAD)
ebe inspect check
ebe inspect --serve --open
```

Add the following rules to `examples/inventory/ebe.toml`. Then change the quantity passed
to `store.take` in `checkout`, to see a change in behavior and its callers.

```toml
[inspect.rules]
max_function_complexity = 20

[[inspect.rules.deny]]
from = "store"
to = "root"
reason = "The store package must remain independent of the application."
```

`from` and `to` are patterns of package paths, such as `game/logic/**` or `render::*`. The
root package is written `root`. A pattern that matches no package is itself a violation, so
a misspelled name cannot make a rule pass forever.

`max_function_complexity` limits the cyclomatic complexity of a function. That is the
number of decisions written in it, plus one. Each of these counts as a decision: an `if`, a
`while`, a `for`, an arm of a `match` after its first, a guard, an `&&` or `||`, and a `?`.
An early `return` does not count. Neither does anything the compiler adds, such as a bounds
check.

The rules can also limit the size of types, with `max_avoidable_padding` and
`[[inspect.rules.size]]`. See [budgets](../language/memory-layout.md#budgets). The same
page describes `ebe inspect layout`, which shows the memory layout of a type.

`ebe inspect check --format json` reports the effective scope, the active rules, the
violations and the diagnostics. Its exit status lets CI tell three results apart:

| Exit status | Meaning |
|---|---|
| 0 | The audit completed and passed. |
| 1 | A rule was violated. |
| 2 | The audit is incomplete, or the configuration is invalid. |

The default scope is the project's own code. `--scope deps` includes the dependencies, and
`--scope all` also includes the core library.

## Reviewing a change

```sh
ebe inspect diff "$base" --format markdown > .ebe/inventory-review.md
ebe inspect callers checkout
ebe inspect path main checkout
ebe inspect hotspots --limit 30
ebe inspect flow checkout
ebe inspect slice src/main.ebe:28:5 --direction backward
ebe inspect errors
```

The semantic diff compares the selected commit with the saved working tree. Git
dependencies must already be available at their pinned revisions. A path dependency must
be present in the same committed repository.

A function counts as changed in behavior when its compiled body differs. Lines added above
it, or a move within its package, do not count. The review order lists clusters of changes
that call each other, with the reasons for the priority of each.

### The call graph

`callers`, `callees`, `path`, the call diagrams and the blast radius of the diff follow
these edges of the call graph:

| Edge kind | From a function to |
|---|---|
| `direct` | A function it calls by name. |
| `trait_dispatch`, `dyn_dispatch` | The trait's method that it calls for a type parameter or a `dyn` value. `trait_impl` edges lead from that method to the method of every impl. |
| `implicit_drop` | The destructor of a value it drops, and the destructors of the value's fields and elements. |
| `fn_value` | A function it passes or stores as a value, without calling it there. |
| `static_use` | A static it uses. The static has the calls of its initializer. |

Three things are not followed: calls through closures, calls through function pointers, and
drops of values whose type is a type parameter or `dyn`. The answers count the indirect
call sites that may hide more calls (`indirect_sites`, `complete`). `path` ends with status
2 when it found no path but cannot rule one out. Use the source and a runtime trace to
investigate these calls.

A function with a compile error has no calls in the graph. The commands then print a
warning on standard error, set `analysis.complete` to `false` in JSON, and end with
status 2.

Name a symbol by its id (`store::Entry::Measurable::weight`, where the root package is
`root`), by its qualified name, or by a bare name if only one symbol of the `--scope` has
it. A name that several symbols share is an error that lists them.

- `hotspots` ranks every function by `score = cc * (in + 1) + lines / 4`. Here `cc` is the
  cyclomatic complexity and `in` is the number of functions with an edge to it. `--limit`
  sets how many are listed.
- `errors` lists where `Err` and `None` are constructed, which `?` passes them on and into
  which type it wraps them, and where they are handled.
- `graph --format occurrences` writes where each symbol is defined and used. The JSON is
  modeled on SCIP's documents and occurrences, but it is not a SCIP index, which is a
  protobuf file.

`ebe inspect mcp` serves the same queries to coding agents as tools. The tools that return
lists accept `limit` and `offset`, and report what they left out (`total`, `truncated`,
`omitted`). A result larger than `max_bytes` is replaced by a note with its size.

### The architecture map

The viewer's **Architecture** tab draws the packages, with an arrow to each package that
one uses.

- Type in **Find a package** to mark the packages whose name contains the text. Enter
  selects the first one.
- Zoom with **Fit**, **100%**, the + and − buttons, a pinch or Ctrl+scroll. Drag to pan.
- Click a package to select it on the map and list its symbols beside it. **All packages**
  returns to the list.
- The hotspot table under the map lists every function of the scope, 20 at first. Click a
  column (score, name, CC, in, out, lines) to sort by it. **Show 50 more** and **Show all**
  list the rest.

### Types and error propagation

In **Types & Traits**, a dashed arrow leads from a type to a trait it implements, and a <!-- prose-allow: ampersand -->
solid arrow to the type of a field or variant it contains. In the **Error (?) Propagation**
diagram, an arrow leads from the function that returns an error to the one that receives
it. It is red where `?` passes the error on, and green where the error is handled. The
diagrams show the first 60 types and 40 functions, those with relations first, and report
when they leave some out.

### Following calls in the viewer

The viewer's **Call Explorer** opens on the program's entry point. That is the root
package's `main`, or else the first `[bin.<name>]` program.

To show another function, search for it in the picker. With an empty search, the picker
lists the entry points, your recent picks, and then every function by package in source
order. The address bar keeps the focused function, so a reload or **Back** returns to it.

- **Graph** puts each hop of callers and callees in a separate column. Callees are in the
  order the calls are written. A loop arrow (↻) marks calls made inside a loop, a dashed
  line marks calls made only in a branch, and ×N counts call sites. The other kinds of edge
  each have a style and a label, which the legend over the graph explains. They are calls
  through a trait or `dyn`, drops that run a destructor, functions that are passed and not
  called (`apply(triple, n)`), and statics that are used.
- **Outline** lists the function's calls in order, nested in the loops, `if` and `match`
  branches, and closures they are written in.

Calls written inside a closure count as calls of the function that contains the closure.
Calls into the core library, such as the printing that a `println` does, appear only when
**Core calls** is turned on.

Each kind of edge has a filter. A filter that hides neighbors of the focused function shows
how many it hides. The focus box and the **fan-in** and **fan-out** badges count the
functions shown next to the focused one, and read "7 of 9" when filters hide some. The
trail over the graph is the history of the functions you looked at, not a call chain.

`ebe inspect callers` and `ebe inspect callees` mark the calls that are in a loop or a
branch.

### Comparing text in the viewer

In **Semantic Diff**, click a changed symbol to read its text at the base beside the text of
the working tree, with the differing lines marked. A removed symbol shows only the base
text, and an added one only the new text. **Open in Call Explorer** shows its calls, and
**Inspect CFG & Slice** there shows its control flow. <!-- prose-allow: ampersand -->

The control-flow graph runs downward. The branches of a test are side by side below it, and
the edge back to a loop's header is drawn beside the blocks. A block lists its first
statements. Hover over it to see all of them, or click a block that shows "+N more".

### Data flow slices

In the control-flow view, choose a local name in the source or a declaration chip. Then
choose the direction of the slice.

On the command line, `ebe inspect slice <file>:<line>:<column>` prints the slice of the
local variable at that position. `--direction` is `backward`, `forward` or `both`, and
`--format json` returns the source ranges.

In VS Code, place the cursor on a local name and run **Ebe: Focus Dataflow Slice**. The
editor uses its open document, and the web inspector uses the saved files.

Slices follow the dependencies inside one function's MIR, the compiler's mid-level
intermediate representation. They approximate the effects of references and calls.

## Traces and coverage

On a native host, record the example and open its trace. The example returns an error on
purpose, after it tries to take an unknown item. The trace includes the calls made before
that error. You can also load coverage from an Ebe project that has tests.

```sh
ebe run --trace
ebe inspect trace .ebe/traces/inventory.ebetrace
ebe inspect --serve --open
# In an Ebe project with tests:
ebe test --coverage
ebe inspect --serve --coverage .ebe/coverage/lcov.info
```

In **Trace & Coverage**, select a recording from `.ebe/traces/` and click **Load**. The <!-- prose-allow: ampersand -->
picker includes subdirectories. Click **Refresh** to find recordings created while the
inspector is open. To load a recording at startup, pass
`--trace .ebe/traces/inventory.ebetrace`.

With coverage loaded and **Coverage** turned on in the header:

- Every source pane marks each line that ran in a test in green, and each line that did not
  in red. A line without a mark has no code to count.
- The hotspot and package tables have a **Cov** column.
- Each package box shows its percentage on a tint from red to green.
- **Trace & Coverage** lists the files, with the lines that were missed. <!-- prose-allow: ampersand -->

The coverage input can also be `.ebe/coverage/counted`. Use a recording from the source
revision you are reviewing.

Trace files can be opened outside an Ebe workspace. Keep each trace with its adjacent
`.map.json` file, or pass that file with `--map`.

## Recording long runs

`--trace` records every call of the root package's functions, on every thread. Each thread
writes into its own buffers, and a writer thread streams them to the file while the program
runs. Memory use stays small. A program that is stopped with Ctrl-C, or that panics, still
leaves a file that loads.

The file is binary, about 1.5 bytes per event. Its layout is in
[The `.ebetrace` format](../trace-format.md). After the run, `ebe run` prints a summary:
the file size, the event count, the duration, and whether the recording stopped early.

```sh
ebe run --trace --trace-limit 4G                 # the default limit is 1G; 0 means none
ebe run --trace --trace-exclude 'noise::*' --trace-exclude 'hash'
ebe run --trace --trace-paused                   # record only between trace_resume() and trace_pause()
```

- `--trace-limit <SIZE>` stops recording when the file reaches that size, and the program
  continues. Its functions still call the tracing hooks, which then return at once. This
  costs a few nanoseconds per call, which is measurable in a program that makes millions of
  small calls. A paused recording costs the same. Sizes accept the suffixes `K`, `M` and
  `G`.
- `--trace-exclude <GLOB>` builds the matching functions without tracing. The pattern is
  matched against `package::function` and against the bare function name, and `*` matches
  any run of characters. When a few small functions make most of the calls, the summary
  suggests the flags that leave them out.
- `--trace-paused` starts with recording paused. Call `core::trace_resume()` and
  `core::trace_pause()` from the program, from a hotkey for example, to record only the
  part you are interested in.

`ebe test --trace` accepts the same flags.

If the program records calls faster than they can be written, its threads wait for the
writer instead of losing events. A traced program therefore runs slower than usual. Each
call costs a few tens of nanoseconds more.

### Viewing a recording

The inspector loads the selected recording in the background and shows its progress. The
**Trace & Coverage** tab shows these views: <!-- prose-allow: ampersand -->

- A timeline with one lane per thread. Scroll to zoom, drag to pan, and double-click a call
  to zoom to it. Calls shorter than a pixel are left out, so the view stays fast at any
  zoom.
- A **Frames & Regions** section, when the recording contains annotations. Select a frame <!-- prose-allow: ampersand -->
  to see its duration and heap activity. Select a region to filter frames and to compare
  the median frame time and heap measurements across streams.
- A flame graph of the call tree. Small calls are merged into one "(N smaller)" bar, and
  clicking a bar zooms into it. Its total is the time in traced calls summed over the
  threads, so with several threads it is longer than the recording.
- A table of functions by calls, self time and inclusive time, which can be sorted. The
  name of a method includes its type, and its trait when it belongs to an impl
  (`Circle::Shape::area`). The name of a generic function includes its type arguments
  (`largest<f64>`). Self time is wall-clock time, so it includes the time a function waits
  for a thread or a lock.
- The dynamic edges: which function called which, how often, and the time inside those
  calls. A recursive call inside another call of the same edge counts once, in the outer
  call.

Clicking a call shows its details and links to the function in the Call Explorer.

## Frames and regions

For a custom loop, call `core::trace_frame("Game")` at the start of each iteration. Call
`finish()` on the returned guard when the frame ends. Use a separate stream name for work
with a different cadence, such as a simulation that runs alongside rendering. A stream
accepts one open frame at a time.

To mark a region, create a `core::trace_region("Gameplay")` guard. Drop the guard or call
its `finish()` method to end the region. A frame belongs to the regions that are active at
its start, even if a region ends before the frame does.

A pause leaves any open frames incomplete. Regions that are still in scope when tracing
resumes appear again from the resume point.

ebegine records the main `ebegine` stream through presentation and frame-rate pacing. Its
`run_game` runner also marks initialization as `Startup`. Games can annotate their own
phases, and can record more frame streams alongside the engine's stream.

### Heap measurements

The heap measurements count the bytes requested from Ebe's core allocator, across all
threads. Each completed frame has these values:

- the live bytes at its end,
- the peak of live bytes during the frame,
- the bytes allocated,
- the number of allocations.

A successful resize counts its full requested new size and one allocation. Overlapping
streams can report the same heap activity in their own time windows. Region medians use
completed frames, and heap medians use completed frames with valid heap measurements.

To try a recording with three regions and two streams, run these commands from the
repository root:

```sh
cd examples/trace_frames
ebe run --trace
ebe inspect trace .ebe/traces/trace_frames.ebetrace
ebe inspect --serve --trace .ebe/traces/trace_frames.ebetrace
```

## Exports

To open a trace in other viewers, export it:

```sh
ebe inspect trace .ebe/traces/app.ebetrace --format perfetto -o app.pftrace
ebe inspect trace .ebe/traces/app.ebetrace --format chrome-json -o app.json
```

The Perfetto file is a streamed protobuf, about 34 bytes per event. Open it at
<https://ui.perfetto.dev>. The browser UI cannot open traces larger than about 2 GiB. For
larger traces, run `trace_processor --httpd app.pftrace` from the Perfetto releases and
open the UI, which then uses that process.

Chrome JSON files are larger, and Perfetto refuses JSON files larger than about 1 GiB. Use
this format for tools that need JSON.
