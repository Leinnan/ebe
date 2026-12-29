# Plan: finish the half-finished parts of the language

- **Commit analyzed:** 4316b0f9 (2026-12-17), macOS arm64, Cranelift development build.
- **Baseline:** `ebe test --core` passes 441 tests, `tests/lang` passes 209.
- **Status:** approved on 2026-12-22, including Track B. The branch starts from `main`
  and has the analyzed commit merged in (6a20c1c5). Section 6 records the progress of each
  phase.
- **Relation to the 2026-12-11 review:** the findings re-run here (LANG-001, LANG-101,
  LANG-103, CORE-001) are fixed, and the changelog records fixes for most others. LANG-004
  and CORE-014 are only partly fixed. This plan covers what that review rated "Solid" too
  generously, or did not test.

Items marked **ran** were reproduced with a small program. Items marked **read** come from
reading the code. Nothing was run on Linux or Windows.

## 1. What is wrong today

### Leak detection

The algorithm is sound: a conservative mark phase over the debug allocator's live list. What
surrounds it is unfinished. The review rated it "Solid" because it found every deliberate leak
at exit in single-threaded programs. Outside that case it does not hold up.

| # | Observation | Checked |
|---|---|---|
| L1 | **A leaking test passes, silently, if any thread is running.** Two tests with the same leak: the one that also detached a thread reports `ok`. A program behaves the same way: with a detached thread it prints no report and does not say that it skipped the check. | ran |
| L2 | **`leaks_since` misses a leak made just before it.** Two leaked boxes, 0 of 2 found, because the moved-from variables in the caller's frame still hold the addresses. The report at exit finds both. | ran |
| L3 | **False reports for threads.** Memory that a running worker holds on its stack counts as leaked (2 blocks, 90 bytes). Only the calling thread's stack is scanned. | ran |
| L4 | **`process::exit` skips the check**, and also the write-after-free check that `main` does on return. | ran, read |
| L5 | **Reports are hard to act on.** Frames have no file or line and no type. Six of the eight frames shown for a leaked `String` are core internals (`grow_buf`, `grow_for`, `reserve`, ...). | ran |
| L6 | **No root cause.** One forgotten tree of 53 blocks is reported as many groups, one per recursion depth, with nothing to say that they hang off one root. An `Arc` cycle looks like two unrelated leaks. | ran |
| L7 | **Core has no weak pointer.** The report can show an `Arc` cycle, but the language offers no standard way to avoid one. | ran (search of `core/`) |
| L8 | **Growth is invisible.** A static cache that is never emptied is reachable, so nothing is reported. There is no view of live memory by allocation site. | ran |
| L9 | **Windows and the web report nothing**, and Windows captures no stacks. | read |
| L10 | **Memory that only C refers to is reported as leaked.** Four vendored packages (`wgpu`, `raven`, `libui`, `sdl3`) work around it with `keep_reachable`. There is no safe call for "this lives forever on purpose". | ran, read |
| L11 | **The documented cost is out of date.** The docs say about 3 times slower for allocation-heavy code. Measured: 2.9 times (formatting strings), 6 times (one `Box` per iteration), about 8 times (300,000 live strings). | ran |

### References

This is the largest gap, and it is larger than leak detection. Ebe has no lifetimes by
design. The compiler also says nothing when the error is certain. Each program below is safe
code, with no `unchecked`, and none gets a warning about it:

| # | Program | Result |
|---|---|---|
| R1 | A function returns `s.as_str()` of its own `String` | Prints garbage bytes |
| R2 | The same inside a returned struct, and a returned `Some(&local)` | Garbage bytes, and a segmentation fault |
| R3 | A reference is used after its value was moved into a call | Prints garbage bytes |
| R4 | `&v[0]` is kept while `push` reallocates `v` | Prints `-572662307` (`0xDDDDDDDD`) |
| R5 | A `Vec` is pushed to while its iterator runs | Yields `-572662307` for every element after the first |
| R6 | `map.get(..)` is kept across `insert` | Unrelated panic, `capacity overflow` in `core/mem.ebe` |
| R7 | A returned closure captured a reference to a local | A different random number per run |

