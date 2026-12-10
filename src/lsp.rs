//! `ayu lsp`: a language server, the Language Server Protocol over stdio
//! (SPEC §12.6). It answers from what `ayu check` and `ayu lint` know, so an
//! editor and an agent see the same errors the compiler gives:
//!
//! - diagnostics for a file when it is opened, changed or saved: the
//!   compiler's error, or the linter's findings when there is none;
//! - where a name is defined, and where it is used;
//! - what a function's signature is, with its capabilities and contracts;
//! - the items of a file, and of the program it belongs to.
//!
//! A file is checked as it is on disk: what an editor has not saved yet is
//! not seen (the loader reads files, and packages around them).

use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use crate::ast::{Item, Program};
use crate::error::{CompileError, Span};
use crate::json::Value;
use crate::typeck::{Callee, TExpr, TExprKind, TProgram, for_each_child_ref};

/// Serves requests from `input` until it ends or the client says `exit`.
pub fn serve(mut input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
    let mut server = Server::default();
    while let Some(message) = read_message(&mut input)? {
        for reply in server.handle(&message) {
            write!(output, "Content-Length: {}\r\n\r\n{reply}", reply.len())?;
            output.flush()?;
        }
        if server.exited {
            break;
        }
    }
    Ok(())
}

/// One message: headers, a blank line, and `Content-Length` bytes of JSON.
/// `None` at the end of the input.
fn read_message(input: &mut impl BufRead) -> std::io::Result<Option<String>> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let Some(length) = length else {
        return Ok(Some(String::new()));
    };
    let mut body = vec![0; length];
    input.read_exact(&mut body)?;
    Ok(Some(String::from_utf8_lossy(&body).into_owned()))
}

fn obj(members: Vec<(&str, Value)>) -> Value {
    Value::Obj(
        members
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    )
}

fn text(s: &str) -> Value {
    Value::Str(s.to_string())
}

fn num(n: usize) -> Value {
    Value::Num(n as f64)
}

/// What the server knows of one program: its source files, the typed
/// program or the error that stopped the check, and the tree as parsed.
struct Analysis {
    /// What was checked: a file, or the directory of its package.
    target: PathBuf,
    files: Vec<PathBuf>,
    program: Result<TProgram, CompileError>,
    tree: Option<Program>,
    tree_files: Vec<PathBuf>,
}

#[derive(Default)]
struct Server {
    exited: bool,
    /// Bumped by every change to a file: an analysis is of one generation.
    generation: u64,
    cached: Option<(u64, Analysis)>,
    /// The files diagnostics were last sent for, to clear them later.
    reported: HashSet<PathBuf>,
}

impl Server {
    /// The replies and notifications a message gives rise to, as JSON.
    fn handle(&mut self, message: &str) -> Vec<String> {
        let Ok(request) = crate::json::parse(message) else {
            return Vec::new();
        };
        let method = request
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let id = request.get("id");
        let params = request.get("params").cloned().unwrap_or(Value::Null);
        let reply = |result: Value| -> Vec<String> {
            match id {
                Some(id) => vec![
                    obj(vec![
                        ("jsonrpc", text("2.0")),
                        ("id", id.clone()),
                        ("result", result),
                    ])
                    .render(),
                ],
                None => Vec::new(),
            }
        };
        match method {
            "initialize" => reply(capabilities()),
            "shutdown" => reply(Value::Null),
            "exit" => {
                self.exited = true;
                Vec::new()
            }
            "textDocument/didOpen" | "textDocument/didChange" | "textDocument/didSave" => {
                self.generation += 1;
                match document(&params) {
                    Some(path) => self.diagnose(&path),
                    None => Vec::new(),
                }
            }
            "textDocument/didClose" => Vec::new(),
            "textDocument/definition" => reply(self.definition(&params)),
            "textDocument/references" => reply(self.references(&params)),
            "textDocument/hover" => reply(self.hover(&params)),
            "textDocument/documentSymbol" => reply(self.document_symbols(&params)),
            "workspace/symbol" => reply(self.workspace_symbols(&params)),
            _ => match id {
                // A request this server does not answer; a notification is ignored.
                Some(id) => vec![
                    obj(vec![
                        ("jsonrpc", text("2.0")),
                        ("id", id.clone()),
                        (
                            "error",
                            obj(vec![
                                ("code", Value::Num(-32601.0)),
                                ("message", text(&format!("{method} is not answered"))),
                            ]),
                        ),
                    ])
                    .render(),
                ],
                None => Vec::new(),
            },
        }
    }

