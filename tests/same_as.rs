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
        failures(CLAMP)[0],
        (
            "at the top".to_string(),
            "not the same at 6:3: 'clamp' gave another result than 'clamp_reference' does for its arguments".to_string()
        )
    );
}

#[test]
fn a_build_runs_only_the_function() {
    assert_eq!(call(CLAMP, "clamp", &[100]), Some(99));
    // The reference is not compiled into the build: its body is a stub,
    // and the name section does not name it.
    let wasm = ayu::compile(CLAMP).unwrap();
    assert_eq!(body_size(&wasm, "clamp_reference"), None);
    assert!(body_size(&wasm, "clamp").is_some_and(|n| n > 4));
}

/// The size of the body of the function named `name` in a module, if one is.
fn body_size(wasm: &[u8], name: &str) -> Option<usize> {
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
    index.map(|i| sizes[(i - imported) as usize])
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

/// `ayu test` compares the two on inputs of its own, with no test written:
/// a `for` test (SPEC §12.2) of the inputs the `requires` allows.
#[test]
fn ayu_test_compares_them_on_inputs_of_its_own() {
    let src = r#"
fn abs_diff_reference(a: Int, b: Int) -> Int
  requires a >= 0 && b >= 0
= if a > b { a - b } else { b - a }

fn abs_diff(a: Int, b: Int) -> Int
  requires a >= 0 && b >= 0
  same as abs_diff_reference
{
  let d = a - b
  if d < 0 { 0 - d } else { d }
}

fn clamp_reference(x: Int) -> Int = if x < 0 { 0 } else if x > 100 { 100 } else { x }

fn clamp(x: Int) -> Int
  same as clamp_reference
= if x < 0 { 0 } else if x >= 100 { 99 } else { x }

fn half_reference(x: Float32) -> Float32 = x / 2.0

// NaN for NaN: the same result, though not equal.
fn half(x: Float32) -> Float32
  same as half_reference
= x * 0.5

struct Opaque { n: Int }

fn get_reference(o: Opaque) -> Int = o.n

// No `Arbitrary` for `Opaque`: no inputs, so no test.
fn get(o: Opaque) -> Int
  same as get_reference
= o.n
"#;
    let wasm = ayu::compile_tests(src).unwrap();
    let results: Vec<(String, Option<String>, Option<Vec<String>>)> =
        ayu::runtime::run_tests(&wasm, "")
            .into_iter()
            .map(|r| (r.name, r.failure, r.generated.map(|g| g.inputs)))
            .collect();
    assert_eq!(
        results,
        [
            ("same as abs_diff_reference: abs_diff".to_string(), None, Some(vec![])),
            (
                "same as clamp_reference: clamp".to_string(),
                Some("not the same at 17:3: 'clamp' gave another result than 'clamp_reference' does for its arguments".to_string()),
                Some(vec!["x = 100".to_string()])
            ),
            ("same as half_reference: half".to_string(), None, Some(vec![])),
        ]
    );
}
