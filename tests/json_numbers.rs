//! `std/json` reads a number's digits up to eight at a time (SWAR). What a
//! reader of that kind gets wrong elsewhere is a digit lost or counted twice
//! where one step ends and the next begins, and a byte next to the digits
//! (`/` and `:`) taken for one. So numbers of every length around the steps
//! are compared with the prelude's `to_float`, which takes them otherwise,
//! and a byte that is no digit is put at each place.

mod common;
use common::*;

const PROGRAM: &str = r#"
import "std/json"

fn draw(s: Int) -> Int = (s * 1103515245 + 12345) % 2147483648

// `n` digits, the first one not 0.
fn digits(seed: Int, n: Int) -> String {
  var s = seed
  var out = ""
  for k in 0..n {
    s = draw(s)
    let d = s / 65536 % 10
    out = out + "${if k == 0 && d == 0 { 7 } else { d }}"
  }
  out
}

fn number_of(text: String) -> Option[Float] = match json.parse(text) {
  Ok(json.Float(x)) => Some(x)
  Ok(json.Array(xs)) => match xs.get(0) {
    Some(json.Float(x)) => Some(x)
    _ => None
  }
  _ => None
}

// By itself, before the end of the text, and before more of it (the steps
// look at eight bytes, which must be there).
fn same(t: String) -> Bool {
  let want = t.to_float()
  want.is_some() && number_of(t) == want && number_of("[" + t + "]") == want && number_of("[" + t + ",        1]") == want
}

test "numbers of every length" {
  var s = 42
  var wrong = ""
  for whole in 1..12 {
    for part in 1..22 {
      for zeros in 0..5 {
        for _ in 0..3 {
          s = draw(s)
          let left = if s % 3 == 0 { "0" } else { digits(s, whole) }
          let t = (if s % 2 == 0 { "-" } else { "" }) + left + "." + "0".repeat(zeros) + digits(s + 1, part)
          if wrong == "" && !same(t) {
            wrong = t
          }
        }
      }
    }
  }
  assert_eq(wrong, "")
}

test "a byte that is no digit" {
  var taken = ""
  for at in 0..16 {
    for bad in ["/", ":", "a", "@", "!", "é"] {
      let d = digits(at + 9, 16)
      let t = "[1." + d.substring(0, at) + bad + d.substring(at, 16) + ",        1]"
      if taken == "" && json.parse(t).is_ok() {
        taken = t
      }
    }
  }
  assert_eq(taken, "")
}
"#;

#[test]
fn digits_read_several_at_a_time_are_those_read_one_by_one() {
    let results = tests(PROGRAM);
    assert_eq!(results.len(), 2);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}
