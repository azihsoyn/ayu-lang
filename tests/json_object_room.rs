//! An object's array starts with room for as many fields as the object before it
//! has, so every size is read here after every other: none, one, as many as
//! the room stops at (64), and one more and one fewer than that.

mod common;
use common::*;

const PROGRAM: &str = r#"
import "std/json"

fn object(n: Int, from: Int) -> String {
  var out = "{"
  for k in 0..n {
    out = out + (if k > 0 { "," } else { "" }) + "\"f${k}\":${from + k}"
  }
  out + "}"
}

fn written(text: String) -> String = match json.parse(text) {
  Ok(v) => json.write(v)
  Err(_) => "refused"
}

test "an object of each size after one of each size" {
  let sizes = [0, 1, 2, 4, 5, 8, 9, 63, 64, 65, 130]
  for a in sizes {
    for b in sizes {
      // The one after the two starts from the second, and the first again.
      let items = "[${object(a, 0)},${object(b, 1000)},${object(a, 2000)}]"
      assert_eq(written(items), items)
      let fields = "{\"x\":${object(a, 0)},\"y\":${object(b, 1000)}}"
      assert_eq(written("[${fields},${fields}]"), "[${fields},${fields}]")
    }
  }
}

test "what was read before is not changed by what is read after it" {
  match json.parse("[${object(3, 0)},${object(5, 100)},${object(2, 200)}]") {
    Ok(json.Array(items)) => {
      assert_eq(json.write(items.at(0)), object(3, 0))
      assert_eq(json.write(items.at(1)), object(5, 100))
      assert_eq(json.write(items.at(2)), object(2, 200))
    }
    _ => assert(false)
  }
}
"#;

#[test]
fn an_object_of_any_size_follows_one_of_any_other() {
    let results = tests(PROGRAM);
    assert_eq!(results.len(), 2);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}