`EBE_ALLOC=guard` stops every case that reads freed heap memory. It does not catch the two
that read a dead stack slot: `Some(&local)` in R2, and R7. Users also have to know that the
mode exists, and it is slow: 8.2 s against 0.33 s for 200,000 formatted strings.

### Diagnostics

| # | Observation | Checked |
|---|---|---|
| M1 | Familiar syntax still produces a cascade (LANG-004): `-> impl Trait` gives 23 errors, `fn f<'a>(..)` 20, `&dyn Fn(i32) -> i32` 17, a `let` chain 4 and `mod util;` 3. None names the unsupported feature. | ran |
| M2 | Some messages mislead. Moving a capture out of a closure reports "out of borrowed content". A `let` chain reports "expected `bool`, found `Option`". | ran |
| M3 | No warning for a private function, constant, type, field or enum variant that is never used, or for a value overwritten before it is read. | ran |
| M4 | Warnings cannot be configured. There is no `[lints]` table and no `#[allow(..)]`. | read |
| M5 | Panic, heap and leak reports show function names only. Windows shows no backtrace. | ran, read |

### Language gaps met while writing ordinary programs

`String == "text"` is a type error. `v.iter().sum()` fails on a `Vec<i32>` (CORE-014).
Traits cannot hold constants, functions cannot return `impl Trait`, `&dyn Sub` does not
convert to `&dyn Super`, `if let .. && ..` does not exist, and a closure cannot give away a
value it captured. All were run. All but the first two are, or should be, in the documented
limits.

## 2. Goals

1. A clean leak check means that the check ran. Anything skipped or uncertain is stated.
2. A report names the line, the type and the root cause without a debugger.
3. The compiler reports a dangling reference when it can prove one, with no new syntax.
4. An unsupported construct produces one error that says what to write instead.

Not goals: a borrow checker or lifetime syntax, garbage collection, automatic collection of
cycles, tracking of C's own allocations (use the platform's `leaks` or AddressSanitizer),
`async`, macros.

## 3. Work

Sizes: S is one file or function, M several files, L a design of its own. Each phase is one
commit with tests, documentation and a changelog entry.

### Track A: leak detection that can be trusted

**A1. Never skip silently (S).** Fixes the worst of L1, and L4.
- When threads prevent the check, `ebe test` prints `ok (leaks not checked: 1 thread still
  running)`, the summary counts such tests, and `--format json` carries the reason.
  A program prints one line at exit.
- `process::exit` runs the same checks as a return from `main`. `abort` and panics do not.
- *Done when:* the two-test program shows the skip, and `leak_exit` reports its block.

**A2. Scan every thread (L).** Fixes L1 and L3. Needs a spike first.
- Keep a list of threads with their stack bounds, from `thread::spawn` and `count_thread`.
- Stop the threads for the scan and read their registers and stacks. On macOS use
  `thread_suspend` and `thread_get_state`. On Linux use a signal whose handler records the
  registers and waits.
- Allocate all scan buffers before stopping, and look up symbols only after resuming. A
  stopped thread may hold the lock of `malloc` or of the dynamic loader.
- If a thread does not stop within a time limit, fall back to the A1 message.
- *Done when:* the worker program reports 0 blocks, both tests above fail for their leak, and
  1,000 repeated runs with 8 allocating threads neither hang nor report a false leak.

**A3. Separate certain from uncertain (M).** Fixes L2.
- Track which blocks are reachable only through stack words. Report them as "possibly
  leaked: only a stack slot refers to them", apart from the certain ones.
- Add `core::check_leaks(checkpoint) -> LeakReport` with `lost`, `possible` and `skipped`.
  Keep `leaks_since` as a wrapper that returns `lost`.
- Tests fail on `lost` only. `possible` is shown with `--leaks strict`.
- *Done when:* the two leaked boxes are listed as possible, not as 0.

**A4. Lines in every report (L).** Fixes L5 and M5. Needs a spike first.
- Development builds embed a compact table from code address to file and line. Cranelift
  already returns the sorted source locations that the debug information uses
  (`crates/ebe-codegen/src/lower.rs:632`).
