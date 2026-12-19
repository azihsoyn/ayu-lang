//! In code generation: the arms of a `match` on a variant that nothing the
//! program runs ever builds are left out.
//!
//! A standard package handles every variant of its own enums, so a page
//! that never listens to its address still has, in `std/browser`'s `hears`,
//! the arm for `Address`, and through it all of `std/url`'s parser: about
//! 9 KB of a module whose functions nothing else calls. A value of a variant
//! exists only where an `Alloc` (or a `List`) builds it, so an arm for one
//! that no function the program can run builds never runs either. Its body
//! becomes [`TExprKind::Unreachable`], so nothing in it is reached, and
//! code generation leaves out what only it called.
//!
//! What can run is found as [`crate::codegen::reachable`] finds it, from
//! the exports and tests through calls, spawns and closures, but an arm for
//! a variant not yet built is walked only once something that can run
//! builds it. The variants are those of the standard packages' enums
//! (`std/...`): the prelude's `Option`, `Result` and `Ordering` are also
//! made by the compiler's own code, not only by an `Alloc` in the tree,
//! and a program's own types are as it wrote them.

use crate::typeck::{Callee, TExpr, TExprKind, TPat, TProgram, for_each_child, for_each_child_ref};
use crate::types::TyKind;
use std::collections::{HashMap, HashSet};

/// A variant: its enum's index in `adts`, and its tag.
type Variant = (usize, i32);

/// The program with the arms that cannot run left out, for code
/// generation alone, or `None` if it has none. The checked program stays as
/// it was: the linter, the language server and the other tools read what
/// was written, where a variable read only in such an arm is still read.
pub fn removed(program: &TProgram) -> Option<TProgram> {
    let dead = dead_variants(program);
    if dead.is_empty() {
        return None;
    }
    let mut pruned = program.clone();
    let types = &pruned.types;
    for f in &mut pruned.funcs {
        clear(&mut f.body, types, &dead);
    }
    Some(pruned)
}

/// Whether an enum's variants are followed: a standard package's.
fn followed(program: &TProgram, adt: usize) -> bool {
    program.adts[adt].name.starts_with("std/")
}

/// The variant `e` builds, if it is a followed enum's.
fn built(program: &TProgram, e: &TExpr) -> Vec<Variant> {
    let adt = match program.types.kind(e.ty) {
        TyKind::Adt(a, _) if followed(program, *a) => *a,
        _ => return Vec::new(),
    };
    match &e.kind {
        TExprKind::Alloc { tag: Some(t), .. } => vec![(adt, *t)],
        TExprKind::List { cons, nil, .. } => vec![(adt, *cons), (adt, *nil)],
        _ => Vec::new(),
    }
}

/// The variant an arm of a `match` on `scrut` is for, if it is a followed
/// enum's and the arm is for one variant.
fn arm_variant(program: &TProgram, scrut: &TExpr, pat: &TPat) -> Option<Variant> {
    let TPat::Ctor { tag: Some(t), .. } = pat else {
        return None;
    };
    match program.types.kind(scrut.ty) {
        TyKind::Adt(a, _) if followed(program, *a) => Some((*a, *t)),
        _ => None,
    }
}

/// The followed variants that nothing that can run builds.
fn dead_variants(program: &TProgram) -> HashSet<Variant> {
    struct Walk<'a> {
        program: &'a TProgram,
        live: Vec<bool>,
        work: Vec<usize>,
        built: HashSet<Variant>,
        /// The arms waiting for their variant to be built.
        waiting: HashMap<Variant, Vec<&'a TExpr>>,
        /// Arms whose variant was just built, to walk.
        ready: Vec<&'a TExpr>,
    }
    impl<'a> Walk<'a> {
        fn expr(&mut self, e: &'a TExpr) {
            for v in built(self.program, e) {
                if self.built.insert(v)
                    && let Some(arms) = self.waiting.remove(&v)
                {
                    self.ready.extend(arms);
                }
            }
            match &e.kind {
                TExprKind::Call(Callee::Func(i), _)
                | TExprKind::Spawn {
                    callee: Callee::Func(i),
                    ..
                } => self.reach(*i),
                TExprKind::MakeClosure { func, .. } => self.reach(*func),
                TExprKind::Match { scrut, arms, .. } => {
                    self.expr(scrut);
                    for arm in arms {
                        match arm_variant(self.program, scrut, &arm.pat) {
                            Some(v) if !self.built.contains(&v) => {
                                let waiting = self.waiting.entry(v).or_default();
                                waiting.extend(arm.guard.as_ref());
                                waiting.push(&arm.body);
                            }
                            _ => {
                                if let Some(g) = &arm.guard {
                                    self.expr(g);
                                }
                                self.expr(&arm.body);
                            }
                        }
                    }
                    return;
                }
                _ => {}
            }
            for_each_child_ref(e, &mut |c| self.expr(c));
        }

        fn reach(&mut self, i: usize) {
            if !self.live[i] {
                self.live[i] = true;
                self.work.push(i);
            }
        }
    }
    let funcs = &program.funcs;
    let mut walk = Walk {
        program,
        live: vec![false; funcs.len()],
        work: Vec::new(),
        built: HashSet::new(),
        waiting: HashMap::new(),
        ready: Vec::new(),
    };
    for (i, f) in funcs.iter().enumerate() {
        if f.export || f.ready || f.test.is_some() || f.case_of.is_some() {
            walk.reach(i);
        }
    }
    loop {
        if let Some(e) = walk.ready.pop() {
            walk.expr(e);
        } else if let Some(i) = walk.work.pop() {
            let f = &funcs[i];
            walk.expr(&f.body);
            for (_, c) in f.requires.iter().chain(&f.ensures) {
                walk.expr(c);
            }
        } else {
            break;
        }
    }
    walk.waiting.into_keys().collect()
}

/// Makes the arms in `e` for a variant of `dead` unreachable.
fn clear(e: &mut TExpr, types: &crate::types::Types, dead: &HashSet<Variant>) {
    if let TExprKind::Match { scrut, arms, .. } = &mut e.kind {
        let adt = match types.kind(scrut.ty) {
            TyKind::Adt(a, _) => Some(*a),
            _ => None,
        };
        for arm in arms.iter_mut() {
            if let (Some(a), TPat::Ctor { tag: Some(t), .. }) = (adt, &arm.pat)
                && dead.contains(&(a, *t))
                && !matches!(arm.body.kind, TExprKind::Unreachable)
            {
                arm.guard = None;
                arm.body.kind = TExprKind::Unreachable;
            }
        }
    }
    for_each_child(e, &mut |c| clear(c, types, dead));
}
