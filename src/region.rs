//! Regions the compiler chooses: a statement that makes a tree (a call
//! that returns a recursive type, such as `json.parse(text)`), reads it and
//! lets it go is run in a region. What is made in the region is given back
//! at its end all at once, instead of object by object.
//!
//! The program cannot tell: nothing made in a region is used after it, and
//! nothing made before it is let go of or kept in it. A range of statements
//! is run in a region only when that can be seen:
//!
//! - every variable it gives a value that is read after it holds no
//!   reference (an `Int`, a `Bool`, ...), and no variable read after it
//!   that holds one is given a value in it;
//! - a value made before it is only lent in it, to a function that keeps
//!   no reference to it ([`keeps`]), or read for what holds no reference;
//!   it is let go of after the region ends, never in it;
//! - it does not leave early (`return`, `break`, `continue`), and uses no
//!   capabilities: it calls no function that has some, or is given a
//!   function that has some (`with e`), and makes or calls no closure
//!   that has some. A closure it makes holds nothing made before it.
//!
//! In a program with threads a region is its thread's: the thread's cache
//! of freed objects is kept aside, and what the region takes from the
//! memory all threads share is listed and goes back at its end (see
//! `CACHE_REGION` in `src/codegen.rs`). A region spawns no task and uses
//! no channel, so no other thread sees what it makes.
//!
//! This runs after [`crate::perceus::borrow`], whose borrowed parameters it
//! reads, and before moves are decided, so what it adds is counted like
//! the rest.

use crate::codegen::managed;
use crate::typeck::{
    AdtKind, ArrayOp, BenchOp, Callee, TExpr, TExprKind, TFunc, TPat, TProgram, for_each_child,
    for_each_child_ref,
};
use crate::types::{Ty, TyKind, Types};

/// Whether to say on stderr where regions go and why not
/// (`AYU_REGION_DEBUG`), when working on this pass.
fn debugging() -> bool {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("AYU_REGION_DEBUG").is_some());
    *ON
}

/// Puts regions in every function of the program (`AYU_NO_REGIONS` leaves
/// them out, to compare).
pub fn place(prog: &mut TProgram) {
    if std::env::var_os("AYU_NO_REGIONS").is_some() {
        return;
    }
    // A `Secret` is wiped when it is freed, one object at a time: a region
    // gives its memory back without that. A program that has one anywhere
    // has no regions.
    let mut named = Vec::new();
    for f in &prog.funcs {
        for t in f.params.iter().chain(&f.locals).chain([&f.ret]) {
            adts_in(&prog.types, *t, &mut named);
        }
    }
    if named
        .iter()
        .any(|&a| crate::codegen::secret_adt(&prog.adts, a))
    {
        return;
    }
    let keeps = keeps(prog);
    let trees = trees(prog);
    let mut sites = 0;
    for fi in 0..prog.funcs.len() {
        if !prog.funcs[fi].ensures.is_empty() || prog.funcs[fi].result_local.is_some() {
            continue;
        }
        let unit = TExpr {
            kind: TExprKind::Unit,
            ty: Types::UNIT,
            span: prog.funcs[fi].body.span,
        };
        let mut body = std::mem::replace(&mut prog.funcs[fi].body, unit);
        let f = &prog.funcs[fi];
        let mut total = vec![0u32; f.params.len() + f.locals.len()];
        mentions(&body, &mut |l| total[l as usize] += 1);
        for (_, c) in &f.requires {
            mentions(c, &mut |l| total[l as usize] += 1);
        }
        let mut cx = Place {
            prog,
            f,
            keeps: &keeps,
            trees: &trees,
            total,
            added: Vec::new(),
            sites: &mut sites,
        };
        // A body that is one expression is a block's value.
        if !matches!(body.kind, TExprKind::Block(..))
            && !managed(&prog.types, body.ty)
            && makes_tree(prog, &trees, &body)
        {
            let (ty, span) = (body.ty, body.span);
            body = TExpr {
                kind: TExprKind::Block(Vec::new(), Some(Box::new(body))),
                ty,
                span,
            };
        }
        cx.walk(&mut body);
        let added = cx.added;
        let f = &mut prog.funcs[fi];
        f.body = body;
        f.locals.extend(added);
        if !f.borrowed.is_empty() {
            f.borrowed.resize(f.params.len() + f.locals.len(), false);
        }
    }
}

