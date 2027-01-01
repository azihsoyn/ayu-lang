// Contracts, holes, capabilities, and linear, secret and opaque values.
mod common;
use common::*;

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

#[test]
fn example_contracts() {
    assert_eq!(printed(&example("contracts")), vec![7, 0, 10, 3628800]);
}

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
  n = n + Duration.ms(500).as_ms() + Duration.ms(-3).as_ms() + Duration.ms(0).as_ms()
  n
}
"#;
    // reverse 3, get 3 + 2 - 3, map 3, append 5, filter 2, zip 2, enumerate 3,
    // split 4 + 1 + 1, chars 3; arrays: to_array and get 2 + 6 - 1 - 1, set,
    // push and pop 2 + 3 + 1 + 0, filled 3 + 0, map and to_list 2 + 2 + 0;
    // bytes: get 98 - 1, filled 2 + 0, subbytes 1 + 0, concat 4, to_list 2;
    // checked arithmetic: 1 + 1 + 3 that fit; durations: 500 - 3 + 0
    assert_eq!(call(src, "main", &[]), Some(29 + 19 + 106 + 5 + 497));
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

/// Declared in a package, it is the same import: the package is no part of
/// the name.
#[test]
fn an_extern_function_of_a_package_has_the_name_it_is_written_with() {
    let dir = std::env::temp_dir().join(format!("ayu-extern-pkg-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("ui")).unwrap();
    std::fs::write(
        dir.join("ui/ui.ayu"),
        "extern \"ui\" fn arg(i: Int) -> Int\npub fn first() -> Int with Ffi = arg(0)\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("main.ayu"),
        "import \"ui\"\n\npub fn main() with Stdio, Ffi {\n  print(ui.first())\n}\n",
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("caps")
        .arg(&dir)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let said = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("ui.arg  (Ffi"), "{said}");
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
    // The value inside is the prelude's: no field reads it and no literal
    // makes one, so `expose()` is the only way out (and a review finds it).
    for (src, ty) in [
        (
            "pub fn main() with Stdio {\n  print(Secret.new(\"k\").hidden)\n}\n",
            "Secret[String]",
        ),
        (
            "pub fn main() with Stdio {\n  print(PII.new(\"k\").hidden)\n}\n",
            "PII[String]",
        ),
    ] {
        let e = compile_err(src);
        assert!(
            e.contains(&format!("'{ty}' is opaque, so its fields are hidden")),
            "{e}"
        );
    }
    let e = compile_err("pub fn main() {\n  let s = Secret { hidden: 1 }\n}\n");
    assert!(e.contains("opaque"), "{e}");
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

/// `PIIFree`: a type that holds a `PII` or a `Secret` anywhere does not have it,
/// and the error says where.
#[test]
fn a_type_that_holds_personal_data_is_not_pii_free() {
    let types = "struct Customer { id: Int, email: PII[String] }\n\
         struct Order { at: Int, by: Array[Option[Customer]] }\n\
         enum Event { Opened(Int), Signed(who: Customer), Key(Secret[String]) }\n\
         struct Plain { id: Int, names: Array[String], next: Option[Plain] }\n\
         struct Tree[T] { value: T, below: Array[Tree[T]] }\n\
         struct Grows[T] { value: T, more: Option[Grows[Array[T]]] }\n\
         struct Late { next: Option[Late], email: PII[String] }\n\
         fn leave[T: PIIFree](x: T) {}\n";
    for (param, at) in [
        ("PII[String]", "which holds a PII;"),
        ("Secret[Int]", "which holds a Secret;"),
        ("Array[PII[String]]", "which holds a PII;"),
        ("(Int, PII[String])", "which holds a PII;"),
        ("Map[String, Customer]", "holds a PII at Customer.email"),
        ("Customer", "holds a PII at Customer.email"),
        ("Order", "holds a PII at Order.by.email"),
        ("Event", "holds a PII at Event.Signed.who.email"),
        ("Tree[Customer]", "holds a PII at Customer.email"),
        ("Grows[Customer]", "holds a PII at Customer.email"),
        ("Late", "holds a PII at Late.email"),
    ] {
        let e = compile_err(&format!("{types}fn f(x: {param}) {{ leave(x) }}\n"));
        assert!(e.contains(at), "{param}: {e}");
    }
    let params = "a: Plain, b: Tree[Plain], c: Grows[Int], d: Map[String, (Int, Plain)], e: ()";
    ayu::compile(&format!(
        "{types}fn f({params}) {{\n  leave(a)\n  leave(b)\n  leave(c)\n  leave(d)\n  leave(e)\n}}\npub fn main() {{}}\n"
    ))
    .expect("these hold none");
}

/// A generic function passes the bound on, so personal data does not get
/// through one, nor through a type parameter inside another type.
#[test]
fn pii_free_is_asked_of_a_generic_functions_callers() {
    let leave = "fn leave[T: PIIFree](x: T) {}\n";
    for body in ["leave(x)", "leave([x])", "leave(Some((1, x)))"] {
        let e = compile_err(&format!("{leave}fn through[A](x: A) {{ {body} }}\n"));
        assert!(
            e.contains("may hold a PII or a Secret") && e.contains("`[A: PIIFree]`"),
            "{body}: {e}"
        );
    }
    let through = format!("{leave}fn through[A: PIIFree](x: A) {{ leave([x]) }}\n");
    ayu::compile(&format!("{through}pub fn main() {{ through(1) }}\n")).expect("an Int is fine");
    let e = compile_err(&format!(
        "{through}pub fn main() {{ through(PII.new(\"a\")) }}\n"
    ));
    assert!(e.contains("'through' does not take"), "{e}");
}

/// A program cannot say that a type holds none, nor put a trait of its own in
/// the place of the prelude's, which std/html's bound would then mean. A
/// `PII` of its own is not the prelude's.
#[test]
fn pii_free_is_the_compilers_to_say() {
    let e = compile_err("struct C { email: PII[String] }\nimpl PIIFree for C {}\n");
    assert!(e.contains("PIIFree is not implemented by hand"), "{e}");
    ayu::compile(
        "struct PII { level: Int }\nfn leave[T: PIIFree](x: T) {}\npub fn main() { leave(PII { level: 1 }) }\n",
    )
    .expect("a PII of the program's own");
    for own in [
        "trait PIIFree {}\nimpl PIIFree for Int {}\n",
        "struct PIIFree { x: Int }\n",
        "fn f() {}\nenum PIIFree { A }\n",
    ] {
        let e = compile_err(&format!("{own}pub fn main() {{}}\n"));
        assert!(e.contains("'PIIFree' is the prelude's trait"), "{own}: {e}");
    }
}

/// What a page hands its JavaScript (`browser.to_js`), which may send it on to
/// an analytics service: a customer with an email does not get there unless
/// the program takes the email out.
#[test]
fn a_page_does_not_hand_personal_data_to_its_javascript() {
    let program = |out: &str| {
        format!(
            "import \"std/browser\"\nimport \"std/html\"\nimport \"std/json\"\n\
             struct Customer derives Json {{ id: Int, email: PII[String] }}\n\
             fn track(c: Customer) with Dom {{ browser.to_js({out}) }}\n\
             pub fn main() -> browser.App[Int] with Dom = browser.page_app(0, fn(n) {{ <p>${{n}}</p> }}, fn(n, _) {{ track(Customer {{ id: 1, email: PII.new(\"a\") }})\n n }})\n"
        )
    };
    for (out, at) in [
        ("c", "holds a PII at Customer.email"),
        ("[c]", "holds a PII at Customer.email"),
        ("c.email", "holds a PII"),
    ] {
        let e = compile_err(&program(out));
        assert!(
            e.contains("to_js' does not take") && e.contains(at),
            "{out}: {e}"
        );
    }
    ayu::compile(&program("c.id")).expect("an id");
    ayu::compile(&program("c.email.expose()")).expect("what the program takes out");
}

/// What a page asks its server: a URL is kept in the logs of every server it
/// passes, so a search by email does not go in one. The error is at the
/// program's call, not in std/http.
#[test]
fn a_page_does_not_put_personal_data_into_a_url() {
    let program = |method: &str, req: &str, value: &str| {
        // The path has what is read from it.
        let path = if req.contains("http.Path[Find]") {
            "/customers/:email"
        } else if req.contains("http.Path[At]") {
            "/customers/:id"
        } else {
            "/customers"
        };
        format!(
            "import \"std/browser\"\nimport \"std/html\"\nimport \"std/http\"\nimport \"std/json\"\n\
             struct Find derives Json {{ email: PII[String] }}\n\
             struct At derives Json {{ id: Int }}\n\
             fn find() -> http.Endpoint[{req}, Array[Int]] = http.{method}(\"{path}\")\n\
             fn search(n: Int, e: PII[String]) -> Int with Dom {{\n  browser.fetch(find(), {value}, fn(n: Int, r: Result[Array[Int], http.Error]) {{ if r.is_ok() {{ n + 1 }} else {{ n }} }})\n  n\n}}\n\
             pub fn main() -> browser.App[Int] with Dom = browser.page_app(0, fn(n) {{ <p>${{n}}</p> }}, fn(n, _) {{ search(n, PII.new(\"a\")) }})\n"
        )
    };
    for (req, value) in [
        ("http.Query[Find]", "http.Query(Find { email: e })"),
        ("http.Path[Find]", "http.Path(Find { email: e })"),
        (
            "(http.Path[At], http.Query[Find])",
            "(http.Path(At { id: 1 }), http.Query(Find { email: e }))",
        ),
    ] {
        let src = program("get", req, value);
        let e = ayu::compile(&src).expect_err(req);
        assert_eq!((e.span.file, e.span.line), (0, 9), "{req}: {}", e.message);
        assert!(
            e.message
                .contains("holds a PII at Find.email: it is written into the URL")
                && e.message.contains("http.Body"),
            "{req}: {}",
            e.message
        );
    }
    for (method, req, value) in [
        ("post", "http.Body[Find]", "http.Body(Find { email: e })"),
        (
            "put",
            "(http.Path[At], http.Body[Find])",
            "(http.Path(At { id: 1 }), http.Body(Find { email: e }))",
        ),
        ("get", "http.Query[At]", "http.Query(At { id: 1 })"),
    ] {
        ayu::compile(&program(method, req, value)).expect(req);
    }
}

/// The same for an endpoint's own `call`, an event stream's address, and a
/// generic function, which passes the bound on.
#[test]
fn no_way_to_an_endpoints_url_takes_personal_data() {
    let head = "import \"std/http\"\nimport \"std/json\"\n\
         struct Find derives Json { email: PII[String] }\n\
         fn find() -> http.Endpoint[http.Query[Find], Int] = http.get(\"/customers\")\n\
         fn heard() -> http.Events[http.Query[Find], Int] = http.events(\"/changes\")\n";
    for body in [
        "fn f(q: Find) -> http.Call = find().call(http.Query(q))\n",
        "fn f(q: Find) -> String = heard().url(http.Query(q))\n",
    ] {
        let e = ayu::compile(&format!("{head}{body}")).expect_err(body);
        assert_eq!(e.span.line, 6, "{body}: {}", e.message);
        assert!(e.message.contains("written into the URL"), "{}", e.message);
    }
    let e = compile_err(&format!(
        "{head}fn f[T: json.ToJson](to: http.Endpoint[http.Query[T], Int], q: T) -> http.Call = to.call(http.Query(q))\n"
    ));
    assert!(e.contains("`[T: PIIFree]`"), "{e}");
}

/// `log_info(json.write(customer))`: the text of a type that holds a `PII` has
/// its real value in it, so each writer asks for `json.exposed`.
#[test]
fn personal_data_is_not_written_as_text_unless_it_is_exposed() {
    let program = |call: &str| {
        format!(
            "import \"std/auth\"\nimport \"std/rsa\"\nimport \"std/csv\"\nimport \"std/json\"\nimport \"std/toml\"\nimport \"std/yaml\"\n\
             struct Customer derives Json {{ id: Int, email: PII[String] }}\n\
             fn f(x: Customer, key: rsa.PrivateKey) {{ let _ = {call} }}\npub fn main() {{}}\n"
        )
    };
    for (call, exposed) in [
        ("json.write(x)", "json.write(json.exposed(x))"),
        (
            "json.write([Some(x)])",
            "json.write(json.exposed([Some(x)]))",
        ),
        ("json.write_bytes(x)", "json.write_bytes(json.exposed(x))"),
        ("json.pretty(x)", "json.pretty(json.exposed(x))"),
        ("json.value(x)", "json.value(json.exposed(x))"),
        ("yaml.write(x)", "yaml.write(json.exposed(x))"),
        ("toml.write(x)", "toml.write(json.exposed(x))"),
        (
            "csv.write([x], bom: false)",
            "csv.write([x].map(json.exposed), bom: false)",
        ),
        (
            "auth.sign(x, key, None)",
            "auth.sign(json.exposed(x), key, None)",
        ),
    ] {
        let e = ayu::compile(&program(call)).expect_err(call);
        assert!(
            e.span.file == 0
                && e.message.contains("holds a PII at Customer.email")
                && e.message.contains("json.exposed"),
            "{call}: {}",
            e.message
        );
        ayu::compile(&program(exposed)).expect(exposed);
    }
}

/// What `src` prints, a line each.
fn lines(src: &str) -> String {
    let out = printed(src);
    out.iter().map(|v| format!("{v}\n")).collect()
}

/// What is exposed writes as the value does, is not shown, and a response,
/// a request's body and the JSON of a field need nothing.
#[test]
fn exposed_personal_data_writes_as_the_value_and_a_response_needs_none() {
    let head = "import \"std/http\"\nimport \"std/json\"\n\
         struct Customer derives Json { id: Int, email: PII[String] }\n\
         enum Found derives Json { Nobody, One(Customer), Two(a: Customer, b: PII[String]) }\n";
    assert_eq!(
        lines(&format!(
            "{head}pub fn main() with Stdio {{\n\
             \x20 let c = Customer {{ id: 1, email: PII.new(\"a@b\") }}\n\
             \x20 print(json.write(json.exposed(c)))\n\
             \x20 print(json.write(json.exposed([One(c), Nobody])))\n\
             \x20 print(json.write(json.value(json.exposed(Two(a: c, b: PII.new(\"d\"))))))\n\
             \x20 print(http.json(200, c).body.decode_utf8().unwrap_or(\"\"))\n}}\n"
        )),
        "{\"id\":1,\"email\":\"a@b\"}\n\
         [{\"type\":\"One\",\"value\":{\"id\":1,\"email\":\"a@b\"}},{\"type\":\"Nobody\"}]\n\
         {\"type\":\"Two\",\"value\":{\"a\":{\"id\":1,\"email\":\"a@b\"},\"b\":\"d\"}}\n\
         {\"id\":1,\"email\":\"a@b\"}\n"
    );
    compile_err(&format!(
        "{head}pub fn main() with Stdio {{ print(\"${{json.exposed(PII.new(\"a\"))}}\") }}\n"
    ));
    // A type of the program's own by that name is nothing special.
    let e = compile_err(
        "import \"std/json\"\nstruct Exposed[T] derives Json { value: T }\npub fn main() { let _ = json.write(Exposed { value: PII.new(\"a\") }) }\n",
    );
    assert!(e.contains("holds a PII"), "{e}");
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
            "unknown capability 'Tenants'; expected one of: Stdio, Fs, Net, Clock, Random, Env, Spawn, Ffi, Dom, Db, Log, Process, Signal, Test, or one declared with `capability Tenants`",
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
        "pub opaque struct Admin derives With { id: Int }\npub struct User derives With { name: String, private hash: Int }\nstruct Kept derives With { n: Int }\npub fn kept() -> Kept = Kept { n: 1 }\npub opaque enum Role { Owner, Member }\n\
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
            "pub fn main() -> Int {\n  var u = auth.user(\"x\")\n  u.name = \"y\"\n  u.name.len()\n}",
            "a field of 'auth.User' cannot be assigned outside its package \"auth\": its field 'hash' is private",
        ),
        (
            "fn f(a: auth.Admin) {\n  var b = a\n  b.id = 1\n}",
            "a field of 'auth.Admin' cannot be assigned outside its package \"auth\": it is opaque",
        ),
        (
            "pub fn main() -> Int = auth.user(\"x\").with(name: \"y\").name.len()",
            "'auth.User' cannot be changed by `with(name: ...)` outside the package \"auth\": its field 'hash' is private; use a function of the package that gives a changed one",
        ),
        (
            "fn f(a: auth.Admin) -> auth.Admin = a.with(id: 1)",
            "'auth.Admin' cannot be changed by `with(id: ...)` outside the package \"auth\": it is opaque",
        ),
        (
            "pub fn main() -> Int = auth.kept().with(n: 2).n",
            "'auth.Kept' cannot be changed by `with(n: ...)` outside the package \"auth\": it is not `pub`",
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
