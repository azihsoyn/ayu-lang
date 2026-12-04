//! `ayu fill`: has a model fill in the typed holes, until the code compiles
//! and its contracts are proved (SPEC §7.3).
//!
//! For each hole, in turn: the model gets the file, what `ayu check --json`
//! says the hole needs, and what went wrong with its earlier tries; it
//! answers with an expression. The expression replaces the hole, and the
//! program is checked again. It is kept if it compiles and no goal of the
//! enclosing function might fail (once the function has no holes left);
//! otherwise the model hears why and tries again. A hole that cannot be
//! filled leaves the file as it was.
//!
//! The model is whatever the caller passes: `ayu fill` runs `$AYU_FILL_CMD`
//! with the prompt on stdin and takes the code from stdout, so Ayu needs no
//! API keys and works with any model.

use std::path::Path;

use crate::verify::{Goal, Outcome};

/// A filled hole.
#[derive(Debug, Clone, PartialEq)]
pub struct Filled {
    pub hole: String,
    pub func: String,
    pub code: String,
    /// How many tries it took.
    pub tries: usize,
    /// The function's goals: proved, and not checked (none might fail).
    pub proved: usize,
    pub unchecked: usize,
}

/// A short guide to the language, for models that have not seen it.
const PRIMER: &str = "\
Ayu in brief: expression-based, no semicolons; the last expression of a block is its value.
  fn f(x: Int, xs: List[Int]) -> Int = expr          // or { ... } as the body
  let y = x * 2                                       // immutable; `var i = 0` and `i = i + 1` for mutable
  if c { a } else { b }                               // `else` on the same line as `}`
  match xs { Cons(h, t) => h, Nil => 0 }              // arms on separate lines or separated by commas
  while i < n invariant 0 <= i && i <= n decreases n - i { i = i + 1 }
  Some(v), None, Ok(v), Err(e); structs: Point { x: 1, y: 2 }, p.x; tuples: (a, b), t.0
  methods: xs.len(), xs.map(fn(v: Int) -> Int { v + 1 }), s.len(), \"text ${value}\"
Int is 64-bit: an expression that may overflow fails verification.";

/// Fills the holes of the program at `path`, one after another. `model`
/// answers a prompt; `log` hears about progress.
pub fn fill(
    path: &Path,
    tries: usize,
    model: &mut dyn FnMut(&str) -> Result<String, String>,
    log: &mut dyn FnMut(&str),
) -> Result<Vec<Filled>, String> {
    let mut filled = Vec::new();
    loop {
        let mut files = Vec::new();
        let prog = crate::check_path(path, crate::Mode::Test, &mut files)
            .map_err(|e| crate::package::describe(&files, &e))?;
        let Some(hole) = prog.holes.first() else {
            return Ok(filled);
        };
        let file = files[hole.span.file as usize].clone();
        let original =
            std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let need = crate::holes::hole_json(&prog, hole);
        // A formatted file stays formatted; others keep their layout.
        let formatted = crate::fmt::format(&original).is_ok_and(|f| f == original);
        let mut feedback = Vec::new();
        let mut done = None;
        for t in 1..=tries {
            log(&format!(
                "filling ?{} in '{}' (try {t} of {tries})",
                hole.name, hole.func
            ));
            let prompt = prompt(&file, &original, hole, &need, &feedback);
            let answer = match model(&prompt) {
                Ok(a) => a,
                Err(e) => {
                    // An earlier try may have changed the file.
                    let _ = std::fs::write(&file, &original);
                    return Err(e);
                }
            };
            let code = clean(&answer);
            if code.is_empty() {
                feedback.push(format!("Try {t}: the answer was empty."));
                continue;
            }
            let candidate = replace(&original, hole.span, &hole.name, &code)?;
            let candidate = match crate::fmt::format(&candidate) {
                Ok(tidy) if formatted => tidy,
                _ => candidate,
            };
            std::fs::write(&file, &candidate).map_err(|e| format!("{}: {e}", file.display()))?;
            match judge(path, hole, prog.holes.len()) {
                Ok((proved, unchecked)) => {
                    done = Some(Filled {
                        hole: hole.name.clone(),
                        func: hole.func.clone(),
                        code: code.clone(),
                        tries: t,
                        proved,
                        unchecked,
                    });
                    break;
                }
                Err(why) => {
                    log(&format!("  rejected: {}", why.replace('\n', "\n    ")));
                    feedback.push(format!("Try {t} answered:\n{code}\nbut {why}"));
                }
            }
        }
        match done {
            Some(f) => {
                log(&format!(
                    "  filled: {} goal(s) proved, {} not checked",
                    f.proved, f.unchecked
                ));
                filled.push(f);
            }
            None => {
                std::fs::write(&file, &original).map_err(|e| format!("{}: {e}", file.display()))?;
                return Err(format!(
                    "could not fill ?{} in '{}' in {tries} tries; {} is as it was",
                    hole.name,
                    hole.func,
                    file.display()
                ));
            }
        }
    }
}

