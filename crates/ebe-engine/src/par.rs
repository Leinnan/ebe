//! Doing the same thing to many items on every core.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::ice::{self, Ice};

/// The checker and the parser recurse along the nesting of the source, so the threads that
/// run them get room for deeply nested code.
const STACK: usize = 16 * 1024 * 1024;

/// Apply `f` to every item and return the results in the order of the items.
///
/// The items are handed out one at a time, first to last, to as many threads as the machine
/// has cores. A slow item therefore holds up nothing but itself, and putting the largest
/// items first keeps one of them from being the last thing everything else waits for.
pub(crate) fn map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(items.len());
    if workers <= 1 {
        return items.iter().map(f).collect();
    }
    let next = AtomicUsize::new(0);
    // the first internal error of any item; the other items still get done
    let failed: Mutex<Option<Ice>> = Mutex::new(None);
    let work = || {
        let mut done: Vec<(usize, R)> = Vec::new();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(index) else { break };
            match ice::catch(|| f(item)) {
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
            .filter_map(|_| std::thread::Builder::new().stack_size(STACK).spawn_scoped(scope, work).ok())
            .collect();
        // this thread works too, which also covers a machine that refuses more threads
        let mut parts = vec![work()];
        for handle in handles {
            match handle.join() {
                Ok(part) => parts.push(part),
                // what went wrong in a worker goes wrong here, as if there had been no threads
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        parts
    });
    // what went wrong on any thread goes wrong here, as if there had been no threads
    if let Some(error) = failed.into_inner().unwrap_or_else(|e| e.into_inner()) {
        ice::rethrow(error);
    }
    let mut slots: Vec<Option<R>> = items.iter().map(|_| None).collect();
    for (index, result) in parts.into_iter().flatten() {
        slots[index] = Some(result);
    }
    // every index below `items.len()` was taken by exactly one worker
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
