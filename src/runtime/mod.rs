//! Runs compiled modules with Wasmtime and provides the host builtins.
//!
//! This file has the public API, [`Runner`] (the engine and the linker, and
//! one call of an exported function) and the host state of a thread
//! ([`Host`]). Each kind of import is in a module of its own, which links it
//! with a `link` function, so a new capability touches one file:
//!
//! | module | what |
//! | --- | --- |
//! | [`stdio`] | `print` |
//! | [`sys`] | `Clock`, `Random`, `Env` |
//! | [`fs`] | `Fs` |
//! | [`net`] | `Net`: the socket table, `accept` and its deadlines |
//! | [`http`] | `Net`'s HTTP client: one request, a strict reading of its response |
//! | [`db`], [`log`] | `Db` and `Log`, the host side of [`crate::db`] and [`crate::log`] |
//! | [`dom`] | `ayu:dom`, which draws nothing outside a browser |
//! | [`threads`] | wasi-threads: spawning, stopping and failing tasks, one OS thread each |
//! | [`greent`] | the same on greent: tasks as green threads (`ayu run`, executables) |
//! | [`sched`] | the deterministic scheduler's hooks (test builds) |
//! | [`record`] | record and replay of capability calls, and the replay hooks |
//! | [`hooks`] | trace points and `ayu why`'s log |
//! | [`tracing`] | the program turning its trace on and off, and its sampling |
//! | [`scale`] | `assert_scales`: the instructions a call runs |
//! | [`inputs`] | the choices the inputs of a `for` test are made of |
//!
//! And what the imports share, or what is not an import:
//!
//! | module | what |
//! | --- | --- |
//! | [`memory`] | reading and writing the guest's memory |
//! | [`cancel`] | whether a host call's task is cancelled, and wait slices |
//! | [`shutdown`] | signals, and the steps of a graceful shutdown, in order |
//! | [`ready`] | the readiness check `/readyz` calls |
//! | [`cache`] | the compile cache |
//! | [`failure`] | why a run failed, and the sites the compiler embeds |
//! | [`testing`] | `ayu test`'s runs |
//!
//! Host code for plugins loaded at run time (SPEC §10.7), which run in an
//! engine of their own with fuel and epochs, would be a module here too,
//! linked from [`Runner::build`] like the others.

use crate::replay::Replay;
use crate::sched::Sched;
use crate::trace::Recording;
use anyhow::{Context, Result, anyhow, bail};
use greent_wasmtime::wasmtime;
use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, AtomicI32};
use std::sync::{Arc, Mutex};
use wasmtime::{
    Caller, Config, Engine, Linker, MemoryType, Module, SharedMemory, Store, Val, ValType,
};

/// A host function error with a formatted message.
macro_rules! err {
    ($($t:tt)*) => {
        wasmtime::Error::msg(format!($($t)*))
    };
}

mod bench;
#[cfg(feature = "runner")]
mod benching;
#[cfg(feature = "runner")]
mod cache;
mod cancel;
pub mod cases;
mod counting;
mod crypto;
mod db;
mod dom;
mod failure;
mod footprint;
mod fs;
mod greent;
mod hooks;
mod http;
mod inputs;
mod jsonskip;
#[cfg(feature = "runner")]
pub mod kept;
mod log;
mod memory;
mod net;
mod process;
mod ready;
mod record;
#[cfg(all(
    feature = "runner",
    any(target_os = "macos", target_os = "linux"),
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
pub mod sample;
mod scale;
mod sched;
mod shutdown;
mod signal;
mod stdio;
mod sys;
mod term;
#[cfg(feature = "runner")]
mod testing;
mod threads;
mod tracing;

pub use bench::Measured;
#[cfg(feature = "runner")]
pub use benching::{
    BenchOptions, BenchResult, Sample, bench_names, otlp_metrics_json as bench_metrics_json,
    report as bench_report, run_benches, time_text, trace_benches,
};
#[cfg(feature = "runner")]
pub use cache::{enable_compile_cache, finish_compile_cache};
pub use failure::{Failure, SiteRecord, sites};
pub use footprint::watch as watch_memory;
#[cfg(feature = "runner")]
pub use greent::precompile as precompile_greent;
pub use greent::{Loaded as GreentCode, greent_selected, runs_on_greent};
#[doc(hidden)]
pub use http::{UrlParts, read_url};
pub use net::{host_responsive, listener_open};
pub use ready::{call_ready_check, enable_ready_checks, has_ready_check};
pub use shutdown::{begin_shutdown, handle_signals, shutting_down, stopped_status};
#[cfg(feature = "runner")]
pub use testing::{
    Generated, Jobs, SYSTEMATIC_LIMIT, TestOptions, TestResult, fingerprints, run_tests,
    run_tests_with, test_names,
};

use failure::explain;
#[cfg(feature = "runner")]
pub(crate) use testing::run_tests_on;
use threads::Threads;

/// How many frames a trap's call path may record. Capturing happens only on a
/// trap, so a large limit costs nothing on normal runs.
const MAX_FRAMES: usize = 100_000;

/// One value a program printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Int(i64),
    Str(String),
    /// A line on standard error (`eprint`), kept in order with the others.
    Stderr(String),
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Int(n) => write!(f, "{n}"),
            Value::Str(s) | Value::Stderr(s) => f.write_str(s),
        }
    }
}

impl PartialEq<i64> for Value {
    fn eq(&self, other: &i64) -> bool {
        *self == Value::Int(*other)
    }
}

impl PartialEq<&str> for Value {
    fn eq(&self, other: &&str) -> bool {
        matches!(self, Value::Str(s) if s == other)
    }
}

impl Value {
    /// Numbers as JSON numbers, text as JSON strings.
    pub fn to_json(&self) -> String {
        match self {
            Value::Int(n) => n.to_string(),
            Value::Str(s) | Value::Stderr(s) => crate::json::quote(s),
        }
    }
}

/// What [`RunOptions::listening`] calls with each port the program listens on.
#[derive(Clone)]
pub struct Listening(pub Arc<dyn Fn(u16) + Send + Sync>);

impl std::fmt::Debug for Listening {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Listening")
    }
}

