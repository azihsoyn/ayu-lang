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

/// The same for a type that derives `Json`: a name it does not have is passed
/// over without being made into text, and compared with those passed over
/// before it, up to 64 of them; past that, `parse` reads the object. A name
/// written with an escape is compared as text there too.
const READ: &str = r#"
import "std/json"

struct One derives Json {
  a: Int
}

fn plain(i: Int) -> String = "key${i}"

fn colliding(i: Int) -> String = "a${i / 1000 % 10}${i / 100 % 10}m${i / 10 % 10}${i % 10}z"

// `n` names, then the one at `again` once more unless it is -1, then `a`.
fn object(n: Int, again: Int, name: fn(Int) -> String) -> String {
  var out = "{"
  for i in 0..n {
    out = out + "\"${name(i)}\":[${i}],"
  }
  if again >= 0 {
    out = out + "\"${name(again)}\":0,"
  }
  out + "\"a\":${n}}"
}

fn read_one(n: Int, again: Int, name: fn(Int) -> String) -> Result[One, json.Error] = json.read(object(n, again, name))

fn whole(n: Int, name: fn(Int) -> String) -> Bool = match read_one(n, -1, name) {
  Ok(o) => o.a == n
  Err(_) => false
}

fn refused(n: Int, again: Int, name: fn(Int) -> String) -> Bool = match read_one(n, again, name) {
  Ok(_) => false
  Err(e) => "${e}".contains("the field \"${name(again)}\" is in this object twice")
}

fn sizes() -> Array[Int] = [1, 2, 7, 8, 9, 31, 32, 33, 63, 64, 65, 66, 127, 128, 129, 258]

fn all_sizes(name: fn(Int) -> String) -> Bool {
  var ok = true
  for n in sizes() {
    ok = ok && whole(n, name) && refused(n, 0, name) && refused(n, n / 2, name) && refused(n, n - 1, name)
  }
  ok
}

test "names a type does not have, spread or colliding" {
  assert(all_sizes(plain))
  assert(all_sizes(colliding))
}

test "names of one length that differ in a byte, and escapes" {
  for (text, want) in [("{\"ab\":1,\"ba\":2,\"a\":6}", "6"), ("{\"\\u0078\":1,\"a\":4}", "4"), ("{\"x\":1,\"\\u0078\":2,\"a\":5}", "twice"), ("{\"\\u0078\":1,\"x\":2,\"a\":5}", "twice"), ("{\"\":1,\"\":2,\"a\":1}", "twice"), ("{\"\":1,\"b\":2,\"a\":3}", "3")] {
    let r: Result[One, json.Error] = json.read(text)
    let got = match r {
      Ok(o) => "${o.a}"
      Err(e) => if "${e}".contains("is in this object twice") { "twice" } else { "${e}" }
    }
    assert_eq(got, want)
  }
}
"#;

#[test]
fn a_name_twice_is_refused_by_a_derived_read() {
    let results = tests(READ);
    assert_eq!(results.len(), 2);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}

/// Reading an object of many names the type does not have takes time in
/// proportion to them, not to their square: one comparison with each name
/// before it would make a text of 100,000 names take minutes.
const MANY: &str = r#"
import "std/json"

struct One derives Json {
  a: Int
}

pub fn many(n: Int) -> Int {
  var out = "{"
  for i in 0..n {
    out = out + "\"k${i}\":${i},"
  }
  let r: Result[One, json.Error] = json.read(out + "\"a\":1}")
  match r {
    Ok(o) => o.a
    Err(_) => -1
  }
}
"#;

#[test]
fn many_names_a_type_does_not_have_take_linear_time() {
    let wasm = ayu::compile(MANY).expect("compiles");
    let (a, b) = (work(&wasm, "many", 2000), work(&wasm, "many", 8000));
    assert!(b < a * 6, "2000 names: {a} instructions, 8000: {b}");
}

/// `json.read` refuses a name twice as `parse` does, where it passes over
/// fields its type does not have: among a struct's own unknown fields, read
/// from text (by stage 1's places) and from bytes, and inside a skipped
/// object read from bytes. (Inside a skipped object, `read` of a `String`
/// takes it for now: tests/json_skipped_field.rs.) Each keeps a filter of bits that only says where to compare, so the
/// sizes are those around its words.
const SKIPPED: &str = r#"
import "std/json"

struct Kept derives Json {
  a: Int
}

fn plain(i: Int) -> String = "key${i}"

fn colliding(i: Int) -> String = "a${i / 1000 % 10}${i / 100 % 10}m${i / 10 % 10}${i % 10}z"

fn fields(n: Int, again: Int, name: fn(Int) -> String) -> String {
  var out = ""
  var i = 0
  while i < n {
    out = out + (if i > 0 { "," } else { "" }) + "\"${name(i)}\":${i}"
    i = i + 1
  }
  if again >= 0 {
    out = out + ",\"${name(again)}\":0"
  }
  out
}

fn reads(text: String) -> Bool {
  let s: Result[Kept, json.Error] = json.read(text)
  let b: Result[Kept, json.Error] = json.read_bytes(text.to_bytes())
  assert(s.is_ok() == b.is_ok())
  s.is_ok()
}

fn reads_bytes(text: String) -> Bool {
  let b: Result[Kept, json.Error] = json.read_bytes(text.to_bytes())
  let s: Result[Kept, json.Error] = json.read(text)
  assert(s.is_ok() || !b.is_ok())
  b.is_ok()
}

fn own(n: Int, again: Int, name: fn(Int) -> String) -> String = "{\"a\":1," + fields(n, again, name) + "}"

fn inside(n: Int, again: Int, name: fn(Int) -> String) -> String = "{\"a\":1,\"x\":{" + fields(n, again, name) + "}}"

fn sizes() -> Array[Int] = [1, 2, 7, 8, 9, 31, 32, 33, 62, 63, 64, 65, 127, 128, 129, 255, 256, 257]

fn all_sizes(name: fn(Int) -> String) -> Bool {
  var ok = true
  for n in sizes() {
    for at in [0, n / 2, n - 1] {
      ok = ok && !reads(own(n, at, name)) && !reads_bytes(inside(n, at, name))
    }
    ok = ok && reads(own(n, -1, name)) && reads_bytes(inside(n, -1, name))
  }
  ok
}

test "read: names that spread over the bits" {
  assert(all_sizes(plain))
}

test "read: names that collide in them" {
  assert(all_sizes(colliding))
}
"#;

#[test]
fn read_refuses_a_name_twice_in_fields_it_passes_over() {
    let results = tests(SKIPPED);
    assert_eq!(results.len(), 2);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}
