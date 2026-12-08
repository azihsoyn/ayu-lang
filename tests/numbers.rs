//! `BigInt` and `Decimal` (SPEC §4), and the operator traits behind their
//! `+`, `-`, `*` and unary `-`. The arithmetic is checked against an oracle
//! written here (decimal digits, schoolbook) on values of many sizes, and
//! division by what it must satisfy: `q * b + r == a`, `|r| < |b|`, and `r`
//! has the sign of `a`.

use ayu::{compile, runtime::run};
use std::cmp::Ordering;

fn output(src: &str) -> Vec<String> {
    let wasm = compile(src).unwrap_or_else(|e| panic!("compile error: {e}"));
    let out = run(&wasm, "main", &[], false).unwrap_or_else(|e| panic!("run: {e}"));
    out.1.output.iter().map(|v| v.to_string()).collect()
}

fn failure(src: &str) -> String {
    let wasm = compile(src).unwrap_or_else(|e| panic!("compile error: {e}"));
    run(&wasm, "main", &[], false)
        .expect_err("expected a failure")
        .to_string()
}

fn compile_err(src: &str) -> String {
    compile(src)
        .expect_err("expected a compile error")
        .to_string()
}

// ---------------------------------------------------------------- oracle

/// A signed integer as decimal digits, least significant first, with no
/// zero at the top (zero has none, and is not negative).
#[derive(Clone, Debug, PartialEq)]
struct Big {
    neg: bool,
    digits: Vec<u8>,
}

impl Big {
    fn parse(s: &str) -> Big {
        let (neg, body) = match s.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, s),
        };
        let digits = body.bytes().rev().map(|b| b - b'0').collect();
        Big::make(neg, digits)
    }

    fn make(neg: bool, mut digits: Vec<u8>) -> Big {
        while digits.last() == Some(&0) {
            digits.pop();
        }
        Big {
            neg: neg && !digits.is_empty(),
            digits,
        }
    }

    fn text(&self) -> String {
        if self.digits.is_empty() {
            return "0".into();
        }
        let mut s = String::new();
        if self.neg {
            s.push('-');
        }
        s.extend(self.digits.iter().rev().map(|d| (b'0' + d) as char));
        s
    }

    fn cmp_mag(a: &[u8], b: &[u8]) -> Ordering {
        a.len()
            .cmp(&b.len())
            .then_with(|| a.iter().rev().cmp(b.iter().rev()))
    }

    fn add_mag(a: &[u8], b: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut carry = 0;
        for i in 0..a.len().max(b.len()) {
            let s = a.get(i).copied().unwrap_or(0) + b.get(i).copied().unwrap_or(0) + carry;
            out.push(s % 10);
            carry = s / 10;
        }
        if carry > 0 {
            out.push(carry);
        }
        out
    }

    /// `a - b` for `a >= b`.
    fn sub_mag(a: &[u8], b: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut borrow = 0i8;
        for (i, &x) in a.iter().enumerate() {
            let mut s = x as i8 - b.get(i).copied().unwrap_or(0) as i8 - borrow;
            borrow = 0;
            if s < 0 {
                s += 10;
                borrow = 1;
            }
            out.push(s as u8);
        }
        out
    }

    fn add(&self, o: &Big) -> Big {
        if self.neg == o.neg {
            return Big::make(self.neg, Big::add_mag(&self.digits, &o.digits));
        }
        match Big::cmp_mag(&self.digits, &o.digits) {
            Ordering::Less => Big::make(o.neg, Big::sub_mag(&o.digits, &self.digits)),
            _ => Big::make(self.neg, Big::sub_mag(&self.digits, &o.digits)),
        }
    }

    fn neg(&self) -> Big {
        Big::make(!self.neg, self.digits.clone())
    }

    fn mul(&self, o: &Big) -> Big {
        let mut acc = vec![0u32; self.digits.len() + o.digits.len() + 1];
        for (i, &x) in self.digits.iter().enumerate() {
            for (j, &y) in o.digits.iter().enumerate() {
                acc[i + j] += x as u32 * y as u32;
            }
        }
        let mut out = Vec::new();
        let mut carry = 0;
        for a in acc {
            let s = a + carry;
            out.push((s % 10) as u8);
            carry = s / 10;
        }
        while carry > 0 {
            out.push((carry % 10) as u8);
            carry /= 10;
        }
        Big::make(self.neg != o.neg, out)
    }

    fn cmp(&self, o: &Big) -> Ordering {
        match (self.neg, o.neg) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => Big::cmp_mag(&self.digits, &o.digits),
            (true, true) => Big::cmp_mag(&o.digits, &self.digits),
        }
    }
}

