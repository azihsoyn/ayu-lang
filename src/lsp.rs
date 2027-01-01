//! `ayu lsp`: a language server, the Language Server Protocol over stdio
//! (SPEC §12.6). It answers from what `ayu check` and `ayu lint` know, so an
//! editor and an agent see the same errors the compiler gives:
//!
//! - diagnostics for a file when it is opened, changed or saved: the
//!   compiler's error, or the linter's findings when there is none;
//! - where a name is defined, and where it is used;
//! - what a function's signature is, with its capabilities and contracts;
//! - the items of a file, and of the program it belongs to;
//! - what may be written where the cursor is (`complete`);
//! - a name changed everywhere it is used (`rename`);
//! - a file formatted as `ayu fmt` would;
//! - the signature of the call being written (`signature`);
//! - what each name is, for colours (`semantic`);
//! - the types of variables the source does not write (inlay hints);
//! - the linter's fixes, as quick fixes (code actions).
//!
//! A file open in the editor is checked as the editor holds it, saved or
//! not (`crate::sources`); the other files of its program as they are on
//! disk. Changes that come faster than a check are checked once, at the
//! last of them.

mod complete;
mod rename;
mod semantic;
mod signature;

use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use crate::ast::{Item, Program};
use crate::error::{CompileError, Span};
use crate::json::Value;
use crate::typeck::{Callee, TExpr, TExprKind, TProgram, for_each_child_ref};

