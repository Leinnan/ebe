# Inspector (`ebe inspect`)

Part of the technical review of Ebe at commit 57414ae; see [README.md](README.md) for the method, the verdict scale and the index of all findings. Directory names such as `insp/probe` are the reviewer's temporary probe projects; they are not kept, and every finding carries the sources it needs.

**Command line, exports, traces, MCP.** Reviewed at `main`, commit 57414ae (`ebe --version` prints `57414ae6cd51`), Cranelift build
`target/debug/ebe`, on macOS arm64. Work started on 30e6f6f; after the target moved, every
reproduction below was run again with the 57414ae binary and a fresh daemon, and the output
pasted is from that run. The inspector's analysis code (`crates/ebe-engine/src/inspect.rs`,
`inspect_calls.rs`, `crates/ebe-mir/src/inspect.rs`, `crates/ebe-inspect/src/*.rs`) is
byte-identical in the two commits; `main` adds the trace catalog endpoints to `--serve`.

All repro projects are under the work directory `insp/` (written `insp/<project>` below).
A private `EBE_CACHE_DIR` under `insp/cache` was used after the shared cache was found
corrupted by another experiment.

Ground truth came from probe programs whose call graph, timings and complexity are known:
`insp/probe` (5 packages plus a path dependency, 74 non-test functions, one construct per
function), small single-purpose projects (`insp/r1_ids` … `insp/r9_hot`), a copy of
`examples/inventory` (`insp/inv`), a copy of `examples/trace_frames` (`insp/tf`), and a
generated project `insp/big` (30 packages × 40 files × 25 functions = 30,000 functions and
43,599 known call edges, generator `insp/tools/gen_big.py`, truth in `insp/big/truth.json`).

**Web UI (`--serve`).** Checked by driving the UI in a browser at 1500x1100 against: a three-package probe program
with a known call graph (trait with two impls and a default method, `Box<dyn Trait>`, generic
functions, closures, a function pointer, a `Drop` impl, recursion, a spawned thread, `?` with
error wrapping, one `#[test]`), with `--diff HEAD`, a recorded trace and `--coverage
.ebe/coverage/lcov.info` loaded; a copy of `examples/trace_frames`; the same probe with
`--scope all` (40 packages, 130 files, 4,405 functions); and a 22.8-million-event trace
(32.8 MiB). All of it on 57414ae.

## Inventory and verdicts

**Command line, model, exports, traces, HTTP API, MCP**

| Feature | Verdict | Checked | Findings | One-line note |
|---|---|---|---|---|
| Graph model: direct calls between named functions | Solid | ran | none | 30,000 functions: 0 missing and 0 false edges against the generator's truth; deterministic |
| Graph model: calls in closures (passed, stored, returned, `thread::spawn`) | Solid | ran | none | Attributed to the enclosing function, flagged `in_closure` |
| Graph model: trait static dispatch and `dyn` calls | Broken | ran | INSP-002 | Edge goes to the trait declaration or to `<indirect>`; never to an impl; queries then answer "no path" |
| Graph model: implicit calls (`Drop`, static initializers) and function-pointer use | Partial | ran | INSP-003 | No edges at all; such functions look dead |
| Graph model: operator overloads, `for` over a user iterator, `defer`, recursion, generics, methods of other packages, calls into `core` | Usable, with gaps | ran | INSP-001 | Edges present and right; trait-impl targets are named `pkg::add`, `pkg::next` without their type |
| Symbol ids and name resolution | Broken | ran | INSP-001, INSP-012 | Trait-impl methods get `pkg::name#N`; ids shift when an impl is added; an ambiguous name can resolve silently |
| Behaviour on a project that does not compile | Partial | ran | INSP-005 | `check` says incomplete (exit 2); every other query answers from a partial graph with exit 0 and no warning |
| `inspect graph --format json` | Usable, with gaps | ran | INSP-002, INSP-015 | Complete dump, 40 MB for 30k functions in 0.5 s; `--level` accepted and ignored |
| `inspect graph --format mermaid` (packages / calls / types) | Usable, with gaps | ran | INSP-009 | Packages level is useful; calls level is 73,601 lines on the big project and drops indirect calls |
| `inspect graph --format dot` (packages / calls / types) | Usable, with gaps | ran (not rendered: no graphviz installed) | INSP-009 | Different edge set from Mermaid for the same graph |
| `inspect graph --format scip` | Facade | ran | INSP-010 | SCIP-shaped JSON; no SCIP tool reads JSON, symbol strings are not SCIP grammar |
| `--scope project\|deps\|all` | Usable, with gaps | ran | INSP-015 | Works for graph queries; `flow` ignores it; out-of-scope callees appear as dangling ids |
| `inspect callers` / `callees` (text, JSON, `--depth`) | Usable, with gaps | ran | INSP-002, INSP-003, INSP-005, INSP-012 | Exact for direct calls at any scale; silently incomplete through traits, pointers, drops |
| `inspect path` | Usable, with gaps | ran | INSP-002 | Right when a direct chain exists; "no call path found" is not trustworthy |
| `inspect hotspots` | Partial | ran | INSP-004, INSP-008 | Complexity column is wrong for any function with an early return or `?`; list capped at 50 silently |
| `inspect check`: `max_function_complexity` | Partial | ran | INSP-004 | Enforces the wrong number |
| `inspect check`: `[[inspect.rules.deny]]` | Usable, with gaps | ran | INSP-007 | Detects import/direct-call edges, good message and site; a rule naming `root` or a misspelt package passes silently |
| `inspect check`: `no_package_cycles` | Facade | ran | INSP-011 | The compiler already rejects import cycles; the rule can only fire on a project that does not build |
| `inspect check`: config validation, exit codes, JSON | Solid | ran | none | Unknown keys, wrong types, missing fields are errors with exit 2; 0/1/2 as documented |
| `inspect diff` (pretty / markdown / JSON) | Partial | ran | INSP-001, INSP-002, INSP-006, INSP-020 | Body, signature, closure, struct, add/remove classified right; moved functions and trait impls are misreported |
| `inspect diff`: blast radius | Partial | ran | INSP-002, INSP-003 | Right along direct calls; empty for a changed trait impl |
| `inspect diff`: review clusters | Usable, with gaps | ran | INSP-014 | Connected components of changed symbols titled by package; priority is an unexplained weighted sum |
| `inspect diff`: refs, dirty tree, non-git | Usable, with gaps | ran | INSP-013 | Always compares a commit with the saved working tree; errors are raw `git` messages |
| `inspect flow` (pretty / mermaid / JSON) | Usable, with gaps | ran | INSP-015 | CFG and ownership events were correct on every function checked; text is raw MIR |
| Dataflow slice (MCP `inspect_slice`, HTTP `/api/slice`) | Solid | ran | INSP-015 | Backward/forward slices correct on hand-checked functions incl. control dependence and `&mut` through a call; no CLI subcommand |
| `inspect errors` (pretty / mermaid / JSON) | Usable, with gaps | ran | INSP-016 | Construction, `?`, match, discard found across packages; every `?` is also reported as a construction; header count is wrong |
| Trace recording (`--trace`, limit, paused, exclude hint, panic) | Solid | ran | INSP-017 | Counts and timings match known sleeps; cap, panic and pause all announced correctly |
| `.ebetrace` format vs `docs/trace-format.md` | Solid | ran | none | An independent parser written from the document reads real files, including frames/regions |
| `inspect trace` summary (pretty / JSON) | Solid | ran | none | 40 M events summarised in 1.1 s; warnings for cap, open calls, missing map, cut file |
| `inspect trace --format perfetto` / `chrome-json` | Solid | ran (structure parsed; not opened in ui.perfetto.dev) | none | Valid protobuf, begin/end counts equal the summary's |
| Frames and regions (`trace_frame`, `trace_region`) | Solid | ran | none | `examples/trace_frames` copy: 22 frames, 3 regions, per-region medians as expected |
| Coverage ingestion (`--coverage lcov.info`) | Solid | ran | none | Covered lines and per-symbol hits match the 4 lines the tests execute |
| Coverage ingestion (`--coverage .ebe/coverage/counted`) | Unverified | read code only | none | Not run |
| HTTP API: `/api/meta`, `/revision`, `/graph`, `/flow`, `/calls`, `/slice`, `/errors`, `/diff`, `/source`, `/coverage` | Solid | ran | INSP-002, INSP-005 | Same data as the CLI; bad parameters give 400/404 with a reason; live reload works |
| HTTP API: `/api/trace*`, `/api/traces`, `POST /api/trace/load` (new on main) | Solid | ran | none | Catalog limited to `.ebe/traces`, symlinks and traversal refused, POST needs a custom header |
| HTTP server security (bind address, file serving) | Solid | ran | none | Binds 127.0.0.1 only; `/api/source` serves workspace sources only; no CORS headers |
| `inspect mcp`: protocol | Usable, with gaps | ran | INSP-018 | initialize, tools/list, ping, tools/call work; exits on EOF; malformed JSON gets no reply |
| `inspect mcp`: 10 tools | Usable, with gaps | ran | INSP-018, INSP-002, INSP-005 | Results equal the CLI's JSON; fresh after edits; no size limit (3.8 MB for one call) |
| Output determinism | Solid | ran | none | Two runs of graph JSON on 30k functions are byte-identical |
| Broken pipe on stdout | Usable, with gaps | ran | INSP-019 | `ebe inspect graph --format json \| head` ends in a Rust panic message |

**Web UI**

| Feature | Verdict | Checked | Findings | One-line note |
|---|---|---|---|---|
| Server start, live reload on save, scope selector, symbol search | Solid | ran | none | Revision bumps within seconds of a save; search index follows; `--scope all` loads in 1-2 s |
| Behaviour on a project that does not compile | Solid | ran | none | Banner "Analysis incomplete (3 diagnostics)", partial model stays usable (better than the CLI, see INSP-005) |
| Architecture: summary tiles, package dependency map | Usable, with gaps | ran | INSP-026 | Clear on 3 packages; at 40 packages a scroll-only hairball without zoom, fit or filter |
| Architecture: hotspot table | Partial | ran | INSP-004, INSP-014, INSP-026 | Wrong complexity inherited from the model; top 20 only; at scale the ranking is "most-called helper" |
| Architecture: package panel | Usable, with gaps | ran | INSP-001, INSP-003 | Lists symbols with cc and in/out; two `area` methods are indistinguishable; a function used only through a pointer shows 0/0 |
| Call Explorer: graph (depth 1-4, filters) | Usable, with gaps | ran | INSP-002, INSP-003, INSP-027 | Readable, announces hidden nodes; inherits the model's blind spots; some labels disagree |
| Call Explorer: outline | Usable, with gaps | ran | INSP-027 | Calls in source order with lines; a function passed as a closure argument is listed as a call, one passed as a pointer is not |
| Call Explorer: source pane, editor links | Solid | ran | none | Highlights the function and call lines; VS Code / Zed links present (not followed) |
| Types & Traits: list and filters | Usable, with gaps | ran | INSP-022 | Declarations are listed; enum rendering is raw (`Parse Tuple (pub 0: ParseError) = 0`) |
| Types & Traits: relationship diagram | Facade | ran | INSP-022 | Grid with straight lines that pass behind unrelated boxes; reads as relations that do not exist |
| Semantic Diff view | Partial | ran | INSP-020, INSP-025, INSP-001, INSP-006 | Classification is wrong after any line shift; no before/after source |
| Flow & Slice: CFG diagram | Partial | ran | INSP-023 | One statement per block shown, the rest dropped silently; grid layout with crossing edges |
| Flow & Slice: ownership lifecycle table | Solid | ran | none | Created/moved/dropped events per line were right, including the drop on the `?` path |
| Flow & Slice: slice by clicking a local | Solid | ran | none | Line-level slice of `k` in the probe was right in both directions |
| Flow & Slice: error propagation view | Usable, with gaps | ran | INSP-016, INSP-022 | Real propagation rows are right; `?` rows doubled as "constructs", iterator `next` shown as error handling |
| Trace: recording picker (new on main) | Solid | ran | none | Lists `.ebe/traces`, loads in the background, shows the active recording |
| Trace: timeline, flame graph, functions table, selected call | Solid | ran | INSP-024 | Correct counts (3,370 `fib` calls = 177 + 3,193), instant at 22.8 M events |
| Trace: frames and regions | Solid | ran | none | 11 frames and 3 regions of `examples/trace_frames`, heap columns filled |
| Trace: dynamic edges, package call sequence | Usable, with gaps | ran | INSP-024 | Shows the edges the static graph misses, but with mangled names and a meaningless time for recursion |
| Coverage overlay | Facade | ran | INSP-021 | One percentage and a tint on package boxes; per-line data is served and never drawn |

