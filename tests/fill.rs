//! `ayu fill` with a scripted model: answers are tried in turn, and the
//! model hears why one was not accepted.

use std::path::{Path, PathBuf};

fn has_z3() -> bool {
    std::process::Command::new("z3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// A fresh file holding `src`.
fn file(name: &str, src: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-fill-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("main.ayu");
    std::fs::write(&path, src).unwrap();
    path
}

/// Runs `fill` with a model that gives `answers` in turn; returns the
/// result and the prompts it was given.
fn fill(path: &Path, answers: &[&str]) -> (Result<Vec<ayu::fill::Filled>, String>, Vec<String>) {
    let mut prompts = Vec::new();
    let mut next = answers.iter();
    let mut model = |p: &str| {
        prompts.push(p.to_string());
        next.next()
            .map(|a| a.to_string())
            .ok_or_else(|| "no more answers".to_string())
    };
    let result = ayu::fill::fill(path, 3, &mut model, &mut |_| {});
    (result, prompts)
}

const ABS: &str = "fn abs(x: Int) -> Int
  requires x > -1000000
  ensures result >= 0
= ?impl

pub fn main() with Stdio { print(abs(-5)) }
";

#[test]
fn retries_with_the_counterexample_until_proved() {
    if !has_z3() {
        return;
    }
    let path = file("abs", ABS);
    let (result, prompts) = fill(&path, &["x", "```ayu\nif x < 0 { -x } else { x }\n```"]);
    let filled = result.unwrap();
    assert_eq!(filled.len(), 1);
    assert_eq!(filled[0].tries, 2);
    assert_eq!(filled[0].code, "if x < 0 { -x } else { x }");
    assert!(filled[0].proved > 0);
    // The first prompt describes the hole; the second adds why `x` failed.
    assert!(
        prompts[0].contains(r#""name":"impl","function":"abs""#),
        "{}",
        prompts[0]
    );
    assert!(prompts[1].contains("Try 1 answered:\nx\nbut these goals might fail"));
    assert!(prompts[1].contains(r#""kind":"ensures""#) && prompts[1].contains("counterexample"));
    // The file keeps its layout.
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        ABS.replace("?impl", "if x < 0 { -x } else { x }")
    );
}

#[test]
fn compile_errors_go_back_to_the_model() {
    let path = file("compile", "fn twice(x: Int) -> Int = ?impl\n");
    let (result, prompts) = fill(&path, &["x * \"2\"", "x * 2"]);
    assert_eq!(result.unwrap()[0].tries, 2);
    assert!(
        prompts[1].contains("but it does not compile:"),
        "{}",
        prompts[1]
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "fn twice(x: Int) -> Int = x * 2\n"
    );
}

#[test]
fn a_hole_left_is_not_a_fill() {
    let path = file("hole", "fn one() -> Int = ?impl\n");
    let (result, prompts) = fill(&path, &["?again", "1"]);
    assert_eq!(result.unwrap()[0].tries, 2);
    assert!(prompts[1].contains("it leaves a hole"));
}

#[test]
fn gives_up_and_leaves_the_file_as_it_was() {
    let src = "fn one() -> Int = ?impl\n";
    let path = file("give-up", src);
    let (result, _) = fill(&path, &["true", "\"one\"", "()"]);
    let err = result.unwrap_err();
    assert!(
        err.contains("could not fill ?impl in 'one' in 3 tries"),
        "{err}"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), src);
}

#[test]
fn fills_every_hole_in_turn() {
    let path = file("two", "fn a() -> Int = ?first\nfn b() -> Bool = ?second\n");
    let (result, _) = fill(&path, &["1", "true"]);
    let filled = result.unwrap();
    let holes: Vec<&str> = filled.iter().map(|f| f.hole.as_str()).collect();
    assert_eq!(holes, ["first", "second"]);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "fn a() -> Int = 1\nfn b() -> Bool = true\n"
    );
}

#[test]
fn a_failing_model_leaves_the_file_as_it_was() {
    let src = "fn one() -> Int = ?impl\n";
    let path = file("model-fails", src);
    // One wrong answer is written and checked; then the model fails.
    let (result, _) = fill(&path, &["true"]);
    assert_eq!(result.unwrap_err(), "no more answers");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), src);
}

#[test]
fn fills_a_statement_with_statements() {
    let path = file(
        "statement",
        "fn sum_to(n: Int) -> Int {\n  var i = 0\n  var s = 0\n  ?loop\n  s\n}\n",
    );
    let (result, prompts) = fill(&path, &["while i < n {\n  i = i + 1\n  s = s + i\n}"]);
    assert_eq!(result.unwrap()[0].tries, 1);
    assert!(prompts[0].contains("The hole stands as a statement"));
    assert!(prompts[0].contains(r#"{"name":"s","type":"Int","mutable":true}"#));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "fn sum_to(n: Int) -> Int {\n  var i = 0\n  var s = 0\n  while i < n {\n    i = i + 1\n    s = s + i\n  }\n  s\n}\n"
    );
}
