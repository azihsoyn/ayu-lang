//! An element read out of a borrowed array into a variable that is only
//! looked at is borrowed too (`borrowed_source` in `src/perceus.rs`): the
//! array, which the caller holds, keeps it alive, so the read adds no
//! reference and nothing is dropped for it. So is a field of a borrowed
//! variable given to a function that borrows that parameter, which used to
//! make the variable owned. `std/http`'s `route_walk` read a node, its map
//! and a part of the path that way, and counted each.
//!
//! An element that leaves (returned, put in an array, captured by a
//! closure) still takes a reference, and what the caller changes in its
//! array afterwards does not reach it.
//!
//! Bytes added to others (`concat`, and `std/json`'s text between escapes)
//! are only read, so they are lent too.
mod common;
use common::*;
use wasmparser::{Name, NameSectionReader, Operator, Parser, Payload};

const SRC: &str = r#"
struct Node {
  name: String,
  next: Int,
  kids: Array[Int],
}

fn build(n: Int) -> Array[Node] {
  var t: Array[Node] = []
  var i = 0
  while i < n {
    t = t.push(Node { name: "node-${i}", next: if i + 1 < n { i + 1 } else { -1 }, kids: Array.filled(i % 4, i) })
    i = i + 1
  }
  t
}

// Read and looked at; the array goes on to the next call.
fn walk(tree: Array[Node], at: Int) -> Int {
  let node = tree.at(at)
  if node.next < 0 {
    return node.name.len()
  }
  let first = if node.kids.is_empty() { 0 } else { node.kids.at(0) }
  walk(tree, node.next) + node.kids.len() + first
}

// Returned.
fn pick(tree: Array[Node], at: Int) -> Node {
  let node = tree.at(at)
  node
}

// A field put in a new array.
fn names(tree: Array[Node]) -> Array[String] {
  var out: Array[String] = []
  var i = 0
  while i < tree.len() {
    let node = tree.at(i)
    out = out.push(node.name)
    i = i + 1
  }
  out
}

// Captured by a closure.
fn later(tree: Array[Node], at: Int) -> fn() -> Int {
  let node = tree.at(at)
  fn() -> Int { node.name.len() * 10 + node.kids.len() }
}

// Strings of an array compared, as the parts of a path are.
fn count(parts: Array[String], word: String) -> Int {
  var n = 0
  var i = 0
  while i < parts.len() {
    let part = parts.at(i)
    if part == word {
      n = n + 1
    }
    i = i + 1
  }
  n
}

// A field of a tuple in an array, compared.
fn place(pairs: Array[(String, Int)], word: String) -> Int {
  var i = 0
  while i < pairs.len() {
    if pairs.at(i).0 == word {
      return i
    }
    i = i + 1
  }
  -1
}

// Takes the array, and changes it where it is if nobody else holds it.
fn eat(pairs: Array[(String, Int)]) -> String {
  var mine = pairs
  mine = mine.set(0, ("gone", 0))
  mine = mine.push(("pair-0", 1))
  mine.at(mine.len() - 1).0
}

// The right side gives the array away: the left one must outlive that.
fn given_away(n: Int) -> Bool {
  let pairs = pairs_of(n)
  pairs.at(0).0 == eat(pairs)
}

fn pairs_of(n: Int) -> Array[(String, Int)] {
  var t: Array[(String, Int)] = []
  var i = 0
  while i < n {
    t = t.push(("pair-${i}", i))
    i = i + 1
  }
  t
}

// The fields of the tuples a loop goes over, looked at: one by itself, one by
// a function.
fn weight(pairs: Array[(String, Array[Int])]) -> Int {
  var n = 0
  for p in pairs {
    n = n + p.0.len() + sum_of(p.1)
  }
  n
}

fn sum_of(xs: Array[Int]) -> Int {
  var n = 0
  for x in xs {
    n = n + x
  }
  n
}

// And one kept by a function: a reference to the name, none to the tuple.
fn index(pairs: Array[(String, Array[Int])]) -> Map[String, Int] {
  var m: Map[String, Int] = Map.new()
  for p in pairs {
    m = m.insert(p.0, p.1.len())
  }
  m
}

// An array in a tuple nobody else holds, changed where it is: in proportion
// to `n`, where a copy each time would take its square.
fn grown(held: (Array[Int], Int), i: Int) -> (Array[Int], Int) = (held.0.push(i), held.1 + 1)

