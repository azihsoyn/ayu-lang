//! The range analysis (`src/range.rs`) leaves out the overflow and
//! division checks it proves cannot fail. A check left out wrongly would let
//! arithmetic wrap around in silence, so these tests build programs with it
//! and without it (`AYU_NO_RANGE=1`) and require the two to agree on every
//! call: the same result, or the same failure at the same site.

use ayu::runtime::{RunOptions, Runner};

/// Builds `src` without trace points, with or without the range analysis.
fn build(src: &str, ranges: bool) -> Vec<u8> {
    build_in(src, ayu::Mode::Build, ranges)
}

/// The same with the program's tests, in [`ayu::Mode::Test`].
fn build_in(src: &str, mode: ayu::Mode, ranges: bool) -> Vec<u8> {
    let program =
        ayu::check_mode(src, mode).unwrap_or_else(|e| panic!("compile error: {e}\n{src}"));
    let options = ayu::codegen::Options {
        trace: false,
        ..Default::default()
    };
    let wasm = if ranges {
        ayu::codegen::generate(&program, options)
    } else {
        ayu::codegen::generate_without_ranges(&program, options)
    };
    wasmparser::validate(&wasm).expect("generated module must validate");
    wasm
}

/// What a call gives: its value, or the failure's text.
fn outcome(runner: &Runner, name: &str, args: &[i64]) -> Result<Option<i64>, String> {
    runner
        .call(name, args, RunOptions::default())
        .map(|(v, _)| v)
        .map_err(|e| e.to_string())
}

/// The overflow, division and shift sites of a module: those of operations
/// that kept their check.
fn checked(wasm: &[u8]) -> Vec<String> {
    ayu::runtime::sites(wasm)
        .into_iter()
        .filter(|s| ["overflow", "divide", "shift"].contains(&s.kind.as_str()))
        .map(|s| format!("{} {}:{} {}", s.func, s.line, s.col, s.text))
        .collect()
}

const MIN: &str = "(-9223372036854775807 - 1)";

/// The values around the edges of an `Int`, and a few in between.
const EDGES: [i64; 13] = [
    i64::MIN,
    i64::MIN + 1,
    -4294967296,
    -3037000500,
    -2,
    -1,
    0,
    1,
    2,
    3037000500,
    4294967296,
    i64::MAX - 1,
    i64::MAX,
];

fn literal(n: i64) -> String {
    if n == i64::MIN {
        MIN.to_string()
    } else if n < 0 {
        format!("({n})")
    } else {
        n.to_string()
    }
}

/// A small random number generator (xorshift), so that a failure can be
/// reproduced from its seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len())]
    }
}

/// Writes random functions of two `Int`s around the edges: branches on
/// comparisons, loops with a bounded number of rounds, `match` on `Int`s,
/// early returns, and every operator that can fail.
struct Gen {
    rng: Rng,
    /// Variables that can be read: the parameters, `x` and `y`, and the
    /// counters of the loops around.
    readable: Vec<String>,
    fresh: usize,
}

impl Gen {
    fn constant(&mut self) -> String {
        match self.rng.below(4) {
            0 => literal(*self.rng.pick(&EDGES)),
            _ => literal(*self.rng.pick(&[-3, -1, 0, 1, 2, 3, 7, 10, 100])),
        }
    }

    fn atom(&mut self) -> String {
        if self.rng.below(3) == 0 {
            self.constant()
        } else {
            let i = self.rng.below(self.readable.len());
            self.readable[i].clone()
        }
    }

    fn expr(&mut self, depth: usize) -> String {
        if depth == 0 {
            return self.atom();
        }
        let d = depth - 1;
        match self.rng.below(15) {
            0..=2 => self.atom(),
            3 => format!("-{}", self.paren(d)),
            4 => format!("{}.wrapping_add({})", self.paren(d), self.expr(d)),
            5 => format!("{} % {}", self.paren(d), self.constant()),
            6 => format!("\"{}\".len()", "ab".repeat(self.rng.below(3))),
            12 => {
                let op = self.rng.pick(&["bit_and", "bit_or", "bit_xor"]);
                format!("{}.{op}({})", self.paren(d), self.expr(d))
            }
            13 => {
                let op =
                    self.rng
                        .pick(&["bit_not", "count_ones", "leading_zeros", "trailing_zeros"]);
                format!("{}.{op}()", self.paren(d))
            }
            14 => {
                // An amount written in the code must be 0 to 63; another
                // may be anything, and fails outside that.
                let op = self
                    .rng
                    .pick(&["shift_left", "shift_right", "shift_right_unsigned"]);
                let amount = match self.rng.below(3) {
                    0 => self.rng.pick(&["0", "1", "31", "63"]).to_string(),
                    1 => format!("{}.bit_and(63)", self.paren(d)),
                    _ => self.rng.pick(&self.readable).clone(),
                };
                format!("{}.{op}({amount})", self.paren(d))
            }
            _ => {
                let op = self.rng.pick(&["+", "-", "*", "/", "%", "+", "-"]);
                format!("{} {op} {}", self.paren(d), self.paren(d))
            }
        }
    }

    fn paren(&mut self, depth: usize) -> String {
        format!("({})", self.expr(depth))
    }

    fn cond(&mut self, depth: usize) -> String {
        let cmp = *self.rng.pick(&["<", "<=", ">", ">=", "==", "!="]);
        match self.rng.below(if depth == 0 { 2 } else { 6 }) {
            0 => {
                let v = self.rng.pick(&self.readable).clone();
                format!("{v} {cmp} {}", self.constant())
            }
            1 => format!("{} {cmp} {}", self.expr(1), self.expr(1)),
            2 => format!("({}) && ({})", self.cond(depth - 1), self.cond(depth - 1)),
            3 => format!("({}) || ({})", self.cond(depth - 1), self.cond(depth - 1)),
            4 => format!("!({})", self.cond(depth - 1)),
            _ => {
                let v = self.rng.pick(&self.readable).clone();
                format!("{} {cmp} {v}", self.constant())
            }
        }
    }

    fn block(&mut self, depth: usize, indent: &str) -> String {
        let n = 1 + self.rng.below(3);
        (0..n)
            .map(|_| self.stmt(depth, indent))
            .collect::<Vec<_>>()
            .join("")
    }

