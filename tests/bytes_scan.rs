//! `Bytes.raw_scan`, the prelude's way past a run of plain bytes, looks at 16
//! bytes at a time (SPEC §9): it finds what a loop over single bytes finds,
//! for every start, every length around 16 and its multiples, and every
//! bound, a byte can tell apart or not. `decode_utf8`, which checks 16 bytes
//! at a time too, accepts what Rust's `str::from_utf8` accepts. `Bytes.raw_skip_space`,
//! std/json's way past the space between tokens, does the same for spaces.

/// The module of `src`, whose `scan` may call what only the prelude may.
fn compile(src: &str) -> Vec<u8> {
    let typed = ayu::check_with_prelude_fns(
        src,
        ayu::Mode::Build,
        &["scan", "skip", "text", "ascii", "either", "least", "mask"],
    )
    .unwrap_or_else(|e| panic!("compile error: {e}"));
    ayu::generate_with(&typed, ayu::codegen::Options::default())
}

fn call(wasm: &[u8], name: &str, args: &[i64]) -> i64 {
    ayu::runtime::run(wasm, name, args, false)
        .unwrap_or_else(|e| panic!("{e:#}"))
        .0
        .expect("a result")
}

/// The generator both sides use.
fn next(state: &mut i64) -> i64 {
    *state = (*state * 1103515245 + 12345) % 2147483648;
    *state / 65536
}

const SCAN: &str = r#"
fn scan(b: Bytes, from: Int, x: Int, y: Int, lo: Int, hi: Int) -> Int = b.raw_scan(from, x, y, lo, hi)

// What `scan` is to give, a byte at a time.
fn slow(b: Bytes, from: Int, x: Int, y: Int, lo: Int, hi: Int) -> Int {
  var i = if from < 0 { 0 } else { from }
  while i < b.len() {
    let c = b.at(i)
    if c == x || c == y || c < lo || c >= hi {
      return i
    }
    i = i + 1
  }
  b.len()
}

fn draw(state: Int) -> Int = (state * 1103515245 + 12345) % 2147483648

// `rounds` arrays of bytes from a small alphabet, each scanned from every
// start with bounds the generator picks: how many scans differ from the
// loop (in the high part), and a sum of what they found.
pub fn compare(seed: Int, rounds: Int) -> Int {
  var state = seed
  var differ = 0
  var sum = 0
  var round = 0
  while round < rounds {
    state = draw(state)
    let len = (state / 65536) % 70
    state = draw(state)
    // Few different bytes, so that some are found late and some never.
    let spread = 1 + (state / 65536) % 6
    state = draw(state)
    let base = (state / 65536) % 250
    var b = Bytes.new()
    var k = 0
    while k < len {
      state = draw(state)
      b = b.push((base + (state / 65536) % spread) % 256)
      k = k + 1
    }
    state = draw(state)
    let x = (state / 65536) % 262 - 3
    state = draw(state)
    let y = (state / 65536) % 262 - 3
    state = draw(state)
    let lo = (state / 65536) % 264 - 4
    state = draw(state)
    let hi = (state / 65536) % 300 - 4
    var from = -2
    while from <= len + 2 {
      let got = scan(b, from, x, y, lo, hi)
      if got != slow(b, from, x, y, lo, hi) {
        differ = differ + 1
      }
      sum = (sum + got * (from + 3)) % 1000003
      from = from + 1
    }
    round = round + 1
  }
  differ * 10000000 + sum
}

// One byte to find, at every place of arrays of every length to 80, from
// every start: the place is found, and nothing before it.
pub fn places() -> Int {
  var wrong = 0
  var len = 0
  while len <= 80 {
    var at = 0
    while at < len {
      var b = Bytes.new()
      var k = 0
      while k < len {
        b = b.push(if k == at { 200 } else { 65 })
        k = k + 1
      }
      var from = 0
      while from <= len {
        let want = if from <= at { at } else { len }
        // As `x`, as `y`, and by the upper bound.
        if scan(b, from, 200, -1, 0, 256) != want { wrong = wrong + 1 }
        if scan(b, from, 300, 200, 0, 256) != want { wrong = wrong + 1 }
        if scan(b, from, 256, 256, 0, 128) != want { wrong = wrong + 1 }
        // A byte below the lower bound.
        if scan(b.set(at, 7), from, -1, -1, 32, 256) != want { wrong = wrong + 1 }
        from = from + 1
      }
      at = at + 1
    }
    len = len + 1
  }
  wrong
}
"#;