/// xorshift64*, so that the values are the same on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// A number of `len` digits, often runs of 9s and 0s (which find the
    /// rare corrections of long division), with a random sign.
    fn number(&mut self, len: usize) -> String {
        let mut s = String::new();
        if self.below(2) == 0 {
            s.push('-');
        }
        let style = self.below(4);
        for i in 0..len {
            let d = match style {
                0 => 9,
                1 if i > 0 && self.below(3) > 0 => 0,
                2 if self.below(2) == 0 => 9,
                _ => self.below(10),
            };
            s.push((b'0' + if i == 0 && d == 0 { 1 } else { d as u8 }) as char);
        }
        s
    }
}

const HELPERS: &str = r#"
fn big(s: String) -> BigInt = match BigInt.parse(s) {
  Some(n) => n
  None => BigInt.from(424242)
}

fn dec(s: String) -> Decimal = match Decimal.parse(s) {
  Some(d) => d
  None => Decimal.from(424242)
}
"#;

/// The strings as one Ayu list: a literal split at `|`, as a long list
/// literal would nest as deep as it is long.
fn ayu_list(xs: &[String]) -> String {
    format!("{:?}.split(\"|\")", xs.join("|"))
}

// ---------------------------------------------------------------- BigInt

#[test]
fn bigint_arithmetic_matches_the_oracle() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut pairs: Vec<(String, String)> = Vec::new();
    let edges = [
        "0",
        "1",
        "-1",
        "999999999",
        "1000000000",
        "-1000000000",
        "999999999999999999",
        "1000000000000000000",
        "9223372036854775807",
        "-9223372036854775808",
        "18446744073709551616",
        "340282366920938463463374607431768211456",
    ];
    for a in edges {
        for b in edges {
            pairs.push((a.into(), b.into()));
        }
    }
    for _ in 0..300 {
        let la = 1 + rng.below(120) as usize;
        let short = if rng.below(3) == 0 { 120 } else { 40 };
        let lb = 1 + rng.below(short) as usize;
        pairs.push((rng.number(la), rng.number(lb)));
    }
    let a: Vec<String> = pairs.iter().map(|p| p.0.clone()).collect();
    let b: Vec<String> = pairs.iter().map(|p| p.1.clone()).collect();
    let src = format!(
        r#"{HELPERS}
fn line(a: BigInt, b: BigInt) -> String {{
  let division = if b.is_zero() {{
    "-"
  }} else {{
    let (q, r) = a.div_rem(b)
    "${{q}} ${{r}} ${{a.div_euclid(b)}} ${{a.rem_euclid(b)}}"
  }}
  "${{a}} ${{b}} ${{a + b}} ${{a - b}} ${{a * b}} ${{-a}} ${{a.compare(b)}} ${{a == b}} ${{a < b}} ${{division}}"
}}

pub fn main() with Stdio {{
  let xs = {}.to_array()
  let ys = {}.to_array()
  var i = 0
  while i < xs.len() {{
    print(line(big(xs.at(i)), big(ys.at(i))))
    i = i + 1
  }}
}}
"#,
        ayu_list(&a),
        ayu_list(&b)
    );
    let out = output(&src);
    assert_eq!(out.len(), pairs.len());
    for ((a, b), line) in pairs.iter().zip(&out) {
        let (x, y) = (Big::parse(a), Big::parse(b));
        let f: Vec<&str> = line.split(' ').collect();
        let ctx = format!("a = {a}, b = {b}: {line}");
        assert_eq!(f[0], x.text(), "{ctx}");
        assert_eq!(f[1], y.text(), "{ctx}");
        assert_eq!(f[2], x.add(&y).text(), "sum: {ctx}");
        assert_eq!(f[3], x.add(&y.neg()).text(), "difference: {ctx}");
        assert_eq!(f[4], x.mul(&y).text(), "product: {ctx}");
        assert_eq!(f[5], x.neg().text(), "negation: {ctx}");
        let c = x.cmp(&y);
        assert_eq!(f[6], (c as i8).to_string(), "compare: {ctx}");
        assert_eq!(f[7], (c == Ordering::Equal).to_string(), "{ctx}");
        assert_eq!(f[8], (c == Ordering::Less).to_string(), "{ctx}");
        if y.digits.is_empty() {
            assert_eq!(f[9], "-", "{ctx}");
            continue;
        }
        // Toward zero: q * b + r == a, |r| < |b|, r has the sign of a.
        let (q, r) = (Big::parse(f[9]), Big::parse(f[10]));
        assert_eq!(q.mul(&y).add(&r), x, "q * b + r: {ctx}");
        assert_eq!(
            Big::cmp_mag(&r.digits, &y.digits),
            Ordering::Less,
            "|r| < |b|: {ctx}"
        );
        assert!(r.digits.is_empty() || r.neg == x.neg, "sign of r: {ctx}");
        // Euclidean: the same identity with 0 <= r < |b|.
        let (qe, re) = (Big::parse(f[11]), Big::parse(f[12]));
        assert_eq!(qe.mul(&y).add(&re), x, "euclid q * b + r: {ctx}");
        assert!(!re.neg, "euclid r >= 0: {ctx}");
        assert_eq!(Big::cmp_mag(&re.digits, &y.digits), Ordering::Less, "{ctx}");
    }
}

