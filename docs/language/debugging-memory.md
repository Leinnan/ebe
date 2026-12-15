# Debugging memory

This chapter covers the debug allocator, which finds memory errors in `unchecked` code
while a development build runs. It describes what the allocator catches, guard pages for
finding an error at the instruction that makes it, and the reports of leaked memory.

## The debug allocator

In a development build, every block of memory that Ebe code allocates comes from a debug
allocator. That includes the memory of `Vec`, `String`, `Box` and `alloc`, because they
all allocate through `core::alloc_bytes`. Programs built for the web do not use it.

The debug allocator catches the memory errors that unchecked code can make. When it finds
one, it stops the program with a report:

| Error | When it is found |
|---|---|
| A block freed twice, or resized after it was freed | At the second free or resize |
| A pointer freed that the allocator did not return (memory from C, a pointer into a block) | At the free |
| Writing past the end of a block | When the block is freed or resized |
| Writing to a block after it was freed | When the block leaves the quarantine (see below), or at the latest when `main` returns or the test ends |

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

### How it works

* New memory is filled with the byte `0xA5`, and freed memory with `0xDD`. A value read
  from memory that was never written, or from memory already freed, is then easy to
  recognize.
* A freed block is not reused at once. Up to 32 MiB of freed blocks wait in a quarantine,
  and the allocator checks each block when it leaves the quarantine. Blocks that still wait
  when `main` returns or a test ends are checked then.
* A resized block always moves to a new address, so a pointer kept into the old block
  reads `0xDD`.
* Memory from C functions must go back to C's `free`, and memory from `alloc` must go back
  to `dealloc`. Mixing them up is one of the errors that the debug allocator reports.

The debug allocator does not trap reads of freed memory, does not catch references to
stack values that were dropped, and does not track memory that C code allocates.

### Cost and settings

Each block uses 208 bytes more than it asks for. A program that does little but allocate
runs about three times slower. Release builds use the C allocator directly, with no
checks added.

| Variable | Effect |
|---|---|
| `EBE_ALLOC=debug` | The default in a development build: the checks above. |
| `EBE_ALLOC=guard` | Guard pages, described in the next section. |
| `EBE_ALLOC=system` | Turns the debug allocator off and uses the C allocator. |
| `EBE_ALLOC_BREAK=<n>` | Stops at the allocation that a report numbers `#n`, with a breakpoint trap. A debugger then shows which code made the allocation. |

## Guard pages

`EBE_ALLOC=guard` places every block on separate memory pages. Each block ends right
before a page that the program is not allowed to access. While a freed block waits in the
quarantine, its pages are closed too. A read or a write past the end of a block, or
through a pointer to a freed block, then stops the program at the instruction that made
it. The `debug` mode notices only writes, and only later.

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

| Error | `debug` | `guard` |
|---|---|---|
| Freed twice, or freed but not returned by the allocator | At the free | At the free |
| Written past the end | When freed or resized | At the access |
| Read past the end | Not caught | At the access |
| Written after freeing | When it leaves the quarantine, or at the end of `main` or of the test | At the access |
| Read after freeing, or through a pointer into a `Vec` that grew | Reads `0xDD` | At the access |
| A reference to a dropped stack value | Not caught | Not caught |

* A block's last bytes up to its alignment can be written past its end without being
  noticed until the block is freed.
* Each block takes at least three pages and two system calls. The last 8192 freed blocks
  stay closed. Leak reports work the same as in `debug` mode.
* Guard pages are meant for finding one error, not for running every program. Linux
  allows a process about 65 thousand memory mappings, and each block takes two. A program
  with more than about 30 thousand blocks in use stops with a report that explains this.
* Guard pages work on macOS and Linux. On other systems, `guard` falls back to `debug`.
* A fault that is not on a block's pages, such as a read through a null pointer, crashes
  the program as it would without guard pages.

## Leak reports

A leak is a block that is still allocated when nothing refers to it any more. When `main`
returns, the debug allocator looks for such blocks and reports them. The report groups
the blocks by the place where they were allocated, with the places that leaked the most
bytes first. The report does not change the program's exit code.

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

A block counts as referred to when a pointer to it, or into it, is in one of these places:

* a static;
* the stack of the thread that looks for leaks;
* the thread-local values of any thread;
* another block that is referred to.

So memory that a static or a long-lived `Vec` still owns is not reported. Neither is
memory that the program did not free because it ended.

The search is conservative. Any word in memory that happens to hold a block's address
keeps the block, so a leak can go unreported. A block that is reported, however, was
really out of reach.

The stacks of other threads are not searched. So no report is made at exit while a thread
that `thread::spawn` started is still running. A report that code asks for while other
threads hold memory on their stacks may name that memory as leaked.

### Checking for leaks from code

| Function | What it does |
|---|---|
| `core::leak_checkpoint()` | Returns a checkpoint to count from. |
| `core::leaks_since(checkpoint)` | Returns how many blocks, and how many bytes, allocated since the checkpoint are out of reach. |
| `core::report_leaks_since(checkpoint)`, `core::report_leaks()` | Writes the report, as at exit, and returns the number of blocks. |
| `core::keep_reachable(ptr)` | Counts a block as referred to, for memory that only C holds a pointer to. |
| `core::count_thread(started)` | Counts a thread that was started through C, so that no report is made at exit while it runs. |

The functions that count and report return 0 in release builds and with
`EBE_ALLOC=system`. They also return 0 on Windows and on the web, because the allocator
cannot find the program's static data there. `EBE_LEAKS=0` leaves out only the report at
exit.

Tests check for leaks too (see [*Tests*](tests-and-docs.md#tests)).
