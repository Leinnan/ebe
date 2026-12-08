# Threads

A thread runs a closure at the same time as the rest of the program. `core::thread` starts
one on a thread of the operating system:

```ebe
use core::thread;

fn main() {
    let worker = thread::spawn(|| expensive(42));     // runs on another thread
    let here = expensive(7);                          // while this one goes on
    println("{} {}", here, worker.join());            // `join` waits and takes the result
}
```

* `thread::spawn(f)` takes a `send` closure (see *Closures that cross threads*): everything
  the thread starts with is `Send`. What the closure returns has to be `Send` as well, and
  is what `join()` gives back.
* **A handle that is dropped waits for its thread.** Work is never cut off because nobody
  asked for the result, and a thread that was given a reference is done before the variable
  behind it goes away, as long as the handle was declared after the variable.
  `handle.detach()` lets a thread run on by itself; when `main` returns while it still
  runs, it ends with the program wherever it is.
* A closure may be called again, so it cannot give away a variable it captured. What the
  thread is to own and pass on goes to it as an argument, with `spawn_with`:

  ```ebe
  let lines: Vec<String> = read_lines();
  let worker = thread::spawn_with(lines, |lines| count_words(lines));
  ```
* A thread shares a variable of the code that started it by capturing a reference, which
  works when the variable is `Sync`:

  ```ebe
  let hits: Atomic<u64> = Atomic::new(0);
  let shared = &hits;
  let mut workers: Vec<thread::JoinHandle<()>> = Vec::new();
  for _ in 0..8 {
      workers.push(thread::spawn(|| { shared.fetch_add(1); }));
  }
  for worker in workers.into_iter() { worker.join(); }
  ```
* **A panic in any thread ends the whole program**, as a panic does everywhere in Ebe:
  there is nothing to catch.
* `thread::yield_now()` lets other threads run, `thread::current_id()` tells threads apart,
  `thread::available_parallelism()` is the number of processors, and `handle.is_finished()`
  says whether a thread is done without waiting for it. `core::time::sleep(duration)`
  pauses the thread that calls it.
* Every thread gets a stack of 8 MB, as the main thread has.
* `thread::spawn` panics when the system will not start another thread. A
  `thread::Builder` says so instead, and can name the thread and size its stack:

  ```ebe
  let worker = thread::Builder::new().name("indexer").stack_size(64 << 20).spawn(|| index(root))?;
  ```

  `thread::current_name()` gives the name inside the thread.

## `Send` and `Sync`

Two traits in `core` say what may cross between threads. They have no methods:

* A type is **`Send`** when a value of it can be handed to another thread.
* A type is **`Sync`** when several threads can use one value of it at once through `&`.

The compiler works both out from what a type is made of. Numbers, `bool`, `char`, `str` and
function pointers are both. A struct, an enum, a tuple or an array is what all of its parts
are. `String`, `Vec<T>`, `Map<K, V>`, `Box<T>` and `Option<T>` are when what they hold is.

| Type | `Send` | `Sync` |
|---|---|---|
| `*T` | never | never |
| `&T`, `[T]` | when `T` is `Sync` | when `T` is `Sync` |
| `&mut T`, `[mut T]` | never | never |
| `dyn Shape` | when the trait says `trait Shape: Send` | when it says `trait Shape: Sync` |
| a type parameter `T` | when a bound says `T: Send` | when a bound says `T: Sync` |
| a closure `\|A\| -> R` | never | never |
| `send \|A\| -> R` | always | never |
| `sync \|A\| -> R` | always | always |

A `&mut` is never `Send` because it is copied, not moved: the thread that sent it would
still have it, and both could write. A raw pointer is neither because nothing says who
owns what it points at.

A type that owns what its raw pointers point at promises so, which the compiler takes on
trust, hence `unchecked`:

```ebe
struct Slot<T> { ptr: *T }

unchecked impl<T: Send> Send for Slot<T> {}
```

A type that changes through `&self` without a lock takes itself out:

```ebe
struct Counter { hits: i32 }           // changed through `&self` in unchecked code

impl !Sync for Counter {}
```

Both are written where the type is declared, for the type as a whole, with an empty body.
Bounds are allowed on a promise and not on a refusal.

Generic code asks with a bound, and unlike `Clone` a bare `T` is not taken to be `Send`:

```ebe
fn hand_over<T: Send>(value: T) { /* .. */ }

trait Job: Send { fn run(&self); }     // every `Job`, also a `Box<dyn Job>`, is `Send`
```

An error says which part of a type is in the way:

```text
`Window` is not `Send`, which `hand_over` asks of `T`: its field `handle.raw` holds a `*u8`,
which is not `Send`: a raw pointer says nothing of who owns what it points at; ...
```

