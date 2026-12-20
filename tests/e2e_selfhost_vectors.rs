//! `map` over Floats or Float32s with a closure of arithmetic runs sixteen
//! bytes at a time in the modules of the compiler written in Ayu, as it does
//! in the Rust compiler's, and gives what that gives.
mod common;
use common::*;

const PROGRAM: &str = r#"
fn floats(n: Int) -> Array[Float] {
  let special = [0.0, -0.0, 1.0 / 0.0, -1.0 / 0.0, 0.0 / 0.0, 5e-324, 1.7976931348623157e308, -2.5]
  var out: Array[Float] = []
  for k in 0..n { out = out.push(if k % 3 == 0 { special.at(k % 8) } else { (k * 7919 % 2001 - 1000).to_float() / 64.0 }) }
  out
}

// (Both zeros print alike in a sum: one over each tells them apart.)
fn shown(xs: Array[Float]) -> String = xs.fold("", fn(all: String, x: Float) -> String { "${all} ${x}/${1.0 / x}" })

fn singles(xs: Array[Float32]) -> String = shown(xs.map(fn(x: Float32) -> Float { x.to_float() }))

pub fn main() with Stdio {
  for n in [0, 1, 2, 3, 4, 5, 7, 8, 9, 17, 50] {
    let xs = floats(n)
    let (p, q) = (n.to_float() - 3.5, 0.1)
    print(shown(xs.map(fn(x: Float) -> Float { x * p + q })))
    print(shown(xs.map(fn(x: Float) -> Float { (x - 1.5) / (x + q) })))
    print(shown(xs.map(fn(x: Float) -> Float { (-x).abs().sqrt() + x.floor() + x.ceil() - x.trunc() * 0.25 })))
    print(shown(xs.map(fn(_x: Float) -> Float { 3.25 })))
    let ys = xs.map(fn(x: Float) -> Float32 { x.to_float32() })
    let (r, t) = (p.to_float32(), q.to_float32())
    print(singles(ys.map(fn(y: Float32) -> Float32 { y * r - t })))
    print(singles(ys.map(fn(y: Float32) -> Float32 { (-y).abs().sqrt() / r + y.floor() + y.ceil() - y.trunc() })))
    // The array is as it was.
    print(shown(xs))
  }
}

pub fn again(n: Int) -> Int {
  var total = 0
  for k in 0..n {
    let xs = floats(300)
    let scale = k.to_float()
    total = total + xs.map(fn(x: Float) -> Float { x * scale + 1.0 }).len()
  }
  total
}
"#;

#[test]
fn each_result_is_the_same() {
    let ours = by_selfhost("vectors", PROGRAM);
    // The loops are there: `f64x2.mul` and `f32x4.mul`.
    for op in [[0xfd, 0xf2, 0x01], [0xfd, 0xe6, 0x01]] {
        assert!(ours.windows(3).any(|w| w == op), "no {op:x?}");
    }
    let said = |wasm: &[u8]| run(wasm, "main", &[], false).unwrap().1.output;
    assert_eq!(said(&ours), said(&wasm_no_trace(PROGRAM)));
}

#[test]
fn the_arrays_are_given_back() {
    let ours = by_selfhost("vectors-again", PROGRAM);
    let (_, small) = run_and_measure(&ours, "again", 20);
    let (total, large) = run_and_measure(&ours, "again", 2000);
    assert_eq!((total, small), (600_000, large));
}
