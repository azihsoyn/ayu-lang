//! `ayu diff --inputs`: functions run on generated inputs, the old version
//! against the new one.

use ayu::diff_inputs::{Outcome, compare};

fn load(src: &str) -> ayu::ast::Program {
    ayu::package::load_text_with(src, &mut Vec::new(), None).expect("it loads")
}

fn outcomes(old: &str, new: &str, names: &[&str]) -> Vec<(String, Outcome)> {
    let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    compare(&load(old), &load(new), &[], "", &names)
        .into_iter()
        .map(|f| (f.func, f.outcome))
        .collect()
}

#[test]
fn a_rewritten_loop_is_run_against_the_old_one() {
    let old = r#"
struct Counted {
  spaces: Int
  rest: Int
}

fn count(b: Bytes) -> Counted {
  let spaces = b.fold(0, fn(n: Int, x: Int) -> Int { if x == 32 { n + 1 } else { n } })
  Counted { spaces: spaces, rest: b.len() - spaces }
}

fn last(b: Bytes) -> Int = b.fold(-1, fn(n: Int, x: Int) -> Int { x })

fn same_text(x: Int) -> Int = x + 1

pub fn main() with Stdio { print(count(Bytes.new()).spaces + last(Bytes.new()) + same_text(1)) }
"#;
    let new = r#"
struct Counted {
  spaces: Int
  rest: Int
}

fn count(b: Bytes) -> Counted {
  var spaces = 0
  var i = 0
  while i < b.len() {
    if b.at(i) == 32 {
      spaces = spaces + 1
    }
    i = i + 1
  }
  Counted { spaces: spaces, rest: b.len() - spaces }
}

// Wrong: the last byte read is the first.
fn last(b: Bytes) -> Int = if b.len() == 0 { -1 } else { b.at(0) }

fn same_text(x: Int) -> Int = x + 1

pub fn main() with Stdio { print(count(Bytes.new()).spaces + last(Bytes.new()) + same_text(1)) }
"#;
    let found = outcomes(old, new, &["count", "last", "same_text", "main"]);
    let of = |f: &str| found.iter().find(|(n, _)| n == f).map(|(_, o)| o.clone());
    // `Counted` has no `Eq`: one is given to compare the results.
    assert_eq!(
        of("count"),
        Some(Outcome::Same { inputs: 100 }),
        "{found:?}"
    );
    let Some(Outcome::Different { inputs, .. }) = of("last") else {
        panic!("{found:?}")
    };
    assert_eq!(inputs.len(), 1, "{inputs:?}");
    assert!(inputs[0].starts_with("b = "), "{inputs:?}");
    // The same text, or capabilities: nothing to run.
    assert_eq!(of("same_text"), None, "{found:?}");
    assert!(
        matches!(of("main"), None | Some(Outcome::NotRun(_))),
        "{found:?}"
    );
}
