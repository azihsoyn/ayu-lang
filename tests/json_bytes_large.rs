//! `json.parse_bytes` of a long text checks it once as a whole where the
//! faster reader will read it, and that reader then takes its strings as
//! they are. Parsers elsewhere have let through bytes that are not UTF-8
//! on such a path (an overlong form of `/` or of NUL, a surrogate written
//! as three bytes, a character cut off by the closing quote): each is
//! refused here in a long text as in a short one, in a string and in a
//! name, and a text that is UTF-8 is read as `json.parse` reads it.

mod common;
use common::*;

fn base64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            if k <= c.len() {
                out.push(A[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[test]
fn a_long_text_that_is_not_utf8_is_refused_and_one_that_is_reads_as_parse_does() {
    // What stands between the quotes, and whether it is UTF-8.
    let insides: &[(&str, &[u8], bool)] = &[
        ("ascii", b"plain", true),
        ("two bytes", "\u{e9}".as_bytes(), true),
        ("three bytes", "\u{20ac}".as_bytes(), true),
        ("four bytes", "\u{1f600}".as_bytes(), true),
        ("the last character", "\u{10ffff}".as_bytes(), true),
        ("a continuation alone", &[0x80], false),
        ("cut off by the quote", &[0xc3], false),
        ("three bytes cut off", &[0xe2, 0x82], false),
        ("four bytes cut off", &[0xf0, 0x9f, 0x98], false),
        ("overlong slash", &[0xc0, 0xaf], false),
        ("overlong NUL", &[0xc0, 0x80], false),
        ("overlong in three", &[0xe0, 0x80, 0xaf], false),
        ("overlong in four", &[0xf0, 0x80, 0x80, 0xaf], false),
        ("a surrogate", &[0xed, 0xa0, 0x80], false),
        ("past the last character", &[0xf4, 0x90, 0x80, 0x80], false),
        ("five bytes", &[0xf8, 0x88, 0x80, 0x80, 0x80], false),
        ("0xff", &[0xff], false),
    ];
    let mut cases = Vec::new();
    for (what, inside, utf8) in insides {
        for (place, before, after) in [
            ("string", &b"{\"k\":\""[..], &b"\"}"[..]),
            ("name", &b"{\""[..], &b"\":1}"[..]),
        ] {
            let tail = [before, inside, after].concat();
            cases.push((format!("{what} in a {place}"), tail, *utf8));
        }
    }
    let rows: Vec<String> = cases
        .iter()
        .map(|(_, tail, _)| format!("    \"{}\",\n", base64(tail)))
        .collect();
    let program = format!(
        r#"
import "std/base64"
import "std/json"

fn tails() -> Array[String] = [
{}]

fn sum(text: String) -> Int {{
  var h = 7
  for b in text.to_bytes() {{
    h = (h * 31 + b) % 1000003
  }}
  h
}}

fn seen(r: Result[json.Value, json.Error]) -> String = match r {{
  Ok(v) => "read ${{sum(json.write(v))}}"
  Err(_) => "refused"
}}

pub fn main() with Stdio {{
  let filler = ("[" + "{{\"a\":1,\"b\":true,\"c\":\"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\",\"d\":null}},".repeat(740)).to_bytes()
  for t in tails() {{
    let tail = base64.decode(t).unwrap_or("?".to_bytes())
    let last = filler.concat(tail).concat("]".to_bytes())
    let first = "[".to_bytes().concat(tail).concat(",".to_bytes()).concat(filler.subbytes(1, filler.len())).concat("0]".to_bytes())
    let short = "[".to_bytes().concat(tail).concat("]".to_bytes())
    print(seen(json.parse_bytes(last)))
    print(seen(json.parse_bytes(first)))
    print(seen(json.parse_bytes(short)))
    print(match last.decode_utf8() {{
      Some(text) => seen(json.parse(text))
      None => "not text"
    }})
  }}
}}
"#,
        rows.concat()
    );
    let lines: Vec<String> = printed(&program).iter().map(|v| v.to_string()).collect();
    assert_eq!(lines.len(), 4 * cases.len());
    let mut wrong = Vec::new();
    for ((what, _, utf8), got) in cases.iter().zip(lines.chunks(4)) {
        let [last, first, short, parsed] = got else {
            unreachable!()
        };
        let ok = if *utf8 {
            last.starts_with("read ")
                && first.starts_with("read ")
                && short.starts_with("read ")
                && parsed == last
        } else {
            last == "refused" && first == "refused" && short == "refused" && parsed == "not text"
        };
        if !ok {
            wrong.push(format!("{what}: {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
