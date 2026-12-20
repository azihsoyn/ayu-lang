//! Texts are joined, cut and split by a copy that moves up to 64 bytes
//! itself, 16 at a time or as words that may share bytes (`copy_bytes` in
//! `src/codegen.rs`). What goes wrong with the like elsewhere is at the ends:
//! a byte missed or taken twice where two parts meet, and a write past the
//! text into its neighbour. So every length from nothing to past the last
//! block is tried, with all the texts of a round held to its end.

mod common;
use common::*;

const PROGRAM: &str = r#"
// Each byte tells its place among those near it. None is a comma.
fn byte(i: Int) -> Int = 48 + i * 7 % 71

// `len` bytes of the row, from its `from`th on, made a byte at a time.
fn row(from: Int, len: Int) -> String {
  var b = Bytes.new()
  for i in from..from + len { b = b.push(byte(i)) }
  b.decode_utf8().unwrap_or("none")
}

fn right(text: String, from: Int, len: Int) -> Bool {
  let b = text.to_bytes()
  if b.len() != len { return false }
  for i in 0..len {
    if b.at(i) != byte(from + i) { return false }
  }
  true
}

// `a + b` for every two lengths to `n`, and `a` and `b` as they were.
pub fn joined(n: Int) -> Int {
  var wrong = 0
  for x in 0..n + 1 {
    let a = row(0, x)
    var held: Array[String] = []
    for y in 0..n + 1 {
      let b = row(x, y)
      held = held.push(a + b)
      if !right(b, x, y) { wrong = wrong + 1 }
    }
    for y in 0..n + 1 {
      if !right(held.at(y), 0, x + y) { wrong = wrong + 1 }
    }
    if !right(a, 0, x) { wrong = wrong + 1 }
  }
  wrong
}

// The same into a text that has the room: steps of `step` bytes.
pub fn grown(step: Int) -> Int {
  var text = ""
  var other = ""
  for k in 0..40 {
    text = text + row(k * step, step)
    other = other + row(k * step, step)
  }
  if right(text, 0, 40 * step) && right(other, 0, 40 * step) { 0 } else { 1 }
}

// Every part of a text of `n` bytes.
pub fn cut(n: Int) -> Int {
  let text = row(0, n)
  var wrong = 0
  for from in 0..n + 1 {
    var held: Array[String] = []
    for to in from..n + 1 { held = held.push(text.substring(from, to)) }
    for to in from..n + 1 {
      if !right(held.at(to - from), from, to - from) { wrong = wrong + 1 }
    }
  }
  wrong
}

// Parts of 0, 1, ... `n` bytes between commas.
pub fn split(n: Int) -> Int {
  var text = row(0, 0)
  for len in 1..n + 1 { text = text + "," + row(len, len) }
  var wrong = 0
  var len = 0
  for part in text.split(",") {
    if !right(part, len, len) { wrong = wrong + 1 }
    len = len + 1
  }
  if len == n + 1 { wrong } else { -1 }
}
"#;

#[test]
fn texts_of_every_two_lengths_are_joined_whole() {
    assert_eq!(call(PROGRAM, "joined", &[85]), Some(0));
}

#[test]
fn a_text_grows_by_steps_of_every_length() {
    let wasm = wasm(PROGRAM);
    for step in 0..=85 {
        assert_eq!(run_and_measure(&wasm, "grown", step).0, 0, "step {step}");
    }
}

#[test]
fn every_part_of_a_text_is_cut_whole() {
    assert_eq!(call(PROGRAM, "cut", &[100]), Some(0));
}

#[test]
fn parts_of_every_length_are_split_whole() {
    assert_eq!(call(PROGRAM, "split", &[100]), Some(0));
}

/// The compiler written in Ayu joins, cuts and splits them the same way.
#[test]
fn the_compiler_in_ayu_copies_them_whole_too() {
    let wasm = by_selfhost("join-copy", PROGRAM);
    for (f, n) in [("joined", 85), ("cut", 100), ("split", 100)] {
        assert_eq!(run_and_measure(&wasm, f, n).0, 0, "{f}");
    }
    for step in 0..=85 {
        assert_eq!(run_and_measure(&wasm, "grown", step).0, 0, "step {step}");
    }
}
