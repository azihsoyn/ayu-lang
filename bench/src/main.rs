//! `cargo run --release -p ayu-bench`: runs each program in `programs/` and
//! the same algorithm in Rust (`native.rs`), checks that they agree, and
//! prints the times.
//!
//! ```text
//! cargo run --release -p ayu-bench -- [--runs N] [--json] [--trace] [name...]
//! ```
//!
//! For each benchmark: the time to compile the Ayu program to Wasm, the
//! time Wasmtime takes to compile that to machine code, and the median of
//! `N` runs (default 5) of its `main`, against the median of `N` runs of the
//! Rust version. Programs are built as `ayu run` builds them when it does
//! not trace, without trace points; `--trace` puts them in (off), as `ayu
//! build` does, to measure what they cost.

mod native;

use std::time::{Duration, Instant};

use ayu::runtime::{RunOptions, Runner};

struct Bench {
    name: &'static str,
    source: &'static str,
    native: fn() -> i64,
}

macro_rules! bench {
    ($name:ident) => {
        Bench {
            name: stringify!($name),
            source: include_str!(concat!("../programs/", stringify!($name), ".ayu")),
            native: native::$name,
        }
    };
}

const BENCHES: &[Bench] = &[
    bench!(fib),
    bench!(collatz),
    bench!(lists),
    bench!(sieve),
    bench!(trees),
    bench!(maps),
    bench!(strings),
    bench!(words),
    bench!(results),
];

struct Measured {
    name: &'static str,
    result: i64,
    compile: Duration,
    jit: Duration,
    run: Duration,
    native: Duration,
}

/// Compiles and runs `b`, `runs` times each way. Fails if the Ayu program
/// and the Rust version disagree.
fn measure(b: &Bench, runs: usize, trace: bool) -> Result<Measured, String> {
    let start = Instant::now();
    let typed = ayu::check(b.source).map_err(|e| format!("{}: {e}", b.name))?;
    let wasm = ayu::generate_with(
        &typed,
        ayu::codegen::Options {
            trace,
            ..ayu::codegen::Options::default()
        },
    );
    let compile = start.elapsed();

    let start = Instant::now();
    let runner = Runner::new(&wasm).map_err(|e| format!("{}: {e}", b.name))?;
    let jit = start.elapsed();

    let mut result = None;
    let run = median(runs, || {
        let (value, _) = runner
            .call("main", &[], RunOptions::default())
            .unwrap_or_else(|e| panic!("{}: {e}", b.name));
        result = value;
    });
    let mut expected = 0;
    let native = median(runs, || expected = (b.native)());
    let result = result.ok_or_else(|| format!("{}: main returned nothing", b.name))?;
    if result != expected {
        return Err(format!(
            "{}: the Ayu program gives {result}, the Rust version {expected}",
            b.name
        ));
    }
    Ok(Measured {
        name: b.name,
        result,
        compile,
        jit,
        run,
        native,
    })
}

fn median(runs: usize, mut f: impl FnMut()) -> Duration {
    let mut times: Vec<Duration> = (0..runs.max(1))
        .map(|_| {
            let start = Instant::now();
            f();
            start.elapsed()
        })
        .collect();
    times.sort();
    times[times.len() / 2]
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn main() {
    let mut runs = 5;
    let mut json = false;
    let mut trace = false;
    let mut only = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--runs" => {
                runs = args
                    .next()
                    .and_then(|n| n.parse().ok())
                    .expect("--runs takes a number")
            }
            "--json" => json = true,
            "--trace" => trace = true,
            name if BENCHES.iter().any(|b| b.name == name) => only.push(a),
            other => {
                let names: Vec<&str> = BENCHES.iter().map(|b| b.name).collect();
                eprintln!(
                    "unknown argument {other:?}; usage: ayu-bench [--runs N] [--json] [--trace] [{}]",
                    names.join(" | ")
                );
                std::process::exit(2);
            }
        }
    }
    if cfg!(debug_assertions) {
        eprintln!("warning: a debug build; the times mean little (use `cargo run --release`)");
    }
    let mut results = Vec::new();
    for b in BENCHES {
        if !only.is_empty() && !only.iter().any(|n| n == b.name) {
            continue;
        }
        match measure(b, runs, trace) {
            Ok(m) => {
                if !json {
                    print_row(&m, results.is_empty());
                }
                results.push(m);
            }
            Err(e) => {
                eprintln!("error: {e}");
                std::process::exit(1);
            }
        }
    }
    if json {
        let items: Vec<String> = results
            .iter()
            .map(|m| {
                format!(
                    "{{\"name\":\"{}\",\"result\":{},\"compile_ms\":{:.3},\"jit_ms\":{:.3},\"run_ms\":{:.3},\"native_ms\":{:.3}}}",
                    m.name,
                    m.result,
                    ms(m.compile),
                    ms(m.jit),
                    ms(m.run),
                    ms(m.native)
                )
            })
            .collect();
        println!(
            "{{\"runs\":{runs},\"trace\":{trace},\"benchmarks\":[{}]}}",
            items.join(",")
        );
    }
}

fn print_row(m: &Measured, first: bool) {
    if first {
        println!(
            "{:<10} {:>10} {:>10} {:>10} {:>10} {:>8}",
            "benchmark", "compile", "wasmtime", "ayu run", "rust", "ratio"
        );
    }
    println!(
        "{:<10} {:>7.1} ms {:>7.1} ms {:>7.1} ms {:>7.1} ms {:>7.1}x",
        m.name,
        ms(m.compile),
        ms(m.jit),
        ms(m.run),
        ms(m.native),
        m.run.as_secs_f64() / m.native.as_secs_f64().max(1e-9)
    );
}

#[cfg(test)]
mod tests {
    /// Every program compiles, runs, and agrees with its Rust version.
    #[test]
    fn programs_agree_with_rust() {
        for b in super::BENCHES {
            super::measure(b, 1, true).unwrap();
        }
    }

    /// The task workloads compile. They are run by `concurrent/compare.py`,
    /// not here: they start tens of thousands of threads.
    #[test]
    fn task_workloads_compile() {
        ayu::check(include_str!("../concurrent/tasks.ayu")).unwrap();
    }
}
