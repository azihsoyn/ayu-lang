//! `given` parameters and `<ayu:give>` (SPEC §10.4): what a part deep in a
//! page is given without the parts between naming it.
//!
//! A parameter of a `view` marked `given` may be left out of the part's tag.
//! It is then the value of the innermost `<ayu:give name=${...}>` around the
//! tag, or, where the page that holds the tag has none, one that page is
//! given in the same way. [`carry`] finds which pages those are and writes
//! the parameter in them (`ayu_given_lang`), so that `crate::tags` and all
//! that comes after see what the program could have written out.

use crate::ast::{Expr, ExprKind, Item, Param, TypeExpr};
use crate::error::{CompileError, Span};
use crate::tags::{Known, short, tag_of, type_name};
use std::collections::{HashMap, HashSet};

/// `<ayu:give>`, as the tag is written.
pub const TAG: &str = "ayu:give";

/// `<ayu:give a=${x}>...</ayu:give>`, as the parser writes it: the call of the
/// parts between the tags (a list), then each value under its label.
pub const GIVE: &str = "?give";

/// Starts the name of a parameter that a page is given only for a part
/// inside it.
const CARRIED: &str = "ayu_given_";

/// The name of the parameter that carries `name`.
pub fn carried(name: &str) -> String {
    format!("{CARRIED}{name}")
}

/// What a `given` parameter is given by: the name the program wrote.
pub fn name_of(p: &Param) -> &str {
    p.name.strip_prefix(CARRIED).unwrap_or(&p.name)
}

/// Whether `p` is one that [`carry`] wrote.
pub fn is_carried(p: &Param) -> bool {
    p.given && p.name.starts_with(CARRIED)
}

/// What a page needs for a part inside it.
#[derive(Clone)]
struct Need {
    ty: TypeExpr,
    /// The parts from the page's own tag to the one that uses it.
    path: Vec<String>,
    span: Span,
}

/// Writes the parameters that the pages of `items` are given for the parts
/// inside them, in `items` and in `known`. `package` is empty for the
/// program's main package.
pub(crate) fn carry(
    items: &mut [Item],
    known: &mut Known,
    package: &str,
) -> Result<(), CompileError> {
    let any = known.views.values().flatten().any(|p| p.given);
    if !any {
        return Ok(());
    }
    // A package writes its own types without its name.
    for (part, params) in &mut known.views {
        if let Some((path, _)) = part.rsplit_once('.') {
            for p in params.iter_mut().filter(|p| p.given) {
                from_outside(&mut p.ty, path, &known.types);
            }
        }
    }
    let mut pages = Vec::new();
    for (k, item) in items.iter().enumerate() {
        if let Item::Fn(f) = item
            && let Some(o) = f.owner.as_ref().filter(|o| o.has_self)
            && o.method == "view"
            && let Some(of) = type_name(&o.self_ty)
        {
            pages.push((k, of));
        }
    }
    // Each page's needs, found again until none has another: a part may hold
    // one of its own type.
    let mut needs: HashMap<String, Vec<(String, Need)>> = HashMap::new();
    loop {
        let mut more = false;
        for (k, of) in &pages {
            let Item::Fn(f) = &items[*k] else {
                unreachable!("a function")
            };
            let mut found = Vec::new();
            wants(&f.body, known, &needs, &mut Vec::new(), &mut found);
            for (name, need) in found {
                let own = f.params.iter().find(|p| p.given && p.name == name);
                let there = needs.get(of).and_then(|ns| ns.iter().find(|n| n.0 == name));
                let has = own.map(|p| (&p.ty, short(of).to_string()));
                let has = has.or(there.map(|(_, n)| (&n.ty, n.path.join(" > "))));
                if let Some((ty, by)) = has {
                    if !same(ty, &need.ty) {
                        return Err(CompileError::new(
                            need.span,
                            format!(
                                "`{name}` is given as a {} here, for {}, and as a {} for {by}: give one of them another name",
                                shown(&need.ty),
                                need.path.join(" > "),
                                shown(ty),
                            ),
                        ));
                    }
                    continue;
                }
                needs.entry(of.clone()).or_default().push((name, need));
                more = true;
            }
        }
        if !more {
            break;
        }
    }
    if needs.is_empty() {
        return Ok(());
    }
    for item in items.iter() {
        if let Item::Fn(f) = item {
            drawn_alone(&f.body, &needs)?;
        }
    }
    for (k, of) in &pages {
        let Some(ns) = needs.get(of) else {
            continue;
        };
        let Item::Fn(f) = &mut items[*k] else {
            unreachable!("a function")
        };
        for (name, need) in ns {
            let path = need.path.join(" > ");
            // Who uses a package's part reads what it needs in its `view`.
            let public = f.owner.as_ref().is_some_and(|o| o.public);
            if !package.is_empty() && public {
                return Err(CompileError::new(
                    need.span,
                    format!(
                        "{path} needs `{name}`: another package may show {of}, so its `view` says so: `given {name}: {}`",
                        shown(&need.ty)
                    ),
                ));
            }
            // (The type's own parameters are nobody's outside it.)
            if f.generics.iter().any(|g| mentions(&need.ty, g)) {
                return Err(CompileError::new(
                    need.span,
                    format!(
                        "{path} needs `{name}`, whose type is a type parameter's of {of}: write `{name}=${{...}}`"
                    ),
                ));
            }
            let p = Param {
                name: carried(name),
                ty: need.ty.clone(),
                // (The tag that needs it: an editor follows them, `src/lsp.rs`.)
                span: need.span,
                labelled: false,
                given: true,
            };
            f.params.push(p.clone());
            known.views.entry(of.clone()).or_default().push(p);
            let path = std::iter::once(of.clone()).chain(need.path.iter().cloned());
            known
                .paths
                .insert((of.clone(), name.clone()), path.collect());
        }
    }
    Ok(())
}

