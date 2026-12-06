//! An error's provenance (SPEC §5): where an `Err` was made, the `?`s it
//! passed, and the notes `.context(t"...")` added to it.
//!
//! It is a `List[ErrorStep]` (the prelude's), newest first, that travels in a
//! hidden second field of every `Err` cell: `[tag] | [8] the error | [16]
//! the provenance`. The type of `Result` does not show it, so the program
//! never sees it as a value, `==` and `match` ignore it, and the verifier
//! leaves it out. A variable that an `Err(e)` pattern binds gets a hidden
//! companion local (named `?prov`) holding the provenance, within the
//! function: `Err(e)` built again from that variable takes it back, and
//! `error_trace(e)`, `.context` and a log line read it. Companions that
//! nothing reads are dropped from their patterns once the program is
//! checked, so a `match` that only looks at the error costs nothing more.
//!
//! An `Err` made from any other value starts a provenance at the place it is
//! made, a `?` that passes an `Err` on adds its own place, and a `join` adds
//! where it waited for the task. Places in the prelude are not recorded.

use super::*;

/// The prelude's types and functions behind a provenance.
pub(super) struct Prov {
    nil: i32,
    /// `List[ErrorStep]`.
    pub(super) steps: Ty,
    /// The type of a note: the prelude's `LogMessage`.
    note_ty: Ty,
    /// `error_made(e, at)`, `error_passed(e, steps, at)` and
    /// `error_step_note(note, rest)`.
    made: usize,
    passed: usize,
    step_note: usize,
}

/// The ADT the prelude calls `name`: `prelude:name` where the program has a
/// type of its own by that name.
fn prelude_adt(g: &Globals, name: &str) -> Option<usize> {
    g.type_names
        .get(&format!("{}{name}", crate::PRELUDE_PREFIX))
        .or_else(|| g.type_names.get(name))
        .copied()
}

/// What `prov` describes, if the program has the prelude's `List`,
/// `ErrorStep` and the functions that make steps (a program always does,
/// unless it replaces them).
pub(super) fn prov(g: &Globals, types: &mut Types) -> Option<Prov> {
    let list = prelude_adt(g, "List")?;
    let step = prelude_adt(g, "ErrorStep")?;
    let AdtKind::Enum { variants } = &g.adts[list].kind else {
        return None;
    };
    let nil = variants
        .iter()
        .position(|v| prelude_name(&v.name) == "Nil")? as i32;
    let AdtKind::Enum { variants } = &g.adts[step].kind else {
        return None;
    };
    let note = variants
        .iter()
        .find(|v| prelude_name(&v.name) == "ErrorNote")?;
    let note_ty = *note.fields.first()?;
    let prelude_fn = |name: &str| {
        g.fn_names
            .get(name)
            .copied()
            .filter(|&fi| g.sigs[fi].decl.prelude)
    };
    let step_ty = types.intern(TyKind::Adt(step, Vec::new()));
    let steps = types.intern(TyKind::Adt(list, vec![step_ty]));
    Some(Prov {
        nil,
        steps,
        note_ty,
        made: prelude_fn("error_made")?,
        passed: prelude_fn("error_passed")?,
        step_note: prelude_fn("error_step_note")?,
    })
}

/// Names of the compiler's own helpers: `?error_provenance(e)` and
/// `?error_note(e, note)`, which only code the compiler writes calls.
const PROVENANCE_OF: &str = "?error_provenance";
const ADD_NOTE: &str = "?error_note";

/// The variable `?` binds the error it passes on to, and `join` the error
/// of a task's result: `Err(?e)` built from it adds the place.
pub(super) const PASSED: &str = "?e";
const JOINED: &str = "?je";

impl FnChecker<'_, '_> {
    pub(super) fn prov(&mut self) -> Option<Prov> {
        prov(self.g, self.types)
    }

    fn steps_nil(&mut self, p: &Prov, span: Span) -> TExpr {
        let tmp = self.new_local(p.steps, None, span);
        TExpr {
            kind: TExprKind::Alloc {
                tmp,
                tag: Some(p.nil),
                fields: Vec::new(),
            },
            ty: p.steps,
            span,
        }
    }

