//! `json.parse` takes a `String`, which is UTF-8 already, so the strings in
//! it are not checked again; `json.parse_bytes` still checks them. Parsers
//! that skip such a check have taken bytes that are not UTF-8 into their
//! strings (Go's `encoding/json` puts U+FFFD in their place without an error,
//! and an overlong `/` has been used to get past path checks), so both are
//! held to giving the same trees for text that is UTF-8, and `parse_bytes` to
//! refusing what is not, wherever it falls among the 16-byte blocks the
//! scans read.

mod common;
use common::*;

const PROGRAM: &str = r#"
import "std/json"

fn show(r: Result[json.Value, json.Error]) -> String = match r {
  Ok(v) => "ok ${json.write(v)}"
  Err(e) => "err ${e}"
}

pub fn main() with Stdio {
  let texts = ["é", "日本語", "😀", "aé", "\\u00e9é", "é\\n", "ab\\\"cé", "Ελληνικά and English", "\u{10FFFF}"]
  var pad = 0
  while pad < 40 {
    let p = "x".repeat(pad)
    for t in texts {
      let text = "{\"" + p + t + "\": [\"" + t + p + "\", {\"" + t + "\": \"" + p + t + "\"}]}"
      let a = show(json.parse(text))
      let b = show(json.parse_bytes(text.to_bytes()))
      if a != b || !a.starts_with("ok") {
        print("differ at ${pad}: ${a.to_bytes().preview(80)} / ${b.to_bytes().preview(80)}")
      }
    }
    // Not UTF-8: an overlong `/`, a surrogate, a byte that starts nothing,
    // a character cut off before the quote.
    for bad in [[192, 175], [237, 160, 128], [255], [128], [226, 130]] {
      var b = ("[\"" + p).to_bytes()
      for x in bad {
        b = b.push(x)
      }
      let r = show(json.parse_bytes(b.push(34).push(93)))
      if !r.contains("the string is not UTF-8") {
        print("taken at ${pad}: ${r}")
      }
    }
    pad = pad + 1
  }
  print("done")
}
"#;

#[test]
fn a_string_is_not_checked_twice_and_bytes_still_are() {
    let out: Vec<String> = printed(PROGRAM).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["done"], "{}", out.join("\n"));
}
