//! Completion: what may be written where the cursor is.
//!
//! While a line is being written the program seldom checks, so what is
//! known of names comes from the last analysis that did: its functions,
//! types and the locals of the function the cursor is in. What is typed
//! before the cursor says which of them fit:
//!
//! - after `x.`, the fields and methods of `x`'s type (a built-in type's
//!   too: `s.split`), or the functions of the package imported as `x`, or
//!   the variants and associated functions of the type `X`;
//! - after `with`, the capabilities;
//! - elsewhere, the locals declared above, the program's functions and
//!   types, and the keywords.
//!
//! A function that needs a capability the enclosing function does not have
//! is not offered (§6): it could not be called there.

use super::{Analysis, base, is_word, last_part, num, obj, text};
use crate::effects::{Effect, Effects};
use crate::json::Value;
use crate::typeck::{AdtKind, TProgram};

/// The kinds of the protocol's `CompletionItemKind`.
const METHOD: usize = 2;
const FUNCTION: usize = 3;
const FIELD: usize = 5;
const VARIABLE: usize = 6;
const MODULE: usize = 9;
const KEYWORD: usize = 14;
const ENUM_MEMBER: usize = 20;
const STRUCT: usize = 22;
const INTERFACE: usize = 8;

/// One thing that may be written.
pub(super) struct Candidate {
    label: String,
    kind: usize,
    /// Its signature or type.
    detail: String,
}

impl Candidate {
    fn new(label: impl Into<String>, kind: usize, detail: impl Into<String>) -> Candidate {
        Candidate {
            label: label.into(),
            kind,
            detail: detail.into(),
        }
    }

    pub(super) fn to_value(&self, rank: usize) -> Value {
        let mut members = vec![("label", text(&self.label)), ("kind", num(self.kind))];
        if !self.detail.is_empty() {
            members.push(("detail", text(&self.detail)));
        }
        // The order given here: nearer names first.
        members.push(("sortText", text(&format!("{rank:05}"))));
        obj(members)
    }
}

/// What may be written at `line` and `col` (1-based, `col` just after the
/// last character typed) of `source`, the text of the file `file` of the
/// analysis. `typed` is the last analysis that checked, if any.
pub(super) fn candidates(
    typed: Option<&Analysis>,
    file: Option<u32>,
    source: &str,
    line: usize,
    col: usize,
) -> Vec<Candidate> {
    let Some(text_line) = source.lines().nth(line.saturating_sub(1)) else {
        return Vec::new();
    };
    let before: Vec<char> = text_line.chars().take(col.saturating_sub(1)).collect();
    // The word being written, and what is before it.
    let start = before
        .iter()
        .rposition(|c| !is_word(*c))
        .map_or(0, |i| i + 1);
    let prefix: String = before[start..].iter().collect();
    let lead: String = before[..start].iter().collect();
    let program = typed.and_then(|a| a.program.as_ref().ok());
    let here = program
        .zip(file)
        .and_then(|(p, file)| enclosing(p, file, line));
    // The package the file is of, to offer its own methods that are not
    // `pub`: the enclosing function's, or any of the file's outside one.
    let home: Option<String> = program.zip(file).and_then(|(p, file)| {
        here.map(|f| &p.funcs[f])
            .or_else(|| p.funcs.iter().find(|f| f.span.file == file))
            .filter(|f| !f.prelude)
            .map(|f| f.package.clone())
    });
    let mut out = Vec::new();
    if let Some(receiver) = lead.strip_suffix('.') {
        let receiver: String = receiver
            .chars()
            .rev()
            .take_while(|c| is_word(*c))
            .collect::<Vec<char>>()
            .into_iter()
            .rev()
            .collect();
        if receiver.is_empty() || receiver.chars().all(|c| c.is_ascii_digit()) {
            return Vec::new();
        }
        if let Some(program) = program {
            members(
                program,
                here,
                home.as_deref(),
                source,
                &receiver,
                line,
                &mut out,
            );
        }
    } else if lead.trim_end().ends_with("with") || lead.trim_end().ends_with(',') && in_with(&lead)
    {
        for e in Effect::ALL {
            out.push(Candidate::new(e.name(), INTERFACE, "capability"));
        }
    } else {
        if let (Some(program), Some(f)) = (program, here) {
            locals(program, f, line, &mut out);
        }
        if let Some(program) = program {
            items(program, here, &mut out);
        }
        for alias in imports(source) {
            out.push(Candidate::new(alias.0, MODULE, alias.1));
        }
        // The compiler's own lists (SPEC §3): the keywords the lexer
        // keeps, then the words that start an item.
        let words = crate::lexer::KEYWORDS
            .iter()
            .chain(crate::parser::RESERVED.iter());
        for k in words {
            out.push(Candidate::new(*k, KEYWORD, ""));
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|c| c.label.starts_with(&prefix) && seen.insert((c.label.clone(), c.kind)));
    out
}

/// Whether the text before a `,` is a `with` list: `fn f() with Net, `.
fn in_with(lead: &str) -> bool {
    let Some(at) = lead.rfind(" with ") else {
        return false;
    };
    lead[at + 6..]
        .split(',')
        .all(|w| w.trim().chars().all(|c| c.is_alphanumeric()))
}

/// The function of file `file` the cursor on `line` is in: the last one
/// that starts above it, closures included.
pub(super) fn enclosing(program: &TProgram, file: u32, line: usize) -> Option<usize> {
    program
        .funcs
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            !f.prelude && f.span.file == file && f.span.line > 0 && f.span.line <= line
        })
        .max_by_key(|(_, f)| (f.span.line, f.span.col))
        .map(|(i, _)| i)
}

