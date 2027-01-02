//! An array of `(String, json.Value)`, an object's fields, keeps each pair
//! in its slots, also in a program with tasks. A `push` to one that another
//! task holds too copies it: every name and value then has one reference
//! more, for the copy, whatever the other task does with its own reference
//! meanwhile (lets go of it, copies it too). A count one too few frees a
//! name another task still reads; one too many keeps it for good.

mod common;
use common::*;

const SRC: &str = r#"
import "std/json"

fn sum(text: String) -> Int {
  var h = 7
  for b in text.to_bytes() {
    h = (h * 31 + b) % 1000003
  }
  h
}

fn seen(fs: Array[(String, json.Value)]) -> Int {
  var h = fs.len()
  var i = 0
  while i < fs.len() {
    h = (h * 131 + sum(fs[i].0)) % 1000003
    h = match fs[i].1 {
      json.String(s) => (h * 131 + sum(s)) % 1000003
      json.Int(n) => (h * 131 + n) % 1000003
      json.Array(xs) => (h * 131 + xs.len()) % 1000003
      _ => h
    }
    i += 1
  }
  h
}

// Adds to its own copy of what the others hold too, then reads it all.
fn more(fs: Array[(String, json.Value)], k: Int) -> Int {
  var mine = fs
  var i = 0
  while i < 3 + k {
    mine = mine.push(("task ${k} field ${i}", json.String("value ${i} of task ${k}, long enough to be an object")))
    i += 1
  }
  seen(mine)
}

fn base(round: Int) -> Array[(String, json.Value)] {
  var fs: Array[(String, json.Value)] = []
  fs = fs.push(("name of round ${round % 7}", json.String("a text that is an object of its own ${round % 5}")))
  fs = fs.push(("count", json.Int(round % 11)))
  fs = fs.push(("items", json.Array([json.Int(1), json.String("inside an array")])))
  fs = fs.push(("nothing", json.Null))
  fs
}

fn alone(round: Int) -> Int {
  let fs = base(round)
  more(fs, 0) + more(fs, 1) + more(fs, 2) + more(fs, 3)
}

pub fn stress(rounds: Int) -> Int with Spawn {
  var wrong = 0
  var round = 0
  while round < rounds {
    let fs = base(round)
    let a = spawn more(fs, 0)
    let b = spawn more(fs, 1)
    let c = spawn more(fs, 2)
    // Here too, while they run.
    let d = more(fs, 3)
    let got = a.join().unwrap_or(-1) + b.join().unwrap_or(-1) + c.join().unwrap_or(-1) + d
    if got != alone(round) { wrong += 1 }
    round += 1
  }
  wrong
}
"#;

#[test]
fn a_push_to_fields_another_task_holds_keeps_every_count_right() {
    let wasm = wasm_no_trace(SRC);
    let pages = |rounds: i64| {
        let (result, host) = run(&wasm, "stress", &[rounds], false).unwrap();
        assert_eq!(result, Some(0), "a task read other fields than one alone");
        host.memory_pages
    };
    let warmed = pages(5_000);
    let grown = pages(40_000);
    // A leak of one 16-byte object a round would be 8 pages more.
    assert!(
        grown <= warmed + 4,
        "{warmed} pages after 5,000 rounds, {grown} after 40,000"
    );
}
