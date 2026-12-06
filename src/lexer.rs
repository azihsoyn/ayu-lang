//! Lexer with Go-style automatic statement termination.
//!
//! A newline ends a statement when the last token on the line could end an
//! expression (an identifier, a literal, `)`, `]`, `}`, `return`, ...).
//! Newlines inside `(...)` and `[...]` are ignored.

use crate::error::{CompileError, Span};

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Int(i64),
    /// `1.5`, `2.0`, `6.02e23`, `1e9`: digits on both sides of a point, or an exponent.
    Float(f64),
    /// `'a'`, `'\n'`, `'\u{1F41F}'`: one Unicode scalar value.
    Char(u32),
    /// `snake_case` name: values, functions, fields.
    Lower(String),
    /// `UpperCamel` name: types and constructors.
    Upper(String),
    // keywords
    Fn,
    Pub,
    Let,
    Var,
    If,
    Else,
    Match,
    While,
    Return,
    With,
    Requires,
    Ensures,
    Invariant,
    Decreases,
    Where,
    Spawn,
    School,
    Select,
    For,
    Break,
    Continue,
    In,
    /// `?name`: a typed hole.
    Hole(String),
    /// `"..."` without interpolation.
    Str(String),
    /// An interpolated string is split at each `${ ... }`: `"text${` starts it,
    /// `}text${` continues it and `}text"` ends it. The tokens of each
    /// interpolated expression come in between.
    StrStart(String),
    StrMid(String),
    StrEnd(String),
    /// `t` right before `"`: the string that follows is a template literal,
    /// `t"select ${x}"` (SPEC §5). Elsewhere `t` is a name.
    TemplateMark,
    True,
    False,
    Struct,
    Enum,
    Underscore,
    // punctuation
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Comma,
    Colon,
    /// An explicit `;` or an automatically inserted statement terminator.
    Semi,
    Dot,
    /// `..`, between the ends of a range.
    DotDot,
    /// `..=`, before the last element of a range.
    DotDotEq,
    /// Postfix `?`: return early with an `Err` or `None`.
    Question,
    /// `@`, before an attribute: `@allow(unused_variable)`.
    At,
    Arrow,
    FatArrow,
    // operators
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Bang,
    Assign,
    EqEq,
    NotEq,
    Lt,
    Le,
    Gt,
    Ge,
    AndAnd,
    OrOr,
    /// `|>`: `x |> f(a)` is `f(x, a)`.
    Pipe,
    Eof,
}

#[derive(Debug, Clone)]
pub struct Token {
    pub tok: Tok,
    pub span: Span,
    /// Byte range in the source.
    pub start: usize,
    pub end: usize,
}

fn ends_statement(tok: &Tok) -> bool {
    matches!(
        tok,
        Tok::Int(_)
            | Tok::Float(_)
            | Tok::Char(_)
            | Tok::Lower(_)
            | Tok::Upper(_)
            | Tok::True
            | Tok::False
            | Tok::Underscore
            | Tok::Return
            | Tok::Break
            | Tok::Continue
            | Tok::Hole(_)
            | Tok::Question
            | Tok::Str(_)
            | Tok::StrEnd(_)
            | Tok::RParen
            | Tok::RBracket
            | Tok::RBrace
    )
}

/// Scans string text from byte `i` (just after `"` or the `}` of an
/// interpolation) up to the closing `"` or the next `${`. Returns the text,
/// the index after what was consumed, and whether an interpolation follows.
fn scan_string(src: &str, mut i: usize, span: Span) -> Result<(String, usize, bool), CompileError> {
    let bytes = src.as_bytes();
    let mut text = String::new();
    loop {
        match bytes.get(i) {
            None | Some(b'\n') => {
                return Err(CompileError::new(span, "unterminated string literal"));
            }
            Some(b'"') => return Ok((text, i + 1, false)),
            Some(b'$') if bytes.get(i + 1) == Some(&b'{') => return Ok((text, i + 2, true)),
            Some(b'\\') => {
                let esc = match bytes.get(i + 1) {
                    Some(b'"') => '"',
                    Some(b'\\') => '\\',
                    Some(b'n') => '\n',
                    Some(b't') => '\t',
                    Some(b'r') => '\r',
                    Some(b'0') => '\0',
                    Some(b'$') => '$',
                    Some(b'u') if bytes.get(i + 2) == Some(&b'{') => {
                        let (ch, next) = unicode_escape(src, i, span)?;
                        text.push(ch);
                        i = next;
                        continue;
                    }
                    _ => {
                        return Err(CompileError::new(
                            span,
                            "unknown escape in string literal; use \\\", \\\\, \\n, \\r, \\t, \\0, \\$ or \\u{hex}",
                        ));
                    }
                };
                text.push(esc);
                i += 2;
            }
            Some(_) => {
                let ch = src[i..].chars().next().unwrap();
                text.push(ch);
                i += ch.len_utf8();
            }
        }
    }
}

