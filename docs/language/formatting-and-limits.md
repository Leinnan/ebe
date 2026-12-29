# Formatting and current limits

This chapter describes what the formatter, `ebe fmt`, changes in source code, and lists
what the language and the compiler do not do yet. Each limit links to the chapter that
explains the feature it concerns.

## What `ebe fmt` changes

`ebe fmt` normalizes indentation and spacing, and puts each statement on its own line. A
block that holds several statements is spread over several lines. The formatter keeps your
other line breaks, and it never reorders or removes code.

## Current limits

### Language

* Ebe has no macros.
* Every thread is a thread of the operating system, and every call that waits blocks its
  thread. A `Poller` serves many sockets on one thread, but the program writes the event
  loop itself (see [Many connections on one thread](core-library.md#many-connections-on-one-thread)).
* `async` and `await` are reserved words, and they do nothing yet.
* A closure that can be called more than once cannot move out a variable it captured. A
  [`once` closure](structs-enums-closures.md#closures-that-are-called-once) can. The
  compiler does not infer `once` for a closure that is stored in a variable without a type.
* The compiler does not prove that a program has no data races. `Send` and `Sync` keep
  values that are not safe to share from crossing between threads, but the programmer is
  responsible for using references correctly (see
  [Closures that cross threads](threads.md#closures-that-cross-threads)).
* Reflection describes types, not functions. Methods cannot be found or called through it
  (see [Reflection](reflection.md)).

### Traits

These limits concern [Generics and traits](generics-and-traits.md#traits):

* A trait cannot be implemented for every type at once, as in
  `impl<T: Shape> Named for T`.
* An array length cannot depend on a type parameter. `[u8; T::BYTES]` is an error, also
  when `BYTES` is a constant of a trait.
* [`impl Trait`](generics-and-traits.md#returning-impl-trait) is allowed only in the result
  of a function or an inherent method. It is not allowed in a parameter, a field or a method
  of a trait.
* A type parameter cannot have a default type.
* The type parameters of a struct or an enum cannot have bounds.
* An associated type of a supertrait must be named through that supertrait. Write
  `P: Deref<Target = T> + DerefMut`, not `P: DerefMut<Target = T>`.
* An inherent impl is written for a generic type with its own parameters
  (`impl<T> Matrix<T>`), not for one instance of it (`impl Matrix<f64>`,
  `impl<T> Wrapper<Vec<T>>`). Put methods that only one instance has in a trait, and
  implement the trait for that instance: `trait Determinant { fn determinant(&self) -> f64; }`
  and `impl Determinant for Matrix<f64>`.

### Syntax that does not exist

Ebe's syntax looks like Rust's, so programmers often write Rust that Ebe does not have. The
compiler reports each such construct as one error with the Ebe form. It reads
on as if the Ebe form had been written, so the rest of the file is still checked. Editors
offer a quick fix where the rewrite is mechanical. `ebe check --format json` includes the
same replacements (see [Diagnostics for tools](../getting-started.md#diagnostics-for-tools)).

| Rust | Ebe |
|---|---|
| `<'a>`, `&'a T`, `&'a str`, `'static`, `for<'a>` | `&T`, `str`, `[T]`. One error per item |
| `x: impl Trait` | `<T: Trait>` and `x: T` |
| `-> impl Fn(A) -> R` | The closure type, `-> \|A\| -> R` |
| `Fn(A) -> R`, `FnMut`, `Box<dyn Fn(A)>` | The closure type `\|A\| -> R` |
| `FnOnce(A) -> R`, `Box<dyn FnOnce(A)>` | [`once \|A\| -> R`](structs-enums-closures.md#closures-that-are-called-once) |
| `+ Send` on a closure or a `dyn` type | `send \|A\|`. A `dyn` type takes one trait |
| `mod x;`, `mod x { .. }` | Directories are [packages](packages.md) |
| `pub(crate)`, `pub(super)` | `pub`, or nothing |
| `use super::`, `self::`, `crate::`, `use a::*` | `use` with a path from the top of `src/` that names each item |
| `use std::fs;`, `std::process::exit(1)` | The path in `core`, such as `use core::fs;` |
| `HashMap`, `HashSet`, `BTreeMap`, `VecDeque` | `Map`, `Set`, `SortedMap`, `Deque`, without a `use` |
| `extern crate x;` | `[dependencies]` in `ebe.toml` and `use x;` |
| `async`, `.await`, `yield` | Ordinary functions and [threads](threads.md), an `Iterator` |
| `println!(..)`, `assert!(..)` | `println(..)`, `assert(..)` |
| `vec![a, b]` | `[a, b]`, or `Vec::new()` and `push` |
| `macro_rules!` and other macros | A function, or the code itself |
| `if let .. && ..`, `if let .. \|\| ..`, `if let` in a match guard | A nested `if`, or a `match` |
| `unsafe` | `unchecked` |
| `static mut` | A `static` of an `Atomic` or a `Mutex` |
| `extern "C" fn` | `#[export]` on a `fn` |
| `#[derive(..)]`, `#[no_mangle]`, `#![..]` | `#[copy]`, `#[export]`, `[lints]` in `ebe.toml` |
| `move \|x\|` | `\|x\|`, which captures by value |
| `\|(a, b)\|`, `\|&x\|` | A name, taken apart inside the closure |
| `ref x`, `&x`, `n @ ..` in a pattern, `..` in a tuple pattern | A name or `_` for each value |
| `r".."`, `b".."`, `r#type` | `".."`, `"..".bytes()`, another name |
| `Vec<T>::new`, `<T as Trait>::f` | `Vec::<T>::new`, `T::f` |
| `union`, `box x`, `try { .. }`, `const N: usize` in generics | `enum`, `Box::new(x)`, a function |

The compiler also reports each of these as one error that explains the limit:

* array patterns (`[first, _]`);
* type arguments in a pattern (`Some::<i32>(n)`);
* a constant as the end of a range pattern (`0..=LIMIT`).

A struct literal in the head of an `if`, `while`, `for` or `match` must be in parentheses.

### Constants

These limits concern [Constants](basics.md#constants):

* A constant cannot hold a `String`, a `Vec` or a pointer. Use a
  [static](basics.md#statics) for such values.
* A constant of a struct or an array type cannot be used as a pattern.
* An array length cannot call a function. Give the result a `const` item, and use that as
  the length.
* A constant of a generic impl cannot be an array length or a pattern. A `const` item that
  holds its value can be both.
* A constant cannot be declared inside a function. Declare it at the top level of a file.

### Memory and arithmetic

* A slice of a `Vec` or an array is a read-only `[T]`, unless it is taken from
  `as_mut_slice()` (see [Writing through a slice](basics.md#writing-through-a-slice-mut-t)).
* Integer arithmetic wraps on overflow while the program runs, including `MIN / -1`, unless
  the profile sets [`overflow_checks`](../packages-and-native/dependencies.md#overflow-checks).
  Without it, only division by zero panics. Overflow while compiling is an error. The `checked_`,
  `overflowing_` and `saturating_` methods of the integer types report when a result does
  not fit (see [Numbers](core-library.md#numbers)).
* A temporary created in a `let` lives until the end of the enclosing block when the
  variable's type may point into it: a reference, a `str`, a slice, a closure or a type
  parameter (see [Temporaries](ownership.md#temporaries)).
* Ebe has no lifetimes, by design, so the compiler does not report every reference that
  outlives its value. It reports the
  [cases that the code proves](ownership.md#dangling-references-that-the-compiler-reports).
  It also warns about [references used across a change](ownership.md#references-across-a-change).

### Nesting depth

Code nests at most 512 levels deep, counted in the nodes of its syntax tree. A pair of
parentheses, a block, and one link of a chain such as `a + b + c` or `x.f().g()` each count
as one level. Deeper code produces one error that asks for the code to be split, not a
crash. Typical code stays far below the limit.
