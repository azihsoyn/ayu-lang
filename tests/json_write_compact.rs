//! A struct that derives `Json` is written without spaces by the text between
//! its values, which the derive knows (`{"id":`, `,"name":`, `}`), with no
//! test for a comma. That text is what writing its `Value` gives, byte for
//! byte, whatever the values hold. That covers text that needs escapes (the
//! quote, the backslash, a control character: the injection that a writer
//! pasting strings is known for), an empty struct value, nesting, arrays of
//! them, a key renamed or needing an escape, and a field left out when null,
//! the last two written the general way. The text also reads back as the
//! same value. A whole number, whose digits are written 8 at a time, is
//! written as its text.

mod common;
use common::*;

const PROGRAM: &str = r#"
import "std/json"

struct Inner derives Json, Eq {
  a: Int
  b: String
}

struct Order derives Json, Eq {
  id: Int
  customer: String
  inner: Inner
  tags: Array[String]
  note: Option[String]
  ratio: Float
  ok: Bool
}

@json(names: "camelCase")
struct Renamed derives Json, Eq {
  first_name: String
  inner_list: Array[Inner]
}

struct Escaped derives Json, Eq {
  @json(name: "a\"b")
  quoted: Int
  plain: Int
}

struct Omitting derives Json, Eq {
  @json(omit_none)
  gone: Option[Int]
  kept: Int
}

fn same[T: json.ToJson + json.FromJson + Eq + PIIFree](x: T) -> Bool {
  let text = json.write(x)
  let back: Result[T, json.Error] = json.read(text)
  text == json.write(x.to_json()) && match back {
    Ok(y) => y == x
    Err(_) => false
  }
}

test "the text between the values is the Value's" {
  let hard = "q\" b\\ n\n t\t c\u{1} é 🐟"
  let inner = Inner { a: -9223372036854775807, b: hard }
  assert(same(Inner { a: 0, b: "" }))
  assert(same(inner))
  assert(same(Order { id: 1, customer: hard, inner: inner, tags: [hard, ""], note: Some(hard), ratio: 0.1, ok: true }))
  assert(same(Order { id: -1, customer: "", inner: inner, tags: [], note: None, ratio: -2.5, ok: false }))
  assert(same([Inner { a: 1, b: "x" }, Inner { a: 2, b: "y" }]))
  assert(same(Renamed { first_name: hard, inner_list: [inner, inner] }))
  assert(same(Escaped { quoted: 1, plain: 2 }))
  assert(same(Omitting { gone: None, kept: 3 }))
  assert(same(Omitting { gone: Some(4), kept: 3 }))
}

test "what it writes" {
  assert_eq(json.write(Inner { a: 1, b: "\"" }), "{\"a\":1,\"b\":\"\\\"\"}")
  assert_eq(json.write(Escaped { quoted: 1, plain: 2 }), "{\"a\\\"b\":1,\"plain\":2}")
  assert_eq(json.write(Omitting { gone: None, kept: 3 }), "{\"kept\":3}")
  assert_eq(json.pretty(Inner { a: 1, b: "x" }), "{\n  \"a\": 1,\n  \"b\": \"x\"\n}")
}
"#;

#[test]
fn a_struct_written_without_spaces_is_its_value_written() {
    let results = tests(PROGRAM);
    assert_eq!(results.len(), 2);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}

const INTS: &str = r#"
import "std/json"

fn wrong(n: Int) -> Int = if json.write(n) == "${n}" && json.write([n, n]) == "[${n},${n}]" { 0 } else { 1 }

test "around every power of ten, of both signs" {
  var bad = 0
  var p = 1
  for _ in 0..19 {
    for d in -12..13 {
      for k in 1..10 {
        let n = p.wrapping_mul(k).wrapping_add(d)
        bad = bad + wrong(n) + wrong(n.wrapping_neg())
      }
    }
    p = p.wrapping_mul(10)
  }
  assert_eq(bad, 0)
}

test "every number of up to four digits, and zeros inside" {
  var bad = 0
  for n in -10000..10001 {
    bad = bad + wrong(n) + wrong(n.wrapping_mul(10000)) + wrong(n.wrapping_mul(100000000)) + wrong(n.wrapping_mul(100000000).wrapping_add(7))
  }
  assert_eq(bad, 0)
}

test "the least and the greatest" {
  assert_eq(json.write(-9223372036854775807 - 1), "-9223372036854775808")
  assert_eq(json.write(9223372036854775807), "9223372036854775807")
  assert_eq(json.write([0, -0, 1, -1]), "[0,0,1,-1]")
}
"#;

#[test]
fn a_whole_number_is_written_as_its_text() {
    let results = tests(INTS);
    assert_eq!(results.len(), 3);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}
