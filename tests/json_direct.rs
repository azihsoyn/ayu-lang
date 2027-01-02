//! A direct reader can abandon several open containers at once. Exercise
//! both full and partial objects, including a name without its value.
use greent_wasmtime::wasmtime::{Engine, Instance, Module, Store};

#[test]
fn partial_trees_do_not_survive_an_error_or_a_fallback() {
    let src = r#"
import "std/json"

fn check_tree(text: String) -> Int {
  match json.parse(text) {
    Ok(json.Array(xs)) => if xs.len() == 741 { 1 } else { -1 }
    Ok(_) => -1
    Err(_) => 0
  }
}

pub fn main() -> Int {
  let prefix = "[" + "{\"a\":1,\"b\":true,\"c\":\"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\",\"d\":null},".repeat(740)
  let nested = prefix + "{\"outer\":[{\"x\":false},[],{},-3.25,9007199254740993],\"key\":"
  let good = check_tree(nested + "\"a\\nb\"}]")
  let escaped = check_tree(nested + "{\"\\u0061\":null}}]")
  let bad = check_tree(nested) + check_tree(nested + "0,\"outer\":null}]") + check_tree(nested + "\"\\x\"}]")
  good + escaped - 10 * bad
}
"#;
    let program = ayu::check_with_before(src, ayu::Mode::Build, |p| {
        ayu::std_proofs::apply(p);
        ayu::small_structs::split(p);
    })
    .unwrap();
    let bytes = ayu::generate_with(
        &program,
        ayu::codegen::Options {
            trace: false,
            expand: true,
            ..Default::default()
        },
    );
    assert!(
        bytes
            .windows(b"ayu.json_tree".len())
            .any(|x| x == b"ayu.json_tree")
    );
    let engine = Engine::default();
    let module = Module::new(&engine, bytes).unwrap();
    let mut store = Store::new(&engine, ());
    let instance = Instance::new(&mut store, &module, &[]).unwrap();
    let main = instance
        .get_typed_func::<(), i64>(&mut store, "main")
        .unwrap();
    let memory = instance.get_memory(&mut store, "memory").unwrap();
    for _ in 0..5 {
        assert_eq!(main.call(&mut store, ()).unwrap(), 2);
    }
    let pages = memory.size(&store);
    for _ in 0..25 {
        assert_eq!(main.call(&mut store, ()).unwrap(), 2);
    }
    assert!(memory.size(&store) <= pages + 2);
}

/// What `main` of `src` returns, built with the direct reader (`direct`)
/// or with a mark for each line, as `ayu run --profile` builds it, which
/// has only the tape reader.
fn answer(src: &str, direct: bool) -> i64 {
    let program = ayu::check_with_before(src, ayu::Mode::Build, |p| {
        ayu::std_proofs::apply(p);
        ayu::small_structs::split(p);
    })
    .unwrap();
    let bytes = ayu::generate_with(
        &program,
        ayu::codegen::Options {
            trace: false,
            lines: !direct,
            expand: true,
            ..Default::default()
        },
    );
    let has = bytes
        .windows(b"ayu.json_tree".len())
        .any(|x| x == b"ayu.json_tree");
    assert_eq!(has, direct);
    let engine = Engine::default();
    let module = Module::new(&engine, bytes).unwrap();
    let mut store = Store::new(&engine, ());
    let instance = Instance::new(&mut store, &module, &[]).unwrap();
    let main = instance
        .get_typed_func::<(), i64>(&mut store, "main")
        .unwrap();
    main.call(&mut store, ()).unwrap()
}

/// What `main` of `src` returns built as `ayu build` builds it: traced,
/// each span made by a function of its own. The direct reader is in it.
fn traced(src: &str) -> i64 {
    let program = ayu::check_with_before(src, ayu::Mode::Build, |p| {
        ayu::std_proofs::apply(p);
        ayu::small_structs::split(p);
    })
    .unwrap();
    let bytes = ayu::generate_with(
        &program,
        ayu::codegen::Options {
            trace: true,
            expand: true,
            ..Default::default()
        },
    );
    assert!(
        bytes
            .windows(b"ayu.json_tree".len())
            .any(|x| x == b"ayu.json_tree"),
        "no direct reader in a traced build"
    );
    let runner = ayu::runtime::Runner::new(&bytes).unwrap();
    let mut last = 0;
    for _ in 0..3 {
        last = runner
            .call("main", &[], ayu::runtime::RunOptions::default())
            .unwrap()
            .0
            .unwrap();
    }
    last
}

