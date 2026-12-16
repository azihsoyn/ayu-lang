//! A small closure given to a function of the prelude is expanded in place
//! in the copy of the function compiled for it (SPEC §9).
mod common;
use common::wasm_no_trace;

// A function is compiled for a closure only without trace points (with
// them each function is compiled once), which is how `ayu run` and an
// `--exe` build: so the programs here are built that way.
fn call(src: &str, name: &str, args: &[i64]) -> Option<i64> {
    ayu::runtime::run(&wasm_no_trace(src), name, args, false)
        .unwrap()
        .0
}

fn run_err(src: &str, name: &str, args: &[i64]) -> String {
    ayu::runtime::run(&wasm_no_trace(src), name, args, false)
        .expect_err("expected a runtime failure")
        .to_string()
}

fn lines(src: &str) -> Vec<String> {
    let printed = ayu::runtime::run(&wasm_no_trace(src), "main", &[], false)
        .unwrap()
        .1
        .output;
    printed.iter().map(|v| v.to_string()).collect()
}

/// How many `call` instructions in the module go to a function named `callee`.
fn calls_of(wasm: &[u8], callee: &str) -> usize {
    use wasmparser::{Operator, Payload};
    let mut targets = Vec::new();
    let mut bodies = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        match payload.unwrap() {
            Payload::CodeSectionEntry(body) => bodies.push(body),
            Payload::CustomSection(c) => {
                if let wasmparser::KnownCustom::Name(reader) = c.as_known() {
                    for sub in reader {
                        if let Ok(wasmparser::Name::Function(map)) = sub {
                            for naming in map {
                                let naming = naming.unwrap();
                                if naming.name == callee {
                                    targets.push(naming.index);
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    assert!(!targets.is_empty(), "no function named {callee}");
    let mut calls = 0;
    for body in bodies {
        for op in body.get_operators_reader().unwrap() {
            if let Operator::Call { function_index } = op.unwrap() {
                calls += targets.contains(&function_index) as usize;
            }
        }
    }
    calls
}

const PIPELINE: &str = r#"
pub fn arrays(n: Int, r: Int) -> Int {
  var xs: Array[Int] = []
  for i in 0..n {
    xs = xs.push(i)
  }
  let half = 0.5
  let odd = r % 2 == 1
  let kept = xs.map(fn(x: Int) -> Int { x * 3 + r })
    .filter(fn(x: Int) -> Bool { if odd { x % 2 == 1 } else { x % 2 == 0 } })
    .fold(0, fn(acc: Int, x: Int) -> Int { acc + x % 1000 })
  let halves = xs.map(fn(x: Int) -> Float { x.to_float() * half })
    .fold(0.0, fn(a: Float, x: Float) -> Float { a + x })
  kept + halves.to_int()
}

pub fn lists(n: Int, r: Int) -> Int {
  let ys = (0..n).to_list().map(fn(x: Int) -> Int { x * 3 + r }).filter(fn(x: Int) -> Bool { x % 2 == 0 })
  ys.reverse().fold(0, fn(acc: Int, x: Int) -> Int { acc + x % 1000 }) + ys.len()
}

// Written out, with no closure.
pub fn arrays_by_hand(n: Int, r: Int) -> Int {
  var total = 0
  var halves = 0.0
  for i in 0..n {
    let x = i * 3 + r
    if (r % 2 == 1 && x % 2 == 1) || (r % 2 != 1 && x % 2 == 0) {
      total = total + x % 1000
    }
    halves = halves + i.to_float() * 0.5
  }
  total + halves.to_int()
}

pub fn lists_by_hand(n: Int, r: Int) -> Int {
  var total = 0
  var kept = 0
  for i in 0..n {
    let x = i * 3 + r
    if x % 2 == 0 {
      total = total + x % 1000
      kept = kept + 1
    }
  }
  total + kept
}
"#;

#[test]
fn a_small_closure_gives_what_the_loop_written_out_gives() {
    for (n, r) in [(0, 0), (1, 1), (10, 2), (1000, 7), (1000, 8), (33, -5)] {
        assert_eq!(
            call(PIPELINE, "arrays", &[n, r]),
            call(PIPELINE, "arrays_by_hand", &[n, r]),
            "arrays({n}, {r})"
        );
        assert_eq!(
            call(PIPELINE, "lists", &[n, r]),
            call(PIPELINE, "lists_by_hand", &[n, r]),
            "lists({n}, {r})"
        );
    }
}

/// The bodies are in place: nothing calls them. (Without trace points, as
/// `ayu run` and an `--exe` build; with them every function is compiled
/// once, and the closures are called.)
#[test]
fn a_small_closures_body_is_not_called() {
    let module = wasm_no_trace(PIPELINE);
    for k in 1..=5 {
        assert_eq!(
            calls_of(&module, &format!("arrays.fn{k}")),
            0,
            "arrays.fn{k}"
        );
    }
    for k in 1..=3 {
        assert_eq!(calls_of(&module, &format!("lists.fn{k}")), 0, "lists.fn{k}");
    }
}

/// What fails in a closure's body fails as it did when the body was called:
/// the same failure, at the closure's own place in the source.
#[test]
fn a_failure_in_a_small_closure_is_reported_at_the_closure() {
    let src = r#"
pub fn overflows(by: Int) -> Int {
  let xs = [1, 2, 3]
  xs.map(fn(x: Int) -> Int { x * by }).fold(0, fn(a: Int, x: Int) -> Int { a + x })
}

pub fn divides(by: Int) -> Int {
  let xs = [10, 20, 30]
  xs.map(fn(x: Int) -> Int { x / by }).fold(0, fn(a: Int, x: Int) -> Int { a + x })
}
"#;
    assert_eq!(call(src, "overflows", &[5]), Some(30));
    assert_eq!(call(src, "divides", &[5]), Some(12));
    let overflow = run_err(src, "overflows", &[i64::MAX]);
    assert!(
        overflow.contains("overflow") && overflow.contains("4:") && overflow.contains("overflows"),
        "{overflow}"
    );
    let zero = run_err(src, "divides", &[0]);
    assert!(
        zero.contains("zero") && zero.contains("9:") && zero.contains("divides"),
        "{zero}"
    );
}

/// Closures that are not small (one that captures a string, one that builds
/// a value) are called as before, next to small ones; one that calls a
/// function of numbers is expanded with it.
#[test]
fn other_closures_are_still_called() {
    let src = r#"
fn twice(x: Int) -> Int = x * 2

pub fn main() with Stdio {
  let xs = [1, 2, 3, 4]
  let prefix = "n"
  let k = 10
  print(xs.map(fn(x: Int) -> String { "${prefix}${x}" }).join(","))
  print(xs.map(fn(x: Int) -> Int { twice(x) + k }).fold(0, fn(a: Int, x: Int) -> Int { a + x }))
  print(xs.map(fn(x: Int) -> Option[Int] { if x > 2 { Some(x) } else { None } }).len())
  // The same small closure in a variable, given to two functions.
  let add = fn(x: Int) -> Int { x + k }
  print(xs.map(add).fold(0, fn(a: Int, x: Int) -> Int { a + x }))
  print(xs.to_list().map(add).fold(0, fn(a: Int, x: Int) -> Int { a + x }))
  // A closure with no parameter's value used, and one that only compares.
  print(xs.map(fn(x: Int) -> Int { k }).fold(0, fn(a: Int, x: Int) -> Int { if x > a { x } else { a } }))
  print(xs.filter(fn(x: Int) -> Bool { x > 2 && x != k }).len())
}
"#;
    assert_eq!(
        lines(src),
        ["n1,n2,n3,n4", "60", "4", "50", "50", "10", "2"]
    );
}

/// A function used as a value is the closure `fn(x) { triple(x) }`: given
/// to `map`, it is expanded in place as `fn(x) { x * 3 }` is, so naming a
/// function costs nothing over writing its body (it took half as long
/// again before).
#[test]
fn a_function_used_as_a_value_is_expanded_as_its_body_would_be() {
    let src = r#"
fn triple(x: Int) -> Int = x * 3

fn bigger(a: Int, x: Int) -> Int = if x > a { x } else { a }

pub fn named(n: Int) -> Int {
  var xs: Array[Int] = []
  for i in 0..n {
    xs = xs.push(i)
  }
  xs.map(triple).fold(0, bigger)
}

pub fn written(n: Int) -> Int {
  var xs: Array[Int] = []
  for i in 0..n {
    xs = xs.push(i)
  }
  xs.map(fn(x: Int) -> Int { x * 3 }).fold(0, fn(a: Int, x: Int) -> Int { if x > a { x } else { a } })
}
"#;
    for n in [0, 1, 7, 1000] {
        assert_eq!(call(src, "named", &[n]), call(src, "written", &[n]), "{n}");
    }
    let module = wasm_no_trace(src);
    for k in 1..=2 {
        assert_eq!(calls_of(&module, &format!("named.fn{k}")), 0, "named.fn{k}");
    }
}

/// What fails in a function used as a value fails at its own line, as it
/// did when it was called.
#[test]
fn a_failure_in_a_function_used_as_a_value_is_reported_at_the_function() {
    let src = r#"
fn triple(x: Int) -> Int = x * 3

pub fn tripled(x: Int) -> Int = [1, x].map(triple).fold(0, fn(a: Int, y: Int) -> Int { a + y })
"#;
    assert_eq!(call(src, "tripled", &[5]), Some(18));
    let overflow = run_err(src, "tripled", &[i64::MAX]);
    assert!(
        overflow.contains("overflow") && overflow.contains("2:"),
        "{overflow}"
    );
}

/// A function used as a value that does more than numbers (here, builds a
/// string) is still called, and gives what it gave.
#[test]
fn a_function_that_is_not_small_is_still_called() {
    let src = r#"
fn label(x: Int) -> String = "n${x}"

fn triple(x: Int) -> Int = x * 3

pub fn main() with Stdio {
  print([1, 2].map(label).join(","))
  print([1, 2].map(triple).fold(0, fn(a: Int, x: Int) -> Int { a + x }))
}
"#;
    assert_eq!(lines(src), ["n1,n2", "9"]);
}