/// `\\u{1F41F}` at byte `i` (its backslash), in a string or a character
/// literal: the character, and the index after the `}`.
fn unicode_escape(src: &str, i: usize, span: Span) -> Result<(char, usize), CompileError> {
    let bad = |msg: &str| Err(CompileError::new(span, msg.to_string()));
    let Some(close) = src[i + 3..].find('}') else {
        return bad("unterminated \\u{...} escape");
    };
    let hex = &src[i + 3..i + 3 + close];
    let ch = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
    match ch {
        Some(ch) if !hex.is_empty() && hex.len() <= 6 => Ok((ch, i + 4 + close)),
        _ => bad("\\u{...} needs 1 to 6 hex digits naming a Unicode scalar value"),
    }
}

/// Scans a character literal from byte `i` (just after the opening `'`).
/// Returns the character and the index after the closing `'`.
fn scan_char(src: &str, i: usize, span: Span) -> Result<(char, usize), CompileError> {
    let bytes = src.as_bytes();
    let bad = |msg: &str| Err(CompileError::new(span, msg.to_string()));
    let (ch, next) = match bytes.get(i) {
        None | Some(b'\n') | Some(b'\'') => {
            return bad("a character literal holds one character, as in 'a'");
        }
        Some(b'\\') => match bytes.get(i + 1) {
            Some(b'n') => ('\n', i + 2),
            Some(b't') => ('\t', i + 2),
            Some(b'r') => ('\r', i + 2),
            Some(b'0') => ('\0', i + 2),
            Some(b'\\') => ('\\', i + 2),
            Some(b'\'') => ('\'', i + 2),
            Some(b'"') => ('"', i + 2),
            Some(b'u') if bytes.get(i + 2) == Some(&b'{') => unicode_escape(src, i, span)?,
            _ => {
                return bad(
                    "unknown escape in character literal; use \\n, \\r, \\t, \\0, \\\\, \\', \\\" or \\u{hex}",
                );
            }
        },
        Some(_) => {
            let ch = src[i..].chars().next().unwrap();
            (ch, i + ch.len_utf8())
        }
    };
    if bytes.get(next) != Some(&b'\'') {
        return bad("a character literal holds one character, as in 'a'; use \"...\" for text");
    }
    Ok((ch, next + 1))
}

/// Whether the next line continues the expression: it starts with `|>` or
/// with `.name` (a method call), as in
/// ```text
/// let names = lines
///   |> parse
///   .map(name_of)
/// ```
fn continues(rest: &[u8]) -> bool {
    let start = rest
        .iter()
        .position(|b| !matches!(b, b' ' | b'\t' | b'\r'))
        .unwrap_or(rest.len());
    let rest = &rest[start..];
    rest.starts_with(b"|>")
        || (rest.first() == Some(&b'.')
            && rest
                .get(1)
                .is_some_and(|b| b.is_ascii_lowercase() || *b == b'_'))
}

pub fn lex(src: &str) -> Result<Vec<Token>, CompileError> {
    lex_file(src, 0)
}

