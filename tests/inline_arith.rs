//! A small function of numbers whose body adds, subtracts or multiplies is
//! expanded where it is called (`inlinable` in `src/codegen.rs`), as one
//! that only compares already was: `map_room` in the prelude's `Map` is
//! `if n * 2 > (mask + 1) * 8 { mask * 2 + 1 } else { mask }`. An operation
//! of it that overflows fails at its own site, which names the function, as
//! it does in a call. A build with trace points expands nothing: both builds
//! must give the same result or the same failure, at the same site.
mod common;
use ayu::runtime::{RunOptions, Runner};
use common::{wasm, wasm_no_trace};
use wasmparser::{Operator, Parser, Payload};

const SRC: &str = "\
fn place(slot: Int) -> Int = slot.bit_and(4294967295) - 1
fn sum(a: Int, b: Int) -> Int = a + b
fn area(w: Int, h: Int) -> Int = w * h
fn clamp(x: Int, top: Int) -> Int = if x > top { top - 1 } else { x + 1 }
pub fn places(x: Int) -> Int = place(x) + place(x + 1)
pub fn sums(a: Int, b: Int) -> Int = sum(a, b)
pub fn areas(w: Int, h: Int) -> Int = area(w, h) + area(h, w)
pub fn clamps(x: Int, top: Int) -> Int = clamp(x, top) * 2
";

const EDGES: [i64; 11] = [
    i64::MIN,
    i64::MIN + 1,
    -4294967297,
    -1,
    0,
    1,
    3037000500,
    4294967295,
    4294967296,
    i64::MAX - 1,
    i64::MAX,
];

#[test]
fn expanded_calls_fail_where_calls_do() {
    let (traced, plain) = (wasm(SRC), wasm_no_trace(SRC));
    let runners = [Runner::new(&traced).unwrap(), Runner::new(&plain).unwrap()];
    let call = |name: &str, args: &[i64]| -> Vec<Result<Option<i64>, String>> {
        runners
            .iter()
            .map(|r| {
                r.call(name, args, RunOptions::default())
                    .map(|(v, _)| v)
                    .map_err(|e| e.to_string())
            })
            .collect()
    };
    let (mut ok, mut failed) = (0, 0);
    for &a in &EDGES {
        let mut cases = vec![("places", vec![a])];
        for &b in &EDGES {
            cases.push(("sums", vec![a, b]));
            cases.push(("areas", vec![a, b]));
            cases.push(("clamps", vec![a, b]));
        }
        for (name, args) in cases {
            let got = call(name, &args);
            assert_eq!(got[0], got[1], "{name}{args:?}");
            if got[0].is_ok() {
                ok += 1;
            } else {
                failed += 1;
            }
        }
    }
    // Both kinds happen.
    assert!(ok > 100 && failed > 100, "{ok} results, {failed} failures");
    // A failure names the expanded function's own operation.
    let err = call("sums", &[i64::MAX, 1]).remove(1).unwrap_err();
    assert!(err.contains("`+` at 2:35 in 'sum'"), "{err}");
}

#[test]
fn such_calls_are_expanded() {
    let mut calls = 0;
    for payload in Parser::new(0).parse_all(&wasm_no_trace(SRC)) {
        if let Payload::CodeSectionEntry(body) = payload.unwrap() {
            for op in body.get_operators_reader().unwrap() {
                calls += usize::from(matches!(op.unwrap(), Operator::Call { .. }));
            }
        }
    }
    // Seven calls written, none made.
    assert_eq!(calls, 0);
}
