//! `ayu lint`: built-in rules over the typed program (SPEC §12.3).
//!
//! | code  | rule              | finds                                         | fix                 |
//! |-------|-------------------|-----------------------------------------------|---------------------|
//! | L0001 | unused_variable   | a `let`, `var` or pattern binding never read  | rename it to `_x`   |
//! | L0002 | unused_parameter  | a parameter never read                        | rename it to `_x`   |
//! | L0003 | unused_function   | a private function nothing calls              |                     |
//! | L0004 | needless_var      | a `var` never assigned after its declaration  | `var` → `let`       |
//! | L0005 | unused_capability | a capability in `with` the body never uses    | drop it from `with` |
//! | L0006 | n_plus_one        | a `Net` call for each element of a collection |                     |
//! | L0007 | quadratic_loop    | linear work repeated in a loop                |                     |
//! | L0008 | http_no_body      | a body for a status that HTTP gives none      |                     |
//! | L0009 | unsafe_sql        | SQL made from text, around the template       |                     |
//! | L0010 | unread_field      | a struct's field that nothing reads           |                     |
//! | L0011 | timing_compare    | a signature or a secret compared with `==`    |                     |
//! | L0012 | empty_key         | a message signed with a key that is empty     |                     |
//! | L0013 | secret_in_source  | a `Secret` made of text written in the program |                     |
//! | L0014 | regex_pattern     | a pattern written in the program that `regex.compile` refuses |      |
//! | L0015 | sjis_encode       | `sjis.encode`, which a Mac's `〜` makes fail, without a map of what to write in its place | |
//! | L0016 | bytes_in_text     | a `Bytes` put in a string (`"${b}"`) that is not printed: its shown form `b"..."`, not its text | |
//! | L0017 | unused_value      | a statement that is only a value              |                     |
//! | L0018 | tuple_case        | a test's `case` that takes a tuple, whose parts have no names | |
//! | L0020 | hides_field       | a name bound in markup that `self` has too    |                     |
//! | L0021 | page_lets         | a page's function whose lets are all worked out at every change | |
//! | L0022 | no_unmount        | `ayu:mount` without `ayu:unmount`             |                     |
//! | L0023 | long_assign       | `x = x + v`, which `x += v` says (`xs[i]` too) | `x += v`          |
//! | L0024 | long_index        | `xs.at(i)` and `xs = xs.set(i, v)`, which `xs[i]` and `xs[i] = v` say | `xs[i]` |
//! | L0025 | long_with         | `p = p.with(x: v)`, which `p.x = v` says      | `p.x = v`           |
//!
//! The last two read performance from the code: capabilities show which
//! calls reach the network, and types show which operations walk a whole
//! list or copy a string.
//! A name starting with `_` is never reported as unused. `@allow(rule, ...)`
//! before a function turns rules off for it, and `[lint]` in `ayu.toml` sets a
//! rule's level: `unused_variable = "allow" | "warn" | "deny"`. Every rule
//! warns by default; `deny` makes `ayu lint` fail.
//!
//! `unread_field` is of a struct and not of a function, so it is turned off
//! only in `ayu.toml`.
//!
//! Only the main package's files are linted, not its dependencies or the
//! prelude. A generic function is linted through its instances, so one that
//! is never used is not linted at all.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::ast::{BinOp, ExprKind, Item};
use crate::effects::{Effect, Effects};
use crate::error::Span;
use crate::lexer::Tok;
use crate::parser::{ELEMENT_PUT, FIELD_PUT, INDEXED};
use crate::typeck::AdtKind;
use crate::typeck::{
    ArrayOp, Builtin, Callee, TExpr, TExprKind, TFunc, TPat, TProgram, for_each_child_ref,
};
use crate::types::{TyKind, Types};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Allow,
    Warn,
    Deny,
}

/// A rule: its code and name, `unused_variable`, written the same in
/// `@allow`, `ayu.toml` and reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    pub code: &'static str,
    pub name: &'static str,
}

pub const UNUSED_VARIABLE: Rule = Rule {
    code: "L0001",
    name: "unused_variable",
};
pub const UNUSED_PARAMETER: Rule = Rule {
    code: "L0002",
    name: "unused_parameter",
};
pub const UNUSED_FUNCTION: Rule = Rule {
    code: "L0003",
    name: "unused_function",
};
pub const NEEDLESS_VAR: Rule = Rule {
    code: "L0004",
    name: "needless_var",
};
pub const UNUSED_CAPABILITY: Rule = Rule {
    code: "L0005",
    name: "unused_capability",
};
pub const N_PLUS_ONE: Rule = Rule {
    code: "L0006",
    name: "n_plus_one",
};
pub const QUADRATIC_LOOP: Rule = Rule {
    code: "L0007",
    name: "quadratic_loop",
};
pub const HTTP_NO_BODY: Rule = Rule {
    code: "L0008",
    name: "http_no_body",
};
pub const UNSAFE_SQL: Rule = Rule {
    code: "L0009",
    name: "unsafe_sql",
};
pub const UNREAD_FIELD: Rule = Rule {
    code: "L0010",
    name: "unread_field",
};
pub const TIMING_COMPARE: Rule = Rule {
    code: "L0011",
    name: "timing_compare",
};
pub const EMPTY_KEY: Rule = Rule {
    code: "L0012",
    name: "empty_key",
};
pub const SECRET_IN_SOURCE: Rule = Rule {
    code: "L0013",
    name: "secret_in_source",
};
pub const REGEX_PATTERN: Rule = Rule {
    code: "L0014",
    name: "regex_pattern",
};
pub const SJIS_ENCODE: Rule = Rule {
    code: "L0015",
    name: "sjis_encode",
};
pub const BYTES_IN_TEXT: Rule = Rule {
    code: "L0016",
    name: "bytes_in_text",
};
pub const UNUSED_VALUE: Rule = Rule {
    code: "L0017",
    name: "unused_value",
};
pub const TUPLE_CASE: Rule = Rule {
    code: "L0018",
    name: "tuple_case",
};
pub const DERIVE_REPLACED: Rule = Rule {
    code: "L0019",
    name: "derive_replaced",
};
pub const HIDES_FIELD: Rule = Rule {
    code: "L0020",
    name: "hides_field",
};
pub const PAGE_LETS: Rule = Rule {
    code: "L0021",
    name: "page_lets",
};
pub const NO_UNMOUNT: Rule = Rule {
    code: "L0022",
    name: "no_unmount",
};
pub const LONG_ASSIGN: Rule = Rule {
    code: "L0023",
    name: "long_assign",
};
pub const LONG_INDEX: Rule = Rule {
    code: "L0024",
    name: "long_index",
};
pub const LONG_WITH: Rule = Rule {
    code: "L0025",
    name: "long_with",
};
pub const RULES: [Rule; 25] = [
    UNUSED_VARIABLE,
    UNUSED_PARAMETER,
    UNUSED_FUNCTION,
    NEEDLESS_VAR,
    UNUSED_CAPABILITY,
    N_PLUS_ONE,
    QUADRATIC_LOOP,
    HTTP_NO_BODY,
    UNSAFE_SQL,
    UNREAD_FIELD,
    TIMING_COMPARE,
    EMPTY_KEY,
    SECRET_IN_SOURCE,
    REGEX_PATTERN,
    SJIS_ENCODE,
    BYTES_IN_TEXT,
    UNUSED_VALUE,
    TUPLE_CASE,
    DERIVE_REPLACED,
    HIDES_FIELD,
    PAGE_LETS,
    NO_UNMOUNT,
    LONG_ASSIGN,
    LONG_INDEX,
    LONG_WITH,
];

/// A text edit: replace bytes `start..end` of `file` with `text`.
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    pub file: PathBuf,
    pub start: usize,
    pub end: usize,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct Finding {
    pub rule: Rule,
    pub level: Level,
    pub file: PathBuf,
    pub span: Span,
    pub message: String,
    /// What the fix does, and its edits; empty when there is none.
    pub fix: Option<(String, Vec<Edit>)>,
    /// For a performance rule, what a trace can measure of it.
    pub watch: Option<Watch>,
}

/// What a trace can measure of a performance finding: the calls of `callee`
/// made inside each call of `func` (function names without type arguments).
/// Without a `callee` (a host call), `func`'s own time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watch {
    pub func: String,
    pub callee: Option<String>,
}

/// A function's name without its type arguments, as traces name it.
fn base(name: &str) -> &str {
    name.split('[').next().unwrap_or(name)
}

/// The standard package `path` names, as `std/yaml`, if it names one. A
/// project's own directory `std` cannot be imported, so `std/...` is always
/// the standard package.
pub fn std_package(path: &Path) -> Option<&str> {
    let p = path.to_str()?;
    let name = p.strip_prefix("std/")?;
    (!name.is_empty() && !name.contains(['/', '.'])).then_some(p)
}

/// The program `path` names, loaded as [`lint`] loads it.
fn load_ast(path: &Path, files: &mut Vec<PathBuf>) -> Result<crate::ast::Program, String> {
    match std_package(path) {
        Some(std) => crate::package::load_text_into(&format!("import {std:?}\n"), files),
        None => crate::package::load(path, files),
    }
    .map_err(|e| crate::package::describe(files, &e))
}

