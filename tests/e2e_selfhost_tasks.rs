// Tasks in the modules that the compiler written in Ayu makes: what the tests
// of the Rust compiler's (`e2e_tasks.rs`) ask of them.
mod common;
use common::*;

/// How a call ends: what it gives and prints, or the message it fails with.
fn ending(wasm: &[u8], name: &str, args: &[i64]) -> String {
    match run(wasm, name, args, false) {
        Ok((value, host)) => format!("{value:?} {:?}", host.output),
        Err(e) => e.to_string(),
    }
}

fn agree(name: &str, src: &str, calls: &[(&str, &[i64])]) {
    let made = by_selfhost(name, src);
    wasmparser::validate(&made).expect("generated module must validate");
    let rust = wasm(src);
    for (func, args) in calls {
        let (got, want) = (ending(&made, func, args), ending(&rust, func, args));
        assert_eq!(got, want, "{func}({args:?})");
    }
}

#[test]
fn spawned_tasks_agree() {
    agree(
        "threads",
        THREADS,
        &[
            ("par", &[20]),
            ("nested", &[10]),
            ("generic", &[]),
            ("values", &[]),
            ("heap", &[]),
            ("many", &[]),
            ("child_fails", &[]),
            ("unjoined", &[]),
            ("unjoined_fails", &[]),
            ("many_unjoined", &[2000]),
            ("handed_over", &[]),
            ("handed_over_fails", &[]),
            ("school_value", &[]),
            ("school_fails", &[]),
            ("caught", &[5]),
            ("caught", &[0]),
            ("caught_twice", &[]),
            ("joined_after_caught", &[]),
            ("guarded", &[2000]),
            ("endless", &[]),
        ],
    );
}

/// Cancellation and deadlines, of tasks that wait for no channel.
const WITHOUT_CHANNELS: &str = r#"
fn slow() -> Result[Int, String] with Spawn, Clock {
  sleep(Duration.ms(60000))?
  Ok(1)
}
fn fast(n: Int) -> Result[Int, String] with Spawn, Clock {
  sleep(Duration.ms(10))?
  Ok(n)
}
fn spin() -> Int with Spawn {
  var rounds = 0
  while !cancelled() { rounds = rounds + 1 }
  7
}
// A cancellation reaches the tasks that a task started.
fn parent() -> Result[Int, String] with Spawn, Clock {
  let t = spawn slow()
  let r = t.join()?
  r
}
pub fn woken() with Spawn, Stdio, Clock {
  let a = spawn slow()
  let b = spawn spin()
  let c = spawn parent()
  let _ = sleep(Duration.ms(20))
  a.cancel()
  b.cancel()
  c.cancel()
  print("${a.join()} ${b.join()} ${c.join()}")
}
fn half(n: Int) -> Int
  ensures result * 2 == n
= n / 2
fn even(n: Int) -> Int {
  assert(n % 2 == 0)
  n
}
fn part(n: Int) -> Int = 100 / n
fn large(n: Int) -> Int = n * 9223372036854775807
pub fn texts() with Spawn, Stdio {
  for n in 0..4 {
    print("${(spawn half(n)).try_join()}")
    print("${(spawn even(n)).try_join()}")
    print("${(spawn part(n)).try_join()}")
    print("${(spawn large(n)).try_join()}")
  }
}
fn five() -> Int = 5
pub fn ended() with Spawn, Stdio {
  let t = spawn five()
  print(t.join().unwrap_or(0))
  t.cancel()
  print(t.join().unwrap_or(0))
  print(if cancelled() { "main cancelled" } else { "main goes on" })
}
pub fn deadlines() with Spawn, Stdio, Clock {
  let start = Instant.now()
  let (a, b, c, d) = school(deadline: Duration.ms(300)) {
    let a = spawn slow()
    let b = spawn fast(2)
    let c = spawn spin()
    let d = spawn parent()
    (a.join(), b.join(), c.join(), d.join())
  }
  let ms = start.elapsed().as_ms()
  print("${a} ${b} ${c} ${d}")
  print(if ms >= 250 && ms < 20000 { "at the deadline" } else { "after ${ms} ms" })
  let f = spawn fast(3)
  print("${f.join()}")
}
"#;

#[test]
fn cancelled_tasks_agree() {
    agree(
        "cancelled",
        WITHOUT_CHANNELS,
        &[
            ("woken", &[]),
            ("texts", &[]),
            ("ended", &[]),
            ("deadlines", &[]),
        ],
    );
}

/// Objects that tasks share, change and give: counts that change at once, and
/// memory freed by another thread than the one that asked for it.
const SHARED: &str = r#"
enum Tree { Leaf, Node(Tree, String, Tree) }
struct Half { x: Float, name: String }

fn grown(n: Int, tag: String) -> Tree = if n == 0 { Leaf } else { Node(grown(n - 1, tag), "${tag}${n}", grown(n - 1, tag)) }

fn size(t: Tree) -> Int = match t {
  Leaf => 0,
  Node(l, s, r) => size(l) + s.len() + size(r),
}

fn work(t: Tree, names: Array[String], k: Int) -> (Array[String], Int) {
  var mine = names
  var sum = 0
  for i in 0..200 {
    mine = mine.set(i % mine.len(), "${k}-${i}").push("more${i}")
    sum = sum + size(t)
  }
  (mine, sum)
}

fn made(n: Int, f: Float) -> Option[Half] = if n > 2 { Some(Half { x: f * 2.0, name: "n${n}" }) } else { None }

fn called(f: fn(Int) -> String, n: Int) -> String = f(n)

pub fn run(n: Int) -> String with Spawn {
  let t = grown(6, "leaf")
  let names = ["a", "b${n}"]
  var tasks: List[Task[(Array[String], Int)]] = Nil
  for k in 0..8 {
    tasks = Cons(spawn work(t, names, k), tasks)
  }
  let sums = tasks.map(fn(x: Task[(Array[String], Int)]) -> Int with Spawn {
    match x.join() {
      Ok((all, sum)) => sum + all.fold(0, fn(a: Int, s: String) -> Int { a + s.len() }),
      Err(_) => 0,
    }
  })
  let h = spawn made(n, 1.5)
  let text = match h.join() {
    Ok(Some(half)) => "${half.name} ${half.x}",
    Ok(None) => "none",
    Err(why) => why,
  }
  let prefix = "p${n}"
  let c = spawn called(fn(k: Int) -> String { "${prefix}:${k}" }, n)
  "${sums} ${text} ${c.join()} ${names} ${size(t)}"
}
"#;

#[test]
fn tasks_that_share_objects_agree() {
    let src = format!(
        "{SHARED}\npub fn main() with Spawn, Stdio {{\n  for n in 0..6 {{\n    print(run(n))\n  }}\n}}\n"
    )
    .replace("pub fn run", "fn run");
    agree("shared", &src, &[("main", &[])]);
}
