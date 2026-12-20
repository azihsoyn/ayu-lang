//! `bench` blocks and `ayu bench` (SPEC §12.11).

use ayu::runtime::{BenchOptions, BenchResult, bench_names, run_benches};
use std::time::Duration;

const PROGRAM: &str = r#"
fn build(n: Int) -> List[Int] {
  var xs: List[Int] = Nil
  var i = 0
  while i < n {
    xs = Cons(i, xs)
    i = i + 1
  }
  xs
}

fn sum(xs: List[Int]) -> Int {
  match xs {
    Nil => 0,
    Cons(x, rest) => x + sum(rest),
  }
}

bench "build" {
  measure { build(100) }
}

bench "sum" {
  let xs = build(10000)
  measure { sum(xs) }
}

bench "add" {
  let a = 3
  measure { a + 4 }
}

bench "length" {
  let xs = build(100)
  measure { xs.len() }
}

test "sum" {
  assert_eq(sum(build(4)), 6)
}

fn main() -> Int { sum(build(3)) }
"#;

fn quick() -> BenchOptions {
    BenchOptions {
        time: Duration::from_millis(30),
        samples: 3,
        ..BenchOptions::default()
    }
}

fn measured(src: &str, before: Option<&[u8]>) -> Vec<BenchResult> {
    let wasm = ayu::compile_benches(src).expect("compiles");
    run_benches(&wasm, before, "", quick()).expect("runs")
}

fn error(src: &str) -> String {
    // As `ayu check` does: tests and benches are both checked.
    match ayu::check_mode(src, ayu::Mode::Test) {
        Ok(_) => panic!("accepted: {src}"),
        Err(e) => e.message,
    }
}

fn imports_bench(wasm: &[u8]) -> bool {
    wasmparser::Parser::new(0)
        .parse_all(wasm)
        .filter_map(Result::ok)
        .any(|p| match p {
            wasmparser::Payload::ImportSection(r) => {
                r.into_imports().flatten().any(|i| i.module == "ayu:bench")
            }
            _ => false,
        })
}

#[test]
fn a_bench_reports_one_run_of_what_it_measures() {
    let results = measured(PROGRAM, None);
    let names: Vec<&str> = results.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["build", "sum", "add", "length"]);
    let of = |name: &str| {
        let r = results.iter().find(|r| r.name == name).unwrap();
        *r.now.as_ref().expect("measured")
    };
    // A hundred cells for each run, however many runs there were.
    let build = of("build");
    assert!(build.rounds > 1, "{build:?}");
    assert_eq!(build.objects, 100.0);
    assert_eq!(build.bytes, 1600.0);
    // What comes before `measure` is not measured: the list of 10,000 that
    // `sum` walks is built outside it, and walking it allocates nothing.
    // (Where a timer has to be reset by hand, forgetting to is the usual
    // mistake.)
    let sum = of("sum");
    assert_eq!((sum.objects, sum.bytes), (0.0, 0.0));
    assert!(sum.ns > build.ns, "{sum:?} {build:?}");
    // The time is for one run, not for all of them.
    let add = of("add");
    assert!(add.rounds > 1000, "{add:?}");
    assert!(add.ns < 1000.0, "{add:?}");
}

/// A bench block is checked as a function body: labelled calls (SPEC §6)
/// work in it and in its `measure`, with the same errors.
#[test]
fn labelled_calls_work_in_a_bench() {
    let src = "fn clamp(x: Int, *, low: Int, high: Int) -> Int = if x < low { low } else if x > high { high } else { x }
bench \"clamp\" {
  let n = clamp(140, low: 0, high: 100)
  measure {
    let _ = clamp(n, low: 0, high: 50)
  }
}
";
    let results = measured(src, None);
    assert_eq!(results.len(), 1);
    assert!(results[0].now.is_ok(), "{results:?}");
    let e = error(&src.replace("clamp(n, low: 0, high: 50)", "clamp(n, 0, 50)"));
    assert!(e.starts_with("`low:` is required"), "{e}");
}