/// Lints the program at `path`: a file or a directory, as `ayu check` loads
/// it, or a standard package by its import path (`std/yaml`), as the
/// compiler compiles it for a program that imports it. A standard package's
/// findings name its file in the compiler's source, `src/std/yaml/yaml.ayu`.
pub fn lint(path: &Path) -> Result<Vec<Finding>, String> {
    let mut files = Vec::new();
    let std = std_package(path);
    let prog = match std {
        Some(std) => crate::check_std(std, crate::Mode::Test, &mut files),
        None => crate::check_path(path, crate::Mode::Test, &mut files),
    }
    .map_err(|e| crate::package::describe(&files, &e))?;
    let mut sources = HashMap::new();
    let levels = match std {
        Some(std) => {
            // The package's own files, as built into the compiler.
            let name = &std["std/".len()..];
            for (file, text) in crate::package::std_files(std).unwrap_or_default() {
                let built_in = PathBuf::from(format!("<std>/{name}/{file}"));
                if let Some(i) = files.iter().position(|f| *f == built_in) {
                    files[i] = Path::new("src/std").join(name).join(file);
                    sources.insert(i, text.to_string());
                }
            }
            HashMap::new()
        }
        None => {
            for i in main_files(path, &files) {
                let text = crate::sources::read(&files[i])
                    .map_err(|e| format!("{}: {e}", files[i].display()))?;
                sources.insert(i, text);
            }
            levels(path)?
        }
    };
    let cx = Cx {
        prog: &prog,
        files: &files,
        sources: &sources,
        levels: &levels,
    };
    for f in &prog.funcs {
        if let Some(bad) = f
            .allow
            .iter()
            .find(|a| !RULES.iter().any(|r| r.name == a.as_str()))
        {
            let names: Vec<&str> = RULES.iter().map(|r| r.name).collect();
            return Err(format!(
                "{}:{}:{}: `@allow({bad})` names no lint rule; the rules are {}",
                files[f.span.file as usize].display(),
                f.span.line,
                f.span.col,
                names.join(", ")
            ));
        }
    }
    let mut out = Vec::new();
    cx.unused_functions(path, &mut out)?;
    cx.unread_fields(path, &mut out)?;
    cx.hidden_fields(path, &mut out)?;
    cx.page_lets(path, &mut out)?;
    cx.no_unmount(path, &mut out)?;
    cx.long_assigns(path, &mut out)?;
    for f in &prog.funcs {
        if f.prelude || !sources.contains_key(&(f.span.file as usize)) {
            continue;
        }
        cx.performance(f, &f.body, Loop::None, &mut out);
        cx.http(f, &mut out);
        cx.unsafe_sql(f, &mut out);
        cx.signatures(f, &mut out);
        cx.sjis_encodes(f, &mut out);
        cx.bytes_in_text(f, &mut out);
        cx.unused_values(f, &mut out);
        cx.long_indexes(f, &mut out);
        cx.long_withs(f, &mut out);
        cx.tuple_case(f, &mut out);
        cx.derive_replaced(f, &mut out);
        if f.closure {
            continue;
        }
        cx.locals(f, &mut out);
        cx.capabilities(f, &mut out);
    }
    // (Without the runtime, as in the site's playground, patterns are not
    // compiled, and not reported.)
    #[cfg(feature = "runner")]
    cx.regex_patterns(&mut out);
    // Instances of a generic function find the same things.
    let mut seen = HashSet::new();
    out.retain(|f: &Finding| {
        f.level != Level::Allow && seen.insert((f.rule.code, f.file.clone(), f.span))
    });
    out.sort_by(|a, b| (&a.file, a.span.line, a.span.col).cmp(&(&b.file, b.span.line, b.span.col)));
    Ok(out)
}

/// Applies the fixes of `findings`, file by file; returns how many.
pub fn fix(findings: &[Finding]) -> Result<usize, String> {
    let mut by_file: HashMap<&Path, Vec<&Edit>> = HashMap::new();
    let mut fixed = 0;
    for f in findings {
        if let Some((_, edits)) = &f.fix {
            fixed += 1;
            for e in edits {
                by_file.entry(&e.file).or_default().push(e);
            }
        }
    }
    for (file, mut edits) in by_file {
        let mut text =
            std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        // From the end, so earlier offsets stay right; overlapping edits
        // (two fixes of one spot) apply once.
        edits.sort_by_key(|e| std::cmp::Reverse((e.start, e.end)));
        let mut limit = usize::MAX;
        for e in edits {
            if e.end <= limit {
                text.replace_range(e.start..e.end, &e.text);
                limit = e.start;
            }
        }
        std::fs::write(file, text).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    Ok(fixed)
}

/// The findings as JSON: the diagnostic schema of SPEC §12, with each fix's
/// edits given by line and column (1-based, the end exclusive).
pub fn json(findings: &[Finding]) -> String {
    use crate::json::quote;
    let items: Vec<String> = findings
        .iter()
        .map(|f| {
            let fixes = match &f.fix {
                None => String::new(),
                Some((what, edits)) => {
                    let edits: Vec<String> = edits
                        .iter()
                        .map(|e| {
                            let src = std::fs::read_to_string(&e.file).unwrap_or_default();
                            let (l, c) = line_col(&src, e.start);
                            let (el, ec) = line_col(&src, e.end);
                            format!(
                                "{{\"line\":{l},\"col\":{c},\"end_line\":{el},\"end_col\":{ec},\"text\":{}}}",
                                quote(&e.text)
                            )
                        })
                        .collect();
                    format!(
                        "{{\"message\":{},\"edits\":[{}]}}",
                        quote(what),
                        edits.join(",")
                    )
                }
            };
            format!(
                "{{\"code\":{},\"rule\":{},\"severity\":{},\"file\":{},\"line\":{},\"col\":{},\"message\":{},\"fixes\":[{fixes}]}}",
                quote(f.rule.code),
                quote(f.rule.name),
                quote(match f.level {
                    Level::Deny => "error",
                    _ => "warning",
                }),
                quote(&f.file.display().to_string()),
                f.span.line,
                f.span.col,
                quote(&f.message),
            )
        })
        .collect();
    format!("{{\"diagnostics\":[{}]}}\n", items.join(","))
}

fn line_col(src: &str, at: usize) -> (usize, usize) {
    let before = &src[..at.min(src.len())];
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    (line, col)
}

struct Cx<'a> {
    prog: &'a TProgram,
    files: &'a [PathBuf],
    sources: &'a HashMap<usize, String>,
    levels: &'a HashMap<String, Level>,
}

