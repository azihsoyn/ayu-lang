//! `match e.kind` where some arms give `e` back whole (`Leaf(_) => e`) and
//! the others take the kind apart: the kind moves out of `e` before the match,
//! and the arms that read `e` whole put it back first (`put_back` in
//! `src/perceus.rs`). A tree walk then adds no references. When `e` is shared,
//! the kind does not move out, nothing is put back, and the old tree stays
//! as it was.

use std::process::Command;

const SRC: &str = r#"enum Node {
  Leaf(Int),
  Add(E, E),
  Neg(E),
}

struct E {
  id: Int,
  kind: Node,
  ty: Int,
  span: Int,
}

fn with_kind(e: E, kind: Node) -> E = E { id: e.id, kind: kind, ty: e.ty, span: e.span }

fn walk(n: Int, e: E) -> (Int, E) = match e.kind {
  Add(a, b) => {
    let (s1, x) = walk(n + 1, a)
    let (s2, y) = walk(s1, b)
    (s2, with_kind(e, Add(x, y)))
  },
  Neg(a) => {
    let (s1, x) = walk(n + 1, a)
    (s1, with_kind(e, Neg(x)))
  },
  Leaf(_) => (n + 1, e),
}

fn build(d: Int) -> E = if d == 0 {
  E { id: 0, kind: Leaf(d + 1), ty: 0, span: 0 }
} else {
  E { id: d, kind: Add(build(d - 1), E { id: 0, kind: Neg(build(d - 1)), ty: 0, span: 0 }), ty: 0, span: 0 }
}

fn sum(e: E) -> Int = match e.kind {
  Leaf(n) => n,
  Add(a, b) => sum(a) + sum(b),
  Neg(a) => 0 - sum(a) + e.id,
}

pub fn main() with Stdio {
  var t = build(6)
  var n = 0
  for _ in 0..4 {
    let (m, u) = walk(n, t)
    n = m
    t = u
  }
  print("${sum(t)} ${n}")
}
"#;

/// The same walk, of a tree that is still held elsewhere.
const SHARED: &str = r#"
fn size(e: E) -> Int = match e.kind {
  Leaf(_) => 1,
  Add(a, b) => 1 + size(a) + size(b),
  Neg(a) => 1 + size(a),
}

pub fn main() with Stdio {
  let t = build(5)
  let kept = t
  let (n, u) = walk(0, t)
  print("${size(u)} ${size(kept)} ${sum(kept)} ${n} ${u.id} ${kept.id}")
}
"#;

fn run(name: &str, source: &str) -> (String, String) {
    let dir = std::env::temp_dir().join(format!("ayu-put-back-{name}-{}", std::process::id()));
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
fn an_arm_that_gives_the_node_back_adds_no_references() {
    let (printed, totals) = run("unique", SRC);
    assert_eq!(printed, "0 760");
    assert!(totals.ends_with("; 0 references added"), "{totals}");
}

#[test]
fn a_shared_node_keeps_its_kind() {
    let main = SRC.split("pub fn main()").next().unwrap();
    let (printed, _) = run("shared", &format!("{main}{SHARED}"));
    assert_eq!(printed, "94 94 0 94 5 5");
}

/// A field that is no reference-counted value (an `Int`, a `Bool`) is copied
/// out of the struct and never moved, so nothing is put back in it. The
/// compiler once stopped here ("a value put back is the match's own").
#[test]
fn a_match_on_an_int_field_may_give_the_struct_back() {
    let (printed, _) = run(
        "int",
        r#"struct E { id: Int, n: Int, on: Bool, name: String }

fn same(e: E) -> E = e

fn up(e: E) -> E = match e.n {
  0 => E { id: e.id, n: 1, on: e.on, name: e.name }
  _ => same(e)
}

fn turn(e: E) -> E = match e.on {
  true => E { id: e.id, n: e.n, on: false, name: e.name }
  false => same(e)
}

fn said(e: E) -> String = "${e.id} ${e.n} ${e.on} ${e.name}"

pub fn main() with Stdio {
  let kept = E { id: 1, n: 0, on: true, name: "a" }
  print("${said(turn(up(kept)))}, ${said(kept)}, ${said(turn(up(E { id: 2, n: 7, on: false, name: "b" })))}")
}
"#,
    );
    assert_eq!(printed, "1 1 false a, 1 0 true a, 2 7 false b");
}
