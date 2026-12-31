//! Reference-counting optimizations in the style of Perceus (Koka).
//!
//! Codegen adds a reference whenever a variable is read and drops what a
//! function's variables own when it returns. This pass finds the reads after
//! which a variable is never read again (its last uses) and turns them into
//! moves: the read takes the variable's reference instead of adding one, and
//! leaves the variable empty, so nothing is dropped for it at the end. Each
//! move saves an increment and a decrement, and the value's count drops
//! earlier. A variable read only through its fields is live by those
//! fields, so a field that is not read again can move out of it (`take`):
//! the slot is cleared when the object is unique, and the reader gets the
//! field's only reference, which can then be updated in place. A variable
//! passed to a function that reads only some of its fields counts as read
//! through those fields (see [`param_reads`]).
//!
//! Then, a `match` with an arm that takes a constructor or a struct apart and
//! builds a value of the same size gets a reuse local: when the scrutinee is uniquely
//! owned, codegen keeps its memory for the new value instead of freeing it
//! and allocating again (functional but in place).
//!
//! Before both, [`borrow`] finds parameters that are only inspected, and
//! passes them borrowed: neither the caller nor the callee counts the
//! reference. Codegen also specializes the drop of a `match` scrutinee in each
//! arm (see `Ctx::release_scrutinee`).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use crate::typeck::StrOp;

use crate::codegen::{managed, owners};
use crate::typeck::{
    AdtDef, AdtKind, ArrayOp, BenchOp, Callee, TExpr, TExprKind, TPat, TProgram, for_each_child,
    for_each_child_ref,
};
use crate::types::{Ty, TyKind, Types};

/// What is read later, at some point of a function: variables read whole,
/// and parts of variables, each a path of field offsets from the variable
/// (`s.a.b`), for those read only through fields there.
#[derive(Clone, Default, PartialEq, Eq)]
struct Live {
    whole: HashSet<u32>,
    parts: HashSet<(u32, Vec<u32>)>,
}

impl Live {
    fn new() -> Self {
        Self::default()
    }

    /// Whether variable `i` is read later, whole or through a field.
    fn contains(&self, i: &u32) -> bool {
        self.whole.contains(i) || self.parts.iter().any(|(j, _)| j == i)
    }

    fn insert(&mut self, i: u32) {
        self.whole.insert(i);
    }

    /// Variable `i` is read later only through the fields on `path`.
    fn insert_part(&mut self, i: u32, path: Vec<u32>) {
        self.parts.insert((i, path));
    }

    /// Variable `i` is assigned (or bound) here: nothing read later reads
    /// what it holds before.
    fn remove(&mut self, i: &u32) {
        self.whole.remove(i);
        self.parts.retain(|(j, _)| j != i);
    }

    /// Whether nothing read later reads the field at `path` of variable `i`,
    /// whole or in part, or `i` whole: then the field can move out of it.
    /// Other fields may still be read.
    fn untouched(&self, i: u32, path: &[u32]) -> bool {
        !self.whole.contains(&i)
            && !self
                .parts
                .iter()
                .any(|(j, q)| *j == i && (q.starts_with(path) || path.starts_with(q)))
    }

    fn extend(&mut self, other: &Live) {
        self.whole.extend(&other.whole);
        self.parts.extend(other.parts.iter().cloned());
    }
}

/// Makes a tuple's field (`f.0`, `fields.at(j).0`) a read of the field, as a
/// struct's is. The type checker writes it as a `match` on the tuple, kept in
/// a variable: `{ t = fields.at(j); match t { (x, _) => x } }`, which counted
/// the tuple or the field even where it was only looked at.
fn read_fields(e: &mut TExpr) {
    for_each_child(e, &mut |c| read_fields(c));
    let TExprKind::Block(stmts, Some(tail)) = &mut e.kind else {
        return;
    };
    let [set] = stmts.as_mut_slice() else {
        return;
    };
    let (TExprKind::SetLocal(t, obj), TExprKind::Match { scrut, arms, .. }) =
        (&mut set.kind, &tail.kind)
    else {
        return;
    };
    let ([arm], TExprKind::Local(s)) = (arms.as_slice(), &scrut.kind) else {
        return;
    };
    let (TPat::Ctor { tag, fields }, TExprKind::Local(x)) = (&arm.pat, &arm.body.kind) else {
        return;
    };
    if s != t
        || !matches!(
            obj.kind,
            TExprKind::ArrayOp(ArrayOp::Get(_), ..) | TExprKind::Local(_) | TExprKind::Load { .. }
        )
        || arm.guard.is_some()
        || arm.restore.is_some()
    {
        return;
    }
    let only = |(i, (p, _)): (usize, &(TPat, crate::types::Ty))| match p {
        TPat::Bind(l) if l == x => Some(i),
        _ => None,
    };
    let rest = fields
        .iter()
        .all(|(p, _)| matches!(p, TPat::Wild) || matches!(p, TPat::Bind(l) if l == x));
    let Some(i) = fields.iter().enumerate().find_map(only).filter(|_| rest) else {
        return;
    };
    let offset = TPat::field_base(*tag) + crate::typeck::SLOT * i as u32;
    let unit = TExpr {
        kind: TExprKind::Unit,
        ty: Types::UNIT,
        span: e.span,
    };
    let obj = Box::new(std::mem::replace(&mut **obj, unit));
    e.kind = TExprKind::Load {
        obj,
        offset,
        take: false,
    };
}

/// Puts a field matched on (`match e.kind { ... }`) in a variable first:
/// `{ t = e.kind; match t { ... } }`. Then, when `e` is borrowed, [`borrow`]
/// can borrow the field too, as it does any variable assigned from a
/// borrowed one, and the parts the arms bind with it: the match reads them
/// without a reference, where it added one to the field and to each part
/// bound, and dropped the field again. (A tree walk that matches on each
/// node's kind did that for every node.)
///
/// The arms read the variable where they read the same field again
/// (`Leaf(_) => e.kind`), when none of them gives `e` a new value: then
/// the field is read once, and can be taken out of `e`, and the arms that
/// do not read it again own it and can take it apart or use its memory
/// again (see `arm.restore`). Read twice, it had a reference more, and so
/// did all it holds.
fn match_fields(e: &mut TExpr, new_local: &mut dyn FnMut(crate::types::Ty) -> u32) {
    for_each_child(e, &mut |c| match_fields(c, new_local));
    let TExprKind::Match { scrut, .. } = &e.kind else {
        return;
    };
    let mut root = &**scrut;
    while let TExprKind::Load {
        obj, take: false, ..
    } = &root.kind
    {
        root = obj;
    }
    if !matches!(scrut.kind, TExprKind::Load { .. }) || !matches!(root.kind, TExprKind::Local(_)) {
        return;
    }
    let (ty, span) = (e.ty, e.span);
    let unit = TExpr {
        kind: TExprKind::Unit,
        ty: Types::UNIT,
        span,
    };
    let mut m = std::mem::replace(e, unit);
    let TExprKind::Match { scrut, arms, .. } = &mut m.kind else {
        unreachable!("a match")
    };
    let (fty, fspan) = (scrut.ty, scrut.span);
    let t = new_local(fty);
    {
        let x = root_of(scrut);
        let mut set = false;
        for arm in arms.iter() {
            for c in arm.guard.iter().chain([&arm.body]) {
                walk_ref(c, &mut |e| {
                    set |= matches!(e.kind, TExprKind::SetLocal(y, _) if y == x)
                });
            }
        }
        if !set {
            for arm in arms.iter_mut() {
                for c in arm.guard.iter_mut().chain([&mut arm.body]) {
                    read_again(c, scrut, t);
                }
            }
        }
    }
    let field = std::mem::replace(
        &mut **scrut,
        TExpr {
            kind: TExprKind::Local(t),
            ty: fty,
            span: fspan,
        },
    );
    let set = TExpr {
        kind: TExprKind::SetLocal(t, Box::new(field)),
        ty: Types::UNIT,
        span,
    };
    *e = TExpr {
        kind: TExprKind::Block(vec![set], Some(Box::new(m))),
        ty,
        span,
    };
}

/// The variable a field read (`e.kind.at`) is of.
fn root_of(e: &TExpr) -> u32 {
    match &e.kind {
        TExprKind::Load { obj, .. } => root_of(obj),
        TExprKind::Local(x) => *x,
        _ => unreachable!("a field of a variable"),
    }
}

/// Whether `a` and `b` read the same field of the same variable.
fn same_field(a: &TExpr, b: &TExpr) -> bool {
    match (&a.kind, &b.kind) {
        (
            TExprKind::Load {
                obj: x,
                offset: i,
                take: false,
            },
            TExprKind::Load {
                obj: y,
                offset: j,
                take: false,
            },
        ) => i == j && same_field(x, y),
        (TExprKind::Local(x), TExprKind::Local(y)) => x == y,
        _ => false,
    }
}

/// `e` with each read of `field` a read of the variable `t` instead.
fn read_again(e: &mut TExpr, field: &TExpr, t: u32) {
    if same_field(e, field) {
        e.kind = TExprKind::Local(t);
        return;
    }
    for_each_child(e, &mut |c| read_again(c, field, t));
}

/// Calls `f` on `e` and on everything inside it.
fn walk_ref(e: &TExpr, f: &mut dyn FnMut(&TExpr)) {
    f(e);
    for_each_child_ref(e, &mut |c| walk_ref(c, f));
}

/// Borrows what can be borrowed, then turns last uses into moves, in every
/// function of the program.
pub fn optimize(prog: &mut TProgram) {
    prog.types.words = words(prog);
    for f in &mut prog.funcs {
        read_fields(&mut f.body);
        for (_, c) in f.requires.iter_mut().chain(&mut f.ensures) {
            read_fields(c);
        }
    }
    capture_fields(prog);
    for f in &mut prog.funcs {
        let first = f.params.len() as u32;
        let locals = &mut f.locals;
        let mut new_local = |ty| {
            locals.push(ty);
            first + locals.len() as u32 - 1
        };
        match_fields(&mut f.body, &mut new_local);
    }
    borrow(prog);
    if prog.regions {
        crate::region::place(prog);
    }
    let param_reads = param_reads(prog);
    let types = &prog.types;
    let params: Vec<Vec<bool>> = prog
        .funcs
        .iter()
        .map(|f| f.borrowed.iter().take(f.params.len()).copied().collect())
        .collect();
    for f in &mut prog.funcs {
        // `ensures` clauses run when the function returns and may read any
        // variable, so those stay live to the end.
        let mut exit = Live::new();
        for (_, c) in &f.ensures {
            reads(c, &mut exit);
        }
        if let Some(r) = f.result_local {
            exit.insert(r);
        }
        {
            let first = f.params.len() as u32;
            let locals = &mut f.locals;
            let mut new_local = |ty| {
                locals.push(ty);
                first + locals.len() as u32 - 1
            };
            keep_before_exits(&mut f.body, &mut new_local);
            defer_reads(&mut f.body, &mut new_local);
            store_before(&mut f.body);
            if !f.borrowed.is_empty() {
                f.borrowed.resize(f.params.len() + f.locals.len(), false);
            }
        }
        let owners = owners(types, f);
        let borrowed = f.borrowed.clone();
        let candidates: Vec<bool> = (0..owners.len())
            .map(|i| {
                let ty = if i < f.params.len() {
                    f.params[i]
                } else {
                    f.locals[i - f.params.len()]
                };
                owners[i] && managed(types, ty)
            })
            .collect();
        let named: Vec<bool> = (0..owners.len())
            .map(|i| {
                // `?` names the local it keeps its `Result` in `?tried`.
                f.local_names
                    .get(i)
                    .is_some_and(|(name, ..)| matches!(name, Some(n) if !n.starts_with('?')))
            })
            .collect();
        // The compiler's own locals that hold a field read and nothing
        // else: an argument that was `b.items`, kept for a call.
        let mut parts = vec![true; owners.len()];
        each(&f.body, &mut |e| {
            if let TExprKind::SetLocal(i, v) = &e.kind
                && field_path(v).is_none()
            {
                parts[*i as usize] = false;
            }
        });
        for (i, part) in parts.iter_mut().enumerate() {
            *part &= i >= f.params.len() && !named[i];
        }
        let pass = Pass {
            candidates: &candidates,
            named: &named,
            parts: &parts,
            temps_only: Default::default(),
            exit: &exit,
            borrowed: &borrowed,
            params: &params,
            param_reads: &param_reads,
            types,
            adts: &prog.adts,
            field_of: Default::default(),
            loops: Default::default(),
        };
        pass.walk(&mut f.body, &exit, true);
        let mut next = (f.params.len() + f.locals.len()) as u32;
        let mut added = 0;
        add_reuse(types, &mut f.body, &mut next, &mut added);
        f.locals
            .extend(std::iter::repeat_n(crate::types::Types::BOOL, added));
    }
}