/// For each function and parameter: whether a call may keep a reference
/// to what it is given there, or to a part of it (the least fixed point:
/// a function that only passes it on to itself keeps none).
fn keeps(prog: &TProgram) -> Vec<Vec<bool>> {
    let mut keeps: Vec<Vec<bool>> = prog
        .funcs
        .iter()
        .map(|f| vec![false; f.params.len()])
        .collect();
    loop {
        let mut changed = false;
        for (g, f) in prog.funcs.iter().enumerate() {
            for k in 0..f.params.len() {
                if keeps[g][k] || !managed(&prog.types, f.params[k]) {
                    continue;
                }
                let size = f.params.len() + f.locals.len();
                let kept = {
                    let mut check = Check::new(prog, f, &keeps, size, false);
                    check.taint(k as u32);
                    check.spread(&f.body);
                    !check.whole(&f.body)
                };
                if kept {
                    if debugging() {
                        eprintln!("{} keeps parameter {k}", f.name);
                    }
                    keeps[g][k] = true;
                    changed = true;
                }
            }
        }
        if !changed {
            return keeps;
        }
    }
}

fn borrowed(f: &TFunc, l: u32) -> bool {
    f.borrowed.get(l as usize) == Some(&true)
}

/// Which ADTs are recursive: a value of one is a tree, made of many objects.
fn trees(prog: &TProgram) -> Vec<bool> {
    let n = prog.adts.len();
    let mut edges: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, a) in prog.adts.iter().enumerate() {
        let mut out = Vec::new();
        let mut add = |t: Ty| adts_in(&prog.types, t, &mut out);
        match &a.kind {
            AdtKind::Struct { fields } => fields.iter().for_each(|(_, t)| add(*t)),
            AdtKind::Enum { variants } => variants
                .iter()
                .for_each(|v| v.fields.iter().for_each(|t| add(*t))),
            _ => {}
        }
        edges[i] = out;
    }
    (0..n)
        .map(|i| {
            let mut seen = vec![false; n];
            let mut stack = edges[i].clone();
            while let Some(j) = stack.pop() {
                if j == i {
                    return true;
                }
                if !std::mem::replace(&mut seen[j], true) {
                    stack.extend(&edges[j]);
                }
            }
            false
        })
        .collect()
}

/// The ADTs a type names, its type arguments' too.
fn adts_in(types: &Types, t: Ty, out: &mut Vec<usize>) {
    if let TyKind::Adt(i, args) = types.kind(t) {
        out.push(*i);
        for a in args.clone() {
            adts_in(types, a, out);
        }
    }
}

/// Whether a value of type `t` is or holds a tree.
fn is_tree(types: &Types, trees: &[bool], t: Ty) -> bool {
    let mut out = Vec::new();
    adts_in(types, t, &mut out);
    out.iter().any(|&i| trees[i])
}

/// Each variable `e` names: read, moved, assigned or bound.
fn mentions(e: &TExpr, f: &mut dyn FnMut(u32)) {
    match &e.kind {
        TExprKind::Local(l) | TExprKind::Move(l) | TExprKind::SetLocal(l, _) => f(*l),
        TExprKind::ForChan { var, .. } => f(*var),
        TExprKind::Match { local, arms, .. } => {
            f(*local);
            for a in arms {
                binds(&a.pat, f);
                if let Some(r) = a.restore {
                    f(r);
                }
            }
        }
        _ => {}
    }
    for_each_child_ref(e, &mut |c| mentions(c, f));
}

fn binds(p: &TPat, f: &mut dyn FnMut(u32)) {
    match p {
        TPat::Bind(l) => f(*l),
        TPat::Ctor { fields, .. } => fields.iter().for_each(|(p, _)| binds(p, f)),
        _ => {}
    }
}

/// Each variable `e` gives a value: assigned or bound.
fn sets(e: &TExpr, f: &mut dyn FnMut(u32)) {
    match &e.kind {
        TExprKind::SetLocal(l, _) => f(*l),
        TExprKind::ForChan { var, .. } => f(*var),
        TExprKind::Match { local, arms, .. } => {
            f(*local);
            for a in arms {
                binds(&a.pat, f);
            }
        }
        _ => {}
    }
    for_each_child_ref(e, &mut |c| sets(c, f));
}

