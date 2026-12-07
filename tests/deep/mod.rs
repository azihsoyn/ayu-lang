//! Programs nested as deep as the parser allows, and one level deeper: each
//! way source can nest (`parser::MAX_NESTING`) or a chain can grow
//! (`parser::MAX_HEIGHT`). `tests/nesting.rs` runs them through every stage,
//! `tests/selfhost.rs` through both parsers.

/// A program nesting `n` deep, which prints a number.
pub type Make = fn(usize) -> String;

/// The name of each kind of nesting, its program, and the deepest `n` the
/// parser takes: at `n + 1` it is refused.
pub const CASES: &[(&str, Make, usize)] = &[
    (
        "parentheses",
        |n| body(&format!("{}x{}", "(".repeat(n), ")".repeat(n))),
        127,
    ),
    ("negations", |n| body(&format!("{}x", "- ".repeat(n))), 127),
    (
        "nots",
        |n| {
            body(&format!(
                "if {}(x == 1) {{ 1 }} else {{ 0 }}",
                "!".repeat(n)
            ))
        },
        125,
    ),
    (
        "right-nested operators",
        |n| body(&format!("{}x{}", "1 + (".repeat(n), ")".repeat(n))),
        127,
    ),
    (
        "an operator chain",
        |n| body(&format!("x{}", " + 1".repeat(n))),
        255,
    ),
    (
        "lists",
        |n| local(&format!("{}x{}", "[".repeat(n), "]".repeat(n))),
        127,
    ),
    (
        "an operator chain in a long list",
        |n| {
            body(&format!(
                "[{}, x{}].len()",
                vec!["x"; 1000].join(", "),
                " + 1".repeat(n)
            ))
        },
        253,
    ),
    (
        "types",
        |n| {
            format!(
                "fn g(y: {}Int{}) -> Int = 0\n\n{}",
                "Option[".repeat(n),
                "]".repeat(n),
                body("x")
            )
        },
        127,
    ),
    (
        "patterns",
        |n| {
            body(&format!(
                "match x {{ {}y{} => y }}",
                "(".repeat(n),
                ")".repeat(n)
            ))
        },
        126,
    ),
    (
        "blocks",
        |n| body(&format!("{}x{}", "{ ".repeat(n), " }".repeat(n))),
        127,
    ),
    (
        "an else-if chain",
        |n| {
            let arms: Vec<String> = (0..n).map(|i| format!("if x == {i} {{ {i} }}")).collect();
            body(&format!("{} else {{ 0 }}", arms.join(" else ")))
        },
        254,
    ),
    (
        "ifs",
        |n| {
            body(&format!(
                "{}x{}",
                "if x > 0 { ".repeat(n),
                " } else { 0 }".repeat(n)
            ))
        },
        127,
    ),
    (
        "matches",
        |n| {
            body(&format!(
                "{}x{}",
                "match x { _ => ".repeat(n),
                " }".repeat(n)
            ))
        },
        127,
    ),
    (
        "lambdas",
        |n| local(&format!("{}x{}", "fn(a: Int) { ".repeat(n), " }".repeat(n))),
        127,
    ),
    (
        "a method chain",
        |n| body(&format!("x{}", ".wrapping_neg()".repeat(n))),
        255,
    ),
    (
        "a pipe chain",
        |n| {
            format!(
                "fn id(n: Int) -> Int = n\n\n{}",
                body(&format!("x{}", " |> id".repeat(n)))
            )
        },
        255,
    ),
    (
        "destructuring lets",
        |n| {
            let lets: String = (0..n)
                .map(|i| format!("  let (a{i}, b{i}) = (x, x)\n"))
                .collect();
            format!("fn f(x: Int) -> Int {{\n{lets}  x\n}}\n\n{MAIN}")
        },
        127,
    ),
    (
        "interpolations",
        |n| {
            body(&format!(
                "\"{}a{}\".len()",
                "${\"".repeat(n),
                "\"}".repeat(n)
            ))
        },
        127,
    ),
    (
        "calls",
        |n| {
            format!(
                "fn id(n: Int) -> Int = n\n\n{}",
                body(&format!("{}x{}", "id(".repeat(n), ")".repeat(n)))
            )
        },
        127,
    ),
    (
        "struct literals",
        |n| {
            let value = format!(
                "{}B {{ v: None }}{}",
                "B { v: Some(".repeat(n),
                ") }".repeat(n)
            );
            format!("struct B {{ v: Option[B] }}\n\n{}", local(&value))
        },
        63,
    ),
    (
        "loops",
        |n| {
            body(&format!(
                "{{\n{}{}\n  x\n}}",
                "while false { ".repeat(n),
                "}".repeat(n)
            ))
        },
        126,
    ),
    (
        "lambdas around an operator chain",
        |n| {
            local(&format!(
                "{}x{}{}",
                "fn(a: Int) { ".repeat(n),
                " + 1".repeat(250),
                " }".repeat(n)
            ))
        },
        127,
    ),
    (
        "lambdas around a long list",
        |n| {
            local(&format!(
                "{}[{}]{}",
                "fn(a: Int) { ".repeat(n),
                vec!["x"; 250].join(", "),
                " }".repeat(n)
            ))
        },
        126,
    ),
    (
        "ifs around an else-if chain",
        |n| {
            let arms: Vec<String> = (0..250).map(|i| format!("if x == {i} {{ {i} }}")).collect();
            let chain = format!("{} else {{ 0 }}", arms.join(" else "));
            body(&format!(
                "{}{chain}{}",
                "if x > 0 { ".repeat(n),
                " } else { 0 }".repeat(n)
            ))
        },
        126,
    ),
    (
        "an operator chain over blocks",
        |n| {
            body(&format!(
                "x + {}x{}{}",
                "{ ".repeat(120),
                " }".repeat(120),
                " + 1".repeat(n)
            ))
        },
        134,
    ),
    (
        "parameters written as patterns",
        |n| {
            let params: Vec<String> = (0..n)
                .map(|i| format!("(a{i}, b{i}): (Int, Int)"))
                .collect();
            format!("fn g({}) -> Int = 0\n\n{}", params.join(", "), body("x"))
        },
        255,
    ),
];

const MAIN: &str = "pub fn main() with Stdio {\n  print(f(1))\n}\n";

/// `f(x)` is `e`.
fn body(e: &str) -> String {
    format!("fn f(x: Int) -> Int = {e}\n\n{MAIN}")
}

/// `f(x)` computes `e` and returns `x`.
fn local(e: &str) -> String {
    format!("fn f(x: Int) -> Int {{\n  let _ = {e}\n  x\n}}\n\n{MAIN}")
}
