//! A field that a derived type does not have. `json.read_bytes` checks it
//! as `json.parse` checks it, though nothing is made of it. `json.read` of a
//! `String`, which passes over it by stage 1's places, for now checks only
//! its brackets (and the text is UTF-8, being a `String`'s): like simdjson's
//! On-Demand, it takes text there that is not JSON (a bad escape or number,
//! a name twice), and so reads a document that `parse` refuses. That is the
//! known failure of readers that skip by counting brackets: two readers of
//! one document disagree. It is kept here in the open, to be closed by
//! checking those values in bulk in stage 1. What `read` of a `String`
//! never does is refuse a document `parse` reads.
//!
//! Each file of JSONTestSuite (https://github.com/nst/JSONTestSuite, MIT
//! License, in `tests/json_test_suite/`) is put as such a field's value:
//! `json.read_bytes` must read the document exactly where
//! `json.parse_bytes` does, also after 300 bytes of an array, where
//! std/json asks the host to check the rest (`json_value_end`,
//! `src/runtime/jsonskip.rs`), and `json.read` wherever it does.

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

// Read as text too, where it is UTF-8: `read` passes over a skipped object
// or array by stage 1's places, `read_bytes` by the bytes.
fn kept_text(b: Bytes) -> Result[Kept, json.Error] = match b.decode_utf8() {
  Some(s) => json.read(s)
  None => json.read_bytes(b)
}

fn all_text(b: Bytes) -> Result[Array[Kept], json.Error] = match b.decode_utf8() {
  Some(s) => json.read(s)
  None => json.read_bytes(b)
}

fn same(name: String, b: Bytes) -> String {
  let parsed = json.parse_bytes(b).is_ok()
  let read: Result[Kept, json.Error] = json.read_bytes(b)
  let text = kept_text(b).is_ok()
  if parsed == read.is_ok() && (text || !parsed) { "" } else { "${name}: parse ${parsed}, read ${read.is_ok()}, as text ${text}" }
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
        let all_t = all_text(first.concat(text).concat(last)).is_ok()
        print(if parsed == all.is_ok() && (all_t || !parsed) { "" } else { "${c.0} in an array: parse ${parsed}, read ${all.is_ok()}, as text ${all_t}" })
        let far = "{\"x\":[1,\"@PAD@\",".to_bytes()
        let end = "],\"a\":3}".to_bytes()
        let text3 = far.concat(text).concat(end)
        let late: Result[Kept, json.Error] = json.read_bytes(text3)
        let parsed3 = json.parse_bytes(text3).is_ok()
        let late_t = kept_text(text3)
        let a = match late {
          Ok(k) => k.a
          Err(_) => 3
        }
        let a_t = match late_t {
          Ok(k) => k.a
          Err(_) => 3
        }
        print(if parsed3 == late.is_ok() && (late_t.is_ok() || !parsed3) && a == 3 && (a_t == 3 || !parsed3) { "" } else { "${c.0} after 300 bytes: parse ${parsed3}, read ${late.is_ok()}, as text ${late_t.is_ok()}, a ${a} ${a_t}" })
      }
      Err(_) => print("${c.0}: not base64")
    }
  }
}
"#;

#[test]
fn a_skipped_field_is_read_where_parse_reads_it() {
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
        "read_bytes where parse refuses, or a refusal where parse reads:\n{wrong:#?}"
    );
}

/// A name twice in a skipped object is refused by `read_bytes`, however it
/// is written: with an escape (`"\u0061"` is `"a"`), among many fields, or
/// nested. `read` of a `String` takes it for now (see above).
#[test]
fn a_name_twice_in_a_skipped_object_is_refused_by_read_bytes() {
    let program = r#"
import "std/json"

struct Kept derives Json {
  a: Int
}

fn kept(text: String) -> String {
  let r: Result[Kept, json.Error] = json.read(text)
  let b: Result[Kept, json.Error] = json.read_bytes(text.to_bytes())
  "${r.is_ok()} ${b.is_ok()}"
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
            "true false false",
            "true false false",
            "true false false",
            "true false false",
            "true false false",
            "true true true",
            "true true true"
        ]
    );
}

