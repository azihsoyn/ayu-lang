//! A struct's `where` clause (SPEC §4, "Invariants"): checked where a value
//! is built, as a `requires` is, and known of every value whose fields are
//! read.
mod common;

use common::{call, compile_err, run_err};

const BITS: &str = r#"
struct Bits {
  bit: Int
  total: Int
  limit: Int
} where 0 <= bit && bit < 8
  && 0 <= total && total <= limit

fn make(bit: Int, total: Int, limit: Int) -> Bits = Bits { bit: bit, total: total, limit: limit }

pub fn left(bit: Int, total: Int, limit: Int) -> Int {
  let b = make(bit, total, limit)
  b.limit - b.total + b.bit
}
"#;

#[test]
fn a_value_that_meets_them_is_built() {
    assert_eq!(call(BITS, "left", &[3, 2, 10]), Some(11));
    assert_eq!(call(BITS, "left", &[0, 0, 0]), Some(0));
}

#[test]
fn a_value_that_breaks_one_is_not() {
    let err = run_err(BITS, "left", &[8, 0, 0]);
    assert!(
        err.contains("invariant failed at 6:21: a 'Bits' was built that breaks bit < 8"),
        "{err}"
    );
    let err = run_err(BITS, "left", &[0, 5, 4]);
    assert!(
        err.contains("invariant failed at 7:20: a 'Bits' was built that breaks total <= limit"),
        "{err}"
    );
}

#[test]
fn only_its_package_builds_it() {
    let err = compile_err("pub struct P {\n  a: Int\n} where a > 0\n");
    assert!(
        err.contains("'P' is public, so other packages build it, where its `where` clause is not checked; make it `pub opaque struct`, or not public"),
        "{err}"
    );
    // An opaque one may be public.
    assert_eq!(
        call(
            "pub opaque struct P {\n  a: Int\n} where a > 0\npub fn f() -> Int = P { a: 1 }.a\n",
            "f",
            &[]
        ),
        Some(1)
    );
}

#[test]
fn a_condition_over_the_fields() {
    let err = compile_err("struct P {\n  a: Int\n} where b > 0\n");
    assert!(err.contains("3:9: unknown variable 'b'"), "{err}");
    let err = compile_err("struct P {\n  a: Int\n} where a\n");
    assert!(
        err.contains("3:9: type mismatch: expected Bool, found Int"),
        "{err}"
    );
    // One with `||` at its top is one clause.
    let src = "struct P {\n  a: Int\n  b: Int\n} where a > 0 || b > 0 && a != 5\npub fn f(a: Int, b: Int) -> Int = P { a: a, b: b }.a\n";
    assert_eq!(call(src, "f", &[-1, 1]), Some(-1));
    let err = run_err(src, "f", &[-1, -1]);
    assert!(
        err.contains(
            "invariant failed at 4:3: a 'P' was built that breaks a > 0 || b > 0 && a != 5"
        ),
        "{err}"
    );
}

/// Lint finds nothing in the function it checks with: the condition need
/// not read every field.
#[test]
fn lint_leaves_the_fields_alone() {
    let dir = std::env::temp_dir().join(format!("ayu-where-lint-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("app.ayu");
    std::fs::write(
        &program,
        "struct P {\n  a: Int\n  b: Int\n} where a > 0\n\npub fn main() with Stdio {\n  let p = P { a: 1, b: 2 }\n  print(\"${p.a + p.b}\")\n}\n",
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["lint", program.to_str().unwrap()])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let text =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{text}");
    assert!(!text.contains("never used"), "{text}");
}