    /// The analysis of the program `path` is in, made once a generation.
    fn analysis(&mut self, path: &Path) -> &Analysis {
        let target = program_of(path);
        let fresh = matches!(&self.cached, Some((g, a)) if *g == self.generation && a.target == target);
        if !fresh {
            let mut files = Vec::new();
            let program = crate::check_path(&target, crate::Mode::Test, &mut files);
            let mut tree_files = Vec::new();
            let tree = crate::package::load(&target, &mut tree_files).ok();
            self.cached = Some((
                self.generation,
                Analysis {
                    target,
                    files,
                    program,
                    tree,
                    tree_files,
                },
            ));
        }
        &self.cached.as_ref().expect("just set").1
    }

    /// `publishDiagnostics` for `path`, and for the file an error is in if
    /// it is another: the compiler's error, or the linter's findings.
    fn diagnose(&mut self, path: &Path) -> Vec<String> {
        let analysis = self.analysis(path);
        let mut found: Vec<(PathBuf, Value)> = Vec::new();
        match &analysis.program {
            Err(e) => {
                let file = analysis
                    .files
                    .get(e.span.file as usize)
                    .filter(|_| e.span.line > 0)
                    .cloned()
                    .unwrap_or_else(|| path.to_path_buf());
                found.push((
                    file.clone(),
                    diagnostic(&file, e.span, 1, "ayu", None, &e.message),
                ));
            }
            Ok(_) => {
                for f in crate::lint::lint(&analysis.target).unwrap_or_default() {
                    let severity = match f.level {
                        crate::lint::Level::Deny => 1,
                        _ => 2,
                    };
                    found.push((
                        f.file.clone(),
                        diagnostic(
                            &f.file,
                            f.span,
                            severity,
                            "ayu lint",
                            Some(f.rule.code),
                            &f.message,
                        ),
                    ));
                }
            }
        }
        // Every file that has findings, the file asked about, and those
        // that had findings before and have none now.
        let mut files: Vec<PathBuf> = vec![same(path)];
        for (file, _) in &found {
            let file = same(file);
            if on_disk(&file) && !files.contains(&file) {
                files.push(file);
            }
        }
        for old in &self.reported {
            if !files.contains(old) {
                files.push(old.clone());
            }
        }
        self.reported = files
            .iter()
            .filter(|f| found.iter().any(|(at, _)| same(at) == **f))
            .cloned()
            .collect();
        files
            .iter()
            .map(|file| {
                let list: Vec<Value> = found
                    .iter()
                    .filter(|(at, _)| same(at) == *file)
                    .map(|(_, d)| d.clone())
                    .collect();
                obj(vec![
                    ("jsonrpc", text("2.0")),
                    ("method", text("textDocument/publishDiagnostics")),
                    (
                        "params",
                        obj(vec![
                            ("uri", text(&uri_of(file))),
                            ("diagnostics", Value::Arr(list)),
                        ]),
                    ),
                ])
                .render()
            })
            .collect()
    }

    /// The definitions the name at the position stands for.
    fn definition(&mut self, params: &Value) -> Value {
        let Some((path, line, col)) = position(params) else {
            return Value::Null;
        };
        let analysis = self.analysis(&path);
        let found = analysis.definitions(&path, line, col);
        Value::Arr(
            found
                .iter()
                .filter_map(|span| analysis.location(*span))
                .collect(),
        )
    }

    /// Every use of what the name at the position stands for.
    fn references(&mut self, params: &Value) -> Value {
        let Some((path, line, col)) = position(params) else {
            return Value::Null;
        };
        let declared = params
            .get("context")
            .and_then(|c| c.get("includeDeclaration"))
            .is_none_or(|v| matches!(v, Value::Bool(true)));
        let analysis = self.analysis(&path);
        let definitions = analysis.definitions(&path, line, col);
        let mut spans: Vec<Span> = Vec::new();
        if declared {
            spans.extend(&definitions);
        }
        for d in &definitions {
            spans.extend(analysis.uses(*d));
        }
        // What the typed program does not point at (a type, a variant) is
        // found by its name, as a whole word outside comments.
        if let Some((_, word)) = word_at(&path, line, col)
            && definitions.iter().any(|d| analysis.is_item(*d, &word))
        {
            spans.extend(analysis.words(&word));
        }
        let mut seen = HashSet::new();
        Value::Arr(
            spans
                .into_iter()
                .filter(|s| seen.insert((s.file, s.line, s.col)))
                .filter_map(|s| analysis.location(s))
                .collect(),
        )
    }

