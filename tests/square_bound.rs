//! `x * x <= n` bounds `x` by the square root of `n`, either side of 0
//! (`square_of` in `src/range.rs`): `while i * i <= n` in a sieve keeps `i`
//! below 1415 when `n` is 2,000,000, so `j + i` and `i * i` inside cannot
//! overflow. The product was checked, or the comparison would not have
//! been reached. Programs are built with the analysis and without it, and
//! must agree on every call: the same result, or the same failure at the
//! same site.

use ayu::runtime::{RunOptions, Runner};

fn build(src: &str, ranges: bool) -> Vec<u8> {
    let program = ayu::check(src).unwrap_or_else(|e| panic!("compile error: {e}\n{src}"));
    let options = ayu::codegen::Options {
        trace: false,
        ..Default::default()
    };
    let wasm = if ranges {
        ayu::codegen::generate(&program, options)
    } else {
        ayu::codegen::generate_without_ranges(&program, options)
    };
    wasmparser::validate(&wasm).expect("generated module must validate");
    wasm
}

fn outcome(runner: &Runner, name: &str, args: &[i64]) -> Result<Option<i64>, String> {
    runner
        .call(name, args, RunOptions::default())
        .map(|(v, _)| v)
        .map_err(|e| e.to_string())
}

/// The overflow sites of operations that kept their check.
fn checked(wasm: &[u8]) -> Vec<String> {
    let mut kept: Vec<String> = ayu::runtime::sites(wasm)
        .into_iter()
        .filter(|s| s.kind == "overflow")
        .map(|s| format!("{} {}:{} {}", s.func, s.line, s.col, s.text))
        .collect();
    kept.sort();
    kept
}

/// The largest `r` with `r * r` an `Int`.
const ROOT: i64 = 3_037_000_499;

const SRC: &str = "\
pub fn below(x: Int, n: Int) -> Int = if x * x <= n { x * 1000000 + 1 } else { 0 }
pub fn under(x: Int, n: Int) -> Int = if x * x < n { x + x + 1 } else { 0 }
pub fn left(x: Int, n: Int) -> Int = if n >= x * x { x * 1000000 + 1 } else { 0 }
pub fn left_strict(x: Int, n: Int) -> Int = if n > x * x { x * 1000000 + 1 } else { 0 }
pub fn not_above(x: Int, n: Int) -> Int = if !(x * x > n) { x * 1000000 + 1 } else { 0 }
pub fn above(x: Int, n: Int) -> Int = if x * x > n { x + 1 } else { 0 }
pub fn negative(x: Int) -> Int = if x * x <= -1 { x + 1 } else { 0 }
pub fn other(x: Int, y: Int) -> Int = if x * y <= 100 { x + 1 } else { 0 }
pub fn edge(x: Int) -> Int = if x * x <= 100 { x + 9223372036854775797 } else { 0 }
pub fn edge_lt(x: Int) -> Int = if x * x < 100 { x + 9223372036854775798 } else { 0 }
pub fn edge_low(x: Int) -> Int = if x * x <= 100 { x - 9223372036854775799 } else { 0 }
pub fn edge_above(x: Int) -> Int = if x * x >= 100 { x + 9223372036854775797 } else { 0 }
pub fn counts(from: Int, n: Int) -> Int {
  var i = from
  var c = 0
  while i * i <= n {
    c = c + i + 1
    i = i + 1
  }
  c
}
";

#[test]
fn the_bound_changes_no_result() {
    let with = Runner::new(&build(SRC, true)).unwrap();
    let without = Runner::new(&build(SRC, false)).unwrap();
    let xs = [
        i64::MIN,
        -ROOT - 2,
        -ROOT - 1,
        -ROOT,
        -ROOT + 1,
        -1415,
        -1414,
        -11,
        -10,
        -1,
        0,
        1,
        9,
        10,
        11,
        1414,
        1415,
        ROOT - 1,
        ROOT,
        ROOT + 1,
        ROOT + 2,
        i64::MAX,
    ];
    let ns = [
        i64::MIN,
        -1,
        0,
        1,
        99,
        100,
        101,
        2_000_000,
        ROOT * ROOT - 1,
        ROOT * ROOT,
        i64::MAX,
    ];
    let same = |name: &str, args: &[i64]| {
        assert_eq!(
            outcome(&with, name, args),
            outcome(&without, name, args),
            "{name}{args:?}"
        );
    };
    for &x in &xs {
        for &n in &ns {
            for name in [
                "below",
                "under",
                "left",
                "left_strict",
                "not_above",
                "above",
            ] {
                same(name, &[x, n]);
            }
            same("other", &[x, n]);
        }
        same("negative", &[x]);
        for name in ["edge", "edge_lt", "edge_low", "edge_above"] {
            same(name, &[x]);
        }
    }
    // Loops that end, or fail where `i * i` overflows.
    for (from, n) in [
        (2, 2_000_000),
        (-3, 10),
        (-1414, 2_000_000),
        (ROOT - 3, i64::MAX),
        (-ROOT - 1, i64::MAX),
        (5, -1),
    ] {
        same("counts", &[from, n]);
    }
    assert!(outcome(&with, "counts", &[ROOT - 3, i64::MAX]).is_err());
    assert!(outcome(&with, "below", &[ROOT + 1, i64::MAX]).is_err());
}

#[test]
fn a_square_bounds_its_root() {
    let kept = checked(&build(SRC, true));
    let at = |func: &str, line: usize, col: usize, op: &str| format!("{func} {line}:{col} {op}");
    // `x * 1000000 + 1` and `x + x + 1` are within an `Int` once `x * x` is at
    // most an `Int`, and so is `i + 1` while `i * i <= n`. `x * x <= 100`
    // gives `x <= 10` exactly, and `x * x < 100` gives `x <= 9`.
    for site in [
        at("below", 1, 57, "*"),
        at("below", 1, 67, "+"),
        at("under", 2, 56, "+"),
        at("under", 2, 60, "+"),
        at("left", 3, 56, "*"),
        at("left_strict", 4, 62, "*"),
        at("not_above", 5, 63, "*"),
        at("edge", 9, 50, "+"),
        at("edge_lt", 10, 52, "+"),
        at("counts", 18, 11, "+"),
    ] {
        assert!(!kept.contains(&site), "{site} is still checked: {kept:?}");
    }
    // The square itself, a bound from below, another variable, and `c`;
    // `x - (MAX - 8)` for `x` down to -10, and `x * x >= 100`.
    for site in [
        at("below", 1, 44, "*"),
        at("above", 6, 56, "+"),
        at("other", 8, 59, "+"),
        at("edge_low", 11, 54, "-"),
        at("edge_above", 12, 56, "+"),
        at("counts", 17, 11, "+"),
    ] {
        assert!(kept.contains(&site), "{site} is not checked: {kept:?}");
    }
}

#[test]
fn a_sieve_keeps_no_check_inside() {
    let src = std::fs::read_to_string("bench/programs/sieve.ayu").unwrap();
    let kept = checked(&build(&src, true));
    // `j = i * i`, `j = j + i` and `i = i + 1`.
    for site in ["main 8:17 *", "main 11:15 +", "main 14:11 +"] {
        assert!(!kept.iter().any(|k| k == site), "{site}: {kept:?}");
    }
}
