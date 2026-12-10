//! A generic call whose capability variables no argument fixes takes them
//! from the type it is expected to have (SPEC §5): a `let`'s type, or the
//! parameter it is passed to.
mod common;

use common::{compile_err, printed};

const SAME: &str = r#"
fn twice[e](x: Int, next: fn(Int) -> Int with e) -> Int with e = next(next(x))

fn same[e](m: fn(Int, fn(Int) -> Int with e) -> Int with e) -> fn(Int, fn(Int) -> Int with e) -> Int with e = m

fn loud(x: Int) -> Int with Stdio {
  print(x)
  x + 1
}

fn take(f: fn(Int, fn(Int) -> Int with Stdio) -> Int with Stdio) -> Int with Stdio = f(10, loud)
"#;

#[test]
fn a_let_type_binds_the_variables() {
    let src = format!(
        "{SAME}\npub fn main() with Stdio {{\n  let f: fn(Int, fn(Int) -> Int with Stdio) -> Int with Stdio = same(twice)\n  print(f(1, loud))\n}}"
    );
    assert_eq!(printed(&src), vec![1, 2, 3]);
}

#[test]
fn a_parameter_type_binds_the_variables() {
    let src = format!("{SAME}\npub fn main() with Stdio {{\n  print(take(same(twice)))\n}}");
    assert_eq!(printed(&src), vec![10, 11, 12]);
}

#[test]
fn without_an_expected_type_the_result_is_pure() {
    let err = compile_err(&format!(
        "{SAME}\npub fn main() with Stdio {{\n  let f = same(twice)\n  print(f(1, loud))\n}}"
    ));
    assert!(err.contains("type mismatch"), "{err}");
}
