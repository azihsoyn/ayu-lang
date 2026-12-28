//! Text that nests deeply and then breaks is refused, and what is read after
//! it is right. V8's `JSON.parse` threw its `SyntaxError` for such text and
//! left its own state broken, so a program that caught the error went on with
//! corrupted memory (CVE-2026-143945); other readers followed the nesting
//! until the stack ran out, or read each level again for each one above it
//! (this one did, for a struct that derives `Json`). So after each refusal, a document with strings,
//! numbers and nesting of its own is read and written again, in the same run.

mod common;
use common::*;

const PROGRAM: &str = r#"
import "std/json"

struct Tree derives Json {
  name: String
  kids: Array[Tree]
}

struct Kids derives Json {
  kids: Array[Kids]
  name: String
  note: Option[String]
}

fn run(n: Int, unit: String) -> String {
  var out = "".to_bytes()
  let u = unit.to_bytes()
  for _ in 0..n {
    out = out.concat(u)
  }
  match out.decode_utf8() {
    Some(s) => s
    None => ""
  }
}

fn refused(text: String) -> Bool = json.parse(text).is_err()

fn why(text: String) -> String = match json.parse(text) {
  Ok(_) => "read"
  Err(e) => "${e}"
}

// What was refused before must not show in this.
fn still_right() -> Bool {
  let text = "{\"a\":[1,-2.5,\"鮎\\n\",{\"b\":[[],{}]}],\"c\":null,\"d\":true}"
  match json.parse(text) {
    Ok(v) => json.write(v) == text
    Err(_) => false
  }
}

fn broken() -> Array[String] = ["", ",", ":", "x", "\"", "\"\\", "\"\\u12", "\"a\" 1", "1 2", "-", "1e", "tru", "}", "]}", "{\"a\"", "{\"a\":", "{\"a\":1,", "{\"a\":1,\"a\":2}", "[1,", "[1}", "{]"]

test "numeric prefixes keep their tail and count the inner array once" {
  for text in ["[[],[[]]]", "[[1],[2,3],[-1.5,2.5],[1,2,3,4]]", "[[1,true],[1,2,null],[1,2,[3,4],{\"a\":0}]]"] {
    match json.parse(text) {
      Ok(v) => assert_eq(json.write(v), text)
      Err(_) => assert(false)
    }
  }
  match json.parse("[[1 , 2 ],[1,2 , 3 ],[1, 2],[ 1,2]]") {
    Ok(v) => assert_eq(json.write(v), "[[1,2],[1,2,3],[1,2],[1,2]]")
    Err(_) => assert(false)
  }
  assert_eq(why("[[1 2]]"), "1:5: expected ',' or ']'")
  assert_eq(why("[[1,2"), "1:6: expected ',' or ']'")
  assert_eq(why("[[1,2\n 3]]"), "2:2: expected ',' or ']'")
  for bad in ["[[1,]]", "[[1,2,]]", "[[1 2]]", "[[1,2 3]]", "[[1,2e]]", "[[1,2", "[[01,2]]", "[[1,02]]"] {
    assert(refused(bad))
    assert(still_right())
  }
  for middle in ["[1,2]", "[1,2,3]"] {
    assert(json.parse(run(199, "[") + middle + run(199, "]")).is_ok())
    assert(why(run(200, "[") + middle + run(200, "]")).contains("nested deeper than 200 levels"))
  }
}

test "arrays and objects that break at the bottom" {
  for depth in [1, 2, 7, 8, 9, 63, 64, 65, 198, 199] {
    for bad in broken() {
      assert(refused(run(depth, "[") + bad))
      assert(still_right())
      assert(refused(run(depth, "{\"k\":") + bad))
      assert(still_right())
      assert(refused(run(depth / 2 + 1, "[{\"k\":") + bad))
      assert(still_right())
      // Values already read on the way down are let go of.
      assert(refused(run(depth, "[\"s\",{\"t\":[1]},") + bad))
      assert(still_right())
    }
  }
}

test "closed wrongly, one level at a time" {
  for depth in [1, 2, 64, 200] {
    for closed in [0, depth / 2, depth - 1] {
      let text = run(depth, "[") + run(closed, "]")
      assert(refused(text))
      assert(refused(text + "}"))
      assert(still_right())
    }
    assert(refused(run(depth, "[") + run(depth + 1, "]")))
    assert(still_right())
  }
}

test "the limit, whole and broken" {
  assert(json.parse(run(200, "[") + run(200, "]")).is_ok())
  for n in [201, 1000, 200000] {
    assert(why(run(n, "[")).contains("nested deeper than 200 levels"))
    assert(why(run(n, "[") + run(n, "]")).contains("nested deeper than 200 levels"))
    assert(why(run(n, "{\"k\":")).contains("nested deeper than 200 levels"))
    assert(still_right())
  }
}

test "a type that derives Json" {
  let open = "{\"name\":\"n\",\"kids\":["
  for depth in [1, 2, 50, 99, 100, 101, 5000] {
    for bad in ["", "x", "{", "{\"name\":", "{\"name\":\"m\"}", "{\"name\":\"m\",\"kids\":[}", "]", "]}}"] {
      let r: Result[Tree, json.Error] = json.read(run(depth, open) + bad)
      assert(r.is_err())
      let good = open + "{\"name\":\"鮎\",\"kids\":[]}]}"
      let g: Result[Tree, json.Error] = json.read(good)
      match g {
        Ok(t) => assert_eq(json.write(t), good)
        Err(_) => assert(false)
      }
    }
  }
}

// Each level is read once, whatever follows the part that is in order: read
// again at each level, 99 of them would take 2^99 times as long.
test "nested objects that are not as they are written" {
  for depth in [1, 2, 50, 99] {
    let want = run(depth, "{\"kids\":[") + run(depth, "],\"name\":\"n\",\"note\":null}")
    for rest in ["],\"name\":\"n\"}", "],\"extra\":1,\"name\":\"n\"}", "],\"note\":null,\"name\":\"n\"}", "],\"name\":\"n\",\"note\":null,\"extra\":[{}]}", "],\"n\\u0061me\":\"n\"}"] {
      let r: Result[Kids, json.Error] = json.read(run(depth, "{\"kids\":[") + run(depth, rest))
      match r {
        Ok(k) => assert_eq(json.write(k), want)
        Err(_) => assert(false)
      }
    }
    for rest in ["],\"kids\":[],\"name\":\"n\"}", "],\"name\":1}", "],\"name\":\"n\",}", "],}", "]}", "],\"extra\":1,\"extra\":2,\"name\":\"n\"}", "] \"name\":\"n\"}"] {
      let r: Result[Kids, json.Error] = json.read(run(depth, "{\"kids\":[") + run(depth, rest))
      assert(r.is_err())
    }
  }
}
"#;

#[test]
fn nested_text_that_breaks_leaves_nothing_behind() {
    let results = tests(PROGRAM);
    assert_eq!(results.len(), 6);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}
