// `ayu bench` on the modules that the compiler written in Ayu makes: each
// benchmark allocates what it does in the Rust compiler's module.
mod common;
use ayu::runtime::{BenchOptions, Sample, bench_names, run_benches, test_names};
use common::*;
use std::time::Duration;

const BENCHES: &str = r#"
fn build(n: Int) -> List[Int] {
  var xs: List[Int] = Nil
  for i in 0..n {
    xs = Cons(i, xs)
  }
  xs
}

fn length(n: Int) -> Int = build(n).len()

test "not a benchmark" { assert_eq(length(3), 3) }
bench "builds" { measure { build(100) } }
bench "walks" {
  let xs = build(1000)
  measure { xs.len() }
}
bench "a float" {
  let x = 1.5
  measure { x * 2.0 }
}
bench "a bool" {
  let x = 3
  measure { x > 2 }
}
bench "text" {
  let n = 12
  measure { "n is ${n}" }
}
bench "nothing" { measure {} }
bench "fails" { measure { assert_eq(1, 2) } }
"#;

const TASKS: &str = r#"
fn length(n: Int) -> Int = Array.filled(n, 1).to_list().len()

bench "two tasks" with Spawn {
  measure {
    let a = spawn length(100)
    let b = spawn length(50)
    let _ = a.join()
    b.join()
  }
}
"#;

fn measured(module: &[u8], time: u64) -> Vec<(String, Result<Sample, String>)> {
    let options = BenchOptions {
        time: Duration::from_millis(time),
        samples: 1,
        ..BenchOptions::default()
    };
    run_benches(module, None, "", options)
        .unwrap()
        .into_iter()
        .map(|r| (r.name, r.now))
        .collect()
}

/// Both compilers' modules of the benchmarks in `src`.
fn both(name: &str, src: &str, count: usize) -> [Vec<u8>; 2] {
    let made = benches_by_selfhost(name, src);
    wasmparser::validate(&made).expect("generated module must validate");
    assert_eq!(bench_names(&made).len(), count);
    assert!(test_names(&made).is_empty());
    [made, ayu::compile_benches(src).unwrap()]
}

/// How many rounds settle what one round allocates, whatever the threads
/// that run tasks allocate once (some KiB each).
const ROUNDS: i64 = 20_000;

#[test]
fn tasks_allocate_the_same() {
    for module in both("bench-tasks", TASKS, 1) {
        // As long as it takes for enough rounds.
        let s = (0..8)
            .map(|k| measured(&module, 500 << k).remove(0).1.unwrap())
            .find(|s| s.rounds >= ROUNDS)
            .expect("enough rounds");
        // Each round allocates 156 objects of 5008 bytes. What is left is
        // allocated once: less than one object, or 8 bytes, a round, and a
        // size is a multiple of 8, so no other numbers would do.
        let rounds = s.rounds as f64;
        let objects = (s.objects * rounds).round() - 156.0 * rounds;
        let bytes = (s.bytes * rounds).round() - 5008.0 * rounds;
        assert!((0.0..rounds).contains(&objects), "{objects} of {rounds}");
        assert!((0.0..8.0 * rounds).contains(&bytes), "{bytes} of {rounds}");
    }
}

#[test]
fn benchmarks_agree() {
    let counts = both("benches", BENCHES, 7).map(|module| {
        measured(&module, 10)
            .into_iter()
            .map(|(name, now)| format!("{name}: {:?}", now.map(|s| (s.objects, s.bytes))))
            .collect::<Vec<_>>()
    });
    assert_eq!(counts[0], counts[1]);
    // A module with tests has no benchmark.
    let tests = tests_by_selfhost("bench-tests", BENCHES);
    assert_eq!(test_names(&tests), ["not a benchmark"]);
    assert!(bench_names(&tests).is_empty());
}
