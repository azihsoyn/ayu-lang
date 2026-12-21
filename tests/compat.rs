//! `ayu compat`: whether a new version of the public API still serves the
//! callers of an old one. Contracts are compared with Z3; without the `z3`
//! command the tests that need it pass without checking anything.

use ayu::compat::{Bump, Entry, Verdict, Version, allows, compare, needed, next};
use ayu::module::Version as Semver;

fn has_z3() -> bool {
    std::process::Command::new("z3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn changes(old: &str, new: &str) -> Vec<Entry> {
    let old = Version::of_text(old).unwrap();
    let new = Version::of_text(new).unwrap();
    compare(&old, &new).unwrap().entries
}

/// The entries about `item`.
fn of<'a>(es: &'a [Entry], item: &str) -> Vec<&'a Entry> {
    es.iter().filter(|e| e.item == item).collect()
}

/// The one entry about `item`.
fn one<'a>(es: &'a [Entry], item: &str) -> &'a Entry {
    match of(es, item).as_slice() {
        [e] => e,
        other => panic!("{item}: {other:?} in {es:?}"),
    }
}

#[test]
fn a_stronger_precondition_is_breaking_with_the_input_it_refuses() {
    if !has_z3() {
        return;
    }
    let old = "
pub fn take(n: Int) -> Int
  requires n >= 0
= n
pub fn loosen(n: Int) -> Int
  requires n > 0
= n
";
    let new = "
pub fn take(n: Int) -> Int
  requires n > 0
= n
pub fn loosen(n: Int) -> Int
  requires n >= 0
= n
";
    let es = changes(old, new);
    let e = one(&es, "fn take");
    assert_eq!(e.verdict, Verdict::Breaking, "{e:?}");
    assert!(e.reason.starts_with("requires more"), "{e:?}");
    assert_eq!(e.example, [("n".to_string(), "0".to_string())]);
    assert_eq!(
        e.describe(),
        "breaking: fn take: requires more: a call the old version accepted is refused (requires n >= 0 -> requires n > 0); e.g. when n = 0"
    );
    let e = one(&es, "fn loosen");
    assert_eq!(e.verdict, Verdict::Compatible, "{e:?}");
}

#[test]
fn a_weaker_postcondition_is_breaking() {
    if !has_z3() {
        return;
    }
    let old = "
pub fn abs(x: Int) -> Int
  ensures result >= 0
= if x < 0 { 0 - x } else { x }
pub fn pos(x: Int) -> Int
  requires x > 0
  ensures result >= 0
= x
";
    let new = "
pub fn abs(x: Int) -> Int
  ensures result >= 0 - 1
= if x < 0 { 0 - x } else { x }
pub fn pos(x: Int) -> Int
  requires x > 0
  ensures result > 0
= x
";
    let es = changes(old, new);
    let e = one(&es, "fn abs");
    assert_eq!(e.verdict, Verdict::Breaking, "{e:?}");
    assert!(e.reason.starts_with("promises less"), "{e:?}");
    assert_eq!(e.example.last().unwrap(), &("result".into(), "-1".into()));
    // A stronger promise is compatible.
    assert_eq!(one(&es, "fn pos").verdict, Verdict::Compatible);
}

#[test]
fn labels_are_part_of_the_signature() {
    let old = "
pub fn clamp(x: Int, *, low: Int, high: Int) -> Int = x
pub fn added(x: Int, *, low: Int) -> Int = x
pub fn removed(x: Int, *, low: Int, high: Int) -> Int = x
pub fn now_labelled(x: Int, low: Int) -> Int = x
pub fn renamed_positional(x: Int, *, low: Int) -> Int = x
";
    let new = "
pub fn clamp(x: Int, *, min: Int, high: Int) -> Int = x
pub fn added(x: Int, *, low: Int, high: Int) -> Int = x
pub fn removed(x: Int, *, low: Int) -> Int = x
pub fn now_labelled(x: Int, *, low: Int) -> Int = x
pub fn renamed_positional(value: Int, *, low: Int) -> Int = value
";
    let es = changes(old, new);
    assert_eq!(
        one(&es, "fn clamp").describe(),
        "breaking: fn clamp: labels changed: low: high: -> min: high:; every call that writes them must change"
    );
    assert_eq!(
        one(&es, "fn added").reason,
        "labels changed: low: -> low: high:; every call that writes them must change"
    );
    assert_eq!(one(&es, "fn removed").verdict, Verdict::Breaking);
    assert_eq!(
        one(&es, "fn now_labelled").reason,
        "labels changed: (none) -> low:; every call that writes them must change"
    );
    // No call writes the name of a positional parameter.
    assert!(of(&es, "fn renamed_positional").is_empty(), "{es:?}");
}

