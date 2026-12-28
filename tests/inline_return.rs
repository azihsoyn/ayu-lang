//! A small function of numbers whose body is statements, with early
//! `return`s, is expanded where it is called (`inlinable` in
//! `src/codegen.rs`), as one that returns a `Result` already was: its body
//! goes in a block, and a `return` branches to the block's end with its
//! value, not out of the caller. Something that fails in it fails at its
//! own site, which names the function. A function that calls itself is not
//! expanded. A build with trace points expands nothing: both builds must
//! give the same result or the same failure.
mod common;
use ayu::runtime::{RunOptions, Runner};
use common::{wasm, wasm_no_trace};
use wasmparser::{Name, NameSectionReader, Operator, Parser, Payload};

const SRC: &str = "
fn digit(d: Int) -> Int = if d >= 0 && d <= 9 { d } else { -1 }

fn pair(a: Int, b: Int) -> Int {
  let x = digit(a)
  if x < 0 { return -1 }
  let y = digit(b)
  if y < 0 { return -1 }
  x * 10 + y
}

// Returns in nested branches, a variable assigned again, and a division.
fn classify(a: Int, b: Int) -> Int {
  var k = a
  if a > b {
    if b == 0 { return 1000 }
    k = a / b
    if k > 100 { return 100 }
  } else {
    k = b - a
  }
  k * 2 + 1
}

fn positive(x: Float) -> Bool {
  if x > 0.0 { return true }
  false
}

fn halve(x: Float) -> Float {
  if x < 0.0 { return 0.0 - x / 2.0 }
  x / 2.0
}

fn grade(n: Int) -> Char {
  if n >= 90 { return 'A' }
  if n >= 70 { return 'B' }
  'C'
}

// A division and a remainder, which fail for 0 and for `MIN / -1`.
fn ratio(a: Int, b: Int) -> Int {
  if a < 0 { return 0 - a % b }
  a / b
}

fn sum_to(n: Int) -> Int {
  if n <= 0 { return 0 }
  n + sum_to(n - 1)
}

// The callers do something after each call: a `return` that left the
// caller would skip it.
pub fn pairs(a: Int, b: Int) -> Int = pair(a, b) * 3 + pair(b, a) + 7
pub fn classes(a: Int, b: Int) -> Int = classify(a, b) + classify(b, a) * 10000
pub fn floats(a: Int) -> Int {
  let x = a.to_float() / 4.0
  let p = if positive(x) { 1 } else { 0 }
  p + (halve(x) * 8.0).to_int() * 10
}
pub fn grades(n: Int) -> Int = grade(n).to_int() * 1000 + grade(n - 25).to_int()
pub fn sums(n: Int) -> Int = sum_to(n) + 1
pub fn ratios(a: Int, b: Int) -> Int = ratio(a, b) * 2 + 1
";

const EDGES: [i64; 14] = [
    i64::MIN,
    i64::MIN + 1,
    -1000,
    -10,
    -1,
    0,
    1,
    5,
    9,
    10,
    75,
    95,
    1000,
    i64::MAX,
];

