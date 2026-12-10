//! A variable that `f(x)?` keeps a call's value in only for the `match`
//! that takes it apart holds no object, nor does that `match`'s own: the
//! call's value goes to the arms (`holding` in `src/codegen.rs`). Neither is
//! dropped where the function returns. Everything that does hold an object
//! still is: the `Err`s here carry strings built at run time, and a
//! thousand calls take the memory twenty take.
mod common;
use common::{run_and_measure, wasm, wasm_no_trace};
use wasmparser::{Operator, Parser, Payload};

const SRC: &str = r#"
fn digit(d: Int) -> Result[Int, String] =
  if d >= 0 && d <= 9 { Ok(d) } else { Err("not a digit: " + d.to_string()) }

// `?`, fused with its `match`.
fn pair(a: Int, b: Int) -> Result[Int, String] {
  let x = digit(a)?
  let y = digit(b)?
  Ok(x * 10 + y)
}

// A value kept and read twice: it holds the object, and is dropped.
fn kept(a: Int) -> Result[Int, String] {
  let r = digit(a)
  let fine = match r {
    Ok(_) => true,
    Err(_) => false,
  }
  if fine { r } else { Err("kept: " + a.to_string()) }
}

// A `match` on a value that is not a call: its own variable holds it.
fn held(a: Int) -> Int {
  let r = if a % 2 == 0 { digit(a) } else { Err("odd " + a.to_string()) }
  match r {
    Ok(n) => n,
    Err(e) => e.len(),
  }
}

// Variables and a parameter that hold objects where the function returns
// early: dropped there.
fn early(name: String, n: Int) -> Int {
  let s = name + "/" + n.to_string()
  let parts = s.split("/")
  if n % 3 == 0 { return 1 }
  if n % 3 == 1 { return parts.len() }
  s.len()
}

// A parameter that one path keeps and another leaves: dropped on that one.
fn keep(name: String, n: Int) -> Int {
  if n % 2 == 0 { return 0 }
  let a = [name]
  a.len()
}

// A variable written in a loop and read by a `match` after each write, which
// does not take it: its old value is dropped at each write.
fn again(a: Int) -> Int {
  var r = digit(a)
  var t = 0
  for j in 0..3 {
    r = digit(a + j * 7)
    match r {
      Ok(n) => t = t + n,
      Err(e) => t = t + e.len(),
    }
  }
  match r {
    Ok(n) => t + n,
    Err(_) => t,
  }
}

fn quad(i: Int) -> Result[Int, String] {
  let hi = pair(i % 10, i / 10 % 10)?
  let last = if i % 3 == 0 { 10 + i } else { i / 1000 % 10 }
  let lo = pair(i / 100 % 10, last)?
  let k = kept(if i % 5 == 0 { 20 + i } else { i % 10 })?
  Ok(hi * 100 + lo + k + held(i % 40) + early("n" + i.to_string(), i) + keep("k" + i.to_string(), i) + again(i % 12))
}

pub fn run(n: Int) -> Int {
  var total = 0
  var errors = 0
  var i = 0
  while i < n {
    match quad(i) {
      Ok(v) => total = total + v,
      Err(e) => errors = errors + e.len(),
    }
    i = i + 1
  }
  total * 1000000 + errors
}
"#;

