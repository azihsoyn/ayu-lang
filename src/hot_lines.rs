//! What `ayu run --sample` prints of its samples (SPEC §12.7): the lines the
//! time went to, and the stacks for flame graph tools.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::{Path, PathBuf};

use crate::lines::{Line, PRELUDE_FILE};

/// The calls a sample was in, as `runtime::sample::Samples` has them.
pub type Stack = Vec<(String, Vec<Line>)>;

/// How many lines a table shows.
const SHOWN: usize = 15;

/// The program's source files, by the number its positions have.
pub struct Sources {
    files: Vec<(PathBuf, String)>,
}

impl Sources {
    /// The files of the program at `path`, as they are now.
    pub fn load(path: &Path) -> Sources {
        let mut files = Vec::new();
        // A program that does not load is the compiler's to report.
        let _ = crate::package::load_versioned(path, &mut files);
        let text = |f: &PathBuf| match f.strip_prefix("<std>") {
            Ok(inner) => {
                let package = inner.parent()?.to_str()?;
                let name = inner.file_name()?.to_str()?;
                let of_package = crate::package::std_files(&format!("std/{package}"))?;
                let (_, text) = of_package.iter().find(|(n, _)| *n == name)?;
                Some(text.to_string())
            }
            Err(_) => std::fs::read_to_string(f).ok(),
        };
        Sources {
            files: files
                .into_iter()
                .map(|f| {
                    let text = text(&f).unwrap_or_default();
                    (f, text)
                })
                .collect(),
        }
    }

    /// Whether the line is the program's, not the standard library's.
    pub(crate) fn ours(&self, l: &Line) -> bool {
        l.file != PRELUDE_FILE
            && self
                .files
                .get(l.file as usize)
                .is_some_and(|(f, _)| !f.starts_with("<std>"))
    }

    /// The line as `file:line`, and its text.
    pub(crate) fn show(&self, l: &Line) -> (String, &str) {
        let at = l.line as usize;
        if l.file == PRELUDE_FILE {
            let (name, line) = crate::prelude_place(at).unwrap_or(("?", 0));
            let text = crate::PRELUDE.lines().nth(at - 1).unwrap_or_default();
            return (format!("<prelude>/{name}:{line}"), text.trim());
        }
        match self.files.get(l.file as usize) {
            Some((f, text)) => {
                let line = text.lines().nth(at - 1).unwrap_or_default();
                (format!("{}:{at}", f.display()), line.trim())
            }
            None => ("?".into(), ""),
        }
    }
}

/// What a compiler's helper does, for a line whose time it is.
fn helper(function: &str) -> Option<&'static str> {
    let name = function.strip_prefix("ayu.")?;
    let does = |names: &[&str]| names.iter().any(|n| name.starts_with(n));
    if does(&["drop", "free"]) {
        Some("freeing")
    } else if does(&["alloc", "array_alloc"]) {
        Some("allocating")
    } else if does(&["array_own"]) {
        Some("copying or growing an array")
    } else {
        None
    }
}

/// The tables `ayu run --sample` writes on stderr.
pub fn table(sources: &Sources, stacks: &[Stack], outside: usize, lost: usize) -> String {
    let mut out = String::new();
    let all = stacks.len() + outside;
    let share = |n: usize, of: usize| n as f64 * 100.0 / of.max(1) as f64;
    let _ = writeln!(
        out,
        "sample: {all} samples, one each millisecond of each thread; {:.1}% waiting or in the runtime",
        share(outside, all)
    );
    if lost > 0 {
        let _ = writeln!(
            out,
            "  {lost} later samples in the program's code were not kept: the tables are of the first part of the run"
        );
    }
    if stacks.is_empty() {
        out += "  no sample was in the program's code: it ran too short, or it waited\n";
        return out;
    }
    let mut rows = |title: &str, line_of: &dyn Fn(&Stack) -> Option<Line>| {
        // Of each line: its samples, and those in each kind of helper.
        let mut lines: BTreeMap<Option<Line>, (usize, BTreeMap<&str, usize>)> = BTreeMap::new();
        for s in stacks {
            let row = lines.entry(line_of(s)).or_default();
            row.0 += 1;
            if let Some(does) = s.first().and_then(|(f, _)| helper(f)) {
                *row.1.entry(does).or_default() += 1;
            }
        }
        let mut lines: Vec<_> = lines.into_iter().collect();
        lines.sort_by_key(|(_, (n, _))| std::cmp::Reverse(*n));
        let _ = writeln!(out, "{title}");
        let shown: Vec<_> = lines
            .iter()
            .take(SHOWN)
            .filter(|(_, (n, _))| share(*n, stacks.len()) >= 0.5)
            .map(|(l, row)| {
                let place = l
                    .as_ref()
                    .map_or(("(no line)".into(), ""), |l| sources.show(l));
                (place, row)
            })
            .collect();
        let width = shown.iter().map(|((at, _), _)| at.chars().count()).max();
        let width = width.unwrap_or(0).min(48);
        for ((at, text), (n, helpers)) in &shown {
            let mut text: String = text.chars().take(90).collect();
            if let Some((does, k)) = helpers.iter().max_by_key(|(_, k)| **k)
                && k * 4 >= *n
            {
                let _ = write!(text, "  [{:.0}% of it {does}]", share(*k, *n));
            }
            let row = format!("{:6.1}%  {at:width$}  {text}", share(*n, stacks.len()));
            let _ = writeln!(out, "{}", row.trim_end());
        }
    };
    rows("the program's lines, each with what it calls:", &|s| {
        s.iter()
            .flat_map(|(_, l)| l)
            .find(|l| sources.ours(l))
            .copied()
    });
    rows("every line, the standard library's too, by itself:", &|s| {
        s.iter().flat_map(|(_, l)| l).next().copied()
    });
    out
}

/// The samples as folded stacks, the outermost call first, each ending in
/// the line it was at.
pub fn folded(sources: &Sources, stacks: &[Stack]) -> String {
    let clean = |t: &str| t.replace([';', '\n'], " ");
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for s in stacks {
        let mut parts: Vec<String> = s.iter().rev().map(|(f, _)| clean(f)).collect();
        if let Some(l) = s.iter().flat_map(|(_, l)| l).next() {
            parts.push(clean(&sources.show(l).0));
        }
        *counts.entry(parts.join(";")).or_default() += 1;
    }
    counts.iter().map(|(s, n)| format!("{s} {n}\n")).collect()
}
