//! `assert_scales` (SPEC §12.2): the work of a call, counted in
//! instructions, grows with its input no faster than declared.

use ayu::runtime::{TestOptions, TestResult, run_tests, run_tests_with};
use std::path::Path;

fn tests_of(path: &str) -> Vec<TestResult> {
    let mut files = Vec::new();
    let typed = ayu::check_path(Path::new(path), ayu::Mode::Test, &mut files)
        .unwrap_or_else(|e| panic!("{}", ayu::package::describe(&files, &e)));
    run_tests(&ayu::generate_tests(&typed), "")
}

fn run(src: &str) -> Vec<TestResult> {
    run_tests(&ayu::compile_tests(src).expect("compiles"), "")
}

fn failure(r: &TestResult) -> &str {
    r.failure.as_deref().unwrap_or("")
}

/// The standard packages' readers grow linearly with their input.
#[test]
fn the_standard_packages_scale() {
    let results = tests_of("tests/data/scales/std.ayu");
    assert_eq!(results.len(), 36);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {}", r.name, failure(r));
    }
}

/// A field read out of a struct that is not read again moves out of it, so
/// adding to it in a loop is linear: the shape of std/db's `written` before
/// #269, and the same in three lines. And an array passed beside a field
/// stays unshared, so changing it after is linear (std/json's `object`).
/// And a part a `match` binds only to look at holds no reference, so the
/// value can be updated in place after.
#[test]
fn fields_that_move_out_scale() {
    let results = tests_of("tests/data/scales/fields.ayu");
    assert_eq!(results.len(), 4);
    for r in &results {
        assert!(r.failure.is_none(), "{}: {}", r.name, failure(r));
    }
}

/// The same tests on the packages as they were before they were made
/// linear (std/toml before #246, std/yaml before #248, std/db before
/// #232): each fails, and fails the same way every time.
#[test]
fn the_old_quadratic_packages_fail() {
    let first = tests_of("tests/data/scales/old_std.ayu");
    assert_eq!(first.len(), 4);
    for r in &first {
        let why = failure(r);
        assert!(
            why.starts_with(&format!(
                "assert_scales failed in test \"{}\": grows faster than linear: 100 -> ",
                r.name
            )),
            "{}: {why}",
            r.name
        );
    }
    // Counting is deterministic: the numbers are the same in every run.
    let again = tests_of("tests/data/scales/old_std.ayu");
    let messages = |rs: &[TestResult]| rs.iter().map(|r| r.failure.clone()).collect::<Vec<_>>();
    assert_eq!(messages(&first), messages(&again));
}

const LISTS: &str = r#"
fn build(n: Int) -> List[Int] {
  var xs: List[Int] = Nil
  var i = 0
  while i < n {
    xs = Cons(i, xs)
    i = i + 1
  }
  xs
}

// `get(i)` walks the list from its start: n squared in all.
fn slow_sum(xs: List[Int]) -> Int {
  var total = 0
  var i = 0
  let n = xs.len()
  while i < n {
    total = total + xs.get(i).unwrap_or(0)
    i = i + 1
  }
  total
}

fn sum(xs: List[Int]) -> Int = xs.fold(0, fn(a: Int, x: Int) -> Int { a + x })

fn map_of(n: Int) -> Map[Int, Int] {
  var m: Map[Int, Int] = Map.new()
  var i = 0
  while i < n {
    m = m.insert(i, i)
    i = i + 1
  }
  m
}

test "sum is linear" {
  assert_scales(GrowsLinear, from: 1000, make: build, run: sum)
}

test "slow sum is quadratic" {
  assert_scales(GrowsQuadratic, from: 100, make: build, run: slow_sum)
}

test "slow sum is not linear" {
  assert_scales(GrowsLinear, from: 100, make: build, run: slow_sum)
}

test "len is not constant" {
  assert_scales(GrowsConstant, from: 100, make: build, run: fn(xs: List[Int]) -> Int { xs.len() })
}

test "a lookup is logarithmic" {
  assert_scales(GrowsLog, from: 1000, make: map_of, run: fn(m: Map[Int, Int]) -> Option[Int] { m.get(7) })
}

test "a sum is not logarithmic" {
  assert_scales(GrowsLog, from: 1000, make: build, run: sum)
}

test "a map of n keys is n log n" {
  assert_scales(GrowsNLogN, from: 1000, make: fn(n: Int) -> Int { n }, run: map_of)
}

test "the input is made outside the count" {
  // Making a map of n keys takes n log n; finding one in it does not.
  assert_scales(GrowsConstant, from: 1000, make: map_of, run: fn(m: Map[Int, Int]) -> Bool { m.is_empty() })
}
"#;

#[test]
fn growth_classes() {
    let results = run(LISTS);
    let by_name = |n: &str| results.iter().find(|r| r.name == n).expect(n);
    for pass in [
        "sum is linear",
        "slow sum is quadratic",
        "a lookup is logarithmic",
        "a map of n keys is n log n",
        "the input is made outside the count",
    ] {
        let r = by_name(pass);
        assert!(r.failure.is_none(), "{pass}: {}", failure(r));
    }
    for (fail, class) in [
        ("slow sum is not linear", "linear"),
        ("len is not constant", "constant"),
        ("a sum is not logarithmic", "logarithmic"),
    ] {
        let why = failure(by_name(fail));
        assert!(
            why.starts_with(&format!(
                "assert_scales failed in test \"{fail}\": grows faster than {class}: "
            )),
            "{fail}: {why}"
        );
        // Work that grows much faster is stopped once it is past the limit.
        assert!(why.contains("(stopped there"), "{fail}: {why}");
    }
}

