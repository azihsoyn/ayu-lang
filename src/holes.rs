//! Reports on typed holes (SPEC §7.3), for people (`ayu check`) and for tools
//! and models (`ayu check --json`).
//!
//! A hole `?name` stands for an expression that is still to be written. The
//! program type-checks around it, and the report says everything needed to
//! fill it in: the expected type, the variables in scope, the capabilities the
//! code may use, the enclosing function's contracts, and the functions it may
//! call.

use crate::CompileError;
use crate::typeck::{HoleInfo, SigInfo, TProgram};

/// Human-readable report. Empty when the program has no holes.
pub fn report(program: &TProgram, path: &str) -> String {
    let mut out = String::new();
    for h in &program.holes {
        out += &format!(
            "{path}:{}:{}: hole ?{} in '{}' needs a value of type {}\n",
            h.span.line, h.span.col, h.name, h.func, h.expected
        );
        let caps = if h.effects.is_empty() {
            "none (pure)".to_string()
        } else {
            h.effects.to_string()
        };
        out += &format!("  capabilities: {caps}\n");
        let scope: Vec<String> = h
            .bindings
            .iter()
            .map(|(n, t)| format!("{n}: {t}"))
            .collect();
        out += &format!("  in scope:     {}\n", or_none(&scope.join(", ")));
        for r in &h.requires {
            out += &format!("  requires:     {r}\n");
        }
        for e in &h.ensures {
            out += &format!("  ensures:      {e}\n");
        }
        for sig in callable(program, h) {
            out += &format!("  can call:     {}\n", sig.signature);
        }
    }
    out
}

fn or_none(s: &str) -> &str {
    if s.is_empty() { "nothing" } else { s }
}

/// User functions the code in the hole may call: those whose capabilities the
/// enclosing function declares.
fn callable<'p>(program: &'p TProgram, h: &HoleInfo) -> impl Iterator<Item = &'p SigInfo> {
    let effects = h.effects;
    program
        .signatures
        .iter()
        .filter(move |s| s.effects.minus(effects).is_empty())
}

/// The result of `ayu check --json`: either the holes, or the first error.
pub fn json(path: &str, result: &Result<TProgram, CompileError>) -> String {
    match result {
        Err(e) => format!(
            "{{\"file\":{},\"ok\":false,\"error\":{{\"line\":{},\"col\":{},\"message\":{}}}}}\n",
            quote(path),
            e.span.line,
            e.span.col,
            quote(&e.message)
        ),
        Ok(program) => {
            let holes: Vec<String> = program
                .holes
                .iter()
                .map(|h| hole_json(program, h))
                .collect();
            format!(
                "{{\"file\":{},\"ok\":true,\"holes\":[{}]}}\n",
                quote(path),
                holes.join(",")
            )
        }
    }
}

fn hole_json(program: &TProgram, h: &HoleInfo) -> String {
    let strings = |xs: &[String]| xs.iter().map(|x| quote(x)).collect::<Vec<_>>().join(",");
    let caps: Vec<String> = h.effects.iter().map(|e| quote(e.name())).collect();
    let scope: Vec<String> = h
        .bindings
        .iter()
        .map(|(n, t)| format!("{{\"name\":{},\"type\":{}}}", quote(n), quote(t)))
        .collect();
    let calls: Vec<String> = callable(program, h).map(|s| quote(&s.signature)).collect();
    format!(
        "{{\"name\":{},\"function\":{},\"line\":{},\"col\":{},\"expected\":{},\"capabilities\":[{}],\"in_scope\":[{}],\"requires\":[{}],\"ensures\":[{}],\"can_call\":[{}]}}",
        quote(&h.name),
        quote(&h.func),
        h.span.line,
        h.span.col,
        quote(&h.expected),
        caps.join(","),
        scope.join(","),
        strings(&h.requires),
        strings(&h.ensures),
        calls.join(",")
    )
}

/// A JSON string literal.
fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
