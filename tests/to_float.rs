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