impl Cx<'_> {
    fn finding(
        &self,
        f: &TFunc,
        rule: Rule,
        span: Span,
        message: String,
        fix: Option<(String, Vec<Edit>)>,
    ) -> Option<Finding> {
        if f.allow.iter().any(|a| a == rule.name) {
            return None;
        }
        Some(Finding {
            rule,
            level: self.levels.get(rule.name).copied().unwrap_or(Level::Warn),
            file: self.files[span.file as usize].clone(),
            span,
            message,
            fix,
            watch: None,
        })
    }

    fn source(&self, span: Span) -> Option<&str> {
        self.sources.get(&(span.file as usize)).map(String::as_str)
    }

    /// The edit renaming `name`, declared at `span`, to `_name`; or, for a
    /// field a struct pattern binds to its own name (`Order { note }`),
    /// leaving it out with `note: _`, as `_note` is no field.
    fn underscore(&self, span: Span, name: &str) -> Option<(String, Vec<Edit>)> {
        let src = self.source(span)?;
        let at = find_name(src, offset(src, span)?, name)?;
        if struct_shorthand(src, at, name) {
            return Some((
                format!("leave the field out with `{name}: _`"),
                vec![Edit {
                    file: self.files[span.file as usize].clone(),
                    start: at + name.len(),
                    end: at + name.len(),
                    text: ": _".into(),
                }],
            ));
        }
        Some((
            format!("rename it to '_{name}'"),
            vec![Edit {
                file: self.files[span.file as usize].clone(),
                start: at,
                end: at,
                text: "_".into(),
            }],
        ))
    }

    /// Unused variables and parameters, and `var`s never assigned.
    fn locals(&self, f: &TFunc, out: &mut Vec<Finding>) {
        let mut reads = vec![0usize; f.local_names.len()];
        let mut writes = vec![0usize; f.local_names.len()];
        let mut count = |e: &TExpr| match &e.kind {
            TExprKind::Local(i) | TExprKind::Move(i) => {
                if let Some(r) = reads.get_mut(*i as usize) {
                    *r += 1;
                }
            }
            TExprKind::SetLocal(i, _) => {
                if let Some(w) = writes.get_mut(*i as usize) {
                    *w += 1;
                }
            }
            _ => {}
        };
        for e in std::iter::once(&f.body).chain(f.requires.iter().chain(&f.ensures).map(|(_, c)| c))
        {
            each(e, &mut count);
        }
        // A stub's parameters are unused until it is written.
        let stub = self.prog.holes.iter().any(|h| f.name.starts_with(&h.func));
        // The function that checks a struct's `where` takes every field,
        // which its condition need not all read.
        let bare = f.name.rsplit_once(':').map_or(f.name.as_str(), |(_, n)| n);
        let invariant = bare.starts_with(&crate::ast::invariant_fn(""));
        for (i, (name, span, mutable)) in f.local_names.iter().enumerate() {
            let Some(name) = name else { continue };
            if name.starts_with(['_', '?']) || name == "result" {
                continue;
            }
            // Code the compiler writes (`derives`, desugarings) has no
            // declaration of its own in the source.
            let written = self
                .source(*span)
                .and_then(|src| find_name(src, offset(src, *span)?, name))
                .is_some();
            if !written {
                continue;
            }
            let param = i < f.params.len();
            if reads[i] == 0 {
                if param && (stub || f.method || invariant) {
                    continue;
                }
                let (rule, what) = if param {
                    (UNUSED_PARAMETER, "parameter")
                } else {
                    (UNUSED_VARIABLE, "variable")
                };
                let message = format!("{what} '{name}' is never used");
                out.extend(self.finding(f, rule, *span, message, self.underscore(*span, name)));
            } else if *mutable && writes[i] <= 1 {
                let fix = self.source(*span).and_then(|src| {
                    let at = find_name(src, offset(src, *span)?, name)?;
                    let var = src[..at].rfind("var")?;
                    src[var..at]
                        .trim_start_matches("var")
                        .trim()
                        .is_empty()
                        .then(|| {
                            (
                                "declare it with `let`".to_string(),
                                vec![Edit {
                                    file: self.files[span.file as usize].clone(),
                                    start: var,
                                    end: var + 3,
                                    text: "let".into(),
                                }],
                            )
                        })
                });
                let message =
                    format!("'{name}' is never assigned after its declaration; use `let`");
                out.extend(self.finding(f, NEEDLESS_VAR, *span, message, fix));
            }
        }
    }

    /// Capabilities in `with` that the body does not use.
    fn capabilities(&self, f: &TFunc, out: &mut Vec<Finding>) {
        let Some(used) = f.used_effects else { return };
        // `Log` is where logs are written, for every call below it, so it is
        // used even with no log in the body (SPEC §6.1).
        let unused = f.effects.minus(used).minus(Effects::one(Effect::Log));
        if unused.is_empty()
            || f.method
            || self.prog.holes.iter().any(|h| f.name.starts_with(&h.func))
        {
            return;
        }
        let fix = self.source(f.span).and_then(|src| {
            let start = offset(src, f.span)?;
            let end = offset(src, f.body.span).filter(|e| *e > start)?;
            let sig = &src[start..end];
            let with = own_clause(sig)?;
            // The names after `with`, up to what follows them.
            let list_start = with + 4;
            let rest = &sig[list_start..];
            let list_len = rest
                .find(|c: char| !(c.is_alphanumeric() || matches!(c, ',' | ' ' | '[' | ']')))
                .unwrap_or(rest.len());
            let list = rest[..list_len].trim_end();
            let kept: Vec<&str> = list
                .split(',')
                .map(str::trim)
                .filter(|c| !unused.iter().any(|u| u.name() == *c))
                .collect();
            let (from, text) = if kept.is_empty() {
                // Drop ` with ...` altogether.
                let from = sig[..with].trim_end().len();
                (from, String::new())
            } else {
                (with, format!("with {}", kept.join(", ")))
            };
            Some((
                if kept.is_empty() {
                    "drop the `with` clause".to_string()
                } else {
                    format!("change it to `with {}`", kept.join(", "))
                },
                vec![Edit {
                    file: self.files[f.span.file as usize].clone(),
                    start: start + from,
                    end: start + list_start + list.len(),
                    text,
                }],
            ))
        });
        let name = f.name.split('[').next().unwrap_or(&f.name);
        let message = format!(
            "'{name}' declares {unused} but never uses it; a function should ask only for what it needs"
        );
        out.extend(self.finding(f, UNUSED_CAPABILITY, f.span, message, fix));
    }

    /// Performance rules: `Net` calls made per element (N+1), and linear
    /// work inside loops. `in_loop` says which loop `e` is in.
    fn performance(&self, f: &TFunc, e: &TExpr, in_loop: Loop, out: &mut Vec<Finding>) {
        match &e.kind {
            TExprKind::While(cond, body) => {
                // `for` over a list, an array, a map or a range is a `while`
                // over compiler variables (`?i`, `?going`).
                let mut over = false;
                each(cond, &mut |c| {
                    if let TExprKind::Local(i) | TExprKind::Move(i) = c.kind {
                        over |= matches!(
                            f.local_names.get(i as usize),
                            Some((Some(n), _, _)) if n == "?i" || n == "?going"
                        );
                    }
                });
                let inner = if over || in_loop == Loop::For {
                    Loop::For
                } else {
                    Loop::While
                };
                self.performance(f, cond, inner, out);
                self.performance(f, body, inner, out);
                self.accumulated(f, body, out);
                return;
            }
            TExprKind::ForChan { chan, body, .. } => {
                self.performance(f, chan, in_loop, out);
                let inner = if in_loop == Loop::For {
                    Loop::For
                } else {
                    Loop::While
                };
                self.performance(f, body, inner, out);
                self.accumulated(f, body, out);
                return;
            }
            TExprKind::Call(callee, args) => {
                if let Some((rule, message, callee)) = self.call_cost(*callee, args, in_loop) {
                    out.extend(self.finding(f, rule, e.span, message, None).map(|mut x| {
                        x.watch = Some(Watch {
                            func: base(&f.name).to_string(),
                            callee: callee.map(|c| base(&self.prog.funcs[c].name).to_string()),
                        });
                        x
                    }));
                }
            }
            _ => {}
        }
        for_each_child_ref(e, &mut |c| self.performance(f, c, in_loop, out));
    }

    /// Linear work on what the loop itself makes longer: `body` is a loop's.
    /// A variable that is set to something made from itself (`xs = Cons(x,
    /// xs)`, `out = out.push(c)`) grows with the turns of the loop, so going
    /// through all of it on each turn takes quadratic time, whatever the
    /// loop is over. What is under a `return` runs once, and is left alone;
    /// and a variable the body also sets to something that is not made from
    /// itself (`var row = []` in the body, for a loop inside it to fill)
    /// starts again on each turn, so it does not grow with this loop.
    fn accumulated(&self, f: &TFunc, body: &TExpr, out: &mut Vec<Finding>) {
        let is = |e: &TExpr, i: u32| matches!(e.kind, TExprKind::Local(j) | TExprKind::Move(j) if j == i);
        let mut grown = Vec::new();
        let mut fresh = Vec::new();
        each(body, &mut |e| {
            if let TExprKind::SetLocal(i, v) = &e.kind {
                let mut itself = false;
                each(v, &mut |c| itself |= is(c, *i));
                if !itself {
                    fresh.push(*i);
                } else if !is(v, *i) && !grown.contains(i) {
                    grown.push(*i);
                }
            }
        });
        grown.retain(|i| !fresh.contains(i));
        if grown.is_empty() {
            return;
        }
        fn walk<'a>(e: &'a TExpr, found: &mut dyn FnMut(&'a TExpr)) {
            if matches!(e.kind, TExprKind::Return(_)) {
                return;
            }
            found(e);
            for_each_child_ref(e, &mut |c| walk(c, found));
        }
        walk(body, &mut |e| {
            let TExprKind::Call(Callee::Func(gi), args) = &e.kind else {
                return;
            };
            let g = &self.prog.funcs[*gi];
            let Some(&i) = grown
                .iter()
                .find(|i| g.prelude && args.first().is_some_and(|a| is(a, **i)))
            else {
                return;
            };
            let name = match f.local_names.get(i as usize) {
                Some((Some(n), _, _)) if !n.starts_with('?') => n.as_str(),
                _ => return,
            };
            let message = match base(&g.name) {
                "list_find" | "array_find" => format!(
                    "`find` walks '{name}', which this loop makes longer, so the loop takes quadratic time; keep what is looked for in a Map beside it (`seen.get(key)`)"
                ),
                "list_contains" | "array_contains" => format!(
                    "`contains` walks '{name}', which this loop makes longer, so the loop takes quadratic time; keep what is looked for in a Map beside it (`seen.get(key)`)"
                ),
                method @ ("list_filter" | "list_map" | "list_reverse" | "list_join"
                | "list_fold" | "list_to_array" | "list_zip" | "list_enumerate"
                | "array_filter" | "array_map" | "array_reverse" | "array_join"
                | "array_fold" | "array_to_list" | "array_zip" | "array_enumerate") => {
                    let method = method
                        .trim_start_matches("list_")
                        .trim_start_matches("array_");
                    format!(
                        "`{method}` goes through all of '{name}', which this loop makes longer, so the loop takes quadratic time; do it once after the loop, or keep what is needed in a Map"
                    )
                }
                "bytes_subbytes" | "bytes_to_list" => format!(
                    "this copies '{name}', which this loop makes longer, so the loop takes quadratic time; keep apart what may be cut off until it is known, or cut once after the loop"
                ),
                _ => return,
            };
            out.extend(
                self.finding(f, QUADRATIC_LOOP, e.span, message, None)
                    .map(|mut x| {
                        x.watch = Some(Watch {
                            func: base(&f.name).to_string(),
                            callee: Some(base(&g.name).to_string()),
                        });
                        x
                    }),
            );
        });
    }

    /// What a call costs, when a rule has something to say about it: the
    /// rule, its message, and the function whose calls a trace can count.
    fn call_cost(
        &self,
        callee: Callee,
        args: &[TExpr],
        in_loop: Loop,
    ) -> Option<(Rule, String, Option<usize>)> {
        let uses_net = |g: usize| self.prog.funcs[g].effects.contains(Effect::Net);
        match callee {
            Callee::Func(gi) => {
                let g = &self.prog.funcs[gi];
                let name = base(&g.name);
                if g.prelude {
                    // `xs.map(f)` and the like: its capabilities come from
                    // the function it is given, called once per element.
                    let given = args.iter().find_map(|a| match a.kind {
                        TExprKind::MakeClosure { func, .. } if uses_net(func) => Some(func),
                        _ => None,
                    });
                    if let Some(c) = given
                        && let Some((_, method)) = name.split_once('_')
                    {
                        return Some((
                            N_PLUS_ONE,
                            format!(
                                "`{method}` makes a network call for each element (N+1); fetch them in one request if the service allows it"
                            ),
                            Some(c),
                        ));
                    }
                    if in_loop == Loop::None {
                        return None;
                    }
                    let message = match name {
                        "list_get" => "`get(i)` on a List walks it from the head, so a loop of them takes quadratic time; iterate with `for x in xs`, or use an Array (`xs.to_array()`), whose `get` takes constant time",
                        "list_len" => "`len()` on a List walks all of it, on every iteration; compute it once before the loop, or use an Array",
                        "list_append" => "`append` copies the whole List, so appending in a loop takes quadratic time; add to the front with `Cons` and `reverse()` once at the end, or `push` to an Array",
                        _ => return None,
                    };
                    return Some((QUADRATIC_LOOP, message.to_string(), Some(gi)));
                }
                (uses_net(gi) && in_loop == Loop::For).then(|| {
                    (
                        N_PLUS_ONE,
                        format!(
                            "'{name}' uses Net and is called for each element of the loop (N+1); fetch them in one request if the service allows it"
                        ),
                        Some(gi),
                    )
                })
            }
            Callee::Builtin(b) => (b.effect() == Some(Effect::Net) && in_loop == Loop::For).then(|| {
                (
                    N_PLUS_ONE,
                    format!(
                        "`{}` makes a network call for each element of the loop (N+1); batch the work if you can",
                        b.name()
                    ),
                    None,
                )
            }),
            _ => None,
        }
    }

    /// `unsafe_sql`: each call of `db.unsafe_sql`, which makes SQL from text.
    /// It is the one way around the template, so every use of it is listed,
    /// and stays only with an `@allow` that says where the text comes from.
    fn unsafe_sql(&self, f: &TFunc, out: &mut Vec<Finding>) {
        each(&f.body, &mut |e| {
            let TExprKind::Call(Callee::Func(gi), _) = &e.kind else {
                return;
            };
            if base(&self.prog.funcs[*gi].name) != "std/db.unsafe_sql" {
                return;
            }
            let message = "`db.unsafe_sql` makes SQL from text, so nothing keeps a value in that text from being read as SQL: write the statement as a template (`t\"... ${value}\"`, with `db.ident(name)` for a name and a `db.Sql` in a hole for a part). If the text is made elsewhere (a migration's file), keep it with `@allow(unsafe_sql)` and say where it comes from".to_string();
            out.extend(self.finding(f, UNSAFE_SQL, e.span, message, None));
        });
    }

    /// `timing_compare` and `empty_key` (`std/hash`). An `Hmac` has no `==`,
    /// so that a signature is compared with `same`; its `bytes()` or `hex()`
    /// compared with `==` is the way around that. And a key that is written
    /// as no bytes signs for anyone.
    fn signatures<'f>(&self, f: &'f TFunc, out: &mut Vec<Finding>) {
        // What a variable that is set once holds: an argument is such a
        // variable, and so is a `let`.
        let mut set: HashMap<u32, Option<&TExpr>> = HashMap::new();
        each(&f.body, &mut |e| {
            if let TExprKind::SetLocal(v, value) = &e.kind {
                set.entry(*v)
                    .and_modify(|x| *x = None)
                    .or_insert(Some(value));
            }
        });
        fn held<'a>(set: &HashMap<u32, Option<&'a TExpr>>, mut e: &'a TExpr) -> Option<&'a TExpr> {
            for _ in 0..8 {
                match &e.kind {
                    TExprKind::Local(v) | TExprKind::Move(v) => {
                        e = set.get(v).copied().flatten()?
                    }
                    // (A method called on what is made in place.)
                    TExprKind::Block(_, Some(last)) => e = last,
                    _ => break,
                }
            }
            Some(e)
        }
        let held = |e: &'f TExpr| held(&set, e);
        let name_of = |e: &'f TExpr| match &held(e)?.kind {
            TExprKind::Call(Callee::Func(gi), _) => Some(base(&self.prog.funcs[*gi].name)),
            _ => None,
        };
        each(&f.body, &mut |e| {
            let (a, b) = match &e.kind {
                TExprKind::Binary(BinOp::Eq | BinOp::Ne, a, b) => (&**a, &**b),
                TExprKind::Call(Callee::Func(gi), args) => {
                    match (base(&self.prog.funcs[*gi].name), &args[..]) {
                        (name, [a, b]) if name.ends_with(".eq") => (a, b),
                        // A secret that is in the program is in its
                        // repository, its builds and its reviews. (A test
                        // makes its own.)
                        ("Secret.new", [value]) => {
                            let text =
                                |x: &TExpr| matches!(&x.kind, TExprKind::Str(s) if !s.is_empty());
                            let written = match held(value).map(|x| &x.kind) {
                                Some(TExprKind::Str(s)) => !s.is_empty(),
                                Some(TExprKind::ArrayOp(ArrayOp::FromString, s, _)) => {
                                    s.first().and_then(held).is_some_and(text)
                                }
                                _ => false,
                            };
                            if written && f.test.is_none() {
                                let message = "a secret written in the program: whoever reads the source, a build of it or its history has it, and changing it takes a release. Read it from the settings (`std/config`, a field that is a `Secret`). If it is no secret (an example's, a value everyone has), keep it with `@allow(secret_in_source)` and say so".to_string();
                                out.extend(self.finding(
                                    f,
                                    SECRET_IN_SOURCE,
                                    e.span,
                                    message,
                                    None,
                                ));
                            }
                            return;
                        }
                        ("std/hash.hmac_sha256", [key, _]) => {
                            let Some(TExprKind::Call(_, made)) = held(key).map(|k| &k.kind) else {
                                return;
                            };
                            let empty = name_of(key) == Some("Secret.new")
                                && match made.first().and_then(held).map(|x| &x.kind) {
                                    Some(TExprKind::ArrayOp(ArrayOp::New, _, _)) => true,
                                    Some(TExprKind::ArrayOp(ArrayOp::FromString, s, _)) => {
                                        matches!(s.first().map(|x| &x.kind), Some(TExprKind::Str(s)) if s.is_empty())
                                    }
                                    _ => false,
                                };
                            if empty {
                                let message = "the key is empty, so anyone can make this signature: a message signed with it is from no one in particular. Read the key from the settings as a `Secret` (`std/config`, which refuses one that is set to nothing)".to_string();
                                let at = held(key).map_or(key.span, |k| k.span);
                                out.extend(self.finding(f, EMPTY_KEY, at, message, None));
                            }
                            return;
                        }
                        _ => return,
                    }
                }
                _ => return,
            };
            // What a `Secret` held, compared as it is, or in a `Some` or a
            // text made with it.
            fn exposed<'a, 'b>(
                held: &dyn Fn(&'a TExpr) -> Option<&'a TExpr>,
                name_of: &dyn Fn(&'a TExpr) -> Option<&'b str>,
                e: &'a TExpr,
                depth: u32,
            ) -> bool {
                if name_of(e) == Some("Secret.expose") {
                    return true;
                }
                let Some(e) = held(e) else { return false };
                depth < 4
                    && match &e.kind {
                        TExprKind::StrOp(_, parts) => {
                            parts.iter().any(|p| exposed(held, name_of, p, depth + 1))
                        }
                        TExprKind::Binary(BinOp::Add, x, y) => {
                            exposed(held, name_of, x, depth + 1)
                                || exposed(held, name_of, y, depth + 1)
                        }
                        TExprKind::ToStr(x) => exposed(held, name_of, x, depth + 1),
                        TExprKind::Alloc { fields, .. } => {
                            fields.iter().any(|p| exposed(held, name_of, p, depth + 1))
                        }
                        _ => false,
                    }
            }
            for side in [a, b] {
                let how = match name_of(side) {
                    Some("std/hash:Hmac.bytes") => "bytes",
                    Some("std/hash:Hmac.hex") => "hex",
                    // (A test compares what it made itself.)
                    _ if f.test.is_none() && exposed(&held, &name_of, side, 0) => {
                        let message = "a secret compared with `==` or `!=`: the comparison stops at the first byte that differs, so how long it takes tells how much of a guess is right. `hash.same(secret.to_bytes(), given.to_bytes())` looks at every byte (`std/hash`)".to_string();
                        out.extend(self.finding(f, TIMING_COMPARE, e.span, message, None));
                        return;
                    }
                    _ => continue,
                };
                let message = format!(
                    "a signature compared with `==` or `!=`: the comparison stops at the first byte that differs, so how long it takes tells how much of a guess is right. `mac.same(signature)` looks at every byte{}",
                    if how == "hex" {
                        " (`hash.from_hex` reads one that came as hex digits)"
                    } else {
                        ""
                    }
                );
                out.extend(self.finding(f, TIMING_COMPARE, e.span, message, None));
                return;
            }
        });
    }

    /// `http_no_body`: what `std/http` is asked to send against HTTP. A
    /// response made with a body for a status that has none (the body is not
    /// sent), and one marked `as_is()` (it is, whatever HTTP says). A
    /// response that is both has both findings.
    fn http(&self, f: &TFunc, out: &mut Vec<Finding>) {
        each(&f.body, &mut |e| {
            let TExprKind::Call(Callee::Func(gi), args) = &e.kind else {
                return;
            };
            let message = match base(&self.prog.funcs[*gi].name) {
                "std/http:Response.as_is" => "`as_is()` sends the response as it is given, even with a body that HTTP gives its status none (RFC 9110): what reads it may take the body for the next response. If the server must answer so, keep it with `@allow(http_no_body)` and say why".to_string(),
                name @ ("std/http.text" | "std/http.html" | "std/http.json" | "std/http.bytes") => {
                    let Some(TExprKind::Int(status)) = args.first().map(|a| &a.kind) else {
                        return;
                    };
                    if !(*status < 200 || [204, 205, 304].contains(status)) {
                        return;
                    }
                    let made = name.rsplit('.').next().unwrap_or(name);
                    format!("a {status} has no body in HTTP (RFC 9110), so the one given to `http.{made}` is not sent (unless the response is marked `as_is()`); make the response with `http.empty({status})`")
                }
                _ => return,
            };
            out.extend(self.finding(f, HTTP_NO_BODY, e.span, message, None));
        });
    }

    /// `sjis_encode`: a call of `sjis.encode`, which is an error for a
    /// character that Shift_JIS does not have, and so for `〜` as a Mac
    /// types it (U+301C) and five more that Windows has another of. A text
    /// that people typed is written with `sjis.encode_replacing`, which says
    /// what to write in their place (`sjis.look_alikes()`); where an error
    /// is what is meant, `@allow(sjis_encode)` says so.
    fn sjis_encodes(&self, f: &TFunc, out: &mut Vec<Finding>) {
        each(&f.body, &mut |e| {
            if let TExprKind::Call(Callee::Func(gi), _) = &e.kind
                && base(&self.prog.funcs[*gi].name) == "std/sjis.encode"
            {
                let message = "`sjis.encode` fails on a character that Shift_JIS does not have, `〜` as a Mac types it among them: say what to write in its place with `sjis.encode_replacing(s, sjis.look_alikes())`, or `@allow(sjis_encode)` where the error is meant".to_string();
                out.extend(self.finding(f, SJIS_ENCODE, e.span, message, None));
            }
        });
    }

    /// `hides_field`: a name bound in markup (`fn(q) { ... }`, `$for q in ...`)
    /// and used there, which is also a field or a function of `self`: markup
    /// leaves out `self.`, so a reader may take the one for the other.
    fn hidden_fields(&self, path: &Path, out: &mut Vec<Finding>) -> Result<(), String> {
        for h in load_ast(path, &mut Vec::new())?.hides {
            if !self.sources.contains_key(&(h.span.file as usize)) {
                continue;
            }
            let (n, of, what) = (&h.name, &h.of, h.what);
            out.push(Finding {
                rule: HIDES_FIELD,
                level: self
                    .levels
                    .get(HIDES_FIELD.name)
                    .copied()
                    .unwrap_or(Level::Warn),
                file: self.files[h.span.file as usize].clone(),
                span: h.span,
                message: format!(
                    "`{n}` here is the name bound in this markup, not the {what} `{n}` of `{of}`: give it another name, or write `self.{n}` for the {what}"
                ),
                fix: None,
                watch: None,
            });
        }
        Ok(())
    }

    /// `page_lets`: a function of a web app's page whose lets are not kept from
    /// one change to the next (SPEC §10.4, "What a page works out first"),
    /// which a build says too, once it is made.
    fn page_lets(&self, path: &Path, out: &mut Vec<Finding>) -> Result<(), String> {
        let browser = |f: &PathBuf| f.ends_with("browser/browser.ayu");
        if !self.files.iter().any(browser) {
            return Ok(());
        }
        let items = load_ast(path, &mut Vec::new())?.items;
        for (f, why) in crate::parts::lets_redone(items) {
            if !self.sources.contains_key(&(why.span.file as usize))
                || f.allowed().any(|r| r == PAGE_LETS.name)
            {
                continue;
            }
            let level = self.levels.get(PAGE_LETS.name).copied();
            out.push(Finding {
                rule: PAGE_LETS,
                level: level.unwrap_or(Level::Warn),
                file: self.files[why.span.file as usize].clone(),
                span: why.span,
                message: format!(
                    "{} works out all its lets again at every change of the page: {}",
                    why.page, why.reason
                ),
                fix: None,
                watch: None,
            });
        }
        Ok(())
    }

    /// `no_unmount`: an element given to JavaScript (`ayu:mount`, SPEC §10.4)
    /// with nothing said to undo it when the element goes: a chart or a map
    /// goes on listening, and one is left at each time it is shown.
    fn no_unmount(&self, path: &Path, out: &mut Vec<Finding>) -> Result<(), String> {
        if !self.files.iter().any(|f| f.ends_with("js/js.ayu")) {
            return Ok(());
        }
        for item in load_ast(path, &mut Vec::new())?.items {
            let crate::ast::Item::Fn(mut f) = item else {
                continue;
            };
            if f.allowed().any(|r| r == NO_UNMOUNT.name) {
                continue;
            }
            f.body.walk_mut(&mut |e| {
                let Some(mount) = crate::js::never_undone(e) else {
                    return;
                };
                if !self.sources.contains_key(&(e.span.file as usize)) {
                    return;
                }
                let level = self.levels.get(NO_UNMOUNT.name).copied();
                out.push(Finding {
                    rule: NO_UNMOUNT,
                    level: level.unwrap_or(Level::Warn),
                    file: self.files[e.span.file as usize].clone(),
                    span: e.span,
                    message: format!(
                        "nothing undoes what `ayu:mount=${{{mount}}}` makes when the element goes: add `ayu:unmount=${{...}}`, a function that calls what the library has for it (`destroy()`, `remove()`), or `@allow(no_unmount)` where there is nothing to undo"
                    ),
                    fix: None,
                    watch: None,
                });
            });
        }
        Ok(())
    }

    /// `long_assign`: `x = x + v`, which is `x += v` (SPEC §5), and so for `-`,
    /// `*`, `/` and `%`, and for a place in `x`: `x[i] = x[i] + v`. The tree is
    /// the same for both, so the source tells them apart. `x = x - a - b` is
    /// `(x - a) - b`, whose left side is not `x`, and is left alone, as `x -= a -
    /// b` is another value; so is `x = x + a + b`, where `x += a + b` could
    /// overflow, or round, elsewhere; and so is `x[f()] = x[f()] + v`, which
    /// calls `f` twice.
    fn long_assigns(&self, path: &Path, out: &mut Vec<Finding>) -> Result<(), String> {
        for item in load_ast(path, &mut Vec::new())?.items {
            let crate::ast::Item::Fn(mut f) = item else {
                continue;
            };
            if !self.sources.contains_key(&(f.span.file as usize))
                || f.allowed().any(|r| r == LONG_ASSIGN.name)
            {
                continue;
            }
            f.body.walk_mut(&mut |e| {
                let span = e.span;
                let ExprKind::Assign(name, value) = &mut e.kind else {
                    return;
                };
                let mut value = &mut **value;
                while matches!(&value.kind, ExprKind::Method(_, m, _)
                    if m == ELEMENT_PUT || m.starts_with(FIELD_PUT))
                {
                    let ExprKind::Method(_, _, args) = &mut value.kind else {
                        return;
                    };
                    let Some(last) = args.last_mut() else {
                        return;
                    };
                    value = last;
                }
                let ExprKind::Binary(op, left, right) = &mut value.kind else {
                    return;
                };
                if !matches!(
                    op,
                    BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem
                ) || !reads_place(left, name)
                {
                    return;
                }
                let Some((place, start, end)) = self
                    .source(span)
                    .and_then(|src| long_assign(src, offset(src, span)?, op.symbol()))
                else {
                    return;
                };
                // `x += v` refuses a `v` that assigns `x`.
                let mut assigned = false;
                right.walk_mut(&mut |r| {
                    assigned |= matches!(&r.kind, ExprKind::Assign(x, _) if x == name);
                });
                if assigned {
                    return;
                }
                let op = op.symbol();
                let level = self.levels.get(LONG_ASSIGN.name).copied();
                out.push(Finding {
                    rule: LONG_ASSIGN,
                    level: level.unwrap_or(Level::Warn),
                    file: self.files[span.file as usize].clone(),
                    span,
                    message: format!("`{place} = {place} {op} ...` is `{place} {op}= ...`"),
                    fix: Some((
                        format!("write `{place} {op}= ...`"),
                        vec![Edit {
                            file: self.files[span.file as usize].clone(),
                            start,
                            end,
                            text: format!(" {op}="),
                        }],
                    )),
                    watch: None,
                });
            });
        }
        Ok(())
    }

    /// `tuple_case`: a test's `case` whose parameter is a tuple (`case "x"
    /// (p: (Int, String))`). The case reads on its own, away from the `each
    /// case` that made the value, so what each part is should be in its
    /// name: a struct's fields have one, `p.0` and `p.1` do not. Reported at
    /// the parameter, once for each case: what `crate::lower_cases` made of
    /// the case reads it as `CaseValue`.
    /// `derive_replaced`: a type's own function that is used in place of one a
    /// `derives` writes, and has another type than that one: it was likely
    /// written not knowing of the other, which a reader of the type (or of
    /// SPEC) expects to be there.
    fn derive_replaced(&self, f: &TFunc, out: &mut Vec<Finding>) {
        let base = base(&f.name);
        let Some(gave) = self
            .prog
            .gave_way
            .iter()
            .find(|g| g.name == base && g.package == f.package)
        else {
            return;
        };
        let (ty, method) = base.split_once('.').unwrap_or(("", base));
        let message = format!(
            "`{ty}.{method}` is a name a `derives` of `{ty}` writes too, as `{}`: this one is used in its place, and the derived one is not there. Give this one another name, or `@allow(derive_replaced)` if it is meant to replace it",
            gave.derived
        );
        out.extend(self.finding(f, DERIVE_REPLACED, f.span, message, None));
    }

    fn tuple_case(&self, f: &TFunc, out: &mut Vec<Finding>) {
        let Some(of) = f.case_of.as_deref() else {
            return;
        };
        if !of.body {
            return;
        }
        each(&f.body, &mut |e| {
            if let TExprKind::CaseValue = e.kind
                && let TyKind::Adt(adt, _) = self.prog.types.kind(e.ty)
                && self.prog.adts[*adt]
                    .name
                    .strip_prefix("Tuple")
                    .is_some_and(|n| n.parse::<usize>().is_ok())
            {
                let message = format!(
                    "case \"{}\" takes a tuple, `{}`, whose parts have no names: give it a struct, whose fields say what each value is",
                    of.case_name,
                    self.prog.show_ty(e.ty)
                );
                out.extend(self.finding(f, TUPLE_CASE, e.span, message, None));
            }
        });
    }

    /// `bytes_in_text`: a `Bytes` that is a hole of a string (`"${b}"`),
    /// where the string is not given straight to `print` or `eprint` (nor
    /// shown by a failed `assert_eq`, nor in a `Show`). The
    /// hole is its shown form, `b"..."` (SPEC §4), which looks enough like
    /// text to pass for it in a path, a header, a key or what is hashed.
    /// A hole is told from `b.to_string()` written out, which asks for the
    /// shown form, by its span: the call the hole makes is the span of the
    /// bytes themselves. A `Bytes` inside another value (`"${[b]}"`,
    /// `"${Some(b)}"`, a struct's field) is shown by that value's `Show`,
    /// and is not seen.
    fn bytes_in_text(&self, f: &TFunc, out: &mut Vec<Finding>) {
        fn go(cx: &Cx, f: &TFunc, e: &TExpr, printed: bool, out: &mut Vec<Finding>) {
            // What is printed, and the values a failed `assert_eq` shows.
            if matches!(
                e.kind,
                TExprKind::Call(
                    Callee::Builtin(Builtin::Print | Builtin::PrintStr | Builtin::Eprint),
                    _,
                ) | TExprKind::Assert { .. }
            ) {
                for_each_child_ref(e, &mut |c| go(cx, f, c, true, out));
                return;
            }
            if let TExprKind::Call(Callee::Func(gi), args) = &e.kind
                && let [b] = &args[..]
                && b.ty == Types::BYTES
                && b.span == e.span
                && base(&cx.prog.funcs[*gi].name).ends_with("to_string")
                && !printed
            {
                let message = "a `Bytes` in a string is its shown form, `b\"...\"`, and not the text it holds: take the text with `b.decode_utf8()`, hex digits with `hash.hex(b)`, or a short view for a log with `b.preview(n)`; write `b.to_string()` where the shown form is meant".to_string();
                out.extend(cx.finding(f, BYTES_IN_TEXT, e.span, message, None));
            }
            // What a string is made of keeps it printed: its parts joined
            // (`+`), and the chain a long one is kept in.
            let keeps = printed
                && matches!(
                    e.kind,
                    TExprKind::Binary(BinOp::Add, ..)
                        | TExprKind::Block(..)
                        | TExprKind::SetLocal(..)
                );
            for_each_child_ref(e, &mut |c| go(cx, f, c, keeps, out));
        }
        // A `Show`, written or derived, makes a shown form itself.
        if base(&f.name).ends_with(".to_string") {
            return;
        }
        go(self, f, &f.body, false, out);
    }

    /// `unused_value`: a statement that is a value and does nothing, as the
    /// second line of `let x = 10` / `  - 3`, which is a statement of its
    /// own (SPEC §3): a literal, a variable, or an operator on them.
    fn unused_values(&self, f: &TFunc, out: &mut Vec<Finding>) {
        fn pure(e: &TExpr) -> bool {
            match &e.kind {
                TExprKind::Int(_)
                | TExprKind::Float(_)
                | TExprKind::Char(_)
                | TExprKind::Bool(_)
                | TExprKind::Local(_) => true,
                TExprKind::Unary(_, x) => pure(x),
                TExprKind::Binary(_, a, b) => pure(a) && pure(b),
                _ => false,
            }
        }
        fn go(cx: &Cx, f: &TFunc, e: &TExpr, out: &mut Vec<Finding>) {
            if let TExprKind::Block(stmts, _) = &e.kind {
                for s in stmts {
                    if pure(s) {
                        let message = "this value is not used; if it goes on with the line before, end that line with the operator: a line that starts with one is a statement of its own (SPEC §3)".to_string();
                        out.extend(cx.finding(f, UNUSED_VALUE, s.span, message, None));
                    }
                }
            }
            for_each_child_ref(e, &mut |c| go(cx, f, c, out));
        }
        go(self, f, &f.body, out);
    }

    /// `long_index`: `xs.at(i)`, which is `xs[i]`, and `xs = xs.set(i, v)`,
    /// which is `xs[i] = v` (SPEC §5), of an `Array`, a `Slice` (only read) and
    /// `Bytes`: another type's `at` is a method of its own. The tree is the
    /// same for both, so the source tells them apart.
    fn long_indexes(&self, f: &TFunc, out: &mut Vec<Finding>) {
        let mut look = |e: &TExpr| {
            let reads = match &e.kind {
                TExprKind::ArrayOp(ArrayOp::Get(_) | ArrayOp::TakeAt(_), _, _) => true,
                TExprKind::Call(Callee::Func(g), _) => {
                    let g = &self.prog.funcs[*g];
                    g.prelude && base(&g.name) == "Slice.at"
                }
                _ => false,
            };
            // The `at` of a nested write (`src/nested_writes.rs`) has the span of
            // the `set`: its check has its own.
            let span = match &e.kind {
                TExprKind::ArrayOp(ArrayOp::TakeAt(site), _, _) if *site != 0 => {
                    self.prog.sites[*site as usize - 1].span
                }
                _ => e.span,
            };
            let found = self.source(span).and_then(|src| {
                let at = offset(src, span)?;
                if reads {
                    let edits = long_read(src, at)?;
                    return Some(("`.at(i)` is `[i]`".to_string(), "write `[i]`", edits));
                }
                let TExprKind::SetLocal(x, value) = &e.kind else {
                    return None;
                };
                // A `v` that reads `xs` is worked out in a block of its own, before.
                let mut set = &**value;
                while let TExprKind::Block(_, Some(last)) = &set.kind {
                    set = last;
                }
                if !matches!(set.kind, TExprKind::ArrayOp(ArrayOp::Set(_), ..)) {
                    return None;
                }
                // `xs[i] = v` refuses a `v` that assigns `xs`.
                let mut assigned = false;
                each(value, &mut |a| {
                    assigned |= matches!(&a.kind, TExprKind::SetLocal(y, _) if y == x)
                });
                let name = f.local_names.get(*x as usize)?.0.as_deref()?;
                if assigned {
                    return None;
                }
                let edits = long_write(src, at, name)?;
                // `xs = xs.set(i, v).set(j, w)` sets two: its `set` is the last.
                if offset(src, set.span)? + ".set(".len() != edits[0].1 {
                    return None;
                }
                let message = format!("`{name} = {name}.set(i, v)` is `{name}[i] = v`");
                Some((message, "write `[i] = v`", edits))
            });
            let Some((message, how, edits)) = found else {
                return;
            };
            let file = &self.files[span.file as usize];
            let edits = edits.into_iter().map(|(start, end, text)| Edit {
                file: file.clone(),
                start,
                end,
                text: text.into(),
            });
            let fix = Some((how.to_string(), edits.collect()));
            out.extend(self.finding(f, LONG_INDEX, span, message, fix));
        };
        each(&f.body, &mut look);
        for (_, clause) in f.requires.iter().chain(&f.ensures) {
            each(clause, &mut look);
        }
    }

    /// `long_with`: `p = p.with(x: v)`, which is `p.x = v` (SPEC §5). One of two
    /// fields is left alone: a `where` of the struct may hold only once both
    /// have changed. So is what `p.x = v` refuses: a `v` that assigns `p` or may
    /// ask the server.
    fn long_withs(&self, f: &TFunc, out: &mut Vec<Finding>) {
        each(&f.body, &mut |e| {
            let TExprKind::SetLocal(x, value) = &e.kind else {
                return;
            };
            let TExprKind::Call(Callee::Func(with), args) = &value.kind else {
                return;
            };
            let with = &self.prog.funcs[*with];
            let Some((_, field)) = with.name.split_once(".?with_") else {
                return;
            };
            let field = base(field);
            // With a `v` that asks the server, `with` is of a copy of `p`.
            if !matches!(args[0].kind, TExprKind::Local(y) | TExprKind::Move(y) if y == *x) {
                return;
            }
            let found = self.source(e.span).and_then(|src| {
                let name = f.local_names.get(*x as usize)?.0.as_deref()?;
                let edits = long_with(src, offset(src, e.span)?, name, field)?;
                Some((name, edits))
            });
            let Some((name, edits)) = found else {
                return;
            };
            let message = format!("`{name} = {name}.with({field}: ...)` is `{name}.{field} = ...`");
            let edits = edits.into_iter().map(|(start, end, text)| Edit {
                file: self.files[e.span.file as usize].clone(),
                start,
                end,
                text,
            });
            let fix = Some((format!("write `{name}.{field} = ...`"), edits.collect()));
            out.extend(self.finding(f, LONG_WITH, e.span, message, fix));
        });
    }

    /// `regex_pattern`: a pattern written in the program as a string, given
    /// to `regex.compile`, that it refuses. Each is compiled by `std/regex`
    /// itself, in a program made of them all, so what is reported is what
    /// `compile` would answer when the program runs, and the two never
    /// differ. A pattern made at run time (`"${x}+"`) is not looked at.
    #[cfg(feature = "runner")]
    fn regex_patterns(&self, out: &mut Vec<Finding>) {
        let mut found: Vec<(&TFunc, Span, &str)> = Vec::new();
        for f in &self.prog.funcs {
            if f.prelude || !self.sources.contains_key(&(f.span.file as usize)) {
                continue;
            }
            each(&f.body, &mut |e| {
                if let TExprKind::Call(Callee::Func(gi), args) = &e.kind
                    && base(&self.prog.funcs[*gi].name) == "std/regex.compile"
                    && let Some(TExprKind::Str(pattern)) = args.first().map(|a| &a.kind)
                {
                    found.push((f, e.span, pattern));
                }
            });
        }
        if found.is_empty() {
            return;
        }
        // Each pattern as its bytes, so that no character of it needs
        // escaping in the program's text.
        let mut src = String::from(
            "import \"std/regex\"\n\
             fn text(codes: Array[Int]) -> String {\n  var b = Bytes.new()\n  for c in codes {\n    b = b.push(c)\n  }\n  b.decode_utf8().unwrap_or(\"\")\n}\n\
             fn check(p: String) with Stdio = match regex.compile(p) {\n  Ok(_) => print(\"\")\n  Err(e) => print(\"${e}\")\n}\n\
             pub fn main() with Stdio {\n",
        );
        for (_, _, pattern) in &found {
            let codes: Vec<String> = pattern.bytes().map(|b| b.to_string()).collect();
            src.push_str(&format!("  check(text([{}]))\n", codes.join(", ")));
        }
        src.push_str("}\n");
        // A program the compiler cannot build or run reports nothing: the
        // rule is a help, and the error is not the program's.
        let Ok(wasm) = crate::compile(&src) else {
            return;
        };
        let Ok((_, host)) =
            crate::runtime::run_with(&wasm, "main", &[], crate::runtime::RunOptions::default())
        else {
            return;
        };
        let answers: Vec<&str> = host
            .output
            .iter()
            .filter_map(|v| match v {
                crate::runtime::Value::Str(s) => Some(s.as_str()),
                _ => None,
            })
            .collect();
        if answers.len() != found.len() {
            return;
        }
        for ((f, span, _), why) in found.iter().zip(answers) {
            let why = why.trim_end();
            if !why.is_empty() {
                let message =
                    format!("`regex.compile` refuses this pattern when the program runs: {why}");
                out.extend(self.finding(f, REGEX_PATTERN, *span, message, None));
            }
        }
    }

    /// Private functions that no other function calls.
    /// Fields of the main package's structs that nothing reads: no `x.field`
    /// in the program, its tests or its packages, and no code a `derives`
    /// writes (`Show`, `Eq`, `ToJson` read every field; `FromJson` reads
    /// none). A value is put in such a field and goes nowhere: a field a
    /// derived struct got from its source, which the function that takes
    /// the struct apart was not told of.
    fn unread_fields(&self, path: &Path, out: &mut Vec<Finding>) -> Result<(), String> {
        // Where each struct is declared. The files load in the same order
        // as they did for the typed program, so the spans name the same.
        let ast = load_ast(path, &mut Vec::new())?;
        // A derived struct's fields are written in its source (`struct Patch =
        // User omit(id)`), and the parser's tree has them filled in already.
        let is_derived = |decl: &crate::ast::StructDecl| {
            self.source(decl.span)
                .and_then(|src| {
                    let at = find_name(src, offset(src, decl.span)?, &decl.name)?;
                    let rest = src[at + decl.name.len()..].lines().next()?;
                    let rest = match rest.trim_start().strip_prefix('[') {
                        Some(generics) => generics.split_once(']')?.1,
                        None => rest,
                    };
                    Some(rest.trim_start().starts_with('='))
                })
                .unwrap_or(false)
        };
        // What the compiler writes and nothing calls does not read a field:
        // the function a `derives FromJson` names the type with (`shape`),
        // and a derived struct's `from` when the program never narrows to it.
        // Nor does its `read_json`, which names each field's type the same
        // way (`json.unread(fn(x: T) { x.f })`).
        let mut called = HashSet::new();
        for f in &self.prog.funcs {
            each(&f.body, &mut |e| {
                if let TExprKind::Call(Callee::Func(g), _) = &e.kind {
                    called.insert(*g);
                }
            });
        }
        let narrowing: HashSet<String> = ast
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Struct(decl) if is_derived(decl) => Some(format!("{}.from", decl.name)),
                _ => None,
            })
            .collect();
        // (struct, field index) of each read, and the structs that are made:
        // one that never is (the source of derived structs, and no more)
        // has no value in its fields to lose.
        let mut read = HashSet::new();
        let mut made = HashSet::new();
        for (fi, f) in self.prog.funcs.iter().enumerate() {
            if base(&f.name).contains(".shape")
                || base(&f.name).contains(".read_json")
                || narrowing.contains(base(&f.name)) && !called.contains(&fi)
            {
                continue;
            }
            let bodies = std::iter::once(&f.body)
                .chain(f.requires.iter().chain(&f.ensures).map(|(_, c)| c))
                .chain(&f.trusted);
            for body in bodies {
                each(body, &mut |e| {
                    if let TExprKind::Load { obj, offset, .. } = &e.kind
                        && let TyKind::Adt(adt, _) = self.prog.types.kind(obj.ty)
                    {
                        read.insert((*adt, (*offset / crate::typeck::SLOT) as usize));
                    }
                    if let TExprKind::Alloc { tag: None, .. } = &e.kind
                        && let TyKind::Adt(adt, _) = self.prog.types.kind(e.ty)
                    {
                        made.insert(*adt);
                    }
                    // `let Order { price, note: _ } = o` reads `price`.
                    if let TExprKind::Match { scrut, arms, .. } = &e.kind {
                        for arm in arms {
                            pattern_reads(&arm.pat, scrut.ty, &self.prog.types, &mut read);
                        }
                    }
                });
            }
        }
        // The structs of columns that `derives Table` and `derives Row` write, which
        // the program cannot change: no other struct can have their names.
        let columns: HashSet<String> = ast
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Struct(decl)
                    if decl
                        .derives
                        .iter()
                        .any(|(name, _)| name == "Table" || name == "Row") =>
                {
                    Some(crate::derive::columns_name(&decl.name))
                }
                _ => None,
            })
            .collect();
        for item in &ast.items {
            let Item::Struct(decl) = item else { continue };
            if columns.contains(&decl.name) {
                continue;
            }
            // Another package may read a `pub` struct's fields.
            if decl.public
                || !decl.package.is_empty()
                || !self.sources.contains_key(&(decl.span.file as usize))
                // Its fields say the table's columns, which statements use
                // through the struct of columns the derive writes.
                || decl.derives.iter().any(|(name, _)| name == "Table")
            {
                continue;
            }
            let Some((adt, fields)) = self.prog.adts.iter().enumerate().find_map(|(i, a)| match &a
                .kind
            {
                AdtKind::Struct { fields } if a.name == decl.name => Some((i, fields)),
                _ => None,
            }) else {
                continue;
            };
            if !made.contains(&adt) {
                continue;
            }
            // A row's field is read too where a query is a table of another one and its
            // column is used there.
            let column = crate::derive::columns_name(&decl.name);
            let column = match columns.contains(&column) {
                true => self.prog.adts.iter().position(|a| a.name == column),
                false => None,
            };
            let is_read = |i: usize| {
                read.contains(&(adt, i)) || column.is_some_and(|c| read.contains(&(c, i)))
            };
            let unread: Vec<&str> = fields
                .iter()
                .enumerate()
                .filter(|(i, (name, _))| !name.starts_with('_') && !is_read(*i))
                .map(|(_, (name, _))| name.as_str())
                .collect();
            // A derived struct's fields are not written in it, so they
            // are one finding, at the struct.
            let found: Vec<(Span, String)> = if is_derived(decl) {
                let message = match unread.as_slice() {
                    [] => None,
                    [name] => Some(format!(
                        "field '{name}' of '{}' is never read: it comes from the struct this one is derived from",
                        decl.name
                    )),
                    names => Some(format!(
                        "fields '{}' of '{}' are never read: they come from the struct this one is derived from",
                        names.join("', '"),
                        decl.name
                    )),
                };
                message.map(|m| (decl.span, m)).into_iter().collect()
            } else {
                unread
                    .iter()
                    .map(|name| {
                        let span = decl
                            .fields
                            .iter()
                            .find(|f| f.name == *name)
                            .map_or(decl.span, |f| f.span);
                        (
                            span,
                            format!("field '{name}' of '{}' is never read", decl.name),
                        )
                    })
                    .collect()
            };
            for (span, message) in found {
                out.push(Finding {
                    rule: UNREAD_FIELD,
                    level: self
                        .levels
                        .get(UNREAD_FIELD.name)
                        .copied()
                        .unwrap_or(Level::Warn),
                    file: self.files[span.file as usize].clone(),
                    span,
                    message,
                    fix: None,
                    watch: None,
                });
            }
        }
        Ok(())
    }

    fn unused_functions(&self, path: &Path, out: &mut Vec<Finding>) -> Result<(), String> {
        // A generic function is in the typed program only once something
        // instantiates it, which a package linted alone may not do: what
        // its body calls is read from the parser's tree, by name, in the
        // same file.
        let ast = load_ast(path, &mut Vec::new())?;
        let mut named: HashSet<(u32, String)> = HashSet::new();
        for item in &ast.items {
            let crate::ast::Item::Fn(decl) = item else {
                continue;
            };
            // A page's `<head>` is read by the build.
            if crate::head::gives_head(decl) {
                named.insert((decl.span.file, decl.name.clone()));
            }
            // What a `same as` names is what the function means: it is
            // used by the verifier and by `ayu test`, not by a build.
            for c in &decl.contracts {
                if c.kind == crate::ast::ContractKind::Same {
                    named.insert((decl.span.file, c.text.clone()));
                }
            }
            if decl.generics.is_empty() {
                continue;
            }
            let file = decl.span.file;
            let mut body = decl.body.clone();
            body.walk_mut(&mut |e| match &e.kind {
                crate::ast::ExprKind::Call(name, _)
                | crate::ast::ExprKind::Spawn(name, _)
                | crate::ast::ExprKind::Var(name) => {
                    named.insert((file, name.clone()));
                }
                _ => {}
            });
        }
        let mut called = BTreeSet::new();
        for (fi, f) in self.prog.funcs.iter().enumerate() {
            let mut note = |e: &TExpr| match &e.kind {
                TExprKind::Call(Callee::Func(g), _)
                | TExprKind::Spawn {
                    callee: Callee::Func(g),
                    ..
                }
                | TExprKind::MakeClosure { func: g, .. }
                    if *g != fi =>
                {
                    called.insert(*g);
                }
                _ => {}
            };
            // A contract calls too: `requires is_path(p)` runs `is_path`.
            let contracts = f.requires.iter().chain(&f.ensures).map(|(_, c)| c);
            for e in std::iter::once(&f.body).chain(contracts) {
                each(e, &mut note);
            }
        }
        for (fi, f) in self.prog.funcs.iter().enumerate() {
            let candidate = !f.export
                && !f.prelude
                && !f.closure
                && !f.method
                && !f.ready
                && f.test.is_none()
                && f.case_of.is_none()
                && !f.bench
                && f.name != "main"
                && !f.name.contains(['[', '.'])
                && self.sources.contains_key(&(f.span.file as usize));
            // The parser's tree names a package's function as its source
            // does (`texts_of`), the typed program with the package's path
            // (`std/http:texts_of`).
            let bare = f.name.rsplit_once(':').map_or(f.name.as_str(), |(_, n)| n);
            // A struct's invariants: called where one is built.
            let invariant = bare.starts_with(&crate::ast::invariant_fn(""));
            if candidate
                && !invariant
                && !called.contains(&fi)
                && !named.contains(&(f.span.file, bare.to_string()))
            {
                let message = format!("function '{}' is never called", f.name);
                out.extend(self.finding(f, UNUSED_FUNCTION, f.span, message, None));
            }
        }
        Ok(())
    }
}

