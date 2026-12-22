// How the compiler written in Ayu builds modules for pages: smaller, and for
// debugging, with the count of the elements that were copied.
mod common;
use common::*;

const PROGRAM: &str = r#"
struct Row { name: String, words: Array[String] }

fn row(i: Int) -> Row = Row { name: "row ${i}", words: ["a ${i}", "b"] }

// Both hold the array, so the change copies its elements.
pub fn shared(n: Int) -> Int {
  let before = Array.filled(n, 1)
  let after = before.set(0, 5)
  before.at(0) + after.at(0)
}

// Nothing else holds it: changed in place.
pub fn alone(n: Int) -> Int {
  var xs = Array.filled(n, 1)
  for i in 0..n {
    xs = xs.set(i, i)
  }
  xs.at(n - 1)
}

pub fn rows(n: Int) -> Int {
  var all: Array[Row] = []
  for i in 0..n {
    all = all.push(row(i))
  }
  let kept = all
  let one = all.at(1)
  all = all.set(0, Row { name: one.name, words: one.words.push(one.name) })
  all.fold(0, fn(sum: Int, r: Row) -> Int { sum + r.name.len() + r.words.len() }) + kept.at(0).words.len()
}
"#;

/// What `func(n)` gives, and how many elements it copied.
fn copied(wasm: &[u8], func: &str, n: i64) -> (i64, i32) {
    let engine = wasmtime::Engine::default();
    let module = wasmtime::Module::new(&engine, wasm).unwrap();
    let mut linker = wasmtime::Linker::<()>::new(&engine);
    linker.define_unknown_imports_as_traps(&module).unwrap();
    let mut store = wasmtime::Store::new(&engine, ());
    let instance = linker.instantiate(&mut store, &module).unwrap();
    let f = instance
        .get_typed_func::<i64, i64>(&mut store, func)
        .unwrap();
    let value = f.call(&mut store, n).unwrap();
    let count = instance
        .get_global(&mut store, ayu::codegen::COPIED_EXPORT)
        .expect("the module counts copies");
    (value, count.get(&mut store).unwrap_i32())
}

#[test]
fn copies_are_counted_alike() {
    let made = page_by_selfhost("copies", PROGRAM, true);
    wasmparser::validate(&made).expect("generated module must validate");
    let options = ayu::codegen::Options {
        trace: false,
        compact: true,
        count_copies: true,
        ..Default::default()
    };
    let rust = ayu::generate_with(&ayu::check(PROGRAM).unwrap(), options);
    for (name, some) in [("shared", true), ("alone", false), ("rows", true)] {
        for n in [2, 9, 300] {
            let want = copied(&rust, name, n);
            assert_eq!(want.1 > 0, some, "{name}({n})");
            assert_eq!(copied(&made, name, n), want, "{name}({n})");
        }
    }
}

/// A reference is added by a call: less code, and the same results.
#[test]
fn pages_are_smaller() {
    let small = page_by_selfhost("small", PROGRAM, false);
    wasmparser::validate(&small).expect("generated module must validate");
    let usual = by_selfhost("usual", PROGRAM);
    assert!(
        small.len() < usual.len(),
        "{} and {} bytes",
        small.len(),
        usual.len()
    );
    for name in ["shared", "alone", "rows"] {
        let of = |wasm: &[u8]| run(wasm, name, &[40], false).unwrap().0;
        assert_eq!(of(&small), of(&usual), "{name}");
    }
}

/// `g_same` only looks at what it compares: turns of it need no more memory,
/// and what it compared is still there.
#[test]
fn what_is_compared_by_where_it_is_kept_stays() {
    let src = r#"
import "std/browser"

struct Row { name: String, words: Array[Int] }

fn made(i: Int) -> Row = Row { name: "row ${i}", words: Array.filled(5000, i) }

pub fn turns(n: Int) -> Int {
  let rows = [made(1), made(2)]
  var sum = 0
  for i in 0..n {
    let other = if i % 2 == 0 { rows.at(0) } else { made(i) }
    if browser.g_same(rows.at(0), other) { sum = sum + 1 }
    if browser.g_same(made(i), rows.at(i % 2)) { sum = sum + 1000 }
    if browser.g_same(rows.at(1), rows.at(1)) { sum = sum + 1 }
    sum = sum + other.words.len() + other.name.len()
  }
  sum + rows.at(0).words.at(7) + rows.at(1).words.at(8)
}
"#;
    let made = page_by_selfhost("same", src, false);
    let ours = wasm_no_trace(src);
    for wasm in [&made, &ours] {
        let (short, few) = run_and_measure(wasm, "turns", 10);
        let (long, many) = run_and_measure(wasm, "turns", 500);
        assert_eq!((short, few), (15 + 50000 + 50 + 3, many));
        assert_eq!(
            long,
            750 + 500 * 5000 + 250 * 5 + 5 * 5 + 45 * 6 + 200 * 7 + 3
        );
    }
}
