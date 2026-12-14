//! A closure that captures nothing is one static object, as a string literal
//! is: making one allocates nothing, and dropping it frees nothing.
mod common;
use common::{call, wasm_no_trace};

/// How many `call` instructions in the module go to `ayu.alloc`.
fn alloc_calls(wasm: &[u8]) -> usize {
    use wasmparser::{Operator, Payload};
    let mut alloc = None;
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
                                if naming.name == "ayu.alloc" {
                                    alloc = Some(naming.index);
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    // A module that allocates nothing has no `ayu.alloc`.
    let Some(alloc) = alloc else {
        return 0;
    };
    bodies
        .iter()
        .flat_map(|b| b.get_operators_reader().unwrap().into_iter())
        .filter(
            |op| matches!(op, Ok(Operator::Call { function_index }) if *function_index == alloc),
        )
        .count()
}

const PICK: &str = r#"
fn pick(k: Int, by: Int) -> fn(Int) -> Int =
  if k == 0 { fn(x: Int) -> Int { x + 1 } } else { fn(x: Int) -> Int { x * BY } }

pub fn main() -> Int = pick(1, 2)(3)
"#;

#[test]
fn a_closure_without_captures_is_not_allocated() {
    // The same program, but for one closure that captures `by`: it alone
    // is allocated.
    let bare = wasm_no_trace(&PICK.replace("BY", "2"));
    let capturing = wasm_no_trace(&PICK.replace("BY", "by"));
    assert_eq!(alloc_calls(&bare), 0);
    assert_eq!(alloc_calls(&capturing), 1);
}

const USES: &str = r#"
fn pick(k: Int, by: Int) -> fn(Int) -> Int = match k {
  0 => fn(x: Int) -> Int { x + 1 }
  1 => fn(x: Int) -> Int { x * 2 }
  _ => fn(x: Int) -> Int { x * by }
}

struct Holder {
  f: fn(Int) -> Int
}

fn apply_all(fs: Array[fn(Int) -> Int], x: Int) -> Int {
  var sum = 0
  for f in fs {
    sum = sum + f(x)
  }
  sum
}

fn run(x: Int) -> Int = pick(x % 3, 5)(x)

// Made, held, copied, dropped many times over: a static closure is never
// freed, and a captured one beside it still is.
pub fn shared() -> Int {
  var total = 0
  for i in 0..10000 {
    let fs = [pick(0, i), pick(1, i), pick(2, i), pick(0, i)]
    let h = Holder { f: fs.at(1) }
    let again = fs.push(h.f)
    total = total + apply_all(again, 1) % 1000
  }
  total
}

// Handed to tasks on other threads, which make their own.
pub fn tasks() -> Int with Spawn {
  let a = spawn run(10)
  let b = spawn run(11)
  let c = spawn run(12)
  a.join().unwrap_or(0) + b.join().unwrap_or(0) + c.join().unwrap_or(0)
}
"#;

#[test]
fn static_closures_are_shared_and_never_freed() {
    // Each round, at 1: x + 1, x * 2, x * i, x + 1, then x * 2 again.
    let want: i64 = (0..10000i64).map(|i| (2 + 2 + i + 2 + 2) % 1000).sum();
    assert_eq!(call(USES, "shared", &[]), Some(want));
    // 10 % 3 = 1: 10 * 2; 11 % 3 = 2: 11 * 5; 12 % 3 = 0: 12 + 1.
    assert_eq!(call(USES, "tasks", &[]), Some(20 + 55 + 13));
}