fn compare_model(seed: i64, rounds: i64) -> i64 {
    let mut state = seed;
    let mut sum = 0;
    for _ in 0..rounds {
        let len = next(&mut state) % 70;
        let spread = 1 + next(&mut state) % 6;
        let base = next(&mut state) % 250;
        let b: Vec<i64> = (0..len)
            .map(|_| (base + next(&mut state) % spread) % 256)
            .collect();
        let x = next(&mut state) % 262 - 3;
        let y = next(&mut state) % 262 - 3;
        let lo = next(&mut state) % 264 - 4;
        let hi = next(&mut state) % 300 - 4;
        for from in -2..=len + 2 {
            let got = (from.max(0)..len)
                .find(|i| {
                    let c = b[*i as usize];
                    c == x || c == y || c < lo || c >= hi
                })
                .unwrap_or(len);
            sum = (sum + got * (from + 3)) % 1000003;
        }
    }
    sum
}

#[test]
fn sixteen_at_a_time_finds_what_one_at_a_time_finds() {
    let wasm = compile(SCAN);
    for seed in [1, 77, 4242, 99991] {
        // No scan differs from the loop in Ayu, and the sum is Rust's.
        assert_eq!(
            call(&wasm, "compare", &[seed, 600]),
            compare_model(seed, 600),
            "seed {seed}"
        );
    }
    assert_eq!(call(&wasm, "places", &[]), 0);
}

/// The scan std/json makes of each string, which has a function of its own:
/// the bounds are known where it is compiled.
const TEXT: &str = r#"
fn text(b: Bytes, from: Int) -> Int = b.raw_scan(from, 34, 92, 32, 256)
fn ascii(b: Bytes, from: Int) -> Int = b.raw_scan(from, 34, 92, 32, 128)
fn least(b: Bytes, from: Int) -> Int = b.raw_scan(from, 34, 92, 32, 33)
fn either(b: Bytes, from: Int, low: Bool) -> Int = b.raw_scan(from, 34, 92, 32, if low { 128 } else { 256 })

fn slow(b: Bytes, from: Int, hi: Int) -> Int {
  var i = if from < 0 { 0 } else { from }
  while i < b.len() {
    let c = b.at(i)
    if c == 34 || c == 92 || c < 32 || c >= hi {
      return i
    }
    i = i + 1
  }
  b.len()
}

// Only a space is plain to `least`: every byte, among spaces, is told from it.
pub fn bytes() -> Int {
  var wrong = 0
  for byte in 0..256 {
    for at in 0..50 {
      var b = Bytes.new()
      for k in 0..50 {
        b = b.push(if k == at { byte } else { 32 })
      }
      if least(b, 0) != slow(b, 0, 33) { wrong = wrong + 1 }
      if ascii(b, 0) != slow(b, 0, 128) { wrong = wrong + 1 }
      if text(b, 0) != slow(b, 0, 256) { wrong = wrong + 1 }
    }
  }
  wrong
}

// One byte among plain ones, at every place of every length to 80, from
// every start and from before the first: `byte` is each that ends a text,
// and each next to one that does.
pub fn places(byte: Int) -> Int {
  var wrong = 0
  for len in 0..81 {
    for at in 0..len + 1 {
      var b = Bytes.new()
      for k in 0..len {
        b = b.push(if k == at { byte } else { 65 })
      }
      for start in 0..len + 4 {
        let from = start - 2
        let (high, low) = (slow(b, from, 256), slow(b, from, 128))
        if text(b, from) != high || either(b, from, false) != high { wrong = wrong + 1 }
        if least(b, from) != slow(b, from, 33) { wrong = wrong + 1 }
        if ascii(b, from) != low || either(b, from, true) != low { wrong = wrong + 1 }
      }
    }
  }
  wrong
}
"#;

#[test]
fn a_texts_end_is_found_as_one_at_a_time_finds_it() {
    let wasm = compile(TEXT);
    for byte in [0, 31, 32, 33, 34, 35, 91, 92, 93, 127, 128, 255] {
        assert_eq!(call(&wasm, "places", &[byte]), 0, "byte {byte}");
    }
    assert_eq!(call(&wasm, "bytes", &[]), 0);
}

/// A module has the function it calls, and not the other; bounds that are
/// not known, or that no byte has, are the general one's.
#[test]
fn only_the_scan_that_is_called_is_in_the_module() {
    let has = |scan: &str| {
        let src = format!(
            "fn scan(b: Bytes, n: Int) -> Int = {scan}\n\
             pub fn f(n: Int) -> Int = scan(Bytes.new().push(n % 256), n)\n"
        );
        let wasm = compile(&src);
        // (A name in the name section has its length before it.)
        let named = |name: &str| {
            let name = [&[name.len() as u8], name.as_bytes()].concat();
            wasm.windows(name.len()).any(|w| w == name)
        };
        (named("ayu.bytes_scan"), named("ayu.bytes_scan_text"))
    };
    assert_eq!(has("b.raw_scan(0, 34, 92, 32, 256)"), (false, true));
    assert_eq!(has("b.raw_scan(n, 34, 92, 32, 33)"), (false, true));
    for general in [
        "b.raw_scan(0, 34, 92, 32, n)",
        "b.raw_scan(0, 34, 92, 32, 0)",
        "b.raw_scan(0, 34, 92, 32, 32)",
        "b.raw_scan(0, 34, 92, 32, 257)",
        "b.raw_scan(0, 34, 92, 32, if n > 3 { 128 } else { 300 })",
        "b.raw_scan(0, 44, 34, 14, 256)",
        "b.raw_scan(0, n, 92, 32, 256)",
    ] {
        assert_eq!(has(general), (true, false), "{general}");
    }
    assert_eq!(has("b.len()"), (false, false));
}

