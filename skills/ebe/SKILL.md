---
name: ebe
description: Write, check, test and document code in the Ebe programming language, a compiled systems language whose syntax looks like Rust but which is not Rust. Use when a project has an ebe.toml or .ebe files, when asked to write Ebe, or when working on the Ebe compiler's own core/ and vendor/ packages.
---

# Writing Ebe

Ebe looks like Rust but is a different language. Code that would be right in Rust is
often wrong in Ebe: there are no macros, no `mod` and no lifetimes, and the core library
uses different names. Look things up instead of guessing.

## The loop

1. Look up what you are about to use: `ebe doc show <name>` prints its declaration and
   documentation as Markdown, for the exact compiler and libraries installed:
   `ebe doc show core::Vec`, `ebe doc show core::Vec::push`, `ebe doc show core::fs`,
   `ebe doc show str::split_once`. A name that is ambiguous lists what it could mean.
2. Write the code.
3. `ebe check` (or `ebe check --format json`, one diagnostic per line) until it is clean.
   `--deny-warnings` also fails on warnings. A warning prints its code, as in
   `warning[unused-variable]`. `#[allow(unused-variable, reason = "..")]` turns it off for an
   item or a statement, and `[lints]` in `ebe.toml` sets `allow`, `warn` or `deny`. Unused code
   warns too (`dead-code`, `unused-field`, `unused-variant`, `unused-assignment`), including a
   `pub` item of a program that the program does not use. Remove it, or name it with `_`.
4. `ebe test` runs the `#[test]` functions. `ebe test --doc` runs only the examples in doc
   comments.
5. `ebe fmt` before you finish: shipped sources must be exactly what it produces.

When a build fails because a tool is missing (a C compiler, pkg-config, Emscripten),
`ebe doctor` reports which tools are installed and what each kind of project needs.

Before you design or shrink a data structure, read its layout. `ebe inspect layout <Type>`
prints the offset and size of every field and the padding between them.
`--format json` prints the same as JSON, with `best_order`, the field order that takes the fewest
bytes. `ebe inspect layout --all --sort avoidable` lists the project's types by what
reordering would save. It also takes a written type, `ebe inspect layout "Vec<Option<u8>>"`.

To read or search everything at once, `ebe doc --core --deps --format markdown` writes the
project's, its dependencies' and the core library's documentation to `.ebe/doc-md/`. The
language guide is online as Markdown: start at https://ebe.mevlyshkin.com/llms.txt.

## Projects and packages

```
hello/
  ebe.toml            [package] name = "hello"; [dependencies] geo = { path = "../geo" }
  src/
    main.ebe          the root package; holds `fn main`
    shapes/
      shapes.ebe      package `shapes`; its `//!` comment describes the package
      circle.ebe      the same package: every file of a directory shares one namespace
      circle_test.ebe tests of the package
```

- Every directory under `src/` is a package. There is no `mod` and no `pub use`. A file
  never declares which package it is in.
- Items and fields are private to their package unless `pub`.
- Import per file: `use shapes;` then `shapes::unit()`, or `use shapes::Circle;`,
  `use shapes::{Circle, unit};`, `use core::io::{Read, Write};`. A dependency is imported
  by its package name, never with `crate::`.
- Dependencies in ebe.toml: `geo = { path = "../geo" }`, `json = { git = "https://..", tag
  = "v1" }`, or `raylib = { vendor = true }` for the packages that come with the compiler
  (raylib, sdl3, imgui, box3d, ebegine, wgpu, shellcore and the rest of the Ebe repository's
  `vendor/`). `ebe add raylib --vendor` adds one.
- `Option`, `Result`, `Vec`, `String`, `Map`, `Set`, `Box`, `Some`, `None`, `Ok`, `Err` and
  the traits the language knows are in scope everywhere. Everything else in `core` is
  imported: `use core::fs;`, `use core::math::sqrt;`, `use core::Cell;`.
- Builds use a profile: `dev` by default, or `--release` / `--profile <name>`. Profiles in
  ebe.toml:
  - `[profile.dev.package."*"] opt = "speed"` optimizes every dependency and core in a dev
    build, while the project's own code stays unoptimized.
  - `[profile.dev.package.<dependency>]` and `[profile.dev.package.core]` set one package.
  - `[profile.<name>] inherits = "release"` declares a new profile for the project.
  - `debug_assertions = false` and `bounds_checks = false` turn those checks off, per
    profile or per package, the same way. `development_build()` still returns `true` in a
    dev build.
  - `overflow_checks = true` makes integer `+`, `-`, `*` and negation panic on overflow. It
    is off by default.
  - `#[optimize(speed|size|none)]` on a function overrides its package's `opt`.

