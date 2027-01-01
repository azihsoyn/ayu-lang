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
/// sides of both limits. So are those with the 16 to 18 digits an `Int` has
/// room for, and with one more.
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
            // (Eighteen digits are all an `Int` has room for. The zeros
            // before them are not counted, however many there are.)
            "11574074074074073",
            "999999999999999999",
            "1234567890123456789",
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

/// A whole number read as an `Int` (`json.read`, a field of a type that
/// derives `Json`) is read from one word, where `json.parse` goes digit by
/// digit: both give the same, and refuse the same.
#[test]
fn an_int_is_read_as_parse_reads_it() {
    let results = tests(
        r#"
import "std/json"

struct Held derives Json { n: Int }

fn parsed(t: String) -> Option[Int] = match json.parse(t) {
  Ok(json.Int(n)) => Some(n)
  _ => None
}

fn held(t: String) -> Option[Int] {
  let r: Result[Held, json.Error] = json.read(t)
  match r {
    Ok(h) => Some(h.n)
    Err(_) => None
  }
}

fn first(t: String) -> Option[Int] {
  let r: Result[Array[Int], json.Error] = json.read(t)
  match r {
    Ok(xs) => xs.get(0)
    Err(_) => None
  }
}

// Near the end of the text, where there is no room for a word, and with
// enough after it.
fn same(t: String) -> Bool {
  let want = parsed(t)
  first("[" + t + "]") == want && first("[" + t + ",        1]") == want && held("{\"n\":" + t + "}") == want && held("{\"n\":" + t + "          }") == want
}

test "every length" {
  let nines = "9999999999999999999999"
  let mixed = "1234567890123456789012"
  let round = "1000000000000000000000"
  var wrong = ""
  for n in 1..23 {
    for of in [nines, mixed, round] {
      for t in [of.substring(0, n), "-" + of.substring(0, n)] {
        if n < 19 && parsed(t) != t.to_int() {
          wrong = wrong + " " + t
        }
        if !same(t) {
          wrong = wrong + " " + t
        }
      }
    }
  }
  assert_eq(wrong, "")
}

// `json.parse` looks at eight bytes of a whole number where they are there:
// with enough after it, and with one byte too few.
test "parse reads the same with room for a word and without" {
  var wrong = ""
  for n in 1..23 {
    for of in ["9999999999999999999999", "1234567890123456789012", "1000000000000000000000", "0123456789012345678901"] {
      for sign in ["", "-"] {
        for end in ["", ".5", "e2", "E2", ".", "e", "/", ":", "x", "-", "é"] {
          let t = sign + of.substring(0, n) + end
          let want = json.parse(t).ok()
          for after in 0..10 {
            let got = match json.parse("[" + t + " ".repeat(after) + "]") {
              Ok(json.Array(xs)) => xs.get(0)
              _ => None
            }
            if got != want {
              wrong = wrong + " " + t
            }
          }
          if end == "" && n < 19 && (n == 1 || !of.starts_with("0")) && want != t.to_int().map(fn(x: Int) -> json.Value { json.Int(x) }) {
            wrong = wrong + " " + t
          }
        }
      }
    }
  }
  assert_eq(wrong, "")
}

test "what is not a whole number, or not a number" {
  var wrong = ""
  for t in ["0", "-0", "00", "-00", "01", "-01", "0000001", "1e2", "1E2", "12e0", "123456e1", "1.0", "1.5", "0.0", "1234567.0", "-", "--1", "+1", "1-", "1_0", "1 2", "", "1e", "1.", ".5", "9223372036854775807", "9223372036854775808", "-9223372036854775808", "-9223372036854775809"] {
    if !same(t) {
      wrong = wrong + " " + t
    }
  }
  assert_eq(wrong, "")
  assert_eq(first("[01]"), None)
  assert_eq(first("[01,        1]"), None)
  assert_eq(first("[1.5,        1]"), None)
}

// The reader itself, not what `json.read` makes of it: a number with a point
// or an exponent is not its first digits.
test "an Int does not end at a point or an exponent" {
  for t in ["1.5", "12.0", "1e2", "1E2", "1234567e1", "1234567.5"] {
    for after in ["", ",", "          "] {
      assert_eq(Int.read_json((t + after).to_bytes(), 0, 0).is_none(), true)
    }
  }
  let read = Int.read_json("1234567          ".to_bytes(), 0, 0)
  assert_eq(read.map(fn(g: json.Got[Int]) -> (Int, Int) { (g.value, g.next) }), Some((1234567, 7)))
}

// `/` and `:` are the bytes next to the digits.
test "a byte that is no digit, at each place" {
  var wrong = ""
  for n in 1..10 {
    for at in 0..n {
      for c in ["/", ":", "x", " ", "\u{0}", "é"] {
        let t = "123456789".substring(0, at) + c + "123456789".substring(at + 1, n)
        if !same(t) {
          wrong = wrong + " " + t
        }
      }
    }
  }
  assert_eq(wrong, "")
}
"#,
    );
    assert_eq!(results.len(), 5);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}

