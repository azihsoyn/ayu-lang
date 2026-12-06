//! Runs compiled modules with Wasmtime and provides the host builtins.

use crate::replay::{Arg, Asked, Outcome, Replay};
use crate::sched::Sched;
use crate::trace::Recording;
use anyhow::{Context, Result, anyhow, bail};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::num::NonZeroUsize;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use wasmtime::{
    Caller, Config, Engine, Instance, Linker, MemoryType, Module, ProfilingStrategy, SharedMemory,
    Store, Val, ValType,
};

/// How many frames a trap's call path may record. Capturing happens only on a
/// trap, so a large limit costs nothing on normal runs.
const MAX_FRAMES: usize = 100_000;

/// One value a program printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Int(i64),
    Str(String),
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Int(n) => write!(f, "{n}"),
            Value::Str(s) => f.write_str(s),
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
            Value::Str(s) => crate::json::quote(s),
        }
    }
}

/// Reads the string object at `ptr` from the module's exported memory:
/// `[0] len | [4..] bytes`.
fn read_string(
    caller: &mut impl wasmtime::AsContextMut,
    memory: Option<wasmtime::Extern>,
    ptr: i64,
) -> Option<String> {
    let bytes = read_object(caller, memory, ptr, 4)?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Reads the bytes of an object at `ptr` whose length is at `[0]` and whose
/// bytes start at `[start]`: 4 for a string, 8 for `Bytes`.
fn read_object(
    caller: &mut impl wasmtime::AsContextMut,
    memory: Option<wasmtime::Extern>,
    ptr: i64,
    start: usize,
) -> Option<Vec<u8>> {
    let ptr = usize::try_from(ptr).ok()?;
    let bytes: Vec<u8> = match memory? {
        wasmtime::Extern::Memory(m) => {
            let data = m.data(&*caller);
            let len = u32::from_le_bytes(data.get(ptr..ptr + 4)?.try_into().ok()?) as usize;
            data.get(ptr + start..ptr + start + len)?.to_vec()
        }
        wasmtime::Extern::SharedMemory(m) => {
            let data = m.data();
            // SAFETY: a string is immutable once built, and the thread passing
            // it finished writing it before the call.
            let cell = |i: usize| data.get(i).map(|c| unsafe { *c.get() });
            let len =
                u32::from_le_bytes([cell(ptr)?, cell(ptr + 1)?, cell(ptr + 2)?, cell(ptr + 3)?])
                    as usize;
            (ptr + start..ptr + start + len)
                .map(cell)
                .collect::<Option<Vec<u8>>>()?
        }
        _ => return None,
    };
    Some(bytes)
}

/// Host state: everything the program printed, in order, and the trace.
#[derive(Debug, Default)]
pub struct Host {
    pub output: Vec<Value>,
    /// The size of linear memory when the call ended, in 64 KiB pages.
    pub memory_pages: u64,
    pub echo: bool,
    /// Trace events, when tracing was requested.
    pub trace: Option<Recording>,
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
    /// The string the last `Env` or `Fs` call left for `take` (see
    /// `Builtin::takes`).
    pending: Vec<u8>,
    /// The log of an `ayu why` build, and this thread's calls in it.
    pub why: Option<Arc<crate::why::Log>>,
    why_thread: crate::why::Thread,
}

impl Host {
    fn thread(&self) -> &str {
        if self.name.is_empty() {
            "0"
        } else {
            &self.name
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
    /// The log the `ayu:why` hooks of a module built for `ayu why` write.
    pub why: Option<Arc<crate::why::Log>>,
}

/// Instantiates `wasm` and calls the exported function `name` with `args`.
/// Returns the function's result (if any) and the host state.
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
pub fn run_with(
    wasm: &[u8],
    name: &str,
    args: &[i64],
    options: RunOptions,
) -> Result<(Option<i64>, Host)> {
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
    wasm: Vec<u8>,
    /// The module's shared memory import, if it uses threads (wasi-threads).
    shared_memory: Option<MemoryType>,
    /// The module imports `ayu:sched`: a test build whose threads run under
    /// the deterministic scheduler.
    sched: bool,
}

/// State shared by the threads of one call.
struct Threads {
    core: Arc<Core>,
    /// The core linker plus this call's shared memory.
    linker: Linker<Host>,
    echo: bool,
    output: Mutex<Vec<Value>>,
    /// The first failure in a spawned task.
    failure: Mutex<Option<String>>,
    /// The shared memory, to record a task that stopped on a trap.
    memory: SharedMemory,
    /// Why tasks stopped on a Wasm trap, first first: they failed with
    /// [`codegen::TRAP_SITE`], which names no site of the program.
    traps: Mutex<Vec<String>>,
    /// Set when the run is ending: no new threads start.
    stopping: AtomicBool,
    handles: Mutex<Vec<JoinHandle<()>>>,
    next_tid: AtomicI32,
    /// Trace recordings of the threads that have ended.
    recordings: Mutex<Vec<Recording>>,
    /// The deterministic scheduler, in test builds.
    sched: Option<Arc<Sched>>,
    replay: Option<Arc<Replay>>,
    args: Arc<Vec<String>>,
    why: Option<Arc<crate::why::Log>>,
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
                why: self.why.clone(),
                name,
                ..Host::default()
            },
        );
        let failure = self.run_in(&mut store, tid, arg);
        // The task has ended: a transaction it left open rolls back.
        crate::db::end_thread();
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
        store.set_epoch_deadline(1);
        store.epoch_deadline_trap();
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
        if let Some(s) = &self.sched
            && s.wait_turn(tid as u32).is_err()
        {
            return None;
        }
        let result = instance
            .get_typed_func::<(i32, i32), ()>(&mut store, "wasi_thread_start")
            .and_then(|start| start.call(&mut store, (tid, arg)));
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
            // Interrupted, or stopped while waiting in a replay.
            Err(_) if self.stopping.load(Ordering::SeqCst) => {
                Some("stopped because the run ended".to_string())
            }
            Err(_) if self.sched.as_ref().is_some_and(|s| s.is_aborted()) => Some(
                self.sched
                    .as_ref()
                    .and_then(|s| s.deadlock())
                    .unwrap_or_else(|| "stopped because the run ended".to_string()),
            ),
            Err(e) => {
                let msg = explain(&self.core.wasm, &instance, store, &e);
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
        use crate::codegen::{HDR_RC, HEADER, TASK_SITE, TASK_STATE, TRAP_SITE};
        use std::sync::atomic::AtomicI32;
        let data = self.memory.data();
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
        // The thread's own reference, which it would have dropped. Its
        // memory is not freed: the task's result was never written.
        rc.fetch_sub(1, Ordering::SeqCst);
        let addr = u64::try_from(i64::from(task) + i64::from(TASK_STATE)).unwrap_or(0);
        let _ = self.memory.atomic_notify(addr, u32::MAX);
        true
    }

    /// Why the first task that stopped on a trap did, for a failure with
    /// [`crate::codegen::TRAP_SITE`].
    fn trap(&self) -> Option<String> {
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
    fn finish(&self) {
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

/// The imports of the program's `extern` functions: those of a module that
/// is not the runner's own. Each is one of `externs`; any other fails when
/// called, saying that this host does not provide it.
fn define_externs(linker: &mut Linker<Host>, module: &Module, externs: Vec<HostFn>) -> Result<()> {
    let ours = |m: &str| {
        m.starts_with("ayu:")
            || m == "wasi"
            || m == "env"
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

/// The deterministic scheduler and the calling thread's id, in a test build
/// with threads.
fn sched_of(caller: &Caller<'_, Host>) -> Option<(Arc<Sched>, u32)> {
    let h = caller.data();
    Some((h.threads.as_ref()?.sched.clone()?, h.tid))
}

/// The clock of deadlines (SPEC §8.2), in nanoseconds: since the first time
/// it was read, or the deterministic scheduler's virtual clock.
fn deadline_clock(sched: Option<&Sched>) -> i64 {
    static START: LazyLock<std::time::Instant> = LazyLock::new(std::time::Instant::now);
    match sched {
        Some(s) => s.now() as i64,
        None => START.elapsed().as_nanos() as i64,
    }
}

/// The host side of the `ayu:sched` imports (see [`crate::sched`]).
fn define_sched(linker: &mut Linker<Host>) -> Result<()> {
    let module = crate::codegen::SCHED_MODULE;
    linker
        .func_wrap(
            module,
            "wait",
            |mut caller: Caller<'_, Host>,
             addr: i32,
             expected: i64,
             offset: i32,
             wide: i32,
             what: i32|
             -> wasmtime::Result<()> {
                let Some((sched, me)) = sched_of(&caller) else {
                    return Ok(());
                };
                let at = (addr as u32).wrapping_add(offset as u32);
                let Some(wasmtime::Extern::SharedMemory(memory)) = caller.get_export("memory")
                else {
                    return Err(wasmtime::Error::msg("no shared memory"));
                };
                let data = memory.data();
                let value = match data.get(at as usize..at as usize + if wide != 0 { 8 } else { 4 })
                {
                    // SAFETY: the address is in bounds and aligned (the module
                    // waits only on naturally aligned fields), and the scheduler
                    // runs one thread at a time.
                    Some(cells) if wide != 0 => unsafe {
                        (*(cells[0].get() as *const std::sync::atomic::AtomicI64))
                            .load(Ordering::SeqCst)
                    },
                    Some(cells) => unsafe {
                        i64::from(
                            (*(cells[0].get() as *const std::sync::atomic::AtomicU32))
                                .load(Ordering::SeqCst),
                        )
                    },
                    None => return Err(wasmtime::Error::msg("wait outside memory")),
                };
                if value != expected {
                    return Ok(());
                }
                let doing = match what {
                    0 => "waits for a task to finish",
                    1 => "waits for a channel's lock",
                    2 => "waits to receive from an empty channel",
                    3 => "waits to send to a full channel",
                    4 => "waits for a receiver to take its value",
                    _ => "waits in a select for any of its channels",
                };
                let bt = wasmtime::WasmBacktrace::capture(&caller);
                let names = bt
                    .frames()
                    .iter()
                    .filter_map(|f| f.func_name())
                    .filter(|n| !n.starts_with("ayu.") && !n.starts_with("wasi"));
                let what = format!("{doing}{}", format_path(names));
                sched.block(me, at, what).map_err(wasmtime::Error::msg)
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    linker
        .func_wrap(
            module,
            "notify",
            |caller: Caller<'_, Host>, addr: i32, offset: i32| -> wasmtime::Result<()> {
                let Some((sched, me)) = sched_of(&caller) else {
                    return Ok(());
                };
                sched.wake((addr as u32).wrapping_add(offset as u32));
                sched.yield_now(me).map_err(wasmtime::Error::msg)
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    linker
        .func_wrap(
            module,
            "yield",
            |caller: Caller<'_, Host>| -> wasmtime::Result<()> {
                let Some((sched, me)) = sched_of(&caller) else {
                    return Ok(());
                };
                sched.yield_now(me).map_err(wasmtime::Error::msg)
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    linker
        .func_wrap(
            module,
            "idle",
            |caller: Caller<'_, Host>| -> wasmtime::Result<()> {
                let Some((sched, me)) = sched_of(&caller) else {
                    return Ok(());
                };
                sched.idle(me).map_err(wasmtime::Error::msg)
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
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
fn uses_threads(wasm: &[u8]) -> bool {
    wasmparser::Parser::new(0).parse_all(wasm).any(|p| match p {
        Ok(wasmparser::Payload::ImportSection(r)) => r.into_imports().flatten().any(|i| {
            matches!(i.ty, wasmparser::TypeRef::Memory(m) if m.shared)
                || (i.module == "wasi" && i.name == "thread-spawn")
        }),
        _ => false,
    })
}

/// Where compiled modules are kept between runs, once enabled.
static COMPILE_CACHE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Keeps the machine code Wasmtime compiles in `dir`, so running the same
/// module again skips compiling it (most of `ayu run`'s start-up time for a
/// large program). The CLI enables it; library users and tests do not.
pub fn enable_compile_cache(dir: std::path::PathBuf) {
    let _ = COMPILE_CACHE.set(dir);
}

/// The most bytes of compiled modules the cache keeps; the oldest go first.
const CACHE_BYTES: u64 = 512 << 20;

/// Cache writes still in progress (see [`finish_compile_cache`]).
static CACHE_WRITES: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());

/// Waits for compiled modules still being written to the cache. Call it
/// before the process exits.
pub fn finish_compile_cache() {
    let writes = std::mem::take(&mut *CACHE_WRITES.lock().unwrap());
    for w in writes {
        let _ = w.join();
    }
}

/// Compiles `wasm`, or loads it from the compile cache.
///
/// An entry is named by a hash of the module, the Wasmtime build and the
/// engine's settings, and holds a SHA-256 of its contents ahead of them, so a
/// damaged entry is compiled again rather than loaded.
fn load_module(engine: &Engine, wasm: &[u8]) -> Result<Module> {
    use sha2::{Digest, Sha256};
    use std::hash::{Hash, Hasher};
    let compile = || Module::new(engine, wasm).map_err(|e| anyhow!("invalid module: {e}"));
    let Some(dir) = COMPILE_CACHE.get() else {
        return compile();
    };
    let mut settings = std::hash::DefaultHasher::new();
    engine.precompile_compatibility_hash().hash(&mut settings);
    let mut key = Sha256::new();
    key.update(wasm);
    key.update(settings.finish().to_le_bytes());
    key.update(env!("CARGO_PKG_VERSION"));
    let name: String = key.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let path = dir.join(format!("{name}.cwasm"));
    if let Ok(bytes) = std::fs::read(&path)
        && bytes.len() > 32
        && Sha256::digest(&bytes[32..])[..] == bytes[..32]
        // Safety: the bytes are what `Module::serialize` wrote for this
        // Wasmtime build and settings (the name covers both), checked whole.
        && let Ok(module) = unsafe { Module::deserialize(engine, &bytes[32..]) }
    {
        return Ok(module);
    }
    let module = compile()?;
    // Stored while the program runs; `finish_compile_cache` waits for it.
    let stored = module.clone();
    let write = std::thread::spawn(move || {
        let Ok(code) = stored.serialize() else {
            return;
        };
        let mut bytes = Sha256::digest(&code).to_vec();
        bytes.extend_from_slice(&code);
        let tmp = dir.join(format!(".{name}.{}", std::process::id()));
        let ok = std::fs::create_dir_all(dir).is_ok()
            && std::fs::write(&tmp, &bytes).is_ok()
            && std::fs::rename(&tmp, &path).is_ok();
        if ok {
            prune_cache(dir);
        } else {
            let _ = std::fs::remove_file(&tmp);
        }
    });
    CACHE_WRITES.lock().unwrap().push(write);
    Ok(module)
}

/// Removes the oldest entries until the cache holds at most [`CACHE_BYTES`].
fn prune_cache(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let entries: Vec<_> = entries.filter_map(Result::ok).collect();
    // Writes cut short (a server stopped with ^C) leave a temporary file.
    let hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    for e in &entries {
        let stale = e.file_name().to_string_lossy().starts_with('.')
            && e.metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| t < hour_ago);
        if stale {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let mut files: Vec<(std::time::SystemTime, u64, std::path::PathBuf)> = entries
        .iter()
        .filter(|e| e.path().extension().is_some_and(|x| x == "cwasm"))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    for (_, len, path) in files {
        if total <= CACHE_BYTES {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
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

impl Runner {
    pub fn new(wasm: &[u8]) -> Result<Runner> {
        Self::with_perf_map(wasm, false)
    }

    /// A runner that provides `externs` to the program's `extern` functions.
    pub fn with_externs(wasm: &[u8], externs: Vec<HostFn>) -> Result<Runner> {
        Self::build(wasm, false, externs)
    }

    /// With `perf_map`, Wasmtime writes `/tmp/perf-<pid>.map`, which names the
    /// compiled code after the module's functions. `perf` (Linux), samply and
    /// eBPF-based profilers read it, so samples show Ayu function names.
    pub fn with_perf_map(wasm: &[u8], perf_map: bool) -> Result<Runner> {
        Self::build(wasm, perf_map, Vec::new())
    }

    fn build(wasm: &[u8], perf_map: bool, externs: Vec<HostFn>) -> Result<Runner> {
        let threaded = uses_threads(wasm);
        let mut config = Config::new();
        config.wasm_backtrace_max_frames(NonZeroUsize::new(MAX_FRAMES));
        if perf_map {
            config.profiler(ProfilingStrategy::PerfMap);
        }
        if threaded {
            // Shared memory is a tier 2 feature in Wasmtime, so it is opt-in.
            config.wasm_threads(true).shared_memory(true);
            // Lets the runner stop every thread when one fails or main returns.
            config.epoch_interruption(true);
        }
        let engine = Engine::new(&config).map_err(|e| anyhow!("{e}"))?;
        // A perf map is written while compiling, so that run compiles afresh.
        let module = if perf_map {
            Module::new(&engine, wasm).map_err(|e| anyhow!("invalid module: {e}"))?
        } else {
            crate::phase("wasm compile", || load_module(&engine, wasm))?
        };
        let mut linker = Linker::<Host>::new(&engine);
        linker
            .func_wrap(
                "ayu:stdio",
                "print",
                |mut caller: Caller<'_, Host>, v: i64| -> wasmtime::Result<()> {
                    print_line(&mut caller, Value::Int(v))
                },
            )
            .map_err(|e| anyhow!("{e}"))?;
        linker
            .func_wrap(
                "ayu:stdio",
                "print_str",
                |mut caller: Caller<'_, Host>, ptr: i32| -> wasmtime::Result<()> {
                    let memory = caller.get_export("memory");
                    let text =
                        read_string(&mut caller, memory, ptr as u32 as i64).unwrap_or_default();
                    print_line(&mut caller, Value::Str(text))
                },
            )
            .map_err(|e| anyhow!("{e}"))?;
        define_net(&mut linker)?;
        define_dom(&mut linker)?;
        define_io(&mut linker)?;
        for (name, enter) in [("enter", true), ("exit", false)] {
            linker
                .func_wrap(
                    crate::codegen::TRACE_MODULE,
                    name,
                    move |mut caller: Caller<'_, Host>, site: i32| {
                        if let Some(t) = &mut caller.data_mut().trace {
                            t.record(site as u32, enter);
                        }
                    },
                )
                .map_err(|e| anyhow!("{e}"))?;
        }
        if threaded {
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
                        let trace = caller.data().trace.as_ref().map(|r| r.spawned(tid as u32));
                        // Named by its place in the spawn tree, the same in a replay.
                        let parent = caller.data_mut();
                        parent.spawned += 1;
                        let name = format!("{}.{}", parent.thread(), parent.spawned);
                        let t = threads.clone();
                        let handle =
                            std::thread::spawn(move || t.run_thread(tid, arg, trace, name));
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
        }
        let shared_memory = shared_memory_import(&module);
        let sched = module
            .imports()
            .any(|i| i.module() == crate::codegen::SCHED_MODULE);
        if sched {
            define_sched(&mut linker)?;
        }
        if module
            .imports()
            .any(|i| i.module() == crate::codegen::REPLAY_MODULE)
        {
            define_replay(&mut linker)?;
        }
        if module.imports().any(|i| i.module() == crate::why::MODULE) {
            define_why(&mut linker)?;
        }
        define_externs(&mut linker, &module, externs)?;
        Ok(Runner {
            core: Arc::new(Core {
                engine,
                module,
                linker,
                wasm: wasm.to_vec(),
                shared_memory,
                sched,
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
        let core = &self.core;
        let mut store = Store::new(
            &core.engine,
            Host {
                echo: options.echo,
                trace: options.trace.then(Recording::start),
                replay: options.replay.clone(),
                args: options.args.clone(),
                why: options.why.clone(),
                ..Host::default()
            },
        );
        let threads = match &core.shared_memory {
            None => None,
            Some(ty) => {
                let memory =
                    SharedMemory::new(&core.engine, ty.clone()).map_err(|e| anyhow!("{e}"))?;
                let mut linker = core.linker.clone();
                linker
                    .define(&store, "env", "memory", memory.clone())
                    .map_err(|e| anyhow!("{e}"))?;
                if SIGNALS.load(Ordering::SeqCst) {
                    MEMORIES.lock().unwrap().push(memory.clone());
                }
                store.set_epoch_deadline(1);
                store.epoch_deadline_trap();
                Some(Arc::new(Threads {
                    core: core.clone(),
                    linker,
                    echo: options.echo,
                    output: Mutex::new(Vec::new()),
                    failure: Mutex::new(None),
                    memory: memory.clone(),
                    traps: Mutex::new(Vec::new()),
                    stopping: AtomicBool::new(false),
                    handles: Mutex::new(Vec::new()),
                    next_tid: AtomicI32::new(1),
                    recordings: Mutex::new(Vec::new()),
                    sched: core.sched.then(|| match &options.path {
                        Some(p) => Arc::new(Sched::along(p.clone())),
                        None => Arc::new(Sched::new(options.seed.unwrap_or(1))),
                    }),
                    replay: options.replay.clone(),
                    args: options.args.clone(),
                    why: options.why.clone(),
                }))
            }
        };
        store.data_mut().threads = threads.clone();
        // The admin server's `/readyz` calls the program's readiness check
        // while `main` runs (SPEC §12.9); a recorded run has none.
        let ready = READY_CHECKS.swap(false, Ordering::SeqCst)
            && options.replay.is_none()
            && core
                .module
                .exports()
                .any(|e| e.name() == crate::codegen::READY_EXPORT);
        if let (true, Some(t)) = (ready, &threads) {
            *READY.lock().unwrap() = Some(t.clone());
        }
        let linker = threads.as_ref().map_or(&core.linker, |t| &t.linker);
        let instance = linker
            .instantiate(&mut store, &core.module)
            .map_err(|e| anyhow!("{e}"))?;
        if options.trace
            && let Some(g) = instance.get_global(&mut store, "ayu_trace")
        {
            g.set(&mut store, Val::I32(1)).map_err(|e| anyhow!("{e}"))?;
        }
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
        // The main task has ended: a transaction it left open rolls back.
        crate::db::end_thread();
        if ready {
            *READY.lock().unwrap() = None;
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
            failure = match threads.as_ref().and_then(|t| t.trap()) {
                Some(msg) if trapped => Some(format!("a spawned task failed: {msg}")),
                _ => Some(explain(&core.wasm, &instance, &mut store, e)),
            };
        }
        let pages = match instance.get_export(&mut store, "memory") {
            Some(wasmtime::Extern::Memory(m)) => m.size(&store),
            Some(wasmtime::Extern::SharedMemory(m)) => m.size(),
            _ => 0,
        };
        let mut host = store.into_data();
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

/// A host function error with a formatted message.
macro_rules! err {
    ($($t:tt)*) => {
        wasmtime::Error::msg(format!($($t)*))
    };
}

/// Sockets of every run in this process, by handle (`Listener` and `Conn`
/// values). Handles are never reused, so a closed one stays invalid.
#[derive(Default)]
struct Sockets {
    next: i32,
    listeners: HashMap<i32, TcpListener>,
    conns: HashMap<i32, TcpStream>,
    /// Bytes read from a connection but not handed out yet: the start of a
    /// character that `read` will finish.
    pending: HashMap<i32, Vec<u8>>,
    /// When reads and writes on a connection stop waiting (`set_deadline`).
    deadlines: HashMap<i32, std::time::Instant>,
}

static SOCKETS: LazyLock<Mutex<Sockets>> = LazyLock::new(Mutex::default);

/// The signal that began a graceful shutdown, once one has.
static SHUTDOWN: Mutex<Option<&'static str>> = Mutex::new(None);

/// Whether this process handles the signals ([`handle_signals`]): then the
/// shared memories of its runs are kept, for a shutdown's grace period to
/// end by cancelling their tasks.
static SIGNALS: AtomicBool = AtomicBool::new(false);
static MEMORIES: Mutex<Vec<SharedMemory>> = Mutex::new(Vec::new());

/// How long the requests in flight have to finish after the first signal,
/// before their tasks are cancelled: `AYU_GRACE_MS`, or 25 seconds (within
/// Kubernetes's 30-second default, leaving time to clean up).
fn grace_period() -> std::time::Duration {
    let ms = std::env::var("AYU_GRACE_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(25_000);
    std::time::Duration::from_millis(ms)
}

/// Cancels every task of every run (SPEC §8.2): the end of a shutdown's
/// grace period. Their waits give `Err("cancelled")`.
fn cancel_every_task() {
    for memory in MEMORIES.lock().unwrap().iter() {
        let data = memory.data();
        let at = crate::codegen::SHUTDOWN_CELL as usize;
        if let Some(cells) = data.get(at..at + 4) {
            // SAFETY: an aligned i32 in bounds, which the guest reads atomically.
            unsafe { &*(cells[0].get() as *const std::sync::atomic::AtomicI32) }
                .store(1, Ordering::SeqCst);
        }
    }
}

/// Begins a graceful shutdown, because of `signal`: from now on `/readyz`
/// says "not ready" (SPEC §12.9). Returns whether a listener is open, which
/// a graceful shutdown needs; [`close_listeners`] ends the drain.
pub fn begin_shutdown(signal: &'static str) -> bool {
    *SHUTDOWN.lock().unwrap() = Some(signal);
    listener_open()
}

/// The signal a shutdown began with, once one has.
pub fn shutting_down() -> Option<&'static str> {
    *SHUTDOWN.lock().unwrap()
}

/// Whether the program has a listener open.
pub fn listener_open() -> bool {
    !SOCKETS.lock().unwrap().listeners.is_empty()
}

/// Whether the host's socket table, which every network call goes through,
/// can be taken within `wait`: the host is not wedged (liveness, SPEC §12.9).
pub fn host_responsive(wait: std::time::Duration) -> bool {
    let until = std::time::Instant::now() + wait;
    loop {
        match SOCKETS.try_lock() {
            Ok(_) => return true,
            Err(std::sync::TryLockError::Poisoned(_)) => return false,
            Err(std::sync::TryLockError::WouldBlock) => {}
        }
        if std::time::Instant::now() >= until {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// Closes every listener, so a server's `accept` loop ends and the requests
/// in flight finish (the program waits for its tasks).
fn close_listeners() {
    let listeners: Vec<TcpListener> = SOCKETS
        .lock()
        .unwrap()
        .listeners
        .drain()
        .map(|(_, l)| l)
        .collect();
    for l in &listeners {
        // An `accept` waiting on the listener holds a handle of its own:
        // a connection wakes it, and it finds the listener closed.
        if let Ok(mut addr) = l.local_addr() {
            if addr.ip().is_unspecified() {
                addr.set_ip(match addr.ip() {
                    std::net::IpAddr::V4(_) => std::net::Ipv4Addr::LOCALHOST.into(),
                    std::net::IpAddr::V6(_) => std::net::Ipv6Addr::LOCALHOST.into(),
                });
            }
            let _ = TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(500));
        }
    }
}

/// How long a stopping server keeps accepting before it closes its
/// listeners, for the platform to stop sending it requests:
/// `AYU_DRAIN_MS`, or 5 seconds with an admin port (`AYU_ADMIN_PORT`) and
/// none without one. Never past the grace period.
fn drain_delay(grace: std::time::Duration) -> std::time::Duration {
    let ms = std::env::var("AYU_DRAIN_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(if crate::admin::port().is_some() {
            5_000
        } else {
            0
        });
    std::time::Duration::from_millis(ms).min(grace)
}

/// Whether a run registers its readiness check for `/readyz` (SPEC §12.9):
/// set by the admin server, and not under `--record`.
static READY_CHECKS: AtomicBool = AtomicBool::new(false);

/// The run whose readiness check `/readyz` calls, while its `main` runs.
static READY: Mutex<Option<Arc<Threads>>> = Mutex::new(None);

/// Lets the run that starts next give `/readyz` its readiness check.
pub fn enable_ready_checks() {
    READY_CHECKS.store(true, Ordering::SeqCst);
}

/// Whether the running program has a readiness check (`@health(ready)`).
pub fn has_ready_check() -> bool {
    READY.lock().unwrap().is_some()
}

/// Calls the program's readiness check, `@health(ready)`, on this thread,
/// in an instance of its own that shares the run's memory, as a spawned
/// task's thread does. Its `Result` is read and dropped here. `None` when
/// the program has none, or its run has ended.
pub fn call_ready_check() -> Option<Result<(), String>> {
    let threads = READY.lock().unwrap().clone()?;
    if threads.stopping.load(Ordering::SeqCst) {
        return None;
    }
    let tid = threads.next_tid.fetch_add(1, Ordering::SeqCst);
    let mut store = Store::new(
        &threads.core.engine,
        Host {
            echo: threads.echo,
            threads: Some(threads.clone()),
            tid: tid as u32,
            args: threads.args.clone(),
            name: "ready".into(),
            ..Host::default()
        },
    );
    // The end of the run interrupts it, as it does a task.
    store.set_epoch_deadline(1);
    store.epoch_deadline_trap();
    let result = (|| {
        let instance = threads
            .linker
            .instantiate(&mut store, &threads.core.module)
            .map_err(|e| format!("the readiness check could not start: {e}"))?;
        let check = instance
            .get_typed_func::<(), i32>(&mut store, crate::codegen::READY_EXPORT)
            .map_err(|e| format!("the readiness check could not start: {e}"))?;
        let r = match check.call(&mut store, ()) {
            Ok(r) => r,
            Err(e) => {
                let why = explain(&threads.core.wasm, &instance, &mut store, &e);
                return Err(format!("the readiness check failed: {why}"));
            }
        };
        // `Result[(), String]`: `[0] tag (0 Ok, 1 Err) | [8] the error`.
        let data = threads.memory.data();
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
                let memory = instance.get_export(&mut store, "memory");
                let text = word(at + crate::typeck::ENUM_HEADER as usize)
                    .and_then(|p| read_string(&mut store, memory, i64::from(p)));
                Err(text.unwrap_or_else(|| "the readiness check gave Err".into()))
            }
        };
        if let Ok(drop) =
            instance.get_typed_func::<i32, ()>(&mut store, crate::codegen::READY_DROP_EXPORT)
        {
            let _ = drop.call(&mut store, r);
        }
        outcome
    })();
    // A transaction the check left open rolls back.
    crate::db::end_thread();
    Some(result)
}

/// Why `accept` found listener `h` closed.
fn closed_listener() -> String {
    match *SHUTDOWN.lock().unwrap() {
        Some(signal) => format!("accept: the listener was closed: the program got {signal}"),
        None => "accept: the listener was closed".to_string(),
    }
}

/// Handles SIGTERM, SIGINT (^C), SIGHUP and SIGQUIT for `ayu run` and an
/// executable. The first one begins a graceful shutdown ([`begin_shutdown`])
/// if a listener is open: the listeners close after the drain delay, and the
/// tasks are cancelled at the end of the grace period; otherwise, and on a second one, the process exits at
/// once, with the status a shell gives a signal (128 + its number), after
/// `before_exit`.
#[cfg(unix)]
pub fn handle_signals(before_exit: impl Fn() + Send + 'static) {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGQUIT, SIGTERM};
    let Ok(mut signals) = signal_hook::iterator::Signals::new([SIGTERM, SIGINT, SIGHUP, SIGQUIT])
    else {
        return;
    };
    SIGNALS.store(true, Ordering::SeqCst);
    std::thread::spawn(move || {
        let mut stopping = false;
        for signal in signals.forever() {
            let name = match signal {
                SIGTERM => "SIGTERM",
                SIGINT => "SIGINT",
                SIGHUP => "SIGHUP",
                _ => "SIGQUIT",
            };
            if !stopping && begin_shutdown(name) {
                stopping = true;
                let grace = grace_period();
                let drain = drain_delay(grace);
                // Each line is written before the listeners close: closing
                // them ends the server's `accept` loop, and the process may
                // exit before a line written after that.
                if drain.is_zero() {
                    eprintln!(
                        "\n{name}: stopping: closing the listeners; the requests in flight finish, or are cancelled after {} ms (AYU_GRACE_MS; another signal stops at once)",
                        grace.as_millis()
                    );
                    close_listeners();
                } else {
                    eprintln!(
                        "\n{name}: stopping: not ready; the listeners close after {} ms (AYU_DRAIN_MS), and the requests in flight finish, or are cancelled {} ms after the signal (AYU_GRACE_MS; another signal stops at once)",
                        drain.as_millis(),
                        grace.as_millis()
                    );
                }
                std::thread::spawn(move || {
                    if !drain.is_zero() {
                        std::thread::sleep(drain);
                        eprintln!("{name}: the drain is over: closing the listeners");
                        close_listeners();
                    }
                    std::thread::sleep(grace - drain);
                    eprintln!(
                        "{name}: the grace period is over: cancelling the requests in flight"
                    );
                    cancel_every_task();
                });
                continue;
            }
            before_exit();
            std::process::exit(128 + signal);
        }
    });
}

#[cfg(not(unix))]
pub fn handle_signals(_before_exit: impl Fn() + Send + 'static) {}

impl Sockets {
    fn add_conn(&mut self, c: TcpStream) -> i32 {
        self.next += 1;
        self.conns.insert(self.next, c);
        self.next
    }

    /// A handle of its own to connection `h`, so that blocking calls run
    /// without holding the table's lock.
    fn conn(h: i32) -> wasmtime::Result<TcpStream> {
        let table = SOCKETS.lock().unwrap();
        let c = table
            .conns
            .get(&h)
            .ok_or_else(|| err!("use of a closed connection"))?;
        c.try_clone().map_err(|e| err!("{e}"))
    }

    /// Runs `op`, a read or a write (`what`) on `conn` (connection `h`),
    /// until it gives something other than a time-out: up to the
    /// connection's deadline (an error once that has passed), in slices in
    /// a task that can be cancelled, whose cancellation ends it (SPEC §8.2).
    fn wait<T>(
        h: i32,
        what: &str,
        conn: &TcpStream,
        interrupt: &Interrupt,
        mut op: impl FnMut() -> std::io::Result<T>,
    ) -> Result<T, String> {
        use std::io::ErrorKind;
        loop {
            let deadline = SOCKETS.lock().unwrap().deadlines.get(&h).copied();
            let left = match deadline {
                None => None,
                Some(d) => match d.checked_duration_since(std::time::Instant::now()) {
                    Some(left) if !left.is_zero() => Some(left),
                    _ => return Err(deadline_passed(what)),
                },
            };
            let slice = match (left, interrupt.slice()) {
                (Some(left), Some(slice)) => Some(left.min(slice)),
                (left, slice) => left.or(slice),
            };
            let _ = conn.set_read_timeout(slice);
            let _ = conn.set_write_timeout(slice);
            match op() {
                Ok(v) => return Ok(v),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    if let Some(why) = interrupt.why() {
                        return Err(why);
                    }
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(format!("{what}: {e}")),
            }
        }
    }

    /// `conn.write(text)` and `conn.write_bytes(bytes)`: all of `bytes`.
    fn write(h: i32, bytes: &[u8], interrupt: &Interrupt) -> Result<(), String> {
        let conn = Sockets::conn(h).map_err(|e| e.to_string())?;
        let mut done = 0;
        while done < bytes.len() {
            let n = Sockets::wait(h, "write", &conn, interrupt, || {
                (&conn).write(&bytes[done..])
            })?;
            if n == 0 {
                return Err("write: the connection takes no more bytes".to_string());
            }
            done += n;
        }
        Ok(())
    }

    /// `listener.accept()`. It waits in slices, so that the listener's
    /// closing and the task's cancellation end it: the listener does not
    /// block (see [`listen_at`]).
    fn accept(l: i32, interrupt: &Interrupt) -> Result<i64, String> {
        use std::io::ErrorKind;
        let listener = Sockets::listener(l).map_err(|e| e.to_string())?;
        loop {
            match listener.accept() {
                Ok((c, _)) => {
                    // Some systems give it the listener's mode.
                    let _ = c.set_nonblocking(false);
                    let mut table = SOCKETS.lock().unwrap();
                    // Closed while waiting: by `close`, or a shutdown.
                    if !table.listeners.contains_key(&l) {
                        return Err(closed_listener());
                    }
                    return Ok(table.add_conn(c) as i64);
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
                Err(e) => return Err(format!("accept: {e}")),
            }
            if let Some(why) = interrupt.why() {
                return Err(why);
            }
            if !SOCKETS.lock().unwrap().listeners.contains_key(&l) {
                return Err(closed_listener());
            }
            wait_readable(&listener, std::time::Duration::from_millis(10));
        }
    }

    /// `conn.set_deadline(ms)`: reads and writes stop waiting `ms`
    /// milliseconds from now; 0 (or less) clears the deadline.
    fn set_deadline(h: i32, ms: i64) -> Result<(), String> {
        let mut table = SOCKETS.lock().unwrap();
        if !table.conns.contains_key(&h) {
            return Err("set_deadline: use of a closed connection".to_string());
        }
        if ms <= 0 {
            table.deadlines.remove(&h);
        } else {
            let at = std::time::Instant::now() + std::time::Duration::from_millis(ms as u64);
            table.deadlines.insert(h, at);
        }
        Ok(())
    }

    /// Reads from connection `h`: the bytes left over from the last call
    /// first, then at most what fills `cap`. Also says how many bytes came
    /// from the connection now (0 at the end of input).
    fn read(h: i32, cap: usize, interrupt: &Interrupt) -> Result<(Vec<u8>, usize), String> {
        let mut bytes = SOCKETS
            .lock()
            .unwrap()
            .pending
            .remove(&h)
            .unwrap_or_default();
        let start = bytes.len();
        if start >= cap {
            return Ok((bytes, 0));
        }
        let conn = Sockets::conn(h).map_err(|e| e.to_string())?;
        bytes.resize(cap, 0);
        let n = Sockets::wait(h, "read", &conn, interrupt, || {
            (&conn).read(&mut bytes[start..])
        })?;
        bytes.truncate(start + n);
        Ok((bytes, n))
    }

    /// `conn.read()`: UTF-8 text, never part of a character. A character cut
    /// off at the end waits for the next call. `""` at the end of input.
    /// `conn.read_bytes()`: whatever came, after what `read` left.
    fn read_bytes(h: i32, cap: usize, interrupt: &Interrupt) -> Result<Vec<u8>, String> {
        Sockets::read(h, cap, interrupt).map(|(bytes, _)| bytes)
    }

    fn read_text(h: i32, cap: usize, interrupt: &Interrupt) -> Result<Vec<u8>, String> {
        loop {
            let (mut bytes, n) = Sockets::read(h, cap, interrupt)?;
            match std::str::from_utf8(&bytes) {
                Ok(_) => return Ok(bytes),
                // A character cut off at the end: keep it for the next call.
                Err(e) if e.error_len().is_none() && (n > 0 || e.valid_up_to() > 0) => {
                    let rest = bytes.split_off(e.valid_up_to());
                    SOCKETS.lock().unwrap().pending.insert(h, rest);
                    if !bytes.is_empty() {
                        return Ok(bytes);
                    }
                    // Nothing whole yet: read on.
                }
                Err(_) => {
                    // Left for `read_bytes`.
                    SOCKETS.lock().unwrap().pending.insert(h, bytes);
                    return Err(
                        "read: the connection sent bytes that are not UTF-8 text; use read_bytes()"
                            .to_string(),
                    );
                }
            }
        }
    }

    fn listener(h: i32) -> wasmtime::Result<TcpListener> {
        let table = SOCKETS.lock().unwrap();
        let l = table
            .listeners
            .get(&h)
            .ok_or_else(|| err!("use of a closed listener"))?;
        l.try_clone().map_err(|e| err!("{e}"))
    }
}

/// The error of a read or write (`what`) that hit its connection's deadline.
fn deadline_passed(what: &str) -> String {
    format!("{what}: the connection's deadline passed")
}

/// Waits until `l` has a connection to accept, or `slice` has passed.
#[cfg(unix)]
fn wait_readable(l: &TcpListener, slice: std::time::Duration) {
    use std::os::fd::AsRawFd;
    let mut fd = libc::pollfd {
        fd: l.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `fd` is one valid `pollfd`, and `l` keeps its socket open.
    unsafe { libc::poll(&mut fd, 1, slice.as_millis() as libc::c_int) };
}

#[cfg(not(unix))]
fn wait_readable(_l: &TcpListener, slice: std::time::Duration) {
    std::thread::sleep(slice)
}

/// `listen(port)` (on localhost) and `listen_on(host, port)`: a listener's
/// handle. The listener does not block, so that `accept` can stop waiting.
fn listen_at(host: &str, port: i64) -> Outcome {
    outcome((|| {
        let port = u16::try_from(port).map_err(|_| format!("bad port {port}"))?;
        let addrs: Vec<std::net::SocketAddr> =
            std::net::ToSocketAddrs::to_socket_addrs(&(host, port))
                .map_err(|err| format!("listen on {host}:{port}: {err}"))?
                .collect();
        // The table is held from before the bind: once the port accepts
        // connections, a signal's `listener_open` sees the listener, and
        // the shutdown is graceful.
        let mut table = SOCKETS.lock().unwrap();
        let l = TcpListener::bind(&addrs[..])
            .map_err(|err| format!("listen on {host}:{port}: {err}"))?;
        l.set_nonblocking(true)
            .map_err(|err| format!("listen on {host}:{port}: {err}"))?;
        table.next += 1;
        let h = table.next;
        table.listeners.insert(h, l);
        Ok(h as i64)
    })())
}

/// Copies `bytes` into linear memory at `ptr`.
fn write_bytes(
    caller: &mut impl wasmtime::AsContextMut,
    memory: Option<wasmtime::Extern>,
    ptr: usize,
    bytes: &[u8],
) -> wasmtime::Result<()> {
    match memory {
        Some(wasmtime::Extern::Memory(m)) => {
            m.write(caller, ptr, bytes).map_err(|e| err!("{e}"))?
        }
        Some(wasmtime::Extern::SharedMemory(m)) => {
            let data = m.data();
            let cells = data
                .get(ptr..ptr + bytes.len())
                .ok_or_else(|| err!("read buffer out of bounds"))?;
            for (cell, b) in cells.iter().zip(bytes) {
                // SAFETY: the buffer is a string this thread just allocated;
                // no other thread can see it until the call returns.
                unsafe { *cell.get() = *b };
            }
        }
        _ => return Err(err!("the module has no memory")),
    }
    Ok(())
}

/// A function that tells whether the run is stopping, for waits in a replay.
fn stopper(caller: &Caller<'_, Host>) -> impl Fn() -> bool + use<> {
    let threads = caller.data().threads.clone();
    move || {
        threads
            .as_ref()
            .is_some_and(|t| t.stopping.load(Ordering::SeqCst))
    }
}

/// A capability call: made for real, recorded, or answered from a recording
/// (see [`crate::replay`]).
///
/// `asked` is what the call was asked, which a recording keeps so that a
/// replay notices a call asked something else (made only when recording or
/// replaying).
fn host_call(
    caller: &mut Caller<'_, Host>,
    call: &str,
    asked: impl FnOnce() -> Asked,
    real: impl FnOnce() -> Outcome,
) -> wasmtime::Result<Outcome> {
    match caller.data().replay.clone() {
        None => Ok(real()),
        Some(r) => {
            let thread = caller.data().thread().to_string();
            let stop = stopper(caller);
            r.call(&thread, call, &asked(), &stop, real)
                .map_err(|e| err!("{e}"))
        }
    }
}

/// What a call with no arguments was asked.
fn nothing() -> Asked {
    Asked::default()
}

/// A `Net` call (see [`host_call`]). Its error becomes the thread's `Net` error.
fn net_call(
    caller: &mut Caller<'_, Host>,
    call: &str,
    asked: impl FnOnce() -> Asked,
    real: impl FnOnce() -> Outcome,
) -> wasmtime::Result<Outcome> {
    let o = host_call(caller, call, asked, real)?;
    caller.data_mut().net_error = o.error.clone();
    Ok(o)
}

/// A call that may leave a string for `take` (see [`host_call`]): the
/// outcome's bytes.
fn leaving_call(
    caller: &mut Caller<'_, Host>,
    call: &str,
    asked: impl FnOnce() -> Asked,
    real: impl FnOnce() -> Outcome,
) -> wasmtime::Result<i64> {
    let o = host_call(caller, call, asked, real)?;
    caller.data_mut().pending = o.bytes;
    Ok(o.ret)
}

/// The outcome of a call that leaves `bytes` (its length is the result), or
/// fails with a message (left instead; the result is `-1 - length`).
fn left(r: Result<Vec<u8>, String>) -> Outcome {
    match r {
        Ok(bytes) => Outcome {
            ret: bytes.len() as i64,
            bytes,
            error: None,
        },
        Err(e) => Outcome {
            ret: -1 - e.len() as i64,
            bytes: e.into_bytes(),
            error: None,
        },
    }
}

/// The string argument at `ptr`.
fn string_arg(caller: &mut Caller<'_, Host>, ptr: i32) -> String {
    let memory = caller.get_export("memory");
    read_string(caller, memory, ptr as u32 as i64).unwrap_or_default()
}

/// The `Clock`, `Random`, `Env` and `Fs` imports. Every result is recorded,
/// and a replay answers from the recording: it reads no clock or file, and
/// writes none.
fn define_io(linker: &mut Linker<Host>) -> Result<()> {
    use std::time::{Duration, Instant};
    let e = |e: wasmtime::Error| anyhow!("{e}");
    fn value(ret: i64) -> Outcome {
        Outcome {
            ret,
            ..Outcome::default()
        }
    }
    linker
        .func_wrap(
            "ayu:clock",
            "now",
            move |mut caller: Caller<'_, Host>| -> wasmtime::Result<i64> {
                let o = host_call(&mut caller, "clock.now", nothing, || {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default();
                    value(now.as_millis() as i64)
                })?;
                Ok(o.ret)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:clock",
            "monotonic",
            move |mut caller: Caller<'_, Host>| -> wasmtime::Result<i64> {
                static START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
                let o = host_call(&mut caller, "clock.monotonic", nothing, || {
                    value(START.elapsed().as_nanos() as i64)
                })?;
                Ok(o.ret)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:clock",
            "sleep",
            |mut caller: Caller<'_, Host>, ms: i64| {
                // A replay does not wait: what the program saw next is recorded.
                if replaying(&caller) {
                    return;
                }
                let stop = stopper(&caller);
                let cancel = Cancel::of(&mut caller);
                // The deterministic scheduler's time is virtual: the thread
                // waits for the clock to reach its time, while others run.
                if let Some((sched, me)) = sched_of(&caller) {
                    let until = sched.now() + (ms.max(0) as u64).saturating_mul(1_000_000);
                    while !cancel.is_set() && sched.now() < until {
                        if sched.sleep(me, until).is_err() {
                            break;
                        }
                    }
                    return;
                }
                let until = Instant::now() + Duration::from_millis(ms.max(0) as u64);
                while !stop() && !cancel.is_set() {
                    let left = until.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        break;
                    }
                    std::thread::sleep(left.min(Duration::from_millis(10)));
                }
            },
        )
        .map_err(e)?;
    // A school's deadline, and whether one passed (SPEC §8.2). Not recorded:
    // they are not the program's own reads of the clock.
    linker
        .func_wrap(
            "ayu:clock",
            "deadline",
            |caller: Caller<'_, Host>, ms: i64| -> i64 {
                let sched = sched_of(&caller).map(|(s, _)| s);
                let at = deadline_clock(sched.as_deref())
                    .saturating_add(ms.max(0).saturating_mul(1_000_000))
                    .max(1); // 0 is no deadline
                if let Some(s) = sched {
                    s.add_deadline(at as u64);
                }
                at
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:clock",
            "passed",
            |caller: Caller<'_, Host>, at: i64| -> i32 {
                let sched = sched_of(&caller).map(|(s, _)| s);
                i32::from(deadline_clock(sched.as_deref()) >= at)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:random",
            "bits",
            move |mut caller: Caller<'_, Host>| -> wasmtime::Result<i64> {
                let o = host_call(&mut caller, "random.bits", nothing, || value(random_bits()))?;
                Ok(o.ret)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:env",
            "arg_count",
            move |mut caller: Caller<'_, Host>| -> wasmtime::Result<i64> {
                let n = caller.data().args.len() as i64;
                Ok(host_call(&mut caller, "env.arg_count", nothing, || value(n))?.ret)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:env",
            "arg",
            |mut caller: Caller<'_, Host>, i: i64| -> wasmtime::Result<i64> {
                let arg = usize::try_from(i)
                    .ok()
                    .and_then(|i| caller.data().args.get(i).cloned())
                    .unwrap_or_default();
                leaving_call(
                    &mut caller,
                    "env.arg",
                    || Asked::new(&[Arg::Int(i)]),
                    || left(Ok(arg.into_bytes())),
                )
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:env",
            "list",
            |mut caller: Caller<'_, Host>| -> wasmtime::Result<i64> {
                leaving_call(&mut caller, "env.list", nothing, || {
                    // Only what is UTF-8 text, as `String`s are; sorted, so
                    // the order is the same on every host.
                    let mut vars: Vec<(String, String)> = std::env::vars_os()
                        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
                        .collect();
                    vars.sort();
                    let text: Vec<String> = vars.into_iter().flat_map(|(k, v)| [k, v]).collect();
                    left(Ok(text.join("\0").into_bytes()))
                })
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:env",
            "lookup",
            |mut caller: Caller<'_, Host>, name: i32| -> wasmtime::Result<i64> {
                let name = string_arg(&mut caller, name);
                leaving_call(
                    &mut caller,
                    "env.lookup",
                    || Asked::new(&[Arg::Text(&name)]),
                    || match std::env::var(&name) {
                        Ok(v) => left(Ok(v.into_bytes())),
                        Err(_) => value(-1),
                    },
                )
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:fs",
            "read",
            |mut caller: Caller<'_, Host>, path: i32| -> wasmtime::Result<i64> {
                let path = string_arg(&mut caller, path);
                leaving_call(
                    &mut caller,
                    "fs.read",
                    || Asked::new(&[Arg::Text(&path)]),
                    || {
                        left(
                            std::fs::read(&path)
                                .map_err(|e| format!("{path}: {e}"))
                                .and_then(|b| match String::from_utf8(b) {
                                    Ok(s) => Ok(s.into_bytes()),
                                    Err(_) => Err(format!("{path}: not UTF-8 text")),
                                }),
                        )
                    },
                )
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:fs",
            "write",
            |mut caller: Caller<'_, Host>, path: i32, text: i32| -> wasmtime::Result<i64> {
                let path = string_arg(&mut caller, path);
                let text = string_arg(&mut caller, text);
                leaving_call(
                    &mut caller,
                    "fs.write",
                    || Asked::new(&[Arg::Text(&path)]).wrote(text.as_bytes()),
                    || match std::fs::write(&path, &text) {
                        Ok(()) => value(0),
                        Err(e) => left(Err(format!("{path}: {e}"))),
                    },
                )
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:fs",
            "exists",
            |mut caller: Caller<'_, Host>, path: i32| -> wasmtime::Result<i32> {
                let path = string_arg(&mut caller, path);
                let o = host_call(
                    &mut caller,
                    "fs.exists",
                    || Asked::new(&[Arg::Text(&path)]),
                    || value(std::path::Path::new(&path).exists() as i64),
                )?;
                Ok(o.ret as i32)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:fs",
            "list",
            |mut caller: Caller<'_, Host>, path: i32| -> wasmtime::Result<i64> {
                let path = string_arg(&mut caller, path);
                leaving_call(
                    &mut caller,
                    "fs.list",
                    || Asked::new(&[Arg::Text(&path)]),
                    || left(list_dir(&path)),
                )
            },
        )
        .map_err(e)?;
    // `Db`: pools and transactions are handles; every call leaves its rows
    // or its error (JSON) for `take`, and is recorded like the others.
    let db_left = |r: Result<i64, crate::db::DbError>| match r {
        Ok(n) => value(n),
        Err(e) => left(Err(e.text())),
    };
    linker
        .func_wrap(
            "ayu:db",
            "open",
            move |mut caller: Caller<'_, Host>, url: i32, options: i32| -> wasmtime::Result<i64> {
                let url = string_arg(&mut caller, url);
                let options = string_arg(&mut caller, options);
                leaving_call(
                    &mut caller,
                    "db.open",
                    || Asked::new(&[Arg::Url(&url), Arg::Text(&options)]),
                    || db_left(crate::db::open(&url, &options)),
                )
            },
        )
        .map_err(e)?;
    for (name, call) in [("query", "db.query"), ("exec", "db.exec")] {
        linker
            .func_wrap(
                "ayu:db",
                name,
                move |mut caller: Caller<'_, Host>,
                      h: i64,
                      sql: i32,
                      params: i32|
                      -> wasmtime::Result<i64> {
                    let sql = string_arg(&mut caller, sql);
                    let params = string_arg(&mut caller, params);
                    let cancel = Cancel::of(&mut caller);
                    let is_set = || cancel.is_set();
                    let cancelled: crate::db::Cancelled = cancel.possible().then_some(&is_set);
                    let asked = || Asked::new(&[Arg::Int(h), Arg::Text(&sql), Arg::Text(&params)]);
                    leaving_call(&mut caller, call, asked, || {
                        if name == "query" {
                            match crate::db::query(h, &sql, &params, cancelled) {
                                Ok(rows) => left(Ok(rows.into_bytes())),
                                Err(e) => left(Err(e.text())),
                            }
                        } else {
                            db_left(crate::db::exec(h, &sql, &params, cancelled))
                        }
                    })
                },
            )
            .map_err(e)?;
    }
    for (name, call) in [
        ("begin", "db.begin"),
        ("commit", "db.commit"),
        ("rollback", "db.rollback"),
        ("close", "db.close"),
    ] {
        linker
            .func_wrap(
                "ayu:db",
                name,
                move |mut caller: Caller<'_, Host>, h: i64| -> wasmtime::Result<i64> {
                    // Only `begin` stops in a cancelled task: ending a
                    // transaction, or a pool, is the clean-up its error
                    // path does.
                    let cancel = Cancel::of(&mut caller);
                    let is_set = || cancel.is_set();
                    let cancelled: crate::db::Cancelled = cancel.possible().then_some(&is_set);
                    leaving_call(
                        &mut caller,
                        call,
                        || Asked::new(&[Arg::Int(h)]),
                        || {
                            db_left(match name {
                                "begin" => crate::db::begin(h, cancelled),
                                "commit" => crate::db::end(h, true),
                                "rollback" => crate::db::end(h, false),
                                _ => crate::db::close(h),
                            })
                        },
                    )
                },
            )
            .map_err(e)?;
    }
    // `Log`: the line is made by a recorded call, with its time and the
    // trace's ids, and printed like `print`'s; so a replay prints the
    // recorded line, and a line below the minimum level is not printed.
    linker
        .func_wrap(
            "ayu:log",
            "write",
            move |mut caller: Caller<'_, Host>,
                  level: i64,
                  template: i32,
                  msg: i32,
                  attrs: i32|
                  -> wasmtime::Result<()> {
                let template = string_arg(&mut caller, template);
                let msg = string_arg(&mut caller, msg);
                let attrs = string_arg(&mut caller, attrs);
                let ids = caller.data().trace.as_ref().and_then(|r| r.current_ids(1));
                // What it was asked is the line's contents, without the
                // time: a counterfactual replay makes a line that changed
                // again (see `Replay::call`).
                let asked = || {
                    Asked::new(&[
                        Arg::Int(level),
                        Arg::Text(&template),
                        Arg::Text(&msg),
                        Arg::Text(&attrs),
                    ])
                };
                let o = host_call(&mut caller, "log.write", asked, || {
                    let line = crate::log::Record {
                        level,
                        template: &template,
                        msg: &msg,
                        attrs: &attrs,
                        ids,
                    }
                    .line(&crate::log::Config::from_env(), crate::log::now_ms());
                    value_bytes(line.unwrap_or_default().into_bytes())
                })?;
                if o.bytes.is_empty() {
                    return Ok(());
                }
                let line = String::from_utf8_lossy(&o.bytes).into_owned();
                print_line(&mut caller, Value::Str(line))
            },
        )
        .map_err(e)?;
    fn value_bytes(bytes: Vec<u8>) -> Outcome {
        Outcome {
            ret: 0,
            bytes,
            error: None,
        }
    }
    for m in ["ayu:env", "ayu:fs", "ayu:db"] {
        linker
            .func_wrap(
                m,
                "take",
                |mut caller: Caller<'_, Host>, buf: i32, n: i32| -> wasmtime::Result<()> {
                    let bytes = std::mem::take(&mut caller.data_mut().pending);
                    let n = (n.max(0) as usize).min(bytes.len());
                    let memory = caller.get_export("memory");
                    write_bytes(&mut caller, memory, buf as u32 as usize, &bytes[..n])
                },
            )
            .map_err(e)?;
    }
    Ok(())
}

/// The names in the directory at `path`, sorted, one a line.
fn list_dir(path: &str) -> Result<Vec<u8>, String> {
    let entries = std::fs::read_dir(path).map_err(|e| format!("{path}: {e}"))?;
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("{path}: {e}"))?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|n| format!("{path}: the name {n:?} is not UTF-8 text"))?;
        if name.contains('\n') {
            return Err(format!("{path}: the name {name:?} has a line break"));
        }
        names.push(name);
    }
    names.sort();
    Ok(names.join("\n").into_bytes())
}

/// 64 random bits: SipHash with the process's random keys over a counter.
fn random_bits() -> i64 {
    use std::hash::{BuildHasher, Hasher};
    static KEYS: std::sync::LazyLock<std::collections::hash_map::RandomState> =
        std::sync::LazyLock::new(std::collections::hash_map::RandomState::new);
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut h = KEYS.build_hasher();
    h.write_u64(COUNT.fetch_add(1, Ordering::Relaxed));
    h.finish() as i64
}

/// An outcome from a result: `Ok(ret)` or an error message.
fn outcome(r: Result<i64, String>) -> Outcome {
    match r {
        Ok(ret) => Outcome {
            ret,
            ..Outcome::default()
        },
        Err(e) => Outcome {
            error: Some(e),
            ..Outcome::default()
        },
    }
}

/// The calling thread's task, to ask whether it, or one above it, is
/// cancelled (SPEC §8.2), read from the guest's memory as `ayu.cancelled`
/// does: a long host call checks it between slices of its wait. Never
/// cancelled in the main thread or in modules without threads.
struct Cancel {
    task: i32,
    memory: Option<SharedMemory>,
    /// The deterministic scheduler, whose clock deadlines are on.
    sched: Option<Arc<Sched>>,
}

impl Cancel {
    fn of(caller: &mut Caller<'_, Host>) -> Cancel {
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
    fn possible(&self) -> bool {
        self.memory.is_some()
    }

    fn is_set(&self) -> bool {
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
struct Interrupt {
    cancel: Cancel,
    threads: Option<Arc<Threads>>,
}

impl Interrupt {
    fn of(caller: &mut Caller<'_, Host>) -> Interrupt {
        Interrupt {
            cancel: Cancel::of(caller),
            threads: caller.data().threads.clone(),
        }
    }

    /// Why the wait ends now, if it does: `cancelled`, the error of every
    /// interrupted wait (SPEC §8.2).
    fn why(&self) -> Option<String> {
        let stopping = self
            .threads
            .as_ref()
            .is_some_and(|t| t.stopping.load(Ordering::SeqCst));
        (stopping || self.cancel.is_set()).then(|| "cancelled".to_string())
    }

    /// How long one slice of a wait is: none in a thread that cannot be
    /// cancelled, and short once the task is, so that only a call that need
    /// not wait completes.
    fn slice(&self) -> Option<std::time::Duration> {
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

/// Whether this run replays a recording: then nothing real happens.
fn replaying(caller: &Caller<'_, Host>) -> bool {
    caller.data().replay.as_ref().is_some_and(|r| r.is_replay())
}

/// The `ayu:net` imports: TCP on localhost. Calls block the calling thread
/// (a task). `listen`, `accept`, `read` and `write` record their error in
/// the thread's host state instead of trapping; the guest asks `failed()`
/// and then `error(buffer, capacity)` to build an `Err`.
fn define_net(linker: &mut Linker<Host>) -> Result<()> {
    let m = "ayu:net";
    let e = |e: wasmtime::Error| anyhow!("{e}");
    linker
        .func_wrap(
            m,
            "listen",
            |mut caller: Caller<'_, Host>, port: i64| -> wasmtime::Result<i32> {
                let o = net_call(
                    &mut caller,
                    "listen",
                    || Asked::new(&[Arg::Int(port)]),
                    || listen_at("127.0.0.1", port),
                )?;
                Ok(o.ret as i32)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "listen_on",
            |mut caller: Caller<'_, Host>, host: i32, port: i64| -> wasmtime::Result<i32> {
                let memory = caller.get_export("memory");
                let host = read_string(&mut caller, memory, host as u32 as i64).unwrap_or_default();
                let o = net_call(
                    &mut caller,
                    "listen_on",
                    || Asked::new(&[Arg::Text(&host), Arg::Int(port)]),
                    || listen_at(&host, port),
                )?;
                Ok(o.ret as i32)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "accept",
            |mut caller: Caller<'_, Host>, l: i32| -> wasmtime::Result<i32> {
                let interrupt = Interrupt::of(&mut caller);
                let o = net_call(
                    &mut caller,
                    "accept",
                    || Asked::new(&[Arg::Int(l.into())]),
                    || outcome(Sockets::accept(l, &interrupt)),
                )?;
                Ok(o.ret as i32)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "port",
            |mut caller: Caller<'_, Host>, l: i32| -> wasmtime::Result<i64> {
                let o = net_call(
                    &mut caller,
                    "port",
                    || Asked::new(&[Arg::Int(l.into())]),
                    || {
                        outcome(
                            Sockets::listener(l)
                                .and_then(|l| l.local_addr().map_err(|e| err!("{e}")))
                                .map(|a| a.port() as i64)
                                .map_err(|e| e.to_string()),
                        )
                    },
                )?;
                match o.error {
                    Some(msg) => Err(err!("{msg}")),
                    None => Ok(o.ret),
                }
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "is_open",
            |mut caller: Caller<'_, Host>, l: i32| -> wasmtime::Result<i32> {
                let o = net_call(
                    &mut caller,
                    "is_open",
                    || Asked::new(&[Arg::Int(l.into())]),
                    || outcome(Ok(SOCKETS.lock().unwrap().listeners.contains_key(&l) as i64)),
                )?;
                Ok(o.ret as i32)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(m, "close_listener", |caller: Caller<'_, Host>, l: i32| {
            if !replaying(&caller) {
                SOCKETS.lock().unwrap().listeners.remove(&l);
            }
        })
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "read",
            |mut caller: Caller<'_, Host>, c: i32, buf: i32, cap: i32| -> wasmtime::Result<i32> {
                let interrupt = Interrupt::of(&mut caller);
                let o = net_call(
                    &mut caller,
                    "read",
                    || Asked::new(&[Arg::Int(c.into()), Arg::Int(cap.into())]),
                    || {
                        let r = Sockets::read_text(c, cap.max(0) as usize, &interrupt);
                        Outcome {
                            ret: r.as_ref().map_or(0, |b| b.len() as i64),
                            bytes: r.as_ref().cloned().unwrap_or_default(),
                            error: r.err(),
                        }
                    },
                )?;
                let n = o.bytes.len().min(cap.max(0) as usize);
                let memory = caller.get_export("memory");
                write_bytes(&mut caller, memory, buf as u32 as usize, &o.bytes[..n])?;
                Ok(n as i32)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "read_bytes",
            |mut caller: Caller<'_, Host>, c: i32, buf: i32, cap: i32| -> wasmtime::Result<i32> {
                let interrupt = Interrupt::of(&mut caller);
                let o = net_call(
                    &mut caller,
                    "read_bytes",
                    || Asked::new(&[Arg::Int(c.into()), Arg::Int(cap.into())]),
                    || {
                        let r = Sockets::read_bytes(c, cap.max(0) as usize, &interrupt);
                        Outcome {
                            ret: r.as_ref().map_or(0, |b| b.len() as i64),
                            bytes: r.as_ref().cloned().unwrap_or_default(),
                            error: r.err(),
                        }
                    },
                )?;
                let n = o.bytes.len().min(cap.max(0) as usize);
                let memory = caller.get_export("memory");
                write_bytes(&mut caller, memory, buf as u32 as usize, &o.bytes[..n])?;
                Ok(n as i32)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "write",
            |mut caller: Caller<'_, Host>, c: i32, ptr: i32| -> wasmtime::Result<()> {
                let memory = caller.get_export("memory");
                let text = read_string(&mut caller, memory, ptr as u32 as i64).unwrap_or_default();
                let interrupt = Interrupt::of(&mut caller);
                net_call(
                    &mut caller,
                    "write",
                    || Asked::new(&[Arg::Int(c.into())]).wrote(text.as_bytes()),
                    || outcome(Sockets::write(c, text.as_bytes(), &interrupt).map(|()| 0)),
                )?;
                Ok(())
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "write_bytes",
            |mut caller: Caller<'_, Host>, c: i32, ptr: i32| -> wasmtime::Result<()> {
                let memory = caller.get_export("memory");
                let bytes =
                    read_object(&mut caller, memory, ptr as u32 as i64, 8).unwrap_or_default();
                let interrupt = Interrupt::of(&mut caller);
                net_call(
                    &mut caller,
                    "write_bytes",
                    || Asked::new(&[Arg::Int(c.into())]).wrote(&bytes),
                    || outcome(Sockets::write(c, &bytes, &interrupt).map(|()| 0)),
                )?;
                Ok(())
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "set_deadline",
            |mut caller: Caller<'_, Host>, c: i32, ms: i64| -> wasmtime::Result<()> {
                let o = net_call(
                    &mut caller,
                    "set_deadline",
                    || Asked::new(&[Arg::Int(c.into()), Arg::Int(ms)]),
                    || outcome(Sockets::set_deadline(c, ms).map(|()| 0)),
                )?;
                match o.error {
                    Some(msg) => Err(err!("{msg}")),
                    None => Ok(()),
                }
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(m, "failed", |caller: Caller<'_, Host>| -> i32 {
            caller.data().net_error.is_some() as i32
        })
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "error",
            |mut caller: Caller<'_, Host>, buf: i32, cap: i32| -> wasmtime::Result<i32> {
                let msg = caller.data_mut().net_error.take().unwrap_or_default();
                // At most `cap` bytes, cut at a character boundary.
                let mut n = msg.len().min(cap.max(0) as usize);
                while !msg.is_char_boundary(n) {
                    n -= 1;
                }
                let memory = caller.get_export("memory");
                write_bytes(
                    &mut caller,
                    memory,
                    buf as u32 as usize,
                    &msg.as_bytes()[..n],
                )?;
                Ok(n as i32)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(m, "close", |caller: Caller<'_, Host>, c: i32| {
            if replaying(&caller) {
                return;
            }
            let mut table = SOCKETS.lock().unwrap();
            table.pending.remove(&c);
            table.deadlines.remove(&c);
            if let Some(c) = table.conns.remove(&c) {
                let _ = c.shutdown(std::net::Shutdown::Both);
            }
        })
        .map_err(e)?;
    Ok(())
}

/// The `ayu:dom` imports. A page is drawn only in a browser (`ayu.js`); here
/// drawing does nothing, so that a web program's logic runs under `ayu test`
/// and `ayu run`. No event is being handled, so `dom_value()` is `""`.
fn define_dom(linker: &mut Linker<Host>) -> Result<()> {
    let m = "ayu:dom";
    let e = |e: wasmtime::Error| anyhow!("{e}");
    linker.func_wrap(m, "open", |_: i32| {}).map_err(e)?;
    linker
        .func_wrap(m, "attr", |_: i32, _: i32| {})
        .map_err(e)?;
    linker.func_wrap(m, "on", |_: i32, _: i64| {}).map_err(e)?;
    linker.func_wrap(m, "text", |_: i32| {}).map_err(e)?;
    linker.func_wrap(m, "close", || {}).map_err(e)?;
    linker.func_wrap(m, "commit", || {}).map_err(e)?;
    linker
        .func_wrap(m, "value", |_: i32, _: i32| -> i32 { 0 })
        .map_err(e)?;
    Ok(())
}

/// The `ayu:why` hooks of a module built for `ayu why` (see
/// [`crate::why`]). They only write the log: nothing the program sees.
fn define_why(linker: &mut Linker<Host>) -> Result<()> {
    let m = crate::why::MODULE;
    let e = |e: wasmtime::Error| anyhow!("{e}");
    linker
        .func_wrap(m, "enter", |mut caller: Caller<'_, Host>, site: i32| {
            let host = caller.data_mut();
            if let Some(log) = host.why.clone() {
                log.enter(&mut host.why_thread, site as u32);
            }
        })
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "val",
            |mut caller: Caller<'_, Host>, site: i32, v: i64| {
                let Some(log) = caller.data().why.clone() else {
                    return;
                };
                let memory = caller.get_export("memory");
                let text = log.render(site as u32, v, &|addr, len| {
                    read_memory(&caller, memory.clone(), addr, len)
                });
                let host = caller.data_mut();
                let thread = host.thread().to_string();
                log.value(&mut host.why_thread, &thread, site as u32, text);
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(m, "mark", |mut caller: Caller<'_, Host>, site: i32| {
            let host = caller.data_mut();
            if let Some(log) = host.why.clone() {
                let thread = host.thread().to_string();
                log.mark(&mut host.why_thread, &thread, site as u32);
            }
        })
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "chan",
            |mut caller: Caller<'_, Host>, site: i32, chan: i32| {
                let host = caller.data_mut();
                if let Some(log) = host.why.clone() {
                    let thread = host.thread().to_string();
                    log.chan(&mut host.why_thread, &thread, site as u32, chan as u32);
                }
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(m, "exit", |mut caller: Caller<'_, Host>| {
            let host = caller.data_mut();
            if let Some(log) = host.why.clone() {
                log.exit(&mut host.why_thread);
            }
        })
        .map_err(e)?;
    Ok(())
}

/// Reads `len` bytes at `addr` of the module's memory, shared or not.
fn read_memory(
    caller: &Caller<'_, Host>,
    memory: Option<wasmtime::Extern>,
    addr: u32,
    len: u32,
) -> Option<Vec<u8>> {
    let (start, end) = (addr as usize, addr as usize + len as usize);
    match memory? {
        wasmtime::Extern::Memory(m) => m.data(caller).get(start..end).map(<[u8]>::to_vec),
        wasmtime::Extern::SharedMemory(m) => {
            let data = m.data();
            // SAFETY: the bytes of a value the thread itself holds; other
            // threads do not write an object they share.
            data.get(start..end)
                .map(|cells| cells.iter().map(|c| unsafe { *c.get() }).collect())
        }
        _ => None,
    }
}

/// The `ayu:replay` hooks of a recording build (see [`crate::replay`]).
fn define_replay(linker: &mut Linker<Host>) -> Result<()> {
    let m = crate::codegen::REPLAY_MODULE;
    let e = |e: wasmtime::Error| anyhow!("{e}");
    linker
        .func_wrap(m, "chan", |mut caller: Caller<'_, Host>, addr: i32| {
            let host = caller.data_mut();
            host.chans_made += 1;
            if let Some(r) = &host.replay {
                r.chan(addr as u32, host.thread(), host.chans_made);
            }
        })
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "lock",
            |caller: Caller<'_, Host>, addr: i32| -> wasmtime::Result<()> {
                let Some(r) = caller.data().replay.clone() else {
                    return Ok(());
                };
                let stop = stopper(&caller);
                r.lock(addr as u32, caller.data().thread(), &stop)
                    .map_err(|e| err!("{e}"))
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(m, "locked", |caller: Caller<'_, Host>, addr: i32| {
            if let Some(r) = &caller.data().replay {
                r.locked(addr as u32, caller.data().thread());
            }
        })
        .map_err(e)?;
    Ok(())
}

/// Prints a line; in a recorded or replayed run, as one step with its event.
fn print_line(caller: &mut Caller<'_, Host>, v: Value) -> wasmtime::Result<()> {
    let Some(r) = caller.data().replay.clone() else {
        print_value(caller.data_mut(), v);
        return Ok(());
    };
    let stop = stopper(caller);
    let thread = caller.data().thread().to_string();
    let text = v.to_string();
    let host = caller.data_mut();
    r.print(&thread, &text, &stop, || print_value(host, v))
        .map_err(|e| err!("{e}"))
}

/// Records (and with `echo`, prints) one printed value.
fn print_value(host: &mut Host, v: Value) {
    match &host.threads {
        Some(t) => {
            let mut out = t.output.lock().unwrap();
            if t.echo {
                println!("{v}");
            }
            out.push(v);
        }
        None => {
            if host.echo {
                println!("{v}");
            }
            host.output.push(v);
        }
    }
}

/// Explains why a call trapped: a failed site, or a plain Wasm trap.
fn explain(
    wasm: &[u8],
    instance: &Instance,
    store: &mut Store<Host>,
    e: &wasmtime::Error,
) -> String {
    let mut global = |name: &str| {
        instance
            .get_global(&mut *store, name)
            .map(|g| g.get(&mut *store))
    };
    let site = global("ayu_fail").and_then(|v| v.i32()).unwrap_or(0);
    let values = [
        global("ayu_fail_left").and_then(|v| v.i64()).unwrap_or(0),
        global("ayu_fail_right").and_then(|v| v.i64()).unwrap_or(0),
    ];
    let memory = instance.get_export(&mut *store, "memory");
    let mut read = |v: i64| read_string(&mut *store, memory.clone(), v);
    failed_site(wasm, site, values, &mut read).unwrap_or_else(|| {
        match e.downcast_ref::<wasmtime::Trap>() {
            Some(trap) => format!("runtime error: {trap}{}", call_path(e)),
            // A host function failed (e.g. `listen` on a port in use): its
            // message is the root cause, under the Wasm backtrace.
            None => format!("runtime error: {}{}", e.root_cause(), call_path(e)),
        }
    })
}

/// ` in fib <- main`: where a trap happened, innermost function first.
fn call_path(e: &wasmtime::Error) -> String {
    let Some(bt) = e.downcast_ref::<wasmtime::WasmBacktrace>() else {
        return String::new();
    };
    let names = bt.frames().iter().filter_map(|f| f.func_name());
    let path = format_path(names);
    if bt.frames().len() >= MAX_FRAMES {
        format!("{path} (only the innermost {MAX_FRAMES} calls were recorded)")
    } else {
        path
    }
}

/// Joins function names, innermost first, collapsing repeats (`deep x9999`)
/// and keeping at most a few groups.
fn format_path<'a>(names: impl Iterator<Item = &'a str>) -> String {
    const MAX_GROUPS: usize = 8;
    let mut groups: Vec<(&str, usize)> = Vec::new();
    for n in names {
        match groups.last_mut() {
            Some((last, count)) if *last == n => *count += 1,
            _ => groups.push((n, 1)),
        }
    }
    if groups.is_empty() {
        return String::new();
    }
    let mut parts: Vec<String> = groups
        .iter()
        .take(MAX_GROUPS)
        .map(|(n, c)| {
            if *c == 1 {
                n.to_string()
            } else {
                format!("{n} x{c}")
            }
        })
        .collect();
    if groups.len() > MAX_GROUPS {
        parts.push(format!("... {} more", groups.len() - MAX_GROUPS));
    }
    format!(" in {}", parts.join(" <- "))
}

/// A run that stopped on a trap: a failed contract or assertion, a hole, or a
/// Wasm trap such as division by zero.
#[derive(Debug)]
pub struct Failure {
    pub message: String,
    /// The host state when it stopped: what the program printed, and the trace.
    pub host: Host,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Failure {}

/// The outcome of one `test` block.
#[derive(Debug)]
pub struct TestResult {
    pub name: String,
    /// `None` if the test passed.
    pub failure: Option<String>,
    pub output: Vec<Value>,
    pub elapsed: std::time::Duration,
    /// For a failure under the deterministic scheduler: the schedule seed that
    /// reproduces it with `ayu test --seed`.
    pub seed: Option<u64>,
    /// For a failure in a systematic run: the path that reproduces it with
    /// `ayu test --schedule`.
    pub schedule: Option<String>,
    /// How many schedules ran.
    pub schedules: u64,
    /// For a systematic run that passed: whether it ran every schedule
    /// within the bound (or stopped at the limit).
    pub complete: Option<bool>,
}

impl TestResult {
    /// One line of `ayu test --json`.
    pub fn to_json(&self) -> String {
        let r = self;
        let output: Vec<String> = r.output.iter().map(Value::to_json).collect();
        let mut failure = match &r.failure {
            Some(m) => format!(",\"message\":{}", crate::json::quote(m)),
            None => String::new(),
        };
        if let Some(seed) = r.seed {
            failure.push_str(&format!(",\"seed\":{seed}"));
        }
        if let Some(path) = &r.schedule {
            failure.push_str(&format!(",\"schedule\":{}", crate::json::quote(path)));
        }
        if let Some(complete) = r.complete {
            failure.push_str(&format!(
                ",\"schedules\":{},\"complete\":{complete}",
                r.schedules
            ));
        }
        format!(
            "{{\"test\":{},\"result\":\"{}\",\"elapsed_ms\":{:.3},\"output\":[{}]{failure}}}",
            crate::json::quote(&r.name),
            if r.failure.is_some() { "fail" } else { "pass" },
            r.elapsed.as_secs_f64() * 1000.0,
            output.join(",")
        )
    }
}

/// The names of the `test` blocks in a module compiled with
/// [`crate::compile_tests`], in source order.
pub fn test_names(wasm: &[u8]) -> Vec<String> {
    let prefix = crate::codegen::TEST_PREFIX;
    let mut names = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        if let Ok(wasmparser::Payload::ExportSection(r)) = payload {
            for e in r.into_iter().flatten() {
                if let Some(n) = e.name.strip_prefix(prefix) {
                    names.push(n.to_string());
                }
            }
        }
    }
    names
}

/// Runs every test whose name contains `filter`, each in a fresh instance.
pub fn run_tests(wasm: &[u8], filter: &str) -> Vec<TestResult> {
    run_tests_with(wasm, filter, TestOptions::default())
}

/// How `ayu test` runs tests that use threads.
#[derive(Debug, Clone)]
pub struct TestOptions {
    /// The first schedule seed.
    pub seed: u64,
    /// How many schedules to try: seeds `seed`, `seed + 1`, ...; in a
    /// systematic run, the most to run.
    pub explore: u64,
    /// Run every schedule with at most this many preemptions, instead of
    /// seeds (`ayu test --systematic`).
    pub preemptions: Option<u32>,
    /// Run the one schedule this path gives (`ayu test --schedule`).
    pub schedule: Option<Vec<u32>>,
}

impl Default for TestOptions {
    fn default() -> Self {
        TestOptions {
            seed: 1,
            explore: 1,
            preemptions: None,
            schedule: None,
        }
    }
}

/// The most schedules a systematic run tries unless `--explore` says.
pub const SYSTEMATIC_LIMIT: u64 = 10_000;

/// Runs the tests whose names contain `filter`. In a test build with threads,
/// each test runs under the deterministic scheduler once per seed, and stops
/// at the first seed that fails.
pub fn run_tests_with(wasm: &[u8], filter: &str, options: TestOptions) -> Vec<TestResult> {
    let runner = Runner::new(wasm);
    let scheduled = runner.as_ref().is_ok_and(|r| r.core.sched);
    let seeds = if scheduled { options.explore } else { 1 };
    test_names(wasm)
        .into_iter()
        .filter(|n| n.contains(filter))
        .map(|name| {
            let start = std::time::Instant::now();
            let export = format!("{}{name}", crate::codegen::TEST_PREFIX);
            let mut failure = None;
            let mut output = Vec::new();
            if scheduled && (options.preemptions.is_some() || options.schedule.is_some()) {
                return run_systematic(runner.as_ref().ok(), name, &export, &options, start);
            }
            let mut failed_seed = None;
            for seed in options.seed..options.seed.saturating_add(seeds) {
                let run = RunOptions {
                    seed: Some(seed),
                    ..RunOptions::default()
                };
                let result = match &runner {
                    Ok(r) => r.call(&export, &[], run),
                    Err(e) => Err(anyhow!("{e}")),
                };
                (failure, output) = match result {
                    Ok((_, host)) => (None, host.output),
                    Err(e) => match e.downcast::<Failure>() {
                        Ok(f) => (Some(f.message), f.host.output),
                        Err(e) => (Some(e.to_string()), Vec::new()),
                    },
                };
                if failure.is_some() {
                    failed_seed = scheduled.then_some(seed);
                    break;
                }
            }
            TestResult {
                name,
                failure,
                output,
                elapsed: start.elapsed(),
                seed: failed_seed,
                schedule: None,
                schedules: failed_seed.map_or(seeds, |s| s - options.seed + 1),
                complete: None,
            }
        })
        .collect()
}

/// Runs a test along every path within the preemption bound, depth first,
/// with no preemption first, then one, and so on, so that a failure found
/// is one with the fewest preemptions; or along the one path `--schedule`
/// gives. Stops at the first failure.
fn run_systematic(
    runner: Option<&Runner>,
    name: String,
    export: &str,
    options: &TestOptions,
    start: std::time::Instant,
) -> TestResult {
    use crate::sched::{Path, next_path};
    let runner = runner.expect("a scheduled test has a runner");
    let limit = if options.explore > 1 {
        options.explore
    } else {
        SYSTEMATIC_LIMIT
    };
    let run_one = |prefix: Vec<u32>| {
        let path = Arc::new(Path::new(prefix));
        let run = RunOptions {
            path: Some(path.clone()),
            ..RunOptions::default()
        };
        let (failure, output) = match runner.call(export, &[], run) {
            Ok((_, host)) => (None, host.output),
            Err(e) => match e.downcast::<Failure>() {
                Ok(f) => (Some(f.message), f.host.output),
                Err(e) => (Some(e.to_string()), Vec::new()),
            },
        };
        (path, failure, output)
    };
    let result = |failure: Option<String>, output, path: &Path, schedules, complete| TestResult {
        name: name.clone(),
        schedule: failure.is_some().then(|| path.key()),
        failure,
        output,
        elapsed: start.elapsed(),
        seed: None,
        schedules,
        complete,
    };
    if let Some(prefix) = &options.schedule {
        let (path, failure, output) = run_one(prefix.clone());
        return result(failure, output, &path, 1, None);
    }
    let bound = options.preemptions.unwrap_or(0);
    let mut runs = 0;
    for k in 0..=bound {
        // Paths with fewer preemptions run again: they lead to the others.
        let mut schedules = 0;
        let mut prefix = Vec::new();
        loop {
            let (path, failure, output) = run_one(prefix);
            runs += 1;
            schedules += 1;
            if failure.is_some() {
                return result(failure, output, &path, runs, None);
            }
            let taken = path.taken.lock().unwrap_or_else(|e| e.into_inner()).clone();
            match next_path(&taken, k) {
                Some(p) if runs < limit => prefix = p,
                Some(_) => return result(None, output, &path, runs, Some(false)),
                None if k == bound => {
                    return result(None, output, &path, schedules, Some(true));
                }
                None => break,
            }
        }
    }
    unreachable!("the last bound returns")
}

/// One entry of the `ayu:sites` custom section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteRecord {
    pub kind: String,
    pub func: String,
    pub line: usize,
    pub col: usize,
    pub text: String,
}

/// Reads the contract and hole sites that the compiler embedded in `wasm`.
pub fn sites(wasm: &[u8]) -> Vec<SiteRecord> {
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        let Ok(wasmparser::Payload::CustomSection(c)) = payload else {
            continue;
        };
        if c.name() != crate::codegen::SITES_SECTION {
            continue;
        }
        return String::from_utf8_lossy(c.data())
            .lines()
            .filter_map(|line| {
                let mut f = line.splitn(5, '\t');
                Some(SiteRecord {
                    kind: f.next()?.to_string(),
                    func: f.next()?.to_string(),
                    line: f.next()?.parse().ok()?,
                    col: f.next()?.parse().ok()?,
                    text: f.next()?.to_string(),
                })
            })
            .collect();
    }
    Vec::new()
}

/// Explains a failure of site `id` (1-based), if the module recorded one.
/// `values` are the two sides of a failed `assert_eq`.
/// `values` are the two values `assert_eq` compared; `read` reads a string.
fn failed_site(
    wasm: &[u8],
    id: i32,
    values: [i64; 2],
    read: &mut dyn FnMut(i64) -> Option<String>,
) -> Option<String> {
    let index = usize::try_from(id).ok()?.checked_sub(1)?;
    let s = sites(wasm).into_iter().nth(index)?;
    let at = format!("{}:{}", s.line, s.col);
    Some(match s.kind.as_str() {
        "assert_eq" if s.text == "unshown" => format!(
            "assertion failed at {at} in {}: the two sides differ (implement Show for their type to see them)",
            crate::codegen::quoted(&s.func)
        ),
        "assert_eq" => {
            let mut show = |v: i64| match s.text.as_str() {
                "shown" => read(v).unwrap_or_else(|| v.to_string()),
                "Bool" => (v != 0).to_string(),
                "Float" => format!("{:?}", f64::from_bits(v as u64)),
                "Char" => format!("{:?}", char::from_u32(v as u32).unwrap_or('?')),
                "String" => read(v).map_or_else(|| v.to_string(), |t| format!("{t:?}")),
                _ => v.to_string(),
            };
            format!(
                "assertion failed at {at} in {}: left = {}, right = {}",
                crate::codegen::quoted(&s.func),
                show(values[0]),
                show(values[1])
            )
        }
        kind => crate::codegen::failure_text(kind, &s.func, s.line, s.col, &s.text),
    })
}
