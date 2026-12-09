//! `ayu.str_find` looks for the pattern's first byte 16 bytes at a time
//! (SPEC §4): for texts of every length around 16 and its multiples, with
//! the pattern at every place, starting anywhere, it finds what a search
//! byte by byte finds.

fn compile(src: &str) -> Vec<u8> {
    let typed = ayu::check_with_prelude_fns(src, ayu::Mode::Build, &["find_at"])
        .unwrap_or_else(|e| panic!("compile error: {e}"));
    ayu::generate_with(&typed, ayu::codegen::Options::default())
}

fn call(wasm: &[u8], name: &str, args: &[i64]) -> i64 {
    ayu::runtime::run(wasm, name, args, false)
        .unwrap_or_else(|e| panic!("{e:#}"))
        .0
        .expect("a result")
}

const SRC: &str = r#"
fn find_at(s: String, p: String, from: Int) -> Int = s.find_from(p, from)

fn draw(state: Int) -> Int = (state * 1103515245 + 12345) % 2147483648

// `n` letters of an alphabet of `letters`, so that patterns and their
// beginnings come up often.
fn letters_of(seed: Int, n: Int, letters: Int) -> String {
  var state = seed
  var b = Bytes.new()
  var k = 0
  while k < n {
    state = draw(state)
    b = b.push(97 + (state / 65536) % letters)
    k = k + 1
  }
  b.decode_utf8().unwrap_or("")
}

// A sum of where each search ends, over texts of 0 to `longest` bytes,
// patterns of 0 to 19, and every start from -2 to past the end.
pub fn searches(seed: Int, longest: Int, letters: Int) -> Int {
  var state = seed
  var total = 0
  var n = 0
  while n <= longest {
    state = draw(state)
    let s = letters_of(state, n, letters)
    var m = 0
    while m < 20 {
      state = draw(state)
      // A pattern cut out of the text, or one of its own.
      var p = letters_of(state, m, letters)
      if m % 2 == 1 && n >= m {
        let at = (state / 65536) % (n - m + 1)
        p = s.substring(at, at + m)
      }
      var from = -2
      while from <= n + 2 {
        total = (total * 31 + find_at(s, p, from) + 2) % 1000000007
        from = from + 1
      }
      m = m + 1
    }
    n = n + 1
  }
  total
}
"#;

fn next(state: &mut i64) -> i64 {
    *state = (*state * 1103515245 + 12345) % 2147483648;
    *state
}

fn letters_of(seed: i64, n: i64, letters: i64) -> Vec<u8> {
    let mut state = seed;
    (0..n)
        .map(|_| (97 + (next(&mut state) / 65536) % letters) as u8)
        .collect()
}

fn find(s: &[u8], p: &[u8], from: i64) -> i64 {
    let from = from.clamp(0, s.len() as i64) as usize;
    (from..=s.len())
        .find(|i| s[*i..].starts_with(p))
        .map_or(-1, |i| i as i64)
}

fn model(seed: i64, longest: i64, letters: i64) -> i64 {
    let (mut state, mut total) = (seed, 0);
    for n in 0..=longest {
        let s = letters_of(next(&mut state), n, letters);
        for m in 0..20 {
            let st = next(&mut state);
            let mut p = letters_of(st, m, letters);
            if m % 2 == 1 && n >= m {
                let at = ((st / 65536) % (n - m + 1)) as usize;
                p = s[at..at + m as usize].to_vec();
            }
            for from in -2..=n + 2 {
                total = (total * 31 + find(&s, &p, from) + 2) % 1_000_000_007;
            }
        }
    }
    total
}

#[test]
fn a_search_finds_what_one_byte_by_byte_finds() {
    let wasm = compile(SRC);
    for (seed, letters) in [(3, 2), (77, 3), (4242, 26)] {
        assert_eq!(
            call(&wasm, "searches", &[seed, 70, letters]),
            model(seed, 70, letters),
            "seed {seed}, {letters} letters"
        );
    }
}