/// The values that the tags in `e` are to be given and no `<ayu:give>` in `e`
/// around them gives; `gives` holds the names of those around `e`.
fn wants(
    e: &Expr,
    known: &Known,
    needs: &HashMap<String, Vec<(String, Need)>>,
    gives: &mut Vec<String>,
    out: &mut Vec<(String, Need)>,
) {
    if let ExprKind::Call(n, args) = &e.kind
        && n == GIVE
    {
        let had = gives.len();
        for a in &args[1..] {
            if let ExprKind::Labelled(name, x) = &a.kind {
                wants(x, known, needs, gives, out);
                gives.push(name.clone());
            }
        }
        // (A value given is outside the tag, and takes none of the others.)
        wants(&args[0], known, needs, gives, out);
        gives.truncate(had);
        return;
    }
    if let (Some(ty), ExprKind::Call(_, args)) = (tag_of(e), &e.kind) {
        let written = |name: &str| {
            args.iter()
                .any(|a| matches!(&a.kind, ExprKind::Labelled(n, _) if n == name))
        };
        let part = short(ty).to_string();
        let mut add = |name: &str, ty: &TypeExpr, path: &[String]| {
            if !written(name) && !gives.iter().any(|g| g == name) {
                let path = std::iter::once(part.clone()).chain(path.iter().cloned());
                let need = Need {
                    ty: ty.clone(),
                    path: path.collect(),
                    span: e.span,
                };
                out.push((name.to_string(), need));
            }
        };
        for p in known
            .views
            .get(ty)
            .into_iter()
            .flatten()
            .filter(|p| p.given)
        {
            add(&p.name, &p.ty, &[]);
        }
        for (name, n) in needs.get(ty).into_iter().flatten() {
            add(name, &n.ty, &n.path);
        }
    }
    for c in crate::updates::children(e) {
        wants(c, known, needs, gives, out);
    }
}

