//! What a page puts in its `<head>` (SPEC §10.4): `fn head() -> html.Head =
//! <head>...</head>` beside the page's `main`. The build writes it in
//! `index.html`, so it is there before any Wasm has come: an icon, a font, a
//! script that runs before the page is drawn.
//!
//! It is read from the parser's tree, as a component's `style` is
//! ([`crate::styles`]), and the function itself is never called.

use crate::ast::{Block, Expr, ExprKind, FnDecl, Item, TypeExpr};
use crate::error::{CompileError, Span};

/// What `<head>...</head>` of a `head` becomes.
const HEAD: &str = "std/html.head";

/// What the page's `<head>` has of the program's.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Head {
    /// Its `<title>`, as HTML has it, and where it is.
    pub title: Option<(String, Span)>,
    /// Its other tags, as HTML, in the order written.
    pub tags: Vec<String>,
    /// The addresses in them of files beside the page (`./favicon.svg`).
    pub files: Vec<(String, Span)>,
    /// Whether it says the `viewport`, which the build says without it.
    pub viewport: bool,
}

/// Whether `f` gives the page's `<head>`, by its type.
pub fn gives_head(f: &FnDecl) -> bool {
    matches!(&f.ret, Some(TypeExpr::Named(n, _, _)) if n == "std/html.Head")
}

/// Reads the `head` among the `items` of the package `path`, and gives what it
/// says: its body becomes a call of `html.head`.
pub fn read(items: &mut [Item], path: &str) -> Result<Option<Head>, CompileError> {
    let mut found = None;
    for item in items {
        if let Item::Fn(f) = item
            && gives_head(f)
            && !path.starts_with("std/")
        {
            let plain = path.is_empty()
                && f.owner.is_none()
                && f.name == "head"
                && f.params.is_empty()
                && f.generics.is_empty()
                && f.effects.is_empty();
            if !plain {
                return Err(CompileError::new(
                    f.span,
                    "an html.Head is what a page has in its <head>, `fn head() -> html.Head = <head>...</head>` beside its `main`, with no parameters and no capabilities: the build writes it in index.html",
                ));
            }
            found = Some(head(&f.body)?);
            f.body = Expr {
                kind: ExprKind::Call(HEAD.into(), Vec::new()),
                span: f.body.span,
            };
        }
    }
    Ok(found)
}

