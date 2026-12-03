//! `ayu check --verify`: proves contracts with an SMT solver (SPEC §7.1).
//!
//! Each function is checked on its own. Its `requires` clauses are assumed;
//! then every `ensures` clause, every `assert`, and the `requires` clauses of
//! every function it calls become goals. A call is replaced by what the
//! callee's contract says about its result: a pure callee is an
//! uninterpreted function (equal arguments, equal results) whose `ensures`
//! hold wherever its `requires` do; a callee with capabilities gives a fresh
//! value each time.
//!
//! `Int` is a 64-bit two's complement number, as in the compiled program, so
//! overflow is taken into account. Paths that trap (division by zero) do not
//! return, so nothing needs to hold on them.
//!
//! The solver is the `z3` command (or `$AYU_SMT`), fed SMT-LIB 2. A goal is
//! proved (no input breaks it), refuted with a counterexample (values of the
//! parameters that break it), or not checked: the function uses something
//! the verifier does not model yet (loops, `match`, strings, ...), or the
//! solver gave up.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::io::Write;
use std::process::{Command, Stdio};

use crate::ast::{BinOp, UnOp};
use crate::error::Span;
use crate::typeck::{Callee, SiteKind, TExpr, TExprKind, TFunc, TProgram};
use crate::types::{Ty, Types};

/// What became of one goal.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Proved,
    /// Parameter values (name, value) for which the goal fails.
    Refuted(Vec<(String, String)>),
    /// Not checked, and why.
    Unchecked(String),
}

#[derive(Debug, Clone)]
pub struct Goal {
    /// The function the goal is in.
    pub func: String,
    /// What must hold: `ensures result >= 1`, `'clamp' requires lo <= hi`.
    pub what: String,
    pub span: Span,
    pub outcome: Outcome,
}

/// Checks the goals of every function of the program that has any (the
/// prelude's aside).
pub fn verify(prog: &TProgram) -> Result<Vec<Goal>, String> {
    let solver = std::env::var("AYU_SMT").unwrap_or_else(|_| "z3".to_string());
    let mut goals = Vec::new();
    for (fi, f) in prog.funcs.iter().enumerate() {
        if f.closure || f.prelude || f.test.is_some() {
            continue;
        }
        let mut cx = Cx::new(prog, fi);
        match cx.function() {
            Ok(()) => {
                for g in std::mem::take(&mut cx.goals) {
                    let outcome = cx.solve(&solver, &g)?;
                    goals.push(Goal {
                        func: f.name.clone(),
                        what: g.what,
                        span: g.span,
                        outcome,
                    });
                }
            }
            Err(why) => {
                // The goals the function would have, all unchecked.
                for (what, span) in cx.goal_sites() {
                    goals.push(Goal {
                        func: f.name.clone(),
                        what,
                        span,
                        outcome: Outcome::Unchecked(format!(
                            "the verifier does not handle {why} yet"
                        )),
                    });
                }
            }
        }
    }
    // Instances of a generic function share their goals: keep the first
    // that fails, else the first.
    goals.sort_by_key(|g| (g.span.file, g.span.line, g.span.col));
    let mut out: Vec<Goal> = Vec::new();
    for g in goals {
        match out.last_mut() {
            Some(l) if l.span == g.span && l.what == g.what => {
                if l.outcome == Outcome::Proved {
                    *l = g;
                }
            }
            _ => out.push(g),
        }
    }
    Ok(out)
}

/// A goal before solving: `assert (not goal)` under the function's facts.
struct Pending {
    what: String,
    span: Span,
    /// The path condition and what must hold on it.
    path: String,
    goal: String,
    /// The assumptions made before the goal: those after it (that an
    /// `assert` held, that a divisor was not zero) do not hold on paths that
    /// stopped at the goal.
    assumed: usize,
}

/// The value of an expression, and the `return`s taken while evaluating it.
struct Val {
    /// `None` for `()`, and for values the verifier does not model (a
    /// `String`, say), which are fine as long as nothing inspects them.
    term: Option<String>,
    returns: Vec<(String, Option<String>)>,
}

impl Val {
    fn of(term: String) -> Val {
        Val {
            term: Some(term),
            returns: Vec::new(),
        }
    }
    fn none() -> Val {
        Val {
            term: None,
            returns: Vec::new(),
        }
    }
}

type Unsupported = String;