- One lookup function serves panics, heap errors, guard faults, stack overflows and leaks.
- Hide core frames below the first call from user code, so that a leaked `String` starts at
  `String::from`. `EBE_BACKTRACE=full` shows everything.
- The LLVM back end keeps names only until its line data can be exported the same way.
- *Budget:* at most 5% more code generation time and 10% larger development binaries. If the
  spike exceeds it, let `ebe run` and `ebe test` resolve addresses from the debug information.

**A5. Types and root causes (M).** Fixes L6. Builds on A4.
- `alloc::<T>` stores a pointer to a static descriptor with the type's name and size in the
  block header, so a report can say `Vec<Node> buffer, 3 elements`.
- Among leaked blocks, follow the pointers between them. Report the roots, and give what they
  own as a total: `1 root, 52 blocks reachable from it`. Name a cycle as a cycle.
- Fold repeated recursive frames, and group by call site after folding.
- *Done when:* the 53-block tree is one entry, and the `Arc` pair is reported as one cycle.

**A6. Say what is intended (S).** Fixes L10.
- `core::leak(value) -> &T` keeps a value for the life of the program and marks it as a root.
- Document the pattern for C user data, and use it in the vendored packages.
- `ebe run --leaks fail|warn|off`, matching `ebe test`. `fail` sets the exit status.

**A7. `Weak<T>` for `Arc<T>` (M).** Fixes L7.
- `Arc::downgrade`, `Weak::upgrade`, `Arc::new_cyclic`. The cycle report from A5 names `Weak`
  as the usual fix.
- Test the upgrade race with several threads.

**A8. Live memory by site (M).** Fixes L8.
- `core::heap_snapshot()` and a difference between two snapshots, by site and type.
- `ebe run --heap` prints the largest live sites and the peak at exit.

**A9. Cost (M).** Fixes L11.
- Add the three programs above to `ebe-bench`. Profile first: candidates are stack capture,
  the global lock and the two fills.
- *Target:* at most 4 times slower on each. Correct the figure in the docs either way.

### Track B: dangling references

**B1. The certain cases (L).** Covers R1, R2, R3 and R7.
- A forward analysis on MIR after move checking. Each value that can hold a reference has a
  set of origins: a local's storage, memory that a local owns, a parameter, a static, or
  unknown. "Can hold a reference" is the rule that `let` temporaries already use.
- Function summaries record which parameters the result may point into. Unknown origins,
  raw pointers and `unchecked` code never cause a report.
- Report a returned reference to a local, and a use after the owner was moved or dropped.
- *Done when:* the four programs are reported at the right line, and `core/`, `vendor/`,
  `examples/` and `tests/` produce no false report. Every real bug found there is fixed.

**B2. References across a change (L).** Covers R4, R5 and R6.
- Extend the summaries with "may free or move the memory this parameter owns".
- Report a use of a reference into a collection after such a call. Always a warning, because
  a call such as `push` does not always reallocate.
- *Gate:* start only if B1 has no false reports and costs at most 5% of `ebe check` time.

**B3. A runtime net for the rest (M).**
- `EBE_ALLOC=guard-sample`: guard pages for one block in N, cheap enough to leave on.
- Fill the storage of dropped locals with `0xDD` in development builds, if B1's benchmark
  shows that the cost is acceptable. R7 then fails the same way every time.

### Track C: diagnostics

**C1. One error per unsupported construct (M).** Fixes M1. The parser recognizes lifetimes,
`impl Trait`, `Fn(..) -> ..`, `mod`, `async fn`, `name!(..)` and `let` chains, reports each once
with the Ebe spelling, and skips to the end of the construct. A table-driven test asserts
exactly one error for each.

**C2. Misleading messages (S).** Fixes M2. The closure message explains capture by value and
suggests `take()` on an `Option` or an argument.

**C3. Dead code warnings (M).** Fixes M3. Items unreachable from `main`, tests, `pub` items of a
library and `#[export]`, then unread fields, unbuilt variants and overwritten values.

