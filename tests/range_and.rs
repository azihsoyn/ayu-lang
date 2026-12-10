//! `lo <= x && x <= hi`, for an `Int` variable and constants, is one
//! unsigned comparison (`int_range` in `src/codegen.rs`): `x - lo` wraps
//! below `lo` to past `hi - lo`. For every way of writing the two bounds, at
//! the ends of an `Int` and around each bound, it gives what the two
//! comparisons give.
mod common;
use ayu::runtime::{RunOptions, Runner};
use common::{wasm, wasm_no_trace};
use wasmparser::{Operator, Parser, Payload};

const MIN: i64 = i64::MIN;
const MAX: i64 = i64::MAX;

/// A condition as Ayu writes it, and the same test in Rust.
type Case = (String, Box<dyn Fn(i64) -> bool>);

/// Each condition.
fn cases() -> Vec<Case> {
    let lit = |n: i64| {
        if n == MIN {
            "(-9223372036854775807 - 1)".to_string()
        } else if n < 0 {
            format!("-{}", -n)
        } else {
            n.to_string()
        }
    };
    let mut out: Vec<Case> = Vec::new();
    for (lo, hi) in [
        (0, 9),
        (1, 1),
        (-5, 5),
        (-7, -3),
        (MIN, -1),
        (0, MAX),
        (MIN, MAX),
        (MAX - 2, MAX),
        (MIN, MIN + 2),
        (5, 4),
        (MAX, MAX),
        (MIN, MIN),
        // The other way round: empty ranges, for the conditions that mean
        // one; real ones for those that write a bound each way.
        (9, 0),
        (3, -7),
    ] {
        let (l, h) = (lit(lo), lit(hi));
        out.push((
            format!("x >= {l} && x <= {h}"),
            Box::new(move |x| x >= lo && x <= hi),
        ));
        out.push((
            format!("x > {l} && x < {h}"),
            Box::new(move |x| x > lo && x < hi),
        ));
        out.push((
            format!("{l} <= x && {h} >= x"),
            Box::new(move |x| lo <= x && hi >= x),
        ));
        out.push((
            format!("x < {h} && {l} < x"),
            Box::new(move |x| x < hi && lo < x),
        ));
        out.push((
            format!("x <= {h} && x >= {l}"),
            Box::new(move |x| x <= hi && x >= lo),
        ));
        // A bound written the other way round on each side.
        out.push((
            format!("{h} > x && x >= {l}"),
            Box::new(move |x| hi > x && x >= lo),
        ));
        out.push((
            format!("x <= {h} && {l} < x"),
            Box::new(move |x| x <= hi && lo < x),
        ));
        // Two lower bounds, or two upper: left as they are.
        out.push((
            format!("{l} >= x && x <= {h}"),
            Box::new(move |x| lo >= x && x <= hi),
        ));
        out.push((
            format!("{l} <= x && x >= {h}"),
            Box::new(move |x| lo <= x && x >= hi),
        ));
        out.push((
            format!("{l} < x && x > {h}"),
            Box::new(move |x| lo < x && x > hi),
        ));
        out.push((
            format!("{h} > x && x < {l}"),
            Box::new(move |x| hi > x && x < lo),
        ));
        out.push((
            format!("x >= {l} && x > {h}"),
            Box::new(move |x| x >= lo && x > hi),
        ));
        out.push((
            format!("x < {l} && {h} > x"),
            Box::new(move |x| x < lo && hi > x),
        ));
    }
    out
}

fn program() -> String {
    let mut src = String::new();
    for (k, (cond, _)) in cases().iter().enumerate() {
        src += &format!("pub fn c{k}(x: Int) -> Int = if {cond} {{ 1 }} else {{ 0 }}\n");
    }
    // Another variable on one side: left as it is.
    src +=
        "pub fn two(x: Int) -> Int {\n  let y = x / 2\n  if x >= 0 && y <= 9 { 1 } else { 0 }\n}\n";
    src
}

#[test]
fn one_comparison_gives_what_two_give() {
    let src = program();
    let (traced, plain) = (wasm(&src), wasm_no_trace(&src));
    let runners = [Runner::new(&traced).unwrap(), Runner::new(&plain).unwrap()];
    let call = |name: &str, x: i64| -> Vec<Option<i64>> {
        runners
            .iter()
            .map(|r| r.call(name, &[x], RunOptions::default()).unwrap().0)
            .collect()
    };
    let mut xs = vec![
        MIN,
        MIN + 1,
        MIN + 2,
        MIN + 3,
        -8,
        -7,
        -6,
        -5,
        -4,
        -3,
        -2,
        -1,
    ];
    xs.extend([0, 1, 2, 4, 5, 6, 9, 10, 11, MAX - 3, MAX - 2, MAX - 1, MAX]);
    for (k, (cond, rust)) in cases().iter().enumerate() {
        for &x in &xs {
            let want = Some(i64::from(rust(x)));
            assert_eq!(call(&format!("c{k}"), x), [want, want], "{cond} at x = {x}");
        }
    }
    for x in [-1, 0, 19, 20, MIN, MAX] {
        let want = i64::from(x >= 0 && x / 2 <= 9);
        assert_eq!(call("two", x), [Some(want), Some(want)], "two({x})");
    }
}

#[test]
fn a_range_is_one_unsigned_comparison() {
    let count = |src: &str| {
        let wasm = wasm_no_trace(src);
        let (mut unsigned, mut branches) = (0, 0);
        for payload in Parser::new(0).parse_all(&wasm) {
            if let Payload::CodeSectionEntry(body) = payload.unwrap() {
                for op in body.get_operators_reader().unwrap() {
                    match op.unwrap() {
                        Operator::I64LeU => unsigned += 1,
                        Operator::If { .. } => branches += 1,
                        _ => {}
                    }
                }
            }
        }
        (unsigned, branches)
    };
    let digit = "pub fn digit(d: Int) -> Int = if d >= 0 && d <= 9 { d } else { 0 - 1 }\n";
    let one = "pub fn digit(d: Int) -> Int = if d <= 9 { d } else { 0 - 1 }\n";
    // The `if` the program writes, and none for the `&&`.
    let (unsigned, branches) = count(digit);
    assert_eq!((unsigned, branches), (count(one).0 + 1, count(one).1));
}
