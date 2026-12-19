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

test "an exponent after a short fraction, and the sign of zero" {
  var wrong = ""
  for part in 1..10 {
    for e in ["e3", "E3", "e+2", "e-2", "e0"] {
      for sign in ["", "-"] {
        let t = sign + "12." + digits(part, part) + e
        if wrong == "" && !same(t) {
          wrong = t
        }
      }
    }
    // (1 divided by it tells -0.0 from 0.0, which are equal.)
    let zero = "0." + "0".repeat(part)
    assert_eq(number_of("[-${zero},        1]").map(fn(x: Float) -> Bool { 1.0 / x < 0.0 }), Some(true))
    assert_eq(number_of("[${zero},        1]").map(fn(x: Float) -> Bool { 1.0 / x > 0.0 }), Some(true))
    assert(json.parse("[0.${digits(part, part)}e,        1]").is_err())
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
    assert_eq!(results.len(), 3);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}

/// A number of up to 15 digits with up to 22 after its point is one division
/// by a power of ten from a table. `to_float` looks up the same powers, so
/// here each is compared with what Rust reads, as its 17 digits, on both
/// sides of both limits.
#[test]
fn every_power_of_ten_divides_to_the_nearest_float() {
    let mut texts = Vec::new();
    for places in 1..=24usize {
        for digits in [
            "1",
            "3",
            "45714",
            "99999999999999",
            "123456789012345",
            "999999999999999",
            "1234567890123456",
            "9007199254740993",
        ] {
            let padded = format!("{digits:0>width$}", width = places + 1);
            let (whole, part) = padded.split_at(padded.len() - places);
            texts.push(format!("{whole}.{part}"));
            texts.push(format!("-{whole}.{part}"));
        }
    }
    let rows: Vec<String> = texts
        .iter()
        .map(|t| format!("(\"{t}\", {:?})", t.parse::<f64>().unwrap()))
        .collect();
    let program = format!(
        r#"
import "std/json"

test "as Rust reads them" {{
  var wrong = ""
  for row in [{}] {{
    let read = match json.parse("[" + row.0 + ",        1]") {{
      Ok(json.Array(xs)) => match xs.get(0) {{
        Some(json.Float(x)) => Some(x)
        _ => None
      }}
      _ => None
    }}
    if wrong == "" && read != Some(row.1) {{
      wrong = row.0
    }}
  }}
  assert_eq(wrong, "")
}}
"#,
        rows.join(", ")
    );
    let results = tests(&program);
    assert_eq!(results.len(), 1);
    assert!(results[0].failure.is_none(), "{:?}", results[0].failure);
}
