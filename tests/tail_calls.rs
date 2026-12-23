//! A function whose last act is its own call is a loop
//! (`src/codegen/tail_cons.rs`): it gives, prints and fails with what the
//! recursion did, and takes no stack. Named after the failure other languages
//! are known for: a recursion that works on ten items and stops the program
//! on a hundred thousand (Python, Java, JavaScript).
mod common;
use ayu::runtime::run;
use common::{by_selfhost, run_and_measure, traced, tree, wasm, wasm_no_trace};

const SRC: &str = r#"
fn sum(n: Int, acc: Int) -> Int = if n == 0 { acc } else { sum(n - 1, (acc * 31 + n) % 1000003) }

fn upto(n: Int) -> List[Int] {
  var xs: List[Int] = Nil
  for i in 0..n { xs = Cons(i, xs) }
  xs
}
// A list that is lent.
fn walk(xs: List[Int], acc: Int) -> Int = match xs {
  Nil => acc
  Cons(x, rest) => walk(rest, (acc * 7 + x) % 1000003)
}
// A list that is turned round in its own cells.
fn turn(xs: List[Int], acc: List[Int]) -> List[Int] = match xs {
  Nil => acc
  Cons(x, rest) => turn(rest, Cons(x, acc))
}
// Text made in each round, and arguments that change places.
fn text(n: Int, a: String, b: String) -> String = if n == 0 { a + "," + b } else {
  text(n - 1, b, if a.len() > 9 { "" } else { a + "${n % 10}" })
}
// What is returned without a cell: an `Option`, a `Result`, from a `return` too.
fn find(xs: List[Int], want: Int) -> Option[Int] = match xs {
  Nil => None
  Cons(x, rest) => if x == want { Some(x * 2) } else { find(rest, want) }
}
fn scan(n: Int, seen: String) -> Result[Int, String] {
  if n % 1000 == 999 && seen.len() > 5 { return Err("at ${n}: ${seen}") }
  while n > 3 { return scan(n - 1, if seen.len() > 7 { "" } else { seen + "r" }) }
  Ok(seen.len())
}
// The last of `&&` and `||`.
fn all(xs: List[Int], most: Int) -> Bool = match xs {
  Nil => true
  Cons(x, rest) => x < most && all(rest, most)
}
fn any(xs: List[Int], want: Int) -> Bool = match xs {
  Nil => false
  Cons(x, rest) => x == want || any(rest, want)
}
// One that gives nothing.
fn say(n: Int, every: Int) with Stdio {
  if n % every == 0 { print(n) }
  if n > 0 { say(n - 1, every) }
}
// Whose arguments read each other.
fn gcd(a: Int, b: Int) -> Int = if b == 0 { a } else { gcd(b, a % b) }
fn fib(n: Int, a: Int, b: Int) -> Int = if n == 0 { a } else { fib(n - 1, b, (a + b) % 1000003) }
// Variables of its own, with a value kept from one round in none of the next.
fn kept(n: Int, acc: Int) -> Int {
  var name = ""
  if n % 3 == 0 { name = "n${n}" }
  let xs = [n, acc % 10, name.len()]
  if n == 0 { return acc + name.len() }
  kept(n - 1, (acc + xs.at(1) + name.len()) % 1000003)
}
// Given a function.
fn times(n: Int, x: Int, f: fn(Int) -> Int) -> Int = if n == 0 { x } else { times(n - 1, f(x), f) }

fn weigh(o: Option[Int]) -> Int = match o { Some(x) => x, None => -1 }