/// Within 128 bits, against Rust's own `i128` arithmetic too.
#[test]
fn bigint_agrees_with_i128() {
    let mut rng = Rng(12345);
    let mut pairs: Vec<(i128, i128)> = Vec::new();
    for _ in 0..200 {
        let wide = |rng: &mut Rng| -> i128 {
            let bits = rng.below(126) as u32;
            let v = ((rng.next() as u128) << 64 | rng.next() as u128) >> (127 - bits);
            if rng.below(2) == 0 {
                -(v as i128)
            } else {
                v as i128
            }
        };
        let (a, b) = (wide(&mut rng), wide(&mut rng));
        pairs.push((a, if b == 0 { 7 } else { b }));
    }
    let a: Vec<String> = pairs.iter().map(|p| p.0.to_string()).collect();
    let b: Vec<String> = pairs.iter().map(|p| p.1.to_string()).collect();
    let src = format!(
        r#"{HELPERS}
pub fn main() with Stdio {{
  let xs = {}.to_array()
  let ys = {}.to_array()
  var i = 0
  while i < xs.len() {{
    let (a, b) = (big(xs.at(i)), big(ys.at(i)))
    print("${{a + b}} ${{a - b}} ${{a.div(b)}} ${{a.rem(b)}} ${{a.div_euclid(b)}} ${{a.rem_euclid(b)}}")
    i = i + 1
  }}
}}
"#,
        ayu_list(&a),
        ayu_list(&b)
    );
    for ((a, b), line) in pairs.iter().zip(output(&src)) {
        let want = format!(
            "{} {} {} {} {} {}",
            a + b,
            a - b,
            a / b,
            a % b,
            a.div_euclid(*b),
            a.rem_euclid(*b)
        );
        assert_eq!(line, want, "a = {a}, b = {b}");
    }
}

