//! Regions the compiler chooses (`src/region.rs`): where a tree is made, read
//! and let go of, it is given back at once. Each test is a program that a
//! region in the wrong place would break, compiled with
//! `AYU_REGION_POISON`, which fills the memory a region gives back with
//! 0xEE: a value read after its region shows as garbage, or traps.
//!
//! The failures they are named for are those of region and arena memory
//! elsewhere: a value that outlives its arena (use after free), a value
//! made before the arena freed into it (lost), and an arena left early.
mod common;
use common::*;

fn poisoned() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    // Every test of this file sets it, before it compiles anything.
    ONCE.call_once(|| unsafe { std::env::set_var("AYU_REGION_POISON", "1") });
}

/// How many places the program opens a region at.
fn regions(src: &str) -> usize {
    fn count(e: &ayu::typeck::TExpr) -> usize {
        let mut n = usize::from(matches!(
            e.kind,
            ayu::typeck::TExprKind::Bench(ayu::typeck::BenchOp::RegionWorth, _)
        ));
        ayu::typeck::for_each_child_ref(e, &mut |c| n += count(c));
        n
    }
    let typed = ayu::check(src).unwrap();
    typed.funcs.iter().map(|f| count(&f.body)).sum()
}

const TREE: &str = r#"
enum Tree { Leaf(String), Node(Array[Tree]) }

fn make(text: String, depth: Int) -> Tree {
  if depth == 0 {
    Leaf(text.substring(0, text.len()))
  } else {
    var kids: Array[Tree] = []
    var i = 0
    while i < 3 {
      kids = kids.push(make(text, depth - 1))
      i = i + 1
    }
    Node(kids)
  }
}

fn size(t: Tree) -> Int = match t {
  Leaf(s) => s.len(),
  Node(kids) => {
    var n = 1
    for k in kids {
      n = n + size(k)
    }
    n
  }
}
"#;

fn program(body: &str) -> String {
    format!("{TREE}\n{body}")
}

#[test]
fn a_tree_made_and_read_in_a_loop_is_given_back_at_once() {
    poisoned();
    let src = program(
        r#"
pub fn f(n: Int) -> Int {
  let text = "leaf"
  var total = 0
  var i = 0
  while i < n {
    total = total + size(make(text, 6))
    i = i + 1
  }
  total
}
"#,
    );
    assert_eq!(regions(&src), 1);
    // 3^6 leaves of 4 bytes, and 364 nodes.
    assert_eq!(call(&src, "f", &[3]), Some(3 * (729 * 4 + 364)));
    let wasm = wasm(&src);
    // Rounds with a region and rounds without one (see the last test)
    // take more memory than either alone, but no more with more rounds.
    let (_, small) = run_and_measure(&wasm, "f", 300);
    let (_, large) = run_and_measure(&wasm, "f", 3000);
    assert_eq!(small, large, "memory grew with the number of regions");
}

#[test]
fn a_loop_inside_a_region_gives_back_each_round() {
    poisoned();
    // `kept` is made first and read at the end, so the region from it runs
    // to the end; the trees the loop makes and lets go of go back each
    // round, in a region of their own inside it.
    let src = program(
        r#"
pub fn f(n: Int) -> Int {
  let text = "leaf"
  let kept = make(text, 4)
  var total = 0
  var i = 0
  while i < n {
    total = total + size(make(text, 6))
    i = i + 1
  }
  total + size(kept)
}
"#,
    );
    assert_eq!(
        regions(&src),
        3,
        "one around all, one in its loop and one in the copy without"
    );
    assert_eq!(
        call(&src, "f", &[3]),
        Some(3 * (729 * 4 + 364) + 81 * 4 + 40)
    );
    let wasm = wasm(&src);
    let (_, small) = run_and_measure(&wasm, "f", 300);
    let (_, large) = run_and_measure(&wasm, "f", 3000);
    assert_eq!(small, large, "memory grew with the number of regions");
}

#[test]
fn a_value_that_outlives_its_region_has_none() {
    poisoned();
    // `kept` is read after the statement that makes the tree: a region
    // there would leave it pointing at memory given back.
    let src = program(
        r#"
pub fn f(n: Int) -> Int {
  var kept = Leaf("")
  var i = 0
  while i < n {
    kept = make("leaf", 3)
    i = i + 1
  }
  size(kept)
}
"#,
    );
    assert_eq!(regions(&src), 0);
    assert_eq!(call(&src, "f", &[2]), Some(27 * 4 + 13));
}

#[test]
fn a_part_kept_in_an_older_array_has_no_region() {
    poisoned();
    // Pushing a leaf of the new tree onto an array made before would move
    // that array into the region.
    let src = program(
        r#"
fn first(t: Tree) -> Tree = match t {
  Node(kids) => first(kids.at(0)),
  leaf => leaf,
}

pub fn f(n: Int) -> Int {
  var keep: Array[Tree] = []
  var i = 0
  while i < n {
    keep = keep.push(first(make("leaf", 3)))
    i = i + 1
  }
  var total = 0
  for t in keep {
    total = total + size(t)
  }
  total
}
"#,
    );
    assert_eq!(regions(&src), 0);
    assert_eq!(call(&src, "f", &[5]), Some(20));
}

