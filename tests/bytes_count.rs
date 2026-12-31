//! `Bytes.count(byte)` reads eight bytes at a time and finds the equal ones
//! with arithmetic on the word. The usual forms of that trick are wrong in
//! known ways, each a test here: the short form (`(x - 0x01..) & ~x &
//! 0x80..`) also marks a byte of 1 above a byte of 0, which is right for
//! "is there one" and wrong for "how many"; a byte with its top bit set is
//! taken for one without; and the bytes after the last whole word are
//! forgotten or read past the end.

mod common;
use common::printed;

/// `count` against a loop over `at`, for the bytes `made` builds.
fn agree(made: &str) {
    let src = format!(
        r#"
fn slow(b: Bytes, byte: Int) -> Int {{
  var n = 0
  for i in 0..b.len() {{
    if b.at(i) == byte {{
      n = n + 1
    }}
  }}
  n
}}

pub fn main() with Stdio {{
  var wrong = 0
  var checked = 0
{made}
  print("${{wrong}} wrong of ${{checked}}")
}}
"#
    );
    let out = printed(&src);
    let text = out[0].to_string();
    assert!(text.starts_with("0 wrong of "), "{text}");
    assert!(!text.ends_with(" of 0"), "{text}");
}

#[test]
fn a_byte_of_one_above_an_equal_byte_is_not_counted() {
    // Every byte value, with the value one more (and one less) right after
    // it, at every place in a word.
    agree(
        r#"
  for v in 0..256 {
    for at in 0..15 {
      var b = Bytes.filled(16, v.bit_xor(85))
      b = b.set(at, v)
      b = b.set(at + 1, (v + 1) % 256)
      for byte in [v, (v + 1) % 256, (v + 255) % 256] {
        checked = checked + 1
        if b.count(byte) != slow(b, byte) {
          wrong = wrong + 1
        }
      }
    }
  }
"#,
    );
}

#[test]
fn a_byte_that_differs_in_its_top_bit_is_not_counted() {
    agree(
        r#"
  for v in 0..256 {
    var b = Bytes.filled(24, v.bit_xor(128))
    b = b.set(3, v).set(8, v).set(23, v)
    for byte in [v, v.bit_xor(128)] {
      checked = checked + 1
      if b.count(byte) != slow(b, byte) {
        wrong = wrong + 1
      }
    }
  }
"#,
    );
}

#[test]
fn every_length_counts_the_bytes_after_the_last_word_and_none_past_the_end() {
    // All equal, none equal, and only the last byte equal, for each length
    // around one, two and three words.
    agree(
        r#"
  for n in 0..27 {
    let all = Bytes.filled(n, 10)
    let none = Bytes.filled(n, 11)
    checked = checked + 2
    if all.count(10) != n {
      wrong = wrong + 1
    }
    if none.count(10) != 0 {
      wrong = wrong + 1
    }
    if n > 0 {
      let last = none.set(n - 1, 10)
      checked = checked + 1
      if last.count(10) != 1 {
        wrong = wrong + 1
      }
    }
  }
"#,
    );
}

#[test]
fn a_part_of_other_bytes_counts_its_own() {
    // `subbytes` of a larger value: what is around the part is not counted.
    agree(
        r#"
  let whole = Bytes.filled(64, 10)
  for from in 0..20 {
    for len in 0..20 {
      let part = whole.subbytes(from, from + len)
      checked = checked + 1
      if part.count(10) != len {
        wrong = wrong + 1
      }
    }
  }
"#,
    );
}
