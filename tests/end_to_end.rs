use wasm_lang::{compile, runtime::run};

fn call(src: &str, name: &str, args: &[i64]) -> Option<i64> {
    let wasm = compile(src).unwrap_or_else(|e| panic!("compile error: {e}"));
    wasmparser::validate(&wasm).expect("generated module must validate");
    run(&wasm, name, args, false).unwrap().0
}

fn printed(src: &str) -> Vec<i64> {
    let wasm = compile(src).unwrap_or_else(|e| panic!("compile error: {e}"));
    run(&wasm, "main", &[], false).unwrap().1.output
}

fn compile_err(src: &str) -> String {
    compile(src)
        .expect_err("expected a compile error")
        .to_string()
}

#[test]
fn arithmetic_and_precedence() {
    let src = "pub fn f(a: int, b: int) -> int { return a + b * 2 - (a - b) / 2 % 4; }";
    assert_eq!(
        call(src, "f", &[10, 4]),
        Some(15) // 10 + 8 - (3 % 4)
    );
    assert_eq!(
        call("pub fn f(x: int) -> int { return -x - -3; }", "f", &[5]),
        Some(-2)
    );
}

#[test]
fn comparisons_and_logic() {
    let src = r#"
        pub fn f(a: int, b: int) -> bool {
            return (a < b && !(a == 0)) || (a >= 100 && b != a);
        }
    "#;
    assert_eq!(call(src, "f", &[1, 2]), Some(1));
    assert_eq!(call(src, "f", &[0, 2]), Some(0));
    assert_eq!(call(src, "f", &[100, 5]), Some(1));
    assert_eq!(call(src, "f", &[100, 100]), Some(0));
}

#[test]
fn short_circuit_skips_rhs() {
    // If `&&` evaluated its right side, this would trap on division by zero.
    let src = "pub fn f(d: int) -> bool { return d != 0 && 10 / d > 1; }";
    assert_eq!(call(src, "f", &[0]), Some(0));
    assert_eq!(call(src, "f", &[2]), Some(1));
}

#[test]
fn recursion() {
    let src = std::fs::read_to_string("examples/fib.wl").unwrap();
    assert_eq!(call(&src, "fib", &[20]), Some(6765));
    assert_eq!(call(&src, "fib_iter", &[90]), Some(2880067194370816120));
}

#[test]
fn print_builtin_and_unit_main() {
    let src = std::fs::read_to_string("examples/primes.wl").unwrap();
    assert_eq!(
        printed(&src),
        vec![2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47]
    );
}

#[test]
fn else_if_chains_and_shadowing() {
    let src = r#"
        pub fn sign(x: int) -> int {
            if x < 0 { return -1; } else if x == 0 { return 0; } else { return 1; }
        }
        pub fn shadow(x: int) -> int {
            let y = x;
            if true {
                let y = y * 10;
                x = y;
            }
            return x + y;
        }
    "#;
    assert_eq!(call(src, "sign", &[-7]), Some(-1));
    assert_eq!(call(src, "sign", &[0]), Some(0));
    assert_eq!(call(src, "sign", &[3]), Some(1));
    assert_eq!(call(src, "shadow", &[2]), Some(22));
}

#[test]
fn private_functions_are_not_exported() {
    let wasm = compile("fn hidden() -> int { return 1; } pub fn main() {}").unwrap();
    assert!(run(&wasm, "hidden", &[], false).is_err());
}

#[test]
fn print_import_only_when_used() {
    let wasm = compile("pub fn f() -> int { return 1; }").unwrap();
    let has_import = wasmparser::Parser::new(0)
        .parse_all(&wasm)
        .any(|p| matches!(p, Ok(wasmparser::Payload::ImportSection(_))));
    assert!(!has_import);
}

#[test]
fn type_errors() {
    assert!(compile_err("fn f() -> int { return true; }").contains("expected int, found bool"));
    assert!(compile_err("fn f() { if 1 { } }").contains("expected bool, found int"));
    assert!(compile_err("fn f() { let x = 1; x = false; }").contains("expected int, found bool"));
    assert!(compile_err("fn f() { print(true); }").contains("expected int, found bool"));
    assert!(compile_err("fn f() { let x = print(1); }").contains("cannot bind"));
}

#[test]
fn name_errors() {
    assert!(compile_err("fn f() -> int { return y; }").contains("unknown variable 'y'"));
    assert!(compile_err("fn f() { g(); }").contains("unknown function 'g'"));
    assert!(compile_err("fn f() {} fn f() {}").contains("defined twice"));
    assert!(compile_err("fn f(a: int) {} fn g() { f(); }").contains("takes 1 argument(s), but 0"));
    assert!(
        compile_err("fn f() { if true { let x = 1; } x = 2; }").contains("unknown variable 'x'")
    );
}

#[test]
fn missing_return_is_rejected() {
    assert!(
        compile_err("fn f(x: int) -> int { if x > 0 { return 1; } }")
            .contains("may finish without returning")
    );
}

#[test]
fn syntax_errors_have_positions() {
    let err = compile("fn f() {\n  let = 1;\n}").unwrap_err();
    assert_eq!((err.span.line, err.span.col), (2, 7));
    assert!(err.message.contains("expected identifier"));
    assert!(compile_err("fn f() { let x = 1 }").contains("expected ';'"));
    assert!(compile_err("fn f() { @ }").contains("unexpected character '@'"));
}

#[test]
fn division_by_zero_traps() {
    let wasm = compile("pub fn f(x: int) -> int { return 1 / x; }").unwrap();
    assert!(run(&wasm, "f", &[0], false).is_err());
}
