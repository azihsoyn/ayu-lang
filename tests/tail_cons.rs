//! A function whose last act is a constructor around its own call is a loop
//! that fills the constructor's last field in the next round
//! (`src/codegen/tail_cons.rs`). What each function here gives, prints and
//! fails with is what the recursion gave, written down before there was a
//! loop. Each is tried with trace points (`ayu build`) and without (`ayu run`).
mod common;
use ayu::runtime::run;
use common::{run_and_measure, traced, tree, wasm, wasm_no_trace};

const SRC: &str = r#"
enum Chain { End(Int), Link(String, Chain) }
struct Step { name: String, at: Int }
enum Steps { Done, Then(Step, Steps) }

fn upto(i: Int, n: Int) -> List[Int] = if i >= n { Nil } else { Cons(i, upto(i + 1, n)) }

fn sum(xs: List[Int]) -> Int = xs.fold(0, fn(a: Int, b: Int) -> Int { (a * 31 + b) % 1000003 })

fn each(xs: List[Int], f: fn(Int) -> Int) -> List[Int] = match xs {
  Nil => Nil
  Cons(x, rest) => Cons(f(x), each(rest, f))
}

// The last act is the call itself in one branch.
fn some(xs: List[Int], k: Int) -> List[Int] = match xs {
  Nil => Nil
  Cons(x, rest) => if x % k == 0 { Cons(x, some(rest, k)) } else { some(rest, k) }
}

// Two cells a round.
fn twice(xs: List[Int]) -> List[Int] = match xs {
  Nil => Nil
  Cons(x, rest) => Cons(x, Cons(-x, twice(rest)))
}

// The last field is one of several things.
fn cut(xs: List[Int], n: Int) -> List[Int] = match xs {
  Nil => Nil
  Cons(x, rest) => Cons(x, if n == 0 { Cons(-1, Nil) } else { cut(rest, n - 1) })
}

// The arguments change places.
fn swap(a: List[String], b: List[String]) -> List[String] = match a {
  Nil => b
  Cons(x, rest) => Cons(x + "'", swap(b, rest))
}

// Another type, ended by a variant with a field, with values made each round.
fn chain(n: Int) -> Chain = if n == 0 { End(7) } else {
  let name = "n" + n.to_string()
  Link(name + name, chain(n - 1))
}
fn length(c: Chain) -> Int {
  var at = c
  var n = 0
  var going = true
  while going {
    match at {
      End(k) => { n = n + k; going = false }
      Link(s, rest) => { n = n + s.len(); at = rest }
    }
  }
  n
}

// A struct in the cell, and a `return` out of a loop.
fn steps(n: Int) -> Steps {
  var i = 0
  while i < 10 {
    if n == i { return Done }
    if i == 3 { return Then(Step { name: "s${n}", at: i }, steps(n - 1)) }
    i = i + 1
  }
  Done
}
fn count(s: Steps) -> Int {
  var at = s
  var n = 0
  var going = true
  while going {
    match at {
      Done => going = false
      Then(t, rest) => { n = n + t.name.len() + t.at; at = rest }
    }
  }
  n
}

// A `return` in the last field leaves without the cell.
fn before(xs: List[Int], stop: Int) -> List[Int] = match xs {
  Nil => Nil
  Cons(x, rest) => Cons(x, {
    if x == stop { return Nil }
    before(rest, stop)
  })
}

// A `return` in another field comes before the cell is in the list.
fn until(xs: List[Int], stop: Int) -> List[Int] = match xs {
  Nil => Nil
  Cons(x, rest) => Cons(if x == stop { return Cons(-5, Nil) } else { x }, until(rest, stop))
}

