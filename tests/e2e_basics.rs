// The basics: expressions, blocks, structs, matches, and the errors of each.
mod common;
use common::*;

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
            "1:1: unknown attribute '@deny'; the attributes are @allow, @arg, @column, @database, @health, @json, @route, @table and @xml",
        ),
        (
            "@xml(strict)\nfn f() {}",
            "1:1: `@xml` goes before a type that derives Xml, or one of its fields or constructors",
        ),
        (
            "struct P derives Eq {\n  @xml(attr)\n  x: Int\n}",
            "2:3: `@xml` is read by `derives Xml`, which 'P' does not have",
        ),
        (
            "@xml(name: \"p\") enum E { A }",
            "1:1: `@xml` is read by `derives Xml`, which 'E' does not have",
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
