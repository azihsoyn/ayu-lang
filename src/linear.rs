//! Linear types (SPEC §3, "Linear types"): a value of a `linear struct` or
//! `linear enum` must be used exactly once. Forgetting to commit a
//! transaction, or using one after it was committed, is a compile error.
//!
//! The check runs on the typed program, after the type checker. It follows
//! each function's named variables whose type is linear (a linear type, or
//! one that holds one through its type arguments, as `Result[Tx, E]` does):
//!
//! - **Using** a variable gives the value away: passing it, returning it,
//!   matching on it, putting it in another value. Reading a field (`tx.id`)
//!   does not.
//! - Each variable is used **exactly once** on every path: not left unused
//!   when its scope ends or the function returns, not used twice, and used
//!   in every branch of an `if` or `match` or in none.
//! - A `var` from outside a loop may be used inside it if it is given a new
//!   value before the next round: on every path to the end of the body and
//!   to each `continue`, it holds a value exactly when it did as the round
//!   began. Every way out of the loop (its normal end, at the top of a
//!   round, and each `break`) leaves it the same. A `let` from outside a
//!   loop cannot be used inside it, since it cannot be given a new value.
//! - Assigning to a variable that still holds a value is an error: it would
//!   drop that one.
//! - A closure cannot capture a linear variable.
//! - A linear value cannot be dropped as a statement's result or by `_` in
//!   a pattern, cannot be a generic prelude function's type argument (the
//!   function might copy or drop it), and only a linear type can hold one in
//!   a field. No channel carries one (`Chan[Tx]`): a value left in it, or
//!   one whose send fails, would be dropped. A generic function of the
//!   program or the standard library is
//!   checked instance by instance, with the linear type in place.

use std::collections::{HashMap, HashSet};

use crate::ast::{self, Item};
use crate::error::{CompileError, Span};
use crate::parser::{LINEAR_ATTR, PARAM_PREFIX};
use crate::typeck::{AdtKind, Callee, TExpr, TExprKind, TFunc, TPat, TProgram, for_each_child_ref};
use crate::types::{Ty, TyKind, Types};

/// Checks the rules above; the first broken one is the error.
pub fn check(program: &ast::Program, typed: &TProgram) -> Result<(), CompileError> {
    let mut linear_adts = HashSet::new();
    let mut decls: Vec<(&str, Span)> = Vec::new();
    for item in &program.items {
        let (name, attrs, span) = match item {
            Item::Struct(s) => (&s.name, &s.attrs, s.span),
            Item::Enum(e) => (&e.name, &e.attrs, e.span),
            _ => continue,
        };
        if let Some(i) = typed.adts.iter().position(|a| &a.name == name) {
            if attrs.iter().any(|a| a.name == LINEAR_ATTR) {
                linear_adts.insert(i);
            } else {
                decls.push((name, span));
            }
        }
    }
    if linear_adts.is_empty() {
        return Ok(());
    }
    let lin = Linear {
        types: &typed.types,
        typed,
        adts: linear_adts,
    };
    // Only a linear type holds a linear value: a plain one could be copied
    // or dropped with it inside.
    for (name, span) in decls {
        let i = typed.adts.iter().position(|a| a.name == name).unwrap();
        let fields: Vec<Ty> = match &typed.adts[i].kind {
            AdtKind::Struct { fields } => fields.iter().map(|(_, t)| *t).collect(),
            AdtKind::Enum { variants } => variants.iter().flat_map(|v| v.fields.clone()).collect(),
            _ => Vec::new(),
        };
        if let Some(t) = fields.iter().find(|t| lin.is_linear(**t)) {
            let shown = lin.show(*t);
            return Err(CompileError::new(
                span,
                format!(
                    "'{name}' holds a linear `{shown}`, so it must be linear too: `linear struct {name}` (or `linear enum`)"
                ),
            ));
        }
    }
    for f in &typed.funcs {
        // A generic prelude function's instances are refused at their calls.
        if f.prelude && f.name.contains('[') {
            continue;
        }
        // Any other instance is checked here with its type arguments filled
        // in, so its own body holds the rules; an error names the instance.
        lin.function(f).map_err(|mut e| {
            if f.name.contains('[') {
                e.message = format!("in `{}`: {}", f.name, e.message);
            }
            e
        })?;
    }
    Ok(())
}