/// Host state: what the program printed, and the trace.
#[derive(Debug, Default)]
pub struct Host {
    /// Everything the program printed, in order, unless `echo` wrote it as
    /// it was printed: then it is not kept, and this is empty.
    pub output: Vec<Value>,
    /// The size of linear memory when the call ended, in 64 KiB pages.
    pub memory_pages: u64,
    pub echo: bool,
    /// Trace events, when tracing was requested.
    pub trace: Option<Recording>,
    /// The mutation sites the run reached (`ayu test --mutate`), in every
    /// instance: site `k` is bit `k % 64` of element `k / 64`.
    pub mutants_reached: Vec<u64>,
    /// Shared with the other threads of a run, in modules with threads.
    threads: Option<Arc<Threads>>,
    /// This thread: 0 for the one that made the call.
    tid: u32,
    /// The error of this thread's last `ayu:net` call, if it failed.
    net_error: Option<String>,
    /// The recording this run writes or replays.
    replay: Option<Arc<Replay>>,
    /// This thread's name in recordings: its place in the spawn tree, `0`
    /// for the thread that made the call (empty means `0`).
    name: String,
    /// Threads this thread has spawned, and channels it has made.
    spawned: u32,
    chans_made: u32,
    /// The program's arguments, for `Env`.
    args: Arc<Vec<String>>,
    /// Told each port the program listens on (see [`RunOptions::listening`]).
    listening: Option<Listening>,
    /// The string the last `Env` or `Fs` call left for `take` (see
    /// `Builtin::takes`).
    pending: Vec<u8>,
    /// The file a fold of this task is reading, open between its chunks
    /// (see `fs::Reading`).
    reading: Arc<std::sync::Mutex<Option<fs::Reading>>>,
    /// What a recording names each HTTP body this task reads or sends in
    /// pieces by: the request that opened it, by its handle.
    http_bodies: std::collections::HashMap<i64, String>,
    /// The log of an `ayu why` build, and this thread's calls in it.
    pub why: Option<Arc<crate::why::Log>>,
    why_thread: crate::why::Thread,
    /// What a `bench` block's `measure` measured (see [`bench`]).
    pub bench: Measured,
    /// What `assert_scales` has measured (see [`scale`]).
    scale: scale::Scaling,
    /// The choices of a `for` test's inputs (see [`inputs`]).
    pub inputs: inputs::Generated,
    /// A run of a case: what it has done (see [`cases`]).
    pub case: Option<cases::Run>,
    /// What a test's run changed of what it sees (`set_env`, `start_at`),
    /// shared by its threads; `None` outside `ayu test`.
    test_run: Option<Arc<cases::TestRun>>,
    /// The `test_once` keys this thread began and has not ended.
    once_held: Vec<String>,
    /// The instructions the thread that made the call ran, when the
    /// runner counts them ([`Runner::for_tests`]).
    pub work: Option<u64>,
    /// The virtual clock of a run without threads whose time is virtual
    /// (see [`RunOptions::virtual_time`]), in nanoseconds.
    virtual_clock: Option<Arc<std::sync::atomic::AtomicU64>>,
    /// `Random`'s stream in a run without threads whose time is virtual:
    /// a test's, fixed by its seed (SPEC §8.5).
    test_random: Option<Arc<std::sync::atomic::AtomicU64>>,
    /// The last `unique_now_ns` reading of a run without threads whose
    /// time is virtual (a real run keeps one for the process).
    last_unique: i64,
    /// This thread's task, for what the host keeps for it (a transaction).
    task: TaskKey,
    /// Shared with the other threads of a run on greent.
    greent: Option<Arc<greent::Run>>,
    /// The program's `[net]` (SPEC §16, "Where the network goes"), for the
    /// thread that made the call when the run has no threads; the others
    /// find it in what their run shares ([`Host::peers`]).
    peers: Option<Arc<crate::peers::NetLimits>>,
    /// The program's `[fs]` (SPEC §12.5), made canonical as the run
    /// started, found as [`Host::peers`] finds `[net]`.
    fs: Option<Arc<FsResolved>>,
    /// The programs `[process]` lets it run (SPEC §12.5), found as
    /// [`Host::peers`] finds `[net]`.
    procs: Option<Arc<crate::procs::Procs>>,
}

impl Host {
    /// Whether what the run prints is only written as it is printed (`echo`),
    /// with no recording to put it in: then nothing of it is kept.
    fn only_writes(&self) -> bool {
        self.replay.is_none()
            && match (&self.greent, &self.threads) {
                (Some(run), _) => run.echoes(),
                (None, Some(t)) => t.echo,
                (None, None) => self.echo,
            }
    }

    /// What `set_env` and `start_at` changed for this test's run.
    fn test_run(&self) -> Option<&Arc<cases::TestRun>> {
        self.test_run.as_ref()
    }

    /// The programs it may run: `None` without `[process]`, when it runs
    /// none.
    fn procs(&self) -> Option<Arc<crate::procs::Procs>> {
        if let Some(p) = &self.procs {
            return Some(p.clone());
        }
        if let Some(t) = &self.threads {
            return t.core.procs.clone();
        }
        self.greent.as_ref().and_then(|g| g.procs.clone())
    }

    /// The program's arguments, for `Env`: the run's on greent, where a
    /// task holds none of its own.
    fn args(&self) -> &[String] {
        match &self.greent {
            Some(g) => &g.args,
            None => &self.args,
        }
    }

    /// What is told each port the program listens on.
    fn listening(&self) -> Option<Listening> {
        match &self.greent {
            Some(g) => g.listening.clone(),
            None => self.listening.clone(),
        }
    }

    /// The peers the program may listen on and connect to, and each
    /// module's own: `None` when it has no `[net]`, and may go anywhere.
    /// A call is held to those of the code that made it ([`peers_for`]).
    fn peers(&self) -> Option<Arc<crate::peers::NetLimits>> {
        if let Some(p) = &self.peers {
            return Some(p.clone());
        }
        if let Some(t) = &self.threads {
            return t.core.peers.clone();
        }
        self.greent.as_ref().and_then(|g| g.peers.clone())
    }

    /// The directories the program may read and write: `None` when it has
    /// no `[fs]`, and may touch any file (or when it replays, and touches
    /// none).
    fn fs(&self) -> Option<Arc<FsResolved>> {
        if let Some(d) = &self.fs {
            return Some(d.clone());
        }
        if let Some(t) = &self.threads {
            return t.fs.clone();
        }
        self.greent.as_ref().and_then(|g| g.fs.clone())
    }

    fn thread(&self) -> &str {
        if self.name.is_empty() {
            "0"
        } else {
            &self.name
        }
    }
}

/// A task's name in the host, unique in the process: what the host keeps
/// for a task (a database transaction) is kept by it. One per thread's
/// [`Host`], drawn when the host state is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TaskKey(u64);

impl Default for TaskKey {
    fn default() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        TaskKey(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

/// What a store that runs Ayu's host functions holds: a thread's [`Host`],
/// as it is (each task an OS thread, [`threads`]) or in the state greent
/// keeps for each green thread ([`greent`]). The host functions that every
/// run links are written once, for both.
trait Data: Send + Sized + 'static {
    fn host(&mut self) -> &mut Host;

    /// Runs `f`, which may wait for long (on a socket, or a database),
    /// without keeping other tasks from running: on greent, on a thread of
    /// its own while the green thread waits.
    fn blocking<R: Send + 'static>(
        caller: &mut Caller<'_, Self>,
        f: impl FnOnce() -> R + Send + 'static,
    ) -> wasmtime::Result<R>;

