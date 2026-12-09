//! Alternatives in a `match` arm (SPEC §7).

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

fn compile_err(src: &str) -> String {
    compile(src)
        .expect_err("expected a compile error")
        .to_string()
}

// Alternatives in a `match` arm (SPEC §7): one arm for each, so they are
// checked for exhaustiveness as separate arms, and none may bind a name.
#[test]
fn or_patterns() {
    let src = r#"
enum Color { Red, Green, Blue, Other(Int) }

fn warm(c: Color) -> Bool = match c {
  Red | Other(1) | Other(2) => true
  Green |
  Blue => false
  Other(_) => false
}

fn kind(s: String) -> String = match s {
  "a" | "e" | "i" | "o" | "u" => "vowel"
  "" => "empty"
  _ => "other"
}

pub fn main() with Stdio {
  print("${warm(Red)} ${warm(Blue)} ${warm(Other(2))} ${warm(Other(5))} ${kind("e")} ${kind("x")}")
}
"#;
    assert_eq!(lines(src), ["true false true false vowel other"]);
    let err = compile_err("fn f(o: Option[Int]) -> Int = match o {\n  Some(x) | None => 1\n}\n");
    assert!(
        err.contains("an alternative cannot bind a name ('x')"),
        "{err}"
    );
    let err = compile_err("fn f(b: Bool) -> Int = match b {\n  true | true => 1\n}\n");
    assert!(err.contains("not covered: false"), "{err}");
}
