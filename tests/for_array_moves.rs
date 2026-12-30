//! `for x in xs` over an array whose elements the body needs owned (here,
//! each goes to `bump`, which builds in its memory) makes the array owned
//! too, and takes each element out of it (`ArrayOp::Take`) rather than
//! giving it a reference more; and an arm that binds the whole value it
//! matches (`x =>`, which is how `for` binds its name) moves it there. The
//! body then gets each element unshared, and `bump` reuses its memory. An
//! array still held elsewhere is read as before, and keeps its elements; one
//! that a loop only looks at stays borrowed (tests/borrowed_elements.rs).

use std::process::Command;

const SRC: &str = r#"struct B {
  v: Int,
  s: String,
  t: Int,
}

fn bump(b: B) -> B = B { v: b.v + 1, s: b.s, t: b.t }

fn by_for(xs: Array[B]) -> Array[B] {
  var out: Array[B] = []
  for x in xs {
    out = out.push(bump(x))
  }
  out
}

fn by_pairs(xs: Array[(Int, B)]) -> Array[B] {
  var out: Array[B] = []
  for (i, x) in xs {
    out = out.push(bump(x))
  }
  out
}

fn whole(x: Option[B]) -> Int = match x {
  b => match b {
    Some(y) => y.v,
    None => 0,
  },
}

fn made(n: Int) -> Array[B] {
  var xs: Array[B] = []
  for i in 0..n {
    xs = xs.push(B { v: i, s: "s${i}", t: 0 })
  }
  xs
}
"#;

const UNIQUE: &str = r#"
pub fn main() with Stdio {
  var xs = made(1000)
  for _ in 0..10 {
    xs = by_for(xs)
  }
  for _ in 0..10 {
    xs = by_pairs(xs.enumerate())
  }
  print("${xs.len()} ${whole(Some(B { v: 20, s: "x", t: 0 }))}")
}
"#;

const SHARED: &str = r#"
pub fn main() with Stdio {
  let xs = made(3)
  let kept = xs
  let ys = by_for(xs)
  print("${ys.at(2).v} ${kept.at(2).v} ${kept.at(2).s} ${ys.at(2).s}")
}
"#;

fn run(name: &str, source: &str) -> (String, String) {
    let dir = std::env::temp_dir().join(format!("ayu-for-take-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.ayu"), source).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .current_dir(&dir)
        .args(["run", "main.ayu", "--counts"])
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{said}");
    let totals = said
        .lines()
        .find(|l| l.starts_with("counts: "))
        .unwrap()
        .to_string();
    (
        String::from_utf8_lossy(&out.stdout).trim().to_string(),
        totals,
    )
}

#[test]
fn a_loop_over_an_array_no_one_else_holds_adds_no_references() {
    let (printed, totals) = run("unique", &format!("{SRC}{UNIQUE}"));
    assert_eq!(printed, "1000 20");
    assert!(totals.ends_with("; 0 references added"), "{totals}");
}

#[test]
fn an_array_held_elsewhere_keeps_its_elements() {
    let (printed, _) = run("shared", &format!("{SRC}{SHARED}"));
    assert_eq!(printed, "3 2 s2 s2");
}
