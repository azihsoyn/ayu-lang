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

// The sort finds runs already in order: a sorted list costs n - 1
// comparisons, a falling one is turned round keeping equal elements in
// order, and any mix of runs (short, long, rising, falling, equal keys)
// gives what a plain stable merge sort gives.
#[test]
fn sort_by_uses_the_runs_already_in_order() {
    let src = r#"
struct P derives Eq { key: Int, at: Int }

fn by_key(a: P, b: P) -> Int = a.key.compare(b.key)

// A plain stable insertion sort, the reference.
fn reference(a: Array[P]) -> Array[P] {
  var out: Array[P] = []
  for x in a {
    var i = out.len()
    out = out.push(x)
    while i > 0 && by_key(out.at(i - 1), x) > 0 {
      out = out.set(i, out.at(i - 1))
      i = i - 1
    }
    out = out.set(i, x)
  }
  out
}

fn mixed(n: Int, seed: Int) -> Array[P] {
  var out: Array[P] = []
  var s = seed
  var key = 0
  var step = 1
  for at in 0..n {
    s = (s * 1103515245 + 12345) % 2147483648
    if s % 37 == 0 { step = 0 - step }
    if s % 211 == 0 { key = (s / 65536) % 50 }
    key = key + if s % 3 == 0 { 0 } else { step }
    out = out.push(P { key: key, at: at })
  }
  out
}

pub fn main() with Stdio {
  var s: Array[P] = []
  for i in 0..1000 { s = s.push(P { key: i / 3, at: i }) }
  // Each comparison prints a line.
  let got = s.sort_by(fn(a: P, b: P) -> Int with Stdio {
    print("c")
    by_key(a, b)
  })
  print("${got == s}")
  let falling = s.reverse()
  print("${falling.sort_by(by_key) == reference(falling)}")
  var same = true
  for seed in 1..40 {
    let xs = mixed(seed * 37, seed)
    if xs.sort_by(by_key) != reference(xs) { same = false }
  }
  print("${same}")
}
"#;
    let out = lines(src);
    let calls = out.iter().filter(|l| *l == "c").count();
    let rest: Vec<&String> = out.iter().filter(|l| *l != "c").collect();
    assert_eq!(calls, 999);
    assert_eq!(rest, ["true", "true", "true"]);
}
