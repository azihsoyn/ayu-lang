//! Running a module with threads on greent (SPEC §8.4): its tasks are green
//! threads that a few threads of the operating system (the workers) take
//! turns running, instead of one OS thread each ([`super::threads`]).
//!
//! greent runs the module and does wasi-threads itself: spawning, the waits
//! and wakes of `memory.atomic.wait` and `notify`, and stopping. Ayu gives
//! it the host functions ([`Data`] for greent's per-thread state) and a
//! [`Host`] for each green thread. What may wait for long (a socket, a
//! database) runs on a thread of its own while only its green thread waits
//! ([`Data::blocking`]), and `sleep` waits on greent's timer.
//!
//! `ayu run` runs here ([`greent_selected`]); what needs an OS thread per
//! task stays there: the deterministic scheduler of `ayu test`, recording
//! and replaying, `ayu why`, tracing and perf maps ([`fits`]), and code
//! compiled ahead of time (executables).

use super::failure::explain_trap;
use super::memory::read_shared_string;
use super::{Data, Host, RunOptions, StopFlag, Value};
use anyhow::{Result, anyhow, bail};
use greent_wasmtime::wasmtime;
use greent_wasmtime::{Embedder, End, OnTrap, Options, Program, RunHandle};
use std::sync::{Arc, Mutex, OnceLock};
use wasmtime::{Caller, Linker, SharedMemory, Val, ValType};

/// Whether `ayu run` runs modules with threads on greent: `AYU_RUNTIME`,
/// `greent` (the default) or `threads`, for an OS thread per task.
pub fn greent_selected() -> Result<bool> {
    match std::env::var("AYU_RUNTIME").as_deref().map(str::trim) {
        Err(_) | Ok("" | "greent") => Ok(true),
        Ok("threads") => Ok(false),
        Ok(other) => bail!("AYU_RUNTIME is `greent` (the default) or `threads`, not `{other}`"),
    }
}

/// How many workers run the green threads: `AYU_WORKERS`, or as many as
/// the machine has cores.
fn workers() -> Result<usize> {
    match std::env::var("AYU_WORKERS") {
        Err(_) => Ok(std::thread::available_parallelism().map_or(1, |n| n.get())),
        Ok(v) => match v.trim().parse::<usize>() {
            Ok(n) if n > 0 => Ok(n),
            _ => bail!("AYU_WORKERS is a number of threads, 1 or more, not `{v}`"),
        },
    }
}

/// Whether this run goes on greent: a module with threads, asked for
/// ([`RunOptions::greent`]), and nothing that needs an OS thread per task.
pub(super) fn fits(wasm: &[u8], options: &RunOptions) -> bool {
    options.greent
        && !options.trace
        && !options.perf_map
        && options.replay.is_none()
        && options.why.is_none()
        && options.path.is_none()
        && !options.virtual_time
        && super::uses_threads(wasm)
        && !imports_any(
            wasm,
            &[
                crate::codegen::SCHED_MODULE,
                crate::codegen::REPLAY_MODULE,
                crate::why::MODULE,
            ],
        )
}

/// Whether `wasm` imports from any of `modules`.
fn imports_any(wasm: &[u8], modules: &[&str]) -> bool {
    wasmparser::Parser::new(0).parse_all(wasm).any(|p| match p {
        Ok(wasmparser::Payload::ImportSection(r)) => r
            .into_imports()
            .flatten()
            .any(|i| modules.contains(&i.module)),
        _ => false,
    })
}

/// What the threads of one run on greent share.
#[derive(Default)]
pub(super) struct Run {
    echo: bool,
    /// What every thread printed, in order.
    output: Mutex<Vec<Value>>,
    /// The first failure of a spawned task, which ends the run.
    failure: Mutex<Option<String>>,
    /// The run, once greent has set it up: for the readiness check.
    handle: OnceLock<RunHandle>,
    /// The run's shared memory, once a thread has called the host (greent
    /// gives it to host functions, not to the embedder).
    memory: OnceLock<SharedMemory>,
}

impl Run {
    /// Records what a thread printed (and with `echo`, prints it).
    pub(super) fn print(&self, v: Value) {
        let mut out = self.output.lock().unwrap();
        if self.echo {
            super::stdio::echo(&v);
        }
        out.push(v);
    }

    fn found_memory(&self, memory: &SharedMemory) {
        if self.memory.set(memory.clone()).is_ok() {
            // The end of a shutdown's grace period cancels its tasks.
            super::shutdown::keep_memory(memory);
        }
    }
}