#[test]
fn benches_are_only_in_the_module_ayu_bench_builds() {
    let bench = ayu::compile_benches(PROGRAM).unwrap();
    assert_eq!(bench_names(&bench), ["build", "sum", "add", "length"]);
    assert!(imports_bench(&bench));
    // Its tests are not there, and a test build has no bench.
    assert!(ayu::runtime::test_names(&bench).is_empty());
    let tests = ayu::compile_tests(PROGRAM).unwrap();
    assert_eq!(ayu::runtime::test_names(&tests), ["sum"]);
    assert!(bench_names(&tests).is_empty());
    assert!(!imports_bench(&tests));
    // A build has neither, and counts nothing when it allocates.
    let build = ayu::compile(PROGRAM).unwrap();
    assert!(bench_names(&build).is_empty());
    assert!(!imports_bench(&build));
    let results = ayu::runtime::run_tests(&tests, "");
    assert!(results.iter().all(|r| r.failure.is_none()), "{results:?}");
}

#[test]
fn a_filter_chooses_benches_and_a_saved_module_is_measured_in_turn() {
    let wasm = ayu::compile_benches(PROGRAM).unwrap();
    let only = run_benches(&wasm, None, "bu", quick()).unwrap();
    assert_eq!(only.len(), 1);
    assert!(only[0].before.is_none());
    // The module before a change that adds a bench and makes `build` cheaper.
    let old = PROGRAM
        .replace("measure { build(100) }", "measure { build(200) }")
        .replace(
            "bench \"length\" {\n  let xs = build(100)\n  measure { xs.len() }\n}",
            "",
        );
    let old = ayu::compile_benches(&old).unwrap();
    let results = run_benches(&wasm, Some(&old), "", quick()).unwrap();
    let build = &results[0];
    let (now, before) = (
        build.now.as_ref().unwrap(),
        build.before.as_ref().unwrap().as_ref().unwrap(),
    );
    assert_eq!((before.objects, now.objects), (200.0, 100.0));
    // A bench the saved module does not have is measured alone.
    let length = results.iter().find(|r| r.name == "length").unwrap();
    assert!(length.before.is_none() && length.now.is_ok());
    let table = ayu::runtime::bench_report(&results, true, false);
    assert!(table.contains("200 -> 100"), "{table}");
    assert!(table.contains("not in the saved module"), "{table}");
}

#[test]
fn what_tasks_allocate_is_counted() {
    let src = r#"
fn build(n: Int) -> List[Int] {
  var xs: List[Int] = Nil
  var i = 0
  while i < n {
    xs = Cons(i, xs)
    i = i + 1
  }
  xs
}

fn length(n: Int) -> Int = build(n).len()

bench "two tasks" with Spawn {
  measure {
    let a = spawn length(100)
    let b = spawn length(100)
    let x = a.join()
    b.join()
  }
}
"#;
    let results = measured(src, None);
    let s = results[0].now.as_ref().expect("measured");
    // The two lists, and the tasks themselves.
    assert!(s.objects >= 200.0 && s.objects < 220.0, "{s:?}");
}

#[test]
fn a_bench_that_fails_says_so() {
    let src =
        "bench \"fails\" {\n  measure { assert(1 == 2) }\n}\nbench \"runs\" {\n  measure { 1 }\n}";
    let results = measured(src, None);
    let failure = results[0].now.as_ref().expect_err("fails");
    assert!(failure.contains("assert"), "{failure}");
    assert!(results[1].now.is_ok());
    let table = ayu::runtime::bench_report(&results, false, false);
    assert!(table.contains("failed:"), "{table}");
}