## Closures that cross threads

The type of a closure, `|A| -> R`, says nothing of what it captured, so a closure is not
`Send`. Two more closure types say what the plain one does not:

* **`send |A| -> R`**: everything the closure captured is `Send`. It can be handed to another
  thread, kept in a `Vec`, sent over a channel.
* **`sync |A| -> R`**: everything it captured is `Send` and `Sync`, and its body only reads
  what it captured. Several threads can call it at once.

A closure is of one of these types where it is written for one, and that is where its
captures are looked at:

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

* A closure held in a variable of the plain type cannot be made `send` afterwards.
* A `sync` closure serves as a `send` one, and both serve as a plain closure. A named
  function serves as any of them.
* Inside a `sync` closure a captured variable cannot be assigned to, and no `&mut self`
  method can be called on it. Count with an `Atomic`, or lock a `Mutex`.
* `send` and `sync` are not reserved: they mean this only before the `|` of a closure type,
  and a method can still be called `send`.

**What this does and does not give you.** These traits stop a value that is not made for it
from reaching another thread by accident. They are not a proof that a program has no data
race: Ebe does not track how long a reference is valid or who else holds one, so the owner
of a value can still change it while another thread reads it through a `&`. Sharing a `&`
between threads is, like every reference, yours to keep right.

## Sharing a value: `Arc`

A thread that captures a `&` shares a variable of the code that started it, and has to be
done before that variable goes away. A value that no single thread outlives is shared with
an `Arc<T>` from `core::sync`: a value on the heap with several owners, dropped when the
last owner is.

```ebe
use core::sync::Arc;

let names: Arc<Vec<String>> = Arc::new(load_names());
let mine = names.clone();                           // another owner: nothing is copied
let worker = thread::spawn(|| mine.len());
println("{} {}", names.len(), worker.join());
```

* What an `Arc` holds is read through it as through a `Box`. It cannot be changed through
  it, since other owners may be reading: put a `Mutex` or an `Atomic` inside for that.
* `clone()` (or `share()`) makes another owner, `strong_count()` says how many there are,
  `ptr_eq` whether two own the same value.
* An `Arc<T>` is `Send` and `Sync` when `T` is both. An `Arc<Circle>` becomes an
  `Arc<dyn Shape>` wherever one is expected.
* Two values that own each other through `Arc`s are never dropped.

## Locks

A `Mutex<T>` holds a value that one thread at a time can use. `lock()` waits until no other
thread holds the lock and gives a guard; the value is read and changed through the guard,
and the lock is released when the guard is dropped:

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

* A guard made in the middle of a statement lives to the end of that statement:
  `total.lock().push(1);` locks, pushes and releases. Two `lock()` calls on one mutex in one
  statement wait for each other forever, as does a thread that locks a mutex it holds.
* `try_lock()` gives `None` in place of waiting, `with(|value| ..)` locks around a closure,
  and `into_inner()` takes the value out.
* A `Mutex<T>` is `Sync` when `T` is `Send`: it is what makes a value that is not `Sync`
  shareable. A guard stays on the thread that took the lock.
* A reference taken out of a guard is, like every reference, yours to stop using before the
  guard is dropped.

`RwLock<T>` lets any number of threads `read()` at once, or one thread `write()`. `Once`
runs a closure once whichever thread gets to it first: `once.call(|| setup())`.

A `Condvar` lets a thread sleep until another says that something changed. The thread
waits with the guard of the mutex that guards what it waits for; `wait` releases that lock
while it sleeps. A wait can end without anyone having notified, so it stands in a loop:

```ebe
let mut queue = jobs.lock();
while queue.is_empty() {
    arrived.wait(&mut queue);                       // another thread: `arrived.notify_one()`
}
let job = queue.pop();
```

`wait_timeout(&mut guard, Duration::from_millis(20))` gives up after a while and says `false`.

A `Cell<T>` from `core` is the single-threaded counterpart: a value that is replaced
through a `&` with `set` and read with `get`, with nothing guarding it. It is not `Sync`.

