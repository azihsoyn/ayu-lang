//! Renaming: every place `references` finds, changed at once, and only if
//! the program still checks after it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{obj, range_of, text, uri_of};
use crate::json::Value;

/// Why `new` cannot replace `old`: it is not a name, is a reserved word, or
/// is of another kind (SPEC §3: the first letter says what a name is).
pub(super) fn refuse_name(old: &str, new: &str) -> Option<String> {
    use crate::lexer::Tok;
    // The lexer reads it as the compiler would, and says what is wrong
    // with a name that mixes the cases.
    let tokens = match crate::lexer::lex(new) {
        Ok(t) => t,
        Err(e) => return Some(e.message),
    };
    // The end of a line and of the text are tokens too.
    let words: Vec<&Tok> = tokens
        .iter()
        .map(|t| &t.tok)
        .filter(|t| !matches!(t, Tok::Semi | Tok::Eof))
        .collect();
    let upper = match words[..] {
        [Tok::Lower(w)] if crate::parser::RESERVED.contains(&w.as_str()) => {
            return Some(format!("'{new}' is a reserved word"));
        }
        [Tok::Lower(_)] => false,
        [Tok::Upper(_)] => true,
        [_] => return Some(format!("'{new}' is a reserved word")),
        _ => return Some(format!("'{new}' is not a name")),
    };
    if upper != old.starts_with(|c: char| c.is_uppercase()) {
        return Some(if upper {
            format!("'{old}' starts with a lower-case letter, and so must its new name")
        } else {
            format!("'{old}' starts with an upper-case letter, and so must its new name")
        });
    }
    None
}

/// One place to change: where the old name is, and what goes there.
pub(super) struct Change {
    pub(super) file: PathBuf,
    pub(super) line: usize,
    pub(super) col: usize,
    pub(super) new: String,
}

/// What `new` writes at a place of `old` in `file`. A field written alone
/// in braces (`P { x }`) names a field and a variable at once: renaming one
/// keeps the other, `P { y: x }` or `P { x: y }`. `at_field` says the
/// type checker found a field named at the place; without it the place is
/// no field (`${x}` in a string, `f(a, x)`), however it looks.
pub(super) fn written(
    file: &Path,
    line: usize,
    col: usize,
    old: &str,
    new: &str,
    field: bool,
    at_field: bool,
) -> String {
    if !at_field {
        return new.to_string();
    }
    let source = crate::sources::read(file).unwrap_or_default();
    let chars: Vec<char> = source
        .lines()
        .nth(line.saturating_sub(1))
        .unwrap_or_default()
        .chars()
        .collect();
    let start = col.saturating_sub(1);
    let end = start + old.chars().count();
    let before = chars[..start.min(chars.len())]
        .iter()
        .rev()
        .find(|c| !c.is_whitespace());
    let after = chars[end.min(chars.len())..]
        .iter()
        .find(|c| !c.is_whitespace());
    let alone = matches!(before, Some('{' | ',')) && matches!(after, Some('}' | ','));
    match (alone, field) {
        (true, true) => format!("{new}: {old}"),
        (true, false) => format!("{old}: {new}"),
        _ => new.to_string(),
    }
}

/// The changes as the protocol's `WorkspaceEdit`.
pub(super) fn workspace_edit(changes: &[Change], old: &str) -> Value {
    let mut by_file: BTreeMap<&Path, Vec<Value>> = BTreeMap::new();
    for c in changes {
        let span = crate::error::Span {
            line: c.line,
            col: c.col,
            file: 0,
        };
        let range = range_of(&c.file, span);
        // `range_of` takes the whole word at the place, which is the old name.
        debug_assert!(!old.is_empty());
        by_file
            .entry(&c.file)
            .or_default()
            .push(obj(vec![("range", range), ("newText", text(&c.new))]));
    }
    obj(vec![(
        "changes",
        crate::json::Value::Obj(
            by_file
                .into_iter()
                .map(|(file, edits)| (uri_of(file), Value::Arr(edits)))
                .collect(),
        ),
    )])
}

/// The texts of the files after the changes.
pub(super) fn applied(changes: &[Change], old: &str) -> Vec<(PathBuf, String)> {
    let mut by_file: BTreeMap<&Path, Vec<&Change>> = BTreeMap::new();
    for c in changes {
        by_file.entry(&c.file).or_default().push(c);
    }
    let width = old.chars().count();
    by_file
        .into_iter()
        .map(|(file, mut list)| {
            let source = crate::sources::read(file).unwrap_or_default();
            // From the end, so that earlier places stay where they are.
            list.sort_by_key(|c| std::cmp::Reverse((c.line, c.col)));
            let mut lines: Vec<String> = source.lines().map(str::to_string).collect();
            for c in list {
                let Some(l) = lines.get_mut(c.line.saturating_sub(1)) else {
                    continue;
                };
                let chars: Vec<char> = l.chars().collect();
                let start = c.col.saturating_sub(1).min(chars.len());
                let end = (start + width).min(chars.len());
                *l = chars[..start].iter().collect::<String>()
                    + &c.new
                    + &chars[end..].iter().collect::<String>();
            }
            let mut text = lines.join("\n");
            if source.ends_with('\n') {
                text.push('\n');
            }
            (file.to_path_buf(), text)
        })
        .collect()
}

/// `prepareRename`'s answer: the name's range and the name.
pub(super) fn prepared(file: &Path, line: usize, col: usize, word: &str) -> Value {
    let span = crate::error::Span { line, col, file: 0 };
    obj(vec![
        ("range", range_of(file, span)),
        ("placeholder", text(word)),
    ])
}
