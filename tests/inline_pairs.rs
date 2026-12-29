//! Arrays of string and word pairs may store the two fields in the slot.
mod common;

#[test]
fn a_copy_retains_both_fields_after_the_original_is_dropped() {
    let cases = common::tests(
        r#"
import "std/json"

fn append(xs: Array[(String, json.Value)], name: String) -> Array[(String, json.Value)] =
  xs.push((name, json.String(name)))

fn copy() -> Array[(String, json.Value)] {
  var xs: Array[(String, json.Value)] = []
  var i = 0
  while i < 65 {
    xs = append(xs, "key" + i.to_string())
    i = i + 1
  }
  let ys = append(xs, "extra")
  assert(xs.len() == 65)
  assert(xs.at(64).0 == "key64")
  ys
}

test "a copied array owns every field" {
  let ys = copy()
  assert(ys.len() == 66)
  var i = 0
  while i < 65 {
    let expected = "key" + i.to_string()
    assert(ys.at(i).0 == expected)
    assert(ys.at(i).1 == json.String(expected))
    i = i + 1
  }
  assert(ys.at(65).0 == "extra")
}
"#,
    );
    assert_eq!(cases.len(), 1);
    assert!(cases[0].failure.is_none(), "{:?}", cases[0].failure);
}

#[test]
fn a_field_per_iteration_does_not_allocate_a_tuple() {
    use ayu::runtime::{BenchOptions, run_benches};
    let wasm = ayu::compile_benches(
        r#"
import "std/json"

bench "fields" {
  measure {
    var fields: Array[(String, json.Value)] = Array.with_capacity(64)
    var i = 0
    while i < 64 {
      fields = fields.push(("field", json.Int(i)))
      i = i + 1
    }
    assert(fields.at(63).0 == "field")
    assert(fields.at(63).1 == json.Int(63))
  }
}
"#,
    )
    .unwrap();
    let options = BenchOptions {
        time: std::time::Duration::from_millis(30),
        samples: 3,
        ..BenchOptions::default()
    };
    let results = run_benches(&wasm, None, "", options).unwrap();
    let r = results[0].now.as_ref().expect("measured");
    assert!(r.objects < 4.0, "{r:?}");
}

#[test]
fn a_pair_can_outlive_its_array() {
    let cases = common::tests(
        r#"
import "std/json"

fn field(i: Int) -> (String, json.Value) {
  let name = "key" + i.to_string()
  let xs: Array[(String, json.Value)] = []
  xs.push((name, json.String(name))).at(0)
}

test "the returned pair owns its key and value" {
  let first = field(1)
  let second = field(2)
  assert(first.0 == "key1")
  assert(first.1 == json.String("key1"))
  assert(second.0 == "key2")
}
"#,
    );
    assert_eq!(cases.len(), 1);
    assert!(cases[0].failure.is_none(), "{:?}", cases[0].failure);
}

#[test]
fn mutations_and_literals_keep_the_ordinary_layout() {
    let cases = common::tests(
        r#"
import "std/json"

fn add(xs: Array[(String, json.Value)]) -> Array[(String, json.Value)] =
  xs.push(("tail", json.Int(2)))

test "all functions agree on the element layout" {
  let xs = add([("first", json.Int(1))])
  let ys = xs.set(0, ("changed", json.Int(3))).pop()
  assert(xs.at(0).0 == "first")
  assert(xs.at(1).0 == "tail")
  assert(ys.len() == 1)
  assert(ys.at(0).0 == "changed")
}
"#,
    );
    assert_eq!(cases.len(), 1);
    assert!(cases[0].failure.is_none(), "{:?}", cases[0].failure);
}
