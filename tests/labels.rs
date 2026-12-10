//! Labelled parameters (SPEC §6): the declaration says which parameters a
//! call names, and each argument has one way to be written.

use ayu::{compile, runtime::run};

fn printed(src: &str) -> Vec<String> {
    let wasm = compile(src).unwrap_or_else(|e| panic!("compile error: {e}"));
    run(&wasm, "main", &[], false)
        .unwrap()
        .1
        .output
        .iter()
        .map(|v| format!("{v:?}"))
        .collect()
}

fn compile_err(src: &str) -> String {
    compile(src)
        .expect_err("expected a compile error")
        .to_string()
}

const CLAMP: &str = "fn clamp(x: Int, *, low: Int, high: Int) -> Int
  requires low <= high
  = if x < low { low } else if x > high { high } else { x }
";

/// The error for `call` in a program that declares `clamp`.
fn call_err(call: &str) -> String {
    compile_err(&format!("{CLAMP}pub fn main() -> Int = {call}"))
}

#[test]
fn functions_methods_traits_and_tasks_take_labels() {
    let src = r#"
fn clamp(x: Int, *, low: Int, high: Int) -> Int
  requires low <= high
  = if x < low { low } else if x > high { high } else { x }

fn only(*, a: Int, b: Int) -> Int = a * 10 + b

struct Money { cents: Int }

impl Money {
  fn split(self, *, ways: Int, keep_rest: Bool) -> Int
    requires ways > 0
    = if keep_rest { self.cents / ways + self.cents % ways } else { self.cents / ways }
  fn of(*, cents: Int) -> Money = Money { cents: cents }
}

trait Scale {
  fn scaled(self, *, by: Int) -> Int
}

impl Scale for Money {
  fn scaled(self, *, by: Int) -> Int = self.cents * by
}

fn twice[T: Scale](x: T) -> Int = x.scaled(by: 2)

fn work(n: Int, *, times: Int) -> Int = n * times

pub fn main() with Stdio, Spawn {
  print(clamp(15, low: 0, high: 10))
  print(only(a: 4, b: 2))
  print(Money.of(cents: 100).split(ways: 3, keep_rest: true))
  print(twice(Money { cents: 7 }))
  print(5 |> clamp(low: 0, high: 3))
  let t = spawn work(2, times: 21)
  print(t.join().unwrap_or(0))
  // A function value is called by position: its type has no labels.
  let f = clamp
  print(f(-4, 0, 3))
  let g: fn(Int, Int, Int) -> Int = clamp
  print(g(9, 0, 3))
}
"#;
    assert_eq!(
        printed(src),
        [
            "Int(10)", "Int(42)", "Int(34)", "Int(14)", "Int(3)", "Int(42)", "Int(0)", "Int(3)"
        ]
    );
}

#[test]
fn a_call_that_leaves_out_a_label_says_which() {
    assert_eq!(
        call_err("clamp(1, 0, 3)"),
        "4:33: `low:` is required: `clamp` takes it by its label, as in `clamp(x, low: ..., high: ...)`"
    );
    assert_eq!(
        call_err("clamp(1, low: 0)"),
        "4:24: `high:` is required: `clamp` takes it by its label, as in `clamp(x, low: ..., high: ...)`"
    );
    assert_eq!(
        call_err("clamp(1, low: 0, 3)"),
        "4:41: `high:` is required: `clamp` takes it by its label, as in `clamp(x, low: ..., high: ...)`"
    );
}

#[test]
fn a_label_on_a_positional_parameter_order_and_unknown_labels() {
    assert_eq!(
        call_err("clamp(x: 1, low: 0, high: 3)"),
        "4:30: `x` is passed by position: write the argument without `x:`, as in `clamp(x, low: ..., high: ...)`"
    );
    assert_eq!(
        call_err("clamp(1, high: 3, low: 0)"),
        "4:33: `low:` comes before `high:`: labelled arguments are written in the order `clamp` declares them, as in `clamp(x, low: ..., high: ...)`"
    );
    assert_eq!(
        call_err("clamp(low: 0, high: 3)"),
        "4:30: `x` is missing before `low:`: the arguments passed by position come first, as in `clamp(x, low: ..., high: ...)`"
    );
    assert_eq!(
        call_err("clamp(1, lw: 0, high: 3)"),
        "4:33: 'clamp' has no parameter `lw`; did you mean `low:`?"
    );
    assert_eq!(
        call_err("clamp(1, low: 0, high: 3, wide: 4)"),
        "4:50: 'clamp' has no parameter `wide`; its labels are `low:`, `high:`"
    );
    assert_eq!(
        call_err("clamp(1, low: 0, low: 0, high: 3)"),
        "4:41: `low:` is given twice"
    );
    assert_eq!(
        call_err("clamp(1, low: 0, high: 3, 4)"),
        "4:24: 'clamp' takes 3 argument(s), but 4 were given"
    );
    assert_eq!(
        compile_err("fn f(a: Int, b: Int) -> Int = a\npub fn main() -> Int = f(1, c: 2)"),
        "2:29: 'f' has no parameter `c`; it takes its arguments by position: `f(a, b)`"
    );
}

