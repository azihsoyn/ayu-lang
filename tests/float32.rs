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
    // Near each power of ten, where the number of digits before the point
    // and the way the text is found change; and few digits, as people write.
    for k in -6..15 {
        let ten: f32 = format!("1e{k}").parse().unwrap();
        values.extend((0..5).map(|d| f32::from_bits(ten.to_bits() - 2 + d)));
    }
    for _ in 0..200 {
        let places = 10f32.powi((draw.next() % 7) as i32);
        values.push((draw.next() % 1_000_000) as f32 / places);
    }
    let some = values.len() + 300;
    while values.len() < some {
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

/// An `Array[Float32]` has four bytes an element (SPEC §4): every way of
/// making, growing, sharing and changing one gives the elements the same
/// steps give an `Array[Float]`.
#[test]
fn an_array_of_float32_does_what_an_array_of_float_does() {
    const SRC: &str = r#"
fn same(a: Array[Float32], b: Array[Float]) -> Int {
  if a.len() != b.len() { return 1 }
  var i = 0
  while i < a.len() {
    if a.at(i).to_float() != b.at(i) { return 1 }
    i = i + 1
  }
  0
}

pub fn steps(n: Int) -> Int {
  var a: Array[Float32] = []
  var b: Array[Float] = []
  var bad = 0
  var i = 0
  while i < n {
    let x = (i * 37 % 101).to_float32() / 4.0 - 3.0
    a = a.push(x)
    b = b.push(x.to_float())
    i = i + 1
  }
  bad = bad + same(a, b)
  // Shared, then changed: the first keeps its elements.
  let a0 = a
  let b0 = b
  i = 0
  while i < n {
    if i % 3 == 0 {
      a = a.set(i, a.at(i) * 0.5 + 1.25)
      b = b.set(i, b.at(i) * 0.5 + 1.25)
    }
    i = i + 1
  }
  bad = bad + same(a, b) + same(a0, b0)
  bad = bad + same(a.reverse(), b.reverse())
  bad = bad + same(a.zip(a0).map(fn(p) { p.0 - p.1 }), b.zip(b0).map(fn(p) { p.0 - p.1 }))
  bad = bad + same(a.to_list().to_array(), b.to_list().to_array())
  bad = bad + same(a.map(fn(x) { x * 1.5 - 0.25 }), b.map(fn(x) { x * 1.5 - 0.25 }))
  bad = bad + same(a.filter(fn(x) { x > 0.0 }), b.filter(fn(x) { x > 0.0 }))
  bad = bad + same(a.sort(), b.sort())
  bad = bad + same(Array.filled(n, 2.5), Array.filled(n, 2.5))
  bad = bad + same([0.1, -0.0, 3.5, 1.0e30], [0.1.to_float32().to_float(), -0.0, 3.5, 1.0e30.to_float32().to_float()])
  var sum: Float32 = 0.0
  var wide = 0.0
  for x in a { sum = sum + x }
  for x in b { wide = wide + x }
  if sum.to_float() != wide { bad = bad + 1 }
  while a.len() > 0 {
    let last = match a.last() { Some(x) => x.to_float(), None => 0.0 }
    let other = match b.last() { Some(x) => x, None => 1.0 }
    if last != other { bad = bad + 1 }
    a = a.pop()
    b = b.pop()
  }
  bad
}
"#;
    for trace in [true, false] {
        let wasm = compile(SRC, trace);
        for n in [0, 1, 2, 3, 5, 8, 16, 17, 100, 1000] {
            assert_eq!(call(&wasm, "steps", &[n]), 0, "{n} elements, trace {trace}");
        }
    }
}

/// A `Float32` wherever a value goes: a field, a variant, a tuple, an
/// `Option`, a closure's captured variable, a generic function, a `match`,
/// a task's argument and result, and a channel.
#[test]
fn a_float32_goes_wherever_a_value_goes() {
    let out = common::printed(
        r#"
struct Pair { a: Float32, n: Int, b: Float32 }
enum Shape { Dot, Circle(Float32), Box(Float32, Float32) }

fn area(s: Shape) -> Float32 = match s {
  Dot => 0.0,
  Circle(r) => r * r * 3.0,
  Box(w, h) => w * h,
}

fn first[T](xs: Array[T], or: T) -> T = match xs.get(0) { Some(x) => x, None => or }
fn halve(x: Float32) -> Float32 = x / 2.0
fn both(x: Float32) -> (Float32, Float) = (x, x.to_float())

pub fn main() with Stdio, Spawn {
  let p = Pair { a: 0.1, n: 7, b: -2.5 }
  print("${p.a} ${p.n} ${p.b}")
  let q = Pair { a: p.a + 0.2, n: p.n, b: p.b }
  print("${q.a} ${q.b}")
  print(area(Circle(0.5)) + area(Box(1.5, 2.0)) + area(Dot))
  print(first([], 0.25) + first([0.5], 9.0))
  let (x, y) = both(0.1)
  print("${x} ${y}")
  let k: Float32 = 3.0
  let scale = fn(v: Float32) -> Float32 { v * k }
  print(scale(1.5))
  let t = spawn halve(5.0)
  print(t.join().unwrap_or(0.0))
  let ch: Chan[Float32] = chan(2)
  let sent = ch.send(0.3).is_ok() && ch.send(-0.0).is_ok()
  print("${sent} ${ch.recv().unwrap_or(9.0)} ${ch.recv().unwrap_or(9.0)}")
  let xs: List[Float32] = [0.5, 1.5].to_list()
  print(xs.fold(0.0, fn(a, b) { a + b }))
  var m: Map[String, Float32] = Map.new()
  m = m.insert("a", 0.7)
  print(m.get("a").unwrap_or(0.0))
  print(if p.a < 0.2 { "below" } else { "not below" })
}
"#,
    );
    let lines: Vec<String> = out.iter().map(|v| v.to_string()).collect();
    assert_eq!(
        lines,
        [
            "0.1 7 -2.5",
            "0.3 -2.5",
            "3.75",
            "0.75",
            "0.1 0.100000001490116",
            "4.5",
            "2.5",
            "true 0.3 -0.0",
            "2.0",
            "0.7",
            "below",
        ]
    );
}

#[test]
fn a_million_float32_take_half_the_memory_of_a_million_floats() {
    let pages = |ty: &str| {
        let src = format!(
            "pub fn fill(n: Int) -> Int {{\n  var a: Array[{ty}] = []\n  var i = 0\n  \
             while i < n {{\n    a = a.push(0.5)\n    i = i + 1\n  }}\n  a.len()\n}}\n"
        );
        let (len, pages) = common::run_and_measure(&compile(&src, false), "fill", 1_000_000);
        assert_eq!(len, 1_000_000);
        pages
    };
    let (single, double) = (pages("Float32"), pages("Float"));
    // 64 KiB a page: four and eight megabytes of elements, and what a
    // growing array leaves behind.
    assert!(
        single * 10 < double * 6 && single >= 61,
        "{single} pages for Float32, {double} for Float"
    );
}

/// `m` written out in full: every digit of the Float, with no exponent.
fn in_full(m: f64) -> String {
    let text = format!("{m:.1100}");
    text.trim_end_matches('0').to_string()
}

/// `s.to_float32()` gives the Float32 Rust's `f32::from_str` gives: the
/// nearest to the number written, also where the nearest Float to it lies
/// exactly halfway between two Float32s and the number does not.
#[test]
fn text_is_read_as_the_nearest_float32() {
    let mut draw = Draw(11);
    let mut texts: Vec<String> = [
        "0.1",
        "16777217",
        "16777217.0000000001",
        "16777216.9999999999",
        "1e-45",
        "7e-46",
        "7.006492321624085e-46",
        "7.0064923216240853547e-46",
        "7.0064923216240853546e-46",
        "3.4028235677973366e38",
        "3.4028235677973367e38",
        "3.4028236e38",
        "1e39",
        "-1e39",
        "0",
        "-0",
        "0.0e10",
        "5.",
        ".5",
        "+2.5",
        "1E3",
        "inf",
        "-Infinity",
        "nan",
        "",
        "abc",
        "1e",
        "1.5x",
        " 1",
        "1_0",
        "0x10",
        "1.17549435e-38",
        "1.1754942e-38",
        "1.1754943508222875e-38",
        "1.4e-45",
        "2.1e-45",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for _ in 0..150 {
        // Halfway between a Float32 and the next: written in full (a tie),
        // a hair above, as the shortest text of that Float (on either
        // side), and a hair below.
        let x = loop {
            let x = draw.single().abs();
            if x.is_finite() {
                break x;
            }
        };
        let next = f32::from_bits(x.to_bits() + 1);
        let half = (f64::from(x) + f64::from(next)) / 2.0;
        if !half.is_finite() || half == 0.0 {
            continue;
        }
        let full = in_full(half);
        texts.push(full.clone());
        texts.push(format!("{full}1"));
        texts.push(format!("-{full}0001"));
        texts.push(format!("{half:e}"));
        texts.push(format!("{}49999", &full[..full.len() - 1]));
        // And numbers of no special kind.
        let any = draw.single();
        texts.push(format!("{any:e}"));
        texts.push(format!("{}", f64::from(any) * 1.000_000_3));
        texts.push(format!(
            "{}e{}",
            draw.next() % 100_000_000_000,
            draw.next() % 80
        ));
        texts.push(format!(
            "0.{:011}e-{}",
            draw.next() % 100_000_000_000,
            draw.next() % 50
        ));
    }
    let list: Vec<String> = texts.iter().map(|t| format!("\"{t}\"")).collect();
    let src = format!(
        "fn bits(x: Float) -> Int = x.raw_bits()\n\
         pub fn main() with Stdio {{\n  for t in [{}] {{\n    match t.to_float32() {{\n      \
         Some(x) => print(if x != x {{ 1 }} else {{ bits(x.to_float()) }})\n      None => print(2)\n    }}\n  }}\n}}\n",
        list.join(", ")
    );
    let out = ayu::runtime::run(&compile(&src, true), "main", &[], false)
        .unwrap_or_else(|e| panic!("{e:#}"))
        .1
        .output;
    assert_eq!(out.len(), texts.len());
    for (text, got) in texts.iter().zip(&out) {
        let want = match text.parse::<f32>() {
            Ok(x) if x.is_nan() => 1,
            Ok(x) => f64::from(x).to_bits() as i64,
            Err(_) => 2,
        };
        assert_eq!(got.to_string(), want.to_string(), "{text:?}");
    }
}

#[test]
fn json_writes_the_digits_it_shows_and_reads_the_nearest() {
    let out = common::printed(
        r#"
import "std/json"

struct Embedding derives Json, Eq { id: Int, vector: Array[Float32], norm: Float32 }

fn embedding(text: String) -> Result[Embedding, json.Error] = json.read(text)
fn numbers(text: String) -> Result[Array[Float32], json.Error] = json.read(text)

pub fn main() with Stdio {
  let a = Embedding { id: 1, vector: [0.1, -2.5, 16777216.0, 1.0e-45, 3.4028235e38, -0.0], norm: 0.3 }
  let text = json.write(a)
  print(text)
  match embedding(text) {
    Ok(b) => print("${a == b}")
    Err(e) => print(e.to_string())
  }
  match embedding("{\"id\":2,\"vector\":[],\"norm\":1e39}") {
    Ok(_) => print("read")
    Err(e) => print(e.to_string())
  }
  match numbers("[1, 0.1, 16777217, 0.30000001192092896]") {
    Ok(b) => print(b.map(fn(x) { x.to_string() }).join(" "))
    Err(e) => print(e.to_string())
  }
  match numbers("[\"0.1\"]") {
    Ok(_) => print("read")
    Err(e) => print(e.to_string())
  }
}
"#,
    );
    let lines: Vec<String> = out.iter().map(|v| v.to_string()).collect();
    assert_eq!(
        lines,
        [
            r#"{"id":1,"vector":[0.1,-2.5,16777216.0,1.0e-45,3.4028235e38,-0.0],"norm":0.3}"#,
            "true",
            "norm: the number is too large for a Float32",
            "1.0 0.1 16777216.0 0.3",
            "[0]: expected a number, found a String",
        ]
    );
}
