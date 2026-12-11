//! `x * 3`, `x * 5`, `x * 9` and `x * 17` (and the constant on the left)
//! are a shift and an add (`checked_arith` in `src/codegen.rs`), after the
//! same overflow check as any multiply by a constant. They give the
//! product for every `x` that fits, the largest and smallest of them
//! included, and fail with the same error just past them.
mod common;
use common::*;
use wasmparser::{Name, NameSectionReader, Operator, Parser, Payload};

const SRC: &str = "
pub fn times(c: Int, x: Int) -> Int {
  if c == 3 {
    x * 3
  } else if c == 5 {
    x * 5
  } else if c == 9 {
    9 * x
  } else if c == 17 {
    x * 17
  } else if c == 7 {
    x * 7
  } else {
    33 * x
  }
}
pub fn collatz(n: Int) -> Int = 3 * n + 1
";

#[test]
fn the_product_for_every_operand_that_fits() {
    for c in [3i64, 5, 9, 17, 7, 33] {
        let (lo, hi) = (i64::MIN / c, i64::MAX / c);
        for x in [0, 1, -1, 2, -2, 12345, -98765, 1 << 31, -(1 << 31), lo, hi] {
            assert_eq!(call(SRC, "times", &[c, x]), Some(c * x), "{c} * {x}");
        }
        for x in [hi + 1, lo - 1, i64::MAX, i64::MIN] {
            let err = run_err(SRC, "times", &[c, x]);
            assert!(err.contains("overflow"), "{c} * {x}: {err}");
        }
    }
    assert_eq!(call(SRC, "collatz", &[27]), Some(82));
}

/// How many `i64.mul`s the body of the function named `func` has.
fn multiplies_in(w: &[u8], func: &str) -> usize {
    let mut names = std::collections::HashMap::new();
    let mut bodies = Vec::new();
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
                let ops = body.get_operators_reader().unwrap();
                let n = ops
                    .into_iter()
                    .filter(|o| matches!(o, Ok(Operator::I64Mul)))
                    .count();
                bodies.push(n);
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
                            names.insert(naming.name.to_string(), naming.index);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    bodies[(names[func] - imported) as usize]
}

#[test]
fn a_shift_and_an_add_for_three_five_nine_seventeen() {
    let w = wasm_no_trace(SRC);
    // Only `x * 7` and `33 * x` multiply.
    assert_eq!(multiplies_in(&w, "times"), 2);
    assert_eq!(multiplies_in(&w, "collatz"), 0);
}
