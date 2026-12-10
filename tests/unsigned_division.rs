//! A `/` or `%` whose dividend cannot be negative and whose divisor is at
//! least 1 is compiled to the unsigned instruction, which gives the same
//! number there and is cheaper by a constant (`src/range.rs`,
//! `unsigned_division`). And a loop's first rounds are followed as they are,
//! so that `x = (x * a + c) % m` is known to stay in `0..m` (`PLAIN_ROUNDS`).
//! Programs are built with the analysis and without it, and must agree on
//! every call: the same result, or the same failure at the same site.

use ayu::runtime::{RunOptions, Runner};
use wasmparser::{Operator, Parser, Payload};

fn build(src: &str, ranges: bool) -> Vec<u8> {
    let program = ayu::check(src).unwrap_or_else(|e| panic!("compile error: {e}\n{src}"));
    let options = ayu::codegen::Options {
        trace: false,
        ..Default::default()
    };
    let wasm = if ranges {
        ayu::codegen::generate(&program, options)
    } else {
        ayu::codegen::generate_without_ranges(&program, options)
    };
    wasmparser::validate(&wasm).expect("generated module must validate");
    wasm
}

fn outcome(runner: &Runner, name: &str, args: &[i64]) -> Result<Option<i64>, String> {
    runner
        .call(name, args, RunOptions::default())
        .map(|(v, _)| v)
        .map_err(|e| e.to_string())
}

/// The overflow and division sites of operations that kept their check.
fn checked(wasm: &[u8]) -> Vec<String> {
    let mut kept: Vec<String> = ayu::runtime::sites(wasm)
        .into_iter()
        .filter(|s| ["overflow", "divide"].contains(&s.kind.as_str()))
        .map(|s| format!("{} {}:{} {}", s.func, s.line, s.col, s.text))
        .collect();
    kept.sort();
    kept
}

/// How many unsigned divisions and remainders a module has.
fn unsigned(wasm: &[u8]) -> usize {
    let mut n = 0;
    for payload in Parser::new(0).parse_all(wasm) {
        if let Payload::CodeSectionEntry(body) = payload.unwrap() {
            for op in body.get_operators_reader().unwrap() {
                n += usize::from(matches!(op.unwrap(), Operator::I64DivU | Operator::I64RemU));
            }
        }
    }
    n
}

const EDGES: [i64; 17] = [
    i64::MIN,
    i64::MIN + 1,
    -4294967296,
    -2001,
    -7,
    -2,
    -1,
    0,
    1,
    2,
    7,
    2001,
    2147483647,
    2147483648,
    4294967296,
    i64::MAX - 1,
    i64::MAX,
];

#[test]
fn a_division_of_numbers_that_are_not_negative_is_unsigned() {
    let src = "
pub fn div(a: Int, b: Int) -> Int {
  if a < 0 || b < 1 { return -7 }
  a / b
}
pub fn rem(a: Int, b: Int) -> Int {
  if a < 0 || b < 1 { return -7 }
  a % b
}
pub fn div_by(a: Int, b: Int) -> Int {
  if a < 0 { return -7 }
  a / 2001 + b.wrapping_mul(0)
}
pub fn rem_by(a: Int, b: Int) -> Int {
  if a < 0 { return -7 }
  a % 2147483648 + b.wrapping_mul(0)
}
// Signed, each for one value: a dividend of -1, a divisor of 0, a constant
// below 0.
pub fn div_below(a: Int, b: Int) -> Int {
  if a < -1 || b < 1 { return -7 }
  a / b
}
pub fn rem_below(a: Int, b: Int) -> Int {
  if a < -1 || b < 1 { return -7 }
  a % b
}
pub fn div_zero(a: Int, b: Int) -> Int {
  if a < 0 || b < 0 { return -7 }
  a / b
}
pub fn rem_zero(a: Int, b: Int) -> Int {
  if a < 0 || b < 0 { return -7 }
  a % b
}
pub fn rem_down(a: Int, b: Int) -> Int {
  if a < 0 { return -7 }
  a % -7 + b.wrapping_mul(0)
}
pub fn any(a: Int, b: Int) -> Int = a / b + a % b
";
    let (on, off) = (build(src, true), build(src, false));
    assert_eq!((unsigned(&on), unsigned(&off)), (4, 0));
    let (on, off) = (Runner::new(&on).unwrap(), Runner::new(&off).unwrap());
    let (mut values, mut failures) = (0, 0);
    for name in [
        "div",
        "rem",
        "div_by",
        "rem_by",
        "div_below",
        "rem_below",
        "div_zero",
        "rem_zero",
        "rem_down",
        "any",
    ] {
        for a in EDGES {
            for b in EDGES {
                let got = outcome(&on, name, &[a, b]);
                assert_eq!(got, outcome(&off, name, &[a, b]), "{name}({a}, {b})");
                match got {
                    Ok(_) => values += 1,
                    Err(_) => failures += 1,
                }
            }
        }
    }
    assert!(values > 1000 && failures > 30, "{values} {failures}");
    // The largest numbers, which as signed ones would be negative only one
    // bit further.
    assert_eq!(outcome(&on, "div", &[i64::MAX, 1]), Ok(Some(i64::MAX)));
    assert_eq!(outcome(&on, "rem", &[i64::MAX, i64::MAX]), Ok(Some(0)));
    assert_eq!(outcome(&on, "rem_by", &[i64::MAX, 0]), Ok(Some(2147483647)));
}

