//! `x += v` is `x = x + v`, and so for `-=`, `*=`, `/=` and `%=` (SPEC §5):
//! the parser writes the one as the other, so the checks, the traits and the
//! code are those of the long form.
mod common;
use common::*;

/// The statements `short` and `long` in a function of a `var x: Int`.
fn int(body: &str) -> String {
    format!("pub fn f(a: Int, b: Int) -> Int {{\n  var x = a\n  {body}\n  x\n}}\n")
}

/// What `f(a, b)` gives, or `None` where a check of it fails.
fn got(src: &str, a: i64, b: i64) -> Option<i64> {
    let got = ayu::runtime::run(&wasm(src), "f", &[a, b], false);
    got.ok().and_then(|r| r.0)
}

#[test]
fn each_is_its_long_form() {
    for op in ["+", "-", "*", "/", "%"] {
        for v in ["b", "b + 1", "b - 1 - a", "if a > 3 { b } else { 2 }"] {
            let short = int(&format!("x {op}= {v}"));
            let long = int(&format!("x = x {op} ({v})"));
            for (a, b) in [(7, 2), (-7, 3), (1, 0), (i64::MAX, 2), (0, i64::MIN)] {
                assert_eq!(got(&short, a, b), got(&long, a, b), "{op} {v} {a} {b}");
            }
        }
    }
}

/// `tests/data/op_assign.ayu`, which the two compilers are compared on too.
#[test]
fn it_works_where_a_statement_does() {
    let src = include_str!("data/op_assign.ayu");
    assert_eq!(call(src, "total", &[5]), Some(3 + 5 - 1));
    assert_eq!(call(src, "text", &[3]), Some(6));
    assert_eq!(call(src, "float", &[4]), Some(6));
    assert_eq!(call(src, "lines", &[10]), Some(6));
    assert_eq!(call(src, "money", &[5]), Some(12));
}

#[test]
fn what_it_refuses() {
    for (body, want) in [
        (
            "let y = 1\n  y += 1",
            "cannot assign to 'y' because it was declared with `let`",
        ),
        ("x += { x = 5; 1 }", "`x` is assigned inside `x += ...`"),
        ("x += { x -= 5; 1 }", "`x` is assigned inside `x += ...`"),
        ("x += \"a\"", "String"),
        ("nope += 1", "nope"),
    ] {
        let err = compile_err(&int(body));
        assert!(err.contains(want), "{body}: {err}");
    }
    // Another `x`, of a block inside.
    assert_eq!(call(&int("x += { let x = 5; x }"), "f", &[1, 0]), Some(6));
}

#[test]
fn it_is_formatted_as_an_assignment_is() {
    let got =
        ayu::fmt::format("pub fn f() -> Int {\n  var x = 1\n  x+=2\n  x -=\n      -3\n  x\n}\n")
            .unwrap();
    assert_eq!(
        got,
        "pub fn f() -> Int {\n  var x = 1\n  x += 2\n  x -=\n    -3\n  x\n}\n"
    );
}
