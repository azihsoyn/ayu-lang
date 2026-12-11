//! A module describes only the sites of the functions it compiles
//! (`ayu:sites`): those of a function nothing calls take no room. A site of
//! an instance of a generic function, or of a closure, is the function's
//! of the source, and keeps its message.
mod common;

use common::run_err;

#[test]
fn a_generic_instance_keeps_its_sites_message() {
    let src = r#"
fn first[T](xs: Array[T]) -> T
  requires xs.len() > 0
= xs.get(0).unwrap_or_else(fn() -> T { first(xs) })

pub fn f(n: Int) -> Int = first(if n > 0 { [n] } else { [] })
"#;
    let err = run_err(src, "f", &[0]);
    assert!(
        err.contains("precondition failed") && err.contains("'first' requires xs.len() > 0"),
        "{err}"
    );
}

#[test]
fn a_closure_keeps_its_sites_message() {
    let src = r#"
pub fn f(n: Int) -> Int {
  let split = fn(x: Int) -> Int { 100 / x }
  split(n)
}
"#;
    let err = run_err(src, "f", &[0]);
    assert!(
        err.contains("division by zero at 3:") && err.contains("'f'"),
        "{err}"
    );
}

#[test]
fn the_sites_of_functions_not_compiled_take_no_room() {
    let wasm = ayu::compile(
        "fn unused(xs: Array[Int]) -> Int {\n  assert(xs.len() > 1000000)\n  xs.at(0) / xs.at(1)\n}\n\npub fn f(n: Int) -> Int = n / 2\n",
    )
    .unwrap();
    let sites = sites(&wasm).unwrap_or_default();
    assert!(!sites.contains("unused"), "{sites}");
}

/// The text of a module's `ayu:sites`, if it has one.
fn sites(wasm: &[u8]) -> Option<String> {
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        if let Ok(wasmparser::Payload::CustomSection(c)) = payload
            && c.name() == "ayu:sites"
        {
            return Some(String::from_utf8_lossy(c.data()).into_owned());
        }
    }
    None
}