    fn stmt(&mut self, depth: usize, ind: &str) -> String {
        let var = *self.rng.pick(&["x", "y"]);
        let inner = format!("{ind}  ");
        let choice = if depth == 0 { 0 } else { self.rng.below(9) };
        match choice {
            0..=2 => format!("{ind}{var} = {}\n", self.expr(2)),
            3 => format!(
                "{ind}if {} {{\n{}{ind}}} else {{\n{}{ind}}}\n",
                self.cond(2),
                self.block(depth - 1, &inner),
                self.block(depth - 1, &inner),
            ),
            4 => format!("{ind}if {} {{ return {} }}\n", self.cond(1), self.expr(1)),
            5 => {
                // At most three rounds, whatever the condition.
                self.fresh += 1;
                let k = format!("k{}", self.fresh);
                let cond = self.cond(1);
                self.readable.push(k.clone());
                let body = self.block(depth - 1, &inner);
                self.readable.pop();
                format!(
                    "{ind}var {k} = 0\n{ind}while ({cond}) && {k} < 3 {{\n{body}{inner}{k} = {k} + 1\n{ind}}}\n"
                )
            }
            6 => {
                self.fresh += 1;
                let i = format!("i{}", self.fresh);
                let (from, to) = *self.rng.pick(&[
                    (0, 3),
                    (-2, 1),
                    (i64::MAX - 2, i64::MAX),
                    (i64::MIN, i64::MIN + 2),
                    (5, 5),
                ]);
                self.readable.push(i.clone());
                let body = self.block(depth - 1, &inner);
                self.readable.pop();
                format!(
                    "{ind}for {i} in {}..{} {{\n{body}{ind}}}\n",
                    literal(from),
                    literal(to)
                )
            }
            7 => {
                let v = self.rng.pick(&self.readable).clone();
                // A pattern is a literal, which `MIN` cannot be.
                let c = *self.rng.pick(&[i64::MIN + 1, -1, 0, 1, 2, 7, i64::MAX]);
                let guard = self.cond(0);
                format!(
                    "{ind}match {v} {{\n{inner}{c} => {{\n{}{inner}}}\n{inner}_ if {guard} => {{\n{}{inner}}}\n{inner}_ => {{\n{}{inner}}}\n{ind}}}\n",
                    self.block(depth - 1, &format!("{inner}  ")),
                    self.block(depth - 1, &format!("{inner}  ")),
                    self.block(depth - 1, &format!("{inner}  ")),
                )
            }
            _ => {
                // A match that binds the scrutinee.
                self.fresh += 1;
                let m = format!("m{}", self.fresh);
                let scrut = self.expr(1);
                self.readable.push(m.clone());
                let body = self.block(depth - 1, &format!("{inner}  "));
                self.readable.pop();
                format!("{ind}match {scrut} {{\n{inner}{m} => {{\n{body}{inner}}}\n{ind}}}\n")
            }
        }
    }

    fn func(&mut self, name: &str) -> String {
        self.func_as("pub fn", name)
    }

    fn func_as(&mut self, kind: &str, name: &str) -> String {
        self.readable = vec!["a".into(), "b".into(), "x".into(), "y".into()];
        let body = self.block(3, "  ");
        format!(
            "{kind} {name}(a: Int, b: Int) -> Int {{\n  var x = a\n  var y = b\n{body}  x.wrapping_add(y.wrapping_mul(3))\n}}\n\n"
        )
    }

    /// An argument for a private function: of a few values, of a range, or
    /// anything.
    fn argument(&mut self, v: &str) -> String {
        let c = self.constant();
        match self.rng.below(7) {
            0 => c,
            1 => format!("{v} % 7"),
            2 => format!("{v}.bit_and(15)"),
            3 => format!("({v} % 5).wrapping_add({c})"),
            4 => format!("(if {v} > {c} {{ {c} }} else {{ {v} }})"),
            5 => format!("(if {v} < {c} {{ {c} }} else {{ {v} }})"),
            _ => v.to_string(),
        }
    }

    /// A private function `g`, one that calls it with what it was given cut
    /// down, and a public one that calls both from a few places: what `g` is
    /// given is what these calls give it.
    fn private(&mut self, i: usize) -> String {
        let g = self.func_as("fn", &format!("g{i}"));
        self.readable = vec!["a".into(), "b".into()];
        let (p, q) = (self.argument("a"), self.argument("b"));
        let mut calls = Vec::new();
        for _ in 0..1 + self.rng.below(3) {
            let (x, y) = (self.argument("a"), self.argument("b"));
            let f = if self.rng.below(3) == 0 { "h" } else { "g" };
            calls.push(format!("{f}{i}({x}, {y})"));
        }
        let cond = self.cond(0);
        let (first, rest) = calls.split_first().unwrap();
        let rest: String = rest
            .iter()
            .map(|c| format!("  if {cond} {{ total = total.wrapping_add({c}) }}\n"))
            .collect();
        format!(
            "{g}fn h{i}(a: Int, b: Int) -> Int = g{i}({p}, {q})\n\npub fn f{i}(a: Int, b: Int) -> Int {{\n  var total = {first}\n{rest}  total\n}}\n\n"
        )
    }
}

/// Random programs around the edges agree with and without the analysis on
/// every pair of edge values, and the analysis leaves some checks out.
#[test]
fn random_programs_fail_where_they_did() {
    let funcs = 20;
    let mut dropped = 0;
    // `AYU_RANGE_SEEDS=1000` tries more programs.
    let seeds = std::env::var("AYU_RANGE_SEEDS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(8u64);
    for seed in 1..=seeds {
        let mut g = Gen {
            rng: Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1),
            readable: Vec::new(),
            fresh: 0,
        };
        let src: String = (0..funcs).map(|i| g.func(&format!("f{i}"))).collect();
        let (on, off) = (build(&src, true), build(&src, false));
        dropped += checked(&off).len() - checked(&on).len();
        let (on, off) = (Runner::new(&on).unwrap(), Runner::new(&off).unwrap());
        for i in 0..funcs {
            let name = format!("f{i}");
            for a in EDGES {
                for b in EDGES {
                    let (x, y) = (outcome(&on, &name, &[a, b]), outcome(&off, &name, &[a, b]));
                    assert_eq!(
                        x, y,
                        "seed {seed}, {name}({a}, {b}): with the range analysis, without\n{src}"
                    );
                }
            }
        }
    }
    assert!(dropped > 100, "only {dropped} checks left out");
}

