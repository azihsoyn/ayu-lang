//! `split` by one byte counts the separators sixteen bytes an instruction,
//! allocates the array once and cuts the parts in one go (SPEC §4): for
//! every length and separators at any places, it gives the parts that going
//! through the bytes one by one gives.
mod common;

const SRC: &str = r#"
fn text(b: Bytes) -> String = b.raw_string()

fn draw(state: Int) -> Int = (state * 1103515245 + 12345) % 2147483648

// `n` bytes, about one in `rare` of them a comma.
fn bytes(seed: Int, n: Int, rare: Int) -> Bytes {
  var state = seed
  var b = Bytes.new()
  var k = 0
  while k < n {
    state = draw(state)
    let c = (state / 256) % 64
    b = b.push(if c % rare == 0 { 44 } else { 48 + c })
    k = k + 1
  }
  b
}

// The parts, a byte at a time.
fn parts(b: Bytes) -> Array[String] {
  var out: Array[String] = []
  var part = Bytes.new()
  for c in b {
    if c == 44 {
      out = out.push(text(part))
      part = Bytes.new()
    } else {
      part = part.push(c)
    }
  }
  out.push(text(part))
}

fn wrong(b: Bytes) -> Int {
  let want = parts(b)
  let s = text(b)
  let got = s.split(",")
  var bad = if got.len() == want.len() { 0 } else { 1 }
  var i = 0
  while i < got.len() && i < want.len() {
    if got.at(i) != want.at(i) { bad = bad + 1 }
    i = i + 1
  }
  // The text is as it was, and joins back to itself.
  if got.join(",") != s || s.len() != b.len() { bad = bad + 1 }
  bad
}

// Texts of `n` bytes: with no comma, all commas, one at each place, and
// commas here and there, often and seldom.
pub fn of_length(seed: Int, n: Int) -> Int {
  let plain = bytes(seed, n, 1000)
  var bad = wrong(plain) + wrong(Bytes.filled(n, 44))
  var i = 0
  while i < n {
    bad = bad + wrong(plain.set(i, 44))
    if i + 1 < n { bad = bad + wrong(plain.set(i, 44).set(i + 1, 44)) }
    bad = bad + wrong(plain.set(i, 44).set(n - 1 - i, 44))
    i = i + 1
  }
  bad + wrong(bytes(seed + 1, n, 2)) + wrong(bytes(seed + 2, n, 5)) + wrong(bytes(seed + 3, n, 17))
}

// Characters of two to four bytes between the commas, and separators of
// other lengths, which go the old way.
pub fn others() -> Int {
  let t = "é,日本語,,🎣x,"
  let p = t.split(",")
  var bad = 0
  if p.len() != 5 || p.at(0) != "é" || p.at(1) != "日本語" || p.at(2) != "" || p.at(3) != "🎣x" || p.at(4) != "" { bad = bad + 1 }
  if "a::b:c".split("::").join("|") != "a|b:c" { bad = bad + 1 }
  if "abc".split("").len() != 1 { bad = bad + 1 }
  if "日本語".split("本").join("|") != "日|語" { bad = bad + 1 }
  if "a b  c".split(" ").len() != 4 { bad = bad + 1 }
  bad
}

// New arrays of new strings made and dropped `n` times, the text kept.
pub fn again(n: Int) -> Int {
  var total = 0
  var k = 0
  while k < n {
    let line = "/repos/owner/" + k.to_string() + "/issues/7/comments"
    let cut = line.split("/")
    total = total + cut.len() + cut.at(3).len() + line.len()
    k = k + 1
  }
  total
}
"#;

fn module(trace: bool) -> Vec<u8> {
    let typed = ayu::check_with_prelude_fns(SRC, ayu::Mode::Build, &["text"])
        .unwrap_or_else(|e| panic!("compile error: {e}"));
    let wasm = ayu::generate_with(
        &typed,
        ayu::codegen::Options {
            trace,
            ..Default::default()
        },
    );
    wasmparser::validate(&wasm).expect("generated module must validate");
    wasm
}