const UTF8: &str = r#"
fn draw(state: Int) -> Int = (state * 1103515245 + 12345) % 2147483648

// Texts put together from pieces: ASCII, characters of 2, 3 and 4 bytes,
// runs of ASCII, and pieces that are not UTF-8, so that each kind falls at
// every place around a multiple of 16 and of 64. The sum says which were accepted, and how long.
pub fn decode(seed: Int, rounds: Int) -> Int {
  var state = seed
  var sum = 0
  var round = 0
  while round < rounds {
    state = draw(state)
    let pieces = (state / 65536) % 40
    var b = Bytes.new()
    var k = 0
    while k < pieces {
      state = draw(state)
      let kind = (state / 65536) % 24
      state = draw(state)
      let r = state / 65536
      if kind < 13 {
        b = b.push(32 + r % 95)
      } else if kind == 13 {
        // A run of ASCII, so that whole blocks of 64 are skipped, and
        // what comes before and after them falls at every place.
        var j = 0
        while j < 40 + r % 100 {
          b = b.push(97 + j % 26)
          j = j + 1
        }
      } else if kind < 17 {
        b = b.push(194 + r % 30).push(128 + (r / 64) % 64)
      } else if kind < 19 {
        b = b.push(225 + r % 12).push(128 + (r / 16) % 64).push(128 + (r / 1024) % 64)
      } else if kind < 21 {
        b = b.push(241 + r % 3).push(128 + (r / 4) % 64).push(128 + (r / 256) % 64).push(128 + (r / 4096) % 8)
      } else if kind == 21 {
        // A byte that continues nothing, or starts nothing.
        b = b.push(128 + r % 128)
      } else if kind == 22 {
        // A character cut short.
        b = b.push(226).push(130)
      } else if r % 9 == 0 {
        // Longer than it needs to be, and a surrogate.
        b = b.push(192 + r % 2).push(128 + (r / 2) % 64).push(237).push(160 + (r / 128) % 32).push(128)
      }
      k = k + 1
    }
    let n = match b.decode_utf8() {
      Some(s) => s.len() + 1
      None => 0
    }
    sum = (sum * 31 + n) % 1000000007
    round = round + 1
  }
  sum
}
"#;

fn decode_model(seed: i64, rounds: i64) -> i64 {
    let mut state = seed;
    let mut sum = 0i64;
    for _ in 0..rounds {
        let pieces = next(&mut state) % 40;
        let mut b: Vec<u8> = Vec::new();
        let mut push = |x: i64| b.push(u8::try_from(x).expect("a byte"));
        for _ in 0..pieces {
            let kind = next(&mut state) % 24;
            let r = next(&mut state);
            if kind < 13 {
                push(32 + r % 95);
            } else if kind == 13 {
                for j in 0..40 + r % 100 {
                    push(97 + j % 26);
                }
            } else if kind < 17 {
                push(194 + r % 30);
                push(128 + (r / 64) % 64);
            } else if kind < 19 {
                push(225 + r % 12);
                push(128 + (r / 16) % 64);
                push(128 + (r / 1024) % 64);
            } else if kind < 21 {
                push(241 + r % 3);
                push(128 + (r / 4) % 64);
                push(128 + (r / 256) % 64);
                push(128 + (r / 4096) % 8);
            } else if kind == 21 {
                push(128 + r % 128);
            } else if kind == 22 {
                push(226);
                push(130);
            } else if r % 9 == 0 {
                push(192 + r % 2);
                push(128 + (r / 2) % 64);
                push(237);
                push(160 + (r / 128) % 32);
                push(128);
            }
        }
        let n = match std::str::from_utf8(&b) {
            Ok(s) => s.len() as i64 + 1,
            Err(_) => 0,
        };
        sum = (sum * 31 + n) % 1_000_000_007;
    }
    sum
}

#[test]
fn decode_utf8_accepts_what_rust_accepts() {
    let wasm = compile(UTF8);
    for seed in [3, 1234, 777777] {
        assert_eq!(
            call(&wasm, "decode", &[seed, 3000]),
            decode_model(seed, 3000),
            "seed {seed}"
        );
    }
    // Some of both kinds were made: a model that accepts everything, or
    // nothing, gives another sum.
    let (mut state, mut ok, mut all) = (3i64, 0, 0);
    for _ in 0..300 {
        let before = decode_model(state, 1);
        ok += i64::from(before != 0);
        all += 1;
        next(&mut state);
    }
    assert!(ok > 30 && ok < all - 30, "{ok} of {all} texts are UTF-8");
}