pub fn summed(n: Int) -> Int = sum(n, 0)
pub fn walked(n: Int) -> Int = walk(upto(n), 0)
pub fn turned(n: Int) -> Int = walk(turn(upto(n), Nil), 0)
pub fn shared(n: Int) -> Int {
  let xs = upto(n)
  let ys = turn(xs, Nil)
  (walk(xs, 0) * 3 + walk(ys, 0)) % 1000003
}
pub fn texts(n: Int) -> Int = text(n, "", "b").len()
pub fn found(n: Int) -> Int = weigh(find(upto(n), 0)) + weigh(find(upto(n), -5))
pub fn reads(n: Int) -> Int = match scan(n, "") { Ok(k) => k, Err(m) => 100 + m.len() }
pub fn every(n: Int) -> Int = (if all(upto(n), n) { 1 } else { 0 }) + (if all(upto(n), 1) { 2 } else { 0 })
pub fn some(n: Int) -> Int = (if any(upto(n), 0) { 1 } else { 0 }) + (if any(upto(n), -1) { 2 } else { 0 })
pub fn divisor(n: Int) -> Int = gcd(n * 12, 18)
pub fn fibs(n: Int) -> Int = fib(n, 0, 1)
pub fn keeps(n: Int) -> Int = kept(n, 0)
pub fn calls(n: Int) -> Int {
  let by = [n % 7, 3]
  times(n, 1, fn(x: Int) -> Int { (x * by.at(1) + by.at(0)) % 1000003 })
}
pub fn says(n: Int) with Stdio { say(n, n / 2 + 1) }

pub fn again(n: Int) -> Int {
  var t = 0
  for i in 0..n {
    let k = i % 40
    t = (t + summed(k) + walked(k) + turned(k) + shared(k) + texts(k) + found(k) + reads(k) + every(k) +
      some(k) + divisor(k) + fibs(k) + keeps(k) + calls(k)) % 1000003
  }
  t
}
"#;

const ALL: [&str; 13] = [
    "summed", "walked", "turned", "shared", "texts", "found", "reads", "every", "some", "divisor",
    "fibs", "keeps", "calls",
];

/// `src` with each of its functions' own calls put in a variable first, which
/// makes no loop: `f(x)` becomes `{ let r = f(x); r }`.
fn recursions(src: &str) -> String {
    let mut out = src.to_string();
    for (call, ty) in [
        ("sum(n - 1, (acc * 31 + n) % 1000003)", "Int"),
        ("walk(rest, (acc * 7 + x) % 1000003)", "Int"),
        ("turn(rest, Cons(x, acc))", "List[Int]"),
        ("find(rest, want)", "Option[Int]"),
        ("gcd(b, a % b)", "Int"),
        ("fib(n - 1, b, (a + b) % 1000003)", "Int"),
        (
            "kept(n - 1, (acc + xs.at(1) + name.len()) % 1000003)",
            "Int",
        ),
        ("times(n - 1, f(x), f)", "Int"),
        ("all(rest, most)", "Bool"),
        ("any(rest, want)", "Bool"),
        (
            "text(n - 1, b, if a.len() > 9 { \"\" } else { a + \"${n % 10}\" })",
            "String",
        ),
        (
            "scan(n - 1, if seen.len() > 7 { \"\" } else { seen + \"r\" })",
            "Result[Int, String]",
        ),
    ] {
        assert_eq!(out.matches(call).count(), 1, "{call}");
        let name = call.split('(').next().unwrap();
        out = out.replace(call, &format!("called_{name}({call})"));
        out += &format!("fn called_{name}(x: {ty}) -> {ty} {{\n  var y = x\n  y = x\n  y\n}}\n");
    }
    out
}

#[test]
fn gives_what_the_recursion_gives() {
    let plain = wasm_no_trace(&recursions(SRC));
    let e = run(&plain, "summed", &[2_000_000], false)
        .expect_err("a recursion")
        .to_string();
    assert!(e.contains("call stack exhausted"), "{e}");
    for wasm in [wasm(SRC), wasm_no_trace(SRC)] {
        for func in ALL.iter().chain(&["again"]) {
            for n in [0, 1, 2, 3, 7, 50, 1009] {
                let of =
                    |w: &[u8]| run(w, func, &[n], false).unwrap_or_else(|e| panic!("{func}: {e}"));
                assert_eq!(of(&wasm).0, of(&plain).0, "{func}({n})");
            }
        }
    }
}

#[test]
fn a_deep_recursion_does_not_take_the_stack() {
    for wasm in [wasm(SRC), wasm_no_trace(SRC)] {
        for func in ALL.iter().chain(&["says"]) {
            run(&wasm, func, &[300_000], false).unwrap_or_else(|e| panic!("{func}: {e}"));
        }
    }
}