/// The loop an expression is in: a `for` over a collection or a range, or
/// another loop (`while`, or `for` over a channel).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Loop {
    None,
    For,
    While,
}

/// The byte offset of `span` in `src`.
fn offset(src: &str, span: Span) -> Option<usize> {
    let line_start: usize = src
        .split_inclusive('\n')
        .take(span.line.checked_sub(1)?)
        .map(str::len)
        .sum();
    src[line_start..]
        .char_indices()
        .nth(span.col.checked_sub(1)?)
        .map(|(i, _)| line_start + i)
}

/// Whether `e` is the variable `name` or a place in it (`name[i]`, `name.x`)
/// whose indexes only read and compute, so once is the same as twice.
fn reads_place(e: &crate::ast::Expr, name: &str) -> bool {
    fn quiet(e: &crate::ast::Expr) -> bool {
        match &e.kind {
            ExprKind::Var(_) | ExprKind::Int(_) => true,
            ExprKind::Field(of, _) => quiet(of),
            ExprKind::Binary(_, a, b) => quiet(a) && quiet(b),
            ExprKind::Method(of, m, args) => m == INDEXED && quiet(of) && args.iter().all(quiet),
            _ => false,
        }
    }
    match &e.kind {
        ExprKind::Var(x) => x == name,
        ExprKind::Field(of, _) => reads_place(of, name),
        ExprKind::Method(of, m, args) => {
            m == INDEXED && reads_place(of, name) && args.iter().all(quiet)
        }
        _ => false,
    }
}

