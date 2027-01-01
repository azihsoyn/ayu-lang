//! `cargo run --release -p ayu-bench`: runs each program in `programs/` and
//! `json/langs/ayu/` and the same algorithm in Rust (`native.rs`,
//! `json/langs/rust-serde/`), checks that they agree, and
//! prints the times.
//!
//! ```text
//! cargo run --release -p ayu-bench -- [--runs N] [--json] [--trace] [--doc | --doc-linear] [name...]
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
#[path = "../json/langs/rust-serde/src/bench.rs"]
mod with_serde;

use std::time::{Duration, Instant};

use ayu::runtime::{RunOptions, Runner};

/// The Rust versions allocate with mimalloc, as serde_json's author measures
/// JSON libraries with jemalloc (serde-rs/json-benchmark) and simd-json's
/// readme advises: the system's allocator is slow on some systems.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[derive(Clone, Copy)]
struct Bench {
    name: &'static str,
    source: &'static str,
    native: Native,
    /// A file of `json/data/` the program reads (`fetch.sh` fetches it).
    file: Option<&'static str>,
}

#[derive(Clone, Copy)]
enum Native {
    Plain(fn() -> i64),
    /// Given the text of the benchmark's file.
    File(fn(&str) -> i64),
}

macro_rules! bench {
    ($name:ident) => {
        Bench {
            name: stringify!($name),
            source: include_str!(concat!("../programs/", stringify!($name), ".ayu")),
            native: Native::Plain(native::$name),
            file: None,
        }
    };
}

/// `json_value.ayu` over one of the files `json/data/fetch.sh` fetches.
macro_rules! json_file {
    ($name:literal, $file:literal) => {
        Bench {
            name: $name,
            source: include_str!("../json/langs/ayu/json_value.ayu"),
            native: Native::File(with_serde::json_value),
            file: Some($file),
        }
    };
}

/// The same input and parse loop, with no walk of the resulting JSON tree.
macro_rules! json_parse_file {
    ($name:literal, $file:literal) => {
        Bench {
            name: $name,
            source: include_str!("../json/langs/ayu/json_parse.ayu"),
            native: Native::File(with_serde::json_parse),
            file: Some($file),
        }
    };
}