## Assessments

### What the inspector is good at today

Three parts are real and I would use them on a real program. (1) The **direct call graph**:
on the generated 30,000-function project every one of the 43,599 known edges is present
and nothing is invented; `callers pkg00::f_00_00 --depth 50` returns exactly the 16,058
transitive callers the generator predicts in 0.36 s. (2) **Runtime traces**: recording,
the binary format, its documentation, the summary and the Perfetto export all agree with
each other and with timings I control. (3) **Dataflow slices and ownership events**: on
hand-checked functions with moves, conditional drops, loops and a `&mut` passed to a
call, every statement in the slice belongs and none is missing.

### Where it misleads

The call graph stops at every indirection, and no query says so. A call through a trait
method goes to the trait's declaration (`Shape::area`), a `dyn` or function-pointer call
goes to a node called `<indirect>`, and `Drop` and static initializers produce no edge.
`callers`, `callees`, `path` and the diff's blast radius ignore these, so they report
"(none)" or "no call path found" (exit 1) for code that demonstrably runs (INSP-002,
INSP-003). In a language where traits are the main abstraction that is the common case,
not the edge case. The second systematic error is cyclomatic complexity: it is computed as
E − N + 2 over a CFG with many return blocks, so each early `return` and each `?` lowers
the number by one. All 30,000 generated functions (one `if … return`) are reported as 1;
the true value is 2 (INSP-004). `hotspots` and `max_function_complexity` are built on it.
The third is symbol identity for trait-impl methods (INSP-001), which makes `diff` report
an untouched method as added and a new one as modified.

### `callers` / `callees` / `path` against grep and the editor

Question tried: "who ends up calling `Store::take`?" in the inventory copy. `grep -rn
"take(" src` shows the four call lines at once, including lines 28 and 29 that `callers`
leaves out (it prints one site per caller). `callers take --depth 5` adds what grep cannot:
the callers are resolved (a `take` of another type would not match) and transitive.
For a free function in the big project the inspector wins clearly (16,058 transitive
callers, exact). For `square_area` in `insp/r2_edges`, called only through `impl Shape for
Square`, grep finds the `impl` in one step and a reader follows `s.area()`; the inspector
says the function has one caller, `area`, and that `main` cannot reach it. So: faster and
correct for direct calls, wrong without warning through traits.

Symbols are resolved by id, qualified name, `::suffix` or bare name. Unknown names are an
error (exit 1) and most ambiguous names list candidates (exit 1). Exceptions: two symbols
with the same *qualified* name (two impls of one trait method) resolve silently to the
first (INSP-012), and a struct or static is accepted and answered with "(none)".
`--depth 0` prints "(none)" rather than rejecting the value.

### `graph`

JSON is the complete model and is what the other formats and tools are derived from; it
parses, is deterministic and scales (40 MB, 0.5 s, 280 MB peak for the client on 30k
functions; `--scope all` adds `core`: 51 MB, 2.3 s). The packages-level Mermaid/DOT
diagram is the one diagram that supports a decision (who depends on whom, with call and
import counts). The calls-level diagram is decoration beyond a few dozen functions: 73,601
lines on the big project, 6 KB even on the probe, with no way to select a subgraph.
Mermaid and DOT disagree on the same graph (probe: 83 vs 107 edges) because each filters
differently (INSP-009). Mermaid syntax was checked by inspection only; DOT was not
rendered because graphviz is not installed.

### `hotspots`

Fan-in and fan-out match the true distinct direct callers/callees for the ten functions
checked (they include test callers and self-recursion, which is defensible). The score is
`cyclomatic × (fan_in + 1) + lines / 4`: no threshold, no documentation in the output, and
its main factor is the broken complexity number. On `--scope all` the top entries are
`core::String::push_str` and `core::as_str` (complexity 1, fan-in 400), which is not a
hotspot in any useful sense. Hand-computed complexity for ten probe functions: correct for
`cc1` (1), `cc3` (3), `cc_loop` (3), `cc_logic` (4), `cc_match` (4), `cc_for` (4),
`cc_nested` (5); wrong for `cc2` (reported 1, true 2), `cc_try` (1, true 3), `cc_drop` (1,
true 2): every function with more than one exit.

### `check`

Configuration handling is the best-engineered part: `deny_unknown_fields` everywhere, so a
misspelt key, a wrong type, a negative limit or a missing `to` gives a TOML error with
line and column and exit 2. Violations carry the rule, a readable message, the user's
`reason`, and the file and line of the first import or call. Exit codes 0/1/2 work as
documented. Weak points: patterns are not validated against existing packages (INSP-007),
only one site per package pair is reported, a call that reaches another package through a
trait impl is not a dependency, and `no_package_cycles` is vacuous (INSP-011). While a
daemon is running and the manifest becomes invalid, the output lists the rules of the last
valid manifest under the "Audit incomplete" banner; a fresh daemon reports only the error.

### `diff`

