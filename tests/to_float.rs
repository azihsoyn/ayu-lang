//! `String.to_float` (SPEC §4): Rust's syntax, rounded as Rust rounds.

use ayu::{compile, runtime::run};

fn wasm(src: &str) -> Vec<u8> {
    let wasm = compile(src).unwrap_or_else(|e| panic!("compile error: {e}"));
    wasmparser::validate(&wasm).expect("generated module must validate");
    wasm
}

fn printed(src: &str) -> Vec<ayu::runtime::Value> {
    run(&wasm(src), "main", &[], false).unwrap().1.output
}

fn lines(src: &str) -> Vec<String> {
    printed(src).iter().map(|v| v.to_string()).collect()
}

/// `s.to_float()` gives the same Float as Rust's `f64::from_str`, which the
/// compiler reads a Float literal with: at ties on the 17th digit, halfway
/// between two Floats written out in full, long mantissas, the least
/// subnormals and random Floats written shortest and to 17 and 25 digits.
#[test]
fn to_float_rounds_as_rust_does() {
    let mut cases: Vec<String> = [
        "9007199254740993",
        "9007199254740995",
        "2.2250738585072011e-308",
        "2.2250738585072012e-308",
        "1.00000000000000011102230246251565404236316680908203125",
        "1.00000000000000011102230246251565404236316680908203126",
        "1.00000000000000011102230246251565404236316680908203124",
        "4.9406564584124654e-324",
        "2.4703282292062327e-324",
        "2.4703282292062328e-324",
        "1.7976931348623157e308",
        "1.7976931348623158e308",
        "123456789012345678901234567890.123456789e-10",
        "0.000000000000000000000000000000000000001234567890123456789",
        "7.038531e-26",
        "8.98846567431158e307",
        "0.1",
        "0.3",
        "1e23",
        "8.589973e9",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    while cases.len() < 400 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let f = f64::from_bits(x >> 1);
        if !f.is_finite() {
            continue;
        }
        cases.push(format!("{f:e}"));
        cases.push(format!("{f:.16e}"));
        cases.push(format!("{f:.24e}"));
    }
    // Up to 18 digits times 10^q, q from -345 to 310: the 18 digits a
    // mantissa holds, which Eisel and Lemire's algorithm reads.
    while cases.len() < 700 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let digits = 1 + (x % 18) as u32;
        let m = (x >> 8) % 10u64.pow(digits);
        let q = ((x >> 40) % 656) as i64 - 345;
        let s = format!("{m}e{q}");
        let f: f64 = s.parse().unwrap();
        if m > 0 && f.is_finite() && f != 0.0 {
            cases.push(s);
        }
    }
    let mut src = String::from("pub fn main() with Stdio {\n");
    for s in &cases {
        // The literal, a Float even without a point.
        let lit = if s.contains(['.', 'e']) {
            s.clone()
        } else {
            format!("{s}.0")
        };
        src.push_str(&format!(
            "  if \"{s}\".to_float() != Some({lit}) || \"-{s}\".to_float() != Some(-{lit}) {{ print(\"{s}\") }}\n"
        ));
    }
    src.push_str("  print(\"done\")\n}\n");
    assert_eq!(lines(&src), ["done"]);
}

/// The text `s.to_float()` reads: Rust's syntax, and nothing around it.
#[test]
fn to_float_reads_rusts_syntax() {
    let src = r#"
pub fn main() with Stdio {
  for s in ["1.5", "-0", "+2", ".5", "5.", "1e3", "1E-3", "1e+3", "007", "inf", "-Infinity", "+INF", "NaN", "1e400", "-1e400", "1e-400"] {
    print("${s} ${s.to_float()}")
  }
  for s in ["", ".", "+", "-", "e5", ".e5", "1e", "1e+", "1.2.3", " 1", "1 ", "1_0", "0x10", "infinit", "nan1", "1f"] {
    if s.to_float() != None { print("read: ${s}") }
  }
}
"#;
    assert_eq!(
        lines(src),
        [
            "1.5 Some(1.5)",
            "-0 Some(-0.0)",
            "+2 Some(2.0)",
            ".5 Some(0.5)",
            "5. Some(5.0)",
            "1e3 Some(1000.0)",
            "1E-3 Some(0.001)",
            "1e+3 Some(1000.0)",
            "007 Some(7.0)",
            "inf Some(inf)",
            "-Infinity Some(-inf)",
            "+INF Some(inf)",
            "NaN Some(NaN)",
            "1e400 Some(inf)",
            "-1e400 Some(-inf)",
            "1e-400 Some(0.0)",
        ]
    );
}

