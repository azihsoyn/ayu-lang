//! `cargo run --release -p ayu-bench`: runs each program in `programs/` and
//! the same algorithm in Rust (`native.rs`), checks that they agree, and
//! prints the times.
//!
//! ```text
//! cargo run --release -p ayu-bench -- [--runs N] [--json] [--trace] [name...]
//! cargo run --release -p ayu-bench -- --save DIR [--trace] [name...]
//! cargo run --release -p ayu-bench -- --compare DIR [--runs N] [--trace] [name...]
//! ```
//!
//! For each benchmark: the time to compile the Ayu program to Wasm, the
//! time Wasmtime takes to compile that to machine code, and the median of
//! `N` runs (default 5) of its `main`, against the median of `N` runs of the
//! Rust version. Programs are built as `ayu run` builds them when it does
//! not trace, without trace points; `--trace` puts them in (off), as `ayu
//! build` does, to measure what they cost.
//!
//! To see what a change to the compiler does: `--save DIR` writes each
//! program's Wasm module into `DIR` before the change, and `--compare DIR`
//! after it runs the saved module and the one the compiler makes now in
//! turn, `N` times each, and prints both medians and the difference.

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
    bench!(arrays),
    bench!(sieve),
    bench!(trees),
    bench!(maps),
    bench!(strings),
    bench!(words),
    bench!(results),
    bench!(sha256),
    bench!(csvcheck),
    bench!(json_read),
    bench!(json_write),
    bench!(topk),
    bench!(routes),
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

/// Builds `b` as `measure` does.
fn build(b: &Bench, trace: bool) -> Result<Vec<u8>, String> {
    let typed = ayu::check(b.source).map_err(|e| format!("{}: {e}", b.name))?;
    Ok(ayu::generate_with(
        &typed,
        ayu::codegen::Options {
            trace,
            ..ayu::codegen::Options::default()
        },
    ))
}

/// One benchmark of `--compare`: the module saved before and the module the
/// compiler makes now.
struct Compared {
    name: &'static str,
    /// The medians, and the sizes of the modules in bytes.
    before: (Duration, usize),
    after: (Duration, usize),
    /// Half the spread of the middle half of the runs, over the median: the
    /// larger of the two modules'. A difference below it says nothing.
    noise: f64,
    same: bool,
}

/// Runs the module saved in `dir` and the one built now, in turn, so that
/// what else the machine does falls on both alike.
fn compare(b: &Bench, dir: &std::path::Path, runs: usize, trace: bool) -> Result<Compared, String> {
    let path = dir.join(format!("{}.wasm", b.name));
    let old = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let new = build(b, trace)?;
    let runner = |wasm: &[u8]| Runner::new(wasm).map_err(|e| format!("{}: {e}", b.name));
    let (before, after) = (runner(&old)?, runner(&new)?);
    let run = |r: &Runner| -> Result<(Duration, i64), String> {
        let start = Instant::now();
        let (value, _) = r
            .call("main", &[], RunOptions::default())
            .map_err(|e| format!("{}: {e}", b.name))?;
        let took = start.elapsed();
        Ok((
            took,
            value.ok_or_else(|| format!("{}: main returned nothing", b.name))?,
        ))
    };
    let (mut olds, mut news) = (Vec::new(), Vec::new());
    for _ in 0..runs.max(1) {
        let (o, was) = run(&before)?;
        let (n, is) = run(&after)?;
        if was != is {
            return Err(format!(
                "{}: the saved module gives {was}, the one built now {is}",
                b.name
            ));
        }
        olds.push(o);
        news.push(n);
    }
    olds.sort();
    news.sort();
    let mid = |t: &[Duration]| t[t.len() / 2];
    let spread = |t: &[Duration]| {
        let half = (t[t.len() * 3 / 4] - t[t.len() / 4]).as_secs_f64() / 2.0;
        half / mid(t).as_secs_f64().max(1e-9)
    };
    Ok(Compared {
        name: b.name,
        before: (mid(&olds), old.len()),
        after: (mid(&news), new.len()),
        noise: spread(&olds).max(spread(&news)),
        same: old == new,
    })
}

