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
//! - A variable from outside a loop cannot be used inside it, and a closure
//!   cannot capture one.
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
    /// For each loop around: the variables defined before it.
    loops: Vec<HashSet<u32>>,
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
        if let Some(outer) = self.loops.last()
            && outer.contains(&i)
        {
            return Err(CompileError::new(
                span,
                format!(
                    "{} is used in a loop, but it is linear and comes from outside it: it would be used once each round",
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
                        return Err(self.unused(*i, e.span, "it is replaced"));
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
            TExprKind::While(c, body) => {
                self.loops.push(self.defined.clone());
                self.expr(c)?;
                let dead = self.dead;
                self.expr(body)?;
                self.dead = dead;
                self.loops.pop();
                Ok(())
            }
            TExprKind::ForChan { chan, body, .. } => {
                self.expr(chan)?;
                self.loops.push(self.defined.clone());
                let dead = self.dead;
                self.expr(body)?;
                self.dead = dead;
                self.loops.pop();
                Ok(())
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
                    && let Some(outer) = self.loops.last()
                {
                    let inner: Vec<u32> = self.defined.difference(outer).copied().collect();
                    self.unused_of(inner.into_iter(), e.span, "the loop is left here")?;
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
                // Only the prelude's generic functions: their instances are
                // not checked, and some are built in. Another generic
                // function's instance is checked as a function of its own.
                if callee.prelude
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