/// The capabilities function `f` may use: those its signature gives.
fn allowed(program: &TProgram, f: usize) -> Option<Effects> {
    let func = &program.funcs[f];
    // A closure has its function's: the last one above that is not one.
    let named = if func.closure {
        program.funcs[..f].iter().rev().find(|g| !g.closure)?
    } else {
        func
    };
    program
        .signatures
        .iter()
        .find(|s| s.name == base(&named.name))
        .map(|s| s.effects)
}

/// Whether a function that needs `needs` may be called in `here`.
fn callable(program: &TProgram, here: Option<usize>, needs: Effects) -> bool {
    match here.and_then(|f| allowed(program, f)) {
        Some(has) => needs.minus(has).is_empty(),
        None => true,
    }
}

/// Whether code of package `home` may call a method that only `hidden`'s
/// package may (SPEC §13.1): one that is not `pub` is offered in its own
/// package alone.
fn visible(home: Option<&str>, hidden: &Option<String>) -> bool {
    match hidden {
        None => true,
        Some(package) => home == Some(package.as_str()),
    }
}

/// The parameters and locals of function `f` declared above `line`, the
/// nearest first.
fn locals(program: &TProgram, f: usize, line: usize, out: &mut Vec<Candidate>) {
    let mut funcs = vec![f];
    // A closure sees its function's names too.
    if program.funcs[f].closure
        && let Some(outer) = program.funcs[..f].iter().rposition(|g| !g.closure)
    {
        funcs.push(outer);
    }
    for f in funcs {
        let func = &program.funcs[f];
        let mut found: Vec<(usize, Candidate)> = Vec::new();
        for (ix, (name, at, _)) in func.local_names.iter().enumerate() {
            let Some(name) = name else { continue };
            if at.line > line || name.starts_with('$') || name == "_" {
                continue;
            }
            let ty = match ix.checked_sub(func.params.len()) {
                None => func.params.get(ix),
                Some(n) => func.locals.get(n),
            };
            let detail = ty.map(|t| program.show_ty(*t)).unwrap_or_default();
            found.push((at.line, Candidate::new(name.clone(), VARIABLE, detail)));
        }
        found.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        out.extend(found.into_iter().map(|(_, c)| c));
    }
}

/// The program's own functions, its types and their variants.
fn items(program: &TProgram, here: Option<usize>, out: &mut Vec<Candidate>) {
    for sig in &program.signatures {
        // A package's (`std/http:get`) is reached through its name, and a
        // method through a value.
        if sig.name.contains([':', '.', ' ']) || !callable(program, here, sig.effects) {
            continue;
        }
        out.push(Candidate::new(&sig.name, FUNCTION, &sig.signature));
    }
    // The prelude's, after the program's own, and those the compiler
    // builds in (`print`, `assert`).
    for sig in &program.prelude_functions {
        if callable(program, here, sig.effects) {
            out.push(Candidate::new(&sig.name, FUNCTION, &sig.signature));
        }
    }
    for f in crate::typeck::builtin_functions() {
        if callable(program, here, f.effects) {
            out.push(Candidate::new(&f.name, FUNCTION, &f.call));
        }
    }
    for adt in &program.adts {
        let name = last_part(&adt.name);
        if adt.name.contains('/') || !name.starts_with(|c: char| c.is_ascii_uppercase()) {
            continue;
        }
        out.push(Candidate::new(name, STRUCT, ""));
        if let AdtKind::Enum { variants } = &adt.kind {
            for v in variants {
                out.push(Candidate::new(&v.name, ENUM_MEMBER, name));
            }
        }
    }
}

