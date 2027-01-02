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
//!
//! What the new value reads besides the element may be of the same array:
//! `g[i][j] = g[h][j]` would then hold the array twice while the element is
//! taken out, and copy it, all of it, at every such write. So what goes into
//! the element is worked out before (see [`before`]):
//!
//! ```text
//! { v = g.at(h).at(j); a = g; row = a.?take(i); a.set(i, row.set(j, v)) }
//! ```
use crate::ast::BinOp;
use crate::codegen::managed;
use crate::typeck::{ARRAY, ArrayOp, TExpr, TExprKind, for_each_child, for_each_child_ref};
use crate::types::{Ty, TyKind, Types};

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
        let read_tmps = tmps.clone();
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
        if !assigned(&index, &array) {
            let read = node(
                TExprKind::ArrayOp(
                    ArrayOp::Get(site),
                    vec![array.clone(), at.clone()],
                    read_tmps,
                ),
                elem,
            );
            let first = before(&mut value, &array, &read, &took, types, local);
            // After the index, before the array.
            let index = stmts.len() - 2;
            stmts[..=index].rotate_left(1);
            stmts.splice(index..index, first);
        }
        let set = node(TExprKind::ArrayOp(op, vec![kept, at, value], set_tmps), ty);
        e.kind = TExprKind::Block(stmts, Some(Box::new(set)));
    }
    for_each_child(e, &mut |c| take_out(c, types, local));
}

/// The statements that work out what goes into the element `took` before it
/// is taken, each into a variable, which `value` reads instead. `read` is the
/// element where it is in the array.
///
/// None where there is no need: `value` reads nothing else of the variable
/// that holds `array`, and is not a struct whose new fields hold no
/// references (those are written in the array, `Ctx::write_fields` in
/// `src/codegen.rs`).
///
/// What fails first still does: where the first of them may fail before it
/// has read the element, or an element within it is written, those are read
/// before.
fn before(
    value: &mut TExpr,
    array: &TExpr,
    read: &TExpr,
    took: &TExpr,
    types: &Types,
    local: &mut dyn FnMut(Ty) -> u32,
) -> Vec<TExpr> {
    let TExprKind::Local(t) = took.kind else {
        unreachable!("a variable")
    };
    let (mut parts, mut paths) = (Vec::new(), Vec::new());
    operands(value, t, &mut parts, &mut paths);
    let holder = root(array);
    let shares = parts.iter().any(|x| names(x, holder));
    let fields = matches!(&body(value).kind, TExprKind::Alloc { tag: None, .. })
        && parts.iter().all(|x| !managed(types, x.ty));
    if !(shares || fields)
        || parts
            .iter()
            .any(|x| matches!(x.ty, Types::NEVER | Types::UNIT))
    {
        return Vec::new();
    }
    let changes = parts.iter().any(|x| {
        let mut found = false;
        walk(x, &mut |c| {
            found |= matches!(c.kind, TExprKind::SetLocal(..))
        });
        found
    });
    let (mut out, mut looks) = (Vec::new(), false);
    let mut parts = Vec::new();
    operands_mut(value, t, &mut parts);
    for x in parts {
        if literal(x) || !changes && matches!(x.kind, TExprKind::Local(_)) {
            continue;
        }
        let (ty, span) = (x.ty, x.span);
        let node = |kind, ty| TExpr { kind, ty, span };
        put_back(x, t, read);
        if out.is_empty() {
            looks = !calm(x) && first(x).is_none_or(|y| !same_read(y, read));
        }
        let l = local(ty);
        let worked = std::mem::replace(x, node(TExprKind::Local(l), ty));
        out.push(node(TExprKind::SetLocal(l, Box::new(worked)), Types::UNIT));
    }
    if out.is_empty() {
        return out;
    }
    let mut seen: Vec<TExpr> = paths
        .into_iter()
        .map(|mut p| {
            put_back(&mut p, t, read);
            p
        })
        .collect();
    if seen.is_empty() && looks {
        // (Of an array its length, which takes no reference.)
        let array = matches!(types.kind(read.ty), TyKind::Adt(a, _) if *a == ARRAY);
        seen.push(if array {
            TExpr {
                kind: TExprKind::ArrayOp(ArrayOp::Len, vec![read.clone()], Vec::new()),
                ty: Types::INT,
                span: read.span,
            }
        } else {
            read.clone()
        });
    }
    seen.extend(out);
    seen
}

