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
//! A systematic run instead follows a [`Path`]: the option to take at each
//! point where more than one thread can run, option 0 being the thread that
//! is running (no preemption) and the others in order. [`next_path`] walks
//! every path depth first, up to a number of preemptions: a preemption
//! takes the processor from a thread that could go on.
//!
//! Time is virtual: it stands still while a thread can run, and when none
//! can, it jumps to the next timer, a `sleep` ending or a school's
//! deadline (SPEC §8.2). A deadline wakes every waiting thread, so the tasks
//! under it see that they are cancelled. The program's own `cancelled()`
//! ([`Sched::idle`]) also lets time pass if no other thread can run, so a
//! loop that only checks it reaches its deadline.
//!
//! When no thread can run, none sleeps and no deadline is left, the run is
//! deadlocked; the scheduler reports what each thread waits for, and where.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

/// The address `cancel` wakes: every waiting thread.
pub const WAKE_ALL: u32 = u32::MAX;
/// The address a sleeping thread waits at: no `notify` names it.
const SLEEPING: u32 = u32::MAX - 1;

#[derive(Debug, Clone)]
enum State {
    Runnable,
    /// Waiting at an address until another thread notifies it, or, with
    /// `until`, until the virtual clock reaches it.
    Blocked {
        addr: u32,
        what: String,
        until: Option<u64>,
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
    /// What `Random` draws in a test (SPEC §8.5): a stream of its own, so
    /// that drawing a number changes no schedule.
    random: u64,
    /// The last `unique_now_ns` reading given (SPEC §6.1).
    last_unique: i64,
    /// For a systematic run: the path to follow, and the choices made.
    path: Option<Arc<Path>>,
    deadlock: Option<String>,
    /// Set when the run is over: every waiting thread returns an error.
    aborted: bool,
    /// The virtual clock, in nanoseconds from the run's start.
    now: u64,
    /// The deadlines still to come.
    deadlines: BTreeSet<u64>,
    /// The running thread is at its own `cancelled()`: for a systematic
    /// run, the next choice puts it last.
    yielding: bool,
}

impl Sched {
    /// A scheduler whose only thread is thread 0, the one making the call.
    pub fn new(seed: u64) -> Sched {
        Sched {
            inner: Mutex::new(Inner {
                current: 0,
                threads: BTreeMap::from([(0, State::Runnable)]),
                rng: seed,
                random: crate::runtime::test_random_seed(seed),
                last_unique: i64::MIN,
                path: None,
                deadlock: None,
                aborted: false,
                now: 0,
                deadlines: BTreeSet::new(),
                yielding: false,
            }),
            turn: Condvar::new(),
        }
    }