/// The `x` of `x = x + v`, which starts at `at` of `src`, and where ` = x +` is:
/// from the end of the first `x` to the end of the operator. `x` may be a place
/// (`xs[i]`). `None` where that is not what the source says: `x += v`, or a
/// comment between.
fn long_assign<'a>(src: &'a str, at: usize, op: &str) -> Option<(&'a str, usize, usize)> {
    let (place, rest) = src.get(at..)?.split_once('=')?;
    let place = place.trim_end();
    let rest = rest.trim_start().strip_prefix(place)?;
    let rest = rest.trim_start().strip_prefix(op)?;
    Some((place, at + place.len(), src.len() - rest.len()))
}

type Replaced = (usize, usize, &'static str);

/// What makes `xs[i]` of `xs.at(i)`, whose `.` is at `at` of `src`. `None`
/// where that is not what the source says (`xs[i]`, a `.` on a line of its
/// own), or where a `[` would not be an index of what is before it.
fn long_read(src: &str, at: usize) -> Option<Vec<Replaced>> {
    let before = src.get(..at)?;
    if !before.ends_with(|c: char| {
        c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | ')' | ']' | '?')
    }) || before
        .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .next()?
        .starts_with(|c: char| c.is_ascii_uppercase())
    {
        return None;
    }
    let inside = src.len() - src[at..].strip_prefix(".at(")?.len();
    let (_, end) = arguments(src, inside)?;
    Some(vec![(at, inside, "["), (end, end + 1, "]")])
}

