//! `ayu check --verify`: contracts proved, refuted with a counterexample, or
//! left unchecked. These tests need the `z3` command; without it they pass
//! without checking anything.
//!
//! Most cases are programs in `tests/verify/`, each with the verifier's
//! report in a `.goals` file next to it (see [`snapshots`]).

use ayu::verify::{Goal, Outcome, verify};

fn has_z3() -> bool {
    std::process::Command::new("z3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// What `ayu check --verify` prints for a program: each goal and what
/// became of it, but for the proofs that arithmetic does not overflow, which
/// are only counted. A goal in a standard package is named by its function
/// (which `describe` gives) and not by its line, so that an edit to the
/// package moves no other function's goals.
fn report(src: &str) -> String {
    let prog = ayu::check(src).unwrap_or_else(|e| panic!("{e}"));
    let goals: Vec<Goal> = verify(&prog).unwrap();
    let mut out = String::new();
    let mut overflow = 0;
    for g in goals {
        if g.overflow && g.outcome == Outcome::Proved {
            overflow += 1;
            continue;
        }
        if g.func.starts_with("std/") {
            out += &format!("{}\n", g.describe());
        } else {
            out += &format!("{}:{}: {}\n", g.span.line, g.span.col, g.describe());
        }
    }
    if overflow > 0 {
        out += &format!("proved: {overflow} operation(s) do not overflow\n");
    }
    out
}

/// Whether a line of a `.goals` file matches one of the report. A line
/// that ends `when ...` matches any counterexample: where the solver
/// may pick a different one (its version decides), the file says only that
/// the goal fails.
fn matches(want: &str, got: &str) -> bool {
    match want.strip_suffix(" ...") {
        Some(prefix) if prefix.ends_with(" when") => got.starts_with(prefix),
        _ => want == got,
    }
}

/// Each program in `tests/verify/` and what the verifier finds in it,
/// against the `.goals` file next to it. `AYU_BLESS=1` writes the files
/// instead (keeping the lines that say `e.g. when ...` where they still
/// match): review their diff, as a change to what is proved.
#[test]
fn snapshots() {
    if !has_z3() {
        eprintln!("z3 is not installed; skipping");
        return;
    }
    let bless = std::env::var_os("AYU_BLESS").is_some();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/verify");
    let mut programs: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "ayu"))
        .collect();
    programs.sort();
    assert!(!programs.is_empty());
    let mut failed = Vec::new();
    for program in &programs {
        let src = std::fs::read_to_string(program).unwrap();
        let got = report(&src);
        let path = program.with_extension("goals");
        let want = std::fs::read_to_string(&path).unwrap_or_default();
        let (got, want): (Vec<&str>, Vec<&str>) = (got.lines().collect(), want.lines().collect());
        if bless {
            let kept: Vec<&str> = got
                .iter()
                .map(|g| {
                    *want
                        .iter()
                        .find(|w| w.ends_with(" ...") && matches(w, g))
                        .unwrap_or(g)
                })
                .collect();
            std::fs::write(&path, kept.join("\n") + "\n").unwrap();
            continue;
        }
        let same = got.len() == want.len() && got.iter().zip(&want).all(|(g, w)| matches(w, g));
        if !same {
            let name = program.file_name().unwrap().to_string_lossy();
            let mut diff = format!("{name}:\n");
            for w in want.iter().filter(|w| !got.iter().any(|g| matches(w, g))) {
                diff += &format!("  - {w}\n");
            }
            for g in got.iter().filter(|g| !want.iter().any(|w| matches(w, g))) {
                diff += &format!("  + {g}\n");
            }
            failed.push(diff);
        }
    }
    assert!(
        failed.is_empty(),
        "the verifier's findings changed (AYU_BLESS=1 writes them):\n{}",
        failed.join("")
    );
}

