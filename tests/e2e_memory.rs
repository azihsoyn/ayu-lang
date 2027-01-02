// Memory: reference counts, moves, borrows, reuse in place, and what the compiler expands.
mod common;
use common::*;

#[test]
fn recursive_data_and_heap_growth() {
    // Builds a 100k-element list, which needs many memory pages.
    let src = r#"
enum List { Nil, Cons(Int, List) }
fn range(n: Int) -> List {
  var acc = Nil
  var i = n
  while i > 0 {
    acc = Cons(i, acc)
    i = i - 1
  }
  acc
}
// Iterative, because 100k-deep recursion would exhaust the call stack.
fn sum(xs: List) -> Int {
  var acc = 0
  var cur = xs
  var done = false
  while !done {
    match cur {
      Nil => { done = true }
      Cons(x, rest) => {
        acc = acc + x
        cur = rest
      }
    }
  }
  acc
}
pub fn f(n: Int) -> Int = sum(range(n))
"#;
    assert_eq!(call(src, "f", &[10]), Some(55));
    assert_eq!(call(src, "f", &[100_000]), Some(5_000_050_000));
}

#[test]
fn memory_is_reused() {
    let wasm = wasm(&std::fs::read_to_string("tests/data/churn.ayu").unwrap());
    // Every iteration builds and drops lists, strings, a struct and a closure.
    // Results check that nothing was freed while still in use.
    let (small, pages_small) = run_and_measure(&wasm, "churn", 1_000);
    let (large, pages_large) = run_and_measure(&wasm, "churn", 20_000);
    assert_eq!((small, large), (4894, 128900));
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
    // Dropping a long list loops instead of recursing.
    let (sum, _) = run_and_measure(&wasm, "long_list", 1_000_000);
    assert_eq!(sum, 499_999_500_000);
}

#[test]
fn reference_counting_edge_cases() {
    // `ensures` on a String result, `return` from a loop, guards that fail
    // after binding, fields of temporaries, and a closure capturing a string.
    let wasm = wasm(&std::fs::read_to_string("tests/data/rc_edges.ayu").unwrap());
    let expected = |n: i64| -> i64 {
        (0..n)
            .map(|i| {
                let label = format!("b{i}").len() as i64;
                let area = if i % 2 == 0 { i * 3 } else { i * 2 + 1 };
                // first_long(20) finds no 7-character item, so it returns "none".
                4 + label + area + (3 + 1) + (3 + 2) + 4
            })
            .sum()
    };
    let (small, pages_small) = run_and_measure(&wasm, "edges", 100);
    let (large, pages_large) = run_and_measure(&wasm, "edges", 10_000);
    assert_eq!((small, large), (expected(100), expected(10_000)));
    assert_eq!(pages_small, pages_large);
}

// ---------------------------------------- a String added to in place

/// `a + b` writes `b` after `a` in `a`'s memory when nothing else holds
/// `a`: a string that something else holds is never changed, and a loop of
/// `s = s + part` takes time in proportion to what it builds.
#[test]
fn a_string_is_added_to_in_place_only_when_nothing_else_holds_it() {
    let src = r#"
struct Kept { text: String }

fn long(tag: String) -> String = tag + "-0123456789012345678901234567890123456789"

pub fn main() with Stdio {
  // A second variable holds it: it stays as it was.
  var s = long("a")
  let kept = s
  s = s + "!"
  s = s + "?"
  print("${kept.len()} ${s.len()} ${kept == long("a")} ${s == long("a") + "!?"}")
  // Twice from the same string, which is read again after each.
  let base = long("b")
  let x = base + "x"
  let y = base + "y"
  print("${base == long("b")} ${x == long("b") + "x"} ${y == long("b") + "y"}")
  // A literal on the left, each time round.
  var i = 0
  var all = ""
  while i < 3 {
    let piece = "0123456789012345678901234567890123456789" + "${i}"
    all = all + piece + ","
    i = i + 1
  }
  print(all.len())
  // In a field, in a list, and in a closure.
  let k = Kept { text: long("c") }
  let more = k.text + "+"
  let list = [long("d"), long("e")].to_list()
  let first = list.get(0).unwrap_or("") + "+"
  let held = long("f")
  let show = fn() -> String { held }
  let longer = held + "+"
  print("${k.text == long("c")} ${more.len()} ${list.get(0).unwrap_or("") == long("d")} ${first.len()}")
  print("${show() == long("f")} ${longer == long("f") + "+"}")
  // What was added to in place reads as the whole text.
  var t = long("g")
  var n = 0
  while n < 50 {
    t = t + "${n}"
    n = n + 1
  }
  print("${t.len()} ${t.ends_with("4849")} ${t.starts_with("g-0123")}")
}

pub fn built(n: Int) -> Int {
  var s = ""
  var i = 0
  while i < n {
    s = s + "part ${i % 10},"
    i = i + 1
  }
  s.len()
}

// Built and dropped `rounds` times: what is added to is freed.
pub fn again(rounds: Int) -> Int {
  var total = 0
  var k = 0
  while k < rounds {
    total = total + built(500)
    k = k + 1
  }
  total
}
"#;
    assert_eq!(
        lines(src),
        [
            "42 44 true true",
            "true true true",
            "126",
            "true 43 true 43",
            "true true",
            "132 true true",
        ]
    );
    let wasm = wasm(src);
    assert_eq!(run(&wasm, "built", &[1000], false).unwrap().0, Some(7000));
    assert_linear(&wasm, "built", 2_000);
    let (small, pages_small) = run_and_measure(&wasm, "again", 10);
    let (large, pages_large) = run_and_measure(&wasm, "again", 2_000);
    assert_eq!((small, large), (35_000, 7_000_000));
    assert_eq!(pages_small, pages_large);

    // The same in a task, where counts change atomically.
    let threaded = r#"
fn long(tag: String) -> String = tag + "-0123456789012345678901234567890123456789"

fn in_task(n: Int) -> Int with Spawn {
  var s = long("t")
  let kept = s
  var i = 0
  while i < n {
    s = s + "ab"
    i = i + 1
  }
  if kept == long("t") { s.len() - kept.len() } else { -2 }
}

pub fn spawned(n: Int) -> Int with Spawn = (spawn in_task(n)).join().unwrap_or(-1)
"#;
    assert_eq!(call(threaded, "spawned", &[1000]), Some(2000));
}

/// `text = text + "w${n},"` adds each part to `text` in turn. What is
/// built is the same string, the parts are evaluated in the order they are
/// written, and a string that something else holds is not changed.
#[test]
fn the_parts_of_what_is_added_to_a_string_go_in_one_by_one() {
    let src = r#"
fn long(tag: String) -> String = tag + "-0123456789012345678901234567890123456789"

fn noisy(n: Int) -> Int with Stdio {
  print("part ${n}")
  n
}

pub fn main() with Stdio {
  // The parts in order, each evaluated once.
  var s = long("a")
  s = s + "<${noisy(1)}|${noisy(2)}>" + "${noisy(3)}"
  print(s)
  // A part that reads the string being added to.
  var t = long("b")
  t = t + "[${t.len()}:${t}]"
  print(t)
  // Held by another variable: that one stays as it was.
  var u = long("c")
  let kept = u
  u = u + "x${1}y${2}z"
  u = u + "x${3}y${4}z"
  print("${kept == long("c")} ${u == long("c") + "x1y2zx3y4z"}")
  // Short strings, a literal on the left, and parts in brackets.
  var v = ""
  var i = 0
  while i < 4 {
    v = v + "${i}" + ("-" + ("${i * 2}" + ";"))
    i = i + 1
  }
  print(v)
  // A part that is itself built from the string.
  var w = long("d")
  w = w + (w + "!") + "${w.len()}"
  print(w)
}

pub fn built(n: Int) -> Int {
  var s = ""
  var i = 0
  while i < n {
    s = s + "part ${i % 10}, ${i % 7};"
    i = i + 1
  }
  s.len()
}

pub fn again(rounds: Int) -> Int {
  var total = 0
  var k = 0
  while k < rounds {
    total = total + built(500)
    k = k + 1
  }
  total
}
"#;
    let a = "a-0123456789012345678901234567890123456789";
    let b = "b-0123456789012345678901234567890123456789";
    let d = "d-0123456789012345678901234567890123456789";
    assert_eq!(
        lines(src),
        [
            "part 1".to_string(),
            "part 2".to_string(),
            "part 3".to_string(),
            format!("{a}<1|2>3"),
            format!("{b}[42:{b}]"),
            "true true".to_string(),
            "0-0;1-2;2-4;3-6;".to_string(),
            format!("{d}{d}!42"),
        ]
    );
    let wasm = wasm(src);
    assert_eq!(run(&wasm, "built", &[1000], false).unwrap().0, Some(10_000));
    assert_linear(&wasm, "built", 2_000);
    let (small, pages_small) = run_and_measure(&wasm, "again", 10);
    let (large, pages_large) = run_and_measure(&wasm, "again", 2_000);
    assert_eq!((small, large), (50_000, 10_000_000));
    assert_eq!(pages_small, pages_large);
}

// ------------------------------- values returned without their cell

/// A function returns a `Result` or an `Option` as its tag and fields, and
/// the caller makes the cell where it needs one: whatever the caller does
/// with it, the value is the same, and what is no longer used is freed.
#[test]
fn a_result_or_an_option_is_returned_whole_however_it_is_taken() {
    let src = std::fs::read_to_string("tests/data/unboxed.ayu").unwrap();
    let wasm = wasm(&src);
    let len = |s: String| s.len() as i64;
    let parse = |i: i64| {
        if i % 7 == 0 {
            Err(format!("bad {i}"))
        } else {
            Ok(i % 10)
        }
    };
    let text = |i: i64| {
        if i % 3 == 0 {
            len(format!("e{i}")) + 100
        } else {
            len(format!("v{i}"))
        }
    };
    let label = |i: i64| {
        if i % 4 == 0 { 0 } else { len(format!("l{i}")) }
    };
    let round = |i: i64| -> i64 {
        let a = parse(i).map_or_else(len, |v| v * 2);
        let b = parse(i).map_or(1, |v| v * 2);
        let c = text(i);
        let c2 = 2 * text(i);
        let d = label(i);
        let d2 = label(i);
        let e = if i % 5 == 0 {
            2
        } else if i as f64 / 2.0 > 2.0 {
            1
        } else {
            0
        };
        let f = if i % 6 == 0 { 3 } else { 1 };
        let g = match parse(i) {
            Ok(v) if v > 3 => 1,
            Ok(_) => 2,
            Err(_) => 3,
        };
        let g2 = match i % 3 {
            0 => 200,
            1 => 100,
            _ => i % 10,
        };
        let h = parse(i).unwrap_or(50);
        let k = if i % 2 == 0 {
            7
        } else {
            match parse(i) {
                Err(e) => len(e),
                Ok(v) if v > 5 => 3,
                Ok(v) => v,
            }
        };
        let j = label(i);
        a + b + c + c2 + d + d2 + e + f + g + g2 + h + k + j
    };
    let expected = |n: i64| (0..n).map(round).sum::<i64>();
    let (small, pages_small) = run_and_measure(&wasm, "rounds", 200);
    let (large, pages_large) = run_and_measure(&wasm, "rounds", 20_000);
    assert_eq!((small, large), (expected(200), expected(20_000)));
    assert_eq!(pages_small, pages_large);
}

#[test]
fn the_ok_path_of_question_mark_does_not_allocate() {
    // `?` takes `Ok` apart as before: its arm builds and calls nothing, and
    // only the `Err` arm reads the provenance.
    let src = "fn g(n: Int) -> Result[Int, String] = if n > 0 { Ok(n) } else { Err(\"no\") }
fn f(n: Int) -> Result[Int, String] {
  let a = g(n)?
  let b = g(a)?
  Ok(a + b)
}
pub fn main() -> Int = f(2).unwrap_or(0)";
    assert_eq!(call(src, "main", &[]), Some(4));
    let typed = ayu::check(src).unwrap();
    let f = typed.funcs.iter().find(|f| f.name == "f").unwrap();
    use ayu::typeck::{TExpr, TExprKind, TPat};
    fn builds(e: &TExpr) -> bool {
        let mut found = matches!(
            e.kind,
            TExprKind::Alloc { .. } | TExprKind::Call(..) | TExprKind::CallClosure { .. }
        );
        ayu::typeck::for_each_child_ref(e, &mut |c| found |= builds(c));
        found
    }
    let mut arms = 0;
    fn walk(e: &TExpr, arms: &mut usize, builds: &dyn Fn(&TExpr) -> bool) {
        if let TExprKind::Match { arms: xs, .. } = &e.kind {
            for a in xs {
                match &a.pat {
                    TPat::Ctor {
                        tag: Some(0),
                        fields,
                    } => {
                        assert_eq!(fields.len(), 1);
                        assert!(!builds(&a.body), "the Ok arm builds nothing");
                        *arms += 1;
                    }
                    // The error and its provenance, bound for the new `Err`.
                    TPat::Ctor {
                        tag: Some(1),
                        fields,
                    } => {
                        assert!(matches!(
                            fields.as_slice(),
                            [(TPat::Bind(_), _), (TPat::Bind(_), _)]
                        ));
                    }
                    _ => {}
                }
            }
        }
        ayu::typeck::for_each_child_ref(e, &mut |c| walk(c, arms, builds));
    }
    walk(&f.body, &mut arms, &builds);
    assert_eq!(arms, 2);
}

#[test]
fn split_copies_each_part_once() {
    let src = r#"
fn show(s: String, sep: String) -> String = "[" + s.split(sep).join("|") + "]"

pub fn main() with Stdio {
  print(show("a,b,,c", ","))
  print(show(",a,", ","))
  print(show(",", ","))
  print(show("", ","))
  print(show("abc", ","))
  print(show("abc", "abc"))
  print(show("abc", "abcd"))
  print(show("a--b---c--", "--"))
  print(show("aaa", "aa"))
  print(show("鮎 と 川", " "))
  print(show("鮎と川と海", "と"))
  print(show("no separator", ""))
}

// `"x,"` doubled `k` times: 2^k parts and an empty one.
pub fn parts(k: Int) -> Int {
  var text = "x,"
  var i = 0
  while i < k {
    text = text + text
    i = i + 1
  }
  let all = text.split(",")
  all.len() * 10 + all.fold(0, fn(n: Int, p: String) -> Int { if p.len() > n { p.len() } else { n } })
}
"#;
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "[a|b||c]",
            "[|a|]",
            "[|]",
            "[]",
            "[abc]",
            "[|]",
            "[abc]",
            "[a|b|-c|]",
            "[|a]",
            "[鮎|と|川]",
            "[鮎|川|海]",
            "[no separator]",
        ]
    );
    // Half a million parts of a megabyte of text. Slicing off the rest of
    // the text after each part would copy 250 GB.
    let wasm = wasm(src);
    let start = std::time::Instant::now();
    assert_eq!(
        run(&wasm, "parts", &[19], false).unwrap().0,
        Some(((1 << 19) + 1) * 10 + 1)
    );
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
}

#[test]
fn the_prelude_is_compiled_only_when_used() {
    let names = |src: &str| -> Vec<String> {
        ayu::check(src)
            .unwrap()
            .funcs
            .iter()
            .map(|f| f.name.clone())
            .collect()
    };
    assert_eq!(names("pub fn f() -> Int = 1"), ["f"]);
    assert_eq!(
        names("pub fn f() -> Int = \"a b\".split(\" \").len()"),
        ["f", "string_split"]
    );
}

