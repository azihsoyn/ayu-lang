//! Reports on typed holes (SPEC §7.3), for people (`ayu check`) and for tools
//! and models (`ayu check --json`).
//!
//! A hole `?name` stands for an expression that is still to be written. The
//! program type-checks around it, and the report says everything needed to
//! fill it in: the expected type, the variables in scope, the capabilities the
//! code may use, the enclosing function's contracts, and the functions it may
//! call.

use crate::CompileError;
use crate::json::quote;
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
            .map(|(n, t, m)| {
                if *m {
                    format!("var {n}: {t}")
                } else {
                    format!("{n}: {t}")
                }
            })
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
pub fn callable<'p>(program: &'p TProgram, h: &HoleInfo) -> impl Iterator<Item = &'p SigInfo> {
    let effects = h.effects;
    program
        .signatures
        .iter()
        .filter(move |s| s.effects.minus(effects).is_empty())
}

/// The result of `ayu check --json`: either the holes, or the first error.
pub fn json(path: &str, result: &Result<TProgram, CompileError>) -> String {
    json_with(path, result, None)
}

/// [`json`], with the verifier's goals (`ayu check --json --verify`), or why
/// it could not run.
pub fn json_with(
    path: &str,
    result: &Result<TProgram, CompileError>,
    goals: Option<&Result<Vec<crate::verify::Goal>, String>>,
) -> String {
    json_with_coverage(path, result, goals, None)
}

/// [`json_with`], and what `--coverage` found (`"coverage"`).
pub fn json_with_coverage(
    path: &str,
    result: &Result<TProgram, CompileError>,
    goals: Option<&Result<Vec<crate::verify::Goal>, String>>,
    coverage: Option<&Result<Vec<crate::verify::Coverage>, String>>,
) -> String {
    json_with_more(path, result, goals, coverage, "")
}

/// [`json_with_coverage`], and `more`: members of the report that another
/// check made, as JSON that starts with a comma (`,"db":{...}`), or "".
/// They are in the report of a program that compiles.
pub fn json_with_more(
    path: &str,
    result: &Result<TProgram, CompileError>,
    goals: Option<&Result<Vec<crate::verify::Goal>, String>>,
    coverage: Option<&Result<Vec<crate::verify::Coverage>, String>>,
    more: &str,
) -> String {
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
            let verify = match goals {
                None => String::new(),
                Some(Err(e)) => format!(",\"verify_error\":{}", quote(e)),
                Some(Ok(goals)) => {
                    let count = |o: &str| {
                        goals
                            .iter()
                            .filter(|g| {
                                use crate::verify::Outcome::*;
                                matches!(
                                    (&g.outcome, o),
                                    (Proved, "proved")
                                        | (Refuted(_), "might_fail")
                                        | (Unchecked(_), "unchecked")
                                )
                            })
                            .count()
                    };
                    let gs: Vec<String> = goals.iter().map(|g| g.json()).collect();
                    format!(
                        ",\"verified\":{{\"proved\":{},\"might_fail\":{},\"unchecked\":{}}},\"goals\":[{}]",
                        count("proved"),
                        count("might_fail"),
                        count("unchecked"),
                        gs.join(",")
                    )
                }
            };
            let coverage = match coverage {
                None => String::new(),
                Some(Err(e)) => format!(",\"coverage_error\":{}", quote(e)),
                Some(Ok(cs)) => {
                    let cs: Vec<String> = cs.iter().map(|c| c.json()).collect();
                    format!(",\"coverage\":[{}]", cs.join(","))
                }
            };
            format!(
                "{{\"file\":{},\"ok\":true,\"holes\":[{}]{verify}{coverage}{more}}}\n",
                quote(path),
                holes.join(",")
            )
        }
    }
}

pub fn hole_json(program: &TProgram, h: &HoleInfo) -> String {
    let strings = |xs: &[String]| xs.iter().map(|x| quote(x)).collect::<Vec<_>>().join(",");
    let caps: Vec<String> = h.effects.iter().map(|e| quote(e.name())).collect();
    let scope: Vec<String> = h
        .bindings
        .iter()
        .map(|(n, t, m)| {
            format!(
                "{{\"name\":{},\"type\":{},\"mutable\":{m}}}",
                quote(n),
                quote(t)
            )
        })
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