/// The compiler written in Ayu makes the same loops.
#[test]
fn so_it_is_in_the_compiler_in_ayu() {
    let (ours, plain) = (by_selfhost("tail-calls", SRC), wasm_no_trace(SRC));
    for func in ALL {
        for n in [0, 1, 7, 50, 300_000] {
            let of = |w: &[u8]| run(w, func, &[n], false).unwrap_or_else(|e| panic!("{func}: {e}"));
            assert_eq!(of(&ours).0, of(&plain).0, "{func}({n})");
        }
    }
    let (_, few) = run_and_measure(&ours, "again", 400);
    let (_, many) = run_and_measure(&ours, "again", 20_000);
    assert_eq!(few, many, "pages after 400 and after 20000");
}

#[test]
fn what_is_made_is_freed() {
    for wasm in [wasm(SRC), wasm_no_trace(SRC)] {
        let (_, few) = run_and_measure(&wasm, "again", 400);
        let (_, many) = run_and_measure(&wasm, "again", 20_000);
        assert_eq!(few, many, "pages after 400 and after 20000");
        // A round frees what the round before made.
        let (_, few) = run_and_measure(&wasm, "texts", 1_000);
        let (_, many) = run_and_measure(&wasm, "texts", 1_000_000);
        assert_eq!(few, many, "pages after 1000 and after 1000000 rounds");
    }
}

#[test]
fn effects_keep_their_order() {
    let src = r#"
fn down(n: Int, m: Int) with Stdio {
  print("round ${n} ${m}")
  if n > 0 { down({ print("first"); n - 1 }, { print("second"); m + n }) }
}
pub fn main() with Stdio { down(2, 0) }
"#;
    for wasm in [wasm(src), wasm_no_trace(src)] {
        let (_, host) = run(&wasm, "main", &[], false).unwrap();
        let said: Vec<String> = host.output.iter().map(|v| v.to_string()).collect();
        assert_eq!(
            said.join(", "),
            "round 2 0, first, second, round 1 2, first, second, round 0 3"
        );
    }
}

#[test]
fn the_rounds_are_one_span() {
    let src = "
fn seen(n: Int) -> Int {
  var x = n
  while x > 10 { x = x - 1 }
  x
}
fn go(n: Int, acc: Int) -> Int = if n == 0 { acc } else { go(n - 1, acc + seen(n)) }
pub fn f() -> Int = go(2, 0)";
    assert_eq!(
        tree(&traced(src, "f", &[])),
        ["f <- -", "go <- f", "seen <- go", "seen <- go"]
    );
}

/// A failure in round n says what it said in call n, and where.
#[test]
fn a_failure_names_the_same_place() {
    let src = r#"
fn divides(i: Int, acc: Int) -> Int = if i < -5 { acc } else { divides(i - 1, acc + 100 / i) }
fn grows(i: Int, x: Int) -> Int = if i == 0 { x } else { grows(i - 1, x * 10) }
pub fn zero() -> Int = divides(3, 0)
pub fn overflow() -> Int = grows(50, 1)
"#;
    for wasm in [wasm(src), wasm_no_trace(src)] {
        for (func, said) in [
            ("zero", "division by zero at 2:"),
            ("overflow", "integer overflow in `*` at 3:"),
        ] {
            let e = run(&wasm, func, &[], false).expect_err(func).to_string();
            assert!(e.starts_with(said), "{func}: {e}");
        }
    }
}

/// A task that goes round can still be cancelled, and stopped by a failure.
#[test]
fn a_round_that_waits_can_be_cancelled() {
    let src = r#"
fn tick(n: Int) -> Result[Int, String] with Clock {
  match sleep(Duration.ms(1)) {
    Ok(_) => tick(n + 1)
    Err(e) => Err(e)
  }
}
pub fn main() -> Int with Spawn, Clock {
  let t = spawn tick(0)
  let _ = sleep(Duration.ms(20))
  t.cancel()
  match t.join() { Ok(Err(e)) => e.len(), _ => -1 }
}
"#;
    for wasm in [wasm(src), wasm_no_trace(src)] {
        assert_eq!(run(&wasm, "main", &[], false).unwrap().0, Some(9));
    }
}
