//! A `match` on an `Int` or a `Char` whose arms are all constants is a
//! table of the values (SPEC §9, "Strings that are compared").

use ayu::{compile, runtime::run};

fn lines(src: &str) -> Vec<String> {
    let wasm = compile(src).unwrap_or_else(|e| panic!("compile error: {e}"));
    wasmparser::validate(&wasm).expect("generated module must validate");
    let printed = run(&wasm, "main", &[], false).unwrap().1.output;
    printed.iter().map(|v| v.to_string()).collect()
}

/// One function to check: a `match` of `keys` to `values` (as written in
/// Ayu) with a last arm, and the same as a chain of `if`, which is no table.
struct Case {
    name: &'static str,
    key: &'static str,
    value: &'static str,
    arms: Vec<(String, String)>,
    /// The last arm's pattern and value, and the same value in terms of `k`.
    last: (&'static str, &'static str, &'static str),
    asked: Vec<String>,
}

impl Case {
    fn source(&self) -> String {
        let arms: String = self
            .arms
            .iter()
            .map(|(k, v)| format!("  {k} => {v}\n"))
            .collect();
        // The first arm for a key is the one taken, as in the `match`.
        let chain: String = self
            .arms
            .iter()
            .map(|(k, v)| format!("  if k == {k} {{ return {v} }}\n"))
            .collect();
        let asked = self.asked.join(", ");
        let (name, key, value) = (self.name, self.key, self.value);
        let (pat, last, last_k) = self.last;
        format!(
            r#"
fn {name}(k: {key}) -> {value} = match k {{
{arms}  {pat} => {last}
}}

fn {name}_slow(k: {key}) -> {value} {{
{chain}  {last_k}
}}

// The table read in the middle of an expression, and in a loop.
fn {name}_check() -> Int {{
  var wrong = 0
  for k in [{asked}] {{
    let found = {name}(k)
    if found != {name}_slow(k) {{
      wrong = wrong + 1
    }}
  }}
  wrong
}}
"#
        )
    }
}

/// The keys asked of a case: each literal, its neighbours, and numbers that
/// differ from a literal only above the low 32 bits.
fn around(keys: &[i64]) -> Vec<String> {
    let mut out: Vec<i64> = Vec::new();
    for k in keys {
        out.extend([*k, k.wrapping_sub(1), k.wrapping_add(1)]);
        out.extend([k.wrapping_add(1 << 32), k.wrapping_sub(1 << 32)]);
    }
    out.extend([0, -1, i64::MAX, i64::MIN + 1, 1 << 40, -(1 << 40)]);
    out.retain(|k| *k != i64::MIN);
    out.iter().map(|k| k.to_string()).collect()
}

#[test]
fn a_match_of_constants_gives_what_trying_the_arms_would() {
    let ints = |keys: &[i64], value: &dyn Fn(usize) -> String| -> Vec<(String, String)> {
        keys.iter()
            .enumerate()
            .map(|(i, k)| (k.to_string(), value(i)))
            .collect()
    };
    // Out of order, with numbers left out between, and one written twice.
    let holes: Vec<i64> = vec![7, -3, 4, 0, 12, 9, -6, 1, 4, 10];
    let run: Vec<i64> = vec![103, 100, 101, 104, 102, 105];
    let top: Vec<i64> = (0..6).map(|i| i64::MAX - i).collect();
    let bottom: Vec<i64> = (1..7).map(|i| i64::MIN + i).collect();
    let letters: Vec<char> = "fhzagxbqk".chars().collect();
    let chars = |value: &dyn Fn(usize) -> String| -> Vec<(String, String)> {
        letters
            .iter()
            .enumerate()
            .map(|(i, c)| (format!("'{c}'"), value(i)))
            .collect()
    };
    let char_keys: Vec<String> = "abcfghkqxyz`{ A\u{e9}\u{3042}\u{10ffff}"
        .chars()
        .map(|c| format!("'{c}'"))
        .chain(["'\\n'".to_string(), "'\\u{0}'".to_string()])
        .collect();
    let cases = [
        Case {
            name: "holes",
            key: "Int",
            value: "Int",
            arms: ints(&holes, &|i| (i as i64 * 1_000_000_007 - 5).to_string()),
            last: ("_", "-77", "-77"),
            asked: around(&holes),
        },
        Case {
            name: "whole",
            key: "Int",
            value: "Int",
            arms: ints(&run, &|i| (i * i).to_string()),
            last: ("n", "n / 2", "k / 2"),
            asked: around(&run),
        },
        Case {
            name: "top",
            key: "Int",
            value: "Int",
            arms: ints(&top, &|i| format!("-{}", i + 1)),
            last: ("_", "5", "5"),
            asked: around(&top),
        },
        Case {
            name: "bottom",
            key: "Int",
            value: "Float",
            arms: ints(&bottom, &|i| format!("{}.25", i as i64 - 3)),
            last: ("_", "-0.5", "-0.5"),
            asked: around(&bottom),
        },
        Case {
            name: "truth",
            key: "Int",
            value: "Bool",
            arms: ints(&holes, &|i| (i % 3 == 0).to_string()),
            last: ("_", "false", "false"),
            asked: around(&holes),
        },
        Case {
            name: "letter",
            key: "Int",
            value: "Char",
            arms: ints(&holes, &|i| format!("'{}'", letters[i % letters.len()])),
            last: ("_", "'?'", "'?'"),
            asked: around(&holes),
        },
        Case {
            name: "rank",
            key: "Char",
            value: "Int",
            arms: chars(&|i| (i as i64 * 31 - 100).to_string()),
            last: ("other", "other.to_int()", "k.to_int()"),
            asked: char_keys.clone(),
        },
        Case {
            name: "vowel",
            key: "Char",
            value: "Bool",
            arms: chars(&|i| (i % 2 == 0).to_string()),
            last: ("_", "true", "true"),
            asked: char_keys.clone(),
        },
    ];
    let mut src: String = cases.iter().map(Case::source).collect();
    let calls: String = cases
        .iter()
        .map(|c| format!("  print(\"{} ${{{}_check()}}\")\n", c.name, c.name))
        .collect();
    // In `rank`, between the letters, `other` binds: the letters are not
    // all there, so that match is tried in turn, as is one with a guard.
    src.push_str(&format!(
        r#"
fn guarded(k: Int) -> Int = match k {{
  0 => 10
  1 if k > 5 => 11
  2 => 12
  3 => 13
  4 => 14
  _ => 1
}}

pub fn main() with Stdio {{
{calls}  print("${{guarded(0)}} ${{guarded(1)}} ${{guarded(2)}} ${{guarded(4)}} ${{guarded(5)}}")
  print("${{holes(4)}} ${{holes(5)}} ${{whole(100)}} ${{whole(99)}} ${{bottom({low})}} ${{letter(7)}}")
}}
"#,
        low = i64::MIN + 2,
    ));
    let mut expected: Vec<String> = cases.iter().map(|c| format!("{} 0", c.name)).collect();
    expected.push("10 1 12 14 1".into());
    // 4 is written twice: the first, at index 2, is taken.
    expected.push(format!("{} -77 1 49 -2.25 f", 2 * 1_000_000_007_i64 - 5));
    assert_eq!(lines(&src), expected);
    assert!(cases.iter().all(|c| c.asked.len() > 18));
}
