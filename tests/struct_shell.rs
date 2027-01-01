//! A struct built after a variable of its type is read for the last time
//! may take that variable's memory (`shells_in` in `src/codegen.rs`): if
//! nothing else holds the object, what is left in its fields is let go and
//! the new struct is written over it, in place of freeing it where the
//! function returns and allocating again. `Map.insert` builds its result so,
//! from `self`. A build with trace points takes no memory over: both builds
//! must give the same results, and memory must not grow with the rounds.
mod common;
use ayu::runtime::{RunOptions, Runner};
use common::{run_and_measure, wasm, wasm_no_trace};

const SRC: &str = r#"
struct Acc {
  items: Array[Int],
  name: String,
  count: Int,
  tag: String,
}

struct Pair {
  a: Int,
  b: Int,
}

fn long(n: Int) -> String = "name-0123456789012345678901234567890123456789-${n}"

fn fresh() -> Acc = Acc { items: Array.new(), name: long(0), count: 0, tag: "t" }

// `name` is not read: it is let go when the memory is taken. (`items` is
// assigned again, so `a` is owned, not borrowed: its fields move out. The
// last read is of a number, as in `Map.insert`: a last read of an object
// takes `a` itself, which is let go there.)
fn add(a: Acc, x: Int) -> Acc {
  var items = a.items
  let tag = a.tag
  let count = a.count
  items = items.push(x)
  Acc { items: items, name: long(x), count: count + 1, tag: tag }
}

// Built in a loop, with a `return`, as `Map.insert` does.
fn bump(a: Acc, n: Int) -> Acc {
  var items = a.items
  let name = a.name
  let tag = a.tag
  let count = a.count
  var i = 0
  while i < n {
    if i == 3 {
      return Acc { items: items.push(i), name: name, count: count + 100, tag: tag }
    }
    items = items.push(i)
    i = i + 1
  }
  Acc { items: items, name: name, count: count + n, tag: tag }
}

// Only looked at: a borrowed parameter, whose object the caller holds.
fn copy(a: Acc) -> Acc {
  let c = a.count
  let n = a.items.len()
  Acc { items: Array.new(), name: "", count: c * 10 + n, tag: "" }
}

// Read in the struct that is built: its memory is not taken.
fn swap(p: Pair) -> Pair = Pair { a: p.b, b: p.a }

// The same with a variable the function owns: `r` is read while the new
// struct's fields are written, so writing them over `r` would change it.
fn flip(n: Int) -> Pair {
  var r = Pair { a: n, b: n * 2 + 1 }
  r = Pair { a: r.a + 1, b: r.b }
  Pair { a: r.b, b: r.a }
}

fn show(a: Acc) -> Int {
  var t = 0
  for x in a.items {
    t = t * 31 % 1000003 + x
  }
  t * 1000 + a.count * 10 + a.name.len() + a.tag.len()
}

pub fn adds(n: Int) -> Int {
  var a = fresh()
  var i = 0
  while i < n {
    a = add(a, i)
    i = i + 1
  }
  show(a)
}

pub fn bumps(n: Int) -> Int = show(bump(add(fresh(), 7), n))

// Held twice: the copy that is kept is as it was.
pub fn shared(n: Int) -> Int {
  let a = add(fresh(), n)
  let kept = a
  let b = add(a, n + 1)
  show(kept) * 7 + show(b)
}

pub fn copies(n: Int) -> Int {
  let a = add(add(fresh(), n), n)
  let b = copy(a)
  show(a) * 7 + show(b)
}

pub fn swaps(n: Int) -> Int {
  let p = swap(Pair { a: n, b: n * 2 + 1 })
  let q = flip(n)
  (p.a * 1000 + p.b) * 1000000 + q.a * 1000 + q.b
}

// Each arm builds the node again of its own fields (`perceus::rebuilt_in`:
// the arms are ways of their own), so `e` is owned, and its memory is the
// new node's.
enum Node {
  Leaf(Int),
  Add(E, E),
  Neg(E),
}

struct E {
  id: Int,
  kind: Node,
  span: Int,
}

fn walk(e: E) -> E = match e.kind {
  Add(a, b) => E { id: e.id + 1, kind: Add(walk(a), walk(b)), span: e.span },
  Neg(a) => E { id: e.id + 1, kind: Neg(walk(a)), span: e.span },
  Leaf(k) => E { id: e.id + 1, kind: Leaf(k + 1), span: e.span },
}

fn tree(d: Int) -> E = if d == 0 {
  E { id: 0, kind: Leaf(d), span: 0 }
} else {
  E { id: d, kind: Add(tree(d - 1), E { id: 0, kind: Neg(tree(d - 1)), span: d }), span: d }
}

fn sum(e: E) -> Int = match e.kind {
  Leaf(n) => n + e.id,
  Add(a, b) => sum(a) + sum(b) + e.id,
  Neg(a) => e.span - sum(a),
}

pub fn trees(rounds: Int) -> Int {
  var t = tree(6)
  var k = 0
  while k < rounds {
    t = walk(t)
    k = k + 1
  }
  sum(t)
}

// Built and dropped round after round: what the shells held is freed.
pub fn churn(rounds: Int) -> Int {
  var total = 0
  var k = 0
  while k < rounds {
    var a = fresh()
    var i = 0
    while i < 20 {
      a = add(a, i + k)
      i = i + 1
    }
    total = total + show(a) % 1000
    k = k + 1
  }
  total
}
"#;

