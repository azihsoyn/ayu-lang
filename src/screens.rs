//! `ayu screens`: the pages a web app reaches, written out (SPEC §10.4, §12).
//!
//! The app's `main` is `browser.page_app(first, view, opened)`. The program gets one
//! more function, `ayu_screens`, which calls `browser.screens` with those three,
//! the sample texts and the depth, and prints each page found; the command
//! runs it and writes what it printed as a catalog (`index.html`) and as text
//! to compare between versions (`screens.txt`).

use crate::ast::{Expr, ExprKind, Item, Program};
use crate::error::{CompileError, Span};

/// The function added to the program.
pub const ENTRY: &str = "ayu_screens";

/// What `ayu_screens` prints, before the steps of a page and before its HTML.
const SCREEN: &str = "ayu:screen";
const HTML: &str = "ayu:html";

/// A page found: what a person does to reach it, and its HTML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    pub steps: Vec<String>,
    pub html: String,
}

/// Adds `ayu_screens` to `program`, whose `main` must be
/// `browser.page_app(first, view, opened)`, followed by any of the app's
/// methods (`.js(op)`, `.keep_on_reload()`).
pub fn add_entry(program: &mut Program, texts: &[String], depth: i64) -> Result<(), CompileError> {
    let not_an_app = |at: Span| {
        CompileError::new(
            at,
            "ayu screens needs a web app: `pub fn main() -> browser.App[S] with Dom = browser.page_app(first, view, opened)` (SPEC §10.4)".to_string(),
        )
    };
    let main = program
        .items
        .iter()
        .find_map(|i| match i {
            Item::Fn(f) if f.name == "main" && f.package.is_empty() => Some(f),
            _ => None,
        })
        .ok_or_else(|| not_an_app(Span::default()))?;
    let mut body = &main.body;
    while let ExprKind::Block(b) = &body.kind {
        match (&b.stmts[..], &b.tail) {
            ([], Some(t)) => body = t,
            _ => return Err(not_an_app(main.span)),
        }
    }
    // The app's methods: what the page's JavaScript might send is not tried,
    // and keeping the value across a reload changes no screen.
    while let ExprKind::Method(app, method, args) = &body.kind {
        match (method.as_str(), &args[..]) {
            ("js", [_]) | ("keep_on_reload", []) => {}
            _ => return Err(not_an_app(main.span)),
        }
        body = app;
    }
    let (first, view, opened) = match &body.kind {
        ExprKind::Call(name, args) if name == "std/browser.page_app" => match &args[..] {
            [first, view, opened] => (first.clone(), view.clone(), opened.clone()),
            _ => return Err(not_an_app(main.span)),
        },
        _ => return Err(not_an_app(main.span)),
    };
    let src = format!(
        "import \"std/browser\"\n\
         pub fn {ENTRY}() with Stdio, Dom {{\n\
         \x20 for s in browser.screens(ayu_first(), ayu_view(), ayu_opened(), ayu_texts(), {depth}) {{\n\
         \x20   print({SCREEN:?})\n\
         \x20   for step in s.steps {{\n\
         \x20     print(step)\n\
         \x20   }}\n\
         \x20   print({HTML:?})\n\
         \x20   print(s.html)\n\
         \x20 }}\n\
         }}\n"
    );
    let tokens = crate::lexer::lex(&src)?;
    let mut entry = crate::parser::parse_in(tokens, &src, "")?;
    let texts = Expr {
        kind: ExprKind::List(
            texts
                .iter()
                .map(|t| Expr {
                    kind: ExprKind::Str(t.clone()),
                    span: main.span,
                })
                .collect(),
        ),
        span: main.span,
    };
    for item in &mut entry.items {
        if let Item::Fn(f) = item {
            f.body.walk_mut(&mut |e| {
                let ExprKind::Call(name, args) = &e.kind else {
                    return;
                };
                if !args.is_empty() {
                    return;
                }
                let with = match name.as_str() {
                    "ayu_first" => &first,
                    "ayu_view" => &view,
                    "ayu_opened" => &opened,
                    "ayu_texts" => &texts,
                    _ => return,
                };
                *e = with.clone();
            });
        }
    }
    program.items.extend(entry.items);
    Ok(())
}

/// The pages in what `ayu_screens` printed.
pub fn read(printed: &[String]) -> Vec<Screen> {
    let mut out: Vec<Screen> = Vec::new();
    let mut lines = printed.iter();
    while let Some(line) = lines.next() {
        if line != SCREEN {
            continue;
        }
        let mut steps = Vec::new();
        for l in lines.by_ref() {
            if l == HTML {
                break;
            }
            steps.push(l.clone());
        }
        let html = lines.next().cloned().unwrap_or_default();
        out.push(Screen { steps, html });
    }
    out
}

/// The pages as text, one after another, to compare between versions:
///
/// ```text
/// screen 2: type "milk" into input "What needs doing?"
/// <div class="todo">...</div>
/// ```
pub fn text(screens: &[Screen]) -> String {
    let mut out = String::new();
    for (i, s) in screens.iter().enumerate() {
        let steps = if s.steps.is_empty() {
            "the start".to_string()
        } else {
            s.steps.join(", ")
        };
        out += &format!("screen {}: {steps}\n{}\n\n", i + 1, s.html);
    }
    out
}

/// The pages as one HTML page: each drawn as it is, with the steps to it.
pub fn catalog(title: &str, screens: &[Screen]) -> String {
    let esc = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    };
    let mut out = format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>{} screens</title>\n<style>\n\
         body {{ font-family: system-ui, sans-serif; margin: 2rem; }}\n\
         section {{ margin: 0 0 2rem; }}\n\
         ol {{ color: #555; }}\n\
         .screen {{ border: 1px solid #ccc; border-radius: 6px; padding: 1rem; }}\n\
         </style>\n</head>\n<body>\n<h1>{}: {} screens</h1>\n",
        esc(title),
        esc(title),
        screens.len()
    );
    for (i, s) in screens.iter().enumerate() {
        out += &format!("<section>\n<h2>Screen {}</h2>\n", i + 1);
        if s.steps.is_empty() {
            out += "<p>The start.</p>\n";
        } else {
            out += "<ol>\n";
            for step in &s.steps {
                out += &format!("<li>{}</li>\n", esc(step));
            }
            out += "</ol>\n";
        }
        // The page's HTML, which `html.render` escaped, drawn as it is.
        out += &format!("<div class=\"screen\">{}</div>\n</section>\n", s.html);
    }
    out + "</body>\n</html>\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printed_lines_are_read_as_screens() {
        let printed: Vec<String> = [
            SCREEN,
            HTML,
            "<p>a</p>",
            SCREEN,
            "click button \"x\"",
            "type \"b\" into input \"y\"",
            HTML,
            "<p>b</p>",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let screens = read(&printed);
        assert_eq!(screens.len(), 2);
        assert_eq!(
            text(&screens),
            "screen 1: the start\n<p>a</p>\n\nscreen 2: click button \"x\", type \"b\" into input \"y\"\n<p>b</p>\n\n"
        );
        let page = catalog("app", &screens);
        assert!(page.contains("<h1>app: 2 screens</h1>"));
        assert!(page.contains("<li>click button &quot;x&quot;</li>"));
        assert!(page.contains("<div class=\"screen\"><p>b</p></div>"));
    }
}
