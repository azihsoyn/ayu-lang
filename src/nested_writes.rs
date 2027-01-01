//! `g.set(i, g.at(i).set(j, v))`, which `g[i][j] = v` is: the element is
//! taken out of the array while its new value is worked out.
//!
//! `g.at(i)` gives the row a reference more, as the array still has it, so
//! `set` would copy the row though nothing else in the program holds it.
//! Before references are counted, such a `set` becomes
//!
//! ```text
//! { a = g; row = a.?take(i); a.set(i, row.set(j, v)) }
//! ```
//!
//! `?take` leaves the element's place empty where `a` is the array's only
//! reference, and `set` puts the new value there; otherwise it reads the
//! element as `at` does ([`ArrayOp::TakeAt`]). Nothing can see the empty place:
//! `a` is named nowhere else, and a second reader of `g`, as `h` in
//! `g[i][j] = g[h][j]`, is a second reference to the array.
//!
//! Only where the element is the first thing that the new value works out,
//! so that a check of `i` fails when it did.
use crate::ast::BinOp;
use crate::codegen::managed;
use crate::typeck::{ArrayOp, TExpr, TExprKind, for_each_child, for_each_child_ref};
use crate::types::{Ty, Types};

/// Rewrites the nested writes in `e`; `local` makes a variable of a type.
pub fn take_out(e: &mut TExpr, types: &Types, local: &mut dyn FnMut(Ty) -> u32) {
    if let TExprKind::ArrayOp(ArrayOp::Set(_), xs, _) = &e.kind
        && let [array, index, value] = xs.as_slice()
        && place(array)
        && managed(types, value.ty)
        && let Some(read) = first(value)
        && is_read(read, array, index)
        && !assigned(value, array)
        && !assigned(value, index)
    {
        let TExprKind::ArrayOp(ArrayOp::Get(site), _, tmps) = &read.kind else {
            unreachable!("a read")
        };
        let (site, tmps, elem) = (*site, tmps.clone(), read.ty);
        let (span, ty) = (e.span, e.ty);
        let node = |kind, ty| TExpr { kind, ty, span };
        let TExprKind::ArrayOp(op, mut xs, set_tmps) =
            std::mem::replace(&mut e.kind, TExprKind::Unit)
        else {
            unreachable!("a set")
        };
        let mut value = xs.pop().expect("the value");
        let index = xs.pop().expect("the index");
        let array = xs.pop().expect("the array");
        let mut stmts = Vec::new();
        let mut keep = |x: TExpr| {
            let (l, ty) = (local(x.ty), x.ty);
            stmts.push(node(TExprKind::SetLocal(l, Box::new(x)), Types::UNIT));
            node(TExprKind::Local(l), ty)
        };
        let kept = keep(array.clone());
        let at = match index.kind {
            TExprKind::Local(_) | TExprKind::Int(_) => index.clone(),
            _ => keep(index.clone()),
        };
        let took = keep(node(
            TExprKind::ArrayOp(ArrayOp::TakeAt(site), vec![kept.clone(), at.clone()], tmps),
            elem,
        ));
        put(&mut value, &array, &index, &took);
        if let TExprKind::Local(t) = took.kind {
            let mut others = Vec::new();
            walk(&value, &mut |c| match &c.kind {
                TExprKind::SetLocal(x, v) if matches!(v.kind, TExprKind::Local(y) if y == t) => {
                    others.push(*x);
                }
                _ => {}
            });
            for x in others {
                if sets_of(&value, x) == 1 {
                    rename(&mut value, x, t);
                }
            }
        }
        let set = node(TExprKind::ArrayOp(op, vec![kept, at, value], set_tmps), ty);
        e.kind = TExprKind::Block(stmts, Some(Box::new(set)));
    }
    for_each_child(e, &mut |c| take_out(c, types, local));
}

/// A variable, or a field of one.
fn place(e: &TExpr) -> bool {
    match &e.kind {
        TExprKind::Local(_) => true,
        TExprKind::Load { obj, .. } => place(obj),
        _ => false,
    }
}