/// The same for private functions, which are given only what the calls in
/// the program give them (`g(a % 7, 3)`): what is proved from that holds on
/// every call.
#[test]
fn random_private_functions_fail_where_they_did() {
    let funcs = 12;
    let (mut dropped, mut more) = (0, 0);
    let seeds = std::env::var("AYU_RANGE_SEEDS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(8u64);
    for seed in 1..=seeds {
        let mut g = Gen {
            rng: Rng(seed.wrapping_mul(0xD1B5_4A32_D192_ED03) | 1),
            readable: Vec::new(),
            fresh: 0,
        };
        let src: String = (0..funcs).map(|i| g.private(i)).collect();
        let (on, off) = (build(&src, true), build(&src, false));
        dropped += checked(&off).len() - checked(&on).len();
        // The same functions, public: what is left out beyond those is left
        // out for what the functions are given.
        let public = build(
            &src.replace("\nfn g", "\npub fn g")
                .replacen("fn g0", "pub fn g0", 1),
            true,
        );
        more += checked(&public).len() - checked(&on).len();
        let (on, off) = (Runner::new(&on).unwrap(), Runner::new(&off).unwrap());
        for i in 0..funcs {
            let name = format!("f{i}");
            for a in EDGES {
                for b in EDGES {
                    let (x, y) = (outcome(&on, &name, &[a, b]), outcome(&off, &name, &[a, b]));
                    assert_eq!(
                        x, y,
                        "seed {seed}, {name}({a}, {b}): with the range analysis, without\n{src}"
                    );
                }
            }
        }
    }
    assert!(dropped > 100, "only {dropped} checks left out");
    assert!(
        more > 20,
        "only {more} checks left out for the arguments given"
    );
}

/// A private function is given what the program's calls give it, so what
/// it does with that is proved: `make(depth - 1)` when every call gives 0
/// to 20. One that something else can start (a closure, a spawned task, a
/// `pub`) is given anything, and so is one whose arguments do not settle.
#[test]
fn what_a_private_function_is_given_is_known() {
    let src = "
enum Tree {
  Leaf
  Node(Tree, Tree)
}
fn make(depth: Int) -> Tree = if depth == 0 { Leaf } else { Node(make(depth - 1), make(depth - 1)) }
fn count(t: Tree) -> Int = match t {
  Leaf => 1,
  Node(l, r) => count(l).wrapping_add(count(r)),
}
pub fn trees(n: Int) -> Int = count(make(n.bit_and(7)))

fn wide(depth: Int) -> Int = if depth == 0 { 0 } else { wide(depth - 1) }
pub fn any(n: Int) -> Int = wide(n)

fn even(n: Int) -> Int = if n == 0 { 1 } else { odd(n - 1) }
fn odd(n: Int) -> Int = if n == 0 { 0 } else { even(n - 1) }
pub fn parity(n: Int) -> Int = even(n.bit_and(31))

fn far(n: Int) -> Int = if n == 0 { 0 } else { far(n - 1) }
pub fn long() -> Int = far(1000)

fn next(n: Int) -> Int = n + 1
fn before(n: Int) -> Int = n - 1
pub fn near(n: Int) -> Int = next(n.bit_and(255)) + before(n.bit_and(255))
pub fn edge(n: Int) -> Int = if n < 9223372036854775807 { next(n) } else { 0 }
fn above(n: Int) -> Int = n + 1
pub fn over(n: Int) -> Int = above(n.bit_and(255)) + above(n)

fn through(n: Int) -> Int = n + 1
pub fn mapped(n: Int) -> Int {
  let f = fn(i: Int) -> Int { through(i) }
  through(1) + f(n)
}
fn told(n: Int) -> Int = n + 1
pub fn named(n: Int) -> Int = [n].map(told).at(0) + told(2)

fn square(n: Int) -> Int
  requires n >= 0
= n * n
pub fn squares(n: Int) -> Int = square(n.bit_and(1023)) + square(3)

fn second(a: Int, b: Int) -> Int = a.wrapping_add(b + 1)
pub fn written(n: Int) -> Int {
  var k = 5
  second({ k = n; 1 }, k)
}
pub fn plain() -> Int = second(1, 2)

fn turn(n: Int) -> Int = n + 1
pub fn turns(n: Int) -> Int {
  var i = 0
  var last = 0
  while turn(i) < 10 || i < n {
    last = turn(i)
    i = i.wrapping_add(i).wrapping_add(1)
  }
  last
}
";
    let (on, off) = (build(src, true), build(src, false));
    // Kept: `wide`, which `any` gives anything; `far`, whose argument takes
    // a thousand rounds to settle; `above`, which one call gives anything;
    // `through`, which the closure calls with what it is given; `told`,
    // which is passed as a value; and `second`, whose second argument is
    // read after the first wrote it (a call that gives it 1 and 2 does
    // not make that one safe); `turn`, which a loop gives more each round. `make`, `even`, `odd`, `next`, `before`
    // and `square` keep none.
    // The sums of two calls stay where what a function returns is not known
    // to be small.
    let mut kept = checked(&on);
    kept.sort();
    let expected = [
        "above 27:29 +",
        "far 20:54 -",
        "mapped 33:14 +",
        "named 36:51 +",
        "near 25:51 +",
        "over 28:52 +",
        "second 43:53 +",
        "squares 41:57 +",
        "through 30:31 +",
        "told 35:28 +",
        "turn 50:28 +",
        "wide 13:68 -",
    ];
    assert_eq!(kept, expected, "the checks kept");
    let (on, off) = (Runner::new(&on).unwrap(), Runner::new(&off).unwrap());
    for name in [
        "trees", "any", "parity", "near", "edge", "over", "mapped", "named", "squares", "written",
        "turns",
    ] {
        for n in EDGES.into_iter().chain([3, 7, 20, 31, 255, 1023, -1024]) {
            if name == "any" && !(0..=1000).contains(&n) {
                continue;
            }
            assert_eq!(
                outcome(&on, name, &[n]),
                outcome(&off, name, &[n]),
                "{name}({n})"
            );
        }
    }
    assert_eq!(outcome(&on, "long", &[]), Ok(Some(0)));
    assert!(outcome(&on, "over", &[i64::MAX]).is_err());
    assert!(outcome(&on, "mapped", &[i64::MAX]).is_err());
    assert!(outcome(&on, "named", &[i64::MAX]).is_err());
    assert!(outcome(&on, "written", &[i64::MAX]).is_err());
}

/// What a test's `case` gives a function counts as well: the host runs the
/// case, as it does a test.
#[test]
fn what_a_case_gives_counts() {
    let src = "
fn up(n: Int, depth: Int) -> Int = if depth == 0 { n + 1 } else { up(n, depth - 1) }
test \"small\" { assert_eq(up(1, 3), 2) }
test \"large\" {
  each case { run case() }
  case \"at the end\" { assert(up(9223372036854775807, 3) > 0) }
}
";
    let kept = checked(&build_in(src, ayu::Mode::Test, true));
    assert_eq!(kept, ["up 2:54 +"], "the checks kept");
}