#[test]
fn bigint_parsing_powers_and_conversions() {
    let src = format!(
        r#"{HELPERS}
pub fn main() with Stdio {{
  for s in ["0", "-0", "+7", "007", "-000123", "", "-", "+", "1 ", " 1", "1_000", "12a", "0x10",
            "123456789012345678901234567890123456789012345678901234567890"].to_list() {{
    print("${{BigInt.parse(s)}}")
  }}
  print("${{BigInt.from(2).pow(256)}}")
  print("${{BigInt.from(-3).pow(3)}} ${{BigInt.from(0).pow(0)}} ${{BigInt.from(10).pow(18)}}")
  for s in ["9223372036854775807", "9223372036854775808", "-9223372036854775808", "-9223372036854775809", "0", "-1000000000"] {{
    print("${{big(s).to_int()}}")
  }}
  print("${{BigInt.from(-9223372036854775807 - 1)}} ${{BigInt.from(9223372036854775807)}}")
  print("${{big("-5").abs()}} ${{big("-5").sign()}} ${{big("0").sign()}} ${{big("5").sign()}} ${{big("0").is_zero()}}")
  print("${{-big("0")}} ${{big("5").neg()}} ${{big("3").max(big("-4"))}} ${{big("3").min(big("-4"))}}")
}}
"#
    );
    assert_eq!(
        output(&src),
        [
            "Some(0)",
            "Some(0)",
            "Some(7)",
            "Some(7)",
            "Some(-123)",
            "None",
            "None",
            "None",
            "None",
            "None",
            "None",
            "None",
            "None",
            "Some(123456789012345678901234567890123456789012345678901234567890)",
            "115792089237316195423570985008687907853269984665640564039457584007913129639936",
            "-27 1 1000000000000000000",
            "Some(9223372036854775807)",
            "None",
            "Some(-9223372036854775808)",
            "None",
            "Some(0)",
            "Some(-1000000000)",
            "-9223372036854775808 9223372036854775807",
            "5 -1 0 1 true",
            "0 -5 3 -4",
        ]
    );
}

#[test]
fn bigint_factorial() {
    let src = r#"
fn factorial(n: Int) -> BigInt {
  var acc = BigInt.from(1)
  var i = 2
  while i <= n {
    acc = acc * BigInt.from(i)
    i = i + 1
  }
  acc
}

pub fn main() with Stdio {
  let f = factorial(1000)
  let s = "${f}"
  print("${s.len()} ${s.substring(0, 20)}")
  // 1000! / 998! = 1000 * 999
  print("${f.div(factorial(998))}")
  let d = factorial(998) + BigInt.from(1)
  let (q, r) = f.div_rem(d)
  print("${q * d + r == f && r < d}")
}
"#;
    assert_eq!(output(src), ["2568 40238726007709377354", "999000", "true"]);
}

#[test]
fn bigint_division_by_zero_fails() {
    let src = "pub fn main() -> BigInt = BigInt.from(1).div(BigInt.from(0))";
    let e = failure(src);
    assert!(e.contains("requires !other.is_zero()"), "{e}");
    let e = failure("pub fn main() -> BigInt = BigInt.from(1).pow(-1)");
    assert!(e.contains("requires e >= 0"), "{e}");
}

// ----------------------------------------------------------- the traits