#[test]
fn goal_parts() {
    let goal = |what: &str| Goal {
        func: "f".into(),
        what: what.into(),
        overflow: false,
        site: None,
        span: Default::default(),
        outcome: Outcome::Proved,
        guessed: false,
    };
    assert_eq!(
        goal("ensures result >= 0").parts(),
        ("ensures", None, "result >= 0", None)
    );
    assert_eq!(
        goal("'clamp' requires lo <= hi").parts(),
        ("requires", Some("clamp"), "lo <= hi", None)
    );
    assert_eq!(
        goal("invariant s == i * (i + 1) / 2: kept by each pass").parts(),
        (
            "invariant",
            None,
            "s == i * (i + 1) / 2",
            Some("kept by each pass")
        )
    );
    assert_eq!(
        goal("decreases n - i: goes down").parts(),
        ("decreases", None, "n - i", Some("goes down"))
    );
    assert_eq!(
        goal("`*` does not overflow").parts(),
        ("overflow", None, "*", None)
    );
    assert_eq!(goal("assert_eq").parts(), ("assert_eq", None, "", None));
}

/// `ayu check --json --verify`: what an AI filling in holes reads.
#[test]
fn json_report() {
    if !has_z3() {
        return;
    }
    let src = "fn abs(x: Int) -> Int
  ensures result >= 0
= if x < 0 { -x } else { x }
fn neg(x: Int) -> Int
  ensures result <= 0
= ?todo
";
    let result = ayu::check(src);
    let goals = verify(result.as_ref().unwrap());
    let json = ayu::holes::json_with("x.ayu", &result, Some(&goals));
    assert!(
        json.contains(r#""verified":{"proved":1,"might_fail":1,"unchecked":1}"#),
        "{json}"
    );
    assert!(
        json.contains(r#"{"function":"abs","kind":"overflow","callee":null,"clause":"-","part":null,"line":3,"col":14,"outcome":"might_fail","counterexample":[{"name":"x","value":"-9223372036854775808"}],"exact":true}"#),
        "{json}"
    );
    assert!(
        json.contains(r#""kind":"ensures","callee":null,"clause":"result <= 0","part":null,"line":5,"col":3,"outcome":"unchecked","reason":"the verifier does not handle holes yet"}"#),
        "{json}"
    );
    assert!(json.contains(r#""holes":[{"name":"todo""#), "{json}");
}

/// `ayu build --verify`: the checks a proof covers go, the others stay.
#[test]
fn proved_checks_are_left_out() {
    if !has_z3() {
        return;
    }
    let src = "fn inner(x: Int) -> Int
  requires x >= 0 && x < 1000
  ensures result >= 1
= x + 1
pub fn guarded(x: Int) -> Int = if x >= 0 && x < 1000 { inner(x) } else { 1 }
fn strict(x: Int) -> Int
  requires x > 0
= x
pub fn unguarded(x: Int) -> Int = strict(x)
pub fn exported(x: Int) -> Int
  requires x > 0
= x
";
    let mut prog = ayu::check(src).unwrap();
    let goals = verify(&prog).unwrap();
    let (erased, all, overflow) = ayu::verify::erase_proved(&mut prog, &goals);
    // `inner`'s two clauses go. (Without `x < 1000`, `x + 1` might
    // overflow, and `inner` would keep both.) `strict`'s `requires` stays: `unguarded`
    // does not prove it. `exported` is called from outside. The overflow check
    // of `x + 1` goes with `inner`'s clauses.
    assert_eq!((erased, all, overflow), (2, 4, 1));
    let wasm = ayu::generate(&prog);
    let run = |name: &str, x: i64| ayu::runtime::run(&wasm, name, &[x], false);
    assert_eq!(run("guarded", 4).unwrap().0, Some(5));
    let err = run("unguarded", -1).unwrap_err().to_string();
    assert!(err.contains("precondition failed"), "{err}");
    let err = run("exported", -1).unwrap_err().to_string();
    assert!(err.contains("precondition failed"), "{err}");
}

/// A `requires` stays if a `spawn` calls the function too, though every
/// other call proves it: the verifier does not follow tasks.
#[test]
fn a_requires_stays_for_a_task() {
    if !has_z3() {
        return;
    }
    let src = "fn half(n: Int) -> Int
  requires n > 0
= n - 1
fn direct() -> Int = half(3)
pub fn main() -> Int with Spawn {
  spawn half(-5)
  direct()
}
";
    let mut prog = ayu::check(src).unwrap();
    let goals = verify(&prog).unwrap();
    let (erased, all, _) = ayu::verify::erase_proved(&mut prog, &goals);
    assert_eq!((erased, all), (0, 1));
}

/// The index of an `at` that the verifier proves in bounds is read without
/// its check; one it cannot prove keeps it.
#[test]
fn proved_indexes_are_read_without_a_check() {
    if !has_z3() {
        return;
    }
    let src = "pub fn first(b: Bytes) -> Int = if b.len() > 0 { b.at(0) } else { -1 }
pub fn any(b: Bytes, i: Int) -> Int = b.at(i)
";
    let mut prog = ayu::check(src).unwrap();
    let goals = verify(&prog).unwrap();
    let (erased, all, _) = ayu::verify::erase_proved(&mut prog, &goals);
    assert_eq!((erased, all), (1, 2));
    assert_eq!(prog.proved_bounds.len(), 1);
}

/// A check that is not proved stays, and takes no other with it: those
/// proved go, also one proved only because the check that stays held.
#[test]
fn a_check_not_proved_keeps_no_other() {
    if !has_z3() {
        return;
    }
    let src = "pub fn sum(i: Int, j: Int) -> Int {
  let b = Bytes.filled(4, 7)
  if 0 <= i && i < b.len() { b.at(i) + b.at(j) + b.at(j) } else { 0 }
}
";
    let mut prog = ayu::check(src).unwrap();
    let goals = verify(&prog).unwrap();
    let (erased, all, overflow) = ayu::verify::erase_proved(&mut prog, &goals);
    // Of the three indexes the first `b.at(j)` is not proved. The fourth
    // contract check is `filled`'s.
    assert_eq!((erased, all, overflow), (3, 4, 2));
    assert_eq!(prog.proved_bounds.len(), 2);
    let wasm = ayu::generate(&prog);
    let run = |args: &[i64]| ayu::runtime::run(&wasm, "sum", args, false);
    assert_eq!(run(&[1, 2]).unwrap().0, Some(21));
    for j in [-1, 4] {
        let err = run(&[1, j]).unwrap_err().to_string();
        assert!(err.contains("index"), "{err}");
    }
}

/// A character is some character: a function that compares one or takes its
/// code point has the rest of its goals checked, and nothing is proved of
/// which character it is.
#[test]
fn characters_hold_back_nothing_else() {
    if !has_z3() {
        return;
    }
    let src = "fn code(c: Char) -> Int
  ensures 0 <= result && result <= 1114111
= c.to_int()
fn ascii(c: Char) -> Int
  ensures result <= 127
= c.to_int()
fn dash(c: Char, n: Int) -> Int
  requires n < 10
  ensures result <= 10
= if c == '-' { n + 1 } else { n }
fn never(c: Char) -> Int
  ensures result == 0
= if c == '-' { 1 } else { 0 }
";
    let goals = verify(&ayu::check(src).unwrap()).unwrap();
    for (f, all) in [
        ("code", true),
        ("ascii", false),
        ("dash", true),
        ("never", false),
    ] {
        let of: Vec<_> = goals.iter().filter(|g| g.func == f).collect();
        assert!(!of.is_empty(), "{f}");
        let proved = of.iter().all(|g| g.outcome == Outcome::Proved);
        assert_eq!(proved, all, "{f}");
    }
}

/// A contract says what the functions it calls say, also to another
/// package, which sees no other body of them: `places.put` asks for a place
/// on the board by a private function, and `places.next` promises one.
#[test]
fn a_contracts_own_functions_are_read_by_another_package() {
    if !has_z3() {
        return;
    }
    let root = std::env::temp_dir().join(format!("ayu-contract-helpers-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("places")).unwrap();
    std::fs::write(root.join("ayu.toml"), "").unwrap();
    std::fs::write(
        root.join("places/places.ayu"),
        "fn last() -> Int = 8
fn on_board(n: Int) -> Bool = 0 <= n && n <= last()
fn found(at: Option[Int]) -> Bool = match at {
  Some(n) => on_board(n)
  None => true
}
pub fn put(n: Int where on_board(n)) -> Int = n
pub fn next(n: Int) -> Option[Int]
  ensures found(result)
  = if 0 <= n && n < 8 { Some(n + 1) } else { None }
pub fn middle() -> Int = 4
",
    )
    .unwrap();
    std::fs::write(
        root.join("main.ayu"),
        "import \"places\"
pub fn inside(n: Int) -> Int = if n >= 0 && n < 9 { places.put(n) } else { 0 }
pub fn outside(n: Int) -> Int = if n >= 0 { places.put(n) } else { 0 }
pub fn after(n: Int) -> Int = match places.next(n) {
  Some(m) => places.put(m)
  None => 0
}
// What no contract says stays unknown: the body may change.
pub fn body() -> Int
  ensures result == 4
  = places.middle()
pub fn main() {}
",
    )
    .unwrap();
    let prog = ayu::check_path(&root.join("main.ayu"), ayu::Mode::Build, &mut Vec::new())
        .unwrap_or_else(|e| panic!("{}", e.message));
    let goals = verify(&prog).unwrap();
    for (f, all) in [
        ("inside", true),
        ("outside", false),
        ("after", true),
        ("body", false),
    ] {
        let of: Vec<_> = goals.iter().filter(|g| g.func == f).collect();
        assert!(!of.is_empty(), "{f}");
        let proved = of.iter().all(|g| g.outcome == Outcome::Proved);
        assert_eq!(proved, all, "{f}: {of:?}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// An `at` in a function that a caller's guard makes safe is still checked:
/// the function is verified on its own, where `i` can be anything, and what
/// one caller knows says nothing of the others.
#[test]
fn an_index_safe_for_one_caller_keeps_its_check() {
    if !has_z3() {
        return;
    }
    let src = "fn get(b: Bytes, i: Int) -> Int = b.at(i)
pub fn careful(b: Bytes, i: Int) -> Int = if 0 <= i && i < b.len() { get(b, i) } else { -1 }
";
    let mut prog = ayu::check(src).unwrap();
    let goals = verify(&prog).unwrap();
    ayu::verify::erase_proved(&mut prog, &goals);
    assert!(prog.proved_bounds.is_empty(), "{:?}", prog.proved_bounds);
}

/// What a check proves is known only past it: not at a check before it, nor
/// on a path that does not come to it. Each program here fails at a check;
/// with the proved checks left out it still does. Nothing that a later
/// check, another path or a clause never evaluated would say may prove it.
#[test]
fn a_check_is_not_proved_by_what_holds_only_past_it() {
    if !has_z3() {
        return;
    }
    // `half(i)` returns only for `i >= 0`.
    let half = "fn half(i: Int) -> Int
  ensures i >= 0
= i / 2
";
    let cases = [
        (
            "a later call's `ensures`",
            "pub fn f(i: Int) -> Int {
  let b = Bytes.filled(4, 7)
  if i < b.len() {
    let x = b.at(i)
    if half(i) >= 0 { x } else { 0 - x }
  } else { 0 }
}",
        ),
        (
            "the `ensures` of a call on another path",
            "pub fn f(i: Int) -> Int {
  let b = Bytes.filled(4, 7)
  if i > 100 { half(i) } else if i < b.len() { b.at(i) } else { 0 }
}",
        ),
        (
            "a struct's `where`, at the check that makes it hold",
            "struct Pos { x: Int } where x >= 0
pub fn f(i: Int) -> Int {
  let p = Pos { x: i }
  p.x
}",
        ),
        (
            "an index read in a `requires`",
            "fn inner(b: Bytes, i: Int) -> Int
  requires b.at(i) >= 0
= b.at(i)
pub fn f(i: Int) -> Int = inner(Bytes.filled(4, 7), i)",
        ),
        (
            "a call's `ensures` in a `requires`",
            "fn inner(b: Bytes, i: Int) -> Int
  requires half(i) >= 0 - 100 && i < b.len()
= b.at(i)
pub fn f(i: Int) -> Int {
  let b = Bytes.filled(4, 7)
  if i < b.len() { inner(b, i) } else { 0 }
}",
        ),
        (
            "what is known of a byte, at the check that it is one",
            "pub fn f(i: Int) -> Int {
  let c = Bytes.filled(4, 7).push(i)
  c.at(c.len() - 1)
}",
        ),
        (
            "a struct's `where`, read in the `requires` of a call on another path",
            "struct Pos { x: Int } where x >= 0
fn pos(p: Pos) -> Int
  requires p.x >= 0 - 1
= p.x
pub fn f(i: Int) -> Int {
  let b = Bytes.filled(4, 7)
  if i > 100 { pos(Pos { x: i }) } else if i < b.len() { b.at(i) } else { 0 }
}",
        ),
        (
            "the invariants found for a later loop",
            "pub fn f(i: Int) -> Int {
  let b = Bytes.filled(4, 7)
  if i < b.len() {
    let x = b.at(i)
    var j = i
    while j > 0 {
      j = j - 1
    }
    x + j
  } else { 0 }
}",
        ),
        (
            "the range of an element, at the sum stored in it",
            "pub fn f(i: Int) -> Int {
  let ys = [1, 2].push(i - 9223372036854775807)
  ys.at(ys.len() - 1)
}",
        ),
    ];
    for (what, body) in cases {
        let src = format!("{half}{body}\n");
        let mut prog = ayu::check(&src).unwrap_or_else(|e| panic!("{what}: {e}"));
        let plain = ayu::runtime::run(&ayu::generate(&prog), "f", &[-3], false);
        assert!(plain.is_err(), "{what}: does not fail as it is");
        let goals = verify(&prog).unwrap();
        ayu::verify::erase_proved(&mut prog, &goals);
        let built = ayu::runtime::run(&ayu::generate(&prog), "f", &[-3], false);
        assert!(
            built.is_err(),
            "{what}: its check was left out, and it returned {:?}",
            built.unwrap().0
        );
    }
}

/// Instances of a generic function share their overflow checks: what is
/// proved for one type is left out only if it is for each, also for one
/// whose instance has nothing else to prove.
#[test]
fn an_overflow_proved_for_one_type_is_checked_for_another() {
    if !has_z3() {
        return;
    }
    let src = "trait Size { fn size(self) -> Int }
impl Size for Int {
  fn size(self) -> Int
    requires self >= self
    ensures result == 1
  = 1
}
impl Size for String { fn size(self) -> Int = 9223372036854775807 }
fn after[T: Size](a: T) -> Int = a.size() + 1
pub fn int() -> Int = after(1)
pub fn string() -> Int = after(\"x\")
";
    let mut prog = ayu::check(src).unwrap();
    let goals = verify(&prog).unwrap();
    ayu::verify::erase_proved(&mut prog, &goals);
    let wasm = ayu::generate(&prog);
    let run = |name: &str| ayu::runtime::run(&wasm, name, &[], false);
    assert_eq!(run("int").unwrap().0, Some(2));
    let err = run("string").unwrap_err().to_string();
    assert!(err.contains("integer overflow"), "{err}");
}

/// The same facts still prove what comes after the check, on its path.
#[test]
fn what_a_check_says_is_known_past_it() {
    if !has_z3() {
        return;
    }
    let src = "fn half(i: Int) -> Int
  ensures i >= 0
= i / 2
pub fn f(b: Bytes, i: Int) -> Int = if i < b.len() && half(i) >= 0 { b.at(i) } else { 0 }
";
    let mut prog = ayu::check(src).unwrap();
    let goals = verify(&prog).unwrap();
    ayu::verify::erase_proved(&mut prog, &goals);
    assert_eq!(prog.proved_bounds.len(), 1);
}

/// `ayu check --coverage`: which contracts decide their function's result.
#[test]
fn coverage_finds_contracts_that_leave_the_result_open() {
    if !has_z3() {
        return;
    }
    use ayu::verify::{Covered, coverage};
    let prog = ayu::check(
        "
fn abs(x: Int) -> Int
  ensures result >= 0
  ensures result == x || result == 0 - x
= if x < 0 { 0 - x } else { x }

fn weak_abs(x: Int) -> Int
  ensures result >= 0
= if x < 0 { 0 - x } else { x }

fn is_pos(x: Int) -> Bool
  ensures result == (x > 0)
= x > 0

fn half(n: Int) -> Int
  requires n % 2 == 0
  ensures result * 2 == n
= n / 2

fn id[T: Eq](x: T) -> T
  ensures result == x
= x

pub fn main() -> Int = id(half(4)) + weak_abs(abs(1)) + if is_pos(1) { 1 } else { 0 }
",
    )
    .unwrap();
    let cs = coverage(&prog).unwrap();
    let outcome = |f: &str| {
        cs.iter()
            .find(|c| c.func == f)
            .map(|c| c.outcome.clone())
            .unwrap_or_else(|| panic!("no {f} in {cs:?}"))
    };
    assert_eq!(outcome("abs"), Covered::Determined);
    assert_eq!(outcome("is_pos"), Covered::Determined);
    assert_eq!(outcome("half"), Covered::Determined);
    assert_eq!(outcome("id"), Covered::Determined);
    let Covered::Open { args, results } = outcome("weak_abs") else {
        panic!("{cs:?}")
    };
    assert_eq!(args[0].0, "x");
    assert_ne!(results.0, results.1);
    // Functions without `ensures` are not listed.
    assert!(cs.iter().all(|c| c.func != "main"));
    let weak = cs.iter().find(|c| c.func == "weak_abs").unwrap();
    assert!(
        weak.describe().starts_with(
            "open: the contract of 'weak_abs' allows more than one result; e.g. when x = "
        ),
        "{}",
        weak.describe()
    );
    assert!(
        weak.json()
            .contains(r#""outcome":"open","arguments":[{"name":"x","#)
    );
}

/// Each early return (`return`, `?`) names the path it leaves by, so the
/// path after it grows by a name, not by a copy of the condition so far:
/// copies doubled with each return, and std/yaml's 15 took gigabytes. The
/// command runs under a memory cap, so a regression stops rather than take
/// the machine's memory.
#[test]
fn early_returns_do_not_double_the_path_condition() {
    if !has_z3() {
        return;
    }
    let mut src = String::from(
        "pub fn step(x: Int) -> Result[Int, String] {\n  if x < 0 { return Err(\"negative\") }\n  Ok(x)\n}\n\npub fn many(x: Int) -> Result[Int, String]\n  ensures match result { Ok(v) => v == x, Err(_) => true }\n{\n",
    );
    for k in 0..40 {
        src += &format!("  if x == {k} {{ return Err(\"{k}\") }}\n  step(x)?\n");
    }
    src += "  Ok(x)\n}\n\npub fn main() {}\n";
    let dir = std::env::temp_dir().join(format!("ayu-early-returns-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("many.ayu");
    std::fs::write(&program, &src).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["check", "--verify", program.to_str().unwrap()])
        .env("AYU_MAX_MEMORY_MB", "500")
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("proved: ensures"), "{text}");
}

/// An arm of a `match` is taken when its pattern holds and no earlier
/// arm's did. Each earlier arm counts by its own pattern: one that counted
/// with the arms before it would double the condition with every arm, and
/// std/http's `reason`, of 27 arms, took gigabytes.
#[test]
fn long_matches_do_not_double_their_conditions() {
    if !has_z3() {
        return;
    }
    let mut src = String::from(
        "pub fn reason(status: Int) -> Int\n  ensures result >= 0\n= match status {\n",
    );
    for k in 0..40 {
        src += &format!("  {} if status != 7 => {k}\n", 200 + k);
    }
    src += "  _ => if status < 300 { 1 } else { 2 }\n}\n\npub fn main() {}\n";
    let dir = std::env::temp_dir().join(format!("ayu-long-match-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("reason.ayu");
    std::fs::write(&program, &src).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["check", "--verify", program.to_str().unwrap()])
        .env("AYU_MAX_MEMORY_MB", "500")
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("proved: ensures"), "{text}");
}

/// A formula past the verifier's limit (4 MB) leaves the function's goals
/// unchecked, rather than taking the machine's memory: a growth the code
/// does not need, as in `long_matches_do_not_double_their_conditions`,
/// stops there. A string literal of 5 MB is past it too.
#[test]
fn a_formula_past_the_limit_is_not_checked() {
    if !has_z3() {
        return;
    }
    let src = format!(
        "pub fn big() -> Int\n  ensures result == 1\n{{\n  let s = \"{}\"\n  s.len() - 5242879\n}}\n\npub fn main() {{}}\n",
        "a".repeat(5 << 20)
    );
    let dir = std::env::temp_dir().join(format!("ayu-big-formula-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("big.ayu");
    std::fs::write(&program, &src).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["check", "--verify", program.to_str().unwrap()])
        .env("AYU_MAX_MEMORY_MB", "500")
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("not checked: ensures result == 1 (big)")
            && text.contains("formulas past 4 MB"),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
