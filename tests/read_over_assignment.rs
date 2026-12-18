//! A variable read in place (an element of an array, a byte of `Bytes`) while
//! a later argument assigns it: the read is of the value it had, as arguments
//! run left to right. It was read without a reference, and so from memory
//! that the assignment had freed.
mod common;
use common::*;

const PROGRAM: &str = r#"
struct Held {
  items: Array[Int]
}

fn fresh(n: Int, v: Int) -> Array[Int] {
  var out: Array[Int] = []
  for i in 0..n {
    out = out.push(v + i)
  }
  out
}

fn bytes(n: Int, v: Int) -> Bytes {
  var out = Bytes.new()
  for i in 0..n {
    out = out.push(v + i)
  }
  out
}

pub fn at_index() -> Int {
  var a = fresh(4, 100)
  let got = a.at({
    a = fresh(4, 900)
    fresh(4, 500).len() - 4
  })
  got * 1000 + a.at(0)
}

pub fn get_index() -> Int {
  var a = fresh(4, 100)
  a.get({
    a = fresh(4, 900)
    fresh(4, 500).len() - 4
  }).unwrap_or(-1)
}

pub fn of_field() -> Int {
  var h = Held { items: fresh(4, 100) }
  h.items.at({
    h = Held { items: fresh(4, 900) }
    fresh(4, 500).len() - 4
  })
}

pub fn of_bytes() -> Int {
  var b = bytes(4, 10)
  b.at({
    b = bytes(4, 90)
    bytes(4, 50).len() - 4
  })
}

pub fn of_strings() -> Int {
  var a = ["ayu ${1}", "river ${2}"]
  let got = a.at({
    a = ["new ${3}", "new ${4}"]
    ["other ${5}", "other ${6}"].len() - 2
  })
  if got == "ayu 1" { 1 } else { 0 }
}

fn given(f: fn(Array[Int], Int) -> Int) -> Int {
  var a = fresh(4, 100)
  f(a, {
    a = fresh(4, 900)
    fresh(4, 500).len() - 4
  })
}

fn given_an_element(f: fn(Array[Int], Int) -> Int) -> Int {
  var a = [fresh(4, 100)]
  f(a.at(0), {
    a = [fresh(4, 900)]
    fresh(4, 500).len() - 4
  })
}

fn add(a: Array[Int], n: Int) -> Int = a.at(0) + n

// The body in place of the call, and a function the closure hands on to.
pub fn of_closures() -> Int =
  given(fn(a, n) { a.at(0) + n }) + given(add) + given_an_element(fn(a, n) { a.at(0) + n }) + given_an_element(add)

// The array read is the short one, whatever the long one has.
pub fn past_the_end(n: Int) -> Int {
  var a = fresh(2, 100)
  a.at({
    a = fresh(n, 900)
    5
  })
}

// The loop knows the length of the array it began with.
pub fn past_the_end_in_a_loop(n: Int) -> Int {
  var a = fresh(n, 1)
  var total = 0
  for i in 0..a.len() {
    total = total + a.at({
      a = fresh(1, 7)
      i
    })
  }
  total
}

pub fn rounds(n: Int) -> Int {
  var total = 0
  for _ in 0..n {
    total = total + at_index() + of_field() + of_bytes() + of_strings() + of_closures()
  }
  total
}
"#;

#[test]
fn what_is_read_is_the_value_before_the_assignment() {
    assert_eq!(call(PROGRAM, "at_index", &[]), Some(100_900));
    assert_eq!(call(PROGRAM, "get_index", &[]), Some(100));
    assert_eq!(call(PROGRAM, "of_field", &[]), Some(100));
    assert_eq!(call(PROGRAM, "of_bytes", &[]), Some(10));
    assert_eq!(call(PROGRAM, "of_strings", &[]), Some(1));
    assert_eq!(call(PROGRAM, "of_closures", &[]), Some(400));
    assert_eq!(call(PROGRAM, "rounds", &[1000]), Some(101_411_000));
}

#[test]
fn the_check_is_of_the_array_that_is_read() {
    for (name, n) in [("past_the_end", 9), ("past_the_end_in_a_loop", 4)] {
        let err = run_err(PROGRAM, name, &[n]);
        assert!(err.contains("0 <= index < len()"), "{name}: {err}");
    }
}
