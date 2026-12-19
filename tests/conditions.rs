//! An index tested against both ends of an array, `0 <= i && i < b.len()`,
//! is one unsigned comparison (`index_test` in `src/codegen.rs`). What goes
//! wrong with the like elsewhere: a negative index passes the unsigned test,
//! a test that only looks like it is taken for it, and the right side of
//! `&&` or `||` runs where the left alone decides (a division by zero, a
//! read past the end).

mod common;
use common::*;
use wasmparser::{Operator, Parser, Payload};

const PROGRAM: &str = r#"
const least: Int = -9223372036854775807 - 1
const most: Int = 9223372036854775807

fn inside(b: Bytes, i: Int) -> Bool = 0 <= i && i < b.len()
fn inside2(b: Bytes, i: Int) -> Bool = i < b.len() && i >= 0
fn inside3(b: Bytes, i: Int) -> Bool = i >= 0 && b.len() > i
fn outside(b: Bytes, i: Int) -> Bool = i < 0 || i >= b.len()
fn outside2(b: Bytes, i: Int) -> Bool = b.len() <= i || 0 > i
// Near to it, and not it.
fn at_end(b: Bytes, i: Int) -> Bool = 0 <= i && i <= b.len()
fn past_one(b: Bytes, i: Int) -> Bool = 0 < i && i < b.len()
fn from_one(b: Bytes, i: Int) -> Bool = 1 <= i && i < b.len()
fn from_below(b: Bytes, i: Int) -> Bool = i >= -1 && i < b.len()
fn not_from_one(b: Bytes, i: Int) -> Bool = i < 1 || i >= b.len()
fn others(b: Bytes, i: Int, j: Int) -> Bool = 0 <= i && j < b.len()
fn either(b: Bytes, i: Int) -> Bool = 0 <= i || i < b.len()

test "an index against both ends" {
  for n in [0, 1, 2, 9] {
    let b = "123456789".substring(0, n).to_bytes()
    let len = b.len()
    for i in [least, least + 1, -4294967296, -4294967295, -2, -1, 0, 1, 2, 8, 9, 10, 4294967295, 4294967296, 4294967297, most] {
      let low = if i < 0 { false } else { true }
      let high = if i < len { true } else { false }
      let both = if low { high } else { false }
      assert_eq(inside(b, i), both)
      assert_eq(inside2(b, i), both)
      assert_eq(inside3(b, i), both)
      assert_eq(outside(b, i), !both)
      assert_eq(outside2(b, i), !both)
      assert_eq(at_end(b, i), if low { i <= len } else { false })
      assert_eq(past_one(b, i), if i > 0 { high } else { false })
      assert_eq(from_one(b, i), if i > 0 { high } else { false })
      assert_eq(from_below(b, i), if i > -2 { high } else { false })
      assert_eq(not_from_one(b, i), if i > 0 { !high } else { true })
      assert_eq(others(b, i, 0), if low { len > 0 } else { false })
      assert_eq(either(b, i), if low { true } else { high })
    }
  }
}

fn and3(a: Int, b: Int, c: Int) -> Bool = a == 1 && b == 1 && c == 1
fn or3(a: Int, b: Int, c: Int) -> Bool = a == 1 || b == 1 || c == 1
fn mixed(a: Int, b: Int, c: Int) -> Bool = a == 1 && (b == 1 || c == 1)
fn mixed2(a: Int, b: Int, c: Int) -> Bool = a == 1 || (b == 1 && !(c == 1))
fn flags(a: Bool, b: Bool, c: Bool) -> Bool = (a || b) && !c

test "every combination" {
  for a in 0..2 {
    for b in 0..2 {
      for c in 0..2 {
        let n = a + b + c
        assert_eq(and3(a, b, c), n == 3)
        assert_eq(or3(a, b, c), n > 0)
        assert_eq(mixed(a, b, c), if a == 1 { b + c > 0 } else { false })
        assert_eq(mixed2(a, b, c), if a == 1 { true } else { b > c })
        assert_eq(flags(a == 1, b == 1, c == 1), if c == 1 { false } else { a + b > 0 })
      }
    }
  }
}

