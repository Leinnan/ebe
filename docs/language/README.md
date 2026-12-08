# The Ebe language

Ebe keeps Rust's surface syntax and removes most of its machinery. There are no lifetimes,
no borrow checker and no macros. What remains is a small language with value
semantics, ownership and deterministic cleanup, explicit raw pointers for low-level work, and
`Result` as the built-in way to handle failure.

This reference describes what the compiler implements today, in thirteen chapters:

1. [Projects and packages](packages.md): a package is a directory, imports with `use`,
   visibility, path dependencies and C sources in a package.
2. [Types, variables and control flow](basics.md): the built-in types, `let`, functions and
   `main`, constants, loops, statics, slices, and `include_str` / `include_bytes`.
3. [Structs, enums, tuples and closures](structs-enums-closures.md): structs, enums and
   exhaustive `match`, patterns, `let ... else`, tuples, and closures that capture by value.
4. [Ownership, references and cleanup](ownership.md): one owner per value, moves and
   `#[copy]`, references without lifetimes, raw pointers and `unchecked`, `Drop`, `defer`
   and temporaries.
5. [Errors: `Result`, `Option` and `?`](errors.md): `?`, the automatic wrapping of errors,
   and a `main` that returns a `Result`.
6. [Generics and traits](generics-and-traits.md): monomorphised generics and bounds, traits
   with bodies, supertraits and associated types, operators, iterators, trait objects, `Box`
   and `Deref`.
7. [Equality, ordering, hashing, formatting](equality-and-formatting.md): what every type
   gets without an impl, format strings, assertions, panics and `#[track_caller]`.
8. [Reflection](reflection.md): `#[reflect]` types, `type_info`, values read and built
   through `core::reflect`, `core::json`, `core::ron`, `core::toml`, `core::csv` and
   `core::msgpack`.
9. [Threads](threads.md): `core::thread`, `Send` and `Sync`, closures that cross threads,
   `Arc`, locks, channels, pools and atomics.
10. [Tests, documentation and warnings](tests-and-docs.md): `#[test]` and `_test.ebe` files,
    `ebe test`, doc comments, `ebe doc` and examples run as tests, and the compiler's warnings.
11. [The core library](core-library.md): collections, text, I/O, files, time, processes,
    command-line arguments, terminals, signals, paths, networking, HTTP, WebSocket and TLS.
12. [Calling C](calling-c.md): `extern "C"` blocks, structs by value, C calling Ebe, closures
    as callbacks, `#[cfg]` and variadic functions.
13. [Formatting and current limits](formatting-and-limits.md): what `ebe fmt` does, and what
    the language does not do yet.

Packages, dependencies and native builds are covered in more depth in
[Packages, Dependencies & Native C](../packages-and-native.md).