#[test]
fn a_return_from_inside_has_no_region() {
    poisoned();
    // Leaving early would skip the region's end, and the allocator would
    // stay on the region's lists.
    let src = program(
        r#"
pub fn f(n: Int) -> Int {
  var i = 0
  while i < n {
    match make("leaf", 2) {
      Node(kids) => if kids.len() == 3 && i == n - 1 { return size(Node(kids)) },
      Leaf(_) => {},
    }
    i = i + 1
  }
  0
}
"#,
    );
    assert_eq!(regions(&src), 0);
    assert_eq!(call(&src, "f", &[4]), Some(9 * 4 + 4));
}

#[test]
fn an_older_string_given_to_the_tree_is_not_freed_in_the_region() {
    poisoned();
    // `text` is made before the region and last read in it: its reference
    // is let go of after the region ends, so it is not lost with it.
    let src = program(
        r#"
fn once(text: String) -> Int = size(make(text, 2))

pub fn f(n: Int) -> Int {
  var total = 0
  var i = 0
  while i < n {
    total = total + once("leaf".substring(0, 4))
    i = i + 1
  }
  total
}
"#,
    );
    assert_eq!(regions(&src), 1);
    assert_eq!(call(&src, "f", &[3]), Some(3 * (9 * 4 + 4)));
    let wasm = wasm(&src);
    let (_, small) = run_and_measure(&wasm, "f", 300);
    let (_, large) = run_and_measure(&wasm, "f", 30_000);
    assert_eq!(small, large, "a string made before a region was lost in it");
}

#[test]
fn a_tree_that_holds_an_older_string_has_no_region() {
    poisoned();
    // The leaf shares `text`: its reference would be lost with the region,
    // and `text` never freed.
    let src = program(
        r#"
fn shallow(text: String) -> Tree = Node([Leaf(text), Leaf(text)])

pub fn f(n: Int) -> Int {
  let text = "leaf".substring(0, 4)
  var total = 0
  var i = 0
  while i < n {
    total = total + size(shallow(text))
    i = i + 1
  }
  total
}
"#,
    );
    assert_eq!(regions(&src), 0);
    assert_eq!(call(&src, "f", &[3]), Some(3 * 9));
}

#[test]
fn a_closure_made_and_called_in_the_region_is_given_back_with_it() {
    poisoned();
    // The closure, and the tree it holds, are made in the region and let
    // go of in it.
    let src = program(
        r#"
pub fn f(n: Int) -> Int {
  var total = 0
  var i = 0
  while i < n {
    let t = make("leaf", 2)
    let g = fn(x: Int) -> Int { x + size(t) }
    total = g(total)
    i = i + 1
  }
  total
}
"#,
    );
    assert_eq!(regions(&src), 1);
    assert_eq!(call(&src, "f", &[2]), Some(2 * 40));
}

#[test]
fn a_list_mapped_and_filtered_in_a_loop_is_given_back_at_once() {
    poisoned();
    // What `lists` (bench/programs) does: what `map` and `filter` make
    // from the list goes back with it, each round.
    let src = r#"
pub fn f(n: Int) -> Int {
  var total = 0
  var round = 0
  while round < n {
    let r = round
    let xs = (0..1000).to_list()
    let ys = xs.map(fn(x: Int) -> Int { x * 3 + r }).filter(fn(x: Int) -> Bool { x % 2 == 0 })
    total = total + ys.reverse().fold(0, fn(acc: Int, x: Int) -> Int { acc + x % 1000 }) + ys.len()
    round = round + 1
  }
  total
}
"#;
    assert_eq!(regions(src), 1);
    let expected: i64 = (0..3i64)
        .map(|r| {
            let ys: Vec<i64> = (0..1000)
                .map(|x| x * 3 + r)
                .filter(|x| x % 2 == 0)
                .collect();
            ys.iter().map(|x| x % 1000).sum::<i64>() + ys.len() as i64
        })
        .sum();
    assert_eq!(call(src, "f", &[3]), Some(expected));
    let wasm = wasm(src);
    let (_, small) = run_and_measure(&wasm, "f", 30);
    let (_, large) = run_and_measure(&wasm, "f", 300);
    assert_eq!(small, large, "memory grew with the number of regions");
}

#[test]
fn a_closure_that_holds_an_older_tree_has_no_region() {
    poisoned();
    // The closure would let go of `kept` when it goes, inside the region.
    // (`kept` is not made by a call, so no region starts at it.)
    let src = program(
        r#"
pub fn f(n: Int) -> Int {
  let kept = Leaf("leaf".substring(0, 4))
  var total = 0
  var i = 0
  while i < n {
    let t = make("leaf", 2)
    let g = fn(x: Int) -> Int { x + size(t) + size(kept) }
    total = g(total)
    i = i + 1
  }
  total
}
"#,
    );
    assert_eq!(regions(&src), 0);
    assert_eq!(call(&src, "f", &[2]), Some(2 * 44));
}

