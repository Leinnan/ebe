# Ownership, references and cleanup

This chapter covers how Ebe manages values and memory: owners, moves and copies,
references, raw pointers, and the destructors and `defer` blocks that clean up when a
scope ends.

## Ownership, moves and copies

Every value has one owner, such as a variable. Assigning a value, passing it to a function
or returning it **moves** it to a new owner. Using a value after it was moved is a compile
error:

```ebe
let a: Vec<i32> = Vec::new();
let b = a;
a.len();        // error: use of moved value `a`
```

Some types are copied instead of moved. These are the copy types:

* numbers, `bool`, `char`, `str` and slices `[T]`;
* references, raw pointers and function pointers;
* structs and enums marked `#[copy]`.

`#[copy]` requires all fields of the type to be copy types, and a `#[copy]` type cannot
have a destructor. A generic `#[copy]` type such as `Option<T>` is a copy type when its
type arguments are.

A value of any other type is duplicated with `.clone()`. The compiler derives `clone` for
every type that has no destructor (see [*Cleanup*](#cleanup-drop-and-defer)).

Moving a single field out of a struct is not allowed. Take the whole value apart with a
pattern instead:

```ebe
let Pair { first, second } = pair;
```

## References and raw pointers

`&x` creates a reference to `x`, and `&mut x` creates a mutable reference. The compiler
checks mutability: assigning through a `&T`, or taking `&mut` of an immutable variable, is
an error.

**The compiler does not check that a reference is valid.** Ebe has no lifetimes, so the
programmer must make sure that no reference outlives its value. A reference becomes
invalid when its value is moved, dropped or reallocated. For example, a `&T` into a `Vec`
becomes invalid when a `push` makes the `Vec` reallocate its elements.

Raw pointers are for implementing data structures and for calling C:

```ebe
use core::{alloc, dealloc};

unchecked {
    let p: *i32 = alloc::<i32>(4);
    p.add(1).write(7);          // also: p.offset(n), p.read(), p.is_null(), *p
    dealloc(p);
}
```

These operations are allowed only inside an `unchecked { }` block or an `unchecked fn`:

* dereferencing a raw pointer;
* pointer arithmetic;
* calling `extern` functions;
* calling an `unchecked fn`.

These built-in functions are related to raw pointers and types:

| Function | Returns or does |
|---|---|
| `null::<T>()` | A null `*T`. |
| `size_of::<T>()`, `align_of::<T>()` | The size and the alignment of `T`, in bytes. |
| `needs_drop::<T>()` | Whether dropping a `T` runs any code. |
| `is_copy::<T>()` | Whether `T` is a copy type. |
| `type_id::<T>()`, `type_name::<T>()` | A number and a name for `T` (see [*Generics*](generics-and-traits.md#what-a-type-parameter-can-do)). |
| `development_build()` | Whether the program is a development build. |
| `slice_from_raw(ptr, len)` | A slice of `len` elements that starts at `ptr`. |
| `str_from_raw(ptr, len)` | A `str` of `len` bytes that starts at `ptr`. The bytes must be valid UTF-8 and must stay alive and unchanged for as long as the `str` is used. |
| `forget(value)` | Takes ownership of `value` without running its destructor. |

### Finding memory errors

A development build allocates memory through a debug allocator. It stops the program with
a report when unchecked code frees a block twice, writes past the end of a block or uses
memory after freeing it. It also reports memory that leaked. `EBE_ALLOC=guard` catches more
errors at the instruction that makes them. See
[*Debugging memory*](debugging-memory.md) for what the allocator catches, its
settings and its leak reports.

## Cleanup: `drop` and `defer`

A type gets a destructor by implementing the trait `Drop`. The destructor runs when an
owned value goes out of scope. Values in a scope are dropped in the reverse order of their
declaration. A value that was moved away is not dropped at the end of the scope.

```ebe
struct File { handle: *u8 }

impl Drop for File {
    fn drop(&mut self) { unchecked { fclose(self.handle); } }
}
```

### Dropping a value early

<!-- prose-allow: semicolon -->
A destructor runs exactly once, so you cannot call it yourself. A call such as
`file.drop()` is an error: "the destructor of `File` cannot be called explicitly; it runs
when the value goes out of scope". To drop a value before the end of its scope, end its
ownership earlier in one of these ways:

* Declare the value inside an inner block. It is dropped at the end of that block.
* Assign a new value to its variable. The old value is dropped at the assignment.
* Move it into a function that takes it by value and does nothing with it. It is dropped
  when that function returns:

```ebe
fn discard<T>(_value: T) {}

let file = open("save.dat");
write_header(&file);
discard(file);                // the destructor runs here
```

### Cloning a type with a destructor

A type with a destructor owns something that its fields do not describe, so the compiler
does not clone it field by field. To make such a type clonable, implement `Clone` for it.
`.clone()` then uses that impl, also when the value is inside another type such as a
`Vec`. Without an impl, cloning the type, or any type that contains it, is a compile error.

### `defer`

`defer` schedules an expression to run when the enclosing block exits by any path:
`return`, `?`, `break`, or reaching the end of the block. Deferred expressions and drops
run together, in the reverse order of their declaration:

```ebe
let lock = acquire();
defer release(&lock);
```

### Temporaries

A *temporary* is a value that is made only to be used once and that no variable holds,
such as the result of a call whose field is read at once. Ebe drops a temporary at these
points:

* A temporary made in a statement is dropped at the end of the statement.
* A temporary made in a `let` is dropped at the end of the `let` when the variable's type
  cannot point into it: numbers, `String`, `Vec`, and structs of such types.
* When the variable's type may point into the temporary (a reference, a `str`, a slice, a
  closure or a type parameter), the temporary lives to the end of the block. Ebe has no
  borrow checker to tell whether the variable does point into it, so it keeps the
  temporary alive.

```ebe
let n = *counter.lock();      // an `i32`: the lock is released here
*counter.lock() += 1;         // so this does not wait for it
let name = first(&people());  // a `str` may point into the `Vec`, which stays to the end of the block
```

Each iteration of a loop has its own temporaries. The value that `while let` matches is
dropped at the end of each iteration.
