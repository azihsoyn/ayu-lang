// Comparisons do not chain: `a < b < c` would compare a Bool with `c`, and
// `a == b == c` reads as what it is not. Comparisons of two strengths
// (`a < b == c < d`) are one way to read, and stay.
mod common;
use common::*;

#[test]
fn ordering_comparisons_do_not_chain() {
    let err = compile_err(
        "pub fn main() with Stdio { let (a, b, c) = (1, 2, 3)\n print(\"${a < b < c}\") }",
    );
    assert!(
        err.contains("comparisons do not chain: write `a < b && b < c`, or put the first in parentheses: `(a < b) < c`"),
        "{err}"
    );
}

#[test]
fn equalities_do_not_chain() {
    let err = compile_err(
        "pub fn main() with Stdio { let (a, b) = (1, 2)\n print(\"${a == b == false}\") }",
    );
    assert!(
        err.contains("comparisons do not chain: write `a == b && b == c`"),
        "{err}"
    );
}

#[test]
fn comparisons_of_two_strengths_and_parentheses_stay() {
    let src = "pub fn main() with Stdio { let (a, b, c, d) = (1, 2, 3, 4)\n print(\"${a < b == c < d} ${(a == b) == false}\") }";
    assert_eq!(
        printed(src)
            .iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>(),
        ["true true"]
    );
}