## What differs from Rust

The compiler reports each of these Rust habits as one error with the Ebe form. `ebe check
--format json` adds a `fix` where the rewrite is mechanical. The habits are lifetimes, `impl
Trait`, `Fn(..)` traits (write `|A| -> R`), `mod`, `pub(crate)`, `use super::` and `use
a::*`, `use std::..` (the library is `core`), `async` and `.await`, `name!(..)`, `unsafe` (write `unchecked`), `static mut`,
`#[derive(..)]`, `move` closures, `|(a, b)|` and `&` patterns.

- **No macros.** `println`, `print`, `eprintln`, `format`, `assert`, `assert_eq` and
  `panic` are functions: `println("{} of {}", done, total)`. `{:?}` shows a value for
  debugging. Write `vec` with `Vec::new()` and `push`, not `vec![]`.
- **Text.** `str` is a borrowed view of UTF-8 bytes (pointer and length), copied by value.
  String literals are `str`. `String` owns its text: `s.to_string()`, `name.as_str()`,
  `format(..)`. A `String` compares with a `str` directly: `name == "exit"`, or
  `*name == "exit"` for a `&String`. Offsets count bytes. There are no byte-string literals: `"abc".bytes()`.
- **Slices.** `[T]` is a read-only slice of consecutive values and `[mut T]` a writable one,
  both copied by value. A slice of a `Vec` is read-only unless taken with `as_mut_slice()`.
- **Ownership without lifetimes.** Values move. Numbers, `bool`, `char`, `str`, slices,
  references and pointers copy, and so does a struct or enum marked `#[copy]`. The compiler
  derives `.clone()` for every type without a destructor. A type with a destructor is
  cloned only through its own `impl Clone`. Returning a reference
  into a local is an error, and a use after a move or drop is the warning
  `dangling-reference`. A reference into a `Vec`, `String` or `Map` that is used after a
  call that can grow or clear it is the warning `stale-reference`. Keep an index instead.
  Other dangling references are not found.
- **Cleanup.** `impl Drop for T` defines a destructor. `defer expr;` runs `expr` when the
  block exits by any path.
- **Errors.** `Result` and `Option` with `?`. When the function's error type is an enum
  with exactly one variant holding the error that `?` receives, `?` wraps it in that
  variant. Otherwise convert with `.map_err(..)`. Ignoring a `Result` is a warning, as is ignoring
  the result of a function or a value of a type marked `#[must_use]`. `core::panic::catch`
  recovers from panics at a boundary such as a hosted library. Locks are released and
  skipped destructors leak.
- **Reflection and libraries.** `Arc<T>` is reflectable (`core` has no `Rc`).
  `#[reflect(skip)]` skips reflectability checks on a field or enum variant.
  `#[msgpack(bytes)]` writes `Vec<u8>` as binary MessagePack data. `[lib]` supports
  `kind = "dynamic"`, `"static"`, or both, optional `header` and `exports`, and
  `ebe bundle` for libraries.
- **Shared app cores.** `vendor/shellcore` puts an app's state and rules in Ebe behind Swift,
  Kotlin and C# user interfaces. Implement `shellcore::app::App` (events in, effects out, and a
  view), export `shellcore::bridge::bridge::<A>()`, generate the bindings with
  `shellcore::bindgen`, and test with `shellcore::testing::AppTester`. `examples/feed_reader/`
  is a complete app.
- **Unsafe code** is `unchecked { }` (or an `unchecked fn`): raw pointers `*T`, and calls
  into C functions declared in `extern "C" { }` blocks.
