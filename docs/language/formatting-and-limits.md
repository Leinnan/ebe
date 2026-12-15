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
* A closure cannot move out a variable it captured. To give a value away, pass it to a
  thread or a pool job as an argument with `spawn_with` or `run_with`, or keep it in an
  `Option` and `take()` it (see [Starting a thread](threads.md#starting-a-thread)).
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
* A trait, and the impl of a trait, cannot hold constants.
* A function signature cannot use `impl Trait`.
* A type parameter cannot have a default type.
* The type parameters of a struct or an enum cannot have bounds.
* A `&dyn Sub` does not convert to a `&dyn Super`, where `Super` is a supertrait of `Sub`.
* An associated type of a supertrait must be named through that supertrait. Write
  `P: Deref<Target = T> + DerefMut`, not `P: DerefMut<Target = T>`.
* An inherent impl is written for a generic type with its own parameters
  (`impl<T> Matrix<T>`), not for one instance of it (`impl Matrix<f64>`,
  `impl<T> Wrapper<Vec<T>>`). Put methods that only one instance has in a trait, and
  implement the trait for that instance: `trait Determinant { fn determinant(&self) -> f64; }`
  and `impl Determinant for Matrix<f64>`.

### Syntax that does not exist

The compiler reports each of these as one error that explains the limit:

* tuple structs (`struct Wrap(i32);`);
* array patterns (`[first, _]`);
* type arguments in a pattern (`Some::<i32>(n)`);
* a constant as the end of a range pattern (`0..=LIMIT`).

A struct literal in the head of an `if`, `while`, `for` or `match` must be in parentheses.

### Constants

These limits concern [Constants](basics.md#constants):

* A constant cannot hold a `String`, a `Vec` or a pointer. Use a
  [static](basics.md#statics) for such values.
* A constant of a struct or an array type cannot be used as a pattern.
* The impl of a generic type cannot hold constants.
* A constant cannot be declared inside a function. Declare it at the top level of a file.

### Memory and arithmetic

* A slice of a `Vec` or an array is a read-only `[T]`, unless it is taken from
  `as_mut_slice()` (see [Writing through a slice](basics.md#writing-through-a-slice-mut-t)).
* Integer arithmetic wraps on overflow, including `MIN / -1`. Only division by zero
  panics. The `checked_`, `overflowing_` and `saturating_` methods of the integer types
  report when a result does not fit (see [Numbers](core-library.md#numbers)).
* A temporary created in a `let` lives until the end of the enclosing block when the
  variable's type may point into it: a reference, a `str`, a slice, a closure or a type
  parameter (see [Temporaries](ownership.md#temporaries)).
* The compiler does not report references that outlive the value they point to. This is by
  design, because Ebe has no lifetimes (see
  [References and raw pointers](ownership.md#references-and-raw-pointers)).

### Nesting depth

Code nests at most 512 levels deep, counted in the nodes of its syntax tree. A pair of
parentheses, a block, and one link of a chain such as `a + b + c` or `x.f().g()` each count
as one level. Deeper code produces one error that asks for the code to be split, not a
crash. Typical code stays far below the limit.