    /// What the name at the position is: a function's signature, with its
    /// capabilities and contracts, or the line that declares it.
    fn hover(&mut self, params: &Value) -> Value {
        let Some((path, line, col)) = position(params) else {
            return Value::Null;
        };
        let analysis = self.analysis(&path);
        let mut shown: Vec<String> = Vec::new();
        for span in analysis.definitions(&path, line, col) {
            let said = analysis.describe(span);
            if !said.is_empty() && !shown.contains(&said) {
                shown.push(said);
            }
        }
        if shown.is_empty() {
            return Value::Null;
        }
        obj(vec![(
            "contents",
            obj(vec![
                ("kind", text("markdown")),
                ("value", text(&shown.join("\n\n---\n\n"))),
            ]),
        )])
    }

    fn document_symbols(&mut self, params: &Value) -> Value {
        let Some(path) = document(params) else {
            return Value::Null;
        };
        let analysis = self.analysis(&path);
        let wanted = same(&path);
        Value::Arr(
            analysis
                .symbols()
                .into_iter()
                .filter(|s| analysis.tree_file(s.span).is_some_and(|f| same(f) == wanted))
                .map(|s| {
                    let range = range_of(&path, s.span);
                    obj(vec![
                        ("name", text(&s.name)),
                        ("kind", num(s.kind)),
                        ("range", range.clone()),
                        ("selectionRange", range),
                    ])
                })
                .collect(),
        )
    }

    /// The items of the program last looked at whose names hold the query.
    fn workspace_symbols(&mut self, params: &Value) -> Value {
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_lowercase();
        let Some((_, analysis)) = &self.cached else {
            return Value::Arr(Vec::new());
        };
        Value::Arr(
            analysis
                .symbols()
                .into_iter()
                .filter(|s| s.name.to_lowercase().contains(&query))
                .filter_map(|s| {
                    let file = analysis.tree_file(s.span).filter(|f| on_disk(f))?;
                    Some(obj(vec![
                        ("name", text(&s.name)),
                        ("kind", num(s.kind)),
                        (
                            "location",
                            obj(vec![
                                ("uri", text(&uri_of(file))),
                                ("range", range_of(file, s.span)),
                            ]),
                        ),
                    ]))
                })
                .collect(),
        )
    }
}

/// An item of a program, for a list of symbols. `kind` is the protocol's
/// `SymbolKind`.
struct Symbol {
    name: String,
    kind: usize,
    span: Span,
}

impl Analysis {
    fn tree_file(&self, span: Span) -> Option<&PathBuf> {
        self.tree_files.get(span.file as usize)
    }

    /// The index of `path` among the files of the typed program.
    fn file_index(&self, path: &Path) -> Option<u32> {
        let wanted = same(path);
        self.files
            .iter()
            .position(|f| same(f) == wanted)
            .map(|i| i as u32)
    }

    /// A span as the protocol's `Location`, if its file is one on disk
    /// (a standard package's is inside the compiler).
    fn location(&self, span: Span) -> Option<Value> {
        let file = self.files.get(span.file as usize).or_else(|| self.tree_file(span))?;
        if span.line == 0 || !on_disk(file) {
            return None;
        }
        Some(obj(vec![
            ("uri", text(&uri_of(file))),
            ("range", range_of(file, span)),
        ]))
    }

