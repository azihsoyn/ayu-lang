//! A `match` on a call whose arguments had to be stored first (a field
//! given to a borrowed parameter: `match node.fixed.get(part)`) has the
//! call itself, with the arguments stored before the `match` (`Hoist` in
//! `src/perceus.rs`). So it takes an `Option` or a `Result` the call
//! returns without a cell, as a `match` on a call of variables did: no
//! allocation for it, and no drop.
mod common;
use common::*;
use wasmparser::{Name, NameSectionReader, Operator, Parser, Payload};

const SRC: &str = r#"
struct Node {
  fixed: Map[String, Int],
  label: String,
}

fn half(n: Int) -> Result[Int, String] = if n % 2 == 0 { Ok(n / 2) } else { Err("odd") }

struct Box {
  n: Int,
  tag: String,
}

fn halved(b: Box) -> Result[Int, String] = half(b.n)

// The map is a field of an element of a borrowed array.
fn next(tree: Array[Node], at: Int, part: String) -> Int {
  let node = tree.at(at)
  match node.fixed.get(part) {
    Some(n) => n * 10 + node.label.len()
    None => -1
  }
}

// A field of a borrowed struct; the arm reads the struct again.
fn either(b: Box) -> Int = match halved(b) {
  Ok(n) => n + b.tag.len()
  Err(e) => 0 - e.len()
}

pub fn run() -> Int {
  let tree = [
    Node { fixed: Map.new().insert("a", 1).insert("b", 2), label: "root" },
    Node { fixed: Map.new().insert("c", 3), label: "kid" },
  ]
  var total = 0
  var round = 0
  while round < 100 {
    total = total + next(tree, 0, "a") + next(tree, 0, "b") + next(tree, 1, "c") + next(tree, 1, "a")
    total = total + either(Box { n: 8, tag: "xy" }) + either(Box { n: 7, tag: "xy" })
    round = round + 1
  }
  total
}
"#;

/// The functions each function calls, by name.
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
fn a_match_on_a_call_of_stored_arguments_takes_no_cell() {
    let per_round = (14 + 24 + 33 - 1) + (4 + 2) - 3;
    for wasm in [wasm(SRC), wasm_no_trace(SRC)] {
        assert_eq!(
            run_and_measure_unit(&wasm, "run"),
            100 * per_round,
            "the values"
        );
    }
    let wasm = wasm_no_trace(SRC);
    for f in ["next", "either"] {
        let calls = calls_in(&wasm, f);
        assert!(
            !calls.iter().any(|c| c == "ayu.alloc"
                || c.starts_with("ayu.drop[Option")
                || c.starts_with("ayu.drop[Result")),
            "{f} makes or drops a cell: {calls:?}"
        );
    }
}

fn run_and_measure_unit(wasm: &[u8], func: &str) -> i64 {
    let r = ayu::runtime::Runner::new(wasm).unwrap();
    r.call(func, &[], ayu::runtime::RunOptions::default())
        .unwrap()
        .0
        .unwrap()
}