/// Has a closure capture the fields it reads of a variable, where it reads
/// nothing else of it: `fn(x) { x + b.k }` takes `b.k` with it, not `b`.
/// Holding all of `b` would keep its other fields shared for as long as the
/// closure lives, so the function that made it would copy them where it
/// changes them (`b.xs.set(i, x)`).
///
/// The variables a closure captures are set before it is made and no value
/// changes, so reading the field earlier gives the same. A variable read
/// through many fields stays as it is: each would be a slot, and a reference
/// to count where it holds one.
fn capture_fields(prog: &mut TProgram) {
    // How many expressions make each closure: one, unless it was copied.
    let mut made = vec![0u32; prog.funcs.len()];
    for f in &prog.funcs {
        for e in contracts_and_body(f) {
            each(e, &mut |e| {
                if let TExprKind::MakeClosure { func, .. } = &e.kind {
                    made[*func] += 1;
                }
            });
        }
    }
    // What each closure captures now, until the expression that makes it is
    // found. A closure's own closures come before it, so that what it holds
    // for them is already read by field when it is looked at.
    let mut now: HashMap<usize, Vec<Captured>> = HashMap::new();
    for i in 0..prog.funcs.len() {
        if !prog.funcs[i].closure || made[i] != 1 {
            continue;
        }
        recapture(&mut prog.funcs[i].body, &mut now);
        if let Some(fields) = fields_captured(&prog.types, &prog.adts, &mut prog.funcs[i]) {
            now.insert(i, fields);
        }
    }
    for f in &mut prog.funcs {
        if now.is_empty() {
            break;
        }
        recapture(&mut f.body, &mut now);
        for (_, c) in f.requires.iter_mut().chain(&mut f.ensures) {
            recapture(c, &mut now);
        }
    }
}

/// A path of fields: the offset of each, and its type.
type Fields = Vec<(u32, Ty)>;

/// What a closure captures: the place, among those it captured before, of a
/// variable, and the fields that lead from it to the value.
type Captured = (usize, Fields);

/// The most fields of one variable that a closure captures in its place.
const FIELDS_CAPTURED: usize = 4;

/// The most of those that hold a reference to count.
const COUNTED_CAPTURED: usize = 2;

/// Has each closure made in `e` that is in `now` capture what that says.
fn recapture(e: &mut TExpr, now: &mut HashMap<usize, Vec<Captured>>) {
    if let TExprKind::MakeClosure { func, captures, .. } = &mut e.kind
        && let Some(fields) = now.remove(func)
    {
        *captures = fields
            .into_iter()
            .map(|(k, path)| read_path(captures[k].clone(), &path))
            .collect();
    }
    for_each_child(e, &mut |c| recapture(c, now));
}

/// `e.f.g`, for the path `f`, `g`.
fn read_path(e: TExpr, path: &[(u32, Ty)]) -> TExpr {
    let span = e.span;
    path.iter().fold(e, |obj, (offset, ty)| TExpr {
        kind: TExprKind::Load {
            obj: Box::new(obj),
            offset: *offset,
            take: false,
        },
        ty: *ty,
        span,
    })
}

/// The variable `e` is, or is a field of, or a field of one, and the way to
/// it. Only a struct's or a tuple's field counts: it is there whatever the
/// value is.
fn variable_read(types: &Types, adts: &[AdtDef], e: &TExpr) -> Option<(u32, Fields)> {
    match &e.kind {
        TExprKind::Local(i) => Some((*i, Vec::new())),
        TExprKind::Load {
            obj,
            offset,
            take: false,
        } => {
            let TyKind::Adt(a, _) = types.kind(obj.ty) else {
                return None;
            };
            if !matches!(adts[*a].kind, AdtKind::Struct { .. }) {
                return None;
            }
            let (i, mut path) = variable_read(types, adts, obj)?;
            path.push((*offset, e.ty));
            Some((i, path))
        }
        _ => None,
    }
}

/// Has the closure `f` read fields where it captured the variables they are
/// of, and gives what it captures then; `None` if nothing changes.
fn fields_captured(
    types: &Types,
    adts: &[AdtDef],
    f: &mut crate::typeck::TFunc,
) -> Option<Vec<Captured>> {
    // What it captured is copied into variables first (`make_closure` in
    // src/typeck.rs).
    let TExprKind::Block(stmts, Some(body)) = &mut f.body.kind else {
        return None;
    };
    let mut held = Vec::new();
    for (k, st) in stmts.iter().enumerate() {
        match &st.kind {
            TExprKind::SetLocal(l, v)
                if matches!(&v.kind, TExprKind::Load { obj, offset, .. }
                    if matches!(obj.kind, TExprKind::Local(0))
                        && *offset == crate::typeck::CLOSURE_ENV + crate::typeck::SLOT * k as u32) =>
            {
                held.push(*l);
            }
            _ => return None,
        }
    }
    // The paths each is read by; `None` once it is used in another way.
    let mut read: HashMap<u32, Option<Vec<Fields>>> =
        held.iter().map(|l| (*l, Some(Vec::new()))).collect();
    paths_read(types, adts, body, &mut read);
    let mut captured: Vec<Captured> = Vec::new();
    // For each variable read by field: the variables that hold those.
    let mut instead: HashMap<u32, Vec<(Fields, u32)>> = HashMap::new();
    let mut into = Vec::new();
    for (k, l) in held.iter().enumerate() {
        // (A field of a field that is captured is read out of that.)
        let mut paths: Vec<Fields> = Vec::new();
        for p in read.remove(l).flatten().unwrap_or_default() {
            if !paths.iter().any(|q| leads(q, &p)) {
                paths.retain(|q| !leads(&p, q));
                paths.push(p);
            }
        }
        let counted = |p: &Fields| p.last().is_some_and(|(_, t)| managed(types, *t));
        if paths.is_empty()
            || paths.len() > FIELDS_CAPTURED
            || paths.iter().filter(|p| counted(p)).count() > COUNTED_CAPTURED
        {
            captured.push((k, Vec::new()));
            into.push(*l);
            continue;
        }
        for (n, p) in paths.into_iter().enumerate() {
            let ty = p.last().expect("a field").1;
            // The first is held where the variable was, no longer by its
            // name.
            let to = if n == 0 {
                f.locals[*l as usize - f.params.len()] = ty;
                if let Some(name) = f.local_names.get_mut(*l as usize) {
                    name.0 = None;
                }
                *l
            } else {
                f.locals.push(ty);
                (f.params.len() + f.locals.len()) as u32 - 1
            };
            instead.entry(*l).or_default().push((p.clone(), to));
            captured.push((k, p));
            into.push(to);
        }
    }
    if instead.is_empty() {
        return None;
    }
    read_instead(types, adts, body, &instead);
    let env = match &stmts[0].kind {
        TExprKind::SetLocal(_, v) => match &v.kind {
            TExprKind::Load { obj, .. } => (**obj).clone(),
            _ => unreachable!("it was read out of the closure"),
        },
        _ => unreachable!("it was read out of the closure"),
    };
    let local_ty = |l: u32| f.locals[l as usize - f.params.len()];
    *stmts = into
        .iter()
        .enumerate()
        .map(|(k, l)| TExpr {
            kind: TExprKind::SetLocal(
                *l,
                Box::new(read_path(
                    env.clone(),
                    &[(
                        crate::typeck::CLOSURE_ENV + crate::typeck::SLOT * k as u32,
                        local_ty(*l),
                    )],
                )),
            ),
            ty: Types::UNIT,
            span: env.span,
        })
        .collect();
    Some(captured)
}

/// Whether the path `p` is `q` or leads on from it.
fn leads(q: &[(u32, Ty)], p: &[(u32, Ty)]) -> bool {
    q.len() <= p.len() && q.iter().zip(p).all(|(a, b)| a.0 == b.0)
}

/// Adds to `read` the paths by which `e` reads the variables in it.
fn paths_read(
    types: &Types,
    adts: &[AdtDef],
    e: &TExpr,
    read: &mut HashMap<u32, Option<Vec<Fields>>>,
) {
    if let Some((l, path)) = variable_read(types, adts, e) {
        if let Some(paths) = read.get_mut(&l) {
            if path.is_empty() {
                *paths = None;
            } else if let Some(paths) = paths {
                paths.push(path);
            }
        }
        return;
    }
    if let TExprKind::Move(l) | TExprKind::SetLocal(l, _) | TExprKind::ForChan { var: l, .. } =
        &e.kind
        && let Some(paths) = read.get_mut(l)
    {
        *paths = None;
    }
    for_each_child_ref(e, &mut |c| paths_read(types, adts, c, read));
}

/// Has `e` read the fields in `instead` from the variables that hold them.
fn read_instead(
    types: &Types,
    adts: &[AdtDef],
    e: &mut TExpr,
    instead: &HashMap<u32, Vec<(Fields, u32)>>,
) {
    if let Some((l, path)) = variable_read(types, adts, e) {
        if let Some(held) = instead.get(&l) {
            let (p, to) = held
                .iter()
                .find(|(p, _)| leads(p, &path))
                .expect("every path it is read by is captured");
            let at = TExpr {
                kind: TExprKind::Local(*to),
                ty: p.last().expect("a field").1,
                span: e.span,
            };
            *e = read_path(at, &path[p.len()..]);
        }
        return;
    }
    for_each_child(e, &mut |c| read_instead(types, adts, c, instead));
}

