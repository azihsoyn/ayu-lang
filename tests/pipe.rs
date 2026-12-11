// `|>` is the loosest operator, so an operator on its right side takes the
// function as its operand; no operator gives a function, so the parser says
// what was meant.
mod common;
use common::*;

#[test]
fn an_operator_on_the_right_of_a_pipe_is_named() {
    let err = compile_err(
        "fn double(x: Int) -> Int = x * 2\npub fn main() with Stdio { print(\"${3 |> double == 6}\") }",
    );
    assert!(
        err.contains("the right side of `|>` is a function, and `|>` is looser than `==`; write `(x |> f) == y`"),
        "{err}"
    );
}

#[test]
fn a_pipe_in_parentheses_compares() {
    let src = "fn double(x: Int) -> Int = x * 2\npub fn main() with Stdio { print(\"${(3 |> double) == 6} ${1 + 2 |> double}\") }";
    assert_eq!(
        printed(src)
            .iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>(),
        ["true 6"]
    );
}
