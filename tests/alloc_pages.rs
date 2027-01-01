//! Small objects live in pages of one size each (SPEC §9, "Implemented so
//! far"): what is freed is found again, by the page it is in, and no object
//! is handed out twice or lost.
mod common;
use common::{by_selfhost, run_and_measure, wasm_no_trace};

fn call(src: &str, name: &str, args: &[i64]) -> Option<i64> {
    ayu::runtime::run(&wasm_no_trace(src), name, args, false)
        .unwrap()
        .0
}

/// Lists of several element types (so cells of several sizes, in pages of
/// their own) are built, kept in slots and replaced in an order a generator
/// decides, so that pages fill, empty in part, come back from the stack of
/// pages with freed objects and fill again. Each list holds a value derived
/// from its seed: a cell handed out twice, or one put on a list while still
/// in use, changes a sum.
const CHURN: &str = r#"
struct Pair { a: Int, b: Int }
struct Wide { a: Int, b: Int, c: Int, d: Int, e: Int, f: Int, g: Int }

enum Kept {
  Ints(List[Int])
  Pairs(List[Pair])
  Wides(List[Wide])
  Texts(List[String])
  Empty
}

fn ints(seed: Int, n: Int) -> List[Int] {
  var out: List[Int] = Nil
  var i = 0
  while i < n {
    out = Cons(seed + i, out)
    i = i + 1
  }
  out
}

fn pairs(seed: Int, n: Int) -> List[Pair] {
  var out: List[Pair] = Nil
  var i = 0
  while i < n {
    out = Cons(Pair { a: seed, b: i }, out)
    i = i + 1
  }
  out
}

fn wides(seed: Int, n: Int) -> List[Wide] {
  var out: List[Wide] = Nil
  var i = 0
  while i < n {
    out = Cons(Wide { a: seed, b: i, c: 3, d: 4, e: 5, f: 6, g: seed - i }, out)
    i = i + 1
  }
  out
}

fn texts(seed: Int, n: Int) -> List[String] {
  var out: List[String] = Nil
  var i = 0
  while i < n {
    out = Cons("t${seed}-${i}", out)
    i = i + 1
  }
  out
}

fn sum(k: Kept) -> Int = match k {
  Ints(xs) => xs.fold(0, fn(acc: Int, x: Int) -> Int { acc + x }),
  Pairs(xs) => xs.fold(0, fn(acc: Int, p: Pair) -> Int { acc + p.a * 3 + p.b }),
  Wides(xs) => xs.fold(0, fn(acc: Int, w: Wide) -> Int { acc + w.a + w.b + w.c + w.d + w.e + w.f + w.g }),
  Texts(xs) => xs.fold(0, fn(acc: Int, t: String) -> Int { acc + t.len() }),
  Empty => 0,
}

fn made(kind: Int, seed: Int, n: Int) -> Kept = match kind {
  0 => Ints(ints(seed, n)),
  1 => Pairs(pairs(seed, n)),
  2 => Wides(wides(seed, n)),
  3 => Texts(texts(seed, n)),
  _ => Empty,
}

pub fn churn(steps: Int) -> Int = churned(steps, steps + 1)

// The same steps over again every 500: what is live at a step is what was
// live 500 steps before.
pub fn cycle(steps: Int) -> Int = churned(steps, 500)

fn churned(steps: Int, period: Int) -> Int {
  var slots: Array[Kept] = Array.filled(16, Empty)
  var state = 12345
  var total = 0
  var step = 0
  while step < steps {
    if step % period == 0 {
      state = 12345
    }
    state = (state * 1103515245 + 12345) % 2147483648
    let slot = (state / 65536) % 16
    let kind = (state / 7) % 5
    let n = (state / 1024) % 700
    // What the slot held is read once more, then freed by its replacement.
    total = (total + sum(slots.at(slot))) % 1000000007
    slots = slots.set(slot, made(kind, step % period, n))
    step = step + 1
  }
  var i = 0
  while i < 16 {
    total = (total + sum(slots.at(i))) % 1000000007
    i = i + 1
  }
  total
}
"#;

