//! `?mutant(k)`, which `ayu test --mutate` writes into a program: what it
//! type-checks to, the globals its module exports, and that a run with no
//! mutant active runs the code as written.

use ayu::ast::{Expr, ExprKind, Item};

/// `src` with each call of `site(k)` made `?mutant(k)`, as mutate.rs does.
fn mutated(src: &str) -> Result<ayu::typeck::TProgram, ayu::error::CompileError> {
    ayu::check_edited(src, ayu::Mode::Build, |p| {
        for item in &mut p.items {
            if let Item::Fn(f) = item {
                f.body.walk_mut(&mut |e: &mut Expr| {
                    if let ExprKind::Call(name, _) = &mut e.kind
                        && name == "site"
                    {
                        *name = "?mutant".into();
                    }
                });
            }
        }
    })
}

const SRC: &str = r#"
pub fn add(a: Int, b: Int) -> Int = if site(0) { a - b } else { a + b }

pub fn small(a: Int) -> Bool = if site(130) { a <= 3 } else { a < 3 }

pub fn both(a: Int) -> Int = if small(a) { add(a, 1) } else { 0 }
"#;

fn exports(wasm: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        if let Ok(wasmparser::Payload::ExportSection(s)) = payload {
            for e in s {
                let e = e.unwrap();
                if e.kind == wasmparser::ExternalKind::Global {
                    out.push(e.name.to_string());
                }
            }
        }
    }
    out
}

#[test]
fn sites_export_the_active_global_and_a_bit_per_site() {
    let wasm = ayu::generate(&mutated(SRC).unwrap());
    let globals = exports(&wasm);
    // Sites up to 130: three globals of 64 bits.
    for name in [
        "ayu_mutant_active",
        "ayu_mutant_reached_0",
        "ayu_mutant_reached_1",
        "ayu_mutant_reached_2",
    ] {
        assert!(globals.iter().any(|g| g == name), "{name} in {globals:?}");
    }
    assert!(
        !globals.iter().any(|g| g == "ayu_mutant_reached_3"),
        "{globals:?}"
    );
    // A module without sites has none of them.
    let plain = exports(&ayu::compile("pub fn f(a: Int) -> Int = a + 1").unwrap());
    assert!(
        !plain.iter().any(|g| g.starts_with("ayu_mutant")),
        "{plain:?}"
    );
}

#[test]
fn with_no_mutant_active_the_code_runs_as_written() {
    let wasm = ayu::generate(&mutated(SRC).unwrap());
    let call = |name: &str, args: &[i64]| {
        ayu::runtime::run(&wasm, name, args, false)
            .unwrap_or_else(|e| panic!("{e:#}"))
            .0
            .expect("a result")
    };
    assert_eq!(call("add", &[5, 2]), 7);
    assert_eq!(call("both", &[2]), 3);
    assert_eq!(call("both", &[3]), 0);
}

#[test]
fn a_site_is_an_int_literal_and_programs_cannot_name_it() {
    let err = mutated("fn f(k: Int) -> Bool = site(k)")
        .err()
        .expect("an error");
    assert!(
        err.message.contains("'?mutant' takes a site"),
        "{}",
        err.message
    );
    let err = mutated("fn f() -> Bool = site(70000)")
        .err()
        .expect("an error");
    assert!(
        err.message.contains("'?mutant' takes a site"),
        "{}",
        err.message
    );
    // Written in a program, the name does not even lex as one.
    assert!(ayu::check("fn f() -> Bool = ?mutant(1)").is_err());
}
