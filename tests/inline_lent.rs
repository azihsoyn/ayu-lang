//! A small function of numbers that also reads an `Array` or `Bytes` it
//! borrows (its length, its elements that are numbers) is expanded where it
//! is called (`inlinable` in `src/codegen.rs`), with the argument lent where
//! it is, and what the function `ensures` checked there. Something that
//! fails in it (an index past the end, an `ensures`) fails at its own site,
//! with the same message. A build with trace points expands nothing: both
//! builds must give the same result or the same failure.
mod common;
use ayu::runtime::{RunOptions, Runner};
use common::{wasm, wasm_no_trace};
use wasmparser::{Name, NameSectionReader, Operator, Parser, Payload};

const SRC: &str = "
// The byte at `i`, or -1 outside `b`.
fn byte(b: Bytes, i: Int) -> Int where -1 <= result && result <= 255
  ensures (0 <= i && i < b.len()) == (result >= 0)
  = if 0 <= i && i < b.len() { b.at(i) } else { -1 }

// Reads without a check of its own: past the end, `at` fails.
fn third(xs: Array[Int], i: Int) -> Int = xs.at(i) * 3

// What it ensures does not hold past the end.
fn wrong(b: Bytes, i: Int) -> Int ensures result >= 0 = b.len() - i

// Statements and a `return`, over two arrays.
fn longer(a: Array[Int], b: Array[Int]) -> Int {
  if a.len() > b.len() { return a.len() }
  b.len()
}

fn text() -> Bytes = \"hello, world\".to_bytes()

pub fn bytes_at(i: Int) -> Int {
  let b = text()
  byte(b, i) * 1000 + byte(b, i + 1) + b.len()
}

pub fn thirds(i: Int) -> Int {
  let xs = [5, 6, 7, 8]
  third(xs, i) + xs.len()
}

pub fn wrongs(i: Int) -> Int {
  let b = text()
  wrong(b, i) + 1
}

pub fn longers(n: Int) -> Int {
  var a: Array[Int] = []
  for k in 0..n.bit_and(7) {
    a = a.push(k)
  }
  let b = [1, 2, 3]
  longer(a, b) * 10 + longer(b, a)
}

// Arrays read for the last time where the body is put: each is dropped
// there, once, as the call would have dropped it, and what is made next
// takes its memory.
pub fn last_reads(n: Int) -> Int {
  var total = 0
  for k in 0..2000 {
    let xs = [k, n, 3]
    let ys = [n, k]
    total = total + longer(xs, ys)
    let zs = [k, k, k, k, k]
    total = total + zs.len() + zs.at(4) - k
  }
  total
}

// The array is also given to a function that takes it (a reference is
// counted for that one, which is worked out before the call): the read
// still sees the array as it was.
fn count(xs: Array[Int]) -> Int = xs.push(4).len()
fn first_of(xs: Array[Int], n: Int) -> Int = if xs.len() > 0 { xs.at(0) + n } else { n }
pub fn given_away(i: Int) -> Int {
  let xs = [i, 2, 3]
  first_of(xs, count(xs))
}
";

const EDGES: [i64; 12] = [i64::MIN, -100, -2, -1, 0, 1, 3, 4, 11, 12, 100, i64::MAX];

#[test]
fn expanded_reads_give_what_calls_do() {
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
        for name in [
            "bytes_at",
            "thirds",
            "wrongs",
            "longers",
            "given_away",
            "last_reads",
        ] {
            let got = call(name, &[a]);
            assert_eq!(got[0], got[1], "{name}({a})");
            if got[0].is_ok() {
                ok += 1;
            } else {
                failed += 1;
            }
        }
    }
    assert!(ok > 30 && failed > 5, "{ok} results, {failed} failures");
    // Values worked out by hand.
    let one = |name: &str, args: &[i64]| call(name, args).remove(1).unwrap().unwrap();
    assert_eq!(one("bytes_at", &[0]), 104 * 1000 + 101 + 12);
    assert_eq!(one("bytes_at", &[11]), 100 * 1000 - 1 + 12);
    assert_eq!(one("bytes_at", &[-1]), -1000 + 104 + 12);
    assert_eq!(one("thirds", &[2]), 21 + 4);
    assert_eq!(one("longers", &[5]), 50 + 5);
    assert_eq!(one("longers", &[1]), 30 + 3);
    assert_eq!(one("given_away", &[7]), 11);
    assert_eq!(one("last_reads", &[1]), 2000 * (3 + 5));
    // A failure in an expanded body names the function it is written in.
    let err = call("thirds", &[4]).remove(1).unwrap_err();
    assert!(err.contains("'at' requires"), "{err}");
    let err = call("wrongs", &[100]).remove(1).unwrap_err();
    assert!(err.contains("'wrong' ensures"), "{err}");
}

/// The functions the plain build still calls by name.
fn called(w: &[u8]) -> std::collections::HashSet<String> {
    let mut names = std::collections::HashMap::new();
    let mut calls = Vec::new();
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
            Payload::CodeSectionEntry(body) => {
                for op in body.get_operators_reader().unwrap() {
                    if let Operator::Call { function_index } = op.unwrap() {
                        calls.push(function_index);
                    }
                }
            }
            _ => {}
        }
    }
    calls
        .into_iter()
        .filter_map(|c| names.get(&c).cloned())
        .collect()
}

#[test]
fn reads_of_a_borrowed_array_are_expanded() {
    let calls = called(&wasm_no_trace(SRC));
    for f in ["byte", "third", "wrong", "longer", "first_of"] {
        assert!(!calls.contains(f), "{f} is still called: {calls:?}");
    }
    // One that takes the array it is given stays a call.
    assert!(calls.contains("count"), "{calls:?}");
}