pub fn forward(n: Int) -> Int = sum(each(upto(0, n), fn(x: Int) -> Int { x * 3 }))
pub fn captured(n: Int) -> Int {
  let by = [n, 2]
  sum(each(upto(0, n), fn(x: Int) -> Int { x + by.at(1) }))
}
pub fn chosen(n: Int) -> Int = sum(some(upto(0, n), 3))
pub fn doubled(n: Int) -> Int = sum(twice(upto(0, n)))
pub fn cut_off(n: Int) -> Int = sum(cut(upto(0, n), n / 2))
pub fn other_type(n: Int) -> Int = length(chain(n))
pub fn returned(n: Int) -> Int = count(steps(n))
// The list that is read is held elsewhere too, and is unchanged after.
pub fn shared(n: Int) -> Int {
  let xs = upto(0, n)
  let ys = each(xs, fn(x: Int) -> Int { x + 1 })
  let zs = some(xs, 2)
  (sum(xs) * 7 + sum(ys)) * 7 + sum(zs)
}
pub fn swapped(n: Int) -> Int {
  let a = each_name(upto(0, n % 50))
  let b = each_name(upto(0, n % 7))
  swap(a, b).join(",").len() + a.join(",").len() + b.join(",").len()
}
fn each_name(xs: List[Int]) -> List[String] = match xs {
  Nil => Nil
  Cons(x, rest) => Cons("x${x}", each_name(rest))
}
pub fn left_in_last(n: Int) -> Int = sum(before(upto(0, n % 100), 5))
pub fn left_in_first(n: Int) -> Int = sum(until(upto(0, n % 100), 5))

// Every one of them again and again.
pub fn again(n: Int) -> Int {
  var t = 0
  var i = 0
  while i < n {
    let k = i % 40
    t = (t + forward(k) + captured(k) + chosen(k) + doubled(k) + cut_off(k) + other_type(k) +
      returned(k) + shared(k) + swapped(k) + left_in_last(k) + left_in_first(k)) % 1000003
    i = i + 1
  }
  t
}
"#;

const LOOPS: [&str; 8] = [
    "forward",
    "captured",
    "chosen",
    "doubled",
    "cut_off",
    "other_type",
    "returned",
    "shared",
];

/// What the recursion gave for 0, 1, 2, 3, 7, 50 and 800.
const GAVE: [(&str, [i64; 7]); 12] = [
    ("forward", [0, 0, 3, 99, 708440, 259384, 633173]),
    ("captured", [0, 2, 65, 2019, 738253, 940895, 209413]),
    ("chosen", [0, 0, 0, 0, 99, 441898, 554431]),
    ("doubled", [0, 0, 30, 28890, 884219, 980088, 364838]),
    ("cut_off", [0, -1, 30, 30, 31805, 769313, 741330]),
    ("other_type", [7, 11, 15, 19, 35, 289, 6191]),
    ("returned", [0, 0, 0, 0, 20, 276, 5477]),
    ("shared", [0, 7, 280, 8801, 32483690, 39558813, 33390497]),
    ("swapped", [0, 11, 25, 39, 41, 4, 10]),
    ("left_in_last", [0, 0, 1, 33, 31810, 31810, 0]),
    ("left_in_first", [0, 0, 1, 33, 986105, 986105, 0]),
    ("again", [0, 7, 37, 487, 359337, 63270, 965404]),
];

#[test]
fn gives_what_the_recursion_gives() {
    for wasm in [wasm(SRC), wasm_no_trace(SRC)] {
        for (func, gave) in GAVE {
            let got =
                [0, 1, 2, 3, 7, 50, 800].map(|n| run(&wasm, func, &[n], false).unwrap().0.unwrap());
            assert_eq!(got, gave, "{func}");
        }
    }
}

#[test]
fn a_long_list_does_not_take_the_stack() {
    for wasm in [wasm(SRC), wasm_no_trace(SRC)] {
        for func in LOOPS {
            run(&wasm, func, &[300_000], false).unwrap_or_else(|e| panic!("{func}: {e}"));
        }
    }
}