/// One of the orders' benchmarks in `json/langs/ayu`.
macro_rules! json {
    ($name:ident) => {
        Bench {
            name: stringify!($name),
            source: include_str!(concat!("../json/langs/ayu/", stringify!($name), ".ayu")),
            native: Native::Plain(with_serde::$name),
            file: None,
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
    json!(json_read),
    json!(json_write),
    bench!(topk),
    bench!(routes),
    json_file!("json_twitter", "twitter.json"),
    json_file!("json_citm", "citm_catalog.json"),
    json_file!("json_canada", "canada.json"),
    json_file!("json_github", "github_events.json"),
    json_file!("json_gsoc", "gsoc-2018.json"),
    json_file!("json_marine", "marine_ik.json"),
    json_file!("json_instruments", "instruments.json"),
    json_file!("json_random", "random.json"),
    json_file!("json_fhir", "synthea_fhir.json"),
    json_file!("json_gosource", "golang_source.json"),
    json_file!("json_unicode", "string_unicode.json"),
    json_parse_file!("json_parse_twitter", "twitter.json"),
    json_parse_file!("json_parse_citm", "citm_catalog.json"),
    json_parse_file!("json_parse_canada", "canada.json"),
    json_parse_file!("json_parse_github", "github_events.json"),
    json_parse_file!("json_parse_gsoc", "gsoc-2018.json"),
    json_parse_file!("json_parse_marine", "marine_ik.json"),
    json_parse_file!("json_parse_instruments", "instruments.json"),
    json_parse_file!("json_parse_random", "random.json"),
    json_parse_file!("json_parse_fhir", "synthea_fhir.json"),
    json_parse_file!("json_parse_gosource", "golang_source.json"),
    json_parse_file!("json_parse_unicode", "string_unicode.json"),
];

/// What `--doc` runs over the files instead of `json_value.ayu`.
const JSON_DOC: &str = include_str!("../json/langs/ayu/json_doc.ayu");

const JSON_DOC_LINEAR: &str = include_str!("../json/langs/ayu/json_doc_linear.ayu");

/// The line of a program that reads a file which the runner fills in.
const INPUT: &str = "fn input() -> String = \"\"";

/// The path of a benchmark's file, and whether it has been fetched.
fn data_file(b: &Bench) -> Option<(std::path::PathBuf, bool)> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("json/data")
        .join(b.file?);
    let there = path.is_file();
    Some((path, there))
}

/// The program `b` runs, and the text of its file (empty without one): the
/// text goes into the program as the string `input()` returns.
fn load(b: &Bench) -> Result<(String, String), String> {
    let Some((path, there)) = data_file(b) else {
        return Ok((b.source.to_string(), String::new()));
    };
    if !there {
        return Err(format!(
            "{}: {} is not there; bench/json/data/fetch.sh fetches it",
            b.name,
            path.display()
        ));
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !b.source.contains(INPUT) {
        return Err(format!("{}: the program has no `{INPUT}`", b.name));
    }
    let source = b.source.replacen(
        INPUT,
        &format!("fn input() -> String = \"{}\"", literal(&text)),
        1,
    );
    Ok((source, text))
}

/// `text` as the inside of an Ayu string literal (SPEC §3).
fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '$' => out.push_str("\\$"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Whether `b` runs here: a benchmark of a file not fetched is left out
/// unless it was named.
fn runs_here(b: &Bench, named: bool) -> bool {
    named || data_file(b).is_none_or(|(_, there)| there)
}

struct Measured {
    name: &'static str,
    result: i64,
    compile: Duration,
    jit: Duration,
    run: Duration,
    /// Each run's time, in order; `run` is their median.
    runs: Vec<Duration>,
    native: Duration,
}

/// Compiles and runs `b`, `runs` times each way. Fails if the Ayu program
/// and the Rust version disagree.
fn measure(b: &Bench, runs: usize, trace: bool) -> Result<Measured, String> {
    let (source, text) = load(b)?;
    let start = Instant::now();
    // As `ayu build` and `ayu run` compile it: without the checks of the
    // standard packages that their proofs leave out.
    let typed = ayu::check_with_before(&source, ayu::Mode::Build, |p| {
        ayu::std_proofs::apply(p);
        ayu::small_structs::split(p);
    })
    .map_err(|e| format!("{}: {e}", b.name))?;
    let wasm = ayu::generate_with(
        &typed,
        ayu::codegen::Options {
            trace,
            // As `ayu build` builds.
            expand: true,
            ..ayu::codegen::Options::default()
        },
    );
    let compile = start.elapsed();

    let start = Instant::now();
    let runner = Runner::new(&wasm).map_err(|e| format!("{}: {e}", b.name))?;
    let jit = start.elapsed();

    let mut result = None;
    let times = timed(runs, || {
        let (value, _) = runner
            .call("main", &[], RunOptions::default())
            .unwrap_or_else(|e| panic!("{}: {e}", b.name));
        result = value;
    });
    let mut expected = 0;
    let native = median(runs, || {
        expected = match b.native {
            Native::Plain(f) => f(),
            Native::File(f) => f(&text),
        }
    });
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
        run: middle(&times),
        runs: times,
        native,
    })
}

/// Builds `b` as `measure` does.
fn build(b: &Bench, trace: bool) -> Result<Vec<u8>, String> {
    let (source, _) = load(b)?;
    // As `ayu build` and `ayu run` compile it: without the checks of the
    // standard packages that their proofs leave out.
    let typed = ayu::check_with_before(&source, ayu::Mode::Build, |p| {
        ayu::std_proofs::apply(p);
        ayu::small_structs::split(p);
    })
    .map_err(|e| format!("{}: {e}", b.name))?;
    Ok(ayu::generate_with(
        &typed,
        ayu::codegen::Options {
            trace,
            // As `ayu build` builds.
            expand: true,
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
            "{:<12} {:>10} {:>10} {:>8}   {:>8} {:>8}",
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
        "{:<12} {:>7.1} ms {:>7.1} ms {:>+7.1}%   {:>8} {:>+8}{}",
        c.name,
        ms(c.before.0),
        ms(c.after.0),
        change * 100.0,
        c.after.1,
        c.after.1 as i64 - c.before.1 as i64,
        note
    );
}

/// The time of each of `runs` runs.
fn timed(runs: usize, mut f: impl FnMut()) -> Vec<Duration> {
    (0..runs.max(1))
        .map(|_| {
            let start = Instant::now();
            f();
            start.elapsed()
        })
        .collect()
}

fn middle(times: &[Duration]) -> Duration {
    let mut times = times.to_vec();
    times.sort();
    times[times.len() / 2]
}

fn median(runs: usize, f: impl FnMut()) -> Duration {
    middle(&timed(runs, f))
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn main() {
    let mut runs = 5;
    let mut json = false;
    let mut trace = false;
    // The files read with `json.index` into a `json.Doc`, not into a tree,
    // and the other benchmarks left out.
    let mut doc = None;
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
            "--doc" => doc = Some(JSON_DOC),
            "--doc-linear" => doc = Some(JSON_DOC_LINEAR),
            "--save" => save = Some(args.next().expect("--save takes a directory")),
            "--compare" => against = Some(args.next().expect("--compare takes a directory")),
            name if BENCHES.iter().any(|b| b.name == name) => only.push(a),
            other => {
                let names: Vec<&str> = BENCHES.iter().map(|b| b.name).collect();
                eprintln!(
                    "unknown argument {other:?}; usage: ayu-bench [--runs N] [--json] [--trace] [--doc | --doc-linear] [--save DIR | --compare DIR] [{}]",
                    names.join(" | ")
                );
                std::process::exit(2);
            }
        }
    }
    if cfg!(debug_assertions) {
        eprintln!("warning: a debug build; the times mean little (use `cargo run --release`)");
    }
    let benches: Vec<Bench> = BENCHES
        .iter()
        .filter(|b| doc.is_none() || b.file.is_some())
        .map(|b| Bench {
            source: doc.unwrap_or(b.source),
            ..*b
        })
        .collect();
    let chosen = || {
        benches
            .iter()
            .filter(|b| only.is_empty() || only.iter().any(|n| n == b.name))
            .filter(|b| runs_here(b, !only.is_empty()))
    };
    let missing: Vec<&str> = BENCHES
        .iter()
        .filter(|b| only.is_empty() && !runs_here(b, false))
        .map(|b| b.name)
        .collect();
    if !missing.is_empty() {
        eprintln!(
            "note: {} left out: their files are not fetched (bench/json/data/fetch.sh)",
            missing.join(", ")
        );
    }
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
    for b in chosen() {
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
                let ns: Vec<String> = m.runs.iter().map(|t| t.as_nanos().to_string()).collect();
                format!(
                    "{{\"name\":\"{}\",\"result\":{},\"compile_ms\":{:.3},\"jit_ms\":{:.3},\"run_ms\":{:.3},\"run_ns\":[{}],\"native_ms\":{:.3}}}",
                    m.name,
                    m.result,
                    ms(m.compile),
                    ms(m.jit),
                    ms(m.run),
                    ns.join(","),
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
            "{:<12} {:>10} {:>10} {:>10} {:>10}  ayu next to rust",
            "benchmark", "compile", "wasmtime", "ayu run", "rust"
        );
    }
    println!(
        "{:<12} {:>7.1} ms {:>7.1} ms {:>7.1} ms {:>7.1} ms  {}",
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
    #[test]
    fn linear_walk_counts_decoded_bytes_and_skips_the_auxiliary_list() {
        use super::*;
        let text = r#"{"a":[null,true,false,1,1.5,"x",{}],"\u0062":"\u00e9"}"#;
        let source = JSON_DOC_LINEAR
            .replace(
                INPUT,
                &format!("fn input() -> String = \"{}\"", literal(text)),
            )
            .replace("20000000", "0");
        let wasm = ayu::compile(&source).unwrap();
        let runner = Runner::new(&wasm).unwrap();
        let (value, _) = runner.call("main", &[], RunOptions::default()).unwrap();
        // Ten values, two key bytes and three string bytes.
        assert_eq!(value, Some(15));
    }

    /// Every program compiles, runs, and agrees with its Rust version.
    #[test]
    fn programs_agree_with_rust() {
        // (A benchmark of a file is checked where the file is fetched.)
        for b in super::BENCHES.iter().filter(|b| super::runs_here(b, false)) {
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
