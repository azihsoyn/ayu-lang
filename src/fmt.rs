//! `ayu fmt`: the one canonical layout of Ayu source.
//!
//! The formatter works on tokens, not on the syntax tree, which has dropped
//! comments and expanded sugar (tuples, list literals, ranges, `derives`).
//! Every token keeps its text; what changes is the space between tokens:
//!
//! - Indentation is two spaces per open bracket, counting the brackets opened
//!   on one line once. A line that closes a bracket goes back to the level of
//!   the line that opened it.
//! - A line that continues the one before (after an operator, `=`, `->` or
//!   `=>`, or starting with `.method`, `|>`, `requires`, `ensures` or
//!   `with`) is indented one more level.
//! - Within a line: one space around binary operators, `=`, `->`, `=>` and
//!   `|>`, after `,` and `:`, and inside `{ }`; none inside `( )` and `[ ]`,
//!   around `.` and `..`, or after a unary `-` or `!`.
//! - Line breaks stay where they are, except that a block written over several
//!   lines has its `{` end a line and its `}` start one. Runs of blank lines become one, and blank lines
//!   go at the start or end of a block or file.
//! - A `;` at the end of a line or before `}` goes: the line end does its work.
//! - Comments stay where they are: on their own line, indented like the code,
//!   or after the code with one space before them.
//!
//! The output is checked to lex to the same tokens as the input, so
//! formatting never changes what a program means; and it is idempotent.
//!
//! Before that, two passes do change tokens, keeping what the file means: a
//! contract goes where SPEC §7.1's rule of thumb puts it
//! (`crate::fmt_contracts`), and a `,` that a line end or the closing bracket
//! makes unneeded goes (`crate::fmt_commas`, SPEC §3, "Separators").

use crate::error::{CompileError, Span};
use crate::lexer::{self, Tok, Token};

/// Formats `src`. An error is a syntax error of the source (it does not lex),
/// or a bug of the formatter (it would change the tokens).
pub fn format(src: &str) -> Result<String, CompileError> {
    // Contracts first: they move to where they belong (SPEC §7.1).
    let moved = crate::fmt_commas::canonical(&crate::fmt_contracts::canonical(src));
    let src = moved.as_str();
    let tokens = lexer::lex(src)?;
    let units = units(&tokens);
    // The blocks whose `{` and `}` are on different lines: they get lines of
    // their own.
    let mut multiline = vec![false; units.len()];
    let mut open = Vec::new();
    for (k, u) in units.iter().enumerate() {
        match u.tok {
            Tok::LBrace => open.push(k),
            Tok::RBrace => {
                if let Some(o) = open.pop() {
                    let broken = src[units[o].end..u.start].contains('\n');
                    multiline[o] = broken;
                    multiline[k] = broken;
                }
            }
            _ => {}
        }
    }
    let mut f = Formatter {
        lines: Vec::new(),
        trailing: None,
        line: String::new(),
        line_indent: 0,
        stack: Vec::new(),
        bases: vec![0],
        line_no: 0,
        prev: None,
        prev_unary: false,
        pending_blank: false,
    };
    let mut prev_end = 0;
    for (k, u) in units.iter().enumerate() {
        // A `;` at the end of a line or a block: the line end does its work.
        if u.tok == Tok::Semi {
            let last = match units.get(k + 1) {
                None => true,
                Some(n) => n.tok == Tok::RBrace || src[u.end..n.start].contains('\n'),
            };
            if last {
                continue;
            }
        }
        let gap = Gap::parse(&src[prev_end..u.start], k == 0);
        let after_block = k > 0 && units[k - 1].tok == Tok::LBrace && multiline[k - 1];
        let closes_block = u.tok == Tok::RBrace && multiline[k];
        let newline = k > 0 && (gap.newlines > 0 || after_block || closes_block);
        if k == 0 {
            f.comments(&gap, &units, k);
        } else if newline {
            f.trailing = gap.trailing.clone();
            f.end_line();
            f.comments(&gap, &units, k);
        }
        // A `-` that starts a line is unary: a line goes on only after an
        // operator, so it begins a statement (`}` then `-1`).
        let starts_line = f.line.is_empty();
        if starts_line {
            f.start_line(u, &units, k);
        } else if f.space_before(u, prev_end == u.start) {
            f.line.push(' ');
        }
        f.prev_unary = matches!(u.tok, Tok::Bang)
            || u.tok == Tok::Minus
                && (starts_line || f.prev.as_ref().is_none_or(|p| !ends_operand(p)));
        if let Tok::MarkupOpen(_) = u.tok {
            f.line.push_str(&markup(src, u, f.line_indent, &tokens));
        } else {
            f.line.push_str(&src[u.start..u.end]);
        }
        match u.tok {
            Tok::LParen | Tok::LBracket | Tok::LBrace => {
                // Brackets opened on one line share a level.
                let indent = match f.stack.last() {
                    Some(o) if o.line == f.line_no => o.indent,
                    _ => f.line_indent + 1,
                };
                f.stack.push(Open {
                    indent,
                    line: f.line_no,
                });
                f.bases.push(indent);
            }
            Tok::RParen | Tok::RBracket | Tok::RBrace => {
                f.stack.pop();
                if f.bases.len() > 1 {
                    f.bases.pop();
                }
            }
            _ => {}
        }
        f.prev = Some(u.tok.clone());
        prev_end = u.end;
    }
    let gap = Gap::parse(&src[prev_end..], units.is_empty());
    f.trailing = gap.trailing.clone();
    f.end_line();
    for c in &gap.comments {
        if c.blank_before && !f.lines.is_empty() {
            f.blank();
        }
        f.own_line(0, &c.text);
    }
    let out = render(&f.lines);
    if same_tokens(&tokens, &lexer::lex(&out)?) {
        Ok(out)
    } else {
        Err(CompileError::new(
            Span::default(),
            "the formatter would change the meaning of this file; this is a bug in `ayu fmt`",
        ))
    }
}

