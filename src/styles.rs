//! A component's own CSS (SPEC §10.4): `pub fn style() -> html.Css =
//! <style>...</style>` beside its `view`, and a `.css` file beside an Ayu
//! file.
//!
//! The style sheet of a component holds for the elements the component writes,
//! and no others: each of them has the attribute `data-part`, with the
//! component's name, and `page.css` has the CSS with every selector asking for
//! it (`p { ... }` is `p:where([data-part="card.Card"]) { ... }`), as Vue's
//! `<style scoped>` and Svelte do. (CSS's own `@scope` cannot tell what is
//! put in a component from what the component draws, and does not match its
//! outermost element by name.) A component without a `style` has no such
//! attribute.

use std::path::{Path, PathBuf};

use crate::ast::{Block, Expr, ExprKind, FnDecl, Item, TypeExpr};
use crate::error::{CompileError, Span};

/// The attribute that says of which component an element is.
pub const ATTR: &str = "data-part";

/// What `<style>...</style>` of a `style` becomes.
const CSS: &str = "std/html.css";

/// Reads the `style`s among the `items` of the package `path`: each becomes a
/// call of `html.css` with its text, and the elements of its component say
/// whose they are.
pub fn read(items: &mut [Item], path: &str) -> Result<(), CompileError> {
    let mut styled = Vec::new();
    for item in items.iter_mut() {
        if let Item::Fn(f) = item
            && gives_css(f)
            && !path.starts_with("std/")
        {
            let of = owner(f)
                .filter(|_| f.params.is_empty() && f.generics.is_empty() && is_style(f))
                .map(str::to_string)
                .ok_or_else(|| {
                    CompileError::new(
                        f.span,
                        "an html.Css is a component's style sheet, `pub fn style() -> html.Css = <style>...</style>` in the `impl` of its type, with no parameters: it is the same for each of them, and a value is given to it as a CSS variable, `<section style=\"--accent: ${color}\">`",
                    )
                })?;
            let (text, at) = text_of(&f.body).ok_or_else(|| {
                CompileError::new(
                    f.body.span,
                    format!("the style of {of} is `<style>...</style>`, with nothing else"),
                )
            })?;
            checked(&text).map_err(|e| CompileError::new(at, format!("the CSS of {of}: {e}")))?;
            let here = |kind| Expr { kind, span: at };
            f.body = here(ExprKind::Call(CSS.into(), vec![here(ExprKind::Str(text))]));
            styled.push(of);
        }
    }
    for item in items {
        if let Item::Fn(f) = item
            && let Some(of) = drawn_by(f).filter(|of| styled.iter().any(|s| s == of))
        {
            let of = whole(path, of);
            f.body.walk_mut(&mut |e| mark(e, &of));
        }
    }
    Ok(())
}

/// Whose elements `f` writes: a method, its type's; another function, those of
/// the type whose page it gives (`fn row(r: Row) -> html.Html[Card]`).
fn drawn_by(f: &FnDecl) -> Option<&str> {
    owner(f).or_else(|| match f.ret.as_ref()? {
        TypeExpr::Named(n, of, _) if n == "std/html.Html" => match &of[..] {
            [TypeExpr::Named(of, _, _)] => Some(of),
            _ => None,
        },
        _ => None,
    })
}

fn mark(e: &mut Expr, of: &str) {
    let span = e.span;
    if let ExprKind::Call(n, args) = &mut e.kind
        && n == "std/html.element"
        && let Some(Expr {
            kind: ExprKind::List(attrs),
            ..
        }) = args.get_mut(1)
    {
        let here = |kind| Expr { kind, span };
        let text = |s: &str| here(ExprKind::Str(s.into()));
        let prop = ExprKind::Ctor("std/html.Prop".into(), vec![text(ATTR), text(of)]);
        attrs.push(here(ExprKind::Ctor("Some".into(), vec![here(prop)])));
    }
}

/// The type `name` of the package `path`, as a page's CSS has it.
fn whole(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.to_string()
    } else {
        format!("{path}.{name}")
    }
}