**C4. Lint levels (M).** Fixes M4. Do this before C3 and B1 turn on by default. `[lints]` in
`ebe.toml` with `allow`, `warn` and `deny` by diagnostic code, `#[allow(code, reason = "..")]` on
items, and `ebe check --deny-warnings` for CI. Every warning gets a code.

### Track D: small language gaps

In order of value for size. Each is independent.

| Phase | Change | Size |
|---|---|---|
| D1 | `String == str` and `str == String`, also inside `Option` comparisons if it falls out | S |
| D2 | `sum` and `product` over references | S |
| D3 | `&dyn Sub` converts to `&dyn Super` | M |
| D4 | Constants in traits | M |
| D5 | `-> impl Trait` in return position | L |
| D6 | Closures that are called once and can give away a capture | L |
| D7 | `<=` and `>=` are `false` for structs, tuples and arrays that hold NaN (LANG-011) | S |
| D8 | A type parameter fixed only by `I: Iterator<Item = T>` is inferred, or reported as not inferred (LANG-112) | M |
| D9 | Typed TOML errors carry their line and column (CORE-017) | M |

D7 to D9 are the findings that E4 left open. Their acceptance criteria are in
[language.md](language.md) and [core-library.md](core-library.md).

### Track E: platforms and upkeep

- **E1 (L).** Windows: stack capture, backtraces, then leak roots from the program's writable
  sections. A4's table provides the names. Needs the Windows machine.
- **E2 (S).** CI runs the Track A probes on macOS, Linux and, after E1, Windows.
- **E3 (S).** `core/signal` and `core/app` have no tests of their own (CORE-114).
- **E4 (S).** Set the status of every finding in this directory. The files still describe
  fixed bugs as open.

## 4. Order

1. **A1, C2, D1, D2, E4.** Small, and A1 stops false confidence at once.
2. **C4, then B1.** The most serious gap. Lint levels first, so users can adjust it.
3. **A4 spike, A4, A5, A6.** Turns reports into something to act on.
4. **A2 spike, A2, A3.** The hardest runtime work. A1 covers for it until then.
5. **C1, C3, A7.**
6. **B2 if its gate passes, A8, A9, D3 to D9, E1 to E3.**

A2 and A4 are the two phases that may not work as described. Both start with a throwaway
spike, and both have a fallback above.

## 5. Decisions

1. **Track B** is included. It keeps the design: no lifetimes and no proof of safety. The
   compiler reports only what it can prove.
2. **Severity in B1:** returning a reference to a local is an error. Everything else is a
   warning.
3. **A program that leaks** keeps exit status 0 by default. `--leaks fail` is opt-in.
4. **Blanket impls and overflow checks** were declined before and are not proposed again.

## 6. Progress

