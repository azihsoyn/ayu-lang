//! An arm whose guard fails lets go of what it bound before the next arm is
//! tried (`Ctx::match_expr` in src/codegen.rs). The names of such an arm
//! kept their references to the end of the function, so the arm that did
//! run found the parts of the value shared, and a tree that nothing else
//! held was copied at each level instead of rebuilt in place.
use std::process::Command;

fn run(name: &str, src: &str) -> (String, String) {
    let dir = std::env::temp_dir().join(format!("ayu-guards-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.ayu");
    std::fs::write(&file, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", "--counts"])
        .arg(&file)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{said}");
    let counts = said
        .lines()
        .find(|l| l.starts_with("counts:"))
        .unwrap_or_default()
        .to_string();
    let _ = std::fs::remove_dir_all(&dir);
    (String::from_utf8_lossy(&out.stdout).into_owned(), counts)
}

/// A tree of 100 levels, rebuilt 100 times by a function whose arms for
/// `Wrap` are `arms`.
fn rebuilt(arms: &str) -> String {
    format!(
        r#"
enum Node {{ Leaf(Int), Wrap(Tree, Int) }}

struct Tree {{ kind: Node, size: Int }}

fn sized(t: Tree, n: Int) -> Bool = t.size == n

fn grown(t: Tree, n: Int) -> Tree {{
  let kind = match t.kind {{
{arms}
    Leaf(i) => Leaf(i + 1),
  }}
  Tree {{ kind: kind, size: t.size }}
}}

fn sum(t: Tree) -> Int = match t.kind {{
  Leaf(i) => i,
  Wrap(x, i) => sum(x) + i,
}}

pub fn main() with Stdio {{
  var t = Tree {{ kind: Leaf(1), size: 1 }}
  for i in 0..100 {{
    t = Tree {{ kind: Wrap(t, i), size: 1 }}
  }}
  for i in 0..100 {{
    t = grown(t, 7)
  }}
  print(sum(t))
}}
"#
    )
}

/// Only the tree itself is made: two objects a level, and two for the leaf.
fn in_place(name: &str, arms: &str) {
    let (printed, counts) = run(name, &rebuilt(arms));
    assert_eq!(printed, "5051\n");
    assert!(counts.contains(" 202 objects allocated"), "{counts}");
}

const REST: &str = "\n    Wrap(x, i) => Wrap(grown(x, n), i),";

#[test]
fn a_guard_that_reads_the_part() {
    in_place(
        "part",
        &format!("    Wrap(x, _) if sized(x, n) => return grown(x, n),{REST}"),
    );
}

#[test]
fn a_guard_that_reads_nothing_bound() {
    in_place(
        "other",
        &format!("    Wrap(x, _) if n == 8 => return grown(x, n),{REST}"),
    );
}

#[test]
fn several_guards_that_fail() {
    in_place(
        "several",
        &format!(
            "    Wrap(x, _) if n == 8 => return grown(x, n),\n    Wrap(x, i) if sized(x, n + i) => Wrap(x, i),{REST}"
        ),
    );
}

/// Guards that fail and hold over a value read again after the `match`, one
/// that takes what it is given, and a word (`Option[String]`): each keeps
/// what it still needs.
#[test]
fn what_is_read_again_is_kept() {
    let (printed, _) = run(
        "again",
        r#"
fn takes(xs: Array[Int]) -> Bool = xs.push(1).len() == 3

fn pick(o: Option[Array[Int]], n: Int) -> Int {
  let r = match o {
    Some(xs) if takes(xs) => xs.len() * 100,
    Some(xs) if xs.len() == n => xs.push(9).len() * 10,
    Some(xs) => xs.len(),
    None => 0,
  }
  r * 1000 + o.map(fn(xs: Array[Int]) -> Int { xs.len() }).unwrap_or(0)
}

fn word(o: Option[String], s: String) -> String = match o {
  Some(t) if t == s => "same ${t}",
  Some(t) if t.len() > 2 && o.is_some() => "long ${t}",
  whole if whole.is_none() => "none",
  Some(t) => t + "!",
  None => "never",
}

pub fn main() with Stdio {
  for n in 0..5 {
    print(pick(Some(Array.filled(n, 0)), 3))
  }
  print(pick(None, 3))
  for i in 0..3 {
    let s = "a${i}"
    print(word(Some(s), "a1"))
    print(word(Some("${s}bc"), s))
    print(word(None, s))
  }
}
"#,
    );
    assert_eq!(
        printed,
        "0\n1001\n200002\n40003\n4004\n0\n\
         a0!\nlong a0bc\nnone\nsame a1\nlong a1bc\nnone\na2!\nlong a2bc\nnone\n"
    );
}
