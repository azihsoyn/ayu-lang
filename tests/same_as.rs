//! `same as f` (SPEC §7, "`same as`"): the function gives what `f` gives.
//! The verifier proves it where it can; `ayu test` runs both at each call;
//! a build runs only the function.
mod common;

use common::{call, compile_err, failures};

const CLAMP: &str = r#"
fn clamp_reference(x: Int) -> Int = if x < 0 { 0 } else if x > 100 { 100 } else { x }

// Wrong at 100.
pub fn clamp(x: Int) -> Int
  same as clamp_reference
= if x < 0 { 0 } else if x >= 100 { 99 } else { x }

test "below" {
  assert_eq(clamp(-5), 0)
}

test "at the top" {
  assert_eq(clamp(100), 99)
}
"#;

#[test]
fn a_test_runs_both_at_each_call() {
    assert_eq!(
        failures(CLAMP),
        [(
            "at the top".to_string(),
            "not the same at 6:3: 'clamp' gave another result than 'clamp_reference' does for its arguments".to_string()
        )]
    );
}

#[test]
fn a_build_runs_only_the_function() {
    assert_eq!(call(CLAMP, "clamp", &[100]), Some(99));
    // The reference is not compiled into the build: its body is a stub.
    let wasm = ayu::compile(CLAMP).unwrap();
    assert!(body_size(&wasm, "clamp_reference") <= 4);
    assert!(body_size(&wasm, "clamp") > 4);
}

/// The size of the body of the function named `name` in a module.
fn body_size(wasm: &[u8], name: &str) -> usize {
    use wasmparser::{Name, Parser, Payload};
    let mut imported = 0;
    let mut sizes = Vec::new();
    let mut index = None;
    for payload in Parser::new(0).parse_all(wasm) {
        match payload.unwrap() {
            Payload::ImportSection(r) => imported = r.count(),
            Payload::CodeSectionEntry(body) => {
                let r = body.range();
                sizes.push((r.end - r.start) as usize)
            }
            Payload::CustomSection(c) => {
                if let wasmparser::KnownCustom::Name(names) = c.as_known() {
                    for n in names {
                        if let Ok(Name::Function(map)) = n {
                            for f in map {
                                let f = f.unwrap();
                                if f.name == name {
                                    index = Some(f.index);
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    sizes[(index.expect("the function is named") - imported) as usize]
}

#[test]
fn it_names_a_function_like_this_one() {
    let err = |src: &str| compile_err(&format!("fn r(x: Int) -> Int = x\n{src}\n"));
    assert!(
        err("fn f(x: Int) -> Int\n  same as nope\n= x").contains("3:11: unknown function 'nope'"),
    );
    assert!(
        err("fn f(x: Int) -> Int\n  same as f\n= x")
            .contains("'f' is this function; `same as` names another")
    );
    assert!(
        err("fn f(x: Int, y: Int) -> Int\n  same as r\n= x").contains(
            "'r' takes and gives (Int) -> Int, and this function (Int, Int) -> Int; `same as` needs the same parameters and result"
        )
    );
    assert!(
        err("fn f(x: Int) -> Int with Stdio\n  same as r\n= x")
            .contains("`same as` compares functions without capabilities")
    );
    assert!(
        err("fn f[T](x: T) -> T\n  same as r\n= x")
            .contains("`same as` is not yet for generic functions")
    );
}
