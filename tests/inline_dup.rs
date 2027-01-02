//! In a module without threads, a reference is added where it is needed
//! (`Ctx::dup` in `src/codegen.rs`), not by a call to `ayu.dup`: the count
//! of an object that is there and not static goes up by one. A static
//! object (a literal, whose count is negative) keeps its count. (As in
//! `ayu.dup`, a pointer of 0 is left alone too; none of these programs adds
//! a reference to one.) A module with threads still calls `ayu.dup`, whose
//! increment is atomic.
mod common;
use ayu::runtime::{RunOptions, Runner};
use common::{run_and_measure, wasm, wasm_no_trace};
use wasmparser::{Name, NameSectionReader, Operator, Parser, Payload};

const SRC: &str = r#"
struct Named { name: String, tags: Array[String] }

fn longest(xs: Array[String]) -> String {
  var best = ""
  for x in xs {
    if x.len() > best.len() {
      best = x
    }
  }
  best
}

// Literals (static) and built strings, shared by arrays, structs and
// variables, and let go in every order.
pub fn shared(n: Int) -> Int {
  var total = 0
  var i = 0
  while i < n {
    let lit = "static"
    let made = "made ${i}"
    let xs = [lit, made, lit, made]
    let ys = xs
    let named = Named { name: made, tags: ys }
    let other = named.tags
    let kept = Named { name: lit, tags: other }
    total = total + longest(xs).len() + longest(kept.tags).len() + named.name.len() + kept.name.len()
    i = i + 1
  }
  total
}

// Options whose value is absent, kept in a variable and copied.
pub fn absent(n: Int) -> Int {
  var total = 0
  var i = 0
  while i < n {
    let a: Option[String] = if i % 2 == 0 { Some("x${i}") } else { None }
    let b = a
    let c = [a, b, a]
    for o in c {
      total = total + match o { Some(s) => s.len(), None => 100 }
    }
    i = i + 1
  }
  total
}
"#;

fn shared(n: i64) -> i64 {
    (0..n)
        .map(|i| {
            let made = format!("made {i}").len() as i64;
            made.max(6) * 2 + made + 6
        })
        .sum()
}

fn absent(n: i64) -> i64 {
    (0..n)
        .map(|i| {
            if i % 2 == 0 {
                3 * (1 + i.to_string().len() as i64)
            } else {
                300
            }
        })
        .sum()
}

#[test]
fn references_are_counted_as_before() {
    for w in [wasm(SRC), wasm_no_trace(SRC)] {
        let r = Runner::new(&w).unwrap();
        for n in [0, 1, 2, 10, 1000] {
            let got = |name| r.call(name, &[n], RunOptions::default()).unwrap().0;
            assert_eq!(got("shared"), Some(shared(n)), "shared({n})");
            assert_eq!(got("absent"), Some(absent(n)), "absent({n})");
        }
    }
    // Every object goes when its last reference does: no count went up
    // that should not have (a leak), and none was missed (a free too soon
    // would have shown above, or here as memory used twice).
    let w = wasm_no_trace(SRC);
    for name in ["shared", "absent"] {
        let (a, few) = run_and_measure(&w, name, 100);
        let (b, many) = run_and_measure(&w, name, 20_000);
        assert_eq!(
            (a, b),
            if name == "shared" {
                (shared(100), shared(20_000))
            } else {
                (absent(100), absent(20_000))
            }
        );
        assert_eq!(few, many, "{name}: memory grew with the rounds");
    }
}

/// The calls to `ayu.dup` in the module's functions.
fn dup_calls(w: &[u8]) -> usize {
    let mut dup = None;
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
                            if naming.name == "ayu.dup" {
                                dup = Some(naming.index);
                            }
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
    // (Nothing calls `ayu.dup` if it is not in the module.)
    match dup {
        Some(dup) => calls.iter().filter(|&&c| c == dup).count(),
        None => 0,
    }
}

/// The places in the module's functions that add one to a word of shared
/// memory in one step.
fn atomic_adds(w: &[u8]) -> usize {
    let mut adds = 0;
    for payload in Parser::new(0).parse_all(w) {
        if let Payload::CodeSectionEntry(body) = payload.unwrap() {
            for op in body.get_operators_reader().unwrap() {
                if matches!(op.unwrap(), Operator::I32AtomicRmwAdd { .. }) {
                    adds += 1;
                }
            }
        }
    }
    adds
}

#[test]
fn no_call_adds_a_reference() {
    // `ayu.array_own` still calls it for the elements of a shared array it
    // copies, and that is the one call.
    let plain = wasm_no_trace(SRC);
    assert!(dup_calls(&plain) <= 1);
    assert_eq!(atomic_adds(&plain), 0);
    // With threads neither: the count goes up where the reference is
    // added, in one step, since another thread may change it.
    let threaded = format!(
        "{SRC}\npub fn spawned() -> Int with Spawn = (spawn shared(3)).join().unwrap_or(0)\n"
    );
    let threaded = wasm_no_trace(&threaded);
    assert!(dup_calls(&threaded) <= 1, "{}", dup_calls(&threaded));
    assert!(atomic_adds(&threaded) > 5, "{}", atomic_adds(&threaded));
}
