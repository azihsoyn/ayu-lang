//! A loop that pushes to an array at most once a round, for at most
//! `end - at` rounds, is written twice (`reserved_in` in `src/codegen.rs`):
//! where the array is the loop's own and has that much room when it
//! begins, its `push`es go without their check. Each program here runs in
//! a build with trace points, which has only the loop as written, and in
//! one without, which has both: they must agree, whichever copy runs.
mod common;
use ayu::runtime::{RunOptions, Runner};
use common::{wasm, wasm_no_trace};
use wasmparser::{Operator, Parser, Payload};

const SRC: &str = r#"
fn sum(xs: Array[Int]) -> Int {
  var t = 0
  for x in xs {
    t = t * 31 % 1000000007 + x
  }
  t * 1000 + xs.len()
}

// `map`: the prelude's loop, room made by `with_capacity`.
pub fn mapped(n: Int) -> Int {
  var xs: Array[Int] = Array.new()
  var i = 0
  while i < n {
    xs = xs.push(i)
    i = i + 1
  }
  sum(xs.map(fn(x: Int) -> Int { x * 3 + 1 }))
}

// Room for every round, for fewer, and for none.
pub fn room(cap: Int, n: Int) -> Int {
  var out: Array[Int] = Array.with_capacity(cap)
  var i = 0
  while i < n {
    out = out.push(i * 7)
    i = i + 1
  }
  sum(out)
}

// `<=`, with room for exactly the rounds, or one fewer.
pub fn through(cap: Int, n: Int) -> Int {
  var out: Array[Int] = Array.with_capacity(cap)
  var i = 0
  while i <= n {
    out = out.push(i + 5)
    i = i + 1
  }
  sum(out)
}

// A constant end.
pub fn constant(cap: Int) -> Int {
  var out: Array[Int] = Array.with_capacity(cap)
  var i = 0
  while i < 20 {
    out = out.push(i)
    i = i + 1
  }
  sum(out)
}

// A count that starts below 0: `end - at` is more than the room.
pub fn below(from: Int, cap: Int) -> Int {
  var out: Array[Int] = Array.with_capacity(cap)
  var i = from
  while i < 10 {
    out = out.push(i)
    i = i + 1
  }
  sum(out)
}

// The array is held elsewhere too: the loop must copy it, not write in it.
pub fn shared(n: Int) -> Int {
  var out: Array[Int] = Array.with_capacity(100)
  out = out.push(1)
  let kept = out
  var i = 0
  while i < n {
    out = out.push(i)
    i = i + 1
  }
  sum(kept) * 7 + sum(out)
}

// Some rounds push and some do not; a `break` ends it early.
pub fn some(n: Int, stop: Int) -> Int {
  var out: Array[Int] = Array.with_capacity(n)
  var i = 0
  while i < n {
    if i == stop {
      break
    }
    if i % 3 != 1 {
      out = out.push(i)
    }
    i = i + 1
  }
  sum(out)
}

// The end is another array's length, and the rounds read that array.
pub fn copied(n: Int, cap: Int) -> Int {
  var src: Array[Int] = Array.new()
  var k = 0
  while k < n {
    src = src.push(k * k)
    k = k + 1
  }
  var out: Array[Int] = Array.with_capacity(cap)
  var i = 0
  while i < src.len() {
    out = out.push(src.at(i) + 1)
    i = i + 1
  }
  sum(out)
}

// Elements that are objects.
pub fn strings(n: Int, cap: Int) -> Int {
  var out: Array[String] = Array.with_capacity(cap)
  var i = 0
  while i < n {
    out = out.push("x".repeat(i % 4))
    i = i + 1
  }
  out.join("-").len()
}

// An array made right after `out`, which a `push` past `out`'s room would
// write over: what it holds says whether one did.
fn guard(cap: Int) -> Array[Int] {
  var g: Array[Int] = Array.with_capacity(cap)
  var i = 0
  while i < cap {
    g = g.push(0 - 1 - i)
    i = i + 1
  }
  g
}

// `<=` runs one round more than `<`: `cap + 1` rounds, room for `cap`.
pub fn guarded(cap: Int) -> Int {
  var out: Array[Int] = Array.with_capacity(cap)
  let g = guard(cap)
  let last = cap
  var i = 0
  while i <= last {
    out = out.push(i + 1000)
    i = i + 1
  }
  sum(g) * 7 + sum(out)
}

// The end moves: it is not where the count ends.
pub fn growing(cap: Int, stop: Int) -> Int {
  var out: Array[Int] = Array.with_capacity(cap)
  let g = guard(cap)
  var n = cap
  var i = 0
  while i < n {
    if i == stop {
      break
    }
    out = out.push(i + 1000)
    n = n + 1
    i = i + 1
  }
  sum(g) * 7 + sum(out)
}

// A `continue` skips the step: more rounds than `end - at`.
pub fn skipping(cap: Int) -> Int {
  var out: Array[Int] = Array.with_capacity(cap)
  let g = guard(cap)
  var turns = 0
  var i = 0
  while i < cap {
    turns = turns + 1
    out = out.push(turns + 1000)
    if turns % 2 == 0 {
      continue
    }
    i = i + 1
  }
  sum(g) * 7 + sum(out)
}