A value that the whole program shares, without handing it from function to function, is a
`static` (see [*Statics*](basics.md#statics)): `static CACHE: Mutex<Map<String, i32>> = Mutex::new(Map::new());`.
A value that every thread has one of is a `#[thread_local] static`.

## Channels

A channel is a queue that values are put into on one thread and taken out of on another,
in the order they were sent. `core::sync::channel` makes its two ends:

```ebe
use core::thread;
use core::sync::channel;

fn main() {
    let (sender, receiver) = channel::<String>();
    let mut workers: Vec<thread::JoinHandle<()>> = Vec::new();
    for id in 0..4 {
        let mine = sender.clone();                  // one sender for each thread
        workers.push(thread::spawn(|| {
            mine.send(format("worker {} is done", id)).unwrap();
        }));
    }
    drop_it(sender);                                // the last sender this thread holds

    for message in receiver {                       // until every sender is gone
        println("{}", message);
    }
}
```

* `send(value)` hands the value over: it is moved, not copied, so a channel carries what
  cannot be cloned, such as a `Box<dyn Job>` or a `send` closure. It gives the value back as
  `Err(value)` when the receiver is gone.
* `recv()` waits for the next value, and gives `None` once every sender is gone and nothing
  is left. `try_recv()` does not wait, `recv_timeout(duration)` waits for a while, and a
  receiver is an iterator, so `for value in receiver` takes values until the end.
* A `Sender` can be cloned; there is one `Receiver`. Both are `Send` when what they carry is,
  so the receiver can be handed to a thread with `spawn_with`.
* The receiver only sees the end when **every** sender is dropped, also the one the thread
  that made the channel still holds.
* `bounded::<T>(n)` makes a channel that holds `n` values at most: `send` waits while it
  is full, which keeps the threads that send from running ahead of the one that receives.
  `bounded::<T>(0)` holds none: `send` waits until the receiver has taken the value, so
  the two threads meet at each value.

## Pools and parallel loops

Starting a thread for every small job costs more than the job. A `thread::Pool` keeps a
fixed number of threads that take jobs from a queue:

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

`run` and `submit` take `send` closures. Dropping the pool waits until every job it was
given has run. `Pool::for_all_processors()` makes one thread for each processor, and
`run_with(value, |value| ..)` hands a value over to the job, as `spawn_with` does for a thread.

For a loop over data that is already there, three functions spread the work over every
processor and return when all of it is done:

```ebe
use core::thread;

let sizes = thread::par_map(paths.as_slice(), |path| measure(path.as_str()));   // results in order

thread::par_for_each(orders.as_slice(), |order| check(order));

// a large array filled or changed in place: each piece goes to one call only
thread::par_chunks_mut(pixels.as_mut_slice(), 4096, |piece, number| shade(piece, number));
```

They take `sync` closures, since several threads call the closure at once: it can read
what it captured and cannot change it. A total is kept in an `Atomic`, a list of results
is what `par_map` returns. They are worth it when one call does real work; for a cheap
closure a plain loop is faster.

Each of the three starts its threads anew. A loop that runs often, every tick of a game,
goes on a pool instead: `pool.for_each(items, |item| ..)` and
`pool.chunks_mut(items, size, |piece, number| ..)` do what `par_for_each` and
`par_chunks_mut` do on the pool's threads and the calling one, and return when every call
has. Called from one of the pool's own jobs, they run the loop on that thread alone, since
the others may all be waiting for it.

```ebe
let pool = Pool::new(thread::available_parallelism() - 1);
// every tick
pool.chunks_mut(forces.as_mut_slice(), 64, |piece, _| for force in piece.iter_mut() { *force = steer(force) });
```

## Atomics

An `Atomic<T>` from `core::sync` holds a number, a `bool` or a raw pointer that several
threads may read and change at the same time. Each operation happens as one step: no
thread sees it half done, and all threads agree on the order the operations happened in.
The operations take `&self`, so a shared reference is enough to change the value:

```ebe
use core::sync::Atomic;

fn main() {
    let hits: Atomic<u64> = Atomic::new(0);
    hits.fetch_add(1);                       // gives the value from before: 0
    hits.store(10);
    println("{}", hits.swap(20));            // 10
    println("{:?}", hits.compare_exchange(20, 30));   // Ok(20): it was 20, now it is 30
    println("{:?}", hits.compare_exchange(20, 40));   // Err(30): it was not 20, nothing stored
    println("{}", hits.load());              // 30
}
```

`fetch_add` and `fetch_sub` are for integers and wrap on overflow; `fetch_and`, `fetch_or`
and `fetch_xor` also take a `bool`. An `Atomic` of any other type, such as a `String` or
an `f64`, is an error where one of its operations is used.

Underneath are built-in functions on raw pointers, for the implementation of data
structures: `atomic_load(p)`, `atomic_store(p, value)`, `atomic_swap(p, value)`,
`atomic_cas(p, expected, new)` and `atomic_add`, `atomic_sub`, `atomic_and`, `atomic_or`,
`atomic_xor(p, value)`. They are allowed in `unchecked` code, and all but `atomic_store`
give back the value from before the operation. The pointer must be aligned as its type asks,
which the address of a variable or a field always is.
