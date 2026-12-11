//! The small methods a port from Go wanted: `Int.abs`, and `and_then`, `or` and `unwrap_or_else` on Option and Result.

use ayu::{compile, runtime::run};

fn wasm(src: &str) -> Vec<u8> {
    let wasm = compile(src).unwrap_or_else(|e| panic!("compile error: {e}"));
    wasmparser::validate(&wasm).expect("generated module must validate");
    wasm
}

fn printed(src: &str) -> Vec<ayu::runtime::Value> {
    run(&wasm(src), "main", &[], false).unwrap().1.output
}

fn lines(src: &str) -> Vec<String> {
    printed(src).iter().map(|v| v.to_string()).collect()
}

// The small methods a port from Go wanted: `Int.abs`, and `and_then`, `or`
// and `unwrap_or_else` on Option and Result.
#[test]
fn option_result_and_int_helpers() {
    let src = r#"
fn half(n: Int) -> Option[Int] = if n % 2 == 0 { Some(n / 2) } else { None }
fn parse(s: String) -> Result[Int, String] = s.to_int().ok_or("not a number: ${s}")

pub fn main() with Stdio {
  print("${(-5).abs()} ${7.abs()} ${Some(8).and_then(half)} ${Some(3).and_then(half)} ${None.or(Some(1))} ${Some(2).or(Some(1))}")
  print("${None.unwrap_or_else(fn() -> Int { 42 })} ${parse("4").and_then(fn(n: Int) -> Result[Int, String] { Ok(n * 2) })} ${parse("x").and_then(fn(n: Int) -> Result[Int, String] { Ok(n) })} ${parse("x").unwrap_or_else(fn(e: String) -> Int { e.len() })}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "5 7 Some(4) None Some(1) Some(2)",
            r#"42 Ok(8) Err("not a number: x") 15"#
        ]
    );
}
