//! An array literal is one level of the tree however many elements it has
//! (SPEC §3): a long one compiles and runs, in a test's own thread too, in
//! time linear in its length.

mod common;

use ayu::runtime::{Value, run};
use std::time::{Duration, Instant};

/// What `main` of `src` prints, compiled in this thread.
fn printed(src: &str) -> Vec<String> {
    printed_by(&common::wasm(src))
}

fn printed_by(wasm: &[u8]) -> Vec<String> {
    let out = run(wasm, "main", &[], false).unwrap().1.output;
    out.into_iter()
        .map(|v| match v {
            Value::Int(n) => n.to_string(),
            Value::Str(s) | Value::Stderr(s) => s,
        })
        .collect()
}

/// The stages written in Ayu read a long one without a call for each element.
#[test]
fn the_compiler_in_ayu_reads_a_long_one() {
    let src = program(&list(N, |i| i.to_string()), "Int", "x");
    let made = common::by_selfhost("long", &src);
    assert_eq!(printed_by(&made), ["10000", "49995000"]);
}

/// `[0, 1, ..., n - 1]`, each element written by `item`.
fn list(n: usize, item: impl Fn(usize) -> String) -> String {
    let items: Vec<String> = (0..n).map(item).collect();
    format!("[{}]", items.join(", "))
}

/// A program that prints the length of `list` (of `elem`s) and `sum`
/// folded over it.
fn program(list: &str, elem: &str, sum: &str) -> String {
    format!(
        "pub fn main() with Stdio {{\n  let xs = {list}\n  print(xs.len())\n  print(xs.fold(0, fn(a: Int, x: {elem}) -> Int {{ a + {sum} }}))\n}}\n"
    )
}

const N: usize = 10_000;

#[test]
fn ten_thousand_ints() {
    let src = program(&list(N, |i| i.to_string()), "Int", "x");
    let sum = N * (N - 1) / 2;
    assert_eq!(printed(&src), [N.to_string(), sum.to_string()]);
}

#[test]
fn ten_thousand_strings() {
    let src = program(&list(N, |i| format!("\"s{i}\"")), "String", "x.len()");
    let chars: usize = (0..N).map(|i| 1 + i.to_string().len()).sum();
    assert_eq!(printed(&src), [N.to_string(), chars.to_string()]);
}

#[test]
fn ten_thousand_nested_lists() {
    let inner = |i: usize| format!("[{i}, {}, -{i}]", i + 1);
    let src = program(
        &list(N, inner),
        "Array[Int]",
        "x.fold(0, fn(b: Int, y: Int) -> Int { b + y })",
    );
    assert_eq!(
        printed(&src),
        [N.to_string(), (N * (N + 1) / 2).to_string()]
    );
}

/// Elements that do more than make a value run in order, first to last,
/// and are written to their places in that order.
#[test]
fn elements_run_in_order() {
    let src = format!(
        "fn say(n: Int) -> Int with Stdio {{\n  print(n)\n  n\n}}\n\npub fn main() with Stdio {{\n  var v = 7\n  let xs = {}\n  print(xs.fold(0, fn(a: Int, x: Int) -> Int {{ a * 10 + x }}))\n}}\n",
        "[say(1), v, { v = 2; 3 }, v, 4, say(5)]"
    );
    assert_eq!(printed(&src), ["1", "5", "173245"]);
    // Strings, which are counted references, and units, which have no value.
    let src = "fn say(s: String) -> String with Stdio {\n  print(s)\n  s\n}\n\npub fn main() with Stdio {\n  let s = \"b\"\n  let xs = [say(\"a\"), s, \"c\", say(s + \"d\"), s]\n  print(xs.join(\",\"))\n  let units = [print(\"x\"), (), print(\"y\")]\n  print(units.len())\n}\n";
    assert_eq!(printed(src), ["a", "bd", "a,b,c,bd,b", "x", "y", "3"]);
}

/// 10,000 calls in a list run in order.
#[test]
fn ten_thousand_calls() {
    let src = format!(
        "fn id(x: Int) -> Int = x\n\n{}",
        program(&list(N, |i| format!("id({i})")), "Int", "x")
    );
    let sum = N * (N - 1) / 2;
    assert_eq!(printed(&src), [N.to_string(), sum.to_string()]);
}

