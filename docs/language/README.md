# The Ebe language

This reference describes the Ebe language as the compiler implements it today, in sixteen
chapters. It is written for programmers who are new to Ebe, and each chapter can be read on
its own.

Ebe's syntax looks like Rust's. Unlike Rust, Ebe has no lifetimes, no borrow checker and no
macros. The language has value semantics, ownership with deterministic cleanup, explicit
raw pointers for low-level work, and `Result` as the built-in way to handle failure.

1. [Projects and packages](packages.md): a package is a directory, imports with `use`,
   visibility, path dependencies and C sources in a package.
2. [Types, variables and control flow](basics.md): the built-in types, `let`, functions and
   `main`, constants, loops, statics, slices, and `include_str` / `include_bytes`.
3. [Structs, enums, tuples and closures](structs-enums-closures.md): structs, enums and
   exhaustive `match`, patterns, `let ... else`, tuples, and closures that capture by value.
4. [Ownership, references and cleanup](ownership.md): one owner per value, moves and
   `#[copy]`, references without lifetimes, raw pointers and `unchecked`, `Drop`, `defer`
   and temporaries.
5. [Debugging memory](debugging-memory.md): the debug allocator, which finds memory errors
   in `unchecked` code in development builds, guard pages, leak reports and memory that
   grows.
6. [Errors: `Result`, `Option` and `?`](errors.md): `?`, the automatic wrapping of errors,
   and a `main` that returns a `Result`.
7. [Generics and traits](generics-and-traits.md): monomorphized generics and bounds, traits
   with bodies, supertraits and associated types, operators, iterators, trait objects, `Box`
   and `Deref`.
8. [Equality, ordering, hashing, formatting](equality-and-formatting.md): what every type
   gets without an impl, format strings, assertions, panics and `#[track_caller]`.
9. [Reflection](reflection.md): `#[reflect]` types, `type_info`, custom attributes, and
   values read, changed and built through `core::reflect`.
10. [Data formats](data-formats.md): JSON, RON, TOML, CSV and MessagePack for any
    `#[reflect]` type, and the attributes the formats share.
11. [OpenAPI schemas and API contracts](openapi.md): `schema` newtypes, structs, enums,
    `api` contracts, compile-time OpenAPI specification imports, and `ebe openapi`.
11. [Threads](threads.md): `core::thread`, `Send` and `Sync`, closures that cross threads,
    `Arc`, locks, channels, pools and atomics.
12. [Tests, documentation and warnings](tests-and-docs.md): `#[test]` and `_test.ebe` files,
    `ebe test`, coverage, doc comments, `ebe doc`, examples run as tests, and the compiler's
    warnings, `#[allow]` and `[lints]`.
13. [The core library](core-library.md): collections, text, I/O, paths, files, time,
    processes, command-line arguments, terminals, signals, networking, HTTP and WebSocket.
14. [Calling C](calling-c.md): `extern "C"` blocks, structs by value, C calling Ebe, closures
    as callbacks, `#[cfg]` and variadic functions.
15. [Memory layout](memory-layout.md): the size of every type and the offsets of its fields,
    the tools that show them, the padding the compiler warns about, `#[keep_order]`, and
    size budgets.
16. [`ebe fmt` and current limits](formatting-and-limits.md): what `ebe fmt` changes, and
    what the language does not do yet.

Packages, dependencies and native builds are covered in more depth in
[Packages, dependencies and native C](../packages-and-native.md).