/// What `run(n)` gives, worked out here.
fn expected(n: i64) -> i64 {
    let digit = |d: i64| -> Result<i64, String> {
        if (0..=9).contains(&d) {
            Ok(d)
        } else {
            Err(format!("not a digit: {d}"))
        }
    };
    let pair = |a: i64, b: i64| -> Result<i64, String> { Ok(digit(a)? * 10 + digit(b)?) };
    let kept = |a: i64| -> Result<i64, String> {
        match digit(a) {
            Ok(v) => Ok(v),
            Err(_) => Err(format!("kept: {a}")),
        }
    };
    let held = |a: i64| -> i64 {
        let r = if a % 2 == 0 {
            digit(a)
        } else {
            Err(format!("odd {a}"))
        };
        match r {
            Ok(n) => n,
            Err(e) => e.len() as i64,
        }
    };
    let early = |name: String, n: i64| -> i64 {
        let s = format!("{name}/{n}");
        match n % 3 {
            0 => 1,
            1 => s.split('/').count() as i64,
            _ => s.len() as i64,
        }
    };
    let keep = |n: i64| -> i64 { if n % 2 == 0 { 0 } else { 1 } };
    let again = |a: i64| -> i64 {
        let mut r = digit(a);
        let mut t = 0;
        for j in 0..3 {
            r = digit(a + j * 7);
            t += match &r {
                Ok(n) => *n,
                Err(e) => e.len() as i64,
            };
        }
        match r {
            Ok(n) => t + n,
            Err(_) => t,
        }
    };
    let quad = |i: i64| -> Result<i64, String> {
        let hi = pair(i % 10, i / 10 % 10)?;
        let last = if i % 3 == 0 { 10 + i } else { i / 1000 % 10 };
        let lo = pair(i / 100 % 10, last)?;
        let k = kept(if i % 5 == 0 { 20 + i } else { i % 10 })?;
        Ok(hi * 100 + lo + k + held(i % 40) + early(format!("n{i}"), i) + keep(i) + again(i % 12))
    };
    let (mut total, mut errors) = (0, 0);
    for i in 0..n {
        match quad(i) {
            Ok(v) => total += v,
            Err(e) => errors += e.len() as i64,
        }
    }
    total * 1_000_000 + errors
}

/// How many calls of a drop function for `Result` a module makes.
fn result_drops(wasm: &[u8]) -> usize {
    let mut names = std::collections::HashMap::new();
    let mut n = 0;
    for payload in Parser::new(0).parse_all(wasm) {
        match payload.unwrap() {
            Payload::CustomSection(c) => {
                if let wasmparser::KnownCustom::Name(reader) = c.as_known() {
                    for name in reader {
                        if let Ok(wasmparser::Name::Function(map)) = name {
                            for naming in map {
                                let naming = naming.unwrap();
                                names.insert(naming.index, naming.name.to_string());
                            }
                        }
                    }
                }
            }
            Payload::CodeSectionEntry(body) => {
                for op in body.get_operators_reader().unwrap() {
                    if let Operator::Call { function_index } = op.unwrap() {
                        n += usize::from(
                            names
                                .get(&function_index)
                                .is_some_and(|s| s.starts_with("ayu.drop[Result")),
                        );
                    }
                }
            }
            _ => {}
        }
    }
    n
}

#[test]
fn what_holds_an_object_is_dropped_and_nothing_else() {
    for (build, wasm) in [("traced", wasm(SRC)), ("plain", wasm_no_trace(SRC))] {
        let (small, pages_small) = run_and_measure(&wasm, "run", 20);
        let (large, pages_large) = run_and_measure(&wasm, "run", 1000);
        assert_eq!((small, large), (expected(20), expected(1000)), "{build}");
        assert_eq!(pages_small, pages_large, "{build}: what was not dropped");
    }
}

#[test]
fn a_question_mark_leaves_no_drop_of_its_variable() {
    let only = r#"
fn digit(d: Int) -> Result[Int, String] =
  if d >= 0 && d <= 9 { Ok(d) } else { Err("not a digit") }

pub fn pair(a: Int, b: Int) -> Int {
  match both(a, b) {
    Ok(n) => n,
    Err(_) => -1,
  }
}

fn both(a: Int, b: Int) -> Result[Int, String] {
  let x = digit(a)?
  let y = digit(b)?
  Ok(x * 10 + y)
}
"#;
    assert_eq!(result_drops(&wasm(only)), 0);
    assert_eq!(result_drops(&wasm_no_trace(only)), 0);
}
