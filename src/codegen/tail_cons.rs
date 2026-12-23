//! Functions whose last act is their own call, as loops that take no stack.
//!
//! ```text
//! fn sum(xs, acc) = match xs {
//!   Nil => acc
//!   Cons(x, rest) => sum(rest, acc + x)
//! }
//! ```
//!
//! The call is a jump to the start of the function: nothing is left to do
//! after it. And so is one that a list is built around, front to back:
//!
//! ```text
//! fn map(xs, f) = match xs {
//!   Nil => Nil
//!   Cons(x, rest) => Cons(f(x), map(rest, f))
//! }
//! ```
//!
//! The call is the last field of the last thing the function does, so the
//! cell can be made before the call: with that field left empty, which the
//! next round fills. The function becomes a loop that keeps the address of
//! the empty field ("tail recursion modulo cons"; OCaml has it as
//! `[@tail_mod_cons]`, and Koka does it unasked, "Tail Recursion Modulo
//! Context", Leijen and Lorenzen, POPL 2023).
//!
//! Nothing outside code generation knows of the empty field: no other value
//! holds the cell until the function returns, and to the verifier and to
//! [`crate::perceus`] the function is the recursive one that was written.
//!
//! Not for `ayu why`, which shows every call, nor for a function with a
//! contract checked at run time, which is checked at each call. With trace
//! points the rounds are one span, the first call's: what `ayu build` makes
//! has them, and must take a list as long as what `ayu run` makes does.
//!
//! The order of effects is the same. A constructor's cell is allocated
//! before its fields are evaluated, first to last, so all that moves is the
//! writing of the last field.

use super::*;

/// The locals of such a function's loop.
#[derive(Clone, Copy)]
pub(super) struct ConsLoop<'a> {
    /// The function.
    me: usize,
    /// Which locals the next round may be lent (see [`lent`]).
    lent: &'a [bool],
    /// Whether it builds a value around the call; if not, `head`, `hole` and
    /// `value` are not used.
    builds: bool,
    /// The value to return: the first cell.
    head: u32,
    /// The address of the field to fill, or 0 before the first cell.
    hole: u32,
    /// What fills it.
    value: u32,
    /// The depth of the loop's label.
    depth: u32,
}

/// How many i32 locals it takes.
pub(super) const CONS_LOCALS: u32 = 3;

impl<'a> ConsLoop<'a> {
    pub(super) fn new(me: usize, lent: &'a [bool], builds: bool, first: u32) -> Self {
        ConsLoop {
            me,
            lent,
            builds,
            head: first,
            hole: first + 1,
            value: first + 2,
            depth: 0,
        }
    }
}

/// Whether function `me` is to become a loop: somewhere the last thing it
/// does is its own call (`Some(false)`), or to build a value around it
/// (`Some(true)`). `lent` is what [`lent`] gives, `called` are the closures it
/// is compiled for, and `unboxed` says that it returns its value without the
/// cell, in which nothing can be left open.
pub(super) fn goes_round(
    types: &Types,
    f: &TFunc,
    me: usize,
    lent: &[bool],
    called: &[(u32, u32, usize)],
    unboxed: bool,
) -> Option<bool> {
    if !f.requires.is_empty()
        || !f.ensures.is_empty()
        || f.closure
        || f.test.is_some()
        || f.import.is_some()
    {
        return None;
    }
    let cells = !unboxed && !types.is_word(f.ret);
    let is_jump = |e: &TExpr| jumps(f, me, lent, called, e);
    let (mut round, mut builds) = (false, false);
    let mut look = |e: &TExpr| {
        round |= is_jump(e);
        builds |= cells && opens(e, &is_jump);
    };
    tails(&f.body, &mut look);
    // `return Cons(x, f(rest))`.
    each(&f.body, &mut |e| {
        if let TExprKind::Return(Some(v)) = &e.kind {
            tails(v, &mut look);
        }
    });
    (round || builds).then_some(builds)
}

fn each<'a>(e: &'a TExpr, f: &mut dyn FnMut(&'a TExpr)) {
    f(e);
    for_each_child_ref(e, &mut |c| each(c, f));
}

/// Calls `f` with each expression whose value is `e`'s.
fn tails<'a>(e: &'a TExpr, f: &mut dyn FnMut(&'a TExpr)) {
    match &e.kind {
        TExprKind::Block(_, Some(t)) => tails(t, f),
        TExprKind::If(_, then, Some(els)) => {
            tails(then, f);
            tails(els, f);
        }
        // (Nothing comes after it, and it gives nothing.)
        TExprKind::If(_, then, None) => tails(then, f),
        TExprKind::Binary(BinOp::And | BinOp::Or, _, last) => tails(last, f),
        TExprKind::Match { arms, .. } => {
            for a in arms {
                tails(&a.body, f);
            }
        }
        _ => f(e),
    }
}

