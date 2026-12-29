# Language

Part of the technical review of Ebe at commit 57414ae; see [README.md](README.md) for the method, the verdict scale and the index of all findings. Directory names such as `langA/r002` are the reviewer's temporary probe projects; they are not kept, and every finding carries the sources it needs.

**Part A: core semantics.** Reviewed commit: 57414ae (`main`). All reproductions below were run (or re-run) with the
binaries built from 57414ae. `git diff --stat 30e6f6f 57414ae` shows no change in
`crates/ebe-syntax`, `crates/ebe-mir`, `crates/ebe-codegen` and only import-scope changes in
`crates/ebe-sema` (`dependencies.rs`, `scope/env.rs`), so nothing new appeared in this area.

How it was checked: about 60 probe projects (kept under `langA/`), each run with the
Cranelift development build (`ebe run`) and with `ebe run --release --backend llvm`, and the two
outputs (stdout, stderr, exit status) diffed by a script (`langA/both.sh`). The debug
allocator's double-free and leak reports were used as detectors in every development run.
"dev" below means `ebe run`; "LLVM release" means `ebe run --release --backend llvm`.

Overall: the core of the language is real and unusually robust. Drop elaboration, drop
flags, temporaries, `defer`, `?`, closures, integer semantics, formatting and the calling
convention for aggregates all held under hostile probes, with identical results on both
back ends (including a 32768-path drop-flag test and about 3500 generated integer
operations checked against a reference). One hole in the move checker is serious
(LANG-001): it makes safe code double-free.

**Part B: generics, traits, reflection, FFI, threads.** Reviewed at commit 57414ae (`main`). Every reproduction below was run with the compilers
rebuilt from that commit, with Cranelift (`ebe run`) and with `ebe run --release --backend llvm`,
on arm64 macOS. Probe projects are under `langB/` in the reviewer's work directory; `langB/run.sh
<project>` runs a project with both back ends and diffs the output, `langB/chk.sh snips/<file>
[check|run|both]` copies a single-file probe into project `langB/c` and runs it.

Summary: this half of the language is mostly real. Generics, traits, trait objects, operator
and language traits, iterators, `Send`/`Sync` checking, threads and the C ABI survived
adversarial combination tests (drop counting, zero-sized types, 31 struct shapes through 9
call paths) without one miscompile, double drop, leak or back-end divergence. What I found
sits at the edges: one compiler hang with unbounded memory, a type argument that is silently
ignored, a class of errors that only `ebe build` finds and reports without a location, and
several undocumented limits.

## Inventory and verdicts

**Part A: core semantics**

| Feature | Verdict | Checked | Findings | One-line note |
|---|---|---|---|---|
| Primitive types, integer/float literals, suffixes, bases | Solid | ran | LANG-008 | Range checks on integer literals are good; a float literal that overflows is silently `inf`. |
| Char/string literals, escapes, `c"..."` | Solid | ran | none | `\x80`+ rejected outside `c""` as documented; no `\u{..}` escape (documented list), though `{:?}` prints `\u{7f}`. |
| `as` casts | Solid | ran | none | Wrapping int casts, saturating float-to-int, NaN to 0; same on both back ends; illegal casts diagnosed. |
| Numeric limit constants | Solid | ran | none | `i32::MAX`, `f64::EPSILON`, etc. correct. |
| Integer overflow / division / shift semantics | Solid | ran | none | Wraps, `MIN / -1` wraps, shifts mask the count, `/ 0` panics; about 3500 generated cases match a reference on both back ends. |
| Float formatting (`{}`, `{:.N}`, `{:e}`) | Solid | ran | none | Shortest round-trip, half-to-even from the exact value, all as documented. |
| `let`, `mut`, mutability checking | Usable, with gaps | ran | LANG-006 | 27 of 30 illegal mutations rejected with good messages; a few holes (deferred-init reassignment, `self` by value, `&&mut`). |
| Type inference, `_` | Solid | ran | none | Good "cannot infer" errors. |
| Blocks as expressions, `if`/`match` as values | Solid | ran | none | |
| `while`, `while let`, `loop`, `for` over ranges/arrays/slices | Solid | ran | none | Inclusive ranges ending at the type's maximum terminate correctly. |
| Labels, `break value`, `continue 'label` | Solid | ran | none | Drops on labelled exits are right. |
| Scalar consts, const expressions | Solid | ran | none | Out-of-range const arithmetic is an error (not wrapped); forward references work. |
| Aggregate consts (struct/enum/tuple/array) | Usable, with gaps | ran | LANG-002 | Works, except when the const's array type names another const as its length. |
| Consts in impls (`Self::NAME`) | Solid | ran | none | |
| `static`, lazy init, cycle panic | Solid | ran | none | Lazy init order, `Sync` check, no-assign and no-move checks all hold. |
| `#[thread_local]` | Solid | ran | none | Per-thread value, dropped at thread end. |
| `include_str` / `include_bytes` | Solid | ran | none | Missing file and use in `const` diagnosed (the missing-file error prints an absolute path). |
| Type aliases (plain, generic) | Solid | ran | none | Cycles and bounds rejected with clear messages. |
| Arrays, `[T]` / `[mut T]`, range indexing, bounds checks | Solid | ran | none | All out-of-range forms panic with a precise message. |
| `str` slicing | Solid | ran | none | Splitting a UTF-8 character panics. |
| Structs, unit structs, `..base` | Solid | ran | none | `..base` moves/drops exactly once in every shape tried (temporaries, loops, branches). |
| Tuple structs | (not a feature) | ran | LANG-004 | `struct Wrap(i32);` is not in the language; the diagnostic does not say so. |
| Enums, payloads, numbered variants, `from_number` | Solid | ran | none | |
| Tuples (2 to 8) | Solid | ran | none | 8-tuples by value through calls are right on both back ends. |
| Patterns: literals, ranges, alternatives, struct/tuple/nested, guards | Usable, with gaps | ran | LANG-004, LANG-007 | Everything documented works; array patterns and constants in range patterns do not exist and fail with an error cascade. |
| Exhaustiveness checking | Usable, with gaps | ran | LANG-007 | Sound for enums/bool/nesting (never accepted a non-exhaustive match); integer ranges that cover the whole type still need `_`; unreachable arms warned. |
| `let ... else`, `if let`, `while let` | Solid | ran | none | |
| Closures: capture by value, params, fields, `Vec`, returned, nested | Solid | ran | LANG-009 | Captured droppable values dropped exactly once in all shapes. |
| Fn items / variants as closures, fn pointers | Usable, with gaps | ran | LANG-009 | No coercion inside an array literal. |
| Moves and the move checker | Broken | ran | LANG-001 | Sound across statements, branches, loops, matches, closures, `defer`; unsound inside one statement (`(d, d)`, `f(d, d)`). |
| `#[copy]`, derived `.clone()` | Solid | ran | none | |
| Partial moves, destructuring | Solid | ran | none | Field moves rejected; destructuring drops the unbound parts at once. |
| References `&` / `&mut` (mutability only, by design) | Usable, with gaps | ran | LANG-006 | |
| Raw pointers, `unchecked`, built-ins (`size_of`, `type_name`, `forget`, ...) | Solid | ran | none | Every unchecked operation outside `unchecked` is rejected. |
| `Drop`, drop order, drops on `return`/`?`/`break`/`continue` | Solid | ran | none | The strongest part of the implementation. |
| Temporaries rules | Solid | ran | none | Match the documented rule in every case tried. |
| `defer` | Solid | ran | none | Interleaves with drops as documented, on all exits. |
| Debug allocator (`EBE_ALLOC`) | Usable, with gaps | ran | CORE-010 | Double free, foreign free, overrun caught with useful reports; write-after-free is missed in a short program. |
| Guard pages (`EBE_ALLOC=guard`) | Solid | ran | none | Caught the write-after-free that `debug` missed, at the access. |
| Leak reports (`EBE_LEAKS`) | Solid | ran | none | Reported exactly the deliberate leaks; no false reports across all probes. |
| `Result` / `Option` / `?`, automatic error wrapping | Solid | ran | none | Ambiguous wrapping and `?` in the wrong function are diagnosed. |
| `main` return types | Solid | ran | none | Locals are dropped before `Error: ..` is printed; exit codes right. |
| Derived `==`, ordering, hashing | Usable, with gaps | ran | LANG-011 | Correct except `<=`/`>=` on aggregates holding NaN. |
| `{}` / `{:?}` and format specs | Solid | ran | none | Compile-time checking of placeholders and spec/type agreement works. |
| `assert*`, `panic`, `unreachable`, `todo` | Solid | ran | none | |
| `#[track_caller]`, `caller_location()` | Solid | ran | none | |
| Panic messages and backtraces (`EBE_BACKTRACE`) | Usable, with gaps | ran | LANG-003, LANG-005 | Right on Cranelift; wrong function names on the LLVM back end; stack overflow dies silently. |
| `#[must_use]`, `#[deprecated]` | Solid | ran | none | |
| `#[inline]`, `#[optimize]` | Unverified | ran (accepted, same results) | none | Arguments validated; the effect on generated code was not inspected. |
| Warnings (unused variable/import, unneeded `mut`, unreachable) | Solid | ran | none | No warning for an unused private function. |
| Packages, `use`, `pub`, multi-file packages, import errors | Solid | ran | none | Private items, fields, methods and `..base` of private fields all enforced. |
| Diagnostics: messages and spans | Solid | ran | none | Type and ownership errors are precise, with notes for moves. |
| Diagnostics: parser recovery | Partial | ran | LANG-004 | One unsupported construct yields 6 to 30 errors, most of them noise. |
| `--format json` | Usable, with gaps | ran | none | Every line valid JSON; 26 of 47 diagnostics in a mixed file had `code: null` (docs promise codes only for some). |
| Nesting limit (512) | Solid | ran | LANG-004 | A sum of 600 terms is rejected, as documented; deep blocks add two bogus errors to the real one. |

**Part B: generics, traits, reflection, FFI, threads**