#[test]
fn both_builds_agree() {
    let (traced, plain) = (wasm(SRC), wasm_no_trace(SRC));
    let runners = [Runner::new(&traced).unwrap(), Runner::new(&plain).unwrap()];
    let call = |name: &str, n: i64| -> Vec<Option<i64>> {
        runners
            .iter()
            .map(|r| r.call(name, &[n], RunOptions::default()).unwrap().0)
            .collect()
    };
    for name in [
        "adds", "bumps", "shared", "copies", "swaps", "churn", "trees",
    ] {
        for n in [0, 1, 2, 5, 40] {
            let got = call(name, n);
            assert_eq!(got[0], got[1], "{name}({n})");
        }
    }
    assert_eq!(
        call("swaps", 5)[1],
        Some((11 * 1000 + 5) * 1_000_000 + 11 * 1000 + 6)
    );
}

#[test]
fn what_the_shells_held_is_freed() {
    let wasm = wasm_no_trace(SRC);
    let (_, small) = run_and_measure(&wasm, "churn", 100);
    let (_, large) = run_and_measure(&wasm, "churn", 20_000);
    assert_eq!(small, large, "memory grew with the rounds");
    let (_, small) = run_and_measure(&wasm, "trees", 10);
    let (_, large) = run_and_measure(&wasm, "trees", 5_000);
    assert_eq!(small, large, "a tree rebuilt in place grew");
}

/// `p.f = v` and `p = P { ... p.g ... }`, in loops and arms: the variable's
/// next value takes the memory of the one before, if nothing else holds it.
const ASSIGNED: &str = r#"
struct P {
  name: String
  xs: Array[Int]
  n: Int
}

struct Box {
  p: P
  q: Option[P]
}

fn fresh(k: Int) -> P = P { name: "a name that is an object ${k}", xs: [k, k + 1], n: k }

fn value(p: P) -> Int = p.name.len() * 100000 + p.xs.fold(0, fn(a: Int, x: Int) -> Int { a * 3 + x }) * 100 + p.n

// Alone, but for the values that are kept in between.
pub fn kept(n: Int) -> Int {
  var p = fresh(1)
  var kept: Array[P] = []
  for i in 0..n {
    if i % 3 == 0 && i < 9 {
      kept = kept.push(p)
    }
    p.name = "${p.name.len()}+${i}"
    p.xs[0] += i
    p.n = p.xs.len() + p.name.len()
  }
  kept.fold(value(p), fn(a: Int, k: P) -> Int { a * 7 % 1000003 + value(k) })
}

// A field given itself, and read before into a variable that is used after.
pub fn again(n: Int) -> Int {
  var p = fresh(2)
  var all = 0
  for i in 0..n {
    p.xs = p.xs
    let name = p.name
    let xs = p.xs
    p.name = "n${i}"
    p.xs = [i]
    all = (all * 5 + name.len() + xs[0] + value(p)) % 1000003
  }
  all
}

pub fn parts(n: Int) -> Int {
  var b = Box { p: fresh(3), q: None }
  var all = 0
  for i in 0..n {
    b.q = if i % 2 == 0 { Some(b.p) } else { None }
    b.p.n = i
    b.p.xs[1] = i * 7
    all = (all * 5 + b.q.map(value).unwrap_or(1) + value(b.p)) % 1000003
  }
  all
}

pub fn ways(n: Int) -> Int {
  var p = fresh(n)
  while p.n > 0 {
    p = match p.n % 2 {
      0 => P { name: p.name, xs: [p.n], n: p.n / 2 }
      _ => P { name: "${p.n}", xs: p.xs, n: p.n - 1 }
    }
  }
  value(p)
}

// Leaves while the fields are worked out.
pub fn left(n: Int) -> Int = leaving(n).unwrap_or(-1)

fn leaving(n: Int) -> Option[Int] {
  var p = fresh(4)
  for i in 0..n {
    p.xs = [p.xs.get(if i < 30 { 0 } else { 9 })? + 1]
  }
  Some(value(p))
}

struct Flat {
  a: Int
  b: Int
}

pub fn flat(n: Int) -> Int {
  var p = Flat { a: 0, b: 1 }
  for i in 0..n {
    p.a += i
    p.b = p.a - p.b
  }
  p.a + p.b
}
"#;

#[test]
fn a_variables_next_value_takes_the_memory_of_the_last() {
    let taken = wasm_no_trace(ASSIGNED);
    let runners = [
        Runner::new(&wasm(ASSIGNED)).unwrap(),
        Runner::new(&taken).unwrap(),
    ];
    for name in ["kept", "again", "parts", "ways", "left", "flat"] {
        for n in [0, 1, 2, 5, 40] {
            let got = runners
                .each_ref()
                .map(|r| r.call(name, &[n], RunOptions::default()).unwrap().0);
            assert_eq!(got[0], got[1], "{name}({n})");
        }
        let (_, small) = run_and_measure(&taken, name, 100);
        let (_, large) = run_and_measure(&taken, name, 20_000);
        assert_eq!(small, large, "{name}: memory grew with the rounds");
    }
}

#[test]
fn a_field_that_is_assigned_makes_no_object() {
    let made = |field: &str| {
        let dir = std::env::temp_dir().join(format!("ayu-shell-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("main.ayu");
        let main = format!(
            "struct F {{\n  a: Int\n  b: Int\n}}\n\npub fn main() with Stdio {{\n  var p = F {{ a: 0, b: 1 }}\n  for i in 0..1000 {{\n    {field}\n  }}\n  print(p.a + p.b)\n}}\n"
        );
        std::fs::write(&file, main).unwrap();
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(["run", "--counts"])
            .arg(&file)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        let _ = std::fs::remove_dir_all(&dir);
        let line = said.lines().find(|l| l.starts_with("counts:"));
        line.expect(&said).to_string()
    };
    assert_eq!(made("p.a += i"), made("let _ = i"));
}
