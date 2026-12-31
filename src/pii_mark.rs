//! `data-pii` (SPEC §10.4, "Personal data"): the attribute the compiler puts
//! on each element of markup that shows a `PII` or takes one typed, so that
//! what records the page (a session replay tool) can be told once, with the
//! selector `[data-pii]`, what to leave out.
//!
//! Only the type checker knows which `${...}` is a `PII`, and the attribute
//! is part of the program it checks. So a checked program says which elements
//! need it ([`elements`]), they get it as if it were written there ([`mark`]),
//! and the program is checked again. A program that shows no `PII` is checked
//! once, and is what it was.

use std::collections::HashSet;

use crate::ast::{Expr, ExprKind, Item, Program};
use crate::error::Span;
use crate::lang_version::Versions;
use crate::typeck::{self, AdtKind, Callee, TExpr, TExprKind, TProgram, for_each_child_ref};
use crate::types::{Ty, TyKind};

/// The attribute's name.
pub const ATTR: &str = "data-pii";

/// What the parser reads a `${...}` that may hold a `PII` into. The last type
/// argument of each is the type of what it holds.
const HOLES: &[&str] = &["nodes", "value_of", "on_typed"];

/// Where the elements of `program` are that hold a `PII` themselves, not in
/// an element inside them. A generic function's element is one of them if it
/// is for any of the types the program calls the function with.
pub fn elements(program: &TProgram) -> HashSet<Span> {
    // For each function of std/html's: whether it is `element`, and whether
    // it is a hole that holds a `PII`.
    let kinds: Vec<(bool, bool)> = program
        .funcs
        .iter()
        .map(|f| match f.name.strip_prefix("std/html.") {
            Some(n) => (
                n == "element" || n.starts_with("element["),
                (n.ends_with(", PII[String]]")
                    && HOLES.iter().any(|h| {
                        n.strip_prefix(h)
                            .is_some_and(|targs| targs.starts_with('['))
                    }))
                    // A form read as a type that holds a `PII`: which input
                    // takes it is the page's to say, so the form is marked.
                    || (n.starts_with("on_form[")
                        && f.params
                            .iter()
                            .any(|t| takes_personal(program, *t, &mut HashSet::new()))),
            ),
            None => (false, false),
        })
        .collect();
    let mut found = HashSet::new();
    if kinds.iter().any(|(_, personal)| *personal) {
        for f in &program.funcs {
            walk(program, &kinds, &f.body, None, &mut found);
        }
    }
    found
}

/// Whether a value of type `ty`, or what a function of that type takes,
/// holds a `PII`.
fn takes_personal(program: &TProgram, ty: Ty, seen: &mut HashSet<Ty>) -> bool {
    if !seen.insert(ty) {
        return false;
    }
    match program.types.kind(ty) {
        TyKind::Fn(params, _, _) => params.iter().any(|t| takes_personal(program, *t, seen)),
        TyKind::Adt(a, args) => {
            let def = &program.adts[*a];
            def.name == "PII"
                || args.iter().any(|t| takes_personal(program, *t, seen))
                || match &def.kind {
                    AdtKind::Struct { fields } => fields
                        .iter()
                        .any(|(_, t)| takes_personal(program, *t, seen)),
                    AdtKind::Enum { variants } => variants
                        .iter()
                        .flat_map(|v| &v.fields)
                        .any(|t| takes_personal(program, *t, seen)),
                    _ => false,
                }
        }
        _ => false,
    }
}

/// Walks `e`, which is in the element at `inside`, up to the elements in it.
fn walk(
    program: &TProgram,
    kinds: &[(bool, bool)],
    e: &TExpr,
    inside: Option<Span>,
    found: &mut HashSet<Span>,
) {
    let mut inside = inside;
    match &e.kind {
        TExprKind::Call(Callee::Func(i), _) => match (kinds[*i], inside) {
            ((true, _), _) => inside = Some(e.span),
            ((_, true), Some(at)) => {
                found.insert(at);
            }
            _ => {}
        },
        // The body of a `$for` is a closure, whose holes are in the element
        // around the `$for`. On its own, it is in none.
        TExprKind::MakeClosure { func, .. } if inside.is_some() => {
            walk(program, kinds, &program.funcs[*func].body, inside, found);
        }
        _ => {}
    }
    for_each_child_ref(e, &mut |c| walk(program, kinds, c, inside, found));
}

/// Gives the elements at `at` the attribute, where they do not have it.
/// Whether any was without it.
pub fn mark(items: &mut [Item], at: &HashSet<Span>) -> bool {
    let mut changed = false;
    if at.is_empty() {
        return changed;
    }
    let mut mark_in = |f: &mut crate::ast::FnDecl| {
        f.body.walk_mut(&mut |e| {
            if at.contains(&e.span)
                && let ExprKind::Call(name, args) = &mut e.kind
                && name == "std/html.element"
                && let Some(Expr {
                    kind: ExprKind::List(attrs),
                    ..
                }) = args.get_mut(1)
                && !attrs.iter().any(has_name)
            {
                attrs.push(attribute(e.span));
                changed = true;
            }
        });
    };
    for item in items {
        match item {
            Item::Fn(f) => mark_in(f),
            // A method's default body.
            Item::Trait(t) => t.methods.iter_mut().for_each(&mut mark_in),
            _ => {}
        }
    }
    changed
}

/// Whether `attr`, of an element, is the attribute already.
fn has_name(attr: &Expr) -> bool {
    let args = match &attr.kind {
        ExprKind::Ctor(_, inner) => match inner.first().map(|x| &x.kind) {
            Some(ExprKind::Ctor(c, args)) if c == "std/html.Prop" => args,
            _ => return false,
        },
        ExprKind::Call(_, args) => args,
        _ => return false,
    };
    matches!(args.first().map(|x| &x.kind), Some(ExprKind::Str(n)) if n == ATTR)
}

/// What the parser reads `data-pii` into.
fn attribute(span: Span) -> Expr {
    let at = |kind| Expr { kind, span };
    let text = |s: &str| at(ExprKind::Str(s.to_string()));
    let prop = ExprKind::Ctor("std/html.Prop".to_string(), vec![text(ATTR), text("")]);
    at(ExprKind::Ctor("Some".to_string(), vec![at(prop)]))
}

/// Marks the elements of `main`, the items of a page's main package, before
/// its updates are derived from them: those of `imported` are marked when the
/// program is checked. A program with an error is left for that check to
/// report.
pub fn mark_page(main: &mut [Item], imported: &[Item], versions: &Versions) {
    let mut program = Program {
        experimental: Vec::new(),
        imports: Vec::new(),
        items: imported.iter().chain(main.iter()).cloned().collect(),
        hides: Vec::new(),
        texts: None,
    };
    program
        .items
        .retain(|i| !matches!(i, Item::Fn(f) if f.test.is_some()));
    let checked = crate::derived::resolve(&mut program.items)
        .and_then(|()| crate::prepare(&mut program))
        .and_then(|()| typeck::check_versioned(&program, &[], versions.clone()));
    if let Ok(typed) = checked {
        mark(main, &elements(&typed));
    }
}
