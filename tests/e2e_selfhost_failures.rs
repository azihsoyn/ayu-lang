// What a module that the compiler written in Ayu makes says when it stops:
// the words of the Rust compiler's, with the place and the values.
mod common;
use common::*;

const FAILURES: &str = r#"
struct Shown { n: Int }
impl Eq for Shown { fn eq(self, other: Shown) -> Bool = self.n == other.n }
impl Show for Shown { fn to_string(self) -> String = "Shown ${self.n}" }
struct Unshown { n: Int }
impl Eq for Unshown { fn eq(self, other: Unshown) -> Bool = self.n == other.n }

pub fn asserted(n: Int) -> Int {
  assert(n > 0)
  n
}
pub fn ints(n: Int) -> Int {
  assert_eq(n, 3)
  n
}
pub fn bools(n: Int) -> Int {
  assert_eq(n > 0, true)
  n
}
pub fn floats(n: Int) -> Int {
  assert_eq(n.to_float() + 0.5, 3.5)
  n
}
pub fn chars(n: Int) -> Int {
  assert_eq(if n > 0 { 'a' } else { 'b' }, 'a')
  n
}
pub fn strings(n: Int) -> Int {
  assert_eq("n is ${n}", "n is 3")
  n
}
pub fn shown(n: Int) -> Int {
  assert_eq(Shown { n: n }, Shown { n: 3 })
  n
}
pub fn unshown(n: Int) -> Int {
  assert_eq(Unshown { n: n }, Unshown { n: 3 })
  n
}
pub fn left(n: Int) -> Int = 1.shift_left(n)
pub fn right(n: Int) -> Int = 64.shift_right(n)
pub fn unsigned(n: Int) -> Int = 64.shift_right_unsigned(n)
pub fn negated(n: Int) -> Int = -n
pub fn divided(n: Int) -> Int = 12 / n
pub fn remains(n: Int) -> Int = 12 % n
pub fn turned(n: Int) -> Int = n / -1
pub fn either(n: Int) -> Int = n / (n.bit_and(1) - 1)
pub fn either_left(n: Int) -> Int = n % (n.bit_and(1) - 1)
pub fn at(n: Int) -> Int = [7, 8, 9, 10].at(n)
pub fn set(n: Int) -> Int = [7, 8, 9, 10].set(n, 1).len()
pub fn in_bytes(n: Int) -> Int = "four".to_bytes().at(n)
pub fn set_byte(n: Int) -> Int = "four".to_bytes().set(n, 65).len()
pub fn byte_set(n: Int) -> Int = "four".to_bytes().set(0, n * 8).len()
pub fn byte_pushed(n: Int) -> Int = "four".to_bytes().push(n * 8).len()
pub fn in_loop(n: Int) -> Int {
  let xs = [7, 8, 9, 10]
  var sum = 0
  for i in 0..4 {
    sum = sum + xs.at(i + n - 3)
  }
  sum
}
pub fn kept(n: Int) -> Int {
  var i = 0
  while i < 10 invariant i != n {
    i = i + 1
  }
  i
}
pub fn shrinks(n: Int) -> Int {
  var i = 3
  while i != 0 decreases i {
    i = i - n
  }
  i
}
"#;

fn ending(wasm: &[u8], name: &str, n: i64) -> String {
    match run(wasm, name, &[n], false) {
        Ok((value, _)) => format!("{value:?}"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn failures_say_the_same() {
    let made = by_selfhost("failures", FAILURES);
    wasmparser::validate(&made).expect("generated module must validate");
    let rust = wasm(FAILURES);
    for name in [
        "asserted",
        "ints",
        "bools",
        "floats",
        "chars",
        "strings",
        "shown",
        "unshown",
        "left",
        "right",
        "unsigned",
        "negated",
        "divided",
        "turned",
        "either",
        "either_left",
        "remains",
        "at",
        "set",
        "in_bytes",
        "set_byte",
        "byte_set",
        "byte_pushed",
        "in_loop",
        "kept",
        "shrinks",
    ] {
        let mut fails = false;
        for n in [3, 0, -1, 64, i64::MIN] {
            let want = ending(&rust, name, n);
            assert_eq!(ending(&made, name, n), want, "{name}({n})");
            fails |= want.contains(" at ");
        }
        assert!(fails, "{name} never failed");
    }
}
