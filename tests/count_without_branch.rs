//! `if c { n = n + 1 }`, a count of what a test finds, is compiled without
//! a branch where the sum needs no check (`added_under` in
//! `src/codegen.rs`): the variable takes what the condition is worth times
//! the number. What goes wrong with the like elsewhere: a sum that may
//! overflow is added where the condition is false (a trap, or a wrapped
//! number, that the program as written never reaches), the condition is
//! read after the variable it changes, and a number taken away is added.

mod common;
use common::*;
use wasmparser::{Operator, Parser, Payload};

const PROGRAM: &str = r#"
const most: Int = 9223372036854775807

fn counted(xs: Array[Int]) -> Int {
  var n = 0
  for x in xs {
    if x % 3 == 0 { n = n + 1 }
  }
  n
}

// The same with a value of each branch, which stays a branch.
fn counted_by_branch(xs: Array[Int]) -> Int {
  var n = 0
  for x in xs {
    n = if x % 3 == 0 { n + 1 } else { n }
  }
  n
}

fn weighed(xs: Array[Int]) -> Int {
  var up = 0
  var down = 1000
  for x in xs {
    if x > 4 { up = up + 1000003 }
    if x % 2 == 0 && x > 2 { down = down - 7 }
  }
  up * 1000 + down
}

fn weighed_by_branch(xs: Array[Int]) -> Int {
  var up = 0
  var down = 1000
  for x in xs {
    up = if x > 4 { up + 1000003 } else { up }
    down = if x % 2 == 0 && x > 2 { down - 7 } else { down }
  }
  up * 1000 + down
}

test "a count is what a branch for each gives" {
  for xs in [[], [3], [1], [1, 2, 3, 4, 5, 6, 7, 8, 9, 10], [6, 6, 6], [-3, -6, 0, 5, 8]] {
    assert_eq(counted(xs), counted_by_branch(xs))
    assert_eq(weighed(xs), weighed_by_branch(xs))
  }
}

// The sum would overflow: it is made only where the condition holds.
fn bumped(n: Int, c: Bool) -> Int {
  var m = n
  if c { m = m + 1 }
  m
}

fn lowered(n: Int, c: Bool) -> Int {
  var m = n
  if c { m = m - 1 }
  m
}

test "a sum that would overflow is not made where the condition is false" {
  assert_eq(bumped(most, false), most)
  assert_eq(bumped(most - 1, true), most)
  assert_eq(lowered(-most - 1, false), -most - 1)
  assert_eq(lowered(-most, true), -most - 1)
}

// The condition changes the variable before it is added to.
fn stepped() -> Int {
  var k = 0
  var t = 0
  while k < 10 {
    if { k = k + 1; k % 2 == 0 } { k = k + 1 }
    if k > 3 { t = t + 1 }
  }
  t * 100 + k
}

test "the condition is read first" {
  assert_eq(stepped(), 411)
}
"#;

#[test]
fn a_count_gives_what_a_branch_gives() {
    let results = tests(PROGRAM);
    assert_eq!(results.len(), 3);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
    }
}

#[test]
fn a_sum_that_overflows_under_a_true_condition_traps() {
    let src = r#"
fn bumped(n: Int, c: Bool) -> Int {
  var m = n
  if c { m = m + 1 }
  m
}

pub fn f(k: Int) -> Int = bumped(9223372036854775807, k == 1)
"#;
    assert_eq!(call(src, "f", &[0]), Some(i64::MAX));
    let err = run_err(src, "f", &[1]);
    assert!(err.contains("overflow"), "{err}");
}

/// How many `if`s the exported function `f` of `src` has.
fn ifs(src: &str) -> usize {
    let wasm = wasm_no_trace(src);
    let mut imported = 0;
    let mut at = None;
    let (mut seen, mut found) = (0, None);
    for payload in Parser::new(0).parse_all(&wasm) {
        match payload.unwrap() {
            Payload::ImportSection(r) => {
                imported = r
                    .into_imports()
                    .filter(|i| matches!(i.as_ref().unwrap().ty, wasmparser::TypeRef::Func(_)))
                    .count() as u32;
            }
            Payload::ExportSection(r) => {
                for e in r {
                    let e = e.unwrap();
                    if e.name == "f" {
                        at = Some(e.index);
                    }
                }
            }
            Payload::CodeSectionEntry(body) => {
                if Some(imported + seen) == at {
                    let ops = body.get_operators_reader().unwrap();
                    found = Some(
                        ops.into_iter()
                            .filter(|op| matches!(op.as_ref().unwrap(), Operator::If { .. }))
                            .count(),
                    );
                }
                seen += 1;
            }
            _ => {}
        }
    }
    found.expect("the exported function f")
}

#[test]
fn a_count_in_a_loop_has_no_branch_of_its_own() {
    let of = |body: &str| {
        ifs(&format!(
            "pub fn f(a: Int) -> Int {{\n  var n = 0\n  var i = 0\n  while i < 1000 {{\n    {body}\n    i = i + 1\n  }}\n  n\n}}\n"
        ))
    };
    // Counting adds no `if` to a loop that adds one each time round.
    let always = of("n = n + 1");
    let count = of("if i == a { n = n + 1 }");
    assert_eq!(count, always);
    // A sum that is checked, a branch that does more, and one with an
    // `else` stay branches.
    assert!(of("if i == a { n = n + a }") > count);
    assert!(of("if i == a { n = n + 1; i = i + 1 }") > count);
    assert!(of("if i == a { n = n + 1 } else { n = n + 2 }") > count);
}
