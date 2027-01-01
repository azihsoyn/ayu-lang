//! A small struct kept as its fields.
//!
//! Three steps on the typed tree, before [`crate::perceus`] decides who owns
//! what:
//!
//! 1. A call of a small function that takes or makes a small struct is
//!    expanded in place (`e.next()` becomes `Node { doc: e.doc, at: ... }`).
//! 2. A parameter of a small struct type that the function only reads the
//!    fields of is passed as its fields.
//! 3. A variable of a small struct type that is only given struct literals
//!    and only read by field is kept as one variable a field.
//!
//! Then such a struct is never in memory, and its fields are counted as
//! any other variable is.

use crate::typeck::{
    AdtDef, AdtKind, ArrayOp, Callee, SLOT, TExpr, TExprKind, TFunc, TPat, TProgram, for_each_child,
};
use crate::types::{Ty, TyKind, Types};
use std::collections::HashMap;

/// The most fields a struct kept as its fields has.
const MAX_FIELDS: usize = 2;
/// The most nodes the body of a function expanded in place has.
const MAX_BODY: u32 = 32;

pub fn split(prog: &mut TProgram) {
    expand(prog);
    let split = split_params(prog);
    pass_fields(prog, &split);
    for fi in 0..prog.funcs.len() {
        split_locals(prog, fi);
    }
}

/// The field types of `ty`, a struct of one to [`MAX_FIELDS`] fields.
fn fields_of(types: &Types, adts: &[AdtDef], ty: Ty) -> Option<Vec<Ty>> {
    let TyKind::Adt(a, args) = types.kind(ty) else {
        return None;
    };
    if crate::codegen::secret_adt(adts, *a) {
        return None;
    }
    let AdtKind::Struct { fields } = &adts[*a].kind else {
        return None;
    };
    if fields.is_empty() || fields.len() > MAX_FIELDS {
        return None;
    }
    fields
        .iter()
        .map(|(_, t)| types.find_subst(*t, args))
        .collect()
}

