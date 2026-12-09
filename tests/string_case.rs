//! `String.to_upper()` and `to_lower()` (SPEC §4): ASCII only, as `Char`'s.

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
fn case_mapping_is_ascii_only() {
    let src = r#"
pub fn main() with Stdio {
  print("Hello, World! 123".to_upper())
  print("Hello, World! 123".to_lower())
  print("ÉcoleΣ 鮎 nRT".to_upper())
  print("ÉcoleΣ 鮎 NRT".to_lower())
  print("${"".to_upper().len()}")
  print("${"INF".to_lower() == "inf"}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "HELLO, WORLD! 123",
            "hello, world! 123",
            "ÉCOLEΣ 鮎 NRT",
            "ÉcoleΣ 鮎 nrt",
            "0",
            "true",
        ]
    );
}
