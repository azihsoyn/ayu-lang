//! A small struct in an `Option` or a `Result` that a function returns
//! without its cell is returned as its fields (SPEC §9): `Some(Got { value,
//! next })` allocates nothing where the caller takes it apart with a struct
//! pattern, in a `match` or in `let S { .. } = f(x)?`. Every other way to
//! make, keep, pass or take apart such a value gives the same results, and
//! lets go of what the struct holds: a struct with a `String` and an `Array`
//! goes through each of them 100,000 times, and memory does not grow (a
//! reference counted once too often never frees, Swift's and CPython's
//! classic leak; once too few frees what is still read).

mod common;
use ayu::runtime::{BenchOptions, run_benches};
use common::*;
use std::time::Duration;

const PAIRS: &str = r#"
struct Pair {
  name: String
  items: Array[Int]
}

struct Bad {
  why: String
}

// Made where it is returned: its fields go back as they are.
fn make(i: Int) -> Option[Pair] = if i >= 0 { Some(Pair { name: "n${i % 10}", items: [i, i + 1] }) } else { None }

// A struct in a variable, taken apart where it is returned.
fn kept(i: Int) -> Option[Pair] {
  let p = Pair { name: "k${i % 10}", items: [i] }
  if i >= 0 { Some(p) } else { None }
}

// A struct that an array holds too: its fields get references of their own.
fn shared(xs: Array[Pair], i: Int) -> Option[Pair] = xs.get(i % xs.len())

// What another such function returns, passed on.
fn again(i: Int) -> Option[Pair] = make(i)

// A value in a cell, taken apart.
fn given(o: Option[Pair]) -> Option[Pair] = o

// An error that is a struct, with its provenance beside it.
fn check(i: Int) -> Result[Int, Bad] = if i % 2 == 0 { Ok(i) } else { Err(Bad { why: "odd ${i % 10}" }) }

fn try_let(i: Int) -> Option[Int] {
  let Pair { name, items } = kept(i)?
  Some(name.len() + items.len())
}

// An argument that a call works out from what another argument is.
fn place(xs: Array[String], i: Int) -> Int = if xs.len() > 0 { i % xs.len() } else { 0 }

fn named(xs: Array[String], i: Int) -> Option[Pair] = match xs.get(i) {
  Some(name) => Some(Pair { name: name, items: [i] })
  None => None
}

fn try_let_of_call(xs: Array[String], i: Int) -> Option[Int] {
  let Pair { name, items } = named(xs, place(xs, i))?
  Some(name.len() + items.len())
}

fn try_err(i: Int) -> Result[Int, Bad] {
  let n = check(i)?
  Ok(n + 1)
}

pub fn by_pattern(n: Int) -> Int {
  var t = 0
  var i = 0
  while i < n {
    match make(i) {
      Some(Pair { name, items }) => t = t + name.len() + items.len()
      None => t = t - 1000
    }
    i = i + 1
  }
  t
}

pub fn by_let(n: Int) -> Int {
  var t = 0
  var i = 0
  while i < n {
    t = t + try_let(i).unwrap_or(-1000)
    i = i + 1
  }
  t
}

pub fn by_let_of_call(n: Int) -> Int {
  let xs = ["abc", "de"]
  var t = 0
  var i = 0
  while i < n {
    t = t + try_let_of_call(xs, i).unwrap_or(-1000)
    i = i + 1
  }
  // The array is still whole.
  t + xs.len()
}

pub fn whole(n: Int) -> Int {
  var t = 0
  var i = 0
  while i < n {
    match again(i) {
      Some(p) => t = t + p.name.len() + p.items.len()
      None => t = t - 1000
    }
    i = i + 1
  }
  t
}

pub fn ignored(n: Int) -> Int {
  var t = 0
  var i = 0
  while i < n {
    match make(i) {
      Some(_) => t = t + 1
      None => t = t - 1000
    }
    i = i + 1
  }
  t
}

pub fn half(n: Int) -> Int {
  var t = 0
  var i = 0
  while i < n {
    match kept(i) {
      Some(Pair { name, items: _ }) => t = t + name.len()
      None => t = t - 1000
    }
    i = i + 1
  }
  t
}

pub fn in_a_variable(n: Int) -> Int {
  var t = 0
  var i = 0
  var last: Option[Pair] = None
  while i < n {
    last = make(i)
    match last {
      Some(p) => t = t + p.items.len()
      None => t = t - 1000
    }
    i = i + 1
  }
  t
}

pub fn passed(n: Int) -> Int {
  var t = 0
  var i = 0
  while i < n {
    match given(make(i)) {
      Some(Pair { name, items }) => t = t + name.len() + items.len()
      None => t = t - 1000
    }
    i = i + 1
  }
  t
}

