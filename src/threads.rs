//! Work on each function of a module, shared among a few threads.

use std::sync::atomic::{AtomicUsize, Ordering};

/// The most threads used, so that a build leaves the machine to others.
const MAX_THREADS: usize = 4;

/// The bytes of code worth a thread more: starting one takes tens of
/// microseconds.
const BYTES_A_THREAD: usize = 64 << 10;

/// `f` of each of `items`, in their order. `f` looks at one item alone, so
/// what it gives does not depend on which thread runs it. `bytes` is how much
/// code the items are; a small module, and any on the web, which has no
/// threads, is worked out where this is called.
pub fn each<T: Sync, R: Send>(items: &[T], bytes: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = if cfg!(target_family = "wasm") {
        1
    } else {
        (1 + bytes / BYTES_A_THREAD)
            .min(MAX_THREADS)
            .min(std::thread::available_parallelism().map_or(1, usize::from))
    };
    if threads == 1 {
        return items.iter().map(f).collect();
    }
    let next = AtomicUsize::new(0);
    // Each thread takes the next item none has taken.
    let work = || {
        let mut done = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(i) else {
                return done;
            };
            done.push((i, f(item)));
        }
    };
    let mut done = std::thread::scope(|scope| {
        // (With the compiler's stack, as what runs may go down a syntax tree.
        // Where one cannot be started, the others do its work.)
        let others: Vec<_> = (1..threads)
            .filter_map(|_| {
                std::thread::Builder::new()
                    .stack_size(crate::COMPILER_STACK)
                    .spawn_scoped(scope, work)
                    .ok()
            })
            .collect();
        let mut done = work();
        for t in others {
            match t.join() {
                Ok(d) => done.extend(d),
                // The panic was reported on its thread; go on with it here.
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        done
    });
    done.sort_unstable_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
}

/// `f` of each of `items`, which it changes, looking at no other: see [`each`].
pub fn each_mut<T: Send>(items: &mut [T], bytes: usize, f: impl Fn(&mut T) + Sync) {
    let slots: Vec<_> = items
        .iter_mut()
        .map(|i| std::sync::Mutex::new(Some(i)))
        .collect();
    each(&slots, bytes, |slot| {
        // (Each is taken once.)
        let item = slot.lock().unwrap_or_else(|e| e.into_inner()).take();
        f(item.expect("an item no other thread has"));
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_threads_give_is_in_order() {
        let items: Vec<usize> = (0..10_000).collect();
        let want: Vec<usize> = items.iter().map(|i| i * 3).collect();
        assert_eq!(super::each(&items, 0, |i| i * 3), want);
        assert_eq!(super::each(&items, 1 << 30, |i| i * 3), want);
    }
}