/// Programs written to sit on the edge of what the analysis proves: each
/// check it leaves out is one the program cannot fail, and each one a
/// value away from failing stays.
#[test]
fn edges_of_what_is_proved() {
    let src = format!(
        "
pub fn fib(n: Int) -> Int = if n < 2 {{ n }} else {{ fib(n - 1) + fib(n - 2) }}
pub fn below(n: Int) -> Int = if n <= {max} {{ n + 0 }} else {{ 0 }}
pub fn up(n: Int) -> Int = if n < {max} {{ n + 1 }} else {{ 0 }}
pub fn up_le(n: Int) -> Int = if n <= {max} {{ n + 1 }} else {{ 0 }}
pub fn down(n: Int) -> Int = if n > {min} {{ n - 1 }} else {{ 0 }}
pub fn down_ge(n: Int) -> Int = if n >= {min} {{ n - 1 }} else {{ 0 }}
pub fn neg(n: Int) -> Int = if n != {min} {{ -n }} else {{ 0 }}
pub fn neg_any(n: Int) -> Int = -n
pub fn early(n: Int) -> Int {{
  if n >= 100 {{ return 0 }}
  if n <= -100 {{ return 0 }}
  n * n * n
}}
pub fn wide(n: Int) -> Int {{
  if n >= 3037000500 || n <= -3037000500 {{ return 0 }}
  n * n
}}
pub fn too_wide(n: Int) -> Int {{
  if n >= 3037000501 || n <= -3037000501 {{ return 0 }}
  n * n
}}
pub fn div(a: Int, b: Int) -> Int = if b > 0 {{ a / b + a % b }} else {{ 0 }}
pub fn div_neg(a: Int, b: Int) -> Int = if b < 0 {{ a / b }} else {{ 0 }}
pub fn div_safe(a: Int, b: Int) -> Int = if b < 0 && a > {min} {{ a / b + a % b }} else {{ 0 }}
pub fn rem(a: Int) -> Int = a % 10 + a % -7
pub fn sum(n: Int) -> Int {{
  var total = 0
  for i in 0..n {{
    total = total.wrapping_add(i + 1)
  }}
  total
}}
pub fn count(n: Int) -> Int {{
  var i = 0
  while i < n {{
    i = i + 1
  }}
  i
}}
pub fn grows(n: Int) -> Int {{
  var i = 1
  var k = 0
  while k < n {{
    i = i * 2
    k = k + 1
  }}
  i
}}
pub fn arm(n: Int) -> Int = match n {{
  0 => n - 1,
  m if m > 0 => m - 1,
  m => m + 1,
}}
pub fn length(n: Int) -> Int = \"abc\".len() + n % 3
pub fn requires_it(n: Int) -> Int
  requires n >= 0
= n - 1 + (n % 5 - 5)
fn pick(x: Int, *, low: Int, high: Int) -> Int = x.wrapping_add(low).wrapping_sub(high)
pub fn labelled(n: Int) -> Int {{
  var k = 5
  if n > 0 {{ k = n }}
  let a = pick(n % 10, low: k - 1, high: 0)
  let b = pick(0, low: {{ k = n; k }}, high: k - 1)
  a.wrapping_add(b)
}}
",
        max = i64::MAX,
        min = MIN,
    );
    let (on, off) = (build(&src, true), build(&src, false));
    // Each kept check is one a value can fail, or one the analysis cannot
    // see is safe (a sum of `a / b` and `a % b`; `m`, which the guard of the
    // arm before showed is at most 0); `below`, `up`, `down`, `neg`,
    // `early`, `wide`, `rem`, `sum`, `count`, `length` and `requires_it`
    // keep none.
    let expected = [
        "arm 53:10 +",
        "div 23:54 +",
        "div_neg 24:54 /",
        "div_safe 25:93 +",
        "down_ge 7:72 -",
        "fib 2:62 +",
        "grows 45:11 *",
        // Labelled arguments run in the order written, as positional ones:
        // `k - 1` after `low:` set `k` to `n` can overflow; the first call's
        // cannot.
        "labelled 64:46 -",
        "neg_any 9:33 -",
        "too_wide 21:5 *",
        "up_le 5:63 +",
    ];
    let mut kept = checked(&on);
    kept.sort();
    assert_eq!(kept, expected, "the checks kept");
    let (on, off) = (Runner::new(&on).unwrap(), Runner::new(&off).unwrap());
    let calls: &[(&str, usize)] = &[
        ("fib", 1),
        ("below", 1),
        ("up", 1),
        ("up_le", 1),
        ("down", 1),
        ("down_ge", 1),
        ("neg", 1),
        ("neg_any", 1),
        ("early", 1),
        ("wide", 1),
        ("too_wide", 1),
        ("div", 2),
        ("div_neg", 2),
        ("div_safe", 2),
        ("rem", 1),
        ("arm", 1),
        ("length", 1),
        ("requires_it", 1),
        ("labelled", 1),
    ];
    for (name, arity) in calls {
        for a in EDGES {
            for b in EDGES {
                if *name == "fib" && !(-3..=20).contains(&a) {
                    continue;
                }
                let args = if *arity == 1 { vec![a] } else { vec![a, b] };
                assert_eq!(
                    outcome(&on, name, &args),
                    outcome(&off, name, &args),
                    "{name}{args:?}"
                );
                if *arity == 1 {
                    break;
                }
            }
        }
    }
    for n in [-1, 0, 1, 5] {
        for name in ["sum", "count", "grows"] {
            assert_eq!(
                outcome(&on, name, &[n]),
                outcome(&off, name, &[n]),
                "{name}({n})"
            );
        }
    }
    assert!(outcome(&on, "too_wide", &[3037000500]).is_err());
    assert!(outcome(&on, "grows", &[64]).is_err());
}