/// The prelude keeps every 14th of the 128-bit powers of five that Eisel
/// and Lemire's algorithm reads, and makes the rest from them
/// (`decimal_five`, private to the prelude, so its functions are copied
/// out of the source here): each of the 651 is the one fast_float's script
/// (`script/table_generation.py`) writes, worked out here in full.
#[test]
fn powers_of_five_are_fast_floats() {
    let prelude = include_str!("../src/prelude/24-reading-numbers.ayu");
    let mut src = String::new();
    for name in [
        "decimal_ult",
        "decimal_mul_high_32",
        "decimal_five",
        "decimal_five_base_hi",
        "decimal_five_base_lo",
        "decimal_five_off",
        "decimal_five_small",
        "decimal_five_near_hi",
    ] {
        let from = prelude
            .find(&format!("\nfn {name}("))
            .unwrap_or_else(|| panic!("the prelude has no `{name}`"));
        let to = from + prelude[from..].find("\n}\n").unwrap() + 3;
        src.push_str(&prelude[from..to]);
    }
    // (One line, so not cut out as the others are.)
    let from = prelude
        .find("\nfn decimal_five_hi(")
        .expect("decimal_five_hi");
    let to = from + 1 + prelude[from + 1..].find("\n\n").unwrap() + 1;
    src.push_str(&prelude[from..to]);
    let mut src = src.replace("decimal_", "copied_");
    src.push_str(
        "pub fn main() with Stdio {\n  for k in 0..651 {\n    print(copied_five_hi(k))\n    print(copied_five(k, false))\n    print(copied_five(k, true))\n  }\n}\n",
    );
    let got = lines(&src);
    assert_eq!(got.len(), 3 * 651);
    for k in 0..651usize {
        let want = fast_float_power(k as i64 - 342);
        let hi = (want >> 64) as u64 as i64;
        let lo = want as u64 as i64;
        assert_eq!(
            (got[3 * k].as_str(), got[3 * k + 1].as_str()),
            (hi.to_string().as_str(), lo.to_string().as_str()),
            "5^{}",
            k as i64 - 342
        );
        // Worked out or read from the table of the near ones: the same.
        assert_eq!(got[3 * k], got[3 * k + 2], "5^{}", k as i64 - 342);
    }
}

/// fast_float's 128 bits of 5^q: 5^q's first 128 bits from q = 0 on;
/// below, 2^b / 5^-q plus one (for a b that puts its first bit at 127, or
/// past it and then cut to 128 bits).
fn fast_float_power(q: i64) -> u128 {
    // A number as 32-bit limbs, the lowest first.
    type Big = Vec<u32>;
    fn bits(a: &Big) -> u32 {
        let top = a.iter().rposition(|&l| l != 0).unwrap();
        top as u32 * 32 + (32 - a[top].leading_zeros())
    }
    fn times(a: &mut Big, m: u32) {
        let mut carry = 0u64;
        for l in a.iter_mut() {
            let p = u64::from(*l) * u64::from(m) + carry;
            *l = p as u32;
            carry = p >> 32;
        }
        if carry > 0 {
            a.push(carry as u32);
        }
    }
    fn bit(a: &Big, i: u32) -> bool {
        a.get((i / 32) as usize)
            .is_some_and(|l| l >> (i % 32) & 1 == 1)
    }
    // The 128 bits of `a` from its bit `from` up.
    fn bits_from(a: &Big, from: i64) -> u128 {
        (0..128).fold(0u128, |v, i| {
            let at = from + i;
            v | (u128::from(at >= 0 && bit(a, at as u32)) << i)
        })
    }
    let mut five: Big = vec![1];
    for _ in 0..q.unsigned_abs() {
        times(&mut five, 5);
    }
    let z = i64::from(bits(&five));
    if q >= 0 {
        return bits_from(&five, z - 128);
    }
    let b = if q >= -27 { z + 127 } else { 2 * z + 128 };
    // 2^b / 5^-q, a bit at a time from the top.
    let mut quotient: Big = vec![0; b as usize / 32 + 2];
    let mut rest: Big = vec![0; five.len() + 1];
    for i in (0..=b).rev() {
        // rest = 2 * rest + (the bit of 2^b at i)
        let mut carry = u32::from(i == b);
        for l in rest.iter_mut() {
            let next = *l >> 31;
            *l = *l << 1 | carry;
            carry = next;
        }
        let at_least = (0..rest.len()).rev().find_map(|j| {
            let f = five.get(j).copied().unwrap_or(0);
            (rest[j] != f).then_some(rest[j] > f)
        });
        if at_least.unwrap_or(true) {
            let mut borrow = 0i64;
            for (j, l) in rest.iter_mut().enumerate() {
                let d = i64::from(*l) - i64::from(five.get(j).copied().unwrap_or(0)) - borrow;
                *l = d.rem_euclid(1 << 32) as u32;
                borrow = i64::from(d < 0);
            }
            quotient[(i / 32) as usize] |= 1 << (i % 32);
        }
    }
    // Plus one, then cut to 128 bits.
    for l in quotient.iter_mut() {
        *l = l.wrapping_add(1);
        if *l != 0 {
            break;
        }
    }
    let n = i64::from(bits(&quotient));
    bits_from(&quotient, (n - 128).max(0))
}