impl std::fmt::Debug for Run {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Run").finish_non_exhaustive()
    }
}

impl Data for greent_wasmtime::Host {
    fn host(&mut self) -> &mut Host {
        // The first call of each thread tells the run its memory.
        if !self.thread::<Host>().memory_told {
            let host = self.thread::<Host>();
            host.memory_told = true;
            if let Some(run) = host.greent.clone() {
                run.found_memory(self.memory());
            }
        }
        self.thread::<Host>()
    }

    fn blocking<R: Send + 'static>(
        caller: &mut Caller<'_, Self>,
        f: impl FnOnce() -> R + Send + 'static,
    ) -> wasmtime::Result<R> {
        // Ayu's own pool, not greent's `blocking` (see `pool`).
        greent_wasmtime::block_on(caller, pool::run(f))
    }

    fn sleep(caller: &mut Caller<'_, Self>, d: std::time::Duration) -> wasmtime::Result<()> {
        greent_wasmtime::block_on(caller, greent_wasmtime::timer::sleep(d))
    }

    fn stop_flag(&mut self) -> StopFlag {
        StopFlag::Greent(self.run_handle())
    }
}

/// Ayu's side of a run on greent: the host functions, and a [`Host`] for
/// each green thread.
struct Ayu {
    run: Arc<Run>,
    /// Whether `/readyz` calls this run's readiness check.
    ready: bool,
}

impl Embedder for Ayu {
    type Thread = Host;

    fn link(&self, linker: &mut Linker<greent_wasmtime::Host>) -> wasmtime::Result<()> {
        type G = greent_wasmtime::Host;
        let linked = (|| -> Result<()> {
            super::stdio::link::<G>(linker)?;
            super::net::link::<G>(linker)?;
            super::dom::link::<G>(linker)?;
            super::sys::link::<G>(linker)?;
            super::bench::link::<G>(linker)?;
            super::fs::link::<G>(linker)?;
            super::db::link::<G>(linker)?;
            super::log::link::<G>(linker)?;
            super::hooks::link_trace::<G>(linker)?;
            Ok(())
        })();
        linked.map_err(|e| wasmtime::Error::msg(e.to_string()))
    }

    fn started(&self, run: &RunHandle) {
        let _ = self.run.handle.set(*run);
        if self.ready {
            super::ready::register_greent(self.run.clone());
        }
    }

    fn spawn(&self, parent: &mut Host, tid: i32) -> Option<Host> {
        // Named by its place in the spawn tree, as on OS threads.
        parent.spawned += 1;
        let name = format!("{}.{}", parent.thread(), parent.spawned);
        Some(Host {
            echo: parent.echo,
            tid: tid as u32,
            args: parent.args.clone(),
            greent: parent.greent.clone(),
            name,
            ..Host::default()
        })
    }

    fn thread_trapped(
        &self,
        _thread: &mut Host,
        memory: &SharedMemory,
        error: &wasmtime::Error,
    ) -> OnTrap {
        self.run.found_memory(memory);
        // A failure of Ayu code is caught by `wasi_thread_start` and reaches
        // `join`; this is a trap of the Wasm code itself (or of a host
        // function). On OS threads it fails the task, for `join` to see;
        // greent does not say which task the thread ran, so it ends the run,
        // as wasi-threads specifies.
        let msg = explain_trap(error);
        self.run
            .failure
            .lock()
            .unwrap()
            .get_or_insert(format!("a spawned task failed: {msg}"));
        OnTrap::Exit
    }

    fn thread_done(&self, thread: Host) {
        // A transaction the task left open rolls back, on a thread of its
        // own: the worker runs other green threads.
        let task = thread.task.0;
        if crate::db::has_transactions(task) {
            std::thread::spawn(move || crate::db::end_task(task));
        }
    }
}

