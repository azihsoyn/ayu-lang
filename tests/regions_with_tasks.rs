//! Regions (`src/region.rs`) in a program with tasks. A region is its
//! thread's: what it makes comes from the thread's own chunks, and goes back
//! whole at its end, while the other threads allocate and free beside it.
//! Each program is compiled with `AYU_REGION_POISON`, which fills what a
//! region gives back with 0xEE, so memory given back too early, or twice,
//! shows as a wrong answer or a trap.
//!
//! The failures they are named for are those of per-thread arenas
//! elsewhere: an arena that frees what another thread still reads, one that
//! takes another thread's freed objects and frees them again with itself,
//! one whose large objects are freed twice (at their own end and the
//! arena's), and one left open by an exception, so that the thread's memory
//! is never given back after it.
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

/// A tree of depth 7 is 2187 leaves of 4 bytes and 1093 nodes: more than a
/// region must make for the next one at its site to open.
const ONE: i64 = 2187 * 4 + 1093;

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

// Makes a tree and reads it, `rounds` times: each in a region.
fn work(text: String, rounds: Int) -> Int {
  var total = 0
  var i = 0
  while i < rounds {
    total = total + size(make(text, 7))
    i = i + 1
  }
  total
}
"#;

fn program(body: &str) -> String {
    format!("{TREE}\n{body}")
}

/// The program's answer and its memory, which must not grow with the
/// rounds: `few` rounds warm it up.
fn steady(src: &str, name: &str, few: i64, many: i64, want: impl Fn(i64) -> i64) {
    let wasm = wasm_no_trace(src);
    let pages = |rounds: i64| {
        let (result, host) = run(&wasm, name, &[rounds], false).unwrap();
        assert_eq!(result, Some(want(rounds)), "{name}({rounds})");
        host.memory_pages
    };
    let warmed = pages(few);
    let grown = pages(many);
    // A region's chunks not given back would be two pages a round.
    assert!(
        grown <= warmed + 8,
        "{name}: {warmed} pages after {few} rounds, {grown} after {many}"
    );
}

#[test]
fn each_task_gives_back_what_its_regions_made() {
    poisoned();
    let src = program(
        r#"
pub fn f(rounds: Int) -> Int with Spawn {
  let a = spawn work("leaf", rounds)
  let b = spawn work("leaf", rounds)
  let c = spawn work("leaf", rounds)
  // Here too, while they run.
  let d = work("leaf", rounds)
  a.join().unwrap_or(-1) + b.join().unwrap_or(-1) + c.join().unwrap_or(-1) + d
}
"#,
    );
    assert_eq!(regions(&src), 1);
    steady(&src, "f", 20, 400, |rounds| 4 * rounds * ONE);
}

#[test]
fn the_thread_that_is_no_task_opens_a_region_before_it_allocates() {
    poisoned();
    // `alone` spawns nothing, in a program that does: its region is the
    // first thing the thread asks its allocator for.
    let src = program(
        r#"
pub fn alone(rounds: Int) -> Int = work("leaf", rounds)

pub fn f(rounds: Int) -> Int with Spawn = (spawn work("leaf", rounds)).join().unwrap_or(-1)
"#,
    );
    steady(&src, "alone", 20, 400, |rounds| rounds * ONE);
}

#[test]
fn a_region_frees_nothing_that_another_task_reads() {
    poisoned();
    // Two threads read one older tree, again and again, while two others
    // make trees in regions and give them back.
    let src = program(
        r#"
fn reads(t: Tree, rounds: Int) -> Int {
  var total = 0
  var i = 0
  while i < rounds {
    total = total + size(t)
    i = i + 1
  }
  total
}

pub fn f(rounds: Int) -> Int with Spawn {
  let older = make("older", 7)
  let a = spawn reads(older, 4 * rounds)
  let b = spawn work("leaf", rounds)
  let c = spawn work("leaf", rounds)
  let d = reads(older, 4 * rounds)
  a.join().unwrap_or(-1) + b.join().unwrap_or(-1) + c.join().unwrap_or(-1) + d
}
"#,
    );
    let older = 2187 * 5 + 1093;
    steady(&src, "f", 20, 400, |rounds| {
        2 * rounds * ONE + 8 * rounds * older
    });
}

