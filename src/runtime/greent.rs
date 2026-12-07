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

use super::failure::{explain_globals, explain_trap};
use super::memory::read_shared_string;
use super::{Data, Host, MAX_FRAMES, RunOptions, StopFlag, Value};
use anyhow::{Result, anyhow, bail};
use greent_wasmtime::wasmtime;
use greent_wasmtime::{
    ConfigHook, Embedder, End, Globals, OnTrap, Options, Program, RunHandle, Trapped,
};
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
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
        && options.max_work.is_none()
        && !options.skip_scales
        && super::uses_threads(wasm)
        && !imports_any(
            wasm,
            &[
                crate::codegen::SCHED_MODULE,
                crate::codegen::REPLAY_MODULE,
                crate::codegen::SCALE_MODULE,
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
    /// The module, for the sites of failed checks.
    wasm: Vec<u8>,
    /// What every thread printed, in order.
    output: Mutex<Vec<Value>>,
    /// The first failure of a spawned task that ends the run.
    failure: Mutex<Option<String>>,
    /// Why each task that stopped on a trap did, for a `join` of the first,
    /// which fails with [`crate::codegen::TRAP_SITE`].
    traps: Mutex<Vec<String>>,
    /// The run, once greent has set it up: for the readiness check.
    handle: OnceLock<RunHandle>,
    /// The run's shared memory, from the same moment.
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

    /// Why a thread of this run failed, from its instance's globals.
    fn explain(&self, globals: &Globals, e: &wasmtime::Error) -> String {
        match self.memory.get() {
            Some(memory) => explain_globals(&self.wasm, globals, memory, e),
            None => explain_trap(e),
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
        self.thread::<Host>()
    }

    fn blocking<R: Send + 'static>(
        caller: &mut Caller<'_, Self>,
        f: impl FnOnce() -> R + Send + 'static,
    ) -> wasmtime::Result<R> {
        greent_wasmtime::blocking(caller, f)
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
            super::tracing::link_untraced::<G>(linker)?;
            super::hooks::link_trace::<G>(linker)?;
            Ok(())
        })();
        linked.map_err(|e| wasmtime::Error::msg(e.to_string()))
    }

    fn started(&self, run: &RunHandle) {
        let memory = run.memory();
        // The end of a shutdown's grace period cancels its tasks.
        super::shutdown::keep_memory(&memory);
        super::shutdown::keep_run(*run);
        let _ = self.run.memory.set(memory);
        let _ = self.run.handle.set(*run);
        if self.ready {
            super::ready::register_greent(self.run.clone());
        }
    }

    fn spawn(&self, parent: &mut Host, tid: i32, _task: i32) -> Option<Host> {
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

    fn thread_trapped(&self, _thread: &mut Host, trap: &Trapped<'_>) -> OnTrap {
        // A failure of Ayu code is caught by `wasi_thread_start` and reaches
        // `join`; this is a trap of the Wasm code itself, or a host
        // function's error. A trap of the module's own code fails the task
        // (the thread's start argument), as a broken contract would: it
        // reaches `join`, `try_join` and the school, and the run goes on, as
        // on OS threads. A host function's error ends the run.
        let msg = self.run.explain(trap.globals, trap.error);
        let is_trap = trap.error.downcast_ref::<wasmtime::Trap>().is_some();
        if is_trap
            && let Some(handle) = self.run.handle.get()
            && super::threads::fail_task(trap.memory, trap.start_arg, |addr| {
                // greent parks the waiters itself.
                handle.notify(addr, u32::MAX);
            })
        {
            self.run.traps.lock().unwrap().push(msg);
            return OnTrap::Continue;
        }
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
    // A failure's call path as long as on OS threads (`engine_config`).
    // And the same settings for the program's own code (`own_code`).
    greent.configure = Some(ConfigHook(Arc::new(|c| {
        c.wasm_backtrace_max_frames(NonZeroUsize::new(MAX_FRAMES));
        super::own_code(c);
    })));
    // greent makes each green thread's instance itself, so in a debug run
    // the switch is on from the start in every one, not set after.
    let wasm = if options.debug {
        debug_on(wasm)
    } else {
        wasm.to_vec()
    };
    let program = crate::phase("wasm compile", || Program::new(&greent, &wasm))
        .map_err(|e| anyhow!("{e}"))?;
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
        wasm,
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
    // Go program's `main` returns. They end at once; a host call that runs
    // on a thread of its own finishes there, unwaited.
    outcome.run.stop();
    outcome.run.wait_for_threads(Duration::from_secs(1));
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
        (End::Trap(e), None) => Some(explain_main(&run, &outcome.trap_globals, &e)),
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

/// Why the main thread (or a readiness check) failed: a failed check (a
/// contract, an assertion, or a task's, which `join` throws again) left its
/// site in the thread's globals; a task that stopped on a trap says why.
fn explain_main(run: &Run, globals: &Globals, e: &wasmtime::Error) -> String {
    let site = globals
        .iter()
        .find(|(n, _)| n == "ayu_fail")
        .and_then(|(_, v)| v.i32());
    if site == Some(crate::codegen::TRAP_SITE)
        && let Some(msg) = run.traps.lock().unwrap().first()
    {
        return format!("a spawned task failed: {msg}");
    }
    run.explain(globals, e)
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
    let aside = handle.call_aside(ready, crate::codegen::READY_EXPORT, &[]);
    let outcome = (|| {
        let r = match aside.result {
            Ok(r) => r.first().and_then(|v| v.i32()).unwrap_or(0),
            Err(e) => {
                let why = explain_main(run, &aside.trap_globals, &e);
                return Err(format!("the readiness check failed: {why}"));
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

/// `wasm` with its debug switch (`ayu_debug`, SPEC §12.12) on from the
/// start: the global's initial `i32.const 0` becomes `i32.const 1`, of the
/// same length. A module without the switch comes back as it is.
fn debug_on(wasm: &[u8]) -> Vec<u8> {
    use wasmparser::{ExternalKind, Payload, TypeRef};
    let mut out = wasm.to_vec();
    let mut imported = 0;
    let mut index = None;
    let mut section = None;
    for payload in wasmparser::Parser::new(0).parse_all(wasm).flatten() {
        match payload {
            Payload::ImportSection(r) => {
                imported += r
                    .into_imports()
                    .flatten()
                    .filter(|i| matches!(i.ty, TypeRef::Global(_)))
                    .count() as u32;
            }
            Payload::GlobalSection(r) => section = Some(r),
            Payload::ExportSection(r) => {
                index = r
                    .into_iter()
                    .flatten()
                    .find(|e| {
                        e.name == crate::codegen::DEBUG_EXPORT && e.kind == ExternalKind::Global
                    })
                    .map(|e| e.index);
            }
            _ => {}
        }
    }
    let (Some(index), Some(section)) = (index, section) else {
        return out;
    };
    let Some(Ok((at, _))) = index
        .checked_sub(imported)
        .and_then(|i| section.into_iter_with_offsets().nth(i as usize))
    else {
        return out;
    };
    let at = at as usize;
    // The global: its type (a mutable i32), then `i32.const 0; end`.
    if out.get(at..at + 5) == Some(&[0x7f, 0x01, 0x41, 0x00, 0x0b][..]) {
        out[at + 3] = 0x01;
    }
    out
}
