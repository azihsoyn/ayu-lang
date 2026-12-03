//! Reference-counting optimizations in the style of Perceus (Koka).
//!
//! Codegen adds a reference whenever a variable is read and drops what a
//! function's variables own when it returns. This pass finds the reads after
//! which a variable is never read again (its last uses) and turns them into
//! moves: the read takes the variable's reference instead of adding one, and
//! leaves the variable empty, so nothing is dropped for it at the end. Each
//! move saves an increment and a decrement, and the value's count drops
//! earlier.
//!
//! Then, a `match` with an arm that takes a constructor apart and builds a
//! value of the same size gets a reuse local: when the scrutinee is uniquely
//! owned, codegen keeps its memory for the new value instead of freeing it
//! and allocating again (functional but in place).

use std::collections::HashSet;

use crate::codegen::{managed, owners};
use crate::typeck::{TExpr, TExprKind, TPat, TProgram, for_each_child_ref};

type Live = HashSet<u32>;

/// Turns last uses into moves in every function of the program.
pub fn optimize(prog: &mut TProgram) {
    let types = &prog.types;
    for f in &mut prog.funcs {
        let owners = owners(f);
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
        // `ensures` clauses run when the function returns and may read any
        // variable, so those stay live to the end.
        let mut exit = Live::new();
        for (_, c) in &f.ensures {
            reads(c, &mut exit);
        }
        if let Some(r) = f.result_local {
            exit.insert(r);
        }
        let pass = Pass {
            candidates: &candidates,
            exit: &exit,
        };
        pass.walk(&mut f.body, &exit, true);
        let mut next = (f.params.len() + f.locals.len()) as u32;
        let mut added = 0;
        add_reuse(&mut f.body, &mut next, &mut added);
        f.locals
            .extend(std::iter::repeat_n(crate::types::Types::BOOL, added));
    }
}

/// Gives each `match` that can reuse its scrutinee a reuse local.
fn add_reuse(e: &mut TExpr, next: &mut u32, added: &mut usize) {
    if let TExprKind::Match { arms, reuse, .. } = &mut e.kind
        && arms.iter().any(|a| reuse_size(a).is_some())
    {
        *reuse = Some(*next);
        *next += 1;
        *added += 1;
    }
    crate::typeck::for_each_child(e, &mut |c| add_reuse(c, next, added));
}

/// The number of fields of the constructor an arm takes apart, if its body
/// builds a constructor value with as many (the same size of object).
pub fn reuse_size(arm: &crate::typeck::TArm) -> Option<usize> {
    let TPat::Ctor { fields, .. } = &arm.pat else {
        return None;
    };
    let n = fields.len();
    allocates(&arm.body, n).then_some(n)
}

/// Whether `e` builds a constructor value with `n` fields.
pub fn allocates(e: &TExpr, n: usize) -> bool {
    if let TExprKind::Alloc {
        tag: Some(_),
        fields,
        ..
    } = &e.kind
        && fields.len() == n
    {
        return true;
    }
    let mut found = false;
    for_each_child_ref(e, &mut |c| found |= allocates(c, n));
    found
}

struct Pass<'a> {
    /// Locals whose reads may become moves: owners of reference-counted values.
    candidates: &'a [bool],
    /// What is live when the function returns.
    exit: &'a Live,
}

impl Pass<'_> {
    /// Returns the locals live before `e`, given those live after it. With
    /// `mark`, turns last uses in `e` into moves.
    fn walk(&self, e: &mut TExpr, after: &Live, mark: bool) -> Live {
        match &mut e.kind {
            TExprKind::Local(i) => {
                let i = *i;
                if mark && self.candidates.get(i as usize) == Some(&true) && !after.contains(&i) {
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
            // Evaluated left to right.
            TExprKind::Call(_, xs)
            | TExprKind::Alloc { fields: xs, .. }
            | TExprKind::StrOp(_, xs)
            | TExprKind::Num(_, xs)
            | TExprKind::MakeClosure { captures: xs, .. } => self.seq(xs.iter_mut(), after, mark),
            TExprKind::CallClosure { callee, args, .. } => {
                let live = self.seq(args.iter_mut(), after, mark);
                self.walk(callee, &live, mark)
            }
            TExprKind::Unary(_, x) | TExprKind::ToStr(x) => self.walk(x, after, mark),
            // A field read or a length borrows a variable without a reference.
            TExprKind::Load { obj: x, .. } | TExprKind::StrLen(x) => {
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
                let mut head = Live::new();
                loop {
                    let b = self.walk(body, &head, false);
                    let next = self.walk(cond, &union(after, &b), false);
                    if next == head {
                        break;
                    }
                    head = union(&head, &next);
                }
                if mark {
                    let b = self.walk(body, &head, true);
                    self.walk(cond, &union(after, &b), true);
                }
                head
            }
            TExprKind::Match {
                scrut, local, arms, ..
            } => {
                // A failed pattern or guard falls through to the next arm.
                let mut next = Live::new();
                for arm in arms.iter_mut().rev() {
                    let body = self.walk(&mut arm.body, after, mark);
                    let mut live = match &mut arm.guard {
                        Some(g) => self.walk(g, &union(&body, &next), mark),
                        None => body,
                    };
                    kill_binds(&arm.pat, &mut live);
                    next = union(&live, &next);
                }
                next.remove(local);
                self.walk(scrut, &next, mark)
            }
            TExprKind::Return(v) => match v {
                Some(v) => self.walk(v, self.exit, mark),
                None => self.exit.clone(),
            },
            TExprKind::School { body, .. } => self.walk(body, after, mark),
            // Everything else (channels, tasks, select, assertions) keeps
            // every variable it reads, and nothing inside it becomes a move.
            _ => {
                let mut live = after.clone();
                reads(e, &mut live);
                live
            }
        }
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
    a.union(b).copied().collect()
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

/// Adds every variable `e` reads to `live`.
fn reads(e: &TExpr, live: &mut Live) {
    if let TExprKind::Local(i) | TExprKind::Move(i) = e.kind {
        live.insert(i);
    }
    for_each_child_ref(e, &mut |c| reads(c, live));
}
