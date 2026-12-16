//! The builtins beneath `std/term` (SPEC §6.1, `Stdio`): they need `Stdio`,
//! only the standard packages call them, and they are `ayu:stdio` imports.
mod common;
use common::*;

#[test]
fn only_the_standard_packages_call_the_term_builtins() {
    for call in [
        "term_raw(1)",
        "term_read(10)",
        "term_take(1).len()",
        "term_size()",
    ] {
        let e = check_err(&format!("pub fn main() -> Int with Stdio = {call}"));
        assert!(
            e.contains("is the standard packages'; use std/term"),
            "{call}: {e}"
        );
    }
}

#[test]
fn the_term_builtins_are_stdio_imports() {
    let names: Vec<(String, String)> = ayu::typeck::Builtin::ALL
        .iter()
        .filter(|b| b.source_name().starts_with("term_"))
        .map(|b| (b.import_module().to_string(), b.name().to_string()))
        .collect();
    assert_eq!(
        names,
        [
            pair("ayu:stdio", "term_raw"),
            pair("ayu:stdio", "term_read"),
            pair("ayu:stdio", "term_take"),
            pair("ayu:stdio", "term_size"),
            pair("ayu:stdio", "term_write"),
        ]
    );
}
