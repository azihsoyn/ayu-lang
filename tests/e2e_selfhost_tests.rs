// `ayu test` on the modules that the compiler written in Ayu makes: each test
// passes, fails and prints as it does in the Rust compiler's module.
mod common;
use ayu::runtime::{TestOptions, run_tests_with};
use common::*;

const PLAIN: &str = r#"
fn half(n: Int) -> Int requires n >= 0 = n / 2

test "passes" { assert_eq(half(8), 4) }
test "two sides" { assert_eq(half(8), 5) }
test "asserts" { assert(half(8) == 5) }
test "requires" { assert_eq(half(0 - 8), 4) }
test "prints" with Stdio { print("text ${half(6)}") }
test "divides" { assert_eq(half(8) / half(1), 1) }
"#;

const CASES: &str = r#"
struct Order { id: Int, names: Array[String] }

test "takes an object" with Test {
  each case {
    run case(Order { id: 7, names: ["a", "b"] })
    assert(case_failed() || !case_failed())
  }
  case "passes" (o: Order) { assert_eq(o.names.len(), 2) }
  case "fails" (o: Order) { assert_eq(o.names, ["a"]) }
  case "reads nothing" (_o: Order) { assert(true) }
}

test "takes numbers" {
  each case {
    // (A closure here is no case of its own.)
    let pair = fn(a: Int) -> (Int, Float) { (a, 2.5) }
    run case(pair(3))
  }
  case "both" (p: (Int, Float)) { assert_eq(p.0.to_float() + p.1, 5.5) }
  case "wrong" (p: (Int, Float)) { assert_eq(p.1, 2.0) }
}

test "an Int" {
  each case { run case(41) }
  case "adds" (n: Int) { assert_eq(n + 1, 42) }
}

test "a Float" {
  each case { run case(1.5) }
  case "adds" (x: Float) { assert_eq(x + 1.0, 2.5) }
}

test "no value" {
  case "first" { assert(true) }
  case "second" { assert_eq(1, 2) }
}

test "around" with Stdio {
  each case {
    print("before")
    run case()
    print("after")
  }
  case "prints" { print("in") }
  case "fails" { assert_eq("a", "b") }
}
"#;

const INPUTS: &str = r#"
fn sorted(xs: Array[Int]) -> Bool {
  var i = 1
  while i < xs.len() {
    if xs.at(i - 1) > xs.at(i) { return false }
    i = i + 1
  }
  true
}

test "reverse" for xs: Array[Int] { assert_eq(xs.reverse().reverse(), xs) }
test "sorted" for xs: Array[Int] { assert(sorted(xs)) }
test "small" for x: Int, s: String { assert(x < 1000 || s.len() > 0) }
test "pairs" for p: (Option[Bool], Char) { assert(p.0 != Some(true)) }
test "cases" {
  each case { run case(3) }
  case "holds" (n: Int) for x: Bool { assert(x || n == 3) }
  case "fails" (n: Int) for x: Int { assert(x < n) }
}
"#;

// The tests that `ayu test` writes itself, for `same as` and `cost`.
const OWN: &str = r#"
enum Side { Left, Right }
impl Arbitrary for Side {
  fn arbitrary() -> Side = if Bool.arbitrary() { Left } else { Right }
  fn written(self) -> String = match self { Left => "Left", Right => "Right" }
}

fn clamp_reference(x: Int) -> Int = if x < 0 { 0 } else if x > 100 { 100 } else { x }
fn clamp(x: Int) -> Int
  same as clamp_reference
= if x < 0 { 0 } else if x >= 100 { 99 } else { x }

fn half_reference(x: Float, s: Side) -> Float = match s { Left => x / 2.0, Right => x }
fn half(x: Float, s: Side) -> Float
  same as half_reference
= match s { Left => x * 0.5, Right => x }

fn down_reference(x: Int) -> Int = x - 1
fn down(x: Int) -> Int
  requires x > 10
  requires x < 1000
  same as down_reference
= if x > 10 && x < 1000 { x - 1 } else { 0 }

