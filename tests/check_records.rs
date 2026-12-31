//! `ayu check` keeps which functions passed (`src/checked.rs`) and leaves
//! their bodies out the next time. What it says must be what a check of
//! everything says: each test here changes a program after a check that
//! passed, and compares the check that has the records with one that has
//! none (`AYU_NO_CACHE`). The changes are the ones build systems that keep
//! results have got wrong: a caller kept after its callee's signature
//! changed, a result kept for another file's function at the same line, a
//! failure remembered as a pass.
use std::path::{Path, PathBuf};
use std::process::Command;

const MAIN: &str = r#"import "shapes"

struct Account {
  owner: String
  balance: Int
}

enum Kind {
  Open
  Closed
}

const limit: Int = 100

trait Named {
  fn label(self) -> String
}

impl Named for Account {
  fn label(self) -> String = self.owner
}

fn first[T](items: Array[T], or: T) -> T {
  if items.len() > 0 { items.at(0) } else { or }
}

fn deposit(a: Account, n: Int) -> Account {
  Account { owner: a.owner, balance: a.balance + n }
}

fn within(a: Account) -> Bool = a.balance <= limit

fn kind(a: Account) -> Kind {
  if a.balance > 0 { Open } else { Closed }
}

fn total(xs: Array[Int]) -> Int {
  var sum = 0
  for x in xs {
    sum = sum + x
  }
  sum
}

fn report(a: Account) -> String {
  let most = first([a.balance, total([1, 2])], 0)
  a.label() + ": " + most.to_string() + " " + shapes.area(2, 3).to_string()
}

pub fn main() with Stdio {
  let a = deposit(Account { owner: "a", balance: 1 }, 2)
  if within(a) {
    print(report(a))
  }
  match kind(a) {
    Open => print("open")
    Closed => print("closed")
  }
}

test "a deposit adds" {
  assert_eq(deposit(Account { owner: "a", balance: 1 }, 2).balance, 3)
}
"#;

const SHAPES: &str = r#"pub fn area(w: Int, h: Int) -> Int {
  w * h
}

pub fn side(w: Int) -> Int {
  w
}
"#;

/// A program of its own in a directory of its own, and a home for its
/// records.
struct Project {
    dir: PathBuf,
}

