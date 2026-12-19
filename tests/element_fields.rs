//! A field of an array's element (`xs.at(i).name`) is read where it is, with
//! no reference to the element (`lent_element` in `src/codegen.rs`). What goes
//! wrong with the like elsewhere is a use after free: the field is kept after
//! the array is gone, or the index lets go of the array that is being read:
//! it assigns the variable, or takes the array out of it.
//! Each case makes other objects after, which would take the freed memory.

mod common;
use common::*;

const PROGRAM: &str = r#"
struct Inner { text: String, n: Int }
struct Item { name: String, inner: Inner, pair: (String, Int) }
struct Holder { items: Array[Item] }
enum Word { Empty, Whole(Int), Name(String) }

fn long(tag: String, i: Int) -> String = "${tag}-${i % 10}-0123456789012345678901234567890123456789"

fn item(i: Int) -> Item =
  Item { name: long("name", i), inner: Inner { text: long("text", i), n: i % 10 }, pair: (long("pair", i), 1) }

fn one(ok: Bool) -> Int = if ok { 1 } else { 0 }

// Takes the memory that was freed, if any was.
fn others(i: Int) -> Int = [long("over", i), long("over", i + 1), long("over", i + 2)].len()

// Each field, of an element that stays in its array.
pub fn kept(n: Int) -> Int {
  var good = 0
  for i in 0..n {
    let xs = [item(i), item(i + 1)]
    let name = xs.at(0).name
    let text = xs.at(1).inner.text
    let part = xs.at(1).pair.0
    let number = xs.at(1).inner.n + xs.at(0).pair.1
    let _ = others(i)
    good = good + one(name == long("name", i) && text == long("text", i + 1))
    good = good + one(part == long("pair", i + 1) && number == (i + 1) % 10 + 1)
    good = good + one(xs.at(0).name == name && xs.at(1).inner.text == text)
  }
  good
}

// The field is used after the variable is assigned again, which frees the
// array and its elements.
pub fn assigned_after(n: Int) -> Int {
  var good = 0
  for i in 0..n {
    var xs = [item(i), item(i + 1)]
    let name = xs.at(1).name
    let inner = xs.at(0).inner
    xs = []
    let _ = others(i)
    good = good + one(name == long("name", i + 1) && xs.len() == 0)
    good = good + one(inner.text == long("text", i))
  }
  good
}

// The index assigns the variable whose array is read: the array is the one
// there was before.
pub fn index_assigns(n: Int) -> Int {
  var good = 0
  for i in 0..n {
    var xs = [item(i), item(i + 1)]
    let name = xs.at({
      xs = [item(i + 5)]
      let _ = others(i)
      1
    }).name
    good = good + one(name == long("name", i + 1) && xs.len() == 1)
    let text = xs.at({
      xs = []
      let _ = others(i)
      0
    }).inner.text
    good = good + one(text == long("text", i + 5))
  }
  good
}

struct Two { items: Array[Item], names: Array[String], other: String }

fn two(i: Int) -> Two =
  Two { items: [item(i), item(i + 1)], names: [long("a", i), long("b", i)], other: long("other", i) }

fn eat_items(xs: Array[Item]) -> Int = xs.push(item(0)).len()
fn eat_names(xs: Array[String]) -> Int = xs.push("x").len()

// The index takes the array out of the variable, which is not assigned and
// not given away: another field of it is read after. An element, a field of
// one, and one that is compared.
pub fn index_takes(n: Int) -> Int {
  var good = 0
  for i in 0..n {
    let a = two(i)
    let name = a.names.at({
      let taken = a.names
      let k = eat_names(taken)
      let _ = others(i)
      k - 2
    })
    good = good + one(name == long("b", i) && a.other == long("other", i))
    let b = two(i)
    let text = b.items.at({
      let taken = b.items
      let k = eat_items(taken)
      let _ = others(i)
      k - 2
    }).name
    good = good + one(text == long("name", i + 1) && b.other == long("other", i))
    let c = two(i)
    let same = c.items.at({
      let taken = c.items
      let k = eat_items(taken)
      let _ = others(i)
      k - 2
    }).name == long("name", i + 1)
    good = good + one(same && c.other == long("other", i))
  }
  good
}

// The array is a field, or a value no variable holds.
pub fn held_elsewhere(n: Int) -> Int {
  var good = 0
  for i in 0..n {
    var h = Holder { items: [item(i)] }
    let name = h.items.at(0).name
    let made = [item(i + 1), item(i + 2)].at(1).inner.text
    h = Holder { items: [] }
    let _ = others(i)
    good = good + one(name == long("name", i) && h.items.len() == 0)
    good = good + one(made == long("text", i + 2))
  }
  good
}

// An element changed in place after a field of it was read.
pub fn set_after(n: Int) -> Int {
  var good = 0
  for i in 0..n {
    var xs = [item(i)]
    let before = xs.at(0).name
    xs = xs.set(0, item(i + 1))
    let _ = others(i)
    good = good + one(before == long("name", i) && xs.at(0).name == long("name", i + 1))
  }
  good
}

// A field held in one word, which may be a number, a static value or an object.
pub fn words(n: Int) -> Int {
  var good = 0
  for i in 0..n {
    var xs = [("a", Empty), ("b", Whole(i)), ("c", Name(long("word", i)))]
    let (a, b, c) = (xs.at(0).1, xs.at(1).1, xs.at(2).1)
    xs = []
    let _ = others(i)
    good = good + match a { Empty => one(xs.len() == 0), _ => 0 }
    good = good + match b { Whole(k) => one(k == i), _ => 0 }
    good = good + match c { Name(t) => one(t == long("word", i)), _ => 0 }
  }
  good
}

// The only read of its array.
pub fn once(n: Int) -> Int = {
  let xs = [item(n)]
  xs.at(n).name.len()
}
"#;

#[test]
fn a_field_of_an_element_outlives_its_array() {
    for wasm in [wasm(PROGRAM), wasm_no_trace(PROGRAM)] {
        for (name, each) in [
            ("kept", 3),
            ("assigned_after", 2),
            ("index_assigns", 2),
            ("index_takes", 3),
            ("held_elsewhere", 2),
            ("set_after", 1),
            ("words", 3),
        ] {
            let (few, small) = run_and_measure(&wasm, name, 200);
            let (many, large) = run_and_measure(&wasm, name, 4_000);
            assert_eq!(few, each * 200, "{name}");
            assert_eq!(many, each * 4_000, "{name}");
            assert_eq!(small, large, "{name}: memory grew with the iterations");
        }
        assert_eq!(run_and_measure(&wasm, "once", 0).0, 47);
    }
}
