//! `json.parse_bytes` over the parsing tests of Nicolas Seriot's JSONTestSuite
//! (https://github.com/nst/JSONTestSuite, MIT License; the files and their
//! license are in `tests/json_test_suite/`). Parsers elsewhere have taken text
//! that is not JSON (a trailing comma, a lone surrogate, a NUL in a string)
//! and refused text that is: every `y_` file is read and every `n_` file
//! refused, and what is done with each `i_` file, which RFC 8259 leaves to the
//! parser, is listed below so that a change to it shows.

mod common;
use common::*;
use std::collections::BTreeMap;
use std::path::Path;

/// `y_` files refused on purpose: an object with one name twice. Programs
/// disagree on which field is meant, so `std/json` takes neither.
const Y_REFUSED: &[&str] = &[
    "y_object_duplicated_key.json",
    "y_object_duplicated_key_and_value.json",
];

/// The `i_` files that are read; the others are refused. A whole number
/// that an `Int` cannot hold is read as a `Float` only where it is one
/// exactly (`1e20`); a number past a `Float`'s range is refused, one too
/// small for it is 0. Text that is not UTF-8, a byte-order mark and a
/// surrogate that is not one of a pair are refused, and so are 500 nested
/// arrays, which is past the depth `json.parse_bytes` reads.
const I_READ: &[&str] = &[
    "i_number_double_huge_neg_exp.json",
    "i_number_real_underflow.json",
    "i_number_too_big_pos_int.json",
];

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
fn json_test_suite_is_read_as_listed() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/json_test_suite");
    let mut files = BTreeMap::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        if name.ends_with(".json") {
            files.insert(name, std::fs::read(&path).unwrap());
        }
    }
    assert_eq!(files.len(), 318, "the suite's files in {}", dir.display());

    let cases: Vec<String> = files
        .iter()
        .map(|(name, data)| format!("    (\"{name}\", \"{}\"),\n", base64(data)))
        .collect();
    let program = format!(
        r#"
import "std/base64"
import "std/json"

fn cases() -> Array[(String, String)] = [
{}]

pub fn main() with Stdio {{
  for c in cases() {{
    let read = match base64.decode(c.1) {{
      Ok(b) => json.parse_bytes(b).is_ok(),
      Err(_) => false,
    }}
    print("${{c.0}} ${{if read {{ "read" }} else {{ "refused" }}}}")
  }}
}}
"#,
        cases.concat()
    );

    let mut wrong = Vec::new();
    let mut seen = 0;
    for line in printed(&program).iter().map(|v| v.to_string()) {
        let (name, outcome) = line.rsplit_once(' ').unwrap();
        let read = outcome == "read";
        let expected = match &name[..2] {
            "y_" => !Y_REFUSED.contains(&name),
            "n_" => false,
            _ => I_READ.contains(&name),
        };
        if read != expected {
            wrong.push(format!("{name}: {outcome}"));
        }
        seen += 1;
    }
    assert_eq!(seen, files.len(), "a line for each file");
    assert!(wrong.is_empty(), "not as listed:\n{}", wrong.join("\n"));
}