#[test]
fn operators_go_through_traits() {
    let src = r#"
struct Money derives Show { cents: Int }

impl Add for Money { fn add(self, other: Money) -> Money = Money { cents: self.cents + other.cents } }
impl Neg for Money { fn neg(self) -> Money = Money { cents: 0 - self.cents } }

fn sum[T: Add](xs: List[T], zero: T) -> T = xs.fold(zero, fn(acc: T, x: T) -> T { acc + x })

fn square[T: Mul](x: T) -> T = x * x

pub fn main() with Stdio {
  print("${Money { cents: 5 } + Money { cents: 7 }} ${-Money { cents: 3 }}")
  print("${sum([1, 2, 3].to_list(), 0)} ${sum([1.5, 2.25].to_list(), 0.0)} ${sum([BigInt.from(10).pow(20), BigInt.from(1)].to_list(), BigInt.from(0))}")
  print("${square(7)} ${square(BigInt.from(10).pow(10))} ${5.add(3)} ${4.neg()}")
}
"#;
    assert_eq!(
        output(src),
        [
            "Money { cents: 12 } Money { cents: -3 }",
            "6 3.75 100000000000000000001",
            "49 100000000000000000000 8 -4",
        ]
    );
    let e = compile_err("struct M { c: Int }\nfn f(a: M, b: M) -> M = a - b");
    assert!(
        e.contains("`-` needs type M to implement trait 'Sub'; add `impl Sub for M { fn sub(self, other: M) -> M = ... }`"),
        "{e}"
    );
    let e = compile_err("struct M { c: Int }\nfn f(a: M) -> M = -a");
    assert!(
        e.contains("unary `-` needs type M to implement trait 'Neg'"),
        "{e}"
    );
    let e = compile_err("fn f(a: BigInt) -> BigInt = a + 1");
    assert!(e.contains("expected BigInt, found Int"), "{e}");
    let e = compile_err("fn f(a: Decimal, b: BigInt) -> Decimal = a * b");
    assert!(e.contains("expected Decimal, found BigInt"), "{e}");
    let e = compile_err("fn f(a: BigInt, b: BigInt) -> BigInt = a / b");
    assert!(e.contains("expected Int, found BigInt"), "{e}");
    // A program's own trait of the name: the prelude's goes, and the rest stays.
    let src = r#"
trait Add { fn add(self, other: Self) -> Self }
struct V derives Show { x: Int }
impl Add for V { fn add(self, other: V) -> V = V { x: self.x * 10 + other.x } }
pub fn main() with Stdio {
  print("${V { x: 1 } + V { x: 2 }} ${[1, 2, 3].len() + 1} ${BigInt.from(2).pow(70)}")
}
"#;
    assert_eq!(output(src), ["V { x: 12 } 4 1180591620717411303424"]);
}

/// A program may name its own constructors `Up` and `Floor`, and its own
/// `Decimal`: the prelude's stay out of the way.
#[test]
fn prelude_names_stay_out_of_the_way() {
    let src = r#"
enum Dir { Up, Down, Floor, Ceiling }
pub fn main() with Stdio {
  let d = Up
  let x = match Decimal.parse("2.5") { Some(v) => v.round(scale: 0, round: RoundHalfEven), None => Decimal.from(0) }
  print("${x} ${match d { Up => 1, Down => 2, Floor => 3, Ceiling => 4 }}")
}
"#;
    assert_eq!(output(src), ["2 1"]);
    let src = r#"
struct Decimal { units: Int }
pub fn main() with Stdio {
  let d = Decimal { units: 3 }
  print("${d.units} ${BigInt.from(7) * BigInt.from(6)}")
}
"#;
    assert_eq!(output(src), ["3 42"]);
}

// --------------------------------------------------------------- Decimal

#[test]
fn decimal_parsing_and_printing() {
    let cases = [
        ("12.30", "Some(12.30) 2"),
        ("-12.30", "Some(-12.30) 2"),
        ("+0.5", "Some(0.5) 1"),
        ("-0.00", "Some(0.00) 2"),
        ("0", "Some(0) 0"),
        ("007.50", "Some(7.50) 2"),
        ("0.000001", "Some(0.000001) 6"),
        ("1e3", "Some(1000) 0"),
        ("1.5E-3", "Some(0.0015) 4"),
        ("-1.20e1", "Some(-12.0) 1"),
        ("12.5e+1", "Some(125) 0"),
        ("1e-100001", "None -"),
        ("1e100001", "None -"),
        (
            "123456789012345678901234567890.123456789012345678901234567890",
            "Some(123456789012345678901234567890.123456789012345678901234567890) 30",
        ),
        (".5", "None -"),
        ("5.", "None -"),
        ("", "None -"),
        ("-", "None -"),
        ("1e", "None -"),
        ("1e+", "None -"),
        (" 1", "None -"),
        ("1 ", "None -"),
        ("NaN", "None -"),
        ("Infinity", "None -"),
        ("1,5", "None -"),
        ("1_000", "None -"),
        ("--1", "None -"),
    ];
    let inputs: Vec<String> = cases.iter().map(|c| c.0.to_string()).collect();
    let src = format!(
        r#"
pub fn main() with Stdio {{
  for s in {} {{
    let d = Decimal.parse(s)
    let scale = match d {{ Some(x) => "${{x.scale()}}", None => "-" }}
    print("${{d}} ${{scale}}")
  }}
}}
"#,
        ayu_list(&inputs)
    );
    let want: Vec<String> = cases.iter().map(|c| c.1.to_string()).collect();
    assert_eq!(output(&src), want);
}