#[test]
fn capabilities_signatures_and_removals() {
    let old = "
pub fn fetch(url: String) -> Int = url.len()
pub fn log_it(s: String) with Stdio { print(s) }
pub fn width(x: Int) -> Int = x
pub fn gone() -> Int = 1
pub fn hidden() -> Int = 2
fn private_one() -> Int = 3
pub fn generic[T](x: T) -> T = x
";
    let new = "
pub fn fetch(url: String) -> Int with Net = url.len()
pub fn log_it(s: String) { }
pub fn width(x: Int, y: Int) -> Int = x + y
fn hidden() -> Int = 2
pub fn added() -> Int = 4
pub fn generic[U](y: U) -> U = y
";
    let es = changes(old, new);
    let e = one(&es, "fn fetch");
    assert_eq!(e.verdict, Verdict::Breaking);
    assert!(e.reason.starts_with("needs capability Net"), "{e:?}");
    let e = one(&es, "fn log_it");
    assert_eq!(e.verdict, Verdict::Compatible);
    assert_eq!(e.reason, "no longer needs capability Stdio");
    let e = one(&es, "fn width");
    assert_eq!(e.verdict, Verdict::Breaking);
    assert_eq!(
        e.reason,
        "signature changed: fn width(x: Int) -> Int -> fn width(x: Int, y: Int) -> Int"
    );
    assert_eq!(
        one(&es, "fn gone").describe(),
        "breaking: fn gone: removed (or renamed)"
    );
    assert_eq!(one(&es, "fn hidden").reason, "no longer public");
    assert_eq!(
        one(&es, "fn added").describe(),
        "compatible: fn added: added"
    );
    // Renaming a parameter or a type parameter changes nothing callers see.
    assert!(of(&es, "fn generic").is_empty(), "{es:?}");
    assert!(of(&es, "fn private_one").is_empty(), "{es:?}");
}

#[test]
fn structs_and_enums() {
    let old = "
pub struct Point derives Eq { x: Int, y: Int }
pub opaque struct Token { id: Int }
pub struct Handle { id: Int, private secret: Int }
pub enum Shape { Circle(Int), Square(Int) }
pub opaque enum Mode { Fast, Slow }
pub enum Kept derives Eq, Show { A, B }
";
    let new = "
pub struct Point { x: Int, y: Int, z: Int }
pub opaque struct Token { id: Int, scope: String }
pub struct Handle { id: Int, private secret: Int, private more: Int }
pub enum Shape { Circle(Int), Square(Int), Triangle(Int) }
pub opaque enum Mode { Fast, Slow, Auto }
pub enum Kept derives Eq, Show { A, B }
";
    let es = changes(old, new);
    let point = of(&es, "struct Point");
    assert!(
        point
            .iter()
            .any(|e| e.verdict == Verdict::Breaking && e.reason == "no longer derives Eq"),
        "{point:?}"
    );
    assert!(
        point
            .iter()
            .any(|e| e.verdict == Verdict::Breaking && e.reason.starts_with("field 'z' added")),
        "{point:?}"
    );
    let e = one(&es, "struct Token");
    assert_eq!(e.verdict, Verdict::Compatible, "{e:?}");
    assert!(e.reason.contains("opaque"), "{e:?}");
    // Other packages could not build a Handle: it has a private field.
    assert_eq!(one(&es, "struct Handle").verdict, Verdict::Compatible);
    let e = one(&es, "enum Shape");
    assert_eq!(e.verdict, Verdict::Breaking);
    assert!(e.reason.starts_with("variant 'Triangle' added"), "{e:?}");
    assert_eq!(one(&es, "enum Mode").verdict, Verdict::Compatible);
    assert!(of(&es, "enum Kept").is_empty(), "{es:?}");
}

#[test]
fn what_the_solver_cannot_decide_is_unknown() {
    if !has_z3() {
        return;
    }
    // The contracts call a function whose body may differ between the
    // versions: the solver sees only its contract, so it cannot refute.
    let old = "
fn small(x: Int) -> Bool = x < 10
pub fn f(x: Int) -> Int
  requires small(x)
= x
";
    let new = "
fn small(x: Int) -> Bool = x < 10
pub fn f(x: Int) -> Int
  requires small(x) && x > 0
= x
";
    let es = changes(old, new);
    let e = one(&es, "fn f");
    assert_eq!(e.verdict, Verdict::Unknown, "{e:?}");
    // A generic function has no instance for the solver.
    let es = changes(
        "pub fn id[T](x: T, n: Int) -> T\n  requires n > 0\n= x\n",
        "pub fn id[T](x: T, n: Int) -> T\n  requires n > 1\n= x\n",
    );
    assert_eq!(one(&es, "fn id").verdict, Verdict::Unknown);
}

