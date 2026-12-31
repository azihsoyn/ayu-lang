mod common;
use common::*;

#[test]
fn projected_children_can_outlive_their_input() {
    let src = r#"
import "std/json"

fn pick(text: String, key: String) -> Option[json.Value] = match json.parse(text) {
  Ok(v) => v.get(key)
  Err(_) => None
}

fn take(text: String, i: Int) -> Option[json.Value] = match json.parse(text) {
  Ok(v) => v.item(i)
  Err(_) => None
}

fn both(text: String) -> Bool = match json.parse(text) {
  Ok(v) => v.get("x") == Some(json.Int(3)) && v.get("absent") == None
  Err(_) => false
}

fn keep(text: String) -> Option[json.Value] = match json.parse(text) {
  Ok(v) => Some(v)
  Err(_) => None
}

pub fn main() -> Int {
  var rows: Array[String] = []
  for i in 0..1200 { rows = rows.push("{\"field\":\"a long string with a value\",\"x\":3}") }
  let array = "[" + rows.join(",") + "]"
  let obj = "{\"rows\":" + array + ",\"\\u0078\":3,\"empty\":null}"
  let child = take(array, 1199)
  let last = pick(obj, "rows")
  if !both(obj) || pick(obj, "empty") != Some(json.Null) { return 1 }
  if last != keep(array) || child != keep(rows.at(0)) { return 2 }
  if take(array, -1) != None || take(array, 1200) != None { return 3 }
  if take(obj, 0) != None || pick(array, "x") != None { return 4 }
  if pick(obj + "!", "x") != None || pick("{\"x\":4,\"bad\":" + obj + ",\"x\":3}", "x") != None { return 5 }
  if pick("{\"x\":7}", "x") != Some(json.Int(7)) { return 6 }
  0
}
"#;
    assert_eq!(call(src, "main", &[]), Some(0));
}

#[test]
fn only_a_single_projection_can_use_the_tape() {
    use ayu::typeck::{Callee, TExpr, TExprKind, for_each_child_ref};
    fn calls(e: &TExpr, target: usize) -> bool {
        let mut found = matches!(e.kind, TExprKind::Call(Callee::Func(g), _) if g == target);
        for_each_child_ref(e, &mut |c| found |= calls(c, target));
        found
    }
    let p = ayu::check(
        r#"
import "std/json"

pub fn one(s: String) -> Option[json.Value] = match json.parse(s) {
  Ok(v) => v.get("x")
  Err(_) => None
}

pub fn escape(s: String) -> Option[json.Value] = match json.parse(s) {
  Ok(v) => Some(v)
  Err(_) => None
}

pub fn twice(s: String) -> Bool = match json.parse(s) {
  Ok(v) => v.item(0) == v.item(1)
  Err(_) => false
}

pub fn repeated(s: String) -> Int = match json.parse(s) {
  Ok(v) => {
    var i = 0
    while v.item(i).is_some() { i = i + 1 }
    i
  }
  Err(_) => -1
}
"#,
    )
    .unwrap();
    let id = |name: &str| p.funcs.iter().position(|f| f.name == name).unwrap();
    for name in ["one", "escape", "twice", "repeated"] {
        let body = &p.funcs[id(name)].body;
        assert_eq!(
            calls(body, id("std/json:read_root")),
            name == "one",
            "{name}"
        );
        assert_eq!(calls(body, id("std/json.parse")), name != "one", "{name}");
    }
}