#[test]
fn expanded_bodies_return_where_calls_do() {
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
        let mut cases = vec![("floats", vec![a]), ("grades", vec![a])];
        for &b in &EDGES {
            cases.push(("pairs", vec![a, b]));
            cases.push(("classes", vec![a, b]));
            cases.push(("ratios", vec![a, b]));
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
    assert!(ok > 200 && failed > 20, "{ok} results, {failed} failures");
    // Values worked out by hand.
    let one = |name: &str, args: &[i64]| call(name, args).remove(1).unwrap().unwrap();
    assert_eq!(one("pairs", &[3, 4]), 34 * 3 + 43 + 7);
    assert_eq!(one("pairs", &[3, 12]), -3 - 1 + 7);
    assert_eq!(one("classes", &[7, 0]), 1000 + 15 * 10000);
    assert_eq!(one("classes", &[500, 2]), 100 + 997 * 10000);
    assert_eq!(one("classes", &[9, 4]), 5 + 11 * 10000);
    assert_eq!(one("floats", &[-8]), 80);
    assert_eq!(one("floats", &[8]), 1 + 80);
    assert_eq!(one("grades", &[95]), 65 * 1000 + 66);
    assert_eq!(one("sums", &[10]), 56);
    // A failure in an expanded body names the function it is written in.
    let err = call("classes", &[i64::MIN, -1]).remove(1).unwrap_err();
    assert!(err.contains("in 'classify'"), "{err}");
    for args in [[5, 0], [-5, 0], [i64::MIN, -1]] {
        let got = call("ratios", &args);
        assert_eq!(got[0], got[1], "ratios{args:?}");
        let err = got[1].clone().unwrap_err();
        assert!(err.contains("in 'ratio'"), "{err}");
    }
}

/// The calls of each function in the plain build, and how many
/// instructions each function has.
fn calls_of(
    w: &[u8],
) -> (
    std::collections::HashMap<String, usize>,
    std::collections::HashMap<String, usize>,
) {
    let mut names = std::collections::HashMap::new();
    let mut calls = Vec::new();
    let mut sizes = Vec::new();
    let mut imported = 0;
    for payload in Parser::new(0).parse_all(w) {
        match payload.unwrap() {
            Payload::CustomSection(c) if c.name() == "name" => {
                let r = NameSectionReader::new(wasmparser::BinaryReader::new(
                    c.data(),
                    c.data_offset(),
                ));
                for n in r {
                    if let Name::Function(map) = n.unwrap() {
                        for naming in map {
                            let naming = naming.unwrap();
                            names.insert(naming.index, naming.name.to_string());
                        }
                    }
                }
            }
            Payload::ImportSection(r) => {
                imported = r
                    .into_imports()
                    .filter(|i| matches!(i.as_ref().unwrap().ty, wasmparser::TypeRef::Func(_)))
                    .count() as u32;
            }
            Payload::CodeSectionEntry(body) => {
                let mut n = 0;
                for op in body.get_operators_reader().unwrap() {
                    n += 1;
                    if let Operator::Call { function_index } = op.unwrap() {
                        calls.push(function_index);
                    }
                }
                sizes.push(n);
            }
            _ => {}
        }
    }
    let mut out = std::collections::HashMap::new();
    for c in calls {
        if let Some(n) = names.get(&c) {
            *out.entry(n.clone()).or_insert(0) += 1;
        }
    }
    let size = sizes
        .iter()
        .enumerate()
        .filter_map(|(k, n)| names.get(&(imported + k as u32)).map(|f| (f.clone(), *n)))
        .collect();
    (out, size)
}

#[test]
fn such_calls_are_expanded_but_recursion_is_not() {
    let (calls, size) = calls_of(&wasm_no_trace(SRC));
    for f in [
        "digit", "pair", "classify", "positive", "halve", "grade", "ratio",
    ] {
        assert_eq!(calls.get(f), None, "{f} is still called: {calls:?}");
    }
    // `sums` calls `sum_to`, whose body is not put in its place: a few
    // instructions around one call.
    assert!(calls.get("sum_to").is_some_and(|n| *n >= 1), "{calls:?}");
    assert!(size["sums"] < 25, "{size:?}");
}

/// A method that returns an `Option` and only reads `self` (lent, as
/// `json.Doc.as_int` reads its tape) is expanded where `self` is the
/// caller's variable: the body reads the variable without a reference, and
/// a string it makes is the caller's to drop. Where `self` is passed for
/// the last time it is moved, so the call stays a call, which drops it.
/// Both builds give the same results, and many rounds take no more memory
/// than a few: nothing is dropped twice or left behind.
const LENT: &str = r#"
struct Table { cells: Array[Int], names: Array[String], title: String }

fn named(names: Array[String], i: Int) -> String =
  if 0 <= i && i < names.len() { names.at(i) + "!" } else { "" }

impl Table {
  fn cell(self, i: Int) -> Option[Int] {
    if i < 0 { return None }
    if i < self.cells.len() { Some(self.cells.at(i)) } else { None }
  }

  fn name(self, i: Int) -> Option[String] =
    if i >= 0 && i < self.cells.len() { Some(named(self.names, i)) } else { None }

  fn titled(self, n: Int) -> Option[Int] =
    if self.title.len() > n { Some(self.title.len()) } else { None }
}

fn table(n: Int) -> Table =
  Table { cells: [n, n + 1, n + 2], names: ["a${n}", "b", "c"], title: "t${n}" }

fn look(t: Table, i: Int) -> Int {
  var sum = 0
  match t.cell(i) {
    Some(x) => sum = sum + x
    None => sum = sum + 1000
  }
  match t.name(i) {
    Some(s) => sum = sum + s.len() * 10
    None => sum = sum + 2000
  }
  match t.titled(1) {
    Some(x) => sum = sum + x * 100
    None => {}
  }
  sum
}

// `t` is this function's, and passed for the last time: moved, not lent.
fn last(n: Int, i: Int) -> Int {
  let t = table(n)
  match t.name(i) {
    Some(s) => s.len()
    None => -1
  }
}

pub fn reads(rounds: Int) -> Int {
  var total = 0
  var round = 0
  while round < rounds {
    let t = table(round % 7)
    var i = -1
    while i < 5 {
      total = total + look(t, i)
      i = i + 1
    }
    total = total + last(round % 3, round % 4)
    round = round + 1
  }
  total
}
"#;

#[test]
fn a_lent_self_is_read_where_the_body_is_expanded() {
    let (traced, plain) = (wasm(LENT), wasm_no_trace(LENT));
    let run = |w: &[u8], n: i64| {
        Runner::new(w)
            .unwrap()
            .call("reads", &[n], RunOptions::default())
            .unwrap()
    };
    for n in [1, 7, 50] {
        assert_eq!(run(&traced, n).0, run(&plain, n).0, "reads({n})");
    }
    // One round, by hand: for i = -1 and 3..4 no cell and no name; for
    // 0..2 the cell, and a name of 3 bytes ("a0!") or 2 ("b!", "c!"); the
    // title "t0" is longer than 1 each time; `last(0, 0)` is "a0!".
    let one = 1000 + 2000 + 200;
    let expected = 3 * one + (200 + 30) + (1 + 200 + 20) + (2 + 200 + 20) + 3;
    assert_eq!(run(&plain, 1).0, Some(expected));
    let pages = |n: i64| run(&plain, n).1.memory_pages;
    assert_eq!(pages(20), pages(20_000));
    let (calls, _) = calls_of(&plain);
    assert_eq!(calls.get("Table.cell"), None, "{calls:?}");
    // Expanded in `look`, called in `last`.
    assert_eq!(calls.get("Table.name"), Some(&1), "{calls:?}");
}