// ------------------------------------------------------------------ Perceus

#[test]
fn last_uses_are_moves() {
    let src = std::fs::read_to_string("tests/data/moves.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        ["ab/ab", "ababab", "ab!", "azz", "e ee", "gx/gx", "18"]
    );
    let wasm = wasm(&src);
    let (small, pages_small) = run_and_measure(&wasm, "churn", 10);
    let (_, pages_large) = run_and_measure(&wasm, "churn", 20_000);
    assert_eq!(small, 385);
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
}

#[test]
fn moves_replace_reference_increments() {
    // Every parameter's only read is a move, so no reference is added.
    let src = "fn both(a: String, b: String) -> String = a + b\npub fn f(s: String, t: String) -> String = both(s, t)";
    let typed = ayu::check(src).unwrap();
    let f = typed.funcs.iter().find(|f| f.name == "f").unwrap();
    let mut moves = 0;
    let mut reads = 0;
    fn count(e: &ayu::typeck::TExpr, moves: &mut usize, reads: &mut usize) {
        match e.kind {
            ayu::typeck::TExprKind::Move(_) => *moves += 1,
            ayu::typeck::TExprKind::Local(_) => *reads += 1,
            _ => {}
        }
        ayu::typeck::for_each_child_ref(e, &mut |c| count(c, moves, reads));
    }
    count(&f.body, &mut moves, &mut reads);
    assert_eq!((moves, reads), (2, 0));
    // In a loop, a variable read again on the next iteration is not moved.
    let src =
        "pub fn g(s: String) -> Int { var n = 0\n while n < 3 { n = n + (s + \"\").len() }\n n }";
    let typed = ayu::check(src).unwrap();
    let g = typed.funcs.iter().find(|f| f.name == "g").unwrap();
    let (mut moves, mut reads) = (0, 0);
    count(&g.body, &mut moves, &mut reads);
    assert_eq!(moves, 0);
}

#[test]
fn inspected_parameters_are_borrowed() {
    let src = std::fs::read_to_string("tests/data/borrow.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["5 15 3 2 5", "n=5 m=6", "12", "6 25", "3 3 15", "5"]);
    assert!(failures(&src).is_empty());
    // The test block spawns, so this is a module with threads (atomic counts).
    let wasm = wasm(&src);
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        (result, host.memory_pages)
    };
    let (small, pages_small) = pages(10);
    let (_, pages_large) = pages(5_000);
    assert_eq!(small, Some(1310));
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
    let typed = ayu::check(&src).unwrap();
    let borrowed = |name: &str| {
        let f = typed.funcs.iter().find(|f| f.name == name).unwrap();
        (0..f.params.len())
            .map(|i| f.borrowed.get(i) == Some(&true))
            .collect::<Vec<_>>()
    };
    // Only inspected: matched, or passed on to a borrowed parameter.
    for name in ["length", "second", "size", "total", "with_contract"] {
        assert_eq!(borrowed(name), [true], "{name} borrows its parameter");
    }
    assert_eq!(borrowed("sum"), [true, false]);
    // `label` is read into a new string; `xs` only passed to `length`.
    assert_eq!(borrowed("tag"), [false, true]);
    // Returned, or taken apart to reuse its memory: owned.
    for name in ["keep", "insert", "heads", "build"] {
        assert!(!borrowed(name).contains(&true), "{name} owns its parameter");
    }
    // Spawned functions are called by a new thread, which passes references.
    assert_eq!(borrowed("worker"), [false, false]);
}

#[test]
fn a_borrowed_argument_outlives_the_later_arguments() {
    // `f` and `g` borrow their lists. `b` is read last inside `g(b)`, but
    // `f` reads it after that, so it must not be dropped when `g` returns.
    let src = "fn f(a: List[Int], x: Int) -> Int = match a { Nil => x, Cons(h, _) => h + x }\nfn g(a: List[Int]) -> Int = match a { Nil => 0, Cons(_, _) => 1 }\npub fn h() -> Int {\n  let b = [7, 8].to_list()\n  f(b, g(b) + 1)\n}";
    assert_eq!(call(src, "h", &[]), Some(9));
    let src = "struct Bx { t: List[Int], n: Int }\nfn peek(b: Bx) -> Int = b.n\nfn put(b: Bx, v: Int) -> Bx = Bx { t: Cons(v, b.t), n: v }\npub fn h() -> Int {\n  let b = Bx { t: [1, 2].to_list(), n: 2 }\n  let c = put(b, peek(b) + 1)\n  c.n * 10 + c.t.len()\n}";
    assert_eq!(call(src, "h", &[]), Some(33));
}

#[test]
fn cells_are_reused_in_place() {
    let src = std::fs::read_to_string("tests/data/reuse.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "<1>,<2>,<3>,<4>,<5> <2>,<3>,<4>,<5>,<6>",
            "<3>,<7>,<5>",
            "<1>,<2>,<3>,<3>,<3>,<3>",
            "<4>",
            "7",
            "35"
        ]
    );
    assert!(failures(&src).is_empty());
    // The test block spawns, so this is a module with threads (atomic counts).
    let wasm = wasm(&src);
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        (result, host.memory_pages)
    };
    let (small, _) = pages(3);
    assert_eq!(small, Some(5961));
    // Rounds in a region and rounds without one (`src/region.rs`) take
    // more memory than either alone, but no more with more rounds.
    let (_, pages_small) = pages(500);
    let (_, pages_large) = pages(50_000);
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
    // The matches that build a cell like the one they take apart can reuse it.
    let typed = ayu::check(&src).unwrap();
    // (`swap` builds `Err(x)` from a plain value, which starts a provenance
    // with a call: SPEC §5.)
    for name in ["inc", "show", "pairs", "clamp", "until_zero"] {
        let f = typed.funcs.iter().find(|f| f.name == name).unwrap();
        let mut found = false;
        fn walk(e: &ayu::typeck::TExpr, found: &mut bool) {
            if let ayu::typeck::TExprKind::Match { reuse: Some(_), .. } = e.kind {
                *found = true;
            }
            ayu::typeck::for_each_child_ref(e, &mut |c| walk(c, found));
        }
        walk(&f.body, &mut found);
        assert!(found, "{name} reuses its cells");
    }
}

/// A struct taken apart is reused for a value of its size, as a
/// constructor's cell is: a struct of as many fields, or a constructor's
/// value with one field fewer (its tag takes a slot). One that something
/// else holds is left as it was.
#[test]
fn a_struct_taken_apart_is_reused_in_place() {
    let src = r#"
struct Part { of: Array[Int], from: Int, count: Int }
struct Pair { a: Int, b: Int }

fn walk(p: Part, acc: Int) -> Int = match p {
  Part { of, from, count } => if count <= 0 { acc } else {
    walk(Part { of: of, from: from + 1, count: count - 1 }, acc + of.at(from))
  },
}

fn numbers(n: Int) -> Array[Int] {
  var a: Array[Int] = Array.new()
  var i = 0
  while i < n { a = a.push(i * 7 % 13); i = i + 1 }
  a
}

pub fn walked(n: Int) -> Int {
  let a = numbers(n)
  walk(Part { of: a, from: 0, count: a.len() }, 0)
}

fn step(p: Pair) -> Pair = match p {
  Pair { a, b } => Pair { a: b, b: a + b },
}

// A struct of two fields becomes `Some`, of one field and its tag.
fn total(p: Pair) -> Option[Int] = match p {
  Pair { a, b } => Some(a + b),
}

// And `Some` of one field becomes a struct of two.
fn pair(o: Option[Int]) -> Pair = match o {
  Some(x) => Pair { a: x, b: x + 1 },
  None => Pair { a: 0, b: 0 },
}

// Stepped many times in a loop: the same object each time.
pub fn churn(n: Int) -> Int {
  var p = Pair { a: 0, b: 1 }
  var i = 0
  while i < n {
    p = step(p)
    p = pair(total(p))
    p = Pair { a: p.a % 1000, b: p.b % 1000 }
    i = i + 1
  }
  p.a + p.b
}

pub fn main() with Stdio {
  // Held twice: the first is as it was after the second is stepped.
  let p = Pair { a: 2, b: 3 }
  let q = step(p)
  print("${p.a} ${p.b} ${q.a} ${q.b}")
  let kept = Some(5)
  let made = pair(kept)
  print("${kept} ${made.a} ${made.b} ${total(made)} ${total(p)} ${p.a}")
  print("${walked(10)} ${churn(50)}")
}
"#;
    assert_eq!(
        lines(src),
        ["2 3 3 5", "Some(5) 5 6 Some(11) Some(5) 2", "55 497"]
    );
    let wasm = wasm(src);
    // No more memory for more rounds.
    let pages = |n: i64| run(&wasm, "churn", &[n], false).unwrap().1.memory_pages;
    assert_eq!(pages(10), pages(100_000));
    let typed = ayu::check(src).unwrap();
    for name in ["walk", "step", "total", "pair"] {
        let f = typed.funcs.iter().find(|f| f.name == name).unwrap();
        let mut found = false;
        fn reuses(e: &ayu::typeck::TExpr, found: &mut bool) {
            if let ayu::typeck::TExprKind::Match { reuse: Some(_), .. } = e.kind {
                *found = true;
            }
            ayu::typeck::for_each_child_ref(e, &mut |c| reuses(c, found));
        }
        reuses(&f.body, &mut found);
        assert!(found, "{name} reuses what it takes apart");
    }
}

#[test]
fn a_matched_variable_moves_when_some_arms_drop_it() {
    let src = std::fs::read_to_string("tests/data/match_moves.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["2015", "18", "150", "110", "10", "12"]);
    let wasm = wasm(&src);
    let (small, pages_small) = run_and_measure(&wasm, "churn", 3);
    let (_, pages_large) = run_and_measure(&wasm, "churn", 5_000);
    assert_eq!(small, 6190);
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
    // For each `match` on a variable in the function: whether the variable
    // moves in, and which arms give it a reference back.
    let typed = ayu::check(&src).unwrap();
    let matches = |name: &str| {
        let f = typed.funcs.iter().find(|f| f.name == name).unwrap();
        let mut found = Vec::new();
        fn walk(e: &ayu::typeck::TExpr, found: &mut Vec<(bool, Vec<bool>)>) {
            if let ayu::typeck::TExprKind::Match { scrut, arms, .. } = &e.kind {
                found.push((
                    matches!(scrut.kind, ayu::typeck::TExprKind::Move(_)),
                    arms.iter().map(|a| a.restore.is_some()).collect(),
                ));
            }
            ayu::typeck::for_each_child_ref(e, &mut |c| walk(c, found));
        }
        walk(&f.body, &mut found);
        found
    };
    assert_eq!(matches("bump"), [(true, vec![false, true])]);
    assert_eq!(matches("rest_or_self"), [(true, vec![false, true, false])]);
    // The first arm's guard reads `rest`, and may send it on to the second.
    assert_eq!(matches("guarded"), [(true, vec![true, false, true])]);
    assert_eq!(matches("twice"), [(true, vec![true, true, false, true])]);
    assert_eq!(matches("words"), [(true, vec![false, true])]);
}

#[test]
fn values_without_fields_are_not_allocated() {
    // `Dot`, `None` and `Unit {}` are static objects: an array of 200,000
    // of them takes the memory of the array alone, as one of integers does.
    let src = r#"
enum Shape { Dot, Sq(Int) }
struct Unit {}
pub fn ints(n: Int) -> Int {
  var a: Array[Int] = Array.with_capacity(n)
  var i = 0
  while i < n {
    a = a.push(i)
    i = i + 1
  }
  a.len()
}
pub fn dots(n: Int) -> Int {
  var a: Array[Shape] = Array.with_capacity(n)
  var i = 0
  while i < n {
    a = a.push(Dot)
    i = i + 1
  }
  var dots = 0
  var k = 0
  while k < n {
    dots = dots + match a.at(k) { Dot => 1, Sq(side) => side }
    k = k + 1
  }
  dots
}
fn second(a: Unit, b: Unit) -> Unit = b
fn size(xs: List[Int]) -> Int = xs.len()
pub fn mixed(n: Int) -> Int {
  var total = 0
  var i = 0
  while i < n {
    let u = second(Unit {}, Unit {})
    let o: Option[Int] = if i % 2 == 0 { None } else { Some(i) }
    total = total + size(Nil) + match o { None => 1, Some(v) => v % 3 } + match Sq(i) { Dot => 0, Sq(side) => side % 2 }
    i = i + 1
  }
  total
}
"#;
    let wasm = wasm(src);
    let (ints, pages_ints) = run_and_measure(&wasm, "ints", 200_000);
    let (dots, pages_dots) = run_and_measure(&wasm, "dots", 200_000);
    assert_eq!((ints, dots), (200_000, 200_000));
    assert_eq!(pages_ints, pages_dots);
    // Static objects are neither freed nor reused, and the others still are.
    let expected = |n: i64| {
        (0..n)
            .map(|i| if i % 2 == 0 { 1 } else { i % 3 } + i % 2)
            .sum::<i64>()
    };
    let (small, pages_small) = run_and_measure(&wasm, "mixed", 100);
    let (large, pages_large) = run_and_measure(&wasm, "mixed", 100_000);
    assert_eq!((small, large), (expected(100), expected(100_000)));
    assert_eq!(pages_small, pages_large);
}

#[test]
fn closure_bodies_borrow_the_closure() {
    let src = std::fs::read_to_string("tests/data/closure_calls.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "20", "14", "15011", "18", "9", "123", "n7m8", "15", "#1#2#3"
        ]
    );
    assert!(failures(&src).is_empty());
    // The test block spawns, so this is a module with threads (atomic counts).
    let wasm = wasm(&src);
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        (result, host.memory_pages)
    };
    let (small, pages_small) = pages(3);
    let (_, pages_large) = pages(5_000);
    assert_eq!(small, Some(45450));
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
    // Every closure body borrows its first parameter, the closure.
    let typed = ayu::check(&src).unwrap();
    let closures: Vec<_> = typed.funcs.iter().filter(|f| f.closure).collect();
    assert!(closures.len() >= 5);
    for f in closures {
        assert_eq!(f.borrowed.first(), Some(&true), "{}", f.name);
    }
}