Tested in a git repository with eleven known edits (`insp/diffrepo`, first run on 30e6f6f,
key cases re-run on 57414ae in `insp/r1_ids` and `insp/r6_move`). Right: body-only change
(`[M]`), signature change (`[S]` plus the adapted caller as `[M]`), change inside a
closure (enclosing function `[M]`), added struct field (`[S]` on the struct, `[M]` on its
constructor), deleted function, new file, comment/blank-line-only change ("1
cosmetic-only collapsed"), clean tree (0 changes), bad ref and non-git directory (exit 1).
A rename is reported as one removal and one addition, which is acceptable. Wrong: a
function moved to another file of the same package is a "behavior change", and so are its
unchanged callers (INSP-006); adding a trait impl relabels existing impl methods
(INSP-001); a changed trait-impl method has an empty blast radius (INSP-002). A change in
a path dependency is invisible at the default scope and appears with `--scope deps`; this
follows from the documented scope but the output does not hint at it. The header line
"N indirect or trait-dispatch sites across both snapshots" is the only caveat about
missing edges, as a count for the whole workspace. The pretty format omits review
clusters and prints `(cc +0)` on every line; the blast-radius list stops at 20 entries
(Markdown says "Top 20", pretty does not; the total is in the header). Each base commit
is extracted in full (`git archive` of the whole repository) under
`.ebe/inspect-base-v2/<sha>` and is never pruned (`crates/ebe-engine/src/inspect_diff.rs:468`,
read code only for the absence of cleanup).

### `flow` and slices

Ownership events were checked against a program that prints from `Drop` (`insp/flow`):
every Created/Moved/Cloned/Dropped event corresponds to what happens, including the
conditional drop of a value that is moved on one branch. The pretty text is a MIR dump
(`_3@0.0`, `forget _3`, `discriminant(_3)`, terminator printed before the block's
statements): useful to someone who knows the compiler, hard for anyone else; a
conditional drop is listed as a plain "Dropped" after a "Moved" of the same variable.
A three-line function with two `?` is 11 blocks. Slices are right and are the more
valuable feature, but they are reachable only by byte offset through MCP, HTTP and the
editor: the CLI help promises "dataflow slices" and has no subcommand for them
(INSP-015). They are intraprocedural, as documented.

### `errors`

Against the probe's known error paths: construction sites (`Err(..)`, `None`) are found
with the right lines; `?` propagation edges are right across packages; `match` is
"handled", `let _ =` is "discarded", `.unwrap()` is "unresolved". Problems: every `?` is
additionally listed as "constructs" in the propagating function whether or not it wraps
the error; automatic wrapping is not marked as such; the header counts every function
with any event as a "fallible function" (15 reported, 9 actually return `Result`/`Option`);
`Option` returned by an iterator's `next` in a `for` loop is listed as an error handled
by the loop; non-fallible nodes are labelled `(handled)` even when they discard
(INSP-016).

### Traces

`insp/tr` sleeps for known times. Summary: `leaf_a` 3 calls ≈ 3 × 30 ms, `leaf_b` 5 calls
≈ 5 × 10 ms, recursion depth 5 counted once for inclusive time, two worker threads of 40
and 60 ms, 68 events = 2 × 34 calls: all as expected. Overhead on a 20 M-call loop:
48 ms untraced, 605 ms traced (about 28 ns per call, as the docs say), 57.5 MiB = 1.5
bytes per event, and `ebe run` suggests the `--trace-exclude` flag that removes 99% of
the events. A 1 MiB limit is reported by `ebe run` and as a warning in the summary; a
panic leaves a readable file with "2 calls had not returned"; `--trace-paused` records
only between `trace_resume()` and `trace_pause()`; a file cut at 300 bytes loads with a
"did not finish" warning; a missing map gives `fn#…` names and a warning.
`insp/tools/ebetrace.py`, written only from `docs/trace-format.md`, parses the real files
(headers, thread, events with slot definitions, end block, stream/frame/region blocks)
and its event counts equal the inspector's. `insp/tools/pftrace.py` walks the Perfetto
protobuf: begin/end counts equal the summary's, timestamps are monotonic per track, the
two unreturned calls of the panic run stay open. Minor: the "Package sequence" section
supports no decision I can think of; trace `symbol_id`s are linker symbols
(`_E2645759278_322220_leaf_a`), not graph ids (`root::leaf_a`); spawned threads have empty
names; after the size limit the program does not run "at full speed" (INSP-017).

### MCP server

Ten tools, each a thin wrapper over the same functions as the CLI; results compared equal
to the CLI's JSON for callers, callees, hotspots, check, flow and errors. A file edited
while the server runs is reflected in the next call. The server exits with status 0 when
stdin closes. It always answers `protocolVersion: "2024-11-05"`, advertises only `tools`,
and returns -32601 for `resources/*`, `prompts/*` and unknown methods. Bad arguments
(missing `symbol`, non-integer `depth`, bad `scope`) come back as `isError: true` with a
clear text; unknown argument names are ignored. Gaps (INSP-018): no reply at all to
malformed JSON or a batch array; results are pretty-printed JSON text with no size bound
(`inspect_callers` depth 50 on the big project: 3.8 MB; `inspect_architecture`: 94 KB for
31 packages; `inspect_error_flow` with scope `all`: 952 KB); tool descriptions do not
mention that trait and indirect calls are not followed, so `inspect_path` returning
`{"path": null}` reads as proof of unreachability; `inspect_slice` needs a byte offset,
which an agent has to compute.

### HTTP API

Every endpoint in `crates/ebe/src/inspect.rs` was called with good and bad parameters on
57414ae. The server binds 127.0.0.1 only (checked with `lsof`). `/api/source` answers
only for logical workspace paths (`src/…`, `<dep>/…`, `core/…`); absolute paths, `..`
sequences, percent-encoded slashes, `ebe.toml` and files under `.ebe/` all give 404.
`base_commit` must be a full hex SHA. `POST /api/trace/load` requires the
`X-Ebe-Inspect: 1` header (403 otherwise), accepts only names from the `.ebe/traces`
catalog, and refuses a symlink placed there. Non-GET methods give 405. Editing a source
file bumps `/api/revision` and the next `/api/graph` contains the new function.
`--coverage`, `--trace` and `--diff` preloads show up in `/api/meta`. There is no `Host`
header check, so a DNS-rebinding page could read sources from a running inspector; I did
not file this separately. The data has the same gaps as the CLI's (INSP-002, INSP-005).

### The web UI

**What question does each view answer, and is it better than grep or the editor?**

- *Trace & Coverage (trace part)* is the strongest view and a real tool. "Where does the time
  go, on which thread, in which frame" is answered in seconds, the numbers agree with the
  program (call counts were checked by hand), and it stays instant on a 22.8-million-event
  recording because the server sends only what a pixel can show (it says so: "calls shorter
  than 241 µs hidden"). The frames and regions panel is the kind of thing games need. Nothing
  in an editor does this.
- *Call Explorer* answers "what does this call and who calls it" faster than find-references
  for direct calls, and the outline (calls in order, nested in loops and branches) is a good
  idea well executed. Its answer is only as good as the model: trait and `dyn` calls stop at
  the trait (INSP-002), drops and function pointers are absent (INSP-003). A user cannot see
  that from the view; "0 callers" looks the same for dead code and for a function that runs.
- *Flow & Slice* has one very good part (the slice and the ownership table: "where does this
  value come from, where is it dropped") and one weak part (the CFG picture).
- *Semantic Diff* is the view with the most promise and the least trust today: it flagged
  untouched functions as "behavior_changed" in every experiment that shifted a line
  (INSP-020), and it shows no source, so a reviewer still opens `git diff` next to it.
- *Architecture* is a pleasant summary for a small project and decoration at scale.
- *Types & Traits* and the *coverage overlay* support no decision as they are.

**Scale.** Loading 4,405 functions takes 1-2 s and the tables stay responsive. The limits
are visual: fixed-size graph boxes that scroll, no zoom. The call graph announces what it
hides ("N more nodes are hidden"); the hotspot table (top 20) and the CFG blocks do not.

## Findings

### INSP-001: Trait-impl methods get ids `pkg::name#N`; the diff then reports untouched methods as added and new ones as modified

- Status: fixed. Checked at 6415328d on 2026-12-22. Tests `trait_impl_methods_are_named_by_their_type_and_trait` and `diff_after_a_new_impl_lists_only_what_was_added` pass.
- Severity: critical
- Kind: bug
- Feature: Symbol ids and name resolution; `inspect diff`
- Checked: ran

**Evidence**

`src/main.ebe`, committed as the base:

```ebe
trait Shape {
    fn area(&self) -> i64;
}

struct Circle {
    r: i64,
}

struct Square {
    side: i64,
}

impl Shape for Circle {
    fn area(&self) -> i64 {
        3 * self.r * self.r
    }
}

impl Shape for Square {
    fn area(&self) -> i64 {
        self.side * self.side
    }
}

fn helper(x: i64) -> i64 {
    x + 1
}

fn main() {
    let c = Circle { r: 1 };
    let s = Square { side: 2 };
    println("{}", c.area() + s.area() + helper(1));
}
```

Commands (Cranelift build; `git init`, commit, then):

```
$ ebe inspect graph --format json     (ids of the functions, extracted with a script)
  root::Shape::area | kind method | qualified Shape::area | line 2 | fn area(&self) -> i64
  root::area#0 | kind fn | qualified area | line 14 | fn area(&self) -> i64
  root::area#1 | kind fn | qualified area | line 20 | fn area(&self) -> i64
  root::helper | kind fn | qualified helper | line 25 | fn helper(x: i64) -> i64
  root::main | kind fn | qualified main | line 29 | fn main()
```

Neither id nor signature says which is `Circle`'s and which is `Square`'s; `kind` is `fn`,
not `method`. Text output prints both as `area` (or `shapes::area` in a package).

Now insert, above `struct Circle`, a new type with its impl, and move `helper` unchanged
into a new file `src/helper.ebe` (see INSP-006 for the move on its own):

```ebe
struct Tri {
    b: i64,
}

impl Shape for Tri {
    fn area(&self) -> i64 {
        self.b
    }
}
```

```
$ ebe inspect diff HEAD
Semantic diff: HEAD -> WORKING_TREE
  Base commit 9360312bb8fe1c142834126eab98e974ecb5cd2f, saved revision 2, scope Project
  Impact follows resolved static calls in both snapshots (0 indirect or trait-dispatch sites across both snapshots).
  5 meaningful symbol change(s), 0 cosmetic-only collapsed, 0 blast-radius caller(s), 0 new violation(s)
  [+] Tri                                  src/main.ebe:5 (cc +0)
  [+] area                                 src/main.ebe:30 (cc +1)
  [M] area                                 src/main.ebe:10 (cc +0)
  [M] helper                               src/helper.ebe:1 (cc +0)
  [M] main                                 src/main.ebe:35 (cc +0)
[exit 0]
$ ebe inspect diff HEAD --format json     (id, change, file, line)
  root::Tri added src/main.ebe 5
  root::area#2 added src/main.ebe 30
  root::area#1 behavior_changed src/main.ebe 10
  root::helper behavior_changed src/helper.ebe 1
  root::main behavior_changed src/main.ebe 35
```

Line 30 is `Square`'s `area`, which was not touched, reported as added. Line 10 is the
new `Tri::area`, reported as a behavior change of an existing function. The true diff is
two additions (`Tri`, its `area`).

Cause: `build_symbol_ids` in `crates/ebe-engine/src/inspect.rs:229-246`. The branch that
would produce `pkg::Type::Trait::method` requires `sig.parent` to be an ADT; for
trait-impl methods it falls through to `format!("{prefix}::{}", sig.name)` (line 245) and
the duplicates are then numbered `#0, #1, …` in `DefId` order (the reason `parent` is
empty for these methods is a guess; `sig.self_ty` and `sig.trait_impl` are available).
The symbol kind is derived from the same fields (`SymbolKind::Fn`).

**Expected**
Ids such as `root::Circle::Shape::area` (the form the code already intends), kind
`method`, and a diff that lists `Tri` and `Tri`'s `area` as added and nothing else.

**Suggested direction**
Derive the type part from `sig.self_ty` / the impl's `self_ty` when `parent` is absent
(covers impls for primitives and generic types too). Keep `#N` only for true duplicates
and make the ordinal independent of declaration order (for example a hash of the impl's
self type).

**Acceptance criteria**
- In the project above the two impl methods have distinct, type-bearing ids and kind `method`.
- After adding `impl Shape for Tri`, `ebe inspect diff HEAD --format json` lists exactly
  the added symbols of `Tri`; no existing `area` appears.
- `ebe inspect callers area` in that project is an "ambiguous symbol" error listing all three.
- A test in `crates/ebe-engine/tests/inspect.rs` covers two impls of one trait method in one package.

**Size**: M
**Related**: INSP-006, INSP-012

### INSP-002: Calls through traits and `dyn` never reach an impl, and `callers`/`path`/blast radius answer as if the graph were complete

- Status: fixed. Checked at 6415328d on 2026-12-22. Tests `calls_through_traits_and_dyn_lead_to_the_impls` and `queries_follow_trait_dispatch_and_say_what_they_could_not_follow` pass.
- Severity: critical
- Kind: bug
- Feature: Graph model: trait static dispatch and `dyn` calls; `callers`, `path`, `diff` blast radius, MCP `inspect_path`
- Checked: ran

**Evidence**

`src/main.ebe` (also used by INSP-003):

```ebe
trait Shape {
    fn area(&self) -> i64;
}

struct Circle {
    r: i64,
}

struct Square {
    side: i64,
}

impl Shape for Circle {
    fn area(&self) -> i64 {
        circle_area(self.r)
    }
}

impl Shape for Square {
    fn area(&self) -> i64 {
        square_area(self.side)
    }
}

fn circle_area(r: i64) -> i64 {
    3 * r * r
}

fn square_area(s: i64) -> i64 {
    s * s
}

fn static_area<T: Shape>(s: &T) -> i64 {
    s.area()
}

fn dyn_area(s: &dyn Shape) -> i64 {
    s.area()
}

struct Guard {
    id: i64,
}

impl Drop for Guard {
    fn drop(&mut self) {
        drop_hook(self.id);
    }
}

fn drop_hook(id: i64) {
    println("dropped {}", id);
}

fn uses_guard() -> i64 {
    let g = Guard { id: 1 };
    g.id
}

static LIMIT: i64 = init_limit();

fn init_limit() -> i64 {
    println("init_limit runs");
    42
}

fn double(x: i64) -> i64 {
    println("double runs");
    x * 2
}

fn apply_ptr(f: fn(i64) -> i64, x: i64) -> i64 {
    f(x)
}

fn main() {
    let c = Circle { r: 1 };
    let s = Square { side: 2 };
    let a = static_area(&c) + static_area(&s) + dyn_area(&s);
    let b = uses_guard();
    let d = apply_ptr(double, 4);
    println("{}", a + b + d + LIMIT);
}
```

```
$ ebe run
dropped 1
double runs
init_limit runs
62
$ ebe inspect path main square_area
no call path found from `main` to `square_area`
[exit 1]
$ ebe inspect callers square_area --depth 9
Callers of root::square_area (depth <= 9):
  hop 1  area                                  src/main.ebe:21  (Direct)
[exit 0]
```

`square_area` runs twice (`static_area(&s)` and `dyn_area(&s)`). The non-`core` call edges
of the JSON graph show why:

```
  root::area#0 -> root::circle_area direct L15
  root::area#1 -> root::square_area direct L21
  root::dyn_area -> <indirect> closure_or_dyn L38
  root::main -> root::dyn_area direct L79
  root::main -> root::static_area direct L79
  root::static_area -> root::Shape::area trait_dispatch L34
```

The trait-dispatch edge ends at the declaration `Shape::area`; the `dyn` call ends at the
pseudo-node `<indirect>`; nothing links either to `area#0`/`area#1`. The MCP tool gives
`{"path": null}` with `isError: false` for the same query. In `ebe inspect diff`, a body
change of `impl Shape for Square { fn area }` produced no blast-radius entry for
`static_area`, `dyn_area` or their callers (first observed in `insp/diffrepo`); the only
hint is the workspace-wide header count "N indirect or trait-dispatch sites".

Cause: `body_calls` in `crates/ebe-engine/src/inspect_calls.rs:235-246` maps
`Callee::TraitFn` to the trait method's `DefId` and `Callee::Ptr`/`Value` to `Indirect`;
`callers`, `callees` and `shortest_path` in `crates/ebe-inspect/src/query.rs` then walk
only edges between symbol ids.

**Expected**
Either the edge set includes "may call" edges from a trait method declaration to each of
its impls in scope (marked as such), or every answer that crossed or stopped at a
trait/indirect site says so. "No call path found" must not be printed when the search
passed unresolved call sites.

**Suggested direction**
Add `TraitImpl`-kind call edges from each trait method to the impl methods (the type
graph already has `TraitImpl` edges), let `callers`/`callees`/`path`/blast radius follow
them and label the hop ("via impl of Shape::area"). For `dyn` calls the callee's trait
method is known from the vtable slot: use the same mechanism. For closures and function
pointers, print "N indirect call sites not followed" with the result and return a
distinct status from `path` ("unknown" rather than "none").

**Acceptance criteria**
- `ebe inspect path main square_area` in the repro prints a path through `static_area` or
  `dyn_area` and exits 0.
- `ebe inspect callers square_area --depth 9` lists `static_area`, `dyn_area` and `main`,
  each marked as reached through trait dispatch.
- A changed trait-impl method has the generic/`dyn` callers in its blast radius.
- When a query result may be incomplete because of indirect sites, text, JSON and MCP
  outputs carry an explicit flag.

**Size**: L
**Related**: INSP-001, INSP-003, INSP-018

### INSP-003: Implicit and by-reference uses produce no edge: `Drop`, static initializers, functions passed as pointers

- Status: fixed. Checked at 6415328d on 2026-12-22. Tests `drops_function_values_and_static_initializers_are_edges` and `destructors_function_values_and_statics_are_reached_from_main` pass.
- Severity: high
- Kind: missing capability
- Feature: Graph model: implicit calls and function-pointer use
- Checked: ran

**Evidence**

Same source and `ebe run` output as INSP-002 (`dropped 1`, `double runs`, `init_limit
runs` are all printed). Queries:

```
$ ebe inspect callers drop_hook --depth 9
Callers of root::drop_hook (depth <= 9):
  hop 1  drop                                  src/main.ebe:47  (Direct)
[exit 0]
$ ebe inspect callees uses_guard
Callees of root::uses_guard (depth <= 2):
  (none)
[exit 0]
$ ebe inspect callers init_limit
Callers of root::init_limit (depth <= 2):
  (none)
[exit 0]
$ ebe inspect callers double --depth 9
Callers of root::double (depth <= 9):
  (none)
[exit 0]
```

Three functions that run are shown with no caller: `drop` (called when `g` goes out of
scope in `uses_guard`; `ebe inspect flow uses_guard` does show the `drop g` terminator),
`init_limit` (the initializer of `static LIMIT`, used by `main`), and `double` (passed to
`apply_ptr`). Anyone using `callers` to decide whether code is dead, or `diff` to see who
is affected by a change in `double`, gets the wrong answer.

Cause: `body_calls` (`crates/ebe-engine/src/inspect_calls.rs:233-247`) only looks at
`Term::Call`; drop terminators, static initializer bodies and operands that name a
function are not visited.

**Expected**
Edges of their own kinds: `uses_guard -> Guard's drop` (implicit drop), `LIMIT ->
init_limit` plus `main -> LIMIT` (or `main -> init_limit` marked "static init"), and
`main -> double` marked "address taken".

**Suggested direction**
In `body_calls`, also emit an edge for `Term::Drop` of a type with a `Drop` impl (and for
drop glue of types containing one), for function constants appearing in operands, and
for the initializer body of each static, attributed to the static symbol. Give them
distinct `CallKind`s so the UI can hide them.

**Acceptance criteria**
- In the repro, `callers drop_hook --depth 9` reaches `uses_guard` and `main`.
- `callers init_limit` and `callers double` are not empty and say how the function is reached.
- `callees uses_guard` lists the drop.
- Hotspot fan-in/fan-out document whether these kinds are counted.

**Size**: M
**Related**: INSP-002

### INSP-004: Cyclomatic complexity drops by one for every early `return` and every `?`

- Status: fixed. Checked at 6415328d on 2026-12-22. Test `complexity_counts_the_decisions_however_the_function_returns` passes.
- Severity: high
- Kind: bug
- Feature: `inspect hotspots`; `inspect check`: `max_function_complexity`
- Checked: ran

**Evidence**

`ebe.toml`:

```toml
[package]
name = "r4_cc"
version = "0.1.0"

[inspect.rules]
max_function_complexity = 2
```

`src/main.ebe`:

```ebe
// 3 guard clauses with early returns: 3 decisions, cyclomatic complexity 4
fn guards(n: i64) -> i64 {
    if n == 1 { return 10; }
    if n == 2 { return 20; }
    if n == 3 { return 30; }
    0
}

// the same 3 decisions without early returns: also 4
fn chain(n: i64) -> i64 {
    let mut r = 0;
    if n == 1 { r = 10; }
    if n == 2 { r = 20; }
    if n == 3 { r = 30; }
    r
}

fn parse(n: i64) -> Result<i64, i64> {
    if n < 0 { return Err(n); }
    Ok(n)
}

// two `?`: 2 more exits, cyclomatic complexity 3
fn tries(n: i64) -> Result<i64, i64> {
    let a = parse(n)?;
    let b = parse(a - 1)?;
    Ok(a + b)
}

fn main() {
    println("{} {}", guards(2), chain(2));
    match tries(1) {
        Ok(v) => println("{}", v),
        Err(e) => println("err {}", e),
    }
}
```

```
$ ebe inspect hotspots
Hotspots in r4_cc (1 packages, 1 files, 5 functions, 0 cycles):
score    cc    in   out  lines  symbol                                location
    9     4     1     0      7  chain                                 src/main.ebe:10
    3     1     1     0      6  guards                                src/main.ebe:2
    3     2     0     7      7  main                                  src/main.ebe:30
    3     1     1     0      4  parse                                 src/main.ebe:18
    3     1     1     1      5  tries                                 src/main.ebe:24
$ ebe inspect check
Active rules: max_function_complexity(2)
1 package(s), 0 cycle(s), 1 observed rule violation(s)
  [max_function_complexity(2)] `chain` has cyclomatic complexity 4 (limit 2) (src/main.ebe:10)
[exit 1]
```

`guards` (true 4) is reported as 1 and passes the limit of 2; `parse` (true 2) and `tries`
(true 3) are 1. With ten guard clauses the reported value is still 1
(`insp/rules/src/db/db.ebe`, `guards` vs `chain`: 1 vs 11). In the generated project all
30,000 functions of the form `if x > n { return …; } x` are reported as 1.

Cause: `cyclomatic_complexity` in `crates/ebe-mir/src/inspect.rs:20-41` returns
`edges - nodes + 2` over reachable MIR blocks. That formula assumes one exit node; each
additional `Return` block removes one edge without removing a node.

**Expected**
`guards` 4, `chain` 4, `parse` 2, `tries` 3 (decision points + 1).

**Suggested direction**
Count decision points instead: for each reachable block add `successors − 1` (after
de-duplicating), plus 1; equivalently `E − N + 2` after adding an edge from every exit
block to one virtual exit. Decide and document whether compiler-inserted branches
(drop flags, bounds checks) count; preferably not.

**Acceptance criteria**
- The four functions above report 4, 4, 2, 3.
- `max_function_complexity = 2` flags `guards`, `chain` and `tries`.
- A unit test in `crates/ebe-mir` has a function with several `return`s and one with `?`.
- `docs/daemon-and-architecture.md` says what the number counts.

**Size**: S
**Related**: INSP-008

### INSP-005: On a project with a compile error, queries answer from a partial graph with exit 0 and no warning

- Status: fixed. Checked at 6415328d on 2026-12-22. Test `answers_made_from_code_with_errors_say_so_and_exit_with_2` passes.
- Severity: high
- Kind: bug
- Feature: Behaviour on a project that does not compile; `callers`, `callees`, `path`, `hotspots`, `graph`, `errors`, MCP tools, `/api/graph`
- Checked: ran

**Evidence**

`src/main.ebe`:

```ebe
fn leaf() -> i64 {
    1
}

fn a() -> i64 {
    leaf()
}

fn b() -> i64 {
    let x: i64 = "not a number";
    leaf() + x
}

fn main() {
    println("{}", a() + b());
}
```

```
$ ebe inspect check
Audit incomplete. Resolve these diagnostics before using the verdict.
  src/main.ebe:10: mismatched types: expected `i64`, found `str`
No architecture rules configured.
1 package(s), 0 cycle(s), 0 observed rule violation(s)
[exit 2]
$ ebe inspect callers leaf
Callers of root::leaf (depth <= 2):
  hop 1  a                                     src/main.ebe:6  (Direct)
  hop 2  main                                  src/main.ebe:15  (Direct)
[exit 0]
$ ebe inspect callees b
Callees of root::b (depth <= 2):
  (none)
[exit 0]
$ ebe inspect hotspots --limit 3
Hotspots in r5_broken (1 packages, 1 files, 4 functions, 0 cycles):
score    cc    in   out  lines  symbol                                location
    2     1     1     1      3  a                                     src/main.ebe:5
    2     1     1     0      1  b                                     src/main.ebe:9
    2     1     1     0      3  leaf                                  src/main.ebe:1
[exit 0]
$ ebe inspect flow b
error: function `b` has no MIR body
[exit 1]
```

`b` calls `leaf`, but because `b` has a type error it has no body in the model: `callers
leaf` omits it and `callees b` is "(none)". `check` and `diff` know the analysis is
incomplete (`graph.analysis.complete == false`); the other commands, the MCP tools
(`inspect_callers` on a file with a syntax error returned a normal result with
`isError: false`) and `/api/graph` consumers do not show it.

Cause: `crates/ebe/src/inspect.rs:339-398` (the `Callers`, `Callees`, `Path`, `Hotspots`
arms) and `crates/ebe-inspect/src/mcp.rs` call the query functions without looking at
`graph.analysis`.

**Expected**
A warning on stderr (and a field in JSON/MCP results) such as "analysis incomplete: 1
error in src/main.ebe:10; results may miss calls", and a non-zero or distinct exit status
option for scripts.

**Suggested direction**
One helper that prints `graph.analysis.diagnostics` (first few) to stderr for every
graph-based subcommand; add `"analysis": {"complete": false, …}` to the JSON of
callers/callees/path/hotspots and to the MCP results.

**Acceptance criteria**
- In the repro, `callers leaf`, `callees b`, `path main leaf`, `hotspots`, `graph`,
  `errors` each print an incompleteness warning naming `src/main.ebe:10`.
- JSON and MCP outputs of the same queries contain `complete: false`.
- A CLI test in `crates/ebe/tests/inspect_command.rs` covers it.

**Size**: S
**Related**: INSP-002

### INSP-006: A function moved to another file of its package is reported as a behavior change, and so are its unchanged callers

- Status: fixed. Checked at 6415328d on 2026-12-22. Test `a_function_moved_within_its_package_or_its_file_is_not_a_change` passes.
- Severity: medium
- Kind: bug
- Feature: `inspect diff`
- Checked: ran

**Evidence**

Base commit, `src/main.ebe`:

```ebe
fn helper(x: i64) -> i64 {
    x + 1
}

fn caller() -> i64 {
    helper(1)
}

fn main() {
    println("{}", caller());
}
```

Working tree: `helper` removed from `src/main.ebe` and placed, unchanged, in a new file
`src/helper.ebe` (same package):

```ebe
fn helper(x: i64) -> i64 {
    x + 1
}
```

```
$ ebe run
2
$ ebe inspect diff HEAD
Semantic diff: HEAD -> WORKING_TREE
  Base commit 4fc0f53bba8928df5fd6aac1c26fe28254a98a16, saved revision 1, scope Project
  Impact follows resolved static calls in both snapshots (0 indirect or trait-dispatch sites across both snapshots).
  2 meaningful symbol change(s), 0 cosmetic-only collapsed, 1 blast-radius caller(s), 0 new violation(s)
  [M] caller                               src/main.ebe:1 (cc +0)
  [M] helper                               src/helper.ebe:1 (cc +0)

Blast radius:
  hop 1  main                               src/main.ebe:5  via root::caller <- root::main (head)
[exit 0]
```

Nothing changed semantically. `helper` and its caller `caller` are both reported as
modified and `main` lands in the blast radius. In INSP-001's repro the same move marks
`main` as modified. Cause is a guess: the "position-free" `mir_hash`
(`crates/ebe-engine/src/inspect.rs`, step 2, via `crate::build::code_hash`,
`crates/ebe-engine/src/build.rs:368`) hashes `DefId`s, which contain the file, so a body
and every body that refers to it hash differently after a move.

**Expected**
"0 meaningful symbol change(s)" (at most a cosmetic/moved note for `helper`).

**Suggested direction**
For the diff hash, replace each `DefId` in the body by the stable symbol id from
`build_symbol_ids` before hashing (after INSP-001 makes those ids stable).

**Acceptance criteria**
- The repro reports no meaningful change and an empty blast radius.
- Reordering functions inside one file also reports no change.
- A test in `crates/ebe-engine/tests/inspect.rs` moves a function between files of a package.

**Size**: M
**Related**: INSP-001

### INSP-007: A `deny` rule that names `root`, or any package that does not exist, passes silently

- Status: fixed. Checked at 6415328d on 2026-12-22. Test `check_reports_rules_that_can_never_be_violated` passes.
- Severity: medium
- Kind: usability
- Feature: `inspect check`: `[[inspect.rules.deny]]`
- Checked: ran

**Evidence**

`ebe.toml`:

```toml
[package]
name = "r8_deny"
version = "0.1.0"

[inspect.rules]
[[inspect.rules.deny]]
from = "root"
to = "ui"

[[inspect.rules.deny]]
from = "main"
to = "ui"

[[inspect.rules.deny]]
from = "uii"
to = "ui"
```

`src/ui/ui.ebe`:

```ebe
pub fn show() -> i64 {
    1
}
```

`src/main.ebe`:

```ebe
use ui;

fn main() {
    println("{}", ui::show());
}
```

```
$ ebe inspect check
Active rules: deny(root -> ui), deny(main -> ui), deny(uii -> ui)
2 package(s), 0 cycle(s), 0 observed rule violation(s)
[exit 0]
$ ebe inspect graph
flowchart TD
    nroot["root (1 files, 1 syms)"]
    nui["ui (1 files, 1 syms)"]
    nroot -->|"1 calls"| nui
```

The root package depends on `ui`, every diagram and every message calls it `root`
(`` `root` must not depend on … ``), and symbol ids start with `root::`; but a rule only
matches it when written `from = ""` (as the docs example does with `to = ""`). A CI job
with `from = "root"` or a misspelt package stays green forever.

Cause: `glob_match(&deny.from, from)` at `crates/ebe-engine/src/inspect.rs:1146` compares
against the raw package path (`""` for the root); patterns are never checked against the
set of packages.

**Expected**
`root` accepted as the name of the root package, and a diagnostic (making the audit
incomplete, exit 2, or at least a warning) for a pattern that matches no package in scope.

**Suggested direction**
Normalise `root` to `""` in `glob_match` callers; after evaluating rules, report each
`deny` side that matched zero packages.

**Acceptance criteria**
- The first rule above yields a violation at `src/main.ebe:1` and exit 1.
- The rules with `main` and `uii` produce "pattern matches no package" and a non-zero exit.
- Docs state how the root package is written.

**Size**: S
**Related**: INSP-011

### INSP-008: `hotspots` never returns more than 50 entries and does not say so

- Status: fixed. Checked at 6415328d on 2026-12-22. Test `commands_agree_on_names_bound_their_output_and_refuse_what_they_would_ignore` passes.
- Severity: medium
- Kind: bug
- Feature: `inspect hotspots`; MCP `inspect_hotspots`
- Checked: ran

**Evidence**

`src/main.ebe` is generated: 60 functions `fn fNN(x: i64) -> i64 { x + NN }` (NN = 00…59),
and a `main` that prints the sum of `fNN(1)` for all of them. Generator:

```sh
python3 -c "
s=''.join('fn f%02d(x: i64) -> i64 {\n    x + %d\n}\n\n'%(i,i) for i in range(60))
s+='fn main() {\n    println(\"{}\", '+' + '.join('f%02d(1)'%i for i in range(60))+');\n}\n'
open('src/main.ebe','w').write(s)"
```

```
$ ebe inspect hotspots --limit 100 | wc -l
      52
$ ebe inspect hotspots --limit 100 | head -2
Hotspots in r9_hot (1 packages, 1 files, 61 functions, 0 cycles):
score    cc    in   out  lines  symbol                                location
$ ebe inspect hotspots --limit 100 --format json | grep -c symbol_id
50
```

61 functions, limit 100, 50 rows, no note. MCP `inspect_hotspots {"limit": 1000}` on the
30,000-function project also returns 50.

Cause: `hotspots.truncate(50)` at `crates/ebe-engine/src/inspect.rs:1251` when the graph
is built; the CLI and MCP then `take(limit)` from that list.

**Expected**
`--limit N` returns up to N functions, or the command rejects limits above the cap and
prints "showing 50 of 61".

**Suggested direction**
Rank in the CLI/MCP from `graph.symbols` (which carry `cyclomatic`, `fan_in`, `lines`)
rather than from the pre-truncated `metrics.hotspots`.

**Acceptance criteria**
- The repro prints 61 rows with `--limit 100`.
- When rows are cut by the limit, the text output says how many were left out.

**Size**: S
**Related**: INSP-004

### INSP-009: Mermaid and DOT call diagrams of the same graph have different edges; indirect calls are in neither

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: bug
- Feature: `inspect graph --format mermaid|dot --level calls`
- Checked: ran

**Evidence**

In `insp/probe` (sources on disk; any project that calls into `core` or a dependency and
has a test shows it):

```
$ ebe inspect graph --level calls > calls.mermaid
$ ebe inspect graph --level calls --format dot > calls.dot
$ grep -c -- '-->\|-\.->' calls.mermaid
83
$ grep -c -- '->' calls.dot
107
$ grep -c indirect calls.mermaid calls.dot
calls.dot:0
calls.mermaid:0
$ grep '"shapes::area"' calls.mermaid
    nshapes__area_0["shapes::area"]
    nshapes__area_1["shapes::area"]
```

The JSON graph of the same project has 115 call edges, 7 of them `closure_or_dyn`.
`to_mermaid` (`crates/ebe-inspect/src/export.rs:79-102`) drops every edge whose endpoint
is not a declared non-test function, which removes all `<indirect>` edges, so its
`ClosureOrDyn => "-.->"` arm can never draw anything. `to_dot` (`export.rs:165-187`)
keeps edges to `core`, dependencies and from test functions (22 edges to undeclared
nodes, which graphviz would draw as bare boxes) and filters by kind instead. Both repeat
one line per call site. `--level` is accepted and ignored with `--format json` and
`--format scip`.

**Expected**
One filtering rule for both formats; indirect call sites drawn (a per-function
"indirect" stub) or counted in a comment line; one edge per pair with a count.

**Suggested direction**
Build the edge list once (function → function, de-duplicated, with a site count and a
kind) and render it in both formats; reject `--level` where it has no meaning.

**Acceptance criteria**
- Node and edge counts of `--format mermaid --level calls` and `--format dot --level calls` are equal for the same project and scope.
- Functions with indirect call sites are visibly marked.
- `ebe inspect graph --format json --level calls` is an error or documented as ignored.

**Size**: S
**Related**: INSP-001, INSP-002

### INSP-010: `--format scip` writes JSON that no SCIP consumer can read

- Status: fixed. Checked at 6415328d on 2026-12-22. The format is now called `occurrences`, and the help and docs say that it is not a SCIP index.
- Severity: medium
- Kind: facade
- Feature: `inspect graph --format scip`
- Checked: ran

**Evidence**

```
$ ebe inspect graph --format scip | head -12
{
  "documents": [
    {
      "language": "ebe",
      "occurrences": [
        {
          "range": [
            0,
            7,
            19
          ],
          "symbol": "scip-ebe local probe dead/never_called .",
```

and, from the same output, `"metadata": {"project_root": "probe", "text_document_encoding":
"UTF8", "tool_info": {…}, "version": 0}` and symbol entries such as `{"kind": "Struct",
"signature_documentation": {"text": "pub struct Circle { pub r: i64 }"}, "symbol":
"scip-ebe local probe shapes/Circle ."}`.

Against the SCIP schema (`scip.proto`): an index is a protobuf message (`index.scip`),
which is what `scip`, Sourcegraph and the language-specific indexers exchange; this is
pretty-printed JSON with snake_case keys. A symbol string is `<scheme> <manager>
<package-name> <version> <descriptors>` with suffix-typed descriptors (`shapes/Circle#new().`);
here the fourth field is the whole path and the descriptor is a lone `.`, so a SCIP
parser reads version `shapes/Circle` and no descriptors (and `local` as the package
manager). `project_root` must be a URI. `kind` values are Rust debug names (`Fn`,
`Static`, `Const`) that are not members of `SymbolInformation.Kind`. Only top-level items
have occurrences: no locals, fields or enum variants. Occurrences of symbols outside the
scope (`core/Box/new`, `depkg/Meter`) have no symbol information.

What is right: the 145 occurrence ranges in `src/main.ebe` were checked against the
source text by a script and all point at the named identifier; definitions carry role 1.

**Expected**
Either a real SCIP index (protobuf, valid symbol grammar) or a format name that does not
claim SCIP.

**Suggested direction**
Cheapest honest fix: rename to `--format occurrences` (JSON) and drop "SCIP" from the help.
For real SCIP: emit protobuf (the crate already hand-writes Perfetto protobuf), symbols
as `ebe . <package> . <descriptors>` with `#`, `().`, `.` suffixes, `project_root` as a
`file://` URI, and enum `Kind` values.

**Acceptance criteria**
- `scip print index.scip` (or `scip lint`) accepts the output, or the option and docs no longer say SCIP.
- A test parses the output with an independent decoder.

**Size**: M
**Related**: none

### INSP-011: `no_package_cycles` can only fire on a project that already fails to compile

- Status: fixed. Checked at 6415328d on 2026-12-22. The rule is gone from the docs and the help. Test `check_reports_rules_that_can_never_be_violated` passes.
- Severity: low
- Kind: facade
- Feature: `inspect check`: `no_package_cycles`
- Checked: ran

**Evidence**

`insp/cyc` is `insp/rules` with `use ui;` and a call to `ui::show` added to
`src/db/db.ebe` (and `ui` already imports `db`), and `no_package_cycles = true`:

```
$ ebe check
error: import cycle: `db` → `ui` → `db`; packages cannot import each other, so move what they share into a package of its own
 --> src/db/db.ebe:2:5
…
error: build failed with 2 errors
$ ebe inspect check
Audit incomplete. Resolve these diagnostics before using the verdict.
  src/db/db.ebe:2: import cycle: `db` → `ui` → `db`; packages cannot import each other, so move what they share into a package of its own
  src/ui/ui.ebe:1: import cycle: `ui` → `db` → `ui`; packages cannot import each other, so move what they share into a package of its own
Active rules: no_package_cycles
4 package(s), 1 cycle(s), 2 observed rule violation(s)
  [no_package_cycles] package cycle between `db` and `ui` (src/db/db.ebe:2)
  [no_package_cycles] package cycle between `ui` and `db` (src/ui/ui.ebe:1)
[exit 2]
```

The language forbids import cycles (`docs/language/packages.md`: "Import cycles between
packages are an error"), and package edges are built from imports and direct calls, both
of which need an import. So in any project that compiles the cycle count is 0, with or
without the rule, and when a cycle exists the audit is "incomplete" (exit 2) because of
the compile error, not "violations" (exit 1). The engine tests for the rule
(`crates/ebe-engine/tests/inspect.rs`, `package_cycle_marks_only_edges_within_the_same_component`)
use fixtures that do not compile. The "0 cycle(s)" in every `check` and `hotspots`
header, the `in_cycle` fields and the red cycle styling in diagrams are equally inert.

**Expected**
A rule that can distinguish something the compiler does not already reject, or no rule.

**Suggested direction**
Either remove the rule and the cycle counters from the default output, or redefine them
over something that can be cyclic in valid programs: dependencies between *files*, or
package cycles that go through trait impls (package A calls a trait method implemented in
B while B imports A), which needs INSP-002's edges.

**Acceptance criteria**
- Docs and `--help` no longer present a rule that cannot fail on a building project, or
  a compiling fixture exists for which the rule reports a violation with exit 1.

**Size**: S
**Related**: INSP-002, INSP-007

### INSP-012: A name shared by two symbols with the same qualified name resolves silently to the first; type names are accepted as functions

- Status: fixed. Checked at 6415328d on 2026-12-22. Test `commands_agree_on_names_bound_their_output_and_refuse_what_they_would_ignore` passes.
- Severity: medium
- Kind: bug
- Feature: Symbol ids and name resolution; `callers`, `callees`, `path`
- Checked: ran

**Evidence**

Source as in INSP-002 (two `impl Shape` blocks in the root package).

```
$ ebe inspect callers area
Callers of root::area#0 (depth <= 2):
  (none)
[exit 0]
$ ebe inspect callers Circle
Callers of root::Circle (depth <= 2):
  (none)
[exit 0]
```

`area` names three symbols (`root::Shape::area`, `root::area#0`, `root::area#1`); the
command picks `#0` without saying there were others. In a sub-package the bare name is
reported as ambiguous but the qualified one is not: in `insp/probe`,
`ebe inspect callers shapes::area` answers for `shapes::area#0` only. `Circle` is a
struct; "(none)" suggests it was analysed.

Cause: `resolve_symbol` in `crates/ebe-inspect/src/query.rs:30` returns the first symbol
whose `id` or `qualified` equals the query before any ambiguity check, and does not
filter by kind. (`flow` uses a different resolver, `Session::resolve_symbol` in
`crates/ebe-engine/src/inspect.rs`, which searches all scopes including `core` and
ignores `--scope`.)

**Expected**
"ambiguous symbol `area`; candidates: …" (exit 1); "`Circle` is a struct, not a function"
(exit 1).

**Suggested direction**
Collect all exact matches first; if more than one, report ambiguity. Restrict
callers/callees/path to function kinds. Use one resolver for all subcommands.

**Acceptance criteria**
- `callers area` in the repro exits 1 and lists the three candidates.
- `callers Circle` exits 1 with a message naming the symbol kind.
- `flow` and `callers` resolve the same query to the same symbol for a given scope.

**Size**: S
**Related**: INSP-001

### INSP-013: `inspect diff` errors are raw `git` messages, including for the default base on a one-commit repository

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: usability
- Feature: `inspect diff`: refs, dirty tree, non-git
- Checked: ran

**Evidence**

In `insp/r6_move` (one commit):

```
$ ebe inspect diff
error: fatal: Needed a single revision
[exit 1]
$ ebe inspect diff nosuchref
error: fatal: Needed a single revision
[exit 1]
```

In a directory that is not a git repository (`insp/probe`):

```
$ ebe inspect diff
error: fatal: not a git repository (or any of the parent directories): .git
```

The default base is `HEAD~1`, so the plain command fails on a fresh repository with a
message that names neither the ref nor the remedy. The command always compares a commit
with the saved working tree; there is no way to compare two commits, and the header says
`WORKING_TREE` even when the tree is clean. Cause: `git_text` in
`crates/ebe-engine/src/inspect_diff.rs` returns git's stderr unchanged.

**Expected**
"cannot resolve base ref `HEAD~1`: … (pass a ref, e.g. `ebe inspect diff HEAD`)".

**Suggested direction**
Wrap the `rev-parse` failure with the ref name; fall back to `HEAD` when `HEAD~1` does
not exist; document that the head side is the working tree.

**Acceptance criteria**
- Both commands above name the ref in the error.
- `ebe inspect diff` in a one-commit repository either works against `HEAD` or says how to.

**Size**: S
**Related**: none

### INSP-014: Review-cluster priority and the hotspot score are unexplained weighted sums

- Status: fixed. Checked at 6415328d on 2026-12-22. Test `review_clusters_have_titles_of_their_own_and_say_why_they_rank` passes.
- Severity: low
- Kind: facade
- Feature: `inspect diff`: review clusters; `inspect hotspots`
- Checked: ran

**Evidence**

`ebe inspect diff HEAD --format markdown` after eleven edits (run on 30e6f6f; the code is
unchanged on 57414ae):

```
## Suggested Review Order

1. **shapes (4 symbols)** — blast radius: 3, priority: 15
2. **store (2 symbols)** — blast radius: 2, priority: 11
3. **util (1 symbols)** — blast radius: 4, priority: 9
4. **root (3 symbols)** — blast radius: 1, priority: 5
5. **root (1 symbols)** — blast radius: 1, priority: 3
6. **dead (2 symbols)** — blast radius: 0, priority: 2
7. **dead (1 symbols)** — blast radius: 0, priority: 1
```

The grouping itself is meaningful (connected components of changed symbols over call and
type edges: `Square`, its constructor and its `area` end up together). The title is only
the package name and a count, so two clusters are both "root" and two are both "dead".
`priority` is `symbols + 5 × signature changes + 10 × added unchecked + 15 × new
violations + 2 × blast radius` (`crates/ebe-engine/src/inspect_diff.rs`,
`build_review_clusters`), printed as a bare number. The hotspot `score` is `cc × (fan_in
+ 1) + lines / 4` (`crates/ebe-engine/src/inspect.rs`, step 6), also bare. Neither is
documented in `--help` or `docs/daemon-and-architecture.md`, neither has a threshold, and
the pretty diff format leaves the clusters out entirely.

**Expected**
Numbers a reader can act on: the reason for the order ("2 signature changes, 3 callers
affected") and distinguishable titles.

**Suggested direction**
Title clusters by their most-called or public symbol; print the components of the
priority instead of the sum; show clusters in the pretty format; document both formulas.

**Acceptance criteria**
- No two clusters of one diff have the same title.
- The review order shows why each cluster is ranked where it is.
- The hotspot score formula is in `ebe inspect hotspots --help`.

**Size**: S
**Related**: INSP-004

### INSP-015: The CLI has no slice subcommand although the help advertises slices; global flags are accepted and ignored

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes. Test `tools_resolve_names_as_the_command_line_does_and_take_lines_and_columns` passes.
- Severity: low
- Kind: docs mismatch
- Feature: Dataflow slice; `--scope`; `inspect graph --level`
- Checked: ran

**Evidence**

```
$ ebe inspect --help
Inspect code architecture, call graphs, semantic diffs, MIR flows, dataflow slices, and runtime traces

Usage: ebe inspect [OPTIONS] [COMMAND]

Commands:
  graph     …
  callers   …
  callees   …
  path      …
  hotspots  …
  check     …
  diff      …
  flow      …
  errors    …
  trace     …
  mcp       …
```

There is no `slice`. The feature exists and is correct (MCP `inspect_slice`, HTTP
`/api/slice?file=&offset=&direction=`), addressed by UTF-8 byte offset only. In
`insp/flow`, for

```ebe
fn slice_me(a: i64, b: i64, c: i64) -> i64 {
    let x = a + 1;
    let y = b * 2;
    let z = c - 3;
    let mut w = x;
    if y > 10 {
        w = w + z;
    }
    let unrelated = b + c;
    println("{}", unrelated);
    w
}
```

the backward slice of the final `w` (byte 836 of `src/main.ebe`) covers lines 39–45 and
49 and leaves out the two `unrelated` lines, which is exactly right.

Accepted and ignored: `ebe inspect --scope project flow push_str` prints the flow of
`core::String::push_str`; `ebe inspect graph --format json --level calls` is identical to
`--level packages`; `--port`/`--open`/`--diff`/`--trace`/`--coverage` are accepted with
any subcommand and do nothing there.

**Expected**
`ebe inspect slice <file>:<line>:<col> [--direction backward|forward|both]` printing the
source lines of the slice; flags rejected where they have no effect.

**Suggested direction**
Add the subcommand over `fetch_slice`, converting line:column (and optionally a variable
name inside a function) to the offset; let MCP accept line/column too. Use clap
`conflicts_with`/subcommand-local flags.

**Acceptance criteria**
- `ebe inspect slice src/main.ebe:49:5 --direction backward` in `insp/flow` prints lines 39–45 and 49.
- `inspect_slice` accepts `line` and `column`.
- `--scope` with `flow` either filters or is rejected.

**Size**: S
**Related**: none

### INSP-016: `inspect errors` lists every `?` as a construction site and miscounts fallible functions

- Status: fixed. Checked at 6415328d on 2026-12-22. Test `error_flow_counts_functions_and_has_only_what_is_written` passes.
- Severity: medium
- Kind: bug
- Feature: `inspect errors`
- Checked: ran

**Evidence**

`src/main.ebe`:

```ebe
fn parse(n: i64) -> Result<i64, i64> {
    if n < 0 {
        return Err(n);
    }
    Ok(n)
}

fn pass(n: i64) -> Result<i64, i64> {
    let v = parse(n)?;
    Ok(v + 1)
}

fn plain() -> i64 {
    match pass(1) {
        Ok(v) => v,
        Err(e) => e,
    }
}

fn main() {
    println("{}", plain());
}
```

```
$ ebe inspect errors
Error flow (3 fallible functions, 4 edges):
  root::parse constructs root::parse (i64, L3)
  root::parse propagates ? -> root::pass (i64, L9)
  root::pass constructs root::pass (i64, L9)
  root::pass handled by -> root::plain (i64, L14)
```

Truth: one construction site (`Err(n)` on line 3), one propagation (line 9), one handler
(line 14); two fallible functions (`parse`, `pass`). Reported: a second construction in
`pass` at line 9, which is the `?` itself, with no wrapping involved (same error type),
and "3 fallible functions", which counts `plain` (returns `i64`). In `insp/probe` the
header says 15 where 9 functions return `Result`/`Option`; the Mermaid export labels
`plain`-like nodes `(handled)` even for a function that discards the error with
`let _ =`; where `?` does wrap (`ParseError` → `StoreError::Parse`) the edge looks the
same as a plain propagation; and the `Option` from `Iterator::next` consumed by a `for`
loop is listed as an error "handled by" the loop's function.

Cause: `body_error_events` in `crates/ebe-mir/src/inspect.rs:1087` collects "explicit
failure construction sites" from MIR aggregates, and the lowering of `?` builds a new
`Err(..)`/`None` for the early return; the header in
`crates/ebe-inspect/src/query.rs:359` prints `nodes.len()`, and nodes include every
function with any event.

**Expected**
`constructs` only for source-level `Err(..)`/`None`; a distinct kind (or a flag on the
propagation edge) for `?` that wraps into another error type; the header counting
functions whose return type is fallible.

**Suggested direction**
Exclude aggregates whose span lies inside a `TRY_EXPR` (the spans are already passed in
as `try_spans`) or emit them as `Wraps` when the error type changes. Count nodes with a
`return_error_type`. Skip `Iterator::next` in `for` desugaring.

**Acceptance criteria**
- The repro prints three edges and "2 fallible functions".
- In a function where `?` converts `ParseError` into `StoreError`, the edge says so.
- A `for` loop over a user iterator adds no error edge.

**Size**: S
**Related**: none

### INSP-017: After `--trace-limit` is reached the program does not run "at full speed"

- Status: fixed. Checked at 6415328d on 2026-12-22. `inspect.md` states the cost after the limit and while paused.
- Severity: low
- Kind: docs mismatch
- Feature: Trace recording
- Checked: ran

**Evidence**

`insp/tr/src/main.ebe` (mode `spin`) calls a one-line function of another package
20,000,000 times in a loop and prints the elapsed time:

```ebe
fn spin(n: i64) -> i64 {
    let mut t = 0;
    let mut i = 0;
    while i < n {
        t = work::tiny(t);
        i = i + 1;
    }
    t
}
```

with `pub fn tiny(x: i64) -> i64 { x + 1 }` in `src/work/work.ebe` (full sources on disk).

```
$ MODE=spin ebe run   (twice)
20000000 48 ms
20000000 47 ms
$ MODE=spin ebe run --trace
20000000 605 ms
wrote trace .ebe/traces/tr.ebetrace (57.5 MiB, 40000004 events in 605 ms)
  99% of the calls are to work::tiny: to record longer, leave them out with --trace-exclude 'work::tiny'
$ MODE=spin ebe run --trace --trace-limit 1M
20000000 224 ms
wrote trace .ebe/traces/tr.ebetrace (1019.9 KiB, 692224 events in 11 ms)
  the recording stopped at the 1.0 MiB limit after 11 ms; raise it with `--trace-limit`, or leave functions out with `--trace-exclude`
```

The recording stopped after 11 ms; the remaining ~19.6 M calls took 213 ms, 4.5 times
the untraced run (about 9 ns per call for the disabled hooks).
`docs/daemon-and-architecture.md:264` says: "`--trace-limit <SIZE>` stops recording when
the file reaches that size, and the program carries on at full speed."

**Expected**
The sentence to match the behaviour ("with a small per-call cost"), or hooks that cost
nothing once recording is off.

**Suggested direction**
Reword the docs and state the measured cost; optionally check a single atomic flag
before any other work in `trace_enter`/`trace_exit` (`core/trace.ebe`).

**Acceptance criteria**
- The documentation states the residual cost of a traced build after the limit or while paused.

**Size**: S
**Related**: none

### INSP-018: MCP results have no size bound, malformed input gets no reply, and tool descriptions hide the graph's blind spots

- Status: fixed. Checked at 6415328d on 2026-12-22. The MCP tests pass, among them `every_line_gets_an_answer_that_names_what_is_wrong_with_it` and `long_lists_are_cut_and_say_so`.
- Severity: medium
- Kind: usability
- Feature: `inspect mcp`
- Checked: ran

**Evidence**

Result sizes on the generated 30,000-function project (text length of
`result.content[0].text`):

```
## inspect_architecture {} -> isError=False bytes=93571 (0.32s)
## inspect_callers {"symbol":"pkg00::f_00_00"} -> isError=False bytes=6878 (0.35s)
## inspect_callers {"symbol":"pkg00::f_00_00","depth":50} -> isError=False bytes=3792499 (0.72s)
## inspect_callees {"symbol":"main","depth":100} -> isError=False bytes=676221 (0.44s)
## inspect_hotspots {"limit":1000} -> isError=False bytes=11247 (0.46s)
## inspect_error_flow {"scope":"all"} -> isError=False bytes=952349 (0.30s)
## inspect_architecture {"scope":"all"} -> isError=False bytes=162248 (0.35s)
## inspect_flow {"symbol":"pkg03::f_00_03"} -> isError=False bytes=4017 (0.17s)
```

3.8 MB of pretty-printed JSON (every entry on 10 indented lines) in one tool result, with
no `limit`, cursor or "truncated" marker; an overview call costs 94 KB for 31 packages; a
five-line function's flow is 4 KB.

Protocol, in `insp/probe`:

```
>> this is not json
<< (no response within 3s)
>> [{"jsonrpc":"2.0","id":7,"method":"ping"}]
<< (no response within 3s)
>> {"jsonrpc":"2.0","id":6}
<< {"error":{"code":-32601,"message":"method not found: "},"id":6,"jsonrpc":"2.0"}
>> {"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"inspect_path","arguments":{"from":"main","to":"square_area"}}}
<< {"id":1,"jsonrpc":"2.0","result":{"content":[{"text":"{\n  \"path\": null\n}","type":"text"}],"isError":false}}
```

(`square_area` is reachable through a trait call, see INSP-002.) Tool descriptions are
one line each ("Find the shortest call path between two Ebe symbols."); none says how
symbols are named, that `depth` defaults to 2, that only direct calls are followed, or
that `inspect_slice` wants a byte offset. `initialize` always answers
`"protocolVersion": "2024-11-05"` whatever the client offers, which the protocol allows.

Cause: `serve_stdio` in `crates/ebe-inspect/src/mcp.rs:35` skips lines that do not parse
and treats arrays as requests without an `id`; `call_tool` serialises whole results with
`to_string_pretty` (lines 126-190).

**Expected**
Bounded results with an explicit continuation or a truncation note; compact JSON; a
JSON-RPC parse error (-32700) for malformed input; descriptions that let an agent use the
tool correctly without reading the source.

**Suggested direction**
Add `limit`/`offset` (default a few hundred entries) with `"total"` and `"truncated"` in
every list result; serialise compactly; drop per-entry fields that repeat; describe
symbol syntax, defaults and the direct-calls-only caveat in each tool description; answer
unparseable lines with `{"jsonrpc":"2.0","id":null,"error":{"code":-32700,…}}`.

**Acceptance criteria**
- No tool result exceeds a documented size without the caller asking for more.
- Truncated results say how many entries were left out.
- A malformed line produces a -32700 response.
- `inspect_path` distinguishes "no path" from "no path found; N indirect call sites were not followed".

**Size**: M
**Related**: INSP-002, INSP-005, INSP-008

### INSP-019: Writing to a closed pipe ends in a Rust panic

- Status: fixed. Checked at 6415328d on 2026-12-22. Test `commands_agree_on_names_bound_their_output_and_refuse_what_they_would_ignore` passes.
- Severity: low
- Kind: bug
- Feature: Broken pipe on stdout
- Checked: ran

**Evidence**

In any project with enough output to outlive the reader (here `insp/probe`):

```
$ ebe inspect graph --format json | head -1
{
thread 'main' (14177208) panicked at /rustc/0ef1bc386059596dada8fb65b50425aab2ea637a/library/std/src/io/stdio.rs:1209:9:
failed printing to stdout: Broken pipe (os error 32)
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
```

Cause: `emit_output` uses `print!("{text}")` (`crates/ebe/src/inspect.rs:314`), and the
other arms use `println!`, which panic on `EPIPE`.

**Expected**
Silent exit, as other command-line tools do when the reader closes the pipe.

**Suggested direction**
Write through a locked `stdout` with `write_all` and treat `ErrorKind::BrokenPipe` as a
normal end (or restore the default `SIGPIPE` disposition at start-up on Unix).

**Acceptance criteria**
- `ebe inspect graph --format json | head -1` prints one line and nothing on stderr.

**Size**: S
**Related**: none

### INSP-020: `inspect diff` reports untouched functions as `behavior_changed` when lines above them move

- Status: fixed. Checked at 6415328d on 2026-12-22. Test `lines_added_above_and_inside_functions_that_can_panic_change_nothing` passes.
- Severity: high
- Kind: bug
- Feature: `inspect diff` (CLI, MCP, Semantic Diff view)
- Checked: ran

**Evidence**

`src/main.ebe`, committed as the base (`ebe new dline`, then `git init`, `.ebe/` ignored,
commit):

```ebe
fn rem(a: i32, b: i32) -> i32 {
    a % b
}

fn pick(v: &Vec<i32>) -> i32 {
    v[0]
}

fn add(a: i32, b: i32) -> i32 {
    a + b
}

fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(7);
    println("{} {} {}", rem(7, 2), pick(&v), add(1, 2));
}
```

Insert one comment line at the top of the file (`// a comment`), nothing else. Cranelift
build:

```text
$ ebe inspect diff HEAD
Semantic diff: HEAD -> WORKING_TREE
  Base commit aaa0addcea91755d8048bbf62cb8ce491af87c44, saved revision 2, scope Project
  Impact follows resolved static calls in both snapshots (0 indirect or trait-dispatch sites across both snapshots).
  2 meaningful symbol change(s), 0 cosmetic-only collapsed, 1 blast-radius caller(s), 0 new violation(s)
  [M] pick                                 src/main.ebe:6 (cc +0)
  [M] rem                                  src/main.ebe:2 (cc +0)

Blast radius:
  hop 1  main                               src/main.ebe:14  via root::pick <- root::main (head)
```

Nothing changed. `rem` (a `%`, which can panic on zero) and `pick` (an index, which can
panic out of bounds) are reported as meaningful changes and `main` as blast radius; `add`
is not. In the three-package probe the same edit flagged `classify` (has `n % 2`) and `main`
(has `shapes[0]`). The web view shows the same rows with a `behavior_changed` badge, and
"COSMETIC COLLAPSED 0".

Cause (partly a guess): `code_hash` in `crates/ebe-engine/src/build.rs:366-378` clears
`body.span`, `body.lines`, the locals' spans and the blocks' spans so that "an edit above a
function leaves its hash alone", but the location a panic reports (`src/main.ebe:2`) is
part of the MIR of a division, remainder, index or assertion (an operand or a terminator
field), and that is still hashed. Find where the lowering puts the panic location and clear
it there too.

**Expected**
"0 meaningful symbol change(s)" for a comment or blank line inserted anywhere, and for
reordering whole functions.

**Suggested direction**
Normalise panic locations (and any other file/line/column constant, including what
`#[track_caller]` and `caller_location()` pass) in `code_hash`, or hash a location-free
rendering of the MIR. Add a debug assertion or test that walks the cloned body for any
remaining span-like value.

**Acceptance criteria**
- The repro prints 0 meaningful changes and no blast radius.
- A test in `crates/ebe/tests/inspect_command.rs` (or `crates/ebe-engine/tests/`) inserts a
  line above functions that contain `%`, `/`, indexing, `assert`, `unwrap()` and a
  `#[track_caller]` call, and expects an empty diff.
- Changing `a % b` to `a / b` is still reported.

**Size**: S
**Related**: INSP-006 (file moves, same hash), INSP-001

### INSP-021: The coverage overlay draws one percentage and a package tint; per-line coverage is served but never shown

- Status: fixed. Checked at 6415328d on 2026-12-22. The `viewer.test.cjs` cases for line marks and package coverage pass.
- Severity: medium
- Kind: facade
- Feature: Coverage overlay (web UI)
- Checked: ran

**Evidence**

In a project with tests: `ebe test --coverage`, then
`ebe inspect --serve --coverage .ebe/coverage/lcov.info`. The probe's tests cover 5 of 66
lines, all in package `util` (function `parse`).

- `GET /api/coverage?scope=project` returns `symbol_hits` (hits per function) and
  `file_lines` (hits per line of every file), both correct.
- Ticking **Coverage** in the header only tints the package boxes of the Architecture tab;
  `util` (1 of 8 functions hit) and the two packages with 0% get the same red, with no
  number on the box.
- The Trace & Coverage tab shows the single line "5/66 lines covered (7.6%)".
- No source pane (Call Explorer, Flow & Slice) marks covered or missed lines, and no table
  shows coverage per function or file.

In `crates/ebe-inspect/src/assets/app.js` the only readers of the coverage object are
`pkgCovRatio` (around line 143, uses `symbol_hits`) and `renderCoverage` (around line 1637,
uses `covered_lines` / `total_lines`); `file_lines` is never referenced.

`docs/daemon-and-architecture.md` presents this as "You can also load coverage from an Ebe
project that has tests" and the tab is named "Trace & Coverage". The terminal table that
`ebe test --coverage` prints (per file, with the missed line ranges) is more useful than the
view.

**Expected**
A developer loads coverage to answer "which code is not tested": per-line marks in every
source pane, coverage per function in the package panel and the functions/hotspot tables,
a percentage on each package box.

**Suggested direction**
Use `file_lines` in `renderSource` (gutter colour for hit / missed / not instrumented), add
a "Cov" column fed by `symbol_hits` to the package panel and hotspots, print the ratio on
the package box and scale the tint with it. Combine with hotspots (complex and uncovered)
for a list that supports a decision.

**Acceptance criteria**
- With coverage loaded, the source pane of a partly covered function marks its covered and
  missed lines; a legend explains the colours.
- Package boxes show their percentage; 0% and 12% are visibly different.
- `crates/ebe-inspect/tests/viewer.test.cjs` covers the line marks.

**Size**: M
**Related**: TOOL-011 (which lines coverage counts)

### INSP-022: The type and error-propagation diagrams draw straight lines through unrelated boxes

- Status: fixed. Checked at 6415328d on 2026-12-22. The `viewer.test.cjs` routing cases and test `an_enum_is_printed_as_it_is_declared` pass.
- Severity: medium
- Kind: usability
- Feature: Types & Traits relationship diagram; error propagation diagram
- Checked: ran

**Evidence**

A project with, in package `geo`, `trait Shape`, `struct Circle`, `struct Rect` (both
`impl Shape`), and in the root package `enum AppError { Parse(ParseError) }`,
`struct Guard` (with `impl Drop`), plus `util::ParseError`.

The **Types & Traits** tab lays the six boxes out in rows of three in declaration order
(`Circle  Rect  Shape` / `AppError  Guard  ParseError`) and draws each relation as one
straight segment between box centres. The SVG has exactly three lines:

```text
<line x1="115" y1="42"  x2="567" y2="42"  stroke-dasharray="4,3">   Circle -> Shape, passing behind Rect
<line x1="341" y1="42"  x2="567" y2="42"  stroke-dasharray="4,3">   Rect   -> Shape
<line x1="115" y1="110" x2="567" y2="110">                          AppError -> ParseError, passing behind Guard
```

On screen this reads `Circle ··· Rect ··· Shape` and `AppError — Guard — ParseError`:
`Guard` appears to sit between `AppError` and `ParseError` although it is related to
neither, and `Circle` appears related to `Rect`. There are no arrowheads, no labels and no
legend for dashed (implements) versus solid (contains). The diagram shows at most 28 types
(it says so).

The **Error (?) Propagation** diagram in Flow & Slice uses the same layout: with
`util::parse -> compute -> main` on one row, the edge from `util::parse` to `compute` is
hidden behind `main`.

The list next to the diagram prints enums as the model stores them:
`enum AppError { Parse Tuple (pub 0: ParseError) = 0 }`.

**Expected**
A diagram in which a line between two boxes means those two are related, with direction
and kind visible; declarations printed as source.

**Suggested direction**
Reuse the layered layout the package map and the call graph already have (columns by
dependency depth, curved edges with markers), or route edges around boxes; add arrowheads
and a legend. Print the declaration text from the source span.

**Acceptance criteria**
- On the project above no edge crosses a box it does not start or end at.
- Implements and contains edges are distinguishable and directed, and a legend says which
  is which.
- Enum declarations read `enum AppError { Parse(ParseError) }`.

**Size**: M
**Related**: INSP-023

### INSP-023: The CFG diagram shows one statement per block and silently drops the rest

- Status: fixed. Checked at 6415328d on 2026-12-22. The `viewer.test.cjs` case `a block shows every statement` passes.
- Severity: medium
- Kind: usability
- Feature: Flow & Slice: CFG diagram
- Checked: ran

**Evidence**

For this function (Call Explorer, focus `compute`, **Inspect CFG & Slice**):

```ebe
fn compute(text: str) -> Result<i32, AppError> {
    let _g = Guard { label: "compute" };
    let n = util::parse(text)?;
    let k = 5;
    let a = util::apply(|v| v + k, n);
    let b = util::apply_fn(util::double, n);
    let c = util::apply(triple, n);
    Ok(a + b + c + util::fib(10))
}
```

the last blocks are drawn as

```text
bb12 · L25            bb13 · L25-26
_21 = a               _18 = _23 Add _24
_24 = fib(10) -> bb13 drop _g -> bb14
```

`_23` is never defined in any box, and the construction of `Ok(..)` is not shown at all:
`crates/ebe-inspect/src/assets/app.js:1168-1169` renders `b.summary[0]` (cut to 32
characters) and the terminator (cut to 34) and nothing else, with no "+N more" mark and no
tooltip with the full block. The boxes are placed three per row in block order, so edges
run across other boxes (`bb2 -> bb6`, `bb5`'s row), and temporaries appear under compiler
names (`_12 = closure_release as *u8`, `_5 = discriminant(_4)`).

The table under the diagram (ownership lifecycle) and the slice in the source pane are
correct and readable; the diagram is the weak part of the tab. `ebe inspect flow` in the
terminal prints every statement.

**Expected**
Either every statement of a block (scrollable or on hover), or an explicit "+3 more";
a layout where edges follow control flow; source-level names where a temporary stands for
an expression.

**Suggested direction**
Show the full statement list on hover or click (the data is in the response), mark elided
statements, lay blocks out in layers by dominance or simply by a DFS order with back edges
on the side, and consider collapsing straight-line chains (`bb7 -> bb8 -> bb9`) so the
picture has one box per source-level branch.

**Acceptance criteria**
- No statement of the function is unreachable from the diagram (visible, hover or
  expansion), and a block with hidden statements says how many.
- A viewer test renders a block with five statements and finds all five.

**Size**: M
**Related**: INSP-022, INSP-015

### INSP-024: Trace tables show mangled symbol names, an inclusive time larger than the recording for recursion, and same-named functions without their type

- Status: fixed. Checked at 6415328d on 2026-12-22. Tests `a_trace_names_methods_by_their_type_and_generic_functions_by_their_arguments` and `the_time_of_a_recursive_edge_counts_nested_calls_once` pass.
- Severity: low
- Kind: usability
- Feature: Trace: dynamic edges, functions table
- Checked: ran

**Evidence**

Probe with `pub fn fib(n: i32) -> i32 { if n < 2 { n } else { fib(n - 1) + fib(n - 2) } }`
called as `fib(10)` on the main thread and `fib(16)` on a spawned thread; two impls of
`Shape::area`; `largest<T>` used with `i32` and `f64`. `ebe run --trace`, then the Trace &
Coverage tab:

```text
TRACE DURATION 343.8 µs
Dynamic Edges
Caller                         Callee                         Calls  Time
_E175753345_1938689_fib        _E175753345_1938689_fib        3368   1.42 ms
_E175753345_1118253_is_even    _E175753345_477538_is_odd      5      1.29 µs
_E2645759278_1475227_main      _E2645759278_426525_compute    3      ...
```

- The edges table prints the linker names (`crates/ebe-inspect/src/assets/app.js:1659`
  writes `e.from` / `e.to` as they come); every other table of the tab prints `fib`,
  `main`.
- The `fib -> fib` edge reports 1.42 ms in a recording that lasts 343.8 µs: inclusive
  times of nested recursive calls are added up.
- The functions table has two rows named `area` (package `geo`) and two named `largest`
  (package `util`) with nothing to tell the impls or instantiations apart.
- The flame graph header shows "492.8 µs" (the sum over both threads) next to a duration
  tile of 343.8 µs, with no explanation; `main`'s self time includes the time it waits in
  `join`.

**Expected**
Readable names everywhere; a time that cannot exceed the recording (or a column named for
what it is); impl type and type arguments in names.

**Suggested direction**
Resolve the edge endpoints through the same map the other tables use; for a recursive
edge count only the outermost activation; name rows `Circle::area`,
`largest<f64>` (needs INSP-001's stable names); label the flame graph total "CPU time over
all threads" and note that self time is wall-clock.

**Acceptance criteria**
- No `_E..._` name is visible in the tab.
- For the probe, the `fib -> fib` time is at most the recording's duration.
- The two `area` rows carry their type.

**Size**: S
**Related**: INSP-001

### INSP-025: The Semantic Diff view shows no source: not what changed, only that something did

- Status: fixed. Checked at 6415328d on 2026-12-22. The `viewer.test.cjs` cases for base and new text pass.
- Severity: medium
- Kind: missing capability
- Feature: Semantic Diff view
- Checked: ran

**Evidence**

With a body edit (`x * 2` to `x * 2 + 0` in `util::double`) and an added function, the
view lists

```text
added             brand_new      +1   +1 / -0   src/main.ebe:16
behavior_changed  util::double    0   +0 / -0   src/util/util.ebe:17
```

Clicking a row switches to the Call Explorer with the function focused and its *current*
source; there is no before/after text, no highlighted lines and no MIR or call-level
explanation of why the function counts as changed. (The code loads the base revision's
file only for symbols that no longer exist: `app.js` around line 1034.) For a false
positive like INSP-020 the user has no way to see, in the tool, that nothing changed.
"CC Δ 0, Calls Δ +0 / -0" is all the evidence offered.

**Expected**
A review tool shows the change: old and new source of the function side by side (the
endpoint `/api/source?file=..&base_commit=..` already serves the old file), with the
changed lines marked, and for `behavior_changed` the reason (which statements, calls or
constants differ).

**Suggested direction**
Add a two-pane function diff to the row click, driven by the two source ranges the diff
already knows; keep the jump to the Call Explorer as a link. Report the first differing
MIR statement's line as the reason.

**Acceptance criteria**
- Clicking a changed symbol shows base and working-tree text of that function with the
  differing lines marked.
- Removed symbols keep showing the base text; added ones the new text.

**Size**: M
**Related**: INSP-020, INSP-014

### INSP-026: The Architecture tab does not scale past a few packages: scroll-only map, top-20 hotspots that rank popular helpers

- Status: partly fixed. Checked at 6415328d on 2026-12-22. Search and table sorting work. With 40 packages in a 1400 px window, the map stops at 20% zoom and shows only half of them.
- Severity: low
- Kind: usability
- Feature: Architecture: package map, hotspot table
- Checked: ran

**Evidence**

Any project, scope **All (+ core)**: 40 packages, 4,405 functions.

- The package map is a 1792x950 SVG in an 828x540 box with scroll bars; there is no zoom,
  no fit-to-view, no search or filter, and 137 curved edges overlap into a fan. The picture
  cannot be seen whole.
- The hotspot table shows the first 20 rows (`app.js:202`, `m.hotspots.slice(0, 20)`) with
  no "more" control and no sorting. Its top rows at this scope are

  ```text
  404  core::String::push_str   cc 1   in 402
  401  core::as_str             cc 1   in 400
  400  core::toml::reflected    cc 37  in 9
  391  core::panic_bounds       cc 1   in 389
  ```

  so the score is, in practice, fan-in: three of the first four "hotspots" are one-line
  helpers. (The formula is INSP-014; the complexity column is INSP-004.)
- After switching scope, the highlighted box (`core/app`) and the open panel
  ("Package: util") no longer match.
- The right-hand panel is an empty frame until a package is clicked.

**Expected**
Fit and zoom on the map, a filter by name, hotspots that can be sorted by any column and
paged, a score that does not put `push_str` first.

**Suggested direction**
Wheel zoom and drag on the SVG (the trace timeline already has both), a "fit" button,
click-to-sort headers, and a score that needs complexity (for example `cc * log(1 + in)`),
documented in a tooltip.

**Acceptance criteria**
- At 40 packages the whole map can be brought into view and a package found by typing.
- The hotspot table can be sorted by cc, in, out and lines and shows more than 20 rows on
  request.
- Selection highlight and panel agree after a scope change.

**Size**: M
**Related**: INSP-014, INSP-008

### INSP-027: Call Explorer details disagree with each other

- Status: fixed. Checked at 6415328d on 2026-12-22. The `viewer.test.cjs` cases for fan-out, passed functions and filter counts pass.
- Severity: low
- Kind: usability
- Feature: Call Explorer
- Checked: ran

**Evidence**

On the probe's `main` and `compute` (source under INSP-023; `apply` takes a closure
`|i32| -> i32`, `apply_fn` takes `fn(i32) -> i32`):

- The focus box says "0 callers · 14 callees" while the chip above the source says
  "fan-out 18" for the same function with the same filters.
- The outline of `compute` lists `triple  L24` as a call made by `compute` for
  `util::apply(triple, n)`, where `triple` is only passed; for
  `util::apply_fn(util::double, n)` on L23 nothing is listed (INSP-003). The same thing is
  shown two ways depending on the parameter's type.
- `shapes[0].describe()`, a call of a trait's default method through `Box<dyn Shape>`,
  appears only as "indirect call · L51 · through a value" and only when **Indirect sites**
  is ticked (off by default), while `s.area()` on the same kind of value is drawn as an
  edge to `Shape::area` (INSP-002).
- With **Glue** ticked, formatting glue appears, but the drop of `_g` (which calls a user
  function) never does.
- The trail at the top right (`double › compute › main`) is the visit history; it reads as
  a call path, which it is not.

**Expected**
One number for callees; passing a function shown as "passes" (a reference edge) for both
closure and pointer parameters; indirect sites visible by default with a count; drops of
types with a user `Drop` shown as calls; history labelled as history.

**Suggested direction**
Derive both labels from one count; add a reference edge kind (see INSP-003) and draw it
dotted; default **Indirect sites** to on, or show "3 indirect sites hidden"; label the
trail "Visited".

**Acceptance criteria**
- The two fan-out numbers agree for every function of the probe.
- `triple` and `double` are both shown, the same way, as passed and not called.
- An unticked filter that hides something says how many items it hides.

**Size**: S
**Related**: INSP-002, INSP-003

## Not covered

- The web UI itself (`--serve` in a browser, `assets/app.js`): reviewed by the lead; I
  called its HTTP endpoints only.
- `--coverage .ebe/coverage/counted` (the directory form): read the loader
  (`crates/ebe-engine/src/trace/mod.rs`, `load_coverage_overlay`), did not run it. LCOV
  input was run and is correct.
- Rendering DOT with graphviz (`dot` is not installed) and Mermaid in a renderer; opening
  the `.pftrace` in ui.perfetto.dev (network). Both exports were checked structurally by
  scripts in `insp/tools/`.
- LLVM builds: the inspector works on the front end's MIR and does not depend on the back
  end; traces were recorded with Cranelift dev builds only.
- `--trace-exclude` beyond seeing its suggestion; `ebe test --trace` beyond one run that
  produced a merged two-test trace which loaded.
- Linux and Windows (thread naming in `core/trace.ebe` changed for Linux on main): macOS only.
- Traces larger than 60 MB and the 1 G default limit; memory of the `--serve` trace loader.
- `inspect diff` with git dependencies, on Windows line endings (the `core.autocrlf`
  change on main), and with a working tree that does not compile (the code refuses with
  "analysis … is incomplete"; not run).
- The eleven-edit diff matrix in `insp/diffrepo` and the HTTP/coverage checks on
  `insp/probe` were first run on 30e6f6f; on 57414ae I re-ran the diff cases that became
  findings (`insp/r1_ids`, `insp/r6_move`), all HTTP endpoints on `insp/tr`, and the
  probe's CLI queries, but not the full diff matrix. The code paths involved did not
  change between the commits.
- DNS rebinding against the local server (no `Host` check) is noted in the HTTP
  assessment, not filed.
- The LSP surfaces that share this model (call hierarchy, "Focus Dataflow Slice").

- Web UI: the editor links (VS Code, Zed) were not followed; the UI was driven in one Chromium-based browser at one window size; keyboard navigation and screen-reader behaviour were not examined; the Perfetto export was not opened in ui.perfetto.dev.
