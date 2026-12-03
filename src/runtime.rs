//! Runs compiled modules with Wasmtime and provides the host builtins.

use crate::trace::Recording;
use anyhow::{Context, Result, anyhow, bail};
use std::num::NonZeroUsize;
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

/// Host state: everything the program printed, in order, and the trace.
#[derive(Debug, Default)]
pub struct Host {
    pub output: Vec<i64>,
    pub echo: bool,
    /// Trace events, when tracing was requested.
    pub trace: Option<Recording>,
    /// Shared with the other threads of a run, in modules with threads.
    threads: Option<Arc<Threads>>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RunOptions {
    /// Print what the program prints as it runs.
    pub echo: bool,
    /// Turn on the module's trace points and record them (SPEC §12.7).
    pub trace: bool,
    /// Write a perf map for external profilers (see [`Runner::with_perf_map`]).
    pub perf_map: bool,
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
}

/// State shared by the threads of one call.
struct Threads {
    core: Arc<Core>,
    /// The core linker plus this call's shared memory.
    linker: Linker<Host>,
    echo: bool,
    output: Mutex<Vec<i64>>,
    /// The first failure in a spawned task.
    failure: Mutex<Option<String>>,
    /// Set when the run is ending: no new threads start.
    stopping: AtomicBool,
    handles: Mutex<Vec<JoinHandle<()>>>,
    next_tid: AtomicI32,
    /// Trace recordings of the threads that have ended.
    recordings: Mutex<Vec<Recording>>,
}

impl std::fmt::Debug for Threads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Threads").finish_non_exhaustive()
    }
}

impl Threads {
    /// Runs `wasi_thread_start(tid, arg)` in a new instance on this OS thread,
    /// recording trace events into `trace` if the run is traced.
    fn run_thread(self: Arc<Self>, tid: i32, arg: i32, trace: Option<Recording>) {
        let mut store = Store::new(
            &self.core.engine,
            Host {
                echo: self.echo,
                threads: Some(self.clone()),
                trace,
                ..Host::default()
            },
        );
        let failure = self.run_in(&mut store, tid, arg);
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
                self.fail(format!("could not start a thread: {e}"));
                return None;
            }
        };
        if store.data().trace.is_some()
            && let Some(g) = instance.get_global(&mut store, "ayu_trace")
        {
            let _ = g.set(&mut store, Val::I32(1));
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
            Err(e) if self.stopping.load(Ordering::SeqCst) && is_interrupt(&e) => {
                Some("stopped because the run ended".to_string())
            }
            Err(e) => {
                let msg = explain(&self.core.wasm, &instance, store, &e);
                self.fail(format!("a spawned task failed: {msg}"));
                Some(msg)
            }
        }
    }

    /// Records the first failure and stops every thread.
    fn fail(&self, message: String) {
        self.failure.lock().unwrap().get_or_insert(message);
        self.stop();
    }

    /// Stops new threads from starting and interrupts running ones at their
    /// next function entry or loop iteration.
    fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.core.engine.increment_epoch();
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

fn is_interrupt(e: &wasmtime::Error) -> bool {
    e.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::Interrupt)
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

impl Runner {
    pub fn new(wasm: &[u8]) -> Result<Runner> {
        Self::with_perf_map(wasm, false)
    }

