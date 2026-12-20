//! The first field of an enum's value, or of a tuple, that needs only four
//! bytes is beside the tag (`src/layout.rs`): what is written there is what is
//! read, whoever writes and reads it.
mod common;
use common::*;

/// Fields of every kind in every place: made while the program runs and as
/// constants, matched, read with `.0`, taken out, changed in place, dropped.
const PROGRAM: &str = r#"
enum Shape {
  Empty
  Name(String)
  Count(Int, String)
  Flags(Bool, Char, Float)
  Both(Float, String, Array[Int], Int)
  Call(Int, fn(Int) -> Int)
  Wide(Int, Float)
  Inner((Int, String), Shape)
}
struct Point { x: Int, label: String }

const fixed: Array[Shape] = [Name("n"), Count(-7, "c"), Flags(true, 'z', 0.5), Both(1.5, "b", [1, 2], 9223372036854775807), Wide(-1, 2.0)]
const pair: (Int, String) = (41, "forty-one")

fn show(s: Shape) -> String = match s {
  Empty => "empty",
  Name(a) => a,
  Count(n, a) => "${n} ${a}",
  Flags(a, b, c) => "${a} ${b} ${c}",
  Both(a, b, c, d) => "${a} ${b} ${c} ${d}",
  Call(n, f) => "${f(n)}",
  Wide(a, b) => "${a} ${b}",
  Inner((n, a), rest) => "${n} ${a} < ${show(rest)}",
}

fn made(n: Int) -> Shape = match n % 8 {
  0 => Name("${n}"),
  1 => Count(n, "c${n}"),
  2 => Flags(n > 4, 'q', n.to_float()),
  3 => Both(n.to_float(), "b${n}", [n, n + 1], -n),
  4 => Call(n, fn(x: Int) -> Int { x * n }),
  5 => Wide(n, 0.25),
  6 => Inner((n, "i${n}"), made(n - 3)),
  _ => Empty,
}

// A value of the same size takes the memory of the one taken apart.
fn swapped(s: Shape) -> Shape = match s {
  Count(n, a) => Count(n + 1, a + "!"),
  Both(a, b, c, d) => Both(a + 1.0, b + "!", c.push(3), d - 1),
  Wide(n, x) => Wide(n * 2, x),
  other => other,
}

fn taken(n: Int) -> String {
  var t = (n, "t${n}", [n])
  var out = ""
  for i in 0..3 {
    t = (t.0 + 1, t.1 + "${i}", t.2.push(i))
    out = out + t.1
  }
  "${out} ${t.0} ${t.2}"
}

fn firsts(xs: List[(Float, Point)]) -> String = match xs {
  Cons((x, Point { x: n, label: l }), rest) => "${x} ${n} ${l};" + firsts(rest),
  Nil => "",
}

pub fn churn(n: Int) -> Int {
  var sum = 0
  for i in 0..n {
    sum = sum + show(swapped(made(i))).len() + taken(i).len()
  }
  sum
}

pub fn main() with Stdio {
  for s in fixed { print("${show(s)} / ${show(swapped(s))}") }
  for n in 0..8 { print("${show(made(n))} / ${show(swapped(made(n)))}") }
  print("${pair.0} ${pair.1} ${taken(5)}")
  print(firsts([(0.5, Point { x: 1, label: "p" }), (1.5, Point { x: 2, label: "q" })].to_list()))
  print("${["b", "a"].to_list()} ${[(1, 'x', 2.5), (2, 'y', 3.5)]} ${(true, 7)} ${(8, false)}")
  let m: Map[String, (Int, String)] = Map.new()
  print("${m.insert("k", (1, "one")).insert("j", (2, "two"))}")
}
"#;

const PRINTED: &str = "\
n / n
-7 c / -6 c!
true z 0.5 / true z 0.5
1.5 b [1, 2] 9223372036854775807 / 2.5 b! [1, 2, 3] 9223372036854775806
-1 2.0 / -2 2.0
0 / 0
1 c1 / 2 c1!
false q 2.0 / false q 2.0
3.0 b3 [3, 4] -3 / 4.0 b3! [3, 4, 3] -4
16 / 16
5 0.25 / 10 0.25
6 i6 < 3.0 b3 [3, 4] -3 / 6 i6 < 3.0 b3 [3, 4] -3
empty / empty
41 forty-one t50t501t5012 8 [5, 0, 1, 2]
0.5 1 p;1.5 2 q;
[\"b\", \"a\"] [(1, 'x', 2.5), (2, 'y', 3.5)] (true, 7) (8, false)
{\"j\": (2, \"two\"), \"k\": (1, \"one\")}
";

fn agree(wasm: &[u8]) {
    let (_, host) = run(wasm, "main", &[], false).unwrap();
    let text: String = host.output.iter().map(|v| format!("{v}\n")).collect();
    assert_eq!(text, PRINTED);
    // Nothing is kept, and nothing is freed twice.
    let pages = |n: i64| run(wasm, "churn", &[n], false).unwrap().1.memory_pages;
    assert_eq!(pages(50), pages(5_000));
}

#[test]
fn each_field_is_read_where_it_was_written() {
    agree(&wasm_no_trace(PROGRAM));
}

/// With threads, and with the calls traced.
#[test]
fn so_it_is_in_the_other_builds() {
    let spawns = format!(
        "{PROGRAM}\npub fn away() -> Int with Spawn = (spawn churn(10)).join().unwrap_or(0)\n"
    );
    agree(&wasm(&spawns));
    agree(&wasm(PROGRAM));
}

#[test]
fn so_it_is_in_the_compiler_in_ayu() {
    agree(&by_selfhost("beside-tag", PROGRAM));
}

/// A cell of a list is 16 bytes, whether what it holds needs eight or four.
#[test]
fn a_cell_of_a_list_takes_sixteen_bytes() {
    let src = r#"
bench "numbers" { measure { [1, 2, 3, 4].to_list() } }
bench "nothing" { measure { [1, 2, 3, 4] } }
"#;
    let benches = ayu::compile_benches(src).unwrap();
    let quick = ayu::runtime::BenchOptions {
        time: std::time::Duration::from_millis(20),
        ..Default::default()
    };
    let found = ayu::runtime::run_benches(&benches, None, "", quick).unwrap();
    let bytes = |k: usize| found[k].now.as_ref().unwrap().bytes;
    assert_eq!(bytes(0) - bytes(1), 64.0);
}