#[test]
fn a_region_takes_no_object_another_task_freed() {
    poisoned();
    // Each round a task makes a tree that the spawner lets go of: its
    // objects go to the lists all threads share, a batch at a time. The
    // tasks in regions take none of them: they would be lost with the
    // region, or given back twice.
    let src = program(
        r#"
pub fn f(rounds: Int) -> Int with Spawn {
  var total = 0
  var round = 0
  while round < rounds {
    let made = spawn make("made by a task", 6)
    let b = spawn work("leaf", 1)
    let c = spawn work("leaf", 1)
    let mine = work("leaf", 1)
    total = total + b.join().unwrap_or(-1) + c.join().unwrap_or(-1) + mine
    total = total + match made.join() {
      Ok(t) => size(t),
      Err(_) => -1,
    }
    round = round + 1
  }
  total
}
"#,
    );
    let other = 729 * 14 + 364;
    steady(&src, "f", 20, 300, |rounds| rounds * (3 * ONE + other));
}

#[test]
fn large_arrays_and_texts_of_a_region_go_back_once() {
    poisoned();
    // An array that grows past the sizes a thread keeps lists of, and
    // texts as long: each is let go of inside the region (the array each
    // time it grows), and goes back at the region's end, once. Where it
    // grows it takes no large object that is free: those were made
    // outside the region, and would be lost with it.
    let src = program(
        r#"
// How many rounds add a leaf is not known before the loop, so the array
// grows as it fills.
fn wide(text: String, n: Int) -> Tree {
  var kids: Array[Tree] = []
  var seed = 7
  while kids.len() < n {
    seed = (seed * 31 + 11) % 1000003
    if seed % 3 != 0 {
      let i = kids.len()
      kids = kids.push(Leaf(if i % 100 == 0 { text.repeat(300 + i % 7) } else { text }))
    }
  }
  Node(kids)
}

fn widths(rounds: Int) -> Int {
  var total = 0
  var i = 0
  while i < rounds {
    total = total + size(wide("leaf", 5000))
    i = i + 1
  }
  total
}

pub fn f(rounds: Int) -> Int with Spawn {
  let a = spawn widths(rounds)
  let b = spawn widths(rounds)
  let c = widths(rounds)
  a.join().unwrap_or(-1) + b.join().unwrap_or(-1) + c
}
"#,
    );
    // 50 long texts of 4 * (300 + i % 7) bytes, where i % 7 goes 0, 2, 4,
    // 6, 1, 3, 5 with i = 0, 100, ...; and 4950 short ones.
    let long: i64 = (0..50).map(|k| 4 * (300 + (k * 100) % 7)).sum();
    let one = 1 + long + 4950 * 4;
    // Three threads take large objects of many sizes off one list, in an
    // order that differs from run to run: what they hold settles (at some
    // 25 pages, as far as 50,000 rounds) only after some thousand rounds.
    steady(&src, "f", 2000, 10_000, |rounds| 3 * rounds * one);
}

#[test]
fn a_long_region_takes_again_the_large_objects_it_let_go_of() {
    poisoned();
    // One region, open for all the rounds of `churn`: each round makes a
    // text too long for the thread's lists and lets it go. An arena that
    // keeps everything until its end would hold one text a round.
    let src = program(
        r#"
fn churn(t: Tree, rounds: Int) -> Int {
  var total = 0
  var i = 0
  while i < rounds {
    let s = "ab".repeat(1500 + i % 5)
    total = total + s.len() + size(t) % 2
    i = i + 1
  }
  total
}

fn long(rounds: Int) -> Int {
  var total = 0
  total = total + churn(make("leaf", 7), rounds)
  total
}

pub fn f(rounds: Int) -> Int with Spawn {
  let a = spawn long(rounds)
  let b = long(rounds)
  a.join().unwrap_or(-1) + b
}
"#,
    );
    assert_eq!(regions(&src), 2, "`work`'s, and `long`'s");
    // Each round: a text of 3000 to 3008 bytes, and 1 (the tree's size is
    // odd).
    let one = |rounds: i64| (0..rounds).map(|i| 2 * (1500 + i % 5) + 1).sum::<i64>();
    steady(&src, "f", 200, 20_000, |rounds| 2 * one(rounds));
}

