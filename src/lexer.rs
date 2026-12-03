//! Lexer with Go-style automatic statement termination.
//!
//! A newline ends a statement when the last token on the line could end an
//! expression (an identifier, a literal, `)`, `]`, `}`, `return`, ...).
//! Newlines inside `(...)` and `[...]` are ignored.

use crate::error::{CompileError, Span};

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Int(i64),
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
    Where,
    Spawn,
    School,
    /// `?name`: a typed hole.
    Hole(String),
    /// `"..."`. Only test names use strings so far.
    Str(String),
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
            | Tok::Lower(_)
            | Tok::Upper(_)
            | Tok::True
            | Tok::False
            | Tok::Underscore
            | Tok::Return
            | Tok::Hole(_)
            | Tok::Str(_)
            | Tok::RParen
            | Tok::RBracket
            | Tok::RBrace
    )
}

pub fn lex(src: &str) -> Result<Vec<Token>, CompileError> {
    let bytes = src.as_bytes();
    let mut out: Vec<Token> = Vec::new();
    // Stack of open brackets: b'(' , b'[' or b'{'.
    let mut brackets: Vec<u8> = Vec::new();
    let mut i = 0;
    let mut line = 1;
    let mut col = 1;

    let newline_significant =
        |brackets: &Vec<u8>| !matches!(brackets.last(), Some(b'(') | Some(b'['));

    while i < bytes.len() {
        let c = bytes[i];
        let span = Span { line, col };

        if c == b'\n' {
            if newline_significant(&brackets) && out.last().is_some_and(|t| ends_statement(&t.tok))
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
                "where" => Tok::Where,
                "spawn" => Tok::Spawn,
                "school" => Tok::School,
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

        if c == b'"' {
            let start = i;
            let mut text = String::new();
            i += 1;
            loop {
                match bytes.get(i) {
                    None | Some(b'\n') => {
                        return Err(CompileError::new(span, "unterminated string literal"));
                    }
                    Some(b'"') => break,
                    Some(b'\\') => {
                        let esc = match bytes.get(i + 1) {
                            Some(b'"') => '"',
                            Some(b'\\') => '\\',
                            Some(b'n') => '\n',
                            Some(b't') => '\t',
                            _ => {
                                return Err(CompileError::new(
                                    span,
                                    "unknown escape in string literal; use \\\", \\\\, \\n or \\t",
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
            i += 1;
            col += src[start..i].chars().count();
            out.push(Token {
                tok: Tok::Str(text),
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
        } else if two(b'|', b'|') {
            (Tok::OrOr, 2)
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

    let span = Span { line, col };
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
