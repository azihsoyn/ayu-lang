//! The json benchmarks (`../../src/native.rs` has them with serde_json) with
//! simd-json, a port of simdjson to Rust:
//!
//!     ayu-bench-simdjson owned|borrowed [--runs N] [--data DIR] [name...]
//!
//! Prints `name result ms`. `owned` copies each string out of the text, as
//! Ayu, serde_json, Go and Node do; `borrowed` leaves them there, so its tree
//! is of use only while the text is kept. simd-json writes into the text it
//! reads, so each round reads a copy of it. Making the copy is not in its
//! time: a program reads a text once, and serde-rs/json-benchmark leaves it
//! out too.
use std::cell::Cell;
use std::hint::black_box;
use std::time::{Duration, Instant};

/// The Rust versions allocate with mimalloc, as serde_json's author measures
/// JSON libraries with jemalloc (serde-rs/json-benchmark) and simd-json's
/// readme advises: the system's allocator is slow on some systems.
#[cfg(not(target_family = "wasm"))]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

thread_local! {
    /// What this run has spent on copies.
    static COPYING: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

fn copy_of(text: &[u8]) -> Vec<u8> {
    let start = Instant::now();
    let copy = black_box(text).to_vec();
    COPYING.set(COPYING.get() + start.elapsed());
    copy
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Order {
    id: i64,
    customer: String,
    status: i64,
    amount: i64,
    day: i64,
}

fn orders(n: i64) -> Vec<Order> {
    let words: Vec<&str> = "pretty large big small tall short long handsome plain quaint clean \
         elegant easy angry crazy helpful mushy odd unsightly adorable table chair house desk car \
         pony cookie burger pizza mouse"
        .split_whitespace()
        .collect();
    let mut x: i64 = black_box(42);
    (0..n)
        .map(|i| {
            x = (x * 1_103_515_245 + 12345) % 2_147_483_648;
            let (a, b) = (words[(x % 30) as usize], words[(x / 30 % 30) as usize]);
            Order {
                id: i,
                customer: format!("{a} {b}"),
                status: x % 4,
                amount: 100 + x % 99900,
                day: x % 365,
            }
        })
        .collect()
}

fn json_read() -> i64 {
    let text = serde_json::to_string(&orders(black_box(10_000))).unwrap();
    let mut total = 0;
    for _ in 0..10 {
        let mut copy = copy_of(text.as_bytes());
        let all: Vec<Order> = simd_json::serde::from_slice(&mut copy).unwrap();
        for o in all {
            total += o.amount + o.day + o.customer.len() as i64;
        }
    }
    total
}

fn json_write() -> i64 {
    let all = orders(black_box(10_000));
    let mut total = 0;
    for _ in 0..10 {
        total += simd_json::serde::to_string(black_box(&all)).unwrap().len() as i64;
    }
    total
}

fn count_owned(v: &simd_json::OwnedValue) -> i64 {
    match v {
        simd_json::OwnedValue::String(s) => 1 + s.len() as i64,
        simd_json::OwnedValue::Array(xs) => 1 + xs.iter().map(count_owned).sum::<i64>(),
        simd_json::OwnedValue::Object(o) => {
            1 + o
                .iter()
                .map(|(k, x)| k.len() as i64 + count_owned(x))
                .sum::<i64>()
        }
        _ => 1,
    }
}

fn count_borrowed(v: &simd_json::BorrowedValue) -> i64 {
    match v {
        simd_json::BorrowedValue::String(s) => 1 + s.len() as i64,
        simd_json::BorrowedValue::Array(xs) => 1 + xs.iter().map(count_borrowed).sum::<i64>(),
        simd_json::BorrowedValue::Object(o) => {
            1 + o
                .iter()
                .map(|(k, x)| k.len() as i64 + count_borrowed(x))
                .sum::<i64>()
        }
        _ => 1,
    }
}

fn json_value(borrowed: bool, text: &[u8]) -> i64 {
    let rounds = 20_000_000 / text.len() as i64 + 1;
    let mut total = 0;
    for _ in 0..rounds {
        let mut copy = copy_of(text);
        total += if borrowed {
            count_borrowed(&simd_json::to_borrowed_value(&mut copy).unwrap())
        } else {
            count_owned(&simd_json::to_owned_value(&mut copy).unwrap())
        };
    }
    total
}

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

fn main() {
    let mut args = std::env::args().skip(1);
    let borrowed = match args.next().as_deref() {
        Some("owned") => false,
        Some("borrowed") => true,
        _ => panic!("say `owned` or `borrowed` first"),
    };
    let (mut runs, mut data, mut names) = (5, String::from("../../data"), Vec::new());
    while let Some(a) = args.next() {
        match a.as_str() {
            "--runs" => runs = args.next().expect("--runs N").parse().expect("a number"),
            "--data" => data = args.next().expect("--data DIR"),
            _ => names.push(a),
        }
    }
    let wanted = |name: &str| names.is_empty() || names.iter().any(|n| n == name);
    let time = |name: &str, run: &dyn Fn() -> i64| {
        let mut result = 0;
        let mut times: Vec<f64> = (0..runs)
            .map(|_| {
                COPYING.set(Duration::ZERO);
                let start = Instant::now();
                result = run();
                (start.elapsed() - COPYING.get()).as_secs_f64() * 1000.0
            })
            .collect();
        times.sort_by(f64::total_cmp);
        println!("{name} {result} {:.3}", times[times.len() / 2]);
    };
    if wanted("json_read") {
        time("json_read", &json_read);
    }
    if wanted("json_write") {
        time("json_write", &json_write);
    }
    for (name, file) in FILES {
        // A file that was not fetched is left out, as the runner does.
        if wanted(name)
            && let Ok(text) = std::fs::read(format!("{data}/{file}"))
        {
            time(name, &|| json_value(borrowed, &text));
        }
    }
}