    /// As [`Data::blocking`], for an `f` that is usually over in much less
    /// than a millisecond (a read of a file's next chunk): on greent it runs
    /// where it is called while another worker is free for the other tasks,
    /// without the two thread switches of `blocking`; else it is `blocking`,
    /// so what that says of a stopped run holds here too.
    fn blocking_briefly<R: Send + 'static>(
        caller: &mut Caller<'_, Self>,
        f: impl FnOnce() -> R + Send + 'static,
    ) -> wasmtime::Result<R> {
        Self::blocking(caller, f)
    }

    /// Whether [`Data::blocking`] returns only once `f` has. Not on greent:
    /// when the run is stopped it returns at once and `f` runs on to its
    /// end, so `f` may use nothing of the run's that ends with it.
    fn blocking_waits() -> bool {
        false
    }

    /// Waits `d`; on greent, only the green thread waits.
    fn sleep(caller: &mut Caller<'_, Self>, d: std::time::Duration) -> wasmtime::Result<()>;

    /// What tells whether the run is ending, for a wait to stop.
    fn stop_flag(&mut self) -> StopFlag;

    /// Whether [`Data::wait_ready`] waits for a socket without a thread: on
    /// greent. Elsewhere a call that waits on one runs in [`Data::blocking`].
    fn waits_ready() -> bool {
        false
    }

    /// Waits until the socket `fd` may be ready to read (or, with `write`,
    /// to write): true, false once `timeout` has passed. Only where
    /// [`Data::waits_ready`].
    #[cfg(unix)]
    fn wait_ready(
        _: &mut Caller<'_, Self>,
        _fd: std::os::fd::RawFd,
        _write: bool,
        _timeout: Option<std::time::Duration>,
    ) -> wasmtime::Result<bool> {
        unreachable!("only where waits_ready")
    }
}

impl Data for Host {
    fn host(&mut self) -> &mut Host {
        self
    }

    fn blocking<R: Send + 'static>(
        _: &mut Caller<'_, Self>,
        f: impl FnOnce() -> R + Send + 'static,
    ) -> wasmtime::Result<R> {
        Ok(f())
    }

    fn blocking_waits() -> bool {
        true
    }

    fn sleep(_: &mut Caller<'_, Self>, d: std::time::Duration) -> wasmtime::Result<()> {
        std::thread::sleep(d);
        Ok(())
    }

    fn stop_flag(&mut self) -> StopFlag {
        StopFlag::Threads(self.threads.clone())
    }
}

/// Whether a run is ending: then nobody waits for a host call's result.
#[derive(Clone)]
enum StopFlag {
    /// Each task an OS thread: set when `main` returns or a task fails.
    Threads(Option<Arc<Threads>>),
    /// On greent: the run was stopped.
    Greent(greent_wasmtime::RunHandle),
}

impl StopFlag {
    pub(super) fn is_set(&self) -> bool {
        match self {
            StopFlag::Threads(t) => t
                .as_ref()
                .is_some_and(|t| t.stopping.load(std::sync::atomic::Ordering::SeqCst)),
            StopFlag::Greent(run) => run.is_stopped(),
        }
    }
}

#[derive(Clone, Default)]
pub struct RunOptions {
    /// Print what the program prints as it runs.
    pub echo: bool,
    /// Turn on the module's trace points and record them (SPEC §12.7).
    pub trace: bool,
    /// Write a perf map for external profilers (see [`Runner::with_perf_map`]).
    pub perf_map: bool,
    /// The schedule seed for test builds, whose threads run under the
    /// deterministic scheduler (see [`crate::sched`]). Defaults to 1.
    pub seed: Option<u64>,
    /// Follow this path instead of a seed (`ayu test --systematic`).
    pub path: Option<Arc<crate::sched::Path>>,
    /// Record the run, or replay a recording (see [`crate::replay`]).
    pub replay: Option<Arc<Replay>>,
    /// The program's arguments, which `args()` returns.
    pub args: Arc<Vec<String>>,
    /// Told the port of each listener the program opens, as it opens it:
    /// how whoever runs it learns the port of a `listen(0)`, the one way to
    /// listen on a port that nothing else can take first. Not in a replay.
    pub listening: Option<Listening>,
    /// The log the `ayu:why` hooks of a module built for `ayu why` write.
    pub why: Option<Arc<crate::why::Log>>,
    /// Time is virtual, as `ayu test` has it (SPEC §8.5): `now_ns` and
    /// `monotonic_ns` read a clock that only sleeps move, from
    /// [`VIRTUAL_EPOCH_NS`]. With threads it is the deterministic
    /// scheduler's; without, the run's own.
    pub virtual_time: bool,
    /// `assert_scales` passes without measuring: a later schedule of a
    /// test that the first one measured.
    pub skip_scales: bool,
    /// The choices a `for` test's inputs are made of (see [`inputs`]); `None`
    /// outside `ayu test`, where making one stops the program.
    pub choices: Option<Arc<inputs::Choices>>,
    /// A run of a case (SPEC §12.2): the place of its test among the tests
    /// with cases, which `run case` calls the body of.
    pub case: Option<u32>,
    /// The most instructions a thread may run (`ayu test --max-work`), in a
    /// runner that counts them ([`Runner::for_tests`]); `None` for no limit.
    pub max_work: Option<u64>,
    /// A debug run (SPEC §12.12): what the runtime writes for a person (a
    /// failed `assert_eq`, a log line) shows a `Detailed` value's detailed
    /// text. Only the module's global `ayu_debug` says so; what the program
    /// computes is the same either way.
    pub debug: bool,
    /// The run's hash seed (SPEC §4, "The hash seed"), written into every
    /// instance's `ayu_hash_seed` before any of its code runs: the same in
    /// all of them, since maps live in the shared memory and cross tasks.
    /// `None` leaves the module's own ([`crate::codegen::DEFAULT_HASH_SEED`]).
    /// `ayu run` and executables draw it once ([`run_hash_seed`]), `ayu
    /// test` derives it from the schedule seed ([`test_hash_seed`]), and a
    /// replay takes the recording's.
    pub hash_seed: Option<u64>,
    /// Run a module with threads on greent, which schedules its tasks as
    /// green threads (SPEC §8.4), unless something in the options needs a
    /// thread of the operating system for each task (see `greent::fits`).
    /// `ayu run` sets it ([`greent_selected`]).
    pub greent: bool,
    /// The mutation site the run makes active (`ayu test --mutate`), in a
    /// module with sites; `None` runs the code as written.
    pub mutant: Option<u32>,
}

