# Editor support

Part of the technical review of Ebe at commit 57414ae; see [README.md](README.md) for the method, the verdict scale and the index of all findings. Directory names such as `lsp/probe` are the reviewer's temporary probe projects; they are not kept, and every finding carries the sources it needs.

Reviewed at commit 57414ae (`ebe 0.1.0 (57414ae6cd51)`, Cranelift build `target/debug/ebe`).
Everything marked `ran` was run on that binary with a fresh daemon. The first pass was made
on 30e6f6f; every script was re-run on 57414ae and gave the same results (only line numbers
inside `core/` moved).

How it was checked: a small stdio LSP client (Python standard library, `lsp/lspc.py`, listed
in the appendix) starts `ebe lsp` in a project, speaks JSON-RPC with `Content-Length` framing
and collects notifications. Test scripts `lsp/t01_basic.py` .. `lsp/t16_more.py` and
`lsp/r_*.py` drive it; their outputs are in `lsp/out*.txt`. Projects: `lsp/probe` (written for
known answers: generics, a trait with impls in two files, trait objects, closures, shadowed
locals, enum variants, same-named methods on two types, `core` items, the path dependency
`lsp/geo`, a `_test.ebe` file), `lsp/compl1`, `lsp/huge` (22,517 lines, generated), a copy of
`examples/inventory`, `lsp/cfgp` (features), `lsp/brokentoml`, `lsp/coreedit` (private cache).
Run every script from the `lsp/` directory: `python3 t04_compl2.py`. The scripts set
`EBE_CACHE_DIR` themselves. No editor was launched and no extension was installed.

Overall: the server is real. Diagnostics, hover, navigation, references, rename, quick fixes,
semantic tokens, formatting and the robustness basics (UTF-16, CRLF, bursts, broken buffers,
daemon restarts) held up under adversarial use, at latencies of a few milliseconds. The weak
spots are completion on common types (`Box`, trait objects, bounded type parameters), trait
methods in references/rename/call hierarchy, a few thin capabilities (type hierarchy, outline
structure), and one VS Code multi-project problem that I could only establish by reading code.

## Inventory and verdicts

