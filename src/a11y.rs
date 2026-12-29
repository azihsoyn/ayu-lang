//! What a person can do with a page, checked where it is written (SPEC
//! §10.4, "Accessibility"). Markup is read into calls of `std/html.element`
//! whose tag and attribute names are text in the source, so the clear cases
//! are compile errors, at the place they are written:
//!
//! - an event a person causes by pressing (`onclick`, a key) is only on an
//!   element a keyboard reaches and a screen reader names: `<li onclick>` is
//!   pressed by a mouse alone;
//! - an `<img>` says what it shows (`alt`), or that it shows nothing
//!   (`alt=""`).
//!
//! Judgments that need the drawn page (contrast, the order of headings) are
//! not here.

use crate::ast::{ExprKind, Item};
use crate::budget::walk;
use crate::error::CompileError;

/// The elements a keyboard reaches and a screen reader names, so that a
/// pressing event on them can be done without a mouse.
const PRESSABLE: &[&str] = &[
    "a", "button", "input", "select", "textarea", "summary", "option",
];

/// The events a person causes by pressing.
const PRESSING: &[&str] = &["click", "dblclick", "keydown", "keyup", "keypress"];

pub fn check(items: &[Item]) -> Result<(), CompileError> {
    for item in items {
        let Item::Fn(f) = item else { continue };
        let mut found: Option<CompileError> = None;
        walk(&f.body, &mut |e| {
            if found.is_some() {
                return;
            }
            let ExprKind::Call(name, args) = &e.kind else {
                return;
            };
            if name != "std/html.element" {
                return;
            }
            let (Some(tag), Some(attrs)) = (args.first(), args.get(1)) else {
                return;
            };
            let (ExprKind::Str(tag), ExprKind::List(attrs)) = (&tag.kind, &attrs.kind) else {
                return;
            };
            found = element(tag, attrs, e.span);
        });
        if let Some(e) = found {
            return Err(e);
        }
    }
    Ok(())
}

/// The keys with a name, as a browser gives it, that `ayu:prevent` may name;
/// `Space` is the one it gives as a space. A character is itself.
const KEYS: &[&str] = &[
    "Enter",
    "Tab",
    "Space",
    "Escape",
    "Backspace",
    "Delete",
    "Insert",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    "ArrowUp",
    "ArrowDown",
    "ArrowLeft",
    "ArrowRight",
    "ContextMenu",
    "F1",
    "F2",
    "F3",
    "F4",
    "F5",
    "F6",
    "F7",
    "F8",
    "F9",
    "F10",
    "F11",
    "F12",
];

/// The error for `ayu:prevent` on an element that hears no key, where nothing
/// would read it, or with a word that is no key, which would stop nothing.
fn prevented(attrs: &[crate::ast::Expr]) -> Option<CompileError> {
    let mut keys = None;
    let mut hears = false;
    for a in attrs {
        let x = match &a.kind {
            ExprKind::Ctor(some, inner) if some == "Some" => inner.first()?,
            _ => a,
        };
        let (ExprKind::Ctor(c, xs) | ExprKind::Call(c, xs)) = &x.kind else {
            continue;
        };
        let first = xs.first().map(|x| &x.kind);
        match (c.as_str(), first) {
            ("std/html.Prop" | "std/html.attr_of", Some(ExprKind::Str(n)))
                if n == "ayu:prevent" =>
            {
                keys = xs.get(1);
            }
            ("std/html.on_keydown", _) => hears = true,
            ("std/html.on_key_event", Some(ExprKind::Str(ev))) => hears |= ev == "keydown",
            _ => {}
        }
    }
    let keys = keys?;
    if !hears {
        return Some(CompileError::new(
            keys.span,
            "ayu:prevent names the keys of an onkeydown that the browser does nothing with besides, and this element has no onkeydown"
                .to_string(),
        ));
    }
    let ExprKind::Str(written) = &keys.kind else {
        return None;
    };
    written.split_whitespace().find_map(|word| {
        let mut key = word;
        while let Some(rest) = ["Ctrl+", "Alt+", "Shift+", "Meta+"]
            .iter()
            .find_map(|held| key.strip_prefix(held))
        {
            key = rest;
        }
        (key.chars().count() != 1 && !KEYS.contains(&key)).then(|| {
            CompileError::new(
                keys.span,
                format!(
                    "ayu:prevent has no key '{word}': a key is a character (`k`) or a name ({}), after `Ctrl+`, `Alt+`, `Shift+` or `Meta+` where one is held",
                    KEYS[..15].join(", ")
                ),
            )
        })
    })
}

