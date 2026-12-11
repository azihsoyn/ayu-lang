//! `s.find(p)` and `s.contains(p)` look for the pattern's first byte in 16
//! bytes of `s` at once, also where fewer than 16 are left, reading past
//! the string into the memory after it: only the starts that leave room
//! for the pattern count. So every string, short or long, with the pattern
//! at its start, its end, nowhere, or as long as it or longer, finds what
//! Rust's `str::find` finds.
mod common;
use common::call;

/// Strings of `a`, `b` and `é` of every length up to 40, and patterns of
/// up to 5 such characters, all joined with `|`.
fn cases() -> (Vec<String>, Vec<String>) {
    let mut seed: u64 = 12345;
    let mut next = move || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize
    };
    let alphabet = ["a", "b", "a", "b", "é"];
    let mut word = |n: usize| {
        (0..n)
            .map(|_| alphabet[next() % alphabet.len()])
            .collect::<String>()
    };
    let strings: Vec<String> = (0..=40).flat_map(|n| [word(n), word(n), word(n)]).collect();
    let patterns: Vec<String> = (0..=5).flat_map(|n| [word(n), word(n)]).collect();
    (strings, patterns)
}

#[test]
fn every_length_finds_what_rust_finds() {
    let (strings, patterns) = cases();
    let mut expected: i64 = 0;
    let mut k: i64 = 0;
    for s in &strings {
        for p in &patterns {
            let at = s.find(p.as_str()).map_or(-1, |i| i as i64);
            expected += (at + 2) * (k % 97 + 1);
            k += 1;
        }
    }
    let src = format!(
        r#"
pub fn check() -> Int {{
  let strings = "{}".split("|")
  let patterns = "{}".split("|")
  var total = 0
  var k = 0
  for s in strings {{
    for p in patterns {{
      let at = s.find(p).unwrap_or(-1)
      if s.contains(p) != (at >= 0) {{
        return -1
      }}
      total = total + (at + 2) * (k % 97 + 1)
      k = k + 1
    }}
  }}
  total
}}
"#,
        strings.join("|"),
        patterns.join("|")
    );
    assert_eq!(call(&src, "check", &[]), Some(expected));
}
