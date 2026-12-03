//! `ayu check --verify`: contracts proved, refuted with a counterexample, or
//! left unchecked. These tests need the `z3` command; without it they pass
//! without checking anything.

use ayu::verify::{Goal, Outcome, verify};

fn has_z3() -> bool {
    std::process::Command::new("z3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// (what, outcome) for each goal, in source order.
fn goals(src: &str) -> Option<Vec<(String, Outcome)>> {
    if !has_z3() {
        eprintln!("z3 is not installed; skipping");
        return None;
    }
    let prog = ayu::check(src).unwrap_or_else(|e| panic!("{e}"));
    let goals: Vec<Goal> = verify(&prog).unwrap();
    Some(goals.into_iter().map(|g| (g.what, g.outcome)).collect())
}

fn refuted(values: &[(&str, &str)]) -> Outcome {
    Outcome::Refuted(
        values
            .iter()
            .map(|(n, v)| (n.to_string(), v.to_string()))
            .collect(),
    )
}

#[test]
fn proves_ensures_from_the_body() {
    let Some(g) = goals(
        "fn clamp(x: Int, lo: Int, hi: Int) -> Int
  requires lo <= hi
  ensures lo <= result && result <= hi
{
  if x < lo { return lo }
  if x > hi { hi } else { x }
}
fn max(a: Int, b: Int) -> Int where result >= a && result >= b = if a > b { a } else { b }
",
    ) else {
        return;
    };
    assert_eq!(
        g,
        vec![
            (
                "ensures lo <= result && result <= hi".into(),
                Outcome::Proved
            ),
            ("ensures result >= a && result >= b".into(), Outcome::Proved),
        ]
    );
}

#[test]
fn finds_overflow() {
    let Some(g) = goals(
        "fn abs(x: Int) -> Int
  ensures result >= 0
= if x < 0 { -x } else { x }
",
    ) else {
        return;
    };
    assert_eq!(
        g,
        vec![(
            "ensures result >= 0".into(),
            refuted(&[("x", "-9223372036854775808")])
        )]
    );
}

#[test]
fn checks_calls_against_the_callee_contract() {
    let Some(g) = goals(
        "fn clamp(x: Int, lo: Int, hi: Int) -> Int
  requires lo <= hi
  ensures lo <= result && result <= hi
= if x < lo { lo } else { if x > hi { hi } else { x } }
fn small(x: Int) -> Int
  ensures result <= 10
= clamp(x, 0, 10)
fn wrong(x: Int) -> Int = clamp(x, 10, x)
",
    ) else {
        return;
    };
    assert_eq!(g[1], ("ensures result <= 10".into(), Outcome::Proved));
    assert_eq!(g[2], ("'clamp' requires lo <= hi".into(), Outcome::Proved));
    assert!(
        matches!(&g[3], (w, Outcome::Refuted(v)) if w == "'clamp' requires lo <= hi" && v.len() == 1),
        "{g:?}"
    );
}

#[test]
fn asserts_and_division() {
    let Some(g) = goals(
        "fn half(x: Int) -> Int {
  let y = x / 2
  assert(y * 2 <= x)
  y
}
fn ratio(a: Int, b: Int) -> Int {
  let q = a / b
  assert(b != 0)
  q
}
",
    ) else {
        return;
    };
    // Division truncates: -1 / 2 is 0. Past `a / b`, `b` was not zero.
    assert_eq!(
        g,
        vec![
            ("assert".into(), refuted(&[("x", "-1")])),
            ("assert".into(), Outcome::Proved),
        ]
    );
}

#[test]
fn pure_functions_of_other_types() {
    let Some(g) = goals(
        "fn length(xs: List[Int]) -> Int = match xs {
  Nil => 0
  Cons(_, t) => 1 + length(t)
}
fn same(xs: List[Int]) -> Int
  ensures result == length(xs)
= length(xs)
",
    ) else {
        return;
    };
    assert_eq!(
        g,
        vec![("ensures result == length(xs)".into(), Outcome::Proved)]
    );
}

#[test]
fn leaves_what_it_cannot_model_unchecked() {
    let Some(g) = goals(
        "fn count(n: Int) -> Int
  requires n >= 0
  ensures result == n
{
  var i = 0
  while i < n { i = i + 1 }
  i
}
",
    ) else {
        return;
    };
    assert_eq!(
        g,
        vec![(
            "ensures result == n".into(),
            Outcome::Unchecked("the verifier does not handle loops yet".into())
        )]
    );
}