/// Whether `e` is one of several expressions, or a block's last.
fn branches(e: &TExpr) -> bool {
    matches!(
        e.kind,
        TExprKind::Block(_, Some(_)) | TExprKind::If(_, _, Some(_)) | TExprKind::Match { .. }
    )
}

/// Which locals hold what the caller lent, or a part of it, whatever way
/// they were given it: that is there until the function returns. Not every
/// borrowed local is one: a `match` on a variable that the function owns
/// lends its parts too (`perceus::may_lend`), and they go with the variable.
///
/// A borrowed parameter is one. Any other borrowed local is, if everything
/// it is ever given comes from one: what a `match` on one binds, and what is
/// read from one through fields and elements (`perceus::borrowed_source`).
pub(super) fn lent(f: &TFunc) -> Vec<bool> {
    let mut lent = f.borrowed.clone();
    if lent.is_empty() {
        return lent;
    }
    loop {
        let mut given = vec![false; lent.len()];
        let mut other = vec![false; lent.len()];
        let mut gives = |i: u32, ok: bool| {
            if let Some(g) = given.get_mut(i as usize) {
                *g = true;
                other[i as usize] |= !ok;
            }
        };
        each(&f.body, &mut |e| match &e.kind {
            TExprKind::SetLocal(i, v) => gives(*i, crate::perceus::borrowed_source(v, &lent)),
            TExprKind::Match {
                scrut, local, arms, ..
            } => {
                let ok = matches!(scrut.kind, TExprKind::Local(w) if lent.get(w as usize) == Some(&true));
                gives(*local, ok);
                for a in arms {
                    pattern_locals(&a.pat, &mut |i| gives(i, ok));
                }
            }
            _ => {}
        });
        let mut changed = false;
        for i in 0..lent.len() {
            let keeps = !other[i] && (given[i] || i < f.params.len());
            changed |= lent[i] && !keeps;
            lent[i] &= keeps;
        }
        if !changed {
            return lent;
        }
    }
}

fn pattern_locals(p: &TPat, f: &mut dyn FnMut(u32)) {
    let mut bound = Vec::new();
    crate::why::pattern_binds(p, &mut bound);
    bound.into_iter().for_each(f);
}

/// Whether `e` is a call of the function itself that can be a jump to its
/// start.
fn jumps(f: &TFunc, me: usize, lent: &[bool], called: &[(u32, u32, usize)], e: &TExpr) -> bool {
    let TExprKind::Call(Callee::Func(g), args) = &e.kind else {
        return false;
    };
    let borrowed = |i: u32| f.borrowed.get(i as usize) == Some(&true);
    *g == me
        && args.iter().enumerate().all(|(k, a)| {
            let variable = match a.kind {
                TExprKind::Local(i) | TExprKind::Move(i) => Some(i),
                _ => None,
            };
            // What this function lends to a call it drops after it. There is
            // no "after" here, so it must be the caller's.
            (!borrowed(k as u32) || variable.is_some_and(|i| lent.get(i as usize) == Some(&true)))
                // Compiled for a closure: the next round calls the same one.
                && (called.iter().all(|c| c.0 != k as u32) || variable == Some(k as u32))
        })
}

/// Whether `e` is a constructor whose last field can be filled later: its
/// value is, in some case, what the function itself returns. A `return` in
/// that field would leave without the cell, which by then is in the list.
fn opens(e: &TExpr, is_jump: &dyn Fn(&TExpr) -> bool) -> bool {
    let TExprKind::Alloc { fields, .. } = &e.kind else {
        return false;
    };
    let Some(last) = fields.last().filter(|l| l.ty == e.ty) else {
        return false;
    };
    let (mut found, mut leaves) = (false, false);
    tails(last, &mut |t| found |= is_jump(t) || opens(t, is_jump));
    if found {
        each(last, &mut |x| {
            leaves |= matches!(
                x.kind,
                TExprKind::Return(_) | TExprKind::Break | TExprKind::Continue
            );
        });
    }
    found && !leaves
}