/// A product by a constant is a multiple of it, so the last values an `Int`
/// holds are not among its results: `i * 64` is at most `MAX - 63`, and the
/// sum with an index below 64 has no check (the index of element `j` of row
/// `i`). One value further, the check stays.
#[test]
fn a_product_by_a_constant_is_a_multiple_of_it() {
    let src = "
pub fn slot(i: Int, j: Int) -> Int {
  if j < 0 || j >= 64 { return 0 }
  i * 64 + j
}
pub fn slot_past(i: Int, j: Int) -> Int {
  if j < 0 || j > 64 { return 0 }
  i * 64 + j
}
pub fn slot_before(i: Int, j: Int) -> Int {
  if j < 0 || j >= 64 { return 0 }
  i * 64 - j
}
pub fn turned(i: Int, j: Int) -> Int {
  if j < 0 || j >= 8 { return 0 }
  j + -8 * i
}
pub fn by_three(i: Int, j: Int) -> Int {
  if j < 0 || j > 1 { return 0 }
  i * 3 + j
}
pub fn by_three_past(i: Int, j: Int) -> Int {
  if j < 0 || j > 2 { return 0 }
  i * 3 + j
}
pub fn under_three(i: Int, j: Int) -> Int {
  if j < 0 || j > 2 { return 0 }
  i * 3 - j
}
pub fn under_three_past(i: Int, j: Int) -> Int {
  if j < 0 || j > 3 { return 0 }
  i * 3 - j
}
pub fn rows(n: Int) -> Int {
  var total = 0
  for j in 0..64 {
    total = total.wrapping_add(n * 64 + j)
  }
  total
}
";
    let (on, off) = (build(src, true), build(src, false));
    // Each product keeps its check; of the sums and differences, those that
    // can pass the end of an `Int` do. (`MAX` is one more than a multiple of
    // 3 and `MIN` two less than one. `MIN` is a multiple of 64.)
    let expected = [
        "by_three 20:5 *",
        "by_three_past 24:5 *",
        "by_three_past 24:9 +",
        "rows 37:34 *",
        "slot 4:5 *",
        "slot_before 12:10 -",
        "slot_before 12:5 *",
        "slot_past 8:10 +",
        "slot_past 8:5 *",
        "turned 16:10 *",
        "under_three 28:5 *",
        "under_three_past 32:5 *",
        "under_three_past 32:9 -",
    ];
    let mut kept = checked(&on);
    kept.sort();
    assert_eq!(kept, expected, "the checks kept");
    let (on, off) = (Runner::new(&on).unwrap(), Runner::new(&off).unwrap());
    let mut rows: Vec<i64> = EDGES.to_vec();
    for d in [64, 8, 3] {
        for edge in [i64::MAX / d, i64::MIN / d] {
            rows.extend([edge - 1, edge, edge + 1, -edge]);
        }
    }
    for name in [
        "slot",
        "slot_past",
        "slot_before",
        "turned",
        "by_three",
        "by_three_past",
        "under_three",
        "under_three_past",
    ] {
        for &i in &rows {
            for j in [-1, 0, 1, 2, 3, 7, 8, 63, 64, 65] {
                assert_eq!(
                    outcome(&on, name, &[i, j]),
                    outcome(&off, name, &[i, j]),
                    "{name}({i}, {j})"
                );
            }
        }
    }
    for &i in &rows {
        assert_eq!(
            outcome(&on, "rows", &[i]),
            outcome(&off, "rows", &[i]),
            "rows({i})"
        );
    }
    // The largest row has its last element, and the next row fails at the
    // product.
    assert_eq!(
        outcome(&on, "slot", &[i64::MAX / 64, 63]),
        Ok(Some(i64::MAX))
    );
    assert!(outcome(&on, "slot", &[i64::MAX / 64 + 1, 0]).is_err());
}

/// What the bit methods give is bounded (`n.bit_and(255)` is in [0, 255]),
/// and a shift whose amount is known to be 0 to 63 has no check.
#[test]
fn bit_methods_are_bounded() {
    let src = "
pub fn masked(n: Int) -> Int = n.bit_and(255) + 1
pub fn masked_shift(a: Int, n: Int) -> Int = a.shift_left(n.bit_and(63))
pub fn shift_any(a: Int, n: Int) -> Int = a.shift_left(n)
pub fn shift_guarded(a: Int, n: Int) -> Int = if n >= 0 && n < 64 { a.shift_right(n) } else { 0 }
pub fn shift_wide(a: Int, n: Int) -> Int = if n >= 0 && n <= 64 { a.shift_right(n) } else { 0 }
pub fn counts(n: Int) -> Int = n.count_ones() * 3 + n.leading_zeros() - n.trailing_zeros()
pub fn half(n: Int) -> Int = n.shift_right_unsigned(1) + 1
pub fn top_byte(n: Int) -> Int = n.shift_right_unsigned(56) + 1
pub fn small(n: Int) -> Int = if n >= 0 && n < 1000 { n.shift_left(3) + 1 } else { 0 }
pub fn big(n: Int) -> Int = if n >= 0 { n.shift_left(3) + 1 } else { 0 }
pub fn not(n: Int) -> Int = if n < 0 { n.bit_not() - 1 } else { 0 }
pub fn or(n: Int) -> Int = if n >= 0 && n < 16 { n.bit_or(16) * 2 } else { 0 }
pub fn xor(a: Int, b: Int) -> Int = a.bit_xor(b) + 1
";
    let (on, off) = (build(src, true), build(src, false));
    // `shift_any` and `shift_wide` may shift by more than 63; `half` of -1
    // is MAX, and `big` and `xor` know nothing of their result.
    let expected = [
        "big 11:57 +",
        "half 8:56 +",
        "shift_any 4:44 shift_left",
        "shift_wide 6:68 shift_right",
        "xor 14:50 +",
    ];
    let mut kept = checked(&on);
    kept.sort();
    assert_eq!(kept, expected, "the checks kept");
    let (on, off) = (Runner::new(&on).unwrap(), Runner::new(&off).unwrap());
    let amounts = [-1, 0, 1, 62, 63, 64, i64::MAX];
    for name in [
        "masked", "counts", "half", "top_byte", "small", "big", "not", "or",
    ] {
        for a in EDGES {
            assert_eq!(
                outcome(&on, name, &[a]),
                outcome(&off, name, &[a]),
                "{name}({a})"
            );
        }
    }
    for name in [
        "masked_shift",
        "shift_any",
        "shift_guarded",
        "shift_wide",
        "xor",
    ] {
        for a in EDGES {
            for n in EDGES.iter().chain(&amounts) {
                let args = [a, *n];
                assert_eq!(
                    outcome(&on, name, &args),
                    outcome(&off, name, &args),
                    "{name}{args:?}"
                );
            }
        }
    }
    assert!(outcome(&on, "shift_wide", &[1, 64]).is_err());
}