/// Whether the program, with the hole filled, is acceptable: it compiles,
/// has one hole fewer, and no goal of the hole's function might fail.
/// Returns that function's proved and unchecked goals.
fn judge(
    path: &Path,
    hole: &crate::typeck::HoleInfo,
    holes_before: usize,
) -> Result<(usize, usize), String> {
    let mut files = Vec::new();
    let prog = crate::check_path(path, crate::Mode::Test, &mut files).map_err(|e| {
        format!(
            "it does not compile:\n{}",
            crate::package::describe(&files, &e)
        )
    })?;
    if prog.holes.len() >= holes_before {
        return Err("it leaves a hole (`?name`); write the code instead".into());
    }
    let ours = |g: &Goal| g.func.split('[').next() == Some(hole.func.as_str());
    if prog.holes.iter().any(|h| h.func == hole.func) {
        // The function's other holes come next; it is verified after them.
        return Ok((0, 0));
    }
    let goals = match crate::verify::verify(&prog) {
        Ok(goals) => goals,
        // No solver: compiling is all that can be checked.
        Err(_) => return Ok((0, 0)),
    };
    let failing: Vec<&Goal> = goals
        .iter()
        .filter(|g| ours(g) && matches!(g.outcome, Outcome::Refuted(_)))
        .collect();
    if !failing.is_empty() {
        let lines: Vec<String> = failing.iter().map(|g| g.json()).collect();
        return Err(format!(
            "these goals might fail (from `ayu check --json --verify`; the counterexample gives values of the parameters that break it):\n{}",
            lines.join("\n")
        ));
    }
    let count = |proved: bool| {
        goals
            .iter()
            .filter(|g| ours(g) && (g.outcome == Outcome::Proved) == proved)
            .count()
    };
    Ok((count(true), count(false)))
}

fn prompt(
    file: &Path,
    source: &str,
    hole: &crate::typeck::HoleInfo,
    need: &str,
    feedback: &[String],
) -> String {
    let mut p = format!(
        "You are filling in a typed hole in a program written in Ayu, a language that compiles to WebAssembly.\n\
         Reply with only the Ayu expression that replaces `?{name}` in the function '{func}': no explanation, no code fences.\n\
         It must have type {expected}, may use only the variables, functions and capabilities listed below, and must make the function's contracts (`requires` / `ensures`) provable.\n\n\
         {PRIMER}\n\n\
         The file {path}:\n```\n{source}```\n\n\
         What the hole needs (from `ayu check --json`):\n{need}\n",
        name = hole.name,
        func = hole.func,
        expected = hole.expected,
        path = file.display(),
    );
    if hole.expected == "()" {
        p += "\nThe hole stands as a statement: answer with one or more statements, one per line. \
               The variables marked `\"mutable\":true` are `var`s you may assign.\n";
    }
    if !feedback.is_empty() {
        p += "\nEarlier tries, and why they were not accepted:\n\n";
        p += &feedback.join("\n\n");
        p += "\n\nTry again with a different expression.\n";
    }
    p
}

/// The code in a model's answer: without code fences, trimmed.
fn clean(answer: &str) -> String {
    let text = answer.trim();
    let text = match text.strip_prefix("```") {
        Some(rest) => {
            // Drop the fence's language tag, and the closing fence.
            let rest = rest.split_once('\n').map_or("", |(_, body)| body);
            rest.rsplit_once("```").map_or(rest, |(body, _)| body)
        }
        None => text,
    };
    text.trim().to_string()
}

