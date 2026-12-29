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

**The compiler does not check that every reference is valid.** Ebe has no lifetimes, so
the programmer must make sure that no reference outlives its value. A reference becomes
invalid when its value is moved, dropped or reallocated. For example, a `&T` into a `Vec`
becomes invalid when a `push` makes the `Vec` reallocate its elements. The compiler reports
only the cases that the next two sections describe.

### Dangling references that the compiler reports

A *dangling reference* points at memory whose value is gone. The same applies to a `str`, a
slice, and a struct or closure that holds a reference. The compiler reports one when the
code proves it.

A function that returns a reference into its own local variables is an error:

```ebe
fn title() -> str {
    let text = String::from("Report");
    text.as_str()   // error: returns a reference into `text`
}
```

The error covers a reference to a local variable, to a temporary and to a parameter taken by
value. It covers memory that such a value owns, such as an element of a local `Vec`. It
also covers a reference inside the result, as in `Some(&local)` or `Box::new(&local)`.

A use of a reference after its value was moved, dropped or replaced is the warning
`dangling-reference`:

```ebe
let mut name = String::from("old");
let view = name.as_str();
name = String::from("new");
println("{}", view);   // warning: `name` got a new value
```

The compiler follows a reference through the functions that receive and return it. It reads
their bodies for this.

The compiler says nothing when it cannot prove the error. These are the main cases:

* A reference that passes through a raw pointer, a function pointer, a `dyn` call, a trait
  method of a type parameter or a `static`.
* A reference that is stored through a `&mut`, or pushed into a collection.
* A variable after a `&mut` of it was taken, such as after a call of a `&mut self` method.
* A variable whose value can change through a `&`, such as a `Cell` or a `Mutex` that holds a
  reference, after a `&` of it was taken.
* An error that depends on which way a condition goes.

A program that compiles without these reports can still have dangling references.

### References across a change

A `Vec`, a `String` or a `Map` can move its elements to new memory when it grows. A
reference that points into the old memory is then *stale*. The warning `stale-reference`
reports the use of such a reference:

```ebe
let mut v: Vec<i32> = Vec::new();
v.push(1);
let first = &v[0];
for i in 0..100 {
    v.push(i);
}
println("{}", *first);   // warning: `push` may have moved or freed that memory
```

It is a warning because a call such as `push` does not always move the elements. Take the
reference again after the change, copy the value, or keep an index instead of a reference.

The compiler reads the body of each called function to find out whether it can move or free
memory. Functions and types that you write are covered in the same way as `core`. These changes
are reported:

* A call that can grow a collection, such as `push`, `insert`, `reserve` or `push_str`.
* `clear`, which drops the elements that a reference points at.
* A new value for a field, such as `doc.title = String::new()`, when a reference points
  into the old one.
* A function that you write and that does one of these through a `&mut` parameter.

The warning is reported when the change is on any way to the use, such as in one branch of
an `if`. These cases are not reported:

* Methods that keep the memory, such as `pop`, `remove`, `sort` and `truncate`. A reference
  can then point at another element.
* A reference taken from a collection whose room was reserved, with `reserve` or
  `with_capacity`, in the same function.
* A field that a called function replaces only on some of its ways, as when it is filled
  on first use.
* A change through a `&mut` that can point at more than one value.
* A change through a raw pointer in the function itself, a function pointer, a `dyn` call, a trait
  method of a type parameter or a `static`.
* A reference that is kept inside a collection, and a value shared with `Arc`.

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
| `core::leak(value)` | Moves `value` into memory that lives as long as the program and returns a `&mut` to it. The [leak check](debugging-memory.md#memory-that-stays-allocated-on-purpose) does not report it. |
| `Box::into_raw(boxed)` | Gives up a box and returns the pointer to its value, for C. `Box::from_raw` takes it back (see [memory that C holds](debugging-memory.md#memory-that-c-holds)). |

### Finding memory errors

A development build allocates memory through a debug allocator. It stops the program with
a report when unchecked code frees a block twice, writes past the end of a block or uses
memory after freeing it. It also reports memory that leaked. `EBE_ALLOC=guard-sample` and
`EBE_ALLOC=guard` catch more errors at the instruction that makes them. See
[*Debugging memory*](debugging-memory.md) for what the allocator catches, its
settings and its leak reports.

## Parent links: `Weak`

An `Arc<T>` from `core::sync` is a reference-counted pointer, so a value can have several
owners. Two values that own each other through `Arc`s are never dropped. In a tree, let the
parent own its children and let each child refer to its parent with a `Weak<T>`. A `Weak` is
a reference that does not own the value.

```ebe
use core::sync::{Arc, Weak};

struct Folder {
    name: String,
    parent: Weak<Folder>,
    children: Vec<Arc<Folder>>,
}

fn file(name: str, parent: &Weak<Folder>) -> Arc<Folder> {
    let parent = parent.clone();
    Arc::new(Folder { name: String::from(name), parent, children: Vec::new() })
}

fn parent_name(folder: &Arc<Folder>) -> String {
    match folder.parent.upgrade() {
        Some(parent) => parent.name.clone(),
        None => String::from("nothing"),
    }
}

fn main() {
    let root = Arc::new_cyclic(|me: &Weak<Folder>| {
        let mut children = Vec::new();
        children.push(file("notes", me));
        Folder { name: String::from("home"), parent: Weak::new(), children }
    });
    let notes = root.children[0].clone();
    println("{} is in {}", notes.name, parent_name(&notes));
    drop_folder(root);
    println("{} is in {}", notes.name, parent_name(&notes));
}

fn drop_folder(_folder: Arc<Folder>) {}
```

```text
notes is in home
notes is in nothing
```

* `downgrade()` returns a `Weak` for the value of an `Arc`.
* `upgrade()` returns `Some` with a new owner while the value is alive, and `None` after the
  last `Arc` is dropped. A `Weak` allows no other access to the value.
* `Arc::new_cyclic` builds a value that needs a `Weak` to itself, such as a parent that
  creates its own children. `upgrade()` returns `None` until `new_cyclic` returns.
* `Weak::new()` returns a `Weak` that refers to no value.
* The value is dropped with its last `Arc`. Its memory is freed with its last reference of
  either kind.

A value behind an `Arc` cannot be changed. To set a parent after both values exist, declare
the field as a `Mutex<Weak<Folder>>`.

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
