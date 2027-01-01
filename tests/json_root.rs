mod common;
use common::*;

use ayu::typeck::{Callee, TExpr, TExprKind, for_each_child_ref};
fn calls(e: &TExpr, target: usize) -> bool {
    let mut found = matches!(e.kind, TExprKind::Call(Callee::Func(g), _) if g == target);
    for_each_child_ref(e, &mut |c| found |= calls(c, target));
    found
}

#[test]
fn direct_fallible_lookups_validate_before_evaluating_the_key() {
    let src = r#"
import "std/json"

fn key() -> String with Stdio {
  print("key")
  "rows"
}

pub fn pick(s: String) -> Result[Option[json.Value], json.Error] with Stdio =
  Ok(json.parse(s)?.get(key()))

pub fn take(s: String, i: Int) -> Result[Option[json.Value], json.Error] =
  Ok(json.parse(s)?.item(i))

pub fn has(s: String) -> Result[Bool, json.Error] =
  Ok(json.parse(s)?.get("rows").is_some())

pub fn missing(s: String, i: Int) -> Result[Bool, json.Error] =
  Ok(json.parse(s)?.item(i).is_none())

pub fn main() with Stdio {
  let many = "[" + "{\"field\":\"a long field value\",\"active\":true},".repeat(1400) + "null]"
  let start = "{\"r\\u006fws\":[true],\"data\":" + many
  let good = start + "}"
  if pick(good) != Ok(Some(json.Array([json.Bool(true)]))) { print("wrong field") }
  if take(many, 1400) != Ok(Some(json.Null)) || take(many, -1) != Ok(None) { print("wrong item") }
  if has(good) != Ok(true) || has("{}") != Ok(false) { print("wrong field test") }
  if missing(many, 1400) != Ok(false) || missing(many, 1401) != Ok(true) { print("wrong item test") }
  for bad in [good + "!", start + ",\"rows\":null}", start + ",\"bad\":1e}"] {
    match json.parse(bad) {
      Ok(_) => print("accepted invalid input")
      Err(e) => {
        if pick(bad) != Err(e) || has(bad) != Err(e) { print("wrong error") }
      }
    }
  }
  print("done")
}
"#;
    assert_eq!(lines(src), ["key", "done"]);
    let p = ayu::check(src).unwrap();
    let id = |name: &str| p.funcs.iter().position(|f| f.name == name).unwrap();
    for name in ["pick", "take", "has", "missing"] {
        let body = &p.funcs[id(name)].body;
        assert!(!calls(body, id("std/json.parse")), "{name}");
        let reader = if matches!(name, "pick" | "take") {
            "std/json:read_root"
        } else {
            "std/json:presence_root"
        };
        assert!(calls(body, id(reader)), "{name}");
    }
}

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

fn nested(s: String, i: Int) -> Option[json.Value] = match json.parse(s) {
  Ok(v) => match v.get("rows") {
    Some(rows) => match rows.item(i) {
      Some(row) => if row.get("x") == Some(json.Int(3)) { row.get("field") } else { None }
      None => None
    }
    None => None
  }
  Err(_) => None
}

