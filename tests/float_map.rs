//! `map` over an `Array[Float]` with a closure of Float arithmetic runs two
//! elements an instruction (SPEC §4): for every length, with NaNs of any
//! bits, both zeros, infinities and the smallest numbers among the
//! elements, each result has the bits a loop over single elements gives.
mod common;

/// The module of `src` without trace points (which turn the vector loop
/// off), whose `bits` and `float` may call what only the prelude may.
fn compile(src: &str) -> Vec<u8> {
    let typed = ayu::check_with_prelude_fns(src, ayu::Mode::Build, &["bits", "float"])
        .unwrap_or_else(|e| panic!("compile error: {e}"));
    let wasm = ayu::generate_with(
        &typed,
        ayu::codegen::Options {
            trace: false,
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

const SRC: &str = r#"
fn bits(x: Float) -> Int = x.raw_bits()
fn float(n: Int) -> Float = n.raw_float()

fn draw(state: Int) -> Int = (state * 1103515245 + 12345) % 2147483648

// `n` Floats: one in four a special one (NaNs of several bits and both
// signs, the zeros, the infinities, the smallest and the largest), the
// others of any bits at all or small numbers with a fraction.
fn floats(seed: Int, n: Int) -> Array[Float] {
  let special = [
    float(9221120237041090560), float(-2251799813685248), float(9218868437227405313),
    float(-4503599627370495), 0.0, -0.0, 1.0 / 0.0, -1.0 / 0.0,
    float(1), float(-9223372036854775807), float(9218868437227405311), 0.5, -0.5, 2.5, -1.5, 4.0,
  ]
  var state = seed
  var out: Array[Float] = []
  var k = 0
  while k < n {
    state = draw(state)
    let kind = (state / 65536) % 4
    state = draw(state)
    let a = state
    state = draw(state)
    let b = state
    if kind == 0 {
      out = out.push(special.at((a / 65536) % 16))
    } else if kind == 1 {
      out = out.push(float((a * 4294967296).wrapping_add(b * 3)))
    } else {
      out = out.push((a % 200001 - 100000).to_float() / 64.0)
    }
    k = k + 1
  }
  out
}

fn differ(a: Array[Float], b: Array[Float]) -> Int {
  if a.len() != b.len() {
    return 1000000
  }
  var n = 0
  var i = 0
  while i < a.len() {
    if bits(a.at(i)) != bits(b.at(i)) {
      n = n + 1
    }
    i = i + 1
  }
  n
}

// Each closure through `map`, and the same arithmetic in a loop that takes
// one element at a time: how many results differ in any bit.
pub fn against_a_loop(seed: Int, n: Int) -> Int {
  let xs = floats(seed, n)
  let k = floats(seed + 7, 3)
  let (p, q, r) = (k.at(0), k.at(1), k.at(2))
  var wrong = 0

  var want: Array[Float] = []
  for x in xs { want = want.push(x * p + q) }
  wrong = wrong + differ(xs.map(fn(x: Float) -> Float { x * p + q }), want)

  want = []
  for x in xs { want = want.push((x - 1.5) / (x + r)) }
  wrong = wrong + differ(xs.map(fn(x: Float) -> Float { (x - 1.5) / (x + r) }), want)

  want = []
  for x in xs { want = want.push((-x).abs().sqrt() * q) }
  wrong = wrong + differ(xs.map(fn(x: Float) -> Float { (-x).abs().sqrt() * q }), want)

  want = []
  for x in xs { want = want.push(x.floor() + x.ceil() - x.trunc() * 0.25) }
  wrong = wrong + differ(xs.map(fn(x: Float) -> Float { x.floor() + x.ceil() - x.trunc() * 0.25 }), want)

  want = []
  for x in xs { want = want.push(x * x * x - p / x) }
  wrong = wrong + differ(xs.map(fn(x: Float) -> Float { x * x * x - p / x }), want)

  want = []
  for x in xs { want = want.push(3.25) }
  wrong = wrong + differ(xs.map(fn(x: Float) -> Float { 3.25 }), want)

  // The array is as it was, and can be mapped again.
  wrong + differ(xs, floats(seed, n)) + differ(xs.map(fn(x: Float) -> Float { -x }).map(fn(x: Float) -> Float { -x }), xs)
}

// Arrays mapped and dropped `n` times, with a closure that captured.
pub fn again(n: Int) -> Int {
  var total = 0
  var k = 0
  while k < n {
    let xs = floats(k, 300)
    let scale = k.to_float()
    let ys = xs.map(fn(x: Float) -> Float { x * scale + 1.0 })
    total = total + ys.len() + xs.len()
    k = k + 1
  }
  total
}
"#;

#[test]
fn each_result_has_the_bits_of_a_loop() {
    let wasm = compile(SRC);
    // The vector loop is in the module: the test compares what it means to.
    // (`f64x2.mul` is the bytes fd f2 01.)
    assert!(
        wasm.windows(3).any(|w| w == [0xfd, 0xf2, 0x01]),
        "no vector loop in the module"
    );
    for n in [0, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 100, 1001] {
        for seed in [1, 50, 999] {
            assert_eq!(
                call(&wasm, "against_a_loop", &[seed, n]),
                0,
                "{n} elements, seed {seed}"
            );
        }
    }
}

#[test]
fn the_arrays_and_the_closure_are_given_back() {
    let wasm = compile(SRC);
    let (small, pages_small) = common::run_and_measure(&wasm, "again", 20);
    let (large, pages_large) = common::run_and_measure(&wasm, "again", 4000);
    assert!(small > 0 && large > small);
    assert_eq!(pages_small, pages_large, "memory grew with the rounds");
}

/// The same over an `Array[Float32]`, four elements an instruction. A
/// Float32's bits are read as those of the Float that is the same number,
/// so a NaN is any NaN here.
const SINGLE: &str = r#"
fn bits(x: Float) -> Int = x.raw_bits()
fn float(n: Int) -> Float = n.raw_float()
fn same(a: Float32, b: Float32) -> Bool = if a != a { b != b } else { bits(a.to_float()) == bits(b.to_float()) }

fn draw(state: Int) -> Int = (state * 1103515245 + 12345) % 2147483648

// `n` Float32s: one in four a special one (NaN, the zeros, the infinities,
// the smallest and the largest), one in four among the smallest numbers,
// the others small with a fraction.
fn singles(seed: Int, n: Int) -> Array[Float32] {
  let special: Array[Float32] = [
    (0.0 / 0.0).to_float32(), 0.0, -0.0, (1.0 / 0.0).to_float32(), (-1.0 / 0.0).to_float32(),
    1.0e-45, -1.0e-45, 3.4028235e38, -3.4028235e38, 1.1754944e-38, 0.5, -0.5, 2.5, -1.5, 4.0, 16777216.0,
  ]
  var state = seed
  var out: Array[Float32] = []
  var k = 0
  while k < n {
    state = draw(state)
    let kind = (state / 65536) % 4
    state = draw(state)
    let a = state
    if kind == 0 {
      out = out.push(special.at((a / 65536) % 16))
    } else if kind == 1 {
      out = out.push((a % 4001 - 2000).to_float32() * 1.0e-42)
    } else {
      out = out.push((a % 200001 - 100000).to_float32() / 64.0)
    }
    k = k + 1
  }
  out
}

fn differ(a: Array[Float32], b: Array[Float32]) -> Int {
  if a.len() != b.len() {
    return 1000000
  }
  var n = 0
  var i = 0
  while i < a.len() {
    if !same(a.at(i), b.at(i)) {
      n = n + 1
    }
    i = i + 1
  }
  n
}

pub fn against_a_loop(seed: Int, n: Int) -> Int {
  let xs = singles(seed, n)
  let k = singles(seed + 7, 3)
  let (p, q, r) = (k.at(0), k.at(1), k.at(2))
  var wrong = 0

  var want: Array[Float32] = []
  for x in xs { want = want.push(x * p + q) }
  wrong = wrong + differ(xs.map(fn(x: Float32) -> Float32 { x * p + q }), want)

  want = []
  for x in xs { want = want.push((x - 1.5) / (x + r)) }
  wrong = wrong + differ(xs.map(fn(x: Float32) -> Float32 { (x - 1.5) / (x + r) }), want)

  want = []
  for x in xs { want = want.push((-x).abs().sqrt() * q) }
  wrong = wrong + differ(xs.map(fn(x: Float32) -> Float32 { (-x).abs().sqrt() * q }), want)

  want = []
  for x in xs { want = want.push(x.floor() + x.ceil() - x.trunc() * 0.25) }
  wrong = wrong + differ(xs.map(fn(x: Float32) -> Float32 { x.floor() + x.ceil() - x.trunc() * 0.25 }), want)

  want = []
  for x in xs { want = want.push(x * x * x - p / x + 0.1) }
  wrong = wrong + differ(xs.map(fn(x: Float32) -> Float32 { x * x * x - p / x + 0.1 }), want)

  want = []
  for x in xs { want = want.push(3.25) }
  wrong = wrong + differ(xs.map(fn(x: Float32) -> Float32 { 3.25 }), want)

  // Without the types written: the literal is a Float32 by the element.
  want = []
  for x in xs { want = want.push(x * 0.1) }
  wrong = wrong + differ(xs.map(fn(x) { x * 0.1 }), want)

  // The array is as it was, and can be mapped again.
  wrong + differ(xs, singles(seed, n)) + differ(xs.map(fn(x: Float32) -> Float32 { -x }).map(fn(x: Float32) -> Float32 { -x }), xs)
}

pub fn again(n: Int) -> Int {
  var total = 0
  var k = 0
  while k < n {
    let xs = singles(k, 300)
    let scale = k.to_float32()
    let ys = xs.map(fn(x: Float32) -> Float32 { x * scale + 1.0 })
    total = total + ys.len() + xs.len()
    k = k + 1
  }
  total
}
"#;

#[test]
fn each_float32_result_has_the_bits_of_a_loop() {
    let wasm = compile(SINGLE);
    // (`f32x4.mul` is the bytes fd e6 01.)
    assert!(
        wasm.windows(3).any(|w| w == [0xfd, 0xe6, 0x01]),
        "no vector loop in the module"
    );
    for n in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 15, 16, 17, 18, 19, 100, 1001] {
        for seed in [1, 50, 999] {
            assert_eq!(
                call(&wasm, "against_a_loop", &[seed, n]),
                0,
                "{n} elements, seed {seed}"
            );
        }
    }
}

#[test]
fn the_float32_arrays_and_the_closure_are_given_back() {
    let wasm = compile(SINGLE);
    let (small, pages_small) = common::run_and_measure(&wasm, "again", 20);
    let (large, pages_large) = common::run_and_measure(&wasm, "again", 4000);
    assert!(small > 0 && large > small);
    assert_eq!(pages_small, pages_large, "memory grew with the rounds");
}
