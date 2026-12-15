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
  (raylib, sdl3, imgui, box3d, ebegine, wgpu and the rest of the Ebe repository's `vendor/`).
  `ebe add raylib --vendor` adds one.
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
  - `#[optimize(speed|size|none)]` on a function overrides its package's `opt`.

## What differs from Rust

- **No macros.** `println`, `print`, `eprintln`, `format`, `assert`, `assert_eq` and
  `panic` are functions: `println("{} of {}", done, total)`. `{:?}` shows a value for
  debugging. Write `vec` with `Vec::new()` and `push`, not `vec![]`.
- **Text.** `str` is a borrowed view of UTF-8 bytes (pointer and length), copied by value.
  String literals are `str`. `String` owns its text: `s.to_string()`, `name.as_str()`,
  `format(..)`. Offsets count bytes. There are no byte-string literals: `"abc".bytes()`.
- **Slices.** `[T]` is a read-only slice of consecutive values and `[mut T]` a writable one,
  both copied by value. A slice of a `Vec` is read-only unless taken with `as_mut_slice()`.
- **Ownership without lifetimes.** Values move. Numbers, `bool`, `char`, `str`, slices,
  references and pointers copy, and so does a struct or enum marked `#[copy]`. The compiler
  derives `.clone()` for every type without a destructor. A type with a destructor is
  cloned only through its own `impl Clone`. References are not
  checked for validity: do not keep a `&T` into a `Vec` across a `push`.
- **Cleanup.** `impl Drop for T` defines a destructor. `defer expr;` runs `expr` when the
  block exits by any path.
- **Errors.** `Result` and `Option` with `?`. When the function's error type is an enum
  with exactly one variant holding the error that `?` receives, `?` wraps it in that
  variant. Otherwise convert with `.map_err(..)`. Ignoring a `Result` is a warning, as is ignoring
  the result of a function or a value of a type marked `#[must_use]`.
- **Unsafe code** is `unchecked { }` (or an `unchecked fn`): raw pointers `*T`, and calls
  into C functions declared in `extern "C" { }` blocks.
- **Debug allocator.** Development builds allocate through a debug allocator:
  - It stops with a report (and the stacks) on a double free, a free of memory it did not
    allocate, a write past a block's end, or a write after free.
  - Fresh memory reads `0xA5`, and freed memory `0xDD`.
  - When `main` returns, it reports leaks (blocks nothing refers to), grouped by allocation
    stack. `EBE_LEAKS=0` silences the report. `core::leak_checkpoint()` and
    `leaks_since(..)` count leaks from code.
  - `EBE_ALLOC=guard` (macOS, Linux) puts each block on its own pages, so a use after free
    or a read past the end traps at the access, with the stacks.
  - `EBE_ALLOC=system` turns the debug allocator off.
- **Traits** work as in Rust with these limits: no blanket impls (`impl<T: A> B for T`), no
  associated constants, no `impl Trait` in signatures (take a generic with a bound), no
  bounds on a struct's type parameters. Generics are monomorphized. `Eq`, `Ord`, `Hash`
  and `Fmt` are derived for every type from its fields, unless an impl replaces them.
  `Clone` is derived the same way for every type without a destructor.
- **Memory layout is the order you write.** A struct keeps its fields in the declared order,
  so put the most strictly aligned fields first. An enum is a 4-byte tag plus room for its
  largest variant, without niches: `Option<Box<T>>` takes 16 bytes. The compiler warns when
  another order would make a struct a tenth smaller. `#[keep_order]` marks the order as
  deliberate. A struct also prints, compares and drops its fields in this order.
- **Integers wrap** on overflow. Only division by zero panics. `checked_` and
  `overflowing_` methods report a result that does not fit, and `saturating_` methods
  clamp it.
- **Closures** are `|a, b| a + b`. A closure that crosses threads is `send |..|`. A closure
  cannot give away a variable it captured.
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
refers to (a leak) fails, with the allocation stack. `--leaks warn|off`, or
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
| Games and graphics | the `raylib`, `sdl3` and `gamekit` packages |
| GUIs | the `imgui`, `libui` and `raven` packages |
