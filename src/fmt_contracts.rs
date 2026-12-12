//! The contracts pass of `ayu fmt` (SPEC §7.1): each condition goes where the
//! rule of thumb puts it, so a function's contracts read one way.
//!
//! - A condition on one parameter goes on it: `b: Int where b != 0`.
//! - A condition on the result alone goes on the return type:
//!   `-> Int where result >= 0`.
//! - A relation between several values goes in `requires` / `ensures`.
//!
//! The pass moves a clause's text as written, and only where the move is
//! plain: it leaves a clause alone when the place it would go already has
//! one, when a comment follows it on its line, or in a function without a
//! body (a trait's declaration). It reads names by their tokens, so a name
//! that a closure or a pattern in the clause binds counts as a use; that can
//! only keep a clause where it is.

use crate::ast::{ContractKind, FnDecl, Item};
use crate::lexer::{self, Tok, Token};
use std::collections::HashMap;

/// `src` with its contracts where they belong. A file that does not parse is
/// left as it is: the token pass reports what is wrong with it.
pub fn canonical(src: &str) -> String {
    let Ok(tokens) = lexer::lex(src) else {
        return src.to_string();
    };
    let Ok(program) = crate::parser::parse(tokens.clone(), src) else {
        return src.to_string();
    };
    let at: HashMap<(usize, usize), usize> = tokens
        .iter()
        .enumerate()
        .map(|(i, t)| ((t.span.line, t.span.col), i))
        .collect();
    let file = File {
        src,
        tokens: &tokens,
        at,
    };
    let mut edits = Vec::new();
    for item in &program.items {
        match item {
            Item::Fn(d) => file.plan(d, &mut edits),
            Item::Trait(t) => {
                for d in &t.methods {
                    file.plan(d, &mut edits);
                }
            }
            _ => {}
        }
    }
    apply(src, edits)
}

/// Text to put at `at`, after removing `remove` bytes there.
struct Edit {
    at: usize,
    remove: usize,
    insert: String,
}

fn apply(src: &str, mut edits: Vec<Edit>) -> String {
    // From the end, so that each edit's place is still where it was; at one
    // place, the removal first, then what goes there.
    edits.sort_by(|a, b| b.at.cmp(&a.at).then(b.remove.cmp(&a.remove)));
    let mut out = src.to_string();
    for e in edits {
        out.replace_range(e.at..e.at + e.remove, &e.insert);
    }
    out
}

struct File<'a> {
    src: &'a str,
    tokens: &'a [Token],
    at: HashMap<(usize, usize), usize>,
}

/// Where a clause is written, or goes.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    /// On the parameter with this index.
    Param(usize),
    /// On the return type.
    Ret,
    /// In a `requires` or `ensures` clause.
    Clause,
}

struct Clause {
    kind: ContractKind,
    text: String,
    /// The `where`, `requires` or `ensures` token.
    keyword: usize,
    /// Byte offset of the condition's end.
    end: usize,
    now: Place,
    goes: Place,
}

