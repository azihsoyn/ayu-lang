//! `json.index` reads what `json.parse` reads and refuses what it refuses,
//! with the same error, and a `Doc` read at its places gives the tree that
//! `parse` makes. The index and large string parser share two passes (64 bytes at
//! a time, as simdjson finds a text's structure, then a tape), so each test
//! is named for a way such parsers have been wrong elsewhere.

mod common;
use common::*;
use std::path::Path;

/// What the programs below share: `same(text)` prints a line where `index`
/// and `parse` disagree on `text`, and nothing where they agree.
const SAME: &str = r#"

// The tree a `Doc` gives when it is gone through at its places.
fn walk(d: json.Doc, p: Int) -> json.Value {
  if d.is_array(p) || d.is_object(p) {
    var xs: Array[json.Value] = []
    var fs: Array[(String, json.Value)] = []
    var e = d.first(p)
    while e >= 0 {
      match d.name(e) {
        Some(name) => fs = fs.push((name, walk(d, e)))
        None => xs = xs.push(walk(d, e))
      }
      e = d.next(e)
    }
    return if d.is_array(p) { json.Array(xs) } else { json.Object(fs) }
  }
  // A Float as `as_float` reads it, which may not go by `to_value`.
  let v = d.to_value(p)
  match v {
    json.Float(_) => match d.as_float(p) {
      Some(x) => json.Float(x)
      None => json.Null
    }
    _ => v
  }
}

// The same by a `Node`, which is the `Doc` and a place.
fn walk_node(v: json.Node) -> json.Value {
  if v.is_array() || v.is_object() {
    var xs: Array[json.Value] = []
    var fs: Array[(String, json.Value)] = []
    var e = v.first()
    while e.exists() {
      match e.name() {
        Some(name) => fs = fs.push((name, walk_node(e)))
        None => xs = xs.push(walk_node(e))
      }
      e = e.next()
    }
    return if v.is_array() { json.Array(xs) } else { json.Object(fs) }
  }
  let whole = v.to_value()
  match whole {
    json.Float(_) => match v.as_float() {
      Some(x) => json.Float(x)
      None => json.Null
    }
    _ => whole
  }
}

fn same_bytes(b: Bytes, what: String) with Stdio {
  let want = match json.parse_bytes(b) {
    Ok(v) => "ok ${json.write(v)} ${json.write(v)} ${json.write(v)} ${json.pretty(v)} ${json.write(v)} ${json.write(v)} ${json.pretty(v)}"
    Err(e) => "err ${e}"
  }
  let got = match json.index_bytes(b) {
    // (`write` and `pretty` of a place write the text from the tape.)
    Ok(d) => "ok ${json.write(walk(d, d.root()))} ${json.write(d.to_value(d.root()))} ${d.write(d.root())} ${d.pretty(d.root())} ${json.write(walk_node(d.node()))} ${d.node().write()} ${d.node().pretty()}"
    Err(e) => "err ${e}"
  }
  if want != got {
    print("${what}: parse ${want.to_bytes().preview(100)} / index ${got.to_bytes().preview(100)}")
  }
  // A `String`, which `index` does not check for UTF-8 again, the same.
  match b.decode_utf8() {
    Some(s) => {
      let text = match json.index(s) {
        Ok(d) => "ok ${json.write(walk(d, d.root()))} ${json.write(d.to_value(d.root()))} ${d.write(d.root())} ${d.pretty(d.root())} ${json.write(walk_node(d.node()))} ${d.node().write()} ${d.node().pretty()}"
        Err(e) => "err ${e}"
      }
      if text != got {
        print("${what}: index_bytes ${got.to_bytes().preview(100)} / index ${text.to_bytes().preview(100)}")
      }
    }
    None => ()
  }
}

fn same(text: String) with Stdio = same_bytes(text.to_bytes(), text.to_bytes().preview(60))
"#;

fn disagreements(main: &str) -> Vec<String> {
    disagreements_with("", main)
}

fn disagreements_with(imports: &str, main: &str) -> Vec<String> {
    let program = format!("import \"std/json\"\n{imports}\n{SAME}\n{main}");
    printed(&program).iter().map(|v| v.to_string()).collect()
}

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

/// Nicolas Seriot's JSONTestSuite (https://github.com/nst/JSONTestSuite, MIT
/// License; the files are in `tests/json_test_suite/`), where parsers have
/// taken a trailing comma, a lone surrogate or a NUL in a string.
#[test]
fn json_test_suite_is_indexed_as_it_is_parsed() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/json_test_suite");
    let mut cases = String::new();
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    names.sort();
    for path in &names {
        let name = path.file_name().unwrap().to_str().unwrap();
        let data = std::fs::read(path).unwrap();
        cases.push_str(&format!("    (\"{name}\", \"{}\"),\n", base64(&data)));
    }
    let main = format!(
        r#"
fn cases() -> Array[(String, String)] = [
{cases}]

pub fn main() with Stdio {{
  for c in cases() {{
    match base64.decode(c.1) {{
      Ok(b) => same_bytes(b, c.0)
      Err(_) => print("${{c.0}}: not base64")
    }}
  }}
}}
"#
    );
    let lines = disagreements_with("import \"std/base64\"", &main);
    assert_eq!(names.len(), 318);
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

