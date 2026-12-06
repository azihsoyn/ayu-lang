//! Cancellation (SPEC §8.2) as host calls see it: whether the calling task,
//! or one above it, is cancelled or past its deadline, and how long one
//! slice of a wait is, so that a blocking call notices.

use super::Host;
use super::sched::sched_of;
use super::threads::Threads;
use crate::sched::Sched;
use greent_wasmtime::wasmtime;
use std::sync::atomic::Ordering;
use std::sync::{Arc, LazyLock};
use wasmtime::{Caller, SharedMemory};

/// The clock of deadlines (SPEC §8.2), in nanoseconds: since the first time
/// it was read, or the deterministic scheduler's virtual clock.
pub(super) fn deadline_clock(sched: Option<&Sched>) -> i64 {
    // The clock's zero: the first read of it, by any thread of any run.
    static START: LazyLock<std::time::Instant> = LazyLock::new(std::time::Instant::now);
    match sched {
        Some(s) => s.now() as i64,
        None => START.elapsed().as_nanos() as i64,
    }
}

/// The calling thread's task, to ask whether it, or one above it, is
/// cancelled (SPEC §8.2), read from the guest's memory as `ayu.cancelled`
/// does: a long host call checks it between slices of its wait. Never
/// cancelled in the main thread or in modules without threads.
pub(super) struct Cancel {
    task: i32,
    memory: Option<SharedMemory>,
    /// The deterministic scheduler, whose clock deadlines are on.
    sched: Option<Arc<Sched>>,
}

impl Cancel {
    pub(super) fn of(caller: &mut Caller<'_, Host>) -> Cancel {
        let task = match caller.get_export("ayu_task") {
            Some(wasmtime::Extern::Global(g)) => g.get(&mut *caller).i32().unwrap_or(0),
            _ => 0,
        };
        let memory = match caller.get_export("memory") {
            Some(wasmtime::Extern::SharedMemory(m)) if task != 0 => Some(m),
            _ => None,
        };
        let sched = sched_of(caller).map(|(s, _)| s);
        Cancel {
            task,
            memory,
            sched,
        }
    }

    /// Whether the task can be cancelled at all: if not, a wait need not be
    /// cut into slices.
    pub(super) fn possible(&self) -> bool {
        self.memory.is_some()
    }

    pub(super) fn is_set(&self) -> bool {
        use crate::codegen::{SHUTDOWN_CELL, TASK_CANCEL, TASK_DEADLINE, TASK_PARENT};
        use std::sync::atomic::{AtomicI32, AtomicI64};
        let Some(memory) = &self.memory else {
            return false;
        };
        let task = self.task;
        let data = memory.data();
        let cell = |addr: i64| -> Option<i32> {
            let at = usize::try_from(addr).ok()?;
            let cells = data.get(at..at + 4)?;
            // SAFETY: the fields are naturally aligned i32s, which the guest
            // writes atomically (or before the task starts).
            Some(unsafe { &*(cells[0].get() as *const AtomicI32) }.load(Ordering::SeqCst))
        };
        if task == 0 {
            return false;
        }
        // Every task, once a shutdown's grace period is over.
        if cell(i64::from(SHUTDOWN_CELL)).unwrap_or(0) != 0 {
            return true;
        }
        // The task's deadline, which has those of the tasks above it in it.
        let deadline = usize::try_from(i64::from(task) + i64::from(TASK_DEADLINE))
            .ok()
            .and_then(|at| data.get(at..at + 8))
            // SAFETY: an aligned i64, written before the task started.
            .map_or(0, |cells| {
                unsafe { &*(cells[0].get() as *const AtomicI64) }.load(Ordering::SeqCst)
            });
        if deadline != 0 && deadline_clock(self.sched.as_deref()) >= deadline {
            return true;
        }
        let mut t = task;
        // A chain of tasks is far shorter; the bound only guards against a
        // corrupt memory.
        for _ in 0..1 << 16 {
            if t == 0 {
                return false;
            }
            if cell(i64::from(t) + i64::from(TASK_CANCEL)).unwrap_or(0) != 0 {
                return true;
            }
            t = cell(i64::from(t) + i64::from(TASK_PARENT)).unwrap_or(0);
        }
        false
    }
}

/// What ends a host call's wait early: its task's cancellation, or the run
/// ending (then nobody sees the result).
pub(super) struct Interrupt {
    cancel: Cancel,
    threads: Option<Arc<Threads>>,
}

impl Interrupt {
    pub(super) fn of(caller: &mut Caller<'_, Host>) -> Interrupt {
        Interrupt {
            cancel: Cancel::of(caller),
            threads: caller.data().threads.clone(),
        }
    }

    /// Why the wait ends now, if it does: `cancelled`, the error of every
    /// interrupted wait (SPEC §8.2).
    pub(super) fn why(&self) -> Option<String> {
        let stopping = self
            .threads
            .as_ref()
            .is_some_and(|t| t.stopping.load(Ordering::SeqCst));
        (stopping || self.cancel.is_set()).then(|| "cancelled".to_string())
    }

    /// How long one slice of a wait is: none in a thread that cannot be
    /// cancelled, and short once the task is, so that only a call that need
    /// not wait completes.
    pub(super) fn slice(&self) -> Option<std::time::Duration> {
        use std::time::Duration;
        if !self.cancel.possible() {
            None
        } else if self.why().is_some() {
            Some(Duration::from_millis(1))
        } else {
            Some(Duration::from_millis(10))
        }
    }
}
