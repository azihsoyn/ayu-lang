//! `Float32` (SPEC §4): every operation gives the bits a single-precision
//! machine gives (here, Rust's `f32`), on numbers of any bits, the smallest
//! ones, both zeros, the infinities and NaN; its text is the shortest that
//! reads back; and a literal is a `Float32` only where one is expected.
mod common;

/// The module of `src`, whose `bits` and `float` may call what only the
/// prelude may, with trace points or without.
fn compile(src: &str, trace: bool) -> Vec<u8> {
    let typed = ayu::check_with_prelude_fns(src, ayu::Mode::Build, &["bits", "float"])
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

/// A `Float32` goes in and comes out as the bits of the `Float` that is the
/// same number.
const OPS: &str = r#"
fn bits(x: Float) -> Int = x.raw_bits()
fn float(n: Int) -> Float = n.raw_float()
fn single(n: Int) -> Float32 = float(n).to_float32()
fn out(x: Float32) -> Int = bits(x.to_float())
fn flag(b: Bool) -> Int = if b { 1 } else { 0 }

pub fn add(a: Int, b: Int) -> Int = out(single(a) + single(b))
pub fn sub(a: Int, b: Int) -> Int = out(single(a) - single(b))
pub fn mul(a: Int, b: Int) -> Int = out(single(a) * single(b))
pub fn div(a: Int, b: Int) -> Int = out(single(a) / single(b))
pub fn min(a: Int, b: Int) -> Int = out(single(a).min(single(b)))
pub fn max(a: Int, b: Int) -> Int = out(single(a).max(single(b)))
pub fn steps(a: Int, b: Int) -> Int {
  let x = single(a)
  let y = single(b)
  out((x * y + x / y - y) * x)
}
pub fn lt(a: Int, b: Int) -> Int = flag(single(a) < single(b))
pub fn le(a: Int, b: Int) -> Int = flag(single(a) <= single(b))
pub fn gt(a: Int, b: Int) -> Int = flag(single(a) > single(b))
pub fn ge(a: Int, b: Int) -> Int = flag(single(a) >= single(b))
pub fn eq(a: Int, b: Int) -> Int = flag(single(a) == single(b))
pub fn ne(a: Int, b: Int) -> Int = flag(single(a) != single(b))
pub fn compare(a: Int, b: Int) -> Int = single(a).compare(single(b))

pub fn neg(a: Int) -> Int = out(-single(a))
pub fn sqrt(a: Int) -> Int = out(single(a).sqrt())
pub fn abs(a: Int) -> Int = out(single(a).abs())
pub fn floor(a: Int) -> Int = out(single(a).floor())
pub fn ceil(a: Int) -> Int = out(single(a).ceil())
pub fn trunc(a: Int) -> Int = out(single(a).trunc())
pub fn round(a: Int) -> Int = out(single(a).round())
pub fn to_int(a: Int) -> Int = single(a).to_int()
pub fn from_int(n: Int) -> Int = out(n.to_float32())
pub fn from_float(n: Int) -> Int = out(float(n).to_float32())
"#;

struct Draw(u64);

impl Draw {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 11
    }

    /// One in four a special number, one in four of any bits at all, the
    /// others small with a fraction: so sums cancel, products are exact
    /// ties, and results fall among the smallest numbers.
    fn single(&mut self) -> f32 {
        const SPECIAL: [f32; 16] = [
            0.0,
            -0.0,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
            f32::MAX,
            f32::MIN,
            f32::MIN_POSITIVE,
            1.0e-45,
            -1.0e-45,
            1.1754942e-38,
            16777216.0,
            0.5,
            -2.5,
            1.0,
            3.0,
        ];
        match self.next() % 4 {
            0 => SPECIAL[(self.next() % 16) as usize],
            1 => f32::from_bits(self.next() as u32),
            2 => (self.next() % 200_001) as f32 / 64.0 - 1500.0,
            _ => f32::from_bits(self.next() as u32 % 0x0100_0000) * 3.0,
        }
    }
}

fn arg(x: f32) -> i64 {
    f64::from(x).to_bits() as i64
}

/// The bits `out` gives for `x`, a NaN being any NaN.
fn same(got: i64, want: f32, what: &str) {
    let got = f64::from_bits(got as u64);
    if want.is_nan() {
        assert!(got.is_nan(), "{what}: {got} for NaN");
    } else {
        assert_eq!(
            got.to_bits(),
            f64::from(want).to_bits(),
            "{what}: {got:e} for {want:e}"
        );
    }
}

/// `min` and `max` are IEEE 754's (and Wasm's): NaN if either is, and
/// -0.0 below 0.0.
fn least(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() {
        f32::NAN
    } else if a == b {
        if a.is_sign_negative() { a } else { b }
    } else {
        a.min(b)
    }
}