/// A token, or an interpolated string from its `"...${` to its `}..."`.
struct Unit {
    tok: Tok,
    start: usize,
    end: usize,
}

fn units(tokens: &[Token]) -> Vec<Unit> {
    let mut out: Vec<Unit> = Vec::new();
    let mut i = 0;
    // The `t` of a template literal, `t"..."`, is one unit with its string.
    let mut mark: Option<usize> = None;
    while i < tokens.len() {
        let t = &tokens[i];
        // Statement ends the lexer inserted at line ends are not text.
        if t.tok == Tok::Eof || t.tok == Tok::Semi && t.start == t.end {
            i += 1;
            continue;
        }
        if t.tok == Tok::TemplateMark {
            mark = Some(t.start);
            i += 1;
            continue;
        }
        let start = mark.take().unwrap_or(t.start);
        // Markup is not laid out yet (a prototype): an element, with all it
        // holds, is one unit, kept as written.
        if let Tok::MarkupOpen(_) = t.tok {
            let mut depth = 0;
            let mut j = i;
            loop {
                match tokens[j].tok {
                    Tok::MarkupOpen(_) => depth += 1,
                    Tok::MarkupClose(_) | Tok::SelfClose => depth -= 1,
                    _ => {}
                }
                if depth == 0 {
                    break;
                }
                j += 1;
            }
            out.push(Unit {
                tok: Tok::MarkupOpen(String::new()),
                start,
                end: tokens[j].end,
            });
            i = j + 1;
            continue;
        }
        if let Tok::StrStart(_) = t.tok {
            let mut depth = 0;
            let mut j = i;
            loop {
                match tokens[j].tok {
                    Tok::StrStart(_) => depth += 1,
                    Tok::StrEnd(_) => depth -= 1,
                    _ => {}
                }
                if depth == 0 {
                    break;
                }
                j += 1;
            }
            out.push(Unit {
                tok: Tok::Str(String::new()),
                start,
                end: tokens[j].end,
            });
            i = j + 1;
            continue;
        }
        out.push(Unit {
            tok: t.tok.clone(),
            start,
            end: t.end,
        });
        i += 1;
    }
    out
}

