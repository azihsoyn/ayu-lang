// What an array frees in its own loop, in the modules that the compiler
// written in Ayu makes: everything is freed once, and only when nothing holds
// it. (`drop_shapes.rs` asks the same of the Rust compiler's.)
mod common;
use common::*;

const PROGRAM: &str = r#"
struct Card { name: String, number: Int, words: Array[String] }
enum Only { Only(String, Int) }
enum Word { Text(String), Number(Int), Nothing }

fn long(s: String, n: Int) -> String = "${s}-${n}-0123456789012345678901234567890123456789"

fn size(w: Word) -> Int = match w {
  Text(s) => s.len(),
  Number(_) => 2,
  Nothing => 1,
}

// Tuples and structs with a name that others hold too, one of their own and a
// literal; one that outlives the array, and one that is in it twice.
pub fn pairs(n: Int) -> Int {
  let name = long("name", 7)
  let kept = (name, Text(long("kept", 7)))
  var sum = 0
  for i in 0..n {
    let own = long("own", i % 10)
    let twice = (own, Text(own))
    let rows = [(name, Text(name)), ("a literal", Nothing), kept, twice, twice, (long("last", i % 10), Number(i))]
    sum = sum + rows.fold(0, fn(n: Int, r: (String, Word)) -> Int { n + r.0.len() + size(r.1) })
    let last = rows.at(3)
    sum = sum + last.0.len() + own.len()
  }
  sum + kept.0.len() + size(kept.1) + name.len()
}

pub fn cards(n: Int) -> Int {
  let name = long("name", 7)
  var sum = 0
  for i in 0..n {
    let first = Card { name: name, number: i, words: [name, long("own", i % 10)] }
    let all = [first, first, Card { name: "a literal", number: i, words: [] }]
    sum = sum + all.fold(0, fn(n: Int, c: Card) -> Int { n + c.name.len() + c.words.len() })
    let only = [Only(name, i), Only(long("own", i % 10), i)]
    sum = sum + only.fold(0, fn(n: Int, o: Only) -> Int { match o { Only(s, _) => n + s.len() } })
  }
  sum + name.len()
}
"#;

/// Runs `func(n)`, and returns what it gave and the memory after.
fn memory_after(wasm: &[u8], func: &str, n: i64) -> (i64, Vec<u8>) {
    let engine = wasmtime::Engine::default();
    let module = wasmtime::Module::new(&engine, wasm).unwrap();
    let mut linker = wasmtime::Linker::<()>::new(&engine);
    linker.define_unknown_imports_as_traps(&module).unwrap();
    let mut store = wasmtime::Store::new(&engine, ());
    let instance = linker.instantiate(&mut store, &module).unwrap();
    let f = instance
        .get_typed_func::<i64, i64>(&mut store, func)
        .unwrap();
    let result = f.call(&mut store, n).unwrap();
    let memory = instance.get_memory(&mut store, "memory").unwrap();
    (result, memory.data(&store).to_vec())
}

#[test]
fn arrays_free_what_they_hold() {
    let made = by_selfhost("drops", PROGRAM);
    wasmparser::validate(&made).expect("generated module must validate");
    let rust = wasm(PROGRAM);
    for name in ["pairs", "cards"] {
        let of = |module: &[u8], n: i64| {
            let (value, host) = run(module, name, &[n], false).unwrap();
            (value, host.memory_pages)
        };
        for n in [1, 7, 200] {
            assert_eq!(of(&made, n).0, of(&rust, n).0, "{name}({n})");
        }
        let (few, many) = (of(&made, 200).1, of(&made, 20_000).1);
        assert_eq!(few, many, "{name}: memory grew with the iterations");
    }
}

/// The tuples and structs in an array that a `Secret` holds are wiped
/// themselves, not only the texts in them.
#[test]
fn tuples_in_a_secret_array_are_wiped() {
    let n: i64 = 7_316_502_948_113;
    let program = |open: &str, close: &str, expose: &str| {
        format!(
            r#"
pub fn run(n: Int) -> Int {{
  let rows = {open}[(n, "a"), (n, n.to_string())]{close}
  rows{expose}.fold(0, fn(sum: Int, t: (Int, String)) -> Int {{ sum + t.1.len() }})
}}
"#
        )
    };
    for (name, src, left) in [
        ("plain-tuples", program("", "", ""), true),
        (
            "secret-tuples",
            program("Secret.new(", ")", ".expose()"),
            false,
        ),
    ] {
        let module = by_selfhost(name, &src);
        wasmparser::validate(&module).expect("generated module must validate");
        let (got, memory) = memory_after(&module, "run", n);
        assert_eq!(got, 14, "{name}");
        let there = memory.windows(8).any(|w| w == n.to_le_bytes());
        assert_eq!(there, left, "{name}");
    }
}