const MASK: &str = r#"
fn mask(b: Bytes, at: Int, lo: Int, hi: Int) -> Int = b.raw_mask(at, lo, hi)

// What `mask` is to give, a byte at a time.
fn slow(b: Bytes, at: Int, lo: Int, hi: Int) -> Int {
  var bits = 0
  var k = 0
  while k < 64 {
    let i = at + k
    if at >= 0 && i < b.len() {
      let c = b.at(i)
      if lo <= c && c <= hi {
        bits = bits.bit_or(1.shift_left(k))
      }
    }
    k = k + 1
  }
  bits
}

fn draw(state: Int) -> Int = (state * 1103515245 + 12345) % 2147483648

// Bytes of every length to 140 (so with all 64 there, fewer, and none),
// masked from every place, two before the start to two past the end, for
// bounds the generator picks, some the wrong way round: how many masks
// differ from the loop.
pub fn compare(seed: Int) -> Int {
  var state = seed
  var differ = 0
  var len = 0
  while len <= 140 {
    var b = Bytes.new()
    var k = 0
    while k < len {
      state = draw(state)
      b = b.push((state / 65536) % 256)
      k = k + 1
    }
    var round = 0
    while round < 6 {
      state = draw(state)
      let lo = (state / 65536) % 256
      state = draw(state)
      let hi = if round == 0 { lo } else { (state / 65536) % 256 }
      var at = -2
      while at <= len + 2 {
        if mask(b, at, lo, hi) != slow(b, at, lo, hi) {
          differ = differ + 1
        }
        at = at + 1
      }
      round = round + 1
    }
    len = len + 1
  }
  differ
}

// The top bit is the 64th byte's, and a byte of 255 or 0 is told like any
// other: 64 bytes of 255 with the whole range are all ones, which is -1.
pub fn edges() -> Int {
  let high = Bytes.filled(64, 255)
  let zero = Bytes.filled(64, 0)
  var wrong = 0
  if mask(high, 0, 0, 255) != -1 { wrong = wrong + 1 }
  if mask(high, 0, 255, 255) != -1 { wrong = wrong + 1 }
  if mask(high, 0, 0, 254) != 0 { wrong = wrong + 1 }
  if mask(zero, 0, 0, 0) != -1 { wrong = wrong + 1 }
  if mask(zero, 0, 1, 255) != 0 { wrong = wrong + 1 }
  if mask(zero, 1, 0, 0) != (-1).shift_right_unsigned(1) { wrong = wrong + 1 }
  wrong
}
"#;

/// `raw_mask` tells 64 bytes in one step, 16 at a time: it sets the bits a
/// loop over single bytes sets, at every length and from every place, and
/// sets none for a place past the end (reading there is the failure of a
/// loop that goes a block at a time).
#[test]
fn sixty_four_at_a_time_marks_what_one_at_a_time_marks() {
    let wasm = compile(MASK);
    assert_eq!(call(&wasm, "compare", &[7]), 0);
    assert_eq!(call(&wasm, "compare", &[20270102]), 0);
    assert_eq!(call(&wasm, "edges", &[]), 0);
}

/// `Bytes.count`, which adds up the bits of `raw_mask`, counts what a loop
/// counts at every length round 64 and its multiples.
#[test]
fn count_counts_what_a_loop_counts() {
    let wasm = compile(
        r#"
pub fn differ() -> Int {
  var bad = 0
  var len = 0
  while len < 200 {
    var b = Bytes.new()
    var i = 0
    while i < len {
      b = b.push((i * 37 + len * 11) % 7)
      i = i + 1
    }
    var byte = 0
    while byte < 8 {
      var n = 0
      var j = 0
      while j < len {
        if b.at(j) == byte { n = n + 1 }
        j = j + 1
      }
      if b.count(byte) != n { bad = bad + 1 }
      byte = byte + 1
    }
    len = len + 1
  }
  bad
}
"#,
    );
    assert_eq!(call(&wasm, "differ", &[]), 0);
}

