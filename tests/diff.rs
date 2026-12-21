//! `ayu diff`: behavior changes between two versions, proved with Z3.
//! Without the `z3` command these tests pass without checking anything.

use ayu::diff::{Change, compare};

fn has_z3() -> bool {
    std::process::Command::new("z3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn changes(old: &str, new: &str) -> Vec<(String, Change)> {
    let (old, new) = (ayu::check(old).unwrap(), ayu::check(new).unwrap());
    compare(&old, &new)
        .unwrap()
        .into_iter()
        .map(|e| (e.func, e.change))
        .collect()
}

fn of(cs: &[(String, Change)], f: &str) -> Change {
    cs.iter()
        .find(|(n, _)| n == f)
        .map(|(_, c)| c.clone())
        .unwrap_or_else(|| panic!("no {f} in {cs:?}"))
}

#[test]
fn refactorings_are_the_same_and_bugs_are_found() {
    if !has_z3() {
        return;
    }
    let old = "
fn abs(x: Int) -> Int = if x < 0 { 0 - x } else { x }
fn max(a: Int, b: Int) -> Int = if a > b { a } else { b }
fn sign(x: Int) -> Int = if x > 0 { 1 } else if x < 0 { -1 } else { 0 }
fn ratio(a: Int, b: Int) -> Int = a / b
fn twice(x: Int) -> Int = abs(x) + abs(x)
fn gone(x: Int) -> Int = x
pub fn main() with Stdio { print(abs(1) + max(1, 2) + sign(3) + ratio(4, 2) + twice(1) + gone(1)) }
";
    let new = "
fn abs(x: Int) -> Int = if x >= 0 { x } else { -x }
fn max(a: Int, b: Int) -> Int = if a >= b { a } else { b }
fn sign(x: Int) -> Int = if x >= 0 { 1 } else { -1 }
fn ratio(a: Int, b: Int) -> Int = if b == 0 { 0 } else { a / b }
fn twice(x: Int) -> Int = 2 * abs(x)
fn added(x: Int) -> Int = x
pub fn main() with Stdio { print(abs(1) + max(1, 2) + sign(3) + ratio(4, 2) + twice(1) + added(1)) }
";
    let cs = changes(old, new);
    assert_eq!(of(&cs, "abs"), Change::Same);
    assert_eq!(of(&cs, "max"), Change::Same);
    assert_eq!(of(&cs, "twice"), Change::Same);
    let Change::Different { args, old, new } = of(&cs, "sign") else {
        panic!("{cs:?}")
    };
    assert_eq!(args, [("x".to_string(), "0".to_string())]);
    assert_eq!((old.as_str(), new.as_str()), ("returns 0", "returns 1"));
    // The old version fails where the new one returns.
    let Change::Different { args, old, new } = of(&cs, "ratio") else {
        panic!("{cs:?}")
    };
    assert_eq!(args[1], ("b".to_string(), "0".to_string()));
    assert_eq!((old.as_str(), new.as_str()), ("fails", "returns 0"));
    assert_eq!(of(&cs, "added"), Change::Added);
    assert_eq!(of(&cs, "gone"), Change::Removed);
    assert!(matches!(of(&cs, "main"), Change::Unchecked(_)));
    // Nothing from the prelude.
    assert!(cs.iter().all(|(n, _)| !n.starts_with("Eq.")), "{cs:?}");
}

#[test]
fn signatures_and_contracts_are_reported() {
    if !has_z3() {
        return;
    }
    let old = "
fn f(x: Int) -> Int = x + 1
fn g(x: Int) -> Int
  requires x > 0
= x
pub fn main() -> Int = f(1) + g(1)
";
    let new = "
fn f(x: Int, y: Int) -> Int = x + y
fn g(x: Int) -> Int
  requires x >= 0
= x
pub fn main() -> Int = f(1, 1) + g(1)
";
    let cs = changes(old, new);
    assert_eq!(
        of(&cs, "f"),
        Change::Signature(
            "fn f(x: Int) -> Int".into(),
            "fn f(x: Int, y: Int) -> Int".into()
        )
    );
    let Change::Contract { old, new, body } = of(&cs, "g") else {
        panic!("{cs:?}")
    };
    assert_eq!(
        (old.as_str(), new.as_str()),
        ("requires x > 0", "requires x >= 0")
    );
    assert_eq!(*body, Change::Same);
    // `main` calls `f`, whose signature changed, so its body differs in
    // what it calls: compared, it is different only if the results can be.
    assert!(!matches!(of(&cs, "main"), Change::Added | Change::Removed));
}

#[test]
fn callees_are_shared_only_with_the_same_contract() {
    if !has_z3() {
        return;
    }
    // Were `one` shared, its two contracts together would be false, and
    // anything would follow from them: `user` would be "the same".
    let old = "
fn one() -> Int
  ensures result == 1
= 1
fn user() -> Int = one()
pub fn main() -> Int = user()
";
    let new = "
fn one() -> Int
  ensures result == 2
= 2
fn user() -> Int = one()
pub fn main() -> Int = user()
";
    let cs = changes(old, new);
    assert!(
        matches!(of(&cs, "user"), Change::Different { .. }),
        "{cs:?}"
    );
    assert!(matches!(of(&cs, "one"), Change::Contract { .. }), "{cs:?}");
}

#[test]
fn the_command_compares_with_a_git_revision() {
    if !has_z3() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("ayu-diff-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("app")).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(&dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    let main = dir.join("app").join("main.ayu");
    std::fs::write(
        &main,
        "fn sign(x: Int) -> Int = if x > 0 { 1 } else if x < 0 { -1 } else { 0 }\npub fn main() -> Int = sign(2)\n",
    )
    .unwrap();
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "first"]);
    std::fs::write(
        &main,
        "fn sign(x: Int) -> Int = if x >= 0 { 1 } else { -1 }\npub fn main() -> Int = sign(2)\n",
    )
    .unwrap();
    let run = |args: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(args)
            .current_dir(dir.join("app"))
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let (ok, out, err) = run(&["diff", "HEAD"]);
    assert!(ok, "{err}");
    assert_eq!(
        out,
        "different: 'sign' when x = 0: the old version returns 0, the new one returns 1\ndiff HEAD..working tree: 1 different, 1 same\n"
    );
    let (ok, out, _) = run(&["diff", "HEAD", "main.ayu", "--json"]);
    assert!(ok);
    assert!(
        out.starts_with(
            r#"[{"function":"sign","change":"different","arguments":[{"name":"x","value":"0"}]"#
        ),
        "{out}"
    );
    let (ok, _, err) = run(&["diff", "no-such-rev"]);
    assert!(
        !ok && err.contains("'no-such-rev' is not a revision"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn approximations_do_not_make_differences() {
    if !has_z3() {
        return;
    }
    let src = "
fn trimmed(s: String) -> Int = s.len() - s.trim().len()
fn label(n: Int) -> String = \"n=${n}\"
fn sum_to(n: Int) -> Int {
  var i = 0
  var s = 0
  while i < n { i = i + 1; s = s + i }
  s
}
pub fn main() -> Int = trimmed(\" a\") + label(1).len() + sum_to(3)
";
    let cs = changes(src, src);
    // The same string operations on the same values give the same results.
    assert_eq!(of(&cs, "trimmed"), Change::Same);
    assert_eq!(of(&cs, "label"), Change::Same);
    // Past a loop the verifier knows only the invariants: it cannot tell,
    // and says so rather than report a difference.
    assert!(
        matches!(of(&cs, "sum_to"), Change::Same | Change::Unchecked(_)),
        "{cs:?}"
    );
    assert!(
        cs.iter()
            .all(|(_, c)| !matches!(c, Change::Different { .. })),
        "{cs:?}"
    );
}

#[test]
fn the_same_array_literal_is_the_same_value() {
    if !has_z3() {
        return;
    }
    // `size` is a call: compared on its own, and the same function of its
    // argument in both versions. The literals must then be the same term,
    // elements past their length included, and the range kept of an
    // `Array[Int]` literal must be declared.
    let src = "
fn size(xs: Array[Int]) -> Int = xs.len()
fn none() -> Int = size([])
fn two() -> Int = size([1, 2])
pub fn main() -> Int = none() + two()
";
    let cs = changes(src, src);
    assert_eq!(of(&cs, "none"), Change::Same, "{cs:?}");
    assert_eq!(of(&cs, "two"), Change::Same, "{cs:?}");
}

#[test]
fn a_standard_package_is_compared_with_its_older_version() {
    if !has_z3() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("ayu-diff-std-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let pkg = dir.join("src").join("std").join("base64");
    std::fs::create_dir_all(&pkg).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(&dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    // The package as the compiler has it, with a function it does not have:
    // found different only if the older version is read from the revision.
    let (_, text) = ayu::package::std_files("std/base64").unwrap()[0];
    let file = pkg.join("base64.ayu");
    std::fs::write(&file, format!("{text}\nfn probe(x: Int) -> Int = x\n")).unwrap();
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "first"]);
    std::fs::write(&file, format!("{text}\nfn probe(x: Int) -> Int = x + 1\n")).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["diff", "HEAD", "src/std/base64"])
        .current_dir(&dir)
        .output()
        .unwrap();
    let (stdout, stderr) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    assert!(out.status.success(), "{stderr}");
    assert!(
        stdout.contains("different: 'std/base64:probe' when x = "),
        "{stdout}"
    );
    assert!(
        stdout.contains("diff HEAD..working tree: 1 different"),
        "{stdout}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn provenance_is_not_behavior() {
    if !has_z3() {
        return;
    }
    // A note, a `?` more or a line moved changes only what a log line
    // shows of an error (SPEC §5), not any value: the versions are the same.
    let old = "
fn digit(s: String) -> Result[Int, String] = match s.to_int() {
  Some(n) => Ok(n)
  None => Err(\"not a number\")
}
fn twice(s: String) -> Result[Int, String] {
  let n = digit(s)?
  Ok(n + n)
}
pub fn main() -> Int = twice(\"2\").unwrap_or(0)
";
    let new = "

fn digit(s: String) -> Result[Int, String] = match s.to_int() {
  Some(n) => Ok(n)
  None => Err(\"not a number\")
}
fn twice(s: String) -> Result[Int, String] {
  let n = digit(s).note(t\"reading ${s}\")?
  Ok(n + n)
}
pub fn main() -> Int = twice(\"2\").unwrap_or(0)
";
    let cs = changes(old, new);
    assert_eq!(of(&cs, "digit"), Change::Same);
    assert_eq!(of(&cs, "twice"), Change::Same, "{cs:?}");
}

// An overflow fails, as a division by zero does; wrapping on purpose does not.
#[test]
fn an_overflow_is_a_failure() {
    if !has_z3() {
        return;
    }
    let old = "
fn inc(x: Int) -> Int = x + 1 - 1
fn hash(x: Int) -> Int = x.wrapping_add(1).wrapping_sub(1)
";
    let new = "
fn inc(x: Int) -> Int = x
fn hash(x: Int) -> Int = x
";
    let cs = changes(old, new);
    let Change::Different { args, old, new } = of(&cs, "inc") else {
        panic!("{cs:?}")
    };
    assert_eq!(args, [("x".to_string(), "9223372036854775807".to_string())]);
    assert_eq!(
        (old.as_str(), new.as_str()),
        ("fails", "returns 9223372036854775807")
    );
    assert_eq!(of(&cs, "hash"), Change::Same);
}

// Bit operations are compared exactly, and a shift by an amount outside 0 to
// 63 is a failure, as an overflow is.
#[test]
fn bit_operations_are_exact_and_a_bad_shift_fails() {
    if !has_z3() {
        return;
    }
    let old = "
fn low(x: Int) -> Int = x % 256
fn mask(x: Int, k: Int) -> Int = x.bit_xor(k).bit_xor(k).bit_or(4).bit_and(4)
fn half(x: Int) -> Int = x / 2
fn scale(x: Int, n: Int) -> Int = x.shift_left(n)
";
    let new = "
fn low(x: Int) -> Int = x.bit_and(255)
fn mask(x: Int, k: Int) -> Int = 4
fn half(x: Int) -> Int = x.shift_right(1)
fn scale(x: Int, n: Int) -> Int = x.shift_left(n.bit_and(63))
";
    let cs = changes(old, new);
    assert_eq!(of(&cs, "mask"), Change::Same, "{cs:?}");
    // `%` keeps the sign; the mask does not.
    let Change::Different { old, new, .. } = of(&cs, "low") else {
        panic!("{cs:?}")
    };
    assert_ne!(old, new);
    // `/` rounds toward zero, `shift_right` toward negative infinity.
    let Change::Different { args, .. } = of(&cs, "half") else {
        panic!("{cs:?}")
    };
    assert!(args[0].1.starts_with('-'), "{args:?}");
    let Change::Different { old, new, .. } = of(&cs, "scale") else {
        panic!("{cs:?}")
    };
    assert_eq!(old, "fails", "{new}");
}
