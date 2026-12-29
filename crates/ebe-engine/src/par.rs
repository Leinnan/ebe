//! Doing the same thing to many items on every core, backed by a persistent worker pool.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};

use crate::ice::{self, Ice};

/// The checker and the parser recurse along the nesting of the source, so the threads that
/// run them get room for deeply nested code.
const STACK: usize = 16 * 1024 * 1024;

struct ActiveJob {
    run: unsafe fn(*const ()),
    ctx: *const (),
}

// SAFETY: `ActiveJob` is only executed while the submitting thread is alive and waits on
// `done` before returning; the underlying `JobCtx` is `Sync`.
unsafe impl Send for ActiveJob {}

struct PoolState {
    generation: u64,
    job: Option<ActiveJob>,
    pending_workers: usize,
}

struct Pool {
    busy: Mutex<()>,
    bg_workers: usize,
    state: Mutex<PoolState>,
    wake: Condvar,
    done: Condvar,
}

impl Pool {
    fn new() -> Self {
        let total = std::thread::available_parallelism().map_or(1, |n| n.get());
        let bg = total.saturating_sub(1);
        Self {
            busy: Mutex::new(()),
            bg_workers: bg,
            state: Mutex::new(PoolState { generation: 0, job: None, pending_workers: 0 }),
            wake: Condvar::new(),
            done: Condvar::new(),
        }
    }

    fn spawn_workers(&'static self) {
        for id in 0..self.bg_workers {
            let result = std::thread::Builder::new()
                .name(format!("ebe-worker-{id}"))
                .stack_size(STACK)
                .spawn(move || self.worker_loop());
            if result.is_err() {
                // If the OS refuses to spawn a worker, decrement `bg_workers` isn't possible
                // on `&'static self`, so break and handle via scoped fallback if ever hit.
                panic!("failed to spawn worker thread {id}");
            }
        }
    }

    fn worker_loop(&'static self) {
        let mut seen = 0u64;
        loop {
            let job = {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                while st.generation == seen || st.job.is_none() {
                    st = self.wake.wait(st).unwrap_or_else(|e| e.into_inner());
                }
                seen = st.generation;
                let active = st.job.as_ref().expect("job present");
                (active.run, active.ctx)
            };
            // Belt-and-suspenders: `run` catches ICEs internally, but guard against any
            // unexpected unwind so `pending_workers` always decrements.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
                (job.0)(job.1);
            }));
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.pending_workers -= 1;
            if st.pending_workers == 0 {
                self.done.notify_one();
            }
        }
    }
}

static POOL: OnceLock<Option<Pool>> = OnceLock::new();

fn pool() -> Option<&'static Pool> {
    POOL.get_or_init(|| {
        let total = std::thread::available_parallelism().map_or(1, |n| n.get());
        if total <= 1 {
            return None;
        }
        Some(Pool::new())
    })
    .as_ref()
}

static SPAWNED: OnceLock<()> = OnceLock::new();

fn active_pool() -> Option<&'static Pool> {
    let p = pool()?;
    SPAWNED.get_or_init(|| p.spawn_workers());
    Some(p)
}

struct JobCtx<'a, T, S, R, Init, F> {
    items: &'a [T],
    init: Init,
    f: F,
    next: AtomicUsize,
    slots: Vec<UnsafeCell<Option<R>>>,
    failed: Mutex<Option<Ice>>,
    _marker: std::marker::PhantomData<fn() -> S>,
}

// SAFETY: Each worker claims unique indices via `next.fetch_add`, writing only to its own
// `slots[index]`. All other fields are `Sync`.
unsafe impl<T: Sync, S, R: Send, Init: Sync, F: Sync> Sync for JobCtx<'_, T, S, R, Init, F> {}

impl<T: Sync, S, R: Send, Init: Fn() -> S + Sync, F: Fn(&mut S, &T) -> R + Sync>
    JobCtx<'_, T, S, R, Init, F>
{
    fn work(&self) {
        let mut state: Option<S> = None;
        loop {
            let index = self.next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = self.items.get(index) else { break };
            let result = ice::catch(|| {
                let s = state.get_or_insert_with(&self.init);
                (self.f)(s, item)
            });
            match result {
                Ok(value) => {
                    // SAFETY: `index` is uniquely claimed by this worker, and no reader
                    // accesses `slots` until all workers have synchronized on `done`.
                    unsafe {
                        *self.slots[index].get() = Some(value);
                    }
                }
                Err(error) => {
                    self.failed.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(error);
                }
            }
        }
    }
}

