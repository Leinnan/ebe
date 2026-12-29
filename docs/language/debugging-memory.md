# Debugging memory

This chapter covers the debug allocator, which finds memory errors in `unchecked` code
while a development build runs. It describes what the allocator catches, guard pages for
finding an error at the instruction that makes it, the reports of leaked memory, and how to
find memory that grows. It also describes what a development build does to a local variable
whose scope ended.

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
  allocation #1 of 5 x u64, at 0x1037a5d80
  allocated at:
    make  src/main.ebe:4
    main  src/main.ebe:12
  freed at:
    release  src/main.ebe:8
    main     src/main.ebe:13
  found at:
    release  src/main.ebe:8
    main     src/main.ebe:14
```

Each line of a stack is a function, then the file and line of the call that it made. A stack
starts at the first function that is not in the core library, `core`. So the frames of
`Vec::push` or `format` are left out, and `EBE_BACKTRACE=full` shows them. Release builds
and builds with `--backend llvm` print function names only (see [*Panics and
backtraces*](../getting-started.md#panics-and-backtraces)).

The second line of a report names what the block holds, as `5 x u64` does above. The
allocator knows the type that was allocated and how many values the block has room for. It
does not know the container. The block of a `Vec<Node>` shows as `4 x Node` when its
capacity is 4, and the text of a `String` shows as `u8`. The blocks of `Box`, `Arc`,
`Mutex` and `RwLock` show as `Box<Node>`, `Arc<Node>` and so on. A type is written as
`type_name` returns it. A block from `alloc_bytes` or from `grow_bytes` alone has no type.

### How it works

* New memory is filled with the byte `0xA5`, and freed memory with `0xDD`. A value read
  from memory that was never written, or from memory already freed, is then easy to
  recognize.
* A freed block is not reused at once. It waits in a quarantine until the blocks freed after
  it fill 96 MiB, counted with their headers and what C's allocator adds. About 300,000
  blocks of up to 100 bytes fit, or about 80,000 blocks of 1,000 bytes. A large block pushes
  out about as many bytes of older ones. A block larger than 96 MiB goes back at once and
  pushes out none.
* The allocator checks each block when it leaves the quarantine. Blocks that still wait
  when `main` returns or a test ends are checked then.
* A resized block always moves to a new address, so a pointer kept into the old block
  reads `0xDD`.
* Memory from C functions must go back to C's `free`, and memory from `alloc` must go back
  to `dealloc`. Mixing them up is one of the errors that the debug allocator reports.

The debug allocator does not trap reads of freed memory and does not track memory that C
code allocates. [Sampled guard pages](#sampled-guard-pages) and [guard pages](#guard-pages)
trap such reads. References to local variables are a separate case (see [*Locals whose
scope ended*](#locals-whose-scope-ended)). The compiler warns about some references that
are used [after their collection changed](ownership.md#references-across-a-change).

### Cost and settings

Each block uses 208 bytes more than it asks for. Release builds use the C allocator
directly, with no checks added.

In a development build, a program that does little but allocate runs about 2.5 to 4 times
slower than with C's allocator on macOS with Apple silicon. On Linux with x86-64 it runs 3.5
to 7 times slower. A loop that makes and drops one small box in each round is the slowest case.
A freed block is not reused while it waits in the quarantine, so a new block rarely gets memory
that is still in the processor's cache. A program that frees a lot of memory holds up to about
96 MiB more than its blocks in use need.

To measure what the checks cost a program, time it with `EBE_ALLOC=system` and without. In a
checkout of the compiler, `cargo run --release -p ebe-bench -- --alloc` times three such
programs.

| Variable | Effect |
|---|---|
| `EBE_ALLOC=debug` | The default in a development build, except under `ebe test`: the checks above. |
| `EBE_ALLOC=guard-sample` | [Guard pages for some of the blocks](#sampled-guard-pages). |
| `EBE_ALLOC=guard` | [Guard pages for every block](#guard-pages). |
| `EBE_ALLOC=system` | Turns the debug allocator off and uses the C allocator. |
| `EBE_BACKTRACE=full` | Shows every frame of the stacks, the frames of `core` included. |
| `EBE_ALLOC_BREAK=<n>` | Stops at the allocation that a report numbers `#n`, with a breakpoint trap. A debugger then shows which code made the allocation. |
| `EBE_HEAP=on` | [Reports the live memory](#find-memory-that-grows) when the program ends. |
| `EBE_HEAP_EVERY=<seconds>` | Also reports the live memory while the program runs. |

### Which mode to use

| Mode | Reads of freed memory | Time | Memory | Use it for |
|---|---|---|---|---|
| `debug` | Not caught | 1 | 1 | Everyday development |
| `guard-sample` | Caught for sampled blocks | 1.1 to 1.2 | 1.02 to 1.1 | Development, left on. The default of `ebe test` |
| `guard` | Caught | 25 to 40 | 0.6 to 70 | Finding one known error |

Time and memory are relative to `debug`. They were measured on macOS on an arm64 processor
with small programs that mostly allocate. One boxes a million numbers in turn, one formats
200,000 strings, and one keeps 300,000 strings. A program that does more between
allocations loses less. The `guard` mode costs the most memory for a program that keeps
many blocks.

## Sampled guard pages

`EBE_ALLOC=guard-sample` puts some of the blocks on guard pages. The other blocks are as in
`debug` mode. A sampled block behaves as in [`guard` mode](#guard-pages), so a read of
it after it was freed stops the program with the same report.

```text
$ EBE_ALLOC=guard-sample ebe run
ebe: a block of 16 bytes was used after it was freed
  allocation #1 of 4 x i32, at 0x30000fff0
  allocated at:
    main  src/main.ebe:3
  freed at:
    main  src/main.ebe:5
  found at:
    main  src/main.ebe:6
  EBE_ALLOC=guard-sample EBE_ALLOC_SEED=531066625 EBE_ALLOC_SAMPLE=1000 samples the same blocks again
```

The allocator samples two sorts of block:

* The first block that each stack of calls allocates, for up to 1024 stacks. An error that
  happens each time the code runs is then found in the first run.
* One block in 1000 on average after that, with random gaps. Each run chooses other blocks,
  so an error that happens rarely can be found in a later run.

| Variable | Effect |
|---|---|
| `EBE_ALLOC_SAMPLE=<n>` | Samples one block in `n` on average. The default is 1000. `1` samples every block. |
| `EBE_ALLOC_SEED=<n>` | Repeats the choice of a run. The last line of a report gives the number. |

The same seed chooses the same blocks only if the program allocates in the same order.
Threads that allocate at the same time do not.

* At most 8192 sampled blocks are in use at once. Further blocks get no guard pages.
* The report keeps the stacks of the last 1024 freed sampled blocks. A read of an older one
  still stops the program, with a report that names no stacks.
* The sampled blocks come from 1 GiB of addresses that the program reserves. Where the
  system refuses that much, it reserves less.
* The mode works on macOS, Linux and Windows on x86-64. On other systems, it falls back to `debug`.
* [`ebe test`](tests-and-docs.md#reads-of-freed-memory-fail-a-test) uses this mode when
  `EBE_ALLOC` is not set. A test that faults fails, and the other tests run.

## Guard pages

`EBE_ALLOC=guard` places every block on separate memory pages. Each block ends right
before a page that the program is not allowed to access. While a freed block waits in the
quarantine, its pages are closed too. A read or a write past the end of a block, or
through a pointer to a freed block, then stops the program at the instruction that made
it. The `debug` mode notices only writes, and only later.

```text
$ EBE_ALLOC=guard ebe run
ebe: a block of 32 bytes was used after it was freed
  allocation #1 of 4 x u64, at 0x1048a3fe0
  allocated at:
    make  src/main.ebe:4
    main  src/main.ebe:16
  freed at:
    release  src/main.ebe:8
    main     src/main.ebe:17
  found at:
    read_late  src/main.ebe:12
    main       src/main.ebe:18
```

| Error | `debug` | `guard` |
|---|---|---|
| Freed twice, or freed but not returned by the allocator | At the free | At the free |
| Written past the end | When freed or resized | At the access |
| Read past the end | Not caught | At the access |
| Written after freeing | When it leaves the quarantine, or at the end of `main` or of the test | At the access |
| Read after freeing, or through a pointer into a `Vec` that grew | Reads `0xDD` | At the access |
| A reference to a local whose scope ended | Reads `0xDD`, until the stack is used again | The same |

* A block's last bytes up to its alignment can be written past its end without being
  noticed until the block is freed.
* Each block takes at least three pages and two system calls. The last 8192 freed blocks
  stay closed. Leak reports work the same as in `debug` mode.
* Guard pages are meant for finding one error, not for running every program. Linux
  allows a process about 65 thousand memory mappings, and each block takes two. A program
  with more than about 30 thousand blocks in use stops with a report that explains this.
* Guard pages work on macOS, Linux and Windows on x86-64. On other systems, `guard` falls back
  to `debug`.
* A fault that is not on a block's pages, such as a read through a null pointer, crashes
  the program as it would without guard pages.

## Locals whose scope ended

The compiler reports many references that outlive their local variable (see
[*ownership*](ownership.md)). It cannot follow a reference through a function pointer, a
`dyn` value or a collection. A development build therefore fills the storage of such a
local with the byte `0xDD` when the scope of the local ends. A reference that was left
behind reads that value, not the old one:

```ebe
fn same(x: &i64) -> &i64 {
    x
}

fn main() {
    let pick: fn(&i64) -> &i64 = same;
    let kept: &i64;
    {
        let inner: i64 = 7;
        kept = pick(&inner);
    }
    println("{}", *kept); // a development build prints -2459565876494606883
}
```

* The build fills only a local whose address the program takes. Temporary values are not
  filled.
* A function that returns also fills its locals if a reference can leave it. It can leave
  through a result that holds a reference, or through a `&mut` parameter.
* The next call that uses the same part of the stack writes over the pattern. A closure
  that reads a local of the function that made it usually reads what its own call wrote
  there.
* Release builds fill nothing.

## Leak reports

A leak is a block that is still allocated when nothing refers to it any more. When `main`
returns or the program calls `process::exit`, the debug allocator looks for such blocks and
reports them. By default the report does not change the program's exit status. `--leaks fail`
[changes that](#failing-a-program-that-leaks).

This program forgets a tree of 53 nodes and two values that refer to each other:

```ebe
use core::sync::{Arc, Mutex};

struct Node {
    name: String,
    children: Vec<Node>,
}

fn node(depth: i32) -> Node {
    let mut children: Vec<Node> = Vec::new();
    if depth > 0 {
        for _ in 0..3 {
            children.push(node(depth - 1));
        }
    }
    Node { name: String::from("leaf"), children }
}

struct Peer {
    other: Mutex<Option<Arc<Peer>>>,
}

fn connect() {
    let a = Arc::new(Peer { other: Mutex::new(None) });
    let b = Arc::new(Peer { other: Mutex::new(None) });
    *a.other.lock() = Some(b.clone());
    *b.other.lock() = Some(a.clone());
}

fn main() {
    forget(Box::new(node(3)));
    connect();
}
```

```text
$ ebe run
ebe: when the program ended, 58 blocks (2912 bytes) were still allocated and nothing referred to them
  1 block, 48 bytes: Box<Node>
    and 53 blocks (2656 bytes) reachable only from it
    the first allocation #54, allocated at:
      main  src/main.ebe:30
  a cycle of 4 blocks, 208 bytes
    2 x Mutex<Option<core::sync::Arc<Peer>>> (160 bytes), the first allocation #55, allocated at:
      connect  src/main.ebe:23
      main     src/main.ebe:31
    2 x Arc<Peer> (48 bytes), the first allocation #56, allocated at:
      connect  src/main.ebe:23
      main     src/main.ebe:31
  a cycle is never freed by itself: make one of its `Arc` references a `Weak`, from `Arc::downgrade`,
  or clear a reference before dropping the last owner outside the cycle
  (EBE_LEAKS=0 leaves this report out)
```

### Roots and cycles

A root is a leaked block that no other leaked block refers to. It is where the program lost
the memory. The report lists only roots and cycles. The line `reachable only from it` counts
the blocks that the root keeps alive and that no other root reaches. Blocks that more than one
root or cycle reaches are counted once, in a separate line:

```text
  2 blocks (60 bytes) are reachable from more than one of these
```

A cycle is a set of blocks that refer to each other while no other leaked block refers to
any of them. Two `Arc` values that point to each other through a `Mutex` make a cycle of
4 blocks, because each lock has a block. The report names the types in the cycle and where
one block of each type was allocated.

To avoid the leak, make one of the references a `Weak`, from `Arc::downgrade`. The
[parent links](ownership.md#parent-links-weak) of a tree are the usual case. You can also
clear one of the references before you drop the last owner outside the cycle, for example by
setting an `Option<Arc<T>>` to `None`. A `Weak` is not reported as part of a cycle while its
value has an owner. The block of a dropped value that a `Weak` still refers to is not a leak.

### Groups

Roots that the same calls allocated are one group. Two calls are the same when they are on
the same line of the same function, so leaks on two lines of a function are two groups. A
value that the program forgot without a `Box` around it can have several roots, one for each
of its blocks. Cycles are grouped in the same way, and only with cycles of the same length.
A recursive function counts once, at any depth, with the line of its innermost call. The
stack of a group is the stack of its first allocation, and a stack writes recursive calls once,
with the number of calls:

```text
      deep  src/main.ebe:4
      deep  src/main.ebe:6  (4 times)
      main  src/main.ebe:11
```

The debug allocator records 12 frames of a stack, the allocator's own included. A deeper
recursion shows `(10 times or more)` and does not reach `main`.

The largest groups come first, by the bytes of their roots and of what only those reach. The
report shows 10 groups. A last line counts the blocks of the others. A block that no code of
your program allocated shows its whole stack.

A block counts as referred to when a pointer to it, or into it, is in one of these places:

* a static;
* the stack or a register of any thread;
* the thread-local values of any thread;
* another block that is referred to.

So memory that a static or a long-lived `Vec` still owns is not reported. Neither is
memory that the program did not free because it ended.

The search is conservative. Any word in memory that happens to hold a block's address
keeps the block, so a leak can go unreported. A block that is reported, however, was
really out of reach.

### Lost and possibly leaked blocks

The check separates two kinds of block:

| Kind | Meaning |
|---|---|
| Lost | Nothing refers to the block. It is leaked. |
| Possibly leaked | Only a stack slot or a register refers to it, directly or through other such blocks. |

A possibly leaked block is often not a leak. The memory of a running function looks like
this, and so does the memory of a running thread. A stack slot that no code reads again can
also hold an old address, which hides a leak. The reports, `ebe test` and `ebe run` leave
these blocks out by default. [`--leaks strict`](#failing-a-program-that-leaks) lists them,
and `core::check_leaks` counts them.

A development build zeroes the stack slot of a value that is moved out of, or passed to
`forget`. A value that is leaked that way is therefore counted as lost. The zeroing costs a
few instructions for each move.

`process::exit` runs the same checks as a return from `main`. The program also checks for
writes to freed blocks then. A panic and `process::abort` run no checks.

### Programs with threads

The check searches the stack and the registers of every thread of the process. That includes
the threads that C libraries start. So memory that a running thread holds is not reported,
and neither a detached thread nor a sleeping one hides a leak.

To read a consistent picture, the check stops the other threads and lets them go on when it
has searched. The time that they stop grows with the number of live blocks. In a
development build with 8 threads, it was about 1 millisecond or less with few live blocks and
some tens of milliseconds with 100,000. A thread that allocates or frees memory also waits until
the check and its report are done.

| System | How a thread is stopped |
|---|---|
| macOS, iOS | The check suspends the thread and reads its registers. |
| Linux, Android | The check sends the thread a real-time signal, whose handler waits until the search ends. |

On Linux and Android, the check picks a real-time signal that the program does not handle or
ignore. It installs its handler only while it runs. The signal can interrupt a C function
that waits, such as `poll` or `nanosleep`, which then fails with `EINTR`. The waits in `core`
continue after it. Call your own C functions again when they fail with `EINTR`.

A Linux thread that blocks the signal cannot be stopped. After one second the check gives up
and searches nothing. At the end of a program it writes this line:

```text
ebe: leaks were not checked because 1 thread could not be stopped (EBE_LEAKS=0 leaves this line out)
```

`leaks_since` and `report_leaks_since` write a shorter line then and return 0.
`check_leaks` writes nothing and sets `skipped`.

The search of the thread that asks for it starts in the function that called the check. The
values in the registers at that call are searched too.

### Failing a program that leaks

`ebe run --leaks` and `ebe watch --leaks` set what a leak does to the program:

| Value | Effect |
|---|---|
| `warn` | The default. The program writes the report and keeps its exit status. |
| `fail` | The program writes the report and exits with status 1. |
| `strict` | As `fail`. The report also lists the [possibly leaked](#lost-and-possibly-leaked-blocks) blocks. |
| `off` | The program does not look for leaks and prints nothing about them. |

The flag sets the variable `EBE_LEAKS` for the program. A program that you built and start
yourself reads the same variable, as in `EBE_LEAKS=fail ./app`. `0` is another spelling of
`off`. The programs that your program starts inherit the variable.

Possibly leaked blocks do not change the exit status, with `strict` either. They include
memory that running threads use, and the locals of the callers of `process::exit`. When
`main` returns while a spawned thread holds a string, `strict` writes a line like this one
before its groups. The blocks are the string and the thread's own data:

```text
ebe: when the program ended, 3 blocks (90 bytes) were possibly leaked: only a stack slot or a register referred to them
```

With `fail` or `strict`, the program also exits with status 1 when it cannot check for
leaks. It prints the reason:

* a thread cannot be stopped;
* it is a release build;
* it runs with `EBE_ALLOC=system`;
* it runs in the browser or on Windows for ARM.

```text
$ ebe run --release --leaks fail
ebe: the program fails because leaks cannot be checked in a release build (EBE_LEAKS=fail)
```

A program that ends with a status other than 0 keeps that status. This applies to
`process::exit`, to an `ExitCode` or an error from `main`, and to a panic. A panic and
`process::abort` run no checks. `--leaks` does not apply to a phone app or a web page,
because `ebe run` cannot set variables for them. It does not change
`ebe test`, which has its own `--leaks` flag (see [*Tests*](tests-and-docs.md#tests)).

### Memory that stays allocated on purpose

Some values live as long as the program, such as a table that is built once. `core::leak`
moves a value into such memory and returns a `&mut T` to it. The leak check does not report
the memory, or anything that the value owns. The value is never dropped. `core::leak` also
works in release builds, where it adds no cost to the allocation.

```ebe
use core::leak;

fn main() {
    let names: &mut Vec<String> = leak(Vec::new());
    names.push(String::from("ada"));   // kept until the program ends, and not reported
}
```

The result is `&mut T`, so you can change the value. It converts to `&T` where the value has
several readers. `forget` also skips the destructor, but the leak check reports what a
forgotten value owned.

### Memory that C holds

A C library often accepts a `void *` and passes it to your callback later. The leak check
does not search memory that C code allocated. A block that only C refers to is therefore
reported as leaked. Mark the block before you pass the pointer to C:

| Step | Call |
|---|---|
| Move a value to the heap and get its pointer | `Box::into_raw(Box::new(value))` |
| Pass the pointer to C | `core::keep_reachable(data as *u8)`, then the C function |
| Use the value in a callback that C calls again later | `&mut *(data as *T)` |
| Take the value back in the last callback | `Box::from_raw(data as *T)` |

`Box::from_raw` removes the mark. From then on, the box owns the block and frees it when the
box is dropped. A block that you take back and then lose is reported. A block that C never
passes back stays marked and is not reported, because the check cannot know whether C still
needs it. A block that you allocate with `core::alloc` keeps its mark until you free it
with `core::dealloc`.

```ebe
use core::keep_reachable;

struct Listener {
    heard: u32,
}

/// Stands in for a C library that keeps the pointer and passes it back.
struct Library {
    data: *u8,
}

fn main() {
    let data = Box::into_raw(Box::new(Listener { heard: 0 }));
    unchecked {
        keep_reachable(data as *u8);
    }
    let library = Library { data: data as *u8 };
    // later, in the callback that ends the registration
    let listener = unchecked { Box::from_raw(library.data as *Listener) };
    println("{}", listener.heard);
}
```

### Checking for leaks from code

| Function | What it does |
|---|---|
| `core::leak_checkpoint()` | Returns a checkpoint to count from. |
| `core::check_leaks(checkpoint)` | Returns a `LeakReport` of the blocks allocated since the checkpoint, and writes nothing. |
| `core::leaks_since(checkpoint)` | Returns how many blocks, and how many bytes, allocated since the checkpoint are lost. It counts every such block, not only roots. |
| `core::report_leaks_since(checkpoint)`, `core::report_leaks()` | Writes the report, as at exit, and returns the number of blocks. |
| `core::leak(value)` | Moves a value into memory that lives as long as the program, and is never reported. |
| `core::keep_reachable(ptr)` | Counts a block as referred to, for memory that only C holds a pointer to. |
| `core::count_thread(started)` | Counts a thread that was started through C in `core::threads_running()`. The leak check does not need the count. |

The functions that count and report return 0 in release builds and with
`EBE_ALLOC=system`. They also return 0 on the web and on Windows for ARM, where the allocator
cannot find the program's static data. `EBE_LEAKS` applies only to the check at exit,
not to these functions.

A `LeakReport` has these fields. `lost` and `possible` each have `blocks` and `bytes`.

| Field | Content |
|---|---|
| `lost` | The blocks that nothing refers to. |
| `possible` | The blocks that only a stack slot or a register refers to. |
| `skipped` | `None` after a search. Otherwise the reason, a `LeakSkip`, and both counts are 0. |

The reasons are `ReleaseBuild`, `SystemAllocator`, `Unsupported` (the web and Windows for ARM),
`ThreadsNotStopped(count)` and `OutOfMemory`. The count is 0 when it is not known.

```ebe
use core::{check_leaks, leak_checkpoint};

fn main() {
    let start = leak_checkpoint();
    forget(Box::new(5));
    let held = Box::new(6);
    let found = check_leaks(start);
    println("{} {} {}", found.lost.blocks, found.possible.blocks, *held);  // => 1 1 6
}
```

Tests check for leaks too (see [*Tests*](tests-and-docs.md#tests)).

## Find memory that grows

Memory that the program still refers to is not a leak. A cache that is never emptied grows
for as long as the program runs, and no leak report names it. To find such memory, look at
the live blocks by allocation site. A site is the type in a block and the calls that
allocated it, with their files and lines.

This program keeps each page that it serves:

```ebe
use core::sync::Mutex;

/// Pages that were served, kept to serve them again. Nothing ever removes one.
static PAGES: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn serve(id: u32) {
    let mut page = String::with_capacity(1000);
    page.push_str(format("page {}", id).as_str());
    PAGES.lock().push(page);
}

fn main() {
    for id in 0..100 {
        serve(id);
    }
}
```

`ebe run --heap` reports the live memory when `main` returns or the program calls
`process::exit`. The largest sites come first:

```text
$ ebe run --heap
ebe: heap when the program ended: 103160 bytes in 102 blocks live, peak 103175 bytes, 307 allocations
       bytes   blocks  type and stack
      100000      100  u8
                         serve  src/main.ebe:7
                         main   src/main.ebe:14
        3072        1  String
                         serve  src/main.ebe:9
                         main   src/main.ebe:14
          88        1  Mutex<Vec<String>>
                         PAGES        src/main.ebe:4
                         static_make  core/rt.ebe:579
                         static_get   core/rt.ebe:562
                         serve        src/main.ebe:9
                         main         src/main.ebe:14
  (EBE_HEAP=0 leaves this report out)
```

The first site is the text of the pages. The second is the buffer of the `Vec<String>`. The
type column names the values in a block, so the buffer of a `Vec<String>` shows as
`String`. The sizes are those that the program asked for.

| Number | Meaning |
|---|---|
| live | The bytes and blocks that are in use now. |
| peak | The most bytes that were in use at one time since the program started. A resize counts the old and the new block while it copies. |
| allocations | The number of allocations since the start. A resize counts as one. |

The report shows 10 sites, and a last line counts the others. It is written after the
[leak report](#leak-reports), and leaked blocks are live blocks too. `--heap` does not change
the exit status. A panic and `process::abort` write no report.

`--heap` sets the variable `EBE_HEAP=on` for the program. `ebe watch --heap` does the same.
A program that you built and start yourself reads the same variable, as in
`EBE_HEAP=on ./app`. `off` or `0` turns the report off. The programs that your program starts
inherit the variable. `ebe test` has no `--heap` flag.

### A program that does not end

`EBE_HEAP_EVERY=<seconds>` reports while the program runs, and again when it ends:

```sh
EBE_HEAP_EVERY=60 ebe run
```

The first allocation after each interval writes the report, on the thread that allocates.
No thread is added. A program that allocates nothing writes no report, and its memory does
not grow. The interval works on macOS, Linux and Windows on x86-64.

### Compare two snapshots

`core::heap_snapshot()` returns the same numbers as a value. `later.since(&earlier)` returns
what each site gained and lost. Take one snapshot when the program has warmed up, and one
after more work:

```ebe
use core::heap_snapshot;
use core::sync::Mutex;

/// Pages that were served, kept to serve them again. Nothing ever removes one.
static PAGES: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn serve(id: u32) {
    let mut page = String::with_capacity(1000);
    page.push_str(format("page {}", id).as_str());
    PAGES.lock().push(page);
}

fn main() {
    for id in 0..100 {
        serve(id);
    }
    let before = heap_snapshot();
    for id in 100..150 {
        serve(id);
    }
    println("{}", heap_snapshot().since(&before));
}
```

```text
$ ebe run
+53072 bytes in +50 blocks
       bytes   blocks  type and stack
      +50000      +50  u8
                         serve  src/main.ebe:8
                         main   src/main.ebe:19
       +6144       +1  String
                         serve  src/main.ebe:10
                         main   src/main.ebe:19
       -3072       -1  String
                         serve  src/main.ebe:10
                         main   src/main.ebe:15
```

The largest growth comes first and the largest loss last. The buffer of the `Vec` moved from
one site to another, because a different call made it grow. Memory that is allocated and
freed again between the two snapshots does not show. A snapshot does not count the memory of
snapshots, so you can keep the earlier one.

| Type | Fields |
|---|---|
| `HeapSnapshot` | `blocks`, `bytes`, `peak_bytes`, `allocations`, `sites` (largest first) and `skipped` |
| `HeapSite` | `type_name`, `frames`, `blocks` and `bytes` |
| `HeapGrowth` | `blocks`, `bytes`, `sites` (largest growth first) and `skipped` |
| `HeapSiteGrowth` | `type_name`, `frames`, `blocks` and `bytes`, negative for a loss |
| `HeapFrame` | `function`, `file` and `line` |

`{}` prints a snapshot or a difference as a table. Other threads can allocate while you
take a snapshot. The time grows with the number of live blocks: a development build took
about 80 milliseconds for 100,000 blocks.

### Where there are no snapshots

The numbers come from the debug allocator. Without it, a snapshot is empty and `skipped`
holds the reason, a `HeapSkip`. Check `skipped` before you read the numbers. `--heap` then
prints one line, such as this one:

```text
ebe: no heap report: a release build has no debug allocator
```

| Build or system | `skipped` |
|---|---|
| Release build | `ReleaseBuild` |
| `EBE_ALLOC=system` | `SystemAllocator` |
| Web | `Unsupported` |
| No memory for the snapshot | `OutOfMemory` |

On Windows for ARM, the allocator records no stacks, so the sites are grouped by type only. A build
with `--backend llvm` shows function names without files and lines, the functions of `core`
included. Both modes with guard
pages count every block, as `debug` mode does.

The peak has a size only. The allocator does not record which sites held the memory at the
peak.