/// The same in Rust, with no allocator of ours.
fn churn_model(steps: i64) -> i64 {
    fn digits(n: i64) -> i64 {
        n.to_string().len() as i64
    }
    // The sum of a slot made with (kind, seed, n).
    fn sum(kind: i64, seed: i64, n: i64) -> i64 {
        (0..n)
            .map(|i| match kind {
                0 => seed + i,
                1 => seed * 3 + i,
                2 => seed + i + 3 + 4 + 5 + 6 + (seed - i),
                3 => 2 + digits(seed) + digits(i),
                _ => 0,
            })
            .sum()
    }
    let mut slots = [(4i64, 0i64, 0i64); 16];
    let (mut state, mut total) = (12345i64, 0i64);
    for step in 0..steps {
        state = (state * 1103515245 + 12345) % 2147483648;
        let slot = ((state / 65536) % 16) as usize;
        let (kind, n) = ((state / 7) % 5, (state / 1024) % 700);
        let (k, s, m) = slots[slot];
        total = (total + sum(k, s, m)) % 1_000_000_007;
        slots[slot] = (kind, step, n);
    }
    for (k, s, m) in slots {
        total = (total + sum(k, s, m)) % 1_000_000_007;
    }
    total
}

#[test]
fn objects_freed_in_any_order_are_found_again_whole() {
    for steps in [1, 40, 400, 3000] {
        assert_eq!(
            call(CHURN, "churn", &[steps]),
            Some(churn_model(steps)),
            "{steps} steps"
        );
    }
}

/// Freed objects are used again whichever page they are in: steps that
/// repeat need no more memory the hundredth time than the second.
#[test]
fn memory_does_not_grow_with_the_churn() {
    let wasm = wasm_no_trace(CHURN);
    let (_, short) = run_and_measure(&wasm, "cycle", 1_000);
    let (_, long) = run_and_measure(&wasm, "cycle", 50_000);
    assert_eq!(short, long, "pages after 2 rounds and after 100");
}

/// A page that was used up and then freed entirely is used again, for
/// objects of its size: lists far larger than a page, built and dropped in
/// turn, and dropped from either end.
#[test]
fn whole_pages_come_back() {
    let src = r#"
fn build(n: Int, seed: Int) -> List[Int] {
  var out: List[Int] = Nil
  var i = 0
  while i < n {
    out = Cons(seed + i, out)
    i = i + 1
  }
  out
}

pub fn rounds(n: Int) -> Int {
  var total = 0
  var round = 0
  while round < n {
    let xs = build(5000, round)
    // `reverse` frees the cells from the head while it builds from them.
    let ys = xs.reverse().map(fn(x: Int) -> Int { x + 1 }).filter(fn(x: Int) -> Bool { x % 3 != 0 })
    total = (total + ys.fold(0, fn(acc: Int, x: Int) -> Int { acc + x }) + ys.len()) % 1000000007
    round = round + 1
  }
  total
}
"#;
    let model = |n: i64| {
        let mut total = 0i64;
        for round in 0..n {
            let ys: Vec<i64> = (0..5000)
                .map(|i| round + i + 1)
                .filter(|x| x % 3 != 0)
                .collect();
            total = (total + ys.iter().sum::<i64>() + ys.len() as i64) % 1_000_000_007;
        }
        total
    };
    let wasm = wasm_no_trace(src);
    let (few, pages_few) = run_and_measure(&wasm, "rounds", 5);
    let (many, pages_many) = run_and_measure(&wasm, "rounds", 300);
    assert_eq!((few, many), (model(5), model(300)));
    assert_eq!(pages_few, pages_many);
}

