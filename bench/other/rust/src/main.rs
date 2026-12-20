//! Prints `name result ms` for each benchmark, the median of the runs.
//!
//! ```text
//! ayu-bench-rust [--runs N] [name...]
//! ```
//!
//! The JSON files are those of `../../data`; a benchmark whose file is not
//! there (or cannot be read, as in Wasm) is left out.

#[path = "../../../src/native.rs"]
mod native;

use std::time::Instant;

/// The Rust versions allocate with mimalloc, as serde_json's author measures
/// JSON libraries with jemalloc (serde-rs/json-benchmark) and simd-json's
/// readme advises: the system's allocator is slow on some systems.
/// (Wasm has only its own.)
#[cfg(not(target_family = "wasm"))]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

const BENCHES: &[(&str, fn() -> i64)] = &[
    ("fib", native::fib),
    ("collatz", native::collatz),
    ("lists", native::lists),
    ("arrays", native::arrays),
    ("sieve", native::sieve),
    ("trees", native::trees),
    ("maps", native::maps),
    ("strings", native::strings),
    ("words", native::words),
    ("results", native::results),
    ("sha256", native::sha256),
    ("csvcheck", native::csvcheck),
    ("topk", native::topk),
    ("routes", native::routes),
    ("json_read", native::json_read),
    ("json_write", native::json_write),
];

const FILES: &[(&str, &str)] = &[
    ("json_twitter", "twitter.json"),
    ("json_citm", "citm_catalog.json"),
    ("json_canada", "canada.json"),
    ("json_github", "github_events.json"),
    ("json_gsoc", "gsoc-2018.json"),
    ("json_marine", "marine_ik.json"),
    ("json_instruments", "instruments.json"),
    ("json_random", "random.json"),
    ("json_fhir", "synthea_fhir.json"),
    ("json_gosource", "golang_source.json"),
    ("json_unicode", "string_unicode.json"),
];

/// Prints the median of `runs` runs.
fn measure(name: &str, runs: usize, run: impl Fn() -> i64) {
    let mut result = 0;
    let mut times: Vec<f64> = (0..runs.max(1))
        .map(|_| {
            let start = Instant::now();
            result = run();
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!("{name} {result} {:.3}", times[times.len() / 2]);
}

fn main() {
    let mut runs = 5;
    let mut only = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--runs" {
            runs = args
                .next()
                .and_then(|n| n.parse().ok())
                .expect("--runs takes a number");
        } else {
            only.push(a);
        }
    }
    let wanted = |name: &str| only.is_empty() || only.iter().any(|n| n == name);
    for (name, run) in BENCHES {
        if wanted(name) {
            measure(name, runs, run);
        }
    }
    let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data");
    for (name, file) in FILES {
        if wanted(name)
            && let Ok(text) = std::fs::read_to_string(format!("{data}/{file}"))
        {
            measure(name, runs, || native::json_value(&text));
        }
    }
}
