//! `ayu test [path...] [--name S] [-j N]` (SPEC §12.2): what it walks, how
//! it names, and that running packages side by side changes no result.
mod common;
use common::*;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A project of three packages: two pass, one fails; and a package with no
/// tests, which is not compiled (it does not type-check).
fn project(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-test-paths-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (file, text) in [
        ("ayu.toml", "[package]\nname = \"shop\"\nayu = \"0.1\"\n"),
        (
            "main.ayu",
            "import \"billing\"\n\npub fn main() {}\n\ntest \"main adds\" { assert(billing.fee(2) == 20) }\n",
        ),
        (
            "billing/billing.ayu",
            "pub fn fee(n: Int) -> Int = n * 10\n",
        ),
        (
            "billing/billing_test.ayu",
            "test \"a fee\" { assert(fee(1) == 10) }\n\ntest \"a wrong fee\" { assert_eq(fee(1), 11) }\n",
        ),
        ("orders/orders.ayu", "pub fn count() -> Int = 3\n"),
        (
            "orders/orders_test.ayu",
            "test \"a count\" { assert(count() == 3) }\n",
        ),
        ("broken/broken.ayu", "pub fn f() -> Int = \"no\"\n"),
    ] {
        let p = dir.join(file);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    dir
}

fn ayu_in(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .current_dir(dir)
        .args(args)
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

#[test]
fn with_no_path_the_whole_project_is_tested_package_by_package() {
    let dir = project("all");
    let (ok, out) = ayu_in(&dir, &["test"]);
    assert!(!ok, "{out}");
    // Each package's lines together, in the order of the walk, whichever
    // finished first; then the total.
    let totals: Vec<&str> = out.lines().filter(|l| l.ends_with(" failed")).collect();
    assert_eq!(
        totals,
        [
            ".: 1 passed, 0 failed",
            "billing: 1 passed, 1 failed",
            "orders: 1 passed, 0 failed",
            "3 packages: 3 passed, 1 failed",
        ],
        "{out}"
    );
    assert!(out.contains("FAIL  a wrong fee"), "{out}");
    // The package without tests was not compiled: it does not type-check.
    assert!(!out.contains("broken"), "{out}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn one_worker_and_many_give_the_same_results() {
    let dir = project("jobs");
    let (_, one) = ayu_in(&dir, &["test", "-j", "1"]);
    let (_, many) = ayu_in(&dir, &["test", "-j", "8"]);
    let strip = |s: &str| -> String {
        s.lines()
            .map(|l| l.split(" (").next().unwrap_or(l).to_string())
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(strip(&one), strip(&many));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn name_keeps_the_tests_that_match_and_hides_the_rest() {
    let dir = project("name");
    let (ok, out) = ayu_in(&dir, &["test", "--name", "a fee"]);
    assert!(ok, "{out}");
    assert!(out.contains("ok    a fee"), "{out}");
    assert!(!out.contains("orders"), "{out}");
    assert!(!out.contains("a wrong fee"), "{out}");
    let (ok, out) = ayu_in(&dir, &["test", "--name", "nothing like this"]);
    assert!(ok, "{out}");
    assert!(
        out.contains("no test is named like `nothing like this`"),
        "{out}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn paths_name_packages_and_files_and_json_says_where_each_is_from() {
    let dir = project("paths");
    let (ok, out) = ayu_in(&dir, &["test", "orders", "main.ayu", "--json"]);
    assert!(ok, "{out}");
    let froms: Vec<&str> = out
        .lines()
        .map(|l| {
            l.split("\"in\":\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
        })
        .collect();
    // main.ayu is the project's root package, kept to the file's tests.
    assert_eq!(froms, ["orders", "."]);
    // A package that does not compile is an error, and the others still run.
    std::fs::write(
        dir.join("broken/broken_test.ayu"),
        "test \"f\" { assert(f() == 1) }\n",
    )
    .unwrap();
    let (ok, out) = ayu_in(&dir, &["test", "broken", "orders"]);
    assert!(!ok, "{out}");
    assert!(out.contains("orders: 1 passed"), "{out}");
    assert!(out.contains("did not compile"), "{out}");
    let (ok, out) = ayu_in(&dir, &["test", "nowhere"]);
    assert!(!ok);
    assert!(out.contains("nowhere: no such file or directory"), "{out}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn outside_a_project_each_file_in_a_directory_is_a_program() {
    // The tour's lessons are programs side by side, not one package.
    let (ok, out, err) = ayu_cli(&["test", "tour", "--name", "zzz-none"]);
    assert!(ok, "{out}{err}");
    assert!(out.contains("no test is named like"), "{out}{err}");
}

/// The tests of one package run side by side, and a test with threads that
/// fails stops its own threads only: the others, running at that moment on
/// the same compiled module, go on and pass.
#[test]
fn a_package_s_tests_run_side_by_side_and_one_failing_stops_only_itself() {
    let dir = std::env::temp_dir().join(format!("ayu-test-within-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut text = String::from(
        "fn fib(n: Int) -> Int = if n < 2 { n } else { fib(n - 1) + fib(n - 2) }\n\n\
         fn fails(n: Int) -> Int { assert(n < 0)\n  n }\n",
    );
    for i in 0..6 {
        text.push_str(&format!(
            "\ntest \"busy {i}\" with Spawn {{\n  let t = spawn fib(22)\n  assert_eq(t.join(), Ok(17711))\n}}\n\
             \ntest \"fails {i}\" with Spawn {{\n  let t = spawn fails({i})\n  assert(t.join().is_ok())\n}}\n"
        ));
    }
    let file = dir.join("within_test.ayu");
    std::fs::write(&file, text).unwrap();
    let file = file.to_str().unwrap();
    let (_, serial, _) = ayu_cli(&["test", file, "-j", "1"]);
    for _ in 0..3 {
        let (ok, out, err) = ayu_cli(&["test", file, "-j", "8"]);
        assert!(!ok);
        assert!(out.ends_with("6 passed, 6 failed\n"), "{out}{err}");
        assert!(!out.contains("interrupt"), "{out}");
        let lines = |s: &str| -> Vec<String> {
            s.lines()
                .filter(|l| l.starts_with("ok") || l.starts_with("FAIL"))
                .map(|l| l.split(" (").next().unwrap().to_string())
                .collect()
        };
        assert_eq!(lines(&out), lines(&serial));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file in a project is its package, keeping the file's tests (so it sees
/// the rest of its package); `file:line` keeps the test written there.
#[test]
fn a_file_or_a_line_picks_tests_in_their_package() {
    let dir = project("lines");
    let (ok, out) = ayu_in(&dir, &["test", "billing/billing_test.ayu"]);
    assert!(!ok);
    assert!(out.contains("ok    a fee"), "{out}");
    assert!(out.contains("FAIL  a wrong fee"), "{out}");
    assert!(out.contains("billing: 1 passed, 1 failed"), "{out}");
    let (ok, out) = ayu_in(&dir, &["test", "billing/billing_test.ayu:1"]);
    assert!(ok, "{out}");
    assert!(out.contains("billing: 1 passed, 0 failed"), "{out}");
    assert!(!out.contains("a wrong fee"), "{out}");
    let (ok, out) = ayu_in(&dir, &["test", "billing/billing_test.ayu:3", "orders"]);
    assert!(!ok);
    assert!(out.contains("billing: 0 passed, 1 failed"), "{out}");
    assert!(out.contains("2 packages: 1 passed, 1 failed"), "{out}");
    let (ok, out) = ayu_in(&dir, &["test", "main.ayu:3"]);
    assert!(!ok);
    assert!(
        out.contains("main.ayu:3: no test there; the file's tests start at lines 5"),
        "{out}"
    );
    let (ok, out) = ayu_in(&dir, &["test", "billing/billing_test.ayu:9"]);
    assert!(!ok);
    assert!(out.contains("billing_test.ayu:9: no test there"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A package whose sources did not change is not compiled again, and one
/// whose sources, package or project did is (SPEC §12.2).
#[test]
fn an_unchanged_package_is_not_compiled_again() {
    let dir = project("kept");
    let home = dir.join(".home");
    let run = |args: &[&str]| -> (bool, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
            .current_dir(&dir)
            .args(args)
            .env("AYU_HOME", &home)
            .env("AYU_TIMINGS", "1")
            .env_remove("AYU_NO_CACHE")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        (out.status.success(), text)
    };
    let compiles = |out: &str| out.matches("timing: type check").count();
    let (_, first) = run(&["test", "orders"]);
    assert_eq!(compiles(&first), 1, "{first}");
    assert!(first.contains("orders: 1 passed, 0 failed"), "{first}");
    let (ok, again) = run(&["test", "orders"]);
    assert!(ok, "{again}");
    assert_eq!(compiles(&again), 0, "{again}");
    assert!(again.contains("orders: 1 passed, 0 failed"), "{again}");
    // A change to a file of it is compiled, and its result is the new one.
    std::fs::write(dir.join("orders/orders.ayu"), "pub fn count() -> Int = 4\n").unwrap();
    let (ok, changed) = run(&["test", "orders"]);
    assert!(!ok);
    assert_eq!(compiles(&changed), 1, "{changed}");
    assert!(changed.contains("orders: 0 passed, 1 failed"), "{changed}");
    // A file added to the package counts, even one nothing reads yet.
    std::fs::write(dir.join("orders/more.ayu"), "fn more() -> Int = 1\n").unwrap();
    let (_, added) = run(&["test", "orders"]);
    assert_eq!(compiles(&added), 1, "{added}");
    // So does the project's ayu.toml.
    let (_, same) = run(&["test", "orders"]);
    assert_eq!(compiles(&same), 0, "{same}");
    let toml = std::fs::read_to_string(dir.join("ayu.toml")).unwrap();
    std::fs::write(dir.join("ayu.toml"), toml + "\n").unwrap();
    let (_, toml_changed) = run(&["test", "orders"]);
    assert_eq!(compiles(&toml_changed), 1, "{toml_changed}");
    // A change to a package it imports is one to it: main.ayu imports
    // billing.
    let (_, root) = run(&["test", "main.ayu"]);
    assert_eq!(compiles(&root), 1, "{root}");
    let (_, root) = run(&["test", "main.ayu"]);
    assert_eq!(compiles(&root), 0, "{root}");
    std::fs::write(
        dir.join("billing/billing.ayu"),
        "pub fn fee(n: Int) -> Int = n * 11\n",
    )
    .unwrap();
    let (ok, root) = run(&["test", "main.ayu"]);
    assert!(!ok);
    assert_eq!(compiles(&root), 1, "{root}");
    // AYU_NO_CACHE compiles every time.
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .current_dir(&dir)
        .args(["test", "orders"])
        .env("AYU_HOME", &home)
        .env("AYU_TIMINGS", "1")
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap();
    assert_eq!(compiles(&String::from_utf8_lossy(&out.stderr)), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A test that passed and whose code did not change is not run again; one
/// whose code did, or that reaches the world outside, is (SPEC §12.2).
#[test]
fn a_test_whose_code_did_not_change_is_not_run_again() {
    let dir = project("passes");
    let home = dir.join(".home");
    let file = dir.join("orders/orders_test.ayu");
    let run = || -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
            .current_dir(&dir)
            .args(["test", "orders"])
            .env("AYU_HOME", &home)
            .env_remove("AYU_NO_CACHE")
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
    };
    let kept = |out: &str, name: &str| out.contains(&format!("ok    {name} (passed before)"));
    std::fs::write(
        dir.join("orders/orders.ayu"),
        "pub fn count() -> Int = 3\n\npub fn total(n: Int) -> Int = n * 2\n",
    )
    .unwrap();
    std::fs::write(
        &file,
        "test \"a count\" { assert(count() == 3) }\n\n\
         test \"a total\" { assert(total(2) == 4) }\n\n\
         test \"a home\" with Env { assert(env_var(\"HOME\").is_some() || true) }\n",
    )
    .unwrap();
    let first = run();
    assert!(
        !kept(&first, "a count") && !kept(&first, "a total"),
        "{first}"
    );
    let again = run();
    assert!(
        kept(&again, "a count") && kept(&again, "a total"),
        "{again}"
    );
    // One that can read the environment runs each time.
    assert!(
        again.contains("ok    a home (") && !kept(&again, "a home"),
        "{again}"
    );
    // A change to what one test calls runs that test, not the other.
    std::fs::write(
        dir.join("orders/orders.ayu"),
        "pub fn count() -> Int = 3\n\npub fn total(n: Int) -> Int = n + n\n",
    )
    .unwrap();
    let changed = run();
    assert!(kept(&changed, "a count"), "{changed}");
    assert!(
        changed.contains("ok    a total (") && !kept(&changed, "a total"),
        "{changed}"
    );
    // A failure is never kept: it fails again.
    std::fs::write(
        dir.join("orders/orders.ayu"),
        "pub fn count() -> Int = 3\n\npub fn total(n: Int) -> Int = n + 1\n",
    )
    .unwrap();
    assert!(run().contains("FAIL  a total"));
    assert!(run().contains("FAIL  a total"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `ayu test --affected <rev>` runs the tests whose code differs from the
/// revision's, and the new ones, and leaves out the rest (SPEC §12.2).
#[test]
fn affected_runs_only_the_tests_a_change_reaches() {
    let dir = project("affected");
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
    std::fs::remove_dir_all(dir.join("broken")).unwrap();
    std::fs::write(
        dir.join("orders/orders.ayu"),
        "pub fn count() -> Int = 3\n\npub fn total(n: Int) -> Int = n * 2\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("orders/orders_test.ayu"),
        "test \"a count\" { assert(count() == 3) }\n\ntest \"a total\" { assert(total(2) == 4) }\n",
    )
    .unwrap();
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "first"]);
    let run = |args: &[&str]| -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
            .current_dir(&dir)
            .arg("test")
            .args(args)
            .env("AYU_NO_CACHE", "1")
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
    };
    // Nothing changed: nothing runs.
    let none = run(&["--affected", "HEAD"]);
    assert!(
        none.contains("no test is affected by the changes"),
        "{none}"
    );
    assert!(!none.contains("ok    "), "{none}");
    // A change to what one test calls runs that test only.
    std::fs::write(
        dir.join("orders/orders.ayu"),
        "pub fn count() -> Int = 3\n\npub fn total(n: Int) -> Int = n + n\n",
    )
    .unwrap();
    let some = run(&["--affected", "HEAD"]);
    assert!(some.contains("ok    a total"), "{some}");
    assert!(!some.contains("a count"), "{some}");
    assert!(
        !some.contains("main adds") && !some.contains("a fee"),
        "{some}"
    );
    assert!(
        some.contains("left out: their code is as it was at HEAD"),
        "{some}"
    );
    // A path that is not a revision is a path.
    let path = run(&["--affected", "orders"]);
    assert!(
        path.contains("ok    a total") && !path.contains("a fee"),
        "{path}"
    );
    // A new test runs.
    std::fs::write(
        dir.join("orders/more_test.ayu"),
        "test \"a new one\" { assert(count() == 3) }\n",
    )
    .unwrap();
    let new = run(&["--affected", "HEAD"]);
    assert!(new.contains("ok    a new one"), "{new}");
    assert!(!new.contains("a fee"), "{new}");
    let _ = std::fs::remove_dir_all(&dir);
}
