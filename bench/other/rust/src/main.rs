//! Prints `name result ms` for each benchmark, the median of the runs.
//!
//! ```text
//! ayu-bench-rust [--runs N] [name...]
//! ```

#[path = "../../../src/native.rs"]
mod native;

use std::time::Instant;

/// The Rust versions allocate with mimalloc: the system's allocator is slow
/// on some systems.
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
}