#[test]
fn a_number_a_loop_makes_from_itself_stays_in_its_bounds() {
    let src = "
// Stays in 0 to 2^31 - 1: nothing here can overflow.
pub fn draws(n: Int) -> Int {
  var x = 12345
  var t = 0
  for _ in 0..n {
    x = (x * 1103515245 + 12345) % 2147483648
    t = t.wrapping_add(x % 2001 - 1000)
  }
  t
}
// `before` is in bounds a round after `x` is: the product fits.
pub fn follows(n: Int) -> Int {
  var x = 3
  var before = 200
  var t = 0
  for _ in 0..n {
    t = t.wrapping_add(before * 46116860184273879)
    before = x
    x = x * 7 % 100
  }
  t
}
// Begins anywhere, so the first product may overflow.
pub fn from(seed: Int, n: Int) -> Int {
  var x = seed
  for _ in 0..n {
    x = (x * 1103515245 + 12345) % 2147483648
  }
  x
}
// Grows without a bound. (A product by 3 is a multiple of 3, so one more
// fits.)
pub fn grows(n: Int) -> Int {
  var x = 1
  for _ in 0..n {
    x = x * 3 + 1
  }
  x
}
// Grows for more rounds than are followed, to a bound the loop's test gives.
pub fn counts(n: Int) -> Int {
  var x = 0
  var i = 0
  while i < 1000 {
    x = x + i * n
    i = i + 7
  }
  x
}
";
    let (on, off) = (build(src, true), build(src, false));
    assert_eq!(
        checked(&on),
        [
            "counts 46:11 +",
            "counts 46:15 *",
            "from 28:12 *",
            "grows 37:11 *",
        ],
        "the checks kept"
    );
    assert_eq!(unsigned(&on), 3);
    let (on, off) = (Runner::new(&on).unwrap(), Runner::new(&off).unwrap());
    for n in [-1, 0, 1, 2, 3, 4, 5, 39, 40, 41, 1000] {
        for name in ["draws", "follows", "grows", "counts"] {
            assert_eq!(
                outcome(&on, name, &[n]),
                outcome(&off, name, &[n]),
                "{name}({n})"
            );
        }
        for seed in EDGES {
            let args = [seed, n];
            assert_eq!(
                outcome(&on, "from", &args),
                outcome(&off, "from", &args),
                "{args:?}"
            );
        }
    }
    for n in [i64::MAX / 100000, i64::MIN / 100000, i64::MAX, i64::MIN] {
        assert_eq!(
            outcome(&on, "counts", &[n]),
            outcome(&off, "counts", &[n]),
            "counts({n})"
        );
    }
    assert!(outcome(&on, "grows", &[41]).is_err());
}
