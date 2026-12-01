# Ownership, references and cleanup

## Ownership, moves and copies

Every value has one owner. Assigning it, passing it to a function or returning it **moves**
it; using a moved value is a compile error:

```ebe
let a: Vec<i32> = Vec::new();
let b = a;
a.len();        // error: use of moved value `a`
```

Numbers, `bool`, `char`, `str`, `[T]`, references, raw pointers and function pointers are
copied instead. A struct or enum is copied only when marked `#[copy]`, which requires all of
its fields to be copy and forbids a destructor. A generic `#[copy]` type such as
`Option<T>` is copy when its type arguments are. Everything else can be duplicated explicitly
with `.clone()`, which the compiler derives for every type that has no destructor (see
*Cleanup*).

Moving a single field out of a struct is not allowed; destructure the whole value instead:

```ebe
let Pair { first, second } = pair;
```

## References and raw pointers

`&x` and `&mut x` create references. Mutability is checked: assigning through `&T`, or
taking `&mut` of an immutable variable, is an error. **Validity is not checked**: there are
no lifetimes, and it is the programmer's job not to keep a reference to a value that has been
moved, dropped or reallocated (for example a `&T` into a `Vec` across a `push`).

Raw pointers are for the implementation of data structures and for calling C:

```ebe
use core::{alloc, dealloc};

unchecked {
    let p: *i32 = alloc::<i32>(4);
    p.add(1).write(7);          // also: p.offset(n), p.read(), p.is_null(), *p
    dealloc(p);
}
```

Dereferencing a raw pointer, pointer arithmetic, calling `extern` functions and calling
`unchecked fn`s are only allowed inside an `unchecked { }` block or an `unchecked fn`.
Related built-ins: `null::<T>()`, `size_of::<T>()`, `align_of::<T>()`,
`slice_from_raw(ptr, len)`, `str_from_raw(ptr, len)`, `forget(value)`.
For `str_from_raw`, the address and length must describe valid UTF-8 bytes that stay
alive and unchanged for as long as the view is used.

## Cleanup: `drop` and `defer`

A type gets a destructor by implementing `Drop`. It runs when an owned value goes out of
scope, in reverse order of declaration; values that were moved away are not dropped here.

```ebe
struct File { handle: *u8 }

impl Drop for File {
    fn drop(&mut self) { unchecked { fclose(self.handle); } }
}
```

A destructor runs exactly once: calling `drop` yourself is an error. A type with a destructor
owns something its fields do not describe, so the compiler does not clone it field by field.
Implement `Clone` for it to make it clonable; `.clone()` then uses that impl, also when the
value sits inside another type such as a `Vec`. Without one, cloning the type or anything
that contains it is a compile error.

`defer` schedules an expression to run when the enclosing block exits, by any path
(`return`, `?`, `break`, or falling off the end), interleaved with drops in reverse order:

```ebe
let lock = acquire();
defer release(&lock);
```

A value made only to be used once, such as what a call returns before a field of it is read,
is a *temporary*. One made in a statement goes at the end of the statement. One made in a
`let` goes at the end of the `let` when the variable's type cannot point into it (numbers,
`String`, `Vec`, structs of such), and lives to the end of the block when it may (a
reference, a `str`, a slice, a closure, a type parameter): Ebe has no borrow checker to say
whether it does, so it keeps it.

```ebe
let n = *counter.lock();      // an `i32`: the lock is let go here
*counter.lock() += 1;         // so this does not wait for it
let name = first(&people());  // a `str` may point into the `Vec`, which stays to the end of the block
```

Each round of a loop has its own: what `while let` looks at goes at the end of the round.
