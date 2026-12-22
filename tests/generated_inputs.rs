//! `test "name" for x: T { ... }` (SPEC §12.2, "Generated inputs"): inputs
//! made from their types, and a failing one made as small as it can be.
mod common;

use common::check_err;

fn results(src: &str) -> Vec<ayu::runtime::TestResult> {
    let wasm = common::tests_wasm(src);
    ayu::runtime::run_tests(&wasm, "")
}

/// A test's name, failure, the inputs shown for it and how many ran.
type Outcome = (String, Option<String>, Option<Vec<String>>, Option<u64>);

/// The outcome of each test.
fn outcomes(src: &str) -> Vec<Outcome> {
    results(src)
        .into_iter()
        .map(|r| {
            let g = r.generated;
            (
                r.name,
                r.failure,
                g.as_ref().map(|g| g.inputs.clone()),
                g.map(|g| g.runs),
            )
        })
        .collect()
}

#[test]
fn a_test_that_holds_runs_a_hundred_inputs() {
    let src = "test \"reverse\" for xs: Array[Int] {\n  assert_eq(xs.reverse().reverse(), xs)\n}\n\ntest \"plain\" {\n  assert(true)\n}\n";
    assert_eq!(
        outcomes(src),
        [
            ("reverse".to_string(), None, Some(vec![]), Some(100)),
            ("plain".to_string(), None, None, None)
        ]
    );
}

#[test]
fn a_failing_input_is_made_as_small_as_it_can_be() {
    let src = r#"
fn sorted(xs: Array[Int]) -> Bool {
  var i = 1
  while i < xs.len() {
    if xs.at(i - 1) > xs.at(i) { return false }
    i = i + 1
  }
  true
}

test "sorted" for xs: Array[Int] {
  assert(sorted(xs))
}

test "small" for x: Int, s: String {
  assert(x < 1000 || s.len() > 0)
}

test "small floats" for x: Float32 {
  assert(x != x || x < 3.0)
}

test "pairs" for p: (Option[Bool], Char) {
  assert(p.0 != Some(true))
}
"#;
    let inputs: Vec<Option<Vec<String>>> = outcomes(src).into_iter().map(|o| o.2).collect();
    assert_eq!(
        inputs,
        [
            Some(vec!["xs = [1, 0]".to_string()]),
            Some(vec!["x = 1000".to_string(), "s = \"\"".to_string()]),
            Some(vec!["x = 3.0".to_string()]),
            Some(vec!["p = (Some(true), 'a')".to_string()]),
        ]
    );
}

#[test]
fn the_seed_fixes_the_inputs() {
    let src = "test \"t\" for xs: Array[Int] {\n  assert(xs.len() < 3)\n}\n";
    let wasm = common::tests_wasm(src);
    let run = |seed| {
        let options = ayu::runtime::TestOptions {
            seed,
            ..Default::default()
        };
        let r = ayu::runtime::run_tests_with(&wasm, "", options).remove(0);
        (r.failure, r.generated)
    };
    assert_eq!(run(1), run(1));
    assert_eq!(run(1).1.unwrap().inputs, ["xs = [0, 0, 0]"]);
}

#[test]
fn a_program_type_gives_its_own() {
    let src = r#"
struct P {
  a: Int
  b: Int
}

impl Arbitrary for P {
  fn arbitrary() -> P {
    let a = Int.arbitrary()
    P { a, b: Int.arbitrary() }
  }
  fn written(self) -> String = "P { a: ${self.a}, b: ${self.b} }"
}

test "t" for p: P {
  assert(p.a <= p.b || p.a < 5)
}
"#;
    assert_eq!(
        outcomes(src)[0].2,
        Some(vec!["p = P { a: 5, b: 0 }".to_string()])
    );
}

/// The inputs are the prelude's to make, whatever the program calls its own
/// functions.
#[test]
fn a_program_may_have_a_function_of_that_name() {
    let src = r#"
fn gen_input(n: Int) -> Int = n + 1

test "t" for x: Int {
  assert(gen_input(x) != x)
}

test "u" {
  each case { run case() }
  case "c" for x: Int { assert(gen_input(x) != x) }
}
"#;
    let found = outcomes(src);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().all(|o| o.1.is_none()), "{found:?}");
}

#[test]
fn strings_and_chars_are_written_as_a_program_would() {
    let src = "test \"t\" for s: String {\n  assert(!s.contains(\"\\\"\"))\n}\n";
    assert_eq!(outcomes(src)[0].2, Some(vec![r#"s = "\"""#.to_string()]));
}

#[test]
fn bytes_are_written_as_a_program_would() {
    // Mostly printable ASCII, written as text; the smallest is spaces.
    let src = "test \"t\" for b: Bytes {\n  assert(b.len() < 3)\n}\n";
    assert_eq!(
        outcomes(src)[0].2,
        Some(vec![r#"b = "   ".to_bytes()"#.to_string()])
    );
    // Bytes that are not UTF-8 are pushed one by one: the smallest is the
    // first byte that cannot start a character.
    let src = "test \"t\" for b: Bytes {\n  assert(b.decode_utf8().is_some())\n}\n";
    assert_eq!(
        outcomes(src)[0].2,
        Some(vec!["b = Bytes.new().push(128)".to_string()])
    );
}

#[test]
fn errors() {
    assert!(
        check_err("struct P { a: Int }\ntest \"t\" for p: P {\n  assert(p.a > 0)\n}\n").contains(
            "2:14: a `for` test's inputs are made from their types, and P does not implement 'Arbitrary'"
        )
    );
    assert!(
        check_err("bench \"b\" for x: Int {\n}\n")
            .contains("1:11: a bench takes no inputs; only a test does")
    );
}

#[test]
fn only_a_test_has_choices() {
    let src = "pub fn main() -> Int = Int.arbitrary()\n";
    let wasm = ayu::compile(src).unwrap();
    let err = ayu::runtime::run(&wasm, "main", &[], false)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("inputs are generated only for a `for` test"),
        "{err}"
    );
}
