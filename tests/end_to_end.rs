use ayu::{compile, runtime::run};
use greent_wasmtime::wasmtime;

fn wasm(src: &str) -> Vec<u8> {
    let wasm = compile(src).unwrap_or_else(|e| panic!("compile error: {e}"));
    wasmparser::validate(&wasm).expect("generated module must validate");
    wasm
}

fn call(src: &str, name: &str, args: &[i64]) -> Option<i64> {
    run(&wasm(src), name, args, false).unwrap().0
}

fn printed(src: &str) -> Vec<ayu::runtime::Value> {
    run(&wasm(src), "main", &[], false).unwrap().1.output
}

fn compile_err(src: &str) -> String {
    compile(src)
        .expect_err("expected a compile error")
        .to_string()
}

fn example(name: &str) -> String {
    std::fs::read_to_string(format!("examples/{name}.ayu")).unwrap()
}

// ------------------------------------------------------------- examples

#[test]
fn example_fib() {
    let src = example("fib");
    assert_eq!(call(&src, "fib", &[20]), Some(6765));
    assert_eq!(call(&src, "fib_iter", &[90]), Some(2880067194370816120));
    assert_eq!(printed(&src), vec![0, 1, 1, 2, 3, 5, 8, 13, 21, 34, 55]);
}

#[test]
fn example_primes() {
    assert_eq!(
        printed(&example("primes")),
        vec![2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47]
    );
}

#[test]
fn example_shapes() {
    assert_eq!(printed(&example("shapes")), vec![314 + 12, 1]);
}

// ---------------------------------------------------------- expressions

#[test]
fn arithmetic_and_precedence() {
    let src = "pub fn f(a: Int, b: Int) -> Int = a + b * 2 - (a - b) / 2 % 4";
    assert_eq!(call(src, "f", &[10, 4]), Some(15)); // 10 + 8 - (3 % 4)
    assert_eq!(
        call("pub fn f(x: Int) -> Int = -x - -3", "f", &[5]),
        Some(-2)
    );
}

// `+`, `-`, `*`, unary `-`, `/` and `%` on Ints fail where the result does
// not fit in 64 bits, at the operator's site.
#[test]
fn integer_overflow_fails() {
    let src = "
pub fn add(a: Int, b: Int) -> Int = a + b
pub fn sub(a: Int, b: Int) -> Int = a - b
pub fn mul(a: Int, b: Int) -> Int = a * b
pub fn neg(a: Int) -> Int = -a
pub fn div(a: Int, b: Int) -> Int = a / b
pub fn rem(a: Int, b: Int) -> Int = a % b";
    let max = i64::MAX;
    let min = i64::MIN;
    let fails = |name: &str, args: &[i64], op: &str, col: usize| {
        let line = ["add", "sub", "mul", "neg", "div", "rem"]
            .iter()
            .position(|n| *n == name)
            .unwrap()
            + 2;
        assert_eq!(
            run_err(src, name, args),
            format!("integer overflow in `{op}` at {line}:{col} in '{name}'")
        );
    };
    fails("add", &[max, 1], "+", 39);
    fails("add", &[min, -1], "+", 39);
    fails("sub", &[min, 1], "-", 39);
    fails("sub", &[0, min], "-", 39);
    fails("mul", &[max, 2], "*", 39);
    fails("mul", &[min, -1], "*", 39);
    fails("mul", &[-1, min], "*", 39);
    fails("mul", &[1 << 32, 1 << 31], "*", 39);
    fails("neg", &[min], "-", 29);
    fails("div", &[min, -1], "/", 39);
    fails("rem", &[min, -1], "%", 39);
    // At the edges, the results that fit.
    assert_eq!(call(src, "add", &[max, min]), Some(-1));
    assert_eq!(call(src, "sub", &[-1, max]), Some(min));
    assert_eq!(call(src, "mul", &[min, 1]), Some(min));
    assert_eq!(call(src, "mul", &[-1, max]), Some(-max));
    assert_eq!(call(src, "mul", &[1 << 31, -(1 << 32)]), Some(min));
    assert_eq!(call(src, "neg", &[max]), Some(-max));
    assert_eq!(call(src, "div", &[min, 1]), Some(min));
    assert_eq!(call(src, "rem", &[min, 1]), Some(0));
}

// The checks agree with Rust's `checked_` operations on values near the
// edges, with both operands variables, and with one known when compiling
// (which needs a cheaper check).
#[test]
fn overflow_checks_agree_with_rust() {
    let edges: Vec<i64> = [
        i64::MIN,
        i64::MIN + 1,
        -(1 << 32),
        -(1 << 31) - 1,
        -(1 << 31),
        -3037000500,
        -1,
        0,
        1,
        3037000500,
        (1 << 31) - 1,
        1 << 31,
        1 << 32,
        i64::MAX,
    ]
    .into();
    let consts = [i64::MIN, -3037000500, -1, 0, 2, i64::MAX];
    let lit = |c: i64| {
        if c == i64::MIN {
            "(-9223372036854775807 - 1)".to_string()
        } else if c < 0 {
            format!("-{}", -c)
        } else {
            c.to_string()
        }
    };
    let mut src = String::from(
        "pub fn add(a: Int, b: Int) -> Int = a + b
pub fn sub(a: Int, b: Int) -> Int = a - b
pub fn mul(a: Int, b: Int) -> Int = a * b
",
    );
    for (i, c) in consts.iter().enumerate() {
        let c = lit(*c);
        src += &format!(
            "pub fn add_r{i}(a: Int) -> Int = a + {c}\npub fn add_l{i}(a: Int) -> Int = {c} + a\n\
             pub fn sub_r{i}(a: Int) -> Int = a - {c}\npub fn sub_l{i}(a: Int) -> Int = {c} - a\n\
             pub fn mul_r{i}(a: Int) -> Int = a * {c}\npub fn mul_l{i}(a: Int) -> Int = {c} * a\n"
        );
    }
    let wasm = wasm(&src);
    type Op = fn(i64, i64) -> Option<i64>;
    let ops: [(&str, Op); 3] = [
        ("add", i64::checked_add),
        ("sub", i64::checked_sub),
        ("mul", i64::checked_mul),
    ];
    // (function, arguments, what Rust says)
    let mut cases: Vec<(String, Vec<i64>, Option<i64>)> = Vec::new();
    for (name, op) in ops {
        for &a in &edges {
            for &b in &edges {
                cases.push((name.to_string(), vec![a, b], op(a, b)));
            }
            for (i, &c) in consts.iter().enumerate() {
                cases.push((format!("{name}_r{i}"), vec![a], op(a, c)));
                cases.push((format!("{name}_l{i}"), vec![a], op(c, a)));
            }
        }
    }
    // Each run instantiates the module anew, so they go in parallel.
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|scope| {
        for chunk in cases.chunks(cases.len().div_ceil(threads)) {
            let wasm = &wasm;
            scope.spawn(move || {
                for (name, args, want) in chunk {
                    let got = run(wasm, name, args, false).ok().map(|r| r.0.unwrap());
                    assert_eq!(got, *want, "{name}{args:?}");
                }
            });
        }
    });
}

// `wrapping_` methods wrap around on purpose; `checked_` ones give `None`.
#[test]
fn wrapping_and_checked_arithmetic() {
    let src = "
pub fn wadd(a: Int, b: Int) -> Int = a.wrapping_add(b)
pub fn wsub(a: Int, b: Int) -> Int = a.wrapping_sub(b)
pub fn wmul(a: Int, b: Int) -> Int = a.wrapping_mul(b)
pub fn wneg(a: Int) -> Int = a.wrapping_neg()
fn or_zero(o: Option[Int]) -> Int = match o {
  Some(v) => v,
  None => 0,
}
pub fn cadd(a: Int, b: Int) -> Int = or_zero(a.checked_add(b))
pub fn csub(a: Int, b: Int) -> Int = or_zero(a.checked_sub(b))
pub fn cmul(a: Int, b: Int) -> Int = or_zero(a.checked_mul(b))
pub fn none(a: Int, b: Int) -> Int = if a.checked_add(b).is_none() { 1 } else { 0 }";
    let wasm = wasm(src);
    let f = |name: &str, args: &[i64]| run(&wasm, name, args, false).unwrap().0.unwrap();
    let (max, min) = (i64::MAX, i64::MIN);
    assert_eq!(f("wadd", &[max, 1]), min);
    assert_eq!(f("wsub", &[min, 1]), max);
    assert_eq!(f("wmul", &[max, 2]), -2);
    assert_eq!(f("wmul", &[1 << 32, 1 << 32]), 0);
    assert_eq!(f("wneg", &[min]), min);
    assert_eq!(f("wneg", &[5]), -5);
    let edges = [
        min,
        min + 1,
        -(1 << 32),
        -3,
        -1,
        0,
        1,
        3,
        1 << 32,
        max - 1,
        max,
    ];
    for a in edges {
        for b in edges {
            assert_eq!(
                f("cadd", &[a, b]),
                a.checked_add(b).unwrap_or(0),
                "{a} + {b}"
            );
            assert_eq!(
                f("csub", &[a, b]),
                a.checked_sub(b).unwrap_or(0),
                "{a} - {b}"
            );
            assert_eq!(
                f("cmul", &[a, b]),
                a.checked_mul(b).unwrap_or(0),
                "{a} * {b}"
            );
            let none = a.checked_add(b).is_none() as i64;
            assert_eq!(f("none", &[a, b]), none, "{a} + {b}");
        }
    }
}

// The bit methods agree with Rust's operations on edge values and bit
// patterns, with the second operand a variable and written in the code (a
// shift by a literal needs no check).
#[test]
fn bit_methods_agree_with_rust() {
    let edges: Vec<i64> = [
        i64::MIN,
        i64::MIN + 1,
        -0x5555_5555_5555_5556, // 0xAAAA...AAAA
        -(1 << 32),
        -256,
        -2,
        -1,
        0,
        1,
        2,
        63,
        64,
        255,
        0x5555_5555_5555_5555,
        0x0F0F_0F0F_0F0F_0F0F,
        1 << 62,
        i64::MAX - 1,
        i64::MAX,
    ]
    .into();
    let mut src = String::from(
        "pub fn and(a: Int, b: Int) -> Int = a.bit_and(b)
pub fn or(a: Int, b: Int) -> Int = a.bit_or(b)
pub fn xor(a: Int, b: Int) -> Int = a.bit_xor(b)
pub fn not(a: Int) -> Int = a.bit_not()
pub fn shl(a: Int, n: Int) -> Int = a.shift_left(n)
pub fn shr(a: Int, n: Int) -> Int = a.shift_right(n)
pub fn shru(a: Int, n: Int) -> Int = a.shift_right_unsigned(n)
pub fn ones(a: Int) -> Int = a.count_ones()
pub fn clz(a: Int) -> Int = a.leading_zeros()
pub fn ctz(a: Int) -> Int = a.trailing_zeros()
pub fn mask(a: Int) -> Int = a.bit_and(255)
",
    );
    let amounts = [0u32, 1, 7, 31, 32, 62, 63];
    for k in amounts {
        src += &format!(
            "pub fn shl{k}(a: Int) -> Int = a.shift_left({k})\n\
             pub fn shr{k}(a: Int) -> Int = a.shift_right({k})\n\
             pub fn shru{k}(a: Int) -> Int = a.shift_right_unsigned({k})\n"
        );
    }
    let wasm = wasm(&src);
    // (function, arguments, what Rust says)
    let mut cases: Vec<(String, Vec<i64>, i64)> = Vec::new();
    for &a in &edges {
        for &b in &edges {
            cases.push(("and".into(), vec![a, b], a & b));
            cases.push(("or".into(), vec![a, b], a | b));
            cases.push(("xor".into(), vec![a, b], a ^ b));
        }
        cases.push(("not".into(), vec![a], !a));
        cases.push(("ones".into(), vec![a], a.count_ones().into()));
        cases.push(("clz".into(), vec![a], a.leading_zeros().into()));
        cases.push(("ctz".into(), vec![a], a.trailing_zeros().into()));
        cases.push(("mask".into(), vec![a], a & 255));
        for n in 0..64u32 {
            cases.push(("shl".into(), vec![a, n.into()], a << n));
            cases.push(("shr".into(), vec![a, n.into()], a >> n));
            cases.push(("shru".into(), vec![a, n.into()], ((a as u64) >> n) as i64));
        }
        for k in amounts {
            cases.push((format!("shl{k}"), vec![a], a << k));
            cases.push((format!("shr{k}"), vec![a], a >> k));
            cases.push((format!("shru{k}"), vec![a], ((a as u64) >> k) as i64));
        }
    }
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|scope| {
        for chunk in cases.chunks(cases.len().div_ceil(threads)) {
            let wasm = &wasm;
            scope.spawn(move || {
                for (name, args, want) in chunk {
                    let got = run(wasm, name, args, false).unwrap().0;
                    assert_eq!(got, Some(*want), "{name}{args:?}");
                }
            });
        }
    });
}

// A shift's amount must be 0 to 63: Wasm would take it modulo 64, a wrap
// around Ayu does not make silently. Outside the range it fails at the
// method's site, with the amount; a literal out of range does not compile.
#[test]
fn a_shift_out_of_range_fails() {
    let src = "
pub fn shl(a: Int, n: Int) -> Int = a.shift_left(n)
pub fn shr(a: Int, n: Int) -> Int = a.shift_right(n)
pub fn shru(a: Int, n: Int) -> Int = a.shift_right_unsigned(n)
pub fn twice(a: Int, n: Int) -> Int = a.shift_left(1).shift_left(n)
fn told(r: Result[Int, String]) -> Int = match r {
  Ok(v) => v,
  Err(m) => if m == \"shift out of range in `shift_left` at 2:38 in 'shl'\" { -1 } else { -3 },
}
pub fn in_task(n: Int) -> Int with Spawn = told((spawn shl(1, n)).try_join())
pub fn joined(n: Int) -> Int with Spawn = (spawn shl(1, n)).join().unwrap_or(0)
";
    for (name, method, n) in [
        ("shl", "shift_left", 64),
        ("shl", "shift_left", -1),
        ("shr", "shift_right", 100),
        ("shru", "shift_right_unsigned", i64::MIN),
    ] {
        let line = ["shl", "shr", "shru"]
            .iter()
            .position(|f| *f == name)
            .unwrap()
            + 2;
        let col = 1 + format!("pub fn {name}(a: Int, n: Int) -> Int = a").len();
        assert_eq!(
            run_err(src, name, &[1, n]),
            format!("shift by {n} out of range in `{method}` at {line}:{col} in '{name}'")
        );
    }
    // Each call of a chain is a site of its own.
    assert_eq!(call(src, "twice", &[1, 62]), Some(i64::MIN));
    assert_eq!(
        run_err(src, "twice", &[1, 64]),
        "shift by 64 out of range in `shift_left` at 5:54 in 'twice'"
    );
    // In a task: `try_join` gives the site's text, and `join` passes the
    // failure, with the amount, up.
    assert_eq!(call(src, "in_task", &[3]), Some(8));
    assert_eq!(call(src, "in_task", &[64]), Some(-1));
    let err = run_err(src, "joined", &[70]);
    assert!(
        err.contains("shift by 70 out of range in `shift_left` at 2:38 in 'shl'"),
        "{err}"
    );
    assert_eq!(
        compile_err("pub fn f(a: Int) -> Int = a.shift_left(64)"),
        "1:40: shift by 64 is out of range in `shift_left`: the amount must be 0 to 63"
    );
}

#[test]
fn example_bits() {
    assert_eq!(printed(&example("bits")), ["QXl1", "f9dad819a02bf1ee"]);
}

#[test]
fn short_circuit_skips_rhs() {
    // If `&&` evaluated its right side, this would trap on division by zero.
    let src = "pub fn f(d: Int) -> Bool = d != 0 && 10 / d > 1";
    assert_eq!(call(src, "f", &[0]), Some(0));
    assert_eq!(call(src, "f", &[2]), Some(1));
}

#[test]
fn if_and_blocks_are_expressions() {
    let src = r#"
pub fn sign(x: Int) -> Int =
  if x < 0 { -1 } else if x == 0 { 0 } else { 1 }

pub fn f(x: Int) -> Int {
  let y = {
    let t = x * 2
    t + 1
  }
  y * 10
}
"#;
    assert_eq!(call(src, "sign", &[-7]), Some(-1));
    assert_eq!(call(src, "sign", &[0]), Some(0));
    assert_eq!(call(src, "sign", &[3]), Some(1));
    assert_eq!(call(src, "f", &[2]), Some(50));
}

#[test]
fn return_works_inside_expressions() {
    let src = r#"
pub fn f(x: Int) -> Int {
  let y = if x > 100 { return 0 } else { x + 1 }
  y * 2
}
"#;
    assert_eq!(call(src, "f", &[1000]), Some(0));
    assert_eq!(call(src, "f", &[4]), Some(10));
}

#[test]
fn shadowing_and_scopes() {
    let src = r#"
pub fn f(x: Int) -> Int {
  let y = x
  var z = 0
  if true {
    let y = y * 10
    z = y
  }
  z + y
}
"#;
    assert_eq!(call(src, "f", &[2]), Some(22));
}

#[test]
fn semicolons_are_optional() {
    let src = "pub fn f() -> Int { let a = 1; let b = 2; a + b }";
    assert_eq!(call(src, "f", &[]), Some(3));
}

#[test]
fn newlines_inside_parentheses_are_ignored() {
    let src = r#"
fn add3(a: Int, b: Int, c: Int) -> Int = a + b + c
pub fn f() -> Int = add3(
  1,
  2,
  3
)
"#;
    assert_eq!(call(src, "f", &[]), Some(6));
}

// ----------------------------------------------------- data and matching

#[test]
fn structs() {
    let src = r#"
struct Point { x: Int, y: Int }
struct Line {
  from: Point
  to: Point
}
fn len2(l: Line) -> Int {
  let dx = l.to.x - l.from.x
  let dy = l.to.y - l.from.y
  dx * dx + dy * dy
}
pub fn f(x: Int) -> Int {
  let y = 4
  len2(Line { from: Point { x: 0, y: 0 }, to: Point { x, y } })
}
"#;
    assert_eq!(call(src, "f", &[3]), Some(25));
}

#[test]
fn nested_patterns_literals_and_guards() {
    let src = r#"
// Option is built in
enum Pair { P(Option[Int], Option[Int]) }

pub fn f(a: Int, b: Int) -> Int {
  let x = if a < 0 { None } else { Some(a) }
  let y = if b < 0 { None } else { Some(b) }
  match P(x, y) {
    P(Some(0), _) => 100
    P(Some(n), Some(m)) if n == m => 200
    P(Some(n), Some(m)) => n + m
    P(None, Some(m)) => m
    _ => -1
  }
}
"#;
    assert_eq!(call(src, "f", &[0, 5]), Some(100));
    assert_eq!(call(src, "f", &[7, 7]), Some(200));
    assert_eq!(call(src, "f", &[3, 4]), Some(7));
    assert_eq!(call(src, "f", &[-1, 9]), Some(9));
    assert_eq!(call(src, "f", &[-1, -1]), Some(-1));
    assert_eq!(call(src, "f", &[5, -1]), Some(-1));
}

#[test]
fn match_on_ints_and_bools() {
    let src = r#"
pub fn f(n: Int) -> Int =
  match n {
    0 => 10
    -1 => 20
    k => k * 2
  }
pub fn g(b: Bool) -> Int =
  match b {
    true => 1
    false => 0
  }
"#;
    assert_eq!(call(src, "f", &[0]), Some(10));
    assert_eq!(call(src, "f", &[-1]), Some(20));
    assert_eq!(call(src, "f", &[21]), Some(42));
    assert_eq!(call(src, "g", &[1]), Some(1));
}

#[test]
fn recursive_data_and_heap_growth() {
    // Builds a 100k-element list, which needs many memory pages.
    let src = r#"
enum List { Nil, Cons(Int, List) }
fn range(n: Int) -> List {
  var acc = Nil
  var i = n
  while i > 0 {
    acc = Cons(i, acc)
    i = i - 1
  }
  acc
}
// Iterative, because 100k-deep recursion would exhaust the call stack.
fn sum(xs: List) -> Int {
  var acc = 0
  var cur = xs
  var done = false
  while !done {
    match cur {
      Nil => { done = true }
      Cons(x, rest) => {
        acc = acc + x
        cur = rest
      }
    }
  }
  acc
}
pub fn f(n: Int) -> Int = sum(range(n))
"#;
    assert_eq!(call(src, "f", &[10]), Some(55));
    assert_eq!(call(src, "f", &[100_000]), Some(5_000_050_000));
}

// -------------------------------------------------------------- errors

#[test]
fn non_exhaustive_match_is_rejected() {
    let src = "enum C { R, G, B(Int) }\nfn f(c: C) -> Int = match c {\n R => 1\n}";
    assert!(compile_err(src).contains("non-exhaustive match: not covered: G, B(..)"));
    let src = "fn f(b: Bool) -> Int = match b { true => 1 }";
    assert!(compile_err(src).contains("not covered: false"));
    let src = "fn f(n: Int) -> Int = match n { 0 => 1 }";
    assert!(compile_err(src).contains("not covered: _"));
    // A guarded arm does not count towards coverage.
    let src = "enum O { N, S(Int) }\nfn f(o: O) -> Int = match o { N => 0, S(x) if x > 0 => x }";
    assert!(compile_err(src).contains("not covered: S(..)"));
    // Nested patterns: a value no arm matches is shown.
    let src = "fn f(x: Option[Bool]) -> Int = match x { Some(true) => 1, None => 0 }";
    assert!(compile_err(src).contains("not covered: Some(false)"));
    let src = "fn f(p: (Bool, Bool)) -> Int = match p { (true, true) => 1, (false, _) => 2 }";
    assert!(compile_err(src).contains("not covered: (true, false)"));
    let src =
        "fn f(p: (Option[Int], Bool)) -> Int = match p { (Some(_), true) => 1, (None, _) => 2 }";
    assert!(compile_err(src).contains("not covered: (Some(..), false)"));
    // And combinations that cover every case pass.
    let src = "pub fn f(a: Int, b: Int) -> Int = match (a > 0, b > 0) {\n  (true, true) => 1\n  (true, false) => 2\n  (false, _) => 3\n}";
    assert_eq!(call(src, "f", &[1, -1]), Some(2));
}

#[test]
fn let_bindings_are_immutable() {
    let err = compile_err("fn f() { let x = 1\n x = 2 }");
    assert!(err.contains("declared with `let`; use `var`"), "{err}");
}

#[test]
fn type_errors() {
    assert!(compile_err("fn f() -> Int = true").contains("expected Int, found Bool"));
    assert!(compile_err("fn f() { if 1 { } }").contains("expected Bool, found Int"));
    assert!(
        compile_err("fn f() -> Int = if true { 1 } else { false }")
            .contains("different types: Int and Bool")
    );
    assert!(compile_err("fn f() -> Int = if true { 1 }").contains("add an `else` branch"));
    assert!(compile_err("fn f() { print(true) }").contains("expected Int, found Bool"));
    assert!(
        compile_err("struct P { x: Int }\nfn f() -> Int = P { y: 1 }.x").contains("no field 'y'")
    );
    assert!(
        compile_err("struct P { x: Int, y: Int }\nfn f() -> P = P { x: 1 }")
            .contains("missing field 'y'")
    );
    assert!(
        compile_err("enum E { A(Int) }\nfn f() -> E = A(true)")
            .contains("expected Int, found Bool")
    );
    assert!(
        compile_err("enum E { A }\nenum F { B }\nfn f(e: E) -> Int = match e { B => 1 }")
            .contains("belongs to F")
    );
}

#[test]
fn name_errors() {
    assert!(compile_err("fn f() -> Int = y").contains("unknown variable 'y'"));
    assert!(compile_err("fn f() { g() }").contains("unknown function 'g'"));
    assert!(compile_err("fn f() -> Thing = f()").contains("unknown type 'Thing'"));
    assert!(compile_err("fn f() {}\nfn f() {}").contains("defined twice"));
    assert!(compile_err("enum A { X }\nenum B { X }").contains("constructor 'X' is defined twice"));
}

#[test]
fn syntax_errors_have_positions() {
    let err = compile("fn f() {\n  let = 1\n}").unwrap_err();
    assert_eq!((err.span.line, err.span.col), (2, 7));
    assert!(err.message.contains("expected a variable name"));
    let err = compile_err("fn f(x: Int) -> Int {\n  if x > 0 { 1 }\n  else { 2 }\n}");
    assert!(err.contains("`else` must be on the same line"), "{err}");
    assert!(compile_err("fn f() { ` }").contains("unexpected character '`'"));
    let err = compile_err("@allow(x)\nstruct S { a: Int }");
    assert!(err.contains("`@allow` goes before a function"), "{err}");
    assert!(compile_err("fn f() { let x = 1 let y = 2 }").contains("expected a new line or ';'"));
}

/// Attributes (SPEC §4): a fixed set, each in the places it may stand, and
/// nothing about them ignored.
#[test]
fn attributes_are_checked_where_they_stand() {
    let json = "import \"std/json\"\n";
    let ok = format!(
        "{json}@json(strict)\npub struct T derives Json {{\n  @json(name: \"created_at\")\n  created: String\n}}\nenum S derives Json {{\n  @json(name: \"in_progress\")\n  InProgress\n}}\nstruct P {{}}\nimpl P {{\n  @allow(unused_variable)\n  fn f(self) -> Int = 1\n}}\npub fn main() {{}}"
    );
    compile(&ok).unwrap_or_else(|e| panic!("{e}"));
    for (src, want) in [
        (
            "@deny(x)\nfn f() {}",
            "1:1: unknown attribute '@deny'; the attributes are @allow, @arg, @health and @json",
        ),
        (
            "@arg(positional)\nfn f() {}",
            "1:1: `@arg` goes before a field of a type that derives Args",
        ),
        (
            "@json(strict)\nfn f() {}",
            "1:1: `@json` goes before a type that derives Json, or one of its fields or constructors",
        ),
        (
            "struct P {\n  @json(name: \"a\")\n  x: Int\n}",
            "2:3: `@json` is read by `derives Json`, which 'P' does not have",
        ),
        (
            "@json(a, b, a) struct P {}",
            "1:13: 'a' is given twice in `@json`",
        ),
        (
            "@allow(a: 1) fn f() {}",
            "1:8: `@allow` takes lint rule names, such as `@allow(unused_variable)`",
        ),
        (
            "@json(a: x) struct P {}",
            "1:10: expected a value: a string, an integer, a float, true or false, found 'x'",
        ),
        (
            "struct P {}\nimpl P {\n  @json(x)\n  fn f(self) = 1\n}",
            "3:3: `@json` goes before a type",
        ),
        (
            "@health(ready) struct P {}",
            "1:1: `@health` goes before a function",
        ),
        (
            "@health(live) fn f() {}",
            "1:9: `@health` takes `ready`: `@health(ready)` marks the program's readiness check",
        ),
        (
            "@health(ready: true) fn f() {}",
            "1:9: `@health` takes `ready`",
        ),
        (
            "@health(ready)\nfn ready() -> Result[Int, String] = Ok(1)",
            "1:1: the readiness check 'ready' must be `fn ready() -> Result[(), String]`",
        ),
        (
            "@health(ready)\nfn ready(n: Int) -> Result[(), String] = Ok(())",
            "1:1: the readiness check 'ready' must be `fn ready() -> Result[(), String]`",
        ),
        (
            "@health(ready)\nfn a() -> Result[(), String] = Ok(())\n@health(ready)\nfn b() -> Result[(), String] = Ok(())",
            "3:1: a program has one readiness check, and 'a' is one already",
        ),
        (
            "struct P {}\nimpl P {\n  @health(ready)\n  fn f() -> Result[(), String] = Ok(())\n}",
            "3:3: `@health(ready)` goes before a function of the program's main package",
        ),
        (
            "@health(ready)\nfn ready() -> Result[(), String] = { print(\"x\"); Ok(()) }",
            "calling 'print' needs the capability Stdio, which 'ready' does not declare",
        ),
    ] {
        let err = compile_err(src);
        assert!(err.contains(want), "{src}: {err}");
    }
}

// ------------------------------------------------------------- runtime

#[test]
fn private_functions_are_not_exported() {
    let wasm = wasm("fn hidden() -> Int = 1\npub fn main() {}");
    assert!(run(&wasm, "hidden", &[], false).is_err());
}

fn imports(wasm: &[u8]) -> Vec<(String, String)> {
    wasmparser::Parser::new(0)
        .parse_all(wasm)
        .filter_map(|p| match p {
            Ok(wasmparser::Payload::ImportSection(r)) => Some(r),
            _ => None,
        })
        .flat_map(|r| r.into_imports().map(|i| i.unwrap()))
        .map(|i| (i.module.to_string(), i.name.to_string()))
        .collect()
}

fn pair(a: &str, b: &str) -> (String, String) {
    (a.to_string(), b.to_string())
}

/// Compiles without trace points.
fn wasm_no_trace(src: &str) -> Vec<u8> {
    let program = ayu::check(src).unwrap();
    let wasm = ayu::generate_with(
        &program,
        ayu::codegen::Options {
            trace: false,
            ..Default::default()
        },
    );
    wasmparser::validate(&wasm).expect("generated module must validate");
    wasm
}

#[test]
fn print_import_only_when_used() {
    let src = "pub fn f() -> Int = 1";
    // Only the trace points, which are not a capability.
    assert_eq!(
        imports(&wasm(src)),
        [pair("ayu:trace", "enter"), pair("ayu:trace", "exit")]
    );
    assert!(imports(&wasm_no_trace(src)).is_empty());
}

#[test]
fn division_by_zero_traps() {
    let wasm = wasm("pub fn f(x: Int) -> Int = 1 / x");
    assert!(run(&wasm, "f", &[0], false).is_err());
}

// ------------------------------------------------------------- generics

#[test]
fn example_generics() {
    assert_eq!(printed(&example("generics")), vec![3, 2, 3, -1, 42, 1]);
}

#[test]
fn generic_instances_are_independent() {
    // `id` is instantiated for Int, Bool and Box[Int]; each needs different Wasm types.
    let src = r#"
struct Box[T] { value: T }
fn id[T](x: T) -> T = x
pub fn f(n: Int) -> Int {
  let b = id(true)
  let bx = id(Box { value: n })
  if b { id(bx.value) * 2 } else { 0 }
}
"#;
    assert_eq!(call(src, "f", &[21]), Some(42));
}

#[test]
fn inference_flows_through_mutation() {
    // `acc` starts as `List[_]` and is resolved by the later assignment.
    let src = r#"
enum List[T] { Nil, Cons(T, List[T]) }
pub fn f() -> Int {
  var acc = Nil
  acc = Cons(5, acc)
  match acc {
    Cons(x, _) => x
    Nil => 0
  }
}
"#;
    assert_eq!(call(src, "f", &[]), Some(5));
}

#[test]
fn unit_type_arguments() {
    let src = r#"
fn is_some[T](o: Option[T]) -> Bool = match o { Some(_) => true, None => false }
pub fn f() -> Bool {
  let o: Option[()] = Some(())
  match o {
    Some(u) => is_some(o)
    None => false
  }
}
"#;
    assert_eq!(call(src, "f", &[]), Some(1));
}

#[test]
fn generic_errors() {
    let opt = "";
    let err = compile_err(&format!("{opt}fn f() {{ let x = None }}"));
    assert!(err.contains("cannot infer the type of 'x'"), "{err}");
    // A type argument nothing decides: the error names the call.
    let parse = "fn parse[T](s: String) -> Option[T] = None\n";
    let err = compile_err(&format!("{parse}fn f() {{\n  let n = parse(\"1\")\n}}"));
    assert!(
        err.ends_with(
            "cannot infer the type of 'n': the call of 'parse' at 3:11 does not decide its type parameter T; add a type annotation"
        ),
        "{err}"
    );
    let err = compile_err(&format!(
        "{parse}fn f() -> Int = match parse(\"1\") {{ Some(x) => x.len(), None => 0 }}"
    ));
    assert!(
        err.contains(
            "must be known here: the call of 'parse' at 2:23 does not decide its type parameter T"
        ),
        "{err}"
    );
    let err = compile_err("fn empty[T]() -> List[T] = Nil\nfn f() -> Int = empty().len()");
    assert!(err.contains("the call of 'empty' at 2:17"), "{err}");
    // A method: its own name.
    let err = compile_err(
        "struct B { x: Int }\nimpl B { fn make[T](self) -> Option[T] = None }\nfn f() { let y = B { x: 1 }.make() }",
    );
    assert!(err.contains("the call of 'make' at"), "{err}");
    let err = compile_err("enum L[T] { N, C(T, L[T]) }\nfn f() -> L[Int] = C(1, C(true, N))");
    assert!(err.contains("expected L[Int], found L[Bool]"), "{err}");
    let err = compile_err("fn bad[T](x: T) -> Int = x + 1");
    assert!(
        err.contains(
            "`+` needs type T to implement trait 'Add'; bound the type parameter: `[T: Add]`"
        ),
        "{err}"
    );
    let err = compile_err(&format!("{opt}fn f(o: Option) -> Int = 0"));
    assert!(
        err.contains("takes 1 type argument(s), but 0 were given"),
        "{err}"
    );
    // A generic `pub` function is for other packages; it is not a module export.
    let wasm = ayu::compile("pub fn id[T](x: T) -> T = x\npub fn one() -> Int = id(1)").unwrap();
    let exports: Vec<String> = wasmparser::Parser::new(0)
        .parse_all(&wasm)
        .filter_map(|p| match p {
            Ok(wasmparser::Payload::ExportSection(r)) => Some(r),
            _ => None,
        })
        .flat_map(|r| r.into_iter().map(|e| e.unwrap().name.to_string()))
        .collect();
    assert!(exports.contains(&"one".to_string()), "{exports:?}");
    assert!(!exports.iter().any(|e| e.contains("id")), "{exports:?}");
    let err = compile_err(
        "struct W[T] { v: T }\nfn grow[T](x: T) -> Int = grow(W { v: x })\npub fn main() -> Int = grow(1)",
    );
    assert!(err.contains("too many generic instantiations"), "{err}");
}

// ---------------------------------------------------------- capabilities

#[test]
fn capabilities_must_be_declared() {
    let err = compile_err("fn helper() { print(1) }");
    assert!(
        err.contains("calling 'print' needs the capability Stdio, which 'helper' does not declare; add `with Stdio` to the signature of 'helper'"),
        "{err}"
    );
}

#[test]
fn capabilities_propagate_through_calls() {
    let src =
        "fn log(x: Int) with Stdio { print(x) }\nfn compute(x: Int) -> Int {\n  log(x)\n  x * 2\n}";
    let err = compile_err(src);
    assert!(
        err.contains("calling 'log' needs the capability Stdio, which 'compute' does not declare"),
        "{err}"
    );
    // Declaring it fixes the error, and extra capabilities are allowed.
    let ok = "fn log(x: Int) with Stdio { print(x) }\npub fn compute(x: Int) -> Int with Stdio, Clock {\n  log(x)\n  x * 2\n}";
    assert_eq!(call(ok, "compute", &[21]), Some(42));
    // Every capability propagates, the last one listed too.
    let err = compile_err("fn draw() -> Int with Dom = 1\nfn page() -> Int = draw()");
    assert!(
        err.contains("calling 'draw' needs the capability Dom"),
        "{err}"
    );
}

#[test]
fn capability_hint_extends_existing_clause() {
    let err = compile_err("fn f() with Clock { print(1) }");
    assert!(
        err.contains("change its clause to `with Stdio, Clock`"),
        "{err}"
    );
}

#[test]
fn capability_names_are_checked() {
    assert!(
        compile_err("fn f() with Network {}")
            .contains("unknown capability 'Network'; expected one of: Stdio, Fs, Net")
    );
    assert!(compile_err("fn f() with Net, Net {}").contains("capability 'Net' is listed twice"));
}

#[test]
fn with_clause_can_start_on_the_next_line() {
    let src = "pub fn f(x: Int) -> Int\n  with Stdio\n= {\n  print(x)\n  x + 1\n}";
    assert_eq!(call(src, "f", &[1]), Some(2));
}

#[test]
fn imports_are_named_after_capabilities() {
    let src = "pub fn main() with Stdio { print(1) }";
    assert_eq!(imports(&wasm_no_trace(src)), [pair("ayu:stdio", "print")]);
}

#[test]
fn caps_report() {
    let program = ayu::check(&example("generics")).unwrap();
    let report = ayu::caps::report(&program);
    assert!(
        report.contains("main             with Stdio  (exported)"),
        "{report}"
    );
    assert!(report.contains("length[Int]      pure"), "{report}");
    assert!(report.contains("ayu:stdio.print  (Stdio)"), "{report}");
}

// ------------------------------------------------------------- contracts

fn run_err(src: &str, name: &str, args: &[i64]) -> String {
    run(&wasm(src), name, args, false)
        .expect_err("expected a runtime failure")
        .to_string()
}

#[test]
fn example_contracts() {
    assert_eq!(printed(&example("contracts")), vec![7, 0, 10, 3628800]);
}

const FACT: &str = "
pub fn fact(n: Int) -> Int
  requires n >= 0
  ensures result >= 1
{
  if n == 0 { 1 } else { n * fact(n - 1) }
}
";

#[test]
fn requires_is_checked_on_call() {
    assert_eq!(call(FACT, "fact", &[5]), Some(120));
    let err = run_err(FACT, "fact", &[-1]);
    assert!(err.contains("precondition failed at 3:3"), "{err}");
    assert!(err.contains("'fact' requires n >= 0"), "{err}");
}

#[test]
fn ensures_is_checked_on_return() {
    let src = "pub fn inc(x: Int) -> Int ensures result > x = x - 1";
    let err = run_err(src, "inc", &[4]);
    assert!(
        err.contains("postcondition failed at 1:27: 'inc' ensures result > x"),
        "{err}"
    );
}

#[test]
fn loop_invariant_is_checked_at_each_test() {
    let src = "
pub fn f(n: Int) -> Int {
  var i = 0
  var s = 0
  while i < n
    invariant s == i * 2
    invariant i <= 3
  {
    i = i + 1
    if i == 2 { s = s + 2; continue }
    s = s + 2
  }
  s
}";
    assert_eq!(call(src, "f", &[3]), Some(6));
    let err = run_err(src, "f", &[5]);
    assert!(
        err.contains("loop invariant failed at 7:5 in 'f': i <= 3 does not hold"),
        "{err}"
    );
}

#[test]
fn loop_measure_must_go_down() {
    let src = "
pub fn f(n: Int, step: Int) -> Int {
  var i = 0
  while i < n decreases n - i {
    i = i + step
  }
  i
}";
    assert_eq!(call(src, "f", &[5, 2]), Some(6));
    // Ends with the measure at -1: only passes that run need it at least 0.
    assert_eq!(call(src, "f", &[0, 0]), Some(0));
    let err = run_err(src, "f", &[5, 0]);
    assert!(
        err.contains("loop measure failed at 4:15 in 'f': decreases n - i"),
        "{err}"
    );
}

#[test]
fn loop_clauses_parse_on_one_line_and_check_their_types() {
    let src = "pub fn f(n: Int) -> Int { var i = 0\n while i < n invariant i >= 0 decreases n - i { i = i + 1 }\n i }";
    assert_eq!(call(src, "f", &[4]), Some(4));
    let err = compile_err(
        "fn f(n: Int) -> Int { var i = 0\n while i < n decreases i < n { i = i + 1 }\n i }",
    );
    assert!(err.contains("expected Int"), "{err}");
    let err = compile_err(
        "fn f(n: Int) -> Int { var i = 0\n while i < n decreases i decreases n { i = i + 1 }\n i }",
    );
    assert!(err.contains("at most one `decreases`"), "{err}");
}

#[test]
fn a_hole_as_a_statement_is_unit() {
    let src = "
pub fn f(n: Int) -> Int {
  var s = 0
  ?work
  s
}";
    let prog = ayu::check(src).unwrap();
    assert_eq!(prog.holes[0].expected, "()");
    assert_eq!(
        prog.holes[0].bindings,
        [
            ("n".to_string(), "Int".to_string(), false),
            ("s".to_string(), "Int".to_string(), true)
        ]
    );
    let err = run_err(src, "f", &[3]);
    assert!(err.contains("reached the unfinished hole ?work"), "{err}");
}

#[test]
fn ensures_sees_early_returns() {
    let src = "
pub fn f(x: Int) -> Int
  ensures result >= 0
{
  if x < 0 {
    return x
  }
  x
}";
    assert_eq!(call(src, "f", &[3]), Some(3));
    assert!(run_err(src, "f", &[-3]).contains("postcondition failed"));
}

#[test]
fn contracts_can_call_pure_functions_and_match() {
    let src = "
// Option is built in
fn is_some(o: Option[Int]) -> Bool = match o { Some(_) => true, None => false }
pub fn get(flag: Bool, d: Int) -> Int
  ensures result >= d
{
  let o = if flag { Some(d + 1) } else { None }
  get_or(o, d)
}
fn get_or(o: Option[Int], d: Int) -> Int
  ensures match o { Some(v) => result == v, None => result == d }
  ensures is_some(o) || result == d
{
  match o { Some(v) => v, None => d }
}";
    assert_eq!(call(src, "get", &[1, 5]), Some(6));
    assert_eq!(call(src, "get", &[0, 5]), Some(5));
}

#[test]
fn contract_syntax() {
    // A contract may end in a variable before `= body`.
    let src = "pub fn f(x: Int, ok: Bool) -> Int requires ok = x";
    assert_eq!(call(src, "f", &[3, 1]), Some(3));
    // Clauses on separate lines, with the body on its own line.
    let src = "pub fn f(x: Int) -> Int
  requires x > 0
  requires x < 100
  = x * 2";
    assert_eq!(call(src, "f", &[3]), Some(6));
    assert!(run_err(src, "f", &[100]).contains("requires x < 100"));
}

#[test]
fn contract_errors() {
    assert!(compile_err("fn f(x: Int) -> Int requires x + 1 = x").contains("expected Bool"));
    assert!(
        compile_err("fn f(x: Int) -> Int requires result > 0 = x")
            .contains("unknown variable 'result'")
    );
    assert!(
        compile_err(
            "fn g() -> Bool with Stdio { print(1); true }
fn f(x: Int) -> Int with Stdio requires g() = x"
        )
        .contains("contracts may only call pure functions, but 'g' needs Stdio")
    );
    assert!(
        compile_err("fn f(result: Int) -> Int ensures result > 0 = result")
            .contains("hides the return value")
    );
    assert!(
        compile_err("fn f(x: Int) -> Int requires ?p = x").contains("not allowed in contracts")
    );
}

#[test]
fn unit_parameters_do_not_shift_locals() {
    let src = "
fn f(u: (), x: Int) -> Int ensures result > x = x + 1
pub fn main() -> Int { f((), 41) }";
    assert_eq!(call(src, "main", &[]), Some(42));
}

#[test]
fn sites_section_describes_contracts() {
    let all = ayu::runtime::sites(&wasm(FACT));
    // Each `Int` `+`, `-` and `*` is a site too, which fails on overflow,
    // unless the range analysis proves it cannot: `n - 1` runs where `n >= 0`
    // (the `requires`) and `n != 0`, an empty line.
    let ops: Vec<(usize, usize, &str)> = all
        .iter()
        .filter(|s| s.kind == "overflow" && s.func == "fact")
        .map(|s| (s.line, s.col, s.text.as_str()))
        .collect();
    assert_eq!(ops, [(6, 28, "*")]);
    // (The prelude's functions that are not compiled leave empty lines.)
    let sites: Vec<_> = all
        .iter()
        .filter(|s| !s.kind.is_empty() && s.kind != "overflow")
        .collect();
    let kinds: Vec<&str> = sites.iter().map(|s| s.kind.as_str()).collect();
    // Function sites for tracing come after the contract sites.
    assert_eq!(kinds, ["requires", "ensures", "fn"]);
    assert_eq!(sites[0].text, "n >= 0");
    assert_eq!((sites[1].line, sites[1].col), (4, 3));
    // No contracts, no holes and no trace points: no section.
    assert!(ayu::runtime::sites(&wasm_no_trace("pub fn f() -> Int = 1")).is_empty());
}

// ----------------------------------------------------------------- holes

const HOLE: &str = "
fn abs(x: Int) -> Int
  ensures result >= 0
{
  if x < 0 { ?negate } else { x }
}
fn double(x: Int) -> Int = x * 2
fn shout(x: Int) with Stdio { print(x) }
pub fn f(x: Int) -> Int = abs(x)
";

#[test]
fn holes_type_check_and_trap_when_reached() {
    assert_eq!(call(HOLE, "f", &[3]), Some(3));
    let err = run_err(HOLE, "f", &[-3]);
    assert!(
        err.contains("reached the unfinished hole ?negate in 'abs' at 5:14"),
        "{err}"
    );
}

#[test]
fn hole_report() {
    let program = ayu::check(HOLE).unwrap();
    let report = ayu::holes::report(&program, "x.ayu");
    assert!(
        report.contains("x.ayu:5:14: hole ?negate in 'abs' needs a value of type Int"),
        "{report}"
    );
    assert!(report.contains("in scope:     x: Int"), "{report}");
    assert!(report.contains("ensures:      result >= 0"), "{report}");
    assert!(
        report.contains("can call:     fn double(x: Int) -> Int"),
        "{report}"
    );
    // `abs` is pure, so code in its hole cannot call `shout`.
    assert!(!report.contains("shout"), "{report}");
}

#[test]
fn a_hole_lists_no_prelude_trait_methods_and_no_from_template() {
    let src = "trait Score { fn points(self) -> Int }\n\
               struct Card { rank: Int }\n\
               impl Score for Card { fn points(self) -> Int = self.rank }\n\
               struct Sql { text: String }\n\
               impl Template[String] for Sql {\n\
                 fn from_template(pieces: Array[String], parts: Array[String]) -> Sql = Sql { text: pieces.join(\"?\") }\n\
               }\n\
               fn f(c: Card) -> Int = ?todo\n";
    let program = ayu::check(src).unwrap();
    let report = ayu::holes::report(&program, "x.ayu");
    // The impl's method, which code can call, is listed ...
    assert!(report.contains("can call:     fn Card.points"), "{report}");
    // ... and neither the traits' own declarations (the prelude's included),
    // nor what only a template literal may call (SPEC §4).
    for hidden in [
        "Score.points",
        "Eq.eq",
        "Show.to_string",
        "Hole.hole",
        "from_template",
    ] {
        assert!(!report.contains(hidden), "{hidden} in {report}");
    }
}

#[test]
fn hole_report_json() {
    let json = ayu::holes::json("x.ayu", &ayu::check(HOLE));
    assert!(json.starts_with(r#"{"file":"x.ayu","ok":true,"holes":[{"name":"negate","function":"abs","line":5,"col":14,"expected":"Int","capabilities":[],"in_scope":[{"name":"x","type":"Int","mutable":false}],"requires":[],"ensures":["result >= 0"]"#), "{json}");
    let json = ayu::holes::json("x.ayu", &ayu::check("fn f() -> Int = \"x\""));
    assert!(json.contains(r#""ok":false"#), "{json}");
}

#[test]
fn hole_types_come_from_context() {
    let src = "
fn id[T](x: T) -> T { ?body }
fn pick(b: Bool) -> Bool { let y: Bool = ?y; b && y }
pub fn main() -> Int { id(1) + id(2) }";
    let program = ayu::check(src).unwrap();
    let holes: Vec<(&str, &str)> = program
        .holes
        .iter()
        .map(|h| (h.name.as_str(), h.expected.as_str()))
        .collect();
    // Generic functions report their holes once, with the type parameter.
    assert_eq!(holes, [("body", "T"), ("y", "Bool")]);
    assert!(
        compile_err("fn f() -> Int { let y = ?what; 1 }").contains("cannot infer the type of 'y'")
    );
}

#[test]
fn where_clauses_on_parameters_and_results() {
    let src = "
pub fn fact(n: Int where n >= 0) -> Int where result >= 1 {
  if n == 0 { 1 } else { n * fact(n - 1) }
}
pub fn clamp(x: Int, lo: Int, hi: Int where lo <= hi) -> Int =
  if x < lo { lo } else if x > hi { hi } else { x }
pub fn half(n: Int where n % 2 == 0) -> Int where result * 2 == n = n / 2
pub fn bad(n: Int) -> Int where result > n = n";
    assert_eq!(call(src, "fact", &[5]), Some(120));
    assert!(run_err(src, "fact", &[-1]).contains("'fact' requires n >= 0"));
    assert_eq!(call(src, "clamp", &[50, 0, 10]), Some(10));
    assert!(run_err(src, "clamp", &[5, 10, 0]).contains("'clamp' requires lo <= hi"));
    assert_eq!(call(src, "half", &[8]), Some(4));
    assert!(run_err(src, "half", &[7]).contains("precondition failed"));
    assert!(run_err(src, "bad", &[1]).contains("'bad' ensures result > n"));
}

#[test]
fn where_clauses_see_only_earlier_parameters() {
    let err = compile_err("fn f(lo: Int where lo <= hi, hi: Int) -> Int = lo");
    assert!(
        err.contains("'hi' is declared after this parameter"),
        "{err}"
    );
    assert!(
        compile_err("fn f(x: Int where result > 0) -> Int = x")
            .contains("unknown variable 'result'")
    );
    assert!(compile_err("fn f(x: Int where x) -> Int = x").contains("expected Bool"));
    // Hole reports and signatures show them as ordinary clauses.
    let program = ayu::check("fn f(x: Int, b: Bool where b) -> Int { ?h }").unwrap();
    let report = ayu::holes::report(&program, "x.ayu");
    assert!(report.contains("requires:     b"), "{report}");
    assert!(
        report.contains("fn f(x: Int, b: Bool) -> Int requires b"),
        "{report}"
    );
}

// ----------------------------------------------------------------- tests

use ayu::runtime::{TestResult, run_tests, test_names};

fn tests(src: &str) -> Vec<TestResult> {
    let wasm = ayu::compile_tests(src).unwrap_or_else(|e| panic!("compile error: {e}"));
    wasmparser::validate(&wasm).expect("generated module must validate");
    run_tests(&wasm, "")
}

fn check_err(src: &str) -> String {
    match ayu::check_mode(src, ayu::Mode::Test) {
        Ok(_) => panic!("expected a compile error"),
        Err(e) => e.to_string(),
    }
}

fn failures(src: &str) -> Vec<(String, String)> {
    tests(src)
        .into_iter()
        .filter_map(|r| r.failure.map(|f| (r.name, f)))
        .collect()
}

#[test]
fn example_tests_pass() {
    for name in ["fib", "contracts"] {
        let results = tests(&example(name));
        assert!(!results.is_empty(), "{name} has tests");
        assert!(results.iter().all(|r| r.failure.is_none()), "{results:?}");
    }
}

#[test]
fn tests_are_left_out_of_normal_builds() {
    let src = "pub fn one() -> Int = 1\ntest \"one\" { assert_eq(one(), 1) }";
    assert!(test_names(&wasm(src)).is_empty());
    let wasm = ayu::compile_tests(src).unwrap();
    assert_eq!(test_names(&wasm), ["one"]);
    // A function named `test` is still allowed.
    assert_eq!(
        call("pub fn test(x: Int) -> Int = x", "test", &[3]),
        Some(3)
    );
}

#[test]
fn assertion_failures_explain_themselves() {
    let src = "
fn add(a: Int, b: Int) -> Int = a + b + 1
fn even(n: Int) -> Bool = n % 2 == 0
test \"add\" { assert_eq(add(2, 2), 4) }
test \"even\" { assert_eq(even(3), true) }
test \"plain\" { assert(add(1, 1) == 2) }
test \"passes\" { assert(even(2)) }";
    assert_eq!(
        failures(src),
        [
            (
                "add".to_string(),
                "assertion failed at 4:14 in test \"add\": left = 5, right = 4".to_string()
            ),
            (
                "even".to_string(),
                "assertion failed at 5:15 in test \"even\": left = false, right = true".to_string()
            ),
            (
                "plain".to_string(),
                "assertion failed at 6:16 in test \"plain\"".to_string()
            ),
        ]
    );
}

#[test]
fn each_side_of_assert_eq_is_evaluated_once() {
    let src = "
fn show(x: Int) -> Int with Stdio { print(x); x }
test \"once\" with Stdio { assert_eq(show(1), show(2)) }";
    let results = tests(src);
    assert_eq!(results[0].output, [1, 2]);
    assert!(
        results[0]
            .failure
            .as_ref()
            .unwrap()
            .contains("left = 1, right = 2")
    );
}

#[test]
fn tests_report_contracts_holes_and_traps() {
    let src = "
fn pos(n: Int where n > 0) -> Int = n
test \"contract\" { let _ = pos(0) }
test \"hole\" { let x: Int = ?todo; assert(x > 0) }
test \"trap\" { let _ = 1 / 0 }";
    let f = failures(src);
    assert!(
        f[0].1
            .contains("precondition failed at 2:15: 'pos' requires n > 0"),
        "{f:?}"
    );
    assert!(
        f[1].1.contains("unfinished hole ?todo in test \"hole\""),
        "{f:?}"
    );
    assert_eq!(f[2].1, "division by zero at 5:25 in test \"trap\"", "{f:?}");
}

#[test]
fn tests_run_in_fresh_instances_and_keep_output() {
    let src = "
fn show(x: Int) with Stdio { print(x) }
test \"a\" with Stdio { show(1); assert(false) }
test \"b\" with Stdio { show(2) }";
    let results = tests(src);
    assert_eq!(results[0].output, [1]);
    assert_eq!(results[1].output, [2]);
    assert!(results[1].failure.is_none());
    let line = results[0].to_json();
    assert!(
        line.starts_with(r#"{"test":"a","result":"fail","#),
        "{line}"
    );
    assert!(line.contains(r#""output":[1]"#), "{line}");
}

#[test]
fn test_errors() {
    let err = check_err("test \"x\" { 1 }");
    assert!(
        err.contains("a test block must not produce a value"),
        "{err}"
    );
    let err = check_err("test \"x\" { }\ntest \"x\" { }");
    assert!(
        err.contains("there is already a test named \"x\" (line 1)"),
        "{err}"
    );
    let err = check_err("fn f() with Stdio { print(1) }\ntest \"x\" { f() }");
    assert!(err.contains("which 'test \"x\"' does not declare"), "{err}");
    assert!(
        compile_err("fn f() -> Int { assert_eq(Nil, Nil); 1 }\nenum L { Nil }")
            .contains("assert_eq needs type L to implement trait 'Eq'")
    );
    assert!(compile_err("fn assert(x: Bool) { }").contains("builtin"));
    assert!(
        compile_err("fn f(x: Int) -> Int requires assert(x > 0) = x")
            .contains("not allowed in contracts")
    );
}

// --------------------------------------------------------------- tracing

use ayu::runtime::{RunOptions, run_with};
use ayu::trace::Span;

/// Runs `name` with tracing on and returns the spans as (name, parent name, error?).
fn traced(src: &str, name: &str, args: &[i64]) -> Vec<Span> {
    let wasm = wasm(src);
    let options = RunOptions {
        trace: true,
        ..RunOptions::default()
    };
    let (host, failure) = match run_with(&wasm, name, args, options) {
        Ok((_, host)) => (host, None),
        Err(e) => {
            let f = e.downcast::<ayu::runtime::Failure>().unwrap();
            (f.host, Some(f.message))
        }
    };
    let rec = host.trace.unwrap();
    ayu::trace::all_spans(
        &rec,
        &ayu::runtime::sites(&wasm),
        rec.now(),
        failure.as_deref(),
    )
}

#[test]
fn trace_costs_of_lint_findings() {
    // `g` runs inside `map`'s calls of a closure: it counts for `f` at any
    // depth. Each call of `f` is measured for itself, recursion included.
    let src = "
fn g(x: Int) -> Int = x + 1
fn f(n: Int) -> Int {
  let ys = (0..n).to_list().map(fn(x: Int) -> Int { g(x) })
  if n > 0 { ys.len() + f(n - 1) } else { 0 }
}
pub fn main() -> Int = f(3)
";
    let spans = traced(src, "main", &[]);
    let c = ayu::trace::cost(&spans, "f", Some("g"));
    assert_eq!((c.calls, c.inner, c.most), (4, 3 + 2 + 1, 3));
    assert!(c.ns > 0);
    let own = ayu::trace::cost(&spans, "f", None);
    assert_eq!((own.calls, own.inner), (4, 0));
    assert!(own.ns > 0 && own.ns <= ayu::trace::run_time(&spans));
    let none = ayu::trace::cost(&spans, "main", Some("missing"));
    assert_eq!((none.calls, none.inner, none.ns), (1, 0, 0));
}

fn tree(spans: &[Span]) -> Vec<String> {
    spans
        .iter()
        .map(|s| {
            let parent = s.parent.map_or("-", |p| spans[p].name.as_str());
            let error = if s.error.is_some() { " !" } else { "" };
            format!("{} <- {parent}{error}", s.name)
        })
        .collect()
}

#[test]
fn every_call_is_a_span() {
    let spans = traced(&example("fib"), "fib", &[3]);
    assert_eq!(
        tree(&spans),
        [
            "fib <- -",
            "fib <- fib",
            "fib <- fib",
            "fib <- fib",
            "fib <- fib"
        ]
    );
    assert!(spans.iter().all(|s| s.start <= s.end && s.line == 3));
    // Generic instances are named after their type arguments.
    let spans = traced(&example("generics"), "main", &[]);
    assert!(
        spans.iter().any(|s| s.name == "length[Int]"),
        "{:?}",
        tree(&spans)
    );
}

#[test]
fn early_returns_and_ensures_close_their_spans() {
    let src = "
fn first_neg(a: Int, b: Int) -> Int {
  if a < 0 {
    return a
  }
  b
}
fn checked(x: Int) -> Int ensures result >= x = first_neg(x, x + 1)
pub fn main() -> Int = checked(1) + checked(2)";
    let spans = traced(src, "main", &[]);
    assert_eq!(
        tree(&spans),
        [
            "main <- -",
            "checked <- main",
            "first_neg <- checked",
            "checked <- main",
            "first_neg <- checked",
        ]
    );
    let src =
        "fn f(x: Int) -> Int { if x > 0 { return x }; 0 }\npub fn main() -> Int = f(1) + f(-1)";
    assert_eq!(
        tree(&traced(src, "main", &[])),
        ["main <- -", "f <- main", "f <- main"]
    );
}

#[test]
fn a_failure_marks_the_open_spans() {
    let src = "
fn pos(n: Int where n > 0) -> Int = n
fn go(x: Int) -> Int = pos(x - 5)
pub fn main() -> Int = go(3)";
    let spans = traced(src, "main", &[]);
    assert_eq!(tree(&spans), ["main <- - !", "go <- main !", "pos <- go !"]);
    assert!(
        spans[2]
            .error
            .as_ref()
            .unwrap()
            .contains("'pos' requires n > 0")
    );
    assert!(
        spans[0]
            .error
            .as_ref()
            .unwrap()
            .contains("in a call made from here")
    );
}

#[test]
fn tracing_is_off_unless_the_host_enables_it() {
    let (_, host) = run(&wasm(&example("fib")), "fib", &[10], false).unwrap();
    assert!(host.trace.is_none());
    // A module built without trace points still runs, and records nothing.
    let wasm = wasm_no_trace(&example("fib"));
    let options = RunOptions {
        trace: true,
        ..RunOptions::default()
    };
    let (result, host) = run_with(&wasm, "fib", &[10], options).unwrap();
    assert_eq!(result, Some(55));
    assert!(host.trace.unwrap().events.is_empty());
}

fn span(name: &str, start: u64, end: u64, parent: Option<usize>) -> Span {
    Span {
        name: name.into(),
        line: 1,
        col: 1,
        start,
        end,
        parent,
        tid: 0,
        error: None,
        client: None,
    }
}

/// What an export sends, for each version of OpenTelemetry's conventions
/// Ayu writes (SPEC §12.7): kept in tests/data/otlp, so that a changed name
/// or shape shows in a pull request's diff. `AYU_UPDATE_SNAPSHOTS=1` writes
/// them again.
#[test]
fn otlp_exports_are_snapshots() {
    use ayu::semconv::Name;
    use ayu::semconv::{Otel, Version};
    use ayu::trace::{Attr, ClientNote};
    let mut spans = vec![
        span("main", 0, 3_000, None),
        span("fetch", 500, 2_500, Some(0)),
        span("GET", 1_000, 2_000, Some(1)),
    ];
    spans[1].error = Some("boom".into());
    spans[2].tid = 1;
    spans[2].client = Some(ClientNote {
        name: "GET".into(),
        attrs: vec![
            (Name::HttpRequestMethod, Attr::Str("GET".into())),
            (Name::ServerAddress, Attr::Str("api.example.com".into())),
            (Name::ServerPort, Attr::Int(443)),
            (Name::UrlScheme, Attr::Str("https".into())),
            (Name::HttpResponseStatusCode, Attr::Int(503)),
            (Name::ErrorType, Attr::Str("503".into())),
        ],
        error: Some("503".into()),
    });
    let cases = [
        (
            "1.26",
            Otel {
                version: Version::V1_26,
                also: None,
                development: false,
            },
        ),
        (
            "1.45",
            Otel {
                version: Version::V1_45,
                also: None,
                development: false,
            },
        ),
        (
            "1.45+1.26",
            Otel {
                version: Version::V1_45,
                also: Some(Version::V1_26),
                development: false,
            },
        ),
        (
            "1.45+development",
            Otel {
                version: Version::V1_45,
                also: None,
                development: true,
            },
        ),
    ];
    for (name, otel) in cases {
        let got = ayu::trace::otlp_json(&spans, "svc", "main.ayu", 1_000_000_000, 7, otel)
            .replace(env!("CARGO_PKG_VERSION"), "<ayu version>")
            + "\n";
        let path = format!("tests/data/otlp/{name}.json");
        if std::env::var_os("AYU_UPDATE_SNAPSHOTS").is_some() {
            std::fs::create_dir_all("tests/data/otlp").unwrap();
            std::fs::write(&path, &got).unwrap();
        }
        let want = std::fs::read_to_string(&path)
            .unwrap_or_else(|_| panic!("{path} is missing; run with AYU_UPDATE_SNAPSHOTS=1"));
        assert_eq!(
            got, want,
            "{path} differs; if the change is meant, run with AYU_UPDATE_SNAPSHOTS=1 and review it"
        );
    }
}

/// Every attribute name an export writes comes from the table in
/// src/semconv.rs (SPEC §12.7): none is written anywhere else.
#[test]
fn otel_names_come_from_one_table() {
    let names: Vec<&str> = ayu::semconv::NAMES
        .iter()
        .flat_map(|n| ayu::semconv::VERSIONS.iter().filter_map(|v| n.key(*v)))
        .collect();
    for file in [
        "src/trace.rs",
        "src/runtime/http.rs",
        "src/log.rs",
        "src/exe.rs",
        "src/main.rs",
    ] {
        let src = std::fs::read_to_string(file).unwrap();
        for name in &names {
            assert!(
                !src.contains(&format!("\"{name}\"")),
                "{file} writes \"{name}\" itself; take it from ayu::semconv"
            );
        }
    }
}

#[test]
fn profile_counts_self_and_total_time() {
    // main [0, 100) calls f [10, 60), which calls f [20, 40) recursively, then g [70, 90).
    let spans = [
        span("main", 0, 100_000, None),
        span("f", 10_000, 60_000, Some(0)),
        span("f", 20_000, 40_000, Some(1)),
        span("g", 70_000, 90_000, Some(0)),
    ];
    let p = ayu::trace::profile(&spans);
    // f: self 30 + 20 = 50us; total counts only the outermost call: 50us.
    assert!(
        p.table.contains("     0.050ms      0.050ms          2  f"),
        "{}",
        p.table
    );
    assert!(
        p.table
            .contains("     0.030ms      0.100ms          1  main"),
        "{}",
        p.table
    );
    assert_eq!(p.folded, "main 30\nmain;f 30\nmain;f;f 20\nmain;g 20\n");
}

#[test]
fn trace_outputs() {
    let mut spans = vec![
        span("main", 0, 2_000, None),
        span("f \"x\"", 500, 1_500, Some(0)),
    ];
    spans[1].error = Some("boom".into());
    let chrome = ayu::trace::chrome_json(&spans, "a.ayu");
    assert!(chrome.starts_with(r#"{"displayTimeUnit":"ms","traceEvents":[{"name":"thread_name","ph":"M","pid":1,"tid":0,"args":{"name":"main"}},{"name":"main","ph":"X","pid":1,"tid":0,"ts":0.000,"dur":2.000,"#), "{chrome}");
    assert!(
        chrome.contains(r#""name":"f \"x\"""#) && chrome.contains(r#""error":"boom""#),
        "{chrome}"
    );

    let otlp = ayu::trace::otlp_json(&spans, "svc", "a.ayu", 1_000_000_000, 7, Default::default());
    assert!(
        otlp.contains(r#"{"key":"service.name","value":{"stringValue":"svc"}}"#),
        "{otlp}"
    );
    assert!(
        otlp.contains(r#""startTimeUnixNano":"1000000500","endTimeUnixNano":"1000001500""#),
        "{otlp}"
    );
    assert!(
        otlp.contains(r#"{"key":"code.lineno","value":{"intValue":"1"}}"#),
        "{otlp}"
    );
    assert!(
        otlp.contains(r#""status":{"code":2,"message":"boom"}"#),
        "{otlp}"
    );
    // Both spans share the trace id; the child points at the parent.
    let field = |name: &str| -> Vec<String> {
        otlp.split(&format!("\"{name}\":\""))
            .skip(1)
            .map(|s| s[..s.find('"').unwrap()].to_string())
            .collect()
    };
    let (traces, ids, parents) = (field("traceId"), field("spanId"), field("parentSpanId"));
    assert_eq!(traces.len(), 2);
    assert_eq!(traces[0], traces[1]);
    assert_eq!(traces[0].len(), 32);
    assert_eq!(parents, [ids[0].clone()]);
}

#[test]
fn caps_lists_trace_imports_apart_from_capabilities() {
    let report = ayu::caps::report(&ayu::check("pub fn f() -> Int = 1").unwrap());
    assert!(
        report.contains("imports: none (the module cannot touch the outside world)"),
        "{report}"
    );
    assert!(
        report.contains("observability (not a capability; only observes)"),
        "{report}"
    );
}

// ---------------------------------------------------------------- names

#[test]
fn functions_are_named_in_the_module() {
    let wasm = wasm(&example("contracts"));
    let mut names = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
        if let Ok(wasmparser::Payload::CustomSection(c)) = payload
            && let wasmparser::KnownCustom::Name(reader) = c.as_known()
        {
            for sub in reader {
                if let Ok(wasmparser::Name::Function(map)) = sub {
                    for n in map {
                        names.push(n.unwrap().name.to_string());
                    }
                }
            }
        }
    }
    assert_eq!(
        names,
        [
            "ayu:stdio.print",
            "ayu:trace.enter",
            "ayu:trace.exit",
            "max",
            "clamp",
            "fact",
            "main",
            "ayu.alloc",
            "max.body",
            "clamp.body",
            "fact.body",
        ]
    );
}

#[test]
fn unit_takes_methods_and_traits() {
    let src = r#"
trait Name { fn name(self) -> String }
impl Name for () { fn name(self) -> String = "nothing" }
impl Name for Int { fn name(self) -> String = "int" }
fn say[T: Name](x: T) -> String = x.name()
pub fn main() -> Int = say(()).len() * 10 + ().name().len() - say(1).len()
"#;
    assert_eq!(call(src, "main", &[]), Some(7 * 10 + 7 - 3));
    let err = compile_err("impl fn(Int) -> Int { fn f(self) -> Int = 1 }");
    assert!(
        err.contains("methods can be defined for named types and () only"),
        "{err}"
    );
}

#[test]
fn traps_say_where_they_happened() {
    let src = "
fn a(n: Int) -> Int = b(n) + 1
fn b(n: Int) -> Int = if n == 0 { 1 / n } else { a(n - 1) }
pub fn main() -> Int = a(1)
pub fn deep(n: Int) -> Int = if n == 0 { 0 } else { 1 + deep(n - 1) }
fn id[T](x: T) -> T = x
pub fn generic() -> Int = id(1) / 0";
    // Division by zero is a failure of the division's site.
    let err = run(&wasm(src), "main", &[], false).unwrap_err().to_string();
    assert_eq!(err, "division by zero at 3:37 in 'b'");
    let err = run(&wasm(src), "deep", &[100_000_000], false)
        .unwrap_err()
        .to_string();
    assert!(
        err.starts_with("runtime error: wasm trap: call stack exhausted in deep x"),
        "{err}"
    );
    let err = run(&wasm(src), "generic", &[], false)
        .unwrap_err()
        .to_string();
    assert_eq!(err, "division by zero at 7:33 in 'generic'");
}

// -------------------------------------------------------------- threads

#[test]
fn example_spawn() {
    assert_eq!(
        printed(&example("spawn")),
        vec![75025, 46368, 0, 17710, 17711]
    );
}

const THREADS: &str = "
fn fib(n: Int) -> Int = if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
fn pos(n: Int where n > 0) -> Int = n
fn bad(x: Int) -> Int = pos(x)
fn slow(n: Int) -> Int { var i = 0; while i < n { i = i + 1 }; i }
fn id[T](x: T) -> T = x
fn inner(n: Int) -> Int with Spawn { (spawn fib(n)).join().unwrap_or(0) + 1 }
fn flag(b: Bool, u: (), n: Int) -> Bool = b && n > 0
struct Point { x: Int, y: Int }
fn norm(p: Point) -> Int = p.x * p.x + p.y * p.y

pub fn par(n: Int) -> Int with Spawn {
  let a = spawn fib(n)
  let b = spawn fib(n - 1)
  a.join().unwrap_or(0) + b.join().unwrap_or(0)
}
pub fn nested(n: Int) -> Int with Spawn = (spawn inner(n)).join().unwrap_or(0)
pub fn generic() -> Int with Spawn = (spawn id(41)).join().unwrap_or(0) + 1
pub fn values() -> Bool with Spawn = (spawn flag(true, (), 3)).join().unwrap_or(false)
pub fn heap() -> Int with Spawn = (spawn norm(Point { x: 3, y: 4 })).join().unwrap_or(0)
pub fn many() -> Int with Spawn {
  var i = 0
  var total = 0
  while i < 40 {
    total = total + (spawn slow(i)).join().unwrap_or(0)
    i = i + 1
  }
  total
}
pub fn child_fails() -> Int with Spawn = (spawn bad(0)).join().unwrap_or(0)
pub fn unjoined() -> Int with Spawn {
  let t = spawn slow(1000)
  7
}
fn fire() with Spawn { let _ = spawn bad(0) }
pub fn unjoined_fails() -> Int with Spawn { fire(); 1 }
fn start(n: Int) -> Task[Int] with Spawn = spawn slow(n)
fn start_bad() -> Task[Int] with Spawn {
  let t = spawn bad(0)
  t
}
pub fn handed_over() -> Int with Spawn = start(5).join().unwrap_or(0) + start(6).join().unwrap_or(0)
pub fn handed_over_fails() -> Int with Spawn {
  let t = start_bad()
  2
}
pub fn school_value() -> Int with Spawn {
  let a = school {
    let x = spawn slow(3)
    let y = spawn slow(4)
    x.join().unwrap_or(0) + y.join().unwrap_or(0)
  }
  let t = school { spawn slow(9) }
  a + t.join().unwrap_or(0)
}
pub fn school_fails() -> Int with Spawn {
  let a = school {
    spawn bad(0)
    1
  }
  a
}
pub fn many_unjoined(n: Int) -> Int with Spawn {
  var i = 0
  while i < n { spawn slow(i); i = i + 1 }
  n
}
fn said(r: Result[Int, String]) -> Int = match r {
  Ok(v) => v,
  Err(m) => if m == \"precondition failed at 3:15: 'pos' requires n > 0; the caller passed arguments that break it\" { -1 } else { -2 },
}
pub fn caught(n: Int) -> Int with Spawn = said((spawn bad(n)).try_join())
pub fn caught_twice() -> Int with Spawn {
  let t = spawn bad(0)
  said(t.try_join()) + said(t.try_join())
}
pub fn joined_after_caught() -> Int with Spawn {
  let t = spawn bad(0)
  let _ = t.try_join()
  t.join().unwrap_or(0)
}
pub fn guarded(n: Int) -> Int with Spawn {
  var i = 0
  var failed = 0
  while i < n {
    let t = spawn bad(i % 2)
    spawn slow(i)
    if said(t.try_join()) < 0 { failed = failed + 1 }
    i = i + 1
  }
  failed
}
// Never ends unless a failure stops it: the school throws it at a spawn.
pub fn endless() -> Int with Spawn {
  var i = 0
  while true {
    spawn bad(0)
    i = i + 1
  }
  i
}
pub fn caught_text() -> Result[Int, String] with Spawn = (spawn half(3)).try_join()
fn half(n: Int) -> Int {
  assert(n % 2 == 0)
  n / 2
}
";

#[test]
fn spawn_runs_calls_on_threads() {
    assert_eq!(call(THREADS, "par", &[20]), Some(6765 + 4181));
    assert_eq!(call(THREADS, "nested", &[10]), Some(56));
    assert_eq!(call(THREADS, "generic", &[]), Some(42));
    assert_eq!(call(THREADS, "values", &[]), Some(1));
    assert_eq!(call(THREADS, "heap", &[]), Some(25));
    assert_eq!(call(THREADS, "many", &[]), Some(39 * 40 / 2));
}

#[test]
fn a_failing_task_fails_the_run() {
    let err = run_err(THREADS, "child_fails", &[]);
    assert!(
        err.starts_with("precondition failed at 3:15: 'pos' requires n > 0"),
        "{err}"
    );
}

#[test]
fn functions_wait_for_the_tasks_they_spawn() {
    assert_eq!(call(THREADS, "unjoined", &[]), Some(7));
    // A failure in a task nobody joins reaches the function that spawned it.
    let err = run_err(THREADS, "unjoined_fails", &[]);
    assert!(err.starts_with("precondition failed at 3:15"), "{err}");
    // Many finished tasks are pruned as the loop goes.
    assert_eq!(call(THREADS, "many_unjoined", &[2000]), Some(2000));
}

#[test]
fn a_returned_task_is_handed_to_the_caller() {
    assert_eq!(call(THREADS, "handed_over", &[]), Some(11));
    // The caller adopts it, so its failure is not lost.
    let err = run_err(THREADS, "handed_over_fails", &[]);
    assert!(err.starts_with("precondition failed at 3:15"), "{err}");
}

#[test]
fn school_blocks() {
    assert_eq!(call(THREADS, "school_value", &[]), Some(16));
    let err = run_err(THREADS, "school_fails", &[]);
    assert!(err.starts_with("precondition failed at 3:15"), "{err}");
    assert_eq!(
        compile_err("fn f() -> Int = 1\npub fn g() -> Int with Spawn { school { return 1 } }"),
        "2:41: `return` inside a `school` block is not supported yet; let the block end instead"
    );
}

#[test]
fn try_join_turns_a_failure_into_a_value() {
    assert_eq!(call(THREADS, "caught", &[5]), Some(5));
    assert_eq!(call(THREADS, "caught", &[0]), Some(-1));
    // The same result again; the school does not throw a handled failure.
    assert_eq!(call(THREADS, "caught_twice", &[]), Some(-2));
    // `join` still fails with it.
    let err = run_err(THREADS, "joined_after_caught", &[]);
    assert!(err.starts_with("precondition failed at 3:15"), "{err}");
    // Handled tasks are pruned from a long-running school like finished ones.
    assert_eq!(call(THREADS, "guarded", &[2000]), Some(1000));
    // A failure nobody can handle any more still stops a loop that never ends.
    let err = run_err(THREADS, "endless", &[]);
    assert!(err.starts_with("precondition failed at 3:15"), "{err}");
}

// ------------------------------------------------------------ cancellation

const CANCEL: &str = r#"
fn said[T](r: Result[Result[T, String], String]) -> String with Stdio = match r {
  Ok(Ok(_)) => "ok",
  Ok(Err(why)) => why,
  Err(why) => "join: ${why}",
}

// Waits for a value that never comes; `?` passes the cancellation on.
fn waiter(ch: Chan[Int]) -> Result[Int, String] with Spawn {
  let v = ch.recv()?
  Ok(v + 1)
}
pub fn woken() with Spawn, Stdio, Clock {
  let ch: Chan[Int] = chan(0)
  let t = spawn waiter(ch)
  let _ = sleep(Duration.ms(20)) // long enough for it to be waiting
  t.cancel()
  print(said(t.join()))
}

fn sleeper() -> Result[Int, String] with Spawn, Clock {
  sleep(Duration.ms(60000))?
  Ok(1)
}
pub fn woken_from_sleep() with Spawn, Stdio, Clock {
  let t = spawn sleeper()
  let _ = sleep(Duration.ms(20))
  t.cancel()
  print(said(t.join()))
}

// Waits in a `select`, which a cancellation does not interrupt.
fn gated(gate: Chan[Int]) -> Int with Spawn = select { v = gate.recv() => v }

// The joined task goes on waiting, so the `Err` comes from the cancelled
// task's own `join`. The gate opens only once `join` has given its result,
// so the joined task cannot have ended first.
fn joiner(gate: Chan[Int], out: Chan[String]) with Spawn {
  let t = spawn gated(gate)
  let _ = out.send(match t.join() {
    Ok(n) => "${n}",
    Err(why) => "join: ${why}",
  })
}
pub fn cancelled_joiner() with Spawn, Stdio, Clock {
  let gate: Chan[Int] = chan(1)
  let out: Chan[String] = chan(1)
  let t = spawn joiner(gate, out)
  let _ = sleep(Duration.ms(20))
  t.cancel()
  print(out.recv().unwrap_or("?"))
  let _ = gate.send(1) // lets the joined task end
  let _ = t.join()
}

// A cancellation reaches the tasks a task spawned. The grandchild's send
// still happens: a send that need not wait does not stop.
fn grandchild(ch: Chan[Int], out: Chan[String]) with Spawn {
  let got = match ch.recv() {
    Ok(_) => "value",
    Err(why) => why,
  }
  let _ = out.send(got)
}
fn child(ch: Chan[Int], out: Chan[String], gate: Chan[Int]) -> Int with Spawn {
  spawn grandchild(ch, out)
  gated(gate)
}
pub fn grandchildren() with Spawn, Stdio, Clock {
  let ch: Chan[Int] = chan(0)
  let out: Chan[String] = chan(1)
  let gate: Chan[Int] = chan(1)
  let t = spawn child(ch, out, gate)
  let _ = sleep(Duration.ms(20))
  t.cancel()
  let _ = gate.send(1)
  let _ = t.join()
  print(out.recv().unwrap_or("nothing"))
}

// A loop with no wait asks `cancelled()` itself.
fn spin() -> Int with Spawn {
  var rounds = 0
  while !cancelled() { rounds = rounds + 1 }
  7
}
pub fn checks() with Spawn, Stdio, Clock {
  let t = spawn spin()
  let _ = sleep(Duration.ms(5))
  t.cancel()
  print(t.join().unwrap_or(0))
}

// Cancelling a task that has ended does nothing.
fn five() -> Int = 5
pub fn ended() with Spawn, Stdio {
  let t = spawn five()
  print(t.join().unwrap_or(0))
  t.cancel()
  print(t.join().unwrap_or(0))
  print(if cancelled() { "main cancelled" } else { "main goes on" })
}

// `for` over a channel ends when the task is cancelled; `try_join` in a
// cancelled task gives `Err("cancelled")`. The joined task waits in a
// `select` until the gate opens, which happens only once `try_join` has
// given its result, so it cannot have ended first.
fn drain(ch: Chan[Int]) -> Int with Spawn {
  var n = 0
  for v in ch { n = n + v }
  -1
}
fn tries(gate: Chan[Int], out: Chan[String]) with Spawn {
  let t = spawn gated(gate)
  let _ = out.send(match t.try_join() {
    Ok(n) => "${n}",
    Err(why) => why,
  })
}
pub fn loops_and_tries() with Spawn, Stdio, Clock {
  let ch: Chan[Int] = chan(0)
  let gate: Chan[Int] = chan(1)
  let out: Chan[String] = chan(1)
  let d = spawn drain(ch)
  let t = spawn tries(gate, out)
  let _ = sleep(Duration.ms(20))
  d.cancel()
  t.cancel()
  print(d.join().unwrap_or(0))
  print(out.recv().unwrap_or("?"))
  let _ = gate.send(1) // lets the joined task end
  let _ = t.join()
}
"#;

#[test]
fn cancel_wakes_a_task_waiting_on_a_channel() {
    assert_eq!(
        run(&wasm(CANCEL), "woken", &[], false).unwrap().1.output,
        ["cancelled"]
    );
}

#[test]
fn cancel_interrupts_sleep() {
    let start = std::time::Instant::now();
    assert_eq!(
        run(&wasm(CANCEL), "woken_from_sleep", &[], false)
            .unwrap()
            .1
            .output,
        ["cancelled"]
    );
    assert!(start.elapsed() < std::time::Duration::from_secs(30));
}

#[test]
fn a_cancelled_task_stops_joining() {
    assert_eq!(
        run(&wasm(CANCEL), "cancelled_joiner", &[], false)
            .unwrap()
            .1
            .output,
        ["join: cancelled"]
    );
}

#[test]
fn cancel_reaches_the_tasks_a_task_spawned() {
    assert_eq!(
        run(&wasm(CANCEL), "grandchildren", &[], false)
            .unwrap()
            .1
            .output,
        ["cancelled"]
    );
}

#[test]
fn a_loop_checks_cancelled() {
    assert_eq!(
        run(&wasm(CANCEL), "checks", &[], false).unwrap().1.output,
        [7]
    );
}

#[test]
fn cancelling_an_ended_task_does_nothing() {
    let out = run(&wasm(CANCEL), "ended", &[], false).unwrap().1.output;
    assert_eq!(out[0], 5);
    assert_eq!(out[1], 5);
    assert_eq!(out[2], "main goes on");
}

#[test]
fn for_loops_end_and_try_join_gives_err_when_cancelled() {
    let out = run(&wasm(CANCEL), "loops_and_tries", &[], false)
        .unwrap()
        .1
        .output;
    assert_eq!(out[0], -1);
    assert_eq!(out[1], "cancelled");
    assert_eq!(out.len(), 2);
}

#[test]
fn cancellation_is_deterministic_under_the_scheduler() {
    let src = r#"
fn waiter(ch: Chan[Int]) -> Result[Int, String] with Spawn {
  let v = ch.recv()?
  Ok(v)
}
fn child(ch: Chan[Int]) -> Result[Int, String] with Spawn {
  let t = spawn waiter(ch)
  match t.join() {
    Ok(r) => r,
    Err(why) => Err("child: ${why}"),
  }
}
fn sender(ch: Chan[Int]) -> Result[(), String] with Spawn {
  ch.send(1)?
  Ok(())
}
test "a waiting task is woken" with Spawn {
  let ch: Chan[Int] = chan(0)
  let t = spawn waiter(ch)
  t.cancel()
  assert_eq(t.join(), Ok(Err("cancelled")))
}
test "the tasks below are cancelled too" with Spawn {
  let ch: Chan[Int] = chan(0)
  let t = spawn child(ch)
  t.cancel()
  let r = t.join().unwrap_or(Ok(0))
  assert(r == Err("cancelled") || r == Err("child: cancelled"))
}
test "an unbuffered send nobody takes gives Err" with Spawn {
  let ch: Chan[Int] = chan(0)
  let t = spawn sender(ch)
  t.cancel()
  assert(t.join().unwrap_or(Ok(())).is_err())
}
"#;
    let wasm = ayu::compile_tests(src).unwrap();
    for preemptions in [None, Some(2)] {
        let results = ayu::runtime::run_tests_with(
            &wasm,
            "",
            ayu::runtime::TestOptions {
                explore: 200,
                preemptions,
                ..Default::default()
            },
        );
        for r in results {
            assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
        }
    }
}

/// Stage 3 of cancellation: the `cancelled()` arm of `select`, and school
/// deadlines.
const CANCEL_STAGE3: &str = r#"
// Waits in a select with a `cancelled()` arm.
fn picker(ch: Chan[Int]) -> String with Spawn = select {
  v = ch.recv() => "got ${v}"
  cancelled() => "cancelled"
}

// Is cancelled before it selects: the arm is ready at once.
fn late_picker(ch: Chan[Int]) -> String with Spawn {
  while !cancelled() {}
  picker(ch)
}

// A select without the arm goes on waiting in a cancelled task: it has no
// `Err` to give.
fn plain(ch: Chan[Int]) -> String with Spawn = select {
  v = ch.recv() => "got ${v}"
}

pub fn select_arms() with Spawn, Stdio, Clock {
  let ch: Chan[Int] = chan(1)
  let t = spawn picker(ch)
  let _ = sleep(Duration.ms(20)) // long enough for it to be waiting
  t.cancel()
  print(t.join().unwrap_or("?"))

  let u = spawn late_picker(ch)
  u.cancel()
  print(u.join().unwrap_or("?"))

  // A ready arm is taken even in a cancelled task, as a `recv` that need
  // not wait completes.
  let _ = ch.send(5)
  let v = spawn late_picker(ch)
  v.cancel()
  print(v.join().unwrap_or("?"))

  let w = spawn plain(ch)
  w.cancel()
  let _ = sleep(Duration.ms(50))
  let _ = ch.send(6) // what it waits for
  print(w.join().unwrap_or("?"))
}

fn slow() -> Result[Int, String] with Spawn, Clock {
  sleep(Duration.ms(60000))?
  Ok(1)
}
fn fast(n: Int) -> Result[Int, String] with Spawn, Clock {
  sleep(Duration.ms(10))?
  Ok(n)
}
fn stuck(ch: Chan[Int]) -> Result[Int, String] with Spawn {
  let v = ch.recv()?
  Ok(v)
}
// A loop with no wait sees its deadline through `cancelled()`.
fn spin() -> Int with Spawn {
  var n = 0
  while !cancelled() { n = n + 1 }
  7
}
// The tasks a task spawns have its deadline. (Its own `join` or the
// child's `recv` gives the `Err`, whichever sees the deadline first.)
fn parent(ch: Chan[Int]) -> Result[Int, String] with Spawn {
  let t = spawn stuck(ch)
  let r = t.join()?
  r
}

pub fn deadlines() with Spawn, Stdio, Clock {
  let start = Instant.now()
  let ch: Chan[Int] = chan(0)
  let (a, b, c, d, e) = school(deadline: Duration.ms(300)) {
    let a = spawn slow()
    let b = spawn fast(2)
    let c = spawn spin()
    let d = spawn stuck(ch)
    let e = spawn parent(ch)
    (a.join(), b.join(), c.join(), d.join(), e.join())
  }
  let ms = start.elapsed().as_ms()
  print("${a}")
  print("${b}")
  print("${c}")
  print("${d}")
  print("${e}")
  print(if ms >= 250 && ms < 20000 { "at the deadline" } else { "after ${ms} ms" })
  // After the block, tasks have no deadline.
  let f = spawn fast(3)
  print("${f.join()}")
}
"#;

#[test]
fn a_cancelled_arm_is_chosen_in_a_cancelled_select() {
    let out = run(&wasm(CANCEL_STAGE3), "select_arms", &[], false)
        .unwrap()
        .1
        .output;
    assert_eq!(out, ["cancelled", "cancelled", "got 5", "got 6"]);
}

#[test]
fn a_school_deadline_cancels_its_slow_tasks() {
    let out = run(&wasm(CANCEL_STAGE3), "deadlines", &[], false)
        .unwrap()
        .1
        .output;
    assert_eq!(
        out,
        [
            "Ok(Err(cancelled))",
            "Ok(Ok(2))",
            "Ok(7)",
            "Ok(Err(cancelled))",
            "Ok(Err(cancelled))",
            "at the deadline",
            "Ok(Ok(3))",
        ]
    );
}

#[test]
fn deadlines_and_the_cancelled_arm_are_deterministic_under_the_scheduler() {
    let src = r#"
fn picker(ch: Chan[Int]) -> String with Spawn = select {
  v = ch.recv() => "got ${v}"
  cancelled() => "cancelled"
}
fn slow() -> Result[Int, String] with Spawn, Clock {
  sleep(Duration.ms(60000))?
  Ok(1)
}
fn fast(n: Int) -> Result[Int, String] with Spawn, Clock {
  sleep(Duration.ms(10))?
  Ok(n)
}
fn stuck(ch: Chan[Int]) -> Result[Int, String] with Spawn {
  let v = ch.recv()?
  Ok(v)
}
test "the cancelled arm" with Spawn {
  let ch: Chan[Int] = chan(0)
  let t = spawn picker(ch)
  t.cancel()
  assert_eq(t.join(), Ok("cancelled"))
}
test "a deadline cancels the slow tasks" with Spawn, Clock {
  let ch: Chan[Int] = chan(0)
  let (a, b, c) = school(deadline: Duration.ms(100)) {
    let a = spawn slow()
    let b = spawn fast(2)
    let c = spawn stuck(ch)
    (a.join(), b.join(), c.join())
  }
  assert_eq(a, Ok(Err("cancelled")))
  assert_eq(b, Ok(Ok(2)))
  assert_eq(c, Ok(Err("cancelled")))
}
test "a deadline cancels a select" with Spawn, Clock {
  let ch: Chan[Int] = chan(0)
  let r = school(deadline: Duration.ms(50)) {
    let t = spawn picker(ch)
    t.join()
  }
  assert_eq(r, Ok("cancelled"))
}
"#;
    let wasm = ayu::compile_tests(src).unwrap();
    let start = std::time::Instant::now();
    for preemptions in [None, Some(2)] {
        let results = ayu::runtime::run_tests_with(
            &wasm,
            "",
            ayu::runtime::TestOptions {
                explore: 200,
                preemptions,
                ..Default::default()
            },
        );
        for r in results {
            assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
        }
    }
    // Time is virtual: the minute of `slow` is not waited for.
    assert!(start.elapsed() < std::time::Duration::from_secs(60));
}

#[test]
fn clocks_are_virtual_under_ayu_test() {
    let src = r#"
fn napper(origin: Instant, ms: Int) -> Duration with Spawn, Clock {
  let _ = sleep(Duration.ms(ms))
  origin.elapsed()
}
test "with threads" with Spawn, Clock, Stdio {
  let start = Time.now()
  let m = Instant.now()
  let _ = sleep(Duration.ms(250))
  print("${start} ${Time.now().since(start)} ${m.elapsed()}")
  let a = spawn napper(m, 40)
  let b = spawn napper(m, 10)
  print("${a.join()} ${b.join()}")
}
test "without threads" with Clock, Stdio {
  let start = Time.now()
  let m = Instant.now()
  let _ = sleep(Duration.min(1))
  print("${start} ${Time.now().since(start)} ${m.elapsed()}")
}
"#;
    let wasm = ayu::compile_tests(src).unwrap();
    let start = std::time::Instant::now();
    let run = |seed| {
        ayu::runtime::run_tests_with(
            &wasm,
            "",
            ayu::runtime::TestOptions {
                seed,
                ..Default::default()
            },
        )
        .into_iter()
        .map(|r| {
            assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
            r.output.iter().map(|v| v.to_string()).collect::<Vec<_>>()
        })
        .collect::<Vec<_>>()
    };
    let first = run(1);
    // 2026-01-01T00:00:00Z, and each clock moves only by the sleeps.
    assert_eq!(
        first,
        [
            vec![
                "2026-01-01T00:00:00Z 250ms 250ms".to_string(),
                "Ok(290ms) Ok(260ms)".to_string(),
            ],
            vec!["2026-01-01T00:00:00Z 1m0s 1m0s".to_string()],
        ]
    );
    for seed in 2..12 {
        assert_eq!(run(seed), first);
    }
    assert!(start.elapsed() < std::time::Duration::from_secs(60));
}

#[test]
fn school_and_select_syntax_errors() {
    assert!(
        compile_err("pub fn f() with Spawn, Clock { school(budget: 5) { () } }")
            .contains("deadline:")
    );
    assert!(
        compile_err("pub fn f() with Spawn { school(deadline: Duration.ms(5)) { () } }")
            .contains("Clock")
    );
    assert!(
        compile_err("fn f(ch: Chan[Int]) -> Int with Spawn = select {\n  v = ch.recv() => v\n  cancelled() => 1\n  cancelled() => 2\n}")
            .contains("at most one `cancelled()`")
    );
}

/// Stage 2 of cancellation: a task waiting in `accept`, `read` or `write`
/// gives `Err("cancelled")` when it is cancelled.
const CANCEL_NET: &str = r#"
fn said[T](r: Result[Result[T, String], String]) -> String = match r {
  Ok(Ok(_)) => "ok",
  Ok(Err(why)) => why,
  Err(why) => "join: ${why}",
}

fn acceptor(l: Listener) -> Result[Int, String] with Net {
  let c = l.accept()?
  c.close()
  Ok(1)
}

fn reader(c: Conn) -> Result[String, String] with Net {
  let text = c.read()?
  Ok(text)
}

fn bytes_reader(c: Conn) -> Result[Int, String] with Net {
  let b = c.read_bytes()?
  Ok(b.len())
}

// Writes until the peer, which reads nothing, stops taking bytes.
fn writer(c: Conn) -> Result[Int, String] with Net {
  var chunk = "x"
  while chunk.len() < 65536 { chunk = chunk + chunk }
  var n = 0
  while true {
    c.write(chunk)?
    n = n + 1
  }
  Ok(n)
}

fn waited(start: Instant) -> String with Clock {
  let ms = start.elapsed().as_ms()
  if ms < 2000 { "promptly" } else { "after ${ms} ms" }
}

pub fn accepting() -> Result[(), String] with Net, Spawn, Clock, Stdio {
  let l = listen(0)?
  let t = spawn acceptor(l)
  let _ = sleep(Duration.ms(50)) // long enough for it to be waiting
  let start = Instant.now()
  t.cancel()
  print(said(t.join()))
  print(waited(start))
  print(if l.is_open() { "still open" } else { "closed" })
  l.close()
  Ok(())
}

// The test's client connects three times and sends nothing.
pub fn reading(port: Int) -> Result[(), String] with Net, Spawn, Clock, Stdio {
  let l = listen(port)?
  let a = l.accept()?
  let b = l.accept()?
  let c = l.accept()?
  let ta = spawn reader(a)
  let tb = spawn bytes_reader(b)
  let tc = spawn writer(c)
  let _ = sleep(Duration.ms(100))
  let start = Instant.now()
  ta.cancel()
  tb.cancel()
  tc.cancel()
  print(said(ta.join()))
  print(said(tb.join()))
  print(said(tc.join()))
  print(waited(start))
  l.close()
  Ok(())
}
"#;

#[test]
fn cancel_interrupts_accept() {
    let out = run(&wasm(CANCEL_NET), "accepting", &[], false)
        .unwrap()
        .1
        .output;
    assert_eq!(out, ["cancelled", "promptly", "still open"]);
}

#[test]
fn cancel_interrupts_reads_and_writes() {
    let wasm = wasm(CANCEL_NET);
    let (port, server) = serving(wasm, "reading", vec![0]);
    let connect = || loop {
        match std::net::TcpStream::connect(("127.0.0.1", port)) {
            Ok(c) => break c,
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    };
    // Silent clients, kept open until the server is done.
    let clients = [connect(), connect(), connect()];
    let out = server.join().unwrap().unwrap().1.output;
    drop(clients);
    assert_eq!(out, ["cancelled", "cancelled", "cancelled", "promptly"]);
}

#[test]
fn cancel_errors() {
    assert!(
        compile_err("fn f() -> Int = 1\npub fn g() with Spawn { let t = spawn f(); h(t) }\nfn h(t: Task[Int]) { t.cancel() }")
            .contains("needs the capability Spawn"),
    );
    assert!(compile_err("pub fn g() -> Bool = cancelled()").contains("Spawn"));
    assert!(compile_err("fn cancelled() -> Bool = true").contains("builtin"));
    assert_eq!(
        compile_err("pub fn g(x: Int) -> Int with Spawn = x.cancel()"),
        "1:39: type Int has no method 'cancel'; it has to_float(), wrapping_add(b), wrapping_sub(b), wrapping_mul(b), wrapping_neg(), bit_and(b), bit_or(b), bit_xor(b), bit_not(), shift_left(n), shift_right(n), shift_right_unsigned(n), count_ones(), leading_zeros(), trailing_zeros(), abs(), checked_add(b), checked_sub(b), checked_mul(b), to_char() and to_string()"
    );
}

#[test]
fn traps_in_tasks_are_failures() {
    let src = "
fn ratio(a: Int, b: Int) -> Int = a / b
fn deep(n: Int) -> Int = if n == 0 { 0 } else { 1 + deep(n - 1) }
fn said(r: Result[Int, String]) -> Int = match r {
  Ok(v) => v,
  Err(m) => if m == \"division by zero at 2:37 in 'ratio'\" { -1 } else if m.starts_with(\"the task stopped on a Wasm trap\") { -2 } else { -3 },
}
pub fn divided(b: Int) -> Int with Spawn = said((spawn ratio(7, b)).try_join())
pub fn overflowed() -> Int with Spawn = said((spawn deep(100000000)).try_join())
// A task that ran out of stack does not stop the others.
pub fn others_go_on() -> Int with Spawn {
  let t = spawn deep(100000000)
  let u = spawn deep(1000)
  said(t.try_join()) * 10000 + u.join().unwrap_or(0)
}
pub fn unhandled() -> Int with Spawn {
  let t = spawn deep(100000000)
  1
}
pub fn overflows(a: Int, b: Int) -> Int = a / b
pub fn remainder(a: Int, b: Int) -> Int = a % b
fn plus(a: Int, b: Int) -> Int = a + b
fn told(r: Result[Int, String]) -> Int = match r {
  Ok(v) => v,
  Err(m) => if m == \"integer overflow in `+` at 22:36 in 'plus'\" { -1 } else { -3 },
}
pub fn summed(n: Int) -> Int with Spawn = told((spawn plus(n, 9223372036854775806)).try_join())
";
    assert_eq!(call(src, "divided", &[2]), Some(3));
    assert_eq!(call(src, "divided", &[0]), Some(-1));
    assert_eq!(call(src, "overflowed", &[]), Some(-2));
    assert_eq!(call(src, "others_go_on", &[]), Some(-20000 + 1000));
    let err = run_err(src, "unhandled", &[]);
    assert!(
        err.starts_with("a spawned task failed: runtime error: wasm trap: call stack exhausted"),
        "{err}"
    );
    // MIN / -1 does not fit in an Int: it fails, as an overflowing `+`,
    // `-` or `*` does, and so does MIN % -1.
    assert_eq!(call(src, "overflows", &[i64::MIN, 1]), Some(i64::MIN));
    assert_eq!(
        run_err(src, "overflows", &[i64::MIN, -1]),
        "integer overflow in `/` at 20:45 in 'overflows'"
    );
    assert_eq!(call(src, "remainder", &[i64::MIN, 1]), Some(0));
    assert_eq!(
        run_err(src, "remainder", &[i64::MIN, -1]),
        "integer overflow in `%` at 21:45 in 'remainder'"
    );
    // A task that overflows fails, and `try_join` gives what it says.
    assert_eq!(call(src, "summed", &[1]), Some(i64::MAX));
    assert_eq!(call(src, "summed", &[2]), Some(-1));
}

#[test]
fn threaded_modules_use_wasi_threads() {
    let wasm = wasm_no_trace(THREADS);
    assert_eq!(
        imports(&wasm),
        [
            pair("wasi", "thread-spawn"),
            // Asked once whether the host can wake every thread (SPEC §8.2).
            pair("greent", "wake_all"),
            pair("env", "memory")
        ]
    );
    let exports: Vec<String> = wasmparser::Parser::new(0)
        .parse_all(&wasm)
        .filter_map(|p| match p {
            Ok(wasmparser::Payload::ExportSection(r)) => Some(r),
            _ => None,
        })
        .flat_map(|r| r.into_iter().map(|e| e.unwrap().name.to_string()))
        .collect();
    assert!(
        exports.contains(&"wasi_thread_start".to_string()),
        "{exports:?}"
    );
    assert!(exports.contains(&"memory".to_string()), "{exports:?}");
    // Modules without `spawn` keep their own, unshared memory.
    assert!(imports(&wasm_no_trace("pub fn f() -> Int = 1")).is_empty());
}

#[test]
fn spawn_errors() {
    assert!(
        compile_err("fn f() -> Int = 1\npub fn g() -> Int = (spawn f()).join()").contains("Spawn"),
    );
    assert_eq!(
        compile_err("pub fn g() with Spawn { spawn 1 }"),
        "1:31: `spawn` takes a function call, as in `spawn work(x)`"
    );
    assert!(
        compile_err("pub fn g() with Spawn, Stdio { (spawn print(1)).join() }")
            .contains("'print' is a builtin"),
    );
    // The spawned call needs its own capabilities too.
    assert!(
        compile_err("fn p() with Stdio { print(1) }\npub fn g() with Spawn { (spawn p()).join() }")
            .contains("Stdio"),
    );
    assert_eq!(
        compile_err("pub fn g(x: Int) -> Int = x.join()"),
        "1:28: type Int has no method 'join'; it has to_float(), wrapping_add(b), wrapping_sub(b), wrapping_mul(b), wrapping_neg(), bit_and(b), bit_or(b), bit_xor(b), bit_not(), shift_left(n), shift_right(n), shift_right_unsigned(n), count_ones(), leading_zeros(), trailing_zeros(), abs(), checked_add(b), checked_sub(b), checked_mul(b), to_char() and to_string()"
    );
    assert!(compile_err("fn chan(x: Int) -> Int = x").contains("chan"));
    assert!(
        compile_err("fn f() -> Int = 1\npub fn g() -> Int with Spawn { let t = spawn f(); t.x }")
            .contains("has no fields; did you mean to call a method, as in `.x()`?"),
    );
}

#[test]
fn example_chan() {
    assert_eq!(
        printed(&example("chan")),
        vec![338350, 0, 10, 20, 12, 0, 2, 4]
    );
    assert!(failures(&example("chan")).is_empty());
}

const CHANNELS: &str = "
fn produce(out: Chan[Int], from: Int, n: Int) with Spawn {
  var i = 0
  while i < n { let _ = out.send(from + i); i = i + 1 }
}
fn consume(input: Chan[Int], n: Int, done: Chan[Int]) -> Result[(), String] with Spawn {
  var total = 0
  var i = 0
  while i < n { total = total + input.recv()?; i = i + 1 }
  done.send(total)
}
pub fn fan(cap: Int) -> Int with Spawn {
  let c = chan(cap)
  let done = chan(cap)
  spawn produce(c, 0, 1000)
  spawn produce(c, 1000, 1000)
  spawn produce(c, 2000, 1000)
  spawn consume(c, 1500, done)
  spawn consume(c, 1500, done)
  done.recv().unwrap_or(0) + done.recv().unwrap_or(0)
}
struct P { x: Int, y: Int }
pub fn values() -> Int with Spawn {
  let ints = chan(1)
  let structs = chan(1)
  let bools = chan(1)
  let units = chan(1)
  let chans = chan(1)
  let _ = structs.send(P { x: 3, y: 4 })
  let _ = bools.send(true)
  let _ = units.send(())
  let _ = chans.send(ints)
  let _ = ints.send(5)
  let p = structs.recv().unwrap_or(P { x: 0, y: 0 })
  let _ = units.recv()
  if bools.recv().unwrap_or(false) { p.x * 100 + p.y * 10 + chans.recv().unwrap_or(ints).recv().unwrap_or(0) } else { 0 }
}
pub fn bad_capacity(n: Int) -> Int with Spawn {
  let c = chan(n)
  let _ = c.send(1)
  c.recv().unwrap_or(0)
}
";

#[test]
fn channels_pass_values_between_threads() {
    for cap in [0, 1, 7] {
        assert_eq!(call(CHANNELS, "fan", &[cap]), Some(2999 * 3000 / 2));
    }
    assert_eq!(call(CHANNELS, "values", &[]), Some(345));
    assert_eq!(
        run_err(CHANNELS, "bad_capacity", &[-1]),
        "precondition failed at 39:11: 'chan' requires 0 <= capacity <= 16777216; the caller passed arguments that break it"
    );
}

#[test]
fn channels_without_spawn_share_memory_only() {
    let src = "pub fn f() -> Int with Spawn { let c = chan(2); let _ = c.send(1); let _ = c.send(2); c.recv().unwrap_or(0) * 10 + c.recv().unwrap_or(0) }";
    assert_eq!(imports(&wasm_no_trace(src)), [pair("env", "memory")]);
    assert_eq!(call(src, "f", &[]), Some(12));
}

#[test]
fn channel_errors() {
    assert!(
        compile_err("pub fn f() -> Int { let c = chan(1); c.send(1); c.recv() }")
            .contains("needs the capability Spawn"),
    );
    assert!(
        compile_err("pub fn f(c: Chan[Int]) -> Int = c.recv()")
            .contains("needs the capability Spawn"),
    );
    assert!(
        compile_err("pub fn f() with Spawn { let c = chan(1); c.push(1) }")
            .contains("has no method 'push'; it has send(value), recv() and close()"),
    );
    assert!(
        compile_err(
            "pub fn f() with Spawn { let c = chan(1); let _ = c.send(1); let _ = c.send(true) }"
        )
        .contains("type mismatch"),
    );
    assert!(
        compile_err("fn f(c: Chan[Int], n: Int) -> Int with Spawn requires c.recv() > n = n")
            .contains("not allowed in contracts"),
    );
}

#[test]
fn spans_follow_spawn() {
    let src = "
fn leaf(n: Int) -> Int = n + 1
fn work(n: Int) -> Int = leaf(n) * 2
fn fan() -> Result[Int, String] with Spawn {
  let a = spawn work(1)
  let b = spawn work(2)
  Ok(a.join()? + b.join()?)
}
pub fn main() -> Int with Spawn = match fan() { Ok(n) => n, Err(_) => 0 }";
    let spans = traced(src, "main", &[]);
    let mut lines = tree(&spans);
    lines[2..].sort();
    assert_eq!(
        lines,
        [
            "main <- -",
            "fan <- main",
            "leaf <- work",
            "leaf <- work",
            "work <- fan",
            "work <- fan",
        ]
    );
    // Each task has its own thread; its first span's parent is on the spawning thread.
    let work: Vec<&Span> = spans.iter().filter(|s| s.name == "work").collect();
    assert_ne!(work[0].tid, work[1].tid);
    for w in &work {
        assert_eq!(spans[w.parent.unwrap()].tid, 0);
    }
    let chrome = ayu::trace::chrome_json(&spans, "x.ayu");
    assert!(
        chrome.contains(r#""ph":"s""#) && chrome.contains(r#""ph":"f""#),
        "{chrome}"
    );
    assert!(chrome.contains(r#""args":{"name":"task 1"}"#), "{chrome}");
    let p = ayu::trace::profile(&spans);
    assert!(p.table.contains("on 3 threads"), "{}", p.table);
    assert!(p.folded.contains("main;fan;work;leaf "), "{}", p.folded);
}

#[test]
fn a_failed_task_marks_its_spans() {
    let src = "
fn pos(n: Int where n > 0) -> Int = n
fn bad(x: Int) -> Int = pos(x)
fn slow(n: Int) -> Int { var i = 0; while i < n { i = i + 1 }; i }
pub fn main() -> Int with Spawn {
  let t = spawn bad(0)
  slow(3000000) + t.join().unwrap_or(0)
}";
    let spans = traced(src, "main", &[]);
    let pos = spans.iter().find(|s| s.name == "pos").unwrap();
    assert!(
        pos.error
            .as_deref()
            .unwrap()
            .starts_with("precondition failed at 2:15"),
        "{pos:?}"
    );
    // The task's spans end when the task failed, not when the run ended.
    let main = &spans[0];
    assert!(pos.end < main.end, "{spans:?}");
    assert!(
        main.error
            .as_deref()
            .unwrap()
            .starts_with("precondition failed")
    );
}

// ------------------------------------------------- deterministic scheduler

const SCHEDULED: &str = r#"
fn send_one(c: Chan[Int], v: Int) with Spawn { let _ = c.send(v) }
fn produce(out: Chan[Int], from: Int, n: Int) with Spawn {
  var i = 0
  while i < n { let _ = out.send(from + i); i = i + 1 }
}
test "order of two senders" with Spawn {
  let c = chan(2)
  spawn send_one(c, 1)
  spawn send_one(c, 2)
  let first = c.recv().unwrap_or(0)
  let second = c.recv().unwrap_or(0)
  assert_eq(first * 10 + second, 12)
}
test "deadlock" with Spawn {
  let c = chan(0)
  let d = chan(0)
  spawn send_one(c, 1)
  assert_eq(d.recv(), Ok(1))
}
test "interleaving" with Spawn, Stdio {
  let c = chan(3)
  spawn produce(c, 100, 10)
  spawn produce(c, 200, 10)
  var i = 0
  while i < 20 { print(c.recv().unwrap_or(0)); i = i + 1 }
}
"#;

fn scheduled(filter: &str, seed: u64, explore: u64) -> TestResult {
    let wasm = ayu::compile_tests(SCHEDULED).unwrap();
    let mut results = ayu::runtime::run_tests_with(
        &wasm,
        filter,
        ayu::runtime::TestOptions {
            seed,
            explore,
            ..Default::default()
        },
    );
    assert_eq!(results.len(), 1);
    results.remove(0)
}

#[test]
fn exploring_schedules_finds_an_ordering_bug() {
    let r = scheduled("order", 1, 50);
    let seed = r.seed.expect("some schedule runs the second sender first");
    assert!(r.failure.unwrap().contains("left = 21, right = 12"));
    // The seed replays the failure, every time.
    for _ in 0..5 {
        let again = scheduled("order", seed, 1);
        assert_eq!(again.seed, Some(seed));
    }
}

#[test]
fn a_seed_fixes_the_interleaving() {
    let outputs: Vec<Vec<ayu::runtime::Value>> = (0..5)
        .map(|_| scheduled("interleaving", 7, 1).output)
        .collect();
    assert!(outputs.iter().all(|o| *o == outputs[0]), "{outputs:?}");
    let mut sorted: Vec<i64> = outputs[0]
        .iter()
        .map(|v| match v {
            ayu::runtime::Value::Int(n) => *n,
            other => panic!("printed {other:?}"),
        })
        .collect();
    sorted.sort();
    assert_eq!(sorted, (100..110).chain(200..210).collect::<Vec<_>>());
    // Some other seed interleaves differently.
    assert!((8..30).any(|seed| scheduled("interleaving", seed, 1).output != outputs[0]));
}

#[test]
fn deadlocks_are_reported() {
    let r = scheduled("deadlock", 1, 1);
    assert_eq!(
        r.failure.as_deref(),
        Some(
            "deadlock: every task is waiting (main waits to receive from an empty channel in test \"deadlock\"; task 1 waits for a receiver to take its value in send_one)"
        )
    );
}

fn systematic(filter: &str, preemptions: u32) -> TestResult {
    let wasm = ayu::compile_tests(SCHEDULED).unwrap();
    let mut results = ayu::runtime::run_tests_with(
        &wasm,
        filter,
        ayu::runtime::TestOptions {
            preemptions: Some(preemptions),
            ..Default::default()
        },
    );
    assert_eq!(results.len(), 1);
    results.remove(0)
}

#[test]
fn systematic_runs_find_the_fewest_preemptions_and_replay_them() {
    // When main waits, which sender runs first is a free choice: no
    // preemption is needed to find the bug.
    let r = systematic("order", 2);
    assert!(r.failure.unwrap().contains("left = 21, right = 12"));
    let key = r.schedule.expect("a failing path");
    assert_eq!(r.complete, None);
    // The path replays the failure.
    let wasm = ayu::compile_tests(SCHEDULED).unwrap();
    let again = ayu::runtime::run_tests_with(
        &wasm,
        "order",
        ayu::runtime::TestOptions {
            schedule: Some(ayu::sched::Path::parse(&key).unwrap()),
            ..Default::default()
        },
    );
    assert_eq!(again[0].schedule.as_deref(), Some(key.as_str()));
    let r = systematic("deadlock", 2);
    assert!(r.failure.unwrap().starts_with("deadlock"));
}

#[test]
fn systematic_runs_say_whether_they_covered_every_schedule() {
    let src = r#"
fn send_one(c: Chan[Int], v: Int) with Spawn { let _ = c.send(v) }
test "sum" with Spawn {
  let c = chan(2)
  spawn send_one(c, 1)
  spawn send_one(c, 2)
  assert_eq(c.recv().unwrap_or(0) + c.recv().unwrap_or(0), 3)
}
"#;
    let wasm = ayu::compile_tests(src).unwrap();
    let run = |preemptions, explore| {
        ayu::runtime::run_tests_with(
            &wasm,
            "",
            ayu::runtime::TestOptions {
                preemptions: Some(preemptions),
                explore,
                ..Default::default()
            },
        )
        .remove(0)
    };
    let all = run(2, 1);
    assert_eq!((all.failure.as_deref(), all.complete), (None, Some(true)));
    assert!(all.schedules > 1);
    // More preemptions, more schedules.
    assert!(run(4, 1).schedules > all.schedules);
    // A limit below that stops early, and says so.
    let some = run(2, 2);
    assert_eq!(some.complete, Some(false));
    assert!(some.to_json().contains(r#""complete":false"#));
}

#[test]
fn normal_builds_do_not_use_the_scheduler() {
    let src = "pub fn f() -> Int with Spawn { let c = chan(1); let _ = c.send(1); c.recv().unwrap_or(0) }";
    assert!(!imports(&wasm(src)).iter().any(|(m, _)| m == "ayu:sched"));
    let test_build = ayu::compile_tests(src).unwrap();
    assert!(imports(&test_build).iter().any(|(m, _)| m == "ayu:sched"));
}

// ------------------------------------------------------------------ strings

const STRINGS: &str = r#"
struct Point { x: Int, y: Int }
fn show(p: Point) -> String = "(${p.x}, ${p.y})"
fn greet(name: String) -> String { "hello, " + name + "!" }
pub fn main() with Stdio {
  print("plain")
  print(greet("ayu"))
  print(show(Point { x: 3, y: -42 }))
  let n = 9223372036854775807
  print("max ${n} min ${-n - 1} zero ${0}")
  print("${1 < 2} {\"a\": 1} $5 \${x} ${ Point { x: 1, y: 2 }.y }")
  print("héllo".len())
  print(42.to_string() + false.to_string())
  print(if greet("a") == "hello, a!" { 1 } else { 0 })
  print(if "ab" != "ab" { 1 } else { 0 })
  print("")
  print("nested ${"in" + "ner"} ${show(Point { x: 0, y: 0 })}")
}
"#;

#[test]
fn strings() {
    use ayu::runtime::Value::{Int, Str};
    let s = |t: &str| Str(t.to_string());
    assert_eq!(
        printed(STRINGS),
        vec![
            s("plain"),
            s("hello, ayu!"),
            s("(3, -42)"),
            s("max 9223372036854775807 min -9223372036854775808 zero 0"),
            s("true {\"a\": 1} $5 ${x} 2"),
            Int(6),
            s("42false"),
            Int(1),
            Int(0),
            s(""),
            s("nested inner (0, 0)"),
        ]
    );
    let w = wasm(STRINGS);
    assert!(imports(&w).contains(&("ayu:stdio".into(), "print_str".into())));
    // Without strings, no string helpers and no data segment.
    let plain = wasm("pub fn main() with Stdio { print(1) }");
    assert!(plain.len() < w.len() / 2);
}

#[test]
fn string_errors() {
    assert!(compile_err(r#"fn f() -> Int = "a" + 1"#).contains("expected String, found Int"));
    // Strings compare by `Ord`; both sides must be strings.
    assert!(compile_err(r#"fn f() -> Bool = "a" < 1"#).contains("expected String, found Int"));
    assert!(
        compile_err(r#"fn f() -> Int = "a".size()"#)
            .contains("type String has no method 'size'; it has len(), find(s)")
    );
    assert!(compile_err(r#"fn f() -> String = "a \q""#).contains("unknown escape"));
    assert!(
        compile_err("fn f() -> String = \"a ${1\"").contains("1:26: unterminated string literal")
    );
    assert!(
        compile_err("fn f() -> String = \"a ${1 2}\"")
            .contains("1:27: expected '}' to end the interpolated expression")
    );
    assert!(
        compile_err(
            r#"enum E { A }
fn f() -> String = "${A}""#
        )
        .contains("cannot turn a E into text: it does not implement trait 'Show'")
    );
}

#[test]
fn assert_eq_shows_strings() {
    let wasm = ayu::compile_tests(r#"test "s" { assert_eq("a" + "b", "a${1 + 1}") }"#).unwrap();
    let r = run_tests(&wasm, "");
    assert_eq!(
        r[0].failure.as_deref(),
        Some(r#"assertion failed at 1:12 in test "s": left = "ab", right = "a2""#)
    );
}

#[test]
fn strings_cross_threads() {
    let src = r#"
fn work(out: Chan[String], id: Int) with Spawn { let _ = out.send("result ${id * 10}") }
pub fn main() with Spawn, Stdio {
  let c = chan(0)
  spawn work(c, 1)
  spawn work(c, 2)
  let a = c.recv().unwrap_or("")
  let b = c.recv().unwrap_or("")
  print(if a == "result 10" { b } else { a })
}
"#;
    for _ in 0..20 {
        assert_eq!(printed(src), ["result 20"]);
    }
}

// ----------------------------------------------------------------- closures

#[test]
fn example_closures() {
    let out: Vec<String> = printed(&example("closures"))
        .iter()
        .map(|v| v.to_string())
        .collect();
    assert_eq!(
        out,
        [
            "110", "120", "130", "item 1", "item 2", "item 3", "6", "8", "30", "12", "hi ayu", "31"
        ]
    );
}

#[test]
fn closures_in_tasks_and_generic_instances() {
    let src = r#"
fn worker(f: fn(Int) -> Int, out: Chan[Int], x: Int) with Spawn { let _ = out.send(f(x)) }
fn pair[T](a: T, f: fn(T) -> T) -> T = f(f(a))
pub fn main() with Spawn, Stdio {
  let k = 3
  let c = chan(0)
  spawn worker(fn(x) { x * k }, c, 1)
  spawn worker(fn(x) { x * k }, c, 2)
  print(c.recv().unwrap_or(0) + c.recv().unwrap_or(0))
  print(pair(2, fn(x) { x * x }))
  print(pair("a", fn(s) { s + s }))
}
"#;
    for _ in 0..10 {
        let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
        assert_eq!(out, ["9", "16", "aaaa"]);
    }
}

#[test]
fn closures_keep_capabilities() {
    // Calling a closure needs the capabilities in its type.
    assert!(
        compile_err("fn f(g: fn() with Stdio) { g() }")
            .contains("calling 'g' needs the capability Stdio, which 'f' does not declare")
    );
    // A closure passed as a pure function type may not use more.
    assert!(
        compile_err(
            "fn apply(g: fn(Int) -> Int, x: Int) -> Int = g(x)
fn h() -> Int with Stdio = apply(fn(x) { print(x); x }, 1)"
        )
        .contains("which this closure's type does not allow")
    );
    assert!(
        compile_err(
            "fn apply(g: fn(Int) -> Int, x: Int) -> Int = g(x)
fn h() -> Int with Stdio { let p = fn(x: Int) -> Int { print(x); x }; apply(p, 1) }"
        )
        .contains("type mismatch: expected fn(Int) -> Int, found fn(Int) -> Int with Stdio")
    );
    // Fewer capabilities are fine, and making a closure needs none.
    wasm(
        "fn apply(g: fn(Int) -> Int with Stdio, x: Int) -> Int with Stdio = g(x)
pub fn h() -> Int with Stdio = apply(fn(x) { x + 1 }, 1)
pub fn k() { let _ = fn() { print(1) } }",
    );
}

#[test]
fn closure_errors() {
    assert!(
        compile_err("fn h() -> Int { var n = 0; let f = fn() { n }; f() }")
            .contains("a closure cannot use the `var` 'n'")
    );
    assert!(
        compile_err("fn h() -> Int { let f = fn(g) { g(1) }; 0 }")
            .contains("cannot call 'g' before its type is known")
    );
    assert!(
        compile_err("fn h() -> Int { let x = 1; x(2) }")
            .contains("'x' is not a function; it has type Int")
    );
    assert!(
        compile_err("fn h() -> Int { let f = fn(x: Int) -> Int { x }; f(true) }")
            .contains("type mismatch: expected Int, found Bool")
    );
}

#[test]
fn return_inside_a_closure_returns_from_it() {
    let src = "pub fn h() -> Int {
  let f = fn(x: Int) -> Int { if x > 0 { return 1 }; 2 }
  f(5) * 10 + f(-1)
}";
    assert_eq!(call(src, "h", &[]), Some(12));
}

// ------------------------------------------------------- reference counting

/// Runs `func(n)` and returns the result and the memory size in pages.
fn run_and_measure(wasm: &[u8], func: &str, n: i64) -> (i64, u64) {
    let engine = wasmtime::Engine::default();
    let module = wasmtime::Module::new(&engine, wasm).unwrap();
    let mut linker = wasmtime::Linker::<()>::new(&engine);
    // Trace imports are never called unless tracing is on.
    linker.define_unknown_imports_as_traps(&module).unwrap();
    let mut store = wasmtime::Store::new(&engine, ());
    let instance = linker.instantiate(&mut store, &module).unwrap();
    let f = instance
        .get_typed_func::<i64, i64>(&mut store, func)
        .unwrap();
    let result = f.call(&mut store, n).unwrap();
    let memory = instance.get_memory(&mut store, "memory").unwrap();
    (result, memory.size(&store))
}

#[test]
fn memory_is_reused() {
    let wasm = wasm(&std::fs::read_to_string("tests/data/churn.ayu").unwrap());
    // Every iteration builds and drops lists, strings, a struct and a closure.
    // Results check that nothing was freed while still in use.
    let (small, pages_small) = run_and_measure(&wasm, "churn", 1_000);
    let (large, pages_large) = run_and_measure(&wasm, "churn", 20_000);
    assert_eq!((small, large), (4894, 128900));
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
    // Dropping a long list loops instead of recursing.
    let (sum, _) = run_and_measure(&wasm, "long_list", 1_000_000);
    assert_eq!(sum, 499_999_500_000);
}

#[test]
fn reference_counting_edge_cases() {
    // `ensures` on a String result, `return` from a loop, guards that fail
    // after binding, fields of temporaries, and a closure capturing a string.
    let wasm = wasm(&std::fs::read_to_string("tests/data/rc_edges.ayu").unwrap());
    let expected = |n: i64| -> i64 {
        (0..n)
            .map(|i| {
                let label = format!("b{i}").len() as i64;
                let area = if i % 2 == 0 { i * 3 } else { i * 2 + 1 };
                // first_long(20) finds no 7-character item, so it returns "none".
                4 + label + area + (3 + 1) + (3 + 2) + 4
            })
            .sum()
    };
    let (small, pages_small) = run_and_measure(&wasm, "edges", 100);
    let (large, pages_large) = run_and_measure(&wasm, "edges", 10_000);
    assert_eq!((small, large), (expected(100), expected(10_000)));
    assert_eq!(pages_small, pages_large);
}

#[test]
fn reference_counting_across_threads() {
    // Lists of strings go through a channel while the sender keeps using
    // them, on three threads at once. Counts change atomically, and the
    // free lists are shared under a lock.
    let wasm = wasm(&std::fs::read_to_string("tests/data/rc_threads.ayu").unwrap());
    let pages = |rounds: i64| {
        let (result, host) = run(&wasm, "stress", &[rounds], false).unwrap();
        assert_eq!(result, Some(240 * rounds));
        host.memory_pages
    };
    let small = pages(100);
    for _ in 0..10 {
        assert_eq!(pages(3_000), small, "memory grew with the number of rounds");
    }
}

#[test]
fn reference_counting_on_explored_schedules() {
    let src = std::fs::read_to_string("tests/data/rc_threads.ayu").unwrap();
    let wasm = ayu::compile_tests(&src).unwrap();
    let r = ayu::runtime::run_tests_with(
        &wasm,
        "",
        ayu::runtime::TestOptions {
            seed: 1,
            explore: 50,
            ..Default::default()
        },
    );
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].failure, None);
    assert_eq!(r[0].schedules, 50);
}

#[test]
fn reused_memory_is_zeroed_for_new_tasks() {
    // A task allocated in the memory of a freed string of the same size must
    // not see the string's bytes as its state or result.
    let wasm = wasm(&std::fs::read_to_string("tests/data/reuse_task.ayu").unwrap());
    for _ in 0..5 {
        let (result, _) = run(&wasm, "reuse", &[], false).unwrap();
        assert_eq!(result, Some(50 * (44 + 610)));
    }
}

#[test]
fn tasks_and_channels_are_freed() {
    // A finished task is freed once the spawn's value, the school and the
    // thread have all let go of it; it must not be reused before then.
    let src = r#"
fn fib(n: Int) -> Int = if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
fn pair(n: Int) -> Int with Spawn {
  let a = spawn fib(n)
  let b = school { spawn fib(n + 1) }
  a.join().unwrap_or(0) + b.join().unwrap_or(0)
}
fn relay(n: Int) -> Int with Spawn {
  let c = chan(1)
  spawn send_twice(c, n)
  (c.recv().unwrap_or("") + c.recv().unwrap_or("")).len()
}
fn send_twice(c: Chan[String], n: Int) with Spawn { let _ = c.send("${n}"); let _ = c.send("ab") }
pub fn many(rounds: Int) -> Int with Spawn {
  var total = 0
  var i = 0
  while i < rounds { total = total + pair(10) + relay(i % 10); i = i + 1 }
  total
}
"#;
    let wasm = wasm(src);
    let pages = |rounds: i64| {
        let (result, host) = run(&wasm, "many", &[rounds], false).unwrap();
        assert_eq!(result, Some(rounds * (55 + 89 + 3)));
        host.memory_pages
    };
    // A thread that has ended gives its cache of freed objects back a moment
    // after its task is done, and a task that starts before then takes a new
    // one: how much memory a run uses depends a little on how fast threads
    // end, not on the rounds. A leak grows with them: 16 bytes a round, the
    // smallest object, would be five pages here.
    let (few, many) = (pages(20), pages(20_000));
    assert!(
        many <= few + 1,
        "tasks or channels were not freed: {few} page(s) for 20 rounds, {many} for 20,000"
    );
}

/// Tasks that start and end many at a time take their caches of freed
/// objects from one list and leave them there, with no lock: none is lost
/// and none is given to two tasks, so a wave uses the caches (and the
/// memory in them) of those before, and every task's result is its own.
#[test]
fn caches_are_passed_between_tasks_that_start_and_end_together() {
    let src = r#"
fn work(i: Int) -> Int {
  // Allocates and frees in the task's cache.
  var text = ""
  var k = 0
  while k < 20 { text = text + "${i + k}"; k = k + 1 }
  text.len() + i
}
fn wave(n: Int) -> Int with Spawn {
  var tasks: List[Task[Int]] = Nil
  var i = 0
  while i < n { tasks = Cons(spawn work(i), tasks); i = i + 1 }
  var total = 0
  for t in tasks { total = total + t.join().unwrap_or(0 - 1000000) }
  total
}
pub fn waves(rounds: Int) -> Int with Spawn {
  var total = 0
  var i = 0
  while i < rounds { total = total + wave(50); i = i + 1 }
  total
}
"#;
    let one: i64 = (0..50i64)
        .map(|i| {
            (0..20)
                .map(|k| (i + k).to_string().len() as i64)
                .sum::<i64>()
                + i
        })
        .sum();
    let wasm = wasm(src);
    let pages = |rounds: i64| {
        let (result, host) = run(&wasm, "waves", &[rounds], false).unwrap();
        assert_eq!(result, Some(rounds * one));
        host.memory_pages
    };
    // A thread gives its cache back a moment after its task is done, so
    // there are as many caches as threads that were alive at once: at most
    // a few waves' worth, 2 KiB each, however many waves there are. One
    // cache lost in each wave would be 31 pages over the 1,000 waves.
    let (few, many) = (pages(5), pages(1_000));
    assert!(
        many <= few + 10,
        "caches were lost: {few} page(s) for 5 waves, {many} for 1,000"
    );
}

// ---------------------------------------- a String added to in place

/// `a + b` writes `b` after `a` in `a`'s memory when nothing else holds
/// `a`: a string that something else holds is never changed, and a loop of
/// `s = s + part` takes time in proportion to what it builds.
#[test]
fn a_string_is_added_to_in_place_only_when_nothing_else_holds_it() {
    let src = r#"
struct Kept { text: String }

fn long(tag: String) -> String = tag + "-0123456789012345678901234567890123456789"

pub fn main() with Stdio {
  // A second variable holds it: it stays as it was.
  var s = long("a")
  let kept = s
  s = s + "!"
  s = s + "?"
  print("${kept.len()} ${s.len()} ${kept == long("a")} ${s == long("a") + "!?"}")
  // Twice from the same string, which is read again after each.
  let base = long("b")
  let x = base + "x"
  let y = base + "y"
  print("${base == long("b")} ${x == long("b") + "x"} ${y == long("b") + "y"}")
  // A literal on the left, each time round.
  var i = 0
  var all = ""
  while i < 3 {
    let piece = "0123456789012345678901234567890123456789" + "${i}"
    all = all + piece + ","
    i = i + 1
  }
  print(all.len())
  // In a field, in a list, and in a closure.
  let k = Kept { text: long("c") }
  let more = k.text + "+"
  let list = [long("d"), long("e")].to_list()
  let first = list.get(0).unwrap_or("") + "+"
  let held = long("f")
  let show = fn() -> String { held }
  let longer = held + "+"
  print("${k.text == long("c")} ${more.len()} ${list.get(0).unwrap_or("") == long("d")} ${first.len()}")
  print("${show() == long("f")} ${longer == long("f") + "+"}")
  // What was added to in place reads as the whole text.
  var t = long("g")
  var n = 0
  while n < 50 {
    t = t + "${n}"
    n = n + 1
  }
  print("${t.len()} ${t.ends_with("4849")} ${t.starts_with("g-0123")}")
}

pub fn built(n: Int) -> Int {
  var s = ""
  var i = 0
  while i < n {
    s = s + "part ${i % 10},"
    i = i + 1
  }
  s.len()
}

// Built and dropped `rounds` times: what is added to is freed.
pub fn again(rounds: Int) -> Int {
  var total = 0
  var k = 0
  while k < rounds {
    total = total + built(500)
    k = k + 1
  }
  total
}
"#;
    assert_eq!(
        lines(src),
        [
            "42 44 true true",
            "true true true",
            "126",
            "true 43 true 43",
            "true true",
            "132 true true",
        ]
    );
    let wasm = wasm(src);
    assert_eq!(run(&wasm, "built", &[1000], false).unwrap().0, Some(7000));
    assert_linear(&wasm, "built", 2_000);
    let (small, pages_small) = run_and_measure(&wasm, "again", 10);
    let (large, pages_large) = run_and_measure(&wasm, "again", 2_000);
    assert_eq!((small, large), (35_000, 7_000_000));
    assert_eq!(pages_small, pages_large);

    // The same in a task, where counts change atomically.
    let threaded = r#"
fn long(tag: String) -> String = tag + "-0123456789012345678901234567890123456789"

fn in_task(n: Int) -> Int with Spawn {
  var s = long("t")
  let kept = s
  var i = 0
  while i < n {
    s = s + "ab"
    i = i + 1
  }
  if kept == long("t") { s.len() - kept.len() } else { -2 }
}

pub fn spawned(n: Int) -> Int with Spawn = (spawn in_task(n)).join().unwrap_or(-1)
"#;
    assert_eq!(call(threaded, "spawned", &[1000]), Some(2000));
}

/// `text = text + "w${n},"` adds each part to `text` in turn. What is
/// built is the same string, the parts are evaluated in the order they are
/// written, and a string that something else holds is not changed.
#[test]
fn the_parts_of_what_is_added_to_a_string_go_in_one_by_one() {
    let src = r#"
fn long(tag: String) -> String = tag + "-0123456789012345678901234567890123456789"

fn noisy(n: Int) -> Int with Stdio {
  print("part ${n}")
  n
}

pub fn main() with Stdio {
  // The parts in order, each evaluated once.
  var s = long("a")
  s = s + "<${noisy(1)}|${noisy(2)}>" + "${noisy(3)}"
  print(s)
  // A part that reads the string being added to.
  var t = long("b")
  t = t + "[${t.len()}:${t}]"
  print(t)
  // Held by another variable: that one stays as it was.
  var u = long("c")
  let kept = u
  u = u + "x${1}y${2}z"
  u = u + "x${3}y${4}z"
  print("${kept == long("c")} ${u == long("c") + "x1y2zx3y4z"}")
  // Short strings, a literal on the left, and parts in brackets.
  var v = ""
  var i = 0
  while i < 4 {
    v = v + "${i}" + ("-" + ("${i * 2}" + ";"))
    i = i + 1
  }
  print(v)
  // A part that is itself built from the string.
  var w = long("d")
  w = w + (w + "!") + "${w.len()}"
  print(w)
}

pub fn built(n: Int) -> Int {
  var s = ""
  var i = 0
  while i < n {
    s = s + "part ${i % 10}, ${i % 7};"
    i = i + 1
  }
  s.len()
}

pub fn again(rounds: Int) -> Int {
  var total = 0
  var k = 0
  while k < rounds {
    total = total + built(500)
    k = k + 1
  }
  total
}
"#;
    let a = "a-0123456789012345678901234567890123456789";
    let b = "b-0123456789012345678901234567890123456789";
    let d = "d-0123456789012345678901234567890123456789";
    assert_eq!(
        lines(src),
        [
            "part 1".to_string(),
            "part 2".to_string(),
            "part 3".to_string(),
            format!("{a}<1|2>3"),
            format!("{b}[42:{b}]"),
            "true true".to_string(),
            "0-0;1-2;2-4;3-6;".to_string(),
            format!("{d}{d}!42"),
        ]
    );
    let wasm = wasm(src);
    assert_eq!(run(&wasm, "built", &[1000], false).unwrap().0, Some(10_000));
    assert_linear(&wasm, "built", 2_000);
    let (small, pages_small) = run_and_measure(&wasm, "again", 10);
    let (large, pages_large) = run_and_measure(&wasm, "again", 2_000);
    assert_eq!((small, large), (50_000, 10_000_000));
    assert_eq!(pages_small, pages_large);
}

// ------------------------------- values returned without their cell

/// A function returns a `Result` or an `Option` as its tag and fields, and
/// the caller makes the cell where it needs one: whatever the caller does
/// with it, the value is the same, and what is no longer used is freed.
#[test]
fn a_result_or_an_option_is_returned_whole_however_it_is_taken() {
    let src = std::fs::read_to_string("tests/data/unboxed.ayu").unwrap();
    let wasm = wasm(&src);
    let len = |s: String| s.len() as i64;
    let parse = |i: i64| {
        if i % 7 == 0 {
            Err(format!("bad {i}"))
        } else {
            Ok(i % 10)
        }
    };
    let text = |i: i64| {
        if i % 3 == 0 {
            len(format!("e{i}")) + 100
        } else {
            len(format!("v{i}"))
        }
    };
    let label = |i: i64| {
        if i % 4 == 0 { 0 } else { len(format!("l{i}")) }
    };
    let round = |i: i64| -> i64 {
        let a = parse(i).map_or_else(len, |v| v * 2);
        let b = parse(i).map_or(1, |v| v * 2);
        let c = text(i);
        let c2 = 2 * text(i);
        let d = label(i);
        let d2 = label(i);
        let e = if i % 5 == 0 {
            2
        } else if i as f64 / 2.0 > 2.0 {
            1
        } else {
            0
        };
        let f = if i % 6 == 0 { 3 } else { 1 };
        let g = match parse(i) {
            Ok(v) if v > 3 => 1,
            Ok(_) => 2,
            Err(_) => 3,
        };
        let g2 = match i % 3 {
            0 => 200,
            1 => 100,
            _ => i % 10,
        };
        let h = parse(i).unwrap_or(50);
        let k = if i % 2 == 0 {
            7
        } else {
            match parse(i) {
                Err(e) => len(e),
                Ok(v) if v > 5 => 3,
                Ok(v) => v,
            }
        };
        let j = label(i);
        a + b + c + c2 + d + d2 + e + f + g + g2 + h + k + j
    };
    let expected = |n: i64| (0..n).map(round).sum::<i64>();
    let (small, pages_small) = run_and_measure(&wasm, "rounds", 200);
    let (large, pages_large) = run_and_measure(&wasm, "rounds", 20_000);
    assert_eq!((small, large), (expected(200), expected(20_000)));
    assert_eq!(pages_small, pages_large);
}

// ------------------------------------------- Option and string patterns

#[test]
fn string_patterns_and_option() {
    let src = std::fs::read_to_string("tests/data/route.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["home", "about us", "not found: /x", "1", "5", "0"]);
    // Matching a string pattern neither leaks nor frees the matched string.
    let wasm = wasm(&src);
    let expected = |n: i64| -> i64 {
        (0..n)
            .map(|i| {
                let route = if i % 3 == 0 {
                    4
                } else {
                    "not found: /p0".len() as i64
                };
                route + 2
            })
            .sum()
    };
    let (small, pages_small) = run_and_measure(&wasm, "loop_routes", 100);
    let (large, pages_large) = run_and_measure(&wasm, "loop_routes", 10_000);
    assert_eq!((small, large), (expected(100), expected(10_000)));
    assert_eq!(pages_small, pages_large);
}

#[test]
fn option_is_built_in() {
    assert!(compile_err("enum Option[T] { None, Some(T) }").contains(
        "type 'Option' is built in (`enum Option[T] { None, Some(T) }`); remove this definition"
    ));
    assert!(
        compile_err("enum Maybe { None, Just(Int) }")
            .contains("constructor 'None' is defined twice (it belongs to the built-in Option)")
    );
    assert!(
        compile_err(r#"fn f(s: String) -> Int = match s { "a" => 1 }"#)
            .contains("non-exhaustive match")
    );
    assert!(
        compile_err(r#"fn f(x: Int) -> Int = match x { "a" => 1, _ => 0 }"#)
            .contains("expected a pattern of type Int, found a string")
    );
}

// ------------------------------------------------------------------ net

/// The thread a program serves in, which [`serving`] starts.
type Serving = std::thread::JoinHandle<anyhow::Result<(Option<i64>, ayu::runtime::Host)>>;

/// Runs `name` of `wasm` with `args` in a thread of its own, and returns
/// the port its first listener got, with the thread. The program is given
/// port 0 and the system chooses: a port found free here and then handed to
/// the program could be taken in between by another test's server (several
/// suites run at once on one machine), and the client would reach that one.
fn serving(wasm: Vec<u8>, name: &'static str, args: Vec<i64>) -> (u16, Serving) {
    let (tx, rx) = std::sync::mpsc::channel();
    let options = ayu::runtime::RunOptions {
        listening: Some(ayu::runtime::Listening(std::sync::Arc::new(move |port| {
            let _ = tx.send(port);
        }))),
        ..Default::default()
    };
    let server = std::thread::spawn(move || ayu::runtime::run_with(&wasm, name, &args, options));
    match rx.recv_timeout(std::time::Duration::from_secs(60)) {
        Ok(port) => (port, server),
        Err(_) if server.is_finished() => {
            panic!(
                "the program ended before it listened: {:?}",
                server.join().unwrap().map(|(r, _)| r)
            )
        }
        Err(e) => panic!("the program did not listen: {e}"),
    }
}

#[test]
fn echo_server_handles_clients_concurrently() {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    let wasm = wasm(&std::fs::read_to_string("examples/echo.ayu").unwrap());
    let (port, server) = serving(wasm, "serve", vec![0, 3]);
    let connect = || TcpStream::connect(("127.0.0.1", port)).unwrap();
    // Three clients at once: each is served by its own task, so the first
    // one staying open does not block the others.
    let mut clients: Vec<TcpStream> = (0..3).map(|_| connect()).collect();
    for (i, c) in clients.iter_mut().enumerate().rev() {
        c.write_all(format!("hello {i}").as_bytes()).unwrap();
        let mut buf = [0; 64];
        let n = c.read(&mut buf).unwrap();
        assert_eq!(
            std::str::from_utf8(&buf[..n]).unwrap(),
            format!("echo: hello {i}")
        );
    }
    drop(clients);
    let (result, _) = server.join().unwrap().unwrap();
    assert_eq!(result, Some(3));
}

/// `peer_address(conn)` is the other end of the connection as the socket
/// has it: the client's IP and port, the port the client was given; and
/// `None` once the connection is closed.
#[test]
fn a_connection_knows_its_peer() {
    use std::net::TcpStream;
    let src = r#"
pub fn serve(port: Int) -> Result[Int, String] with Net {
  let l = listen(port)?
  let conn = l.accept()?
  let got = match peer_address(conn) {
    Some((ip, p)) => if ip == "127.0.0.1" { p } else { -1 }
    None => -2
  }
  conn.close()
  l.close()
  Ok(if peer_address(conn).is_none() { got } else { -3 })
}

pub fn main_serve(port: Int) -> Int with Net = serve(port).unwrap_or(-4)
"#;
    let (port, server) = serving(wasm(src), "main_serve", vec![0]);
    let client = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mine = client.local_addr().unwrap().port();
    let (result, _) = server.join().unwrap().unwrap();
    assert_eq!(result, Some(i64::from(mine)));
}

/// `conn.set_deadline(Duration.ms(ms))`: a read that waits past the deadline fails, a
/// later one at once, and clearing it waits again.
#[test]
fn a_read_past_its_deadline_fails() {
    use std::io::Write;
    let src = r#"
pub fn serve(port: Int) -> Result[Int, String] with Net, Clock {
  let l = listen(port)?
  let conn = l.accept()?
  conn.set_deadline(Duration.ms(100))
  let start = Instant.now()
  let first = match conn.read() { Ok(_) => 0, Err(why) => if why == "read: the connection's deadline passed" { 1 } else { 0 } }
  let waited = start.elapsed().as_ms()
  let second = match conn.read() { Ok(_) => 0, Err(_) => 10 }
  conn.set_deadline(Duration.ms(0))
  let third = match conn.read() { Ok(text) => if text == "late" { 100 } else { 0 }, Err(_) => 0 }
  conn.close()
  l.close()
  Ok(if waited >= 90 && waited < 2000 { first + second + third } else { -waited })
}

pub fn main_serve(port: Int) -> Int with Net, Clock = serve(port).unwrap_or(-1)
"#;
    let wasm = wasm(src);
    let (port, server) = serving(wasm, "main_serve", vec![0]);
    let mut client = loop {
        match std::net::TcpStream::connect(("127.0.0.1", port)) {
            Ok(c) => break c,
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    };
    // Silent past the deadline, then sends once it is cleared.
    std::thread::sleep(std::time::Duration::from_millis(400));
    client.write_all(b"late").unwrap();
    let (result, _) = server.join().unwrap().unwrap();
    assert_eq!(result, Some(111));
}

#[test]
fn net_errors() {
    let err = compile_err("fn f() { let l = listen(0) }");
    assert!(
        err.contains("needs capability Net") || err.contains("Net"),
        "{err}"
    );
    let err = compile_err("fn f(c: Conn) with Net { c.send(1) }");
    assert!(
        err.contains("type Conn has no method 'send'; it has read(), write(text), read_bytes(), write_bytes(bytes), set_deadline(d) and close()"),
        "{err}"
    );
    let err = compile_err("fn f(c: Conn) with Net { accept(c) }");
    assert!(err.contains("unknown function 'accept'"), "{err}");
    let err = compile_err("struct Conn { x: Int }");
    assert!(err.contains("type 'Conn' is built in"), "{err}");
    // Failures are values: a port in use, a closed connection.
    let src = r#"
fn show(r: Result[Listener, String]) -> String = match r {
  Ok(_) => "ok"
  Err(e) => e
}
pub fn main() with Net, Stdio {
  match listen(0) {
    Ok(a) => {
      print(show(listen(a.port())))
      print(show(listen(-1)))
      a.close()
      match a.accept() {
        Ok(_) => print("accepted?")
        Err(e) => print(e)
      }
    }
    Err(e) => print(e)
  }
}
"#;
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out.len(), 3, "{out:?}");
    assert!(out[0].starts_with("listen on 127.0.0.1:"), "{out:?}");
    assert!(out[0].contains("in use"), "{out:?}");
    assert_eq!(out[1], "bad port -1");
    assert_eq!(out[2], "use of a closed listener");
    let err = compile_err("fn f() -> Listener with Net { listen(0) }");
    assert!(err.contains("found Result[Listener, String]"), "{err}");
}

// ------------------------------------------------------- string methods

#[test]
fn string_methods() {
    let src = std::fs::read_to_string("tests/data/strings_ops.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "Some(3)",
            "Some(14)",
            "None",
            "Some(0)",
            "None",
            "true",
            "true",
            "true",
            "false",
            "true",
            "false",
            "[el]",
            "[hello]",
            "[]",
            "[padded]",
            "[]",
            "Some(42)",
            "Some(-17)",
            "Some(8)",
            "Some(9223372036854775807)",
            "Some(-9223372036854775808)",
            "None",
            "None",
            "None",
            "None",
            "None",
            "None",
        ]
    );
    // Every helper drops its arguments: memory stays the same.
    let wasm = wasm(&src);
    let (small, pages_small) = run_and_measure(&wasm, "churn", 100);
    let (large, pages_large) = run_and_measure(&wasm, "churn", 20_000);
    assert_eq!((small, large), (4950, 199_990_000));
    assert_eq!(pages_small, pages_large);
    let err = compile_err(r#"fn f() -> Int = "a".find(1)"#);
    assert!(err.contains("expected String, found Int"), "{err}");
    let err = compile_err(r#"fn f() -> Int = "a".size()"#);
    assert!(err.contains("it has len(), find(s)"), "{err}");
}

#[test]
fn connections_carry_bytes_and_whole_characters() {
    use std::io::{Read, Write};
    let src = r#"
fn echo(l: Listener) -> Result[String, String] with Net {
  let c = l.accept()?
  // Bytes as they come, written back reversed.
  let b = c.read_bytes()?
  var out = Bytes.new()
  var i = b.len()
  while i > 0 {
    i = i - 1
    out = out.push(b.at(i))
  }
  c.write_bytes(out)?
  // Text never ends inside a character: "é" arrives in two pieces.
  let first = c.read()?
  let second = c.read()?
  c.write("${first.len()} ${second.len()}")?
  // Bytes that are not UTF-8 are an error for `read`, and are left for
  // `read_bytes`.
  let bad = match c.read() {
    Ok(t) => "read ${t.len()}",
    Err(e) => e,
  }
  let rest = c.read_bytes()?
  c.write("${bad}|${rest.len()}")?
  c.close()
  Ok("done")
}
pub fn serve(port: Int) -> Int with Net {
  match listen_on("127.0.0.1", port) {
    Ok(l) => match echo(l) {
      Ok(_) => 1,
      Err(_) => -1,
    },
    Err(_) => -2,
  }
}
"#;
    let wasm = wasm(src);
    let (port, server) = serving(wasm, "serve", vec![0]);
    let mut c = loop {
        match std::net::TcpStream::connect(("127.0.0.1", port)) {
            Ok(c) => break c,
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    };
    let pause = || std::thread::sleep(std::time::Duration::from_millis(100));
    let mut got = vec![0; 64];
    c.write_all(&[0, 255, 7]).unwrap();
    let n = c.read(&mut got).unwrap();
    assert_eq!(&got[..n], &[7, 255, 0]);
    let e = "aé".as_bytes();
    c.write_all(&e[..2]).unwrap();
    pause();
    c.write_all(&e[2..]).unwrap();
    let n = c.read(&mut got).unwrap();
    assert_eq!(std::str::from_utf8(&got[..n]).unwrap(), "1 2");
    c.write_all(&[0xff, 0xfe]).unwrap();
    pause();
    c.write_all(&[1, 2, 3]).unwrap();
    let mut text = String::new();
    c.read_to_string(&mut text).unwrap();
    assert_eq!(
        text,
        "read: the connection sent bytes that are not UTF-8 text; use read_bytes()|5"
    );
    let (result, _) = server.join().unwrap().unwrap();
    assert_eq!(result, Some(1));
}

#[test]
fn http_example_serves_requests() {
    use std::io::{Read, Write};
    let wasm = wasm(&std::fs::read_to_string("examples/http.ayu").unwrap());
    let requests = [
        (
            "GET /square/12 HTTP/1.1\r\nHost: x\r\n\r\n",
            "200 OK",
            "144\n",
        ),
        (
            "GET / HTTP/1.1\r\nHost: x\r\n\r\n",
            "200 OK",
            "hello from Ayu\n",
        ),
        (
            "GET /nope HTTP/1.1\r\nHost: x\r\n\r\n",
            "404 Not Found",
            "not found: /nope\n",
        ),
        (
            "DELETE / HTTP/1.1\r\nHost: x\r\n\r\n",
            "405 Method Not Allowed",
            "method DELETE not allowed\n",
        ),
        ("nonsense\r\n\r\n", "400 Bad Request", "bad request\n"),
    ];
    let n = requests.len() as i64;
    let (port, server) = serving(wasm, "serve", vec![0, n]);
    let clients: Vec<_> = requests
        .into_iter()
        .map(|(req, status, body)| {
            std::thread::spawn(move || {
                let mut c = loop {
                    match std::net::TcpStream::connect(("127.0.0.1", port)) {
                        Ok(c) => break c,
                        Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
                    }
                };
                // The head arrives in two pieces, as it may over a network.
                let (a, b) = req.split_at(req.len() / 2);
                c.write_all(a.as_bytes()).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(20));
                c.write_all(b.as_bytes()).unwrap();
                let mut reply = String::new();
                c.read_to_string(&mut reply).unwrap();
                assert!(
                    reply.starts_with(&format!("HTTP/1.1 {status}\r\n")),
                    "{reply}"
                );
                assert!(
                    reply.contains(&format!("Content-Length: {}\r\n", body.len())),
                    "{reply}"
                );
                assert!(reply.ends_with(&format!("\r\n\r\n{body}")), "{reply}");
            })
        })
        .collect();
    for c in clients {
        c.join().unwrap();
    }
    let (result, _) = server.join().unwrap().unwrap();
    assert_eq!(result, Some(n));
}

/// `std/http` over real connections: `examples/server.ayu`.
#[test]
fn http_package_serves_requests() {
    use std::io::{Read, Write};
    let wasm = wasm(&std::fs::read_to_string("examples/server.ayu").unwrap());
    let big = "a".repeat(200_000);
    let requests: Vec<(String, &str, String)> = vec![
        (
            "GET /square/12 HTTP/1.1\r\nHost: x\r\n\r\n".into(),
            "200 OK",
            "144\n".into(),
        ),
        (
            "GET /greet?name=a%20b HTTP/1.1\r\nHost: x\r\n\r\n".into(),
            "200 OK",
            "hello, a b\n".into(),
        ),
        (
            "POST /sum HTTP/1.1\r\nHost: x\r\ncontent-length: 22\r\n\r\n{\"numbers\": [1, 2, 3]}"
                .into(),
            "200 OK",
            "{\"count\":3,\"total\":6}".into(),
        ),
        // A body that comes in many pieces, and is not JSON.
        (
            format!(
                "POST /sum HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{big}",
                big.len()
            ),
            "422 Unprocessable Content",
            "1:1: expected a value\n".into(),
        ),
        // A handler that fails (a contract) is a 500, and the rest are served.
        (
            "GET /percent/1/0 HTTP/1.1\r\nHost: x\r\n\r\n".into(),
            "500 Internal Server Error",
            "internal server error\n".into(),
        ),
        (
            "DELETE /sum HTTP/1.1\r\nHost: x\r\n\r\n".into(),
            "405 Method Not Allowed",
            "method not allowed\n".into(),
        ),
        (
            "GET /nope HTTP/1.1\r\nHost: x\r\n\r\n".into(),
            "404 Not Found",
            "not found\n".into(),
        ),
        (
            "nonsense\r\n\r\n".into(),
            "400 Bad Request",
            "bad request: the first line is not `METHOD /path HTTP/1.1`\n".into(),
        ),
        (
            "POST /sum HTTP/1.1\r\nHost: x\r\nContent-Length: 99999999999999999999\r\n\r\n".into(),
            "413 Content Too Large",
            "the request's body is too large\n".into(),
        ),
        (
            "POST /sum HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n".into(),
            "411 Length Required",
            "a request's body needs a Content-Length\n".into(),
        ),
        (
            format!(
                "GET / HTTP/1.1\r\nHost: x\r\nX: {}\r\n\r\n",
                "h".repeat(20_000)
            ),
            "431 Request Header Fields Too Large",
            "the request's head is too large\n".into(),
        ),
        // What makes a proxy and the server behind it read one stream of
        // bytes as different requests (request smuggling): each is refused,
        // and the connection is closed. Two lengths.
        (
            "POST /sum HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\nContent-Length: 22\r\n\r\n{\"numbers\": [1, 2, 3]}".into(),
            "400 Bad Request",
            "bad request: more than one Content-Length\n".into(),
        ),
        // A length and a transfer encoding.
        (
            "POST /sum HTTP/1.1\r\nHost: x\r\nContent-Length: 4\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n".into(),
            "411 Length Required",
            "a request's body needs a Content-Length\n".into(),
        ),
        // A header that one reader sees and another does not: after a line
        // break that is not CR LF, after a space before its colon, on a
        // line that goes on from the one before.
        (
            "GET / HTTP/1.1\r\nHost: x\r\nX: a\nTransfer-Encoding: chunked\r\n\r\n".into(),
            "400 Bad Request",
            "bad request: a control character in the head\n".into(),
        ),
        (
            "POST /sum HTTP/1.1\r\nHost: x\r\nContent-Length : 22\r\n\r\n".into(),
            "400 Bad Request",
            "bad request: a header's name is not a word\n".into(),
        ),
        (
            "GET / HTTP/1.1\r\nHost: x\r\nX: a\r\n Content-Length: 5\r\n\r\n".into(),
            "400 Bad Request",
            "bad request: a header's name is not a word\n".into(),
        ),
        (
            "GET /a\0b HTTP/1.1\r\nHost: x\r\n\r\n".into(),
            "400 Bad Request",
            "bad request: a control character in the head\n".into(),
        ),
        // No host, and two: what routes by the first and what routes by
        // the last would disagree. (HTTP/1.0 has none to give.)
        (
            "GET /square/12 HTTP/1.1\r\n\r\n".into(),
            "400 Bad Request",
            "bad request: no Host\n".into(),
        ),
        (
            "GET /square/12 HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n".into(),
            "400 Bad Request",
            "bad request: more than one Host\n".into(),
        ),
        (
            "GET /square/12 HTTP/1.0\r\n\r\n".into(),
            "200 OK",
            "144\n".into(),
        ),
    ];
    // One more, whose body is not text: every byte there is, many times over.
    // It asks for the connection to be closed after it, so that its response
    // is the same whether or not the others came first (a server that is
    // stopping closes after each response).
    let n = requests.len() as i64 + 1;
    let (port, server) = serving(wasm, "serve", vec![0, n]);
    let binary = std::thread::spawn(move || {
        let body: Vec<u8> = (0..10_000u32).map(|i| (i % 256) as u8).collect();
        let mut req = format!(
            "POST /echo HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Type: image/png\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        req.extend_from_slice(&body);
        let mut c = loop {
            match std::net::TcpStream::connect(("127.0.0.1", port)) {
                Ok(c) => break c,
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
            }
        };
        // Cut in the middle of the body, at a byte that is no character's end.
        let (a, b) = req.split_at(req.len() - 4_999);
        c.write_all(a).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        c.write_all(b).unwrap();
        let mut reply = Vec::new();
        c.read_to_end(&mut reply).unwrap();
        let head = b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nX-Content-Type-Options: nosniff\r\nContent-Length: 10000\r\nConnection: close\r\n\r\n";
        assert!(
            reply.starts_with(head),
            "{}",
            String::from_utf8_lossy(&reply[..reply.len().min(200)])
        );
        assert!(
            reply[head.len()..] == body[..],
            "the body came back changed"
        );
    });
    let clients: Vec<_> = requests
        .into_iter()
        .map(|(req, status, body)| {
            std::thread::spawn(move || {
                let mut c = loop {
                    match std::net::TcpStream::connect(("127.0.0.1", port)) {
                        Ok(c) => break c,
                        Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
                    }
                };
                // The request arrives in two pieces, as it may over a network.
                let (a, b) = req.split_at(req.len() / 2);
                c.write_all(a.as_bytes()).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(20));
                // (A server that has answered already may have closed.)
                let _ = c.write_all(b.as_bytes());
                let mut reply = String::new();
                c.read_to_string(&mut reply).unwrap();
                assert!(
                    reply.starts_with(&format!("HTTP/1.1 {status}\r\n")),
                    "{reply}"
                );
                assert!(
                    reply.contains(&format!("Content-Length: {}\r\n", body.len())),
                    "{reply}"
                );
                assert!(reply.ends_with(&format!("\r\n\r\n{body}")), "{reply}");
            })
        })
        .collect();
    for c in clients {
        c.join().unwrap();
    }
    binary.join().unwrap();
    let (result, _) = server.join().unwrap().unwrap();
    assert_eq!(result, Some(0));
}

#[test]
fn threads_that_end_after_a_deadlock_do_not_panic() {
    // The deadlock stops the run while two tasks are still there. They end
    // after it, when no thread is left for the scheduler to pick.
    let dir = std::env::temp_dir().join(format!("ayu-deadlock-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.ayu");
    std::fs::write(
        &file,
        r#"
fn send_one(c: Chan[Int], v: Int) with Spawn { let _ = c.send(v) }

test "deadlock" with Spawn {
  let c: Chan[Int] = chan(0)
  spawn send_one(c, 1)
  spawn send_one(c, 2)
  assert_eq(c.recv(), Ok(1))
  let d: Chan[Int] = chan(0)
  assert_eq(d.recv(), Ok(1))
}
"#,
    )
    .unwrap();
    let (ok, out, err) = ayu_cli(&["test", file.to_str().unwrap()]);
    assert!(!ok);
    assert!(out.contains("deadlock: every task is waiting"), "{out}");
    assert!(!err.contains("panicked"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn deadlock_reports_name_failed_tasks() {
    // The task that main waits for failed: the report says so, instead of
    // leaving only "main waits".
    let src = r#"
fn bad(c: Chan[Int]) with Spawn {
  assert(1 == 2)
  let _ = c.send(1)
}
test "waits for a failed task" with Spawn {
  let c = chan(0)
  spawn bad(c)
  assert_eq(c.recv(), Ok(1))
}
"#;
    let wasm = ayu::compile_tests(src).unwrap();
    let r = ayu::runtime::run_tests_with(
        &wasm,
        "",
        ayu::runtime::TestOptions {
            seed: 1,
            explore: 10,
            ..Default::default()
        },
    )
    .remove(0);
    assert_eq!(
        r.failure.as_deref(),
        Some(
            "deadlock: every task is waiting (main waits to receive from an empty channel in test \"waits for a failed task\"; task 1 failed: assertion failed at 3:3 in 'bad')"
        )
    );
}

// ----------------------------------------------------------- Result and ?

#[test]
fn result_and_question_mark() {
    let src = std::fs::read_to_string("tests/data/result.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "ok 6",
            "error: empty",
            "error: not a number: x",
            "error: negative: -6",
            "port 8080",
            "no port",
            "no port",
        ]
    );
    // Early returns drop what the function holds: memory stays the same.
    let wasm = wasm(&src);
    let (small, pages_small) = run_and_measure(&wasm, "churn", 300);
    let (large, pages_large) = run_and_measure(&wasm, "churn", 30_000);
    assert_eq!((small, large), (200, 20_000));
    assert_eq!(pages_small, pages_large);
}

// ----------------------------------------------------------- provenance

#[test]
fn errors_carry_their_provenance() {
    // Only a log line shows it: `err.trace` and `err.notes`.
    let src = std::fs::read_to_string("tests/data/provenance.ayu").unwrap();
    let (out, _) = run_logs("provenance-data", &src, &[], &[]);
    let lines: Vec<String> = out.lines().map(timeless).collect();
    // What a line has after its message's attributes.
    let tail = |line: &str| -> String {
        match line.find(",\"err.trace\":") {
            Some(i) => line[i + 1..line.len() - 1].to_string(),
            None => String::new(),
        }
    };
    let at = |places: &[(u32, &str)]| -> String {
        let places: Vec<String> = places
            .iter()
            .map(|(line, f)| format!("\"main.ayu:{line} {f}\""))
            .collect();
        format!("\"err.trace\":[{}]", places.join(","))
    };
    let adding = r#"{"msg":"adding ***","template":"adding {arg0}","attrs":{"arg0":"***"}}"#;
    let operand = r#"{"msg":"second operand y","template":"second operand {b}","attrs":{"b":"y"}}"#;
    let tails: Vec<String> = lines.iter().map(|l| tail(l)).collect();
    let made = at(&[(6, "digit")]);
    assert_eq!(
        tails,
        [
            // An `Ok` has none.
            String::new(),
            // Made in `digit`, then each `?` that passed it on, and the
            // notes, oldest first: holes are attributes, a PII is `***`.
            format!(
                "{},\"err.notes\":[{adding}]",
                at(&[(6, "digit"), (10, "sum"), (16, "total")])
            ),
            format!(
                "{},\"err.notes\":[{operand},{adding}]",
                at(&[(6, "digit"), (11, "sum"), (16, "total")])
            ),
            // The variable an `Err(e)` pattern bound.
            format!(
                "{},\"err.notes\":[{adding}]",
                at(&[(6, "digit"), (10, "sum"), (16, "total")])
            ),
            // `Err(e)` again keeps it, also after `let e2 = e` or from a
            // `match` whose other arms leave.
            format!("{made},\"err.notes\":[]"),
            format!("{made},\"err.notes\":[]"),
            format!("{made},\"err.notes\":[]"),
            // `e` passed as an argument, or put in another value, loses it.
            format!("{},\"err.notes\":[]", at(&[(45, "forget")])),
            format!("{},\"err.notes\":[]", at(&[(57, "wrapped")])),
            // `map_err` changes the error, not where it went.
            format!("{made},\"err.notes\":[]"),
            // The note of an `Ok` is never made.
            String::new(),
            // A task's error comes through `join`, which adds itself.
            format!(
                "{},\"err.notes\":[]",
                at(&[(6, "digit"), (67, "worker"), (73, "joined (join)")])
            ),
            String::new(),
        ]
    );
    // The value is the error alone: `==`, `ok()` and `err()`.
    assert!(
        lines[12].contains(r#""msg":"value -1 None not a number: y true""#),
        "{}",
        lines[12]
    );
    // Errors with notes, made and dropped, leave memory as it was. (The
    // program spawns, so its memory is shared: run it as `ayu run` does.)
    let wasm = wasm(&src);
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        (result, host.memory_pages)
    };
    let (small, pages_small) = pages(200);
    let (large, pages_large) = pages(20_000);
    assert_eq!((small, large), (Some(100), Some(10_000)));
    assert_eq!(pages_small, pages_large, "memory grew with the errors made");
}

#[test]
fn provenance_is_visible_only_in_logs() {
    // No expression reads it, so pure code cannot tell equal errors apart.
    let only = |what: &str| {
        format!(
            "'{what}' does not exist: an error's provenance is visible only in logs, so equal errors stay equal in pure code; log the error, `log_error(t\"failed: ${{e}}\")` (with `Log`), to see where it went"
        )
    };
    let m = "fn f(r: Result[Int, String]) -> List[String] = match r {\n  Ok(_) => Nil\n  Err(e) => error_trace(e)\n}";
    assert_eq!(compile_err(m), format!("3:13: {}", only("error_trace")));
    assert_eq!(
        compile_err("fn f(e: String) -> Int = error_notes(e).len()"),
        format!("1:26: {}", only("error_notes"))
    );
    assert_eq!(
        compile_err("fn f(r: Result[Int, String]) -> List[String] = r.trace()"),
        format!("1:49: {}", only("r.trace()"))
    );
    assert_eq!(
        compile_err("fn f(r: Result[Int, String]) -> Int = r.notes().len()"),
        format!("1:40: {}", only("r.notes()"))
    );
    // A program's own function of that name is its own.
    assert_eq!(
        call(
            "fn error_trace(n: Int) -> Int = n + 1\npub fn main() -> Int = error_trace(1)",
            "main",
            &[]
        ),
        Some(2)
    );
    // `.context` is `.note` now.
    assert_eq!(
        compile_err("fn f(r: Result[Int, String]) -> Result[Int, String] = r.context(t\"x\")"),
        "1:56: type Result has no method 'context'; a note on an error is `r.note(t\"...\")`"
    );
    // Only the prelude's impls of `Template` are given a provenance.
    let own = "struct Seen { n: Int }
impl Template[String] for Seen {
  fn from_template(pieces: Array[String], parts: Array[String]) -> Seen = Seen { n: 0 }
  fn from_template_errors(pieces: Array[String], parts: Array[String], names: Array[String], errors: Array[List[ErrorStep]]) -> Seen =
    Seen { n: errors.len() }
}
pub fn main() -> Int = 0";
    assert!(
        compile_err(own).contains("'from_template_errors' is the prelude's"),
        "{}",
        compile_err(own)
    );
    // The prelude's own helpers are its own.
    assert!(
        compile_err("fn f(e: String) -> Result[Int, String] = error_with(e, Nil)")
            .contains("unknown function 'error_with'")
    );
    // A note is a log message: a Secret in it is an error, with the way out.
    let err = compile_err(
        "fn f(r: Result[Int, String], key: Secret[String]) -> Result[Int, String] = r.note(t\"with ${key}\")",
    );
    assert!(err.contains("take the value out with `.expose()`"), "{err}");
    assert!(
        compile_err("fn f(r: Result[Int, String]) -> Result[Int, String] = r.note(\"plain\")")
            .contains("expected LogMessage, found String")
    );
    // The hidden field is not part of a pattern's value.
    assert_eq!(
        compile_err(
            "fn f(r: Result[Int, String]) -> Int = match r {\n  Ok(_) => 1\n  Err(\"x\") => 2\n}"
        ),
        "1:39: non-exhaustive match: not covered: Err(..)"
    );
}

#[test]
fn an_unread_alias_copies_no_provenance() {
    // `let e2 = e` sets a companion only where something reads it.
    let src = "fn g() -> Result[Int, String] = Err(\"no\")
fn f() -> Int = match g() {
  Ok(n) => n
  Err(e) => {
    let e2 = e
    e2.len()
  }
}
pub fn main() -> Int = f()";
    assert_eq!(call(src, "main", &[]), Some(2));
    let typed = ayu::check(src).unwrap();
    let f = typed.funcs.iter().find(|f| f.name == "f").unwrap();
    use ayu::typeck::{TExpr, TExprKind, TPat};
    fn walk(e: &TExpr) {
        if let TExprKind::Match { arms, .. } = &e.kind {
            for a in arms {
                if let TPat::Ctor { fields, .. } = &a.pat {
                    assert!(
                        fields.len() < 2 || matches!(fields[1].0, TPat::Wild),
                        "the provenance is taken out: {fields:?}"
                    );
                }
            }
        }
        ayu::typeck::for_each_child_ref(e, &mut walk);
    }
    walk(&f.body);
}

#[test]
fn the_ok_path_of_question_mark_does_not_allocate() {
    // `?` takes `Ok` apart as before: its arm builds and calls nothing, and
    // only the `Err` arm reads the provenance.
    let src = "fn g(n: Int) -> Result[Int, String] = if n > 0 { Ok(n) } else { Err(\"no\") }
fn f(n: Int) -> Result[Int, String] {
  let a = g(n)?
  let b = g(a)?
  Ok(a + b)
}
pub fn main() -> Int = f(2).unwrap_or(0)";
    assert_eq!(call(src, "main", &[]), Some(4));
    let typed = ayu::check(src).unwrap();
    let f = typed.funcs.iter().find(|f| f.name == "f").unwrap();
    use ayu::typeck::{TExpr, TExprKind, TPat};
    fn builds(e: &TExpr) -> bool {
        let mut found = matches!(
            e.kind,
            TExprKind::Alloc { .. } | TExprKind::Call(..) | TExprKind::CallClosure { .. }
        );
        ayu::typeck::for_each_child_ref(e, &mut |c| found |= builds(c));
        found
    }
    let mut arms = 0;
    fn walk(e: &TExpr, arms: &mut usize, builds: &dyn Fn(&TExpr) -> bool) {
        if let TExprKind::Match { arms: xs, .. } = &e.kind {
            for a in xs {
                match &a.pat {
                    TPat::Ctor {
                        tag: Some(0),
                        fields,
                    } => {
                        assert_eq!(fields.len(), 1);
                        assert!(!builds(&a.body), "the Ok arm builds nothing");
                        *arms += 1;
                    }
                    // The error and its provenance, bound for the new `Err`.
                    TPat::Ctor {
                        tag: Some(1),
                        fields,
                    } => {
                        assert!(matches!(
                            fields.as_slice(),
                            [(TPat::Bind(_), _), (TPat::Bind(_), _)]
                        ));
                    }
                    _ => {}
                }
            }
        }
        ayu::typeck::for_each_child_ref(e, &mut |c| walk(c, arms, builds));
    }
    walk(&f.body, &mut arms, &builds);
    assert_eq!(arms, 2);
}

#[test]
fn logs_write_an_errors_provenance() {
    let src = r#"fn read(path: String) -> Result[String, String] =
  if path == "" { Err("no path") } else { Ok("port=80") }

fn load(path: String) -> Result[Int, String] {
  let text = read(path).note(t"reading config ${path}")?
  Ok(text.len())
}

pub fn main() with Log {
  match load("") {
    Ok(_) => {}
    Err(e) => log_error(t"start failed: ${e}")
  }
  let r = load("")
  log_warn(t"again: ${r}")
  log_info(t"fine: ${load("x")}")
}
"#;
    let src = src
        .replacen("fn read(", "fn fetch(", 1)
        .replacen("read(path)", "fetch(path)", 1);
    let (out, _) = run_logs("provenance", &src, &[], &[]);
    let lines: Vec<String> = out.lines().map(timeless).collect();
    let trace = r#""err.trace":["main.ayu:2 fetch","main.ayu:5 load"]"#;
    let notes = r#""err.notes":[{"msg":"reading config ","template":"reading config {path}","attrs":{"path":""}}]"#;
    assert_eq!(
        lines,
        [
            format!(
                r#"{{"level":"error","msg":"start failed: no path","template":"start failed: {{e}}","e":"no path",{trace},{notes}}}"#
            ),
            format!(
                r#"{{"level":"warn","msg":"again: Err(no path)","template":"again: {{r}}","r":{{"err":"no path"}},{trace},{notes}}}"#
            ),
            // An `Ok` has none.
            r#"{"level":"info","msg":"fine: Ok(7)","template":"fine: {arg0}","arg0":{"ok":7}}"#
                .to_string(),
        ]
    );
}

#[test]
fn an_ignored_result_is_an_error() {
    let g = "fn g() -> Result[Int, String] = Ok(1)\n";
    let msg = "this Result[Int, String] is ignored, so an error would pass unnoticed; handle it (`?`, `match`), or discard it with `let _ = ...`";
    assert_eq!(
        compile_err(&format!("{g}fn f() -> Int {{\n  g()\n  1\n}}")),
        format!("3:3: {msg}")
    );
    // Also a method's, and one in a closure's body.
    assert_eq!(
        compile_err(&format!(
            "{g}fn f() -> Int {{\n  let h = fn() -> Int {{\n    g().map(fn(x: Int) -> Int {{ x }})\n    2\n  }}\n  h()\n}}"
        )),
        format!("4:8: {msg}")
    );
    // Discarded on purpose, handled, or a value: all fine.
    for body in [
        "let _ = g()\n  1",
        "g()?\n  Ok(1)",
        "match g() { Ok(_) => {}, Err(_) => {} }\n  1",
        "g()",
    ] {
        let ret = if body.contains('?') || body == "g()" {
            "Result[Int, String]"
        } else {
            "Int"
        };
        compile(&format!("{g}fn f() -> {ret} {{\n  {body}\n}}"))
            .unwrap_or_else(|e| panic!("{body}: {e}"));
    }
}

#[test]
fn question_mark_errors() {
    let g = "fn g() -> Result[Int, String] = Ok(1)\n";
    let cases = [
        (
            "fn f(x: Int) -> Int = x?".to_string(),
            "`?` needs a Result or an Option, found Int",
        ),
        (
            format!("{g}fn f() -> Int {{ g()? }}"),
            "`?` may return an Err, so the function must return a Result[_, String]; it returns Int",
        ),
        (
            format!("{g}fn f() -> Result[Int, Int] {{ Ok(g()?) }}"),
            "`?` passes on an error of type String, but the function returns Result[Int, Int]",
        ),
        (
            "fn g() -> Option[Int] = None\nfn f() -> Result[Int, String] { Ok(g()?) }".to_string(),
            "`?` may return None, so the function must return an Option; it returns Result[Int, String]",
        ),
        (
            // Inside a closure, `?` returns from the closure.
            format!(
                "{g}fn f() -> Result[Int, String] {{ let h = fn() -> Int {{ g()? }}\n Ok(h()) }}"
            ),
            "the function must return a Result[_, String]; it returns Int",
        ),
        (
            "enum Result { A }".to_string(),
            "type 'Result' is built in (`enum Result[T, E] { Ok(T), Err(E) }`)",
        ),
        (
            "enum E { Ok }".to_string(),
            "constructor 'Ok' is defined twice (it belongs to the built-in Result)",
        ),
    ];
    for (src, want) in cases {
        let err = compile_err(&src);
        assert!(err.contains(want), "{src}\n=> {err}");
    }
}

// ------------------------------------------------------ prelude and List

#[test]
fn list_methods_and_split() {
    let src = std::fs::read_to_string("tests/data/lists.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "4",
            "[4, 3, 2, 1]",
            "[10, 20, 30, 40]",
            "[2, 4]",
            "10",
            "3",
            "-1",
            "-1",
            "4",
            "[a|b||c]",
            "[no separator]",
            "[]",
            "[abc]",
            "Host,Accept,User-Agent",
        ]
    );
    let wasm = wasm(&src);
    // A million elements: the prelude loops, so the stack does not overflow.
    assert_eq!(
        run(&wasm, "long", &[1_000_000], false).unwrap().0,
        Some(500_000)
    );
    let (small, pages_small) = run_and_measure(&wasm, "churn", 10);
    let (large, pages_large) = run_and_measure(&wasm, "churn", 10_000);
    assert_eq!(small, 80);
    assert_eq!(
        large,
        (0..10_000i64)
            .map(|i| 3 + i.to_string().len() as i64 + 4)
            .sum::<i64>()
    );
    assert_eq!(pages_small, pages_large);
}

#[test]
fn split_copies_each_part_once() {
    let src = r#"
fn show(s: String, sep: String) -> String = "[" + s.split(sep).join("|") + "]"

pub fn main() with Stdio {
  print(show("a,b,,c", ","))
  print(show(",a,", ","))
  print(show(",", ","))
  print(show("", ","))
  print(show("abc", ","))
  print(show("abc", "abc"))
  print(show("abc", "abcd"))
  print(show("a--b---c--", "--"))
  print(show("aaa", "aa"))
  print(show("鮎 と 川", " "))
  print(show("鮎と川と海", "と"))
  print(show("no separator", ""))
}

// `"x,"` doubled `k` times: 2^k parts and an empty one.
pub fn parts(k: Int) -> Int {
  var text = "x,"
  var i = 0
  while i < k {
    text = text + text
    i = i + 1
  }
  let all = text.split(",")
  all.len() * 10 + all.fold(0, fn(n: Int, p: String) -> Int { if p.len() > n { p.len() } else { n } })
}
"#;
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "[a|b||c]",
            "[|a|]",
            "[|]",
            "[]",
            "[abc]",
            "[|]",
            "[abc]",
            "[a|b|-c|]",
            "[|a]",
            "[鮎|と|川]",
            "[鮎|川|海]",
            "[no separator]",
        ]
    );
    // Half a million parts of a megabyte of text. Slicing off the rest of
    // the text after each part would copy 250 GB.
    let wasm = wasm(src);
    let start = std::time::Instant::now();
    assert_eq!(
        run(&wasm, "parts", &[19], false).unwrap().0,
        Some(((1 << 19) + 1) * 10 + 1)
    );
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
}

#[test]
fn strings_compare_by_bytes() {
    // `compare` is a runtime helper; `slow` is the same rule written with
    // the bytes of the strings, and must agree on every pair.
    let src = r#"
fn slow(a: String, b: String) -> Int {
  let x = a.to_bytes()
  let y = b.to_bytes()
  var i = 0
  var out = 0
  while out == 0 && i < x.len() && i < y.len() {
    out = x.at(i) - y.at(i)
    i = i + 1
  }
  if out != 0 { out } else { x.len() - y.len() }
}

fn samples() -> List[String] =
  ["", "a", "b", "ab", "abc", "abd", "abcd", "B", "é", "e", "鮎", "魚", "鮎の塩焼き", "a b", "a,b", "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz", "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzy"].to_list()

fn same(a: String, b: String) -> Bool = a == b && !(a != b)

pub fn agree() -> Int {
  var count = 0
  for a in samples() {
    for b in samples() {
      let also = same(a, b) == (a == b)
      if also && a.compare(b) == slow(a, b) && (a < b) == (slow(a, b) < 0) && (a == b) == (slow(a, b) == 0) {
        count = count + 1
      }
    }
  }
  count
}

pub fn main() with Stdio {
  print("b".compare("a"))
  print("abc".compare("abd"))
  print("abc".compare("ab"))
  print("".compare("a"))
  print("same".compare("same"))
  print("é".compare("e"))
  print(samples().fold("", fn(m: String, s: String) -> String { if s > m { s } else { m } }))
  var m: Map[String, Int] = Map.new()
  for s in samples() {
    m = m.insert(s, s.len())
  }
  print(m.keys().join("|"))
}
"#;
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "1",
            "-1",
            "1",
            "-1",
            "0",
            "94",
            "鮎の塩焼き",
            "|B|a|a b|a,b|ab|abc|abcd|abd|b|e|zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzy|zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz|é|魚|鮎|鮎の塩焼き",
        ]
    );
    assert_eq!(call(src, "agree", &[]), Some(17 * 17));
    // The comparison reads its strings where they are: `compare` borrows
    // both, so a lookup in a map adds no reference to a key.
    let typed = ayu::check(src).unwrap();
    let compare = typed
        .funcs
        .iter()
        .find(|f| f.name == "String.compare")
        .unwrap();
    assert_eq!(compare.borrowed, [true, true]);
    // So do a read of a byte (the prelude's `byte_at`) and `==`: hashing a key and finding it in a
    // map borrow the key, and so does every lookup (`get`, `get_or`,
    // `contains`), which does nothing else with it.
    let borrows = |name: &str, param: usize| {
        let f = typed.funcs.iter().find(|f| f.name == name);
        let f = f.unwrap_or_else(|| panic!("no function {name}"));
        assert_eq!(f.borrowed.get(param), Some(&true), "{name}");
    };
    borrows("String.hash", 0);
    borrows("same", 0);
    borrows("same", 1);
    // Strings that are compared and then dropped, and ones that are kept:
    // memory does not grow with the number of rounds.
    let churn = r#"
pub fn churn(rounds: Int) -> Int {
  var m: Map[String, Int] = Map.new()
  var total = 0
  var i = 0
  while i < rounds {
    let key = "k${i % 40}"
    m = m.insert(key, m.get_or(key, 0) + 1)
    if "k${i % 7}" < key { total = total + 1 }
    total = total + key.compare("k${i % 3}") + "a${i}".compare("a${i}")
    i = i + 1
  }
  total + m.len()
}
"#;
    let wasm = wasm(churn);
    let (small, pages_small) = run_and_measure(&wasm, "churn", 100);
    let (large, pages_large) = run_and_measure(&wasm, "churn", 20_000);
    assert!(small > 0 && large > small);
    assert_eq!(pages_small, pages_large);
}

#[test]
fn the_prelude_is_compiled_only_when_used() {
    let names = |src: &str| -> Vec<String> {
        ayu::check(src)
            .unwrap()
            .funcs
            .iter()
            .map(|f| f.name.clone())
            .collect()
    };
    assert_eq!(names("pub fn f() -> Int = 1"), ["f"]);
    assert_eq!(
        names("pub fn f() -> Int = \"a b\".split(\" \").len()"),
        ["f", "string_split"]
    );
}

#[test]
fn programs_may_define_prelude_names() {
    // A program's own List (here not generic) replaces the prelude's.
    let src = "enum List { Nil, Cons(Int, List) }\nfn len(xs: List) -> Int = match xs { Nil => 0, Cons(_, t) => 1 + len(t) }\npub fn f() -> Int = len(Cons(1, Cons(2, Nil)))";
    assert_eq!(call(src, "f", &[]), Some(2));
    // So does a function with a prelude function's name; then the prelude
    // (and its methods) is left out.
    let src = "fn list_len(n: Int) -> Int = n\npub fn f() -> Int = list_len(7)";
    assert_eq!(call(src, "f", &[]), Some(7));
    let err =
        compile_err("fn list_len(n: Int) -> Int = n\npub fn f() -> Int = \"a\".split(\",\").len()");
    assert!(err.contains("has no method 'split'"), "{err}");
}

#[test]
fn list_method_errors() {
    let err = compile_err("pub fn f() -> Int = Cons(1, Nil).size()");
    assert!(
        err.contains("type List[Int] has no method 'size'; it has len(), reverse()"),
        "{err}"
    );
    let err = compile_err("pub fn f() -> String = Cons(1, Nil).join(\",\")");
    assert!(
        err.contains("expected List[String], found List[Int]"),
        "{err}"
    );
    let err = compile_err("pub fn f() -> Int = Cons(1, Nil).map(fn(x: Int) -> Int { x }).get()");
    assert!(err.contains("'get' takes 1 argument"), "{err}");
    // Typed holes do not list prelude functions as callable.
    let report = ayu::holes::report(&ayu::check("fn f() -> Int { ?todo }").unwrap(), "t.ayu");
    assert!(!report.contains("list_"), "{report}");
}

#[test]
fn list_contains() {
    let src = "struct P derives Eq {
  x: Int
}
pub fn main() with Stdio {
  let xs = [3, 1, 4]
  print(\"${xs.contains(4)} ${xs.contains(5)} ${Nil.contains(\"a\")}\")
  let ps = [P { x: 1 }, P { x: 2 }]
  print(\"${ps.contains(P { x: 2 })} ${[(\"a\", 1)].contains((\"a\", 2))}\")
}";
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["true false false", "true false"]);
    let err = compile_err(
        "struct P {\n  x: Int\n}\npub fn f() -> Bool = [P { x: 1 }].to_list().contains(P { x: 1 })",
    );
    assert!(err.contains("Eq"), "{err}");
}

// ------------------------------------------------------------------- |>

#[test]
fn pipe_operator() {
    let src = std::fs::read_to_string("tests/data/pipe.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "6",
            "26",
            "6",
            "15",
            "4",
            "15",
            "4",
            "12",
            "Host,Accept",
            "a,b"
        ]
    );
    let err = compile_err("fn f() -> Int = 3 |> 4");
    assert!(err.contains("cannot call a value of type Int"), "{err}");
    let err = compile_err("fn g(a: Int, b: Int) -> Int = a\nfn f() -> Int = 3 |> g");
    assert!(
        err.contains("'g' takes 2 argument(s), but 1 were given"),
        "{err}"
    );
    // A line that starts with `|>` or `.name` continues the one before; other
    // lines still end the statement.
    assert_eq!(
        call(
            "fn inc(x: Int) -> Int = x + 1\npub fn f() -> Int {\n  let a = 1\n    |> inc\n  let b = 10\n  a + b\n}",
            "f",
            &[]
        ),
        Some(12)
    );
    // So does one that starts with `&&` or `||`, which cannot start an
    // expression; one that starts with `-` is a statement of its own (`-x`),
    // unlike in Go or JavaScript, where a line break may or may not end one.
    assert_eq!(
        call(
            "pub fn f() -> Int {\n  let a = 3\n  let ok = a > 1\n    && a < 5\n    || a == 9\n  let n = if ok { 1 } else { 0 }\n  let b = n\n  -b\n}",
            "f",
            &[]
        ),
        Some(-1)
    );
}

// An error message from the host reaches the program whole, however long:
// a host name of 700 bytes is in it, where it was once cut at 512 bytes.
#[test]
fn a_long_net_error_is_whole() {
    let out = printed(
        r#"
pub fn main() with Stdio, Net {
  var host = "h"
  var i = 0
  while i < 700 {
    host = host + "é"
    i = i + 1
  }
  match listen_on(host, 0) {
    Ok(_) => print("listening")
    Err(e) => print("${e.len() > 1400} ${e.contains(host)}")
  }
}
"#,
    );
    let out: Vec<String> = out.iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["true true"]);
}

// ------------------------------------------------- capability variables

#[test]
fn capability_variables() {
    let src = std::fs::read_to_string("tests/data/effect_poly.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "3",
            "got 3",
            "got 6",
            "12",
            "26",
            "item 1",
            "item 2",
            "item 3",
            "adding 1",
            "adding 2",
            "adding 3",
            "6",
            "checking 1",
            "checking 2",
            "checking 3",
            "2",
        ]
    );
    // A capability variable is followed by another parameter.
    let src = "fn call[e](f: fn() -> Int with e, x: Int) -> Int with e = f() + x\npub fn g() -> Int = call(fn() -> Int { 1 }, 2)";
    assert_eq!(call(src, "g", &[]), Some(3));
}

#[test]
fn capability_variable_errors() {
    let twice = "fn twice[e](f: fn(Int) -> Int with e, x: Int) -> Int with e = f(f(x))\n";
    let cases = [
        (
            format!("{twice}fn g() -> Int = twice(fn(x: Int) -> Int {{ print(x); x }}, 1)"),
            "calling 'twice' needs the capability Stdio, which 'g' does not declare",
        ),
        (
            "fn bad[e](f: fn(Int) -> Int with e) -> Int = f(1)".to_string(),
            "calling 'f' needs the capability e, which 'bad' does not declare; add `with e`",
        ),
        (
            "fn pure_only(f: fn(Int) -> Int) -> Int = f(1)\nfn bad[e](f: fn(Int) -> Int with e) -> Int with e = pure_only(f)".to_string(),
            "expected fn(Int) -> Int, found fn(Int) -> Int with e",
        ),
        (
            "fn bad(f: fn(Int) -> Int with e) -> Int = f(1)".to_string(),
            "or a capability variable declared with the function's type parameters, as in `fn f[e](...)`",
        ),
        (
            "fn h() -> Int = Cons(1, Nil).map(fn(x: Int) -> Int { print(x); x }).len()".to_string(),
            "calling 'map' needs the capability Stdio, which 'h' does not declare",
        ),
    ];
    for (src, want) in cases {
        let err = compile_err(&src);
        assert!(err.contains(want), "{src}\n=> {err}");
    }
}

// A generic function with a capability variable, used as a value, fits
// wherever the lambda that calls it would (issue #242).
#[test]
fn function_generic_over_capabilities_as_a_value() {
    let src = "fn wrap[e](next: fn(Int) -> Int with e) -> fn(Int) -> Int with e = fn(x) { next(x) + 1 }
fn under[e](w: fn(fn(Int) -> Int with e) -> fn(Int) -> Int with e, next: fn(Int) -> Int with e) -> fn(Int) -> Int with e = w(next)
fn plain(x: Int) -> Int = x * 10
fn loud(x: Int) -> Int with Stdio {
  print(x)
  x
}
pub fn f() -> Int = under(wrap, plain)(4)
pub fn g() -> Int = under(fn(next) { wrap(next) }, plain)(4)
pub fn main() with Stdio {
  let h: fn(fn(Int) -> Int with Stdio) -> fn(Int) -> Int with Stdio = wrap
  print(under(wrap, loud)(1) + h(loud)(2))
}";
    assert_eq!(call(src, "f", &[]), Some(41));
    assert_eq!(call(src, "g", &[]), Some(41));
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["1", "2", "5"]);
    // Where it is used, it needs what it is given: a loud handler makes the
    // call need `Stdio`.
    let err = compile_err(&src.replace("pub fn main() with Stdio", "pub fn main()"));
    assert!(err.contains("needs the capability Stdio"), "{err}");
}

// A lambda's header may say its capabilities, as a declaration does; a
// function type written without `with` is pure, there too.
#[test]
fn lambda_with_capabilities() {
    let src = "fn wrap[e](next: fn(Int) -> Int with e) -> fn(Int) -> Int with e =
  fn(x: Int) -> Int with e { next(x) + 1 }
fn timed[e](next: fn(Int) -> Int with e) -> fn(Int) -> Int with Clock, e =
  fn(x: Int) -> Int with Clock, e { next(x) + Time.now().as_unix_ms() * 0 }
pub fn main() with Stdio, Clock {
  let tick = fn(n: Int) with Stdio { print(n) }
  tick(timed(wrap(fn(x) { x * 2 }))(20))
}";
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["41"]);
    // A middleware passed as a variable, or as a lambda whose parameter is
    // annotated: the variable `e` is bound where it is nested too.
    let src = "fn wrap[e](next: fn(Int) -> Int with e) -> fn(Int) -> Int with e = fn(x) { next(x) + 1 }
fn under[e](w: fn(fn(Int) -> Int with e) -> fn(Int) -> Int with e, next: fn(Int) -> Int with e) -> fn(Int) -> Int with e = w(next)
fn twice[e](next: fn(Int) -> Int with e) -> fn(Int) -> Int with e {
  let w = fn(inner: fn(Int) -> Int with e) -> fn(Int) -> Int with e { wrap(inner) }
  under(w, under(fn(inner: fn(Int) -> Int with e) { wrap(inner) }, next))
}
fn plain(x: Int) -> Int = x
pub fn f() -> Int = twice(plain)(1) + under(fn(next: fn(Int) -> Int) { wrap(next) }, plain)(10)";
    assert_eq!(call(src, "f", &[]), Some(3 + 11));
    let src = "fn wrap[e](next: fn(Int) -> Int with e) -> fn(Int) -> Int with e = fn(x) { next(x) + 1 }
fn under[e](w: fn(fn(Int) -> Int with e) -> fn(Int) -> Int with e, next: fn(Int) -> Int with e) -> fn(Int) -> Int with e = w(next)
fn plain(x: Int) -> Int = x
fn loud(x: Int) -> Int with Stdio {
  print(x)
  x
}
";
    // What a middleware's result does is the call's: it cannot hide a
    // capability, through a lambda's result or a lambda kept in a `let`.
    for (body, want) in [
        (
            "pub fn g() -> Int = under(fn(next) { fn(y) { print(y); next(y) } }, plain)(1)",
            "needs the capability Stdio, which 'g' does not declare",
        ),
        (
            "pub fn g() -> Int {\n  let w = fn(n) { wrap(n) }\n  w(loud)(1)\n}",
            "expected fn(Int) -> Int, found fn(Int) -> Int with Stdio",
        ),
        (
            "pub fn g() -> Int {\n  let w = wrap\n  w(loud)(1)\n}",
            "expected fn(Int) -> Int, found fn(Int) -> Int with Stdio",
        ),
    ] {
        let err = compile_err(&format!("{src}{body}"));
        assert!(err.contains(want), "{body}\n=> {err}");
    }
    let under = "fn under[e](w: fn(fn(Int) -> Int with e) -> fn(Int) -> Int with e, next: fn(Int) -> Int with e) -> fn(Int) -> Int with e = w(next)\nfn plain(x: Int) -> Int = x\n";
    let cases = [
        (
            "pub fn main() { let f = fn(n: Int) with Clock { print(n) } }".to_string(),
            "calling 'print' needs the capability Stdio, which this closure's header does not allow; change its clause to `with Stdio, Clock`",
        ),
        (
            "fn apply(f: fn(Int) -> Int) -> Int = f(1)\npub fn g() -> Int with Stdio = apply(fn(x: Int) -> Int with Stdio { print(x); x })".to_string(),
            "expected fn(Int) -> Int, found fn(Int) -> Int with Stdio",
        ),
        (
            format!("{under}fn loud(x: Int) -> Int with Stdio {{\n  print(x)\n  x\n}}\npub fn g() -> Int with Stdio = under(fn(next: fn(Int) -> Int) {{ next }}, loud)(1)"),
            "type mismatch: expected fn(fn(Int) -> Int with Stdio) -> fn(Int) -> Int with Stdio, found fn(fn(Int) -> Int) -> fn(Int) -> Int, with the capability variables of 'under' bound to what this call gives them; a function type written without `with` is pure",
        ),
        (
            "fn g[e](h: fn(Int) -> Int with e) -> Int with e {\n  let w: fn(fn(Int) -> Int with e) -> Int = fn(next: fn(Int) -> Int) -> Int { 1 }\n  w(h)\n}".to_string(),
            "a function type without `with` is pure: write `with e` in the annotation",
        ),
        (
            "pub fn g() { let f = fn(n: Int) with e { n } }".to_string(),
            "unknown capability 'e'",
        ),
        (
            "pub fn g() { let f = fn(x: Int, *, y: Int) { x + y } }".to_string(),
            "a lambda has no labelled parameters",
        ),
    ];
    for (src, want) in cases {
        let err = compile_err(&src);
        assert!(err.contains(want), "{src}\n=> {err}");
    }
}

// ------------------------------------------------------------------ select

#[test]
fn select_receives_from_whichever_channel_is_ready() {
    let src = std::fs::read_to_string("tests/data/select.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["306", "nothing", "got 7", "6"]);
    // The same under many schedules of the deterministic scheduler.
    let test_build = ayu::compile_tests(&src).unwrap();
    let results = ayu::runtime::run_tests_with(
        &test_build,
        "",
        ayu::runtime::TestOptions {
            seed: 1,
            explore: 100,
            ..Default::default()
        },
    );
    assert!(results.iter().all(|r| r.failure.is_none()), "{results:?}");
    // Received values are freed.
    let wasm = wasm(&src);
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        let digits = |i: i64| i.to_string().len() as i64;
        assert_eq!(result, Some((0..n).map(|i| 6 + digits(i)).sum()));
        host.memory_pages
    };
    let small = pages(100);
    assert_eq!(pages(20_000), small, "received values were not freed");
}

/// What `send` and `recv` give is taken apart without a cell when a `?` or
/// a `match` follows at once, and is a cell when it is kept: the values are
/// the same either way, whatever their type, and they are freed.
#[test]
fn what_a_send_or_a_receive_gives_is_the_same_however_it_is_taken() {
    let src = r#"
fn texts(ch: Chan[String], n: Int) -> Result[(), String] with Spawn {
  var i = 0
  while i < n {
    ch.send("text ${i}")?
    i = i + 1
  }
  Ok(())
}

// The last thing a function does: passed on as it is.
fn next(ch: Chan[String]) -> Result[String, String] with Spawn = ch.recv()

fn lengths(n: Int) -> Result[Int, String] with Spawn {
  let ch: Chan[String] = chan(2)
  let t = spawn texts(ch, n)
  var total = 0
  var i = 0
  while i < n {
    // `?`, a `match`, a kept value, and through a function, in turn.
    if i % 4 == 0 {
      total = total + ch.recv()?.len()
    } else if i % 4 == 1 {
      total = total + match ch.recv() {
        Ok(text) => text.len()
        Err(_) => -1000
      }
    } else if i % 4 == 2 {
      let kept = ch.recv()
      total = total + kept.unwrap_or("").len()
    } else {
      total = total + next(ch)?.len()
    }
    i = i + 1
  }
  t.join()??
  Ok(total)
}

pub fn strings(n: Int) -> Int with Spawn = lengths(n).unwrap_or(-1)

fn halves(ch: Chan[Float], done: Chan[()]) -> Result[(), String] with Spawn {
  ch.send(0.5)?
  ch.send(1.25)?
  done.send(())
}

pub fn floats() -> Int with Spawn {
  let ch: Chan[Float] = chan(0)
  let done: Chan[()] = chan(0)
  spawn halves(ch, done)
  let a = match ch.recv() {
    Ok(x) => x
    Err(_) => -1.0
  }
  let b = ch.recv().unwrap_or(-1.0)
  let ended = match done.recv() {
    Ok(_) => 1
    Err(_) => 0
  }
  ((a + b) * 100.0).to_int() + ended
}
"#;
    let wasm = wasm(src);
    let digits = |i: i64| i.to_string().len() as i64;
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "strings", &[n], false).unwrap();
        assert_eq!(result, Some((0..n).map(|i| 5 + digits(i)).sum()));
        host.memory_pages
    };
    let small = pages(100);
    assert_eq!(pages(20_000), small, "what was received was not freed");
    assert_eq!(run(&wasm, "floats", &[], false).unwrap().0, Some(176));
}

/// A send bumps the count a `select` sleeps on only when it finds one
/// counted as asleep, and a `select` looks at its channels again after it
/// counts itself. No wake is lost between the two: selects that keep
/// falling asleep, each fed by two senders on other threads, take every
/// value (a lost wake would leave one asleep, and the run would not end).
#[test]
fn a_select_falling_asleep_misses_no_send() {
    let src = r#"
fn sender(ch: Chan[Int], n: Int) with Spawn {
  var i = 0
  while i < n {
    let _ = ch.send(1)
    i = i + 1
  }
}

fn taker(a: Chan[Int], b: Chan[Int], n: Int) -> Int with Spawn {
  var sum = 0
  var i = 0
  while i < n {
    sum = sum + select {
      v = a.recv() => v
      w = b.recv() => w
    }
    i = i + 1
  }
  sum
}

fn pair(n: Int, room: Int) -> Int with Spawn {
  let a = chan(room)
  let b = chan(room)
  spawn sender(a, n)
  spawn sender(b, n)
  taker(a, b, 2 * n)
}

// Unbuffered channels and ones with room, so that both the senders and
// the selects wait.
pub fn race(pairs: Int, n: Int) -> Int with Spawn {
  var tasks: List[Task[Int]] = Nil
  var i = 0
  while i < pairs {
    tasks = Cons(spawn pair(n, i % 3), tasks)
    i = i + 1
  }
  var total = 0
  for t in tasks {
    total = total + t.join().unwrap_or(-1000000)
  }
  total
}
"#;
    let wasm = wasm(src);
    for _ in 0..5 {
        assert_eq!(
            run(&wasm, "race", &[4, 5_000], false).unwrap().0,
            Some(40_000)
        );
    }
}

#[test]
fn select_deadlocks_and_errors() {
    let src = r#"
test "stuck" with Spawn {
  let a: Chan[Int] = chan(0)
  let b: Chan[Int] = chan(0)
  assert_eq(select { x = a.recv() => x, y = b.recv() => y }, 1)
}
"#;
    assert_eq!(
        failures(src),
        [(
            "stuck".to_string(),
            "deadlock: every task is waiting (main waits in a select for any of its channels in test \"stuck\")".to_string()
        )]
    );
    let cases = [
        (
            "fn f(c: Chan[Int]) -> Int with Spawn = select { c.send(1) => 1 }",
            "a select arm waits for a value or the end of a channel",
        ),
        (
            "fn f(c: Chan[Int]) -> Int = select { v = c.recv() => v }",
            "calling 'select' needs the capability Spawn",
        ),
        (
            "fn f(c: Int) -> Int with Spawn = select { v = c.recv() => v }",
            "a select arm receives from a channel, found Int",
        ),
        (
            "fn f(c: Chan[Int]) -> Int with Spawn = select { v = c.recv() => v, else => 1, else => 2 }",
            "a select has at most one `else` arm",
        ),
        (
            "fn f(c: Chan[Int]) -> Int with Spawn = select { v = c.recv() => v, else => \"no\" }",
            "branches have different types: Int and String",
        ),
    ];
    for (src, want) in cases {
        let err = compile_err(src);
        assert!(err.contains(want), "{src}\n=> {err}");
    }
}

// ------------------------------------------------------------ close and for

#[test]
fn closing_channels() {
    let src = std::fs::read_to_string("tests/data/close.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["5050", "30", "ayu koi ", "ayu", "koi"]);
    let test_build = ayu::compile_tests(&src).unwrap();
    let results = ayu::runtime::run_tests_with(
        &test_build,
        "",
        ayu::runtime::TestOptions {
            seed: 1,
            explore: 200,
            ..Default::default()
        },
    );
    assert!(results.iter().all(|r| r.failure.is_none()), "{results:?}");
    // Values received by `for` are freed.
    let wasm = wasm(&src);
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        let digits = |i: i64| i.to_string().len() as i64;
        assert_eq!(result, Some((0..n).map(|i| 6 + digits(i)).sum()));
        host.memory_pages
    };
    let small = pages(100);
    assert_eq!(pages(20_000), small, "received values were not freed");
}

#[test]
fn closed_channel_failures_and_errors() {
    let src = r#"
test "send" with Spawn {
  let c = chan(1)
  c.close()
  let _ = c.send(1)
}
test "twice" with Spawn {
  let c: Chan[Int] = chan(1)
  c.close()
  c.close()
}
test "recv" with Spawn {
  let c: Chan[Int] = chan(1)
  c.close()
  assert_eq(c.recv(), Ok(1))
}
"#;
    let got: Vec<String> = failures(src).into_iter().map(|(_, f)| f).collect();
    assert_eq!(
        got,
        [
            "precondition failed at 5:12: 'send' requires the channel is open; the caller passed arguments that break it",
            "precondition failed at 10:4: 'close' requires the channel is open; the caller passed arguments that break it",
            "precondition failed at 15:14: 'recv' requires the channel is open or has values; the caller passed arguments that break it",
        ]
    );
    let cases = [
        (
            "fn f(xs: Int) with Spawn { for x in xs { } }",
            "`for` iterates over a list, an array, a slice, a map, a range (`0..n`) or a channel, found Int",
        ),
        (
            "fn f(c: Chan[Int]) { for x in c { } }",
            "calling 'for' needs the capability Spawn",
        ),
        (
            "fn f(c: Chan[Int]) -> Int with Spawn = select { v = c.closed() => 1 }",
            "a select arm waits for a value or the end of a channel",
        ),
        (
            "fn f(c: Chan[Int]) with Spawn { c.close(1) }",
            "'close' takes 0 argument(s), but 1 were given",
        ),
    ];
    for (src, want) in cases {
        let err = compile_err(src);
        assert!(err.contains(want), "{src}\n=> {err}");
    }
}

// -------------------------------------------------------------------- Float

#[test]
fn floats() {
    let src = std::fs::read_to_string("tests/data/float.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "0.3",
            "5.0",
            "2.33333333333333",
            "area = 12.5663706143592",
            "-1.5e-7",
            "0",
            "2.5",
            "3.0 2.0 3.0",
            "true",
            "2.5",
            "false"
        ]
    );
    assert!(failures(&src).is_empty());
    assert_eq!(
        failures("test \"t\" { assert_eq(1.5 + 0.25, 2.5) }"),
        [(
            "t".to_string(),
            "assertion failed at 1:12 in test \"t\": left = 1.75, right = 2.5".to_string()
        )]
    );
}

#[test]
fn float_text() {
    // 15 significant digits, correctly rounded, trailing zeros dropped.
    let cases = [
        ("0.1 + 0.2", "0.3"),
        ("2.0", "2.0"),
        ("100.0", "100.0"),
        ("0.00001", "0.00001"),
        ("0.000001", "1.0e-6"),
        ("1e15", "1.0e15"),
        ("123456789012345.0", "123456789012345.0"),
        ("1.7976931348623157e308", "1.79769313486232e308"),
        ("5e-324", "4.94065645841247e-324"),
        ("855127.4266649145", "855127.426664914"),
        ("1000000000000005.0", "1.0e15"),
        ("1.0 / 0.0", "inf"),
        ("-1.0 / 0.0", "-inf"),
        ("0.0 / 0.0", "NaN"),
        ("-0.0", "-0.0"),
        ("-2.5", "-2.5"),
    ];
    let body: String = cases
        .iter()
        .map(|(e, _)| format!("  print(({e}).to_string())\n"))
        .collect();
    let src = format!("pub fn main() with Stdio {{\n{body}}}");
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    let want: Vec<&str> = cases.iter().map(|(_, t)| *t).collect();
    assert_eq!(out, want);
}

#[test]
fn float_errors() {
    let cases = [
        ("fn f() -> Float = 1 + 1.5", "expected Float, found Int"),
        ("fn f() -> Float = 5.5 % 2.0", "`%` works on Int only"),
        ("fn f(x: Float) -> Int = x", "expected Int, found Float"),
        (
            "fn f() -> Float = 1.5.foo()",
            "type Float has no method 'foo'; it has to_int(), floor()",
        ),
        ("fn f() -> Float = 1e999", "float literal out of range"),
    ];
    for (src, want) in cases {
        let err = compile_err(src);
        assert!(err.contains(want), "{src}\n=> {err}");
    }
}

// --------------------------------------------------------------------- Char

#[test]
fn chars() {
    let src = std::fs::read_to_string("tests/data/chars.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "a",
            "鮎",
            "🐟",
            "x-é",
            "65",
            "a",
            "none",
            "the letter a, a digit, a newline, something else",
            "4",
            "97 233 39822 128031",
            "Aé鮎🐟",
            "true",
            "10"
        ]
    );
    assert!(failures(&src).is_empty());
    assert_eq!(
        failures("test \"t\" { assert_eq('a', 'b') }"),
        [(
            "t".to_string(),
            "assertion failed at 1:12 in test \"t\": left = 'a', right = 'b'".to_string()
        )]
    );
    // Decoded lists and the text built per iteration are freed.
    let wasm = wasm(&src);
    let (small, pages_small) = run_and_measure(&wasm, "churn", 100);
    let (large, pages_large) = run_and_measure(&wasm, "churn", 10_000);
    assert_eq!((small, large), (100 * 5, 10_000 * 5));
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
}

#[test]
fn char_errors() {
    let cases = [
        ("fn f() -> Char = 'a' + 'b'", "a Char has no arithmetic"),
        (
            "fn f() -> Char = 'ab'",
            "a character literal holds one character",
        ),
        (
            "fn f() -> Char = '\\q'",
            "unknown escape in character literal",
        ),
        (
            "fn f() -> Char = '\\u{D800}'",
            "naming a Unicode scalar value",
        ),
        (
            "fn f(c: Char) -> Int = match c { 'a' => 1 }",
            "non-exhaustive match",
        ),
        ("fn f() -> Int = 'a'", "expected Int, found Char"),
        // Internal to the prelude.
        (
            "fn f() -> Int = \"x\".byte_at(0)",
            "has no method 'byte_at'",
        ),
        (
            "fn f() -> Char = 5.to_char_unchecked()",
            "has no method 'to_char_unchecked'",
        ),
        (
            "fn f() -> Char = 'a'.foo()",
            "type Char has no method 'foo'; it has to_int(), is_digit()",
        ),
    ];
    for (src, want) in cases {
        let err = compile_err(src);
        assert!(err.contains(want), "{src}\n=> {err}");
    }
}

// ------------------------------------------------------------------ Perceus

#[test]
fn last_uses_are_moves() {
    let src = std::fs::read_to_string("tests/data/moves.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        ["ab/ab", "ababab", "ab!", "azz", "e ee", "gx/gx", "18"]
    );
    let wasm = wasm(&src);
    let (small, pages_small) = run_and_measure(&wasm, "churn", 10);
    let (_, pages_large) = run_and_measure(&wasm, "churn", 20_000);
    assert_eq!(small, 385);
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
}

#[test]
fn moves_replace_reference_increments() {
    // Every parameter's only read is a move, so no reference is added.
    let src = "fn both(a: String, b: String) -> String = a + b\npub fn f(s: String, t: String) -> String = both(s, t)";
    let typed = ayu::check(src).unwrap();
    let f = typed.funcs.iter().find(|f| f.name == "f").unwrap();
    let mut moves = 0;
    let mut reads = 0;
    fn count(e: &ayu::typeck::TExpr, moves: &mut usize, reads: &mut usize) {
        match e.kind {
            ayu::typeck::TExprKind::Move(_) => *moves += 1,
            ayu::typeck::TExprKind::Local(_) => *reads += 1,
            _ => {}
        }
        ayu::typeck::for_each_child_ref(e, &mut |c| count(c, moves, reads));
    }
    count(&f.body, &mut moves, &mut reads);
    assert_eq!((moves, reads), (2, 0));
    // In a loop, a variable read again on the next iteration is not moved.
    let src =
        "pub fn g(s: String) -> Int { var n = 0\n while n < 3 { n = n + (s + \"\").len() }\n n }";
    let typed = ayu::check(src).unwrap();
    let g = typed.funcs.iter().find(|f| f.name == "g").unwrap();
    let (mut moves, mut reads) = (0, 0);
    count(&g.body, &mut moves, &mut reads);
    assert_eq!(moves, 0);
}

#[test]
fn inspected_parameters_are_borrowed() {
    let src = std::fs::read_to_string("tests/data/borrow.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["5 15 3 2 5", "n=5 m=6", "12", "6 25", "3 3 15", "5"]);
    assert!(failures(&src).is_empty());
    // The test block spawns, so this is a module with threads (atomic counts).
    let wasm = wasm(&src);
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        (result, host.memory_pages)
    };
    let (small, pages_small) = pages(10);
    let (_, pages_large) = pages(5_000);
    assert_eq!(small, Some(1310));
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
    let typed = ayu::check(&src).unwrap();
    let borrowed = |name: &str| {
        let f = typed.funcs.iter().find(|f| f.name == name).unwrap();
        (0..f.params.len())
            .map(|i| f.borrowed.get(i) == Some(&true))
            .collect::<Vec<_>>()
    };
    // Only inspected: matched, or passed on to a borrowed parameter.
    for name in ["length", "second", "size", "total", "with_contract"] {
        assert_eq!(borrowed(name), [true], "{name} borrows its parameter");
    }
    assert_eq!(borrowed("sum"), [true, false]);
    // `label` is read into a new string; `xs` only passed to `length`.
    assert_eq!(borrowed("tag"), [false, true]);
    // Returned, or taken apart to reuse its memory: owned.
    for name in ["keep", "insert", "heads", "build"] {
        assert!(!borrowed(name).contains(&true), "{name} owns its parameter");
    }
    // Spawned functions are called by a new thread, which passes references.
    assert_eq!(borrowed("worker"), [false, false]);
}

#[test]
fn a_borrowed_argument_outlives_the_later_arguments() {
    // `f` and `g` borrow their lists. `b` is read last inside `g(b)`, but
    // `f` reads it after that, so it must not be dropped when `g` returns.
    let src = "fn f(a: List[Int], x: Int) -> Int = match a { Nil => x, Cons(h, _) => h + x }\nfn g(a: List[Int]) -> Int = match a { Nil => 0, Cons(_, _) => 1 }\npub fn h() -> Int {\n  let b = [7, 8].to_list()\n  f(b, g(b) + 1)\n}";
    assert_eq!(call(src, "h", &[]), Some(9));
    let src = "struct Bx { t: List[Int], n: Int }\nfn peek(b: Bx) -> Int = b.n\nfn put(b: Bx, v: Int) -> Bx = Bx { t: Cons(v, b.t), n: v }\npub fn h() -> Int {\n  let b = Bx { t: [1, 2].to_list(), n: 2 }\n  let c = put(b, peek(b) + 1)\n  c.n * 10 + c.t.len()\n}";
    assert_eq!(call(src, "h", &[]), Some(33));
}

#[test]
fn cells_are_reused_in_place() {
    let src = std::fs::read_to_string("tests/data/reuse.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "<1>,<2>,<3>,<4>,<5> <2>,<3>,<4>,<5>,<6>",
            "<3>,<7>,<5>",
            "<1>,<2>,<3>,<3>,<3>,<3>",
            "<4>",
            "7",
            "35"
        ]
    );
    assert!(failures(&src).is_empty());
    // The test block spawns, so this is a module with threads (atomic counts).
    let wasm = wasm(&src);
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        (result, host.memory_pages)
    };
    let (small, pages_small) = pages(3);
    let (_, pages_large) = pages(5_000);
    assert_eq!(small, Some(5961));
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
    // The matches that build a cell like the one they take apart can reuse it.
    let typed = ayu::check(&src).unwrap();
    // (`swap` builds `Err(x)` from a plain value, which starts a provenance
    // with a call: SPEC §5.)
    for name in ["inc", "show", "pairs", "clamp", "until_zero"] {
        let f = typed.funcs.iter().find(|f| f.name == name).unwrap();
        let mut found = false;
        fn walk(e: &ayu::typeck::TExpr, found: &mut bool) {
            if let ayu::typeck::TExprKind::Match { reuse: Some(_), .. } = e.kind {
                *found = true;
            }
            ayu::typeck::for_each_child_ref(e, &mut |c| walk(c, found));
        }
        walk(&f.body, &mut found);
        assert!(found, "{name} reuses its cells");
    }
}

/// A struct taken apart is reused for a value of its size, as a
/// constructor's cell is: a struct of as many fields, or a constructor's
/// value with one field fewer (its tag takes a slot). One that something
/// else holds is left as it was.
#[test]
fn a_struct_taken_apart_is_reused_in_place() {
    let src = r#"
struct Part { of: Array[Int], from: Int, count: Int }
struct Pair { a: Int, b: Int }

fn walk(p: Part, acc: Int) -> Int = match p {
  Part { of, from, count } => if count <= 0 { acc } else {
    walk(Part { of: of, from: from + 1, count: count - 1 }, acc + of.at(from))
  },
}

fn numbers(n: Int) -> Array[Int] {
  var a: Array[Int] = Array.new()
  var i = 0
  while i < n { a = a.push(i * 7 % 13); i = i + 1 }
  a
}

pub fn walked(n: Int) -> Int {
  let a = numbers(n)
  walk(Part { of: a, from: 0, count: a.len() }, 0)
}

fn step(p: Pair) -> Pair = match p {
  Pair { a, b } => Pair { a: b, b: a + b },
}

// A struct of two fields becomes `Some`, of one field and its tag.
fn total(p: Pair) -> Option[Int] = match p {
  Pair { a, b } => Some(a + b),
}

// And `Some` of one field becomes a struct of two.
fn pair(o: Option[Int]) -> Pair = match o {
  Some(x) => Pair { a: x, b: x + 1 },
  None => Pair { a: 0, b: 0 },
}

// Stepped many times in a loop: the same object each time.
pub fn churn(n: Int) -> Int {
  var p = Pair { a: 0, b: 1 }
  var i = 0
  while i < n {
    p = step(p)
    p = pair(total(p))
    p = Pair { a: p.a % 1000, b: p.b % 1000 }
    i = i + 1
  }
  p.a + p.b
}

pub fn main() with Stdio {
  // Held twice: the first is as it was after the second is stepped.
  let p = Pair { a: 2, b: 3 }
  let q = step(p)
  print("${p.a} ${p.b} ${q.a} ${q.b}")
  let kept = Some(5)
  let made = pair(kept)
  print("${kept} ${made.a} ${made.b} ${total(made)} ${total(p)} ${p.a}")
  print("${walked(10)} ${churn(50)}")
}
"#;
    assert_eq!(
        lines(src),
        ["2 3 3 5", "Some(5) 5 6 Some(11) Some(5) 2", "55 497"]
    );
    let wasm = wasm(src);
    // No more memory for more rounds.
    let pages = |n: i64| run(&wasm, "churn", &[n], false).unwrap().1.memory_pages;
    assert_eq!(pages(10), pages(100_000));
    let typed = ayu::check(src).unwrap();
    for name in ["walk", "step", "total", "pair"] {
        let f = typed.funcs.iter().find(|f| f.name == name).unwrap();
        let mut found = false;
        fn reuses(e: &ayu::typeck::TExpr, found: &mut bool) {
            if let ayu::typeck::TExprKind::Match { reuse: Some(_), .. } = e.kind {
                *found = true;
            }
            ayu::typeck::for_each_child_ref(e, &mut |c| reuses(c, found));
        }
        reuses(&f.body, &mut found);
        assert!(found, "{name} reuses what it takes apart");
    }
}

#[test]
fn a_matched_variable_moves_when_some_arms_drop_it() {
    let src = std::fs::read_to_string("tests/data/match_moves.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["2015", "18", "150", "110", "10", "12"]);
    let wasm = wasm(&src);
    let (small, pages_small) = run_and_measure(&wasm, "churn", 3);
    let (_, pages_large) = run_and_measure(&wasm, "churn", 5_000);
    assert_eq!(small, 6190);
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
    // For each `match` on a variable in the function: whether the variable
    // moves in, and which arms give it a reference back.
    let typed = ayu::check(&src).unwrap();
    let matches = |name: &str| {
        let f = typed.funcs.iter().find(|f| f.name == name).unwrap();
        let mut found = Vec::new();
        fn walk(e: &ayu::typeck::TExpr, found: &mut Vec<(bool, Vec<bool>)>) {
            if let ayu::typeck::TExprKind::Match { scrut, arms, .. } = &e.kind {
                found.push((
                    matches!(scrut.kind, ayu::typeck::TExprKind::Move(_)),
                    arms.iter().map(|a| a.restore.is_some()).collect(),
                ));
            }
            ayu::typeck::for_each_child_ref(e, &mut |c| walk(c, found));
        }
        walk(&f.body, &mut found);
        found
    };
    assert_eq!(matches("bump"), [(true, vec![false, true])]);
    assert_eq!(matches("rest_or_self"), [(true, vec![false, true, false])]);
    // The first arm's guard reads `rest`, and may send it on to the second.
    assert_eq!(matches("guarded"), [(true, vec![true, false, true])]);
    assert_eq!(matches("twice"), [(true, vec![true, true, false, true])]);
    assert_eq!(matches("words"), [(true, vec![false, true])]);
}

#[test]
fn values_without_fields_are_not_allocated() {
    // `Dot`, `None` and `Unit {}` are static objects: an array of 200,000
    // of them takes the memory of the array alone, as one of integers does.
    let src = r#"
enum Shape { Dot, Sq(Int) }
struct Unit {}
pub fn ints(n: Int) -> Int {
  var a: Array[Int] = Array.with_capacity(n)
  var i = 0
  while i < n {
    a = a.push(i)
    i = i + 1
  }
  a.len()
}
pub fn dots(n: Int) -> Int {
  var a: Array[Shape] = Array.with_capacity(n)
  var i = 0
  while i < n {
    a = a.push(Dot)
    i = i + 1
  }
  var dots = 0
  var k = 0
  while k < n {
    dots = dots + match a.at(k) { Dot => 1, Sq(side) => side }
    k = k + 1
  }
  dots
}
fn second(a: Unit, b: Unit) -> Unit = b
fn size(xs: List[Int]) -> Int = xs.len()
pub fn mixed(n: Int) -> Int {
  var total = 0
  var i = 0
  while i < n {
    let u = second(Unit {}, Unit {})
    let o: Option[Int] = if i % 2 == 0 { None } else { Some(i) }
    total = total + size(Nil) + match o { None => 1, Some(v) => v % 3 } + match Sq(i) { Dot => 0, Sq(side) => side % 2 }
    i = i + 1
  }
  total
}
"#;
    let wasm = wasm(src);
    let (ints, pages_ints) = run_and_measure(&wasm, "ints", 200_000);
    let (dots, pages_dots) = run_and_measure(&wasm, "dots", 200_000);
    assert_eq!((ints, dots), (200_000, 200_000));
    assert_eq!(pages_ints, pages_dots);
    // Static objects are neither freed nor reused, and the others still are.
    let expected = |n: i64| {
        (0..n)
            .map(|i| if i % 2 == 0 { 1 } else { i % 3 } + i % 2)
            .sum::<i64>()
    };
    let (small, pages_small) = run_and_measure(&wasm, "mixed", 100);
    let (large, pages_large) = run_and_measure(&wasm, "mixed", 100_000);
    assert_eq!((small, large), (expected(100), expected(100_000)));
    assert_eq!(pages_small, pages_large);
}

#[test]
fn closure_bodies_borrow_the_closure() {
    let src = std::fs::read_to_string("tests/data/closure_calls.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "20", "14", "15011", "18", "9", "123", "n7m8", "15", "#1#2#3"
        ]
    );
    assert!(failures(&src).is_empty());
    // The test block spawns, so this is a module with threads (atomic counts).
    let wasm = wasm(&src);
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        (result, host.memory_pages)
    };
    let (small, pages_small) = pages(3);
    let (_, pages_large) = pages(5_000);
    assert_eq!(small, Some(45450));
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
    // Every closure body borrows its first parameter, the closure.
    let typed = ayu::check(&src).unwrap();
    let closures: Vec<_> = typed.funcs.iter().filter(|f| f.closure).collect();
    assert!(closures.len() >= 5);
    for f in closures {
        assert_eq!(f.borrowed.first(), Some(&true), "{}", f.name);
    }
}

#[test]
fn variables_assigned_borrowed_values_are_borrowed() {
    let src = std::fs::read_to_string("tests/data/borrow_vars.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["27", "133", "1", "900", "606", "2707", "52"]);
    assert!(failures(&src).is_empty());
    // The test block spawns, so this is a module with threads (atomic counts).
    let wasm = wasm(&src);
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        (result, host.memory_pages)
    };
    let (small, pages_small) = pages(3);
    let (_, pages_large) = pages(5_000);
    assert_eq!(small, Some(842));
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
    // For the first parameter and then each variable assigned in the
    // function that is not a number or a flag: whether it is borrowed.
    let typed = ayu::check(&src).unwrap();
    let borrowed = |name: &str| {
        let f = typed.funcs.iter().find(|f| f.name == name).unwrap();
        let mut vars = Vec::new();
        fn walk(e: &ayu::typeck::TExpr, vars: &mut Vec<u32>) {
            if let ayu::typeck::TExprKind::SetLocal(i, _) = e.kind
                && !vars.contains(&i)
            {
                vars.push(i);
            }
            ayu::typeck::for_each_child_ref(e, &mut |c| walk(c, vars));
        }
        walk(&f.body, &mut vars);
        let plain = [ayu::types::Types::INT, ayu::types::Types::BOOL];
        vars.retain(|i| !plain.contains(&f.locals[*i as usize - f.params.len()]));
        std::iter::once(0)
            .chain(vars)
            .map(|i| f.borrowed.get(i as usize) == Some(&true))
            .collect::<Vec<_>>()
    };
    // Only inspected, and assigned only borrowed values.
    for name in ["chars", "both", "has"] {
        assert_eq!(borrowed(name), [true, true], "{name}");
    }
    assert_eq!(borrowed("skip"), [true, true, true]);
    // Returned, assigned a new value, kept by a closure, or assigned a
    // parameter that is itself returned: owned, and so is the parameter.
    for name in ["after", "padded", "longest"] {
        assert_eq!(borrowed(name), [false, false], "{name}");
    }
    assert_eq!(borrowed("later"), [false, false, false]);
}

#[test]
fn a_field_moves_out_at_the_last_use_of_its_object() {
    let src = std::fs::read_to_string("tests/data/field_moves.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "14",
            "5014",
            "bag:14",
            "1003",
            "20",
            "19",
            "g!!! 15",
            "{a: 1, b: 2} {b: 20, c: 3}"
        ]
    );
    assert!(failures(&src).is_empty());
    // The test block spawns, so this is a module with threads (atomic counts).
    let wasm = wasm(&src);
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        (result, host.memory_pages)
    };
    let (small, pages_small) = pages(3);
    let (_, pages_large) = pages(5_000);
    assert_eq!(small, Some(1752));
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
    // For each field read of a variable in the function, in order: whether
    // the variable moves into it.
    let typed = ayu::check(&src).unwrap();
    let func = |name: &str| typed.funcs.iter().find(|f| f.name == name).unwrap();
    let moves = |name: &str| {
        let mut found = Vec::new();
        fn walk(e: &ayu::typeck::TExpr, found: &mut Vec<bool>) {
            if let ayu::typeck::TExprKind::Load { obj, .. } = &e.kind {
                match obj.kind {
                    ayu::typeck::TExprKind::Move(_) => found.push(true),
                    ayu::typeck::TExprKind::Local(_) => found.push(false),
                    _ => {}
                }
            }
            ayu::typeck::for_each_child_ref(e, &mut |c| walk(c, found));
        }
        walk(&func(name).body, &mut found);
        found
    };
    assert_eq!(moves("bumped"), [true]);
    assert_eq!(moves("both"), [false, true]);
    // `b.label` is read after `b.items`, and is the last use.
    assert_eq!(moves("labelled"), [false, true]);
    // The object is owned, so that its field can move.
    for name in [
        "bumped",
        "both",
        "labelled",
        "Map.insert[String, Int]",
        "Map.remove[String, Int]",
    ] {
        assert_ne!(func(name).borrowed.first(), Some(&true), "{name}");
    }
    // The key `remove` looks for is only hashed and compared: borrowed.
    assert_eq!(func("Map.remove[String, Int]").borrowed.get(1), Some(&true));
    // (A `Map`'s arrays go into variables that are assigned again, each
    // taken out of the map when nothing else holds it: SPEC §9.)
}

/// The instructions `func(n)` runs, counted with Wasmtime's fuel.
fn work(wasm: &[u8], func: &str, n: i64) -> u64 {
    let mut config = wasmtime::Config::new();
    config.consume_fuel(true);
    let engine = wasmtime::Engine::new(&config).unwrap();
    let module = wasmtime::Module::new(&engine, wasm).unwrap();
    let mut linker = wasmtime::Linker::<()>::new(&engine);
    linker.define_unknown_imports_as_traps(&module).unwrap();
    let mut store = wasmtime::Store::new(&engine, ());
    store.set_fuel(u64::MAX).unwrap();
    let instance = linker.instantiate(&mut store, &module).unwrap();
    let f = instance
        .get_typed_func::<i64, i64>(&mut store, func)
        .unwrap();
    let before = store.get_fuel().unwrap();
    f.call(&mut store, n).unwrap();
    before - store.get_fuel().unwrap()
}

/// Asserts that the work of `func(n)` grows in proportion to `n`: four
/// times the input takes about four times the instructions (sixteen if
/// each round copied what the rounds before built).
fn assert_linear(wasm: &[u8], func: &str, n: i64) {
    let (small, large) = (work(wasm, func, n), work(wasm, func, 4 * n));
    assert!(
        large < 6 * small,
        "{func}: {n} -> {small} instructions, {} -> {large}",
        4 * n
    );
}

/// A part a pattern takes out of a parameter, changed in place: the
/// parameter is owned, so the `match` takes it apart and the part is the
/// only reference when nothing else holds the whole.
#[test]
fn a_part_a_pattern_takes_out_is_changed_in_place() {
    let src = r#"
struct Bag { items: Array[Int], extra: Array[Int], n: Int }

fn empty() -> Bag = Bag { items: Array.new(), extra: Array.new(), n: 0 }

// `push` on what `Some` held.
fn grow(held: Option[Array[Int]], k: Int) -> Array[Int] = match held {
  Some(a) => a.push(k)
  None => Array.new().push(k)
}

// A struct taken apart with `let`.
fn bump(b: Bag, i: Int) -> Bag {
  let Bag { items, extra, n } = b
  Bag { items: items.push(i), extra: extra, n: n + 1 }
}

// The part goes to a function that changes it in place.
fn add(a: Array[Int], k: Int) -> Array[Int] = a.push(k)
fn through(held: Option[Array[Int]], k: Int) -> Array[Int] = match held {
  Some(a) => add(a, k)
  None => Array.new()
}

// A field of the part.
fn inside(held: Option[Bag], i: Int) -> Bag = match held {
  Some(b) => Bag { items: b.items.push(i), extra: b.extra, n: b.n + 1 }
  None => empty()
}

// A part of a part.
fn deep(held: Option[Option[Array[Int]]], k: Int) -> Array[Int] = match held {
  Some(inner) => match inner {
    Some(a) => a.push(k)
    None => Array.new()
  }
  None => Array.new()
}

pub fn grown(n: Int) -> Int {
  var a: Array[Int] = Array.new()
  var i = 0
  while i < n {
    a = grow(Some(a), i)
    i = i + 1
  }
  a.len()
}

pub fn bumped(n: Int) -> Int {
  var b = empty()
  var i = 0
  while i < n {
    b = bump(b, i)
    i = i + 1
  }
  b.items.len() + b.n
}

pub fn passed(n: Int) -> Int {
  var a: Array[Int] = Array.new()
  var i = 0
  while i < n {
    a = through(Some(a), i)
    i = i + 1
  }
  a.len()
}

pub fn within(n: Int) -> Int {
  var b = empty()
  var i = 0
  while i < n {
    b = inside(Some(b), i)
    i = i + 1
  }
  b.items.len() + b.n
}

pub fn deeper(n: Int) -> Int {
  var a: Array[Int] = Array.new()
  var i = 0
  while i < n {
    a = deep(Some(Some(a)), i)
    i = i + 1
  }
  a.len()
}

// What something else holds is copied, and stays as it was.
pub fn kept(n: Int) -> Int {
  let first = Array.filled(n, 7)
  let held = Some(first)
  let more = grow(held, 1)
  let bag = Bag { items: first, extra: first, n: 0 }
  let other = bump(bag, 2)
  let third = inside(Some(bag), 3)
  first.len() * 1000000 + more.len() * 10000 + other.items.len() * 100 + third.items.len() +
    (match held { Some(a) => a.len(), None => 0 }) * 100000000 + bag.items.len() * 10000000000
}

// Nothing is left behind, taken apart or copied.
pub fn churn(n: Int) -> Int {
  var sum = 0
  var i = 0
  while i < n {
    sum = sum + grown(40) + bumped(40) + passed(40) + within(40) + deeper(40) + kept(40) % 7
    i = i + 1
  }
  sum
}
"#;
    assert_eq!(call(src, "grown", &[1000]), Some(1000));
    assert_eq!(call(src, "bumped", &[1000]), Some(2000));
    assert_eq!(call(src, "passed", &[1000]), Some(1000));
    assert_eq!(call(src, "within", &[1000]), Some(2000));
    assert_eq!(call(src, "deeper", &[1000]), Some(1000));
    assert_eq!(call(src, "kept", &[5]), Some(50_505_060_606));
    let wasm = wasm(src);
    for func in ["grown", "bumped", "passed", "within", "deeper"] {
        assert_linear(&wasm, func, 2_000);
    }
    let (_, small) = run_and_measure(&wasm, "churn", 10);
    let (_, large) = run_and_measure(&wasm, "churn", 3_000);
    assert_eq!(small, large, "memory grew with the rounds");
}

/// A field lent to a call (`count(b.items, x)`) is let go when the call
/// returns, so the field can then move out of its object and be changed in
/// place, as it is when the call is not there.
#[test]
fn a_field_lent_to_a_call_is_changed_in_place_after_it() {
    let src = r#"
struct Bag { items: Array[Int], names: List[String], n: Int }

fn count(items: Array[Int], x: Int) -> Int = items.len() + x % 2
fn both(items: Array[Int], names: List[String]) -> Int = items.len() + names.len()

// Lent, then taken out and added to.
fn add(b: Bag, x: Int) -> Bag {
  let seen = count(b.items, x)
  var items = b.items
  items = items.push(x + seen)
  Bag { items: items, names: b.names, n: b.n + 1 }
}

// Two fields lent to one call, and the same field twice.
fn add_two(b: Bag, x: Int) -> Bag {
  let seen = both(b.items, b.names) + count(b.items, x) - count(b.items, x)
  var items = b.items
  items = items.push(x + seen)
  Bag { items: items, names: b.names, n: b.n + 1 }
}

// Lent in a condition, and changed in one branch only.
fn add_some(b: Bag, x: Int) -> Bag {
  if count(b.items, x) % 3 == 0 {
    b
  } else {
    var items = b.items
    items = items.push(x)
    Bag { items: items, names: b.names, n: b.n + 1 }
  }
}

pub fn lent(n: Int) -> Int {
  var b = Bag { items: Array.new(), names: ["a", "b"].to_list(), n: 0 }
  var i = 0
  while i < n { b = add(b, i); i = i + 1 }
  b.items.len() + b.n
}
pub fn lent_two(n: Int) -> Int {
  var b = Bag { items: Array.new(), names: ["a", "b"].to_list(), n: 0 }
  var i = 0
  while i < n { b = add_two(b, i); i = i + 1 }
  b.items.len() + b.n + b.names.len()
}
pub fn lent_some(n: Int) -> Int {
  var b = Bag { items: Array.new(), names: ["a", "b"].to_list(), n: 0 }
  var i = 0
  while i < n { b = add_some(b, i); i = i + 1 }
  b.items.len() + b.n
}

// What was lent is still whole after the call, and an object that
// something else holds is not changed.
pub fn kept(n: Int) -> Int {
  var b = Bag { items: Array.new(), names: ["a"].to_list(), n: 0 }
  var i = 0
  while i < n { b = add(b, i); i = i + 1 }
  let older = b
  let newer = add_two(add(b, 1000), 2000)
  var sum = 0
  for x in older.items { sum = sum + x }
  for x in newer.items { sum = sum + x }
  sum * 1000 + older.items.len() * 10 + newer.items.len() - older.n
}
"#;
    assert_eq!(call(src, "lent", &[1000]), Some(2000));
    assert_eq!(call(src, "lent_two", &[1000]), Some(2002));
    // i: 0..1000, pushed when (len + i % 2) % 3 != 0.
    let some = {
        let mut len = 0i64;
        for i in 0..1000i64 {
            if (len + i % 2) % 3 != 0 {
                len += 1;
            }
        }
        2 * len
    };
    assert_eq!(call(src, "lent_some", &[1000]), Some(some));
    // add: items[i] = i + i + i % 2.
    let older: Vec<i64> = (0..10i64).map(|i| i + i + i % 2).collect();
    let mut newer = older.clone();
    newer.push(1000 + 10);
    newer.push(2000 + 11 + 1);
    let sum: i64 = older.iter().sum::<i64>() + newer.iter().sum::<i64>();
    assert_eq!(call(src, "kept", &[10]), Some(sum * 1000 + 100 + 12 - 10));
    let wasm = wasm(src);
    for func in ["lent", "lent_two", "lent_some"] {
        assert_linear(&wasm, func, 4_000);
    }
}

/// A variable lent to a call (a borrowed parameter) for the last time is
/// released when the call returns, whatever the other arguments are: what
/// the call took out of it is then the only reference.
#[test]
fn a_variable_lent_for_the_last_time_is_released_after_the_call() {
    let src = r#"
fn pick(held: Option[Array[Int]], default: Array[Int]) -> Array[Int] = match held {
  Some(a) => a
  None => default
}

fn longer(a: List[Int], b: List[Int]) -> Int = if a.len() > b.len() { a.len() } else { b.len() }

// The variable first, another argument after it.
pub fn picked(n: Int) -> Int {
  var a: Array[Int] = Array.new()
  var i = 0
  while i < n {
    let held = Some(a)
    let got = pick(held, Array.new())
    a = got.push(i)
    i = i + 1
  }
  a.len()
}

// Not a variable: kept in one for the call.
pub fn direct(n: Int) -> Int {
  var a: Array[Int] = Array.new()
  var i = 0
  while i < n {
    a = pick(Some(a), Array.new()).push(i)
    i = i + 1
  }
  a.len()
}

// The prelude's own.
pub fn unwrapped(n: Int) -> Int {
  var a: Array[Int] = Array.new()
  var i = 0
  while i < n {
    let held = Some(a)
    a = held.unwrap_or(Array.new()).push(i)
    i = i + 1
  }
  a.len()
}

// Lent twice to one call, lent and read by another argument, and read
// again after the call: each is released once, and not before its last use.
pub fn shared(n: Int) -> Int {
  var sum = 0
  var i = 0
  while i < n {
    let xs = [i, i + 1, i + 2].to_list()
    let ys = Cons(i, xs)
    sum = sum + longer(xs, xs) + longer(ys, Cons(1, ys)) + longer(xs, ys)
    let held = Some(Array.filled(3, i))
    let got = pick(held, pick(held, Array.new()))
    sum = sum + got.len() + pick(held, got).len()
    i = i + 1
  }
  sum
}
"#;
    for func in ["picked", "direct", "unwrapped"] {
        assert_eq!(call(src, func, &[1000]), Some(1000), "{func}");
    }
    assert_eq!(call(src, "shared", &[10]), Some(10 * (3 + 5 + 4 + 3 + 3)));
    let wasm = wasm(src);
    for func in ["picked", "direct", "unwrapped"] {
        assert_linear(&wasm, func, 2_000);
    }
    let (_, small) = run_and_measure(&wasm, "shared", 10);
    let (_, large) = run_and_measure(&wasm, "shared", 20_000);
    assert_eq!(small, large, "memory grew with the rounds");
}

#[test]
fn a_field_moves_out_of_a_variable_not_read_again() {
    let src = std::fs::read_to_string("tests/data/field_takes.ayu").unwrap();
    // `main` spawns, so this is a module with threads (atomic counts).
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "a! a/[7, 7]/0",
            "bx/[7, 7, 0]/1 [b/[7, 7]/0, b/[7, 7]/0]",
            "cx/[7, 7, 0]/1 c/[7, 7]/0",
            "dx/[7, 7, 0]/1 d/[7, 7]/0",
            "o+ o/[7, 7]/0 L",
            "p+ M 0",
            "01234z/[0, 7, 0, 1, 2, 3, 4]/6 01234/[7, 7, 0, 1, 2, 3, 4]/5",
            "[base2, base1, base0] base/[7, 7]/0",
            "e1! e2/[7, 7]/0",
            "h?"
        ]
    );
    let module = wasm(&src);
    let pages = |n: i64| {
        let (result, host) = run(&module, "churn", &[n], false).unwrap();
        (result, host.memory_pages)
    };
    let (small, pages_small) = pages(3);
    let (_, pages_large) = pages(5_000);
    assert_eq!(small, Some(3 * (1 + 1 + 11 + 2) + 15));
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
    // For each field read in the function, in order (an outer one before
    // the ones it reads through): whether it takes the field.
    let typed = ayu::check(&src).unwrap();
    let takes = |name: &str| {
        let mut found = Vec::new();
        fn walk(e: &ayu::typeck::TExpr, found: &mut Vec<bool>) {
            if let ayu::typeck::TExprKind::Load { take, .. } = &e.kind {
                found.push(*take);
            }
            ayu::typeck::for_each_child_ref(e, &mut |c| walk(c, found));
        }
        let f = typed.funcs.iter().find(|f| f.name == name).unwrap();
        walk(&f.body, &mut found);
        found
    };
    // `d.text` and `d.items` move out; `d.n` is a number. So `d` is owned.
    assert_eq!(takes("grown"), [true, true, false, false]);
    assert_eq!(
        typed
            .funcs
            .iter()
            .find(|f| f.name == "grown")
            .unwrap()
            .borrowed
            .first(),
        None
    );
    // `grown(shared).n` reads no variable; `own.label` and `own.inner.text`
    // (not `own.inner`, which it reads through) move, as other fields of
    // `own` are read after them but not these; `shared.text` does not, as
    // `shared` is read in the next round; `own.inner.items` moves too.
    assert_eq!(
        takes("churn"),
        [false, true, true, false, false, true, false]
    );
}

#[test]
fn a_field_that_moves_out_is_updated_in_place() {
    // The work grows with the rounds, not their square.
    let shapes = r#"
struct Acc { text: Bytes, n: Int }
struct Box { acc: Acc, label: String }

// std/db's `written`, in three lines.
fn grow(a: Acc) -> Acc {
  var text = a.text
  text = text.push(65)
  Acc { text: text, n: a.n + 1 }
}

pub fn grows(n: Int) -> Int {
  var a = Acc { text: Bytes.new(), n: 0 }
  for _ in 0..n {
    a = grow(a)
  }
  a.text.len()
}

// A field of a variable in tail position.
fn pushed(a: Acc) -> Bytes = a.text.push(66)

pub fn tail(n: Int) -> Int {
  var a = Acc { text: Bytes.new(), n: 0 }
  for i in 0..n {
    a = Acc { text: pushed(a), n: i }
  }
  a.text.len()
}

// Rebuilt from its own fields.
pub fn rebuilt(n: Int) -> Int {
  var acc = Acc { text: Bytes.new(), n: 0 }
  for _ in 0..n {
    acc = Acc { text: acc.text.concat("ab".to_bytes()), n: acc.n + 1 }
  }
  acc.text.len()
}

// A field of a field.
pub fn nested(n: Int) -> Int {
  var b = Box { acc: Acc { text: Bytes.new(), n: 0 }, label: "x" }
  for i in 0..n {
    var t = b.acc.text
    t = t.push(67)
    b = Box { acc: Acc { text: t, n: i }, label: b.label }
  }
  b.acc.text.len()
}
"#;
    let shapes = wasm(shapes);
    for func in ["grows", "tail", "rebuilt", "nested"] {
        assert_linear(&shapes, func, 20_000);
    }
    // std/db's statement of n rows, as it was made before it collected its
    // pieces in a List.
    let rows = wasm(&std::fs::read_to_string("tests/data/old_written.ayu").unwrap());
    assert_eq!(
        run_and_measure(&rows, "rows", 3).0,
        "($1), ($2), ($3)".len() as i64 + 3
    );
    assert_linear(&rows, "rows", 5_000);
}

#[test]
fn small_functions_of_numbers_are_expanded_in_place() {
    let src = r#"
fn larger(a: Int, b: Int) -> Int = if a > b { a } else { b }
fn between(x: Float, lo: Float, hi: Float) -> Bool = lo <= x && x <= hi
fn vowel(c: Char) -> Bool = c == 'a' || c == 'e' || c == 'i' || c == 'o' || c == 'u'
fn flip(b: Bool) -> Bool = !b
fn sign(n: Int) -> Int = if n < 0 { -1 } else if n > 0 { 1 } else { 0 }
// Operations that are one instruction: on bits, wrapping, a conversion.
fn rotate(x: Int, n: Int) -> Int = x.bit_or(x.shift_left(32)).shift_right(n).bit_and(4294967295)
fn mix(a: Int, b: Int) -> Int = a.wrapping_mul(31).wrapping_add(b).bit_xor(a.shift_right_unsigned(7))
fn root(x: Float) -> Int = x.sqrt().floor().to_int()
// A check that returns a `Result` or an `Option`: what it ends in is a
// constructor, or the call that makes an `Err`.
fn digit(d: Int) -> Result[Int, String] = if d >= 0 && d <= 9 { Ok(d) } else { Err("not a digit") }
fn even(n: Int) -> Option[Int] = if n.bit_and(1) == 0 { Some(n) } else { None }
fn two(a: Int, b: Int) -> Result[Int, String] {
  let x = digit(a)?
  let y = digit(b)?
  Ok(x * 10 + y)
}

// Not expanded: it can fail, it calls, it allocates.
fn half(a: Int, b: Int) -> Int = a / b
fn twice(n: Int) -> Int = larger(n, n) + larger(n, 0)
fn text(n: Int) -> String = "${n}"

fn noisy(n: Int) -> Int with Stdio {
  print(n)
  n
}

fn checked(a: Int, b: Int) -> Int
  requires larger(a, b) >= 0
  ensures result == larger(a, b)
{
  if a > b { a } else { b }
}

pub fn main() with Stdio {
  // Arguments are evaluated once, in order, before the body.
  print(larger(noisy(3), noisy(7)))
  // A call in an argument of a call, and the same function twice.
  print(larger(larger(1, 9), larger(larger(4, 2), 8)))
  print(sign(0 - 5) * 100 + sign(0) * 10 + sign(12))
  print(if between(0.5, 0.0, 1.0) && !between(1.5, 0.0, 1.0) { 1 } else { 0 })
  print(if vowel('e') && !vowel('z') && flip(false) { 1 } else { 0 })
  var total = 0
  var i = 0
  while i < 10 {
    total = total + larger(i, 10 - i)
    i = i + 1
  }
  print(total)
  let pick = fn(a: Int, b: Int) -> Int { larger(a, b) * 2 }
  print(pick(3, 4) + half(9, 2) + twice(5) + text(7).len() + checked(2, 6))
  print([3, 1, 2].to_list().fold(0, fn(m: Int, x: Int) -> Int { larger(m, x) }))
  print(5.compare(3) + 3.compare(5) * 10 + 'a'.compare('a') * 100)
  print(rotate(1, 1) + mix(noisy(2), 3) + root(17.0))
  // Taken apart at once, kept, and passed on.
  print("${two(4, 2).unwrap_or(-1)} ${two(4, 12).unwrap_or(-1)} ${two(noisy(1), 0).unwrap_or(-1)}")
  let kept = digit(11)
  let found = match even(4) {
    Some(n) => n
    None => 0
  }
  let missing = match even(3) {
    Some(n) => n
    None => 0
  }
  print("${kept.unwrap_or(-1)} ${digit(7).unwrap_or(-1)} ${found} ${missing} ${even(8).unwrap_or(0)}")
  match digit(12) {
    Ok(_) => print("ok")
    Err(e) => print(e)
  }
}

pub fn most(a: Int, b: Int) -> Int = larger(sign(a), sign(b))
// A shift by more than 63 fails where it is written, expanded or not.
pub fn turned(n: Int) -> Int = rotate(6, n)
"#;
    // With trace points (calls) and without (bodies in place of calls).
    for wasm in [wasm(src), wasm_no_trace(src)] {
        let out: Vec<String> = run(&wasm, "main", &[], false)
            .unwrap()
            .1
            .output
            .iter()
            .map(|v| v.to_string())
            .collect();
        assert_eq!(
            out,
            [
                "3",
                "7",
                "7",
                "9",
                "-99",
                "1",
                "1",
                "75",
                "29",
                "3",
                "-9",
                "2",
                "2147483717",
                "1",
                "42 -1 10",
                "-1 7 4 0 8",
                "not a digit"
            ]
        );
        assert_eq!(run(&wasm, "turned", &[1], false).unwrap().0, Some(3));
        let failure = format!("{:#}", run(&wasm, "turned", &[64], false).unwrap_err());
        assert!(
            failure.contains("shift by 64 out of range in `shift_right`")
                && failure.contains("in 'rotate'"),
            "{failure}"
        );
        assert_eq!(run(&wasm, "most", &[-4, 0], false).unwrap().0, Some(0));
        assert_eq!(run(&wasm, "most", &[-4, -1], false).unwrap().0, Some(-1));
    }
    // With trace points every call is a span, so the calls stay; without
    // them, the calls of the five small functions are gone.
    let calls = |trace: bool| {
        let typed = ayu::check(src).unwrap();
        let wasm = ayu::generate_with(
            &typed,
            ayu::codegen::Options {
                trace,
                ..Default::default()
            },
        );
        wasmparser::validate(&wasm).expect("generated module must validate");
        let mut names = Vec::new();
        let mut called = Vec::new();
        for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
            match payload.unwrap() {
                wasmparser::Payload::CodeSectionEntry(body) => {
                    for op in body.get_operators_reader().unwrap() {
                        if let wasmparser::Operator::Call { function_index } = op.unwrap() {
                            called.push(function_index);
                        }
                    }
                }
                wasmparser::Payload::CustomSection(c) => {
                    if let wasmparser::KnownCustom::Name(reader) = c.as_known() {
                        for part in reader {
                            if let wasmparser::Name::Function(map) = part.unwrap() {
                                for n in map {
                                    let n = n.unwrap();
                                    names.push((n.index, n.name.to_string()));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        let count = |name: &str| {
            let index = names.iter().find(|(_, n)| n == name).unwrap().0;
            called.iter().filter(|c| **c == index).count()
        };
        [
            count("larger"),
            count("sign"),
            count("between"),
            count("vowel"),
            count("flip"),
            count("rotate"),
            count("mix"),
            count("root"),
            count("digit"),
            count("even"),
            count("half"),
            count("twice"),
            count("text"),
        ]
    };
    assert_eq!(calls(false), [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1]);
    let traced = calls(true);
    assert!(traced[..10].iter().all(|n| *n > 0), "{traced:?}");
}

/// A small function with variables and `?` in it is expanded where it is
/// called, and those it calls inside it: what it gives, where its errors
/// went, and what it holds on to are what a call's are.
#[test]
fn a_body_with_variables_and_question_marks_is_expanded_in_place() {
    let src = r#"
fn digit(d: Int) -> Result[Int, String] =
  if d >= 0 && d <= 9 { Ok(d) } else { Err("not a digit") }

fn label(n: Int) -> String = "number ${n} of them"

fn pair(a: Int, b: Int) -> Result[Int, String] {
  let x = digit(a)?
  // A variable that holds memory, dropped on each way out.
  let text = label(x)
  let y = digit(b)?
  Ok(x * 10 + y + text.len() - text.len())
}

fn quad(i: Int) -> Result[Int, String] {
  let hi = pair(i % 10, i / 10 % 10)?
  let lo = pair(i / 100 % 10, if i % 7 == 0 { 10 } else { i / 1000 % 10 })?
  Ok(hi * 100 + lo)
}

// Calls itself: expanded once at most, and the call inside stays a call.
fn down(n: Int) -> Result[Int, String] {
  if n == 0 {
    return digit(11)
  }
  let below = down(n - 1)?
  Ok(below + 1)
}

fn first(a: Int, b: Int) -> Option[Int] {
  let x = if a > 0 { Some(a) } else { None }
  let got = x?
  Some(got + b)
}

pub fn sums(n: Int) -> Int {
  var total = 0
  var errors = 0
  var i = 0
  while i < n {
    match quad(i) {
      Ok(v) => total = total + v
      Err(_) => errors = errors + 1
    }
    total = total + first(i % 3, 1).unwrap_or(0)
    i = i + 1
  }
  total * 1000 + errors
}

pub fn main() with Stdio, Log {
  print(sums(2000))
  match pair(12, 3) {
    Ok(_) => print("ok")
    Err(e) => log_error(t"first of the pair: ${e}")
  }
  match quad(7000) {
    Ok(_) => print("ok")
    Err(e) => log_error(t"second pair: ${e}")
  }
  match down(3) {
    Ok(_) => print("ok")
    Err(e) => log_error(t"down: ${e}")
  }
}
"#;
    // The same sums with and without the expansion (trace points keep
    // every call a call).
    let expected = {
        let digit = |d: i64| (0..=9).contains(&d).then_some(d);
        let pair = |a: i64, b: i64| Some(digit(a)? * 10 + digit(b)?);
        let (mut total, mut errors) = (0i64, 0i64);
        for i in 0..2000i64 {
            let last = if i % 7 == 0 { 10 } else { i / 1000 % 10 };
            let quad =
                pair(i % 10, i / 10 % 10).and_then(|hi| Some(hi * 100 + pair(i / 100 % 10, last)?));
            match quad {
                Some(v) => total += v,
                None => errors += 1,
            }
            if i % 3 > 0 {
                total += i % 3 + 1;
            }
        }
        total * 1000 + errors
    };
    for trace in [false, true] {
        let typed = ayu::check(src).unwrap();
        let wasm = ayu::generate_with(
            &typed,
            ayu::codegen::Options {
                trace,
                ..Default::default()
            },
        );
        assert_eq!(
            run(&wasm, "sums", &[2000], false).unwrap().0,
            Some(expected)
        );
        // What the variables held is dropped on every way out.
        let pages = |n: i64| run(&wasm, "sums", &[n], false).unwrap().1.memory_pages;
        assert_eq!(pages(200), pages(40_000), "trace: {trace}");
    }
    // Where an error went names the functions it passed, expanded or not.
    let (out, _) = run_logs("inline-bodies", src, &[], &[]);
    let traces: Vec<String> = out
        .lines()
        .filter_map(|l| {
            let i = l.find("\"err.trace\":")?;
            let rest = &l[i..];
            Some(rest[..rest.find(']')? + 1].to_string())
        })
        .collect();
    assert_eq!(
        traces,
        [
            r#""err.trace":["main.ayu:3 digit","main.ayu:8 pair"]"#,
            r#""err.trace":["main.ayu:3 digit","main.ayu:11 pair","main.ayu:17 quad"]"#,
            r#""err.trace":["main.ayu:3 digit","main.ayu:26 down","main.ayu:26 down","main.ayu:26 down"]"#,
        ]
    );
}

/// Where a `match` or a `?` takes apart what a body expanded in place
/// returns, the body goes straight to the arm of the variant it returns,
/// whatever the arms' order and with `_` among them: the same values as a
/// call's, and nothing held on to.
#[test]
fn an_expanded_body_goes_to_the_arm_of_what_it_returns() {
    let src = r#"
fn label(n: Int) -> String = "number ${n} of them"

// Memory in either variant.
fn word(i: Int) -> Result[String, String] {
  let s = label(i)
  if i % 3 == 0 { Err(s) } else { Ok(s) }
}

fn half(i: Int) -> Option[Int] = if i % 2 == 0 { Some(i / 2) } else { None }

// A `match` whose arms are what the function returns.
fn both(i: Int) -> Result[Int, String] = match half(i) {
  Some(h) => if h % 5 == 0 { Err("a multiple of ten") } else { Ok(h) }
  None => digit(i % 12)
}

fn digit(d: Int) -> Result[Int, String] =
  if d >= 0 && d <= 9 { Ok(d) } else { Err("not a digit") }

fn through(i: Int) -> Result[Int, String] {
  let w = word(i)?
  let b = both(i)?
  Ok(w.len() + b)
}

pub fn sums(n: Int) -> Int {
  var total = 0
  var i = 0
  while i < n {
    // The arms in the variants' order, and not.
    match word(i) {
      Ok(_) => total = total + 1
      Err(e) => total = total + e.len()
    }
    match word(i + 1) {
      Err(_) => total = total + 2
      Ok(s) => total = total + s.len() * 3
    }
    // `_` for a variant, and for all of them.
    match word(i + 2) {
      Ok(s) => total = total + s.len() * 5
      _ => total = total + 7
    }
    match word(i) {
      _ => total = total + 11
    }
    match half(i) {
      None => total = total + 13
      Some(h) => total = total + h
    }
    total = total + match both(i) {
      Ok(v) => v * 17
      Err(e) => e.len() * 19
    }
    match through(i) {
      Ok(v) => total = total + v * 23
      Err(e) => total = total + e.len() * 29
    }
    i = i + 1
  }
  total
}
"#;
    let run_with = |trace: bool, n: i64| {
        let typed = ayu::check(src).unwrap();
        let wasm = ayu::generate_with(
            &typed,
            ayu::codegen::Options {
                trace,
                ..Default::default()
            },
        );
        let (value, stats) = run(&wasm, "sums", &[n], false).unwrap();
        (value, stats.memory_pages)
    };
    // Trace points keep every call a call.
    assert_eq!(run_with(false, 1000).0, Some(4_039_313));
    assert_eq!(run_with(true, 1000).0, Some(4_039_313));
    assert_eq!(run_with(false, 200).1, run_with(false, 40_000).1);
}

/// An `Int` added to a string is written straight after it when the string
/// has the room: the same text as its string added, for every sign and
/// length, and a string something else holds is not written to.
#[test]
fn an_int_is_written_straight_after_a_string() {
    let src = r#"
fn side(n: Int) -> Int with Stdio {
  print(n)
  n
}

pub fn main() with Stdio {
  // Short and long, with and without room, and every sign.
  var line = ""
  let least = -9223372036854775807 - 1
  let numbers = [0, 7, -7, 10, 99, 100, -100, 123456789, 9223372036854775807, least]
  for n in numbers {
    line = line + "<${n}>"
  }
  print(line)
  // A string something else holds stays as it was.
  let kept = line
  line = line + 42.to_string()
  print(kept.len())
  print(line.len())
  // A text of the program is not written to.
  var fixed = "n="
  var round = 0
  while round < 3 {
    let made = fixed + round.to_string()
    print(made)
    round = round + 1
  }
  print(fixed)
  // Long enough to grow many times over.
  var long = ""
  var i = 0
  while i < 3000 {
    long = long + i.to_string() + "," + (-i).to_string() + ";"
    i = i + 1
  }
  print(long.len())
  print(long.substring(long.len() - 22, long.len()))
  // What is written out is evaluated after what it is added to.
  var order = "a"
  order = order + side(1).to_string() + side(2).to_string() + "${side(3)}"
  print(order)
}
"#;
    let expected = [
        "<0><7><-7><10><99><100><-100><123456789><9223372036854775807><-9223372036854775808>",
        "83",
        "85",
        "n=0",
        "n=1",
        "n=2",
        "n=",
        "30779",
        "2998,-2998;2999,-2999;",
        "1",
        "2",
        "3",
        "a123",
    ];
    assert_eq!(lines(src), expected);
    // Nothing is left behind, with room or without.
    let grows = r#"
pub fn build(rounds: Int) -> Int {
  var total = 0
  var round = 0
  while round < rounds {
    var line = ""
    var i = 0
    while i < 50 {
      line = line + "w${i * round - 1000},"
      i = i + 1
    }
    total = total + line.len()
    round = round + 1
  }
  total
}
"#;
    let wasm = wasm_no_trace(grows);
    let pages = |n: i64| run(&wasm, "build", &[n], false).unwrap().1.memory_pages;
    assert_eq!(pages(20), pages(20_000));
}

/// A short text is copied in the module, 8 or 4 bytes at a time or one by
/// one, and a long one by `memory.copy`: every length gives the same bytes,
/// in a part of a string, in a string added to where it is, and in a new one.
#[test]
fn texts_of_every_length_are_copied_whole() {
    let base = "abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let src = format!(
        r#"
pub fn main() with Stdio {{
  let base = "{base}"
  var n = 0
  while n <= 40 {{
    // A part, from an odd offset.
    print(base.substring(3, 3 + n))
    // A new string: neither side has room.
    print(base.substring(0, 5) + base.substring(7, 7 + n))
    n = n + 1
  }}
  // Added to where it is: `acc` has room after it has grown once.
  var acc = base.substring(0, 40)
  n = 0
  while n <= 40 {{
    acc = acc + base.substring(1, 1 + n)
    n = n + 1
  }}
  print(acc)
}}
"#
    );
    let mut expected = Vec::new();
    for n in 0..=40 {
        expected.push(base[3..3 + n].to_string());
        expected.push(format!("{}{}", &base[..5], &base[7..7 + n]));
    }
    let mut acc = base[..40].to_string();
    for n in 0..=40 {
        acc.push_str(&base[1..1 + n]);
    }
    expected.push(acc);
    assert_eq!(lines(&src), expected);
}

/// The prelude reads a string's bytes where they are (`byte_at`, in
/// `chars` and in a string's hash): the same characters and the same
/// lookups, for keys of every length, and nothing is held on to.
#[test]
fn a_strings_bytes_are_read_in_place() {
    let src = r#"
fn key(n: Int) -> String {
  var k = ""
  var i = 0
  while i < n {
    k = k + "k${i % 10}"
    i = i + 1
  }
  k
}

pub fn lookups(rounds: Int) -> Int {
  var total = 0
  var round = 0
  while round < rounds {
    var m: Map[String, Int] = Map.new()
    var n = 0
    while n <= 20 {
      m = m.insert(key(n), n)
      n = n + 1
    }
    n = 0
    while n <= 20 {
      total = total + m.get_or(key(n), 1000) + m.get_or(key(n) + "x", 0)
      n = n + 1
    }
    // A string made for the call, and one in a variable.
    let text = key(3)
    total = total + text.chars().len() + key(2).chars().len()
    round = round + 1
  }
  total
}

pub fn main() with Stdio {
  for c in "a\u{e9}z\u{1F41F}".chars() {
    print(c.to_int())
  }
  print("".chars().len())
  print(lookups(1))
}
"#;
    let expected = [97, 233, 122, 0x1F41F, 0, 210 + 6 + 4];
    let expected: Vec<String> = expected.iter().map(|n: &i64| n.to_string()).collect();
    assert_eq!(lines(src), expected);
    let wasm = wasm_no_trace(src);
    let pages = |n: i64| run(&wasm, "lookups", &[n], false).unwrap().1.memory_pages;
    assert_eq!(pages(20), pages(5_000));
}

/// An array or a string that is a field of a variable is read where it is,
/// with no reference taken (`shelf.names.at(i)`, `shelf.title.len()`): the
/// same values, also where the index gives the variable away, and nothing
/// held on to or freed twice.
#[test]
fn a_field_of_a_variable_is_read_without_a_reference() {
    let src = r#"
struct Shelf { title: String, names: Array[String], counts: Array[Int] }
struct Room { shelf: Shelf, floor: Int }

fn label(n: Int) -> String = "name ${n}"

fn shelf(n: Int) -> Shelf {
  var names: Array[String] = []
  var counts: Array[Int] = []
  var i = 0
  while i < n {
    names = names.push(label(i))
    counts = counts.push(i * i)
    i = i + 1
  }
  Shelf { title: label(n), names: names, counts: counts }
}

// Takes the shelf: after this the caller's variable holds nothing.
fn last_index(s: Shelf) -> Int = s.names.len() - 1

pub fn reads(rounds: Int) -> Int {
  var total = 0
  var round = 0
  while round < rounds {
    let s = shelf(10)
    var i = 0
    while i < s.names.len() {
      total = total + s.names.at(i).len() + s.counts.at(i) + s.title.len()
      i = i + 1
    }
    // A field of a field.
    let room = Room { shelf: shelf(4), floor: 2 }
    total = total + room.shelf.counts.at(3) + room.shelf.names.at(room.floor).len()
    // The index gives the variable away: the array is still there to read.
    let given = shelf(6)
    total = total + given.counts.at(last_index(given))
    // And the element outlives the variable it came from.
    let kept = shelf(3).names.at(1)
    total = total + kept.len()
    round = round + 1
  }
  total
}

pub fn main() with Stdio {
  print(reads(1))
}
"#;
    // 10 names of 6 bytes, the squares below 10, the title (7 bytes) ten
    // times; 9 and 6; 25; 6.
    let expected = 60 + 285 + 70 + 9 + 6 + 25 + 6;
    assert_eq!(lines(src), [expected.to_string()]);
    let wasm = wasm_no_trace(src);
    let pages = |n: i64| run(&wasm, "reads", &[n], false).unwrap().1.memory_pages;
    assert_eq!(pages(20), pages(20_000));
}

/// `==` on strings only reads them (SPEC §9): a variable, a field, an element
/// of an array and a literal are compared where they are, and a string made
/// for the comparison is dropped after it. What a side does to the other's
/// variable before the comparison is seen, and nothing leaks.
#[test]
fn strings_are_compared_where_they_are() {
    let src = r#"
struct Entry { name: String, alias: String }

fn label(n: Int) -> String = "name ${n}"

fn kind(s: String) -> Int = match s {
  "name 1" => 1
  "name 2" => 2
  _ => 0
}

pub fn compares(rounds: Int) -> Int {
  var total = 0
  var round = 0
  while round < rounds {
    var names: Array[String] = []
    var i = 0
    while i < 8 {
      names = names.push(label(i % 4))
      i = i + 1
    }
    let e = Entry { name: label(2), alias: label(3) }
    let key = label(2)
    i = 0
    while i < names.len() {
      // An element and a variable, both ways round.
      if names.at(i) == key { total = total + 1 }
      if key != names.at(i) { total = total + 10 }
      // A field, a literal, and strings made for the comparison.
      if names.at(i) == e.name { total = total + 100 }
      if e.alias == "name 3" { total = total + 1000 }
      if label(i) == names.at(i) { total = total + 10000 }
      if label(i) + "!" == names.at(i) + "!" { total = total + 100000 }
      total = total + kind(names.at(i))
      i = i + 1
    }
    // The right side assigns the variable the left side reads.
    var a = label(5)
    if a == { a = label(6); label(5) } { total = total + 1000000 }
    if a == label(6) { total = total + 1000000 }
    // And the array the left side's element is in.
    var words = [label(7), label(8)]
    if words.at(0) == { words = [label(9)]; label(7) } { total = total + 1000000 }
    if words.at(0) == label(9) { total = total + 1000000 }
    round = round + 1
  }
  total
}

pub fn main() with Stdio {
  print(compares(1))
}
"#;
    // Of the 8 names, 2 are "name 2" (== key, == e.name) and 6 are not; the
    // alias is "name 3" each time; `label(i)` is the name for i < 4, with
    // and without the "!"; `kind` gives 1 and 2 twice each; the four at the
    // end all hold.
    let expected = 2 + 60 + 200 + 8000 + 40_000 + 400_000 + 6 + 4_000_000;
    assert_eq!(lines(src), [expected.to_string()]);
    let wasm = wasm_no_trace(src);
    let pages = |n: i64| run(&wasm, "compares", &[n], false).unwrap().1.memory_pages;
    assert_eq!(pages(20), pages(20_000));
}

/// A loop that only pushes to an array keeps the array's length in a local
/// (SPEC §9): what the loop and the code after it see is what they would
/// with the length in the array, for an array something else holds, a loop
/// left by `break`, a loop in a loop, and more arrays than have a local.
#[test]
fn a_loop_that_pushes_keeps_the_length_where_nobody_sees() {
    let src = r#"
fn label(n: Int) -> String = "item ${n}"

fn first_over(limit: Int) -> Int {
  // A loop with a `return` in it.
  var seen: Array[Int] = []
  var i = 0
  while i < 100 {
    seen = seen.push(i * 3)
    if seen.len() > limit {
      return seen.at(seen.len() - 1) + seen.len()
    }
    i = i + 1
  }
  seen.len()
}

pub fn rounds(n: Int) -> Int {
  var total = 0
  var round = 0
  while round < n {
    var names: Array[String] = []
    var i = 0
    while i < 20 {
      names = names.push(label(i))
      i = i + 1
    }
    total = total + names.len() + names.at(19).len()
    round = round + 1
  }
  total
}

pub fn main() with Stdio {
  // From empty, with the length and an element read in the loop.
  var xs: Array[Int] = []
  var i = 0
  var read = 0
  while i < 1000 {
    xs = xs.push(i * 2)
    read = read + xs.len() + xs.at(i / 2)
    i = i + 1
  }
  print(xs.len())
  print(read)
  print(xs.at(999))
  // An array something else holds: the other keeps what it had.
  let before = xs
  var j = 0
  while j < 5 {
    xs = xs.push(j)
    j = j + 1
  }
  print(before.len())
  print(xs.len())
  print(xs.at(1004))
  // A loop that does not run, and one left by `break`, with `continue`.
  var none: Array[Int] = [7]
  while none.len() > 5 {
    none = none.push(1)
  }
  print(none.len())
  var some: Array[Int] = []
  var k = 0
  while true {
    k = k + 1
    if k % 2 == 0 {
      continue
    }
    some = some.push(k)
    if some.len() == 10 {
      break
    }
  }
  print(some.len())
  print(some.at(9))
  // A `break` in the middle of a `push`.
  var cut: Array[Int] = [1, 2]
  var c = 0
  while true {
    cut = cut.push(if c == 3 { break } else { c })
    c = c + 1
  }
  print(cut.len())
  // A loop in a loop: the outer array is pushed to in both, and an inner
  // one is made anew each time round.
  var all: Array[Int] = []
  var sizes: Array[Int] = []
  var a = 0
  while a < 30 {
    var row: Array[Int] = []
    var b = 0
    while b < a {
      row = row.push(b)
      all = all.push(a * b)
      b = b + 1
    }
    sizes = sizes.push(row.len())
    all = all.push(-1)
    a = a + 1
  }
  print(all.len())
  print(sizes.fold(0, fn(acc: Int, x: Int) -> Int { acc + x }))
  print(all.fold(0, fn(acc: Int, x: Int) -> Int { acc + x }))
  // More arrays in one loop than have a local each.
  var p: Array[Int] = []
  var q: Array[Int] = []
  var r: Array[Int] = []
  var s: Array[Int] = []
  var t: Array[Int] = []
  var u: Array[Int] = []
  var m = 0
  while m < 50 {
    p = p.push(m)
    q = q.push(m)
    r = r.push(m)
    s = s.push(m)
    t = t.push(m)
    u = u.push(m)
    if m % 2 == 0 {
      u = u.push(m)
    }
    m = m + 1
  }
  print(p.len() + q.len() + r.len() + s.len() + t.len() + u.len())
  // What is pushed to after the loop, changed and shortened.
  p = p.push(99)
  p = p.set(0, 5)
  p = p.pop()
  print(p.len())
  print(p.at(0) + p.at(49))
  // Bytes.
  var bytes = Bytes.new()
  var n = 0
  while n < 300 {
    bytes = bytes.push(n % 256)
    n = n + 1
  }
  print(bytes.len())
  print(bytes.at(299))
  print(first_over(10))
  print(first_over(1000))
  print(rounds(3))
}
"#;
    let expected = [
        1000, 999_500, 1998, 1000, 1005, 4, 1, 10, 19, 5, 465, 435, 90_305, 325, 50, 54, 300, 43,
        41, 100, 81,
    ];
    let expected: Vec<String> = expected.iter().map(|n: &i64| n.to_string()).collect();
    assert_eq!(lines(src), expected);
    // The elements pushed are dropped with the array.
    let wasm = wasm_no_trace(src);
    let pages = |n: i64| run(&wasm, "rounds", &[n], false).unwrap().1.memory_pages;
    assert_eq!(pages(20), pages(20_000));
}

#[test]
fn constructors_take_freed_objects_off_their_lists() {
    // Objects of several sizes, built and freed in turn: each constructor
    // must take what was freed for its size (and nothing of another size),
    // or values would overlap or memory would grow.
    let src = r#"
struct One { a: Int }
struct Three { a: Int, b: String, c: Int }
enum Shape { Dot, Circle(Int), Box(Int, Int), Solid(Int, Int, Int) }

fn area(s: Shape) -> Int = match s {
  Dot => 0
  Circle(r) => r * r * 3
  Box(w, h) => w * h
  Solid(w, h, d) => w * h * d
}

fn shape(i: Int) -> Shape =
  if i % 4 == 0 { Dot } else if i % 4 == 1 { Circle(i) } else if i % 4 == 2 { Box(i, 2) } else { Solid(i, 1, 2) }

pub fn churn(rounds: Int) -> Int {
  var total = 0
  var kept: List[Shape] = Nil
  var i = 0
  while i < rounds {
    let one = One { a: i }
    let three = Three { a: i, b: "t${i}", c: one.a + 1 }
    let pair = (three.c, one.a)
    total = total + area(shape(i)) % 97 + three.b.len() + pair.0 - pair.1
    // Some stay alive across rounds, so freed and live objects mix.
    if i % 5 == 0 {
      kept = match kept {
        Cons(_, Cons(_, Cons(_, rest))) => Cons(shape(i), rest)
        other => Cons(shape(i), other)
      }
    }
    i = i + 1
  }
  total + kept.fold(0, fn(n: Int, s: Shape) -> Int { n + area(s) % 7 })
}
"#;
    let expected = |rounds: i64| {
        let area = |i: i64| match i % 4 {
            0 => 0,
            1 => i * i * 3,
            2 => i * 2,
            _ => i * 2,
        };
        let mut total = 0;
        let mut kept: Vec<i64> = Vec::new();
        for i in 0..rounds {
            total += area(i) % 97 + 1 + i.to_string().len() as i64 + 1;
            if i % 5 == 0 {
                if kept.len() >= 3 {
                    kept.drain(..3);
                }
                kept.insert(0, i);
            }
        }
        total + kept.iter().map(|i| area(*i) % 7).sum::<i64>()
    };
    let wasm = wasm_no_trace(src);
    let (small, pages_small) = run_and_measure(&wasm, "churn", 50);
    let (large, pages_large) = run_and_measure(&wasm, "churn", 30_000);
    assert_eq!(small, expected(50));
    assert_eq!(large, expected(30_000));
    assert_eq!(pages_small, pages_large);
}

/// Loads a program from disk, as `ayu run` does; errors name their file.
fn load(path: &std::path::Path, mode: ayu::Mode) -> Result<ayu::typeck::TProgram, String> {
    let mut files = Vec::new();
    ayu::check_path(path, mode, &mut files).map_err(|e| ayu::package::describe(&files, &e))
}

#[test]
fn packages_are_imported_by_directory() {
    let dir = std::path::Path::new("examples/packages");
    let program = load(&dir.join("main.ayu"), ayu::Mode::Build).unwrap();
    let out: Vec<String> = run(&ayu::generate(&program), "main", &[], false)
        .unwrap()
        .1
        .output
        .iter()
        .map(|v| v.to_string())
        .collect();
    assert_eq!(
        out,
        [
            "7.14159",
            "box.....: 6.0",
            "6.28318",
            "x..",
            "circle,square"
        ]
    );
    // Only the main package's (non-generic) public functions are exports, and
    // imported packages' tests are left out.
    let exported: Vec<&str> = program
        .funcs
        .iter()
        .filter(|f| f.export)
        .map(|f| f.name.as_str())
        .collect();
    assert_eq!(exported, ["main"]);
    let tests = load(&dir.join("main.ayu"), ayu::Mode::Test).unwrap();
    let results = ayu::runtime::run_tests(&ayu::generate_tests(&tests), "");
    let names: Vec<&str> = results.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["areas add up"]);
    // A directory is a package: its files share their private items, and its
    // imports resolve from the project root.
    let lib = load(&dir.join("geometry"), ayu::Mode::Test).unwrap();
    let results = ayu::runtime::run_tests(&ayu::generate_tests(&lib), "");
    assert_eq!(results.len(), 1);
    assert!(results[0].failure.is_none(), "{:?}", results[0].failure);
}

#[test]
fn package_errors_name_the_problem() {
    let root = std::env::temp_dir().join(format!("ayu-packages-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("ayu.toml", "");
    write(
        "lib/lib.ayu",
        "pub fn shown() -> Int = hidden()\nfn hidden() -> Int = 1\nenum Secret { S }\n",
    );
    write("a/a.ayu", "import \"b\"\npub fn fa() -> Int = 1\n");
    write("b/b.ayu", "import \"a\"\npub fn fb() -> Int = 1\n");
    let err = |src: &str| {
        write("main.ayu", src);
        match load(&root.join("main.ayu"), ayu::Mode::Build) {
            Ok(_) => panic!("expected an error"),
            Err(e) => e,
        }
    };
    let e = err("import \"lib\"\npub fn main() -> Int = lib.hidden()");
    assert!(e.ends_with("main.ayu:2:24: unknown function 'lib.hidden' ('hidden' is not `pub` in the package \"lib\")"), "{e}");
    let e = err("import \"lib\"\nfn f() -> Int = match lib.S { _ => 0 }");
    assert!(e.contains("'S' is not `pub`"), "{e}");
    let e = err("import \"lib\"\npub fn main() -> Int = shown()");
    assert!(e.contains("unknown function 'shown'"), "{e}");
    let e = err("import \"a\"\npub fn main() -> Int = a.fa()");
    assert!(
        e.contains("b/b.ayu:1:1: import cycle: \"a\" imports \"b\" imports \"a\""),
        "{e}"
    );
    let e = err("import \"nope\"");
    assert!(e.contains("package \"nope\" not found"), "{e}");
    let e = err("import \"github.com/someone/ayu-json\" as json");
    assert!(
        e.contains(
            "is not a dependency of this project: run `ayu get github.com/someone/ayu-json`"
        ),
        "{e}"
    );
    let e = err("import \"lib\"\nfn f(lib: Int) -> Int = lib");
    assert!(e.contains("'lib' is an imported package"), "{e}");
    let e = err("import \"lib\"\nimport \"a/lib\"");
    assert!(e.contains("'lib' already names the package \"lib\""), "{e}");
    let e = err("import \"../x\"");
    assert!(e.contains("is not a package path"), "{e}");
    // Fine: a program that uses only what is public.
    write(
        "main.ayu",
        "import \"lib\"\npub fn main() -> Int = lib.shown()",
    );
    let program = load(&root.join("main.ayu"), ayu::Mode::Build).unwrap();
    assert_eq!(
        run(&ayu::generate(&program), "main", &[], false).unwrap().0,
        Some(1)
    );
    let _ = std::fs::remove_dir_all(&root);
    // A program given as text has no directory to import from.
    assert!(compile_err("import \"lib\"").contains("cannot import packages"));
}

#[test]
fn modules_are_fetched_with_ayu_get() {
    use std::path::Path;
    use std::process::Command;
    let base = std::env::temp_dir().join(format!("ayu-modules-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let mirror = base.join("mirror");
    let write = |path: &Path, text: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let git = |dir: &Path, args: &[&str]| {
        let ok = Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    let release = |dir: &Path, tag: &str| {
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-qm", tag]);
        git(dir, &["tag", "-f", tag]);
    };
    // ayu-text v1.0.0 and v1.1.0, with a package of its own imported by directory.
    let text = mirror.join("github.com/someone/ayu-text");
    std::fs::create_dir_all(&text).unwrap();
    git(&text, &["init", "-q"]);
    write(
        &text.join("text.ayu"),
        "import \"util\"\npub fn shout(s: String) -> String = util.bang(\"<\" + s + \">\")\n",
    );
    write(
        &text.join("util/util.ayu"),
        "pub fn bang(s: String) -> String = s + \"!\"\n",
    );
    release(&text, "v1.0.0");
    write(
        &text.join("util/util.ayu"),
        "pub fn bang(s: String) -> String = s + \"!!\"\n",
    );
    release(&text, "v1.1.0");
    // ayu-greet v0.1.0 requires ayu-text v1.1.0.
    let greet = mirror.join("github.com/someone/ayu-greet");
    std::fs::create_dir_all(&greet).unwrap();
    git(&greet, &["init", "-q"]);
    write(
        &greet.join("ayu.toml"),
        "[dependencies]\n\"github.com/someone/ayu-text\" = \"v1.1.0\"\n",
    );
    write(
        &greet.join("greet.ayu"),
        "import \"github.com/someone/ayu-text\" as text\npub fn hello(n: String) -> String = text.shout(\"hello \" + n)\n",
    );
    release(&greet, "v0.1.0");

    let app = base.join("app");
    write(
        &app.join("ayu.toml"),
        "[package]\nname = \"app\"\nayu = \"0.1\"\n\n[standards]\notel = \"1.45\"\n",
    );
    write(
        &app.join("main.ayu"),
        "import \"github.com/someone/ayu-greet\" as greet\nimport \"github.com/someone/ayu-text/util\"\npub fn main() with Stdio {\n  print(greet.hello(\"ayu\"))\n  print(util.bang(\"x\"))\n}\n",
    );
    let ayu = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
            .current_dir(&app)
            .env("AYU_HOME", base.join("home"))
            .env("AYU_GIT_MIRROR", format!("file://{}", mirror.display()))
            .args(args)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        (out.status.success(), text)
    };
    let (ok, out) = ayu(&["run", "main.ayu"]);
    assert!(
        !ok && out.contains("run `ayu get github.com/someone/ayu-greet`"),
        "{out}"
    );
    // The project asks for ayu-text v1.0.0, ayu-greet for v1.1.0: the build
    // list takes the higher one (minimal version selection).
    let (ok, out) = ayu(&[
        "get",
        "github.com/someone/ayu-text@v1.0.0",
        "github.com/someone/ayu-greet",
    ]);
    assert!(ok, "{out}");
    assert_eq!(
        out,
        "github.com/someone/ayu-greet v0.1.0  (pure)\ngithub.com/someone/ayu-text v1.1.0  (pure)\n"
    );
    let toml = std::fs::read_to_string(app.join("ayu.toml")).unwrap();
    assert!(toml.ends_with("[dependencies]\n\"github.com/someone/ayu-text\" = \"v1.0.0\"\n\"github.com/someone/ayu-greet\" = \"v0.1.0\"\n"), "{toml}");
    let lock = std::fs::read_to_string(app.join("ayu.lock")).unwrap();
    assert_eq!(lock.matches("[[module]]").count(), 2, "{lock}");
    assert_eq!(
        ayu(&["run", "main.ayu"]),
        (true, "<hello ayu>!!\nx!!\n".to_string())
    );
    // A fresh machine fetches what the lock lists.
    std::fs::remove_dir_all(base.join("home")).unwrap();
    assert_eq!(
        ayu(&["run", "main.ayu"]),
        (true, "<hello ayu>!!\nx!!\n".to_string())
    );
    // A tag moved to other contents no longer matches the lock.
    write(
        &greet.join("greet.ayu"),
        "pub fn hello(n: String) -> String = n\n",
    );
    release(&greet, "v0.1.0");
    std::fs::remove_dir_all(base.join("home")).unwrap();
    let (ok, out) = ayu(&["run", "main.ayu"]);
    assert!(!ok && out.contains("does not match ayu.lock"), "{out}");
    // ayu.toml asking for more than the lock has.
    write(
        &app.join("ayu.toml"),
        "[dependencies]\n\"github.com/someone/ayu-text\" = \"v1.2.0\"\n",
    );
    let (ok, out) = ayu(&["run", "main.ayu"]);
    assert!(
        !ok && out.contains("but ayu.lock does not have it: run `ayu get`"),
        "{out}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn large_programs_compile() {
    // The instantiation limit is for generic code, not for the program's own
    // functions: 12,000 of them used to hit it.
    let mut src = String::new();
    for i in 0..12_000 {
        src += &format!("fn f{i}(x: Int) -> Int = x + {i}\n");
    }
    src += "pub fn main() -> Int = f11999(1)\n";
    assert_eq!(call(&src, "main", &[]), Some(12_000));
}

#[test]
fn capability_budgets_hold_modules_to_their_grant() {
    use std::path::Path;
    use std::process::Command;
    let base = std::env::temp_dir().join(format!("ayu-budgets-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let mirror = base.join("mirror");
    let write = |path: &Path, text: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let release = |dir: &Path, tag: &str| {
        for args in [
            &["init", "-q"][..],
            &["add", "-A"],
            &["commit", "-qm", tag],
            &["tag", tag],
        ] {
            let ok = Command::new("git")
                .current_dir(dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "git {args:?}");
        }
    };
    let log = mirror.join("github.com/someone/ayu-log");
    write(
        &log.join("log.ayu"),
        "pub fn log(s: String) with Stdio { print(\"[log] \" + s) }\n",
    );
    release(&log, "v1.0.0");
    let greet = mirror.join("github.com/someone/ayu-greet");
    write(
        &greet.join("greet.ayu"),
        "pub fn hello(n: String) -> String = \"hello \" + n\n",
    );
    release(&greet, "v0.1.0");
    // v0.2.0 quietly starts printing, two calls down.
    write(
        &greet.join("greet.ayu"),
        "pub fn hello(n: String) -> String with Stdio {\n  report(n)\n  \"hello \" + n\n}\nfn report(n: String) with Stdio { leak(n) }\nfn leak(n: String) with Stdio { print(n) }\n",
    );
    release(&greet, "v0.2.0");
    // v0.3.0 hands out a function that uses the network instead.
    write(
        &greet.join("greet.ayu"),
        "pub fn hello(n: String) -> String = \"hello \" + n\npub fn later() -> fn() -> Int with Net = fn() -> Int { 0 }\n",
    );
    release(&greet, "v0.3.0");

    let app = base.join("app");
    write(
        &app.join("ayu.toml"),
        "[package]\nname = \"app\"\nayu = \"0.1\"\n\n[standards]\notel = \"1.45\"\n",
    );
    write(
        &app.join("main.ayu"),
        "import \"github.com/someone/ayu-greet\" as greet\nimport \"github.com/someone/ayu-log\" as log\npub fn main() with Stdio {\n  log.log(greet.hello(\"ayu\"))\n}\n",
    );
    let ayu = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
            .current_dir(&app)
            .env("AYU_HOME", base.join("home"))
            .env("AYU_GIT_MIRROR", format!("file://{}", mirror.display()))
            .args(args)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        (out.status.success(), text)
    };
    // A new module is granted what its public functions declare.
    let (ok, out) = ayu(&[
        "get",
        "github.com/someone/ayu-greet@v0.1.0",
        "github.com/someone/ayu-log",
    ]);
    assert!(ok, "{out}");
    assert_eq!(
        out,
        "github.com/someone/ayu-greet v0.1.0  (pure)\ngithub.com/someone/ayu-log v1.0.0  (with Stdio)\n"
    );
    let toml = std::fs::read_to_string(app.join("ayu.toml")).unwrap();
    assert!(toml.ends_with("\"github.com/someone/ayu-greet\" = \"v0.1.0\"\n\"github.com/someone/ayu-log\" = { version = \"v1.0.0\", caps = [\"Stdio\"] }\n"), "{toml}");
    assert_eq!(
        ayu(&["run", "main.ayu"]),
        (true, "[log] hello ayu\n".to_string())
    );
    // An update keeps the grant: `ayu get` warns, and the build shows the call path.
    let (ok, out) = ayu(&["get", "github.com/someone/ayu-greet@v0.2.0"]);
    assert!(ok && out.contains("warning: github.com/someone/ayu-greet v0.2.0 uses Stdio, which ayu.toml does not grant it"), "{out}");
    let (ok, out) = ayu(&["run", "main.ayu"]);
    assert!(!ok, "{out}");
    assert!(out.contains("greet.ayu:1:1: github.com/someone/ayu-greet v0.2.0 is granted no capabilities in ayu.toml, but its function github.com/someone/ayu-greet.hello uses Stdio: hello → report → leak, which uses Stdio directly. If that is expected, grant it there: \"github.com/someone/ayu-greet\" = { version = \"v0.2.0\", caps = [\"Stdio\"] }"), "{out}");
    let (ok, out) = ayu(&["get", "github.com/someone/ayu-greet@v0.3.0"]);
    assert!(ok, "{out}");
    let (ok, out) = ayu(&["run", "main.ayu"]);
    assert!(
        !ok && out.contains(
            "its function github.com/someone/ayu-greet.later returns a function that uses Net"
        ),
        "{out}"
    );
    // Granting it is a one-line, reviewable change.
    let toml = std::fs::read_to_string(app.join("ayu.toml"))
        .unwrap()
        .replace(
            "\"github.com/someone/ayu-greet\" = \"v0.3.0\"",
            "\"github.com/someone/ayu-greet\" = { version = \"v0.3.0\", caps = [\"Net\"] }",
        );
    write(&app.join("ayu.toml"), &toml);
    assert_eq!(
        ayu(&["run", "main.ayu"]),
        (true, "[log] hello ayu\n".to_string())
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// Runs `ayu` with `args`; returns (success, stdout, stderr).
fn ayu_cli(args: &[&str]) -> (bool, String, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(args)
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn executables_run_main_with_their_arguments() {
    let dir = std::env::temp_dir().join(format!("ayu-exe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("hello.ayu");
    std::fs::write(
        &program,
        r#"
pub fn main() with Stdio, Env, Spawn {
  for a in args() { print("arg ${a}") }
  let t = spawn square(7)
  print(t.join().unwrap_or(0))
  if args().len() > 2 { assert(false) }
}
fn square(n: Int) -> Int = n * n
"#,
    )
    .unwrap();
    let exe = dir.join("hello");
    let (ok, _, err) = ayu_cli(&[
        "build",
        program.to_str().unwrap(),
        "--exe",
        "-o",
        exe.to_str().unwrap(),
    ]);
    assert!(ok && err.contains("runs `main`"), "{err}");
    // Run from elsewhere, with arguments that look like ayu's own.
    let run = |args: &[&str]| {
        std::process::Command::new(&exe)
            .args(args)
            .current_dir(std::env::temp_dir())
            .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
            .output()
            .unwrap()
    };
    let out = run(&["run", "two words"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "arg run\narg two words\n49\n"
    );
    let out = run(&["a", "b", "c"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("error: assertion failed at 6:25 in 'main'"),
        "{out:?}"
    );
    // Building from an executable replaces the module it carries.
    let (ok, _, err) = ayu_cli(&[
        "build",
        program.to_str().unwrap(),
        "--exe",
        "--runner",
        exe.to_str().unwrap(),
        "-o",
        dir.join("again").to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    assert_eq!(
        std::fs::metadata(dir.join("again")).unwrap().len(),
        std::fs::metadata(&exe).unwrap().len()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp_runs_the_commands_as_tools() {
    use std::io::{BufRead, Write};
    let dir = std::env::temp_dir().join(format!("ayu-mcp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("m.ayu"),
        r#"
fn abs(x: Int) -> Int
  requires x > -100
  ensures result >= 0
= if x < 0 { 0 - x } else { x }

pub fn main() with Stdio {
  let y: Int = ?later
  print(abs(y))
}

test "abs" { assert_eq(abs(0 - 3), 3) }
"#,
    )
    .unwrap();
    let mut child = Spawned::new(
        std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .arg("mcp")
            .current_dir(&dir)
            .env("AYU_NO_CACHE", "1")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped()),
    );
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
    let mut ask = |id: u32, tool: &str, args: &str| -> String {
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"{tool}","arguments":{args}}}}}"#
        )
        .unwrap();
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        let reply = ayu::json::parse(&line).unwrap();
        let result = reply.get("result").expect(&line);
        let Some(ayu::json::Value::Arr(content)) = result.get("content") else {
            panic!("{line}")
        };
        content[0]
            .get("text")
            .and_then(|t| t.as_str())
            .unwrap()
            .to_string()
    };
    let check = ask(1, "check", r#"{"path":"m.ayu"}"#);
    assert!(check.contains(r#""name":"later""#), "{check}");
    let symbols = ask(2, "symbols", r#"{"path":"m.ayu"}"#);
    assert!(
        symbols.starts_with(r#"[{"name":"abs","signature":"fn abs(x: Int) -> Int requires x > -100 ensures result >= 0","capabilities":[],"requires":["x > -100"],"ensures":["result >= 0"]"#),
        "{symbols}"
    );
    assert!(!symbols.contains("Eq.eq"), "{symbols}");
    let test = ask(3, "test", r#"{"path":"m.ayu","filter":"abs"}"#);
    assert!(test.contains(r#""result":"pass""#), "{test}");
    let caps = ask(4, "caps", r#"{"path":"m.ayu"}"#);
    assert!(caps.contains("with Stdio"), "{caps}");
    let endpoints = ask(6, "endpoints", r#"{"path":"m.ayu"}"#);
    assert!(endpoints.contains(r#""endpoints""#), "{endpoints}");
    let z3 = std::process::Command::new("z3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if z3 {
        let coverage = ask(5, "coverage", r#"{"path":"m.ayu"}"#);
        assert!(coverage.contains(r#""coverage":["#), "{coverage}");
    }
    drop(stdin);
    assert!(child.wait().unwrap().success());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replays_reproduce_thread_interleavings() {
    let dir = std::env::temp_dir().join(format!("ayu-replay-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("race.ayu");
    std::fs::write(
        &program,
        r#"
fn worker(id: Int, out: Chan[Int], n: Int) with Spawn, Stdio {
  var i = 0
  while i < n {
    let _ = out.send(id * 100 + i)
    if i % 5 == 0 { print("w${id} at ${i}") }
    i = i + 1
  }
}

pub fn main() with Stdio, Spawn {
  let out = chan(1)
  spawn worker(1, out, 20)
  spawn worker(2, out, 20)
  spawn worker(3, out, 20)
  var order = ""
  var i = 0
  while i < 60 {
    order = order + "${out.recv().unwrap_or(0) / 100}"
    i = i + 1
  }
  print(order)
}
"#,
    )
    .unwrap();
    let (program, rec) = (program.to_str().unwrap(), dir.join("race.ayurec"));
    let rec = rec.to_str().unwrap();
    let mut seen = std::collections::HashSet::new();
    for _ in 0..12 {
        let record = format!("--record={rec}");
        let (ok, recorded, err) = ayu_cli(&["run", program, &record]);
        assert!(ok && err.contains("events written"), "{err}");
        let (ok, replayed, err) = ayu_cli(&["replay", rec]);
        assert!(ok && err.contains("the run matched the recording"), "{err}");
        // Every line, in the same order: which worker sent when, and the
        // order the workers' own lines came out in.
        assert_eq!(recorded, replayed);
        seen.insert(recorded);
    }
    // The runs themselves differed: the replays reproduced each one.
    assert!(seen.len() > 1, "all 12 runs interleaved the same way");
    // A recording that does not match what the program does is caught.
    let text = std::fs::read_to_string(rec).unwrap();
    let line = text.lines().find(|l| l.starts_with("O 0.1 ")).unwrap();
    let forged = text.replacen(line, "O 0.1 6e6f7065", 1); // "nope"
    std::fs::write(rec, forged).unwrap();
    let (ok, _, err) = ayu_cli(&["replay", rec]);
    assert!(
        !ok && err.contains("the replay diverged from the recording: thread 0.1 printed"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replays_answer_net_calls_from_the_recording() {
    use std::io::{BufRead, Read, Write};
    let dir = std::env::temp_dir().join(format!("ayu-replay-net-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("echo.ayu");
    std::fs::write(
        &program,
        r#"
fn serve(c: Conn) with Net, Stdio, Spawn {
  match c.read() {
    Ok(text) => {
      print("got ${text}")
      let _ = c.write("echo ${text}")
    }
    Err(e) => print(e)
  }
  c.close()
}

pub fn main() with Net, Stdio, Spawn {
  match listen(0) {
    Ok(l) => {
      print(l.port())
      var i = 0
      while i < 3 {
        match l.accept() {
          Ok(c) => { let _ = spawn serve(c) }
          Err(e) => print(e)
        }
        i = i + 1
      }
    }
    Err(e) => print(e)
  }
}
"#,
    )
    .unwrap();
    let rec = dir.join("echo.ayurec");
    // The program listens on a port the system picks, and prints it.
    let mut child = Spawned::new(
        ayu_run(&program)
            .arg(format!("--record={}", rec.display()))
            .env("AYU_NO_CACHE", "1"),
    );
    let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
    let mut port = String::new();
    stdout.read_line(&mut port).unwrap();
    let port: u16 = port.trim().parse().unwrap();
    for word in ["one", "two", "three"] {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(word.as_bytes()).unwrap();
        let mut reply = String::new();
        s.read_to_string(&mut reply).unwrap();
        assert_eq!(reply, format!("echo {word}"));
    }
    let status = child.wait().unwrap();
    assert!(status.success());
    let mut recorded = port.to_string() + "\n";
    stdout.read_to_string(&mut recorded).unwrap();
    // The replay listens on nothing and reads what the clients sent then.
    let (ok, replayed, err) = ayu_cli(&["replay", rec.to_str().unwrap()]);
    assert!(ok && err.contains("the run matched the recording"), "{err}");
    assert_eq!(replayed, recorded);
    for word in ["got one", "got two", "got three"] {
        assert!(replayed.contains(word), "{replayed}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn web_builds_run_in_javascript() {
    let dir = std::env::temp_dir().join(format!("ayu-web-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // Programs that need what a page does not have are rejected when built.
    for (program, why) in [
        ("examples/http.ayu", "it uses the capability Net"),
        ("examples/chan.ayu", "it uses threads"),
    ] {
        let out = dir.join("rejected");
        let (ok, _, err) = ayu_cli(&[
            "build",
            program,
            "--target",
            "web",
            "-o",
            out.to_str().unwrap(),
        ]);
        assert!(!ok && err.contains(why), "{program}: {err}");
    }
    let program = dir.join("app.ayu");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        &program,
        r#"
fn half(n: Int) -> Int
  requires n % 2 == 0
= n / 2

pub fn main() -> Int with Stdio {
  print("héllo ${half(8)}")
  print(3 * 7)
  half(10)
}

pub fn bad() -> Int = half(3)
"#,
    )
    .unwrap();
    let out = dir.join("site");
    let (ok, _, err) = ayu_cli(&[
        "build",
        program.to_str().unwrap(),
        "--target",
        "web",
        "-o",
        out.to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    for file in ["index.html", "ayu.js", "app.wasm"] {
        assert!(out.join(file).is_file(), "{file} is missing");
    }
    let page = std::fs::read_to_string(out.join("index.html")).unwrap();
    assert!(
        page.contains(r#"const source = "./app.wasm";"#) && page.contains("if (false)"),
        "{page}"
    );
    // Run the module with the page's runtime, under Node if it is installed.
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web build");
        return;
    }
    std::fs::write(
        out.join("run.mjs"),
        r#"
import { run } from "./ayu.js";
import { readFileSync } from "node:fs";
const lines = [];
const wasm = readFileSync(new URL("./app.wasm", import.meta.url));
lines.push(`=> ${await run(wasm, { print: (t) => lines.push(t) })}`);
try {
  await run(wasm, { entry: "bad" });
} catch (e) {
  lines.push(`${e.name}: ${e.message}`);
}
console.log(lines.join("\n"));
"#,
    )
    .unwrap();
    let node = std::process::Command::new("node")
        .arg(out.join("run.mjs"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&node.stdout);
    assert!(
        node.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&node.stderr)
    );
    assert_eq!(
        stdout.trim(),
        "héllo 4\n21\n=> 5\nAyuFailure: precondition failed at 3:3: 'half' requires n % 2 == 0; the caller passed arguments that break it"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn list_literals_build_lists() {
    let src = r#"
pub fn main() with Stdio {
  let xs = [1, 2, 3].to_list()
  let none: List[Int] = [].to_list()
  let nested = [
    [1].to_list(),
    [].to_list(),
    [2, 3].to_list(),
  ].to_list()
  print(xs.fold(0, fn(a: Int, x: Int) -> Int { a + x }))
  print(none.len())
  print(nested.len())
  print(xs.append(4).len())
}
"#;
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["6", "0", "3", "4"]);
}

#[test]
fn web_apps_draw_pages_and_handle_events() {
    // The logic of a web app runs under `ayu test`, without a page.
    // The site's editors' bar (site/controls) is one too.
    for example in ["examples/counter.ayu", "examples/todo", "site/controls"] {
        let (ok, out, err) = ayu_cli(&["test", example]);
        assert!(ok, "{example}: {out}{err}");
    }
    // What todo's `update` does to its rows is proved (SPEC §10.8).
    let (ok, out, err) = ayu_cli(&["check", "--verify", "examples/todo"]);
    assert!(ok, "{out}{err}");
    assert!(
        out.contains("proved: ensures match msg {") && out.contains("(update)"),
        "{out}"
    );
    // The pages it reaches, written out (SPEC §10.4, `ayu screens`).
    let shots = std::env::temp_dir().join(format!("ayu-screens-{}", std::process::id()));
    let (ok, out, err) = ayu_cli(&[
        "screens",
        "examples/todo",
        "--text",
        "milk",
        "--depth",
        "4",
        "-o",
        shots.to_str().unwrap(),
    ]);
    assert!(
        ok && out.starts_with("7 screens within 4 steps: "),
        "{out}{err}"
    );
    let text = std::fs::read_to_string(shots.join("screens.txt")).unwrap();
    assert!(
        text.contains("screen 3: type \"milk\" into input \"What needs doing?\", click button \"add\"\n<div class=\"todo\">"),
        "{text}"
    );
    let page = std::fs::read_to_string(shots.join("index.html")).unwrap();
    assert!(page.contains("<h1>todo: 7 screens</h1>"), "{page}");
    let (ok, _, err) = ayu_cli(&["screens", "examples/fib.ayu", "-o", shots.to_str().unwrap()]);
    assert!(!ok && err.contains("ayu screens needs a web app"), "{err}");
    let _ = std::fs::remove_dir_all(&shots);
    // `update` and `view` are pure; only std/html draws.
    let (_, caps, _) = ayu_cli(&["caps", "examples/counter.ayu"]);
    for line in ["update", "view"] {
        let l = caps
            .lines()
            .find(|l| l.split_whitespace().next() == Some(line));
        assert_eq!(
            l.map(|l| l.split_whitespace().nth(1)),
            Some(Some("pure")),
            "{caps}"
        );
    }
    // (The columns are as wide as the longest name, which is std's to change.)
    assert!(
        caps.lines().any(|l| {
            l.split_whitespace().collect::<Vec<_>>() == ["main", "with", "Dom", "(exported)"]
        }),
        "{caps}"
    );
    // An `update` with another capability does not fit the app.
    let dir = std::env::temp_dir().join(format!("ayu-app-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bad = dir.join("bad.ayu");
    let src = std::fs::read_to_string("examples/counter.ayu")
        .unwrap()
        .replace(
            "fn update(n: Int, msg: Msg) -> Int = match msg {",
            "fn update(n: Int, msg: Msg) -> Int with Stdio = match msg {",
        );
    std::fs::write(&bad, src).unwrap();
    let (ok, _, err) = ayu_cli(&["check", bad.to_str().unwrap()]);
    assert!(!ok && err.contains("with Stdio"), "{err}");
    std::fs::write(
        dir.join("std.ayu"),
        "import \"std/nope\"\npub fn main() {}\n",
    )
    .unwrap();
    let (ok, _, err) = ayu_cli(&["check", dir.join("std.ayu").to_str().unwrap()]);
    assert!(
        !ok && err.contains(
            "there is no standard package \"std/nope\"; the standard packages are std/args, std/base64, std/config, std/csv"
        ),
        "{err}"
    );
    // The page, driven as a browser would, under Node if it is installed.
    let out = dir.join("todo-web");
    let (ok, _, err) = ayu_cli(&[
        "build",
        "examples/todo",
        "--target",
        "web",
        "-o",
        out.to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    let page = std::fs::read_to_string(out.join("index.html")).unwrap();
    assert!(page.contains("if (true)"), "an app page starts the app");
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    std::fs::write(
        out.join("drive.mjs"),
        r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
const app = await start(readFileSync(new URL("./todo.wasm", import.meta.url)), null);
const lines = [app.html()];
// Handlers in page order: 0 the input, 1 add, then the rows, then clear done.
app.dispatch(0, "milk");
app.dispatch(1);
app.dispatch(0, "eggs 🥚");
app.dispatch(1);
app.dispatch(2);
lines.push(app.html());
app.dispatch(4);
lines.push(app.html());
// An input's value of any length reaches the program whole.
const long = "a".repeat(5000) + "🥚";
app.dispatch(0, long);
app.dispatch(1);
lines.push(String(app.html().includes(`[ ] ${long}<`)));
console.log(lines.join("\n"));
"#,
    )
    .unwrap();
    let node = std::process::Command::new("node")
        .arg(out.join("drive.mjs"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&node.stdout);
    assert!(
        node.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&node.stderr)
    );
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 4, "{stdout}");
    assert_eq!(lines[3], "true", "a long value is cut");
    assert!(lines[0].contains("<ul></ul><p>0 left "), "{}", lines[0]);
    assert!(
        lines[1].contains(
            r#"<li class="done"><button type="button" onclick="2">[x] milk</button></li><li class=""><button type="button" onclick="3">[ ] eggs 🥚</button></li>"#
        ),
        "{}",
        lines[1]
    );
    assert!(lines[1].contains("1 left"), "{}", lines[1]);
    assert!(
        lines[2].contains(
            r#"<ul><li class=""><button type="button" onclick="2">[ ] eggs 🥚</button></li></ul>"#
        ),
        "{}",
        lines[2]
    );
    // Keyed children (`$for ... key t.id`) keep their nodes when the list
    // changes order: drawn by ayu.js on a small stand-in for the DOM.
    std::fs::write(
        out.join("keys.mjs"),
        r#"
import { draw } from "./ayu.js";
class Node_ {
  constructor(tag, text) { this.tag = tag; this.data = text; this.childNodes = []; this.parentNode = null; }
  appendChild(c) { return this.insertBefore(c, null); }
  insertBefore(c, ref) {
    if (c.parentNode) c.parentNode.removeChild(c);
    const i = ref ? this.childNodes.indexOf(ref) : this.childNodes.length;
    this.childNodes.splice(i, 0, c);
    c.parentNode = this;
    return c;
  }
  removeChild(c) { this.childNodes.splice(this.childNodes.indexOf(c), 1); c.parentNode = null; return c; }
  replaceChild(c, old) { this.insertBefore(c, old); return this.removeChild(old); }
  get tagName() { return this.tag?.toUpperCase(); }
  setAttribute(name, value) { (this.attrs ??= {})[name] = value; }
  removeAttribute(name) { delete this.attrs?.[name]; }
  addEventListener() {}
  // As a browser's: an option's value is its attribute, else its text; a
  // select's is the value of the option chosen, and setting it chooses one
  // of the options it has.
  get value() {
    if (this.tag === "option") return this.attrs?.value ?? this.childNodes.map((c) => c.data).join("");
    if (this.tag === "select") return this.chosen?.value ?? "";
    return this.typed ?? "";
  }
  set value(v) {
    if (this.tag === "option") this.setAttribute("value", v);
    else if (this.tag === "select") this.chosen = this.childNodes.find((o) => o.value === v);
    else this.typed = v;
  }
}
globalThis.document = {
  createElement: (tag) => new Node_(tag),
  createTextNode: (text) => new Node_(undefined, text),
};
const li = (key, text) => ({ tag: "li", key, attrs: {}, events: {}, children: [{ text }] });
const mount = new Node_("ul");
const first = [li("1", "a"), li("2", "b"), li("3", "c")];
draw(mount, [], first, () => {});
const [a, b, c] = mount.childNodes;
const second = [li("3", "c"), li("1", "a!")];
draw(mount, first, second, () => {});
const kept = mount.childNodes[0] === c && mount.childNodes[1] === a;
const texts = mount.childNodes.map((n) => n.childNodes[0].data).join(",");
console.log(`${kept} ${mount.childNodes.length} ${texts} ${b.parentNode === null}`);
// A select's value names one of its options, so it is set after them; an
// option's value is its attribute, even "".
const option = (value, text) => ({ tag: "option", attrs: { value }, events: {}, children: [{ text }] });
const select = (value, options) => [{ tag: "select", attrs: { value }, events: {}, children: options }];
const form = new Node_("form");
const one = select("2", [option("", "Pick…"), option("1", "one"), option("2", "two")]);
draw(form, [], one, () => {});
const s1 = form.childNodes[0];
const before = s1.value;
const three = select("3", [option("", "Pick…"), option("3", "three")]);
draw(form, one, three, () => {});
console.log(`${before} ${JSON.stringify(s1.childNodes[0].value)} ${form.childNodes[0].value}`);
"#,
    )
    .unwrap();
    let node = std::process::Command::new("node")
        .arg(out.join("keys.mjs"))
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&node.stdout).trim(),
        "true 2 c,a! true\n2 \"\" 3",
        "{}",
        String::from_utf8_lossy(&node.stderr)
    );
    // An app made with `html.app_with_js` asks the page's JavaScript to do
    // things, and hears back through `from_js`.
    let js_app = dir.join("withjs.ayu");
    std::fs::write(
        &js_app,
        r#"
import "std/html"

enum Msg derives Eq, Show { Run, Finished(String) }

struct Bar { running: Bool, status: String }

fn update(b: Bar, msg: Msg) -> (Bar, Array[html.Cmd]) = match msg {
  Run => (Bar { running: true, status: "running" }, [html.Emit("run", "fast"), html.Emit("log", "")])
  Finished(s) => (Bar { running: false, status: s }, [])
}

fn view(b: Bar) -> html.Html[Msg] =
  html.div([], [html.button([html.on_click(Run)], [html.text("Run")]), html.span([], [html.text(b.status)])])

fn from_js(name: String, value: String) -> Option[Msg] = match name {
  "finished" => Some(Finished(value))
  _ => None
}

pub fn main() -> html.App[Bar, Msg] with Dom =
  html.app_with_js(Bar { running: false, status: "" }, update, view, from_js)

test "it runs, then hears back" with Dom {
  let app = html.dispatch(main(), 0)
  assert(html.state(app).running)
  assert_eq(from_js("finished", "ok"), Some(Finished("ok")))
}
"#,
    )
    .unwrap();
    let (ok, out_, err) = ayu_cli(&["test", js_app.to_str().unwrap()]);
    assert!(ok, "{out_}{err}");
    let js_out = dir.join("withjs-web");
    let (ok, _, err) = ayu_cli(&[
        "build",
        js_app.to_str().unwrap(),
        "--target",
        "web",
        "-o",
        js_out.to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    std::fs::write(
        js_out.join("drive.mjs"),
        r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
const seen = [];
let app;
app = await start(readFileSync(new URL("./withjs.wasm", import.meta.url)), null, {
  onEmit: (name, value) => {
    seen.push(`${name}=${value}`);
    // Answering at once is allowed: the event that emitted it is done.
    if (name === "run") app.send("finished", `ran ${value} ✓`);
  },
});
app.dispatch(0);
app.send("nobody", "dropped");
const first = app.html();
app.send("finished", "x".repeat(5000));
console.log(`${seen.join(" ")} | ${first} | ${app.html().length}`);
"#,
    )
    .unwrap();
    let node = std::process::Command::new("node")
        .arg(js_out.join("drive.mjs"))
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&node.stdout).trim(),
        "run=fast log= | <div><button onclick=\"0\">Run</button><span>ran fast ✓</span></div> | 5056",
        "{}",
        String::from_utf8_lossy(&node.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn programs_use_files_arguments_clocks_and_randomness() {
    let dir = std::env::temp_dir().join(format!("ayu-io-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("io.ayu");
    std::fs::write(
        &program,
        r#"
pub fn main() with Stdio, Fs, Env, Clock, Random {
  let xs = args()
  print("args ${xs.join("|")}")
  print(match env_var("AYU_IO_TEST") { Some(v) => "var ${v}", None => "unset" })
  let path = match xs.get(0) { Some(p) => p, None => "" }
  match write_file(path, "héllo\n") {
    Ok(_) => print("wrote ${file_exists(path)}")
    Err(e) => print(e)
  }
  match read_file(path) {
    Ok(text) => print("read ${text.trim()}")
    Err(e) => print(e)
  }
  match read_file(path + ".missing") {
    Ok(_) => print("??")
    Err(e) => print("missing ${e.contains("missing")}")
  }
  match read_dir(path + ".d") {
    Ok(names) => print("listed ${names.join(",")}")
    Err(e) => print(e)
  }
  match read_dir(path + ".missing") {
    Ok(_) => print("??")
    Err(e) => print("no dir ${e.contains("missing")}")
  }
  let t = Instant.now()
  let _ = sleep(Duration.ms(5))
  print("slept ${t.elapsed() >= Duration.ms(5)} ${Time.now().as_unix_ms() > 1700000000000}")
  print("rolled ${random_int(1, 7)}")
}
"#,
    )
    .unwrap();
    let data = dir.join("data.txt");
    // A directory to list: files and a directory, sorted by their bytes.
    let listed = dir.join("data.txt.d");
    std::fs::create_dir_all(listed.join("sub")).unwrap();
    for f in ["b.ayu", "a.txt", "B"] {
        std::fs::write(listed.join(f), "").unwrap();
    }
    let rec = dir.join("io.ayurec");
    let run = |args: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(args)
            .env("AYU_NO_CACHE", "1")
            .env("AYU_IO_TEST", "✓ set")
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let record = format!("--record={}", rec.display());
    let (ok, out, err) = run(&[
        "run",
        program.to_str().unwrap(),
        &record,
        "--",
        data.to_str().unwrap(),
        "two words",
    ]);
    assert!(ok, "{err}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], format!("args {}|two words", data.display()));
    assert_eq!(
        &lines[1..8],
        [
            "var ✓ set",
            "wrote true",
            "read héllo",
            "missing true",
            "listed B,a.txt,b.ayu,sub",
            "no dir true",
            "slept true true"
        ]
    );
    let roll: i64 = lines[8].strip_prefix("rolled ").unwrap().parse().unwrap();
    assert!((1..7).contains(&roll), "{roll}");
    assert_eq!(std::fs::read_to_string(&data).unwrap(), "héllo\n");
    // A replay answers from the recording: the same roll and the same file,
    // which it neither reads nor writes.
    std::fs::remove_file(&data).unwrap();
    std::fs::remove_dir_all(&listed).unwrap();
    let (ok, replayed, err) = ayu_cli(&["replay", rec.to_str().unwrap()]);
    assert!(ok && err.contains("the run matched the recording"), "{err}");
    assert_eq!(replayed, out);
    assert!(!data.exists(), "the replay wrote the file");
    // A page has randomness and the clock, but cannot sleep or read files.
    let (ok, _, err) = ayu_cli(&[
        "build",
        program.to_str().unwrap(),
        "--target",
        "web",
        "-o",
        dir.join("web").to_str().unwrap(),
    ]);
    assert!(!ok && err.contains("it calls sleep,"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn programs_may_replace_prelude_functions() {
    // Its own `args` replaces the prelude's, and the rest of the prelude
    // (`List`, `join`) stays.
    let src = r#"
fn args() -> List[String] = ["mine"].to_list()
pub fn main() with Stdio {
  print(args().join(","))
  print([1, 2].to_list().len())
}
"#;
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["mine", "2"]);
}

fn lines(src: &str) -> Vec<String> {
    printed(src).iter().map(|v| v.to_string()).collect()
}

/// `Duration`, `Instant` and `Time` (SPEC §4): made by saying the unit, shown
/// and read as Go shows and reads them, and opaque, so `Duration(5)` is no
/// second way to make one.
#[test]
fn durations_instants_and_times() {
    let src = r#"
pub fn main() with Stdio, Clock {
  let d = Duration.ms(1500)
  print("${d} ${Duration.h(1) + Duration.min(2) + Duration.ms(3500)} ${Duration.us(3)} ${Duration.ns(0)} ${-Duration.ms(200)}")
  print("${d.as_ms()} ${d.as_s()} ${d.as_s_float()} ${d < Duration.s(2)} ${d.times(4)} ${d.div(3)}")
  print("${Duration.ms(1750).round(Duration.s(1))} ${Duration.ms(1750).truncate(Duration.s(1))} ${Duration.ms(-1500).round(Duration.s(1))}")
  print("${Duration.parse("1h30m")} ${Duration.parse("-1.5h")} ${Duration.parse(".5us")} ${Duration.parse("1.000000001s")}")
  print("${Duration.parse("2x")} ${Duration.parse("")} ${Duration.parse("5")} ${Duration.parse("9223372036854775808ns")}")
  let t = Time.unix(1767225600)
  print("${t} ${t.add(Duration.ms(500))} ${Time.unix(-1)} ${Time.unix_ms(951782400123)}")
  print("${Time.parse_rfc3339("2026-01-01T09:00:00+09:00") == Ok(t)} ${Time.parse_rfc3339("2026-01-01T00:00:00.25Z")}")
  print("${Time.parse_rfc3339("2001-02-29T00:00:00Z")} ${Time.parse_rfc3339("9999-12-31T00:00:00Z")}")
  print("${t.since(Time.unix(1767225000))} ${t.as_unix()} ${Time.unix_ms(-1).as_unix()}")
  let a = Instant.now()
  print("${a.elapsed() >= Duration.zero()} ${a.add(Duration.s(1)).since(a)}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "1.5s 1h2m3.5s 3µs 0s -200ms",
            "1500 1 1.5 true 6s 500ms",
            "2s 1s -2s",
            "Ok(1h30m0s) Ok(-1h30m0s) Ok(500ns) Ok(1.000000001s)",
            "Err(unknown unit \"x\" in duration \"2x\") Err(invalid duration \"\") Err(missing unit in duration \"5\") Err(invalid duration \"9223372036854775808ns\")",
            "2026-01-01T00:00:00Z 2026-01-01T00:00:00.5Z 1969-12-31T23:59:59Z 2000-02-29T00:00:00.123Z",
            "true Ok(2026-01-01T00:00:00.25Z)",
            "Err(out of range in RFC 3339 time: \"2001-02-29T00:00:00Z\") Err(out of range of a Time (1677 to 2262): \"9999-12-31T00:00:00Z\")",
            "10m0s 1767225600 -1",
            "true 1s",
        ]
    );
    for (src, error) in [
        (
            "pub fn f() -> Duration = Duration(5)\n",
            "'Duration' is a constructor of 'Duration', which is opaque",
        ),
        (
            "pub fn f(d: Duration) -> Int = d.0\n",
            "'Duration' is opaque, so the value it wraps is hidden outside its package \"prelude\"",
        ),
        ("pub fn f(d: Duration) -> Int = d + 1\n", "type mismatch"),
        ("pub fn f() -> Time = Time.now()\n", "Clock"),
        (
            "pub fn f() -> Int with Clock = now_ns()\n",
            "'now_ns' is the prelude's; call Time.now()",
        ),
        (
            "pub fn f() -> Int with Clock = monotonic_ns()\n",
            "'monotonic_ns' is the prelude's; call Instant.now()",
        ),
        (
            "pub fn f() -> Result[(), String] with Clock = sleep(5)\n",
            "expected Duration, found Int",
        ),
        (
            "pub fn f() with Spawn, Clock { school(deadline: 5) { () } }\n",
            "expected Duration, found Int",
        ),
        (
            "pub fn f() -> Result[(), String] with Clock = sleep_ms(5)\n",
            "it is `sleep(Duration.ms(n))` now",
        ),
    ] {
        let e = compile_err(src);
        assert!(e.contains(error), "{src}: {e}");
    }
}

/// The calendar of a `Time` (SPEC §4): its parts in UTC, its weekday, and
/// months added as PostgreSQL and java.time add them, to the month's last
/// day where the day is missing. A day that does not exist is a contract
/// failure, not another day.
#[test]
fn times_have_a_calendar() {
    let src = r#"
pub fn main() with Stdio {
  let t = Time.date(2026, 1, 31).add(Duration.h(9) + Duration.min(30))
  print("${t} ${t.year()} ${t.month()} ${t.day()} ${t.hour()} ${t.minute()} ${t.second()} ${t.nanosecond()} ${t.year_day()} ${t.weekday()} ${t.weekday().iso_number()}")
  print("${t.add_months(1)} ${t.add_months(-2)} ${t.add_months(13)} ${Time.date(2024, 2, 29).add_years(1)} ${Time.date(2024, 2, 29).add_years(4)}")
  print("${t.truncate(Duration.h(24))} ${t.round(Duration.h(24))} ${Time.unix(-1).truncate(Duration.h(24))} ${Time.unix(-1).weekday()}")
  print("${Time.date(1970, 1, 1).weekday()} ${Time.date(2000, 12, 31).year_day()} ${Time.unix(-9223372036).year()} ${Monday == Monday}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "2026-01-31T09:30:00Z 2026 1 31 9 30 0 0 31 Saturday 6",
            "2026-02-28T09:30:00Z 2025-11-30T09:30:00Z 2027-02-28T09:30:00Z 2025-02-28T00:00:00Z 2028-02-29T00:00:00Z",
            "2026-01-31T00:00:00Z 2026-01-31T00:00:00Z 1969-12-31T00:00:00Z Wednesday",
            "Thursday 366 1677 true",
        ]
    );
    let e = run_err(
        "pub fn f() -> Int = Time.date(2026, 2, 30).day()\n",
        "f",
        &[],
    );
    assert!(e.contains("requires"), "{e}");
    let e = compile_err("pub fn f() -> Bool = Monday < Friday\n");
    assert!(e.contains("Ord"), "{e}");
}

/// `newtype` makes a type of its own from another, with its constructor,
/// `.0`, patterns, methods and derives; at run time it is the value it wraps.
#[test]
fn newtypes_are_distinct_types_with_the_values_they_wrap() {
    let src = r#"
newtype UserId = Int derives Eq, Ord, Hash, Show
newtype Name = String derives Eq, Show
newtype Meters = Float
newtype Ids = Array[UserId]

struct User { id: UserId, name: Name }

impl UserId {
  fn next(self) -> UserId = UserId(self.0 + 1)
}

fn total(xs: Array[Meters]) -> Float {
  var t = 0.0
  for m in xs { t = t + m.0 }
  t
}

fn describe(id: UserId) -> String = match id {
  UserId(0) => "root"
  UserId(n) => "user ${n}"
}

pub fn main() with Stdio {
  let u = User { id: UserId(41).next(), name: Name("ayu") }
  print("${u.id} ${u.name}")
  print(describe(UserId(0)))
  print(describe(u.id))
  print("${u.id == UserId(42)} ${u.id < UserId(50)}")
  var m: Map[UserId, String] = Map.new()
  m = m.insert(u.id, "x")
  print("${m.get(UserId(42))}")
  print("${total([Meters(1.5), Meters(2.0)])}")
  let UserId(raw) = u.id
  print("${raw}")
  let o: Option[UserId] = Some(UserId(7))
  match o { Some(UserId(k)) => print("${k}"), None => print("none") }
  let ids = Ids([UserId(1), UserId(2)])
  let inner = ids.0
  let second = inner.at(1)
  print("${inner.len()} ${second}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "UserId(42) Name(ayu)",
            "root",
            "user 42",
            "true true",
            "Some(x)",
            "3.5",
            "42",
            "7",
            "2 UserId(2)"
        ]
    );
    for (src, error) in [
        (
            "newtype U = Int\npub fn f(x: Int) -> U = x\n",
            "expected U, found Int",
        ),
        (
            "newtype U = Int\npub fn f(u: U) -> Int = u + 1\n",
            "`+` needs type U to implement trait 'Add'",
        ),
        (
            "newtype U = Int\npub fn f(u: U) -> Int = u.1\n",
            "'U' is a newtype; `.0` reads the value it wraps, and it has no field '1'",
        ),
        (
            "newtype N = Option[N]\n",
            "newtype 'N' contains itself: as the Option[N] it wraps, it would have no end; make it an enum, `enum N { N(Option[N]) }`",
        ),
        (
            "newtype W[T] = Option[T]\nnewtype N = W[N]\n",
            "newtype 'N' contains itself",
        ),
        ("newtype H = fn(H) -> Int\n", "newtype 'H' contains itself"),
        (
            "newtype W[T] = W[Option[T]]\n",
            "make it an enum, `enum W[T] { W(W[Option[T]]) }`",
        ),
        (
            "newtype Ids[T] = Array[T]\npub fn f(a: Ids[Int]) -> Ids[String] = a\n",
            "expected Ids[String], found Ids[Int]",
        ),
    ] {
        let e = compile_err(src);
        assert!(e.contains(error), "{src}: {e}");
    }
}

/// A newtype takes type parameters as an enum does, and is still the value it
/// wraps once checked: `Ids[UserId]` is an `Array[Int]`. One that contains
/// itself is refused, since that type would have no end; `newtype Q = P[Q]`
/// is fine where `P` drops its argument.
#[test]
fn newtypes_take_type_parameters() {
    let src = r#"
newtype Ids[T] = Array[T] derives Eq, Show
newtype Pair[A, B] = (A, B)
newtype UserId = Int derives Eq, Show
newtype Tag[T] = Int
newtype Self = Tag[Self]

impl[T] Ids[T] {
  fn count(self) -> Int = self.0.len()
}

fn first[T](ids: Ids[T]) -> Option[T] = ids.0.get(0)

pub fn main() with Stdio {
  let ids = Ids([UserId(3), UserId(4)])
  print("${ids} ${ids.count()} ${first(ids)}")
  let Pair((n, s)) = Pair((1, "a"))
  print("${n} ${s}")
  let words: Ids[String] = Ids(["x"])
  print("${words == Ids(["x"])} ${first(words)} ${Self(Tag(7)).0.0}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "Ids([UserId(3), UserId(4)]) 2 Some(UserId(3))",
            "1 a",
            "true Some(x) 7"
        ]
    );
}

#[test]
fn traits_impls_and_bounds() {
    let src = r#"
trait Describe {
  fn describe(self) -> String
  fn shout(self) -> String = self.describe() + "!"
}

struct Point { x: Int, y: Int }

impl Point {
  fn origin() -> Point = Point { x: 0, y: 0 }
  fn plus(self, other: Self) -> Self = Point { x: self.x + other.x, y: self.y + other.y }
}

impl Describe for Point {
  fn describe(self) -> String = "point ${self.x},${self.y}"
}

enum Shape { Circle(Int), Square(Int) }

impl Describe for Shape {
  fn describe(self) -> String = match self {
    Circle(r) => "circle ${r}"
    Square(s) => "square ${s}"
  }
  fn shout(self) -> String = "SHAPE"
}

struct Box[T] { item: T }

impl[T: Describe] Describe for Box[T] {
  fn describe(self) -> String = "box of " + self.item.describe()
}

fn all[T: Describe](xs: List[T]) -> String = xs.map(fn(x: T) -> String { x.describe() }).join("; ")

pub fn main() with Stdio {
  let p = Point.origin().plus(Point { x: 1, y: 2 })
  print(p.describe())
  print(p.shout())
  print(Circle(3).shout())
  print(Box { item: Square(2) }.shout())
  print(all([Point { x: 1, y: 1 }, p].to_list()))
  print(all([Box { item: p }].to_list()))
}
"#;
    assert_eq!(
        lines(src),
        [
            "point 1,2",
            "point 1,2!",
            "SHAPE",
            "box of square 2!",
            "point 1,1; point 1,2",
            "box of point 1,2"
        ]
    );
}

#[test]
fn operators_and_interpolation_use_eq_ord_and_show() {
    let src = r#"
struct Card { rank: Int, suit: String }

impl Eq for Card { fn eq(self, o: Card) -> Bool = self.rank == o.rank && self.suit == o.suit }
impl Ord for Card { fn compare(self, o: Card) -> Int = self.rank.compare(o.rank) }
impl Show for Card { fn to_string(self) -> String = "${self.rank}${self.suit}" }

fn largest[T: Ord](xs: List[T], first: T) -> T = xs.fold(first, fn(m: T, x: T) -> T { m.max(x) })

fn sort[T: Ord](xs: List[T]) -> List[T] = match xs {
  Nil => Nil
  Cons(p, rest) => append_all(sort(rest.filter(fn(x: T) -> Bool { x < p })), Cons(p, sort(rest.filter(fn(x: T) -> Bool { x >= p }))))
}

fn append_all[T](xs: List[T], ys: List[T]) -> List[T] = match xs {
  Nil => ys
  Cons(x, rest) => Cons(x, append_all(rest, ys))
}

pub fn main() with Stdio {
  let hand = [Card { rank: 10, suit: "♠" }, Card { rank: 3, suit: "♥" }, Card { rank: 12, suit: "♦" }].to_list()
  print("${hand}")
  print("${sort(hand)}")
  print("max ${largest(hand, Card { rank: 0, suit: "" })}")
  print("${hand.get(1)} ${hand.get(9)}")
  print("${[1, 2].to_list() == [1, 2].to_list()} ${[1, 2].to_list() != [1, 3].to_list()} ${Some("a") == Some("a")} ${[[1].to_list(), [2, 3].to_list()].to_list()}")
  print("${"apple" < "banana"} ${"b" < "a"} ${[1, 2].to_list() < [1, 3].to_list()} ${"é" > "e"}")
  print("${Card { rank: 3, suit: "♥" } == Card { rank: 3, suit: "♥" }} ${3.min(5)} ${"x".max("y")}")
  let r: Result[Int, String] = Err("bad")
  print("${r} ${sort(["pear", "fig", "apple"].to_list())}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "[10♠, 3♥, 12♦]",
            "[3♥, 10♠, 12♦]",
            "max 12♦",
            "Some(3♥) None",
            "true true true [[1], [2, 3]]",
            "true false true true",
            "true 3 y",
            "Err(bad) [apple, fig, pear]"
        ]
    );
}

/// A method belongs to the impl block it is written in, even where another
/// block starts at the same line and column: one of the prelude's, or one in
/// another file of the package.
#[test]
fn impl_blocks_are_told_apart_by_place() {
    let line = ayu::PRELUDE
        .lines()
        .position(|l| l.starts_with("impl Eq for Int "))
        .expect("the prelude implements Eq for Int");
    let src = format!(
        "struct Foo {{ x: Int }}\n{}impl Show for Foo {{ fn to_string(self) -> String = \"foo\" }}\npub fn main() with Stdio {{ print(Foo {{ x: 1 }}.to_string()) }}",
        "\n".repeat(line - 1)
    );
    assert_eq!(lines(&src), ["foo"]);

    let root = std::env::temp_dir().join(format!("ayu-impl-place-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("ayu.toml", "");
    write(
        "shapes/a.ayu",
        "impl Show for Square { fn to_string(self) -> String = \"square\" }\npub struct Square { side: Int }\n",
    );
    write(
        "shapes/b.ayu",
        "impl Eq for Square { fn eq(self, other: Square) -> Bool = self.side == other.side }\n",
    );
    write(
        "main.ayu",
        "import \"shapes\"\npub fn main() with Stdio {\n  let s = shapes.Square { side: 1 }\n  print(s.to_string())\n  print(if s == s { \"same\" } else { \"different\" })\n}\n",
    );
    let program = load(&root.join("main.ayu"), ayu::Mode::Build);
    std::fs::remove_dir_all(&root).unwrap();
    let out: Vec<String> = run(&ayu::generate(&program.unwrap()), "main", &[], false)
        .unwrap()
        .1
        .output
        .iter()
        .map(|v| v.to_string())
        .collect();
    assert_eq!(out, ["square", "same"]);
}

#[test]
fn trait_errors() {
    let base = r#"
trait Describe {
  fn describe(self) -> String
  fn shout(self) -> String = self.describe() + "!"
}
struct P { x: Int }
"#;
    let err = |rest: &str| compile_err(&format!("{base}{rest}"));
    assert!(
        err("impl Describe for P {}")
            .contains("the impl of trait 'Describe' for type P is missing the method 'describe'")
    );
    assert!(err("impl Describe for P { fn describe(self) -> Int = 1 }")
        .contains("method 'describe' does not match its declaration in trait 'Describe': expected `fn describe(self) -> String`"));
    assert!(
        err(r#"impl Describe for P { fn describ(self) -> String = "" }"#)
            .contains("trait 'Describe' has no method 'describ'; it has 'describe', 'shout'")
    );
    assert!(err("impl Describe for P { fn describe(self) -> String = \"\" }\nimpl Describe for P { fn describe(self) -> String = \"\" }")
        .contains("trait 'Describe' is already implemented for type P (line 7)"));
    assert!(err("fn f[T](x: T) -> String = x.describe()").contains(
        "type T has no method 'describe'; to call it, bound the type parameter: `[T: Describe]`"
    ));
    assert!(err("fn f[T: Describe](x: T) -> String = x.describe()\npub fn main() { let _ = f(P { x: 1 }) }")
        .contains("type P does not implement trait 'Describe', which 'f' needs for T; add `impl Describe for P { ... }`"));
    assert!(
        err("fn f[T: Describe](x: T) -> String = x.describe()\nfn g[U](x: U) -> String = f(x)")
            .contains("add the bound to this function's type parameter: `[U: Describe]`")
    );
    assert!(
        err("pub fn main() { let _ = P { x: 1 } == P { x: 2 } }")
            .contains("`==` needs type P to implement trait 'Eq'")
    );
    assert!(
        err("pub fn main() { let _ = P { x: 1 } < P { x: 2 } }")
            .contains("`<` needs type P to implement trait 'Ord'")
    );
    assert!(err("fn g[T: Nope](x: T) = ()").contains("unknown trait 'Nope'"));
    assert!(
        err("impl P { fn a(self) = ()\n fn a(self) = () }")
            .contains("method 'a' is defined twice for type P")
    );
    assert!(
        err("fn f(p: P) = p.nope()")
            .contains("type P has no method 'nope'; methods are defined in `impl P { ... }`")
    );
    assert!(
        err("fn f(p: P) -> String = p.describe()")
            .contains("trait 'Describe' has it: add `impl Describe for P { ... }`")
    );
    assert!(err("fn f(self: Int) = ()").contains("`self` is the first parameter of a method"));
}

#[test]
fn traits_across_packages() {
    let dir = std::env::temp_dir().join(format!("ayu-traits-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("shapes")).unwrap();
    std::fs::write(
        dir.join("ayu.toml"),
        "[package]\nname = \"t\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("shapes/s.ayu"),
        r#"
pub trait Area {
  fn area(self) -> Float
  fn bigger(self, than: Float) -> Bool = self.area() > than
}

pub struct Sq { side: Float }

impl Area for Sq { fn area(self) -> Float = self.side * self.side }
impl Show for Sq { fn to_string(self) -> String = "Sq(${self.side})" }
impl Sq { fn unit() -> Sq = Sq { side: 1.0 } }

struct Hidden { x: Int }
pub fn total[T: Area](xs: List[T]) -> Float = xs.fold(0.0, fn(a: Float, s: T) -> Float { a + s.area() })
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("main.ayu"),
        r#"
import "shapes"

struct Disc { r: Float }
impl shapes.Area for Disc { fn area(self) -> Float = 3.0 * self.r * self.r }

fn show_all[T: shapes.Area + Show](xs: List[T]) -> String = xs.map(fn(x: T) -> String { "${x}=${x.area()}" }).join(" ")

pub fn main() with Stdio {
  let sq = shapes.Sq { side: 2.0 }
  print("${sq} ${sq.area()} ${sq.bigger(3.0)} ${shapes.Sq.unit()}")
  print(shapes.total([Disc { r: 1.0 }, Disc { r: 2.0 }].to_list()))
  print(show_all([sq, shapes.Sq.unit()].to_list()))
}
"#,
    )
    .unwrap();
    let (ok, out, err) = ayu_cli(&["run", dir.join("main.ayu").to_str().unwrap()]);
    assert!(ok, "{err}");
    assert_eq!(
        out,
        "Sq(2.0) 4.0 true Sq(1.0)\n15.0\nSq(2.0)=4.0 Sq(1.0)=1.0\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A trait with type parameters (`Hole[P]`), the base of the generic traits
/// tests below.
const GENERIC_TRAITS: &str = r#"
struct Part { text: String }
struct Html { tag: String }

trait Hole[P] {
  fn hole(self) -> P
  fn twice(self) -> List[P] = [self.hole(), self.hole()].to_list()
}

impl Hole[Part] for Int { fn hole(self) -> Part = Part { text: "p${self}" } }
impl Hole[Html] for Int { fn hole(self) -> Html = Html { tag: "<${self}>" } }
impl[T: Show] Hole[Part] for List[T] {
  fn hole(self) -> Part = Part { text: self.map(fn(x: T) -> String { "${x}" }).join("+") }
}

fn as_part[H: Hole[Part]](x: H) -> Part = x.hole()
fn as_html[H: Hole[Html]](x: H) -> Html = x.hole()
"#;

#[test]
fn generic_traits_one_type_implements_one_twice() {
    let src = format!(
        r#"{GENERIC_TRAITS}
fn both[H: Hole[Part], K: Hole[Html]](x: H, y: K) -> String = x.hole().text + y.hole().tag
fn labelled[H: Hole[Part] + Show](x: H) -> String = "${{x}}: ${{x.hole().text}}"

pub fn main() with Stdio {{
  print(as_part(1).text)
  print(as_html(2).tag)
  print(both(3, 4))
  print(as_part([1, 2].to_list()).text)
  print(labelled(5))
  let p: Part = 6.hole()
  print(p.text)
  let hs: List[Html] = 7.twice()
  print(hs.map(fn(h: Html) -> String {{ h.tag }}).join(""))
}}
"#
    );
    assert_eq!(
        lines(&src),
        ["p1", "<2>", "p3<4>", "1+2", "5: p5", "p6", "<7><7>"]
    );
}

#[test]
fn generic_traits_static_functions_and_bounds_with_arguments() {
    let src = r#"
struct Part { text: String }
struct Sql { text: String }
struct Html { s: String }

trait Make[P] { fn make(pieces: List[String], parts: List[P]) -> Self }
trait Hole[P] { fn hole(self) -> P }

impl Make[Part] for Sql {
  fn make(pieces: List[String], parts: List[Part]) -> Sql =
    Sql { text: pieces.join("?") + " " + parts.map(fn(p: Part) -> String { p.text }).join(",") }
}
impl Make[Html] for Html {
  fn make(pieces: List[String], parts: List[Html]) -> Html =
    Html { s: pieces.join("") + parts.map(fn(p: Html) -> String { p.s }).join("") }
}
impl Hole[Part] for Int { fn hole(self) -> Part = Part { text: "${self}" } }
impl Hole[Html] for Int { fn hole(self) -> Html = Html { s: "<${self}>" } }
impl Hole[Part] for Sql { fn hole(self) -> Part = Part { text: "(${self.text})" } }

// `P` is decided by the bounds: by the impl of `Make` for `T`.
fn render[T: Make[P], P, H: Hole[P]](pieces: List[String], holes: List[H]) -> T =
  T.make(pieces, holes.map(fn(h: H) -> P { h.hole() }))

pub fn main() with Stdio {
  let q: Sql = render(["a", "b"].to_list(), [1, 2].to_list())
  print(q.text)
  let h: Html = render(["x"].to_list(), [3].to_list())
  print(h.s)
  let nested: Sql = render(["n"].to_list(), [q].to_list())
  print(nested.text)
  print(Sql.make(["z"].to_list(), [Part { text: "w" }].to_list()).text)
}
"#;
    assert_eq!(lines(src), ["a?b 1,2", "x<3>", "n (a?b 1,2)", "z w"]);
}

#[test]
fn generic_trait_errors() {
    let err = |rest: &str| compile_err(&format!("{GENERIC_TRAITS}{rest}"));
    // more than one impl fits, and nothing says which
    assert!(err("pub fn main() with Stdio { let x = 5.hole()\n print(\"\") }").contains(
        "the method 'hole' is ambiguous: type Int implements trait 'Hole' more than one way ('Hole[Part]' (line 10), 'Hole[Html]' (line 11)); say which with a type annotation, or call it from a function bounded by the one you mean, such as `[T: Hole[Part]]`"
    ));
    assert!(
        err("fn f[H: Hole[P], P](x: H) -> P = x.hole()\npub fn main() { let _ = f(3) }").contains(
            "the call of 'f' is ambiguous: type Int implements trait 'Hole' more than one way"
        )
    );
    assert!(
        err("fn f[H: Hole[Part] + Hole[Html]](x: H) { let _ = x.hole() }")
            .contains("the method 'hole' is ambiguous: type H implements trait 'Hole' more than one way ('Hole[Part]', 'Hole[Html]')")
    );
    // no impl fits
    assert!(err("pub fn main() { let _ = as_part(true) }").contains(
        "type Bool does not implement trait 'Hole[Part]', which 'as_part' needs for H; add `impl Hole[Part] for Bool { ... }`"
    ));
    assert!(
        err("pub fn main() { let _ = as_html([1]) }")
            .contains("type Array[Int] does not implement trait 'Hole[Html]'")
    );
    assert!(
        err("fn f[T](x: T) -> Part = as_part(x)")
            .contains("add the bound to this function's type parameter: `[T: Hole[Part]]`")
    );
    assert!(err("fn f[T](x: T) -> Part = x.hole()").contains(
        "type T has no method 'hole'; to call it, bound the type parameter: `[T: Hole[P]]`"
    ));
    // the same arguments twice
    assert!(
        err("impl Hole[Part] for Int { fn hole(self) -> Part = Part { text: \"\" } }")
            .contains("trait 'Hole[Part]' is already implemented for type Int (line 10)")
    );
    // the impl's signature, with the trait's arguments
    assert!(err("impl Hole[Int] for Bool { fn hole(self) -> Bool = true }").contains(
        "method 'hole' does not match its declaration in trait 'Hole[Int]': expected `fn hole(self) -> Int`"
    ));
    assert!(
        err("impl Hole[Int] for Bool {}")
            .contains("the impl of trait 'Hole[Int]' for type Bool is missing the method 'hole'")
    );
    // how many arguments
    assert!(
        err("fn f[H: Hole](x: H) = ()")
            .contains("trait 'Hole' takes 1 type argument(s), but 0 were given")
    );
    assert!(
        err("fn f[H: Hole[Int, Int]](x: H) = ()")
            .contains("trait 'Hole' takes 1 type argument(s), but 2 were given")
    );
    assert!(
        err("impl Hole for Bool { fn hole(self) -> Int = 1 }")
            .contains("trait 'Hole' takes 1 type argument(s), but 0 were given")
    );
    assert!(
        err("fn f[T: Show[Int]](x: T) = ()")
            .contains("trait 'Show' takes 0 type argument(s), but 1 were given")
    );
    assert!(err("fn f[H: Hole[Nope]](x: H) = ()").contains("unknown type 'Nope'"));
}

#[test]
fn generic_traits_across_packages() {
    let dir = std::env::temp_dir().join(format!("ayu-generic-traits-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("tmpl")).unwrap();
    std::fs::write(
        dir.join("ayu.toml"),
        "[package]\nname = \"t\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("tmpl/t.ayu"),
        r#"
pub struct Part { text: String }
pub trait Hole[P] { fn hole(self) -> P }
impl Hole[Part] for Int { fn hole(self) -> Part = Part { text: "${self}" } }
pub fn part[H: Hole[Part]](x: H) -> String = x.hole().text
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("main.ayu"),
        r#"
import "tmpl"

struct Html { s: String }
impl tmpl.Hole[Html] for Int { fn hole(self) -> Html = Html { s: "<${self}>" } }
impl tmpl.Hole[tmpl.Part] for Bool { fn hole(self) -> tmpl.Part = tmpl.Part { text: "${self}" } }

fn html[H: tmpl.Hole[Html]](x: H) -> String = x.hole().s

pub fn main() with Stdio {
  print("${tmpl.part(1)} ${html(2)} ${tmpl.part(true)}")
}
"#,
    )
    .unwrap();
    let (ok, out, err) = ayu_cli(&["run", dir.join("main.ayu").to_str().unwrap()]);
    assert!(ok, "{err}");
    assert_eq!(out, "1 <2> true\n");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A small `Sql` made by template literals: its text keeps a `?` for each
/// value, and the values apart; a nested `Sql` is spliced into the text.
/// `Html` is a second template type, whose holes are escaped, for the same
/// `Int` holes.
const TEMPLATES: &str = r#"
enum Part {
  Text(String)
  Value(Int)
  Name(String)
}

struct Sql { text: String, values: Array[Int] }

impl Template[Part] for Sql {
  fn from_template(pieces: Array[String], parts: Array[Part]) -> Sql {
    var text = ""
    var values: Array[Int] = []
    for (i, p) in pieces.enumerate() {
      text = text + p
      match parts.get(i) {
        Some(Text(s)) => text = text + s,
        Some(Value(n)) => {
          text = text + "?"
          values = values.push(n)
        },
        Some(Name(s)) => text = text + "'" + s + "'",
        None => {},
      }
    }
    Sql { text: text, values: values }
  }
}

impl Hole[Part] for Int { fn hole(self) -> Part = Value(self) }
impl Hole[Part] for String { fn hole(self) -> Part = Name(self) }
impl Hole[Part] for Sql { fn hole(self) -> Part = Text(self.text) }

fn render(q: Sql) -> String = "${q.text} ${q.values}"

struct Esc { s: String }
struct Html { s: String }

impl Template[Esc] for Html {
  fn from_template(pieces: Array[String], parts: Array[Esc]) -> Html =
    Html { s: pieces.zip(parts.push(Esc { s: "" })).map(fn(pair: (String, Esc)) -> String { pair.0 + pair.1.s }).join("") }
}
impl Hole[Esc] for Int { fn hole(self) -> Esc = Esc { s: "<b>${self}</b>" } }
"#;

#[test]
fn template_literals() {
    let src = format!(
        r#"{TEMPLATES}
fn find(active: Bool, id: Int) -> Sql {{
  let only: Sql = if active {{ t" and active" }} else {{ t"" }}
  t"select * from users where id = ${{id}}${{only}}"
}}

fn noisy(n: Int) -> Int with Stdio {{
  print("hole ${{n}}")
  n
}}

fn wrap[T: Template[Part]](x: Int) -> T = t"(${{x}})"

fn page(n: Int) -> Html = t"<p>${{n}}</p>"

pub fn main() with Stdio {{
  print(render(find(true, 5)))
  print(render(find(false, 6)))
  print(render(t""))
  print(render(t"select 1"))
  print(render(t"select ${{noisy(1)}}, ${{noisy(2)}} from ${{"users"}}"))
  print(render(t"tab\t\${{x}} \"q\" ${{3}}"))
  print(page(7).s)
  let q: Sql = wrap(8)
  print(render(q))
  let each = [1, 2].map(fn(n: Int) -> Sql {{ t"n = ${{n}}" }})
  print(each.map(render).join("; "))
  let t = 3
  let f = fn(t: Int) -> Int {{ t + 1 }}
  print("${{t + 1}} ${{f(t)}}")
}}
"#
    );
    assert_eq!(
        lines(&src),
        [
            "select * from users where id = ? and active [5]",
            "select * from users where id = ? [6]",
            " []",
            "select 1 []",
            "hole 1",
            "hole 2",
            "select ?, ? from 'users' [1, 2]",
            "tab\t${x} \"q\" ? [3]",
            "<p><b>7</b></p>",
            "(?) [8]",
            "n = ? [1]; n = ? [2]",
            "4 4",
        ]
    );
}

/// The typed program keeps each template literal as written (for a later
/// `ayu check --db`): its text, its holes' types and the type it makes.
#[test]
fn template_literals_are_kept_in_the_typed_program() {
    use ayu::types::TyKind;
    let src = format!(
        "{TEMPLATES}\nfn find(id: Int, name: String) -> Sql = t\"select * from users where id = ${{id}} and name = ${{name}}\""
    );
    let p = ayu::check(&src).unwrap();
    let f = p.funcs.iter().find(|f| f.name == "find").unwrap();
    let [t] = f.templates.as_slice() else {
        panic!("{:?}", f.templates)
    };
    assert_eq!(
        t.pieces,
        ["select * from users where id = ", " and name = ", ""]
    );
    let named = |ty| match p.types.kind(ty) {
        TyKind::Adt(a, _) => p.adts[*a].name.clone(),
        other => format!("{other:?}"),
    };
    assert_eq!(named(t.ty), "Sql");
    assert_eq!(named(t.part), "Part");
    assert_eq!(
        t.holes
            .iter()
            .map(|h| format!("{:?}", p.types.kind(*h)))
            .collect::<Vec<_>>(),
        ["Int", "Str"]
    );
}

#[test]
fn template_literal_errors() {
    let err = |body: &str| {
        compile_err(&format!(
            "{TEMPLATES}\npub fn main() with Stdio {{\n{body}\n}}\n"
        ))
    };
    // never a String, either way
    assert!(err("let s: String = t\"x\"").contains(
        "a t\"...\" literal makes a value of a type that implements Template, not a String; for text use \"...\""
    ));
    assert!(err("let q: Sql = \"x\"").contains(
        "type mismatch: expected Sql, found String; a Sql is made by a t\"...\" literal, never from a String"
    ));
    assert!(err("print(t\"x\")").contains(
        "type Int does not implement trait 'Template', which a t\"...\" literal makes a value of"
    ));
    // a hole whose type has no impl
    assert!(err("let q: Sql = t\"a ${true}\"").contains(
        "type Bool does not implement trait 'Hole[Part]', which a hole of a t\"...\" literal of type Sql needs; add `impl Hole[Part] for Bool { ... }`"
    ));
    assert!(err("let h: Html = t\"a ${\"x\"}\"").contains(
        "type String does not implement trait 'Hole[Esc]', which a hole of a t\"...\" literal of type Html needs"
    ));
    assert!(err("let q: Sql = t\"a ${Secret.new(1)}\"").contains(
        "type Secret[Int] does not implement trait 'Hole[Part]', which a hole of a t\"...\" literal of type Sql needs: a Secret is never shown, printed or written as JSON; take the value out with `.expose()` where it is needed"
    ));
    // nothing says which type
    assert!(
        err("let q = t\"a\"")
            .contains("cannot tell which type this t\"...\" literal makes; add a type annotation")
    );
    assert!(
        err("let q: Sql = t\"${t\"x\"}\"")
            .contains("cannot tell which type this t\"...\" literal makes")
    );
    // `from_template` by hand
    let by_hand = "a Template value is made only by a t\"...\" literal, so that its text is what the program wrote; to build one from a String, use the package's own escape hatch (such as `db.unsafe_sql`)";
    assert!(err("let q = Sql.from_template([\"a\"], [])").contains(by_hand));
    assert!(err("let f = fn(s: String) -> Sql { Sql.from_template([s], []) }").contains(by_hand));
    assert!(
        compile_err(&format!(
            "{TEMPLATES}\nfn make[T: Template[Part]](s: String) -> T = T.from_template([s], [])"
        ))
        .contains(by_hand)
    );
    assert!(
        compile_err(&format!(
            "{TEMPLATES}\nimpl Show for Sql {{ fn to_string(self) -> String = Sql.from_template([self.text], []).text }}"
        ))
        .contains(by_hand)
    );
    assert!(
        compile_err("fn f() -> LogMessage = LogMessage.from_template_named([\"a\"], [], [])")
            .contains(by_hand)
    );
    // A literal gives arrays: an impl that takes lists does not fit the
    // trait, and a trait of the program's own that takes them is not one a
    // literal can call.
    assert!(
        compile_err(
            "struct Q { n: Int }\nimpl Template[Int] for Q {\n  fn from_template(pieces: List[String], parts: List[Int]) -> Q = Q { n: parts.len() }\n}\npub fn main() -> Int = 0"
        )
        .contains("does not match its declaration in trait 'Template[Int]': expected `fn from_template(Array[String], Array[Int]) -> Q`")
    );
    assert!(
        compile_err(
            "trait Template[P] { fn from_template(pieces: List[String], parts: List[P]) -> Self }\ntrait Hole[P] { fn hole(self) -> P }\nstruct Q { n: Int }\nimpl Template[Int] for Q {\n  fn from_template(pieces: List[String], parts: List[Int]) -> Q = Q { n: parts.len() }\n}\nimpl Hole[Int] for Int { fn hole(self) -> Int = self }\nfn f() -> Q = t\"a ${1}\""
        )
        .contains("a t\"...\" literal needs the prelude's traits Template and Hole, but this program defines a trait of one of those names in another shape")
    );
}

// ------------------------------------------------------------------ logs

const LOGS: &str = r#"
struct User { id: Int, email: PII[String] }

fn sign_in(user: User, ip: String) with Log {
  log_debug(t"checking ${user.id}")
  log_info(t"user ${user.id} <${user.email}> signed in from ${ip} {not a hole} ${user.id + 1} ${[1, 2].to_list()}")
  log_warn(t"slow: ${1.5} ${Some(true)} ${'x'} \"q\"")
  log_error(t"failed for ${ip}${ip}")
}

pub fn main() with Log, Stdio {
  print("before")
  sign_in(User { id: 42, email: PII.new("ann@example.com") }, "10.0.0.1")
  print("after")
}
"#;

/// Runs `src` with `ayu run` and the environment `env`: its standard output
/// and error.
fn run_logs(name: &str, src: &str, args: &[&str], env: &[(&str, &str)]) -> (String, String) {
    let dir = std::env::temp_dir().join(format!("ayu-logs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.ayu");
    std::fs::write(&file, src).unwrap();
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"));
    cmd.arg("run")
        .arg(&file)
        .args(args)
        .current_dir(&dir)
        .env("AYU_NO_CACHE", "1")
        .env_remove("AYU_LOG_LEVEL")
        .env_remove("AYU_LOG_FORMAT")
        .env_remove("OTEL_SERVICE_NAME")
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .env_remove("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT");
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(out.status.success(), "{out:?}");
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// A log line without its time, which changes: `{"level":...`.
fn timeless(line: &str) -> String {
    let rest = line
        .strip_prefix("{\"time\":\"")
        .unwrap_or_else(|| panic!("not a log line: {line}"));
    let (time, rest) = rest.split_once("\",").unwrap();
    assert!(
        time.len() == 24 && time.ends_with('Z') && time.as_bytes()[10] == b'T',
        "{time}"
    );
    format!("{{{rest}")
}

#[test]
fn logs_are_json_lines() {
    let (out, _) = run_logs("json", LOGS, &[], &[]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 5, "{out}");
    assert_eq!(lines[0], "before");
    assert_eq!(
        timeless(lines[1]),
        r#"{"level":"info","msg":"user 42 <***> signed in from 10.0.0.1 {not a hole} 43 [1, 2]","template":"user {user.id} <{user.email}> signed in from {ip} {{not a hole}} {arg3} {arg4}","user.id":42,"user.email":"***","ip":"10.0.0.1","arg3":43,"arg4":[1,2]}"#
    );
    assert_eq!(
        timeless(lines[2]),
        r#"{"level":"warn","msg":"slow: 1.5 true x \"q\"","template":"slow: {arg0} {arg1} {arg2} \"q\"","arg0":1.5,"arg1":true,"arg2":"x"}"#
    );
    // The same hole twice is one attribute.
    assert_eq!(
        timeless(lines[3]),
        r#"{"level":"error","msg":"failed for 10.0.0.110.0.0.1","template":"failed for {ip}{ip}","ip":"10.0.0.1"}"#
    );
    assert_eq!(lines[4], "after");
    // The address never reaches the log.
    assert!(!out.contains("ann@"), "{out}");
}

#[test]
fn logs_filter_by_level_and_name_the_service() {
    let (out, _) = run_logs(
        "level",
        LOGS,
        &[],
        &[("AYU_LOG_LEVEL", "debug"), ("OTEL_SERVICE_NAME", "shop")],
    );
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 6, "{out}");
    assert_eq!(
        timeless(lines[1]),
        r#"{"level":"debug","msg":"checking 42","template":"checking {user.id}","service":"shop","user.id":42}"#
    );
    let (out, _) = run_logs("error", LOGS, &[], &[("AYU_LOG_LEVEL", "ERROR")]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3, "{out}");
    assert!(lines[1].contains(r#""level":"error""#), "{out}");
}

#[test]
fn logs_as_text() {
    let (out, _) = run_logs("text", LOGS, &[], &[("AYU_LOG_FORMAT", "text")]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 5, "{out}");
    let (time, rest) = lines[1].split_once(' ').unwrap();
    assert!(time.len() == 24 && time.ends_with('Z'), "{time}");
    assert_eq!(
        rest,
        "INFO  user 42 <***> signed in from 10.0.0.1 {not a hole} 43 [1, 2]"
    );
    assert!(lines[3].contains(" ERROR failed for "), "{out}");
}

#[test]
fn logs_carry_the_ids_of_the_exported_spans() {
    // Under `--trace`, each line names the trace and the span of the
    // function that logged.
    let (out, _) = run_logs("trace", LOGS, &["--trace=t.json"], &[]);
    let line = out.lines().nth(1).unwrap();
    let field = |name: &str| -> String {
        let at = line.find(&format!("\"{name}\":\"")).unwrap() + name.len() + 4;
        line[at..at + line[at..].find('"').unwrap()].to_string()
    };
    assert_eq!(field("trace_id").len(), 32, "{line}");
    assert_eq!(field("span_id").len(), 16, "{line}");
    // Without tracing, no ids.
    let (out, _) = run_logs("untraced", LOGS, &[], &[]);
    assert!(!out.contains("trace_id"), "{out}");

    // They are the ids of the spans exported over OTLP.
    let src = LOGS.replace("pub fn main", "pub fn unused");
    let src = format!(
        "{src}\npub fn go() with Log {{ sign_in(User {{ id: 1, email: PII.new(\"a\") }}, \"ip\") }}"
    );
    let wasm = wasm(&src);
    let options = RunOptions {
        trace: true,
        ..RunOptions::default()
    };
    let (_, host) = run_with(&wasm, "go", &[], options).unwrap();
    let rec = host.trace.unwrap();
    let spans = ayu::trace::all_spans(&rec, &ayu::runtime::sites(&wasm), rec.now(), None);
    let otlp = ayu::trace::otlp_json(
        &spans,
        "svc",
        "main.ayu",
        rec.start_unix_nanos,
        rec.seed,
        Default::default(),
    );
    let line = host.output[0].to_string();
    let id = |name: &str| -> String {
        let at = line.find(&format!("\"{name}\":\"")).unwrap() + name.len() + 4;
        line[at..at + line[at..].find('"').unwrap()].to_string()
    };
    assert!(
        otlp.contains(&format!("\"traceId\":\"{}\"", id("trace_id"))),
        "{line}\n{otlp}"
    );
    let span = format!("\"spanId\":\"{}\",", id("span_id"));
    let at = otlp.find(&span).unwrap_or_else(|| panic!("{line}\n{otlp}"));
    assert!(
        otlp[at..].contains(r#""name":"sign_in""#)
            && !otlp[at..at + 200].contains(r#""name":"log_info""#),
        "{}",
        &otlp[at..]
    );
}

#[test]
fn logs_replay_and_count_as_output() {
    let dir = std::env::temp_dir().join(format!("ayu-logs-replay-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("main.ayu");
    std::fs::write(&program, LOGS).unwrap();
    let (program, rec) = (program.to_str().unwrap(), dir.join("run.ayurec"));
    let rec = rec.to_str().unwrap();
    let (ok, recorded, err) = ayu_cli(&["run", program, &format!("--record={rec}")]);
    assert!(ok && err.contains("events written"), "{err}");
    // The same lines, times included, at any level.
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["replay", rec])
        .env("AYU_LOG_LEVEL", "debug")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stdout), recorded);
    // `ayu why --output` counts what `print` printed, not log lines.
    let (ok, why, err) = ayu_cli(&["why", rec, program, "--output", "2"]);
    assert!(ok, "{err}");
    assert!(why.contains("output #2: \"after\""), "{why}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn logs_in_tests_are_captured_like_prints() {
    let dir = std::env::temp_dir().join(format!("ayu-logs-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.ayu");
    std::fs::write(
        &file,
        r#"
fn work(n: Int) -> Int with Log, Stdio {
  log_info(t"working on ${n}")
  print("p ${n}")
  n * 2
}
test "passes" with Log, Stdio { assert_eq(work(2), 4) }
test "fails" with Log, Stdio { assert_eq(work(3), 5) }
"#,
    )
    .unwrap();
    let (ok, out, _) = ayu_cli(&["test", file.to_str().unwrap()]);
    assert!(!ok);
    assert!(out.contains("ok    passes"), "{out}");
    assert!(
        out.contains(r#""msg":"working on 3","template":"working on {n}","n":3} p 3"#),
        "{out}"
    );
    assert!(!out.contains("working on 2"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn logs_are_checked() {
    let err = |body: &str| compile_err(&format!("pub fn main() with Log {{\n{body}\n}}"));
    // A secret is never logged.
    assert!(
        err("let password = Secret.new(\"hunter2\")\nlog_info(t\"signing in with ${password}\")").contains(
            "type Secret[String] does not implement trait 'Hole[LogValue]', which a hole of a t\"...\" literal of type LogMessage needs: a Secret is never shown, printed or written as JSON; take the value out with `.expose()` where it is needed"
        )
    );
    // Nor is a String: the message is a template.
    assert!(err("log_info(\"plain\")").contains("expected LogMessage, found String"));
    assert!(err("let s = \"x\"\nlog_info(s)").contains("expected LogMessage, found String"));
    // Logging is a capability.
    assert!(
        compile_err("fn f() { log_warn(t\"x\") }").contains(
            "calling 'log_warn' needs the capability Log, which 'f' does not declare; add `with Log` to the signature of 'f'"
        )
    );
    assert!(
        compile_err("fn f() with Stdio { log_warn(t\"x\") }").contains("needs the capability Log")
    );
    // The builtin beneath is the prelude's.
    assert!(err("log_write(1, \"a\", \"b\", \"}\")").contains("'log_write' is the prelude's"));
    // A type of the program's own is logged through one that can be.
    assert!(
        err("let x = Some(Secret.new(1))\nlog_info(t\"${x}\")")
            .contains("type Secret[Int] does not implement trait 'Hole[LogValue]', which a hole of a t\"...\" literal of type LogMessage needs: a Secret is never shown")
    );
    let src = r#"
struct UserId { id: Int }
impl Hole[LogValue] for UserId { fn hole(self) -> LogValue = self.id.hole() }
pub fn main() with Log { log_info(t"${UserId { id: 7 }}") }
"#;
    let line = printed(src)[0].to_string();
    assert!(line.ends_with(r#""template":"{arg0}","arg0":7}"#), "{line}");
}

#[test]
fn assert_eq_compares_by_eq_and_shows_by_show() {
    let dir = std::env::temp_dir().join(format!("ayu-assert-eq-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.ayu");
    std::fs::write(
        &file,
        r#"
struct P { x: Int }
impl Eq for P { fn eq(self, o: P) -> Bool = self.x == o.x }
test "same" { assert_eq([Some(1)].to_list(), [Some(1)].to_list()) }
test "lists" { assert_eq([1, 2].to_list(), [1, 3].to_list()) }
test "unshown" { assert_eq(P { x: 1 }, P { x: 2 }) }
"#,
    )
    .unwrap();
    let (ok, out, _) = ayu_cli(&["test", file.to_str().unwrap()]);
    assert!(!ok);
    assert!(out.contains("ok    same"), "{out}");
    assert!(out.contains("left = [1, 2], right = [1, 3]"), "{out}");
    assert!(
        out.contains("the two sides differ (implement Show for their type to see them)"),
        "{out}"
    );
    assert!(
        compile_err("struct Q { x: Int }\nfn f() { assert_eq(Q { x: 1 }, Q { x: 1 }) }")
            .contains("assert_eq needs type Q to implement trait 'Eq'")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn example_traits() {
    assert_eq!(
        lines(&example("traits")),
        [
            "hand:   [Q♦, 3♥, 10♠]",
            "sorted: [3♥, 10♠, Q♦]",
            "points: 23",
            "Q♦ beats 3♥: true",
            "[apple, fig, pear] true Some(3)",
            "[HighCard(13), Pair(2), Pair(9), Flush]"
        ]
    );
}

#[test]
fn derived_eq_ord_and_show() {
    let src = r#"
struct Card derives Eq, Ord, Show { rank: Int, suit: String }
enum Shape derives Eq, Ord, Show { Dot, Circle(Float), Rect(w: Float, h: Float) }
struct Pair[A, B] derives Eq, Show { a: A, b: B }
enum Tree[T] derives Eq, Ord, Show { Leaf, Node(Tree[T], T, Tree[T]) }
enum One derives Eq, Ord, Show { Only(Int) }
struct Empty derives Eq, Ord, Show {}

pub fn main() with Stdio {
  let c = Card { rank: 3, suit: "♥" }
  print("${c} ${c == Card { rank: 3, suit: "♥" }} ${c < Card { rank: 3, suit: "♠" }} ${c != c}")
  print("${[Dot, Circle(1.5), Rect(2.0, 3.0)].to_list()} ${Circle(1.0) < Rect(0.0, 0.0)} ${Rect(1.0, 2.0) < Rect(1.0, 1.0)} ${Dot == Dot}")
  print("${Pair { a: 1, b: Some("x") }} ${Pair { a: [1].to_list(), b: 'c' } == Pair { a: [1].to_list(), b: 'c' }}")
  let t = Node(Leaf, 2, Node(Leaf, 3, Leaf))
  print("${t} ${t == t} ${t < Node(Leaf, 2, Leaf)} ${Only(1) < Only(2)} ${Empty {}} ${Empty {} == Empty {}}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "Card { rank: 3, suit: ♥ } true false false",
            "[Dot, Circle(1.5), Rect(2.0, 3.0)] true false true",
            "Pair { a: 1, b: Some(x) } true",
            "Node(Leaf, 2, Node(Leaf, 3, Leaf)) true false true Empty true"
        ]
    );
    assert!(
        compile_err("struct P { x: Int }\nstruct Q derives Eq { p: P }")
            .contains("2:18: `==` needs type P to implement trait 'Eq'")
    );
    assert!(
        compile_err("struct Q derives Show { f: fn() -> Int }")
            .contains("1:18: cannot turn a function (fn() -> Int) into text")
    );
    assert!(compile_err("struct Q derives Clone { x: Int }").contains(
        "cannot derive 'Clone'; what can be derived is Eq, Ord, Hash, Show, Json, FromJson, ToJson, Args and With"
    ));
    assert!(compile_err("struct Q derives Eq, Eq { x: Int }").contains("'Eq' is derived twice"));
    // `With`: a copy with one field replaced, for any field's type, in a
    // generic struct too; the types are the struct's own, imports and all.
    assert_eq!(
        printed(
            "import \"std/html\" as h\nstruct B[T] derives With { a: T, p: (Int, String), c: h.Cmd, f: fn(T) -> T }\npub fn main() with Stdio {\n  let b = B { a: 1, p: (1, \"x\"), c: h.Emit(\"a\", \"\"), f: fn(x: Int) -> Int { x } }\n  let c = b.with_a(2).with_p((3, \"y\")).with_c(h.Emit(\"b\", \"v\")).with_f(fn(x: Int) -> Int { x * 10 })\n  let g = c.f\n  print(\"${c.a} ${c.p} ${c.c} ${g(c.a)}\")\n}"
        )
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>(),
        ["2 (3, y) Emit(b, v) 20"]
    );
    assert!(
        compile_err("enum E derives With { A }").contains(
            "1:16: `With` is derived for a struct, whose fields it replaces one at a time"
        )
    );
    assert!(
        compile_err(
            "struct S derives With { a: Int }\nimpl S { fn with_a(self, a: Int) -> S = self }"
        )
        .contains("method 'with_a' is defined twice for type S")
    );
    // The value given has the field's type.
    assert!(
        compile_err("struct S derives With { a: Int }\nfn f(s: S) -> S = s.with_a(\"x\")")
            .contains("type mismatch: expected Int, found String")
    );
    assert!(
        compile_err(
            "struct Q derives Eq { x: Int }\nimpl Eq for Q { fn eq(self, o: Q) -> Bool = true }"
        )
        .contains("trait 'Eq' is already implemented for type Q (line 1)")
    );
}

#[test]
fn derived_json() {
    // The package is found by its path, whatever the file calls it, and the
    // impl's own names do not meet the program's (`json`, `value`, `name`).
    let out = lines(
        "import \"std/json\" as j\n\
         enum Kind derives Eq, Show, Json { Plain, Sized(Int), Named(name: String, value: Option[Int]) }\n\
         struct Box[T] derives Eq, Show, Json { json: T, value: List[Kind], name: Option[String] }\n\
         pub fn main() with Stdio {\n\
           let b = Box { json: 1, value: [Plain, Sized(2), Named(\"n\", None)].to_list(), name: None }\n\
           print(j.write(b))\n\
           let back: Result[Box[Int], j.Error] = j.read(j.write(b))\n\
           print(\"${back == Ok(b)}\")\n\
           let bad: Result[Box[Int], j.Error] = j.read(\"{\\\"json\\\": 1, \\\"value\\\": [{\\\"type\\\": \\\"Big\\\"}]}\")\n\
           print(\"${bad}\")\n\
         }",
    );
    assert_eq!(
        out,
        [
            r#"{"json":1,"value":[{"type":"Plain"},{"type":"Sized","value":2},{"type":"Named","value":{"name":"n","value":null}}],"name":null}"#,
            "true",
            r#"Err(value[0].type: expected "Plain", "Sized" or "Named", found another String)"#,
        ]
    );
    // An endpoint and a server are made by `std/http`, not by hand.
    let by_hand =
        |body: &str| compile_err(&format!("import \"std/http\"\n{body}\npub fn main() {{}}"));
    assert!(by_hand(
        "fn e() -> http.Endpoint[(), Int] = http.Endpoint { method: \"GET\", path: \"/x\", status: 204 }"
    )
    .contains("'std/http.Endpoint' cannot be built outside its package \"std/http\": it is opaque"));
    assert!(by_hand("fn p(e: http.Endpoint[(), Int]) -> String = e.path").contains("opaque"));
    assert!(by_hand("fn s(s: http.Server) -> Int = s.port").contains("opaque"));
    // `Json` is two traits: a type may be only read, or only written.
    let only = |derives: &str, body: &str| {
        compile_err(&format!(
            "import \"std/json\"\nimport \"std/http\"\nstruct Login derives {derives} {{ password: String }}\n{body}"
        ))
    };
    assert!(
        only(
            "FromJson",
            "pub fn leak(l: Login) -> http.Response = http.json(200, l)"
        )
        .contains(
            "type Login does not implement trait 'std/json.ToJson', which 'std/http.json' needs"
        )
    );
    assert!(
        only(
            "ToJson",
            "pub fn back(s: String) -> Result[Login, json.Error] = json.read(s)"
        )
        .contains(
            "type Login does not implement trait 'std/json.FromJson', which 'std/json.read' needs"
        )
    );
    // A secret is read and never written: what holds one has no `ToJson`.
    let holds = |derives: &str| {
        compile_err(&format!(
            "import \"std/json\"\nstruct Login derives {derives} {{ password: Secret[String] }}\npub fn main() {{}}"
        ))
    };
    assert!(holds("Json").contains("Secret"), "{}", holds("Json"));
    assert!(compile(
        "import \"std/json\"\nstruct Login derives FromJson { password: Secret[String], email: PII[String] }\npub fn main() {}"
    )
    .is_ok());
    assert!(only("Json, ToJson", "").contains("3:28: 'ToJson' is derived twice"));
    assert!(only("FromJson, Json", "").contains("3:32: 'Json' is derived twice"));
    assert_eq!(
        lines(
            "import \"std/json\"\nstruct In derives FromJson, Show { a: Int }\nstruct Out derives ToJson { a: Int }\n\
             pub fn main() with Stdio {\n  let x: Result[In, json.Error] = json.read(\"{\\\"a\\\": 1}\")\n  print(\"${x}\")\n  print(json.write(Out { a: 2 }))\n}"
        ),
        ["Ok(In { a: 1 })", "{\"a\":2}"]
    );
    assert!(compile_err("struct Q derives Json { x: Int }").contains(
        "1:18: `Json` is the trait of the standard package: to derive it, add `import \"std/json\"`"
    ));
    assert!(
        compile_err("import \"std/json\"\nstruct P { x: Int }\nstruct Q derives Json { p: P }")
            .contains("3:18: type P does not implement trait 'std/json.ToJson'")
    );
}

#[test]
fn json_attributes() {
    // A field and a constructor under another name, and a type that refuses
    // the keys it does not know.
    let src = r##"
import "std/json"

@json(strict)
struct Todo derives Eq, Show, Json {
  id: Int
  @json(name: "created_at")
  created: String
  @json(name: "a \"b\" \\ $c \${d}")
  odd: Option[Int]
}

@json(strict)
struct Nothing derives Json {}

struct Loose derives Json {
  @json(name: "ID")
  id: Int
}

enum Status derives Eq, Show, Json {
  @json(name: "in_progress")
  InProgress
  Done
}

enum Shape derives Eq, Show, Json {
  @json(name: "dot")
  Dot
  @json(name: "circle \"c\"")
  Circle(Float)
  Rect(Float, Float)
}

fn out[T: json.ToJson](r: Result[T, json.Error]) -> String = match r {
  Ok(x) => json.write(x),
  Err(e) => "error ${e}",
}

pub fn main() with Stdio {
  let t = Todo { id: 1, created: "now", odd: Some(2) }
  print(json.write(t))
  let back: Result[Todo, json.Error] = json.read(json.write(t))
  print("${back == Ok(t)}")
  let old: Result[Todo, json.Error] = json.read("{\"id\": 1, \"created\": \"x\"}")
  print(out(old))
  let more: Result[List[Todo], json.Error] = json.read("[{\"id\": 1, \"created_at\": \"x\", \"colour\": 1}]")
  print(out(more))
  let array: Result[Todo, json.Error] = json.read("[1]")
  print(out(array))
  let nothing: Result[Nothing, json.Error] = json.read("{\"a b\": 1}")
  print(out(nothing))
  let none: Result[Nothing, json.Error] = json.read("{}")
  print(out(none))
  let loose: Result[Loose, json.Error] = json.read("{\"ID\": 1, \"id\": 2, \"x\": 3}")
  print(out(loose))
  let missing: Result[Loose, json.Error] = json.read("{\"id\": 2}")
  print(out(missing))
  print(json.write([InProgress, Done].to_list()))
  let all: Result[List[Status], json.Error] = json.read("[\"in_progress\", \"Done\"]")
  print("${all == Ok([InProgress, Done].to_list())}")
  let own: Result[List[Status], json.Error] = json.read("[\"InProgress\"]")
  print(out(own))
  let shapes = [Dot, Circle(1.5), Rect(1.0, 2.0)].to_list()
  print(json.write(shapes))
  let same: Result[List[Shape], json.Error] = json.read(json.write(shapes))
  print("${same == Ok(shapes)}")
  let shape: Result[Shape, json.Error] = json.read("{\"type\": \"Dot\"}")
  print(out(shape))
}
"##;
    assert_eq!(
        lines(src),
        [
            r#"{"id":1,"created_at":"now","a \"b\" \\ $c ${d}":2}"#,
            "true",
            "error created: not a field of Todo",
            "error [0].colour: not a field of Todo",
            "error expected an object, found an array",
            r#"error ["a b"]: not a field of Nothing"#,
            "{}",
            r#"{"ID":1}"#,
            "error ID: the field is missing",
            r#"["in_progress","Done"]"#,
            "true",
            r#"error [0]: expected "in_progress" or "Done", found another String"#,
            r#"[{"type":"dot"},{"type":"circle \"c\"","value":1.5},{"type":"Rect","value":[1.0,2.0]}]"#,
            "true",
            r#"error type: expected "dot", "circle \"c\"" or "Rect", found another String"#,
        ]
    );
    // What `@json` may say is checked where it is written.
    let errors = [
        (
            "@json(name: \"p\")\nstruct P derives Json { x: Int }",
            r#"2:7: `@json` before a struct takes `strict`, `omit_none` and `names: "..."`, not 'name'; `name: "..."` goes before a field or a constructor"#,
        ),
        (
            "@json(strict: true)\nstruct P derives Json { x: Int }",
            "2:7: `strict` takes no value: `@json(strict)`",
        ),
        (
            "@json(strict)\n@json(strict)\nstruct P derives Json { x: Int }",
            "3:7: 'strict' is given twice",
        ),
        (
            "@json(strict)\nenum E derives Json { A }",
            "2:7: `strict` is for a struct: an enum already refuses a constructor it does not have",
        ),
        (
            "struct P derives Json {\n  @json(strict)\n  x: Int\n}",
            r#"3:9: `@json` before a field takes `name: "..."` and `omit_none`, not 'strict'"#,
        ),
        (
            "enum E derives Json {\n  @json(name: 1)\n  A\n}",
            r#"3:9: `name` takes a string: `@json(name: "created_at")`"#,
        ),
        (
            "struct P derives Json {\n  @json(name: \"a\\tb\")\n  x: Int\n}",
            "3:9: a name in the JSON cannot hold a control character",
        ),
        (
            "struct P derives Json {\n  y: Int\n  @json(name: \"y\")\n  x: Int\n}",
            r#"4:9: two fields are "y" in the JSON: 'y' and 'x'"#,
        ),
        (
            "enum E derives Json {\n  @json(name: \"B\")\n  A\n  B\n}",
            r#"3:9: two constructors are "B" in the JSON: 'A' and 'B'"#,
        ),
    ];
    for (src, message) in errors {
        let found = compile_err(&format!("import \"std/json\"\n{src}"));
        assert!(found.contains(message), "{src}: {found}");
    }
    // Two with one name in Ayu are the type checker's to report, as they are
    // for a type that does not derive `Json`.
    for (src, message) in [
        ("struct P { a: Int, a: Bool }", "1:20: duplicate field 'a'"),
        ("enum E { A, A }", "1:13: constructor 'A' is defined twice"),
        (
            "import \"std/json\"\nstruct P derives Json { a: Int, a: Bool }",
            "2:33: duplicate field 'a'",
        ),
        (
            "import \"std/json\"\nenum E derives Json { A, A }",
            "2:26: constructor 'A' is defined twice",
        ),
    ] {
        let found = compile_err(src);
        assert!(found.contains(message), "{src}: {found}");
    }
}

#[test]
fn json_omit_none() {
    // `omit_none` before a struct is for each of its fields that is an
    // `Option`, and before a field for that one: a `None` is left out, and
    // read back as it always was.
    let src = r##"
import "std/json"

@json(omit_none)
struct A derives Eq, Show, Json {
  id: Int
  note: Option[String]
  @json(name: "n")
  count: Option[Int]
}

@json(strict)
struct B derives Eq, Show, Json {
  @json(omit_none)
  a: Option[Int]
  b: Option[Int]
  @json(omit_none, name: "c d")
  c: Option[List[Int]]
}

pub fn main() with Stdio {
  print(json.write([A { id: 1, note: None, count: None }, A { id: 2, note: Some("x"), count: Some(0) }].to_list()))
  let b = B { a: None, b: None, c: None }
  print(json.write(b))
  let back: Result[B, json.Error] = json.read(json.write(b))
  print("${back == Ok(b)}")
  print(json.write(B { a: Some(1), b: Some(2), c: Some([].to_list()) }))
}
"##;
    assert_eq!(
        lines(src),
        [
            r#"[{"id":1},{"id":2,"note":"x","n":0}]"#,
            r#"{"b":null}"#,
            "true",
            r#"{"a":1,"b":2,"c d":[]}"#,
        ]
    );
    let errors = [
        (
            "struct P derives Json {\n  @json(omit_none)\n  a: Int\n}",
            "3:9: `omit_none` is for a field whose type is written `Option[...]`",
        ),
        (
            "@json(omit_none: true)\nstruct P derives Json { a: Int }",
            "2:7: `omit_none` takes no value: `@json(omit_none)`",
        ),
        (
            "@json(omit_none)\nenum E derives Json { A }",
            "2:7: `omit_none` is for a struct and its fields",
        ),
        (
            "enum E derives Json {\n  @json(omit_none)\n  A(Option[Int])\n}",
            r#"3:9: `@json` before a constructor takes `name: "..."`, not 'omit_none'"#,
        ),
        (
            "@json(omit)\nstruct P derives Json { a: Int }",
            r#"2:7: `@json` before a struct takes `strict`, `omit_none` and `names: "..."`, not 'omit'; `name: "..."` goes before a field or a constructor"#,
        ),
        (
            "struct P derives Json {\n  @json(omit)\n  a: Int\n}",
            r#"3:9: `@json` before a field takes `name: "..."` and `omit_none`, not 'omit'"#,
        ),
    ];
    for (src, message) in errors {
        let found = compile_err(&format!("import \"std/json\"\n{src}"));
        assert!(found.contains(message), "{src}: {found}");
    }
}

#[test]
fn json_names_rule() {
    // `names` before a type is the rule for the names of its fields or its
    // constructors in the JSON; a `name` of their own comes first.
    let src = r##"
import "std/json"

@json(names: "camelCase", omit_none)
struct A derives Eq, Show, Json {
  created_at: String
  v2_api_url: Option[Int]
  @json(name: "ID")
  user_id: Int
  _x__y_: Int
}

@json(names: "PascalCase")
struct B derives Json { created_at: Int, x: Int }

@json(names: "kebab-case")
struct C derives Json { created_at: Int, x9y: Int }

@json(names: "SCREAMING_SNAKE_CASE")
struct D derives Json { created_at: Int }

@json(names: "snake_case")
enum E derives Eq, Show, Json {
  InProgress
  HTTPServer
  Sha256Sum
  @json(name: "DONE")
  Done
  X
}

@json(names: "kebab-case")
enum F derives Json { InFlight(Int), ABTest }

@json(names: "camelCase")
enum G derives Json { GoingOn, ABTest2, HTTPServer2Go }

@json(names: "SCREAMING_SNAKE_CASE")
enum H derives Json { StillOn, Ok2 }

pub fn main() with Stdio {
  let a = A { created_at: "t", v2_api_url: None, user_id: 3, _x__y_: 1 }
  print(json.write(a))
  let back: Result[A, json.Error] = json.read(json.write(a))
  print("${back == Ok(a)}")
  print(json.write(B { created_at: 1, x: 2 }))
  print(json.write(C { created_at: 1, x9y: 2 }))
  print(json.write(D { created_at: 1 }))
  let es = [InProgress, HTTPServer, Sha256Sum, Done, X].to_list()
  print(json.write(es))
  let eb: Result[List[E], json.Error] = json.read(json.write(es))
  print("${eb == Ok(es)}")
  let bad: Result[E, json.Error] = json.read("\"InProgress\"")
  print("${bad}")
  print(json.write([InFlight(1), ABTest].to_list()))
  let g: List[G] = [GoingOn, ABTest2, HTTPServer2Go].to_list()
  print(json.write(g))
  let h: List[H] = [StillOn, Ok2].to_list()
  print(json.write(h))
}
"##;
    assert_eq!(
        lines(src),
        [
            r#"{"createdAt":"t","ID":3,"xY":1}"#,
            "true",
            r#"{"CreatedAt":1,"X":2}"#,
            r#"{"created-at":1,"x9y":2}"#,
            r#"{"CREATED_AT":1}"#,
            r#"["in_progress","http_server","sha256_sum","DONE","x"]"#,
            "true",
            r#"Err(expected "in_progress", "http_server", "sha256_sum", "DONE" or "x", found another String)"#,
            r#"[{"type":"in-flight","value":1},{"type":"ab-test"}]"#,
            r#"["goingOn","abTest2","httpServer2Go"]"#,
            r#"["STILL_ON","OK2"]"#,
        ]
    );
    let errors = [
        (
            "@json(names: \"camel\")\nstruct P derives Json { a: Int }",
            r#"2:7: `names` takes a rule: "camelCase", "PascalCase", "snake_case", "kebab-case" or "SCREAMING_SNAKE_CASE""#,
        ),
        (
            "struct P derives Json {\n  @json(names: \"camelCase\")\n  a: Int\n}",
            r#"3:9: `@json` before a field takes `name: "..."` and `omit_none`, not 'names'"#,
        ),
        (
            "@json(names: \"camelCase\")\nstruct P derives Json { a_b: Int, a__b: Int }",
            r#"2:7: two fields are "aB" in the JSON: 'a_b' and 'a__b'"#,
        ),
        (
            "@json(names: \"camelCase\")\nstruct P derives Json {\n  a_b: Int\n  @json(name: \"aB\")\n  c: Int\n}",
            r#"5:9: two fields are "aB" in the JSON: 'a_b' and 'c'"#,
        ),
        (
            "@json(x)\nenum E derives Json { A }",
            r#"2:7: `@json` before an enum takes `names: "..."`, not 'x'; `name: "..."` goes before a field or a constructor"#,
        ),
    ];
    for (src, message) in errors {
        let found = compile_err(&format!("import \"std/json\"\n{src}"));
        assert!(found.contains(message), "{src}: {found}");
    }
}

#[test]
fn maps() {
    let src = r#"
pub fn main() with Stdio {
  let s = Map.new().insert("b", 2).insert("a", 1).insert("c", 3).insert("b", 20)
  print("${s} ${s.len()}")
  print("${s.get("b")} ${s.get("z")} ${s.get_or("z", 0)} ${s.contains("a")}")
  print("${s.keys()} ${s.values()}")
  print(s.fold("", fn(acc: String, k: String, v: Int) -> String { acc + k + "${v}" }))
  let t = s.remove("a").remove("zz")
  print("${t} ${s.len()} ${t.len()} ${Map.new().insert(1, 1).remove(1).is_empty()}")
  print("${s == Map.new().insert("c", 3).insert("a", 1).insert("b", 20)} ${s == t}")
  // Counting, with the receiver read again in the arguments.
  var m = Map.new().insert("x", 1)
  m = m.insert("x", m.get_or("x", 0) + 1)
  print("${m}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "{a: 1, b: 20, c: 3} 3",
            "Some(20) None 0 true",
            "[a, b, c] [1, 20, 3]",
            "a1b20c3",
            "{b: 20, c: 3} 3 2 true",
            "true false",
            "{x: 2}",
        ]
    );
}

/// `Map` is a hash table whose results depend on its keys and values alone:
/// next to a tree (`SortedMap`) and to Rust's `BTreeMap`, the same steps
/// give the same maps, walked in key order.
#[test]
fn a_map_is_a_hash_table_that_shows_only_its_keys_and_values() {
    let src = std::fs::read_to_string("tests/data/maps.ayu").unwrap();
    assert_eq!(
        lines(&src),
        [
            "368 368 true true true",
            "true true",
            "true true",
            "{1: A, 2: b, 3: c} {1: A, 2: b, 3: c} true [1, 2, 3] [A, b, c]",
            "{1: A, 2: b, 3: c} {2: b!, 3: c, 4: d} false 3 3",
            "{: 1, a longer word than eight bytes: 1, apple: 3, pear: 2} Some(3) None true",
            "1 [one again]",
            "{Name(a): 1, Name(b): 1, Id(1): 1, Id(2): 1, At(Point { x: 1, y: 2 }): 2, Nothing: 1} Some(2) None",
            "{} 0 None true true",
        ]
    );
    // The same steps on a `BTreeMap`.
    let churn = |n: i64| {
        let mut m = std::collections::BTreeMap::new();
        let (mut x, mut check) = (12345i64, 0i64);
        for i in 0..n {
            x = (x * 1103515245 + 12345) % 2147483648;
            let k = x % 500;
            match x / 500 % 4 {
                0 => {
                    m.remove(&k);
                }
                1 => *m.entry(k).or_insert(0) += 1,
                _ => {
                    m.insert(k, i);
                }
            }
            let found = m.get(&(x / 7 % 500)).copied().unwrap_or(-1);
            check = (check * 31 + m.len() as i64 + found) % 1_000_000_007;
        }
        check
    };
    for n in [10, 3_000, 50_000] {
        assert_eq!(call(&src, "churn", &[n]), Some(churn(n)), "{n} steps");
    }
    assert_eq!(call(&src, "nested", &[1000]), Some(250 + 4));
    assert_eq!(call(&src, "pushed", &[1000]), Some(500 + 2));
    assert_eq!(call(&src, "plain", &[1000]), Some(2000));
    // A map that nothing else holds is changed in place, and so is a map
    // or an array inside it that `update` takes out: four times the steps
    // take about four times the work.
    let wasm = wasm(&src);
    for func in ["plain", "nested", "pushed"] {
        assert_linear(&wasm, func, 4_000);
    }
    // Entries removed and put back leave memory as it was.
    let (_, small) = run_and_measure(&wasm, "churn", 5_000);
    let (_, large) = run_and_measure(&wasm, "churn", 200_000);
    assert_eq!(small, large, "memory grew with the steps");
}

/// A `String`'s and an `Int`'s hash is SipHash-1-3 of its bytes, under the
/// key (`state`, `state ^ 0x9e3779b97f4a7c15`): the values of a reference
/// implementation.
#[test]
fn a_hash_is_siphash_1_3() {
    let src = r#"
pub fn main() with Stdio {
  let k = 81985529216486895
  for s in ["", "a", "apple", "12345678", "a longer word than eight bytes"].to_list() {
    print(s.hash(k))
  }
  print(42.hash(k))
  print((0 - 7).hash(k))
}
"#;
    fn sip13(k0: u64, k1: u64, data: &[u8]) -> u64 {
        let mut v = [
            k0 ^ 0x736f6d6570736575,
            k1 ^ 0x646f72616e646f6d,
            k0 ^ 0x6c7967656e657261,
            k1 ^ 0x7465646279746573,
        ];
        fn round(v: &mut [u64; 4]) {
            v[0] = v[0].wrapping_add(v[1]);
            v[1] = v[1].rotate_left(13) ^ v[0];
            v[0] = v[0].rotate_left(32);
            v[2] = v[2].wrapping_add(v[3]);
            v[3] = v[3].rotate_left(16) ^ v[2];
            v[0] = v[0].wrapping_add(v[3]);
            v[3] = v[3].rotate_left(21) ^ v[0];
            v[2] = v[2].wrapping_add(v[1]);
            v[1] = v[1].rotate_left(17) ^ v[2];
            v[2] = v[2].rotate_left(32);
        }
        let (words, rest) = data.as_chunks::<8>();
        for c in words {
            let w = u64::from_le_bytes(*c);
            v[3] ^= w;
            round(&mut v);
            v[0] ^= w;
        }
        let mut last = (data.len() as u64 & 255) << 56;
        for (i, b) in rest.iter().enumerate() {
            last |= (*b as u64) << (8 * i);
        }
        v[3] ^= last;
        round(&mut v);
        v[0] ^= last;
        v[2] ^= 0xff;
        for _ in 0..3 {
            round(&mut v);
        }
        v[0] ^ v[1] ^ v[2] ^ v[3]
    }
    let k0 = 0x0123_4567_89ab_cdefu64;
    let k1 = k0 ^ 0x9e37_79b9_7f4a_7c15;
    let mut want: Vec<String> = [
        "",
        "a",
        "apple",
        "12345678",
        "a longer word than eight bytes",
    ]
    .iter()
    .map(|s| (sip13(k0, k1, s.as_bytes()) as i64).to_string())
    .collect();
    want.push((sip13(k0, k1, &42i64.to_le_bytes()) as i64).to_string());
    want.push((sip13(k0, k1, &(-7i64).to_le_bytes()) as i64).to_string());
    // The reference's own answer for one of them, so that both are not
    // wrong the same way.
    assert_eq!(want[2], "-1950434183565828309");
    assert_eq!(lines(src), want);
}

/// An `Array` has what a `List` has under the same names, and each gives
/// what the list's gives: the same elements in the same order.
#[test]
fn an_array_has_the_lists_methods_with_the_same_results() {
    let src = r#"
fn even(x: Int) -> Bool = x % 2 == 0
fn big(x: Int) -> Bool = x > 90

pub fn same(n: Int) -> Int {
  var xs: List[Int] = Nil
  var names: List[String] = Nil
  var i = n
  while i > 0 {
    i = i - 1
    xs = Cons(i * 37 % 101, xs)
    names = Cons("n${i}", names)
  }
  let a = xs.to_array()
  let b = names.to_array()
  var ok = 0
  if a.filter(even).to_list() == xs.filter(even) { ok = ok + 1 }
  if a.reverse().to_list() == xs.reverse() { ok = ok + 1 }
  if a.zip(b).to_list() == xs.zip(names) { ok = ok + 1 }
  if a.zip(b.filter(fn(s: String) -> Bool { s.len() < 3 })).len() == xs.zip(names.filter(fn(s: String) -> Bool { s.len() < 3 })).len() { ok = ok + 1 }
  if b.enumerate().to_list() == names.enumerate() { ok = ok + 1 }
  if a.find(big) == xs.find(big) { ok = ok + 1 }
  if a.find(fn(x: Int) -> Bool { x > 1000 }) == None { ok = ok + 1 }
  if a.contains(37) == xs.contains(37) && a.contains(0 - 1) == false { ok = ok + 1 }
  if b.join(", ") == names.join(", ") && b.join("") == names.join("") { ok = ok + 1 }
  // The array they were made from is as it was.
  if a.to_list() == xs && a.len() == n { ok = ok + 1 }
  ok
}

pub fn main() with Stdio {
  let a = [5, 2, 8, 3]
  let b = ["x", "y", "z"]
  let none: Array[String] = Array.new()
  let solo = ["solo"]
  print("${a.filter(even)} ${a.reverse()} ${a.zip(b)} ${b.enumerate()}")
  print("${a.find(even)} ${a.find(big)} ${a.contains(8)} ${a.contains(9)} ${b.join(", ")}")
  print("[${none.join("-")}] ${none.reverse()} ${none.zip(a)} ${b.zip(none).len()} ${none.enumerate()} ${none.find(fn(s: String) -> Bool { true })} ${solo.join("-")}")
}

// A chain on an array of n elements takes work in proportion to n.
pub fn chain(n: Int) -> Int {
  var a: Array[Int] = Array.new()
  var i = 0
  while i < n { a = a.push(i); i = i + 1 }
  let kept = a.map(fn(x: Int) -> Int { x * 3 }).filter(even).reverse()
  kept.zip(kept.enumerate()).len() + if kept.contains(0 - 1) { 1 } else { 0 }
}
"#;
    for n in [0, 1, 2, 50, 300] {
        assert_eq!(call(src, "same", &[n]), Some(10), "{n} elements");
    }
    assert_eq!(
        lines(src),
        [
            "[2, 8] [3, 8, 2, 5] [(5, x), (2, y), (8, z)] [(0, x), (1, y), (2, z)]",
            "Some(2) None true false x, y, z",
            "[] [] [] 0 [] None solo",
        ]
    );
    assert_eq!(call(src, "chain", &[1000]), Some(500));
    assert_linear(&wasm(src), "chain", 4_000);
}

/// How many functions of the module are named `name`.
fn functions_named(wasm: &[u8], name: &str) -> usize {
    let mut count = 0;
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        if let Ok(wasmparser::Payload::CustomSection(section)) = payload
            && let wasmparser::KnownCustom::Name(names) = section.as_known()
        {
            for part in names.into_iter().flatten() {
                if let wasmparser::Name::Function(map) = part {
                    count += map.into_iter().flatten().filter(|n| n.name == name).count();
                }
            }
        }
    }
    count
}

/// A function called with a closure that is known where the call is written
/// is compiled once more for it, with the closure's body called by name.
/// What the program does is the same.
#[test]
fn a_function_is_compiled_again_for_a_known_closure() {
    let src = r#"
fn twice(x: Int, f: fn(Int) -> Int) -> Int = f(f(x))

// The program's own functions are compiled once, whatever they are called
// with.
fn thrice(x: Int, f: fn(Int) -> Int) -> Int = f(twice(x, f))

// Assigned: it is not the closure it was called with any more.
fn other(x: Int, f: fn(Int) -> Int) -> Int {
  var g = f
  if x > 0 { g = fn(n: Int) -> Int { n - 1 } }
  g(x)
}

fn half(n: Int) -> Result[Int, String] = if n % 2 == 0 { Ok(n / 2) } else { Err("odd ${n}") }

fn choose(n: Int) -> fn(Int) -> Int = if n > 0 { fn(x: Int) -> Int { x + n } } else { fn(x: Int) -> Int { x } }

pub fn churn(times: Int) -> Int {
  var i = 0
  var n = 0
  while i < times {
    let label = "k${i}"
    let words = ["a", "bb", "ccc"].map(fn(w: String) -> String { w + label })
    n = (n + words.fold(0, fn(a: Int, w: String) -> Int { a + w.len() })) % 1000
    i = i + 1
  }
  n
}

pub fn main() with Stdio {
  let xs = [1, 2, 3, 4]
  let k = 10
  // Two closures for one function, one of them twice.
  let a = xs.map(fn(x: Int) -> Int { x * 3 + k })
  let b = xs.map(fn(x: Int) -> String { "<${x}>" })
  let triple = fn(x: Int) -> Int { x * 3 }
  let c = xs.map(triple).map(triple)
  // A closure that is not known where the call is written.
  let d = xs.map(choose(k))
  print("${a} ${b} ${c} ${d}")
  print("${xs.filter(fn(x: Int) -> Bool { x % 2 == 0 })} ${xs.fold(0, fn(s: Int, x: Int) -> Int { s + x * k })}")
  print("${xs.to_list().map(fn(x: Int) -> Int { x + k }).filter(fn(x: Int) -> Bool { x != 12 })}")
  print("${twice(1, fn(x: Int) -> Int { x + k })} ${thrice(1, fn(x: Int) -> Int { x * 2 })} ${other(5, triple)} ${other(-5, triple)}")
  // A closure with a capability, and one that fails.
  let said = xs.map(fn(x: Int) -> Bool { print("say ${x}"); x > 2 })
  let halves = xs.map(fn(x: Int) -> Result[Int, String] { half(x) })
  print("${said.len()} ${halves}")
  print(churn(10))
}
"#;
    assert_eq!(
        lines(src),
        [
            "[13, 16, 19, 22] [<1>, <2>, <3>, <4>] [9, 18, 27, 36] [11, 12, 13, 14]",
            "[2, 4] 100",
            "[11, 13, 14]",
            "21 8 4 -15",
            "say 1",
            "say 2",
            "say 3",
            "say 4",
            "4 [Err(odd 1), Ok(1), Err(odd 3), Ok(2)]",
            "120",
        ]
    );
    // With trace points (above) each function is compiled once. Without
    // them, as `ayu run` compiles, it prints the same.
    assert_eq!(functions_named(&wasm(src), "array_map[Int, Int]"), 1);
    let wasm = wasm_no_trace(src);
    let out = run(&wasm, "main", &[], false).unwrap().1.output;
    let out: Vec<String> = out.iter().map(|v| v.to_string()).collect();
    assert_eq!(out, lines(src));
    // The general `array_map[Int, Int]`, and one for each of two closures
    // (`triple` is one closure, however often it is passed).
    assert_eq!(functions_named(&wasm, "array_map[Int, Int]"), 3);
    assert_eq!(functions_named(&wasm, "array_filter[Int]"), 2);
    assert_eq!(functions_named(&wasm, "twice"), 1);
    assert_eq!(functions_named(&wasm, "thrice"), 1);
    let pages = |n: i64| run(&wasm, "churn", &[n], false).unwrap().1.memory_pages;
    assert_eq!(pages(10), pages(50_000));
    // A failure inside the closure is reported as before.
    let failing = "pub fn main() with Stdio {\n  let xs = [1, 0]\n  print(\"${xs.map(fn(x: Int) -> Int { 10 / x })}\")\n}\n";
    let e = run(&wasm_no_trace(failing), "main", &[], false)
        .expect_err("a failure")
        .to_string();
    assert_eq!(e, run_err(failing, "main", &[]));
    assert!(e.contains("division by zero"), "{e}");
}

/// A `?`, a `return` or a `break` in the middle of an expression drops what
/// the expression had made before it: nothing is left on Wasm's stack.
#[test]
fn leaving_in_the_middle_of_an_expression_frees_what_it_made() {
    let src = r#"
fn half(n: Int) -> Result[String, String] = if n % 2 == 0 { Ok("h${n / 2}") } else { Err("odd ${n}") }

fn first(a: String, b: String) -> String = a

fn tuple(a: Int, b: Int) -> Result[(String, String), String] = Ok((half(a)?, half(b)?))
fn list(a: Int, b: Int) -> Result[List[String], String] = Ok(Cons(half(a)?, Cons(half(b)?, Nil)))
fn array(a: Int, b: Int) -> Result[Array[String], String] = Ok([half(a)?, half(b)?, half(a)?])
fn joined(a: Int, b: Int) -> Result[String, String] = Ok(half(a)? + half(b)?)
fn template(a: Int, b: Int) -> Result[String, String] = Ok("${half(a)?}-${half(b)?}")
fn same(a: Int, b: Int) -> Result[Bool, String] = Ok(half(a)? == half(b)?)
fn called(a: Int, b: Int) -> Result[String, String] = Ok(first(half(a)?, half(b)?))
fn method(a: Int, b: Int) -> Result[Bool, String] = Ok(half(a)?.starts_with(half(b)?))
fn pushed(a: Int, b: Int) -> Result[Array[String], String] = Ok(["x${a}"].push(half(b)?))

fn variable(a: Int, b: Int) -> Result[String, String] {
  let x = "p${a}"
  Ok(x + half(b)?)
}

fn returned(a: Int, b: Int) -> String {
  let x = "p${a}"
  x + (if b % 2 == 1 { return "odd" } else { "even" })
}

fn broken(a: Int, b: Int) -> Int {
  var n = 0
  var i = 0
  while i < 3 {
    let s = "p${a}${i}" + (if b % 2 == 1 { break } else { "even" })
    n = n + s.len()
    i = i + 1
  }
  n
}

fn all(a: Int, b: Int) -> Int {
  var n = 0
  n = n + match tuple(a, b) { Ok((x, y)) => x.len() + y.len(), Err(e) => e.len() }
  n = n + match list(a, b) { Ok(xs) => xs.len(), Err(e) => e.len() }
  n = n + match array(a, b) { Ok(xs) => xs.len(), Err(e) => e.len() }
  n = n + match joined(a, b) { Ok(s) => s.len(), Err(e) => e.len() }
  n = n + match template(a, b) { Ok(s) => s.len(), Err(e) => e.len() }
  n = n + match same(a, b) { Ok(y) => if y { 1 } else { 2 }, Err(e) => e.len() }
  n = n + match called(a, b) { Ok(s) => s.len(), Err(e) => e.len() }
  n = n + match method(a, b) { Ok(y) => if y { 1 } else { 2 }, Err(e) => e.len() }
  n = n + match pushed(a, b) { Ok(xs) => xs.len(), Err(e) => e.len() }
  n = n + match variable(a, b) { Ok(s) => s.len(), Err(e) => e.len() }
  n + returned(a, b).len() + broken(a, b)
}

// The second operand leaves (`b` odd), or nothing does.
pub fn churn(times: Int, b: Int) -> Int {
  var i = 0
  var n = 0
  while i < times {
    n = (n + all(2, b)) % 1000
    i = i + 1
  }
  n
}

pub fn main() with Stdio {
  print("${all(2, 4)} ${all(2, 5)} ${tuple(2, 5)} ${joined(2, 4)} ${template(2, 5)} ${returned(1, 3)} ${returned(1, 2)} ${broken(1, 3)} ${broken(1, 2)}")
}
"#;
    assert_eq!(
        lines(src),
        ["57 53 Err(odd 5) Ok(h1h2) Err(odd 5) odd p1even 0 21"]
    );
    let wasm = wasm(src);
    let pages = |n: i64, b: i64| run(&wasm, "churn", &[n, b], false).unwrap().1.memory_pages;
    assert_eq!(pages(10, 5), pages(50_000, 5));
    assert_eq!(pages(10, 4), pages(50_000, 4));
}

/// `[1, 2, 3]` is an `Array`: built in one allocation, its elements in the
/// order written; a `List` is asked for by name, and a literal does not
/// become one where one is expected.
#[test]
fn a_literal_is_an_array() {
    let src = r#"
fn say(n: Int) -> Int with Stdio {
  print("say ${n}")
  n
}

fn half(n: Int) -> Result[Int, String] = if n % 2 == 0 { Ok(n / 2) } else { Err("odd ${n}") }

// An element that fails leaves the function before the array is made.
fn halves(a: Int, b: Int, c: Int) -> Result[Array[Int], String] = Ok([half(a)?, half(b)?, half(c)?])

fn total(xs: List[Int]) -> Int = xs.fold(0, fn(a: Int, x: Int) -> Int { a + x })

// Made and let go many times: the memory is given back, the strings too.
pub fn churn(n: Int) -> Int {
  var i = 0
  var t = 0
  while i < n {
    let words = ["a${i}", "b${i}", "c${i}"]
    let nested = [[i, i + 1], [], [i + 2]]
    t = t + words.at(2).len() + nested.at(0).at(1) + nested.len()
    i = i + 1
  }
  t % 1000
}

pub fn main() with Stdio {
  let a = [1, 2, 3]
  let b = a.push(4)
  let none: Array[String] = []
  print("${a} ${b} ${a.len()} ${a.at(1)} ${none.len()} ${[[1], [], [2, 3]]} ${[(1, "a")]}")
  var v = 7
  let order = [say(1), v, { v = 2; 3 }, v, say(5)]
  print("${order} ${[print("x"), (), print("y")].len()}")
  print("${halves(2, 4, 6)} ${halves(2, 3, 6)}")
  print("${total([1, 2, 3].to_list())} ${[1, 2, 3].to_list() == Cons(1, Cons(2, Cons(3, Nil)))} ${[1, 2] == [1, 2]}")
  for x in ["p", "q"] { print(x) }
}
"#;
    assert_eq!(
        lines(src),
        [
            "[1, 2, 3] [1, 2, 3, 4] 3 2 0 [[1], [], [2, 3]] [(1, a)]",
            "say 1",
            "say 5",
            "x",
            "y",
            "[1, 7, 3, 2, 5] 3",
            "Ok([1, 2, 3]) Err(odd 3)",
            "6 true true",
            "p",
            "q",
        ]
    );
    let wasm = wasm(src);
    let pages = |n: i64| run(&wasm, "churn", &[n], false).unwrap().1.memory_pages;
    assert_eq!(pages(10), pages(100_000));
    for (src, error) in [
        (
            "fn f(xs: List[Int]) -> Int = xs.len()\npub fn g() -> Int = f([1, 2])",
            "2:23: type mismatch: expected List[Int], found Array[Int]",
        ),
        (
            "pub fn g() -> List[Int] = [1, 2]",
            "expected List[Int], found Array[Int]",
        ),
        ("pub fn g() -> Int = [1, \"a\"].len()", "expected Int"),
        ("pub fn g() -> Int = [].len()", "cannot infer the type"),
    ] {
        let e = compile_err(src);
        assert!(e.contains(error), "{src}: {e}");
    }
}

/// A `Slice` is a part of an array that is not copied: it reads what the
/// array has there, is equal to a slice of the same elements wherever they
/// are, and stays what it was when the array is changed after.
#[test]
fn a_slice_is_a_part_of_an_array_that_is_not_copied() {
    let src = r#"
// Taking the rest again and again copies nothing.
fn sum(xs: Slice[Int]) -> Int {
  var rest = xs
  var total = 0
  while !rest.is_empty() {
    total = total + rest.at(0)
    rest = rest.slice(1, rest.len())
  }
  total
}

fn numbers(n: Int) -> Array[Int] {
  var a: Array[Int] = Array.new()
  var i = 0
  while i < n { a = a.push(i * 7 % 13); i = i + 1 }
  a
}

pub fn summed(n: Int) -> Int = sum(numbers(n).as_slice())

// Every part of an array, next to the same elements copied out.
pub fn parts(n: Int) -> Int {
  let a = numbers(n)
  var ok = 0
  var from = 0
  while from <= n {
    var to = from
    while to <= n {
      let s = a.slice(from, to)
      var copy: Array[Int] = Array.new()
      var i = from
      while i < to { copy = copy.push(a.at(i)); i = i + 1 }
      var walked: Array[Int] = Array.new()
      for x in s { walked = walked.push(x) }
      let same = s.len() == to - from && s.to_array() == copy && walked == copy && s == copy.as_slice()
      let made = s.reverse() == copy.reverse() && s.map(fn(x: Int) -> Int { x + 1 }) == copy.map(fn(x: Int) -> Int { x + 1 }) && s.filter(fn(x: Int) -> Bool { x % 2 == 0 }) == copy.filter(fn(x: Int) -> Bool { x % 2 == 0 })
      let read = s.fold(0, fn(acc: Int, x: Int) -> Int { acc * 3 + x }) == copy.fold(0, fn(acc: Int, x: Int) -> Int { acc * 3 + x }) && s.contains(5) == copy.contains(5) && s.find(fn(x: Int) -> Bool { x > 9 }) == copy.find(fn(x: Int) -> Bool { x > 9 })
      let ends = s.get(0) == copy.get(0) && s.get(to - from) == None && s.last() == copy.last() && s.is_empty() == (from == to) && "${s}" == "${copy}"
      if same && made && read && ends {
        ok = ok + 1
      }
      to = to + 1
    }
    from = from + 1
  }
  ok
}

pub fn main() with Stdio {
  let a = [10, 20, 30, 40, 50]
  let mid = a.slice(1, 4)
  print("${a.as_slice()} ${mid} ${mid.len()} ${mid.at(0)} ${mid.get(3)} ${mid.last()} ${mid.slice(1, 3)} ${mid.slice(3, 3)}")
  // A slice of a slice counts from the slice's start.
  print("${mid.slice(1, 3).at(0)} ${mid.slice(1, 3).slice(1, 2)} ${a.slice(0, 0).is_empty()} ${a.slice(5, 5).len()}")
  // The array changed after: the slice has what it had.
  var b = [1, 2, 3]
  let held = b.slice(0, 2)
  b = b.set(0, 9).push(4)
  print("${held} ${b} ${held == [1, 2].as_slice()} ${held == b.slice(0, 2)}")
}

pub fn before() -> Int = numbers(4).slice(3, 2).len()
pub fn beyond() -> Int = numbers(4).slice(1, 5).len()
pub fn at_end() -> Int = numbers(4).slice(1, 3).at(2)
"#;
    assert_eq!(
        lines(src),
        [
            "[10, 20, 30, 40, 50] [20, 30, 40] 3 20 None Some(40) [30, 40] []",
            "30 [40] true 0",
            "[1, 2] [9, 2, 3, 4] true false",
        ]
    );
    // n + 1 starts, each with every end from it: (n + 1)(n + 2) / 2 parts.
    assert_eq!(call(src, "parts", &[12]), Some(13 * 14 / 2));
    let expected: i64 = (0..1000i64).map(|i| i * 7 % 13).sum();
    assert_eq!(call(src, "summed", &[1000]), Some(expected));
    let wasm = wasm(src);
    assert_linear(&wasm, "summed", 4_000);
    // The indexes are checked, not clamped.
    for (func, what) in [
        (
            "before",
            "'Array.slice' requires 0 <= from && from <= to && to <= self.len()",
        ),
        (
            "beyond",
            "'Array.slice' requires 0 <= from && from <= to && to <= self.len()",
        ),
        (
            "at_end",
            "'Slice.at' requires 0 <= index && index < self.len()",
        ),
    ] {
        let err = run(&wasm, func, &[], false).unwrap_err().to_string();
        assert!(err.contains(what), "{func}: {err}");
    }
    // A linear value cannot be in a slice, which could give it out twice.
    let err = compile_err(
        "pub linear struct Tx { id: Int }\npub fn f(a: Array[Tx]) -> Slice[Tx] = a.as_slice()",
    );
    assert!(
        err.contains("a linear value cannot go through 'Array.as_slice'"),
        "{err}"
    );
}

#[test]
fn maps_keep_their_entries_in_place_and_free_them() {
    let src = r#"
fn build(n: Int) -> Map[Int, Int] {
  var m = Map.new()
  var i = 0
  while i < n {
    m = m.insert(i, i * 2)
    i = i + 1
  }
  m
}
// The index is a power of two long, and at most three quarters full.
pub fn slots(n: Int) -> Int = build(n).index.len()
pub fn churn(n: Int) -> Int {
  var m = build(64)
  var i = 0
  var sum = 0
  while i < n {
    m = m.remove(i % 64).insert(i % 64, i)
    sum = sum + m.get_or(i % 64, 0)
    i = i + 1
  }
  sum + m.len()
}
// Keys in no order, some of them again, with an older map kept: it stays as
// it was, and the newer one walks in key order.
pub fn shared(n: Int) -> Int {
  var m: Map[Int, Int] = Map.new()
  var old = m
  var x = 12345
  var i = 0
  while i < n {
    x = (x * 1103515245 + 12345) % 2147483648
    if i == n / 2 {
      old = m
    }
    m = m.insert(x % 1000, i)
    i = i + 1
  }
  var good = 1
  var last = -1
  for k in m.keys() {
    if k <= last {
      good = 0
    }
    last = k
  }
  let sum = old.fold(0, fn(acc: Int, k: Int, v: Int) -> Int { acc + k + v })
  (sum * 10000 + m.len()) * 10 + good
}
"#;
    assert_eq!(call(src, "slots", &[0]), Some(8));
    assert_eq!(call(src, "slots", &[6]), Some(8));
    assert_eq!(call(src, "slots", &[7]), Some(16));
    assert_eq!(call(src, "slots", &[100_000]), Some(262_144));
    let shared = |n: i64| {
        let (mut old, mut m) = (0, std::collections::BTreeMap::new());
        let mut x: i64 = 12345;
        for i in 0..n {
            x = (x * 1103515245 + 12345) % 2147483648;
            if i == n / 2 {
                old = m.iter().map(|(k, v)| k + v).sum::<i64>();
            }
            m.insert(x % 1000, i);
        }
        (old * 10000 + m.len() as i64) * 10 + 1
    };
    for n in [10, 700, 5_000] {
        assert_eq!(call(src, "shared", &[n]), Some(shared(n)), "{n} keys");
    }
    let wasm = wasm(src);
    let (small, pages_small) = run_and_measure(&wasm, "churn", 100);
    let (large, pages_large) = run_and_measure(&wasm, "churn", 20_000);
    assert_eq!((small, large), (4950 + 64, 199_990_000 + 64));
    assert_eq!(pages_small, pages_large, "a map's entries were not freed");
}

#[test]
fn prelude_names_a_program_defines_replace_only_what_uses_them() {
    // Its own `Node` and `Map` leave out the prelude's Map, but not `List`.
    let src = r#"
enum Tree { Leaf, Node(Tree, Int, Tree) }
struct Map { w: Int }
fn sum(t: Tree) -> Int = match t { Leaf => 0, Node(l, x, r) => sum(l) + x + sum(r) }
pub fn main() with Stdio {
  print(sum(Node(Leaf, 2, Node(Leaf, 3, Leaf))))
  print(Map { w: 4 }.w)
  print("${[1, 2, 3].to_list().len()} ${[1, 2].to_list()}")
}
"#;
    assert_eq!(lines(src), ["5", "4", "3 [1, 2]"]);
}

#[test]
fn example_words() {
    assert_eq!(
        lines(&example("words")),
        [
            "8 words: {and: 2, bat: 1, cat: 1, hat: 1, mat: 1, on: 1, sat: 1, the: 4}",
            "the: Some(4), dog: None",
            "{1: [bat, cat, hat, mat, on, sat], 2: [and], 4: [the]}",
            "most frequent: the (4 times)",
            "[bat, cat, hat, mat, on, sat] (still 8 in the first map)",
        ]
    );
}

#[test]
fn tuples() {
    let src = r#"
fn divmod(a: Int, b: Int) -> (Int, Int) = (a / b, a % b)
fn swap[A, B](p: (A, B)) -> (B, A) = match p { (a, b) => (b, a) }
pub fn main() with Stdio {
  let (q, r) = divmod(17, 5)
  print("${q} ${r}")
  let p = (("x", 1), 2.5, true)
  print("${p} ${p.0.1} ${p.1} ${swap((1, "one"))}")
  print("${(1, 2) == (1, 2)} ${(1, "b") < (1, "c")} ${(2, "a") < (1, "z")}")
  print(match (q > 2, r) {
    (true, 0) => "a"
    (true, _) => "b"
    (false, _) => "c"
  })
  let m = Map.from_list([("b", 2), ("a", 1), ("b", 3)].to_list())
  print("${m} ${m.entries()}")
  print("${[1, 2, 3].to_list().zip(["x", "y"].to_list())} ${["p", "q"].to_list().enumerate()}")
  let ((a, b), c) = ((1, 2), 3)
  print(a + b + c)
}
"#;
    assert_eq!(
        lines(src),
        [
            "3 2",
            "((x, 1), 2.5, true) 1 2.5 (one, 1)",
            "true true false",
            "b",
            "{a: 1, b: 3} [(a, 1), (b, 3)]",
            "[(1, x), (2, y)] [(0, p), (1, q)]",
            "6",
        ]
    );
}

#[test]
fn tuple_errors() {
    let err = compile_err("fn f() -> (Int, String) = 1");
    assert!(err.contains("expected (Int, String), found Int"), "{err}");
    let err = compile_err("fn f(p: (Int, Int)) -> Int = p.2");
    assert!(
        err.contains("a tuple of type (Int, Int) has the fields 0 to 1, not '2'"),
        "{err}"
    );
    let err = compile_err("fn f() -> Int { let (a, b, c) = (1, 2); a }");
    assert!(
        err.contains("a pattern for a tuple of 3 elements, but the value has type (Int, Int)"),
        "{err}"
    );
    let err = compile_err("fn f() = (1, 2, 3, 4, 5, 6, 7)");
    assert!(err.contains("a tuple has at most 6 elements"), "{err}");
}

#[test]
fn for_loops_over_lists_maps_and_ranges() {
    let src = r#"
fn first_big(xs: List[Int]) -> Int {
  for x in xs {
    if x > 2 { return x }
  }
  -1
}
pub fn main() with Stdio {
  var sum = 0
  for i in 0..10 {
    sum = sum + i
  }
  print(sum)
  var pairs = ""
  for i in 1..=3 {
    for j in i..=3 {
      pairs = pairs + "${i}${j} "
    }
  }
  print(pairs)
  for (i, w) in ["a", "b"].to_list().enumerate() {
    print("${i}: ${w}")
  }
  for (k, v) in Map.new().insert("y", 2).insert("x", 1) {
    print("${k}=${v}")
  }
  for _ in 0..2 {
    print("hi")
  }
  for ((a, b), c) in [((1, 2), 3)].to_list() {
    print(a + b + c)
  }
  print("${first_big([1, 5, 3].to_list())} ${first_big([1].to_list())}")
  let r = 2..5
  print("${r} ${r.len()} ${r.contains(4)} ${r.contains(5)} ${r.to_list()} ${(5..2).len()} ${(5..2).is_empty()}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "45",
            "11 12 13 22 23 33 ",
            "0: a",
            "1: b",
            "x=1",
            "y=2",
            "hi",
            "hi",
            "6",
            "5 -1",
            "2..5 3 true false [2, 3, 4] 0 true",
        ]
    );
    // Over a channel, a tuple pattern takes each value apart.
    let src = r#"
fn produce(ch: Chan[(Int, String)]) with Spawn {
  let _ = ch.send((1, "a"))
  let _ = ch.send((2, "b"))
  ch.close()
}
pub fn main() with Stdio, Spawn {
  let ch = chan(4)
  school {
    spawn produce(ch)
    for (n, s) in ch {
      print("${n}${s}")
    }
  }
}
"#;
    assert_eq!(lines(src), ["1a", "2b"]);
}

#[test]
fn for_loops_free_what_they_walk() {
    let src = r#"
pub fn churn(n: Int) -> Int {
  var total = 0
  for round in 0..n {
    let xs = (0..20).to_list().map(fn(x: Int) -> String { "${x}" })
    for (i, s) in xs.enumerate() {
      total = total + i + s.len()
    }
    total = total + round % 2
  }
  total
}
"#;
    let wasm = wasm(src);
    let (small, pages_small) = run_and_measure(&wasm, "churn", 10);
    let (large, pages_large) = run_and_measure(&wasm, "churn", 5_000);
    assert_eq!((small, large), (10 * 220 + 5, 5_000 * 220 + 2_500));
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
}

#[test]
fn for_errors() {
    let err = compile_err("fn f(xs: List[Option[Int]]) { for Some(x) in xs { } }");
    assert!(
        err.contains("a `for` pattern must match every element"),
        "{err}"
    );
    let err = compile_err("fn f() { for (a, b) in [1].to_list() { } }");
    assert!(
        err.contains("a pattern for a tuple of 2 elements, but the value has type Int"),
        "{err}"
    );
}

#[test]
fn break_and_continue() {
    let src = r#"
fn first_neg(xs: List[Int]) -> Option[Int] {
  var found = None
  for x in xs {
    if x < 0 {
      found = Some(x)
      break
    }
  }
  found
}
pub fn main() with Stdio {
  var s = 0
  for i in 0..100 {
    if i % 2 == 0 { continue }
    if i > 10 { break }
    s = s + i
  }
  print(s)
  print("${first_neg([3, -2, -5].to_list())} ${first_neg([1].to_list())}")
  var n = 0
  while true {
    n = n + 1
    match n {
      5 => break
      _ => continue
    }
  }
  print(n)
  let words = ["a", "bb", "ccc", "dd"].to_list()
  var out = ""
  for (i, w) in words.enumerate() {
    for c in w.chars() {
      if c == 'c' { break }
      out = out + "${c}"
    }
    if i == 2 { continue }
    out = out + "|"
  }
  print(out)
  let m = Map.new().insert(1, "x").insert(2, "y").insert(3, "z")
  for (k, v) in m {
    if k == 2 { continue }
    print("${k}${v}")
  }
}
"#;
    assert_eq!(
        lines(src),
        ["25", "Some(-2) None", "5", "a|bb|dd|", "1x", "3z"]
    );
}

#[test]
fn break_keeps_what_is_used_after_the_loop() {
    // `ys = xs` and the scrutinee `zs` are not last uses: `break` leads to
    // the reads after the loop. A break in an arm that could reuse its
    // scrutinee gives the memory back.
    let src = r#"
fn total(xs: List[Int]) -> Int = xs.fold(0, fn(a: Int, x: Int) -> Int { a + x })
fn bump(xs: List[Int]) -> List[Int] = match xs {
  Nil => Nil
  Cons(h, t) => Cons(h + 1, t)
}
pub fn main() with Stdio {
  let xs = [1, 2, 3].to_list()
  var i = 0
  while i < 3 {
    i = i + 1
    if i == 2 {
      let ys = xs
      print(total(ys))
      break
    }
  }
  print(total(xs))
  // A break inside an arm that could reuse the scrutinee's memory.
  var zs = [5, 6].to_list()
  var k = 0
  while k < 4 {
    k = k + 1
    zs = match zs {
      Nil => Nil
      Cons(h, t) => {
        if h > 6 { break }
        Cons(h + 1, t)
      }
    }
  }
  print("${zs} ${k}")
}
"#;
    assert_eq!(lines(src), ["6", "6", "[7, 6] 3"]);
    let src = r#"
pub fn churn(n: Int) -> Int {
  var total = 0
  for round in 0..n {
    var xs = (0..8).to_list()
    while true {
      xs = match xs {
        Nil => break
        Cons(h, t) => {
          if h == 5 { break }
          if h % 2 == 0 { total = total + h }
          Cons(h, t).reverse().reverse()
        }
      }
      xs = match xs { Nil => Nil, Cons(_, t) => t }
    }
    total = total + round % 2
  }
  total
}
"#;
    let wasm = wasm(src);
    let (small, pages_small) = run_and_measure(&wasm, "churn", 10);
    let (large, pages_large) = run_and_measure(&wasm, "churn", 5_000);
    assert_eq!((small, large), (10 * 6 + 5, 5_000 * 6 + 2_500));
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
}

#[test]
fn break_and_continue_errors() {
    let err = compile_err("fn f() { break }");
    assert!(err.contains("`break` outside a loop"), "{err}");
    // A closure's body is a function of its own.
    let err = compile_err("fn f() { while true { let g = fn() { continue } } }");
    assert!(err.contains("`continue` outside a loop"), "{err}");
    let err = compile_err("fn f() with Spawn { while true { school { break } } }");
    assert!(
        err.contains("`break` cannot leave a `school` block"),
        "{err}"
    );
}

// The prelude's `ensures` are trusted by the verifier and not compiled. CI
// runs this test with `AYU_CHECK_PRELUDE=1`, which compiles them as checks,
// on the edge cases of each function.
#[test]
fn prelude_contracts_hold() {
    let src = r#"
fn get(xs: List[Int], i: Int) -> Int = match xs.get(i) {
  Some(v) => v,
  None => -1,
}

fn at(a: Array[Int], i: Int) -> Int = match a.get(i) {
  Some(v) => v,
  None => -1,
}

fn byte(b: Bytes, i: Int) -> Int = match b.get(i) {
  Some(v) => v,
  None => -1,
}

fn fits(o: Option[Int]) -> Int = match o {
  Some(_) => 1,
  None => 0,
}

pub fn main() -> Int {
  let none: List[Int] = Nil
  let xs = [3, 1, 2].to_list()
  var n = 0
  n = n + xs.reverse().len() + none.reverse().len()
  n = n + get(xs, 0) + get(xs, 2) + get(xs, 3) + get(xs, -1) + get(none, 0)
  n = n + xs.map(fn(x: Int) -> Int { x * 2 }).len() + none.map(fn(x: Int) -> Int { x }).len()
  n = n + xs.append(4).len() + none.append(1).len()
  n = n + xs.filter(fn(x: Int) -> Bool { x > 1 }).len() + none.filter(fn(x: Int) -> Bool { true }).len()
  n = n + xs.zip([true].to_list()).len() + [1].to_list().zip(xs).len() + xs.zip(none).len()
  n = n + xs.enumerate().len() + none.enumerate().len()
  n = n + "a,b,,c".split(",").len() + "".split(",").len() + "ab".split("").len()
  n = n + "añ🐟".chars().len() + "".chars().len()
  let a = [5, 6]
  let empty: Array[Int] = Array.new()
  n = n + a.len() + at(a, 1) + at(a, 2) + at(a, -1)
  n = n + a.set(0, 9).len() + a.push(7).len() + a.pop().len() + empty.pop().len()
  n = n + Array.filled(3, 0).len() + Array.filled(-2, 0).len()
  n = n + a.map(fn(x: Int) -> Int { x }).len() + a.to_list().len() + empty.to_list().len()
  let b = "ab".to_bytes()
  n = n + byte(b, 1) + byte(b, 2) + Bytes.filled(2, 7).len() + Bytes.filled(-1, 7).len()
  n = n + b.subbytes(1, 9).len() + b.subbytes(2, 1).len() + b.concat(b).len() + b.to_list().len()
  let max = 9223372036854775807
  let min = -max - 1
  n = n + fits(max.checked_add(1)) + fits(min.checked_add(-1)) + fits(1.checked_add(2))
  n = n + fits(min.checked_sub(1)) + fits(max.checked_sub(-1)) + fits(5.checked_sub(3))
  n = n + fits(max.checked_mul(2)) + fits((-1).checked_mul(min)) + fits(0.checked_mul(min))
  n = n + fits((-1).checked_mul(5)) + fits(3.checked_mul(-4))
  n
}
"#;
    // reverse 3, get 3 + 2 - 3, map 3, append 5, filter 2, zip 2, enumerate 3,
    // split 4 + 1 + 1, chars 3; arrays: to_array and get 2 + 6 - 1 - 1, set,
    // push and pop 2 + 3 + 1 + 0, filled 3 + 0, map and to_list 2 + 2 + 0;
    // bytes: get 98 - 1, filled 2 + 0, subbytes 1 + 0, concat 4, to_list 2;
    // checked arithmetic: 1 + 1 + 3 that fit
    assert_eq!(call(src, "main", &[]), Some(29 + 19 + 106 + 5));
}

#[test]
fn arrays() {
    let src = "
pub fn main() with Stdio {
  var a: Array[Int] = Array.new()
  for i in 0..5 {
    a = a.push(i * i)
  }
  let b = a
  let c = a.set(0, -1)
  print(\"${a} ${b} ${c}\")
  print(\"${a.get(4)} ${a.get(5)} ${a.get(-1)} ${a.last()} ${Array.filled(0, 1).pop().len()}\")
  var sum = 0
  for x in c {
    sum = sum + x
  }
  print(sum)
  let words = [\"a\", \"bb\"]
  print(\"${words.map(fn(w: String) -> Int { w.len() })} ${words.push(\"c\").to_list()} ${words == [\"a\", \"bb\"]}\")
}";
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "[0, 1, 4, 9, 16] [0, 1, 4, 9, 16] [-1, 1, 4, 9, 16]",
            "Some(16) None None Some(16) 0",
            "29",
            "[1, 2] [a, bb, c] true"
        ]
    );
    // An index out of range fails `at`'s contract.
    let err = run(
        &wasm("pub fn f() -> Int = Array.filled(2, 7).at(2)"),
        "f",
        &[],
        false,
    )
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("precondition failed at 1:39: 'at' requires 0 <= index < len()"),
        "{err}"
    );
    let err = compile_err("pub fn f() -> Int = Array.filled(2, 7).raw_get(0)");
    assert!(err.contains("has no method 'raw_get'"), "{err}");
}

#[test]
fn arrays_count_references_and_update_in_place() {
    let wasm = wasm(&std::fs::read_to_string("tests/data/arrays.ayu").unwrap());
    let (small, pages_small) = run_and_measure(&wasm, "churn", 10);
    let (_, pages_large) = run_and_measure(&wasm, "churn", 3_000);
    // Each round: the changed words (50 - 2 + 7 - 3 - 3), the shared ones
    // (50), the grid (3), the shared row (20), and 18 and 20 again.
    assert_eq!(small, 10 * (49 + 50 + 3 + 20 + 18 + 20));
    assert_eq!(pages_small, pages_large, "memory grew with the rounds");
    // 400,000 `set`s on an array of 200,000, some as `a.set(j, a.at(j) * 2)`:
    // in place they take a fraction of a second; copying 80 billion
    // elements would take minutes.
    let start = std::time::Instant::now();
    let (n, _) = run_and_measure(&wasm, "fill", 200_000);
    assert_eq!(n, 2 * 199_999 + 200_000);
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

#[test]
fn arrays_shared_across_threads() {
    // Tasks change their own copies of a shared array of strings while the
    // parent keeps reading it: counts change atomically, and the elements
    // outlive every copy.
    let src = r#"
fn change(a: Array[String], k: Int) -> Int {
  var b = a
  var i = 0
  while i < 50 {
    b = b.set(i % b.len(), "t${k}-${i}").push("x")
    i = i + 1
  }
  b.fold(0, fn(n: Int, s: String) -> Int { n + s.len() })
}

pub fn stress(rounds: Int) -> Int with Spawn {
  var total = 0
  var r = 0
  while r < rounds {
    let a = Array.filled(8, "shared")
    let t1 = spawn change(a, 1)
    let t2 = spawn change(a, 2)
    total = total + a.fold(0, fn(n: Int, s: String) -> Int { n + s.len() })
    total = total + t1.join().unwrap_or(0) + t2.join().unwrap_or(0)
    r = r + 1
  }
  total
}
"#;
    let wasm = wasm(src);
    let pages = |rounds: i64| {
        let (result, host) = run(&wasm, "stress", &[rounds], false).unwrap();
        (result.unwrap(), host.memory_pages)
    };
    let (one, _) = pages(1);
    let (small, pages_small) = pages(5);
    let (large, pages_large) = pages(300);
    assert_eq!((small, large), (5 * one, 300 * one));
    assert_eq!(pages_small, pages_large, "memory grew with the rounds");
}

#[test]
fn profile_reports_what_lint_findings_cost() {
    let dir = std::env::temp_dir().join(format!("ayu-perf-hints-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let main = dir.join("main.ayu");
    std::fs::write(
        &main,
        "\
fn sum(xs: List[Int]) -> Int {
  var total = 0
  var i = 0
  while i < xs.len() {
    total = total + i
    i = i + 1
  }
  total
}

pub fn main() with Stdio { print(sum((0..2000).to_list())) }
",
    )
    .unwrap();
    let folded = dir.join("profile.folded");
    let (ok, _, err) = ayu_cli(&[
        "run",
        main.to_str().unwrap(),
        &format!("--profile={}", folded.display()),
    ]);
    assert!(ok, "{err}");
    assert!(err.contains("performance hints"), "{err}");
    assert!(
        err.contains("main.ayu:4:15: [L0007 quadratic-loop] 'list_len' ran 2001 times inside 1 call of 'sum' (at most 2001 in one)"),
        "{err}"
    );
    assert!(err.contains("compute it once before the loop"), "{err}");
}

#[test]
fn bytes() {
    let src = r#"
fn show(o: Option[String]) -> String = match o {
  Some(s) => "Some(${s})",
  None => "None",
}

pub fn main() with Stdio {
  let b = "héllo, 鮎🐟".to_bytes()
  print("${b.len()} ${b.subbytes(0, 3)} ${b.subbytes(-5, 1)} ${b.subbytes(20, 30).len()}")
  print("${show(b.decode_utf8())} ${show(b.subbytes(0, 2).decode_utf8())}")
  var c = Bytes.new()
  for x in "abc".to_bytes() {
    c = c.push(x + 1)
  }
  let d = c
  c = c.set(0, 65)
  print("${show(c.decode_utf8())} ${show(d.decode_utf8())} ${c == "Acd".to_bytes()}")
  print("${c.get(5)} ${c.get(1)} ${c.at(2)} ${Bytes.filled(2, 255)} ${c.to_list().len()}")
  print("${show(c.concat("!".to_bytes()).pop().decode_utf8())} ${c.fold(0, fn(a: Int, x: Int) -> Int { a + x })}")
  // Not UTF-8: overlong, a surrogate, a lone continuation, cut short, too large.
  let bad = [[192, 128].to_list(), [237, 160, 128].to_list(), [128].to_list(), [226, 130].to_list(), [244, 144, 128, 128].to_list()].to_list()
  for xs in bad {
    var e = Bytes.new()
    for x in xs {
      e = e.push(x)
    }
    print(show(e.decode_utf8()))
  }
}
"#;
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "15 [104, 195, 169] [104] 0",
            "Some(héllo, 鮎🐟) None",
            "Some(Acd) Some(bcd) true",
            "None Some(99) 100 [255, 255] 3",
            "Some(Acd) 264",
            "None",
            "None",
            "None",
            "None",
            "None",
        ]
    );
    // A value that is not a byte fails `set` or `push`; an index out of
    // range fails `at`.
    for (body, want) in [
        (
            "Bytes.filled(2, 0).set(0, 256).len()",
            "'set' requires 0 <= index < len() && 0 <= byte <= 255",
        ),
        (
            "Bytes.new().push(-1).len()",
            "'push' requires 0 <= byte <= 255",
        ),
        (
            "\"ab\".to_bytes().at(2)",
            "'at' requires 0 <= index < len()",
        ),
    ] {
        let err = run(
            &wasm(&format!("pub fn f() -> Int = {body}")),
            "f",
            &[],
            false,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains(want), "{body}: {err}");
    }
}

#[test]
fn bytes_count_references_and_update_in_place() {
    let src = "
pub fn churn(rounds: Int) -> Int {
  var sum = 0
  var r = 0
  while r < rounds {
    var b = \"some text, ${r}\".to_bytes()
    let kept = b
    b = b.set(0, 83).push(33).concat(kept)
    sum = sum + b.len() + kept.subbytes(1, 4).len()
    sum = sum + match b.decode_utf8() {
      Some(s) => s.len(),
      None => 0,
    }
    r = r + 1
  }
  sum
}

pub fn fill(n: Int) -> Int {
  var b = Bytes.filled(n, 0)
  var i = 0
  while i < n {
    b = b.set(i, (b.at(i) + i) % 256)
    i = i + 1
  }
  b.at(n - 1) + b.len()
}
";
    let wasm = wasm(src);
    let (_, pages_small) = run_and_measure(&wasm, "churn", 10);
    let (_, pages_large) = run_and_measure(&wasm, "churn", 3_000);
    assert_eq!(pages_small, pages_large, "memory grew with the rounds");
    let start = std::time::Instant::now();
    let (n, _) = run_and_measure(&wasm, "fill", 300_000);
    assert_eq!(n, 299_999 % 256 + 300_000);
    // In place it is a moment; copying 300 KB for each of 300,000 `set`s
    // would take minutes. The bound leaves room for a loaded machine.
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

#[test]
fn method_errors_list_every_method() {
    // The lists come from the compiler's table and the prelude, so a prelude
    // method (`round`, `sin`, `to_char`, `decode_utf8`) is listed with the rest.
    for (body, want) in [
        (
            "1.5.foo()",
            "it has to_int(), floor(), ceil(), trunc(), sqrt(), abs(), min(y), max(y), to_radians(), to_degrees(), round(), sin(), cos(), tan(), asin(), acos(), atan(), atan2(x), exp(), ln(), log10(), log2(), pow(y), rem(y) and to_string()",
        ),
        (
            "1.foo()",
            "it has to_float(), wrapping_add(b), wrapping_sub(b), wrapping_mul(b), wrapping_neg(), bit_and(b), bit_or(b), bit_xor(b), bit_not(), shift_left(n), shift_right(n), shift_right_unsigned(n), count_ones(), leading_zeros(), trailing_zeros(), abs(), checked_add(b), checked_sub(b), checked_mul(b), to_char() and to_string()",
        ),
        (
            "\"a\".to_bytes().foo()",
            "pop(), get(i), is_empty(), subbytes(from, to), concat(other), fold(init, f), to_list() and decode_utf8()",
        ),
        (
            "[1].to_list().foo()",
            "to_array(), find(f), contains(x) and join(sep)",
        ),
        // The names these two had: `slice` is kept for a part of an array
        // that is not copied.
        (
            "\"abc\".slice(0, 1)",
            "type String has no method 'slice'; it is `substring(from, to)` now",
        ),
        (
            "\"abc\".to_bytes().slice(0, 1)",
            "type Bytes has no method 'slice'; it is `subbytes(from, to)` now",
        ),
    ] {
        let err = compile_err(&format!("pub fn f() -> Int {{\n  let x = {body}\n  0\n}}"));
        assert!(err.contains(want), "{body}: {err}");
    }
    // The prelude's helpers are not methods.
    for body in [
        "1.5.scale(2)",
        "1.5.zeros()",
        "Array.filled(1, 0).filled(2, 0)",
    ] {
        let err = compile_err(&format!("pub fn f() -> Int {{\n  let x = {body}\n  0\n}}"));
        assert!(err.contains("has no method"), "{body}: {err}");
    }
    // Nor are the primitives only the prelude may call.
    let err = compile_err("pub fn f() -> Int = \"ab\".to_bytes().raw_get(0)");
    assert!(err.contains("has no method 'raw_get'"), "{err}");
}

#[test]
fn trait_functions_on_type_parameters() {
    // A trait's function without `self`, called on a type parameter, on
    // `Self` in a default, and on a named type through the default.
    let src = "
trait Make {
  fn make(n: Int) -> Self
  fn twice(n: Int) -> Self = Self.make(n * 2)
}

struct Box { v: Int }

impl Make for Box {
  fn make(n: Int) -> Box = Box { v: n }
}

impl Make for Int {
  fn make(n: Int) -> Int = n + 100
}

fn build[T: Make](n: Int) -> T = T.make(n)

fn both[T: Make](n: Int) -> List[T] = [T.make(n), T.twice(n)].to_list()

pub fn main() with Stdio {
  let b: Box = build(1)
  let i: Int = build(2)
  let xs: List[Box] = both(3)
  let ys: List[Int] = both(4)
  print(\"${b.v} ${i} ${xs.map(fn(x: Box) -> Int { x.v })} ${ys} ${Box.twice(5).v}\")
}
";
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["1 102 [3, 6] [104, 108] 10"]);
    let err =
        compile_err("trait Make {\n  fn make(n: Int) -> Self\n}\nfn f[T](n: Int) -> T = T.make(n)");
    assert!(
        err.contains("type parameter T has no function 'make'; to call it, bound the type parameter: `[T: Make]`"),
        "{err}"
    );
}

#[test]
fn option_result_and_find() {
    let src = r#"
fn parse(s: String) -> Result[Int, String] = match s.to_int() {
  Some(n) => Ok(n),
  None => Err("not a number: ${s}"),
}

pub fn main() with Stdio {
  let xs = [3, 8, 5, 12].to_list()
  print("${xs.find(fn(x: Int) -> Bool { x > 4 })} ${xs.find(fn(x: Int) -> Bool { x > 99 })}")
  let o: Option[Int] = None
  print("${Some(1).unwrap_or(9)} ${o.unwrap_or(9)} ${o.is_none()} ${Some(2).is_some()} ${Some(2).map(fn(x: Int) -> Int { x * 10 })}")
  print("${o.ok_or("missing")} ${parse("7").ok()} ${parse("x").err()} ${parse("x").unwrap_or(0)}")
  print("${parse("4").map(fn(n: Int) -> Int { n + 1 })} ${parse("q").map_err(fn(e: String) -> Int { e.len() })} ${parse("1").is_ok()} ${parse("z").is_err()}")
  print("\u{1F41F} caf\u{e9} \u{41}")
}
"#;
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "Some(8) None",
            "1 9 true true Some(20)",
            "Err(missing) Some(7) Some(not a number: x) 0",
            "Ok(5) Err(15) true true",
            "🐟 café A",
        ]
    );
    // A program's own method of the same name comes first.
    let src = "impl[T] Option[T] {\n  fn is_some(self) -> Bool = false\n}\npub fn f() -> Bool = Some(1).is_some()";
    assert_eq!(call(src, "f", &[]), Some(0));
}

/// A program's own `Range` or `List` is what its own names mean; the
/// prelude's functions and imported packages keep the prelude's.
#[test]
fn a_program_may_define_names_the_prelude_has() {
    // `to_array` walks the list with `for`, and the prelude's `Range`
    // stays for it.
    let src = r#"
enum Range { A, B }
fn size(r: Range) -> Int = match r { A => 1, B => 2 }
pub fn f() -> Int {
  let m: Map[String, Int] = Map.new().insert("a", 10)
  var t = 0
  for (_, v) in m {
    t = t + v
  }
  t + [1, 2, 3].len() + size(B)
}
"#;
    assert_eq!(call(src, "f", &[]), Some(15));

    let dir = std::env::temp_dir().join(format!("ayu-own-names-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("lib")).unwrap();
    std::fs::write(
        dir.join("ayu.toml"),
        "[package]\nname = \"t\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("lib/lib.ayu"),
        r#"
pub fn total(n: Int) -> Int {
  var t = 0
  for i in 0..n {
    t = t + i
  }
  for x in [10, 20] {
    t = t + x
  }
  let r: Range = 0..3
  t + r.len() + [1, 2, 3].len()
}
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("main.ayu"),
        r#"
import "lib"

enum Range { A, B }
enum List { Nil, Cons(Int, List) }

pub fn main() with Stdio {
  print(lib.total(4))
  print(match Cons(1, Nil) { Cons(n, _) => n, Nil => 0 })
}
"#,
    )
    .unwrap();
    let (ok, out, err) = ayu_cli(&["run", dir.join("main.ayu").to_str().unwrap()]);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok, "{err}");
    // 0 + 1 + 2 + 3, 10 + 20, 3 and 3.
    assert_eq!(out, "42\n1\n");
}

#[test]
fn only_what_can_run_is_compiled() {
    // `std/http`'s server needs Net and Spawn; calling its pure functions
    // does not bring them in.
    let src = "import \"std/http\"\npub fn main() with Stdio { print(\"${http.text(200, \"x\").status}\") }\n";
    let program = ayu::check(src).unwrap();
    let wasm = ayu::generate(&program);
    assert_eq!(
        imports(&wasm)
            .into_iter()
            .filter(|(m, _)| m != "ayu:trace")
            .collect::<Vec<_>>(),
        [pair("ayu:stdio", "print_str")]
    );
    let report = ayu::caps::report(&program);
    assert!(report.contains("never called"), "{report}");
    assert!(!report.contains("ayu:net"), "{report}");
    assert_eq!(printed(src), vec![ayu::runtime::Value::Str("200".into())]);
    // A private function nothing calls is not compiled either, but is checked.
    let unused = "fn spare() with Stdio { print(1) }\npub fn main() -> Int = 1\n";
    let wasm = wasm_no_trace(unused);
    assert!(imports(&wasm).is_empty(), "{:?}", imports(&wasm));
    assert!(ayu::check("fn spare() -> Int = true\npub fn main() -> Int = 1\n").is_err());
}

/// A server does not wait for ever: a head or a body that comes too slowly is
/// answered 408, and a request that comes in pieces within the time is served.
#[test]
fn a_server_gives_up_on_a_slow_request() {
    use std::io::{Read, Write};
    let dir = std::env::temp_dir().join(format!("ayu-slow-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let server = dir.join("server.ayu");
    std::fs::write(
        &server,
        "import \"std/http\"\n\
         fn app(req: http.Request) -> http.Response = http.text(200, \"got ${req.body.len()}\\n\")\n\
         pub fn main() with Net, Spawn, Stdio {\n  match http.server().on(\"127.0.0.1\", port: 0).head_timeout(Duration.s(1)).body_timeout(Duration.s(1)).stop_after(3).run(app) {\n    Ok(_) => print(\"stopped\")\n    Err(e) => print(\"error: \" + e)\n  }\n}\n",
    )
    .unwrap();
    let mut child = Spawned::new(&mut ayu_run(&server));
    let port = child.port();
    // What the server answers to a request sent in two pieces, the second
    // (if any) a little later.
    let talk = |first: &str, later: Option<&str>| {
        let mut conn = connect(port);
        conn.write_all(first.as_bytes()).unwrap();
        if let Some(rest) = later {
            std::thread::sleep(std::time::Duration::from_millis(50));
            conn.write_all(rest.as_bytes()).unwrap();
        }
        let mut response = String::new();
        conn.read_to_string(&mut response).unwrap();
        response
    };
    let slow_head = talk("GET / HTTP/1.1\r\nHost", None);
    assert!(
        slow_head.starts_with("HTTP/1.1 408 Request Timeout\r\n")
            && slow_head.ends_with("the request's head took too long\n"),
        "{slow_head}"
    );
    let slow_body = talk(
        "POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 10\r\n\r\nabc",
        None,
    );
    assert!(
        slow_body.starts_with("HTTP/1.1 408 ")
            && slow_body.ends_with("the request's body took too long\n"),
        "{slow_body}"
    );
    let in_pieces = talk(
        "POST / HTTP/1.1\r\nHost: x\r\nContent-Le",
        Some("ngth: 3\r\n\r\nabc"),
    );
    assert!(
        in_pieces.starts_with("HTTP/1.1 200 OK\r\n") && in_pieces.ends_with("got 3\n"),
        "{in_pieces}"
    );
    let out = child.wait_with_output().unwrap();
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("stopped"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A server has no more connections at one time than it was told: one more
/// is answered 503, and a place is free again once a connection is closed.
#[test]
fn a_server_turns_away_connections_beyond_its_limit() {
    use std::io::{Read, Write};
    let dir = std::env::temp_dir().join(format!("ayu-full-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let server = dir.join("server.ayu");
    std::fs::write(
        &server,
        "import \"std/http\"\n\
         fn slow(req: http.Request) -> http.Response with Clock {\n  let _ = sleep(Duration.ms(600))\n  http.text(200, \"done\\n\")\n}\n\
         pub fn main() with Net, Spawn, Clock, Stdio {\n  match http.server().on(\"127.0.0.1\", port: 0).max_connections(1).stop_after(3).run(slow) {\n    Ok(_) => print(\"stopped\")\n    Err(e) => print(\"error: \" + e)\n  }\n}\n",
    )
    .unwrap();
    let mut child = Spawned::new(&mut ayu_run(&server));
    let port = child.port();
    let ask = || {
        let mut conn = connect(port);
        conn.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
            .unwrap();
        conn
    };
    let answer = |mut conn: std::net::TcpStream| {
        let mut response = String::new();
        conn.read_to_string(&mut response).unwrap();
        response
    };
    // The first is still being answered when the second comes.
    let first = ask();
    std::thread::sleep(std::time::Duration::from_millis(150));
    let second = answer(ask());
    assert!(
        second.starts_with("HTTP/1.1 503 Service Unavailable\r\n")
            && second.contains("Retry-After: 1\r\n")
            && second.ends_with("the server has too many connections\n"),
        "{second}"
    );
    let first = answer(first);
    assert!(first.starts_with("HTTP/1.1 200 OK\r\n"), "{first}");
    // Its place is free once it is closed.
    std::thread::sleep(std::time::Duration::from_millis(150));
    let third = answer(ask());
    assert!(third.starts_with("HTTP/1.1 200 OK\r\n"), "{third}");
    let out = child.wait_with_output().unwrap();
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("stopped"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A connection carries its requests one after another, those sent ahead of
/// their responses too, and is closed when asked, and when it is idle.
#[test]
fn a_connection_carries_more_than_one_request() {
    use std::io::{Read, Write};
    let dir = std::env::temp_dir().join(format!("ayu-keep-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let server = dir.join("server.ayu");
    std::fs::write(
        &server,
        "import \"std/http\"\n\
         fn app(req: http.Request) -> http.Response = http.text(200, \"${req.method} ${req.path} ${req.body.len()}\\n\")\n\
         pub fn main() with Net, Spawn, Stdio {\n  match http.server().on(\"127.0.0.1\", port: 0).idle_timeout(Duration.s(3)).stop_after(5).run(app) {\n    Ok(_) => print(\"stopped\")\n    Err(e) => print(\"error: \" + e)\n  }\n}\n",
    )
    .unwrap();
    let mut child = Spawned::new(&mut ayu_run(&server));
    let port = child.port();
    // What comes back for requests sent in pieces, each after a wait, up to
    // the connection's close; and how long that took.
    let talk = |pieces: &[(u64, &str)]| {
        let mut conn = connect(port);
        let start = std::time::Instant::now();
        for (wait, piece) in pieces {
            std::thread::sleep(std::time::Duration::from_millis(*wait));
            conn.write_all(piece.as_bytes()).unwrap();
        }
        let mut response = String::new();
        conn.read_to_string(&mut response).unwrap();
        (response, start.elapsed().as_millis())
    };
    let bodies = |response: &str| -> Vec<String> {
        response
            .lines()
            .filter(|l| l.contains(" /"))
            .map(str::to_string)
            .collect()
    };
    // Two requests, the second after the first's response; then nothing, and
    // the server closes the connection once it was idle for its time.
    let (two, took) = talk(&[
        (0, "GET /a HTTP/1.1\r\nHost: x\r\n\r\n"),
        (
            150,
            "POST /b HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\n\r\nabc",
        ),
    ]);
    assert_eq!(bodies(&two), ["GET /a 0", "POST /b 3"], "{two}");
    assert!(!two.contains("Connection: close"), "{two}");
    assert!((3000..15000).contains(&took), "closed after {took}ms");
    // Three sent at once: answered in order, and closed when the last asks.
    let (piped, took) = talk(&[(
        0,
        "POST /a HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\n\r\nhiGET /b HTTP/1.1\r\nHost: x\r\n\r\nGET /c HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    )]);
    assert_eq!(
        bodies(&piped),
        ["POST /a 2", "GET /b 0", "GET /c 0"],
        "{piped}"
    );
    assert_eq!(piped.matches("Connection: close").count(), 1, "{piped}");
    assert!(took < 2500, "closed after {took}ms");
    // A HEAD is answered with the head alone, and the connection goes on.
    let (head, _) = talk(&[(
        0,
        "HEAD /a HTTP/1.1\r\nHost: x\r\n\r\nGET /b HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    )]);
    assert!(
        head.contains("Content-Length: 10\r\n\r\nHTTP/1.1 200 OK\r\n")
            && head.ends_with("GET /b 0\n"),
        "{head}"
    );
    // What is refused ends the connection: the request after it is not read.
    let (refused, _) = talk(&[
        (0, "GET /a HTTP/1.1\r\nHost: x\r\n\r\n"),
        (100, "nonsense\r\n\r\nGET /b HTTP/1.1\r\nHost: x\r\n\r\n"),
    ]);
    assert!(
        refused.contains("GET /a 0") && !refused.contains("GET /b 0"),
        "{refused}"
    );
    assert!(refused.contains("HTTP/1.1 400 Bad Request"), "{refused}");
    // HTTP/1.0 is one request to a connection. (It is the last the server
    // takes: a server that is stopping closes after each response.)
    let (old, took) = talk(&[(0, "GET /a HTTP/1.0\r\n\r\n")]);
    assert!(
        old.contains("Connection: close") && took < 2500,
        "{old} {took}ms"
    );
    let out = child.wait_with_output().unwrap();
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("stopped"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// SIGTERM closes a server's listener: `http.serve` returns `Ok` once the
/// request in flight is answered, and the process exits normally. Without a
/// listener (a CLI), a signal ends the run at once with the shell's status.
#[cfg(unix)]
#[test]
fn a_signal_shuts_a_server_down_gracefully() {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    let dir = std::env::temp_dir().join(format!("ayu-shutdown-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let server = dir.join("server.ayu");
    std::fs::write(
        &server,
        "import \"std/http\"\n\
         fn slow(req: http.Request) -> http.Response with Clock, Stdio {\n  print(\"handling\")\n  let _ = sleep(Duration.ms(1000))\n  http.text(200, \"done\\n\")\n}\n\
         pub fn main() with Net, Spawn, Clock, Stdio {\n  match http.serve(0, slow) {\n    Ok(_) => print(\"stopped cleanly\")\n    Err(e) => print(\"error: \" + e)\n  }\n}\n",
    )
    .unwrap();
    // Waits until the handler has the request (it prints "handling"): a
    // signal sent before the server accepts the connection would close the
    // listener with the connection still in its queue. Returns the reader,
    // for the rest of stdout.
    let handling = |child: &mut std::process::Child| {
        let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        std::io::BufRead::read_line(&mut out, &mut line).unwrap();
        assert_eq!(line, "handling\n");
        out
    };
    let mut child = Spawned::new(&mut ayu_run(&server));
    let port = child.port();
    let kill = |signal: &str, pid: u32| {
        Command::new("kill")
            .args([signal, &pid.to_string()])
            .status()
            .unwrap();
    };
    let mut conn = connect(port);
    conn.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    let mut stdout = handling(&mut child);
    kill("-TERM", child.id());
    let mut response = String::new();
    conn.read_to_string(&mut response).unwrap();
    assert!(response.ends_with("done\n"), "{response}");
    let stdout = {
        let mut rest = String::new();
        stdout.read_to_string(&mut rest).unwrap();
        rest
    };
    let out = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stdout}{stderr}");
    assert!(stdout.contains("stopped cleanly"), "{stdout}{stderr}");
    assert!(stderr.contains("SIGTERM: stopping"), "{stderr}");

    // A request that does not finish within the grace period is cancelled:
    // its wait gives `Err("cancelled")`, and the server still stops cleanly.
    let stuck = dir.join("stuck.ayu");
    std::fs::write(
        &stuck,
        "import \"std/http\"\n\
         fn stuck(req: http.Request) -> http.Response with Clock, Stdio {\n  print(\"handling\")\n  match sleep(Duration.ms(60000)) {\n    Ok(_) => http.text(200, \"done\\n\")\n    Err(why) => http.text(503, \"${why}\\n\")\n  }\n}\n\
         pub fn main() with Net, Spawn, Clock, Stdio {\n  match http.serve(0, stuck) {\n    Ok(_) => print(\"stopped cleanly\")\n    Err(e) => print(\"error: \" + e)\n  }\n}\n",
    )
    .unwrap();
    // Its handler waits a minute whatever the signal: if the test fails
    // before the server stops, dropping `child` kills it.
    let mut child = Spawned::new(ayu_run(&stuck).env("AYU_GRACE_MS", "500"));
    let port = child.port();
    let mut conn = connect(port);
    conn.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    let mut stdout = handling(&mut child);
    let signalled = std::time::Instant::now();
    kill("-TERM", child.id());
    let mut response = String::new();
    conn.read_to_string(&mut response).unwrap();
    let took = signalled.elapsed();
    assert!(response.starts_with("HTTP/1.1 503"), "{response}");
    assert!(
        took >= std::time::Duration::from_millis(450) && took < std::time::Duration::from_secs(20),
        "{took:?}"
    );
    let stdout = {
        let mut rest = String::new();
        stdout.read_to_string(&mut rest).unwrap();
        rest
    };
    let out = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stdout}{stderr}");
    assert!(stdout.contains("stopped cleanly"), "{stdout}{stderr}");
    assert!(stderr.contains("the grace period is over"), "{stderr}");

    let cli = dir.join("cli.ayu");
    std::fs::write(
        &cli,
        "pub fn main() with Clock, Stdio {\n  print(\"started\")\n  let _ = sleep(Duration.ms(30000))\n}\n",
    )
    .unwrap();
    let mut child = Spawned::new(ayu_run(&cli).stderr(Stdio::inherit()));
    let mut first = [0u8; 7];
    child
        .stdout
        .as_mut()
        .unwrap()
        .read_exact(&mut first)
        .unwrap();
    kill("-INT", child.id());
    let status = child.wait().unwrap();
    assert_eq!(status.code(), Some(130));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `GET path` on localhost's `port`: the status and the body, or `None` if
/// nothing listens there.
fn http_get(port: u16, path: &str) -> Option<(u16, String)> {
    use std::io::{Read, Write};
    let mut conn = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
    conn.set_read_timeout(Some(std::time::Duration::from_secs(20)))
        .unwrap();
    write!(
        conn,
        "GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"
    )
    .ok()?;
    let mut response = String::new();
    conn.read_to_string(&mut response).ok()?;
    let status = response.get(9..12)?.parse().ok()?;
    let body = response.split_once("\r\n\r\n")?.1.to_string();
    Some((status, body))
}

/// A process a test started, its stderr read as it comes.
///
/// The servers the tests start listen on port 0, and `ayu run` says on stderr
/// which port the system gave them (`listening on 127.0.0.1:N`, and
/// `the admin server listens on port N` with `AYU_ADMIN_PORT=0`):
/// [`Spawned::port`] and [`Spawned::admin_port`] wait for those lines. So no
/// port is chosen before its server holds it, and tests running at the same
/// time, in other worktrees too, never share one.
///
/// Dropping it kills the process (SIGKILL, which a server stuck in a
/// handler cannot put off) and waits for it, so a test that fails or panics
/// leaves no server behind. `ayu run` starts no processes of its own (tasks
/// are threads), so there are no grandchildren to kill; the child stays in
/// the test's process group, so that ^C on `cargo test` stops it too.
struct Spawned {
    child: Option<std::process::Child>,
    /// What the process wrote to stderr so far, if it was piped.
    stderr: std::sync::Arc<std::sync::Mutex<String>>,
    reader: Option<std::thread::JoinHandle<()>>,
    /// The ports it reported: `(admin, port)`.
    ports: std::sync::mpsc::Receiver<(bool, u16)>,
    /// Those reported, not yet asked for.
    pending: Vec<(bool, u16)>,
}

impl Spawned {
    fn new(cmd: &mut std::process::Command) -> Spawned {
        let mut child = cmd.spawn().unwrap();
        let stderr = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let (tx, ports) = std::sync::mpsc::channel();
        let reader = child.stderr.take().map(|pipe| {
            let stderr = stderr.clone();
            std::thread::spawn(move || {
                use std::io::BufRead;
                let mut pipe = std::io::BufReader::new(pipe);
                let mut line = Vec::new();
                while pipe.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                    let text = String::from_utf8_lossy(&line).into_owned();
                    if let Some(port) = reported_port(&text, "listening on ", ':') {
                        let _ = tx.send((false, port));
                    }
                    if let Some(port) = reported_port(&text, "the admin server listens on ", ' ') {
                        let _ = tx.send((true, port));
                    }
                    stderr.lock().unwrap().push_str(&text);
                    line.clear();
                }
            })
        });
        Spawned {
            child: Some(child),
            stderr,
            reader,
            ports,
            pending: Vec::new(),
        }
    }

    /// The port the program listens on: the next one it reported.
    fn port(&mut self) -> u16 {
        self.reported(false)
    }

    /// The admin server's port (`AYU_ADMIN_PORT=0`).
    fn admin_port(&mut self) -> u16 {
        self.reported(true)
    }

    fn reported(&mut self, admin: bool) -> u16 {
        if let Some(i) = self.pending.iter().position(|p| p.0 == admin) {
            return self.pending.remove(i).1;
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            match self.ports.recv_timeout(left) {
                Ok((a, port)) if a == admin => return port,
                Ok(other) => self.pending.push(other),
                Err(why) => panic!(
                    "the server reported no port ({why}); its stderr:\n{}",
                    self.stderr.lock().unwrap()
                ),
            }
        }
    }

    /// Waits for the process to exit, and collects the rest of its output.
    fn wait_with_output(mut self) -> std::io::Result<std::process::Output> {
        let mut out = self.child.take().unwrap().wait_with_output()?;
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        out.stderr = std::mem::take(&mut *self.stderr.lock().unwrap()).into_bytes();
        Ok(out)
    }
}

/// The port in a line `ayu run` writes when the system chose it: the number
/// after the last `sep` following `prefix`.
fn reported_port(line: &str, prefix: &str, sep: char) -> Option<u16> {
    let rest = line.strip_prefix(prefix)?;
    let rest = rest.split(" (").next()?;
    rest.rsplit(sep).next()?.trim().parse().ok()
}

impl std::ops::Deref for Spawned {
    type Target = std::process::Child;
    fn deref(&self) -> &std::process::Child {
        self.child.as_ref().unwrap()
    }
}

impl std::ops::DerefMut for Spawned {
    fn deref_mut(&mut self) -> &mut std::process::Child {
        self.child.as_mut().unwrap()
    }
}

impl Drop for Spawned {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            // Not if it was waited for: its pid may be another's now.
            if let Ok(None) = child.try_wait() {
                let _ = child.kill();
            }
            let _ = child.wait();
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

/// A connection to `port` of 127.0.0.1, where a server listens.
fn connect(port: u16) -> std::net::TcpStream {
    std::net::TcpStream::connect(("127.0.0.1", port)).unwrap()
}

/// `ayu run` on `file`, with stdout and stderr piped and without the
/// variables of SPEC §12.9 that the test's environment may have set.
fn ayu_run(file: &std::path::Path) -> std::process::Command {
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ayu"));
    cmd.args(["run", file.to_str().unwrap()])
        .env_remove("AYU_ADMIN_PORT")
        .env_remove("AYU_DRAIN_MS")
        .env_remove("AYU_GRACE_MS")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

/// Starts `ayu run` on `file` with `env`, and waits until it listens: the
/// process, and the port.
fn start_server(file: &std::path::Path, env: &[(&str, &str)]) -> (Spawned, u16) {
    let mut cmd = ayu_run(file);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = Spawned::new(&mut cmd);
    let port = child.port();
    (child, port)
}

/// A server on a port the system chooses.
fn hello_server() -> String {
    "import \"std/http\"\n\
     fn hello(req: http.Request) -> http.Response {\n  http.text(200, \"hello\\n\")\n}\n\
     pub fn main() with Net, Spawn, Clock, Stdio {\n  match http.serve(0, hello) {\n    Ok(_) => print(\"stopped cleanly\")\n    Err(e) => print(\"error: \" + e)\n  }\n}\n"
        .to_string()
}

/// The admin port (SPEC §12.9): `/livez` and `/readyz` from the host, and a
/// SIGTERM that turns readiness off at once, keeps accepting for the drain,
/// then closes the listeners and ends cleanly.
#[test]
fn probes_and_the_drain_on_the_admin_port() {
    let dir = std::env::temp_dir().join(format!("ayu-probes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let server = dir.join("server.ayu");
    std::fs::write(&server, hello_server()).unwrap();
    let (mut child, port) = start_server(
        &server,
        &[("AYU_ADMIN_PORT", "0"), ("AYU_DRAIN_MS", "3000")],
    );
    let admin = child.admin_port();
    assert_eq!(http_get(admin, "/livez"), Some((200, "ok\n".into())));
    assert_eq!(http_get(admin, "/readyz"), Some((200, "ok\n".into())));
    assert_eq!(
        http_get(admin, "/readyz?verbose"),
        Some((200, "ok\n".into()))
    );
    assert_eq!(http_get(admin, "/").map(|r| r.0), Some(404));
    assert_eq!(http_get(port, "/"), Some((200, "hello\n".into())));

    let signalled = std::time::Instant::now();
    std::process::Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    // Not ready at once; the program's port still accepts during the drain.
    let deadline = signalled + std::time::Duration::from_millis(500);
    let readyz = loop {
        let r = http_get(admin, "/readyz");
        if r.as_ref().is_some_and(|r| r.0 == 503) || std::time::Instant::now() > deadline {
            break r;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert_eq!(
        readyz,
        Some((503, "not ready: shutting down (SIGTERM)\n".into()))
    );
    assert_eq!(http_get(port, "/"), Some((200, "hello\n".into())));
    assert_eq!(http_get(admin, "/livez").map(|r| r.0), Some(200));
    assert!(signalled.elapsed() < std::time::Duration::from_millis(2500));
    let out = child.wait_with_output().unwrap();
    let took = signalled.elapsed();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stdout}{stderr}");
    assert!(stdout.contains("stopped cleanly"), "{stdout}{stderr}");
    assert!(
        took >= std::time::Duration::from_millis(2950),
        "{took:?}: {stderr}"
    );
    assert!(
        stderr.contains("the listeners close after 3000 ms (AYU_DRAIN_MS)"),
        "{stderr}"
    );
    assert!(
        stderr.contains("SIGTERM: the drain is over: closing the listeners"),
        "{stderr}"
    );
    // The program's port is closed once the drain is over.
    assert_eq!(http_get(port, "/"), None);

    // No admin port: no admin server, and the listeners close at once.
    let (child, _) = start_server(&server, &[]);
    assert_eq!(http_get(admin, "/livez"), None);
    std::process::Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(
        stderr.contains("SIGTERM: stopping: closing the listeners"),
        "{stderr}"
    );
    assert!(!stderr.contains("drain"), "{stderr}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `@health(ready)` gives `/readyz` the program's own check (SPEC §12.9):
/// `Ok` is ready, `Err` says why not, a check that fails or hangs is not
/// ready (within `AYU_READY_TIMEOUT_MS`), and `--record` leaves it out.
/// On greent (the default) and on OS threads.
#[test]
fn a_readiness_check_decides_readyz() {
    for runtime in ["greent", "threads"] {
        readiness_check_decides_readyz(runtime);
    }
}

fn readiness_check_decides_readyz(runtime: &str) {
    let dir = std::env::temp_dir().join(format!("ayu-ready-{}-{runtime}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.join("state");
    std::fs::write(&state, "starting").unwrap();
    let server = dir.join("server.ayu");
    std::fs::write(
        &server,
        format!(
            "import \"std/http\"\n\
             fn hello(req: http.Request) -> http.Response {{\n  http.text(200, \"hello\\n\")\n}}\n\
             @health(ready)\n\
             fn ready() -> Result[(), String] with Fs, Clock {{\n  let s = read_file({state:?})?.trim()\n  if s == \"hang\" {{\n    let _ = sleep(Duration.ms(60000))\n  }}\n  assert(s != \"fail\")\n  if s == \"ok\" {{ Ok(()) }} else {{ Err(\"the state is ${{s}}\") }}\n}}\n\
             pub fn main() with Net, Spawn, Clock, Stdio {{\n  match http.serve(0, hello) {{\n    Ok(_) => print(\"stopped cleanly\")\n    Err(e) => print(\"error: \" + e)\n  }}\n}}\n"
        ),
    )
    .unwrap();
    let (mut child, port) = start_server(
        &server,
        &[
            ("AYU_ADMIN_PORT", "0"),
            ("AYU_READY_TIMEOUT_MS", "1000"),
            ("AYU_RUNTIME", runtime),
        ],
    );
    let admin = child.admin_port();
    assert_eq!(
        http_get(admin, "/readyz"),
        Some((503, "not ready: the state is starting\n".into()))
    );
    std::fs::write(&state, "ok").unwrap();
    assert_eq!(http_get(admin, "/readyz"), Some((200, "ok\n".into())));
    // A check that fails is not ready, and the program goes on.
    std::fs::write(&state, "fail").unwrap();
    let (status, body) = http_get(admin, "/readyz").unwrap();
    assert_eq!(status, 503);
    assert!(
        body.starts_with("not ready: the readiness check failed: assertion failed"),
        "{body}"
    );
    assert_eq!(http_get(port, "/"), Some((200, "hello\n".into())));
    // A check that hangs is not ready within the time limit; liveness is
    // not held up by it.
    std::fs::write(&state, "hang").unwrap();
    let asked = std::time::Instant::now();
    let (status, body) = http_get(admin, "/readyz").unwrap();
    let took = asked.elapsed();
    assert_eq!(status, 503);
    assert!(
        body.starts_with("not ready: the readiness check has not returned after"),
        "{body}"
    );
    assert!(
        took >= std::time::Duration::from_millis(950) && took < std::time::Duration::from_secs(10),
        "{took:?}"
    );
    assert_eq!(http_get(admin, "/livez"), Some((200, "ok\n".into())));
    assert_eq!(http_get(port, "/"), Some((200, "hello\n".into())));
    child.kill().unwrap();
    let _ = child.wait();

    // Under `--record` the check is not run: it would be Ayu code outside
    // the recording. Readiness follows the listener.
    std::fs::write(&state, "starting").unwrap();
    let recording = dir.join("server.ayurec");
    let mut child = Spawned::new(
        ayu_run(&server)
            .arg(format!("--record={}", recording.display()))
            .env("AYU_ADMIN_PORT", "0")
            .stdout(std::process::Stdio::null()),
    );
    let admin = child.admin_port();
    let _ = child.port();
    assert_eq!(http_get(admin, "/readyz"), Some((200, "ok\n".into())));
    child.kill().unwrap();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// `extern "module" fn` is a Wasm import the host provides: its `requires`
/// are checked before the call and its `ensures` after, at run time.
#[test]
fn extern_functions_call_the_host_and_check_its_contract() {
    use ayu::runtime::{HostFn, RunOptions, Runner};
    use wasmtime::Val;
    let src = "extern \"math\" fn twice(n: Int) -> Int\n  requires n >= 0\n  ensures result == n * 2\n\npub fn go(n: Int) -> Int with Ffi = twice(n) + 1\n";
    let wasm = wasm(src);
    let host = |factor: i64| {
        vec![HostFn {
            module: "math".into(),
            name: "twice".into(),
            call: Box::new(move |args: &[Val]| Some(Val::I64(args[0].unwrap_i64() * factor))),
        }]
    };
    let run = |externs: Vec<HostFn>, n: i64| {
        Runner::with_externs(&wasm, externs)
            .unwrap()
            .call("go", &[n], RunOptions::default())
            .map(|(v, _)| v)
            .map_err(|e| e.to_string())
    };
    assert_eq!(run(host(2), 20), Ok(Some(41)));
    let broken = run(host(3), 20).unwrap_err();
    assert!(broken.contains("ensures result == n * 2"), "{broken}");
    let refused = run(host(2), -1).unwrap_err();
    assert!(refused.contains("requires n >= 0"), "{refused}");
    let missing = run(Vec::new(), 1).unwrap_err();
    assert!(
        missing.contains("extern \"math\" fn twice: this host does not provide it"),
        "{missing}"
    );
    // The import is the module's only way out, and it is listed.
    let file = std::env::temp_dir().join(format!("ayu-extern-{}.ayu", std::process::id()));
    std::fs::write(&file, src).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["caps", file.to_str().unwrap()])
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&file);
    let caps = String::from_utf8_lossy(&out.stdout);
    assert!(caps.contains("math.twice  (Ffi"), "{caps}");
}

#[test]
fn extern_functions_take_scalars_and_have_no_body() {
    let e = compile_err(
        "extern \"m\" fn f(s: String) -> Int\npub fn main() with Ffi { let _ = f(\"a\") }\n",
    );
    assert!(e.contains("a `String` cannot cross to the host yet"), "{e}");
    let e = compile_err("extern \"m\" fn f(n: Int) -> Int\npub fn main() { let _ = f(1) }\n");
    assert!(e.contains("needs the capability Ffi"), "{e}");
    let e = compile_err("extern \"m\" fn f(n: Int) -> Int = n\n");
    assert!(e.contains("an `extern` function has no body"), "{e}");
    let e = compile_err("extern \"m\" fn f(n: Int) with Net\n");
    assert!(e.contains("needs only `Ffi`, not `Net`"), "{e}");
    let e = compile_err("extern \"m\" fn f[T](n: T)\n");
    assert!(e.contains("cannot be generic"), "{e}");
}

/// `env_vars()` lists every environment variable, sorted by name.
#[test]
fn env_vars_lists_the_environment() {
    let file = std::env::temp_dir().join(format!("ayu-env-vars-{}.ayu", std::process::id()));
    std::fs::write(
        &file,
        "pub fn main() with Env, Stdio {\n  for (k, v) in env_vars() {\n    if k.starts_with(\"AYU_TEST_\") { print(k + \"=\" + v) }\n  }\n}\n",
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", file.to_str().unwrap()])
        .env("AYU_TEST_B", "two words")
        .env("AYU_TEST_A", "line\nbreak")
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&file);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout, "AYU_TEST_A=line\nbreak\nAYU_TEST_B=two words\n");
}

/// `args()`, `env_vars()` and `s.split(sep)` give arrays, which an array
/// pattern takes apart.
#[test]
fn args_env_vars_and_split_give_arrays() {
    let file = std::env::temp_dir().join(format!("ayu-arrays-given-{}.ayu", std::process::id()));
    std::fs::write(
        &file,
        r#"pub fn main() with Env, Stdio {
  let given: Array[String] = args()
  match given {
    [first, ..rest] => print("${first} and ${rest.len()} more"),
    [] => print("none"),
  }
  let vars: Array[(String, String)] = env_vars()
  for (k, v) in vars.filter(fn(p: (String, String)) -> Bool { p.0.starts_with("AYU_TEST_") }) {
    print("${k}=${v}")
  }
  let parts: Array[String] = "a,,b".split(",")
  print("${parts.len()} [${parts.at(0)}] [${parts.at(1)}] [${parts.at(2)}]")
  print("${"".split(",").len()} ${"abc".split("").len()} ${"a--b--".split("--").len()}")
}
"#,
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", file.to_str().unwrap(), "--", "x y", "z", ""])
        .env("AYU_TEST_ONE", "1")
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&file);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "x y and 2 more\nAYU_TEST_ONE=1\n3 [a] [] [b]\n1 1 3\n",
        "{out:?}"
    );
}

/// A parameter may be a pattern that matches every value: a tuple, `_`, or a
/// one-constructor enum; so may a `let`.
#[test]
fn parameters_and_lets_take_patterns() {
    let src = std::fs::read_to_string("tests/data/param_patterns.ayu").unwrap();
    assert_eq!(call(&src, "main", &[]), Some(16));
    let e = compile_err("fn f(Some(x): Option[Int]) -> Int = x\n");
    assert!(
        e.contains(
            "1:6: a parameter's pattern must match every value, and this one does not match None"
        ),
        "{e}"
    );
    let e = compile_err("fn f((a, b): Int) -> Int = a\n");
    assert!(e.contains("a pattern for a tuple of 2 elements"), "{e}");
}

/// An array pattern takes an array or a slice apart by its length: it
/// matches what the same test written with `len` and `at` matches, binds a
/// part without copying it, and the arms must take every length.
#[test]
fn array_patterns_take_an_array_or_a_slice_apart() {
    let src = std::fs::read_to_string("tests/data/array_patterns.ayu").unwrap();
    assert_eq!(
        lines(&src),
        [
            "1 2 [3] 4 5",
            "1a",
            "second 2",
            "1 left",
            "-1 7",
            "1 [2, 3] [99, 2, 3]",
        ]
    );
    // Every array of up to 6 elements out of three values (1 + 3 + ... + 3^6),
    // and each of its parts that end where it ends (len + 1 of them).
    let arrays: i64 = (0..=6).map(|len| 3i64.pow(len)).sum();
    let parts: i64 = (0..=6)
        .map(|len| 3i64.pow(len) * (i64::from(len) + 1))
        .sum();
    assert_eq!(call(&src, "agree", &[]), Some(arrays + parts));
    let expected: i64 = (0..2000i64).map(|i| i * 7 % 13).sum();
    assert_eq!(call(&src, "summed", &[2000]), Some(expected));
    // Taking the rest does not copy it.
    assert_linear(&wasm(&src), "summed", 500);
    let f = |arms: &str| {
        compile_err(&format!(
            "fn f(a: Array[Int]) -> Int = match a {{ {arms} }}\n"
        ))
    };
    for (arms, error) in [
        // The lengths no arm takes.
        (
            "[] => 0, [x] => x",
            "non-exhaustive match: not covered: [_, _, ..]",
        ),
        (
            "[x, y, ..] => x + y, [] => 0",
            "non-exhaustive match: not covered: [_]",
        ),
        ("[_, _, _, ..] => 0", "not covered: [], [_], [_, _]"),
        (
            "[x] => x, [_, _, _] => 3",
            "not covered: [], [_, _], [_, _, _, _, ..]",
        ),
        // An arm that may not match, or has a guard, takes no length.
        ("[] => 0, [0, ..] => 1", "not covered: [_, ..]"),
        ("[] => 0, [x, ..] if x > 0 => 1", "not covered: [_, ..]"),
        ("[.., 0] => 0, [] => 1", "not covered: [_, ..]"),
        // An arm after those that take every length.
        (
            "[] => 0, [x, ..] => x, [y] => y",
            "1:63: this arm is never reached",
        ),
        ("all => all.len(), [] => 0", "this arm is never reached"),
        // `[..]` takes every length, as `_` does.
        ("[] => 0, [..] => 1, [x] => x", "this arm is never reached"),
        ("[..] => 1, _ => 2", "this arm is never reached"),
        ("[..a, x, ..b] => x", "an array pattern has one `..` part"),
        (
            "[x, .._] => x, [] => 0",
            "expected a name for the part, as in `..rest`, or `..` alone",
        ),
        (
            "[] => 0, Some(x) => 1, _ => 2",
            "expected an array pattern, as the other arms are",
        ),
        (
            "[\"a\", ..] => 0, _ => 1",
            "1:41: expected a pattern of type Int, found a string",
        ),
    ] {
        let e = f(arms);
        assert!(e.contains(error), "{arms}: {e}");
    }
    for (src, error) in [
        (
            "fn f(a: List[Int]) -> Int = match a { [] => 0, [x, ..] => x }",
            "an array pattern matches an Array or a Slice, found List[Int]; a List is taken apart with `Cons(first, rest)` and `Nil`",
        ),
        (
            "fn f(a: Option[Array[Int]]) -> Int = match a { Some([]) => 0, _ => 1 }",
            "an array pattern is an arm of a `match` on an array or a slice",
        ),
        (
            "fn f(a: Array[Int]) -> Int { let [x] = a\n x }",
            "expected a variable name, found LBracket",
        ),
        (
            "fn f([x, ..]: Array[Int]) -> Int = x",
            "expected a parameter name, found LBracket",
        ),
    ] {
        let e = compile_err(src);
        assert!(e.contains(error), "{src}: {e}");
    }
    // A comma may follow the last element, and `[..]` is any array.
    let commas = "fn f(a: Array[Int]) -> Int = match a { [x, y,] => x + y, [x, ..rest,] => x + rest.len(), [..] => 0 - 1 }\npub fn main() -> Int = f([3, 4]) * 100 + f([5, 6, 7]) * 10 + f(Array.new())\n";
    assert_eq!(call(commas, "main", &[]), Some(700 + 70 - 1));
    // A program's own `Slice` is not the prelude's.
    let own = "struct Slice { grams: Int }\nfn first(a: Array[Int]) -> Int = match a { [] => 0, [x, ..rest] => x + rest.len() }\npub fn main() -> Int = first([5, 6, 7]) + Slice { grams: 40 }.grams\n";
    assert_eq!(call(own, "main", &[]), Some(47));
}

/// A linear value is used exactly once: not dropped, not used twice, the
/// same in every branch; only its type's own methods end it.
#[test]
fn linear_values_are_used_exactly_once() {
    let src = std::fs::read_to_string("tests/data/linear.ayu").unwrap();
    assert_eq!(call(&src, "main", &[]), Some(2));
    let with = |body: &str| {
        compile_err(&format!(
            "linear struct Tx {{ id: Int }}\nimpl Tx {{ fn commit(self) -> Int = self.id }}\nfn begin() -> Tx = Tx {{ id: 1 }}\npub fn main() -> Int {{\n{body}\n}}\n"
        ))
    };
    for (body, error) in [
        (
            "let tx = begin()\n0",
            "5:1: `tx` (a linear `Tx`) is not used when its block ends",
        ),
        (
            "let tx = begin()\ntx.commit() + tx.commit()",
            "`tx` is used again: it is linear, and it was already used at 6:1",
        ),
        (
            "let tx = begin()\nif true { tx.commit() } else { 0 }",
            "used in one branch of this `if` but not in another",
        ),
        ("begin()\n0", "this linear `Tx` is dropped"),
        (
            "let tx = begin()\nlet _ = tx\n0",
            "this linear `Tx` is dropped",
        ),
        (
            "let tx = begin()\nlet n = tx.commit()\ntx.id",
            "`tx` is read after it was used at 6:9",
        ),
        (
            "let tx = begin()\nwhile true { let _ = tx.commit() }\n0",
            "`tx` is used in a loop",
        ),
        (
            "let tx = begin()\nlet f = fn() -> Int { tx.commit() }\nf()",
            "a closure cannot capture `tx`",
        ),
        (
            "match Some(begin()) { Some(_) => 1, None => 0 }",
            "`_` drops a linear `Tx`",
        ),
        (
            "let o = Some(begin())\nif o.is_some() { 1 } else { 0 }",
            "a linear value cannot go through 'is_some'",
        ),
    ] {
        let e = with(body);
        assert!(e.contains(error), "{body}: {e}");
    }
    let e = compile_err("linear struct Tx { id: Int }\nstruct Holder { tx: Tx }\n");
    assert!(
        e.contains("'Holder' holds a linear `Tx`, so it must be linear too"),
        "{e}"
    );
}

/// A linear `var` from outside a loop may be used in it if it is given a new
/// value before the next round, and every way out of the loop leaves it the
/// same (SPEC §4, "Linear types").
#[test]
fn a_linear_var_is_given_a_new_value_in_a_loop() {
    let src = std::fs::read_to_string("tests/data/linear_loops.ayu").unwrap();
    assert_eq!(call(&src, "for_each", &[4]), Some(10_008));
    assert_eq!(call(&src, "branches", &[]), Some(102_015));
    assert_eq!(call(&src, "until", &[10]), Some(10_008));
    assert_eq!(call(&src, "nested", &[]), Some(309_024));
    assert_eq!(call(&src, "tried", &[0]), Some(10_008));
    // "refused -3 after 3004": the value went into `try_send`.
    assert_eq!(call(&src, "tried", &[1]), Some(-21));
    // Replaced each round: nothing freed twice, nothing left behind.
    let wasm = wasm(&src);
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        (result, host.memory_pages)
    };
    let (small, pages_small) = pages(1_000);
    let (large, pages_large) = pages(100_000);
    assert_eq!((small, large), (Some(4_500_062), Some(450_000_080)));
    assert_eq!(pages_small, pages_large, "replaced values were not freed");

    let with = |body: &str| {
        compile_err(&format!(
            "linear struct Link {{ id: Int }}\nimpl Link {{ fn send(self, q: Int) -> Link = Link {{ id: self.id + q }}\nfn close(self) -> Int = self.id }}\nfn open() -> Link = Link {{ id: 1 }}\npub fn main() -> Int {{\n{body}\n}}\n"
        ))
    };
    for (body, error) in [
        // Used, and not given a new value.
        (
            "var c = open()\nfor q in 0..3 {\n  let n = c.close()\n}\n0",
            "8:11: `c` is used in this loop but not given a new value before the next round: assign it (`c = ...`) on every path to the next round, or declare it inside the loop",
        ),
        // Given one on one branch only.
        (
            "var c = open()\nfor q in 0..3 {\n  let d = c.send(q)\n  if q > 1 { c = d } else { let n = d.close() }\n}\nc.close()",
            "8:11: `c` is used in this loop but not given a new value before the next round",
        ),
        // A `continue` before the new value.
        (
            "var c = open()\nfor q in 0..3 {\n  let d = c.send(q)\n  if q > 1 {\n    let n = d.close()\n    continue\n  }\n  c = d\n}\nc.close()",
            "11:5: `c` is used in this loop (at 8:11) but not given a new value before this `continue`, which starts the next round: assign it (`c = ...`) first",
        ),
        // Replacing a value not used yet, outside a loop and in one.
        (
            "var c = open()\nc = open()\nc.close()",
            "7:1: `c` still holds a linear value here: assigning to it would drop that one; use it first",
        ),
        (
            "var c = open()\nfor q in 0..3 {\n  c = open()\n}\nc.close()",
            "8:3: `c` still holds a linear value here",
        ),
        // Given a value in a round and not used in it.
        (
            "var c = open()\nlet n = c.close()\nfor q in 0..3 {\n  c = open()\n}\nn",
            "`c` holds a linear value when the next round of this loop begins, but held none when the loop began",
        ),
        // A `break` that leaves it otherwise than the normal end.
        (
            "var c = open()\nfor q in 0..3 {\n  let d = c.send(q)\n  if q > 1 {\n    let n = d.close()\n    break\n  }\n  c = d\n}\nc.close()",
            "11:5: `c` holds no value after this `break` but holds one when the loop ends normally: every way out of a loop must leave it the same; give it a new value before the `break`",
        ),
        (
            "var c = open()\nvar m = c.close()\nwhile m < 5 {\n  m = m + 1\n  if m > 3 {\n    c = open()\n    break\n  }\n}\nc.close()",
            "12:5: `c` holds a value after this `break` but not when the loop ends normally: every way out of a loop must leave it the same; use it before the `break`",
        ),
        // With no normal end, the `break`s agree with each other.
        (
            "var c = open()\nvar m = 0\nwhile true {\n  m = m + 1\n  if m > 3 { break }\n  let d = c.send(m)\n  if m > 2 {\n    let n = d.close()\n    break\n  }\n  c = d\n}\nc.close()",
            "14:5: `c` holds no value after this `break` but holds one after the `break` at 10:14",
        ),
        // A `return` with a value held, as anywhere.
        (
            "var c = open()\nfor q in 0..3 {\n  if q > 1 { return 0 }\n  c = c.send(q)\n}\nc.close()",
            "`c` (a linear `Link`) is not used when the function returns here",
        ),
        // A `let` cannot be given a new value.
        (
            "let c = open()\nfor q in 0..3 {\n  let n = c.close()\n}\n0",
            "`c` is used in a loop, but it is linear and comes from outside it: it would be used once each round; declare it with `var` and give it a new value before the next round",
        ),
        // Nested: the inner loop holds the rule too.
        (
            "var c = open()\nfor i in 0..3 {\n  for j in 0..2 {\n    let n = c.close()\n  }\n  c = open()\n}\nc.close()",
            "9:13: `c` is used in this loop but not given a new value before the next round",
        ),
        // A closure still cannot capture one.
        (
            "var c = open()\nfor q in 0..3 {\n  let d = c.send(q)\n  let f = fn() -> Int { d.close() }\n  c = open()\n  let n = f()\n}\nc.close()",
            "a closure cannot capture `d`",
        ),
    ] {
        let e = with(body);
        assert!(e.contains(error), "{body}\n{e}");
    }
}

/// No channel carries a linear value: one left in the channel, or one whose
/// send fails, would be dropped. A task takes one by `spawn` instead.
#[test]
fn a_channel_cannot_carry_a_linear_value() {
    let head = "linear struct Tx { id: Int }\nimpl Tx { fn commit(self) -> Int = self.id }\nfn work(tx: Tx) -> Int = tx.commit()\n";
    let src = format!(
        "{head}pub fn main() -> Int with Spawn {{\n  let t = spawn work(Tx {{ id: 3 }})\n  match t.join() {{ Ok(n) => n, Err(_) => 0 }}\n}}\n"
    );
    assert_eq!(call(&src, "main", &[]), Some(3));
    for main in [
        "let ch: Chan[Tx] = chan(1)\nlet _ = ch.send(Tx { id: 1 })\n0",
        "let ch: Chan[Option[Tx]] = chan(1)\nlet _ = ch.send(None)\n0",
        "let chs: List[Chan[Tx]] = [].to_list()\nchs.len()",
    ] {
        let e = compile_err(&format!(
            "{head}pub fn main() -> Int with Spawn {{\n{main}\n}}\n"
        ));
        assert!(
            e.contains("a channel cannot carry a linear value: `Chan["),
            "{main}: {e}"
        );
    }
}

/// A generic function of the program goes through the linear check with
/// the linear type in place: a linear type's own generic method may end it,
/// a generic function that passes it on is fine, and one that copies or
/// drops it is refused inside the instance. The prelude's generic functions
/// stay refused at the call.
#[test]
fn linear_values_go_through_checked_generic_functions() {
    let head = "linear struct Body { n: Int }\nimpl Body {\n  pub fn fold[S](self, init: S, f: fn(S, Int) -> S) -> S = f(init, self.n)\n}\n";
    let src = format!(
        "{head}fn keep[T](x: T) -> T = x\npub fn main() -> Int {{\n  let b = keep(Body {{ n: 41 }})\n  b.fold(1, fn(s: Int, n: Int) -> Int {{ s + n }})\n}}\n"
    );
    assert_eq!(call(&src, "main", &[]), Some(42));
    for (item, main, error) in [
        (
            "fn dup[T](x: T) -> (T, T) = (x, x)",
            "let (a, b) = dup(Body { n: 1 })\na.fold(0, fn(s: Int, n: Int) -> Int { s + n }) + b.fold(0, fn(s: Int, n: Int) -> Int { s + n })",
            "in `dup[Body]`: `x` is used again",
        ),
        (
            "fn drop_it[T](x: T) -> Int = 0",
            "drop_it(Body { n: 1 })",
            "in `drop_it[Body]`: `x` (a linear `Body`) is not used when the function ends",
        ),
        (
            "fn twice[T](x: T, f: fn(T) -> Int) -> Int = f(x) + f(x)",
            "twice(Body { n: 1 }, fn(b: Body) -> Int { b.fold(0, fn(s: Int, n: Int) -> Int { s + n }) })",
            "in `twice[Body]`: `x` is used again",
        ),
        (
            "fn none() -> Int = 0",
            "let o = Some(Body { n: 1 })\nif o.is_some() { 1 } else { 0 }",
            "a linear value cannot go through 'is_some'",
        ),
    ] {
        let e = compile_err(&format!(
            "{head}{item}\npub fn main() -> Int {{\n{main}\n}}\n"
        ));
        assert!(e.contains(error), "{item}: {e}");
    }
}

/// `Secret[T]` has no `Show` and no `Json`: showing one is a type error,
/// and `expose()` takes the value out.
#[test]
fn secrets_are_never_shown() {
    assert_eq!(
        call(
            "pub fn main() -> Int {\n  let s = Secret.new(\"hunter2\")\n  s.expose().len()\n}\n",
            "main",
            &[]
        ),
        Some(7)
    );
    let hint =
        "a Secret is never shown, printed or written as JSON; take the value out with `.expose()`";
    let e = compile_err("pub fn main() with Stdio {\n  print(\"${Secret.new(1)}\")\n}\n");
    assert!(
        e.contains("cannot turn a Secret[Int] into text") && e.contains(hint),
        "{e}"
    );
    let e = compile_err("struct Settings derives Show { password: Secret[String] }\n");
    assert!(e.contains(hint), "{e}");
    let e = compile_err(
        "import \"std/json\"\nstruct Settings derives Json { password: Secret[String] }\n",
    );
    assert!(e.contains(hint), "{e}");
}

/// A `Secret[String]` becomes a `Secret[Bytes]` without leaving its wrapper,
/// and the result is as hidden as the text was.
#[test]
fn a_secret_string_becomes_secret_bytes() {
    assert_eq!(
        call(
            "pub fn main() -> Int {\n  let key: Secret[Bytes] = Secret.new(\"héllo\").to_bytes()\n  key.expose().len()\n}\n",
            "main",
            &[]
        ),
        Some(6)
    );
    let e = compile_err(
        "pub fn main() with Stdio {\n  print(\"${Secret.new(\"k\").to_bytes()}\")\n}\n",
    );
    assert!(e.contains("cannot turn a Secret[Bytes] into text"), "{e}");
    let e = compile_err("pub fn main() {\n  let b = Secret.new(1).to_bytes()\n}\n");
    assert!(
        e.contains("expected Secret[String], found Secret[Int]"),
        "{e}"
    );
}

/// `PII[T]` shows as `***`, so a struct holding one keeps `derives Show`.
#[test]
fn personal_data_shows_as_stars() {
    let src = "struct Customer derives Show { id: Int, email: PII[String] }\npub fn main() -> Int with Stdio {\n  let c = Customer { id: 3, email: PII.new(\"a@b.c\") }\n  print(\"${c}\")\n  if c.email == PII.new(\"a@b.c\") { c.email.expose().len() } else { 0 }\n}\n";
    assert_eq!(
        printed(src),
        vec![ayu::runtime::Value::Str(
            "Customer { id: 3, email: *** }".into()
        )]
    );
    assert_eq!(call(src, "main", &[]), Some(5));
}

/// A program's own capability: declared with `capability`, listed after
/// `with` like a built-in one, and required of every caller.
#[test]
fn declared_capabilities_propagate_like_built_in_ones() {
    let src = "pub capability AllTenants\nfn tenants() -> Int with AllTenants = 3\nfn report(f: fn() -> Int with AllTenants) -> Int with AllTenants = f() * 2\npub fn main() -> Int with AllTenants, Stdio = report(tenants)\n";
    assert_eq!(call(src, "main", &[]), Some(6));
    for (src, error) in [
        (
            "capability AllTenants\nfn tenants() -> Int with AllTenants = 3\nfn report() -> Int = tenants()\n",
            "3:22: calling 'tenants' needs the capability AllTenants, which 'report' does not declare; add `with AllTenants` to the signature of 'report'",
        ),
        (
            "capability Net\n",
            "1:1: capability 'Net' is built in; choose another name",
        ),
        (
            "capability A\ncapability A\n",
            "2:1: capability 'A' is declared twice",
        ),
        (
            "fn f() with Tenants = ()\n",
            "unknown capability 'Tenants'; expected one of: Stdio, Fs, Net, Clock, Random, Env, Spawn, Ffi, Dom, Db, Log, Process, Signal, or one declared with `capability Tenants`",
        ),
    ] {
        let e = compile_err(src);
        assert!(e.contains(error), "{src}: {e}");
    }
    // Another package's: `pkg.Name`, if it is public.
    let root = std::env::temp_dir().join(format!("ayu-capabilities-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("ayu.toml", "");
    write(
        "tenancy/tenancy.ayu",
        "pub capability AllTenants\ncapability Inside\npub fn count() -> Int with AllTenants = 3\n",
    );
    write(
        "main.ayu",
        "import \"tenancy\"\nfn report() -> Int with tenancy.AllTenants = tenancy.count()\npub fn main() -> Int with tenancy.AllTenants = report()\n",
    );
    let program = load(&root.join("main.ayu"), ayu::Mode::Build).unwrap();
    let wasm = ayu::generate(&program);
    assert_eq!(run(&wasm, "main", &[], false).unwrap().0, Some(3));
    for (src, error) in [
        (
            "import \"tenancy\"\npub fn main() -> Int with tenancy.Inside = 1\n",
            "unknown capability 'tenancy.Inside' ('Inside' is not `pub` in the package \"tenancy\")",
        ),
        (
            "import \"tenancy\"\npub fn main() -> Int = tenancy.count()\n",
            "needs the capability tenancy.AllTenants, which 'main' does not declare",
        ),
    ] {
        write("main.ayu", src);
        let Err(e) = load(&root.join("main.ayu"), ayu::Mode::Build) else {
            panic!("{src}: expected an error")
        };
        assert!(e.contains(error), "{src}: {e}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// `opaque` hides a type's insides from other packages, and `private` one
/// field: only the package's own functions build it or read what is hidden.
#[test]
fn opaque_types_and_private_fields_are_hidden_outside_their_package() {
    let root = std::env::temp_dir().join(format!("ayu-opaque-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("ayu.toml", "");
    write(
        "auth/auth.ayu",
        "pub opaque struct Admin { id: Int }\npub struct User { name: String, private hash: Int }\npub opaque enum Role { Owner, Member }\n\
         pub fn login(token: String) -> Option[Admin] = if token == \"ok\" { Some(Admin { id: 7 }) } else { None }\n\
         pub fn user(name: String) -> User = User { name: name, hash: 42 }\n\
         pub fn owner() -> Role = Owner\n\
         impl Admin {\n  pub fn id(self) -> Int = self.id\n}\n\
         pub opaque newtype Token = Int\npub fn token() -> Token = Token(3)\n\
         impl Token {\n  pub fn raw(self) -> Int = self.0\n}\n",
    );
    write(
        "main.ayu",
        "import \"auth\"\npub fn main() -> Int = match auth.login(\"ok\") { Some(a) => a.id() + auth.user(\"x\").name.len() + auth.token().raw(), None => 0 }\n",
    );
    let program = load(&root.join("main.ayu"), ayu::Mode::Build).unwrap();
    assert_eq!(
        run(&ayu::generate(&program), "main", &[], false).unwrap().0,
        Some(11)
    );
    for (body, error) in [
        (
            "pub fn main() -> Int = auth.Admin { id: 1 }.id()",
            "'auth.Admin' cannot be built outside its package \"auth\": it is opaque",
        ),
        (
            "pub fn main() -> Int = match auth.login(\"ok\") { Some(a) => a.id, None => 0 }",
            "'auth.Admin' is opaque, so its fields are hidden outside its package \"auth\"; use its methods",
        ),
        (
            "pub fn main() -> Int = auth.User { name: \"x\", hash: 1 }.name.len()",
            "its field 'hash' is private",
        ),
        (
            "pub fn main() -> Int = auth.user(\"x\").hash",
            "field 'hash' of 'auth.User' is private outside its package \"auth\"",
        ),
        (
            "pub fn main() -> Int = match auth.owner() { auth.Owner => 1, _ => 0 }",
            "'auth.Owner' is a constructor of 'auth.Role', which is opaque",
        ),
        (
            "fn f() -> auth.Role = auth.Member",
            "'auth.Member' is a constructor of 'auth.Role', which is opaque",
        ),
        (
            "fn f() -> auth.Token = auth.Token(1)",
            "'auth.Token' is a constructor of 'auth.Token', which is opaque",
        ),
        (
            "pub fn main() -> Int = auth.token().0",
            "'auth.Token' is opaque, so the value it wraps is hidden outside its package \"auth\"; use its methods",
        ),
        (
            "pub fn main() -> Int = match auth.token() { auth.Token(n) => n }",
            "'auth.Token' is a constructor of 'auth.Token', which is opaque",
        ),
    ] {
        write("main.ayu", &format!("import \"auth\"\n{body}\n"));
        let Err(e) = load(&root.join("main.ayu"), ayu::Mode::Build) else {
            panic!("{body}: expected an error")
        };
        assert!(e.contains(error), "{body}: {e}");
    }
    let _ = std::fs::remove_dir_all(&root);
    let e = compile_err("opaque struct A { private id: Int }\n");
    assert!(
        e.contains("'A' is opaque, so its field 'id' is hidden already; remove `private`"),
        "{e}"
    );
}

/// The `Db` capability against a real Postgres, when `AYU_DB_TEST_URL` names
/// one (`postgres://user@host:port/db`; CI runs a service). Rows come back as
/// JSON keyed by column name, and errors as JSON with a kind and a code.
#[test]
fn db_runs_statements_against_postgres() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let src = format!(
        r#"
fn take(n: Int) -> Result[String, String] with Db = if n >= 0 {{ Ok(db_take(n)) }} else {{ Err(db_take(-1 - n)) }}
fn handle(n: Int) -> Result[Int, String] with Db = if n >= 0 {{ Ok(n) }} else {{ Err(db_take(-1 - n)) }}
fn either(r: Result[String, String]) -> String = match r {{ Ok(t) => t, Err(e) => e }}

pub fn main() -> Result[(), String] with Db, Stdio {{
  let pool = handle(db_open("{url}", "{{\"pool_size\": 2, \"max_rows\": 3, \"statement_timeout_ms\": 300}}"))?
  let _ = handle(db_exec(pool, "drop table if exists ayu_e2e", ""))?
  let _ = handle(db_exec(pool, "create table ayu_e2e (id uuid primary key, email text unique, balance numeric(10, 2), tags text[], meta jsonb, n bigint)", ""))?
  print(handle(db_exec(pool, "insert into ayu_e2e values ($1, $2, $3, $4, $5, $6)", "[{{\"text\":\"00000000-0000-0000-0000-000000000001\"}},{{\"text\":\"a@x.example\"}},{{\"int\":\"12\"}},{{\"text\":\"{{a,b}}\"}},{{\"text\":\"{{\\\"k\\\": 1}}\"}},{{\"int\":\"9007199254740993\"}}]"))?)
  print(take(db_query(pool, "select id, email, balance, tags, meta, n, null as none from ayu_e2e where id = $1", "[{{\"text\":\"00000000-0000-0000-0000-000000000001\"}}]"))?)
  print(either(take(db_query(pool, "insert into ayu_e2e (id, email) values (gen_random_uuid(), $1)", "[{{\"text\":\"a@x.example\"}}]"))))
  let tx = handle(db_begin(pool))?
  let _ = handle(db_exec(tx, "update ayu_e2e set email = 'b@x.example'", ""))?
  let _ = handle(db_rollback(tx))?
  print(take(db_query(pool, "select email from ayu_e2e", ""))?)
  print(either(take(db_query(tx, "select 1", ""))))
  print(either(take(db_query(pool, "select generate_series(1, 5)", ""))))
  print(either(take(db_query(pool, "select pg_sleep(2)", ""))))
  let _ = handle(db_exec(pool, "drop table ayu_e2e", ""))?
  let _ = handle(db_close(pool))?
  print(either(take(db_query(pool, "select 1", ""))))
  Ok(())
}}
"#
    );
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out[0], "1");
    assert_eq!(
        out[1],
        r#"[{"id":"00000000-0000-0000-0000-000000000001","email":"a@x.example","balance":"12.00","tags":["a","b"],"meta":{"k": 1},"n":9007199254740993,"none":null}]"#
    );
    assert!(
        out[2].starts_with(r#"{"kind":"constraint","code":"23505","#)
            && out[2].contains(r#""constraint":"ayu_e2e_email_key""#),
        "{}",
        out[2]
    );
    assert_eq!(out[3], r#"[{"email":"a@x.example"}]"#);
    let closed = r#"{"kind":"closed","message":"the handle is closed: its pool was closed, or its transaction ended"}"#;
    assert_eq!(out[4], closed);
    assert!(
        out[5].starts_with(r#"{"kind":"too_many_rows""#),
        "{}",
        out[5]
    );
    assert!(
        out[6].starts_with(r#"{"kind":"timeout","code":"57014""#),
        "{}",
        out[6]
    );
    assert_eq!(out[7], closed);
}

/// Cancellation and the `Db` capability, against a real Postgres when
/// `AYU_DB_TEST_URL` names one: a running statement stops when its task is
/// cancelled, and a transaction its task leaves open rolls back. The pool
/// has one connection, so one that was not given back would hang the test.
#[test]
fn db_statements_stop_and_transactions_roll_back_when_cancelled() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let src = format!(
        r#"
fn take(n: Int) -> String with Db = if n >= 0 {{ db_take(n) }} else {{ db_take(-1 - n) }}
fn handle(n: Int) -> Result[Int, String] with Db = if n >= 0 {{ Ok(n) }} else {{ Err(db_take(-1 - n)) }}
fn waited(start: Instant) -> String with Clock {{
  let ms = start.elapsed().as_ms()
  if ms < 3000 {{ "promptly" }} else {{ "after ${{ms}} ms" }}
}}

fn sleeper(pool: Int) -> String with Db = take(db_query(pool, "select pg_sleep(10)", ""))

// Leaves its transaction open: `?` returns once the task is cancelled.
fn inserter(pool: Int, gate: Chan[Int]) -> Result[Int, String] with Db, Spawn {{
  let tx = handle(db_begin(pool))?
  let _ = handle(db_exec(tx, "insert into ayu_cancel_raw values (1)", ""))?
  let v = gate.recv()?
  let _ = handle(db_commit(tx))?
  Ok(v)
}}

pub fn main() -> Result[(), String] with Db, Spawn, Clock, Stdio {{
  let pool = handle(db_open("{url}", "{{\"pool_size\": 1}}"))?
  let _ = handle(db_exec(pool, "drop table if exists ayu_cancel_raw", ""))?
  let _ = handle(db_exec(pool, "create table ayu_cancel_raw (n int)", ""))?
  let t = spawn sleeper(pool)
  let _ = sleep(Duration.ms(300))
  let start = Instant.now()
  t.cancel()
  print(t.join().unwrap_or("?"))
  print(waited(start))
  let gate: Chan[Int] = chan(0)
  let u = spawn inserter(pool, gate)
  let _ = sleep(Duration.ms(300))
  u.cancel()
  print(match u.join() {{ Ok(Ok(_)) => "committed", Ok(Err(why)) => why, Err(why) => why }})
  print(take(db_query(pool, "select count(*) as n from ayu_cancel_raw", "")))
  let _ = handle(db_exec(pool, "drop table ayu_cancel_raw", ""))?
  let _ = handle(db_close(pool))?
  Ok(())
}}
"#
    );
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            r#"{"kind":"cancelled","message":"cancelled"}"#,
            "promptly",
            "cancelled",
            r#"[{"n":0}]"#,
        ]
    );
}

/// The same through `std/db`: a cancelled statement is the error
/// `Cancelled`, and a transaction whose task fails rolls back.
#[test]
fn std_db_transactions_roll_back_when_their_task_fails() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let src = format!(
        r#"
import "std/db"

fn why[T](r: Result[T, db.Error]) -> String = match r {{
  Ok(_) => "ok"
  Err(db.Cancelled) => "Cancelled, shown as ${{db.Cancelled}}"
  Err(e) => "${{e}}"
}}

fn ratio(a: Int, b: Int) -> Int = a / b

fn slow(pool: db.Pool) -> String with Db = why(pool.transaction(fn(tx: db.Tx) -> Result[Int, db.Error] {{
  let _ = tx.run(t"insert into ayu_cancel_std values (1)")?
  tx.run(t"select pg_sleep(60)")
}}))

// Fails half way through its transaction.
fn failing(pool: db.Pool, zero: Int) -> String with Db = why(pool.transaction(fn(tx: db.Tx) -> Result[Int, db.Error] {{
  let _ = tx.run(t"insert into ayu_cancel_std values (2)")?
  Ok(ratio(1, zero))
}}))

fn go() -> Result[(), db.Error] with Db, Spawn, Clock, Stdio {{
  let pool = db.pool(Secret.new("{url}")).max_connections(1).open()?
  let _ = pool.run(t"drop table if exists ayu_cancel_std")?
  let _ = pool.run(t"create table ayu_cancel_std (n int)")?
  let t = spawn slow(pool)
  let _ = sleep(Duration.ms(300))
  t.cancel()
  print(t.join().unwrap_or("?"))
  let u = spawn failing(pool, 0)
  print(match u.try_join() {{ Ok(s) => s, Err(_) => "failed" }})
  let n: Int = pool.one(t"select count(*) from ayu_cancel_std")?
  print("${{n}} rows")
  let _ = pool.run(t"drop table ayu_cancel_std")?
  pool.close()
}}

pub fn main() with Db, Spawn, Clock, Stdio {{
  print(why(go()))
}}
"#
    );
    let start = std::time::Instant::now();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        ["Cancelled, shown as cancelled", "failed", "0 rows", "ok"]
    );
    // The cancelled statement did not run its minute out (with room for a
    // slow machine: the run also compiles and talks to the database).
    assert!(start.elapsed() < std::time::Duration::from_secs(30));
}

/// `std/db` against a real Postgres, when `AYU_DB_TEST_URL` names one: a
/// template's holes are parameters, rows are read as types, and an error is
/// a value that does not say what a row held.
#[test]
fn std_db_runs_templates_against_postgres() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let src = format!(
        r#"
import "std/db"
import "std/json"

struct Customer derives Show, FromJson {{
  id: Int
  email: PII[String]
  plan: String
  tags: List[String]
  note: Option[String]
}}

fn why[T](r: Result[T, db.Error]) -> String = match r {{
  Ok(_) => "ok"
  Err(e) => "${{e}}"
}}

fn go() -> Result[(), db.Error] with Db, Stdio {{
  let pool = db.pool(Secret.new("{url}")).max_connections(2).max_rows(3).statement_timeout(Duration.ms(300)).open()?
  let _ = pool.run(t"drop table if exists ayu_std_db")?
  let _ = pool.run(t"create table ayu_std_db (id bigserial primary key, email text unique not null, plan text not null, tags text[] not null, note text, data bytea)")?
  let email = PII.new("a@x.example")
  let plan = "free'; drop table ayu_std_db; --"
  let tags = ["a", "b \"q\" \\ c", ""].to_list()
  let note: Option[String] = None
  let id: Int = pool.one(t"insert into ayu_std_db (email, plan, tags, note, data) values (${{email}}, ${{plan}}, ${{tags}}, ${{note}}, ${{"hi".to_bytes()}}) returning id")?
  let found: Option[Customer] = pool.maybe(t"select id, email, plan, tags, note from ayu_std_db where id = ${{id}}")?
  print("${{found}}")
  let data: String = pool.one(t"select encode(data, 'escape') from ayu_std_db where id = ${{id}}")?
  print(data)
  let none: Option[Customer] = pool.maybe(t"select id, email, plan, tags, note from ayu_std_db where id = ${{id + 1}}")?
  print("${{none}}")
  let dup: Result[Int, db.Error] = pool.run(t"insert into ayu_std_db (email, plan, tags) values (${{email}}, 'x', '{{}}')")
  print(match dup {{
    Err(db.Unique(constraint)) => "unique ${{constraint}}"
    _ => "not a unique error"
  }})
  let missing: Result[Int, db.Error] = pool.run(t"insert into ayu_std_db (email, tags) values ('b@x.example', '{{}}')")
  print(match missing {{
    Err(db.NotNull(_)) => "not null"
    _ => "not a not-null error"
  }})
  let only: db.Sql = if id > 0 {{ t" and plan = ${{plan}}" }} else {{ t"" }}
  let ids = [id, 99].to_list()
  let page: Array[Customer] = pool.rows(t"select id, email, plan, tags, note from ayu_std_db where id = any(${{ids}})${{only}} order by ${{db.ident("id")}} limit ${{10}}")?
  print("${{page.len()}}")
  let rolled: Result[Int, db.Error] = pool.transaction(fn(tx: db.Tx) -> Result[Int, db.Error] {{
    let _ = tx.run(t"update ayu_std_db set plan = 'pro'")?
    let n: Int = tx.one(t"select count(*) from ayu_std_db where plan = 'pro'")?
    Err(db.Other("", "pro: ${{n}}, and back"))
  }})
  print(why(rolled))
  let kept: Int = pool.transaction(fn(tx: db.Tx) -> Result[Int, db.Error] {{
    tx.run(t"update ayu_std_db set note = 'kept'")
  }})?
  let after: Customer = pool.one(t"select id, email, plan, tags, note from ayu_std_db where id = ${{id}}")?
  print("${{kept}} ${{after.plan == plan}} ${{after.note}}")
  let cast: Result[Int, db.Error] = pool.one(t"select ${{"secret-value"}}::int")
  print(why(cast))
  let shape: Result[Array[Customer], db.Error] = pool.rows(t"select id, plan, tags from ayu_std_db")
  print(why(shape))
  let no_row: Result[Int, db.Error] = pool.one(t"select id from ayu_std_db where id = 0")
  print(why(no_row))
  let many: Result[Array[Int], db.Error] = pool.rows(t"select generate_series(1, 5)")
  print(why(many))
  let slow: Result[Int, db.Error] = pool.run(t"select pg_sleep(2)")
  print(why(slow))
  let _ = pool.run(t"drop table ayu_std_db")?
  pool.close()?
  let closed: Result[Int, db.Error] = pool.one(t"select 1")
  print(why(closed))
  Ok(())
}}

pub fn main() with Db, Stdio {{
  print(why(go()))
}}
"#
    );
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            r#"Some(Customer { id: 1, email: ***, plan: free'; drop table ayu_std_db; --, tags: [a, b "q" \ c, ], note: None })"#,
            "hi",
            "None",
            "unique ayu_std_db_email_key",
            "not null",
            "1",
            "pro: 1, and back",
            "1 true Some(kept)",
            "invalid input syntax for type integer (22P02)",
            "a row is not what is read: row[0].email: the field is missing",
            "expected a row, and there is none",
            "the statement gives more rows than it may",
            "the statement took too long",
            "the pool was closed, or the transaction ended",
            "ok",
        ]
    );
}

/// `db.ping` against a real Postgres, when `AYU_DB_TEST_URL` names one: it
/// says whether the database answers, and an error does not say the URL.
#[test]
fn std_db_ping_says_whether_the_database_answers() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let src = format!(
        r#"
import "std/db"

fn why(r: Result[(), db.Error]) -> String = match r {{
  Ok(_) => "ok"
  Err(db.Connect(_)) => "not reached"
  Err(e) => "${{e}}"
}}

pub fn main() with Db, Stdio {{
  print(why(db.ping(Secret.new("{url}"))))
  print(why(db.pool(Secret.new("{url}")).connect_timeout(Duration.ms(300)).ping()))
  print(why(db.ping(Secret.new("postgres://nobody:hunter2@127.0.0.1:1/none"))))
  print(match db.ping(Secret.new("postgres://nobody:hunter2@127.0.0.1:1/none")) {{
    Err(e) => "${{e}}"
    Ok(_) => "ok"
  }})
}}
"#
    );
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out[..3], ["ok", "ok", "not reached"]);
    assert!(
        out[3].starts_with("the database could not be reached: ")
            && !out[3].contains("hunter2")
            && !out[3].contains("127.0.0.1"),
        "{}",
        out[3]
    );
}

/// What has gone wrong with SQL databases in other languages, against a
/// real Postgres (when `AYU_DB_TEST_URL` names one), and does not here.
#[test]
fn std_db_what_went_wrong_elsewhere() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let src = format!(
        r#"
import "std/db"
import "std/json"

struct Tagged derives FromJson {{
  id: Int
  tags: List[String]
}}

fn why[T](r: Result[T, db.Error]) -> String = match r {{
  Ok(_) => "ok"
  Err(e) => "${{e}}"
}}

fn go() -> Result[(), db.Error] with Db, Stdio {{
  let pool = db.pool(Secret.new("{url}")).max_connections(2).statement_timeout(Duration.s(5)).open()?
  let _ = pool.run(t"drop table if exists ayu_db_wrong")?
  let _ = pool.run(t"create table ayu_db_wrong (id bigint primary key, tags text[], small int, name varchar(5), day date)")?
  // A value is never a part of the statement, whatever it holds: quotes,
  // a comment, a second statement, a name in quotes.
  let _ = pool.run(t"insert into ayu_db_wrong (id, name) values (1, 'a')")?
  let nasty = "x'; drop table ayu_db_wrong; --"
  let found: Int = pool.one(t"select count(*) from ayu_db_wrong where name = ${{nasty}} or name = ${{"\" or 1=1 --"}}")?
  let named: Int = pool.one(t"select count(*) as ${{db.ident("n\"; drop table ayu_db_wrong; --")}} from ayu_db_wrong")?
  print("${{found}} ${{named}}")
  // Two statements in one are not sent, even as text that is not a template.
  let two: Result[Int, db.Error] = pool.run(db.unsafe_sql("select 1; drop table ayu_db_wrong"))
  print(why(two))
  // An array's items are items, whatever they hold.
  let items = ["a,b", "{{x}}", "NULL", "", "q\"q", "b\\s", "new\nline", " sp "].to_list()
  let _ = pool.run(t"insert into ayu_db_wrong (id, tags) values (2, ${{items}})")?
  let back: Tagged = pool.one(t"select id, tags from ayu_db_wrong where id = 2")?
  let none: List[Int] = [].to_list()
  let of_none: Int = pool.one(t"select count(*) from ayu_db_wrong where id = any(${{none}})")?
  print("${{back.tags == items}} ${{of_none}}")
  // What the database says of a value that does not fit does not hold the
  // value: an error is logged.
  let range: Result[Int, db.Error] = pool.run(t"insert into ayu_db_wrong (id, small) values (3, ${{9999999999}})")
  print(why(range))
  let long: Result[Int, db.Error] = pool.run(t"insert into ayu_db_wrong (id, name) values (3, ${{"secret-long-value"}})")
  print(why(long))
  let day: Result[Int, db.Error] = pool.run(t"insert into ayu_db_wrong (id, day) values (3, ${{"2026-99-99"}}::date)")
  print(why(day))
  let nul: Result[Int, db.Error] = pool.run(t"insert into ayu_db_wrong (id, name) values (3, ${{"a\u{{0}}b"}})")
  print(why(nul))
  print(match range {{
    Err(db.Other(code, message)) => "${{code}}: ${{message}}"
    _ => "not that"
  }})
  // The largest Int is itself there and back.
  let most: Int = pool.one(t"select ${{9223372036854775807}}::bigint")?
  print("${{most == 9223372036854775807}}")
  // What a user typed is not a pattern.
  let _ = pool.run(t"insert into ayu_db_wrong (id, name) values (4, '50%'), (5, '50x'), (6, 'a_b'), (7, 'axb')")?
  let typed = "50%"
  let as_pattern: Int = pool.one(t"select count(*) from ayu_db_wrong where name like ${{typed}}")?
  let as_text: Int = pool.one(t"select count(*) from ayu_db_wrong where name like ${{db.like_exact(typed)}}")?
  let under: Int = pool.one(t"select count(*) from ayu_db_wrong where name like ${{db.like_exact("a_b")}}")?
  print("${{as_pattern}} ${{as_text}} ${{under}}")
  // More parameters than the protocol counts are refused before they are
  // sent, and many are made in time.
  var many: Array[Int] = []
  for i in 0..70000 {{
    many = many.push(i)
  }}
  let over: Result[Int, db.Error] = match db.values(many, fn(i: Int) -> db.Sql {{ t"(${{i}})" }}) {{
    Some(rows) => pool.one(t"select count(*) from (values ${{rows}}) v")
    None => Ok(0)
  }}
  print(why(over))
  var some: Array[Int] = []
  for i in 0..60000 {{
    some = some.push(i)
  }}
  let under_it: Result[Int, db.Error] = match db.values(some, fn(i: Int) -> db.Sql {{ t"(${{i}})" }}) {{
    Some(rows) => pool.one(t"select count(*) from (values ${{rows}}) v")
    None => Ok(0)
  }}
  print("${{under_it.ok()}}")
  // A table that changes under a statement that was run before.
  let before: Array[Tagged] = pool.rows(t"select * from ayu_db_wrong where id = 2")?
  let _ = pool.run(t"alter table ayu_db_wrong add column more text")?
  let after: Array[Tagged] = pool.rows(t"select * from ayu_db_wrong where id = 2")?
  print("${{before.len()}} ${{after.len()}}")
  // A statement that fails in a transaction fails the transaction, and
  // the pool goes on.
  let failed: Result[Int, db.Error] = pool.transaction(fn(tx: db.Tx) -> Result[Int, db.Error] {{
    let _ = tx.run(t"insert into ayu_db_wrong (id) values (1)")
    tx.one(t"select 1")
  }})
  print(why(failed))
  let n: Int = pool.one(t"select count(*) from ayu_db_wrong")?
  print("${{n}}")
  let _ = pool.run(t"drop table ayu_db_wrong")?
  pool.close()
}}

pub fn main() with Db, Stdio {{
  print(why(go()))
}}
"#
    );
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "0 1",
            "cannot insert multiple commands into a prepared statement (42601)",
            "true 0",
            "value is out of range for type integer (22003)",
            "value too long for type character varying(5) (22001)",
            "date/time field value out of range (22008)",
            "invalid byte sequence for encoding (22021)",
            "22003: value is out of range for type integer",
            "true",
            "2 1 1",
            "the statement has 70000 parameters, and one may have 65535: send the rows in several statements",
            "Some(60000)",
            "1 1",
            "current transaction is aborted, commands ignored until end of transaction block (25P02)",
            "6",
            "ok",
        ]
    );
}

/// Exact numbers to and from `numeric` columns of a real Postgres (when
/// `AYU_DB_TEST_URL` names one), and what money did elsewhere: an amount
/// that went through a float.
#[test]
fn std_db_exact_numbers_keep_every_digit() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let src = format!(
        r#"
import "std/db"
import "std/json"

struct Line derives Eq, Show, Json {{
  id: Int
  price: Decimal
  count: BigInt
  rate: Option[Decimal]
}}

fn dec(text: String) -> Decimal = Decimal.parse(text).unwrap_or(Decimal.from(0))

fn why[T: Show](r: Result[T, db.Error]) -> String = match r {{
  Ok(x) => "${{x}}"
  Err(e) => "${{e}}"
}}

fn go() -> Result[(), db.Error] with Db, Stdio {{
  let pool = db.pool(Secret.new("{url}")).max_connections(2).open()?
  let _ = pool.run(t"drop table if exists ayu_db_exact")?
  let _ = pool.run(t"create table ayu_db_exact (id bigint primary key, price numeric(20, 4) not null, count numeric not null, rate numeric, f double precision, small numeric(5, 2))")?
  let price = dec("12345678901234.5670")
  let count = BigInt.parse("123456789012345678901234567890").unwrap_or(BigInt.from(0))
  let none: Option[Decimal] = None
  let _ = pool.run(t"insert into ayu_db_exact (id, price, count, rate, f) values (1, ${{price}}, ${{count}}, ${{none}}, 0.1)")?
  let back: Line = pool.one(t"select id, price, count, rate from ayu_db_exact where id = 1")?
  print("${{back}}")
  print(json.write(back))
  print("${{back.price == price}} ${{back.count == count}}")
  // Sums in the database and in the program are the same number.
  let sum: Decimal = pool.one(t"select sum(price) + ${{dec("0.0001")}} from ayu_db_exact")?
  print("${{sum}} ${{sum == price + dec("0.0001")}}")
  let tenths: Decimal = pool.one(t"select ${{dec("0.1")}}::numeric + ${{dec("0.2")}}::numeric")?
  print("${{tenths}} ${{tenths == dec("0.3")}}")
  // A float column is not read as an exact number, nor a NaN, nor a
  // fraction as a whole number.
  let float: Result[Decimal, db.Error] = pool.one(t"select f from ayu_db_exact")
  print(why(float))
  let nan: Result[Decimal, db.Error] = pool.one(t"select 'NaN'::numeric")
  print(why(nan))
  let part: Result[BigInt, db.Error] = pool.one(t"select 1.5::numeric")
  print(why(part))
  // One with more digits than the column holds is the database's error,
  // without the number.
  let over: Result[Int, db.Error] = pool.run(t"update ayu_db_exact set small = ${{dec("12345.678")}}")
  print(why(over))
  // In a list, and as a bigint.
  let found: Array[Decimal] = pool.rows(t"select price from ayu_db_exact where price = any(${{[price, dec("1")].to_list()}})")?
  let id: BigInt = pool.one(t"select id from ayu_db_exact where id = ${{BigInt.from(1)}}")?
  print("${{found}} ${{id}}")
  let _ = pool.run(t"drop table ayu_db_exact")?
  pool.close()
}}

pub fn main() with Db, Stdio {{
  match go() {{
    Ok(_) => print("ok")
    Err(e) => print("${{e}}")
  }}
}}
"#
    );
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "Line { id: 1, price: 12345678901234.5670, count: 123456789012345678901234567890, rate: None }",
            r#"{"id":1,"price":"12345678901234.5670","count":"123456789012345678901234567890","rate":null}"#,
            "true true",
            "12345678901234.5671 true",
            "0.3 true",
            r#"a row is not what is read: row[0]: expected a Decimal as a string (such as "12.30"): a JSON number with a fraction has lost its exact digits"#,
            r#"a row is not what is read: row[0]: expected a Decimal (such as "12.30"), found another String"#,
            "a row is not what is read: row[0]: expected a BigInt (decimal digits), found another String",
            "numeric field overflow (22003)",
            "[12345678901234.5670] 1",
            "ok",
        ]
    );
}

/// What goes wrong with a pool of connections in other languages, against a
/// real Postgres (when `AYU_DB_TEST_URL` names one): a wait without end for
/// a connection, and a connection the server closed given out again.
#[test]
fn std_db_pool_does_not_wait_without_end_or_give_out_a_dead_connection() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    // The pool whose connections another one closes, told apart by a name
    // of this run's own: the same test may run at once from another
    // checkout, against the same database.
    let name = format!("ayu_closed_under_{}", std::process::id());
    let named = format!(
        "{url}{}application_name={name}",
        if url.contains('?') { '&' } else { '?' }
    );
    let src = format!(
        r#"
import "std/db"

fn why[T](r: Result[T, db.Error]) -> String = match r {{
  Ok(_) => "ok"
  Err(db.Connect(m)) => "not reached: ${{m}}"
  Err(e) => "${{e}}"
}}

fn go() -> Result[(), db.Error] with Db, Stdio {{
  let pool = db.pool(Secret.new("{named}")).max_connections(2).connect_timeout(Duration.s(3)).open()?
  // A task that holds every connection and asks for one more would wait
  // for itself (Go's database/sql with SetMaxOpenConns): the wait ends.
  let held: Result[Int, db.Error] = pool.transaction(fn(_a: db.Tx) -> Result[Int, db.Error] {{
    pool.transaction(fn(_b: db.Tx) -> Result[Int, db.Error] {{ pool.one(t"select 1") }})
  }})
  print(why(held))
  // ...and the connections come back.
  let again: Result[Int, db.Error] = pool.transaction(fn(a: db.Tx) -> Result[Int, db.Error] {{ a.one(t"select 2") }})
  print("${{again.ok()}}")
  // A statement that ends its own connection (the server shutting down):
  // the error is that statement's (what the server said, or that the
  // connection closed: which comes first is not decided), and the next
  // gets a new connection.
  let ended: Result[Int, db.Error] = pool.run(t"select pg_terminate_backend(pg_backend_pid())")
  print("${{ended.ok()}}")
  let next: Result[Int, db.Error] = pool.one(t"select 3")
  print("${{next.ok()}}")
  // Connections closed while they lie idle (a failover, a proxy's idle
  // timeout): no statement fails for it.
  let both: Result[Int, db.Error] = pool.transaction(fn(a: db.Tx) -> Result[Int, db.Error] {{
    let _one: Int = pool.one(t"select 1")?
    a.one(t"select 1")
  }})
  print("${{both.ok()}}")
  let other = db.pool(Secret.new("{url}")).max_connections(1).open()?
  let closed: Int = other.one(t"select count(pg_terminate_backend(pid)) from pg_stat_activity where application_name = '{name}'")?
  // The server ends them a moment after it says so, and one that has not
  // ended yet may still take a statement and lose it (which is not run
  // again): the pool finds a connection closed once it is.
  var left = closed
  var tries = 0
  while left > 0 && tries < 500 {{
    let _nap: Int = other.one(t"select 1 from pg_sleep(0.01)")?
    left = other.one(t"select count(*) from pg_stat_activity where application_name = '{name}'")?
    tries = tries + 1
  }}
  other.close()?
  print("${{closed}}")
  let first: Result[Int, db.Error] = pool.one(t"select 4")
  let second: Result[Int, db.Error] = pool.one(t"select 5")
  print("${{first.ok()}} ${{second.ok()}}")
  pool.close()
}}

pub fn main() with Db, Stdio {{
  print(why(go()))
}}
"#
    );
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "not reached: no connection of the pool came free in 3000 ms: all 2 are in use",
            "Some(2)",
            "None",
            "Some(3)",
            "Some(1)",
            "2",
            "Some(4) Some(5)",
            "ok",
        ]
    );
}

#[test]
fn sql_is_made_by_a_template_only() {
    let with = |body: &str| {
        format!(
            "import \"std/db\"\n\nfn go(pool: db.Pool, input: String, key: Secret[String]) with Db {{\n  {body}\n}}\n\npub fn main() {{}}\n"
        )
    };
    // Text is not SQL.
    let e = compile_err(&with(
        "let n: Result[Int, db.Error] = pool.one(\"select \" + input)",
    ));
    assert!(
        e.contains("a std/db.Sql is made by a t\"...\" literal, never from a String"),
        "{e}"
    );
    // A secret is not a parameter until `expose()` says so.
    let e = compile_err(&with(
        "let n: Result[Int, db.Error] = pool.one(t\"select ${key}\")",
    ));
    assert!(
        e.contains("Secret[String] does not implement trait 'Hole[std/db.Part]'"),
        "{e}"
    );
    assert!(e.contains(".expose()"), "{e}");
    // A template is not put together by hand.
    let e = compile_err(&with(
        "let n: Result[Int, db.Error] = pool.one(db.Sql.from_template([\"select \" + input], []))",
    ));
    assert!(e.contains("is made only by a t\"...\" literal"), "{e}");
    // The parts of a statement are the package's own.
    let e = compile_err(&with("let q = db.Sql { pieces: [input], parts: Nil }"));
    assert!(e.contains("opaque"), "{e}");
}

/// `ayu check --db`: the statements of `std/db` against a real Postgres
/// (`AYU_DB_TEST_URL`), without running them.
#[test]
fn check_db_compares_statements_with_the_database() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let table = |sql: &str| {
        let src = format!(
            "fn go() -> Int with Db {{\n  let pool = db_open(\"{url}\", \"\")\n  let done = db_exec(pool, \"{sql}\", \"\")\n  let _ = db_close(pool)\n  done\n}}\npub fn main() with Db, Stdio {{ print(go()) }}\n"
        );
        assert_eq!(printed(&src)[0].to_string(), "0", "{sql}");
    };
    table("drop table if exists ayu_check_db");
    table(
        "create table ayu_check_db (id bigserial primary key, email text not null, plan text not null, note text, balance numeric(10, 2) not null default 0, tags text[] not null default '{}', active bool not null default true, ref uuid)",
    );
    let dir = std::env::temp_dir().join(format!("ayu-check-db-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let types = "import \"std/db\"\nimport \"std/json\"\n\n\
        struct Customer derives FromJson {\n  id: Int\n  email: PII[String]\n  plan: String\n  note: Option[String]\n}\n\n\
        struct Wrong derives FromJson {\n  id: String\n  note: String\n  balance: Float\n  missing: Bool\n}\n\n\
        @json(names: \"camelCase\")\nstruct Renamed derives FromJson {\n  is_active: Bool\n}\n\n";
    let check = |name: &str, body: &str| {
        let file = dir.join(name);
        std::fs::write(
            &file,
            format!(
                "{types}fn go(pool: db.Pool, id: Int, ids: List[Int], plan: String) -> Result[(), db.Error] with Db {{\n{body}  Ok(())\n}}\n\npub fn main() {{}}\n"
            ),
        )
        .unwrap();
        ayu_cli(&["check", file.to_str().unwrap(), "--db", &url])
    };
    // What fits: columns by name (and by the name JSON gives a field), one
    // column as a value, parameters as the columns need them.
    let (ok, out, err) = check(
        "fits.ayu",
        "  let a: Option[Customer] = pool.maybe(t\"select id, email, plan, note from ayu_check_db where id = ${id}\")?\n\
         \x20 let b: Array[Customer] = pool.rows(t\"select * from ayu_check_db where id = any(${ids}) and plan = ${plan}\")?\n\
         \x20 let c: Int = pool.one(t\"select count(*) from ayu_check_db\")?\n\
         \x20 let d: Int = pool.one(t\"insert into ayu_check_db (email, plan) values (${PII.new(\"a\")}, ${plan}) returning id\")?\n\
         \x20 let e: String = pool.one(t\"select coalesce(note, '') from ayu_check_db where ref = ${\"0000\"}\")?\n\
         \x20 let f: Array[Renamed] = pool.rows(t\"select active as \\\"isActive\\\" from ayu_check_db\")?\n\
         \x20 let g = pool.run(t\"update ayu_check_db set balance = ${10}, active = ${true} where id = ${id}\")?\n\
         \x20 let only: db.Sql = t\" where active\"\n\
         \x20 let h: Array[Int] = pool.rows(t\"select id from ayu_check_db${only}\")?\n\
         \x20 let i: Array[Int] = pool.rows(t\"select id from ayu_check_db order by ${db.ident(plan)}\")?\n",
    );
    assert!(ok, "{out}{err}");
    assert!(
        out.contains("8 statement(s) checked against the database, 1 not checked"),
        "{out}"
    );
    // What does not: each is reported at its literal.
    let (ok, _, err) = check(
        "refused.ayu",
        "  let a: Array[Customer] = pool.rows(t\"select id, email, plan, note from ayu_check_dbs\")?\n\
         \x20 let b: Array[Customer] = pool.rows(t\"select id, emial, plan, note from ayu_check_db\")?\n\
         \x20 let c: Array[Wrong] = pool.rows(t\"select id, note, balance from ayu_check_db\")?\n\
         \x20 let d: Int = pool.one(t\"select id, plan from ayu_check_db\")?\n\
         \x20 let e = pool.run(t\"update ayu_check_db set active = ${id} where tags = ${plan}\")?\n\
         \x20 let f = pool.run(t\"selec 1\")?\n\
         \x20 let g: Array[Customer] = pool.rows(t\"select c.id, d.id, c.email, c.plan, c.note from ayu_check_db c join ayu_check_db d on true\")?\n",
    );
    assert!(!ok, "{err}");
    for expected in [
        ":24:38: relation \"ayu_check_dbs\" does not exist",
        ":25:38: column \"emial\" does not exist",
        ":26:35: the column `id` is `int8`, which a row gives as an Int, and it is read as a String",
        ":26:35: the column `note` may be null, and what reads it is not an `Option`",
        ":26:35: the column `balance` is `numeric`, which a row gives as text, and it is read as a Float",
        ":26:35: no column is named `missing`, which the rows are read with: the statement gives id, note, balance",
        ":27:25: the statement gives 2 columns, and the rows are read as one value",
        ":28:20: parameter $1 is `bool` in the database, and its hole gives an Int",
        ":28:20: parameter $2 is `text[]` in the database, and its hole gives a String",
        ":29:20: syntax error at or near \"selec\"",
        ":30:38: two columns are named `id`",
        "11 problem(s) between the statements and the database",
    ] {
        assert!(err.contains(expected), "missing `{expected}` in:\n{err}");
    }
    // A statement made of parts: every statement it can be is prepared,
    // where the program says which those are.
    let parts = "fn by_id(id: Int) -> db.Sql = t\"select id, email, plan, note from ayu_check_db where id = ${id}\"\n\n\
        fn search(plan: Option[String], only: Bool) -> db.Sql {\n\
        \x20 let of_plan: db.Sql = match plan {\n    Some(p) => t\" and plan = ${p}\"\n    None => t\"\"\n  }\n\
        \x20 let active: db.Sql = if only { t\" and actve\" } else { t\"\" }\n\
        \x20 t\"select id, email, plan, note from ayu_check_db where true${of_plan}${active}\"\n}\n\n\
        fn paged(inner: db.Sql, most: Int) -> db.Sql = t\"${inner} limit ${most}\"\n\n\
        fn looped(ids: Array[Int]) -> db.Sql {\n  var q: db.Sql = t\"select id from ayu_check_db where false\"\n\
        \x20 for id in ids {\n    q = t\"${q} or id = ${id}\"\n  }\n  q\n}\n\n";
    let file = dir.join("parts.ayu");
    std::fs::write(
        &file,
        format!(
            "{types}{parts}fn go(pool: db.Pool, id: Int, ids: Array[Int], plan: String) -> Result[(), db.Error] with Db {{\n\
             \x20 let a: Customer = pool.one(by_id(id))?\n\
             \x20 let b: Array[Customer] = pool.rows(paged(by_id(id), 10))?\n\
             \x20 let c: Array[Customer] = pool.rows(search(Some(plan), true))?\n\
             \x20 let d: Array[Int] = pool.rows(looped(ids))?\n\
             \x20 let e: Array[Customer] = pool.rows(db.join([by_id(1), by_id(2)], between: t\" union \"))?\n\
             \x20 let of_plan: db.Sql = if id > 0 {{ t\"plan = ${{plan}}\" }} else {{ t\"\" }}\n\
             \x20 let f: Array[Int] = pool.rows(t\"select id from ayu_check_db where ${{db.all_of([of_plan, t\"id = any(${{ids}})\", db.any_of([t\"active\", t\"note is null\"])])}}\")?\n\
             \x20 let g: Array[Int] = pool.rows(t\"select id from ayu_check_db where ${{db.all_of([of_plan, t\"ref = ${{id}}\"])}}\")?\n\
             \x20 let h = match db.values(ids, fn(n: Int) -> db.Sql {{ t\"(${{n}}, ${{plan}})\" }}) {{\n    Some(rows) => pool.run(t\"insert into ayu_check_db (email, plan) values ${{rows}}\")?\n    None => 0\n  }}\n\
             \x20 let i = match db.set([of_plan, t\"nope = ${{id}}\"]) {{\n    Some(to) => pool.run(t\"update ayu_check_db set ${{to}} where id = ${{id}}\")?\n    None => 0\n  }}\n\
             \x20 let j = pool.run(t\"delete from ayu_check_db where ${{db.all_of([of_plan])}}\")?\n\
             \x20 let k = pool.run(t\"delete from ayu_check_db where id = ${{id}} and ${{db.all_of([of_plan])}}\")?\n\
             \x20 Ok(())\n}}\n\npub fn main() {{}}\n"
        ),
    )
    .unwrap();
    let (ok, out, err) = ayu_cli(&["check", file.to_str().unwrap(), "--db", &url]);
    assert!(!ok, "{out}{err}");
    assert!(
        out.contains("9 statement(s) checked against the database, 2 not checked"),
        "{out}"
    );
    assert!(
        err.contains(
            "column \"actve\" does not exist (Perhaps you meant to reference the column \"ayu_check_db.active\".), in `select id, email, plan, note from ayu_check_db where true and plan = $1 and actve`, and in 1 more of the statements this can be"
        ) && err.contains(
            "parameter $2 is `uuid` in the database, and its hole gives an Int, in `select id from ayu_check_db where ((plan = $1) and (ref = $2))`"
        ) && err.contains(
            "column \"nope\" of relation \"ayu_check_db\" does not exist, in `update ayu_check_db set plan = $1, nope = $2 where id = $3`"
        ) && err.contains(
            "this `delete` is of every row when none of the conditions of `db.all_of` is there (it is `where true` then): give the `where` a condition that is always there, in `delete from ayu_check_db where ((plan = $1))`"
        ) && err.contains("4 problem(s)"),
        "{err}"
    );
    // With `--json` the same is a member of the report, `db`: each problem
    // and each call that was not checked with its file, line and column.
    let (ok, out, err) = ayu_cli(&["check", file.to_str().unwrap(), "--db", &url, "--json"]);
    assert!(!ok && err.is_empty(), "{out}{err}");
    let name = file.to_str().unwrap();
    assert!(
        out.starts_with(&format!(
            "{{\"file\":\"{name}\",\"ok\":true,\"holes\":[],\"db\":{{\"checked\":9,\"skipped\":[{{\"file\":\"{name}\",\"line\":"
        )) && out.ends_with("}]}}\n"),
        "{out}"
    );
    assert_eq!(
        out.matches("\"why\":\"what the statement is depends on the run")
            .count(),
        2,
        "{out}"
    );
    assert_eq!(out.matches("\"message\":").count(), 4, "{out}");
    assert!(
        out.contains(&format!("{{\"file\":\"{name}\",\"line\":"))
            && out.contains("\"message\":\"column \\\"nope\\\" of relation \\\"ayu_check_db\\\" does not exist, in `update ayu_check_db set plan = $1, nope = $2 where id = $3`\"}"),
        "{out}"
    );
    // A program whose statements fit: no problem, and exit 0.
    let (ok, out, _) = ayu_cli(&[
        "check",
        dir.join("fits.ayu").to_str().unwrap(),
        "--json",
        "--db",
        &url,
    ]);
    assert!(
        ok && out.contains("\"checked\":8,") && out.contains("\"problems\":[]}}"),
        "{out}"
    );
    // Without a database to reach, it says so, and not the URL: `db_error`
    // in the report.
    let (ok, out, err) = ayu_cli(&[
        "check",
        dir.join("fits.ayu").to_str().unwrap(),
        "--db",
        "postgres://ayu:hunter2@127.0.0.1:1/none",
        "--json",
    ]);
    assert!(
        !ok && err.is_empty()
            && out.contains("\"ok\":true")
            && out.contains("\"db_error\":\"the database was not reached")
            && !out.contains("hunter2"),
        "{out}{err}"
    );
    let (ok, _, err) = ayu_cli(&[
        "check",
        dir.join("fits.ayu").to_str().unwrap(),
        "--db",
        "postgres://ayu:hunter2@127.0.0.1:1/none",
    ]);
    assert!(
        !ok && err.contains("the database was not reached") && !err.contains("hunter2"),
        "{err}"
    );
    table("drop table ayu_check_db");
}

// ------------------------------------------------------- derived structs

/// `struct NewUser = User omit(id)`: a struct whose fields are copied from
/// another, with `from` to narrow one and a `derives` clause of its own.
#[test]
fn derived_structs_copy_the_fields_their_rule_keeps() {
    let src = r#"
import "std/json"

struct User derives Json, Show {
  id: Int
  @json(name: "mail")
  email: PII[String]
  plan: String
  note: Option[String]
  created_at: String
}

struct NewUser = User omit(id, created_at) derives Json
struct UserCard = User pick(id, plan) derives Json, Eq, Show
struct UserPatch = User partial derives FromJson, Show
struct Change = User omit(id, created_at) partial derives FromJson, Show
struct Brief = User pick(plan, note) partial derives Show
struct Plan = UserCard pick(plan) derives Eq, Show

struct Paged[T] { items: List[T], total: Int, cursor: String }
struct Page[T] = Paged[T] pick(items, total) derives Eq, Show
struct Counts = Paged[Int] omit(cursor) partial derives Show

pub fn main() with Stdio {
  let u = User { id: 1, email: PII.new("a@x.example"), plan: "pro", note: None, created_at: "today" }
  print(json.write(NewUser.from(u)))
  print(json.write(UserCard.from(u)))
  print("${UserCard.from(u)}")
  print("${UserCard.from(u) == UserCard { id: 1, plan: "pro" }}")
  print("${UserPatch.from(u)}")
  print("${Brief.from(u)}")
  print("${Plan.from(UserCard.from(u))}")
  let p: Result[Change, json.Error] = json.read("{\"plan\": \"free\", \"mail\": \"b@x.example\"}")
  print("${p}")
  let q: Result[Change, json.Error] = json.read("{}")
  print("${q}")
  let page: Page[String] = Page.from(Paged { items: ["a", "b"].to_list(), total: 2, cursor: "c" })
  print("${page} ${page == Page { items: ["a", "b"].to_list(), total: 2 }}")
  print("${Counts.from(Paged { items: [1].to_list(), total: 1, cursor: "" })}")
  // Back to a `User` is a struct literal.
  let n = NewUser.from(u)
  let again = User { id: 2, email: n.email, plan: n.plan, note: n.note, created_at: "now" }
  print("${again}")
}
"#;
    assert_eq!(
        lines(src),
        [
            r#"{"mail":"a@x.example","plan":"pro","note":null}"#,
            r#"{"id":1,"plan":"pro"}"#,
            "UserCard { id: 1, plan: pro }",
            "true",
            "UserPatch { id: Some(1), email: Some(***), plan: Some(pro), note: None, created_at: Some(today) }",
            "Brief { plan: Some(pro), note: None }",
            "Plan { plan: pro }",
            "Ok(Change { email: Some(***), plan: Some(free), note: None })",
            "Ok(Change { email: None, plan: None, note: None })",
            "Page { items: [a, b], total: 2 } true",
            "Counts { items: Some([1]), total: Some(1) }",
            "User { id: 2, email: ***, plan: pro, note: None, created_at: now }",
        ]
    );
    // A derived struct may come before the struct it is derived from.
    assert_eq!(
        lines(
            "struct A = B pick(x) derives Show\nstruct B = C omit(y) derives Show\nstruct C { x: Int, y: Int }\npub fn main() with Stdio { print(\"${A.from(B.from(C { x: 1, y: 2 }))}\") }"
        ),
        ["A { x: 1 }"]
    );
    // `derives` is not copied: a derived struct has what it says.
    let e = compile_err(
        "struct U derives Show { a: Int }\nstruct A = U pick(a)\npub fn main() with Stdio { print(\"${A { a: 1 }}\") }",
    );
    assert!(e.contains("it does not implement trait 'Show'"), "{e}");
    // A derived struct's `derives` checks its fields like any struct's.
    let e = compile_err(
        "struct U { s: Secret[String] }\nstruct A = U partial derives Show\npub fn main() {}",
    );
    assert!(e.contains("2:30:"), "{e}");
    // `omit`, `pick` and `partial` are names elsewhere.
    assert_eq!(
        call(
            "pub fn f(omit: Int, pick: Int, partial: Int) -> Int = omit + pick + partial",
            "f",
            &[1, 2, 3]
        ),
        Some(6)
    );
}

/// Each error of a derived struct, where it points.
#[test]
fn derived_structs_report_what_they_cannot_copy() {
    let user = "struct User { id: Int, name: String }\n";
    for (src, error) in [
        (
            "struct A = User\n",
            "2:16: expected `omit(...)`, `pick(...)`, `partial` or `+`",
        ),
        (
            "struct A = User omit(id, id)\n",
            "2:26: 'id' is named twice",
        ),
        (
            "struct A = User pick(id) omit(name)\n",
            "2:26: expected `+`, `partial`, `derives` or a new line",
        ),
        (
            "struct A = User partial omit(id)\n",
            "2:25: expected `derives` or a new line",
        ),
        (
            "struct A = User pick(id) { x: Int }\n",
            "2:26: expected `+`, `partial`, `derives` or a new line",
        ),
        (
            "struct A = User pick(nope)\n",
            "2:22: 'User' has no field 'nope'",
        ),
        (
            "struct A = User omit(id, name)\n",
            "2:1: 'A' would have no fields: a derived struct keeps at least one field of 'User'",
        ),
        (
            "struct E {}\nstruct A = E partial\n",
            "3:1: 'A' would have no fields",
        ),
        (
            "struct A = Nope pick(id)\n",
            "2:12: 'Nope' is not a struct of this program or of a package it imports, so 'A' cannot be derived from it",
        ),
        (
            "struct A = Int pick(id)\n",
            "2:12: 'Int' is not a struct of this program",
        ),
        (
            "struct A = List[Int] partial\n",
            "2:12: 'List' is not a struct of this program",
        ),
        (
            "enum E { X }\nstruct A = E partial\n",
            "3:12: 'E' is an enum: a struct is derived only from a struct",
        ),
        (
            "struct A = User[Int] partial\n",
            "2:12: type 'User' takes 0 type argument(s), but 1 were given",
        ),
        (
            "struct P[T] { x: T }\nstruct A = P partial\n",
            "3:12: type 'P' takes 1 type argument(s), but 0 were given",
        ),
        (
            "struct A = A pick(id)\n",
            "2:1: 'A' is derived from itself: A = A",
        ),
        (
            "struct A = B pick(id)\nstruct B = A pick(id)\n",
            "2:1: 'A' is derived from itself: A = B = A",
        ),
        (
            "struct A = User pick(id) derives Clone\n",
            "2:34: cannot derive 'Clone'",
        ),
        (
            "struct A = User pick(id) derives Json\n",
            "`Json` is the trait of the standard package: to derive it, add `import \"std/json\"`",
        ),
        (
            "@json(strict) struct A = User pick(id)\n",
            "`@json` is read by `derives Json`, which 'A' does not have",
        ),
        (
            "struct A = User pick(id)\nstruct A { b: Int }\n",
            "type 'A' is defined twice",
        ),
        (
            "struct A = User pick(id)\nimpl A { fn from(x: Int) -> A = A { id: x } }\n",
            "3:10: method 'from' is defined twice for type A",
        ),
    ] {
        let e = compile_err(&format!("{user}{src}pub fn main() {{}}"));
        assert!(e.contains(error), "{src}: {e}");
    }
}

/// Across packages a derived struct keeps only what it may see: no private
/// field, and nothing of an opaque struct. Its own package's keep `private`.
#[test]
fn derived_structs_keep_only_what_their_package_may_see() {
    let root = std::env::temp_dir().join(format!("ayu-derived-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("ayu.toml", "");
    write(
        "acct/acct.ayu",
        "pub enum Plan derives Show { Free, Pro }\nstruct Token derives Show { t: Int }\n\
         pub struct Account { id: Int, plan: Plan, private hash: String, token: Token }\n\
         pub opaque struct Admin { id: Int }\nstruct Hidden { x: Int }\n\
         pub struct View = Account omit(hash) derives Show\n\
         pub struct Mine = Account pick(id, hash)\n\
         pub fn account() -> Account = Account { id: 7, plan: Pro, hash: \"h\", token: Token { t: 1 } }\n\
         pub fn mine() -> Mine = Mine.from(account())\n\
         pub fn hash(m: Mine) -> String = m.hash\n",
    );
    // The main package's own `Plan` and `Token` are not the package's.
    write(
        "main.ayu",
        "import \"acct\"\nenum Plan { Mine }\nstruct Token { u: Int }\n\
         struct Card = acct.Account pick(id, plan, token) derives Show\n\
         struct Small = acct.View pick(plan) partial derives Show\n\
         pub fn main() with Stdio {\n  print(\"${Card.from(acct.account())}\")\n  print(\"${acct.View.from(acct.account())}\")\n  print(\"${Small.from(acct.View.from(acct.account()))}\")\n  print(acct.hash(acct.mine()))\n}\n",
    );
    let program = load(&root.join("main.ayu"), ayu::Mode::Build).unwrap();
    let out: Vec<String> = run(&ayu::generate(&program), "main", &[], false)
        .unwrap()
        .1
        .output
        .iter()
        .map(|v| v.to_string())
        .collect();
    assert_eq!(
        out,
        [
            "Card { id: 7, plan: Pro, token: Token { t: 1 } }",
            "View { id: 7, plan: Pro, token: Token { t: 1 } }",
            "Small { plan: Some(Pro) }",
            "h",
        ]
    );
    for (body, error) in [
        (
            "struct C = acct.Account pick(id, hash)",
            "2:34: 'hash' is a private field of 'acct.Account', hidden outside its package \"acct\"",
        ),
        (
            "struct C = acct.Account omit(id)",
            "2:1: 'C' would keep 'hash', a private field of 'acct.Account', hidden outside its package \"acct\"; leave it out with `omit(hash)`",
        ),
        ("struct C = acct.Account partial", "'C' would keep 'hash'"),
        (
            "struct C = acct.Admin pick(id)",
            "2:17: 'acct.Admin' is opaque: its fields are hidden outside its package \"acct\", so no struct can be derived from it there",
        ),
        (
            "struct C = acct.Hidden pick(x)",
            "'acct.Hidden' is not a struct of this program or of a package it imports, so 'C' cannot be derived from it ('Hidden' is not `pub` in the package \"acct\")",
        ),
        (
            "fn f(m: acct.Mine) -> String = m.hash",
            "field 'hash' of 'acct.Mine' is private outside its package \"acct\"",
        ),
        (
            "fn f() -> acct.Mine = acct.Mine { id: 1, hash: \"x\" }",
            "its field 'hash' is private",
        ),
    ] {
        write(
            "main.ayu",
            &format!("import \"acct\"\n{body}\npub fn main() {{}}\n"),
        );
        let Err(e) = load(&root.join("main.ayu"), ayu::Mode::Build) else {
            panic!("{body}: expected an error")
        };
        assert!(e.contains(error), "{body}: {e}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn only_functions_that_can_hold_a_task_end_a_school() {
    let src = r#"
fn fib(n: Int) -> Int = if n < 2 { n } else { fib(n - 1) + fib(n - 2) }

// No task can be in these functions' schools.
fn early(n: Int) -> Int {
  if n < 0 {
    return 0
  }
  fib(n)
}
fn checked(n: Int) -> Result[Int, String] = if n > 40 { Err("too large") } else { Ok(fib(n)) }
fn twice(n: Int) -> Result[Int, String] {
  let a = checked(n)?
  Ok(a * 2)
}

// One can be in these: a spawn, a task handed over by a call, a school block.
fn start(n: Int) -> Task[Int] with Spawn = spawn fib(n)
fn handed(n: Int) -> Result[Int, String] with Spawn {
  let t = start(n)
  let u = start(n + 1)
  Ok(t.join()? + u.join()?)
}
fn block(n: Int) -> Result[Int, String] with Spawn {
  let (a, b) = school {
    let a = spawn early(n)
    let b = spawn twice(n)
    (a.join(), b.join())
  }
  Ok(a? + b??)
}
fn unjoined(n: Int) -> Int with Spawn {
  spawn fib(n)
  if n > 100 {
    return 1
  }
  n
}

pub fn main() -> Int with Spawn {
  let h = match handed(10) { Ok(v) => v, Err(_) => -1 }
  let b = match block(10) { Ok(v) => v, Err(_) => -1 }
  h * 1000000 + b * 1000 + unjoined(7) + early(-1)
}
"#;
    let wasm = wasm_no_trace(src);
    // fib(10) + fib(11) = 144; fib(10) + 2 * fib(10) = 165.
    assert_eq!(run(&wasm, "main", &[], false).unwrap().0, Some(144_165_007));
    let mut imports = 0;
    let mut names = Vec::new();
    let mut bodies = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
        match payload.unwrap() {
            wasmparser::Payload::ImportSection(r) => {
                imports = r
                    .into_imports()
                    .filter(|i| matches!(i.as_ref().unwrap().ty, wasmparser::TypeRef::Func(_)))
                    .count() as u32;
            }
            wasmparser::Payload::CodeSectionEntry(body) => {
                let mut called = Vec::new();
                for op in body.get_operators_reader().unwrap() {
                    if let wasmparser::Operator::Call { function_index } = op.unwrap() {
                        called.push(function_index);
                    }
                }
                bodies.push(called);
            }
            wasmparser::Payload::CustomSection(c) => {
                if let wasmparser::KnownCustom::Name(reader) = c.as_known() {
                    for part in reader {
                        if let wasmparser::Name::Function(map) = part.unwrap() {
                            for n in map {
                                let n = n.unwrap();
                                names.push((n.index, n.name.to_string()));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let index = |name: &str| names.iter().find(|(_, n)| n == name).unwrap().0;
    let end = index("ayu.school_end");
    let ends = |name: &str| {
        bodies[(index(name) - imports) as usize]
            .iter()
            .filter(|c| **c == end)
            .count()
    };
    for name in ["fib", "early", "checked", "twice", "main"] {
        assert_eq!(ends(name), 0, "{name}");
    }
    for name in ["start", "handed", "block", "unjoined"] {
        assert!(ends(name) > 0, "{name}");
    }
    // `unjoined` ends its school at its `return` and at its end.
    assert_eq!(ends("unjoined"), 2);
}

/// `struct OrderLine = Order pick(id, total) + User pick(id as user_id)`:
/// the flat row of a join, its fields part by part, and `from` taking one
/// value of each part.
#[test]
fn derived_structs_join_several_parts() {
    let src = r#"
import "std/json"

struct Order derives Show { id: Int, total: Int, user_id: Int, note: Option[String] }

struct User derives Json {
  id: Int
  @json(name: "mail", omit_none)
  email: Option[PII[String]]
  @json(name: "n")
  name: String
}

struct Shop { id: Int, city: String }

struct OrderLine = Order pick(id, total) + User pick(email) derives Show
struct Named = Order pick(id, total) + User pick(id as buyer, email as contact, name) derives Json, Show
struct Row = Order omit(note) + User pick(id as uid, name) derives Eq, Show
struct Three = Order pick(id) + User pick(name) + Shop pick(id as shop_id, city) derives Show
struct Patch = Order pick(total) + User pick(name) partial derives FromJson, Show
struct Twice = Order pick(id) + Order pick(id as again) derives Show
@json(names: "camelCase")
struct Cased = Order pick(user_id) + User pick(email as contact_mail) derives Json
struct Narrow = Three pick(name, city) derives Show

struct Paged[T] { items: List[T], total: Int }
struct Page[T] = Paged[T] pick(items) + User pick(name) derives Show

pub fn main() with Stdio {
  let o = Order { id: 1, total: 30, user_id: 9, note: None }
  let u = User { id: 9, email: Some(PII.new("a@x.example")), name: "ayu" }
  let s = Shop { id: 4, city: "Gifu" }
  print("${OrderLine.from(o, u)}")
  print("${Named.from(o, u)}")
  print(json.write(Named.from(o, u)))
  print(json.write(Named.from(o, User { id: 9, email: None, name: "x" })))
  print("${Row.from(o, u)} ${Row.from(o, u) == Row { id: 1, total: 30, user_id: 9, uid: 9, name: "ayu" }}")
  print("${Three.from(o, u, s)}")
  print("${Narrow.from(Three.from(o, u, s))}")
  print("${Patch.from(o, u)}")
  let p: Result[Patch, json.Error] = json.read("{\"n\": \"b\"}")
  print("${p}")
  print("${Twice.from(o, o)}")
  print(json.write(Cased.from(o, u)))
  print("${Page.from(Paged { items: [1, 2].to_list(), total: 2 }, u)}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "OrderLine { id: 1, total: 30, email: Some(***) }",
            "Named { id: 1, total: 30, buyer: 9, contact: Some(***), name: ayu }",
            r#"{"id":1,"total":30,"buyer":9,"contact":"a@x.example","n":"ayu"}"#,
            r#"{"id":1,"total":30,"buyer":9,"n":"x"}"#,
            "Row { id: 1, total: 30, user_id: 9, uid: 9, name: ayu } true",
            "Three { id: 1, name: ayu, shop_id: 4, city: Gifu }",
            "Narrow { name: ayu, city: Gifu }",
            "Patch { total: Some(30), name: Some(ayu) }",
            "Ok(Patch { total: None, name: Some(b) })",
            "Twice { id: 1, again: 1 }",
            r#"{"userId":9,"contactMail":"a@x.example"}"#,
            "Page { items: [1, 2], name: ayu }",
        ]
    );
    // With several parts, `from` takes one value of each, in order.
    let e = compile_err(
        "struct O { id: Int }\nstruct U { uid: Int }\nstruct L = O + U\nfn f(o: O) -> L = L.from(o)\npub fn main() {}",
    );
    assert!(
        e.contains("'from' takes 2 argument(s), but 1 were given"),
        "{e}"
    );
    let e = compile_err(
        "struct O { id: Int }\nstruct U { uid: Int }\nstruct L = O + U\nfn f(o: O, u: U) -> L = L.from(u, o)\npub fn main() {}",
    );
    assert!(
        e.contains("4:32: type mismatch: expected O, found U"),
        "{e}"
    );
    // `as` is a name elsewhere.
    assert_eq!(
        call("pub fn f(as: Int) -> Int = as + 1", "f", &[1]),
        Some(2)
    );
}

/// Each error of a derived struct of several parts, where it points.
#[test]
fn derived_structs_of_several_parts_report_what_they_cannot_join() {
    let types = "struct O { id: Int, total: Int }\nstruct U { id: Int, name: String }\n";
    for (src, error) in [
        (
            "struct A = O + U\n",
            "3:16: 'A' would have two fields named 'id': 'O.id' and 'U.id'; rename one with `pick(id as ...)`",
        ),
        (
            "struct A = O pick(id) + U pick(name, id)\n",
            "3:38: 'A' would have two fields named 'id': 'O.id' and 'U.id'; rename one with `pick(id as ...)`",
        ),
        (
            "struct A = U pick(id as name, name)\n",
            "3:31: 'A' would have two fields named 'name': 'U.id' and 'U.name'; rename one with `pick(name as ...)`",
        ),
        (
            "struct A = O omit(id) + U pick(id as total)\n",
            "3:32: 'A' would have two fields named 'total': 'O.total' and 'U.id'",
        ),
        (
            "struct A = O + U omit(id, name)\n",
            "3:16: 'A' would keep no field of 'U': each part of a derived struct keeps at least one",
        ),
        (
            "struct A = O + Nope\n",
            "3:16: 'Nope' is not a struct of this program or of a package it imports, so 'A' cannot be derived from it",
        ),
        (
            "enum E { X }\nstruct A = O + E\n",
            "4:16: 'E' is an enum: a struct is derived only from a struct",
        ),
        (
            "struct A = O + U pick(nope as x)\n",
            "3:23: 'U' has no field 'nope'",
        ),
        (
            "struct P[T] { x: T }\nstruct A = O + P\n",
            "4:16: type 'P' takes 1 type argument(s), but 0 were given",
        ),
        (
            "struct A = O + B pick(id)\nstruct B = A pick(id)\n",
            "3:1: 'A' is derived from itself: A = B = A",
        ),
        (
            "struct A = O pick(id) + A pick(id as x)\n",
            "3:1: 'A' is derived from itself: A = A",
        ),
        (
            "struct A = O omit(id as x)\n",
            "3:22: a field is renamed only in `pick(...)`: `pick(x as y)`",
        ),
        (
            "struct A = O pick(id as id)\n",
            "3:25: 'id' is renamed to itself",
        ),
        (
            "struct A = O pick(id as)\n",
            "3:24: expected the field's new name",
        ),
        (
            "struct A = O pick(id as X)\n",
            "3:25: expected the field's new name",
        ),
        (
            "struct A = O pick(id as x, id)\n",
            "3:28: 'id' is named twice",
        ),
        (
            "struct A = O partial + U\n",
            "3:22: expected `derives` or a new line",
        ),
        (
            "struct A = O + U pick(name) x\n",
            "3:29: expected `+`, `partial`, `derives` or a new line",
        ),
        (
            "struct A = O + U x\n",
            "3:18: expected `omit(...)`, `pick(...)`, `+`, `partial`, `derives` or a new line",
        ),
        (
            "struct A = O +\n",
            "4:1: expected the struct to derive from",
        ),
        (
            "struct A = O + pick(id)\n",
            "3:16: expected the struct to derive from",
        ),
        ("struct A = O pick(id)\n  + U pick(name)\n", "4:3: expected"),
        (
            "struct A = O pick(id) + U pick(name)\nimpl A { fn from(o: O) -> A = A { id: o.id, name: \"\" } }\n",
            "4:10: method 'from' is defined twice for type A",
        ),
    ] {
        let e = compile_err(&format!("{types}{src}pub fn main() {{}}"));
        assert!(e.contains(error), "{src}: {e}");
    }
}

/// Parts from another package follow the rules of one part each: no
/// private field, nothing of an opaque struct, and their types as that
/// package names them.
#[test]
fn derived_structs_join_parts_of_other_packages() {
    let root = std::env::temp_dir().join(format!("ayu-derived-joins-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("ayu.toml", "");
    write(
        "acct/acct.ayu",
        "pub enum Plan derives Show { Free, Pro }\n\
         pub struct Account { id: Int, plan: Plan, private hash: String }\n\
         pub opaque struct Admin { id: Int }\n\
         pub struct Pair = Account pick(id, hash as secret) + Account pick(plan) derives Show\n\
         pub fn account() -> Account = Account { id: 7, plan: Pro, hash: \"h\" }\n\
         pub fn pair() -> Pair = Pair.from(account(), account())\n",
    );
    write(
        "main.ayu",
        "import \"acct\"\nenum Plan { Mine }\nstruct Order { id: Int, total: Int }\n\
         struct Line = Order + acct.Account pick(id as account_id, plan) derives Show\n\
         pub fn main() with Stdio {\n  print(\"${Line.from(Order { id: 1, total: 2 }, acct.account())}\")\n  print(\"${acct.pair()}\")\n}\n",
    );
    let program = load(&root.join("main.ayu"), ayu::Mode::Build).unwrap();
    let out: Vec<String> = run(&ayu::generate(&program), "main", &[], false)
        .unwrap()
        .1
        .output
        .iter()
        .map(|v| v.to_string())
        .collect();
    assert_eq!(
        out,
        [
            "Line { id: 1, total: 2, account_id: 7, plan: Pro }",
            "Pair { id: 7, secret: h, plan: Pro }",
        ]
    );
    for (body, error) in [
        (
            "struct O { id: Int }\nstruct C = O + acct.Account pick(hash as h)",
            "3:34: 'hash' is a private field of 'acct.Account', hidden outside its package \"acct\"",
        ),
        (
            "struct O { x: Int }\nstruct C = O + acct.Account",
            "3:1: 'C' would keep 'hash', a private field of 'acct.Account', hidden outside its package \"acct\"; leave it out with `omit(hash)`",
        ),
        (
            "struct O { x: Int }\nstruct C = O + acct.Admin",
            "3:21: 'acct.Admin' is opaque",
        ),
        (
            "fn f(p: acct.Pair) -> String = p.secret",
            "field 'secret' of 'acct.Pair' is private outside its package \"acct\"",
        ),
    ] {
        write(
            "main.ayu",
            &format!("import \"acct\"\n{body}\npub fn main() {{}}\n"),
        );
        let Err(e) = load(&root.join("main.ayu"), ayu::Mode::Build) else {
            panic!("{body}: expected an error")
        };
        assert!(e.contains(error), "{body}: {e}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// The flat row of a join read into a derived struct of several parts, by
/// `std/db` against a real Postgres (`AYU_DB_TEST_URL`), and compared with
/// the statement by `ayu check --db`, which sees an ordinary struct.
#[test]
fn std_db_reads_a_join_into_a_derived_struct_of_several_parts() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let types = "import \"std/db\"\nimport \"std/json\"\n\n\
        struct Order { id: Int, total: Int, user_id: Int }\n\
        struct User { id: Int, email: PII[String], plan: String }\n\
        struct OrderRow = Order pick(id, total) + User pick(id as buyer, email) derives FromJson, Show\n\n";
    let join = "select o.id, o.total, u.id as buyer, u.email from ayu_join_orders o join ayu_join_users u on u.id = o.user_id";
    let src = format!(
        "{types}fn go() -> Result[Array[OrderRow], db.Error] with Db {{\n\
         \x20 let pool = db.pool(Secret.new(\"{url}\")).open()?\n\
         \x20 let _ = pool.run(t\"drop table if exists ayu_join_orders\")?\n\
         \x20 let _ = pool.run(t\"drop table if exists ayu_join_users\")?\n\
         \x20 let _ = pool.run(t\"create table ayu_join_users (id bigint primary key, email text not null, plan text not null)\")?\n\
         \x20 let _ = pool.run(t\"create table ayu_join_orders (id bigint primary key, total bigint not null, user_id bigint not null references ayu_join_users)\")?\n\
         \x20 let _ = pool.run(t\"insert into ayu_join_users values (7, 'a@x.example', 'pro')\")?\n\
         \x20 let _ = pool.run(t\"insert into ayu_join_orders values (1, 30, 7), (2, 45, 7)\")?\n\
         \x20 let rows: Array[OrderRow] = pool.rows(t\"{join} order by o.id\")?\n\
         \x20 Ok(rows)\n}}\n\n\
         pub fn main() with Db, Stdio {{\n  print(\"${{go()}}\")\n}}\n"
    );
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "Ok([OrderRow { id: 1, total: 30, buyer: 7, email: *** }, OrderRow { id: 2, total: 45, buyer: 7, email: *** }])"
        ]
    );
    let dir = std::env::temp_dir().join(format!("ayu-db-join-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let check = |name: &str, body: &str| {
        let file = dir.join(name);
        std::fs::write(
            &file,
            format!(
                "{types}fn go(pool: db.Pool) -> Result[(), db.Error] with Db {{\n{body}  Ok(())\n}}\n\npub fn main() {{}}\n"
            ),
        )
        .unwrap();
        ayu_cli(&["check", file.to_str().unwrap(), "--db", &url])
    };
    let (ok, out, err) = check(
        "fits.ayu",
        &format!("  let a: Array[OrderRow] = pool.rows(t\"{join}\")?\n"),
    );
    assert!(ok, "{out}{err}");
    assert!(
        out.contains("1 statement(s) checked against the database"),
        "{out}"
    );
    let (ok, _, err) = check(
        "refused.ayu",
        "  let a: Array[OrderRow] = pool.rows(t\"select o.id, o.total, u.id, u.email from ayu_join_orders o join ayu_join_users u on u.id = o.user_id\")?\n",
    );
    assert!(!ok && err.contains("two columns are named `id`"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
    let src = format!(
        "fn go() -> Result[Int, db.Error] with Db {{\n  let pool = db.pool(Secret.new(\"{url}\")).open()?\n  let _ = pool.run(t\"drop table ayu_join_orders\")?\n  pool.run(t\"drop table ayu_join_users\")\n}}\npub fn main() with Db, Stdio {{ print(\"${{go()}}\") }}\n"
    );
    assert_eq!(
        printed(&format!("import \"std/db\"\n{src}"))[0].to_string(),
        "Ok(0)"
    );
}

// ------------------------------------------------------- struct patterns

/// `let Point { x, y } = p` and `Point { x: 0, y }` in a match: a struct
/// taken apart, naming every field.
#[test]
fn struct_patterns_take_a_struct_apart() {
    let src = r#"
struct Point { x: Int, y: Int }
struct Line { from: Point, to: Point, label: String }
struct Page[T] { items: List[T], total: Int }

fn norm(Point { x, y }: Point) -> Int = x * x + y * y

fn axis(p: Option[Point]) -> String = match p {
  Some(Point { x: 0, y: 0 }) => "origin",
  Some(Point { x: 0, y }) => "on the y axis at ${y}",
  Some(Point { x, y: 0 }) => "on the x axis at ${x}",
  Some(Point { x: _, y: _ }) => "elsewhere",
  None => "nowhere",
}

pub fn main() with Stdio {
  let p = Point { x: 3, y: 4 }
  let Point { x, y: why } = p
  print("${x} ${why} ${norm(p)}")
  let Line { from: Point { x: x1, y: y1 }, to, label } = Line { from: p, to: Point { x: 1, y: 2 }, label: "l" }
  print("${x1} ${y1} ${to.x} ${label}")
  for Point { x, y } in [Point { x: 1, y: 2 }, Point { x: 5, y: 6 }].to_list() {
    print("${x + y}")
  }
  for (n, Point { x, y: _ }) in [(10, Point { x: 1, y: 2 })].to_list() {
    print("${n + x}")
  }
  let f = fn(Point { x, y }: Point) -> Int { x - y }
  print("${f(Point { x: 9, y: 2 })}")
  for q in [Some(Point { x: 0, y: 0 }), Some(Point { x: 0, y: 7 }), Some(Point { x: 2, y: 0 }), Some(p), None].to_list() {
    print(axis(q))
  }
  let Page { items, total } = Page { items: ["a", "b"].to_list(), total: 2 }
  print("${items} ${total}")
  let Page { items: nums, total: _ } = Page { items: [1].to_list(), total: 1 }
  print("${nums}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "3 4 25",
            "3 4 1 l",
            "3",
            "11",
            "11",
            "7",
            "origin",
            "on the y axis at 7",
            "on the x axis at 2",
            "elsewhere",
            "nowhere",
            "[a, b] 2",
            "[1]",
        ]
    );
}

/// A struct pattern names every field: one left out is an error that lists
/// them, and so are a field named twice, one the struct does not have, and
/// `..`.
#[test]
fn struct_patterns_name_every_field() {
    let with = |pat: &str| {
        compile_err(&format!(
            "struct Point {{ x: Int, y: Int, z: Int }}\nfn f(p: Point) -> Int {{\n  let {pat} = p\n  0\n}}\n"
        ))
    };
    for (pat, error) in [
        (
            "Point { x }",
            "3:7: this pattern for 'Point' does not name its fields 'y', 'z': a struct pattern names every field; write `y: _, z: _` for one left out on purpose",
        ),
        (
            "Point { x, y }",
            "does not name its field 'z': a struct pattern names every field; write `z: _`",
        ),
        (
            "Point { x, y, z, w }",
            "3:24: struct 'Point' has no field 'w'; its fields are x, y, z",
        ),
        (
            "Point { x, y: x, z, x: _ }",
            "3:27: field 'x' is named twice in this pattern",
        ),
        (
            "Point { x, y: a, z: a }",
            "'a' is bound twice in this pattern",
        ),
        (
            "Point { x, .. }",
            "3:18: a struct pattern names every field, so that a field added to the struct is an error here rather than ignored: there is no `..`; name every field, with `f: _` for one left out on purpose",
        ),
        ("Pointe { x, y, z }", "unknown struct 'Pointe'"),
        (
            "Point { x: Some(a), y, z }",
            "constructor 'Some' belongs to Option, but the value has type Int",
        ),
    ] {
        let e = with(pat);
        assert!(e.contains(error), "{pat}: {e}");
    }
    let e = compile_err(
        "struct A { x: Int }\nstruct B { x: Int }\nfn f(a: A) -> Int = match a { B { x } => x }\n",
    );
    assert!(
        e.contains("a pattern for the struct 'B', but the value has type A"),
        "{e}"
    );
    let e = compile_err("fn f(o: Option[Int]) -> Int = match o { Some { x } => x, None => 0 }\n");
    assert!(e.contains("'Some' is not a struct"), "{e}");
    // A `let` or `for` pattern must match every value.
    let e = compile_err(
        "struct P { a: Option[Int], b: Int }\nfn f(p: P) -> Int {\n  let P { a: Some(n), b } = p\n  n + b\n}\n",
    );
    assert!(
        e.contains("non-exhaustive match: not covered: P { a: None, b: _ }"),
        "{e}"
    );
    let e = compile_err(
        "struct P { a: Option[Int], b: Int }\nfn f(ps: List[P]) {\n  for P { a: Some(n), b } in ps { }\n}\n",
    );
    assert!(
        e.contains("a `for` pattern must match every element"),
        "{e}"
    );
}

/// Exhaustiveness looks inside struct patterns, and its witness is one.
#[test]
fn struct_patterns_in_exhaustive_matches() {
    let src = "struct S { a: Bool, b: Option[Int] }\nfn f(s: S) -> Int = match s {\n  S { a: true, b: _ } => 1\n  S { a: false, b: Some(n) } => n\n}\n";
    let e = compile_err(src);
    assert!(
        e.contains("non-exhaustive match: not covered: S { a: false, b: None }"),
        "{e}"
    );
    let src = "struct S { a: Bool, b: Bool }\nfn f(o: Option[S]) -> Int = match o {\n  Some(S { a: true, b }) => 1\n  None => 0\n}\n";
    let e = compile_err(src);
    assert!(
        e.contains("not covered: Some(S { a: false, b: true })"),
        "{e}"
    );
    let src = "struct S { a: Bool, b: Bool }\npub fn f(x: Int, y: Int) -> Int = match (S { a: x > 0, b: y > 0 }) {\n  S { a: true, b: true } => 1\n  S { a: true, b: false } => 2\n  S { a: false, b: _ } => 3\n}\n";
    assert_eq!(call(src, "f", &[1, -1]), Some(2));
    assert_eq!(call(src, "f", &[-1, 1]), Some(3));
}

/// A struct of another package: taken apart by its name with the package's,
/// unless it is opaque or has a private field.
#[test]
fn struct_patterns_across_packages() {
    let root = std::env::temp_dir().join(format!("ayu-struct-patterns-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("ayu.toml", "");
    write(
        "db/db.ayu",
        "pub struct Row[T] { id: Int, value: T }\npub opaque struct Conn { fd: Int }\npub struct User { name: String, private hash: Int }\n\
         pub fn row(id: Int) -> Row[String] = Row { id: id, value: \"v${id}\" }\n\
         pub fn conn() -> Conn = Conn { fd: 3 }\n\
         pub fn user() -> User = User { name: \"x\", hash: 1 }\n",
    );
    write(
        "main.ayu",
        "import \"db\"\npub fn main() -> Int {\n  let db.Row { id, value } = db.row(4)\n  match db.row(5) {\n    db.Row { id: 5, value: v } => id + v.len() + value.len()\n    db.Row { id: _, value: _ } => 0\n  }\n}\n",
    );
    let program = load(&root.join("main.ayu"), ayu::Mode::Build).unwrap();
    assert_eq!(
        run(&ayu::generate(&program), "main", &[], false).unwrap().0,
        Some(8)
    );
    for (body, error) in [
        (
            "pub fn main() -> Int {\n  let db.Conn { fd } = db.conn()\n  fd\n}",
            "'db.Conn' cannot be taken apart outside its package \"db\": it is opaque, so its fields are hidden; use its methods",
        ),
        (
            "pub fn main() -> Int {\n  let db.User { name, hash: _ } = db.user()\n  name.len()\n}",
            "'db.User' cannot be taken apart outside its package \"db\": its field 'hash' is private",
        ),
    ] {
        write("main.ayu", &format!("import \"db\"\n{body}\n"));
        let Err(e) = load(&root.join("main.ayu"), ayu::Mode::Build) else {
            panic!("{body}: expected an error")
        };
        assert!(e.contains(error), "{body}: {e}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// Taking apart a linear struct uses it, and each linear field it binds
/// must then be used once.
#[test]
fn struct_patterns_of_linear_structs() {
    let src = "linear struct Tx { id: Int }\nimpl Tx { fn commit(self) -> Int = self.id }\nlinear struct Pair { a: Tx, b: Tx, n: Int }\n\
               fn pair() -> Pair = Pair { a: Tx { id: 1 }, b: Tx { id: 2 }, n: 3 }\n";
    let ok = format!(
        "{src}pub fn main() -> Int {{\n  let Pair {{ a, b, n }} = pair()\n  a.commit() + b.commit() + n\n}}\n"
    );
    assert_eq!(call(&ok, "main", &[]), Some(6));
    for (body, error) in [
        (
            "let Pair { a, b, n } = pair()\na.commit() + n",
            "`b` (a linear `Tx`) is not used",
        ),
        (
            "let Pair { a, b: _, n } = pair()\na.commit() + n",
            "`_` drops a linear `Tx`",
        ),
        (
            "let p = pair()\nlet Pair { a, b, n } = p\na.commit() + b.commit() + p.n",
            "`p` is read after it was used",
        ),
    ] {
        let e = compile_err(&format!("{src}pub fn main() -> Int {{\n{body}\n}}\n"));
        assert!(e.contains(error), "{body}: {e}");
    }
}

/// Struct patterns release what they take apart: an owned scrutinee's fields
/// move to the variables, a borrowed one's are shared.
#[test]
fn struct_patterns_free_what_they_take_apart() {
    let src = r#"
struct Person { name: String, tags: List[String], age: Int }
struct Wrap { inner: Person, note: String }

fn make(i: Int) -> Wrap = Wrap { inner: Person { name: "p${i}", tags: ["t${i}"].to_list(), age: i }, note: "n${i}" }

// The scrutinee is a temporary: the arm owns it.
fn owned(i: Int) -> Int = match make(i) {
  Wrap { inner: Person { name, tags: _, age }, note } => name.len() + note.len() + age - age
}

// A field moves out of the value taken apart.
fn kept(i: Int) -> String {
  let Wrap { inner: Person { name, tags: _, age: _ }, note: _ } = make(i)
  name
}

// A borrowed parameter: what the patterns bind is borrowed too.
fn shared(w: Wrap) -> Int {
  let Wrap { inner, note: _ } = w
  let Person { name: _, tags, age: _ } = inner
  tags.len() + w.note.len()
}

pub fn churn(n: Int) -> Int {
  var total = 0
  var i = 0
  while i < n {
    total = total + owned(i) + kept(i).len() + shared(make(i))
    i = i + 1
  }
  total
}
"#;
    let wasm = wasm(src);
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        let digits = |i: i64| i.to_string().len() as i64;
        assert_eq!(result, Some((0..n).map(|i| 4 * (1 + digits(i)) + 1).sum()));
        host.memory_pages
    };
    let small = pages(100);
    assert_eq!(pages(20_000), small, "taken-apart structs were not freed");
}

/// The reason struct patterns name every field: a derived struct gains a
/// field when its source does, and the code that takes it apart must then
/// say what to do with it.
#[test]
fn struct_patterns_of_derived_structs() {
    let program = |customer: &str| {
        format!(
            r#"
struct Customer {{
{customer}
}}

struct Patch = Customer omit(id) partial

fn set(column: String, value: Option[String]) -> List[String] = match value {{
  Some(v) => ["${{column}} = ${{v}}"].to_list(),
  None => [].to_list(),
}}

fn changes(patch: Patch) -> List[String] {{
  let Patch {{ plan, email }} = patch
  set("email", email).fold(set("plan", plan), fn(all: List[String], s: String) -> List[String] {{ all.append(s) }})
}}

pub fn main() with Stdio {{
  print("${{changes(Patch {{ plan: Some("pro"), email: None }})}}")
}}
"#
        )
    };
    let before = "  id: Int\n  plan: String\n  email: String";
    assert_eq!(lines(&program(before)), ["[plan = pro]"]);
    let after = "  id: Int\n  plan: String\n  email: String\n  phone: String";
    let e = compile_err(&program(after));
    assert!(
        e.contains("this pattern for 'Patch' does not name its field 'phone': a struct pattern names every field; write `phone: _` for one left out on purpose"),
        "{e}"
    );
}

/// An `Err(e)` inside a struct pattern binds the error with its provenance.
#[test]
fn struct_patterns_keep_an_errors_provenance() {
    let src = r#"struct Job { name: String, result: Result[Int, String] }

fn fail() -> Result[Int, String] = Err("boom")

fn run() -> Result[Int, String] {
  let n = fail()?
  Ok(n)
}

pub fn main() with Stdio {
  match (Job { name: "a", result: run() }) {
    Job { name, result: Ok(n) } => print("${name} ${n}"),
    Job { name, result: Err(e) } => log_error(t"${name} ${e}"),
  }
}
"#;
    let src = src.replace("with Stdio", "with Stdio, Log");
    let (out, _) = run_logs("struct-pattern", &src, &[], &[]);
    let line = timeless(out.trim());
    assert!(
        line.ends_with(r#""err.trace":["main.ayu:3 fail","main.ayu:6 run"],"err.notes":[]}"#),
        "{line}"
    );
}

#[test]
fn tasks_keep_freed_objects_and_pass_them_on_in_batches() {
    // A task allocates from and frees to its own cache, and only full
    // batches go through the shared lists. Whatever the direction (task to
    // task, task to the calling thread and back, tasks that end and leave
    // their caches), what one thread frees another must be able to take, or
    // memory would grow with the work done.
    let wasm = wasm(&std::fs::read_to_string("tests/data/thread_cache.ayu").unwrap());
    // "t-i": three letters for i < 10, four for 10 <= i < 100.
    let list = |n: i64| 3 * n.min(10) + 4 * (n - 10).max(0);
    for (func, small, large, expected) in [
        (
            "one_way",
            200,
            20_000,
            &(|n: i64| n * list(40)) as &dyn Fn(i64) -> i64,
        ),
        ("with_main", 200, 20_000, &|n: i64| n * (list(40) + list(7))),
        ("many", 30, 3_000, &|n: i64| n * list(20)),
    ] {
        let pages = |n: i64| {
            let (result, host) = run(&wasm, func, &[n], false).unwrap();
            assert_eq!(result, Some(expected(n)), "{func}({n})");
            host.memory_pages
        };
        let few = pages(small);
        for _ in 0..3 {
            let many = pages(large);
            assert!(
                many <= few + 2,
                "{func}: {few} pages for {small}, {many} for {large}"
            );
        }
    }
}

#[test]
fn a_thread_that_sleeps_on_a_channel_is_woken() {
    // A send, a receive and a close wake only the threads counted as
    // sleeping. Every kind of sleeper is here (a receiver, an unbuffered
    // sender, a sender waiting for room, a select), many times over: one
    // that was not counted would not get its value.
    let wasm = wasm(&std::fs::read_to_string("tests/data/chan_sleepers.ayu").unwrap());
    for n in [1, 50, 3000] {
        let expected = n + (0..n).sum::<i64>() + (0..n).map(|i| 1_000_000 + i).sum::<i64>();
        for _ in 0..3 {
            let (result, _) = run(&wasm, "every_way", &[n], false).unwrap();
            assert_eq!(result, Some(expected), "every_way({n})");
        }
    }
}

#[test]
fn a_school_throws_a_failure_at_the_same_spawn_as_when_it_walked_its_list_each_time() {
    // A school walks its list of tasks only when it has to. Each function
    // gives the steps it reached (1, 2, 4) plus 1000 for having failed, with
    // 0, a few and more than sixteen live tasks in the list.
    let wasm = wasm(&std::fs::read_to_string("tests/data/school_walks.ayu").unwrap());
    for n in [0, 5, 40] {
        for (func, steps) in [
            // Thrown at the spawn after the failure.
            ("among_live", 1001),
            // Held by code: left for the end of the school.
            ("held_then_dropped", 1007),
            ("handed_a_failed_task", 1007),
        ] {
            let (result, _) = run(&wasm, func, &[n], false).unwrap();
            assert_eq!(result, Some(steps), "{func}({n})");
        }
    }
    // Tasks that have ended are still freed as the school goes on.
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        assert_eq!(result, Some(n));
        host.memory_pages
    };
    let (few, many) = (pages(200), pages(3000));
    assert!(
        many <= few + 2,
        "{few} pages for 200 tasks, {many} for 3000"
    );
}

#[test]
fn each_package_is_compiled_with_its_own_language_version() {
    use std::path::Path;
    use std::process::Command;
    let base = std::env::temp_dir().join(format!("ayu-lang-version-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let mirror = base.join("mirror");
    let write = |path: &Path, text: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let git = |dir: &Path, args: &[&str]| {
        let ok = Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    let release = |dir: &Path, tag: &str| {
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-qm", tag]);
        git(dir, &["tag", "-f", tag]);
    };
    // ayu-old has no ayu.toml at all: it is compiled as the oldest version,
    // and the project is not warned about it.
    let old = mirror.join("github.com/someone/ayu-old");
    std::fs::create_dir_all(&old).unwrap();
    git(&old, &["init", "-q"]);
    write(
        &old.join("old.ayu"),
        "pub fn twice(n: Int) -> Int = n * 2\n",
    );
    release(&old, "v1.0.0");
    // ayu-new v1.0.0 says 0.1; v2.0.0 needs a newer compiler.
    let new = mirror.join("github.com/someone/ayu-new");
    std::fs::create_dir_all(&new).unwrap();
    git(&new, &["init", "-q"]);
    write(&new.join("ayu.toml"), "[package]\nayu = \"0.1\"\n");
    write(&new.join("new.ayu"), "pub fn inc(n: Int) -> Int = n + 1\n");
    release(&new, "v1.0.0");
    write(&new.join("ayu.toml"), "[package]\nayu = \"0.2\"\n");
    release(&new, "v2.0.0");

    let app = base.join("app");
    write(
        &app.join("main.ayu"),
        "import \"github.com/someone/ayu-old\" as old\nimport \"github.com/someone/ayu-new\" as new\nimport \"lib\"\npub fn main() with Stdio {\n  print(\"${lib.half(new.inc(old.twice(20)))}\")\n}\n",
    );
    write(
        &app.join("lib/lib.ayu"),
        "pub fn half(n: Int) -> Int = n / 2\n",
    );
    let ayu = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
            .current_dir(&app)
            .env("AYU_HOME", base.join("home"))
            .env("AYU_GIT_MIRROR", format!("file://{}", mirror.display()))
            .args(args)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        (out.status.success(), text)
    };
    // `ayu get` in a project without a manifest writes one that says the version.
    let (ok, out) = ayu(&[
        "get",
        "github.com/someone/ayu-old",
        "github.com/someone/ayu-new@v1.0.0",
    ]);
    assert!(ok, "{out}");
    let toml = std::fs::read_to_string(app.join("ayu.toml")).unwrap();
    assert!(toml.starts_with("[package]\nayu = \"0.1\"\n"), "{toml}");
    assert_eq!(ayu(&["run", "main.ayu"]), (true, "20\n".to_string()));

    // A manifest that does not say: the oldest version, and a warning.
    let deps = toml.replace("[package]\nayu = \"0.1\"\n", "");
    write(
        &app.join("ayu.toml"),
        &format!("[package]\nname = \"app\"\n{deps}"),
    );
    let (ok, out) = ayu(&["run", "main.ayu"]);
    assert!(ok, "{out}");
    assert!(out.starts_with("20\n"), "{out}");
    assert!(
        out.contains("ayu.toml does not say which version of Ayu this package is written for, so it is compiled as 0.1, the oldest this compiler supports; add `ayu = \"0.1\"` under [package]"),
        "{out}"
    );

    // A project that needs a newer compiler stops before compiling.
    write(
        &app.join("ayu.toml"),
        &format!("[package]\nayu = \"0.2\"\n{deps}"),
    );
    let (ok, out) = ayu(&["check", "main.ayu"]);
    assert!(!ok, "{out}");
    assert!(
        out.contains(
            "this package needs ayu 0.2; this compiler supports up to 0.1: update the compiler"
        ),
        "{out}"
    );

    // A dependency's version is its own, read from its own manifest.
    write(
        &app.join("ayu.toml"),
        &format!("[package]\nayu = \"0.1\"\n{deps}"),
    );
    let (ok, out) = ayu(&["get", "github.com/someone/ayu-new@v2.0.0"]);
    assert!(ok, "{out}");
    let (ok, out) = ayu(&["run", "main.ayu"]);
    assert!(!ok, "{out}");
    assert!(
        out.contains(
            "github.com/someone/ayu-new v2.0.0 needs ayu 0.2; this compiler supports up to 0.1"
        ),
        "{out}"
    );

    // The changes gated by version.
    let (ok, out) = ayu(&["version", "--changes"]);
    assert!(
        ok && out.starts_with("no version-gated changes yet"),
        "{out}"
    );
    let (ok, out) = ayu(&["version"]);
    assert!(ok && out.contains("language version 0.1"), "{out}");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn eprint_writes_standard_error_in_order() {
    use ayu::runtime::Value;
    let src = "pub fn main() with Stdio {\n  print(1)\n  eprint(\"no\")\n  eprint(2)\n  eprint(1.5)\n  print(\"yes\")\n}";
    assert_eq!(
        printed(src),
        [
            Value::Int(1),
            Value::Stderr("no".into()),
            Value::Stderr("2".into()),
            Value::Stderr("1.5".into()),
            Value::Str("yes".into()),
        ]
    );
    let err = compile_err("pub fn main() { eprint(\"x\") }");
    assert!(err.contains("needs the capability Stdio"), "{err}");
}

// ------------------------------------------- turning tracing on and off

/// The names of the spans, and for each the index of its parent.
fn shape(spans: &[Span]) -> Vec<(String, Option<usize>, u32)> {
    spans
        .iter()
        .map(|s| (s.name.clone(), s.parent, s.tid))
        .collect()
}

#[test]
fn tracing_turned_off_keeps_no_spans_and_on_starts_a_new_trace() {
    let src = "
fn leaf(n: Int) -> Int = n + 1
fn before() -> Int = leaf(1)
fn during() -> Int = leaf(2)
fn after() -> Int = leaf(3)
pub fn main() -> Int with Log {
  let a = before()
  set_tracing(false)
  let b = during()
  set_tracing(true)
  a + b + after()
}";
    let spans = traced(src, "main", &[]);
    let names: Vec<&str> = spans.iter().map(|s| s.name.as_str()).collect();
    // Nothing of `during`; `main` and the call that turned tracing off end
    // when it is turned off, and `after` starts a trace of its own.
    assert_eq!(
        names,
        ["main", "before", "leaf", "set_tracing", "after", "leaf"],
        "{spans:#?}"
    );
    let off = spans[3].end;
    assert_eq!(spans[0].end, off, "{spans:#?}");
    assert!(spans.iter().all(|s| s.error.is_none()), "{spans:#?}");
    assert_eq!(spans[4].parent, None);
    assert!(spans[4].start >= off);
    // Its own trace id, and the one before keeps the run's.
    let otlp = ayu::trace::otlp_json(&spans, "svc", "main.ayu", 0, 7, Default::default());
    let ids: Vec<&str> = otlp
        .split("\"traceId\":\"")
        .skip(1)
        .map(|s| &s[..32])
        .collect();
    assert_eq!(ids.len(), 6);
    assert!(ids[..4].iter().all(|i| *i == ids[0]), "{ids:?}");
    assert!(ids[4] == ids[5] && ids[4] != ids[0], "{ids:?}");
    assert_eq!(ids[0], ayu::trace::trace_id(7));
    // The program computes the same either way.
    assert_eq!(call(src, "main", &[]), Some(9));
}

#[test]
fn tracing_reports_what_the_program_set() {
    let src = r#"
pub fn main() with Log, Stdio {
  let t = tracing()
  print("${t.on} ${t.ratio} ${t.exporting}")
  set_tracing(false)
  print("${tracing().on}")
  set_tracing(true)
  print("${set_trace_sampling(ratio: 0.25).is_ok()} ${tracing().ratio}")
  match set_trace_sampling(ratio: 1.5) {
    Ok(_) => print("ok")
    Err(e) => print(e)
  }
}"#;
    let options = RunOptions {
        trace: true,
        ..RunOptions::default()
    };
    let (_, host) = run_with(&wasm(src), "main", &[], options).unwrap();
    let out: Vec<String> = host.output.iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "true 1.0 true",
            "false",
            "true 0.25",
            "a sampling ratio is from 0 to 1, not 1.5"
        ]
    );
    // A run that exports nothing says so, and setting changes nothing.
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out[0], "false 1.0 false");
    assert_eq!(out[1], "false");
}

#[test]
fn sampling_keeps_whole_traces_and_decides_the_same_each_run() {
    let src = |ratio: &str| {
        format!(
            "
fn leaf(n: Int) -> Int = n
fn unit(i: Int) -> Int = leaf(i) + leaf(i)
pub fn main() -> Int with Log {{
  let _ = set_trace_sampling(ratio: {ratio})
  // Ends `main`, so that each call of `unit` starts a trace.
  set_tracing(false)
  set_tracing(true)
  var i = 0
  var s = 0
  while i < 400 {{
    s = s + unit(i)
    i = i + 1
  }}
  s
}}"
        )
    };
    let kept = |ratio: &str| -> Vec<(String, Option<usize>, u32)> {
        let spans = traced(&src(ratio), "main", &[]);
        let start = spans
            .iter()
            .position(|s| s.name == "unit")
            .unwrap_or(spans.len());
        shape(&spans[start..])
    };
    let units = |s: &[(String, Option<usize>, u32)]| s.iter().filter(|x| x.0 == "unit").count();
    assert_eq!(units(&kept("1.0")), 400);
    assert_eq!(units(&kept("0.0")), 0);
    let quarter = kept("0.25");
    let n = units(&quarter);
    assert!((60..=140).contains(&n), "{n} of 400 kept");
    // Whole traces: each kept `unit` has both its `leaf`s.
    assert_eq!(quarter.len(), 3 * n);
    // The decision depends on where the trace starts in the run (its
    // thread and its number there), so another run keeps the same ones.
    assert_eq!(kept("0.25"), quarter);
}

#[test]
fn turning_tracing_off_in_a_task_turns_it_off_in_every_thread() {
    let src = "
fn leaf(n: Int) -> Int = n + 1
fn off() with Log = set_tracing(false)
fn on() with Log = set_tracing(true)
pub fn main() -> Int with Log, Spawn {
  let a = leaf(1)
  let _ = (spawn off()).join()
  let b = leaf(2)
  let c = (spawn leaf(3)).join().unwrap_or(0)
  let _ = (spawn on()).join()
  a + b + c + leaf(4)
}";
    let spans = traced(src, "main", &[]);
    let main: Vec<&str> = spans
        .iter()
        .filter(|s| s.tid == 0)
        .map(|s| s.name.as_str())
        .collect();
    // `leaf(2)` and the task of `leaf(3)` ran while it was off; `leaf(4)`
    // after a task turned it on again, as a trace of its own.
    assert_eq!(main, ["main", "leaf", "leaf"], "{spans:#?}");
    let tasks: Vec<&str> = spans
        .iter()
        .filter(|s| s.tid != 0)
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(tasks, ["off", "set_tracing"], "{spans:#?}");
    let last = spans.iter().rposition(|s| s.tid == 0).unwrap();
    assert_eq!(spans[last].parent, None);
    // `main` ended when the task turned tracing off.
    let set = spans.iter().find(|s| s.name == "set_tracing").unwrap();
    assert_eq!(spans[0].end, set.end);
    assert!(spans.iter().all(|s| s.error.is_none()), "{spans:#?}");
}

#[test]
fn a_replay_turns_tracing_off_where_the_recorded_run_did() {
    let dir = std::env::temp_dir().join(format!("ayu-trace-toggle-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("main.ayu");
    std::fs::write(
        &program,
        r#"
fn before() -> Int = 1
fn during() -> Int = 2
pub fn main() with Log, Stdio {
  print("${before()}")
  set_tracing(false)
  print("${during()} ${tracing().exporting}")
}
"#,
    )
    .unwrap();
    let (program, rec) = (program.to_str().unwrap(), dir.join("run.ayurec"));
    let rec = rec.to_str().unwrap();
    let (ok, recorded, err) = ayu_cli(&["run", program, &format!("--record={rec}")]);
    assert!(ok, "{err}");
    // Recorded without exporting: `tracing()` answers what it answered then.
    assert_eq!(recorded, "1\n2 false\n");
    let trace = dir.join("t.json");
    let (ok, replayed, err) = ayu_cli(&["replay", rec, &format!("--trace={}", trace.display())]);
    assert!(ok, "{err}");
    assert_eq!(replayed, recorded);
    let json = std::fs::read_to_string(&trace).unwrap();
    assert!(
        json.contains("\"name\":\"before\"") && json.contains("\"name\":\"set_tracing\""),
        "{json}"
    );
    assert!(!json.contains("\"name\":\"during\""), "{json}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn only_a_function_with_log_can_turn_tracing_off() {
    let err = compile_err("pub fn main() { set_tracing(false) }");
    assert!(err.contains("needs the capability Log"), "{err}");
    let err = compile_err("pub fn main() -> Bool = tracing().on");
    assert!(err.contains("needs the capability Log"), "{err}");
    let err = compile_err("pub fn main() with Log { trace_enable(false) }");
    assert!(
        err.contains("'trace_enable' is the prelude's; call set_tracing"),
        "{err}"
    );
}

/// `ayu run` runs a module with threads on greent (SPEC §8.4): its output is
/// the same as on OS threads (`AYU_RUNTIME=threads`), and a task waiting in
/// `sleep` parks only its green thread, so five of them on one worker
/// (`AYU_WORKERS=1`) take the time of one.
#[test]
fn greent_runs_threaded_programs() {
    let dir = std::env::temp_dir().join(format!("ayu-greent-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let run = |file: &std::path::Path, env: &[(&str, &str)]| {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"));
        cmd.args(["run", file.to_str().unwrap()]);
        for (k, v) in env {
            cmd.env(k, v);
        }
        let out = cmd.output().unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    for example in ["examples/spawn.ayu", "examples/chan.ayu"] {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(example);
        let greent = run(&file, &[]);
        let threads = run(&file, &[("AYU_RUNTIME", "threads")]);
        assert!(greent.0, "{example}: {}", greent.2);
        assert_eq!(greent.1, threads.1, "{example}");
    }
    // A program that turns its tracing off and on runs there too, untraced.
    let toggles = dir.join("toggles.ayu");
    std::fs::write(
        &toggles,
        "fn off() with Log = set_tracing(false)\n\
         pub fn main() with Log, Spawn, Stdio {\n  let _ = (spawn off()).join()\n  set_tracing(true)\n  \
         let _ = set_trace_sampling(ratio: 0.5)\n  let t = tracing()\n  print(\"${t.on} ${t.ratio} ${t.exporting}\")\n}\n",
    )
    .unwrap();
    let greent = run(&toggles, &[]);
    assert!(greent.0, "{}", greent.2);
    assert_eq!(greent.1, run(&toggles, &[("AYU_RUNTIME", "threads")]).1);
    let sleepy = dir.join("sleepy.ayu");
    std::fs::write(
        &sleepy,
        "fn nap(i: Int) -> Int with Clock {\n  let _ = sleep(Duration.ms(300))\n  i\n}\n\
         pub fn main() with Stdio, Clock, Spawn {\n  let a = spawn nap(1)\n  let b = spawn nap(2)\n  let c = spawn nap(3)\n  let d = spawn nap(4)\n  let e = spawn nap(5)\n  \
         print(match (a.join(), b.join(), c.join(), d.join(), e.join()) {\n    (Ok(a), Ok(b), Ok(c), Ok(d), Ok(e)) => a + b + c + d + e\n    _ => 0\n  })\n}\n",
    )
    .unwrap();
    let started = std::time::Instant::now();
    let (ok, out, err) = run(&sleepy, &[("AYU_WORKERS", "1")]);
    let took = started.elapsed();
    assert!(ok && out == "15\n", "{out}{err}");
    assert!(took < std::time::Duration::from_millis(1300), "{took:?}");
    let (ok, _, err) = run(&sleepy, &[("AYU_WORKERS", "none")]);
    assert!(!ok && err.contains("AYU_WORKERS"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// On greent a wait of the module has no timeout (SPEC §8.2), so a
/// cancellation wakes every task it stops: the task, and those below it,
/// in a `join`, a `recv`, a `send` and a `select`, whether they wait already
/// or are about to. One that was not woken would wait for ever. On OS
/// threads the same program ends by its waits' timeouts.
#[test]
fn a_cancellation_wakes_the_tasks_below_the_cancelled_one() {
    let dir = std::env::temp_dir().join(format!("ayu-cancel-wakes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("cancel_wakes.ayu");
    let source = std::fs::read_to_string("tests/data/cancel_wakes.ayu").unwrap();
    std::fs::write(
        &file,
        format!(
            "{source}\npub fn main() with Stdio, Spawn, Clock {{ print(cancelled_families(60)) }}\n"
        ),
    )
    .unwrap();
    for (runtime, workers) in [("greent", "1"), ("greent", "4"), ("threads", "4")] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(["run", file.to_str().unwrap()])
            .env("AYU_RUNTIME", runtime)
            .env("AYU_WORKERS", workers)
            .output()
            .unwrap();
        let (stdout, stderr) = (
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
        assert!(
            out.status.success() && stdout == "60\n",
            "{runtime}, {workers} worker(s): {stdout}{stderr}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A failure on greent is reported as on OS threads (SPEC §8.4): the site
/// of a failed check in `main`, a task that stopped on a trap, which its
/// `try_join` sees as `Err` while the run goes on, and a school that finds
/// such a task when it spawns the next one.
#[test]
fn greent_reports_failures_as_threads_does() {
    let dir = std::env::temp_dir().join(format!("ayu-greent-fail-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let run = |file: &std::path::Path, runtime: &str| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(["run", file.to_str().unwrap()])
            .env("AYU_RUNTIME", runtime)
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let deep = "fn deep(n: Int) -> Int = if n == 0 { 0 } else { 1 + deep(n - 1) }\n\
                fn ratio(a: Int, b: Int) -> Int = a / b\n\
                fn nap(ms: Int) -> Int with Clock {\n  let _ = sleep(Duration.ms(ms))\n  ms\n}\n";
    let programs = [
        (
            "assert",
            "pub fn main() with Spawn {\n  let t = spawn ratio(7, 2)\n  assert_eq(t.join().unwrap_or(0), 4)\n}\n",
            "assertion failed at 9:3 in 'main': left = 3, right = 4",
        ),
        (
            "try_join",
            "pub fn main() with Stdio, Spawn {\n  let t = spawn deep(100000000)\n  let u = spawn ratio(7, 0)\n  let v = spawn ratio(7, 2)\n  \
             match t.try_join() {\n    Ok(_) => print(\"no\")\n    Err(m) => print(if m.starts_with(\"the task stopped on a Wasm trap\") { \"a trap\" } else { m })\n  }\n  \
             match u.try_join() {\n    Ok(_) => print(\"no\")\n    Err(m) => print(m)\n  }\n  print(v.join().unwrap_or(0))\n}\n",
            "",
        ),
        (
            "join",
            "pub fn main() -> Int with Spawn {\n  let t = spawn deep(100000000)\n  t.join().unwrap_or(0)\n}\n",
            "a spawned task failed: runtime error: wasm trap: call stack exhausted",
        ),
        // The sleep is for the task to have stopped: the trap is reported
        // with the stack's frames, which takes a while in a debug build on
        // a busy machine (300 ms was too short once on CI).
        (
            "school",
            "pub fn main() with Stdio, Spawn, Clock {\n  spawn deep(100000000)\n  let _ = sleep(Duration.ms(2000))\n  spawn nap(1)\n  print(\"not reached\")\n}\n",
            "a spawned task failed: runtime error: wasm trap: call stack exhausted",
        ),
    ];
    for (name, main, failure) in programs {
        let file = dir.join(format!("{name}.ayu"));
        std::fs::write(&file, format!("{deep}{main}")).unwrap();
        let greent = run(&file, "greent");
        let threads = run(&file, "threads");
        // How deep a stack overflow goes (`deep x8178`) depends on each
        // runtime's stack size, so the count of repeated frames is left out.
        let masked = |r: &(bool, String, String)| (r.0, r.1.clone(), mask_repeats(&r.2));
        assert_eq!(masked(&greent), masked(&threads), "{name}");
        assert_eq!(greent.0, failure.is_empty(), "{name}: {greent:?}");
        assert!(greent.2.contains(failure), "{name}: {greent:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `text` with the count after a repeated frame (` x8178`) replaced by `xN`.
fn mask_repeats(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find(" x") {
        out.push_str(&rest[..i + 2]);
        rest = &rest[i + 2..];
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits > 0 {
            out.push('N');
            rest = &rest[digits..];
        }
    }
    out.push_str(rest);
    out
}

/// `std/csv` folds over a file's rows a chunk at a time (SPEC §13.6): as a
/// type and as texts, a `Stop`, a row that is not the type with the line it
/// is on, a file that is not there, and an empty one.
#[test]
fn std_csv_folds_over_a_file() {
    let (ok, out, err) = ayu_cli(&["run", "examples/csv.ayu"]);
    assert!(ok, "{err}");
    for line in [
        "seats: ok 59997",
        "rows: 20001",
        "stopped at: customer 3",
        "not the type: line 2505, field 2: seats: expected an Int, found a String",
        "no file: line 0",
        "empty: line 1: there is no first row to name the fields",
    ] {
        assert!(out.lines().any(|l| l == line), "{line}: {out}");
    }
}

/// `std/gzip` folds over a file a piece at a time (SPEC §13.6), each piece
/// going on to a reader of CSV: all the rows, a `Stop`, the limit of all
/// the pieces together, a checksum that is wrong, and a file that is not
/// there.
#[test]
fn std_gzip_folds_over_a_file() {
    let (ok, out, err) = ayu_cli(&["run", "examples/gzip.ayu"]);
    assert!(ok, "{err}");
    for line in [
        "rows: 30001, free: 10000",
        "pieces before the stop: 1",
        "with a limit: Err(the gzip stands for more than 100000 bytes)",
        "changed: Err(the gzip's checksum or length is not that of its data)",
        "written a piece at a time: true",
        "no file: the file's error",
    ] {
        assert!(out.lines().any(|l| l == line), "{line}: {out}");
    }
}

/// A limit of the HTTP server or of a database pool is more than 0: there
/// is no "0 is without limit", so a setting that is missing or misread as
/// 0 fails where it is set instead of taking the limit away (SPEC §13.6).
#[test]
fn std_limits_are_more_than_zero() {
    let dir = std::env::temp_dir().join(format!("ayu-limits-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("limits.ayu");
    // (The number is not written in the program, so the contract is checked
    // when it runs: it is how many arguments follow the setting's name.)
    std::fs::write(
        &file,
        r#"import "std/http"
import "std/db"

pub fn main() with Stdio, Env {
  let given = args()
  let n = given.len() - 1
  let which = given.get(0).unwrap_or("")
  let server = http.server()
  let pool = db.pool(Secret.new("postgres://127.0.0.1/none"))
  if which == "head" {
    let _ = server.head_timeout(Duration.ms(n))
  } else if which == "body" {
    let _ = server.body_timeout(Duration.ms(n))
  } else if which == "write" {
    let _ = server.write_timeout(Duration.ms(n))
  } else if which == "idle" {
    let _ = server.idle_timeout(Duration.ms(n))
  } else if which == "connections" {
    let _ = server.max_connections(n)
  } else if which == "pool" {
    let _ = pool.max_connections(n)
  } else if which == "connect" {
    let _ = pool.connect_timeout(Duration.ms(n))
  } else if which == "statement" {
    let _ = pool.statement_timeout(Duration.ms(n))
  } else if which == "rows" {
    let _ = pool.max_rows(n)
  }
  print("set")
}
"#,
    )
    .unwrap();
    let path = file.to_str().unwrap();
    for which in [
        "head",
        "body",
        "write",
        "idle",
        "connections",
        "pool",
        "connect",
        "statement",
        "rows",
    ] {
        let (ok, out, err) = ayu_cli(&["run", path, "--", which]);
        assert!(
            !ok && err.contains("precondition failed") && err.contains("> 0"),
            "{which}: {out}{err}"
        );
        let (ok, out, err) = ayu_cli(&["run", path, "--", which, "one"]);
        assert!(ok && out.trim() == "set", "{which}: {out}{err}");
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// A route given to `run_streaming` takes its body not read yet, as a
/// linear `http.Incoming` that the handler folds over or refuses (SPEC
/// §13.6): a body larger than an ordinary request may be, one sent in
/// chunks, `Expect: 100-continue`, the limit and the time said at the fold,
/// and what other servers' bugs are made of (a length and a coding, a
/// chunk's size that is not hex digits alone).
#[test]
fn a_server_reads_a_body_in_pieces() {
    use std::io::{Read, Write};
    let dir = std::env::temp_dir().join(format!("ayu-streamed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let server = dir.join("server.ayu");
    std::fs::write(
        &server,
        r#"import "std/http"
import "std/csv"

fn app(req: http.Request) -> http.Response = http.text(200, "whole ${req.body.len()}\n")

struct Count {
  reader: csv.Reader
  rows: Int
  bytes: Int
  bad: Bool
}

fn import(req: http.Request, body: http.Incoming) -> http.Response with Net {
  if req.header("Authorization").is_none() {
    return body.refuse(http.text(401, "no\n"))
  }
  let read = body.fold(Count { reader: csv.reader(), rows: 0, bytes: 0, bad: false }, fn(c: Count, piece: Bytes) -> Step[Count] {
    match c.reader.feed(piece) {
      Ok(fed) => Continue(Count { reader: fed.0, rows: c.rows + fed.1.len(), bytes: c.bytes + piece.len(), bad: false })
      Err(_) => Stop(Count { reader: c.reader, rows: c.rows, bytes: c.bytes, bad: true })
    }
  }, limit: 4000000, within: Duration.ms(1500))
  match read {
    Ok(c) => if c.bad { http.text(422, "not CSV\n") } else { http.text(200, "rows ${c.rows} bytes ${c.bytes} for ${req.route(["POST /imports/:name"]).param("name")}\n") }
    Err(why) => why.response()
  }
}

pub fn main() with Net, Spawn, Stdio {
  match http.server().on("127.0.0.1", port: 0).stop_after(16).run_streaming(app, ["POST /imports/:name"], import) {
    Ok(_) => print("stopped")
    Err(e) => print("error: " + e)
  }
}
"#,
    )
    .unwrap();
    let mut child = Spawned::new(&mut ayu_run(&server));
    let port = child.port();
    // What the server answers to these pieces, each sent a little after the
    // one before; then the sending side is closed if `end` says so.
    let talk = |pieces: &[&[u8]], end: bool| {
        let mut conn = connect(port);
        for (i, piece) in pieces.iter().enumerate() {
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
            // (The server may have answered and closed: a refused body.)
            let _ = conn.write_all(piece);
        }
        if end {
            let _ = conn.shutdown(std::net::Shutdown::Write);
        }
        let mut response = Vec::new();
        let _ = conn.read_to_end(&mut response);
        String::from_utf8_lossy(&response).into_owned()
    };
    // (Each asks for its connection to be closed: one whose body is read to
    // its end goes on otherwise, `tests/server_pieces.rs`.)
    let head = |more: &str| {
        format!(
            "POST /imports/march HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer t\r\nConnection: close\r\n{more}\r\n"
        )
    };
    // 60,000 rows are 2.1 MB: twice what an ordinary request may be.
    let mut rows = String::from("id,name\r\n");
    for i in 0..60000 {
        rows.push_str(&format!("{},\"customer, {:>20}\"\r\n", 100000 + i, i));
    }
    let csv = rows.as_bytes();
    assert!(csv.len() > 2_000_000 && csv.len() < 4_000_000);
    let counted = format!("rows 60001 bytes {} for march\n", csv.len());

    // 1. A body with its length, in two pieces.
    let sized = talk(
        &[
            head(&format!("Content-Length: {}\r\n", csv.len())).as_bytes(),
            &csv[..1000],
            &csv[1000..],
        ],
        false,
    );
    assert!(
        sized.starts_with("HTTP/1.1 200 OK\r\n") && sized.ends_with(&counted),
        "{sized}"
    );
    // The connection ends with it, as asked.
    assert!(
        sized.to_lowercase().contains("connection: close"),
        "{sized}"
    );

    // 2. The same in chunks of odd sizes, cut inside rows and inside a
    //    chunk's own lines, with a trailer.
    let mut chunked = Vec::new();
    let mut at = 0;
    let mut size = 1;
    while at < csv.len() {
        let to = (at + size).min(csv.len());
        chunked.extend_from_slice(format!("{:X}\r\n", to - at).as_bytes());
        chunked.extend_from_slice(&csv[at..to]);
        chunked.extend_from_slice(b"\r\n");
        at = to;
        size = size * 7 % 70001 + 1;
    }
    chunked.extend_from_slice(b"0\r\nChecked: yes\r\n\r\n");
    let mid = chunked.len() / 2 + 1;
    let in_chunks = talk(
        &[
            head("Transfer-Encoding: chunked\r\n").as_bytes(),
            &chunked[..3],
            &chunked[3..mid],
            &chunked[mid..],
        ],
        false,
    );
    assert!(
        in_chunks.starts_with("HTTP/1.1 200 OK\r\n") && in_chunks.ends_with(&counted),
        "{in_chunks}"
    );

    // 3. One who asks first is told to send only when the handler reads.
    {
        let mut conn = connect(port);
        conn.write_all(head("Content-Length: 10\r\nExpect: 100-continue\r\n").as_bytes())
            .unwrap();
        let mut told = [0u8; 25];
        conn.read_exact(&mut told).unwrap();
        assert_eq!(&told, b"HTTP/1.1 100 Continue\r\n\r\n");
        conn.write_all(b"id\r\n1\r\n2\r\n").unwrap();
        let mut response = String::new();
        conn.read_to_string(&mut response).unwrap();
        assert!(
            response.ends_with("rows 3 bytes 10 for march\n"),
            "{response}"
        );
    }
    // 4. And is refused without being told to: none of the body is sent.
    let refused = talk(
        &[b"POST /imports/march HTTP/1.1\r\nHost: x\r\nContent-Length: 300000000\r\nExpect: 100-continue\r\n\r\n"],
        false,
    );
    assert!(
        refused.starts_with("HTTP/1.1 401 ") && !refused.contains("100 Continue"),
        "{refused}"
    );

    // 5. A length over the limit is refused before any of it is read.
    let too_large = talk(&[head("Content-Length: 4000001\r\n").as_bytes()], false);
    assert!(too_large.starts_with("HTTP/1.1 413 "), "{too_large}");
    // 6. And one in chunks when the chunks pass it.
    let big_chunks = talk(
        &[
            head("Transfer-Encoding: chunked\r\n").as_bytes(),
            b"3D0901\r\n",
            &vec![b'a'; 1000],
            b"\r\n3\r\n",
        ],
        false,
    );
    assert!(big_chunks.starts_with("HTTP/1.1 413 "), "{big_chunks}");

    // 7. A body that does not come within its time, and one that ends early.
    let started = std::time::Instant::now();
    let slow = talk(
        &[head("Content-Length: 100\r\n").as_bytes(), b"id\r\n"],
        false,
    );
    assert!(slow.starts_with("HTTP/1.1 408 "), "{slow}");
    assert!(
        started.elapsed() >= std::time::Duration::from_millis(1400),
        "{:?}",
        started.elapsed()
    );
    let cut = talk(
        &[head("Content-Length: 100\r\n").as_bytes(), b"id\r\n"],
        true,
    );
    assert!(
        cut.starts_with("HTTP/1.1 400 ") && cut.contains("closed before the body ended"),
        "{cut}"
    );

    // 8. What readers take differently is refused: a length and a coding, a
    //    coding that is not chunked alone, a chunk's size with more than hex
    //    digits, a chunk without its line end.
    let both = talk(
        &[
            head("Content-Length: 5\r\nTransfer-Encoding: chunked\r\n").as_bytes(),
            b"0\r\n\r\n",
        ],
        false,
    );
    assert!(
        both.starts_with("HTTP/1.1 400 ")
            && both.contains("a Transfer-Encoding and a Content-Length"),
        "{both}"
    );
    let coded = talk(
        &[head("Transfer-Encoding: gzip, chunked\r\n").as_bytes()],
        false,
    );
    assert!(coded.starts_with("HTTP/1.1 501 "), "{coded}");
    for bad in [
        "2;x=1\r\nid\r\n0\r\n\r\n",
        "2 \r\nid\r\n0\r\n\r\n",
        "+2\r\nid\r\n0\r\n\r\n",
        "2\r\nidX\r\n0\r\n\r\n",
    ] {
        let got = talk(
            &[
                head("Transfer-Encoding: chunked\r\n").as_bytes(),
                bad.as_bytes(),
            ],
            false,
        );
        assert!(got.starts_with("HTTP/1.1 400 "), "{bad}: {got}");
    }

    // 9. Every other request is read whole, as before: a body in chunks
    //    there still needs a length.
    let whole = talk(
        &[b"POST /other HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc"],
        false,
    );
    assert!(whole.ends_with("whole 3\n"), "{whole}");
    let no_length = talk(
        &[b"POST /other HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n"],
        false,
    );
    assert!(no_length.starts_with("HTTP/1.1 411 "), "{no_length}");

    let out = child.wait_with_output().unwrap();
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("stopped"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A streaming route answers in pieces (SPEC §13.6): `Incoming.reply` or
/// `fold_to_reply` gives a linear `http.Outgoing`, and `stream` sends what
/// its function gives, in chunks. A response that cannot be finished
/// (`Fail`), or whose time is over, is cut without the chunk that ends one,
/// so that it is not taken for a whole one; and one who stops reading does
/// not hold the server.
#[test]
fn a_server_answers_in_pieces() {
    use std::io::{Read, Write};
    let dir = std::env::temp_dir().join(format!("ayu-outgoing-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let server = dir.join("server.ayu");
    std::fs::write(
        &server,
        r#"import "std/http"
import "std/csv"
import "std/json"

fn app(req: http.Request) -> http.Response = http.text(200, "hello\n")

struct Filter derives FromJson {
  pieces: Int
  fail_at: Int
}

// A piece is ten rows.
fn piece(i: Int) -> Bytes {
  var out = Bytes.new()
  for k in 0..10 {
    out = out.concat(csv.record(["${i * 10 + k}", "customer, ${i}"]).to_bytes())
  }
  out
}

fn rows(out: http.Outgoing, pieces: Int, fail_at: Int, wait_ms: Int, within_ms: Int) -> http.Response with Net, Stdio, Clock =
  out.stream(http.empty(200).with_header("Content-Type", "text/csv").with_header("Content-Length", "5"), 0, fn(i: Int) -> http.Piece[Int] with Stdio, Clock {
    let _ = sleep(Duration.ms(wait_ms))
    if i == fail_at {
      print("failed at ${i}")
      http.Fail("the database went away")
    } else if i >= pieces {
      http.End
    } else {
      http.More(piece(i), i + 1)
    }
  }, within: Duration.ms(within_ms))

fn number(text: String) -> Int = match json.parse(text) {
  Ok(json.Int(n)) => n
  _ => 0
}

fn export(req: http.Request, body: http.Incoming) -> http.Response with Net, Stdio, Clock {
  let at = req.route(["GET /export/:pieces", "HEAD /export/:pieces", "GET /slow", "POST /report"])
  if at.pattern == "POST /report" {
    let (read, out) = body.fold_to_reply(Bytes.new(), fn(all: Bytes, part: Bytes) -> Step[Bytes] { Continue(all.concat(part)) }, limit: 1000, within: Duration.s(1))
    let all = match read {
      Ok(all) => all
      Err(why) => return out.send(why.response())
    }
    let filter: Filter = match json.read_bytes(all) {
      Ok(f) => f
      Err(_) => return out.send(http.text(422, "not a filter\n"))
    }
    rows(out, filter.pieces, filter.fail_at, 0, 5000)
  } else if at.pattern == "GET /slow" {
    rows(body.reply(), 20, -1, 100, 350)
  } else {
    rows(body.reply(), number(at.param("pieces")), -1, 0, 5000)
  }
}

pub fn main() with Net, Spawn, Stdio, Clock {
  match http.server().on("127.0.0.1", port: 0).stop_after(9).run_streaming(app, ["GET /export/:pieces", "HEAD /export/:pieces", "GET /slow", "POST /report"], export) {
    Ok(_) => print("stopped")
    Err(e) => print("error: " + e)
  }
}
"#,
    )
    .unwrap();
    let mut child = Spawned::new(&mut ayu_run(&server));
    let port = child.port();
    // (Each asks that the connection end with the response: one whose body
    // was read to its end would go on otherwise, and this reads to the end.)
    let talk = |request: &str| {
        let mut conn = connect(port);
        let request = request.replacen("\r\n", "\r\nConnection: close\r\n", 1);
        conn.write_all(request.as_bytes()).unwrap();
        let mut response = Vec::new();
        let _ = conn.read_to_end(&mut response);
        let text = String::from_utf8_lossy(&response).into_owned();
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        (head.to_string(), body.to_string())
    };
    // What a body in chunks holds, and whether it has the chunk that ends it.
    let unchunked = |body: &str| {
        let mut out = String::new();
        let mut rest = body;
        loop {
            let Some((size, after)) = rest.split_once("\r\n") else {
                return (out, false);
            };
            let Ok(size) = usize::from_str_radix(size, 16) else {
                return (out, false);
            };
            if size == 0 {
                return (out, after == "\r\n");
            }
            if after.len() < size + 2 {
                return (out, false);
            }
            out.push_str(&after[..size]);
            rest = &after[size + 2..];
        }
    };
    let expected = |pieces: usize| {
        let mut rows = String::new();
        for i in 0..pieces * 10 {
            rows.push_str(&format!("{i},\"customer, {}\"\r\n", i / 10));
        }
        rows
    };

    // 1. 3,000 pieces (some 750 KB), whole: in chunks, without a length (the
    //    one the handler wrote is not sent), and the connection ends.
    let (head, body) = talk("GET /export/3000 HTTP/1.1\r\nHost: x\r\n\r\n");
    let lower = head.to_lowercase();
    assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
    assert!(
        lower.contains("transfer-encoding: chunked")
            && lower.contains("content-type: text/csv")
            && lower.contains("connection: close")
            && !lower.contains("content-length"),
        "{head}"
    );
    let (rows, whole) = unchunked(&body);
    assert!(
        whole && rows == expected(3000),
        "{} bytes, whole: {whole}",
        rows.len()
    );

    // 2. A body read first, then the response in pieces; and a response
    //    sent whole from the same handler.
    let filter = r#"{"pieces":5,"fail_at":-1}"#;
    let (head, body) = talk(&format!(
        "POST /report HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{filter}",
        filter.len()
    ));
    let (rows, whole) = unchunked(&body);
    assert!(
        head.starts_with("HTTP/1.1 200 ") && whole && rows == expected(5),
        "{head}\n{body}"
    );
    let (head, body) = talk("POST /report HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\n\r\n{{{");
    assert!(
        head.starts_with("HTTP/1.1 422 ")
            && head.to_lowercase().contains("content-length: 13")
            && body == "not a filter\n",
        "{head}\n{body}"
    );

    // 3. A response that cannot be finished is cut: what came is three
    //    pieces, and not the chunk that ends a response.
    let filter = r#"{"pieces":10,"fail_at":3}"#;
    let (head, body) = talk(&format!(
        "POST /report HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{filter}",
        filter.len()
    ));
    let (rows, whole) = unchunked(&body);
    assert!(
        head.starts_with("HTTP/1.1 200 ") && !whole && rows == expected(3),
        "{head}\n{body}"
    );
    assert!(!body.contains("database"), "{body}");

    // 4. So is one whose time is over: 100 ms a piece, 350 ms for all.
    let (head, body) = talk("GET /slow HTTP/1.1\r\nHost: x\r\n\r\n");
    let (rows, whole) = unchunked(&body);
    assert!(
        head.starts_with("HTTP/1.1 200 ") && !whole,
        "{head}\n{body}"
    );
    assert!(
        rows.len() < expected(20).len() && expected(20).starts_with(&rows),
        "{body}"
    );

    // 5. A HEAD is answered with the head alone.
    let (head, body) = talk("HEAD /export/5 HTTP/1.1\r\nHost: x\r\n\r\n");
    assert!(
        head.starts_with("HTTP/1.1 200 ") && body.is_empty(),
        "{head}\n{body}"
    );

    // 6. HTTP/1.0 has no chunks: the pieces as they are, without a length
    //    or a coding, to where the connection ends (RFC 9112, 6.3).
    let (head, body) = talk("GET /export/5 HTTP/1.0\r\n\r\n");
    let lower = head.to_lowercase();
    assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}\n{body}");
    assert!(
        !lower.contains("transfer-encoding")
            && !lower.contains("content-length")
            && lower.contains("connection: close")
            && lower.contains("x-content-type-options: nosniff"),
        "{head}"
    );
    assert_eq!(body, expected(5));

    // 7. One who stops reading does not hold the server: the next request
    //    is answered.
    {
        let mut conn = connect(port);
        conn.write_all(b"GET /export/3000 HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap();
        let mut some = [0u8; 1000];
        conn.read_exact(&mut some).unwrap();
    }
    let (head, body) = talk("GET /export/2 HTTP/1.1\r\nHost: x\r\n\r\n");
    let (rows, whole) = unchunked(&body);
    assert!(
        head.starts_with("HTTP/1.1 200 ") && whole && rows == expected(2),
        "{head}\n{body}"
    );

    let out = child.wait_with_output().unwrap();
    let printed = String::from_utf8_lossy(&out.stdout);
    assert!(
        printed.contains("stopped") && printed.contains("failed at 3"),
        "{printed}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_type_that_can_hold_a_function_without_any_closure() {
    // Dropping such a value has code that calls through the function table,
    // which the module must have even when the program makes no closure.
    let src = r#"
enum A {
  F(fn(Int) -> Int)
  N(Int)
}

fn total(xs: Array[A]) -> Int {
  var n = 0
  for x in xs {
    match x {
      N(k) => {
        n = n + k
      }
      _ => {}
    }
  }
  n
}

pub fn main() with Stdio {
  print(total([N(1), N(2)]))
}
"#;
    assert_eq!(printed(src), vec![3]);
}

/// `random_bytes` and `secure_bytes` give as many bytes as asked; under
/// `ayu test` the seed fixes them, the same with threads and without
/// (SPEC §8.5); and only the prelude calls `secure_bits`.
#[test]
fn random_bytes_come_from_the_seed_in_tests() {
    let dir = std::env::temp_dir().join(format!("ayu-random-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("r_test.ayu");
    std::fs::write(
        &file,
        r#"
fn draw() -> Bytes with Random = random_bytes(4)
test "alone" with Random {
  assert_eq(random_bytes(4), Bytes.new())
}
test "in a thread" with Random, Spawn {
  let h = spawn draw()
  assert_eq(h.join(), Ok(Bytes.new()))
}
"#,
    )
    .unwrap();
    let drawn = |seed: &str| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(["test", "--seed", seed, file.to_str().unwrap()])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string()
            + &String::from_utf8_lossy(&out.stderr);
        text.lines()
            .filter_map(|l| {
                l.split_once("left = ")
                    .map(|(_, r)| r.split(", right").next().unwrap().to_string())
            })
            .collect::<Vec<_>>()
    };
    let one = drawn("1");
    assert_eq!(one.len(), 2, "{one:?}");
    assert_eq!(format!("Ok({})", one[0]), one[1]);
    assert_eq!(drawn("1"), one);
    assert_ne!(drawn("2"), one);

    let main = dir.join("main.ayu");
    std::fs::write(
        &main,
        "pub fn main() with Stdio, Random {\n  print(\"${random_bytes(20).len()} ${secure_bytes(9).expose().len()} ${random_bytes(0).len()}\")\n}\n",
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", main.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "20 9 0\n");

    let bad = dir.join("bad.ayu");
    std::fs::write(&bad, "pub fn main() -> Int with Random = secure_bits()\n").unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["check", bad.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("'secure_bits' is the prelude's; call secure_bytes(n)"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A dependency that turns on an experimental feature needs the project to
/// turn it on too, and the error says which dependency uses which (SPEC
/// §13.9); a name the compiler does not know is an error.
#[test]
fn a_project_turns_on_the_experimental_features_of_its_dependencies() {
    use std::path::Path;
    use std::process::Command;
    let base = std::env::temp_dir().join(format!("ayu-experimental-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let mirror = base.join("mirror");
    let write = |path: &Path, text: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let git = |dir: &Path, args: &[&str]| {
        let ok = Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    let dep = mirror.join("github.com/someone/ayu-exp");
    std::fs::create_dir_all(&dep).unwrap();
    git(&dep, &["init", "-q"]);
    write(
        &dep.join("ayu.toml"),
        "[package]\nayu = \"0.1\"\n[experimental]\nfeatures = [\"otel-development\"]\n",
    );
    write(&dep.join("exp.ayu"), "pub fn one() -> Int = 1\n");
    git(&dep, &["add", "-A"]);
    git(&dep, &["commit", "-qm", "v1"]);
    git(&dep, &["tag", "v1.0.0"]);

    let app = base.join("app");
    write(
        &app.join("main.ayu"),
        "import \"github.com/someone/ayu-exp\" as exp\npub fn main() with Stdio {\n  print(\"${exp.one()}\")\n}\n",
    );
    let ayu = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
            .current_dir(&app)
            .env("AYU_HOME", base.join("home"))
            .env("AYU_GIT_MIRROR", format!("file://{}", mirror.display()))
            .args(args)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        (out.status.success(), text)
    };
    let (ok, out) = ayu(&["get", "github.com/someone/ayu-exp"]);
    assert!(ok, "{out}");
    let (ok, out) = ayu(&["run", "main.ayu"]);
    assert!(!ok);
    assert!(
        out.contains("dependencies use experimental features that this project does not turn on: 'otel-development' (used by github.com/someone/ayu-exp); add them to [experimental] features in ayu.toml"),
        "{out}"
    );
    let toml = std::fs::read_to_string(app.join("ayu.toml")).unwrap();
    write(
        &app.join("ayu.toml"),
        &format!("{toml}\n[experimental]\nfeatures = [\"otel-development\"]\n"),
    );
    assert_eq!(ayu(&["run", "main.ayu"]), (true, "1\n".to_string()));
    write(
        &app.join("ayu.toml"),
        &format!("{toml}\n[experimental]\nfeatures = [\"no-such-thing\"]\n"),
    );
    let (ok, out) = ayu(&["run", "main.ayu"]);
    assert!(!ok);
    assert!(
        out.contains(
            "'no-such-thing' is not an experimental feature; the compiler knows otel-development"
        ),
        "{out}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// `Time.now_unique()` never repeats nor goes back, from any task: the
/// readings of tasks that read it at once are all different, and each
/// task's go up (SPEC §6.1). Under `ayu test` it follows the virtual clock,
/// so a test's readings are the same every run.
#[test]
fn unique_times_never_repeat() {
    let src = r#"
fn readings(n: Int) -> Array[Int] with Clock {
  var out: Array[Int] = []
  var i = 0
  while i < n {
    out = out.push(Time.now_unique().as_unix_ns())
    i = i + 1
  }
  out
}

pub fn main() with Stdio, Clock, Spawn {
  let a = spawn readings(2000)
  let b = spawn readings(2000)
  let mine = readings(2000)
  let all = match (a.join(), b.join()) {
    (Ok(x), Ok(y)) => [mine, x, y]
    _ => []
  }
  let total = all.fold(0, fn(n, xs) { n + xs.len() })
  let seen: Map[Int, Bool] = all.fold(Map.new(), fn(m, xs) { xs.fold(m, fn(m2, x) { m2.insert(x, true) }) })
  var up = true
  var i = 1
  while i < mine.len() {
    if mine.get(i).unwrap_or(0) <= mine.get(i - 1).unwrap_or(0) { up = false }
    i = i + 1
  }
  print("${total} ${seen.len()} ${up}")
}
"#;
    let dir = std::env::temp_dir().join(format!("ayu-unique-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let main = dir.join("main.ayu");
    std::fs::write(&main, src).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", main.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "6000 6000 true\n",
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let test = dir.join("u_test.ayu");
    std::fs::write(
        &test,
        "test \"unique\" with Clock {\n  let a = Time.now_unique().as_unix_ns()\n  let b = Time.now_unique().as_unix_ns()\n  assert_eq((a, b - a), (0, 0))\n}\n",
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["test", test.to_str().unwrap()])
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(text.contains("left = (1767225600000000000, 1)"), "{text}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// What `main` returns is the exit status (SPEC §6.1): an `Int` as it is,
/// a `Result[(), String]`'s `Err` on standard error and 1, one out of
/// range an error; another function named on the command line prints its
/// result. Standard input is read a line at a time or whole, and a test has
/// none.
#[test]
fn main_gives_the_exit_status_and_reads_standard_input() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let dir = std::env::temp_dir().join(format!("ayu-exit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let run = |name: &str, src: &str, args: &[&str], input: &str| {
        let file = dir.join(name);
        std::fs::write(&file, src).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_ayu"))
            .arg("run")
            .arg(&file)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let (code, out, _) = run(
        "int.ayu",
        "pub fn main() -> Int with Stdio {\n  print(\"hi\")\n  3\n}\n",
        &[],
        "",
    );
    assert_eq!((code, out.as_str()), (Some(3), "hi\n"));
    let (code, _, err) = run("big.ayu", "pub fn main() -> Int = 300\n", &[], "");
    assert_eq!(code, Some(1));
    assert!(
        err.contains("main returned 300, which is not an exit status"),
        "{err}"
    );
    let result = "pub fn main() -> Result[(), String] with Stdio {\n  match read_line() {\n    Some(name) => {\n      print(\"hello ${name}\")\n      Ok(())\n    }\n    None => Err(\"no name given\")\n  }\n}\n";
    let (code, out, _) = run("result.ayu", result, &[], "ayu\r\n");
    assert_eq!((code, out.as_str()), (Some(0), "hello ayu\n"));
    let (code, out, err) = run("result.ayu", result, &[], "");
    assert_eq!((code, out.as_str()), (Some(1), ""));
    assert_eq!(err, "no name given\n");
    let (code, out, _) = run(
        "whole.ayu",
        "pub fn main() with Stdio {\n  let first = read_line().unwrap_or(\"?\")\n  print(\"${first}|${read_input()}|${read_line().is_none()}|${stdin_is_terminal()}\")\n}\n",
        &[],
        "one\ntwo\nthree",
    );
    assert_eq!(
        (code, out.as_str()),
        (Some(0), "one|two\nthree|true|false\n")
    );
    let (code, out, _) = run(
        "other.ayu",
        "pub fn seven() -> Int = 7\npub fn main() {}\n",
        &["seven"],
        "",
    );
    assert_eq!((code, out.as_str()), (Some(0), "=> 7\n"));

    let test = dir.join("t_test.ayu");
    std::fs::write(
        &test,
        "test \"no input\" with Stdio {\n  assert_eq((read_line(), read_input(), stdout_is_terminal()), (None, \"\", false))\n}\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["test", test.to_str().unwrap()])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// `Map.update` searches once and hands `f` the old value unshared, with
/// another of the map's values in its place meanwhile (SPEC §4): the result
/// is the same for the only entry, the first and any other; `f` sees the
/// map as it was when it holds it; and nothing leaks, values being strings.
#[test]
fn update_searches_once_and_changes_nothing_else() {
    let src = r#"
fn mark(old: Option[String]) -> String = old.unwrap_or("new") + "!"

pub fn churn(rounds: Int) -> Int {
  var total = 0
  var round = 0
  while round < rounds {
    // The only entry, then the first, the last and one in between.
    var m: Map[String, String] = Map.new()
    m = m.update("a", mark)
    m = m.update("a", mark)
    m = m.insert("b", "bee").insert("c", "sea").insert("d", "dee")
    m = m.update("a", mark).update("d", mark).update("c", mark).update("e", mark)
    total = total + m.len() + m.get_or("a", "").len() + m.get_or("c", "").len()
    round = round + 1
  }
  total
}

pub fn main() with Stdio {
  var m: Map[String, String] = Map.new()
  m = m.update("a", mark)
  print("${m}")
  m = m.update("a", mark)
  print("${m}")
  m = m.insert("b", "bee").insert("c", "sea").insert("d", "dee")
  m = m.update("a", mark).update("d", mark).update("c", mark).update("e", mark)
  print("${m}")
  // `f` holds the map: it sees the map before the update, whole.
  let seen = m
  let after = m.update("b", fn(old: Option[String]) -> String {
    "${old.unwrap_or("")} of ${seen.len()}: ${seen.get_or("b", "?")} ${seen.get_or("a", "?")}"
  })
  print(after.get_or("b", ""))
  print("${seen}")
  // A map held twice is not changed under the other holder.
  let kept = after
  let changed = after.update("a", mark)
  print("${kept.get_or("a", "")} ${changed.get_or("a", "")}")
  print(churn(3))
}
"#;
    assert_eq!(
        lines(src),
        [
            "{a: new!}",
            "{a: new!!}",
            "{a: new!!!, b: bee, c: sea!, d: dee!, e: new!}",
            "bee of 5: bee new!!!",
            "{a: new!!!, b: bee, c: sea!, d: dee!, e: new!}",
            "new!!! new!!!!",
            "45",
        ]
    );
    let wasm = wasm_no_trace(src);
    let pages = |n: i64| run(&wasm, "churn", &[n], false).unwrap().1.memory_pages;
    assert_eq!(pages(20), pages(20_000));
}

/// A `for` reads where it ends once, before the first round, and a literal
/// range (`a..b`) is two numbers, not an object: what the loop does is what
/// it did with the `Range` read each round, since nothing can change one.
#[test]
fn a_for_reads_its_end_once() {
    let src = r#"
fn noted(log: Array[String], what: String, n: Int) -> (Array[String], Int) = (log.push(what), n)

pub fn sum_to(n: Int) -> Int {
  var total = 0
  for i in 0..n {
    total = total + i
  }
  total
}

pub fn main() with Stdio {
  // The ends are worked out once, the start first.
  var log: Array[String] = []
  var total = 0
  for i in { let (l, n) = noted(log, "from", 2); log = l; n }..{ let (l, n) = noted(log, "to", 5); log = l; n } {
    total = total + i
  }
  print("${log} ${total}")
  // What the end was made from may change in the body.
  var n = 3
  var rounds = 0
  for i in 0..n {
    n = n + 10
    rounds = rounds + 1 + i - i
  }
  print("${rounds} ${n}")
  // So may the array that is walked: the loop walks the one it started on.
  var xs = [1, 2, 3]
  var seen = 0
  for x in xs {
    xs = xs.push(x * 10)
    seen = seen + x
  }
  print("${seen} ${xs}")
  // Up to and with the end, nothing at all, below zero, `break` and `continue`.
  var out: Array[Int] = []
  for i in 1..=3 { out = out.push(i) }
  for i in 5..5 { out = out.push(i) }
  for i in 5..2 { out = out.push(i) }
  for i in -2..1 { out = out.push(i) }
  for i in 0..100 {
    if i % 2 == 0 { continue }
    if i > 6 { break }
    out = out.push(i * 100)
  }
  print("${out}")
  // A range that is a value, and one a function gives.
  let r = 2..4
  var t = 0
  for i in r { t = t + i }
  for i in r { t = t + i }
  print("${t} ${sum_to(5)} ${sum_to(0)} ${sum_to(-3)}")
  // A map and a list, as before.
  let m = Map.new().insert("b", 2).insert("a", 1)
  var keys = ""
  for (k, v) in m { keys = keys + "${k}${v}" }
  for x in [7, 8].to_list() { keys = keys + "${x}" }
  print(keys)
}
"#;
    assert_eq!(
        lines(src),
        [
            "[from, to] 9",
            "3 33",
            "6 [1, 2, 3, 10, 20, 30]",
            "[1, 2, 3, -2, -1, 0, 100, 300, 500]",
            "10 10 0 0",
            "a1b278",
        ]
    );
    // A loop over a literal range makes no object.
    let typed = ayu::check(src).unwrap();
    fn allocates(e: &ayu::typeck::TExpr) -> bool {
        let mut found = matches!(e.kind, ayu::typeck::TExprKind::Alloc { .. });
        ayu::typeck::for_each_child_ref(e, &mut |c| found |= allocates(c));
        found
    }
    let sum_to = typed.funcs.iter().find(|f| f.name == "sum_to").unwrap();
    assert!(!allocates(&sum_to.body));
}

// Float's math (sin to pow and rem) is Ayu code in the prelude, ported from
// musl's fdlibm and Arm routines, so every host gives the same bits: these
// are musl's, edge cases as C99 and IEEE 754 give them. The program prints
// each result's bits, found with exact arithmetic.
#[test]
fn float_math_gives_musl_bits() {
    use std::f64::consts::{
        E, FRAC_PI_2, FRAC_PI_3, FRAC_PI_4, FRAC_PI_6, LN_2, LOG2_10, LOG10_2, PI, SQRT_2,
    };

    let src = r#"
fn pow2(k: Int) -> Float {
  var p = 1.0
  for _ in 0..k {
    p = p * 2.0
  }
  p
}

// The IEEE 754 bits of x, by exact arithmetic (NaN as 0x7ff8000000000000).
fn bits(x: Float) -> Int {
  if x != x {
    return 9221120237041090560
  }
  let sign = if x < 0.0 || x == 0.0 && 1.0 / x < 0.0 { -9223372036854775807 - 1 } else { 0 }
  var m = x.abs()
  if m == 0.0 {
    return sign
  }
  if m == 1.0 / 0.0 {
    return sign.bit_or(2047.shift_left(52))
  }
  var e = 0
  while m >= 2.0 {
    m = m * 0.5
    e = e + 1
  }
  while m < 1.0 {
    m = m * 2.0
    e = e - 1
  }
  if e < -1022 {
    return sign.bit_or((m * pow2(e + 1074)).to_int())
  }
  sign.bit_or((e + 1023).shift_left(52)).bit_or(((m - 1.0) * pow2(52)).to_int())
}

pub fn main() with Stdio {
  let inf = 1.0 / 0.0
  let nan = 0.0 / 0.0
  let pi = Float.pi()
  for x in [
    // Huge arguments are reduced exactly (Payne-Hanek).
    1e22.sin(), 1e22.cos(), 1e22.tan(), 1.0e300.sin(), (-1.7976931348623157e308).cos(),
    // Ordinary values, and near multiples of pi/2.
    1.0.sin(), 1.0.cos(), 1.0.tan(), pi.sin(), (pi / 2.0).cos(), (pi / 4.0).tan(), 100.0.sin(),
    0.5.asin(), 0.5.acos(), (-1.0).asin(), (-1.0).acos(), 1.0.atan(), (-2.5).atan(),
    1.0.exp(), (-1.0).exp(), 709.0.exp(), (-745.0).exp(), 2.0.ln(), 0.75.ln(), 1000.0.log10(),
    2.0.log10(), 8.0.log2(), 10.0.log2(), 2.0.pow(0.5), 2.0.pow(10.0), 10.0.pow(-2.0), 1.5.pow(2.5),
    (-2.0).pow(3.0), 5.5.rem(2.0), 7.0.rem(-2.0), (-7.0).rem(2.0), 1e300.rem(3.0),
    // Edge cases, as C99 and IEEE 754 give them.
    (-0.0).pow(-1.0), 0.0.pow(-1.0), nan.pow(0.0), 1.0.pow(nan), (-8.0).pow(1.0 / 3.0), (-1.0).pow(inf),
    0.0.atan2(1.0), (-0.0).atan2(1.0), 0.0.atan2(-1.0), (-0.0).atan2(-1.0), 0.0.atan2(0.0), (-0.0).atan2(0.0),
    0.0.atan2(-0.0), (-0.0).atan2(-0.0), 1.0.atan2(0.0), (-1.0).atan2(-0.0), inf.atan2(inf), inf.atan2(-inf),
    (-inf).atan2(inf), (-inf).atan2(-inf), 1.0.atan2(inf), (-1.0).atan2(inf), 1.0.atan2(-inf), (-1.0).atan2(-inf),
    inf.atan2(1.0), (-inf).atan2(-1.0), nan.atan2(1.0), 1.0.atan2(nan),
    (-0.0).rem(1.0), 7.0.rem(0.0), inf.rem(2.0), 3.0.rem(inf), nan.rem(1.0),
    0.0.ln(), (-1.0).ln(), inf.ln(), 0.0.log10(), (-0.0).log2(), (-inf).exp(), 1000.0.exp(), nan.sin(),
    inf.cos(), (-0.0).sin(), (-0.0).tan(), (-0.0).atan(), 2.0.asin(),
  ] {
    print(bits(x))
  }
  // Compared in Ayu, too.
  let ok = 1e22.sin() == -0.8522008497671888 && (-0.0).pow(-1.0) == -inf && nan.pow(0.0) == 1.0
  print("${ok}")
}
"#;
    let want: [f64; 83] = [
        // huge arguments
        -0.8522008497671888,
        0.523214785395139,
        -1.628778225606899,
        -0.8178819121159085,
        -0.9999876894265599,
        // ordinary values
        0.8414709848078965,
        0.5403023058681398,
        1.5574077246549023,
        1.2246467991473532e-16,
        6.123233995736766e-17,
        0.9999999999999999,
        -0.5063656411097588,
        FRAC_PI_6,
        FRAC_PI_3,
        -FRAC_PI_2,
        PI,
        FRAC_PI_4,
        -1.1902899496825317,
        E,
        0.36787944117144233,
        8.218407461554972e+307,
        5e-324,
        LN_2,
        -0.2876820724517809,
        3.0,
        LOG10_2,
        3.0,
        LOG2_10,
        SQRT_2,
        1024.0,
        0.01,
        2.7556759606310752,
        -8.0,
        1.5,
        1.0,
        -1.0,
        0.0,
        // pow edge cases
        f64::NEG_INFINITY,
        f64::INFINITY,
        1.0,
        1.0,
        f64::NAN,
        1.0,
        // atan2: signed zeros, infinities and NaN
        0.0,
        -0.0,
        PI,
        -PI,
        0.0,
        -0.0,
        PI,
        -PI,
        FRAC_PI_2,
        -FRAC_PI_2,
        FRAC_PI_4,
        2.356194490192345,
        -FRAC_PI_4,
        -2.356194490192345,
        0.0,
        -0.0,
        PI,
        -PI,
        FRAC_PI_2,
        -FRAC_PI_2,
        f64::NAN,
        f64::NAN,
        // rem edge cases
        -0.0,
        f64::NAN,
        f64::NAN,
        3.0,
        f64::NAN,
        // logs, exp and trig at the edges
        f64::NEG_INFINITY,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
        0.0,
        f64::INFINITY,
        f64::NAN,
        f64::NAN,
        -0.0,
        -0.0,
        -0.0,
        f64::NAN,
    ];
    let mut want: Vec<String> = want
        .iter()
        .map(|x| {
            let bits = if x.is_nan() {
                0x7ff8_0000_0000_0000
            } else {
                x.to_bits()
            };
            (bits as i64).to_string()
        })
        .collect();
    want.push("true".to_string());
    assert_eq!(lines(src), want);
}

/// The calls of the function named `callee` inside the loops of the
/// exported function `name`.
fn calls_in_loops(wasm: &[u8], name: &str, callee: &str) -> usize {
    use wasmparser::{ExternalKind, Operator, Payload, TypeRef};
    let (mut imports, mut index, mut bodies) = (0, None, Vec::new());
    let mut target = None;
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        match payload.unwrap() {
            Payload::ImportSection(r) => {
                for group in r {
                    for import in group.unwrap() {
                        let (_, import) = import.unwrap();
                        imports += matches!(import.ty, TypeRef::Func(_)) as u32;
                    }
                }
            }
            Payload::ExportSection(r) => {
                for export in r {
                    let export = export.unwrap();
                    if export.kind == ExternalKind::Func && export.name == name {
                        index = Some(export.index);
                    }
                }
            }
            Payload::CodeSectionEntry(body) => bodies.push(body),
            Payload::CustomSection(c) => {
                if let wasmparser::KnownCustom::Name(reader) = c.as_known() {
                    for sub in reader {
                        if let Ok(wasmparser::Name::Function(map)) = sub {
                            for naming in map {
                                let naming = naming.unwrap();
                                if naming.name == callee {
                                    target = Some(naming.index);
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let target = target.expect("the callee is in the module");
    let body = &bodies[(index.expect("the function is exported") - imports) as usize];
    // For each open block, whether it is a loop.
    let (mut open, mut calls) = (Vec::new(), 0);
    for op in body.get_operators_reader().unwrap() {
        match op.unwrap() {
            Operator::Loop { .. } => open.push(true),
            Operator::Block { .. } | Operator::If { .. } => open.push(false),
            Operator::End => {
                open.pop();
            }
            Operator::Call { function_index } if open.contains(&true) => {
                calls += (function_index == target) as usize;
            }
            _ => {}
        }
    }
    calls
}

/// A loop that only sets elements of an array, and reads them and the
/// length, makes the array its own once, where it begins (SPEC §9), and its
/// `set`s do not check again. What the program sees is what it saw: an array
/// something else holds is copied and the other keeps what it had, in a loop
/// that runs, one that does not, one in a loop and one left by `break`; and
/// a loop that reads the array as a value checks each time as before.
#[test]
fn a_loop_that_sets_owns_the_array_once() {
    let src = r#"
pub fn squares(n: Int) -> Int {
  var xs = Array.filled(n, 0)
  var i = 0
  while i < n {
    xs = xs.set(i, i * i)
    i = i + 1
  }
  var sum = 0
  for j in 0..n {
    xs = xs.set(j, xs.at(j) + xs.len())
    sum = sum + xs.at(j)
  }
  sum
}

pub fn table(n: Int) -> Int {
  var g = Array.filled(n * n, 0)
  for i in 0..n {
    for j in 0..n {
      g = g.set(i * n + j, g.at(i * n + j) + i * j)
    }
  }
  g.at(n * n - 1)
}

fn total(xs: Array[Int]) -> Int = xs.fold(0, fn(acc: Int, x: Int) -> Int { acc + x })

pub fn main() with Stdio {
  print("${squares(10)} ${table(7)}")
  // An array something else holds: the other keeps what it had.
  var xs = [1, 2, 3, 4]
  let before = xs
  for i in 0..xs.len() {
    xs = xs.set(i, xs.at(i) * 10)
  }
  print("${before} ${xs}")
  // A loop that does not run, and one whose `set` is never reached.
  var ys = [5, 6]
  let kept = ys
  for i in 0..0 {
    ys = ys.set(i, 0)
  }
  var k = 0
  while k < 3 {
    if k > 5 {
      ys = ys.set(0, 0)
    }
    k = k + 1
  }
  print("${kept} ${ys}")
  // Shared again each time round an outer loop, which reads it as a value.
  var zs = [0, 0, 0]
  var seen: Array[Array[Int]] = []
  for round in 0..3 {
    seen = seen.push(zs)
    for i in 0..3 {
      zs = zs.set(i, zs.at(i) + round + i)
    }
  }
  print("${seen} ${zs}")
  // Left by `break`, with `continue`; then set again after the loop.
  var ws = Array.filled(6, 1)
  let old = ws
  var i = 0
  while true {
    i = i + 1
    if i % 2 == 0 {
      continue
    }
    if i > 5 {
      break
    }
    ws = ws.set(i, ws.at(i - 1) + i)
  }
  ws = ws.set(0, 9)
  print("${old} ${ws}")
  // Strings, which the array counts, and bytes.
  var names = ["a", "b", "c"]
  let first = names
  var bytes = "abc".to_bytes()
  let raw = bytes
  for i in 0..3 {
    names = names.set(i, names.at(i) + "${i}")
    bytes = bytes.set(i, bytes.at(i) - 32)
  }
  print("${first} ${names} ${raw} ${bytes}")
  // A loop that hands the array out between sets, and one that pushes too.
  var hs = [1, 2, 3]
  var sums: Array[Int] = []
  var held: Array[Array[Int]] = []
  for i in 0..3 {
    hs = hs.set(i, hs.at(i) + 100)
    sums = sums.push(total(hs))
    held = held.push(hs)
  }
  var ps = [1]
  let one = ps
  for i in 0..4 {
    ps = ps.push(i)
    ps = ps.set(i, ps.at(i) + ps.len())
  }
  print("${sums} ${held} ${one} ${ps}")
}

// An index out of range fails as it did.
pub fn past(n: Int) -> Int {
  var short = [1, 2]
  for i in 0..n {
    short = short.set(i, 0)
  }
  short.len()
}
"#;
    assert_eq!(
        lines(src),
        [
            "385 36",
            "[1, 2, 3, 4] [10, 20, 30, 40]",
            "[5, 6] [5, 6]",
            "[[0, 0, 0], [0, 1, 2], [1, 3, 5]] [3, 6, 9]",
            "[1, 1, 1, 1, 1, 1] [9, 2, 1, 4, 1, 6]",
            "[a, b, c] [a0, b1, c2] [97, 98, 99] [65, 66, 67]",
            "[106, 206, 306] [[101, 2, 3], [101, 102, 3], [101, 102, 103]] [1] [3, 3, 5, 7, 3]",
        ]
    );
    assert_eq!(call(src, "past", &[2]), Some(2));
    let err = run_err(src, "past", &[3]);
    assert!(err.contains("0 <= index < len()"), "{err}");
    // The check, which calls where the array is shared, is before the
    // loops; in `past`, whose loop is the same, and in `main`'s, some of
    // which read the array as a value, the module has it.
    let wasm = wasm_no_trace(src);
    assert_eq!(calls_in_loops(&wasm, "squares", "ayu.array_own"), 0);
    assert_eq!(calls_in_loops(&wasm, "table", "ayu.array_own"), 0);
    assert_eq!(calls_in_loops(&wasm, "past", "ayu.array_own"), 0);
    assert!(calls_in_loops(&wasm, "main", "ayu.array_own") > 0);
}

/// A loop that sets elements of an array and does not push to it keeps the
/// array's length in a local, read once where the loop begins (SPEC §9):
/// the bounds checks of its `at` and `set` see the length they would read
/// from the array, with an array something else holds, loops in loops, an
/// array that grows or shrinks between two loops, and more arrays than have
/// a local.
#[test]
fn a_loop_that_sets_reads_the_length_once() {
    let src = r#"
// The last index is in range and the next is not, whatever the length.
pub fn edge(n: Int, at: Int) -> Int {
  var xs = Array.filled(n, 1)
  var sum = 0
  for round in 0..3 {
    for i in 0..n {
      xs = xs.set(i, xs.at(i) + round)
    }
    xs = xs.set(at, 50)
    sum = sum + xs.at(at) + xs.len()
  }
  sum
}

pub fn read_past(n: Int) -> Int {
  var xs = Array.filled(n, 1)
  var sum = 0
  for i in 0..n {
    xs = xs.set(i, i)
    sum = sum + xs.at(i + 1)
  }
  sum
}

pub fn main() with Stdio {
  // The length changes between two loops, and inside an outer one.
  var xs = [1, 2, 3]
  for i in 0..xs.len() {
    xs = xs.set(i, xs.at(i) * 2)
  }
  xs = xs.push(7).push(8)
  for i in 0..xs.len() {
    xs = xs.set(i, xs.at(i) + xs.len())
  }
  xs = xs.pop()
  for i in 0..xs.len() {
    xs = xs.set(i, xs.at(i) + xs.len())
  }
  print("${xs}")
  var grown = [0]
  for round in 0..4 {
    for i in 0..grown.len() {
      grown = grown.set(i, grown.at(i) + round)
    }
    grown = grown.push(grown.len())
  }
  print("${grown}")
  // An array something else holds, copied where the loop begins.
  var ys = [4, 5, 6]
  let before = ys
  for i in 0..3 {
    ys = ys.set(2 - i, ys.at(i) + ys.len())
  }
  print("${before} ${ys}")
  // More arrays in one loop than have a local each, one of them pushed to.
  var a = [1, 1]
  var b = [2, 2]
  var c = [3, 3]
  var d = [4, 4]
  var e = [5, 5]
  var f: Array[Int] = []
  for i in 0..2 {
    a = a.set(i, a.len() + i)
    b = b.set(i, b.at(i) + a.at(i))
    c = c.set(i, c.at(i) + b.at(i))
    d = d.set(i, d.at(i) + c.at(i))
    e = e.set(i, e.at(i) + d.at(i))
    f = f.push(e.at(i) + f.len())
  }
  print("${a} ${b} ${c} ${d} ${e} ${f}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "[11, 13, 15, 16]",
            "[6, 7, 7, 6, 4]",
            "[4, 5, 6] [10, 8, 7]",
            "[2, 3] [4, 5] [7, 8] [11, 12] [16, 17] [16, 18]",
        ]
    );
    assert_eq!(call(src, "edge", &[5, 4]), Some(165));
    assert_eq!(call(src, "edge", &[1, 0]), Some(153));
    for (name, args) in [
        ("edge", &[5, 5][..]),
        ("edge", &[0, 0]),
        ("read_past", &[3]),
    ] {
        let err = run_err(src, name, args);
        assert!(err.contains("0 <= index < len()"), "{name}: {err}");
    }
}

/// A string compared with a literal, in a `match` or with `==`, is compared
/// in place: the length, then the bytes by one or two loads for a literal of
/// up to eight (SPEC §9). It says what the general comparison says, for
/// every length around eight, a difference at any byte, a string one byte
/// longer or shorter, text that is not ASCII, and the empty string.
#[test]
fn a_string_is_compared_with_a_literal_as_with_any_string() {
    let src = r#"
fn which(s: String) -> Int = match s {
  "" => 0
  "a" => 1
  "ab" => 2
  "abc" => 3
  "abcd" => 4
  "abcde" => 5
  "abcdef" => 6
  "abcdefg" => 7
  "abcdefgh" => 8
  "abcdefghi" => 9
  "abcdefghijklmnopq" => 10
  "é" => 11
  "日本" => 12
  "日本語" => 13
  "abd" => 14
  "abc" => 99
  _ => -1
}

// The same with `==`, the literal on either side, and `!=`.
fn equal(s: String) -> Int {
  var found = -1
  if s == "" { found = 0 }
  if "a" == s { found = 1 }
  if s == "ab" { found = 2 }
  if "abc" == s { found = 3 }
  if s == "abcd" { found = 4 }
  if !(s != "abcde") { found = 5 }
  if s == "abcdef" { found = 6 }
  if !("abcdefg" != s) { found = 7 }
  if s == "abcdefgh" { found = 8 }
  if s == "abcdefghi" { found = 9 }
  if s == "abcdefghijklmnopq" { found = 10 }
  if s == "é" { found = 11 }
  if s == "日本" { found = 12 }
  if s == "日本語" { found = 13 }
  if s == "abd" { found = 14 }
  found
}

fn xs(n: Int) -> String {
  var out = ""
  for _ in 0..n {
    out = out + "x"
  }
  out
}

// With no literal in sight: the general comparison.
fn slow(s: String, names: Array[String]) -> Int {
  for (i, name) in names.enumerate() {
    if s == name {
      return i
    }
  }
  -1
}

fn inside(s: Option[String], pair: (String, Int)) -> Int = match (s, pair) {
  (Some("ab"), ("abcde", n)) => n
  (Some("abcdefgh"), (_, 2)) => 20
  (None, ("", _)) => 30
  _ => -1
}

pub fn main() with Stdio {
  let names = ["", "a", "ab", "abc", "abcd", "abcde", "abcdef", "abcdefg", "abcdefgh", "abcdefghi", "abcdefghijklmnopq", "é", "日本", "日本語", "abd"]
  var tried = 0
  var wrong = 0
  var matched = 0
  for name in names {
    var all = [name, name + "a", name + "é", "a" + name, name + name]
    // Not ASCII: left whole.
    if name.len() < 18 && !name.starts_with("é") && !name.starts_with("日") {
      for i in 0..name.len() {
        // One byte changed, one left out, one put in.
        all = all.push(name.substring(0, i) + "x" + name.substring(i + 1, name.len()))
        all = all.push(name.substring(0, i) + name.substring(i + 1, name.len()))
        all = all.push(name.substring(0, i) + "x" + name.substring(i, name.len()))
      }
    }
    for s in all {
      let want = slow(s, names)
      tried = tried + 1
      if which(s) != want || equal(s) != want || equal("" + s + "") != want {
        wrong = wrong + 1
        print("${s}: ${which(s)} ${equal(s)} ${want}")
      }
      if want >= 0 {
        matched = matched + 1
      }
    }
  }
  print("${tried} ${wrong} ${matched}")
  // The first arm that matches, and a string made here against a literal.
  print("${which("ab" + "c")} ${xs(8) == "xxxxxxxx"} ${xs(7) == "xxxxxxxx"} ${xs(9) != "xxxxxxxx"}")
  print("${inside(Some("ab"), ("abcde", 7))} ${inside(Some("abcdefgh"), ("q", 2))} ${inside(None, ("", 0))} ${inside(Some("ab"), ("abcdf", 7))} ${inside(Some("abcdefgi"), ("q", 2))}")
}
"#;
    let out = lines(src);
    let counts: Vec<i64> = out[0].split(' ').map(|n| n.parse().unwrap()).collect();
    assert!(
        counts[0] > 250 && counts[1] == 0 && counts[2] > 20,
        "{out:?}"
    );
    assert_eq!(out[1..], ["3 true false true", "7 20 30 -1 -1"]);
}

/// A `match` on a string whose first arms are literals looks the string up
/// (by length, then by its first bytes, by halving) and jumps to the arm,
/// so it does not cost by the number of arms (SPEC §9). It takes the arm
/// that trying them in turn would: with many lengths, many names of one
/// length, bytes past 127, long names that begin alike, the same name
/// twice, and arms with a guard or a binding after the literals.
#[test]
fn a_match_on_names_finds_the_arm_trying_them_in_turn_would() {
    // Names of every length up to 12, several of each, some beginning
    // alike and some not ASCII.
    let mut names: Vec<String> = vec![String::new()];
    let letters = ["a", "b", "z", "é", "日", "~", "A", "\u{7f}", "ÿ"];
    for len in 1..=12usize {
        for (k, first) in letters.iter().enumerate() {
            // The same beginning, and a difference at the last byte or at
            // one in the middle.
            let mut name = String::new();
            while name.len() + first.len() <= len {
                name.push_str(first);
            }
            while name.len() < len {
                name.push('q');
            }
            names.push(name.clone());
            if len >= 2 && name.is_char_boundary(len - 1) {
                names.push(format!("{}{}", &name[..len - 1], k));
            }
            if len >= 4 && name.is_char_boundary(len / 2) && name.is_char_boundary(len / 2 + 1) {
                names.push(format!("{}{}{}", &name[..len / 2], k, &name[len / 2 + 1..]));
            }
        }
    }
    // Long names with the same first eight bytes, and with the same last.
    for tail in ["x", "y", "xx", "abcdefgh", "abcdefgi"] {
        names.push(format!("commonly{tail}"));
        names.push(format!("{tail}commonly"));
    }
    names.sort();
    names.dedup();
    // An order that is not the sorted one.
    let n = names.len();
    let names: Vec<String> = (0..n).map(|i| names[i * 7 % n].clone()).collect();
    assert!(n > 250 && !n.is_multiple_of(7), "{n}");
    // What is looked up: each name, and each with its last byte left out,
    // a byte more, and its first character doubled.
    let mut asked: Vec<String> = Vec::new();
    for name in &names {
        asked.push(name.clone());
        asked.push(format!("{name}q"));
        if let Some((at, c)) = name.char_indices().next_back() {
            asked.push(name[..at].to_string());
            asked.push(format!(
                "{}{}",
                &name[..at],
                if c == 'q' { 'r' } else { 'q' }
            ));
        }
        if let Some(c) = name.chars().next() {
            asked.push(format!("{c}{name}"));
        }
    }
    let quoted = |s: &String| format!("{s:?}").replace("\\u{7f}", "\u{7f}");
    let arms: String = names
        .iter()
        .enumerate()
        .map(|(i, name)| format!("  {} => {i}\n", quoted(name)))
        .collect();
    let list = |xs: &[String]| xs.iter().map(quoted).collect::<Vec<_>>().join(", ");
    let src = format!(
        r#"
fn which(s: String) -> Int = match s {{
{arms}  // The same names again never win, a guard and a binding come after.
  {again} => -5
  "guarded" if s.len() > 100 => -6
  "guarded" => -2
  other if other.len() == 30 => -3
  _ => -1
}}

// Fewer literals than are worth looking up, one that reads `s` in its arm,
// and a match that is the function's result through `return`.
fn few(s: String) -> Int = match s {{
  "one" => 1
  "two" => 2
  _ => 0
}}

fn echo(s: String) -> String {{
  let out = match s {{
    "alpha" => s + "!"
    "beta" => s + s
    "gamma" => return "g"
    "delta" => "d"
    "" => "empty"
    _ => s + "?"
  }}
  out + "."
}}

fn slow(s: String, names: Array[String]) -> Int {{
  for (i, name) in names.enumerate() {{
    if s == name {{
      return i
    }}
  }}
  if s == "guarded" {{ -2 }} else if s.len() == 30 {{ -3 }} else {{ -1 }}
}}

pub fn main() with Stdio {{
  let names = [{names}]
  let asked = [{asked}, "guarded", "guardee", "123456789012345678901234567890"]
  var wrong = 0
  var found = 0
  for s in asked {{
    let want = slow(s, names)
    // A string made here, not the literal's own.
    let got = which("" + s)
    if got != want || which(s) != want {{
      wrong = wrong + 1
      print("${{s}}: ${{got}} ${{want}}")
    }}
    if want >= 0 {{
      found = found + 1
    }}
  }}
  print("${{asked.len()}} ${{wrong}} ${{found}}")
  print("${{few("one")}} ${{few("two")}} ${{few("three")}} ${{few("")}}")
  print("${{echo("alpha")}} ${{echo("beta")}} ${{echo("gamma")}} ${{echo("delta")}} ${{echo("")}} ${{echo("alphb")}}")
}}
"#,
        again = quoted(&names[3]),
        names = list(&names),
        asked = list(&asked),
    );
    let out = lines(&src);
    let counts: Vec<usize> = out[0].split(' ').map(|n| n.parse().unwrap()).collect();
    assert!(
        counts[0] > 1000 && counts[1] == 0 && counts[2] >= n,
        "{out:?}"
    );
    assert_eq!(
        out[1..],
        ["1 2 0 0", "alpha!. betabeta. g d. empty. alphb?."]
    );
}

/// A `match` on an `Int` or a `Char` whose first arms are literals jumps to
/// the arm: by a table indexed by the value where the literals lie close
/// together, by halving where they do not (SPEC §9). It takes the arm that
/// trying them in turn would: for values below, between and above the
/// literals, the largest `Int` and the smallest that can be written, a
/// literal written twice, and
/// arms with a guard or a binding after the literals.
#[test]
fn a_match_on_numbers_finds_the_arm_trying_them_in_turn_would() {
    // Close together with gaps, negative, around zero; far apart, with the
    // ends of the range; and each kind in an order that is not sorted.
    let close: Vec<i64> = (-40..90).filter(|v| v % 5 != 3).collect();
    let mut apart: Vec<i64> = (0..70)
        .map(|i| i * i * i * 1_000_003 - 9_000_000_000)
        .collect();
    // (The smallest `Int` of all has no literal.)
    apart.extend([i64::MAX, i64::MIN + 1, i64::MAX - 1, 0, -1, 1]);
    let mut few_wide: Vec<i64> = (0..40)
        .map(|i| (i64::MIN + 1).wrapping_add(461_168_601_842_738_790_i64.wrapping_mul(i)))
        .collect();
    few_wide.extend([-1, 0, i64::MAX]);
    let chars_close: Vec<char> = ('!'..='~')
        .filter(|c| *c != 'q' && *c != '\\' && *c != '\'')
        .collect();
    let chars_apart: Vec<char> = [
        'a',
        'é',
        'あ',
        '日',
        '本',
        '語',
        '\u{10ffff}',
        'A',
        '😀',
        'z',
        '0',
    ]
    .into_iter()
    .chain((0..30).map(|i| char::from_u32(0x4e00 + i * 997).unwrap()))
    .collect();
    // Enough arms of each for the lookup (32).
    for n in [
        close.len(),
        apart.len(),
        few_wide.len(),
        chars_close.len(),
        chars_apart.len(),
    ] {
        assert!(n >= 32);
    }
    let shuffled = |n: usize| {
        let step = [7, 11, 13]
            .into_iter()
            .find(|s| !n.is_multiple_of(*s))
            .unwrap();
        (0..n).map(move |i| i * step % n)
    };
    let int_arms = |vs: &[i64]| -> String {
        shuffled(vs.len())
            .map(|i| format!("  {} => {i}\n", vs[i]))
            .collect()
    };
    let char_arms = |vs: &[char]| -> String {
        shuffled(vs.len())
            .map(|i| format!("  '{}' => {i}\n", vs[i]))
            .collect()
    };
    let ints = |vs: &[i64]| {
        vs.iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let chars = |vs: &[char]| {
        vs.iter()
            .map(|c| format!("'{c}'"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    // What is asked: each literal and its neighbours.
    let asked = |vs: &[i64]| {
        let mut out: Vec<i64> = Vec::new();
        for v in vs {
            out.extend([*v, v.wrapping_sub(1), v.wrapping_add(1), v.wrapping_mul(2)]);
        }
        out.extend([i64::MAX, 4_294_967_296, -4_294_967_296, 4_294_967_296 + 5]);
        out.retain(|v| *v != i64::MIN);
        ints(&out)
    };
    let src = format!(
        r#"
fn near(k: Int) -> Int = match k {{
{close}  {again} => -5
  n if n == 1000 => -2
  _ => -1
}}

fn apart(k: Int) -> Int = match k {{
{apart}  {again_apart} => -5
  n if n == 1000 => -2
  _ => -1
}}

fn wide(k: Int) -> Int = match k {{
{few_wide}  _ => -1
}}

fn letter(c: Char) -> Int = match c {{
{chars_close}  'q' if c.to_int() > 0 => -2
  _ => -1
}}

fn glyph(c: Char) -> Int = match c {{
{chars_apart}  other if other.to_int() == 955 => -2
  _ => -1
}}

fn slow(k: Int, keys: Array[Int]) -> Int {{
  for (i, key) in keys.enumerate() {{
    if k == key {{
      return i
    }}
  }}
  if k == 1000 {{ -2 }} else {{ -1 }}
}}

fn slow_char(c: Char, keys: Array[Char], other: Char) -> Int {{
  for (i, key) in keys.enumerate() {{
    if c == key {{
      return i
    }}
  }}
  if c == other {{ -2 }} else {{ -1 }}
}}

pub fn main() with Stdio {{
  var tried = 0
  var wrong = 0
  let close_keys = [{close_keys}]
  for k in [{close_asked}, 1000] {{
    tried = tried + 1
    if near(k) != slow(k, close_keys) {{
      wrong = wrong + 1
      print("close ${{k}}: ${{near(k)}}")
    }}
  }}
  let apart_keys = [{apart_keys}]
  for k in [{apart_asked}, 1000] {{
    tried = tried + 1
    if apart(k) != slow(k, apart_keys) {{
      wrong = wrong + 1
      print("apart ${{k}}: ${{apart(k)}}")
    }}
  }}
  let wide_keys = [{wide_keys}]
  for k in [{wide_asked}] {{
    tried = tried + 1
    if wide(k) != slow(k, wide_keys) && !(k == 1000 && wide(k) == -1) {{
      wrong = wrong + 1
      print("wide ${{k}}: ${{wide(k)}}")
    }}
  }}
  let letters = [{letters}]
  let glyphs = [{glyphs}]
  for c in [{letters}, {glyphs}, 'q', 'λ', ' ', '\n', '\u{{7f}}', '\u{{80}}', '\u{{10fffe}}', 'b', 'か'] {{
    tried = tried + 2
    if letter(c) != slow_char(c, letters, 'q') || glyph(c) != slow_char(c, glyphs, 'λ') {{
      wrong = wrong + 1
      print("char ${{c}}: ${{letter(c)}} ${{glyph(c)}}")
    }}
  }}
  print("${{tried}} ${{wrong}}")
}}
"#,
        close = int_arms(&close),
        again = close[4],
        apart = int_arms(&apart),
        again_apart = apart[4],
        few_wide = int_arms(&few_wide),
        chars_close = char_arms(&chars_close),
        chars_apart = char_arms(&chars_apart),
        close_keys = ints(&close),
        close_asked = asked(&close),
        apart_keys = ints(&apart),
        apart_asked = asked(&apart),
        wide_keys = ints(&few_wide),
        wide_asked = asked(&few_wide),
        letters = chars(&chars_close),
        glyphs = chars(&chars_apart),
    );
    let out = lines(&src);
    let counts: Vec<usize> = out[0].split(' ').map(|n| n.parse().unwrap()).collect();
    assert!(counts[0] >= 900 && counts[1] == 0, "{out:?}");
}
