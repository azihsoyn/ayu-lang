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

/// What the import path of a style sheet starts with, once parsed.
pub const FILE: &str = "css:";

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

/// The CSS that a program puts on its page.
#[derive(Debug, Default)]
pub struct Sheets {
    /// The style sheets it imports, which come before the project's own.
    pub libraries: String,
    /// Those of its components, which come after it.
    pub parts: String,
    /// The pictures and fonts of `libraries`: the file, and where the page
    /// has it.
    pub files: Vec<(PathBuf, String)>,
    /// What `libraries` names and is not there: the style sheet, the line,
    /// and the name.
    pub missing: Vec<(String, usize, String)>,
}

/// What a program gives its page beside the module, gathered as the program is
/// loaded ([`crate::package::page_given`]), so that a build reads it once.
#[derive(Debug, Default)]
pub struct Given {
    /// Its source files.
    pub files: Vec<PathBuf>,
    /// The style sheets it imports.
    pub imports: Vec<crate::ast::Import>,
    /// The CSS of its components, by their names.
    pub styles: Vec<(String, String)>,
    /// The JavaScript files it imports ([`crate::js::files`]).
    pub modules: Vec<String>,
    /// What its `head` puts in the page's `<head>`.
    pub head: Option<crate::head::Head>,
}

impl Given {
    /// Gathers what the `items` of one package give, before the page's own
    /// code is written among them.
    pub(crate) fn add(&mut self, items: &[Item]) {
        let styles = items.iter().filter_map(style_of);
        self.styles
            .extend(styles.map(|(of, text)| (of, text.to_string())));
        for file in crate::js::files(items) {
            if !self.modules.contains(&file) {
                self.modules.push(file);
            }
        }
        self.modules.sort();
    }
}

/// The CSS of `input`, which gives `given`, for its page: the style sheets it imports, in the order
/// it does; and, of its components, the files beside its Ayu files but `own`
/// (the project's style sheet), then the `style`s, those of a package before
/// those of what imports it.
pub fn sheets(input: &Path, given: &Given, own: Option<&Path>) -> Result<Sheets, String> {
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    let own = own.and_then(real);
    let dir = if input.is_dir() {
        input
    } else {
        input.parent().unwrap_or(Path::new(""))
    };
    let root = crate::package::project_root(dir);
    let mut out = Sheets::default();
    let mut there: Vec<_> = own.into_iter().collect();
    for import in &given.imports {
        let Some(path) = import.path.strip_prefix(FILE) else {
            continue;
        };
        let file = real(&crate::js::on_disk(&root, path));
        // (The project's own sheet is where it is.)
        if file.as_ref().is_some_and(|f| there.contains(f)) {
            continue;
        }
        there.extend(file);
        let css = library(&root, path, &mut Vec::new(), &mut out)?;
        out.libraries += &format!("/* {path} */\n{}\n\n", css.trim());
    }
    for css in given.files.iter().filter_map(|f| beside(f)) {
        if real(&css).is_some_and(|c| there.contains(&c)) {
            continue;
        }
        let wrong = |e: String| format!("{}: {e}", css.display());
        let text = std::fs::read_to_string(&css).map_err(|e| wrong(e.to_string()))?;
        checked(&text).map_err(wrong)?;
        out.parts += &format!("\n{}\n", text.trim_end());
    }
    for (of, text) in &given.styles {
        let only = format!(":where([{ATTR}=\"{of}\"])");
        out.parts += &format!("\n/* {of} */\n{}\n", scoped(text, &only).trim());
    }
    Ok(out)
}

/// The pictures and fonts that a page is given of a library's.
const SHOWN: [&str; 13] = [
    "avif", "cur", "eot", "gif", "ico", "jpeg", "jpg", "otf", "png", "svg", "ttf", "webp", "woff",
];

fn is_shown(name: &str) -> bool {
    let end = name.rsplit_once('.').map_or("", |n| n.1);
    let end = end.to_ascii_lowercase();
    end == "woff2" || SHOWN.contains(&end.as_str())
}