#[test]
fn decimal_arithmetic_is_exact() {
    let src = format!(
        r#"{HELPERS}
pub fn main() with Stdio {{
  print("${{dec("1.5") + dec("2.25")}} ${{dec("0.1") + dec("0.2")}} ${{dec("1.10") * dec("2.5")}} ${{dec("1") - dec("0.001")}}")
  print("${{dec("-0.5") * dec("0.5")}} ${{-dec("1.20")}} ${{dec("-3.000").abs()}} ${{dec("0.00") * dec("-1")}}")
  print("${{dec("1.0") == dec("1.00")}} ${{dec("1.0").same_representation(dec("1.00"))}} ${{dec("1.00").same_representation(dec("1.00"))}}")
  print("${{dec("-0.00") == dec("0")}} ${{dec("0.1") < dec("0.10000001")}} ${{dec("-2") < dec("-1.5")}} ${{dec("2.50").compare(dec("2.5"))}}")
  print("${{dec("1.500").normalized()}} ${{dec("100").normalized()}} ${{dec("0.000").normalized()}} ${{dec("-20.0").normalized()}}")
  print("${{dec("1.50").rescale(scale: 1)}} ${{dec("1.50").rescale(scale: 0)}} ${{dec("1.5").rescale(scale: 4)}} ${{dec("-7.000").rescale(scale: 0)}}")
  print("${{dec("12.30").coefficient()}} ${{Decimal.new(BigInt.from(-1230), scale: 2)}} ${{Decimal.new(BigInt.from(5), scale: 0)}} ${{dec("-0.1").sign()}}")
  // 0.1 added ten times is exactly 1, as a Float's is not.
  var total = Decimal.from(0)
  var i = 0
  while i < 10 {{
    total = total + dec("0.1")
    i = i + 1
  }}
  print("${{total}} ${{total == Decimal.from(1)}}")
}}
"#
    );
    assert_eq!(
        output(&src),
        [
            "3.75 0.3 2.750 0.999",
            "-0.25 -1.20 3.000 0.00",
            "true false true",
            "true true true 0",
            "1.5 100 0 -20",
            "Some(1.5) None Some(1.5000) Some(-7)",
            "1230 -12.30 5 -1",
            "1.0 true",
        ]
    );
}

/// Every mode on Java's own table (`java.math.RoundingMode`), to scale 0.
#[test]
fn decimal_rounding_modes() {
    let modes = [
        "RoundUp",
        "RoundDown",
        "RoundCeiling",
        "RoundFloor",
        "RoundHalfUp",
        "RoundHalfDown",
        "RoundHalfEven",
    ];
    let table = [
        ("5.5", "6 5 6 5 6 5 6"),
        ("2.5", "3 2 3 2 3 2 2"),
        ("1.6", "2 1 2 1 2 2 2"),
        ("1.1", "2 1 2 1 1 1 1"),
        ("1.0", "1 1 1 1 1 1 1"),
        ("-1.0", "-1 -1 -1 -1 -1 -1 -1"),
        ("-1.1", "-2 -1 -1 -2 -1 -1 -1"),
        ("-1.6", "-2 -1 -1 -2 -2 -2 -2"),
        ("-2.5", "-3 -2 -2 -3 -3 -2 -2"),
        ("-5.5", "-6 -5 -5 -6 -6 -5 -6"),
    ];
    let inputs: Vec<String> = table.iter().map(|t| t.0.to_string()).collect();
    let calls: Vec<String> = modes
        .iter()
        .map(|m| format!("${{d.round(scale: 0, round: {m})}}"))
        .collect();
    let src = format!(
        r#"{HELPERS}
pub fn main() with Stdio {{
  for s in {} {{
    let d = dec(s)
    print("{}")
  }}
  // Ties at the last digit kept, and a value that rounds to zero.
  print("${{dec("0.125").round(scale: 2, round: RoundHalfEven)}} ${{dec("0.135").round(scale: 2, round: RoundHalfEven)}} ${{dec("-0.125").round(scale: 2, round: RoundHalfUp)}} ${{dec("-0.125").round(scale: 2, round: RoundHalfDown)}}")
  print("${{dec("-0.004").round(scale: 2, round: RoundHalfUp)}} ${{dec("-0.004").round(scale: 2, round: RoundFloor)}} ${{dec("0.0050001").round(scale: 2, round: RoundHalfDown)}} ${{dec("2.5").round(scale: 3, round: RoundDown)}}")
  print("${{dec("999.995").round(scale: 2, round: RoundHalfUp)}} ${{dec("-999.995").round(scale: 2, round: RoundHalfEven)}} ${{dec("123456789012345678901.5").round(scale: 0, round: RoundHalfEven)}}")
}}
"#,
        ayu_list(&inputs),
        calls.join(" ")
    );
    let mut want: Vec<String> = table.iter().map(|t| t.1.to_string()).collect();
    want.push("0.12 0.14 -0.13 -0.12".into());
    want.push("0.00 -0.01 0.01 2.500".into());
    want.push("1000.00 -1000.00 123456789012345678902".into());
    assert_eq!(output(&src), want);
}