/// The error for a pressing event on what a keyboard does not reach.
fn needs_mouse(event: &str, tag: &str, at: crate::error::Span) -> CompileError {
    let anywhere = if event.starts_with("key") {
        "; to hear a key wherever the focus is on the page, place `${browser.page_key(\"Escape\", op)}` in it"
    } else {
        ""
    };
    CompileError::new(
        at,
        format!(
            "on{event} on <{tag}> needs a mouse: a keyboard does not reach a <{tag}>, and a screen reader does not say it can be pressed; put the event on a <button> (or an <a href>, an <input>) inside it{anywhere}"
        ),
    )
}

/// The error for the element `tag` with `attrs` (each `Some(...)` of an
/// attribute, or a call that makes one), if it has one.
fn element(tag: &str, attrs: &[crate::ast::Expr], at: crate::error::Span) -> Option<CompileError> {
    if let Some(e) = prevented(attrs) {
        return Some(e);
    }
    let mut has_alt = false;
    // A `srcdoc` worked out, and whether the frame may not act as the page.
    let mut srcdoc = None;
    let mut sandboxed = false;
    for a in attrs {
        // `Some(html.Prop(name, ...))` or `Some(html.On(event, ...))`, at the
        // attribute's name; `html.attr_of(name, v)` for a value in `${...}`;
        // `Some(html.on_keydown(...))` for `onkeydown`.
        let (ctor, inner_args) = match &a.kind {
            ExprKind::Ctor(some, inner) if some == "Some" => match inner.first().map(|i| &i.kind) {
                Some(ExprKind::Ctor(c, xs)) => (c.as_str(), xs),
                Some(ExprKind::Call(c, _)) if c == "std/html.on_keydown" => {
                    if PRESSABLE.contains(&tag) {
                        continue;
                    }
                    return Some(needs_mouse("keydown", tag, a.span));
                }
                Some(ExprKind::Call(c, xs))
                    if c == "std/html.on_key_event"
                        && let Some(ExprKind::Str(event)) = xs.first().map(|x| &x.kind) =>
                {
                    if PRESSABLE.contains(&tag) {
                        continue;
                    }
                    return Some(needs_mouse(event, tag, a.span));
                }
                _ => continue,
            },
            ExprKind::Call(c, xs) => (c.as_str(), xs),
            _ => continue,
        };
        let first = inner_args.first().map(|x| &x.kind);
        match (ctor, first) {
            ("std/html.On", Some(ExprKind::Str(event)))
                if PRESSING.contains(&event.as_str()) && !PRESSABLE.contains(&tag) =>
            {
                return Some(needs_mouse(event, tag, a.span));
            }
            ("std/html.Prop" | "std/html.attr_of", Some(ExprKind::Str(name))) if name == "alt" => {
                has_alt = true;
            }
            ("std/html.Prop" | "std/html.attr_of", Some(ExprKind::Str(name)))
                if name == "srcdoc"
                    && !matches!(inner_args.get(1).map(|v| &v.kind), Some(ExprKind::Str(_))) =>
            {
                srcdoc = Some(a.span);
            }
            ("std/html.Prop", Some(ExprKind::Str(name))) if name == "sandbox" => {
                sandboxed = matches!(inner_args.get(1).map(|v| &v.kind), Some(ExprKind::Str(v))
                    if !v.split_ascii_whitespace().any(|w| w.eq_ignore_ascii_case("allow-same-origin")));
            }
            _ => {}
        }
    }
    if let Some(at) = srcdoc
        && !sandboxed
    {
        return Some(CompileError::new(
            at,
            "srcdoc is a page, whose scripts run as this page's own: write sandbox=\"\" (or sandbox=\"allow-scripts\") on the <iframe>, without allow-same-origin"
                .to_string(),
        ));
    }
    (tag == "img" && !has_alt).then(|| {
        CompileError::new(
            at,
            "<img> needs alt: what the image shows, in words, or alt=\"\" if it only decorates"
                .to_string(),
        )
    })
}
