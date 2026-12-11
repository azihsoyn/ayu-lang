//! `s.contains(p)` and `s.find(p)` only read their two strings, so a side
//! that is a variable, a field of one or a literal is read where it is, as
//! `==` reads it: no reference is added for the search and dropped after.
//! Filtering rows by what was typed (`r.name.contains(q)`) counted the name
//! and the query up and down again for every row: 12% of a loop of such
//! searches.
//!
//! A side the expression makes (a string built for the search, a call's
//! result) is still the search's, and dropped after it; a variable at its
//! last use is too.
mod common;
use common::*;
use wasmparser::{Name, NameSectionReader, Operator, Parser, Payload};

const SRC: &str = r#"
struct Row {
  name: String,
  tag: String,
}

fn rows(n: Int) -> Array[Row] {
  var out: Array[Row] = []
  var i = 0
  while i < n {
    out = out.push(Row { name: "row ${i} of ${n}", tag: "t${i % 3}" })
    i = i + 1
  }
  out
}

// A field and a variable, both only looked at.
fn hits(rs: Array[Row], q: String) -> Int {
  var n = 0
  for r in rs {
    if r.name.contains(q) {
      n = n + 1
    }
  }
  n
}

fn word(i: Int) -> String = "of ${i}"

pub fn rounds(n: Int) -> Int {
  var total = 0
  var k = 0
  while k < n {
    let rs = rows(12)
    let q = "1"
    total = total + hits(rs, q)
    // Made for the search, on either side, and a literal.
    total = total + "row ${k} here".find("here").unwrap_or(-1) + rs.at(3).name.find(word(12)).unwrap_or(-1) + rs.at(5).tag.find("t2").unwrap_or(-1)
    // At its last use, on either side.
    let last = "of 12"
    let gone = "row 7 of 12"
    total = total + rs.at(7).name.find(last).unwrap_or(-1) + gone.find(rs.at(1).tag.substring(0, 1)).unwrap_or(-1)
    // Not found.
    total = total + "abc".find(q).unwrap_or(-1) + q.find("abc").unwrap_or(-1)
    k = k + 1
  }
  total
}
"#;

fn one_round(k: i64) -> i64 {
    // Every name ends "of 12", so has a "1".
    let hits = 12;
    let here = format!("row {k} here").find("here").unwrap() as i64;
    // "of 12" at 6 in rows 3 and 7, "t2" at 0 in row 5's tag;
    // no "t" in "row 7 of 12", and no "1" in "abc" or "abc" in "1".
    hits + here + 6 + 6 - 1 - 1 - 1
}

#[test]
fn searches_read_in_place_give_the_same_and_leak_nothing() {
    let plain = wasm_no_trace(SRC);
    let (one, _) = run_and_measure(&plain, "rounds", 1);
    assert_eq!(one, one_round(0));
    let expect = |n: i64| (0..n).map(one_round).sum::<i64>();
    let (small, pages_small) = run_and_measure(&plain, "rounds", 10);
    let (large, pages_large) = run_and_measure(&plain, "rounds", 3_000);
    assert_eq!((small, large), (expect(10), expect(3_000)));
    assert_eq!(pages_small, pages_large, "memory grows with the rounds");
    let (traced, _) = run_and_measure(&common::wasm(SRC), "rounds", 10);
    assert_eq!(traced, small);
}

/// The functions a function calls, by name.
fn calls_in(w: &[u8], func: &str) -> Vec<String> {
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
        .cloned()
        .collect()
}

#[test]
fn a_search_of_what_is_only_looked_at_counts_neither_string() {
    let calls = calls_in(&wasm_no_trace(SRC), "hits");
    assert!(
        calls.contains(&"ayu.str_find_borrowed".to_string()),
        "{calls:?}"
    );
    assert!(
        !calls.contains(&"ayu.drop[String]".to_string()),
        "{calls:?}"
    );
}