pub fn grow(n: Int) -> Int {
  var held: (Array[Int], Int) = ([], 0)
  var i = 0
  while i < n {
    held = grown(held, i)
    i = i + 1
  }
  held.0.len() + held.1
}

pub fn weights(n: Int) -> Int {
  var total = 0
  var r = 0
  while r < n {
    let pairs = [("ab", [1, 2]), ("cde", [3]), ("f", [])]
    let m = index(pairs)
    total = total + weight(pairs) * 10 + m.get("ab").unwrap_or(-100) + m.len()
    r = r + 1
  }
  total
}

// Names read in a loop over the tuples, and kept.
fn firsts(pairs: Array[(String, Int)]) -> Array[String] {
  var out: Array[String] = []
  for p in pairs {
    out = out.push(p.0)
  }
  out
}

pub fn tuples(n: Int) -> Int {
  var total = 0
  var r = 0
  while r < n {
    var t = pairs_of(6)
    let name = t.at(2).0
    let all = firsts(t)
    total = total + place(t, "pair-4") * 100 + (if given_away(3) { 10 } else { 0 })
    t = t.set(2, ("a longer name", 9))
    total = total + name.len() + t.at(2).0.len() + t.at(2).1 + all.at(2).len() + place(t, "pair-2")
    r = r + 1
  }
  total
}

// An element of an array the function owns, which it then changes where
// it is: the element must still be there to be read.
pub fn replaced(n: Int) -> Int {
  var total = 0
  var r = 0
  while r < n {
    var t = build(4)
    let node = t.at(1)
    t = t.set(1, Node { name: "other-1", next: 9, kids: [7, 7, 7] })
    let noise = build(4)
    total = total + node.name.len() * 100 + node.next * 10 + node.kids.len() + t.at(1).next + noise.len()
    r = r + 1
  }
  total
}

pub fn rounds(n: Int) -> Int {
  var total = 0
  var r = 0
  while r < n {
    var t = build(20)
    let first = pick(t, 3)
    let all = names(t)
    let f = later(t, 13)
    total = total + walk(t, 0)
    // The caller changes its array where it is: what was taken out of it
    // stays as it was.
    t = t.set(3, Node { name: "changed", next: -1, kids: [] })
    t = t.set(13, Node { name: "x", next: -1, kids: [] })
    total = total + first.name.len() + first.kids.len() + all.at(3).len() + f() + count(all, "node-7") + walk(t, 0)
    r = r + 1
  }
  total
}
"#;

/// What one round gives, worked out as the program does.
fn one_round() -> i64 {
    let n = 20i64;
    let names: Vec<String> = (0..n).map(|i| format!("node-{i}")).collect();
    let kids = |i: i64| i % 4;
    let first = |i: i64| if kids(i) == 0 { 0 } else { i };
    // The tree as built, then with 3 and 13 replaced.
    let walk = |changed: bool| {
        let mut sum = 0;
        let mut at = 0;
        loop {
            if changed && (at == 3 || at == 13) {
                return sum + if at == 3 { 7 } else { 1 };
            }
            if at == n - 1 {
                return sum + names[at as usize].len() as i64;
            }
            sum += kids(at) + first(at);
            at += 1;
        }
    };
    walk(false)
        + names[3].len() as i64
        + kids(3)
        + names[3].len() as i64
        + (names[13].len() as i64 * 10 + kids(13))
        + 1
        + walk(true)
}

#[test]
fn borrowed_elements_give_what_owned_ones_did_and_leak_nothing() {
    let wasm = wasm_no_trace(SRC);
    let (one, _) = run_and_measure(&wasm, "rounds", 1);
    assert_eq!(one, one_round());
    let (small, pages_small) = run_and_measure(&wasm, "rounds", 10);
    let (large, pages_large) = run_and_measure(&wasm, "rounds", 3_000);
    assert_eq!((small, large), (10 * one, 3_000 * one));
    assert_eq!(pages_small, pages_large, "memory grows with the rounds");
    let (replaced, pages_one) = run_and_measure(&wasm, "replaced", 1);
    assert_eq!(replaced, 600 + 20 + 1 + 9 + 4);
    let (many, pages_many) = run_and_measure(&wasm, "replaced", 3_000);
    assert_eq!((many, pages_many), (3_000 * replaced, pages_one));
    let (tuples, pages_one) = run_and_measure(&wasm, "tuples", 1);
    assert_eq!(tuples, 400 + 10 + 6 + 13 + 9 + 6 - 1);
    let (many, pages_many) = run_and_measure(&wasm, "tuples", 3_000);
    assert_eq!((many, pages_many), (3_000 * tuples, pages_one));
    let (weights, pages_one) = run_and_measure(&wasm, "weights", 1);
    assert_eq!(weights, (6 + 6) * 10 + 2 + 3);
    let (many, pages_many) = run_and_measure(&wasm, "weights", 3_000);
    assert_eq!((many, pages_many), (3_000 * weights, pages_one));
    assert_eq!(run_and_measure(&wasm, "grow", 1_000).0, 2_000);
    // The same with trace points, where nothing is expanded.
    let (traced, _) = run_and_measure(&common::wasm(SRC), "rounds", 10);
    assert_eq!(traced, small);
}

