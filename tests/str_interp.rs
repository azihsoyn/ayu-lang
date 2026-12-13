//! A string made of three parts or more whose lengths can be read first
//! (literals, variables, fields of them, and such Ints written out) is made
//! as one string with room for them all, and says the same as before.

mod common;
use common::*;

fn lines(src: &str) -> Vec<String> {
    printed(src).iter().map(|v| v.to_string()).collect()
}

#[test]
fn parts_read_first_make_the_same_text() {
    let src = r#"
struct Row { id: Int, name: String }

pub fn main() with Stdio {
  let a = "pretty"
  let b = "large"
  let empty = ""
  let long = "a word longer than thirty-two bytes, to grow"
  let n = -42
  let r = Row { id: 7, name: "seven" }
  print("${a} ${b} ${n}")
  print("${a}${empty}${b}")
  print("[${r.id}: ${r.name}] and ${a}")
  print("${-9223372036854775807 - 1} ${9223372036854775807} ${0}")
  print("${a}, ${a}, and again ${a}")
  print("${long} / ${long} / ${n}")
  print("${empty}${empty}${empty}")
  let moved = "${b} at the end"
  print("${a} then ${moved}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "pretty large -42",
            "prettylarge",
            "[7: seven] and pretty",
            "-9223372036854775808 9223372036854775807 0",
            "pretty, pretty, and again pretty",
            "a word longer than thirty-two bytes, to grow / a word longer than thirty-two bytes, to grow / -42",
            "",
            "pretty then large at the end",
        ]
    );
}

#[test]
fn ints_written_out_take_their_length() {
    // Each length from one digit to nineteen, both signs.
    let src = r#"
pub fn main() with Stdio {
  var n = 1
  var k = 0
  while k < 19 {
    let m = 0 - n
    let p = n - 1
    print("<${n}|${m}|${p}>")
    k = k + 1
    if k < 19 {
      n = n * 10
    }
  }
}
"#;
    let out = lines(src);
    assert_eq!(out.len(), 19);
    let mut n: i64 = 1;
    for line in out {
        assert_eq!(line, format!("<{n}|{}|{}>", -n, n - 1));
        n = n.saturating_mul(10);
    }
}

/// Whether the module calls `ayu.str_room`.
fn makes_room(src: &str) -> bool {
    let wasm = wasm(src);
    let mut room = None;
    let mut calls = Vec::new();
    for p in wasmparser::Parser::new(0).parse_all(&wasm) {
        match p.unwrap() {
            wasmparser::Payload::CustomSection(c) => {
                if let wasmparser::KnownCustom::Name(r) = c.as_known() {
                    for sub in r {
                        if let wasmparser::Name::Function(map) = sub.unwrap() {
                            for n in map {
                                let n = n.unwrap();
                                if n.name == "ayu.str_room" {
                                    room = Some(n.index);
                                }
                            }
                        }
                    }
                }
            }
            wasmparser::Payload::CodeSectionEntry(body) => {
                for op in body.get_operators_reader().unwrap() {
                    if let wasmparser::Operator::Call { function_index } = op.unwrap() {
                        calls.push(function_index);
                    }
                }
            }
            _ => {}
        }
    }
    room.is_some_and(|r| calls.contains(&r))
}

#[test]
fn only_parts_whose_length_can_be_read_first_are_made_with_room() {
    assert!(makes_room(
        "pub fn f(a: String, b: String, n: Int) -> Int = \"${a} ${b} ${n}\".len()\n"
    ));
    // A call is evaluated once, so its length is not read first.
    assert!(!makes_room(
        "fn g() -> String = \"x\"\npub fn f(a: String, n: Int) -> Int = \"${a} ${g()} ${n}\".len()\n"
    ));
    // Two parts make one string already.
    assert!(!makes_room(
        "pub fn f(a: String, b: String) -> Int = (a + b).len()\n"
    ));
}

#[test]
fn strings_made_with_room_are_let_go() {
    let src = r#"
pub fn churn(n: Int) -> Int {
  let a = "pretty"
  let b = "large"
  var total = 0
  for i in 0..n {
    let s = "${a} ${b} ${i}"
    total = total + s.len()
  }
  total
}
"#;
    let wasm = wasm(src);
    let pages = |n: i64| run(&wasm, "churn", &[n], false).unwrap().1.memory_pages;
    assert_eq!(pages(100_000), pages(1_000));
}

#[test]
fn an_interpolation_of_variables_makes_one_string() {
    use ayu::runtime::{BenchOptions, run_benches};
    let src = r#"
bench "row name" {
  let a = "pretty"
  let b = "large"
  let id = 12345
  measure { "${a} ${b} ${id}".len() }
}
"#;
    let wasm = ayu::compile_benches(src).expect("compiles");
    let options = BenchOptions {
        time: std::time::Duration::from_millis(30),
        samples: 3,
        ..BenchOptions::default()
    };
    let results = run_benches(&wasm, None, "", options).expect("runs");
    let sample = results[0].now.as_ref().expect("measured");
    // One string for the text, where it made two.
    assert_eq!(sample.objects, 1.0, "{sample:?}");
}