/// An error where a page that needs something is drawn with no tag, as the
/// app's is (`browser.page_app(.., App.view, ..)`): nothing can give it.
fn drawn_alone(e: &Expr, needs: &HashMap<String, Vec<(String, Need)>>) -> Result<(), CompileError> {
    if let ExprKind::Field(of, m) = &e.kind
        && m == "view"
        && let ExprKind::Ctor(ty, args) = &of.kind
        && args.is_empty()
        && let Some((name, need)) = needs.get(ty).and_then(|ns| ns.first())
    {
        let tag = &need.path[0];
        return Err(CompileError::new(
            need.span,
            format!(
                "nothing gives `{name}`, which {} > {} needs: write `<{TAG} {name}=${{...}}>` around <{tag}>",
                short(ty),
                need.path.join(" > ")
            ),
        ));
    }
    crate::updates::children(e)
        .into_iter()
        .try_for_each(|c| drawn_alone(c, needs))
}

/// `t` of the package `path` as the others name it.
fn from_outside(t: &mut TypeExpr, path: &str, types: &HashSet<String>) {
    match t {
        TypeExpr::Named(n, args, _) => {
            let mut whole = [".", ":"].map(|sep| format!("{path}{sep}{n}")).into_iter();
            if let Some(whole) = whole.find(|n| types.contains(n)) {
                *n = whole;
            }
            args.iter_mut().for_each(|a| from_outside(a, path, types));
        }
        TypeExpr::Unit(_) => {}
        TypeExpr::Fn { params, ret, .. } => {
            let all = params.iter_mut().chain(ret.as_deref_mut());
            all.for_each(|t| from_outside(t, path, types));
        }
    }
}

/// Whether two types are written the same.
fn same(a: &TypeExpr, b: &TypeExpr) -> bool {
    let all = |xs: &[TypeExpr], ys: &[TypeExpr]| {
        xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| same(x, y))
    };
    match (a, b) {
        (TypeExpr::Named(m, xs, _), TypeExpr::Named(n, ys, _)) => m == n && all(xs, ys),
        (TypeExpr::Unit(_), TypeExpr::Unit(_)) => true,
        (
            TypeExpr::Fn {
                params: xs,
                ret: r,
                effects: e,
                ..
            },
            TypeExpr::Fn {
                params: ys,
                ret: s,
                effects: f,
                ..
            },
        ) => {
            let gives = match (r, s) {
                (Some(r), Some(s)) => same(r, s),
                (None, None) => true,
                _ => false,
            };
            gives && all(xs, ys) && e.iter().map(|x| &x.0).eq(f.iter().map(|x| &x.0))
        }
        _ => false,
    }
}

fn mentions(t: &TypeExpr, name: &str) -> bool {
    match t {
        TypeExpr::Named(n, args, _) => n == name || args.iter().any(|a| mentions(a, name)),
        TypeExpr::Unit(_) => false,
        TypeExpr::Fn { params, ret, .. } => {
            params.iter().any(|p| mentions(p, name))
                || ret.as_ref().is_some_and(|r| mentions(r, name))
        }
    }
}

/// A type as an error says it.
pub fn shown(t: &TypeExpr) -> String {
    let all = |xs: &[TypeExpr]| xs.iter().map(shown).collect::<Vec<_>>().join(", ");
    match t {
        TypeExpr::Named(n, args, _) => {
            let n = n.rsplit('/').next().unwrap_or(n);
            if args.is_empty() {
                n.to_string()
            } else {
                format!("{n}[{}]", all(args))
            }
        }
        TypeExpr::Unit(_) => "()".into(),
        TypeExpr::Fn {
            params,
            ret,
            effects,
            ..
        } => {
            let gives = ret.as_ref().map(|r| format!(" -> {}", shown(r)));
            let with: Vec<&str> = effects.iter().map(|e| e.0.as_str()).collect();
            let with = if with.is_empty() {
                String::new()
            } else {
                format!(" with {}", with.join(", "))
            };
            format!("fn({}){}{with}", all(params), gives.unwrap_or_default())
        }
    }
}
