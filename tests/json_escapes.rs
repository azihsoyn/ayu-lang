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
