# Technical review of Ebe: language, core library, tools and inspector

Status of this document: a review, written to be worked through finding by finding. Every
finding has a stable ID, is self-contained (sources, commands, output, acceptance criteria)
and started with status `open`. Nothing in the repository was changed by the review.

The statuses were checked again at commit 6415328d on 2026-12-22. Each finding now has one of
four statuses: `fixed`, `partly fixed`, `open` or `not re-checked`. The verdict tables further
down are kept as history and describe the code at 57414ae.

| Area | Fixed | Partly fixed | Open | Not re-checked | Total |
|---|---:|---:|---:|---:|---:|
| `LANG` | 24 | 3 | 0 | 0 | 27 |
| `CORE` | 30 | 3 | 0 | 0 | 33 |
| `TOOL` | 11 | 1 | 0 | 0 | 12 |
| `LSP` | 14 | 1 | 0 | 1 | 16 |
| `INSP` | 26 | 1 | 0 | 0 | 27 |
| `VEND` | 3 | 1 | 0 | 0 | 4 |
| All | 108 | 10 | 0 | 1 | 119 |

- **Commit reviewed:** `main` at 57414ae ("Add missing docs", 2026-12-10); `ebe --version`
  prints `57414ae6cd51`. Work began on an older branch tip (30e6f6f); when the target moved
  both compilers were rebuilt and every reproduction was run again on 57414ae. Where a pasted
  output is older, the finding says so.
- **Date:** 2026-12-11.
- **Environment:** macOS on arm64 (18 cores), `cc` from the system toolchain, LLVM 22 for the
  LLVM back end. Two compilers built from the commit: `target/debug/ebe` (Cranelift only,
  `just build`) and the LLVM-enabled build (`just build-llvm`). Both builds succeeded.

## Files

| File | Area | Finding IDs |
|---|---|---|
| [language.md](language.md) | The language: semantics, ownership, generics, traits, reflection, FFI, threads | `LANG-001`..`013`, `LANG-101`..`115` |
| [core-library.md](core-library.md) | `core/`: collections, text, serializers, files, processes, sync, networking | `CORE-001`..`019`, `CORE-101`..`114` |
| [toolchain.md](toolchain.md) | `ebe` commands, manifest, dependencies, daemon and caches, fmt, test, doc, watch, back ends | `TOOL-001`..`012` |
| [editor-support.md](editor-support.md) | `ebe lsp`, the VS Code and Zed extensions | `LSP-001`..`016` |
| [inspector.md](inspector.md) | `ebe inspect`: graph model, queries, diff, flow, traces, MCP, web UI | `INSP-001`..`027` |
| [vendor.md](vendor.md) | `vendor/` packages, surveyed only | `VEND-001`..`004` |

IDs are stable; `LANG-010` is not used (it duplicated `CORE-010`). Gaps in the numbering are
deliberate (each reviewer had its own range).

## Method

1. **Inventory from the code.** Features were listed from the sources, not from the
   documentation: the parser and checker for the language, `core/` for the library, the clap
   definitions in `crates/ebe/src/main.rs` and `--help` for the commands, the server's
   capability list for the editor support, `crates/ebe/src/inspect.rs`, the MCP tool list,
   the HTTP routes and the web assets for the inspector. Claims in `README.md`, `docs/` and
   `CHANGELOG.md` were then compared against that list.
2. **Evaluation by use.** Each feature was exercised with small programs written for the
   purpose, aimed at edges and at combinations (generics with drops, closures with trait
   objects, threads with channels, hostile input for parsers). Where it made sense the same
   program ran on the Cranelift development build and on `--release --backend llvm`, and
   the outputs were compared. Ground truth came from outside the tool under test wherever
   possible: Python and system tools for number formatting, compression, digests, TOML and
   `fmod`; C for the ABI; generated projects with a known call graph for the inspector; a
   hand-written LSP client for the language server; a browser for the web UI.
3. **The question asked of each feature** was whether someone writing a real program gets
   value from it today, and whether it is what it appears to be. A feature that looks
   complete in a demonstration and gives a wrong or empty answer on ordinary input is rated
   by the ordinary input.
4. **Findings were attacked before they were filed.** A finding had to survive a second
   attempt to explain it away (documented limit, misuse, environment). Documented limits are
   not findings unless the documentation and the behaviour disagree.
5. **Independent re-run.** The review was split by area among several reviewers working in
   parallel. The lead reviewer then re-ran, on 57414ae, the reproductions of every critical
   finding and of most high ones, and a sample of the rest (list under "Verification").

### Verdict scale

| Verdict | Meaning |
|---|---|
| Solid | Does what it claims on ordinary and hostile input; no finding above low |
| Usable, with gaps | Real and worth using; has limits or defects a user will meet (see findings) |
| Partial | Works for part of what it presents; the rest is missing or wrong |
| Facade | Present and demonstrable, but gives no usable result for real work |
| Broken | Gives wrong results or fails in normal use |
| Unverified | Could not be run here; the row says what stopped it |

"Checked: ran" means the behaviour was observed; "read code only" means it was not, and such
a row is never rated on the strength of the reading alone above Unverified, except where the
finding says explicitly that it is a code reading.

### Severity scale

critical: wrong code, a crash, data loss, or silently wrong answers. high: a feature fails
at its main purpose, or a trap that costs users real time or data in ordinary use. medium:
a real limitation with a workaround. low: polish, small inconsistencies, documentation.

## Executive summary

**The compiler and the core of the language are real.** Ownership and drops, closures,
generics, traits and trait objects, integer semantics, formatting, threads and the C ABI were
attacked with several hundred probe programs on two back ends, and the two back ends never
disagreed on a result. Incremental builds matched clean builds across more than thirty kinds
of edit. The core library survived model checking, cross-checks against other
implementations and about 200,000 mutated inputs per serializer format without a crash.
`ebe test`, `ebe doc`, `ebe watch` (including `--hot`), the language server's diagnostics,
navigation and rename, and the runtime trace recorder and viewer do what they say. Very
little of what was examined is a facade. The weaknesses are specific, and most of the
serious ones are small to fix.

**The most important problems, in order:**

1. **Safe code can double-free.** The move checker accepts the same non-copy variable moved
   twice inside one statement (`take2(d, d)`, `(d, d)`, `[d, d]`, a struct literal, a generic
   `fn dupe<T>(t: T) -> (T, T) { (t, t) }`). Every value is then dropped twice, on both back
   ends. This is the one hole found in the language's central safety claim.
   ([LANG-001](language.md))
2. **The float `%` operator returns wrong numbers.** It is computed as
   `a - trunc(a / b) * b`: `1e22 % 3.0` is `0.0`, `f64::MAX % 3.0` is `-inf`, `1.0 % inf` is
   NaN, `1.0 % 0.1` is `0.0`. Both back ends. ([CORE-001](core-library.md))
3. **A valid type declaration can take the machine down.** A generic type that contains
   itself with a larger type argument (`enum L<T> { N(T, Box<L<Vec<T>>>), E }`) makes
   `ebe check` loop with unbounded memory (about 2 GB after six seconds, tens of GB within
   minutes), inside the daemon, so the editor triggers it too. ([LANG-101](language.md))
4. **The inspector's static model gives confident wrong answers where programs use traits.**
   Calls through traits and `dyn` never reach an impl, so `callers`, `path` and the diff's
   blast radius answer "none" for code that runs ([INSP-002](inspector.md)); `Drop` impls,
   static initializers and functions passed as pointers have no edges at all
   ([INSP-003](inspector.md)); trait-impl methods are identified by position (`pkg::area#1`),
   so adding an impl makes the diff report untouched methods as added or modified
   ([INSP-001](inspector.md)); and `inspect diff` marks untouched functions as
   `behavior_changed` whenever a line is inserted above a function that can panic
   ([INSP-020](inspector.md)). For direct calls the same model was exact on a 30,000-function
   project. The tool cannot tell its user which case they are in, and it is offered to
   coding agents through MCP with descriptions that do not mention the blind spots.
5. **Silent data loss and silently hidden failures in the library.** `fs::copy` of a file
   onto itself (or its hard link, or a symlink to it) empties the file and returns `Ok(0)`
   ([CORE-103](core-library.md)); the CSV reader merges rows when an unquoted field contains
   a `"` ([CORE-002](core-library.md)); `Test::skip` after a recorded failure reports the
   test as skipped and the run as passed, exit status 0 ([CORE-003](core-library.md)); and
   `Some::<u8>(100000)` compiles to an `Option<i32>` because type arguments on an enum
   variant are ignored ([LANG-103](language.md)).

**Next in line:**

- Errors that only appear at instantiation (cloning a type with a destructor in generic
  code, `type_info` of a type without `#[reflect]`) are not found by `ebe check`, so not by
  the editor either, and are reported by `ebe build` without a file or line
  ([LANG-102](language.md)).
- The core library sources that the compiler extracts into the machine-wide cache are
  trusted for ever once extracted. An edit there, which go-to-definition in an editor makes
  one keystroke away, breaks every project on that compiler build, and neither `ebe clean`
  nor `ebe cache clean` repairs it ([TOOL-002](toolchain.md), [LSP-003](editor-support.md)).
  This happened by accident during this review.
- `http::Server` is not ready to face a network: a handful of idle connections stalls it,
  slow requests are never cut off ([CORE-101](core-library.md)), and header values are
  written without checking for line breaks ([CORE-102](core-library.md)).
- Completion after `.`, the most used editor feature, offers nothing useful on `Box<T>`,
  `Box<dyn Trait>`, `&dyn Trait` and bounded type parameters
  ([LSP-002](editor-support.md)).
- `ebe fmt` needs two runs to reach its fixed point on nested one-line blocks, so
  `ebe fmt --check` can fail straight after `ebe fmt` ([TOOL-003](toolchain.md)).
- The first program in `README.md` does not compile ([LANG-012](language.md)).

**What is thin rather than wrong** (looks like a feature, gives little): the coverage overlay
in the web inspector ([INSP-021](inspector.md)), the Types & Traits diagram
([INSP-022](inspector.md)), `inspect graph --format scip` ([INSP-010](inspector.md)), the
`no_package_cycles` rule ([INSP-011](inspector.md)), the language server's type hierarchy
([LSP-010](editor-support.md)), and `async`/`await` (reserved syntax, documented as such).

**What is strong and should be protected by tests as it is:** drop elaboration and drop
flags; the C ABI for structs by value (31 shapes through 9 call paths, equal to C on both
back ends); float parsing and printing (60,039 cases bit-exact against Python); the
serializers under fuzzing; incremental build correctness; the test runner; in-place hot
patching; LSP rename (20 renames applied, all still compiling and passing); the inspector's
direct call graph, dataflow slices, ownership events and the whole runtime-trace path
(recording, the documented binary format, summary, Perfetto export, and a viewer that stays
instant at 22.8 million events).

### The inspector, in one paragraph

The inspector is two tools of different maturity under one name. The **runtime side**
(traces, frames and regions, the timeline and flame graph) is Solid and immediately useful.
The **static side** is exact for direct calls and good at function-level dataflow, and is
unreliable exactly where an Ebe program is most Ebe: trait dispatch, destructors, function
values, and anything identified by a trait-impl method. The semantic diff, which is the
feature with the most promise for code review, inherits all of these and adds two
false-positive sources of its own, so today its "N meaningful changes" cannot be trusted in
either direction. The web UI presents the model attractively and does not say where the
model is blind; three of its views (types diagram, CFG picture, coverage) are closer to
decoration than to tools. Fixing four model defects (INSP-001, 002, 003, 020) would change
the verdict on most of the inspector's rows at once.

## Counts

Feature verdicts by area (one row of an inventory table is one feature; the vendor rows are packages):

| Area | Features | Solid | Usable, with gaps | Partial | Facade | Broken | Unverified | Other |
|---|---|---|---|---|---|---|---|---|
| [Language](language.md) | 84 | 55 | 22 | 2 | 1 | 2 | 1 | 1 |
| [Core library](core-library.md) | 90 | 58 | 25 | 2 | 0 | 1 | 4 | 0 |
| [Compiler and CLI](toolchain.md) | 42 | 23 | 15 | 0 | 0 | 0 | 4 | 0 |
| [Editor support](editor-support.md) | 42 | 17 | 14 | 2 | 1 | 0 | 5 | 3 |
| [Inspector](inspector.md) | 60 | 22 | 22 | 9 | 4 | 2 | 1 | 0 |
| [Vendor](vendor.md) | 57 | 15 | 21 | 0 | 0 | 0 | 21 | 0 |
| **Total** | **375** | **190** | **119** | **15** | **6** | **5** | **36** | **4** |

"Other" is four rows that are not verdicts on the scale: three language-server requests that are simply not offered, and tuple structs, which the language does not have. Two FFI rows are Solid on arm64 macOS only, and `async`/`await` is counted as Facade although the documentation says plainly that it is reserved syntax.

Findings by area and severity:

| Area | Findings | critical | high | medium | low |
|---|---|---|---|---|---|
| Language | 27 | 2 | 2 | 10 | 13 |
| Core library | 33 | 1 | 5 | 8 | 19 |
| Compiler and CLI | 12 | 0 | 2 | 2 | 8 |
| Editor support | 16 | 0 | 2 | 5 | 9 |
| Inspector | 27 | 2 | 4 | 11 | 10 |
| Vendor | 4 | 0 | 0 | 0 | 4 |
| **Total** | **119** | **5** | **15** | **36** | **63** |

By kind: bug 51, usability 31, missing capability 15, docs mismatch 11, facade 5, performance 4, test gap 2. By size: S 85, M 30, L 4.

## Suggested order of work

Ordered by harm first, then by what unblocks other work. "→" means "do before".

**1. Wrong results and data loss with small fixes (do first; all size S).**
[LANG-001](language.md) (double move), [CORE-001](core-library.md) (float `%`),
[CORE-103](core-library.md) (`fs::copy` onto itself), [CORE-003](core-library.md)
(`Test::skip` hides failures), [LANG-103](language.md) (variant type arguments),
[CORE-002](core-library.md) (CSV quote rule), [CORE-102](core-library.md) (header line
breaks). None depends on another. Each needs a regression test; LANG-001 notes that the move
checker's tests have no case with two moves in one statement.

