//! `x.rotate_right32(n)` and `x.rotate_left32(n)` (SPEC §4): the low 32
//! bits of `x`, as an unsigned 32-bit word, rotated by `n` modulo 32. They
//! never fail, whatever `x` and `n` are, and give what Rust's
//! `u32::rotate_right` and `rotate_left` give, in both builds. The range
//! analysis bounds the result by a word: a sum of two of them is unchecked.
mod common;
use ayu::runtime::{RunOptions, Runner};
use common::{wasm, wasm_no_trace};

const SRC: &str = "
pub fn right(x: Int, n: Int) -> Int = x.rotate_right32(n)
pub fn left(x: Int, n: Int) -> Int = x.rotate_left32(n)
pub fn right7(x: Int) -> Int = x.rotate_right32(7)
pub fn sum(x: Int, y: Int) -> Int = x.rotate_right32(3) + y.rotate_left32(5)
";

const XS: [i64; 10] = [
    0,
    1,
    0x8000_0000,
    0xFFFF_FFFF,
    0x1234_5678,
    0x1_0000_0001,
    -1,
    -0x1234_5678,
    i64::MIN,
    i64::MAX,
];

const NS: [i64; 11] = [0, 1, 7, 31, 32, 33, 64, -1, -31, i64::MIN, i64::MAX];

#[test]
fn rotations_are_rusts_on_the_low_word() {
    for w in [wasm(SRC), wasm_no_trace(SRC)] {
        let r = Runner::new(&w).unwrap();
        let call = |name: &str, args: &[i64]| {
            r.call(name, args, RunOptions::default())
                .unwrap_or_else(|e| panic!("{name}{args:?}: {e}"))
                .0
                .unwrap()
        };
        for &x in &XS {
            let word = x as u32;
            for &n in &NS {
                let k = (n as u32) % 32;
                assert_eq!(
                    call("right", &[x, n]),
                    word.rotate_right(k) as i64,
                    "right({x}, {n})"
                );
                assert_eq!(
                    call("left", &[x, n]),
                    word.rotate_left(k) as i64,
                    "left({x}, {n})"
                );
            }
            assert_eq!(call("right7", &[x]), word.rotate_right(7) as i64);
            for &y in &XS {
                let want = word.rotate_right(3) as i64 + (y as u32).rotate_left(5) as i64;
                assert_eq!(call("sum", &[x, y]), want, "sum({x}, {y})");
            }
        }
    }
}

#[test]
fn a_sum_of_two_words_is_not_checked() {
    let w = wasm_no_trace(SRC);
    let sites = ayu::runtime::sites(&w);
    assert!(
        !sites.iter().any(|s| s.func == "sum"),
        "{:?}",
        sites.iter().map(|s| (&s.func, &s.text)).collect::<Vec<_>>()
    );
}