    /// With `perf_map`, Wasmtime writes `/tmp/perf-<pid>.map`, which names the
    /// compiled code after the module's functions. `perf` (Linux), samply and
    /// eBPF-based profilers read it, so samples show Ayu function names.
    pub fn with_perf_map(wasm: &[u8], perf_map: bool) -> Result<Runner> {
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
        let module = Module::new(&engine, wasm).map_err(|e| anyhow!("invalid module: {e}"))?;
        let mut linker = Linker::<Host>::new(&engine);
        linker
            .func_wrap(
                "ayu:stdio",
                "print",
                |mut caller: Caller<'_, Host>, v: i64| {
                    let host = caller.data_mut();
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
                },
            )
            .map_err(|e| anyhow!("{e}"))?;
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
                    |caller: Caller<'_, Host>, arg: i32| -> i32 {
                        let Some(threads) = caller.data().threads.clone() else {
                            return -1;
                        };
                        if threads.stopping.load(Ordering::SeqCst) {
                            return -1;
                        }
                        // Thread ids are positive (wasi-threads); the main thread is 0.
                        let tid = threads.next_tid.fetch_add(1, Ordering::SeqCst);
                        let trace = caller.data().trace.as_ref().map(|r| r.spawned(tid as u32));
                        let t = threads.clone();
                        let handle = std::thread::spawn(move || t.run_thread(tid, arg, trace));
                        threads.handles.lock().unwrap().push(handle);
                        tid
                    },
                )
                .map_err(|e| anyhow!("{e}"))?;
        }
        let shared_memory = shared_memory_import(&module);
        Ok(Runner {
            core: Arc::new(Core {
                engine,
                module,
                linker,
                wasm: wasm.to_vec(),
                shared_memory,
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
                    .define(&store, "env", "memory", memory)
                    .map_err(|e| anyhow!("{e}"))?;
                store.set_epoch_deadline(1);
                store.epoch_deadline_trap();
                Some(Arc::new(Threads {
                    core: core.clone(),
                    linker,
                    echo: options.echo,
                    output: Mutex::new(Vec::new()),
                    failure: Mutex::new(None),
                    stopping: AtomicBool::new(false),
                    handles: Mutex::new(Vec::new()),
                    next_tid: AtomicI32::new(1),
                    recordings: Mutex::new(Vec::new()),
                }))
            }
        };
        store.data_mut().threads = threads.clone();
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

        let mut failure = None;
        if let Some(t) = &threads {
            t.finish();
            failure = t.failure.lock().unwrap().take();
            store.data_mut().output = std::mem::take(&mut *t.output.lock().unwrap());
            if let Some(rec) = &mut store.data_mut().trace {
                rec.threads = std::mem::take(&mut *t.recordings.lock().unwrap());
            }
        }
        if let Err(e) = &result
            && failure.is_none()
        {
            failure = Some(explain(&core.wasm, &instance, &mut store, e));
        }
        let mut host = store.into_data();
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
    failed_site(wasm, site, values).unwrap_or_else(|| match e.downcast_ref::<wasmtime::Trap>() {
        Some(trap) => format!("runtime error: {trap}{}", call_path(e)),
        None => format!("runtime error: {e}"),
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
    pub output: Vec<i64>,
    pub elapsed: std::time::Duration,
}

impl TestResult {
    /// One line of `ayu test --json`.
    pub fn to_json(&self) -> String {
        let r = self;
        let output: Vec<String> = r.output.iter().map(i64::to_string).collect();
        let failure = match &r.failure {
            Some(m) => format!(",\"message\":{}", crate::json::quote(m)),
            None => String::new(),
        };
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
    let runner = Runner::new(wasm);
    test_names(wasm)
        .into_iter()
        .filter(|n| n.contains(filter))
        .map(|name| {
            let start = std::time::Instant::now();
            let export = format!("{}{name}", crate::codegen::TEST_PREFIX);
            let result = match &runner {
                Ok(r) => r.call(&export, &[], RunOptions::default()),
                Err(e) => Err(anyhow!("{e}")),
            };
            let (failure, output) = match result {
                Ok((_, host)) => (None, host.output),
                Err(e) => match e.downcast::<Failure>() {
                    Ok(f) => (Some(f.message), f.host.output),
                    Err(e) => (Some(e.to_string()), Vec::new()),
                },
            };
            TestResult {
                name,
                failure,
                output,
                elapsed: start.elapsed(),
            }
        })
        .collect()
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
fn failed_site(wasm: &[u8], id: i32, values: [i64; 2]) -> Option<String> {
    let index = usize::try_from(id).ok()?.checked_sub(1)?;
    let s = sites(wasm).into_iter().nth(index)?;
    let at = format!("{}:{}", s.line, s.col);
    Some(match s.kind.as_str() {
        "requires" => format!(
            "precondition failed at {at}: '{}' requires {}; the caller passed arguments that break it",
            s.func, s.text
        ),
        "ensures" => format!(
            "postcondition failed at {at}: {} ensures {}, but its result breaks it",
            quoted(&s.func),
            s.text
        ),
        "assert" => format!("assertion failed at {at} in {}", quoted(&s.func)),
        "assert_eq" => {
            let show = |v: i64| match s.text.as_str() {
                "Bool" => (v != 0).to_string(),
                _ => v.to_string(),
            };
            format!(
                "assertion failed at {at} in {}: left = {}, right = {}",
                quoted(&s.func),
                show(values[0]),
                show(values[1])
            )
        }
        _ => format!(
            "reached the unfinished hole {} in {} at {at}; fill it in (`ayu check` shows what it needs)",
            s.text,
            quoted(&s.func)
        ),
    })
}

/// `'name'` for functions; test names are already quoted (`test "name"`).
fn quoted(func: &str) -> String {
    if func.starts_with("test ") {
        func.to_string()
    } else {
        format!("'{func}'")
    }
}
