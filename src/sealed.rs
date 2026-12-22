//! Which calls read a value that the program makes a `Secret` or a `PII`
//! (SPEC §12.8, "Secrets"): a recording keeps only a fingerprint of what the
//! capability calls made inside them answered, not the answer.
//!
//! At the Wasm boundary an answer is bytes, and the program wraps it in a
//! `Secret` or a `PII` only afterwards. So the compiler finds, in each
//! function, the calls whose value reaches `Secret.new` or `PII.new` (through
//! variables, `match`, `if`, blocks, fields and the operations of the value),
//! and a recording build ([`crate::codegen::Options::record`]) tells the
//! recorder when each starts and ends: what any capability call made in
//! between answered is sealed. The call is the program's own (`env_var("KEY")`
//! in `Secret.new(env_var("KEY").unwrap())`), not the one inside `env_var`
//! that every lookup goes through, so the other lookups are recorded as ever.
//!
//! It errs toward sealing: a function that reads a secret seals all it reads.
//! What it does not see is a value that reaches a `Secret` through a
//! parameter, or stored in a structure and wrapped later elsewhere; and a
//! database column typed `Secret`, which the row's decoder wraps after the
//! query answered. `AYU_RECORD_REDACT` still leaves named variables out.

use std::collections::{HashMap, HashSet};

use crate::error::Span;
use crate::typeck::{Callee, TExpr, TExprKind, TPat, TProgram, for_each_child_ref};

/// Whether `name`, a function instance's, makes a `Secret` or a `PII`.
fn wraps(name: &str) -> bool {
    let name = name.strip_prefix(crate::PRELUDE_PREFIX).unwrap_or(name);
    ["Secret.new", "PII.new"]
        .iter()
        .any(|w| name == *w || name.strip_prefix(w).is_some_and(|r| r.starts_with('[')))
}

/// The spans of the calls whose answers a recording seals: calls of
/// functions with capabilities whose value the caller makes a `Secret` or a
/// `PII`. Empty for a program that makes neither.
pub fn calls(program: &TProgram) -> HashSet<Span> {
    let mut sealed = HashSet::new();
    for f in &program.funcs {
        if f.prelude {
            continue;
        }
        Finder::new(program, &f.body).seal(&f.body, &mut sealed);
    }
    sealed
}

/// The places in one function's body that give a local its value.
struct Finder<'a> {
    program: &'a TProgram,
    /// Local -> the expressions it is set to (an assignment, or the
    /// scrutinee of a `match` whose pattern binds it).
    sets: HashMap<u32, Vec<&'a TExpr>>,
}

impl<'a> Finder<'a> {
    fn new(program: &'a TProgram, body: &'a TExpr) -> Finder<'a> {
        let mut sets: HashMap<u32, Vec<&'a TExpr>> = HashMap::new();
        fn walk<'a>(e: &'a TExpr, sets: &mut HashMap<u32, Vec<&'a TExpr>>) {
            match &e.kind {
                TExprKind::SetLocal(l, v) => sets.entry(*l).or_default().push(v),
                TExprKind::Match {
                    scrut, local, arms, ..
                } => {
                    sets.entry(*local).or_default().push(scrut);
                    for arm in arms {
                        let mut binds = Vec::new();
                        bound(&arm.pat, &mut binds);
                        for b in binds {
                            sets.entry(b).or_default().push(scrut);
                        }
                    }
                }
                _ => {}
            }
            for_each_child_ref(e, &mut |c| walk(c, sets));
        }
        walk(body, &mut sets);
        Finder { program, sets }
    }

    /// Adds to `sealed` the calls whose value reaches a `Secret.new` or a
    /// `PII.new` in `e`.
    fn seal(&self, e: &'a TExpr, sealed: &mut HashSet<Span>) {
        let mut wrapped: Vec<&TExpr> = Vec::new();
        fn sinks<'a>(f: &Finder<'a>, e: &'a TExpr, out: &mut Vec<&'a TExpr>) {
            if let TExprKind::Call(Callee::Func(g), args) = &e.kind
                && wraps(&f.program.funcs[*g].name)
            {
                out.extend(args.iter());
            }
            for_each_child_ref(e, &mut |c| sinks(f, c, out));
        }
        sinks(self, e, &mut wrapped);
        let mut seen_locals = HashSet::new();
        while let Some(v) = wrapped.pop() {
            self.sources(v, sealed, &mut seen_locals, &mut wrapped);
        }
    }

    /// Where the value of `e` comes from: a call with capabilities is
    /// sealed, a local's settings are looked at next (`more`), and the rest
    /// is looked into.
    fn sources(
        &self,
        e: &'a TExpr,
        sealed: &mut HashSet<Span>,
        locals: &mut HashSet<u32>,
        more: &mut Vec<&'a TExpr>,
    ) {
        match &e.kind {
            TExprKind::Local(l) | TExprKind::Move(l) => {
                if locals.insert(*l) {
                    more.extend(self.sets.get(l).into_iter().flatten().copied());
                }
            }
            TExprKind::Call(Callee::Func(g), args) => {
                if self.program.funcs[*g].effects.is_empty() {
                    for a in args {
                        self.sources(a, sealed, locals, more);
                    }
                } else {
                    sealed.insert(e.span);
                }
            }
            // What a block, an `if` or a `match` yields: their last
            // expressions, and for a `match` what it looked at.
            TExprKind::Block(_, Some(last)) => self.sources(last, sealed, locals, more),
            TExprKind::If(_, then, other) => {
                self.sources(then, sealed, locals, more);
                if let Some(o) = other {
                    self.sources(o, sealed, locals, more);
                }
            }
            TExprKind::Match { scrut, arms, .. } => {
                self.sources(scrut, sealed, locals, more);
                for arm in arms {
                    self.sources(&arm.body, sealed, locals, more);
                }
            }
            TExprKind::Block(_, None)
            | TExprKind::While(..)
            | TExprKind::SetLocal(..)
            | TExprKind::Return(_) => {}
            _ => for_each_child_ref(e, &mut |c| self.sources(c, sealed, locals, more)),
        }
    }
}

/// The locals a pattern binds.
fn bound(p: &TPat, out: &mut Vec<u32>) {
    match p {
        TPat::Bind(l) => out.push(*l),
        TPat::Ctor { fields, .. } => {
            for (f, _) in fields {
                bound(f, out);
            }
        }
        _ => {}
    }
}