/// An element laid out: its lines as written, each after the first indented
/// by how deep it is in the element (two spaces a level, from `indent`), a
/// line that starts with a closer (`</p>`, `}`, `>`, `/>`) one level less.
/// Not in an element whose text keeps its spaces (`<pre>`, `<textarea>`):
/// there they are content, and its lines only move with its first.
fn markup(src: &str, u: &Unit, indent: usize, tokens: &[Token]) -> String {
    let text = &src[u.start..u.end];
    if !text.contains('\n') {
        return text.to_string();
    }
    let now = 2 * indent;
    let inside: Vec<&Token> = tokens
        .iter()
        .filter(|t| t.start >= u.start && t.end <= u.end && t.start < t.end)
        .collect();
    // Where spaces are content: from `<pre` (or `<textarea`) to its end tag.
    let mut kept: Vec<(usize, usize)> = Vec::new();
    let mut open: Vec<(String, usize)> = Vec::new();
    for t in &inside {
        match &t.tok {
            Tok::MarkupOpen(tag) => open.push((tag.clone(), t.start)),
            Tok::SelfClose => {
                open.pop();
            }
            Tok::MarkupClose(_) => {
                if let Some((tag, start)) = open.pop()
                    && (tag == "pre" || tag == "textarea")
                {
                    kept.push((start, t.end));
                }
            }
            _ => {}
        }
    }
    // How deep `at` is: what opened before it and is not closed.
    let depth = |at: usize| -> i64 {
        let mut d = 0i64;
        for t in inside.iter().take_while(|t| t.start < at) {
            d += match t.tok {
                Tok::MarkupOpen(_)
                | Tok::BodyOpen
                | Tok::HoleOpen
                | Tok::LBrace
                | Tok::LParen
                | Tok::LBracket => 1,
                Tok::MarkupClose(_)
                | Tok::SelfClose
                | Tok::BodyClose
                | Tok::HoleClose
                | Tok::RBrace
                | Tok::RParen
                | Tok::RBracket => -1,
                _ => 0,
            };
        }
        d
    };
    let mut offset = u.start;
    let mut out = String::new();
    for (k, line) in text.split('\n').enumerate() {
        let at = offset;
        offset += line.len() + 1;
        if k == 0 {
            out.push_str(line);
            continue;
        }
        out.push('\n');
        let spaces = line.len() - line.trim_start_matches(' ').len();
        if line.trim().is_empty() {
            continue;
        }
        let first = at + spaces;
        if kept.iter().any(|(a, b)| *a < first && first < *b) {
            out.push_str(line);
            continue;
        }
        // A line inside a token stays as written: a string over lines, or
        // text after its first line, where the spaces are content. (Spaces
        // before text that starts a line are not: the line break drops them.)
        let within = inside.iter().find(|t| t.start < first && first < t.end);
        let content = within.is_some_and(|t| {
            !matches!(t.tok, Tok::Text(_)) || !src[t.start..first].trim().is_empty()
        });
        if content {
            out.push_str(line);
            continue;
        }
        let within = within.map(|t| &t.tok);
        let closer = within.is_none()
            && inside.iter().find(|t| t.start >= first).is_some_and(|t| {
                t.start == first
                    && matches!(
                        t.tok,
                        Tok::MarkupClose(_)
                            | Tok::SelfClose
                            | Tok::TagEnd
                            | Tok::BodyClose
                            | Tok::HoleClose
                            | Tok::RBrace
                            | Tok::RParen
                            | Tok::RBracket
                    )
            });
        let level = depth(first) - i64::from(closer);
        out.push_str(&" ".repeat(now + 2 * level.max(0) as usize));
        out.push_str(&line[spaces..]);
    }
    out
}

/// The text between two tokens: blank space and comments.
struct Gap {
    newlines: usize,
    /// A comment after the previous token, on its line.
    trailing: Option<String>,
    /// Comments on lines of their own.
    comments: Vec<Comment>,
    /// A blank line between the last comment (or the previous token) and the
    /// next token.
    blank_after: bool,
}

struct Comment {
    text: String,
    /// A blank line separates it from what comes before.
    blank_before: bool,
}

impl Gap {
    /// The gap `text`; at the start of the file, its first line has no
    /// token before it.
    fn parse(text: &str, at_start: bool) -> Gap {
        let mut gap = Gap {
            newlines: 0,
            trailing: None,
            comments: Vec::new(),
            blank_after: false,
        };
        // Newlines since the last comment or token.
        let mut run = 0;
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                gap.newlines += 1;
                run += 1;
            }
            let body = line.trim();
            if let Some(at) = body.find("//") {
                let comment = body[at..].trim_end().to_string();
                if i == 0 && !at_start {
                    gap.trailing = Some(comment);
                } else {
                    gap.comments.push(Comment {
                        text: comment,
                        blank_before: run > 1,
                    });
                }
                run = 0;
            }
        }
        gap.blank_after = run > 1;
        gap
    }
}

/// An open bracket.
struct Open {
    /// The indentation of the lines inside it.
    indent: usize,
    /// The line it is on.
    line: usize,
}

