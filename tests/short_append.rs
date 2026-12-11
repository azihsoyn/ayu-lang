//! A literal of up to eight bytes added to a string (`s + "ab,"`) is written
//! with one 8-byte store after the string's text when the string is the
//! call's alone and has room (`ayu.str_append_short` in `src/codegen.rs`);
//! otherwise it is concatenated as before. The bytes the store writes past
//! the new length are beyond the text, so nothing may read them: not `==`,
//! not `len`, not a later append, and not a string next to it in memory.
mod common;
use ayu::runtime::{RunOptions, Runner};
use common::{wasm, wasm_no_trace};
use wasmparser::{Operator, Parser, Payload};

const SRC: &str = r#"
fn sum(s: String) -> Int {
  let b = s.to_bytes()
  var total = 0
  var i = 0
  while i < b.len() {
    total = total + b.at(i) * (i + 1)
    i = i + 1
  }
  total * 1000 + s.len()
}

// Many appends: the string grows past its room again and again.
pub fn grown(n: Int) -> Int {
  var s = ""
  var i = 0
  while i < n {
    s = s + "ab,"
    i = i + 1
  }
  sum(s)
}

// Each length of literal, one to eight bytes, and one that is longer.
pub fn lengths(n: Int) -> Int {
  var s = "start"
  var i = 0
  while i < n {
    s = s + "a" + "bc" + "def" + "ghij" + "klmno" + "pqrstu" + "vwxyz01" + "23456789" + "longer than eight"
    i = i + 1
  }
  sum(s)
}

// Bytes, not characters: "é漢" is five.
pub fn utf8(n: Int) -> Int {
  var s = ""
  var i = 0
  while i < n {
    s = s + "é漢" + "→"
    i = i + 1
  }
  sum(s)
}

// A string another variable holds is not changed in place, even with room:
// it grows alone first (an append to a shared string allocates only what
// it needs), and every other round it is shared.
pub fn shared(n: Int) -> Int {
  var s = "x"
  var i = 0
  var kept = 0
  while i < n {
    if i % 2 == 0 {
      let t = s
      s = s + "yz"
      kept = kept + sum(t)
    } else {
      s = s + "yz"
    }
    i = i + 1
  }
  sum(s) + kept
}

// Two strings that grow side by side, with interpolated numbers.
pub fn neighbours(n: Int) -> Int {
  var a = ""
  var b = ""
  var i = 0
  while i < n {
    a = a + "w${i}" + ","
    b = b + "<" + "${i * 7}" + ">"
    i = i + 1
  }
  sum(a) * 31 + sum(b)
}

// What is written past the text is not compared, nor copied by `+`.
pub fn compared() -> Int {
  var s = "0123456789012345678901234567890123456789"
  s = s + "a"
  s = s + "b"
  let same = if s == "0123456789012345678901234567890123456789ab" { 1 } else { 0 }
  let t = s + s
  let both = if t == "0123456789012345678901234567890123456789ab0123456789012345678901234567890123456789ab" { 10 } else { 0 }
  same + both + t.len() * 100
}
"#;

fn sum(s: &str) -> i64 {
    let b = s.as_bytes();
    let total: i64 = b
        .iter()
        .enumerate()
        .map(|(i, &c)| c as i64 * (i as i64 + 1))
        .sum();
    total * 1000 + b.len() as i64
}

fn expected(name: &str, n: i64) -> i64 {
    let mut s = String::new();
    match name {
        "grown" => (0..n).for_each(|_| s.push_str("ab,")),
        "lengths" => {
            s.push_str("start");
            for _ in 0..n {
                s.push_str("abcdefghijklmnopqrstuvwxyz0123456789longer than eight");
            }
        }
        "utf8" => (0..n).for_each(|_| s.push_str("é漢→")),
        "shared" => {
            s.push('x');
            let mut kept = 0;
            for i in 0..n {
                if i % 2 == 0 {
                    kept += sum(&s);
                }
                s.push_str("yz");
            }
            return sum(&s) + kept;
        }
        "neighbours" => {
            let mut b = String::new();
            for i in 0..n {
                s.push_str(&format!("w{i},"));
                b.push_str(&format!("<{}>", i * 7));
            }
            return sum(&s) * 31 + sum(&b);
        }
        _ => unreachable!(),
    }
    sum(&s)
}

#[test]
fn appends_give_the_same_text() {
    for w in [wasm(SRC), wasm_no_trace(SRC)] {
        let r = Runner::new(&w).unwrap();
        let call = |name: &str, args: &[i64]| {
            r.call(name, args, RunOptions::default())
                .unwrap_or_else(|e| panic!("{name}{args:?}: {e}"))
                .0
                .unwrap()
        };
        for name in ["grown", "lengths", "utf8", "shared", "neighbours"] {
            for n in [0, 1, 2, 3, 7, 10, 11, 31, 100, 1000] {
                assert_eq!(call(name, &[n]), expected(name, n), "{name}({n})");
            }
        }
        assert_eq!(call("compared", &[]), 8411);
    }
}

/// The appends of literals call the helper, not `ayu.str_concat` directly.
#[test]
fn short_literals_use_the_store() {
    let w = wasm_no_trace(SRC);
    let mut names = std::collections::HashMap::new();
    let mut calls: Vec<u32> = Vec::new();
    for payload in Parser::new(0).parse_all(&w) {
        match payload.unwrap() {
            Payload::CustomSection(c) if c.name() == "name" => {
                let r = wasmparser::NameSectionReader::new(wasmparser::BinaryReader::new(
                    c.data(),
                    c.data_offset(),
                ));
                for n in r {
                    if let wasmparser::Name::Function(map) = n.unwrap() {
                        for naming in map {
                            let naming = naming.unwrap();
                            names.insert(naming.index, naming.name.to_string());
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
    let count = |n: &str| {
        calls
            .iter()
            .filter(|i| names.get(i).is_some_and(|x| x == n))
            .count()
    };
    // "a" ... "23456789" in `lengths`, and the literals of the others.
    assert!(count("ayu.str_append_short") >= 14, "{calls:?} {names:?}");
}
