//! Threads (wasi-threads): one OS thread per spawned task, each in an
//! instance of its own over the call's shared memory.

use super::failure::explain;
use super::{Core, Host, Value};
use crate::replay::Replay;
use crate::sched::Sched;
use crate::trace::Recording;
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use wasmtime::{Caller, Linker, SharedMemory, Store, Val};

/// State shared by the threads of one call.
pub(super) struct Threads {
    /// What `set_env` and `start_at` changed for the test's run.
    pub(super) test_run: Option<Arc<super::cases::TestRun>>,
    pub(super) core: Arc<Core>,
    /// The program's `[fs]`, made canonical as the run started.
    pub(super) fs: Option<Arc<super::FsResolved>>,
    /// The core linker plus this call's shared memory.
    pub(super) linker: Linker<Host>,
    pub(super) echo: bool,
    pub(super) output: Mutex<Vec<Value>>,
    /// The first failure in a spawned task.
    pub(super) failure: Mutex<Option<String>>,
    /// The shared memory, to record a task that stopped on a trap.
    pub(super) memory: SharedMemory,
    /// Why tasks stopped on a Wasm trap, first first: they failed with
    /// [`codegen::TRAP_SITE`], which names no site of the program.
    pub(super) traps: Mutex<Vec<String>>,
    /// Set when the run is ending: no new threads start.
    pub(super) stopping: Arc<AtomicBool>,
    pub(super) handles: Mutex<Vec<JoinHandle<()>>>,
    pub(super) next_tid: AtomicI32,
    /// Trace recordings of the threads that have ended.
    pub(super) recordings: Mutex<Vec<Recording>>,
    /// The deterministic scheduler, in test builds.
    pub(super) sched: Option<Arc<Sched>>,
    pub(super) replay: Option<Arc<Replay>>,
    pub(super) args: Arc<Vec<String>>,
    pub(super) listening: Option<super::Listening>,
    pub(super) why: Option<Arc<crate::why::Log>>,
    /// The most instructions each thread may run (see [`super::RunOptions::max_work`]).
    pub(super) max_work: Option<u64>,
    /// What to set in each thread's instance: the debug switch and the hash
    /// seed (see [`super::Switches`]).
    pub(super) switches: super::Switches,
    /// The mutation sites the threads reached (see
    /// [`super::Host::mutants_reached`]).
    pub(super) mutants_reached: Mutex<Vec<u64>>,
}

impl std::fmt::Debug for Threads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Threads").finish_non_exhaustive()
    }
}

impl Threads {
    /// Runs `wasi_thread_start(tid, arg)` in a new instance on this OS thread,
    /// recording trace events into `trace` if the run is traced.
    fn run_thread(self: Arc<Self>, tid: i32, arg: i32, trace: Option<Recording>, name: String) {
        let mut store = Store::new(
            &self.core.engine,
            Host {
                echo: self.echo,
                threads: Some(self.clone()),
                trace,
                tid: tid as u32,
                replay: self.replay.clone(),
                args: self.args.clone(),
                test_run: self.test_run.clone(),
                listening: self.listening.clone(),
                why: self.why.clone(),
                name,
                ..Host::default()
            },
        );
        super::scale::fill(&mut store, self.max_work);
        let failure = self.run_in(&mut store, tid, arg);
        // The task has ended: a transaction it left open rolls back.
        crate::db::end_task(store.data().task.0);
        super::fs::end_task(store.data().task.0);
        super::http::end_task(store.data().task.0);
        if let Some(s) = &self.sched {
            s.finish(tid as u32, failure.as_deref());
        }
        if let Some(mut rec) = store.data_mut().trace.take() {
            rec.ended = Some(rec.now());
            rec.failure = failure;
            self.recordings.lock().unwrap().push(rec);
        }
    }

