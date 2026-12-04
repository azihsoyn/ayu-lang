//! The deterministic scheduler for `ayu test` (SPEC §8.5).
//!
//! Test builds route every point where threads synchronize through the
//! `ayu:sched` imports: waiting, waking, and a yield before `spawn`'s return,
//! `send`, `recv` and `join`. The scheduler lets exactly one thread run at a
//! time. At each of those points it picks the next thread to run with a random
//! number generator seeded by the test's schedule seed. A run is therefore
//! fully determined by its seed: rerunning a seed replays the same
//! interleaving, and running many seeds explores different interleavings.
//!
//! When no thread can run and some are waiting, the run is deadlocked; the
//! scheduler reports what each thread waits for, and where.

use std::collections::BTreeMap;
use std::sync::{Condvar, Mutex, MutexGuard};

#[derive(Debug, Clone)]
enum State {
    Runnable,
    /// Waiting at an address until another thread notifies it.
    Blocked {
        addr: u32,
        what: String,
    },
    Done,
    /// Ended by a failure, which deadlock reports mention: the tasks left
    /// waiting were probably waiting for it.
    Failed(String),
}

#[derive(Debug)]
pub struct Sched {
    inner: Mutex<Inner>,
    turn: Condvar,
}

#[derive(Debug)]
struct Inner {
    /// The thread that may run now.
    current: u32,
    threads: BTreeMap<u32, State>,
    rng: u64,
    deadlock: Option<String>,
    /// Set when the run is over: every waiting thread returns an error.
    aborted: bool,
}

impl Sched {
    /// A scheduler whose only thread is thread 0, the one making the call.
    pub fn new(seed: u64) -> Sched {
        Sched {
            inner: Mutex::new(Inner {
                current: 0,
                threads: BTreeMap::from([(0, State::Runnable)]),
                rng: seed,
                deadlock: None,
                aborted: false,
            }),
            turn: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Registers a spawned thread. It runs once the scheduler picks it.
    pub fn add(&self, tid: u32) {
        self.lock().threads.insert(tid, State::Runnable);
    }

    /// Blocks the calling OS thread until thread `me` is picked to run.
    pub fn wait_turn(&self, me: u32) -> Result<(), String> {
        let g = self.lock();
        self.wait_for(g, me)
    }

    /// A switch point: picks the next thread, which may be `me` again.
    pub fn yield_now(&self, me: u32) -> Result<(), String> {
        let mut g = self.lock();
        self.pick(&mut g);
        self.wait_for(g, me)
    }

    /// Thread `me` waits at `addr` until a `wake` there; `what` describes the
    /// wait for deadlock reports.
    pub fn block(&self, me: u32, addr: u32, what: String) -> Result<(), String> {
        let mut g = self.lock();
        g.threads.insert(me, State::Blocked { addr, what });
        self.pick(&mut g);
        self.wait_for(g, me)
    }

    /// Makes every thread waiting at `addr` runnable again.
    pub fn wake(&self, addr: u32) {
        let mut g = self.lock();
        for state in g.threads.values_mut() {
            if matches!(state, State::Blocked { addr: a, .. } if *a == addr) {
                *state = State::Runnable;
            }
        }
    }

    /// Thread `me` has ended, with `failure` if it failed; another one runs.
    pub fn finish(&self, me: u32, failure: Option<&str>) {
        let mut g = self.lock();
        let state = match failure {
            Some(f) => State::Failed(f.to_string()),
            None => State::Done,
        };
        g.threads.insert(me, state);
        self.pick(&mut g);
    }

    /// Ends the run: every thread waiting for its turn returns an error.
    pub fn abort(&self) {
        self.lock().aborted = true;
        self.turn.notify_all();
    }

    pub fn is_aborted(&self) -> bool {
        self.lock().aborted
    }

    /// The deadlock report, if the run deadlocked.
    pub fn deadlock(&self) -> Option<String> {
        self.lock().deadlock.clone()
    }

    fn pick(&self, g: &mut Inner) {
        let runnable: Vec<u32> = g
            .threads
            .iter()
            .filter(|(_, s)| matches!(s, State::Runnable))
            .map(|(t, _)| *t)
            .collect();
        if runnable.is_empty() {
            // (After an abort, threads stop: that is not a deadlock.)
            if !g.aborted {
                let mut waiting: Vec<String> = g
                    .threads
                    .iter()
                    .filter_map(|(t, s)| match s {
                        State::Blocked { what, .. } => Some(format!("{} {what}", thread_name(*t))),
                        _ => None,
                    })
                    .collect();
                if !waiting.is_empty() {
                    waiting.extend(g.threads.iter().filter_map(|(t, s)| match s {
                        State::Failed(f) => Some(format!("{} failed: {f}", thread_name(*t))),
                        _ => None,
                    }));
                    g.deadlock = Some(format!(
                        "deadlock: every task is waiting ({})",
                        waiting.join("; ")
                    ));
                    g.aborted = true;
                }
            }
        } else {
            let i = (next_random(&mut g.rng) % runnable.len() as u64) as usize;
            g.current = runnable[i];
        }
        self.turn.notify_all();
    }

    fn wait_for(&self, mut g: MutexGuard<'_, Inner>, me: u32) -> Result<(), String> {
        while !g.aborted && g.current != me {
            g = self.turn.wait(g).unwrap_or_else(|e| e.into_inner());
        }
        if g.aborted {
            return Err(g
                .deadlock
                .clone()
                .unwrap_or_else(|| "the run ended".to_string()));
        }
        Ok(())
    }
}

pub fn thread_name(tid: u32) -> String {
    if tid == 0 {
        "main".to_string()
    } else {
        format!("task {tid}")
    }
}

/// SplitMix64: small, fast, and the same on every platform.
fn next_random(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_can_end_after_the_run_was_stopped() {
        // A deadlock stops the run while a task is blocked. That task then
        // ends, and no thread is left to pick.
        let sched = Sched::new(1);
        sched.add(1);
        sched.finish(1, None);
        assert!(sched.block(0, 8, "waits".to_string()).is_err());
        assert_eq!(
            sched.deadlock().as_deref(),
            Some("deadlock: every task is waiting (main waits)")
        );
        sched.finish(0, Some("deadlock"));
        assert!(sched.is_aborted());
    }

    #[test]
    fn a_thread_can_end_after_an_abort() {
        // A failure stops the run with `abort`; the threads end after it.
        let sched = Sched::new(1);
        sched.abort();
        sched.finish(0, Some("failed"));
        assert_eq!(sched.deadlock(), None);
    }
}
