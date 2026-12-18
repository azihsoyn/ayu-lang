//! `PIIFree` (SPEC §4): the prelude's trait of the types that hold no `PII`
//! and no `Secret`. No program implements it: whether a type does follows
//! from its declaration, as `Send` does in Rust.

use super::*;

/// What a type holds that `PIIFree` does not allow.
pub(super) struct Held {
    /// Where, from the type asked about: `Customer.email`. Empty for the
    /// type itself.
    at: String,
    what: What,
}

enum What {
    /// The prelude's `PII` or `Secret`.
    Hidden(&'static str),
    /// A type parameter that is not bounded by `PIIFree`.
    Open(Ty),
}

/// The prelude's item `name` in `map`, whether or not the program has one of
/// the same name.
fn prelude_item(map: &HashMap<String, usize>, name: &str) -> Option<usize> {
    map.get(&format!("{}{name}", crate::PRELUDE_PREFIX))
        .or_else(|| map.get(name))
        .copied()
}

/// The prelude's trait `PIIFree`: no program has an item of that name
/// ([`check_pii_free_name`]).
pub(super) fn pii_free(g: &Globals) -> Option<usize> {
    g.trait_names.get("PIIFree").copied()
}

/// Refuses an item of the program's own called `PIIFree`. It would take the
/// place of the prelude's (`add_prelude`), in the bounds of the standard
/// packages too, and so turn the check off without a word.
pub(super) fn check_pii_free_name(program: &Program) -> Result<(), CompileError> {
    for item in &program.items {
        let (name, span) = match item {
            // The prelude's items come after the program's.
            Item::Fn(f) if f.prelude => return Ok(()),
            Item::Fn(f) => (&f.name, f.span),
            Item::Struct(s) => (&s.name, s.span),
            Item::Enum(e) => (&e.name, e.span),
            Item::Trait(t) => (&t.name, t.span),
            Item::Capability(c) => (&c.name, c.span),
            Item::Impl(_) => continue,
        };
        if name == "PIIFree" {
            return Err(CompileError::new(
                span,
                "'PIIFree' is the prelude's trait of the types that hold no PII and no Secret; give this another name",
            ));
        }
    }
    Ok(())
}

/// Refuses an `impl PIIFree for ...`, which would only say what is not so.
pub(super) fn check_pii_free_impls(g: &Globals) -> Result<(), CompileError> {
    let ti = pii_free(g);
    match g.impls.iter().find(|i| Some(i.trait_) == ti) {
        Some(i) => Err(CompileError::new(
            i.span,
            "PIIFree is not implemented by hand: a type that holds no PII and no Secret has it",
        )),
        None => Ok(()),
    }
}

impl FnChecker<'_, '_> {
    /// The first `PII` or `Secret` that `ty` holds, at any depth.
    ///
    /// A type's declaration is walked once, with its parameters left out, and
    /// its arguments where they are given; so a type that holds itself, with
    /// other arguments or the same, ends the walk. An argument counts even if
    /// the type only names it.
    pub(super) fn personal(&self, ty: Ty) -> Option<Held> {
        self.personal_in(ty, "", true, &mut Vec::new())
    }

    /// `outer`: `ty` is written where this function's type parameters are in
    /// scope, not in a type's declaration.
    fn personal_in(&self, ty: Ty, at: &str, outer: bool, seen: &mut Vec<usize>) -> Option<Held> {
        let held = |what| {
            Some(Held {
                at: at.to_string(),
                what,
            })
        };
        match self.types.kind(self.shallow(ty)) {
            TyKind::Param(_) if outer => {
                let bounded = pii_free(self.g).is_some_and(|ti| self.implements(ty, ti));
                if bounded { None } else { held(What::Open(ty)) }
            }
            TyKind::Adt(a, args) => {
                for name in ["PII", "Secret"] {
                    if prelude_item(&self.g.type_names, name) == Some(*a) {
                        return held(What::Hidden(name));
                    }
                }
                if let Some(h) = args
                    .iter()
                    .find_map(|x| self.personal_in(*x, at, outer, seen))
                {
                    return Some(h);
                }
                if seen.contains(a) {
                    return None;
                }
                seen.push(*a);
                let def = &self.g.adts[*a];
                let here = if at.is_empty() {
                    prelude_name(&def.name).to_string()
                } else {
                    at.to_string()
                };
                match &def.kind {
                    AdtKind::Struct { fields } => fields.iter().find_map(|(name, t)| {
                        self.personal_in(*t, &format!("{here}.{name}"), false, seen)
                    }),
                    AdtKind::Enum { variants } => variants.iter().find_map(|v| {
                        v.fields.iter().enumerate().find_map(|(i, t)| {
                            let at = match v.names.get(i) {
                                Some(Some(name)) => format!("{here}.{}.{name}", v.name),
                                _ => format!("{here}.{}", v.name),
                            };
                            self.personal_in(*t, &at, false, seen)
                        })
                    }),
                    _ => None,
                }
            }
            // A function is not data that is written out, and a type not
            // known yet is checked once the function is instantiated.
            _ => None,
        }
    }

    /// The error for a type argument of `fi` that is not `PIIFree`.
    pub(super) fn personal_error<T>(
        &mut self,
        fi: usize,
        ty: Ty,
        held: Held,
        span: Span,
    ) -> Result<T, CompileError> {
        let n = self.name(ty);
        let callee = &self.g.sigs[fi].decl;
        let who = match &callee.owner {
            Some(o) => format!("the method '{}'", o.method),
            None => format!("'{}'", callee.name),
        };
        let message = match held.what {
            What::Open(p) => {
                let p = self.name(p);
                format!(
                    "{n} may hold a PII or a Secret, which {who} does not take; add the bound to this function's type parameter: `[{p}: PIIFree]`"
                )
            }
            What::Hidden(what) if held.at.is_empty() => format!(
                "{who} does not take a value of type {n}, which holds a {what}; take the value out with `.expose()` if it is meant to leave"
            ),
            What::Hidden(what) => format!(
                "{who} does not take a value of type {n}, which holds a {what} at {}; give it a type without that field, or one that has the value taken out with `.expose()` if it is meant to leave",
                held.at
            ),
        };
        self.err(span, message)
    }
}