    /// Where the name at a position is defined: what the typed program says
    /// a call or a variable there stands for, and else the items of that name.
    fn definitions(&self, path: &Path, line: usize, col: usize) -> Vec<Span> {
        let Some((start, word)) = word_at(path, line, col) else {
            return Vec::new();
        };
        let mut found: Vec<Span> = Vec::new();
        fn note(found: &mut Vec<Span>, span: Span) {
            if span.line > 0 && !found.contains(&span) {
                found.push(span);
            }
        }
        if let (Ok(program), Some(file)) = (&self.program, self.file_index(path)) {
            let at = Span {
                line,
                col: start,
                file,
            };
            for f in &program.funcs {
                if f.span.file != file {
                    continue;
                }
                // The name where it is declared.
                for (name, span, _) in &f.local_names {
                    if *span == at && name.as_deref() == Some(word.as_str()) {
                        note(&mut found, *span);
                    }
                }
                each_of(f, &mut |e| {
                    if std::env::var_os("AYU_LSP_DEBUG").is_some() && (e.span.line + 3 >= line && e.span.line <= line + 3) && e.span.file == file {
                        let what = match &e.kind { TExprKind::Call(Callee::Func(g), _) => format!("call {}", program.funcs[*g].name), TExprKind::Call(_, _) => "call builtin".into(), TExprKind::MakeClosure { func, .. } => format!("closure {}", program.funcs[*func].name), TExprKind::Local(i) => format!("local {i}"), TExprKind::Load { .. } => "load".into(), TExprKind::Alloc { .. } => "alloc".into(), TExprKind::CallClosure { .. } => "callclosure".into(), _ => String::new() };
                        if !what.is_empty() { eprintln!("DBG {}:{} {what}", e.span.line, e.span.col); }
                    }
                    if e.span != at {
                        return;
                    }
                    match &e.kind {
                        TExprKind::Call(Callee::Func(g), _)
                        | TExprKind::Spawn {
                            callee: Callee::Func(g),
                            ..
                        }
                        | TExprKind::MakeClosure { func: g, .. } => {
                            if let Some(g) = program.funcs.get(*g)
                                && base(&g.name).ends_with(word.as_str())
                            {
                                note(&mut found, g.span);
                            }
                        }
                        TExprKind::Local(ix) | TExprKind::Move(ix) | TExprKind::SetLocal(ix, _) => {
                            if let Some((name, span, _)) = f.local_names.get(*ix as usize)
                                && name.as_deref() == Some(word.as_str())
                            {
                                note(&mut found, *span);
                            }
                        }
                        _ => {}
                    }
                });
            }
        }
        if found.is_empty() {
            for s in self.symbols() {
                if s.name == word || s.name.rsplit('.').next() == Some(word.as_str()) {
                    // The tree's files are the typed program's, in the same order.
                    note(&mut found, s.span);
                }
            }
        }
        found
    }

    /// Whether `span` is where an item named `word` is declared.
    fn is_item(&self, span: Span, word: &str) -> bool {
        self.symbols()
            .iter()
            .any(|s| s.span == span && s.kind != FUNCTION && s.kind != METHOD && s.name == word)
    }

    /// Where the typed program uses what is defined at `definition`: the
    /// calls of a function, the reads and writes of a variable.
    fn uses(&self, definition: Span) -> Vec<Span> {
        let Ok(program) = &self.program else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for f in &program.funcs {
            let local = f
                .local_names
                .iter()
                .position(|(_, span, _)| *span == definition && span.file == f.span.file);
            each_of(f, &mut |e| match &e.kind {
                TExprKind::Call(Callee::Func(g), _)
                | TExprKind::Spawn {
                    callee: Callee::Func(g),
                    ..
                }
                | TExprKind::MakeClosure { func: g, .. } => {
                    if program.funcs.get(*g).is_some_and(|g| g.span == definition) {
                        found.push(e.span);
                    }
                }
                TExprKind::Local(ix) | TExprKind::Move(ix) | TExprKind::SetLocal(ix, _) => {
                    if local == Some(*ix as usize) {
                        found.push(e.span);
                    }
                }
                _ => {}
            });
        }
        found
    }

    /// Where `word` stands as a whole word, outside line comments, in the
    /// program's own files.
    fn words(&self, word: &str) -> Vec<Span> {
        let mut found = Vec::new();
        for (index, file) in self.files.iter().enumerate() {
            let Ok(source) = std::fs::read_to_string(file) else {
                continue;
            };
            for (n, line) in source.lines().enumerate() {
                let code = line.split("//").next().unwrap_or_default();
                let chars: Vec<char> = code.chars().collect();
                let wanted: Vec<char> = word.chars().collect();
                let mut i = 0;
                while i + wanted.len() <= chars.len() {
                    let before = i > 0 && is_word(chars[i - 1]);
                    let after = chars.get(i + wanted.len()).is_some_and(|c| is_word(*c));
                    if chars[i..i + wanted.len()] == wanted[..] && !before && !after {
                        found.push(Span {
                            line: n + 1,
                            col: i + 1,
                            file: index as u32,
                        });
                        i += wanted.len();
                    } else {
                        i += 1;
                    }
                }
            }
        }
        found
    }