/// A program reaches the mask as `mask_at`: the spaces of a text, its words
/// counted from them across a block's end, and a place before the start
/// refused (an index below 0 reading before the bytes is the failure of
/// such reads in C).
#[test]
fn a_program_masks_bytes_with_mask_at() {
    let src = r#"
fn words(b: Bytes) -> Int {
  var found = 0
  var before = 0
  var i = 0
  while i < b.len() {
    let left = b.len() - i
    let here = if left >= 64 { -1 } else { 1.shift_left(left) - 1 }
    let word = b.mask_at(i, 9, 13).bit_or(b.mask_at(i, 32, 32)).bit_not().bit_and(here)
    found = found + word.bit_and(word.shift_left(1).bit_or(before).bit_not()).count_ones()
    before = word.shift_right_unsigned(left.min(64) - 1).bit_and(1)
    i = i + 64
  }
  found
}

pub fn main() -> Int {
  // A word across the 64th byte is one word, and one that starts there too.
  let across = "x".repeat(60) + " " + "y".repeat(10) + "\n z"
  let at_edge = " ".repeat(64) + "w"
  words(across.to_bytes()) * 100 + words(at_edge.to_bytes()) * 10 + words("".to_bytes())
}

pub fn before() -> Int = "abc".to_bytes().mask_at(-1, 0, 255)
"#;
    let typed = ayu::check(src).unwrap_or_else(|e| panic!("{e}"));
    let wasm = ayu::generate_with(&typed, ayu::codegen::Options::default());
    assert_eq!(call(&wasm, "main", &[]), 310);
    let err = ayu::runtime::run(&wasm, "before", &[], false)
        .err()
        .map(|e| format!("{e:#}"))
        .unwrap_or_default();
    assert!(err.contains("mask_at") || err.contains("0 <= at"), "{err}");
}

/// `raw_scan` is the prelude's and the standard packages' (`std/json` reads
/// a string with it): a program has no such method.
#[test]
fn a_program_cannot_call_it() {
    let src = r#"
pub fn main() -> Int = "abc".to_bytes().raw_scan(0, 98, 98, 0, 256)
"#;
    let Err(err) = ayu::check(src) else {
        panic!("the program compiles")
    };
    let err = err.to_string();
    assert!(err.contains("type Bytes has no method 'raw_scan'"), "{err}");
    assert!(!err.contains("raw_scan("), "the error lists it: {err}");
    // Nor the other private methods of `Bytes` that std calls.
    for (call, name) in [
        ("raw_word(0)", "raw_word"),
        ("raw_mask(0, 10, 10)", "raw_mask"),
        ("raw_skip_space(0)", "raw_skip_space"),
        ("raw_append_str(\"x\", 0, 1)", "raw_append_str"),
        ("raw_append_word(0, 1)", "raw_append_word"),
    ] {
        let src = format!("pub fn main() -> Int = \"abc\".to_bytes().{call}.len()\n");
        let src = if name.starts_with("raw_append") {
            src
        } else {
            src.replace(".len()", "")
        };
        let Err(err) = ayu::check(&src) else {
            panic!("a program calls {name}")
        };
        let err = err.to_string();
        assert!(
            err.contains(&format!("type Bytes has no method '{name}'")),
            "{err}"
        );
    }
}

/// A JSON string of every length around 16 and its multiples, plain, with an
/// escape at every place, and with a control character at every place: the
/// reader gives the text back, or refuses it where the character is.
#[test]
fn json_strings_are_read_whole_at_every_length() {
    let src = r#"
import "std/json"

fn text(len: Int, at: Int, kind: Int) -> String {
  var b = Bytes.new().push(34)
  var k = 0
  while k < len {
    if k == at && kind == 1 {
      b = b.push(92).push(110)
    } else if k == at && kind == 2 {
      b = b.push(9)
    } else {
      b = b.push(97 + k % 26)
    }
    k = k + 1
  }
  b.push(34).decode_utf8().unwrap_or("")
}

// 0 if every string reads as it should, or how many do not.
pub fn check() -> Int {
  var wrong = 0
  var len = 0
  while len <= 50 {
    var at = -1
    while at < len {
      let plain: Result[String, json.Error] = json.read(text(len, at, 0))
      match plain {
        Ok(s) => if s.len() != len { wrong = wrong + 1 }
        Err(e) => wrong = wrong + 1
      }
      if at >= 0 {
        let escaped: Result[String, json.Error] = json.read(text(len, at, 1))
        match escaped {
          Ok(s) => if s.len() != len || s.to_bytes().at(at) != 10 { wrong = wrong + 1 }
          Err(e) => wrong = wrong + 1
        }
        let control: Result[String, json.Error] = json.read(text(len, at, 2))
        match control {
          Ok(s) => wrong = wrong + 1
          Err(e) => if !e.to_string().contains("control character") { wrong = wrong + 1 }
        }
      }
      at = at + 1
    }
    len = len + 1
  }
  wrong
}
"#;
    let typed = ayu::check(src).unwrap_or_else(|e| panic!("compile error: {e}"));
    let wasm = ayu::generate_with(&typed, ayu::codegen::Options::default());
    assert_eq!(call(&wasm, "check", &[]), 0);
}

const SKIP: &str = r#"
fn skip(b: Bytes, from: Int) -> Int = b.raw_skip_space(from)

fn is_space(c: Int) -> Bool = c == 32 || c == 9 || c == 10 || c == 13

// What `skip` is to give, a byte at a time.
fn slow(b: Bytes, from: Int) -> Int {
  var i = if from < 0 { 0 } else { from }
  while i < b.len() && is_space(b.at(i)) {
    i = i + 1
  }
  if i > b.len() { b.len() } else { i }
}

fn draw(state: Int) -> Int = (state * 1103515245 + 12345) % 2147483648