/// A name written with escapes is the name it stands for. A reader that
/// compares names as they are written takes `"a"` and `"\u0061"` for two
/// fields, and the program then reads one where another reader (a proxy,
/// a validator) read the other: the way two parsers of one message are
/// made to disagree. The direct reader decodes such a name where it is and
/// looks for it among its object's names, and for every name after it; it
/// must answer as the tape reader does, text by text: which are JSON, and
/// which names the last object has.
#[test]
fn a_name_with_escapes_is_the_name_it_stands_for() {
    let src = r#"
import "std/json"

fn sum(text: String) -> Int {
  var h = 7
  for b in text.to_bytes() {
    h = (h * 31 + b) % 1000003
  }
  h
}

// 1 and a sum over the last item's names and how many they are, or 0
// where the text is not JSON. (Written so that the program keeps the
// layout of fields the direct reader needs: no `json.write` here.)
fn seen(text: String) -> (Int, Int) = match json.parse(text) {
  Ok(json.Array(xs)) => match xs[xs.len() - 1] {
    json.Object(fs) => {
      var h = fs.len()
      var i = 0
      while i < fs.len() {
        h = (h * 131 + sum(fs[i].0)) % 1000003
        i += 1
      }
      (1, h)
    }
    _ => (1, 3)
  }
  Ok(_) => (1, 5)
  Err(_) => (0, 7)
}

fn wide(first: String, last: String) -> String {
  var o = "{" + first
  var i = 0
  while i < 300 {
    o = o + ",\"k${i}\":${i}"
    i += 1
  }
  o + last + "}"
}

pub fn main() -> Int {
  let prefix = "[" + "{\"a\":1,\"b\":true,\"c\":\"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\",\"d\":null},".repeat(740)
  let tails = [
    "{\"\\u0061\":1,\"b\":2}",
    "{\"a\":1,\"\\u0061\":2}",
    "{\"\\u0061\":1,\"a\":2}",
    "{\"\\u0061\":1,\"\\u0061\":2}",
    "{\"a\\n\":1,\"a\\\\n\":2,\"a\\/\":3,\"a/\":4}",
    "{\"a\\/\":3,\"b\":0,\"a/\":4}",
    "{\"\\u00e9\":1,\"é\":2}",
    "{\"é\":1,\"x\":[{\"\\u00e9\":2}],\"\\u00E9\":3}",
    "{\"\\ud83d\\ude00\":1,\"x\":{\"\\u0062\":[1,{\"\\/\":null,\"\\\"\":\"\\t\"}]},\"y\":{}}",
    "{\"\\ud83d\":1}",
    "{\"\\x\":1}",
    "{\"\\u0000\":1,\"\":2}",
    wide("\"\\u006b0\":true", ""),
    wide("\"\\u0071\":true", ""),
    wide("\"z\":true", ",\"\\u007a\":1"),
    wide("\"z\":true", ",\"\\u007a9\":1"),
  ]
  var oks = 0
  var h = 0
  for tail in tails {
    let (ok, written) = seen(prefix + tail + "]")
    oks = oks * 2 + ok
    h = (h * 131 + written) % 1000003
  }
  oks * 1000003 + h
}
"#;
    let tape = answer(src, false);
    let direct = answer(src, true);
    assert_eq!(direct, tape, "the two readers answer differently");
    // Which of the sixteen are JSON, first to last.
    assert_eq!(
        tape / 1000003,
        0b1000_0000_1001_0101,
        "{:b}",
        tape / 1000003
    );
}

