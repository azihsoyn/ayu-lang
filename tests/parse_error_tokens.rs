// A parse error names the token it found as it is written (`'['`, `'='`,
// `'with'`), never by the compiler's own name for it (`LBracket`).
mod common;
use common::*;

#[test]
fn tokens_are_named_as_written() {
    for (src, want) in [
        (
            "pub fn main() with Stdio {\n  let xs = [1, 2, 3]\n  print(xs [0])\n}",
            "expected ')', found '['",
        ),
        (
            "pub fn main() with Stdio {\n  var x = 0\n  x + = 1\n}",
            "expected an expression, found '='",
        ),
        (
            "pub fn main() with Stdio {\n  let x += 1\n}",
            "expected '=', found '+='",
        ),
        (
            "fn f(x: Int) -> Int requires x > 0 with Stdio { x }",
            "found 'with'",
        ),
        (
            "fn f() -> Result[Int, String] {\n  let x = g()\n    ?\n  Ok(x)\n}",
            "found '?'",
        ),
        (
            "pub fn main() with Stdio {\n  let t = t \"x\"\n}",
            "found string \"x\"",
        ),
        (
            "fn f(x: Float) -> Int = match x { 1.5 => 1, _ => 0 }",
            "found float 1.5",
        ),
    ] {
        let err = compile_err(src);
        assert!(err.contains(want), "{src}: {err}");
    }
}
