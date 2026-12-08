# Formatting and current limits

## Formatting

`ebe fmt` normalises indentation and spacing, puts each statement on its own line and opens
multi-statement blocks. It keeps your own line breaks elsewhere and never reorders or removes
code.

## Current limits

* No macros.
* Threads are those of the operating system and every call that waits holds one; a
  `Poller` serves many sockets on one thread, but its loop is written by hand. `async` and
  `await` are reserved words and do nothing yet.
* A closure cannot give away a variable it captured; hand the value to a thread or a pool
  job as an argument (`spawn_with`, `run_with`), or keep it in an `Option` and `take()` it.
* Freedom from data races is not proved: `Send` and `Sync` keep values that are not made
  for it from crossing between threads, and references are yours to keep right.
* Traits: no impl for every type at once (`impl<T: Shape> Named for T`), no constants in
  a trait or in the impl of a trait, no `impl Trait` in a signature, no default for a type parameter, no bounds
  on the type parameters of a struct or an enum, and a `&dyn Sub` is not a `&dyn Super`.
  An associated type of a supertrait is named through that trait: `P: Deref<Target = T> +
  DerefMut`, not `P: DerefMut<Target = T>`.
* Constants cannot hold a `String`, a `Vec` or a pointer (use a `static`); a constant of a
  struct or array type cannot be a pattern. The impl of a generic type cannot have constants,
  and a constant cannot be declared inside a function: declare it in the file.
* A slice of a `Vec` or array is a read-only `[T]` unless it is taken from `as_mut_slice()`.
* Integer arithmetic wraps, including `MIN / -1`; only division by zero panics. The
  `checked_`, `overflowing_` and `saturating_` methods of the integer types say when it
  would not fit.
* A temporary made in a `let` whose type may point into it (a reference, `str`, a slice, a
  closure, a type parameter) lives until the end of the enclosing block.
* Diagnostics for references that outlive their target do not exist by design.
* Reflection describes types, not functions: methods cannot be found or called through it.
* Code nests at most 512 levels deep, counted in the nodes of its syntax tree (a pair of
  parentheses, a block, one link of a chain like `a + b + c` or `x.f().g()`). Deeper code is
  one error that asks for it to be split, not a crash; real code stays far below the limit.
