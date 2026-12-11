//! `String.replace` and `Array.sort` / `sort_by` (SPEC §4).

use ayu::{compile, runtime::run};

fn lines(src: &str) -> Vec<String> {
    let wasm = compile(src).unwrap_or_else(|e| panic!("compile error: {e}"));
    run(&wasm, "main", &[], false)
        .unwrap()
        .1
        .output
        .iter()
        .map(|v| v.to_string())
        .collect()
}

#[test]
fn replace_takes_every_occurrence_left_to_right() {
    let src = r#"
pub fn main() with Stdio {
  print("a.b.c".replace(".", "/"))
  print("aaa".replace("aa", "b"))
  print("abc".replace("", "x"))
  print("abc".replace("z", "x"))
  print("héllo héllo".replace("é", "e"))
  print("--".replace("-", "--"))
  print("x".replace("x", ""))
}
"#;
    assert_eq!(
        lines(src),
        ["a/b/c", "ba", "abc", "abc", "hello hello", "----", ""]
    );
}

#[test]
fn sort_by_is_stable() {
    let src = r#"
struct P { name: String, age: Int }

pub fn main() with Stdio {
  let ps = [P { name: "a", age: 30 }, P { name: "b", age: 20 }, P { name: "c", age: 30 }, P { name: "d", age: 20 }]
  let by_age = ps.sort_by(fn(x: P, y: P) -> Int { x.age.compare(y.age) })
  print("${by_age.map(fn(p: P) -> String { p.name })}")
  print("${["pear", "apple", "fig", "Apple"].sort()}")
  let empty: Array[Int] = []
  print("${empty.sort()} ${[1].sort()}")
  print("${[3, 1, 2].sort_by(fn(x: Int, y: Int) -> Int { y.compare(x) })}")
}
"#;
    assert_eq!(
        lines(src),
        [
            r#"["b", "d", "a", "c"]"#,
            r#"["Apple", "apple", "fig", "pear"]"#,
            "[] [1]",
            "[3, 2, 1]"
        ]
    );
}

/// Arrays of every length up to 70, from a fixed pseudo-random sequence with
/// many repeats, come out as Rust's sort orders them.
#[test]
fn sort_agrees_with_rust() {
    let mut seed: u64 = 0x9e3779b97f4a7c15;
    let mut cases = Vec::new();
    for n in 0..70 {
        let xs: Vec<i64> = (0..n)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % 23) as i64 - 11
            })
            .collect();
        cases.push(xs);
    }
    let body: String = cases
        .iter()
        .map(|xs| {
            let items: Vec<String> = xs.iter().map(|x| x.to_string()).collect();
            let typed = if xs.is_empty() { ": Array[Int]" } else { "" };
            format!(
                "  let a{} = [{}]\n  print(\"${{a{}.sort()}}\")\n",
                xs.len(),
                items.join(", "),
                xs.len()
            )
            .replace(
                &format!("let a{}", xs.len()),
                &format!("let a{}{typed}", xs.len()),
            )
        })
        .collect();
    let src = format!("pub fn main() with Stdio {{\n{body}}}\n");
    let got = lines(&src);
    for (xs, line) in cases.iter().zip(&got) {
        let mut want = xs.clone();
        want.sort();
        let want: Vec<String> = want.iter().map(|x| x.to_string()).collect();
        assert_eq!(line, &format!("[{}]", want.join(", ")), "{xs:?}");
    }
    assert_eq!(got.len(), cases.len());
}
