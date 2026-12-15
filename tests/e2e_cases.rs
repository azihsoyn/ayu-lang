//! A test's cases and the `Test` capability, end to end through `ayu test`
//! (SPEC §12.2): `each case` around each case, the helpers' effects kept to
//! their own run, and `test_once` done once across packages.
mod common;
use common::*;
use std::path::PathBuf;
use std::process::Command;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ayu-e2e-cases-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// `ayu test` with `env` set, run in `dir`: success, stdout and stderr.
fn test_in(dir: &std::path::Path, args: &[&str], env: &[(&str, &str)]) -> (bool, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_ayu"));
    c.current_dir(dir)
        .arg("test")
        .args(args)
        .env("AYU_NO_CACHE", "1");
    for (k, v) in env {
        c.env(k, v);
    }
    let out = c.output().unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

const FEES: &str = r#"
struct Billing { region: String, id: String }

fn fee(region: String) -> Int with Env = match env_var("FEE_" + region) {
  Some(v) => v.to_int().unwrap_or(0)
  None => 0
}

test "fees" with Env, Clock, Test {
  each case {
    set_env("FEE_JP", "100")
    start_at(Time.parse_rfc3339("2026-01-31T23:59:00Z").unwrap_or(Time.now()))
    run case(Billing { region: "JP", id: test_id() })
  }
  case "a region with a fee" (b: Billing) {
    assert_eq(fee(b.region), 100)
  }
  case "the clock starts where each case says" (b: Billing) {
    assert_eq(Time.now().to_rfc3339(), "2026-01-31T23:59:00Z")
  }
  case "an id is a name" (b: Billing) {
    assert(b.id.starts_with("t"))
  }
  case "a wrong fee" (b: Billing) {
    assert_eq(fee(b.region), 99)
  }
}

test "another test does not see set_env" with Env {
  assert_eq(env_var("FEE_JP"), None)
}
"#;

#[test]
fn each_case_runs_around_every_case_and_reports_it_by_its_path() {
    let d = dir("fees");
    std::fs::write(d.join("fees_test.ayu"), FEES).unwrap();
    for jobs in ["1", "8"] {
        let (ok, out) = test_in(&d, &["fees_test.ayu", "-j", jobs], &[]);
        assert!(!ok, "{out}");
        for line in [
            "ok    fees / a region with a fee",
            "ok    fees / the clock starts where each case says",
            "ok    fees / an id is a name",
            "FAIL  fees / a wrong fee",
            "left = 100, right = 99",
            "ok    another test does not see set_env",
            "fees_test.ayu: 4 passed, 1 failed",
        ] {
            assert!(out.contains(line), "{line}\n{out}");
        }
    }
    // A case by name, and by a line of its own.
    let (ok, out) = test_in(&d, &["fees_test.ayu", "--name", "fees / an id"], &[]);
    assert!(ok, "{out}");
    assert!(out.contains("1 passed, 0 failed"), "{out}");
    let line = FEES
        .lines()
        .position(|l| l.contains("case \"a wrong fee\""))
        .unwrap()
        + 1;
    let (ok, out) = test_in(&d, &[&format!("fees_test.ayu:{line}")], &[]);
    assert!(!ok);
    assert!(out.contains("0 passed, 1 failed"), "{out}");
    let _ = std::fs::remove_dir_all(&d);
}

/// The variables a run sets are its own, and the process's environment does
/// not change: a variable the process has is seen until a run sets it.
#[test]
fn set_env_is_the_run_s_own() {
    let d = dir("env");
    std::fs::write(
        d.join("env_test.ayu"),
        r#"
test "sets it" with Env, Test {
  assert_eq(env_var("AYU_CASES_VAR"), Some("from the process"))
  set_env("AYU_CASES_VAR", "from the run")
  assert_eq(env_var("AYU_CASES_VAR"), Some("from the run"))
}

test "sees the process's" with Env {
  assert_eq(env_var("AYU_CASES_VAR"), Some("from the process"))
}
"#,
    )
    .unwrap();
    let (ok, out) = test_in(
        &d,
        &["env_test.ayu"],
        &[("AYU_CASES_VAR", "from the process")],
    );
    assert!(ok, "{out}");
    let _ = std::fs::remove_dir_all(&d);
}

/// `test_once` runs its setup once in a whole `ayu test`, across the cases
/// and the packages that ask for the same key.
#[test]
fn test_once_runs_once_across_cases_and_packages() {
    let d = dir("once");
    let marks = d.join("marks.txt");
    std::fs::write(
        d.join("ayu.toml"),
        "[package]\nname = \"once\"\nayu = \"0.1\"\n",
    )
    .unwrap();
    let test = r#"
fn note(path: String) with Fs {
  let before = read_file(path).unwrap_or("")
  let _ = write_file(path, before + "x")
}

test "once" with Env, Fs, Test {
  each case {
    let path = env_var("AYU_ONCE_FILE").unwrap_or("")
    test_once("note", fn() { note(path) })
    run case()
  }
  case "a" { assert(true) }
  case "b" { assert(true) }
  case "c" { assert(true) }
}
"#;
    for pkg in ["one", "two"] {
        std::fs::create_dir_all(d.join(pkg)).unwrap();
        std::fs::write(d.join(pkg).join(format!("{pkg}_test.ayu")), test).unwrap();
    }
    let (ok, out) = test_in(&d, &[], &[("AYU_ONCE_FILE", marks.to_str().unwrap())]);
    assert!(ok, "{out}");
    assert!(out.contains("2 packages: 6 passed, 0 failed"), "{out}");
    assert_eq!(std::fs::read_to_string(&marks).unwrap(), "x");
    let _ = std::fs::remove_dir_all(&d);
}

/// The helpers belong to tests: `main` cannot take `Test`.
#[test]
fn main_cannot_take_the_test_capability() {
    let err = compile_err("pub fn main() with Test { set_env(\"A\", \"b\") }");
    assert!(err.contains("Test"), "{err}");
}

/// What follows `run case` runs when the case fails, with `each case`'s
/// values as they were, and `case_failed()` tells it (SPEC §12.2).
#[test]
fn the_teardown_runs_after_a_failing_case() {
    let d = dir("teardown");
    std::fs::write(
        d.join("t_test.ayu"),
        r#"
test "rows" with Stdio, Test {
  each case {
    let table = "rows_" + test_id()
    run case(2)
    if case_failed() {
      print("dropped ${table.len() > 5} after a failure")
    } else {
      print("dropped")
    }
  }
  case "two" (n: Int) { assert_eq(n, 2) }
  case "three" (n: Int) { assert_eq(n, 3) }
}
"#,
    )
    .unwrap();
    let (ok, out) = test_in(&d, &["t_test.ayu"], &[]);
    assert!(!ok, "{out}");
    assert!(out.contains("ok    rows / two"), "{out}");
    assert!(out.contains("FAIL  rows / three"), "{out}");
    assert!(
        out.contains("printed: dropped true after a failure"),
        "{out}"
    );
    let _ = std::fs::remove_dir_all(&d);
}