#[test]
fn builtins_and_function_values_take_no_labels() {
    // A variant's fields take labels where it names them
    // (tests/named_variant_fields.rs); `Some`'s field has none.
    let e = compile_err(&format!("{CLAMP}pub fn main() = Some(x: 1)"));
    assert!(e.contains("field 1 of 'Some' has no name"), "{e}");
    for call in [
        "(fn(a: Int) { a })(a: 1)",
        "{ let f = clamp\n f(1, low: 0, high: 3) }",
    ] {
        let e = compile_err(&format!("{CLAMP}pub fn main() = {call}"));
        assert!(
            e.contains("labels an argument, but this call takes its arguments by position"),
            "{call}: {e}"
        );
    }
    let e = compile_err("pub fn main() with Stdio { print(x: 1) }");
    assert!(e.contains("`x:` labels an argument"), "{e}");
}

#[test]
fn declarations_put_the_star_before_labelled_parameters() {
    assert!(compile_err("fn f(a: Int, *) = a").contains("`*` goes before the labelled parameters"));
    assert!(
        compile_err("fn f(a: Int, *,) = a").contains("`*` goes before the labelled parameters")
    );
    assert!(compile_err("fn f(*, a: Int, *, b: Int) = a").contains("`*` is written once"));
    assert!(
        compile_err("fn f(*, (a, b): (Int, Int)) = a")
            .contains("a labelled parameter is a name, its label")
    );
    assert!(
        compile_err("pub fn main() = fn(*, a: Int) { a }")
            .contains("a lambda has no labelled parameters")
    );
}

#[test]
fn a_trait_method_and_its_impls_have_the_same_labels() {
    let e = compile_err(
        "trait Scale { fn scaled(self, *, by: Int) -> Int }
struct P { x: Int }
impl Scale for P { fn scaled(self, times: Int) -> Int = self.x * times }",
    );
    assert_eq!(
        e,
        "3:20: method 'scaled' does not match its declaration in trait 'Scale': its labelled parameters are the trait's (`by:`)"
    );
    let e = compile_err(
        "trait Scale { fn scaled(self, *, by: Int) -> Int }
struct P { x: Int }
impl Scale for P { fn scaled(self, *, times: Int) -> Int = self.x * times }",
    );
    assert!(
        e.ends_with("its labelled parameters are the trait's (`by:`)"),
        "{e}"
    );
}

#[test]
fn a_school_deadline_is_a_labelled_argument() {
    let school = |args: &str| {
        compile_err(&format!(
            "pub fn f() with Spawn, Clock {{ school({args}) {{ () }} }}"
        ))
    };
    assert_eq!(
        school("5"),
        "1:39: `deadline:` is required: `school` takes it by its label, as in `school(deadline: ...)`"
    );
    assert_eq!(
        school(""),
        "1:38: `deadline:` is required: `school` takes it by its label, as in `school(deadline: ...)`"
    );
    assert_eq!(
        school("deadline_ms: 5"),
        "1:39: 'school' has no parameter `deadline_ms`; did you mean `deadline:`?"
    );
    assert_eq!(
        school("budget: 5"),
        "1:39: 'school' has no parameter `budget`; its labels are `deadline:`"
    );
    assert_eq!(
        school("deadline: 5, 6"),
        "1:38: 'school' takes 1 argument(s), but 2 were given"
    );
}

#[test]
fn holes_and_signatures_show_the_star() {
    let typed = ayu::check(&format!("{CLAMP}fn g() -> Int = ?todo")).unwrap();
    let sig = typed
        .signatures
        .iter()
        .find(|s| s.name == "clamp")
        .expect("clamp's signature");
    assert_eq!(
        sig.signature,
        "fn clamp(x: Int, *, low: Int, high: Int) -> Int requires low <= high"
    );
}

#[test]
fn the_prelude_decimal_says_its_scale_and_rounding() {
    let src = r#"
pub fn main() with Stdio {
  let third = Decimal.from(1).div(Decimal.from(3), scale: 4, round: RoundHalfEven)
  print("${third} ${Decimal.new(BigInt.from(1230), scale: 2).round(scale: 1, round: RoundDown)}")
}
"#;
    assert_eq!(printed(src), ["Str(\"0.3333 12.3\")"]);
    let e = compile_err(
        "pub fn main() -> Decimal = Decimal.from(1).div(Decimal.from(3), 2, RoundHalfEven)",
    );
    assert!(e.contains("`scale:` is required: `div` takes it by its label, as in `div(other, scale: ..., round: ...)`"), "{e}");
}
