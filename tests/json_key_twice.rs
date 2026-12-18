//! An object that has one name twice is refused however many names it has
//! (programs disagree on which of the two is meant: CVE-2017-12635, where
//! CouchDB's two parsers each took another one). `std/json` looks among the
//! names one by one, then in a table that grows, and in a map where the names
//! were chosen to collide in the table, so the sizes here are those around
//! each change.

mod common;
use common::*;

const PROGRAM: &str = r#"
import "std/json"

fn plain(i: Int) -> String = "key${i}"

// One length, and one first, middle and last byte: one hash for all.
fn colliding(i: Int) -> String = "a${i / 1000 % 10}${i / 100 % 10}m${i / 10 % 10}${i % 10}z"

// `n` names, and then the one at `again` once more, unless it is -1.
fn object(n: Int, again: Int, name: fn(Int) -> String) -> String {
  var out = "{"
  var i = 0
  while i < n {
    out = out + (if i > 0 { "," } else { "" }) + "\"${name(i)}\":${i}"
    i = i + 1
  }
  if again >= 0 {
    out = out + ",\"${name(again)}\":0"
  }
  out + "}"
}

// Every field is there, in order, with its value.
fn whole(n: Int, name: fn(Int) -> String) -> Bool = match json.parse(object(n, -1, name)) {
  Ok(json.Object(fields)) => {
    var same = fields.len() == n
    var i = 0
    for f in fields {
      same = same && f.0 == name(i) && f.1 == json.Int(i)
      i = i + 1
    }
    same
  }
  _ => false
}

fn refused(n: Int, again: Int, name: fn(Int) -> String) -> Bool = match json.parse(object(n, again, name)) {
  Ok(_) => false
  Err(e) => "${e}".contains("the field \"${name(again)}\" is in this object twice")
}

fn sizes() -> Array[Int] = [1, 2, 7, 8, 9, 10, 15, 16, 17, 18, 31, 32, 33, 34, 63, 64, 65, 66, 255, 256, 257, 258]

fn all_sizes(name: fn(Int) -> String) -> Bool {
  var ok = true
  for n in sizes() {
    ok = ok && whole(n, name) && refused(n, 0, name) && refused(n, n / 2, name) && refused(n, n - 1, name)
  }
  ok
}

test "names that spread over the table" {
  assert(all_sizes(plain))
}

test "names that collide in it" {
  assert(all_sizes(colliding))
}
"#;

#[test]
fn a_name_twice_is_refused_at_every_size_of_the_table() {
    let results = tests(PROGRAM);
    assert_eq!(results.len(), 2);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}
