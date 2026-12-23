//! An object that has one name twice is refused however many names it has
//! (programs disagree on which of the two is meant: CVE-2017-12635, where
//! CouchDB's two parsers each took another one). `std/json` looks among the
//! names one by one, then in a table of bytes, past 127 in one that grows, and
//! in a map where the names were chosen to collide in the table, so the sizes
//! here are those around each change.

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

fn sizes() -> Array[Int] = [1, 2, 7, 8, 9, 10, 15, 16, 17, 18, 31, 32, 33, 34, 63, 64, 65, 66, 126, 127, 128, 129, 130, 255, 256, 257, 258]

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

// The empty name, which has no first byte to compare.
fn empty_or_plain(i: Int) -> String = if i == 0 { "" } else { plain(i) }

test "the empty name" {
  assert(all_sizes(empty_or_plain))
}
"#;

#[test]
fn a_name_twice_is_refused_at_every_size_of_the_table() {
    let results = tests(PROGRAM);
    assert_eq!(results.len(), 3);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}

/// Objects whose names have one length, read 20 times over: names that differ
/// in one byte near their end, as dates and country codes do, and others whose
/// first byte tells them apart.
const ALIKE: &str = r#"
import "std/json"

fn two(n: Int) -> String = if n < 10 { "0${n}" } else { "${n}" }

fn letter(i: Int) -> String = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ".substring(i, i + 1)

fn codes(i: Int) -> String = letter(i / 26) + letter(i % 26)

fn codes_apart(i: Int) -> String = letter(i) + "x"

fn dates(i: Int) -> String = "2026-01-${two(i + 1)}"

fn dates_apart(i: Int) -> String = letter(i) + "026-01-01"

fn read_all(n: Int, name: fn(Int) -> String) -> Int {
  var text = "{"
  for i in 0..n {
    text = text + (if i > 0 { "," } else { "" }) + "\"${name(i)}\":0"
  }
  text = text + "}"
  var ok = 0
  for _ in 0..20 {
    match json.parse(text) {
      Ok(_) => ok = ok + 1
      Err(_) => {}
    }
  }
  assert(ok == 20)
  ok
}

pub fn read_codes(n: Int) -> Int = read_all(n, codes)
pub fn read_codes_apart(n: Int) -> Int = read_all(n, codes_apart)
pub fn read_dates(n: Int) -> Int = read_all(n, dates)
pub fn read_dates_apart(n: Int) -> Int = read_all(n, dates_apart)
"#;

/// Names alike but for a byte do not crowd the table: finding a place for one
/// costs about what it does for names with nothing in common.
#[test]
fn names_that_differ_in_one_byte_spread_over_the_table() {
    let wasm = ayu::compile(ALIKE).expect("compiles");
    for (alike, apart, n) in [
        ("read_codes", "read_codes_apart", 40),
        ("read_dates", "read_dates_apart", 31),
    ] {
        let (a, b) = (work(&wasm, alike, n), work(&wasm, apart, n));
        assert!(a * 100 < b * 115, "{alike}: {a} instructions, {apart}: {b}");
    }
}
