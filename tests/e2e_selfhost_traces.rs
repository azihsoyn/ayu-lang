// Trace points in the modules that the compiler written in Ayu makes: a run
// has the spans that it has in the Rust compiler's module.
mod common;
use common::*;

const CALLS: &str = r#"
fn add(a: Int, b: Int) -> Int requires a >= 0 ensures result >= a = a + b

fn small(n: Int) -> Int = n * 2

fn early(n: Int) -> Option[Int] {
  if n > 2 {
    return Some(small(n))
  }
  None
}

fn logs(n: Int) -> Int with Log {
  if n == 4 {
    return 4
  }
  n
}

fn length[T](xs: List[T]) -> Int = match xs {
  Nil => 0,
  Cons(_, rest) => 1 + length(rest),
}

fn off(n: Int) -> Int with Log {
  set_tracing(false)
  let m = small(n)
  set_tracing(true)
  small(m)
}

pub fn run(n: Int) -> Int with Log {
  let k = 3
  let xs = [1, 2, 3].map(fn(x: Int) -> Int { small(x) + k })
  let made = match early(n) {
    Some(v) => add(v, xs.len()),
    None => xs.fold(0, fn(a: Int, x: Int) -> Int { a + x }),
  }
  made + logs(n) + length(["a", "b"].to_list()) + off(n)
}

pub fn fails(n: Int) -> Int = small(add(n, 1))
"#;

#[test]
fn spans_agree() {
    let made = traced_by_selfhost("traces", CALLS);
    wasmparser::validate(&made).expect("generated module must validate");
    let rust = wasm(CALLS);
    for (name, n, fails) in [("run", 1, false), ("run", 4, false), ("fails", -1, true)] {
        let of = |module: &[u8]| -> (Vec<String>, Vec<String>) {
            let spans = spans_of(module, name, &[n]);
            let places = spans
                .iter()
                .map(|s| format!("{} {}:{} {:?}", s.name, s.line, s.col, s.error))
                .collect();
            (tree(&spans), places)
        };
        let want = of(&rust);
        assert!(want.0.len() > 1, "{want:?}");
        assert_eq!(want.1.iter().any(|s| s.contains("Some")), fails);
        assert_eq!(of(&made), want, "{name}({n})");
    }
    // Without them, the module asks for nothing more of its host.
    let plain = by_selfhost("untraced", CALLS);
    assert!(imports(&plain).iter().all(|(m, _)| m != "ayu:trace"));
}