/// What a new value made of the element `t` is made of besides: the new
/// fields, the indexes and the new elements, in the order they are worked
/// out. `paths` are the elements within `t` that are written.
fn operands<'a>(e: &'a TExpr, t: u32, out: &mut Vec<&'a TExpr>, paths: &mut Vec<TExpr>) {
    match &e.kind {
        TExprKind::Block(stmts, Some(x)) if stmts.is_empty() => operands(x, t, out, paths),
        TExprKind::Alloc { fields, .. } => {
            fields.iter().for_each(|f| operands(f, t, out, paths));
        }
        TExprKind::ArrayOp(ArrayOp::Set(_) | ArrayOp::Push(_), xs, _) => {
            xs.iter().for_each(|x| operands(x, t, out, paths));
        }
        _ if within(e, t) => {
            let mut reads = false;
            walk(e, &mut |c| {
                reads |= matches!(c.kind, TExprKind::ArrayOp(..));
            });
            if reads {
                paths.push(e.clone());
            }
        }
        _ => out.push(e),
    }
}

/// [`operands`], to change them.
fn operands_mut<'a>(e: &'a mut TExpr, t: u32, out: &mut Vec<&'a mut TExpr>) {
    if within(e, t) {
        return;
    }
    let made = match &e.kind {
        TExprKind::Block(stmts, Some(_)) => stmts.is_empty(),
        TExprKind::Alloc { .. } | TExprKind::ArrayOp(ArrayOp::Set(_) | ArrayOp::Push(_), ..) => {
            true
        }
        _ => false,
    };
    if !made {
        out.push(e);
        return;
    }
    match &mut e.kind {
        TExprKind::Block(_, Some(x)) => operands_mut(x, t, out),
        TExprKind::Alloc { fields: xs, .. } | TExprKind::ArrayOp(_, xs, _) => {
            xs.iter_mut().for_each(|x| operands_mut(x, t, out));
        }
        _ => unreachable!("matched above"),
    }
}

/// Whether `e` is the variable `t`, or a field or an element within it, at
/// an index that is a variable or a number.
fn within(e: &TExpr, t: u32) -> bool {
    match &e.kind {
        TExprKind::Local(x) => *x == t,
        TExprKind::Load { obj, .. } => within(obj, t),
        TExprKind::ArrayOp(ArrayOp::Get(_), xs, _) => {
            within(&xs[0], t) && matches!(xs[1].kind, TExprKind::Local(_) | TExprKind::Int(_))
        }
        _ => false,
    }
}

/// `e` without the blocks round it that hold nothing else.
fn body(e: &TExpr) -> &TExpr {
    match &e.kind {
        TExprKind::Block(stmts, Some(x)) if stmts.is_empty() => body(x),
        _ => e,
    }
}

/// The variable of a [`place`].
fn root(e: &TExpr) -> u32 {
    match &e.kind {
        TExprKind::Local(x) => *x,
        TExprKind::Load { obj, .. } => root(obj),
        _ => unreachable!("a place"),
    }
}

fn names(e: &TExpr, x: u32) -> bool {
    let mut found = false;
    walk(e, &mut |c| {
        found |= matches!(c.kind, TExprKind::Local(y) | TExprKind::SetLocal(y, _) if y == x);
    });
    found
}

fn literal(e: &TExpr) -> bool {
    plain(e) && !place(e)
}

/// Whether working `e` out does nothing else and cannot fail, as with
/// [`plain`], for arithmetic of `Float`s too.
fn calm(e: &TExpr) -> bool {
    match &e.kind {
        TExprKind::Binary(_, l, r) => l.ty == Types::FLOAT && calm(l) && calm(r),
        TExprKind::Unary(_, x) => x.ty == Types::FLOAT && calm(x),
        _ => plain(e),
    }
}

fn same_read(e: &TExpr, read: &TExpr) -> bool {
    let TExprKind::ArrayOp(_, xs, _) = &read.kind else {
        unreachable!("a read")
    };
    is_read(e, &xs[0], &xs[1])
}

/// Reads the element in the array again where `e` reads the variable `t`.
fn put_back(e: &mut TExpr, t: u32, read: &TExpr) {
    if matches!(e.kind, TExprKind::Local(x) if x == t) {
        *e = read.clone();
        return;
    }
    for_each_child(e, &mut |c| put_back(c, t, read));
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
