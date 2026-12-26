// `ayu test`: tests, assertions, and what they report.
mod common;
use common::*;

#[test]
fn example_tests_pass() {
    for name in ["fib", "contracts"] {
        let results = tests(&example(name));
        assert!(!results.is_empty(), "{name} has tests");
        assert!(results.iter().all(|r| r.failure.is_none()), "{results:?}");
    }
}

#[test]
fn tests_are_left_out_of_normal_builds() {
    let src = "pub fn one() -> Int = 1\ntest \"one\" { assert_eq(one(), 1) }";
    assert!(test_names(&wasm(src)).is_empty());
    let wasm = common::tests_wasm(src);
    assert_eq!(test_names(&wasm), ["one"]);
    // `test` starts an item, so it is no name (SPEC §3).
    let err = ayu::compile("pub fn test(x: Int) -> Int = x").unwrap_err();
    assert!(err.to_string().contains("'test', a reserved word"), "{err}");
}

#[test]
fn assertion_failures_explain_themselves() {
    let src = "
fn add(a: Int, b: Int) -> Int = a + b + 1
fn even(n: Int) -> Bool = n % 2 == 0
test \"add\" { assert_eq(add(2, 2), 4) }
test \"even\" { assert_eq(even(3), true) }
test \"plain\" { assert(add(1, 1) == 2) }
test \"passes\" { assert(even(2)) }";
    assert_eq!(
        failures(src),
        [
            (
                "add".to_string(),
                "assertion failed at 4:14 in test \"add\": left = 5, right = 4".to_string()
            ),
            (
                "even".to_string(),
                "assertion failed at 5:15 in test \"even\": left = false, right = true".to_string()
            ),
            (
                "plain".to_string(),
                "assertion failed at 6:16 in test \"plain\"".to_string()
            ),
        ]
    );
}

#[test]
fn each_side_of_assert_eq_is_evaluated_once() {
    let src = "
fn show(x: Int) -> Int with Stdio { print(x); x }
test \"once\" with Stdio { assert_eq(show(1), show(2)) }";
    let results = tests(src);
    assert_eq!(results[0].output, [1, 2]);
    assert!(
        results[0]
            .failure
            .as_ref()
            .unwrap()
            .contains("left = 1, right = 2")
    );
}

#[test]
fn tests_report_contracts_holes_and_traps() {
    let src = "
fn pos(n: Int where n > 0) -> Int = n
test \"contract\" { let _ = pos(0) }
test \"hole\" { let x: Int = ?todo; assert(x > 0) }
test \"trap\" { let _ = 1 / 0 }";
    let f = failures(src);
    assert!(
        f[0].1
            .contains("precondition failed at 2:15: 'pos' requires n > 0"),
        "{f:?}"
    );
    assert!(
        f[1].1.contains("unfinished hole ?todo in test \"hole\""),
        "{f:?}"
    );
    assert_eq!(f[2].1, "division by zero at 5:25 in test \"trap\"", "{f:?}");
}