/// Decides which locals are borrowed, and makes every call that passes a
/// borrowed parameter pass a variable.
///
/// A borrowed local holds a value without a reference of its own, for as
/// long as something else keeps it alive. A parameter can be borrowed, as the
/// caller holds the value for the length of the call; so can a variable that
/// a pattern binds when the scrutinee is a borrowed local (a part of a value
/// lives as long as the value), and a variable that is only ever assigned
/// borrowed locals or their fields (`var rest = xs`, then `rest = tail` in a
/// loop). Every borrowed value is then a parameter's or a part of one, which
/// the caller keeps alive until the function returns, and values do not
/// change. Borrowing pays off when every read of the
/// local is one that needs no reference: a `match` on it (unless an arm could
/// reuse its memory, which needs ownership), a field read, a length, or an
/// argument for another borrowed parameter. So a local is borrowed when all
/// its reads are of those kinds, which for calls depends on the callee: the
/// set is the largest one consistent with itself, found by starting from
/// every candidate and dropping those with other reads until nothing changes.
///
/// Whatever is decided, codegen stays correct: a borrowed local read anywhere
/// else just adds a reference. Parameters of functions called from outside
/// (exports and tests), through the table (closures) or by a new thread
/// (`spawn`) stay owned, as those callers pass references.
pub fn borrow(prog: &mut TProgram) {
    let types = &prog.types;
    let tuples: Vec<bool> = prog
        .adts
        .iter()
        .map(|a| crate::typeck::is_tuple(crate::typeck::prelude_name(&a.name)))
        .collect();
    let n = prog.funcs.len();
    let mut pinned = vec![false; n];
    for (i, f) in prog.funcs.iter().enumerate() {
        pinned[i] |= f.closure || f.export || f.test.is_some();
        each(&f.body, &mut |e| {
            if let TExprKind::Spawn {
                callee: Callee::Func(g),
                ..
            } = e.kind
            {
                pinned[g] = true;
            }
        });
    }
    let mut borrowed: Vec<Vec<bool>> = prog
        .funcs
        .iter()
        .enumerate()
        .map(|(fi, f)| {
            let rebuilt = rebuilt_from(f);
            let count = f.params.len() + f.locals.len();
            let mut assigned = vec![false; count];
            let mut bound = vec![false; count];
            // Written by something other than an assignment.
            let mut filled = vec![false; count];
            if let Some(r) = f.result_local {
                filled[r as usize] = true;
            }
            // The temporaries of matches that may lend their scrutinee
            // (see [`lends_parts`]).
            let mut lending = vec![false; count];
            for e in contracts_and_body(f) {
                each(e, &mut |e| match &e.kind {
                    TExprKind::SetLocal(i, _) => assigned[*i as usize] = true,
                    TExprKind::ForChan { var: i, .. } => filled[*i as usize] = true,
                    TExprKind::Match {
                        scrut, local, arms, ..
                    } => {
                        for a in arms {
                            binds(&a.pat, &mut |l| bound[l as usize] = true);
                        }
                        lending[*local as usize] = may_lend(scrut, arms, types);
                    }
                    _ => {}
                });
            }
            (0..count)
                .map(|i| {
                    let ty = if i < f.params.len() {
                        f.params[i]
                    } else {
                        f.locals[i - f.params.len()]
                    };
                    // A parameter, a variable a pattern binds, or one that
                    // is assigned (`demote` looks at what is assigned).
                    // A closure's body borrows the closure from the start
                    // (see below), so what it captured, read out of it
                    // into variables, can be borrowed too.
                    if lending[i] {
                        return true;
                    }
                    let kind = if i == 0 && f.closure {
                        true
                    } else if i < f.params.len() {
                        !pinned[fi] && !assigned[i] && !rebuilt.contains(&(i as u32))
                    } else {
                        bound[i] != assigned[i]
                    };
                    kind && !filled[i] && managed(types, ty)
                })
                .collect()
        })
        .collect();
    // The variables each function updates: those assigned more than once
    // (`var text = so_far.text`, then `text = text.concat(...)`), and those
    // given to a `set`, `push` or `pop` or added to, which changes them in
    // place when they are the only reference (`var items = acc.items`, then
    // `Acc { items: items.push(x), ... }`). Either way, a field read into
    // one should come out of an object the function owns, unshared: from a
    // borrowed one, every update would copy it.
    let updated: Vec<Vec<bool>> = prog
        .funcs
        .iter()
        .map(|f| {
            let mut count = vec![0u8; f.params.len() + f.locals.len()];
            for e in contracts_and_body(f) {
                each(e, &mut |e| match &e.kind {
                    TExprKind::SetLocal(i, _) => {
                        count[*i as usize] = count[*i as usize].saturating_add(1);
                    }
                    TExprKind::ArrayOp(
                        ArrayOp::Set(_)
                        | ArrayOp::Push(_)
                        | ArrayOp::Pop
                        | ArrayOp::Append(_)
                        | ArrayOp::AppendStr(_)
                        | ArrayOp::AppendWord(_),
                        xs,
                        _,
                    ) => {
                        if let Some(i) = var(&xs[0]) {
                            count[i as usize] = 2;
                        }
                    }
                    _ => {}
                });
            }
            count.iter().map(|c| *c > 1).collect()
        })
        .collect();
    // For each variable a pattern binds, the variable that is matched on:
    // the value it is a part of.
    let part_of: Vec<Vec<Option<u32>>> = prog
        .funcs
        .iter()
        .map(|f| {
            let mut of = vec![None; f.params.len() + f.locals.len()];
            for e in contracts_and_body(f) {
                each(e, &mut |e| {
                    if let TExprKind::Match { scrut, arms, .. } = &e.kind
                        && let Some(whole) = var(scrut)
                    {
                        for a in arms {
                            binds(&a.pat, &mut |l| of[l as usize] = Some(whole));
                        }
                    }
                });
            }
            of
        })
        .collect();
    // The parameters each function changes in place when it is given the
    // only reference: found with what is borrowed, as one decides the other.
    // The counted loops over arrays: where a loop's element must be owned,
    // so is its array.
    let loops: Vec<Vec<(u32, u32, Option<u32>)>> = prog.funcs.iter().map(loop_reads).collect();
    let mut updates: Vec<Vec<bool>> = prog
        .funcs
        .iter()
        .map(|f| vec![false; f.params.len()])
        .collect();
    loop {
        let mut changed = false;
        for fi in 0..n {
            let mut mine = borrowed[fi].clone();
            let cx = Demote {
                all: &borrowed,
                types,
                tuples: &tuples,
                updated: &updated[fi],
                part_of: &part_of[fi],
                updates: &updates,
                updated_params: RefCell::new(updates[fi].clone()),
            };
            for e in contracts_and_body(&prog.funcs[fi]) {
                demote(e, &mut mine, &cx);
            }
            for &(at, a, from) in &loops[fi] {
                // The element, or a part of it a pattern takes out, owned.
                let f = &prog.funcs[fi];
                let ty = |l: usize| match l.checked_sub(f.params.len()) {
                    Some(k) => f.locals[k],
                    None => f.params[l],
                };
                let owned = (0..mine.len()).any(|l| {
                    (l == at as usize || part_of[fi][l] == Some(at))
                        && !mine[l]
                        && managed(types, ty(l))
                });
                if owned {
                    mine[a as usize] = false;
                    if let Some(p) = from {
                        mine[p as usize] = false;
                    }
                }
            }
            let now = cx.updated_params.into_inner();
            if mine != borrowed[fi] {
                borrowed[fi] = mine;
                changed = true;
            }
            if now != updates[fi] {
                updates[fi] = now;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    // A closure's body borrows the closure: whoever calls it holds it until
    // the call returns (see `borrows_callee`).
    for (f, b) in prog.funcs.iter().zip(&mut borrowed) {
        if f.closure && managed(types, f.params[0]) {
            b[0] = true;
        }
    }
    // Arguments for borrowed parameters must be variables, which hold their
    // value until the call returns.
    let params: Vec<Vec<bool>> = prog
        .funcs
        .iter()
        .zip(&borrowed)
        .map(|(f, b)| b[..f.params.len()].to_vec())
        .collect();
    for ((f, b), loops) in prog.funcs.iter_mut().zip(borrowed).zip(&loops) {
        let mut locals = std::mem::take(&mut f.locals);
        let first = f.params.len() as u32;
        let mut new_local = |ty| {
            locals.push(ty);
            first + locals.len() as u32 - 1
        };
        let mut lent = Vec::new();
        let mut hoisting = Hoist {
            params: &params,
            types,
            mine: &b,
            new_local: &mut new_local,
            lent: &mut lent,
            made: Vec::new(),
        };
        hoisting.hoist(&mut f.body);
        for (_, c) in f.requires.iter_mut().chain(&mut f.ensures) {
            hoisting.hoist(c);
        }
        f.locals = locals;
        let mut b = b;
        b.resize(f.params.len() + f.locals.len(), false);
        for t in lent {
            b[t as usize] = true;
        }
        take_in_loops(&mut f.body, &b, loops);
        f.borrowed = if b.contains(&true) { b } else { Vec::new() };
    }
}

/// The counted loops over an array in `body`, as the type checker writes
/// `for x in xs`: `while i < end { at = a.?get(i); i = i + 1; match at {
/// ... } }`, with `a` read by its length and that read only, and `i` set
/// by its start and that step only, so each element is read once. For
/// each: `at`, `a`, and the variable `a` was read from (`?for = xs`), if
/// any.
///
/// Where the element, or a part of it a pattern takes out, must be owned
/// (it goes to a function that builds in its memory, say), so is the array
/// (see `borrow`), and the element is taken out of it ([`take_in_loops`])
/// rather than given a reference more. Where it is only looked at, the
/// array stays borrowed, and is read as before.
fn loop_reads(f: &crate::typeck::TFunc) -> Vec<(u32, u32, Option<u32>)> {
    let body = &f.body;
    let (mut reads, mut sets, mut lens) = (HashMap::new(), HashMap::new(), HashMap::new());
    let mut from = HashMap::new();
    each(body, &mut |e| match &e.kind {
        TExprKind::Local(x) | TExprKind::Move(x) => *reads.entry(*x).or_insert(0) += 1,
        TExprKind::SetLocal(x, v) => {
            *sets.entry(*x).or_insert(0) += 1;
            if let TExprKind::Local(p) | TExprKind::Move(p) = v.kind {
                from.insert(*x, p);
            }
        }
        TExprKind::ArrayOp(ArrayOp::Len, xs, _) => {
            if let TExprKind::Local(x) = xs[0].kind {
                *lens.entry(x).or_insert(0) += 1;
            }
        }
        _ => {}
    });
    let mut out = Vec::new();
    for e in contracts_and_body(f) {
        each(e, &mut |e| {
            if let Some((at, a, i)) = loop_read(e)
                && reads.get(&a) == Some(&2)
                && lens.get(&a) == Some(&1)
                && sets.get(&a) == Some(&1)
                && sets.get(&i) == Some(&2)
            {
                out.push((at, a, from.get(&a).copied()));
            }
        });
    }
    out
}

/// `while _ { at = a.?get(i); i = i + 1; ... }`: `at`, `a` and `i`.
fn loop_read(e: &TExpr) -> Option<(u32, u32, u32)> {
    let TExprKind::While(_, round) = &e.kind else {
        return None;
    };
    let TExprKind::Block(stmts, _) = &round.kind else {
        return None;
    };
    let [read, step, ..] = stmts.as_slice() else {
        return None;
    };
    let TExprKind::SetLocal(at, v) = &read.kind else {
        return None;
    };
    let TExprKind::ArrayOp(ArrayOp::Get(_), xs, _) = &v.kind else {
        return None;
    };
    let (TExprKind::Local(a), TExprKind::Local(i)) = (&xs[0].kind, &xs[1].kind) else {
        return None;
    };
    let TExprKind::SetLocal(j, next) = &step.kind else {
        return None;
    };
    let TExprKind::Binary(crate::ast::BinOp::Add, l, r) = &next.kind else {
        return None;
    };
    (j == i
        && matches!(l.kind, TExprKind::Local(x) if x == *i)
        && matches!(r.kind, TExprKind::Int(1)))
    .then_some((*at, *a, *i))
}

/// Takes the elements out of the arrays of the loops [`loop_reads`] found
/// (before hoisting: `walk` looks for each loop's shape again) that the
/// function holds, not borrowed (`ArrayOp::Take`, which still reads an
/// element as `?get` does when the array has another reference).
fn take_in_loops(body: &mut TExpr, borrowed: &[bool], loops: &[(u32, u32, Option<u32>)]) {
    let mine: HashSet<u32> = loops
        .iter()
        .map(|&(_, a, _)| a)
        .filter(|a| borrowed.get(*a as usize) != Some(&true))
        .collect();
    if mine.is_empty() {
        return;
    }
    fn walk(e: &mut TExpr, mine: &HashSet<u32>) {
        if loop_read(e).is_some_and(|(_, a, _)| mine.contains(&a))
            && let TExprKind::While(_, round) = &mut e.kind
            && let TExprKind::Block(stmts, _) = &mut round.kind
            && let TExprKind::SetLocal(_, v) = &mut stmts[0].kind
            && let TExprKind::ArrayOp(op, _, _) = &mut v.kind
        {
            *op = ArrayOp::Take;
        }
        for_each_child(e, &mut |c| walk(c, mine));
    }
    walk(body, &mine);
}

/// The parameters whose memory a struct the function ends in, or a
/// statement of its body, may take (see `codegen::shells_in`): the struct is
/// of the parameter's type and built of its fields, and nothing reads the
/// parameter after. `Mk { out: m.out, i: m.i + n, ... }` reuses `m` when the
/// caller gives it the only reference, which a borrowed parameter never is.
fn rebuilt_from(f: &crate::typeck::TFunc) -> HashSet<u32> {
    let top: Vec<&TExpr> = match &f.body.kind {
        TExprKind::Block(head, rest) => head.iter().chain(rest.as_deref()).collect(),
        _ => vec![&f.body],
    };
    let mut found = HashSet::new();
    let mut later = HashSet::new();
    for stmt in top.iter().rev() {
        for (p, ty) in f.params.iter().enumerate() {
            let p = p as u32;
            if !later.contains(&p) && !rebuilt_in(stmt, p, *ty).is_empty() {
                found.insert(p);
            }
        }
        each(stmt, &mut |e| {
            if let TExprKind::Local(x) | TExprKind::Move(x) | TExprKind::SetLocal(x, _) = e.kind {
                later.insert(x);
            }
        });
    }
    found
}

/// The structs in `stmt`, a statement of a function's body, that are built
/// of the variable `x` of type `ty` and may take its memory: one of that
/// type with `x` in its fields, after which nothing in the statement
/// mentions `x` (what comes after it on the way to it, as the fields after
/// it of a tuple, says nothing of `x`), and that is not in a loop of the
/// statement, which would build it again. `(after, Expr { id: e.id, kind:
/// kind, ... })` is built of `e`, also in the `match e.kind` that `let
/// (after, kind) = match e.kind { ... }` puts it in; the first such struct,
/// outermost, is the one.
///
/// The arms of a `match`, and the branches of an `if`, are ways of their
/// own: only one of them runs, so each may have its struct (`match e.kind
/// { Add(a, b) => Expr { kind: Add(f(a), f(b)), ..e }, Neg(a) => ... }`),
/// and what one of them reads says nothing of another.
pub(crate) fn rebuilt_in(stmt: &TExpr, x: u32, ty: Ty) -> Vec<&TExpr> {
    fn mentions(e: &TExpr, x: u32) -> bool {
        let mut found = false;
        each(e, &mut |e| {
            if let TExprKind::Local(y) | TExprKind::Move(y) | TExprKind::SetLocal(y, _) = e.kind {
                found |= y == x;
            }
        });
        found
    }
    if let TExprKind::Alloc {
        tag: None, fields, ..
    } = &stmt.kind
        && stmt.ty == ty
        && fields.iter().any(|f| mentions(f, x))
    {
        return vec![stmt];
    }
    // What is worked out first, then the ways one of which runs.
    let ways: Option<(&TExpr, Vec<&TExpr>)> = match &stmt.kind {
        TExprKind::While(..) | TExprKind::ForChan { .. } => return Vec::new(),
        TExprKind::Match { scrut, arms, .. } if arms.iter().all(|a| a.guard.is_none()) => {
            Some((&**scrut, arms.iter().map(|a| &a.body).collect()))
        }
        TExprKind::If(c, t, Some(f)) => Some((&**c, vec![&**t, &**f])),
        _ => None,
    };
    if let Some((first, ways)) = ways {
        let inside = rebuilt_in(first, x, ty);
        if !inside.is_empty() {
            return if ways.iter().any(|w| mentions(w, x)) {
                Vec::new()
            } else {
                inside
            };
        }
        return ways
            .into_iter()
            .flat_map(|w| rebuilt_in(w, x, ty))
            .collect();
    }
    // The struct, and whether what comes after it mentions `x`.
    let (mut found, mut after) = (Vec::new(), false);
    for_each_child_ref(stmt, &mut |c| {
        if found.is_empty() {
            found = rebuilt_in(c, x, ty);
        } else {
            after |= mentions(c, x);
        }
    });
    if after { Vec::new() } else { found }
}

/// What a function reads of a parameter: `None` when it may read the value
/// whole, or the fields it reads, each a path of field offsets (as in
/// [`Live`]).
type ParamReads = Option<HashSet<Vec<u32>>>;

/// A path no field has: in [`Live`], a variable that is read later, but
/// none of whose fields is.
const SHELL: u32 = u32::MAX;

/// What each function reads of each of its parameters, for its callers: a
/// field it does not read can move out of what they pass (see the
/// `Call` case of [`Pass::walk`]).
///
/// A parameter is read through the fields a field read reads (`e.id`), and
/// through what the function passes it to: the fields the callee reads of
/// that parameter. Building a struct from its fields reads only those
/// (`E { id: e.id, kind: k, ty: e.ty }` does not read `e.kind`), and letting
/// the value go reads none. Anything else reads it whole: a `match` on it,
/// returning it, keeping it in a variable, a struct, a list or a closure,
/// comparing or showing it, passing it to a builtin, through a closure or to
/// a new thread, and assigning the parameter. The contracts count too.
///
/// Through calls, this is the smallest solution: start with no reads and
/// add what each call passes on until nothing changes, so a recursive
/// function reads what some call actually reads.
fn param_reads(prog: &TProgram) -> Vec<Vec<ParamReads>> {
    #[derive(Default)]
    struct Uses {
        whole: bool,
        paths: HashSet<Vec<u32>>,
        /// The callee and the parameter each call passes it to.
        passed: Vec<(usize, usize)>,
    }
    fn uses(e: &TExpr, n: u32, u: &mut [Uses]) {
        if let Some((i, path)) = field_path(e)
            && i < n
        {
            u[i as usize].paths.insert(path);
            return;
        }
        match &e.kind {
            TExprKind::Local(i) | TExprKind::Move(i) if *i < n => {
                u[*i as usize].whole = true;
                return;
            }
            TExprKind::SetLocal(i, _) if *i < n => u[*i as usize].whole = true,
            TExprKind::Call(Callee::Func(g), xs) => {
                for (k, x) in xs.iter().enumerate() {
                    match var(x) {
                        Some(i) if i < n => u[i as usize].passed.push((*g, k)),
                        _ => uses(x, n, u),
                    }
                }
                return;
            }
            _ => {}
        }
        for_each_child_ref(e, &mut |c| uses(c, n, u));
    }
    let all: Vec<Vec<Uses>> = prog
        .funcs
        .iter()
        .map(|f| {
            let n = f.params.len();
            // Only a field of a struct or an enum's case moves out (see
            // `Pass::walk`): a parameter of another type is read whole, and
            // a function with none of those is not looked at.
            let mut u: Vec<Uses> = f
                .params
                .iter()
                .map(|&t| Uses {
                    whole: !matches!(prog.types.kind(t), TyKind::Adt(..)),
                    ..Uses::default()
                })
                .collect();
            if u.iter().any(|p| !p.whole) {
                for e in contracts_and_body(f) {
                    uses(e, n as u32, &mut u);
                }
            }
            u
        })
        .collect();
    let mut reads: Vec<Vec<ParamReads>> = all
        .iter()
        .map(|u| {
            u.iter()
                .map(|p| (!p.whole).then(|| p.paths.clone()))
                .collect()
        })
        .collect();
    let mut changed = true;
    while changed {
        changed = false;
        for (g, u) in all.iter().enumerate() {
            for (k, p) in u.iter().enumerate() {
                if reads[g][k].is_none() {
                    continue;
                }
                let mut more = HashSet::new();
                let mut whole = false;
                for &(h, j) in &p.passed {
                    match reads.get(h).and_then(|r| r.get(j)) {
                        Some(Some(paths)) => more.extend(paths.iter().cloned()),
                        _ => whole = true,
                    }
                }
                let mine = reads[g][k].as_mut().expect("not read whole");
                if whole {
                    reads[g][k] = None;
                    changed = true;
                } else {
                    let before = mine.len();
                    mine.extend(more);
                    changed |= mine.len() != before;
                }
            }
        }
    }
    reads
}

fn contracts_and_body(f: &crate::typeck::TFunc) -> impl Iterator<Item = &TExpr> {
    std::iter::once(&f.body).chain(f.requires.iter().chain(&f.ensures).map(|(_, c)| c))
}

/// Calls `f` on `e` and every expression inside it.
fn each(e: &TExpr, f: &mut dyn FnMut(&TExpr)) {
    f(e);
    for_each_child_ref(e, &mut |c| each(c, f));
}

fn binds(p: &TPat, f: &mut dyn FnMut(u32)) {
    match p {
        TPat::Bind(l) => f(*l),
        TPat::Ctor { fields, .. } => fields.iter().for_each(|(p, _)| binds(p, f)),
        _ => {}
    }
}

/// The variables `p` binds, each with its type; `ty` is the type of what
/// `p` matches.
fn binds_typed(p: &TPat, ty: crate::types::Ty, f: &mut dyn FnMut(u32, crate::types::Ty)) {
    match p {
        TPat::Bind(l) => f(*l, ty),
        TPat::Ctor { fields, .. } => fields.iter().for_each(|(p, t)| binds_typed(p, *t, f)),
        _ => {}
    }
}

/// The local `e` reads, if it is a variable.
fn var(e: &TExpr) -> Option<u32> {
    match e.kind {
        TExprKind::Local(i) | TExprKind::Move(i) => Some(i),
        _ => None,
    }
}

/// Whether a `match` on `scrut` borrows it: no arm needs to own it to reuse
/// its memory, and the scrutinee is a borrowed local, or a variable the
/// match lends (its temporary `local` is marked borrowed; see [`may_lend`]).
pub fn borrows_scrutinee(
    types: &Types,
    scrut: &TExpr,
    local: u32,
    arms: &[crate::typeck::TArm],
    borrowed: &[bool],
) -> bool {
    let is = |i: u32| borrowed.get(i as usize) == Some(&true);
    arms.iter()
        .all(|a| reuse_size(types, a, scrut.ty).is_none())
        && (var(scrut).is_some_and(is) || matches!(scrut.kind, TExprKind::Local(_)) && is(local))
}

/// Whether a `match` on a variable the function owns may lend it: bind its
/// parts without references of their own, as a borrowed scrutinee's are.
/// The variable holds them for as long as an arm runs when no arm names it,
/// and some part it binds is counted. `demote` then keeps the lending only
/// if every part bound is only looked at, and no arm keeps a borrowed value
/// in a variable, which could outlive the arm.
///
/// Not only an assignment lets go of what the variable holds: so does a
/// read, when it is the variable's last (`Some(xs) => eat(held) +
/// xs.len()`). It is made a move, or takes a field out, and what it is given
/// to may free `xs` or change it in place.
///
/// Without it, a part bound only to be looked at (`Some(m) =>
/// m.contains(k)`) holds a reference until it is bound again or the
/// function returns, and a later update of the same value
/// (`m.insert(k, v)`) copies it instead of changing it in place.
fn may_lend(scrut: &TExpr, arms: &[crate::typeck::TArm], types: &Types) -> bool {
    let TExprKind::Local(w) = scrut.kind else {
        return false;
    };
    let mut counted = false;
    for a in arms {
        binds_typed(&a.pat, scrut.ty, &mut |_, ty| counted |= managed(types, ty));
    }
    counted
        && arms.iter().all(|a| {
            reuse_size(types, a, scrut.ty).is_none()
                && a.guard.iter().chain([&a.body]).all(|e| !names(e, w))
        })
}

/// Whether `e` reads variable `w`, assigns it or binds it again.
pub(crate) fn names(e: &TExpr, w: u32) -> bool {
    let mut found = false;
    each(e, &mut |e| match &e.kind {
        TExprKind::Local(i)
        | TExprKind::Move(i)
        | TExprKind::SetLocal(i, _)
        | TExprKind::ForChan { var: i, .. } => found |= *i == w,
        TExprKind::Match { arms, .. } => {
            for a in arms {
                binds(&a.pat, &mut |l| found |= l == w);
            }
        }
        _ => {}
    });
    found
}

/// Whether `e` keeps a borrowed value in a borrowed variable.
fn keeps_borrowed(e: &TExpr, borrowed: &[bool]) -> bool {
    let mut found = false;
    each(e, &mut |e| {
        if let TExprKind::SetLocal(i, v) = &e.kind {
            found |= borrowed.get(*i as usize) == Some(&true) && borrowed_source(v, borrowed);
        }
    });
    found
}

/// Whether `e` can be assigned to a borrowed variable: it reads a borrowed
/// local, or goes from one through fields and elements of arrays (`let node
/// = tree.at(at)`, `tree.at(at).ends`, `m.keys.raw_get(i)`), so its value
/// is kept alive by what keeps that local's value alive.
///
/// Not where an index may leave the function (`xs.at(place(x)?)`):
/// [`keep_before_exits`] puts such an index in a variable before the read,
/// which is then no way from a variable any more.
pub fn borrowed_source(e: &TExpr, borrowed: &[bool]) -> bool {
    match &e.kind {
        TExprKind::Local(w) => borrowed.get(*w as usize) == Some(&true),
        TExprKind::Load { obj, .. } => borrowed_source(obj, borrowed),
        // (Of an array that is a variable or a field.)
        TExprKind::ArrayOp(ArrayOp::Get(_), xs, _) => {
            matches!(xs[0].kind, TExprKind::Local(_) | TExprKind::Load { .. })
                && !leaves(&xs[1])
                && borrowed_source(&xs[0], borrowed)
        }
        _ => false,
    }
}

/// The indexes of the elements read on the way of a [`borrowed_source`].
fn source_indexes<'a>(e: &'a TExpr, out: &mut Vec<&'a TExpr>) {
    match &e.kind {
        TExprKind::Load { obj, .. } => source_indexes(obj, out),
        TExprKind::ArrayOp(ArrayOp::Get(_), xs, _) => {
            out.push(&xs[1]);
            source_indexes(&xs[0], out);
        }
        _ => {}
    }
}

/// Whether a comparison of the strings `args` reads them without a
/// reference: both are variables, which hold them until it returns. (Then
/// the helper that is called drops nothing.)
pub fn compares_borrowed(args: &[TExpr]) -> bool {
    args.iter().all(|a| matches!(a.kind, TExprKind::Local(_)))
}

/// Whether a call through the closure value `callee` reads it without a
/// reference: it is a variable, which holds the closure until the call
/// returns, as no argument assigns it. (The body does not drop the closure;
/// when `callee` is anything else, the caller drops it after the call.)
pub fn borrows_callee(callee: &TExpr, args: &[TExpr]) -> bool {
    let TExprKind::Local(v) = callee.kind else {
        return false;
    };
    !args.iter().any(|a| {
        let mut assigned = false;
        each(a, &mut |e| {
            if let TExprKind::SetLocal(i, _) = e.kind {
                assigned |= i == v;
            }
        });
        assigned
    })
}

/// What [`demote`] looks at, besides what it changes.
struct Demote<'a> {
    /// Which parameters of each function are borrowed, so far.
    all: &'a [Vec<bool>],
    types: &'a Types,
    /// Which of the program's types are tuples.
    tuples: &'a [bool],
    /// Which locals of this function are assigned more than once.
    updated: &'a [bool],
    /// For each local of this function a pattern binds, the variable that
    /// was matched on.
    part_of: &'a [Option<u32>],
    /// Which parameters of each function are changed in place, so far.
    updates: &'a [Vec<bool>],
    /// Those of this function, as this pass finds them.
    updated_params: RefCell<Vec<bool>>,
}

impl Demote<'_> {
    /// Whether `e` is a field of a tuple that a variable holds (`f.0`).
    fn of_tuple(&self, e: &TExpr) -> bool {
        matches!(&e.kind, TExprKind::Load { obj, .. } if var(obj).is_some()
            && matches!(self.types.kind(obj.ty), crate::types::TyKind::Adt(a, _)
                if self.tuples.get(*a) == Some(&true)))
    }

    /// Local `i`, if it is a parameter, is one this function changes in
    /// place.
    fn updates_param(&self, i: u32) {
        if let Some(p) = self.updated_params.borrow_mut().get_mut(i as usize) {
            *p = true;
        }
    }

    /// What local `i` is a part of, if a pattern bound it, is owned and
    /// changed in place too, and so on outward.
    fn owns_whole(&self, mut i: u32, mine: &mut [bool]) {
        let mut steps = 0;
        while let Some(whole) = self.part_of[i as usize] {
            // (A variable matched on in a loop can be a part of itself.)
            if whole == i || steps > self.part_of.len() {
                break;
            }
            mine[whole as usize] = false;
            self.updates_param(whole);
            i = whole;
            steps += 1;
        }
    }
}