/// Objects of every size up to the largest small one and past it, some in
/// pages and some not, freed and made again: each is its own.
#[test]
fn every_size_is_freed_to_its_own_list() {
    let src = r#"
pub fn sizes(rounds: Int) -> Int {
  var total = 0
  var round = 0
  while round < rounds {
    var kept: Array[String] = []
    var len = 0
    while len < 1300 {
      var s = ""
      var i = 0
      while i < len {
        s = s + "x"
        i = i + 37
      }
      kept = kept.push(s + "${len}")
      len = len + 7
    }
    var i = 0
    while i < kept.len() {
      total = total + kept.at(i).len()
      i = i + 1
    }
    round = round + 1
  }
  total
}
"#;
    let model = |rounds: i64| {
        let mut total = 0;
        for _ in 0..rounds {
            let mut len = 0i64;
            while len < 1300 {
                total += (len + 36) / 37 + len.to_string().len() as i64;
                len += 7;
            }
        }
        total
    };
    let wasm = wasm_no_trace(src);
    let (few, pages_few) = run_and_measure(&wasm, "sizes", 3);
    let (many, pages_many) = run_and_measure(&wasm, "sizes", 200);
    assert_eq!((few, many), (model(3), model(200)));
    assert_eq!(pages_few, pages_many);
}

/// A large object handed whole to a small request (fragmentation, as of
/// first fit): a program that replaces a large array and a small one in turn
/// needs about the memory of what it holds, here half a megabyte. (Each of
/// the 64 small arrays once ended up in an object of 160 KB.)
#[test]
fn a_small_array_does_not_take_the_place_of_a_large_one() {
    let src = r#"
fn filled(n: Int, x: Int) -> Array[Int] {
  var xs: Array[Int] = Array.with_capacity(n)
  for _ in 0..n { xs = xs.push(x) }
  xs
}

pub fn turns(n: Int) -> Int {
  var large = filled(20000, 0)
  var small: Array[Array[Int]] = []
  for i in 0..64 { small = small.push(filled(300, i)) }
  var sum = 0
  for i in 0..n {
    let next = filled(20000, i)
    sum = sum + large.at(7) + small.at(i % 64).at(7)
    large = next
    small = small.set(i % 64, filled(300 + i % 50, i))
  }
  sum
}
"#;
    let wasm = wasm_no_trace(src);
    let (_, pages) = run_and_measure(&wasm, "turns", 2_000);
    assert!(pages <= 32, "{pages} pages");
}

/// An array that grows at the end of the heap becomes a larger object than
/// was asked for: the next round's array finds it, and does not add another.
#[test]
fn arrays_built_and_freed_again_need_no_more_memory() {
    let src = r#"
fn built(first: Int, n: Int) -> Array[Int] {
  var xs = Array.filled(first, 1)
  while xs.len() < n { xs = xs.push(xs.len()) }
  xs
}

fn rounds(first: Int, n: Int, times: Int) -> Int {
  var sum = 0
  for k in 0..times {
    let xs = built(first, n)
    let ys = Array.filled(n, k)
    sum = sum + xs.len() + ys.len()
  }
  sum
}
"#;
    for (first, n) in [(0, 300), (130, 300), (1000, 9000), (3000, 100_000)] {
        let src = format!("{src}pub fn again(times: Int) -> Int = rounds({first}, {n}, times)\n");
        let wasm = wasm_no_trace(&src);
        let (_, few) = run_and_measure(&wasm, "again", 10);
        let (sum, many) = run_and_measure(&wasm, "again", 300);
        assert_eq!(sum, 600 * n, "from {first} to {n} elements");
        assert_eq!(few, many, "from {first} to {n} elements");
    }
}

/// A literal can reuse a cell whose old length and capacity are still in
/// memory. Keep rows alive across page boundaries and grow a shared row.
#[test]
fn small_array_literals_keep_their_slots_when_pages_are_reused() {
    assert_eq!(call(ROWS, "rows", &[4096]), Some(3 * 4096));
}

