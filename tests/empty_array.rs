//! `[]` is one static object for every type of array, so that making one
//! allocates nothing: what is done to one array is not seen in another.

mod common;

fn run_main(src: &str) -> String {
    let dir = std::env::temp_dir().join(format!(
        "ayu-empty-array-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.ayu");
    std::fs::write(&file, src).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("run")
        .arg(&file)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn arrays_that_start_empty_are_apart() {
    let out = run_main(
        r#"
struct Both { a: Array[Int], b: Array[String] }

fn none() -> Array[Int] = []

fn grown(from: Array[Int], n: Int) -> Array[Int] {
  var out = from
  for i in 0..n {
    out = out.push(i)
  }
  out
}

pub fn main() with Stdio {
  let first = none()
  let a = grown(first, 3)
  let b = grown(first, 5)
  print("${first.len()} ${a} ${b} ${none().len()}")
  var both = Both { a: [], b: [] }
  for i in 0..3 {
    both = Both { a: both.a.push(i), b: both.b.push("n${i}") }
  }
  print("${both.a} ${both.b}")
  var bytes: Bytes = Bytes.new()
  bytes = bytes.push(7)
  let flags: Array[Bool] = []
  print("${bytes.len()} ${flags.push(true)} ${flags.len()} ${none().concat(a)} ${none() == first}")
  var nested: Array[Array[Int]] = [[], []]
  nested = nested.set(0, nested.at(0).push(1))
  print("${nested}")
}
"#,
    );
    assert_eq!(
        out,
        "0 [0, 1, 2] [0, 1, 2, 3, 4] 0\n[0, 1, 2] [\"n0\", \"n1\", \"n2\"]\n1 [true] 0 [0, 1, 2] true\n[[1], []]\n"
    );
}

/// The functions of a module, by the name section.
fn names(wasm: &[u8]) -> Vec<String> {
    let mut found = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        if let wasmparser::Payload::CustomSection(c) = payload.unwrap()
            && let wasmparser::KnownCustom::Name(names) = c.as_known()
        {
            for n in names {
                if let wasmparser::Name::Function(map) = n.unwrap() {
                    found.extend(map.into_iter().map(|n| n.unwrap().name.to_string()));
                }
            }
        }
    }
    found
}

#[test]
fn an_empty_array_allocates_nothing() {
    let allocates = |items: &str| {
        let src = format!("pub fn f() -> Array[Int] = {items}\n");
        names(&common::wasm_no_trace(&src)).contains(&"ayu.array_alloc".to_string())
    };
    assert!(allocates("Array.with_capacity(3)"));
    assert!(!allocates("[]"));
}

#[test]
fn tasks_share_the_empty_array() {
    let out = run_main(
        r#"
fn fill(n: Int) -> Int {
  var sum = 0
  for i in 0..n {
    let a: Array[Int] = []
    sum = sum + a.push(i).push(i).len()
  }
  sum
}

pub fn main() with Stdio, Spawn {
  let a = spawn fill(20000)
  let b = spawn fill(20000)
  print("${a.join().unwrap_or(0) + b.join().unwrap_or(0)}")
}
"#,
    );
    assert_eq!(out, "80000\n");
}
