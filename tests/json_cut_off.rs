//! JSON that ends anywhere before its end is an error, for each type that is
//! read straight from the text: `[` read as an `Array[Float]` stopped the
//! program, since a Float was read where the text had ended.

mod common;
use common::*;

const PROGRAM: &str = r#"
import "std/json"

struct Fish derives Json {
  weight: Float
  small: Float32
  count: Int
  alive: Bool
  name: String
  note: Option[Float]
  sizes: Array[Float]
  marks: Array[Array[Int]]
}

fn fish(s: String) -> Result[Fish, json.Error] = json.read(s)
fn float(s: String) -> Result[Float, json.Error] = json.read(s)
fn float32(s: String) -> Result[Float32, json.Error] = json.read(s)
fn floats(s: String) -> Result[Array[Float], json.Error] = json.read(s)
fn maybe(s: String) -> Result[Option[Float], json.Error] = json.read(s)

// Every way to cut `text` short, with and without a space after it.
fn cuts(text: String) -> Array[String] {
  var out: Array[String] = []
  for n in 0..text.len() {
    out = out.push(text.substring(0, n)).push(text.substring(0, n) + " ")
  }
  out
}

test "a struct cut off anywhere, its fields in order and not" {
  for text in ["{\"weight\": 1.5, \"small\": 2.5, \"count\": -3, \"alive\": true, \"name\": \"a\\n\", \"note\": 4e1, \"sizes\": [1, 2.5], \"marks\": [[1], []]}", "{\"marks\": [[1], []], \"sizes\": [1, 2.5], \"note\": null, \"name\": \"a\", \"alive\": false, \"count\": 3, \"small\": 2, \"weight\": -1.5}"] {
    assert(fish(text).is_ok())
    for cut in cuts(text) {
      assert(fish(cut).is_err())
    }
  }
}

test "an array of Floats cut off anywhere" {
  assert(floats("[1.5, 2, -3e1]").is_ok())
  for cut in cuts("[1.5, 2, -3e1]") {
    assert(floats(cut).is_err())
  }
}

test "a Float where there is nothing" {
  for text in ["", " ", "\n\t "] {
    assert(float(text).is_err())
    assert(float32(text).is_err())
    assert(maybe(text).is_err())
  }
}
"#;

#[test]
fn text_cut_off_is_an_error() {
    let results = tests(PROGRAM);
    assert_eq!(results.len(), 3);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}