    /// Returns why the task failed, if it did, for its trace.
    fn run_in(&self, mut store: &mut Store<Host>, tid: i32, arg: i32) -> Option<String> {
        interrupt_on_stop(store, self.stopping.clone());
        // `stop` sets the flag before it advances the epoch. If the deadline
        // above was computed after that advance, the flag is already visible
        // here; otherwise the advance will interrupt this thread.
        if self.stopping.load(Ordering::SeqCst) {
            return None;
        }
        let instance = match self.linker.instantiate(&mut store, &self.core.module) {
            Ok(i) => i,
            Err(e) => {
                if !self.stopping.load(Ordering::SeqCst) {
                    self.fail(format!("could not start a thread: {e}"));
                }
                return None;
            }
        };
        if store.data().trace.is_some()
            && let Some(g) = instance.get_global(&mut store, "ayu_trace")
        {
            let _ = g.set(&mut store, Val::I32(1));
        }
        super::set_switches(&instance, store, self.switches);
        if let Some(s) = &self.sched
            && s.wait_turn(tid as u32).is_err()
        {
            return None;
        }
        let result = instance
            .get_typed_func::<(i32, i32), ()>(&mut store, "wasi_thread_start")
            .and_then(|start| start.call(&mut store, (tid, arg)));
        if self.core.mutants {
            let mut reached = self
                .mutants_reached
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            super::add_reached(&instance, store, &mut reached);
        }
        match result {
            Ok(()) => {
                // A failure caught by `wasi_thread_start` left its site in `ayu_fail`.
                let failed = instance
                    .get_global(&mut store, "ayu_fail")
                    .and_then(|g| g.get(&mut store).i32())
                    .unwrap_or(0);
                if failed == 0 {
                    return None;
                }
                let err = wasmtime::Error::msg("failed");
                Some(explain(&self.core.wasm, &instance, store, &err))
            }
            // Interrupted, or stopped while waiting in a replay. A task that
            // had already failed, and said so (its failure may be what ended
            // the run), can still be interrupted on its way out, in the calls
            // `wasi_thread_start` makes after it woke its joiners: its own
            // failure is why it stopped. `ayu_fail` is set only by a failure
            // this instance threw, and only `wasi_thread_start` catches one.
            Err(_) if self.stopping.load(Ordering::SeqCst) => {
                let failed = instance
                    .get_global(&mut store, "ayu_fail")
                    .and_then(|g| g.get(&mut store).i32())
                    .unwrap_or(0);
                if failed != 0 {
                    let err = wasmtime::Error::msg("failed");
                    return Some(explain(&self.core.wasm, &instance, store, &err));
                }
                Some("stopped because the run ended".to_string())
            }
            Err(_) if self.sched.as_ref().is_some_and(|s| s.is_aborted()) => Some(
                self.sched
                    .as_ref()
                    .and_then(|s| s.deadlock())
                    .unwrap_or_else(|| "stopped because the run ended".to_string()),
            ),
            Err(e) => {
                let msg = match super::scale::out_of_work(&e, store.data()) {
                    Some(m) => format!("the task {m}"),
                    None => explain(&self.core.wasm, &instance, store, &e),
                };
                // A failure of the task, as a broken contract would be: it
                // reaches `join`, `try_join` and the school. (Under the
                // deterministic scheduler, which tracks waiting itself, it
                // still ends the run.)
                // Only a trap of the module's own code: a host function's
                // error (a replay that diverged, say) still ends the run.
                let trap = matches!(
                    e.downcast_ref::<wasmtime::Trap>(),
                    Some(t) if *t != wasmtime::Trap::Interrupt
                );
                if trap && self.sched.is_none() && self.fail_task(arg) {
                    self.traps.lock().unwrap().push(msg.clone());
                } else {
                    self.fail(format!("a spawned task failed: {msg}"));
                }
                Some(msg)
            }
        }
    }

    /// Marks the task at `task` as failed on a trap, as `wasi_thread_start`
    /// does for a failure it catches, and wakes whoever waits for it.
    fn fail_task(&self, task: i32) -> bool {
        fail_task(&self.memory, task, |addr| {
            let _ = self.memory.atomic_notify(addr, u32::MAX);
        })
    }

    /// Why the first task that stopped on a trap did, for a failure with
    /// [`crate::codegen::TRAP_SITE`].
    pub(super) fn trap(&self) -> Option<String> {
        self.traps.lock().unwrap().first().cloned()
    }

    /// Records the first failure and stops every thread.
    fn fail(&self, message: String) {
        self.failure.lock().unwrap().get_or_insert(message);
        self.stop();
    }

    /// Stops new threads from starting and interrupts running ones at their
    /// next function entry or loop iteration, or at their scheduling point.
    fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.core.engine.increment_epoch();
        if let Some(s) = &self.sched {
            s.abort();
        }
    }

    /// Stops all threads and waits for them to exit.
    pub(super) fn finish(&self) {
        self.stop();
        loop {
            let handles = std::mem::take(&mut *self.handles.lock().unwrap());
            if handles.is_empty() {
                break;
            }
            for h in handles {
                let _ = h.join();
            }
        }
    }
}

