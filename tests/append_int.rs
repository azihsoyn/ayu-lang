//! `"w${n}"`: a number after text is written into the string being made
//! (`str_append_int_function` in `src/codegen.rs`): in place when the text
//! is the call's alone and has the room, and otherwise into one new string.
//! The number was made a string of its own first, then copied and freed.
//!
//! The text is the same for every number (both ends of `Int`, 0, one digit
//! and many), from a literal, from a string shared with another variable
//! (which keeps its text), and in a loop that builds one long string.
mod common;
use common::*;

/// A program whose `check` gives 1 when `got` (an Ayu expression) is
/// `want`.
fn same(prelude: &str, got: &str, want: &str) -> bool {
    let src =
        format!("{prelude}\npub fn check() -> Int = if {got} == \"{want}\" {{ 1 }} else {{ 0 }}\n");
    call(&src, "check", &[]) == Some(1)
}

#[test]
fn the_text_is_the_number() {
    for n in [
        i64::MIN,
        i64::MIN + 1,
        -1_000_000_007,
        -10,
        -9,
        -1,
        0,
        1,
        9,
        10,
        99,
        100,
        12345,
        i64::MAX - 1,
        i64::MAX,
    ] {
        let lit = if n == i64::MIN {
            "(-9223372036854775807 - 1)".to_string()
        } else {
            format!("({n})")
        };
        let prelude = format!("fn n() -> Int = {lit}");
        assert!(same(&prelude, "\"w${n()}\"", &format!("w{n}")), "w{n}");
        assert!(same(&prelude, "\"${n()}\"", &format!("{n}")), "{n}");
        assert!(
            same(&prelude, "\"a${n()}b${n()}\"", &format!("a{n}b{n}")),
            "a{n}b{n}"
        );
    }
}

#[test]
fn a_shared_string_keeps_its_text() {
    let base = "shared-prefix-that-is-long-enough-to-grow";
    let prelude = format!(
        "fn both() -> String {{
  let base = \"{base}\"
  let a = \"${{base}}${{12}}\"
  let b = \"${{base}}${{-345}}\"
  \"${{a}}|${{b}}|${{base}}\"
}}"
    );
    assert!(same(
        &prelude,
        "both()",
        &format!("{base}12|{base}-345|{base}")
    ));
}

#[test]
fn a_string_built_in_a_loop() {
    let prelude = "fn built(n: Int) -> String {
  var s = \"\"
  var i = 0
  while i < n {
    s = \"${s}${i - 500},\"
    i = i + 1
  }
  s
}";
    let want: String = (0..1000).map(|i| format!("{},", i - 500)).collect();
    assert!(same(prelude, "built(1000)", &want));
    // And how long it is, past where a string gets room to grow.
    let src = format!("{prelude}\npub fn len(n: Int) -> Int = built(n).len()\n");
    assert_eq!(call(&src, "len", &[1000]), Some(want.len() as i64));
}

#[test]
fn nothing_is_left_behind() {
    let src = "
pub fn rounds(n: Int) -> Int {
  let base = \"a-prefix-long-enough-to-get-room-to-grow-\"
  var total = 0
  var i = 0
  while i < n {
    let w = \"w${i}\"
    let v = \"${base}${i}\"
    // A string of its own with no room, used up here: the new one takes
    // its place, and it is let go.
    let t = i.to_string()
    let u = \"${t}${i}\"
    total = total + w.len() + v.len() + u.len()
    i = i + 1
  }
  total
}
";
    let w = wasm_no_trace(src);
    let (_, small) = run_and_measure(&w, "rounds", 10);
    let (_, large) = run_and_measure(&w, "rounds", 200_000);
    assert_eq!(small, large, "memory grows with the rounds");
}
