//! `std/json` looks at a byte or two between the tokens of an array or an
//! object before it calls what passes whitespace. So every place in one of each
//! is tried with each kind of space, with several, and with the other
//! bytes up to a space, which are not whitespace in JSON (RFC 8259, section 2):
//! parsers elsewhere have taken a vertical tab, a form feed or a NUL for one.

mod common;
use common::*;

const PROGRAM: &str = r#"
import "std/json"

// `parts` with `gap` after part `at`.
fn text(parts: Array[String], gap: Bytes, at: Int) -> Bytes {
  var out = "".to_bytes()
  var k = 0
  for part in parts {
    if k > 0 && k - 1 == at {
      out = out.concat(gap)
    }
    out = out.concat(part.to_bytes())
    k = k + 1
  }
  out
}

fn items() -> Array[String] = ["[", "1", ",", "[", "]", ",", "-2.5", "]"]

fn fields() -> Array[String] = ["{", "\"a\"", ":", "1", ",", "\"b\"", ":", "{", "}", ",", "\"c\"", ":", "\"d\"", "}"]

// (An array whose first item is an object is read apart from others.)
fn objects() -> Array[String] = ["[", "{}", ",", "-1", ",", "{\"a\":1}", "]"]

fn written(b: Bytes) -> String = match json.parse_bytes(b) {
  Ok(v) => json.write(v)
  Err(_) => "refused"
}

test "spaces at each place" {
  for at in 0..13 {
    for gap in [" ", "\n", "\r", "\t", "  ", "\r\n\t ", "\n\n", "\n \n\t", "\n\r\n  ", "\n                                  "] {
      if at < 7 {
        assert_eq(written(text(items(), gap.to_bytes(), at)), "[1,[],-2.5]")
      }
      if at < 6 {
        assert_eq(written(text(objects(), gap.to_bytes(), at)), "[{},-1,{\"a\":1}]")
      }
      assert_eq(written(text(fields(), gap.to_bytes(), at)), "{\"a\":1,\"b\":{},\"c\":\"d\"}")
    }
  }
}

test "bytes below a space that are not whitespace" {
  for at in 0..13 {
    for c in 0..32 {
      if c != 9 && c != 10 && c != 13 {
        for gap in [Bytes.filled(1, c), " ".to_bytes().push(c), "  ".to_bytes().push(c), "\n".to_bytes().push(c), "\n  ".to_bytes().push(c)] {
          if at < 7 {
            assert_eq(written(text(items(), gap, at)), "refused")
          }
          if at < 6 {
            assert_eq(written(text(objects(), gap, at)), "refused")
          }
          assert_eq(written(text(fields(), gap, at)), "refused")
        }
      }
    }
  }
}

test "cut off after each byte" {
  for whole in ["[ 1 , [ ] , -2.5 ]", "[ { } , -1 , {\"a\":1} ]", "[{},-1,{}]", "{ \"a\" : 1 , \"b\" : { } }", "{\"a\":1,\"b\":{}}", "[\n  {\n    \"a\": 1,\n    \"b\": {\n    }\n  },\n  {\n  }\n]", "{\n\"a\": 1,\n\"b\": 2\n}"] {
    let b = whole.to_bytes()
    for n in 0..b.len() {
      assert_eq(written(b.subbytes(0, n)), "refused")
    }
    assert(written(b) != "refused")
  }
}
"#;

#[test]
fn whitespace_between_tokens_is_what_json_says() {
    let results = tests(PROGRAM);
    assert_eq!(results.len(), 3);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}