| Feature | Verdict | Checked | Findings | One-line note |
|---|---|---|---|---|
| Generic functions, structs, enums, impls; inference; monomorphisation | Usable, with gaps | ran | LANG-101, LANG-102, LANG-112 | Correct in every combination tried; a type that holds itself with a growing argument hangs the compiler |
| Turbofish | Usable, with gaps | ran | LANG-103 | Works on functions and on the enum (`Option::<u8>::None`); silently ignored on a variant (`Some::<i64>(5)` is an `Option<i32>`) |
| Bounds, `where` clauses, definition-site checking | Solid | ran | none | Missing bound, unmet bound, wrong arity all diagnosed well at the right place |
| Errors found at instantiation (`.clone()`, `type_info`, hashing, `dyn` compare in generic code) | Partial | ran | LANG-102 | Found only by `ebe build`, one at a time, without file or line; `ebe check` says "No errors found" |
| Inherent impls of generic types | Usable, with gaps | ran | LANG-113 | Only `impl<T> W<T>`; `impl W<f64>` is refused, not listed as a limit |
| Traits: declaration, default bodies, supertraits, `Self`, static functions | Solid | ran | none | Default methods calling overridden ones, `T::make()`, `Stat::zero()` by result type all correct |
| Trait type parameters and associated types | Usable, with gaps | ran | LANG-110, LANG-112 | Two levels of adapters work; solver gives up at 33 nested impls with a false message; no way to name `<X as Trait>::Item` |
| Impls for foreign/built-in types, coherence, overlap | Solid | ran | none | Conflicts, blanket impls and unused impl parameters are refused with clear messages |
| Method resolution (inherent vs trait, two traits, scope) | Solid | ran | none | Inherent first, ambiguity is an error naming both traits |
| `Trait::method` as a value | Broken | ran | LANG-104 | Type-checks, then `ebe build` fails with "function `sides` cannot be instantiated because it has errors" |
| Trait objects (`&dyn`, `&mut dyn`, `Box<dyn>`, `Arc<dyn>`), object safety, vtables of generic impls | Usable, with gaps | ran | LANG-105 | Dispatch and drops correct; conversion to `dyn` does not reach inside `Some(..)`, arrays, tuples or a function's result `if` |
| `Box`, `Deref`/`DerefMut`, `?Sized` user pointers | Solid | ran | none | Chains of three derefs, `Own<dyn Shape>`, index through `Box<Vec>` all correct |
| Operator traits (`Add`.., `Neg`, `Index`, `IndexMut`) on generic types | Solid | ran | none | Compound assignment, nested generic operands, moves of non-copy operands correct |
| Language traits (`Eq`, `Ord`, `Hash`, `Fmt`, `Clone`) and user overrides | Usable, with gaps | ran | LANG-106 | Overrides are honoured inside every container tried; an impl with a bound is accepted against the docs and ends in an internal error |
| `Drop` with generics, closures, trait objects | Solid | ran | none | Exactly-once drops through 34 iterator scenarios, closures in generic structs, `Box<dyn>` of generic holders |
| Iterators: `Iterator`, adapters, `for`, user iterators, `Box<dyn Iterator>` | Solid | ran | LANG-110 | Lazy, drop-correct; only the 33-adapter limit |
| Closures in generic code (stored, returned, composed) | Solid | ran | none | `compose`, counters, `Vec<\|i32\| -> i32>`, capture rules enforced |
| Zero-sized types in collections | Solid | ran | none | `Vec<Unit>`, `Map<Unit, ()>`, `Box<Unit>`, ZST with `Drop` all correct |
| Reflection: `#[reflect]`, `type_info`, attributes, generic types | Usable, with gaps | ran | LANG-107, LANG-102 | Descriptions, attributes, `#[cfg]`'d fields correct; `Box` cannot be described, `Set`/`Deque` are described as their private fields |
| `core::reflect` values: read, edit, build | Usable, with gaps | ran | LANG-114 | Replaced/refused/partial values dropped exactly once; `set_f64` on an `f32` stores `inf` |
| `#[cfg]` on items, impl/trait items, fields, variants; `[features]`; `feature_defines` | Usable, with gaps | ran | LANG-108 | Works and typos are errors; cannot be written on a match arm, a struct-literal field or a statement |
| `development_build()`, `debug_assertions()` | Solid | ran | none | `true true` in dev, `false false` in `--release` |
| `Send`/`Sync` checking, `send`/`sync` closures, statics, `#[thread_local]` | Solid | ran | none | about 40 attempts to smuggle a non-`Send` value or mutate in a `sync` closure were all refused with precise messages |
| Threads at run time (spawn, channels of `Box<dyn Job>`, `Arc<Mutex>`, pool, `par_map`) | Solid | ran | LANG-115 | Correct and leak-free on both back ends; the docs' channel example calls an undefined `drop_it` |
| FFI: `extern "C"`, scalars, small-integer extension, stack arguments | Solid (arm64 macOS) | ran | none | Checked against C; x86-64, Linux, Windows not run |
| FFI: structs by value, callbacks, function pointers | Solid (arm64 macOS) | ran | none | 31 shapes x 9 call paths, 0 failures on both back ends |
| FFI: variadics | Usable, with gaps | ran | LANG-115 | Integers and pointers correct; floats are accepted and work here although the docs say unsupported |
| `#[export]`, `#[link_name]`, `c".."`, `[native]` sources | Usable, with gaps | ran | LANG-111 | Work; two exports of one name give an internal code-generation error |
| Qualified paths to `core` subpackages in signatures | Usable, with gaps | ran | LANG-109 | `core::sync::Arc<i32>` is a type in a function body but "cannot find type" in a field, a static or a signature |
| `async` / `await` | Facade (documented) | ran | none | Reserved words only, as the limits list says; `async fn` gets the generic "expected an item" |

## Assessments

### Ownership, drops and cleanup
This is where a young language usually cheats, and Ebe does not. A counting `Drop` type was
pushed through early returns, `?` in the middle of call arguments / struct literals / tuple /
array literals, labelled `break` with a value, `continue` out of nested loops, moves in one
branch only, re-initialisation in loops, deferred initialisation, `..base` from temporaries and
in loops, destructuring with `..`, match arms that move different parts, closures capturing
droppable values (stored, returned, moved, conditionally created), field/element/deref
assignment, zero-sized droppable types and generics. Every value was dropped exactly once, in
a defensible order, identically on both back ends. A generated test (`langA/df01`) walks 32768
control-flow paths through one function and checks a live-object counter after each: zero
leaks, zero double drops. `let _ = value;` keeps the value to the end of the block (Rust drops
it at once); that is consistent with the docs' "binding the value uses it".