/// A program that writes what it read (`json.write`), or compares two
/// values, uses an object's fields in ways that keep each in a cell of its
/// own. The direct reader builds those cells too: the same tree as the
/// tape reader's, text by text, and nothing of it left behind in memory.
#[test]
fn a_program_that_writes_the_tree_gets_it_from_the_direct_reader_too() {
    let src = r#"
import "std/json"

fn sum(text: String) -> Int {
  var h = 7
  for b in text.to_bytes() {
    h = (h * 31 + b) % 1000003
  }
  h
}

fn seen(text: String) -> Int = match json.parse(text) {
  Ok(v) => match json.parse(json.write(v)) {
    Ok(again) => if again == v { sum(json.write(v)) } else { -1 }
    Err(_) => -2
  }
  Err(_) => 3
}

pub fn main() -> Int {
  let prefix = "[" + "{\"a\":1,\"b\":true,\"c\":\"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\",\"d\":null},".repeat(740)
  let tails = [
    "{}",
    "{\"only\":[]}",
    "{\"\\u0061\":1,\"b\":{\"c\":[{},{\"d\":-2.5e3,\"e\":\"\\n\"}],\"f\":null}}",
    "{\"a\":1,\"a\":2}",
    "{\"a\":{\"b\":{\"c\":1,\"d\":",
    "[[],[{}],{\"x\":[1,2,3],\"y\":\"z\"}]",
  ]
  var h = 0
  for tail in tails {
    h = (h * 131 + seen(prefix + tail + "]")) % 1000003
  }
  h
}
"#;
    let tape = answer(src, false);
    assert_eq!(
        answer(src, true),
        tape,
        "the two readers answer differently"
    );
    assert_eq!(traced(src), tape, "a traced build answers differently");
    let program = ayu::check_with_before(src, ayu::Mode::Build, |p| {
        ayu::std_proofs::apply(p);
        ayu::small_structs::split(p);
    })
    .unwrap();
    let bytes = ayu::generate_with(
        &program,
        ayu::codegen::Options {
            trace: false,
            expand: true,
            ..Default::default()
        },
    );
    let engine = Engine::default();
    let module = Module::new(&engine, bytes).unwrap();
    let mut store = Store::new(&engine, ());
    let instance = Instance::new(&mut store, &module, &[]).unwrap();
    let main = instance
        .get_typed_func::<(), i64>(&mut store, "main")
        .unwrap();
    let memory = instance.get_memory(&mut store, "memory").unwrap();
    for _ in 0..5 {
        assert_eq!(main.call(&mut store, ()).unwrap(), tape);
    }
    let pages = memory.size(&store);
    for _ in 0..25 {
        assert_eq!(main.call(&mut store, ()).unwrap(), tape);
    }
    assert!(memory.size(&store) <= pages + 2);
}