/// What makes `xs[i] = v` of `xs = xs.set(i, v)`, which starts at `at` of `src`.
/// `None` where that is not what the source says, or it is not on the lines
/// that `xs[i] = v` would have: a line that ends after `(`, after `i,` or
/// before `)`.
fn long_write(src: &str, at: usize, name: &str) -> Option<Vec<Replaced>> {
    let rest = src.get(at..)?.strip_prefix(name)?;
    let start = src.len() - rest.len();
    let rest = rest.trim_start().strip_prefix('=')?;
    let rest = rest
        .trim_start()
        .strip_prefix(name)?
        .strip_prefix(".set(")?;
    let inside = src.len() - rest.len();
    let (commas, end) = arguments(src, inside)?;
    let [comma] = commas[..] else {
        return None;
    };
    let value = end - src[comma + 1..end].trim_start_matches(' ').len();
    if [inside, value]
        .iter()
        .any(|i| src[*i..].starts_with(['\n', '\r', '/']))
        || src[..end].ends_with([' ', '\n'])
    {
        return None;
    }
    Some(vec![
        (start, inside, "["),
        (comma, value, "] = "),
        (end, end + 1, ""),
    ])
}

/// What makes `p.x = v` of `p = p.with(x: v)`, which starts at `at` of `src`.
/// `None` where that is not what the source says, or the line ends after `(`,
/// after `x:` or before `)`.
fn long_with(src: &str, at: usize, name: &str, field: &str) -> Option<Vec<(usize, usize, String)>> {
    let rest = src.get(at..)?.strip_prefix(name)?;
    let start = src.len() - rest.len();
    let rest = rest.trim_start().strip_prefix('=')?;
    let rest = rest
        .trim_start()
        .strip_prefix(name)?
        .strip_prefix(".with(")?;
    let inside = src.len() - rest.len();
    let value = rest.strip_prefix(field)?.strip_prefix(':')?;
    let value = src.len() - value.trim_start_matches(' ').len();
    let (commas, end) = arguments(src, inside)?;
    // `p.x = v` refuses a `v` that assigns `p`.
    let tokens = crate::lexer::lex(&src[value..end]).ok()?;
    let text = |t: &crate::lexer::Token| &src[value + t.start..value + t.end];
    let assigns = tokens
        .split(|t| matches!(t.tok, Tok::Semi | Tok::LBrace | Tok::FatArrow))
        .filter(|line| line.first().is_some_and(|t| text(t) == name))
        .any(|line| {
            line.iter()
                .any(|t| matches!(t.tok, Tok::Assign | Tok::AssignOp(_)))
        });
    if !commas.is_empty()
        || assigns
        || src[value..].starts_with(['\n', '\r', '/'])
        || src[..end].ends_with([' ', '\n'])
    {
        return None;
    }
    Some(vec![
        (start, value, format!(".{field} = ")),
        (end, end + 1, String::new()),
    ])
}