/// Whether `e` calls a function that makes a tree.
fn makes_tree(prog: &TProgram, trees: &[bool], e: &TExpr) -> bool {
    let mut found = matches!(&e.kind, TExprKind::Call(Callee::Func(g), _)
        if is_tree(&prog.types, trees, prog.funcs[*g].ret));
    // A loop's body has regions of its own, one a round.
    if !found && !matches!(e.kind, TExprKind::While(..)) {
        for_each_child_ref(e, &mut |c| found = found || makes_tree(prog, trees, c));
    }
    found
}

/// Where a value made before a region may go in it, or what a function
/// does with a parameter it borrows ("tainted": it and the parts of it
/// read into variables that borrow them).
struct Check<'a> {
    prog: &'a TProgram,
    f: &'a TFunc,
    keeps: &'a [Vec<bool>],
    tainted: Vec<bool>,
    /// Checking a region: no early exits, closures or capabilities.
    region: bool,
}

impl<'a> Check<'a> {
    fn new(
        prog: &'a TProgram,
        f: &'a TFunc,
        keeps: &'a [Vec<bool>],
        size: usize,
        region: bool,
    ) -> Self {
        Check {
            prog,
            f,
            keeps,
            tainted: vec![false; size],
            region,
        }
    }

    fn taint(&mut self, l: u32) {
        self.tainted[l as usize] = true;
    }

    fn managed(&self, t: Ty) -> bool {
        managed(&self.prog.types, t)
    }

    /// Whether `e` is a tainted value, or a part of one, that holds a
    /// reference.
    fn tainted(&self, e: &TExpr) -> bool {
        self.managed(e.ty)
            && match &e.kind {
                TExprKind::Local(l) | TExprKind::Move(l) => self.tainted[*l as usize],
                TExprKind::Load { obj, .. } => self.tainted(obj),
                TExprKind::ArrayOp(ArrayOp::Get(_), xs, _) => self.tainted(&xs[0]),
                _ => false,
            }
    }

    /// Taints the variables that borrow a part of a tainted value, until
    /// there are no more.
    fn spread(&mut self, root: &TExpr) {
        loop {
            let before = self.tainted.clone();
            self.spread_once(root);
            if before == self.tainted {
                return;
            }
        }
    }

    fn spread_once(&mut self, e: &TExpr) {
        match &e.kind {
            TExprKind::SetLocal(l, v) if self.tainted(v) && borrowed(self.f, *l) => self.taint(*l),
            TExprKind::Match {
                scrut, local, arms, ..
            } if self.tainted(scrut) => {
                self.taint(*local);
                for a in arms {
                    binds(&a.pat, &mut |l| self.tainted[l as usize] = true);
                }
            }
            _ => {}
        }
        for_each_child_ref(e, &mut |c| self.spread_once(c));
    }

    /// Whether `e`, all of whose value is used, uses tainted values only
    /// where nothing keeps them.
    fn whole(&self, e: &TExpr) -> bool {
        !self.tainted(e) && self.ok(e)
    }