/// Clears `mine` for the locals `e` reads in a way that needs a reference.
fn demote(e: &TExpr, mine: &mut [bool], cx: &Demote) {
    // A field that goes where it can be updated in place: the object it is
    // read from is owned, so that the field can move out of it (see `walk`)
    // unshared, at the object's last use or when the field is not read
    // again.
    let owns_field = |a: &TExpr, mine: &mut [bool]| {
        if managed(cx.types, a.ty)
            && let Some(i) = field_root(a)
        {
            mine[i as usize] = false;
            cx.updates_param(i);
            cx.owns_whole(i, mine);
        }
    };
    // A variable that goes where it is changed in place. If a pattern bound
    // it, what was matched on is owned (and so on outward), so that the
    // `match` takes it apart and the part comes out of it unshared: in
    // `match held { Some(a) => a.push(x), ... }` the array is then the only
    // reference when nothing else holds `held`.
    let updates_var = |a: &TExpr, mine: &mut [bool]| {
        if !managed(cx.types, a.ty) {
            return;
        }
        let Some(i) = var(a) else { return };
        cx.updates_param(i);
        cx.owns_whole(i, mine);
    };
    match &e.kind {
        TExprKind::Local(i) | TExprKind::Move(i) => mine[*i as usize] = false,
        // A variable stays borrowed while everything assigned to it is
        // borrowed too; then the assignment needs no reference either.
        TExprKind::SetLocal(i, v) => {
            if mine[*i as usize] && borrowed_source(v, mine) {
                // The index of an element is read as anything else is.
                let mut indexes = Vec::new();
                source_indexes(v, &mut indexes);
                for x in indexes {
                    demote(x, mine, cx);
                }
            } else {
                mine[*i as usize] = false;
                // A variable that is assigned again is updated, as `var
                // text = so_far.text` is by `text = text.concat(...)`.
                if cx.updated[*i as usize] {
                    owns_field(v, mine);
                    updates_var(v, mine);
                }
                demote(v, mine, cx);
            }
        }
        TExprKind::Load { obj, .. }
        | TExprKind::StrLen(obj)
        | TExprKind::TaskSettle(obj)
        | TExprKind::TaskFailure(obj)
            if var(obj).is_some() => {}
        // Comparing two strings reads them without a reference.
        TExprKind::StrOp(StrOp::Compare, xs) if xs.iter().all(|x| var(x).is_some()) => {}
        // So does reading a byte of one, and `==` and `!=` on two (a side
        // that is not a variable is looked into as anything else is).
        TExprKind::StrOp(StrOp::Byte | StrOp::Word, xs) if var(&xs[0]).is_some() => {
            for x in &xs[1..] {
                demote(x, mine, cx);
            }
        }
        TExprKind::StrOp(StrOp::Find, xs) if xs.iter().any(|x| var(x).is_some()) => {
            for x in xs {
                if var(x).is_none() {
                    demote(x, mine, cx);
                }
            }
        }
        TExprKind::Binary(crate::ast::BinOp::Eq | crate::ast::BinOp::Ne, l, r)
            if l.ty == Types::STRING && (var(l).is_some() || var(r).is_some()) =>
        {
            for x in [l, r] {
                if var(x).is_none() {
                    demote(x, mine, cx);
                }
            }
        }
        // An array's length and elements are read without a reference, and
        // so are bytes scanned.
        TExprKind::ArrayOp(
            ArrayOp::Len
            | ArrayOp::Get(_)
            | ArrayOp::RawStringRange
            | ArrayOp::JsonUnescape
            | ArrayOp::Scan
            | ArrayOp::SkipSpace
            | ArrayOp::Utf8
            | ArrayOp::JsonPlaces
            | ArrayOp::JsonTape
            | ArrayOp::Word(_),
            xs,
            _,
        ) if var(&xs[0]).is_some() => {
            for x in &xs[1..] {
                demote(x, mine, cx);
            }
        }
        TExprKind::Match {
            scrut, local, arms, ..
        } => {
            let local = *local as usize;
            // A borrowed scrutinee needs no lending.
            if var(scrut).is_some_and(|w| mine[w as usize]) {
                mine[local] = false;
            }
            let owned = |mine: &mut [bool]| {
                demote(scrut, mine, cx);
                // The scrutinee is owned, and so are the parts bound.
                for a in arms {
                    binds(&a.pat, &mut |l| mine[l as usize] = false);
                }
            };
            if !borrows_scrutinee(cx.types, scrut, local as u32, arms, mine) {
                owned(mine);
            }
            for a in arms {
                if let Some(g) = &a.guard {
                    demote(g, mine, cx);
                }
                demote(&a.body, mine, cx);
            }
            // A match that lends its scrutinee only lets its arms look at
            // the parts (see [`may_lend`]).
            if mine[local] {
                let mut looked_at = true;
                for a in arms {
                    binds_typed(&a.pat, scrut.ty, &mut |l, ty| {
                        looked_at &= !managed(cx.types, ty) || mine[l as usize];
                    });
                }
                let kept = arms.iter().any(|a| {
                    a.guard
                        .iter()
                        .chain([&a.body])
                        .any(|e| keeps_borrowed(e, mine))
                });
                if !looked_at || kept {
                    mine[local] = false;
                    owned(mine);
                }
            }
        }
        TExprKind::Call(Callee::Func(g), args) => {
            for (k, a) in args.iter().enumerate() {
                // A variable, or a field of a borrowed one, for a borrowed
                // parameter: lent (`hoist` puts the field in a borrowed
                // variable).
                if cx.all[*g].get(k) == Some(&true)
                    && (var(a).is_some() || borrowed_source(a, mine))
                {
                    continue;
                }
                let updates = cx.updates[*g].get(k) == Some(&true);
                // A field handed to a function that owns it (`map_insert(
                // self.tree, ...)`) can reach it unshared. But a tuple is
                // mostly an element that a loop looks at (`for f in fields {
                // m.insert(f.0, true) }`): its field gets a reference of its
                // own, not the whole tuple, unless it is changed in place.
                if updates || !cx.of_tuple(a) {
                    owns_field(a, mine);
                }
                // And a part a pattern took out, handed to a function that
                // changes it in place.
                if updates {
                    updates_var(a, mine);
                }
                demote(a, mine, cx);
            }
        }
        // So can an array that `set`, `push` or `pop` is given, or bytes
        // to add to, or one an element is taken out of.
        TExprKind::ArrayOp(
            op @ (ArrayOp::Set(_)
            | ArrayOp::Take
            | ArrayOp::Push(_)
            | ArrayOp::Pop
            | ArrayOp::Append(_)
            | ArrayOp::AppendStr(_)
            | ArrayOp::AppendWord(_)),
            xs,
            _,
        ) => {
            owns_field(&xs[0], mine);
            updates_var(&xs[0], mine);
            let lends = appends_from(op, xs).is_some();
            for (k, x) in xs.iter().enumerate() {
                if !(lends && k == 1) {
                    demote(x, mine, cx);
                }
            }
        }
        TExprKind::Call(Callee::Builtin(b), args) if b.borrows() => {
            for a in args {
                if var(a).is_none() {
                    demote(a, mine, cx);
                }
            }
        }
        _ => for_each_child_ref(e, &mut |c| demote(c, mine, cx)),
    }
}

