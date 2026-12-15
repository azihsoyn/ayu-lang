mod common;
use common::*;

// A struct that derives `Json` is read first as `write_json` writes it (its
// fields once, in order, each name without an escape), and else by the loop
// that reads any order. Both give what the loop alone gave: the same value,
// or the same error.
#[test]
fn objects_in_order_and_out_of_it_read_the_same() {
    let src = r##"import "std/json"
struct In derives Eq, Show, Json {
  a: Int
  s: String
  m: Option[Int]
}
struct Out derives Eq, Show, Json {
  id: Int
  inner: In
  all: Array[In]
}
fn show(r: Result[Out, json.Error]) -> String = match r {
  Ok(x) => "${x}",
  Err(e) => "error ${e}",
}
fn show_in(r: Result[In, json.Error]) -> String = match r {
  Ok(x) => "${x}",
  Err(e) => "error ${e}",
}
pub fn main() with Stdio {
  print(show(json.read("{\"id\":1,\"inner\":{\"a\":2,\"s\":\"x\",\"m\":3},\"all\":[{\"a\":4,\"s\":\"y\",\"m\":null}]}")))
  print(show(json.read(" { \"id\" : 1 , \"inner\" : { \"a\" : 2 , \"s\" : \"x\" , \"m\" : 3 } , \"all\" : [ ] } ")))
  print(show_in(json.read("{\"s\":\"x\",\"a\":2}")))
  print(show_in(json.read("{\"a\":2,\"s\":\"x\"}")))
  print(show_in(json.read("{\"a\":2,\"s\":\"x\",\"m\":1,\"z\":0}")))
  print(show_in(json.read("{\"a\":2,\"s\":\"x\",\"m\":1,\"a\":5}")))
  print(show_in(json.read("{\"\\u0061\":2,\"s\":\"x\",\"m\":1}")))
  print(show_in(json.read("{\"a\":2,\"s\":\"x\",\"m\":1")))
  print(show_in(json.read("{\"a\":2,\"s\":\"x\",\"m\":1}x")))
  print(show_in(json.read("{\"ab\":2,\"s\":\"x\",\"m\":1}")))
  print(show_in(json.read("{\"a\":\"2\",\"s\":\"x\",\"m\":1}")))
  print(show_in(json.read("{\"a\":2,\"s\":\"x\",\"m\":1,}")))
  print(show_in(json.read("{\"a\" 2,\"s\":\"x\",\"m\":1}")))
  print(show_in(json.read("{}")))
}
"##;
    assert_eq!(
        lines(src),
        vec![
            r#"Out { id: 1, inner: In { a: 2, s: "x", m: Some(3) }, all: [In { a: 4, s: "y", m: None }] }"#,
            r#"Out { id: 1, inner: In { a: 2, s: "x", m: Some(3) }, all: [] }"#,
            r#"In { a: 2, s: "x", m: None }"#,
            r#"In { a: 2, s: "x", m: None }"#,
            r#"In { a: 2, s: "x", m: Some(1) }"#,
            r#"error 1:22: the field "a" is in this object twice"#,
            r#"In { a: 2, s: "x", m: Some(1) }"#,
            r#"error 1:21: expected ',' or '}'"#,
            r#"error 1:22: unexpected text after the value"#,
            r#"error a: the field is missing"#,
            r#"error a: expected an Int, found a String"#,
            r#"error 1:22: expected a field name in quotes"#,
            r#"error 1:6: expected ':' after the field name"#,
            r#"error a: the field is missing"#,
        ]
    );
}