#[test]
fn decimal_division_says_its_scale_and_rounding() {
    let src = format!(
        r#"{HELPERS}
pub fn main() with Stdio {{
  print("${{dec("7").div(dec("2"), scale: 0, round: RoundHalfEven)}} ${{dec("5").div(dec("2"), scale: 0, round: RoundHalfEven)}} ${{dec("0.07").div(dec("0.7"), scale: 3, round: RoundHalfEven)}} ${{dec("100").div(dec("0.03"), scale: 2, round: RoundHalfUp)}}")
  print("${{dec("1").div(dec("3"), scale: 4, round: RoundHalfEven)}} ${{dec("2").div(dec("3"), scale: 2, round: RoundDown)}} ${{dec("2").div(dec("3"), scale: 2, round: RoundHalfUp)}}")
  print("${{dec("-2").div(dec("3"), scale: 2, round: RoundFloor)}} ${{dec("-2").div(dec("3"), scale: 2, round: RoundCeiling)}} ${{dec("2").div(dec("-3"), scale: 0, round: RoundUp)}}")
  print("${{dec("10.00").div(dec("4"), scale: 1, round: RoundHalfEven)}} ${{dec("1.000").div(dec("0.125"), scale: 0, round: RoundDown)}}")
}}
"#
    );
    assert_eq!(
        output(&src),
        [
            "4 2 0.100 3333.33",
            "0.3333 0.66 0.67",
            "-0.67 -0.66 -1",
            "2.5 8",
        ]
    );
    // No `/`, and no rounding mode that fails: `rescale` refuses to round.
    let e = compile_err("fn f(a: Decimal, b: Decimal) -> Decimal = a / b");
    assert!(e.contains("expected Int, found Decimal"), "{e}");
    let e = failure(
        "pub fn main() -> Decimal = Decimal.from(1).div(Decimal.from(0), scale: 2, round: RoundHalfEven)",
    );
    assert!(e.contains("requires !other.is_zero() && scale >= 0"), "{e}");
    let e = failure(
        "pub fn main() -> Decimal = Decimal.from(1).round(scale: -1, round: RoundHalfEven)",
    );
    assert!(e.contains("requires scale >= 0"), "{e}");
}

/// Money: a price with tax, rounded once at the end, and a total split into
/// shares that add back up.
#[test]
fn decimal_money() {
    let src = format!(
        r#"{HELPERS}
pub fn main() with Stdio {{
  let price = dec("19.99")
  let tax = dec("0.0825")
  let gross = price * dec("3")
  let with_tax = (gross + gross * tax).round(scale: 2, round: RoundHalfEven)
  print("${{gross}} ${{gross * tax}} ${{with_tax}}")
  let share = with_tax.div(Decimal.from(3), scale: 2, round: RoundDown)
  let last = with_tax - share * Decimal.from(2)
  print("${{share}} ${{last}} ${{share + share + last == with_tax}}")
}}
"#
    );
    assert_eq!(output(&src), ["59.97 4.947525 64.92", "21.64 21.64 true"]);
}