// Twice a round: not this kind of loop.
pub fn twice(n: Int) -> Int {
  var out: Array[Int] = Array.with_capacity(n)
  var i = 0
  while i < n {
    out = out.push(i)
    out = out.push(i)
    i = i + 1
  }
  sum(out)
}
"#;

#[test]
fn both_copies_agree() {
    let (traced, plain) = (wasm(SRC), wasm_no_trace(SRC));
    let runners = [Runner::new(&traced).unwrap(), Runner::new(&plain).unwrap()];
    let call = |name: &str, args: &[i64]| -> Vec<Result<Option<i64>, String>> {
        runners
            .iter()
            .map(|r| {
                r.call(name, args, RunOptions::default())
                    .map(|(v, _)| v)
                    .map_err(|e| e.to_string())
            })
            .collect()
    };
    let mut ran = 0;
    let mut same = |name: &str, args: &[i64]| {
        let got = call(name, args);
        assert!(got[0].is_ok(), "{name}{args:?}: {:?}", got[0]);
        assert_eq!(got[0], got[1], "{name}{args:?}");
        ran += 1;
    };
    for n in [0, 1, 2, 17, 1000] {
        same("mapped", &[n]);
        same("shared", &[n]);
        same("twice", &[n]);
    }
    for (cap, n) in [(0, 0), (0, 5), (5, 5), (4, 5), (6, 5), (100, 64), (1, 64)] {
        same("room", &[cap, n]);
        same("through", &[cap, n]);
        same("copied", &[n, cap]);
        same("strings", &[n, cap]);
    }
    for cap in [0, 19, 20, 21] {
        same("constant", &[cap]);
    }
    for (from, cap) in [(0, 10), (-3, 10), (-3, 13), (5, 5), (12, 0)] {
        same("below", &[from, cap]);
    }
    for (n, stop) in [(10, 100), (10, 4), (10, 0), (0, 0)] {
        same("some", &[n, stop]);
    }
    for cap in 1..=12 {
        same("guarded", &[cap]);
        same("growing", &[cap, 2 * cap]);
        same("skipping", &[cap]);
    }
    assert_eq!(ran, 15 + 28 + 4 + 5 + 4 + 36);
    // What the rounds pushed, where the room was exact or one short.
    let sum = |xs: &[i64]| {
        let mut t = 0i64;
        for x in xs {
            t = t * 31 % 1_000_000_007 + x;
        }
        t * 1000 + xs.len() as i64
    };
    let through: Vec<i64> = (0..=5).map(|i| i + 5).collect();
    for cap in [5, 6] {
        assert_eq!(call("through", &[cap, 5])[1], Ok(Some(sum(&through))));
    }
    let kept = sum(&[1]);
    let out: Vec<i64> = std::iter::once(1).chain(0..17).collect();
    assert_eq!(call("shared", &[17])[1], Ok(Some(kept * 7 + sum(&out))));
}

/// How many of the module's instructions `is` holds of.
fn count(wasm: &[u8], is: fn(&Operator) -> bool) -> usize {
    let mut n = 0;
    for payload in Parser::new(0).parse_all(wasm) {
        if let Payload::CodeSectionEntry(body) = payload.unwrap() {
            for op in body.get_operators_reader().unwrap() {
                n += usize::from(is(&op.unwrap()));
            }
        }
    }
    n
}

/// How many loops the module's code has.
fn loops(wasm: &[u8]) -> usize {
    count(wasm, |op| matches!(op, Operator::Loop { .. }))
}

#[test]
fn such_a_loop_is_written_twice() {
    let once = "pub fn f(n: Int) -> Int {
  var out: Array[Int] = Array.with_capacity(n)
  var i = 0
  while i < n {
    out = out.push(i)
    i = i + 1
  }
  out.len()
}
";
    let twice = once.replace(
        "out = out.push(i)",
        "out = out.push(i)\n    out = out.push(i)",
    );
    let step_twice = once.replace("i = i + 1", "i = i + 1\n    i = i + 1");
    let backwards = once.replace("var i = 0\n  while i < n", "var i = n\n  while 0 < i");
    let base = loops(&wasm_no_trace(&twice));
    assert_eq!(loops(&wasm_no_trace(once)), base + 1);
    assert_eq!(loops(&wasm_no_trace(&step_twice)), base);
    assert_eq!(loops(&wasm_no_trace(&backwards)), base);
    // A step inside an `if` is not taken every round.
    let maybe = once.replace("i = i + 1", "if n > 0 {\n      i = i + 1\n    }");
    assert_eq!(loops(&wasm_no_trace(&maybe)), base);
    // `<=` runs `end - at + 1` rounds, so it needs more room than
    // `end - at`: `>` where `<` has `>=`. (A `push` one past the room
    // writes over the next object's header, which no result shows.) Each of
    // the two loops also leaves on the opposite of its condition: `>=` for
    // `<`, and `>` for `<=`.
    let (lt, le) = (
        wasm_no_trace(once),
        wasm_no_trace(&once.replace("i < n", "i <= n")),
    );
    let gt = |w: &[u8]| count(w, |op| matches!(op, Operator::I64GtS));
    let ge = |w: &[u8]| count(w, |op| matches!(op, Operator::I64GeS));
    assert_eq!((gt(&le), ge(&le) + 3), (gt(&lt) + 3, ge(&lt)));
    // With trace points, only the loop as written.
    assert_eq!(loops(&wasm(once)), loops(&wasm(&twice)));
}
