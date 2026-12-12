//! A loop that only reads and sets arrays makes each of them its own once,
//! before it starts, and its `set`s then go without the check of the
//! array's count and the call that copies a shared one (SPEC §4). That
//! holds for up to sixteen arrays at once: n-body, of The Computer Language
//! Benchmarks Game, sets six (the bodies' places and speeds). With the
//! call in the loop, Cranelift keeps no `Float` in a register across it.
mod common;

use wasmparser::{Name, NameSectionReader, Operator, Parser, Payload};

const SRC: &str = r#"
// Six arrays set in one loop, as n-body's step sets the places and speeds.
pub fn six(rounds: Int) -> Int {
  var a = Array.filled(5, 1)
  var b = Array.filled(5, 2)
  var c = Array.filled(5, 3)
  var d = Array.filled(5, 4)
  var e = Array.filled(5, 5)
  var f = Array.filled(5, 6)
  var r = 0
  while r < rounds {
    var i = 0
    while i < 5 {
      a = a.set(i, a.at(i) + b.at(i))
      b = b.set(i, b.at(i) + 1)
      c = c.set(i, c.at(i) + d.at(i))
      d = d.set(i, d.at(i) + 1)
      e = e.set(i, e.at(i) + f.at(i))
      f = f.set(i, f.at(i) + 1)
      i = i + 1
    }
    r = r + 1
  }
  a.at(4) + b.at(4) + c.at(4) + d.at(4) + e.at(4) + f.at(4)
}

// The same, with one array shared: it is copied once, and the copy is set.
pub fn shared(rounds: Int) -> Int {
  var a = Array.filled(5, 1)
  let kept = a
  var b = Array.filled(5, 2)
  var c = Array.filled(5, 3)
  var d = Array.filled(5, 4)
  var e = Array.filled(5, 5)
  var f = Array.filled(5, 6)
  var r = 0
  while r < rounds {
    var i = 0
    while i < 5 {
      a = a.set(i, a.at(i) + 1)
      b = b.set(i, b.at(i) + 1)
      c = c.set(i, c.at(i) + 1)
      d = d.set(i, d.at(i) + 1)
      e = e.set(i, e.at(i) + 1)
      f = f.set(i, f.at(i) + 1)
      i = i + 1
    }
    r = r + 1
  }
  kept.at(0) * 1000 + a.at(0) + b.at(0) + c.at(0) + d.at(0) + e.at(0) + f.at(0)
}
"#;

#[test]
fn the_values_are_those_of_the_program() {
    for rounds in [0, 1, 3, 10] {
        // The same, written out in Rust.
        let mut v = [1i64, 2, 3, 4, 5, 6];
        for _ in 0..rounds {
            v[0] += v[1];
            v[1] += 1;
            v[2] += v[3];
            v[3] += 1;
            v[4] += v[5];
            v[5] += 1;
        }
        assert_eq!(
            common::call(SRC, "six", &[rounds]),
            Some(v.iter().sum()),
            "{rounds} rounds"
        );
    }
    // The shared array keeps its 1, and every copy gains the rounds.
    assert_eq!(
        common::call(SRC, "shared", &[3]),
        Some(1000 + 4 + 5 + 6 + 7 + 8 + 9)
    );
}

/// How many calls to `ayu.array_own` the function named `func` makes inside
/// a loop.
fn owns_in_loops(w: &[u8], func: &str) -> usize {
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
                bodies.push(ops.into_iter().map(|o| o.unwrap()).collect::<Vec<_>>());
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
    let own = names["ayu.array_own"];
    let ops = &bodies[(names[func] - imported) as usize];
    // The open blocks, each whether it is a loop.
    let mut open: Vec<bool> = Vec::new();
    let mut calls = 0;
    for op in ops {
        match op {
            Operator::Loop { .. } => open.push(true),
            Operator::Block { .. } | Operator::If { .. } | Operator::TryTable { .. } => {
                open.push(false)
            }
            Operator::End => {
                open.pop();
            }
            Operator::Call { function_index } if *function_index == own && open.contains(&true) => {
                calls += 1;
            }
            _ => {}
        }
    }
    calls
}

#[test]
fn six_arrays_are_made_the_loops_own_before_it() {
    let w = common::wasm_no_trace(SRC);
    assert_eq!(owns_in_loops(&w, "six"), 0);
    assert_eq!(owns_in_loops(&w, "shared"), 0);
}