    /// What is declared at `span`, in Markdown: a function's signature and
    /// contracts, or the line of the source.
    fn describe(&self, span: Span) -> String {
        if let Ok(program) = &self.program
            && let Some(f) = program
                .funcs
                .iter()
                .find(|f| f.span == span && !f.closure)
        {
            let name = base(&f.name);
            if let Some(sig) = program.signatures.iter().find(|s| s.name == name) {
                let mut out = format!("```ayu\n{}\n```", sig.signature);
                for site in program.sites.iter().filter(|s| s.func == name) {
                    let kind = match site.kind {
                        crate::typeck::SiteKind::Requires => "requires",
                        crate::typeck::SiteKind::Ensures => "ensures",
                        _ => continue,
                    };
                    out.push_str(&format!("\n\n`{kind} {}`", site.text));
                }
                return out;
            }
        }
        let Some(file) = self.files.get(span.file as usize) else {
            return String::new();
        };
        let Ok(source) = std::fs::read_to_string(file) else {
            return String::new();
        };
        match source.lines().nth(span.line.saturating_sub(1)) {
            Some(line) => format!("```ayu\n{}\n```", line.trim().trim_end_matches('{').trim_end()),
            None => String::new(),
        }
    }

    /// The items of the program, as parsed: those written in its files.
    fn symbols(&self) -> Vec<Symbol> {
        let Some(tree) = &self.tree else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for item in &tree.items {
            match item {
                Item::Fn(f) if !f.prelude && f.span.line > 0 => {
                    let (name, kind) = match (&f.test, &f.owner) {
                        (Some(test), _) => (format!("test {test:?}"), FUNCTION),
                        (None, Some(owner)) => (owner.method.clone(), METHOD),
                        (None, None) => (f.name.clone(), FUNCTION),
                    };
                    out.push(Symbol {
                        name,
                        kind,
                        span: f.span,
                    });
                }
                Item::Struct(s) if s.span.line > 0 => out.push(Symbol {
                    name: s.name.clone(),
                    kind: STRUCT,
                    span: s.span,
                }),
                Item::Enum(e) if e.span.line > 0 => {
                    out.push(Symbol {
                        name: e.name.clone(),
                        kind: ENUM,
                        span: e.span,
                    });
                    for v in &e.variants {
                        out.push(Symbol {
                            name: v.name.clone(),
                            kind: ENUM_MEMBER,
                            span: v.span,
                        });
                    }
                }
                Item::Trait(t) if t.span.line > 0 => out.push(Symbol {
                    name: t.name.clone(),
                    kind: INTERFACE,
                    span: t.span,
                }),
                Item::Capability(c) if c.span.line > 0 => out.push(Symbol {
                    name: c.name.clone(),
                    kind: CONSTANT,
                    span: c.span,
                }),
                _ => {}
            }
        }
        // What a `derives` writes has the span of the type it is for: one
        // symbol a place and a name.
        let mut seen = HashSet::new();
        out.retain(|s| {
            self.tree_file(s.span).is_some_and(|f| on_disk(f))
                && seen.insert((s.span.file, s.span.line, s.span.col, s.name.clone()))
        });
        out
    }
}

// The protocol's `SymbolKind`s.
const METHOD: usize = 6;
const ENUM: usize = 10;
const INTERFACE: usize = 11;
const FUNCTION: usize = 12;
const CONSTANT: usize = 14;
const ENUM_MEMBER: usize = 22;
const STRUCT: usize = 23;

/// Every expression of a function: its body and its contracts.
fn each_of<'a>(f: &'a crate::typeck::TFunc, visit: &mut dyn FnMut(&'a TExpr)) {
    fn each<'a>(e: &'a TExpr, visit: &mut dyn FnMut(&'a TExpr)) {
        visit(e);
        for_each_child_ref(e, &mut |c| each(c, visit));
    }
    each(&f.body, visit);
    for (_, e) in f.requires.iter().chain(&f.ensures) {
        each(e, visit);
    }
}

/// A function's name without the type arguments of an instance (`id[Int]`).
fn base(name: &str) -> &str {
    name.split('[').next().unwrap_or(name)
}

/// What the server says it answers.
fn capabilities() -> Value {
    obj(vec![
        (
            "capabilities",
            obj(vec![
                (
                    "textDocumentSync",
                    obj(vec![
                        ("openClose", Value::Bool(true)),
                        // The whole text on a change: it is the file on disk
                        // that is checked.
                        ("change", Value::Num(1.0)),
                        ("save", Value::Bool(true)),
                    ]),
                ),
                ("definitionProvider", Value::Bool(true)),
                ("referencesProvider", Value::Bool(true)),
                ("hoverProvider", Value::Bool(true)),
                ("documentSymbolProvider", Value::Bool(true)),
                ("workspaceSymbolProvider", Value::Bool(true)),
            ]),
        ),
        (
            "serverInfo",
            obj(vec![
                ("name", text("ayu")),
                ("version", text(env!("CARGO_PKG_VERSION"))),
            ]),
        ),
    ])
}