**2. Compiler robustness.**
[LANG-101](language.md) (unbounded instantiation; needs a depth or size limit with a
diagnostic). [LANG-102](language.md) (instantiation errors in `ebe check`, with locations)
→ [LANG-104](language.md), [LANG-106](language.md), [LANG-111](language.md), which are
instances of "the build fails late without a location" and become mostly message work once
LANG-102 exists. [LANG-005](language.md) (stack overflow report) and
[LANG-003](language.md) (LLVM backtrace names) are independent. [CORE-005](core-library.md)
and [CORE-004](core-library.md) (`glob`) are independent and small.

**3. Trust in what gets built.**
[TOOL-002](toolchain.md) (verify or protect the extracted core) → [LSP-003](editor-support.md)
(same root cause; read-only files or a content check fixes both).
[TOOL-001](toolchain.md) (symlinked path dependency), [TOOL-003](toolchain.md) (fmt fixed
point), [TOOL-004](toolchain.md) (unknown manifest keys) are independent.

**4. The inspector's model (the order matters).**
[INSP-001](inspector.md) (stable, readable ids for trait-impl methods)
→ [INSP-006](inspector.md) and [INSP-020](inspector.md) (the diff hash: position-free and
file-free) → [INSP-025](inspector.md) (show the change), [INSP-024](inspector.md) (names in
trace tables), and the naming parts of [LSP-009](editor-support.md) and
[LSP-011](editor-support.md).
[INSP-002](inspector.md) (trait and `dyn` edges to candidate impls) → [INSP-003](inspector.md)
(drops, statics, function references) → blast radius, [INSP-027](inspector.md), and an
honest "indirect sites" count everywhere. The language server has the same gap for trait
methods ([LSP-004](editor-support.md), [LSP-005](editor-support.md),
[LSP-009](editor-support.md)); one shared "trait method ↔ impl methods" relation would serve
both.
[INSP-004](inspector.md) (complexity) → [INSP-014](inspector.md), [INSP-026](inspector.md)
(hotspot score). [INSP-005](inspector.md) (say when the graph is partial) and
[INSP-018](inspector.md) (MCP limits and honest tool descriptions) should land before the
MCP server is recommended to agents. Then the views: [INSP-021](inspector.md),
[INSP-022](inspector.md), [INSP-023](inspector.md).

**5. Editor.**
Confirm [LSP-001](editor-support.md) in VS Code with two projects open (code reading only;
five minutes with an editor settles it). [LSP-002](editor-support.md) →
[LSP-006](editor-support.md) → [LSP-007](editor-support.md) (completion, in order of how
often users meet them). [LSP-008](editor-support.md) (start with a broken manifest).

**6. Library capabilities.**
[CORE-101](core-library.md) → [CORE-111](core-library.md) (HTTP server: timeouts and
connection handling first, then streaming, shutdown, upgrade). [CORE-007](core-library.md)
and [LANG-107](language.md) are one piece of work (reflection of `Box`, `Set`, `Deque`,
`Heap`, sorted collections) → better [CORE-006](core-library.md) (JSON value, pretty
printer). [CORE-104](core-library.md), [CORE-105](core-library.md),
[CORE-106](core-library.md) are independent and small. [LANG-105](language.md) (`dyn`
coercion sites) and [LANG-108](language.md) (`#[cfg]` on arms and statements) are language
design work of medium size.

**7. Low severity and documentation.** The rest, in any order;
[LANG-012](language.md) (README program) first because it is the first thing a visitor runs.
Adding `README.md` to the documentation test would have caught it.

## Verification

Reproductions re-run by the lead reviewer on 57414ae, independently of the reviewer who
filed them, all with the result filed:

- Language: LANG-001, 002, 003, 004 (first case), 005, 006, 007, 008, 009, 011, 012, 101
  (stopped after six seconds at 1.9 GB), 102, 103.
