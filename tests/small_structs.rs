//! A small struct kept as its fields (`src/small_structs.rs`): where a
//! module does not keep a span for every function, small functions that
//! take or make a struct of one or two fields are expanded in place, a
//! parameter only read by field is passed as its fields, and a variable
//! only given struct literals and read by field is one variable a field.
//! The program does the same with and without it, and a walk by such a
//! struct allocates nothing.
mod common;
use std::process::Command;

fn printed(src: &str, split: bool) -> Vec<String> {
    let program = ayu::check_with_before(src, ayu::Mode::Build, |p| {
        if split {
            ayu::small_structs::split(p);
        }
    })
    .unwrap();
    let wasm = ayu::generate_with(
        &program,
        ayu::codegen::Options {
            trace: false,
            ..Default::default()
        },
    );
    wasmparser::validate(&wasm).expect("generated module must validate");
    let (_, host) = common::run(&wasm, "main", &[], false).unwrap();
    host.output.iter().map(|v| v.to_string()).collect()
}

#[test]
fn a_program_does_the_same_with_its_small_structs_as_fields() {
    let src = std::fs::read_to_string("tests/data/small_structs.ayu").unwrap();
    let whole = printed(&src, false);
    assert_eq!(whole, ["110", "21002", "79990", "26", "12", "3", "25"]);
    assert_eq!(printed(&src, true), whole);
}

/// Each field is given the other's old value: all are worked out before
/// any is written.
#[test]
fn fields_given_each_other_are_read_before_they_are_written() {
    let src = r#"
struct Pair {
  a: Int
  b: Int
}

pub fn main() with Stdio {
  var p = Pair { a: 1, b: 2 }
  for i in 0..3 {
    p = Pair { a: p.b, b: p.a }
  }
  print(p.a * 10 + p.b)
}
"#;
    assert_eq!(printed(src, true), ["21"]);
    assert_eq!(printed(src, false), ["21"]);
}

/// A later field's value that assigns the variable does not lose the value
/// an earlier field read: `n: v.n` is the `n` from before the literal.
#[test]
fn a_field_given_its_own_value_keeps_it_when_a_later_field_assigns_the_variable() {
    let src = r#"
struct Cur {
  n: Int
  at: Int
}

pub fn main() with Stdio {
  var v = Cur { n: 1, at: 2 }
  v = Cur { n: v.n, at: if v.at > 1 { v = Cur { n: 7, at: 8 }; 5 } else { 3 } }
  print("${v.n} ${v.at}")
  var w = Cur { n: 1, at: 2 }
  w = Cur { n: if w.at > 1 { w = Cur { n: 7, at: 8 }; 5 } else { 3 }, at: w.at }
  print("${w.n} ${w.at}")
}
"#;
    assert_eq!(printed(src, false), ["1 5", "5 8"]);
    assert_eq!(printed(src, true), ["1 5", "5 8"]);
}

/// As `ayu run` builds it: the walk's structs are never in memory, and no
/// reference is counted for them.
#[test]
fn a_walk_by_a_small_struct_allocates_nothing() {
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", "--counts", "tests/data/small_structs.ayu"])
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{said}");
    for line in [
        "fn child(",
        "fn next(",
        "fn step(",
        "fn skip(",
        "n += e.value()",
    ] {
        assert!(
            !said.lines().any(|l| l.contains(line)),
            "`{line}` allocates or counts:\n{said}"
        );
    }
}

/// A run made to trace keeps a span for every function, so nothing is
/// expanded there.
#[test]
fn a_run_made_to_trace_keeps_the_spans_of_small_functions() {
    let dir = std::env::temp_dir().join(format!("ayu-small-structs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let trace = dir.join("trace.json");
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("run")
        .arg(format!("--trace={}", trace.display()))
        .arg("tests/data/small_structs.ayu")
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let written = std::fs::read_to_string(&trace).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    for name in ["Cur.skip", "View.next", "Pair.swapped"] {
        assert!(written.contains(name), "no span of {name}");
    }
}