    /// A call of the prelude's function `fi` with `args`, which gives `ty`;
    /// `targs` are the function's type arguments.
    fn prelude_call(
        &mut self,
        fi: usize,
        targs: &[Ty],
        args: Vec<TExpr>,
        ty: Ty,
        span: Span,
    ) -> TExpr {
        let fresh = self.type_args(fi, span);
        for (f, t) in fresh.iter().zip(targs) {
            self.unify(*f, *t);
        }
        let slot = self.push_call(fi, fresh, span);
        TExpr {
            kind: TExprKind::Call(Callee::Pending(slot), args),
            ty,
            span,
        }
    }

    /// The place `span` as a provenance shows it: `config.ayu:12 load`.
    fn place(&self, span: Span) -> String {
        let file = self
            .g
            .files
            .get(span.file as usize)
            .map_or("<text>", String::as_str);
        format!("{file}:{} {}", span.line, self.decl.name)
    }

    /// The companion of the variable `e` names, if an `Err(e)` pattern of
    /// this function (not an enclosing one) bound it.
    fn companion(&self, e: &Expr) -> Option<u32> {
        let ExprKind::Var(name) = &e.kind else {
            return None;
        };
        let v = self.cur.scopes.iter().rev().find_map(|s| s.get(name))?;
        self.cur.companions.get(&v.index).copied()
    }

    /// `Err(value)` of the `Result` type `ty`, made at `span` from the
    /// expression `arg` (`None` for an error the compiler makes, such as a
    /// failed network call's). Its provenance is `arg`'s when that is a
    /// variable an `Err(e)` pattern bound, with the place added when `?` or
    /// `join` passes it on, and else one that starts here. Where a place is
    /// added, the `Err` is made by a call of the prelude (`error_made`,
    /// `error_passed`), so that the error's path adds no code beside the
    /// `Ok` path's.
    pub(super) fn make_err(
        &mut self,
        ty: Ty,
        value: TExpr,
        arg: Option<&Expr>,
        span: Span,
    ) -> TExpr {
        let alloc = |this: &mut Self, fields: Vec<TExpr>| TExpr {
            kind: TExprKind::Alloc {
                tmp: this.new_local(ty, None, span),
                tag: Some(1),
                fields,
            },
            ty,
            span,
        };
        let Some(p) = self.prov() else {
            return alloc(self, vec![value]);
        };
        let targs = match self.types.kind(ty) {
            TyKind::Adt(_, xs) => xs.clone(),
            _ => unreachable!("a Result"),
        };
        let at = |this: &Self, what: &str| TExpr {
            kind: TExprKind::Str(format!("{}{what}", this.place(span))),
            ty: Types::STRING,
            span,
        };
        let Some(c) = arg.and_then(|a| self.companion(a)) else {
            if self.decl.prelude {
                let nil = self.steps_nil(&p, span);
                return alloc(self, vec![value, nil]);
            }
            let at = at(self, "");
            return self.prelude_call(p.made, &targs, vec![value, at], ty, span);
        };
        let kept = TExpr {
            kind: TExprKind::Local(c),
            ty: p.steps,
            span,
        };
        let passed = match arg.map(|a| &a.kind) {
            Some(ExprKind::Var(n)) if n == PASSED => Some(""),
            Some(ExprKind::Var(n)) if n == JOINED => Some(" (join)"),
            _ => None,
        };
        match passed {
            Some(what) if !self.decl.prelude => {
                let at = at(self, what);
                self.prelude_call(p.passed, &targs, vec![value, kept, at], ty, span)
            }
            _ => alloc(self, vec![value, kept]),
        }
    }

    /// For the pattern `Err(sub)`, whose fields are `fields`: the hidden
    /// field. When `sub` binds a variable, the provenance is bound to its
    /// companion.
    pub(super) fn companion_field(&mut self, fields: &mut Vec<(TPat, Ty)>, span: Span) {
        let Some(p) = self.prov() else {
            return;
        };
        let pat = match fields.first() {
            Some((TPat::Bind(e), _)) => {
                let e = *e;
                let c = self.new_local(p.steps, Some(COMPANION), span);
                self.cur.companions.insert(e, c);
                TPat::Bind(c)
            }
            _ => TPat::Wild,
        };
        fields.push((pat, p.steps));
    }

