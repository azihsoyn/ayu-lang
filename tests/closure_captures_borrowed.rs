//! What a closure captured is read out of it into variables when its body
//! starts. The body borrows the closure (its caller holds it for the
//! call), and those variables are now borrowed from the start of
//! `perceus::borrow` too: a call no longer adds a reference to each
//! captured value and drops it on the way out. `std/http`'s handler
//! captures the route tree and five other values, and counted each of them
//! for every request.
//!
//! A captured value that leaves the closure (returned, put in an array)
//! still takes a reference, and the closure keeps what it captured after
//! the variables it was made from are gone.
mod common;
use common::*;
use wasmparser::{Name, NameSectionReader, Operator, Parser, Payload};

const SRC: &str = r#"
struct Table {
  names: Array[String],
  scale: Int,
}

fn finder(t: Table, words: Array[String]) -> fn(Int) -> Int {
  // Only looked at.
  fn(i: Int) -> Int {
    let name = t.names.at(i % t.names.len())
    var hits = 0
    for w in words {
      if w == name {
        hits = hits + 1
      }
    }
    hits * t.scale + name.len()
  }
}

fn keeper(t: Table) -> fn(Int) -> String {
  // Returned: the caller gets a reference of its own.
  fn(i: Int) -> String { t.names.at(i % t.names.len()) }
}

fn collector(t: Table) -> fn(Array[String]) -> Array[String] {
  // Put in an array that leaves.
  fn(acc: Array[String]) -> Array[String] { acc.push(t.names.at(0)) }
}

fn make_table(n: Int) -> Table {
  var names: Array[String] = []
  var i = 0
  while i < n {
    names = names.push("name-${i}")
    i = i + 1
  }
  Table { names: names, scale: 100 }
}

pub fn rounds(n: Int) -> Int {
  var total = 0
  var r = 0
  while r < n {
    let f = finder(make_table(5), ["name-1", "x", "name-1", "name-3"])
    let g = keeper(make_table(3))
    let h = collector(make_table(2))
    var kept: Array[String] = []
    var i = 0
    while i < 10 {
      total = total + f(i)
      kept = h(kept)
      i = i + 1
    }
    let s = g(4)
    total = total + s.len() + kept.len() + kept.at(9).len()
    r = r + 1
  }
  total
}
"#;

/// One round, worked out by hand: `f(i)` for i in 0..10 reads name i % 5,
/// "name-1" twice in the words and "name-3" once.
fn one_round() -> i64 {
    let hits = |k: i64| match k {
        1 => 2,
        3 => 1,
        _ => 0,
    };
    let f: i64 = (0..10).map(|i| hits(i % 5) * 100 + 6).sum();
    f + "name-1".len() as i64 + 10 + "name-0".len() as i64
}

#[test]
fn borrowed_captures_give_what_counted_ones_did_and_leak_nothing() {
    let plain = wasm_no_trace(SRC);
    let (one, _) = run_and_measure(&plain, "rounds", 1);
    assert_eq!(one, one_round());
    let (small, pages_small) = run_and_measure(&plain, "rounds", 10);
    let (large, pages_large) = run_and_measure(&plain, "rounds", 3_000);
    assert_eq!((small, large), (10 * one, 3_000 * one));
    assert_eq!(pages_small, pages_large, "memory grows with the rounds");
    let (traced, _) = run_and_measure(&wasm(SRC), "rounds", 10);
    assert_eq!(traced, small);
}

/// The drops a function calls.
fn drops_in(w: &[u8], func: &str) -> Vec<String> {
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
                let mut called = Vec::new();
                for op in body.get_operators_reader().unwrap() {
                    if let Operator::Call { function_index } = op.unwrap() {
                        called.push(function_index);
                    }
                }
                bodies.push(called);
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
    let at = names
        .iter()
        .find(|(_, n)| n.as_str() == func)
        .map(|(i, _)| *i)
        .unwrap_or_else(|| panic!("no function {func}"));
    bodies[(at - imported) as usize]
        .iter()
        .filter_map(|c| names.get(c))
        .filter(|n| n.starts_with("ayu.drop"))
        .cloned()
        .collect()
}

#[test]
fn a_closure_that_only_looks_at_what_it_captured_counts_none_of_it() {
    let drops = drops_in(&wasm_no_trace(SRC), "finder.fn1");
    assert!(
        !drops
            .iter()
            .any(|d| d.contains("Table") || d.contains("Array[String]")),
        "{drops:?}"
    );
}