/// Ten runs give the same counts: they are instructions, not time.
#[test]
fn counts_are_the_same_every_run() {
    let src = LISTS.replace("GrowsLinear, from: 1000", "GrowsConstant, from: 1000");
    let wasm = ayu::compile_tests(&src).expect("compiles");
    let first = run_tests(&wasm, "sum is linear");
    assert!(
        failure(&first[0]).contains("1,000 -> "),
        "{}",
        failure(&first[0])
    );
    for _ in 0..9 {
        assert_eq!(
            run_tests(&wasm, "sum is linear")[0].failure,
            first[0].failure
        );
    }
}

/// Under `--explore` and `--systematic`, the first schedule measures and the
/// others do not run `make` or `run` again.
#[test]
fn measured_on_the_first_schedule_only() {
    let src = r#"
fn work(n: Int) -> Int {
  var t = 0
  var i = 0
  while i < n {
    t = t + i
    i = i + 1
  }
  t
}

test "with a task" with Spawn, Stdio {
  let h = spawn work(10)
  assert_scales(GrowsLinear, from: 100, make: fn(n: Int) -> Int {
    print("made")
    n
  }, run: work)
  assert_eq(h.join().unwrap_or(0), 45)
}
"#;
    let wasm = ayu::compile_tests(src).expect("compiles");
    let made = |r: &TestResult| r.output.iter().filter(|v| **v == "made").count();
    let once = run_tests(&wasm, "");
    assert!(once[0].failure.is_none(), "{}", failure(&once[0]));
    assert_eq!(made(&once[0]), 3);
    for options in [
        TestOptions {
            explore: 4,
            ..TestOptions::default()
        },
        TestOptions {
            preemptions: Some(1),
            ..TestOptions::default()
        },
    ] {
        let r = &run_tests_with(&wasm, "", options)[0];
        assert!(r.failure.is_none(), "{}", failure(r));
        assert!(r.schedules > 1);
        // The output is the last schedule's.
        assert_eq!(made(r), 0);
    }
}

/// `assert_scales` needs no capability, and counts only under `ayu test`.
#[test]
fn counted_only_under_test() {
    let src = r#"
fn twice(n: Int) -> Int = n * 2

pub fn main() -> Int {
  assert_scales(GrowsConstant, from: 10, make: fn(n: Int) -> Int { n }, run: twice)
  1
}
"#;
    let wasm = ayu::compile(src).expect("compiles without a capability");
    let e = ayu::runtime::run(&wasm, "main", &[], false).expect_err("not counted");
    assert!(
        e.to_string().contains(
            "assert_scales counts the instructions a call runs, which only `ayu test` does"
        ),
        "{e}"
    );
    // A module that does not use it has no `ayu:scale` import.
    let plain = ayu::compile("pub fn main() -> Int { 1 }").unwrap();
    assert!(!ayu::runtime::imports_module(&plain, "ayu:scale"));
    assert!(ayu::runtime::imports_module(&wasm, "ayu:scale"));
}

#[test]
fn from_must_be_positive() {
    let results = run(
        "test \"t\" { assert_scales(GrowsLinear, from: 0, make: fn(n: Int) -> Int { n }, run: fn(n: Int) -> Int { n }) }",
    );
    assert!(
        failure(&results[0]).contains("`from:` is 0; it must be at least 1"),
        "{}",
        failure(&results[0])
    );
}

const LOOPS: &str = r#"
fn spin() -> Int {
  var i = 0
  while true {
    i = (i + 1) % 1000
  }
  i
}

test "loops forever" {
  assert_eq(spin(), 1)
}

test "after it" {
  assert_eq(1 + 1, 2)
}
"#;

/// A test that loops forever is stopped after `--max-work` instructions,
/// fails saying so, and the tests after it run.
#[test]
fn a_test_that_loops_forever_is_stopped() {
    let wasm = ayu::compile_tests(LOOPS).expect("compiles");
    let options = TestOptions {
        max_work: 50_000_000,
        ..TestOptions::default()
    };
    let results = run_tests_with(&wasm, "", options);
    assert_eq!(
        failure(&results[0]),
        "the test did more than 50,000,000 instructions of work, and was stopped: it may loop forever (raise the limit with `ayu test --max-work N`)"
    );
    assert!(results[1].failure.is_none(), "{}", failure(&results[1]));
    // `--json` says how much work a test did, to choose a limit by.
    assert!(results[1].work.is_some_and(|w| w > 0));
    assert!(results[1].to_json().contains(",\"work\":"));
}

/// The same in a task, under the deterministic scheduler.
#[test]
fn a_task_that_loops_forever_is_stopped() {
    let src = LOOPS.replace(
        "test \"after it\"",
        "test \"in a task\" with Spawn {\n  let t = spawn spin()\n  assert_eq(t.join().unwrap_or(0), 1)\n}\n\ntest \"after it\"",
    );
    let wasm = ayu::compile_tests(&src).expect("compiles");
    let options = TestOptions {
        max_work: 50_000_000,
        ..TestOptions::default()
    };
    let results = run_tests_with(&wasm, "in a task", options);
    assert!(
        failure(&results[0]).contains("the task did more than 50,000,000 instructions of work"),
        "{}",
        failure(&results[0])
    );
}