    /// Whether `e` uses tainted values only where nothing keeps them (its
    /// own value is looked at by its parent).
    fn ok(&self, e: &TExpr) -> bool {
        match &e.kind {
            TExprKind::Return(_) | TExprKind::Break | TExprKind::Continue if self.region => false,
            // A closure made in the region holds no value made before it,
            // and one called in it is given none, so neither keeps one.
            // What it does is in its type: one with capabilities is not run
            // in a region.
            TExprKind::MakeClosure { captures, .. } if self.region => {
                self.no_capabilities(crate::effects::Effects::NONE, std::slice::from_ref(e))
                    && captures.iter().all(|c| self.whole(c))
            }
            TExprKind::CallClosure { callee, args, .. } if self.region => {
                self.no_capabilities(crate::effects::Effects::NONE, std::slice::from_ref(callee))
                    && self.whole(callee)
                    && args.iter().all(|a| self.whole(a))
            }
            TExprKind::Local(_) | TExprKind::Move(_) => true,
            TExprKind::Load { obj, .. } => {
                if self.tainted(obj) {
                    // A part: read for what holds no reference.
                    !self.managed(e.ty) || self.tainted(e)
                } else {
                    self.ok(obj)
                }
            }
            // An element: as a field is.
            TExprKind::ArrayOp(ArrayOp::Get(_), xs, _) if self.tainted(&xs[0]) => {
                (!self.managed(e.ty) || self.tainted(e)) && xs[1..].iter().all(|x| self.whole(x))
            }
            TExprKind::Call(Callee::Func(g), args) => {
                let callee = &self.prog.funcs[*g];
                if self.region && !self.no_capabilities(callee.effects, args) {
                    if debugging() {
                        eprintln!("  {} has capabilities", callee.name);
                    }
                    return false;
                }
                args.iter().enumerate().all(|(k, a)| {
                    if self.tainted(a) {
                        // Given owned, it is a reference of the call's own:
                        // the one lent stays (see `Release`), so the call's
                        // letting go of it frees nothing.
                        let ok = !self.keeps[*g][k];
                        if !ok && self.region && debugging() {
                            eprintln!(
                                "  {} takes {k} owned ({}) or keeps it ({})",
                                callee.name,
                                !borrowed(callee, k as u32),
                                self.keeps[*g][k]
                            );
                        }
                        ok
                    } else {
                        self.ok(a)
                    }
                })
            }
            TExprKind::SetLocal(l, v) => {
                if self.tainted(v) {
                    borrowed(self.f, *l)
                } else {
                    self.ok(v)
                }
            }
            TExprKind::Match { scrut, arms, .. } => {
                (self.tainted(scrut) || self.ok(scrut))
                    && arms.iter().all(|a| {
                        a.guard.as_ref().is_none_or(|g| self.whole(g)) && self.part(&a.body, e)
                    })
            }
            TExprKind::Block(stmts, tail) => {
                stmts.iter().all(|s| self.whole(s))
                    && tail.as_deref().is_none_or(|t| self.part(t, e))
            }
            TExprKind::If(c, a, b) => {
                self.whole(c) && self.part(a, e) && b.as_deref().is_none_or(|b| self.part(b, e))
            }
            _ => {
                let reads = self.reads(e);
                let mut ok = true;
                for_each_child_ref(e, &mut |c| {
                    ok = ok && if self.tainted(c) { reads } else { self.ok(c) };
                });
                ok
            }
        }
    }

    /// Whether a call with capabilities `effects` and arguments `args` uses
    /// none: its own are only variables (`with e`), and every function it
    /// is given has none, so the variables stand for none either.
    fn no_capabilities(&self, effects: crate::effects::Effects, args: &[TExpr]) -> bool {
        effects.concrete().is_empty()
            && args.iter().all(|a| match self.prog.types.kind(a.ty) {
                TyKind::Fn(_, _, e) => e.is_empty(),
                _ => true,
            })
    }

    /// A branch of `parent`, whose value is the branch's.
    fn part(&self, e: &TExpr, parent: &TExpr) -> bool {
        if self.tainted(e) {
            // A tainted value given on as the parent's: only as one that
            // holds no reference.
            !self.managed(parent.ty)
        } else {
            self.ok(e)
        }
    }

    /// Whether `e` only reads what it is given, keeping no reference to
    /// it: what it makes is new, or holds no reference.
    fn reads(&self, e: &TExpr) -> bool {
        match &e.kind {
            TExprKind::StrLen(_)
            | TExprKind::Binary(..)
            | TExprKind::Unary(..)
            | TExprKind::Num(..)
            | TExprKind::ToStr(_) => true,
            // What they make out of the text is copied.
            TExprKind::StrOp(..) => !self.managed(e.ty) || self.copies(e),
            TExprKind::ArrayOp(op, _, _) => match op {
                ArrayOp::Len
                | ArrayOp::Scan
                | ArrayOp::Mask
                | ArrayOp::SkipSpace
                | ArrayOp::Utf8
                | ArrayOp::Word(_)
                | ArrayOp::Get(_) => !self.managed(e.ty),
                ArrayOp::FromString
                | ArrayOp::RawString
                | ArrayOp::RawStringRange
                | ArrayOp::JsonUnescape
                | ArrayOp::JsonPlaces
                | ArrayOp::JsonTape => self.copies(e),
                _ => false,
            },
            TExprKind::Call(Callee::Builtin(_), _) => !self.managed(e.ty),
            _ => false,
        }
    }