/// What a function returns is known where it is called: an `Int`, and the
/// `Int` in an object it returns (`Ok(n)`, `Some(n)`), which a `match` or a
/// `?` takes out. So `digit(a)? * 10 + digit(b)?` has no check. What is not
/// known stays checked: a field next to another that is anything, a
/// function that calls itself, a variable given something else in a loop.
#[test]
fn what_a_function_returns_is_known() {
    let src = "
struct Two { a: Int, b: Int }

fn digit(d: Int) -> Result[Int, String] =
  if d >= 0 && d <= 9 { Ok(d) } else { Err(\"not a digit\") }
fn pair(a: Int, b: Int) -> Result[Int, String] {
  let x = digit(a)?
  let y = digit(b)?
  Ok(x * 10 + y)
}
pub fn quad(a: Int, b: Int) -> Int = match pair(a, b) {
  Ok(n) => n * 92233720368547758 + 1
  Err(_) => -1
}
pub fn quad_over(a: Int, b: Int) -> Int = match pair(a, b) {
  Ok(n) => n * 93165374109644201
  Err(_) => -1
}
fn small(n: Int) -> Int = if n >= 0 && n <= 3037000499 { n } else { 0 }
fn wide(n: Int) -> Int = if n >= 0 && n <= 3037000500 { n } else { 0 }
pub fn square(n: Int) -> Int = small(n) * small(n)
pub fn square_wide(n: Int) -> Int = wide(n) * wide(n)
fn find(n: Int) -> Option[Int] = if n > 0 && n < 100 { Some(n) } else { None }
pub fn found(n: Int) -> Int = match find(n) {
  Some(k) => k * 93165374109644200
  None => -1
}
pub fn found_over(n: Int) -> Int = match find(n) {
  Some(k) => k * 93165374109644201
  None => -1
}
fn code(n: Int) -> Result[Int, Int] = if n >= 0 && n <= 9 { Ok(n) } else { Err(n) }
pub fn either(n: Int) -> Int = match code(n) {
  Ok(k) => k + 1
  Err(e) => e + 1
}
fn two(n: Int) -> Two = Two { a: n % 10, b: n }
pub fn first_of_two(n: Int) -> Int = match two(n) { Two { a, b } => a + 1 + b % 2 }
fn count(n: Int) -> Int = if n <= 0 { 0 } else { 1 + count(n - 1) }
pub fn counted(n: Int) -> Int = count(n % 50) * 2
fn bounded(n: Int) -> Int
  requires n >= 0 && n < 10
= n
pub fn required(n: Int) -> Int = bounded(n) + 9223372036854775798
pub fn kept_in_a_variable(n: Int) -> Int {
  var r = find(n)
  if n == 50 { r = Some(n * 1000000) }
  match r {
    Some(k) => k * 100000000000000
    None => -1
  }
}
pub fn in_a_loop(n: Int) -> Int {
  var acc = Some(9223372036854775800)
  var i = 0
  while i < n % 20 {
    acc = match acc {
      Some(k) => Some(k + 1)
      None => None
    }
    i = i + 1
  }
  match acc {
    Some(k) => k
    None => -1
  }
}
fn same[T](x: T) -> T = x
fn either_of[T](a: Option[T], b: Option[T]) -> Option[T] = match a {
  Some(_) => a
  None => b
}
pub fn generic(n: Int) -> Int = match either_of(find(n), Some(same(n))) {
  Some(k) => k + 1
  None => 0
}
fn never(n: Int) -> Int {
  assert(n != n)
  n
}
pub fn after_never(n: Int) -> Int = never(n) + n
";
    let (on, off) = (build(src, true), build(src, false));
    let mut kept = checked(&on);
    kept.sort();
    // Kept: a product one over what fits (`quad_over`, `found_over`,
    // `square_wide`); `either`, whose `Err` holds any `Int`, and
    // `first_of_two`, whose other field does; `count`, which calls itself;
    // a variable given a larger value, or a new one each time round a loop;
    // what came through a parameter (`generic`); a function that fails
    // before it returns (`after_never`).
    let expected = [
        "after_never 81:46 +",
        "count 39:52 +",
        "counted 40:47 *",
        "either 34:14 +",
        "either 35:15 +",
        "first_of_two 38:71 +",
        "first_of_two 38:75 +",
        "found_over 29:16 *",
        "generic 74:16 +",
        "in_a_loop 58:25 +",
        "kept_in_a_variable 49:18 *",
        "quad_over 16:14 *",
        "square_wide 22:45 *",
    ];
    assert_eq!(kept, expected, "the checks kept");
    let (on, off) = (Runner::new(&on).unwrap(), Runner::new(&off).unwrap());
    let mut values: Vec<i64> = EDGES.to_vec();
    values.extend(-3..=120);
    values.extend([3037000499, 3037000500, 3037000501, 9223372036854775797]);
    for name in ["quad", "quad_over"] {
        for a in -1..=10 {
            for b in -1..=10 {
                let args = [a, b];
                assert_eq!(
                    outcome(&on, name, &args),
                    outcome(&off, name, &args),
                    "{name}{args:?}"
                );
            }
        }
    }
    for name in [
        "square",
        "square_wide",
        "found",
        "found_over",
        "either",
        "first_of_two",
        "counted",
        "required",
        "kept_in_a_variable",
        "in_a_loop",
        "generic",
        "after_never",
    ] {
        for a in &values {
            assert_eq!(
                outcome(&on, name, &[*a]),
                outcome(&off, name, &[*a]),
                "{name}({a})"
            );
        }
    }
}

#[test]
fn a_loop_counter_that_adds_one_cannot_reach_the_end() {
    // A run takes fewer than 2^62 steps (SPEC §4), so a local a loop only
    // adds 1 to, coming in below 2^62, stays below `MAX`. One that adds
    // more, is given something else in the loop, or comes in unknown keeps
    // its check.
    let src = "\
pub fn steps(n: Int) -> Int {
  var x = n
  var count = 0
  while x > 1 {
    if x % 2 == 0 { x = x / 2 } else { x = 3 * (x % 1000) + 1 }
    count = count + 1
  }
  count
}
pub fn written_out(n: Int) -> Int {
  var count = 0
  var x = n
  while x > 0 {
    x = x / 3
    count = 1 + count
  }
  count
}
pub fn nested(n: Int) -> Int {
  var count = 0
  var i = n
  while i > 0 {
    var j = i
    while j > 0 {
      j = j / 2
      count = count + 1
    }
    i = i / 2
  }
  count
}
pub fn by_two(n: Int) -> Int {
  var count = 0
  var x = n
  while x > 0 {
    x = x / 2
    count = count + 2
  }
  count
}
pub fn reset(n: Int) -> Int {
  var count = 0
  var x = n
  while x > 0 {
    x = x / 2
    count = count + 1
    if x == 5 { count = count * 3 }
  }
  count
}
pub fn from_a_parameter(n: Int) -> Int {
  var count = n
  var x = 3
  while x > 0 {
    x = x - 1
    count = count + 1
  }
  count
}
";
    let (on, off) = (build(src, true), build(src, false));
    let mut kept = checked(&on);
    kept.sort();
    kept.retain(|s| !s.contains(" / ") && !s.contains(" % "));
    let expected = [
        "by_two 37:19 +",
        "from_a_parameter 56:19 +",
        "reset 46:19 +",
        "reset 47:31 *",
    ];
    assert_eq!(kept, expected, "the checks kept");
    let (on, off) = (Runner::new(&on).unwrap(), Runner::new(&off).unwrap());
    let mut values: Vec<i64> = EDGES.to_vec();
    values.extend(-3..=40);
    for name in [
        "steps",
        "written_out",
        "nested",
        "by_two",
        "reset",
        "from_a_parameter",
    ] {
        for a in &values {
            assert_eq!(
                outcome(&on, name, &[*a]),
                outcome(&off, name, &[*a]),
                "{name}({a})"
            );
        }
    }
}

/// A condition on `a`, `b` and literals, for a small function's `if`.
fn condition(rng: &mut Rng, depth: usize) -> String {
    if depth > 0 && rng.below(3) == 0 {
        let (l, r) = (condition(rng, depth - 1), condition(rng, depth - 1));
        return match rng.below(3) {
            0 => format!("({l} && {r})"),
            1 => format!("({l} || {r})"),
            _ => format!("!({l})"),
        };
    }
    let l = ["a", "b"][rng.below(2)];
    let op = ["<", "<=", ">", ">=", "==", "!="][rng.below(6)];
    let r = match rng.below(4) {
        0 => "b".to_string(),
        1 => literal(EDGES[rng.below(EDGES.len())]),
        _ => literal(rng.below(14) as i64 - 2),
    };
    format!("{l} {op} {r}")
}

/// What a small function returns: its arguments in a variant, through
/// another `if` or after a loop now and then.
fn verdict(rng: &mut Rng, depth: usize) -> String {
    match rng.below(if depth > 0 { 5 } else { 3 }) {
        0 => "Ok(a)".to_string(),
        1 => "Err(b)".to_string(),
        2 => format!("Ok({})", rng.below(50)),
        _ => format!(
            "if {} {{ {} }} else {{ {} }}",
            condition(rng, 1),
            verdict(rng, depth - 1),
            verdict(rng, depth - 1)
        ),
    }
}

/// A program whose small functions are called with arguments that decide their
/// `if`s and with others: by themselves, through another and in a loop.
fn calls_of_small_functions(rng: &mut Rng) -> String {
    let mut src = String::new();
    for f in ["f", "g"] {
        src += &format!(
            "fn {f}(a: Int, b: Int) -> Result[Int, Int] = if {} {{ {} }} else {{ {} }}\n",
            condition(rng, 2),
            verdict(rng, 2),
            verdict(rng, 1)
        );
    }
    src += &format!(
        "fn n(a: Int, b: Int) -> Int = if {} {{ a }} else if {} {{ b }} else {{ 5 }}\n",
        condition(rng, 2),
        condition(rng, 1)
    );
    src += "fn h(a: Int, b: Int) -> Result[Int, Int] {
  let x = f(a, b)?
  let y = g(b, 3)?
  Ok(x.wrapping_mul(31).wrapping_add(y))
}
fn told(r: Result[Int, Int]) -> Int = match r {
  Ok(n) => n.wrapping_mul(2)
  Err(n) => n.wrapping_mul(2).wrapping_add(1)
}
";
    src += "pub fn main(x: Int, y: Int) -> Int {\n  var all = 7\n";
    let mut calls = Vec::new();
    for _ in 0..8 {
        let f = ["f", "g", "h", "n"][rng.below(4)];
        let mut arg = || match rng.below(6) {
            0 => "x".to_string(),
            1 => "y".to_string(),
            2 => format!("x % {}", 1 + rng.below(12)),
            3 => format!("y.bit_and({})", rng.below(16)),
            _ => literal(rng.below(14) as i64 - 2),
        };
        let call = format!("{f}({}, {})", arg(), arg());
        calls.push(if f == "n" {
            format!("f({call}, x)")
        } else {
            call
        });
    }
    for c in &calls {
        src += &format!(
            "  match {c} {{\n    Ok(n) => all = all.wrapping_mul(33).wrapping_add(n)\n    \
             Err(n) => all = all.wrapping_mul(37).wrapping_sub(n)\n  }}\n"
        );
    }
    src += "  for i in 0..12 {\n    all = all.wrapping_mul(41).wrapping_add(told(h(i, x)))\n    \
            match f(i, i) {\n      Ok(n) => all = all.wrapping_add(n)\n      \
            Err(n) => all = all.wrapping_mul(3).wrapping_sub(n)\n    }\n  }\n  all\n}\n";
    src
}