fn most(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() {
        f32::NAN
    } else if a == b {
        if a.is_sign_positive() { a } else { b }
    } else {
        a.max(b)
    }
}

#[test]
fn each_operation_has_the_bits_of_single_precision() {
    for trace in [true, false] {
        let wasm = compile(OPS, trace);
        let mut draw = Draw(if trace { 7 } else { 99 });
        for _ in 0..250 {
            let (a, b) = (draw.single(), draw.single());
            let two: [(&str, f32); 7] = [
                ("add", a + b),
                ("sub", a - b),
                ("mul", a * b),
                ("div", a / b),
                ("min", least(a, b)),
                ("max", most(a, b)),
                ("steps", (a * b + a / b - b) * a),
            ];
            for (name, want) in two {
                let got = call(&wasm, name, &[arg(a), arg(b)]);
                same(got, want, &format!("{name}({a:e}, {b:e})"));
            }
            let order = match a.partial_cmp(&b) {
                Some(std::cmp::Ordering::Less) => -1,
                Some(std::cmp::Ordering::Greater) => 1,
                _ => 0,
            };
            let flags: [(&str, i64); 7] = [
                ("lt", (a < b) as i64),
                ("le", (a <= b) as i64),
                ("gt", (a > b) as i64),
                ("ge", (a >= b) as i64),
                ("eq", (a == b) as i64),
                ("ne", (a != b) as i64),
                ("compare", order),
            ];
            for (name, want) in flags {
                let got = call(&wasm, name, &[arg(a), arg(b)]);
                assert_eq!(got, want, "{name}({a:e}, {b:e})");
            }
            let one: [(&str, f32); 7] = [
                ("neg", -a),
                ("sqrt", a.sqrt()),
                ("abs", a.abs()),
                ("floor", a.floor()),
                ("ceil", a.ceil()),
                ("trunc", a.trunc()),
                ("round", a.round()),
            ];
            for (name, want) in one {
                let got = call(&wasm, name, &[arg(a)]);
                same(got, want, &format!("{name}({a:e})"));
            }
            assert_eq!(call(&wasm, "to_int", &[arg(a)]), a as i64, "to_int({a:e})");
            // An Int is rounded once (by way of a Float, 2^53 + 2^29 + 1
            // would be rounded twice, to another number), and a Float to
            // the nearest.
            let n = (draw.next() as i64)
                .wrapping_mul([1, -1, 4099, 1 << 20][(draw.next() % 4) as usize]);
            same(
                call(&wasm, "from_int", &[n]),
                n as f32,
                &format!("from_int({n})"),
            );
            let wide = f64::from_bits((draw.next() << 11) | (draw.next() % 2048));
            let wide = if draw.next().is_multiple_of(2) {
                wide
            } else {
                f64::from(a) * 1.000_000_01
            };
            same(
                call(&wasm, "from_float", &[wide.to_bits() as i64]),
                wide as f32,
                &format!("from_float({wide:e})"),
            );
        }
        for n in [
            (1 << 53) + (1 << 29) + 1,
            16777217,
            i64::MAX,
            i64::MIN,
            0,
            -16777219,
        ] {
            same(
                call(&wasm, "from_int", &[n]),
                n as f32,
                &format!("from_int({n})"),
            );
        }
    }
}

/// The significant digits of `text`, a number as Ayu writes it.
fn digits(text: &str) -> usize {
    let mantissa = text.split('e').next().unwrap();
    let all: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    all.trim_start_matches('0')
        .trim_end_matches('0')
        .len()
        .max(1)
}

