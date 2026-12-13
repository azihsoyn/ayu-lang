//! Signature help: the signature of the call the cursor is in, with the
//! parameter being written marked.

use super::complete::{enclosing, imports, type_of, unqualified};
use super::{Analysis, base, is_word, last_part, num, obj, text};
use crate::json::Value;
use crate::typeck::SigInfo;

/// The help for the call around `line` and `col` (1-based, `col` just after
/// the last character typed) of `source`, from the last analysis that
/// checked.
pub(super) fn help(
    typed: Option<&Analysis>,
    file: Option<u32>,
    source: &str,
    line: usize,
    col: usize,
) -> Option<Value> {
    let program = typed?.program.as_ref().ok()?;
    let lines: Vec<&str> = source.lines().collect();
    // What is written up to the cursor: a call may take several lines.
    let mut before: Vec<char> = Vec::new();
    for l in &lines[..line.saturating_sub(1).min(lines.len())] {
        before.extend(l.chars());
        before.push('\n');
    }
    before.extend(
        lines
            .get(line.saturating_sub(1))
            .unwrap_or(&"")
            .chars()
            .take(col.saturating_sub(1)),
    );
    let (open, commas) = open_call(&before)?;
    let callee: String = {
        let mut start = open;
        while start > 0 && (is_word(before[start - 1]) || before[start - 1] == '.') {
            start -= 1;
        }
        before[start..open].iter().collect()
    };
    let (receiver, name) = match callee.rsplit_once('.') {
        Some((r, n)) => (r.rsplit('.').next().unwrap_or(r), n),
        None => ("", callee.as_str()),
    };
    if name.is_empty() {
        return None;
    }
    let here = file.and_then(|f| enclosing(program, f, line));
    let find = |wanted: &dyn Fn(&SigInfo) -> bool| program.signatures.iter().find(|s| wanted(s));
    let signature = |s: &SigInfo| s.signature.clone();
    let (label, on_value) = if receiver.is_empty() {
        let prelude = || program.prelude_functions.iter().find(|s| s.name == name);
        // One the compiler builds in has its call for a signature:
        // `assert_eq(got, want)`.
        let built_in = || {
            crate::typeck::builtin_functions()
                .into_iter()
                .find(|f| f.name == name)
                .map(|f| f.call)
        };
        let label = find(&|s| s.name == name)
            .or_else(prelude)
            .map(signature)
            .or_else(built_in)?;
        (label, false)
    } else if let Some((_, path)) = imports(source).into_iter().find(|(a, _)| a == receiver) {
        let full = format!("{path}.{name}");
        (find(&|s| s.name == full).map(signature)?, false)
    } else if receiver.starts_with(|c: char| c.is_ascii_uppercase()) {
        let full = format!("{receiver}.{name}");
        (
            find(&|s| unqualified(&s.name) == full).map(signature)?,
            false,
        )
    } else {
        // A method of the value's type: a built-in type's too.
        let ty = type_of(program, here?, receiver, line)?;
        let method = program.methods_of(ty).into_iter().find(|m| m.name == name);
        let label = match method.and_then(|m| m.signature.clone()) {
            Some(label) => label,
            None => {
                let shown = program.show_ty(ty);
                let full = format!("{}.{name}", last_part(base(&shown)));
                find(&|s| unqualified(&s.name) == full).map(signature)?
            }
        };
        (label, true)
    };
    let label = &label;
    let mut params = parameters(label);
    if on_value
        && params
            .first()
            .is_some_and(|(a, b)| label[*a..*b].starts_with("self"))
    {
        params.remove(0);
    }
    if params.is_empty() {
        return None;
    }
    let units = |n: usize| label[..n].encode_utf16().count();
    Some(obj(vec![
        (
            "signatures",
            Value::Arr(vec![obj(vec![
                ("label", text(label)),
                (
                    "parameters",
                    Value::Arr(
                        params
                            .iter()
                            .map(|(a, b)| {
                                obj(vec![(
                                    "label",
                                    Value::Arr(vec![num(units(*a)), num(units(*b))]),
                                )])
                            })
                            .collect(),
                    ),
                ),
            ])]),
        ),
        ("activeSignature", num(0)),
        ("activeParameter", num(commas.min(params.len() - 1))),
    ]))
}

/// Where the call the end of `before` is in opens (its `(`), and how many
/// of its arguments are written before the cursor. `None` outside a call,
/// or inside a block or a list within one.
fn open_call(before: &[char]) -> Option<(usize, usize)> {
    let mut depth = 0usize;
    let mut commas = 0;
    let mut quoted = false;
    for i in (0..before.len()).rev() {
        let c = before[i];
        if c == '"' && (i == 0 || before[i - 1] != '\\') {
            quoted = !quoted;
            continue;
        }
        if quoted {
            continue;
        }
        match c {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' if depth > 0 => depth -= 1,
            '(' => return Some((i, commas)),
            '[' | '{' => return None,
            ',' if depth == 0 => commas += 1,
            _ => {}
        }
    }
    None
}

/// The byte ranges of the parameters in a signature's text:
/// `fn f(a: Int, b: Map[String, Int]) -> Int` has `a: Int` and
/// `b: Map[String, Int]`.
fn parameters(signature: &str) -> Vec<(usize, usize)> {
    let Some(open) = signature.find('(') else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut depth = 0;
    let mut start = open + 1;
    for (i, c) in signature[open..].char_indices().map(|(i, c)| (i + open, c)) {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    if signature[start..i].trim().is_empty() {
                        return out;
                    }
                    out.push(trimmed(signature, start, i));
                    return out;
                }
            }
            ',' if depth == 1 => {
                out.push(trimmed(signature, start, i));
                start = i + 1;
            }
            _ => {}
        }
    }
    out
}

/// `start..end` of `s` without the spaces around it.
fn trimmed(s: &str, start: usize, end: usize) -> (usize, usize) {
    let part = &s[start..end];
    let lead = part.len() - part.trim_start().len();
    let trail = part.len() - part.trim_end().len();
    (start + lead, end - trail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signature_is_cut_into_its_parameters() {
        let s = "fn f(a: Int, b: Map[String, Int], c: fn(Int, Int) -> Int) -> Int";
        let found: Vec<&str> = parameters(s).iter().map(|(a, b)| &s[*a..*b]).collect();
        assert_eq!(
            found,
            ["a: Int", "b: Map[String, Int]", "c: fn(Int, Int) -> Int"]
        );
        assert!(parameters("fn f() -> Int").is_empty());
    }

    #[test]
    fn the_call_is_the_innermost_open_parenthesis() {
        let chars = |s: &str| s.chars().collect::<Vec<char>>();
        assert_eq!(open_call(&chars("f(a, g(b), \"x, (y\", ")), Some((1, 3)));
        assert_eq!(open_call(&chars("f(a, [1, 2")), None);
        assert_eq!(open_call(&chars("f(a) + b")), None);
    }
}
