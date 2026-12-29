//! A string made of part of some bytes (`decode_utf8_range`, and every string
//! std/json reads) is copied 16 bytes at a time when it is short (`copy_text`
//! in `src/codegen.rs`). What goes wrong with the like elsewhere is at the
//! ends: a read past the input, a write past the string into its neighbour,
//! and a byte missed or taken twice where two blocks meet.

mod common;
use common::*;

const PROGRAM: &str = r#"
// Each byte tells its place among those near it.
fn byte(i: Int) -> Int = 33 + i * 7 % 90

fn input(len: Int) -> Bytes {
  var b = Bytes.new()
  for i in 0..len { b = b.push(byte(i)) }
  b
}

fn right(text: String, from: Int, to: Int) -> Bool {
  if text.len() != to - from { return false }
  let bytes = text.to_bytes()
  for i in from..to {
    if bytes.at(i - from) != byte(i) { return false }
  }
  true
}

// Every part of every input to `n` bytes. The strings of an input are all
// held until the last is made, so one written past its end shows in another.
pub fn parts(n: Int) -> Int {
  var wrong = 0
  for len in 0..n + 1 {
    let b = input(len)
    for from in 0..len + 1 {
      var held: Array[String] = []
      for to in from..len + 1 {
        held = held.push(b.decode_utf8_range(from, to).unwrap_or("none"))
      }
      for to in from..len + 1 {
        if !right(held.at(to - from), from, to) { wrong = wrong + 1 }
      }
    }
  }
  wrong
}

// The same text is equal, and orders and joins the same, whether what came
// after it in the input was something else or nothing.
pub fn same() -> Int {
  var wrong = 0
  for len in 0..70 {
    let alone = input(len).decode_utf8_range(0, len).unwrap_or("none")
    let within = input(len + 40).decode_utf8_range(0, len).unwrap_or("none")
    if alone != within || alone < within || within < alone { wrong = wrong + 1 }
    if alone + "!" != within + "!" { wrong = wrong + 1 }
    if Map.new().insert(alone, 1).get(within) != Some(1) { wrong = wrong + 1 }
  }
  wrong
}

// Strings made and let go of: the memory is used again.
pub fn again(n: Int) -> Int {
  let b = input(100)
  var sum = 0
  for i in 0..n {
    let from = i % 30
    sum = sum + b.decode_utf8_range(from, from + i % 70).unwrap_or("").len()
  }
  sum
}

pub fn outside(from: Int, to: Int) -> Int =
  input(40).decode_utf8_range(from, to).unwrap_or("").len()
"#;

#[test]
fn every_part_of_every_input_is_copied_whole() {
    assert_eq!(call(PROGRAM, "parts", &[90]), Some(0));
}

#[test]
fn a_text_is_the_same_whatever_followed_it() {
    assert_eq!(call(PROGRAM, "same", &[]), Some(0));
}

#[test]
fn short_texts_give_their_memory_back() {
    let wasm = wasm(PROGRAM);
    // 210 turns go through every pair of start and length, 2415 for 70.
    let (few, small) = run_and_measure(&wasm, "again", 2_100);
    let (many, large) = run_and_measure(&wasm, "again", 42_000);
    assert_eq!((few, many), (30 * 2_415, 600 * 2_415));
    assert_eq!(small, large, "memory grew with the turns");
}

#[test]
fn a_part_not_inside_the_input_is_refused() {
    assert_eq!(call(PROGRAM, "outside", &[24, 40]), Some(16));
    assert_eq!(call(PROGRAM, "outside", &[40, 40]), Some(0));
    for (from, to) in [
        (-1, 3),
        (30, 41),
        (41, 41),
        (5, 4),
        (i64::MIN, 3),
        (3, i64::MAX),
    ] {
        run_err(PROGRAM, "outside", &[from, to]);
    }
}

/// The compiler written in Ayu copies them the same way.
#[test]
fn every_part_is_copied_whole_by_the_compiler_in_ayu_too() {
    let wasm = by_selfhost("text-copy", PROGRAM);
    assert_eq!(run_and_measure(&wasm, "parts", 90).0, 0);
    let (_, small) = run_and_measure(&wasm, "again", 2_100);
    let (sum, large) = run_and_measure(&wasm, "again", 42_000);
    assert_eq!((sum, small), (600 * 2_415, large));
}

#[test]
fn freeing_string_fields_reuses_pages_without_releasing_shared_text() {
    let program = r#"
fn batch(shared: String, turn: Int) -> Int {
  var rows: Array[(String, String)] = []
  for i in 0..4096 {
    let own = (turn + i).to_string()
    rows = rows.push((own, if i % 2 == 0 { shared } else { "fixed" }))
  }
  var wrong = 0
  for i in 0..4096 {
    let row = rows.at(i)
    let expected = if i % 2 == 0 { shared } else { "fixed" }
    if row.0 != (turn + i).to_string() || row.1 != expected {
      wrong = wrong + 1
    }
  }
  wrong
}

pub fn turns(n: Int) -> Int {
  let shared = "held-" + n.to_string()
  var wrong = 0
  for i in 0..n {
    wrong = wrong + batch(shared, i)
  }
  if shared == "held-" + n.to_string() { wrong } else { -1 }
}
"#;
    let module = wasm_no_trace(program);
    let (few, small) = run_and_measure(&module, "turns", 5);
    let (many, large) = run_and_measure(&module, "turns", 50);
    assert_eq!((few, many), (0, 0));
    assert_eq!(small, large);
}