struct Cx<'p> {
    prog: &'p TProgram,
    f: &'p TFunc,
    /// SMT-LIB declarations, and facts that always hold (definitions, what
    /// the callees' contracts say).
    decls: Vec<String>,
    facts: Vec<String>,
    /// Facts that hold past some point of the function.
    assumptions: Vec<String>,
    /// Uninterpreted functions declared, by function index.
    ufs: HashMap<usize, String>,
    /// Current value of each local.
    env: HashMap<u32, String>,
    fresh: usize,
    goals: Vec<Pending>,
    /// Inside a contract clause: calls there are not goals.
    in_contract: bool,
    /// The uninterpreted sorts that stand for the types not modeled.
    opaque: RefCell<BTreeSet<String>>,
}

const BV: &str = "(_ BitVec 64)";

impl<'p> Cx<'p> {
    fn new(prog: &'p TProgram, fi: usize) -> Cx<'p> {
        Cx {
            prog,
            f: &prog.funcs[fi],
            decls: Vec::new(),
            facts: Vec::new(),
            assumptions: Vec::new(),
            ufs: HashMap::new(),
            env: HashMap::new(),
            fresh: 0,
            goals: Vec::new(),
            in_contract: false,
            opaque: RefCell::new(BTreeSet::new()),
        }
    }

    /// The SMT sort of a type. A type other than `Int` and `Bool` is an
    /// uninterpreted sort: its values can only be compared for equality,
    /// which is enough for pure functions over them.
    fn sort(&self, ty: Ty) -> Option<String> {
        match ty {
            t if t == Types::INT => Some(BV.into()),
            t if t == Types::BOOL => Some("Bool".into()),
            t if t == Types::UNIT || t == Types::NEVER => None,
            t => {
                let digits: String = format!("{t:?}")
                    .chars()
                    .filter(char::is_ascii_digit)
                    .collect();
                let n = format!("T{digits}");
                self.opaque.borrow_mut().insert(n.clone());
                Some(n)
            }
        }
    }

    /// `term`, or an arbitrary value of the type when it is not known.
    fn known(&mut self, term: Option<String>, ty: Ty) -> Option<String> {
        match term {
            Some(t) => Some(t),
            None => {
                let sort = self.sort(ty)?;
                Some(self.new_const(&sort))
            }
        }
    }

    fn name_of(&self, fi: usize) -> String {
        let n = &self.prog.funcs[fi].name;
        n.split('[').next().unwrap_or(n).to_string()
    }

    fn site_text(&self, site: u32) -> (String, Span) {
        let s = &self.prog.sites[site as usize - 1];
        (s.text.clone(), s.span)
    }

    /// The goals of the function, for reporting it as unchecked.
    fn goal_sites(&self) -> Vec<(String, Span)> {
        let mut out: Vec<(String, Span)> = self
            .f
            .ensures
            .iter()
            .map(|(site, _)| {
                let (text, span) = self.site_text(*site);
                (format!("ensures {text}"), span)
            })
            .collect();
        let mut calls = Vec::new();
        each(&self.f.body, &mut |e| match &e.kind {
            TExprKind::Call(Callee::Func(g), _) => {
                for (site, _) in &self.prog.funcs[*g].requires {
                    let (text, _) = self.site_text(*site);
                    calls.push((format!("'{}' requires {text}", self.name_of(*g)), e.span));
                }
            }
            TExprKind::Assert { site, .. } => {
                let s = &self.prog.sites[*site as usize - 1];
                if s.kind == SiteKind::Assert {
                    calls.push(("assert".to_string(), s.span));
                }
            }
            _ => {}
        });
        out.extend(calls);
        out
    }

    fn new_const(&mut self, sort: &str) -> String {
        self.fresh += 1;
        let n = format!("v{}", self.fresh);
        self.decls.push(format!("(declare-const {n} {sort})"));
        n
    }

    /// A constant equal to `term`, so that terms stay small.
    fn define(&mut self, sort: &str, term: String) -> String {
        let c = self.new_const(sort);
        self.facts.push(format!("(= {c} {term})"));
        c
    }

    fn function(&mut self) -> Result<(), Unsupported> {
        let f = self.f;
        for (i, ty) in f.params.iter().enumerate() {
            if let Some(sort) = self.sort(*ty) {
                let n = format!("p{i}");
                self.decls.push(format!("(declare-const {n} {sort})"));
                self.env.insert(i as u32, n);
            }
        }
        // The function's own `requires` hold on entry.
        self.in_contract = true;
        for (_, c) in &f.requires {
            let v = self.expr(c, "true")?;
            let t = v
                .term
                .ok_or("a `requires` clause the verifier cannot read")?;
            self.assumptions.push(t);
        }
        self.in_contract = false;
        let body = self.expr(&f.body, "true")?;
        // The result: the first `return` taken, else the body's value.
        let mut result = body.term;
        for (cond, value) in body.returns.into_iter().rev() {
            result = match (value, result) {
                (Some(v), Some(r)) => Some(format!("(ite {cond} {v} {r})")),
                (Some(v), None) => Some(v),
                (None, r) => r,
            };
        }
        if f.ensures.is_empty() {
            return Ok(());
        }
        let r = f.result_local.expect("ensures has a result local");
        if let Some(sort) = self.sort(f.ret) {
            let result = result.ok_or("a result the verifier cannot read")?;
            let c = self.define(&sort, result);
            self.env.insert(r, c);
        }
        self.in_contract = true;
        for (site, c) in &f.ensures {
            let (text, span) = self.site_text(*site);
            let v = self.expr(c, "true")?;
            let goal = v
                .term
                .ok_or("an `ensures` clause the verifier cannot read")?;
            self.goals.push(Pending {
                what: format!("ensures {text}"),
                span,
                path: "true".into(),
                goal,
                assumed: self.assumptions.len(),
            });
        }
        self.in_contract = false;
        Ok(())
    }

    /// Translates `e`, evaluated when `pc` holds.
    fn expr(&mut self, e: &TExpr, pc: &str) -> Result<Val, Unsupported> {
        use TExprKind as K;
        match &e.kind {
            K::Int(n) => Ok(Val::of(format!("#x{:016x}", *n as u64))),
            K::Bool(b) => Ok(Val::of(b.to_string())),
            K::Unit => Ok(Val::none()),
            K::Local(i) | K::Move(i) => Ok(Val {
                term: self.env.get(i).cloned(),
                returns: Vec::new(),
            }),
            K::SetLocal(i, v) => {
                let val = self.expr(v, pc)?;
                let term = self.known(val.term, v.ty);
                match (term, self.sort(v.ty)) {
                    (Some(t), Some(sort)) => {
                        let c = self.define(&sort, t);
                        self.env.insert(*i, c);
                    }
                    _ => {
                        self.env.remove(i);
                    }
                }
                Ok(Val {
                    term: None,
                    returns: val.returns,
                })
            }
            K::Unary(op, x) => {
                let v = self.expr(x, pc)?;
                let t = self.need(v.term, x)?;
                let term = match op {
                    UnOp::Neg if x.ty == Types::INT => format!("(bvneg {t})"),
                    UnOp::Not => format!("(not {t})"),
                    _ => return Err("arithmetic on Float".into()),
                };
                Ok(Val {
                    term: Some(term),
                    returns: v.returns,
                })
            }
            K::Binary(op, l, r) => self.binary(*op, l, r, pc),
            K::Block(stmts, tail) => {
                let mut pc = pc.to_string();
                let mut returns = Vec::new();
                for s in stmts {
                    let v = self.expr(s, &pc)?;
                    pc = after(&pc, &v.returns);
                    returns.extend(v.returns);
                }
                let mut term = None;
                if let Some(t) = tail {
                    let v = self.expr(t, &pc)?;
                    term = v.term;
                    returns.extend(v.returns);
                }
                Ok(Val { term, returns })
            }
            K::If(c, then, els) => {
                let cv = self.expr(c, pc)?;
                let ct = self.need(cv.term, c)?;
                let pc = after(pc, &cv.returns);
                let mut returns = cv.returns;
                let before = self.env.clone();
                let tv = self.expr(then, &and(&pc, &ct))?;
                let then_env = std::mem::replace(&mut self.env, before);
                let ev = match els {
                    Some(x) => self.expr(x, &and(&pc, &format!("(not {ct})")))?,
                    None => Val::none(),
                };
                let else_env = std::mem::take(&mut self.env);
                let then_ends = then.ty == Types::NEVER;
                let else_ends = els.as_ref().is_some_and(|x| x.ty == Types::NEVER);
                // Locals set differently on the two sides.
                self.env = match (then_ends, else_ends) {
                    (true, false) => else_env,
                    (false, true) => then_env,
                    _ => {
                        let mut env = HashMap::new();
                        for (k, a) in &then_env {
                            let Some(b) = else_env.get(k) else { continue };
                            let sort = self.local_sort(*k);
                            let v = if a == b {
                                a.clone()
                            } else {
                                match sort {
                                    Some(sort) => self.define(&sort, format!("(ite {ct} {a} {b})")),
                                    None => continue,
                                }
                            };
                            env.insert(*k, v);
                        }
                        env
                    }
                };
                returns.extend(tv.returns);
                returns.extend(ev.returns);
                let term = match (then_ends, else_ends, tv.term, ev.term) {
                    (_, true, Some(t), _) => Some(t),
                    (true, _, _, Some(e)) => Some(e),
                    (_, _, Some(t), Some(e)) => Some(format!("(ite {ct} {t} {e})")),
                    _ => None,
                };
                Ok(Val { term, returns })
            }
            K::Return(v) => {
                let (term, mut returns) = match v {
                    Some(x) => {
                        let v = self.expr(x, pc)?;
                        (v.term, v.returns)
                    }
                    None => (None, Vec::new()),
                };
                returns.push((pc.to_string(), term));
                Ok(Val {
                    term: None,
                    returns,
                })
            }
            K::Call(Callee::Func(g), args) => self.call(*g, args, e.span, pc),
            // `print` and the like: nothing the verifier models.
            K::Call(Callee::Builtin(_), args) if e.ty == Types::UNIT => {
                let mut returns = Vec::new();
                for a in args {
                    returns.extend(self.expr(a, pc)?.returns);
                }
                Ok(Val {
                    term: None,
                    returns,
                })
            }
            K::Assert { site, cond, .. } => {
                let v = self.expr(cond, pc)?;
                let t = self.need(v.term, cond)?;
                let s = &self.prog.sites[*site as usize - 1];
                if !self.in_contract {
                    let what = match s.kind {
                        SiteKind::AssertEq => "assert_eq",
                        _ => "assert",
                    };
                    self.goals.push(Pending {
                        what: what.into(),
                        span: s.span,
                        path: pc.to_string(),
                        goal: t.clone(),
                        assumed: self.assumptions.len(),
                    });
                }
                // Past it, it held.
                self.assumptions.push(format!("(=> {pc} {t})"));
                Ok(Val {
                    term: None,
                    returns: v.returns,
                })
            }
            // Values the verifier does not model: fine until inspected.
            K::Str(_) | K::Float(_) | K::Char(_) => Ok(Val::none()),
            other => Err(describe(other)),
        }
    }

    fn local_sort(&self, i: u32) -> Option<String> {
        let f = self.f;
        let ty = if (i as usize) < f.params.len() {
            f.params[i as usize]
        } else {
            *f.locals.get(i as usize - f.params.len())?
        };
        self.sort(ty)
    }

    fn need(&self, term: Option<String>, e: &TExpr) -> Result<String, Unsupported> {
        term.ok_or_else(|| {
            if e.ty == Types::INT || e.ty == Types::BOOL {
                "a value the verifier cannot follow".to_string()
            } else {
                "values other than Int and Bool".to_string()
            }
        })
    }

    fn binary(&mut self, op: BinOp, l: &TExpr, r: &TExpr, pc: &str) -> Result<Val, Unsupported> {
        let lv = self.expr(l, pc)?;
        let lt = self.need(lv.term, l)?;
        let pc_r = after(pc, &lv.returns);
        // `&&` and `||` evaluate their right side only sometimes.
        let rpc = match op {
            BinOp::And => and(&pc_r, &lt),
            BinOp::Or => and(&pc_r, &format!("(not {lt})")),
            _ => pc_r.clone(),
        };
        let rv = self.expr(r, &rpc)?;
        let rt = self.need(rv.term, r)?;
        let mut returns = lv.returns;
        returns.extend(rv.returns);
        if l.ty != Types::INT && l.ty != Types::BOOL {
            return Err("values other than Int and Bool".into());
        }
        let f = |name: &str| format!("({name} {lt} {rt})");
        let term = match op {
            BinOp::Add => f("bvadd"),
            BinOp::Sub => f("bvsub"),
            BinOp::Mul => f("bvmul"),
            BinOp::Div | BinOp::Rem => {
                // Division by zero, and MIN / -1, trap: past here they did not happen.
                let zero = format!("#x{:016x}", 0u64);
                self.assumptions
                    .push(format!("(=> {pc_r} (not (= {rt} {zero})))"));
                if op == BinOp::Div {
                    self.assumptions.push(format!(
                        "(=> {pc_r} (not (and (= {lt} #x8000000000000000) (= {rt} #xffffffffffffffff))))"
                    ));
                    f("bvsdiv")
                } else {
                    f("bvsrem")
                }
            }
            BinOp::Eq => f("="),
            BinOp::Ne => format!("(not (= {lt} {rt}))"),
            BinOp::Lt => f("bvslt"),
            BinOp::Le => f("bvsle"),
            BinOp::Gt => f("bvsgt"),
            BinOp::Ge => f("bvsge"),
            BinOp::And => f("and"),
            BinOp::Or => f("or"),
        };
        Ok(Val {
            term: Some(term),
            returns,
        })
    }

    fn call(&mut self, g: usize, args: &[TExpr], span: Span, pc: &str) -> Result<Val, Unsupported> {
        let mut pc = pc.to_string();
        let mut returns = Vec::new();
        let mut terms = Vec::new();
        for a in args {
            let v = self.expr(a, &pc)?;
            pc = after(&pc, &v.returns);
            returns.extend(v.returns);
            let t = self.known(v.term, a.ty);
            terms.push(t);
        }
        let callee = &self.prog.funcs[g];
        let name = self.name_of(g);
        // The callee's contract, over the arguments.
        let saved = std::mem::take(&mut self.env);
        let saved_contract = std::mem::replace(&mut self.in_contract, true);
        for (i, t) in terms.iter().enumerate() {
            if let Some(t) = t {
                self.env.insert(i as u32, t.clone());
            }
        }
        let mut requires = Vec::new();
        let mut result = Err("unsupported");
        for (site, c) in &callee.requires {
            let (text, _) = self.site_text(*site);
            let goal = self.expr(c, "true").ok().and_then(|v| v.term);
            requires.push((text, goal));
        }
        // The result: an application of the pure callee, or a fresh value.
        let sort = self.sort(callee.ret);
        if let Some(sort) = sort {
            let all: Option<Vec<String>> = terms.iter().cloned().collect();
            let term = match all {
                Some(all) if callee.effects.is_empty() => {
                    let uf = self.uf(g, &all, &sort);
                    match uf {
                        Some(uf) if all.is_empty() => uf,
                        Some(uf) => format!("({uf} {})", all.join(" ")),
                        None => self.new_const(&sort),
                    }
                }
                _ => self.new_const(&sort),
            };
            result = Ok(term);
        }
        if let (Ok(t), Some(r)) = (&result, callee.result_local) {
            self.env.insert(r, t.clone());
        }
        let mut ensures = Vec::new();
        for (_, c) in &callee.ensures {
            if let Ok(v) = self.expr(c, "true")
                && let Some(t) = v.term
            {
                ensures.push(t);
            }
        }
        self.env = saved;
        self.in_contract = saved_contract;
        let all_requires: Vec<String> = requires.iter().filter_map(|(_, g)| g.clone()).collect();
        let pre = all_requires
            .iter()
            .fold("true".to_string(), |acc, r| and(&acc, r));
        for t in ensures {
            self.facts.push(format!("(=> {pre} {t})"));
        }
        if !self.in_contract {
            for (text, goal) in requires {
                let what = format!("'{name}' requires {text}");
                match goal {
                    Some(goal) => self.goals.push(Pending {
                        what,
                        span,
                        path: pc.clone(),
                        goal,
                        assumed: self.assumptions.len(),
                    }),
                    // The clause reads what the verifier cannot follow.
                    None => return Err(format!("the arguments of '{name}'")),
                }
            }
        }
        Ok(Val {
            term: result.ok(),
            returns,
        })
    }

    /// The uninterpreted function for the pure function `g`, if its
    /// parameters are all modeled.
    fn uf(&mut self, g: usize, args: &[String], sort: &str) -> Option<String> {
        if let Some(n) = self.ufs.get(&g) {
            return Some(n.clone());
        }
        let callee = &self.prog.funcs[g];
        let sorts: Option<Vec<String>> = callee.params.iter().map(|t| self.sort(*t)).collect();
        let sorts = sorts?;
        if sorts.len() != args.len() {
            return None;
        }
        let n = format!("f{g}");
        self.decls
            .push(format!("(declare-fun {n} ({}) {sort})", sorts.join(" ")));
        self.ufs.insert(g, n.clone());
        Some(n)
    }

    /// Asks the solver whether the goal can fail.
    fn solve(&self, solver: &str, g: &Pending) -> Result<Outcome, String> {
        let mut script = String::from("(set-logic ALL)\n(set-option :timeout 5000)\n");
        for sort in self.opaque.borrow().iter() {
            script += &format!("(declare-sort {sort} 0)\n");
        }
        for d in &self.decls {
            script += d;
            script.push('\n');
        }
        for fact in self.facts.iter().chain(&self.assumptions[..g.assumed]) {
            script += &format!("(assert {fact})\n");
        }
        script += &format!("(assert (not (=> {} {})))\n(check-sat)\n", g.path, g.goal);
        let params: Vec<(String, String)> = self
            .f
            .param_names
            .iter()
            .enumerate()
            .filter(|(i, _)| {
                let ty = self.f.params[*i];
                ty == Types::INT || ty == Types::BOOL
            })
            .map(|(i, n)| (n.clone(), format!("p{i}")))
            .collect();
        if !params.is_empty() {
            let names: Vec<&str> = params.iter().map(|(_, p)| p.as_str()).collect();
            script += &format!("(get-value ({}))\n", names.join(" "));
        }
        let mut child = Command::new(solver)
            .args(["-in", "-smt2"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                format!("could not run the SMT solver `{solver}` ({e}); install Z3 (`brew install z3`, `apt install z3`) or set AYU_SMT")
            })?;
        child
            .stdin
            .take()
            .expect("piped stdin")
            .write_all(script.as_bytes())
            .map_err(|e| format!("writing to {solver}: {e}"))?;
        let out = child
            .wait_with_output()
            .map_err(|e| format!("running {solver}: {e}"))?;
        let text = String::from_utf8_lossy(&out.stdout);
        let mut lines = text.lines();
        Ok(match lines.next().map(str::trim) {
            Some("unsat") => Outcome::Proved,
            Some("sat") => {
                let rest: String = lines.collect::<Vec<_>>().join(" ");
                Outcome::Refuted(
                    params
                        .iter()
                        .map(|(name, p)| (name.clone(), value_of(&rest, p, self.f, name)))
                        .collect(),
                )
            }
            Some("unknown") | Some("timeout") => {
                Outcome::Unchecked("the solver could not decide it in time".into())
            }
            _ => {
                return Err(format!(
                    "unexpected answer from {solver}: {}{}",
                    text.trim(),
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
        })
    }
}

/// The value of constant `p` in a `(get-value ...)` answer, as Ayu writes it.
fn value_of(answer: &str, p: &str, f: &TFunc, name: &str) -> String {
    let key = format!("({p} ");
    let Some(at) = answer.find(&key) else {
        return "?".into();
    };
    let rest = &answer[at + key.len()..];
    let token: String = rest
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != ')')
        .collect();
    let i = f.param_names.iter().position(|n| n == name).unwrap_or(0);
    if f.params[i] == Types::BOOL {
        return token;
    }
    // `#x...` or `#b...`, as a signed 64-bit Int.
    let bits = if let Some(h) = token.strip_prefix("#x") {
        u64::from_str_radix(h, 16).ok()
    } else if let Some(b) = token.strip_prefix("#b") {
        u64::from_str_radix(b, 2).ok()
    } else {
        None
    };
    bits.map_or(token, |b| (b as i64).to_string())
}

/// The path condition after an expression that may have returned.
fn after(pc: &str, returns: &[(String, Option<String>)]) -> String {
    let mut pc = pc.to_string();
    for (cond, _) in returns {
        pc = and(&pc, &format!("(not {cond})"));
    }
    pc
}

fn and(a: &str, b: &str) -> String {
    match (a, b) {
        ("true", x) | (x, "true") => x.to_string(),
        _ => format!("(and {a} {b})"),
    }
}

/// Why an expression is not modeled yet.
fn describe(e: &TExprKind) -> String {
    use TExprKind as K;
    match e {
        K::While(..) | K::Break | K::Continue => "loops".into(),
        K::Match { .. } => "`match`".into(),
        K::Hole(_) => "holes".into(),
        K::Alloc { .. } | K::Load { .. } => "structs, enums or lists".into(),
        K::StrOp(..) | K::StrLen(_) | K::ToStr(_) => "strings".into(),
        K::Num(..) => "Float functions".into(),
        K::MakeClosure { .. } | K::CallClosure { .. } => "closures".into(),
        K::Call(Callee::Builtin(b), _) => format!("the builtin '{}'", b.name()),
        _ => "tasks or channels".into(),
    }
}

/// Calls `f` on `e` and every expression inside it.
fn each(e: &TExpr, f: &mut dyn FnMut(&TExpr)) {
    f(e);
    crate::typeck::for_each_child_ref(e, &mut |c| each(c, f));
}
