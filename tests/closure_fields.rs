//! A closure whose body is arithmetic over numbers in the fields of its
//! parameters (`fn(r: Row) -> Int { r.cat }`) is put in place of its call
//! in the prelude's `map`, `filter`, `fold` ... compiled for it, as one
//! over numbers alone was: the row is lent to the body where it is (an
//! element of the array, a variable), with no reference added for the call
//! and dropped after, and no call. A body that moves its parameter (its
//! last field read can take it) is given it as a call would be, and what a
//! branch did not move is dropped after the body.
//!
//! A function named where a closure goes (`sort_by(by_cat)`), or a
//! closure that only calls one with its arguments, is called by name with
//! the rows lent to it, where it borrows them.
//!
//! Each case gives what the traced build gives (there, no function is
//! compiled for a closure), and memory does not grow with the rounds.
mod common;
use common::*;
use wasmparser::{Name, NameSectionReader, Operator, Parser, Payload};

const SRC: &str = r#"
struct Row {
  name: String,
  cat: Int,
  value: Int,
  weight: Float,
}

fn rows(n: Int) -> Array[Row] {
  var out: Array[Row] = []
  var i = 0
  while i < n {
    out = out.push(Row { name: "row ${i}", cat: i % 7, value: (i * 37) % 101, weight: i.to_float() / 4.0 })
    i = i + 1
  }
  out
}

// Functions named where a closure goes.
fn by_cat(a: Row, b: Row) -> Int = if a.cat != b.cat { a.cat - b.cat } else { a.value - b.value }

fn heavy(r: Row) -> Bool = r.value > 50

fn score(r: Row) -> Int = r.cat * 3 + r.value

pub fn rounds(n: Int) -> Int {
  var total = 0
  var k = 0
  while k < n {
    let rs = rows(20 + k % 5)
    let limit = 30 + k % 40
    // One field, two fields, a captured number, a branch over fields.
    total = total + rs.filter(fn(r: Row) -> Bool { r.value > limit }).len()
    total = total + rs.map(fn(r: Row) -> Int { r.cat * 1000 + r.value }).fold(0, fn(a: Int, x: Int) -> Int { a + x })
    total = total + rs.fold(0, fn(a: Int, r: Row) -> Int { a + r.value - r.cat })
    total = total + rs.map(fn(r: Row) -> Int { if r.cat > 3 { r.value } else { 0 - r.cat } }).fold(0, fn(a: Int, x: Int) -> Int { a + x })
    total = total + if rs.any(fn(r: Row) -> Bool { r.value == limit }) { 1 } else { 0 }
    total = total + if rs.all(fn(r: Row) -> Bool { r.cat < 7 && r.value <= 100 }) { 10 } else { 0 }
    total = total + match rs.find(fn(r: Row) -> Bool { r.cat == 5 && r.value > limit }) {
      Some(r) => r.value
      None => -1
    }
    // A Float field, and sorting by two fields.
    total = total + rs.map(fn(r: Row) -> Float { r.weight * 2.0 }).fold(0.0, fn(a: Float, x: Float) -> Float { a + x }).to_int()
    let sorted = rs.sort_by(fn(a: Row, b: Row) -> Int { if a.cat != b.cat { a.cat - b.cat } else { b.value - a.value } })
    total = total + sorted.at(0).value + sorted.at(sorted.len() - 1).cat
    // Functions named, and a closure that calls one.
    let by = rs.sort_by(by_cat)
    total = total + by.at(1).value + rs.filter(heavy).len() + rs.map(score).fold(0, fn(a: Int, x: Int) -> Int { a + x })
    total = total + rs.filter(fn(r: Row) -> Bool { heavy(r) }).len()
    // Two closures, each its own parameter: both in place.
    total = total + rs.sum_by(4, fn(r: Row) -> Int { r.cat }, fn(r: Row) -> Int { r.value }).at(1)
    // The rows stay whole: their names are read after.
    total = total + rs.at(k % rs.len()).name.len()
    k = k + 1
  }
  total
}
"#;

#[test]
fn closures_over_fields_in_place_give_the_same_and_leak_nothing() {
    let plain = wasm_no_trace(SRC);
    let traced = common::wasm(SRC);
    for n in [1, 7] {
        let (a, _) = run_and_measure(&plain, "rounds", n);
        let (b, _) = run_and_measure(&traced, "rounds", n);
        assert_eq!(a, b, "rounds({n})");
    }
    let (_, pages_small) = run_and_measure(&plain, "rounds", 10);
    let (_, pages_large) = run_and_measure(&plain, "rounds", 3_000);
    assert_eq!(pages_small, pages_large, "memory grows with the rounds");
    // Each closure's body is in place: none is called by name.
    let called = called_names(&plain);
    let by_name: Vec<&String> = called
        .iter()
        .filter(|n| n.starts_with("rounds.fn"))
        .collect();
    assert!(by_name.is_empty(), "closures called by name: {by_name:?}");
}

/// The names of the functions called (not through the table) in a module.
fn called_names(w: &[u8]) -> Vec<String> {
    let mut names = std::collections::HashMap::new();
    let mut called = Vec::new();
    for payload in Parser::new(0).parse_all(w) {
        match payload.unwrap() {
            Payload::CodeSectionEntry(body) => {
                for op in body.get_operators_reader().unwrap() {
                    if let Operator::Call { function_index } = op.unwrap() {
                        called.push(function_index);
                    }
                }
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
    called
        .into_iter()
        .filter_map(|i| names.get(&i).cloned())
        .collect()
}
