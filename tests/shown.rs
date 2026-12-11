//! `Show`'s `shown()` (SPEC §4, the prelude's traits): a `String` or a
//! `Char` inside another value is quoted, as a literal that reads back as
//! it, with every character that cannot be seen written as an escape; a
//! value on its own is its text, as it was.

mod common;
use common::printed;

fn shown(src: &str) -> Vec<String> {
    printed(src).iter().map(|v| v.to_string()).collect()
}

#[test]
fn strings_inside_values_are_quoted_and_tell_apart() {
    let src = r#"
struct User derives Show { name: String, initial: Char, age: Int }
enum Shape derives Show { Named(String), Dot }
pub fn main() with Stdio {
  print("${["a, b"]} ${["a", "b"]}")
  print("${Some('x')} ${Some('\'')} ${Some('"')} ${Some("'")}")
  print("${("a", 1)} ${User { name: "Ann", initial: 'A', age: 3 }} ${Named("n")} ${Dot}")
  print("${[[["deep"]]]}")
  print("${"top\tlevel"}")
  print("${'x'.shown()} ${"y".shown()} ${3.shown()}")
}
"#;
    assert_eq!(
        shown(src),
        [
            r#"["a, b"] ["a", "b"]"#,
            r#"Some('x') Some('\'') Some('"') Some("'")"#,
            r#"("a", 1) User { name: "Ann", initial: 'A', age: 3 } Named("n") Dot"#,
            r#"[[["deep"]]]"#,
            "top\tlevel",
            r#"'x' "y" 3"#,
        ]
    );
}

#[test]
fn what_cannot_be_seen_is_an_escape() {
    let src = r#"
pub fn main() with Stdio {
  print("${["x\ny\r\t", "q\"\\", "\${x} $5", "\u{1b}[31m", "\u{7f}\u{85}\u{9b}"]}")
  print("${["\u{202e}\u{2066}\u{200b}\u{200d}\u{feff}\u{ad}", "\u{2028}\u{2029}"]}")
  print("${["\u{3164}\u{115f}\u{34f}", "✔\u{fe0f}", "\u{e0100}\u{e0041}\u{e0fff}"]}")
  print("${["\u{fdd0}\u{fffe}\u{1ffff}\u{10ffff}", "\u{e0b0}\u{f0000}"]}")
  print("${["鮎 🐟", "\u{a0}\u{3000}", "\u{378}", "é"]}")
}
"#;
    assert_eq!(
        shown(src),
        [
            r#"["x\ny\r\t", "q\"\\", "\${x} $5", "\u{1b}[31m", "\u{7f}\u{85}\u{9b}"]"#,
            r#"["\u{202e}\u{2066}\u{200b}\u{200d}\u{feff}\u{ad}", "\u{2028}\u{2029}"]"#,
            r#"["\u{3164}\u{115f}\u{34f}", "✔\u{fe0f}", "\u{e0100}\u{e0041}\u{e0fff}"]"#,
            r#"["\u{fdd0}\u{fffe}\u{1ffff}\u{10ffff}", "\u{e0b0}\u{f0000}"]"#,
            "[\"鮎 🐟\", \"\u{a0}\u{3000}\", \"\u{378}\", \"é\"]",
        ]
    );
}

/// Every code point the shown form escapes or keeps, checked against the
/// sets SPEC names: what is shown is printable, and reads back as the
/// string it came from.
#[test]
fn a_shown_string_reads_back_as_itself() {
    // Code points around each edge of the escaped sets, and some of each.
    let mut cps: Vec<u32> = (0..0x250).collect();
    cps.extend([
        0x34e, 0x34f, 0x350, 0x5ff, 0x600, 0x605, 0x606, 0x61b, 0x61c, 0x61d, 0x115e, 0x115f,
        0x1160, 0x1161, 0x17b3, 0x17b4, 0x17b5, 0x17b6, 0x180a, 0x180b, 0x180f, 0x1810, 0x200a,
        0x200b, 0x200f, 0x2010, 0x2027, 0x2028, 0x202e, 0x202f, 0x205f, 0x2060, 0x206f, 0x2070,
        0x3000, 0x3163, 0x3164, 0x3165, 0xd7ff, 0xe000, 0xf8ff, 0xf900, 0xfdcf, 0xfdd0, 0xfdef,
        0xfdf0, 0xfdff, 0xfe00, 0xfe0f, 0xfe10, 0xfefe, 0xfeff, 0xff00, 0xff9f, 0xffa0, 0xffa1,
        0xffef, 0xfff0, 0xfff8, 0xfff9, 0xfffb, 0xfffc, 0xfffd, 0xfffe, 0xffff, 0x10000, 0x1bc9f,
        0x1bca0, 0x1bca3, 0x1bca4, 0x1d172, 0x1d173, 0x1d17a, 0x1d17b, 0x1f41f, 0x1fffe, 0x1ffff,
        0x20000, 0xdffff, 0xe0000, 0xe0fff, 0xe1000, 0xeffff, 0xf0000, 0x10fffd, 0x10ffff,
    ]);
    let texts: Vec<String> = cps
        .chunks(16)
        .map(|c| c.iter().filter_map(|&cp| char::from_u32(cp)).collect())
        .collect();
    // Each text, written as its code points so that the program's source
    // has no character of its own to escape.
    let arg = |t: &str| {
        let codes: Vec<String> = t
            .chars()
            .map(|c| format!("\\u{{{:x}}}", c as u32))
            .collect();
        format!("\"{}\"", codes.join(""))
    };
    let list: Vec<String> = texts.iter().map(|t| arg(t)).collect();
    let src = format!(
        "pub fn main() with Stdio {{\n  for t in [{}] {{\n    print([t].to_string())\n  }}\n}}\n",
        list.join(", ")
    );
    let out = shown(&src);
    assert_eq!(out.len(), texts.len());
    // Each shown text, read back by the compiler as the element of a list
    // literal, is its string again.
    let back = format!(
        "pub fn main() with Stdio {{\n{}\n}}\n",
        out.iter()
            .map(|s| format!("  for t in {s} {{\n    print(t)\n  }}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert_eq!(shown(&back), texts, "read back");
    for s in &out {
        for c in s.chars() {
            let cp = c as u32;
            let hidden = cp < 0x20
                || (0x7f..=0x9f).contains(&cp)
                || (0xe000..=0xf8ff).contains(&cp)
                || cp >= 0xf0000
                || (0xfdd0..=0xfdef).contains(&cp)
                || cp & 0xfffe == 0xfffe;
            assert!(!hidden, "{cp:#x} is shown as it is in {s}");
        }
    }
}
