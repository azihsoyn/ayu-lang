//! A field that a callee does not read moves out of what is passed to it
//! (`param_reads` in `src/perceus.rs`). A tree walk that matches on a
//! node's kind and gives the node to a helper that builds it again with a new
//! kind (`with_kind(e, Add(x, y))`, which reads every field but `kind`) takes
//! the kind out of the node first: the parts the arm binds are then the only
//! references to the children, and the walk adds none.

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
  Leaf(k) => (n + 1, with_kind(e, Leaf(k + 1))),
}

fn build(d: Int) -> E = if d == 0 {
  E { id: 0, kind: Leaf(d), ty: 0, span: 0 }
} else {
  E { id: d, kind: Add(build(d - 1), E { id: 0, kind: Neg(build(d - 1)), ty: 0, span: 0 }), ty: 0, span: 0 }
}

fn sum(e: E) -> Int = match e.kind {
  Leaf(n) => n,
  Add(a, b) => sum(a) + sum(b),
  Neg(a) => 0 - sum(a),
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

#[test]
fn a_walk_that_rebuilds_through_a_helper_adds_no_references() {
    let dir = std::env::temp_dir().join(format!("ayu-callee-reads-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.ayu"), SRC).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .current_dir(&dir)
        .args(["run", "main.ayu", "--counts"])
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "0 760");
    let totals = said.lines().find(|l| l.starts_with("counts: ")).unwrap();
    assert!(totals.ends_with("; 0 references added"), "{totals}");
}