// The bytes the arrays are made of: mostly the four spaces, and those that
// are near them or taken for space elsewhere (vertical tab, form feed, NUL,
// 0xA0 of a no-break space, 0x85 of a next line).
fn pick(r: Int) -> Int = match r % 16 {
  0 | 1 | 2 => 32
  3 | 4 => 10
  5 | 6 => 9
  7 | 8 => 13
  9 => 11
  10 => 12
  11 => 0
  12 => 160
  13 => 133
  14 => 33
  _ => 123
}

// Arrays of every length to 80, made of spaces with one other byte at a
// place the generator picks (or none), skipped from every start: how many
// skips differ from the loop.
pub fn compare(seed: Int, rounds: Int) -> Int {
  var state = seed
  var differ = 0
  var round = 0
  while round < rounds {
    state = draw(state)
    let len = (state / 65536) % 81
    state = draw(state)
    let at = (state / 65536) % (len + 1)
    state = draw(state)
    let other = pick(state / 65536)
    var b = Bytes.new()
    var k = 0
    while k < len {
      state = draw(state)
      // Spaces only, but for the one byte.
      let c = pick(state / 65536 % 9)
      b = b.push(if k == at { other } else { c })
      k = k + 1
    }
    var from = -2
    while from <= len + 2 {
      if skip(b, from) != slow(b, from) {
        differ = differ + 1
      }
      from = from + 1
    }
    round = round + 1
  }
  differ
}

// Each of the 256 bytes at each place of 40 spaces of each kind: a space is
// told by a table of its low half byte, which 15 other bytes share.
pub fn each_byte() -> Int {
  var differ = 0
  for space in [32, 9, 10, 13] {
    for other in 0..256 {
      for at in 0..40 {
        let b = Bytes.filled(40, space).set(at, other)
        if skip(b, 0) != slow(b, 0) || skip(b, 3) != slow(b, 3) {
          differ = differ + 1
        }
      }
    }
  }
  differ
}

// Arrays of every length to 80 with bytes of every kind anywhere.
pub fn mixed(seed: Int, rounds: Int) -> Int {
  var state = seed
  var differ = 0
  var round = 0
  while round < rounds {
    state = draw(state)
    let len = (state / 65536) % 81
    var b = Bytes.new()
    var k = 0
    while k < len {
      state = draw(state)
      b = b.push(pick(state / 65536))
      k = k + 1
    }
    var from = 0
    while from <= len {
      if skip(b, from) != slow(b, from) {
        differ = differ + 1
      }
      from = from + 1
    }
    round = round + 1
  }
  differ
}
"#;

#[test]
fn spaces_are_skipped_sixteen_at_a_time_as_one_at_a_time() {
    let wasm = compile(SKIP);
    for seed in [5, 321, 65537] {
        assert_eq!(call(&wasm, "compare", &[seed, 2000]), 0, "seed {seed}");
        assert_eq!(call(&wasm, "mixed", &[seed, 2000]), 0, "seed {seed}");
    }
    assert_eq!(call(&wasm, "each_byte", &[]), 0);
}

/// Only a space, a tab, a line feed and a carriage return are JSON's
/// whitespace (RFC 8259, §2). Parsers have taken a vertical tab, a form feed
/// or a no-break space for it too (Python's `json` before 2.7 and several
/// JavaScript ones did); std/json refuses each of them at every place in an
/// indent of every length to 40, where the 16 at a time and the one at a
/// time meet, and reads the indent without them.
#[test]
fn json_space_is_only_the_four_bytes_at_every_place() {
    let src = r#"
import "std/json"

fn text(len: Int, at: Int, other: Int) -> String {
  var b = Bytes.new().push(91).push(49).push(44)
  var k = 0
  while k < len {
    if k == at && other == 160 {
      // A no-break space, as UTF-8.
      b = b.push(194).push(160)
    } else {
      b = b.push(if k == at { other } else { if k % 5 == 0 { 10 } else { 32 } })
    }
    k = k + 1
  }
  b.push(50).push(93).decode_utf8().unwrap_or("[")
}

// 0 if every text reads as it should, or how many do not.
pub fn check() -> Int {
  var wrong = 0
  var len = 0
  while len <= 40 {
    match json.parse(text(len, -1, 32)) {
      Ok(v) => if json.write(v) != "[1,2]" { wrong = wrong + 1 }
      Err(e) => wrong = wrong + 1
    }
    var at = 0
    while at < len {
      for other in [11, 12, 0, 160] {
        if json.parse(text(len, at, other)).is_ok() { wrong = wrong + 1 }
      }
      at = at + 1
    }
    len = len + 1
  }
  wrong
}
"#;
    let typed = ayu::check(src).unwrap_or_else(|e| panic!("compile error: {e}"));
    let wasm = ayu::generate_with(&typed, ayu::codegen::Options::default());
    assert_eq!(call(&wasm, "check", &[]), 0);
}