/// CVE-2017-12635: CouchDB's two JSON parsers took different fields of an
/// object with one name twice. simdjson's On Demand front end does not look
/// for the same name twice at all. A `Doc` refuses it as `parse` does,
/// spelled the same or with escapes, past the 16 names looked at one by one,
/// with names that fall in one slot of the filters the second pass keeps,
/// and with names alike in all the bytes their hash reads.
#[test]
fn a_name_twice_is_refused_by_index_as_by_parse() {
    let lines = disagreements(
        r#"
fn object(n: Int, again: String) -> String {
  var out = "{"
  var i = 0
  while i < n {
    out = out + "\"k${i}\":${i},"
    i = i + 1
  }
  out + again + "}"
}

pub fn main() with Stdio {
  same("{\"a\":1,\"a\":2}")
  same("{\"a\":1,\"\\u0061\":2}")
  same("{\"\\u0061\":1,\"a\":2}")
  same("{\"a\\nb\":1,\"a\\u000ab\":2}")
  same("{\"a\":{\"a\":1},\"b\":{\"a\":1,\"a\":2}}")
  for n in [1, 15, 16, 17, 127, 128, 129, 300] {
    same(object(n, "\"k0\":0"))
    same(object(n, "\"k${n - 1}\":0"))
    same(object(n, "\"x\":0"))
    same(object(n, "\"k\\u0030\":0"))
  }
  // Names of each length around the 8 bytes the filters' hash reads from
  // each end, twice, alone and after many others.
  for len in [0, 1, 7, 8, 9, 15, 16, 17, 24] {
    let name = "q".repeat(len)
    same("{\"" + name + "\":1,\"" + name + "\":2}")
    same(object(40, "\"" + name + "\":0,\"" + name + "\":1"))
  }
  // Above the small-object threshold, plain and escaped spellings
  // must probe the same slot, even at the word boundaries.
  for n in [0, 1, 7, 8, 9, 15, 16, 17, 24] {
    let pad = "a".repeat(n)
    let plain = "\"" + pad + "é\":1"
    let escaped = "\"" + pad + "\\u00e9\":2"
    same(object(40, plain + "," + escaped))
    same(object(40, escaped + "," + plain))
    same(object(40, escaped + ",\"" + pad + "e\":1"))
  }
  var fields = ""
  for i in 0..300 {
    fields = fields + "\"prefix000${i}suffix000\":0,"
  }
  same("{" + fields + "\"prefix000300suffix000\":1}")
  same("{" + fields + "\"prefix0001\\u0030\\u0030suffix000\":1}")
  // Names alike in their length and their first and last 8 bytes.
  same("{\"abcdefgh1ijklmnop\":1,\"abcdefgh2ijklmnop\":2}")
  same("{\"abcdefgh1ijklmnop\":1,\"abcdefgh1ijklmnop\":2}")
  // A name the second pass's filter flags is looked for among the names
  // before it in its object only: a name twice on either side of an inner
  // object or array, an inner object's names, which are not the outer
  // one's, and objects past the 128 names looked at one by one.
  same("{\"a\":1,\"b\":{\"x\":1,\"y\":2},\"a\":2}")
  same("{\"a\":1,\"b\":[{\"a\":1},{\"c\":2}],\"a\":3}")
  same("{\"x\":{\"a\":1},\"a\":2}")
  same("{\"x\":[{\"a\":1,\"b\":2}],\"a\":2,\"b\":3}")
  same("[{\"a\":1},{\"a\":2},{\"b\":{\"a\":3},\"a\":4}]")
  same("{\"o\":" + object(40, "\"k0\":0") + ",\"p\":" + object(40, "\"x\":0") + "}")
  same("{\"o\":" + object(40, "\"x\":0") + ",\"k1\":1," + "\"k1\":2}")
  for n in [17, 40, 129] {
    let rest = object(n, "\"in\":0")
    same("{\"in\":" + object(n, "\"x\":0") + "," + rest.substring(1, rest.len()))
    same("[" + object(n, "\"x\":0") + "," + object(n, "\"k3\":0") + "]")
  }
}
"#,
    );
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

/// Text that ends inside a string, a number, a name or an escape, at every
/// length around the 64-byte blocks the first pass reads: parsers that read
/// in blocks have read past a text's end, or taken what was there.
#[test]
fn a_text_cut_off_anywhere_is_refused_by_index_as_by_parse() {
    let lines = disagreements(
        r#"
pub fn main() with Stdio {
  let whole = "{\"name\":\"a\\\"b\\u00e9\\ud83d\\ude00c\",\"n\":[1,-2.5e3,true,false,null,{}],\"long\":\"" + "x".repeat(70) + "\",\"last\":12345678901234567890}"
  let b = whole.to_bytes()
  var i = 0
  while i <= b.len() {
    same_bytes(b.subbytes(0, i), "the first ${i} bytes")
    i = i + 1
  }
  var pad = 0
  while pad < 70 {
    same(" ".repeat(pad) + "\"abc")
    same(" ".repeat(pad) + "[1,")
    same(" ".repeat(pad) + "\"\\")
    pad = pad + 1
  }
}
"#,
    );
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

/// Which strings have a backslash is found 64 bytes at a time, with a carry
/// from one block to the next. A string whose escape is missed is read as
/// its raw text, so each case below is placed at every offset around a
/// block's end. The cases are a backslash only in a string's first block,
/// a string that closes on a block's last or first byte, a run of more than
/// 64 backslashes, and strings side by side with and without escapes.
#[test]
fn escapes_are_found_wherever_a_block_ends() {
    let lines = disagreements(
        r#"
pub fn main() with Stdio {
  var pad = 0
  while pad < 140 {
    let sp = " ".repeat(pad)
    same(sp + "[\"a\\nb\"]")
    same(sp + "[\"\\n" + "x".repeat(150) + "\"]")
    same(sp + "[\"" + "x".repeat(pad) + "\\t\",\"plain\",\"\\u0041\"]")
    same(sp + "[\"" + "\\\\".repeat(70) + "\"]")
    same(sp + "[\"" + "\\\\".repeat(33) + "\\\"\",\"y\"]")
    same(sp + "{\"k\\\"\":\"v\",\"k2\":\"w\\/\"}")
    same(sp + "[\"\",\"\\\\\",\"\"]")
    pad = pad + 1
  }
}
"#,
    );
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

/// A run of plain blocks must not lose the earlier escape, swallow
/// the closing quote, or hide an unescaped control byte in any lane.
#[test]
fn plain_blocks_inside_a_string_preserve_escapes_and_stop_at_controls() {
    let lines = disagreements(
        r#"
pub fn main() with Stdio {
  for offset in 0..64 {
    let prefix = "[\"\\n" + "x".repeat(384 + offset)
    same(prefix + "\",true]")
    same(prefix + "\\\"more\",null]")
    same(prefix + "\n" + "x".repeat(64) + "more\"]")
    same(prefix + "\\u0041" + "y".repeat(64) + "\"]")
    same(prefix)
  }
}
"#,
    );
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

/// A string's escapes are read 16 bytes at a time: an escape, a surrogate
/// pair or a backslash before a backslash that a block cuts in two is the
/// way such readers go wrong, and so is one bad escape among good ones.
#[test]
fn escapes_cut_by_a_block_are_read_as_parse_reads_them() {
    let lines = disagreements(
        r#"
pub fn main() with Stdio {
  let escapes = ["\\n", "\\\\", "\\\"", "\\/", "\\u0041", "\\u00e9", "\\u3042", "\\uFFFF", "\\ud83d\\ude00", "\\u0000", "\\x", "\\ud83d", "\\ude00", "\\ud83dx", "\\ud83d\\u0041", "\\u12G4", "\\u00", "é"]
  var pad = 0
  while pad < 40 {
    let x = "x".repeat(pad)
    for e in escapes {
      same("[\"" + x + e + "\"]")
      same("[\"" + x + e + "y" + "\\t" + x + e + "z".repeat(20) + "\"]")
      same("{\"" + x + e + "\":1}")
    }
    pad = pad + 1
  }
}
"#,
    );
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

/// Control bytes in a string (a tab or a newline, which RFC 8259 does not
/// allow unescaped), text that is not UTF-8 and escapes of lone surrogates,
/// each where a block of the first pass begins and ends.
#[test]
fn bytes_a_string_may_not_hold_are_refused_by_index_as_by_parse() {
    let lines = disagreements(
        r#"
pub fn main() with Stdio {
  var pad = 0
  while pad < 66 {
    let p = "x".repeat(pad)
    same("[\"" + p + "\t\"]")
    same("[\"" + p + "\n\"]")
    same("[\"" + p + "\\ud800\"]")
    same("[\"" + p + "\\udc00\\ud800\"]")
    same("[\"" + p + "\\ud83d\\ude00\"]")
    var bad = ("[\"" + p).to_bytes()
    same_bytes(bad.push(192).push(175).push(34).push(93), "an overlong slash after ${pad}")
    same_bytes(("[\"" + p).to_bytes().push(237).push(160).push(128).push(34).push(93), "a surrogate in UTF-8 after ${pad}")
    same_bytes(("[\"" + p).to_bytes().push(255).push(34).push(93), "0xFF after ${pad}")
    pad = pad + 1
  }
}
"#,
    );
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

/// Parsers that recurse have overflowed their stack on deep nesting
/// (CVE-2020-36518 in jackson-databind, many others). `index` takes 200
/// levels, as `parse` does, and refuses 201 with the same error.
#[test]
fn nesting_past_the_limit_is_refused_by_index_as_by_parse() {
    let lines = disagreements(
        r#"
pub fn main() with Stdio {
  for n in [199, 200, 201, 202, 1000] {
    same("[".repeat(n) + "]".repeat(n))
    same("{\"a\":".repeat(n) + "1" + "}".repeat(n))
    same("[{\"a\":".repeat(n / 2) + "1" + "}]".repeat(n / 2))
  }
}
"#,
    );
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

/// Numbers that parsers have read wrong: past an `Int` (taken as another
/// whole number by wrapping), 19 digits and more, the smallest `Int`, past a
/// `Float`'s range, and the forms RFC 8259 does not allow (`01`, `1.`, `.5`,
/// `+1`, `1e`).
#[test]
fn numbers_are_read_by_index_as_by_parse() {
    let lines = disagreements(
        r#"
pub fn main() with Stdio {
  let numbers = ["0", "-0", "1", "-1", "9223372036854775807", "-9223372036854775808", "9223372036854775808", "-9223372036854775809", "1234567890123456789", "12345678901234567890", "999999999999999999", "1000000000000000000", "1e20", "1E400", "-1e400", "1e-400", "0.1", "2.5e-3", "1.7976931348623157e308", "4.9e-324", "123456789012345678901234567890", "1.0", "1e0", "01", "1.", ".5", "+1", "1e", "1e+", "-", "--1", "0x10", "1_000", "NaN", "Infinity"]
  // Numbers the second pass reads the digits of, near where rounding is
  // hard: halfway cases, the least normal and subnormal Floats, 2^53.
  let hard = ["-0.0", "9.007199254740991", "9.007199254740992", "9.007199254740993", "-0.1234567890123456", "1000.123456789012345", "1234567.12345678E-3", "2.2250738585072011e-308", "2.2250738585072014e-308", "4.9406564584124654e-324", "2.4703282292062327e-324", "2.4703282292062328e-324", "1.7976931348623157e308", "1.7976931348623159e308", "9007199254740993.0", "0.30000000000000004", "123456789012345678e-5", "-65.613616999999977", "1e-999", "0.000000000000000001234", "7.038531e-26", "1448997445238699e-308"]
  for n in hard {
    same(n)
    // Leave room for two full words after the decimal point.
    same(n + "                  ")
    same("[" + n + "," + n + "]")
  }
  for n in numbers {
    same(n)
    same("[" + n + "]")
    same("{\"n\":" + n + "}")
    same("[" + n + "," + n + "]")
  }
  // Every count of digits around the eight the second pass reads at a
  // time and the 18 it reads itself, whole and after a point, with a
  // byte that is not a digit at each place, and at the text's end.
  var digits = 1
  while digits <= 21 {
    let n = "9876543210987654321098".substring(0, digits)
    for t in [n, "-" + n, "1." + n, "1." + n + "e5", n + "x", n + ".", "1." + n + "x", "0." + n, "-0.00" + n + "e-3", n + "e-2", n + ".5E+7", "1." + n + "e999", "1." + n + "e-999"] {
      same(t)
      same("[" + t + "]")
      same("[" + t + "," + t + "]")
    }
    digits = digits + 1
  }
}
"#,
    );
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

/// `Doc.write` of a whole text copies the text where it is byte for byte
/// what would be written, which it finds 64 bytes at a step. So each thing
/// that is written another way than it may be read (an escape `write` does
/// not write, a number with an exponent, a zero at a fraction's end, `-0`, a
/// whole number past `Int`, a space) is put at every place around the ends
/// of two steps, after a string of every length and after an escaped quote
/// that must not end it: the failures of such readers elsewhere are a quote
/// taken for a string's end, and a string's inside taken for its outside.
#[test]
fn a_whole_text_is_copied_only_where_it_is_what_write_writes() {
    let lines = disagreements(
        r#"
pub fn main() with Stdio {
  let atoms = [
    // Written as they are.
    "0", "7", "-7", "123456789012345678", "-9223372036854775808", "1.0", "-0.0", "0.5", "-1.5", "0.00001", "0.212",
    "123456789012345.6", "999999999999999.0", "0.123456789012345", "true", "false", "null", "[]", "{}", "[true,false]",
    "{\"e\":true,\"E\":\"1e5 - 0.50\"}", "\"\"", "\"a b\"", "\"1e5\"", "\"-0\"", "\"1.50\"", "\"E\"", "\"\\\"\"", "\"\\\\\"", "\"\\\\\\\"\"",
    "\"\\n\\r\\t\"", "\"a\\\\\"", "\"\\\\\\\\\"", "\"é鮎\"", "\"x\\\"y\\\" z\"",
    // Written another way.
    "-0", "1e5", "1E5", "1e-5", "1.5e3", "1.50", "10.00", "0.000001", "0.0000012", "1234567890123456.5",
    "12345678901234567890", "1234567890123456789", "9223372036854775807", "123456789012345678901234567890", "0.1234567890123456",
    "0.12345678901234567", "1.0e0", "100000000000000000000.0", "\"\\/\"", "\"\\u0041\"", "\"\\u00e9\"", "\"\\u001f\"", "\"\\u001F\"",
    "\"\\b\"", "\"\\f\"", "\"\\ud83d\\ude00\"", "\"a\\\\\\/\"", " 1", "1 ", "[1, 2]", "{\"a\": 1}", "[\n1]", "[1\t]"
  ]
  var pad = 0
  while pad < 140 {
    // Not a step's whole length each time: the ends of two steps.
    if pad < 6 || (50 < pad && pad < 70) || pad > 112 {
      let filler = "x".repeat(pad)
      for a in atoms {
        same("[\"" + filler + "\"," + a + "]")
        same("[\"" + filler + "\\\"\"," + a + "," + a + "]")
        same("{\"" + filler + "\":" + a + ",\"z\":[" + a + "]}")
      }
    }
    pad = pad + 1
  }
  // Alone, and with the digits of a long whole number over a step's end.
  for a in atoms {
    same(a)
  }
  var digits = 1
  while digits <= 24 {
    let n = "123456789012345678901234".substring(0, digits)
    var before = 40
    while before < 70 {
      same("[\"" + "x".repeat(before) + "\"," + n + ",-" + n + "]")
      before = before + 1
    }
    digits = digits + 1
  }
}
"#,
    );
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

/// And it is a copy: writing a text that is as it would be written makes
/// the one string, where writing it again makes its bytes piece by piece.
#[test]
fn writing_a_text_that_is_as_written_makes_one_string() {
    use ayu::runtime::{BenchOptions, run_benches};
    let wasm = ayu::compile_benches(
        r#"
import "std/json"

fn record(k: Int) -> String =
  "{\"id\":${k},\"level\":\"INFO\",\"ratio\":0.212,\"note\":\"said \\\"hi\\\" é鮎\",\"tags\":[\"a\",\"b\"],\"user\":{\"id\":7,\"ok\":true}}"

bench "as written" {
  let result = json.index("[" + record(1) + "," + record(2) + "," + record(3) + "]")
  measure {
    match result {
      Ok(d) => assert(d.write(d.root()).len() > 300)
      Err(_) => assert(false)
    }
  }
}
"#,
    )
    .unwrap();
    let options = BenchOptions {
        time: std::time::Duration::from_millis(30),
        samples: 3,
        ..BenchOptions::default()
    };
    let results = run_benches(&wasm, None, "", options).unwrap();
    let r = results[0].now.as_ref().expect("measured");
    assert_eq!(r.objects, 1.0, "{r:?}");
}

#[test]
fn doc_lookup_does_not_allocate_for_hits_or_misses() {
    use ayu::runtime::{BenchOptions, run_benches};
    let wasm = ayu::compile_benches(
        r#"
import "std/json"

bench "lookup" {
  let result = json.index("{\"aa\":1,\"ab\":2,\"\\u0061c\":3}")
  measure {
    match result {
      Ok(d) => {
        let p = d.root()
        assert(d.get(p, "ab") >= 0)
        assert(d.get(p, "ac") >= 0)
        assert(d.get(p, "ad") == -1)
      }
      Err(_) => assert(false)
    }
  }
}
"#,
    )
    .unwrap();
    let options = BenchOptions {
        time: std::time::Duration::from_millis(30),
        samples: 3,
        ..BenchOptions::default()
    };
    let results = run_benches(&wasm, None, "", options).unwrap();
    let r = results[0].now.as_ref().expect("measured");
    assert_eq!((r.objects, r.bytes), (0.0, 0.0), "{r:?}");
}

#[test]
fn lookup_compares_plain_and_decoded_names_of_the_same_length() {
    let lines = disagreements(
        r#"
fn check(text: String, key: String, want: Int) with Stdio {
  match json.index_bytes(text.to_bytes()) {
    Ok(d) => {
      let p = d.get(d.root(), key)
      if (want < 0 && p != -1) || (want >= 0 && (d.as_int(p) != Some(want) || d.name(p) != Some(key))) {
        print("wrong field")
      }
    }
    Err(_) => print("unexpected error")
  }
}

pub fn main() with Stdio {
  check("{\"\":0}", "", 0)
  check("{\"魚\":1,\"鮎\":2}", "鮎", 2)
  check("{\"a\":1,\"\\u0062\":2}", "b", 2)
  check("{\"\\u0062\":2,\"a\":1}", "a", 1)
  for n in 0..33 {
    let prefix = "x".repeat(n)
    let text = "{\"" + prefix + "a\":[],\"" + prefix + "b\":2}"
    check(text, prefix + "b", 2)
    check(text, prefix + "c", -1)
  }
}
"#,
    );
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

/// A place is an `Int`, so a program can pass one that no method gave. It
/// reads as some part of the text or as none, never outside it, and going
/// on from it ends.
#[test]
fn a_place_no_method_gave_reads_inside_the_text() {
    let out: Vec<String> = printed(
        r#"
import "std/json"

pub fn main() with Stdio {
  match json.index("{\"a\": [1, \"two\", 3.5, null], \"b\": {\"c\": true}}") {
    Ok(d) => {
      var p = -3
      var ok = true
      while p < 400 {
        let v = d.to_value(p)
        var q = d.first(p)
        var steps = 0
        while q >= 0 && steps < 100 {
          q = d.next(q)
          steps = steps + 1
        }
        ok = ok && steps < 100 && d.text_len(p) < 100
        let _ = (d.name(p), d.as_int(p), d.as_float(p), d.as_string(p), d.get(p, "a"), json.write(v))
        // The text written from the tape is that of the value, there too.
        ok = ok && d.write(p) == json.write(v) && d.pretty(p) == json.pretty(v)
        p = p + 1
      }
      for big in [1.shift_left(40), 1.shift_left(62), 0 - 1.shift_left(62)] {
        ok = ok && d.write(big) == json.write(d.to_value(big)) && d.pretty(big) == json.pretty(d.to_value(big))
        var q = big
        var steps = 0
        while q >= 0 && steps < 100 {
          q = d.next(q)
          steps = steps + 1
        }
        ok = ok && steps < 100
      }
      print("${ok}")
    }
    Err(e) => print("${e}")
  }
}
"#,
    )
    .iter()
    .map(|v| v.to_string())
    .collect();
    assert_eq!(out, ["true"]);
}

/// `json_doc` became stable (SPEC §13.9): a file calls `json.index` without
/// turning anything on, and one that still names the feature compiles.
#[test]
fn a_file_calls_index_without_turning_a_feature_on() {
    let body = "import \"std/json\"\n\npub fn main() -> Int = match json.index_bytes(\"1\".to_bytes()) {\n  Ok(d) => d.root()\n  Err(_) => 0\n}\n";
    if let Err(e) = ayu::check(body) {
        panic!("refused without the feature: {e}")
    }
    let named = format!("@experimental(json_doc)\n{body}");
    if let Err(e) = ayu::check(&named) {
        panic!("refused with the feature named: {e}")
    }
}

#[test]
fn doc_compares_text_without_allocating() {
    use ayu::runtime::{BenchOptions, run_benches};
    let wasm = ayu::compile_benches(
        r#"
import "std/json"

bench "compare" {
  let result = json.index("{\"field\":\"value\",\"\\u0061\":\"\\u00e9\",\"\":\"\",\"n\":0}")
  measure {
    match result {
      Ok(d) => {
        let p = d.first(d.root())
        assert(d.name_is(p, "field") && d.string_is(p, "value"))
        assert(!d.name_is(p, "fielt") && !d.string_is(p, "valuf"))
        assert(!d.name_is(p, "fiel") && !d.string_is(p, "valu"))
        let q = d.next(p)
        assert(d.name_is(q, "a") && d.string_is(q, "é"))
        assert(!d.name_is(q, "b") && !d.string_is(q, "è"))
        let r = d.next(q)
        assert(d.name_is(r, "") && d.string_is(r, ""))
        assert(d.text_len(p) == 5 && d.text_len(q) == 2 && d.text_len(r) == 0)
        let number = d.next(r)
        assert(d.name_is(number, "n") && d.text_len(number) == 0)
        assert(d.next(number) == -1 && d.text_len(-1) == 0)
        match d.name(r) { Some(s) => assert(s == ""), None => assert(false) }
        match d.as_string(r) { Some(s) => assert(s == ""), None => assert(false) }
        assert(!d.string_is(d.next(r), "") && !d.name_is(d.root(), ""))
        assert(!d.name_is(-1, "") && !d.string_is(-1, ""))
      }
      Err(_) => assert(false)
    }
  }
}
"#,
    )
    .unwrap();
    let options = BenchOptions {
        time: std::time::Duration::from_millis(30),
        samples: 3,
        ..BenchOptions::default()
    };
    let results = run_benches(&wasm, None, "", options).unwrap();
    let r = results[0].now.as_ref().expect("measured");
    assert_eq!((r.objects, r.bytes), (0.0, 0.0), "{r:?}");
}

#[test]
fn two_slot_fields_leave_the_next_name_at_the_right_place() {
    let lines = disagreements(
        r#"
pub fn main() with Stdio {
  let fields = ["\"\" : \"\"", "\"a\" : -1", "\"\\u0062\" : \"line\\n\"", "\"日本語\" : \"語\"", "\"n\" : 9223372036854775807"]
  for field in fields {
    for next in ["null", "true", "false", "1.25", "[1,2]", "{\"k\":3}"] {
      same("{" + field + ",\"next\":" + next + ",\"last\":42}")
    }
  }
}
"#,
    );
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

#[test]
fn large_string_parse_matches_recursive_byte_reader() {
    let lines = disagreements(
        r#"
fn check_large(s: String) with Stdio {
  let expected = match json.parse_bytes(s.to_bytes()) {
    Ok(v) => json.write(v)
    Err(e) => "error ${e}"
  }
  let actual = match json.parse(s) {
    Ok(v) => json.write(v)
    Err(e) => "error ${e}"
  }
  if actual != expected { print("parse differs at ${s.len()}") }
}

pub fn main() with Stdio {
  for item in ["123456789.12", "\"\"", "{\"key\":true}"] {
    let prefix = "[" + (item + ",").repeat(11000)
    for tail in ["null]", "]"] {
      let large = prefix + tail
      check_large(large)
    }
  }
  // Mix plain, empty and escaped field values in the packed reader.
  let mixed = "{\"plain\":\"abcdefghijklmnopqrstuvwxyz\",\"empty\":\"\",\"escaped\":\"a\\nb\"},"
  check_large("[" + mixed.repeat(1024) + "{\"last\":\"done\"}]")
  // The sparse sample has seven colons and eight object openings.
  // The dense one has over 64 quotes. Check errors in the tail too.
  let sparse = ("{\"a\":0}" + " ".repeat(60) + ",").repeat(513)
  let dense = "{\"a\":\"abcdefghijklmno\",\"b\":\"abcdefghijklmno\"},".repeat(2500)
  for items in [sparse, dense] {
    for tail in ["null]", "{\"a\":0,\"\\u0061\":1}]", "1e+]"] {
      check_large("[" + items + tail)
    }
  }
  // A field in each sampled region, including across the size threshold.
  for size in [32767, 32768, 32769] {
    let start = "[" + "{\"name\":\"abcdefghijklmnopqrstuvwxyzabcdefghij\"},".repeat(660)
    for end in ["null]", "{\"a\":0,\"a\":1}]", "1.0,]"] {
      check_large(start + " ".repeat(size - start.len() - end.len()) + end)
    }
  }
  for suffix in ["-0.0", "0.00000000000000001", "900719925474099.3", "99999999999999999.9", "999999999999999999.9", "-2.3e5", "[1,]", "{\"a\":0,\"a\":1}", "[1.0,2.5,3e-2]"] {
    for size in [32767, 32768, 32769] {
      let s = " ".repeat(size - suffix.len()) + suffix
      check_large(s)
      same(s)
    }
  }
}
"#,
    );
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

/// Blocks with no places are skipped. An escaped string can start and
/// finish in different nonempty blocks, followed by a long run of closers.
#[test]
fn masks_cross_empty_blocks_and_end_only_after_the_root() {
    let lines = disagreements(
        r#"
pub fn main() with Stdio {
  for n in [1, 31, 63, 64, 65, 127, 128, 129, 2048] {
    let field = "{\"key\\u0030" + "a".repeat(n) + "\":\"value\\n" + "x".repeat(n) + "\"}"
    let root = "[".repeat(100) + field + "]".repeat(100)
    same(root)
    same(root + " ".repeat(n) + "true")
    same("[" + "0,".repeat(n) + field + "]")
    same("[" + " ".repeat(n))
    same("{\"x\":" + " ".repeat(n))
    same("{\"x\":\"" + "x".repeat(n))
  }
}
"#,
    );
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

#[test]
fn selfhost_reads_masks_and_preserves_escape_flags() {
    let src = r#"
import "std/json"

pub fn check_mask(n: Int) -> Int {
  let prefix = "[" + "0,".repeat(n)
  let tail = "a".repeat(n)
  let text = prefix + "{\"\\u006b\":\"\\u0062" + tail + "\"}]"
  match json.index(text) {
    Ok(d) => if json.write(d.to_value(d.root())) == prefix + "{\"k\":\"b" + tail + "\"}]" { 1 } else { 0 }
    Err(_) => -1
  }
}
"#;
    let module = by_selfhost("json-masks", src);
    assert_eq!(run_and_measure(&module, "check_mask", 2048).0, 1);
}

/// Listed whole numbers take three slots for two places (comma and
/// number). A truncated array has no closing bracket to borrow from.
#[test]
fn a_tape_of_listed_numbers_and_marked_objects_fits_before_the_stack() {
    let lines = disagreements(
        r#"
pub fn main() with Stdio {
  let n = "1000000000000000000"
  let obj = "{\"\\u0061\":" + n + "}"
  for item in [n, obj, "[[" + n + "]]"] {
    let prefix = "[" + (item + ",").repeat(4096)
    same(prefix + item + "]")
    same(prefix + item)
    same(prefix + "{\"\\u0061\":")
  }
  same("[".repeat(200) + (n + ",").repeat(4096) + n + "]".repeat(200))
}
"#,
    );
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

/// Four times as many keys should not take sixteen times the instructions,
/// even with one escaped key or with names that differ only in the middle.
#[test]
fn indexing_wide_objects_avoids_pairwise_name_checks() {
    for mixed in [true, false] {
        let mut costs = Vec::new();
        for n in [1000, 4000] {
            let mut text = String::from("{");
            for i in 0..n {
                let key = if mixed {
                    format!("k{i}")
                } else {
                    format!("prefix000{i}suffix000")
                };
                text.push_str(&format!(r#""{key}":0,"#));
            }
            text.push_str(if mixed { r#""\u0061":1}"# } else { r#""a":1}"# });
            let wasm = ayu::compile(&format!(
                r#"
import "std/json"

pub fn index_it(_n: Int) -> Int {{
  match json.index({text:?}) {{
    Ok(d) => if d.is_object(d.root()) {{ 1 }} else {{ 0 }}
    Err(_) => -1
  }}
}}
"#
            ))
            .unwrap();
            assert_eq!(
                ayu::runtime::run(&wasm, "index_it", &[0], false).unwrap().0,
                Some(1)
            );
            costs.push(work(&wasm, "index_it", 0));
        }
        assert!(costs[1] < 6 * costs[0], "mixed={mixed}: {costs:?}");
    }
}

#[test]
fn scalar_slots_before_and_after_nested_containers_keep_their_siblings() {
    let lines = disagreements(
        r#"
pub fn main() with Stdio {
  for last in ["null", "true", "false", "0", "-42", "100000000000000000", "1.5", "\"text\"", "[]", "{}"] {
    let fields = "{\"a\":true,\"b\":null,\"c\":false,\"d\":" + last + "}"
    same("[null,true,0," + fields + ",false,[-1,null],\"a\\nb\",1e2," + last + "]")
    same(fields)
  }
}
"#,
    );
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

/// Padding a short run with zeroes must discard every byte after the
/// digits, even if another number starts in the same eight-byte load.
#[test]
fn a_short_integer_does_not_absorb_the_next_token() {
    let lines = disagreements(
        r#"
pub fn main() with Stdio {
  for digits in 1..9 {
    let n = "10987654".substring(0, digits)
    for sign in ["", "-"] {
      for pad in 0..8 {
        let prefix = "[" + " ".repeat(55 + pad) + sign + n
        for tail in [",987654321]", ".25,99999999]", "e-2,77777777]", "x,12345678]", " 76543210]", "]        "] {
          same(prefix + tail)
        }
      }
    }
  }
}
"#,
    );
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

#[test]
fn a_fraction_needs_digits_and_stops_at_the_first_other_byte() {
    let lines = disagreements(
        r#"
pub fn main() with Stdio {
  for digits in 0..19 {
    let n = "7".repeat(digits)
    for tail in ["", "e-2", "E+", "x", ",123456789]", "]        ", "e+3,987654321]"] {
      same("1." + n + tail)
      same("[-0." + n + tail)
    }
  }
}
"#,
    );
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

/// A walk by `Node` costs what the same walk by places costs: as `ayu run`
/// builds it, a `Node` is never in memory, and no reference is counted for
/// one (`src/small_structs.rs`).
#[test]
fn a_walk_by_node_allocates_what_a_walk_by_places_does() {
    let counts = |walk: &str, start: &str| {
        let src = format!(
            r#"import "std/json"

{walk}

pub fn main() with Stdio {{
  var text = "["
  for i in 0..200 {{
    text = text + "{{\"id\": ${{i}}, \"tags\": [\"a\", \"bc\"], \"in\": {{\"x\": null}}}},"
  }}
  text = text + "0]"
  match json.index(text) {{
    Ok(d) => print(count({start}))
    Err(e) => print("${{e}}")
  }}
}}
"#
        );
        let dir = std::env::temp_dir().join(format!(
            "ayu-json-node-{}-{}",
            std::process::id(),
            start.len()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("main.ayu");
        std::fs::write(&file, src).unwrap();
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(["run", "--counts"])
            .arg(&file)
            .env("AYU_NO_CACHE", "1")
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "{said}");
        let line = said
            .lines()
            .find(|l| l.starts_with("counts:"))
            .unwrap_or_default();
        // "counts: N objects allocated, B bytes; R references added"
        let numbers: Vec<String> = line
            .split(|c: char| !c.is_ascii_digit() && c != ',')
            .filter(|w| w.chars().any(|c| c.is_ascii_digit()))
            .map(str::to_string)
            .collect();
        (
            String::from_utf8_lossy(&out.stdout).into_owned(),
            numbers[0].clone(),
            numbers[2].clone(),
        )
    };
    let places = counts(
        r#"fn count(d: json.Doc, p: Int) -> Int {
  if d.is_string(p) {
    return 1 + d.text_len(p)
  }
  var n = 1
  var e = d.first(p)
  while e >= 0 {
    n += d.name_len(e) + count(d, e)
    e = d.next(e)
  }
  n
}"#,
        "d, d.root()",
    );
    let node = counts(
        r#"fn count(v: json.Node) -> Int {
  if v.is_string() {
    return 1 + v.text_len()
  }
  var n = 1
  var e = v.first()
  while e.exists() {
    n += e.name_len() + count(e)
    e = e.next()
  }
  n
}"#,
        "d.node()",
    );
    assert_eq!(places.0, "3802\n");
    assert_eq!(node, places);
}