fn above[T: Ord](xs: List[T], by: T) -> Int
  cost n where n = xs.len()
= xs.fold(0, fn(a: Int, x: T) -> Int { if x > by { a + 1 } else { a } })

// The program's own, not the prelude's that the test of a `cost` calls.
fn gen_run_once(n: Int) -> Int = n

test "below" { assert_eq(clamp(-5), gen_run_once(0)) }
test "at the top" { assert_eq(clamp(100), 99) }
"#;

const HELPERS: &str = r#"
test "sets the environment" with Env, Clock, Test {
  each case {
    set_env("AYU_SELFHOST_FEE", "100")
    start_at(Time.parse_rfc3339("2026-01-31T23:59:00Z").unwrap_or(Time.now()))
    run case(test_id())
  }
  case "reads it" (id: String) {
    assert(id.starts_with("t"))
    assert_eq(env_var("AYU_SELFHOST_FEE"), Some("100"))
  }
  case "the clock" (_id: String) { assert_eq(Time.now().to_rfc3339(), "2026-01-31T23:59:00Z") }
}
test "another test does not see it" with Env { assert_eq(env_var("AYU_SELFHOST_FEE"), None) }
"#;

const TASKS: &str = r#"
fn add(a: Int, b: Int) -> Int = a + b

fn boom(n: Int) -> Int {
  assert(n < 3)
  n
}

fn send_one(ch: Chan[Int], n: Int) -> Result[(), String] with Spawn {
  ch.send(n)?
  Ok(())
}

fn receives(ch: Chan[Int]) -> Result[Int, String] with Spawn = ch.recv()

fn below(ch: Chan[Int]) -> Result[Int, String] with Spawn {
  let t = spawn receives(ch)
  match t.join() {
    Ok(r) => r,
    Err(why) => Err("below: ${why}"),
  }
}

fn loops() -> Int with Spawn {
  var n = 0
  while !cancelled() {
    n = 1
  }
  n
}

fn slow() -> Result[Int, String] with Spawn, Clock {
  sleep(Duration.ms(60000))?
  Ok(1)
}

test "joins" with Spawn {
  let t = spawn add(1, 2)
  assert_eq(t.join(), Ok(3))
}

test "a task fails" with Spawn {
  let t = spawn boom(4)
  assert_eq(t.join(), Ok(4))
}

test "depends on the order" with Spawn {
  let ch: Chan[Int] = chan(2)
  let _a = spawn send_one(ch, 1)
  let _b = spawn send_one(ch, 2)
  assert_eq(ch.recv(), Ok(1))
}

test "values in order" with Spawn {
  let ch: Chan[Int] = chan(1)
  let t = spawn send_one(ch, 1)
  let _ = t.join()
  ch.close()
  var sum = 0
  for x in ch { sum = sum + x }
  assert_eq(sum, 1)
}

test "deadlock" with Spawn {
  let full: Chan[Int] = chan(0)
  let empty: Chan[Int] = chan(0)
  let _t = spawn send_one(full, 1)
  let _ = empty.recv()
}

test "a select that waits" with Spawn {
  let a: Chan[Int] = chan(0)
  let b: Chan[Int] = chan(0)
  let got = select {
    let x = a.recv() => x
    let y = b.recv() => y
  }
  assert_eq(got, 1)
}

test "a select between two" with Spawn {
  let a: Chan[Int] = chan(0)
  let b: Chan[Int] = chan(0)
  let _t = spawn send_one(a, 1)
  let _u = spawn send_one(b, 2)
  let first = select {
    let x = a.recv() => x
    let y = b.recv() => y
  }
  let second = select {
    let x = a.recv() => x
    let y = b.recv() => y
  }
  assert_eq(first + second, 3)
  assert_eq(first, 1)
}

test "cancelled below" with Spawn {
  let ch: Chan[Int] = chan(0)
  let t = spawn below(ch)
  t.cancel()
  let r = t.join().unwrap_or(Ok(0))
  assert(r == Err("cancelled") || r == Err("below: cancelled"))
}