impl File<'_> {
    fn index(&self, span: crate::error::Span) -> Option<usize> {
        self.at.get(&(span.line, span.col)).copied()
    }

    /// The last token of the type that starts at token `i`: up to a `,`, `)`
    /// or `where` outside brackets, or for a return type also the header's
    /// next part, or the end of the line.
    fn type_end(&self, i: usize, ret: bool) -> Option<usize> {
        let line = self.tokens.get(i)?.span.line;
        let mut depth = 0usize;
        let mut j = i;
        while let Some(t) = self.tokens.get(j) {
            let opens = matches!(t.tok, Tok::LParen | Tok::LBracket);
            let closes = matches!(t.tok, Tok::RParen | Tok::RBracket);
            if depth == 0 {
                let ends = match t.tok {
                    Tok::Comma | Tok::RParen | Tok::Where => true,
                    Tok::With
                    | Tok::Requires
                    | Tok::Ensures
                    | Tok::Assign
                    | Tok::LBrace
                    | Tok::Semi => ret,
                    // `same as f`, `cost n`: a name right after a whole type.
                    Tok::Lower(_) | Tok::Upper(_) => {
                        ret && j > i
                            && matches!(
                                self.tokens[j - 1].tok,
                                Tok::Lower(_) | Tok::Upper(_) | Tok::RBracket | Tok::RParen
                            )
                    }
                    _ => false,
                };
                if ends || (ret && t.span.line != line) {
                    break;
                }
            }
            if opens {
                depth += 1;
            } else if closes {
                depth = depth.checked_sub(1)?;
            }
            j += 1;
        }
        (j > i).then(|| j - 1)
    }

    fn plan(&self, d: &FnDecl, edits: &mut Vec<Edit>) {
        if !d
            .contracts
            .iter()
            .any(|c| matches!(c.kind, ContractKind::Requires | ContractKind::Ensures))
        {
            return;
        }
        // Each parameter's name, and the last token of its type (none for
        // `self`, which takes no `where`).
        let mut params: Vec<(&str, Option<usize>)> = Vec::new();
        for p in &d.params {
            let Some(i) = self.index(p.span) else { return };
            let ty = match self.tokens.get(i + 1) {
                Some(t) if t.tok == Tok::Colon => match self.type_end(i + 2, false) {
                    Some(e) => Some(e),
                    None => return,
                },
                _ => None,
            };
            params.push((p.name.as_str(), ty));
        }
        // The `)` of the parameters, then the return type.
        let Some(start) = self.index(d.span) else {
            return;
        };
        let Some(open) = (start..self.tokens.len()).find(|&i| self.tokens[i].tok == Tok::LParen)
        else {
            return;
        };
        let mut depth = 0;
        let Some(close) = (open..self.tokens.len()).find(|&i| {
            match self.tokens[i].tok {
                Tok::LParen | Tok::LBracket => depth += 1,
                Tok::RParen | Tok::RBracket => depth -= 1,
                _ => {}
            }
            depth == 0
        }) else {
            return;
        };
        let ret_end = match self.tokens.get(close + 1) {
            Some(t) if t.tok == Tok::Arrow && d.ret.is_some() => {
                match self.type_end(close + 2, true) {
                    Some(e) => Some(e),
                    None => return,
                }
            }
            _ => None,
        };
        let names: Vec<&str> = params.iter().map(|p| p.0).collect();
        let mut clauses = Vec::new();
        for c in &d.contracts {
            if !matches!(c.kind, ContractKind::Requires | ContractKind::Ensures) {
                continue;
            }
            let Some(k) = self.index(c.span) else { return };
            let Some(first) = self.tokens.get(k + 1) else {
                return;
            };
            let end = first.start + c.text.len();
            if self.src.get(first.start..end) != Some(c.text.as_str()) {
                return;
            }
            let now = match (&self.tokens[k].tok, c.visible_params) {
                (Tok::Where, Some(n)) => Place::Param(n - 1),
                (Tok::Where, None) => Place::Ret,
                _ => Place::Clause,
            };
            let used = uses(&c.text, &names);
            let goes = match (c.kind, used.as_slice()) {
                (ContractKind::Requires, [one]) if *one != "result" => {
                    match names.iter().position(|n| n == one) {
                        Some(i) if params[i].1.is_some() => Place::Param(i),
                        _ => Place::Clause,
                    }
                }
                (ContractKind::Ensures, ["result"]) if ret_end.is_some() => Place::Ret,
                // A `where` that names nothing, `n: Int where true`, stays.
                (_, []) => now,
                _ => Place::Clause,
            };
            // A comment after the clause stays with it.
            let rest = self.src[end..].split('\n').next().unwrap_or("");
            let goes = if rest.contains("//") { now } else { goes };
            clauses.push(Clause {
                kind: c.kind,
                text: c.text.clone(),
                keyword: k,
                end,
                now,
                goes,
            });
        }
        // A place takes one clause: one already there stays, and of several
        // that would move to an empty place, none moves.
        let blocked: Vec<bool> = clauses
            .iter()
            .map(|c| {
                let to = c.goes;
                if to == Place::Clause || c.now == to {
                    return false;
                }
                let taken = clauses.iter().any(|o| o.now == to && o.goes == to);
                let rivals = clauses
                    .iter()
                    .filter(|o| o.goes == to && o.now != to)
                    .count();
                taken || rivals > 1
            })
            .collect();
        for (c, blocked) in clauses.iter_mut().zip(blocked) {
            if blocked {
                c.goes = c.now;
            }
        }
        // A clause made into `requires` / `ensures` goes before the first
        // that stays one, or at the end of the header.
        let staying = clauses
            .iter()
            .find(|c| c.now == Place::Clause && c.goes == Place::Clause)
            .map(|c| c.keyword);
        let header_end = self.header_end(d, close, ret_end, &clauses);
        for c in &clauses {
            if c.now == c.goes {
                continue;
            }
            if c.goes == Place::Clause && staying.is_none() && header_end.is_none() {
                continue;
            }
            edits.push(self.removal(c));
            let word = match c.kind {
                ContractKind::Ensures => "ensures",
                _ => "requires",
            };
            let insert = match c.goes {
                Place::Param(i) => Edit {
                    at: self.tokens[params[i].1.unwrap()].end,
                    remove: 0,
                    insert: format!(" where {}", c.text),
                },
                Place::Ret => Edit {
                    at: self.tokens[ret_end.unwrap()].end,
                    remove: 0,
                    insert: format!(" where {}", c.text),
                },
                Place::Clause => match staying {
                    Some(k) => {
                        let at = self.tokens[k].start;
                        let line = self.src[..at].rfind('\n').map_or(0, |n| n + 1);
                        let indent = &self.src[line..at];
                        let insert = if indent.trim().is_empty() {
                            format!("{word} {}\n{indent}", c.text)
                        } else {
                            format!("{word} {} ", c.text)
                        };
                        Edit {
                            at,
                            remove: 0,
                            insert,
                        }
                    }
                    None => {
                        let at = self.tokens[header_end.unwrap()].end;
                        // The body then starts a line of its own.
                        let rest = self.src[at..].split('\n').next().unwrap_or("");
                        let after = if rest.trim().is_empty() { "" } else { "\n" };
                        Edit {
                            at,
                            remove: 0,
                            insert: format!("\n  {word} {}{after}", c.text),
                        }
                    }
                },
            };
            edits.push(insert);
        }
    }

    /// The last token of the header: the one before the body's `=` or `{`,
    /// the first outside brackets and outside the contracts. None for a
    /// function without a body, or one with `cost` or `same as`, whose
    /// clauses this does not read.
    fn header_end(
        &self,
        d: &FnDecl,
        close: usize,
        ret_end: Option<usize>,
        clauses: &[Clause],
    ) -> Option<usize> {
        if d.test.is_some()
            || d.contracts
                .iter()
                .any(|c| matches!(c.kind, ContractKind::Cost | ContractKind::Same))
        {
            return None;
        }
        let inside = |at: usize| {
            clauses
                .iter()
                .any(|c| self.tokens[c.keyword].start <= at && at < c.end)
        };
        let mut depth = 0usize;
        let mut i = ret_end.unwrap_or(close) + 1;
        while let Some(t) = self.tokens.get(i) {
            if !inside(t.start) {
                match t.tok {
                    Tok::LParen | Tok::LBracket => depth += 1,
                    Tok::RParen | Tok::RBracket => depth = depth.checked_sub(1)?,
                    Tok::Assign | Tok::LBrace if depth == 0 => {
                        let mut e = i - 1;
                        while e > close && self.tokens[e].tok == Tok::Semi {
                            e -= 1;
                        }
                        return Some(e);
                    }
                    _ => {}
                }
            }
            i += 1;
        }
        None
    }

    /// The edit that takes a clause out: its keyword and condition, with the
    /// space before them, or its whole line when it has one of its own.
    fn removal(&self, c: &Clause) -> Edit {
        let k = c.keyword;
        let start = self.tokens[k].start;
        let line = self.src[..start].rfind('\n');
        let own_line = c.now == Place::Clause
            && line.is_some_and(|n| self.src[n + 1..start].trim().is_empty())
            && self.src[c.end..]
                .split('\n')
                .next()
                .unwrap_or("")
                .trim()
                .is_empty();
        let from = if own_line {
            line.unwrap()
        } else if k > 0 {
            self.tokens[k - 1].end
        } else {
            start
        };
        Edit {
            at: from,
            remove: c.end - from,
            insert: String::new(),
        }
    }
}