/// The prelude's `map` and `filter` are such functions: a long list does not
/// take the stack, in a task either, whose stack is smaller, and a list
/// nobody else holds is mapped and filtered in its own cells.
#[test]
fn the_preludes_map_and_filter_are_loops() {
    let src = r#"
fn upto(n: Int) -> List[Int] {
  var xs: List[Int] = Nil
  var i = n
  while i > 0 {
    xs = Cons(i, xs)
    i = i - 1
  }
  xs
}
pub fn made(n: Int) -> Int = upto(n).len()
pub fn kept(n: Int) -> Int =
  upto(n).map(fn(x: Int) -> Int { x + 1 }).filter(fn(x: Int) -> Bool { x % 2 == 0 }).len()
pub fn none(n: Int) -> Int = upto(n).filter(fn(x: Int) -> Bool { x < 0 }).len()
pub fn in_a_task(n: Int) -> Int with Spawn {
  let t = spawn kept(n)
  t.join().unwrap_or(-1)
}
// The list that is mapped stays as it was.
pub fn shared(n: Int) -> Int {
  let xs = upto(n)
  let ys = xs.map(fn(x: Int) -> Int { x * 2 })
  let of = fn(all: List[Int]) -> Int { all.fold(0, fn(a: Int, b: Int) -> Int { a + b }) }
  of(ys) - of(xs)
}
"#;
    let n = 300_000;
    for wasm in [wasm(src), wasm_no_trace(src)] {
        for (func, want) in [
            ("kept", n / 2),
            ("none", 0),
            ("in_a_task", n / 2),
            ("shared", n * (n + 1) / 2),
        ] {
            let (got, _) = run(&wasm, func, &[n], false).unwrap_or_else(|e| panic!("{func}: {e}"));
            assert_eq!(got.unwrap().to_string(), want.to_string(), "{func}");
        }
    }
    // (Without a task, so that no count is atomic.)
    let alone = wasm_no_trace(&src.replace(
        "with Spawn {\n  let t = spawn kept(n)\n  t.join().unwrap_or(-1)\n}",
        "= n",
    ));
    let (_, made) = run_and_measure(&alone, "made", n);
    let (_, kept) = run_and_measure(&alone, "kept", n);
    assert_eq!(
        made, kept,
        "pages of a list, and of one mapped and filtered"
    );
}

/// The rounds are one span, with what they call in it.
#[test]
fn the_rounds_are_one_span() {
    let src = "
fn half(n: Int) -> Int = if n % 2 == 0 { n / 2 } else { half(n - 1) }
fn halves(n: Int) -> List[Int] = if n <= 2 { Nil } else { Cons(half(n), halves(n - 2)) }
fn size(xs: List[Int]) -> Int = match xs { Nil => 0, Cons(x, _) => x }
pub fn f() -> Int = size(halves(6))";
    assert_eq!(
        tree(&traced(src, "f", &[])),
        [
            "f <- -",
            "halves <- f",
            "half <- halves",
            "half <- halves",
            "size <- f"
        ]
    );
}

#[test]
fn what_is_made_is_freed() {
    for wasm in [wasm(SRC), wasm_no_trace(SRC)] {
        let (_, few) = run_and_measure(&wasm, "again", 400);
        let (_, many) = run_and_measure(&wasm, "again", 40_000);
        assert_eq!(few, many, "pages after 400 and after 40000");
    }
}

#[test]
fn effects_keep_their_order() {
    let src = r#"
fn loud(n: Int) -> List[Int] with Stdio = if n == 0 { print("end"); Nil } else {
  print("round ${n}")
  Cons({ print("field ${n}"); n }, loud({ print("argument ${n}"); n - 1 }))
}
pub fn main() with Stdio { print(loud(3).len()) }
"#;
    let printed = |wasm: &[u8]| -> Vec<String> {
        let (_, host) = run(wasm, "main", &[], false).unwrap();
        host.output.iter().map(|v| v.to_string()).collect()
    };
    for wasm in [wasm(src), wasm_no_trace(src)] {
        let got = printed(&wasm).join(", ");
        let round = |n: i64| format!("round {n}, field {n}, argument {n}, ");
        assert_eq!(got, round(3) + &round(2) + &round(1) + "end, 3");
    }
}

