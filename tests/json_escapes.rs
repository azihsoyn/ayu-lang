//! A string with escapes is read in runs: what is between two escapes is
//! found 16 bytes at a time and copied at once. So every escape is put after
//! runs of every length around that, and what is read is compared with the
//! text it was written from. A run ends at a quote, a backslash, a control
//! character or the end, and each of those is told from the others there as
//! at the start of a string (readers that skip ahead are known for taking a
//! raw control character, or an escaped quote for the end).

mod common;
use common::*;

const PROGRAM: &str = r#"
import "std/json"

fn run(n: Int, unit: String) -> String {
  var out = ""
  var i = 0
  while i < n {
    out = out + unit
    i = i + 1
  }
  out
}

fn read_back(text: String) -> Option[String] = match json.parse(text) {
  Ok(json.String(s)) => Some(s)
  _ => None
}

fn fails(text: String, why: String) -> Bool = match json.parse(text) {
  Ok(_) => false
  Err(e) => "${e}".contains(why)
}

// Each escape as it is written, and the text it stands for.
fn escapes() -> Array[(String, String)] = [("\\\"", "\""), ("\\\\", "\\"), ("\\/", "/"), ("\\n", "\n"), ("\\r", "\r"), ("\\t", "\t"), ("\\u0041", "A"), ("\\u3042", "あ"), ("\\ud83d\\udc1f", "🐟")]

test "runs of every length between escapes" {
  for unit in ["a", "é", "鮎", "🐟"] {
    for e in escapes() {
      for n in 0..36 {
        let r = run(n, unit)
        assert_eq(read_back("\"${e.0}${r}\""), Some(e.1 + r))
        assert_eq(read_back("\"${r}${e.0}${r}${e.0}x\""), Some(r + e.1 + r + e.1 + "x"))
      }
    }
  }
}

test "what ends a run" {
  for n in 0..36 {
    let r = run(n, "a")
    assert(fails("\"\\n${r}", "the text ends inside a string"))
    assert(fails("\"\\n${r}\\", "unknown escape"))
    assert(fails("\"\\n${r}\\x\"", "unknown escape"))
    assert(fails("\"\\n${r}\n\"", "a control character in a string"))
    assert(fails("\"\\n${r}\\ud83d\"", "surrogate pair"))
  }
}
"#;

#[test]
fn a_string_with_escapes_is_read_in_runs() {
    let results = tests(PROGRAM);
    assert_eq!(results.len(), 2);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}

/// Bytes that are not UTF-8 are refused after an escape too.
#[test]
fn a_run_that_is_not_utf8_is_refused() {
    let src = r#"
import "std/json"

pub fn main() -> Int {
  var refused = 0
  for n in 0..36 {
    var b = "\"\\n".to_bytes()
    for _ in 0..n {
      b = b.push(97)
    }
    match json.parse_bytes(b.push(255).push(34)) {
      Ok(_) => {}
      Err(_) => refused = refused + 1
    }
  }
  refused
}
"#;
    assert_eq!(call(src, "main", &[]), Some(36));
}

/// A string that is ASCII but for its escapes is not checked as UTF-8 at its
/// end, so a byte that is not ASCII must be seen wherever it is: before the
/// first escape, between two, after the last, and with an escape in the
/// middle of a character, which puts its halves apart.
#[test]
fn a_byte_that_is_not_utf8_is_seen_at_every_place() {
    let src = r#"
import "std/json"

fn text(parts: Array[Bytes]) -> Bytes {
  var b = Bytes.new().push(34)
  for p in parts { b = b.concat(p) }
  b.push(34)
}

fn refused(parts: Array[Bytes]) -> Int = match json.parse_bytes(text(parts)) {
  Ok(_) => 0
  Err(e) => if "${e}".contains("not UTF-8") { 1 } else { 0 }
}

fn kept(parts: Array[Bytes], want: String) -> Int = match json.parse_bytes(text(parts)) {
  Ok(json.String(s)) => if s == want { 1 } else { 0 }
  _ => 0
}

pub fn main() -> Int {
  var right = 0
  let esc = "\\n".to_bytes()
  let wide = "\\u3042".to_bytes()
  let none = Bytes.new()
  for n in 0..36 {
    let a = "a".repeat(n)
    let run = a.to_bytes()
    for bad in [none.push(255), none.push(227).push(129), none.push(192).push(128), none.push(130)] {
      right = right + refused([run, bad, run, esc, run]) + refused([run, esc, run, bad, run, esc, run]) + refused([esc, run, esc, run, bad]) + refused([wide, run, bad, esc])
    }
    right = right + refused([run, none.push(227), esc, none.push(129).push(130), run])
    right = right + kept([run, "あ".to_bytes(), run, esc, run], a + "あ" + a + "\n" + a)
    right = right + kept([run, esc, run, "あ".to_bytes(), wide, run], a + "\n" + a + "ああ" + a)
    right = right + kept([run, wide, run, esc], a + "あ" + a + "\n")
  }
  right
}
"#;
    assert_eq!(call(src, "main", &[]), Some(36 * (4 * 4 + 4)));
}
