//! Prints `name result ns ns ...` for each JSON benchmark: its result, and
//! the time of each run.
//!
//! ```text
//! ayu-bench-serde [--runs N] [name...]
//! ```
//!
//! A benchmark whose file is not in `../../data` is left out.
mod bench;

use std::time::Instant;

/// The Rust versions allocate with mimalloc, as serde_json's author measures
/// JSON libraries with jemalloc (serde-rs/json-benchmark) and simd-json's
/// readme advises: the system's allocator is slow on some systems.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

const FILES: [(&str, &str); 11] = [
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

fn measure(name: &str, runs: usize, run: impl Fn() -> i64) {
    let mut result = 0;
    let times: Vec<String> = (0..runs.max(1))
        .map(|_| {
            let start = Instant::now();
            result = run();
            start.elapsed().as_nanos().to_string()
        })
        .collect();
    println!("{name} {result} {}", times.join(" "));
}

fn main() {
    let (mut runs, mut names) = (5, Vec::new());
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--runs" => runs = args.next().expect("--runs N").parse().expect("a number"),
            _ => names.push(a),
        }
    }
    let wanted = |name: &str| names.is_empty() || names.iter().any(|n| n == name);
    if wanted("json_read") {
        measure("json_read", runs, bench::json_read);
    }
    if wanted("json_write") {
        measure("json_write", runs, bench::json_write);
    }
    for (name, file) in FILES {
        if wanted(name)
            && let Ok(text) = std::fs::read_to_string(format!("../../data/{file}"))
        {
            measure(name, runs, || bench::json_value(&text));
        }
    }
}