/// A failure in round n says what it said in call n, and where. (The calls
/// on the way are fewer: one, not n.)
#[test]
fn a_failure_names_the_same_place() {
    let src = r#"
fn reads(xs: Array[Int], i: Int) -> List[Int] = if i > 90 { Nil } else { Cons(xs.at(i), reads(xs, i + 1)) }
fn divides(i: Int) -> List[Int] = if i < -5 { Nil } else { Cons(100 / i, divides(i - 1)) }
fn small(n: Int) -> Int requires n < 4 = n
fn asks(i: Int) -> List[Int] = if i > 90 { Nil } else { Cons(small(i), asks(i + 1)) }
fn grows(i: Int, x: Int) -> List[Int] = if i == 0 { Nil } else { Cons(x, grows(i - 1, x * 10)) }
pub fn index() -> Int = reads([1, 2, 3], 0).len()
pub fn zero() -> Int = divides(3).len()
pub fn contract() -> Int = asks(0).len()
pub fn overflow() -> Int = grows(50, 1).len()
"#;
    let said = [
        (
            "index",
            "precondition failed at 2:81: 'at' requires 0 <= index < len(); the caller passed arguments that break it",
        ),
        ("zero", "division by zero at 3:69 in 'divides'"),
        (
            "contract",
            "precondition failed at 4:25: 'small' requires n < 4; the caller passed arguments that break it",
        ),
        ("overflow", "integer overflow in `*` at 6:89 in 'grows'"),
    ];
    for wasm in [wasm(src), wasm_no_trace(src)] {
        for (func, said) in said {
            let e = run(&wasm, func, &[], false).expect_err(func).to_string();
            assert_eq!(e, said, "{func}");
        }
    }
}