/// `source` with the hole `?name` at `span` replaced by `code`, in
/// parentheses where an operator next to the hole could bind into it.
fn replace(
    source: &str,
    span: crate::error::Span,
    name: &str,
    code: &str,
) -> Result<String, String> {
    let line_start = source
        .split_inclusive('\n')
        .take(span.line - 1)
        .map(str::len)
        .sum::<usize>();
    let at = source[line_start..]
        .char_indices()
        .nth(span.col - 1)
        .map(|(i, _)| line_start + i)
        .ok_or("the hole's position is outside the file")?;
    let hole = format!("?{name}");
    if !source[at..].starts_with(&hole) {
        return Err(format!("expected `{hole}` at {}:{}", span.line, span.col));
    }
    let one_token = code
        .chars()
        .all(|c| c.is_alphanumeric() || c == '_' || c == '.');
    let whole = begins_expression(&source[..at]) && ends_expression(&source[at + hole.len()..]);
    let code = if one_token || whole {
        code.to_string()
    } else {
        format!("({code})")
    };
    Ok(format!(
        "{}{code}{}",
        &source[..at],
        &source[at + hole.len()..]
    ))
}

/// Whether an expression starts after `before`: at the start of a line, or
/// after `=`, `=>`, `(`, `[`, `{`, `,` or `return`.
fn begins_expression(before: &str) -> bool {
    let line = before.rsplit('\n').next().unwrap_or("");
    if line.trim().is_empty() {
        return true;
    }
    let b = before.trim_end();
    let comparison = ["==", "<=", ">=", "!="].iter().any(|op| b.ends_with(op));
    b.ends_with(['(', '[', '{', ','])
        || b.ends_with("=>")
        || (b.ends_with('=') && !comparison)
        || b.ends_with(" return")
}

/// Whether nothing after the hole continues its expression (an operator, a
/// method call, `?`, indexing or a call).
fn ends_expression(after: &str) -> bool {
    let next = after.trim_start_matches([' ', '\t']);
    !next.starts_with(|c: char| "+-*/%<>=!&|.?[(".contains(c)) || next.starts_with("=>")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_answers() {
        assert_eq!(clean("  x + 1\n"), "x + 1");
        assert_eq!(
            clean("```ayu\nif x < 0 { -x } else { x }\n```\n"),
            "if x < 0 { -x } else { x }"
        );
        assert_eq!(clean("```\na\n```"), "a");
    }

    #[test]
    fn replaces_the_hole() {
        let span = crate::error::Span {
            line: 2,
            col: 11,
            file: 0,
        };
        let src = "fn f(x: Int) -> Int =\n  1 + 2 * ?todo\n";
        assert_eq!(
            replace(src, span, "todo", "x - 1").unwrap(),
            "fn f(x: Int) -> Int =\n  1 + 2 * (x - 1)\n"
        );
        assert_eq!(
            replace(src, span, "todo", "x").unwrap(),
            "fn f(x: Int) -> Int =\n  1 + 2 * x\n"
        );
        let whole = crate::error::Span {
            line: 2,
            col: 3,
            file: 0,
        };
        let src = "fn f(x: Int) -> Int =\n  ?todo\n";
        assert_eq!(
            replace(src, whole, "todo", "if x < 0 { 0 } else { x }").unwrap(),
            "fn f(x: Int) -> Int =\n  if x < 0 { 0 } else { x }\n"
        );
        let src = "fn f(x: Int) -> Int =\n  ?todo.abs()\n";
        assert_eq!(
            replace(src, whole, "todo", "x - 1").unwrap(),
            "fn f(x: Int) -> Int =\n  (x - 1).abs()\n"
        );
        assert!(begins_expression("let y = "));
        assert!(begins_expression("  Some(v) => "));
        assert!(!begins_expression("if a == "));
        assert!(!begins_expression("1 + "));
        assert!(replace(src, span, "other", "x").is_err());
    }
}
