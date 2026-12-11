// A function type's `with` takes the capabilities after it, commas
// included: where that is not what was meant, the error says to put the
// function type in parentheses.
mod common;
use common::*;

#[test]
fn a_type_after_a_comma_in_a_with_list_is_named() {
    let err = compile_err(
        "fn one() -> Int with Stdio = 1\nfn pair() -> (fn() -> Int with Stdio, Int) = (one, 2)\npub fn main() with Stdio { print(pair().1) }",
    );
    assert!(err.contains("unknown capability 'Int'"), "{err}");
    assert!(
        err.contains(
            "if 'Int' is a type, put the fn type in parentheses, as in `(fn() -> Int with Stdio)`"
        ),
        "{err}"
    );
}

#[test]
fn in_parentheses_the_list_ends() {
    let src = "fn one() -> Int with Stdio = 1\nfn pair() -> ((fn() -> Int with Stdio), Int) = (one, 2)\npub fn main() with Stdio { print(pair().1) }";
    assert_eq!(
        printed(src)
            .iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>(),
        ["2"]
    );
}

#[test]
fn the_with_of_a_returned_function_is_named() {
    let err = compile_err(
        "fn make() -> fn() -> Int with Stdio {\n  print(\"making\")\n  fn() { 1 }\n}\npub fn main() with Stdio { print(make()()) }",
    );
    assert!(
        err.contains("the `with` after `-> fn(...)` is the returned function's; for 'make' itself, put the function type in parentheses: `-> (fn(...) -> T) with Stdio`"),
        "{err}"
    );
}
