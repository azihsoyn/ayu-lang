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

/// The module that `ayu build --selfhost` makes writes small functions in
/// place of their calls, and the spans of the others are made by functions of
/// their own, as in the Rust compiler's (SPEC §12.7). The known failures are
/// a module that expands nothing, as it did before; a span made twice, or left
/// open by an early return or a failure; the span of a function compiled again
/// for a closure that calls another function; and a run with tracing off that
/// records.
#[test]
fn a_module_to_deploy_has_the_spans_of_the_rust_compilers() {
    let src = r#"
fn double(n: Int) -> Int = n * 2

fn digit(n: Int) -> Result[Int, String] = if n < 10 { Ok(n) } else { Err("not a digit") }

fn sum_to(n: Int) -> Int {
  var total = 0
  for i in 0..n {
    total = total + double(i)
  }
  total
}

fn depth(n: Int where n >= 0) -> Result[Int, String] {
  if n == 0 {
    return Err("bottom")
  }
  if n == 1 {
    return Ok(1)
  }
  Ok(depth(n - 1)? + 1)
}

fn checked(x: Int where x > -100, _unit: (), y: Float) -> Int ensures result >= -1 {
  if x < 0 {
    return -1
  }
  x + y.to_int()
}

fn leaf(n: Int where n > 0) -> Int with Log {
  n + 1
}

fn mapped(k: Int) -> Int {
  let xs = [1, 2, 3].map(fn(x: Int) -> Int { sum_to(x) + k })
  let ys = [1, 2, 3].map(fn(x: Int) -> String { "${x + k}" })
  xs[2] + ys.len()
}

fn apart(n: Int where n > 0) -> Int with Spawn {
  let a = spawn checked(n, (), 1.5)
  a.join().unwrap_or(0)
}

pub fn run(n: Int) -> Int with Log, Spawn {
  let d = digit(n).unwrap_or(0) + sum_to(n) + depth(n + 1).unwrap_or(0)
  let c = checked(n, (), 2.0) + checked(-n, (), 2.0) + mapped(n)
  set_tracing(false)
  let off = leaf(n)
  set_tracing(true)
  c + d + off + leaf(n) + apart(n)
}

pub fn fails(n: Int) -> Int = double(checked(n - 100, (), 1.0))
"#;
    let program = ayu::check_to_compile(src, ayu::Mode::Build).unwrap();
    let options = ayu::codegen::Options {
        trace: true,
        expand: true,
        ..ayu::codegen::Options::default()
    };
    let rust = ayu::codegen::generate(&program, options);
    let made = deployed_by_selfhost("deployed", src);
    wasmparser::validate(&made).expect("generated module must validate");
    for (name, n) in [("run", 1), ("run", 5), ("fails", 0)] {
        let of = |module: &[u8]| -> Vec<String> {
            let spans = spans_of(module, name, &[n]);
            tree(&spans)
                .iter()
                .zip(&spans)
                .map(|(t, s)| format!("{t} {}:{} {:?}", s.line, s.col, s.error))
                .collect()
        };
        let want = of(&rust);
        assert!(!want.iter().any(|s| s.starts_with("double")), "{want:?}");
        assert_eq!(of(&made), want, "{name}({n})");
        // With tracing off it runs the same, and records nothing.
        let untraced = |module: &[u8]| {
            run_with(module, name, &[n], RunOptions::default())
                .map(|(result, host)| {
                    assert!(host.trace.is_none());
                    result
                })
                .map_err(|e| e.to_string())
        };
        assert_eq!(untraced(&made), untraced(&rust), "{name}({n})");
    }
}
