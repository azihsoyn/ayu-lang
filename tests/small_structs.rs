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

/// What `ayu run --counts` of a program that looks at a struct's array,
/// through a function that takes it as its fields, and then changes the
/// array in place prints: its output and its bytes allocated.
fn looked_at_then_set(name: &str, state: &str, table: &str) -> (String, u64) {
    let src = format!(
        r#"
enum Chain {{
  End
  Link(Int, Chain)
}}

struct Table {{ places: Array[Chain], size: Int }}

struct State {{ table: Table, n: Int }}

fn first(c: Chain) -> Int = match c {{
  End => 0,
  Link(v, _) => v,
}}

fn look(t: Table, k: Int) -> Int {{
  let last = t.places.len() - 1
  first(t.places[k.bit_and(last)]) + t.size
}}

fn put(to: Table, k: Int, v: Int) -> Table {{
  var t = to
  t.places[k] = Link(v, End)
  t
}}

pub fn main() with Stdio {{
  var s = {state}
  var sum = 0
  for k in 0..1024 {{
    if look({table}, k) == 0 {{
      {table} = put({table}, k, k)
    }}
    sum += look({table}, k)
  }}
  print(sum)
}}
"#
    );
    let dir = std::env::temp_dir().join(format!("ayu-looked-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.ayu");
    std::fs::write(&file, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", "--counts"])
        .arg(&file)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{said}");
    let counts = said
        .lines()
        .find(|l| l.starts_with("counts:"))
        .expect("counts");
    let bytes = counts
        .split("allocated, ")
        .nth(1)
        .and_then(|l| l.split(" bytes").next())
        .expect("bytes")
        .replace(',', "");
    std::fs::remove_dir_all(&dir).unwrap();
    (
        String::from_utf8_lossy(&out.stdout).trim().to_string(),
        bytes.parse().unwrap(),
    )
}

/// The array has 1024 places, 8 KiB: copied at each of the 1024 changes it
/// would be 8 MB.
const TABLE: &str = "Table { places: Array.filled(1024, End), size: 0 }";

/// `look(s.table, k)` reads the fields where they are, and holds nothing of
/// `s.table` when `put` changes it.
#[test]
fn a_field_passed_as_its_fields_is_not_held() {
    let state = format!("State {{ table: {TABLE}, n: 0 }}");
    let (out, bytes) = looked_at_then_set("field", &state, "s.table");
    assert_eq!(out, "523776");
    assert!(bytes < 200_000, "{bytes} bytes");
}

/// An element is put in a variable first, whose last read is of a field
/// that holds no reference (`size`): it is let go there.
#[test]
fn an_element_passed_as_its_fields_is_let_go_at_the_last_of_them() {
    let (out, bytes) = looked_at_then_set("element", &format!("[{TABLE}]"), "s[0]");
    assert_eq!(out, "523776");
    assert!(bytes < 200_000, "{bytes} bytes");
}

/// The fields are read before a later argument assigns the variable they
/// are read from.
#[test]
fn a_field_passed_as_its_fields_is_read_before_a_later_argument_assigns_it() {
    let src = r#"
struct Two {
  xs: Array[Int]
  n: Int
}

struct Held {
  two: Two
  k: Int
}

fn sum(t: Two, more: Int) -> Int {
  let first = t.xs[0]
  first * 100 + t.n * 10 + more
}

fn held(n: Int) -> Held = Held { two: Two { xs: Array.filled(3, n), n: n }, k: n }

pub fn main() with Stdio {
  var h = held(1)
  for i in 2..5 {
    print(sum(h.two, {
      h = held(i)
      h.two.xs[0]
    }))
  }
}
"#;
    assert_eq!(printed(src, false), ["112", "223", "334"]);
    assert_eq!(printed(src, true), ["112", "223", "334"]);
}
