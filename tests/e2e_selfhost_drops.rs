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

// Places of an array that hold nothing beside some that do: a static object,
// one that only the array holds, one that is there twice, and one that
// outlives the array. And the same as the fields of a tree.
enum Place { Free, Filled(Array[Place]), Named(String), Fork(Place, String, Place) }

fn held_in(p: Place) -> Int = match p {
  Free => 1
  Filled(xs) => xs.fold(0, fn(n: Int, x: Place) -> Int { n + held_in(x) })
  Named(t) => t.len()
  Fork(a, t, b) => held_in(a) + t.len() + held_in(b)
}

pub fn places(n: Int) -> Int {
  let kept = Named(long("kept", 7))
  var sum = 0
  for i in 0..n {
    let own = Named(long("own", i % 10))
    var xs = Array.filled(6, Free)
    xs[1] = own
    xs[2] = Filled([Free, kept, Named("a literal"), own])
    xs[4] = own
    xs[4] = Free
    let tree = Fork(Fork(Free, "ab", kept), long("t", i % 10), Fork(own, "c", Free))
    sum = sum + held_in(Filled(xs)) + held_in(tree)
    xs[2] = Free
    sum = sum + held_in(Filled(xs))
  }
  sum + held_in(kept) + held_in(Free)
}
"#;

/// Fields of an array's element, read where they are (`element_fields.rs` asks
/// more of the Rust compiler's). Each case makes other objects after, which
/// would take memory that was freed too early.
const FIELDS: &str = r#"
struct Inner { text: String, n: Int }
struct Deep { inner: Inner }
struct Item { name: String, deep: Deep }
struct Two { items: Array[Item], names: Array[String], other: String }

fn long(tag: String, i: Int) -> String = "${tag}-${i % 10}-0123456789012345678901234567890123456789"

fn item(i: Int) -> Item = Item { name: long("name", i), deep: Deep { inner: Inner { text: long("text", i), n: i } } }

fn two(i: Int) -> Two = Two { items: [item(i), item(i + 1)], names: [long("a", i), long("b", i)], other: long("other", i) }

fn one(ok: Bool) -> Int = if ok { 1 } else { 0 }

fn others(i: Int) -> Int = [long("over", i), long("over", i + 1), long("over", i + 2)].len()

fn eat[T](xs: Array[T], x: T) -> Int = xs.push(x).len()

// The array is gone when the fields are used.
pub fn gone(n: Int) -> Int {
  var good = 0
  for i in 0..n {
    var xs = [item(i), item(i + 1)]
    let (name, text) = (xs.at(0).name, xs.at(1).deep.inner.text)
    let inner = xs.at(0).deep.inner
    xs = []
    let _ = others(i)
    good = good + one(name == long("name", i) && text == long("text", i + 1))
    good = good + one(inner.text == long("text", i) && xs.len() == 0)
  }
  good
}

// The index assigns the variable, or takes the array out of it.
pub fn lets_go(n: Int) -> Int {
  var good = 0
  for i in 0..n {
    var xs = [item(i), item(i + 1)]
    let name = xs.at({
      xs = []
      others(i) - 2
    }).name
    good = good + one(name == long("name", i + 1) && xs.len() == 0)
    let a = two(i)
    let plain = a.names.at({
      let taken = a.names
      let k = eat(taken, "x")
      others(i) + k - 5
    })
    good = good + one(plain == long("b", i) && a.other == long("other", i))
    let b = two(i)
    let whole = b.items.at({
      let taken = b.items
      let k = eat(taken, item(0))
      others(i) + k - 5
    })
    good = good + one(whole.name == long("name", i + 1) && b.other == long("other", i))
    let c = two(i)
    let same = c.items.at({
      let taken = c.items
      let k = eat(taken, item(0))
      others(i) + k - 5
    }).deep.inner.text == long("text", i + 1)
    good = good + one(same && c.other == long("other", i))
  }
  good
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
    for name in ["pairs", "cards", "places"] {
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

#[test]
fn fields_of_elements_outlive_their_array() {
    let made = by_selfhost("element-fields", FIELDS);
    wasmparser::validate(&made).expect("generated module must validate");
    for (name, each) in [("gone", 2), ("lets_go", 4)] {
        let of = |n: i64| {
            let (value, host) = run(&made, name, &[n], false).unwrap();
            (value, host.memory_pages)
        };
        let (few, many) = (of(200), of(4_000));
        assert_eq!(few.0, Some(each * 200), "{name}");
        assert_eq!(many.0, Some(each * 4_000), "{name}");
        assert_eq!(few.1, many.1, "{name}: memory grew with the iterations");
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

/// What a program does not call is not in its module. (One instruction that
/// `selfhost/wasm` cannot read, in any function of the runtime, is enough to
/// leave all of them in: they are in every module at first.)
#[test]
fn a_small_program_has_little_of_the_runtime() {
    for (name, src, unused) in [
        (
            "little",
            "pub fn run(n: Int) -> Int = if n < 2 { n } else { run(n - 1) + run(n - 2) }",
            &["ayu.alloc", "ayu.bytes_json_tape", "ayu.str_split"][..],
        ),
        (
            "little-threads",
            "fn one(n: Int) -> Int = n + 1\n\npub fn run(n: Int) -> Int with Spawn = (spawn one(n)).join().unwrap_or(0)",
            &["ayu.bytes_json_tape", "ayu.str_split"][..],
        ),
    ] {
        let made = by_selfhost(name, src);
        assert_eq!(functions_named(&made, "run"), 1, "{name}: no names");
        for function in unused {
            assert_eq!(functions_named(&made, function), 0, "{name}: {function}");
        }
    }
}