test "a loop asks" with Spawn {
  let t = spawn loops()
  t.cancel()
  assert(t.join().unwrap_or(2) < 2)
}

test "a deadline" with Spawn, Clock {
  let r = school(deadline: Duration.ms(100)) {
    let t = spawn slow()
    t.join()
  }
  assert_eq(r, Ok(Err("cancelled")))
}
"#;

const MOCKS: &str = r#"
enum MailError { Timeout, Refused }

fn send_mail(to: String) -> Result[(), MailError] with Stdio {
  print("sending to ${to}")
  Ok(())
}

fn invite(to: String) -> String with Stdio {
  match send_mail(to) {
    Ok(_) => "sent",
    Err(Timeout) => "retry later",
    Err(Refused) => "refused",
  }
}

struct Client { base: String }

impl Client {
  fn send(self, path: String) -> Result[String, String] with Stdio = Ok(self.base + path)
  fn make(base: String) -> Client with Stdio = Client { base }
}

fn fetch(c: Client, p: String) -> String with Stdio = match c.send(p) {
  Ok(s) => s,
  Err(e) => "failed: " + e,
}

fn twice(n: Int) -> Int with Stdio = n * 2

fn apply(f: fn(Int) -> Int with Stdio, n: Int) -> Int with Stdio = f(n)

fn digit(n: Int) -> Int with Stdio = n % 10

// Only reads its argument, which its caller then keeps.
fn size(s: String) -> Int with Stdio, Spawn = s.len()

fn measure(t: String) -> (Int, String) with Stdio, Spawn {
  let s = t + "!"
  let n = size(s)
  (n, s)
}

fn scaled(n: Int) -> Int with Stdio = digit(n) * 100000000000000000

fn place(n: Int) -> Int with Stdio = if n < 0 { 0 } else { n % 10 }

fn pick(n: Int) -> Int with Stdio {
  let xs = [10, 11, 12, 13, 14, 15, 16, 17, 18, 19]
  xs.at(place(n))
}

fn count(n: Int) -> Int with Stdio
  ensures result >= 0
{
  if n < 0 { 0 } else { n }
}

linear struct Tx { writes: Int }

impl Tx {
  fn put(self, n: Int) -> Result[Tx, String] with Stdio {
    let Tx { writes } = self
    Ok(Tx { writes: writes + n })
  }
  fn commit(self) -> Int with Stdio {
    let Tx { writes } = self
    writes
  }
}

fn save(n: Int) -> Result[Int, String] with Stdio = match (Tx { writes: 0 }).put(n) {
  Ok(tx) => Ok(tx.commit()),
  Err(e) => Err(e),
}

test "replaced" with Stdio, Test {
  mock(send_mail, fn(to) { Err(Timeout) })
  assert_eq(invite("a"), "retry later")
}

test "real without a mock" with Stdio, Test {
  assert_eq(invite("a"), "sent")
}

test "calls the real one" with Stdio, Test {
  mock(send_mail, fn(to) {
    let _ = send_mail(to + "!")
    Err(Refused)
  })
  assert_eq(invite("b"), "refused")
}

test "replaced again" with Stdio, Test {
  mock(send_mail, fn(to) { Err(Timeout) })
  mock(send_mail, fn(to) { Err(Refused) })
  assert_eq(invite("c"), "refused")
}

test "in a task" with Stdio, Spawn, Test {
  mock(send_mail, fn(to) { Err(Timeout) })
  let t = spawn invite("d")
  assert_eq(t.join(), Ok("retry later"))
}

test "a method" with Stdio, Test {
  mock(Client.send, fn(c, p) {
    match c.send(p) {
      Ok(s) => Ok(s + "!"),
      Err(e) => Err(e),
    }
  })
  assert_eq(fetch(Client { base: "x" }, "/a"), "x/a!")
  mock(Client.make, fn(b) { Client { base: "made" } })
  assert_eq(Client.make("real").base, "made")
}

