//! `ayu check` reports what the checks find, so it does not run the pass
//! that plans a program's memory (Perceus), which refuses nothing and is
//! for the code that is generated. The reports that read the planned
//! program (`--verify`) still run it.
use std::process::Command;

/// The phases `ayu check` with `args` says it ran, with `AYU_TIMINGS` set.
fn phases(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("check")
        .args(args)
        .arg("examples/fib.ayu")
        .env("AYU_TIMINGS", "1")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{said}");
    said
}

#[test]
fn a_check_does_not_plan_memory() {
    let said = phases(&[]);
    assert!(said.contains("timing: type check"), "{said}");
    assert!(!said.contains("timing: perceus"), "{said}");
}

#[test]
fn a_check_that_verifies_plans_memory() {
    let said = phases(&["--verify"]);
    assert!(said.contains("timing: perceus"), "{said}");
}
