//! Semantic tokens: what each name of a file is, for an editor to colour by
//! what the compiler knows rather than by how the text looks. A parameter
//! and a local, a field and a method, a capability and a type look alike to
//! a grammar; the last analysis that checked tells them apart.

use std::collections::HashSet;

use super::complete::{enclosing, imports};
use super::{Analysis, last_part, num, obj, text};
use crate::effects::Effect;
use crate::json::Value;
use crate::lexer::Tok;
use crate::typeck::AdtKind;

/// The token types, in the order of the legend: a token's type is its index.
const TYPES: &[&str] = &[
    "namespace",
    "type",
    "enumMember",
    "interface",
    "function",
    "method",
    "property",
    "parameter",
    "variable",
];
const NAMESPACE: usize = 0;
const TYPE: usize = 1;
const ENUM_MEMBER: usize = 2;
const INTERFACE: usize = 3;
const FUNCTION: usize = 4;
const METHOD: usize = 5;
const PROPERTY: usize = 6;
const PARAMETER: usize = 7;
const VARIABLE: usize = 8;

/// The types the compiler has without a declaration.
const BUILT_IN: &[&str] = &[
    "Int", "Float", "Float32", "Bool", "String", "Char", "Bytes", "Unit", "List", "Array", "Map",
    "Range", "Chan", "Task", "Option", "Result", "Self",
];

/// The modifiers: `declaration` where a name is declared.
const MODIFIERS: &[&str] = &["declaration"];

/// The legend the server gives in its capabilities.
pub(super) fn legend() -> Value {
    obj(vec![
        (
            "tokenTypes",
            Value::Arr(TYPES.iter().map(|t| text(t)).collect()),
        ),
        (
            "tokenModifiers",
            Value::Arr(MODIFIERS.iter().map(|t| text(t)).collect()),
        ),
    ])
}

/// The tokens of `source`, the text of file `file` of the analysis, in the
/// protocol's encoding: five numbers a token, each place relative to the
/// last.
pub(super) fn tokens(typed: Option<&Analysis>, file: Option<u32>, source: &str) -> Value {
    let Ok(tokens) = crate::lexer::lex(source) else {
        return obj(vec![("data", Value::Arr(Vec::new()))]);
    };
    let program = typed.and_then(|a| a.program.as_ref().ok());
    let variants: HashSet<&str> = program
        .iter()
        .flat_map(|p| &p.adts)
        .filter_map(|a| match &a.kind {
            AdtKind::Enum { variants } => Some(variants),
            _ => None,
        })
        .flatten()
        .map(|v| last_part(&v.name))
        .collect();
    // A type's name wins over a variant's: `Int` is a type even where
    // an enum has a variant called so.
    let types: HashSet<&str> = program
        .iter()
        .flat_map(|p| &p.adts)
        .map(|a| last_part(&a.name))
        .chain(BUILT_IN.iter().copied())
        .collect();
    let packages: HashSet<String> = imports(source).into_iter().map(|(a, _)| a).collect();
    // Where each line starts, in bytes.
    let mut starts = vec![0];
    starts.extend(source.match_indices('\n').map(|(i, _)| i + 1));
    let mut data = Vec::new();
    let (mut last_line, mut last_col) = (0, 0);
    for (i, t) in tokens.iter().enumerate() {
        let prev = i.checked_sub(1).map(|p| &tokens[p].tok);
        let next = tokens.get(i + 1).map(|t| &t.tok);
        let after_dot = matches!(prev, Some(Tok::Dot));
        // What the dot is after: a package or a type has functions, a value
        // methods and fields.
        let of_value = after_dot
            && match i.checked_sub(2).map(|p| &tokens[p].tok) {
                Some(Tok::Upper(_)) => false,
                Some(Tok::Lower(w)) => !packages.contains(w),
                _ => true,
            };
        let called = matches!(next, Some(Tok::LParen));
        let declared = matches!(prev, Some(Tok::Fn | Tok::Let | Tok::Var));
        let kind = match &t.tok {
            Tok::Upper(w) => {
                if Effect::from_name(w).is_some() {
                    INTERFACE
                } else if variants.contains(w.as_str()) && !types.contains(w.as_str()) {
                    ENUM_MEMBER
                } else {
                    TYPE
                }
            }
            Tok::Lower(w) => {
                if !after_dot && packages.contains(w) && matches!(next, Some(Tok::Dot)) {
                    NAMESPACE
                } else if of_value && called {
                    METHOD
                } else if of_value {
                    PROPERTY
                } else if called || after_dot || matches!(prev, Some(Tok::Fn)) {
                    FUNCTION
                } else {
                    match program.zip(file).and_then(|(p, f)| {
                        let at = enclosing(p, f, t.span.line)?;
                        let func = &p.funcs[at];
                        let ix = func
                            .local_names
                            .iter()
                            .position(|(n, _, _)| n.as_deref() == Some(w.as_str()))?;
                        Some(ix < func.params.len())
                    }) {
                        Some(true) => PARAMETER,
                        Some(false) => VARIABLE,
                        None if w == "self" => PARAMETER,
                        None => continue,
                    }
                }
            }
            _ => continue,
        };
        let line = t.span.line.saturating_sub(1);
        let Some(&line_start) = starts.get(line) else {
            continue;
        };
        let units =
            |from: usize, to: usize| source.get(from..to).map_or(0, |s| s.encode_utf16().count());
        let col = units(line_start, t.start);
        let length = units(t.start, t.end);
        let (delta_line, delta_col) = if line == last_line {
            (0, col - last_col)
        } else {
            (line - last_line, col)
        };
        data.extend([
            num(delta_line),
            num(delta_col),
            num(length),
            num(kind),
            num(usize::from(declared)),
        ]);
        (last_line, last_col) = (line, col);
    }
    obj(vec![("data", Value::Arr(data))])
}
