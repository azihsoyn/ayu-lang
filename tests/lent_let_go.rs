//! A variable whose last use lends it to a call is let go when the call
//! returns, whatever the call returns and whatever its other arguments are
//! (`Pass::walk` in src/perceus.rs). `any(list, f)` gives a `Bool`, and its
//! list is not its last argument, so the list was held to the end of the
//! function, and the array in it was shared when it was changed next: a
//! copy each time.
use std::process::Command;

/// What `ayu run --counts` of a program with the function `inside` of
/// `looks` prints, and its line of counts.
fn run(name: &str, looks: &str) -> (String, String) {
    let src = format!(
        r#"
struct Box {{ k: Int, xs: Array[Int] }}

fn parts(b: Box) -> List[Array[Int]] = Cons(b.xs, Nil)

fn three(x: Array[Int]) -> Bool = x.len() == 3

fn same(a: List[Array[Int]], b: List[Array[Int]], n: Int) -> Bool = a.any(three) == b.any(three) && n > 0

fn inside(b: Box) -> Array[Int] {{
  {looks}
  b.xs.set(0, if any {{ 1 }} else {{ 2 }})
}}

pub fn main() with Stdio {{
  var n = 0
  for i in 0..1000 {{
    let xs = inside(Box {{ k: i, xs: Array.filled(100, i) }})
    n = n + xs.at(0) * 1000 + xs.at(1)
  }}
  print(n)
}}
"#
    );
    let dir = std::env::temp_dir().join(format!("ayu-lent-{name}-{}", std::process::id()));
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

/// Each round makes the box, its array and one list: no copy of the array.
fn no_copy(name: &str, looks: &str) {
    let (printed, counts) = run(name, looks);
    assert_eq!(printed, "2499500\n");
    assert!(counts.contains(" 3,000 objects allocated"), "{counts}");
}

#[test]
fn a_list_made_for_the_call() {
    no_copy("made", "let any = parts(b).any(three)");
}

#[test]
fn a_list_in_a_variable() {
    no_copy("named", "let ps = parts(b)\n  let any = ps.any(three)");
}

/// The list is held until its last use, not its first.
#[test]
fn a_list_lent_twice() {
    no_copy(
        "twice",
        "let ps = parts(b)\n  let any = ps.any(three) || ps.any(three) || !same(ps, ps, b.k + 1)",
    );
}