| Phase | State | Notes |
|---|---|---|
| A1 | done | 12 suite tests in core and tests/lang turn out to end with threads running |
| C2 | done | `let .. else` with `&&` still cascades, and is left to C1 |
| D1 | done | Both sides need the same number of references; `Option<String>` against `Option<str>` stays an error |
| D2 | done | A checker rule for copy types, because traits cannot be implemented for references. `flatten()` over `Vec` items stays open (CORE-014) |
| E4 | done | 104 fixed, 11 partly fixed, 3 open (LANG-011, LANG-112, CORE-017), 1 needs VS Code (LSP-001) |
| C4 | done | An `#[allow]` that suppresses nothing is not reported |
| B1 | done | No false report in core, vendor, examples and tests, and about 2 to 4% of a cold `ebe check`. The gate for B2 is met |
| A4 | done | Binaries grow by 3 to 9%, code generation by about 1%. LLVM and Windows print names only. Not yet run on Linux |
| A5 | done | Fixes a hang of every leak report on Linux that A4 introduced. On Linux a leak right before `process::exit` can still go unnoticed in a test, which A2 has to fix |
| A6 | done | A block that C never gives back is not reported. The imgui and wgpu marks were type-checked, not run |
| A2 | done | Every thread of the process is searched. Built but not run: iOS, Android, 64-bit ARM Linux; x86_64 macOS was not compiled. Windows still has no check (E1) |
| A3 | done | The program of L2 reports both boxes as lost. Development builds are 1.6% larger, and code that only moves values 8% slower. `strict` lists what running threads hold as possibly leaked |
| C1 | done | The contents of `mod x { .. }` are not checked. `core::collections::..` written in an expression still gives ordinary errors |
| C3 | done | An unused item that shares its name with a used one is not reported, and items that only tests use are silent. In a package of 72,000 lines a cold check takes about 3% longer and an edit 3 to 6 ms |
| A7 | done | `Arc` blocks do not grow, except for values smaller than two bytes. `Weak` has no `strong_count` or `weak_count` |
| B2 | done | No report in 282,762 function bodies of core, vendor, examples and tests. In a package of 72,000 lines a cold check takes 2 to 5% longer and an edit 2 to 5 ms. `pop`, `remove` and `truncate` are silent |
| B3 | done | `guard-sample` takes 1.1 to 1.2 times as long as `debug`. The closure of R7 is not made to fail the same way: its own call writes over the dead frame before it reads it. `ebe test` does not sample by default |
| A8 | done | The peak is a size, not a list of sites. The allocator retires about 1% more instructions. Not on Windows by line, and not in release builds |
| A9 | done | The target of 4 times is met on macOS. On Linux one `Box` per iteration takes 6.8 times and live strings 4.3 times as long, mostly for memory that is not in the cache while freed blocks wait |
| D3 | done | A `dyn A + B` type does not exist, so markers are not added or dropped. When two generic versions of a supertrait fit, the type argument must be written |
| D4 | done | A constant never keeps a trait from being a `dyn`. An array length cannot use `T::N`, because it accepts no other generic constant |
| D5 | done | Not in trait methods, parameters or fields, and closures keep their own syntax. `stale-reference` does not see a chain of adapters that is kept while its collection changes, whether or not it is behind `impl` |
| D6 | done | A marked type instead of inference, so that the signature tells the caller. A closure in a variable needs the type written: `let f: once || = ..` |
| D7 | done | Generic functions outside `core` see a NaN as unordered too, also for a bare float. Ordering tuples or structs in a constant is still not supported |
| D8 | done | An unknown type whose bound `()` does not meet is now an error. `let n: i64 = (0..4).sum()` and `flatten()` over `Vec` items still fail: they need another change |
| D9 | done | `toml::parse` followed by `from_value` still gives no position, because a `Table` stores none |
| E3 | done | macOS can discard output of a pseudo-terminal that nothing has read when its last user closes it; documented at `Pty::read`. The Windows tests run in E1 |
| E1 | done | Partly checked. On Windows a value left in an unused stack word can make a leak count as possibly leaked. Three tests fail there and are not analyzed: `dead_code::items`, `docs::documented_parent_links`, `ebe_suites::vendor_suites` (raven). Not run there: release, LLVM, the full suite on this commit. arm64 is not compiled |

## Appendix: reproductions

```ebe
// L1: under `ebe test`, the first test fails and the second passes
use core::testing::Test;
use core::{thread, time};

#[test]
fn leaks_alone(_t: &mut Test) { forget(String::from("lost")); }

#[test]
fn leaks_with_a_thread(_t: &mut Test) {
    thread::spawn(|| { time::sleep(time::Duration::from_secs(5)); }).detach();
    forget(String::from("lost"));
}
```

```ebe
// L2: prints 0
use core::{leak_checkpoint, leaks_since};

fn main() {
    let from = leak_checkpoint();
    forget(Box::new(5));
    let (blocks, _) = leaks_since(from);
    println("{}", blocks);
}
```

```ebe
// R1, R2, R4: compile without a warning
struct View { text: str }

fn text() -> str { let s = String::from("hello"); s.as_str() }
fn view() -> View { let s = String::from("a longer string here"); View { text: s.as_str() } }

fn main() {
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    let first = &v[0];
    for i in 0..100 { v.push(i); }
    println("{}", *first);
    println("{}", text());
    println("{}", view().text);
}
```