impl RunOptions {
    /// Whether these options let a module with threads run on greent: it is
    /// asked for ([`RunOptions::greent`]), and nothing needs an OS thread
    /// per task (tracing, recording, the deterministic scheduler, ...).
    pub fn greent_fits(&self) -> bool {
        greent::options_fit(self)
    }
}

/// The environment variable that chooses a run's mode (SPEC §12.12):
/// `debug` or `release`, in any case. A flag of `ayu run` and `ayu test`
/// comes before it; an executable has no flags of its own, so it is how one
/// is run in the other mode than the one it was built with.
pub const MODE_VAR: &str = "AYU_MODE";

/// Whether a run is a debug run: what `AYU_MODE` says, if it says `debug`
/// or `release`, else `default` (as `AYU_LOG_LEVEL` does with a value it
/// does not know).
pub fn debug_from_env(default: bool) -> bool {
    match std::env::var(MODE_VAR)
        .map(|v| v.to_ascii_lowercase())
        .as_deref()
    {
        Ok("debug") => true,
        Ok("release") => false,
        _ => default,
    }
}

/// What the host writes into each instance's globals before any of its
/// code runs: the same for every instance of a run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Switches {
    /// A debug run (see [`RunOptions::debug`]).
    pub debug: bool,
    /// The run's hash seed (see [`RunOptions::hash_seed`]).
    pub hash_seed: Option<u64>,
    /// The active mutation site (see [`RunOptions::mutant`]).
    pub mutant: Option<u32>,
}

impl Switches {
    pub fn of(options: &RunOptions) -> Switches {
        Switches {
            debug: options.debug,
            hash_seed: options.hash_seed,
            mutant: options.mutant,
        }
    }

    /// The globals to set, by name: the debug switch (SPEC §12.12) for a
    /// debug run, the hash seed (SPEC §4, "The hash seed"), and the active
    /// mutation site. A module has each only if its code reads it; one
    /// that has none is set nothing.
    pub fn globals(self) -> impl Iterator<Item = (&'static str, Val)> {
        let debug = self
            .debug
            .then_some((crate::codegen::DEBUG_EXPORT, Val::I32(1)));
        let seed = self
            .hash_seed
            .map(|s| (crate::codegen::HASH_SEED_EXPORT, Val::I64(s as i64)));
        let mutant = self
            .mutant
            .map(|k| (crate::codegen::MUTANT_ACTIVE_EXPORT, Val::I64(i64::from(k))));
        debug.into_iter().chain(seed).chain(mutant)
    }
}

/// Adds the mutation sites `instance` reached to `into` (see
/// [`Host::mutants_reached`]).
pub(crate) fn add_reached<T>(
    instance: &wasmtime::Instance,
    store: &mut Store<T>,
    into: &mut Vec<u64>,
) {
    let mut i = 0;
    while let Some(g) = instance.get_global(
        &mut *store,
        &format!("{}{i}", crate::codegen::MUTANT_REACHED_EXPORT),
    ) {
        let bits = g.get(&mut *store).i64().unwrap_or(0) as u64;
        if into.len() <= i {
            into.resize(i + 1, 0);
        }
        into[i] |= bits;
        i += 1;
    }
}

/// Makes site `k` the mutant an instance runs (`ayu test --mutate`), in a
/// module with mutation sites; `None` runs none. Set it before the code
/// runs, in every instance of the run.
pub fn set_mutant(instance: &wasmtime::Instance, store: &mut Store<Host>, k: Option<u32>) {
    if let Some(g) = instance.get_global(&mut *store, crate::codegen::MUTANT_ACTIVE_EXPORT) {
        let _ = g.set(&mut *store, Val::I64(k.map_or(-1, i64::from)));
    }
}

/// The mutation sites an instance has run (`ayu test --mutate`): site `k`
/// is bit `k % 64` of element `k / 64`. Empty for a module without sites.
pub fn mutants_reached(instance: &wasmtime::Instance, store: &mut Store<Host>) -> Vec<u64> {
    let mut out = Vec::new();
    while let Some(g) = instance.get_global(
        &mut *store,
        &format!("{}{}", crate::codegen::MUTANT_REACHED_EXPORT, out.len()),
    ) {
        out.push(g.get(&mut *store).i64().unwrap_or(0) as u64);
    }
    out
}

/// Sets an instance's switches ([`Switches`]), those its module has.
pub(crate) fn set_switches(
    instance: &wasmtime::Instance,
    store: &mut Store<Host>,
    switches: Switches,
) {
    for (name, value) in switches.globals() {
        if let Some(g) = instance.get_global(&mut *store, name) {
            let _ = g.set(&mut *store, value);
        }
    }
}

/// The environment variable that fixes the hash seed of `ayu run`, `ayu
/// bench` and executables (SPEC §4, "The hash seed"), to measure a run
/// that does not change from one to the next. Its `AYU_DEBUG_` prefix says
/// it is not for production: a client that knows the seed can choose keys
/// that collide.
pub const HASH_SEED_VAR: &str = "AYU_DEBUG_HASH_SEED";

/// What a run says on stderr as it starts when [`HASH_SEED_VAR`] is set.
pub const HASH_SEED_WARNING: &str = "warning: AYU_DEBUG_HASH_SEED is set: maps are open to keys chosen to collide; not for production";

/// The hash seed of this process's run: [`HASH_SEED_VAR`] if it is set
/// (with [`HASH_SEED_WARNING`] on stderr), else 64 random bits from the
/// operating system. Drawn once: every call in the process gets the same,
/// so every instance of the run, on either runtime, gets the same. A value
/// of the variable that is not a 64-bit integer is an error.
pub fn run_hash_seed() -> Result<u64> {
    static SEED: std::sync::OnceLock<Result<u64, String>> = std::sync::OnceLock::new();
    SEED.get_or_init(|| match std::env::var(HASH_SEED_VAR) {
        Ok(v) => {
            let seed = parse_hash_seed(&v)?;
            eprintln!("{HASH_SEED_WARNING}");
            Ok(seed)
        }
        Err(std::env::VarError::NotPresent) => Ok(os_random_u64()),
        Err(std::env::VarError::NotUnicode(_)) => Err(format!(
            "{HASH_SEED_VAR} is a 64-bit integer, and it is not even text"
        )),
    })
    .clone()
    .map_err(|e| anyhow!("{e}"))
}

