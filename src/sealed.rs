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
//! A decoder wraps a value in a `Secret` apart from the read: a database
//! column typed `Secret` (`std/db`), or a field of the settings `std/config`
//! loads. So a call with capabilities whose result holds a `Secret` or a
//! `PII` anywhere in its type (`Result[List[User], _]` with `password:
//! Secret[String]`) is sealed as a whole.
//!
//! It errs toward sealing: a function that reads a secret seals all it reads.
//! What it does not see is a value that reaches a `Secret` through a
//! parameter, or stored in a structure and wrapped later elsewhere, by a call
//! whose own result holds none. `AYU_RECORD_REDACT` still leaves named
//! variables out.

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
    let mut holds = Holds {
        types: program.types.clone(),
        adts: &program.adts,
        known: HashMap::new(),
    };
    for f in &program.funcs {
        if f.prelude {
            continue;
        }
        Finder::new(program, &f.body).seal(&f.body, &mut sealed);
        typed(program, &mut holds, &f.body, &mut sealed);
    }
    sealed
}

/// Adds to `sealed` the calls in `e` that have capabilities and whose
/// result holds a `Secret` or a `PII`.
fn typed(program: &TProgram, holds: &mut Holds, e: &TExpr, sealed: &mut HashSet<Span>) {
    if let TExprKind::Call(Callee::Func(g), _) = &e.kind
        && !program.funcs[*g].effects.is_empty()
        && holds.secret(e.ty)
    {
        sealed.insert(e.span);
    }
    for_each_child_ref(e, &mut |c| typed(program, holds, c, sealed));
}

/// Which types hold a `Secret` or a `PII`, in a field, a variant, or a type
/// argument (a `List` of them).
struct Holds<'a> {
    types: crate::types::Types,
    adts: &'a [crate::typeck::AdtDef],
    /// Ty -> whether it holds one, for each type looked at to the end.
    known: HashMap<crate::types::Ty, bool>,
}

impl Holds<'_> {
    /// Whether `ty` holds one: whether one is among all that it holds,
    /// looked for through each type once. (A type that is still being
    /// looked at must not be taken to hold none: one it holds may hold it
    /// back, `B { a: Option[A] }` in `A { b: B, s: Secret[String] }`.)
    fn secret(&mut self, ty: crate::types::Ty) -> bool {
        use crate::typeck::AdtKind;
        use crate::types::TyKind;
        if let Some(k) = self.known.get(&ty) {
            return *k;
        }
        let mut seen = HashSet::new();
        let mut work = vec![ty];
        let mut found = false;
        while let Some(t) = work.pop() {
            if !seen.insert(t) || self.known.get(&t) == Some(&false) {
                continue;
            }
            if self.known.get(&t) == Some(&true) {
                found = true;
                break;
            }
            if let TyKind::Adt(a, args) = self.types.kind(t).clone() {
                let def = &self.adts[a];
                let name = def
                    .name
                    .strip_prefix(crate::PRELUDE_PREFIX)
                    .unwrap_or(&def.name);
                if name == "Secret" || name == "PII" {
                    found = true;
                    break;
                }
                let fields: Vec<_> = match &def.kind {
                    AdtKind::Struct { fields } => fields.iter().map(|(_, t)| *t).collect(),
                    AdtKind::Enum { variants } => variants
                        .iter()
                        .flat_map(|v| v.fields.iter().copied())
                        .collect(),
                    _ => Vec::new(),
                };
                work.extend(args.iter().copied());
                for f in fields {
                    work.push(self.types.subst(f, &args));
                }
            }
        }
        self.known.insert(ty, found);
        found
    }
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

#[cfg(test)]
mod tests {
    /// A type that holds a `Secret` through a type that holds it back
    /// (`B` holds `Option[A]`, and `A` a `Secret`) is found to hold one,
    /// whichever is asked about first.
    #[test]
    fn a_secret_held_through_a_cycle_is_found() {
        let src = "struct A { b: B, s: Secret[String] }\nstruct B { a: Option[A] }\nfn first() -> Option[A] with Env = None\nfn second() -> Option[B] with Env = None\npub fn main() with Env {\n  let x = first()\n  let y = second()\n}\n";
        let typed = crate::check(src).unwrap();
        assert_eq!(super::calls(&typed).len(), 2);
    }
}