fn print_compared(c: &Compared, first: bool) {
    if first {
        println!(
            "{:<10} {:>10} {:>10} {:>8}   {:>8} {:>8}",
            "benchmark", "before", "after", "change", "bytes", "change"
        );
    }
    let change = c.after.0.as_secs_f64() / c.before.0.as_secs_f64().max(1e-9) - 1.0;
    let note = if c.same {
        "  the same module"
    } else if change.abs() <= c.noise {
        "  within the runs' spread"
    } else {
        ""
    };
    println!(
        "{:<10} {:>7.1} ms {:>7.1} ms {:>+7.1}%   {:>8} {:>+8}{}",
        c.name,
        ms(c.before.0),
        ms(c.after.0),
        change * 100.0,
        c.after.1,
        c.after.1 as i64 - c.before.1 as i64,
        note
    );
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
    let mut save = None;
    let mut against = None;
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
            "--save" => save = Some(args.next().expect("--save takes a directory")),
            "--compare" => against = Some(args.next().expect("--compare takes a directory")),
            name if BENCHES.iter().any(|b| b.name == name) => only.push(a),
            other => {
                let names: Vec<&str> = BENCHES.iter().map(|b| b.name).collect();
                eprintln!(
                    "unknown argument {other:?}; usage: ayu-bench [--runs N] [--json] [--trace] [--save DIR | --compare DIR] [{}]",
                    names.join(" | ")
                );
                std::process::exit(2);
            }
        }
    }
    if cfg!(debug_assertions) {
        eprintln!("warning: a debug build; the times mean little (use `cargo run --release`)");
    }
    let chosen = || {
        BENCHES
            .iter()
            .filter(|b| only.is_empty() || only.iter().any(|n| n == b.name))
    };
    let fail = |e: String| -> ! {
        eprintln!("error: {e}");
        std::process::exit(1);
    };
    if let Some(dir) = save {
        let dir = std::path::Path::new(&dir);
        std::fs::create_dir_all(dir).unwrap_or_else(|e| fail(format!("{}: {e}", dir.display())));
        for b in chosen() {
            let wasm = build(b, trace).unwrap_or_else(|e| fail(e));
            let path = dir.join(format!("{}.wasm", b.name));
            std::fs::write(&path, wasm)
                .unwrap_or_else(|e| fail(format!("{}: {e}", path.display())));
        }
        println!("saved {} modules in {}", chosen().count(), dir.display());
        return;
    }
    if let Some(dir) = against {
        for (i, b) in chosen().enumerate() {
            let c = compare(b, std::path::Path::new(&dir), runs, trace).unwrap_or_else(|e| fail(e));
            print_compared(&c, i == 0);
        }
        return;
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
            "{:<10} {:>10} {:>10} {:>10} {:>10}  ayu next to rust",
            "benchmark", "compile", "wasmtime", "ayu run", "rust"
        );
    }
    println!(
        "{:<10} {:>7.1} ms {:>7.1} ms {:>7.1} ms {:>7.1} ms  {}",
        m.name,
        ms(m.compile),
        ms(m.jit),
        ms(m.run),
        ms(m.native),
        next_to(m.run, m.native)
    );
}

/// How `run` compares with `native`, in words, so that which one is faster
/// is not read off whether a number is above or below one: `2.3x slower`,
/// `2.4x faster`. On a terminal, slower is red and faster is green (not
/// when `NO_COLOR` is set, or when the output goes to a file or a pipe).
fn next_to(run: Duration, native: Duration) -> String {
    use std::io::IsTerminal;
    let (run, native) = (run.as_secs_f64().max(1e-9), native.as_secs_f64().max(1e-9));
    let (text, color) = if run >= native {
        (format!("{:.1}x slower", run / native), 31)
    } else {
        (format!("{:.1}x faster", native / run), 32)
    };
    if std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none() {
        format!("\x1b[{color}m{text}\x1b[0m")
    } else {
        text
    }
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