/// A value of [`HASH_SEED_VAR`]: a decimal integer of 64 bits, signed or not.
pub fn parse_hash_seed(v: &str) -> Result<u64, String> {
    let t = v.trim();
    t.parse::<u64>()
        .or_else(|_| t.parse::<i64>().map(|n| n as u64))
        .map_err(|_| format!("{HASH_SEED_VAR} is a 64-bit integer, not `{v}`"))
}

/// The hash seed of an `ayu test` run with schedule seed `seed` (SPEC
/// §8.5): fixed by it, so a test's run, its work counts included, is the
/// same every time, and `--seed` reproduces a failure with the seed it had.
/// SplitMix64's increment.
pub const GOLDEN_GAMMA: u64 = 0x9e37_79b9_7f4a_7c15;

/// SplitMix64's finalizer.
pub fn mix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Where `Random`'s stream starts in an `ayu test` run with schedule seed
/// `seed` (SPEC §8.5): fixed by it, on a stream of its own.
/// `reading`, or one past `last` if that is greater: a reading that never
/// repeats nor goes back (`unique_now_ns`, SPEC §6.1).
pub fn after_last(last: i64, reading: i64) -> i64 {
    reading.max(last.saturating_add(1))
}

pub fn test_random_seed(seed: u64) -> u64 {
    mix64(seed ^ 0xbb67_ae85_84ca_a73b)
}

