//! An object's names are taken from an object read before it where they are
//! the same (the item before it in an array, the same field of the object
//! before). What is read must not depend on that. So each object is read
//! alone, and again after each of the others: as the next item of an array,
//! and inside a field and an array of a field; both must be the same value,
//! or both must fail. Other readers that remember an object's shape are known
//! for missing a name that comes twice, or for giving a value to the wrong
//! name once a field is left out.

mod common;
use common::*;

const PROGRAM: &str = r#"
import "std/json"

// `n` fields named by `name`, with one left out, one put twice, and two
// changed over, where those are among them.
fn object(n: Int, out: Int, twice: Int, swap: Int) -> String {
  var order: Array[Int] = []
  for i in 0..n {
    if i != out {
      order = order.push(i)
    }
    if i == twice {
      order = order.push(0)
    }
  }
  if 0 <= swap && swap + 1 < order.len() {
    let a = order.at(swap)
    let b = order.at(swap + 1)
    order = order.set(swap, b).set(swap + 1, a)
  }
  let parts = order.map(fn(i: Int) -> String { "\"name${i}\":${i}" })
  "{" + parts.join(",") + "}"
}

fn objects() -> Array[String] {
  var all: Array[String] = ["{}", "{\"a\":1}", "{\"a\":1,\"a\":2}", "{\"a\":{\"b\":1},\"c\":[{\"d\":1}]}", "{\"a\":{\"b\":1,\"b\":1}}", "{ \"a\" : 1 , \"b\" : 2 }", "{\"b\":2,\"a\":1}", "{\"a\\\"b\":1}", "{\"a\"b\":1}", "{\"a\\nb\":1}", "{\"a\nb\":1}", "{\"\\u0061\":1}", "{\"\\u0061\":1,\"a\":2}", "{\"a\":1,\"\\u0061\":2}", "{\"é\":1,\"鮎\":2}", "{\"é\":1}", "{\"\":1}", "{\"\":1,\"\":2}", "{\"a\" 1}", "{\"a\":1,}", "{\"a\":1", "{\"a", "{\"a\""]
  for n in [2, 8, 9, 10, 130] {
    all = all.push(object(n, -1, -1, -1))
    for i in [0, 1, n - 2, n - 1] {
      all = all.push(object(n, i, -1, -1)).push(object(n, -1, i, -1)).push(object(n, -1, -1, i))
    }
  }
  all
}

// The last of the values in `text`, found by `last`.
fn read_by(text: String, last: fn(json.Value) -> Option[json.Value]) -> Option[json.Value] = match json.parse(text) {
  Ok(v) => last(v)
  Err(_) => None
}

fn item(v: json.Value) -> Option[json.Value] = match v {
  json.Array(xs) => if xs.len() == 2 { Some(xs.at(1)) } else { None }
  _ => None
}

fn held(v: json.Value) -> Option[json.Value] = match v {
  json.Object(fields) => if fields.len() == 1 { Some(fields.at(0).1) } else { None }
  _ => None
}

fn first(v: json.Value) -> Option[json.Value] = match v {
  json.Array(xs) => if xs.len() == 1 { Some(xs.at(0)) } else { None }
  _ => None
}

test "an object is read the same after any other" {
  var fine = 0
  var refused = 0
  for before in objects() {
    if json.parse(before).is_ok() {
      for text in objects() {
        let alone = read_by(text, fn(v: json.Value) -> Option[json.Value] { Some(v) })
        if alone.is_some() { fine = fine + 1 } else { refused = refused + 1 }
        assert_eq(read_by("[${before},${text}]", item), alone)
        assert_eq(read_by("[{\"f\":${before}},{\"f\":${text}}]", fn(v: json.Value) -> Option[json.Value] { held(item(v)?) }), alone)
        assert_eq(read_by("[{\"f\":[${before}]},{\"f\":[${text}]}]", fn(v: json.Value) -> Option[json.Value] { first(held(item(v)?)?) }), alone)
      }
    }
  }
  assert(fine > 1000 && refused > 500)
}

test "a name that comes twice is refused, alone and after any other" {
  var twice = ["{\"a\":1,\"a\":2}", "{\"a\":{\"b\":1,\"b\":1}}", "{\"\\u0061\":1,\"a\":2}", "{\"a\":1,\"\\u0061\":2}", "{\"\":1,\"\":2}"]
  for n in [2, 8, 9, 10, 130] {
    for i in [0, 1, n - 2, n - 1] {
      twice = twice.push(object(n, -1, i, -1))
    }
  }
  for text in twice {
    assert(json.parse(text).is_err())
    for before in objects() {
      assert(json.parse("[${before},${text}]").is_err())
    }
  }
}

test "an object after things that are not objects" {
  for before in ["1", "null", "\"a\"", "[]", "[1]", "[{\"a\":1}]", "{\"a\":[1]}"] {
    for text in ["{\"a\":{\"a\":1}}", "{\"a\":[{\"a\":1},2,{\"b\":1}]}", "[{\"a\":1},[],{\"a\":1}]"] {
      assert_eq(read_by("[${before},${text}]", item), read_by(text, fn(v: json.Value) -> Option[json.Value] { Some(v) }))
    }
  }
}
"#;

#[test]
fn names_taken_from_the_object_before_change_nothing() {
    let results = tests(PROGRAM);
    assert_eq!(results.len(), 3);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}

const PLACES: &str = r#"
import "std/json"

fn of_byte(c: Int) -> String = "".to_bytes().push(c).decode_utf8().unwrap_or("?")

// The second object's only name, where the text is read.
fn second(text: String) -> Option[String] = match json.parse(text) {
  Ok(json.Array(xs)) => match xs.get(1) {
    Some(json.Object(fields)) => Some(fields.at(0).0)
    _ => None
  }
  _ => None
}

fn pair(first: String, then: String) -> String = "[{\"${first}\":1},{\"${then}\":2}]"

// A name with a byte that must be escaped, at each place of names of each
// length. Written as it is after one that was escaped, it has the same bytes
// as the name read before, and is not that name all the same: it is refused,
// or, where a backslash and the letter after it are an escape, another name.
test "a byte that must be escaped is seen at each place of a known name" {
  let letters = "abcdefghijklmnopqrstuvwxyz"
  for n in 1..26 {
    for at in 0..n {
      let before = letters.substring(0, at)
      let after = letters.substring(at + 1, n)
      for (c, escape) in [(34, "\\u0022"), (92, "\\u005c"), (0, "\\u0000"), (10, "\\u000a"), (31, "\\u001f")] {
        let name = before + of_byte(c) + after
        let written = before + escape + after
        assert(second(pair(written, name)) != Some(name))
        assert_eq(second(pair(written, written)), Some(name))
      }
      // The bytes next to those, and others that are no letters.
      for c in [32, 33, 35, 91, 93, 127] {
        let name = before + of_byte(c) + after
        assert_eq(second(pair(name, name)), Some(name))
        assert_eq(second(pair(letters.substring(0, n), name)), Some(name))
      }
      let name = before + "é" + after
      assert_eq(second(pair(name, name)), Some(name))
    }
  }
}
"#;

#[test]
fn a_known_name_is_looked_through_for_what_must_be_escaped() {
    let results = tests(PLACES);
    assert_eq!(results.len(), 1);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}
