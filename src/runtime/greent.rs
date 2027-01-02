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
//! `ayu run` runs here ([`greent_selected`]), compiling the module
//! (`run`), and so do executables, with code `ayu build --exe` compiled
//! for greent ahead of time (`precompile`, [`Loaded`]). What needs an OS
//! thread per task stays there: the deterministic scheduler of `ayu test`,
//! recording and replaying, `ayu why`, tracing and perf maps ([`fits`]).
//!
//! An instance's debug switch (SPEC §12.12) and the run's hash seed (SPEC
//! §4, "The hash seed") are set when greent makes it
//! (`Embedder::instantiated`), so one compiled module runs in either mode,
//! and every instance of a run has the same seed.

use super::failure::{explain_globals, explain_trap};
use super::memory::read_shared_string;
use super::{Data, Host, MAX_FRAMES, RunOptions, StopFlag, Value};
use anyhow::{Result, anyhow, bail};
use greent_wasmtime::wasmtime;
use greent_wasmtime::{
    ConfigHook, Embedder, End, Globals, InstanceGlobals, OnTrap, Options, Program, RunHandle,
    Trapped,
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

/// Whether this run goes on greent: a module with threads that greent runs
/// ([`runs_on_greent`]), and options that allow it ([`options_fit`]).
#[cfg(feature = "runner")]
pub(super) fn fits(wasm: &[u8], options: &RunOptions) -> bool {
    options_fit(options) && runs_on_greent(wasm)
}

/// Whether `options` let a run go on greent: it is asked for
/// ([`RunOptions::greent`]), and nothing needs an OS thread per task.
pub(super) fn options_fit(options: &RunOptions) -> bool {
    options.greent
        && !options.trace
        && !options.perf_map
        && options.replay.is_none()
        && options.why.is_none()
        && options.path.is_none()
        && !options.virtual_time
        && options.max_work.is_none()
        && !options.skip_scales
}

/// Whether greent can run `wasm`: a module with threads, built for neither
/// the deterministic scheduler, recording, `assert_scales`' counting nor
/// `ayu why`, whose imports only a run on OS threads gives.
pub fn runs_on_greent(wasm: &[u8]) -> bool {
    super::uses_threads(wasm)
        && !imports_any(
            wasm,
            &[
                crate::codegen::SCHED_MODULE,
                crate::codegen::REPLAY_MODULE,
                crate::codegen::SCALE_MODULE,
                crate::codegen::GEN_MODULE,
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
    /// The program's `[net]`, which its module carries (see [`crate::peers`]).
    pub(super) peers: Option<Arc<crate::peers::NetLimits>>,
    /// The program's `[fs]`, made canonical as the run started (see
    /// [`super::fs_limits`]).
    pub(super) fs: Option<Arc<super::FsResolved>>,
    /// The program's `[process]`.
    pub(super) procs: Option<Arc<crate::procs::Procs>>,
    /// The program's arguments, and what is told each port it listens on:
    /// the run's, read here by every task ([`Host::args`]). A task that
    /// held them itself would count a reference to each as it started and
    /// ended, and the workers would pass those counts between their cores.
    pub(super) args: Arc<Vec<String>>,
    pub(super) listening: Option<super::Listening>,
}

impl Run {
    /// Records what a thread printed (and with `echo`, prints it).
    /// Whether what the run prints is written as it is printed.
    pub(super) fn echoes(&self) -> bool {
        self.echo
    }

    pub(super) fn print(&self, v: Value) {
        // Written or kept, not both: see `stdio::print_value`.
        let mut out = self.output.lock().unwrap();
        if self.echo {
            super::stdio::echo(&v);
        } else {
            out.push(v);
        }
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

    fn blocking_briefly<R: Send + 'static>(
        caller: &mut Caller<'_, Self>,
        f: impl FnOnce() -> R + Send + 'static,
    ) -> wasmtime::Result<R> {
        greent_wasmtime::blocking_briefly(caller, f)
    }

    fn sleep(caller: &mut Caller<'_, Self>, d: std::time::Duration) -> wasmtime::Result<()> {
        greent_wasmtime::block_on(caller, greent_wasmtime::timer::sleep(d))
    }

    fn stop_flag(&mut self) -> StopFlag {
        StopFlag::Greent(self.run_handle())
    }

    fn waits_ready() -> bool {
        cfg!(unix)
    }

    #[cfg(unix)]
    fn wait_ready(
        caller: &mut Caller<'_, Self>,
        fd: std::os::fd::RawFd,
        write: bool,
        timeout: Option<std::time::Duration>,
    ) -> wasmtime::Result<bool> {
        greent_wasmtime::embed::wait_ready(caller, fd, write, timeout)
    }
}

/// Ayu's side of a run on greent: the host functions, and a [`Host`] for
/// each green thread.
struct Ayu {
    run: Arc<Run>,
    /// Whether `/readyz` calls this run's readiness check.
    ready: bool,
    /// What every instance is set as greent makes it: the debug switch
    /// (SPEC §12.12) and the hash seed.
    switches: super::Switches,
}

impl Embedder for Ayu {
    type Thread = Host;

    fn link(&self, linker: &mut Linker<greent_wasmtime::Host>) -> wasmtime::Result<()> {
        type G = greent_wasmtime::Host;
        let linked = (|| -> Result<()> {
            super::stdio::link::<G>(linker)?;
            super::term::link::<G>(linker)?;
            super::process::link::<G>(linker)?;
            super::signal::link::<G>(linker)?;
            super::net::link::<G>(linker)?;
            super::dom::link::<G>(linker)?;
            super::sys::link::<G>(linker)?;
            super::crypto::link::<G>(linker)?;
            super::jsonskip::link::<G>(linker)?;
            super::bench::link::<G>(linker)?;
            super::counting::link::<G>(linker)?;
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
        // No name: on OS threads a task is named by its place in the spawn
        // tree, for a recording or the log of `ayu why`, and neither runs
        // here ([`fits`]). Writing one took an allocation a task.
        parent.spawned += 1;
        Some(Host {
            echo: parent.echo,
            tid: tid as u32,
            greent: parent.greent.clone(),
            ..Host::default()
        })
    }

    fn instantiated(
        &self,
        _thread: &mut Host,
        globals: &mut InstanceGlobals<'_>,
    ) -> wasmtime::Result<()> {
        // Before the instance runs anything: the main thread, each task and
        // the readiness check, also a reused instance (whose globals greent
        // has reset). A module whose code writes no `Detailed` value has no
        // debug switch, and runs the same in either mode; one that reads no
        // hash seed has no seed. The seed is the run's, the same in every
        // instance: maps live in the shared memory and cross tasks.
        for (name, value) in self.switches.globals() {
            if globals.get(name).is_some() {
                globals.set(name, value)?;
            }
        }
        Ok(())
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
        // So does a new file it was writing.
        super::fs::end_task(task);
        super::http::end_task(task);
        if crate::db::has_transactions(task) {
            std::thread::spawn(move || crate::db::end_task(task));
        }
    }
}

/// The greent options code is compiled with, here and ahead of time
/// (`precompile`): greent's defaults, with Ayu's settings for the engine.
/// Wasmtime loads code only into an engine of the settings it was compiled
/// with, so this is the same on both sides.
#[cfg(feature = "runner")]
fn compile_options() -> Options {
    configured(Options::default())
}

/// `greent` with Ayu's settings: no cache of greent's, and the engine's
/// settings of the program's own code.
fn configured(mut greent: Options) -> Options {
    // Ayu keeps compiled code itself (`super::cache`); greent's cache would
    // be Wasmtime's, in a directory of its own.
    greent.cache = false;
    // A failure's call path as long as on OS threads (`engine_config`).
    // And the same settings for the program's own code (`own_code`).
    greent.configure = Some(ConfigHook(Arc::new(|c| {
        c.wasm_backtrace_max_frames(NonZeroUsize::new(MAX_FRAMES));
        super::own_code(c);
    })));
    greent
}

/// The options of a run: greent's `GREENT_*` variables and `AYU_WORKERS`.
fn run_options() -> Result<Options> {
    let mut greent = configured(Options::from_env().map_err(|e| anyhow!("{e}"))?);
    greent.workers = workers()?;
    Ok(greent)
}

/// Runs the exported function `name` with `args` on greent, as
/// [`super::run_with`] does on OS threads.
#[cfg(feature = "runner")]
pub(super) fn run(
    wasm: &[u8],
    name: &str,
    args: &[i64],
    options: RunOptions,
) -> Result<(Option<i64>, Host)> {
    let mut greent = run_options()?;
    // Cranelift's inlining (`GREENT_INLINING`) drops an inlined function's
    // frame from backtraces, and the host tells whose a call is by its
    // frames (`crate::owners`): never with a module's own lists. Ahead of
    // time (`precompile`) it is off already.
    if crate::peers::section_text(wasm, crate::owners::SECTION) != Ok(None) {
        greent.inlining = false;
    }
    let program =
        crate::phase("wasm compile", || Program::new(&greent, wasm)).map_err(|e| anyhow!("{e}"))?;
    run_program(&program, wasm.to_vec(), name, args, options)
}

/// Compiles `wasm` ahead of time for greent on `target` (a target triple),
/// for an executable (`ayu build --exe`). As with [`super::precompile`], the
/// code uses only the CPU features every machine of the target has.
#[cfg(feature = "runner")]
pub fn precompile(wasm: &[u8], target: &str) -> Result<Vec<u8>> {
    Program::precompile_for(&compile_options(), wasm, target)
        .map_err(|e| anyhow!("compiling for greent on {target}: {e:#}"))
}

/// Code that `precompile` wrote, loaded for runs on greent.
pub struct Loaded(Program);

impl Loaded {
    /// Loads code that `precompile` wrote, with this run's options (greent's
    /// `GREENT_*` variables, `AYU_WORKERS`). The outer error is in those
    /// options; the inner one is Wasmtime refusing the code, compiled for
    /// another platform, Wasmtime or settings (a `GREENT_*` variable can
    /// change them).
    ///
    /// # Safety
    ///
    /// As [`super::Runner::precompiled`]: `code` must be what `precompile`
    /// wrote, not bytes from elsewhere.
    pub unsafe fn new(code: &[u8]) -> Result<Result<Loaded>> {
        let greent = run_options()?;
        // SAFETY: the caller's.
        let program = unsafe { Program::from_precompiled(&greent, code) };
        Ok(program.map(Loaded).map_err(|e| anyhow!("{e:#}")))
    }

    /// Calls the exported function `name` with `args`, as
    /// [`super::Runner::call`] does on OS threads. `sites` is a module with
    /// the custom sections of the one compiled (see `Core::wasm`).
    pub fn call(
        &self,
        sites: Vec<u8>,
        name: &str,
        args: &[i64],
        options: RunOptions,
    ) -> Result<(Option<i64>, Host)> {
        run_program(&self.0, sites, name, args, options)
    }
}

/// Runs `name` of a compiled `program`; `wasm` is the module, or one with
/// its custom sections, for the sites of failures.
fn run_program(
    program: &Program,
    wasm: Vec<u8>,
    name: &str,
    args: &[i64],
    options: RunOptions,
) -> Result<(Option<i64>, Host)> {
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
    // A program with limits it cannot read does not run without them.
    let peers = crate::peers::limits_in_module(&wasm)
        .map_err(|e| anyhow!("{e}"))?
        .map(Arc::new);
    let dirs = crate::dirs::limits_in_module(&wasm).map_err(|e| anyhow!("{e}"))?;
    let fs = super::fs_limits(dirs.as_ref(), options.replay.as_ref())?;
    let procs = crate::procs::Procs::of_module(&wasm)
        .map_err(|e| anyhow!("{e}"))?
        .map(Arc::new);
    let run = Arc::new(Run {
        echo: options.echo,
        wasm,
        peers,
        fs,
        procs,
        args: options.args.clone(),
        listening: options.listening.clone(),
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
        switches: super::Switches::of(&options),
    });
    let main = Host {
        echo: options.echo,
        greent: Some(run.clone()),
        ..Host::default()
    };
    let wasi = greent_wasmtime::greent_wasi::WasiCtxBuilder::new();
    let outcome = greent_wasmtime::run(program, ayu, main, wasi, name, &inputs)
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
    super::fs::end_task(host.task.0);
    super::http::end_task(host.task.0);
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
    super::fs::end_task(task);
    super::http::end_task(task);
    Some(outcome)
}