/// These stay calls: a list too long for the stack still says so.
#[test]
fn what_cannot_wait_stays_a_call() {
    let stays = [
        // Something is done with the call's value.
        (
            "used",
            11,
            "enum T { E, B(Int, T) }
fn f(n: Int) -> T = if n == 0 { E } else { let rest = f(n - 1); match rest { E => B(n, rest), B(k, _) => B(n + k % 2, rest) } }
fn size(t: T) -> Int = match t { E => 0, B(n, _) => n }
pub fn go(n: Int) -> Int = size(f(n))",
        ),
        // The call is not in the last field.
        (
            "first field",
            10,
            "enum T { E, B(T, Int) }
fn f(n: Int) -> T = if n == 0 { E } else { B(f(n - 1), n) }
fn size(t: T) -> Int = match t { E => 0, B(_, n) => n }
pub fn go(n: Int) -> Int = size(f(n))",
        ),
        // The call is of the function for other types, which is another one.
        (
            "other types",
            10,
            "fn f[A, B](a: A, b: B, n: Int) -> List[Int] = if n == 0 { Nil } else { Cons(n, f(b, a, n - 1)) }
pub fn go(n: Int) -> Int = f(1, \"a\", n).len()",
        ),
        // The promise is checked when each call returns.
        (
            "ensures",
            10,
            "fn size(t: List[Int]) -> Int = match t { Nil => 0, Cons(n, _) => n }
fn f(n: Int) -> List[Int] ensures size(result) == n % 1000 || n > 5 = if n == 0 { Nil } else { Cons(n % 1000, f(n - 1)) }
pub fn go(n: Int) -> Int = size(f(n))",
        ),
    ];
    for (what, gives, src) in stays {
        let plain = wasm_no_trace(src);
        let few = run(&plain, "go", &[10], false).unwrap().0;
        assert_eq!(few, Some(gives), "{what}");
        let e = run(&plain, "go", &[2_000_000], false)
            .expect_err(what)
            .to_string();
        assert!(e.contains("call stack exhausted"), "{what}: {e}");
    }
}

/// A round may go on only with what the caller lent, or a part of it. What is
/// lent out of a value that the function itself made is freed with it before
/// the next round, so there the call stays one. Each is compared with a twin
/// that puts the call's value in a variable first, which is never a loop.
#[test]
fn a_part_of_what_the_round_made_is_not_lent_to_the_next() {
    let src = r#"
struct Two { a: List[String], b: Int }
struct Outer { two: Two, c: Int }

fn made(n: Int, tag: String) -> List[String] = if n == 0 { Nil } else { Cons("${tag}-${n}", made(n - 1, tag)) }
fn hashed(xs: List[String]) -> Int = xs.fold(7, fn(h: Int, s: String) -> Int {
  let bytes = s.to_bytes()
  var out = h
  for i in 0..bytes.len() { out = (out * 31 + bytes.at(i)) % 1000003 }
  out
})
// It takes the freed memory, and then reads what it was lent.
fn next(xs: List[String], k: Int) -> List[String] {
  let fresh = made(8, "fresh")
  let seen = hashed(xs)
  if k == 0 || fresh.is_empty() { Nil } else { Cons("a${seen}", Cons("b${k}", Cons("c", Nil))) }
}

fn two(xs: List[String], k: Int) -> List[String] {
  let p = Two { a: next(xs, k), b: k }
  match p {
    Two { a, b } => if a.is_empty() { Nil } else { Cons("${hashed(a) + b}", two(a, k - 1)) }
  }
}
fn two_called(xs: List[String], k: Int) -> List[String] {
  let p = Two { a: next(xs, k), b: k }
  match p {
    Two { a, b } => if a.is_empty() { Nil } else { { let rest = two_called(a, k - 1); Cons("${hashed(a) + b}", rest) } }
  }
}
fn option(xs: List[String], k: Int) -> List[String] {
  let found = if k == 0 { None } else { Some(next(xs, k)) }
  match found {
    Some(a) => Cons("${hashed(a)}", option(a, k - 1))
    None => Nil
  }
}
fn option_called(xs: List[String], k: Int) -> List[String] {
  let found = if k == 0 { None } else { Some(next(xs, k)) }
  match found {
    Some(a) => { let rest = option_called(a, k - 1); Cons("${hashed(a)}", rest) }
    None => Nil
  }
}
fn outer(xs: List[String], k: Int) -> List[String] {
  let p = Outer { two: Two { a: next(xs, k), b: k }, c: 1 }
  match p {
    Outer { two, c } => if two.a.is_empty() { Nil } else { Cons("${hashed(two.a) + c}", outer(two.a, k - 1)) }
  }
}
fn outer_called(xs: List[String], k: Int) -> List[String] {
  let p = Outer { two: Two { a: next(xs, k), b: k }, c: 1 }
  match p {
    Outer { two, c } => if two.a.is_empty() { Nil } else { { let rest = outer_called(two.a, k - 1); Cons("${hashed(two.a) + c}", rest) } }
  }
}

pub fn run(which: Int) -> Int {
  let xs = made(6, "x")
  hashed(match which {
    0 => two(xs, 40)
    1 => two_called(xs, 40)
    2 => option(xs, 40)
    3 => option_called(xs, 40)
    4 => outer(xs, 40)
    _ => outer_called(xs, 40)
  })
}
"#;
    for wasm in [wasm(src), wasm_no_trace(src)] {
        for (shape, n) in [
            ("a struct", 0),
            ("an option", 2),
            ("a struct in a struct", 4),
        ] {
            let of = |n: i64| run(&wasm, "run", &[n], false).unwrap().0;
            assert_eq!(of(n), of(n + 1), "{shape}");
        }
    }
}

/// In a module with threads: the same results, nothing kept, and a task that
/// fails or is cancelled with a list half made leaves the others' alone.
#[test]
fn a_task_may_fail_or_stop_half_way() {
    let src = r#"
fn job(n: Int, bad: Int) -> List[String] = if n == 0 { Nil } else {
  Cons("${100 / (n - bad)}", job(n - 1, bad))
}
fn size(n: Int, bad: Int) -> Int = job(n, bad).len()
fn patient(n: Int) -> List[Int] with Spawn = if cancelled() { Nil } else { Cons(n, patient(n + 1)) }
fn waits() -> Int with Spawn { let xs = patient(0); if xs.len() >= 0 { 1 } else { 0 } }

pub fn fine(n: Int) -> Int with Spawn {
  var t = 0
  for i in 0..n { t = t + (spawn size(30, -1)).join().unwrap_or(-1000) }
  t
}
pub fn fails(n: Int) -> Int with Spawn {
  var t = 0
  for i in 0..n {
    match (spawn size(30, 10)).try_join() {
      Ok(_) => t = t + 1000000
      Err(_) => t = t + size(20, -1)
    }
  }
  t
}
pub fn stopped() -> Int with Spawn {
  let t = spawn waits()
  t.cancel()
  let _ = t.try_join()
  size(20, -1)
}
"#;
    let plain = wasm_no_trace(src);
    let of = |func: &str, args: &[i64]| run(&plain, func, args, false).unwrap();
    let (few, many) = (of("fine", &[40]), of("fine", &[400]));
    assert_eq!((few.0, many.0), (Some(1200), Some(12000)));
    assert!(many.1.memory_pages <= few.1.memory_pages + 16);
    assert_eq!(of("fails", &[20]).0, Some(400));
    assert_eq!(of("stopped", &[]).0, Some(20));
}
