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
                // `json.exposed(x)`: meant to be written as it is.
                if self.g.adts[*a].name == "std/json.Exposed" {
                    return None;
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

    /// Where the impl by which `ty` has the trait `ti` asks `PIIFree` of a
    /// type that is not: the type that impl is for, and what it holds.
    /// `Query[Customer]` has `Asked` by `impl[T: ToJson + PIIFree] Asked for
    /// Query[T]`, so a pair of it and a `Body` has not. Found here, the
    /// error is at the program's call and not in the package of the impl.
    pub(super) fn personal_by_impl(&mut self, ty: Ty, ti: usize) -> Option<(Ty, Held)> {
        // Most types hold nothing personal, whatever their impls ask.
        self.personal(ty)?;
        self.asked_by_impl(ty, ti, 0)
    }

    fn asked_by_impl(&mut self, ty: Ty, ti: usize, depth: usize) -> Option<(Ty, Held)> {
        let ty = self.zonk(ty);
        if depth > 8 || !self.g.traits[ti].generics.is_empty() {
            return None;
        }
        let [k] = self.fitting_impls(ti, ty, &[])[..] else {
            return None;
        };
        let method = self.g.impls[k].methods.first()?.1;
        let targs = self.fit_impl(k, ty, &[])?;
        let bounds = self.g.sigs[method].bounds.clone();
        for (traits, t) in bounds.iter().zip(targs) {
            for b in traits {
                let found = if Some(b.trait_) == pii_free(self.g) {
                    let t = self.zonk(t);
                    self.personal(t).map(|held| (ty, held))
                } else {
                    self.asked_by_impl(t, b.trait_, depth + 1)
                };
                if found.is_some() {
                    return found;
                }
            }
        }
        None
    }

    /// Why `ty` does not take personal data and what does, where the
    /// compiler knows: `std/http`'s `Query` and `Path` are parts of a URL.
    fn part_of_a_url(&self, ty: Ty) -> bool {
        matches!(self.types.kind(ty), TyKind::Adt(a, _)
            if matches!(self.g.adts[*a].name.as_str(), "std/http.Query" | "std/http.Path"))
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
        if callee.name == "std/html.form_text" && matches!(held.what, What::Hidden(_)) {
            return self.err(
                span,
                format!(
                    "the text of a <textarea> or an <option> does not take a value of type {n}: a form writes it into the URL; for a <textarea> without a `name`, give it as `value`"
                ),
            );
        }
        // What makes text (or a `json.Value`) of it: `json.exposed` says
        // that it is meant.
        let writer = [
            "std/json.",
            "std/csv.",
            "std/toml.",
            "std/yaml.",
            "std/auth.",
        ]
        .iter()
        .any(|p| callee.name.starts_with(p));
        if writer && let What::Hidden(what) = held.what {
            let at = if held.at.is_empty() {
                String::new()
            } else {
                format!(" at {}", held.at)
            };
            let wrap = if callee.name == "std/csv.write" {
                "rows.map(json.exposed)"
            } else {
                "json.exposed(...)"
            };
            return self.err(
                span,
                format!(
                    "{who} does not take a value of type {n}, which holds a {what}{at}: its real value would be in what is written, which may go to a log; give `{wrap}` if it is meant to be there, or a type without it"
                ),
            );
        }
        let url = self.part_of_a_url(ty);
        let message = match held.what {
            What::Hidden(what) if url => {
                let at = if held.at.is_empty() {
                    String::new()
                } else {
                    format!(" at {}", held.at)
                };
                format!(
                    "{who} does not take a value of type {n}, which holds a {what}{at}: it is written into the URL, which logs keep; send it in an http.Body, to an endpoint that is not a GET, or take the value out with `.expose()` if it is meant to be in the URL"
                )
            }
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