#[test]
fn regions_inside_regions_in_a_task_give_back_in_order() {
    poisoned();
    // `inner` opens a region of its own while the caller's is open.
    let src = program(
        r#"
fn inner(t: Tree) -> Int {
  var n = 0
  var i = 0
  while i < 2 {
    n = n + size(make("ab", 7)) + size(t)
    i = i + 1
  }
  n
}

fn outer(rounds: Int) -> Int {
  var total = 0
  var i = 0
  while i < rounds {
    total = total + inner(make("leaf", 7))
    i = i + 1
  }
  total
}

pub fn f(rounds: Int) -> Int with Spawn {
  let a = spawn outer(rounds)
  let b = spawn outer(rounds)
  let c = outer(rounds)
  a.join().unwrap_or(-1) + b.join().unwrap_or(-1) + c
}
"#,
    );
    assert_eq!(regions(&src), 3, "`work`'s, and two here");
    let one = 2 * ((2187 * 2 + 1093) + ONE);
    steady(&src, "f", 10, 200, |rounds| 3 * rounds * one);
}

#[test]
fn a_task_that_fails_in_a_region_leaves_no_region_open() {
    poisoned();
    // A division by zero while the tree is read, in the region: the task
    // ends, and its cache goes to a task that starts later. Left in the
    // region, that task would never give back what it frees, and the
    // region's chunks would be lost each round.
    let src = program(
        r#"
fn shared(t: Tree, by: Int) -> Int = size(t) / by

fn risky(text: String, by: Int) -> Int {
  var total = 0
  total = total + shared(make(text, 7), by)
  total
}

pub fn f(rounds: Int) -> Int with Spawn {
  var total = 0
  var round = 0
  while round < rounds {
    let fails = spawn risky("leaf", 0)
    let works = spawn risky("leaf", 1)
    total = total + match fails.try_join() {
      Ok(_) => 1000000007,
      Err(_) => 0,
    }
    total = total + works.join().unwrap_or(-1)
    round = round + 1
  }
  total
}
"#,
    );
    assert_eq!(regions(&src), 2, "`work`'s, and `risky`'s");
    steady(&src, "f", 20, 400, |rounds| rounds * ONE);
}

#[test]
fn a_tree_given_to_a_task_is_made_in_no_region() {
    poisoned();
    // The statements from where the tree is made to where it is last named
    // spawn a task with it: another thread reads it, and lets go of it.
    let src = program(
        r#"
pub fn f(rounds: Int) -> Int with Spawn {
  var total = 0
  var i = 0
  while i < rounds {
    let t = make("leaf", 7)
    let other = spawn size(t)
    total = total + other.join().unwrap_or(-1) + size(t)
    i = i + 1
  }
  total
}
"#,
    );
    assert_eq!(regions(&src), 1, "`work`'s alone");
    steady(&src, "f", 10, 100, |rounds| 2 * rounds * ONE);
}

