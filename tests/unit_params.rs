//! A parameter of type `()` may be `_` (SPEC §5, parameters as patterns): a
//! callback that is handed nothing says so without naming it.
mod common;

use ayu::runtime::Value;
use common::{compile_err, printed};

#[test]
fn a_unit_parameter_may_be_an_underscore() {
    let src = r#"
fn open(_: ()) -> Int = 1

fn twice(f: fn(()) -> Int) -> Int = f(()) + f(())

pub fn main() with Stdio {
  print(open(()))
  print(twice(fn(_: ()) -> Int { 2 }))
  let pick = fn((a, _): (Int, ())) -> Int { a }
  print(pick((3, ())))
}
"#;
    assert_eq!(
        printed(src),
        vec![Value::Int(1), Value::Int(4), Value::Int(3)]
    );
}

#[test]
fn a_unit_is_still_not_matched_on() {
    let err = compile_err(
        r#"
pub fn f() -> Int = match () { _ => 1 }
"#,
    );
    assert!(err.contains("cannot match on a value of type ()"), "{err}");
}
