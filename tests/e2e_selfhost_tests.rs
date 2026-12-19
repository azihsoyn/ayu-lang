// `ayu test` on the modules that the compiler written in Ayu makes: each test
// passes, fails and prints as it does in the Rust compiler's module.
mod common;
use ayu::runtime::{TestOptions, run_tests_with};
use common::*;

const PLAIN: &str = r#"
fn half(n: Int) -> Int requires n >= 0 = n / 2

test "passes" { assert_eq(half(8), 4) }
test "two sides" { assert_eq(half(8), 5) }
test "asserts" { assert(half(8) == 5) }
test "requires" { assert_eq(half(0 - 8), 4) }
test "prints" with Stdio { print("text ${half(6)}") }
test "divides" { assert_eq(half(8) / half(1), 1) }
"#;

const CASES: &str = r#"
struct Order { id: Int, names: Array[String] }

test "takes an object" with Test {
  each case {
    run case(Order { id: 7, names: ["a", "b"] })
    assert(case_failed() || !case_failed())
  }
  case "passes" (o: Order) { assert_eq(o.names.len(), 2) }
  case "fails" (o: Order) { assert_eq(o.names, ["a"]) }
  case "reads nothing" (_o: Order) { assert(true) }
}

test "takes numbers" {
  each case { run case((3, 2.5)) }
  case "both" (p: (Int, Float)) { assert_eq(p.0.to_float() + p.1, 5.5) }
  case "wrong" (p: (Int, Float)) { assert_eq(p.1, 2.0) }
}

test "an Int" {
  each case { run case(41) }
  case "adds" (n: Int) { assert_eq(n + 1, 42) }
}

test "a Float" {
  each case { run case(1.5) }
  case "adds" (x: Float) { assert_eq(x + 1.0, 2.5) }
}

test "no value" {
  case "first" { assert(true) }
  case "second" { assert_eq(1, 2) }
}

test "around" with Stdio {
  each case {
    print("before")
    run case()
    print("after")
  }
  case "prints" { print("in") }
  case "fails" { assert_eq("a", "b") }
}
"#;

const INPUTS: &str = r#"
fn sorted(xs: Array[Int]) -> Bool {
  var i = 1
  while i < xs.len() {
    if xs.at(i - 1) > xs.at(i) { return false }
    i = i + 1
  }
  true
}

test "reverse" for xs: Array[Int] { assert_eq(xs.reverse().reverse(), xs) }
test "sorted" for xs: Array[Int] { assert(sorted(xs)) }
test "small" for x: Int, s: String { assert(x < 1000 || s.len() > 0) }
test "pairs" for p: (Option[Bool], Char) { assert(p.0 != Some(true)) }
test "cases" {
  each case { run case(3) }
  case "holds" (n: Int) for x: Bool { assert(x || n == 3) }
  case "fails" (n: Int) for x: Int { assert(x < n) }
}
"#;

const HELPERS: &str = r#"
test "sets the environment" with Env, Clock, Test {
  each case {
    set_env("AYU_SELFHOST_FEE", "100")
    start_at(Time.parse_rfc3339("2026-01-31T23:59:00Z").unwrap_or(Time.now()))
    run case(test_id())
  }
  case "reads it" (id: String) {
    assert(id.starts_with("t"))
    assert_eq(env_var("AYU_SELFHOST_FEE"), Some("100"))
  }
  case "the clock" (_id: String) { assert_eq(Time.now().to_rfc3339(), "2026-01-31T23:59:00Z") }
}
test "another test does not see it" with Env { assert_eq(env_var("AYU_SELFHOST_FEE"), None) }
"#;

/// What each test says: its name, why it failed, what it printed and the
/// inputs that were found for it.
fn outcomes(module: &[u8]) -> Vec<String> {
    run_tests_with(module, "", TestOptions::default())
        .into_iter()
        .map(|r| {
            let (name, failure) = (r.name, r.failure);
            format!("{name}: {failure:?} {:?} {:?}", r.output, r.generated)
        })
        .collect()
}

#[test]
fn tests_agree() {
    for (name, src, count) in [
        ("plain", PLAIN, 6),
        ("cases", CASES, 11),
        ("inputs", INPUTS, 6),
        ("helpers", HELPERS, 3),
    ] {
        let made = tests_by_selfhost(name, src);
        wasmparser::validate(&made).expect("generated module must validate");
        let rust = ayu::compile_tests(src).unwrap_or_else(|e| panic!("{name}: {e}"));
        let want = outcomes(&rust);
        assert_eq!(want.len(), count, "{name}: {want:#?}");
        assert_eq!(outcomes(&made), want, "{name}");
    }
}