/// How many times the function named `name` sets a global.
fn global_sets_in(wasm: &[u8], name: &str) -> usize {
    let mut index = None;
    let mut imported = 0;
    let mut bodies = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        match payload.unwrap() {
            wasmparser::Payload::ImportSection(imports) => {
                for i in imports.into_imports() {
                    if matches!(i.unwrap().ty, wasmparser::TypeRef::Func(_)) {
                        imported += 1;
                    }
                }
            }
            wasmparser::Payload::CustomSection(c) => {
                if let wasmparser::KnownCustom::Name(names) = c.as_known() {
                    for part in names {
                        if let wasmparser::Name::Function(map) = part.unwrap() {
                            for n in map {
                                let n = n.unwrap();
                                if n.name == name {
                                    index = Some(n.index);
                                }
                            }
                        }
                    }
                }
            }
            wasmparser::Payload::CodeSectionEntry(body) => bodies.push(body),
            _ => {}
        }
    }
    let index = index.unwrap_or_else(|| panic!("no function {name}"));
    let body = &bodies[(index - imported) as usize];
    let ops = body.get_operators_reader().unwrap();
    ops.into_iter()
        .filter(|op| matches!(op, Ok(wasmparser::Operator::GlobalSet { .. })))
        .count()
}

#[test]
fn a_task_that_starts_knows_which_regions_made_little() {
    // After a region that made little, its site goes without one for a
    // while. Each thread has globals of its own, which start again in each
    // task: with the site's count in one, a task that makes a small tree
    // would open a region every time it ran, and pay for it every time.
    // The count is in the memory the threads share.
    let tasks = program(
        r#"
pub fn f(rounds: Int) -> Int with Spawn = (spawn work("leaf", rounds)).join().unwrap_or(-1)
"#,
    );
    let alone = program(
        r#"
pub fn f(rounds: Int) -> Int = work("leaf", rounds)
"#,
    );
    assert_eq!(global_sets_in(&wasm_no_trace(&tasks), "work"), 0);
    // (Without threads it is a global, as the heap's end is.)
    assert!(global_sets_in(&wasm_no_trace(&alone), "work") > 0);
}

/// How many calls of the function named `name` the module has.
fn calls_of(wasm: &[u8], name: &str) -> usize {
    let mut index = None;
    let mut bodies = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        match payload.unwrap() {
            wasmparser::Payload::CustomSection(c) => {
                if let wasmparser::KnownCustom::Name(names) = c.as_known() {
                    for part in names {
                        if let wasmparser::Name::Function(map) = part.unwrap() {
                            for n in map {
                                let n = n.unwrap();
                                if n.name == name {
                                    index = Some(n.index);
                                }
                            }
                        }
                    }
                }
            }
            wasmparser::Payload::CodeSectionEntry(body) => bodies.push(body),
            _ => {}
        }
    }
    // A function nothing calls is left out of the module.
    let Some(index) = index else {
        return 0;
    };
    let mut calls = 0;
    for body in bodies {
        for op in body.get_operators_reader().unwrap() {
            if matches!(op.unwrap(), wasmparser::Operator::Call { function_index } if function_index == index)
            {
                calls += 1;
            }
        }
    }
    calls
}

#[test]
fn a_page_with_tasks_opens_no_region() {
    // A page's tasks run in one instance and share its cache of freed
    // objects: a task that waits in a region (for a reply, a clock) would
    // leave the task that runs next in it, whose objects would go back
    // with the region while it still reads them.
    let src = program(
        r#"
pub fn f(rounds: Int) -> Int with Spawn {
  let a = spawn work("leaf", rounds)
  a.join().unwrap_or(-1) + work("leaf", rounds)
}
"#,
    );
    assert_eq!(regions(&src), 1);
    let build = |page: bool| {
        let program = ayu::check(&src).unwrap();
        ayu::generate_with(
            &program,
            ayu::codegen::Options {
                trace: false,
                page,
                ..Default::default()
            },
        )
    };
    assert_eq!(calls_of(&build(false), "ayu.region_begin"), 1);
    assert_eq!(calls_of(&build(true), "ayu.region_begin"), 0);
    // (Found by its name: the page's other functions have theirs.)
    assert_eq!(calls_of(&build(true), "ayu.region_end"), 1, "`ayu.fail`'s");
    assert!(calls_of(&build(true), "work") > 0);
}