/// A small function that returns a `Result` is expanded where it is called,
/// and an `if` in it that this call's arguments decide has one arm left. The
/// same function is called with arguments that decide it and with others, by
/// itself, through another small function and in a loop: the arm taken out for
/// one call must still be there for the next.
#[test]
fn arms_left_out_for_one_call_are_there_for_another() {
    let mut rng = Rng(0x5eed_1329);
    for round in 0..120 {
        let src = calls_of_small_functions(&mut rng);
        let (with, without) = (
            Runner::new(&build(&src, true)).unwrap(),
            Runner::new(&build(&src, false)).unwrap(),
        );
        for x in EDGES {
            for y in [i64::MIN, -1, 0, 3, 9, 10, i64::MAX] {
                assert_eq!(
                    outcome(&with, "main", &[x, y]),
                    outcome(&without, "main", &[x, y]),
                    "round {round}, main({x}, {y}) of\n{src}"
                );
            }
        }
    }
}

/// The same functions with opposite literals, with a variable changed between
/// two calls, one inside the other and in a loop.
const COPIES: &str = r#"
fn small(n: Int) -> Result[Int, Int] = if n < 10 { Ok(n) } else { Err(n) }
fn sign(n: Int) -> Int = if n < 0 { -1 } else if n == 0 { 0 } else { 1 }
fn sum(a: Int, b: Int) -> Result[Int, Int] {
  var t = a
  let x = small(t)?
  t = t + b
  let y = small(t)?
  Ok(x * 100 + y)
}
fn signs(a: Int, b: Int) -> Int {
  var t = a
  let x = sign(t)
  t = t + b
  x * 10 + sign(t)
}
fn told(r: Result[Int, Int]) -> Int = match r {
  Ok(n) => n
  Err(n) => 0 - n
}
pub fn low() -> Int = told(small(3))
pub fn high() -> Int = told(small(30))
pub fn both(n: Int) -> Int = told(small(3)) * 10000 + told(small(30)) * 100 + told(small(n))
pub fn stays() -> Int = told(sum(3, 4))
pub fn crosses() -> Int = told(sum(3, 40))
pub fn starts_past() -> Int = told(sum(30, 4))
pub fn turns() -> Int = signs(-5, 9)
pub fn back() -> Int = signs(5, -9)
pub fn to_zero() -> Int = signs(5, -5)
pub fn rounds() -> Int {
  var all = 0
  for i in 8..12 {
    all = all * 100 + told(small(i)) + sign(i - 10)
  }
  all
}
"#;

/// What its functions give.
const COPIES_GIVE: [(&str, &[i64], i64); 11] = [
    ("low", &[], 3),
    ("high", &[], -30),
    ("both", &[9], 30000 - 3000 + 9),
    ("both", &[10], 30000 - 3000 - 10),
    ("stays", &[], 307),
    ("crosses", &[], -43),
    ("starts_past", &[], -30),
    ("turns", &[], -9),
    ("back", &[], 9),
    ("to_zero", &[], 10),
    // 8 - 1, 9 - 1, -10 + 0, -11 + 1
    ("rounds", &[], ((7 * 100 + 8) * 100 - 10) * 100 - 10),
];