impl Ctx<'_> {
    /// The body of a function that [`goes_round`]: every way through it
    /// ends in a `return` or a jump to its start.
    pub(super) fn cons_function(
        &self,
        s: &mut InstructionSink<'_>,
        at: ConsLoop<'_>,
        body: &TExpr,
    ) {
        s.loop_(BlockType::Empty);
        self.labels.open(1);
        let ctx = Ctx {
            cons: Some(ConsLoop {
                depth: self.labels.depth.get(),
                ..at
            }),
            ..*self
        };
        ctx.cons_tail(s, body);
        s.end();
        self.labels.close(1);
        s.unreachable();
    }

    /// Emits `e`, whose value the function returns, and goes: back to the
    /// start where `e` is the function's own call, or out.
    pub(super) fn cons_tail(&self, s: &mut InstructionSink<'_>, e: &TExpr) {
        self.marked(s, e.span, |s| self.cons_tail_inner(s, e));
    }

    fn cons_tail_inner(&self, s: &mut InstructionSink<'_>, e: &TExpr) {
        let at = self.cons.expect("in a function that builds forward");
        let f = &self.funcs[at.me];
        let is_jump = |e: &TExpr| jumps(f, at.me, at.lent, self.called, e);
        let mut goes_on = false;
        tails(e, &mut |t| {
            goes_on |= is_jump(t) || at.builds && opens(t, &is_jump);
        });
        // One that returns without the cell takes every way out apart.
        let goes_on = goes_on || self.ret_unboxed && branches(e);
        match &e.kind {
            TExprKind::If(_, then, Some(els)) if goes_on && self.decided(e).is_some() => {
                self.cons_tail(
                    s,
                    if self.decided(e) == Some(true) {
                        then
                    } else {
                        els
                    },
                );
            }
            TExprKind::Block(stmts, Some(t)) if goes_on => self.block(s, stmts, Some(t), true),
            TExprKind::If(cond, then, Some(els)) if goes_on => {
                self.expr(s, cond);
                s.if_(BlockType::Empty);
                self.labels.open(1);
                self.cons_tail(s, then);
                s.else_();
                self.cons_tail(s, els);
                s.end();
                self.labels.close(1);
            }
            TExprKind::If(cond, then, None) if goes_on => {
                self.expr(s, cond);
                s.if_(BlockType::Empty);
                self.labels.open(1);
                self.cons_tail(s, then);
                s.end();
                self.labels.close(1);
                self.leave(s);
            }
            TExprKind::Binary(op @ (BinOp::And | BinOp::Or), first, last) if goes_on => {
                self.expr(s, first);
                if *op == BinOp::Or {
                    s.i32_eqz();
                }
                s.if_(BlockType::Empty);
                self.labels.open(1);
                self.cons_tail(s, last);
                s.end();
                self.labels.close(1);
                s.i32_const(i32::from(*op == BinOp::Or));
                self.leave(s);
            }
            TExprKind::Match { .. } if goes_on => self.match_expr(s, e, None, true),
            TExprKind::Call(_, args) if goes_on => self.cons_jump(s, at, args),
            TExprKind::Alloc { tag, fields, .. } if goes_on => {
                self.cell(s, e, true);
                s.local_set(at.value);
                self.cons_fill(s, at);
                let header = if tag.is_some() { ENUM_HEADER } else { 0 };
                s.local_get(at.value)
                    .i32_const(crate::layout::place(
                        self.types,
                        e.ty,
                        header,
                        fields.iter().map(|x| x.ty),
                        fields.len() - 1,
                    ) as i32)
                    .i32_add()
                    .local_set(at.hole);
                self.cons_tail(s, fields.last().expect("a field"));
            }
            // It does not come back: a `return`, a failure.
            _ if e.ty == Types::NEVER => self.expr(s, e),
            _ if at.builds => {
                self.expr(s, e);
                s.local_set(at.value);
                self.cons_fill(s, at);
                s.local_get(at.head);
                self.leave(s);
            }
            _ if self.ret_unboxed => {
                let out = Ctx {
                    cons: None,
                    ..*self
                };
                out.tail(s, e);
            }
            _ => {
                self.expr(s, e);
                self.leave(s);
            }
        }
        s.unreachable();
    }

    /// Returns what is on the stack.
    fn leave(&self, s: &mut InstructionSink<'_>) {
        self.drop_owners(s);
        self.log_leave(s);
        self.trace_point(s, false);
        s.return_();
    }

    /// Puts the value in the empty field, or makes it the first.
    fn cons_fill(&self, s: &mut InstructionSink<'_>, at: ConsLoop<'_>) {
        s.local_get(at.hole).if_(BlockType::Empty);
        s.local_get(at.hole)
            .local_get(at.value)
            .i32_store(mem(0, 2));
        s.else_();
        s.local_get(at.value).local_set(at.head);
        s.end();
    }

    /// The function's own call as a jump: the arguments, then what the
    /// variables own is dropped as at a return, then the next round starts
    /// with the variables empty, as a call's do.
    fn cons_jump(&self, s: &mut InstructionSink<'_>, at: ConsLoop<'_>, args: &[TExpr]) {
        self.remark(Remark::Loop);
        for (k, a) in args.iter().enumerate() {
            match a.kind {
                TExprKind::Local(i) if self.borrowed.get(k) == Some(&true) => {
                    s.local_get(self.local(i));
                }
                _ => self.expr(s, a),
            }
        }
        self.drop_owners(s);
        for (k, a) in args.iter().enumerate().rev() {
            if self.vt(a.ty).is_some() {
                s.local_set(self.local(k as u32));
            }
        }
        for &token in self.reuse_locals {
            s.i32_const(0).local_set(self.local(token));
        }
        for i in self.params.len()..self.owners.len() {
            let ty = self.local_ty(i as u32);
            if self.owners[i] && self.managed(ty) {
                self.empty(s, ty);
                s.local_set(self.local(i as u32));
            }
        }
        s.br(self.labels.to(at.depth));
    }
}