/// The names of `names` (and `result`) that `text` uses, each once, in
/// order: names not after a `.` (a field or method) or before a `:` (a label).
fn uses<'n>(text: &str, names: &[&'n str]) -> Vec<&'n str> {
    let Ok(tokens) = lexer::lex(text) else {
        // Unreadable: as if it named everything, so it stays where it is.
        return names.to_vec();
    };
    let mut out: Vec<&str> = Vec::new();
    for (i, t) in tokens.iter().enumerate() {
        let Tok::Lower(n) = &t.tok else { continue };
        if i > 0 && tokens[i - 1].tok == Tok::Dot {
            continue;
        }
        if tokens.get(i + 1).is_some_and(|t| t.tok == Tok::Colon) {
            continue;
        }
        let found = if n == "result" {
            Some("result")
        } else {
            names.iter().copied().find(|m| m == n)
        };
        if let Some(f) = found
            && !out.contains(&f)
        {
            out.push(f);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::canonical;

    #[test]
    fn a_condition_on_one_parameter_goes_on_it() {
        assert_eq!(
            canonical("fn div(a: Int, b: Int) -> Int\n  requires b != 0\n= a / b\n"),
            "fn div(a: Int, b: Int where b != 0) -> Int\n= a / b\n"
        );
    }

    #[test]
    fn a_condition_on_the_result_goes_on_the_return_type() {
        assert_eq!(
            canonical("fn f(n: Int) -> Int\n  ensures result >= 0\n= n * n\n"),
            "fn f(n: Int) -> Int where result >= 0\n= n * n\n"
        );
    }

    #[test]
    fn a_relation_goes_in_a_clause() {
        assert_eq!(
            canonical(
                "fn f(lo: Int, hi: Int where lo <= hi) -> Int\n  requires lo >= 0\n= hi - lo\n"
            ),
            "fn f(lo: Int where lo >= 0, hi: Int) -> Int\n  requires lo <= hi\n= hi - lo\n"
        );
        assert_eq!(
            canonical("fn f(lo: Int, hi: Int where lo <= hi) -> Int = hi - lo\n"),
            "fn f(lo: Int, hi: Int) -> Int\n  requires lo <= hi\n = hi - lo\n"
        );
    }

    #[test]
    fn with_follows_the_conditions_of_the_signature() {
        assert_eq!(
            canonical(
                "fn f(n: Int) -> Int with Clock\n  requires n > 0\n  ensures result >= 0\n= n\n"
            ),
            "fn f(n: Int where n > 0) -> Int where result >= 0 with Clock\n= n\n"
        );
    }

    #[test]
    fn what_is_canonical_stays() {
        for src in [
            "fn f(lo: Int, hi: Int) -> Int\n  requires lo <= hi\n  ensures result >= lo\n= hi\n",
            "fn f(n: Int where n >= 0) -> Int where result >= 0 = n\n",
            // Two conditions on one parameter: one place takes one.
            "fn f(n: Int) -> Int\n  requires n >= 0\n  requires n < 10\n= n\n",
            // A comment after the clause keeps it where it is.
            "fn f(n: Int) -> Int\n  requires n >= 0 // why\n= n\n",
            // A method's `self` takes no `where`.
            "struct S { n: Int }\nimpl S {\n  fn f(self) -> Int\n    requires self.n > 0\n  = self.n\n}\n",
        ] {
            assert_eq!(canonical(src), src);
        }
    }
}
