//! A field read into a variable that is then given to `push`, `set` or
//! `pop` comes out of an object the function owns, unshared, as it already
//! did when the variable was assigned again (`updated` in `borrow`,
//! `src/perceus.rs`). From a borrowed parameter, each update copied the
//! whole array: `var items = a.items; Acc { items: items.push(x), ... }`
//! called n times took time n². Now it takes time n, and a caller that keeps
//! the object still sees it as it was.
mod common;
use common::*;

const SRC: &str = r#"
struct Acc {
  items: Array[Int],
  count: Int,
}

fn add(a: Acc, x: Int) -> Acc {
  var items = a.items
  let count = a.count
  Acc { items: items.push(x), count: count + 1 }
}

fn put(a: Acc, at: Int, x: Int) -> Acc {
  var items = a.items
  Acc { items: items.set(at, x), count: a.count }
}

fn drop_last(a: Acc) -> Acc {
  var items = a.items
  Acc { items: items.pop(), count: a.count - 1 }
}

fn total(a: Acc) -> Int {
  var t = 0
  for x in a.items {
    t = t * 31 % 1000003 + x
  }
  t * 1000 + a.items.len() * 10 + a.count
}

pub fn adds(n: Int) -> Int {
  var a = Acc { items: Array.new(), count: 0 }
  var i = 0
  while i < n {
    a = add(a, i)
    i = i + 1
  }
  total(a)
}

pub fn puts(n: Int) -> Int {
  var a = Acc { items: Array.filled(n, 0), count: 0 }
  var i = 0
  while i < n {
    a = put(a, i, i * 3)
    i = i + 1
  }
  total(a)
}

pub fn pops(n: Int) -> Int {
  var a = Acc { items: Array.filled(n, 1), count: n }
  var i = 0
  while i < n / 2 {
    a = drop_last(a)
    i = i + 1
  }
  total(a)
}

// The caller keeps `a`: what it holds is as it was.
pub fn kept(n: Int) -> Int {
  var a = Acc { items: Array.new(), count: 0 }
  var i = 0
  while i < n {
    a = add(a, i)
    i = i + 1
  }
  let b = add(a, 1000)
  let c = put(a, 0, 77)
  let d = drop_last(a)
  ((total(a) * 7 + total(b)) * 7 + total(c)) * 7 + total(d)
}
"#;

fn total(items: &[i64], count: i64) -> i64 {
    let mut t = 0i64;
    for x in items {
        t = t * 31 % 1_000_003 + x;
    }
    t * 1000 + items.len() as i64 * 10 + count
}

#[test]
fn the_updates_are_right() {
    let wasm = wasm(SRC);
    let call = |name: &str, n: i64| run(&wasm, name, &[n], false).unwrap().0;
    let n = 50;
    let added: Vec<i64> = (0..n).collect();
    assert_eq!(call("adds", n), Some(total(&added, n)));
    let put: Vec<i64> = (0..n).map(|i| i * 3).collect();
    assert_eq!(call("puts", n), Some(total(&put, 0)));
    assert_eq!(call("pops", n), Some(total(&[1; 25], 25)));
    let (a, mut b, mut c, d) = (added.clone(), added.clone(), added.clone(), &added[..49]);
    b.push(1000);
    c[0] = 77;
    let want = ((total(&a, n) * 7 + total(&b, n + 1)) * 7 + total(&c, n)) * 7 + total(d, n - 1);
    assert_eq!(call("kept", n), Some(want));
}

#[test]
fn each_update_is_in_place() {
    let wasm = wasm(SRC);
    for name in ["adds", "puts", "pops"] {
        assert_linear(&wasm, name, 2_000);
    }
}
