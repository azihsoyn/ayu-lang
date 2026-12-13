//! The range analysis follows the length of each array variable
//! (`src/range.rs`): `Array.filled(n, x)` and a literal say it, `set`
//! keeps it, `push` and `pop` change it by one, a parameter has every
//! call's, and a function's result has its body's. A read or `set` whose
//! index is within the length that holds there has no bounds check.
//!
//! A check left out wrongly would read past the array in silence, so every
//! function here is run with the analysis and without it (`AYU_NO_RANGE`)
//! over many arguments, and the two must agree: the same value, or the same
//! failure. The functions that keep a check are listed.

use ayu::runtime::{RunOptions, Runner};
use wasmparser::{Name, NameSectionReader, Operator, Parser, Payload};

const SRC: &str = "
pub fn fixed(i: Int) -> Int {
  let a = Array.filled(8, 3)
  a.at(i.bit_and(7))
}
pub fn filled_any(n: Int, i: Int) -> Int {
  let a = Array.filled(n, 7)
  a.at(i.bit_and(3))
}
pub fn negative_fill(i: Int) -> Int {
  let a = Array.filled(0 - 3, 1)
  a.at(i.bit_and(0))
}
pub fn literal_loop() -> Int {
  let k = [1, 2, 3, 4]
  var t = 0
  var total = 0
  while t < 4 {
    total = total.wrapping_add(k.at(t))
    t = t + 1
  }
  total
}
pub fn after_set(i: Int) -> Int {
  var a = Array.filled(4, 0)
  var t = 0
  while t < 4 {
    a = a.set(t, t * 2)
    t = t + 1
  }
  a.at(i.bit_and(3))
}
pub fn set_fixed(i: Int) -> Int {
  let a = Array.filled(4, 0).set(i.bit_and(3), 5)
  a.at(0)
}
pub fn set_past(i: Int) -> Int {
  let a = Array.filled(4, 0).set(i.bit_and(7), 5)
  a.at(0)
}
pub fn after_pop(i: Int) -> Int {
  var a = [1, 2, 3]
  a = a.pop()
  a.at(i.bit_and(3))
}
pub fn pop_empty(i: Int) -> Int {
  var a = [1]
  a = a.pop().pop()
  a.push(5).at(i.bit_and(0))
}
pub fn after_push(i: Int) -> Int {
  var a = [1, 2, 3]
  a = a.push(4)
  a.at(i.bit_and(3))
}
pub fn pushed_in_loop(n: Int, i: Int) -> Int {
  var a = [0]
  var t = 0
  while t < n % 5 {
    a = a.push(t)
    t = t + 1
  }
  a.at(i.bit_and(3))
}
pub fn either_length(c: Int, i: Int) -> Int {
  let a = if c > 0 { [1, 2, 3, 4] } else { [1, 2] }
  a.at(i.bit_and(3))
}
pub fn either_short(c: Int, i: Int) -> Int {
  let a = if c > 0 { [1, 2, 3, 4] } else { [1, 2] }
  a.at(i.bit_and(1))
}
pub fn replaced_in_loop(n: Int, i: Int) -> Int {
  var a = Array.filled(4, 0)
  var t = 0
  while t < n % 3 {
    a = Array.filled(t, 1)
    t = t + 1
  }
  a.at(i.bit_and(3))
}
fn reads_four(a: Array[Int], i: Int) -> Int = a.at(i.bit_and(3))
fn reads_any(a: Array[Int], i: Int) -> Int = a.at(i.bit_and(3))
pub fn given_long(i: Int) -> Int = reads_four([1, 2, 3, 4], i) + reads_four([1, 2, 3, 4, 5], i)
pub fn given_short(i: Int) -> Int = reads_any([1, 2, 3, 4], i) + reads_any([1, 2], i)
fn make_four() -> Array[Int] = [9, 9, 9, 9]
pub fn returned(i: Int) -> Int {
  let a = make_four()
  a.at(i.bit_and(3))
}
fn wrap(n: Int) -> Option[Array[Int]] = Some(Array.filled(n, 1))
pub fn through_a_pattern(n: Int, i: Int) -> Int = match wrap(n % 6) {
  Some(a) => a.at(i.bit_and(3))
  None => 0
}
pub fn bytes_fixed(i: Int) -> Int {
  let b = Bytes.filled(16, 1)
  b.at(i.bit_and(15))
}
pub fn length_read(i: Int) -> Int {
  let a = Array.filled(6, 2)
  let n = a.len()
  a.at(i.bit_and(3)) + n
}
";