/// Makes the arguments of calls that pass borrowed parameters variables
/// which nothing assigns before the call: when one is not, every argument
/// but such a variable is first stored in a new variable, in order.
struct Hoist<'a> {
    params: &'a [Vec<bool>],
    types: &'a Types,
    /// The function's borrowed locals.
    mine: &'a [bool],
    new_local: &'a mut dyn FnMut(crate::types::Ty) -> u32,
    /// The new variables that are borrowed: those that hold a borrowed
    /// value (see [`borrowed_source`]) for a borrowed parameter.
    lent: &'a mut Vec<u32>,
    /// All the new variables.
    made: Vec<u32>,
}

impl Hoist<'_> {
    fn hoist(&mut self, e: &mut TExpr) {
        for_each_child(e, &mut |c| self.hoist(c));
        // A `match` on such a call: the arguments are stored before the
        // `match`, which then has the call itself, and so can take what
        // the call returns without a cell (`match node.fixed.get(part)`).
        if let TExprKind::Match { scrut, .. } = &mut e.kind
            && let TExprKind::Block(stmts, Some(call)) = &mut scrut.kind
            && matches!(call.kind, TExprKind::Call(..))
            && stmts
                .iter()
                .all(|st| matches!(st.kind, TExprKind::SetLocal(t, _) if self.made.contains(&t)))
        {
            let unit = || TExpr {
                kind: TExprKind::Unit,
                ty: Types::UNIT,
                span: e.span,
            };
            let stmts = std::mem::take(stmts);
            let call = std::mem::replace(&mut **call, unit());
            **scrut = call;
            let span = e.span;
            let whole = std::mem::replace(e, unit());
            *e = TExpr {
                ty: whole.ty,
                kind: TExprKind::Block(stmts, Some(Box::new(whole))),
                span,
            };
            return;
        }
        let TExprKind::Call(callee, args) = &mut e.kind else {
            return;
        };
        let borrowed = borrowed_params(*callee, self.params, self.types);
        let assigned = |x: u32| {
            args.iter().any(|a| {
                let mut found = false;
                each(a, &mut |e| {
                    if let TExprKind::SetLocal(i, _) = e.kind {
                        found |= i == x;
                    }
                });
                found
            })
        };
        let simple = args
            .iter()
            .enumerate()
            .all(|(k, a)| borrowed.get(k) != Some(&true) || var(a).is_some_and(|x| !assigned(x)));
        if simple {
            return;
        }
        // A variable that no argument assigns has the same value at the
        // call as at its place, so it stays: stored in a new variable it
        // would be shared, and what the callee changes in place copied
        // (`in_table(table, fields, name.text)` copied `table` at each pass).
        let stays: Vec<bool> = args
            .iter()
            .map(|a| var(a).is_some_and(|x| !assigned(x)))
            .collect();
        let span = e.span;
        let mut stmts = Vec::new();
        for (k, a) in args.iter_mut().enumerate() {
            if stays[k] {
                continue;
            }
            let t = (self.new_local)(a.ty);
            self.made.push(t);
            // (A string literal is never freed, so it is lent as it is.)
            if borrowed.get(k) == Some(&true)
                && (borrowed_source(a, self.mine) || matches!(a.kind, TExprKind::Str(_)))
            {
                self.lent.push(t);
            }
            let ty = a.ty;
            let value = std::mem::replace(
                a,
                TExpr {
                    kind: TExprKind::Local(t),
                    ty,
                    span,
                },
            );
            stmts.push(TExpr {
                kind: TExprKind::SetLocal(t, Box::new(value)),
                ty: Types::UNIT,
                span,
            });
        }
        let call = std::mem::replace(
            e,
            TExpr {
                kind: TExprKind::Unit,
                ty: Types::UNIT,
                span,
            },
        );
        *e = TExpr {
            ty: call.ty,
            kind: TExprKind::Block(stmts, Some(Box::new(call))),
            span,
        };
    }
}