- Core library: CORE-001 (both back ends, against Python's `math.fmod`), 002, 003, 102, 103,
  106.
- Toolchain: TOOL-001, 003, 004. TOOL-002 was met by accident before it was filed: an
  experiment on a shared cache broke every other reviewer's builds until the extracted
  `core` directories were removed by hand.
- Editor support: LSP-002, 006, 008.
- Inspector: INSP-001, 002, 003, 004, 005, 007, 008, 019; INSP-020 to 027 are the lead
  reviewer's own (web UI and diff).

Not re-run independently (they rest on the filing reviewer's run): the remaining low and
medium findings, CORE-101 (needs a hand-started server and about a minute), and the vendor
survey. LSP-001, CORE-111, CORE-114 and LSP-016 are code readings and say so.

## Not covered, and why

- **Other platforms.** Everything ran on macOS arm64. Linux, Windows, x86-64, iOS, Android
  and their bundles, simulators and physical devices were not used (remote machines and
  devices were out of bounds for this review). WebAssembly was limited to `hello` under
  node. Rows that depend on these are Unverified. In particular the C ABI results hold for
  arm64 macOS only, and float variadic arguments on x86-64 are an open question
  ([LANG-115](language.md)).
- **Running editors.** No editor was launched. The language server was driven over stdio by
  a test client; the VS Code extension's unit tests and type check ran; the Zed extension
  was read. Debugging through the VS Code extension is Unverified.
- **Vendor packages.** Surveyed, not reviewed: each was checked, its examples built, its
  headless tests run. 21 packages need a window, GPU, audio device or network peer to show
  anything and are Unverified beyond "builds". Nothing was built for LLVM or another target.
- **The repository's own test suites** were not run as part of the review (the review
  tested behaviour from outside); `ebe test --core` was run and passes.
- **Performance.** No benchmark claims were checked, except where a probe made a cost
  visible (glob matching, references in a 22,000-line file, inspector and trace scale).
- **`CHANGELOG.md`** was not checked claim by claim (about 2,500 lines); a handful of recent
  entries were checked and hold.
- **Distribution.** `crates/xtask`, `packaging/` and the installers were read only.
  `[native.cargo]` and `pkg-config` libraries were not built.
- **Inspector.** The Perfetto export was validated structurally and not opened in the
  Perfetto UI; DOT output was not rendered; coverage from `.ebe/coverage/counted` was not
  run; editor links in the web UI were not followed.
- Each area file ends with its own "Not covered" list, which is more detailed.

## Index of findings

Sorted by severity, then by area. "Checked" says whether the reviewer ran the reproduction or only read code.

### Critical

| ID | Title | Kind | Size | Checked | Status |
|---|---|---|---|---|---|
| [LANG-001](language.md#lang-001-the-move-checker-accepts-the-same-variable-moved-twice-in-one-statement-double-drop--double-free-in-safe-code) | The move checker accepts the same variable moved twice in one statement (double drop / double free in safe code) | bug | S | ran | fixed |
| [LANG-101](language.md#lang-101-a-type-that-holds-itself-with-a-larger-type-argument-hangs-the-compiler-and-exhausts-memory) | A type that holds itself with a larger type argument hangs the compiler and exhausts memory | bug | M | ran | fixed |
| [CORE-001](core-library.md#core-001-float--gives-wrong-results-for-large-quotients-and-infinite-divisors) | Float `%` gives wrong results for large quotients and infinite divisors | bug | S | ran | fixed |
| [INSP-001](inspector.md#insp-001-trait-impl-methods-get-ids-pkgnamen-the-diff-then-reports-untouched-methods-as-added-and-new-ones-as-modified) | Trait-impl methods get ids `pkg::name#N`; the diff then reports untouched methods as added and new ones as modified | bug | M | ran | fixed |
| [INSP-002](inspector.md#insp-002-calls-through-traits-and-dyn-never-reach-an-impl-and-callerspathblast-radius-answer-as-if-the-graph-were-complete) | Calls through traits and `dyn` never reach an impl, and `callers`/`path`/blast radius answer as if the graph were complete | bug | L | ran | fixed |

### High

| ID | Title | Kind | Size | Checked | Status |
|---|---|---|---|---|---|
| [LANG-102](language.md#lang-102-errors-found-at-instantiation-have-no-location-stop-at-the-first-one-and-ebe-check-does-not-find-them) | Errors found at instantiation have no location, stop at the first one, and `ebe check` does not find them | usability | L | ran | fixed |
| [LANG-103](language.md#lang-103-type-arguments-on-an-enum-variant-are-silently-ignored-somei645-is-an-optioni32) | Type arguments on an enum variant are silently ignored: `Some::<i64>(5)` is an `Option<i32>` | bug | S | ran | fixed |
| [CORE-002](core-library.md#core-002-csv-reader-treats-a-quote-inside-an-unquoted-field-as-the-start-of-a-quoted-part-and-merges-rows) | CSV reader treats a quote inside an unquoted field as the start of a quoted part and merges rows | bug | S | ran | fixed |
| [CORE-003](core-library.md#core-003-testskip-after-a-recorded-failure-reports-the-test-as-skipped-and-the-run-as-passed) | `Test::skip` after a recorded failure reports the test as skipped and the run as passed | bug | S | ran | fixed |
| [CORE-101](core-library.md#core-101-httpserver-stops-answering-while-idle-connections-occupy-its-threads-and-a-slow-request-is-never-cut-off) | `http::Server` stops answering while idle connections occupy its threads, and a slow request is never cut off | bug | L | ran | fixed |
| [CORE-102](core-library.md#core-102-http-header-values-with-line-breaks-are-written-as-they-are-response-splitting-in-the-server-header-injection-in-the-client) | HTTP header values with line breaks are written as they are: response splitting in the server, header injection in the client | bug | S | ran | fixed |
| [CORE-103](core-library.md#core-103-fscopy-of-a-file-onto-itself-or-onto-its-hard-link-empties-the-file-and-reports-success) | `fs::copy` of a file onto itself, or onto its hard link, empties the file and reports success | bug | S | ran | fixed |
| [TOOL-001](toolchain.md#tool-001-retargeting-a-symlinked-path-dependency-leaves-a-stale-program-until-ebetoml-changes-or-ebe-clean) | Retargeting a symlinked path dependency leaves a stale program until `ebe.toml` changes or `ebe clean` | bug | S | ran | fixed |
| [TOOL-002](toolchain.md#tool-002-the-core-library-extracted-into-the-machine-wide-cache-is-never-verified-an-edit-there-changes-every-project-and-ebe-clean--ebe-cache-clean-do-not-undo-it) | The core library extracted into the machine-wide cache is never verified; an edit there changes every project and `ebe clean` / `ebe cache clean` do not undo it | bug | M | ran | fixed |
| [LSP-001](editor-support.md#lsp-001-vs-code-the-language-server-of-a-second-project-fails-to-start-because-every-server-registers-the-command-ebefetch) | VS Code: the language server of a second project fails to start, because every server registers the command `ebe.fetch` | bug | S | read code only | not re-checked |
| [LSP-002](editor-support.md#lsp-002-completion-after--offers-no-members-for-boxt-boxdyn-trait-dyn-trait-and-bounded-type-parameters) | Completion after `.` offers no members for `Box<T>`, `Box<dyn Trait>`, `&dyn Trait` and bounded type parameters | missing capability | M | ran | fixed |
| [INSP-003](inspector.md#insp-003-implicit-and-by-reference-uses-produce-no-edge-drop-static-initializers-functions-passed-as-pointers) | Implicit and by-reference uses produce no edge: `Drop`, static initializers, functions passed as pointers | missing capability | M | ran | fixed |
| [INSP-004](inspector.md#insp-004-cyclomatic-complexity-drops-by-one-for-every-early-return-and-every-) | Cyclomatic complexity drops by one for every early `return` and every `?` | bug | S | ran | fixed |
| [INSP-005](inspector.md#insp-005-on-a-project-with-a-compile-error-queries-answer-from-a-partial-graph-with-exit-0-and-no-warning) | On a project with a compile error, queries answer from a partial graph with exit 0 and no warning | bug | S | ran | fixed |
| [INSP-020](inspector.md#insp-020-inspect-diff-reports-untouched-functions-as-behavior_changed-when-lines-above-them-move) | `inspect diff` reports untouched functions as `behavior_changed` when lines above them move | bug | S | ran | fixed |

### Medium

| ID | Title | Kind | Size | Checked | Status |
|---|---|---|---|---|---|
| [LANG-002](language.md#lang-002-an-aggregate-constant-whose-array-type-uses-a-constant-length-is-rejected-with-a-wrong-message) | An aggregate constant whose array type uses a constant length is rejected with a wrong message | bug | S | ran | partly fixed |
| [LANG-003](language.md#lang-003-panic-backtraces-name-the-wrong-functions-on-the-llvm-back-end) | Panic backtraces name the wrong functions on the LLVM back end | bug | S | ran | fixed |
| [LANG-004](language.md#lang-004-one-unsupported-construct-produces-a-cascade-of-unrelated-syntax-errors-and-never-says-what-is-unsupported) | One unsupported construct produces a cascade of unrelated syntax errors, and never says what is unsupported | usability | M | ran | partly fixed |
| [LANG-005](language.md#lang-005-a-stack-overflow-ends-a-development-build-with-a-bare-sigsegv-and-loses-the-output-printed-before-it) | A stack overflow ends a development build with a bare SIGSEGV and loses the output printed before it | usability | M | ran | fixed |
| [LANG-012](language.md#lang-012-the-first-program-in-readmemd-a-quick-taste-does-not-compile) | The first program in `README.md` ("A quick taste") does not compile | docs mismatch | S | ran | fixed |
| [LANG-104](language.md#lang-104-a-trait-method-named-through-the-trait-shapesides-used-as-a-value-passes-the-checker-and-fails-the-build-without-a-location) | A trait method named through the trait (`Shape::sides`) used as a value passes the checker and fails the build without a location | bug | S | ran | fixed |
| [LANG-105](language.md#lang-105-a-value-becomes-a-dyn-only-at-the-outermost-expression-not-inside-someok-arrays-tuples-or-an-ifmatch-that-is-a-functions-result) | A value becomes a `dyn` only at the outermost expression: not inside `Some(..)`/`Ok(..)`, arrays, tuples, or an `if`/`match` that is a function's result | usability | M | ran | fixed |
| [LANG-106](language.md#lang-106-an-impl-of-eqfmtclone-with-a-bound-is-accepted-the-bound-is-not-enforced-and-the-build-can-end-in-internal-error) | An impl of `Eq`/`Fmt`/`Clone` with a bound is accepted, the bound is not enforced, and the build can end in "internal error" | bug | S | ran | fixed |
| [LANG-107](language.md#lang-107-reflection-stops-at-vecmapoption-box-cannot-be-described-and-set-deque-heap-are-described-as-their-private-fields) | Reflection stops at `Vec`/`Map`/`Option`: `Box` cannot be described, and `Set`, `Deque`, `Heap` are described as their private fields | missing capability | M | ran | fixed |
| [LANG-108](language.md#lang-108-cfg-works-on-fields-and-variants-but-not-on-the-match-arms-struct-literal-fields-or-statements-that-have-to-name-them) | `#[cfg]` works on fields and variants but not on the match arms, struct-literal fields or statements that have to name them | missing capability | M | ran | partly fixed |
| [CORE-004](core-library.md#core-004-globpatternmatches-takes-exponential-time-in-the-number-of-) | `glob::Pattern::matches` takes exponential time in the number of `*` | performance | S | ran | fixed |
| [CORE-005](core-library.md#core-005-globpatternnew-crashes-with-a-stack-overflow-on-deeply-nested-braces) | `glob::Pattern::new` crashes with a stack overflow on deeply nested braces | bug | S | ran | fixed |
| [CORE-006](core-library.md#core-006-corejson-has-no-pretty-printer-no-untyped-value-and-no-line-numbers-in-errors) | `core::json` has no pretty printer, no untyped value and no line numbers in errors | missing capability | M | ran | fixed |
| [CORE-007](core-library.md#core-007-box-sortedmap-and-sortedset-cannot-be-fields-of-a-reflect-type-set-deque-and-heap-serialize-as-their-private-fields-or-not-at-all) | `Box`, `SortedMap` and `SortedSet` cannot be fields of a `#[reflect]` type; `Set`, `Deque` and `Heap` serialize as their private fields or not at all | missing capability | M | ran | fixed |
| [CORE-104](core-library.md#core-104-fswrite_atomic-replaces-the-targets-permissions-with-0600-and-turns-a-symlink-into-a-regular-file) | `fs::write_atomic` replaces the target's permissions with 0600 and turns a symlink into a regular file | bug | S | ran | fixed |
| [CORE-105](core-library.md#core-105-a-panic-or-processexit-while-rawmode-is-alive-leaves-the-users-terminal-in-raw-mode) | A panic (or `process::exit`) while `RawMode` is alive leaves the user's terminal in raw mode | bug | S | ran | fixed |
| [CORE-106](core-library.md#core-106-cli-a-command-with-a-required-positional-can-never-reach-its-subcommands-the-documentations-builder-example) | `cli`: a command with a required positional can never reach its subcommands (the documentation's builder example) | bug | S | ran | fixed |
| [CORE-111](core-library.md#core-111-httpserver-and-wswebsocket-lack-what-a-long-lived-service-needs-streaming-responses-shutdown-upgrade-and-sending-while-receiving) | `http::Server` and `ws::WebSocket` lack what a long-lived service needs: streaming responses, shutdown, upgrade, and sending while receiving | missing capability | L | read code only | partly fixed |
| [TOOL-003](toolchain.md#tool-003-ebe-fmt-is-not-idempotent-on-nested-one-line-blocks-ebe-fmt---check-fails-right-after-ebe-fmt) | `ebe fmt` is not idempotent on nested one-line blocks; `ebe fmt --check` fails right after `ebe fmt` | bug | S | ran | fixed |
| [TOOL-004](toolchain.md#tool-004-unknown-sections-and-unknown-package-keys-in-ebetoml-are-silently-ignored) | Unknown sections and unknown `[package]` keys in `ebe.toml` are silently ignored | usability | S | ran | fixed |
| [LSP-003](editor-support.md#lsp-003-go-to-definition-into-core-opens-writable-files-of-the-shared-compiler-cache-a-saved-edit-there-breaks-every-project-and-is-never-detected) | Go to definition into `core` opens writable files of the shared compiler cache; a saved edit there breaks every project and is never detected | bug | S | ran | fixed |
| [LSP-004](editor-support.md#lsp-004-references-of-a-trait-method-and-of-its-impls-are-two-disjoint-sets) | References of a trait method and of its impls are two disjoint sets | missing capability | M | ran | fixed |
| [LSP-005](editor-support.md#lsp-005-a-trait-method-that-has-impls-cannot-be-renamed-and-the-refusal-does-not-say-why) | A trait method that has impls cannot be renamed, and the refusal does not say why | missing capability | M | ran | fixed |
| [LSP-006](editor-support.md#lsp-006-completion-ignores-the-syntactic-context-no-fields-in-struct-literals-and-patterns-no-packages-in-use-paths-full-list-inside-strings-and-comments) | Completion ignores the syntactic context: no fields in struct literals and patterns, no packages in `use` paths, full list inside strings and comments | missing capability | M | ran | fixed |
| [LSP-008](editor-support.md#lsp-008-ebe-lsp-exits-before-the-handshake-when-ebetoml-is-invalid-or-missing) | `ebe lsp` exits before the handshake when `ebe.toml` is invalid or missing | usability | M | ran | fixed |
| [INSP-006](inspector.md#insp-006-a-function-moved-to-another-file-of-its-package-is-reported-as-a-behavior-change-and-so-are-its-unchanged-callers) | A function moved to another file of its package is reported as a behavior change, and so are its unchanged callers | bug | M | ran | fixed |
| [INSP-007](inspector.md#insp-007-a-deny-rule-that-names-root-or-any-package-that-does-not-exist-passes-silently) | A `deny` rule that names `root`, or any package that does not exist, passes silently | usability | S | ran | fixed |
| [INSP-008](inspector.md#insp-008-hotspots-never-returns-more-than-50-entries-and-does-not-say-so) | `hotspots` never returns more than 50 entries and does not say so | bug | S | ran | fixed |
| [INSP-010](inspector.md#insp-010---format-scip-writes-json-that-no-scip-consumer-can-read) | `--format scip` writes JSON that no SCIP consumer can read | facade | M | ran | fixed |
| [INSP-012](inspector.md#insp-012-a-name-shared-by-two-symbols-with-the-same-qualified-name-resolves-silently-to-the-first-type-names-are-accepted-as-functions) | A name shared by two symbols with the same qualified name resolves silently to the first; type names are accepted as functions | bug | S | ran | fixed |
| [INSP-016](inspector.md#insp-016-inspect-errors-lists-every--as-a-construction-site-and-miscounts-fallible-functions) | `inspect errors` lists every `?` as a construction site and miscounts fallible functions | bug | S | ran | fixed |
| [INSP-018](inspector.md#insp-018-mcp-results-have-no-size-bound-malformed-input-gets-no-reply-and-tool-descriptions-hide-the-graphs-blind-spots) | MCP results have no size bound, malformed input gets no reply, and tool descriptions hide the graph's blind spots | usability | M | ran | fixed |
| [INSP-021](inspector.md#insp-021-the-coverage-overlay-draws-one-percentage-and-a-package-tint-per-line-coverage-is-served-but-never-shown) | The coverage overlay draws one percentage and a package tint; per-line coverage is served but never shown | facade | M | ran | fixed |
| [INSP-022](inspector.md#insp-022-the-type-and-error-propagation-diagrams-draw-straight-lines-through-unrelated-boxes) | The type and error-propagation diagrams draw straight lines through unrelated boxes | usability | M | ran | fixed |
| [INSP-023](inspector.md#insp-023-the-cfg-diagram-shows-one-statement-per-block-and-silently-drops-the-rest) | The CFG diagram shows one statement per block and silently drops the rest | usability | M | ran | fixed |
| [INSP-025](inspector.md#insp-025-the-semantic-diff-view-shows-no-source-not-what-changed-only-that-something-did) | The Semantic Diff view shows no source: not what changed, only that something did | missing capability | M | ran | fixed |

### Low

| ID | Title | Kind | Size | Checked | Status |
|---|---|---|---|---|---|
| [LANG-006](language.md#lang-006-gaps-in-mutability-and-duplicate-name-checks) | Gaps in mutability and duplicate-name checks | bug | S | ran | fixed |
| [LANG-007](language.md#lang-007-integer-range-patterns-that-cover-the-whole-type-are-reported-as-non-exhaustive) | Integer range patterns that cover the whole type are reported as non-exhaustive | missing capability | S | ran | fixed |
| [LANG-008](language.md#lang-008-a-float-literal-too-large-for-its-type-is-silently-infinity) | A float literal too large for its type is silently infinity | bug | S | ran | fixed |
| [LANG-009](language.md#lang-009-a-named-function-is-not-accepted-as-a-closure-inside-an-array-literal) | A named function is not accepted as a closure inside an array literal | bug | S | ran | fixed |
| [LANG-011](language.md#lang-011--and--are-true-for-an-aggregate-compared-with-itself-when-it-holds-nan) | `<=` and `>=` are true for an aggregate compared with itself when it holds NaN | bug | S | ran | fixed |
| [LANG-013](language.md#lang-013-the-error-handling-example-in-docslanguageerrorsmd-calls-ioread_file-which-does-not-exist) | The error-handling example in `docs/language/errors.md` calls `io::read_file`, which does not exist | docs mismatch | S | ran | fixed |
| [LANG-109](language.md#lang-109-coresyncarci32-is-a-type-inside-a-function-body-but-cannot-find-type-in-a-field-a-static-or-a-signature) | `core::sync::Arc<i32>` is a type inside a function body but "cannot find type" in a field, a static or a signature | bug | S | ran | fixed |
| [LANG-110](language.md#lang-110-the-bound-solver-gives-up-after-32-nested-impls-and-reports-that-a-type-does-not-implement-a-trait-it-implements) | The bound solver gives up after 32 nested impls and reports that a type "does not implement" a trait it implements | bug | S | ran | fixed |
| [LANG-111](language.md#lang-111-two-exports-of-one-name-end-in-an-internal-code-generation-error-and-a-dump-of-llvm-ir) | Two `#[export]`s of one name end in an internal code-generation error (and a dump of LLVM IR) | usability | S | ran | fixed |
| [LANG-112](language.md#lang-112-a-type-parameter-fixed-only-by-i-iteratoritem--t-on-the-impl-is-not-inferred-and-the-error-blames-the-wrong-thing) | A type parameter fixed only by `I: Iterator<Item = T>` on the impl is not inferred, and the error blames the wrong thing | usability | M | ran | fixed |
| [LANG-113](language.md#lang-113-an-inherent-impl-cannot-be-for-one-instantiation-impl-matrixf64-and-the-limits-list-does-not-say-so) | An inherent impl cannot be for one instantiation (`impl Matrix<f64>`), and the limits list does not say so | missing capability | S | ran | fixed |
| [LANG-114](language.md#lang-114-reflectmutset_f64-stores-inf-in-an-f32-for-a-number-that-does-not-fit-where-the-docs-say-such-numbers-are-refused) | `reflect::Mut::set_f64` stores `inf` in an `f32` for a number that does not fit, where the docs say such numbers are refused | bug | S | ran | fixed |
| [LANG-115](language.md#lang-115-docs-and-code-disagree-in-two-small-places-floating-point-variadic-arguments-and-drop_it-in-the-channel-example) | Docs and code disagree in two small places: floating-point variadic arguments, and `drop_it` in the channel example | docs mismatch | S | ran | fixed |
| [CORE-008](core-library.md#core-008-json-writes-an-f32-with-the-digits-of-the-f64-it-widens-to) | JSON writes an `f32` with the digits of the `f64` it widens to | docs mismatch | S | ran | fixed |
| [CORE-009](core-library.md#core-009-default-on-a-field-whose-type-has-no-default-is-only-reported-when-a-document-omits-the-field) | `#[default]` on a field whose type has no `Default` is only reported when a document omits the field | usability | S | ran | fixed |
| [CORE-010](core-library.md#core-010-the-debug-allocator-misses-a-write-after-free-unless-32-mib-are-freed-afterwards) | The debug allocator misses a write after free unless 32 MiB are freed afterwards | bug | S | ran | fixed |
| [CORE-011](core-library.md#core-011-datetimeformat-prints-unsupported-strftime-codes-literally) | `DateTime::format` prints unsupported strftime codes literally | missing capability | S | ran | fixed |
| [CORE-012](core-library.md#core-012-rngrange_f64-and-range_f32-do-not-validate-their-bounds-and-can-return-a-value-outside-them) | `Rng::range_f64` and `range_f32` do not validate their bounds and can return a value outside them | bug | S | ran | fixed |
| [CORE-013](core-library.md#core-013-the-messagepack-example-in-reflectionmd-states-the-wrong-size) | The MessagePack example in `reflection.md` states the wrong size | docs mismatch | S | ran | fixed |
| [CORE-014](core-library.md#core-014-sum-does-not-accept-the-items-of-iter-and-flatten-does-not-accept-vec-items) | `sum()` does not accept the items of `iter()`, and `flatten()` does not accept `Vec` items | usability | M | ran | partly fixed |
| [CORE-015](core-library.md#core-015-parse_float-accepts-c-only-notations-and-parse_uint-rejects-a-leading--that-parse_int-accepts) | `parse_float` accepts C-only notations and `parse_uint` rejects a leading `+` that `parse_int` accepts | usability | S | ran | fixed |
| [CORE-016](core-library.md#core-016-small-inconsistencies-in-number-handling-across-modules-mathmin-and-nan-out-of-range-floats-in-csv-and-messagepack) | Small inconsistencies in number handling across modules (`math::min` and NaN, out-of-range floats in CSV and MessagePack) | usability | S | ran | fixed |
| [CORE-017](core-library.md#core-017-typed-toml-errors-have-no-line-or-column) | Typed TOML errors have no line or column | usability | M | ran | fixed |
| [CORE-018](core-library.md#core-018-jsonread_into-leaves-the-target-half-updated-when-the-text-is-malformed) | `json::read_into` leaves the target half updated when the text is malformed | usability | S | ran | fixed |
| [CORE-019](core-library.md#core-019-duration-saturates-at-about-584-years-and-datefrom_days-prints-nonsense-years-for-large-inputs) | `Duration` saturates at about 584 years and `Date::from_days` prints nonsense years for large inputs | usability | S | ran | fixed |
| [CORE-107](core-library.md#core-107-threads-that-print-while-standard-output-is-blocked-spin-at-full-cpu) | Threads that print while standard output is blocked spin at full CPU | performance | S | ran | fixed |
| [CORE-108](core-library.md#core-108-printprintln-drop-write-errors-a-program-whose-output-cannot-be-written-exits-0) | `print`/`println` drop write errors: a program whose output cannot be written exits 0 | usability | S | ran | fixed |
| [CORE-109](core-library.md#core-109-ioerror-prints-failed-error-n-for-every-system-code-without-an-errorkind) | `io::Error` prints `failed (error N)` for every system code without an `ErrorKind` | usability | S | ran | fixed |
| [CORE-110](core-library.md#core-110-durationfrom_secs-from_millis-from_micros-and-times-wrap-around-silently) | `Duration::from_secs`, `from_millis`, `from_micros` and `times` wrap around silently | bug | S | ran | fixed |
| [CORE-112](core-library.md#core-112-httpclient-the-redirect-error-names-the-wrong-number-and-there-is-no-overall-time-limit) | `http::Client`: the redirect error names the wrong number, and there is no overall time limit | docs mismatch | S | ran | partly fixed |
| [CORE-113](core-library.md#core-113-a-request-with-a-malformed-chunk-size-is-dropped-without-a-400) | A request with a malformed chunk size is dropped without a 400 | bug | S | ran | fixed |
| [CORE-114](core-library.md#core-114-coreterm-coresignal-and-coreapp-have-no-tests-of-their-own) | `core/term`, `core/signal` and `core/app` have no tests of their own | test gap | S | read code only | fixed |
| [TOOL-005](toolchain.md#tool-005---lto-is-silently-dropped-with-cranelift---target-cpu-generic-cannot-override-a-profile-and-the-profile-keys-cpu-and-lto-are-undocumented) | `--lto` is silently dropped with Cranelift, `--target-cpu generic` cannot override a profile, and the profile keys `cpu` and `lto` are undocumented | bug | S | ran | fixed |
| [TOOL-006](toolchain.md#tool-006-manifest-and-dependency-errors-point-at-ebetoml11-cascade-and-ebe-tree-exits-0-after-printing-errors) | Manifest and dependency errors point at `ebe.toml:1:1`, cascade, and `ebe tree` exits 0 after printing errors | usability | M | ran | fixed |
| [TOOL-007](toolchain.md#tool-007-a-modified-git-dependency-checkout-is-used-silently-also-with---locked-although-ebelock-records-a-hash-of-its-files) | A modified git-dependency checkout is used silently, also with `--locked`, although `ebe.lock` records a hash of its files | bug | S | ran | fixed |
| [TOOL-008](toolchain.md#tool-008-every-feature-selection-including-an-invalid-one-leaves-its-own-daemon-running-for-15-minutes) | Every feature selection, including an invalid one, leaves its own daemon running for 15 minutes | performance | S | ran | fixed |
| [TOOL-009](toolchain.md#tool-009-ebe-fmt---stdin---check-ignores---check) | `ebe fmt --stdin --check` ignores `--check` | bug | S | ran | fixed |
| [TOOL-010](toolchain.md#tool-010-a-source-file-that-starts-with-a-utf-8-byte-order-mark-is-rejected-with-a-misleading-error) | A source file that starts with a UTF-8 byte order mark is rejected with a misleading error | usability | S | ran | fixed |
| [TOOL-011](toolchain.md#tool-011-coverage-counts-closing-braces-and-skips-some-code-lines) | Coverage counts closing braces and skips some code lines | bug | M | ran | fixed |
| [TOOL-012](toolchain.md#tool-012-ebe-doc-show-does-not-accept-the-projects-own-name-as-a-prefix-and-broken-link-warnings-do-not-say-where-the-link-is) | `ebe doc show` does not accept the project's own name as a prefix, and broken-link warnings do not say where the link is | usability | S | ran | partly fixed |
| [LSP-007](editor-support.md#lsp-007-bare-name-completion-is-one-unranked-list-dominated-by-compiler-intrinsics-imported-items-come-as-kind-module-without-detail) | Bare-name completion is one unranked list dominated by compiler intrinsics; imported items come as kind "module" without detail | usability | S | ran | fixed |
| [LSP-009](editor-support.md#lsp-009-call-hierarchy-leaves-out-calls-through-trait-objects-and-names-every-impl-method-packagemethod) | Call hierarchy leaves out calls through trait objects and names every impl method `package::method` | bug | S | ran | fixed |
| [LSP-010](editor-support.md#lsp-010-type-hierarchy-is-advertised-only-under-experimental-so-no-client-uses-it) | Type hierarchy is advertised only under `experimental`, so no client uses it | facade | S | ran | fixed |
| [LSP-011](editor-support.md#lsp-011-the-outline-lists-impl-methods-as-top-level-entries-without-their-type) | The outline lists impl methods as top-level entries without their type | usability | S | ran | fixed |
| [LSP-012](editor-support.md#lsp-012-hover-shows-struct-like-enum-variants-as-tuple-variants-and-a-self-parameter-as-mut-self) | Hover shows struct-like enum variants as tuple variants and a `self` parameter as `mut self` | bug | S | ran | fixed |
| [LSP-013](editor-support.md#lsp-013-references-bare-completion-and-workspace-symbols-slow-down-sharply-in-a-large-file) | References, bare completion and workspace symbols slow down sharply in a large file | performance | S | ran | fixed |
| [LSP-014](editor-support.md#lsp-014-code-lenses-carry-vs-code-only-commands-and-icon-syntax-to-every-client) | Code lenses carry VS Code-only commands and icon syntax to every client | usability | S | ran | fixed |
| [LSP-015](editor-support.md#lsp-015-docseditor-setupmd-leaves-out-shipped-features-and-one-limit) | `docs/editor-setup.md` leaves out shipped features and one limit | docs mismatch | S | read + ran | fixed |
| [LSP-016](editor-support.md#lsp-016-zed-structure-comes-from-the-rust-grammar-which-has-no-rules-for-ebe-only-syntax-outline-and-token-rules-have-gaps) | Zed: structure comes from the Rust grammar, which has no rules for Ebe-only syntax; outline and token rules have gaps | missing capability | S | read code only | partly fixed |
| [INSP-009](inspector.md#insp-009-mermaid-and-dot-call-diagrams-of-the-same-graph-have-different-edges-indirect-calls-are-in-neither) | Mermaid and DOT call diagrams of the same graph have different edges; indirect calls are in neither | bug | S | ran | fixed |
| [INSP-011](inspector.md#insp-011-no_package_cycles-can-only-fire-on-a-project-that-already-fails-to-compile) | `no_package_cycles` can only fire on a project that already fails to compile | facade | S | ran | fixed |
| [INSP-013](inspector.md#insp-013-inspect-diff-errors-are-raw-git-messages-including-for-the-default-base-on-a-one-commit-repository) | `inspect diff` errors are raw `git` messages, including for the default base on a one-commit repository | usability | S | ran | fixed |
| [INSP-014](inspector.md#insp-014-review-cluster-priority-and-the-hotspot-score-are-unexplained-weighted-sums) | Review-cluster priority and the hotspot score are unexplained weighted sums | facade | S | ran | fixed |
| [INSP-015](inspector.md#insp-015-the-cli-has-no-slice-subcommand-although-the-help-advertises-slices-global-flags-are-accepted-and-ignored) | The CLI has no slice subcommand although the help advertises slices; global flags are accepted and ignored | docs mismatch | S | ran | fixed |
| [INSP-017](inspector.md#insp-017-after---trace-limit-is-reached-the-program-does-not-run-at-full-speed) | After `--trace-limit` is reached the program does not run "at full speed" | docs mismatch | S | ran | fixed |
| [INSP-019](inspector.md#insp-019-writing-to-a-closed-pipe-ends-in-a-rust-panic) | Writing to a closed pipe ends in a Rust panic | bug | S | ran | fixed |
| [INSP-024](inspector.md#insp-024-trace-tables-show-mangled-symbol-names-an-inclusive-time-larger-than-the-recording-for-recursion-and-same-named-functions-without-their-type) | Trace tables show mangled symbol names, an inclusive time larger than the recording for recursion, and same-named functions without their type | usability | S | ran | fixed |
| [INSP-026](inspector.md#insp-026-the-architecture-tab-does-not-scale-past-a-few-packages-scroll-only-map-top-20-hotspots-that-rank-popular-helpers) | The Architecture tab does not scale past a few packages: scroll-only map, top-20 hotspots that rank popular helpers | usability | M | ran | partly fixed |
| [INSP-027](inspector.md#insp-027-call-explorer-details-disagree-with-each-other) | Call Explorer details disagree with each other | usability | S | ran | fixed |
| [VEND-001](vendor.md#vend-001-package-readmes-show-a-repository-relative-path-dependency-not--vendor--true-) | Package READMEs show a repository-relative `path` dependency, not `{ vendor = true }` | docs mismatch | S | ran | fixed |
| [VEND-002](vendor.md#vend-002-tls-netcode_box3d-and-netcode_iroh-have-no-readme) | `tls`, `netcode_box3d` and `netcode_iroh` have no README | docs mismatch | S | ran | fixed |
| [VEND-003](vendor.md#vend-003-the-sleds-example-of-netcode_box3d-ends-with-a-leak-report) | The `sleds` example of `netcode_box3d` ends with a leak report | bug | S | ran | fixed |
| [VEND-004](vendor.md#vend-004-several-shipped-packages-have-no-test-and-no-runnable-example-of-their-own) | Several shipped packages have no test and no runnable example of their own | test gap | M | ran | partly fixed |

## Feature table

Every feature of the inventory with its verdict. The area files hold the same rows with a one-line note each, and the assessments behind them.

### Language

| Feature | Verdict | Checked | Findings |
|---|---|---|---|
| Primitive types, integer/float literals, suffixes, bases | Solid | ran | [LANG-008](language.md#lang-008-a-float-literal-too-large-for-its-type-is-silently-infinity) |
| Char/string literals, escapes, `c"..."` | Solid | ran | none |
| `as` casts | Solid | ran | none |
| Numeric limit constants | Solid | ran | none |
| Integer overflow / division / shift semantics | Solid | ran | none |
| Float formatting (`{}`, `{:.N}`, `{:e}`) | Solid | ran | none |
| `let`, `mut`, mutability checking | Usable, with gaps | ran | [LANG-006](language.md#lang-006-gaps-in-mutability-and-duplicate-name-checks) |
| Type inference, `_` | Solid | ran | none |
| Blocks as expressions, `if`/`match` as values | Solid | ran | none |
| `while`, `while let`, `loop`, `for` over ranges/arrays/slices | Solid | ran | none |
| Labels, `break value`, `continue 'label` | Solid | ran | none |
| Scalar consts, const expressions | Solid | ran | none |
| Aggregate consts (struct/enum/tuple/array) | Usable, with gaps | ran | [LANG-002](language.md#lang-002-an-aggregate-constant-whose-array-type-uses-a-constant-length-is-rejected-with-a-wrong-message) |
| Consts in impls (`Self::NAME`) | Solid | ran | none |
| `static`, lazy init, cycle panic | Solid | ran | none |
| `#[thread_local]` | Solid | ran | none |
| `include_str` / `include_bytes` | Solid | ran | none |
| Type aliases (plain, generic) | Solid | ran | none |
| Arrays, `[T]` / `[mut T]`, range indexing, bounds checks | Solid | ran | none |
| `str` slicing | Solid | ran | none |
| Structs, unit structs, `..base` | Solid | ran | none |
| Tuple structs | (not a feature) | ran | [LANG-004](language.md#lang-004-one-unsupported-construct-produces-a-cascade-of-unrelated-syntax-errors-and-never-says-what-is-unsupported) |
| Enums, payloads, numbered variants, `from_number` | Solid | ran | none |
| Tuples (2 to 8) | Solid | ran | none |
| Patterns: literals, ranges, alternatives, struct/tuple/nested, guards | Usable, with gaps | ran | [LANG-004](language.md#lang-004-one-unsupported-construct-produces-a-cascade-of-unrelated-syntax-errors-and-never-says-what-is-unsupported), [LANG-007](language.md#lang-007-integer-range-patterns-that-cover-the-whole-type-are-reported-as-non-exhaustive) |
| Exhaustiveness checking | Usable, with gaps | ran | [LANG-007](language.md#lang-007-integer-range-patterns-that-cover-the-whole-type-are-reported-as-non-exhaustive) |
| `let ... else`, `if let`, `while let` | Solid | ran | none |
| Closures: capture by value, params, fields, `Vec`, returned, nested | Solid | ran | [LANG-009](language.md#lang-009-a-named-function-is-not-accepted-as-a-closure-inside-an-array-literal) |
| Fn items / variants as closures, fn pointers | Usable, with gaps | ran | [LANG-009](language.md#lang-009-a-named-function-is-not-accepted-as-a-closure-inside-an-array-literal) |
| Moves and the move checker | Broken | ran | [LANG-001](language.md#lang-001-the-move-checker-accepts-the-same-variable-moved-twice-in-one-statement-double-drop--double-free-in-safe-code) |
| `#[copy]`, derived `.clone()` | Solid | ran | none |
| Partial moves, destructuring | Solid | ran | none |
| References `&` / `&mut` (mutability only, by design) | Usable, with gaps | ran | [LANG-006](language.md#lang-006-gaps-in-mutability-and-duplicate-name-checks) |
| Raw pointers, `unchecked`, built-ins (`size_of`, `type_name`, `forget`, ...) | Solid | ran | none |
| `Drop`, drop order, drops on `return`/`?`/`break`/`continue` | Solid | ran | none |
| Temporaries rules | Solid | ran | none |
| `defer` | Solid | ran | none |
| Debug allocator (`EBE_ALLOC`) | Usable, with gaps | ran | [CORE-010](core-library.md#core-010-the-debug-allocator-misses-a-write-after-free-unless-32-mib-are-freed-afterwards) |
| Guard pages (`EBE_ALLOC=guard`) | Solid | ran | none |
| Leak reports (`EBE_LEAKS`) | Solid | ran | none |
| `Result` / `Option` / `?`, automatic error wrapping | Solid | ran | none |
| `main` return types | Solid | ran | none |
| Derived `==`, ordering, hashing | Usable, with gaps | ran | [LANG-011](language.md#lang-011--and--are-true-for-an-aggregate-compared-with-itself-when-it-holds-nan) |
| `{}` / `{:?}` and format specs | Solid | ran | none |
| `assert*`, `panic`, `unreachable`, `todo` | Solid | ran | none |
| `#[track_caller]`, `caller_location()` | Solid | ran | none |
| Panic messages and backtraces (`EBE_BACKTRACE`) | Usable, with gaps | ran | [LANG-003](language.md#lang-003-panic-backtraces-name-the-wrong-functions-on-the-llvm-back-end), [LANG-005](language.md#lang-005-a-stack-overflow-ends-a-development-build-with-a-bare-sigsegv-and-loses-the-output-printed-before-it) |
| `#[must_use]`, `#[deprecated]` | Solid | ran | none |
| `#[inline]`, `#[optimize]` | Unverified | ran (accepted, same results) | none |
| Warnings (unused variable/import, unneeded `mut`, unreachable) | Solid | ran | none |
| Diagnostics: messages and spans | Solid | ran | none |
| Diagnostics: parser recovery | Partial | ran | [LANG-004](language.md#lang-004-one-unsupported-construct-produces-a-cascade-of-unrelated-syntax-errors-and-never-says-what-is-unsupported) |
| `--format json` | Usable, with gaps | ran | none |
| Nesting limit (512) | Solid | ran | [LANG-004](language.md#lang-004-one-unsupported-construct-produces-a-cascade-of-unrelated-syntax-errors-and-never-says-what-is-unsupported) |
| Generic functions, structs, enums, impls; inference; monomorphisation | Usable, with gaps | ran | [LANG-101](language.md#lang-101-a-type-that-holds-itself-with-a-larger-type-argument-hangs-the-compiler-and-exhausts-memory), [LANG-102](language.md#lang-102-errors-found-at-instantiation-have-no-location-stop-at-the-first-one-and-ebe-check-does-not-find-them), [LANG-112](language.md#lang-112-a-type-parameter-fixed-only-by-i-iteratoritem--t-on-the-impl-is-not-inferred-and-the-error-blames-the-wrong-thing) |
| Turbofish | Usable, with gaps | ran | [LANG-103](language.md#lang-103-type-arguments-on-an-enum-variant-are-silently-ignored-somei645-is-an-optioni32) |
| Bounds, `where` clauses, definition-site checking | Solid | ran | none |
| Errors found at instantiation (`.clone()`, `type_info`, hashing, `dyn` compare in generic code) | Partial | ran | [LANG-102](language.md#lang-102-errors-found-at-instantiation-have-no-location-stop-at-the-first-one-and-ebe-check-does-not-find-them) |
| Inherent impls of generic types | Usable, with gaps | ran | [LANG-113](language.md#lang-113-an-inherent-impl-cannot-be-for-one-instantiation-impl-matrixf64-and-the-limits-list-does-not-say-so) |
| Traits: declaration, default bodies, supertraits, `Self`, static functions | Solid | ran | none |
| Trait type parameters and associated types | Usable, with gaps | ran | [LANG-110](language.md#lang-110-the-bound-solver-gives-up-after-32-nested-impls-and-reports-that-a-type-does-not-implement-a-trait-it-implements), [LANG-112](language.md#lang-112-a-type-parameter-fixed-only-by-i-iteratoritem--t-on-the-impl-is-not-inferred-and-the-error-blames-the-wrong-thing) |
| Impls for foreign/built-in types, coherence, overlap | Solid | ran | none |
| Method resolution (inherent vs trait, two traits, scope) | Solid | ran | none |
| `Trait::method` as a value | Broken | ran | [LANG-104](language.md#lang-104-a-trait-method-named-through-the-trait-shapesides-used-as-a-value-passes-the-checker-and-fails-the-build-without-a-location) |
| Trait objects (`&dyn`, `&mut dyn`, `Box<dyn>`, `Arc<dyn>`), object safety, vtables of generic impls | Usable, with gaps | ran | [LANG-105](language.md#lang-105-a-value-becomes-a-dyn-only-at-the-outermost-expression-not-inside-someok-arrays-tuples-or-an-ifmatch-that-is-a-functions-result) |
| `Box`, `Deref`/`DerefMut`, `?Sized` user pointers | Solid | ran | none |
| Operator traits (`Add`.., `Neg`, `Index`, `IndexMut`) on generic types | Solid | ran | none |
| Language traits (`Eq`, `Ord`, `Hash`, `Fmt`, `Clone`) and user overrides | Usable, with gaps | ran | [LANG-106](language.md#lang-106-an-impl-of-eqfmtclone-with-a-bound-is-accepted-the-bound-is-not-enforced-and-the-build-can-end-in-internal-error) |
| `Drop` with generics, closures, trait objects | Solid | ran | none |
| Iterators: `Iterator`, adapters, `for`, user iterators, `Box<dyn Iterator>` | Solid | ran | [LANG-110](language.md#lang-110-the-bound-solver-gives-up-after-32-nested-impls-and-reports-that-a-type-does-not-implement-a-trait-it-implements) |
| Closures in generic code (stored, returned, composed) | Solid | ran | none |
| Zero-sized types in collections | Solid | ran | none |
| Reflection: `#[reflect]`, `type_info`, attributes, generic types | Usable, with gaps | ran | [LANG-107](language.md#lang-107-reflection-stops-at-vecmapoption-box-cannot-be-described-and-set-deque-heap-are-described-as-their-private-fields), [LANG-102](language.md#lang-102-errors-found-at-instantiation-have-no-location-stop-at-the-first-one-and-ebe-check-does-not-find-them) |
| `core::reflect` values: read, edit, build | Usable, with gaps | ran | [LANG-114](language.md#lang-114-reflectmutset_f64-stores-inf-in-an-f32-for-a-number-that-does-not-fit-where-the-docs-say-such-numbers-are-refused) |
| `#[cfg]` on items, impl/trait items, fields, variants; `[features]`; `feature_defines` | Usable, with gaps | ran | [LANG-108](language.md#lang-108-cfg-works-on-fields-and-variants-but-not-on-the-match-arms-struct-literal-fields-or-statements-that-have-to-name-them) |
| `development_build()`, `debug_assertions()` | Solid | ran | none |
| `Send`/`Sync` checking, `send`/`sync` closures, statics, `#[thread_local]` | Solid | ran | none |
| Threads at run time (spawn, channels of `Box<dyn Job>`, `Arc<Mutex>`, pool, `par_map`) | Solid | ran | [LANG-115](language.md#lang-115-docs-and-code-disagree-in-two-small-places-floating-point-variadic-arguments-and-drop_it-in-the-channel-example) |
| FFI: `extern "C"`, scalars, small-integer extension, stack arguments | Solid (arm64 macOS) | ran | none |
| FFI: structs by value, callbacks, function pointers | Solid (arm64 macOS) | ran | none |
| FFI: variadics | Usable, with gaps | ran | [LANG-115](language.md#lang-115-docs-and-code-disagree-in-two-small-places-floating-point-variadic-arguments-and-drop_it-in-the-channel-example) |
| `#[export]`, `#[link_name]`, `c".."`, `[native]` sources | Usable, with gaps | ran | [LANG-111](language.md#lang-111-two-exports-of-one-name-end-in-an-internal-code-generation-error-and-a-dump-of-llvm-ir) |
| Qualified paths to `core` subpackages in signatures | Usable, with gaps | ran | [LANG-109](language.md#lang-109-coresyncarci32-is-a-type-inside-a-function-body-but-cannot-find-type-in-a-field-a-static-or-a-signature) |
| `async` / `await` | Facade (documented) | ran | none |

### Core library

| Feature | Verdict | Checked | Findings |
|---|---|---|---|
| `Vec<T>` and the `[T]` / `[mut T]` methods | Solid | ran | [CORE-014](core-library.md#core-014-sum-does-not-accept-the-items-of-iter-and-flatten-does-not-accept-vec-items) |
| `Map<K, V>`, `Set<T>` | Solid | ran | [CORE-007](core-library.md#core-007-box-sortedmap-and-sortedset-cannot-be-fields-of-a-reflect-type-set-deque-and-heap-serialize-as-their-private-fields-or-not-at-all) |
| `SortedMap`, `SortedSet` | Solid | ran | [CORE-007](core-library.md#core-007-box-sortedmap-and-sortedset-cannot-be-fields-of-a-reflect-type-set-deque-and-heap-serialize-as-their-private-fields-or-not-at-all) |
| `Deque<T>`, `Heap<T>`, `Reverse` | Solid | ran | [CORE-007](core-library.md#core-007-box-sortedmap-and-sortedset-cannot-be-fields-of-a-reflect-type-set-deque-and-heap-serialize-as-their-private-fields-or-not-at-all) |
| `Box`, `Cell`, `Option`, `Result`, `Ordering`, `core::swap/replace/min/max/clamp` | Solid | ran | [CORE-007](core-library.md#core-007-box-sortedmap-and-sortedset-cannot-be-fields-of-a-reflect-type-set-deque-and-heap-serialize-as-their-private-fields-or-not-at-all) |
| `Iterator` adapters, `Range`, `FromIterator`, `Default`/`One` | Usable, with gaps | ran | [CORE-014](core-library.md#core-014-sum-does-not-accept-the-items-of-iter-and-flatten-does-not-accept-vec-items), [CORE-009](core-library.md#core-009-default-on-a-field-whose-type-has-no-default-is-only-reported-when-a-document-omits-the-field) |
| `str` / `String` / `char` / `utf8` | Solid | ran | none |
| Integer parsing and methods (`int`, `parse`) | Solid | ran | [CORE-015](core-library.md#core-015-parse_float-accepts-c-only-notations-and-parse_uint-rejects-a-leading--that-parse_int-accepts) |
| Float printing and `parse_float` (`float`, `num`) | Solid | ran | [CORE-015](core-library.md#core-015-parse_float-accepts-c-only-notations-and-parse_uint-rejects-a-leading--that-parse_int-accepts) |
| Float `%` operator | Broken | ran, both back ends | [CORE-001](core-library.md#core-001-float--gives-wrong-results-for-large-quotients-and-infinite-divisors) |
| Float methods (`sqrt`, `sin`, `powf`, `rem_euclid`, casts) | Solid | ran, both back ends | none |
| `core::math` (free functions) | Usable, with gaps | ran | [CORE-016](core-library.md#core-016-small-inconsistencies-in-number-handling-across-modules-mathmin-and-nan-out-of-range-floats-in-csv-and-messagepack) |
| `fmt` (`{}` layout, padding, radix, `{:?}`) | Solid | ran | none |
| `hash`, `ops`, `traits`, `tuple`, `assert` | Solid | ran (through the rows above) | none |
| Debug allocator API (`mem*`: leak report, double free, overrun, `leak_checkpoint`) | Usable, with gaps | ran | [CORE-010](core-library.md#core-010-the-debug-allocator-misses-a-write-after-free-unless-32-mib-are-freed-afterwards) |
| `core::rand` (`Rng`) | Usable, with gaps | ran, both back ends | [CORE-012](core-library.md#core-012-rngrange_f64-and-range_f32-do-not-validate-their-bounds-and-can-return-a-value-outside-them) |
| `core::rand` (`ChaCha`) | Solid | ran | none |
| `core::digest` | Solid | ran | none |
| `core::encoding` | Solid | ran | none |
| `core::compress` (deflate/zlib/gzip, inflate, crc32, adler32) | Solid | ran | none |
| `core::zip` | Solid | ran | none |
| `core::glob` | Usable, with gaps | ran | [CORE-004](core-library.md#core-004-globpatternmatches-takes-exponential-time-in-the-number-of-), [CORE-005](core-library.md#core-005-globpatternnew-crashes-with-a-stack-overflow-on-deeply-nested-braces) |
| `core::path` | Solid | ran | none |
| `core::url` | Solid | ran | none |
| `core::reflect` | Usable, with gaps | ran | [CORE-007](core-library.md#core-007-box-sortedmap-and-sortedset-cannot-be-fields-of-a-reflect-type-set-deque-and-heap-serialize-as-their-private-fields-or-not-at-all) |
| `core::json` reading | Solid | ran | [CORE-018](core-library.md#core-018-jsonread_into-leaves-the-target-half-updated-when-the-text-is-malformed) |
| `core::json` writing | Usable, with gaps | ran | [CORE-006](core-library.md#core-006-corejson-has-no-pretty-printer-no-untyped-value-and-no-line-numbers-in-errors), [CORE-008](core-library.md#core-008-json-writes-an-f32-with-the-digits-of-the-f64-it-widens-to) |
| `core::json` without a type | Partial | ran | [CORE-006](core-library.md#core-006-corejson-has-no-pretty-printer-no-untyped-value-and-no-line-numbers-in-errors) |
| `core::json` error reporting | Usable, with gaps | ran | [CORE-006](core-library.md#core-006-corejson-has-no-pretty-printer-no-untyped-value-and-no-line-numbers-in-errors) |
| `core::ron` | Solid | ran | [CORE-009](core-library.md#core-009-default-on-a-field-whose-type-has-no-default-is-only-reported-when-a-document-omits-the-field) |
| `core::toml` parser and `Table`/`Value` | Solid | ran | none |
| `core::toml` typed reading/writing and attributes | Usable, with gaps | ran | [CORE-017](core-library.md#core-017-typed-toml-errors-have-no-line-or-column) |
| `core::csv` reader | Usable, with gaps | ran | [CORE-002](core-library.md#core-002-csv-reader-treats-a-quote-inside-an-unquoted-field-as-the-start-of-a-quoted-part-and-merges-rows) |
| `core::csv` writer | Solid | ran | none |
| `core::msgpack` | Solid | ran | [CORE-013](core-library.md#core-013-the-messagepack-example-in-reflectionmd-states-the-wrong-size), [CORE-016](core-library.md#core-016-small-inconsistencies-in-number-handling-across-modules-mathmin-and-nan-out-of-range-floats-in-csv-and-messagepack) |
| `core::simd` | Solid | ran, both back ends | none |
| `core::math3d` | Solid | ran, both back ends | none |
| `core::time` formatting and parsing (`Date`, `DateTime`, `Duration`) | Usable, with gaps | ran | [CORE-011](core-library.md#core-011-datetimeformat-prints-unsupported-strftime-codes-literally), [CORE-019](core-library.md#core-019-duration-saturates-at-about-584-years-and-datefrom_days-prints-nonsense-years-for-large-inputs) |
| `core::testing` | Usable, with gaps | ran | [CORE-003](core-library.md#core-003-testskip-after-a-recorded-failure-reports-the-test-as-skipped-and-the-run-as-passed) |
| Docs: `docs/language/core-library.md` (rows of this area), `docs/language/reflection.md` | Solid | ran | [CORE-013](core-library.md#core-013-the-messagepack-example-in-reflectionmd-states-the-wrong-size), [CORE-008](core-library.md#core-008-json-writes-an-f32-with-the-digits-of-the-f64-it-widens-to) |
| Tests of these modules (`core/**/*_test.ebe`) | Usable, with gaps | read code only | [CORE-001](core-library.md#core-001-float--gives-wrong-results-for-large-quotients-and-infinite-divisors), [CORE-002](core-library.md#core-002-csv-reader-treats-a-quote-inside-an-unquoted-field-as-the-start-of-a-quoted-part-and-merges-rows), [CORE-003](core-library.md#core-003-testskip-after-a-recorded-failure-reports-the-test-as-skipped-and-the-run-as-passed) |
| `io`: `Read`/`Write`/`BufRead`/`Seek`, `BufReader`, `BufWriter`, `Cursor`, `copy` | Solid | ran | none |
| `io::Error` / `ErrorKind` | Usable, with gaps | ran | [CORE-109](core-library.md#core-109-ioerror-prints-failed-error-n-for-every-system-code-without-an-errorkind) |
| `io::stdin` / `read_line` | Solid | ran | none |
| stdout buffering (`print`, `println`, `io::stdout`) | Usable, with gaps | ran | [CORE-107](core-library.md#core-107-threads-that-print-while-standard-output-is-blocked-spin-at-full-cpu), [CORE-108](core-library.md#core-108-printprintln-drop-write-errors-a-program-whose-output-cannot-be-written-exits-0) |
| `io::Poller` / `Waker` (kqueue) | Solid | ran | none |
| `fs`: whole-file functions, `File`, `OpenOptions`, seek, `set_len`, locks | Solid | ran | none |
| `fs::copy` | Usable, with gaps | ran | [CORE-103](core-library.md#core-103-fscopy-of-a-file-onto-itself-or-onto-its-hard-link-empties-the-file-and-reports-success) |
| `fs::write_atomic` | Usable, with gaps | ran | [CORE-104](core-library.md#core-104-fswrite_atomic-replaces-the-targets-permissions-with-0600-and-turns-a-symlink-into-a-regular-file) |
| `fs` metadata, permissions, symlinks, `canonicalize` | Solid | ran | none |
| `fs` directories: `read_dir`, `list_dir`, `walk`, `create_dir_all`, `remove_dir_all` | Solid | ran | none |
| `fs::TempDir` / `TempFile` | Solid | ran | none |
| Non-UTF-8 file names | Unverified | read code only | none |
| `path` as used with `fs` (`AsPath`) | Solid | ran | none |
| `process::Command`, `Child`, `ExitStatus`, `Output` | Solid | ran | none |
| `process::Pipeline`, `pipe()` | Solid | ran | none |
| `process::exit`, `ExitCode` | Solid | ran | none |
| `env` (variables, dirs, `ProjectDirs`, `locale`, `hostname`, ...) | Solid | ran | none |
| `os` (`Fd`, errno constants, `usage`, `machine`) | Solid | ran | none |
| `cli` derive (`#[reflect]` struct) and builder | Usable, with gaps | ran | [CORE-106](core-library.md#core-106-cli-a-command-with-a-required-positional-can-never-reach-its-subcommands-the-documentations-builder-example) |
| `term`: terminal tests, size, colours, `wrap`/`display_width` | Solid | ran | [CORE-114](core-library.md#core-114-coreterm-coresignal-and-coreapp-have-no-tests-of-their-own) |
| `term::RawMode`, `Keys` | Usable, with gaps | ran | [CORE-105](core-library.md#core-105-a-panic-or-processexit-while-rawmode-is-alive-leaves-the-users-terminal-in-raw-mode) |
| `term::Pty` | Solid | ran | none |
| `signal`: `Signals`, `on_interrupt`, `ignore`, `raise` | Solid | ran | [CORE-114](core-library.md#core-114-coreterm-coresignal-and-coreapp-have-no-tests-of-their-own) |
| `shell`: `split`, `quote`, `join` | Solid | ran | none |
| `time`: `Instant`, `SystemTime`, `sleep` | Solid | ran | none |
| `time::Duration` | Usable, with gaps | ran | [CORE-110](core-library.md#core-110-durationfrom_secs-from_millis-from_micros-and-times-wrap-around-silently) |
| `time`: `DateTime`, `Date` | Solid | ran | none |
| `thread`: `spawn`, `spawn_with`, `JoinHandle`, `Builder` | Solid | ran | none |
| `thread::Pool`, `par_map`, `par_for_each`, `par_chunks_mut` | Solid | ran | none |
| `sync::Mutex`, `RwLock`, `Condvar`, `Once` | Solid | ran | none |
| `sync::Arc` | Usable, with gaps | ran | none |
| `sync::Atomic` | Solid | ran | none |
| `sync::channel`, `bounded`, rendezvous | Solid | ran | none |
| `net`: `TcpListener`, `TcpStream` | Solid | ran | none |
| `net::UdpSocket` | Solid | ran | none |
| `net`: `UnixListener`, `UnixStream` | Solid | ran | none |
| `net::resolve`, addresses | Solid | ran | none |
| `net::interfaces` | Unverified | read code only | none |
| `http` parser (`parse_request_head`, framing, `BodyReader`, limits) | Solid | ran | [CORE-113](core-library.md#core-113-a-request-with-a-malformed-chunk-size-is-dropped-without-a-400) |
| `http::Server`, `serve_connection` | Partial | ran | [CORE-101](core-library.md#core-101-httpserver-stops-answering-while-idle-connections-occupy-its-threads-and-a-slow-request-is-never-cut-off), [CORE-102](core-library.md#core-102-http-header-values-with-line-breaks-are-written-as-they-are-response-splitting-in-the-server-header-injection-in-the-client), [CORE-111](core-library.md#core-111-httpserver-and-wswebsocket-lack-what-a-long-lived-service-needs-streaming-responses-shutdown-upgrade-and-sending-while-receiving) |
| `http::Client`, `http::get`, `Streaming` | Usable, with gaps | ran | [CORE-102](core-library.md#core-102-http-header-values-with-line-breaks-are-written-as-they-are-response-splitting-in-the-server-header-injection-in-the-client), [CORE-112](core-library.md#core-112-httpclient-the-redirect-error-names-the-wrong-number-and-there-is-no-overall-time-limit) |
| `http::ws` (WebSocket client and server) | Usable, with gaps | ran | [CORE-111](core-library.md#core-111-httpserver-and-wswebsocket-lack-what-a-long-lived-service-needs-streaming-responses-shutdown-upgrade-and-sending-while-receiving) |
| HTTPS through `vendor/tls` (`{ vendor = true }`) | Usable, with gaps | ran | none |
| `dylib::Library` | Solid | ran | none |
| `hot`: `keep`/`restore`/`poll` | Solid | ran | none |
| `app` (`name`, `id`, `version`, `project_dirs`, `resource_dir`) | Solid | ran | [CORE-114](core-library.md#core-114-coreterm-coresignal-and-coreapp-have-no-tests-of-their-own) |
| `trace.ebe`, `trace_structure.ebe`, `coverage.ebe` public API | Unverified | read code only | none |
| `rt.ebe` (entry, panic, `set_panic_hook`, stdout buffer) | Usable, with gaps | ran | [CORE-107](core-library.md#core-107-threads-that-print-while-standard-output-is-blocked-spin-at-full-cpu), [CORE-108](core-library.md#core-108-printprintln-drop-write-errors-a-program-whose-output-cannot-be-written-exits-0) |
| Linux and Windows variants of all of the above | Unverified | read code only | none |

### Compiler and CLI

| Feature | Verdict | Checked | Findings |
|---|---|---|---|
| `ebe new` / `ebe init` (`--lib`, `--template`, `--template-path`, `--template-git` with `--branch/--tag/--rev/--dir`, `--name`) | Solid | ran | none |
| `ebe add` (path, git `--tag/--branch/--rev/--dir`, `--vendor`, `--name`) | Usable, with gaps | ran | [TOOL-007](toolchain.md#tool-007-a-modified-git-dependency-checkout-is-used-silently-also-with---locked-although-ebelock-records-a-hash-of-its-files) |
| `ebe update`, `ebe fetch`, `ebe.lock`, `--offline`, `--locked` | Usable, with gaps | ran | [TOOL-007](toolchain.md#tool-007-a-modified-git-dependency-checkout-is-used-silently-also-with---locked-although-ebelock-records-a-hash-of-its-files) |
| `ebe tree` | Usable, with gaps | ran | [TOOL-006](toolchain.md#tool-006-manifest-and-dependency-errors-point-at-ebetoml11-cascade-and-ebe-tree-exits-0-after-printing-errors) |
| Path dependencies (non-transitive, cycles, diamond, missing path, duplicate names) | Usable, with gaps | ran | [TOOL-001](toolchain.md#tool-001-retargeting-a-symlinked-path-dependency-leaves-a-stale-program-until-ebetoml-changes-or-ebe-clean), [TOOL-006](toolchain.md#tool-006-manifest-and-dependency-errors-point-at-ebetoml11-cascade-and-ebe-tree-exits-0-after-printing-errors) |
| `{ vendor = true }` resolution, `EBE_VENDOR` | Solid | ran | none |
| `[features]`, `--features`, `--no-default-features`, `#[cfg(feature)]` | Solid | ran | [TOOL-008](toolchain.md#tool-008-every-feature-selection-including-an-invalid-one-leaves-its-own-daemon-running-for-15-minutes) |
| `[bin]`, `--bin` | Solid | ran | none |
| Examples: `--example`, `--examples`, `// Output:` checked by `ebe test` | Solid | ran | none |
| `[profile.*]`: `opt`, `debug_assertions`, `bounds_checks`, `inherits`, `package.*`; `--release`, `--profile` | Usable, with gaps | ran | [TOOL-005](toolchain.md#tool-005---lto-is-silently-dropped-with-cranelift---target-cpu-generic-cannot-override-a-profile-and-the-profile-keys-cpu-and-lto-are-undocumented) |
| `--backend llvm`, `--lto`, `--target-cpu` | Usable, with gaps | ran | [TOOL-005](toolchain.md#tool-005---lto-is-silently-dropped-with-cranelift---target-cpu-generic-cannot-override-a-profile-and-the-profile-keys-cpu-and-lto-are-undocumented) |
| `--timings`, `EBE_TIMING_DETAILS=1` | Solid | ran | none |
| `--format json` (`check`, `build`, `test`, `doctor`) | Solid | ran | none |
| `[metadata]` and `ebe bundle` (macOS) | Solid | ran | none |
| `[native]` C sources, headers, defines, new `[native.source_cflags]` | Solid | ran | none |
| `[lib] kind = "dynamic"`, `[dev-dependencies]` | Solid | ran | none |
| Incremental builds: daemon + redb stage cache | Usable, with gaps | ran | [TOOL-001](toolchain.md#tool-001-retargeting-a-symlinked-path-dependency-leaves-a-stale-program-until-ebetoml-changes-or-ebe-clean) |
| Robustness: concurrent builds, edit during build, `kill -9` mid-build, corrupted `.ebe/` | Solid | ran | none |
| Machine-wide cache, `ebe cache stats|dir|clean|trim`, `EBE_CACHE_SIZE`, `EBE_SHARED_CACHE=0` | Usable, with gaps | ran | [TOOL-002](toolchain.md#tool-002-the-core-library-extracted-into-the-machine-wide-cache-is-never-verified-an-edit-there-changes-every-project-and-ebe-clean--ebe-cache-clean-do-not-undo-it) |
| Daemon lifecycle: `daemon start|stop|status`, idle exit, stale socket | Solid | ran | [TOOL-008](toolchain.md#tool-008-every-feature-selection-including-an-invalid-one-leaves-its-own-daemon-running-for-15-minutes) |
| Daemon/client protocol | Solid | ran (fuzzed lightly), read code | none |
| `ebe clean` | Solid | ran | none |
| `ebe test`: filters, `--exact`, `--skip`, subtests, `--show-output`, `panics=`, `ignore`, leaks, `golden`/`--update`, `--timeout`, `-j`, `--list`, `--no-run`, exit codes, signals | Solid | ran | none |
| `ebe test --coverage` (lcov) | Usable, with gaps | ran | [TOOL-011](toolchain.md#tool-011-coverage-counts-closing-braces-and-skips-some-code-lines) |
| Doc-comment examples as tests (`--doc`, `// =>`, `// Output:`, `should_panic`, `no_run`, `ignore`) | Solid | ran | none |
| `ebe test --core` | Solid | ran | none |
| `ebe fmt` (`--check`, `--stdin`, `-`, paths) | Usable, with gaps | ran | [TOOL-003](toolchain.md#tool-003-ebe-fmt-is-not-idempotent-on-nested-one-line-blocks-ebe-fmt---check-fails-right-after-ebe-fmt), [TOOL-009](toolchain.md#tool-009-ebe-fmt---stdin---check-ignores---check) |
| `ebe doc` HTML, search index, `--deps`, `--core`, `--format json|markdown`, `--out`, `--deny-warnings` | Solid | ran | [TOOL-012](toolchain.md#tool-012-ebe-doc-show-does-not-accept-the-projects-own-name-as-a-prefix-and-broken-link-warnings-do-not-say-where-the-link-is) |
| `ebe doc show` | Usable, with gaps | ran | [TOOL-012](toolchain.md#tool-012-ebe-doc-show-does-not-accept-the-projects-own-name-as-a-prefix-and-broken-link-warnings-do-not-say-where-the-link-is) |
| `ebe doc --serve` | Solid | ran | none |
| `ebe watch` (restart, `core::hot::keep`) | Solid | ran | none |
| `ebe watch --hot` | Solid | ran | none |
| `ebe doctor` | Solid | ran | none |
| `ebe completions` | Solid | ran | none |
| Debug information (lldb), both back ends | Usable, with gaps | ran | none |
| Error experience: missing/broken `ebe.toml`, unknown flags, non-UTF-8, empty file, 100k-line file, deep nesting | Usable, with gaps | ran | [TOOL-004](toolchain.md#tool-004-unknown-sections-and-unknown-package-keys-in-ebetoml-are-silently-ignored), [TOOL-006](toolchain.md#tool-006-manifest-and-dependency-errors-point-at-ebetoml11-cascade-and-ebe-tree-exits-0-after-printing-errors), [TOOL-010](toolchain.md#tool-010-a-source-file-that-starts-with-a-utf-8-byte-order-mark-is-rejected-with-a-misleading-error) |
| Compile speed and `docs/benchmarks.md` | Usable, with gaps | ran (order of magnitude) | none |
| `--target wasm32-emscripten` | Usable, with gaps | ran (hello only) | none |
| `--target ios`, `ios-sim`, `android`, `--device`, `--export-project` | Unverified | not run | none |
| Linux and Windows behaviour of everything above | Unverified | not run | none |
| `crates/xtask`, `packaging/install.sh`, `install.ps1`, `docs/distribution.md` | Unverified | read code only | none |
| `[native.cargo]` (Rust libraries), `pkg-config` libraries | Unverified | not run | none |

### Editor support

| Feature | Verdict | Checked | Findings |
|---|---|---|---|
| Server lifecycle: initialize, shutdown/exit, position encoding (UTF-16, UTF-8 negotiated) | Solid | ran | none |
| Start-up outside a project or with an invalid `ebe.toml` | Usable, with gaps | ran | [LSP-008](editor-support.md#lsp-008-ebe-lsp-exits-before-the-handshake-when-ebetoml-is-invalid-or-missing) |
| Text sync (didOpen/didChange full/didSave/didClose), unsaved buffers | Solid | ran | none |
| Diagnostics (publishDiagnostics) | Solid | ran | none |
| Hover | Usable, with gaps | ran | [LSP-012](editor-support.md#lsp-012-hover-shows-struct-like-enum-variants-as-tuple-variants-and-a-self-parameter-as-mut-self) |
| Go to definition | Solid | ran | [LSP-003](editor-support.md#lsp-003-go-to-definition-into-core-opens-writable-files-of-the-shared-compiler-cache-a-saved-edit-there-breaks-every-project-and-is-never-detected) |
| Go to type definition | Solid | ran | none |
| Go to implementation | Solid | ran | none |
| Go to declaration | Not offered | ran | none |
| Completion after `.` | Partial | ran | [LSP-002](editor-support.md#lsp-002-completion-after--offers-no-members-for-boxt-boxdyn-trait-dyn-trait-and-bounded-type-parameters) |
| Completion after `::` | Usable, with gaps | ran | [LSP-006](editor-support.md#lsp-006-completion-ignores-the-syntactic-context-no-fields-in-struct-literals-and-patterns-no-packages-in-use-paths-full-list-inside-strings-and-comments) |
| Completion of bare names, `use`, struct literals, patterns | Partial | ran | [LSP-006](editor-support.md#lsp-006-completion-ignores-the-syntactic-context-no-fields-in-struct-literals-and-patterns-no-packages-in-use-paths-full-list-inside-strings-and-comments), [LSP-007](editor-support.md#lsp-007-bare-name-completion-is-one-unranked-list-dominated-by-compiler-intrinsics-imported-items-come-as-kind-module-without-detail) |
| Completion auto-import | Usable, with gaps | ran | none |
| Completion resolve, snippets, documentation | Not offered | ran | [LSP-007](editor-support.md#lsp-007-bare-name-completion-is-one-unranked-list-dominated-by-compiler-intrinsics-imported-items-come-as-kind-module-without-detail) |
| Signature help | Solid | ran | none |
| Find references | Usable, with gaps | ran | [LSP-004](editor-support.md#lsp-004-references-of-a-trait-method-and-of-its-impls-are-two-disjoint-sets), [LSP-013](editor-support.md#lsp-013-references-bare-completion-and-workspace-symbols-slow-down-sharply-in-a-large-file) |
| Document highlight | Solid | ran | none |
| Rename + prepareRename | Usable, with gaps | ran | [LSP-005](editor-support.md#lsp-005-a-trait-method-that-has-impls-cannot-be-renamed-and-the-refusal-does-not-say-why) |
| Document symbols | Usable, with gaps | ran | [LSP-011](editor-support.md#lsp-011-the-outline-lists-impl-methods-as-top-level-entries-without-their-type) |
| Workspace symbols | Usable, with gaps | ran | [LSP-011](editor-support.md#lsp-011-the-outline-lists-impl-methods-as-top-level-entries-without-their-type), [LSP-013](editor-support.md#lsp-013-references-bare-completion-and-workspace-symbols-slow-down-sharply-in-a-large-file) |
| Semantic tokens (full) | Solid | ran | none |
| Formatting | Solid | ran | none |
| Range formatting | Not offered | ran | none |
| Code actions: quick fixes | Usable, with gaps | ran | none |
| Code action: organize imports | Usable, with gaps | ran | none |
| `workspace/executeCommand` `ebe.fetch` | Unverified | read code only | [LSP-001](editor-support.md#lsp-001-vs-code-the-language-server-of-a-second-project-fails-to-start-because-every-server-registers-the-command-ebefetch) |
| Inlay hints | Solid | ran | none |
| Code lens (tests, doc tests, examples) | Usable, with gaps | ran | [LSP-014](editor-support.md#lsp-014-code-lenses-carry-vs-code-only-commands-and-icon-syntax-to-every-client) |
| Folding ranges, selection ranges | Solid | ran | none |
| Call hierarchy | Usable, with gaps | ran | [LSP-009](editor-support.md#lsp-009-call-hierarchy-leaves-out-calls-through-trait-objects-and-names-every-impl-method-packagemethod) |
| Type hierarchy | Facade | ran | [LSP-010](editor-support.md#lsp-010-type-hierarchy-is-advertised-only-under-experimental-so-no-client-uses-it) |
| Custom request `ebe/slice` | Unverified | ran (smoke only) | none |
| Watching the disk (edits by other tools, new/deleted files) | Solid | ran | none |
| Shared daemon: concurrent `ebe build`, `daemon stop` under a live session | Solid | ran | none |
| Robustness: bursts, out-of-range positions, non-ASCII, CRLF, 22k-line file | Solid | ran | [LSP-013](editor-support.md#lsp-013-references-bare-completion-and-workspace-symbols-slow-down-sharply-in-a-large-file) |
| `ebe lsp current` / `select`, follow and pin modes | Solid | ran | none |
| VS Code extension: manifest, commands, tasks, problem matcher, settings | Usable, with gaps | read code only (unit tests and `tsc --noEmit` ran) | [LSP-001](editor-support.md#lsp-001-vs-code-the-language-server-of-a-second-project-fails-to-start-because-every-server-registers-the-command-ebefetch), [LSP-015](editor-support.md#lsp-015-docseditor-setupmd-leaves-out-shipped-features-and-one-limit) |
| VS Code TextMate grammar | Solid | ran (tokenised with the extension's own `vscode-textmate`) | none |
| VS Code test lens / CodeLLDB debug | Unverified | read code only | none |
| Zed extension (server launch, settings pin) | Unverified | read code only | [LSP-016](editor-support.md#lsp-016-zed-structure-comes-from-the-rust-grammar-which-has-no-rules-for-ebe-only-syntax-outline-and-token-rules-have-gaps) |
| Zed tree-sitter queries on Ebe-only syntax | Unverified | read code only | [LSP-016](editor-support.md#lsp-016-zed-structure-comes-from-the-rust-grammar-which-has-no-rules-for-ebe-only-syntax-outline-and-token-rules-have-gaps) |
| `docs/editor-setup.md` and README "Editor support" | Usable, with gaps | read + ran | [LSP-015](editor-support.md#lsp-015-docseditor-setupmd-leaves-out-shipped-features-and-one-limit) |

### Inspector

| Feature | Verdict | Checked | Findings |
|---|---|---|---|
| Graph model: direct calls between named functions | Solid | ran | none |
| Graph model: calls in closures (passed, stored, returned, `thread::spawn`) | Solid | ran | none |
| Graph model: trait static dispatch and `dyn` calls | Broken | ran | [INSP-002](inspector.md#insp-002-calls-through-traits-and-dyn-never-reach-an-impl-and-callerspathblast-radius-answer-as-if-the-graph-were-complete) |
| Graph model: implicit calls (`Drop`, static initializers) and function-pointer use | Partial | ran | [INSP-003](inspector.md#insp-003-implicit-and-by-reference-uses-produce-no-edge-drop-static-initializers-functions-passed-as-pointers) |
| Graph model: operator overloads, `for` over a user iterator, `defer`, recursion, generics, methods of other packages, calls into `core` | Usable, with gaps | ran | [INSP-001](inspector.md#insp-001-trait-impl-methods-get-ids-pkgnamen-the-diff-then-reports-untouched-methods-as-added-and-new-ones-as-modified) |
| Symbol ids and name resolution | Broken | ran | [INSP-001](inspector.md#insp-001-trait-impl-methods-get-ids-pkgnamen-the-diff-then-reports-untouched-methods-as-added-and-new-ones-as-modified), [INSP-012](inspector.md#insp-012-a-name-shared-by-two-symbols-with-the-same-qualified-name-resolves-silently-to-the-first-type-names-are-accepted-as-functions) |
| Behaviour on a project that does not compile | Partial | ran | [INSP-005](inspector.md#insp-005-on-a-project-with-a-compile-error-queries-answer-from-a-partial-graph-with-exit-0-and-no-warning) |
| `inspect graph --format json` | Usable, with gaps | ran | [INSP-002](inspector.md#insp-002-calls-through-traits-and-dyn-never-reach-an-impl-and-callerspathblast-radius-answer-as-if-the-graph-were-complete), [INSP-015](inspector.md#insp-015-the-cli-has-no-slice-subcommand-although-the-help-advertises-slices-global-flags-are-accepted-and-ignored) |
| `inspect graph --format mermaid` (packages / calls / types) | Usable, with gaps | ran | [INSP-009](inspector.md#insp-009-mermaid-and-dot-call-diagrams-of-the-same-graph-have-different-edges-indirect-calls-are-in-neither) |
| `inspect graph --format dot` (packages / calls / types) | Usable, with gaps | ran (not rendered: no graphviz installed) | [INSP-009](inspector.md#insp-009-mermaid-and-dot-call-diagrams-of-the-same-graph-have-different-edges-indirect-calls-are-in-neither) |
| `inspect graph --format scip` | Facade | ran | [INSP-010](inspector.md#insp-010---format-scip-writes-json-that-no-scip-consumer-can-read) |
| `--scope project\|deps\|all` | Usable, with gaps | ran | [INSP-015](inspector.md#insp-015-the-cli-has-no-slice-subcommand-although-the-help-advertises-slices-global-flags-are-accepted-and-ignored) |
| `inspect callers` / `callees` (text, JSON, `--depth`) | Usable, with gaps | ran | [INSP-002](inspector.md#insp-002-calls-through-traits-and-dyn-never-reach-an-impl-and-callerspathblast-radius-answer-as-if-the-graph-were-complete), [INSP-003](inspector.md#insp-003-implicit-and-by-reference-uses-produce-no-edge-drop-static-initializers-functions-passed-as-pointers), [INSP-005](inspector.md#insp-005-on-a-project-with-a-compile-error-queries-answer-from-a-partial-graph-with-exit-0-and-no-warning), [INSP-012](inspector.md#insp-012-a-name-shared-by-two-symbols-with-the-same-qualified-name-resolves-silently-to-the-first-type-names-are-accepted-as-functions) |
| `inspect path` | Usable, with gaps | ran | [INSP-002](inspector.md#insp-002-calls-through-traits-and-dyn-never-reach-an-impl-and-callerspathblast-radius-answer-as-if-the-graph-were-complete) |
| `inspect hotspots` | Partial | ran | [INSP-004](inspector.md#insp-004-cyclomatic-complexity-drops-by-one-for-every-early-return-and-every-), [INSP-008](inspector.md#insp-008-hotspots-never-returns-more-than-50-entries-and-does-not-say-so) |
| `inspect check`: `max_function_complexity` | Partial | ran | [INSP-004](inspector.md#insp-004-cyclomatic-complexity-drops-by-one-for-every-early-return-and-every-) |
| `inspect check`: `[[inspect.rules.deny]]` | Usable, with gaps | ran | [INSP-007](inspector.md#insp-007-a-deny-rule-that-names-root-or-any-package-that-does-not-exist-passes-silently) |
| `inspect check`: `no_package_cycles` | Facade | ran | [INSP-011](inspector.md#insp-011-no_package_cycles-can-only-fire-on-a-project-that-already-fails-to-compile) |
| `inspect check`: config validation, exit codes, JSON | Solid | ran | none |
| `inspect diff` (pretty / markdown / JSON) | Partial | ran | [INSP-001](inspector.md#insp-001-trait-impl-methods-get-ids-pkgnamen-the-diff-then-reports-untouched-methods-as-added-and-new-ones-as-modified), [INSP-002](inspector.md#insp-002-calls-through-traits-and-dyn-never-reach-an-impl-and-callerspathblast-radius-answer-as-if-the-graph-were-complete), [INSP-006](inspector.md#insp-006-a-function-moved-to-another-file-of-its-package-is-reported-as-a-behavior-change-and-so-are-its-unchanged-callers), [INSP-020](inspector.md#insp-020-inspect-diff-reports-untouched-functions-as-behavior_changed-when-lines-above-them-move) |
| `inspect diff`: blast radius | Partial | ran | [INSP-002](inspector.md#insp-002-calls-through-traits-and-dyn-never-reach-an-impl-and-callerspathblast-radius-answer-as-if-the-graph-were-complete), [INSP-003](inspector.md#insp-003-implicit-and-by-reference-uses-produce-no-edge-drop-static-initializers-functions-passed-as-pointers) |
| `inspect diff`: review clusters | Usable, with gaps | ran | [INSP-014](inspector.md#insp-014-review-cluster-priority-and-the-hotspot-score-are-unexplained-weighted-sums) |
| `inspect diff`: refs, dirty tree, non-git | Usable, with gaps | ran | [INSP-013](inspector.md#insp-013-inspect-diff-errors-are-raw-git-messages-including-for-the-default-base-on-a-one-commit-repository) |
| `inspect flow` (pretty / mermaid / JSON) | Usable, with gaps | ran | [INSP-015](inspector.md#insp-015-the-cli-has-no-slice-subcommand-although-the-help-advertises-slices-global-flags-are-accepted-and-ignored) |
| Dataflow slice (MCP `inspect_slice`, HTTP `/api/slice`) | Solid | ran | [INSP-015](inspector.md#insp-015-the-cli-has-no-slice-subcommand-although-the-help-advertises-slices-global-flags-are-accepted-and-ignored) |
| `inspect errors` (pretty / mermaid / JSON) | Usable, with gaps | ran | [INSP-016](inspector.md#insp-016-inspect-errors-lists-every--as-a-construction-site-and-miscounts-fallible-functions) |
| Trace recording (`--trace`, limit, paused, exclude hint, panic) | Solid | ran | [INSP-017](inspector.md#insp-017-after---trace-limit-is-reached-the-program-does-not-run-at-full-speed) |
| `.ebetrace` format vs `docs/trace-format.md` | Solid | ran | none |
| `inspect trace` summary (pretty / JSON) | Solid | ran | none |
| `inspect trace --format perfetto` / `chrome-json` | Solid | ran (structure parsed; not opened in ui.perfetto.dev) | none |
| Frames and regions (`trace_frame`, `trace_region`) | Solid | ran | none |
| Coverage ingestion (`--coverage lcov.info`) | Solid | ran | none |
| Coverage ingestion (`--coverage .ebe/coverage/counted`) | Unverified | read code only | none |
| HTTP API: `/api/meta`, `/revision`, `/graph`, `/flow`, `/calls`, `/slice`, `/errors`, `/diff`, `/source`, `/coverage` | Solid | ran | [INSP-002](inspector.md#insp-002-calls-through-traits-and-dyn-never-reach-an-impl-and-callerspathblast-radius-answer-as-if-the-graph-were-complete), [INSP-005](inspector.md#insp-005-on-a-project-with-a-compile-error-queries-answer-from-a-partial-graph-with-exit-0-and-no-warning) |
| HTTP API: `/api/trace*`, `/api/traces`, `POST /api/trace/load` (new on main) | Solid | ran | none |
| HTTP server security (bind address, file serving) | Solid | ran | none |
| `inspect mcp`: protocol | Usable, with gaps | ran | [INSP-018](inspector.md#insp-018-mcp-results-have-no-size-bound-malformed-input-gets-no-reply-and-tool-descriptions-hide-the-graphs-blind-spots) |
| `inspect mcp`: 10 tools | Usable, with gaps | ran | [INSP-018](inspector.md#insp-018-mcp-results-have-no-size-bound-malformed-input-gets-no-reply-and-tool-descriptions-hide-the-graphs-blind-spots), [INSP-002](inspector.md#insp-002-calls-through-traits-and-dyn-never-reach-an-impl-and-callerspathblast-radius-answer-as-if-the-graph-were-complete), [INSP-005](inspector.md#insp-005-on-a-project-with-a-compile-error-queries-answer-from-a-partial-graph-with-exit-0-and-no-warning) |
| Output determinism | Solid | ran | none |
| Broken pipe on stdout | Usable, with gaps | ran | [INSP-019](inspector.md#insp-019-writing-to-a-closed-pipe-ends-in-a-rust-panic) |
| Server start, live reload on save, scope selector, symbol search | Solid | ran | none |
| Behaviour on a project that does not compile | Solid | ran | none |
| Architecture: summary tiles, package dependency map | Usable, with gaps | ran | [INSP-026](inspector.md#insp-026-the-architecture-tab-does-not-scale-past-a-few-packages-scroll-only-map-top-20-hotspots-that-rank-popular-helpers) |
| Architecture: hotspot table | Partial | ran | [INSP-004](inspector.md#insp-004-cyclomatic-complexity-drops-by-one-for-every-early-return-and-every-), [INSP-014](inspector.md#insp-014-review-cluster-priority-and-the-hotspot-score-are-unexplained-weighted-sums), [INSP-026](inspector.md#insp-026-the-architecture-tab-does-not-scale-past-a-few-packages-scroll-only-map-top-20-hotspots-that-rank-popular-helpers) |
| Architecture: package panel | Usable, with gaps | ran | [INSP-001](inspector.md#insp-001-trait-impl-methods-get-ids-pkgnamen-the-diff-then-reports-untouched-methods-as-added-and-new-ones-as-modified), [INSP-003](inspector.md#insp-003-implicit-and-by-reference-uses-produce-no-edge-drop-static-initializers-functions-passed-as-pointers) |
| Call Explorer: graph (depth 1-4, filters) | Usable, with gaps | ran | [INSP-002](inspector.md#insp-002-calls-through-traits-and-dyn-never-reach-an-impl-and-callerspathblast-radius-answer-as-if-the-graph-were-complete), [INSP-003](inspector.md#insp-003-implicit-and-by-reference-uses-produce-no-edge-drop-static-initializers-functions-passed-as-pointers), [INSP-027](inspector.md#insp-027-call-explorer-details-disagree-with-each-other) |
| Call Explorer: outline | Usable, with gaps | ran | [INSP-027](inspector.md#insp-027-call-explorer-details-disagree-with-each-other) |
| Call Explorer: source pane, editor links | Solid | ran | none |
| Types & Traits: list and filters | Usable, with gaps | ran | [INSP-022](inspector.md#insp-022-the-type-and-error-propagation-diagrams-draw-straight-lines-through-unrelated-boxes) |
| Types & Traits: relationship diagram | Facade | ran | [INSP-022](inspector.md#insp-022-the-type-and-error-propagation-diagrams-draw-straight-lines-through-unrelated-boxes) |
| Semantic Diff view | Partial | ran | [INSP-020](inspector.md#insp-020-inspect-diff-reports-untouched-functions-as-behavior_changed-when-lines-above-them-move), [INSP-025](inspector.md#insp-025-the-semantic-diff-view-shows-no-source-not-what-changed-only-that-something-did), [INSP-001](inspector.md#insp-001-trait-impl-methods-get-ids-pkgnamen-the-diff-then-reports-untouched-methods-as-added-and-new-ones-as-modified), [INSP-006](inspector.md#insp-006-a-function-moved-to-another-file-of-its-package-is-reported-as-a-behavior-change-and-so-are-its-unchanged-callers) |
| Flow & Slice: CFG diagram | Partial | ran | [INSP-023](inspector.md#insp-023-the-cfg-diagram-shows-one-statement-per-block-and-silently-drops-the-rest) |
| Flow & Slice: ownership lifecycle table | Solid | ran | none |
| Flow & Slice: slice by clicking a local | Solid | ran | none |
| Flow & Slice: error propagation view | Usable, with gaps | ran | [INSP-016](inspector.md#insp-016-inspect-errors-lists-every--as-a-construction-site-and-miscounts-fallible-functions), [INSP-022](inspector.md#insp-022-the-type-and-error-propagation-diagrams-draw-straight-lines-through-unrelated-boxes) |
| Trace: recording picker (new on main) | Solid | ran | none |
| Trace: timeline, flame graph, functions table, selected call | Solid | ran | [INSP-024](inspector.md#insp-024-trace-tables-show-mangled-symbol-names-an-inclusive-time-larger-than-the-recording-for-recursion-and-same-named-functions-without-their-type) |
| Trace: frames and regions | Solid | ran | none |
| Trace: dynamic edges, package call sequence | Usable, with gaps | ran | [INSP-024](inspector.md#insp-024-trace-tables-show-mangled-symbol-names-an-inclusive-time-larger-than-the-recording-for-recursion-and-same-named-functions-without-their-type) |
| Coverage overlay | Facade | ran | [INSP-021](inspector.md#insp-021-the-coverage-overlay-draws-one-percentage-and-a-package-tint-per-line-coverage-is-served-but-never-shown) |

### Vendor

| Feature | Verdict | Checked | Findings |
|---|---|---|---|
| basisu (Basis Universal transcoder, C++) | Unverified | built only | - |
| box3d (Box3D physics, C) | Usable, with gaps | ran | - |
| box3d_canvas (debug draw of Box3D on canvas) | Usable, with gaps | ran | - |
| box3d_ragdoll (ragdolls from skeletons) | Unverified | built only | - |
| box3d_raylib (Box3D drawn with raylib) | Unverified | built only | - |
| canvas (2D drawing on OpenGL, stb_truetype) | Usable, with gaps | ran | - |
| collide2d (2D collision space, pure Ebe) | Solid | ran | - |
| ebegine (game engine on wgpu + SDL3) | Usable, with gaps | ran | - |
| ebegine_bake (asset baking for ebegine) | Usable, with gaps | ran | - |
| ebegine_box3d (Box3D in ebegine) | Unverified | built only | - |
| ebegine_cloth (cloth simulation) | Unverified | built only | - |
| ebegine_dev (dev overlay) | Usable, with gaps | ran | - |
| ebegine_imgui (Dear ImGui on ebegine) | Unverified | built only | - |
| ebegine_world (world ECS glue for ebegine) | Usable, with gaps | ran | - |
| engine3d (3D runtime on raylib) | Usable, with gaps | ran | - |
| engine3d_sdl (the same on SDL3 + GL) | Usable, with gaps | ran | - |
| flecs (flecs ECS, C) | Solid | ran | - |
| gamekit (game helpers on raylib) | Usable, with gaps | ran | - |
| gamekit_sdl (the same on SDL3) | Usable, with gaps | ran | - |
| gfx_core (images, colours shared by renderers) | Usable, with gaps | ran | - |
| gl (OpenGL bindings) | Unverified | built only | - |
| gltf (glTF 2.0 reader and writer, pure Ebe) | Solid | ran | - |
| i18n (CSV translations, plurals) | Solid | ran | - |
| imgui (Dear ImGui via dcimgui) | Unverified | built only | - |
| imgui_glfw (ImGui on GLFW + GL) | Unverified | built only | - |
| imgui_raylib (ImGui on raylib) | Unverified | built only | - |
| imgui_sdl3 (ImGui on SDL3 renderer) | Unverified | built only | - |
| imgui_sdl3_gl (ImGui on SDL3 + GL) | Unverified | built only | - |
| iroh (QUIC by public key, Rust via cargo) | Usable, with gaps | ran | - |
| libui (native GUI toolkit, C/ObjC) | Unverified | built only | - |
| lua (Lua 5.4, sandboxed) | Solid | ran | - |
| mcp (Model Context Protocol server/client, pure Ebe) | Solid | ran | - |
| meshopt (meshoptimizer, C++) | Solid | ran | - |
| nav (grid and navmesh pathfinding, pure Ebe) | Usable, with gaps | ran | - |
| netcode (client/server netcode, pure Ebe) | Solid | ran | - |
| netcode_box3d (rollback for Box3D bodies) | Usable, with gaps | ran | [VEND-002](vendor.md#vend-002-tls-netcode_box3d-and-netcode_iroh-have-no-readme), [VEND-003](vendor.md#vend-003-the-sleds-example-of-netcode_box3d-ends-with-a-leak-report) |
| netcode_iroh (netcode transport over iroh) | Usable, with gaps | ran | [VEND-002](vendor.md#vend-002-tls-netcode_box3d-and-netcode_iroh-have-no-readme) |
| netcode_world (replication of a `world`) | Solid | ran | - |
| phosphor (icon font for ImGui) | Usable, with gaps | ran | - |
| raven (Raven 0.3.1 GUI library, C/ObjC) | Usable, with gaps | ran | [VEND-004](vendor.md#vend-004-several-shipped-packages-have-no-test-and-no-runnable-example-of-their-own) |
| raylib (raylib 6.2, C) | Unverified | built only | - |
| sdl3 (SDL 3, C) | Usable, with gaps | ran | - |
| sdl3_image | Unverified | built only | - |
| sdl3_mixer | Unverified | built only | - |
| sdl3_ttf (with FreeType) | Unverified | built only | - |
| texenc (BC7/BC5/ASTC encoders, KTX2) | Solid | ran | - |
| tls (TLS over OpenSSL for core::http) | Unverified | built only | [VEND-002](vendor.md#vend-002-tls-netcode_box3d-and-netcode_iroh-have-no-readme) |
| tracy (Tracy profiler client) | Unverified | built only | - |
| ufbx (FBX/OBJ reader, C) | Solid | ran | - |
| wgpu (wgpu-native via cargo; Dawn in the browser) | Unverified | built only | - |
| wgpu_sdl3 (wgpu surface on an SDL window) | Unverified | built only | - |
| world (ECS after Bevy's, pure Ebe) | Solid | ran | - |
| world_imgui (inspector for a world) | Usable, with gaps | ran | - |
| yarn (Yarn Spinner runtime, pure Ebe) | Solid | ran | - |
| zstd (Zstandard 1.5.7, C) | Solid | ran | - |
| READMEs' dependency snippet | Usable, with gaps | ran | [VEND-001](vendor.md#vend-001-package-readmes-show-a-repository-relative-path-dependency-not--vendor--true-) |
| Root `README.md` claims about vendor packages | Solid | ran | - |