const WORD: &str = r#"
fn word(b: Bytes, i: Int) -> Int = b.raw_word(i)

// The bytes 0, 1, ... n - 1, each times 37 and some, so that no two are alike.
fn bytes(n: Int) -> Bytes {
  var b = Bytes.new()
  var k = 0
  while k < n {
    b = b.push((k * 37 + 11) % 256)
    k = k + 1
  }
  b
}

// The 8 bytes from `i`, the first lowest, read one at a time.
fn slow(b: Bytes, i: Int) -> Int {
  var w = 0
  var k = 7
  while k >= 0 {
    w = w.shift_left(8).bit_or(b.at(i + k))
    k = k - 1
  }
  w
}

// For bytes of each length up to 40 and each `i` the word fits at: how many
// reads differ from the bytes read one at a time.
pub fn compare() -> Int {
  var differ = 0
  var n = 8
  while n <= 40 {
    let b = bytes(n)
    var i = 0
    while i + 8 <= n {
      if word(b, i) != slow(b, i) {
        differ = differ + 1
      }
      i = i + 1
    }
    n = n + 1
  }
  differ
}

pub fn at(n: Int, i: Int) -> Int = word(bytes(n), i)
"#;

/// `raw_word` reads the 8 bytes a loop over single bytes reads, at every
/// place they fit; and it traps where any of them is past the end, or the
/// place is before the start, as `at` does, never reading the memory after
/// the bytes (a buffer over-read, the way of Heartbleed).
#[test]
fn a_word_is_eight_bytes_read_at_once_and_never_past_the_end() {
    let typed = ayu::check_with_prelude_fns(WORD, ayu::Mode::Build, &["word"])
        .unwrap_or_else(|e| panic!("compile error: {e}"));
    reads_words(&typed);
}

/// `word_at` is the same read, which a program may call; its failure names
/// it, and not the private `raw_word`.
#[test]
fn a_program_reads_eight_bytes_with_word_at_and_never_past_the_end() {
    let typed = ayu::check(&WORD.replace("raw_word", "word_at"))
        .unwrap_or_else(|e| panic!("compile error: {e}"));
    let wasm = reads_words(&typed);
    let Err(e) = ayu::runtime::run(&wasm, "at", &[8, 1], false) else {
        panic!("eight bytes from 1 of 8 are read")
    };
    let e = format!("{e:#}");
    assert!(e.contains("'word_at' requires 0 <= index"), "{e}");
}

fn reads_words(typed: &ayu::typeck::TProgram) -> Vec<u8> {
    let wasm = ayu::generate_with(typed, ayu::codegen::Options::default());
    assert_eq!(call(&wasm, "compare", &[]), 0);
    for (n, i) in [(8, 0), (9, 1), (16, 8)] {
        ayu::runtime::run(&wasm, "at", &[n, i], false)
            .unwrap_or_else(|e| panic!("{n} bytes from {i}: {e:#}"));
    }
    for (n, i) in [
        (0, 0),
        (7, 0),
        (8, 1),
        (16, 9),
        (16, -1),
        (16, -8),
        (16, i64::MIN),
        (16, i64::MAX),
        (16, i64::MAX - 3),
    ] {
        assert!(
            ayu::runtime::run(&wasm, "at", &[n, i], false).is_err(),
            "{n} bytes from {i} should trap"
        );
    }
    wasm
}

const APPEND_WORD: &str = r#"
fn append(b: Bytes, word: Int, count: Int) -> Bytes = b.raw_append_word(word, count)

fn slow(b: Bytes, word: Int, count: Int) -> Bytes {
  var out = b
  for k in 0..count {
    out = out.push(word.shift_right_unsigned(8 * k).bit_and(255))
  }
  out
}

fn same(a: Bytes, b: Bytes) -> Bool {
  if a.len() != b.len() {
    return false
  }
  for i in 0..a.len() {
    if a.at(i) != b.at(i) {
      return false
    }
  }
  true
}

// For bytes of each length up to 40 and each count: how many differ from the
// bytes pushed one at a time, whether more is added after them, and whether
// the bytes added to are still held by another, which must not change.
pub fn compare() -> Int {
  let word = -81985529216486896
  var differ = 0
  for n in 0..41 {
    for count in 0..9 {
      var held = Bytes.new()
      for k in 0..n {
        held = held.push(k)
      }
      let before = slow(held, 0, 0).push(1)
      let one = append(held, word, count)
      let two = append(append(held, word, count), word.bit_not(), 8 - count)
      let expected = slow(held, word, count)
      if !same(one, expected) || !same(two, slow(expected, word.bit_not(), 8 - count)) || !same(held.push(1), before) {
        differ = differ + 1
      }
    }
  }
  differ
}

// `n` bytes by words alone, in one buffer that grows.
pub fn grown(words: Int, count: Int) -> Int {
  var b = Bytes.new()
  for k in 0..words {
    b = append(b, k, count)
  }
  var wrong = b.len() - words * count
  for k in 0..words {
    if b.at(k * count) != k % 256 {
      wrong = wrong + 1
    }
  }
  wrong
}

