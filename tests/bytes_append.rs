//! `Bytes.subbytes` and `concat` copy their bytes at once (the prelude's
//! `raw_append`, SPEC §9): they give what a loop over single bytes gives,
//! for every range, in range or not, and leave the bytes they were given
//! as they were when something else still holds them.

/// The module of `src`, whose `append` may call what only the prelude may.
fn compile(src: &str) -> Vec<u8> {
    let typed = ayu::check_with_prelude_fns(src, ayu::Mode::Build, &["append"])
        .unwrap_or_else(|e| panic!("compile error: {e}"));
    ayu::generate_with(&typed, ayu::codegen::Options::default())
}

fn call(wasm: &[u8], name: &str, args: &[i64]) -> i64 {
    ayu::runtime::run(wasm, name, args, false)
        .unwrap_or_else(|e| panic!("{e:#}"))
        .0
        .expect("a result")
}

fn next(state: &mut i64) -> i64 {
    *state = (*state * 1103515245 + 12345) % 2147483648;
    *state / 65536
}

const SRC: &str = r#"
fn append(b: Bytes, other: Bytes, from: Int, to: Int) -> Bytes = b.raw_append(other, from, to)

fn draw(state: Int) -> Int = (state * 1103515245 + 12345) % 2147483648

fn sum(b: Bytes) -> Int {
  var total = 0
  var i = 0
  while i < b.len() {
    total = (total * 31 + b.at(i) + 1) % 1000000007
    i = i + 1
  }
  total
}

// Ranges of an array, in range and not, cut out and joined to what was cut
// before; the array and each piece are read again after, so one changed
// where it should have been copied shows.
pub fn cut_and_join(seed: Int, rounds: Int) -> Int {
  var state = seed
  var total = 0
  var round = 0
  while round < rounds {
    state = draw(state)
    let len = (state / 65536) % 300
    var b = Bytes.new()
    var k = 0
    while k < len {
      state = draw(state)
      b = b.push((state / 65536) % 256)
      k = k + 1
    }
    var joined = Bytes.new()
    var pieces = 0
    while pieces < 12 {
      state = draw(state)
      let from = (state / 65536) % (len + 9) - 4
      state = draw(state)
      let to = (state / 65536) % (len + 9) - 4
      let piece = b.subbytes(from, to)
      let before = joined
      joined = joined.concat(piece)
      // `before` is still held: it must not have grown.
      total = (total + sum(piece) + sum(before) * 3 + sum(joined) * 7 + joined.len()) % 1000000007
      pieces = pieces + 1
    }
    // An array joined to itself, and the array after all of it.
    total = (total + sum(b.concat(b)) + sum(b) * 11) % 1000000007
    round = round + 1
  }
  total
}

// The primitive itself, with a range the prelude would not give it.
pub fn bad(from: Int, to: Int) -> Int = append(Bytes.new().push(1), Bytes.new().push(2).push(3), from, to).len()
"#;

fn model(seed: i64, rounds: i64) -> i64 {
    fn sum(b: &[i64]) -> i64 {
        b.iter().fold(0, |t, x| (t * 31 + x + 1) % 1_000_000_007)
    }
    let (mut state, mut total) = (seed, 0);
    for _ in 0..rounds {
        let len = next(&mut state) % 300;
        let b: Vec<i64> = (0..len).map(|_| next(&mut state) % 256).collect();
        let mut joined: Vec<i64> = Vec::new();
        for _ in 0..12 {
            let from = next(&mut state) % (len + 9) - 4;
            let to = next(&mut state) % (len + 9) - 4;
            let start = from.clamp(0, len);
            let end = to.clamp(start, len);
            let piece = &b[start as usize..end as usize];
            let before = joined.clone();
            joined.extend_from_slice(piece);
            total =
                (total + sum(piece) + sum(&before) * 3 + sum(&joined) * 7 + joined.len() as i64)
                    % 1_000_000_007;
        }
        let twice = [b.clone(), b.clone()].concat();
        total = (total + sum(&twice) + sum(&b) * 11) % 1_000_000_007;
    }
    total
}

#[test]
fn bytes_cut_and_joined_are_those_of_a_loop() {
    let wasm = compile(SRC);
    for seed in [5, 808, 31337] {
        assert_eq!(
            call(&wasm, "cut_and_join", &[seed, 120]),
            model(seed, 120),
            "seed {seed}"
        );
    }
}

/// The primitive checks its range itself: memory stays safe whatever the
/// prelude gives it, and the failure names the clause.
#[test]
fn a_range_outside_the_bytes_traps() {
    let wasm = compile(SRC);
    assert_eq!(call(&wasm, "bad", &[0, 2]), 3);
    assert_eq!(call(&wasm, "bad", &[1, 1]), 1);
    for (from, to) in [(0, 3), (2, 1), (-1, 1), (0, -1), (3, 3), (0, 1 << 40)] {
        let err = ayu::runtime::run(&wasm, "bad", &[from, to], false)
            .err()
            .unwrap_or_else(|| panic!("{from}..{to} is appended"));
        let err = format!("{err:#}");
        assert!(
            err.contains("'raw_append' requires 0 <= from <= to <= other.len()"),
            "{err}"
        );
    }
}