impl Project {
    fn new(name: &str) -> Project {
        let dir =
            std::env::temp_dir().join(format!("ayu-check-records-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("shapes")).unwrap();
        let p = Project { dir };
        p.write("main.ayu", MAIN);
        p.write("shapes/shapes.ayu", SHAPES);
        p
    }

    fn write(&self, file: &str, text: &str) {
        std::fs::write(self.dir.join(file), text).unwrap();
    }

    /// `ayu check`, with the records or without: whether it passed, what it
    /// printed, and how many bodies it said it left out.
    fn check(&self, records: bool) -> (bool, String, usize) {
        let mut c = Command::new(env!("CARGO_BIN_EXE_ayu"));
        c.arg("check")
            .arg(self.dir.join("main.ayu"))
            .env("AYU_HOME", self.dir.join("home"))
            .env("AYU_TIMINGS", "1")
            .env_remove("AYU_NO_CACHE");
        if !records {
            c.env("AYU_NO_CACHE", "1");
        }
        let out = c.output().unwrap();
        let mut said = String::from_utf8_lossy(&out.stdout).into_owned();
        let mut left_out = 0;
        for line in String::from_utf8_lossy(&out.stderr).lines() {
            match line.strip_prefix("timing: ") {
                Some(t) if t.contains("bodies left out") => {
                    left_out = t.split(' ').next().unwrap().parse().unwrap();
                }
                Some(_) => {}
                None => {
                    said.push_str(line);
                    said.push('\n');
                }
            }
        }
        (out.status.success(), said, left_out)
    }

    /// A check that passes and keeps its records.
    fn passes(&self) {
        let (ok, said, _) = self.check(true);
        assert!(ok, "{said}");
    }

    /// After `file` becomes `text`: what the check with the records says,
    /// which is what the check without them says.
    fn after(&self, file: &str, text: &str) -> (bool, String, usize) {
        self.write(file, text);
        let with = self.check(true);
        let without = self.check(false);
        assert_eq!((with.0, &with.1), (without.0, &without.1));
        assert_eq!(without.2, 0, "a check without records leaves nothing out");
        with
    }

    fn records(&self) -> Vec<PathBuf> {
        let dir = self.dir.join("home/cache/checked");
        std::fs::read_dir(dir)
            .map(|d| d.map(|e| e.unwrap().path()).collect())
            .unwrap_or_default()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn changed(text: &str, from: &str, to: &str) -> String {
    assert_eq!(text.matches(from).count(), 1, "{from}");
    text.replace(from, to)
}

fn exists(p: &Path) -> bool {
    p.exists()
}

#[test]
fn a_second_check_leaves_the_bodies_out_and_says_the_same() {
    let p = Project::new("same");
    let first = p.check(true);
    assert!(first.0, "{}", first.1);
    assert_eq!(first.2, 0);
    assert_eq!(p.records().len(), 1);
    let second = p.after("main.ayu", MAIN);
    assert!(second.0);
    assert_eq!(second.1, first.1);
    // Every function that is not generic, a test, or a trait's.
    assert!(second.2 >= 9, "{} left out", second.2);
}

#[test]
fn a_change_to_one_body_checks_that_body() {
    let p = Project::new("body");
    p.passes();
    let wrong = changed(MAIN, "  sum\n}", "  sum + \"x\"\n}");
    let (ok, said, left_out) = p.after("main.ayu", &wrong);
    assert!(!ok);
    assert!(said.contains(":42:"), "{said}");
    assert!(left_out >= 8, "{left_out} left out");
    // The failure is not kept as a pass: the same text fails again.
    let (ok, _, _) = p.after("main.ayu", &wrong);
    assert!(!ok);
    // And back: the first text's functions passed, and still have.
    let (ok, said, _) = p.after("main.ayu", MAIN);
    assert!(ok, "{said}");
}

#[test]
fn a_changed_signature_checks_the_callers_that_did_not_change() {
    let p = Project::new("signature");
    p.passes();
    // `report` and `main` are as they were; what they call is not.
    for (from, to) in [
        (
            "fn total(xs: Array[Int]) -> Int {",
            "fn total(xs: Array[Int]) -> String {",
        ),
        (
            "fn deposit(a: Account, n: Int)",
            "fn deposit(a: Account, n: Int, more: Int)",
        ),
        (
            "fn within(a: Account) -> Bool = a.balance <= limit",
            "fn within(a: Account) -> Int = a.balance",
        ),
    ] {
        let (ok, said, left_out) = p.after("main.ayu", &changed(MAIN, from, to));
        assert!(!ok, "{from}: {said}");
        assert_eq!(left_out, 0, "{from}");
    }
}

#[test]
fn a_changed_type_checks_the_functions_that_read_it() {
    let p = Project::new("type");
    p.passes();
    for (from, to) in [
        ("  balance: Int\n", "  balance: String\n"),
        ("  balance: Int\n", "  amount: Int\n"),
        ("  Closed\n}", "  Closed\n  Frozen\n}"),
        ("const limit: Int = 100", "const limit: String = \"100\""),
        (
            "  fn label(self) -> String = self.owner",
            "  fn label(self) -> Int = self.balance",
        ),
    ] {
        let (ok, said, left_out) = p.after("main.ayu", &changed(MAIN, from, to));
        assert!(!ok, "{from}: {said}");
        assert_eq!(left_out, 0, "{from}");
    }
}

#[test]
fn a_changed_generic_body_is_checked_for_the_callers_that_did_not_change() {
    let p = Project::new("generic");
    p.passes();
    let wrong = changed(
        MAIN,
        "{ items.at(0) } else { or }",
        "{ items.at(0) + 1 } else { or }",
    );
    let (ok, said, _) = p.after("main.ayu", &wrong);
    assert!(!ok, "{said}");
}

#[test]
fn a_function_taken_away_is_missed_by_the_callers_that_did_not_change() {
    let p = Project::new("gone");
    p.passes();
    let gone = changed(
        MAIN,
        "fn within(a: Account) -> Bool = a.balance <= limit\n",
        "",
    );
    let (ok, said, _) = p.after("main.ayu", &gone);
    assert!(!ok);
    assert!(said.contains("within"), "{said}");
}

#[test]
fn another_package_s_change_checks_this_one_s_callers() {
    let p = Project::new("package");
    p.passes();
    let other = changed(
        SHAPES,
        "pub fn area(w: Int, h: Int) -> Int {\n  w * h",
        "pub fn area(w: Int) -> Int {\n  w",
    );
    let (ok, said, _) = p.after("shapes/shapes.ayu", &other);
    assert!(!ok, "{said}");
    // A body of the other package alone: this one's are left out, it is not.
    let wrong = changed(SHAPES, "  w * h\n", "  w * \"h\"\n");
    let (ok, said, left_out) = p.after("shapes/shapes.ayu", &wrong);
    assert!(!ok, "{said}");
    assert!(left_out >= 8, "{left_out} left out");
}

#[test]
fn a_function_at_the_place_of_one_that_passed_is_checked() {
    let p = Project::new("place");
    p.passes();
    // `side` now has the body `area` passed with, at `area`'s lines, and it
    // is wrong there: `h` is not its parameter.
    let swapped = "pub fn side(w: Int) -> Int {\n  w * h\n}\n\npub fn area(w: Int, h: Int) -> Int {\n  w\n}\n";
    let (ok, said, _) = p.after("shapes/shapes.ayu", swapped);
    assert!(!ok, "{said}");
    // The same text in another file is another function.
    let p = Project::new("place-file");
    p.passes();
    p.write(
        "shapes/more.ayu",
        "fn area(w: Int, h: Int) -> Int {\n  w * h * depth\n}\n",
    );
    let (ok, said, _) = p.after("shapes/shapes.ayu", SHAPES);
    assert!(!ok, "{said}");
}

#[test]
fn comments_and_blank_lines_keep_the_records_and_move_the_errors() {
    let p = Project::new("comments");
    p.passes();
    let moved = format!("// A note.\n\n{MAIN}");
    let (ok, _, left_out) = p.after("main.ayu", &moved);
    assert!(ok);
    assert!(left_out >= 8, "{left_out} left out");
    // An error in one body is reported at its new line.
    let wrong = changed(&moved, "  sum\n}", "  sum + \"x\"\n}");
    let (ok, said, _) = p.after("main.ayu", &wrong);
    assert!(!ok);
    assert!(said.contains(":44:"), "{said}");
}

#[test]
fn a_test_s_body_is_always_checked() {
    let p = Project::new("test");
    p.passes();
    let wrong = changed(MAIN, ".balance, 3)", ".balance, \"3\")");
    let (ok, said, _) = p.after("main.ayu", &wrong);
    assert!(!ok, "{said}");
}

#[test]
fn a_check_that_fails_keeps_nothing_and_no_cache_writes_nothing() {
    let p = Project::new("fails");
    p.write("main.ayu", &changed(MAIN, "  sum\n}", "  sum + \"x\"\n}"));
    let (ok, _, _) = p.check(true);
    assert!(!ok);
    assert!(p.records().is_empty());
    p.write("main.ayu", MAIN);
    let (ok, _, _) = p.check(false);
    assert!(ok);
    assert!(!exists(&p.dir.join("home/cache/checked")));
}

#[test]
fn a_program_with_a_hole_keeps_nothing() {
    let p = Project::new("hole");
    p.write(
        "main.ayu",
        &changed(
            MAIN,
            "fn within(a: Account) -> Bool = a.balance <= limit",
            "fn within(a: Account) -> Bool = ?",
        ),
    );
    let (_, said, _) = p.check(true);
    assert!(p.records().is_empty(), "{said}");
    // Each check reports the hole.
    let again = p.check(true);
    assert_eq!(again.1, said);
}

#[test]
fn a_record_that_is_not_one_is_not_read() {
    let p = Project::new("torn");
    p.passes();
    let file = p.records().pop().unwrap();
    std::fs::write(&file, b"not a record").unwrap();
    let wrong = changed(MAIN, "  sum\n}", "  sum + \"x\"\n}");
    let (ok, _, left_out) = p.after("main.ayu", &wrong);
    assert!(!ok);
    assert_eq!(left_out, 0);
    // Half of one: the head, and a part of a key.
    p.write("main.ayu", MAIN);
    p.passes();
    let bytes = std::fs::read(&file).unwrap();
    std::fs::write(&file, &bytes[..bytes.len() - 3]).unwrap();
    let (ok, _, _) = p.after("main.ayu", &wrong);
    assert!(!ok);
}

#[test]
fn the_first_error_is_the_one_a_check_of_everything_gives() {
    let p = Project::new("order");
    p.passes();
    // Two bodies are wrong, and so is the test: the earliest is reported.
    let two = changed(MAIN, "  sum\n}", "  sum + \"x\"\n}");
    let two = changed(
        &two,
        "{ owner: a.owner, balance: a.balance + n }",
        "{ owner: a.owner, balance: a.owner + n }",
    );
    let two = changed(&two, ".balance, 3)", ".balance, \"3\")");
    let (ok, said, _) = p.after("main.ayu", &two);
    assert!(!ok);
    assert!(said.contains(":28:"), "{said}");
    // One body and the generic function it is the only one to call with
    // a `String`.
    let wrong = changed(
        MAIN,
        "first([a.balance, total([1, 2])], 0)",
        "first([a.owner], \"\").len() + first([1], \"\")",
    );
    let (ok, said, _) = p.after("main.ayu", &wrong);
    assert!(!ok, "{said}");
}

/// A program of `full` functions that each call a hundred generic
/// functions with a type of their own, and `empty` more that call none.
fn instances(full: usize, empty: usize) -> String {
    let mut text = String::new();
    for k in 0..100 {
        text += &format!("fn g{k}[T](x: T) -> T = x\n");
    }
    for j in 0..full + empty {
        text += &format!("struct S{j} {{\n  n: Int\n}}\n\nfn f{j}() -> Int {{\n");
        if j < full {
            for k in 0..100 {
                text += &format!("  let v{k} = g{k}(S{j} {{ n: {k} }})\n");
            }
        }
        text += "  0\n}\n\n";
    }
    text + "pub fn main() {\n}\n"
}

/// The limit on generic instances is the whole program's (10,000). A body
/// that takes the program past it is refused, though the bodies that made
/// the others are left out: `ayu check` does not pass what `ayu build`
/// refuses.
#[test]
fn the_instances_of_the_bodies_left_out_count_towards_the_limit() {
    let p = Project::new("limit");
    p.write("main.ayu", &instances(97, 4));
    p.passes();
    let (ok, _, left_out) = p.after("main.ayu", &instances(97, 4));
    assert!(ok);
    assert!(left_out >= 100, "{left_out} left out");
    let (ok, said, _) = p.after("main.ayu", &instances(101, 0));
    assert!(!ok);
    assert!(said.contains("too many generic instantiations"), "{said}");
    // Under it, the bodies that changed are checked alone.
    let (ok, said, left_out) = p.after("main.ayu", &instances(98, 3));
    assert!(ok, "{said}");
    assert!(left_out >= 100, "{left_out} left out");
}