struct Linear<'a> {
    types: &'a Types,
    typed: &'a TProgram,
    adts: HashSet<usize>,
}

impl Linear<'_> {
    fn is_linear(&self, t: Ty) -> bool {
        match self.types.kind(t) {
            TyKind::Adt(i, args) => {
                self.adts.contains(i) || args.iter().any(|a| self.is_linear(*a))
            }
            _ => false,
        }
    }

    /// A channel of a linear type within `t`: a value left in a channel,
    /// or one whose send fails, would be dropped with it.
    fn linear_chan(&self, t: Ty) -> Option<Ty> {
        match self.types.kind(t) {
            TyKind::Adt(i, args) => {
                if *i == crate::typeck::CHAN && args.iter().any(|a| self.is_linear(*a)) {
                    return Some(t);
                }
                args.iter().find_map(|a| self.linear_chan(*a))
            }
            _ => None,
        }
    }

    fn show(&self, t: Ty) -> String {
        match self.types.kind(t) {
            TyKind::Adt(i, args) => {
                let name = &self.typed.adts[*i].name;
                if args.is_empty() {
                    name.clone()
                } else {
                    let args: Vec<String> = args.iter().map(|a| self.show(*a)).collect();
                    format!("{name}[{}]", args.join(", "))
                }
            }
            _ => "value".to_string(),
        }
    }

    fn function(&self, f: &TFunc) -> Result<(), CompileError> {
        // The named variables of a linear type, by local index.
        let mut tracked: HashMap<u32, String> = HashMap::new();
        let n_params = f.params.len();
        for (i, t) in f.params.iter().enumerate() {
            let name = f
                .param_names
                .get(i)
                .cloned()
                .unwrap_or_else(|| format!("parameter {}", i + 1));
            if self.is_linear(*t) {
                tracked.insert(i as u32, name);
            }
        }
        for (k, t) in f.locals.iter().enumerate() {
            let i = n_params + k;
            if let Some((Some(name), _, _)) = f.local_names.get(i)
                && self.is_linear(*t)
            {
                tracked.insert(i as u32, name.clone());
            }
        }
        // A method of the linear type itself is where a value of it ends
        // (`impl Tx { fn commit(self) ... }`): it may let `self` go.
        let mut droppable = HashSet::new();
        if f.method
            && f.param_names.first().is_some_and(|n| n == "self")
            && matches!(self.types.kind(f.params[0]), TyKind::Adt(i, _) if self.adts.contains(i))
        {
            droppable.insert(0);
        }
        let mut w = Walk {
            lin: self,
            f,
            droppable,
            tracked,
            defined: HashSet::new(),
            used: HashMap::new(),
            dead: false,
            loops: Vec::new(),
        };
        for i in 0..n_params as u32 {
            if w.tracked.contains_key(&i) {
                w.defined.insert(i);
            }
        }
        w.expr(&f.body)?;
        if !w.dead {
            w.all_used(f.body.span, "the function ends")?;
        }
        Ok(())
    }
}

struct Walk<'a> {
    lin: &'a Linear<'a>,
    f: &'a TFunc,
    /// Variables that may be left unused: `self` in the linear type's methods.
    droppable: HashSet<u32>,
    tracked: HashMap<u32, String>,
    /// Tracked variables that hold a value now.
    defined: HashSet<u32>,
    /// Tracked variables already used, and where.
    used: HashMap<u32, Span>,
    /// The code here never runs: a `return` or `break` came before.
    dead: bool,
    /// The loops around, innermost last.
    loops: Vec<LoopFrame>,
}

/// A loop being walked.
struct LoopFrame {
    /// The tracked variables defined before the loop.
    outer: HashSet<u32>,
    /// Those of them that hold a value as each round begins.
    held: HashSet<u32>,
    /// Each live `break`, with what was used there.
    breaks: Vec<(Span, HashMap<u32, Span>)>,
}

/// A loop's condition is `true`: it ends only by `break` (or `return`).
fn always_true(c: &TExpr) -> bool {
    match &c.kind {
        TExprKind::Bool(true) => true,
        TExprKind::Block(_, Some(t)) => always_true(t),
        _ => false,
    }
}

