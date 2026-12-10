//! `String.to_upper()` and `to_lower()` (SPEC §4): ASCII only, as `Char`'s.

use ayu::{compile, runtime::run};

fn lines(src: &str) -> Vec<String> {
    let wasm = compile(src).unwrap_or_else(|e| panic!("compile error: {e}"));
    run(&wasm, "main", &[], false)
        .unwrap()
        .1
        .output
        .iter()
        .map(|v| v.to_string())
        .collect()
}

#[test]
fn case_mapping_is_ascii_only() {
    let src = r#"
pub fn main() with Stdio {
  print("Hello, World! 123".to_upper())
  print("Hello, World! 123".to_lower())
  print("ÉcoleΣ 鮎 nRT".to_upper())
  print("ÉcoleΣ 鮎 NRT".to_lower())
  print("${"".to_upper().len()}")
  print("${"INF".to_lower() == "inf"}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "HELLO, WORLD! 123",
            "hello, world! 123",
            "ÉCOLEΣ 鮎 NRT",
            "ÉcoleΣ 鮎 nrt",
            "0",
            "true",
        ]
    );
}

mod common;

/// Sixteen bytes are done an instruction and the rest one by one: for every
/// length up to 80 and bytes of every value at every place, the result is
/// what changing each byte alone gives, and the text itself is as it was.
const BYTES: &str = r#"
fn text(b: Bytes) -> String = b.raw_string()

fn draw(state: Int) -> Int = (state * 1103515245 + 12345) % 2147483648

fn wrong(seed: Int, n: Int) -> Int {
  var state = seed
  var b = Bytes.new()
  var upper = Bytes.new()
  var lower = Bytes.new()
  var k = 0
  while k < n {
    state = draw(state)
    // One in three a byte just outside or at the ends of the letters.
    let edge = [64, 65, 90, 91, 96, 97, 122, 123, 0, 255, 127, 128, 193, 225, 32, 223]
    let c = if (state / 65536) % 3 == 0 { edge.at((state / 1024) % 16) } else { (state / 256) % 256 }
    b = b.push(c)
    upper = upper.push(if c >= 97 && c <= 122 { c - 32 } else { c })
    lower = lower.push(if c >= 65 && c <= 90 { c + 32 } else { c })
    k = k + 1
  }
  let s = text(b)
  let kept = text(b)
  var bad = 0
  if s.to_upper().to_bytes() != upper { bad = bad + 1 }
  if s.to_lower().to_bytes() != lower { bad = bad + 1 }
  if s.to_upper().len() != n || s.to_lower().len() != n { bad = bad + 1 }
  // The text was only read.
  if s.to_bytes() != kept.to_bytes() { bad = bad + 1 }
  bad
}

pub fn against_each_byte(seed: Int) -> Int {
  var bad = 0
  var n = 0
  while n <= 80 {
    bad = bad + wrong(seed + n, n)
    n = n + 1
  }
  bad + wrong(seed, 1000) + wrong(seed, 4099)
}

// Texts changed and dropped `n` times.
pub fn again(n: Int) -> Int {
  var total = 0
  var k = 0
  while k < n {
    let s = "Content-Type: text/html; charset=UTF-8 " + k.to_string()
    total = total + s.to_lower().len() + s.to_upper().len()
    k = k + 1
  }
  total
}
"#;

fn module() -> Vec<u8> {
    let typed = ayu::check_with_prelude_fns(BYTES, ayu::Mode::Build, &["text"])
        .unwrap_or_else(|e| panic!("compile error: {e}"));
    let wasm = ayu::generate(&typed);
    wasmparser::validate(&wasm).expect("generated module must validate");
    wasm
}

#[test]
fn each_byte_is_changed_as_it_is_alone() {
    let wasm = module();
    for seed in [1, 77, 4242] {
        let bad = run(&wasm, "against_each_byte", &[seed], false)
            .unwrap_or_else(|e| panic!("{e:#}"))
            .0;
        assert_eq!(bad, Some(0), "seed {seed}");
    }
}

#[test]
fn the_texts_are_given_back() {
    let wasm = module();
    let (small, pages_small) = common::run_and_measure(&wasm, "again", 20);
    let (large, pages_large) = common::run_and_measure(&wasm, "again", 20000);
    assert!(small > 0 && large > small);
    assert_eq!(pages_small, pages_large, "memory grew with the rounds");
}
