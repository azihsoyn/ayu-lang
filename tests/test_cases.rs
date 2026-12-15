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

#[test]
fn what_follows_run_case_runs_after_the_case_fails() {
    let results = tests(
        "test \"t\" with Stdio, Test {
  each case {
    let name = \"db\"
    print(1)
    run case(name)
    print(if case_failed() { 2 } else { 3 })
    print(name.len())
  }
  case \"passes\" (n: String) { assert(n == \"db\") }
  case \"fails\" (n: String) { assert(n.len() == 0) }
}",
    );
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].output, [1, 3, 2]);
    assert!(results[0].failure.is_none(), "{:?}", results[0].failure);
    // The teardown ran, saw the failure, and the value was still the test's.
    assert_eq!(results[1].output, [1, 2, 2]);
    let failure = results[1].failure.as_deref().unwrap_or("");
    assert!(
        failure.contains("case \"fails\" of test \"t\""),
        "{failure}"
    );
}

#[test]
fn a_case_takes_a_value_of_any_type() {
    let results = tests(
        "test \"ints\" with Stdio {
  each case { run case(41) }
  case \"a\" (n: Int) { print(n + 1) }
}
test \"floats\" {
  each case { run case(1.5) }
  case \"a\" (x: Float) { assert(x * 2.0 == 3.0) }
}
test \"lists\" with Stdio {
  each case {
    let xs = [1, 2, 3]
    run case(xs)
    print(xs.len())
  }
  case \"a\" (xs: Array[Int]) { print(xs.len() + 10) }
  case \"none\" { print(0) }
}",
    );
    let out: Vec<String> = results
        .iter()
        .map(|r| format!("{} {:?} {:?}", r.name, r.output, r.failure))
        .collect();
    let want = |name: &str, out: &[i64]| {
        let out: Vec<String> = out.iter().map(|n| format!("Int({n})")).collect();
        format!("{name} [{}] None", out.join(", "))
    };
    assert_eq!(
        out,
        [
            want("ints / a", &[42]),
            want("floats / a", &[]),
            want("lists / a", &[13, 3]),
            want("lists / none", &[0, 3]),
        ]
    );
}

#[test]
fn each_case_and_its_case_are_exports_the_cases_section_lists() {
    let wasm = ayu::compile_tests(BILLING).unwrap();
    let mut exports = Vec::new();
    let mut section = None;
    for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
        match payload.unwrap() {
            wasmparser::Payload::ExportSection(s) => {
                for e in s {
                    let name = e.unwrap().name.to_string();
                    if name.starts_with("case:")
                        || name.starts_with("body:")
                        || name.starts_with("test:")
                    {
                        exports.push(name);
                    }
                }
            }
            wasmparser::Payload::CustomSection(c) if c.name() == "ayu:cases" => {
                section = Some(String::from_utf8_lossy(c.data()).into_owned());
            }
            _ => {}
        }
    }
    exports.sort();
    assert_eq!(
        exports,
        [
            "body:0:0", "body:0:1", "body:0:2", "body:1:0", "case:0:0", "case:0:1", "case:0:2",
            "case:1:0"
        ]
    );
    assert_eq!(
        section.as_deref(),
        Some(
            "0\t0\tinvoices\tone\t1\t0\n0\t1\tinvoices\tinputs\t1\t1\n\
             0\t2\tinvoices\ttakes nothing\t0\t0\n1\t0\tgrouped\ta\t0\t0\n"
        )
    );
}

/// Where there is no case runner (the playground), each case is a plain
/// test that calls the case.
#[test]
fn plain_cases_are_tests_that_call_the_case() {
    let typed = ayu::check_mode(BILLING, ayu::Mode::Test).unwrap();
    let wasm = ayu::codegen::generate(
        &typed,
        ayu::codegen::Options {
            plain_cases: true,
            ..ayu::codegen::Options::default()
        },
    );
    wasmparser::validate(&wasm).expect("generated module must validate");
    let results = run_tests(&wasm, "");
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
    assert_eq!(results[0].output, [10, 1, 21]);
    assert!(results[0].failure.is_none(), "{:?}", results[0].failure);
    assert!(results[2].failure.is_some());
}
