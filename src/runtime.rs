//! Runs compiled modules with Wasmtime and provides the host builtins.

use crate::trace::Recording;
use anyhow::{Context, Result, anyhow, bail};
use wasmtime::{Caller, Engine, Instance, Linker, Module, Store, Val, ValType};

/// Host state: everything the program printed, in order, and the trace.
#[derive(Debug, Default)]
pub struct Host {
    pub output: Vec<i64>,
    pub echo: bool,
    /// Trace events, when tracing was requested.
    pub trace: Option<Recording>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RunOptions {
    /// Print what the program prints as it runs.
    pub echo: bool,
    /// Turn on the module's trace points and record them (SPEC §12.7).
    pub trace: bool,
}

/// Instantiates `wasm` and calls the exported function `name` with `args`.
/// Returns the function's result (if any) and the host state.
pub fn run(wasm: &[u8], name: &str, args: &[i64], echo: bool) -> Result<(Option<i64>, Host)> {
    run_with(wasm, name, args, RunOptions { echo, trace: false })
}

/// Like [`run`], with options.
pub fn run_with(
    wasm: &[u8],
    name: &str,
    args: &[i64],
    options: RunOptions,
) -> Result<(Option<i64>, Host)> {
    Runner::new(wasm)?.call(name, args, options)
}

/// A compiled module. Compiling is the expensive part, so one runner serves
/// many calls, each in a fresh instance.
pub struct Runner {
    engine: Engine,
    module: Module,
    linker: Linker<Host>,
    wasm: Vec<u8>,
}

impl Runner {
    pub fn new(wasm: &[u8]) -> Result<Runner> {
        let engine = Engine::default();
        let module = Module::new(&engine, wasm).map_err(|e| anyhow!("invalid module: {e}"))?;
        let mut linker = Linker::<Host>::new(&engine);
        linker
            .func_wrap(
                "ayu:stdio",
                "print",
                |mut caller: Caller<'_, Host>, v: i64| {
                    let host = caller.data_mut();
                    if host.echo {
                        println!("{v}");
                    }
                    host.output.push(v);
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
        Ok(Runner {
            engine,
            module,
            linker,
            wasm: wasm.to_vec(),
        })
    }

    /// Calls the exported function `name` in a fresh instance.
    pub fn call(
        &self,
        name: &str,
        args: &[i64],
        options: RunOptions,
    ) -> Result<(Option<i64>, Host)> {
        let mut store = Store::new(
            &self.engine,
            Host {
                output: Vec::new(),
                echo: options.echo,
                trace: options.trace.then(Recording::start),
            },
        );
        let instance = self
            .linker
            .instantiate(&mut store, &self.module)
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
        if let Err(e) = func.call(&mut store, &inputs, &mut outputs) {
            let message = self.explain(&instance, &mut store, &e);
            return Err(Failure {
                message,
                host: store.into_data(),
            }
            .into());
        }
        let result = outputs.first().map(|v| match v {
            Val::I32(x) => *x as i64,
            Val::I64(x) => *x,
            other => panic!("unexpected result value {other:?}"),
        });
        Ok((result, store.into_data()))
    }

    /// Explains why a call trapped: a failed site, or a plain Wasm trap.
    fn explain(&self, instance: &Instance, store: &mut Store<Host>, e: &wasmtime::Error) -> String {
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
        failed_site(&self.wasm, site, values).unwrap_or_else(|| {
            match e.downcast_ref::<wasmtime::Trap>() {
                Some(trap) => format!("runtime error: {trap}"),
                None => format!("runtime error: {e}"),
            }
        })
    }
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