/// A component's CSS, by its name.
fn style_of(item: &Item) -> Option<(String, &str)> {
    match item {
        Item::Fn(f) if gives_css(f) => match &f.body.kind {
            ExprKind::Call(n, args) if n == CSS => match &args[..] {
                [
                    Expr {
                        kind: ExprKind::Str(text),
                        ..
                    },
                ] => Some((whole(&f.package, owner(f)?), text)),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

fn gives_css(f: &FnDecl) -> bool {
    matches!(&f.ret, Some(TypeExpr::Named(n, _, _)) if n == "std/html.Css")
}

fn is_style(f: &FnDecl) -> bool {
    f.owner.as_ref().is_some_and(|o| o.method == "style")
}

/// The type whose own method `f` is.
fn owner(f: &FnDecl) -> Option<&str> {
    let o = f.owner.as_ref().filter(|o| o.trait_name.is_none())?;
    match &o.self_ty {
        TypeExpr::Named(n, _, _) => Some(n),
        _ => None,
    }
}

/// The text of `<style>...</style>`, if `e` is that.
fn text_of(e: &Expr) -> Option<(String, Span)> {
    match &e.kind {
        ExprKind::Block(Block {
            stmts,
            tail: Some(t),
            ..
        }) if stmts.is_empty() => text_of(t),
        ExprKind::Call(n, args) if n == "std/html.element" => match &args[..] {
            [
                Expr {
                    kind: ExprKind::Str(tag),
                    ..
                },
                Expr {
                    kind: ExprKind::List(attrs),
                    ..
                },
                Expr {
                    kind: ExprKind::List(parts),
                    ..
                },
            ] if tag == "style" && attrs.is_empty() => match &parts[..] {
                [] => Some((String::new(), e.span)),
                [part] => match &part.kind {
                    ExprKind::List(nodes) => match &nodes[..] {
                        [
                            Expr {
                                kind: ExprKind::Ctor(_, text),
                                ..
                            },
                        ] => match &text[..] {
                            [
                                Expr {
                                    kind: ExprKind::Str(text),
                                    ..
                                },
                            ] => Some((text.clone(), e.span)),
                            _ => None,
                        },
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

/// Whether `css` can be put in a style sheet with others: what it opens it
/// closes, and no more, so that it takes in nothing of what comes after it.
fn checked(css: &str) -> Result<(), String> {
    let chars: Vec<char> = css.chars().collect();
    let at = |i: usize| chars.get(i).copied().unwrap_or('\0');
    let word = |i: usize, w: &str| {
        w.chars()
            .enumerate()
            .all(|(k, c)| at(i + k).to_ascii_lowercase() == c)
    };
    let mut open: Vec<char> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 1,
            '/' if at(i + 1) == '*' => {
                i += 2;
                while i < chars.len() && !(chars[i] == '*' && at(i + 1) == '/') {
                    i += 1;
                }
                if i >= chars.len() {
                    return Err("a comment is not closed".into());
                }
                i += 1;
            }
            quote @ ('"' | '\'') => {
                i += 1;
                while i < chars.len() && chars[i] != quote && chars[i] != '\n' {
                    i += if chars[i] == '\\' { 2 } else { 1 };
                }
                if at(i) != quote {
                    return Err("a text in quotes is not closed".into());
                }
            }
            '$' if at(i + 1) == '{' => {
                return Err("it takes no `${...}`: give the value as a CSS variable, `<section style=\"--accent: ${color}\">`, and use `var(--accent)`".into());
            }
            '@' if word(i, "@import") => {
                return Err("`@import` holds only at the start of a page's style sheet".into());
            }
            // An address without quotes, where nothing else is read.
            'u' | 'U' if word(i, "url(") => {
                i += 4;
                while at(i).is_whitespace() {
                    i += 1;
                }
                if at(i) != '"' && at(i) != '\'' {
                    while i < chars.len() && chars[i] != ')' {
                        i += if chars[i] == '\\' { 2 } else { 1 };
                    }
                    if i >= chars.len() {
                        return Err("`(` is not closed".into());
                    }
                } else {
                    open.push('(');
                    continue;
                }
            }
            c @ ('{' | '(' | '[') => open.push(c),
            c @ ('}' | ')' | ']') => {
                let opens = match c {
                    '}' => '{',
                    ')' => '(',
                    _ => '[',
                };
                match open.pop() {
                    Some(o) if o == opens => {}
                    Some(o) => return Err(format!("`{o}` is not closed before `{c}`")),
                    None => return Err(format!("`{c}` closes nothing")),
                }
            }
            _ => {}
        }
        i += 1;
    }
    match open.pop() {
        Some(o) => Err(format!("`{o}` is not closed")),
        None => Ok(()),
    }
}

/// Where what starts at `i` in `css` ends, if it is read as one: a comment,
/// a text in quotes, an escape, an address without quotes; or else the
/// character after it. (`css` is [`checked`].)
fn token_end(css: &str, i: usize) -> usize {
    let rest = &css[i..];
    let next = |n: usize| {
        let mut n = n.min(rest.len());
        while !rest.is_char_boundary(n) {
            n += 1;
        }
        n
    };
    let until = |from: usize, close: char| {
        let mut escaped = false;
        for (k, c) in rest[from..].char_indices() {
            if !escaped && c == close {
                return from + k + c.len_utf8();
            }
            escaped = !escaped && c == '\\';
        }
        rest.len()
    };
    let first = rest.chars().next().unwrap_or(' ');
    i + match first {
        '\\' => next(1 + rest[1..].chars().next().map_or(0, char::len_utf8)),
        '/' if rest.starts_with("/*") => rest[2..].find("*/").map_or(rest.len(), |n| n + 4),
        '"' | '\'' => until(1, first),
        'u' | 'U'
            if rest
                .get(..4)
                .is_some_and(|u| u.eq_ignore_ascii_case("url(")) =>
        {
            let inside = rest[4..].trim_start();
            if inside.starts_with(['"', '\'']) {
                4
            } else {
                until(4, ')')
            }
        }
        c => c.len_utf8(),
    }
}

/// The end of the block whose `{` is at `i`: after its `}`.
fn block_end(css: &str, mut i: usize) -> usize {
    let mut depth = 0;
    while i < css.len() {
        match css.as_bytes()[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
        i = token_end(css, i);
    }
    css.len()
}

/// `css` with `only` in every selector, on the element it chooses.
fn scoped(css: &str, only: &str) -> String {
    let mut out = String::new();
    // Where the declaration, the rule or the at-rule being read begins.
    let mut start = 0;
    let mut i = 0;
    let mut deep = 0;
    while i < css.len() {
        let end = token_end(css, i);
        match css.as_bytes()[i] {
            b'(' | b'[' => deep += 1,
            b')' | b']' => deep -= 1,
            b';' | b'}' if deep == 0 => {
                out += &css[start..end];
                start = end;
            }
            b'{' if deep == 0 => {
                let head = &css[start..i];
                let name = without_comments(head).trim_start().to_ascii_lowercase();
                let holds_rules = [
                    "@media",
                    "@supports",
                    "@container",
                    "@layer",
                    "@starting-style",
                ]
                .iter()
                .any(|a| name.starts_with(a));
                if name.starts_with('@') && !holds_rules || name.starts_with("--") {
                    // `@keyframes`, `@font-face`: it has no selectors.
                    let after = block_end(css, i);
                    out += &css[start..after];
                    (start, i) = (after, after);
                    continue;
                }
                if name.starts_with('@') {
                    out += head;
                } else {
                    selectors(head, only, &mut out);
                }
                out.push('{');
                start = end;
            }
            _ => {}
        }
        i = end;
    }
    out + &css[start..]
}

fn without_comments(css: &str) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < css.len() {
        let end = token_end(css, i);
        if !css[i..].starts_with("/*") {
            out += &css[i..end];
        }
        i = end;
    }
    out
}

/// Writes the selectors of a rule, `head`, each with `only` on its last
/// element, before a pseudo-element (`p::before`).
fn selectors(head: &str, only: &str, out: &mut String) {
    // Where `only` goes in the selector being read: after what was last read
    // of its last element, or before that element's pseudo-element.
    let mut at: Option<usize> = None;
    let mut fixed = false;
    let mut from = 0;
    let mut i = 0;
    let mut deep = 0;
    let mut write = |from: usize, at: Option<usize>, to: usize| {
        let at = at.unwrap_or(to);
        *out += &head[from..at];
        *out += only;
        *out += &head[at..to];
    };
    while i < head.len() {
        let end = token_end(head, i);
        let c = head.as_bytes()[i];
        let rest = &head[i..];
        if deep == 0 && c == b',' {
            write(from, at, i);
            (from, at, fixed) = (i, None, false);
        } else if deep == 0 && (c.is_ascii_whitespace() || matches!(c, b'>' | b'+' | b'~')) {
            // (What comes after it, if anything does, is another element.)
        } else if !rest.starts_with("/*") {
            let after_gap = at.is_some_and(|a| a != i && !fixed)
                || fixed
                    && head[..i].ends_with(|c: char| c.is_ascii_whitespace() || ">+~".contains(c));
            if deep == 0 && after_gap {
                fixed = false;
            }
            let pseudo = rest.starts_with("::")
                || [":before", ":after", ":first-line", ":first-letter"]
                    .iter()
                    .any(|p| {
                        rest.get(..p.len())
                            .is_some_and(|r| r.eq_ignore_ascii_case(p))
                    });
            if deep == 0 && pseudo && !fixed {
                at = Some(i);
                fixed = true;
            }
            match c {
                b'(' | b'[' => deep += 1,
                b')' | b']' => deep -= 1,
                _ => {}
            }
            if !fixed {
                at = Some(end);
            }
        }
        i = end;
    }
    write(from, at, head.len());
}

/// The `.css` file beside the Ayu file `source` (`card.css` of `card.ayu`).
pub fn beside(source: &Path) -> Option<PathBuf> {
    let css = source.with_extension("css");
    (!source.starts_with("<std>") && css.is_file()).then_some(css)
}

/// The CSS of the components of `input`, for its page: the files beside its
/// Ayu files but `own` (the project's style sheet), then the `style`s, those of
/// a package before those of what imports it.
pub fn sheet(input: &Path, own: Option<&Path>) -> Result<String, String> {
    let mut files = Vec::new();
    let program = crate::package::load(input, &mut files)
        .map_err(|e| crate::package::describe(&files, &e))?;
    let own = own.and_then(|p| std::fs::canonicalize(p).ok());
    let mut out = String::new();
    for css in files.iter().filter_map(|f| beside(f)) {
        if own.is_some() && std::fs::canonicalize(&css).ok() == own {
            continue;
        }
        let wrong = |e: String| format!("{}: {e}", css.display());
        let text = std::fs::read_to_string(&css).map_err(|e| wrong(e.to_string()))?;
        checked(&text).map_err(wrong)?;
        out += &format!("\n{}\n", text.trim_end());
    }
    for (of, text) in program.items.iter().filter_map(style_of) {
        let only = format!(":where([{ATTR}=\"{of}\"])");
        out += &format!("\n/* {of} */\n{}\n", scoped(text, &only).trim());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{checked, scoped};

    #[test]
    fn a_selector_asks_for_the_component_on_the_element_it_chooses() {
        for (css, is) in [
            ("p { color: red }", "p| { color: red }"),
            ("a, b > c { }", "a|, b > c| { }"),
            ("p::before{x:y}", "p|::before{x:y}"),
            ("ul li:hover:AFTER {}", "ul li:hover|:AFTER {}"),
            ("::selection {}", "|::selection {}"),
            ("p ::before {}", "p |::before {}"),
            (
                "p:not(.a, .b), [x=\",{\"] q {}",
                "p:not(.a, .b)|, [x=\",{\"] q| {}",
            ),
            ("ul::part(a) , .b\\, {}", "ul|::part(a) , .b\\,| {}"),
            ("/* a, b */ p /* c */ {}", "/* a, b */ p| /* c */ {}"),
            ("* + 鮎 {}", "* + 鮎| {}"),
            (
                "@media (a, b) { p { c: d; &:hover { e: f } > i { g: h } } } q {}",
                "@media (a, b) { p| { c: d; &:hover| { e: f } > i| { g: h } } } q| {}",
            ),
            (
                "@keyframes x { from { a: b } to { c: d } } p { a: url(;{) }",
                "@keyframes x { from { a: b } to { c: d } } p| { a: url(;{) }",
            ),
            (
                "@layer a; @font-face { src: url( 'a' ) } p { --x: { a: b }; c: d }",
                "@layer a; @font-face { src: url( 'a' ) } p| { --x: { a: b }; c: d }",
            ),
        ] {
            assert_eq!(scoped(css, "|"), is);
        }
    }

    #[test]
    fn css_that_would_reach_outside_is_refused() {
        for css in [
            "",
            "p { color: red }\n@media (width > 3px) { a[href=\"}\"] { b: url(a{b) } }",
            "/* } */ p::before { content: '\\'}' }",
            "p { background: url( \"a)\" ) }",
            "a\\} { color: red }",
        ] {
            assert_eq!(checked(css), Ok(()), "{css}");
        }
        for (css, says) in [
            (
                "p { color: red } } body { color: blue }",
                "`}` closes nothing",
            ),
            ("p { color: red", "`{` is not closed"),
            ("p { color: rgb(1 } q {}", "`(` is not closed before `}`"),
            ("p { color: red } /*", "a comment is not closed"),
            ("p { content: \"a\n }", "a text in quotes is not closed"),
            ("p { background: url(a }", "`(` is not closed"),
            ("p { color: ${c} }", "it takes no `${...}`"),
            ("@IMPORT 'a.css';", "`@import` holds only"),
        ] {
            assert!(checked(css).unwrap_err().starts_with(says), "{css}");
        }
    }
}
