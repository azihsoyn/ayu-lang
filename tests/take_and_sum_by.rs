//! `Array.take(n)`, `Array.window(from, n)` and `Array.sum_by(groups, key, value)` (SPEC §4).

use ayu::{compile, runtime::run};

fn lines(src: &str) -> Vec<String> {
    let wasm = compile(src).unwrap_or_else(|e| panic!("compile error: {e}"));
    run(&wasm, "main", &[], false)
        .unwrap()
        .1
        .output
        .iter()
        .map(|v| v.to_string())
        .collect()
}

#[test]
fn take_gives_the_first_n() {
    let src = r#"
pub fn main() with Stdio {
  let a = [5, 6, 7]
  print("${a.take(2)}")
  print("${a.take(3)}")
  print("${a.take(10)}")
  print("${a.take(0)}")
  print("${a.take(-1)}")
  let e: Array[Int] = Array.new()
  print("${e.take(2)}")
  // The array taken from is left as it was.
  let b = ["x", "y", "z"]
  let first = b.take(1)
  print("${b}")
  print("${first.push("w")}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "[5, 6]",
            "[5, 6, 7]",
            "[5, 6, 7]",
            "[]",
            "[]",
            "[]",
            r#"["x", "y", "z"]"#,
            r#"["x", "w"]"#
        ]
    );
}

#[test]
fn window_gives_the_n_from_a_place() {
    let src = r#"
pub fn main() with Stdio {
  let a = [10, 11, 12, 13, 14]
  print("${a.window(1, 2)}")
  print("${a.window(0, 5)}")
  // Fewer near the end, none past it.
  print("${a.window(3, 10)}")
  print("${a.window(5, 2)}")
  print("${a.window(99, 2)}")
  // A start below 0 counts from 0; no elements for n <= 0.
  print("${a.window(-2, 3)}")
  print("${a.window(1, 0)}")
  print("${a.window(1, -1)}")
  let e: Array[Int] = Array.new()
  print("${e.window(0, 2)}")
  // The array a window is taken from is left as it was.
  let b = ["x", "y", "z"]
  let mid = b.window(1, 1)
  print("${b}")
  print("${mid.push("w")}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "[11, 12]",
            "[10, 11, 12, 13, 14]",
            "[13, 14]",
            "[]",
            "[]",
            "[10, 11, 12]",
            "[]",
            "[]",
            "[]",
            r#"["x", "y", "z"]"#,
            r#"["y", "w"]"#
        ]
    );
}

#[test]
fn sum_by_adds_each_group_in_one_pass() {
    let src = r#"
struct Row { name: String, cat: Int, value: Int }

fn by_cat(r: Row) -> Int = r.cat

pub fn main() with Stdio {
  let rows = [
    Row { name: "a", cat: 0, value: 3 },
    Row { name: "b", cat: 2, value: 4 },
    Row { name: "c", cat: 0, value: 5 },
    Row { name: "d", cat: 7, value: 100 },
    Row { name: "e", cat: -1, value: 100 },
  ]
  print("${rows.sum_by(3, by_cat, fn(r: Row) -> Int { r.value })}")
  // A count is a sum of ones.
  print("${rows.sum_by(3, by_cat, fn(r: Row) -> Int { 1 })}")
  print("${rows.sum_by(0, by_cat, fn(r: Row) -> Int { r.value })}")
  print("${rows.sum_by(-2, by_cat, fn(r: Row) -> Int { r.value })}")
  // A closure that reads the fields does as the named function does.
  print("${rows.sum_by(3, fn(r: Row) -> Int { r.cat }, fn(r: Row) -> Int { r.value * 2 })}")
}
"#;
    assert_eq!(
        lines(src),
        ["[8, 0, 4]", "[2, 0, 1]", "[]", "[]", "[16, 0, 8]"]
    );
}

#[test]
fn sum_by_calls_each_function_once_per_element_in_order() {
    let src = r#"
pub fn main() with Stdio {
  let sums = [10, 21, 32].sum_by(2,
    fn(x: Int) -> Int { print("key ${x}"); x % 2 },
    fn(x: Int) -> Int { print("value ${x}"); x })
  print("${sums}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "key 10", "value 10", "key 21", "value 21", "key 32", "value 32", "[42, 21]"
        ]
    );
}