impl Walk<'_> {
    fn name(&self, i: u32) -> String {
        let n = &self.tracked[&i];
        if n.starts_with(PARAM_PREFIX) {
            "the parameter".to_string()
        } else {
            format!("`{n}`")
        }
    }

    fn ty_of(&self, i: u32) -> Ty {
        let n = self.f.params.len();
        if (i as usize) < n {
            self.f.params[i as usize]
        } else {
            self.f.locals[i as usize - n]
        }
    }

    /// `i` is left unused when `when`; the error is at its declaration.
    fn unused(&self, i: u32, span: Span, when: &str) -> CompileError {
        let ty = self.ty_of(i);
        let t = self.lin.show(ty);
        let span = match self.f.local_names.get(i as usize) {
            Some((_, at, _)) if at.line > 0 => *at,
            _ => span,
        };
        let direct =
            matches!(self.lin.types.kind(ty), TyKind::Adt(a, _) if self.lin.adts.contains(a));
        let ends = if direct {
            format!("; only `{t}`'s own methods (`impl {t}`) may end it")
        } else {
            String::new()
        };
        CompileError::new(
            span,
            format!(
                "{} (a linear `{t}`) is not used when {when}: a linear value must be used exactly once, by passing it to a function that takes it{ends}",
                self.name(i)
            ),
        )
    }

    /// Every variable defined and not used yet is an error, at `span`.
    fn all_used(&self, span: Span, when: &str) -> Result<(), CompileError> {
        self.unused_of(self.defined.iter().copied(), span, when)
    }

    fn unused_of(
        &self,
        vars: impl Iterator<Item = u32>,
        span: Span,
        when: &str,
    ) -> Result<(), CompileError> {
        let mut vars: Vec<u32> = vars
            .filter(|i| !self.used.contains_key(i) && !self.droppable.contains(i))
            .collect();
        vars.sort();
        match vars.first() {
            Some(&i) => Err(self.unused(i, span, when)),
            None => Ok(()),
        }
    }

    fn use_var(&mut self, i: u32, span: Span) -> Result<(), CompileError> {
        if !self.tracked.contains_key(&i) || self.dead {
            return Ok(());
        }
        if let Some(first) = self.used.get(&i) {
            return Err(CompileError::new(
                span,
                format!(
                    "{} is used again: it is linear, and it was already used at {}:{}",
                    self.name(i),
                    first.line,
                    first.col
                ),
            ));
        }
        // A `var` from outside the loop is checked as each round ends; a
        // `let` cannot be given a new value for the next round.
        if let Some(l) = self.loops.last()
            && l.outer.contains(&i)
            && !self.f.local_names.get(i as usize).is_some_and(|n| n.2)
        {
            return Err(CompileError::new(
                span,
                format!(
                    "{} is used in a loop, but it is linear and comes from outside it: it would be used once each round; declare it with `var` and give it a new value before the next round",
                    self.name(i)
                ),
            ));
        }
        self.used.insert(i, span);
        Ok(())
    }

    /// A value of a linear type made here and given to nothing.
    fn dropped(&self, e: &TExpr) -> Result<(), CompileError> {
        if !self.dead && self.lin.is_linear(e.ty) {
            return Err(self.dropped_err(e));
        }
        Ok(())
    }

    fn dropped_err(&self, e: &TExpr) -> CompileError {
        let t = self.lin.show(e.ty);
        CompileError::new(
            e.span,
            format!(
                "this linear `{t}` is dropped: a linear value must be used exactly once; pass it to a function that takes it, or keep it in a variable"
            ),
        )
    }

    /// The next round begins here (at the end of the body, or at a
    /// `continue`): each variable from outside the loop must hold a value
    /// exactly when it did as this round began.
    fn next_round(&self, cont: Option<Span>, loop_span: Span) -> Result<(), CompileError> {
        let Some(l) = self.loops.last() else {
            return Ok(());
        };
        let mut outer: Vec<u32> = l.outer.iter().copied().collect();
        outer.sort();
        for i in outer {
            let was = l.held.contains(&i);
            let now = !self.used.contains_key(&i);
            if was && !now {
                let at = self.used[&i];
                return Err(match cont {
                    Some(c) => CompileError::new(
                        c,
                        format!(
                            "{} is used in this loop (at {}:{}) but not given a new value before this `continue`, which starts the next round: assign it (`{} = ...`) first, or declare it inside the loop",
                            self.name(i),
                            at.line,
                            at.col,
                            self.tracked[&i]
                        ),
                    ),
                    None => self.not_refilled(i, at),
                });
            }
            if !was && now {
                return Err(CompileError::new(
                    cont.unwrap_or(loop_span),
                    format!(
                        "{} holds a linear value when the next round of this loop begins, but held none when the loop began: the next round would replace it; use it in the round that gives it",
                        self.name(i)
                    ),
                ));
            }
        }
        Ok(())
    }

    /// `i`, from outside the loop, is used at `at` and not given a new
    /// value before the next round.
    fn not_refilled(&self, i: u32, at: Span) -> CompileError {
        CompileError::new(
            at,
            format!(
                "{} is used in this loop but not given a new value before the next round: assign it (`{} = ...`) on every path to the next round, or declare it inside the loop",
                self.name(i),
                self.tracked[&i]
            ),
        )
    }

    /// Walks a loop: `cond` (none for `for v in ch`, which ends when the
    /// channel does) and `body`. The loop ends normally at the top of a
    /// round, unless its condition is `true`; every way out (that end and
    /// each `break`) must leave the variables from outside it the same.
    fn walk_loop(
        &mut self,
        span: Span,
        cond: Option<&TExpr>,
        body: &TExpr,
    ) -> Result<(), CompileError> {
        let outer = self.defined.clone();
        let held = outer
            .iter()
            .filter(|i| !self.used.contains_key(i))
            .copied()
            .collect();
        self.loops.push(LoopFrame {
            outer,
            held,
            breaks: Vec::new(),
        });
        let start_dead = self.dead;
        let mut ends = true;
        if let Some(c) = cond {
            self.expr(c)?;
            ends = !always_true(c);
        }
        // What holds a value when the condition is false.
        let at_end = self.used.clone();
        let end_dead = self.dead;
        self.expr(body)?;
        if !self.dead {
            self.next_round(None, span)?;
        }
        let frame = self.loops.pop().unwrap();
        let mut exits: Vec<(Option<Span>, HashMap<u32, Span>)> = Vec::new();
        if ends && !end_dead {
            exits.push((None, at_end));
        }
        exits.extend(frame.breaks.into_iter().map(|(s, u)| (Some(s), u)));
        let Some((first_at, first)) = exits.first() else {
            // No way out: what follows never runs.
            self.dead = true;
            return Ok(());
        };
        let mut outer: Vec<u32> = frame.outer.into_iter().collect();
        outer.sort();
        for (at, used) in &exits[1..] {
            let at = at.expect("only the first way out is the normal end");
            for &i in &outer {
                let first_holds = !first.contains_key(&i);
                if first_holds == !used.contains_key(&i) {
                    continue;
                }
                let other = match first_at {
                    None => "when the loop ends normally".to_string(),
                    Some(s) => format!("after the `break` at {}:{}", s.line, s.col),
                };
                let message = if first_holds {
                    format!(
                        "{} holds no value after this `break` but holds one {other}: every way out of a loop must leave it the same; give it a new value before the `break`",
                        self.name(i)
                    )
                } else {
                    format!(
                        "{} holds a value after this `break` but not {other}: every way out of a loop must leave it the same; use it before the `break`",
                        self.name(i)
                    )
                };
                return Err(CompileError::new(at, message));
            }
        }
        self.used = first.clone();
        self.dead = start_dead;
        Ok(())
    }

    /// Branches of an `if` or `match` must agree on what they use.
    fn join(
        &mut self,
        span: Span,
        what: &str,
        outcomes: Vec<(HashMap<u32, Span>, bool)>,
    ) -> Result<(), CompileError> {
        let live: Vec<&(HashMap<u32, Span>, bool)> =
            outcomes.iter().filter(|(_, dead)| !dead).collect();
        let Some((first, _)) = live.first() else {
            self.dead = true;
            return Ok(());
        };
        for (used, _) in &live[1..] {
            for &i in self.defined.iter() {
                if first.contains_key(&i) != used.contains_key(&i) {
                    // A variable from outside the loop, used in it: the
                    // branch that leaves it used does not refill it.
                    if self.loops.last().is_some_and(|l| l.held.contains(&i)) {
                        let at = first.get(&i).or(used.get(&i)).copied().unwrap_or(span);
                        return Err(self.not_refilled(i, at));
                    }
                    if self.used.contains_key(&i) {
                        return Err(CompileError::new(
                            span,
                            format!(
                                "{} is given a new value in one branch of this {what} but not in another: a linear variable must hold a value on every path or on none",
                                self.name(i)
                            ),
                        ));
                    }
                    return Err(CompileError::new(
                        span,
                        format!(
                            "{} is used in one branch of this {what} but not in another: a linear value must be used exactly once on every path",
                            self.name(i)
                        ),
                    ));
                }
            }
        }
        self.used = (*first).clone();
        self.dead = false;
        Ok(())
    }

    fn expr(&mut self, e: &TExpr) -> Result<(), CompileError> {
        if let Some(c) = self.lin.linear_chan(e.ty) {
            return Err(CompileError::new(
                e.span,
                format!(
                    "a channel cannot carry a linear value: `{}` would drop one left in it, or one whose send fails; pass it to the task that uses it instead (`spawn f(value)`)",
                    self.lin.show(c)
                ),
            ));
        }
        match &e.kind {
            TExprKind::Local(i) | TExprKind::Move(i) => self.use_var(*i, e.span),
            // Reading a field leaves the value where it is.
            TExprKind::Load { obj, .. } if self.base_var(obj).is_some() => {
                let i = self.base_var(obj).unwrap();
                if !self.dead
                    && let Some(first) = self.used.get(&i)
                {
                    return Err(CompileError::new(
                        e.span,
                        format!(
                            "{} is read after it was used at {}:{}: a linear value is gone once it is used",
                            self.name(i),
                            first.line,
                            first.col
                        ),
                    ));
                }
                Ok(())
            }
            TExprKind::SetLocal(i, v) => {
                self.expr(v)?;
                if self.tracked.contains_key(i) && !self.dead {
                    if self.tracked[i] == "_" {
                        return Err(self.dropped_err(v));
                    }
                    if self.defined.contains(i) && !self.used.contains_key(i) {
                        return Err(CompileError::new(
                            e.span,
                            format!(
                                "{} still holds a linear value here: assigning to it would drop that one; use it first",
                                self.name(*i)
                            ),
                        ));
                    }
                    self.defined.insert(*i);
                    self.used.remove(i);
                }
                Ok(())
            }
            TExprKind::Block(stmts, tail) => {
                let before = self.defined.clone();
                for s in stmts {
                    self.expr(s)?;
                    if !matches!(s.kind, TExprKind::SetLocal(..)) {
                        self.dropped(s)?;
                    }
                }
                if let Some(t) = tail {
                    self.expr(t)?;
                }
                if !self.dead {
                    let inner: Vec<u32> = self.defined.difference(&before).copied().collect();
                    self.unused_of(inner.into_iter(), e.span, "its block ends")?;
                }
                self.defined = before;
                Ok(())
            }
            TExprKind::If(c, t, f) => {
                self.expr(c)?;
                let before = self.used.clone();
                let start_dead = self.dead;
                self.expr(t)?;
                let a = (std::mem::replace(&mut self.used, before.clone()), self.dead);
                self.dead = start_dead;
                if let Some(f) = f {
                    self.expr(f)?;
                }
                let b = (self.used.clone(), self.dead);
                self.used = before.clone();
                self.join(e.span, "`if`", vec![a, b])
            }
            TExprKind::Match { scrut, arms, .. } => {
                self.expr(scrut)?;
                let before = self.used.clone();
                let defined = self.defined.clone();
                let start_dead = self.dead;
                let mut outcomes = Vec::new();
                for arm in arms {
                    self.used = before.clone();
                    self.dead = start_dead;
                    let mut bound = Vec::new();
                    self.pattern(&arm.pat, scrut.ty, &mut bound, arm.body.span)?;
                    for &i in &bound {
                        self.defined.insert(i);
                        self.used.remove(&i);
                    }
                    if let Some(g) = &arm.guard {
                        self.expr(g)?;
                    }
                    self.expr(&arm.body)?;
                    if !self.dead {
                        self.unused_of(bound.iter().copied(), arm.body.span, "this arm ends")?;
                    }
                    for i in &bound {
                        self.used.remove(i);
                    }
                    self.defined = defined.clone();
                    outcomes.push((self.used.clone(), self.dead));
                }
                self.used = before.clone();
                self.join(e.span, "`match`", outcomes)
            }
            TExprKind::While(c, body) => self.walk_loop(e.span, Some(c), body),
            TExprKind::ForChan { chan, body, .. } => {
                self.expr(chan)?;
                self.walk_loop(e.span, None, body)
            }
            TExprKind::Return(v) => {
                if let Some(v) = v {
                    self.expr(v)?;
                }
                if !self.dead {
                    self.all_used(e.span, "the function returns here")?;
                }
                self.dead = true;
                Ok(())
            }
            TExprKind::Break | TExprKind::Continue => {
                if !self.dead
                    && let Some(l) = self.loops.last()
                {
                    let inner: Vec<u32> = self.defined.difference(&l.outer).copied().collect();
                    self.unused_of(inner.into_iter(), e.span, "the loop is left here")?;
                    if matches!(e.kind, TExprKind::Break) {
                        let used = self.used.clone();
                        self.loops.last_mut().unwrap().breaks.push((e.span, used));
                    } else {
                        self.next_round(Some(e.span), e.span)?;
                    }
                }
                self.dead = true;
                Ok(())
            }
            TExprKind::MakeClosure { captures, .. } => {
                for c in captures {
                    if let Some(i) = self.base_var(c)
                        && self.tracked.contains_key(&i)
                    {
                        return Err(CompileError::new(
                            c.span,
                            format!(
                                "a closure cannot capture {}: it is linear, and the closure could be called more than once, or never",
                                self.name(i)
                            ),
                        ));
                    }
                    self.expr(c)?;
                }
                Ok(())
            }
            TExprKind::Call(Callee::Func(g), args) => {
                let callee = &self.lin.typed.funcs[*g];
                // `Err(e)` of a `Result[Tx, E]` with its provenance is made
                // by one of these: it holds no `Tx`, so it neither copies
                // nor drops one.
                let makes_err = ["error_made[", "error_passed["]
                    .iter()
                    .any(|p| callee.name.starts_with(p))
                    && !args.iter().any(|a| self.lin.is_linear(a.ty));
                // Only the prelude's generic functions: their instances are
                // not checked, and some are built in. Another generic
                // function's instance is checked as a function of its own.
                if callee.prelude
                    && !makes_err
                    && callee.name.contains('[')
                    && (args.iter().any(|a| self.lin.is_linear(a.ty))
                        || self.lin.is_linear(callee.ret))
                {
                    let mut base = callee.name.split('[').next().unwrap_or(&callee.name);
                    // The prelude names a method `type_method`.
                    if callee.prelude
                        && let Some((ty, m)) = base.split_once('_')
                        && ["list", "option", "result", "map", "array", "bytes", "range"]
                            .contains(&ty)
                    {
                        base = m;
                    }
                    return Err(CompileError::new(
                        e.span,
                        format!(
                            "a linear value cannot go through '{base}': it is generic, and could copy or drop it"
                        ),
                    ));
                }
                for a in args {
                    self.expr(a)?;
                }
                if e.ty == Types::NEVER {
                    self.dead = true;
                }
                Ok(())
            }
            _ => {
                let mut result = Ok(());
                for_each_child_ref(e, &mut |c| {
                    if result.is_ok() {
                        result = self.expr(c);
                    }
                });
                if e.ty == Types::NEVER {
                    self.dead = true;
                }
                result
            }
        }
    }

    /// The variable an expression reads, through fields: `tx` in `tx.a.b`.
    fn base_var(&self, e: &TExpr) -> Option<u32> {
        match &e.kind {
            TExprKind::Local(i) | TExprKind::Move(i) if self.tracked.contains_key(i) => Some(*i),
            TExprKind::Load { obj, .. } => self.base_var(obj),
            _ => None,
        }
    }

    /// The tracked variables a pattern binds, into `bound`; `_` on a part
    /// that is linear drops it.
    fn pattern(
        &self,
        p: &TPat,
        ty: Ty,
        bound: &mut Vec<u32>,
        span: Span,
    ) -> Result<(), CompileError> {
        match p {
            TPat::Wild if self.lin.is_linear(ty) && !self.dead => {
                let t = self.lin.show(ty);
                Err(CompileError::new(
                    span,
                    format!(
                        "`_` drops a linear `{t}` in this arm's pattern: bind it to a name, and use it"
                    ),
                ))
            }
            TPat::Bind(i) if self.tracked.contains_key(i) => {
                bound.push(*i);
                Ok(())
            }
            TPat::Ctor { fields, .. } => {
                for (fp, ft) in fields {
                    self.pattern(fp, *ft, bound, span)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}