/// Links `wasi.thread-spawn`, in a module with threads: it starts the task
/// at `arg` on a new OS thread. And the import that would wake every
/// thread, which says that this host cannot (-1), the same in a recording
/// and its replay: the module's waits stay in slices.
pub(super) fn link(linker: &mut Linker<Host>) -> Result<()> {
    use crate::codegen::{WAKE_ALL, WAKE_MODULE};
    linker
        .func_wrap(WAKE_MODULE, WAKE_ALL, || -> i32 { -1 })
        .map_err(|e| anyhow!("{e}"))?;
    linker
        .func_wrap(
            "wasi",
            "thread-spawn",
            |mut caller: Caller<'_, Host>, arg: i32| -> i32 {
                let Some(threads) = caller.data().threads.clone() else {
                    return -1;
                };
                if threads.stopping.load(Ordering::SeqCst) {
                    return -1;
                }
                // Thread ids are positive (wasi-threads); the main thread is 0.
                let tid = threads.next_tid.fetch_add(1, Ordering::SeqCst);
                if let Some(s) = &threads.sched {
                    s.add(tid as u32);
                }
                // Named by its place in the spawn tree, the same in a replay.
                let parent = caller.data_mut();
                parent.spawned += 1;
                let name = format!("{}.{}", parent.thread(), parent.spawned);
                let trace = parent.trace.as_ref().map(|r| r.spawned(tid as u32, &name));
                let t = threads.clone();
                let handle = std::thread::spawn(move || {
                    #[cfg(all(
                        feature = "runner",
                        any(target_os = "macos", target_os = "linux"),
                        any(target_arch = "aarch64", target_arch = "x86_64")
                    ))]
                    let _sampled = super::sample::thread();
                    t.run_thread(tid, arg, trace, name)
                });
                let mut handles = threads.handles.lock().unwrap();
                // Join threads that have ended, so a long-running
                // program (a server) does not keep them all.
                let (done, running) = std::mem::take(&mut *handles)
                    .into_iter()
                    .partition::<Vec<_>, _>(|h| h.is_finished());
                *handles = running;
                handles.push(handle);
                drop(handles);
                for h in done {
                    let _ = h.join();
                }
                tid
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    Ok(())
}

/// Marks the task at `task` failed on a trap of its thread, as
/// `wasi_thread_start` does for a failure it catches, and wakes whoever
/// waits for it with `wake(addr)`: [`Threads`]' runs and greent's (whose
/// waiters only its own `notify` wakes) share it. Returns whether `task`
/// is a task in `memory`.
pub(super) fn fail_task(memory: &SharedMemory, task: i32, wake: impl FnOnce(u64)) -> bool {
    use crate::codegen::{FAILURES, HDR_RC, HEADER, TASK_SITE, TASK_STATE, TRAP_SITE};
    let data = memory.data();
    let cell = |offset: i64| {
        let at = usize::try_from(i64::from(task) + offset).ok()?;
        let cells = data.get(at..at + 4)?;
        // SAFETY: the fields are naturally aligned i32s, and other
        // threads only touch them atomically (the task's own thread has
        // stopped).
        Some(unsafe { &*(cells[0].get() as *const AtomicI32) })
    };
    let (Some(state), Some(site), Some(rc)) = (
        cell(i64::from(TASK_STATE)),
        cell(i64::from(TASK_SITE)),
        cell(i64::from(HDR_RC) - i64::from(HEADER)),
    ) else {
        return false;
    };
    site.store(TRAP_SITE, Ordering::SeqCst);
    state.store(2, Ordering::SeqCst);
    // Counted like a failure the task's own code caught, for its school
    // to look for it at the next spawn.
    if let Some(failures) = cell(i64::from(FAILURES) - i64::from(task)) {
        failures.fetch_add(1, Ordering::SeqCst);
    }
    // The thread's own reference, which it would have dropped. Its
    // memory is not freed: the task's result was never written.
    rc.fetch_sub(1, Ordering::SeqCst);
    let addr = u64::try_from(i64::from(task) + i64::from(TASK_STATE)).unwrap_or(0);
    wake(addr);
    true
}

/// Interrupts a store of this run when the run stops. The engine, and so its
/// epoch, is shared by every run of the module: the tests of a package run
/// side by side, and another run's stop advances the epoch too. Only this
/// run's flag says to trap; otherwise the store goes on to the next epoch.
pub(super) fn interrupt_on_stop(store: &mut Store<Host>, stopping: Arc<AtomicBool>) {
    store.set_epoch_deadline(1);
    store.epoch_deadline_callback(move |_| {
        if stopping.load(Ordering::SeqCst) {
            Err(wasmtime::Trap::Interrupt.into())
        } else {
            Ok(wasmtime::UpdateDeadline::Continue(1))
        }
    });
}
