//! What `ayu check --costs` prints (SPEC §12.7): what each line of a program
//! still costs when it runs that the compiler could not leave out, and which
//! functions that call themselves became loops.

use std::collections::BTreeMap;
use std::fmt::Write;

use crate::hot_lines::Sources;
use crate::lines::{Line, Lines, Remark};
use crate::typeck::{Site, SiteKind};

/// The report on the program whose module, built with its lines
/// ([`crate::codegen::Options::lines`]), is `wasm`. Only the program's own
/// lines are in it, not the standard library's.
pub fn report(sources: &Sources, sites: &[Site], wasm: &[u8]) -> String {
    let mut by_line: BTreeMap<Line, Vec<String>> = BTreeMap::new();
    let lines = Lines::of_module(wasm).expect("a module with its lines");
    for (at, remark) in lines.remarks() {
        let Some(line) = at.first().filter(|l| sources.ours(l)) else {
            continue;
        };
        let Some(says) = says(remark, sites) else {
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
fn says(remark: Remark, sites: &[Site]) -> Option<String> {
    let site = match remark {
        Remark::Copy => {
            return Some("copies the whole array: it is still used after".into());
        }
        Remark::Loop => {
            return Some("a loop: the last call of itself takes no stack".into());
        }
        Remark::Check(site) => sites.get((site as usize).checked_sub(1)?)?,
    };
    match site.kind {
        SiteKind::Requires | SiteKind::Ensures | SiteKind::Invariant | SiteKind::Decreases => {
            Some(format!("checked each time: {}", site.text))
        }
        SiteKind::Overflow => Some(format!("checked each time: `{}` may overflow", site.text)),
        SiteKind::Divide => Some("checked each time: the divisor may be 0".into()),
        SiteKind::Shift => Some("checked each time: the shift may be outside 0 to 63".into()),
        _ => None,
    }
}