/// Whether `e` holds a `return`, `break` or `continue`.
fn leaves(e: &TExpr) -> bool {
    let mut found = false;
    each(e, &mut |x| {
        found |= matches!(
            x.kind,
            TExprKind::Return(_) | TExprKind::Break | TExprKind::Continue
        );
    });
    found
}

/// Keeps what an expression has made in variables when a later part of it
/// may leave the function or the loop: in `Pair(f()?, g()?)` or `x + g()?`,
/// `g()?` can return while the first operand is on Wasm's stack, where
/// nothing would drop it. So the operands up to the last one that may leave
/// are first stored in new variables, in order, which the function drops
/// when it returns, as it does any other; the expression then reads them,
/// after every way out.
fn keep_before_exits(e: &mut TExpr, new_local: &mut dyn FnMut(crate::types::Ty) -> u32) {
    for_each_child(e, &mut |c| keep_before_exits(c, new_local));
    // The operands, in the order they run.
    let mut operands: Vec<&mut TExpr> = match &mut e.kind {
        TExprKind::Call(_, xs) | TExprKind::StrOp(_, xs) | TExprKind::Num(_, xs) => {
            xs.iter_mut().collect()
        }
        TExprKind::Spawn { args, .. } => args.iter_mut().collect(),
        TExprKind::ArrayOp(_, xs, _) => xs.iter_mut().collect(),
        TExprKind::Alloc { fields, .. } => fields.iter_mut().collect(),
        TExprKind::List { items, stack, .. } => {
            if stack.is_some() {
                items.iter_mut().collect()
            } else {
                items.iter_mut().rev().collect()
            }
        }
        // The right side of `&&` and `||` runs only sometimes, and the
        // left is a `Bool`.
        TExprKind::Binary(crate::ast::BinOp::And | crate::ast::BinOp::Or, ..) => return,
        TExprKind::Binary(_, a, b) => vec![&mut **a, &mut **b],
        TExprKind::CallClosure { callee, args, .. } => std::iter::once(&mut **callee)
            .chain(args.iter_mut())
            .collect(),
        TExprKind::Send { chan, value, .. } => vec![&mut **chan, &mut **value],
        _ => return,
    };
    let Some(last) = operands.iter().rposition(|x| leaves(x)) else {
        return;
    };
    let until = last + 1;
    // A constant stays where it is, and so does a variable that nothing
    // after it assigns: reading either later gives the same value.
    let stays: Vec<bool> = (0..until)
        .map(|k| match operands[k].kind {
            TExprKind::Int(_)
            | TExprKind::Float(_)
            | TExprKind::Char(_)
            | TExprKind::Bool(_)
            | TExprKind::Unit
            | TExprKind::Str(_) => true,
            TExprKind::Local(x) => !operands[k + 1..].iter().any(|b| {
                let mut found = false;
                each(b, &mut |e| {
                    if let TExprKind::SetLocal(i, _) = e.kind {
                        found |= i == x;
                    }
                });
                found
            }),
            _ => false,
        })
        .collect();
    if stays.iter().all(|s| *s) {
        return;
    }
    let span = e.span;
    let mut stmts = Vec::new();
    for (k, a) in operands.iter_mut().take(until).enumerate() {
        if stays[k] {
            continue;
        }
        let ty = a.ty;
        let t = new_local(ty);
        let value = std::mem::replace(
            &mut **a,
            TExpr {
                kind: TExprKind::Local(t),
                ty,
                span,
            },
        );
        stmts.push(TExpr {
            kind: TExprKind::SetLocal(t, Box::new(value)),
            ty: Types::UNIT,
            span,
        });
    }
    let node = std::mem::replace(
        e,
        TExpr {
            kind: TExprKind::Unit,
            ty: Types::UNIT,
            span,
        },
    );
    *e = TExpr {
        ty: node.ty,
        kind: TExprKind::Block(stmts, Some(Box::new(node))),
        span,
    };
}

/// Lets a variable passed to a call move there when other arguments read it
/// too, as in `a.set(i, a.at(i) + 1)`: arguments run left to right, so the
/// variable's read is not its last use, and it would be passed with a
/// reference more (for an array, a copy instead of an update in place).
/// Then the arguments that are not variables are first stored in new
/// variables, in order, and the variables are read when the call is made.
/// Reading a variable has no effect, so only an assignment to it in another
/// argument could tell the difference; then nothing changes.
fn defer_reads(e: &mut TExpr, new_local: &mut dyn FnMut(crate::types::Ty) -> u32) {
    for_each_child(e, &mut |c| defer_reads(c, new_local));
    let args = match &mut e.kind {
        TExprKind::Call(_, xs) => xs,
        TExprKind::ArrayOp(ArrayOp::Set(_) | ArrayOp::Push(_), xs, _) => xs,
        _ => return,
    };
    let mut read_elsewhere = false;
    let mut assigned = false;
    for (k, a) in args.iter().enumerate() {
        let Some(x) = var(a) else { continue };
        for (j, b) in args.iter().enumerate() {
            if j == k {
                continue;
            }
            each(b, &mut |e| match e.kind {
                TExprKind::Local(i) | TExprKind::Move(i) if i == x => read_elsewhere = true,
                TExprKind::SetLocal(i, _) if i == x => assigned = true,
                _ => {}
            });
        }
    }
    if !read_elsewhere || assigned {
        return;
    }
    let span = e.span;
    let mut stmts = Vec::new();
    for a in args.iter_mut().filter(|a| var(a).is_none()) {
        let t = new_local(a.ty);
        let ty = a.ty;
        let value = std::mem::replace(
            a,
            TExpr {
                kind: TExprKind::Local(t),
                ty,
                span,
            },
        );
        stmts.push(TExpr {
            kind: TExprKind::SetLocal(t, Box::new(value)),
            ty: Types::UNIT,
            span,
        });
    }
    let call = std::mem::replace(
        e,
        TExpr {
            kind: TExprKind::Unit,
            ty: Types::UNIT,
            span,
        },
    );
    *e = TExpr {
        ty: call.ty,
        kind: TExprKind::Block(stmts, Some(Box::new(call))),
        span,
    };
}

/// Where a variable is given a call whose arguments were stored first
/// (`x = { t = g(y); f(y, t) }`, as [`defer_reads`] and [`Hoist`] write it),
/// stores them before the variable: `t = g(y); x = f(y, t)`. The order is the
/// same, and the variable has the call itself, next to the `match` that takes
/// it apart: so `f(y, g(y))?` takes what `f` returns without a cell.
fn store_before(e: &mut TExpr) {
    for_each_child(e, &mut |c| store_before(c));
    let TExprKind::Block(stmts, _) = &mut e.kind else {
        return;
    };
    let mut k = 0;
    while k < stmts.len() {
        if let TExprKind::SetLocal(_, value) = &mut stmts[k].kind
            && let TExprKind::Block(before, Some(call)) = &mut value.kind
            && matches!(call.kind, TExprKind::Call(..))
            && before
                .iter()
                .all(|st| matches!(st.kind, TExprKind::SetLocal(..)))
        {
            let before = std::mem::take(before);
            let unit = TExpr {
                kind: TExprKind::Unit,
                ty: Types::UNIT,
                span: call.span,
            };
            **value = std::mem::replace(&mut **call, unit);
            let n = before.len();
            stmts.splice(k..k, before);
            k += n;
        }
        k += 1;
    }
}

/// The variable whose bytes `op` adds to an array, if it adds a variable's.
fn appends_from(op: &ArrayOp, xs: &[TExpr]) -> Option<u32> {
    match op {
        ArrayOp::Append(_) | ArrayOp::AppendStr(_) => var(&xs[1]),
        _ => None,
    }
}

/// Which parameters of `callee` are borrowed: for a function, as decided by
/// [`borrow`] (`params`); for a builtin that only reads its arguments, the
/// reference-counted ones.
pub fn borrowed_params(callee: Callee, params: &[Vec<bool>], types: &Types) -> Vec<bool> {
    match callee {
        Callee::Func(g) => params.get(g).cloned().unwrap_or_default(),
        Callee::Builtin(b) if b.borrows() => {
            b.params().iter().map(|t| managed(types, *t)).collect()
        }
        _ => Vec::new(),
    }
}

/// The enums held in one 64-bit word (see [`crate::types::Word`]): those
/// without type parameters whose variants have at most one field, with one
/// variant of an Int alone and one of a Float alone, as `json.Value` is.
fn words(prog: &TProgram) -> Vec<crate::types::Word> {
    use crate::types::{Ty, Types};
    let word = |(adt, d): (usize, &crate::typeck::AdtDef)| {
        let crate::typeck::AdtKind::Enum { variants } = &d.kind else {
            return None;
        };
        if variants.iter().any(|v| v.fields.len() > 1) {
            return None;
        }
        let only = |field: Ty| {
            let mut tags = (0..).zip(variants).filter(|(_, v)| v.fields == [field]);
            let (tag, _) = tags.next()?;
            tags.next().is_none().then_some(tag)
        };
        Some(crate::types::Word {
            adt,
            int: only(Types::INT)?,
            float: only(Types::FLOAT)?,
            held: 0,
        })
    };
    let mut words: Vec<crate::types::Word> =
        prog.adts.iter().enumerate().filter_map(word).collect();
    // The variants of one object, which is not itself a word. Dropping a
    // value with one of its own type in it goes from cell to cell, so a type
    // with such a variant has a cell for each.
    let adts: Vec<usize> = words.iter().map(|w| w.adt).collect();
    let of = |t: Ty| match prog.types.kind(t) {
        TyKind::Adt(a, _) if adts.contains(a) => Some(*a),
        _ => None,
    };
    for w in &mut words {
        let crate::typeck::AdtKind::Enum { variants } = &prog.adts[w.adt].kind else {
            continue;
        };
        let fields = || {
            (0..64)
                .zip(variants)
                .filter_map(|(k, v)| Some((k, *v.fields.first()?)))
        };
        // All of them, not only those whose tags fit.
        if variants
            .iter()
            .flat_map(|v| &v.fields)
            .any(|t| of(*t) == Some(w.adt))
        {
            continue;
        }
        for (tag, t) in fields() {
            if of(t).is_none() && managed(&prog.types, t) {
                w.held |= 1 << tag;
            }
        }
    }
    words
}

