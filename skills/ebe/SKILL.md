---
name: ebe
description: Write, check, test and document code in the Ebe programming language, a compiled systems language whose syntax looks like Rust but which is not Rust. Use when a project has an ebe.toml or .ebe files, when asked to write Ebe, or when working on the Ebe compiler's own core/ and vendor/ packages.
---

# Writing Ebe

Ebe looks like Rust and is a language of its own. Code that would be right in Rust is
often wrong in Ebe: there are no macros, no `mod`, no lifetimes, and the standard library
has different names. Look things up instead of guessing.

## The loop

1. Look up what you are about to use: `ebe doc show <name>` prints its declaration and
   documentation as Markdown, for the exact compiler and libraries installed:
   `ebe doc show core::Vec`, `ebe doc show core::Vec::push`, `ebe doc show core::fs`,
   `ebe doc show str::split_once`. A name that is ambiguous lists what it could mean.
2. Write the code.
3. `ebe check` (or `ebe check --format json`, one diagnostic per line) until it is clean.
4. `ebe test` runs the `#[test]` functions; `ebe test --doc` runs the examples in doc
   comments.
5. `ebe fmt` before you finish: shipped sources must be exactly what it produces.

When a build fails for want of a tool (a C compiler, pkg-config, Emscripten), `ebe doctor`
says which tools are there and what each kind of project needs.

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

- Every directory under `src/` is a package. There is no `mod` and no `pub use`; a file
  never declares which package it is in.
- Items and fields are private to their package unless `pub`.
- Import per file: `use shapes;` then `shapes::unit()`, or `use shapes::Circle;`,
  `use shapes::{Circle, unit};`, `use core::io::{Read, Write};`. A dependency is imported
  by its package name, never with `crate::`.
- Dependencies in ebe.toml: `geo = { path = "../geo" }`, `json = { git = "https://..", tag
  = "v1" }`, or `raylib = { vendor = true }` for the packages that come with the compiler
  (raylib, sdl3, imgui, box3d, ebegine, wgpu and the rest of the Ebe repository's `vendor/`;
  `ebe add raylib --vendor`).
- `Option`, `Result`, `Vec`, `String`, `Map`, `Set`, `Box`, `Some`, `None`, `Ok`, `Err` and
  the traits the language knows are in scope everywhere. Everything else in `core` is
  imported: `use core::fs;`, `use core::math::sqrt;`, `use core::Cell;`.
- Builds use a profile: `dev`, or `--release` / `--profile <name>`. `[profile.dev.package."*"]
  opt = "speed"` in ebe.toml optimises every dependency and core in a dev build while the
  project's own code stays unoptimised; `.package.<dependency>` and `.package.core` name one,
  and `[profile.<name>] inherits = "release"` declares a profile of the project's own.
  `debug_assertions = false` and `bounds_checks = false` turn checks off the same way;
  `development_build()` still says the program is a dev build. `#[optimize(speed|size|none)]`
  on a function overrides its package's `opt`.

## What differs from Rust

- **No macros.** `println`, `print`, `eprintln`, `format`, `assert`, `assert_eq` and
  `panic` are functions: `println("{} of {}", done, total)`. `{:?}` shows a value for
  debugging. Write `vec` with `Vec::new()` and `push`, not `vec![]`.
- **Text.** `str` is a borrowed view of UTF-8 bytes (pointer and length), copied by value;
  string literals are `str`. `String` owns its text: `s.to_string()`, `name.as_str()`,
  `format(..)`. Offsets count bytes. There are no byte-string literals: `"abc".bytes()`.
- **Views.** `[T]` is a read-only view of consecutive values and `[mut T]` a writable one,
  both copied by value. A slice of a `Vec` is read-only unless taken with `as_mut_slice()`.
- **Ownership without lifetimes.** Values move; numbers, `bool`, `char`, `str`, views,
  references and pointers copy, and so does a struct or enum marked `#[copy]`. `.clone()`
  is written by the compiler for every type without a destructor. References are not
  checked for validity: do not keep a `&T` into a `Vec` across a `push`.
- **Cleanup.** `impl Drop for T` gives a destructor; `defer expr;` runs `expr` when the
  block exits by any path.
- **Errors.** `Result` and `Option` with `?`. When the function's error type is an enum
  with exactly one variant holding the error that `?` meets, `?` wraps it in that variant;
  otherwise convert with `.map_err(..)`. Ignoring a `Result` is a warning, as is ignoring
  the result of a function or a value of a type marked `#[must_use]`.
- **Unsafe code** is `unchecked { }` (or an `unchecked fn`): raw pointers `*T`, calls into C
  declared in `extern "C" { }` blocks. Development builds allocate through a debug
  allocator that stops with a report (and the stacks) on a double free, a free of memory it
  did not hand out, a write past a block's end or a write after free; fresh memory reads
  `0xA5`, freed `0xDD`. When `main` returns it reports blocks nothing refers to, grouped
  by allocation stack (`EBE_LEAKS=0` silences that); `core::leak_checkpoint()` and
  `leaks_since(..)` count them from code. `EBE_ALLOC=guard` (macOS, Linux) puts blocks on
  their own pages so a use after free or read past the end traps at the access, with the
  stacks. `EBE_ALLOC=system` turns it off.
- **Traits** work as in Rust with these limits: no blanket impls (`impl<T: A> B for T`), no
  associated constants, no `impl Trait` in signatures (take a generic with a bound), no
  bounds on a struct's type parameters. Generics are monomorphised. `Eq`, `Ord`, `Hash`,
  `Fmt` and `Clone` are derived for every type from its fields unless an impl replaces them.
- **Integers wrap** on overflow; only division by zero panics. `checked_`, `overflowing_`
  and `saturating_` methods say when a result would not fit.
- **Closures** are `|a, b| a + b`; one that crosses threads is `send |..|`. A closure
  cannot give away a variable it captured.
- **Threads** are the system's: `core::thread`, `core::sync` (`Arc`, `Mutex`, channels).
  `async` and `await` are reserved and do nothing.
- A struct literal cannot stand directly in an `if` or `for` header; bind it first or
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

A `#[test]` function is a test; it fails when it panics or returns an `Err`. Tests can sit
next to the code, or in a `*_test.ebe` file of the same package, which holds code for tests
only and sees the package's private items:

```ebe
#[test]
fn greets_by_name() {
    assert_eq(greet("Ebe"), "Hello, Ebe!");
}
```

`#[test(panics = "text")]` passes only by panicking with a message that contains the text;
`#[test(ignore = "reason")]` leaves a test out. A test can take a `&mut testing::Test` for
subtests, temporary directories (`temp_dir()`) and golden files. `ebe test area shape` runs
the tests whose names contain `area` or `shape`. A passing test that leaves memory nothing
refers to fails, with the allocation stack (`--leaks warn|off`, or
`#[test(allow_leaks = "reason")]` on the test). `ebe test --coverage` prints the share of each
file's lines the tests ran, and the lines they did not, and writes
`.ebe/coverage/lcov.info`; only the project's own non-test code is counted.

## Documentation comments

`///` documents the item below it (above its attributes) and `//!` at the top of a file
documents the file; the `//!` of the file named after its package (`shapes/shapes.ebe`)
describes the package. They are Markdown. `[Name]`, `[Circle::area]` or
`[core::fs::read]` link to what they name, and a bracketed path that names nothing is a
warning. Code blocks in them are Ebe and run with `ebe test --doc`; lines starting with
`# ` run but are not shown. Describe what a thing is or gives, in the present tense:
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
