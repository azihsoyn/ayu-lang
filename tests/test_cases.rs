// A test's cases: `each case`, `run case` and `case` (SPEC §12.2), and the
// `Test` capability.
mod common;
use common::*;

const BILLING: &str = "
struct Billing { n: Int }

test \"invoices\" with Stdio {
  each case {
    let b = Billing { n: 1 }
    print(10)
    run case(b)
    print(20 + b.n)
  }

  case \"one\" (b: Billing) {
    print(b.n)
    assert(b.n == 1)
  }

  case \"inputs\" (b: Billing) for x: Int {
    assert(b.n + x - x == 1)
  }

  case \"takes nothing\" {
    assert(false)
  }
}

test \"grouped\" {
  case \"a\" { assert(1 + 1 == 2) }
}
";

#[test]
fn each_case_runs_once_around_each_case_by_its_path() {
    let results = tests(BILLING);
    let names: Vec<&str> = results.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "invoices / one",
            "invoices / inputs",
            "invoices / takes nothing",
            "grouped / a"
        ]
    );
    // Setup, the case, and what comes after it.
    assert_eq!(results[0].output, [10, 1, 21]);
    assert!(results[0].failure.is_none(), "{:?}", results[0].failure);
    assert!(results[1].failure.is_none(), "{:?}", results[1].failure);
    assert!(results[3].failure.is_none(), "{:?}", results[3].failure);
    // A failure names the case.
    let failure = results[2].failure.as_deref().unwrap_or("");
    assert!(
        failure.contains("in 'case \"takes nothing\" of test \"invoices\"'"),
        "{failure}"
    );
}

#[test]
fn the_value_and_the_cases_must_agree() {
    let err =
        check_err("test \"t\" {\n  each case {\n    run case()\n  }\n  case \"a\" (n: Int) {}\n}");
    assert!(
        err.contains("3:5")
            && err.contains("case \"a\" takes a value (n), and `run case()` gives none"),
        "{err}"
    );
    let err = check_err(
        "test \"t\" {\n  each case {\n    run case(\"x\")\n  }\n  case \"a\" (n: Int) {}\n}",
    );
    assert!(err.contains("expected Int, found String"), "{err}");
}

#[test]
fn run_case_is_not_in_a_loop_or_a_function_value() {
    for each in [
        "let f = fn() { run case() }\n    f()",
        "for i in 0..2 {\n      run case()\n    }",
    ] {
        let err = check_err(&format!(
            "test \"t\" {{\n  each case {{\n    {each}\n  }}\n  case \"a\" {{}}\n}}"
        ));
        assert!(
            err.contains(
                "`run case` runs the case once, so it is not in a loop or a function value"
            ),
            "{err}"
        );
    }
}

#[test]
fn test_is_not_for_production() {
    let err = compile_err("pub fn main() with Test {}");
    assert!(
        err.contains("'main' runs in production, so it does not take `Test`"),
        "{err}"
    );
    let err = compile_err("pub fn handle() -> Int with Test = 1");
    assert!(err.contains("'handle' runs in production"), "{err}");
    // A helper of the tests takes it, and so does a test that calls it.
    let src = "fn fresh() -> String with Test = test_id()\ntest \"t\" with Test { assert(fresh().len() >= 0) }";
    assert!(ayu::check_mode(src, ayu::Mode::Test).is_ok());
    let err = check_err(
        "fn fresh() -> String with Test = test_id()\ntest \"t\" { assert(fresh().len() >= 0) }",
    );
    assert!(err.contains("needs the capability Test"), "{err}");
    // The builtins beneath the helpers are the prelude's.
    let err = check_err("test \"t\" with Test { let _ = test_id_len() }");
    assert!(err.contains("'test_id_len' is the prelude's"), "{err}");
}