#[test]
fn measure_belongs_once_and_directly_in_a_bench() {
    assert!(error("fn f() -> Int {\n  measure { 1 }\n  2\n}").contains("belongs in a `bench"),);
    assert!(error("test \"t\" {\n  measure { 1 }\n}").contains("belongs in a `bench"));
    assert!(error("bench \"b\" {\n  let x = 1\n}").contains("needs a `measure"));
    assert!(
        error("bench \"b\" {\n  measure { 1 }\n  measure { 2 }\n}").contains("has one `measure`")
    );
    assert!(
        error(
            "bench \"b\" {\n  var i = 0\n  while i < 3 {\n    measure { 1 }\n    i = i + 1\n  }\n}"
        )
        .contains("directly in the bench block")
    );
    assert!(
        error("bench \"b\" {\n  let f = fn() { measure { 1 } }\n  f()\n}")
            .contains("directly in the bench block")
    );
    assert!(
        error("bench \"b\" {\n  measure { 1 }\n  2\n}")
            .contains("a bench block must not produce a value")
    );
    // A bench declares what it uses, as a test does.
    assert!(error("bench \"b\" {\n  measure { print(1) }\n}").contains("Stdio"));
    // Two benches by one name, but a test may share a bench's.
    assert!(
        error("bench \"b\" { measure {} }\nbench \"b\" { measure {} }")
            .contains("there is already a bench named \"b\"")
    );
    assert!(ayu::check_mode("bench \"b\" { measure {} }\ntest \"b\" {}", ayu::Mode::Test).is_ok());
    // `measure` is still a name where a block cannot start one.
    assert!(ayu::check("fn f(measure: Bool) -> Int { if measure { 1 } else { 2 } }").is_ok());
}

/// `Array.get` returns its `Option` without a cell, as any function returning
/// one does: its `ensures` is the prelude's, trusted and not compiled, so it
/// does not keep the cell (std/gzip's crc32 made one for each byte).
#[test]
fn a_match_on_get_allocates_nothing() {
    let results = measured(
        r#"
fn total(t: Array[Int], n: Int) -> Int {
  var s = 0
  var i = 0
  while i < n {
    s = s + match t.get(i % 300) {
      Some(e) => e
      None => 1
    }
    i = i + 1
  }
  s
}

bench "get" {
  let t = Array.filled(256, 3)
  measure { total(t, 1000) }
}
"#,
        None,
    );
    let r = results[0].now.as_ref().expect("measured");
    assert_eq!((r.objects, r.bytes), (0.0, 0.0), "{r:?}");
}

/// The instructions a round runs are counted, the same on every run: unlike
/// the time, they do not change with how busy the machine is.
#[test]
fn the_instructions_of_a_round_are_counted_the_same_each_time() {
    let wasm = ayu::compile_benches(PROGRAM).unwrap();
    let count = |src: &[u8]| -> Vec<f64> {
        run_benches(src, None, "", quick())
            .unwrap()
            .iter()
            .map(|r| r.now.as_ref().unwrap().instructions.expect("counted"))
            .collect()
    };
    let first = count(&wasm);
    assert_eq!(first, count(&wasm));
    let [build, sum, add, _] = first[..] else {
        panic!("{first:?}")
    };
    // `sum` walks the 10,000 cells built before its `measure`, which are
    // not counted; `build` makes 100.
    assert!(sum > 20.0 * build, "{first:?}");
    assert!(add < build, "{first:?}");
    // Building twice the cells runs about twice the instructions. (A page is
    // taken whole, so this is of enough cells to fill several.)
    let building = |n: u32| {
        let measured = format!("measure {{ build({n}) }}");
        ayu::compile_benches(&PROGRAM.replace("measure { build(100) }", &measured)).unwrap()
    };
    let results = run_benches(&building(1000), Some(&building(2000)), "build", quick()).unwrap();
    let (now, before) = (
        results[0].now.as_ref().unwrap(),
        results[0].before.as_ref().unwrap().as_ref().unwrap(),
    );
    let ratio = before.instructions.unwrap() / now.instructions.unwrap();
    assert!((1.8..2.2).contains(&ratio), "{before:?} {now:?}");
    let table = ayu::runtime::bench_report(&results, true, false);
    assert!(table.contains(" -> "), "{table}");
    assert!(results[0].to_json().contains("\"instructions\":"));
}