    /// The functions on a variable's provenance: `error_trace(e)` and
    /// `error_notes(e)` for any program; `error_provenance(e)` and
    /// `error_with(e, steps)` for the prelude; and the compiler's own.
    /// `None` when `name` is none of them.
    pub(super) fn provenance_call(
        &mut self,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Result<TExpr, CompileError>> {
        let prelude = self.decl.prelude;
        let public = matches!(name, "error_trace" | "error_notes");
        let own = matches!(name, "error_provenance" | "error_with") && prelude;
        if !public && !own && name != PROVENANCE_OF && name != ADD_NOTE {
            return None;
        }
        Some(self.provenance_call_inner(name, args, span))
    }

    fn provenance_call_inner(
        &mut self,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let Some(p) = self.prov() else {
            return self.err(
                span,
                format!(
                    "'{name}' needs the prelude's ErrorStep and List, which this program replaces"
                ),
            );
        };
        let want = if matches!(name, "error_with" | ADD_NOTE) {
            2
        } else {
            1
        };
        if args.len() != want {
            return self.err(
                span,
                format!(
                    "'{name}' takes {want} argument(s), but {} were given",
                    args.len()
                ),
            );
        }
        let ex = |kind| Expr { kind, span };
        match name {
            "error_trace" | "error_notes" => {
                if self.companion(&args[0]).is_none() {
                    return self.no_companion(name, span);
                }
                let of = if name == "error_trace" {
                    "error_steps_trace"
                } else {
                    "error_steps_notes"
                };
                let steps = ex(ExprKind::Call(PROVENANCE_OF.into(), vec![args[0].clone()]));
                self.expr(&ex(ExprKind::Call(of.into(), vec![steps])))
            }
            "error_with" => {
                let value = self.expr(&args[0])?;
                let steps = self.expr(&args[1])?;
                self.expect(p.steps, &steps, args[1].span)?;
                let t = self.fresh();
                let ty = self.types.intern(TyKind::Adt(RESULT, vec![t, value.ty]));
                let tmp = self.new_local(ty, None, span);
                Ok(TExpr {
                    kind: TExprKind::Alloc {
                        tmp,
                        tag: Some(1),
                        fields: vec![value, steps],
                    },
                    ty,
                    span,
                })
            }
            ADD_NOTE => {
                let Some(c) = self.companion(&args[0]) else {
                    return self.no_companion(name, span);
                };
                let value = self.expr(&args[0])?;
                let note = self.expr(&args[1])?;
                self.expect(p.note_ty, &note, args[1].span)?;
                let kept = TExpr {
                    kind: TExprKind::Local(c),
                    ty: p.steps,
                    span,
                };
                let steps = self.prelude_call(p.step_note, &[], vec![note, kept], p.steps, span);
                let t = self.fresh();
                let ty = self.types.intern(TyKind::Adt(RESULT, vec![t, value.ty]));
                let tmp = self.new_local(ty, None, span);
                Ok(TExpr {
                    kind: TExprKind::Alloc {
                        tmp,
                        tag: Some(1),
                        fields: vec![value, steps],
                    },
                    ty,
                    span,
                })
            }
            // `error_provenance(e)`, `?error_provenance(e)`.
            _ => {
                let Some(c) = self.companion(&args[0]) else {
                    return self.no_companion(name, span);
                };
                Ok(TExpr {
                    kind: TExprKind::Local(c),
                    ty: p.steps,
                    span,
                })
            }
        }
    }

    fn no_companion(&self, name: &str, span: Span) -> Result<TExpr, CompileError> {
        let name = name.trim_start_matches('?');
        self.err(
            span,
            format!(
                "'{name}' takes a variable that an `Err(e)` pattern of this function binds, such as `e` in `Err(e) => {name}(e)`: only there does an error keep its provenance (a value passed in, copied or captured has none)"
            ),
        )
    }

    /// `r.context(note)`: `{ let c = r; match c { Err(e) => Err(e) with the
    /// note added, _ => c } }`. The note is made only when `r` is an `Err`.
    pub(super) fn context(
        &mut self,
        obj: TExpr,
        args: &[Expr],
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let [note] = args else {
            return self.err(
                span,
                format!(
                    "'context' takes one argument, a note such as t\"reading {{path}}\", but {} were given",
                    args.len()
                ),
            );
        };
        if self.prov().is_none() {
            return Ok(obj);
        }
        let ex = |kind| Expr { kind, span };
        let pat = |kind| Pattern { kind, span };
        let var = |n: &str| ex(ExprKind::Var(n.to_string()));
        self.cur.scopes.push(HashMap::new());
        let ty = obj.ty;
        let tmp = self.declare("?context", ty, false, span);
        let set = TExpr {
            kind: TExprKind::SetLocal(tmp, Box::new(obj)),
            ty: Types::UNIT,
            span,
        };
        let arms = vec![
            Arm {
                pat: pat(PatternKind::Ctor(
                    "Err".into(),
                    vec![pat(PatternKind::Bind("?ce".into()))],
                )),
                guard: None,
                body: ex(ExprKind::Call(
                    ADD_NOTE.into(),
                    vec![var("?ce"), note.clone()],
                )),
                span,
            },
            Arm {
                pat: pat(PatternKind::Wild),
                guard: None,
                body: var("?context"),
                span,
            },
        ];
        let m = self.expr(&ex(ExprKind::Match(Box::new(var("?context")), arms)));
        self.cur.scopes.pop();
        let m = m?;
        let ty = m.ty;
        Ok(TExpr {
            kind: TExprKind::Block(vec![set], Some(Box::new(m))),
            ty,
            span,
        })
    }

    /// `task.join()` (or `try_join()`), `joined`, of a task whose result is
    /// a `Result`: an `Err` result gets the place of the join added,
    /// `{ let j = joined; match j { Ok(Err(e)) => Ok(Err(e)), _ => j } }`.
    pub(super) fn mark_join(
        &mut self,
        joined: TExpr,
        result: Ty,
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let is_result =
            matches!(self.types.kind(self.shallow(result)), TyKind::Adt(a, _) if *a == RESULT);
        if !is_result || self.decl.prelude || self.prov().is_none() {
            return Ok(joined);
        }
        let ex = |kind| Expr { kind, span };
        let pat = |kind| Pattern { kind, span };
        let var = |n: &str| ex(ExprKind::Var(n.to_string()));
        self.cur.scopes.push(HashMap::new());
        let tmp = self.declare("?joined", joined.ty, false, span);
        let set = TExpr {
            kind: TExprKind::SetLocal(tmp, Box::new(joined)),
            ty: Types::UNIT,
            span,
        };
        let err = |inner| {
            pat(PatternKind::Ctor(
                "Ok".into(),
                vec![pat(PatternKind::Ctor("Err".into(), vec![inner]))],
            ))
        };
        let arms = vec![
            Arm {
                pat: err(pat(PatternKind::Bind(JOINED.into()))),
                guard: None,
                body: ex(ExprKind::Ctor(
                    "Ok".into(),
                    vec![ex(ExprKind::Ctor("Err".into(), vec![var(JOINED)]))],
                )),
                span,
            },
            Arm {
                pat: pat(PatternKind::Wild),
                guard: None,
                body: var("?joined"),
                span,
            },
        ];
        let m = self.expr(&ex(ExprKind::Match(Box::new(var("?joined")), arms)));
        self.cur.scopes.pop();
        let m = m?;
        let ty = m.ty;
        Ok(TExpr {
            kind: TExprKind::Block(vec![set], Some(Box::new(m))),
            ty,
            span,
        })
    }

    /// For a hole `h` of a template literal, checked as `x`: the provenance
    /// it carries, if it is a variable an `Err(e)` pattern bound, or a
    /// `Result`. A `Result` is kept in a local, so `x` becomes a read of it.
    pub(super) fn hole_provenance(&mut self, h: &Expr, x: &mut TExpr) -> Option<TExpr> {
        let p = self.prov()?;
        let span = h.span;
        if let Some(c) = self.companion(h) {
            return Some(TExpr {
                kind: TExprKind::Local(c),
                ty: p.steps,
                span,
            });
        }
        let ty = self.shallow(x.ty);
        if !matches!(self.types.kind(ty), TyKind::Adt(a, _) if *a == RESULT) {
            return None;
        }
        let fi = self.prelude_fn("error_provenance_of")?;
        let targs = self.type_args(fi, span);
        let param = self.types.subst(self.g.sigs[fi].params[0], &targs);
        if !self.unify(param, ty) {
            return None;
        }
        let tmp = self.new_local(ty, None, span);
        let value = std::mem::replace(
            x,
            TExpr {
                kind: TExprKind::Unit,
                ty: Types::UNIT,
                span,
            },
        );
        *x = TExpr {
            kind: TExprKind::Block(
                vec![TExpr {
                    kind: TExprKind::SetLocal(tmp, Box::new(value)),
                    ty: Types::UNIT,
                    span,
                }],
                Some(Box::new(TExpr {
                    kind: TExprKind::Local(tmp),
                    ty,
                    span,
                })),
            ),
            ty,
            span,
        };
        let slot = self.push_call(fi, targs, span);
        Some(TExpr {
            kind: TExprKind::Call(
                Callee::Pending(slot),
                vec![TExpr {
                    kind: TExprKind::Local(tmp),
                    ty,
                    span,
                }],
            ),
            ty: p.steps,
            span,
        })
    }

    /// `Nil` of the provenance's type, for a hole that is not an error.
    pub(super) fn no_provenance(&mut self, span: Span) -> Option<TExpr> {
        let p = self.prov()?;
        Some(self.steps_nil(&p, span))
    }
}

/// Whether `f` is one of the prelude's functions that make an `Err` with a
/// provenance (`error_made`, `error_passed`: `Err` of their first argument)
/// or add a note (`error_step_note`), which the compiler calls: tools that
/// read the program see an `Err` there, not a call.
pub fn is_helper(f: &TFunc) -> Option<bool> {
    if !f.prelude {
        return None;
    }
    let base = f.name.split('[').next().unwrap_or(&f.name);
    match base {
        "error_made" | "error_passed" => Some(true),
        "error_step_note" => Some(false),
        _ => None,
    }
}

/// The name of a companion local.
pub(super) const COMPANION: &str = "?prov";

/// Leaves out of their patterns the companions nothing reads: an `Err(e)`
/// arm that only looks at `e` does not take the provenance out of the cell.
pub(super) fn prune_companions(funcs: &mut [TFunc]) {
    use std::collections::HashSet;
    fn reads(e: &TExpr, out: &mut HashSet<u32>) {
        if let TExprKind::Local(i) | TExprKind::Move(i) = e.kind {
            out.insert(i);
        }
        for_each_child_ref(e, &mut |c| reads(c, out));
    }
    fn prune(p: &mut TPat, gone: &HashSet<u32>) {
        match p {
            TPat::Bind(l) if gone.contains(l) => *p = TPat::Wild,
            TPat::Ctor { fields, .. } => fields.iter_mut().for_each(|(f, _)| prune(f, gone)),
            _ => {}
        }
    }
    fn walk(e: &mut TExpr, gone: &HashSet<u32>) {
        if let TExprKind::Match { arms, .. } = &mut e.kind {
            for a in arms.iter_mut() {
                prune(&mut a.pat, gone);
            }
        }
        for_each_child(e, &mut |c| walk(c, gone));
    }
    for f in funcs {
        let hidden: HashSet<u32> = f
            .local_names
            .iter()
            .enumerate()
            .filter(|(_, (n, _, _))| n.as_deref() == Some(COMPANION))
            .map(|(i, _)| i as u32)
            .collect();
        if hidden.is_empty() {
            continue;
        }
        let mut read = HashSet::new();
        reads(&f.body, &mut read);
        for (_, c) in f.requires.iter().chain(&f.ensures) {
            reads(c, &mut read);
        }
        for c in &f.trusted {
            reads(c, &mut read);
        }
        let gone: HashSet<u32> = hidden.difference(&read).copied().collect();
        if !gone.is_empty() {
            walk(&mut f.body, &gone);
        }
    }
}