/// An element of markup: its tag, its attributes and its content.
fn element(e: &Expr) -> Option<(&str, &[Expr], &[Expr])> {
    match &e.kind {
        ExprKind::Call(n, args) if n == "std/html.element" => match &args[..] {
            [tag, attrs, parts] => match (&tag.kind, &attrs.kind, &parts.kind) {
                (ExprKind::Str(tag), ExprKind::List(attrs), ExprKind::List(parts)) => {
                    Some((tag, attrs, parts))
                }
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

/// What a part of an element's content is, where it is written out: an
/// element or a text.
fn written(part: &Expr) -> Option<&Expr> {
    match &part.kind {
        ExprKind::List(nodes) => match &nodes[..] {
            [node] => Some(node),
            _ => None,
        },
        _ => None,
    }
}

fn text(node: &Expr) -> Option<&str> {
    match &node.kind {
        ExprKind::Ctor(n, args) if n == "std/html.Text" => match &args[..] {
            [
                Expr {
                    kind: ExprKind::Str(text),
                    ..
                },
            ] => Some(text),
            _ => None,
        },
        _ => None,
    }
}

/// An attribute written out, `rel="icon"`: its name and its value.
fn attribute(a: &Expr) -> Option<(&str, &str)> {
    let ExprKind::Ctor(some, of) = &a.kind else {
        return None;
    };
    let [prop] = &of[..] else { return None };
    match &prop.kind {
        ExprKind::Ctor(n, args) if some == "Some" && n == "std/html.Prop" => match &args[..] {
            [name, value] => match (&name.kind, &value.kind) {
                (ExprKind::Str(name), ExprKind::Str(value)) => Some((name, value)),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

fn head(body: &Expr) -> Result<Head, CompileError> {
    if let ExprKind::Block(Block {
        stmts,
        tail: Some(t),
        ..
    }) = &body.kind
        && stmts.is_empty()
    {
        return head(t);
    }
    let Some(("head", [], parts)) = element(body) else {
        return Err(CompileError::new(
            body.span,
            "a page's head is `<head>...</head>`, with nothing else",
        ));
    };
    let fixed = |span| {
        CompileError::new(
            span,
            "a page's <head> is written when the page is built, so it holds only what is written out: no `${...}`, no `$if` and no part",
        )
    };
    let mut out = Head::default();
    for part in parts {
        let node = written(part).ok_or_else(|| fixed(part.span))?;
        let Some((tag, attrs, inside)) = element(node) else {
            return Err(CompileError::new(
                node.span,
                "a page's <head> holds tags, and no text of its own",
            ));
        };
        let wrong = |why: &str| Err(CompileError::new(node.span, why));
        match tag {
            "title" | "link" | "meta" | "script" => {}
            "style" => {
                return wrong(
                    "a page's content security policy refuses a <style> in its HTML: put the CSS in the project's style sheet (`style` of `[web]` in ayu.toml)",
                );
            }
            "base" => {
                return wrong(
                    "a page has its <base> from the server, so that its files are found at each of its addresses",
                );
            }
            _ => {
                return Err(CompileError::new(
                    node.span,
                    format!(
                        "<{tag}> does not go in a page's <head>, which holds <title>, <link>, <meta> and <script src=\"...\">"
                    ),
                ));
            }
        }
        let mut said = Vec::new();
        for a in attrs {
            said.push(attribute(a).ok_or_else(|| fixed(a.span))?);
        }
        let of = |name: &str| said.iter().find(|(n, _)| *n == name).map(|(_, v)| *v);
        let mut words = String::new();
        for part in inside {
            let node = written(part).ok_or_else(|| fixed(part.span))?;
            let Some(text) = text(node) else {
                return Err(CompileError::new(
                    node.span,
                    format!("<{tag}> holds text alone"),
                ));
            };
            words += text;
        }
        if tag == "title" {
            if out.title.is_some() {
                return wrong("a page has one <title>");
            }
            out.title = Some((crate::web::escaped(words.trim()), node.span));
            continue;
        }
        if tag == "meta" && of("charset").is_some() {
            return wrong("a page is in UTF-8, which the build says: leave the charset out");
        }
        if tag == "script" && (of("src").is_none() || !words.trim().is_empty()) {
            return wrong(
                "a page's content security policy refuses a script in its HTML: put it in a file of its own, `<script src=\"./theme.js\"></script>`",
            );
        }
        out.viewport |= tag == "meta" && of("name") == Some("viewport");
        if let Some(file) = of(if tag == "script" { "src" } else { "href" }).and_then(beside) {
            out.files.push((file, node.span));
        }
        let mut html = format!("<{tag}");
        for (name, value) in &said {
            html += " ";
            html += name;
            if !value.is_empty() {
                html += &format!("=\"{}\"", crate::web::escaped(value));
            }
        }
        html += if tag == "script" { "></script>" } else { ">" };
        out.tags.push(html);
    }
    Ok(out)
}

/// The file beside the page that `address` is of, if it is of one: not
/// `https://...`, `data:...`, `/x` (the server's) or `#x`, nor a name with
/// characters written as `%20`.
fn beside(address: &str) -> Option<String> {
    let path = address.split(['?', '#']).next().unwrap_or("");
    let path = path.strip_prefix("./").unwrap_or(path);
    let other = path.is_empty() || path.starts_with('/') || path.contains([':', '%']);
    (!other).then(|| path.to_string())
}