// The right side fails for what the left one keeps from it.
fn divides(x: Int) -> Bool = x != 0 && 10 / x > 1
fn rests(x: Int) -> Bool = x == 0 || 10 % x == 0
fn reads(b: Bytes, i: Int) -> Bool = 0 <= i && i < b.len() && b.at(i) == 97
fn doubles(x: Int) -> Bool = x < 1000 && x * 2 > 10
fn adds(x: Int) -> Bool = x > 1000 || x + 9223372036854774807 > 0
fn loud(b: Bytes) -> Bool = b.len() > 3 && b.at(3) == 97

test "a side that can fail runs only where it is asked for" {
  assert_eq([divides(0), divides(5), divides(10)], [false, true, false])
  assert_eq([rests(0), rests(5), rests(3)], [true, true, false])
  let b = "xaxa".to_bytes()
  assert_eq([reads(b, -1), reads(b, 0), reads(b, 1), reads(b, 4), reads(b, most)], [false, false, true, false, false])
  assert_eq([doubles(most), doubles(6), doubles(5)], [false, true, false])
  assert_eq([adds(most), adds(1)], [true, true])
  assert_eq([loud("abc".to_bytes()), loud(b)], [false, true])
}

// What the right side does is done only then, and in order.
test "a side that does something" {
  var log: Array[Int] = []
  var i = 0
  while i < 4 && { log = log.push(i)
 i != 2 } {
    i = i + 1
  }
  assert_eq(log, [0, 1, 2])
}

// The array, and so its length, changes in the loop.
test "a length that changes" {
  var xs = [5, 4, 3]
  var i = 0
  var seen = 0
  while 0 <= i && i < xs.len() {
    seen = seen + xs.at(i)
    if xs.len() < 6 {
      xs = xs.push(1)
    }
    i = i + 1
  }
  assert_eq((i, seen), (6, 15))
}
"#;

#[test]
fn conditions_give_what_a_branch_for_each_side_gives() {
    let results = tests(PROGRAM);
    assert_eq!(results.len(), 5);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}

/// How many branches, and unsigned comparisons of Ints, the exported
/// function `f` of `src` has.
fn shape(src: &str) -> (usize, usize) {
    let wasm = wasm_no_trace(src);
    let mut imported = 0;
    let mut at = None;
    let (mut seen, mut found) = (0, None);
    for payload in Parser::new(0).parse_all(&wasm) {
        match payload.unwrap() {
            Payload::ImportSection(r) => {
                imported = r
                    .into_imports()
                    .filter(|i| matches!(i.as_ref().unwrap().ty, wasmparser::TypeRef::Func(_)))
                    .count() as u32;
            }
            Payload::ExportSection(r) => {
                for e in r {
                    let e = e.unwrap();
                    if e.name == "f" {
                        at = Some(e.index);
                    }
                }
            }
            Payload::CodeSectionEntry(body) => {
                if Some(imported + seen) == at {
                    let mut shape = (0, 0);
                    for op in body.get_operators_reader().unwrap() {
                        match op.unwrap() {
                            Operator::If { .. } | Operator::BrIf { .. } => shape.0 += 1,
                            Operator::I64LtU | Operator::I64GeU => shape.1 += 1,
                            _ => {}
                        }
                    }
                    found = Some(shape);
                }
                seen += 1;
            }
            _ => {}
        }
    }
    found.expect("the exported function f")
}

#[test]
fn an_index_is_tested_by_one_comparison() {
    let of = |test: &str| {
        shape(&format!(
            "pub fn f(i: Int) -> Int {{\n  let b = \"abc\".to_bytes()\n  if {test} {{ 1 }} else {{ 0 }}\n}}\n"
        ))
    };
    let plain = of("i < b.len()");
    for test in [
        "0 <= i && i < b.len()",
        "i >= 0 && b.len() > i",
        "i < 0 || i >= b.len()",
        "0 > i || b.len() <= i",
    ] {
        // One unsigned comparison, and no branch more than a single test has.
        assert_eq!(of(test), (plain.0, plain.1 + 1), "{test}");
    }
    for test in [
        "0 <= i && i <= b.len()",
        "0 < i && i < b.len()",
        "0 <= i || i < b.len()",
    ] {
        assert_eq!(of(test).1, plain.1, "{test}");
    }
}