/// Serves requests from `input` until it ends or the client says `exit`.
///
/// Messages are read on a thread of their own, so that changes which come
/// while a check runs wait together, and only the last is checked.
pub fn serve(
    mut input: impl BufRead + Send + 'static,
    mut output: impl Write,
) -> std::io::Result<()> {
    let (sent, received) = std::sync::mpsc::channel::<std::io::Result<String>>();
    std::thread::spawn(move || {
        loop {
            let message = match read_message(&mut input) {
                Ok(Some(m)) => Ok(m),
                Ok(None) => break,
                Err(e) => Err(e),
            };
            let failed = message.is_err();
            if sent.send(message).is_err() || failed {
                break;
            }
        }
    });
    let mut server = Server::default();
    let mut waiting = std::collections::VecDeque::new();
    loop {
        if waiting.is_empty() {
            match received.recv() {
                Ok(m) => waiting.push_back(m?),
                Err(_) => break,
            }
        }
        while let Ok(m) = received.try_recv() {
            waiting.push_back(m?);
        }
        let message = waiting.pop_front().expect("one is waiting");
        if superseded(&message, waiting.front()) {
            continue;
        }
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
    /// The last analysis whose program checked, when the cached one's did
    /// not: what is being written seldom checks, and completion needs types.
    good: Option<Analysis>,
    /// The files diagnostics were last sent for, to clear them later.
    reported: HashSet<PathBuf>,
    /// The linter's findings the last diagnostics gave, and the generation
    /// of the text they are of: their fixes are offered while it is current.
    findings: (u64, Vec<crate::lint::Finding>),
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
        // A result, or a request that failed with a message for the person.
        let answer = |result: Result<Value, String>| -> Vec<String> {
            match (result, id) {
                (Ok(v), _) => reply(v),
                (Err(message), Some(id)) => vec![
                    obj(vec![
                        ("jsonrpc", text("2.0")),
                        ("id", id.clone()),
                        (
                            "error",
                            obj(vec![
                                // RequestFailed
                                ("code", Value::Num(-32803.0)),
                                ("message", text(&message)),
                            ]),
                        ),
                    ])
                    .render(),
                ],
                (Err(_), None) => Vec::new(),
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
                let Some(path) = document(&params) else {
                    return Vec::new();
                };
                if let Some(text) = held_text(method, &params) {
                    crate::sources::hold(&path, text);
                }
                self.diagnose(&path)
            }
            "textDocument/didClose" => {
                self.generation += 1;
                match document(&params) {
                    Some(path) => {
                        crate::sources::release(&path);
                        self.diagnose(&path)
                    }
                    None => Vec::new(),
                }
            }
            "textDocument/definition" => reply(self.definition(&params)),
            "textDocument/references" => reply(self.references(&params)),
            "textDocument/hover" => reply(self.hover(&params)),
            "textDocument/documentSymbol" => reply(self.document_symbols(&params)),
            "workspace/symbol" => reply(self.workspace_symbols(&params)),
            "textDocument/completion" => reply(self.completion(&params)),
            "textDocument/prepareRename" => answer(self.prepare_rename(&params)),
            "textDocument/rename" => answer(self.rename(&params)),
            "textDocument/formatting" => answer(formatting(&params)),
            "textDocument/signatureHelp" => reply(self.signature_help(&params)),
            "textDocument/semanticTokens/full" => reply(self.semantic_tokens(&params)),
            "textDocument/inlayHint" => reply(self.inlay_hints(&params)),
            "textDocument/codeAction" => reply(self.code_actions(&params)),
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
        // A file nothing can be said of is "checked" as a program with no
        // files: no findings, no symbols.
        let target = program_of(path).unwrap_or_default();
        let fresh =
            matches!(&self.cached, Some((g, a)) if *g == self.generation && a.target == target);
        if !fresh {
            let mut files = Vec::new();
            let mut tree_files = Vec::new();
            let (program, tree) = if target.as_os_str().is_empty() {
                (Err(CompileError::new(Span::default(), "")), None)
            } else {
                (
                    crate::check_path(&target, crate::Mode::Test, &mut files),
                    crate::package::load(&target, &mut tree_files).ok(),
                )
            };
            // The last that checked is kept while the program does not.
            if let Some((_, old)) = self.cached.take()
                && old.program.is_ok()
                && old.target == target
            {
                self.good = Some(old);
            }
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
        let generation = self.generation;
        let analysis = self.analysis(path);
        let mut found: Vec<(PathBuf, Value)> = Vec::new();
        let mut findings = Vec::new();
        match &analysis.program {
            // A file that is not checked.
            Err(e) if e.message.is_empty() => {}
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
                findings = crate::lint::lint(&analysis.target).unwrap_or_default();
                for f in &findings {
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
        self.findings = (generation, findings);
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

    /// The analysis of the program `path` is in that checked last: the
    /// current one, or else the last that did.
    fn typed(&mut self, path: &Path) -> Option<&Analysis> {
        let target = self.analysis(path).target.clone();
        match &self.cached {
            Some((_, a)) if a.program.is_ok() => Some(a),
            _ => self.good.as_ref().filter(|a| a.target == target),
        }
    }

    /// What may be written at the position.
    fn completion(&mut self, params: &Value) -> Value {
        let Some((path, line, col)) = position(params) else {
            return Value::Null;
        };
        let source = crate::sources::read(&path).unwrap_or_default();
        let typed = self.typed(&path);
        let file = typed.and_then(|a| a.file_index(&path));
        let found = complete::candidates(typed, file, &source, line, col);
        Value::Arr(
            found
                .iter()
                .enumerate()
                .map(|(rank, c)| c.to_value(rank))
                .collect(),
        )
    }

    /// `: Type` after each variable of the range whose type the source does
    /// not write: a `let` or `var` without one, a closure's parameter, a
    /// name bound by a pattern. Only of the text that checks: what is being
    /// written has no types yet, and an older text's places would be wrong.
    fn inlay_hints(&mut self, params: &Value) -> Value {
        let Some(path) = document(params) else {
            return Value::Null;
        };
        let lines = |key: &str| {
            params
                .get("range")
                .and_then(|r| r.get(key))
                .and_then(|p| p.get("line"))
                .and_then(|n| match n {
                    Value::Num(n) => Some(*n as usize + 1),
                    _ => None,
                })
        };
        let (from, to) = (
            lines("start").unwrap_or(1),
            lines("end").unwrap_or(usize::MAX),
        );
        let analysis = self.analysis(&path);
        let (Ok(program), Some(file)) = (&analysis.program, analysis.file_index(&path)) else {
            return Value::Arr(Vec::new());
        };
        let source = crate::sources::read(&path).unwrap_or_default();
        let source: Vec<Vec<char>> = source.lines().map(|l| l.chars().collect()).collect();
        let mut seen = HashSet::new();
        let mut hints = Vec::new();
        for f in program
            .funcs
            .iter()
            .filter(|f| !f.prelude && f.span.file == file)
        {
            for (name, at, _) in &f.local_names {
                let Some(name) = name else { continue };
                if at.file != file
                    || at.line < from
                    || at.line > to
                    || name.starts_with(['$', '_'])
                    || !seen.insert((at.line, at.col))
                {
                    continue;
                }
                let Some(line) = source.get(at.line - 1) else {
                    continue;
                };
                // The name is at the place, or after it (a `let` is placed at
                // its keyword), and no type is written after it.
                let width = name.chars().count();
                let word: Vec<char> = name.chars().collect();
                let Some(start) = (at.col.saturating_sub(1)..line.len()).find(|&i| {
                    line.get(i..i + width) == Some(&word[..])
                        && (i == 0 || !is_word(line[i - 1]))
                        && line.get(i + width).is_none_or(|c| !is_word(*c))
                }) else {
                    continue;
                };
                let end = start + width;
                if line[end..].iter().find(|c| !c.is_whitespace()) == Some(&':') {
                    continue;
                }
                let Some(typed) = analysis.local_type(*at) else {
                    continue;
                };
                let Some((_, ty)) = typed.split_once(": ") else {
                    continue;
                };
                let character: usize = line[..end].iter().map(|c| c.len_utf16()).sum();
                hints.push(obj(vec![
                    (
                        "position",
                        obj(vec![
                            ("line", num(at.line - 1)),
                            ("character", num(character)),
                        ]),
                    ),
                    ("label", text(&format!(": {ty}"))),
                    // A type.
                    ("kind", num(1)),
                ]));
            }
        }
        Value::Arr(hints)
    }

    /// The fixes of the linter's findings on the lines of the range, each a
    /// quick fix: what it does, and its edits. Only of the text the findings
    /// were made of: an edit is placed by bytes, which a later change moves.
    fn code_actions(&mut self, params: &Value) -> Value {
        let Some(path) = document(params) else {
            return Value::Null;
        };
        let line_of = |key: &str| {
            params
                .get("range")
                .and_then(|r| r.get(key))
                .and_then(|p| p.get("line"))
                .and_then(|n| match n {
                    Value::Num(n) => Some(*n as usize + 1),
                    _ => None,
                })
        };
        let (from, to) = (
            line_of("start").unwrap_or(1),
            line_of("end").unwrap_or(usize::MAX),
        );
        let (made, findings) = &self.findings;
        if *made != self.generation {
            return Value::Arr(Vec::new());
        }
        let wanted = same(&path);
        let mut actions = Vec::new();
        for f in findings {
            let Some((what, edits)) = &f.fix else {
                continue;
            };
            if same(&f.file) != wanted || f.span.line < from || f.span.line > to {
                continue;
            }
            let mut changes: Vec<(String, Value)> = Vec::new();
            for e in edits {
                let source = crate::sources::read(&e.file).unwrap_or_default();
                let edit = obj(vec![
                    (
                        "range",
                        obj(vec![
                            ("start", point_at(&source, e.start)),
                            ("end", point_at(&source, e.end)),
                        ]),
                    ),
                    ("newText", text(&e.text)),
                ]);
                let uri = uri_of(&e.file);
                match changes.iter_mut().find(|(u, _)| *u == uri) {
                    Some((_, Value::Arr(list))) => list.push(edit),
                    _ => changes.push((uri, Value::Arr(vec![edit]))),
                }
            }
            actions.push(obj(vec![
                ("title", text(what)),
                ("kind", text("quickfix")),
                ("isPreferred", Value::Bool(true)),
                (
                    "diagnostics",
                    Value::Arr(vec![diagnostic(
                        &f.file,
                        f.span,
                        match f.level {
                            crate::lint::Level::Deny => 1,
                            _ => 2,
                        },
                        "ayu lint",
                        Some(f.rule.code),
                        &f.message,
                    )]),
                ),
                ("edit", obj(vec![("changes", Value::Obj(changes))])),
            ]));
        }
        Value::Arr(actions)
    }

    /// What each name of the file is.
    fn semantic_tokens(&mut self, params: &Value) -> Value {
        let Some(path) = document(params) else {
            return Value::Null;
        };
        let source = crate::sources::read(&path).unwrap_or_default();
        let typed = self.typed(&path);
        let file = typed.and_then(|a| a.file_index(&path));
        semantic::tokens(typed, file, &source)
    }

    /// The signature of the call being written at the position.
    fn signature_help(&mut self, params: &Value) -> Value {
        let Some((path, line, col)) = position(params) else {
            return Value::Null;
        };
        let source = crate::sources::read(&path).unwrap_or_default();
        let typed = self.typed(&path);
        let file = typed.and_then(|a| a.file_index(&path));
        signature::help(typed, file, &source, line, col).unwrap_or(Value::Null)
    }

    /// The definitions the name at the position stands for.
    fn definition(&mut self, params: &Value) -> Value {
        let Some((path, line, col)) = position(params) else {
            return Value::Null;
        };
        let analysis = self.analysis(&path);
        let word = word_at(&path, line, col).map(|w| w.1).unwrap_or_default();
        let found = analysis.definitions(&path, line, col);
        Value::Arr(
            found
                .iter()
                .filter_map(|span| analysis.location(analysis.name_in(*span, &word)))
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
        let spans = self.places(&path, line, col, declared).1;
        let analysis = self.analysis(&path);
        Value::Arr(
            spans
                .into_iter()
                .filter_map(|s| analysis.location(s))
                .collect(),
        )
    }

    /// The name at a position, and the places of what it stands for: the
    /// declarations first (if `declared`), then the uses in the order of
    /// the source.
    fn places(
        &mut self,
        path: &Path,
        line: usize,
        col: usize,
        declared: bool,
    ) -> (String, Vec<Span>) {
        let analysis = self.analysis(path);
        let Some((_, word)) = word_at(path, line, col) else {
            return (String::new(), Vec::new());
        };
        let definitions = analysis.definitions(path, line, col);
        let mut spans: Vec<Span> = Vec::new();
        for d in &definitions {
            let at = analysis.name_in(*d, &word);
            if declared {
                spans.push(at);
            }
            spans.extend(
                analysis
                    .uses(*d, &word)
                    .into_iter()
                    .filter(|s| *s != at && s != d),
            );
        }
        // What the typed program does not point at (a type, a variant) is
        // found by its name, as a whole word outside comments.
        if definitions.iter().any(|d| analysis.is_item(*d, &word)) {
            let at: Vec<Span> = definitions
                .iter()
                .map(|d| analysis.name_in(*d, &word))
                .collect();
            spans.extend(
                analysis
                    .words(&word)
                    .into_iter()
                    .filter(|s| declared || !at.contains(s)),
            );
        }
        // The declarations first, then the uses in the order of the source.
        let declarations: Vec<Span> = definitions
            .iter()
            .map(|d| analysis.name_in(*d, &word))
            .collect();
        spans.sort_by_key(|s| (!declarations.contains(s), s.file, s.line, s.col));
        let mut seen = HashSet::new();
        spans.retain(|s| seen.insert((s.file, s.line, s.col)));
        (word, spans)
    }

    /// Where the name at the position is, if it can be renamed.
    fn prepare_rename(&mut self, params: &Value) -> Result<Value, String> {
        let (path, line, col) = position(params).ok_or("no position")?;
        let (word, _) = self.renamable(&path, line, col)?;
        let (start, _) = word_at(&path, line, col).ok_or("no name here")?;
        Ok(rename::prepared(&path, line, start, &word))
    }

    /// The name at a position and its places, if all of them may change: the
    /// program checks, and each place is in a file of its own (not one of a
    /// standard package, which is inside the compiler).
    fn renamable(
        &mut self,
        path: &Path,
        line: usize,
        col: usize,
    ) -> Result<(String, Vec<Span>), String> {
        if let Err(e) = &self.analysis(path).program {
            return Err(if e.message.is_empty() {
                "this file is not checked by itself".to_string()
            } else {
                "the program has an error: rename once it checks".to_string()
            });
        }
        let (word, spans) = self.places(path, line, col, true);
        // A keyword is not a name.
        if word.is_empty() || rename::refuse_name(&word, &word).is_some() {
            return Err("there is no name here to rename".to_string());
        }
        let analysis = self.analysis(path);
        // A name with no place in a file of the program's own (`print`).
        if spans.is_empty() || spans.iter().any(|s| analysis.location(*s).is_none()) {
            return Err(format!(
                "'{word}' is declared inside the compiler (the prelude or a standard package)"
            ));
        }
        Ok((word, spans))
    }

    /// Every place of the name at the position, changed to `newName`, if
    /// the program still checks with the change.
    fn rename(&mut self, params: &Value) -> Result<Value, String> {
        let (path, line, col) = position(params).ok_or("no position")?;
        let new = params
            .get("newName")
            .and_then(Value::as_str)
            .ok_or("no new name")?
            .to_string();
        let (old, spans) = self.renamable(&path, line, col)?;
        if let Some(why) = rename::refuse_name(&old, &new) {
            return Err(why);
        }
        let analysis = self.analysis(&path);
        let Ok(program) = &analysis.program else {
            return Err("the program has an error: rename once it checks".to_string());
        };
        let field = analysis
            .definitions(&path, line, col)
            .iter()
            .any(|d| analysis.field_owner(*d).is_some());
        let mut changes = Vec::new();
        for span in &spans {
            let file = analysis.file(*span).ok_or("no file")?.clone();
            let at_field = program.fields.iter().any(|f| f.at == *span);
            let new = rename::written(&file, span.line, span.col, &old, &new, field, at_field);
            changes.push(rename::Change {
                file,
                line: span.line,
                col: span.col,
                new,
            });
        }
        // The program as it would be, checked before anything changes.
        let target = analysis.target.clone();
        let texts = rename::applied(&changes, &old);
        let before: Vec<(PathBuf, Option<String>)> = texts
            .iter()
            .map(|(f, _)| (f.clone(), crate::sources::held(f)))
            .collect();
        for (f, t) in &texts {
            crate::sources::hold(f, t.clone());
        }
        let mut files = Vec::new();
        let checked = crate::check_path(&target, crate::Mode::Test, &mut files);
        for (f, held) in before {
            match held {
                Some(t) => crate::sources::hold(&f, t),
                None => crate::sources::release(&f),
            }
        }
        if let Err(e) = checked {
            return Err(format!(
                "renaming '{old}' to '{new}' would leave an error: {}",
                e.message
            ));
        }
        Ok(rename::workspace_edit(&changes, &old))
    }

    /// What the name at the position is: a function's signature, with its
    /// capabilities and contracts, or the line that declares it.
    fn hover(&mut self, params: &Value) -> Value {
        let Some((path, line, col)) = position(params) else {
            return Value::Null;
        };
        let analysis = self.analysis(&path);
        // A hole says what may fill it, as `ayu check` does.
        if let Some(said) = analysis.hole(&path, line, col) {
            return markdown(&said);
        }
        let mut shown: Vec<String> = Vec::new();
        for span in analysis.definitions(&path, line, col) {
            let said = analysis.describe(span);
            if !said.is_empty() && !shown.contains(&said) {
                shown.push(said);
            }
        }
        if let Some(said) = analysis.given_at(&path, line, col) {
            shown.push(said);
        }
        // What a name stands for is said above; the expression there, by its
        // type: an operator, a literal, a field, or the value of a call (of
        // a generic function, with its type parameters filled in).
        if let Some((call, ty)) = analysis.expression_type(&path, line, col) {
            if shown.is_empty() {
                shown.push(format!("```ayu\n{ty}\n```"));
            } else if call && !shown.iter().any(|s| s.contains(&format!("-> {ty}"))) {
                shown.push(format!("This call gives `{ty}`."));
            }
        }
        if shown.is_empty() {
            return Value::Null;
        }
        markdown(&shown.join("\n\n---\n\n"))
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
                .filter(|s| analysis.file(s.span).is_some_and(|f| same(f) == wanted))
                .map(|s| {
                    let range = range_of(&path, analysis.named(s.span));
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
                    let file = analysis.file(s.span).filter(|f| on_disk(f))?;
                    Some(obj(vec![
                        ("name", text(&s.name)),
                        ("kind", num(s.kind)),
                        (
                            "location",
                            obj(vec![
                                ("uri", text(&uri_of(file))),
                                ("range", range_of(file, analysis.named(s.span))),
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
    fn file(&self, span: Span) -> Option<&PathBuf> {
        self.files.get(span.file as usize)
    }

    /// Where `name` stands on the line of `span`, at it or after it: a
    /// declaration's span is its first word (`pub`, `fn`), a method call's
    /// its dot. `span` itself when the name is not there.
    fn name_in(&self, span: Span, name: &str) -> Span {
        let Some(source) = self.file(span).and_then(|f| crate::sources::read(f).ok()) else {
            return span;
        };
        let chars: Vec<char> = source
            .lines()
            .nth(span.line.saturating_sub(1))
            .unwrap_or_default()
            .chars()
            .collect();
        let wanted: Vec<char> = name.chars().collect();
        let mut i = span.col.saturating_sub(1);
        while !wanted.is_empty() && i + wanted.len() <= chars.len() {
            let before = i > 0 && is_word(chars[i - 1]);
            let after = chars.get(i + wanted.len()).is_some_and(|c| is_word(*c));
            if chars[i..i + wanted.len()] == wanted[..] && !before && !after {
                return Span { col: i + 1, ..span };
            }
            i += 1;
        }
        span
    }

    /// The place of the name a declaration at `span` gives, for an item.
    fn named(&self, span: Span) -> Span {
        match self.symbols().iter().find(|s| s.span == span) {
            Some(s) if !s.name.starts_with("test ") => self.name_in(span, &s.name),
            _ => span,
        }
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
        let file = self.file(span)?;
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
            let text: Vec<char> = crate::sources::read(path)
                .unwrap_or_default()
                .lines()
                .nth(line - 1)
                .unwrap_or_default()
                .chars()
                .collect();
            for f in &program.funcs {
                if f.span.file != file {
                    continue;
                }
                // The name where it is declared.
                for (name, span, _) in &f.local_names {
                    if name.as_deref() == Some(word.as_str())
                        && span.line == at.line
                        && (*span == at || self.name_in(*span, &word) == at)
                    {
                        note(&mut found, *span);
                    }
                }
                each_of(f, &mut |e| match &e.kind {
                    TExprKind::Call(Callee::Func(g), _)
                    | TExprKind::Spawn {
                        callee: Callee::Func(g),
                        ..
                    }
                    | TExprKind::MakeClosure { func: g, .. } => {
                        if let Some(g) = program.funcs.get(*g)
                            && last_part(&g.name) == word
                            && names(&text, e.span, at)
                        {
                            note(&mut found, g.span);
                        }
                    }
                    TExprKind::Local(ix) | TExprKind::Move(ix) | TExprKind::SetLocal(ix, _) => {
                        if e.span == at
                            && let Some((name, span, _)) = f.local_names.get(*ix as usize)
                            && name.as_deref() == Some(word.as_str())
                        {
                            note(&mut found, *span);
                        }
                    }
                    _ => {}
                });
            }
        }
        if found.is_empty()
            && let Some(file) = self.file_index(path)
        {
            let at = Span {
                line,
                col: start,
                file,
            };
            for d in self.fields_at(at) {
                note(&mut found, d);
            }
        }
        if found.is_empty() {
            for s in self.symbols() {
                if s.name == word {
                    note(&mut found, s.span);
                }
            }
        }
        found
    }

    /// Where field `field` of the struct `adt` is declared, if it is one
    /// of the program's own, written out in its declaration.
    fn field_decl(&self, adt: usize, field: usize) -> Option<Span> {
        let program = self.program.as_ref().ok()?;
        let crate::typeck::AdtKind::Struct { fields } = &program.adts.get(adt)?.kind else {
            return None;
        };
        let name = &fields.get(field)?.0;
        let tree = self.tree.as_ref()?;
        tree.items.iter().find_map(|item| match item {
            Item::Struct(s) if s.package.is_empty() && s.name == program.adts[adt].name => {
                s.fields.iter().find(|f| &f.name == name).map(|f| f.span)
            }
            _ => None,
        })
    }

    /// The name of the struct whose field is declared at `span`.
    fn field_owner(&self, span: Span) -> Option<String> {
        self.tree
            .as_ref()?
            .items
            .iter()
            .find_map(|item| match item {
                Item::Struct(s) if s.fields.iter().any(|f| f.span == span) => Some(s.name.clone()),
                _ => None,
            })
    }

    /// For the tag of a part (`<OrderList />`) at a position: what it is given
    /// by an `<ayu:give>` around it, and for which of the parts inside it.
    fn given_at(&self, path: &Path, line: usize, col: usize) -> Option<String> {
        let (start, _) = word_at(path, line, col)?;
        let file = self.tree_files.iter().position(|f| same(f) == same(path))?;
        // (From `<`, which the package's name may come after.)
        let source = crate::sources::read(path).ok()?;
        let before: Vec<char> = source.lines().nth(line - 1)?.chars().collect();
        let mut at = start - 1;
        while at > 0 && (is_word(before[at - 1]) || before[at - 1] == '.') {
            at -= 1;
        }
        let of = self.tag_at(Span {
            line,
            col: at,
            file: file as u32,
        })?;
        let given: Vec<String> = self
            .view_of(&of)?
            .params
            .iter()
            .filter(|p| p.given)
            .map(|p| {
                let name = crate::given::name_of(p);
                format!(
                    "- `{name}: {}` for {}",
                    crate::given::shown(&p.ty),
                    self.given_for(&of, name).join(" > ")
                )
            })
            .collect();
        (!given.is_empty()).then(|| format!("Given by `<ayu:give>`:\n\n{}", given.join("\n")))
    }

    /// The parts from the type `of` to the one whose `view` says `given name`.
    fn given_for(&self, of: &str, name: &str) -> Vec<String> {
        let mut path = vec![of.to_string()];
        loop {
            let at = path.last().and_then(|of| self.view_of(of)).and_then(|f| {
                let p = f
                    .params
                    .iter()
                    .find(|p| crate::given::is_carried(p) && crate::given::name_of(p) == name)?;
                self.tag_at(p.span)
            });
            match at {
                Some(next) if !path.contains(&next) => path.push(next),
                _ => return path,
            }
        }
    }

    /// The name of the type in the tag whose `<` is at `span`, without its
    /// package's.
    fn tag_at(&self, span: Span) -> Option<String> {
        let source = crate::sources::read(self.tree_files.get(span.file as usize)?).ok()?;
        let line = source.lines().nth(span.line.checked_sub(1)?)?;
        let mut rest = line.chars().skip(span.col.checked_sub(1)?);
        if rest.next()? != '<' {
            return None;
        }
        let tag: String = rest.take_while(|c| is_word(*c) || *c == '.').collect();
        tag.rsplit('.').next().map(str::to_string)
    }

    /// The `view` of the part `of`, named without its package.
    fn view_of(&self, of: &str) -> Option<&crate::ast::FnDecl> {
        let short = |n: &str| n.rsplit(['.', ':']).next() == Some(of);
        self.tree
            .as_ref()?
            .items
            .iter()
            .find_map(|item| match item {
                Item::Fn(f)
                    if f.owner.as_ref().is_some_and(|o| {
                        o.method == "view"
                            && matches!(&o.self_ty, crate::ast::TypeExpr::Named(n, ..) if short(n))
                    }) =>
                {
                    Some(f)
                }
                _ => None,
            })
    }

    /// The declarations of the fields the program names at `at`, or that
    /// are declared there.
    fn fields_at(&self, at: Span) -> Vec<Span> {
        let Ok(program) = &self.program else {
            return Vec::new();
        };
        let mut found: Vec<Span> = program
            .fields
            .iter()
            .filter(|f| f.at == at)
            .filter_map(|f| self.field_decl(f.adt, f.field))
            .collect();
        if found.is_empty()
            && let Some(tree) = &self.tree
        {
            for item in &tree.items {
                if let Item::Struct(s) = item {
                    found.extend(s.fields.iter().filter(|f| f.span == at).map(|f| f.span));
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
    fn uses(&self, definition: Span, name: &str) -> Vec<Span> {
        let Ok(program) = &self.program else {
            return Vec::new();
        };
        let mut found: Vec<Span> = program
            .fields
            .iter()
            .filter(|f| self.field_decl(f.adt, f.field) == Some(definition))
            .map(|f| f.at)
            .collect();
        for f in &program.funcs {
            // A pattern's names share its span: the name tells them apart.
            let local = f.local_names.iter().position(|(n, span, _)| {
                *span == definition && span.file == f.span.file && n.as_deref() == Some(name)
            });
            each_of(f, &mut |e| match &e.kind {
                TExprKind::Call(Callee::Func(g), _)
                | TExprKind::Spawn {
                    callee: Callee::Func(g),
                    ..
                }
                | TExprKind::MakeClosure { func: g, .. } => {
                    if let Some(g) = program.funcs.get(*g)
                        && g.span == definition
                    {
                        found.push(self.name_in(e.span, last_part(&g.name)));
                    }
                }
                // A closure's capture is a use at the closure (`fn(t) {
                // t.id == id }`), not where the name is written: only a
                // span where the name stands is a place of it.
                TExprKind::Local(ix) | TExprKind::Move(ix) | TExprKind::SetLocal(ix, _)
                    if local == Some(*ix as usize) && self.name_in(e.span, name) == e.span =>
                {
                    found.push(e.span);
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
            let Ok(source) = crate::sources::read(file) else {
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
    /// contracts, a type's declaration, or the line of the source; then the
    /// comment written above it.
    fn describe(&self, span: Span) -> String {
        let source = self
            .file(span)
            .and_then(|f| crate::sources::read(f).ok())
            .unwrap_or_default();
        let lines: Vec<&str> = source.lines().collect();
        let at = span.line.saturating_sub(1);
        let mut out = String::new();
        if let Ok(program) = &self.program
            && let Some(f) = program.funcs.iter().find(|f| f.span == span && !f.closure)
            && let Some(sig) = program.signatures.iter().find(|s| s.name == base(&f.name))
        {
            out = format!("```ayu\n{}\n```", sig.signature);
            for site in program.sites.iter().filter(|s| s.func == sig.name) {
                let kind = match site.kind {
                    crate::typeck::SiteKind::Requires => "requires",
                    crate::typeck::SiteKind::Ensures => "ensures",
                    _ => continue,
                };
                out.push_str(&format!("\n\n`{kind} {}`", site.text));
            }
        } else if let Some(first) = lines.get(at) {
            // A type is shown whole, to its closing brace, if it is short.
            let is_type = self
                .symbols()
                .iter()
                .any(|s| s.span == span && matches!(s.kind, STRUCT | ENUM | INTERFACE));
            let end = lines[at..]
                .iter()
                .take(40)
                .position(|l| l.starts_with('}'))
                .filter(|_| is_type && first.trim_end().ends_with('{'));
            let shown = match end {
                Some(n) => lines[at..=at + n].join("\n"),
                None => first.trim().trim_end_matches('{').trim_end().to_string(),
            };
            out = format!("```ayu\n{shown}\n```");
        }
        if let Some(owner) = self.field_owner(span)
            && let Some(first) = lines.get(at)
        {
            // A field: its struct, its declaration, and the comment above it.
            let mut text = format!("```ayu\n{owner}.{}\n```", first.trim());
            let mut above = at;
            let mut comment: Vec<&str> = Vec::new();
            while above > 0 && lines[above - 1].trim_start().starts_with("//") {
                above -= 1;
                comment.push(lines[above].trim().trim_start_matches('/').trim());
            }
            if !comment.is_empty() {
                comment.reverse();
                text.push_str(&format!("\n\n{}", comment.join("\n")));
            }
            return text;
        }
        if let Some(typed) = self.local_type(span) {
            out.push_str(&format!("\n\n`{typed}`"));
        }
        if out.is_empty() || span.col != 1 {
            return out;
        }
        // The comment above an item, and above its attributes.
        let mut above = at;
        while above > 0 && lines[above - 1].starts_with('@') {
            above -= 1;
        }
        let mut comment: Vec<&str> = Vec::new();
        while above > 0 && lines[above - 1].starts_with("//") {
            above -= 1;
            comment.push(lines[above].trim_start_matches('/').trim());
        }
        if !comment.is_empty() {
            comment.reverse();
            out.push_str(&format!("\n\n{}", comment.join("\n")));
        }
        out
    }

    /// `name: Type` of the local declared at `span`, where the span declares
    /// one name and every instance of its function gives it the same type.
    /// The type of the expression at a position, and whether it is a call:
    /// the one that starts at the character there, at the word there, or
    /// at the dot before that word (a field or a method call starts at its
    /// dot, an operation at its operator). Not a variable's use, which its
    /// name describes, nor what the compiler adds around a call; the
    /// innermost of the others, so the operation an interpolation joins
    /// rather than the joining. `None`
    /// when there is none, or when the instances of a generic function give
    /// it different types.
    /// What the hole `?name` at the place needs (SPEC §7.3), as `ayu check`
    /// reports it: the type of its value, the capabilities its code may use,
    /// the variables in scope, the enclosing function's contracts, and the
    /// functions it may call.
    fn hole(&self, path: &Path, line: usize, col: usize) -> Option<String> {
        let (Ok(program), Some(file)) = (&self.program, self.file_index(path)) else {
            return None;
        };
        // The span is at `?`; just after the name counts as on it.
        let h = program.holes.iter().find(|h| {
            h.span.file == file
                && h.span.line == line
                && (h.span.col..=h.span.col + 1 + h.name.chars().count()).contains(&col)
        })?;
        let code = |xs: Vec<String>| {
            xs.iter()
                .map(|x| format!("`{x}`"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let caps = if h.effects.is_empty() {
            "none (pure)".to_string()
        } else {
            code(h.effects.iter().map(|e| e.name().to_string()).collect())
        };
        let scope = code(
            h.bindings
                .iter()
                .map(|(n, t, var)| {
                    if *var {
                        format!("var {n}: {t}")
                    } else {
                        format!("{n}: {t}")
                    }
                })
                .collect(),
        );
        let mut list = vec![
            format!("- capabilities: {caps}"),
            format!(
                "- in scope: {}",
                if scope.is_empty() { "nothing" } else { &scope }
            ),
        ];
        list.extend(h.requires.iter().map(|r| format!("- requires: `{r}`")));
        list.extend(h.ensures.iter().map(|e| format!("- ensures: `{e}`")));
        list.extend(
            crate::holes::callable(program, h).map(|s| format!("- can call: `{}`", s.signature)),
        );
        Some(format!(
            "```ayu\n?{}: {}\n```\n\nA hole in `{}`, still to be written.\n\n{}",
            h.name,
            h.expected,
            h.func,
            list.join("\n")
        ))
    }

    fn expression_type(&self, path: &Path, line: usize, col: usize) -> Option<(bool, String)> {
        let (Ok(program), Some(file)) = (&self.program, self.file_index(path)) else {
            return None;
        };
        let mut places = vec![col];
        if let Some((start, _)) = word_at(path, line, col) {
            places.push(start);
            let source = crate::sources::read(path).ok()?;
            let text: Vec<char> = source.lines().nth(line - 1)?.chars().collect();
            if start >= 2 && text.get(start - 2) == Some(&'.') {
                places.push(start - 1);
            }
        }
        let mut found: Vec<(bool, String)> = Vec::new();
        for place in places {
            for f in program
                .funcs
                .iter()
                .filter(|f| !f.prelude && f.span.file == file)
            {
                let mut inner: Option<&TExpr> = None;
                let mut block: Option<&TExpr> = None;
                each_of(f, &mut |e| {
                    if e.span.file != file || e.span.line != line || e.span.col != place {
                        return;
                    }
                    match &e.kind {
                        TExprKind::Local(_) | TExprKind::Move(_) | TExprKind::SetLocal(..) => {}
                        TExprKind::Block(..) => {
                            block.get_or_insert(e);
                        }
                        _ => inner = Some(e),
                    }
                });
                if let Some(e) = inner.or(block) {
                    let call = matches!(e.kind, TExprKind::Call(..));
                    let it = (call, program.show_ty(e.ty));
                    if !found.contains(&it) {
                        found.push(it);
                    }
                }
            }
            if !found.is_empty() {
                break;
            }
        }
        match found.len() {
            1 => found.pop(),
            _ => None,
        }
    }

    fn local_type(&self, span: Span) -> Option<String> {
        let program = self.program.as_ref().ok()?;
        let mut said: Vec<String> = Vec::new();
        for f in &program.funcs {
            if f.span.file != span.file {
                continue;
            }
            for (ix, (name, at, _)) in f.local_names.iter().enumerate() {
                let Some(name) = name else { continue };
                if *at != span {
                    continue;
                }
                let ty = match ix.checked_sub(f.params.len()) {
                    None => f.params.get(ix),
                    Some(n) => f.locals.get(n),
                };
                let line = format!("{name}: {}", program.show_ty(*ty?));
                if !said.contains(&line) {
                    said.push(line);
                }
            }
        }
        match said.len() {
            1 => said.pop(),
            _ => None,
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
        out.retain_mut(|s| {
            // The tree's files, as those of the typed program.
            let Some(file) = self.tree_files.get(s.span.file as usize) else {
                return false;
            };
            let Some(index) = self.files.iter().position(|f| f == file) else {
                return false;
            };
            s.span.file = index as u32;
            on_disk(file) && seen.insert((s.span.file, s.span.line, s.span.col, s.name.clone()))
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

/// The name a function is called by: `route` of `std/http:Request.route`,
/// `id` of the instance `id[Int]`.
fn last_part(name: &str) -> &str {
    base(name)
        .rsplit(['.', ':', '/'])
        .next()
        .unwrap_or_default()
}

/// Whether the expression at `e` is named by the word at `at`, on the line
/// `text`: it starts with the word, or with what the word is taken from
/// (`http.wrap` starts at `http`, a method call at its dot).
fn names(text: &[char], e: Span, at: Span) -> bool {
    if e.file != at.file || e.line != at.line || e.col > at.col {
        return false;
    }
    let between = &text[(e.col - 1).min(text.len())..(at.col - 1).min(text.len())];
    match between.split_last() {
        None => true,
        Some((dot, package)) => *dot == '.' && package.iter().all(|c| is_word(*c)),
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
                        // The whole text on a change.
                        ("change", Value::Num(1.0)),
                        ("save", obj(vec![("includeText", Value::Bool(true))])),
                    ]),
                ),
                ("definitionProvider", Value::Bool(true)),
                ("referencesProvider", Value::Bool(true)),
                ("hoverProvider", Value::Bool(true)),
                ("documentSymbolProvider", Value::Bool(true)),
                ("workspaceSymbolProvider", Value::Bool(true)),
                ("documentFormattingProvider", Value::Bool(true)),
                ("inlayHintProvider", Value::Bool(true)),
                (
                    "codeActionProvider",
                    obj(vec![(
                        "codeActionKinds",
                        Value::Arr(vec![text("quickfix")]),
                    )]),
                ),
                (
                    "semanticTokensProvider",
                    obj(vec![
                        ("legend", semantic::legend()),
                        ("full", Value::Bool(true)),
                    ]),
                ),
                (
                    "signatureHelpProvider",
                    obj(vec![(
                        "triggerCharacters",
                        Value::Arr(vec![text("("), text(",")]),
                    )]),
                ),
                (
                    "renameProvider",
                    obj(vec![("prepareProvider", Value::Bool(true))]),
                ),
                (
                    "completionProvider",
                    obj(vec![("triggerCharacters", Value::Arr(vec![text(".")]))]),
                ),
            ]),
        ),
        (
            "serverInfo",
            obj(vec![
                ("name", text("ayu")),
                ("version", text(env!("AYU_VERSION"))),
            ]),
        ),
    ])
}

/// What is checked for a file: its directory when the file is in a module
/// (an `ayu.toml` is in the directory or above it), where a directory's
/// files are one package, and else the file alone. `None` for a file of the
/// compiler's own source (`src/std/<name>`, `src/prelude`), which is compiled into
/// every program and cannot be checked by itself.
fn program_of(path: &Path) -> Option<PathBuf> {
    let dir = path.parent()?;
    // `src/prelude/x.ayu` and `src/std/<name>/x.ayu`.
    let compilers = |dir: &Path, name: &str| {
        dir.file_name().is_some_and(|n| n == name)
            && dir.parent().is_some_and(|src| {
                src.file_name().is_some_and(|n| n == "src")
                    && src.with_file_name("Cargo.toml").is_file()
            })
    };
    if compilers(dir, "prelude") || dir.parent().is_some_and(|d| compilers(d, "std")) {
        return None;
    }
    let in_module = dir.ancestors().any(|d| d.join("ayu.toml").is_file());
    Some(if in_module {
        dir.to_path_buf()
    } else {
        path.to_path_buf()
    })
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

/// The file formatted as `ayu fmt` would: one edit for the whole text,
/// or none when it is formatted already.
fn formatting(params: &Value) -> Result<Value, String> {
    let path = document(params).ok_or("no document")?;
    let source = crate::sources::read(&path).map_err(|e| e.to_string())?;
    let formatted = crate::fmt::format(&source)
        .map_err(|e| format!("not formatted: line {}: {}", e.span.line, e.message))?;
    if formatted == source {
        return Ok(Value::Arr(Vec::new()));
    }
    // To the end: past the last line, so a missing final newline is
    // replaced too.
    let lines = source.split('\n').count();
    let point = |line: usize| obj(vec![("line", num(line)), ("character", num(0))]);
    Ok(Value::Arr(vec![obj(vec![
        (
            "range",
            obj(vec![("start", point(0)), ("end", point(lines))]),
        ),
        ("newText", text(&formatted)),
    ])]))
}

/// The protocol's position of byte `at` of `source`: its line, and the
/// UTF-16 units before it on the line.
fn point_at(source: &str, at: usize) -> Value {
    let mut at = at.min(source.len());
    while !source.is_char_boundary(at) {
        at -= 1;
    }
    let before = &source[..at];
    let line = before.matches('\n').count();
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    obj(vec![
        ("line", num(line)),
        ("character", num(before[start..].encode_utf16().count())),
    ])
}

/// The text a notification gives for its file: all of it when it is
/// opened, the last change's (each is the whole text), or what was saved.
fn held_text(method: &str, params: &Value) -> Option<String> {
    let text = match method {
        "textDocument/didChange" => params
            .get("contentChanges")
            .and_then(|c| match c {
                Value::Arr(changes) => changes.last(),
                _ => None,
            })?
            .get("text")?,
        "textDocument/didOpen" => params.get("textDocument")?.get("text")?,
        _ => params.get("text")?,
    };
    text.as_str().map(str::to_string)
}

/// Whether `next` makes `message` needless: both give the whole text of
/// one file, and `next` is the later.
fn superseded(message: &str, next: Option<&String>) -> bool {
    let changed = |m: &str| {
        let v = crate::json::parse(m).ok()?;
        (v.get("method")?.as_str()? == "textDocument/didChange")
            .then(|| document(v.get("params")?))
            .flatten()
    };
    // A cheap look first: most messages are not changes.
    let Some(next) = next.filter(|n| n.contains("didChange") && message.contains("didChange"))
    else {
        return false;
    };
    matches!((changed(message), changed(next)), (Some(a), Some(b)) if a == b)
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
    let source = crate::sources::read(&path).ok()?;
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
/// A hover's reply: `value`, as Markdown.
fn markdown(value: &str) -> Value {
    obj(vec![(
        "contents",
        obj(vec![("kind", text("markdown")), ("value", text(value))]),
    )])
}

fn word_at(path: &Path, line: usize, col: usize) -> Option<(usize, String)> {
    let source = crate::sources::read(path).ok()?;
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
    let source = crate::sources::read(file).unwrap_or_default();
    let chars: Vec<char> = source
        .lines()
        .nth(line)
        .unwrap_or_default()
        .chars()
        .collect();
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// A directory of its own for a test, removed when the test ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let dir = std::env::temp_dir().join(format!("ayu-lsp-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir.canonicalize().unwrap())
        }

        fn write(&self, name: &str, text: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn notify(server: &mut Server, method: &str, path: &Path) -> Vec<Value> {
        let message = obj(vec![
            ("jsonrpc", text("2.0")),
            ("method", text(method)),
            (
                "params",
                obj(vec![(
                    "textDocument",
                    obj(vec![("uri", text(&uri_of(path)))]),
                )]),
            ),
        ]);
        server
            .handle(&message.render())
            .iter()
            .map(|m| crate::json::parse(m).unwrap())
            .collect()
    }

    /// The result of a request at a place of a file, counted as an editor
    /// shows it: lines and columns from 1.
    fn ask(server: &mut Server, method: &str, path: &Path, line: usize, col: usize) -> Value {
        let message = obj(vec![
            ("jsonrpc", text("2.0")),
            ("id", num(1)),
            ("method", text(method)),
            (
                "params",
                obj(vec![
                    ("textDocument", obj(vec![("uri", text(&uri_of(path)))])),
                    (
                        "position",
                        obj(vec![("line", num(line - 1)), ("character", num(col - 1))]),
                    ),
                ]),
            ),
        ]);
        let replies = server.handle(&message.render());
        assert_eq!(replies.len(), 1, "{replies:?}");
        let reply = crate::json::parse(&replies[0]).unwrap();
        reply
            .get("result")
            .cloned()
            .unwrap_or_else(|| panic!("{}", replies[0]))
    }

    fn number(v: &Value, key: &str) -> usize {
        match v.get(key) {
            Some(Value::Num(n)) => *n as usize,
            other => panic!("{key}: {other:?}"),
        }
    }

    /// Locations as `file:line:from-to`, columns from 1 and `to` past the end.
    fn places(result: &Value) -> Vec<String> {
        let Value::Arr(list) = result else {
            panic!("{result:?}");
        };
        list.iter()
            .map(|l| {
                let file = path_of(l.get("uri").unwrap().as_str().unwrap()).unwrap();
                let range = l.get("range").unwrap();
                let (start, end) = (range.get("start").unwrap(), range.get("end").unwrap());
                format!(
                    "{}:{}:{}-{}",
                    file.file_name().unwrap().to_string_lossy(),
                    number(start, "line") + 1,
                    number(start, "character") + 1,
                    number(end, "character") + 1
                )
            })
            .collect()
    }

    /// The diagnostics published for `file`, as `line:col severity message`.
    fn published(messages: &[Value], file: &Path) -> Option<Vec<String>> {
        let params = messages
            .iter()
            .filter_map(|m| m.get("params"))
            .find(|p| p.get("uri").and_then(Value::as_str) == Some(uri_of(file).as_str()))?;
        let Some(Value::Arr(list)) = params.get("diagnostics") else {
            panic!("{params:?}");
        };
        Some(
            list.iter()
                .map(|d| {
                    let start = d.get("range").unwrap().get("start").unwrap();
                    format!(
                        "{}:{} {} {}",
                        number(start, "line") + 1,
                        number(start, "character") + 1,
                        number(d, "severity"),
                        d.get("message").unwrap().as_str().unwrap()
                    )
                })
                .collect(),
        )
    }

    fn hover_text(result: &Value) -> String {
        result
            .get("contents")
            .and_then(|c| c.get("value"))
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("{result:?}"))
            .to_string()
    }

    #[test]
    fn messages_are_framed_by_their_length_in_bytes() {
        // The length counts bytes, not characters: a client that reads a
        // reply with text outside ASCII by a length in characters stops
        // short, and every message after it is garbage.
        let dir = Scratch::new("framing");
        let file = dir.write(
            "鮎 の.ayu",
            "pub fn main() with Stdio {\n  print(1 + \"鮎\")\n}\n",
        );
        let frame = |v: Value| {
            let s = v.render();
            format!("Content-Length: {}\r\n\r\n{s}", s.len())
        };
        let open = obj(vec![
            ("jsonrpc", text("2.0")),
            ("method", text("textDocument/didOpen")),
            (
                "params",
                obj(vec![(
                    "textDocument",
                    obj(vec![("uri", text(&uri_of(&file)))]),
                )]),
            ),
        ]);
        let request = |id: usize, method: &str| {
            obj(vec![
                ("jsonrpc", text("2.0")),
                ("id", num(id)),
                ("method", text(method)),
            ])
        };
        let input = [
            frame(request(1, "initialize")),
            frame(open),
            frame(request(2, "workspace/executeCommand")),
            frame(request(3, "shutdown")),
            frame(obj(vec![
                ("jsonrpc", text("2.0")),
                ("method", text("exit")),
            ])),
            // After `exit` nothing is read.
            frame(request(4, "shutdown")),
        ]
        .concat();
        let mut output = Vec::new();
        serve(std::io::Cursor::new(input.into_bytes()), &mut output).unwrap();
        let mut rest = &output[..];
        let mut replies = Vec::new();
        while !rest.is_empty() {
            let head = rest.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
            let length: usize = std::str::from_utf8(&rest[..head])
                .unwrap()
                .strip_prefix("Content-Length: ")
                .unwrap()
                .parse()
                .unwrap();
            let body = std::str::from_utf8(&rest[head + 4..head + 4 + length]).unwrap();
            replies.push(crate::json::parse(body).unwrap());
            rest = &rest[head + 4 + length..];
        }
        assert_eq!(replies.len(), 4, "{replies:?}");
        let provided = replies[0]
            .get("result")
            .unwrap()
            .get("capabilities")
            .unwrap();
        assert_eq!(provided.get("definitionProvider"), Some(&Value::Bool(true)));
        // The file's name has a space and characters outside ASCII: the URI
        // names the same file again.
        let found = published(&replies[1..2], &file).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].starts_with("2:"), "{found:?}");
        // A request the server does not answer is refused, not left waiting.
        let refused = replies[2].get("error").unwrap();
        assert_eq!(refused.get("code"), Some(&Value::Num(-32601.0)));
        assert_eq!(replies[3].get("result"), Some(&Value::Null));
    }

    #[test]
    fn an_error_is_a_diagnostic_and_goes_when_it_is_fixed() {
        let dir = Scratch::new("error");
        let file = dir.write(
            "main.ayu",
            "pub fn main() with Stdio {\n  print(1 + true)\n}\n",
        );
        let mut server = Server::default();
        let found = published(&notify(&mut server, "textDocument/didOpen", &file), &file).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].starts_with("2:") && found[0].contains(" 1 "),
            "{found:?}"
        );
        dir.write(
            "main.ayu",
            "pub fn main() with Stdio {\n  print(1 + 2)\n}\n",
        );
        let found = published(&notify(&mut server, "textDocument/didSave", &file), &file).unwrap();
        assert_eq!(found, Vec::<String>::new());
    }

    #[test]
    fn a_lint_finding_is_a_warning_with_its_code() {
        let dir = Scratch::new("lint");
        let file = dir.write(
            "main.ayu",
            "pub fn main() with Stdio {\n  let unused = 3\n  print(1)\n}\n",
        );
        let mut server = Server::default();
        let messages = notify(&mut server, "textDocument/didOpen", &file);
        let found = published(&messages, &file).unwrap();
        assert_eq!(found, ["2:3 2 variable 'unused' is never used"]);
        assert!(
            messages[0].render().contains("\"code\":\"L0001\""),
            "{messages:?}"
        );
    }

    const MAIN: &str = "\
struct Point {
  x: Int
  y: Int
}

pub fn main() with Stdio {
  let p = Point { x: 1, y: 2 }
  print(\"鮎🎣 ${sum(p)} ${p.double().x}\")
}
";

    const OTHER: &str = "\
// The two added.
// Never negative for a point of the first quarter.
fn sum(p: Point) -> Int
  requires p.x >= 0
= p.x + p.y

impl Point {
  fn double(self) -> Point = Point { x: self.x * 2, y: self.y * 2 }
}
";

    fn package(name: &str) -> (Scratch, PathBuf, PathBuf) {
        let dir = Scratch::new(name);
        dir.write("ayu.toml", "[package]\nname = \"demo\"\nayu = \"0.1\"\n");
        let main = dir.write("main.ayu", MAIN);
        let other = dir.write("other.ayu", OTHER);
        (dir, main, other)
    }

    #[test]
    fn an_error_in_another_file_of_the_package_is_reported_there() {
        let (dir, main, other) = package("package");
        let mut server = Server::default();
        let messages = notify(&mut server, "textDocument/didOpen", &main);
        assert_eq!(published(&messages, &main).unwrap(), Vec::<String>::new());
        dir.write("other.ayu", &OTHER.replace("p.x + p.y", "p.x + \"y\""));
        let messages = notify(&mut server, "textDocument/didSave", &main);
        assert_eq!(published(&messages, &main).unwrap(), Vec::<String>::new());
        let found = published(&messages, &other).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].starts_with("5:"), "{found:?}");
        // Fixed: the other file's diagnostics are cleared too, though it is
        // the first that was saved.
        dir.write("other.ayu", OTHER);
        let messages = notify(&mut server, "textDocument/didSave", &main);
        assert_eq!(published(&messages, &other).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn a_name_leads_to_its_definition_and_its_uses() {
        let (_dir, main, other) = package("names");
        let mut server = Server::default();
        notify(&mut server, "textDocument/didOpen", &main);
        // Columns count UTF-16 code units: "鮎" is one, "🎣" is two. A
        // server that counts bytes or characters points beside the name.
        let line = MAIN.lines().nth(7).unwrap();
        let col = |needle: &str| line[..line.find(needle).unwrap()].encode_utf16().count() + 1;
        // A function of another file of the package.
        let at = col("sum");
        let sum = ask(&mut server, "textDocument/definition", &main, 8, at + 1);
        assert_eq!(places(&sum), ["other.ayu:3:4-7"]);
        let uses = ask(&mut server, "textDocument/references", &main, 8, at + 1);
        assert_eq!(
            places(&uses),
            [
                "other.ayu:3:4-7".to_string(),
                format!("main.ayu:8:{at}-{}", at + 3)
            ]
        );
        // A variable, from a use after the characters outside ASCII.
        let at = col("p.double");
        let p = ask(&mut server, "textDocument/definition", &main, 8, at);
        assert_eq!(places(&p), ["main.ayu:7:7-8"]);
        // A method: the one of the value's type.
        let at = col("double");
        let double = ask(&mut server, "textDocument/definition", &main, 8, at);
        assert_eq!(places(&double), ["other.ayu:8:6-12"]);
        // A type, from where it is written as a type.
        let point = ask(&mut server, "textDocument/definition", &other, 3, 12);
        assert_eq!(places(&point), ["main.ayu:1:8-13"]);
        let uses = places(&ask(&mut server, "textDocument/references", &other, 3, 12));
        assert!(uses.contains(&"main.ayu:7:11-16".to_string()), "{uses:?}");
        assert!(uses.contains(&"other.ayu:7:6-11".to_string()), "{uses:?}");
        // A parameter, in its function only: `p` of `main` is another.
        let uses = places(&ask(&mut server, "textDocument/references", &other, 5, 3));
        assert_eq!(
            uses,
            [
                "other.ayu:3:8-9",
                "other.ayu:4:12-13",
                "other.ayu:5:3-4",
                "other.ayu:5:9-10"
            ]
        );
    }

    #[test]
    fn a_field_leads_to_its_declaration_and_its_uses() {
        let dir = Scratch::new("fields");
        let src = "\
struct P {
  x: Int
}

struct Q {
  // Across.
  x: Int
}

fn first(P { x }: P) -> Int = x

pub fn main() with Stdio {
  let p = P { x: 1 }
  let q = Q { x: 2 }
  print(p.x + q.x + first(p))
}
";
        let file = dir.write("main.ayu", src);
        let mut server = Server::default();
        notify(&mut server, "textDocument/didOpen", &file);
        // A read, a literal and a pattern name the field of their struct:
        // `Q`'s `x` is another.
        let read = ask(&mut server, "textDocument/definition", &file, 15, 11);
        assert_eq!(places(&read), ["main.ayu:2:3-4"]);
        let other = ask(&mut server, "textDocument/definition", &file, 15, 17);
        assert_eq!(places(&other), ["main.ayu:7:3-4"]);
        let uses = places(&ask(&mut server, "textDocument/references", &file, 2, 3));
        assert_eq!(
            uses,
            [
                "main.ayu:2:3-4",
                "main.ayu:10:14-15",
                "main.ayu:13:15-16",
                "main.ayu:15:11-12"
            ]
        );
        // Hover names the field's struct, and says the comment above it.
        let shown = hover_text(&ask(&mut server, "textDocument/hover", &file, 15, 17));
        assert_eq!(shown, "```ayu\nQ.x: Int\n```\n\nAcross.");
        let shown = hover_text(&ask(&mut server, "textDocument/hover", &file, 15, 11));
        assert_eq!(shown, "```ayu\nP.x: Int\n```");
    }

    #[test]
    fn names_inside_a_closure_lead_to_their_definitions() {
        let dir = Scratch::new("closure");
        let src = "\
pub fn main() with Stdio {
  let base = 10
  let f = fn(x: Int) -> Int {
    let y = x + 1
    y + base
  }
  print(f(1) + base)
}
";
        let file = dir.write("main.ayu", src);
        let mut server = Server::default();
        notify(&mut server, "textDocument/didOpen", &file);
        // A parameter of the closure, and a `let` inside it.
        let x = ask(&mut server, "textDocument/definition", &file, 4, 13);
        assert_eq!(places(&x), ["main.ayu:3:14-15"]);
        let y = ask(&mut server, "textDocument/definition", &file, 5, 5);
        assert_eq!(places(&y), ["main.ayu:4:9-10"]);
        let uses = places(&ask(&mut server, "textDocument/references", &file, 4, 9));
        assert_eq!(uses, ["main.ayu:4:9-10", "main.ayu:5:5-6"]);
        // A variable of the function around it, used inside and outside.
        let base = ask(&mut server, "textDocument/definition", &file, 5, 9);
        assert_eq!(places(&base), ["main.ayu:2:7-11"]);
        let uses = places(&ask(&mut server, "textDocument/references", &file, 2, 7));
        assert!(uses.contains(&"main.ayu:5:9-13".to_string()), "{uses:?}");
        assert!(uses.contains(&"main.ayu:7:16-20".to_string()), "{uses:?}");
        // Its type, from inside the closure.
        let said = hover_text(&ask(&mut server, "textDocument/hover", &file, 4, 13));
        assert!(said.contains("`x: Int`"), "{said}");
        let said = hover_text(&ask(&mut server, "textDocument/hover", &file, 5, 5));
        assert!(said.contains("`y: Int`"), "{said}");
    }

    #[test]
    fn hover_says_the_signature_the_contract_and_the_comment() {
        let (_dir, main, _other) = package("hover");
        let mut server = Server::default();
        notify(&mut server, "textDocument/didOpen", &main);
        let line = MAIN.lines().nth(7).unwrap();
        let at = line[..line.find("sum").unwrap()].encode_utf16().count() + 1;
        let said = hover_text(&ask(&mut server, "textDocument/hover", &main, 8, at));
        assert!(said.contains("fn sum(p: Point) -> Int"), "{said}");
        assert!(said.contains("requires p.x >= 0"), "{said}");
        assert!(said.contains("The two added.\nNever negative"), "{said}");
        // A type is shown with its fields.
        let said = hover_text(&ask(&mut server, "textDocument/hover", &main, 7, 12));
        assert!(
            said.contains("struct Point {\n  x: Int\n  y: Int\n}"),
            "{said}"
        );
        // A local is shown with its type, which the source does not write.
        let said = hover_text(&ask(&mut server, "textDocument/hover", &main, 8, 26));
        assert!(said.contains("let p = Point"), "{said}");
        assert!(said.contains("`p: Point`"), "{said}");
        // The same where it is declared.
        let said = hover_text(&ask(&mut server, "textDocument/hover", &main, 7, 7));
        assert!(said.contains("`p: Point`"), "{said}");
        // Capabilities are part of a signature.
        let said = hover_text(&ask(&mut server, "textDocument/hover", &main, 6, 9));
        assert!(said.contains("with Stdio"), "{said}");
        // Nothing is said of what is no name.
        assert_eq!(
            ask(&mut server, "textDocument/hover", &main, 5, 1),
            Value::Null
        );
    }

    /// A part's `view` alone does not show what a part deep inside it takes
    /// (SPEC §10.4), as React's `useContext` does not: its tag says it here.
    #[test]
    fn hover_on_a_tag_says_what_the_parts_inside_are_given() {
        let dir = Scratch::new("hover-given");
        let source = include_str!("../tests/data/given_orders.ayu");
        let file = dir.write("given.ayu", source);
        let mut server = Server::default();
        notify(&mut server, "textDocument/didOpen", &file);
        let mut hover = |find: &str| {
            let (k, l) = source
                .lines()
                .enumerate()
                .find(|(_, l)| l.contains(find))
                .unwrap();
            let at = l[..l.find(find).unwrap()].encode_utf16().count() + 3;
            hover_text(&ask(&mut server, "textDocument/hover", &file, k + 1, at))
        };
        let said = hover("<OrderList />");
        assert!(
            said.contains(
                "Given by `<ayu:give>`:\n\n- `lang: Lang` for OrderList > OrderRow > Total\n- `notify: fn(String) with Dom` for OrderList > OrderRow > Total"
            ),
            "{said}"
        );
        let said = hover("<Total amount");
        assert!(said.contains("- `lang: Lang` for Total"), "{said}");
    }

    #[test]
    fn hover_gives_the_type_of_an_expression() {
        let dir = Scratch::new("hover-types");
        let good = "struct P { x: Int, name: String }

fn pick[T](a: T, b: T) -> T = a

pub fn main() with Stdio {
  let p = P { x: 1, name: \"q\" }
  let n = [1, 2].len() + p.x * 2
  let words = [\"a\", \"b\"].map(fn(w) { w.len() })
  print(\"${n > 3} ${words.len()} ${p.name} ${pick(1, 2)}\")
}
";
        let file = dir.write("main.ayu", good);
        let mut server = Server::default();
        send(&mut server, &with_text("textDocument/didOpen", &file, good));
        let lines: Vec<&str> = good.lines().collect();
        let mut hover = |line: usize, find: &str, past: usize| {
            let at = lines[line - 1].find(find).unwrap() + past;
            let at = lines[line - 1][..at].encode_utf16().count() + 1;
            hover_text(&ask(&mut server, "textDocument/hover", &file, line, at))
        };
        // An operator, a literal and a field are no name: their type is said.
        assert_eq!(hover(7, "+", 0), "```ayu\nInt\n```");
        assert_eq!(hover(9, ">", 0), "```ayu\nBool\n```");
        assert_eq!(hover(6, "\"q\"", 0), "```ayu\nString\n```");
        assert_eq!(hover(7, "* 2", 2), "```ayu\nInt\n```");
        assert!(hover(9, "p.name", 3).contains("String"));
        // A method of a built-in type gives its type with what it holds.
        assert_eq!(hover(8, "map", 1), "```ayu\nArray[Int]\n```");
        // A call of a generic function says what it gives here.
        let said = hover(9, "pick", 1);
        assert!(said.contains("fn pick[T](a: T, b: T) -> T"), "{said}");
        assert!(said.contains("This call gives `Int`."), "{said}");
        // A variable is still said by its name, once.
        let said = hover(7, "n =", 0);
        assert!(
            said.contains("`n: Int`") && !said.contains("```ayu\nInt"),
            "{said}"
        );
    }

    #[test]
    fn hover_on_a_hole_says_what_fills_it() {
        let dir = Scratch::new("hover-holes");
        let good = "fn twice(n: Int) -> Int = n * 2

fn half(n: Int) -> Int
  requires n >= 0
  ensures result <= n
{
  var k = n
  k = k - 1
  ?half_of
}

fn greet(name: String) with Stdio {
  print(?greeting)
}

pub fn main() with Stdio {
  print(half(4))
  greet(\"a\")
}
";
        let file = dir.write("main.ayu", good);
        let mut server = Server::default();
        send(&mut server, &with_text("textDocument/didOpen", &file, good));
        let lines: Vec<&str> = good.lines().collect();
        let mut hover = |line: usize, find: &str, past: usize| {
            let at = lines[line - 1].find(find).unwrap() + past + 1;
            hover_text(&ask(&mut server, "textDocument/hover", &file, line, at))
        };
        // On `?`, on the name, and just after it.
        let said = hover(9, "?half_of", 0);
        for past in [3, 8] {
            assert_eq!(hover(9, "?half_of", past), said);
        }
        assert!(said.starts_with("```ayu\n?half_of: Int\n```"), "{said}");
        assert!(said.contains("A hole in `half`"), "{said}");
        assert!(said.contains("- capabilities: none (pure)"), "{said}");
        assert!(
            said.contains("- in scope: `n: Int`, `var k: Int`"),
            "{said}"
        );
        assert!(said.contains("- requires: `n >= 0`"), "{said}");
        assert!(said.contains("- ensures: `result <= n`"), "{said}");
        assert!(
            said.contains("- can call: `fn twice(n: Int) -> Int`"),
            "{said}"
        );
        // A function with a capability: its hole may use it, and call what
        // needs it.
        let said = hover(13, "?greeting", 1);
        assert!(said.starts_with("```ayu\n?greeting: "), "{said}");
        assert!(said.contains("- capabilities: `Stdio`"), "{said}");
        assert!(said.contains("- in scope: `name: String`"), "{said}");
        assert!(said.contains("fn greet(name: String) with Stdio"), "{said}");
    }

    #[test]
    fn symbols_are_the_items_of_the_file() {
        let (_dir, main, other) = package("symbols");
        let mut server = Server::default();
        let names = |server: &mut Server, file: &Path| -> Vec<String> {
            let message = obj(vec![
                ("jsonrpc", text("2.0")),
                ("id", num(1)),
                ("method", text("textDocument/documentSymbol")),
                (
                    "params",
                    obj(vec![(
                        "textDocument",
                        obj(vec![("uri", text(&uri_of(file)))]),
                    )]),
                ),
            ]);
            let reply = crate::json::parse(&server.handle(&message.render())[0]).unwrap();
            let Some(Value::Arr(list)) = reply.get("result") else {
                panic!("{reply:?}");
            };
            list.iter()
                .map(|s| s.get("name").unwrap().as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(names(&mut server, &main), ["Point", "main"]);
        assert_eq!(names(&mut server, &other), ["sum", "double"]);
    }

    #[test]
    fn a_file_of_the_compiler_is_not_checked_by_itself() {
        // A standard package is compiled into every program, with the
        // prelude around it: alone it would be all errors.
        let dir = Scratch::new("compiler");
        dir.write("Cargo.toml", "");
        let std = dir.write(
            "src/std/thing/thing.ayu",
            "pub fn f() -> Int = undefined_here()\n",
        );
        assert_eq!(program_of(&std), None);
        let mut server = Server::default();
        let messages = notify(&mut server, "textDocument/didOpen", &std);
        assert_eq!(published(&messages, &std).unwrap(), Vec::<String>::new());
        // A file by itself, and one in a module.
        let alone = dir.write("examples/a.ayu", "pub fn main() {}\n");
        assert_eq!(program_of(&alone), Some(alone.clone()));
        dir.write("app/ayu.toml", "[package]\nname = \"app\"\n");
        let inner = dir.write("app/api/api.ayu", "pub fn f() -> Int = 1\n");
        assert_eq!(program_of(&inner), Some(dir.0.join("app/api")));
    }

    /// A notification that gives `path`'s whole text, as an editor sends it.
    fn with_text(method: &str, path: &Path, text: &str) -> Value {
        let document = obj(vec![("uri", super::text(&uri_of(path)))]);
        let params = match method {
            "textDocument/didChange" => obj(vec![
                ("textDocument", document),
                (
                    "contentChanges",
                    Value::Arr(vec![obj(vec![("text", super::text(text))])]),
                ),
            ]),
            _ => {
                let Value::Obj(mut members) = document else {
                    unreachable!()
                };
                members.push(("text".to_string(), super::text(text)));
                obj(vec![("textDocument", Value::Obj(members))])
            }
        };
        obj(vec![
            ("jsonrpc", super::text("2.0")),
            ("method", super::text(method)),
            ("params", params),
        ])
    }

    fn send(server: &mut Server, message: &Value) -> Vec<Value> {
        server
            .handle(&message.render())
            .iter()
            .map(|m| crate::json::parse(m).unwrap())
            .collect()
    }

    #[test]
    fn what_the_editor_holds_is_checked_before_it_is_saved() {
        let dir = Scratch::new("unsaved");
        let file = dir.write(
            "main.ayu",
            "pub fn main() with Stdio {\n  print(1 + true)\n}\n",
        );
        // Not on disk: a function, used on the fifth line.
        let good =
            "fn two() -> Int = 2\n\npub fn main() with Stdio {\n  print(1)\n  print(two())\n}\n";
        let mut server = Server::default();
        // Opened with text that differs from the disk's: the text counts.
        let opened = send(&mut server, &with_text("textDocument/didOpen", &file, good));
        assert_eq!(published(&opened, &file).unwrap(), Vec::<String>::new());
        // Where a name is defined is found in the held text too.
        let two = ask(&mut server, "textDocument/definition", &file, 5, 10);
        assert_eq!(places(&two), ["main.ayu:1:4-7"]);
        // A change, not saved, that breaks the fourth line.
        let broken = good.replace("print(1)", "print(2 + \"a\")");
        let changed = send(
            &mut server,
            &with_text("textDocument/didChange", &file, &broken),
        );
        let found = published(&changed, &file).unwrap();
        assert!(found.len() == 1 && found[0].starts_with("4:"), "{found:?}");
        // Closed without saving: the disk's text counts again.
        let closed = send(&mut server, &with_text("textDocument/didClose", &file, ""));
        let found = published(&closed, &file).unwrap();
        assert!(found.len() == 1 && found[0].starts_with("2:"), "{found:?}");
    }

    #[test]
    fn a_change_is_left_unchecked_when_the_next_message_is_a_later_one() {
        let one = Path::new("/a/one.ayu");
        let two = Path::new("/a/two.ayu");
        let change = |p: &Path| with_text("textDocument/didChange", p, "x").render();
        let open = with_text("textDocument/didOpen", one, "x").render();
        assert!(superseded(&change(one), Some(&change(one))));
        // Another file's change, an open, or nothing after it: it is checked.
        assert!(!superseded(&change(one), Some(&change(two))));
        assert!(!superseded(&change(one), Some(&open)));
        assert!(!superseded(&open, Some(&change(one))));
        assert!(!superseded(&change(one), None));
    }

    #[test]
    fn changes_that_wait_together_end_with_the_last() {
        let dir = Scratch::new("coalesce");
        let file = dir.write("main.ayu", "pub fn main() with Stdio {\n  print(1)\n}\n");
        let frame = |v: Value| {
            let s = v.render();
            format!("Content-Length: {}\r\n\r\n{s}", s.len())
        };
        let input = [
            frame(with_text(
                "textDocument/didOpen",
                &file,
                "pub fn main() with Stdio {\n  print(1)\n}\n",
            )),
            frame(with_text(
                "textDocument/didChange",
                &file,
                "pub fn main() with Stdio {\n  print(1 + true)\n}\n",
            )),
            frame(with_text(
                "textDocument/didChange",
                &file,
                "pub fn main() with Stdio {\n  print(1 + 2)\n}\n",
            )),
            frame(with_text(
                "textDocument/didChange",
                &file,
                "pub fn main() with Stdio {\n\n  print(1 + \"a\")\n}\n",
            )),
        ]
        .concat();
        let mut output = Vec::new();
        serve(std::io::Cursor::new(input.into_bytes()), &mut output).unwrap();
        let output = String::from_utf8(output).unwrap();
        // However many were checked, the last diagnostics are the last
        // change's: its error is on the third line.
        assert!(
            output.matches("publishDiagnostics").count() <= 4,
            "{output}"
        );
        let last = output.rsplit("Content-Length").next().unwrap();
        assert!(last.contains("\"line\":2"), "{last}");
    }

    /// The labels completion offers at a position, in its order.
    fn offered(server: &mut Server, path: &Path, line: usize, col: usize) -> Vec<String> {
        let Value::Arr(list) = ask(server, "textDocument/completion", path, line, col) else {
            panic!("not a list");
        };
        list.iter()
            .map(|c| c.get("label").unwrap().as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn completion_offers_what_fits_where_the_cursor_is() {
        let dir = Scratch::new("complete");
        let good = "import \"std/http\"

struct Point {
  x: Int,
  y: Int,
}

impl Point {
  fn norm(self) -> Int = self.x * self.x + self.y * self.y
  fn origin() -> Point = Point { x: 0, y: 0 }
}

fn read_it() -> Int with Fs = 1

fn rows() -> Int = 2

pub fn main() with Stdio {
  let p = Point { x: 1, y: 2 }
  let total = rows()
  print(p.norm() + total + http.empty(200).status)
}
";
        let file = dir.write("main.ayu", good);
        let mut server = Server::default();
        let opened = send(&mut server, &with_text("textDocument/didOpen", &file, good));
        // It checks: the linter's warnings, no error.
        let found = published(&opened, &file).unwrap();
        assert!(
            found.iter().all(|d| d.split(' ').nth(1) == Some("2")),
            "{found:?}"
        );
        // Lines being written, which do not check: what is known comes from
        // the text that did.
        let lines = ["  p.", "  r", "  http.no", "  Point.", "fn f() with Net, "];
        let editing = good.replacen("  print(", &format!("{}\n  print(", lines.join("\n")), 1);
        send(
            &mut server,
            &with_text("textDocument/didChange", &file, &editing),
        );
        let at = |n: usize| 20 + n;
        // A value: its fields and its methods that take `self`.
        assert_eq!(offered(&mut server, &file, at(0), 5), ["x", "y", "norm"]);
        // Locals, nearest first, then the program's functions, the
        // prelude's, and keywords. `read_it` needs `Fs`, which `main` does
        // not have.
        let r = offered(&mut server, &file, at(1), 4);
        assert_eq!(r.first().map(String::as_str), Some("rows"), "{r:?}");
        assert!(r.contains(&"read_line".to_string()), "{r:?}");
        assert_eq!(&r[r.len() - 2..], ["return", "requires"], "{r:?}");
        assert!(!r.contains(&"read_it".to_string()), "{r:?}");
        let near = offered(&mut server, &file, at(1), 3);
        assert_eq!(&near[..3], ["total", "p", "rows"], "{near:?}");
        // A package: its public functions, not its private ones.
        assert_eq!(offered(&mut server, &file, at(2), 10), Vec::<String>::new());
        let http = offered(&mut server, &file, at(2), 8);
        assert!(
            http.contains(&"empty".to_string()) && !http.contains(&"no_route".to_string()),
            "{http:?}"
        );
        // A type: its associated functions.
        assert_eq!(offered(&mut server, &file, at(3), 9), ["origin"]);
        // A `with` list: the capabilities.
        let caps = offered(&mut server, &file, at(4), 18);
        assert!(
            caps.contains(&"Net".to_string()) && caps.contains(&"Fs".to_string()),
            "{caps:?}"
        );
    }

    /// What renaming the name at a position to `new` does: each file's
    /// text after it, or why it is refused.
    fn renamed(
        server: &mut Server,
        path: &Path,
        line: usize,
        col: usize,
        new: &str,
    ) -> Result<String, String> {
        let message = obj(vec![
            ("jsonrpc", text("2.0")),
            ("id", num(1)),
            ("method", text("textDocument/rename")),
            (
                "params",
                obj(vec![
                    ("textDocument", obj(vec![("uri", text(&uri_of(path)))])),
                    (
                        "position",
                        obj(vec![("line", num(line - 1)), ("character", num(col - 1))]),
                    ),
                    ("newName", text(new)),
                ]),
            ),
        ]);
        let reply = crate::json::parse(&server.handle(&message.render())[0]).unwrap();
        if let Some(e) = reply.get("error") {
            return Err(e.get("message").unwrap().as_str().unwrap().to_string());
        }
        let Some(Value::Obj(changes)) = reply.get("result").unwrap().get("changes") else {
            panic!("{reply:?}");
        };
        // Applied as an editor would: from the end of the file.
        let (uri, Value::Arr(edits)) = &changes[0] else {
            panic!("{changes:?}");
        };
        assert_eq!(changes.len(), 1, "{changes:?}");
        let file = path_of(uri).unwrap();
        let mut lines: Vec<String> = crate::sources::read(&file)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        let mut edits: Vec<(usize, usize, usize, String)> = edits
            .iter()
            .map(|e| {
                let range = e.get("range").unwrap();
                let (start, end) = (range.get("start").unwrap(), range.get("end").unwrap());
                (
                    number(start, "line"),
                    number(start, "character"),
                    number(end, "character"),
                    e.get("newText").unwrap().as_str().unwrap().to_string(),
                )
            })
            .collect();
        edits.sort_by_key(|e| std::cmp::Reverse((e.0, e.1)));
        for (line, from, to, new) in edits {
            lines[line].replace_range(from..to, &new);
        }
        Ok(lines.join("\n"))
    }

    #[test]
    fn a_rename_changes_every_place_and_keeps_the_program_checking() {
        let dir = Scratch::new("rename");
        let source = "struct P {
  x: Int,
}

fn first(P { x }: P) -> Int = x

fn twice(n: Int) -> Int {
  let doubled = n + n
  doubled
}

pub fn main() with Stdio {
  let p = P { x: 1 }
  print(twice(first(p)) + p.x)
}
";
        let file = dir.write("main.ayu", source);
        let mut server = Server::default();
        notify(&mut server, "textDocument/didOpen", &file);
        // A function: its declaration and its calls.
        let out = renamed(&mut server, &file, 7, 4, "double").unwrap();
        assert!(
            out.contains("fn double(n: Int)") && out.contains("print(double(first(p))"),
            "{out}"
        );
        // A local.
        let out = renamed(&mut server, &file, 9, 3, "sum").unwrap();
        assert!(out.contains("let sum = n + n\n  sum\n"), "{out}");
        // A field: a pattern that names it alone keeps its variable.
        let out = renamed(&mut server, &file, 2, 3, "left").unwrap();
        assert!(out.contains("  left: Int,"), "{out}");
        assert!(
            out.contains("fn first(P { left: x }: P) -> Int = x"),
            "{out}"
        );
        assert!(
            out.contains("P { left: 1 }") && out.contains("p.left)"),
            "{out}"
        );
        // The variable of that pattern: the field stays.
        let out = renamed(&mut server, &file, 5, 31, "y").unwrap();
        assert!(out.contains("fn first(P { x: y }: P) -> Int = y"), "{out}");
        // A type.
        let out = renamed(&mut server, &file, 1, 8, "Point").unwrap();
        assert!(
            out.contains("struct Point {") && out.contains("p = Point { x: 1 }"),
            "{out}"
        );
        // Refused: not a name, a reserved word, another kind of name, a
        // name that clashes, and what is inside the compiler.
        let refused = |server: &mut Server, line, col, new| {
            renamed(server, &file, line, col, new).unwrap_err()
        };
        assert!(refused(&mut server, 7, 4, "two words").contains("not a name"));
        assert!(refused(&mut server, 7, 4, "impl").contains("reserved"));
        assert!(refused(&mut server, 7, 4, "Twice").contains("lower-case"));
        assert!(refused(&mut server, 7, 4, "myFunc").contains("snake_case"));
        let clash = refused(&mut server, 7, 4, "first");
        assert!(clash.contains("would leave an error"), "{clash}");
        assert!(refused(&mut server, 8, 3, "var").contains("no name here"));
        let inside = refused(&mut server, 14, 3, "say");
        assert!(inside.contains("inside the compiler"), "{inside}");
        // Nothing was changed by asking: the file still reads as it was.
        assert_eq!(crate::sources::read(&file).unwrap(), source);
    }

    #[test]
    fn formatting_is_ayu_fmt_and_says_nothing_when_formatted() {
        let dir = Scratch::new("format");
        let file = dir.write("main.ayu", "pub fn main() with Stdio {\n  print(1)\n}\n");
        let mut server = Server::default();
        let messy = "pub fn main()   with Stdio {\nprint( 1 )\n}";
        send(
            &mut server,
            &with_text("textDocument/didOpen", &file, messy),
        );
        let ask_format = |server: &mut Server| {
            let message = obj(vec![
                ("jsonrpc", text("2.0")),
                ("id", num(1)),
                ("method", text("textDocument/formatting")),
                (
                    "params",
                    obj(vec![(
                        "textDocument",
                        obj(vec![("uri", text(&uri_of(&file)))]),
                    )]),
                ),
            ]);
            crate::json::parse(&server.handle(&message.render())[0]).unwrap()
        };
        let reply = ask_format(&mut server);
        let Some(Value::Arr(edits)) = reply.get("result") else {
            panic!("{reply:?}");
        };
        let edit = &edits[0];
        assert_eq!(
            edit.get("newText").and_then(Value::as_str),
            Some(crate::fmt::format(messy).unwrap().as_str())
        );
        let end = edit.get("range").unwrap().get("end").unwrap();
        assert_eq!(number(end, "line"), 3);
        // Formatted already: no edit.
        let good = crate::fmt::format(messy).unwrap();
        send(
            &mut server,
            &with_text("textDocument/didChange", &file, &good),
        );
        assert_eq!(
            ask_format(&mut server).get("result"),
            Some(&Value::Arr(Vec::new()))
        );
        // What does not lex is not formatted, and says where.
        send(
            &mut server,
            &with_text(
                "textDocument/didChange",
                &file,
                "pub fn main() {\n  print(\"abc\n}\n",
            ),
        );
        let refused = ask_format(&mut server);
        let message = refused.get("error").unwrap().get("message").unwrap();
        assert!(message.as_str().unwrap().contains("line 2"), "{message:?}");
    }

    #[test]
    fn completion_offers_another_package_s_methods_only_if_pub() {
        // `Prefix.full_bits` is std/ip's own; `bits` is `pub`. A method of
        // the program's own type is offered whether `pub` or not.
        let dir = Scratch::new("complete-pub-methods");
        let good = "import \"std/ip\"

struct Box { n: Int }

impl Box {
  fn inner(self) -> Int = self.n
  fn make() -> Box = Box { n: 1 }
  pub fn shown(self) -> Int = self.n
}

fn width(p: ip.Prefix) -> Int {
  p.bits()
}

pub fn main() with Stdio {
  let b = Box.make()
  print(b.inner())
}
";
        let file = dir.write("main.ayu", good);
        let mut server = Server::default();
        send(&mut server, &with_text("textDocument/didOpen", &file, good));
        let editing = good
            .replacen("  p.bits()", "  p.\n  p.bits()", 1)
            .replacen("  print(", "  b.\n  Box.\n  print(", 1)
            .replacen("\n\nstruct Box", "\nBox.\nstruct Box", 1);
        send(
            &mut server,
            &with_text("textDocument/didChange", &file, &editing),
        );
        let prefix = offered(&mut server, &file, 12, 5);
        assert!(prefix.contains(&"bits".to_string()), "{prefix:?}");
        assert!(!prefix.contains(&"full_bits".to_string()), "{prefix:?}");
        let own = offered(&mut server, &file, 18, 5);
        assert!(own.contains(&"inner".to_string()), "{own:?}");
        assert!(own.contains(&"shown".to_string()), "{own:?}");
        let assoc = offered(&mut server, &file, 19, 7);
        assert!(assoc.contains(&"make".to_string()), "{assoc:?}");
        // Above every function, the file's package is still its own.
        let outside = offered(&mut server, &file, 2, 5);
        assert!(outside.contains(&"make".to_string()), "{outside:?}");
    }

    #[test]
    fn completion_offers_with_and_not_the_names_it_stands_for() {
        // `derives With` writes a method for each field, `?with_x`, which only
        // the compiler calls: `p.with(x: 1, y: 2)` is what is written.
        let dir = Scratch::new("complete-with");
        let good = "struct P derives With {
  x: Int,
  f: fn(Int) -> Int,
}

pub fn main() with Stdio {
  let p = P { x: 1, f: fn(n: Int) -> Int { n } }
  print(p.x)
}
";
        let file = dir.write("main.ayu", good);
        let mut server = Server::default();
        send(&mut server, &with_text("textDocument/didOpen", &file, good));
        let editing = good.replacen("  print(", "  p.\n  p.with(\n  ?\n  print(", 1);
        send(
            &mut server,
            &with_text("textDocument/didChange", &file, &editing),
        );
        assert_eq!(offered(&mut server, &file, 8, 5), ["x", "f", "with"]);
        let help = ask(&mut server, "textDocument/signatureHelp", &file, 9, 10);
        let Some(Value::Arr(found)) = help.get("signatures") else {
            panic!("no signature");
        };
        assert_eq!(
            found[0].get("label").unwrap().as_str(),
            Some("fn with(self, x: Int, f: fn(Int) -> Int) -> P")
        );
        let program = crate::check(good).unwrap();
        assert!(program.signatures.iter().all(|s| !s.name.contains('?')));
    }

    #[test]
    fn completion_offers_the_methods_of_built_in_types() {
        let dir = Scratch::new("complete-built-in");
        let good = "pub fn main() with Stdio {
  let word = \"a,b\"
  let n = 3
  print(word.len() + n)
}
";
        let file = dir.write("main.ayu", good);
        let mut server = Server::default();
        send(&mut server, &with_text("textDocument/didOpen", &file, good));
        let editing = good.replacen("  print(", "  word.sp\n  n.\n  print(", 1);
        send(
            &mut server,
            &with_text("textDocument/didChange", &file, &editing),
        );
        assert_eq!(offered(&mut server, &file, 4, 10), ["split", "split_once"]);
        let int = offered(&mut server, &file, 5, 5);
        assert!(int.contains(&"to_float".to_string()), "{int:?}");
        assert!(!int.contains(&"split".to_string()), "{int:?}");
    }

    #[test]
    fn signature_help_marks_the_parameter_being_written() {
        let dir = Scratch::new("signature");
        let good = "struct P {
  x: Int,
}

impl P {
  fn moved(self, dx: Int, dy: Int) -> P = P { x: self.x + dx + dy }
}

fn area(width: Int, height: Int) -> Int = width * height

pub fn main() with Stdio {
  let p = P { x: 1 }
  let word = \"a,b\"
  print(area(2, 3) + p.moved(1, 2).x + word.len())
}
";
        let file = dir.write("main.ayu", good);
        let mut server = Server::default();
        send(&mut server, &with_text("textDocument/didOpen", &file, good));
        let writing = good.replacen(
            "  print(",
            "  area(1, \n  p.moved(\n  word.split(\n  print(",
            1,
        );
        send(
            &mut server,
            &with_text("textDocument/didChange", &file, &writing),
        );
        let help = |server: &mut Server, line, col| {
            let found = ask(server, "textDocument/signatureHelp", &file, line, col);
            let label = found.get("signatures").map(|s| match s {
                Value::Arr(list) => list[0].get("label").unwrap().as_str().unwrap().to_string(),
                _ => panic!(),
            });
            (
                label,
                found
                    .get("activeParameter")
                    .map(|_| number(&found, "activeParameter")),
            )
        };
        // The second argument of a function.
        let (label, active) = help(&mut server, 14, 11);
        assert_eq!(
            label.as_deref(),
            Some("fn area(width: Int, height: Int) -> Int")
        );
        assert_eq!(active, Some(1));
        // A method: `self` is not an argument written.
        let (label, active) = help(&mut server, 15, 11);
        let label = label.unwrap_or_default();
        assert!(
            label.contains("fn moved(self, dx: Int, dy: Int)"),
            "{label}"
        );
        assert_eq!(active, Some(0));
        // A built-in type's method.
        let (label, active) = help(&mut server, 16, 14);
        let label = label.unwrap_or_default();
        assert!(label.contains("split(self"), "{label}");
        assert_eq!(active, Some(0));
        // Outside a call: nothing.
        assert_eq!(
            ask(&mut server, "textDocument/signatureHelp", &file, 12, 5),
            Value::Null
        );
    }

    #[test]
    fn semantic_tokens_tell_names_apart_by_what_they_are() {
        let dir = Scratch::new("semantic");
        let good = "import \"std/http\"

enum Shape {
  Dot,
}

struct P {
  x: Int,
}

fn grow(p: P, by: Int) -> P with Stdio {
  let bigger = p.x + by
  print(bigger)
  P { x: bigger }
}

pub fn main() with Stdio {
  let s = Dot
  print(grow(P { x: 1 }, http.empty(200).status).x)
}
";
        let file = dir.write("main.ayu", good);
        let mut server = Server::default();
        send(&mut server, &with_text("textDocument/didOpen", &file, good));
        let message = obj(vec![
            ("jsonrpc", text("2.0")),
            ("id", num(1)),
            ("method", text("textDocument/semanticTokens/full")),
            (
                "params",
                obj(vec![(
                    "textDocument",
                    obj(vec![("uri", text(&uri_of(&file)))]),
                )]),
            ),
        ]);
        let reply = crate::json::parse(&server.handle(&message.render())[0]).unwrap();
        let Some(Value::Arr(data)) = reply.get("result").unwrap().get("data") else {
            panic!("{reply:?}");
        };
        let n: Vec<usize> = data
            .iter()
            .map(|v| match v {
                Value::Num(n) => *n as usize,
                _ => panic!(),
            })
            .collect();
        let lines: Vec<&str> = good.lines().collect();
        let types = [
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
        let (mut line, mut col) = (0, 0);
        let mut found = Vec::new();
        for t in n.chunks(5) {
            if t[0] > 0 {
                (line, col) = (line + t[0], t[1]);
            } else {
                col += t[1];
            }
            let word: String = lines[line].chars().skip(col).take(t[2]).collect();
            let declared = if t[4] == 1 { "*" } else { "" };
            found.push(format!("{word}:{}{declared}", types[t[3]]));
        }
        let found = found.join(" ");
        for expected in [
            "Shape:type",
            "Dot:enumMember",
            "grow:function*",
            "p:parameter",
            "P:type",
            "by:parameter",
            "Stdio:interface",
            "bigger:variable*",
            "x:property",
            "print:function",
            "http:namespace",
            "empty:function",
            "status:property",
            "s:variable*",
        ] {
            assert!(found.contains(expected), "{expected} in {found}");
        }
    }

    #[test]
    fn inlay_hints_give_the_types_the_source_does_not_write() {
        let dir = Scratch::new("inlay");
        let good = "pub fn main() with Stdio {
  let n = 3
  let named: Int = 4
  let words = [\"a\", \"b\"].map(fn(w) { w.len() })
  print(n + named + words.len())
}
";
        let file = dir.write("main.ayu", good);
        let mut server = Server::default();
        send(&mut server, &with_text("textDocument/didOpen", &file, good));
        let message = obj(vec![
            ("jsonrpc", text("2.0")),
            ("id", num(1)),
            ("method", text("textDocument/inlayHint")),
            (
                "params",
                obj(vec![(
                    "textDocument",
                    obj(vec![("uri", text(&uri_of(&file)))]),
                )]),
            ),
        ]);
        let reply = crate::json::parse(&server.handle(&message.render())[0]).unwrap();
        let Some(Value::Arr(hints)) = reply.get("result") else {
            panic!("{reply:?}");
        };
        let found: Vec<String> = hints
            .iter()
            .map(|h| {
                let at = h.get("position").unwrap();
                format!(
                    "{}:{}{}",
                    number(at, "line") + 1,
                    number(at, "character") + 1,
                    h.get("label").unwrap().as_str().unwrap()
                )
            })
            .collect();
        // `named` writes its type; the closure's `w` gets one.
        assert_eq!(
            found,
            ["2:8: Int", "4:12: Array[Int]", "4:34: String"],
            "{found:?}"
        );
    }

    #[test]
    fn a_lint_fix_is_a_quick_fix_while_its_text_is_current() {
        let dir = Scratch::new("actions");
        let good = "pub fn main() with Stdio {\n  var n = 3\n  print(n)\n}\n";
        let file = dir.write("main.ayu", good);
        let mut server = Server::default();
        let opened = send(&mut server, &with_text("textDocument/didOpen", &file, good));
        assert!(published(&opened, &file).unwrap().len() == 1, "{opened:?}");
        let actions = |server: &mut Server| {
            let message = obj(vec![
                ("jsonrpc", text("2.0")),
                ("id", num(1)),
                ("method", text("textDocument/codeAction")),
                (
                    "params",
                    obj(vec![
                        ("textDocument", obj(vec![("uri", text(&uri_of(&file)))])),
                        (
                            "range",
                            obj(vec![
                                ("start", obj(vec![("line", num(1)), ("character", num(0))])),
                                ("end", obj(vec![("line", num(1)), ("character", num(5))])),
                            ]),
                        ),
                    ]),
                ),
            ]);
            let reply = crate::json::parse(&server.handle(&message.render())[0]).unwrap();
            match reply.get("result") {
                Some(Value::Arr(list)) => list.clone(),
                other => panic!("{other:?}"),
            }
        };
        let found = actions(&mut server);
        assert_eq!(found.len(), 1, "{found:?}");
        let rendered = found[0].render();
        // `var` becomes `let`: the edit replaces the word on line 2.
        assert!(rendered.contains("\"kind\":\"quickfix\""), "{rendered}");
        assert!(rendered.contains("\"newText\":\"let\""), "{rendered}");
        assert!(
            rendered.contains("\"start\":{\"line\":1,\"character\":2}"),
            "{rendered}"
        );
        // Once the text changes, the bytes no longer match: no fix until
        // the next diagnostics.
        server.generation += 1;
        assert!(actions(&mut server).is_empty());
    }

    #[test]
    fn completion_and_signature_help_know_the_prelude_functions() {
        let dir = Scratch::new("complete-prelude");
        let good = "pub fn main() with Stdio {\n  print(1)\n}\n";
        let file = dir.write("main.ayu", good);
        let mut server = Server::default();
        send(&mut server, &with_text("textDocument/didOpen", &file, good));
        let editing = good.replacen("  print(", "  read_\n  log_info(\n  pr\n  print(", 1);
        send(
            &mut server,
            &with_text("textDocument/didChange", &file, &editing),
        );
        // `read_line` needs only `Stdio`; `read_file` needs `Fs`, which
        // `main` does not have.
        let read = offered(&mut server, &file, 2, 8);
        assert!(read.contains(&"read_line".to_string()), "{read:?}");
        assert!(!read.contains(&"read_file".to_string()), "{read:?}");
        let help = ask(&mut server, "textDocument/signatureHelp", &file, 3, 12);
        assert!(help.render().contains("log_info("), "{help:?}");
        // Those the compiler builds in.
        let built_in = offered(&mut server, &file, 4, 5);
        assert!(built_in.contains(&"print".to_string()), "{built_in:?}");
        let help = ask(&mut server, "textDocument/signatureHelp", &file, 5, 9);
        assert!(help.render().contains("print("), "{help:?}");
    }

    /// The words of `text` that look like Ayu words (lower-case letters).
    fn lower_words(text: &str) -> BTreeSet<String> {
        text.split(|c: char| !(c.is_ascii_lowercase() || c == '_'))
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// The text between `from` and the first `to` after it.
    fn between<'a>(text: &'a str, from: &str, to: &str) -> &'a str {
        let at = text.find(from).unwrap_or_else(|| panic!("no {from:?}")) + from.len();
        let rest = &text[at..];
        &rest[..rest
            .find(to)
            .unwrap_or_else(|| panic!("no {to:?} after {from:?}"))]
    }

    /// The editors' grammars colour exactly the compiler's words: every
    /// reserved one (SPEC §3), and beside them only words that have a
    /// meaning in their place. A word the language gains or drops fails
    /// here until the editors follow.
    #[test]
    fn the_editors_know_the_compiler_s_words() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("editors");
        let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
        let reserved: BTreeSet<String> = crate::lexer::KEYWORDS
            .iter()
            .chain(crate::parser::RESERVED.iter())
            .map(|w| w.to_string())
            .collect();
        let allowed: BTreeSet<String> = reserved
            .iter()
            .cloned()
            .chain(crate::parser::CONTEXTUAL.iter().map(|w| w.to_string()))
            .collect();
        let built_in: BTreeSet<String> = crate::typeck::BUILT_IN_TYPES
            .iter()
            .map(|w| w.to_string())
            .collect();

        // Vim: its `syntax keyword` lines, types apart.
        let vim = read("vim/syntax/ayu.vim");
        let mut vim_words = BTreeSet::new();
        let mut vim_types = BTreeSet::new();
        for line in vim.lines() {
            let mut parts = line.split_whitespace();
            if (parts.next(), parts.next()) != (Some("syntax"), Some("keyword")) {
                continue;
            }
            let group = parts.next().unwrap_or_default();
            if group == "ayuTodo" {
                continue;
            }
            let into = if group == "ayuBuiltinType" {
                &mut vim_types
            } else {
                &mut vim_words
            };
            into.extend(parts.map(str::to_string));
        }
        // tree-sitter: the grammar's `_keyword` and `boolean`, and the
        // highlights' keyword list, which must be the grammar's.
        let grammar = read("tree-sitter-ayu/grammar.js");
        let mut ts_words = lower_words(between(&grammar, "_keyword: (_) =>", "),"));
        ts_words.remove("choice");
        let ts_booleans = lower_words(between(&grammar, "boolean: (_) =>", ")"));
        let highlights = read("tree-sitter-ayu/queries/highlights.scm");
        let highlighted = lower_words(between(&highlights, "\n[\n", "] @keyword"));
        assert_eq!(
            highlighted, ts_words,
            "highlights.scm's keywords are the grammar's"
        );
        ts_words.extend(ts_booleans.into_iter().filter(|w| w != "choice"));
        // VS Code: the words of its `\b(...)\b` patterns.
        let vscode = read("vscode/syntaxes/ayu.tmLanguage.json");
        let mut vscode_words = BTreeSet::new();
        for (at, _) in vscode.match_indices("\\\\b(") {
            let inside = between(&vscode[at..], "\\\\b(", ")");
            if inside
                .split('|')
                .all(|w| !w.is_empty() && w.chars().all(|c| c.is_ascii_lowercase()))
            {
                vscode_words.extend(inside.split('|').map(str::to_string));
            }
        }
        vscode_words.extend(lower_words(between(&vscode, "\"\\\\bself", "\\\\b\"")));

        for (editor, words) in [
            ("vim", &vim_words),
            ("tree-sitter", &ts_words),
            ("vscode", &vscode_words),
        ] {
            let missing: Vec<_> = reserved.difference(words).collect();
            assert!(missing.is_empty(), "{editor} does not colour {missing:?}");
            let unknown: Vec<_> = words.difference(&allowed).collect();
            assert!(
                unknown.is_empty(),
                "{editor} colours {unknown:?}, which the compiler does not keep"
            );
        }
        let missing: Vec<_> = built_in.difference(&vim_types).collect();
        assert!(
            missing.is_empty(),
            "vim does not colour the types {missing:?}"
        );
    }

    /// The Ayu files of the repository an editor may open: the examples,
    /// the tour and the tools under `x/`, each with its text.
    fn repository_files() -> Vec<PathBuf> {
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            let mut entries: Vec<PathBuf> =
                entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
            entries.sort();
            for path in entries {
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|x| x == "ayu") {
                    out.push(path);
                }
            }
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut out = Vec::new();
        for dir in ["examples", "tour", "x"] {
            walk(&root.join(dir), &mut out);
        }
        out
    }

    /// Every Ayu file of the repository, as an editor would use the server
    /// on it: what each answer points at must be in the file, and must be
    /// what it says. A change to the syntax that the server reads by its
    /// text (a call being written, a name after `.`) shows here first.
    #[test]
    fn the_server_answers_soundly_on_every_ayu_file_of_the_repository() {
        let files = repository_files();
        assert!(files.len() > 50, "{}", files.len());
        let mut checked = 0;
        for file in &files {
            let source = std::fs::read_to_string(file).unwrap();
            let lines: Vec<Vec<char>> = source.lines().map(|l| l.chars().collect()).collect();
            let mut server = Server::default();
            send(
                &mut server,
                &with_text("textDocument/didOpen", file, &source),
            );
            if server.analysis(file).program.is_err() {
                continue;
            }
            checked += 1;
            let what = |m: &str| {
                let message = obj(vec![
                    ("jsonrpc", text("2.0")),
                    ("id", num(1)),
                    ("method", text(m)),
                    (
                        "params",
                        obj(vec![(
                            "textDocument",
                            obj(vec![("uri", text(&uri_of(file)))]),
                        )]),
                    ),
                ]);
                message.render()
            };
            let at = |line: usize, units: usize| -> Option<usize> {
                // A protocol position as a character index of its line.
                let chars = lines.get(line)?;
                let mut seen = 0;
                for (i, c) in chars.iter().enumerate() {
                    if seen == units {
                        return Some(i);
                    }
                    seen += c.len_utf16();
                }
                (seen == units).then_some(chars.len())
            };
            let name = file.display();
            // Semantic tokens: each is a whole name of its line.
            let reply =
                crate::json::parse(&server.handle(&what("textDocument/semanticTokens/full"))[0])
                    .unwrap();
            let Some(Value::Arr(data)) = reply.get("result").and_then(|r| r.get("data")) else {
                panic!("{name}: {reply:?}");
            };
            let n: Vec<usize> = data
                .iter()
                .map(|v| match v {
                    Value::Num(n) => *n as usize,
                    _ => panic!(),
                })
                .collect();
            let (mut line, mut col) = (0, 0);
            for t in n.chunks(5) {
                if t[0] > 0 {
                    (line, col) = (line + t[0], t[1]);
                } else {
                    col += t[1];
                }
                let start =
                    at(line, col).unwrap_or_else(|| panic!("{name}:{}: past the line", line + 1));
                let end = at(line, col + t[2])
                    .unwrap_or_else(|| panic!("{name}:{}: past the line", line + 1));
                let word: String = lines[line][start..end].iter().collect();
                assert!(
                    !word.is_empty()
                        && word.chars().all(is_word)
                        && !lines[line].get(end).is_some_and(|c| is_word(*c)),
                    "{name}:{}:{}: token {word:?}",
                    line + 1,
                    start + 1
                );
            }
            // Inlay hints: each just after a name, and of a type.
            let reply =
                crate::json::parse(&server.handle(&what("textDocument/inlayHint"))[0]).unwrap();
            let Some(Value::Arr(hints)) = reply.get("result") else {
                panic!("{name}: {reply:?}");
            };
            for h in hints {
                let p = h.get("position").unwrap();
                let (line, units) = (number(p, "line"), number(p, "character"));
                let end =
                    at(line, units).unwrap_or_else(|| panic!("{name}:{}: past the line", line + 1));
                assert!(
                    end > 0 && is_word(lines[line][end - 1]),
                    "{name}:{}:{}: a hint not after a name",
                    line + 1,
                    end + 1
                );
                let label = h.get("label").unwrap().as_str().unwrap();
                assert!(
                    label.starts_with(": ") && label.len() > 2,
                    "{name}: {label}"
                );
            }
            // Completion after each `.`, and signature help after each `(`:
            // answers, never a failure.
            for (l, chars) in lines.iter().enumerate() {
                for (c, ch) in chars.iter().enumerate() {
                    if *ch == '.' || *ch == '(' {
                        let method = if *ch == '.' {
                            "textDocument/completion"
                        } else {
                            "textDocument/signatureHelp"
                        };
                        let units: usize = chars[..=c].iter().map(|c| c.len_utf16()).sum();
                        let reply = ask(&mut server, method, file, l + 1, units + 1);
                        assert!(
                            !matches!(reply, Value::Str(_)),
                            "{name}:{}: {reply:?}",
                            l + 1
                        );
                    }
                }
            }
        }
        assert!(checked > 40, "only {checked} files checked");
    }

    /// Renaming locals in the tour, whose lessons are small: the server
    /// offers it, the text it gives still checks, and its places are the
    /// old name's.
    #[test]
    fn renaming_a_local_in_each_lesson_keeps_it_checking() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tour");
        let mut lessons: Vec<PathBuf> = std::fs::read_dir(&root)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "ayu"))
            .collect();
        lessons.sort();
        let mut renamed_any = 0;
        for file in &lessons {
            let source = std::fs::read_to_string(file).unwrap();
            let mut server = Server::default();
            send(
                &mut server,
                &with_text("textDocument/didOpen", file, &source),
            );
            // The first `let` of the lesson that names a plain variable.
            let Some((l, c)) = source.lines().enumerate().find_map(|(l, line)| {
                let at = line.find("let ")?;
                let rest = &line[at + 4..];
                let name: String = rest.chars().take_while(|c| is_word(*c)).collect();
                (!name.is_empty() && name != "_" && name.starts_with(|c: char| c.is_lowercase()))
                    .then(|| (l + 1, line[..at + 4].chars().count() + 1))
            }) else {
                continue;
            };
            match renamed(&mut server, file, l, c, "renamed_by_test") {
                Ok(out) => {
                    renamed_any += 1;
                    assert!(out.contains("renamed_by_test"), "{}", file.display());
                    // The text the server gave checks.
                    let dir = Scratch::new("tour-rename");
                    let copy = dir.write("main.ayu", &out);
                    let mut files = Vec::new();
                    crate::check_path(&copy, crate::Mode::Test, &mut files)
                        .unwrap_or_else(|e| panic!("{}: {}", file.display(), e.message));
                }
                // Only for a reason it gives: a lesson that does not check
                // by itself, or a name it cannot change.
                Err(why) => assert!(
                    why.contains("does not check")
                        || why.contains("has an error")
                        || why.contains("not checked")
                        || why.contains("inside the compiler"),
                    "{}: {why}",
                    file.display()
                ),
            }
        }
        assert!(renamed_any > 10, "only {renamed_any} lessons renamed");
    }

    /// Two places that are no field shorthand however they look: `${x}` in
    /// a string, and a closure that captures the name (the type checker
    /// puts the capture at the closure).
    #[test]
    fn rename_leaves_interpolation_and_captures_whole() {
        let dir = Scratch::new("rename-captures");
        let good = "pub fn main() with Stdio {\n  let x = 7\n  let near = [1, 7].filter(fn(n: Int) -> Bool { n == x })\n  print(\"${x} ${near.len()}\")\n}\n";
        let file = dir.write("main.ayu", good);
        let mut server = Server::default();
        send(&mut server, &with_text("textDocument/didOpen", &file, good));
        let out = renamed(&mut server, &file, 2, 7, "seven").unwrap();
        assert_eq!(
            out,
            "pub fn main() with Stdio {\n  let seven = 7\n  let near = [1, 7].filter(fn(n: Int) -> Bool { n == seven })\n  print(\"${seven} ${near.len()}\")\n}"
        );
    }
}