test "as a value" with Stdio, Test {
  mock(twice, fn(n) { n * 3 })
  assert_eq(apply(twice, 2), 6)
  assert_eq([1, 2].map(twice), [3, 6])
}

test "out of the real range overflows loudly" with Stdio, Test {
  mock(digit, fn(n) { 1000 })
  assert_eq(scaled(1), 0)
}

test "out of the real range is still checked as an index" with Stdio, Test {
  mock(place, fn(n) { 1000 })
  assert_eq(pick(1), 0)
}

test "keeps what the real one only reads" with Stdio, Spawn, Test {
  let ch: Chan[String] = chan(1)
  mock(size, fn(s) {
    let _ = ch.send(s)
    7
  })
  let (n, s) = measure("ab")
  assert_eq(n, 7)
  assert_eq(s, "ab!")
  assert_eq(ch.recv(), Ok("ab!"))
}

test "the contract binds the replacement" with Stdio, Test {
  mock(count, fn(n) { 0 - 1 })
  assert_eq(count(5), 0 - 1)
}

test "a linear argument" with Stdio, Test {
  mock(Tx.put, fn(tx, n) {
    let _ = tx.commit()
    Err("lost")
  })
  assert_eq(save(3), Err("lost"))
  mock(Tx.put, fn(tx, n) { tx.put(n + 1) })
  assert_eq(save(3), Ok(4))
}

test "cases" with Stdio, Test {
  each case {
    mock(twice, fn(n) { n + 10 })
    run case(1)
    assert_eq(twice(1), 11)
  }
  case "mocked" (n: Int) {
    mock(send_mail, fn(to) { Err(Timeout) })
    assert_eq(invite("e"), "retry later")
  }
  case "not carried over" (n: Int) {
    assert_eq(invite("f"), "sent")
    assert_eq(twice(n), 11)
  }
}
"#;

/// What each test says: its name, why it failed, what it printed and the
/// inputs that were found for it.
fn outcomes(module: &[u8]) -> Vec<String> {
    run_tests_with(module, "", TestOptions::default())
        .into_iter()
        .map(|r| {
            let (name, failure) = (r.name, r.failure);
            format!("{name}: {failure:?} {:?} {:?}", r.output, r.generated)
        })
        .collect()
}

#[test]
fn tests_agree() {
    for (name, src, count) in [
        ("plain", PLAIN, 6),
        ("cases", CASES, 11),
        ("inputs", INPUTS, 6),
        ("own", OWN, 6),
        ("helpers", HELPERS, 3),
        ("mocks", MOCKS, 14),
    ] {
        let made = tests_by_selfhost(name, src);
        wasmparser::validate(&made).expect("generated module must validate");
        let rust = ayu::compile_tests(src).unwrap_or_else(|e| panic!("{name}: {e}"));
        let want = outcomes(&rust);
        assert_eq!(want.len(), count, "{name}: {want:#?}");
        assert_eq!(outcomes(&made), want, "{name}");
    }
}

/// Tests with tasks run under the deterministic scheduler, where every point
/// at which another task may run is the same: the same schedules fail, for the
/// same seed and by the same path.
#[test]
fn tests_with_tasks_agree() {
    let made = tests_by_selfhost("tasks", TASKS);
    wasmparser::validate(&made).expect("generated module must validate");
    let rust = ayu::compile_tests(TASKS).unwrap();
    let outcomes = |module: &[u8], preemptions| -> Vec<String> {
        let options = TestOptions {
            explore: 100,
            preemptions,
            ..Default::default()
        };
        run_tests_with(module, "", options)
            .into_iter()
            .map(|r| {
                let found = (r.seed, r.schedule, r.schedules, r.complete);
                format!("{}: {:?} {:?} {found:?}", r.name, r.failure, r.output)
            })
            .collect()
    };
    for preemptions in [None, Some(2)] {
        let want = outcomes(&rust, preemptions);
        assert_eq!(want.len(), 10, "{want:#?}");
        assert_eq!(outcomes(&made, preemptions), want);
    }
}