/// The costs that a reader of the numbers in the pull request can check:
/// these must finish quickly in a debug build too.
#[test]
fn decimal_sums_many_values() {
    let src = r#"
pub fn main() with Stdio {
  let cent = match Decimal.parse("0.01") { Some(d) => d, None => Decimal.from(0) }
  var total = Decimal.from(0)
  var i = 0
  while i < 100000 {
    total = total + cent
    i = i + 1
  }
  print("${total}")
}
"#;
    assert_eq!(output(src), ["1000.00"]);
}

/// Values in a log are written as strings in its JSON, with every digit.
#[test]
fn bigint_and_decimal_in_logs() {
    let src = format!(
        r#"{HELPERS}
pub fn main() with Log {{
  let amount = dec("12.30")
  let id = big("123456789012345678901234567890")
  log_info(t"paid ${{amount}} for ${{id}}")
}}
"#
    );
    let dir = std::env::temp_dir().join(format!("ayu-numbers-logs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.ayu");
    std::fs::write(&file, src).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("run")
        .arg(&file)
        .current_dir(&dir)
        .env("AYU_NO_CACHE", "1")
        .env_remove("AYU_LOG_LEVEL")
        .env_remove("AYU_LOG_FORMAT")
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains(r#""msg":"paid 12.30 for 123456789012345678901234567890""#)
            && text.contains(r#""amount":"12.30","id":"123456789012345678901234567890""#),
        "{out:?}"
    );
}

/// `numeric` against a real Postgres, when `AYU_DB_TEST_URL` names one: a
/// row gives a `numeric` as its exact text, with every digit of its scale,
/// so it is read into a Decimal exactly; and a Decimal goes back as its
/// text, a parameter the server reads as the column's type.
#[test]
fn decimal_round_trips_postgres_numeric() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let src = format!(
        r#"
import "std/db"
import "std/json"

struct Row derives FromJson {{
  id: Int
  amount: String
}}

fn go() -> Result[(), db.Error] with Db, Stdio {{
  let pool = db.pool(Secret.new("{url}")).max_connections(1).open()?
  let _ = pool.run(t"drop table if exists ayu_numbers")?
  let _ = pool.run(t"create table ayu_numbers (id bigint primary key, amount numeric(38, 10) not null)")?
  let big = match Decimal.parse("1234567890123456789012345678.0123456789") {{ Some(d) => d, None => Decimal.from(0) }}
  let small = match Decimal.parse("-0.0000000001") {{ Some(d) => d, None => Decimal.from(0) }}
  let _ = pool.run(t"insert into ayu_numbers values (1, ${{big.to_string()}}), (2, ${{small.to_string()}}), (3, '12.3')")?
  let rows: Array[Row] = pool.rows(t"select id, amount from ayu_numbers order by id")?
  for r in rows {{
    let d = match Decimal.parse(r.amount) {{ Some(d) => d, None => Decimal.from(-1) }}
    print("${{r.id}} ${{d}} ${{d.scale()}}")
  }}
  let sum: String = pool.one(t"select sum(amount)::text from ayu_numbers")?
  let mine = match Decimal.parse(sum) {{ Some(d) => d, None => Decimal.from(-1) }}
  let expected = big + small + Decimal.new(BigInt.from(123), scale: 1)
  print("${{mine == expected}} ${{mine}}")
  let _ = pool.run(t"drop table ayu_numbers")?
  Ok(())
}}

pub fn main() with Db, Stdio {{
  match go() {{
    Ok(_) => {{}}
    Err(e) => print("${{e}}")
  }}
}}
"#
    );
    assert_eq!(
        output(&src),
        [
            "1 1234567890123456789012345678.0123456789 10",
            "2 -0.0000000001 10",
            "3 12.3000000000 10",
            "true 1234567890123456789012345690.3123456788",
        ]
    );
}