fn build(ranges: bool) -> Vec<u8> {
    let program = ayu::check(SRC).unwrap_or_else(|e| panic!("compile error: {e}"));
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

/// The program's functions that keep a bounds check: an index compared
/// with the length (`i64.ge_u`) and a branch on it.
fn kept(w: &[u8]) -> Vec<String> {
    let mut names = std::collections::HashMap::new();
    let mut checks = Vec::new();
    let mut imported = 0;
    for payload in Parser::new(0).parse_all(w) {
        match payload.unwrap() {
            Payload::ImportSection(r) => {
                imported = r
                    .into_imports()
                    .filter(|i| matches!(i.as_ref().unwrap().ty, wasmparser::TypeRef::Func(_)))
                    .count() as u32;
            }
            Payload::CodeSectionEntry(body) => {
                let ops: Vec<Operator> = body
                    .get_operators_reader()
                    .unwrap()
                    .into_iter()
                    .map(|o| o.unwrap())
                    .collect();
                let n = ops
                    .windows(2)
                    .filter(|p| matches!(p, [Operator::I64GeU, Operator::If { .. }]))
                    .count();
                checks.push(n);
            }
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
            _ => {}
        }
    }
    let ours = SRC
        .lines()
        .filter_map(|l| l.split("fn ").nth(1))
        .filter_map(|l| l.split(['(', '[']).next())
        .collect::<Vec<_>>();
    let mut out: Vec<String> = checks
        .iter()
        .enumerate()
        .filter(|(_, n)| **n > 0)
        .filter_map(|(i, _)| names.get(&(i as u32 + imported)))
        .filter(|n| ours.contains(&n.as_str()))
        .cloned()
        .collect();
    out.sort();
    out
}

fn outcome(runner: &Runner, name: &str, args: &[i64]) -> Result<Option<i64>, String> {
    runner
        .call(name, args, RunOptions::default())
        .map(|(v, _)| v)
        .map_err(|e| e.to_string())
}

#[test]
fn reads_within_the_length_are_not_checked() {
    let (on, off) = (build(true), build(false));
    // Kept: an index that may be past the length (`set_past`, `after_pop`,
    // `either_length`, `given_short`), or a length not known (`filled_any`,
    // `pushed_in_loop`, `replaced_in_loop`, an array out of a pattern), or
    // none at all (`negative_fill`, `pop_empty` before its `push`).
    // (`reads_any`, which only reads the array it borrows, is put in place
    // of its calls, so its check is in `given_short`.)
    let expected = [
        "after_pop",
        "either_length",
        "filled_any",
        "given_short",
        "negative_fill",
        "pushed_in_loop",
        "replaced_in_loop",
        "set_past",
        "through_a_pattern",
    ];
    assert_eq!(
        kept(&on),
        expected,
        "the functions that keep a bounds check"
    );
    // Without the analysis, every one does (but `literal_loop`, a counted
    // loop over the array's indexes that is checked once before it runs).
    assert!(kept(&off).len() > expected.len() + 8, "{:?}", kept(&off));

    let (on, off) = (Runner::new(&on).unwrap(), Runner::new(&off).unwrap());
    let one = [
        "fixed",
        "negative_fill",
        "after_set",
        "set_fixed",
        "set_past",
        "after_pop",
        "pop_empty",
        "after_push",
        "given_long",
        "given_short",
        "returned",
        "bytes_fixed",
        "length_read",
    ];
    for name in one {
        for i in -9..=20 {
            assert_eq!(
                outcome(&on, name, &[i]),
                outcome(&off, name, &[i]),
                "{name}({i})"
            );
        }
    }
    assert_eq!(outcome(&on, "literal_loop", &[]), Ok(Some(10)));
    let two = [
        "filled_any",
        "pushed_in_loop",
        "either_length",
        "either_short",
        "replaced_in_loop",
        "through_a_pattern",
    ];
    for name in two {
        for n in -4..=12 {
            for i in -5..=9 {
                assert_eq!(
                    outcome(&on, name, &[n, i]),
                    outcome(&off, name, &[n, i]),
                    "{name}({n}, {i})"
                );
            }
        }
    }
    // Reads past the end still fail where they did.
    assert!(outcome(&on, "after_pop", &[2]).is_err());
    assert!(outcome(&on, "negative_fill", &[0]).is_err());
    assert!(outcome(&on, "set_past", &[5]).is_err());
}