/// The same, past where std/json asks the host to check a skipped value
/// (`json_value_end`): a name twice, written with an escape, and among more
/// names than the host compares.
#[test]
fn a_name_twice_far_in_a_skipped_value_is_refused_by_read_bytes() {
    let pad = "p".repeat(300);
    let many: Vec<String> = (0..300).map(|k| format!("\\\"k{k}\\\":1")).collect();
    let many = many.join(",");
    let program = format!(
        r#"
import "std/json"

struct Kept derives Json {{
  a: Int
}}

fn kept(text: String) -> String {{
  let r: Result[Kept, json.Error] = json.read(text)
  let b: Result[Kept, json.Error] = json.read_bytes(text.to_bytes())
  "${{r.is_ok()}} ${{b.is_ok()}}"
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
            "true false false",
            "true false false",
            "true false false",
            "true false false",
            "true true true",
            "true true true"
        ]
    );
}

/// What `read` reads by stage 1's places, once a skipped field holds an
/// object or array, is what `parse` and `from_json` read: nested types,
/// arrays, `Option`, escapes, numbers of each kind and space anywhere, with
/// the skipped value first, between the fields, last, or only deep inside.
/// Where only a name twice makes a skipped value not JSON, `read` takes it
/// for now ("one refuses": `parse` does); where its grammar is not (`[1,]`,
/// `[1 2]`, `{"a" 1}`, `[1}`), or a string's escape (`"\x"`, half a
/// surrogate pair), or a number or literal (`01`, `1.`, `tru`), both refuse.
#[test]
fn a_read_by_places_reads_what_parse_reads() {
    let program = r#"
import "std/json"

struct Inner derives Json {
  n: Int
  s: String
}

struct Outer derives Json {
  id: Int
  name: String
  ratio: Float
  ok: Bool
  tags: Array[String]
  inner: Inner
  maybe: Option[Inner]
  list: Array[Inner]
}

fn same(text: String) -> String {
  let read: Result[Outer, json.Error] = json.read(text)
  let parsed: Result[Outer, json.Error] = match json.parse(text) {
    Ok(v) => json.from(v)
    Err(e) => Err(e)
  }
  match (read, parsed) {
    (Ok(a), Ok(b)) => if json.write(a) == json.write(b) { "same" } else { "differ ${json.write(a)} ${json.write(b)}" }
    (Err(_), Err(_)) => "both refuse"
    _ => "one refuses"
  }
}

pub fn main() with Stdio {
  let texts = [
    "{\"x\":{\"q\":[1,2]},\"id\":7,\"name\":\"a\\\"b\\u00e9\",\"ratio\":-1.5e3,\"ok\":true,\"tags\":[\"t\",\"u\"],\"inner\":{\"n\":-3,\"s\":\"\"},\"maybe\":null,\"list\":[]}",
    " { \"id\" : 1 , \"x\" : [ ] , \"name\" : \"n\" , \"ratio\" : 2 , \"ok\" : false , \"tags\" : [ ] , \"inner\" : { \"n\" : 0 , \"y\" : { } , \"s\" : \"s\" } , \"maybe\" : { \"s\" : \"m\" , \"n\" : 12345678901 } , \"list\" : [ { \"n\" : 1 , \"s\" : \"l\" } ] } ",
    "{\"id\":1,\"name\":\"n\",\"ratio\":0.25,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[{\"n\":2,\"s\":\"t\",\"deep\":[{\"z\":null}]}],\"last\":{\"a\":[true,false,null,1e2]}}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":{\"a\":1,\"a\":2}}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[01]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[\"\\x\"]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":{}} x",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[\"\\ud800\"]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[\"\\udc00\"]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[\"\\ud800\\u0041\"]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[\"\\u12G4\"]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[\"a\\\\\\x\"]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[\"\\ud83d\\ude00 \\n\\/\\\\x\"]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[tru]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[nul]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[falsy]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[truex]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[-]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[1.]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[1e]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[.5]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[+1]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[0x10]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[1.5.2]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[00]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[-01]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[1e+]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[NaN]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[12345678901234567890x]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[12345678901234567890]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[1234567890123456789012345678]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[true false]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[0, -0, 0.5, -1.5e-3, 1E+2, 123456789012345678, 1234567890123456, true , false ,null ]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[1,]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[1 2]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[,1]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[{\"a\" 1}]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[{\"a\":}]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[{\"a\":1,}]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[{1:2}]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[[1}]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[{\"a\":1 \"b\":2}]}",
    "{\"id\":1,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":[1,:2]}",
    "{\"id\":1,\"id\":2,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[],\"x\":{}}",
    "{\"x\":{},\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[]}",
    "{\"x\":{},\"\\u0069d\":4,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[]}",
    "{\"x\":{},\"id\":4,\"name\":\"n\",\"ratio\":1,\"ok\":true,\"tags\":[1],\"inner\":{\"n\":1,\"s\":\"s\"},\"maybe\":null,\"list\":[]}",
  ]
  for t in texts {
    print(same("${t}TAIL"))
  }
}
"#;
    // (Each skipped value made longer than std/json's `near()`, and the text
    // eight times longer than where it starts, with space after it, so that
    // `read` reads the text again by its places.)
    let pad = "p".repeat(200);
    let program = program
        .replace("TAIL", &" ".repeat(8000))
        .replace(
            "\\\"x\\\":{\\\"",
            &format!("\\\"x\\\":{{\\\"pad\\\":\\\"{pad}\\\",\\\""),
        )
        .replace(
            "\\\"x\\\":{}",
            &format!("\\\"x\\\":{{\\\"pad\\\":\\\"{pad}\\\"}}"),
        )
        .replace("\\\"x\\\":[", &format!("\\\"x\\\":[\\\"{pad}\\\","))
        .replace("\\\"x\\\" : [ ]", &format!("\\\"x\\\" : [ \\\"{pad}\\\" ]"))
        .replace(
            "\\\"last\\\":{",
            &format!("\\\"last\\\":{{\\\"pad\\\":\\\"{pad}\\\","),
        );
    assert_eq!(program.matches(&pad).count(), 47, "each text padded once");
    let out: Vec<String> = printed(&program).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "same",
            "same",
            "same",
            "one refuses",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "same",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "same",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "both refuse",
            "same",
            "both refuse"
        ]
    );
}
