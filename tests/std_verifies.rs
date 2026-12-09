//! `ayu check --verify` checks the contracts of the standard packages a
//! program imports, which its author cannot change: so none of them may be
//! refuted. A package whose goals are all decided has a `.goals` file in
//! `tests/verify/` instead (std/json, std/base64); this is for the packages
//! that import another, whose report would repeat that one's (csv, db,
//! toml, yaml, config).
//!
//! These tests need the `z3` command; without it they pass without
//! checking anything.

use ayu::verify::{Outcome, verify};

fn has_z3() -> bool {
    std::process::Command::new("z3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// The goals of `std/<package>` that the verifier refutes, as it prints them.
fn refuted(package: &str) -> Vec<String> {
    let src = format!("import \"std/{package}\"\n\npub fn main() {{}}\n");
    let prog = ayu::check(&src).unwrap_or_else(|e| panic!("std/{package}: {e}"));
    verify(&prog)
        .unwrap()
        .into_iter()
        .filter(|g| matches!(g.outcome, Outcome::Refuted(_)))
        .map(|g| format!("{}:{}: {}", g.span.line, g.span.col, g.describe()))
        .collect()
}

#[test]
fn csv_refutes_nothing() {
    if !has_z3() {
        eprintln!("z3 is not installed; skipping");
        return;
    }
    assert_eq!(refuted("csv"), Vec::<String>::new());
}

#[test]
fn db_refutes_nothing() {
    if !has_z3() {
        eprintln!("z3 is not installed; skipping");
        return;
    }
    assert_eq!(refuted("db"), Vec::<String>::new());
}

#[test]
fn toml_refutes_nothing() {
    if !has_z3() {
        eprintln!("z3 is not installed; skipping");
        return;
    }
    assert_eq!(refuted("toml"), Vec::<String>::new());
}

#[test]
fn yaml_refutes_nothing() {
    if !has_z3() {
        eprintln!("z3 is not installed; skipping");
        return;
    }
    assert_eq!(refuted("yaml"), Vec::<String>::new());
}

#[test]
fn config_refutes_nothing() {
    if !has_z3() {
        eprintln!("z3 is not installed; skipping");
        return;
    }
    assert_eq!(refuted("config"), Vec::<String>::new());
}
