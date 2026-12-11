//! How `Bytes` is shown (SPEC §4, "Bytes"): `b"..."`, printable ASCII as it
//! is, `"` and `\` escaped, and every other byte one way (`\n`, `\r`, `\t`,
//! else `\xNN` in lower case), so the text is printable ASCII on one line
//! and no two byte strings show the same; and `preview(n)`, which cuts it
//! with the whole length after the closing quote.

mod common;
use common::{printed, run_err};

fn shown(src: &str) -> Vec<String> {
    printed(src).iter().map(|v| v.to_string()).collect()
}

#[test]
fn every_byte_is_shown_one_way() {
    // All 256 bytes, then what each one became, split at the escapes.
    let src = r#"
pub fn main() with Stdio {
  var b = Bytes.new()
  var i = 0
  while i < 256 {
    b = b.push(i)
    i = i + 1
  }
  print("${b}")
}
"#;
    let out = shown(src);
    let text = &out[0];
    assert!(text.starts_with("b\"") && text.ends_with('"'), "{text}");
    assert!(
        text.bytes().all(|c| (0x20..=0x7e).contains(&c)),
        "printable ASCII only: {text}"
    );
    let mut want = String::from("b\"");
    for c in 0u8..=255 {
        match c {
            b'"' => want.push_str("\\\""),
            b'\\' => want.push_str("\\\\"),
            b'\n' => want.push_str("\\n"),
            b'\r' => want.push_str("\\r"),
            b'\t' => want.push_str("\\t"),
            0x20..=0x7e => want.push(c as char),
            _ => want.push_str(&format!("\\x{c:02x}")),
        }
    }
    want.push('"');
    assert_eq!(text, &want);
}

#[test]
fn text_reads_as_it_is_and_nothing_breaks_the_line() {
    let src = r#"
pub fn main() with Stdio {
  print("${"GET /\r\n".to_bytes()}")
  print("${Bytes.new()}")
  print("${"é\u{1b}[31m\u{202e}".to_bytes()}")
  print("${["a".to_bytes(), Bytes.filled(2, 0)]}")
  print("${Some("q\"x".to_bytes())}")
}
"#;
    assert_eq!(
        shown(src),
        [
            r#"b"GET /\r\n""#,
            r#"b"""#,
            r#"b"\xc3\xa9\x1b[31m\xe2\x80\xae""#,
            r#"[b"a", b"\x00\x00"]"#,
            r#"Some(b"q\"x")"#,
        ]
    );
}

#[test]
fn a_preview_cuts_after_n_bytes_and_says_how_many_there_were() {
    let src = r#"
pub fn main() with Stdio {
  let b = "GET /index.html HTTP/1.1\r\n".to_bytes()
  print(b.preview(5))
  print(b.preview(0))
  print(b.preview(b.len()))
  print(b.preview(1000))
  print(Bytes.new().preview(0))
  // A quote among the bytes cannot write the count: it is escaped.
  print("\" ... (1 bytes)".to_bytes().preview(3))
}
"#;
    assert_eq!(
        shown(src),
        [
            r#"b"GET /" ... (26 bytes)"#,
            r#"b"" ... (26 bytes)"#,
            r#"b"GET /index.html HTTP/1.1\r\n""#,
            r#"b"GET /index.html HTTP/1.1\r\n""#,
            r#"b"""#,
            r#"b"\" ." ... (15 bytes)"#,
        ]
    );
}

#[test]
fn a_negative_count_fails_its_requires() {
    let src = r#"
pub fn f(n: Int) -> Int = "abc".to_bytes().preview(n).len()
"#;
    let err = run_err(src, "f", &[-1]);
    assert!(err.contains("requires"), "{err}");
}
