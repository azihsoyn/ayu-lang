//! What `ayu check --costs` prints (SPEC §12.7): what each line of a program
//! still costs when it runs that the compiler could not leave out, with why
//! for a check the range analysis could not prove, and which functions that
//! call themselves became loops, and which calls of small functions are
//! not written in place, and why.

use std::collections::BTreeMap;
use std::fmt::Write;

use crate::hot_lines::Sources;
use crate::lines::{Line, Lines, Refused, Remark};
use crate::typeck::{Site, SiteKind, TProgram};

/// The report on the program whose module, built with its lines
/// ([`crate::codegen::Options::lines`]), is `wasm`. Only the program's own
/// lines are in it, not the standard library's.
pub fn report(sources: &Sources, program: &TProgram, wasm: &[u8]) -> String {
    let mut by_line: BTreeMap<Line, Vec<String>> = BTreeMap::new();
    let lines = Lines::of_module(wasm).expect("a module with its lines");
    for (at, remark) in lines.remarks() {
        let Some(line) = at.first().filter(|l| sources.ours(l)) else {
            continue;
        };
        let Some(says) = says(remark, program, &lines) else {
            continue;
        };
        // A generic function is compiled for each of its types.
        let said = by_line.entry(*line).or_default();
        if !said.contains(&says) {
            said.push(says);
        }
    }
    let mut out = String::new();
    for (line, said) in &by_line {
        let (place, text) = sources.show(line);
        let _ = writeln!(out, "{place}  {text}");
        for s in said {
            let _ = writeln!(out, "    {s}");
        }
    }
    if by_line.is_empty() {
        out += "no line copies an array or has a check that the compiler could not leave out\n";
    }
    out
}

/// The remark in words, or `None` for what the program asks for itself (an
/// `assert`, a hole).
fn says(remark: Remark, program: &TProgram, lines: &Lines) -> Option<String> {
    let sites: &[Site] = &program.sites;
    let (id, site) = match remark {
        Remark::Copy => {
            return Some("copies the whole array: it is still used after".into());
        }
        Remark::Loop => {
            return Some("a loop: the last call of itself takes no stack".into());
        }
        Remark::Call(f, why) => {
            let name = &program.funcs.get(f as usize)?.name;
            let not = format!("calls '{name}' without writing it in place");
            return Some(match why {
                Refused::Deep => format!(
                    "{not} where this line is {} calls deep in others written in place, the most there are",
                    crate::codegen::INLINE_DEPTH
                ),
                Refused::Locals => format!(
                    "{not} where its variables would make more than {} in one function",
                    crate::codegen::INLINE_LOCALS
                ),
                Refused::Dependency => {
                    format!("{not}: it is a dependency's, whose functions keep their own frame")
                }
            });
        }
        Remark::Check(id) => (id, sites.get((id as usize).checked_sub(1)?)?),
    };
    let said = match site.kind {
        SiteKind::Requires | SiteKind::Ensures | SiteKind::Invariant | SiteKind::Decreases => {
            Some(format!("checked each time: {}", site.text))
        }
        SiteKind::Overflow => Some(format!("checked each time: `{}` may overflow", site.text)),
        SiteKind::Divide => Some("checked each time: the divisor may be 0".into()),
        SiteKind::Shift => Some("checked each time: the shift may be outside 0 to 63".into()),
        _ => None,
    }?;
    Some(match lines.why(id).and_then(|o| why(site.kind, o)) {
        Some(why) => format!("{said}\n      {why}"),
        None => said,
    })
}

/// Why the check of an operation of `kind` is made, from what the range
/// analysis found its operands may be: of a bounds check (a `Requires` of
/// `at` or `set`) the array's length and the index, of an `Int` operation
/// its operands.
fn why(kind: SiteKind, operands: &[(i64, i64)]) -> Option<String> {
    let said = match (kind, operands) {
        (SiteKind::Requires, &[len, index]) => {
            let missing = if index.0 < 0 {
                "nothing before it says the index is not negative"
            } else {
                "nothing before it says the index is below the length"
            };
            format!(
                "the index {}, the array {}: {missing}",
                values(index),
                length(len)
            )
        }
        (SiteKind::Overflow, &[x]) => format!("the operand {}", values(x)),
        (SiteKind::Overflow, &[l, r]) => {
            format!("the left operand {}, the right {}", values(l), values(r))
        }
        (SiteKind::Divide, &[_, r]) => format!("the divisor {}", values(r)),
        (SiteKind::Shift, &[_, n]) => format!("the amount {}", values(n)),
        _ => return None,
    };
    Some(format!("why: {said}"))
}

/// What an `Int` in `lo..=hi` may be, in words.
fn values((lo, hi): (i64, i64)) -> String {
    match (lo, hi) {
        (i64::MIN, i64::MAX) => "may be anything".into(),
        (i64::MIN, hi) => format!("is at most {hi}"),
        (lo, i64::MAX) => format!("is at least {lo}"),
        (lo, hi) if lo == hi => format!("is {lo}"),
        (lo, hi) => format!("is {lo} to {hi}"),
    }
}

/// How long an array of a length in `lo..=hi` is, in words.
fn length((lo, hi): (i64, i64)) -> String {
    match (lo, hi) {
        (0, hi) if hi >= u32::MAX as i64 => "may be of any length".into(),
        (lo, hi) if hi >= u32::MAX as i64 => format!("is at least {lo} long"),
        (lo, hi) if lo == hi => format!("is {lo} long"),
        (lo, hi) => format!("is {lo} to {hi} long"),
    }
}
