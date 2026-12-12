//! A module writes each function type once: functions of the same
//! signature share it, and a module of many functions has few types.

use std::collections::HashSet;

fn types_of(wasm: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        if let wasmparser::Payload::TypeSection(reader) = payload.unwrap() {
            for group in reader {
                for ty in group.unwrap().into_types() {
                    out.push(format!("{:?}", ty.composite_type));
                }
            }
        }
    }
    out
}

#[test]
fn each_function_type_is_written_once() {
    // Many functions of a few signatures, and closures of one.
    let src = r#"
fn a(x: Int) -> Int = x + 1
fn b(x: Int) -> Int = x * 2
fn c(x: Int) -> Int = x - 3
fn d(s: String) -> Int = s.len()
fn e(s: String) -> Int = s.len() + 1
fn twice(f: fn(Int) -> Int, x: Int) -> Int = f(f(x))

pub fn main() with Stdio {
  let n = a(1) + b(2) + c(3) + d("x") + e("yz")
  let k = 4
  print(twice(fn(x: Int) -> Int { x + k }, n))
  print(twice(a, n))
}
"#;
    let wasm = ayu::compile(src).unwrap();
    let types = types_of(&wasm);
    let unique: HashSet<&String> = types.iter().collect();
    assert_eq!(
        unique.len(),
        types.len(),
        "a type is written twice: {types:#?}"
    );
}

#[test]
fn a_page_has_far_fewer_types_than_functions() {
    // (Its `ayu.toml` turns `markup` on; here the file does.)
    let src = format!(
        "@experimental(markup)\n{}",
        std::fs::read_to_string("examples/todo/main.ayu").unwrap()
    );
    let wasm = ayu::compile(&src).unwrap();
    let functions = wasmparser::Parser::new(0)
        .parse_all(&wasm)
        .find_map(|p| match p.unwrap() {
            wasmparser::Payload::FunctionSection(r) => Some(r.count()),
            _ => None,
        })
        .unwrap();
    let types = types_of(&wasm).len() as u32;
    assert!(
        types * 4 < functions,
        "{types} types for {functions} functions"
    );
}