/// Whether working `e` out does nothing else, and cannot fail.
fn plain(e: &TExpr) -> bool {
    place(e)
        || matches!(
            e.kind,
            TExprKind::Int(_)
                | TExprKind::Float(_)
                | TExprKind::Char(_)
                | TExprKind::Bool(_)
                | TExprKind::Str(_)
                | TExprKind::Unit
        )
}

/// The read of an element that `e` works out before anything else.
fn first(e: &TExpr) -> Option<&TExpr> {
    match &e.kind {
        TExprKind::ArrayOp(ArrayOp::Get(_), xs, _) if place(&xs[0]) => Some(e),
        // What comes after these runs only sometimes.
        TExprKind::Binary(BinOp::And | BinOp::Or, x, _)
        | TExprKind::If(x, ..)
        | TExprKind::Match { scrut: x, .. } => first(x),
        TExprKind::ArrayOp(..)
        | TExprKind::StrOp(..)
        | TExprKind::Num(..)
        | TExprKind::Call(..)
        | TExprKind::Alloc { .. }
        | TExprKind::Block(..)
        | TExprKind::SetLocal(..)
        | TExprKind::Binary(..)
        | TExprKind::Unary(..)
        | TExprKind::Load { .. } => {
            let mut next = None;
            for_each_child_ref(e, &mut |c| {
                if next.is_none() && !plain(c) {
                    next = Some(c);
                }
            });
            first(next?)
        }
        _ => None,
    }
}

/// Whether `e` reads the element of `array` at `index`.
fn is_read(e: &TExpr, array: &TExpr, index: &TExpr) -> bool {
    matches!(&e.kind, TExprKind::ArrayOp(ArrayOp::Get(_), xs, _)
        if same(&xs[0], array) && same(&xs[1], index))
}

/// Whether the two are written the same, of variables, fields, numbers and
/// their arithmetic.
fn same(a: &TExpr, b: &TExpr) -> bool {
    match (&a.kind, &b.kind) {
        (TExprKind::Local(x), TExprKind::Local(y)) => x == y,
        (TExprKind::Int(x), TExprKind::Int(y)) => x == y,
        (
            TExprKind::Load { obj, offset, .. },
            TExprKind::Load {
                obj: of,
                offset: at,
                ..
            },
        ) => offset == at && same(obj, of),
        (TExprKind::Binary(p, l, r), TExprKind::Binary(q, m, s)) => {
            p == q && same(l, m) && same(r, s)
        }
        _ => false,
    }
}

/// Whether `e` gives a variable that `names` reads another value.
fn assigned(e: &TExpr, names: &TExpr) -> bool {
    let mut found = false;
    walk(names, &mut |n| {
        if let TExprKind::Local(x) = n.kind {
            walk(e, &mut |c| {
                found |= matches!(c.kind, TExprKind::SetLocal(y, _) if y == x);
            });
        }
    });
    found
}

fn walk(e: &TExpr, f: &mut dyn FnMut(&TExpr)) {
    f(e);
    for_each_child_ref(e, &mut |c| walk(c, f));
}

/// Puts `took` where `e` reads the element of `array` at `index`.
fn put(e: &mut TExpr, array: &TExpr, index: &TExpr, took: &TExpr) {
    if is_read(e, array, index) {
        *e = took.clone();
        return;
    }
    for_each_child(e, &mut |c| put(c, array, index, took));
}

/// How often `e` gives the variable `x` a value.
fn sets_of(e: &TExpr, x: u32) -> usize {
    let mut n = 0;
    walk(e, &mut |c| {
        n += usize::from(matches!(c.kind, TExprKind::SetLocal(y, _) if y == x));
    });
    n
}

/// Reads `t` where `e` reads `x`, which `e` gives the value of `t` and no
/// other: a second name would be a second reference (`p.x = v` keeps what a
/// place holds in a variable of its own, `src/typeck.rs`).
fn rename(e: &mut TExpr, x: u32, t: u32) {
    if let TExprKind::Block(stmts, _) = &mut e.kind {
        stmts.retain(|c| !matches!(c.kind, TExprKind::SetLocal(y, _) if y == x));
    }
    match &mut e.kind {
        TExprKind::Local(y) if *y == x => *y = t,
        _ => for_each_child(e, &mut |c| rename(c, x, t)),
    }
}