#[test]
fn variables_assigned_borrowed_values_are_borrowed() {
    let src = std::fs::read_to_string("tests/data/borrow_vars.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["27", "133", "1", "900", "606", "2707", "52"]);
    assert!(failures(&src).is_empty());
    // The test block spawns, so this is a module with threads (atomic counts).
    let wasm = wasm(&src);
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        (result, host.memory_pages)
    };
    let (small, pages_small) = pages(3);
    let (_, pages_large) = pages(5_000);
    assert_eq!(small, Some(842));
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
    // For the first parameter and then each variable assigned in the
    // function that is not a number or a flag: whether it is borrowed.
    let typed = ayu::check(&src).unwrap();
    let borrowed = |name: &str| {
        let f = typed.funcs.iter().find(|f| f.name == name).unwrap();
        let mut vars = Vec::new();
        fn walk(e: &ayu::typeck::TExpr, vars: &mut Vec<u32>) {
            if let ayu::typeck::TExprKind::SetLocal(i, _) = e.kind
                && !vars.contains(&i)
            {
                vars.push(i);
            }
            ayu::typeck::for_each_child_ref(e, &mut |c| walk(c, vars));
        }
        walk(&f.body, &mut vars);
        let plain = [ayu::types::Types::INT, ayu::types::Types::BOOL];
        vars.retain(|i| !plain.contains(&f.locals[*i as usize - f.params.len()]));
        std::iter::once(0)
            .chain(vars)
            .map(|i| f.borrowed.get(i as usize) == Some(&true))
            .collect::<Vec<_>>()
    };
    // Only inspected, and assigned only borrowed values.
    for name in ["chars", "both", "has"] {
        assert_eq!(borrowed(name), [true, true], "{name}");
    }
    assert_eq!(borrowed("skip"), [true, true, true]);
    // Returned, assigned a new value, kept by a closure, or assigned a
    // parameter that is itself returned: owned, and so is the parameter.
    for name in ["after", "padded", "longest"] {
        assert_eq!(borrowed(name), [false, false], "{name}");
    }
    assert_eq!(borrowed("later"), [false, false, false]);
}

#[test]
fn a_field_moves_out_at_the_last_use_of_its_object() {
    let src = std::fs::read_to_string("tests/data/field_moves.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "14",
            "5014",
            "bag:14",
            "1003",
            "20",
            "19",
            "g!!! 15",
            r#"{"a": 1, "b": 2} {"b": 20, "c": 3}"#
        ]
    );
    assert!(failures(&src).is_empty());
    // The test block spawns, so this is a module with threads (atomic counts).
    let wasm = wasm(&src);
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        (result, host.memory_pages)
    };
    let (small, pages_small) = pages(3);
    let (_, pages_large) = pages(5_000);
    assert_eq!(small, Some(1752));
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
    // For each field read of a variable in the function, in order: whether
    // the variable moves into it.
    let typed = ayu::check(&src).unwrap();
    let func = |name: &str| typed.funcs.iter().find(|f| f.name == name).unwrap();
    let moves = |name: &str| {
        let mut found = Vec::new();
        fn walk(e: &ayu::typeck::TExpr, found: &mut Vec<bool>) {
            if let ayu::typeck::TExprKind::Load { obj, .. } = &e.kind {
                match obj.kind {
                    ayu::typeck::TExprKind::Move(_) => found.push(true),
                    ayu::typeck::TExprKind::Local(_) => found.push(false),
                    _ => {}
                }
            }
            ayu::typeck::for_each_child_ref(e, &mut |c| walk(c, found));
        }
        walk(&func(name).body, &mut found);
        found
    };
    assert_eq!(moves("bumped"), [true]);
    // (Twice: in a region, which the object is lent to, and without one.)
    assert_eq!(moves("both"), [false, false, false, true]);
    // `b.label` is read after `b.items`, and is the last use.
    assert_eq!(moves("labelled"), [false, true]);
    // The object is owned, so that its field can move.
    for name in [
        "bumped",
        "both",
        "labelled",
        "Map.insert[String, Int]",
        "Map.remove[String, Int]",
    ] {
        assert_ne!(func(name).borrowed.first(), Some(&true), "{name}");
    }
    // The key `remove` looks for is only hashed and compared: borrowed.
    assert_eq!(func("Map.remove[String, Int]").borrowed.get(1), Some(&true));
    // (A `Map`'s arrays go into variables that are assigned again, each
    // taken out of the map when nothing else holds it: SPEC §9.)
}

/// A part a pattern takes out of a parameter, changed in place: the
/// parameter is owned, so the `match` takes it apart and the part is the
/// only reference when nothing else holds the whole.
#[test]
fn a_part_a_pattern_takes_out_is_changed_in_place() {
    let src = r#"
struct Bag { items: Array[Int], extra: Array[Int], n: Int }

fn empty() -> Bag = Bag { items: Array.new(), extra: Array.new(), n: 0 }

// `push` on what `Some` held.
fn grow(held: Option[Array[Int]], k: Int) -> Array[Int] = match held {
  Some(a) => a.push(k)
  None => Array.new().push(k)
}

// A struct taken apart with `let`.
fn bump(b: Bag, i: Int) -> Bag {
  let Bag { items, extra, n } = b
  Bag { items: items.push(i), extra: extra, n: n + 1 }
}

// The part goes to a function that changes it in place.
fn add(a: Array[Int], k: Int) -> Array[Int] = a.push(k)
fn through(held: Option[Array[Int]], k: Int) -> Array[Int] = match held {
  Some(a) => add(a, k)
  None => Array.new()
}

// A field of the part.
fn inside(held: Option[Bag], i: Int) -> Bag = match held {
  Some(b) => Bag { items: b.items.push(i), extra: b.extra, n: b.n + 1 }
  None => empty()
}

// A part of a part.
fn deep(held: Option[Option[Array[Int]]], k: Int) -> Array[Int] = match held {
  Some(inner) => match inner {
    Some(a) => a.push(k)
    None => Array.new()
  }
  None => Array.new()
}

pub fn grown(n: Int) -> Int {
  var a: Array[Int] = Array.new()
  var i = 0
  while i < n {
    a = grow(Some(a), i)
    i = i + 1
  }
  a.len()
}

pub fn bumped(n: Int) -> Int {
  var b = empty()
  var i = 0
  while i < n {
    b = bump(b, i)
    i = i + 1
  }
  b.items.len() + b.n
}

pub fn passed(n: Int) -> Int {
  var a: Array[Int] = Array.new()
  var i = 0
  while i < n {
    a = through(Some(a), i)
    i = i + 1
  }
  a.len()
}

pub fn within(n: Int) -> Int {
  var b = empty()
  var i = 0
  while i < n {
    b = inside(Some(b), i)
    i = i + 1
  }
  b.items.len() + b.n
}

pub fn deeper(n: Int) -> Int {
  var a: Array[Int] = Array.new()
  var i = 0
  while i < n {
    a = deep(Some(Some(a)), i)
    i = i + 1
  }
  a.len()
}

// What something else holds is copied, and stays as it was.
pub fn kept(n: Int) -> Int {
  let first = Array.filled(n, 7)
  let held = Some(first)
  let more = grow(held, 1)
  let bag = Bag { items: first, extra: first, n: 0 }
  let other = bump(bag, 2)
  let third = inside(Some(bag), 3)
  first.len() * 1000000 + more.len() * 10000 + other.items.len() * 100 + third.items.len() +
    (match held { Some(a) => a.len(), None => 0 }) * 100000000 + bag.items.len() * 10000000000
}

// Nothing is left behind, taken apart or copied.
pub fn churn(n: Int) -> Int {
  var sum = 0
  var i = 0
  while i < n {
    sum = sum + grown(40) + bumped(40) + passed(40) + within(40) + deeper(40) + kept(40) % 7
    i = i + 1
  }
  sum
}
"#;
    assert_eq!(call(src, "grown", &[1000]), Some(1000));
    assert_eq!(call(src, "bumped", &[1000]), Some(2000));
    assert_eq!(call(src, "passed", &[1000]), Some(1000));
    assert_eq!(call(src, "within", &[1000]), Some(2000));
    assert_eq!(call(src, "deeper", &[1000]), Some(1000));
    assert_eq!(call(src, "kept", &[5]), Some(50_505_060_606));
    let wasm = wasm(src);
    for func in ["grown", "bumped", "passed", "within", "deeper"] {
        assert_linear(&wasm, func, 2_000);
    }
    let (_, small) = run_and_measure(&wasm, "churn", 10);
    let (_, large) = run_and_measure(&wasm, "churn", 3_000);
    assert_eq!(small, large, "memory grew with the rounds");
}

/// A field lent to a call (`count(b.items, x)`) is let go when the call
/// returns, so the field can then move out of its object and be changed in
/// place, as it is when the call is not there.
#[test]
fn a_field_lent_to_a_call_is_changed_in_place_after_it() {
    let src = r#"
struct Bag { items: Array[Int], names: List[String], n: Int }

fn count(items: Array[Int], x: Int) -> Int = items.len() + x % 2
fn both(items: Array[Int], names: List[String]) -> Int = items.len() + names.len()

// Lent, then taken out and added to.
fn add(b: Bag, x: Int) -> Bag {
  let seen = count(b.items, x)
  var items = b.items
  items = items.push(x + seen)
  Bag { items: items, names: b.names, n: b.n + 1 }
}

// Two fields lent to one call, and the same field twice.
fn add_two(b: Bag, x: Int) -> Bag {
  let seen = both(b.items, b.names) + count(b.items, x) - count(b.items, x)
  var items = b.items
  items = items.push(x + seen)
  Bag { items: items, names: b.names, n: b.n + 1 }
}

// Lent in a condition, and changed in one branch only.
fn add_some(b: Bag, x: Int) -> Bag {
  if count(b.items, x) % 3 == 0 {
    b
  } else {
    var items = b.items
    items = items.push(x)
    Bag { items: items, names: b.names, n: b.n + 1 }
  }
}

pub fn lent(n: Int) -> Int {
  var b = Bag { items: Array.new(), names: ["a", "b"].to_list(), n: 0 }
  var i = 0
  while i < n { b = add(b, i); i = i + 1 }
  b.items.len() + b.n
}
pub fn lent_two(n: Int) -> Int {
  var b = Bag { items: Array.new(), names: ["a", "b"].to_list(), n: 0 }
  var i = 0
  while i < n { b = add_two(b, i); i = i + 1 }
  b.items.len() + b.n + b.names.len()
}
pub fn lent_some(n: Int) -> Int {
  var b = Bag { items: Array.new(), names: ["a", "b"].to_list(), n: 0 }
  var i = 0
  while i < n { b = add_some(b, i); i = i + 1 }
  b.items.len() + b.n
}

// What was lent is still whole after the call, and an object that
// something else holds is not changed.
pub fn kept(n: Int) -> Int {
  var b = Bag { items: Array.new(), names: ["a"].to_list(), n: 0 }
  var i = 0
  while i < n { b = add(b, i); i = i + 1 }
  let older = b
  let newer = add_two(add(b, 1000), 2000)
  var sum = 0
  for x in older.items { sum = sum + x }
  for x in newer.items { sum = sum + x }
  sum * 1000 + older.items.len() * 10 + newer.items.len() - older.n
}
"#;
    assert_eq!(call(src, "lent", &[1000]), Some(2000));
    assert_eq!(call(src, "lent_two", &[1000]), Some(2002));
    // i: 0..1000, pushed when (len + i % 2) % 3 != 0.
    let some = {
        let mut len = 0i64;
        for i in 0..1000i64 {
            if (len + i % 2) % 3 != 0 {
                len += 1;
            }
        }
        2 * len
    };
    assert_eq!(call(src, "lent_some", &[1000]), Some(some));
    // add: items[i] = i + i + i % 2.
    let older: Vec<i64> = (0..10i64).map(|i| i + i + i % 2).collect();
    let mut newer = older.clone();
    newer.push(1000 + 10);
    newer.push(2000 + 11 + 1);
    let sum: i64 = older.iter().sum::<i64>() + newer.iter().sum::<i64>();
    assert_eq!(call(src, "kept", &[10]), Some(sum * 1000 + 100 + 12 - 10));
    let wasm = wasm(src);
    for func in ["lent", "lent_two", "lent_some"] {
        assert_linear(&wasm, func, 4_000);
    }
}

/// A variable lent to a call (a borrowed parameter) for the last time is
/// released when the call returns, whatever the other arguments are: what
/// the call took out of it is then the only reference.
#[test]
fn a_variable_lent_for_the_last_time_is_released_after_the_call() {
    let src = r#"
fn pick(held: Option[Array[Int]], default: Array[Int]) -> Array[Int] = match held {
  Some(a) => a
  None => default
}

fn longer(a: List[Int], b: List[Int]) -> Int = if a.len() > b.len() { a.len() } else { b.len() }

// The variable first, another argument after it.
pub fn picked(n: Int) -> Int {
  var a: Array[Int] = Array.new()
  var i = 0
  while i < n {
    let held = Some(a)
    let got = pick(held, Array.new())
    a = got.push(i)
    i = i + 1
  }
  a.len()
}

// Not a variable: kept in one for the call.
pub fn direct(n: Int) -> Int {
  var a: Array[Int] = Array.new()
  var i = 0
  while i < n {
    a = pick(Some(a), Array.new()).push(i)
    i = i + 1
  }
  a.len()
}

// The prelude's own.
pub fn unwrapped(n: Int) -> Int {
  var a: Array[Int] = Array.new()
  var i = 0
  while i < n {
    let held = Some(a)
    a = held.unwrap_or(Array.new()).push(i)
    i = i + 1
  }
  a.len()
}

// Lent twice to one call, lent and read by another argument, and read
// again after the call: each is released once, and not before its last use.
pub fn shared(n: Int) -> Int {
  var sum = 0
  var i = 0
  while i < n {
    let xs = [i, i + 1, i + 2].to_list()
    let ys = Cons(i, xs)
    sum = sum + longer(xs, xs) + longer(ys, Cons(1, ys)) + longer(xs, ys)
    let held = Some(Array.filled(3, i))
    let got = pick(held, pick(held, Array.new()))
    sum = sum + got.len() + pick(held, got).len()
    i = i + 1
  }
  sum
}
"#;
    for func in ["picked", "direct", "unwrapped"] {
        assert_eq!(call(src, func, &[1000]), Some(1000), "{func}");
    }
    assert_eq!(call(src, "shared", &[10]), Some(10 * (3 + 5 + 4 + 3 + 3)));
    let wasm = wasm(src);
    for func in ["picked", "direct", "unwrapped"] {
        assert_linear(&wasm, func, 2_000);
    }
    let (_, small) = run_and_measure(&wasm, "shared", 10);
    let (_, large) = run_and_measure(&wasm, "shared", 20_000);
    assert_eq!(small, large, "memory grew with the rounds");
}

#[test]
fn a_field_moves_out_of_a_variable_not_read_again() {
    let src = std::fs::read_to_string("tests/data/field_takes.ayu").unwrap();
    // `main` spawns, so this is a module with threads (atomic counts).
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "a! a/[7, 7]/0",
            r#"bx/[7, 7, 0]/1 ["b/[7, 7]/0", "b/[7, 7]/0"]"#,
            "cx/[7, 7, 0]/1 c/[7, 7]/0",
            "dx/[7, 7, 0]/1 d/[7, 7]/0",
            "o+ o/[7, 7]/0 L",
            "p+ M 0",
            "01234z/[0, 7, 0, 1, 2, 3, 4]/6 01234/[7, 7, 0, 1, 2, 3, 4]/5",
            r#"["base2", "base1", "base0"] base/[7, 7]/0"#,
            "e1! e2/[7, 7]/0",
            "h?"
        ]
    );
    let module = wasm(&src);
    let pages = |n: i64| {
        let (result, host) = run(&module, "churn", &[n], false).unwrap();
        (result, host.memory_pages)
    };
    let (small, pages_small) = pages(3);
    let (_, pages_large) = pages(5_000);
    assert_eq!(small, Some(3 * (1 + 1 + 11 + 2) + 15));
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
    // For each field read in the function, in order (an outer one before
    // the ones it reads through): whether it takes the field.
    let typed = ayu::check(&src).unwrap();
    let takes = |name: &str| {
        let mut found = Vec::new();
        fn walk(e: &ayu::typeck::TExpr, found: &mut Vec<bool>) {
            if let ayu::typeck::TExprKind::Load { take, .. } = &e.kind {
                found.push(*take);
            }
            ayu::typeck::for_each_child_ref(e, &mut |c| walk(c, found));
        }
        let f = typed.funcs.iter().find(|f| f.name == name).unwrap();
        walk(&f.body, &mut found);
        found
    };
    // `d.text` and `d.items` move out; `d.n` is a number. So `d` is owned.
    assert_eq!(takes("grown"), [true, true, false, false]);
    assert_eq!(
        typed
            .funcs
            .iter()
            .find(|f| f.name == "grown")
            .unwrap()
            .borrowed
            .first(),
        None
    );
    // `grown(shared).n` reads no variable; `own.label` and `own.inner.text`
    // (not `own.inner`, which it reads through) move, as other fields of
    // `own` are read after them but not these; `shared.text` does not, as
    // `shared` is read in the next round; `own.inner.items` moves too.
    assert_eq!(
        takes("churn"),
        [false, true, true, false, false, true, false]
    );
}