/// The last small size class fits 120 bytes of slots. Fill pages of it
/// with both byte and word slots, crossing the boundary in both directions.
/// Only the allocation size is rounded, never the number of slots written.
#[test]
fn arrays_of_runtime_capacity_share_pages_across_slot_widths() {
    let src = r#"
pub fn rows(n: Int) -> Int {
  for pass in 0..3 {
    var flags: Array[Array[Bool]] = Array.with_capacity(n)
    var words: Array[Array[Int]] = Array.with_capacity(n)
    for i in 0..n {
      let k = i % 3
      var bits: Array[Bool] = Array.with_capacity(119 + k)
      var ints: Array[Int] = Array.with_capacity(14 + k)
      for j in 0..(119 + k) {
        bits = bits.push((i + j + pass) % 2 == 1)
      }
      for j in 0..(14 + k) {
        ints = ints.push(i + j + pass)
      }
      flags = flags.push(bits)
      words = words.push(ints)
    }
    for i in 0..n {
      let k = i % 3
      let bits = flags.at(i)
      let ints = words.at(i)
      if bits.len() != 119 + k || ints.len() != 14 + k ||
          bits.at(118 + k) != ((i + k + pass) % 2 == 1) ||
          ints.at(0) != i + pass || ints.at(13 + k) != i + 13 + k + pass {
        return -1
      }
    }
  }
  n
}
"#;
    assert_eq!(call(src, "rows", &[1024]), Some(1024));
}

const ROWS: &str = r#"
pub fn rows(n: Int) -> Int {
  var sum = 0
  for pass in 0..3 {
    var pairs: Array[Array[Int]] = Array.with_capacity(n)
    for i in 0..n {
      pairs = pairs.push([i, i + pass])
    }
    for i in 0..n {
      let row = pairs.at(i)
      let longer = row.push(i + 3)
      if row.len() != 2 || longer.len() != 3 || row.at(0) != i || longer.at(2) != i + 3 {
        return -1
      }
      sum = sum + longer.at(1) - i
    }
  }
  sum
}
"#;

/// The compiler written in Ayu takes the next object of a page in place too:
/// for a list, a short array literal and a short string. What it takes there
/// and what `ayu.alloc` takes are the same pages.
#[test]
fn the_compiler_in_ayu_takes_from_the_same_pages() {
    let build = r#"
pub fn total(n: Int) -> Int {
  var xs: List[Int] = Nil
  for i in 0..n {
    xs = Cons(i, xs)
  }
  xs.fold(0, fn(a: Int, x: Int) -> Int { a + x })
}
"#;
    let source = format!("{CHURN}{ROWS}{build}");
    let (rust, ours) = (wasm_no_trace(&source), by_selfhost("alloc-pages", &source));
    wasmparser::validate(&ours).expect("generated module must validate");
    for (name, n) in [
        ("churn", 3000),
        ("cycle", 1_000),
        ("cycle", 20_000),
        ("rows", 4096),
        ("total", 5000),
    ] {
        assert_eq!(
            run_and_measure(&ours, name, n),
            run_and_measure(&rust, name, n),
            "{name}({n})"
        );
    }
    // Where a page is looked into: at what a size's current page is, past the
    // object's header, and whether the next one fits.
    let looks = |module: &[u8], name: &str| {
        use wasmparser::{Operator, Payload, TypeRef};
        let (mut imports, mut index, mut bodies) = (0, None, Vec::new());
        for payload in wasmparser::Parser::new(0).parse_all(module) {
            match payload.unwrap() {
                Payload::ImportSection(r) => {
                    imports = r
                        .into_imports()
                        .filter(|i| matches!(i.as_ref().unwrap().ty, TypeRef::Func(_)))
                        .count();
                }
                Payload::ExportSection(r) => {
                    let found = r.into_iter().map(Result::unwrap).find(|e| e.name == name);
                    index = found.map(|e| e.index as usize);
                }
                Payload::CodeSectionEntry(body) => bodies.push(body),
                _ => {}
            }
        }
        let body = &bodies[index.expect("exported") - imports];
        let ops = body.get_operators_reader().unwrap();
        ops.into_iter()
            .filter(|op| matches!(op, Ok(Operator::I32GtU)))
            .count()
    };
    for name in ["total", "rows"] {
        assert_eq!(looks(&ours, name), looks(&rust, name), "{name}");
        assert!(looks(&ours, name) > 0, "{name}");
    }
}
