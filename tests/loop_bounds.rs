//! A counted loop whose reads of arrays are all in bounds, which is known
//! before its first round, runs without their checks (`in_bounds_of` in
//! `src/codegen.rs`). A build with trace points keeps every check, so the
//! two are compared: the same value, or the same failure at the same read.
mod common;
use ayu::runtime::{RunOptions, Runner};
use common::{wasm, wasm_no_trace};

const SRC: &str = r#"
fn filled(n: Int, by: Int) -> Array[Int] {
  var a: Array[Int] = []
  var i = 0
  while i < n {
    a = a.push(i * by + 1)
    i = i + 1
  }
  a
}

fn pack(a: Int, b: Int, c: Int, d: Int) -> Int = ((a * 37 + b) * 37 + c) * 37 + d

// Two reads, of arrays of different lengths: which fails says the round.
pub fn two(from: Int, to: Int, k: Int, lens: Int) -> Int {
  let a = filled(lens / 64, 3)
  let b = filled(lens % 64, 5)
  var sum = 0
  for j in from..to {
    sum = sum + a.at(k + j) * b.at(j)
  }
  sum
}

// `j + k`, the same array at both, and a read under a condition.
pub fn mixed(from: Int, to: Int, k: Int, lens: Int) -> Int {
  let a = filled(lens / 64, 3)
  var sum = 0
  for j in from..to {
    if j % 3 != 1 { sum = sum + a.at(j + k) }
    sum = sum - a.at(j)
  }
  sum
}

// `break`, `continue` and `return` out of both copies of the loop, inside
// a loop of their own to leave.
pub fn leaves(from: Int, to: Int, k: Int, lens: Int) -> Int {
  let a = filled(lens / 64, 3)
  var sum = 0
  var round = 0
  while round < 3 {
    round = round + 1
    for j in from..to {
      if j == k { continue }
      if j == k + 3 { break }
      if j == k + 2 && round == 2 { return sum - 1000000 }
      sum = sum + a.at(j) + round
    }
    if sum > 100000 { break }
  }
  sum
}

// Loops the checks stay in: the array is assigned, or `k` is, in a round.
pub fn assigned(from: Int, to: Int, k: Int, lens: Int) -> Int {
  var a = filled(lens / 64, 3)
  let short = filled(lens % 64, 5)
  var at = k
  var sum = 0
  for j in from..to {
    sum = sum + a.at(j)
    if j == k { a = short }
  }
  for j in from..to {
    sum = sum + short.at(at + j)
    at = at + 1
  }
  sum
}

// Strings, which are counted: the reads of the loop hold no reference.
pub fn texts(from: Int, to: Int, k: Int, lens: Int) -> Int {
  var a: Array[String] = []
  var i = 0
  while i < lens / 64 {
    a = a.push("n" + i.to_string())
    i = i + 1
  }
  var sum = 0
  for j in from..to {
    sum = sum + a.at(k + j).len() + j
  }
  sum
}
"#;

#[test]
fn a_loop_without_its_checks_does_what_the_loop_with_them_does() {
    // Compiled once each: compiling, not running, is what a call costs.
    let with = Runner::new(&wasm(SRC)).unwrap();
    let without = Runner::new(&wasm_no_trace(SRC)).unwrap();
    let ends = [-2, -1, 0, 1, 2, 5, 9, 10, 11, 12];
    let (mut ran, mut failed) = (0, 0);
    for name in ["two", "mixed", "leaves", "assigned", "texts"] {
        for from in ends {
            for to in ends {
                for k in [-3, -1, 0, 1, 2, 4] {
                    for lens in [0, 10, 64 * 10, 64 * 10 + 10, 64 * 12 + 9, 64 * 9 + 12] {
                        let args = [from, to, k, lens];
                        let outcome = |m: &Runner| match m.call(name, &args, RunOptions::default())
                        {
                            Ok((v, _)) => format!("{v:?}"),
                            Err(e) => format!("failed: {e}"),
                        };
                        let (a, b) = (outcome(&with), outcome(&without));
                        assert_eq!(a, b, "{name}{args:?}");
                        ran += 1;
                        failed += usize::from(a.starts_with("failed"));
                    }
                }
            }
        }
    }
    // Both kinds of run are among them.
    assert!(
        failed > ran / 10 && ran - failed > ran / 10,
        "{failed} of {ran}"
    );
}

/// The loop is there twice in the module without trace points, and the copy
/// that runs has no check: the module compares an index with a length as
/// often as the one with trace points, whose one loop has both checks.
#[test]
fn the_checks_are_made_once_before_the_loop() {
    use wasmparser::{Operator, Parser, Payload};
    fn count(wasm: &[u8], is: fn(&Operator) -> bool) -> usize {
        let mut n = 0;
        for payload in Parser::new(0).parse_all(wasm) {
            if let Payload::CodeSectionEntry(body) = payload.unwrap() {
                for op in body.get_operators_reader().unwrap() {
                    n += usize::from(is(&op.unwrap()));
                }
            }
        }
        n
    }
    let src = r#"
pub fn dot(q: Array[Float], vs: Array[Float], i: Int) -> Float {
  var dot = 0.0
  let base = i * 64
  for j in 0..64 {
    dot = dot + q.at(j) * vs.at(base + j)
  }
  dot
}
"#;
    let (with, without) = (wasm(src), wasm_no_trace(src));
    let mul = |op: &Operator| matches!(op, Operator::F64Mul);
    let check = |op: &Operator| matches!(op, Operator::I64GeU);
    assert_eq!((count(&with, mul), count(&without, mul)), (1, 2));
    assert_eq!((count(&with, check), count(&without, check)), (2, 2));
}
