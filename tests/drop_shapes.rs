//! The functions that free a value (`drop_function` in `src/codegen.rs`)
//! ask first whether the reference is the only one, loop only for a type
//! whose last field is of the same type, and test an enum's variants each in
//! the `else` of the one before. What goes wrong with the like elsewhere: a
//! variant that is passed over leaks what it holds, a shared value is freed
//! while something holds it, a static one is written to or freed, and a long
//! list takes the stack. So each shape is made and dropped many times: the
//! memory must not grow, and what is still held must read as it was.

mod common;
use common::*;

const PROGRAM: &str = r#"
// Every variant holds something else, or nothing; the last is the type's own.
enum Shape {
  Nothing
  Number(Int)
  Text(String)
  Many(Array[String])
  Both(String, Array[Int])
  Pair(Shape, Shape)
  Then(String, Shape)
}

// The type's own field is not the last that is counted.
enum Back { End, Link(Back, String) }

struct Held { name: String, shape: Shape, n: Int }

fn long(tag: String, i: Int) -> String = "${tag}-${i}-0123456789012345678901234567890123456789"

fn shape(kind: Int, i: Int) -> Shape = match kind {
  0 => Nothing
  1 => Number(i)
  2 => Text(long("text", i))
  3 => Many([long("a", i), long("b", i), "a literal"])
  4 => Both(long("both", i), [i, i + 1, i + 2])
  5 => Pair(Text(long("left", i)), Many([long("right", i)]))
  6 => Then(long("then", i), Then("a literal", Text(long("end", i))))
  _ => Text("a literal")
}

fn size(s: Shape) -> Int = match s {
  Nothing => 1
  Number(_) => 2
  Text(t) => t.len()
  Many(xs) => xs.fold(0, fn(n, x) { n + x.len() })
  Both(t, xs) => t.len() + xs.len()
  Pair(a, b) => size(a) + size(b)
  Then(t, s) => t.len() + size(s)
}

// Each variant as the only reference, and as one of two, where the other is
// read after the first has gone.
pub fn variants(n: Int) -> Int {
  var sum = 0
  for i in 0..n {
    for kind in 0..8 {
      sum = sum + size(shape(kind, i % 10))
      let kept = shape(kind, i % 10)
      let held = Held { name: long("held", i % 10), shape: kept, n: i }
      sum = sum + size(held.shape) + held.name.len()
      let again = [held, Held { name: "a literal", shape: kept, n: 0 }]
      sum = sum + again.fold(0, fn(n, h) { n + size(h.shape) })
      sum = sum + size(kept)
    }
  }
  sum
}

fn expected_of(kind: Int) -> Int = size(shape(kind, 0))

pub fn expected(n: Int) -> Int {
  var one = 0
  for kind in 0..8 {
    one = one + 5 * expected_of(kind) + long("held", 0).len()
  }
  one * n
}

fn chain(n: Int) -> Shape {
  var s = Text("the end")
  for i in 0..n {
    s = Then("x", s)
  }
  s
}

// A long list by its last field, dropped, and dropped with another holding
// its tail.
pub fn chains(n: Int) -> Int {
  let tail = chain(5)
  var sum = 0
  for _ in 0..3 {
    let whole = Then("y", chain(n))
    let other = Then("z", tail)
    sum = sum + size(other)
    sum = sum + match whole {
      Then(t, _) => t.len()
      _ => 0
    }
  }
  sum + size(tail)
}

fn depth(b: Back) -> Int = match b {
  End => 0
  Link(rest, t) => depth(rest) + t.len()
}

pub fn backs(n: Int) -> Int {
  var sum = 0
  for i in 0..n {
    var b = End
    for k in 0..10 {
      b = Link(b, long("b", k))
    }
    sum = sum + depth(b)
  }
  sum
}

// Held in one word: the numbers have no cell, so there is nothing to free.
enum Word { Empty, Whole(Int), Part(Float), Name(String), List(Array[Word]) }

fn word(kind: Int, i: Int) -> Word = match kind {
  0 => Empty
  1 => Whole(i)
  2 => Whole(4611686018427387904 + i)
  3 => Part(0.5)
  4 => Name(long("word", i))
  5 => Name("a literal")
  _ => List([Whole(i), Part(1.5), Name(long("in", i)), List([Empty, Name(long("deep", i))])])
}