- **Debug allocator.** Development builds allocate through a debug allocator:
  - It stops with a report (and the stacks) on a double free, a free of memory it did not
    allocate, a write past a block's end, or a write after free.
  - Fresh memory reads `0xA5`, and freed memory `0xDD`.
  - When `main` returns or `process::exit` is called, it reports leaks (blocks nothing
    refers to). The report lists only the leaked blocks that no other leaked block refers to,
    and cycles such as two `Arc`s that own each other. It shows their types (`Box<Node>`,
    `4 x Node`) and counts what only they reach. It searches the stacks of all threads, so
    what a running thread holds is not reported. `EBE_LEAKS=0` silences the report.
  - A leak keeps the exit status. `ebe run --leaks fail` (or `EBE_LEAKS=fail`) exits with
    status 1 after a leak, and also when leaks cannot be checked. `strict` also lists blocks
    that only a stack slot or a register refers to, which do not change the status.
  - `core::leak(value) -> &mut T` keeps a value for the life of the program, unreported. For
    a `Box` that C holds, use `Box::into_raw`, `core::keep_reachable`, then `Box::from_raw`.
    `core::leak_checkpoint()` and `check_leaks(..)` count leaks from code: `lost`,
    `possible` and `skipped`. `leaks_since(..)` returns the lost blocks and bytes.
  - Memory that grows but is still referred to is no leak. `ebe run --heap` (or
    `EBE_HEAP=on`) prints the live memory by allocation site and the peak at exit, and
    `EBE_HEAP_EVERY=<seconds>` also prints it while the program runs. From code,
    `core::heap_snapshot().since(&earlier)` shows what grew per site. Release builds have
    no numbers, and `skipped` holds the reason.
  - Stacks in these reports, and in panics, show `name  path:line` on macOS, Linux and Windows. They
    start at the first frame outside `core`. `EBE_BACKTRACE=full` shows every frame.
    Release builds and LLVM builds show names only.
  - `EBE_ALLOC=guard` (macOS, Linux, Windows) puts each block on its own pages, so a use after free
    or a read past the end traps at the access, with the stacks.
  - `EBE_ALLOC=guard-sample` does that for the first block of each stack of calls and for one
    block in 1000. It is cheap enough to leave on. `ebe test` uses it when `EBE_ALLOC` is not
    set. `EBE_ALLOC_SEED` from a report repeats a run.
  - A development build fills a local with `0xDD` when its scope ends, if its address was
    taken.
  - `EBE_ALLOC=system` turns the debug allocator off.
- **Traits** work as in Rust with some limits. There are no blanket impls
  (`impl<T: A> B for T`). `impl Trait` is allowed only in the result of a function or
  inherent method. In a parameter, take a generic with a bound. Write the type of a closure
  as `|A| -> R`. There are no bounds on a struct's type
  parameters. A trait can declare constants, with or without a default, read as `Type::NAME`
  or `T::NAME`. There is no `<T as Trait>::`, so write `Trait::NAME::<T>` when two traits
  share a name. An array length cannot use `T::NAME`. Generics are monomorphized. `Eq`, `Ord`, `Hash`
  and `Fmt` are derived for every type from its fields, unless an impl replaces them.
  `Clone` is derived the same way for every type without a destructor. A `&dyn Sub` or a
  `Box<dyn Sub>` converts to the same pointer to a `dyn` supertrait, never the other way.
- **Memory layout is the order you write.** A struct keeps its fields in the declared order,
  so put the most strictly aligned fields first. An enum is a 4-byte tag plus room for its
  largest variant, without niches: `Option<Box<T>>` takes 16 bytes. The compiler warns when
  another order would make a struct a tenth smaller. `#[keep_order]` marks the order as
  deliberate. A struct also prints, compares and drops its fields in this order.
- **Integers wrap** on overflow. Only division by zero panics, unless the profile sets
  `overflow_checks`. `checked_` and `overflowing_` methods report a result that does not
  fit, `saturating_` methods clamp it, and `wrapping_` methods wrap in every build. Write
  `wrapping_mul` and `wrapping_add` in hashes and random number generators.
- **Closures** are `|a, b| a + b`. A closure that crosses threads is `send |..|`. A closure
  cannot give away a variable it captured, unless its type is `once |..|`, which is called
  at most once. `thread::spawn`, `Option::map` and `unwrap_or_else` take `once` closures.
- **Shared ownership** is `core::sync::Arc`. There is no `Rc`. Two values that own each
  other through `Arc`s are never dropped, so make a back reference a `core::sync::Weak`, from
  `arc.downgrade()` or `Arc::new_cyclic(|weak| ..)`. `weak.upgrade()` returns
  `Option<Arc<T>>`.
- **Threads** are the system's: `core::thread`, `core::sync` (`Arc`, `Mutex`, channels).
  `async` and `await` are reserved and do nothing.
