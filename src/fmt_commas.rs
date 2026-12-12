//! The commas pass of `ayu fmt` (SPEC §3, "Separators"): in `( )` and `[ ]`, a
//! list on one line has no `,` after its last element, and a list over
//! several lines none at the ends of its lines, where the line end separates.
//!
//! A comma goes only after a token that can end an element, so that the line
//! end takes its place; the result is checked to lex as the input did with
//! each such `,` read as a line end, or else the file is left as it was.

use crate::lexer::{self, Tok, Token};

/// `src` without the commas a line end or the closing bracket makes
/// unneeded. A file that does not lex is left as it is.
pub fn canonical(src: &str) -> String {
    let Ok(tokens) = lexer::lex(src) else {
        return src.to_string();
    };
    // The brackets open at each token, innermost last.
    let mut open: Vec<&Tok> = Vec::new();
    // Each comma to drop, with whether a line end takes its place.
    let mut drop: Vec<(usize, bool)> = Vec::new();
    for (i, t) in tokens.iter().enumerate() {
        match t.tok {
            Tok::LParen | Tok::LBracket | Tok::LBrace => open.push(&t.tok),
            Tok::RParen | Tok::RBracket | Tok::RBrace => {
                open.pop();
            }
            Tok::Comma => {
                if !matches!(open.last(), Some(Tok::LParen | Tok::LBracket)) || i == 0 {
                    continue;
                }
                if !lexer::ends_statement(&tokens[i - 1].tok) {
                    continue;
                }
                let Some(next) = tokens.get(i + 1) else {
                    continue;
                };
                let closes = matches!(next.tok, Tok::RParen | Tok::RBracket);
                if next.span.line > t.span.line {
                    drop.push((i, !closes));
                } else if closes {
                    drop.push((i, false));
                }
            }
            _ => {}
        }
    }
    if drop.is_empty() {
        return src.to_string();
    }
    // Each comma goes, and the layout after this pass fixes the spaces.
    let mut out = String::with_capacity(src.len());
    let mut at = 0;
    for &(i, _) in &drop {
        out.push_str(&src[at..tokens[i].start]);
        at = tokens[i].end;
    }
    out.push_str(&src[at..]);
    // What it must lex to: the input's tokens, each dropped comma a line end
    // or nothing.
    let mut want: Vec<&Tok> = Vec::new();
    let mut d = drop.iter().peekable();
    for (i, t) in tokens.iter().enumerate() {
        match d.peek() {
            Some(&&(k, line_end)) if k == i => {
                d.next();
                if line_end {
                    want.push(&Tok::Semi);
                }
            }
            _ => want.push(&t.tok),
        }
    }
    match lexer::lex(&out) {
        Ok(got) if same(&got, &want) => out,
        _ => src.to_string(),
    }
}

fn same(got: &[Token], want: &[&Tok]) -> bool {
    got.len() == want.len() && got.iter().zip(want).all(|(g, w)| &g.tok == *w)
}

#[cfg(test)]
mod tests {
    use super::canonical;

    #[test]
    fn a_list_on_one_line_has_no_last_comma() {
        assert_eq!(canonical("fn f() = g(1, 2,)\n"), "fn f() = g(1, 2)\n");
        assert_eq!(canonical("fn f() = [1, 2, ]\n"), "fn f() = [1, 2 ]\n");
    }

    #[test]
    fn a_list_over_lines_has_no_commas_at_their_ends() {
        assert_eq!(
            canonical("fn f() = g(\n  1,\n  2,\n)\n"),
            "fn f() = g(\n  1\n  2\n)\n"
        );
        assert_eq!(
            canonical("fn f() = [\n  1, // one\n  2\n]\n"),
            "fn f() = [\n  1 // one\n  2\n]\n"
        );
    }

    #[test]
    fn other_commas_stay() {
        for src in [
            "fn f() = g(1, 2)\n",
            "fn f(a: Int, b: Int) -> Int with Stdio,\n  Net = a\n",
            "struct P { x: Int,\n  y: Int }\n",
            "fn f() = g(1 +,\n 2)\n",
        ] {
            assert_eq!(canonical(src), src);
        }
    }
}
