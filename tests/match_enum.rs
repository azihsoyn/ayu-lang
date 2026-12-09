//! A `match` on an enum with many arms starts at the arm its tag names
//! (SPEC §9), and takes the arm that trying them in turn would.

use ayu::{compile, runtime::run};

fn lines(src: &str) -> Vec<String> {
    let wasm = compile(src).unwrap_or_else(|e| panic!("compile error: {e}"));
    wasmparser::validate(&wasm).expect("generated module must validate");
    let printed = run(&wasm, "main", &[], false).unwrap().1.output;
    printed.iter().map(|v| v.to_string()).collect()
}

/// The variants: every third carries an `Int`, every seventh a `String`
/// and an `Int`, the others nothing.
const VARIANTS: usize = 45;

fn kind(i: usize) -> u8 {
    if i % 7 == 5 {
        2
    } else if i.is_multiple_of(3) {
        1
    } else {
        0
    }
}

/// What `pick` gives for variant `i` made with the number `n`, as the arms
/// below say, tried in the order written.
fn expected(i: usize, n: i64) -> i64 {
    // Variants 40 and up have no arm of their own.
    if i >= 40 {
        return -1;
    }
    match kind(i) {
        // `V(0)` before `V(x)`; variant 9 has a guard before its plain arm.
        1 if n == 0 => 1000 + i as i64,
        1 if i == 9 && n > 50 => -9,
        1 => n + i as i64,
        // The text is "t" and the number, so its length is 1 + the digits.
        2 => n.to_string().len() as i64 + 1 + n * 2,
        _ => (i * 7919 % 1000) as i64,
    }
}

#[test]
fn a_match_on_many_variants_takes_the_arm_trying_them_in_turn_would() {
    let variants: String = (0..VARIANTS)
        .map(|i| match kind(i) {
            1 => format!("  V{i}(Int)\n"),
            2 => format!("  V{i}(String, Int)\n"),
            _ => format!("  V{i}\n"),
        })
        .collect();
    // Arms out of the variants' order, and for a variant with a number the
    // one for 0 first.
    let order: Vec<usize> = (0..40).map(|i| i * 7 % 40).collect();
    let mut arms = String::new();
    for &i in &order {
        match kind(i) {
            1 => {
                arms += &format!("  V{i}(0) => {}\n", 1000 + i);
                if i == 9 {
                    arms += "  V9(x) if x > 50 => -9\n";
                }
                arms += &format!("  V{i}(x) => x + {i}\n");
            }
            2 => arms += &format!("  V{i}(text, x) => text.len() + x * 2\n"),
            _ => arms += &format!("  V{i} => {}\n", i * 7919 % 1000),
        }
    }
    let make: String = (0..VARIANTS)
        .map(|i| match kind(i) {
            1 => format!("  if i == {i} {{ return V{i}(n) }}\n"),
            2 => format!("  if i == {i} {{ return V{i}(\"t${{n}}\", n) }}\n"),
            _ => format!("  if i == {i} {{ return V{i} }}\n"),
        })
        .collect();
    let src = format!(
        r#"
enum Kind {{
{variants}}}

fn pick(k: Kind) -> Int = match k {{
{arms}  _ => -1
}}

// The same arms where the value is still read after the match.
fn twice(k: Kind) -> Int {{
  let first = match k {{
{arms}    _ => -1
  }}
  first + pick(k)
}}

fn make(i: Int, n: Int) -> Kind {{
{make}  V1
}}

pub fn main() with Stdio {{
  for i in 0..{VARIANTS} {{
    var line = ""
    for n in [0, 1, 7, 51, 123456] {{
      line = line + "${{pick(make(i, n))}} ${{twice(make(i, n))}} "
    }}
    print(line)
  }}
}}
"#
    );
    let out = lines(&src);
    assert_eq!(out.len(), VARIANTS);
    for (i, line) in out.iter().enumerate() {
        let want: String = [0, 1, 7, 51, 123456]
            .iter()
            .map(|n| format!("{} {} ", expected(i, *n), 2 * expected(i, *n)))
            .collect();
        assert_eq!(*line, want, "variant {i}");
    }
}