fn call(wasm: &[u8], name: &str, args: &[i64]) -> i64 {
    ayu::runtime::run(wasm, name, args, false)
        .unwrap_or_else(|e| panic!("{e:#}"))
        .0
        .expect("a result")
}

#[test]
fn the_parts_are_those_between_the_separators() {
    for trace in [true, false] {
        let wasm = module(trace);
        for n in (0..=36).chain([47, 48, 49, 64, 65, 100]) {
            assert_eq!(call(&wasm, "of_length", &[n + 3, n]), 0, "{n} bytes");
        }
        assert_eq!(call(&wasm, "others", &[]), 0);
    }
}

#[test]
fn splitting_keeps_no_memory() {
    let wasm = module(false);
    let (small, pages_small) = common::run_and_measure(&wasm, "again", 20);
    let (large, pages_large) = common::run_and_measure(&wasm, "again", 20000);
    assert!(small != large);
    assert_eq!(pages_small, pages_large, "memory grew with the rounds");
}

/// The instructions of the function named `func`.
fn body_of<'a>(w: &'a [u8], func: &str) -> Vec<wasmparser::Operator<'a>> {
    use wasmparser::{Name, NameSectionReader, Parser, Payload};
    let mut names = std::collections::HashMap::new();
    let mut bodies = Vec::new();
    let mut imported = 0;
    for payload in Parser::new(0).parse_all(w) {
        match payload.unwrap() {
            Payload::ImportSection(r) => {
                imported = r
                    .into_imports()
                    .filter(|i| matches!(i.as_ref().unwrap().ty, wasmparser::TypeRef::Func(_)))
                    .count() as u32;
            }
            Payload::CodeSectionEntry(body) => {
                let ops = body.get_operators_reader().unwrap();
                bodies.push(ops.into_iter().map(|o| o.unwrap()).collect::<Vec<_>>());
            }
            Payload::CustomSection(c) if c.name() == "name" => {
                let r = NameSectionReader::new(wasmparser::BinaryReader::new(
                    c.data(),
                    c.data_offset(),
                ));
                for n in r {
                    if let Name::Function(map) = n.unwrap() {
                        for naming in map {
                            let naming = naming.unwrap();
                            names.insert(naming.name.to_string(), naming.index);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    bodies.swap_remove((names[func] - imported) as usize)
}

/// A part of up to 64 bytes (a part of a path, a field of CSV) is copied by
/// the module's own code, as `+` and `substring` do: `memory.copy` is a call
/// into the engine, which costs more than so few bytes. So every
/// `memory.copy` of `split` is in the `else` of a length of 64 or less.
#[test]
fn a_short_part_is_copied_without_memory_copy() {
    use wasmparser::Operator;
    let wasm = module(false);
    let ops = body_of(&wasm, "ayu.str_split");
    let mut copies = 0;
    for (at, op) in ops.iter().enumerate() {
        if !matches!(op, Operator::MemoryCopy { .. }) {
            continue;
        }
        copies += 1;
        let opened = ops[..at]
            .iter()
            .rposition(|o| matches!(o, Operator::If { .. }))
            .expect("an if before the copy");
        assert!(
            matches!(
                &ops[opened - 2..opened],
                [Operator::I32Const { value: 64 }, Operator::I32LeU]
            ),
            "a memory.copy not behind the length of 64: {:?}",
            &ops[opened.saturating_sub(4)..=opened]
        );
        // Past the `else` of that `if`, and before its `end`.
        let mut depth = 0;
        let mut otherwise = false;
        for op in &ops[opened + 1..at] {
            match op {
                Operator::Block { .. } | Operator::Loop { .. } => depth += 1,
                Operator::End => depth -= 1,
                Operator::Else if depth == 0 => otherwise = true,
                _ => {}
            }
            assert!(depth >= 0, "the if ends before the memory.copy");
        }
        assert!(otherwise, "a memory.copy for a length of 64 or less");
    }
    assert!(copies > 0, "split copies its parts");
}
