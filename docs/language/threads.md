# Threads

This chapter covers running code on several threads at once: starting threads, the `Send`
and `Sync` traits that control what may cross between them, and the shared values, locks,
channels, pools and atomics of `core::thread` and `core::sync`.

## Starting a thread

A thread runs a closure at the same time as the rest of the program. `core::thread` starts
each one on a thread of the operating system:

```ebe
use core::thread;

fn main() {
    let worker = thread::spawn(|| expensive(42));     // runs on another thread
    let here = expensive(7);                          // while this one goes on
    println("{} {}", here, worker.join());            // `join` waits and takes the result
}
```

* `thread::spawn(f)` takes a `send once` closure (see
  [Closures that cross threads](#closures-that-cross-threads)), so every value the thread
  starts with is `Send`. The closure's return value must be `Send` as well, and `join()`
  returns it.
* Dropping a `JoinHandle` waits for its thread to finish. So work is never cut off because
  no code asked for the result. A thread that was given a reference also finishes before
  the variable behind the reference goes away, as long as the handle was declared after the
  variable.
* `handle.detach()` lets a thread run independently. If `main` returns while a detached
  thread still runs, that thread ends with the program, wherever it is.
* The closure is called once, so it can move out a variable it captured, for example to
  consume the value or to send it elsewhere:

  ```ebe
  let lines: Vec<String> = read_lines();
  let worker = thread::spawn(|| count_words(lines));
  ```

  `thread::spawn_with(lines, count_words)` does the same for a function that already takes
  the value as its argument.
* A thread can share a variable of the code that started it by capturing a reference to
  the variable. This works when the variable's type is `Sync`:

  ```ebe
  let hits: Atomic<u64> = Atomic::new(0);
  let shared = &hits;
  let mut workers: Vec<thread::JoinHandle<()>> = Vec::new();
  for _ in 0..8 {
      workers.push(thread::spawn(|| { shared.fetch_add(1); }));
  }
  for worker in workers.into_iter() { worker.join(); }
  ```
* A panic in any thread ends the whole program, as a panic does everywhere in Ebe. There is
  no way to catch it.
* `thread::yield_now()` lets other threads run. `thread::current_id()` returns an id that
  tells threads apart, and `thread::available_parallelism()` returns the number of
  processors. `handle.is_finished()` returns whether a thread is done, without waiting for
  it. `core::time::sleep(duration)` pauses the thread that calls it.
* Every thread gets a stack of 8 MiB, the same size as the main thread's stack.
* `thread::spawn` panics when the system will not start another thread. A
  `thread::Builder` returns an `io::Error` instead, and can also name the thread and set
  the size of its stack:

  ```ebe
  let worker = thread::Builder::new().name("indexer").stack_size(64 << 20).spawn(|| index(root))?;
  ```

  The stack size is rounded up to a multiple of 64 KiB, which is also the smallest stack a
  thread gets. Inside the thread, `thread::current_name()` returns its name.

## `Send` and `Sync`

Two traits in `core` control which values may cross between threads. They have no methods:

* A type is **`Send`** when a value of it can be moved to another thread.
* A type is **`Sync`** when several threads can use one value of it at the same time,
  through `&` references.

The compiler works out both traits from the parts of a type. Numbers, `bool`, `char`, `str`
and function pointers are both `Send` and `Sync`. A struct, an enum, a tuple or an array is
`Send` when all of its parts are `Send`, and `Sync` when all of its parts are `Sync`. The
same holds for `String`, `Vec<T>`, `Map<K, V>`, `Box<T>` and `Option<T>`: each is `Send` or
`Sync` when the types it holds are.

| Type | `Send` | `Sync` |
|---|---|---|
| `*T` | never | never |
| `&T`, `[T]` | when `T` is `Sync` | when `T` is `Sync` |
| `&mut T`, `[mut T]` | never | never |
| `dyn Shape` | when the trait is declared `trait Shape: Send` | when the trait is declared `trait Shape: Sync` |
| a type parameter `T` | when a bound requires `T: Send` | when a bound requires `T: Sync` |
| a closure `\|A\| -> R` | never | never |
| `send \|A\| -> R` | always | never |
| `sync \|A\| -> R` | always | always |

A `&mut T` is never `Send` because references are copied, not moved. The thread that sent
it would still hold it, and both threads could write through it. A raw pointer is neither
`Send` nor `Sync`, because its type does not record who owns the memory it points to.

A type whose raw pointers own the memory they point to can declare itself `Send` with an
`unchecked impl`. The compiler cannot check this promise and trusts it:

```ebe
struct Slot<T> { ptr: *T }

unchecked impl<T: Send> Send for Slot<T> {}
```

A type that changes its contents through `&self` without a lock must opt out of `Sync`
with a negative impl:

```ebe
struct Counter { hits: i32 }           // changed through `&self` in unchecked code

impl !Sync for Counter {}
```

Both kinds of impl are written in the package that declares the type, for the type as a
whole, with an empty body. An `unchecked impl` may have bounds, and a negative impl may not.

Generic code requires the traits with a bound. Unlike `Clone`, `Send` is not assumed for a
bare type parameter `T`:

```ebe
fn hand_over<T: Send>(value: T) { /* .. */ }

trait Job: Send { fn run(&self); }     // every `Job`, also a `Box<dyn Job>`, is `Send`
```

The error message names the part of the type that is not `Send`:

```text
`Window` is not `Send`, which `hand_over` asks of `T`: its field `handle.raw` holds a `*u8`,
which is not `Send`: a raw pointer says nothing of who owns what it points at; ...
```

## Closures that cross threads

The type of a plain closure, `|A| -> R`, does not record what the closure captured, so a
plain closure is not `Send`. Two more closure types add that information:

* **`send |A| -> R`**: every value the closure captured is `Send`. The closure can be moved
  to another thread, kept in a `Vec` or sent over a channel.
* **`sync |A| -> R`**: every value the closure captured is `Send` and `Sync`, and its body
  only reads what it captured. Several threads can call it at the same time.

A `send` closure that is called once is written
[`send once |A| -> R`](structs-enums-closures.md#closures-that-are-called-once). Threads and
pool jobs take this type, so their closures can give away what they captured.

A closure gets one of these types when it is written where that type is expected. The
compiler checks its captures at that point:

```ebe
fn run_elsewhere(job: send || -> i32) { /* .. */ }

let base = 10;
run_elsewhere(|| base + 1);                    // written where a `send` closure is expected

let job: send || -> i32 = || base * 2;         // or given the type where it is made
let mut jobs: Vec<send || -> i32> = Vec::new();
jobs.push(job);
jobs.push(|| 7);
```

```text
`Window` is not `Send`, which a `send` closure asks of `window`, a variable it captures:
its field `handle` holds a `*u8`, which is not `Send`: ...
```

* A closure stored in a variable of the plain closure type cannot become `send` later.
* A `sync` closure can be used where a `send` closure is expected, and both can be used
  where a plain closure is expected. A named function can be used as any of the three.
* Inside a `sync` closure, a captured variable cannot be assigned to, and no `&mut self`
  method can be called on it. To count, use an `Atomic` or lock a `Mutex`.
* `send` and `sync` are not reserved words. They have this meaning only before the `|` of a
  closure type, and a method can still be named `send`.

These traits stop a value that is not safe to share from reaching another thread by
accident. They do not prove that a program has no data races. Ebe does not track how long a
reference is valid or who else holds one, so the owner of a value can still change it while
another thread reads it through a `&`. As with every reference, the programmer is
responsible for using a `&` shared between threads correctly.

## Sharing a value: `Arc`

A thread that captures a `&` shares a variable of the code that started it, and must finish
before that variable goes away. To share a value that must outlive any single thread, use
an `Arc<T>` from `core::sync`. An `Arc` is a reference-counted pointer: a value on the heap
with several owners, dropped when the last owner is dropped.

```ebe
use core::sync::Arc;

let names: Arc<Vec<String>> = Arc::new(load_names());
let mine = names.clone();                           // another owner: nothing is copied
let worker = thread::spawn(|| mine.len());
println("{} {}", names.len(), worker.join());
```

* The value inside an `Arc` is read through it, as through a `Box`. It cannot be changed
  through the `Arc`, because other owners may be reading it. To change it, put a `Mutex` or
  an `Atomic` inside.
* `clone()` (or `share()`) creates another owner. `strong_count()` returns the number of
  owners, and `ptr_eq` returns whether two `Arc`s own the same value.
* `downgrade()` returns a `Weak<T>`, a reference that does not own the value. Its `upgrade()`
  returns `None` after the last owner is dropped, also when another thread drops it.
* An `Arc<T>` is `Send` and `Sync` when `T` is both. An `Arc<Circle>` converts to an
  `Arc<dyn Shape>` wherever one is expected.
* A `Weak<T>` is `Send` and `Sync` when `T` is both.
* Two values that own each other through `Arc`s are never dropped. Make one of the two
  references a `Weak`, as [Parent links](ownership.md#parent-links-weak) shows.

## Locks

A `Mutex<T>` holds a value that only one thread at a time can use. `lock()` waits until no
other thread holds the lock, then returns a guard. The value is read and changed through
the guard, and the lock is released when the guard is dropped:

```ebe
use core::sync::{Arc, Mutex};

let total: Arc<Mutex<Vec<i32>>> = Arc::new(Mutex::new(Vec::new()));
let mut workers: Vec<thread::JoinHandle<()>> = Vec::new();
for id in 0..4 {
    let mine = total.clone();
    workers.push(thread::spawn(|| {
        let mut list = mine.lock();                 // waits for the other threads
        list.push(id);
    }));                                            // released when `list` is dropped
}
for worker in workers.into_iter() { worker.join(); }
println("{}", total.lock().len());                  // 4
```

* A guard created in the middle of a statement lives until the end of that statement, so
  `total.lock().push(1);` locks, pushes and releases. Two `lock()` calls on one mutex in
  one statement wait for each other forever. So does a thread that locks a mutex it already
  holds.
* `try_lock()` returns `None` instead of waiting. `with(|value| ..)` holds the lock while a
  closure runs, and `into_inner()` takes the value out.
* A `Mutex<T>` is `Sync` when `T` is `Send`, which makes it the way to share a value that is
  not `Sync`. A guard stays on the thread that took the lock.
* A reference taken out of a guard must not be used after the guard is dropped. As with
  every reference, the compiler does not check this.

`RwLock<T>` lets any number of threads `read()` at the same time, or one thread `write()`.
`Once` runs a closure exactly once, on whichever thread reaches it first:
`once.call(|| setup())`.

A `Condvar` (condition variable) lets a thread sleep until another thread signals that
something changed. The waiting thread passes the guard of the mutex that protects the
shared data, and `wait` releases that lock while the thread sleeps. A wait can end without
any notification, so call it in a loop that checks the condition:

```ebe
let mut queue = jobs.lock();
while queue.is_empty() {
    arrived.wait(&mut queue);                       // another thread: `arrived.notify_one()`
}
let job = queue.pop();
```

`wait_timeout(&mut guard, Duration::from_millis(20))` stops waiting after the given time
and then returns `false`.

A `Cell<T>` from `core` is the single-threaded counterpart. It holds a value that is
replaced through a `&` with `set` and read with `get`, with no lock. It is not `Sync`.

A value that the whole program shares, without passing it from function to function, is a
`static` (see [Statics](basics.md#statics)):
`static CACHE: Mutex<Map<String, i32>> = Mutex::new(Map::new());`. A value that each thread
has its own copy of is a `#[thread_local] static`.

## Channels

A channel is a queue: one thread puts values in, and another takes them out in the order
they were sent. `core::sync::channel` creates its two ends, a `Sender` and a `Receiver`:

```ebe
use core::thread;
use core::sync::channel;

// a value given to a function is dropped when the function ends: here, at once
fn drop_it<T>(_value: T) {}

fn main() {
    let (sender, receiver) = channel::<String>();
    let mut workers: Vec<thread::JoinHandle<()>> = Vec::new();
    {
        let sender = sender;                        // moved into this block, dropped at its end
        for id in 0..4 {
            let mine = sender.clone();              // one sender for each thread
            workers.push(thread::spawn(|| {
                mine.send(format("worker {} is done", id)).unwrap();
            }));
        }
    }

    for message in receiver {                       // until every sender is gone
        println("{}", message);
    }
}
```

* `send(value)` moves the value into the channel, without copying it. So a channel can
  carry values that cannot be cloned, such as a `Box<dyn Job>` or a `send` closure. When the
  receiver is gone, `send` returns the value as `Err(value)`.
* `recv()` waits for the next value. It returns `None` once every sender is gone and the
  channel is empty. `try_recv()` does not wait, and `recv_timeout(duration)` waits at most
  `duration`. A receiver is an iterator, so `for value in receiver` takes values until the
  end.
* A `Sender` can be cloned, and there is only one `Receiver`. Both are `Send` when the type
  they carry is, so the receiver can be moved to a thread with `spawn_with`.
* The receiver sees the end only when **every** sender is dropped, including the one held by
  the thread that created the channel. In the example, the inner block drops that sender
  (see [Dropping a value early](ownership.md#dropping-a-value-early)).
* `bounded::<T>(n)` creates a channel that holds at most `n` values. `send` waits while the
  channel is full, which keeps the sending threads from running ahead of the receiving one.
  `bounded::<T>(0)` holds no values: `send` waits until the receiver has taken the value, so
  the two threads meet at each value.

## Jobs

A *job* is a closure that runs on one of the program's shared threads. There is one fewer
of these threads than the machine has processors, and they start with the first job.
`thread::submit` returns a `Job`, and its `wait` method returns what the closure returned:

```ebe
use core::thread;

let mesh = thread::submit(|| load_mesh("ship.bin"));
let sound = thread::submit(|| load_sound("engine.ogg"));
show(mesh.wait().unwrap(), sound.wait().unwrap());
```

A job may submit jobs and wait for them. A job that is waited for before a thread has taken
it runs on the waiting thread, so this cannot use up the threads. `wait` returns `None` for
a job that was canceled with `cancel` before it started.

`JobBuilder` sets the rest of what a job needs:

```ebe
use core::thread::{JobBuilder, JobGroup, Priority};

let level = JobGroup::new();
let map = JobBuilder::new().group(&level).submit(|| parse_map("forest.map"));
let paths = JobBuilder::new().after(&map).group(&level).submit(|| build_paths());
JobBuilder::new().priority(Priority::Low).submit(|| prepare_next_level());

while !level.is_done() {
    draw_progress_bar(level.progress());        // from 0 to 1
}
```

* **Priority.** A free thread takes a `High` job before a `Normal` one, and a `Low` one
  when no other job waits.
* **Dependencies.** `after(&job)` starts a job only after another has run. Canceling a job
  cancels those after it.
* **Groups.** A `JobGroup` counts its jobs, so that they can be waited for, watched and
  canceled together. `thread::job_canceled()` tells a long job that runs that it was
  canceled.

Some things only one thread may do, usually the main thread. A job queues them with
`thread::on_main_thread`, and the main thread runs them with `thread::run_main_jobs`, which
takes a time budget so that a frame is not held up:

```ebe
thread::run_main_jobs(Duration::from_millis(2));     // once a frame
```

Jobs that have not run when `main` returns never do. A browser build has no shared threads
unless the project asks for them
([threads in the browser](../packages-and-native/shipping.md#threads-in-the-browser)):
without them, a job runs when it is waited for, or inside `run_main_jobs`.

## Parallel loops

For a loop over data that already exists, three functions spread the work over the shared
threads and the calling one, and return when all of it is done:

```ebe
use core::thread;

let sizes = thread::par_map(paths.as_slice(), |path| measure(path.as_str()));   // results in order

thread::par_for_each(orders.as_slice(), |order| check(order));

// a large array filled or changed in place: each piece goes to one call only
thread::par_chunks_mut(pixels.as_mut_slice(), 4096, |piece, number| shade(piece, number));
```

They take `sync` closures, because several threads call the closure at the same time. The
closure can read what it captured but cannot change it. Keep a running total in an
`Atomic`, and collect a list of results as the return value of `par_map`. These functions
pay off when each call does substantial work. For a cheap closure, a plain loop is faster.
A loop inside a job, or inside another loop, is parallel too.

## Pools

A `thread::Pool` keeps separate threads. Use one for work that waits, such as a server's
connections, which would hold the shared threads:

```ebe
use core::thread::Pool;

let pool = Pool::new(4);
for path in paths.iter() {
    let path = path.clone();
    pool.run(|| convert(path.as_str()));             // some thread of the pool runs it
}
let size = pool.submit(|| measure("big.dat"));       // a job with a result
println("{}", size.wait());
```

`run` and `submit` take `send once` closures, so a job can give away what it captured. Dropping the pool waits until every job it was
given has run. `Pool::for_all_processors()` creates one thread for each processor.
`run_with(value, f)` passes a value to a function that takes it as its argument, as
`spawn_with` does for a thread.

`pool.for_each(items, |item| ..)` and `pool.chunks_mut(items, size, |piece, number| ..)` are
parallel loops on the shared threads that use no more of them than the pool has threads.

## Atomics

An `Atomic<T>` from `core::sync` holds a number, a `bool` or a raw pointer that several
threads may read and change at the same time. Each operation happens as one step. No thread
sees it half done, and all threads agree on the order in which the operations happened. The
operations take `&self`, so a shared reference is enough to change the value:

```ebe
use core::sync::Atomic;

fn main() {
    let hits: Atomic<u64> = Atomic::new(0);
    hits.fetch_add(1);                       // returns the value from before: 0
    hits.store(10);
    println("{}", hits.swap(20));            // 10
    println("{:?}", hits.compare_exchange(20, 30));   // Ok(20): it was 20, now it is 30
    println("{:?}", hits.compare_exchange(20, 40));   // Err(30): it was not 20, nothing stored
    println("{}", hits.load());              // 30
}
```

`fetch_add` and `fetch_sub` work on integers and wrap on overflow. `fetch_and`, `fetch_or`
and `fetch_xor` also accept a `bool`. An `Atomic` of any other type, such as a `String` or
an `f64`, is a compile error where one of its operations is used.

`Atomic` is built on built-in functions that work on raw pointers, for implementing data
structures: `atomic_load(p)`, `atomic_store(p, value)`, `atomic_swap(p, value)`,
`atomic_cas(p, expected, new)`, and `atomic_add`, `atomic_sub`, `atomic_and`, `atomic_or` and
`atomic_xor(p, value)`. They are allowed in `unchecked` code. All but `atomic_store` return
the value from before the operation. The pointer must be aligned as its type requires. The
address of a variable or a field always is.
