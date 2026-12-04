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

/// (what, outcome) for each goal, in source order, but for the proofs that
/// arithmetic does not overflow.
fn goals(src: &str) -> Option<Vec<(String, Outcome)>> {
    if !has_z3() {
        eprintln!("z3 is not installed; skipping");
        return None;
    }
    let prog = ayu::check(src).unwrap_or_else(|e| panic!("{e}"));
    let goals: Vec<Goal> = verify(&prog).unwrap();
    Some(
        goals
            .into_iter()
            .filter(|g| !(g.overflow && g.outcome == Outcome::Proved))
            .map(|g| (g.what, g.outcome))
            .collect(),
    )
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
    // `-x` wraps around for the smallest Int, so the verifier counts on it
    // not overflowing, and that is what fails.
    assert_eq!(
        g,
        vec![
            ("ensures result >= 0".into(), Outcome::Proved),
            (
                "`-` does not overflow".into(),
                refuted(&[("x", "-9223372036854775808")])
            ),
        ]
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
fn proves_loops_with_invariants() {
    let Some(g) = goals(
        "fn sum_to(n: Int) -> Int
  requires n >= 0 && n <= 1000000
  ensures result == n * (n + 1) / 2
{
  var i = 0
  var s = 0
  while i < n
    invariant 0 <= i && i <= n
    invariant s == i * (i + 1) / 2
    decreases n - i
  {
    i = i + 1
    s = s + i
  }
  s
}
",
    ) else {
        return;
    };
    let what: Vec<&str> = g.iter().map(|(w, _)| w.as_str()).collect();
    assert_eq!(
        what,
        [
            "ensures result == n * (n + 1) / 2",
            "invariant 0 <= i && i <= n: on entry",
            "invariant 0 <= i && i <= n: kept by each pass",
            "invariant s == i * (i + 1) / 2: on entry",
            "invariant s == i * (i + 1) / 2: kept by each pass",
            "decreases n - i: at least 0",
            "decreases n - i: goes down",
        ]
    );
    assert!(g.iter().all(|(_, o)| *o == Outcome::Proved), "{g:?}");
}

#[test]
fn finds_broken_loop_clauses() {
    let Some(g) = goals(
        "fn up(n: Int) -> Int {
  var i = 0
  while i < n invariant i < 3 { i = i + 1 }
  i
}
fn down(n: Int) -> Int
  requires n >= 0
{
  var i = 0
  while i < n invariant i >= 0 decreases i { i = i + 1 }
  i
}
",
    ) else {
        return;
    };
    assert_eq!(g[0], ("invariant i < 3: on entry".into(), Outcome::Proved));
    assert_eq!(
        g[1],
        (
            "invariant i < 3: kept by each pass".into(),
            refuted(&[("n", "3")])
        )
    );
    assert!(
        matches!(&g[4], (w, Outcome::Proved) if w == "decreases i: at least 0"),
        "{g:?}"
    );
    assert!(
        matches!(&g[5], (w, Outcome::Refuted(_)) if w == "decreases i: goes down"),
        "{g:?}"
    );
}

#[test]
fn without_an_invariant_a_loop_forgets() {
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
    // Past the loop only `i >= n` is known.
    assert!(
        matches!(&g[..], [(w, Outcome::Refuted(_))] if w == "ensures result == n"),
        "{g:?}"
    );
}

#[test]
fn match_on_enums_with_guards() {
    let Some(g) = goals(
        "fn get_or(o: Option[Int], d: Int) -> Int
  requires d >= 0
  ensures result >= 0
= match o {
  Some(x) if x >= 0 => x
  _ => d
}
fn get(o: Option[Int]) -> Int
  ensures result >= 0
= match o {
  Some(x) => x
  None => 0
}
fn head(xs: List[Int]) -> Int
  requires match xs { Cons(h, _) => h > 0, Nil => false }
  ensures result > 0
= match xs {
  Cons(h, _) => h
  Nil => 1
}
fn second(xs: List[Int]) -> Int
  ensures result != 7
= match xs {
  Cons(_, Cons(b, _)) => b
  _ => 0
}
",
    ) else {
        return;
    };
    assert_eq!(
        g,
        vec![
            ("ensures result >= 0".into(), Outcome::Proved),
            ("ensures result >= 0".into(), refuted(&[("o", "Some(-1)")])),
            ("ensures result > 0".into(), Outcome::Proved),
            (
                "ensures result != 7".into(),
                refuted(&[("xs", "Cons(0, Cons(7, Nil))")])
            ),
        ]
    );
}

#[test]
fn structs_and_tuples() {
    let Some(g) = goals(
        "struct Span { lo: Int, hi: Int }
fn make(a: Int, b: Int) -> Span
  ensures result.lo <= result.hi
= if a <= b { Span { lo: a, hi: b } } else { Span { lo: b, hi: a } }
fn width(s: Span) -> Int
  requires s.lo <= s.hi
  ensures result >= 0
= s.hi - s.lo
fn swap(p: (Int, Bool)) -> (Bool, Int)
  ensures result.1 == p.0
= (p.1, p.0)
",
    ) else {
        return;
    };
    assert_eq!(
        g[0],
        ("ensures result.lo <= result.hi".into(), Outcome::Proved)
    );
    assert_eq!(g[1], ("ensures result >= 0".into(), Outcome::Proved));
    // `hi - lo` overflows when they are far apart.
    assert!(
        matches!(&g[2], (w, Outcome::Refuted(v)) if w == "`-` does not overflow"
            && v[0].1.starts_with("Span { lo: ")),
        "{g:?}"
    );
    assert_eq!(g[3], ("ensures result.1 == p.0".into(), Outcome::Proved));
}

#[test]
fn values_in_enums_are_64_bit() {
    let Some(g) = goals(
        "fn sum2(xs: List[Int]) -> Int
  requires match xs { Cons(a, Cons(b, _)) => a >= 0 && b <= 0, _ => true }
  ensures result <= 9223372036854775807
= match xs {
  Cons(a, Cons(b, _)) => a + b
  _ => 0
}
",
    ) else {
        return;
    };
    assert!(g.iter().all(|(_, o)| *o == Outcome::Proved), "{g:?}");
}

#[test]
fn leaves_what_it_cannot_model_unchecked() {
    let Some(g) = goals(
        "fn tag(x: Int) -> Int
  ensures result >= 2
= (fn(y: Int) -> Int { y })(x) + 2
",
    ) else {
        return;
    };
    assert_eq!(
        g,
        vec![(
            "ensures result >= 2".into(),
            Outcome::Unchecked("the verifier does not handle closures yet".into())
        )]
    );
}

#[test]
fn list_lengths_follow_the_list() {
    let Some(g) = goals(
        "fn count(xs: List[Int]) -> Int
  ensures result == xs.len()
= match xs {
  Cons(_, t) => 1 + count(t),
  Nil => 0,
}
fn push(x: Int, xs: List[Int]) -> List[Int]
  ensures result.len() == xs.len() + 1
= Cons(x, xs)
fn short(xs: List[Int]) -> Int
  ensures result < 2
= xs.len()
",
    ) else {
        return;
    };
    // `1 + count(t)` cannot overflow: a list has fewer than 2^32 elements.
    assert_eq!(
        g[..2],
        [
            ("ensures result == xs.len()".into(), Outcome::Proved),
            (
                "ensures result.len() == xs.len() + 1".into(),
                Outcome::Proved
            ),
        ]
    );
    let Outcome::Refuted(cx) = &g[2].1 else {
        panic!("{g:?}")
    };
    // A list of two or more.
    assert!(cx[0].1.matches("Cons(").count() >= 2, "{cx:?}");
}

#[test]
fn strings() {
    let Some(g) = goals(
        r#"fn greet(name: String) -> String
  ensures result.len() == name.len() + 7
  ensures result.starts_with("hello, ")
= "hello, " + name
fn label(n: Int, ok: Bool) -> String
  ensures result.len() >= 5
= "n=${n} ${ok}"
fn same(a: String, b: String) -> Bool
  ensures result == (b == a)
= a == b
fn trimmed(s: String) -> Int
  ensures result >= 0
= s.len() - s.trim().len()
fn nonempty(s: String) -> Int
  requires s == "a\" (x)"
  ensures result != 6
= s.len()
"#,
    ) else {
        return;
    };
    // The counterexample is a string, written as Ayu writes it.
    assert_eq!(
        g,
        vec![
            (
                "ensures result.len() == name.len() + 7".into(),
                Outcome::Proved
            ),
            (
                "ensures result.starts_with(\"hello, \")".into(),
                Outcome::Proved
            ),
            ("ensures result.len() >= 5".into(), Outcome::Proved),
            ("ensures result == (b == a)".into(), Outcome::Proved),
            ("ensures result >= 0".into(), Outcome::Proved),
            (
                "ensures result != 6".into(),
                refuted(&[("s", "\"a\\\" (x)\"")])
            ),
        ]
    );
}

#[test]
fn goal_parts() {
    let goal = |what: &str| Goal {
        func: "f".into(),
        what: what.into(),
        overflow: false,
        site: None,
        span: Default::default(),
        outcome: Outcome::Proved,
    };
    assert_eq!(
        goal("ensures result >= 0").parts(),
        ("ensures", None, "result >= 0", None)
    );
    assert_eq!(
        goal("'clamp' requires lo <= hi").parts(),
        ("requires", Some("clamp"), "lo <= hi", None)
    );
    assert_eq!(
        goal("invariant s == i * (i + 1) / 2: kept by each pass").parts(),
        (
            "invariant",
            None,
            "s == i * (i + 1) / 2",
            Some("kept by each pass")
        )
    );
    assert_eq!(
        goal("decreases n - i: goes down").parts(),
        ("decreases", None, "n - i", Some("goes down"))
    );
    assert_eq!(
        goal("`*` does not overflow").parts(),
        ("overflow", None, "*", None)
    );
    assert_eq!(goal("assert_eq").parts(), ("assert_eq", None, "", None));
}

/// `ayu check --json --verify`: what an AI filling in holes reads.
#[test]
fn json_report() {
    if !has_z3() {
        return;
    }
    let src = "fn abs(x: Int) -> Int
  ensures result >= 0
= if x < 0 { -x } else { x }
fn neg(x: Int) -> Int
  ensures result <= 0
= ?todo
";
    let result = ayu::check(src);
    let goals = verify(result.as_ref().unwrap());
    let json = ayu::holes::json_with("x.ayu", &result, Some(&goals));
    assert!(
        json.contains(r#""verified":{"proved":1,"might_fail":1,"unchecked":1}"#),
        "{json}"
    );
    assert!(
        json.contains(r#"{"function":"abs","kind":"overflow","callee":null,"clause":"-","part":null,"line":3,"col":14,"outcome":"might_fail","counterexample":[{"name":"x","value":"-9223372036854775808"}]}"#),
        "{json}"
    );
    assert!(
        json.contains(r#""kind":"ensures","callee":null,"clause":"result <= 0","part":null,"line":5,"col":3,"outcome":"unchecked","reason":"the verifier does not handle holes yet"}"#),
        "{json}"
    );
    assert!(json.contains(r#""holes":[{"name":"todo""#), "{json}");
}

/// `ayu build --verify`: the checks a proof covers go, the others stay.
#[test]
fn proved_checks_are_left_out() {
    if !has_z3() {
        return;
    }
    let src = "fn inner(x: Int) -> Int
  requires x >= 0 && x < 1000
  ensures result >= 1
= x + 1
pub fn guarded(x: Int) -> Int = if x >= 0 && x < 1000 { inner(x) } else { 1 }
fn strict(x: Int) -> Int
  requires x > 0
= x
pub fn unguarded(x: Int) -> Int = strict(x)
pub fn exported(x: Int) -> Int
  requires x > 0
= x
";
    let mut prog = ayu::check(src).unwrap();
    let goals = verify(&prog).unwrap();
    let (erased, all) = ayu::verify::erase_proved(&mut prog, &goals);
    // `inner`'s two clauses go. (Without `x < 1000`, `x + 1` might
    // overflow, and `inner` would keep both.) `strict`'s `requires` stays: `unguarded`
    // does not prove it. `exported` is called from outside.
    assert_eq!((erased, all), (2, 4));
    let wasm = ayu::generate(&prog);
    let run = |name: &str, x: i64| ayu::runtime::run(&wasm, name, &[x], false);
    assert_eq!(run("guarded", 4).unwrap().0, Some(5));
    let err = run("unguarded", -1).unwrap_err().to_string();
    assert!(err.contains("precondition failed"), "{err}");
    let err = run("exported", -1).unwrap_err().to_string();
    assert!(err.contains("precondition failed"), "{err}");
}

#[test]
fn the_preludes_contracts_are_known() {
    let Some(g) = goals(
        "fn doubled(xs: List[Int]) -> List[Int]
  ensures result.len() == xs.len()
= xs.map(fn(x: Int) -> Int { x * 2 })
fn snoc(xs: List[Int]) -> List[Int]
  ensures result.len() == xs.len() + 1
= xs.reverse().append(0)
fn first(xs: List[Int]) -> Int
  requires xs.len() > 0
= match xs.get(0) {
  Some(v) => v,
  None => {
    assert(false)
    0
  },
}
fn pairs(xs: List[Int], ys: List[Bool]) -> Int
  requires xs.len() == ys.len()
  ensures result == xs.len()
= xs.zip(ys).len()
fn words(s: String) -> Int
  ensures result >= 1
= s.split(\" \").len()
fn kept(xs: List[Int]) -> Int
  ensures result == xs.len()
= xs.filter(fn(x: Int) -> Bool { x > 0 }).len()
",
    ) else {
        return;
    };
    let (last, proved) = g.split_last().unwrap();
    assert!(proved.iter().all(|(_, o)| *o == Outcome::Proved), "{g:?}");
    assert_eq!(proved.len(), 5);
    // `filter` may drop elements: only `<=` is known.
    assert_eq!(last.0, "ensures result == xs.len()");
    assert!(matches!(last.1, Outcome::Refuted(_)), "{g:?}");
}

#[test]
fn arrays_index_checks_and_contents() {
    let Some(g) = goals(
        "fn first(a: Array[Int]) -> Int
  requires a.len() > 0
= a.at(0)

fn second(a: Array[Int]) -> Int = a.at(1)

fn swap(a: Array[Int], i: Int, j: Int) -> Array[Int]
  requires 0 <= i && i < a.len() && 0 <= j && j < a.len()
  ensures result.len() == a.len() && result.at(i) == a.at(j)
{
  let x = a.at(i)
  a.set(i, a.at(j)).set(j, x)
}

fn pushed(a: Array[String]) -> String
  ensures result == \"x\"
{
  let b = a.push(\"x\").push(\"y\").pop()
  b.at(b.len() - 1)
}

fn emptied() -> Int
  ensures result == 0
{
  let e: Array[Int] = Array.new()
  e.pop().len()
}
",
    ) else {
        return;
    };
    let at = "'at' requires 0 <= index < len()".to_string();
    let set = "'set' requires 0 <= index < len()".to_string();
    assert_eq!(
        g,
        vec![
            (at.clone(), Outcome::Proved),
            (at.clone(), refuted(&[("a", "[]")])),
            (
                "ensures result.len() == a.len() && result.at(i) == a.at(j)".into(),
                Outcome::Proved
            ),
            (at.clone(), Outcome::Proved),
            (set.clone(), Outcome::Proved),
            (at.clone(), Outcome::Proved),
            (set, Outcome::Proved),
            ("ensures result == \"x\"".into(), Outcome::Proved),
            (at, Outcome::Proved),
            ("ensures result == 0".into(), Outcome::Proved),
        ]
    );
}

#[test]
fn arrays_in_structs_and_counterexamples() {
    let Some(g) = goals(
        "struct Stack { items: Array[Option[Int]], top: Int }

fn peek(s: Stack) -> Option[Int]
  requires s.items.len() > 0
= s.items.at(s.items.len() - 1)

fn grid(rows: Array[Array[Int]]) -> Int
  requires rows.len() > 0
= rows.at(0).len()

fn bad(s: Stack) -> Option[Int] = s.items.at(s.top)
",
    ) else {
        return;
    };
    let at = "'at' requires 0 <= index < len()".to_string();
    assert_eq!(g[0], (at.clone(), Outcome::Proved));
    assert_eq!(g[1], (at.clone(), Outcome::Proved));
    // The solver's model shares parts with `let`; the value reads as Ayu.
    let Outcome::Refuted(values) = &g[2].1 else {
        panic!("{g:?}");
    };
    assert!(values[0].1.starts_with("Stack { items: ["), "{values:?}");
}

#[test]
fn bytes_are_arrays_of_bytes() {
    let Some(g) = goals(
        "fn byte(b: Bytes, i: Int) -> Int
  requires 0 <= i && i < b.len()
  ensures 0 <= result && result <= 255
= b.at(i)

fn put(b: Bytes, x: Int) -> Bytes = b.push(x)

fn bump(b: Bytes) -> Bytes
  requires b.len() > 0
= b.set(0, b.at(0) % 256)

fn size(s: String) -> Int
  ensures result == s.len()
= s.to_bytes().len()
",
    ) else {
        return;
    };
    let at = "'at' requires 0 <= index < len()".to_string();
    assert_eq!(
        g,
        vec![
            (
                "ensures 0 <= result && result <= 255".into(),
                Outcome::Proved
            ),
            (at.clone(), Outcome::Proved),
            (
                "'push' requires 0 <= byte <= 255".into(),
                refuted(&[("b", "[]"), ("x", "256")])
            ),
            (
                "'set' requires 0 <= index < len() && 0 <= byte <= 255".into(),
                Outcome::Proved
            ),
            (at, Outcome::Proved),
            ("ensures result == s.len()".into(), Outcome::Proved),
        ]
    );
}