/// The style sheet at `path` from `root` as `page.css` has it, which is in the
/// page's directory: what it imports is in it, and an address from where it
/// is, of a picture or a font, is one from there. `within` is those it is
/// imported by.
fn library(
    root: &Path,
    path: &str,
    within: &mut Vec<String>,
    out: &mut Sheets,
) -> Result<String, String> {
    if within.iter().any(|p| p == path) {
        return Ok(String::new());
    }
    let wrong = |e: String| format!("{path}: {e}");
    let text = std::fs::read_to_string(crate::js::on_disk(root, path))
        .map_err(|e| wrong(e.to_string()))?;
    let css = text.trim_start_matches('\u{feff}');
    let dir = path.rsplit_once('/').map_or("", |d| d.0);
    within.push(path.into());
    let mut made = String::new();
    let mut i = 0;
    // (`@import` holds only before the first rule.)
    let mut first = true;
    while i < css.len() {
        let rest = &css[i..];
        let is = |w: &str| {
            rest.get(..w.len())
                .is_some_and(|r| r.eq_ignore_ascii_case(w))
        };
        first &= !rest.starts_with('{');
        if first && (is("@import") || is("@charset")) {
            let mut end = i;
            while end < css.len() && !css[end..].starts_with(';') {
                end = token_end(css, end);
            }
            if is("@import") {
                let line = css[i + "@import".len()..end].trim();
                made += &imported(root, dir, line, within, out).map_err(wrong)?;
            }
            i = (end + 1).min(css.len());
            continue;
        }
        let word = css[..i].ends_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_');
        if is("url(") && !word {
            let (address, end) = address(css, i);
            match placed(root, dir, &address) {
                Placed::Elsewhere => made += &css[i..end],
                Placed::Here { file, whole, more } => {
                    let dir = whole.rsplit_once('/').map_or("", |d| d.0);
                    if file.is_file() {
                        shown_with(root, path, dir, &whole, out);
                    } else {
                        let line = css[..i].matches('\n').count() + 1;
                        out.missing.push((path.into(), line, address));
                    }
                    let to = format!("{whole}{more}")
                        .replace('\\', "\\\\")
                        .replace('"', "\\\"");
                    made += &format!("url(\"{to}\")");
                }
                Placed::Outside => {
                    let line = css[..i].matches('\n').count() + 1;
                    out.missing.push((path.into(), line, address));
                    made += &css[i..end];
                }
            }
            i = end;
            continue;
        }
        let end = token_end(css, i).min(css.len());
        made += &css[i..end];
        i = end;
    }
    within.pop();
    checked(&made).map_err(wrong)?;
    Ok(made)
}

/// The files a page is given for `whole`, which the style sheet `sheet` names
/// and which is in the directory `dir`: with those beside it where the
/// directory is for them (`images/`), since the library's script may ask for
/// others there (Leaflet does).
fn shown_with(root: &Path, sheet: &str, dir: &str, whole: &str, out: &mut Sheets) {
    let mut names = vec![whole.to_string()];
    if !dir.is_empty() && !sheet.starts_with(&format!("{dir}/")) {
        for e in std::fs::read_dir(root.join(dir))
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = e.file_name().to_string_lossy().into_owned();
            if is_shown(&name) && e.path().is_file() {
                names.push(format!("{dir}/{name}"));
            }
        }
    }
    names.sort();
    for to in names {
        if !out.files.iter().any(|f| f.1 == to) {
            out.files.push((root.join(&to), to));
        }
    }
}

enum Placed {
    /// A file from the root, and what follows it in the address (`?#iefix`).
    Here {
        file: PathBuf,
        whole: String,
        more: String,
    },
    /// Of another place, or no file: `https:`, `data:`, `/x`, `#x`.
    Elsewhere,
    /// Out of the project.
    Outside,
}