| Feature | Verdict | Checked | Findings | One-line note |
|---|---|---|---|---|
| Server lifecycle: initialize, shutdown/exit, position encoding (UTF-16, UTF-8 negotiated) | Solid | ran | none | Handshake 8 ms warm, 150 ms cold; clean exit codes; UTF-8 honoured when offered |
| Start-up outside a project or with an invalid `ebe.toml` | Usable, with gaps | ran | LSP-008 | `ebe lsp` exits 1 before the handshake; mid-session a broken manifest is handled well |
| Text sync (didOpen/didChange full/didSave/didClose), unsaved buffers | Solid | ran | none | 100 changes + 20 hovers answered in 20 ms; stale versions dropped; buffers never leak into `ebe check` |
| Diagnostics (publishDiagnostics) | Solid | ran | none | 155 ms after a change (150 ms debounce); other files, disk edits, codes, tags, related info, cleared when fixed |
| Hover | Usable, with gaps | ran | LSP-012 | Types, signatures, docs incl. `core`; struct-like variants shown as tuples; nothing on keywords/literals |
| Go to definition | Solid | ran | LSP-003 | Locals, fields, methods, variants, `use` items, dependencies, `core` (into the shared cache: see LSP-003) |
| Go to type definition | Solid | ran | none | Works for values, locals, fields of struct literals; `None` for primitives |
| Go to implementation | Solid | ran | none | Trait -> impls, trait method -> impl methods, type -> trait impls |
| Go to declaration | Not offered | ran | none | Not advertised, `Method not found`; nothing claims it |
| Completion after `.` | Partial | ran | LSP-002 | Right for structs, `Vec<T>` elements, closures, chains, `?`, broken buffers; empty or wrong for `Box<T>`, `dyn Trait`, `T: Bound` |
| Completion after `::` | Usable, with gaps | ran | LSP-006 | Types, enums, packages work; `core::` and `use core::` list no sub-packages |
| Completion of bare names, `use`, struct literals, patterns | Partial | ran | LSP-006, LSP-007 | Scope-correct, but one unranked list of ~165 items everywhere (also in strings and comments); no field names in struct literals |
| Completion auto-import | Usable, with gaps | ran | none | `Durat` -> `Duration` + `use core::time::Duration;`; nothing for `sqr` (`core::math::sqrt`) |
| Completion resolve, snippets, documentation | Not offered | ran | LSP-007 | No `insertText`, no docs, no resolve; not claimed |
| Signature help | Solid | ran | none | Nested calls, methods, variants, active parameter through nested commas/strings; none for closure calls |
| Find references | Usable, with gaps | ran | LSP-004, LSP-013 | Exact for items, fields (shorthand too), variants, shadowed locals, same-named methods; trait methods split in two disjoint sets |
| Document highlight | Solid | ran | none | Same resolution as references, read/write kinds |
| Rename + prepareRename | Usable, with gaps | ran | LSP-005 | 20 renames applied and re-checked: none broke the project; collisions, keywords, `core`/dependency names refused; trait methods with impls cannot be renamed |
| Document symbols | Usable, with gaps | ran | LSP-011 | Complete, but impl methods are flat top-level entries without their type |
| Workspace symbols | Usable, with gaps | ran | LSP-011, LSP-013 | Fuzzy match works; project only (no dependencies); container is the package, never the type |
| Semantic tokens (full) | Solid | ran | none | Classification checked token by token on the probe; `range` and `delta` not offered |
| Formatting | Solid | ran | none | Byte-identical to `ebe fmt`; `null` on a buffer that does not parse |
| Range formatting | Not offered | ran | none | Not advertised; nothing claims it |
| Code actions: quick fixes | Usable, with gaps | ran | none | Import, import trait, add/remove `mut`, `_x`, remove import, missing match arms all correct; no fix for "did you mean" typos |
| Code action: organize imports | Usable, with gaps | ran | none | Sorts the `use` lines only, as documented |
| `workspace/executeCommand` `ebe.fetch` | Unverified | read code only | LSP-001 | Needs a git dependency and network; its static registration is the cause of LSP-001 |
| Inlay hints | Solid | ran | none | Types and parameter names, rules as documented |
| Code lens (tests, doc tests, examples) | Usable, with gaps | ran | LSP-014 | Correct test names; commands and titles only mean something in VS Code |
| Folding ranges, selection ranges | Solid | ran | none | Imports/regions; selection steps out through the syntax tree |
| Call hierarchy | Usable, with gaps | ran | LSP-009 | Static calls right; calls through `dyn` missing; impl methods all named `pkg::method` |
| Type hierarchy | Facade | ran | LSP-010 | Handlers answer correctly, but the capability is only under `experimental`, so no shipped client asks |
| Custom request `ebe/slice` | Unverified | ran (smoke only) | none | Answers with focus ranges; correctness of the slice not judged |
| Watching the disk (edits by other tools, new/deleted files) | Solid | ran | none | Seen in 250-360 ms without any client notification |
| Shared daemon: concurrent `ebe build`, `daemon stop` under a live session | Solid | ran | none | Hover max 246 ms during a build; bridge reconnects and keeps unsaved buffers |
| Robustness: bursts, out-of-range positions, non-ASCII, CRLF, 22k-line file | Solid | ran | LSP-013 | No crash, no error, no `lsp error` line in `.ebe/builds/<id>/daemon.log`; UTF-16 columns exact after emoji |
| `ebe lsp current` / `select`, follow and pin modes | Solid | ran | none | Follow, select, pin by flags all as documented; live sessions switch and notify |
| VS Code extension: manifest, commands, tasks, problem matcher, settings | Usable, with gaps | read code only (unit tests and `tsc --noEmit` ran) | LSP-001, LSP-015 | 16 commands declared = 16 registered; 6/6 unit tests pass; multi-project start-up looks broken |
| VS Code TextMate grammar | Solid | ran (tokenised with the extension's own `vscode-textmate`) | none | Labels vs chars, `c"..."`, closures, nested comments, multi-line strings all right |
| VS Code test lens / CodeLLDB debug | Unverified | read code only | none | Needs VS Code and CodeLLDB |
| Zed extension (server launch, settings pin) | Unverified | read code only | LSP-016 | Small and coherent; uses `tree-sitter-rust`, as documented |
| Zed tree-sitter queries on Ebe-only syntax | Unverified | read code only | LSP-016 | No Ebe grammar exists; Rust grammar cannot parse `defer`, `unchecked {}`, `*T`, `[mut T]`, closure types |
| `docs/editor-setup.md` and README "Editor support" | Usable, with gaps | read + ran | LSP-015 | Every README claim has a working handler; the doc omits several shipped features and one limit |

Counts: Solid 17, Usable with gaps 14, Partial 2, Facade 1, Unverified 5, Not offered 3 (no verdict).

## Assessments

### Lifecycle, sync, shared daemon
`ebe lsp` is a thin bridge to the workspace daemon and it shows: cold start (no `.ebe`, no
daemon) to the first answered hover on the `examples/inventory` copy took 167 ms, warm 8 ms.
A burst of 100 full-document changes followed by 20 hovers was answered in 20 ms and produced
exactly one diagnostics publish, for the last version. `ebe daemon stop` under a live session
is recovered from transparently (`window/logMessage`: "the compiler daemon went away;
connected to a new one") and the unsaved buffer survives. `exit` without `shutdown` exits 1,
with it 0, closing stdin exits 0. An unsaved error in the editor does not leak into a
concurrent `ebe check`. The daemon log (`.ebe/builds/<build>/daemon.log`) held no error or
panic line after all tests. Two small things: a request with `"params": null` for `shutdown`
is rejected (`shutdown takes no parameters`), and a malformed frame makes the bridge drop and
re-open its daemon connection (it recovers).

### Diagnostics
The strongest part. Errors appear ~155 ms after a change (a fixed 150 ms debounce plus a few
ms; 245 ms in the 22k-line file), on unsaved text, in files that are not open, for files
changed or created on disk by another tool, and are cleared when fixed or when the buffer is
closed. Ranges were correct in every case, including after `ż`/emoji on the same line (UTF-16)
and in CRLF files. Unused/unreachable code is tagged `Unnecessary`, use-after-move carries
related information. While a file has a syntax error, hover, definition, document symbols and
semantic tokens keep working around the broken statement. Gaps that belong to the compiler
more than to the server: many errors have no `code`; with type errors present the move
checker's errors and all warnings disappear until the type errors are fixed.

### Hover and navigation
Hover gives `let pair: Pair<i32, str>` for generic instantiations of locals, signatures with
doc comments for functions and methods (also from `core` and the path dependency), field
types, closures (`|i32| -> i32`), variants. Definition, type definition and implementation
were right at all 67 probed positions, with these limits: package segments of a path have no
definition; a method called through a concrete type goes to the impl and its hover does not
show the trait's doc comment; signatures at call sites are shown generic
(`fn Vec::push(&mut self, value: T)`). Definitions in `core` point at real, openable files,
but those files live in the shared compiler cache and are writable (LSP-003).

### Completion
Member completion is type-driven and survives broken code well: a missing `)` and `;` two
lines above, a truncated file, a type error earlier in the function, `if circle.| {`, all
still give the right six members of `Circle`. It follows `Vec<T>` indexing, `for` bindings,
inferred closure parameters (`names.iter().map(|s| s.|)`), method chains, `?`, `if let`.
It fails on three everyday receiver types (LSP-002). Everything that is not after `.` or `::`
gets the same alphabetical list of everything in scope (LSP-006, LSP-007). One more hole: an
unterminated string literal anywhere above the cursor empties member completion (0 items).

### References and rename
References were exact everywhere I could check an expected set, including shorthand struct
initialisers and patterns, shadowed locals (three `x` bindings kept apart), and `scale` on
`Circle` versus `Rect`. Rename runs the edit speculatively and refuses whatever would change
resolution; I applied 20 accepted renames to copies of the project and `ebe check` and
`ebe test` passed after each, including `Circle { r }` -> `Circle { radius: r }` rewrites.
Renames to an existing name, a keyword, an invalid or empty name, and of `core`/dependency
names are refused with a clear message. The exception is trait methods (LSP-004, LSP-005).
Type parameters and packages cannot be renamed or searched (no finding; "nothing here").

### Symbols, tokens, formatting, hints, folding
Semantic tokens distinguish struct/enum/interface/enumMember/property/parameter/variable/
method/function, mark declarations, `mut` bindings and library items; I found no wrong token
on the sampled lines. Formatting returns one whole-document edit identical to `ebe fmt`.
Inlay hints follow the documented rules. Outline and workspace symbols are complete but flat
(LSP-011).

### Code actions
All documented quick fixes produced correct edits on the probe (import a type, import a trait
for a method, add `mut`, remove `mut`, `_name`, remove an unused import, add missing match
arms with `todo()`). When two packages export the name, both imports are offered. There is
no fix that applies a "did you mean `counter`?" suggestion, none for a missing struct field,
and no refactorings; none are claimed.

### Call and type hierarchy, `ebe/slice`
Call hierarchy answers for plain functions and inherent methods. Calls made through a trait
object are in neither direction (LSP-009). Type hierarchy answers correctly when asked
directly but is advertised where no standard client looks (LSP-010).

### Configuration (`ebe lsp current` / `select`)
Works as `docs/daemon-and-architecture.md` says: sessions follow the last `ebe build`/`run`
(a live session re-publishes diagnostics and sends `ebe/lspConfiguration`), `select` changes
it without a build, `ebe lsp --features x` pins. `select --features nope` is accepted without
a check; the editor then shows `the project has no feature 'nope'` on `ebe.toml` at 1:1.

### VS Code extension
`package.json` is coherent: every declared command is registered in `src/extension.ts`, the
task type, problem matchers and settings are implemented, activation events fit. The repo's
own unit tests (`node --test test/sync.test.mjs test/grammar.test.mjs`: 6 pass) and
`tsc --noEmit` pass; neither writes into the repository. I tokenised a file of tricky code
with the extension's grammar and its bundled `vscode-textmate`: loop labels versus char
literals, `c"..."`, `b'\n'`, closures, nested block comments, multi-line strings, attributes
and numeric suffixes were all scoped sensibly (only nit: `0b1010` is `constant.numeric.hex`).
The end-to-end test opens one project only, which is why LSP-001 would not show there.

### Zed extension
`editors/zed` starts `ebe lsp`, turning `lsp.ebe.settings.configuration` into `--target`/
`--features` flags (unit-tested in the crate). It has no grammar of its own: it uses
`tree-sitter-rust`, which the docs and `extension.toml` say openly. That means structure
(outline, indentation, bracket matching, fallback colours) is only as good as Rust's grammar
on Ebe text; see LSP-016.

## Findings

### LSP-001: VS Code: the language server of a second project fails to start, because every server registers the command `ebe.fetch`
- Status: not re-checked. Checked at 6415328d on 2026-12-22. Needs VS Code, to run `smoke.test.ts`. The server side passes test `commands_of_the_client_are_used_only_when_it_says_it_has_them`.
- Severity: high
- Kind: bug
- Feature: VS Code extension: manifest, commands, tasks, problem matcher, settings
- Checked: read code only (needs confirmation in VS Code; I was not allowed to launch it)

**Evidence**
The extension runs one `LanguageClient` per `ebe.toml` (`editors/vscode/src/clients.ts:283-309`).
Every server answers `initialize` with a static command list
(`crates/ebe-daemon/src/lsp.rs:525-528`):

```
"executeCommandProvider": { "commands": [ "ebe.fetch" ] }
```

(pasted from `python3 t01_basic.py`). `vscode-languageclient` 12.0.0, the version in
`editors/vscode/package.json`, registers each such command globally when a client
initialises (`node_modules/vscode-languageclient/lib/common/executeCommand.js`, `register`):

```js
for (const command of data.registerOptions.commands) {
    disposables.push(vscode_1.commands.registerCommand(command, (...args) => { ... }));
}
```

`vscode.commands.registerCommand` throws `command 'ebe.fetch' already exists` for an id that
is registered. The call happens inside `initializeFeatures` (`lib/common/client.js:1730-1739`),
inside the `try` of `initialize`, so `client.start()` of the second client rejects and the
extension shows "the language server for <name> failed to start" (`clients.ts:311-315`).
The features after `ExecuteCommandFeature` in the list are not initialised either.
Nothing in `editors/vscode/src` renames, filters or wraps the command (no `executeCommand`
middleware, no `ebe.fetch` string). The end-to-end test `test/suite/smoke.test.ts` opens only
`examples/inventory`, so it cannot catch this.

How a user gets there: open a folder with several projects (the documented case, "A folder
holding many projects, like this repository's `examples/`, works without configuration"), or
go to definition into a path dependency (`lsp/probe` -> `lsp/geo/src/geo.ebe`), which is a
second project root.

**Expected**
Each project gets a running server, as `docs/editor-setup.md` says.

**Suggested direction**
Do not advertise `ebe.fetch` statically. Either leave `executeCommandProvider` out and let the
quick fix carry a client command that the extension registers once and routes to the right
client, or advertise a per-workspace unique id. Add a two-project case to the smoke test.

**Acceptance criteria**
- With two Ebe projects open in one VS Code window both clients reach `State.Running`.
- The "fetch git dependencies" quick fix still runs in the project it was offered in.
- `test/suite/smoke.test.ts` opens a second project and asserts both servers run.

**Size**: S
**Related**: LSP-014

### LSP-002: Completion after `.` offers no members for `Box<T>`, `Box<dyn Trait>`, `&dyn Trait` and bounded type parameters
- Status: fixed. Checked at 6415328d on 2026-12-22. Test `members_come_through_a_box_a_dyn_value_and_the_bounds_of_a_type_parameter` passes.
- Severity: high
- Kind: missing capability
- Feature: Completion after `.`
- Checked: ran

**Evidence**
`compl1/ebe.toml`:

```toml
[package]
name = "compl1"
version = "0.1.0"
```

`compl1/src/main.ebe` (compiles and runs: prints `3.0 1.0`, `12.0`, `27.0`, `48.0 2.0`):

```ebe
use core::math::sqrt;

trait Shape {
    fn area(&self) -> f64;
}

struct Circle {
    r: f64,
}

impl Shape for Circle {
    fn area(&self) -> f64 {
        3.0 * self.r * self.r
    }
}

fn generic<T: Shape>(v: T) -> f64 {
    v.area()
}

fn main() {
    let boxed: Box<Circle> = Box::new(Circle { r: 1.0 });
    let object: Box<dyn Shape> = Box::new(Circle { r: 2.0 });
    let circle = Circle { r: 3.0 };
    let borrowed: &dyn Shape = &circle;
    println("{} {}", boxed.area(), boxed.r);
    println("{}", object.area());
    println("{}", borrowed.area());
    println("{} {}", generic(Circle { r: 4.0 }), sqrt(4.0));
}
```

`python3 r_compl1.py` inserts one line in the unsaved buffer and asks for
`textDocument/completion` at its end:

```
plain value (control)        `circle.` -> 3 items; area:True r:True; first: ['area', 'clone', 'r']
Box<Circle>                  `boxed.` -> 49 items; area:False r:False; first: ['all', 'any', 'as_mut', 'as_ref', 'chain', 'clone']
Box<dyn Shape>               `object.` -> 49 items; area:False r:False; first: ['all', 'any', 'as_mut', 'as_ref', 'chain', 'clone']
&dyn Shape                   `borrowed.` -> 0 items; area:False r:False; first: []
T: Shape                     `v.` -> 0 items; area:False r:False; first: []
```

So `boxed.area()` and `boxed.r` compile but are never offered; for a `Box` the list is 49
items of which about 40 are `Iterator` adaptors (`all`, `any`, `chain`, `map`, ...) that a
`Box<Circle>` does not have. Cause: `member_completions` (`crates/ebe-ide/src/ide.rs:893`)
strips only `Ty::Ref`, never follows a `Deref` target, and `member_completions_of` has no
arm that lists a trait's methods for `Ty::Dyn` or a type parameter's bounds; the trait loop
accepts an impl when its self type matches (`match_ty`) without checking the impl's bounds,
which is how `impl<I: Iterator> Iterator for Box<I>` gets in.

**Expected**
`boxed.` lists `r`, `area` (through the deref) plus `Box`'s own methods; `object.` and
`borrowed.` list the methods of `Shape`; `v.` lists the methods of the bounds of `T`. No
methods of traits whose impl bounds the receiver does not meet.

**Suggested direction**
Reuse the method-lookup order of the type checker for the receiver (auto-deref chain, `dyn`
vtable methods, bounds of a parameter) instead of a separate table walk, and check impl
bounds when listing trait methods.

**Acceptance criteria**
- In `lsp/compl1`, `python3 r_compl1.py` prints `area:True` on all five lines and `r:True` for `boxed.`.
- `boxed.` and `object.` no longer list `all`, `any`, `chain`, `map`.
- An IDE test covers `Box<T>`, `Box<dyn Trait>`, `&dyn Trait`, `T: Trait`.

**Size**: M
**Related**: LSP-006

### LSP-003: Go to definition into `core` opens writable files of the shared compiler cache; a saved edit there breaks every project and is never detected
- Status: fixed. Checked at 6415328d on 2026-12-22. The cached file is read-only, and an edit to it was undone at the next daemon start (scratch cache directory).
- Severity: medium
- Kind: bug
- Feature: Go to definition
- Checked: ran (with a private `EBE_CACHE_DIR`, not the shared one)

**Evidence**
`textDocument/definition` on `items.push` in `lsp/probe` answers
`<cache>/v1/compiler-0.1.0-d472d51ef4701c65/core/vec.ebe:69`, a file with mode `-rw-r--r--`.
The same files are what the compiler compiles. `coreedit/src/main.ebe`:

```ebe
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    println("{}", v.len());
}
```

(`coreedit/ebe.toml` is `[package]`, `name = "coreedit"`, `version = "0.1.0"`.)

```
$ export EBE_CACHE_DIR=$PWD/privcache        # in lsp/
$ cd coreedit && ebe check
No errors found.
$ # what an accidental keystroke + save in the editor does to the opened definition:
$ sed -i '' 's/pub fn push(&mut self, value: T)/pub fn push_renamed(\&mut self, value: T)/' \
      ../privcache/v1/compiler-*/core/vec.ebe
$ ebe daemon stop && ebe check 2>&1 | grep '^error' | head -3
error: no method `push` found for type `Vec<i32>`
error: no method `push` found for type `Vec<u32>`
error: no method `push` found for type `Vec<_>`
$ ebe clean && ebe check 2>&1 | tail -1
error: build failed with 52 errors
$ cd ../coreedit2 && ebe check 2>&1 | tail -1      # another project, same cache
error: build failed with 52 errors
```

The damage is permanent for that compiler build and machine-wide; the errors point into
`core` and give no hint. Cause: `materialise_core` (`crates/ebe-engine/src/workspace.rs:1080`)
returns as soon as `core/.ready` exists and never compares the files again, and the files
are written with default permissions. (An unsaved edit of an opened `core` buffer has the
same effect on diagnostics for as long as the buffer is open: 300+ errors across `core`.)
`docs/editor-setup.md` recommends `editor.formatOnSave`, which makes an unintended save of a
`core` file more likely.

**Expected**
Either the user cannot change these files by accident, or a changed file is noticed and
restored (or reported with a message that names the cache).

**Suggested direction**
Write the materialised `core` read-only, and/or verify sizes/hashes against the embedded
copy when the daemon starts (cheap: ~100 files), rewriting what differs.

**Acceptance criteria**
- After the `sed` above and a daemon restart, `ebe check` in `lsp/coreedit` prints `No errors found.` (file restored) or fails with a message naming the modified cache file.
- Files under `<cache>/v1/compiler-*/core/` are not writable by default.

**Size**: S
**Related**: none

### LSP-004: References of a trait method and of its impls are two disjoint sets
- Status: fixed. Checked at 6415328d on 2026-12-22. Tests `a_trait_method_and_the_methods_implementing_it_are_found_together` and `a_trait_method_stands_for_its_impls_in_references_rename_and_calls` pass.
- Severity: medium
- Kind: missing capability
- Feature: Find references
- Checked: ran

**Evidence**
Sources in the appendix. `python3 t05_refs.py` (excerpt):

```
### refs trait method area (decl) [src/shapes/shape.ebe:4:9] -> 3
    src/shapes/impls.ebe:22:21-22:25 | sum += item.area();
    src/shapes/shape.ebe:4:8-4:12 | fn area(&self) -> f64;
    src/shapes/shape.ebe:7:46-7:50 | format("{} of {}", self.name(), self.area())

### refs impl method area for Circle [src/shapes/impls.ebe:2:9] -> 3
    src/main.ebe:48:26-48:30 | println("{} {}", big.area(), wide.area());
    src/shapes/impls.ebe:2:8-2:12 | fn area(&self) -> f64 {
    src/shapes/shape_test.ebe:4:17-4:21 | assert_eq(c.area(), 3.0);
```

From the trait's declaration the calls `big.area()`, `wide.area()` (main.ebe:48) and
`c.area()` (shape_test.ebe:4) and both impl methods are missing. From an impl method the
trait declaration and the `dyn` call are missing. There is no single query that answers
"who uses `Shape::area`". (`textDocument/implementation` on the trait method does list the
two impl methods.)

**Expected**
References on a trait method include its impl methods and the calls that resolve to any of
them; references on an impl method at least include the trait's declaration.

**Suggested direction**
Treat a trait method and the methods implementing it as one reference group (as rename
already has to, see LSP-005).

**Acceptance criteria**
- In `lsp/probe`, references at `src/shapes/shape.ebe:4:9` with `includeDeclaration` contain main.ebe:48 (both calls), shape_test.ebe:4, impls.ebe:2, impls.ebe:11, impls.ebe:22, shape.ebe:4 and shape.ebe:7.
- Same-named inherent methods of other types stay out (as today for `scale`).

**Size**: M
**Related**: LSP-005, LSP-009

### LSP-005: A trait method that has impls cannot be renamed, and the refusal does not say why
- Status: fixed. Checked at 6415328d on 2026-12-22. Test `renaming_a_trait_method_renames_its_impls_and_calls` passes.
- Severity: medium
- Kind: missing capability
- Feature: Rename + prepareRename
- Checked: ran

**Evidence**
`python3 t06_rename.py trait_area_decl impl_area_circle area_call_on_circle area_dyn_call`:

```
### rename trait_area_decl: [src/shapes/shape.ebe:4:9] -> 'surface'   prepare={"end": {"character": 11, "line": 3}, "start": {"character": 7, "line": 3}}
   result: {'__error__': {'code': -32602, 'message': 'renaming to `surface` would change name resolution or introduce errors'}}

### rename impl_area_circle: [src/shapes/impls.ebe:2:9] -> 'surface'   prepare=...
   result: {'__error__': {'code': -32602, 'message': 'renaming to `surface` would change name resolution or introduce errors'}}
```

(the same for the call sites). `prepareRename` says the name can be renamed, then every
rename is refused, whatever the new name. A trait method with a default body and no
overriding impl renames fine (`trait_default_describe` in the same script: 2 edits, project
still checks). The refusal is the safe outcome: nothing is broken. But the operation is
simply unavailable for the most common trait shape, and the message suggests the new name
is the problem.

**Expected**
The trait method, all impl methods and all calls are renamed together; or the message says
that trait methods with impls cannot be renamed yet, and `prepareRename` returns nothing.

**Suggested direction**
Build the rename set from the trait method's reference group (LSP-004).

**Acceptance criteria**
- In a copy of `lsp/probe`, renaming `area` at `src/shapes/shape.ebe:4:9` to `surface` edits shape.ebe (2), impls.ebe (3), main.ebe (2), shape_test.ebe (1) and `ebe check` and `ebe test` pass afterwards.
- `name` (also implemented twice) is not touched.

**Size**: M
**Related**: LSP-004

### LSP-006: Completion ignores the syntactic context: no fields in struct literals and patterns, no packages in `use` paths, full list inside strings and comments
- Status: fixed. Checked at 6415328d on 2026-12-22. Test `completion_follows_the_place_the_cursor_is_at` passes.
- Severity: medium
- Kind: missing capability
- Feature: Completion of bare names, `use`, struct literals, patterns
- Checked: ran

**Evidence**
`python3 t04_compl2.py` and `python3 t03_compl.py` on `lsp/probe` (sources in the appendix;
`|` is the cursor):

```
Circle { | } 165 [False]                      # field `r` not offered, 165 unrelated items
pattern Circle { | } 165 [False]
use core:: has io/fs/math/time: [False, False, False, False] modules: []     # 188 items, no sub-package
use | has core/shapes/util: [False, False, False, True]                      # only the already imported `geo`
core:: in expr 188 []
### in string literal   `println("cir|");`  -> 165 items
### in comment   `// cir|`  -> 165 items
### struct literal 2nd field   `let c2 = Counter { count: 1, la| };`  -> 165 items
   expect label        MISSING
impl trait member fn | 152 [False, False]     # `impl Shape for Counter { fn | }`: `area`, `name` not offered
```

After `use ` the list is the same 152 names as in an expression (locals excluded): keywords,
intrinsics, already imported items, but not the packages `core`, `shapes`, `util` one would
import from. `use core::` offers the items of `core` and none of its packages (`io`, `fs`,
`math`, `time`, ...). Cause: `completions` (`crates/ebe-ide/src/ide.rs:1384`) decides by the
text in front of the word only (`.`, `::`, else everything in scope).

**Expected**
Field names in struct literals and struct patterns; package names after `use ` and
sub-packages after `pkg::`; the trait's missing methods inside an `impl Trait for T` block;
nothing inside string literals and comments.

**Suggested direction**
Classify the cursor position from the (error-tolerant) syntax tree before choosing the
candidate set.

**Acceptance criteria**
- `Counter { | }` in `lsp/probe/src/main.ebe` offers exactly `count` and `label`; with `count: 1, ` already written, `label` first.
- `use |` offers `core`, `geo`, `shapes`, `util`; `use core::|` includes `io`, `fs`, `math`.
- A completion request inside a string literal or a `//` comment returns no items.

**Size**: M
**Related**: LSP-002, LSP-007

### LSP-007: Bare-name completion is one unranked list dominated by compiler intrinsics; imported items come as kind "module" without detail
- Status: fixed. Checked at 6415328d on 2026-12-22. Checked over the protocol with a small project. Test `bare_names_are_ranked_by_how_near_they_are` passes.
- Severity: low
- Kind: usability
- Feature: Completion of bare names, `use`, struct literals, patterns
- Checked: ran

**Evidence**
`python3 t03_compl.py`, section "bare ident empty" (cursor on an empty line in `main`, 165
items, no `sortText`, so clients sort by label):

```
   expect circle       present (rank 40)
   expect rect         present (rank 108)
   expect counter      present (rank 45)
   expect total        present (rank 148)
   Circle                 Module
   Color                  Module
   Counter                Struct
   ...
   LIMIT                  Module
   apply                  Module
   atomic_add             Function   `atomic_add(p: *T, value: T) -> T`: add to an integer as one step ...
```

About 60 of the 165 entries are intrinsics (`atomic_*`, `simd_*`, `int_*`, `frame_address`,
...). Items brought in by `use` (`Circle`, the constant `LIMIT`, the function `apply`) have
`kind` 9 (Module) and no `detail`, while the same items reached through `shapes::` have the
right kind and signature. No item has `documentation`, `insertText` or a snippet, and there
is no `completionItem/resolve`. In the 22k-line file the list is 2,641 items and takes
~650 ms per request (`python3 t11_huge.py`). Member lists show generic field types
uninstantiated (`first: A` for a `Pair<str, i32>`).

**Expected**
Locals and parameters first, then items of the file and imports, then keywords, with
intrinsics last or only after a matching prefix; an imported item has its own kind and
signature.

**Suggested direction**
Set `sortText` by scope distance; resolve an import to its target for kind/detail; keep the
`simd_`/`atomic_`/`int_` intrinsics out until the typed prefix matches them.

**Acceptance criteria**
- On an empty line in `main` of `lsp/probe`, the locals in scope sort before every keyword and intrinsic.
- `Circle` (imported) has kind Struct, `apply` kind Function with its signature, `LIMIT` kind Constant.

**Size**: S
**Related**: LSP-006

### LSP-008: `ebe lsp` exits before the handshake when `ebe.toml` is invalid or missing
- Status: fixed. Checked at 6415328d on 2026-12-22. Test `a_manifest_that_cannot_be_read_is_reported_by_a_server_that_starts` passes.
- Severity: medium
- Kind: usability
- Feature: Start-up outside a project or with an invalid `ebe.toml`
- Checked: ran

**Evidence**
`brokentoml/ebe.toml` (two lines, the `]` is missing) and `brokentoml/src/main.ebe`:

```toml
[package
name = "brokentoml"
```

```ebe
fn main() {
    let n: str = 1;
}
```

```
$ cd brokentoml && ebe lsp </dev/null; echo "exit $?"
error: the Ebe daemon could not start: invalid <...>/lsp/brokentoml/ebe.toml: TOML parse error at line 1, column 9
  |
1 | [package
  |         ^
unclosed table, expected `]`
exit 1
$ cd ../noproj && ebe lsp </dev/null; echo "exit $?"      # a directory with only loose.ebe
error: no `ebe.toml` found in this directory or any parent; run `ebe new <name>` to create a project
exit 1
```

The process dies before reading `initialize`, so an editor only sees a server that crashes
on start (VS Code retries and then gives up); the manifest error is on stderr, not on
`ebe.toml`. If the manifest is broken while a session is already running, the server does
the right thing (`python3 t13_toml.py`):

```
toml broken on disk mid-session -> [('src/main.ebe', [...]), ('ebe.toml', ['1:1-1:1 sev1 [None] invalid <...>/ebe.toml: TOML parse error at line 1, column 9\n  |\n1 | [package\n ...'])]
 hover: {'contents': {'kind': 'markdown', 'value': '```ebe\nlet n: str\n```'}, ...
```

and recovers when the file is fixed. Even there the diagnostic sits at 1:1-1:1 instead of
the reported line 1, column 9, and repeats the absolute path and the ASCII art in the
message. Related: a `.ebe` file outside the project that is opened in a project's session
gets no diagnostics and no hover, silently.

**Expected**
The server starts, answers `initialize`, publishes the manifest error on `ebe.toml` at its
position and serves what it can (at least syntax-level features), exactly as it already
does mid-session.

**Suggested direction**
Let the bridge start the daemon in the "manifest is broken" state it already supports after
a reload instead of failing start-up.

**Acceptance criteria**
- In `lsp/brokentoml`, `initialize` succeeds and a `publishDiagnostics` for `ebe.toml` arrives with a range on line 1 near column 9 and a one-line message.
- After fixing the file on disk, diagnostics for `src/main.ebe` appear without restarting the server.

**Size**: M
**Related**: none

### LSP-009: Call hierarchy leaves out calls through trait objects and names every impl method `package::method`
- Status: fixed. Checked at 6415328d on 2026-12-22. Test `a_trait_method_stands_for_its_impls_in_references_rename_and_calls` passes.
- Severity: low
- Kind: bug
- Feature: Call hierarchy
- Checked: ran

**Evidence**
`python3 t16_more.py` (`total_area` in `src/shapes/impls.ebe` calls `item.area()` on a
`&Box<dyn Shape>`):

```
callHierarchy main: incoming=[] outgoing=['Counter::bump', 'color_name', ..., 'shapes::Shape::describe', 'shapes::area', 'shapes::area', 'shapes::total_area', ...]
callHierarchy shapes::total_area: incoming=['main'] outgoing=[]
callHierarchy shapes::Shape::area: incoming=['shapes::Shape::describe'] outgoing=[]
```

`total_area` has no outgoing call and `Shape::area` no incoming call from it, although
"find references" does list that call site for the trait method. The two entries
`shapes::area` are `Circle`'s and `Rect`'s impl methods; nothing in the name or `detail`
(`fn area(&self) -> f64`) tells them apart.

**Expected**
A call through `dyn Trait` appears as a call of the trait method; impl methods are named
with their type (`shapes::Circle::area` or `<Circle as Shape>::area`).

**Suggested direction**
Record dynamic calls against the trait method; include the self type in the item name.

**Acceptance criteria**
- Outgoing calls of `total_area` contain `shapes::Shape::area`; incoming calls of `Shape::area` contain `total_area`.
- The two impl methods have different names.

**Size**: S
**Related**: LSP-004

### LSP-010: Type hierarchy is advertised only under `experimental`, so no client uses it
- Status: fixed. Checked at 6415328d on 2026-12-22. Test `commands_of_the_client_are_used_only_when_it_says_it_has_them` checks the capability. The VS Code view was not opened.
- Severity: low
- Kind: facade
- Feature: Type hierarchy
- Checked: ran

**Evidence**
`python3 t01_basic.py` prints the capabilities; the only mention is

```
"experimental": { "typeHierarchyProvider": true },
```

(`crates/ebe-daemon/src/lsp.rs:546`; `tower-lsp` 0.20's `ServerCapabilities` has no
`typeHierarchyProvider` field). Clients look for the standard top-level
`typeHierarchyProvider`. `editors/vscode/src` has no code that reads the experimental key
(`grep -n typeHierarchy src/*.ts` finds nothing), and the Zed extension cannot add LSP
features. Asked directly, the handlers work (`python3 t08_misc.py`):

```
## typeHierarchy prepare 'pub trait Shape' -> [('shapes::Shape', 'pub trait Shape { ... }')]
     supertypes: []
     subtypes: ['shapes::Circle', 'shapes::Rect']
```

**Expected**
The capability is where clients look, or the handlers are not there.

**Suggested direction**
Emit `typeHierarchyProvider: true` at the top level of the capabilities (serialise the
capabilities to JSON and add the key, or move to an `lsp-types` that has the field).

**Acceptance criteria**
- The `initialize` result contains top-level `"typeHierarchyProvider": true`.
- "Show Type Hierarchy" in VS Code on `Shape` lists `Circle` and `Rect`.

**Size**: S
**Related**: none

### LSP-011: The outline lists impl methods as top-level entries without their type
- Status: fixed. Checked at 6415328d on 2026-12-22. Checked over the protocol. Test `variants_and_self_are_shown_as_they_are_written` passes.
- Severity: low
- Kind: usability
- Feature: Document symbols
- Checked: ran

**Evidence**
`python3 t08_misc.py`, `src/shapes/shape.ebe` (two inherent impls) and `src/shapes/impls.ebe`
(two trait impls):

```
## documentSymbol src/shapes/shape.ebe
  Interface Shape  sel=2:11 range=2-9
  Method area ...        <- top level, not a child of Shape
  ...
  Struct Circle  sel=12:12 range=12-14
    Field r  sel=13:9 range=13-13
  Struct Rect ...
  Method new  sel=23:12 range=23-25
  Method scale  sel=28:12 range=28-30
  Method new  sel=34:12 range=34-36
  Method scale  sel=39:12 range=39-41
## documentSymbol src/shapes/impls.ebe
  Method area  sel=2:8 range=2-4
  Method name  sel=5:8 range=5-7
  Method area  sel=11:8 range=11-13
  Method name  sel=14:8 range=14-16
```

Two `new`, two `scale`, two `area`, with empty `detail`: breadcrumbs and "go to symbol in
file" cannot tell which type a method belongs to. Workspace symbols have the same problem:
`containerName` is the package (`shapes`) for all three `area`. Trait methods are siblings
of the trait instead of its children. Workspace symbols also cover the project only: a
query for `GeoPoint` (path dependency) finds nothing.

**Expected**
An `impl Circle` / `impl Shape for Circle` node (or the type) as parent of its methods; trait
methods as children of the trait; `containerName` naming the type.

**Suggested direction**
Emit one symbol per `impl` block with its methods as children.

**Acceptance criteria**
- The outline of `src/shapes/impls.ebe` has two parents (`impl Shape for Circle`, `impl Shape for Rect`) with two methods each.
- `workspace/symbol` `area` gives three results distinguishable by `containerName`.

**Size**: S
**Related**: LSP-009

### LSP-012: Hover shows struct-like enum variants as tuple variants and a `self` parameter as `mut self`
- Status: fixed. Checked at 6415328d on 2026-12-22. Test `variants_and_self_are_shown_as_they_are_written` passes.
- Severity: low
- Kind: bug
- Feature: Hover
- Checked: ran

**Evidence**
`src/util/util.ebe` declares `Named { label: String }` and `pub fn swap(self) -> Pair<B, A>`.
`python3 t16_more.py`:

```
hover struct variant: "```ebe\nColor::Named(String)\n```"
hover enum decl: "util\n\n```ebe\nenum Color {\n    Red,\n    Green,\n    Custom(u8, u8, u8),\n    Named(String),\n}\n```\n\nThe colour of a thing."
hover `self` param of swap(self): "```ebe\nmut self: Pair<A, B>\n```"
```

The same on the repository's own example (`examples/inventory`, `python3 t15_inv.py`):
`StoreError::NotEnough(String, u32, u32)` for `NotEnough { name: String, wanted: u32,
available: u32 }`. The field names, which one needs to write the pattern, are dropped, and
the shown form is not valid for that variant. The outline does the same (`Named(..)`).

**Expected**
`Color::Named { label: String }`; `self: Pair<A, B>`.

**Suggested direction**
Print struct-like variants with their field names in hover, enum bodies and the outline.

**Acceptance criteria**
- Hover on `Named` in `lsp/probe/src/main.ebe:24` shows `Color::Named { label: String }`.
- Hover on `self` in `swap(self)` does not show `mut`.

**Size**: S
**Related**: none

### LSP-013: References, bare completion and workspace symbols slow down sharply in a large file
- Status: fixed. Checked at 6415328d on 2026-12-22. In a generated file of 17,500 lines, repeated references took under 110 ms and `workspace/symbol` under 10 ms. The first references request took 670 ms.
- Severity: low
- Kind: performance
- Feature: Find references
- Checked: ran

**Evidence**
`lsp/huge/src/main.ebe` is generated (22,517 lines, 603 KB: a struct `Acc` with a method
`add`, 2,500 functions `step_N` that each call `acc.add(..)` and the previous step, and
`main`; the generator is in the appendix). `python3 t11_huge.py` (three runs each, ms):

```
  textDocument/hover                       ['86', '3', '3'] ms
  textDocument/references                  ['3711', '3471', '3496'] ms  (result size 2501)   <- `Acc::add`
  textDocument/references                  ['10', '10', '10'] ms  (result size 2)
  textDocument/documentHighlight           ['10', '10', '20'] ms  (result size 2501)         <- same symbol
  textDocument/semanticTokens/full         ['70', '68', '67'] ms  (result size 425200)
  textDocument/completion                  ['4', '4', '4'] ms  (result size 64)              <- after `.`
  textDocument/completion                  ['643', '645', '639'] ms  (result size 2641)      <- bare name
  workspace/symbol                         ['356', '350', '351'] ms  (result size 256)
  textDocument/rename                      ['338'] ms
edit 0: hover-after-change 116 ms, completion 5 ms, didChange->diagnostics 241 ms, n=1
```

Everything else stays interactive, which is good. References take 3.5 s for 2,501 results
while document highlight finds the same 2,501 places in 10 ms: the handler builds a new
`LineIndex` over the whole 603 KB text for every result
(`crates/ebe-daemon/src/lsp/features.rs:383-386`; `workspace_symbol` at `:211` does the same).

**Expected**
References cost about what highlight costs.

**Suggested direction**
Build one `LineIndex` per file per request (a small map keyed by path).

**Acceptance criteria**
- In `lsp/huge`, references on `fn add` answer in under 100 ms.
- `workspace/symbol` `step_12` answers in under 50 ms.

**Size**: S
**Related**: LSP-007

### LSP-014: Code lenses carry VS Code-only commands and icon syntax to every client
- Status: fixed. Checked at 6415328d on 2026-12-22. Test `commands_of_the_client_are_used_only_when_it_says_it_has_them` passes.
- Severity: low
- Kind: usability
- Feature: Code lens (tests, doc tests, examples)
- Checked: ran

**Evidence**
`python3 t08_misc.py`, `textDocument/codeLens` for `src/shapes/shape_test.ebe` (client
identified itself as `probe 1`):

```
[{"command": {"arguments": ["<...>/lsp/probe", "shapes::circle_area"], "command": "ebe.runTest", "title": "$(play) Run test"}, ...},
 {"command": {"arguments": [...], "command": "ebe.debugTest", "title": "$(debug-alt) Debug"}, ...}, ...]
```

`ebe.runTest`/`ebe.debugTest`/`ebe.runExample`/`ebe.runDocTest` are commands of the VS Code
extension (`editors/vscode/src/extension.ts:210-218`); they are not in the server's
`executeCommandProvider`, and `$(play)` is VS Code's codicon syntax. Neovim, Helix, Emacs or
Zed (all named in `docs/editor-setup.md`) show the literal text `$(play) Run test` and can do
nothing with the command. The test names themselves are right (`shapes::circle_area` is
what `ebe test --exact` takes).

**Expected**
Lenses only for clients that can run them, or commands the server can execute itself.

**Suggested direction**
Send lenses only when the client opts in (an `initializationOptions` flag set by the VS Code
extension), or implement the commands via `workspace/executeCommand`.

**Acceptance criteria**
- A client that does not opt in receives no code lenses (or lenses whose command is in `executeCommandProvider.commands`).

**Size**: S
**Related**: LSP-001

### LSP-015: `docs/editor-setup.md` leaves out shipped features and one limit
- Status: fixed. Checked at 6415328d on 2026-12-22. Every command and setting of `package.json` is in `editor-setup.md`, and both rows are in the table.
- Severity: low
- Kind: docs mismatch
- Feature: `docs/editor-setup.md` and README "Editor support"
- Checked: read + ran

**Evidence**
Compared with the code and `editors/vscode/README.md`:
- The settings table omits `ebe.lsp.configuration`; the command list omits **Ebe: Select LSP
  Configuration**, **Focus/Clear Dataflow Slice**, **Inspect Workspace in Browser**; the lens
  description omits **Run doc test** and **Run example** (all in `editors/vscode/package.json`).
- The "Supported LSP features" table omits call hierarchy and code lens, which are advertised
  and work, and the custom `ebe/slice` request.
- "Generic LSP clients ... launching `ebe lsp` over stdio in a directory containing
  `ebe.toml`" does not say that the server refuses to start without a valid `ebe.toml`
  (LSP-008), nor that definitions in `core` open files of the compiler cache (LSP-003).
- Rename: "Names from `core` or a dependency cannot be renamed" is accurate; that trait
  methods with impls cannot be renamed is not mentioned (LSP-005).
- The README's list ("live diagnostics, hover types/signatures, go-to-definition (including
  into core/), completion, signature help, document symbols, find references, rename,
  semantic tokens, and formatting") is accurate: each has a working handler.

**Expected**
The setup page lists what the extensions and the server offer and their known limits.

**Suggested direction**
Bring the page in line with `editors/vscode/README.md` and add the limits above.

**Acceptance criteria**
- Every command and setting in `editors/vscode/package.json` that is not hidden from the palette appears in `docs/editor-setup.md`.
- The feature table has rows for call hierarchy and code lens.

**Size**: S
**Related**: LSP-003, LSP-005, LSP-008

### LSP-016: Zed: structure comes from the Rust grammar, which has no rules for Ebe-only syntax; outline and token rules have gaps
- Status: partly fixed. Checked at 6415328d on 2026-12-22. The token rules cover the legend and `sync.test.mjs` passes. There is still no Ebe grammar, and Zed was not opened.
- Severity: low
- Kind: missing capability
- Feature: Zed tree-sitter queries on Ebe-only syntax
- Checked: read code only (no tree-sitter CLI available, Zed not launched)

**Evidence**
`editors/zed/extension.toml` declares only `[grammars.rust]` (tree-sitter-rust at a pinned
revision); `languages/ebe/config.toml` has `grammar = "rust"`. There is no Ebe grammar in the
repository. Ebe constructs from `docs/language/` that are not Rust: `defer expr;`,
`unchecked { .. }`, raw pointers `*T` (Rust requires `*const`/`*mut`), views `[mut T]`,
closure types `|i32| -> i32` in type position, builtin calls without `!`. tree-sitter will
produce ERROR nodes there; how far the damage spreads (indentation, outline, bracket
matching in that function) I could not measure. Read from the queries:
- `languages/ebe/outline.scm` has struct, enum, impl, fn, const: no `trait_item`, no
  `static_item`, no `type_item`, so traits are missing from Zed's outline.
- `languages/ebe/highlights.scm` lists Rust keywords; `defer`, `unchecked`, `static` are not
  in the list (they only get colour from semantic tokens, which are off by default in Zed).
- `languages/ebe/semantic_token_rules.json` has no rule for the server's `interface` and
  `operator` token types (the legend has 17 types, the file 15).
The docs are honest about the Rust grammar ("until Ebe has a grammar of its own").

**Expected**
An outline with traits; a rule for every token type the server sends; ideally a grammar that
parses Ebe.

**Suggested direction**
Short term: add `trait_item`/`static_item` to the outline and the two token rules. Long term:
a tree-sitter grammar forked from Rust's with the Ebe constructs.

**Acceptance criteria**
- `semantic_token_rules.json` covers all 17 legend entries of `crates/ebe-daemon/src/lsp.rs` (a test like `editors/vscode/test/sync.test.mjs` keeps them in step).
- A trait declaration appears in Zed's outline.
- A file using `defer`, `unchecked {}`, `*u8`, `[mut T]` and a closure type parses without ERROR nodes (once there is a grammar).

**Size**: S (queries) / L (grammar)
**Related**: none

## Not covered

- Nothing was installed and no editor was launched: all VS Code and Zed behaviour (LSP-001,
  test lenses, CodeLLDB debugging, tasks and problem matchers in the Problems panel, the
  status bar item, Zed's rendering) is from reading code. LSP-001 in particular needs a
  five-minute check in VS Code with two projects open.
- `workspace/executeCommand` `ebe.fetch` and the "fetch git dependencies" quick fix: need a
  git dependency and network.
- `ebe/slice`: only that it answers; the slice's correctness was not judged.
- Cross-target sessions (`ebe lsp --target wasm`, `ios-sim`): `select ios-sim` was accepted
  and reported; no analysis under another target was inspected.
- Vendor packages (`vendor = true`) as navigation targets; Windows and Linux; very large
  multi-package projects (the largest input was one 22k-line file).
- LLVM build of the compiler (`target/llvm-feature/debug/ebe`): the language server is
  back-end independent; not run.
- Compiler-side observations made in passing and left to the language reviewers: many
  errors have no diagnostic `code`; a `use` of a name that a package no longer exports is
  reported at the call (`expected a function`) rather than at the `use`.

## Appendix: sources used by the findings

### `probe/ebe.toml`

```toml
[package]
name = "probe"
version = "0.1.0"

[dependencies]
geo = { path = "../geo" }
```

### `probe/src/main.ebe`

```ebe
use core::io;
use geo;
use geo::GeoPoint;
use shapes::{Circle, Rect, Shape, total_area};
use util::{Color, Pair, apply, largest, LIMIT};

struct Counter {
    count: i32,
    label: String,
}

impl Counter {
    fn bump(&mut self, by: i32) -> i32 {
        self.count += by;
        self.count
    }
}

fn color_name(c: &Color) -> str {
    match c {
        Color::Red => "red",
        Color::Green => "green",
        Color::Custom(r, g, b) => "custom",
        Color::Named { label } => "named",
    }
}

fn parse(text: str) -> Result<i32, io::Error> {
    Ok(text.len() as i32)
}

fn run() -> Result<i32, io::Error> {
    let value = parse("abc")?;
    let x = 1;
    let x = x + value;
    {
        let x = "shadow";
        println("{}", x);
    }
    Ok(x)
}

fn main() {
    let circle = Circle::new(2.0);
    let rect = Rect::new(1.0, 2.0);
    let big = circle.scale(2.0);
    let wide = rect.scale(3.0);
    println("{} {}", big.area(), wide.area());
    let pair = Pair::new(1, "one");
    let swapped = pair.swap();
    println("{} {}", swapped.first, swapped.second);
    let mut counter = Counter { count: 0, label: String::from("c") };
    counter.bump(LIMIT);
    let add = |n: i32| n + counter.count;
    let total = apply(add, largest(3, 4));
    let mut items: Vec<Box<dyn Shape>> = Vec::new();
    items.push(Box::new(Circle::new(1.0)));
    items.push(Box::new(Rect::new(1.0, 1.0)));
    println("{} {}", total, total_area(&items));
    let p = GeoPoint::new(1.0, 2.0);
    println("{} {}", p.norm2(), geo::origin().x);
    let color = Color::Custom(1, 2, 3);
    println("{} {}", color_name(&color), circle.describe());
    let names: Vec<String> = Vec::new();
    for name in &names {
        println("{}", name.len());
    }
    match run() {
        Ok(v) => println("{}", v),
        Err(e) => println("{}", e),
    }
}
```

### `probe/src/shapes/shape.ebe`

```ebe
/// Something with an area.
pub trait Shape {
    /// The area of the shape.
    fn area(&self) -> f64;
    fn name(&self) -> str;
    fn describe(&self) -> String {
        format("{} of {}", self.name(), self.area())
    }
}

/// A circle.
pub struct Circle {
    pub r: f64,
}

/// A rectangle.
pub struct Rect {
    pub w: f64,
    pub h: f64,
}

impl Circle {
    pub fn new(r: f64) -> Circle {
        Circle { r }
    }

    /// Scale the circle.
    pub fn scale(&self, by: f64) -> Circle {
        Circle { r: self.r * by }
    }
}

impl Rect {
    pub fn new(w: f64, h: f64) -> Rect {
        Rect { w, h }
    }

    /// Scale the rectangle.
    pub fn scale(&self, by: f64) -> Rect {
        Rect { w: self.w * by, h: self.h * by }
    }
}
```

### `probe/src/shapes/impls.ebe`

```ebe
impl Shape for Circle {
    fn area(&self) -> f64 {
        3.0 * self.r * self.r
    }
    fn name(&self) -> str {
        "circle"
    }
}

impl Shape for Rect {
    fn area(&self) -> f64 {
        self.w * self.h
    }
    fn name(&self) -> str {
        "rect"
    }
}

pub fn total_area(items: &Vec<Box<dyn Shape>>) -> f64 {
    let mut sum = 0.0;
    for item in &items {
        sum += item.area();
    }
    sum
}
```

### `probe/src/shapes/shape_test.ebe`

```ebe
#[test]
fn circle_area() {
    let c = Circle::new(1.0);
    assert_eq(c.area(), 3.0);
}

#[test]
fn rect_scale() {
    let r = Rect::new(1.0, 2.0).scale(2.0);
    assert_eq(r.w, 2.0);
}
```

### `probe/src/util/util.ebe`

```ebe
/// A generic pair.
pub struct Pair<A, B> {
    pub first: A,
    pub second: B,
}

impl<A, B> Pair<A, B> {
    pub fn new(first: A, second: B) -> Pair<A, B> {
        Pair { first, second }
    }

    pub fn swap(self) -> Pair<B, A> {
        let Pair { first, second } = self;
        Pair { first: second, second: first }
    }
}

/// The colour of a thing.
pub enum Color {
    Red,
    Green,
    Custom(u8, u8, u8),
    Named { label: String },
}

pub const LIMIT: i32 = 10;

/// Returns the larger of two values.
pub fn largest<T>(a: T, b: T) -> T {
    if a > b { a } else { b }
}

pub fn apply(f: |i32| -> i32, x: i32) -> i32 {
    f(x)
}
```

### `geo/ebe.toml`

```toml
[package]
name = "geo"
version = "0.1.0"
```

### `geo/src/geo.ebe`

```ebe
/// A point of the dependency.
pub struct GeoPoint {
    pub x: f64,
    pub y: f64,
}

impl GeoPoint {
    pub fn new(x: f64, y: f64) -> GeoPoint {
        GeoPoint { x, y }
    }

    /// Distance from the origin, squared.
    pub fn norm2(&self) -> f64 {
        self.x * self.x + self.y * self.y
    }
}

pub fn origin() -> GeoPoint {
    GeoPoint::new(0.0, 0.0)
}
```

### Generator of `huge/src/main.ebe` (run in `lsp/`, with `huge/ebe.toml` = `[package]`, `name = "huge"`, `version = "0.1.0"`)

```python
out=["struct Acc {\n    total: i64,\n    name: String,\n}\n\nimpl Acc {\n    fn add(&mut self, by: i64) -> i64 {\n        self.total += by;\n        self.total\n    }\n}\n"]
n=2500
for i in range(n):
    out.append(f"""
/// Step {i}.
fn step_{i}(acc: &mut Acc, input: i64) -> i64 {{
    let doubled = input * 2 + {i};
    let mut local = Vec::new();
    local.push(doubled);
    local.push(acc.add(doubled));
    {"step_%d(acc, doubled)" % (i-1) if i else "doubled"} + local.len() as i64
}}
""")
out.append(f"\nfn main() {{\n    let mut acc = Acc {{ total: 0, name: String::from(\"a\") }};\n    println(\"{{}}\", step_{n-1}(&mut acc, 1));\n    println(\"{{}}\", acc.name);\n}}\n")
open("huge/src/main.ebe","w").write("".join(out))
```

### `lspc.py` (the client; `EBE` and `CACHE` at the top name the compiler and the review's cache directory)

```python
"""Minimal stdio LSP client (stdlib only)."""
import json, os, subprocess, threading, time, queue, sys
from urllib.parse import quote, unquote

EBE = "<repo>/target/debug/ebe"
CACHE = "<work dir>/cache"

def uri(path): return "file://" + quote(os.path.realpath(path))
def unuri(u): return unquote(u[len("file://"):])

class Client:
    def __init__(self, root, args=(), caps=None, init_opts=None, env=None):
        self.root = os.path.realpath(root)
        e = dict(os.environ); e["EBE_CACHE_DIR"] = CACHE
        if env: e.update(env)
        self.t0 = time.time()
        self.p = subprocess.Popen([EBE, "lsp", *args], cwd=self.root, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=e)
        self.id = 0; self.resp = {}; self.cv = threading.Condition()
        self.notes = []  # (time, method, params)
        self.diags = {}  # path -> (time, version, diagnostics)
        self.diag_log = []
        self.server_requests = []
        self.texts = {}; self.versions = {}
        self.stderr = []
        threading.Thread(target=self._read, daemon=True).start()
        threading.Thread(target=self._err, daemon=True).start()
        caps = caps if caps is not None else {
            "textDocument": {"semanticTokens": {"requests": {"full": True}, "tokenTypes": [], "tokenModifiers": [], "formats": ["relative"]}, "rename": {"prepareSupport": True},
                             "completion": {"completionItem": {"snippetSupport": True}},
                             "publishDiagnostics": {"relatedInformation": True, "versionSupport": True}},
            "workspace": {"workspaceEdit": {"documentChanges": True}}}
        self.init = self.request("initialize", {"processId": os.getpid(), "rootUri": uri(self.root),
            "capabilities": caps, "clientInfo": {"name": "probe", "version": "1"},
            "initializationOptions": init_opts}, timeout=60)
        self.notify("initialized", {})

    def _err(self):
        for line in self.p.stderr: self.stderr.append(line.decode(errors="replace"))

    def _read(self):
        f = self.p.stdout
        while True:
            n = None
            while True:
                line = f.readline()
                if not line: 
                    with self.cv: self.dead = True; self.cv.notify_all()
                    return
                line = line.strip()
                if not line: break
                if line.lower().startswith(b"content-length:"): n = int(line.split(b":")[1])
            body = f.read(n)
            m = json.loads(body)
            now = time.time()
            with self.cv:
                if "method" in m and "id" in m:
                    self.server_requests.append(m)
                    self._send({"jsonrpc": "2.0", "id": m["id"], "result": None})
                elif "method" in m:
                    self.notes.append((now, m["method"], m.get("params")))
                    if m["method"] == "textDocument/publishDiagnostics":
                        pth = unuri(m["params"]["uri"])
                        self.diags[pth] = (now, m["params"].get("version"), m["params"]["diagnostics"])
                        self.diag_log.append((now, pth, m["params"].get("version"), m["params"]["diagnostics"]))
                else:
                    self.resp[m["id"]] = (now, m)
                self.cv.notify_all()

    dead = False
    def _send(self, m):
        b = json.dumps(m).encode()
        self.p.stdin.write(b"Content-Length: %d\r\n\r\n" % len(b) + b); self.p.stdin.flush()

    def notify(self, method, params):
        m = {"jsonrpc": "2.0", "method": method}
        if params is not None: m["params"] = params
        self._send(m)

    def send(self, method, params):
        self.id += 1
        m = {"jsonrpc": "2.0", "id": self.id, "method": method}
        if params is not None: m["params"] = params
        self._send(m)
        return self.id

    def wait(self, i, timeout=20):
        end = time.time() + timeout
        with self.cv:
            while i not in self.resp:
                left = end - time.time()
                if left <= 0 or self.dead: return ("TIMEOUT" if not self.dead else "DEAD")
                self.cv.wait(left)
            return self.resp[i][1]

    def request(self, method, params, timeout=20, raw=False):
        t = time.time(); i = self.send(method, params); m = self.wait(i, timeout)
        self.last_ms = (time.time() - t) * 1000
        if raw or isinstance(m, str): return m
        if "error" in m: return {"__error__": m["error"]}
        return m.get("result")

    # documents
    def path(self, rel): return os.path.join(self.root, rel) if not os.path.isabs(rel) else rel
    def open(self, rel, text=None):
        p = self.path(rel)
        if text is None: text = open(p, encoding="utf-8", newline="").read()
        self.texts[p] = text; self.versions[p] = 1
        self.notify("textDocument/didOpen", {"textDocument": {"uri": uri(p), "languageId": "ebe", "version": 1, "text": text}})
    def change(self, rel, text):
        p = self.path(rel); self.versions[p] += 1; self.texts[p] = text
        self.notify("textDocument/didChange", {"textDocument": {"uri": uri(p), "version": self.versions[p]}, "contentChanges": [{"text": text}]})
    def save(self, rel):
        p = self.path(rel); self.notify("textDocument/didSave", {"textDocument": {"uri": uri(p)}})
    def close(self, rel):
        p = self.path(rel); self.notify("textDocument/didClose", {"textDocument": {"uri": uri(p)}})
    def text(self, rel):
        p = self.path(rel)
        return self.texts[p] if p in self.texts else open(p, encoding="utf-8", newline="").read()

    def pos(self, rel, needle, occ=1, off=0):
        """Position (UTF-16) of needle's occ-th occurrence + off chars."""
        t = self.text(rel); i = -1
        for _ in range(occ):
            i = t.index(needle, i + 1)
        i += off if off >= 0 else len(needle) + off + 1
        line = t.count("\n", 0, i); col0 = t.rfind("\n", 0, i) + 1
        return {"line": line, "character": len(t[col0:i].encode("utf-16-le")) // 2}

    def tdp(self, rel, needle, occ=1, off=0):
        return {"textDocument": {"uri": uri(self.path(rel))}, "position": self.pos(rel, needle, occ, off)}

    def wait_diags(self, rel=None, since=None, timeout=20, quiet=0.6):
        """Wait until a diagnostics notification newer than `since` arrives (for rel if given), then until quiet."""
        since = since or time.time(); end = time.time() + timeout
        p = os.path.realpath(self.path(rel)) if rel else None
        while time.time() < end:
            with self.cv:
                hits = [d for d in self.diag_log if d[0] >= since and (p is None or d[1] == p)]
            if hits and time.time() - self.diag_log[-1][0] > quiet: return hits[-1]
            time.sleep(0.02)
        return None

    def settle(self, quiet=1.0, timeout=30):
        end = time.time() + timeout
        while time.time() < end:
            last = self.notes[-1][0] if self.notes else self.t0
            if time.time() - last > quiet: return
            time.sleep(0.05)

    def stop(self):
        r = self.request("shutdown", None, timeout=10)
        self.notify("exit", None)
        try: code = self.p.wait(10)
        except Exception: code = "NOEXIT"; self.p.kill()
        return r, code

def loc(l, root=None):
    if l is None: return None
    if isinstance(l, list): return [loc(x, root) for x in l]
    u = l.get("uri") or l.get("targetUri"); r = l.get("range") or l.get("targetSelectionRange")
    p = unuri(u)
    if root and p.startswith(root): p = os.path.relpath(p, root)
    return "%s:%d:%d-%d:%d" % (p, r["start"]["line"] + 1, r["start"]["character"] + 1, r["end"]["line"] + 1, r["end"]["character"] + 1)

def fmt_diag(d):
    r = d["range"]
    return "%d:%d-%d:%d sev%s [%s] %s%s%s" % (r["start"]["line"]+1, r["start"]["character"]+1, r["end"]["line"]+1, r["end"]["character"]+1,
        d.get("severity"), d.get("code"), d["message"], " tags=%s" % d["tags"] if d.get("tags") else "",
        " related=%d" % len(d["relatedInformation"]) if d.get("relatedInformation") else "")
```

### `r_compl1.py`

```python
# Completion after `.` on Box<T>, Box<dyn Trait>, &dyn Trait and a bounded type parameter.
from lspc import *
c = Client("compl1"); M="src/main.ebe"; base=open(c.path(M)).read(); c.open(M); c.wait_diags(timeout=3)
def comp(label, anchor, insert):
    i = base.index(anchor); text = base[:i] + insert + "\n" + base[i:]; off = i + len(insert)
    c.change(M, text); line = text.count("\n",0,off); col = off-(text.rfind("\n",0,off)+1)
    r = c.request("textDocument/completion", {"textDocument":{"uri":uri(c.path(M))},"position":{"line":line,"character":col}}) or []
    labels=[x["label"] for x in r]
    print("%-28s `%s` -> %d items; area:%s r:%s; first: %s" % (label, insert.strip(), len(labels), "area" in labels, "r" in labels, labels[:6]))
A='    println("{} {}", boxed.area(), boxed.r);'
comp("plain value (control)", A, "    circle.")
comp("Box<Circle>", A, "    boxed.")
comp("Box<dyn Shape>", A, "    object.")
comp("&dyn Shape", A, "    borrowed.")
comp("T: Shape", "    v.area()", "    v.")
comp("struct literal fields", A, "    let c2 = Circle { ")
comp("use core::", "trait Shape", "use core::")
comp("use (top level)", "trait Shape", "use ")
print(c.stop())
```