pub fn add(count: Int) -> Int = append("abc".to_bytes(), 0, count).len()
"#;

/// `raw_append_word` adds the bytes that pushing them one at a time adds, in
/// place or to a copy where another holds the bytes; and it traps where the
/// count is not one of 0 to 8, never making bytes of the memory after the
/// word (a length a caller chose, the way of Heartbleed).
#[test]
fn a_word_is_added_at_once_and_never_more_than_its_eight_bytes() {
    let typed = ayu::check_with_prelude_fns(APPEND_WORD, ayu::Mode::Build, &["append"])
        .unwrap_or_else(|e| panic!("compile error: {e}"));
    let wasm = ayu::generate_with(&typed, ayu::codegen::Options::default());
    assert_eq!(call(&wasm, "compare", &[]), 0);
    for count in 1..=8 {
        assert_eq!(
            call(&wasm, "grown", &[20_000, count]),
            0,
            "{count} at a time"
        );
    }
    assert_eq!(call(&wasm, "add", &[0]), 3);
    assert_eq!(call(&wasm, "add", &[8]), 11);
    for count in [9, -1, i64::MIN, i64::MAX, 1 << 32, (1 << 32) + 1] {
        assert!(
            ayu::runtime::run(&wasm, "add", &[count], false).is_err(),
            "{count} bytes of a word should trap"
        );
    }
}

/// `decode_utf8_range` looks at 16 bytes at a time: what is wrong is found
/// wherever it stands in a block, across two blocks and at the end, and the
/// bytes outside the range are not looked at.
#[test]
fn utf8_is_checked_across_blocks_as_rust_checks_it() {
    const SRC: &str = r#"
fn byte(word: Int, k: Int) -> Int = word / [1, 256, 65536, 16777216].at(k) % 256

// `n` bytes of `fill`, then the low `more` bytes of `word`, then `after`
// bytes of ASCII: whether those before the last `cut` are UTF-8, from byte
// `from` on.
pub fn valid(n: Int, fill: Int, word: Int, more: Int, after: Int, from: Int, cut: Int) -> Int {
  var b = Bytes.new()
  var i = 0
  while i < n {
    b = b.push(fill)
    i = i + 1
  }
  i = 0
  while i < more {
    b = b.push(byte(word, i))
    i = i + 1
  }
  i = 0
  while i < after {
    b = b.push(97)
    i = i + 1
  }
  match b.decode_utf8_range(from, b.len() - cut) {
    Some(s) => s.len(),
    None => -1,
  }
}
"#;
    let wasm = compile(SRC);
    // Each kind of mistake, and the characters at both ends of each length.
    let parts: &[&[u8]] = &[
        b"\x7f",
        b"\x80",
        b"\xbf",
        b"\xc0\x80",
        b"\xc1\xbf",
        b"\xc2\x80",
        b"\xdf\xbf",
        b"\xc2",
        b"\xc2\x41",
        b"\xc2\x80\x80",
        b"\xe0\x80\x80",
        b"\xe0\x9f\xbf",
        b"\xe0\xa0\x80",
        b"\xe3\x81\x82",
        b"\xe3\x81",
        b"\xe3\x81\x41",
        b"\xe3\x81\x82\x82",
        b"\xed\x9f\xbf",
        b"\xed\xa0\x80",
        b"\xed\xbf\xbf",
        b"\xee\x80\x80",
        b"\xef\xbf\xbf",
        b"\xf0\x80\x80\x80",
        b"\xf0\x8f\xbf\xbf",
        b"\xf0\x90\x80\x80",
        b"\xf0\x9f\x90",
        b"\xf4\x8f\xbf\xbf",
        b"\xf4\x90\x80\x80",
        b"\xf5\x80\x80\x80",
        b"\xf8\x88\x80\x80",
        b"\xff",
    ];
    for part in parts {
        let word = part.iter().rev().fold(0i64, |w, b| w * 256 + i64::from(*b));
        for n in [0, 1, 11, 12, 13, 14, 15, 16, 17, 29, 30, 31, 32, 33] {
            for after in [0, 1, 15, 17] {
                for cut in [0, 1] {
                    let mut bytes = vec![b'a'; n];
                    bytes.extend_from_slice(part);
                    bytes.extend(std::iter::repeat_n(b'a', after));
                    for from in [0, n] {
                        let rust = std::str::from_utf8(&bytes[from..bytes.len() - cut])
                            .map_or(-1, |t| t.len() as i64);
                        let args = [
                            n as i64,
                            97,
                            word,
                            part.len() as i64,
                            after as i64,
                            from as i64,
                            cut as i64,
                        ];
                        assert_eq!(call(&wasm, "valid", &args), rust, "{part:x?} {args:?}");
                    }
                }
            }
        }
    }
}