pub fn main() -> Int {
  var rows: Array[String] = []
  for i in 0..1200 { rows = rows.push("{\"field\":\"a long string with a value\",\"x\":3}") }
  let array = "[" + rows.join(",") + "]"
  let obj = "{\"rows\":" + array + ",\"\\u0078\":3,\"empty\":null}"
  let saved = nested(obj, 1199)
  if nested(obj, -1) != None || nested(obj, 1200) != None { return 7 }
  if nested("{\"rows\":[" + rows.at(0) + "]}", 0) != saved { return 8 }
  if nested(obj + "!", 0) != None || nested("{}", 0) != None { return 9 }
  if saved != Some(json.String("a long string with a value")) { return 10 }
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
fn distinct_fields_and_nested_lookups_can_use_the_tape() {
    let p = ayu::check(
        r#"
import "std/json"

fn nested(s: String, i: Int) -> Option[json.Value] = match json.parse(s) {
  Ok(v) => match v.get("rows") {
    Some(rows) => match rows.item(i) {
      Some(row) => if row.get("x") == Some(json.Int(3)) { row.get("field") } else { None }
      None => None
    }
    None => None
  }
  Err(_) => None
}

pub fn multi(s: String) -> Bool = match json.parse(s) {
  Ok(v) => v.get("x") == v.get("y")
  Err(_) => false
}
pub fn duplicate(s: String) -> Bool = match json.parse(s) {
  Ok(v) => v.get("x") == v.get("x")
  Err(_) => false
}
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
    for name in [
        "one",
        "nested",
        "multi",
        "duplicate",
        "escape",
        "twice",
        "repeated",
    ] {
        let body = &p.funcs[id(name)].body;
        assert_eq!(
            calls(body, id("std/json:read_root")),
            matches!(name, "one" | "nested" | "multi"),
            "{name}"
        );
        assert_eq!(
            calls(body, id("std/json.parse")),
            !matches!(name, "one" | "nested" | "multi"),
            "{name}"
        );
    }
}

#[test]
fn presence_checks_validate_the_whole_input_without_building_the_selected_value() {
    let src = r#"
import "std/json"

pub fn has(s: String) -> Bool = match json.parse(s) {
  Ok(v) => v.get("rows").is_some()
  Err(_) => false
}

pub fn missing(s: String) -> Bool = match json.parse(s) {
  Ok(v) => v.get("missing").is_none()
  Err(_) => false
}

pub fn nested(s: String, i: Int) -> Bool = match json.parse(s) {
  Ok(v) => match v.get("rows") {
    Some(rows) => rows.item(i).is_some()
    None => false
  }
  Err(_) => false
}

fn check_option[T](o: Option[T]) -> Bool = o.is_some()

pub fn wrapped(s: String) -> Bool = match json.parse(s) {
  Ok(v) => check_option(v.get("rows"))
  Err(_) => false
}

pub fn wildcard(s: String) -> Bool = match json.parse(s) {
  Ok(v) => match v.get("rows") {
    Some(_) => true
    None => false
  }
  Err(_) => false
}

pub fn mixed(s: String) -> Bool = match json.parse(s) {
  Ok(v) => v.get("rows").is_some() && v.get("n") == Some(json.Int(7))
  Err(_) => false
}

pub fn main() -> Int {
  let body = "1.25,".repeat(8000)
  let prefix = "{\"r\\u006fws\":[" + body + "null],"
  let s = prefix + "\"n\":7}"
  for text in [s, "{\"rows\":[null],\"n\":7}"] {
    if !has(text) || !missing(text) || !wildcard(text) || !wrapped(text) || !mixed(text) { return 1 }
    if !nested(text, 0) || nested(text, -1) || nested(text, 8001) { return 2 }
  }
  if !nested(s, 8000) || !has("{\"rows\":null}") || wildcard("{}") { return 3 }
  for size in [8191, 8192, 8193, 32767, 32768] {
    let start = "{\"rows\":[null],\"n\":7}"
    let padded = start + " ".repeat(size - start.len())
    if !has(padded) || !nested(padded, 0) || has(padded + "!") { return 5 }
  }
  let numbers = "{\"rows\":[" + "12345,".repeat(1600) + "0],"
  if !has(numbers + "\"n\":1}") || has(numbers + "\"rows\":1}") { return 6 }
  if has(numbers + "\"n\":" + "[".repeat(200) + "0" + "]".repeat(200) + "}") { return 7 }
  for bad in [s + "!", prefix + "\"n\":1e}", prefix + "\"rows\":true}", prefix + "\"n\":\"\\uD800\"}"] {
    if has(bad) || missing(bad) || wildcard(bad) || nested(bad, 0) { return 4 }
  }
  0
}
"#;
    assert_eq!(call(src, "main", &[]), Some(0));
    let p = ayu::check(src).unwrap();
    let id = |name: &str| p.funcs.iter().position(|f| f.name == name).unwrap();
    for name in ["has", "missing", "nested", "wildcard", "mixed", "wrapped"] {
        let body = &p.funcs[id(name)].body;
        assert_eq!(
            calls(body, id("std/json:presence_root")),
            !matches!(name, "mixed" | "wrapped"),
            "{name}"
        );
        assert_eq!(
            calls(body, id("std/json:read_root")),
            matches!(name, "mixed" | "wrapped"),
            "{name}"
        );
    }
}

#[test]
fn question_mark_keeps_errors_and_materializes_only_requested_children() {
    let src = r#"
import "std/json"

pub fn pick(text: String, key: String) -> Result[Option[json.Value], json.Error] {
  let v = json.parse(text)?
  Ok(v.get(key))
}

pub fn has_rows(text: String) -> Result[Bool, json.Error] {
  let v = json.parse(text)?
  Ok(v.get("rows").is_some())
}

pub fn nested(text: String) -> Result[Option[json.Value], json.Error] {
  let v = json.parse(text)?
  let found = match v.get("rows") {
    Some(rows) => rows.item(0)
    None => None
  }
  Ok(found)
}

pub fn escape(text: String) -> Result[json.Value, json.Error] {
  let v = json.parse(text)?
  let x = v.get("a")
  if x.is_some() { return Ok(v) }
  Ok(json.Null)
}

pub fn saved(text: String) -> Result[Option[json.Value], json.Error] {
  let v = {
    let result = json.parse(text)
    match result {
      Ok(value) => value
      Err(e) => return if result.is_ok() { Ok(None) } else { Err(e) }
    }
  }
  Ok(v.get("rows"))
}

pub fn changed(text: String) -> Result[Option[json.Value], json.Error] {
  var v = json.parse(text)?
  v = json.Null
  Ok(v.get("rows"))
}

pub fn main() -> Int {
  let prefix = "{\"rows\":[{\"x\":1}],\"many\":[" + "{\"a\":1,\"longer\":\"text\"},".repeat(2000)
  let s = prefix + "null]}"
  if pick(s, "rows") != Ok(Some(json.Array([json.Object([("x", json.Int(1))])]))) { return 1 }
  if has_rows(s) != Ok(true) || has_rows("{}") != Ok(false) { return 7 }
  if nested(s) != Ok(Some(json.Object([("x", json.Int(1))]))) { return 2 }
  if changed(s) != Ok(None) || pick("{}", "x") != Ok(None) { return 3 }
  for bad in [s + "!", prefix + "null],\"rows\":0}", prefix + "1e]}"] {
    match json.parse(bad) {
      Ok(_) => return 4
      Err(expected) => match pick(bad, "rows") {
        Ok(_) => return 5
        Err(actual) => if actual != expected { return 6 }
      }
    }
  }
  0
}
"#;
    assert_eq!(call(src, "main", &[]), Some(0));
    let p = ayu::check(src).unwrap();
    let id = |name: &str| p.funcs.iter().position(|f| f.name == name).unwrap();
    assert!(calls(
        &p.funcs[id("has_rows")].body,
        id("std/json:presence_root")
    ));
    for name in ["pick", "nested", "escape", "changed", "saved"] {
        let body = &p.funcs[id(name)].body;
        assert_eq!(
            calls(body, id("std/json:read_root")),
            matches!(name, "pick" | "nested"),
            "{name}"
        );
    }
}

#[test]
fn matching_a_direct_lookup_delays_the_intermediate_child() {
    let src = r#"
import "std/json"

pub fn first(s: String, i: Int) -> Result[Option[json.Value], json.Error] =
  Ok(match json.parse(s)?.get("rows") {
    Some(rows) => rows.item(i)
    None => None
  })

pub fn has(s: String) -> Result[Bool, json.Error] =
  Ok(match json.parse(s)?.item(0) {
    None => false
    Some(row) => row.get("x").is_some()
  })

pub fn keep(s: String) -> Result[Option[json.Value], json.Error] =
  Ok(match json.parse(s)?.get("rows") {
    Some(rows) => Some(rows)
    None => None
  })

pub fn main() -> Int {
  let many = "[{\"x\":null}," + "{\"id\":1,\"name\":\"a long field value\"},".repeat(1500) + "false]"
  let prefix = "{\"r\\u006fws\":" + many
  let obj = prefix + "}"
  if first(obj, 0) != Ok(Some(json.Object([("x", json.Null)]))) { return 1 }
  if first(obj, 1501) != Ok(Some(json.Bool(false))) || first(obj, -1) != Ok(None) { return 2 }
  if first("{}", 0) != Ok(None) || first("{\"rows\":true}", 0) != Ok(None) { return 3 }
  if has(many) != Ok(true) || has("[]") != Ok(false) { return 4 }
  if keep("{\"rows\":[1]}") != Ok(Some(json.Array([json.Int(1)]))) { return 5 }
  for bad in [obj + "!", prefix + ",\"rows\":false}", prefix + ",\"x\":1e}"] {
    match json.parse(bad) {
      Err(e) => if first(bad, 0) != Err(e) { return 6 }
      Ok(_) => return 7
    }
  }
  0
}
"#;
    assert_eq!(call(src, "main", &[]), Some(0));
    let p = ayu::check(src).unwrap();
    let id = |name: &str| p.funcs.iter().position(|f| f.name == name).unwrap();
    let uses = |f: &str, target: &str| calls(&p.funcs[id(f)].body, id(target));
    assert!(uses("first", "std/json:child_get"));
    assert!(uses("first", "std/json:root_item"));
    assert!(uses("has", "std/json:presence_root"));
    assert!(uses("has", "std/json:child_item"));
    assert!(uses("keep", "std/json:root_get"));
}

#[test]
fn named_lookup_only_projects_a_single_match() {
    let src = r#"
import "std/json"

pub fn first(s: String) -> Result[Option[json.Value], json.Error] {
  let saved = json.parse(s)?.get("rows")
  if s == "" { return Ok(None) }
  Ok(match saved {
    Some(rows) => rows.item(0)
    None => None
  })
}

pub fn has(s: String) -> Result[Bool, json.Error] {
  let saved = json.parse(s)?.item(0)
  Ok(match saved {
    Some(row) => row.get("x").is_some()
    None => false
  })
}

pub fn twice(s: String) -> Result[Bool, json.Error] {
  let saved = json.parse(s)?.get("rows")
  let found = match saved {
    Some(rows) => rows.item(0).is_some()
    None => false
  }
  Ok(found && saved.is_some())
}

pub fn main() -> Int {
  let s = "{\"r\\u006fws\":[true,false]}"
  if first(s) != Ok(Some(json.Bool(true))) || first("{}") != Ok(None) { return 1 }
  if has("[{\"x\":null}]") != Ok(true) || has("[]") != Ok(false) { return 2 }
  if twice(s) != Ok(true) { return 3 }
  for bad in ["", s + "!", "{\"rows\":[],\"rows\":1}"] {
    match json.parse(bad) {
      Err(e) => if first(bad) != Err(e) { return 4 }
      Ok(_) => return 5
    }
  }
  0
}
"#;
    assert_eq!(call(src, "main", &[]), Some(0));
    let p = ayu::check(src).unwrap();
    let id = |name: &str| p.funcs.iter().position(|f| f.name == name).unwrap();
    let uses = |f: &str, target: &str| calls(&p.funcs[id(f)].body, id(target));
    assert!(uses("first", "std/json:child_get"));
    assert!(uses("has", "std/json:child_item"));
    assert!(uses("has", "std/json:presence_root"));
    assert!(uses("twice", "std/json:root_get"));
}
