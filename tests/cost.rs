//! `cost` (SPEC §7.1): how the work of a call grows with the size of its
//! input, which `ayu test` measures with `assert_scales`.
mod common;

use common::{check_err, compile_err};

const SRC: &str = r#"
fn total(xs: Array[Int]) -> Int
  cost n where n = xs.len()
{
  var t = 0
  for x in xs {
    t = t.wrapping_add(x)
  }
  t
}

// Says linear, is quadratic.
fn pairs(xs: Array[Int]) -> Int
  cost n where n = xs.len()
{
  var c = 0
  for x in xs {
    for y in xs {
      if x < y { c = c + 1 }
    }
  }
  c
}

fn sorted[T: Ord](xs: Array[T]) -> Array[T]
  cost n * log(n) where n = xs.len()
= xs.sort()

fn count_to(n: Int, step: Int) -> Int
  cost n
{
  var i = 0
  while i < n { i = i + 1 }
  i + step - step
}

fn first(xs: List[Int]) -> Int
  cost 1 where n = xs.len()
= match xs { Cons(x, _) => x, Nil => 0 }

fn shout(s: String) -> String
  cost n where n = s.len()
= s.to_upper()
"#;

#[test]
fn ayu_test_measures_each_cost() {
    let wasm = ayu::compile_tests(SRC).unwrap();
    let results: Vec<(String, bool)> = ayu::runtime::run_tests(&wasm, "")
        .into_iter()
        .map(|r| (r.name, r.failure.is_none()))
        .collect();
    let expect = |n: &str, ok| (n.to_string(), ok);
    assert_eq!(
        results,
        [
            expect("cost n where n = xs.len(): total", true),
            expect("cost n where n = xs.len(): pairs", false),
            expect("cost n * log(n) where n = xs.len(): sorted", true),
            expect("cost n: count_to", true),
            expect("cost 1 where n = xs.len(): first", true),
            expect("cost n where n = s.len(): shout", true),
        ]
    );
    let failure = ayu::runtime::run_tests(&wasm, "pairs")
        .remove(0)
        .failure
        .unwrap();
    assert!(failure.contains("grows faster than linear"), "{failure}");
}

#[test]
fn a_build_does_not_measure() {
    // Nothing is compiled for it: a program with a cost runs as one without.
    assert!(ayu::compile(&format!("{SRC}\npub fn main() -> Int = pairs([3, 1, 2])\n")).is_ok());
}

#[test]
fn errors() {
    let err = |c: &str| {
        compile_err(&format!(
            "fn f(xs: Array[Int], k: Int) -> Int\n  {c}\n= 0\n"
        ))
    };
    let shape = "`cost` is one of 1, log(n), n, n * log(n) and n * n, of one size n";
    assert!(err("cost n * n * n where n = xs.len()").contains(&format!("2:14: {shape}")));
    assert!(err("cost n where n = xs.len(), m = k").contains("2:30: `cost` has one size, for now"));
    assert!(err("cost n where n = xs.at(0)").contains(
        "2:16: a size is a parameter of type Int, or the len() of one that is an array, a list or a string"
    ));
    assert!(err("cost xs").contains("2:8: a size that is a parameter is an Int"));
    assert!(
        err("cost n where n = k.len()")
            .contains("2:21: len() is the size of an array, a list or a string")
    );
    assert!(
        check_err("fn f(xs: Array[Int]) -> Int with Stdio\n  cost n where n = xs.len()\n= 0\n")
            .contains("2:3: `cost` is measured by calling the function in a test")
    );
}

#[test]
fn cost_is_still_a_name() {
    let src = "fn g() -> Int {\n  var cost = 1\n  cost = cost + 1\n  cost\n}\npub fn main() -> Int = g()\n";
    assert!(ayu::compile(src).is_ok());
}