- A struct literal cannot stand directly in an `if` or `for` header. Bind it first or
  wrap it in parentheses.

## A complete program

```ebe
use core::fs;
use core::io;

/// One line of a to-do list.
struct Task {
    name: String,
    done: bool,
}

/// What can be shown on one line.
trait Describe {
    fn describe(&self) -> String;
}

impl Describe for Task {
    fn describe(&self) -> String {
        let mark = if self.done { "x" } else { " " };
        format("[{}] {}", mark, self.name)
    }
}

/// Why the list could not be read.
enum LoadError {
    Io(io::Error),
    BadLine(usize),
}

/// The tasks in `path`, one a line: `x name` for a done one, `- name` for the others.
fn load(path: str) -> Result<Vec<Task>, LoadError> {
    let text = fs::read_to_string(path)?;
    let mut tasks = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let task = match line.split_once(" ") {
            Some(("x", name)) => Task { name: name.to_string(), done: true },
            Some(("-", name)) => Task { name: name.to_string(), done: false },
            _ => return Err(LoadError::BadLine(number + 1)),
        };
        tasks.push(task);
    }
    Ok(tasks)
}

fn main() {
    match load("tasks.txt") {
        Ok(tasks) => {
            let open = tasks.iter().filter(|t| !t.done).count();
            for task in &tasks {
                println("{}", task.describe());
            }
            println("{} of {} still to do", open, tasks.len());
        }
        Err(LoadError::Io(e)) => eprintln("cannot read the list: {}", e.detail),
        Err(LoadError::BadLine(n)) => eprintln("line {} is neither `x name` nor `- name`", n),
    }
}
```

`fs::read_to_string` fails with an `io::Error`, which `?` wraps in `LoadError::Io` because
that is the one variant holding one.

## Tests

A `#[test]` function is a test. It fails when it panics or returns an `Err`. Tests can sit
next to the code, or in a `*_test.ebe` file of the same package, which holds code for tests
only and sees the package's private items:

```ebe
#[test]
fn greets_by_name() {
    assert_eq(greet("Ebe"), "Hello, Ebe!");
}
```

`#[test(panics = "text")]` passes only if the test panics with a message that contains the
text. `#[test(ignore = "reason")]` leaves a test out. A test can take a `&mut testing::Test` for
subtests, temporary directories (`temp_dir()`) and golden files. `ebe test area shape` runs
the tests whose names contain `area` or `shape`. A passing test that leaves memory nothing
refers to (a leak) fails, with the allocation stack. A block that a running thread holds
is not a leak. `--leaks strict` also lists possibly leaked blocks. `--leaks warn|off`, or
`#[test(allow_leaks = "reason")]` on the test, changes that. `ebe test --coverage` prints
the share of each file's lines the tests ran, and the lines they did not, and writes
`.ebe/coverage/lcov.info`. Only the project's own non-test code is counted.

## Documentation comments

`///` documents the item below it (write it above the item's attributes). `//!` at the top
of a file documents the file. The `//!` of the file named after its package
(`shapes/shapes.ebe`) describes the package. They are Markdown. `[Name]`, `[Circle::area]` or
`[core::fs::read]` link to what they name, and a bracketed path that names nothing is a
warning. Code blocks in them are Ebe and run with `ebe test --doc`. Lines starting with
`# ` run but are not shown. Describe what a thing is or returns, in the present tense:
"The text before and after the first match of `separator`."

## Where to look

| Need | Look in |
|---|---|
| Collections, text, `Option`/`Result`, iterators, traits | `ebe doc show core` |
| Files, directories, paths | `core::fs`, `core::path`, `core::io` |
| Processes, environment, arguments, signals | `core::process`, `core::env`, `core::cli`, `core::signal` |
| Time and dates | `core::time` |
| JSON, URLs, encodings, digests | `core::json`, `core::url`, `core::encoding`, `core::digest` |
| TCP, UDP, HTTP, WebSocket, TLS | `core::net`, `core::http`, `core::http::ws`, the `tls` package |
| Peer-to-peer connections (QUIC by public key, hole punching, relays) | the `iroh` package |
| Threads, locks, channels, atomics | `core::thread`, `core::sync` |
| Terminals | `core::term` |
| Games and graphics | the `ebegine`, `raylib` and `sdl3` packages |
| GUIs | the `imgui`, `libui` and `raven` packages |
