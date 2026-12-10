//! `==` and `compare` on strings look at sixteen bytes an instruction, and
//! at eight or four where a string is shorter (SPEC §4): for every length
//! and a difference at every place, they give what the bytes one by one
//! give.
mod common;

const SRC: &str = r#"
fn text(b: Bytes) -> String = b.raw_string()

fn draw(state: Int) -> Int = (state * 1103515245 + 12345) % 2147483648

fn bytes(seed: Int, n: Int) -> Bytes {
  var state = seed
  var b = Bytes.new()
  var k = 0
  while k < n {
    state = draw(state)
    b = b.push((state / 256) % 256)
    k = k + 1
  }
  b
}

// What `compare` is to give: the difference of the first bytes that
// differ, or of the lengths.
fn order(a: Bytes, b: Bytes) -> Int {
  var i = 0
  while i < a.len() && i < b.len() {
    if a.at(i) != b.at(i) { return a.at(i) - b.at(i) }
    i = i + 1
  }
  a.len() - b.len()
}

fn wrong(a: Bytes, b: Bytes) -> Int {
  let want = order(a, b)
  let x = text(a)
  let y = text(b)
  var bad = 0
  if (x == y) != (want == 0) { bad = bad + 1 }
  if (x != y) != (want != 0) { bad = bad + 1 }
  // Of two variables, read where they are; and of two new strings.
  if x.compare(y) != want { bad = bad + 1 }
  if (x + "").compare(y + "") != want { bad = bad + 1 }
  if (x < y) != (want < 0) || (x >= y) != (want >= 0) { bad = bad + 1 }
  bad
}

// Strings of `n` bytes: the same, with each one byte changed (up or down),
// with one a byte longer or shorter, and with a byte past the end that
// differs where the strings do not.
pub fn of_length(seed: Int, n: Int) -> Int {
  let a = bytes(seed, n)
  var bad = wrong(a, bytes(seed, n)) + wrong(a, a)
  var i = 0
  while i < n {
    let c = a.at(i)
    bad = bad + wrong(a, a.set(i, (c + 1) % 256)) + wrong(a.set(i, (c + 255) % 256), a)
    bad = bad + wrong(a, a.set(i, (c + 128) % 256))
    i = i + 1
  }
  bad = bad + wrong(a, a.push(0)) + wrong(a.push(255), a) + wrong(a.push(7), a.push(9))
  if n > 0 {
    bad = bad + wrong(a, a.subbytes(0, n - 1)) + wrong(a.subbytes(1, n), a)
  }
  bad
}

// A string as a `match` and a `Map` see it.
pub fn in_use(seed: Int) -> Int {
  var m: Map[String, Int] = Map.new()
  var k = 0
  while k < 200 {
    m = m.insert("key-" + (k * seed).to_string() + "-of-some-length", k)
    k = k + 1
  }
  var sum = 0
  k = 0
  while k < 200 {
    sum = sum + m.get_or("key-" + (k * seed).to_string() + "-of-some-length", -1000000)
    sum = sum + m.get_or("key-" + (k * seed).to_string() + "-of-some-lengtH", 0)
    k = k + 1
  }
  let word = "content-" + "type"
  sum + match word {
    "content-typ" => 1,
    "content-type" => 2,
    "content-typE" => 3,
    "Content-type" => 4,
    _ => 5,
  }
}

// New strings compared and dropped `n` times.
pub fn again(n: Int) -> Int {
  var total = 0
  var k = 0
  while k < n {
    let a = "a string of more than sixteen bytes, number " + k.to_string()
    let b = "a string of more than sixteen bytes, number " + (k / 2 * 2).to_string()
    total = total + (if a == b { 1 } else { 0 }) + (a + "!").compare(b + "?")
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
fn a_difference_at_any_place_is_found() {
    for trace in [true, false] {
        let wasm = module(trace);
        for n in (0..=40).chain([47, 48, 49, 63, 64, 65, 100, 257]) {
            assert_eq!(call(&wasm, "of_length", &[n + 3, n]), 0, "{n} bytes");
        }
    }
}

#[test]
fn a_map_and_a_match_find_their_strings() {
    let wasm = module(false);
    assert_eq!(call(&wasm, "in_use", &[7]), 199 * 200 / 2 + 2);
}

#[test]
fn comparing_keeps_no_memory() {
    let wasm = module(false);
    let (small, pages_small) = common::run_and_measure(&wasm, "again", 20);
    let (large, pages_large) = common::run_and_measure(&wasm, "again", 20000);
    assert!(small != large);
    assert_eq!(pages_small, pages_large, "memory grew with the rounds");
}
