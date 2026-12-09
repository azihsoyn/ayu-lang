//! An `Array[Bool]` keeps an element in one byte (SPEC §4): it does what an
//! array with a slot of 8 for each does, in an eighth of the memory.
mod common;
use common::wasm_no_trace;

fn call(wasm: &[u8], name: &str, args: &[i64]) -> i64 {
    ayu::runtime::run(wasm, name, args, false)
        .unwrap_or_else(|e| panic!("{e:#}"))
        .0
        .expect("a result")
}

const SRC: &str = r#"
struct Board { cells: Array[Bool], name: String }

fn draw(state: Int) -> Int = (state * 1103515245 + 12345) % 2147483648

fn same(a: Array[Bool], m: Array[Int]) -> Int {
  if a.len() != m.len() {
    return 1
  }
  var wrong = 0
  var i = 0
  while i < a.len() {
    if a.at(i) != (m.at(i) == 1) {
      wrong = wrong + 1
    }
    if a.get(i) != Some(m.at(i) == 1) {
      wrong = wrong + 1
    }
    i = i + 1
  }
  if a.get(a.len()) != None || a.get(-1) != None {
    wrong = wrong + 1
  }
  wrong
}

fn ones(a: Array[Bool]) -> Int {
  var n = 0
  for x in a {
    if x {
      n = n + 1
    }
  }
  n
}

// The same pushes, pops and sets on an `Array[Bool]` and on an `Array[Int]`
// of 0 and 1, with a copy of the first kept from time to time and read
// later: how many times they differ.
pub fn steps(seed: Int, n: Int) -> Int {
  var state = seed
  var a: Array[Bool] = []
  var m: Array[Int] = []
  var kept: Array[Bool] = []
  var kept_m: Array[Int] = []
  var wrong = 0
  var k = 0
  while k < n {
    state = draw(state)
    let r = (state / 65536) % 16
    state = draw(state)
    let bit = (state / 65536) % 2
    if r < 8 {
      a = a.push(bit == 1)
      m = m.push(bit)
    } else if r < 11 && a.len() > 0 {
      let at = (state / 131072) % a.len()
      a = a.set(at, bit == 1)
      m = m.set(at, bit)
    } else if r < 13 && a.len() > 0 {
      if a.last() != Some(m.last().unwrap_or(7) == 1) {
        wrong = wrong + 1
      }
      a = a.pop()
      m = m.pop()
    } else if r == 13 {
      wrong = wrong + same(kept, kept_m)
      kept = a
      kept_m = m
    } else if r == 14 {
      wrong = wrong + same(a.reverse().reverse(), m)
      wrong = wrong + same(a.map(fn(x: Bool) -> Bool { !x }).map(fn(x: Bool) -> Bool { !x }), m)
      if a.filter(fn(x: Bool) -> Bool { x }).len() != ones(a) {
        wrong = wrong + 1
      }
      if a.to_list().to_array() != a {
        wrong = wrong + 1
      }
    } else {
      wrong = wrong + same(a, m)
    }
    k = k + 1
  }
  wrong + same(a, m) + same(kept, kept_m)
}

// Literals, `filled`, a field of a struct, equality and text.
pub fn pieces() -> Int {
  var wrong = 0
  let lit = [true, false, true, true, false, false, false, true, true]
  if same(lit, [1, 0, 1, 1, 0, 0, 0, 1, 1]) != 0 {
    wrong = wrong + 1
  }
  if "${lit}" != "[true, false, true, true, false, false, false, true, true]" {
    wrong = wrong + 2
  }
  let on = Array.filled(37, true)
  let off = Array.filled(37, false)
  if ones(on) != 37 || ones(off) != 0 || on == off || on != Array.filled(37, true) {
    wrong = wrong + 4
  }
  let board = Board { cells: on.set(5, false), name: "b" }
  let other = Board { cells: board.cells.set(6, false), name: board.name }
  if ones(board.cells) != 36 || ones(other.cells) != 35 || ones(on) != 37 {
    wrong = wrong + 8
  }
  if lit.contains(false) != true || Array.filled(3, true).contains(false) {
    wrong = wrong + 16
  }
  if lit.last() != Some(true) || lit.fold(0, fn(n: Int, x: Bool) -> Int { if x { n + 1 } else { n } }) != 5 {
    wrong = wrong + 32
  }
  wrong
}

pub fn out_of_range(i: Int) -> Int = if [true, false].at(i) { 1 } else { 0 }

// A million flags, and how many are set.
pub fn many(n: Int) -> Int {
  var flags = Array.filled(n, false)
  var i = 0
  while i < n {
    flags = flags.set(i, i % 3 == 0)
    i = i + 1
  }
  ones(flags)
}
"#;

#[test]
fn it_does_what_an_array_of_slots_does() {
    let wasm = wasm_no_trace(SRC);
    for seed in [1, 99, 123456] {
        assert_eq!(call(&wasm, "steps", &[seed, 3000]), 0, "seed {seed}");
    }
    assert_eq!(call(&wasm, "pieces", &[]), 0);
}

/// A million flags fit in a million bytes and a little: 16 pages of 64
/// KiB, where slots of 8 took 123 (and with the copy `filled` grows
/// through, more).
#[test]
fn a_flag_takes_a_byte() {
    let wasm = wasm_no_trace(SRC);
    let (set, pages) = common::run_and_measure(&wasm, "many", 1_000_000);
    assert_eq!(set, 333_334);
    assert!(pages <= 40, "{pages} pages");
}

/// A program with tasks, whose memory is shared and whose counts are atomic.
const TASKS: &str = r#"
fn ones(a: Array[Bool]) -> Int {
  var n = 0
  for x in a {
    if x {
      n = n + 1
    }
  }
  n
}

fn flip(a: Array[Bool]) -> Array[Bool] = a.map(fn(x: Bool) -> Bool { !x }).push(true)

// Flags given to two tasks, which each give back flags of their own, while
// this one still holds them.
pub fn tasks(n: Int) -> Int with Spawn {
  var flags: Array[Bool] = []
  var i = 0
  while i < n {
    flags = flags.push(i % 4 == 0)
    i = i + 1
  }
  let a = spawn flip(flags)
  let b = spawn flip(flags.set(0, false))
  let got = a.join().unwrap_or([])
  let other = b.join().unwrap_or([])
  ones(flags) * 1000000 + ones(got) * 1000 + ones(other)
}
"#;

#[test]
fn tasks_take_and_give_them() {
    let wasm = wasm_no_trace(TASKS);
    // 100 flags, 25 set: 76 after a flip and a push, 77 with the first off.
    assert_eq!(call(&wasm, "tasks", &[100]), 25_076_077);
}

#[test]
fn an_index_outside_it_fails() {
    let wasm = wasm_no_trace(SRC);
    assert_eq!(call(&wasm, "out_of_range", &[0]), 1);
    assert_eq!(call(&wasm, "out_of_range", &[1]), 0);
    for i in [2, -1, 8, 1 << 33] {
        assert!(
            ayu::runtime::run(&wasm, "out_of_range", &[i], false).is_err(),
            "index {i}"
        );
    }
}