pub fn test_hash_seed(seed: u64) -> u64 {
    // SplitMix64's finalizer over another stream than the scheduler's, so
    // the two numbers are not the same.
    let mut z = seed ^ 0x6a09_e667_f3bc_c909;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// 64 random bits from the operating system: `/dev/urandom` where there is
/// one, else the keys of std's `RandomState`, which it draws from the
/// operating system.
fn os_random_u64() -> u64 {
    use std::io::Read;
    let mut bytes = [0u8; 8];
    if std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .is_ok()
    {
        return u64::from_le_bytes(bytes);
    }
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(std::process::id().into());
    h.finish()
}

/// What `now_ns` gives when a run's time is virtual and nothing has slept:
/// 2026-01-01T00:00:00Z.
pub const VIRTUAL_EPOCH_NS: i64 = 1_767_225_600_000_000_000;

/// Instantiates `wasm` and calls the exported function `name` with `args`.
/// Returns the function's result (if any) and the host state.
#[cfg(feature = "runner")]
pub fn run(wasm: &[u8], name: &str, args: &[i64], echo: bool) -> Result<(Option<i64>, Host)> {
    run_with(
        wasm,
        name,
        args,
        RunOptions {
            echo,
            ..RunOptions::default()
        },
    )
}

/// Like [`run`], with options.
#[cfg(feature = "runner")]
pub fn run_with(
    wasm: &[u8],
    name: &str,
    args: &[i64],
    options: RunOptions,
) -> Result<(Option<i64>, Host)> {
    if greent::fits(wasm, &options) {
        return greent::run(wasm, name, args, options);
    }
    Runner::with_perf_map(wasm, options.perf_map)?.call(name, args, options)
}

/// A compiled module. Compiling is the expensive part, so one runner serves
/// many calls, each in a fresh instance.
pub struct Runner {
    core: Arc<Core>,
}

/// What every thread of a run shares: the compiled module and its host functions.
struct Core {
    engine: Engine,
    module: Module,
    linker: Linker<Host>,
    /// The module, for what [`explain`] reads from it: its sites. Code compiled
    /// ahead of time comes with a module of those custom sections alone.
    wasm: Arc<[u8]>,
    /// The module's shared memory import, if it uses threads (wasi-threads).
    shared_memory: Option<MemoryType>,
    /// The module imports `ayu:sched`: a test build whose threads run under
    /// the deterministic scheduler.
    sched: bool,
    /// The program's `[net]`, which its module carries (see [`crate::peers`]).
    peers: Option<Arc<crate::peers::NetLimits>>,
    /// The program's `[fs]`, which its module carries (see [`crate::dirs`]),
    /// as written: each run makes it canonical as it starts ([`fs_limits`]).
    fs: Option<Arc<crate::dirs::FsLimits>>,
    /// The program's `[process]`, which its module carries.
    procs: Option<Arc<crate::procs::Procs>>,
    /// The module has mutation sites (`ayu test --mutate`): what each run
    /// reached is read from it.
    mutants: bool,
}

/// The directories of `[fs]` as a run holds them: the program's and each
/// module's own, made canonical.
type FsResolved = crate::owners::Limits<crate::dirs::Resolved>;

/// The lists of the code that made the call `caller` is in (SPEC §12.5,
/// "Each module held to its own lists"): the program's, or when modules have
/// lists of their own, those of the innermost frame on the stack that is
/// the program's or a listed module's ([`crate::owners`]). Only then is the
/// stack read.
fn whose<T: Data, L: crate::owners::Owned>(
    caller: &Caller<'_, T>,
    limits: Option<Arc<crate::owners::Limits<L>>>,
) -> Option<Arc<L>> {
    let limits = limits?;
    let Some(owners) = limits.per_module() else {
        return Some(limits.program.clone());
    };
    let trace = wasmtime::WasmBacktrace::capture(caller);
    let module = owners.caller(trace.frames().iter().map(|f| f.func_name()));
    Some(limits.of(module))
}

/// The peers the code that made the call may listen on and connect to
/// ([`whose`]): `None` without `[net]`.
fn peers_for<T: Data>(caller: &mut Caller<'_, T>) -> Option<Arc<crate::peers::Peers>> {
    let limits = caller.data_mut().host().peers();
    whose(caller, limits)
}

/// The directories the code that made the call may read and write
/// ([`whose`]): `None` without `[fs]`, and in a replay.
fn fs_for<T: Data>(caller: &mut Caller<'_, T>) -> Option<Arc<crate::dirs::Resolved>> {
    let limits = caller.data_mut().host().fs();
    whose(caller, limits)
}

/// The program's `[fs]` as the host holds it for a run that starts now
/// (SPEC §12.5): each directory absolute, from the current directory, and
/// canonical; a directory that is not there stops the start. A replay
/// touches no file, so it neither needs the directories nor checks them.
fn fs_limits(
    dirs: Option<&crate::dirs::FsLimits>,
    replay: Option<&Arc<Replay>>,
) -> Result<Option<Arc<FsResolved>>> {
    match dirs {
        Some(d) if !replay.is_some_and(|r| r.is_replay()) => Ok(Some(Arc::new(
            d.try_map(crate::dirs::Dirs::resolve)
                .map_err(|e| anyhow!("{e}"))?,
        ))),
        _ => Ok(None),
    }
}

/// The imports of the program's `extern` functions: those of a module that
/// is not the runner's own. Each is one of `externs`; any other fails when
/// called, saying that this host does not provide it.
fn define_externs<T: Data>(
    linker: &mut Linker<T>,
    module: &Module,
    externs: Vec<HostFn>,
) -> Result<()> {
    let ours = |m: &str| {
        m.starts_with("ayu:")
            || m == "wasi"
            || m == "env"
            || m == crate::codegen::WAKE_MODULE
            || m == crate::codegen::SCHED_MODULE
            || m == crate::codegen::REPLAY_MODULE
            || m == crate::codegen::TRACE_MODULE
            || m == crate::why::MODULE
    };
    let mut externs: HashMap<(String, String), HostFn> = externs
        .into_iter()
        .map(|f| ((f.module.clone(), f.name.clone()), f))
        .collect();
    for import in module.imports() {
        let (m, name) = (import.module(), import.name());
        let wasmtime::ExternType::Func(ty) = import.ty() else {
            continue;
        };
        if ours(m) {
            continue;
        }
        let f = externs.remove(&(m.to_string(), name.to_string()));
        let shown = format!("extern \"{m}\" fn {name}");
        linker
            .func_new(m, name, ty, move |_, args, results| match &f {
                Some(f) => {
                    let out = (f.call)(args);
                    match (out, results.first_mut()) {
                        (Some(v), Some(r)) => *r = v,
                        (None, None) => {}
                        _ => {
                            return Err(wasmtime::Error::msg(format!(
                                "{shown}: the host gave a result of the wrong kind"
                            )));
                        }
                    }
                    Ok(())
                }
                None => Err(wasmtime::Error::msg(format!(
                    "{shown}: this host does not provide it"
                ))),
            })
            .map_err(|e| anyhow!("{e}"))?;
    }
    Ok(())
}

/// The type of the module's `env.memory` import, if it imports a shared memory.
fn shared_memory_import(module: &Module) -> Option<MemoryType> {
    module.imports().find_map(|i| match i.ty() {
        wasmtime::ExternType::Memory(m) if m.is_shared() => Some(m),
        _ => None,
    })
}

/// True if the module imports a shared memory (wasi-threads), with or without
/// `wasi.thread-spawn`.
pub fn uses_threads(wasm: &[u8]) -> bool {
    wasmparser::Parser::new(0).parse_all(wasm).any(|p| match p {
        Ok(wasmparser::Payload::ImportSection(r)) => r.into_imports().flatten().any(|i| {
            matches!(i.ty, wasmparser::TypeRef::Memory(m) if m.shared)
                || (i.module == "wasi" && i.name == "thread-spawn")
        }),
        _ => false,
    })
}

/// True if the module imports a function of `module`.
pub fn imports_module(wasm: &[u8], module: &str) -> bool {
    wasmparser::Parser::new(0).parse_all(wasm).any(|p| match p {
        Ok(wasmparser::Payload::ImportSection(r)) => {
            r.into_imports().flatten().any(|i| i.module == module)
        }
        _ => false,
    })
}

/// A host function for an `extern` function (§10.1): what a host that
/// embeds the runner provides. It gets the arguments and gives the result,
/// if the function has one.
pub struct HostFn {
    pub module: String,
    pub name: String,
    pub call: HostCall,
}

/// What a [`HostFn`] does: from the arguments to the result.
pub type HostCall = Box<dyn Fn(&[Val]) -> Option<Val> + Send + Sync>;

/// The engine's settings for a module, with threads or without.
///
/// Compiling ahead of time ([`precompile`]) and running that code
/// ([`Runner::precompiled`]) both build their engine here: Wasmtime loads
/// compiled code only into an engine whose settings match those it was
/// compiled with, and checks that they do.
pub fn engine_config(threaded: bool) -> Config {
    let mut config = Config::new();
    config.wasm_backtrace_max_frames(NonZeroUsize::new(MAX_FRAMES));
    own_code(&mut config);
    if threaded {
        // Shared memory is a tier 2 feature in Wasmtime, so it is opt-in.
        config.wasm_threads(true).shared_memory(true);
        // Lets the runner stop every thread when one fails or main returns.
        config.epoch_interruption(true);
    }
    config
}

/// Settings for code the Ayu compiler made from the program's own source, as
/// opposed to Wasm from elsewhere (SPEC §8.4).
///
/// Cranelift's Spectre hardening of memory accesses is off: it guards one
/// part of a process against code in another part, but here the program is
/// the whole process, as a Go or Rust binary is, and the hardening costs
/// about 9% on code that copies bytes (a bounds check before every
/// `memory.copy` and `memory.fill`). Plugins (SPEC §10.7), which run Wasm
/// someone else built, must get an engine of their own that keeps it.
///
/// On arm64, a constant that takes more than one instruction to make (a
/// 64-bit mask, say) is made once before a loop instead of in each round
/// (greent's `hoist_large_constants`): `results`, whose loop tests such
/// constants, takes 26% less time, and the other programs are level.
///
/// Without a compiler (`ayu-runner`) there is no Cranelift to set: such an
/// engine only loads code compiled with these settings by `ayu build --exe`.
#[cfg_attr(not(feature = "runner"), allow(unused_variables))]
pub(crate) fn own_code(config: &mut Config) {
    #[cfg(feature = "runner")]
    // SAFETY: both flags are boolean Cranelift settings that Wasmtime checks
    // when compiling, and changing them changes no Wasm semantics.
    unsafe {
        config.cranelift_flag_set("enable_heap_access_spectre_mitigation", "false");
        config.cranelift_flag_enable("hoist_large_constants");
    }
}

/// Compiles `wasm` ahead of time for `target` (a target triple, such as
/// `x86_64-unknown-linux-gnu`), for an executable (`ayu build --exe`).
/// Returns the code and whether the module uses threads, which decides the
/// engine's settings ([`engine_config`]).
///
/// The code uses only the features every CPU of the target has, not those of
/// the machine that compiles, so the executable runs on any of them.
#[cfg(feature = "runner")]
pub fn precompile(wasm: &[u8], target: &str) -> Result<(Vec<u8>, bool)> {
    let threaded = uses_threads(wasm);
    let mut config = engine_config(threaded);
    config
        .target(target)
        .map_err(|e| anyhow!("target {target}: {e}"))?;
    let engine = Engine::new(&config).map_err(|e| anyhow!("compiling for {target}: {e}"))?;
    let code = engine
        .precompile_module(wasm)
        .map_err(|e| anyhow!("invalid module: {e}"))?;
    Ok((code, threaded))
}

impl Runner {
    #[cfg(feature = "runner")]
    pub fn new(wasm: &[u8]) -> Result<Runner> {
        Self::with_perf_map(wasm, false)
    }

    /// A runner that provides `externs` to the program's `extern` functions.
    #[cfg(feature = "runner")]
    pub fn with_externs(wasm: &[u8], externs: Vec<HostFn>) -> Result<Runner> {
        Self::build(wasm, false, externs)
    }

    /// With `perf_map`, Wasmtime writes `/tmp/perf-<pid>.map`, which names the
    /// compiled code after the module's functions. `perf` (Linux), samply and
    /// eBPF-based profilers read it, so samples show Ayu function names.
    #[cfg(feature = "runner")]
    pub fn with_perf_map(wasm: &[u8], perf_map: bool) -> Result<Runner> {
        Self::build(wasm, perf_map, Vec::new())
    }

    /// A runner for `ayu test`: one that counts the instructions a thread
    /// runs, with fuel, for `assert_scales` and to stop a test that loops
    /// forever ([`RunOptions::max_work`]). Fuel slows the code a little
    /// (SPEC §12.2), so other commands run without it.
    #[cfg(feature = "runner")]
    pub fn for_tests(wasm: &[u8]) -> Result<Runner> {
        Self::configured(wasm, false, Vec::new(), true)
    }

    #[cfg(feature = "runner")]
    fn build(wasm: &[u8], perf_map: bool, externs: Vec<HostFn>) -> Result<Runner> {
        Self::configured(wasm, perf_map, externs, false)
    }

    #[cfg(feature = "runner")]
    fn configured(wasm: &[u8], perf_map: bool, externs: Vec<HostFn>, fuel: bool) -> Result<Runner> {
        let threaded = uses_threads(wasm);
        let mut config = engine_config(threaded);
        if fuel {
            config.consume_fuel(true);
        }
        if perf_map {
            config.profiler(wasmtime::ProfilingStrategy::PerfMap);
        }
        let engine = Engine::new(&config).map_err(|e| anyhow!("{e}"))?;
        // A perf map is written while compiling, so that run compiles afresh.
        let module = if perf_map {
            Module::new(&engine, wasm).map_err(|e| anyhow!("invalid module: {e}"))?
        } else {
            crate::phase("wasm compile", || cache::load_module(&engine, wasm))?
        };
        Self::link(engine, module, wasm.to_vec(), threaded, externs)
    }

    /// A runner for code that [`precompile`] wrote, for this target, with the
    /// engine settings of `threaded`. `sites` is a module with the custom
    /// sections of the one compiled (see `Core::wasm`).
    ///
    /// # Safety
    ///
    /// Wasmtime runs the code as it is: `code` must be what [`precompile`]
    /// wrote, not bytes from elsewhere. Wasmtime checks that it was compiled by
    /// this version of Wasmtime, for this platform and these settings, and
    /// refuses it otherwise; it cannot check that the code is what it claims.
    pub unsafe fn precompiled(code: &[u8], threaded: bool, sites: Vec<u8>) -> Result<Runner> {
        let engine = Engine::new(&engine_config(threaded)).map_err(|e| anyhow!("{e}"))?;
        // Safety: the caller's.
        let module = unsafe { Module::deserialize(&engine, code) }.map_err(|e| anyhow!("{e:#}"))?;
        Self::link(engine, module, sites, threaded, Vec::new())
    }

    /// Links the host's imports for `module`.
    fn link(
        engine: Engine,
        module: Module,
        wasm: Vec<u8>,
        threaded: bool,
        externs: Vec<HostFn>,
    ) -> Result<Runner> {
        let mut linker = Linker::<Host>::new(&engine);
        // The imports every module may use.
        stdio::link(&mut linker)?;
        term::link(&mut linker)?;
        process::link(&mut linker)?;
        signal::link(&mut linker)?;
        net::link(&mut linker)?;
        dom::link(&mut linker)?;
        sys::link(&mut linker)?;
        crypto::link(&mut linker)?;
        jsonskip::link(&mut linker)?;
        bench::link(&mut linker)?;
        scale::link(&mut linker)?;
        counting::link(&mut linker)?;
        inputs::link(&mut linker)?;
        fs::link(&mut linker)?;
        db::link(&mut linker)?;
        log::link(&mut linker)?;
        tracing::link(&mut linker)?;
        hooks::link_trace(&mut linker)?;
        // Those of some builds only.
        if threaded {
            threads::link(&mut linker)?;
        }
        let shared_memory = shared_memory_import(&module);
        let sched = module
            .imports()
            .any(|i| i.module() == crate::codegen::SCHED_MODULE);
        if sched {
            sched::link(&mut linker)?;
        }
        if module.imports().any(|i| i.module() == cases::MODULE) {
            cases::link(&mut linker)?;
        }
        if module
            .imports()
            .any(|i| i.module() == crate::codegen::REPLAY_MODULE)
        {
            record::link(&mut linker)?;
        }
        if module.imports().any(|i| i.module() == crate::why::MODULE) {
            hooks::link_why(&mut linker)?;
        }
        // The program's own `extern` functions.
        define_externs(&mut linker, &module, externs)?;
        // A program with limits it cannot read does not run without them.
        let peers = crate::peers::limits_in_module(&wasm)
            .map_err(|e| anyhow!("{e}"))?
            .map(Arc::new);
        let fs = crate::dirs::limits_in_module(&wasm)
            .map_err(|e| anyhow!("{e}"))?
            .map(Arc::new);
        let procs = crate::procs::Procs::of_module(&wasm)
            .map_err(|e| anyhow!("{e}"))?
            .map(Arc::new);
        let mutants = module
            .exports()
            .any(|e| e.name() == crate::codegen::MUTANT_ACTIVE_EXPORT);
        Ok(Runner {
            core: Arc::new(Core {
                engine,
                module,
                linker,
                wasm: wasm.into(),
                shared_memory,
                sched,
                peers,
                fs,
                procs,
                mutants,
            }),
        })
    }

    /// Calls the exported function `name` in a fresh instance. In a module with
    /// threads, the call ends when `name` returns: tasks still running are
    /// stopped, as when a Go program's `main` returns. A failure in any task
    /// fails the whole call.
    pub fn call(
        &self,
        name: &str,
        args: &[i64],
        options: RunOptions,
    ) -> Result<(Option<i64>, Host)> {
        self.call_rounds(name, args, options, 0)
    }

    /// [`Runner::call`] of a `bench` block, whose `measure` runs its body
    /// `rounds` times (at least once).
    fn call_rounds(
        &self,
        name: &str,
        args: &[i64],
        options: RunOptions,
        rounds: i64,
    ) -> Result<(Option<i64>, Host)> {
        let core = &self.core;
        let fs = fs_limits(core.fs.as_deref(), options.replay.as_ref())?;
        let test_run = options
            .virtual_time
            .then(|| Arc::new(cases::TestRun::default()));
        let mut store = Store::new(
            &core.engine,
            Host {
                echo: options.echo,
                trace: options.trace.then(Recording::start),
                replay: options.replay.clone(),
                args: options.args.clone(),
                listening: options.listening.clone(),
                why: options.why.clone(),
                bench: Measured {
                    rounds,
                    ..Measured::default()
                },
                virtual_clock: options.virtual_time.then(Default::default),
                test_run: test_run.clone(),
                test_random: options.virtual_time.then(|| {
                    Arc::new(std::sync::atomic::AtomicU64::new(test_random_seed(
                        options.seed.unwrap_or(1),
                    )))
                }),
                peers: core.peers.clone(),
                fs: fs.clone(),
                procs: core.procs.clone(),
                ..Host::default()
            },
        );
        scale::fill(&mut store, options.max_work);
        store.data_mut().scale.skip = options.skip_scales;
        store.data_mut().inputs = inputs::Generated::new(options.choices.clone());
        store.data_mut().case = options.case.map(|test| cases::Run {
            wasm: core.wasm.clone(),
            test,
            ..cases::Run::default()
        });
        let threads = match &core.shared_memory {
            None => None,
            Some(ty) => {
                let memory =
                    SharedMemory::new(&core.engine, ty.clone()).map_err(|e| anyhow!("{e}"))?;
                let mut linker = core.linker.clone();
                linker
                    .define(&store, "env", "memory", memory.clone())
                    .map_err(|e| anyhow!("{e}"))?;
                shutdown::keep_memory(&memory);
                let stopping = Arc::new(AtomicBool::new(false));
                threads::interrupt_on_stop(&mut store, stopping.clone());
                Some(Arc::new(Threads {
                    core: core.clone(),
                    linker,
                    echo: options.echo,
                    output: Mutex::new(Vec::new()),
                    failure: Mutex::new(None),
                    memory: memory.clone(),
                    traps: Mutex::new(Vec::new()),
                    stopping,
                    handles: Mutex::new(Vec::new()),
                    next_tid: AtomicI32::new(1),
                    recordings: Mutex::new(Vec::new()),
                    sched: core.sched.then(|| match &options.path {
                        Some(p) => Arc::new(Sched::along(p.clone())),
                        None => Arc::new(Sched::new(options.seed.unwrap_or(1))),
                    }),
                    replay: options.replay.clone(),
                    args: options.args.clone(),
                    test_run: test_run.clone(),
                    listening: options.listening.clone(),
                    why: options.why.clone(),
                    max_work: options.max_work,
                    switches: Switches::of(&options),
                    mutants_reached: Mutex::new(Vec::new()),
                    fs,
                }))
            }
        };
        store.data_mut().threads = threads.clone();
        // The admin server's `/readyz` calls the program's readiness check
        // while `main` runs (SPEC §12.9); a recorded run has none.
        let ready = ready::register(&core.module, options.replay.is_some(), threads.as_ref());
        let linker = threads.as_ref().map_or(&core.linker, |t| &t.linker);
        let instance = linker
            .instantiate(&mut store, &core.module)
            .map_err(|e| anyhow!("{e}"))?;
        if options.trace
            && let Some(g) = instance.get_global(&mut store, "ayu_trace")
        {
            g.set(&mut store, Val::I32(1)).map_err(|e| anyhow!("{e}"))?;
        }
        set_switches(&instance, &mut store, Switches::of(&options));
        let func = instance.get_func(&mut store, name).with_context(|| {
            format!("no exported function named '{name}' (did you mark it `pub`?)")
        })?;

        let ty = func.ty(&store);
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
        let mut outputs: Vec<Val> = ty.results().map(|_| Val::I64(0)).collect();
        let result = func.call(&mut store, &inputs, &mut outputs);
        if core.mutants {
            let mut reached = std::mem::take(&mut store.data_mut().mutants_reached);
            add_reached(&instance, &mut store, &mut reached);
            store.data_mut().mutants_reached = reached;
        }
        // A `test_once` the run began and did not end is the next run's.
        cases::release(store.data_mut());
        // The main task has ended: a transaction it left open rolls back.
        crate::db::end_task(store.data().task.0);
        fs::end_task(store.data().task.0);
        http::end_task(store.data().task.0);
        if ready {
            ready::unregister();
        }

        let mut failure = None;
        if let Some(t) = &threads {
            // A deadlock ended the call with an error in a scheduling point.
            failure = t.sched.as_ref().and_then(|s| s.deadlock());
            t.finish();
            if failure.is_none() {
                failure = t.failure.lock().unwrap().take();
            } else {
                t.failure.lock().unwrap().take();
            }
            store.data_mut().output = std::mem::take(&mut *t.output.lock().unwrap());
            for (i, bits) in t.mutants_reached.lock().unwrap().iter().enumerate() {
                let reached = &mut store.data_mut().mutants_reached;
                if reached.len() <= i {
                    reached.resize(i + 1, 0);
                }
                reached[i] |= bits;
            }
            if let Some(rec) = &mut store.data_mut().trace {
                rec.threads = std::mem::take(&mut *t.recordings.lock().unwrap());
            }
        }
        if let Err(e) = &result
            && failure.is_none()
        {
            // A trap in a task, thrown again in this thread.
            let trapped = instance
                .get_global(&mut store, "ayu_fail")
                .and_then(|g| g.get(&mut store).i32())
                == Some(crate::codegen::TRAP_SITE);
            let scale = &mut store.data_mut().scale;
            let out_of_fuel =
                e.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::OutOfFuel);
            let scaled = scale
                .failure
                .take()
                .or_else(|| out_of_fuel.then(|| scale.stopped()).flatten());
            failure = match threads.as_ref().and_then(|t| t.trap()) {
                Some(msg) if trapped => Some(format!("a spawned task failed: {msg}")),
                _ => match scaled {
                    Some(why) => Some(scale::failed(&why, e)),
                    None => match scale::out_of_work(e, store.data()) {
                        Some(m) => Some(format!("the test {m}")),
                        None => Some(explain(&core.wasm, &instance, &mut store, e)),
                    },
                },
            };
        }
        let pages = match instance.get_export(&mut store, "memory") {
            Some(wasmtime::Extern::Memory(m)) => m.size(&store),
            Some(wasmtime::Extern::SharedMemory(m)) => m.size(),
            _ => 0,
        };
        let work = scale::work_of(&store);
        let mut host = store.into_data();
        host.work = work;
        host.memory_pages = pages;
        host.threads = None;
        if let Some(message) = failure {
            return Err(Failure { message, host }.into());
        }
        let result = outputs.first().map(|v| match v {
            Val::I32(x) => *x as i64,
            Val::I64(x) => *x,
            other => panic!("unexpected result value {other:?}"),
        });
        Ok((result, host))
    }
}