#[test]
fn a_field_that_moves_out_is_updated_in_place() {
    // The work grows with the rounds, not their square.
    let shapes = r#"
struct Acc { text: Bytes, n: Int }
struct Box { acc: Acc, label: String }

// std/db's `written`, in three lines.
fn grow(a: Acc) -> Acc {
  var text = a.text
  text = text.push(65)
  Acc { text: text, n: a.n + 1 }
}

pub fn grows(n: Int) -> Int {
  var a = Acc { text: Bytes.new(), n: 0 }
  for _ in 0..n {
    a = grow(a)
  }
  a.text.len()
}

// A field of a variable in tail position.
fn pushed(a: Acc) -> Bytes = a.text.push(66)

pub fn tail(n: Int) -> Int {
  var a = Acc { text: Bytes.new(), n: 0 }
  for i in 0..n {
    a = Acc { text: pushed(a), n: i }
  }
  a.text.len()
}

// Rebuilt from its own fields.
pub fn rebuilt(n: Int) -> Int {
  var acc = Acc { text: Bytes.new(), n: 0 }
  for _ in 0..n {
    acc = Acc { text: acc.text.concat("ab".to_bytes()), n: acc.n + 1 }
  }
  acc.text.len()
}

// A field of a field.
pub fn nested(n: Int) -> Int {
  var b = Box { acc: Acc { text: Bytes.new(), n: 0 }, label: "x" }
  for i in 0..n {
    var t = b.acc.text
    t = t.push(67)
    b = Box { acc: Acc { text: t, n: i }, label: b.label }
  }
  b.acc.text.len()
}
"#;
    let shapes = wasm(shapes);
    for func in ["grows", "tail", "rebuilt", "nested"] {
        assert_linear(&shapes, func, 20_000);
    }
    // std/db's statement of n rows, as it was made before it collected its
    // pieces in a List.
    let rows = wasm(&std::fs::read_to_string("tests/data/old_written.ayu").unwrap());
    assert_eq!(
        run_and_measure(&rows, "rows", 3).0,
        "($1), ($2), ($3)".len() as i64 + 3
    );
    assert_linear(&rows, "rows", 5_000);
}