/// What is found for one copy of a body stays in it: the same functions are
/// expanded with opposite literals, with a variable that another statement
/// changes between two calls, one inside the other, and in a loop whose later
/// rounds go the other way. `small` returns a `Result`, `sign` a number; they
/// are expanded by different code.
#[test]
fn one_copy_of_a_body_does_not_take_the_ranges_of_another() {
    for ranges in [true, false] {
        let runner = Runner::new(&build(COPIES, ranges)).unwrap();
        for (name, args, want) in COPIES_GIVE {
            assert_eq!(
                outcome(&runner, name, args),
                Ok(Some(want)),
                "{name}({args:?}), ranges: {ranges}"
            );
        }
    }
}

const SCALED: &str = "fn scaled(n: Int, by: Int) -> Result[Int, Int] =
  if n < 10 { Ok(n) } else { Err(n * by) }
fn told(r: Result[Int, Int]) -> Int = match r {
  Ok(n) => n
  Err(n) => n
}
pub fn small(by: Int) -> Int = told(scaled(3, by))
pub fn large(by: Int) -> Int = told(scaled(30, by))
";

/// An arm left out of one copy still fails where another call takes it, at its
/// own place.
#[test]
fn a_check_in_an_arm_left_out_fails_for_the_call_that_takes_it() {
    let runner = Runner::new(&build(SCALED, true)).unwrap();
    assert_eq!(outcome(&runner, "small", &[i64::MAX]), Ok(Some(3)));
    assert_eq!(outcome(&runner, "large", &[2]), Ok(Some(60)));
    let failed = outcome(&runner, "large", &[i64::MAX]).unwrap_err();
    assert!(
        failed.contains("overflow in `*` at 2:36 in 'scaled'"),
        "{failed}"
    );
    let without = Runner::new(&build(SCALED, false)).unwrap();
    assert_eq!(outcome(&without, "large", &[i64::MAX]).unwrap_err(), failed);
}

/// How many `if`s the exported `main` has.
fn branches(wasm: &[u8]) -> usize {
    use wasmparser::{ExternalKind, Operator, Payload, TypeRef};
    let (mut imported, mut main, mut counts) = (0, None, Vec::new());
    for part in wasmparser::Parser::new(0).parse_all(wasm) {
        match part.unwrap() {
            Payload::ImportSection(r) => {
                let functions = r
                    .into_imports()
                    .filter(|i| matches!(i.as_ref().unwrap().ty, TypeRef::Func(_)));
                imported = functions.count();
            }
            Payload::ExportSection(r) => {
                let found = r
                    .into_iter()
                    .map(|e| e.unwrap())
                    .find(|e| e.name == "main" && e.kind == ExternalKind::Func);
                main = found.map(|e| e.index as usize);
            }
            Payload::CodeSectionEntry(body) => counts.push(
                body.get_operators_reader()
                    .unwrap()
                    .into_iter()
                    .filter(|op| matches!(op, Ok(Operator::If { .. })))
                    .count(),
            ),
            _ => {}
        }
    }
    counts[main.expect("an exported `main`") - imported]
}

fn digits(a: &str, b: &str) -> String {
    format!(
        "fn digit(d: Int) -> Result[Int, Int] = if d >= 0 && d <= 9 {{ Ok(d) }} else {{ Err(d) }}
fn both(a: Int, b: Int) -> Result[Int, Int] {{
  let x = digit(a)?
  let y = digit(b)?
  Ok(x * 10 + y)
}}
pub fn main(n: Int) -> Int = match both({a}, {b}) {{
  Ok(n) => n
  Err(n) => n
}}
"
    )
}

/// `digit(i % 10)` asks nothing where it is expanded, though another call
/// gives `digit` anything.
#[test]
fn a_check_the_caller_made_sure_of_is_left_out() {
    let count = |a: &str, b: &str| branches(&build(&digits(a, b), true));
    let none = count("n", "n");
    let one = count("n.bit_and(7)", "n");
    let two = count("n.bit_and(7)", "n.bit_and(1)");
    assert!(none > one && one > two, "{none}, {one}, {two}");
}

/// The modules that the compiler in Ayu makes of `sources`, in one run of it.
fn by_selfhost(sources: &[String]) -> Vec<Vec<u8>> {
    let dir = std::env::temp_dir().join(format!("ayu-selfhost-ranges-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"));
    command
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["run", "selfhost/codegen", "--"]);
    for (i, src) in sources.iter().enumerate() {
        let path = dir.join(format!("case{i}.ayu"));
        std::fs::write(&path, src).unwrap();
        command.arg(path);
    }
    let output = command.output().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    let modules: Vec<Vec<u8>> = text
        .lines()
        .zip(sources)
        .map(|(line, src)| {
            assert!(!line.starts_with("error"), "{line}\n{src}");
            let numbers = line.split_whitespace();
            numbers.map(|n| n.parse().unwrap()).collect()
        })
        .collect();
    assert_eq!(modules.len(), sources.len());
    modules
}

/// The compiler in Ayu leaves the same arms and checks out of each copy, and
/// its programs give and fail as the Rust compiler's do.
#[test]
fn the_compiler_in_ayu_does_the_same_for_each_copy() {
    let mut rng = Rng(0x5eed_1336);
    let random: Vec<String> = (0..60)
        .map(|_| calls_of_small_functions(&mut rng))
        .collect();
    let mut sources = random.clone();
    sources.push(COPIES.to_string());
    sources.push(SCALED.to_string());
    sources.extend(
        [
            ("n", "n"),
            ("n.bit_and(7)", "n"),
            ("n.bit_and(7)", "n.bit_and(1)"),
        ]
        .map(|(a, b)| digits(a, b)),
    );
    let modules = by_selfhost(&sources);
    for (src, module) in random.iter().zip(&modules) {
        let ours = Runner::new(module).unwrap();
        let rust = Runner::new(&build(src, false)).unwrap();
        for x in EDGES {
            for y in [i64::MIN, -1, 0, 3, 9, 10, i64::MAX] {
                assert_eq!(
                    outcome(&ours, "main", &[x, y]),
                    outcome(&rust, "main", &[x, y]),
                    "main({x}, {y}) of\n{src}"
                );
            }
        }
    }
    let [copies, scaled, none, one, two] = &modules[random.len()..] else {
        panic!("five more modules");
    };
    let runner = Runner::new(copies).unwrap();
    for (name, args, want) in COPIES_GIVE {
        assert_eq!(outcome(&runner, name, args), Ok(Some(want)), "{name}");
    }
    let (ours, rust) = (
        Runner::new(scaled).unwrap(),
        Runner::new(&build(SCALED, true)).unwrap(),
    );
    for (name, by) in [("small", i64::MAX), ("large", 2), ("large", i64::MAX)] {
        assert_eq!(outcome(&ours, name, &[by]), outcome(&rust, name, &[by]));
    }
    let (none, one, two) = (branches(none), branches(one), branches(two));
    assert!(none > one && one > two, "{none}, {one}, {two}");
}