/// One digit is told from the byte after it, without the loop that reads
/// more. A reader with such a path gets wrong what that byte makes of it: a
/// digit after a first 0, a point or an exponent with nothing behind it, or
/// the end of the text. So each digit is put before each ASCII byte.
#[test]
fn one_digit_is_told_by_the_byte_after_it() {
    let results = tests(
        r#"
import "std/json"

fn of_byte(c: Int) -> String = "".to_bytes().push(c).decode_utf8().unwrap_or("?")

fn items(text: String) -> Option[Array[json.Value]] = match json.parse(text) {
  Ok(json.Array(xs)) => Some(xs)
  _ => None
}

fn whole(negative: Bool, n: Int) -> json.Value = json.Int(if negative { -n } else { n })

fn float(text: String) -> Option[Array[json.Value]] = match text.to_float() {
  Some(x) => Some([json.Float(x)])
  None => None
}

// What `[` `d` `c` `]` holds.
fn at_the_end(negative: Bool, d: Int, c: Int) -> Option[Array[json.Value]] =
  if c == 9 || c == 10 || c == 13 || c == 32 {
    Some([whole(negative, d)])
  } else if 48 <= c && c <= 57 && d != 0 {
    Some([whole(negative, d * 10 + c - 48)])
  } else {
    None
  }

// What `[` `d` `c` `5` `]` holds.
fn before_a_five(negative: Bool, d: Int, c: Int, text: String) -> Option[Array[json.Value]] =
  if c == 44 {
    Some([whole(negative, d), json.Int(5)])
  } else if c == 46 || c == 69 || c == 101 {
    float(text)
  } else if 48 <= c && c <= 57 && d != 0 {
    Some([whole(negative, d * 100 + (c - 48) * 10 + 5)])
  } else {
    None
  }

test "each digit before each byte" {
  var wrong = ""
  for negative in [false, true] {
    for d in 0..10 {
      for c in 0..128 {
        let t = (if negative { "-" } else { "" }) + "${d}" + of_byte(c)
        // (With and without eight bytes after the number.)
        for room in ["", "          "] {
          if wrong == "" && items("[" + t + "]" + room) != at_the_end(negative, d, c) {
            wrong = "${t} (byte ${c}) at the end"
          }
          if wrong == "" && items("[" + t + "5]" + room) != before_a_five(negative, d, c, t + "5") {
            wrong = "${t}5 (byte ${c})"
          }
        }
      }
    }
  }
  assert_eq(wrong, "")
}

test "one digit is the whole text, or the text is cut off after it" {
  for d in 0..10 {
    assert_eq(json.parse("${d}").ok(), Some(json.Int(d)))
    assert_eq(json.parse("-${d}").ok(), Some(json.Int(0 - d)))
    for end in [".", "e", "E", "e+", "e-", "-"] {
      assert(json.parse("${d}" + end).is_err())
      assert(json.parse("-${d}" + end).is_err())
    }
    assert(json.parse("[${d}").is_err())
  }
  assert(json.parse("-").is_err())
  assert(json.parse("[-]").is_err())
}
"#,
    );
    assert_eq!(results.len(), 2);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}