fn field_names(types: &Types, adts: &[AdtDef], ty: Ty) -> Vec<String> {
    match types.kind(ty) {
        TyKind::Adt(a, _) => match &adts[*a].kind {
            AdtKind::Struct { fields } => fields.iter().map(|(n, _)| n.clone()).collect(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// Calls `f` on each local `e` itself names (not those of what is inside
/// it). `false` for a kind of expression this step does not know the
/// locals of.
fn own_locals(e: &mut TExpr, f: &mut dyn FnMut(&mut u32)) -> bool {
    fn pat(p: &mut TPat, f: &mut dyn FnMut(&mut u32)) {
        match p {
            TPat::Bind(l) => f(l),
            TPat::Ctor { fields, .. } => {
                for (p, _) in fields {
                    pat(p, f);
                }
            }
            _ => {}
        }
    }
    match &mut e.kind {
        TExprKind::Int(_)
        | TExprKind::Float(_)
        | TExprKind::Char(_)
        | TExprKind::Bool(_)
        | TExprKind::Unit
        | TExprKind::Str(_)
        | TExprKind::Num(..)
        | TExprKind::Call(..)
        | TExprKind::Unary(..)
        | TExprKind::Binary(..)
        | TExprKind::Load { .. }
        | TExprKind::Block(..)
        | TExprKind::StrOp(..)
        | TExprKind::If(..)
        | TExprKind::While(..)
        | TExprKind::Return(_)
        | TExprKind::Break
        | TExprKind::Continue
        | TExprKind::ToStr(_)
        | TExprKind::StrLen(_) => true,
        TExprKind::Local(l) | TExprKind::SetLocal(l, _) => {
            f(l);
            true
        }
        TExprKind::Alloc { tmp, .. } => {
            f(tmp);
            true
        }
        TExprKind::ArrayOp(_, _, tmps) => {
            tmps.iter_mut().for_each(f);
            true
        }
        TExprKind::Match {
            local, arms, reuse, ..
        } => {
            f(local);
            for a in arms.iter_mut() {
                pat(&mut a.pat, f);
            }
            reuse.is_none()
                && arms
                    .iter()
                    .all(|a| a.restore.is_none() && a.put_back.is_none())
        }
        _ => false,
    }
}

fn each(e: &TExpr, f: &mut dyn FnMut(&TExpr)) {
    crate::typeck::for_each_child_ref(e, &mut |c| each(c, f));
    f(e);
}

fn walk(e: &mut TExpr, f: &mut dyn FnMut(&mut TExpr)) {
    for_each_child(e, &mut |c| walk(c, f));
    f(e);
}

fn parts(f: &mut TFunc) -> Vec<&mut TExpr> {
    let mut out = vec![&mut f.body];
    out.extend(f.requires.iter_mut().map(|(_, e)| e));
    out.extend(f.ensures.iter_mut().map(|(_, e)| e));
    out.extend(f.same.iter_mut().map(|(_, e)| e));
    out.extend(f.trusted.iter_mut());
    out
}

fn new_local(f: &mut TFunc, ty: Ty, span: crate::error::Span) -> u32 {
    f.locals.push(ty);
    if f.local_names.len() == f.params.len() + f.locals.len() - 1 {
        f.local_names.push((None, span, false));
    }
    (f.params.len() + f.locals.len() - 1) as u32
}

/// Whether nothing calls `f` but the program's own direct calls.
fn plain(f: &TFunc) -> bool {
    !f.export
        && !f.closure
        && f.test.is_none()
        && f.case_of.is_none()
        && !f.bench
        && !f.constant
        && !f.ready
        && f.import.is_none()
}

// 1. Small functions expanded in place.

fn expandable(types: &Types, adts: &[AdtDef], f: &TFunc, me: usize) -> bool {
    fn simple(e: &TExpr, me: usize, size: &mut u32) -> bool {
        *size += 1;
        let ok = match &e.kind {
            TExprKind::Int(_)
            | TExprKind::Float(_)
            | TExprKind::Char(_)
            | TExprKind::Bool(_)
            | TExprKind::Unit
            | TExprKind::Local(_)
            | TExprKind::Load { .. }
            | TExprKind::Unary(..)
            | TExprKind::Binary(..)
            | TExprKind::Num(..)
            | TExprKind::StrLen(_)
            | TExprKind::If(_, _, Some(_)) => true,
            TExprKind::Alloc { tag, .. } => tag.is_none(),
            TExprKind::ArrayOp(op, ..) => matches!(op, ArrayOp::Len | ArrayOp::Get(_)),
            TExprKind::Call(c, _) => !matches!(c, Callee::Func(g) if *g == me),
            TExprKind::Block(stmts, Some(_)) => stmts.is_empty(),
            _ => false,
        };
        let mut all = ok;
        if ok {
            crate::typeck::for_each_child_ref(e, &mut |c| all &= simple(c, me, size));
        }
        all
    }
    let small = |t: Ty| fields_of(types, adts, t).is_some();
    let mut size = 0;
    plain(f)
        && f.effects.is_empty()
        && f.requires.is_empty()
        && f.ensures.is_empty()
        && f.same.is_empty()
        && f.trusted.is_empty()
        && f.result_local.is_none()
        && f.log_level.is_none()
        && (small(f.ret) || f.params.iter().any(|p| small(*p)))
        && simple(&f.body, me, &mut size)
        && size <= MAX_BODY
}

fn expand(prog: &mut TProgram) {
    let bodies: HashMap<usize, TFunc> = prog
        .funcs
        .iter()
        .enumerate()
        .filter(|(i, f)| expandable(&prog.types, &prog.adts, f, *i))
        .map(|(i, f)| (i, f.clone()))
        .collect();
    if bodies.is_empty() {
        return;
    }
    for fi in 0..prog.funcs.len() {
        // Twice: a body put in place may hold such a call.
        for _ in 0..2 {
            let mut f = std::mem::replace(&mut prog.funcs[fi].body, unit());
            let func = &mut prog.funcs[fi];
            let mut fresh: Vec<(Ty, crate::error::Span)> = Vec::new();
            let base = (func.params.len() + func.locals.len()) as u32;
            walk(&mut f, &mut |e| {
                let TExprKind::Call(Callee::Func(g), args) = &mut e.kind else {
                    return;
                };
                let Some(callee) = bodies.get(g) else {
                    return;
                };
                if *g == fi {
                    return;
                }
                let mut assigns = false;
                for a in args.iter_mut() {
                    walk(a, &mut |x| {
                        assigns |= matches!(x.kind, TExprKind::SetLocal(..));
                    });
                }
                let span = e.span;
                let mut stmts = Vec::new();
                // What each of the callee's locals is here.
                let mut to: Vec<u32> = Vec::new();
                for (a, ty) in std::mem::take(args).into_iter().zip(&callee.params) {
                    match a.kind {
                        TExprKind::Local(x) if !assigns => to.push(x),
                        _ => {
                            let l = base + fresh.len() as u32;
                            fresh.push((*ty, span));
                            stmts.push(TExpr {
                                kind: TExprKind::SetLocal(l, Box::new(a)),
                                ty: Types::UNIT,
                                span,
                            });
                            to.push(l);
                        }
                    }
                }
                for ty in &callee.locals {
                    to.push(base + fresh.len() as u32);
                    fresh.push((*ty, span));
                }
                let mut body = callee.body.clone();
                walk(&mut body, &mut |x| {
                    own_locals(x, &mut |l| *l = to[*l as usize]);
                });
                let ty = e.ty;
                *e = if stmts.is_empty() {
                    body
                } else {
                    TExpr {
                        kind: TExprKind::Block(stmts, Some(Box::new(body))),
                        ty,
                        span,
                    }
                };
                e.ty = ty;
            });
            for (ty, span) in fresh {
                new_local(func, ty, span);
            }
            func.body = f;
        }
    }
}

fn unit() -> TExpr {
    TExpr {
        kind: TExprKind::Unit,
        ty: Types::UNIT,
        span: crate::error::Span::default(),
    }
}

// 2. Parameters passed as their fields.

/// For each function, its parameters that are passed as their fields, with
/// the fields' types.
type Split = Vec<Vec<Option<Vec<Ty>>>>;

fn split_params(prog: &mut TProgram) -> Split {
    let n = prog.funcs.len();
    // Called in another way than a direct call.
    let mut pinned = vec![false; n];
    for f in &mut prog.funcs {
        for e in parts(f) {
            walk(e, &mut |e| match &e.kind {
                TExprKind::Spawn {
                    callee: Callee::Func(g),
                    ..
                } => pinned[*g] = true,
                TExprKind::MakeClosure { func, .. } => pinned[*func] = true,
                _ => {}
            });
        }
    }
    let mut out: Split = Vec::with_capacity(n);
    for fi in 0..n {
        let types = &prog.types;
        let adts = &prog.adts;
        let f = &mut prog.funcs[fi];
        let count = f.params.len();
        let mut fields: Vec<Option<Vec<Ty>>> = f
            .params
            .iter()
            .map(|t| fields_of(types, adts, *t))
            .collect();
        if pinned[fi] || !plain(f) || f.result_local.is_some_and(|r| (r as usize) < count) {
            out.push(vec![None; count]);
            continue;
        }
        // Every read of the parameter is of a field, and everything in the
        // function is of a kind whose locals are known.
        let mut known = true;
        let mut whole = vec![0i32; count];
        for e in parts(f) {
            walk(e, &mut |e| {
                if let TExprKind::Load { obj, .. } = &e.kind
                    && let TExprKind::Local(p) = obj.kind
                    && (p as usize) < count
                {
                    whole[p as usize] -= 1;
                }
                known &= own_locals(e, &mut |l| {
                    if (*l as usize) < count {
                        whole[*l as usize] += 1;
                    }
                });
            });
        }
        // A function that builds a struct of the parameter's type, other
        // than as a variable's value, may build it in the parameter's
        // memory (`rebuilt_from` in `src/perceus.rs`): it keeps the struct.
        let mut built: HashMap<Ty, i32> = HashMap::new();
        for e in parts(f) {
            walk(e, &mut |e| match &e.kind {
                TExprKind::Alloc { tag: None, .. } => *built.entry(e.ty).or_default() += 1,
                TExprKind::SetLocal(l, v)
                    if (*l as usize) >= count
                        && matches!(v.kind, TExprKind::Alloc { tag: None, .. }) =>
                {
                    *built.entry(v.ty).or_default() -= 1;
                }
                _ => {}
            });
        }
        for (i, w) in whole.iter().enumerate() {
            if *w != 0 || built.get(&f.params[i]).is_some_and(|n| *n > 0) {
                fields[i] = None;
            }
        }
        if !known || fields.iter().all(Option::is_none) {
            out.push(vec![None; count]);
            continue;
        }
        // The new place of each local.
        let mut to = Vec::with_capacity(count + f.locals.len());
        let mut next = 0u32;
        for fs in &fields {
            to.push(next);
            next += fs.as_ref().map_or(1, |fs| fs.len() as u32);
        }
        let more = next - count as u32;
        for l in 0..f.locals.len() as u32 {
            to.push(count as u32 + l + more);
        }
        let split: Vec<bool> = fields.iter().map(Option::is_some).collect();
        fn rewrite(e: &mut TExpr, to: &[u32], split: &[bool]) {
            if let TExprKind::Load { obj, offset, .. } = &e.kind
                && let TExprKind::Local(p) = obj.kind
                && split.get(p as usize) == Some(&true)
            {
                e.kind = TExprKind::Local(to[p as usize] + offset / SLOT);
                return;
            }
            own_locals(e, &mut |l| *l = to[*l as usize]);
            for_each_child(e, &mut |c| rewrite(c, to, split));
        }
        for e in parts(f) {
            rewrite(e, &to, &split);
        }
        if let Some(r) = &mut f.result_local {
            *r = to[*r as usize];
        }
        let names = !f.param_names.is_empty();
        let local_names = f.local_names.len() == count + f.locals.len();
        let (mut params, mut param_names, mut heads) = (Vec::new(), Vec::new(), Vec::new());
        for (i, fs) in fields.iter().enumerate() {
            let name = if names {
                f.param_names[i].clone()
            } else {
                String::new()
            };
            let head = local_names.then(|| f.local_names[i].clone());
            match fs {
                None => {
                    params.push(f.params[i]);
                    param_names.push(name);
                    heads.extend(head);
                }
                Some(fs) => {
                    let fnames = field_names(types, adts, f.params[i]);
                    for (k, t) in fs.iter().enumerate() {
                        params.push(*t);
                        param_names.push(format!("{name}.{}", fnames[k]));
                        if let Some((n, span, var)) = &head {
                            heads.push((
                                n.as_ref().map(|n| format!("{n}.{}", fnames[k])),
                                *span,
                                *var,
                            ));
                        }
                    }
                }
            }
        }
        f.params = params;
        if names {
            f.param_names = param_names;
        }
        if local_names {
            heads.extend(f.local_names.drain(count..));
            f.local_names = heads;
        }
        out.push(fields);
    }
    out
}

/// Whether `e` is a variable or a field of one (`f`, `f.number`).
fn is_place(e: &TExpr) -> bool {
    match &e.kind {
        TExprKind::Local(_) => true,
        TExprKind::Load { obj, .. } => is_place(obj),
        _ => false,
    }
}

/// Makes each call of a function whose parameters are split pass the
/// fields.
fn pass_fields(prog: &mut TProgram, split: &Split) {
    if split.iter().all(|s| s.iter().all(Option::is_none)) {
        return;
    }
    for fi in 0..prog.funcs.len() {
        let func = &mut prog.funcs[fi];
        let base = (func.params.len() + func.locals.len()) as u32;
        let mut fresh: Vec<(Ty, crate::error::Span)> = Vec::new();
        for e in parts(func) {
            walk(e, &mut |e| {
                let span = e.span;
                let TExprKind::Call(Callee::Func(g), args) = &mut e.kind else {
                    return;
                };
                let s = &split[*g];
                if s.iter().all(Option::is_none) {
                    return;
                }
                let mut out = Vec::new();
                for (a, fs) in std::mem::take(args).into_iter().zip(s) {
                    let Some(fs) = fs else {
                        out.push(a);
                        continue;
                    };
                    let load = |obj: TExpr, k: usize, ty: Ty| TExpr {
                        kind: TExprKind::Load {
                            obj: Box::new(obj),
                            offset: SLOT * k as u32,
                            take: false,
                        },
                        ty,
                        span,
                    };
                    let sty = a.ty;
                    match a.kind {
                        // A variable, or a field of one: each field is read
                        // from where it is. (A variable made to hold
                        // `f.number` would hold a reference more to it, and
                        // `f.number` would be copied where it changes next.)
                        _ if is_place(&a) => {
                            for (k, t) in fs.iter().enumerate() {
                                out.push(load(a.clone(), k, *t));
                            }
                        }
                        TExprKind::Alloc {
                            tag: None, fields, ..
                        } if fields.len() == fs.len() => out.extend(fields),
                        _ => {
                            let l = base + fresh.len() as u32;
                            fresh.push((sty, span));
                            let set = TExpr {
                                kind: TExprKind::SetLocal(l, Box::new(a)),
                                ty: Types::UNIT,
                                span,
                            };
                            for (k, t) in fs.iter().enumerate() {
                                let held = TExpr {
                                    kind: TExprKind::Local(l),
                                    ty: sty,
                                    span,
                                };
                                let read = load(held, k, *t);
                                out.push(if k == 0 {
                                    TExpr {
                                        kind: TExprKind::Block(
                                            vec![set.clone()],
                                            Some(Box::new(read)),
                                        ),
                                        ty: *t,
                                        span,
                                    }
                                } else {
                                    read
                                });
                            }
                        }
                    }
                }
                *args = out;
            });
        }
        for (ty, span) in fresh {
            new_local(func, ty, span);
        }
    }
}

// 3. Variables kept as their fields.

fn split_locals(prog: &mut TProgram, fi: usize) {
    let types = &prog.types;
    let adts = &prog.adts;
    let f = &mut prog.funcs[fi];
    let count = f.params.len();
    let total = count + f.locals.len();
    let mut fields: Vec<Option<Vec<Ty>>> = (0..total)
        .map(|l| {
            l.checked_sub(count)
                .and_then(|k| fields_of(types, adts, f.locals[k]))
        })
        .collect();
    if let Some(r) = f.result_local {
        fields[r as usize] = None;
    }
    if fields.iter().all(Option::is_none) {
        return;
    }
    // `v = { ...; S { .. } }` and `v = if c { S { .. } } else { S { .. } }`
    // give the variable its literal where the literal is.
    fn sink(l: u32, v: TExpr, span: crate::error::Span) -> TExpr {
        let unit = |kind| TExpr {
            kind,
            ty: Types::UNIT,
            span,
        };
        match v.kind {
            TExprKind::Block(mut stmts, Some(last)) => {
                stmts.push(sink(l, *last, span));
                unit(TExprKind::Block(stmts, None))
            }
            TExprKind::If(c, a, Some(b)) => unit(TExprKind::If(
                c,
                Box::new(sink(l, *a, span)),
                Some(Box::new(sink(l, *b, span))),
            )),
            _ => unit(TExprKind::SetLocal(l, Box::new(v))),
        }
    }
    for e in parts(f) {
        walk(e, &mut |e| {
            if let TExprKind::SetLocal(l, v) = &mut e.kind
                && fields.get(*l as usize).is_some_and(Option::is_some)
                && matches!(
                    v.kind,
                    TExprKind::Block(_, Some(_)) | TExprKind::If(_, _, Some(_))
                )
            {
                let v = std::mem::replace(&mut **v, unit());
                *e = sink(*l, v, e.span);
            }
        });
    }
    let mut known = true;
    let mut other = vec![0i32; total];
    for e in parts(f) {
        walk(e, &mut |e| {
            match &e.kind {
                TExprKind::Load { obj, .. } => {
                    if let TExprKind::Local(l) = obj.kind {
                        other[l as usize] -= 1;
                    }
                }
                TExprKind::SetLocal(l, v) => {
                    let n = fields[*l as usize].as_ref().map(Vec::len);
                    if matches!(&v.kind, TExprKind::Alloc { tag: None, fields, .. } if Some(fields.len()) == n)
                    {
                        other[*l as usize] -= 1;
                    }
                }
                _ => {}
            }
            known &= own_locals(e, &mut |l| other[*l as usize] += 1);
        });
    }
    if !known {
        return;
    }
    for (l, o) in other.iter().enumerate() {
        if *o != 0 {
            fields[l] = None;
        }
    }
    // The first of each split variable's new ones.
    let mut first: Vec<Option<u32>> = vec![None; total];
    for l in 0..total {
        if let Some(fs) = fields[l].clone() {
            let span = f.local_names.get(l).map(|n| n.1).unwrap_or_default();
            for (k, t) in fs.iter().enumerate() {
                let n = new_local(f, *t, span);
                if k == 0 {
                    first[l] = Some(n);
                }
            }
        }
    }
    if first.iter().all(Option::is_none) {
        return;
    }
    let mut fresh: Vec<(Ty, crate::error::Span)> = Vec::new();
    let base = (f.params.len() + f.locals.len()) as u32;
    fn rewrite(
        e: &mut TExpr,
        first: &[Option<u32>],
        base: u32,
        fresh: &mut Vec<(Ty, crate::error::Span)>,
    ) {
        for_each_child(e, &mut |c| rewrite(c, first, base, fresh));
        let span = e.span;
        match &mut e.kind {
            TExprKind::Load { obj, offset, .. } => {
                if let TExprKind::Local(l) = obj.kind
                    && let Some(Some(n)) = first.get(l as usize).copied()
                {
                    e.kind = TExprKind::Local(n + *offset / SLOT);
                }
            }
            TExprKind::SetLocal(l, v) => {
                let Some(Some(n)) = first.get(*l as usize).copied() else {
                    return;
                };
                let TExprKind::Alloc { fields, .. } = &mut v.kind else {
                    return;
                };
                let values = std::mem::take(fields);
                let set = |l: u32, v: TExpr| TExpr {
                    kind: TExprKind::SetLocal(l, Box::new(v)),
                    ty: Types::UNIT,
                    span,
                };
                // A field given its own value stays as it is. The others
                // are all worked out before any is written, but the last.
                let last = values.len() - 1;
                // (Unless a value of the literal assigns the variable: then
                // the field's old value is kept as the others are.)
                let (from, to) = (n, n + values.len() as u32);
                let mut assigned = false;
                for v in &values {
                    each(v, &mut |x| {
                        assigned |=
                            matches!(x.kind, TExprKind::SetLocal(l, _) if l >= from && l < to);
                    });
                }
                let (mut stmts, mut writes) = (Vec::new(), Vec::new());
                for (k, v) in values.into_iter().enumerate() {
                    let to = n + k as u32;
                    if !assigned && matches!(v.kind, TExprKind::Local(x) if x == to) {
                        continue;
                    }
                    if k == last {
                        stmts.push(set(to, v));
                    } else {
                        let t = base + fresh.len() as u32;
                        fresh.push((v.ty, span));
                        let ty = v.ty;
                        stmts.push(set(t, v));
                        writes.push(set(
                            to,
                            TExpr {
                                kind: TExprKind::Local(t),
                                ty,
                                span,
                            },
                        ));
                    }
                }
                stmts.extend(writes);
                e.kind = TExprKind::Block(stmts, None);
            }
            _ => {}
        }
    }
    for e in parts(f) {
        rewrite(e, &first, base, &mut fresh);
    }
    for (ty, span) in fresh {
        new_local(f, ty, span);
    }
}
