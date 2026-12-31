//! `ayu test --mutate` (SPEC §12.2): each operator of a package's code
//! written another way, and whether a test notices.

use std::path::{Path, PathBuf};
use std::process::Command;

fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-mutate-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

fn ayu(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .current_dir(dir)
        .arg("test")
        .args(args)
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr),
    )
}

const PRICES: &str = "\
pub fn fee(total: Int) -> Int = if total >= 100 { 0 } else { 5 }

pub fn greeting(name: String) -> String = \"hello \" + name

pub fn sum_to(n: Int) -> Int {
  var i = 0
  var sum = 0
  while i < n {
    i = i + 1
    sum = sum + i
  }
  sum
}

pub fn unused(a: Int) -> Int = a * 2
";

/// A test that never tries the boundary lets `>=` become `>`; one that
/// checks the result catches the rest; code no test calls is reported as
/// such; a mutant that does not compile is counted apart; a mutant that
/// loops is cut off and counts as caught.
#[test]
fn mutants_are_caught_or_reported() {
    let dir = project(
        "report",
        &[
            ("ayu.toml", "[package]\nname = \"shop\"\nayu = \"0.1\"\n"),
            ("prices/prices.ayu", PRICES),
            (
                "prices/prices_test.ayu",
                "test \"fees\" {\n  assert(fee(500) == 0)\n  assert(fee(1) == 5)\n}\n\ntest \"greeting\" {\n  assert(greeting(\"a\") == \"hello a\")\n}\n\ntest \"sums\" {\n  assert(sum_to(3) == 6)\n}\n",
            ),
        ],
    );
    let (ok, out) = ayu(&dir, &["--mutate"]);
    assert!(ok, "{out}");
    assert!(
        out.contains("prices.ayu:1:42: in fee: `>=` as `>`: no test failed (ran fees)"),
        "{out}"
    );
    assert!(
        out.contains("in unused: `*` as `/`: no test reaches it"),
        "{out}"
    );
    // `-` between two strings does not compile; `i - 1` loops, and is
    // cut off.
    assert!(
        out.contains("6 mutants: 3 caught, 1 not caught, 1 reached by no test, 1 did not compile (75% caught)"),
        "{out}"
    );
    let (_, json) = ayu(&dir, &["--mutate", "--json"]);
    assert!(
        json.contains("\"killed\":3,\"survived\":1,\"unreached\":1,\"not_built\":1"),
        "{json}"
    );
    assert!(
        json.contains("\"function\":\"fee\",\"from\":\">=\",\"to\":\">\",\"status\":\"survived\",\"tests\":[\"fees\"]"),
        "{json}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Mutants are tried on tests that pass: a failing one is an error.
#[test]
fn a_failing_test_stops_it() {
    let dir = project(
        "failing",
        &[
            ("ayu.toml", "[package]\nname = \"shop\"\nayu = \"0.1\"\n"),
            ("prices/prices.ayu", PRICES),
            (
                "prices/prices_test.ayu",
                "test \"wrong\" {\n  assert(fee(1) == 0)\n}\n",
            ),
        ],
    );
    let (ok, out) = ayu(&dir, &["--mutate"]);
    assert!(!ok, "{out}");
    assert!(out.contains("`wrong` fails on the code as it is"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--in-diff` tries only the mutants on lines changed since a revision.
#[test]
fn in_diff_tries_the_changed_lines() {
    let dir = project(
        "diff",
        &[
            ("ayu.toml", "[package]\nname = \"shop\"\nayu = \"0.1\"\n"),
            ("prices/prices.ayu", PRICES),
            (
                "prices/prices_test.ayu",
                "test \"fees\" {\n  assert(fee(500) == 0)\n  assert(fee(1) == 5)\n}\n",
            ),
        ],
    );
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(&dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "first"]);
    let changed = PRICES.replace("a * 2", "a * 3 + 1");
    std::fs::write(dir.join("prices/prices.ayu"), changed).unwrap();
    let (ok, out) = ayu(&dir, &["--mutate", "--in-diff", "HEAD"]);
    assert!(ok, "{out}");
    assert!(
        out.contains("2 mutants: 0 caught, 0 not caught, 2 reached by no test, 0 did not compile"),
        "{out}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// All mutants are built into one module, and a test reaches a mutant only
/// if it runs that code: the right side of a `||` whose left side is true
/// is not reached. A `!` at the start of `&&`'s left side is one mutant, not
/// two.
#[test]
fn a_mutant_is_reached_where_its_code_runs() {
    let dir = project(
        "reach",
        &[
            ("ayu.toml", "[package]\nname = \"logic\"\nayu = \"0.1\"\n"),
            (
                "logic/logic.ayu",
                "pub fn both(a: Bool, b: Bool) -> Bool = !a && b || false\n",
            ),
            (
                "logic/logic_test.ayu",
                "test \"both\" {\n  assert(both(false, true))\n}\n",
            ),
        ],
    );
    let (ok, out) = ayu(&dir, &["--mutate"]);
    assert!(ok, "{out}");
    assert!(
        out.contains("logic.ayu:1:44: in both: `&&` as `||`: no test failed (ran both)"),
        "{out}"
    );
    assert!(
        out.contains("logic.ayu:1:52: in both: `false` as `true`: no test reaches it"),
        "{out}"
    );
    assert!(
        out.contains("4 mutants: 2 caught, 1 not caught, 1 reached by no test, 0 did not compile (66% caught)"),
        "{out}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `x -= v` is changed to `x += v`, whatever operators `v` has. (Here `v` is
/// 0, so no test can tell.)
#[test]
fn an_operator_that_assigns_is_changed() {
    let dir = project(
        "assigns",
        &[
            ("ayu.toml", "[package]\nname = \"shop\"\nayu = \"0.1\"\n"),
            (
                "total/total.ayu",
                "pub fn total(n: Int) -> Int {\n  var t = 10\n  t -= (n - 1) - 1\n  t\n}\n",
            ),
            (
                "total/total_test.ayu",
                "test \"totals\" {\n  assert(total(2) == 10)\n}\n",
            ),
        ],
    );
    let (_, out) = ayu(&dir, &["--mutate"]);
    assert!(
        out.contains("total.ayu:3:5: in total: `-=` as `+=`: no test failed (ran totals)"),
        "{out}"
    );
    assert!(out.contains("3 mutants: 2 caught"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An index and an operator of an assignment to a part of a variable are
/// each one mutant, though the part is read and written.
#[test]
fn an_assignment_to_a_part_has_each_mutant_once() {
    let dir = project(
        "assigns-parts",
        &[
            ("ayu.toml", "[package]\nname = \"shop\"\nayu = \"0.1\"\n"),
            (
                "total/total.ayu",
                "pub fn total(n: Int) -> Int {\n  var t = [[1, 2], [3, 4]]\n  t[n - 1][0] += 5\n  t[1][0]\n}\n",
            ),
            (
                "total/total_test.ayu",
                "test \"totals\" {\n  assert(total(2) == 8)\n}\n",
            ),
        ],
    );
    let (_, out) = ayu(&dir, &["--mutate"]);
    assert!(out.contains("2 mutants: 2 caught"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}