#[test]
fn semver() {
    let v = |s: &str| Semver::parse(s).unwrap();
    assert_eq!(allows(v("v1.2.3"), v("v2.0.0")), Some(Bump::Major));
    assert_eq!(allows(v("v1.2.3"), v("v1.3.0")), Some(Bump::Minor));
    assert_eq!(allows(v("v1.2.3"), v("v1.2.4")), Some(Bump::Patch));
    assert_eq!(allows(v("v1.2.3"), v("v1.2.3")), None);
    // Before 1.0, a minor bump may break and a patch bump may add.
    assert_eq!(allows(v("v0.3.1"), v("v0.4.0")), Some(Bump::Major));
    assert_eq!(allows(v("v0.3.1"), v("v0.3.2")), Some(Bump::Minor));
    assert_eq!(next(v("v1.2.3"), Bump::Major), v("v2.0.0"));
    assert_eq!(next(v("v0.3.1"), Bump::Major), v("v0.4.0"));
    assert_eq!(next(v("v1.2.3"), Bump::Minor), v("v1.3.0"));
    let report = |old: &str, new: &str| {
        compare(
            &Version::of_text(old).unwrap(),
            &Version::of_text(new).unwrap(),
        )
        .unwrap()
    };
    let same = report("pub fn f() -> Int = 1", "pub fn f() -> Int = 2");
    assert_eq!(needed(&same, false), Bump::Patch);
    assert_eq!(same.unchanged, 1);
    let added = report(
        "pub fn f() -> Int = 1",
        "pub fn f() -> Int = 1\npub fn g() -> Int = 1",
    );
    assert_eq!(needed(&added, false), Bump::Minor);
    let removed = report(
        "pub fn f() -> Int = 1\npub fn g() -> Int = 1",
        "pub fn f() -> Int = 1",
    );
    assert_eq!(needed(&removed, false), Bump::Major);
}

#[test]
fn the_command_checks_the_bump_between_tags() {
    let dir = std::env::temp_dir().join(format!("ayu-compat-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("lib")).unwrap();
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
    let main = dir.join("lib").join("lib.ayu");
    std::fs::write(
        &main,
        "pub fn f(x: Int) -> Int = x\npub fn g() -> Int = 1\n",
    )
    .unwrap();
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "first"]);
    git(&["tag", "v1.2.0"]);
    // A breaking change, released as a minor version.
    std::fs::write(
        &main,
        "pub fn f(x: Int) -> Int with Net = x\npub fn h() -> Int = 1\n",
    )
    .unwrap();
    git(&["commit", "-q", "-am", "second"]);
    git(&["tag", "v1.3.0"]);
    let run = |args: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(args)
            .current_dir(dir.join("lib"))
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let (code, out, err) = run(&["compat", "v1.2.0", "v1.3.0"]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(
        out.starts_with(
            "breaking: fn f: needs capability Net: every caller must declare it, and its capability budget allow it\n\
             breaking: fn g: removed (or renamed)\n\
             compatible: fn h: added\n\
             compat v1.2.0..v1.3.0: 2 breaking, 1 compatible, 0 unknown, 0 unchanged\n\
             needs a major bump (next: v2.0.0)\n\
             v1.2.0 -> v1.3.0 is a minor bump: a breaking change needs a major one\n\
             not checked: "
        ),
        "{out}"
    );
    // Released as a major version, it passes.
    let (code, _, err) = run(&["compat", "v1.2.0", "--as", "v2.0.0"]);
    assert_eq!(code, Some(0), "{err}");
    // By default the old version is the latest tag; nothing changed since.
    let (code, out, err) = run(&["compat", "--json"]);
    assert_eq!(code, Some(0), "{err}");
    assert!(
        out.starts_with(
            r#"{"old":"v1.3.0","new":"working tree","changes":[],"unchanged":2,"needs":"patch","bump":null,"ok":true,"#
        ),
        "{out}"
    );
    let (code, _, err) = run(&["compat", "no-such-rev"]);
    assert_ne!(code, Some(0));
    assert!(err.contains("'no-such-rev' is not a revision"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_standard_package_is_compared_with_its_older_version() {
    let dir = std::env::temp_dir().join(format!("ayu-compat-std-{}", std::process::id()));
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
    // The package as the compiler has it, with a public function it does
    // not have: found only if each version is read from its own files.
    let (_, text) = ayu::package::std_files("std/base64").unwrap()[0];
    let file = pkg.join("base64.ayu");
    std::fs::write(&file, format!("{text}\npub fn probe(x: Int) -> Int = x\n")).unwrap();
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "first"]);
    // No longer public, and one more added.
    std::fs::write(
        &file,
        format!("{text}\nfn probe(x: Int) -> Int = x\npub fn added() -> Int = 1\n"),
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["compat", "HEAD", "src/std/base64"])
        .current_dir(&dir)
        .output()
        .unwrap();
    let (stdout, stderr) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    assert!(
        stdout.starts_with(
            "breaking: fn probe: no longer public\n\
             compatible: fn added: added\n\
             compat HEAD..working tree: 1 breaking, 1 compatible, 0 unknown,"
        ),
        "{stdout}{stderr}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
