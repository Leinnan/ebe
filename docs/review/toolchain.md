# Compiler, CLI and toolchain

Part of the technical review of Ebe at commit 57414ae; see [README.md](README.md) for the method, the verdict scale and the index of all findings. Directory names such as `tool/swap` are the reviewer's temporary probe projects; they are not kept, and every finding carries the sources it needs.

Reviewed commit: `main` at 57414ae (`ebe --version` prints `57414ae6cd51`). Work started on
30e6f6f; every finding below was re-run with the 57414ae binaries after a `daemon stop`.
Compilers: the Cranelift-only debug build and the LLVM-enabled debug build, on macOS arm64.
Probe projects are under `tool/` (the reviewer's work directory); paths such as
`tool/swap/app` are relative to that directory.

How things were checked, in short: each subcommand and flag was taken from
`crates/ebe/src/main.rs` (clap definitions) and `--help`, then used on synthetic projects.
Incremental correctness was tested with a script (`tool/cmp.sh`) that runs the project
through the warm daemon, then copies the sources to an empty directory, builds them with an
empty machine-wide cache and compares output and exit status.

## Inventory and verdicts

| Feature | Verdict | Checked | Findings | One-line note |
|---|---|---|---|---|
| `ebe new` / `ebe init` (`--lib`, `--template`, `--template-path`, `--template-git` with `--branch/--tag/--rev/--dir`, `--name`) | Solid | ran | none | All flags work against a local bare repository; bad names, existing directory, missing branch are refused cleanly. Reserved words (`fn`, `core`) are accepted as project names and still build. |
| `ebe add` (path, git `--tag/--branch/--rev/--dir`, `--vendor`, `--name`) | Usable, with gaps | ran | TOOL-007 | Writes `ebe.toml` and `ebe.lock` correctly, failed adds leave both untouched. No `ebe remove`; a dependency cannot be renamed, so two packages of one name cannot be used together. |
| `ebe update`, `ebe fetch`, `ebe.lock`, `--offline`, `--locked` | Usable, with gaps | ran | TOOL-007 | Pins hold when the branch moves, `update` moves them, `--locked`/`--offline` fail as documented. A modified checkout in the git cache is not noticed. |
| `ebe tree` | Usable, with gaps | ran | TOOL-006 | Correct tree with `(*)` repeats; exits 0 when it printed errors. |
| Path dependencies (non-transitive, cycles, diamond, missing path, duplicate names) | Usable, with gaps | ran | TOOL-001, TOOL-006 | Resolution and diagnostics are right in substance; a symlinked dependency directory gives stale builds. |
| `{ vendor = true }` resolution, `EBE_VENDOR` | Solid | ran | none | `zstd` built from C (26 files, 2 s) and ran; a wrong `EBE_VENDOR` is an error; nothing was written into the repository's `vendor/`. Only one small package was built. |
| `[features]`, `--features`, `--no-default-features`, `#[cfg(feature)]` | Solid | ran | TOOL-008 | Each selection gives the right program, also after switching back and forth; an undeclared feature is an error. |
| `[bin]`, `--bin` | Solid | ran | none | Two programs built and run; unknown name lists the programs. |
| Examples: `--example`, `--examples`, `// Output:` checked by `ebe test` | Solid | ran | none | Single-file and directory examples with their own packages; a wrong `// Output:` fails the test run. |
| `[profile.*]`: `opt`, `debug_assertions`, `bounds_checks`, `inherits`, `package.*`; `--release`, `--profile` | Usable, with gaps | ran | TOOL-005 | `debug_assertions` and `bounds_checks` verifiably change the program; unknown keys and unknown profiles are errors. `cpu` and `lto` keys exist but are not documented. `opt` on Cranelift has no measurable effect (documented). |
| `--backend llvm`, `--lto`, `--target-cpu` | Usable, with gaps | ran | TOOL-005 | LLVM dev/release/LTO/native builds all run correctly; `--lto` with Cranelift is silently dropped; `--target-cpu generic` cannot undo a profile's `cpu = "native"`. |
| `--timings`, `EBE_TIMING_DETAILS=1` | Solid | ran | none | Stage table and the new detail rows appear; numbers add up to the wall time observed. |
| `--format json` (`check`, `build`, `test`, `doctor`) | Solid | ran | none | Every line parsed as JSON; diagnostics carry code, file, span; a manifest that does not parse is reported as a JSON diagnostic too. |
| `[metadata]` and `ebe bundle` (macOS) | Solid | ran | none | `.app` per program, valid `Info.plist`, `.icns` from the PNG, resources copied, ad-hoc signature verifies. Two programs share one bundle identifier unless each sets its own. Linux/Windows/iOS/Android bundles Unverified. |
| `[native]` C sources, headers, defines, new `[native.source_cflags]` | Solid | ran | none | Archive rebuilt on header, define, source and per-file flag changes; an unknown `source_cflags` key is an error. |
| `[lib] kind = "dynamic"`, `[dev-dependencies]` | Solid | ran | none | `.dylib` exports the `#[export]` function and links from C; a dev-dependency is usable from tests and refused in `src/`. |
| Package groups (`mod.ebe`), new on main | Solid | ran | none | Adding and removing `mod.ebe` changes package boundaries consistently between warm and clean builds. |
| Incremental builds: daemon + redb stage cache | Usable, with gaps | ran | TOOL-001 | 30+ kinds of edit matched a clean build (bodies, signatures, layouts, consts, generics, trait impls, rename/delete/add, manifest, features, profiles, backends, `include_str`, mtime-preserving edits, reverts). One stale case: symlinked path dependency. |
| Robustness: concurrent builds, edit during build, `kill -9` mid-build, corrupted `.ebe/` | Solid | ran | none | 15 double builds, 21 edit-during-build rounds, 16 kills mid-build, garbage in `cache.redb`, objects and the executable: always the right program afterwards, no panic in any daemon log. |
| Machine-wide cache, `ebe cache stats|dir|clean|trim`, `EBE_CACHE_SIZE`, `EBE_SHARED_CACHE=0` | Usable, with gaps | ran | TOOL-002 | Trim and clean work; the extracted core library in the cache is trusted without any check and survives `cache clean`. An unparsable `EBE_CACHE_SIZE` silently means 10 GiB. |
| Daemon lifecycle: `daemon start|stop|status`, idle exit, stale socket | Solid | ran | TOOL-008 | Idle exit honoured (`EBE_DAEMON_IDLE_SECS=3`), a killed daemon is replaced transparently, garbage sent to the socket is ignored. |
| Daemon/client protocol | Solid | ran (fuzzed lightly), read code | none | Garbage, huge length prefixes and LSP-looking input did not crash or hang the daemon. |
| `ebe clean` | Solid | ran | none | Stops the daemons and removes `.ebe/`; a second call says there is nothing to remove. |
| `ebe test`: filters, `--exact`, `--skip`, subtests, `--show-output`, `panics=`, `ignore`, leaks, `golden`/`--update`, `--timeout`, `-j`, `--list`, `--no-run`, exit codes, signals | Solid | ran | none | Every documented behaviour held, including a segfaulting test, a hanging test, `process::exit(3)` and 1501 tests in 1.1 s. |
| `ebe test --coverage` (lcov) | Usable, with gaps | ran | TOOL-011 | Function hit counts and the main picture are right; which lines count as code is inconsistent. |
| Doc-comment examples as tests (`--doc`, `// =>`, `// Output:`, `should_panic`, `no_run`, `ignore`) | Solid | ran | none | All variants behave as documented; failures point at the doc comment line. |
| `ebe test --core` | Solid | ran | none | Passes, in about 1.3 s. |
| `ebe fmt` (`--check`, `--stdin`, `-`, paths) | Usable, with gaps | ran | TOOL-003, TOOL-009 | Deterministic re-indenter and spacing normaliser, lossless on 928 files / 304k lines. Not idempotent on one-line nested blocks; does not wrap or join lines. |
| `ebe doc` HTML, search index, `--deps`, `--core`, `--format json|markdown`, `--out`, `--deny-warnings` | Solid | ran | TOOL-012 | Pages for packages, generics, traits and implementors are correct; private items stay out; HTML in comments is escaped; JSON parses. |
| `ebe doc show` | Usable, with gaps | ran | TOOL-012 | Works for core and unqualified project items; the project's own name as a prefix is not accepted. |
| `ebe doc --serve` | Solid | ran | none | Serves, regenerates on reload, 404 for unknown and `..` paths, stops on SIGTERM. |
| `ebe watch` (restart, `core::hot::keep`) | Solid | ran | none | Restart, "did not change", failed build keeps the old program, state carried over a struct change: all as documented. |
| `ebe watch --hot` | Solid | ran | none | Body edits patched in place (also six edits 150 ms apart), signature and layout changes fall back to a restart with the reason, no crash. macOS only. |
| `ebe doctor` | Solid | ran | none | Lists tools and the vendor source; JSON form parses. |
| `ebe completions` | Solid | ran | none | bash and zsh scripts pass `-n` and register `_ebe`; fish, elvish, powershell only generated. |
| Debug information (lldb), both back ends | Usable, with gaps | ran | none | Breakpoints by file:line, `bt`, ints, floats, bools, structs, arrays work on Cranelift and LLVM. `Vec` shows pointer/len/cap only, enums show tag plus every variant, function names are mangled. The docs describe exactly this. |
| Error experience: missing/broken `ebe.toml`, unknown flags, non-UTF-8, empty file, 100k-line file, deep nesting | Usable, with gaps | ran | TOOL-004, TOOL-006, TOOL-010 | No crash anywhere. Unknown sections and `[package]` keys are silently accepted; manifest errors point at line 1. |
| Compile speed and `docs/benchmarks.md` | Usable, with gaps | ran (order of magnitude) | none | `interp` (1.8k lines): 0.3 s cold, about 40 ms after an edit, with a debug build of the compiler: consistent with the published table. cargo side and all other rows Unverified. |
| `--target wasm32-emscripten` | Usable, with gaps | ran (hello only) | none | Good error without the SDK; with it, `hello` built and printed under node. Anything larger Unverified. |
| `--target ios`, `ios-sim`, `android`, `--device`, `--export-project` | Unverified | not run | none | No simulators or devices allowed. `ebe check --target ios` runs without the SDK, as documented. |
| Linux and Windows behaviour of everything above | Unverified | not run | none | No such machine. |
| `crates/xtask`, `packaging/install.sh`, `install.ps1`, `docs/distribution.md` | Unverified | read code only | none | `install.sh` passes `sh -n` and does compare against `SHA256SUMS`; nothing was downloaded or installed. |
| `[native.cargo]` (Rust libraries), `pkg-config` libraries | Unverified | not run | none | Would build large vendored crates. |

## Assessments

### Project creation and templates
`new` and `init` do what the help says, including git templates by branch, tag and commit
from a local bare repository, and refuse conflicting flag combinations at the argument
parser. A new project also gets `.gitignore` and `AGENTS.md`. `ebe build` in a `--lib`
project fails with "no `main` function found", which is surprising right after `ebe new
--lib` (only `ebe test` and `ebe check` are meaningful there).

### Dependencies
Path, git and vendor dependencies are real: the lock file pins a commit, survives the
branch moving, and `update`, `--locked` and `--offline` behave as CI needs. What is missing
compared with cargo: no `remove`, no renaming of a dependency (`alias = { path = .. }` is
an error by design), so two packages with the same name can never be used in one project.
Manifest problems are reported, but always at `ebe.toml:1:1` (TOOL-006).

### Incremental compilation and the daemon
This is the strongest part of the toolchain. I tried hard to get a stale or wrong binary
and found exactly one way (TOOL-001, a symlinked dependency directory). Everything else,
including same-size same-mtime edits, deleting `.ebe/` under a running daemon, random bytes
in `cache.redb`, junk in object archives and `kill -9` during a build, ended with the same
program a clean build gives, and no daemon log contained a panic. Rebuild times are what the
README says: about 0.3 s for a 100k-line project from nothing, a few milliseconds for an
unchanged build. A single 100k-line file is one compilation unit, so a one-line edit in it
costs 1.1 s.

One process detail a user will notice: there is one daemon per compiler build, target and
feature selection, each idle for 15 minutes; five were alive for one small project after
normal use (TOOL-008). The README's "one daemon per workspace" is a simplification;
`docs/daemon-and-architecture.md` says it correctly.

### Machine-wide cache
Sharing works and `trim` respects `EBE_CACHE_SIZE`. The weak point is the copy of the core
library's sources that each compiler writes into the cache: it is ordinary writable files
that editors open through go-to-definition, it is trusted for ever once `.ready` exists, and
neither `ebe clean` nor `ebe cache clean` restores it (TOOL-002). During this review that
directory was damaged once by accident and every project on the machine stopped building
until the files were restored by hand.

### Tests
`ebe test` is complete and trustworthy: process isolation, timeouts, signals, leak
detection, subtests, golden files, JSON events, doc examples and package examples all
behave as `docs/language/tests-and-docs.md` says, and exit codes are right (0 only when
everything passed; a filter that matches nothing is 0, as with cargo). Coverage is usable
for "which functions and branches never ran"; the per-line figures have small
inconsistencies (TOOL-011).

### Formatter
`ebe fmt` is honest about being modest in `docs/language/formatting-and-limits.md`, less so
in the README's "Opinionated source formatter". It fixes indentation and spacing, puts
statements on their own lines and opens multi-statement blocks. It does not wrap long
lines (a 330-column signature stays), does not join or split match arms or `else` blocks
the author left on one line, keeps a stray `;` as a statement, and keeps the author's
blank lines and line breaks. On the corpus (core, examples, tests/lang, benchmarks, vendor:
928 files) with all indentation stripped it restored every file except for the contents of
multi-line string literals that my stripping had changed, and a second run changed nothing.
The defect is idempotence on nested one-line blocks (TOOL-003).

### Documentation generator
The HTML is good enough to publish: declarations with bounds, private fields elided,
implementors on trait pages, a search index, escaped HTML, examples coloured. Markdown and
JSON outputs are complete for the same project and `doc show` is a useful terminal lookup.
Broken intra-doc links are warnings, or errors with `--deny-warnings`, but the warning
does not say where the link is (TOOL-012).

### Watch and hot reload
Both modes did everything the guide promises in scripted sessions: restart with kept state,
no restart for a comment, the old program kept on a compile error, in-place patches for body
edits and added functions, and a restart with a stated reason for signature and layout
changes. I saw no crash and no lost update over about 20 edits. Only macOS was tried, with
a single-threaded loop program.

### Debugging
`lldb` stops at lines and shows locals from both back ends, including in a release LLVM
build (with fewer variables). For collections the user reads raw fields: a `Vec` is
`ptr/len/cap`, a `String` shows bytes past its length, an enum shows its tag number and all
variants' payloads. There are no lldb type summaries shipped. Frames are named
`_E2645759278_559308_helper`, not `helper`.

### Error experience
Nothing crashed: broken TOML, an empty manifest, a non-UTF-8 file, an empty file, 200,000
open parentheses and a 3,000-term sum all give one-line errors (the 512-level nesting limit
is documented). The gaps are in the manifest: unknown sections are ignored (TOOL-004) and
errors do not point at their line (TOOL-006).

### Benchmarks document
Only the Ebe side of one row was sanity-checked, to the order of magnitude and with a
debug build of the compiler: `interp` built from nothing in about 0.3 s (table: 186 ms),
after an edit in about 40 ms net of timer overhead (table: 37 ms), unchanged in under
10 ms net. All cargo numbers, the generated projects, the running-speed section and the
other machines' results are unverified.

## Findings

### TOOL-001: Retargeting a symlinked path dependency leaves a stale program until `ebe.toml` changes or `ebe clean`

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes. Test `a_symbolic_link_to_a_dependency_that_names_another_directory_is_followed` passes.
- Severity: high (a successful build of the wrong sources, which would be critical; rated high because the trigger, retargeting a symbolic link, is narrow)
- Kind: bug
- Feature: Incremental builds: daemon + redb stage cache; Path dependencies
- Checked: ran

**Evidence**

Two versions of a package `lib` and an application that reaches one of them through a
symbolic link:

`swap/v1/ebe.toml` and `swap/v2/ebe.toml`:
```toml
[package]
name = "lib"
version = "0.1.0"
```
`swap/v1/src/lib.ebe`:
```ebe
pub struct S {
    pub a: i32,
}

pub fn make() -> S {
    S { a: 1 }
}

pub fn show(s: &S) -> String {
    format("v1 {}", s.a)
}
```
`swap/v2/src/lib.ebe`:
```ebe
pub struct S {
    pub pad: i64,
    pub a: i32,
}

pub fn make() -> S {
    S { pad: 0, a: 2 }
}

pub fn show(s: &S) -> String {
    format("v2 {} {}", s.pad, s.a)
}
```
`swap/app/ebe.toml`:
```toml
[package]
name = "app"
version = "0.1.0"

[dependencies]
lib = { path = "../cur" }
```
`swap/app/src/main.ebe`:
```ebe
use lib;

fn main() {
    let s = lib::make();
    println("{} size {}", lib::show(&s), size_of::<lib::S>());
}
```
Commands (Cranelift build, default options):
```text
$ cd swap && ln -s v1 cur && cd app
$ ebe clean; ebe run
v1 1 size 4
$ (cd .. && rm cur && ln -s v2 cur)
$ sleep 1; ebe run
v1 1 size 4            <- stale: cur now points at v2
$ ebe check
No errors found.
$ ebe build --timings   (trimmed)
stage counts: checked=0 objects=0 instances=0
$ ebe daemon stop; ebe run      (after pointing cur back at v1 with a fresh daemon)
v2 0 2 size 16         <- stale the other way round
$ ebe clean; ebe run
v1 1 size 4
```
`touch ebe.toml` or `ebe clean` makes the next build correct; `ebe daemon stop` alone does
not always. The same swap done by editing the `path` in `ebe.toml`, or by replacing the
directory itself (`mv v1 v1.bak; cp -Rp v2 v1`), is picked up correctly, and so is a
symlinked package directory inside `src/`. Cause is a guess:
`crates/ebe-engine/src/workspace.rs:748` canonicalises the dependency directory when the
workspace is loaded, and later scans stamp the files under that resolved path, so nothing
re-resolves the link; the persisted memo of the last build then matches as well.

**Expected**
The build after the link changes compiles the sources the link now names, as a clean build
does.

**Suggested direction**
Record, for every dependency, the path as written together with what it resolved to, and
re-resolve on each scan (a `readlink`/`canonicalize` per dependency is cheap); a different
target reloads the workspace as a manifest change does. Include the resolved roots in the
build memo's fingerprint.

**Acceptance criteria**
- The command sequence above prints `v2 0 2 size 16` right after the link is retargeted,
  with a warm daemon and with a restarted one.
- A test in `crates/ebe-engine/tests/dependencies.rs` retargets a symlinked dependency
  between two builds and compares with a clean build.
- `ebe check` and the language server see the new target too.

**Size**: S
**Related**: none

### TOOL-002: The core library extracted into the machine-wide cache is never verified; an edit there changes every project and `ebe clean` / `ebe cache clean` do not undo it

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes. A scratch cache directory was used.
- Severity: high
- Kind: bug
- Feature: Machine-wide cache
- Checked: ran

**Evidence**

`corecache/src/main.ebe` (project made with `ebe new corecache`):
```ebe
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    v.push(2);
    println("len {}", v.len());
}
```
The compiler writes its embedded core library to
`$EBE_CACHE_DIR/v1/compiler-<build id>/core/` as ordinary writable files (mode 644). This is
where an editor lands on go-to-definition into `core`. Change one line there, as a stray
edit in the editor would:
```text
$ export EBE_CACHE_DIR=<private cache dir>
$ ebe run
len 2
$ sed -i '' '28s/self.len/self.len + 40/' $EBE_CACHE_DIR/v1/compiler-0.1.0-d472d51ef4701c65/core/vec.ebe
      (line 28 is the body of `pub fn len(&self) -> usize`)
$ ebe daemon stop; ebe run
len 42
$ ebe clean; ebe run
len 42
$ ebe cache clean; ebe run
Removed what <private cache dir> held
len 42
$ cd ../corecache2 && ebe run        (another project, same source)
len 42
$ ebe check
No errors found.
$ rm $EBE_CACHE_DIR/v1/compiler-0.1.0-d472d51ef4701c65/core/.ready; ebe daemon stop; ebe run
len 2
```
(The `len 42` runs also print garbage at exit, because the vector is dropped with the wrong
length.) Removing the `.ready` file by hand is the only thing that repairs it. Cause:
`crates/ebe-engine/src/workspace.rs:1080-1084`, `materialise_core` returns at once when
`core/.ready` exists, and `crates/ebe-cache/src/shared.rs` (`is_core_copy`, used by
`list_files`) keeps the directory out of `cache clean` and `trim`. With truncated or
garbage files instead of a plausible edit, every project of that compiler on the machine
fails with parse errors in `core/*.ebe` and the same three commands do not help.

**Expected**
A compiler never builds a core library other than the one embedded in it without being
asked to; at the least `ebe cache clean` and `ebe clean` bring back a working state.

**Suggested direction**
Compile `core` from the embedded bytes (use the files on disk only as the path debuggers
and editors show), or keep a hash of the embedded tree in `.ready` and compare file sizes
and mtimes (or contents) at daemon start, rewriting what differs. Write the files read-only.
Make `ebe cache clean` remove the core copies of compilers with no running daemon, or
re-extract on the next start.

**Acceptance criteria**
- After the `sed` above, the next `ebe run` with a new daemon prints `len 2` (the file is
  restored or ignored), or fails with a message naming the modified core file and the
  command that repairs it.
- `ebe cache clean` followed by a build always yields the embedded core library.
- Extracted core files are not writable by default.
- A test in `crates/ebe/tests/shared_cache.rs` modifies an extracted core file and checks
  the next build.

**Size**: M
**Related**: none

### TOOL-003: `ebe fmt` is not idempotent on nested one-line blocks; `ebe fmt --check` fails right after `ebe fmt`

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: medium
- Kind: bug
- Feature: `ebe fmt`
- Checked: ran

**Evidence**

`idem.ebe`:
```ebe
fn main() {
    for i in 0..3 { if i == 1 { continue; } }
}
```
```text
$ ebe fmt idem.ebe
formatted idem.ebe
$ cat idem.ebe
fn main() {
    for i in 0..3 { if i == 1 {
        continue;
    } }
}
$ ebe fmt --check idem.ebe; echo $?
would reformat idem.ebe
1
$ ebe fmt idem.ebe; cat idem.ebe
formatted idem.ebe
fn main() {
    for i in 0..3 {
        if i == 1 {
            continue;
        }
    }
}
$ ebe fmt --check idem.ebe; echo $?
0
```
The first pass opens only the innermost block that holds a statement; the outer block is
judged before its child grew to several lines. The same happens with `match q { 1 => a(),
2 => { b(); }, _ => {} }`. Cause not located (`crates/ebe-fmt/src/lib.rs`); the description
is from the output.

**Expected**
One run reaches the fixed point: `ebe fmt` followed by `ebe fmt --check` always exits 0. A
project formatted by an editor on save should pass `ebe fmt --check` in CI.

**Suggested direction**
Decide whether a block is multi-line from its formatted children (bottom-up), not from the
source text; add a test that formats every fixture twice and compares, and a property test
over the corpus with whitespace collapsed.

**Acceptance criteria**
- For the file above, one `ebe fmt` gives the second output and `--check` then exits 0.
- A formatter test asserts `fmt(fmt(x)) == fmt(x)` for nested one-line `for`/`if`/`match`
  blocks at depth 2 and 3.

**Size**: S
**Related**: TOOL-009

### TOOL-004: Unknown sections and unknown `[package]` keys in `ebe.toml` are silently ignored

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes. Test `unknown_tables_and_package_keys_are_errors` passes.
- Severity: medium
- Kind: usability
- Feature: Error experience
- Checked: ran

**Evidence**

`errs/ebe.toml` (project made with `ebe new errs`, default `src/main.ebe`):
```toml
[package]
name = "errs"
version = "banana"
edition = "2024"
authors = ["x"]

[dependecies]
incdep = { path = "../incdep" }

[feature]
x = []

[natve]
sources = ["a.c"]

[wibble]
x = 1
```
```text
$ ebe build; echo $?
Built .ebe/build/errs
0
```
A misspelt `[dependecies]`, `[feature]` or `[natve]` is dropped without a word; the user
then gets "unknown package" or an unresolved C symbol far from the cause. By contrast
unknown keys inside `[profile.*]`, `[example.*]` and `[native]` are errors. Cause:
`crates/ebe-engine/src/workspace.rs:20` (`Manifest`) and `:173` (`PackageSection`) have no
`#[serde(deny_unknown_fields)]`, unlike the structs at lines 61, 79, 92 and 187. `version`
is not validated either.

**Expected**
An unknown top-level table or `[package]` key is an error (or at least a warning) that
names it and suggests the closest known name.

**Suggested direction**
Deny unknown fields on `Manifest` and `PackageSection`, with a "did you mean" as profiles
already have. If forward compatibility matters, make it a warning. Validate `version`.

**Acceptance criteria**
- `[dependecies]` in `ebe.toml` produces a diagnostic naming `dependecies` and suggesting
  `dependencies`, at its line.
- An unknown key in `[package]` is reported.
- Existing manifests in `examples/`, `vendor/` and `tests/` still load.

**Size**: S
**Related**: TOOL-006

### TOOL-005: `--lto` is silently dropped with Cranelift, `--target-cpu generic` cannot override a profile, and the profile keys `cpu` and `lto` are undocumented

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes. Both back ends were run.
- Severity: low
- Kind: bug
- Feature: `--backend llvm`, `--lto`, `--target-cpu`; `[profile.*]`
- Checked: ran

**Evidence**

Any project, Cranelift-only compiler:
```text
$ ebe build --lto; echo $?
Built .ebe/build/inc
0
```
No LTO happens (`crates/ebe-engine/src/build.rs:793`: `if options.hot || options.backend
!= Llvm { options.lto = None }`) and nothing says so; `--backend llvm` on the same binary is
a proper error.

Second part, LLVM-enabled compiler, `prof/ebe.toml` with
```toml
[profile.release]
cpu = "native"
lto = true
```
```text
$ ebe build --release --backend llvm --target-cpu generic
Built .ebe/build-variants/release+native+lto/llvm/prof
$ ebe build --release --backend llvm
Built .ebe/build-variants/release+native+lto/llvm/prof
```
The explicit `--target-cpu generic` is treated as "not given"
(`crates/ebe-engine/src/build.rs:782`: the profile's value is taken whenever the option
equals `Generic`), so a portable build cannot be requested from the command line, and there
is no flag to turn a profile's `lto` off. The keys `cpu` and `lto` are accepted in
`[profile.*]` (the unknown-key error lists them) but the table in
`docs/packages-and-native.md` ("Profiles") documents only `opt`, `debug_assertions`,
`bounds_checks` and `inherits`.

**Expected**
A flag that cannot take effect is an error or a warning; a flag given on the command line
wins over the profile; every accepted profile key is documented.

**Suggested direction**
Make the CLI option `Option<TargetCpu>` end to end; warn (or fail) for `--lto` and
`--target-cpu` without the LLVM back end; add the two keys to the profile table.

**Acceptance criteria**
- `ebe build --lto` without `--backend llvm` prints a warning or fails.
- With `cpu = "native"` in the profile, `--target-cpu generic` builds into the `release`
  (not `release+native`) variant directory.
- `docs/packages-and-native.md` lists `cpu` and `lto`.

**Size**: S
**Related**: none

### TOOL-006: Manifest and dependency errors point at `ebe.toml:1:1`, cascade, and `ebe tree` exits 0 after printing errors

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes. Test `a_missing_dependency_is_one_error_at_its_entry` passes.
- Severity: low
- Kind: usability
- Feature: Error experience; `ebe tree`; Path dependencies
- Checked: ran

**Evidence**

`cyc/app/ebe.toml` (the packages `a`, `b`, `c` exist beside it; `gone` does not):
```toml
[package]
name = "app"
version = "0.1.0"

[dependencies]
a = { path = "../a" }
c = { path = "../c" }
gone = { path = "../gone" }
```
```text
$ ebe build
error: dependency `gone`: directory `../gone` does not exist
 --> ebe.toml:1:1
  |
1 | [package]
  | ^

error: `gone/default`: `gone` is not a dependency
 --> ebe.toml:1:1
  |
1 | [package]
  | ^

error: build failed with 2 errors
$ ebe tree; echo "tree rc=$?"
app
├── a ../a
│   └── b ../b
├── c ../c
│   └── a ../a (*)
└── gone ../gone
error in <work>/cyc/app/ebe.toml: dependency `gone`: directory `../gone` does not exist
error in <work>/cyc/app/ebe.toml: `gone/default`: `gone` is not a dependency
tree rc=0
```
Every manifest diagnostic seen in this review (missing directory, unknown feature, name
mismatch, duplicate dependency directory, even a TOML parse error whose text says "line 16,
column 1") is placed at line 1 column 1. The second error is an artefact of the first. With
a dependency cycle `a -> b -> a`, `ebe build` says only `cyclic dependency involving
<work>/cyc/app/../a/../b/../a` while `ebe tree` prints the clearer `dependency cycle: a ->
b -> a`, and again exits 0.

**Expected**
The diagnostic points at the line of the offending entry; one cause gives one error; `ebe
tree` exits non-zero when it reports an error.

**Suggested direction**
Keep spans from the TOML parser (`toml::Spanned` or `toml_edit`) for dependency and feature
entries; skip feature resolution for dependencies that failed to load; reuse `tree`'s cycle
message in the build; return failure from `tree` when errors were collected
(`crates/ebe/src/pkg.rs:359`).

**Acceptance criteria**
- The missing-directory error above is shown at line 8 of `ebe.toml`, once.
- A TOML syntax error is shown at the line the parser reports.
- `ebe tree` exits 1 for the manifest above and for a cycle.
- The cycle error of `ebe build` names the packages in order.

**Size**: M
**Related**: TOOL-004

### TOOL-007: A modified git-dependency checkout is used silently, also with `--locked`, although `ebe.lock` records a hash of its files

- Status: fixed. Checked at 6415328d on 2026-12-22. Test `a_changed_checkout_is_restored_by_locked_and_fetch` passes.
- Severity: low
- Kind: bug
- Feature: `ebe update`, `ebe fetch`, `ebe.lock`, `--offline`, `--locked`
- Checked: ran

**Evidence**

A local bare repository `glib.git` holds a package `glib` whose tag `v2` has
`pub fn version() -> i32 { 2 }`. `gituser/src/main.ebe`:
```ebe
use glib;

fn main() {
    println("glib {}", glib::version());
}
```
```text
$ export EBE_HOME=<work>/ebehome
$ ebe add file://<work>/glib.git --tag v2
$ ebe run
glib 2
$ sed -i '' 's/    2/    777/' $EBE_HOME/git/checkouts/glib-*/e47b782c6eba/src/glib.ebe
$ ebe --locked run; echo $?
glib 777
0
$ ebe fetch
Every git dependency is fetched.
$ EBE_VERIFY_DEPS=1 ebe run
Fetched glib e47b782c6eba
glib 2
```
`ebe.lock` has a `tree = "<blake3 of the files>"` line for the package, and
`docs/packages-and-native.md` says the commit is written "with a hash of its files". The
hash is only compared when `ebe add`/`ebe update` run or `EBE_VERIFY_DEPS` is set
(`crates/ebe-engine/src/deps.rs:378`); otherwise a stamp of the checkout directory's own
mtime is trusted (`stamp_matches`, `deps.rs:683`), which an edit to a file in a
subdirectory does not change. `EBE_VERIFY_DEPS` is not mentioned in `docs/` or the README.
The checkout files are writable, and they are what an editor opens on go-to-definition.

**Expected**
`--locked` (the CI mode) and `ebe fetch` verify the checkout against the lock, or the
documentation says that the hash is checked only on `add`/`update`.

**Suggested direction**
Verify under `--locked` and in `ebe fetch` (it is one hash pass per dependency); write
checkouts read-only; document `EBE_VERIFY_DEPS`.

**Acceptance criteria**
- After the `sed` above, `ebe --locked run` restores the checkout (or fails naming the
  modified dependency) and prints `glib 2`.
- `ebe fetch` reports and repairs a checkout whose files differ from the lock.
- `EBE_VERIFY_DEPS` is documented in the Git dependencies section.

**Size**: S
**Related**: TOOL-002

### TOOL-008: Every feature selection, including an invalid one, leaves its own daemon running for 15 minutes

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: performance
- Feature: Daemon lifecycle; `[features]`
- Checked: ran

**Evidence**

`inc/ebe.toml` declares `[features] default = ["loud"]` and `loud = []`.
```text
$ ebe daemon stop --all
$ ebe build --features nope
error: the project has no feature `nope`
$ ebe build --features nope2
error: the project has no feature `nope2`
$ ebe daemon status
daemon 0.1.0-d472d51ef4701c65 (pid 24560) serving <work>/inc · host · features=nope2
daemon 0.1.0-d472d51ef4701c65 (pid 24557) serving <work>/inc · host · features=nope
```
Each of the two processes held about 90 MB (debug build of the compiler) for a 60-line
project. After ordinary use of the same project (`--features loud`,
`--no-default-features`, default, a typo, and the LLVM-enabled compiler) five daemons were
alive at once. `ebe daemon stop` stops them all, and they exit after the idle time, so this
is a cost, not a leak. The README's Architecture section says "One daemon per workspace".

**Expected**
A request that fails validation before any compilation does not leave a daemon behind;
the number of idle daemons per workspace is bounded.

**Suggested direction**
Validate `--features` against the manifest in the client (it already reads it) before
starting a configuration's daemon; let a daemon whose first request failed in
configuration exit at once; consider a shorter idle time for non-default configurations.
Correct the README sentence.

**Acceptance criteria**
- After `ebe build --features nope`, `ebe daemon status` shows no daemon for `features=nope`.
- The README describes daemons as per compiler build, target and feature selection.

**Size**: S
**Related**: none

### TOOL-009: `ebe fmt --stdin --check` ignores `--check`

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: bug
- Feature: `ebe fmt`
- Checked: ran

**Evidence**
```text
$ printf 'fn  main( ){}\n' | ebe fmt --stdin --check; echo rc=$?
fn main() {}
rc=0
```
The input is not formatted, yet the command prints the formatted text and exits 0. With a
file argument the same input gives `would reformat <file>` and exit 1
(`crates/ebe/src/main.rs:1780`, the `stdin` branch does not look at `check`).

**Expected**
Exit 1 and no rewritten output when standard input is not formatted, so editors and
pre-commit hooks can check a buffer.

**Suggested direction**
Honour `check` in the stdin branch, or make clap reject the combination.

**Acceptance criteria**
- The command above exits 1 (or is rejected as a conflicting pair of flags).
- Formatted input with `--stdin --check` exits 0.

**Size**: S
**Related**: TOOL-003

### TOOL-010: A source file that starts with a UTF-8 byte order mark is rejected with a misleading error

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: usability
- Feature: Error experience
- Checked: ran

**Evidence**
```text
$ printf '\xef\xbb\xbffn main() {\r\n    println("bom");\r\n}\r\n' > src/main.ebe
$ ebe run
error: expected an item (`fn`, `struct`, `enum`, `trait`, `impl`, `type`, `const`, `static`, `use` or `extern`)
 --> src/main.ebe:1:1
  |
1 | fn main() {
  | ^

error: build failed with 1 error
```
The line shown looks correct because the mark is invisible. The same file without the mark
(CRLF line ends kept) builds and runs. Some Windows editors write the mark by default, and
Windows is a supported platform.

**Expected**
A leading U+FEFF is skipped, or the error says that the file starts with a byte order mark.

**Suggested direction**
Skip a leading BOM in the lexer (keeping it in the lossless tree so `ebe fmt` preserves or
drops it deliberately).

**Acceptance criteria**
- The file above builds and prints `bom`, or the diagnostic names the byte order mark.
- `ebe fmt` handles such a file without error.

**Size**: S
**Related**: none

### TOOL-011: Coverage counts closing braces and skips some code lines

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes. Both back ends were run.
- Severity: low
- Kind: bug
- Feature: `ebe test --coverage` (lcov)
- Checked: ran

**Evidence**

Lines 10 to 30 of `tst/src/tst.ebe`:
```ebe
pub fn add(a: i32, b: i32) -> i32 {      // 10
    if a > 1000 {                        // 11
        return a - b;                    // 12
    }                                    // 13
    a + b                                // 14
}                                        // 15

pub fn never_called(x: i32) -> i32 {     // 17
    let y = x * 2;                       // 18
    y + 1                                // 19
}                                        // 20

pub fn branchy(x: i32) -> str {          // 22
    if x > 0 {                           // 23
        "pos"                            // 24
    } else if x < 0 {                    // 25
        "neg"                            // 26
    } else {                             // 27
        "zero"                           // 28
    }                                    // 29
}                                        // 30
```
(the numbers are annotations, not in the file). A run in which tests call `add(1, 2)` and
`branchy(1)` once each:
```text
$ ebe test --coverage passes golden
file          lines      covered  missed lines
src/tst.ebe   42.9%         6/14  12, 18, 25-26, 28-29, 47-48
$ grep ^DA .ebe/coverage/lcov.info | tr '\n' ' '
DA:11,1 DA:12,0 DA:13,1 DA:14,1 DA:18,0 DA:23,1 DA:24,1 DA:25,0 DA:26,0 DA:28,0 DA:29,0 DA:30,1 DA:47,0 DA:48,0
```
Line 19 (`y + 1`, code that never ran) is not listed at all, while line 14 (`a + b`, the
same shape) is. Lines 13, 29 and 30 hold only `}` and are counted as code. Line 47 is the
signature line of an uncalled function and is counted, while the signature lines 10, 17
and 22 are not. Percentages therefore drift by a few lines per function. The function
records (`FN`, `FNDA`) are right.

**Expected**
Each line with an executable statement or tail expression appears once; lines holding
only a closing brace do not; the rule for signature lines is the same for every function.

**Suggested direction**
Derive the line set from statement and tail-expression spans in MIR rather than from the
instructions that happen to carry a location; add a fixture with the file above and the
expected `DA` list (`crates/ebe-engine/src/coverage.rs`).

**Acceptance criteria**
- For the file above the `DA` lines are exactly 11, 12, 14, 18, 19, 23, 24, 25, 26, 28
  (plus a consistent choice for signature lines).
- The same result with `--backend llvm`.

**Size**: M
**Related**: none

### TOOL-012: `ebe doc show` does not accept the project's own name as a prefix, and broken-link warnings do not say where the link is

- Status: partly fixed. Checked at 6415328d on 2026-12-22. The prefix works. The warning for a link in the package documentation still gives no file and line.
- Severity: low
- Kind: usability
- Feature: `ebe doc show`; `ebe doc`
- Checked: ran

**Evidence**

`docp/src/docp.ebe` (package `docp`, excerpt that matters; the full file is in the repro
directory):
```ebe
//! The docp package: a test of `ebe doc`.
//!
//! See [shapes::Circle], [Stack], [Stack::push], [Shape] and [missing::Thing].

/// A stack of `T`.
pub struct Stack<T> {
    /// The items.
    pub items: Vec<T>,
}

impl<T> Stack<T> {
    /// Pushes `x`. Links to [Stack::len] and [nowhere_fn].
    pub fn push(&mut self, x: T) {
        self.items.push(x);
    }

    /// The number of items.
    pub fn len(&self) -> usize {
        self.items.len()
    }
}
```
```text
$ ebe doc show docp::Stack::push
error: nothing documented is called `docp::Stack::push`
$ ebe doc show Stack::push
# method `Stack::push`
...
$ ebe doc
warning: the link `[missing::Thing]` in the documentation of the root package names nothing that is documented
warning: the link `[nowhere_fn]` in the documentation of the root package names nothing that is documented
Generated .ebe/doc/index.html
```
Doc examples and dependants write `docp::Stack`, and dependencies and core are addressed
with their name (`core::Vec::push`), so the project's own name is the natural first try.
The second warning is about the comment of `Stack::push` at line 12, but both say only "the
root package"; in a large package the link has to be searched for by hand.

**Expected**
`ebe doc show <package name>::Item` resolves for the project itself; a link warning names
the item and `file:line`.

**Suggested direction**
Strip or accept the root package's name in `doc show` lookups; carry the doc comment's
position into `crates/ebe-doc/src/links.rs` warnings and print them in the usual
`--> file:line:column` form.

**Acceptance criteria**
- `ebe doc show docp::Stack::push` prints the method.
- Each broken-link warning shows `src/docp.ebe:<line>`.

**Size**: S
**Related**: none

## Not covered

- `ebe inspect` and `ebe lsp` (other reviewers), including `--trace` on `run`/`test`.
- iOS, Android, their bundles, `--device`, `--export-project`; Linux and Windows behaviour
  of every command (AppImage, zip, `lld-link`, loopback-TCP daemon); gdb. No simulators,
  devices or other machines were used.
- WebAssembly beyond `hello` (no browser run, no `ebe run --target wasm32-emscripten`
  server, no `[native.emscripten]`).
- Large vendor packages (raylib, SDL3, wgpu, iroh, raven), `[native.cargo]`, `pkg-config`
  libraries, Objective-C sources, `[native.feature_defines]`. Only `vendor/zstd` was built.
- `crates/xtask`, `packaging/` and `docs/distribution.md`: read only; no archive was built
  and no installer was run.
- `ebe-bench` and the cargo side of `docs/benchmarks.md`; the running-speed section; all
  rows but one.
- `ebe doc --merge`, `--libraries`, `--open`; fish, elvish and PowerShell completions were
  generated but not loaded.
- `ebe watch` with `--clear`, with dependencies or `include_str` files changing, and hot
  reload of multi-threaded or windowed programs.
- `ebe test --target`, `--trace*`, `--release` leak behaviour.
- CHANGELOG: only the entries for package groups, `[native.source_cflags]`,
  `EBE_TIMING_DETAILS` and the new doctest names were checked (all hold); the rest of the
  2,500 lines was not checked claim by claim.
- Things noticed and not filed: `ebe build` in a `--lib` project fails with "no `main`";
  there is no `ebe remove`; a dependency cannot be imported under another name; an
  unparsable `EBE_CACHE_SIZE` silently means the default and `cache stats` prints small
  caches as `0.00 GiB`; `ebe doc --serve` repeats link warnings on every request; two
  programs of one project get the same bundle identifier unless each sets `id`;
  `--hot` is accepted by `ebe bundle`; `--offline`/`--locked` appear in the help of
  commands that never touch dependencies (`fmt`, `completions`).
- Incident note: early in the review a cache-corruption experiment was run against the
  shared review cache instead of a private one and damaged the extracted core sources
  there (and `ebe cache clean` was run on it); the lead repaired it. The experiment was
  repeated in a private cache and is TOOL-002.