/// A line of output.
struct Line {
    indent: usize,
    /// The code, or a comment on a line of its own; empty for a blank line.
    code: String,
    /// A comment after the code.
    comment: Option<String>,
}

/// The lines as text. The comments after the code of consecutive lines are
/// aligned, as `gofmt` does.
fn render(lines: &[Line]) -> String {
    let width = |l: &Line| 2 * l.indent + l.code.chars().count();
    let mut out = String::new();
    let mut i = 0;
    while i < lines.len() {
        let commented = |l: &Line| l.comment.is_some() && !l.code.is_empty();
        let mut j = i;
        while j < lines.len() && commented(&lines[j]) {
            j += 1;
        }
        let run = if j > i { j } else { i + 1 };
        let column = lines[i..run].iter().map(width).max().unwrap_or(0);
        for l in &lines[i..run] {
            if !l.code.is_empty() {
                out.push_str(&"  ".repeat(l.indent));
                out.push_str(&l.code);
            }
            if let Some(c) = &l.comment {
                out.push_str(&" ".repeat(column - width(l) + 1));
                out.push_str(c);
            }
            out.push('\n');
        }
        i = run;
    }
    out
}

struct Formatter {
    lines: Vec<Line>,
    /// The comment after the line being built.
    trailing: Option<String>,
    /// The line being built, without its indentation.
    line: String,
    line_indent: usize,
    stack: Vec<Open>,
    /// For the open brackets (and the file): the indentation of the line on
    /// which the expression being continued began.
    bases: Vec<usize>,
    line_no: usize,
    /// The previous token on the line, or the last one on the line before.
    prev: Option<Tok>,
    /// The previous token is a unary `-` or `!`.
    prev_unary: bool,
    /// A blank line goes before the next line, unless it closes a block.
    pending_blank: bool,
}

impl Formatter {
    fn blank(&mut self) {
        self.lines.push(Line {
            indent: 0,
            code: String::new(),
            comment: None,
        });
    }

    fn own_line(&mut self, indent: usize, text: &str) {
        self.lines.push(Line {
            indent,
            code: text.to_string(),
            comment: None,
        });
    }

    fn end_line(&mut self) {
        if self.line.is_empty() {
            return;
        }
        self.lines.push(Line {
            indent: self.line_indent,
            code: std::mem::take(&mut self.line),
            comment: self.trailing.take(),
        });
        self.line_no += 1;
    }

    /// Writes the comments on lines of their own before `next`, and notes a
    /// blank line before it.
    fn comments(&mut self, gap: &Gap, units: &[Unit], k: usize) {
        let next = &units[k];
        // A comment before a line that goes on with the one before (a
        // method chain's `.f()`) is indented as that line is.
        let indent = match next.tok {
            Tok::RParen | Tok::RBracket | Tok::RBrace => self.stack.last().map_or(0, |o| o.indent),
            _ => self.indent_of(next, units, k).0,
        };
        let after_open = matches!(self.prev, Some(Tok::LParen | Tok::LBracket | Tok::LBrace));
        for (i, c) in gap.comments.iter().enumerate() {
            let first_in_block = i == 0 && (after_open || self.lines.is_empty());
            if c.blank_before && !first_in_block {
                self.blank();
            }
            self.own_line(indent, &c.text);
        }
        let first = gap.comments.is_empty() && (after_open || self.lines.is_empty());
        self.pending_blank = gap.blank_after
            && !first
            && !matches!(next.tok, Tok::RParen | Tok::RBracket | Tok::RBrace);
    }

    /// Sets the indentation of the line that `units[k]` starts.
    fn start_line(&mut self, u: &Unit, units: &[Unit], k: usize) {
        if std::mem::take(&mut self.pending_blank) {
            self.blank();
        }
        let (indent, new_base) = self.indent_of(u, units, k);
        self.line_indent = indent;
        *self.bases.last_mut().expect("the file's base") = new_base;
    }

    /// The indentation of a line that `units[k]` starts, and the base of
    /// what continues it.
    fn indent_of(&self, u: &Unit, units: &[Unit], k: usize) -> (usize, usize) {
        let level = self.stack.last().map_or(0, |o| o.indent);
        let base = *self.bases.last().expect("the file's base");
        match u.tok {
            Tok::RParen | Tok::RBracket | Tok::RBrace => (level.saturating_sub(1), base),
            // After `=` or `=>`, an expression begins, one level in; what
            // continues it goes one level further.
            _ if matches!(
                self.prev,
                Some(Tok::Assign | Tok::AssignOp(_) | Tok::FatArrow)
            ) =>
            {
                (self.line_indent + 1, self.line_indent + 1)
            }
            _ if self.continues(u, units.get(k + 1)) => (base + 1, base),
            _ => (level, level),
        }
    }