/// Tasks that each read a text get the same trees as one alone, in a
/// module whose counts are atomic and whose memory is shared.
#[test]
fn tasks_get_their_trees_from_the_direct_reader() {
    let src = r#"
import "std/json"

fn sum(text: String) -> Int {
  var h = 7
  for b in text.to_bytes() {
    h = (h * 31 + b) % 1000003
  }
  h
}

fn seen(tail: String) -> Int {
  let prefix = "[" + "{\"a\":1,\"b\":true,\"c\":\"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\",\"d\":null},".repeat(740)
  match json.parse(prefix + tail + "]") {
    Ok(v) => sum(json.write(v))
    Err(_) => 3
  }
}

pub fn main() -> Int with Spawn {
  let tails = [
    "{}",
    "{\"\\u0061\":1,\"b\":{\"c\":[{},{\"d\":-2.5e3,\"e\":\"\\n\"}],\"f\":null}}",
    "{\"a\":1,\"a\":2}",
    "{\"a\":{\"b\":{\"c\":1,\"d\":",
    "[[],[{}],{\"x\":[1,2,3],\"y\":\"z\"}]",
  ]
  var tasks = []
  for round in 0..4 {
    for tail in tails {
      tasks = tasks.push(spawn seen(tail))
    }
  }
  var h = 0
  for t in tasks {
    h = match t.join() {
      Ok(n) => (h * 131 + n) % 1000003
      Err(_) => -1
    }
  }
  h
}
"#;
    let run = |direct: bool| {
        let program = ayu::check_with_before(src, ayu::Mode::Build, |p| {
            ayu::std_proofs::apply(p);
            ayu::small_structs::split(p);
        })
        .unwrap();
        let bytes = ayu::generate_with(
            &program,
            ayu::codegen::Options {
                trace: false,
                lines: !direct,
                ..Default::default()
            },
        );
        let has = bytes
            .windows(b"ayu.json_tree".len())
            .any(|x| x == b"ayu.json_tree");
        assert_eq!(has, direct);
        let runner = ayu::runtime::Runner::new(&bytes).unwrap();
        let mut last = 0;
        for _ in 0..3 {
            last = runner
                .call("main", &[], ayu::runtime::RunOptions::default())
                .unwrap()
                .0
                .unwrap();
        }
        last
    };
    let tape = run(false);
    assert!(tape > 0, "{tape}");
    assert_eq!(run(true), tape, "the two readers answer differently");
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

/// Each text of JSONTestSuite (`tests/json_test_suite/`, see
/// `tests/json_test_suite.rs` for its source and license) that is UTF-8, as
/// the first item and as the last of a text long enough for the direct
/// reader: it takes and refuses the same texts as the tape reader, and
/// builds the same values (written out again, they are the same bytes).
#[test]
fn the_direct_reader_reads_json_test_suite_as_the_tape_reader_does() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/json_test_suite");
    let mut files = std::collections::BTreeMap::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        if name.ends_with(".json")
            && let Ok(text) = String::from_utf8(std::fs::read(&path).unwrap())
        {
            files.insert(name, text);
        }
    }
    assert!(files.len() > 250, "{} files", files.len());
    let cases: Vec<String> = files
        .iter()
        .map(|(name, text)| format!("    (\"{name}\", \"{}\"),\n", base64(text.as_bytes())))
        .collect();
    let src = format!(
        r#"
import "std/base64"
import "std/json"

fn cases() -> Array[(String, String)] = [
{}]

fn sum(text: String) -> Int {{
  var h = 7
  for b in text.to_bytes() {{
    h = (h * 31 + b) % 1000003
  }}
  h
}}

fn seen(text: String) -> String = match json.parse(text) {{
  Ok(v) => "read ${{sum(json.write(v))}}"
  Err(_) => "refused"
}}

pub fn main() with Stdio {{
  let filler = "{{\"a\":1,\"b\":true,\"c\":\"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\",\"d\":null}},".repeat(740)
  for c in cases() {{
    let text = match base64.decode(c.1) {{
      Ok(b) => b.decode_utf8().unwrap_or("?")
      Err(_) => "?"
    }}
    print("${{c.0}} last: ${{seen("[" + filler + text + "]")}}")
    print("${{c.0}} first: ${{seen("[" + text + "," + filler + "0]")}}")
  }}
}}
"#,
        cases.concat()
    );
    let lines = |direct: bool| -> Vec<String> {
        let program = ayu::check_with_before(&src, ayu::Mode::Build, |p| {
            ayu::std_proofs::apply(p);
            ayu::small_structs::split(p);
        })
        .unwrap();
        let bytes = ayu::generate_with(
            &program,
            ayu::codegen::Options {
                trace: false,
                lines: !direct,
                ..Default::default()
            },
        );
        let has = bytes
            .windows(b"ayu.json_tree".len())
            .any(|x| x == b"ayu.json_tree");
        assert_eq!(has, direct);
        ayu::runtime::run(&bytes, "main", &[], false)
            .unwrap()
            .1
            .output
            .iter()
            .map(|v| v.to_string())
            .collect()
    };
    let tape = lines(false);
    let direct = lines(true);
    assert_eq!(tape.len(), 2 * files.len());
    assert!(tape.iter().filter(|l| l.contains(" read ")).count() > 150);
    let differ: Vec<String> = tape
        .iter()
        .zip(&direct)
        .filter(|(a, b)| a != b)
        .map(|(a, b)| format!("tape {a}\ndirect {b}"))
        .collect();
    assert!(differ.is_empty(), "{}", differ.join("\n"));
}