/// A long template, `"${0},${1},..."`, and `.to_array()` of a long list.
#[test]
fn long_templates_and_arrays() {
    let holes: String = (0..N).map(|i| format!("${{{i}}},")).collect();
    let text: String = (0..N).map(|i| format!("{i},")).collect();
    let src = format!(
        "pub fn main() with Stdio {{\n  let s = \"{holes}\"\n  print(s.len())\n  let a = {}\n  print(a.len())\n  print(a.at(9999))\n}}\n",
        list(N, |i| i.to_string())
    );
    assert_eq!(
        printed(&src),
        [text.len().to_string(), N.to_string(), "9999".to_string()]
    );
}

/// In this test's own thread, with the stack Rust gives it: the compiler
/// runs on a stack of its own (`ayu::on_compiler_stack`).
#[test]
fn sixty_four_elements_in_a_test_thread() {
    let src = program(&list(64, |i| i.to_string()), "Int", "x");
    assert_eq!(printed(&src), ["64", "2016"]);
}

/// The parser keeps a long list flat: it reads one on a small stack, and
/// so does every stage after it, which walk what it makes. (Small for
/// 100,000 elements: a debug build on x86-64 takes about 250 KiB to parse
/// any program, a list of ten as much as this one, so 1 MiB leaves room for
/// that and none for a frame per element.)
#[test]
fn a_long_list_parses_on_a_small_stack() {
    let src = program(&list(100_000, |i| i.to_string()), "Int", "x");
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(move || {
            let tokens = ayu::lexer::lex(&src).unwrap();
            ayu::parser::parse(tokens, &src).unwrap();
        })
        .unwrap()
        .join()
        .unwrap();
}

/// An element nested too deeply is still an error, however long the list.
#[test]
fn a_tall_element_is_still_an_error() {
    let tall = format!("x{}", " + 1".repeat(256));
    let src = format!(
        "fn f(x: Int) -> Int = {}.len()\n",
        list(1000, |i| if i == 500 { tall.clone() } else { "x".into() })
    );
    let err = ayu::compile(&src).unwrap_err().to_string();
    assert!(err.contains("expression nested too deeply"), "{err}");
}

/// The formatter lays a long list out, and the result is the same program,
/// formatted already.
#[test]
fn a_long_list_formats() {
    let src = program(&list(N, |i| i.to_string()), "Int", "x");
    let once = ayu::fmt::format(&src).unwrap();
    assert_eq!(ayu::fmt::format(&once).unwrap(), once);
    let sum = N * (N - 1) / 2;
    assert_eq!(printed(&once), [N.to_string(), sum.to_string()]);
}

/// The shortest of a few compiles of `src` to a module.
fn compile_time_once(src: &str) -> Duration {
    let start = Instant::now();
    ayu::compile(src).unwrap();
    start.elapsed()
}

/// Compiling a list 8 times as long takes about 8 times as long; quadratic
/// would be 64. The bound leaves room for a busy machine. The three
/// programs are compiled in turn, round after round, and each keeps its
/// fastest time: a busy stretch of a CI runner then slows all three, not
/// only the one compiled during it. (Measured one after another, the
/// prelude-only program once took longest, leaving 4 ms for 16,000
/// elements and a ratio of 96.)
#[test]
fn compile_time_is_linear_in_the_length() {
    let src = |n| program(&list(n, |i| i.to_string()), "Int", "x");
    let programs = [src(1), src(16_000), src(128_000)];
    let mut best = [Duration::MAX; 3];
    for _ in 0..7 {
        for (p, best) in programs.iter().zip(&mut best) {
            *best = (*best).min(compile_time_once(p));
        }
    }
    // The prelude's part is the same at either length: take it out.
    let [base, short, long] = best;
    let a = short.saturating_sub(base);
    let b = long.saturating_sub(base);
    let ratio = b.as_secs_f64() / a.as_secs_f64().max(1e-4);
    assert!(
        ratio < 24.0,
        "base {base:?}, 16000: {a:?}, 128000: {b:?}, ratio {ratio:.1}"
    );
}