/// What is checked for a file: its directory when that is a package (it has
/// an `ayu.toml`), whose files are one program, and else the file alone.
fn program_of(path: &Path) -> PathBuf {
    match path.parent() {
        Some(dir) if dir.join("ayu.toml").is_file() => dir.to_path_buf(),
        _ => path.to_path_buf(),
    }
}

fn same(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn on_disk(path: &Path) -> bool {
    path.is_file()
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The file a request's `textDocument` names.
fn document(params: &Value) -> Option<PathBuf> {
    let uri = params.get("textDocument")?.get("uri")?.as_str()?;
    path_of(uri)
}

/// The file and the position (line and column from 1, in characters) a
/// request names.
fn position(params: &Value) -> Option<(PathBuf, usize, usize)> {
    let path = document(params)?;
    let at = params.get("position")?;
    let number = |key: &str| match at.get(key) {
        Some(Value::Num(n)) if *n >= 0.0 => Some(*n as usize),
        _ => None,
    };
    let line = number("line")?;
    let units = number("character")?;
    // The protocol counts UTF-16 code units: the compiler, characters.
    let source = std::fs::read_to_string(&path).ok()?;
    let text = source.lines().nth(line).unwrap_or_default();
    let mut col = 0;
    let mut seen = 0;
    for c in text.chars() {
        if seen >= units {
            break;
        }
        seen += c.len_utf16();
        col += 1;
    }
    Some((path, line + 1, col + 1))
}

/// The word at a position of a file, and the column it starts at.
fn word_at(path: &Path, line: usize, col: usize) -> Option<(usize, String)> {
    let source = std::fs::read_to_string(path).ok()?;
    let chars: Vec<char> = source.lines().nth(line.checked_sub(1)?)?.chars().collect();
    let mut at = col.checked_sub(1)?.min(chars.len());
    // Just after a word counts as on it.
    if !chars.get(at).is_some_and(|c| is_word(*c)) {
        at = at.checked_sub(1)?;
    }
    if !is_word(*chars.get(at)?) {
        return None;
    }
    let mut start = at;
    while start > 0 && is_word(chars[start - 1]) {
        start -= 1;
    }
    let mut end = at;
    while end < chars.len() && is_word(chars[end]) {
        end += 1;
    }
    Some((start + 1, chars[start..end].iter().collect()))
}

/// The range of the word at `span` in `file`, as the protocol counts: lines
/// from 0, UTF-16 code units. One character when there is no word there.
fn range_of(file: &Path, span: Span) -> Value {
    let line = span.line.saturating_sub(1);
    let source = std::fs::read_to_string(file).unwrap_or_default();
    let chars: Vec<char> = source.lines().nth(line).unwrap_or_default().chars().collect();
    let start = span.col.saturating_sub(1).min(chars.len());
    let mut end = start;
    while end < chars.len() && is_word(chars[end]) {
        end += 1;
    }
    if end == start {
        end = (start + 1).min(chars.len().max(start));
    }
    let units = |n: usize| chars[..n].iter().map(|c| c.len_utf16()).sum::<usize>();
    let point = |n: usize| obj(vec![("line", num(line)), ("character", num(units(n)))]);
    obj(vec![("start", point(start)), ("end", point(end))])
}

fn diagnostic(
    file: &Path,
    span: Span,
    severity: usize,
    source: &str,
    code: Option<&str>,
    message: &str,
) -> Value {
    let mut members = vec![
        ("range", range_of(file, span)),
        ("severity", num(severity)),
        ("source", text(source)),
        ("message", text(message)),
    ];
    if let Some(code) = code {
        members.push(("code", text(code)));
    }
    obj(members)
}

/// `file:///a%20b/c.ayu` as a path.
fn path_of(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = rest.get(i + 1..i + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(PathBuf::from(String::from_utf8(out).ok()?))
}

/// A path as a `file://` URI.
fn uri_of(path: &Path) -> String {
    let path = same(path);
    let mut out = String::from("file://");
    for b in path.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