unsafe fn run_erased<T: Sync, S, R: Send, Init: Fn() -> S + Sync, F: Fn(&mut S, &T) -> R + Sync>(
    raw: *const (),
) {
    // SAFETY: `raw` points to a live `JobCtx` on the submitting thread's stack until
    // `pending_workers` drops to 0.
    let ctx = unsafe { &*(raw as *const JobCtx<'_, T, S, R, Init, F>) };
    ctx.work();
}

/// Apply `f` to every item and return the results in the order of the items.
///
/// The items are handed out one at a time, first to last, to as many threads as the machine
/// has cores. A slow item therefore holds up nothing but itself, and putting the largest
/// items first keeps one of them from being the last thing everything else waits for.
pub(crate) fn map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    map_with(items, || (), |_, item| f(item))
}

/// Like `map`, initializing one worker-local state `S` per participating thread via `init`.
pub(crate) fn map_with<
    T: Sync,
    S,
    R: Send,
    Init: Fn() -> S + Sync,
    F: Fn(&mut S, &T) -> R + Sync,
>(
    items: &[T],
    init: Init,
    f: F,
) -> Vec<R> {
    if items.len() <= 1 {
        let mut state = init();
        return items.iter().map(|item| f(&mut state, item)).collect();
    }
    let Some(pool) = active_pool() else {
        let mut state = init();
        return items.iter().map(|item| f(&mut state, item)).collect();
    };
    let Ok(_guard) = pool.busy.try_lock() else {
        return map_scoped(items, init, f);
    };
    let ctx = JobCtx {
        items,
        init,
        f,
        next: AtomicUsize::new(0),
        slots: (0..items.len()).map(|_| UnsafeCell::new(None)).collect(),
        failed: Mutex::new(None),
        _marker: std::marker::PhantomData,
    };
    struct FinishGuard<'p>(&'p Pool);
    impl Drop for FinishGuard<'_> {
        fn drop(&mut self) {
            let mut st = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
            while st.pending_workers > 0 {
                st = self.0.done.wait(st).unwrap_or_else(|e| e.into_inner());
            }
            st.job = None;
        }
    }
    {
        let mut st = pool.state.lock().unwrap_or_else(|e| e.into_inner());
        st.job =
            Some(ActiveJob { run: run_erased::<T, S, R, Init, F>, ctx: (&raw const ctx).cast() });
        st.pending_workers = pool.bg_workers;
        st.generation += 1;
        pool.wake.notify_all();
    }
    let _finish = FinishGuard(pool);
    // Calling thread participates as worker 0.
    ctx.work();
    drop(_finish);

    if let Some(error) = ctx.failed.into_inner().unwrap_or_else(|e| e.into_inner()) {
        ice::rethrow(error);
    }
    ctx.slots.into_iter().map(|cell| cell.into_inner().expect("every item processed")).collect()
}

/// Fallback when the persistent pool is already busy (e.g. concurrent tests or nested calls).
fn map_scoped<T: Sync, S, R: Send>(
    items: &[T],
    init: impl Fn() -> S + Sync,
    f: impl Fn(&mut S, &T) -> R + Sync,
) -> Vec<R> {
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(items.len());
    if workers <= 1 {
        let mut state = init();
        return items.iter().map(|item| f(&mut state, item)).collect();
    }
    let next = AtomicUsize::new(0);
    let failed: Mutex<Option<Ice>> = Mutex::new(None);
    let work = || {
        let mut state: Option<S> = None;
        let mut done: Vec<(usize, R)> = Vec::new();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(index) else { break };
            match ice::catch(|| {
                let s = state.get_or_insert_with(&init);
                f(s, item)
            }) {
                Ok(result) => done.push((index, result)),
                Err(error) => {
                    failed.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(error);
                }
            }
        }
        done
    };
    let parts: Vec<Vec<(usize, R)>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (1..workers)
            .filter_map(|_| {
                std::thread::Builder::new().stack_size(STACK).spawn_scoped(scope, work).ok()
            })
            .collect();
        let mut parts = vec![work()];
        for handle in handles {
            match handle.join() {
                Ok(part) => parts.push(part),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        parts
    });
    if let Some(error) = failed.into_inner().unwrap_or_else(|e| e.into_inner()) {
        ice::rethrow(error);
    }
    let mut slots: Vec<Option<R>> = items.iter().map(|_| None).collect();
    for (index, result) in parts.into_iter().flatten() {
        slots[index] = Some(result);
    }
    slots.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::map;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A panic in one item does not keep the others from being done, and comes out of `map`
    /// with what it said.
    #[test]
    fn a_panic_in_one_item_comes_out_of_the_map() {
        crate::ice::install_hook();
        let items: Vec<u64> = (0..64).collect();
        let done = AtomicUsize::new(0);
        let error = crate::ice::catch(|| {
            map(&items, |n| {
                if *n == 5 {
                    let _doing = crate::ice::enter("working on 5");
                    panic!("five");
                }
                done.fetch_add(1, Ordering::Relaxed);
            })
        })
        .unwrap_err();
        assert_eq!(error.message, "five");
        assert_eq!(error.context.as_deref(), Some("working on 5"));
        assert_eq!(done.load(Ordering::Relaxed), 63);
    }

    #[test]
    fn keeps_the_order_of_the_items() {
        let items: Vec<u64> = (0..1000).collect();
        assert_eq!(map(&items, |n| n * 2), items.iter().map(|n| n * 2).collect::<Vec<_>>());
        assert_eq!(map(&[] as &[u64], |n| n * 2), Vec::<u64>::new());
        assert_eq!(map(&[7u64], |n| n + 1), vec![8]);
    }
}
