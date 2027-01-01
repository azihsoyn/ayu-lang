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
    assert_eq!(results.len(), 5);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}