/// What may follow `receiver.`.
#[allow(clippy::too_many_arguments)]
fn members(
    program: &TProgram,
    here: Option<usize>,
    home: Option<&str>,
    source: &str,
    receiver: &str,
    line: usize,
    out: &mut Vec<Candidate>,
) {
    // A package: its public functions (`std/http.get`; `std/http:...` is
    // private) and types.
    if let Some((_, path)) = imports(source).into_iter().find(|(a, _)| a == receiver) {
        let prefix = format!("{path}.");
        for adt in &program.adts {
            if let Some(name) = adt.name.strip_prefix(&prefix) {
                out.push(Candidate::new(name, STRUCT, ""));
            }
        }
        for sig in &program.signatures {
            let Some(name) = sig.name.strip_prefix(&prefix) else {
                continue;
            };
            if name.contains(['.', ' ']) || !callable(program, here, sig.effects) {
                continue;
            }
            out.push(Candidate::new(name, FUNCTION, &sig.signature));
        }
        return;
    }
    // A type: its variants and its associated functions.
    if receiver.starts_with(|c: char| c.is_ascii_uppercase()) {
        for adt in program
            .adts
            .iter()
            .filter(|a| last_part(&a.name) == receiver)
        {
            if let AdtKind::Enum { variants } = &adt.kind {
                for v in variants {
                    out.push(Candidate::new(&v.name, ENUM_MEMBER, receiver));
                }
            }
        }
        methods(program, here, home, receiver, false, out);
        return;
    }
    // A value: the fields and methods of its type.
    let Some(ty) = here.and_then(|f| type_of(program, f, receiver, line)) else {
        return;
    };
    let shown = program.show_ty(ty);
    let type_name = last_part(base(&shown)).to_string();
    for adt in program
        .adts
        .iter()
        .filter(|a| last_part(&a.name) == type_name)
    {
        if let AdtKind::Struct { fields } = &adt.kind {
            for (name, ty) in fields {
                out.push(Candidate::new(name, FIELD, program.show_ty(*ty)));
            }
        }
    }
    // Its methods: a built-in type's, or those of the `impl`s for it.
    for m in program.methods_of(ty) {
        if callable(program, here, m.effects) && visible(home, &m.hidden) {
            let detail = m.signature.as_deref().unwrap_or(&m.call);
            out.push(Candidate::new(&m.name, METHOD, detail));
        }
    }
}

/// The methods of the type named `type_name` written in an `impl`: those
/// that take `self` when `on_value`, else the others.
fn methods(
    program: &TProgram,
    here: Option<usize>,
    home: Option<&str>,
    type_name: &str,
    on_value: bool,
    out: &mut Vec<Candidate>,
) {
    for sig in &program.signatures {
        // `Point.norm`, or a package's `std/http.Request.route`.
        let name = unqualified(&sig.name);
        let Some((ty, method)) = name.split_once('.') else {
            continue;
        };
        if ty != type_name
            || method.contains(' ')
            || !callable(program, here, sig.effects)
            || !visible(home, &sig.hidden)
        {
            continue;
        }
        let takes_self = sig.signature.contains("(self");
        if takes_self == on_value {
            out.push(Candidate::new(method, METHOD, &sig.signature));
        }
    }
}

/// The type of the local `name` of function `f` (or of the function a
/// closure is in), the one declared nearest above `line`.
pub(super) fn type_of(
    program: &TProgram,
    f: usize,
    name: &str,
    line: usize,
) -> Option<crate::types::Ty> {
    let mut funcs = vec![f];
    if program.funcs[f].closure
        && let Some(outer) = program.funcs[..f].iter().rposition(|g| !g.closure)
    {
        funcs.push(outer);
    }
    for f in funcs {
        let func = &program.funcs[f];
        let found = func
            .local_names
            .iter()
            .enumerate()
            .filter(|(_, (n, at, _))| n.as_deref() == Some(name) && at.line <= line)
            .max_by_key(|(_, (_, at, _))| (at.line, at.col));
        if let Some((ix, _)) = found {
            return match ix.checked_sub(func.params.len()) {
                None => func.params.get(ix).copied(),
                Some(n) => func.locals.get(n).copied(),
            };
        }
    }
    None
}

/// A name without the package it is of: `Request.route` of
/// `std/http.Request.route`.
pub(super) fn unqualified(name: &str) -> &str {
    match name.rfind('/') {
        Some(slash) => match name[slash..].find(['.', ':']) {
            Some(at) => &name[slash + at + 1..],
            None => name,
        },
        None => name,
    }
}

/// The packages a file imports, by the name it calls them: `http` for
/// `import "std/http"`, `web` for `import "std/http" as web`.
pub(super) fn imports(source: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in source.lines() {
        let Some(rest) = line.trim_start().strip_prefix("import ") else {
            continue;
        };
        let mut parts = rest.split('"');
        let (Some(""), Some(path)) = (parts.next(), parts.next()) else {
            continue;
        };
        let after = parts.next().unwrap_or_default().trim();
        let alias = match after.strip_prefix("as ") {
            Some(a) => a.trim().to_string(),
            None => path.rsplit('/').next().unwrap_or(path).to_string(),
        };
        out.push((alias, path.to_string()));
    }
    out
}
