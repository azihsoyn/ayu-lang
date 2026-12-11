//! A loop that pushes to an array in every round, and that only its
//! condition ends (no `break`, no `return`), pushes exactly `end - at`
//! times: it makes room for them all once, where it begins
//! (`Reserve::every` in `src/codegen.rs`), and its rounds then push without
//! a check. It took the room as the array filled, doubling it, so for a
//! while it held the old array and the new one.
//!
//! The arrays it builds are the same, a shared array it starts from is left
//! as it was, and a loop that fails part way fails where it did.
mod common;
use common::*;

const SRC: &str = "
fn build(from: Int, to: Int) -> Array[Int] {
  var xs: Array[Int] = Array.new()
  var i = from
  while i < to {
    xs = xs.push(i * 2)
    i = i + 1
  }
  xs
}

fn build_through(from: Int, to: Int) -> Array[Int] {
  var xs = [7]
  var i = from
  while i <= to {
    xs = xs.push(i)
    i = i + 1
  }
  xs
}

fn digest(xs: Array[Int]) -> Int {
  var h = xs.len()
  for x in xs {
    h = (h * 31 + x) % 1000000007
  }
  h
}

pub fn built(n: Int) -> Int = digest(build(0, n))
pub fn built_from(n: Int) -> Int = digest(build(n, 10))
pub fn through(n: Int) -> Int = digest(build_through(0 - 3, n))

// A shared array grows into a copy; the first is as it was.
pub fn shared(n: Int) -> Int {
  let first = [1, 2, 3]
  var xs = first
  var i = 0
  while i < n {
    xs = xs.push(i)
    i = i + 1
  }
  digest(xs) * 1000 + digest(first)
}

// Fails in round `n` of 1000000.
pub fn fails_part_way(n: Int) -> Int {
  var xs: Array[Int] = Array.new()
  var i = 0
  while i < 1000000 {
    xs = xs.push(i)
    assert(i != n)
    i = i + 1
  }
  xs.len()
}

// Strings, which are counted.
pub fn strings(n: Int) -> Int {
  var xs: Array[String] = Array.new()
  var i = 0
  while i < n {
    xs = xs.push(i.to_string())
    i = i + 1
  }
  var total = 0
  for x in xs {
    total = total + x.len()
  }
  total
}

// The same loop, but a `break` it never takes keeps it from knowing how
// many times it pushes: it grows as it fills.
pub fn grown(n: Int) -> Int {
  var xs: Array[Int] = Array.new()
  var i = 0
  while i < n {
    if i < 0 {
      break
    }
    xs = xs.push(i)
    i = i + 1
  }
  xs.len()
}

pub fn reserved(n: Int) -> Int {
  var xs: Array[Int] = Array.new()
  var i = 0
  while i < n {
    xs = xs.push(i)
    i = i + 1
  }
  xs.len()
}
";

fn digest(xs: &[i64]) -> i64 {
    let mut h = xs.len() as i64;
    for x in xs {
        h = (h * 31 + x) % 1_000_000_007;
    }
    h
}

#[test]
fn the_arrays_are_the_same() {
    for n in [0, 1, 2, 3, 5, 100, 4097, 100_000, (1 << 20) + 5] {
        let want: Vec<i64> = (0..n).map(|i| i * 2).collect();
        assert_eq!(call(SRC, "built", &[n]), Some(digest(&want)), "built({n})");
    }
    for n in [-5, 0, 3, 9, 10, 11, 20] {
        let want: Vec<i64> = (n..10).map(|i| i * 2).collect();
        assert_eq!(
            call(SRC, "built_from", &[n]),
            Some(digest(&want)),
            "built_from({n})"
        );
    }
    for n in [-10, -4, -3, -2, 0, 7] {
        let mut want = vec![7];
        want.extend(-3..=n);
        assert_eq!(
            call(SRC, "through", &[n]),
            Some(digest(&want)),
            "through({n})"
        );
    }
    for n in [0, 1, 50] {
        let mut want = vec![1, 2, 3];
        want.extend(0..n);
        assert_eq!(
            call(SRC, "shared", &[n]),
            Some(digest(&want) * 1000 + digest(&[1, 2, 3])),
            "shared({n})"
        );
    }
    let len: usize = (0..2000).map(|i: i64| i.to_string().len()).sum();
    assert_eq!(call(SRC, "strings", &[2000]), Some(len as i64));
    let err = run_err(SRC, "fails_part_way", &[12]);
    assert!(err.contains("assert"), "{err}");
    assert_eq!(call(SRC, "fails_part_way", &[-1]), Some(1_000_000));
}

#[test]
fn room_is_made_once() {
    let w = wasm_no_trace(SRC);
    let (a, reserved) = run_and_measure(&w, "reserved", 300_000);
    let (b, grown) = run_and_measure(&w, "grown", 300_000);
    assert_eq!((a, b), (300_000, 300_000));
    // 2.4 MB at once, where growing held 2 MB and 4 MB while it copied.
    assert!(
        reserved < grown,
        "pages: {reserved} reserved, {grown} grown"
    );
}
