//! `ayu certificate`: a change's evidence, from `compat`, `diff` and `test`
//! run on two versions of a project in a git repository.

use std::path::Path;

fn has_z3() -> bool {
    std::process::Command::new("z3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}

fn certificate(dir: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("certificate")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn a_change_is_certified_from_its_api_behavior_and_tests() {
    let dir = std::env::temp_dir().join(format!("ayu-certificate-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let main = dir.join("main.ayu");
    let v1 = r#"
pub fn fee(x: Int) -> Int = x / 10
fn twice(x: Int) -> Int = x + x
fn last(b: Bytes) -> Int = b.fold(-1, fn(n: Int, x: Int) -> Int { x })
pub fn main() with Stdio {
  print("token-out-1")
  print(fee(100) + twice(1) + last(Bytes.new()))
}
test "fees" {
  assert_eq(fee(20), 2)
}
test "a secret in the output" with Stdio {
  print("token-1234")
  assert_eq(twice(2), 4)
}
"#;
    std::fs::write(&main, v1).unwrap();
    git(&dir, &["init", "-q"]);
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "first"]);
    git(&dir, &["tag", "v1.0.0"]);
    // A run of it, recorded: replayed on the new version.
    std::fs::create_dir_all(dir.join("recordings")).unwrap();
    let recorded = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", "main.ayu", "--record=recordings/run.ayurec"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(recorded.status.success(), "{recorded:?}");

    // Nothing changed: the same, and --strict passes.
    let (code, out, err) = certificate(&dir, &["--strict"]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.starts_with("## Change certificate\n\n`.`: `v1.0.0` against the working tree. It found no difference of behavior.\n"), "{out}");
    assert!(
        out.contains("\n### API (`ayu compat`)\n\n0 changed, 2 unchanged; needs a patch bump.\n"),
        "{out}"
    );
    assert!(
        out.contains("\n### Tests (`ayu test`)\n\n2 with the same result and output, 0 changed.\n"),
        "{out}"
    );
    assert!(
        out.ends_with("- `recordings/run.ayurec`: the same outcome as recorded\n"),
        "{out}"
    );

    // A refactoring of `twice`, a change of `fee` past 1000, and a test whose
    // output changes.
    let v2 = r#"
pub fn fee(x: Int) -> Int = if x >= 1000 { x / 10 - 1 } else { x / 10 }
fn twice(x: Int) -> Int = 2 * x
fn last(b: Bytes) -> Int = if b.len() == 0 { -1 } else { b.at(b.len() - 1) }
pub fn main() with Stdio {
  print("token-out-2")
  print(fee(100) + twice(1) + last(Bytes.new()))
}
test "fees" {
  assert_eq(fee(20), 2)
}
test "a secret in the output" with Stdio {
  print("token-5678")
  assert_eq(twice(2), 4)
}
"#;
    std::fs::write(&main, v2).unwrap();
    let (code, out, err) = certificate(&dir, &[]);
    assert_eq!(code, Some(0), "it reports: {out}{err}");
    assert!(out.contains("It found differences, listed below."), "{out}");
    assert!(
        out.contains("- \"a secret in the output\": its output changed\n"),
        "{out}"
    );
    // Where a recorded run differs, never what it printed.
    assert!(
        out.ends_with("- `recordings/run.ayurec`: the output differs from line 1\n"),
        "{out}"
    );
    // Never a test's output: a certificate goes in a pull request.
    assert!(!out.contains("token-"), "{out}");
    // `last`, which the solver does not compare, on the call the recorded
    // run makes, replayed on the new version.
    assert!(
        out.contains("inputs: 'last': the same on 1 recorded inputs"),
        "{out}"
    );
    assert!(
        out.contains("**Work** (the instructions the tests ran"),
        "{out}"
    );
    // The functions in the changed lines first, `main` among them.
    assert!(
        out.contains("\nThe functions in the changed lines:\n\n```\n"),
        "{out}"
    );
    assert!(out.contains("\nnot compared: 'main': "), "{out}");
    if has_z3() {
        assert!(
            out.contains("1 the same (proved), 1 different, "),
            "twice the same, fee different: {out}"
        );
        assert!(out.contains("different: 'fee'"), "{out}");
    }
    // Nothing of the standard packages, nor of this machine's directories.
    assert!(!out.contains("'std/"), "{out}");
    assert!(!out.contains("ayu-diff-"), "{out}");

    let (code, _, _) = certificate(&dir, &["--strict"]);
    assert_eq!(code, Some(1));

    let (code, out, err) = certificate(&dir, &["v1.0.0", "--json"]);
    assert_eq!(code, Some(0), "{err}");
    assert!(
        out.starts_with(r#"{"program":".","old":"v1.0.0","new":null,"api":{"old":"v1.0.0","#),
        "{out}"
    );
    assert!(
        out.contains(
            r#""changed":[{"test":"a secret in the output","what":"its output changed"}]"#
        ),
        "{out}"
    );
    assert!(
        out.trim_end().ends_with(
            r#","recordings":[{"recording":"recordings/run.ayurec","same":false,"summary":"the output differs from line 1"}],"differs":true}"#
        ),
        "{out}"
    );
    assert!(!out.contains("token-"), "{out}");

    let (code, _, err) = certificate(&dir, &["no-such-rev"]);
    assert_ne!(code, Some(0));
    assert!(err.contains("'no-such-rev' is not a revision"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}