/// Runs the exported function `name` with `args` on greent, as
/// [`super::run_with`] does on OS threads.
pub(super) fn run(
    wasm: &[u8],
    name: &str,
    args: &[i64],
    options: RunOptions,
) -> Result<(Option<i64>, Host)> {
    let mut greent = Options::from_env().map_err(|e| anyhow!("{e}"))?;
    greent.workers = workers()?;
    // Ayu keeps compiled code itself (`super::cache`); greent's cache would
    // be Wasmtime's, in a directory of its own.
    greent.cache = false;
    // No compaction of parked threads' stacks: a green thread waiting in
    // `block_on` (a socket, a database, `sleep`) keeps a waiter of greent's
    // stop signal in a list, on its stack, and a stack copied out and back
    // loses what other threads wrote to it meanwhile, which corrupts the
    // list (greent at this commit).
    greent.compact = None;
    // Preemption by epoch checks in the code, not by a signal, unless
    // GREENT_ASYNC_PREEMPTION asks for it: a signal that lands at the wrong
    // moment finds no instance (Wasmtime's `InstanceId::from_u32` fails its
    // assertion in a debug build; greent at this commit).
    if std::env::var_os("GREENT_ASYNC_PREEMPTION").is_none() {
        greent.async_preemption = false;
    }
    let program =
        crate::phase("wasm compile", || Program::new(&greent, wasm)).map_err(|e| anyhow!("{e}"))?;
    let ty = match program.module().get_export(name) {
        Some(wasmtime::ExternType::Func(ty)) => ty,
        _ => bail!("no exported function named '{name}' (did you mark it `pub`?)"),
    };
    if ty.params().len() != args.len() {
        bail!(
            "'{name}' takes {} argument(s), but {} were given",
            ty.params().len(),
            args.len()
        );
    }
    // Every parameter is either int (i64) or bool (i32).
    let inputs: Vec<Val> = ty
        .params()
        .zip(args)
        .map(|(t, a)| match t {
            ValType::I32 => Val::I32(*a as i32),
            _ => Val::I64(*a),
        })
        .collect();
    let run = Arc::new(Run {
        echo: options.echo,
        ..Run::default()
    });
    let ready = super::ready::take_permission()
        && program
            .module()
            .exports()
            .any(|e| e.name() == crate::codegen::READY_EXPORT);
    let ayu = Arc::new(Ayu {
        run: run.clone(),
        ready,
    });
    let main = Host {
        echo: options.echo,
        args: options.args.clone(),
        greent: Some(run.clone()),
        ..Host::default()
    };
    let wasi = greent_wasmtime::greent_wasi::WasiCtxBuilder::new();
    let outcome = greent_wasmtime::run(&program, ayu, main, wasi, name, &inputs)
        .map_err(|e| anyhow!("{e}"))?;
    if ready {
        super::ready::unregister();
    }
    // `main` has returned: the tasks still running are stopped, as when a
    // Go program's `main` returns.
    outcome.run.stop();
    let mut host = outcome.main;
    // The main task has ended: a transaction it left open rolls back.
    crate::db::end_task(host.task.0);
    host.output = std::mem::take(&mut *run.output.lock().unwrap());
    host.memory_pages = run.memory.get().map_or(0, |m| m.size());
    host.greent = None;
    let failure = run.failure.lock().unwrap().take();
    let message = match (outcome.end, failure) {
        (_, Some(message)) => Some(message),
        (End::Returned, None) => None,
        (End::Trap(e), None) => Some(explain_main(&e)),
        (End::Exit(code), None) => Some(format!("a thread exited with status {code}")),
        (End::Stopped, None) => Some("the run was stopped".to_string()),
    };
    if let Some(message) = message {
        return Err(super::Failure { message, host }.into());
    }
    let result = outcome.results.first().map(|v| match v {
        Val::I32(x) => *x as i64,
        Val::I64(x) => *x,
        other => panic!("unexpected result value {other:?}"),
    });
    Ok((result, host))
}

/// Why the main thread failed. A failed check (a contract, an assertion,
/// or a task's, which `join` throws again) is an `ayu.fail` exception that
/// leaves its site in the thread's globals; greent does not let Ayu read
/// them once the thread has failed, so the site is not named here.
fn explain_main(e: &wasmtime::Error) -> String {
    if e.is::<wasmtime::ThrownException>() {
        return format!(
            "a check failed{} (greent does not say which yet; AYU_RUNTIME=threads names it)",
            super::failure::call_path(e)
        );
    }
    explain_trap(e)
}