    /// A scheduler that follows `path` (see [`next_path`]).
    pub fn along(path: Arc<Path>) -> Sched {
        let s = Sched::new(1);
        s.lock().path = Some(path);
        s
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The next 64 bits of the test's random stream.
    pub fn random_u64(&self) -> u64 {
        let mut g = self.lock();
        g.random = g.random.wrapping_add(crate::runtime::GOLDEN_GAMMA);
        crate::runtime::mix64(g.random)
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
        g.threads.insert(
            me,
            State::Blocked {
                addr,
                what,
                until: None,
            },
        );
        self.pick(&mut g);
        self.wait_for(g, me)
    }

    /// Thread `me` sleeps until the virtual clock reaches `until`, or a
    /// `cancel` or a deadline wakes it (it checks again whether to sleep on).
    pub fn sleep(&self, me: u32, until: u64) -> Result<(), String> {
        let mut g = self.lock();
        g.threads.insert(
            me,
            State::Blocked {
                addr: SLEEPING,
                what: "sleeps".to_string(),
                until: Some(until),
            },
        );
        self.pick(&mut g);
        self.wait_for(g, me)
    }

    /// `reading`, or one past the last reading this gave, if that is
    /// greater: what `unique_now_ns` answers (SPEC §6.1).
    pub fn unique(&self, reading: i64) -> i64 {
        let mut g = self.lock();
        g.last_unique = super::runtime::after_last(g.last_unique, reading);
        g.last_unique
    }

    /// The virtual clock, in nanoseconds.
    pub fn now(&self) -> u64 {
        self.lock().now
    }

    /// A deadline at `at` on the virtual clock: when time reaches it, every
    /// waiting thread wakes.
    pub fn add_deadline(&self, at: u64) {
        let mut g = self.lock();
        if at > g.now {
            g.deadlines.insert(at);
        }
    }

    /// A switch point at the program's own `cancelled()`: if no other thread
    /// can run, time moves on to the next timer first.
    pub fn idle(&self, me: u32) -> Result<(), String> {
        let mut g = self.lock();
        let others = g
            .threads
            .iter()
            .any(|(t, s)| *t != me && matches!(s, State::Runnable));
        if !others {
            Self::advance(&mut g);
        }
        g.yielding = true;
        self.pick(&mut g);
        g.yielding = false;
        self.wait_for(g, me)
    }

    /// Moves the virtual clock to the next timer and wakes the threads it
    /// is for: the sleepers whose time has come, and at a deadline every
    /// waiting thread. False if there is no timer.
    fn advance(g: &mut Inner) -> bool {
        let next_sleep = g
            .threads
            .values()
            .filter_map(|s| match s {
                State::Blocked { until, .. } => *until,
                _ => None,
            })
            .min();
        let next_deadline = g.deadlines.iter().next().copied();
        let Some(next) = next_sleep.into_iter().chain(next_deadline).min() else {
            return false;
        };
        g.now = g.now.max(next);
        let now = g.now;
        let deadline = next_deadline.is_some_and(|d| d <= now);
        g.deadlines.retain(|d| *d > now);
        for state in g.threads.values_mut() {
            if let State::Blocked { until, .. } = state
                && (deadline || until.is_some_and(|u| u <= now))
            {
                *state = State::Runnable;
            }
        }
        true
    }

    /// Makes every thread waiting at `addr` runnable again; at
    /// [`WAKE_ALL`], every waiting thread (each checks again what it waits
    /// for, so a cancelled one sees that it is).
    pub fn wake(&self, addr: u32) {
        let mut g = self.lock();
        for state in g.threads.values_mut() {
            if matches!(state, State::Blocked { addr: a, .. } if *a == addr || addr == WAKE_ALL) {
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
        let mut runnable: Vec<u32> = Vec::new();
        loop {
            runnable.extend(
                g.threads
                    .iter()
                    .filter(|(_, s)| matches!(s, State::Runnable))
                    .map(|(t, _)| *t),
            );
            // With every thread waiting, time passes.
            if !runnable.is_empty() || g.aborted || !Self::advance(g) {
                break;
            }
        }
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
        } else if let Some(path) = g.path.clone() {
            // The running thread first, if it can go on: option 0 never
            // preempts.
            let current = g.current;
            let yielding = std::mem::take(&mut g.yielding);
            let preemptive = runnable.contains(&current) && !yielding;
            let mut options = runnable;
            if preemptive {
                options.retain(|t| *t != current);
                options.insert(0, current);
            } else if yielding && options.contains(&current) {
                // A thread that checks `cancelled()` lets the others go
                // first: switching then is no preemption, so a loop that
                // only checks it still lets its canceller run.
                options.retain(|t| *t != current);
                options.push(current);
            }
            if options.len() > 1 {
                let mut taken = path.taken.lock().unwrap_or_else(|e| e.into_inner());
                let i = path
                    .prefix
                    .get(taken.len())
                    .copied()
                    .unwrap_or(0)
                    .min(options.len() as u32 - 1);
                taken.push(Choice {
                    taken: i,
                    options: options.len() as u32,
                    preemptive,
                });
                g.current = options[i as usize];
            } else {
                g.current = options[0];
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

/// What a systematic run follows, and what it chose.
#[derive(Debug, Default)]
pub struct Path {
    /// The option to take at each choice point; past its end, option 0.
    pub prefix: Vec<u32>,
    /// The choices made, in order.
    pub taken: Mutex<Vec<Choice>>,
}

impl Path {
    pub fn new(prefix: Vec<u32>) -> Path {
        Path {
            prefix,
            taken: Mutex::new(Vec::new()),
        }
    }

    /// The choices made, as `ayu test --schedule` takes them: the options
    /// taken, joined by dots, without the trailing zeros (option 0 is the
    /// default).
    pub fn key(&self) -> String {
        let taken = self.taken.lock().unwrap_or_else(|e| e.into_inner());
        let mut options: Vec<u32> = taken.iter().map(|c| c.taken).collect();
        while options.last() == Some(&0) {
            options.pop();
        }
        if options.is_empty() {
            return "0".into();
        }
        options
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(".")
    }

    /// Parses a key made by [`Path::key`].
    pub fn parse(key: &str) -> Option<Vec<u32>> {
        key.split('.').map(|n| n.parse().ok()).collect()
    }
}

/// One point where more than one thread could run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    pub taken: u32,
    pub options: u32,
    /// Whether the running thread could go on, so that any option but 0
    /// preempts it.
    pub preemptive: bool,
}

/// The path to run after one that made the choices `taken`, depth first: the
/// last choice point with an option left, within `preemptions`. `None` when
/// every path within the bound has run.
pub fn next_path(taken: &[Choice], preemptions: u32) -> Option<Vec<u32>> {
    let mut before = Vec::with_capacity(taken.len());
    let mut n = 0;
    for c in taken {
        before.push(n);
        if c.preemptive && c.taken > 0 {
            n += 1;
        }
    }
    (0..taken.len()).rev().find_map(|i| {
        let c = taken[i];
        let cost = before[i] + u32::from(c.preemptive);
        (c.taken + 1 < c.options && cost <= preemptions).then(|| {
            let mut p: Vec<u32> = taken[..i].iter().map(|c| c.taken).collect();
            p.push(c.taken + 1);
            p
        })
    })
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
    fn paths_are_walked_depth_first_within_the_bound() {
        let c = |taken, options, preemptive| Choice {
            taken,
            options,
            preemptive,
        };
        // Two points of two options, the first preemptive.
        let run = [c(0, 2, true), c(0, 2, false)];
        assert_eq!(next_path(&run, 1), Some(vec![0, 1]));
        let run = [c(0, 2, true), c(1, 2, false)];
        assert_eq!(next_path(&run, 1), Some(vec![1]));
        let run = [c(1, 2, true), c(0, 2, false)];
        assert_eq!(next_path(&run, 1), Some(vec![1, 1]));
        let run = [c(1, 2, true), c(1, 2, false)];
        assert_eq!(next_path(&run, 1), None);
        // With no preemptions allowed, only the second point varies.
        let run = [c(0, 2, true), c(1, 2, false)];
        assert_eq!(next_path(&run, 0), None);
        // A preemption already taken counts against later ones.
        let run = [c(1, 2, true), c(0, 2, true)];
        assert_eq!(next_path(&run, 1), None);
    }

    #[test]
    fn keys_drop_the_default_options() {
        let p = Path::new(Vec::new());
        assert_eq!(p.key(), "0");
        p.taken.lock().unwrap().extend([
            Choice {
                taken: 0,
                options: 2,
                preemptive: true,
            },
            Choice {
                taken: 1,
                options: 3,
                preemptive: false,
            },
            Choice {
                taken: 0,
                options: 2,
                preemptive: false,
            },
        ]);
        assert_eq!(p.key(), "0.1");
        assert_eq!(Path::parse("0.1"), Some(vec![0, 1]));
        assert_eq!(Path::parse("x"), None);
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