#[test]
fn tests_run_in_fresh_instances_and_keep_output() {
    let src = "
fn show(x: Int) with Stdio { print(x) }
test \"a\" with Stdio { show(1); assert(false) }
test \"b\" with Stdio { show(2) }";
    let results = tests(src);
    assert_eq!(results[0].output, [1]);
    assert_eq!(results[1].output, [2]);
    assert!(results[1].failure.is_none());
    let line = results[0].to_json();
    assert!(
        line.starts_with(r#"{"test":"a","result":"fail","#),
        "{line}"
    );
    assert!(line.contains(r#""output":[1]"#), "{line}");
}

#[test]
fn test_errors() {
    let err = check_err("test \"x\" { 1 }");
    assert!(
        err.contains("a test block must not produce a value"),
        "{err}"
    );
    let err = check_err("test \"x\" { }\ntest \"x\" { }");
    assert!(
        err.contains("there is already a test named \"x\" (line 1)"),
        "{err}"
    );
    let err = check_err("fn f() with Stdio { print(1) }\ntest \"x\" { f() }");
    assert!(err.contains("which 'test \"x\"' does not declare"), "{err}");
    assert!(
        compile_err("fn f() -> Int { assert_eq(Nil, Nil); 1 }\nenum L { Nil }")
            .contains("assert_eq needs type L to implement trait 'Eq'")
    );
    assert!(compile_err("fn assert(x: Bool) { }").contains("builtin"));
    assert!(
        compile_err("fn f(x: Int) -> Int requires assert(x > 0) = x")
            .contains("not allowed in contracts")
    );
}

#[test]
fn assert_eq_shows_strings() {
    let wasm = ayu::compile_tests(r#"test "s" { assert_eq("a" + "b", "a${1 + 1}") }"#).unwrap();
    let r = run_tests(&wasm, "");
    assert_eq!(
        r[0].failure.as_deref(),
        Some(r#"assertion failed at 1:12 in test "s": left = "ab", right = "a2""#)
    );
}

#[test]
fn assert_eq_compares_by_eq_and_shows_by_show() {
    let dir = std::env::temp_dir().join(format!("ayu-assert-eq-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.ayu");
    std::fs::write(
        &file,
        r#"
struct P { x: Int }
impl Eq for P { fn eq(self, o: P) -> Bool = self.x == o.x }
test "same" { assert_eq([Some(1)].to_list(), [Some(1)].to_list()) }
test "lists" { assert_eq([1, 2].to_list(), [1, 3].to_list()) }
test "unshown" { assert_eq(P { x: 1 }, P { x: 2 }) }
"#,
    )
    .unwrap();
    let (ok, out, _) = ayu_cli(&["test", file.to_str().unwrap()]);
    assert!(!ok);
    assert!(out.contains("ok    same"), "{out}");
    assert!(out.contains("left = [1, 2], right = [1, 3]"), "{out}");
    assert!(
        out.contains("the two sides differ (implement Show for their type to see them)"),
        "{out}"
    );
    assert!(
        compile_err("struct Q { x: Int }\nfn f() { assert_eq(Q { x: 1 }, Q { x: 1 }) }")
            .contains("assert_eq needs type Q to implement trait 'Eq'")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `random_bytes` and `secure_bytes` give as many bytes as asked; under
/// `ayu test` the seed fixes them, the same with threads and without
/// (SPEC §8.5); and only the prelude calls `secure_bits`.
#[test]
fn random_bytes_come_from_the_seed_in_tests() {
    let dir = std::env::temp_dir().join(format!("ayu-random-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("r_test.ayu");
    std::fs::write(
        &file,
        r#"
fn draw() -> Bytes with Random = random_bytes(4)
test "alone" with Random {
  assert_eq(random_bytes(4), Bytes.new())
}
test "in a thread" with Random, Spawn {
  let h = spawn draw()
  assert_eq(h.join(), Ok(Bytes.new()))
}
"#,
    )
    .unwrap();
    let drawn = |seed: &str| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(["test", "--seed", seed, file.to_str().unwrap()])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string()
            + &String::from_utf8_lossy(&out.stderr);
        text.lines()
            .filter_map(|l| {
                l.split_once("left = ")
                    .map(|(_, r)| r.split(", right").next().unwrap().to_string())
            })
            .collect::<Vec<_>>()
    };
    let one = drawn("1");
    assert_eq!(one.len(), 2, "{one:?}");
    assert_eq!(format!("Ok({})", one[0]), one[1]);
    assert_eq!(drawn("1"), one);
    assert_ne!(drawn("2"), one);

    let main = dir.join("main.ayu");
    std::fs::write(
        &main,
        "pub fn main() with Stdio, Random {\n  print(\"${random_bytes(20).len()} ${secure_bytes(9).expose().len()} ${random_bytes(0).len()}\")\n}\n",
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", main.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "20 9 0\n");

    let bad = dir.join("bad.ayu");
    std::fs::write(&bad, "pub fn main() -> Int with Random = secure_bits()\n").unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["check", bad.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("'secure_bits' is the prelude's; call secure_bytes(n)"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// `Time.now_unique()` never repeats nor goes back, from any task: the
/// readings of tasks that read it at once are all different, and each
/// task's go up (SPEC §6.1). Under `ayu test` it follows the virtual clock,
/// so a test's readings are the same every run.
#[test]
fn unique_times_never_repeat() {
    let src = r#"
fn readings(n: Int) -> Array[Int] with Clock {
  var out: Array[Int] = []
  var i = 0
  while i < n {
    out = out.push(Time.now_unique().as_unix_ns())
    i = i + 1
  }
  out
}

pub fn main() with Stdio, Clock, Spawn {
  let a = spawn readings(2000)
  let b = spawn readings(2000)
  let mine = readings(2000)
  let all = match (a.join(), b.join()) {
    (Ok(x), Ok(y)) => [mine, x, y]
    _ => []
  }
  let total = all.fold(0, fn(n, xs) { n + xs.len() })
  let seen: Map[Int, Bool] = all.fold(Map.new(), fn(m, xs) { xs.fold(m, fn(m2, x) { m2.insert(x, true) }) })
  var up = true
  var i = 1
  while i < mine.len() {
    if mine.get(i).unwrap_or(0) <= mine.get(i - 1).unwrap_or(0) { up = false }
    i = i + 1
  }
  print("${total} ${seen.len()} ${up}")
}
"#;
    let dir = std::env::temp_dir().join(format!("ayu-unique-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let main = dir.join("main.ayu");
    std::fs::write(&main, src).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", main.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "6000 6000 true\n",
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let test = dir.join("u_test.ayu");
    std::fs::write(
        &test,
        "test \"unique\" with Clock {\n  let a = Time.now_unique().as_unix_ns()\n  let b = Time.now_unique().as_unix_ns()\n  assert_eq((a, b - a), (0, 0))\n}\n",
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["test", test.to_str().unwrap()])
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(text.contains("left = (1767225600000000000, 1)"), "{text}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn mock_takes_only_what_a_test_may_replace() {
    let head = "
fn send(n: Int) -> Int with Stdio { n }
fn send_more(n: Int) -> Int with Stdio, Fs { n }
fn pure(n: Int) -> Int { n }
fn same[T](x: T) -> T with Stdio { x }
";
    let err = |body: &str| {
        check_err(&format!(
            "{head}test \"t\" with Stdio, Test {{\n  {body}\n}}"
        ))
    };
    for (body, says) in [
        ("mock(pure, fn(n) { 1 })", "'pure' needs no capability"),
        ("mock(same, fn(n) { 1 })", "'same' is generic"),
        ("let f = send\n  mock(f, fn(n) { 1 })", "'f' is a variable"),
        (
            "mock(print, fn(n) { () })",
            "'print' is built into the language",
        ),
        (
            "mock(read_file, fn(p) { Ok(\"\") })",
            "'read_file' is the standard library's",
        ),
        ("mock(send, fn(n) { \"x\" })", "expected Int, found String"),
        (
            "mock(send, fn(n) { send_more(n) })",
            "which 'send' does not have",
        ),
        ("mock(send)", "mock takes the function to replace"),
        (
            "mock(nothing, fn(n) { 1 })",
            "mock's first argument names the function",
        ),
    ] {
        let e = err(body);
        assert!(e.contains(says), "{body}: {e}");
    }
    let e = check_err(&format!(
        "{head}test \"t\" with Stdio {{ mock(send, fn(n) {{ 1 }}) }}"
    ));
    assert!(
        e.contains("calling 'mock' needs the capability Test"),
        "{e}"
    );
}

/// A production build leaves the tests out, and with them every `mock`:
/// the program is built as it is without them, to the byte.
#[test]
fn mocks_leave_production_builds_as_they_are() {
    let program = "
fn send(n: Int) -> Int with Stdio { n }
pub fn main() with Stdio { print(send(1)) }
";
    let tested = format!(
        "{program}test \"t\" with Stdio, Test {{\n  mock(send, fn(n) {{ 2 }})\n  assert_eq(send(1), 2)\n}}\n"
    );
    assert_eq!(wasm(&tested), wasm(program));
    assert_eq!(failures(&tested), []);
}

/// What the compiler proves of a function's body is of the body that runs:
/// a replacement outside the range of what the real function returns still
/// has its overflow and its index checked, and still keeps the function's
/// contract.
#[test]
fn mocks_keep_the_checks_of_what_they_replace() {
    let src = "
fn digit(n: Int) -> Int with Stdio = n % 10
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
test \"range\" with Stdio, Test {
  mock(digit, fn(n) { 1000 })
  let _ = scaled(1)
}
test \"index\" with Stdio, Test {
  mock(place, fn(n) { 1000 })
  let _ = pick(1)
}
test \"contract\" with Stdio, Test {
  mock(count, fn(n) { 0 - 1 })
  let _ = count(5)
}";
    let f = failures(src);
    assert!(f[0].1.contains("integer overflow in `*`"), "{f:?}");
    assert!(f[1].1.contains("'at' requires 0 <= index < len()"), "{f:?}");
    assert!(f[2].1.contains("'count' ensures result >= 0"), "{f:?}");
    // The real `place` is in 0..9, so a build without the mock leaves the
    // index's check out: the test above stands for a check that was elided.
    let real = src.split("test ").next().unwrap().to_string()
        + "pub fn main() with Stdio { print(pick(7)) }\n";
    let unbounded = real.replace("if n < 0 { 0 } else { n % 10 }", "n");
    assert!(wasm(&real).len() < wasm(&unbounded).len());
}