/// Gives each `match` that can reuse its scrutinee a reuse local.
fn add_reuse(types: &Types, e: &mut TExpr, next: &mut u32, added: &mut usize) {
    if let TExprKind::Match {
        scrut, arms, reuse, ..
    } = &mut e.kind
        && arms
            .iter()
            .any(|a| reuse_size(types, a, scrut.ty).is_some())
    {
        *reuse = Some(*next);
        *next += 1;
        *added += 1;
    }
    crate::typeck::for_each_child(e, &mut |c| add_reuse(types, c, next, added));
}

/// The size in bytes of the object an arm takes apart (a constructor's, or
/// a struct's), if its body builds a value of that size. A value without
/// fields is a static object, which nothing reuses.
pub fn reuse_size(types: &Types, arm: &crate::typeck::TArm, ty: Ty) -> Option<u32> {
    let TPat::Ctor { tag, fields } = &arm.pat else {
        return None;
    };
    // The match's value goes back where it was read from.
    if arm.put_back.is_some() {
        return None;
    }
    let tys = fields.iter().map(|(_, t)| *t);
    let size = crate::layout::size(types, ty, TPat::field_base(*tag), tys);
    (!fields.is_empty() && allocates(types, &arm.body, size)).then_some(size)
}

/// Whether `e` builds a value whose object is `size` bytes.
pub fn allocates(types: &Types, e: &TExpr, size: u32) -> bool {
    if let TExprKind::Alloc { tag, fields, .. } = &e.kind
        && !fields.is_empty()
        && size
            == crate::layout::size(
                types,
                e.ty,
                TPat::field_base(*tag),
                fields.iter().map(|x| x.ty),
            )
    {
        return true;
    }
    let mut found = false;
    for_each_child_ref(e, &mut |c| found |= allocates(types, c, size));
    found
}

struct Pass<'a> {
    /// Locals whose reads may become moves: owners of reference-counted values.
    candidates: &'a [bool],
    /// Which locals the program named: the others are the compiler's own
    /// (what `?` keeps its `Result` in).
    named: &'a [bool],
    /// Which of the compiler's own locals hold only a field of a variable
    /// (an argument such as `b.items`, kept for a call).
    parts: &'a [bool],
    /// Inside a `send` or a `recv`: only the compiler's own locals move.
    /// A variable of the program read there keeps its reference to the end
    /// of its scope, as before these were walked, so that what a program
    /// can see of when a value is let go (a school reports a failed task
    /// once nothing else holds it) is what it was.
    temps_only: std::cell::Cell<bool>,
    /// What is live when the function returns.
    exit: &'a Live,
    /// The function's borrowed locals: among them, the temporaries of the
    /// matches that lend their scrutinee (see [`may_lend`]).
    borrowed: &'a [bool],
    /// Which parameters of each function are borrowed.
    params: &'a [Vec<bool>],
    /// What each function reads of each parameter (see [`param_reads`]).
    param_reads: &'a [Vec<ParamReads>],
    types: &'a Types,
    adts: &'a [crate::typeck::AdtDef],
    /// Set for the `match` that comes next, when it matches on a local
    /// that was just given a field of a struct in a variable (`t = e.kind;
    /// match t`, see [`match_fields`]): the local, the variable, the
    /// field's offset and how many fields the struct has.
    field_of: std::cell::Cell<Option<(u32, u32, u32, u32)>>,
    /// For each `while` being walked, innermost last: what is live after it
    /// (where `break` goes) and at its head (where `continue` goes).
    loops: std::cell::RefCell<Vec<(Live, Live)>>,
}