/// The commas between the arguments that start at `from` of `src`, after the
/// `(`, and the `)` they end at.
fn arguments(src: &str, from: usize) -> Option<(Vec<usize>, usize)> {
    // In a hole of a string (`"${xs.at(i)}"`) what follows the `)` does not
    // lex on its own, so only up to each `)` in turn is lexed.
    for (i, _) in src[from..].match_indices(')') {
        let Ok(tokens) = crate::lexer::lex(&src[from..from + i]) else {
            continue;
        };
        let mut depth = 0i32;
        let mut commas = Vec::new();
        for t in &tokens {
            match t.tok {
                Tok::LParen | Tok::LBracket | Tok::LBrace => depth += 1,
                Tok::RParen | Tok::RBracket | Tok::RBrace => depth -= 1,
                Tok::Comma if depth == 0 => commas.push(from + t.start),
                _ => {}
            }
        }
        if depth == 0 {
            // The `)` may be a comment's.
            if src[from..from + i].contains("//") {
                return None;
            }
            return Some((commas, from + i));
        }
    }
    None
}

/// Where the identifier `name` first appears at or after `from`, on the
/// same line.
fn find_name(src: &str, from: usize, name: &str) -> Option<usize> {
    let line_end = src[from..].find('\n').map_or(src.len(), |n| from + n);
    let at = find_word(&src[from..line_end], name)?;
    Some(from + at)
}