/// Splits `src`, the source file with index `file`, into tokens.
pub fn lex_file(src: &str, file: u32) -> Result<Vec<Token>, CompileError> {
    let bytes = src.as_bytes();
    let mut out: Vec<Token> = Vec::new();
    // Stack of open brackets: b'(' , b'[' or b'{', and b'$' for `${`.
    let mut brackets: Vec<u8> = Vec::new();
    let mut i = 0;
    let mut line = 1;
    let mut col = 1;

    let newline_significant =
        |brackets: &Vec<u8>| !matches!(brackets.last(), Some(b'(' | b'[' | b'$'));

    while i < bytes.len() {
        let c = bytes[i];
        let span = Span { line, col, file };

        if c == b'\n' {
            if newline_significant(&brackets)
                && out.last().is_some_and(|t| ends_statement(&t.tok))
                && !continues(&bytes[i + 1..])
            {
                out.push(Token {
                    tok: Tok::Semi,
                    span,
                    start: i,
                    end: i,
                });
            }
            i += 1;
            line += 1;
            col = 1;
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            col += 1;
            continue;
        }
        if c == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        if c.is_ascii_digit() {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                i += 1;
            }
            // A point followed by a digit (`1.5`) or an exponent (`1e9`) makes a
            // float; `5.to_string()` stays an Int.
            let point =
                bytes.get(i) == Some(&b'.') && bytes.get(i + 1).is_some_and(u8::is_ascii_digit);
            let exponent = |j: usize| {
                matches!(bytes.get(j), Some(b'e' | b'E'))
                    && (bytes.get(j + 1).is_some_and(u8::is_ascii_digit)
                        || matches!(bytes.get(j + 1), Some(b'+' | b'-'))
                            && bytes.get(j + 2).is_some_and(u8::is_ascii_digit))
            };
            if point || exponent(i) {
                if point {
                    i += 1;
                    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                        i += 1;
                    }
                }
                if exponent(i) {
                    let mut j = i + 1;
                    if matches!(bytes.get(j), Some(b'+' | b'-')) {
                        j += 1;
                    }
                    if bytes.get(j).is_some_and(u8::is_ascii_digit) {
                        i = j;
                        while i < bytes.len() && bytes[i].is_ascii_digit() {
                            i += 1;
                        }
                    }
                }
                let text: String = src[start..i].chars().filter(|&c| c != '_').collect();
                let x = text.parse::<f64>().map_err(|_| {
                    CompileError::new(span, format!("invalid float literal: {text}"))
                })?;
                if x.is_infinite() {
                    return Err(CompileError::new(
                        span,
                        format!("float literal out of range: {text}"),
                    ));
                }
                col += i - start;
                out.push(Token {
                    tok: Tok::Float(x),
                    span,
                    start,
                    end: i,
                });
                continue;
            }
            let text: String = src[start..i].chars().filter(|&c| c != '_').collect();
            let n = text.parse::<i64>().map_err(|_| {
                CompileError::new(span, format!("integer literal out of range: {text}"))
            })?;
            col += i - start;
            out.push(Token {
                tok: Tok::Int(n),
                span,
                start,
                end: i,
            });
            continue;
        }

        if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &src[start..i];
            col += i - start;
            let tok = match word {
                "t" if bytes.get(i) == Some(&b'"') => Tok::TemplateMark,
                "fn" => Tok::Fn,
                "pub" => Tok::Pub,
                "let" => Tok::Let,
                "var" => Tok::Var,
                "if" => Tok::If,
                "else" => Tok::Else,
                "match" => Tok::Match,
                "while" => Tok::While,
                "return" => Tok::Return,
                "with" => Tok::With,
                "requires" => Tok::Requires,
                "ensures" => Tok::Ensures,
                "invariant" => Tok::Invariant,
                "decreases" => Tok::Decreases,
                "where" => Tok::Where,
                "spawn" => Tok::Spawn,
                "school" => Tok::School,
                "select" => Tok::Select,
                "for" => Tok::For,
                "break" => Tok::Break,
                "continue" => Tok::Continue,
                "in" => Tok::In,
                "true" => Tok::True,
                "false" => Tok::False,
                "struct" => Tok::Struct,
                "enum" => Tok::Enum,
                "_" => Tok::Underscore,
                w if w.as_bytes()[0].is_ascii_uppercase() => Tok::Upper(w.to_string()),
                w => Tok::Lower(w.to_string()),
            };
            out.push(Token {
                tok,
                span,
                start,
                end: i,
            });
            continue;
        }

        if c == b'\'' {
            let start = i;
            let (ch, next) = scan_char(src, i + 1, span)?;
            i = next;
            col += src[start..i].chars().count();
            out.push(Token {
                tok: Tok::Char(ch as u32),
                span,
                start,
                end: i,
            });
            continue;
        }

        if c == b'"' {
            let start = i;
            let (text, next, interp) = scan_string(src, i + 1, span)?;
            i = next;
            col += src[start..i].chars().count();
            let tok = if interp {
                brackets.push(b'$');
                Tok::StrStart(text)
            } else {
                Tok::Str(text)
            };
            out.push(Token {
                tok,
                span,
                start,
                end: i,
            });
            continue;
        }

        // The `}` that ends an interpolation continues the string.
        if c == b'}' && brackets.last() == Some(&b'$') {
            brackets.pop();
            let start = i;
            let (text, next, interp) = scan_string(src, i + 1, span)?;
            i = next;
            col += src[start..i].chars().count();
            let tok = if interp {
                brackets.push(b'$');
                Tok::StrMid(text)
            } else {
                Tok::StrEnd(text)
            };
            out.push(Token {
                tok,
                span,
                start,
                end: i,
            });
            continue;
        }

        // Typed hole: `?name`
        if c == b'?'
            && bytes
                .get(i + 1)
                .is_some_and(|b| b.is_ascii_lowercase() || *b == b'_')
        {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            col += i - start;
            out.push(Token {
                tok: Tok::Hole(src[start + 1..i].to_string()),
                span,
                start,
                end: i,
            });
            continue;
        }

        let two = |a: u8, b: u8| c == a && bytes.get(i + 1) == Some(&b);
        let (tok, len) = if two(b'-', b'>') {
            (Tok::Arrow, 2)
        } else if two(b'=', b'>') {
            (Tok::FatArrow, 2)
        } else if two(b'=', b'=') {
            (Tok::EqEq, 2)
        } else if two(b'!', b'=') {
            (Tok::NotEq, 2)
        } else if two(b'<', b'=') {
            (Tok::Le, 2)
        } else if two(b'>', b'=') {
            (Tok::Ge, 2)
        } else if two(b'&', b'&') {
            (Tok::AndAnd, 2)
        } else if two(b'|', b'>') {
            (Tok::Pipe, 2)
        } else if two(b'|', b'|') {
            (Tok::OrOr, 2)
        } else if two(b'.', b'.') && bytes.get(i + 2) == Some(&b'=') {
            (Tok::DotDotEq, 3)
        } else if two(b'.', b'.') {
            (Tok::DotDot, 2)
        } else {
            let t = match c {
                b'(' => Tok::LParen,
                b')' => Tok::RParen,
                b'{' => Tok::LBrace,
                b'}' => Tok::RBrace,
                b'[' => Tok::LBracket,
                b']' => Tok::RBracket,
                b',' => Tok::Comma,
                b':' => Tok::Colon,
                b';' => Tok::Semi,
                b'.' => Tok::Dot,
                b'?' => Tok::Question,
                b'@' => Tok::At,
                b'+' => Tok::Plus,
                b'-' => Tok::Minus,
                b'*' => Tok::Star,
                b'/' => Tok::Slash,
                b'%' => Tok::Percent,
                b'!' => Tok::Bang,
                b'=' => Tok::Assign,
                b'<' => Tok::Lt,
                b'>' => Tok::Gt,
                _ => {
                    let ch = src[i..].chars().next().unwrap();
                    return Err(CompileError::new(
                        span,
                        format!("unexpected character '{ch}'"),
                    ));
                }
            };
            (t, 1)
        };
        match tok {
            Tok::LParen => brackets.push(b'('),
            Tok::LBracket => brackets.push(b'['),
            Tok::LBrace => brackets.push(b'{'),
            Tok::RParen | Tok::RBracket | Tok::RBrace => {
                brackets.pop();
            }
            _ => {}
        }
        out.push(Token {
            tok,
            span,
            start: i,
            end: i + len,
        });
        i += len;
        col += len;
    }

    let span = Span { line, col, file };
    if out.last().is_some_and(|t| ends_statement(&t.tok)) {
        out.push(Token {
            tok: Tok::Semi,
            span,
            start: src.len(),
            end: src.len(),
        });
    }
    out.push(Token {
        tok: Tok::Eof,
        span,
        start: src.len(),
        end: src.len(),
    });
    Ok(out)
}