### The move checker
Across statements it is sound and its messages are good ("use of possibly moved value ...
moved on another path or in a previous loop iteration", with the move site as a note). It
rejected 30 of 31 illegal programs in the first batch and 22 of 22 in the second, and accepted
the legal re-initialisation patterns. The one miss is structural: all uses in a single MIR
statement are checked against the state before the statement, so naming the same non-copy
variable twice as a direct operand of one call or aggregate is accepted (LANG-001). That is
enough to write `fn dupe<T>(t: T) -> (T, T) { (t, t) }` in safe code.

### Numbers, casts, formatting
Wrapping arithmetic, masked shifts, truncating division, saturating float-to-int casts and all
the format specifiers behaved exactly as documented and identically on both back ends. The
only divergence from the "arithmetic wraps" rule is that constant expressions that overflow
are compile errors, which is reasonable. Float literals that overflow (`1e400`) are accepted as
`inf` without a word.

### Patterns and exhaustiveness
The exhaustiveness checker never accepted a non-exhaustive match in 24 attempts, including
nested options, tuples of enums and matches through references. It is conservative for
integers: ranges that cover the whole type still need a `_` arm. Array patterns and named
constants as range ends do not exist; that is a legitimate limit, but the parser falls apart
on them.

### Closures
Capture by value, closures in fields, `Vec`s, arrays, returned closures, closures returning
closures, closures taking and returning droppable values, fn items and enum variants as
closures all work. The documented limits (a closure cannot give a capture away; a nested
closure cannot take a non-copy variable from the enclosing function) are diagnosed clearly.

### Debug allocator, guard pages, leak reports
The reports are useful and accurate, and they did real work in this review (they are how
LANG-001 shows up for `String`). `EBE_ALLOC=guard` catches at the access what `debug` only
catches when a block leaves the quarantine, which for a short program is never.

### Panics and backtraces
Messages are precise and carry the source line. The backtrace is function names only (no
file:line per frame, closures show as `fn`). On the LLVM back end the names are wrong
(LANG-003). A stack overflow is a bare SIGSEGV, and because output to a pipe is buffered,
everything the program printed before it is lost too (LANG-005).

### Diagnostics
Semantic diagnostics are good: specific wording, tight spans, "did you mean" for fields and
names, notes for move sites, format strings checked at compile time. Syntax diagnostics are
the weak side: the parser has little recovery inside patterns and statements, so any construct
it does not know (a Rust habit such as a tuple struct, an array pattern, a `const` in a
function, a reserved word as a name) produces a burst of follow-on errors and never the one
sentence that would help.

### Packages and visibility
Multi-file packages, nested packages, `use` forms, aliases, `pub` on items/fields/methods,
private-field struct literals and `..base` across packages all behave as documented, with
clear errors.

### Generics and monomorphisation
Generic functions, structs, enums and impls behave as a Rust user expects, including
recursive generic enums behind `Box`, generic methods with their own parameters on generic
types, closures stored in generic structs and mapped (`Cb<T, R>::then<U>`), and trait impls
that recurse through `Vec<Option<W<T>>>`. A function that calls itself with a growing type
argument is stopped by an instantiation limit with a clear sentence. The same care is missing
for *types* that hold themselves with a growing argument: there the compiler loops and eats
memory (LANG-101). Errors that can only be known per instantiation are a weak spot of the
design as implemented (LANG-102).

### Traits, associated types, coherence
I could not make trait dispatch pick a wrong method. Diagnostics for the common mistakes
(missing bound, missing method, wrong signature, method not in trait, conflicting impls,
ambiguous method of two traits, object-unsafe trait) are short, located and tell what to do.
The documented limits (no blanket impl, no bounds on struct parameters, no bounds on trait
parameters) are all enforced with messages, none silently ignored. Gaps: the bound solver has
a hard depth of 32 and then says a false thing (LANG-110); an associated type of a type that
is not a type parameter has no spelling (LANG-112, in the notes of that finding); inherent
impls cannot be for one instantiation (LANG-113).

### Trait objects, `Box`, `Deref`
Vtables for impls on built-in types (`i32`, `str`, `String`, `[T]`, `Vec<T>`, `Option<T>`),
for generic impls with bounds, for traits with type parameters (`dyn Visitor<i32>` and
`dyn Visitor<str>` of one type) and for supertraits all dispatched correctly, and a
`Box<dyn Trait>` drops what it holds exactly once, also inside `Vec`, `Arc`, channels and
iterators. The weakness is where a value *becomes* a `dyn`: only directly at a typed `let`,
argument, result or field. One level of wrapping (`Some(Box::new(x))`) and the conversion is
off, which hits the very common `Option<Box<dyn Trait>>` field (LANG-105).

### Language traits and operators
User `Eq`, `Ord`, `Hash`, `Fmt` and `Clone` impls are used by the operator, by generic code
and inside `Option`, tuples, arrays, `Vec`, `Box`, `Result`, user structs and enums, `Map`
keys, `Set`, `sort`, `min`/`max`, `contains`. Hashing a type with `Eq` and no `Hash` is an
error. Operator traits on generic types, including compound assignment through `Index`,
work. The docs say these impls are written "without bounds"; the compiler accepts bounds and
then misbehaves (LANG-106).

### Iterators
Thirty-four iterator scenarios over a `Vec` of droppable values (take, skip, zip of unequal
lengths, early `break`, peekable, flat_map, partition, drain, boxed `dyn Iterator`, ..) left
no value alive and dropped none twice, on both back ends. User iterators, `for x in &mut it`,
adapters with associated types through two generic levels, and `collect` into `Vec`, `Map`,
`String`, tuples via `unzip` are correct. `flatten` wants items that are iterators, not
`Vec`s, and says so with four errors for one mistake; minor.

### Reflection
`type_info` data is right for generic structs, enums with explicit values, `#[cfg]`'d
fields and variants, attributes on types, fields and variants. `core::reflect` handled every
replace/refuse/partial-build case without a leak or double drop, with useful messages. It is
a real feature for plain data. It stops at `Vec`, `Map` and `Option`: `Box` is not
describable, so a recursive type cannot be `#[reflect]` at all, and `Set`, `Deque`, `Heap`
come out as their private fields (LANG-107).

### `#[cfg]` and features
Unknown keys, unknown `os` values and undeclared features are errors, so a typo does not
silently drop code. Features reach C through `feature_defines` and each feature set has its
own cache. The gap is that a field or a variant can be conditional but the code that has to
name it cannot (LANG-108).

### Threads
The `Send`/`Sync` checker is the strongest part of this area. I tried raw pointers in every
wrapper, `&mut`, `Cell` behind `&` and `Arc`, plain closures, guards, generic `T` and
`I::Item` without bounds, impls of a `: Send` trait for a non-`Send` generic holder, results
of `spawn`, statics, and sixteen ways of writing through a capture in a `sync` closure: all
refused, each with a message that names the field in the way. Programs with channels of
`Box<dyn Job>`, generic workers over `Arc<Mutex<Vec<T>>>`, a pool and `par_map` ran correctly
and leak-free with both back ends.

### FFI
A generated matrix (`langB/abi`) passes 31 struct shapes (integers of every width, HFAs of
1-4 floats and doubles, 5-float and 3/4-word structs passed in memory, mixed int/float,
pointers, `bool`) by value through: returned from C, passed to C, round trip, mixed with
scalars, after the registers are exhausted (three struct arguments on the stack between
`i8`/`i16`/`i32`), as arguments and result of an Ebe callback called from C, the same with
stack spill, an Ebe function through a function pointer, and a C function through a function
pointer. Every checksum matched C on both back ends. `langB/abi2` checks wrapped small
integers, Apple's packed stack arguments, callbacks returning `i8`/`u8`/`bool`, nested structs
and arrays in structs, variadics and `#[export]` called from C: all correct. Declarations the
ABI cannot express (`str`, enums, generic or non-copy structs, tuples, closures) are refused
at the declaration. Only arm64 macOS was run.

### `async`/`await` and other accepted-and-ignored syntax
`async` and `await` are reserved and refused as names; nothing pretends to work. I looked
for syntax that is accepted and ignored: unknown attributes, bounds on struct parameters,
bounds on associated types, `where` on a trait, unknown `#[cfg]` keys and `#[inline(always)]`
are all errors. The exceptions found are type arguments on an enum variant and on a built-in
method (LANG-103) and bounds on impls of the language traits (LANG-106).

## Findings

### LANG-001: The move checker accepts the same variable moved twice in one statement (double drop / double free in safe code)
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: critical
- Kind: bug
- Feature: Moves and the move checker
- Checked: ran

**Evidence**

`r001a/src/main.ebe`:

```ebe
struct D { id: i32 }
impl Drop for D { fn drop(&mut self) { println("drop {}", self.id); } }
struct Pair { a: D, b: D }
enum E { Two(D, D) }
fn take2(_a: D, _b: D) {}
fn main() {
    let a = D { id: 1 };
    take2(a, a);
    let b = D { id: 2 };
    let _t = (b, b);
    let c = D { id: 3 };
    let _p = Pair { a: c, b: c };
    let d = D { id: 4 };
    let _e = E::Two(d, d);
    let e = D { id: 5 };
    let _arr = [e, e];
    println("end of main");
}
```

`ebe run` (no error, no warning; same output with `--release --backend llvm`):

```text
drop 1
drop 1
end of main
drop 5
drop 5
drop 4
drop 4
drop 3
drop 3
drop 2
drop 2
```

Every value is dropped twice. With a heap-owning type, `r001b/src/main.ebe`:

```ebe
fn dupe<T>(t: T) -> (T, T) { (t, t) }
fn main() {
    let p = dupe(String::from("generic"));
    println("{} {}", p.0, p.1);
}
```

`ebe check` prints `No errors found.`. `ebe run`:

```text
generic generic
ebe: a block of 7 bytes was freed after it was freed
  allocation #1, at 0x102f25cc0
  allocated at:
    grow_buf
    grow_for
    reserve
    extend_copy
    push_str
    from
    main
  freed at:
    drop
    drop
    drop
    drop
  found at:
    drop
    drop
    drop
    drop
    main
```

(exit status 134). `ebe run --release --backend llvm` prints nothing and exits with status 133
(the C allocator aborts; the buffered output is lost).

What is and is not caught (from `langA/m04`): accepted are `(d, d)`, `take2(d, d)`,
`Pair { a: d, b: d }`, `[d, d]`, `[d, other, d]`, `E::Two(d, d)`, `[a, a]` for an array `a`.
Rejected correctly are the forms where the two moves land in different MIR statements:
`[[d], [d]]`, `[(d, 1), (d, 2)]`, `[Some(d), Some(d)]`, `v.push(d); v.push(d);`,
`(d.pass(), d.pass())`.

Cause: `crates/ebe-mir/src/analysis.rs:306-357`. `check` tests every use of a statement (or
terminator) against the state from before that statement, and only afterwards `apply` marks
the moved locals (lines 349-357; the fixpoint at 263-268 does the same). Two `Move` operands
of the same local in one `Rvalue::Aggregate` or one `Term::Call` therefore never see each
other.

**Expected**
`error: use of moved value` on the second operand, as for `take(d); take(d);`.

**Suggested direction**
In `check` (and nowhere else; the fixpoint result is unaffected), walk the uses of a
statement in order and treat a local as moved for the rest of that statement once a `Move`
use of it was seen: a second `Move` or any later read of the same local in the same
statement is an error. Make sure `uses` is produced in evaluation order for calls and
aggregates. Add the forms above to `crates/ebe-engine/tests/errors.rs`.

**Acceptance criteria**
- Each of `take2(d, d)`, `(d, d)`, `[d, d]`, `Pair { a: d, b: d }`, `E::Two(d, d)` for a
  non-copy `d` is rejected with "use of moved value `d`" and a note at the first operand.
- `fn dupe<T>(t: T) -> (T, T) { (t, t) }` is rejected.
- The same forms with a `#[copy]` type still compile.
- `d = take2(d, other)` and `(d, d2)` still compile.
- `r001a` and `r001b` no longer build.

**Size**: S
**Related**: none

### LANG-002: An aggregate constant whose array type uses a constant length is rejected with a wrong message
- Status: partly fixed. Checked at 6415328d on 2026-12-22. The reproduction passes. A length of `A.len()` or `N = M` still gives two errors instead of one.
- Severity: medium
- Kind: bug
- Feature: Aggregate consts
- Checked: ran

**Evidence**

```ebe
const LEN: usize = 4;
const ARR: [i32; LEN] = [3, 3, 3, 3];
fn main() { println("{:?}", ARR); }
```

`ebe run`:

```text
error: this is a value of a struct, tuple or array, where a number, `bool`, `char` or `str` is wanted
 --> src/main.ebe:2:7
  |
2 | const ARR: [i32; LEN] = [3, 3, 3, 3];
  |       ^^^

error: `LEN` is not a constant
 --> src/main.ebe:2:12
  |
2 | const ARR: [i32; LEN] = [3, 3, 3, 3];
  |            ^^^^^^^^^^

error: build failed with 2 errors
```

Variants tried (replace line 2):
- `const ARR: [i32; 4] = [3; LEN];` works; `const ARR: [i32; 2 * 2] = [1,2,3,4];` works.
- `static ARR: [i32; LEN] = [3, 3, 3, 3];` works; `let a: [i32; LEN] = ..` works.
- `struct S { a: [i32; LEN] } const ARR: S = S { a: [1,2,3,4] };` works.
- `type Row = [i32; LEN]; const ARR: Row = [3, 3, 3, 3];` fails (first error only).
- `const ARR: ([i32; LEN], u8) = ([3, 3, 3, 3], 1);` and `const ARR: Option<[i32; LEN]> = ..`
  fail with ``a constant cannot be a `{unknown}` `` plus `` `LEN` is not a constant ``.

So the type written on a `const` item is resolved in a context where other constants are not
visible (cause is a guess: the const's type is lowered before/without the constant table that
array lengths in other positions use; look at how `crates/ebe-sema/src/consteval.rs` is
reached from const-item type lowering). `docs/language/basics.md` says "An array length is a
constant expression too" and shows aggregate array constants, without this exception.

**Expected**
The constant compiles and prints `[3, 3, 3, 3]`.

**Suggested direction**
Resolve constant array lengths in the declared type of a `const` item the same way as in a
`static` item's type; constants may refer to each other in any order, so this needs the same
cycle handling scalar constants already have.

**Acceptance criteria**
- `r002` prints `[3, 3, 3, 3]`.
- The alias, tuple and `Option` variants above compile.
- `const A: [u8; A.len()]`-style self reference (or `const N: usize = M; const M: usize = N;`
  used as a length) is one clear error, not a hang.
- `{unknown}` no longer appears in a diagnostic for these inputs.

**Size**: S
**Related**: none

### LANG-003: Panic backtraces name the wrong functions on the LLVM back end
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes. Both back ends were run, in development and release builds.
- Severity: medium
- Kind: bug
- Feature: Panic messages and backtraces
- Checked: ran

**Evidence**

```ebe
fn unrelated(x: i32) -> i32 { println("unrelated {}", x); x + 1 }
fn inner(v: &Vec<i32>, i: usize) -> i32 { v[i] }
fn middle(v: &Vec<i32>) -> i32 { inner(v, 7) + 1 }
fn main() {
    unrelated(1);
    let v: Vec<i32> = Vec::new();
    println("{}", middle(&v));
}
```

`ebe run` (Cranelift) is right:

```text
unrelated 1
panic at src/main.ebe:2: index out of bounds: the length is 0 but the index is 7
stack backtrace:
   0: inner
   1: middle
   2: main
```

`ebe run --backend llvm` (development build, LLVM):

```text
unrelated 1
panic at src/main.ebe:2: index out of bounds: the length is 0 but the index is 7
stack backtrace:
   0: middle
   1: middle
   2: main
```

`EBE_BACKTRACE=1 ebe run --release --backend llvm`:

```text
unrelated 1
panic at src/main.ebe:2: index out of bounds: the length is 0 but the index is 7
stack backtrace:
   0: grow_buf
   1: start
```

`EBE_BACKTRACE=1 ebe run --release` (Cranelift release) is right (`inner`, `middle`, `main`).
In a larger probe (`langA/bt01`) the LLVM release list was `lose`, `main`, where `lose` was a
function that had already returned. `docs/getting-started.md` ("A panic says where it
happened ... `EBE_BACKTRACE=1` asks for it in a `--release` build too") promises the list.

Cause is a guess: `core/rt.ebe` `walk_stack` (line 326) passes each return address unchanged
to `frame_name` -> `dladdr` (line 362). LLVM places the call to the noreturn panic function
last in a function (or in a cold tail), so the return address is the first byte of the next
symbol; the usual fix is to look up `address - 1` for every frame but the first. In release
builds inlining and internal symbols make the remaining frames approximate.

**Expected**
The frame list names functions that are actually on the stack, or says that names are
unavailable; never a function that is not a caller.

**Suggested direction**
Symbolise `return address - 1`. For LLVM release, either keep frame pointers and symbols for
Ebe functions when the list is asked for, or print the documented caveat ("inlined functions
are not listed") instead of unrelated names.

**Acceptance criteria**
- `ebe run --backend llvm` on `bt02` prints `inner`, `middle`, `main`.
- `EBE_BACKTRACE=1 ebe run --release --backend llvm` prints no function that is not on the
  call path (`main` alone is acceptable when the rest is inlined).
- A test compares the frame list of a panic in a three-function chain on both back ends.

**Size**: S
**Related**: LANG-005

### LANG-004: One unsupported construct produces a cascade of unrelated syntax errors, and never says what is unsupported
- Status: partly fixed. Checked at 6415328d on 2026-12-22. The four reproductions pass. `-> impl Trait`, lifetimes, `&dyn Fn(..)` and `mod util;` still give a cascade (finding M1 of the polish plan).
- Severity: medium
- Kind: usability
- Feature: Diagnostics: parser recovery
- Checked: ran

**Evidence**

(a) Array pattern, `r004a/src/main.ebe`:

```ebe
fn f(a: [i32; 2]) -> i32 {
    match a { [1, x] => x, [_, _] => 0 }
}
fn main() { println("{}", f([1, 2])); }
```

`ebe check` reports 18 errors. Their messages, counted: 8 x "expected an expression",
2 x "expected `=>`", and one each of "expected a pattern", "mismatched pattern: expected
`[i32; 2]`, found a literal of type `i32`", "expected `,`", "expected `;`", "expected `]`",
"cannot find `x` in this scope; did you mean `a`?", "mismatched types: expected `()`, found
`[_; 0]`", "expected an item (`fn`, `struct`, ...)".

(b) A constant inside a function (a documented limit), `r004b/src/main.ebe`:

```ebe
fn main() {
    const X: i32 = 1;
    println("{}", X);
}
```

6 errors: 2 x "cannot find `X` in this scope", "cannot find `i32` in this scope",
"expected `;`", 2 x "expected an expression". None says that a constant is declared in the
file, which is what `docs/language/formatting-and-limits.md` tells the reader.

(c) A tuple struct and a reserved word as a name, `r004c/src/main.ebe`:

```ebe
struct Wrap(i32);
fn main() {
    let async = 1;
    println("{}", async);
}
```

12 errors, starting with "expected `{`" at `(`, then "expected an item ..." three times,
"expected a pattern", "expected `;`", "expected `)`", four "expected an expression" and a
"format string has 1 placeholder(s) but 0 argument(s) were supplied".

(d) A named constant as the end of a range pattern, `r004d/src/main.ebe`:

```ebe
const LIM: i32 = 10;
fn f(x: i32) -> i32 { match x { 0..=LIM => 2, _ => 0 } }
fn main() { println("{}", f(3)); }
```

13 errors. The second one is the useful one ("a range pattern needs integer or character
literals at both ends"); the first is a false "non-exhaustive patterns" on a match that has a
`_` arm, and eleven more follow ("expected the end of the range", "expected `,`", 4 x
"expected an expression", 2 x "mismatched types: expected `()`, found `i32`", ...).

Also seen: 200 nested `{ if s >= 0 { .. } }` blocks give the correct "nested too deeply"
error preceded by ``cannot find `` in this scope; did you mean `s`?`` (an empty name) and
followed by "expected `{`" (`langA/dp03` before it was shrunk).

Cause is a guess (`crates/ebe-syntax/src/parser.rs` was not traced): pattern and statement parsing report
an error and return without consuming to a synchronisation point (`,`/`=>` in an arm, `;` or
`}` in a block), so the rest of the construct is re-parsed as expressions and then as items.

**Expected**
One error per mistake, naming the construct when it is a known non-feature: "array patterns
are not supported", "a constant cannot be declared inside a function; declare it in the
file", "`async` is a reserved word", "tuple structs are not supported; name the fields".

**Suggested direction**
Add recovery sets: after a failed pattern skip to the arm's `=>` or `,` at the same bracket
depth; after a failed statement skip to `;` or the closing `}`; after a failed item skip to
the next item keyword at depth 0. Recognise the handful of Rust shapes above explicitly, since
the docs themselves say agents and Rust users write them. Suppress semantic errors inside a
node that failed to parse.

**Acceptance criteria**
- Each of `r004a` to `r004d` reports exactly one error, and it names the unsupported
  construct.
- `r004d` no longer reports "non-exhaustive patterns".
- No diagnostic contains an empty name (``cannot find `` ``).
- A file with one such mistake in function `a` and a type error in function `b` reports both.

**Size**: M
**Related**: none

### LANG-005: A stack overflow ends a development build with a bare SIGSEGV and loses the output printed before it
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes. A spawned thread was run too.
- Severity: medium
- Kind: usability
- Feature: Panic messages and backtraces
- Checked: ran

**Evidence**

```ebe
fn rec(n: i64) -> i64 { if n == 0 { 0 } else { 1 + rec(n - 1) } }
fn main() {
    println("start");
    println("{}", rec(100000000));
}
```

`ebe run > out.txt 2>&1; echo $?` (development build): `out.txt` is empty, status 139. No
"start", no message, no backtrace. `ebe run --release --backend llvm` prints `start` and
`100000000` (the recursion is optimised away), so the two builds differ in observable
behaviour. With the default 8 MiB stack the development build overflows between 100000 and
400000 frames of this function. The same silent death happens when a long `Box` list is
dropped: `struct Node { next: Option<Box<Node>>, v: i32 }` with 200000 nodes built in a loop
exits 139 at the end of `main` in a development build (`langA/al01`, last program run there)
and works in LLVM release.

The docs say a program ended by a signal loses buffered output; they say nothing about stack
overflow, and every other runtime failure in this area (index, division, unwrap, allocator
misuse) gets a message with a location.

**Expected**
`panic: stack overflow` (ideally with the innermost frames), after the buffered output was
written.

**Suggested direction**
Install a SIGSEGV/SIGBUS handler on an alternate stack at startup in development builds (the
guard-page allocator already handles faults on its own pages): when the fault address is
within the guard region of the thread's stack, flush stdout, print "stack overflow in
`<function>`" and abort. Document the recursion depth limit and the recursive drop of long
linked structures.

**Acceptance criteria**
- `so01` in a development build prints `start`, then a message containing "stack overflow",
  and exits with the status other panics use.
- The same on a thread started with `thread::spawn`.
- A null raw-pointer read still reports as it does today (not as a stack overflow).

**Size**: M
**Related**: LANG-003

### LANG-006: Gaps in mutability and duplicate-name checks
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: bug
- Feature: `let`, `mut`, mutability checking
- Checked: ran

**Evidence**

```ebe
struct P { x: i32 }
impl P { fn s4(self) -> i32 { self.x = 7; self.x } }
fn n15(r: &&mut i32) { **r = 6; }
fn dup(a: i32, a: i32) -> i32 { a }
fn main() {
    let x; x = 1; x = 2;
    let mut v = 5; let m = &mut v; n15(&m);
    let (b, b) = (10, 20);
    println("{} {} {} {} {}", x, v, P { x: 1 }.s4(), dup(1, 2), b);
}
```

`ebe run` compiles without an error and prints `2 6 7 2 20` (same on LLVM release). Five
things are accepted that the rules in `docs/language/ownership.md` and `basics.md` (and the
checks the compiler applies elsewhere) forbid:
1. `let x; x = 1; x = 2;`: a second assignment to a variable not declared `mut`.
2. `self.x = 7` in a method taking `self` (not `mut self`); the same assignment to a by-value
   parameter `p: P` is rejected ("cannot assign to `p`: it is not declared `mut`").
3. `**r = 6` through `&&mut i32`: writing through a shared reference.
4. `fn dup(a: i32, a: i32)`: two parameters with one name (the second wins).
5. `let (b, b) = ..`: one name bound twice in a pattern.

27 other illegal mutations in `langA/mu01` were rejected correctly.

**Expected**
An error for each of the five.

**Suggested direction**
(1) track "definitely assigned once" for deferred `let` in the existing init analysis;
(2) treat `self` like any other non-`mut` binding; (3) when checking an assignment through a
chain of derefs, require every reference on the path to be `&mut`; (4, 5) reject duplicate
names when collecting the bindings of a parameter list or a pattern.

**Acceptance criteria**
- Each of the five lines is rejected with a message in the style of the existing ones.
- `let x; if c { x = 1; } else { x = 2; }` still compiles.
- `fn f(mut self)` followed by `self.x = 7` compiles.

**Size**: S
**Related**: none

### LANG-007: Integer range patterns that cover the whole type are reported as non-exhaustive
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: missing capability
- Feature: Exhaustiveness checking
- Checked: ran

**Evidence**

```ebe
fn half(x: u8) -> i32 { match x { 0..=127 => 1, 128..=255 => 2 } }
fn main() { println("{}", half(200)); }
```

```text
error: non-exhaustive patterns: not all possible values are covered; add a `_` arm
 --> src/main.ebe:1:31
```

The same for `i8` with `-128..=-1` and `0..=127`, and for a single range spanning all of
`i64` or `u64`. The checker is sound (it never accepted a gap such as `0..=100` plus
`102..=255`), only incomplete; it appears that `crates/ebe-sema/src/exhaust.rs` treats integer and `char`
patterns as never covering the type (cause is a guess). The docs say only "`match` must be exhaustive".

**Expected**
Either the match compiles, or the docs say that integer, `char` and `str` matches always
need a `_` arm.

**Suggested direction**
Interval arithmetic over the integer type's range in `exhaust.rs` (sort the ranges, check
the union is the whole domain); or document the rule and name the first uncovered value in
the message when there is a real gap.

**Acceptance criteria**
- `r007` compiles and prints `2`, or `docs/language/structs-enums-closures.md` states the
  rule.
- `match x { 0..=100 => .., 102..=255 => .. }` on a `u8` is still rejected, and the message
  names `101`.

**Size**: S
**Related**: none

### LANG-008: A float literal too large for its type is silently infinity
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: bug
- Feature: Primitive types, integer/float literals
- Checked: ran

**Evidence**

```ebe
fn main() {
    let y = 1e400;
    let z = 1e39f32;
    println("{} {}", y, z);
}
```

`ebe run` prints `inf inf` with no diagnostic (both back ends). Integer literals in the same
position are checked ("literal out of range for `u8`").

**Expected**
"literal out of range for `f64`" / "for `f32`"; `f64::INFINITY` exists for those who mean it.

**Suggested direction**
After parsing the literal, error when the result is infinite and the text was finite. Also
decide about literals that underflow to zero (`1e-400` prints `0.0`); a warning would do.

**Acceptance criteria**
- Both lines are errors; `1.7976931348623157e308` and `3.4028235e38f32` still compile.

**Size**: S
**Related**: none

### LANG-009: A named function is not accepted as a closure inside an array literal
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: bug
- Feature: Fn items / variants as closures
- Checked: ran

**Evidence**

```ebe
fn inc(x: i32) -> i32 { x + 1 }
fn main() {
    let one: |i32| -> i32 = inc;
    let fs: [|i32| -> i32; 2] = [inc, |x: i32| x * x];
    println("{} {} {}", one(1), fs[0](5), fs[1](5));
}
```

```text
error: mismatched types: expected `[|i32| -> i32; 2]`, found `[fn(i32) -> i32; 2]`
 --> src/main.ebe:4:33
  |
4 |     let fs: [|i32| -> i32; 2] = [inc, |x: i32| x * x];
  |                                 ^^^^^^^^^^^^^^^^^^^^^

error: mismatched types: expected `fn(i32) -> i32`, found `|i32| -> i32`
 --> src/main.ebe:4:39
```

Line 3 (direct binding), passing `inc` as an argument, and `vec.push(inc)` all work, so the
conversion exists but the expected element type is not pushed into the elements of an array
literal (the element type is taken from the first element instead). The docs say "A named
function or an enum variant can be passed where a closure is expected".

**Expected**
Compiles and prints `2 6 25`.

**Suggested direction**
When an array literal is checked against an expected `[T; N]`, check each element against
`T` (and likewise tuple elements and struct fields, if they have the same gap).

**Acceptance criteria**
- `r009` prints `2 6 25`.
- `let t: (|i32| -> i32, i32) = (inc, 1);` compiles.

**Size**: S
**Related**: none

### LANG-011: `<=` and `>=` are true for an aggregate compared with itself when it holds NaN
- Status: fixed. Checked on 2026-12-23. The reproduction prints `false false false false` then `false false` on both back ends. Tests in `tests/lang/src/basics/unordered_test.ebe` pass.
- Severity: low
- Kind: bug
- Feature: Derived `==`, ordering, hashing
- Checked: ran

**Evidence**

```ebe
#[copy] struct P { x: f64, y: i32 }
fn rec(n: i64) -> i64 { if n == 0 { 0 } else { 1 + rec(n - 1) } }
fn main() {
    let nan = f64::NAN; let p = P { x: nan, y: 1 };
    println("{} {} {} {}", nan <= nan, nan >= nan, p <= p, p >= p);
    println("{} {}", (nan, 1) <= (nan, 1), [nan] >= [nan]);
    println("{}", rec(100000));
}
```

`ebe run` (both back ends) prints:

```text
false false true true
true true
100000
```

For the same struct `p == p` is `false` and `p < p` is `false` (`langA/eq01`), so `p <= p`
being `true` contradicts both; on the bare float all four comparisons are `false`. The
derived `<=` appears to be computed as "not `>`".

**Expected**
`false false false false` and `false false`: an aggregate whose deciding field is unordered
is neither `<=` nor `>=`.

**Suggested direction**
Derive `<=`/`>=` from a three-way-or-unordered comparison of the fields instead of negating
the opposite strict comparison; or document that derived ordering on values holding NaN is
unspecified.

**Acceptance criteria**
- The program prints `false false false false` then `false false`.
- Ordering of aggregates without NaN is unchanged (`tests/lang/src/basics/ordering_test.ebe`
  still passes).

**Size**: S
**Related**: none

### LANG-012: The first program in `README.md` ("A quick taste") does not compile

- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: medium
- Kind: docs mismatch
- Feature: Documentation examples (README)
- Checked: ran

**Evidence**

`README.md`, section "A quick taste" (line 42 onwards), pasted unchanged into
`src/main.ebe` of a project made with `ebe new` (only the output path shortened to
`out.txt`):

```ebe
use core::io;

enum AppError { Parse(ParseError), Io(io::Error) }
enum ParseError { Empty, BadDigit(u8) }

fn parse(s: str) -> Result<i32, ParseError> {
    if s.len() == 0 { return Err(ParseError::Empty); }
    let mut n = 0;
    for b in s.bytes() {
        if b < 48 || b > 57 { return Err(ParseError::BadDigit(b)); }
        n = n * 10 + (b - 48) as i32;
    }
    Ok(n)
}

fn main() -> Result<(), AppError> {
    let n = parse("123")?;                 // ParseError becomes AppError::Parse
    let mut v: Vec<i32> = Vec::new();
    defer println("done");
    v.push(n);
    println("n = {}, v = {}", n, v);
    fs::write_str("out.txt", "hi")?; // io::Error becomes AppError::Io
    Ok(())
}
```

```text
$ ebe check
error: cannot find type or package `fs`
  --> src/main.ebe:22:5
   |
22 |     fs::write_str("out.txt", "hi")?; // io::Error becomes AppError::Io
   |     ^^

error: build failed with 1 error
```

With the first line changed to `use core::{fs, io};` it builds and prints
`n = 123, v = [123]` and `done`. The examples under `docs/` are compiled by
`crates/ebe-engine/tests/docs.rs`; the README is not among the files that test reads, which
is how the first program a visitor copies came to be the one that fails.

**Expected**
The README program compiles and runs as printed.

**Suggested direction**
Fix the import, and add `README.md` to the files whose `ebe` blocks the documentation test
compiles.

**Acceptance criteria**
- The block builds unchanged in a fresh `ebe new` project.
- The documentation test fails if a README `ebe` block stops compiling.

**Size**: S
**Related**: LANG-013

### LANG-013: The error-handling example in `docs/language/errors.md` calls `io::read_file`, which does not exist

- Status: fixed. Checked at 6415328d on 2026-12-22. Test `crates/ebe-engine/tests/docs.rs` passes. No page names `io::read_file`.
- Severity: low
- Kind: docs mismatch
- Feature: Documentation examples (language reference)
- Checked: ran (searched `core/`; the fragment is not a complete program)

**Evidence**

`docs/language/errors.md:15-22`:

```ebe
enum AppError { Parse(ParseError), Io(io::Error) }

fn load(path: str) -> Result<i32, AppError> {
    let text = io::read_file(path)?;     // io::Error   -> AppError::Io
    let n = parse(text.as_str())?;       // ParseError  -> AppError::Parse
    Ok(n)
}
```

`grep -rn "fn read_file" core/` finds only `zip::Archive::read_file` (`core/zip/zip.ebe`).
The function that reads a text file is `core::fs::read_to_string`. A reader who completes
the fragment gets an unknown-function error on the line that is meant to teach `?`.

**Expected**
The example names functions that exist.

**Suggested direction**
Use `fs::read_to_string(path)?`, and make the fragment a complete program so that the
documentation test compiles it.

**Acceptance criteria**
- The example, completed with `parse` and `main`, compiles.
- No `ebe` block under `docs/language/` names `io::read_file`.

**Size**: S
**Related**: LANG-012

### LANG-101: A type that holds itself with a larger type argument hangs the compiler and exhausts memory
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: critical
- Kind: bug
- Feature: Generic functions, structs, enums, impls; inference; monomorphisation
- Checked: ran

**Evidence**

`poly_rec_type/src/main.ebe`:
```ebe
enum L<T> { N(T, Box<L<Vec<T>>>), E }

fn main() {
    let l: L<i32> = L::E;
    match l {
        L::E => println("e"),
        L::N(_, _) => println("n"),
    }
}
```
`ebe check` (and `ebe run`, either back end) never returns. The daemon process of the project
runs at 100% CPU and grows without bound: 4.5 GB resident after 20 seconds, 22 GB after 5.5
minutes in one run, when I killed it; the client then prints
```text
error: the daemon closed the connection before replying
```
WARNING for whoever re-runs this: watch the `ebe daemon start --root .../poly_rec_type`
process and kill it by pid after a few seconds. Do not try the tuple variant unattended:
`struct S<T> { v: T, next: Vec<S<(T, T)>> }` with `let s = S { v: 1, next: Vec::new() };`
reached 24 GB in 10 seconds.

Declaring the type without using it is accepted (`No errors found.`); any use
(`let l: L<i32> = L::E;`) triggers the loop. Also reproduced with
`struct S<T> { v: T, next: Option<Box<S<Option<T>>>> }`. The loop is in the front end, since
`ebe check` shows it. For generic *functions* the compiler has a limit
(`crates/ebe-mir/src/mono.rs:857`, "reached the instantiation limit ..."), and that message
even has a wording for "a type that holds itself with a larger type argument each time", but
it is only reached for `type_info`; which walk in `ebe-sema` loops is a guess (candidates: the
`Send`/`Sync`/copy/needs-drop walks over a type's fields; the one in
`crates/ebe-sema/src/traits.rs:272` stops at depth 64, which a doubling type such as `(T, T)`
makes astronomically large).

**Expected**
An error at the type or at its first use, as for the function case. An editor running the
language server on a file with such a type must not take the machine down.

**Suggested direction**
Give every recursive walk over the fields of an instantiated type a depth/seen budget keyed
on the type constructor, not only on the full type, and turn exceeding it into the existing
"a type that holds itself with a larger type argument each time has no end" error with the
span of the field. Independently, give the daemon a memory or work ceiling per request.

**Acceptance criteria**
- `ebe check` on the file above ends within a second with one located error.
- The `Option<Box<S<Option<T>>>>` and `Vec<S<(T, T)>>` variants do too.
- A legitimately recursive type (`enum List<T> { End, Node(T, Box<List<T>>) }`) still compiles.
- A test in `tests/lang` or the sema tests covers it.

**Size**: M
**Related**: LANG-102

### LANG-102: Errors found at instantiation have no location, stop at the first one, and `ebe check` does not find them
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: high
- Kind: usability
- Feature: Errors found at instantiation
- Checked: ran

**Evidence**

`mono_errors/src/main.ebe`:
```ebe
struct Handle { fd: i32 }
impl Drop for Handle { fn drop(&mut self) {} }

fn dup<T>(t: &T) -> T { t.clone() }
fn dup_twice<T>(t: &T) -> (T, T) { (dup(t), dup(t)) }

fn main() {
    let h = Handle { fd: 3 };
    let pair = dup_twice(&h);          // `Handle` has a destructor and no `impl Clone`
    println("{}", pair.0.fd);
}
```
```text
$ ebe check
No errors found.
$ ebe run            (same with --release --backend llvm)
error: cannot clone a value of type `Handle`: `Handle` has a destructor and no `impl Clone`
error: build failed with 1 error
```
No file, no line, no "in `dup`, called from `dup_twice`, called from `main`". The same shape
for every check the language postpones to instantiation (all run; probes in `langB/snips`):
- `type_info::<T>()` of a type that is not `#[reflect]` (`l1.ebe`):
  `error: cannot describe the type `Vec<Plain>`: `Plain` is not marked `#[reflect]``
- hashing a type with `Eq` and no `Hash` through a generic function (`l2.ebe`):
  `error: cannot hash a value of type `Option<K>`: ...`
- comparing through `fn cmp<T: ?Sized>(a: &T, b: &T) -> bool { *a == *b }` with a `dyn`:
  `error: cannot compare values of type `dyn Sh`: ...`
- the instantiation limit (`e1.ebe`): `error: reached the instantiation limit while instantiating `deep`: ...`
- LANG-104 and LANG-106 below are reported the same way.
When a program has several such errors only the first is printed. The docs present this as
a feature ("checked when the function is used with a concrete type, as for `.clone()`",
`docs/language/reflection.md`), and `docs/language/generics-and-traits.md` says "`T: Clone`
holds for every type that can be cloned", but in a program of any size an error without a
position, that the editor and `ebe check` never show, costs real time: the type named is
often not the one the user wrote (`Option<K>`), and the generic function may be in a
dependency.

**Expected**
The error names the place in user code that asked for the instantiation (and ideally the
chain of generic functions down to the operation), all such errors are reported, and
`ebe check` reports them too.

**Suggested direction**
Carry the span of the call that requested an instance (and its parent instance) in the
monomorphisation work list (`crates/ebe-mir/src/mono.rs`), and report through the normal
diagnostic type instead of `Err(String)`. Run instance collection (without code generation)
as part of `ebe check` and the daemon's diagnostics. Longer term, `T: Clone`/reflectable as a
real bound would move these to definition sites.

**Acceptance criteria**
- The program above reports `src/main.ebe:9` (the `dup_twice(&h)` call) and mentions `dup`.
- Two independent instantiation errors in one program are both reported.
- `ebe check` exits non-zero with the same errors.
- The reflect, hash, `dyn` comparison and instantiation-limit variants have locations too.

**Size**: L
**Related**: LANG-104, LANG-106, LANG-101

### LANG-103: Type arguments on an enum variant are silently ignored: `Some::<i64>(5)` is an `Option<i32>`
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: high
- Kind: bug
- Feature: Turbofish
- Checked: ran

**Evidence**

`variant_turbofish/src/main.ebe`:
```ebe
fn type_name_of<T>(_t: &T) -> str { type_name::<T>() }
fn first<T>(a: T, _b: T) -> T { a }

fn main() {
    let y = Option::<u8>::None;            // works: the type arguments on the enum
    let z = Some::<i64>(5);                // type arguments on the variant
    let big = Some::<u8>(100000);
    let f = first::<i64>(1, 2);            // works on a function
    println("{} {} {} {}", type_name_of(&y), type_name_of(&z), type_name_of(&f), size_of::<Option<i64>>());
    println("{} {}", big, type_name_of(&big));
}
```
`ebe run`, both back ends, no warning:
```text
Option<u8> Option<i32> i64 16
Some(100000) Option<i32>
```
`z` was asked to be an `Option<i64>` and is an `Option<i32>`; `Some::<u8>(100000)` holds
100000. Adding `let x = None::<u64>;` gives
`error: cannot infer the type of `x`; add a type annotation`, which shows the arguments are
dropped rather than applied. The same for a user enum (`E::A::<i64>(5)`, `snips/tf1.ebe`) and
for `Ok::<i16, str>(1)`. A built-in method takes and ignores them as well:
`"abc".len::<u8>()` compiles. By contrast `plain::<i32>()` on a non-generic function, on a
method (`d.get::<String>()`) and on a constructor function (`W::new::<u8>(5)`) are errors
("takes 0 generic argument(s) but 1 were supplied"). Cause not located (path resolution of a
variant in `crates/ebe-sema/src/check/expr.rs`/`call.rs` is a guess).

**Expected**
Either `Some::<i64>(5)` means `Option::<i64>::Some(5)` (as in Rust, and as someone coming
from Rust will write), or it is an error that says to write `Option::<i64>::Some(5)`. Never
a different type than the one written.

**Suggested direction**
When a path that resolves to an enum variant carries generic arguments on its last segment,
apply them to the enum's parameters (and reject them if the enum segment also has some).
Reject generic arguments on built-in methods that take none.

**Acceptance criteria**
- `type_name_of(&Some::<i64>(5))` is `Option<i64>`, or the expression is a located error.
- `let x = None::<u64>;` compiles (or gets the same error), likewise `Ok::<i16, str>(1)`.
- `Some::<u8>(100000)` is "literal out of range for `u8`" or the error above.
- `"abc".len::<u8>()` is an error.

**Size**: S
**Related**: none

### LANG-104: A trait method named through the trait (`Shape::sides`) used as a value passes the checker and fails the build without a location
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes. Both back ends were run.
- Severity: medium
- Kind: bug
- Feature: `Trait::method` as a value
- Checked: ran

**Evidence**

`trait_fn_value/src/main.ebe`:
```ebe
trait Shape { fn sides(&self) -> i32; }
struct Circle { r: f64 }
impl Shape for Circle { fn sides(&self) -> i32 { 0 } }

fn main() {
    let mut cs: Vec<Circle> = Vec::new();
    cs.push(Circle { r: 1.0 });
    let sides: Vec<i32> = cs.iter().map(Shape::sides).collect();
    println("{}", sides);
}
```
```text
$ ebe check
No errors found.
$ ebe run            (same with --release --backend llvm)
error: function `sides` cannot be instantiated because it has errors
error: build failed with 1 error
```
`sides` has no errors. `cs.iter().map(Circle::sides)` and `.map(|c| Shape::sides(c))` work
(`snips/q2.ebe`); `let f: |&Circle| -> i32 = Shape::sides;` and `let mk: || -> Circle =
Shape::unit;` fail the same way (`snips/q3.ebe`, `q4.ebe`). The docs allow a named function
where a closure is expected and allow `Shape::area(&c)` as a call, so the combination is
natural. Cause: `crates/ebe-mir/src/mono.rs:1144-1148` looks for the body of the function id,
which for a trait method named through the trait is the bodiless declaration; the impl for
the now-known `Self` is never selected.

**Expected**
`Shape::sides` as a value resolves to the impl for the type the context fixes, as the call
form does, or the checker refuses it with a located message that suggests `Circle::sides` or
a closure.

**Suggested direction**
In the lowering of a path-to-function value, route trait-method paths through the same impl
selection used for `Shape::sides(&c)` calls once `Self` is inferred; if `Self` stays unknown,
report "cannot tell which type's `sides` is meant" at the path.

**Acceptance criteria**
- The program prints `[0]` with both back ends, or `ebe check` reports a located error.
- `let mk: || -> Circle = Shape::unit;` likewise.
- The message "cannot be instantiated because it has errors" no longer appears for a
  program whose `ebe check` is clean.

**Size**: S
**Related**: LANG-102

### LANG-105: A value becomes a `dyn` only at the outermost expression: not inside `Some(..)`/`Ok(..)`, arrays, tuples, or an `if`/`match` that is a function's result
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes. Both back ends were run.
- Severity: medium
- Kind: usability
- Feature: Trait objects
- Checked: ran

**Evidence**

`dyn_coerce/src/main.ebe`:
```ebe
trait Shape { fn area(&self) -> f64; }
struct Circle { r: f64 }
struct Square { side: f64 }
impl Shape for Circle { fn area(&self) -> f64 { 3.0 * self.r * self.r } }
impl Shape for Square { fn area(&self) -> f64 { self.side * self.side } }

// 1. `if`/`else` as the result of a function that returns a `dyn` type
fn pick(round: bool) -> Box<dyn Shape> {
    if round { Box::new(Circle { r: 1.0 }) } else { Box::new(Square { side: 2.0 }) }
}
// 2. `match` as the result
fn pick_match(n: i32) -> Box<dyn Shape> {
    match n { 0 => Box::new(Circle { r: 1.0 }), _ => Box::new(Square { side: 2.0 }) }
}
struct Scene { extra: Option<Box<dyn Shape>>, refs: [&dyn Shape; 2] }

fn main() {
    let circle = Circle { r: 1.0 };
    let square = Square { side: 2.0 };
    // documented to work, and does:
    let a: &dyn Shape = if true { &circle } else { &square };
    // 3. the same with `match`
    let b: &dyn Shape = match 1 { 0 => &circle, _ => &square };
    // 4. inside `Some(..)` / `Ok(..)`
    let c: Option<Box<dyn Shape>> = Some(Box::new(Circle { r: 1.0 }));
    let d: Result<Box<dyn Shape>, String> = Ok(Box::new(Circle { r: 1.0 }));
    let e: Option<&dyn Shape> = Some(&circle);
    // 5. array and tuple literals
    let f: [&dyn Shape; 2] = [&circle, &square];
    let g: (&dyn Shape, Box<dyn Shape>) = (&circle, Box::new(Square { side: 1.0 }));
    // 6. struct literal fields that hold one inside an Option / array
    let h = Scene { extra: Some(Box::new(Circle { r: 1.0 })), refs: [&circle, &square] };
    println("{}", a.area());
}
```
`ebe run` (error lines only; spans trimmed):
```text
error: `if` and `else` have incompatible types: `Box<Circle>` and `Box<Square>`            (line 9)
error: match arms have incompatible types: `Box<Circle>` and `Box<Square>`                 (line 13)
error: mismatched types: expected `Option<Box<dyn Shape>>`, found `Option<Box<Circle>>`    (line 25)
error: mismatched types: expected `Result<Box<dyn Shape>, String>`, found `Result<Box<Circle>, _>`  (line 26)
error: mismatched types: expected `Option<&dyn Shape>`, found `Option<&Circle>`            (line 27)
error: mismatched types: expected `[&dyn Shape; 2]`, found `[&Circle; 2]`                  (line 29)
error: mismatched types: expected `&Circle`, found `&Square`                               (line 29)
error: mismatched types: expected `(&dyn Shape, Box<dyn Shape>)`, found `(&Circle, Box<Square>)`  (line 30)
error: mismatched types: expected `Option<Box<dyn Shape>>`, found `Option<Box<Circle>>`    (line 32)
error: mismatched types: expected `[&dyn Shape; 2]`, found `[&Circle; 2]`                  (line 32)
error: mismatched types: expected `&Circle`, found `&Square`                               (line 32)
error: build failed with 11 errors
```
`docs/language/generics-and-traits.md` says a reference becomes a `dyn` reference "wherever
one is expected: as an argument, in a `let` with a type, as a result, as a field" and that
two branches meet when the type is written. Cases 1 and 2 are "a result" with the type
written in the signature and are refused. Cases 4-6 are where the expected type is known one
constructor deep; `Option<Box<dyn Trait>>` fields are everyday code, and the workaround is a
helper or a typed temporary for each (`let b: Box<dyn Shape> = Box::new(..); Some(b)`).

A second, narrower case, `dyn_coerce_int/src/main.ebe`:
```ebe
trait Shape { fn area(&self) -> f64; }
struct Circle { r: f64 }
impl Shape for Circle { fn area(&self) -> f64 { 3.0 * self.r * self.r } }
impl Shape for i32 { fn area(&self) -> f64 { *self as f64 } }

fn main() {
    let c = Circle { r: 1.0 };
    let typed: i32 = 8;
    let a: &dyn Shape = if true { &typed } else { &c };      // accepted
    let plain = 8;
    let b: &dyn Shape = if true { &c } else { &plain };      // refused too
    let d: &dyn Shape = if true { &plain } else { &c };      // refused
    println("{} {} {}", a.area(), b.area(), d.area());
}
```
```text
error: `if` and `else` have incompatible types: `&Circle` and `&i32`      (line 11)
error: `if` and `else` have incompatible types: `&i32` and `&Circle`      (line 12)
```
The documented typed-`let` form fails when a branch borrows an integer variable whose type
came from a literal, although the message already calls it `&i32`.

**Expected**
The expected type flows into the arguments of `Some`/`Ok`/a variant or struct constructor,
the elements of array and tuple literals, and the tail expression of a function body
(including through `if`/`match`), so each of the lines above compiles. An integer variable
without annotation behaves as `i32` here.

**Suggested direction**
Propagate the expectation through constructor calls, array/tuple literals and block tails in
`crates/ebe-sema/src/check/expr.rs` before unifying, and apply the unsizing rule at each
leaf; default pending integer variables before deciding that two branch types differ.

**Acceptance criteria**
- `langB/dyn_coerce` and `langB/dyn_coerce_int` compile and run with both back ends.
- `if round { &circle } else { &square }` without any expected type is still an error.
- Tests in `tests/lang/src/traits/objects` cover result position, `Some(..)`, arrays, tuples.

**Size**: M
**Related**: none

### LANG-106: An impl of `Eq`/`Fmt`/`Clone` with a bound is accepted, the bound is not enforced, and the build can end in "internal error"
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: medium
- Kind: bug
- Feature: Language traits and user overrides
- Checked: ran

**Evidence**

`lang_trait_bounds/src/main.ebe`:
```ebe
trait Named { fn name(&self) -> str; }
impl Named for str { fn name(&self) -> str { *self } }

struct Q<T> { a: T }

impl<T: Named> Eq for Q<T> {
    fn eq(&self, other: &Q<T>) -> bool { self.a.name() == other.a.name() }
}

fn main() {
    println("{}", Q { a: "ab" } == Q { a: "ab" });
    println("{}", Q { a: 1 } == Q { a: 1 });       // `i32` is not `Named`
}
```
```text
$ ebe check
No errors found.
$ ebe run            (same with --release --backend llvm)
error: internal error: no method `name` for `i32`
error: build failed with 1 error
```
`docs/language/generics-and-traits.md` says an impl of these traits "is written where the
type is declared, for the type as a whole and without bounds". `impl Fmt for P<i32>` is
refused with exactly that explanation (`snips/j3.ebe`), but an impl with a bound is taken.
The bound is then ignored: with `impl<T: Named> Fmt for Q<T>` printing a `Vec<Q<i32>>` gives
the same internal error (`snips/y5.ebe`), and with
`impl<T: Named> Clone for Q<T> { fn clone(&self) -> Q<T> { panic("never") } }` the call
`v.clone()` on a `Vec<Q<i32>>` runs that impl although `i32` is not `Named`:
`panic at src/main.ebe:3: never` (`snips/y6.ebe`).

**Expected**
Either the impl is refused as the docs say ("written without bounds"), or the bound is part
of the contract: `Q<i32> == Q<i32>` is a located error at the comparison, in `ebe check`.

**Suggested direction**
Refuse bounds (inline and `where`) on impls of the nine language traits in the same place
that refuses `impl Fmt for P<i32>`, unless bounds are meant to be supported; in that case
check them wherever the derived operation is used and fall back to nothing (an error), not to
the impl.

**Acceptance criteria**
- The program above gets a located error from `ebe check`; no "internal error" text.
- The `Fmt` and `Clone` variants behave the same.
- `impl<T: Send> Send for Slot<T>` (documented as allowed) still works.

**Size**: S
**Related**: LANG-102

### LANG-107: Reflection stops at `Vec`/`Map`/`Option`: `Box` cannot be described, and `Set`, `Deque`, `Heap` are described as their private fields
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: medium
- Kind: missing capability
- Feature: Reflection: `#[reflect]`, `type_info`
- Checked: ran

**Evidence**

`reflect_box/src/main.ebe`:
```ebe
#[reflect]
enum List { End, Node(i32, Box<List>) }

fn main() {
    println("{}", type_info::<List>().name);
}
```
```text
error: `#[reflect]` type `List` has a field that cannot be described: `1` holds a `Box`, which is not marked `#[reflect]`
 --> src/main.ebe:2:6
```
`Box` is the documented way to write a type that holds its own kind
(`docs/language/generics-and-traits.md`, "`enum List { End, Node(i32, Box<List>) }`"), so no
such type can be reflected, serialized with `core::json`/`ron`/`toml`, or parsed by
`core::cli`. Only a `Vec` works as the indirection.

`reflect_collections/src/main.ebe`:
```ebe
use core::json;

#[reflect]
struct Tags { names: Set<String> }

#[reflect]
struct Queue { jobs: Deque<i32> }

fn main() {
    let mut t = Tags { names: Set::new() };
    t.names.insert(String::from("a"));
    t.names.insert(String::from("b"));
    println("{}", json::to_string(&t).unwrap());
    println("{}", json::from_str::<Tags>("{\"names\": [\"a\", \"b\"]}").map(|t| t.names.len()).map_err(|e| e.message.clone()));

    let mut q = Queue { jobs: Deque::new() };
    q.jobs.push_back(4);
    println("{}", json::to_string(&q).map_err(|e| e.message.clone()));
}
```
`ebe run`, both back ends:
```text
{"names":{"map":{"a":null,"b":null}}}
Err(expected `{`)
Err(a `*i32` cannot be written as JSON)
```
A `Set` is accepted as a field but described as the struct it is inside `core`
(`type_info::<Set<i32>>().fields` is one private field `map: Map<i32, ()>`), so its JSON is
`{"map":{"a":null,..}}` and the natural `["a","b"]` is refused. A `Deque` is described as
`buffer: *i32, cap, head, len` and cannot be written at all; `Heap` prints as
`Heap { items: [5] }`. The docs list what "can always be described" without `Box`, `Set`,
`Deque`, `Arc`, so the `Box` case is documented by omission; that `Set`/`Deque` are accepted
and leak their layout is not. `reflect::of_mut` can also write those private fields.

**Expected**
`Box<T>` is describable as what it holds (it already compares, hashes, prints and clones "as
what it holds"). `Set`, `Deque` and `Heap` are either lists to reflection (a `Kind::List`-like
view with `len`/`at`/`push`) or refused in a `#[reflect]` type with a message, not exposed
field by field.

**Suggested direction**
Add a transparent kind for `Box` (and `Arc` for reading) in `crates/ebe-mir/src/reflect.rs`
and `core/reflect/reflect.ebe`; give the other core collections an explicit kind or an
explicit refusal instead of the generic struct path.

**Acceptance criteria**
- `reflect_box` compiles; `json::to_string` of `Node(1, Box::new(End))` gives `{"Node":[1,"End"]}` and reads back.
- `Tags` writes `{"names":["a","b"]}` and reads it back, or `Set` in a `#[reflect]` type is a compile error.
- `Queue` writes `{"jobs":[4]}` or is a compile error; no JSON output names a private field of `core`.

**Size**: M
**Related**: findings of the serializer reviewer on `core::json`

### LANG-108: `#[cfg]` works on fields and variants but not on the match arms, struct-literal fields or statements that have to name them
- Status: partly fixed. Checked at 6415328d on 2026-12-22. The reproduction passes. A `#[cfg]` on a call argument, a parameter or a tuple element still gives a cascade that does not name it.
- Severity: medium
- Kind: missing capability
- Feature: `#[cfg]` on items, fields, variants; `[features]`
- Checked: ran

**Evidence**

`cfg_arm/ebe.toml`:
```toml
[package]
name = "cfg_arm"
version = "0.1.0"

[features]
net = []
```
`cfg_arm/src/main.ebe`:
```ebe
struct Game {
    score: i32,
    #[cfg(feature = "net")]
    peer: String,
}

enum Msg {
    Tick,
    #[cfg(feature = "net")]
    Packet(String),
}

fn new_game() -> Game {
    Game {
        score: 0,
        #[cfg(feature = "net")]
        peer: String::from("p"),
    }
}

fn show(m: &Msg) -> str {
    match m {
        Msg::Tick => "tick",
        #[cfg(feature = "net")]
        Msg::Packet(_) => "packet",
    }
}

fn main() {
    println("{} {}", new_game().score, show(&Msg::Tick));
}
```
`ebe run` (first errors; dozens more follow from the same two places):
```text
error: mismatched types: expected `()`, found `Game::Output`
  --> src/main.ebe:14:5
error: expected a field name
  --> src/main.ebe:16:9
16 |         #[cfg(feature = "net")]
error: expected `}`
  --> src/main.ebe:16:10
error: cannot find `cfg` in this scope
  --> src/main.ebe:16:11
...
```
The docs list where `#[cfg]` goes (items, items of an impl or trait, `use`, fields, variants),
so this is not a broken promise, but it makes the two newest places half-usable: a type with
a conditional field needs every function that builds it written twice, and an enum with a
conditional variant needs every exhaustive `match` written twice or closed with `_ =>`, which
then warns "unreachable pattern" in the configuration without the variant
(seen in `langB/feat`). The error for trying is a cascade of parse errors that never
mentions `#[cfg]`.

**Expected**
`#[cfg]` on a field of a struct literal, on a match arm and on a statement/block, or at
least one error "`#[cfg]` is not allowed here" in place of the cascade.

**Suggested direction**
Parse attributes in `struct_expr_fields`, `match_expr` arms and `stmt`
(`crates/ebe-syntax/src/parser.rs`) and drop the node in the same pass that drops
`#[cfg]`'d fields and variants.

**Acceptance criteria**
- The program above prints `0 tick` without features and with `--features net`.
- A `#[cfg]` in a position that stays unsupported produces a single error naming `#[cfg]`.

**Size**: M
**Related**: none

### LANG-109: `core::sync::Arc<i32>` is a type inside a function body but "cannot find type" in a field, a static or a signature
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: bug
- Feature: Qualified paths to `core` subpackages in signatures
- Checked: ran

**Evidence**

`qualified_paths/src/main.ebe`:
```ebe
struct S { a: core::sync::Arc<i32> }
static N: core::sync::Atomic<i32> = core::sync::Atomic::new(0);
fn pass(a: core::sync::Arc<i32>) -> core::sync::Arc<i32> { a }

fn main() {
    let a: core::sync::Arc<i32> = core::sync::Arc::new(1);    // accepted here
    println("{}", a);
}
```
```text
error: cannot find type `core::sync::Arc`            (line 1)
error: cannot find type `core::sync::Atomic`         (line 2)
error: cannot resolve `core::sync::Atomic::new`      (line 2)
error: cannot find type `core::sync::Arc`            (line 3, twice)
```
No error for line 6. With only `main` kept, the program prints `1`
(`snips/p1.ebe`, which also uses `core::reflect::Kind`, `core::Cell`, `core::thread::spawn`
unimported in a body). With `use core::sync;` the spelling `sync::Arc<i32>` works everywhere
(`snips/p3.ebe`). A subpackage nobody imports is not found in a body either, with a
misleading message: `core::json::to_string(&x)` without any `use core::json` gives
`cannot find type `json` in package `core``.

**Expected**
One rule for a full path wherever a type or a function can be named; if a subpackage has to
be imported first, the message says so ("`core::json` is not imported; add `use core::json;`").

**Suggested direction**
Resolve item-signature paths through the same package-path lookup the body checker uses
(`crates/ebe-sema/src/scope`), and make the "not loaded" case a distinct diagnostic.

**Acceptance criteria**
- `langB/qualified_paths` compiles and prints `1`, or all five uses (including line 6) get the same, actionable error.
- `core::json::to_string` without an import names the missing `use`.

**Size**: S
**Related**: the packages part of the language review (part A)

### LANG-110: The bound solver gives up after 32 nested impls and reports that a type "does not implement" a trait it implements
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: bug
- Feature: Trait type parameters and associated types; Iterators
- Checked: ran

**Evidence**

`deep_bounds/src/main.ebe` (the alias has 34 `W<`):
```ebe
struct W<T> { t: T }
trait Depth { fn depth() -> i32; }
impl Depth for i32 { fn depth() -> i32 { 0 } }
impl<T: Depth> Depth for W<T> { fn depth() -> i32 { 1 + T::depth() } }

// 34 levels; 33 compile and print 33
type X = W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<i32>>>>>>>>>>>>>>>>>>>>>>>>>>>>>>>>>>;

fn main() {
    println("{}", X::depth());
}
```
```text
error: `W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<W<i32>>>>>>>>>>>>>>>>>>>>>>>>>>>>>>>>>` does not implement `Depth`: `i32` does not implement `Depth`, which `depth` asks of `T`
  --> src/main.ebe:10:19
```
`impl Depth for i32` is on line 3. With 33 levels the program prints `33`. The same limit
with the standard library: `(0..5)` followed by 34 `.map(|x| x + 1)` and `.collect()` fails
with three errors of several hundred characters each (`Mapped<Mapped<...` `does not implement
`Iterator``), 20 adapters work (`snips/chain34.ebe`, `chain20.ebe`). Cause:
`crates/ebe-sema/src/traits.rs:103` (`if depth > 32 { return failed(); }`) reports the limit
as an ordinary failed bound.

**Expected**
A message that says the limit was reached (and what it is), not a false statement about an
impl; ideally a limit well above what generated or adapter-heavy code reaches.

**Suggested direction**
Return a distinct "too deep" result from `unmet` and word it like the instantiation-limit
error; raise the limit (the solver is memoisable per `(trait, type)`).

**Acceptance criteria**
- The program above compiles and prints `34`, or the error says "nested more than N levels".
- No diagnostic claims `i32` does not implement `Depth`.
- 34 chained `.map(..)` compile or get the same single limit error.

**Size**: S
**Related**: LANG-101

### LANG-111: Two `#[export]`s of one name end in an internal code-generation error (and a dump of LLVM IR)
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes. Both back ends were run.
- Severity: low
- Kind: usability
- Feature: `#[export]`
- Checked: ran

**Evidence**

`dup_export/src/main.ebe`:
```ebe
#[export("dup")] fn first() -> i32 { 1 }
#[export("dup")] fn second() -> i32 { 2 }

fn main() { println("{}", first() + second()); }
```
```text
$ ebe check
No errors found.
$ ebe run
error: code generation failed for `second`: DuplicateDefinition("dup")
error: build failed with 1 error
$ ebe run --release --backend llvm
error: LLVM code generation failed for src/main.ebe: !dbg attachment points at wrong subprogram for function
!4 = distinct !DISubprogram(name: "second", linkageName: "dup", scope: null, file: !5, line: 2, ...)
ptr @dup
  br label %bb, !dbg !8
... (four more lines of IR metadata)
```
`docs/language/calling-c.md` says "two exports of one name do not link"; they do not get
that far.

**Expected**
A located error from the checker: "`dup` is exported twice", with a note at the other one.

**Suggested direction**
Collect export names per program in sema (where `#[export]` is validated) and report
duplicates there.

**Acceptance criteria**
- `ebe check` reports the duplicate with both spans; neither back end prints an internal error.

**Size**: S
**Related**: none

### LANG-112: A type parameter fixed only by `I: Iterator<Item = T>` on the impl is not inferred, and the error blames the wrong thing
- Status: fixed. Checked on 2026-12-23. The reproduction prints `[(0, 1), (1, 1), (1, 2), (2, 3), (3, 5)]`. A type that stays unknown is reported as not inferred, never shown as `()`. `<Type as Trait>::Name` is one error. Tests in `tests/lang/src/generics/bound_inference_test.ebe` and `crates/ebe-engine/tests/bound_inference.rs` pass.
- Severity: low
- Kind: usability
- Feature: Trait type parameters and associated types
- Checked: ran

**Evidence**

`infer_assoc/src/main.ebe`:
```ebe
struct Fib { a: u64, b: u64 }
impl Iterator for Fib { type Item = u64; fn next(&mut self) -> Option<u64> { let r = self.a; self.a = self.b; self.b += r; Some(r) } }
struct Win<I, T> { inner: I, prev: Option<T> }
impl<I: Iterator<Item = T>, T: Clone> Iterator for Win<I, T> {
    type Item = (T, T);
    fn next(&mut self) -> Option<(T, T)> {
        if self.prev.is_none() { self.prev = self.inner.next(); }
        let a = self.prev.take()?;
        let b = self.inner.next()?;
        self.prev = Some(b.clone());
        Some((a, b))
    }
}
fn main() {
    let w: Vec<(u64, u64)> = Win { inner: Fib { a: 0, b: 1 }.take(6), prev: None }.collect();
    println("{}", w);
}
```
```text
error: `Win<Taken<Fib>, ()>` does not implement `Iterator`: `Taken<Fib>` does not implement `Iterator`
  --> src/main.ebe:15:30
```
`Taken<Fib>` does implement `Iterator`; the unknown `T` was shown as `()` and never tied to
`Taken<Fib>::Item`, nor to the `(u64, u64)` the `let` asks for. Writing
`prev: None::<u64>` does not help (LANG-103). It works with
`let prev: Option<u64> = None;` first (`snips/inf4.ebe` prints
`[(0, 1), (1, 1), (1, 2), (2, 3), (3, 5)]`). This `struct Map<I, A, B>` shape is what the
docs recommend because a struct cannot name `I::Item`. Related gap, same area: there is no
spelling for the associated type of a type that is not a bare type parameter;
`Option<Pairs<I>::Item>` is `cannot find type `Pairs::Item`` and
`<Pairs<I> as Src>::Item` is a cascade of parse errors (`snips/y3.ebe`, `e2.ebe` history), so
the type has to be expanded by hand.

**Expected**
`T` is inferred from the impl's `Item = T` bound once `I` is known, or the error says
"cannot infer `T` of `Win<_, T>`; give `prev` a type" and does not claim `Taken<Fib>` is not
an iterator.

**Suggested direction**
When selecting an impl for a receiver with unresolved type variables, unify the impl's
`assoc_eq` bounds before reporting; never print an unresolved variable as `()`.

**Acceptance criteria**
- The program compiles and prints the five pairs, or reports "cannot infer" at `prev: None`.
- No message contains `()` for a type the user never wrote.

**Size**: M
**Related**: LANG-103

### LANG-113: An inherent impl cannot be for one instantiation (`impl Matrix<f64>`), and the limits list does not say so
- Status: fixed. Checked at 6415328d on 2026-12-22. The limits list in `formatting-and-limits.md` names the rule, and the error says what to do.
- Severity: low
- Kind: missing capability
- Feature: Inherent impls of generic types
- Checked: ran

**Evidence**

`inherent_spec/src/main.ebe`:
```ebe
struct Matrix<T> { cells: Vec<T> }

impl Matrix<f64> {
    fn determinant(&self) -> f64 { 0.0 }
}

fn main() {
    let m: Matrix<f64> = Matrix { cells: Vec::new() };
    println("{}", m.determinant());
}
```
```text
error: an impl must use exactly the type's own generic parameters, in order (for example `impl<T> Vec<T>`)
 --> src/main.ebe:3:1
error: no method `determinant` found for type `Matrix<f64>`
 --> src/main.ebe:9:21
```
Also refused: `impl<T> W<Vec<T>>`, `impl<T> W<Option<T>>`. A *trait* impl for
`Vec<i32>` or `Option<bool>` is allowed, so the workaround is a one-off trait. The message is
clear; the rule is not in `docs/language/formatting-and-limits.md` or
`generics-and-traits.md`.

**Expected**
Either support it, or list it under "Current limits" with the trait workaround, and let the
error mention the workaround.

**Suggested direction**
Document now; later allow inherent impls on instantiations with the overlap check trait
impls already have.

**Acceptance criteria**
- The limits list names the rule, or the program prints `0.0`.

**Size**: S (docs) / M (feature)
**Related**: none

### LANG-114: `reflect::Mut::set_f64` stores `inf` in an `f32` for a number that does not fit, where the docs say such numbers are refused
- Status: fixed. Checked at 6415328d on 2026-12-22. The reproduction was run again and passes.
- Severity: low
- Kind: bug
- Feature: `core::reflect` values
- Checked: ran

**Evidence**

`reflect_f32/src/main.ebe`:
```ebe
use core::reflect;

#[reflect]
struct P { f: f32, u: u8 }

fn main() {
    let mut p = P { f: 1.5, u: 1 };
    let m = reflect::of_mut(&mut p);
    println("{}", m.field("u").unwrap().set_i64(300).map_err(|e| e.message()));
    println("{}", m.field("f").unwrap().set_f64(1e300).map_err(|e| e.message()));
    println("{}", p.f);
}
```
`ebe run`, both back ends:
```text
Err(the number does not fit in a `u8`)
Ok(())
inf
```
`docs/language/reflection.md`: "A number that does not fit its type, a value of another type
and a field left without a value are all refused, and nothing is changed." `core::json`
checks this itself for floats; `core/reflect/reflect.ebe:1021-1033` (`set_f64`) casts
without a check, and `Value::from_f64` goes through it.

**Expected**
`Err(the number does not fit in a `f32`)` for a finite `f64` outside the `f32` range.

**Suggested direction**
In `set_f64`, for `size == 4`, refuse a finite value whose `as f32` is infinite.

**Acceptance criteria**
- The second line prints the error and `p.f` stays `1.5`; `inf`/`NaN` inputs are still storable.

**Size**: S
**Related**: none

### LANG-115: Docs and code disagree in two small places: floating-point variadic arguments, and `drop_it` in the channel example
- Status: fixed. Checked at 6415328d on 2026-12-22. The page and the example agree with the compiler. Test `variadic_float_calls_promote_f32_to_f64` passes on arm64. x86-64 was not run.
- Severity: low
- Kind: docs mismatch
- Feature: FFI variadics; Threads
- Checked: ran

**Evidence**

`variadic_float/src/main.ebe`:
```ebe
extern "C" {
    fn printf(format: *u8, ...) -> i32;
    fn fflush(file: *u8) -> i32;
}

fn main() {
    let x: f64 = 2.25;
    let y: f32 = 0.5;
    unchecked { printf(c"%f %f %d %f\n", 1.5, x, 7, y); fflush(null::<u8>()); }
}
```
`ebe run`, both back ends, arm64 macOS: `1.500000 2.250000 7 0.500000`.
`docs/language/calling-c.md` says "The extra arguments are integers of 32 bits or more and
pointers" and lists "floating-point extra arguments" under "Not supported", and the error for
other types says "must be integers of 32 bits or more, or pointers". The checker lets
`Ty::Float` through on purpose (`crates/ebe-sema/src/check/finish.rs:375`). Whether floats
are passed correctly on x86-64 (System V needs the count in `al`; Windows needs the value in
both register files) was not run: if they are not, this is a silent miscompile there rather
than a docs issue.

Second: the channel example in `docs/language/threads.md` (line 262) calls
`drop_it(sender);`, which is not a function of the language or of `core`
(`error: cannot find `drop_it` in this scope`); the test behind the docs defines it itself
(`tests/lang/src/documented/sync_test.ebe:71`, `fn drop_it<T>(_value: T) {}`). The docs do
not otherwise say how to drop a value before the end of its block.

**Expected**
Docs and checker agree on float variadics, backed by a test on each ABI; the example
compiles as printed (define the helper in the example, or add `core::drop`).

**Suggested direction**
Verify float variadics on x86-64 Linux and Windows, then either document them or refuse
them in `finish.rs`. Add the one-line helper to the docs example or to `core`.

**Acceptance criteria**
- `calling-c.md` matches what the compiler accepts; a test covers a `double` variadic on arm64 and x86-64.
- The channel example compiles when pasted into a new project with the two `use` lines.

**Size**: S
**Related**: none

## Not covered

- Generics, traits, trait objects, iterators, operator traits, reflection, threads and
  `Send`/`Sync`, FFI and `cfg`: another reviewer's area; touched only where a probe needed
  them (`Atomic`, `Mutex`, `thread::spawn`, a generic `dupe`).
- `#[inline]` / `#[optimize]`: accepted, validated and behaviour-neutral in the probes; the
  generated code was not inspected, so the effect is Unverified.
- `EBE_ALLOC_BREAK`, the `core::leak_checkpoint` family and guard pages beyond one
  write-after-free: not exercised.
- Linux, Windows, web and mobile targets: everything here was run on macOS (arm64) only.
- `ebe fmt`, the language server, `ebe test`, `ebe inspect`: not part of this area.
- Dependency packages (`[dependencies]`, vendor packages) and import cycles: only in-project
  packages were exercised.
- The repository's own test suites were not run (per the brief). `crates/ebe-engine/tests/`
  has move-checker tests; none was found for two moves in one statement (LANG-001).
- Environment note: part of the work was done with a private `EBE_CACHE_DIR` under `langA/`
  because the shared work cache held damaged core sources for a while; nothing in the
  shared cache was written or removed by these probes beyond normal compiler use.

- Other targets: x86-64 (macOS, Linux, Windows), WebAssembly, iOS/Android. All ABI results
  are arm64 macOS only; struct passing on x86-64 and float variadics there are Unverified.
- `#[link(name = ..)]` with a real third-party library, `pkg_config`, `[native.cargo]`,
  frameworks: only `[native] sources` with C files I wrote, plus libc.
- `[lib]` shared libraries and `core::dylib` consumers of `#[export]`; exports were called
  from C linked into the same program only.
- The serializers themselves (`core::json`, `ron`, `toml`, `msgpack`, `cli`): used only as
  clients of reflection, as instructed.
- Thread sanitising or stress beyond small programs; data-race freedom is documented as not
  proved and was not tested.
- Compile-time cost of deep monomorphisation was not measured (correctness only).
- Changes between 30e6f6f and 57414ae in my paths are small (`crates/ebe-sema/src/scope/env.rs`,
  `dependencies.rs`, `docs/language/packages.md`): nothing new to cover in this area; every
  reproduction above and the passing probe set were re-run on 57414ae.
- Minor diagnostic nits seen and not filed: `flatten()` over `Vec<Vec<T>>` gives four errors
  for one mistake; extern-signature errors mention internal names (`struct `Closure` is
  generic`, `struct `Tuple2` is generic`); `trait W where Self: Named` is refused but the
  follow-up error then suggests "add the bound `Self: Named`"; moving a captured variable
  out of a closure is reported as "out of borrowed content"; `async fn` gets the generic
  "expected an item".
