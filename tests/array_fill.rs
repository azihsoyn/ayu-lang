//! `Array.filled` and `Bytes.filled` write their elements at once (the
//! prelude's `raw_fill`): every element is the value, for each kind of
//! element, a counted value is held once for each, and the primitive
//! refuses an array that is shared or too small.
mod common;
use common::{run_and_measure, wasm_no_trace};

fn call(wasm: &[u8], name: &str, args: &[i64]) -> i64 {
    ayu::runtime::run(wasm, name, args, false)
        .unwrap_or_else(|e| panic!("{e:#}"))
        .0
        .expect("a result")
}

const SRC: &str = r#"
struct Point { x: Int, y: Int }

// 1 for each kind of element that `filled(n, ..)` gets wrong.
pub fn kinds(n: Int) -> Int {
  let want = if n > 0 { n } else { 0 }
  var wrong = 0
  let ints = Array.filled(n, -7)
  let floats = Array.filled(n, 2.5)
  let on = Array.filled(n, true)
  let off = Array.filled(n, false)
  let bytes = Bytes.filled(n, 200)
  let texts = Array.filled(n, "ab" + n.to_string())
  let points = Array.filled(n, Point { x: n, y: 2 })
  let units = Array.filled(n, ())
  let nested = Array.filled(n, [1, 2, 3])
  if ints.len() != want || floats.len() != want || on.len() != want || off.len() != want {
    wrong = wrong + 1
  }
  if bytes.len() != want || texts.len() != want || points.len() != want || units.len() != want || nested.len() != want {
    wrong = wrong + 1
  }
  var i = 0
  while i < want {
    if ints.at(i) != -7 || floats.at(i) != 2.5 || !on.at(i) || off.at(i) || bytes.at(i) != 200 {
      wrong = wrong + 1
    }
    if texts.at(i) != "ab" + n.to_string() || points.at(i).x != n || points.at(i).y != 2 || nested.at(i).at(2) != 3 {
      wrong = wrong + 1
    }
    i = i + 1
  }
  // What is filled can be added to and changed, and a copy stays as it was.
  let more = ints.push(1).set(0, 5)
  if more.len() != want + 1 || ints.len() != want || (want > 0 && (more.at(0) != 5 || ints.at(0) != -7)) {
    wrong = wrong + 1
  }
  let texts2 = texts.push("z")
  if texts2.len() != want + 1 || texts.len() != want {
    wrong = wrong + 1
  }
  wrong
}

// Arrays of a counted value, made and dropped `n` times: the memory they
// took comes back, the value's too.
pub fn again(n: Int) -> Int {
  var total = 0
  var k = 0
  while k < n {
    let a = Array.filled(100, "text " + k.to_string())
    let b = Array.filled(50, a)
    total = total + b.at(49).at(99).len() + a.len()
    k = k + 1
  }
  total
}

pub fn not_a_byte(x: Int) -> Int = Bytes.filled(3, x).len()
"#;

#[test]
fn every_element_is_the_value() {
    let wasm = wasm_no_trace(SRC);
    for n in [-3, 0, 1, 2, 7, 8, 9, 15, 16, 17, 100, 1000] {
        assert_eq!(call(&wasm, "kinds", &[n]), 0, "n = {n}");
    }
}

#[test]
fn counted_values_are_given_back() {
    let wasm = wasm_no_trace(SRC);
    let (small, pages_small) = run_and_measure(&wasm, "again", 20);
    let (large, pages_large) = run_and_measure(&wasm, "again", 4000);
    assert!(small > 0 && large > small);
    assert_eq!(pages_small, pages_large, "memory grew with the rounds");
}

#[test]
fn bytes_are_still_bytes() {
    let wasm = wasm_no_trace(SRC);
    assert_eq!(call(&wasm, "not_a_byte", &[255]), 3);
    for x in [256, -1] {
        assert!(
            ayu::runtime::run(&wasm, "not_a_byte", &[x], false).is_err(),
            "{x}"
        );
    }
}

/// The primitive checks what it is given: memory stays safe whatever the
/// prelude does with it.
#[test]
fn the_primitive_refuses_a_shared_or_small_array() {
    let src = r#"
fn fill(a: Array[Int], n: Int, x: Int) -> Array[Int] = a.raw_fill(n, x)

pub fn room(cap: Int, n: Int) -> Int {
  let a: Array[Int] = Array.with_capacity(cap)
  fill(a, n, 4).len()
}

pub fn shared(n: Int) -> Int {
  let a: Array[Int] = Array.with_capacity(8)
  let b = fill(a, n, 4)
  a.len() + b.len()
}
"#;
    let typed = ayu::check_with_prelude_fns(src, ayu::Mode::Build, &["fill"])
        .unwrap_or_else(|e| panic!("compile error: {e}"));
    let wasm = ayu::generate_with(&typed, ayu::codegen::Options::default());
    assert_eq!(call(&wasm, "room", &[8, 8]), 8);
    assert_eq!(call(&wasm, "room", &[8, -1]), 0);
    for (cap, n) in [(8, 9), (0, 1), (4, 1 << 40)] {
        assert!(
            ayu::runtime::run(&wasm, "room", &[cap, n], false).is_err(),
            "{n} in room for {cap}"
        );
    }
    assert!(ayu::runtime::run(&wasm, "shared", &[3], false).is_err());
}