/// The drops each function calls, by the name of the function.
fn drops_in(w: &[u8], func: &str) -> Vec<String> {
    let mut names = std::collections::HashMap::new();
    let mut bodies = Vec::new();
    let mut imported = 0;
    for payload in Parser::new(0).parse_all(w) {
        match payload.unwrap() {
            Payload::ImportSection(r) => {
                imported = r
                    .into_imports()
                    .filter(|i| matches!(i.as_ref().unwrap().ty, wasmparser::TypeRef::Func(_)))
                    .count() as u32;
            }
            Payload::CodeSectionEntry(body) => {
                let mut called = Vec::new();
                for op in body.get_operators_reader().unwrap() {
                    if let Operator::Call { function_index } = op.unwrap() {
                        called.push(function_index);
                    }
                }
                bodies.push(called);
            }
            Payload::CustomSection(c) if c.name() == "name" => {
                let r = NameSectionReader::new(wasmparser::BinaryReader::new(
                    c.data(),
                    c.data_offset(),
                ));
                for n in r {
                    if let Name::Function(map) = n.unwrap() {
                        for naming in map {
                            let naming = naming.unwrap();
                            names.insert(naming.index, naming.name.to_string());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let at = names
        .iter()
        .find(|(_, n)| n.as_str() == func)
        .map(|(i, _)| *i)
        .unwrap();
    bodies[(at - imported) as usize]
        .iter()
        .filter_map(|c| names.get(c))
        .filter(|n| n.starts_with("ayu.drop"))
        .cloned()
        .collect()
}

#[test]
fn an_element_only_looked_at_is_not_counted() {
    let wasm = wasm_no_trace(SRC);
    assert_eq!(drops_in(&wasm, "walk"), Vec::<String>::new());
    assert_eq!(drops_in(&wasm, "count"), Vec::<String>::new());
    assert_eq!(drops_in(&wasm, "place"), Vec::<String>::new());
}

const APPENDS: &str = r#"
struct Held {
  bytes: Bytes,
  n: Int,
}

fn joined(a: Bytes, b: Bytes) -> Bytes = a.concat(b)

fn twice(b: Bytes) -> Bytes = b.concat(b)

fn of_field(a: Bytes, held: Held) -> Bytes = a.concat(held.bytes)

fn text(b: Bytes) -> String = b.decode_utf8().unwrap_or("not UTF-8")

fn round(i: Int) -> String {
  let a = "ab${i}".to_bytes()
  let b = "cd".to_bytes()
  var out = joined(a, b)
  // Both are still what they were.
  out = out.concat(a).concat(b)
  // Added to itself, shared and alone.
  let kept = out
  out = out.concat(out)
  out = twice(out.subbytes(0, 3))
  var alone = "xy".to_bytes()
  alone = alone.concat(alone)
  // From a field, whose struct goes on.
  let held = Held { bytes: alone, n: i }
  out = of_field(out, held).concat(held.bytes)
  // In a loop, from the same bytes and from what grows.
  for _ in 0..3 {
    out = out.concat(b)
    out = out.concat(out.subbytes(0, 1))
  }
  text(kept) + "|" + text(out) + "|" + text(a) + text(b) + "${held.n}"
}

pub fn main() with Stdio {
  print(round(7))
}

pub fn rounds(n: Int) -> Int {
  var total = 0
  for i in 0..n {
    total = total + round(i % 10).len()
  }
  total
}
"#;

/// Bytes added to themselves are copied first, so the ones read are still
/// there: elsewhere an append whose source is its destination has read
/// memory that growing it had freed (`std::vector::insert` of its own
/// range).
#[test]
fn bytes_added_to_others_are_lent() {
    assert_eq!(
        lines(APPENDS),
        ["ab7cdab7cd|ab7ab7xyxyxyxycdacdacda|ab7cd7"]
    );
    let wasm = wasm_no_trace(APPENDS);
    let (one, _) = run_and_measure(&wasm, "rounds", 1);
    let (small, pages_small) = run_and_measure(&wasm, "rounds", 10);
    let (large, pages_large) = run_and_measure(&wasm, "rounds", 3_000);
    assert_eq!((small, large), (10 * one, 3_000 * one));
    assert_eq!(pages_small, pages_large, "memory grows with the rounds");
    let of_bytes = |w: &[u8], f: &str| {
        let drops = drops_in(w, f);
        drops.iter().filter(|d| *d == "ayu.drop[Bytes]").count()
    };
    // The reader of JSON hands its text down to what reads the escapes.
    let json = wasm_no_trace(
        "import \"std/json\"\npub fn main() with Stdio {\n  match json.parse(\"[1, {}]\") {\n    Ok(v) => print(json.write(v))\n    Err(e) => print(e.message)\n  }\n}\n",
    );
    for f in ["element", "array", "object"] {
        assert_eq!(of_bytes(&json, &format!("std/json:{f}")), 0, "{f}");
    }
}

/// A tuple's field read in place keeps what was true of it before: one
/// handed on takes no reference to its tuple, and an array in a tuple that
/// nobody else holds is changed where it is.
#[test]
fn a_tuples_field_is_read_in_place() {
    let wasm = wasm_no_trace(SRC);
    assert_eq!(drops_in(&wasm, "weight"), Vec::<String>::new());
    let of_tuples = drops_in(&wasm, "index")
        .into_iter()
        .filter(|d| d.contains("Tuple"))
        .collect::<Vec<_>>();
    assert_eq!(of_tuples, Vec::<String>::new());
    assert_linear(&wasm, "grow", 500);
}

/// The place of an element may leave the function: the read is not borrowed
/// then, and what was read before is dropped on the way out.
const LEAVES: &str = r#"
struct Part { name: String, sizes: Array[Int] }
struct Box { parts: Array[Part], name: String }

fn place(parts: Array[Part], name: String) -> Option[Int] {
  for i in 0..parts.len() {
    if parts.at(i).name == name {
      return Some(i)
    }
  }
  None
}

fn of(parts: Array[Part], name: String) -> Option[Int] {
  let p = parts.at(place(parts, name)?)
  Some(p.name.len() + p.sizes.len())
}

fn inside(b: Box, name: String, other: String) -> Option[Int] {
  let sizes = b.parts.at(place(b.parts, name)?).sizes
  let n = sizes.at(place(b.parts, other)?)
  Some(n + sizes.len())
}

// As an argument of a function that borrows it, and in a loop.
fn size(p: Part) -> Int = p.name.len() * 10 + p.sizes.len()

fn all(parts: Array[Part], names: Array[String]) -> Int {
  var sum = 0
  for i in 0..names.len() {
    let p = parts.at(match place(parts, names.at(i)) {
      Some(k) => k
      None => continue
    })
    sum = sum + size(p) + size(parts.at(match place(parts, names.at(0)) {
      Some(k) => k
      None => break
    }))
  }
  sum
}

pub fn rounds(n: Int) -> Int {
  var total = 0
  for i in 0..n {
    let parts = [Part { name: "a${i - i}", sizes: [5, 6] }, Part { name: "long", sizes: [7, 8, 9] }]
    let b = Box { parts: parts, name: "box" }
    total = total + of(parts, "long").unwrap_or(0) + of(parts, "none").unwrap_or(1000)
    total = total + inside(b, "long", "a0").unwrap_or(0) + inside(b, "long", "none").unwrap_or(2000) + inside(b, "none", "a0").unwrap_or(4000)
    total = total + all(parts, ["a0", "none", "long"])
  }
  total
}
"#;

#[test]
fn an_element_whose_place_may_leave_is_read_and_leaks_nothing() {
    let wasm = wasm_no_trace(LEAVES);
    let (one, pages_one) = run_and_measure(&wasm, "rounds", 1);
    let (short, long) = (2 * 10 + 2, 4 * 10 + 3);
    let of = (4 + 3) + 1000;
    let inside = (7 + 3) + 2000 + 4000;
    assert_eq!(one, of + inside + (short + short) + (long + short));
    let (many, pages_many) = run_and_measure(&wasm, "rounds", 3_000);
    assert_eq!((many, pages_many), (3_000 * one, pages_one));
    // The same with trace points.
    let (traced, _) = run_and_measure(&common::wasm(LEAVES), "rounds", 10);
    assert_eq!(traced, 10 * one);
}