/// Calls the program's readiness check in a green thread of its own, as
/// [`super::ready::call_ready_check`] does on OS threads.
pub(super) fn call_ready_check(run: &Arc<Run>) -> Option<Result<(), String>> {
    let handle = *run.handle.get()?;
    if handle.is_stopped() {
        return None;
    }
    let ready = Host {
        echo: run.echo,
        name: "ready".into(),
        greent: Some(run.clone()),
        ..Host::default()
    };
    let task = ready.task.0;
    let (result, _) = handle.call_aside(ready, crate::codegen::READY_EXPORT, &[]);
    let outcome = (|| {
        let r = match result {
            Ok(r) => r.first().and_then(|v| v.i32()).unwrap_or(0),
            Err(e) => {
                return Err(format!("the readiness check failed: {}", explain_main(&e)));
            }
        };
        let Some(memory) = run.memory.get() else {
            return Err("the readiness check's result cannot be read yet".into());
        };
        // `Result[(), String]`: `[0] tag (0 Ok, 1 Err) | [8] the error`.
        let data = memory.data();
        let word = |at: usize| -> Option<i32> {
            let cells = data.get(at..at + 4)?;
            // SAFETY: the check built the value and has returned.
            Some(i32::from_le_bytes(std::array::from_fn(|i| unsafe {
                *cells[i].get()
            })))
        };
        let at = r as u32 as usize;
        let outcome = match word(at) {
            Some(0) => Ok(()),
            _ => {
                let text = word(at + crate::typeck::ENUM_HEADER as usize)
                    .and_then(|p| read_shared_string(memory, i64::from(p)));
                Err(text.unwrap_or_else(|| "the readiness check gave Err".into()))
            }
        };
        let drop = Host {
            name: "ready".into(),
            greent: Some(run.clone()),
            ..Host::default()
        };
        let _ = handle.call_aside(drop, crate::codegen::READY_DROP_EXPORT, &[Val::I32(r)]);
        outcome
    })();
    // A transaction the check left open rolls back.
    crate::db::end_task(task);
    Some(outcome)
}

/// A pool of OS threads for the host calls that wait: a green thread that
/// makes one is parked until its call returns, and its worker runs others.
///
/// greent has `blocking` for this, but its pool (greent-wasi's, at the commit
/// Ayu pins) can leave a call queued behind one that waits long: it wakes an
/// idle thread for each call while that thread still counts as idle, so two
/// calls in a row may both go to it. A server's `accept` then held up a
/// connection's `read` until its deadline passed. This pool starts a thread
/// whenever the calls queued outnumber the threads idle. (Asked of greent;
/// to go once its pool does the same.)
mod pool {
    use std::collections::VecDeque;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::{Arc, Condvar, Mutex, OnceLock};
    use std::task::{Context, Poll, Waker};
    use std::time::Duration;

    /// A thread without work for this long ends.
    const IDLE: Duration = Duration::from_secs(10);

    type Job = Box<dyn FnOnce() + Send>;

    #[derive(Default)]
    struct State {
        queue: VecDeque<Job>,
        idle: usize,
    }

    #[derive(Default)]
    struct Pool {
        state: Mutex<State>,
        work: Condvar,
    }

    fn pool() -> &'static Pool {
        static POOL: OnceLock<Pool> = OnceLock::new();
        POOL.get_or_init(Pool::default)
    }

    fn submit(job: Job) {
        let pool = pool();
        let mut state = pool.state.lock().unwrap();
        state.queue.push_back(job);
        if state.queue.len() > state.idle {
            drop(state);
            std::thread::Builder::new()
                .name("ayu-blocking".into())
                .spawn(work)
                .expect("a thread for a blocking call");
        } else {
            pool.work.notify_one();
        }
    }

    fn work() {
        let pool = pool();
        let mut state = pool.state.lock().unwrap();
        loop {
            if let Some(job) = state.queue.pop_front() {
                drop(state);
                job();
                state = pool.state.lock().unwrap();
                continue;
            }
            state.idle += 1;
            let (next, waited) = pool.work.wait_timeout(state, IDLE).unwrap();
            state = next;
            state.idle -= 1;
            if waited.timed_out() && state.queue.is_empty() {
                return;
            }
        }
    }

    /// The result of `f`, run on the pool, once it is there.
    pub(super) fn run<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> Done<R> {
        let slot = Arc::new(Mutex::new(Slot {
            value: None,
            waker: None,
        }));
        let filled = slot.clone();
        submit(Box::new(move || {
            let value = f();
            let mut slot = filled.lock().unwrap();
            slot.value = Some(value);
            if let Some(waker) = slot.waker.take() {
                waker.wake();
            }
        }));
        Done(slot)
    }

    struct Slot<R> {
        value: Option<R>,
        waker: Option<Waker>,
    }

    pub(super) struct Done<R>(Arc<Mutex<Slot<R>>>);

    impl<R> Future for Done<R> {
        type Output = R;
        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<R> {
            let mut slot = self.0.lock().unwrap();
            match slot.value.take() {
                Some(value) => Poll::Ready(value),
                None => {
                    slot.waker = Some(cx.waker().clone());
                    Poll::Pending
                }
            }
        }
    }
}
