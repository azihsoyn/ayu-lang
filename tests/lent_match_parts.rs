//! A `match` on a variable the function owns lends it when its arms only
//! look at the parts they bind: the parts get no references of their own,
//! so a later update of the same value is made in place (see
//! `perceus::may_lend`). These check that nothing leaks either way, and
//! that a match that lets go of its scrutinee, or keeps a part past its
//! arm, still counts what it binds.
mod common;
use common::*;

const SRC: &str = r#"
// Looked at, then updated: lent.
fn looked(n: Int) -> Int {
  var seen: Option[Map[String, Bool]] = Some(Map.new())
  var dup = 0
  for i in 0..n {
    let name = "k${i % 50}"
    match seen {
      Some(m) => if m.contains(name) { dup = dup + 1 }
      None => {}
    }
    match seen {
      Some(m) => {
        seen = None
        seen = Some(m.insert(name, true))
      }
      None => {}
    }
  }
  dup
}

// Bound and never read: lent.
fn unread(n: Int) -> Int {
  var held: Option[Array[Int]] = Some([])
  var count = 0
  for i in 0..n {
    match held {
      Some(xs) => { count = count + 1 }
      None => {}
    }
    match held {
      Some(xs) => { held = Some(if xs.len() >= 8 { [i] } else { xs.push(i) }) }
      None => {}
    }
  }
  count
}

// The arm assigns what was matched on while the part is in use: counted.
fn replaced(n: Int) -> Int {
  var held: Option[String] = Some("start")
  var total = 0
  for i in 0..n {
    match held {
      Some(s) => {
        held = Some("round ${i}")
        total = total + s.len()
      }
      None => {}
    }
  }
  total
}

// A part kept in a variable that outlives the arm: counted.
fn kept(n: Int) -> Int {
  var last = "none"
  var total = 0
  for i in 0..n {
    var held: Option[String] = Some("item ${i}")
    match held {
      Some(s) => { last = s }
      None => {}
    }
    held = None
    total = total + last.len()
  }
  total
}

pub fn rounds(n: Int) -> Int = looked(n) + unread(n) + replaced(n) + kept(n)
"#;

fn expect(n: i64) -> i64 {
    let looked = (n - 50).max(0);
    let replaced: i64 = (0..n)
        .map(|i| {
            if i == 0 {
                5
            } else {
                format!("round {}", i - 1).len() as i64
            }
        })
        .sum();
    let kept: i64 = (0..n).map(|i| format!("item {i}").len() as i64).sum();
    looked + n + replaced + kept
}

/// An arm that reads what was matched on for the last time gives it away
/// while the part it bound is still in use. Were the part lent, it would be
/// read after it was freed, or as the callee changed it.
#[test]
fn a_part_outlives_the_last_read_of_what_it_is_a_part_of() {
    let out: Vec<String> = printed(
        r#"
struct Both {
  xs: Array[String]
  n: Int
}

fn texts(n: Int) -> Array[String] {
  var out: Array[String] = []
  for i in 0..n {
    out = out.push("item ${i}")
  }
  out
}

// These own what they are given, and change it in place.
fn eat(h: Option[Array[String]]) -> Int = match h {
  Some(a) => eat_all(a)
  None => 0
}

fn eat_all(a: Array[String]) -> Int {
  var b = a
  b = b.push("more")
  b = b.set(0, "changed")
  b.len()
}

fn whole(k: Int) -> String {
  var held: Option[Array[String]] = None
  if k >= 0 { held = Some(texts(4)) }
  match held {
    Some(xs) => {
      let n = eat(held)
      let junk = texts(6)
      "${n} ${xs.len()} ${xs.at(0)} ${junk.len()}"
    }
    None => "none"
  }
}

fn field(k: Int) -> String {
  var held = Both { xs: [], n: 0 }
  if k >= 0 { held = Both { xs: texts(4), n: k } }
  match held {
    Both { xs, n } => {
      let m = eat_all(held.xs)
      let junk = texts(6)
      "${m} ${xs.len()} ${xs.at(0)} ${junk.len()} ${n}"
    }
  }
}

pub fn main() with Stdio {
  print(whole(1))
  print(field(1))
}
"#,
    )
    .iter()
    .map(|v| v.to_string())
    .collect();
    assert_eq!(out, ["5 4 item 0 6", "5 4 item 0 6 1"]);
}

#[test]
fn lent_and_counted_parts_give_the_same_and_leak_nothing() {
    let plain = wasm_no_trace(SRC);
    let (small, pages_small) = run_and_measure(&plain, "rounds", 100);
    let (large, pages_large) = run_and_measure(&plain, "rounds", 3_000);
    assert_eq!((small, large), (expect(100), expect(3_000)));
    assert_eq!(pages_small, pages_large, "memory grows with the rounds");
    let (traced, _) = run_and_measure(&common::wasm(SRC), "rounds", 100);
    assert_eq!(traced, small);
}