#[test]
fn small_functions_of_numbers_are_expanded_in_place() {
    let src = r#"
fn larger(a: Int, b: Int) -> Int = if a > b { a } else { b }
fn between(x: Float, lo: Float, hi: Float) -> Bool = lo <= x && x <= hi
fn vowel(c: Char) -> Bool = c == 'a' || c == 'e' || c == 'i' || c == 'o' || c == 'u'
fn flip(b: Bool) -> Bool = !b
fn sign(n: Int) -> Int = if n < 0 { -1 } else if n > 0 { 1 } else { 0 }
// Operations that are one instruction: on bits, wrapping, a conversion.
fn rotate(x: Int, n: Int) -> Int = x.bit_or(x.shift_left(32)).shift_right(n).bit_and(4294967295)
fn mix(a: Int, b: Int) -> Int = a.wrapping_mul(31).wrapping_add(b).bit_xor(a.shift_right_unsigned(7))
fn root(x: Float) -> Int = x.sqrt().floor().to_int()
// A check that returns a `Result` or an `Option`: what it ends in is a
// constructor, or the call that makes an `Err`.
fn digit(d: Int) -> Result[Int, String] = if d >= 0 && d <= 9 { Ok(d) } else { Err("not a digit") }
fn even(n: Int) -> Option[Int] = if n.bit_and(1) == 0 { Some(n) } else { None }
fn two(a: Int, b: Int) -> Result[Int, String] {
  let x = digit(a)?
  let y = digit(b)?
  Ok(x * 10 + y)
}

// A division (which fails for 0 where it is written, expanded or not) and
// calls are expanded too; a string is not.
fn half(a: Int, b: Int) -> Int = a / b
fn twice(n: Int) -> Int = larger(n, n) + larger(n, 0)
fn text(n: Int) -> String = "${n}"

fn noisy(n: Int) -> Int with Stdio {
  print(n)
  n
}

fn checked(a: Int, b: Int) -> Int
  requires larger(a, b) >= 0
  ensures result == larger(a, b)
{
  if a > b { a } else { b }
}

pub fn main() with Stdio {
  // Arguments are evaluated once, in order, before the body.
  print(larger(noisy(3), noisy(7)))
  // A call in an argument of a call, and the same function twice.
  print(larger(larger(1, 9), larger(larger(4, 2), 8)))
  print(sign(0 - 5) * 100 + sign(0) * 10 + sign(12))
  print(if between(0.5, 0.0, 1.0) && !between(1.5, 0.0, 1.0) { 1 } else { 0 })
  print(if vowel('e') && !vowel('z') && flip(false) { 1 } else { 0 })
  var total = 0
  var i = 0
  while i < 10 {
    total = total + larger(i, 10 - i)
    i = i + 1
  }
  print(total)
  let pick = fn(a: Int, b: Int) -> Int { larger(a, b) * 2 }
  print(pick(3, 4) + half(9, 2) + twice(5) + text(7).len() + checked(2, 6))
  print([3, 1, 2].to_list().fold(0, fn(m: Int, x: Int) -> Int { larger(m, x) }))
  print(5.compare(3) + 3.compare(5) * 10 + 'a'.compare('a') * 100)
  print(rotate(1, 1) + mix(noisy(2), 3) + root(17.0))
  // Taken apart at once, kept, and passed on.
  print("${two(4, 2).unwrap_or(-1)} ${two(4, 12).unwrap_or(-1)} ${two(noisy(1), 0).unwrap_or(-1)}")
  let kept = digit(11)
  let found = match even(4) {
    Some(n) => n
    None => 0
  }
  let missing = match even(3) {
    Some(n) => n
    None => 0
  }
  print("${kept.unwrap_or(-1)} ${digit(7).unwrap_or(-1)} ${found} ${missing} ${even(8).unwrap_or(0)}")
  match digit(12) {
    Ok(_) => print("ok")
    Err(e) => print(e)
  }
}

pub fn most(a: Int, b: Int) -> Int = larger(sign(a), sign(b))
// A shift by more than 63 fails where it is written, expanded or not.
pub fn turned(n: Int) -> Int = rotate(6, n)
"#;
    // With trace points (calls) and without (bodies in place of calls).
    for wasm in [wasm(src), wasm_no_trace(src)] {
        let out: Vec<String> = run(&wasm, "main", &[], false)
            .unwrap()
            .1
            .output
            .iter()
            .map(|v| v.to_string())
            .collect();
        assert_eq!(
            out,
            [
                "3",
                "7",
                "7",
                "9",
                "-99",
                "1",
                "1",
                "75",
                "29",
                "3",
                "-9",
                "2",
                "2147483717",
                "1",
                "42 -1 10",
                "-1 7 4 0 8",
                "not a digit"
            ]
        );
        assert_eq!(run(&wasm, "turned", &[1], false).unwrap().0, Some(3));
        let failure = format!("{:#}", run(&wasm, "turned", &[64], false).unwrap_err());
        assert!(
            failure.contains("shift by 64 out of range in `shift_right`")
                && failure.contains("in 'rotate'"),
            "{failure}"
        );
        assert_eq!(run(&wasm, "most", &[-4, 0], false).unwrap().0, Some(0));
        assert_eq!(run(&wasm, "most", &[-4, -1], false).unwrap().0, Some(-1));
    }
    // With trace points every call is a span, so the calls stay; without
    // them, the calls of the five small functions are gone.
    let calls = |trace: bool| {
        let typed = ayu::check(src).unwrap();
        let wasm = ayu::generate_with(
            &typed,
            ayu::codegen::Options {
                trace,
                ..Default::default()
            },
        );
        wasmparser::validate(&wasm).expect("generated module must validate");
        let mut names = Vec::new();
        let mut called = Vec::new();
        for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
            match payload.unwrap() {
                wasmparser::Payload::CodeSectionEntry(body) => {
                    for op in body.get_operators_reader().unwrap() {
                        if let wasmparser::Operator::Call { function_index } = op.unwrap() {
                            called.push(function_index);
                        }
                    }
                }
                wasmparser::Payload::CustomSection(c) => {
                    if let wasmparser::KnownCustom::Name(reader) = c.as_known() {
                        for part in reader {
                            if let wasmparser::Name::Function(map) = part.unwrap() {
                                for n in map {
                                    let n = n.unwrap();
                                    names.push((n.index, n.name.to_string()));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        // (A function nothing calls is not in the module.)
        let count = |name: &str| match names.iter().find(|(_, n)| n == name) {
            Some((index, _)) => called.iter().filter(|c| *c == index).count(),
            None => 0,
        };
        [
            count("larger"),
            count("sign"),
            count("between"),
            count("vowel"),
            count("flip"),
            count("rotate"),
            count("mix"),
            count("root"),
            count("digit"),
            count("even"),
            count("half"),
            count("twice"),
            count("text"),
        ]
    };
    // `half` (a division) and `twice` (calls) are bodies of numbers, which
    // are expanded too (`tests/inline_return.rs`); `text` makes a string.
    assert_eq!(calls(false), [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    let traced = calls(true);
    assert!(traced[..12].iter().all(|n| *n > 0), "{traced:?}");
}

/// A small function with variables and `?` in it is expanded where it is
/// called, and those it calls inside it: what it gives, where its errors
/// went, and what it holds on to are what a call's are.
#[test]
fn a_body_with_variables_and_question_marks_is_expanded_in_place() {
    let src = r#"
fn digit(d: Int) -> Result[Int, String] =
  if d >= 0 && d <= 9 { Ok(d) } else { Err("not a digit") }

fn label(n: Int) -> String = "number ${n} of them"

fn pair(a: Int, b: Int) -> Result[Int, String] {
  let x = digit(a)?
  // A variable that holds memory, dropped on each way out.
  let text = label(x)
  let y = digit(b)?
  Ok(x * 10 + y + text.len() - text.len())
}

fn quad(i: Int) -> Result[Int, String] {
  let hi = pair(i % 10, i / 10 % 10)?
  let lo = pair(i / 100 % 10, if i % 7 == 0 { 10 } else { i / 1000 % 10 })?
  Ok(hi * 100 + lo)
}

// Calls itself: expanded once at most, and the call inside stays a call.
fn down(n: Int) -> Result[Int, String] {
  if n == 0 {
    return digit(11)
  }
  let below = down(n - 1)?
  Ok(below + 1)
}

fn first(a: Int, b: Int) -> Option[Int] {
  let x = if a > 0 { Some(a) } else { None }
  let got = x?
  Some(got + b)
}

pub fn sums(n: Int) -> Int {
  var total = 0
  var errors = 0
  var i = 0
  while i < n {
    match quad(i) {
      Ok(v) => total = total + v
      Err(_) => errors = errors + 1
    }
    total = total + first(i % 3, 1).unwrap_or(0)
    i = i + 1
  }
  total * 1000 + errors
}

pub fn main() with Stdio, Log {
  print(sums(2000))
  match pair(12, 3) {
    Ok(_) => print("ok")
    Err(e) => log_error(t"first of the pair: ${e}")
  }
  match quad(7000) {
    Ok(_) => print("ok")
    Err(e) => log_error(t"second pair: ${e}")
  }
  match down(3) {
    Ok(_) => print("ok")
    Err(e) => log_error(t"down: ${e}")
  }
}
"#;
    // The same sums with and without the expansion (trace points keep
    // every call a call).
    let expected = {
        let digit = |d: i64| (0..=9).contains(&d).then_some(d);
        let pair = |a: i64, b: i64| Some(digit(a)? * 10 + digit(b)?);
        let (mut total, mut errors) = (0i64, 0i64);
        for i in 0..2000i64 {
            let last = if i % 7 == 0 { 10 } else { i / 1000 % 10 };
            let quad =
                pair(i % 10, i / 10 % 10).and_then(|hi| Some(hi * 100 + pair(i / 100 % 10, last)?));
            match quad {
                Some(v) => total += v,
                None => errors += 1,
            }
            if i % 3 > 0 {
                total += i % 3 + 1;
            }
        }
        total * 1000 + errors
    };
    for trace in [false, true] {
        let typed = ayu::check(src).unwrap();
        let wasm = ayu::generate_with(
            &typed,
            ayu::codegen::Options {
                trace,
                ..Default::default()
            },
        );
        assert_eq!(
            run(&wasm, "sums", &[2000], false).unwrap().0,
            Some(expected)
        );
        // What the variables held is dropped on every way out.
        let pages = |n: i64| run(&wasm, "sums", &[n], false).unwrap().1.memory_pages;
        assert_eq!(pages(200), pages(40_000), "trace: {trace}");
    }
    // Where an error went names the functions it passed, expanded or not.
    let (out, _) = run_logs("inline-bodies", src, &[], &[]);
    let traces: Vec<String> = out
        .lines()
        .filter_map(|l| {
            let i = l.find("\"err.trace\":")?;
            let rest = &l[i..];
            Some(rest[..rest.find(']')? + 1].to_string())
        })
        .collect();
    assert_eq!(
        traces,
        [
            r#""err.trace":["main.ayu:3 digit","main.ayu:8 pair"]"#,
            r#""err.trace":["main.ayu:3 digit","main.ayu:11 pair","main.ayu:17 quad"]"#,
            r#""err.trace":["main.ayu:3 digit","main.ayu:26 down","main.ayu:26 down","main.ayu:26 down"]"#,
        ]
    );
}

/// Where a `match` or a `?` takes apart what a body expanded in place
/// returns, the body goes straight to the arm of the variant it returns,
/// whatever the arms' order and with `_` among them: the same values as a
/// call's, and nothing held on to.
#[test]
fn an_expanded_body_goes_to_the_arm_of_what_it_returns() {
    let src = r#"
fn label(n: Int) -> String = "number ${n} of them"

// Memory in either variant.
fn word(i: Int) -> Result[String, String] {
  let s = label(i)
  if i % 3 == 0 { Err(s) } else { Ok(s) }
}

fn half(i: Int) -> Option[Int] = if i % 2 == 0 { Some(i / 2) } else { None }

// A `match` whose arms are what the function returns.
fn both(i: Int) -> Result[Int, String] = match half(i) {
  Some(h) => if h % 5 == 0 { Err("a multiple of ten") } else { Ok(h) }
  None => digit(i % 12)
}

fn digit(d: Int) -> Result[Int, String] =
  if d >= 0 && d <= 9 { Ok(d) } else { Err("not a digit") }

fn through(i: Int) -> Result[Int, String] {
  let w = word(i)?
  let b = both(i)?
  Ok(w.len() + b)
}

pub fn sums(n: Int) -> Int {
  var total = 0
  var i = 0
  while i < n {
    // The arms in the variants' order, and not.
    match word(i) {
      Ok(_) => total = total + 1
      Err(e) => total = total + e.len()
    }
    match word(i + 1) {
      Err(_) => total = total + 2
      Ok(s) => total = total + s.len() * 3
    }
    // `_` for a variant, and for all of them.
    match word(i + 2) {
      Ok(s) => total = total + s.len() * 5
      _ => total = total + 7
    }
    match word(i) {
      _ => total = total + 11
    }
    match half(i) {
      None => total = total + 13
      Some(h) => total = total + h
    }
    total = total + match both(i) {
      Ok(v) => v * 17
      Err(e) => e.len() * 19
    }
    match through(i) {
      Ok(v) => total = total + v * 23
      Err(e) => total = total + e.len() * 29
    }
    i = i + 1
  }
  total
}
"#;
    let run_with = |trace: bool, n: i64| {
        let typed = ayu::check(src).unwrap();
        let wasm = ayu::generate_with(
            &typed,
            ayu::codegen::Options {
                trace,
                ..Default::default()
            },
        );
        let (value, stats) = run(&wasm, "sums", &[n], false).unwrap();
        (value, stats.memory_pages)
    };
    // Trace points keep every call a call.
    assert_eq!(run_with(false, 1000).0, Some(4_039_313));
    assert_eq!(run_with(true, 1000).0, Some(4_039_313));
    assert_eq!(run_with(false, 200).1, run_with(false, 40_000).1);
}

/// An `Int` added to a string is written straight after it when the string
/// has the room: the same text as its string added, for every sign and
/// length, and a string something else holds is not written to.
#[test]
fn an_int_is_written_straight_after_a_string() {
    let src = r#"
fn side(n: Int) -> Int with Stdio {
  print(n)
  n
}

pub fn main() with Stdio {
  // Short and long, with and without room, and every sign.
  var line = ""
  let least = -9223372036854775807 - 1
  let numbers = [0, 7, -7, 10, 99, 100, -100, 123456789, 9223372036854775807, least]
  for n in numbers {
    line = line + "<${n}>"
  }
  print(line)
  // A string something else holds stays as it was.
  let kept = line
  line = line + 42.to_string()
  print(kept.len())
  print(line.len())
  // A text of the program is not written to.
  var fixed = "n="
  var round = 0
  while round < 3 {
    let made = fixed + round.to_string()
    print(made)
    round = round + 1
  }
  print(fixed)
  // Long enough to grow many times over.
  var long = ""
  var i = 0
  while i < 3000 {
    long = long + i.to_string() + "," + (-i).to_string() + ";"
    i = i + 1
  }
  print(long.len())
  print(long.substring(long.len() - 22, long.len()))
  // What is written out is evaluated after what it is added to.
  var order = "a"
  order = order + side(1).to_string() + side(2).to_string() + "${side(3)}"
  print(order)
}
"#;
    let expected = [
        "<0><7><-7><10><99><100><-100><123456789><9223372036854775807><-9223372036854775808>",
        "83",
        "85",
        "n=0",
        "n=1",
        "n=2",
        "n=",
        "30779",
        "2998,-2998;2999,-2999;",
        "1",
        "2",
        "3",
        "a123",
    ];
    assert_eq!(lines(src), expected);
    // Nothing is left behind, with room or without.
    let grows = r#"
pub fn build(rounds: Int) -> Int {
  var total = 0
  var round = 0
  while round < rounds {
    var line = ""
    var i = 0
    while i < 50 {
      line = line + "w${i * round - 1000},"
      i = i + 1
    }
    total = total + line.len()
    round = round + 1
  }
  total
}
"#;
    let wasm = wasm_no_trace(grows);
    let pages = |n: i64| run(&wasm, "build", &[n], false).unwrap().1.memory_pages;
    assert_eq!(pages(20), pages(20_000));
}

/// A short text is copied in the module, 8 or 4 bytes at a time or one by
/// one, and a long one by `memory.copy`: every length gives the same bytes,
/// in a part of a string, in a string added to where it is, and in a new one.
#[test]
fn texts_of_every_length_are_copied_whole() {
    let base = "abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let src = format!(
        r#"
pub fn main() with Stdio {{
  let base = "{base}"
  var n = 0
  while n <= 40 {{
    // A part, from an odd offset.
    print(base.substring(3, 3 + n))
    // A new string: neither side has room.
    print(base.substring(0, 5) + base.substring(7, 7 + n))
    n = n + 1
  }}
  // Added to where it is: `acc` has room after it has grown once.
  var acc = base.substring(0, 40)
  n = 0
  while n <= 40 {{
    acc = acc + base.substring(1, 1 + n)
    n = n + 1
  }}
  print(acc)
}}
"#
    );
    let mut expected = Vec::new();
    for n in 0..=40 {
        expected.push(base[3..3 + n].to_string());
        expected.push(format!("{}{}", &base[..5], &base[7..7 + n]));
    }
    let mut acc = base[..40].to_string();
    for n in 0..=40 {
        acc.push_str(&base[1..1 + n]);
    }
    expected.push(acc);
    assert_eq!(lines(&src), expected);
}

/// The prelude reads a string's bytes where they are (`byte_at`, in
/// `chars` and in a string's hash): the same characters and the same
/// lookups, for keys of every length, and nothing is held on to.
#[test]
fn a_strings_bytes_are_read_in_place() {
    let src = r#"
fn key(n: Int) -> String {
  var k = ""
  var i = 0
  while i < n {
    k = k + "k${i % 10}"
    i = i + 1
  }
  k
}

pub fn lookups(rounds: Int) -> Int {
  var total = 0
  var round = 0
  while round < rounds {
    var m: Map[String, Int] = Map.new()
    var n = 0
    while n <= 20 {
      m = m.insert(key(n), n)
      n = n + 1
    }
    n = 0
    while n <= 20 {
      total = total + m.get_or(key(n), 1000) + m.get_or(key(n) + "x", 0)
      n = n + 1
    }
    // A string made for the call, and one in a variable.
    let text = key(3)
    total = total + text.chars().len() + key(2).chars().len()
    round = round + 1
  }
  total
}

pub fn main() with Stdio {
  for c in "a\u{e9}z\u{1F41F}".chars() {
    print(c.to_int())
  }
  print("".chars().len())
  print(lookups(1))
}
"#;
    let expected = [97, 233, 122, 0x1F41F, 0, 210 + 6 + 4];
    let expected: Vec<String> = expected.iter().map(|n: &i64| n.to_string()).collect();
    assert_eq!(lines(src), expected);
    let wasm = wasm_no_trace(src);
    let pages = |n: i64| run(&wasm, "lookups", &[n], false).unwrap().1.memory_pages;
    assert_eq!(pages(20), pages(5_000));
}

/// An array or a string that is a field of a variable is read where it is,
/// with no reference taken (`shelf.names.at(i)`, `shelf.title.len()`): the
/// same values, also where the index gives the variable away, and nothing
/// held on to or freed twice.
#[test]
fn a_field_of_a_variable_is_read_without_a_reference() {
    let src = r#"
struct Shelf { title: String, names: Array[String], counts: Array[Int] }
struct Room { shelf: Shelf, floor: Int }

fn label(n: Int) -> String = "name ${n}"

fn shelf(n: Int) -> Shelf {
  var names: Array[String] = []
  var counts: Array[Int] = []
  var i = 0
  while i < n {
    names = names.push(label(i))
    counts = counts.push(i * i)
    i = i + 1
  }
  Shelf { title: label(n), names: names, counts: counts }
}

// Takes the shelf: after this the caller's variable holds nothing.
fn last_index(s: Shelf) -> Int = s.names.len() - 1

pub fn reads(rounds: Int) -> Int {
  var total = 0
  var round = 0
  while round < rounds {
    let s = shelf(10)
    var i = 0
    while i < s.names.len() {
      total = total + s.names.at(i).len() + s.counts.at(i) + s.title.len()
      i = i + 1
    }
    // A field of a field.
    let room = Room { shelf: shelf(4), floor: 2 }
    total = total + room.shelf.counts.at(3) + room.shelf.names.at(room.floor).len()
    // The index gives the variable away: the array is still there to read.
    let given = shelf(6)
    total = total + given.counts.at(last_index(given))
    // And the element outlives the variable it came from.
    let kept = shelf(3).names.at(1)
    total = total + kept.len()
    round = round + 1
  }
  total
}

pub fn main() with Stdio {
  print(reads(1))
}
"#;
    // 10 names of 6 bytes, the squares below 10, the title (7 bytes) ten
    // times; 9 and 6; 25; 6.
    let expected = 60 + 285 + 70 + 9 + 6 + 25 + 6;
    assert_eq!(lines(src), [expected.to_string()]);
    let wasm = wasm_no_trace(src);
    let pages = |n: i64| run(&wasm, "reads", &[n], false).unwrap().1.memory_pages;
    assert_eq!(pages(20), pages(20_000));
}

/// `==` on strings only reads them (SPEC §9): a variable, a field, an element
/// of an array and a literal are compared where they are, and a string made
/// for the comparison is dropped after it. What a side does to the other's
/// variable before the comparison is seen, and nothing leaks.
#[test]
fn strings_are_compared_where_they_are() {
    let src = r#"
struct Entry { name: String, alias: String }

fn label(n: Int) -> String = "name ${n}"

fn kind(s: String) -> Int = match s {
  "name 1" => 1
  "name 2" => 2
  _ => 0
}

pub fn compares(rounds: Int) -> Int {
  var total = 0
  var round = 0
  while round < rounds {
    var names: Array[String] = []
    var i = 0
    while i < 8 {
      names = names.push(label(i % 4))
      i = i + 1
    }
    let e = Entry { name: label(2), alias: label(3) }
    let key = label(2)
    i = 0
    while i < names.len() {
      // An element and a variable, both ways round.
      if names.at(i) == key { total = total + 1 }
      if key != names.at(i) { total = total + 10 }
      // A field, a literal, and strings made for the comparison.
      if names.at(i) == e.name { total = total + 100 }
      if e.alias == "name 3" { total = total + 1000 }
      if label(i) == names.at(i) { total = total + 10000 }
      if label(i) + "!" == names.at(i) + "!" { total = total + 100000 }
      total = total + kind(names.at(i))
      i = i + 1
    }
    // The right side assigns the variable the left side reads.
    var a = label(5)
    if a == { a = label(6); label(5) } { total = total + 1000000 }
    if a == label(6) { total = total + 1000000 }
    // And the array the left side's element is in.
    var words = [label(7), label(8)]
    if words.at(0) == { words = [label(9)]; label(7) } { total = total + 1000000 }
    if words.at(0) == label(9) { total = total + 1000000 }
    round = round + 1
  }
  total
}

pub fn main() with Stdio {
  print(compares(1))
}
"#;
    // Of the 8 names, 2 are "name 2" (== key, == e.name) and 6 are not; the
    // alias is "name 3" each time; `label(i)` is the name for i < 4, with
    // and without the "!"; `kind` gives 1 and 2 twice each; the four at the
    // end all hold.
    let expected = 2 + 60 + 200 + 8000 + 40_000 + 400_000 + 6 + 4_000_000;
    assert_eq!(lines(src), [expected.to_string()]);
    let wasm = wasm_no_trace(src);
    let pages = |n: i64| run(&wasm, "compares", &[n], false).unwrap().1.memory_pages;
    assert_eq!(pages(20), pages(20_000));
}

/// A loop that only pushes to an array keeps the array's length in a local
/// (SPEC §9): what the loop and the code after it see is what they would
/// with the length in the array, for an array something else holds, a loop
/// left by `break`, a loop in a loop, and more arrays than have a local.
#[test]
fn a_loop_that_pushes_keeps_the_length_where_nobody_sees() {
    let src = r#"
fn label(n: Int) -> String = "item ${n}"

fn first_over(limit: Int) -> Int {
  // A loop with a `return` in it.
  var seen: Array[Int] = []
  var i = 0
  while i < 100 {
    seen = seen.push(i * 3)
    if seen.len() > limit {
      return seen.at(seen.len() - 1) + seen.len()
    }
    i = i + 1
  }
  seen.len()
}

pub fn rounds(n: Int) -> Int {
  var total = 0
  var round = 0
  while round < n {
    var names: Array[String] = []
    var i = 0
    while i < 20 {
      names = names.push(label(i))
      i = i + 1
    }
    total = total + names.len() + names.at(19).len()
    round = round + 1
  }
  total
}

pub fn main() with Stdio {
  // From empty, with the length and an element read in the loop.
  var xs: Array[Int] = []
  var i = 0
  var read = 0
  while i < 1000 {
    xs = xs.push(i * 2)
    read = read + xs.len() + xs.at(i / 2)
    i = i + 1
  }
  print(xs.len())
  print(read)
  print(xs.at(999))
  // An array something else holds: the other keeps what it had.
  let before = xs
  var j = 0
  while j < 5 {
    xs = xs.push(j)
    j = j + 1
  }
  print(before.len())
  print(xs.len())
  print(xs.at(1004))
  // A loop that does not run, and one left by `break`, with `continue`.
  var none: Array[Int] = [7]
  while none.len() > 5 {
    none = none.push(1)
  }
  print(none.len())
  var some: Array[Int] = []
  var k = 0
  while true {
    k = k + 1
    if k % 2 == 0 {
      continue
    }
    some = some.push(k)
    if some.len() == 10 {
      break
    }
  }
  print(some.len())
  print(some.at(9))
  // A `break` in the middle of a `push`.
  var cut: Array[Int] = [1, 2]
  var c = 0
  while true {
    cut = cut.push(if c == 3 { break } else { c })
    c = c + 1
  }
  print(cut.len())
  // A loop in a loop: the outer array is pushed to in both, and an inner
  // one is made anew each time round.
  var all: Array[Int] = []
  var sizes: Array[Int] = []
  var a = 0
  while a < 30 {
    var row: Array[Int] = []
    var b = 0
    while b < a {
      row = row.push(b)
      all = all.push(a * b)
      b = b + 1
    }
    sizes = sizes.push(row.len())
    all = all.push(-1)
    a = a + 1
  }
  print(all.len())
  print(sizes.fold(0, fn(acc: Int, x: Int) -> Int { acc + x }))
  print(all.fold(0, fn(acc: Int, x: Int) -> Int { acc + x }))
  // More arrays in one loop than have a local each.
  var p: Array[Int] = []
  var q: Array[Int] = []
  var r: Array[Int] = []
  var s: Array[Int] = []
  var t: Array[Int] = []
  var u: Array[Int] = []
  var m = 0
  while m < 50 {
    p = p.push(m)
    q = q.push(m)
    r = r.push(m)
    s = s.push(m)
    t = t.push(m)
    u = u.push(m)
    if m % 2 == 0 {
      u = u.push(m)
    }
    m = m + 1
  }
  print(p.len() + q.len() + r.len() + s.len() + t.len() + u.len())
  // What is pushed to after the loop, changed and shortened.
  p = p.push(99)
  p = p.set(0, 5)
  p = p.pop()
  print(p.len())
  print(p.at(0) + p.at(49))
  // Bytes.
  var bytes = Bytes.new()
  var n = 0
  while n < 300 {
    bytes = bytes.push(n % 256)
    n = n + 1
  }
  print(bytes.len())
  print(bytes.at(299))
  print(first_over(10))
  print(first_over(1000))
  print(rounds(3))
}
"#;
    let expected = [
        1000, 999_500, 1998, 1000, 1005, 4, 1, 10, 19, 5, 465, 435, 90_305, 325, 50, 54, 300, 43,
        41, 100, 81,
    ];
    let expected: Vec<String> = expected.iter().map(|n: &i64| n.to_string()).collect();
    assert_eq!(lines(src), expected);
    // The elements pushed are dropped with the array.
    let wasm = wasm_no_trace(src);
    let pages = |n: i64| run(&wasm, "rounds", &[n], false).unwrap().1.memory_pages;
    assert_eq!(pages(20), pages(20_000));
}

#[test]
fn constructors_take_freed_objects_off_their_lists() {
    // Objects of several sizes, built and freed in turn: each constructor
    // must take what was freed for its size (and nothing of another size),
    // or values would overlap or memory would grow.
    let src = r#"
struct One { a: Int }
struct Three { a: Int, b: String, c: Int }
enum Shape { Dot, Circle(Int), Box(Int, Int), Solid(Int, Int, Int) }

fn area(s: Shape) -> Int = match s {
  Dot => 0
  Circle(r) => r * r * 3
  Box(w, h) => w * h
  Solid(w, h, d) => w * h * d
}

fn shape(i: Int) -> Shape =
  if i % 4 == 0 { Dot } else if i % 4 == 1 { Circle(i) } else if i % 4 == 2 { Box(i, 2) } else { Solid(i, 1, 2) }

pub fn churn(rounds: Int) -> Int {
  var total = 0
  var kept: List[Shape] = Nil
  var i = 0
  while i < rounds {
    let one = One { a: i }
    let three = Three { a: i, b: "t${i}", c: one.a + 1 }
    let pair = (three.c, one.a)
    total = total + area(shape(i)) % 97 + three.b.len() + pair.0 - pair.1
    // Some stay alive across rounds, so freed and live objects mix.
    if i % 5 == 0 {
      kept = match kept {
        Cons(_, Cons(_, Cons(_, rest))) => Cons(shape(i), rest)
        other => Cons(shape(i), other)
      }
    }
    i = i + 1
  }
  total + kept.fold(0, fn(n: Int, s: Shape) -> Int { n + area(s) % 7 })
}
"#;
    let expected = |rounds: i64| {
        let area = |i: i64| match i % 4 {
            0 => 0,
            1 => i * i * 3,
            2 => i * 2,
            _ => i * 2,
        };
        let mut total = 0;
        let mut kept: Vec<i64> = Vec::new();
        for i in 0..rounds {
            total += area(i) % 97 + 1 + i.to_string().len() as i64 + 1;
            if i % 5 == 0 {
                if kept.len() >= 3 {
                    kept.drain(..3);
                }
                kept.insert(0, i);
            }
        }
        total + kept.iter().map(|i| area(*i) % 7).sum::<i64>()
    };
    let wasm = wasm_no_trace(src);
    let (small, pages_small) = run_and_measure(&wasm, "churn", 50);
    let (large, pages_large) = run_and_measure(&wasm, "churn", 30_000);
    assert_eq!(small, expected(50));
    assert_eq!(large, expected(30_000));
    assert_eq!(pages_small, pages_large);
}

/// A function called with a closure that is known where the call is written
/// is compiled once more for it, with the closure's body called by name.
/// What the program does is the same.
#[test]
fn a_function_is_compiled_again_for_a_known_closure() {
    let src = r#"
fn twice(x: Int, f: fn(Int) -> Int) -> Int = f(f(x))

// The program's own functions are compiled once, whatever they are called
// with.
fn thrice(x: Int, f: fn(Int) -> Int) -> Int = f(twice(x, f))

// Assigned: it is not the closure it was called with any more.
fn other(x: Int, f: fn(Int) -> Int) -> Int {
  var g = f
  if x > 0 { g = fn(n: Int) -> Int { n - 1 } }
  g(x)
}

fn half(n: Int) -> Result[Int, String] = if n % 2 == 0 { Ok(n / 2) } else { Err("odd ${n}") }

fn choose(n: Int) -> fn(Int) -> Int = if n > 0 { fn(x: Int) -> Int { x + n } } else { fn(x: Int) -> Int { x } }

pub fn churn(times: Int) -> Int {
  var i = 0
  var n = 0
  while i < times {
    let label = "k${i}"
    let words = ["a", "bb", "ccc"].map(fn(w: String) -> String { w + label })
    n = (n + words.fold(0, fn(a: Int, w: String) -> Int { a + w.len() })) % 1000
    i = i + 1
  }
  n
}

pub fn main() with Stdio {
  let xs = [1, 2, 3, 4]
  let k = 10
  // Two closures for one function, one of them twice.
  let a = xs.map(fn(x: Int) -> Int { x * 3 + k })
  let b = xs.map(fn(x: Int) -> String { "<${x}>" })
  let triple = fn(x: Int) -> Int { x * 3 }
  let c = xs.map(triple).map(triple)
  // A closure that is not known where the call is written.
  let d = xs.map(choose(k))
  print("${a} ${b} ${c} ${d}")
  print("${xs.filter(fn(x: Int) -> Bool { x % 2 == 0 })} ${xs.fold(0, fn(s: Int, x: Int) -> Int { s + x * k })}")
  print("${xs.to_list().map(fn(x: Int) -> Int { x + k }).filter(fn(x: Int) -> Bool { x != 12 })}")
  print("${twice(1, fn(x: Int) -> Int { x + k })} ${thrice(1, fn(x: Int) -> Int { x * 2 })} ${other(5, triple)} ${other(-5, triple)}")
  // A closure with a capability, and one that fails.
  let said = xs.map(fn(x: Int) -> Bool { print("say ${x}"); x > 2 })
  let halves = xs.map(fn(x: Int) -> Result[Int, String] { half(x) })
  print("${said.len()} ${halves}")
  print(churn(10))
}
"#;
    assert_eq!(
        lines(src),
        [
            r#"[13, 16, 19, 22] ["<1>", "<2>", "<3>", "<4>"] [9, 18, 27, 36] [11, 12, 13, 14]"#,
            "[2, 4] 100",
            "[11, 13, 14]",
            "21 8 4 -15",
            "say 1",
            "say 2",
            "say 3",
            "say 4",
            r#"4 [Err("odd 1"), Ok(1), Err("odd 3"), Ok(2)]"#,
            "120",
        ]
    );
    // With trace points (above) each function is compiled once. Without
    // them, as `ayu run` compiles, it prints the same.
    assert_eq!(functions_named(&wasm(src), "array_map[Int, Int]"), 1);
    let wasm = wasm_no_trace(src);
    let out = run(&wasm, "main", &[], false).unwrap().1.output;
    let out: Vec<String> = out.iter().map(|v| v.to_string()).collect();
    assert_eq!(out, lines(src));
    // The general `array_map[Int, Int]`, and one for each of two closures
    // (`triple` is one closure, however often it is passed). The general
    // `array_filter[Int]` nothing calls, so the module leaves it out.
    assert_eq!(functions_named(&wasm, "array_map[Int, Int]"), 3);
    assert_eq!(functions_named(&wasm, "array_filter[Int]"), 1);
    assert_eq!(functions_named(&wasm, "twice"), 1);
    assert_eq!(functions_named(&wasm, "thrice"), 1);
    let pages = |n: i64| run(&wasm, "churn", &[n], false).unwrap().1.memory_pages;
    assert_eq!(pages(10), pages(50_000));
    // A failure inside the closure is reported as before.
    let failing = "pub fn main() with Stdio {\n  let xs = [1, 0]\n  print(\"${xs.map(fn(x: Int) -> Int { 10 / x })}\")\n}\n";
    let e = run(&wasm_no_trace(failing), "main", &[], false)
        .expect_err("a failure")
        .to_string();
    assert_eq!(e, run_err(failing, "main", &[]));
    assert!(e.contains("division by zero"), "{e}");
}

/// A `?`, a `return` or a `break` in the middle of an expression drops what
/// the expression had made before it: nothing is left on Wasm's stack.
#[test]
fn leaving_in_the_middle_of_an_expression_frees_what_it_made() {
    let src = r#"
fn half(n: Int) -> Result[String, String] = if n % 2 == 0 { Ok("h${n / 2}") } else { Err("odd ${n}") }

fn first(a: String, b: String) -> String = a

fn tuple(a: Int, b: Int) -> Result[(String, String), String] = Ok((half(a)?, half(b)?))
fn list(a: Int, b: Int) -> Result[List[String], String] = Ok(Cons(half(a)?, Cons(half(b)?, Nil)))
fn array(a: Int, b: Int) -> Result[Array[String], String] = Ok([half(a)?, half(b)?, half(a)?])
fn joined(a: Int, b: Int) -> Result[String, String] = Ok(half(a)? + half(b)?)
fn template(a: Int, b: Int) -> Result[String, String] = Ok("${half(a)?}-${half(b)?}")
fn same(a: Int, b: Int) -> Result[Bool, String] = Ok(half(a)? == half(b)?)
fn called(a: Int, b: Int) -> Result[String, String] = Ok(first(half(a)?, half(b)?))
fn method(a: Int, b: Int) -> Result[Bool, String] = Ok(half(a)?.starts_with(half(b)?))
fn pushed(a: Int, b: Int) -> Result[Array[String], String] = Ok(["x${a}"].push(half(b)?))

fn variable(a: Int, b: Int) -> Result[String, String] {
  let x = "p${a}"
  Ok(x + half(b)?)
}

fn returned(a: Int, b: Int) -> String {
  let x = "p${a}"
  x + (if b % 2 == 1 { return "odd" } else { "even" })
}

fn broken(a: Int, b: Int) -> Int {
  var n = 0
  var i = 0
  while i < 3 {
    let s = "p${a}${i}" + (if b % 2 == 1 { break } else { "even" })
    n = n + s.len()
    i = i + 1
  }
  n
}

fn all(a: Int, b: Int) -> Int {
  var n = 0
  n = n + match tuple(a, b) { Ok((x, y)) => x.len() + y.len(), Err(e) => e.len() }
  n = n + match list(a, b) { Ok(xs) => xs.len(), Err(e) => e.len() }
  n = n + match array(a, b) { Ok(xs) => xs.len(), Err(e) => e.len() }
  n = n + match joined(a, b) { Ok(s) => s.len(), Err(e) => e.len() }
  n = n + match template(a, b) { Ok(s) => s.len(), Err(e) => e.len() }
  n = n + match same(a, b) { Ok(y) => if y { 1 } else { 2 }, Err(e) => e.len() }
  n = n + match called(a, b) { Ok(s) => s.len(), Err(e) => e.len() }
  n = n + match method(a, b) { Ok(y) => if y { 1 } else { 2 }, Err(e) => e.len() }
  n = n + match pushed(a, b) { Ok(xs) => xs.len(), Err(e) => e.len() }
  n = n + match variable(a, b) { Ok(s) => s.len(), Err(e) => e.len() }
  n + returned(a, b).len() + broken(a, b)
}

// The second operand leaves (`b` odd), or nothing does.
pub fn churn(times: Int, b: Int) -> Int {
  var i = 0
  var n = 0
  while i < times {
    n = (n + all(2, b)) % 1000
    i = i + 1
  }
  n
}

pub fn main() with Stdio {
  print("${all(2, 4)} ${all(2, 5)} ${tuple(2, 5)} ${joined(2, 4)} ${template(2, 5)} ${returned(1, 3)} ${returned(1, 2)} ${broken(1, 3)} ${broken(1, 2)}")
}
"#;
    assert_eq!(
        lines(src),
        [r#"57 53 Err("odd 5") Ok("h1h2") Err("odd 5") odd p1even 0 21"#]
    );
    let wasm = wasm(src);
    let pages = |n: i64, b: i64| run(&wasm, "churn", &[n, b], false).unwrap().1.memory_pages;
    assert_eq!(pages(10, 5), pages(50_000, 5));
    assert_eq!(pages(10, 4), pages(50_000, 4));
}

#[test]
fn maps_keep_their_entries_in_place_and_free_them() {
    let src = r#"
fn build(n: Int) -> Map[Int, Int] {
  var m = Map.new()
  var i = 0
  while i < n {
    m = m.insert(i, i * 2)
    i = i + 1
  }
  m
}
// The index is a power of two long, and at most three quarters full.
pub fn slots(n: Int) -> Int = build(n).index.len()
pub fn churn(n: Int) -> Int {
  var m = build(64)
  var i = 0
  var sum = 0
  while i < n {
    m = m.remove(i % 64).insert(i % 64, i)
    sum = sum + m.get_or(i % 64, 0)
    i = i + 1
  }
  sum + m.len()
}
// Keys in no order, some of them again, with an older map kept: it stays as
// it was, and the newer one walks in key order.
pub fn shared(n: Int) -> Int {
  var m: Map[Int, Int] = Map.new()
  var old = m
  var x = 12345
  var i = 0
  while i < n {
    x = (x * 1103515245 + 12345) % 2147483648
    if i == n / 2 {
      old = m
    }
    m = m.insert(x % 1000, i)
    i = i + 1
  }
  var good = 1
  var last = -1
  for k in m.keys() {
    if k <= last {
      good = 0
    }
    last = k
  }
  let sum = old.fold(0, fn(acc: Int, k: Int, v: Int) -> Int { acc + k + v })
  (sum * 10000 + m.len()) * 10 + good
}
"#;
    assert_eq!(call(src, "slots", &[0]), Some(8));
    assert_eq!(call(src, "slots", &[6]), Some(8));
    assert_eq!(call(src, "slots", &[7]), Some(16));
    assert_eq!(call(src, "slots", &[100_000]), Some(262_144));
    let shared = |n: i64| {
        let (mut old, mut m) = (0, std::collections::BTreeMap::new());
        let mut x: i64 = 12345;
        for i in 0..n {
            x = (x * 1103515245 + 12345) % 2147483648;
            if i == n / 2 {
                old = m.iter().map(|(k, v)| k + v).sum::<i64>();
            }
            m.insert(x % 1000, i);
        }
        (old * 10000 + m.len() as i64) * 10 + 1
    };
    for n in [10, 700, 5_000] {
        assert_eq!(call(src, "shared", &[n]), Some(shared(n)), "{n} keys");
    }
    let wasm = wasm(src);
    let (small, pages_small) = run_and_measure(&wasm, "churn", 100);
    let (large, pages_large) = run_and_measure(&wasm, "churn", 20_000);
    assert_eq!((small, large), (4950 + 64, 199_990_000 + 64));
    assert_eq!(pages_small, pages_large, "a map's entries were not freed");
}

#[test]
fn for_loops_free_what_they_walk() {
    let src = r#"
pub fn churn(n: Int) -> Int {
  var total = 0
  for round in 0..n {
    let xs = (0..20).to_list().map(fn(x: Int) -> String { "${x}" })
    for (i, s) in xs.enumerate() {
      total = total + i + s.len()
    }
    total = total + round % 2
  }
  total
}
"#;
    let wasm = wasm(src);
    let (small, pages_small) = run_and_measure(&wasm, "churn", 10);
    let (large, pages_large) = run_and_measure(&wasm, "churn", 5_000);
    assert_eq!((small, large), (10 * 220 + 5, 5_000 * 220 + 2_500));
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
}

#[test]
fn break_keeps_what_is_used_after_the_loop() {
    // `ys = xs` and the scrutinee `zs` are not last uses: `break` leads to
    // the reads after the loop. A break in an arm that could reuse its
    // scrutinee gives the memory back.
    let src = r#"
fn total(xs: List[Int]) -> Int = xs.fold(0, fn(a: Int, x: Int) -> Int { a + x })
fn bump(xs: List[Int]) -> List[Int] = match xs {
  Nil => Nil
  Cons(h, t) => Cons(h + 1, t)
}
pub fn main() with Stdio {
  let xs = [1, 2, 3].to_list()
  var i = 0
  while i < 3 {
    i = i + 1
    if i == 2 {
      let ys = xs
      print(total(ys))
      break
    }
  }
  print(total(xs))
  // A break inside an arm that could reuse the scrutinee's memory.
  var zs = [5, 6].to_list()
  var k = 0
  while k < 4 {
    k = k + 1
    zs = match zs {
      Nil => Nil
      Cons(h, t) => {
        if h > 6 { break }
        Cons(h + 1, t)
      }
    }
  }
  print("${zs} ${k}")
}
"#;
    assert_eq!(lines(src), ["6", "6", "[7, 6] 3"]);
    let src = r#"
pub fn churn(n: Int) -> Int {
  var total = 0
  for round in 0..n {
    var xs = (0..8).to_list()
    while true {
      xs = match xs {
        Nil => break
        Cons(h, t) => {
          if h == 5 { break }
          if h % 2 == 0 { total = total + h }
          Cons(h, t).reverse().reverse()
        }
      }
      xs = match xs { Nil => Nil, Cons(_, t) => t }
    }
    total = total + round % 2
  }
  total
}
"#;
    let wasm = wasm(src);
    let (small, pages_small) = run_and_measure(&wasm, "churn", 10);
    let (large, pages_large) = run_and_measure(&wasm, "churn", 5_000);
    assert_eq!((small, large), (10 * 6 + 5, 5_000 * 6 + 2_500));
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
}

#[test]
fn arrays_count_references_and_update_in_place() {
    let wasm = wasm(&std::fs::read_to_string("tests/data/arrays.ayu").unwrap());
    let (small, pages_small) = run_and_measure(&wasm, "churn", 10);
    let (_, pages_large) = run_and_measure(&wasm, "churn", 3_000);
    // Each round: the changed words (50 - 2 + 7 - 3 - 3), the shared ones
    // (50), the grid (3), the shared row (20), and 18 and 20 again.
    assert_eq!(small, 10 * (49 + 50 + 3 + 20 + 18 + 20));
    assert_eq!(pages_small, pages_large, "memory grew with the rounds");
    // 400,000 `set`s on an array of 200,000, some as `a.set(j, a.at(j) * 2)`:
    // in place they take a fraction of a second; copying 80 billion
    // elements would take minutes.
    let start = std::time::Instant::now();
    let (n, _) = run_and_measure(&wasm, "fill", 200_000);
    assert_eq!(n, 2 * 199_999 + 200_000);
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

#[test]
fn bytes_count_references_and_update_in_place() {
    let src = "
pub fn churn(rounds: Int) -> Int {
  var sum = 0
  var r = 0
  while r < rounds {
    var b = \"some text, ${r}\".to_bytes()
    let kept = b
    b = b.set(0, 83).push(33).concat(kept)
    sum = sum + b.len() + kept.subbytes(1, 4).len()
    sum = sum + match b.decode_utf8() {
      Some(s) => s.len(),
      None => 0,
    }
    r = r + 1
  }
  sum
}

pub fn fill(n: Int) -> Int {
  var b = Bytes.filled(n, 0)
  var i = 0
  while i < n {
    b = b.set(i, (b.at(i) + i) % 256)
    i = i + 1
  }
  b.at(n - 1) + b.len()
}
";
    let wasm = wasm(src);
    let (_, pages_small) = run_and_measure(&wasm, "churn", 10);
    let (_, pages_large) = run_and_measure(&wasm, "churn", 3_000);
    assert_eq!(pages_small, pages_large, "memory grew with the rounds");
    let start = std::time::Instant::now();
    let (n, _) = run_and_measure(&wasm, "fill", 300_000);
    assert_eq!(n, 299_999 % 256 + 300_000);
    // In place it is a moment; copying 300 KB for each of 300,000 `set`s
    // would take minutes. The bound leaves room for a loaded machine.
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

#[test]
fn only_what_can_run_is_compiled() {
    // `std/http`'s server needs Net and Spawn; calling its pure functions
    // does not bring them in.
    let src = "import \"std/http\"\npub fn main() with Stdio { print(\"${http.text(200, \"x\").status}\") }\n";
    let program = ayu::check(src).unwrap();
    let wasm = ayu::generate(&program);
    assert_eq!(
        imports(&wasm)
            .into_iter()
            .filter(|(m, _)| m != "ayu:trace")
            .collect::<Vec<_>>(),
        [pair("ayu:stdio", "print_str")]
    );
    let report = ayu::caps::report(&program);
    assert!(report.contains("never called"), "{report}");
    assert!(!report.contains("ayu:net"), "{report}");
    assert_eq!(printed(src), vec![ayu::runtime::Value::Str("200".into())]);
    // A private function nothing calls is not compiled either, but is checked.
    let unused = "fn spare() with Stdio { print(1) }\npub fn main() -> Int = 1\n";
    let wasm = wasm_no_trace(unused);
    assert!(imports(&wasm).is_empty(), "{:?}", imports(&wasm));
    assert!(ayu::check("fn spare() -> Int = true\npub fn main() -> Int = 1\n").is_err());
}

/// Struct patterns release what they take apart: an owned scrutinee's fields
/// move to the variables, a borrowed one's are shared.
#[test]
fn struct_patterns_free_what_they_take_apart() {
    let src = r#"
struct Person { name: String, tags: List[String], age: Int }
struct Wrap { inner: Person, note: String }

fn make(i: Int) -> Wrap = Wrap { inner: Person { name: "p${i}", tags: ["t${i}"].to_list(), age: i }, note: "n${i}" }

// The scrutinee is a temporary: the arm owns it.
fn owned(i: Int) -> Int = match make(i) {
  Wrap { inner: Person { name, tags: _, age }, note } => name.len() + note.len() + age - age
}

// A field moves out of the value taken apart.
fn kept(i: Int) -> String {
  let Wrap { inner: Person { name, tags: _, age: _ }, note: _ } = make(i)
  name
}

// A borrowed parameter: what the patterns bind is borrowed too.
fn shared(w: Wrap) -> Int {
  let Wrap { inner, note: _ } = w
  let Person { name: _, tags, age: _ } = inner
  tags.len() + w.note.len()
}

pub fn churn(n: Int) -> Int {
  var total = 0
  var i = 0
  while i < n {
    total = total + owned(i) + kept(i).len() + shared(make(i))
    i = i + 1
  }
  total
}
"#;
    let wasm = wasm(src);
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        let digits = |i: i64| i.to_string().len() as i64;
        assert_eq!(result, Some((0..n).map(|i| 4 * (1 + digits(i)) + 1).sum()));
        host.memory_pages
    };
    let small = pages(100);
    assert_eq!(pages(20_000), small, "taken-apart structs were not freed");
}

/// A `for` reads where it ends once, before the first round, and a literal
/// range (`a..b`) is two numbers, not an object: what the loop does is what
/// it did with the `Range` read each round, since nothing can change one.
#[test]
fn a_for_reads_its_end_once() {
    let src = r#"
fn noted(log: Array[String], what: String, n: Int) -> (Array[String], Int) = (log.push(what), n)

pub fn sum_to(n: Int) -> Int {
  var total = 0
  for i in 0..n {
    total = total + i
  }
  total
}

pub fn main() with Stdio {
  // The ends are worked out once, the start first.
  var log: Array[String] = []
  var total = 0
  for i in { let (l, n) = noted(log, "from", 2); log = l; n }..{ let (l, n) = noted(log, "to", 5); log = l; n } {
    total = total + i
  }
  print("${log} ${total}")
  // What the end was made from may change in the body.
  var n = 3
  var rounds = 0
  for i in 0..n {
    n = n + 10
    rounds = rounds + 1 + i - i
  }
  print("${rounds} ${n}")
  // So may the array that is walked: the loop walks the one it started on.
  var xs = [1, 2, 3]
  var seen = 0
  for x in xs {
    xs = xs.push(x * 10)
    seen = seen + x
  }
  print("${seen} ${xs}")
  // Up to and with the end, nothing at all, below zero, `break` and `continue`.
  var out: Array[Int] = []
  for i in 1..=3 { out = out.push(i) }
  for i in 5..5 { out = out.push(i) }
  for i in 5..2 { out = out.push(i) }
  for i in -2..1 { out = out.push(i) }
  for i in 0..100 {
    if i % 2 == 0 { continue }
    if i > 6 { break }
    out = out.push(i * 100)
  }
  print("${out}")
  // A range that is a value, and one a function gives.
  let r = 2..4
  var t = 0
  for i in r { t = t + i }
  for i in r { t = t + i }
  print("${t} ${sum_to(5)} ${sum_to(0)} ${sum_to(-3)}")
  // A map and a list, as before.
  let m = Map.new().insert("b", 2).insert("a", 1)
  var keys = ""
  for (k, v) in m { keys = keys + "${k}${v}" }
  for x in [7, 8].to_list() { keys = keys + "${x}" }
  print(keys)
}
"#;
    assert_eq!(
        lines(src),
        [
            r#"["from", "to"] 9"#,
            "3 33",
            "6 [1, 2, 3, 10, 20, 30]",
            "[1, 2, 3, -2, -1, 0, 100, 300, 500]",
            "10 10 0 0",
            "a1b278",
        ]
    );
    // A loop over a literal range makes no object.
    let typed = ayu::check(src).unwrap();
    fn allocates(e: &ayu::typeck::TExpr) -> bool {
        let mut found = matches!(e.kind, ayu::typeck::TExprKind::Alloc { .. });
        ayu::typeck::for_each_child_ref(e, &mut |c| found |= allocates(c));
        found
    }
    let sum_to = typed.funcs.iter().find(|f| f.name == "sum_to").unwrap();
    assert!(!allocates(&sum_to.body));
}

/// A loop that only sets elements of an array, and reads them and the
/// length, makes the array its own once, where it begins (SPEC §9), and its
/// `set`s do not check again. What the program sees is what it saw: an array
/// something else holds is copied and the other keeps what it had, in a loop
/// that runs, one that does not, one in a loop and one left by `break`; and
/// a loop that reads the array as a value checks each time as before.
#[test]
fn a_loop_that_sets_owns_the_array_once() {
    let src = r#"
pub fn squares(n: Int) -> Int {
  var xs = Array.filled(n, 0)
  var i = 0
  while i < n {
    xs = xs.set(i, i * i)
    i = i + 1
  }
  var sum = 0
  for j in 0..n {
    xs = xs.set(j, xs.at(j) + xs.len())
    sum = sum + xs.at(j)
  }
  sum
}

pub fn table(n: Int) -> Int {
  var g = Array.filled(n * n, 0)
  for i in 0..n {
    for j in 0..n {
      g = g.set(i * n + j, g.at(i * n + j) + i * j)
    }
  }
  g.at(n * n - 1)
}

fn total(xs: Array[Int]) -> Int = xs.fold(0, fn(acc: Int, x: Int) -> Int { acc + x })

pub fn main() with Stdio {
  print("${squares(10)} ${table(7)}")
  // An array something else holds: the other keeps what it had.
  var xs = [1, 2, 3, 4]
  let before = xs
  for i in 0..xs.len() {
    xs = xs.set(i, xs.at(i) * 10)
  }
  print("${before} ${xs}")
  // A loop that does not run, and one whose `set` is never reached.
  var ys = [5, 6]
  let kept = ys
  for i in 0..0 {
    ys = ys.set(i, 0)
  }
  var k = 0
  while k < 3 {
    if k > 5 {
      ys = ys.set(0, 0)
    }
    k = k + 1
  }
  print("${kept} ${ys}")
  // Shared again each time round an outer loop, which reads it as a value.
  var zs = [0, 0, 0]
  var seen: Array[Array[Int]] = []
  for round in 0..3 {
    seen = seen.push(zs)
    for i in 0..3 {
      zs = zs.set(i, zs.at(i) + round + i)
    }
  }
  print("${seen} ${zs}")
  // Left by `break`, with `continue`; then set again after the loop.
  var ws = Array.filled(6, 1)
  let old = ws
  var i = 0
  while true {
    i = i + 1
    if i % 2 == 0 {
      continue
    }
    if i > 5 {
      break
    }
    ws = ws.set(i, ws.at(i - 1) + i)
  }
  ws = ws.set(0, 9)
  print("${old} ${ws}")
  // Strings, which the array counts, and bytes.
  var names = ["a", "b", "c"]
  let first = names
  var bytes = "abc".to_bytes()
  let raw = bytes
  for i in 0..3 {
    names = names.set(i, names.at(i) + "${i}")
    bytes = bytes.set(i, bytes.at(i) - 32)
  }
  print("${first} ${names} ${raw} ${bytes}")
  // A loop that hands the array out between sets, and one that pushes too.
  var hs = [1, 2, 3]
  var sums: Array[Int] = []
  var held: Array[Array[Int]] = []
  for i in 0..3 {
    hs = hs.set(i, hs.at(i) + 100)
    sums = sums.push(total(hs))
    held = held.push(hs)
  }
  var ps = [1]
  let one = ps
  for i in 0..4 {
    ps = ps.push(i)
    ps = ps.set(i, ps.at(i) + ps.len())
  }
  print("${sums} ${held} ${one} ${ps}")
}

// An index out of range fails as it did.
pub fn past(n: Int) -> Int {
  var short = [1, 2]
  for i in 0..n {
    short = short.set(i, 0)
  }
  short.len()
}
"#;
    assert_eq!(
        lines(src),
        [
            "385 36",
            "[1, 2, 3, 4] [10, 20, 30, 40]",
            "[5, 6] [5, 6]",
            "[[0, 0, 0], [0, 1, 2], [1, 3, 5]] [3, 6, 9]",
            "[1, 1, 1, 1, 1, 1] [9, 2, 1, 4, 1, 6]",
            r#"["a", "b", "c"] ["a0", "b1", "c2"] b"abc" b"ABC""#,
            "[106, 206, 306] [[101, 2, 3], [101, 102, 3], [101, 102, 103]] [1] [3, 3, 5, 7, 3]",
        ]
    );
    assert_eq!(call(src, "past", &[2]), Some(2));
    let err = run_err(src, "past", &[3]);
    assert!(err.contains("0 <= index < len()"), "{err}");
    // The check, which calls where the array is shared, is before the
    // loops; in `past`, whose loop is the same, and in `main`'s, some of
    // which read the array as a value, the module has it.
    let wasm = wasm_no_trace(src);
    assert_eq!(calls_in_loops(&wasm, "squares", "ayu.array_own"), 0);
    assert_eq!(calls_in_loops(&wasm, "table", "ayu.array_own"), 0);
    assert_eq!(calls_in_loops(&wasm, "past", "ayu.array_own"), 0);
    assert!(calls_in_loops(&wasm, "main", "ayu.array_own") > 0);
}

/// A loop that sets elements of an array and does not push to it keeps the
/// array's length in a local, read once where the loop begins (SPEC §9):
/// the bounds checks of its `at` and `set` see the length they would read
/// from the array, with an array something else holds, loops in loops, an
/// array that grows or shrinks between two loops, and more arrays than have
/// a local.
#[test]
fn a_loop_that_sets_reads_the_length_once() {
    let src = r#"
// The last index is in range and the next is not, whatever the length.
pub fn edge(n: Int, at: Int) -> Int {
  var xs = Array.filled(n, 1)
  var sum = 0
  for round in 0..3 {
    for i in 0..n {
      xs = xs.set(i, xs.at(i) + round)
    }
    xs = xs.set(at, 50)
    sum = sum + xs.at(at) + xs.len()
  }
  sum
}

pub fn read_past(n: Int) -> Int {
  var xs = Array.filled(n, 1)
  var sum = 0
  for i in 0..n {
    xs = xs.set(i, i)
    sum = sum + xs.at(i + 1)
  }
  sum
}

pub fn main() with Stdio {
  // The length changes between two loops, and inside an outer one.
  var xs = [1, 2, 3]
  for i in 0..xs.len() {
    xs = xs.set(i, xs.at(i) * 2)
  }
  xs = xs.push(7).push(8)
  for i in 0..xs.len() {
    xs = xs.set(i, xs.at(i) + xs.len())
  }
  xs = xs.pop()
  for i in 0..xs.len() {
    xs = xs.set(i, xs.at(i) + xs.len())
  }
  print("${xs}")
  var grown = [0]
  for round in 0..4 {
    for i in 0..grown.len() {
      grown = grown.set(i, grown.at(i) + round)
    }
    grown = grown.push(grown.len())
  }
  print("${grown}")
  // An array something else holds, copied where the loop begins.
  var ys = [4, 5, 6]
  let before = ys
  for i in 0..3 {
    ys = ys.set(2 - i, ys.at(i) + ys.len())
  }
  print("${before} ${ys}")
  // More arrays in one loop than have a local each, one of them pushed to.
  var a = [1, 1]
  var b = [2, 2]
  var c = [3, 3]
  var d = [4, 4]
  var e = [5, 5]
  var f: Array[Int] = []
  for i in 0..2 {
    a = a.set(i, a.len() + i)
    b = b.set(i, b.at(i) + a.at(i))
    c = c.set(i, c.at(i) + b.at(i))
    d = d.set(i, d.at(i) + c.at(i))
    e = e.set(i, e.at(i) + d.at(i))
    f = f.push(e.at(i) + f.len())
  }
  print("${a} ${b} ${c} ${d} ${e} ${f}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "[11, 13, 15, 16]",
            "[6, 7, 7, 6, 4]",
            "[4, 5, 6] [10, 8, 7]",
            "[2, 3] [4, 5] [7, 8] [11, 12] [16, 17] [16, 18]",
        ]
    );
    assert_eq!(call(src, "edge", &[5, 4]), Some(165));
    assert_eq!(call(src, "edge", &[1, 0]), Some(153));
    for (name, args) in [
        ("edge", &[5, 5][..]),
        ("edge", &[0, 0]),
        ("read_past", &[3]),
    ] {
        let err = run_err(src, name, args);
        assert!(err.contains("0 <= index < len()"), "{name}: {err}");
    }
}

/// A `match` on a string whose first arms are literals looks the string up
/// (by length, then by its first bytes, by halving) and jumps to the arm,
/// so it does not cost by the number of arms (SPEC §9). It takes the arm
/// that trying them in turn would: with many lengths, many names of one
/// length, bytes past 127, long names that begin alike, the same name
/// twice, and arms with a guard or a binding after the literals.
#[test]
fn a_match_on_names_finds_the_arm_trying_them_in_turn_would() {
    // Names of every length up to 12, several of each, some beginning
    // alike and some not ASCII.
    let mut names: Vec<String> = vec![String::new()];
    let letters = ["a", "b", "z", "é", "日", "~", "A", "\u{7f}", "ÿ"];
    for len in 1..=12usize {
        for (k, first) in letters.iter().enumerate() {
            // The same beginning, and a difference at the last byte or at
            // one in the middle.
            let mut name = String::new();
            while name.len() + first.len() <= len {
                name.push_str(first);
            }
            while name.len() < len {
                name.push('q');
            }
            names.push(name.clone());
            if len >= 2 && name.is_char_boundary(len - 1) {
                names.push(format!("{}{}", &name[..len - 1], k));
            }
            if len >= 4 && name.is_char_boundary(len / 2) && name.is_char_boundary(len / 2 + 1) {
                names.push(format!("{}{}{}", &name[..len / 2], k, &name[len / 2 + 1..]));
            }
        }
    }
    // Long names with the same first eight bytes, and with the same last.
    for tail in ["x", "y", "xx", "abcdefgh", "abcdefgi"] {
        names.push(format!("commonly{tail}"));
        names.push(format!("{tail}commonly"));
    }
    names.sort();
    names.dedup();
    // An order that is not the sorted one.
    let n = names.len();
    let names: Vec<String> = (0..n).map(|i| names[i * 7 % n].clone()).collect();
    assert!(n > 250 && !n.is_multiple_of(7), "{n}");
    // What is looked up: each name, and each with its last byte left out,
    // a byte more, and its first character doubled.
    let mut asked: Vec<String> = Vec::new();
    for name in &names {
        asked.push(name.clone());
        asked.push(format!("{name}q"));
        if let Some((at, c)) = name.char_indices().next_back() {
            asked.push(name[..at].to_string());
            asked.push(format!(
                "{}{}",
                &name[..at],
                if c == 'q' { 'r' } else { 'q' }
            ));
        }
        if let Some(c) = name.chars().next() {
            asked.push(format!("{c}{name}"));
        }
    }
    let quoted = |s: &String| format!("{s:?}").replace("\\u{7f}", "\u{7f}");
    let arms: String = names
        .iter()
        .enumerate()
        .map(|(i, name)| format!("  {} => {i}\n", quoted(name)))
        .collect();
    let list = |xs: &[String]| xs.iter().map(quoted).collect::<Vec<_>>().join(", ");
    let src = format!(
        r#"
fn which(s: String) -> Int = match s {{
{arms}  // The same names again never win, a guard and a binding come after.
  {again} => -5
  "guarded" if s.len() > 100 => -6
  "guarded" => -2
  other if other.len() == 30 => -3
  _ => -1
}}

// Fewer literals than are worth looking up, one that reads `s` in its arm,
// and a match that is the function's result through `return`.
fn few(s: String) -> Int = match s {{
  "one" => 1
  "two" => 2
  _ => 0
}}

fn echo(s: String) -> String {{
  let out = match s {{
    "alpha" => s + "!"
    "beta" => s + s
    "gamma" => return "g"
    "delta" => "d"
    "" => "empty"
    _ => s + "?"
  }}
  out + "."
}}

fn slow(s: String, names: Array[String]) -> Int {{
  for (i, name) in names.enumerate() {{
    if s == name {{
      return i
    }}
  }}
  if s == "guarded" {{ -2 }} else if s.len() == 30 {{ -3 }} else {{ -1 }}
}}

pub fn main() with Stdio {{
  let names = [{names}]
  let asked = [{asked}, "guarded", "guardee", "123456789012345678901234567890"]
  var wrong = 0
  var found = 0
  for s in asked {{
    let want = slow(s, names)
    // A string made here, not the literal's own.
    let got = which("" + s)
    if got != want || which(s) != want {{
      wrong = wrong + 1
      print("${{s}}: ${{got}} ${{want}}")
    }}
    if want >= 0 {{
      found = found + 1
    }}
  }}
  print("${{asked.len()}} ${{wrong}} ${{found}}")
  print("${{few("one")}} ${{few("two")}} ${{few("three")}} ${{few("")}}")
  print("${{echo("alpha")}} ${{echo("beta")}} ${{echo("gamma")}} ${{echo("delta")}} ${{echo("")}} ${{echo("alphb")}}")
}}
"#,
        again = quoted(&names[3]),
        names = list(&names),
        asked = list(&asked),
    );
    let out = lines(&src);
    let counts: Vec<usize> = out[0].split(' ').map(|n| n.parse().unwrap()).collect();
    assert!(
        counts[0] > 1000 && counts[1] == 0 && counts[2] >= n,
        "{out:?}"
    );
    assert_eq!(
        out[1..],
        ["1 2 0 0", "alpha!. betabeta. g d. empty. alphb?."]
    );
}

/// A `match` on an `Int` or a `Char` whose first arms are literals jumps to
/// the arm: by a table indexed by the value where the literals lie close
/// together, by halving where they do not (SPEC §9). It takes the arm that
/// trying them in turn would: for values below, between and above the
/// literals, the largest `Int` and the smallest that can be written, a
/// literal written twice, and
/// arms with a guard or a binding after the literals.
#[test]
fn a_match_on_numbers_finds_the_arm_trying_them_in_turn_would() {
    // Close together with gaps, negative, around zero; far apart, with the
    // ends of the range; and each kind in an order that is not sorted.
    let close: Vec<i64> = (-40..90).filter(|v| v % 5 != 3).collect();
    let mut apart: Vec<i64> = (0..70)
        .map(|i| i * i * i * 1_000_003 - 9_000_000_000)
        .collect();
    // (The smallest `Int` of all has no literal.)
    apart.extend([i64::MAX, i64::MIN + 1, i64::MAX - 1, 0, -1, 1]);
    let mut few_wide: Vec<i64> = (0..40)
        .map(|i| (i64::MIN + 1).wrapping_add(461_168_601_842_738_790_i64.wrapping_mul(i)))
        .collect();
    few_wide.extend([-1, 0, i64::MAX]);
    let chars_close: Vec<char> = ('!'..='~')
        .filter(|c| *c != 'q' && *c != '\\' && *c != '\'')
        .collect();
    let chars_apart: Vec<char> = [
        'a',
        'é',
        'あ',
        '日',
        '本',
        '語',
        '\u{10ffff}',
        'A',
        '😀',
        'z',
        '0',
    ]
    .into_iter()
    .chain((0..30).map(|i| char::from_u32(0x4e00 + i * 997).unwrap()))
    .collect();
    // Enough arms of each for the lookup (32).
    for n in [
        close.len(),
        apart.len(),
        few_wide.len(),
        chars_close.len(),
        chars_apart.len(),
    ] {
        assert!(n >= 32);
    }
    let shuffled = |n: usize| {
        let step = [7, 11, 13]
            .into_iter()
            .find(|s| !n.is_multiple_of(*s))
            .unwrap();
        (0..n).map(move |i| i * step % n)
    };
    let int_arms = |vs: &[i64]| -> String {
        shuffled(vs.len())
            .map(|i| format!("  {} => {i}\n", vs[i]))
            .collect()
    };
    let char_arms = |vs: &[char]| -> String {
        shuffled(vs.len())
            .map(|i| format!("  '{}' => {i}\n", vs[i]))
            .collect()
    };
    let ints = |vs: &[i64]| {
        vs.iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let chars = |vs: &[char]| {
        vs.iter()
            .map(|c| format!("'{c}'"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    // What is asked: each literal and its neighbours.
    let asked = |vs: &[i64]| {
        let mut out: Vec<i64> = Vec::new();
        for v in vs {
            out.extend([*v, v.wrapping_sub(1), v.wrapping_add(1), v.wrapping_mul(2)]);
        }
        out.extend([i64::MAX, 4_294_967_296, -4_294_967_296, 4_294_967_296 + 5]);
        out.retain(|v| *v != i64::MIN);
        ints(&out)
    };
    let src = format!(
        r#"
fn near(k: Int) -> Int = match k {{
{close}  {again} => -5
  n if n == 1000 => -2
  _ => -1
}}

fn apart(k: Int) -> Int = match k {{
{apart}  {again_apart} => -5
  n if n == 1000 => -2
  _ => -1
}}

fn wide(k: Int) -> Int = match k {{
{few_wide}  _ => -1
}}

fn letter(c: Char) -> Int = match c {{
{chars_close}  'q' if c.to_int() > 0 => -2
  _ => -1
}}

fn glyph(c: Char) -> Int = match c {{
{chars_apart}  other if other.to_int() == 955 => -2
  _ => -1
}}

fn slow(k: Int, keys: Array[Int]) -> Int {{
  for (i, key) in keys.enumerate() {{
    if k == key {{
      return i
    }}
  }}
  if k == 1000 {{ -2 }} else {{ -1 }}
}}

fn slow_char(c: Char, keys: Array[Char], other: Char) -> Int {{
  for (i, key) in keys.enumerate() {{
    if c == key {{
      return i
    }}
  }}
  if c == other {{ -2 }} else {{ -1 }}
}}

pub fn main() with Stdio {{
  var tried = 0
  var wrong = 0
  let close_keys = [{close_keys}]
  for k in [{close_asked}, 1000] {{
    tried = tried + 1
    if near(k) != slow(k, close_keys) {{
      wrong = wrong + 1
      print("close ${{k}}: ${{near(k)}}")
    }}
  }}
  let apart_keys = [{apart_keys}]
  for k in [{apart_asked}, 1000] {{
    tried = tried + 1
    if apart(k) != slow(k, apart_keys) {{
      wrong = wrong + 1
      print("apart ${{k}}: ${{apart(k)}}")
    }}
  }}
  let wide_keys = [{wide_keys}]
  for k in [{wide_asked}] {{
    tried = tried + 1
    if wide(k) != slow(k, wide_keys) && !(k == 1000 && wide(k) == -1) {{
      wrong = wrong + 1
      print("wide ${{k}}: ${{wide(k)}}")
    }}
  }}
  let letters = [{letters}]
  let glyphs = [{glyphs}]
  for c in [{letters}, {glyphs}, 'q', 'λ', ' ', '\n', '\u{{7f}}', '\u{{80}}', '\u{{10fffe}}', 'b', 'か'] {{
    tried = tried + 2
    if letter(c) != slow_char(c, letters, 'q') || glyph(c) != slow_char(c, glyphs, 'λ') {{
      wrong = wrong + 1
      print("char ${{c}}: ${{letter(c)}} ${{glyph(c)}}")
    }}
  }}
  print("${{tried}} ${{wrong}}")
}}
"#,
        close = int_arms(&close),
        again = close[4],
        apart = int_arms(&apart),
        again_apart = apart[4],
        few_wide = int_arms(&few_wide),
        chars_close = char_arms(&chars_close),
        chars_apart = char_arms(&chars_apart),
        close_keys = ints(&close),
        close_asked = asked(&close),
        apart_keys = ints(&apart),
        apart_asked = asked(&apart),
        wide_keys = ints(&few_wide),
        wide_asked = asked(&few_wide),
        letters = chars(&chars_close),
        glyphs = chars(&chars_apart),
    );
    let out = lines(&src);
    let counts: Vec<usize> = out[0].split(' ').map(|n| n.parse().unwrap()).collect();
    assert!(counts[0] >= 900 && counts[1] == 0, "{out:?}");
}