    /// The line starting with `u` continues the line before.
    fn continues(&self, u: &Unit, next: Option<&Unit>) -> bool {
        let starts = match &u.tok {
            Tok::Pipe
            | Tok::Requires
            | Tok::Ensures
            | Tok::Invariant
            | Tok::Decreases
            | Tok::Where
            | Tok::With => true,
            // A function's `same as f` and `cost`, as its `requires`.
            Tok::Lower(w) if w == "same" => {
                next.is_some_and(|n| matches!(&n.tok, Tok::Lower(w) if w == "as"))
            }
            // Not `cost = ...` or `cost.f()`, which are statements.
            Tok::Lower(w) if w == "cost" => {
                next.is_some_and(|n| matches!(&n.tok, Tok::Lower(_) | Tok::Int(_)))
            }
            Tok::Dot => next.is_some_and(|n| matches!(n.tok, Tok::Lower(_))),
            // The `*` before labelled parameters, not a product.
            Tok::Star if next.is_some_and(|n| matches!(n.tok, Tok::Comma | Tok::RParen)) => false,
            t => {
                binary(t) && *t != Tok::Minus
                    || matches!(t, Tok::Assign | Tok::AssignOp(_) | Tok::Arrow)
            }
        };
        let after = self.prev.as_ref().is_some_and(|p| {
            binary(p)
                || matches!(
                    p,
                    Tok::Assign | Tok::AssignOp(_) | Tok::Arrow | Tok::FatArrow | Tok::Pipe
                )
        });
        starts || after
    }

    /// `touches`: nothing stands between the token before and `u`.
    fn space_before(&self, u: &Unit, touches: bool) -> bool {
        use Tok::*;
        let Some(prev) = &self.prev else {
            return false;
        };
        if self.prev_unary {
            return false;
        }
        // `[first, ..rest]`: the `..` of a pattern follows a comma.
        if matches!((prev, &u.tok), (Comma, DotDot)) {
            return true;
        }
        // `xs[i]` is an index; `xs [i]` is not, and stays an error.
        if u.tok == LBracket
            && matches!(
                prev,
                Lower(_) | RBracket | RParen | Question | Int(_) | Str(_) | StrEnd(_)
            )
        {
            return !touches;
        }
        !matches!(
            (prev, &u.tok),
            (
                _,
                RParen | RBracket | Comma | Colon | Dot | Question | Semi | DotDot | DotDotEq
            ) | (LParen | LBracket | Dot | DotDot | DotDotEq | At, _)
                | (
                    Lower(_) | Upper(_) | RParen | RBracket | Fn | School,
                    LParen
                )
                | (Upper(_), LBracket)
                | (LBrace, RBrace)
        )
    }
}

/// A token that can be a binary operator (`-` also a unary one).
fn binary(t: &Tok) -> bool {
    use Tok::*;
    matches!(
        t,
        Plus | Minus
            | Star
            | Slash
            | Percent
            | EqEq
            | NotEq
            | Lt
            | Le
            | Gt
            | Ge
            | AndAnd
            | OrOr
            | DotDot
            | DotDotEq
    )
}

/// A `-` after this token subtracts; after anything else, it negates.
fn ends_operand(t: &Tok) -> bool {
    use Tok::*;
    matches!(
        t,
        Int(_)
            | Float(_)
            | Char(_)
            | Lower(_)
            | Upper(_)
            | True
            | False
            | Hole(_)
            | Str(_)
            | StrEnd(_)
            | MarkupOpen(_)
            | RParen
            | RBracket
            | RBrace
            | Question
    )
}

/// The two token lists mean the same: equal, except for line ends the lexer
/// inserted before a `}` (where the formatter may break a line).
fn same_tokens(a: &[Token], b: &[Token]) -> bool {
    let strip = |ts: &[Token]| -> Vec<Tok> {
        let mut out: Vec<Tok> = Vec::new();
        for t in ts {
            if matches!(t.tok, Tok::RBrace | Tok::Eof) && out.last() == Some(&Tok::Semi) {
                out.pop();
            }
            out.push(t.tok.clone());
        }
        out
    };
    strip(a) == strip(b)
}