/// Where the `with` of the function itself is in its signature `sig`: the last one in no
/// bracket. Those before it are of a type, of a parameter or of the result
/// (`fn f() -> fn(Int) -> Int with Stdio with Net`).
fn own_clause(sig: &str) -> Option<usize> {
    let mut depth = 0;
    let mut clause = None;
    for t in crate::lexer::lex(sig).ok()? {
        match t.tok {
            Tok::LParen | Tok::LBracket | Tok::LBrace => depth += 1,
            Tok::RParen | Tok::RBracket | Tok::RBrace => depth -= 1,
            Tok::With if depth == 0 => clause = Some(t.span),
            _ => {}
        }
    }
    offset(sig, clause?)
}

/// Where `word` appears in `s` as a whole identifier.
fn find_word(s: &str, word: &str) -> Option<usize> {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut from = 0;
    while let Some(i) = s[from..].find(word) {
        let at = from + i;
        let before = s[..at].chars().next_back();
        let after = s[at + word.len()..].chars().next();
        if !before.is_some_and(ident) && !after.is_some_and(ident) {
            return Some(at);
        }
        from = at + word.len();
    }
    None
}

/// Whether the binding `name` at byte `at` of `src` is a field of a struct
/// pattern written alone: inside `Name { ... }`, with no `:` after it.
fn struct_shorthand(src: &str, at: usize, name: &str) -> bool {
    let after = src[at + name.len()..].trim_start_matches([' ', '\t']);
    if !after.starts_with([',', '}', '\n', '\r', ';']) || src[..at].trim_end().ends_with(':') {
        return false;
    }
    // The bracket the binding is in.
    let mut depth = 0usize;
    for (i, c) in src[..at].char_indices().rev() {
        match c {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' if depth == 0 => return false,
            '{' if depth == 0 => {
                let before = src[..i].trim_end();
                let word = before
                    .rsplit(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .next()
                    .unwrap_or("");
                return word.starts_with(|c: char| c.is_ascii_uppercase());
            }
            '(' | '[' | '{' => depth -= 1,
            _ => {}
        }
    }
    false
}

/// The fields of the structs that pattern `p`, of type `ty`, takes apart, as
/// (struct, field index): those it binds or matches, but not those it
/// leaves out with `_` (`note: _`).
fn pattern_reads(
    p: &TPat,
    ty: crate::types::Ty,
    types: &Types,
    read: &mut HashSet<(usize, usize)>,
) {
    let TPat::Ctor { tag, fields } = p else {
        return;
    };
    let adt = match types.kind(ty) {
        TyKind::Adt(adt, _) => Some(*adt),
        _ => None,
    };
    for (i, (sub, fty)) in fields.iter().enumerate() {
        if let (None, Some(adt)) = (tag, adt)
            && !matches!(sub, TPat::Wild)
        {
            read.insert((adt, i));
        }
        pattern_reads(sub, *fty, types, read);
    }
}

fn each<'a>(e: &'a TExpr, f: &mut dyn FnMut(&'a TExpr)) {
    f(e);
    for_each_child_ref(e, &mut |c| each(c, f));
}

/// The files of the main package: the file given, or the `.ayu` files of the
/// directory given (not of the packages below it).
fn main_files(path: &Path, files: &[PathBuf]) -> Vec<usize> {
    let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let root = canon(path);
    files
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            let f = canon(f);
            f == root || f.parent() == Some(root.as_path())
        })
        .map(|(i, _)| i)
        .collect()
}

/// The levels set in the `[lint]` table of the project's `ayu.toml`, if any:
/// `rule = "level"` or `rule = { level = "level" }`.
fn levels(path: &Path) -> Result<HashMap<String, Level>, String> {
    let dir = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent()
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
    };
    let mut out = HashMap::new();
    let Ok(toml) = std::fs::read_to_string(dir.join("ayu.toml")) else {
        return Ok(out);
    };
    let mut in_lint = false;
    for (n, line) in toml.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') {
            in_lint = line == "[lint]";
            continue;
        }
        let Some((key, value)) = line.split_once('=').filter(|_| in_lint) else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        let value = value
            .strip_prefix('{')
            .and_then(|v| v.split_once("level"))
            .and_then(|(_, v)| v.trim_start().strip_prefix('='))
            .unwrap_or(value);
        let level = match value
            .trim()
            .trim_matches(['"', '}', ' ', ','])
            .split('"')
            .next()
        {
            Some("allow") => Level::Allow,
            Some("warn") => Level::Warn,
            Some("deny") => Level::Deny,
            _ => {
                return Err(format!(
                    "ayu.toml:{}: a lint level is \"allow\", \"warn\" or \"deny\"",
                    n + 1
                ));
            }
        };
        // `unused-variable` is `unused_variable`, as older versions printed it.
        let key = key.replace('-', "_");
        if !RULES.iter().any(|r| r.name == key) {
            // Rules of later versions and plugins: not an error.
            continue;
        }
        out.insert(key, level);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_words() {
        assert_eq!(find_word("fn f() with Stdio, Net", "with"), Some(7));
        assert_eq!(find_word("withdraw with", "with"), Some(9));
        assert_eq!(find_word("x_with", "with"), None);
    }
}