/// Where the file is that a style sheet in the directory `dir` names.
fn placed(root: &Path, dir: &str, address: &str) -> Placed {
    let end = address.find(['?', '#']).unwrap_or(address.len());
    let (path, more) = address.split_at(end);
    if path.is_empty() || path.starts_with('/') || path.contains(':') {
        return Placed::Elsewhere;
    }
    match crate::js::from_root(dir, path) {
        Some(whole) => Placed::Here {
            file: crate::js::on_disk(root, &whole),
            whole,
            more: more.into(),
        },
        None => Placed::Outside,
    }
}

/// The address of the `url(` at `i` in `css`, and where what it is in ends.
fn address(css: &str, i: usize) -> (String, usize) {
    let from = i + 4;
    let rest = &css[from..];
    let start = from + (rest.len() - rest.trim_start().len());
    let (inside, end) = if css[start..].starts_with(['"', '\'']) {
        let close = token_end(css, start);
        let end = css[close..].find(')').map_or(css.len(), |n| close + n + 1);
        (css[start + 1..close.max(start + 2) - 1].to_string(), end)
    } else {
        let end = token_end(css, i);
        let inside = css[start.min(end)..end].trim_end_matches(')');
        (inside.trim().to_string(), end)
    };
    let mut out = String::new();
    let mut escaped = false;
    for c in inside.chars() {
        if !escaped && c == '\\' {
            escaped = true;
            continue;
        }
        escaped = false;
        out.push(c);
    }
    (out, end)
}

/// What `@import` of `line` (`"./x.css" print`) gives, in a style sheet of the
/// directory `dir`.
fn imported(
    root: &Path,
    dir: &str,
    line: &str,
    within: &mut Vec<String>,
    out: &mut Sheets,
) -> Result<String, String> {
    let (of, end) = if line.starts_with(['"', '\'']) {
        let end = token_end(line, 0);
        (line[1..end.max(2) - 1].to_string(), end)
    } else if line
        .get(..4)
        .is_some_and(|u| u.eq_ignore_ascii_case("url("))
    {
        address(line, 0)
    } else {
        return Err(format!("`@import {line}` names no file"));
    };
    let when = line[end..].trim();
    let Placed::Here { file, whole, .. } = placed(root, dir, &of) else {
        return Err(format!(
            "`@import` of {of:?}, which is no file of the project: put it beside this one"
        ));
    };
    if !file.is_file() {
        return Err(format!(
            "`@import` of {of:?}, which is not there: no file {whole}"
        ));
    }
    let word = |w: &str| {
        when.get(..w.len())
            .is_some_and(|r| r.eq_ignore_ascii_case(w))
    };
    if word("layer") || word("supports(") {
        return Err(format!(
            "`@import` of {of:?} with `{when}` is not read: only with nothing after it, or a media query"
        ));
    }
    let css = library(root, &whole, within, out)?;
    Ok(if when.is_empty() {
        format!("{css}\n")
    } else {
        format!("@media {when} {{\n{css}\n}}\n")
    })
}

/// `own`, the project's style sheet, with `libraries` before its rules: what
/// holds only at the start of a style sheet (`@import`, `@charset`) stays
/// there.
pub fn after(libraries: &str, own: &str) -> String {
    let mut start = 0;
    let mut i = 0;
    while i < own.len() {
        let rest = &own[i..];
        if rest.starts_with(|c: char| c.is_whitespace()) || rest.starts_with("/*") {
            i = token_end(own, i);
            continue;
        }
        let at = |w: &str| {
            rest.get(..w.len())
                .is_some_and(|r| r.eq_ignore_ascii_case(w))
        };
        if !at("@import") && !at("@charset") {
            break;
        }
        while i < own.len() && !own[i..].starts_with(';') {
            i = token_end(own, i);
        }
        i = (i + 1).min(own.len());
        start = i;
    }
    let (first, rules) = own.split_at(start);
    if first.is_empty() {
        format!("{libraries}{rules}")
    } else {
        format!("{first}\n{libraries}{}", rules.trim_start())
    }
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