fn width(w: Word) -> Int = match w {
  Empty => 1
  Whole(_) => 2
  Part(_) => 3
  Name(t) => t.len()
  List(xs) => xs.fold(0, fn(n, x) { n + width(x) })
}

pub fn words(n: Int) -> Int {
  var sum = 0
  for i in 0..n {
    for kind in 0..7 {
      let w = word(kind, i % 10)
      let twice = [w, List([w, w])]
      sum = sum + twice.fold(0, fn(n, x) { n + width(x) }) + width(w)
    }
  }
  sum
}

// One string in many places: its count goes up and comes back to one.
pub fn shared(n: Int) -> Int {
  let name = long("name", 7)
  var sum = 0
  for i in 0..n {
    let rows = [0, 1, 2, 3].map(fn(k) { Held { name: name, shape: Text(name), n: k } })
    sum = sum + rows.fold(0, fn(n, h) { n + h.name.len() + size(h.shape) })
  }
  sum + name.len()
}

// Tuples and structs in arrays, which an array drops in its own loop: with a
// name that others hold too, one of its own and a literal; with an element
// that outlives the array, and one that is in it twice.
pub fn pairs(n: Int) -> Int {
  let name = long("name", 7)
  let kept = (name, Text(long("kept", 7)))
  var sum = 0
  for i in 0..n {
    let own = long("own", i % 10)
    let twice = (own, Text(own))
    let rows = [(name, Text(name)), ("a literal", Nothing), kept, twice, twice, (long("last", i % 10), Number(i))]
    sum = sum + rows.fold(0, fn(n, r) { n + r.0.len() + size(r.1) })
    let wide = [(i, name, 0.5, [name, own]), (i, own, 1.5, [])]
    sum = sum + wide.fold(0, fn(n, r) { n + r.1.len() + r.3.len() })
    let last = rows.at(3)
    sum = sum + last.0.len() + own.len()
  }
  sum + kept.0.len() + size(kept.1) + name.len()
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

#[test]
fn every_shape_is_freed_once_and_only_when_nothing_holds_it() {
    for wasm in [wasm(PROGRAM), wasm_no_trace(PROGRAM)] {
        let run = |name: &str, n: i64| run_and_measure(&wasm, name, n);
        for n in [1, 300] {
            assert_eq!(run("variants", n).0, run("expected", n).0);
        }
        for name in ["variants", "backs", "words", "shared", "pairs", "places"] {
            let (_, few) = run(name, 200);
            let (_, many) = run(name, 4_000);
            assert_eq!(few, many, "{name}: memory grew with the iterations");
        }
        // "b-k-" and 40 digits, ten times.
        assert_eq!(run("backs", 3).0, 3 * 10 * 44);
        // 1, 2, 2, 3, "word-k-" and 40 digits, 9, and the list's 2, 3,
        // "in-k-" and 40, 1 and "deep-k-" and 40; each four times.
        let each = 1 + 2 + 2 + 3 + 47 + 9 + (2 + 3 + 45 + 1 + 47);
        assert_eq!(run("words", 3).0, 3 * 4 * each);
        // "name-7-" and 40 digits, eight times, and once after.
        assert_eq!(run("shared", 3).0, 3 * 8 * 47 + 47);
        // Names and texts have 47 ("name", "kept", "last") or 46 ("own").
        let rows = (47 + 47) + (9 + 1) + (47 + 47) + 2 * (46 + 46) + (47 + 2);
        let each = rows + (47 + 2 + 46) + (46 + 46);
        assert_eq!(run("pairs", 3).0, 3 * each + 3 * 47);
        // Names have 47 ("kept"), 46 ("own"), 44 ("t"). Four places are free,
        // then five, beside "own" and what the third place holds; the tree
        // has two free ones, "ab" and "c".
        let held = 1 + 47 + 9 + 46;
        let each = (4 + 46 + held) + (1 + 2 + 47 + 44 + 46 + 1 + 1) + (5 + 46);
        assert_eq!(run("places", 3).0, 3 * each + 47 + 1);
    }
}

#[test]
fn a_long_list_is_freed_without_the_stack() {
    for wasm in [wasm(PROGRAM), wasm_no_trace(PROGRAM)] {
        // The tail is "x" five times and "the end": 12; "z" and the tail,
        // and "y", three times.
        let (sum, _) = run_and_measure(&wasm, "chains", 500_000);
        assert_eq!(sum, 3 * (13 + 1) + 12);
    }
}