#[test]
fn a_closure_with_capabilities_has_no_region() {
    poisoned();
    // What it does is not seen through its type: it could keep what it is
    // given where the program reads it later.
    let src = r#"
pub fn f(n: Int) -> Int with Stdio {
  var total = 0
  var round = 0
  while round < n {
    let xs = (0..10).to_list()
    let ys = xs.map(fn(x: Int) -> Int with Stdio { print(""); x })
    total = total + ys.len()
    round = round + 1
  }
  total
}
"#;
    assert_eq!(regions(src), 0);
}

#[test]
fn regions_inside_regions_give_back_in_order() {
    poisoned();
    // `inner` opens a region of its own while the caller's is open.
    let src = program(
        r#"
fn inner(t: Tree) -> Int {
  var n = 0
  var i = 0
  while i < 2 {
    n = n + size(make("ab", 2)) + size(t)
    i = i + 1
  }
  n
}

pub fn f(n: Int) -> Int {
  var total = 0
  var i = 0
  while i < n {
    total = total + inner(make("leaf", 3))
    i = i + 1
  }
  total
}
"#,
    );
    assert_eq!(regions(&src), 2);
    let one = 2 * ((9 * 2 + 4) + (27 * 4 + 13));
    assert_eq!(call(&src, "f", &[3]), Some(3 * one));
    let wasm = wasm(&src);
    // Rounds with a region and rounds without one (see the last test)
    // take more memory than either alone, but no more with more rounds.
    let (_, small) = run_and_measure(&wasm, "f", 300);
    let (_, large) = run_and_measure(&wasm, "f", 3000);
    assert_eq!(small, large, "memory grew with the number of regions");
}

#[test]
fn small_trees_go_without_a_region_and_come_out_the_same() {
    poisoned();
    // A region that makes little turns the site's regions off for a while;
    // with them off, the tree is freed as it always was.
    let src = program(
        r#"
pub fn f(n: Int) -> Int {
  var total = 0
  var i = 0
  while i < n {
    total = total + size(make("x", 1))
    i = i + 1
  }
  total
}
"#,
    );
    assert_eq!(regions(&src), 1);
    assert_eq!(call(&src, "f", &[1000]), Some(1000 * 4));
    let wasm = wasm(&src);
    let (_, small) = run_and_measure(&wasm, "f", 100);
    let (_, large) = run_and_measure(&wasm, "f", 100_000);
    assert_eq!(small, large, "memory grew with the number of rounds");
}

#[test]
fn ignored_tree_is_forgotten_only_in_the_region_copy() {
    poisoned();
    let src = program(
        r#"
fn build(n: Int) -> Result[Tree, Int] {
  if n == 0 { Err(0) } else { Ok(make("leaf", n)) }
}

pub fn f(n: Int) -> Int {
  var total = 0
  var i = 0
  while i < n {
    match build(i % 7) {
      Ok(_) => total = total + 1
      Err(_) => total = total - 1
    }
    i = i + 1
  }
  total
}
"#,
    );
    assert_eq!(regions(&src), 1);
    // A small first round switches to ordinary drops, then back to a
    // region. Poisoning catches a later release of a forgotten payload.
    assert_eq!(call(&src, "f", &[140]), Some(100));
    check_ignored_patterns(&src);
}

#[test]
fn assigned_and_returned_matches_forget_only_the_region_payload() {
    poisoned();
    for body in [
        "let n = match build(i) { Ok(_) => 1, Err(_) => -1, }\n  n + 2",
        "match build(i) { Ok(_) => 3, Err(_) => 1, }",
    ] {
        let src = program(&format!(
            r#"
fn build(n: Int) -> Result[Tree, Int] {{
  if n == 0 {{ Err(0) }} else {{ Ok(make("leaf", n)) }}
}}
pub fn f(i: Int) -> Int {{ {body} }}
"#
        ));
        assert_eq!(regions(&src), 1);
        check_ignored_patterns(&src);
        assert_eq!(call(&src, "f", &[0]), Some(1));
        assert_eq!(call(&src, "f", &[6]), Some(3));
    }
}

fn check_ignored_patterns(src: &str) {
    use ayu::typeck::{TExpr, TExprKind, TPat, for_each_child_ref};
    fn patterns(e: &TExpr, counts: &mut (usize, usize)) {
        if let TExprKind::Match { arms, .. } = &e.kind
            && let TPat::Ctor { fields, .. } = &arms[0].pat
        {
            match fields[0].0 {
                TPat::Bind(_) => counts.0 += 1,
                TPat::Wild => counts.1 += 1,
                _ => {}
            }
        }
        for_each_child_ref(e, &mut |c| patterns(c, counts));
    }
    let typed = ayu::check(src).unwrap();
    let mut counts = (0, 0);
    patterns(
        &typed.funcs.iter().find(|f| f.name == "f").unwrap().body,
        &mut counts,
    );
    assert_eq!(counts, (1, 1));
}