#[test]
fn a_numeric_field_can_end_in_another_kind_of_value() {
    let cases = tests(
        r#"
import "std/json"

test "numeric field arrays agree with the general reader" {
  for rest in ["]", ",1.5,-0.0]", ",null,true]", ",[1,2],{\"x\":3}]", ",2e-4]"] {
    let suffix = "-1" + rest + ",\"other\":[0,2,3]}"
    let direct = "{\"a\":[" + suffix
    let spaced = "{\"a\":[ " + suffix
    assert(json.parse(direct).is_ok())
    assert(json.parse(direct) == json.parse(spaced))
    assert(json.parse_bytes(direct.to_bytes()) == json.parse(spaced))
  }
  for bad in ["-", "01", "1,", "1e", "2 3", "3,4,"] {
    assert(json.parse("{\"a\":[" + bad + "],\"other\":true}").is_err())
  }
}
"#,
    );
    assert_eq!(cases.len(), 1);
    assert!(cases[0].failure.is_none(), "{:?}", cases[0].failure);
}

/// A comma belongs to the number loop only after a whole token. Check
/// that the first item handed back to the ordinary reader is not lost.
#[test]
fn short_numbers_in_arrays_stop_at_the_right_separator() {
    let cases = tests(
        r#"
import "std/json"

test "mixed tails, whitespace, signed zero and the eight-digit boundary" {
  for tail in ["9.12345678", "12345678", "1.2e-10", "0E+4", "12.5", "[3,4]", "{\"k\":false}", "\"text\"", "null", " true"] {
    let s = "[0,-1,9999999,-9.1234567,-0.0," + tail + ",5,6]            "
    // A space before the first comma forces the first number through the general reader.
    let slow = "[0 ,-1,9999999,-9.1234567,-0.0," + tail + ",5,6]            "
    assert(json.parse(s).is_ok())
    assert(json.parse(s) == json.parse(slow))
    assert(json.parse_bytes(s.to_bytes()) == json.parse(slow))
    match json.parse(s) {
      Ok(json.Array(xs)) => match xs.at(4) {
        json.Float(x) => assert(1.0 / x < 0.0)
        _ => assert(false)
      }
      _ => assert(false)
    }
  }
}

test "short runs separated by long decimals and exponents" {
  let numbers = "1,2,3,1e2, -4,5,6,-65.613616999999977,7,8,9,0.12345678e2,10,11,12"
  let input = "[" + numbers + "]             "
  let expected = json.parse("[1 ,2 ,3 ,100.0 ,-4 ,5 ,6 ,-65.613616999999977 ,7 ,8 ,9 ,12.345678 ,10 ,11 ,12]")
  assert(expected.is_ok())
  assert(json.parse(input) == expected)
  assert(json.parse_bytes(input.to_bytes()) == expected)
  for bad in ["01", "0.", "1e", "2 3", "1.12345678E", "4.123456789012345/", "1,"] {
    assert(json.parse("[" + numbers + "," + bad + "]            ").is_err())
  }
}

test "invalid continuations after a numeric prefix" {
  for bad in ["01", "-00", "00.1", "1.", "-.5", "-", "+1", "2e", "1.0E+", "3/", "7.2:", "1 2", "", ",0"] {
    assert(json.parse("[1,2,-3.5," + bad + "]             ").is_err())
  }
  for cut in ["[1,2,", "[1,2,-", "[1,2,0.", "[1,2,3   ", "[1234567,0.1234567,"] {
    assert(json.parse(cut).is_err())
    assert(json.parse(cut + "            ").is_err())
  }
}
"#,
    );
    assert_eq!(cases.len(), 3);
    for case in cases {
        assert!(case.failure.is_none(), "{}: {:?}", case.name, case.failure);
    }
}