pub fn from_an_array(n: Int) -> Int {
  let xs = [Pair { name: "abc", items: [1, 2, 3] }, Pair { name: "de", items: [4] }]
  var t = 0
  var i = 0
  while i < n {
    match shared(xs, i) {
      Some(Pair { name, items }) => t = t + name.len() + items.len()
      None => t = t - 1000
    }
    i = i + 1
  }
  // The array's own are still whole.
  t + xs.get(0).map(fn(p: Pair) -> Int { p.name.len() }).unwrap_or(-1000)
}

pub fn errors(n: Int) -> Int {
  var t = 0
  var i = 0
  while i < n {
    match try_err(i) {
      Ok(v) => t = t + v
      Err(Bad { why }) => t = t + why.len()
    }
    i = i + 1
  }
  t
}
"#;

/// What each function gives for `n`, worked out the long way.
fn expected(name: &str, n: i64) -> i64 {
    let digits = |prefix: &str, i: i64| format!("{prefix}{}", i % 10).len() as i64;
    (0..n)
        .map(|i| match name {
            "by_pattern" | "passed" => digits("n", i) + 2,
            "by_let" => digits("k", i) + 1,
            "by_let_of_call" => [4, 3][(i % 2) as usize],
            "whole" => digits("n", i) + 2,
            "ignored" => 1,
            "half" => digits("k", i),
            "in_a_variable" => 2,
            "from_an_array" => [6, 3][(i % 2) as usize],
            "errors" if i % 2 == 0 => i + 1,
            "errors" => digits("odd ", i),
            _ => unreachable!("{name}"),
        })
        .sum::<i64>()
        + match name {
            "from_an_array" => 3,
            "by_let_of_call" => 2,
            _ => 0,
        }
}

const NAMES: [&str; 10] = [
    "by_pattern",
    "by_let",
    "by_let_of_call",
    "whole",
    "ignored",
    "half",
    "in_a_variable",
    "passed",
    "from_an_array",
    "errors",
];

#[test]
fn each_way_gives_what_a_struct_in_a_cell_gives() {
    let wasm = wasm(PAIRS);
    for name in NAMES {
        for n in [0, 1, 7] {
            let (got, _) = run_and_measure(&wasm, name, n);
            assert_eq!(got, expected(name, n), "{name}({n})");
        }
    }
}

#[test]
fn each_way_lets_go_of_what_the_struct_holds() {
    let wasm = wasm(PAIRS);
    for name in NAMES {
        let (_, few) = run_and_measure(&wasm, name, 1_000);
        let (got, many) = run_and_measure(&wasm, name, 100_000);
        assert_eq!(got, expected(name, 100_000), "{name}");
        assert_eq!(few, many, "{name}: memory grew with the number of calls");
    }
}

#[test]
fn a_struct_taken_apart_where_it_is_returned_is_never_made() {
    let src = r#"
struct Got {
  value: Int
  next: Int
}

fn step(i: Int) -> Option[Got] = if i >= 0 { Some(Got { value: i * 3, next: i + 1 }) } else { None }

fn by_match(n: Int) -> Int {
  var i = 0
  var t = 0
  while i < n {
    match step(i) {
      Some(Got { value, next }) => {
        t = t + value
        i = next
      }
      None => i = n
    }
  }
  t
}

fn by_let(n: Int) -> Int {
  var i = 0
  var t = 0
  while i < n {
    match next_of(i) {
      Some(at) => {
        t = t + at
        i = at
      }
      None => i = n
    }
  }
  t
}

fn next_of(i: Int) -> Option[Int] {
  let Got { value: _, next } = step(i)?
  Some(next)
}

// `step`, of numbers in an array; its argument is worked out from the array
// too, so it is stored before the call.
fn step_in(xs: Array[Int], i: Int) -> Option[Got] {
  var sum = 0
  for x in xs {
    sum = sum + x
  }
  if i >= 0 { Some(Got { value: sum, next: i + 1 }) } else { None }
}

fn after(xs: Array[Int], i: Int) -> Int = if xs.len() > 100 { i + 1 } else { i }

fn next_in(xs: Array[Int], i: Int) -> Option[Int] {
  let Got { value, next } = step_in(xs, after(xs, i))?
  Some(next + value)
}

fn by_let_of_call(xs: Array[Int], n: Int) -> Int {
  var i = 0
  var t = 0
  while i < n {
    match next_in(xs, i) {
      Some(at) => t = t + at
      None => t = t - 1
    }
    i = i + 1
  }
  t
}

bench "match" {
  measure { by_match(1000) }
}

bench "let" {
  measure { by_let(1000) }
}

bench "let, of a call with a call in its arguments" {
  let xs = [1, 2, 3]
  measure { by_let_of_call(xs, 1000) }
}
"#;
    let wasm = ayu::compile_benches(src).expect("compiles");
    let options = BenchOptions {
        time: Duration::from_millis(30),
        samples: 3,
        ..BenchOptions::default()
    };
    for r in run_benches(&wasm, None, "", options).expect("runs") {
        let now = r.now.as_ref().expect("measured");
        assert_eq!((now.objects, now.bytes), (0.0, 0.0), "{}: {now:?}", r.name);
    }
}