#[test]
fn its_text_is_the_shortest_that_reads_back() {
    let mut draw = Draw(3);
    let mut values: Vec<f32> = vec![
        0.1,
        0.3,
        1.0,
        16777216.0,
        f32::MAX,
        f32::MIN_POSITIVE,
        1.0e-45,
        3.4028233e38,
        9.999999e-6,
        1.0e15,
        123456.79,
        -0.0,
        0.0,
    ];
    while values.len() < 300 {
        let x = draw.single();
        if x.is_finite() {
            values.push(x);
        }
    }
    let list: Vec<String> = values
        .iter()
        .map(|x| match f64::from(*x).to_bits() as i64 {
            i64::MIN => "(-9223372036854775807 - 1)".to_string(),
            n => n.to_string(),
        })
        .collect();
    let src = format!(
        "fn bits(x: Float) -> Int = x.raw_bits()\n\
         fn float(n: Int) -> Float = n.raw_float()\n\
         pub fn main() with Stdio {{\n  for n in [{}] {{\n    print(float(n).to_float32())\n  }}\n\
         \x20 print(float(9221120237041090560).to_float32())\n\
         \x20 print((1.0 / 0.0).to_float32())\n  print((-1.0 / 0.0).to_float32())\n}}\n",
        list.join(", ")
    );
    let out = ayu::runtime::run(&compile(&src, true), "main", &[], false)
        .unwrap_or_else(|e| panic!("{e:#}"))
        .1
        .output;
    let lines: Vec<String> = out.iter().map(|v| v.to_string()).collect();
    assert_eq!(lines.len(), values.len() + 3);
    for (x, text) in values.iter().zip(&lines) {
        let back: f32 = text.parse().unwrap_or_else(|_| panic!("{text} for {x:e}"));
        assert_eq!(back.to_bits(), x.to_bits(), "{text} for {x:e}");
        // Rust's `{:e}` writes the fewest digits that read back.
        assert_eq!(digits(text), digits(&format!("{x:e}")), "{text} for {x:e}");
        assert!(text.contains('.'), "{text} reads as a Float32");
    }
    assert_eq!(&lines[..2], ["0.1", "0.3"]);
    assert_eq!(&lines[values.len()..], ["NaN", "inf", "-inf"]);
}

#[test]
fn a_literal_is_a_float32_where_one_is_expected() {
    let out = common::printed(
        r#"
struct Point { x: Float32, y: Float }

fn half(x: Float32) -> Float32 = x / 2.0
fn twice[T: Add](x: T) -> T = x + x
fn or_one(x: Option[Float32]) -> Float32 = x.unwrap_or(1.0)

fn total(xs: Array[Float32]) -> Float32 {
  var sum: Float32 = 0.0
  for x in xs { sum = sum + x }
  sum
}

pub fn main() with Stdio {
  let a: Float32 = 0.1
  let wide = 0.1 + 0.2
  let narrow = a + 0.2
  print("${wide == 0.3} ${narrow == 0.3}")
  print(a.to_float())
  print(half(3.0))
  print(twice(a))
  print(twice(0.1))
  print(or_one(None) + or_one(Some(0.5)))
  let p = Point { x: 0.1, y: 0.1 }
  print("${p.x.to_float() == p.y} ${p.x.to_float().to_float32() == p.x}")
  print(total([0.1, 0.2, 0.3]))
  let xs: Array[Float32] = [1.5, -2.5]
  print(xs.map(fn(x) { x * 2.0 + 0.5 }).fold(0.0, fn(a, b) { a + b }))
  let scale: Float32 = 3.0
  let scaled = xs.map(fn(x) { x * scale })
  print(scaled.at(1))
  print(if a < 0.2 && -a < 0.0 { a.max(0.25) } else { 0.0 })
  var ys: Array[Float32] = []
  ys = ys.push(16777217.to_float32()).push((1.0 / 3.0).to_float32())
  print("${ys.at(0)} ${ys.at(1)} ${ys.at(1).to_float()}")
  print(1.0e30.to_float32() * 1.0e30)
  assert_eq(a + 0.2, 0.3)
}
"#,
    );
    let lines: Vec<String> = out.iter().map(|v| v.to_string()).collect();
    assert_eq!(
        lines,
        [
            "false true",
            "0.100000001490116",
            "1.5",
            "0.2",
            "0.2",
            "1.5",
            "false true",
            "0.6",
            "-1.0",
            "-7.5",
            "0.25",
            "16777216.0 0.33333334 0.333333343267441",
            "inf",
        ]
    );
}

#[test]
fn nothing_converts_between_the_two_floats_unasked() {
    for (src, want) in [
        (
            "pub fn f(a: Float32, b: Float) -> Float = a + b",
            "expected Float, found Float32",
        ),
        (
            "pub fn f(a: Float32) -> Float = a",
            "expected Float, found Float32",
        ),
        (
            "fn g(x: Float32) -> Float32 = x\npub fn f() -> Float32 { let x = 0.5\n let y = x.sin()\n g(x) }",
            "expected Float32, found Float",
        ),
        (
            "pub fn f(a: Float32) -> Float32 = a + 1",
            "expected Float32, found Int",
        ),
        ("pub fn f() -> Int = 1 + 1.5", "expected Float, found Int"),
        ("pub fn f() -> String = 1.5", "expected String, found Float"),
        (
            "pub fn f(a: Float32) -> Float32 = a % 2.0",
            "`%` works on Int only",
        ),
        (
            "pub fn f(a: Float32) -> Float32 = a.sin()",
            "type Float32 has no method 'sin'; it has to_float(), to_int(), floor(), ceil(), trunc(), sqrt(), abs(), round()",
        ),
    ] {
        let e = common::compile_err(src);
        assert!(e.contains(want), "{src}\n  gave: {e}\n  not: {want}");
    }
}
