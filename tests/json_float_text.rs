//! `std/json` writes most Floats without a text of their own: 15 digits as
//! a whole number, kept where one multiplication or division by a power of
//! ten gives the Float back. What a writer of that kind gets wrong elsewhere
//! is a neighbour written for the Float (PHP's `json_encode` with
//! `precision = 14` wrote `0.1 + 0.2` as `0.3`), a digit lost where the
//! rounding carries into a new place (`9.999...e22`), and the point or the
//! zeros put one place off. So what is written is read back, and compared
//! with the digits it was made from, on both sides of each limit.

mod common;
use common::*;

const PROGRAM: &str = r#"
import "std/json"

fn draw(s: Int) -> Int = (s * 1103515245 + 12345) % 2147483648

// `n` digits, the first and the last not 0.
fn digits(seed: Int, n: Int) -> String {
  var s = seed
  var out = ""
  for i in 0..n {
    s = draw(s)
    let d = s / 65536 % 10
    out = out + "${if (i == 0 || i == n - 1) && d == 0 { 7 } else { d }}"
  }
  out
}

fn written(text: String) -> String = match text.to_float() {
  Some(x) => json.write(json.Float(x))
  None => "not a Float: ${text}"
}

// The digits of a written Float, from its first that is not 0 to its last
// that is not 0, and no point.
fn bare(text: String) -> String {
  let b = text.to_bytes()
  var out = Bytes.new()
  var i = 0
  while i < b.len() && b.at(i) != 101 {
    let c = b.at(i)
    if 48 <= c && c <= 57 && (c != 48 || !out.is_empty()) {
      out = out.push(c)
    }
    i += 1
  }
  var n = out.len()
  while n > 0 && out.at(n - 1) == 48 {
    n -= 1
  }
  out.subbytes(0, n).decode_utf8().unwrap_or("")
}

test "a Float is written as itself, not as a neighbour" {
  assert_eq(json.write(json.Float(0.1 + 0.2)), "0.30000000000000004")
  assert_eq(json.write(json.Float(0.1)), "0.1")
  assert_eq(json.write(json.Float(1.0 / 3.0)), "0.3333333333333333")
  assert_eq(json.write(json.Float(2.0 / 3.0)), "0.6666666666666666")
  assert_eq(json.write(json.Float(4.35)), "4.35")
  assert_eq(written("-65.613616999999977"), "-65.61361699999998")
  assert_eq(written("9007199254740993"), "9.007199254740992e15")
  assert_eq(written("1.7976931348623157e308"), "1.7976931348623157e308")
  assert_eq(written("2.2250738585072014e-308"), "2.2250738585072014e-308")
}

test "the point and the exponent are where they were" {
  assert_eq(written("1.0"), "1.0")
  assert_eq(written("-1.0"), "-1.0")
  assert_eq(written("100.0"), "100.0")
  assert_eq(written("123456789012345.0"), "123456789012345.0")
  assert_eq(written("999999999999999.0"), "999999999999999.0")
  assert_eq(written("1e15"), "1.0e15")
  assert_eq(written("1e16"), "1.0e16")
  assert_eq(written("1e21"), "1.0e21")
  assert_eq(written("1e22"), "1.0e22")
  assert_eq(written("1e23"), "1.0e23")
  assert_eq(written("9.999999999999999e22"), "1.0e23")
  assert_eq(written("1.2345678901234568e17"), "1.2345678901234568e17")
  assert_eq(written("0.5"), "0.5")
  assert_eq(written("0.00001"), "0.00001")
  assert_eq(written("0.000012345"), "0.000012345")
  assert_eq(written("0.000001"), "1.0e-6")
  assert_eq(written("0.0000001"), "1.0e-7")
  assert_eq(written("0.00000012345"), "1.2345e-7")
  assert_eq(written("0.000000099999"), "9.9999e-8")
  assert_eq(written("2.5e-300"), "2.5e-300")
  assert_eq(written("0.0"), "0.0")
  assert_eq(written("-0.0"), "-0.0")
}

test "up to 15 digits are written as they were read, at every place of the point" {
  var seed = 11
  for n in 1..16 {
    for e in -30..31 {
      seed = draw(seed)
      let d = digits(seed, n)
      let text = "${d}e${e}"
      let w = written(text)
      assert_eq(bare(w), d)
      assert_eq(w.to_float(), text.to_float())
      assert_eq(written("-${text}"), "-${w}")
    }
  }
}

test "16 and 17 digits are read back as the same Float" {
  var seed = 5
  for n in 16..18 {
    for e in -40..41 {
      for _ in 0..8 {
        seed = draw(seed)
        let text = "${digits(seed, n)}e${e}"
        let w = written(text)
        assert_eq(w.to_float(), text.to_float())
        assert(bare(w).len() <= 17)
      }
    }
  }
}

test "16 digits are kept where they are the Float, and 17 written where they are not" {
  // Each is one step of a Float from the one before: the 16 digits of the
  // first two read back, those of the third are its neighbour's.
  assert_eq(written("5.1"), "5.1")
  assert_eq(written("0.30000000000000004"), "0.30000000000000004")
  assert_eq(written("0.1000000000000000055511151231257827"), "0.1")
  assert_eq(written("8.41"), "8.41")
  assert_eq(written("1.2345678901234567"), "1.2345678901234567")
  assert_eq(written("9.999999999999998"), "9.999999999999998")
  assert_eq(written("9.9999999999999982"), "9.999999999999998")
  assert_eq(written("0.9999999999999999"), "0.9999999999999999")
  assert_eq(written("0.99999999999999989"), "0.9999999999999999")
  assert_eq(written("123456789.12345678"), "123456789.12345678")
  assert_eq(written("-179.99999999999997"), "-179.99999999999997")
  assert_eq(written("9007199254740991.0"), "9.007199254740991e15")
  assert_eq(written("4503599627370497.5"), "4.503599627370498e15")
  assert_eq(written("1.0000000000000002"), "1.0000000000000002")
  assert_eq(written("0.000012345678901234567"), "0.000012345678901234568")
}

test "a Float beside a power of two is written as itself" {
  // Below a power of two the Floats are half as far apart, so a text that
  // is near enough above it is not near enough below.
  var p = 1.0
  for _ in 0..40 {
    p = p * 2.0
    for x in [p, p * (1.0 + 2.220446049250313e-16), p * (1.0 - 1.1102230246251565e-16), 1.0 / p, (1.0 + 2.220446049250313e-16) / p] {
      let w = json.write(json.Float(x))
      assert_eq(w.to_float(), Some(x))
    }
  }
}

test "a Float in an array and in a struct is written the same" {
  assert_eq(json.write(json.Array([json.Float(0.212), json.Float(-1.5e-9), json.Float(1.0e300)])), "[0.212,-1.5e-9,1.0e300]")
  let x: Float = 6.02214076e23
  assert_eq(json.write(x), "6.02214076e23")
  let nan: Float = 0.0 / 0.0
  assert_eq(json.write(nan), "null")
  assert_eq(json.write(json.Float(1.0 / 0.0)), "null")
}
"#;

#[test]
fn a_float_is_written_with_the_digits_that_read_back_as_it() {
    let results = tests(PROGRAM);
    assert_eq!(results.len(), 7);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}