impl Pass<'_> {
    /// Returns the locals live before `e`, given those live after it. With
    /// `mark`, turns last uses in `e` into moves.
    fn walk(&self, e: &mut TExpr, after: &Live, mark: bool) -> Live {
        let ty = e.ty;
        // A field of a variable (`s.f`, `s.a.b`) that is read again only
        // through other fields, if at all, moves out of it when the
        // variable owns it (`take`, see `Ctx::take_field`): so `var text =
        // so_far.text` leaves `text` the only reference to a unique value,
        // which can then be updated in place. Before the read, the variable
        // is live only through that field. (At the variable's last use, the
        // read takes the variable instead: see below.)
        if let Some((i, path)) = field_path(e)
            && !(mark && path.len() == 1 && managed(self.types, ty) && self.last_use(i, after))
        {
            if mark
                && managed(self.types, ty)
                && self.candidate(i)
                && after.untouched(i, &path)
                && objects(e).all(|o| matches!(self.types.kind(o.ty), TyKind::Adt(..)))
                && let TExprKind::Load { take, .. } = &mut e.kind
            {
                *take = true;
            }
            let mut live = after.clone();
            live.insert_part(i, path);
            return live;
        }
        let returns_managed = managed(self.types, e.ty);
        match &mut e.kind {
            TExprKind::Local(i) => {
                let i = *i;
                if mark && self.last_use(i, after) {
                    e.kind = TExprKind::Move(i);
                }
                with(after, i)
            }
            TExprKind::Move(i) => with(after, *i),
            TExprKind::SetLocal(i, v) => {
                let mut a = after.clone();
                a.remove(i);
                self.walk(v, &a, mark)
            }
            TExprKind::Int(_)
            | TExprKind::Float(_)
            | TExprKind::Char(_)
            | TExprKind::Bool(_)
            | TExprKind::Str(_)
            | TExprKind::Unit
            | TExprKind::Hole(_) => after.clone(),
            // A variable passed to a borrowed parameter is read when the
            // call is made, after every argument: `f(b, g(b))` must not move
            // `b` into `g`, which would drop it before `f` runs.
            TExprKind::Call(callee, xs) => {
                let borrowed = borrowed_params(*callee, self.params, self.types);
                let lent = |k: usize, a: &TExpr| borrowed.get(k) == Some(&true) && var(a).is_some();
                // A lent variable that is let go when the call returns, if
                // nothing after the call reads it again. When the call
                // returns a managed value: that may be a part of what it
                // was lent (`held.unwrap_or(default)`), to be changed in
                // place next. And a variable of the compiler's own that
                // holds an argument which was a field (`count(b.items, x)`
                // lends a reference to the field): nothing else reads it,
                // and while it is held the field cannot be changed in place
                // (`var items = b.items`, then `items.push(x)`). Letting it
                // go frees nothing, as the object holds the field too.
                // A variable passed twice is dropped once.
                let early = |k: usize, a: &TExpr| {
                    lent(k, a)
                        && (returns_managed
                            || var(a).is_some_and(|v| self.parts.get(v as usize) == Some(&true)))
                };
                let mut live = after.clone();
                // Those reads come last, whatever the other arguments are.
                for k in (0..xs.len()).rev() {
                    if early(k, &xs[k]) {
                        live = self.walk(&mut xs[k], &live, mark);
                    }
                }
                // What the callee reads of an argument that is a variable,
                // when it reads only some fields of it (see `param_reads`).
                let only = |k: usize, a: &TExpr| match *callee {
                    Callee::Func(g) if !lent(k, a) && var(a).is_some() => self
                        .param_reads
                        .get(g)
                        .and_then(|r| r.get(k))
                        .and_then(|r| r.as_ref()),
                    _ => None,
                };
                // The other arguments run before, with those held. Another
                // variable lent before another argument stays until it is
                // assigned again or the function returns.
                for k in (0..xs.len()).rev() {
                    if early(k, &xs[k]) {
                        continue;
                    }
                    let mut held = live.clone();
                    xs[..k]
                        .iter()
                        .enumerate()
                        .filter(|(j, a)| lent(*j, a) && !early(*j, a))
                        .filter_map(|(_, a)| var(a))
                        .for_each(|v| held.insert(v));
                    // A variable passed to a parameter the callee reads only
                    // some fields of is live before the call by those
                    // fields, and by itself (`SHELL`): the call still needs
                    // it. A field the callee does not read can move out of it
                    // before (`match e.kind { Add(a, b) => with_kind(e, ..) }`
                    // takes `e.kind`, so `a` and `b` are not shared): the
                    // callee gets the variable with that field empty, and
                    // never looks at it.
                    if let Some(paths) = only(k, &xs[k]) {
                        let i = var(&xs[k]).expect("a variable");
                        if mark
                            && matches!(xs[k].kind, TExprKind::Local(_))
                            && self.last_use(i, &held)
                        {
                            xs[k].kind = TExprKind::Move(i);
                        }
                        held.insert_part(i, vec![SHELL]);
                        for p in paths {
                            held.insert_part(i, p.clone());
                        }
                        live = held;
                        continue;
                    }
                    live = self.walk(&mut xs[k], &held, mark);
                }
                live
            }
            // `len()`, `get(i)` and a scan read a variable without a
            // reference.
            TExprKind::ArrayOp(
                ArrayOp::Len
                | ArrayOp::Get(_)
                | ArrayOp::RawStringRange
                | ArrayOp::JsonUnescape
                | ArrayOp::Scan
                | ArrayOp::SkipSpace
                | ArrayOp::Utf8
                | ArrayOp::JsonPlaces
                | ArrayOp::JsonTape
                | ArrayOp::Word(_),
                xs,
                _,
            ) if matches!(xs[0].kind, TExprKind::Local(_)) => {
                // The array is read after the index: it stays alive while
                // the index is computed (`a.get(f(a))` must not move `a`).
                let a = var(&xs[0]).expect("a variable");
                let live = self.seq(xs[1..].iter_mut(), &with(after, a), mark);
                with(&live, a)
            }
            // A comparison of two strings in variables reads them without
            // a reference (see `compares_borrowed`).
            TExprKind::StrOp(StrOp::Compare, xs) if compares_borrowed(xs) => {
                let mut live = after.clone();
                for x in xs.iter() {
                    if let TExprKind::Local(i) = x.kind {
                        live = with(&live, i);
                    }
                }
                live
            }
            // What is added to bytes is read without a reference. It is
            // copied after the other arguments are evaluated, so it stays
            // alive past them: in `b.concat(b)` the bytes added to are a
            // copy, and `b` is still there to read.
            TExprKind::ArrayOp(op, xs, _)
                if matches!(xs.get(1).map(|x| &x.kind), Some(TExprKind::Local(_)))
                    && appends_from(op, xs).is_some() =>
            {
                let from = var(&xs[1]).expect("a variable");
                let rest = xs.iter_mut().enumerate().filter(|(k, _)| *k != 1);
                let live = self.seq(rest.map(|(_, x)| x), &with(after, from), mark);
                with(&live, from)
            }
            // Where a region ends, a variable made in it is left empty
            // without being read (see `region`): that keeps nothing alive,
            // so an earlier read can still be its last, and move (`e = x` in
            // a loop the region holds, where a reference more would leave
            // `e` shared).
            TExprKind::Bench(BenchOp::Forget, xs)
                if matches!(xs[0].kind, TExprKind::Local(_) | TExprKind::Move(_)) =>
            {
                after.clone()
            }
            // Evaluated left to right. `set`, `push` and `pop` take the
            // array: moved there at its last use, they update it in place.
            TExprKind::ArrayOp(_, xs, _)
            | TExprKind::Alloc { fields: xs, .. }
            | TExprKind::List { items: xs, .. }
            | TExprKind::StrOp(_, xs)
            | TExprKind::Num(_, xs)
            | TExprKind::Bench(_, xs)
            | TExprKind::Mock(_, xs)
            | TExprKind::MakeClosure { captures: xs, .. } => self.seq(xs.iter_mut(), after, mark),
            TExprKind::CallClosure { callee, args, .. } => {
                // A variable called through holds the closure until the call
                // returns (`borrows_callee`): `f(f(x))` must not move `f`
                // into the inner call, which would drop it before the outer
                // one runs.
                let held = match callee.kind {
                    TExprKind::Local(v) if borrows_callee(callee, args) => {
                        let mut read = Live::new();
                        args.iter().for_each(|a| reads(a, &mut read));
                        read.contains(&v).then_some(v)
                    }
                    _ => None,
                };
                let live = match held {
                    Some(v) => self.seq(args.iter_mut(), &with(after, v), mark),
                    None => self.seq(args.iter_mut(), after, mark),
                };
                self.walk(callee, &live, mark)
            }
            TExprKind::Unary(_, x) | TExprKind::ToStr(x) => self.walk(x, after, mark),
            // A field read at the variable's last use takes the variable's
            // reference: codegen reads the field and drops the object, so
            // the field is not shared with an object that is about to go
            // (and `Map { tree: map_insert(self.tree, ..), .. }` updates a
            // unique tree in place).
            TExprKind::Load { obj: x, offset, .. }
                if mark
                    && managed(self.types, ty)
                    && matches!(x.kind, TExprKind::Local(i) if self.last_use(i, after)) =>
            {
                let i = var(x).expect("a variable");
                x.kind = TExprKind::Move(i);
                let mut live = after.clone();
                live.insert_part(i, vec![*offset]);
                live
            }
            // A field read, a length or a look at a task's end borrows a
            // variable without a reference.
            TExprKind::Load { obj: x, .. }
            | TExprKind::StrLen(x)
            | TExprKind::TaskSettle(x)
            | TExprKind::TaskFailure(x) => {
                if let TExprKind::Local(i) = x.kind {
                    with(after, i)
                } else {
                    self.walk(x, after, mark)
                }
            }
            TExprKind::Binary(op, l, r) => {
                use crate::ast::BinOp;
                let r_in = self.walk(r, after, mark);
                if matches!(op, BinOp::And | BinOp::Or) {
                    // `r` runs only sometimes.
                    self.walk(l, &union(&r_in, after), mark)
                } else {
                    self.walk(l, &r_in, mark)
                }
            }
            TExprKind::Block(stmts, tail) => {
                if let ([set], Some(m)) = (stmts.as_slice(), tail.as_deref())
                    && let TExprKind::SetLocal(t, field) = &set.kind
                    && let TExprKind::Match { scrut, .. } = &m.kind
                    && matches!(scrut.kind, TExprKind::Local(s) if s == *t)
                    && let Some((i, path)) = field_path(field)
                    && let [offset] = path[..]
                    && let TExprKind::Load { obj, .. } = &field.kind
                    && let TyKind::Adt(id, _) = self.types.kind(obj.ty)
                    && let Some(crate::typeck::AdtDef {
                        kind: crate::typeck::AdtKind::Struct { fields },
                        ..
                    }) = self.adts.get(*id)
                {
                    self.field_of
                        .set(Some((*t, i, offset, fields.len() as u32)));
                }
                let mut live = match tail {
                    Some(t) => self.walk(t, after, mark),
                    None => after.clone(),
                };
                for st in stmts.iter_mut().rev() {
                    live = self.walk(st, &live, mark);
                }
                live
            }
            TExprKind::If(c, t, els) => {
                let t_in = self.walk(t, after, mark);
                let e_in = match els {
                    Some(x) => self.walk(x, after, mark),
                    None => after.clone(),
                };
                self.walk(c, &union(&t_in, &e_in), mark)
            }
            TExprKind::While(cond, body) => {
                // The live set at the loop's head is a fixpoint: what the
                // condition needs, given that the body may run again.
                // `break` leads to what follows the loop, and `continue` to
                // its head.
                let mut head = Live::new();
                loop {
                    self.loops.borrow_mut().push((after.clone(), head.clone()));
                    let b = self.walk(body, &head, false);
                    self.loops.borrow_mut().pop();
                    let next = self.walk(cond, &union(after, &b), false);
                    if next == head {
                        break;
                    }
                    head = union(&head, &next);
                }
                if mark {
                    self.loops.borrow_mut().push((after.clone(), head.clone()));
                    let b = self.walk(body, &head, true);
                    self.loops.borrow_mut().pop();
                    self.walk(cond, &union(after, &b), true);
                }
                head
            }
            TExprKind::Match {
                scrut, local, arms, ..
            } => {
                let from = self.field_of.take();
                // A failed pattern or guard falls through to the next arm.
                let mut next = Live::new();
                let mut entry = Vec::with_capacity(arms.len());
                // What each arm's body reads, for `put_back` below.
                let mut bodies = Vec::new();
                for arm in arms.iter_mut().rev() {
                    let body = self.walk(&mut arm.body, after, mark);
                    if from.is_some() {
                        bodies.push(body.clone());
                    }
                    let mut live = match &mut arm.guard {
                        Some(g) => self.walk(g, &union(&body, &next), mark),
                        None => body,
                    };
                    kill_binds(&arm.pat, &mut live);
                    next = union(&live, &next);
                    entry.push(live);
                }
                entry.reverse();
                bodies.reverse();
                next.remove(local);
                // A match that lends its scrutinee reads it without taking
                // its reference: the variable keeps it.
                if let TExprKind::Local(v) = scrut.kind
                    && borrows_scrutinee(self.types, scrut, *local, arms, self.borrowed)
                {
                    next.insert(v);
                    return next;
                }
                // `t = e.kind; match t`, where some arms read `e` whole
                // again (`ELocal(_) => e`) and the others do not: those arms
                // put the match's value back in `e.kind` (`put_back`), so
                // that before the match `e` is read only through its other
                // fields, and the field can move out of it for the arms that
                // take it apart. The value goes back once the arm is sure
                // to run, after its guard, so a guard that reads `e` keeps
                // it whole.
                if let Some((t, i, offset, n)) = from
                    && matches!(scrut.kind, TExprKind::Local(s) if s == t)
                    && self.candidate(i)
                {
                    let back: Vec<bool> = arms
                        .iter()
                        .zip(&bodies)
                        .map(|(a, b)| {
                            a.guard.as_ref().is_none_or(|g| !names(g, i))
                                && !b.untouched(i, &[offset])
                        })
                        .collect();
                    // What is live as each arm starts, with those arms
                    // reading `e` by its other fields, and by itself. (A
                    // guard is walked again without marking: it was marked
                    // with more live after it, which moves no less safely.)
                    let mut again = Live::new();
                    let mut entries = Vec::with_capacity(arms.len());
                    for ((arm, body), b) in arms.iter_mut().zip(&bodies).zip(&back).rev() {
                        let mut live = body.clone();
                        if *b {
                            live.remove(&i);
                            live.insert_part(i, vec![SHELL]);
                            for k in (0..n).map(|k| crate::typeck::SLOT * k) {
                                if k != offset {
                                    live.insert_part(i, vec![k]);
                                }
                            }
                        }
                        if let Some(g) = &mut arm.guard {
                            live = self.walk(g, &union(&live, &again), false);
                        }
                        kill_binds(&arm.pat, &mut live);
                        again = union(&live, &again);
                        entries.push(live);
                    }
                    entries.reverse();
                    if back.iter().any(|b| *b) && again.untouched(i, &[offset]) {
                        if mark {
                            for (arm, b) in arms.iter_mut().zip(&back) {
                                if *b {
                                    arm.put_back = Some((i, offset));
                                }
                            }
                        }
                        entry = entries;
                        next = again;
                        next.remove(local);
                    }
                }
                // A variable matched on that only some arms read again (in
                // a loop, `match rest { Cons(x, t) => rest = t, Nil => ... }`)
                // moves into the match, so that the others own the scrutinee
                // and can take it apart or reuse it; the arms that read it
                // give it a reference back.
                if mark
                    && let TExprKind::Local(v) = scrut.kind
                    && self.candidate(v)
                    && next.contains(&v)
                    && entry.iter().any(|l| !l.contains(&v))
                {
                    scrut.kind = TExprKind::Move(v);
                    for (arm, live) in arms.iter_mut().zip(&entry) {
                        if live.contains(&v) {
                            arm.restore = Some(v);
                        }
                    }
                    return next;
                }
                self.walk(scrut, &next, mark)
            }
            TExprKind::Return(v) => match v {
                Some(v) => self.walk(v, self.exit, mark),
                None => self.exit.clone(),
            },
            TExprKind::School { body, deadline, .. } => {
                let live = self.walk(body, after, mark);
                match deadline {
                    Some(d) => self.walk(&mut d.at, &live, mark),
                    None => live,
                }
            }
            // Inside a loop this pass walks (`while`); in a channel's `for`,
            // whose body it does not walk, these are not reached.
            TExprKind::Break => self.loops.borrow().last().expect("a loop").0.clone(),
            TExprKind::Continue => self.loops.borrow().last().expect("a loop").1.clone(),
            // A `send` takes its channel and then its value, and owns both,
            // as a call owns its arguments; a `recv` takes its channel. So
            // the last use of a local of the compiler's in them is a move
            // (see `temps_only`): in `back.send(ping.recv()? + 1)` the
            // `Result` that `?` takes apart moves into its `match`, which
            // can then take it without its cell. The `Err` of a cancelled
            // one is made on one way out only, so nothing in it moves.
            TExprKind::Send {
                chan,
                value,
                cancel,
                ..
            } => {
                let mut live = after.clone();
                reads(&cancel.err, &mut live);
                let outer = self.temps_only.replace(true);
                let live = self.seq([&mut **chan, &mut **value].into_iter(), &live, mark);
                self.temps_only.set(outer);
                live
            }
            TExprKind::Recv { chan, cancel, .. } => {
                let mut live = after.clone();
                reads(&cancel.err, &mut live);
                let outer = self.temps_only.replace(true);
                let live = self.walk(chan, &live, mark);
                self.temps_only.set(outer);
                live
            }
            // Everything else (tasks, select, a channel's `for`, assertions)
            // keeps every variable it reads, and nothing inside it becomes a
            // move.
            _ => {
                let mut live = after.clone();
                reads(e, &mut live);
                live
            }
        }
    }

    /// Whether a read of variable `i` is its last, and can take its reference.
    fn last_use(&self, i: u32, after: &Live) -> bool {
        self.candidate(i) && !after.contains(&i)
    }

    /// Whether a read of variable `i` may become a move here.
    fn candidate(&self, i: u32) -> bool {
        self.candidates.get(i as usize) == Some(&true)
            && !(self.temps_only.get() && self.named.get(i as usize) == Some(&true))
    }

    /// Expressions evaluated in order.
    fn seq<'e>(
        &self,
        xs: impl DoubleEndedIterator<Item = &'e mut TExpr>,
        after: &Live,
        mark: bool,
    ) -> Live {
        let mut live = after.clone();
        for x in xs.rev() {
            live = self.walk(x, &live, mark);
        }
        live
    }
}

fn with(live: &Live, i: u32) -> Live {
    let mut l = live.clone();
    l.insert(i);
    l
}

fn union(a: &Live, b: &Live) -> Live {
    let mut l = a.clone();
    l.extend(b);
    l
}

fn kill_binds(p: &TPat, live: &mut Live) {
    match p {
        TPat::Bind(l) => {
            live.remove(l);
        }
        TPat::Ctor { fields, .. } => fields.iter().for_each(|(p, _)| kill_binds(p, live)),
        _ => {}
    }
}

/// The variable and the path of field offsets a field read reads, if it is
/// a field of a variable or of its fields (`s.a.b` is `s` and `[a, b]`).
fn field_path(e: &TExpr) -> Option<(u32, Vec<u32>)> {
    let mut path = Vec::new();
    let mut at = e;
    while let TExprKind::Load { obj, offset, .. } = &at.kind {
        path.push(*offset);
        at = obj;
    }
    let TExprKind::Local(i) = at.kind else {
        return None;
    };
    path.reverse();
    (!path.is_empty()).then_some((i, path))
}

/// The objects a field read goes through: for `s.a.b`, `s.a` and `s`.
fn objects(e: &TExpr) -> impl Iterator<Item = &TExpr> {
    std::iter::successors(Some(e), |x| match &x.kind {
        TExprKind::Load { obj, .. } => Some(obj),
        _ => None,
    })
    .skip(1)
}

/// The variable at the bottom of a field read (`s` of `s.a.b`).
fn field_root(e: &TExpr) -> Option<u32> {
    field_path(e).map(|(i, _)| i)
}

/// Adds every variable `e` reads to `live`.
fn reads(e: &TExpr, live: &mut Live) {
    if let TExprKind::Local(i) | TExprKind::Move(i) = e.kind {
        live.insert(i);
    }
    for_each_child_ref(e, &mut |c| reads(c, live));
}
