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
`needs_drop::<T>()`, `is_copy::<T>()`, `type_id::<T>()`, `type_name::<T>()`, `development_build()`, `slice_from_raw(ptr, len)`, `str_from_raw(ptr, len)`, `forget(value)`.
For `str_from_raw`, the address and length must describe valid UTF-8 bytes that stay
alive and unchanged for as long as the view is used.

### The debug allocator

In a development build, every block Ebe code allocates (`Vec`, `String`, `Box`, `alloc`
and the rest all go through `core::alloc_bytes`) comes from a debug allocator. It catches
the mistakes unchecked code makes with memory and stops the program with a report:

| Mistake | When it is found |
|---|---|
| A block freed twice, or resized after it was freed | At the second free or resize |
| A pointer freed that the allocator did not hand out (memory from C, a pointer into a block) | At the free |
| Writing past the end of a block | When the block is freed or resized |
| Writing to a block after it was freed | When the block leaves the quarantine (below) |

```text
$ ebe run
ebe: a block of 40 bytes was freed after it was freed
  allocation #3, at 0x1009402f0
  allocated at:
    make
    main
  freed at:
    release
    main
  found at:
    release
    main
```

Fresh memory is filled with `0xA5` and freed memory with `0xDD`, so a value read from
memory that was never written, or from memory already freed, is recognisable. A freed block
is not given back at once: up to 32 MiB of freed blocks wait in a quarantine and are checked
when they leave it. A resized block always moves, so a pointer kept into the old one reads
`0xDD`. Reading freed memory is not trapped, references to dropped stack values are not
caught, and memory that C code allocates is not tracked.

Each block costs 208 bytes more than it asks for, and a program that does little but
allocate runs about three times slower. `EBE_ALLOC=system` turns the debug allocator off,
and `EBE_ALLOC_BREAK=<n>` stops at the allocation a report numbers `#n` with a breakpoint
trap, where a debugger shows who made it. Release builds use the C allocator as it is, with
nothing added. Memory from C functions goes back to C's `free` and memory from `alloc` to
`dealloc`: mixing them is one of the mistakes the debug allocator reports.

### Guard pages

`EBE_ALLOC=guard` lays every block out on pages of its own, ending right at a page that no
access is allowed to, and closes the pages of a freed block while it waits in the
quarantine. A read or write past the end of a block, or through a pointer to a freed one,
then stops the program at the instruction that did it, where `debug` notices only writes,
and only later:

```text
$ EBE_ALLOC=guard ebe run
ebe: a block of 32 bytes was used after it was freed
  allocation #4017, at 0x112e3ffe0
  allocated at:
    make
    main
  freed at:
    release
    main
  found at:
    read_late
    main
```

| Mistake | `debug` | `guard` |
|---|---|---|
| Freed twice, freed but not handed out | At the free | At the free |
| Written past the end | When freed or resized | At the access |
| Read past the end | Not caught | At the access |
| Written after freeing | When it leaves the quarantine | At the access |
| Read after freeing, or through a pointer into a `Vec` that grew | Reads `0xDD` | At the access |
| A reference to a dropped stack value | Not caught | Not caught |

Only the bytes up to the block's alignment can be written past its end unnoticed until it is
freed. Each block takes at least three pages and two system calls, and the last 8192 freed
blocks stay closed; leak reports work the same. It is for finding one mistake rather than for
running everything under: Linux allows a process about 65 thousand mappings and a block takes
two, so a program with more than about 30 thousand blocks in use stops with a report that
says so. Guard pages are there on macOS and Linux; elsewhere `guard` means `debug`. A fault
that is not on a block's pages, such as a null pointer read, crashes as it would without
them.

### Leak reports

When `main` returns, the debug allocator looks for blocks that are still allocated and that
nothing refers to any more, and reports them grouped by where they were allocated, the
places with the most bytes first. The program's exit code is not changed.

```text
$ ebe run
ebe: when the program ended, 3 blocks (30 bytes) were still allocated and nothing referred to them
  3 blocks, 30 bytes, the first allocation #9, allocated at:
    grow_for
    push
    fmt
    lose
    main
  (EBE_LEAKS=0 leaves this report out)
```

A block counts as referred to when a pointer to it, or into it, is in a static, on the
stack of the thread that looks, in any thread's thread-local values, or in another block
that is referred to. So memory a static or a long-lived `Vec` still owns is not reported,
and neither is memory the program did not free because it ended. The search is
conservative: any word that happens to hold a block's address keeps it, so a leak can go
unreported, but a block reported was really out of reach. The stacks of other threads are
not searched, so there is no report at exit while a thread `thread::spawn` started still
runs, and one asked for from code while other threads hold memory on their stacks may name
it.

Code can ask too:

| Function | What it does |
|---|---|
| `core::leak_checkpoint()` | A point to count from |
| `core::leaks_since(checkpoint)` | How many blocks, and bytes, allocated since then are out of reach |
| `core::report_leaks_since(checkpoint)`, `core::report_leaks()` | Write the report, as at exit; the result is the number of blocks |
| `core::keep_reachable(ptr)` | Count a block as referred to, for memory only C holds a pointer to |
| `core::count_thread(started)` | Count a thread started through C, so that no report is made at exit while it runs |

The ones that count and report answer 0 in release builds, with `EBE_ALLOC=system`, and
on Windows and the web, where the program's static data is not found. `EBE_LEAKS=0` leaves
out the report at exit only.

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
