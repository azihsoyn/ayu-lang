//! A variable assigned a value reached from a borrowed one through fields
//! and elements, however many (`tree.at(at).ends`, `t.rows.at(i).cells`,
//! `m.keys.at(i)`), and only looked at, is borrowed (`borrowed_source` in
//! `src/perceus.rs`): what the borrowed variable holds keeps it alive. It
//! took one step only, so `std/http`'s handler, reading `tree.at(at).ends`
//! for each request, added a reference to the node and to its field and
//! dropped both, and then one to each route's method as it looked.
//!
//! A value that leaves (returned, put in an array) still takes a
//! reference, and one read out of something the function owns and then
//! changes is still there; what the caller changes afterwards does not
//! reach it either.
mod common;
use common::*;
use wasmparser::{Name, NameSectionReader, Operator, Parser, Payload};

const SRC: &str = r#"
struct Row {
  label: String,
  cells: Array[String],
}

struct Table {
  rows: Array[Row],
  title: String,
}

fn make(n: Int) -> Table {
  var rows: Array[Row] = []
  var i = 0
  while i < n {
    rows = rows.push(Row { label: "row-${i}", cells: ["a${i}", "bb${i}", "ccc${i}"] })
    i = i + 1
  }
  Table { rows: rows, title: "table" }
}

// An element's field, a field's element and an element of a field of an
// element: only looked at.
fn width(t: Table) -> Int {
  var w = 0
  var i = 0
  while i < t.rows.len() {
    let label = t.rows.at(i).label
    let cells = t.rows.at(i).cells
    let last = t.rows.at(i).cells.at(2)
    w = w + label.len() * 100 + cells.len() * 10 + last.len()
    i = i + 1
  }
  w
}

// Returned.
fn label_of(t: Table, i: Int) -> String {
  let label = t.rows.at(i).label
  label
}

// Put in an array that leaves.
fn lasts(t: Table) -> Array[String] {
  var out: Array[String] = []
  var i = 0
  while i < t.rows.len() {
    let last = t.rows.at(i).cells.at(2)
    out = out.push(last)
    i = i + 1
  }
  out
}

pub fn rounds(n: Int) -> Int {
  var total = 0
  var r = 0
  while r < n {
    var t = make(12)
    // Read out of the table this function owns, which it then changes
    // where it is: what was read must still be there.
    let held = t.rows.at(11).cells.at(0)
    let label = label_of(t, 11)
    let ls = lasts(t)
    total = total + width(t)
    // The caller changes its table where it is: what was taken out of it
    // stays as it was.
    t = Table { rows: t.rows.set(11, Row { label: "x", cells: ["", "", ""] }), title: t.title }
    let noise = make(3)
    let same = if held == "a11" { 1000000 } else { 0 }
    total = total + label.len() + ls.len() + ls.at(11).len() + width(t) + same + noise.rows.len()
    r = r + 1
  }
  total
}
"#;

fn one_round() -> i64 {
    // Row i: label "row-i", three cells, the last "ccci".
    let row = |i: i64| {
        let digits = i.to_string().len() as i64;
        (4 + digits) * 100 + 30 + (3 + digits)
    };
    let before: i64 = (0..12).map(row).sum();
    // Row 11 replaced by label "x" and three empty cells.
    let after: i64 = (0..11).map(row).sum::<i64>() + 100 + 30;
    before + "row-11".len() as i64 + 12 + "ccc11".len() as i64 + after + 1_000_000 + 3
}

#[test]
fn borrowed_paths_give_what_counted_ones_did_and_leak_nothing() {
    let plain = wasm_no_trace(SRC);
    let (one, _) = run_and_measure(&plain, "rounds", 1);
    assert_eq!(one, one_round());
    let (small, pages_small) = run_and_measure(&plain, "rounds", 10);
    let (large, pages_large) = run_and_measure(&plain, "rounds", 3_000);
    assert_eq!((small, large), (10 * one, 3_000 * one));
    assert_eq!(pages_small, pages_large, "memory grows with the rounds");
    let (traced, _) = run_and_measure(&common::wasm(SRC), "rounds", 10);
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
        .unwrap();
    bodies[(at - imported) as usize]
        .iter()
        .filter_map(|c| names.get(c))
        .filter(|n| n.starts_with("ayu.drop"))
        .cloned()
        .collect()
}

#[test]
fn a_path_only_looked_at_is_not_counted() {
    assert_eq!(drops_in(&wasm_no_trace(SRC), "width"), Vec::<String>::new());
}

const LITERALS: &str = r#"
// Only looks at `s` (and has a loop, so a call of it stays a call).
fn count(s: String, n: Int) -> Int {
  var total = 0
  var i = 0
  while i < n {
    total = total + s.len()
    i = i + 1
  }
  total
}

fn asks(n: Int) -> Int = count("ab", n) + count("cde", n)

// Gives back what it was lent, or what it made.
fn either(a: String, n: Int) -> String {
  var i = 0
  while i < n {
    i = i + 2
  }
  if i == n { a } else { "made ${i}" }
}

pub fn rounds(n: Int) -> Int {
  var total = 0
  var kept: Array[String] = []
  var r = 0
  while r < n {
    let x = either("lent", r % 4)
    // Added to: the literal itself must stay as it is.
    var y = either("lent", 0)
    y = "${y}!"
    kept = [x, y, either("lent", 1)]
    let same = if either("lent", 0) == "lent" { 1000 } else { 0 }
    total = total + asks(2) + kept.at(0).len() + kept.at(1).len() + kept.at(2).len() + same
    r = r + 1
  }
  total
}
"#;

/// A string literal given to a function that only reads it is not dropped
/// after the call: nothing frees a literal.
#[test]
fn a_literal_argument_is_not_counted() {
    let w = wasm_no_trace(LITERALS);
    assert_eq!(drops_in(&w, "asks"), Vec::<String>::new());
    // "lent" (4) for an even `r`, "made 2" or "made 4" (6) for an odd one;
    // then "lent!" and "made 2".
    let sum = |n: i64| (0..n).map(|r| 10 + 4 + r % 2 * 2 + 5 + 6 + 1000).sum();
    let (small, pages_small) = run_and_measure(&w, "rounds", 10);
    let (large, pages_large) = run_and_measure(&w, "rounds", 30_000);
    assert_eq!((small, large), (sum(10), sum(30_000)));
    assert_eq!(pages_small, pages_large, "memory grows with the rounds");
    let (traced, _) = run_and_measure(&common::wasm(LITERALS), "rounds", 10);
    assert_eq!(traced, small);
}