    /// Whether an operation's new value shares nothing with what it is
    /// given: a string never shares its bytes, and these copy them (see
    /// codegen).
    fn copies(&self, e: &TExpr) -> bool {
        match &e.kind {
            TExprKind::StrOp(..) => self.prog.types.kind(e.ty) == &TyKind::Str,
            TExprKind::ArrayOp(
                ArrayOp::FromString
                | ArrayOp::RawString
                | ArrayOp::RawStringRange
                | ArrayOp::JsonUnescape
                | ArrayOp::JsonPlaces
                | ArrayOp::JsonTape,
                ..,
            ) => true,
            _ => false,
        }
    }
}

struct Place<'a> {
    prog: &'a TProgram,
    f: &'a TFunc,
    keeps: &'a [Vec<bool>],
    trees: &'a [bool],
    /// How many times each variable is named in the function.
    total: Vec<u32>,
    /// The variables added, after the function's.
    added: Vec<Ty>,
    /// How many regions the program has so far: each place one is opened
    /// is a site, with a global of its own.
    sites: &'a mut u32,
}

impl Place<'_> {
    fn walk(&mut self, e: &mut TExpr) {
        match &mut e.kind {
            TExprKind::Block(stmts, tail) => {
                self.tail(stmts, tail);
                self.block(stmts);
                if let Some(t) = tail {
                    self.walk(t);
                }
            }
            _ => for_each_child(e, &mut |c| self.walk(c)),
        }
    }

    /// The bodies of the loops in `e`, a statement of a range run in a
    /// region, walked for regions of their own: a tree made and let go of
    /// again and again goes back each time. (Elsewhere in a range, one would
    /// give back no sooner than the range's own.)
    fn loops(&mut self, e: &mut TExpr) {
        match &mut e.kind {
            TExprKind::While(_, body) => self.walk(body),
            _ => for_each_child(e, &mut |c| self.loops(c)),
        }
    }

    /// A block's value that makes a tree, and holds no reference itself
    /// (`size(make(text, 2))`): kept in a variable of its own by a
    /// statement, which [`Place::block`] runs in a region, if it can.
    fn tail(&mut self, stmts: &mut Vec<TExpr>, tail: &mut Option<Box<TExpr>>) {
        let Some(t) = tail.as_deref() else { return };
        if self.managed(t.ty)
            || t.ty == Types::NEVER
            || self.prog.types.kind(t.ty) == &TyKind::Unit
            || !(makes_tree(self.prog, self.trees, t)
                || stmts.iter().any(|s| makes_tree(self.prog, self.trees, s)))
        {
            return;
        }
        let span = t.span;
        let ty = t.ty;
        let v = self.f.params.len() as u32 + self.f.locals.len() as u32 + self.added.len() as u32;
        self.added.push(ty);
        self.total.push(2);
        let t = tail.take().expect("looked at above");
        stmts.push(TExpr {
            kind: TExprKind::SetLocal(v, t),
            ty: Types::UNIT,
            span,
        });
        // From the first statement that makes a tree, if any.
        let from = stmts
            .iter()
            .position(|s| makes_tree(self.prog, self.trees, s))
            .expect("the value at least");
        if self
            .range(stmts, from)
            .is_some_and(|(end, ..)| end == stmts.len() - 1)
        {
            *tail = Some(Box::new(TExpr {
                kind: TExprKind::Local(v),
                ty,
                span,
            }));
            return;
        }
        let TExprKind::SetLocal(_, t) = stmts.pop().expect("pushed above").kind else {
            unreachable!("pushed above")
        };
        *tail = Some(t);
        self.added.pop();
        self.total.pop();
    }

    fn ty(&self, l: u32) -> Ty {
        let l = l as usize;
        match self.f.params.get(l) {
            Some(t) => *t,
            None => self
                .f
                .locals
                .get(l - self.f.params.len())
                .copied()
                .unwrap_or_else(|| self.added[l - self.f.params.len() - self.f.locals.len()]),
        }
    }

    fn managed(&self, t: Ty) -> bool {
        managed(&self.prog.types, t)
    }

    fn why(&self, at: &TExpr, why: &str) {
        if debugging() {
            eprintln!("no region in {} at {:?}: {why}", self.f.name, at.span);
        }
    }

    /// Finds the ranges of `stmts` to run in a region and puts them in one.
    /// A range's loops are looked into first, for regions of their own (a
    /// tree made and let go of in a loop, while an older one is kept):
    /// before the copy that runs without one is made, whose mentions of the
    /// variables would have them all seem read outside.
    fn block(&mut self, stmts: &mut Vec<TExpr>) {
        let mut i = 0;
        while i < stmts.len() {
            let Some((end, forget, lent)) = self.range(stmts, i) else {
                self.walk(&mut stmts[i]);
                i += 1;
                continue;
            };
            let span = stmts[i].span;
            if debugging() {
                eprintln!(
                    "region in {} at {:?}: {} statements, forgets {:?}, lends {:?}",
                    self.f.name,
                    span,
                    end + 1 - i,
                    forget,
                    lent
                );
            }
            let mk = |kind, ty| TExpr { kind, ty, span };
            let site = *self.sites;
            *self.sites += 1;
            let at_site = || mk(TExprKind::Int(site as i64), Types::INT);
            let r =
                self.f.params.len() as u32 + self.f.locals.len() as u32 + self.added.len() as u32;
            self.added.push(Types::INT);
            self.total.push(2);
            let mut range: Vec<TExpr> = stmts.drain(i..=end).collect();
            for s in &mut range {
                self.loops(s);
            }
            // Run without a region too: the copy the region's site takes
            // while what it made last time was small (see codegen).
            let plain = range.clone();
            for s in &plain {
                mentions(s, &mut |l| {
                    if let Some(c) = self.total.get_mut(l as usize) {
                        *c += 1;
                    }
                });
            }
            // What a variable the range sets still holds from before (the
            // last round of a loop that ran without the region) is let go
            // of first: freed inside the region, it would be lost with it.
            let mut inside = Vec::new();
            for &l in &forget {
                self.total[l as usize] += 2;
                let x = || mk(TExprKind::Local(l), self.ty(l));
                inside.push(mk(
                    TExprKind::Bench(BenchOp::Release, vec![mk(TExprKind::Move(l), self.ty(l))]),
                    Types::UNIT,
                ));
                inside.push(mk(
                    TExprKind::Bench(BenchOp::Forget, vec![x()]),
                    Types::UNIT,
                ));
            }
            inside.push(mk(
                TExprKind::SetLocal(
                    r,
                    Box::new(mk(
                        TExprKind::Bench(BenchOp::RegionBegin, vec![at_site()]),
                        Types::INT,
                    )),
                ),
                Types::UNIT,
            ));
            // A match on an unboxed call drops wildcard payloads before the
            // arm runs. Keep ignored trees in fresh locals instead, so the
            // region reclaims them without walking them. Only a statement
            // directly in this range runs at most once per opening. Its
            // call cannot keep a reference from outside (checked by range).
            let mut ignored = Vec::new();
            for stmt in &mut range {
                // An assignment evaluates its right side once too. This also
                // covers the local that tail introduces for a block's value.
                let value = match &mut stmt.kind {
                    TExprKind::SetLocal(_, rhs) => rhs.as_mut(),
                    _ => stmt,
                };
                let TExprKind::Match { scrut, arms, .. } = &mut value.kind else {
                    continue;
                };
                if !matches!(scrut.kind, TExprKind::Call(Callee::Func(_), _))
                    || arms.iter().any(|a| a.guard.is_some())
                {
                    continue;
                }
                for arm in arms {
                    if let TPat::Ctor {
                        tag: Some(_),
                        fields,
                    } = &mut arm.pat
                    {
                        for (pat, ty) in fields {
                            if matches!(pat, TPat::Wild)
                                && self.managed(*ty)
                                && is_tree(&self.prog.types, self.trees, *ty)
                            {
                                let l = self.total.len() as u32;
                                self.added.push(*ty);
                                self.total.push(2);
                                *pat = TPat::Bind(l);
                                ignored.push(l);
                            }
                        }
                    }
                }
            }
            inside.extend(range);
            for l in ignored {
                let x = mk(TExprKind::Local(l), self.ty(l));
                inside.push(mk(TExprKind::Bench(BenchOp::Forget, vec![x]), Types::UNIT));
            }
            for l in forget {
                self.total[l as usize] += 1;
                let x = mk(TExprKind::Local(l), self.ty(l));
                inside.push(mk(TExprKind::Bench(BenchOp::Forget, vec![x]), Types::UNIT));
            }
            let at = mk(TExprKind::Local(r), Types::INT);
            inside.push(mk(
                TExprKind::Bench(BenchOp::RegionEnd, vec![at, at_site()]),
                Types::UNIT,
            ));
            // What was lent in the region is let go of after it, if not
            // read again.
            for l in lent.into_iter().filter(|l| !borrowed(self.f, *l)) {
                self.total[l as usize] += 1;
                let x = mk(TExprKind::Local(l), self.ty(l));
                inside.push(mk(TExprKind::Bench(BenchOp::Release, vec![x]), Types::UNIT));
            }
            let choose = mk(
                TExprKind::Bench(BenchOp::RegionWorth, vec![at_site()]),
                Types::BOOL,
            );
            let both = mk(
                TExprKind::If(
                    Box::new(choose),
                    Box::new(mk(TExprKind::Block(inside, None), Types::UNIT)),
                    Some(Box::new(mk(TExprKind::Block(plain, None), Types::UNIT))),
                ),
                Types::UNIT,
            );
            stmts.insert(i, both);
            i += 1;
        }
    }

    /// The range of statements from `stmts[i]` to run in a region, if it is
    /// one: its last statement, the variables made in it to forget at its
    /// end, and those made before it that it lends.
    fn range(&self, stmts: &[TExpr], i: usize) -> Option<(usize, Vec<u32>, Vec<u32>)> {
        let first = &stmts[i];
        if !makes_tree(self.prog, self.trees, first) {
            return None;
        }
        let end = match &first.kind {
            TExprKind::SetLocal(x, _) if self.managed(self.ty(*x)) => {
                // To the last statement that names it, or a variable that
                // holds a reference and is given a value in the range (what
                // is made out of it: `let ys = xs.map(f)`).
                let mut end = i;
                let mut follow = vec![*x];
                while let Some(x) = follow.pop() {
                    for (k, s) in stmts.iter().enumerate().skip(end + 1) {
                        let mut named = false;
                        mentions(s, &mut |l| named |= l == x);
                        if named {
                            for s in &stmts[end + 1..=k] {
                                sets(s, &mut |l| {
                                    if (l as usize) < self.total.len()
                                        && self.managed(self.ty(l))
                                        && !follow.contains(&l)
                                    {
                                        follow.push(l);
                                    }
                                });
                            }
                            end = k;
                        }
                    }
                }
                end
            }
            _ if !self.managed(first.ty) => i,
            _ => {
                self.why(first, "its value holds a reference");
                return None;
            }
        };
        let range = &stmts[i..=end];
        // What a region makes is one thread's: nothing in it is given to a
        // task or a channel. (They take `Spawn`, which a call in a region
        // has not: this is for what is written in the range itself.)
        if range.iter().any(crate::codegen::uses_threads) {
            self.why(first, "it spawns, or uses a task or a channel");
            return None;
        }
        let mut inside = vec![0u32; self.total.len()];
        let mut set = vec![false; self.total.len()];
        for s in range {
            mentions(s, &mut |l| {
                if let Some(c) = inside.get_mut(l as usize) {
                    *c += 1;
                }
            });
            sets(s, &mut |l| {
                if let Some(c) = set.get_mut(l as usize) {
                    *c = true;
                }
            });
        }
        let mut forget = Vec::new();
        let mut lent = Vec::new();
        let mut check = Check::new(self.prog, self.f, self.keeps, self.total.len(), true);
        for l in 0..self.total.len() as u32 {
            let (n, all) = (inside[l as usize], self.total[l as usize]);
            if n == 0 {
                continue;
            }
            let managed = self.managed(self.ty(l));
            // A parameter, or a variable named after the region too (or
            // before it): made before the region.
            if n < all || (l as usize) < self.f.params.len() {
                if !managed {
                    continue;
                }
                if set[l as usize] {
                    self.why(
                        first,
                        &format!("variable {l} is given a value and read after"),
                    );
                    return None;
                }
                check.taint(l);
                lent.push(l);
            } else if managed && set[l as usize] && !borrowed(self.f, l) {
                forget.push(l);
            }
        }
        for s in range {
            check.spread(s);
        }
        for s in range {
            if !check.whole(s) {
                self.why(
                    s,
                    &format!("a value made before is kept or the region left (lent {lent:?})"),
                );
                return None;
            }
        }
        Some((end, forget, lent))
    }
}
