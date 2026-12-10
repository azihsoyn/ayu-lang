//! `min` and `max` on a `Float` (SPEC §4) are IEEE 754's, as Wasm's
//! `f64.min` and `f64.max`: a NaN on either side gives NaN, and -0.0 is less
//! than 0.0. The same through a generic `T: Ord`, whose `min` is `Float`'s.

use ayu::{compile, runtime::run};

fn lines(src: &str) -> Vec<String> {
    let wasm = compile(src).unwrap_or_else(|e| panic!("compile error: {e}"));
    let out = run(&wasm, "main", &[], false).unwrap().1.output;
    out.iter().map(|v| v.to_string()).collect()
}

#[test]
fn a_nan_and_the_zeros() {
    let src = r#"
fn lo[T: Ord](a: T, b: T) -> T = a.min(b)
fn hi[T: Ord](a: T, b: T) -> T = a.max(b)

pub fn main() with Stdio {
  let nan = 0.0 / 0.0
  print("${863.5.min(nan)} ${nan.min(863.5)} ${nan.max(1.0)} ${1.0.max(nan)}")
  print("${(0.0).min(-0.0)} ${(-0.0).min(0.0)} ${(0.0).max(-0.0)} ${(-0.0).max(0.0)}")
  print("${lo(2.5, nan)} ${hi(nan, 2.5)} ${lo(0.0, -0.0)} ${hi(-0.0, 0.0)}")
  print("${2.5.min(1.5)} ${2.5.max(1.5)} ${lo(2.5, 1.5)} ${3.min(4)}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "NaN NaN NaN NaN",
            "-0.0 -0.0 0.0 0.0",
            "NaN NaN -0.0 0.0",
            "1.5 2.5 1.5 3",
        ]
    );
}
