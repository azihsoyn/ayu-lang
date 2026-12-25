//! A field that a derived type does not have is checked as `json.parse`
//! checks it, though nothing is made of it. Readers that skip such a value
//! by counting brackets and quotes take text that is not JSON there (a bad
//! escape, bytes that are not UTF-8, a name twice), and so read a document
//! that their own `parse` refuses. Here each file of JSONTestSuite
//! (https://github.com/nst/JSONTestSuite, MIT License, in
//! `tests/json_test_suite/`) is put as such a field's value, and `json.read`
//! must read the document exactly where `json.parse_bytes` does: also
//! after 300 bytes of an array, where std/json asks the host to check the
//! rest (`json_value_end`, `src/runtime/jsonskip.rs`).

mod common;
use common::*;
use std::collections::BTreeMap;
use std::path::Path;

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

const PROGRAM: &str = r#"
import "std/base64"
import "std/json"

struct Kept derives Json {
  a: Int
}

fn same(name: String, b: Bytes) -> String {
  let parsed = json.parse_bytes(b).is_ok()
  let read: Result[Kept, json.Error] = json.read_bytes(b)
  if parsed == read.is_ok() { "" } else { "${name}: parse ${parsed}, read ${read.is_ok()}" }
}

pub fn main() with Stdio {
  for c in cases() {
    match base64.decode(c.1) {
      Ok(text) => {
        let before = "{\"a\":1,\"x\":".to_bytes()
        let after = "}".to_bytes()
        print(same(c.0, before.concat(text).concat(after)))
        let first = "[{\"x\":".to_bytes()
        let last = ",\"a\":2}]".to_bytes()
        let all: Result[Array[Kept], json.Error] = json.read_bytes(first.concat(text).concat(last))
        let parsed = json.parse_bytes(first.concat(text).concat(last)).is_ok()
        print(if parsed == all.is_ok() { "" } else { "${c.0} in an array: parse ${parsed}, read ${all.is_ok()}" })
        let far = "{\"x\":[1,\"@PAD@\",".to_bytes()
        let end = "],\"a\":3}".to_bytes()
        let text3 = far.concat(text).concat(end)
        let late: Result[Kept, json.Error] = json.read_bytes(text3)
        let parsed3 = json.parse_bytes(text3).is_ok()
        let a = match late {
          Ok(k) => k.a
          Err(_) => 3
        }
        print(if parsed3 == late.is_ok() && a == 3 { "" } else { "${c.0} after 300 bytes: parse ${parsed3}, read ${late.is_ok()}, a ${a}" })
      }
      Err(_) => print("${c.0}: not base64")
    }
  }
}
"#;

#[test]
fn a_skipped_field_is_checked_as_parse_checks_it() {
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
        "{}\nfn cases() -> Array[(String, String)] = [\n{}]\n",
        PROGRAM.replace("@PAD@", &"p".repeat(300)),
        cases.concat()
    );
    let out: Vec<String> = printed(&program).iter().map(|v| v.to_string()).collect();
    assert_eq!(out.len(), 3 * files.len(), "three lines for each file");
    let wrong: Vec<&String> = out.iter().filter(|l| !l.is_empty()).collect();
    assert!(
        wrong.is_empty(),
        "read where parse refuses, or the other way:\n{wrong:#?}"
    );
}

/// A name twice in a skipped object is refused, however it is written: with
/// an escape (`"\u0061"` is `"a"`), among many fields, or nested.
#[test]
fn a_name_twice_in_a_skipped_object_is_refused() {
    let program = r#"
import "std/json"

struct Kept derives Json {
  a: Int
}

fn kept(text: String) -> Bool {
  let r: Result[Kept, json.Error] = json.read(text)
  r.is_ok()
}

pub fn main() with Stdio {
  let texts = [
    "{\"a\":1,\"x\":{\"b\":1,\"b\":2}}",
    "{\"a\":1,\"x\":{\"b\":1,\"\\u0062\":2}}",
    "{\"a\":1,\"x\":{\"\\u0062\":1,\"b\":2}}",
    "{\"a\":1,\"x\":{\"k1\":1,\"k2\":1,\"k3\":1,\"k4\":1,\"k5\":1,\"k6\":1,\"k7\":1,\"k8\":1,\"k9\":1,\"k1\":1}}",
    "{\"a\":1,\"x\":[{\"y\":{\"long name here\":1,\"long name here\":2}}]}",
    "{\"a\":1,\"x\":{\"b\":1,\"bb\":2,\"b \":3}}",
    "{\"a\":1,\"x\":{\"k1\":1,\"k2\":1,\"k3\":1,\"k4\":1,\"k5\":1,\"k6\":1,\"k7\":1,\"k8\":1,\"k9\":1,\"k10\":1}}",
  ]
  for t in texts {
    print("${kept(t)} ${json.parse(t).is_ok()}")
  }
}
"#;
    let out: Vec<String> = printed(program).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "false false",
            "false false",
            "false false",
            "false false",
            "false false",
            "true true",
            "true true"
        ]
    );
}

/// The same, past where std/json asks the host to check a skipped value
/// (`json_value_end`): a name twice, written with an escape, and among more
/// names than the host compares.
#[test]
fn a_name_twice_far_in_a_skipped_value_is_refused() {
    let pad = "p".repeat(300);
    let many: Vec<String> = (0..300).map(|k| format!("\\\"k{k}\\\":1")).collect();
    let many = many.join(",");
    let program = format!(
        r#"
import "std/json"

struct Kept derives Json {{
  a: Int
}}

fn kept(text: String) -> Bool {{
  let r: Result[Kept, json.Error] = json.read(text)
  r.is_ok()
}}

pub fn main() with Stdio {{
  let texts = [
    "{{\"a\":1,\"x\":[\"{pad}\",{{\"b\":1,\"b\":2}}]}}",
    "{{\"a\":1,\"x\":[\"{pad}\",{{\"b\":1,\"\\u0062\":2}}]}}",
    "{{\"a\":1,\"x\":[\"{pad}\",{{\"y\":{{\"long name here\":1,\"long name here\":2}}}}]}}",
    "{{\"a\":1,\"x\":[\"{pad}\",{{{many},\"k7\":2}}]}}",
    "{{\"a\":1,\"x\":[\"{pad}\",{{{many}}}]}}",
    "{{\"a\":1,\"x\":[\"{pad}\",{{\"b\":1,\"bb\":2,\"b \":3}}]}}",
  ]
  for t in texts {{
    print("${{kept(t)}} ${{json.parse(t).is_ok()}}")
  }}
}}
"#
    );
    let out: Vec<String> = printed(&program).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "false false",
            "false false",
            "false false",
            "false false",
            "true true",
            "true true"
        ]
    );
}
