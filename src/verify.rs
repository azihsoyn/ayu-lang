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
//! `Int` is a mathematical integer. The program's `+`, `-`, `*`, `/` and `%`
//! fail where the result does not fit in 64 bits, so in a function with
//! anything to prove each of them gets a goal that it stays within 64 bits,
//! and past it the two agree. (`wrapping_add` and the like are the result
//! modulo 2^64, and `bit_and`, the shifts and the like are exact on the 64
//! bits, through SMT bit-vectors.) Paths that trap (division by zero, overflow) do not return,
//! so nothing needs to hold on them.
//!
//! The solver is the `z3` command (or `$AYU_SMT`), fed SMT-LIB 2. A goal is
//! proved (no input breaks it), refuted with a counterexample (values of the
//! parameters that break it), or not checked: the function uses something
//! the verifier does not model yet (closures, tasks, ...), or the solver
//! gave up. Structs and enums are SMT datatypes, one per instance of a
//! generic type. `AYU_SMT_DUMP=1` prints each script sent to the solver.
//!
//! A `List`'s length is a recursive function over its datatype, so
//! `xs.len()` follows `Cons` and `Nil` exactly. A `String` is an SMT string;
//! its length in bytes (what `s.len()` gives; the solver counts characters)
//! is the function `blen`, known exactly for literals and concatenations and
//! between one and four bytes a character elsewhere. Every length is at most
//! [`MAX_LEN`]: a value in Wasm's 32-bit memory has fewer elements than the
//! memory has bytes.
//!
//! An `Array[T]` is a datatype of its length and an SMT array from index to
//! element, so `at`, `set`, `push`, `pop` and `len()` mean exactly what they
//! do at run time, and the index checks of `at` and `set` are goals. An
//! array has at most [`ARR_MAX`] elements, as the allocator allows.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Write;
use std::process::{Command, Stdio};

use crate::ast::{BinOp, UnOp};
use crate::error::Span;
use crate::typeck::{
    ARRAY, AdtKind, ArrayOp, BYTES, Callee, NumOp, SLOT, SiteKind, TArm, TExpr, TExprKind, TFunc,
    TPat, TProgram,
};
use crate::types::{Ty, TyKind, Types};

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
    /// What must hold: `ensures result >= 1`, `'clamp' requires lo <= hi`,
    /// `` `+` does not overflow ``.
    pub what: String,
    /// The goal is that arithmetic does not overflow.
    pub overflow: bool,
    /// The run-time check the goal stands for, if any: the clause's site.
    pub site: Option<u32>,
    pub span: Span,
    pub outcome: Outcome,
    /// A counterexample that may rest on a call the verifier reads only by
    /// its contract: it may not break the goal when run.
    pub guessed: bool,
}

impl Goal {
    /// The operator of an overflow goal (`` `+` does not overflow ``).
    fn overflow_op(&self) -> Option<&str> {
        self.what
            .strip_suffix("` does not overflow")
            .and_then(|x| x.strip_prefix('`'))
    }

    /// The method of a shift's goal (`` `shift_left` shifts by 0 to 63 ``).
    fn shift_method(&self) -> Option<&str> {
        self.what
            .strip_suffix("` shifts by 0 to 63")
            .and_then(|x| x.strip_prefix('`'))
    }

    /// The goal and what became of it, as `ayu check --verify` prints it
    /// after the position: `might fail: ensures result >= 0 (abs), e.g. when
    /// x = -1`.
    pub fn describe(&self) -> String {
        let (what, func) = (&self.what, &self.func);
        match &self.outcome {
            Outcome::Proved => format!("proved: {what} ({func})"),
            Outcome::Refuted(values) => {
                let values: Vec<String> =
                    values.iter().map(|(n, v)| format!("{n} = {v}")).collect();
                let with = if values.is_empty() {
                    String::new()
                } else if self.guessed {
                    format!(
                        "; a case found with calls the verifier reads only by their contracts, which may not be real: when {}",
                        values.join(", ")
                    )
                } else {
                    format!(", e.g. when {}", values.join(", "))
                };
                match self.overflow_op() {
                    Some(op) => format!("might trap: `{op}` overflows ({func}){with}"),
                    None => match self.shift_method() {
                        Some(m) => format!(
                            "might trap: `{m}` shifts by an amount outside 0 to 63 ({func}){with}"
                        ),
                        None => format!("might fail: {what} ({func}){with}"),
                    },
                }
            }
            Outcome::Unchecked(why) => format!("not checked: {what} ({func}): {why}"),
        }
    }

    /// The goal's parts, for JSON: its kind (`ensures`, `requires`,
    /// `assert`, `assert_eq`, `invariant`, `decreases`, `overflow` or
    /// `shift`), the callee whose `requires` it is, the clause (or the
    /// operator, for `overflow`, and the method, for `shift`), and for loop clauses which part of the proof it is
    /// (`on entry`, `kept by each pass`, `at least 0`, `goes down`).
    pub fn parts(&self) -> (&str, Option<&str>, &str, Option<&str>) {
        let w = self.what.as_str();
        if let Some(op) = self.overflow_op() {
            return ("overflow", None, op, None);
        }
        if let Some(m) = self.shift_method() {
            return ("shift", None, m, None);
        }
        if let Some(rest) = w.strip_prefix('\'')
            && let Some((callee, clause)) = rest.split_once("' requires ")
        {
            return ("requires", Some(callee), clause, None);
        }
        let (kind, rest) = w.split_once(' ').unwrap_or((w, ""));
        let (kind, rest) = match kind {
            "ensures" | "invariant" | "decreases" => (kind, rest),
            _ => (w, ""),
        };
        match (kind, rest.rsplit_once(": ")) {
            ("invariant" | "decreases", Some((clause, part))) => (kind, None, clause, Some(part)),
            _ => (kind, None, rest, None),
        }
    }

    /// The goal as a JSON object.
    pub fn json(&self) -> String {
        use crate::json::quote;
        let (kind, callee, clause, part) = self.parts();
        let opt = |x: Option<&str>| x.map_or_else(|| "null".to_string(), quote);
        let (outcome, extra) = match &self.outcome {
            Outcome::Proved => ("proved", String::new()),
            Outcome::Refuted(values) => {
                let vs: Vec<String> = values
                    .iter()
                    .map(|(n, v)| format!("{{\"name\":{},\"value\":{}}}", quote(n), quote(v)))
                    .collect();
                (
                    "might_fail",
                    format!(
                        ",\"counterexample\":[{}],\"exact\":{}",
                        vs.join(","),
                        !self.guessed
                    ),
                )
            }
            Outcome::Unchecked(why) => ("unchecked", format!(",\"reason\":{}", quote(why))),
        };
        format!(
            "{{\"function\":{},\"kind\":{},\"callee\":{},\"clause\":{},\"part\":{},\"line\":{},\"col\":{},\"outcome\":{}{extra}}}",
            quote(&self.func),
            quote(kind),
            opt(callee),
            quote(clause),
            opt(part),
            self.span.line,
            self.span.col,
            quote(outcome),
        )
    }
}

/// Checks the goals of every function of the program that has any (the
/// prelude's aside).
pub fn verify(prog: &TProgram) -> Result<Vec<Goal>, String> {
    verify_where(prog, &|_| true, false)
}

/// How many functions of each package [`verify_program`] left out.
pub type Unreached = Vec<(String, usize)>;

/// What `ayu check --verify` checks of a program: every function of its
/// own packages, and those of the packages it imports that its own can
/// reach (through calls, spawns, closures and contracts). A goal in a
/// function the program never reaches cannot fail in it, and a package
/// such as std/http has far more of them than one program uses. Beside
/// the goals, how many functions of each package were left out.
pub fn verify_program(prog: &TProgram) -> Result<(Vec<Goal>, Unreached), String> {
    let reached = reached(prog);
    let goals = verify_where(prog, &|fi| reached[fi], false)?;
    let mut left: Vec<(String, usize)> = Vec::new();
    for (fi, f) in prog.funcs.iter().enumerate() {
        if reached[fi] || f.closure || f.prelude || f.test.is_some() {
            continue;
        }
        match left.iter_mut().find(|(p, _)| *p == f.package) {
            Some((_, n)) => *n += 1,
            None => left.push((f.package.clone(), 1)),
        }
    }
    Ok((goals, left))
}

/// The goals of the standard packages' functions in `prog`, for
/// [`crate::std_proofs`]. Every function gets overflow goals here, even
/// one with nothing else to prove: each proved is a check left out of
/// every program, and one not proved only stays in, as it was.
pub fn verify_std(prog: &TProgram) -> Result<Vec<Goal>, String> {
    verify_where(prog, &|fi| prog.funcs[fi].package.starts_with("std/"), true)
}

/// Whether code of `package` is the program's own: its main package or
/// one of its module's, not a standard one or a dependency's (whose path
/// starts with a host, `github.com/...`).
fn own(package: &str) -> bool {
    !package.starts_with("std/") && !package.split('/').next().is_some_and(|h| h.contains('.'))
}

/// The functions the program's own packages reach, theirs included.
fn reached(prog: &TProgram) -> Vec<bool> {
    let mut live = vec![false; prog.funcs.len()];
    let mut work: Vec<usize> = (0..prog.funcs.len())
        .filter(|&i| own(&prog.funcs[i].package) && !prog.funcs[i].prelude)
        .collect();
    for &i in &work {
        live[i] = true;
    }
    let mut found = Vec::new();
    while let Some(i) = work.pop() {
        let f = &prog.funcs[i];
        for e in std::iter::once(&f.body).chain(
            f.requires
                .iter()
                .chain(&f.ensures)
                .chain(&f.same)
                .map(|(_, c)| c),
        ) {
            each(e, &mut |e| match &e.kind {
                TExprKind::Call(Callee::Func(j), _)
                | TExprKind::Spawn {
                    callee: Callee::Func(j),
                    ..
                } => found.push(*j),
                TExprKind::MakeClosure { func, .. } => found.push(*func),
                _ => {}
            });
        }
        for j in found.drain(..) {
            if !live[j] {
                live[j] = true;
                work.push(j);
            }
        }
    }
    live
}

/// The overflow goals (what, where, site), by function, that a function has
/// in common with others, where one of them has goals. Instances of a
/// generic function share their checks, and a check is left out of all of
/// them or of none: what one proves must be asked of each, also of one that
/// has nothing else to prove (its type's method has no `requires`, say).
fn shared_overflow(
    prog: &TProgram,
    types: &RefCell<Types>,
) -> HashMap<usize, Vec<(String, Span, u32)>> {
    let sites: HashMap<Span, u32> = prog
        .sites
        .iter()
        .enumerate()
        .filter(|(_, s)| s.kind == SiteKind::Overflow)
        .map(|(i, s)| (s.span, i as u32 + 1))
        .collect();
    let mut at: HashMap<Span, BTreeSet<usize>> = HashMap::new();
    let mut ops: HashMap<usize, Vec<(String, Span, u32)>> = HashMap::new();
    for (fi, f) in prog.funcs.iter().enumerate() {
        if f.closure || f.prelude || f.test.is_some() || f.import.is_some() {
            continue;
        }
        each(&f.body, &mut |e| {
            let op = match &e.kind {
                TExprKind::Binary(BinOp::Add, l, _) if l.ty == Types::INT => "+",
                TExprKind::Binary(BinOp::Sub, l, _) if l.ty == Types::INT => "-",
                TExprKind::Binary(BinOp::Mul, l, _) if l.ty == Types::INT => "*",
                TExprKind::Unary(UnOp::Neg, x) if x.ty == Types::INT => "-",
                _ => return,
            };
            if let Some(site) = sites.get(&e.span) {
                at.entry(e.span).or_default().insert(fi);
                let what = format!("`{op}` does not overflow");
                ops.entry(fi).or_default().push((what, e.span, *site));
            }
        });
    }
    at.retain(|_, funcs| funcs.len() > 1);
    let mut has_goals: HashMap<usize, bool> = HashMap::new();
    for fi in at.values().flatten() {
        has_goals
            .entry(*fi)
            .or_insert_with(|| !Cx::new(prog, *fi, types).goal_sites().is_empty());
    }
    at.retain(|_, funcs| funcs.iter().any(|fi| has_goals[fi]));
    ops.retain(|_, found| {
        found.retain(|(_, span, _)| at.contains_key(span));
        !found.is_empty()
    });
    ops
}

/// Whether a later pass over a function has the goals of the one before, in
/// the same order.
fn same_goals(later: &[Pending], found: &[(Pending, Outcome)]) -> bool {
    later.len() == found.len()
        && later
            .iter()
            .zip(found)
            .all(|(a, (b, _))| a.site == b.site && a.what == b.what)
}

/// The goals of the functions `keep` takes.
fn verify_where(
    prog: &TProgram,
    keep: &dyn Fn(usize) -> bool,
    all_overflow: bool,
) -> Result<Vec<Goal>, String> {
    let solver = std::env::var("AYU_SMT").unwrap_or_else(|_| "z3".to_string());
    let mut goals = Vec::new();
    // Field types of generic structs and enums are substituted, which may
    // need types the program did not.
    let types = RefCell::new(prog.types.clone());
    let shared = shared_overflow(prog, &types);
    for (fi, f) in prog.funcs.iter().enumerate() {
        if f.closure || f.prelude || f.test.is_some() || !keep(fi) {
            continue;
        }
        let all_overflow = all_overflow || shared.contains_key(&fi);
        let mut cx = Cx::new(prog, fi, &types);
        cx.all_overflow = all_overflow;
        if f.import.is_some() {
            // The host's code is not Ayu: its `ensures` are checked at run
            // time, and callers assume them (§10.1).
            for (what, span, site) in cx.goal_sites() {
                goals.push(Goal {
                    func: f.name.clone(),
                    overflow: false,
                    site: Some(site),
                    what,
                    span,
                    outcome: Outcome::Unchecked(
                        "an `extern` function: the host computes the result, so this is checked at run time".to_string(),
                    ),
                    guessed: false,
                });
            }
            continue;
        }
        let deadline = std::time::Instant::now() + budget();
        cx.deadline = Some(deadline);
        // A package's public function is asked first by its callees'
        // contracts alone, and only for what that leaves with their bodies
        // read through: the bodies make larger formulas, which can cost a
        // proof that the contracts give in time.
        let contracts_first = !f.package.is_empty() && !f.name.contains(':');
        cx.reads = !contracts_first;
        match cx.function() {
            Ok(()) => {
                // Loops whose invariants were not written may have some the
                // verifier can find: a second pass looks for them, only
                // where the first left something unproved.
                let loops = {
                    let mut any = false;
                    each(&f.body, &mut |e| {
                        any |= matches!(e.kind, TExprKind::While(..))
                    });
                    any
                };
                // So the first is short there: without the invariants, a
                // goal may have no proof to find, and the solver looking
                // for one would use up the time the second needs.
                if loops {
                    cx.timeout_ms = FIRST_PASS_MS;
                }
                let mut found = Vec::new();
                let mut guessed = Vec::new();
                for g in std::mem::take(&mut cx.goals) {
                    let outcome = cx.solve(&solver, &g)?;
                    guessed.push(cx.guessed.get());
                    found.push((g, outcome));
                }
                // A goal refuted without the invariants the second pass
                // looks for may hold: when it cannot look, or does not find
                // them in time, the goal is unchecked, not refuted, so that
                // the answer does not hang on the machine's load.
                let mut looked = !loops;
                if loops
                    && std::time::Instant::now() < deadline
                    && found.iter().any(|(_, o)| *o != Outcome::Proved)
                {
                    let mut again = Cx::new(prog, fi, &types);
                    again.all_overflow = all_overflow;
                    again.infer = true;
                    again.reads = !contracts_first;
                    again.deadline = Some(deadline);
                    if again.function().is_ok() {
                        let second = std::mem::take(&mut again.goals);
                        // The same goals, in the same order: each keeps the
                        // first pass's proof, else takes the second's answer.
                        if same_goals(&second, &found) {
                            for ((g, (_, outcome)), guessed) in
                                second.iter().zip(found.iter_mut()).zip(guessed.iter_mut())
                            {
                                if *outcome != Outcome::Proved {
                                    *outcome = again.solve(&solver, g)?;
                                    *guessed = again.guessed.get();
                                }
                            }
                            looked = !again.lost;
                        }
                    }
                } else if loops {
                    looked = found.iter().all(|(_, o)| *o == Outcome::Proved);
                }
                if !looked {
                    for (_, outcome) in &mut found {
                        if matches!(outcome, Outcome::Refuted(_)) {
                            *outcome = Outcome::Unchecked(
                                "a loop's invariants could not be worked out in time".into(),
                            );
                        }
                    }
                }
                if contracts_first
                    && std::time::Instant::now() < deadline
                    && found.iter().any(|(_, o)| *o != Outcome::Proved)
                {
                    let mut again = Cx::new(prog, fi, &types);
                    again.all_overflow = all_overflow;
                    again.infer = loops;
                    again.deadline = Some(deadline);
                    if again.function().is_ok() {
                        let last = std::mem::take(&mut again.goals);
                        if same_goals(&last, &found) {
                            for ((g, (_, outcome)), guessed) in
                                last.iter().zip(found.iter_mut()).zip(guessed.iter_mut())
                            {
                                if *outcome == Outcome::Proved {
                                    continue;
                                }
                                let answer = again.solve(&solver, g)?;
                                let better = match answer {
                                    Outcome::Proved => true,
                                    Outcome::Refuted(_) => !again.lost,
                                    Outcome::Unchecked(_) => false,
                                };
                                if better {
                                    *outcome = answer;
                                    *guessed = again.guessed.get();
                                }
                            }
                        }
                    }
                }
                for ((g, outcome), guessed) in found.into_iter().zip(guessed) {
                    goals.push(Goal {
                        func: f.name.clone(),
                        overflow: g.what.ends_with("does not overflow"),
                        site: g.site,
                        what: g.what,
                        span: g.span,
                        guessed: guessed && matches!(outcome, Outcome::Refuted(_)),
                        outcome,
                    });
                }
            }
            Err(why) => {
                // The goals the function would have, all unchecked: of its
                // overflows, those another instance may prove.
                let sites = cx.goal_sites().into_iter().map(|g| (g, false));
                let shared = shared.get(&fi).into_iter().flatten().cloned();
                for ((what, span, site), overflow) in sites.chain(shared.map(|g| (g, true))) {
                    goals.push(Goal {
                        func: f.name.clone(),
                        overflow,
                        site: Some(site),
                        what,
                        span,
                        outcome: Outcome::Unchecked(format!(
                            "the verifier does not handle {why} yet"
                        )),
                        guessed: false,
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

/// Whether a function's contract decides its result (`ayu check
/// --coverage`).
#[derive(Debug, Clone)]
pub struct Coverage {
    pub func: String,
    /// The function's declaration.
    pub span: Span,
    pub outcome: Covered,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Covered {
    /// For any arguments that meet `requires`, one result at most meets
    /// every `ensures`.
    Determined,
    /// Arguments, and two different results that both meet the contract.
    Open {
        args: Vec<(String, String)>,
        results: (String, String),
    },
    /// Not checked, and why.
    Unchecked(String),
}

impl Coverage {
    /// As `ayu check --coverage` prints it after the position.
    pub fn describe(&self) -> String {
        let func = &self.func;
        match &self.outcome {
            Covered::Determined => format!("determined: the contract of '{func}' fixes its result"),
            Covered::Open { args, results } => {
                let args: Vec<String> = args.iter().map(|(n, v)| format!("{n} = {v}")).collect();
                let when = if args.is_empty() {
                    String::new()
                } else {
                    format!(" when {}", args.join(", "))
                };
                format!(
                    "open: the contract of '{func}' allows more than one result; e.g.{when}, both {} and {} meet it",
                    results.0, results.1
                )
            }
            Covered::Unchecked(why) => format!("not checked: '{func}': {why}"),
        }
    }

    pub fn json(&self) -> String {
        use crate::json::quote;
        let pairs = |xs: &[(String, String)]| -> String {
            let xs: Vec<String> = xs
                .iter()
                .map(|(n, v)| format!("{{\"name\":{},\"value\":{}}}", quote(n), quote(v)))
                .collect();
            format!("[{}]", xs.join(","))
        };
        let (outcome, extra) = match &self.outcome {
            Covered::Determined => ("determined", String::new()),
            Covered::Open { args, results } => (
                "open",
                format!(
                    ",\"arguments\":{},\"results\":[{},{}]",
                    pairs(args),
                    quote(&results.0),
                    quote(&results.1)
                ),
            ),
            Covered::Unchecked(why) => ("unchecked", format!(",\"reason\":{}", quote(why))),
        };
        format!(
            "{{\"function\":{},\"line\":{},\"col\":{},\"outcome\":{}{extra}}}",
            quote(&self.func),
            self.span.line,
            self.span.col,
            quote(outcome)
        )
    }
}

/// For each function with `ensures` (the prelude's aside), whether its
/// contract alone decides its result: whether two different results can
/// both meet every `ensures` for the same arguments, under `requires`. The
/// body is not read: this measures the specification, not the code.
pub fn coverage(prog: &TProgram) -> Result<Vec<Coverage>, String> {
    let solver = std::env::var("AYU_SMT").unwrap_or_else(|_| "z3".to_string());
    let types = RefCell::new(prog.types.clone());
    let mut out: Vec<Coverage> = Vec::new();
    for (fi, f) in prog.funcs.iter().enumerate() {
        if f.closure || f.prelude || f.test.is_some() || f.ensures.is_empty() {
            continue;
        }
        // Instances of a generic function share their contract.
        if out.iter().any(|c| c.span == f.span) {
            continue;
        }
        let mut cx = Cx::new(prog, fi, &types);
        let outcome = match cx.contract_pair() {
            Ok(query) => cx.solve_open(&solver, &query)?,
            Err(why) => Covered::Unchecked(format!("the verifier does not handle {why} yet")),
        };
        let name = f.name.split('[').next().unwrap_or(&f.name).to_string();
        out.push(Coverage {
            func: name,
            span: f.span,
            outcome,
        });
    }
    out.sort_by_key(|c| (c.span.file, c.span.line, c.span.col));
    Ok(out)
}

/// How two versions of a pure function compare ([`relate`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Relation {
    /// For every argument both versions accept (their `requires`), they
    /// fail on the same arguments, and return the same result otherwise.
    Same,
    /// Arguments where they differ, and what each version does there: its
    /// result, or `fails`.
    Different {
        args: Vec<(String, String)>,
        old: String,
        new: String,
    },
    Unchecked(String),
}

/// Compares function `fo` of `old` with `fnew` of `new`, which take the
/// same parameter types and return the same type. Calls to functions of the
/// same name are assumed to give the same results in both (each is
/// compared on its own), so for recursion this is partial equivalence.
/// `Int` is a mathematical integer here: whether either overflows is for
/// `--verify`.
/// The least and greatest element of the array sorts either version keeps a
/// range of (see `Cx::range`), declared once for both.
fn range_decls(a: &Cx, b: &Cx) -> String {
    let sorts: BTreeSet<String> = a
        .ranged
        .borrow()
        .iter()
        .chain(b.ranged.borrow().iter())
        .cloned()
        .collect();
    sorts
        .iter()
        .map(|s| format!("(declare-fun lo_{s} ({s}) Int)\n(declare-fun hi_{s} ({s}) Int)\n"))
        .collect()
}

pub fn relate(old: &TProgram, fo: usize, new: &TProgram, fnew: usize) -> Result<Relation, String> {
    let solver = std::env::var("AYU_SMT").unwrap_or_else(|_| "z3".to_string());
    let (to, tn) = (
        RefCell::new(old.types.clone()),
        RefCell::new(new.types.clone()),
    );
    let mut a = Cx::new(old, fo, &to);
    a.prefix = "o_";
    let mut b = Cx::new(new, fnew, &tn);
    b.prefix = "n_";
    let (ra, rb) = match (a.body_result(), b.body_result()) {
        (Ok(ra), Ok(rb)) => (ra, rb),
        (Err(why), _) | (_, Err(why)) => {
            return Ok(Relation::Unchecked(format!(
                "the verifier does not handle {why} yet"
            )));
        }
    };
    let (Some(sort), Some(ra), Some(rb)) = (a.sort(a.f.ret), ra, rb) else {
        return Ok(Relation::Unchecked(
            "its result is of a type the verifier does not model".into(),
        ));
    };
    let ((da, shapes), (db, _)) = (a.datatypes(), b.datatypes());
    let datatypes = match (da.is_empty(), db.is_empty()) {
        (true, _) => db,
        (_, true) => da,
        _ if da == db => da,
        _ => {
            return Ok(Relation::Unchecked(
                "the versions use different structs or enums".into(),
            ));
        }
    };
    let mut script = String::from("(set-logic ALL)\n(set-option :timeout 5000)\n");
    script += &smt_preamble();
    let opaque: BTreeSet<String> = a
        .opaque
        .borrow()
        .iter()
        .chain(b.opaque.borrow().iter())
        .cloned()
        .collect();
    for sort in &opaque {
        script += &format!("(declare-sort {sort} 0)\n");
    }
    script += &datatypes;
    script += &range_decls(&a, &b);
    let mut seen = BTreeSet::new();
    for d in a.decls.iter().chain(&b.decls) {
        if seen.insert(d.clone()) {
            script += d;
            script.push('\n');
        }
    }
    for fact in a.facts.iter().chain(&b.facts) {
        script += &format!("(assert {fact})\n");
    }
    // The first assumptions are the `requires`; the rest say that no
    // failure (a division by zero, a broken assertion or callee
    // precondition) happened, but for those known of the values made.
    for cx in [&a, &b] {
        for (i, r) in cx.assumptions.iter().enumerate() {
            if i < cx.entry || cx.given.contains(&i) {
                script += &format!("(assert {r})\n");
            }
        }
    }
    let ok = |cx: &Cx| {
        let xs: Vec<&str> = (cx.entry..cx.assumptions.len())
            .filter(|i| !cx.given.contains(i))
            .map(|i| cx.assumptions[i].as_str())
            .collect();
        match &xs[..] {
            [] => "true".to_string(),
            [x] => x.to_string(),
            xs => format!("(and {})", xs.join(" ")),
        }
    };
    script += &format!(
        "(declare-const o_ok Bool)\n(declare-const n_ok Bool)\n(assert (= o_ok {}))\n(assert (= n_ok {}))\n",
        ok(&a),
        ok(&b)
    );
    script += &format!(
        "(declare-const o_res {sort})\n(declare-const n_res {sort})\n(assert (= o_res {ra}))\n(assert (= n_res {rb}))\n"
    );
    script += "(assert (not (and (= o_ok n_ok) (=> o_ok (= o_res n_res)))))\n(check-sat)\n";
    let params: Vec<(String, String)> =
        b.f.param_names
            .iter()
            .enumerate()
            .filter(|(i, _)| b.env.contains_key(&(*i as u32)))
            .map(|(i, n)| (n.clone(), format!("p{i}")))
            .collect();
    let mut wanted: Vec<&str> = params.iter().map(|(_, p)| p.as_str()).collect();
    wanted.extend(["o_res", "n_res", "o_ok", "n_ok"]);
    script += &format!("(get-value ({}))\n", wanted.join(" "));
    if std::env::var_os("AYU_SMT_DUMP").is_some() {
        eprintln!("; diff {}\n{script}", b.f.name);
    }
    let text = run_smt(&solver, &script)?;
    let mut lines = text.lines();
    Ok(match lines.next().map(str::trim) {
        Some("unsat") => Relation::Same,
        Some("sat") if a.approx || b.approx => Relation::Unchecked(
            "they may differ, but the verifier only approximates some of the values (past a loop, or from an operation it does not compute), so the difference it found may not be real".into(),
        ),
        Some("sat") => {
            let rest: String = lines.collect::<Vec<_>>().join(" ");
            let value = |p: &str| value_of(&rest, p, &shapes);
            let does = |ok: &str, res: &str| {
                if value(ok) == "false" {
                    "fails".to_string()
                } else {
                    format!("returns {}", value(res))
                }
            };
            Relation::Different {
                args: params.iter().map(|(n, p)| (n.clone(), value(p))).collect(),
                old: does("o_ok", "o_res"),
                new: does("n_ok", "n_res"),
            }
        }
        Some("unknown") | Some("timeout") => {
            Relation::Unchecked("the solver could not decide it in time".into())
        }
        _ => Relation::Unchecked(format!(
            "the solver did not take it: {}",
            text.lines().next().unwrap_or("").trim()
        )),
    })
}

/// Whether one set of contract clauses implies another ([`contracts`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Implied {
    Holds,
    /// Arguments where it does not hold (then `result`, for a
    /// postcondition).
    Fails(Vec<(String, String)>),
    Unknown(String),
}

/// Compares the contracts of function `fo` of `old` with `fnew` of `new`,
/// which take the same parameter types and return the same type, as a
/// caller written against the old version sees them (`ayu compat`, SPEC
/// §7.1). First, whether the new version asks no more: `old.requires ⇒
/// new.requires`. Second, whether it promises no less: under both versions'
/// `requires`, `new.ensures ⇒ old.ensures`. The bodies are not read.
///
/// A function a contract calls is a different unknown function in each
/// version (its body may have changed), constrained only by its contract
/// there: a proof holds whatever it does, but a counterexample may not be
/// real, so it is reported as unknown.
pub fn contracts(
    old: &TProgram,
    fo: usize,
    new: &TProgram,
    fnew: usize,
) -> Result<(Implied, Implied), String> {
    let solver = std::env::var("AYU_SMT").unwrap_or_else(|_| "z3".to_string());
    let (to, tn) = (
        RefCell::new(old.types.clone()),
        RefCell::new(new.types.clone()),
    );
    let mut a = Cx::new(old, fo, &to);
    a.prefix = "o_";
    a.ufs_per_version = true;
    let mut b = Cx::new(new, fnew, &tn);
    b.prefix = "n_";
    b.ufs_per_version = true;
    let ((oreq, oens), (nreq, nens)) = match (a.contract_terms(), b.contract_terms()) {
        (Ok(x), Ok(y)) => (x, y),
        (Err(why), _) | (_, Err(why)) => {
            let why = Implied::Unknown(format!("the verifier does not handle {why} yet"));
            return Ok((why.clone(), why));
        }
    };
    let ((da, shapes), (db, _)) = (a.datatypes(), b.datatypes());
    let datatypes = match (da.is_empty(), db.is_empty()) {
        (true, _) => db,
        (_, true) => da,
        _ if da == db => da,
        _ => {
            let why = Implied::Unknown("the versions use different structs or enums".into());
            return Ok((why.clone(), why));
        }
    };
    let mut preamble = String::from("(set-logic ALL)\n(set-option :timeout 5000)\n");
    preamble += &smt_preamble();
    let opaque: BTreeSet<String> = a
        .opaque
        .borrow()
        .iter()
        .chain(b.opaque.borrow().iter())
        .cloned()
        .collect();
    for sort in &opaque {
        preamble += &format!("(declare-sort {sort} 0)\n");
    }
    preamble += &datatypes;
    preamble += &range_decls(&a, &b);
    let mut seen = BTreeSet::new();
    for d in a.decls.iter().chain(&b.decls) {
        if seen.insert(d.clone()) {
            preamble += d;
            preamble.push('\n');
        }
    }
    for fact in a.facts.iter().chain(&b.facts) {
        preamble += &format!("(assert {fact})\n");
    }
    let all = |xs: &[String]| match xs {
        [] => "true".to_string(),
        [x] => x.clone(),
        xs => format!("(and {})", xs.join(" ")),
    };
    let params: Vec<(String, String)> =
        b.f.param_names
            .iter()
            .enumerate()
            .filter(|(i, _)| b.env.contains_key(&(*i as u32)))
            .map(|(i, n)| (n.clone(), format!("p{i}")))
            .collect();
    let guessed = a.approx || b.approx || !a.ufs.is_empty() || !b.ufs.is_empty();
    let ask = |assertions: Vec<String>, extra: &[&str]| -> Result<Implied, String> {
        let mut script = preamble.clone();
        for x in assertions {
            script += &format!("(assert {x})\n");
        }
        script += "(check-sat)\n";
        let mut wanted: Vec<&str> = params.iter().map(|(_, p)| p.as_str()).collect();
        wanted.extend(extra);
        if !wanted.is_empty() {
            script += &format!("(get-value ({}))\n", wanted.join(" "));
        }
        if std::env::var_os("AYU_SMT_DUMP").is_some() {
            eprintln!("; compat {}\n{script}", b.f.name);
        }
        let text = run_smt(&solver, &script)?;
        let mut lines = text.lines();
        Ok(match lines.next().map(str::trim) {
            Some("unsat") => Implied::Holds,
            Some("sat") if guessed => Implied::Unknown(
                "the solver found a case, but the contracts call functions (or use values) it only approximates, so the case may not be real".into(),
            ),
            Some("sat") => {
                let rest: String = lines.collect::<Vec<_>>().join(" ");
                let mut values: Vec<(String, String)> = params
                    .iter()
                    .map(|(n, p)| (n.clone(), value_of(&rest, p, &shapes)))
                    .collect();
                for x in extra {
                    values.push(("result".into(), value_of(&rest, x, &shapes)));
                }
                Implied::Fails(values)
            }
            Some("unknown") | Some("timeout") => {
                Implied::Unknown("the solver could not decide it in time".into())
            }
            _ => Implied::Unknown(format!(
                "the solver did not take it: {}",
                text.lines().next().unwrap_or("").trim()
            )),
        })
    };
    let pre = if nreq.is_empty() {
        Implied::Holds
    } else {
        ask(vec![all(&oreq), format!("(not {})", all(&nreq))], &[])?
    };
    let post = if oens.is_empty() {
        Implied::Holds
    } else {
        ask(
            vec![
                all(&oreq),
                all(&nreq),
                all(&nens),
                format!("(not {})", all(&oens)),
            ],
            &["res"],
        )?
    };
    Ok((pre, post))
}

/// How long the solver may take over a goal of a function with loops in the
/// first pass, in milliseconds: the second, which looks for the loops'
/// invariants, has the usual time.
const FIRST_PASS_MS: u32 = 1000;

/// How long one run of Z3 may take, all its queries together, in seconds,
/// and how much memory it may use, in megabytes. Each query has its own
/// timeout (`:timeout` in the script); these bound the process, so that a
/// query that runs away, or many verifications at once, cannot take the
/// machine's memory. Past either, Z3 stops and the goal is unknown.
const Z3_SECONDS: u32 = 60;
const Z3_MEGABYTES: u32 = 2048;

/// The solver's version, as `z3 --version` says it (`5.4.1`), or `None`
/// without one, or for another solver.
pub fn solver_version() -> Option<String> {
    let solver = std::env::var("AYU_SMT").unwrap_or_else(|_| "z3".to_string());
    let out = Command::new(solver).arg("--version").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let rest = text.strip_prefix("Z3 version ")?;
    Some(rest.split_whitespace().next()?.to_string())
}

/// The solver reading SMT-LIB on stdin. Z3 is given its limits; another
/// solver (`AYU_SMT`) is run as it is, since its flags differ.
fn solver_command(solver: &str) -> Command {
    let mut command = Command::new(solver);
    command.args(["-in", "-smt2"]);
    let is_z3 = std::path::Path::new(solver)
        .file_stem()
        .is_some_and(|n| n == "z3");
    if is_z3 {
        command.args([
            format!("-T:{Z3_SECONDS}"),
            format!("-memory:{Z3_MEGABYTES}"),
        ]);
    }
    command
}

/// Runs the solver on `script`: what it printed.
fn run_smt(solver: &str, script: &str) -> Result<String, String> {
    let mut child = solver_command(solver)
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
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A goal before solving: `assert (not goal)` under the function's facts.
struct Pending {
    what: String,
    site: Option<u32>,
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
    types: &'p RefCell<Types>,
    /// The structs and enums used, as SMT datatypes: name to type.
    datatypes: RefCell<BTreeMap<String, Ty>>,
    f: &'p TFunc,
    /// SMT-LIB declarations, and facts that hold of every run, wherever it
    /// goes and wherever it stops: definitions, and what the prelude's
    /// contracts say. What holds only because the run came to some point
    /// is an assumption, not a fact: as a fact it would prove the checks
    /// before that point, and those on other paths.
    decls: Vec<String>,
    facts: Vec<String>,
    /// What holds past some point of the function, in the order of those
    /// points, each on its path: a goal may use those before it
    /// ([`Pending::assumed`]).
    assumptions: Vec<String>,
    /// The assumptions (by index) that are not what a check at run time
    /// makes sure of, but what is known of a value the run made
    /// ([`Cx::known_of`]): [`relate`] does not take them for failures.
    given: BTreeSet<usize>,
    /// How many assumptions there are once the `requires` are read.
    entry: usize,
    /// Reading a contract clause ([`Cx::claim`]): what must hold for it to
    /// be evaluated without failing (an index within the array, say).
    defined: Option<Vec<String>>,
    /// Uninterpreted functions declared, by function index.
    ufs: HashMap<usize, String>,
    /// Current value of each local.
    env: BTreeMap<u32, String>,
    fresh: usize,
    goals: Vec<Pending>,
    /// Inside a contract clause: calls there are not goals.
    in_contract: bool,
    /// Arithmetic gets goals that it does not overflow: in functions with
    /// something to prove, outside the callees' contracts.
    overflow: bool,
    /// Every function gets overflow goals, even one with nothing else to
    /// prove ([`verify_std`]).
    all_overflow: bool,
    /// The uninterpreted sorts that stand for the types not modeled.
    opaque: RefCell<BTreeSet<String>>,
    /// The sorts of arrays of `Int` whose elements have a range: each has
    /// `lo_S` and `hi_S`, the least and the greatest of a value's elements
    /// (0 for an empty one), [`Cx::range`].
    ranged: RefCell<BTreeSet<String>>,
    /// Reading a field of a struct with invariants: they hold of it, as it
    /// was checked when it was built ([`Cx::invariant`]). Set while they
    /// are read, so that one does not lead to another without end.
    in_invariant: bool,
    /// Starts the names of fresh constants, so that two versions of a
    /// function can share one script ([`relate`]).
    prefix: &'static str,
    /// Each version's callees are its own unknown functions, even with the
    /// same name and contract ([`contracts`]).
    ufs_per_version: bool,
    /// Some value was only approximated: an arbitrary value stands for it
    /// (past a loop, say), so a model of the script may be one the program
    /// cannot reach.
    approx: bool,
    /// Whether the last counterexample [`Self::run_solver`] found may rest
    /// on a call the verifier does not compute: an uninterpreted callee in
    /// the facts the solver was given, whose result it may pick freely.
    guessed: std::cell::Cell<bool>,
    /// The bit-vector declared for each `Int` term a bit operation took,
    /// so that the same value is the same bits.
    bits: HashMap<String, String>,
    /// The callees whose bodies are being read in place of their calls
    /// ([`Cx::inline`]), innermost last.
    inlining: Vec<usize>,
    /// Whether calls are read through at all ([`Cx::inline`]).
    reads: bool,
    /// The package of the callee whose contract is being read: what the
    /// contract names of that package is part of the contract, whoever calls.
    contract_of: Option<&'p str>,
    /// The solver, for the questions asked while translating (which loop
    /// invariants hold, [`Cx::inferred`]), and how long it may take.
    solver: String,
    timeout_ms: u32,
    /// Send the solver only the facts that share constants with the goal
    /// ([`relevant`]).
    sliced: bool,
    /// Look for loop invariants ([`Cx::candidates`]): only in a second
    /// pass over a function that has goals the first did not prove.
    infer: bool,
    /// A question of [`Cx::inferred`] was not answered in time, so the
    /// invariants it would have found are missing: what is refuted without
    /// them may hold.
    lost: bool,
    /// When the function's time is up ([`budget`]): goals still
    /// to be solved then are not checked.
    deadline: Option<std::time::Instant>,
    /// The `break`s and `continue`s of each loop being read, innermost
    /// last ([`Cx::while_loop`]).
    jumps: Vec<Jumps>,
}

/// Where a loop's passes leave it: the path of each `break` and `continue`
/// (a name of its own, which is also among the [`Val::returns`] so that what
/// follows it in the pass is not taken on that path), with the locals there.
#[derive(Default)]
struct Jumps {
    breaks: Vec<(String, BTreeMap<u32, String>)>,
    continues: Vec<(String, BTreeMap<u32, String>)>,
}

/// The most expressions a callee's body may have for its calls to be read
/// through ([`Cx::inline`]).
const INLINE_SIZE: usize = 120;
/// How deep calls are read through.
const INLINE_DEPTH: usize = 4;
/// The most candidate invariants a loop gets, and how long the solver may
/// take on each question about them.
const MAX_CANDIDATES: usize = 24;
/// The most candidate ranges of arrays a loop gets, beside those.
const MAX_RANGE_CANDIDATES: usize = 24;
const INFER_TIMEOUT_MS: u32 = 400;
/// How long the solver may take on one function's goals, all together: a
/// long function of hard goals (std/gzip's inflater) would otherwise take
/// many minutes, one query's timeout at a time.
const FUNCTION_BUDGET: std::time::Duration = std::time::Duration::from_secs(30);

/// [`FUNCTION_BUDGET`], or `AYU_VERIFY_BUDGET_MS` milliseconds.
fn budget() -> std::time::Duration {
    std::env::var("AYU_VERIFY_BUDGET_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .map_or(FUNCTION_BUDGET, std::time::Duration::from_millis)
}
/// The longest term or path condition the verifier builds ([`Cx::expr`]).
const MAX_TERM_BYTES: usize = 4 << 20;

/// [`INFER_TIMEOUT_MS`], or `AYU_VERIFY_INFER_MS` milliseconds (at least
/// 1: Z3 reads 0 as no limit). A loaded machine answers slower: the
/// tests set it low to see that a question not answered in time leaves a
/// goal unchecked, never refuted.
fn infer_timeout_ms() -> u32 {
    std::env::var("AYU_VERIFY_INFER_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .map_or(INFER_TIMEOUT_MS, |ms: u32| ms.max(1))
}

/// A candidate loop invariant ([`Cx::candidates`]).
enum Candidate<'e> {
    /// The local compared with a value from before the loop.
    Start(u32, &'static str, String),
    /// `l <= r + n`, of a comparison in the condition.
    Compare(&'e TExpr, &'e TExpr, i64),
    /// The difference of two locals compared with theirs before the loop.
    Difference(u32, u32, &'static str, String),
    /// Every element of an array local at most (`true`) or at least a
    /// bound: a number from the loop, or an `Int` local's value.
    Range(u32, bool, Bound),
    /// An array local's length compared with its length before the loop.
    Length(u32, &'static str, String),
}

impl Candidate<'_> {
    /// About an array: its elements' range or its length.
    fn is_array(&self) -> bool {
        matches!(self, Candidate::Range(..) | Candidate::Length(..))
    }
}

/// A bound of a [`Candidate::Range`].
enum Bound {
    Number(i64),
    /// An `Int` local's value.
    Local(u32),
    /// An `Int` local's value plus what the array's greatest element less
    /// that local's value was on entry: the same, where each pass raises
    /// the elements by no more than it raises the local.
    Since(u32, String),
}

const INT: &str = "Int";
const STRING: &str = "String";
/// The longest a list or string can be.
const MAX_LEN: &str = "4294967296";

/// The most elements an array can have (codegen's `ARR_MAX`).
const ARR_MAX: &str = "268435456";

/// A length is between 0 and [`MAX_LEN`].
fn length_range(t: &str) -> String {
    format!("(and (<= 0 {t}) (<= {t} {MAX_LEN}))")
}

/// The byte length of the string `t`, and what is known of it.
fn byte_len(t: &str) -> String {
    format!("(blen {t})")
}

/// An SMT-LIB string literal.
fn smt_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\"\""),
            ' '..='~' if c != '\\' => out.push(c),
            _ => out += &format!("\\u{{{:x}}}", c as u32),
        }
    }
    out.push('"');
    out
}
const MIN: &str = "(- 9223372036854775808)";
const MAX: &str = "9223372036854775807";

/// The declarations every script starts with: the sort of `()`, the byte
/// length of a string, and the bit operations on `Int` (`bit_and`, the
/// shifts, `count_ones`, ...), which are exact: an `Int` is the value of
/// its 64 bits (`bits.int`, two's complement).
fn smt_preamble() -> String {
    let mut out = String::from(
        "(declare-sort Unit 0)\n(declare-const unit Unit)\n(declare-fun blen (String) Int)\n",
    );
    // Signed: the unsigned value, less 2^64 when the sign bit is set (with no
    // `ite`, which the solver handles worse).
    out += "(define-fun bits.int ((b (_ BitVec 64))) Int (- (bv2int b) (* 18446744073709551616 (bv2int ((_ extract 63 63) b)))))\n";
    // A shift's amount, by cases. Outside 0 to 63 the shift fails, so what
    // it would give there does not matter: 0.
    let mut amount = "(_ bv0 64)".to_string();
    for k in (0..64).rev() {
        amount = format!("(ite (= n {k}) (_ bv{k} 64) {amount})");
    }
    out += &format!("(define-fun bits.amount ((n Int)) (_ BitVec 64) {amount})\n");
    // The counts are worked out on bit-vectors and made an `Int` once, which
    // the solver decides by blasting the bits.
    let bit = |i: usize| format!("((_ extract {i} {i}) b)");
    let ones: Vec<String> = (0..64)
        .map(|i| format!("((_ zero_extend 6) {})", bit(i)))
        .collect();
    out += &format!(
        "(define-fun bits.ones ((b (_ BitVec 64))) Int (bv2int (bvadd {})))\n",
        ones.join(" ")
    );
    // How many bits come before the first 1, looking from bit 63 down
    // (`clz`) or from bit 0 up (`ctz`): 64 when there is none.
    let first_one = |order: Vec<usize>| {
        let mut t = "(_ bv64 7)".to_string();
        for (k, i) in order.iter().enumerate().rev() {
            t = format!("(ite (= {} #b1) (_ bv{k} 7) {t})", bit(*i));
        }
        format!("(bv2int {t})")
    };
    out += &format!(
        "(define-fun bits.clz ((b (_ BitVec 64))) Int {})\n",
        first_one((0..64).rev().collect())
    );
    out += &format!(
        "(define-fun bits.ctz ((b (_ BitVec 64))) Int {})\n",
        first_one((0..64).collect())
    );
    out
}

/// `X` of a term `(bits.int X)`: the bits of an `Int` that a bit operation
/// gave.
fn unwrap_bits(t: &str) -> Option<&str> {
    let inner = t.strip_prefix("(bits.int ")?.strip_suffix(')')?;
    // The parenthesis at the end must be the one that closes `(bits.int`.
    // (Those in a string literal do not count; `""` inside one is a quote.)
    let (mut depth, mut quoted) = (0i32, false);
    for c in inner.chars() {
        match c {
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            return None;
        }
    }
    (depth == 0).then_some(inner)
}

/// An argument that is a number written in the code (a shift's amount, a
/// mask).
fn const_int(e: Option<&TExpr>) -> Option<i64> {
    match e?.kind {
        TExprKind::Int(n) => Some(n),
        _ => None,
    }
}

/// `Int` holds `t`: no overflow.
fn in_range(t: &str) -> String {
    format!("(and (<= {MIN} {t}) (<= {t} {MAX}))")
}

/// What holds of every value of the sort that the program makes: an `Int`
/// is 64-bit, and so are the `Int`s in a struct or enum.
fn bounds(sort: &str, t: &str) -> Option<String> {
    if sort == INT {
        Some(in_range(t))
    } else if sort == STRING {
        // UTF-8: one to four bytes a character.
        let b = byte_len(t);
        Some(format!(
            "(and (<= (str.len {t}) {b}) (<= {b} (* 4 (str.len {t}))) {})",
            length_range(&b)
        ))
    } else if sort.starts_with('D') || sort.starts_with('A') {
        Some(format!("(valid_{sort} {t})"))
    } else {
        None
    }
}

fn int(n: i64) -> String {
    if n < 0 {
        format!("(- {})", -(n as i128))
    } else {
        n.to_string()
    }
}

impl<'p> Cx<'p> {
    fn new(prog: &'p TProgram, fi: usize, types: &'p RefCell<Types>) -> Cx<'p> {
        Cx {
            prog,
            types,
            datatypes: RefCell::new(BTreeMap::new()),
            f: &prog.funcs[fi],
            decls: Vec::new(),
            facts: Vec::new(),
            assumptions: Vec::new(),
            given: BTreeSet::new(),
            entry: 0,
            defined: None,
            ufs: HashMap::new(),
            env: BTreeMap::new(),
            fresh: 0,
            goals: Vec::new(),
            in_contract: false,
            overflow: false,
            all_overflow: false,
            opaque: RefCell::new(BTreeSet::new()),
            ranged: RefCell::new(BTreeSet::new()),
            in_invariant: false,
            prefix: "",
            ufs_per_version: false,
            approx: false,
            guessed: std::cell::Cell::new(false),
            bits: HashMap::new(),
            inlining: Vec::new(),
            reads: true,
            contract_of: None,
            solver: std::env::var("AYU_SMT").unwrap_or_else(|_| "z3".to_string()),
            timeout_ms: 5000,
            sliced: false,
            infer: false,
            lost: false,
            deadline: None,
            jumps: Vec::new(),
        }
    }

    /// The SMT sort of a type. A struct or enum is a datatype; any other
    /// type but `Int` and `Bool` is an uninterpreted sort: its values can
    /// only be compared for equality, which is enough for pure functions
    /// over them.
    fn sort(&self, ty: Ty) -> Option<String> {
        match ty {
            t if t == Types::INT => Some(INT.into()),
            t if t == Types::BOOL => Some("Bool".into()),
            t if t == Types::STRING => Some(STRING.into()),
            t if t == Types::UNIT || t == Types::NEVER => None,
            t => {
                let digits: String = format!("{t:?}")
                    .chars()
                    .filter(char::is_ascii_digit)
                    .collect();
                if self.array_elem(t).is_some() {
                    let n = format!("A{digits}");
                    self.datatypes.borrow_mut().insert(n.clone(), t);
                    return Some(n);
                }
                if self.variants(t).is_some() {
                    let n = format!("D{digits}");
                    self.datatypes.borrow_mut().insert(n.clone(), t);
                    return Some(n);
                }
                let n = format!("T{digits}");
                self.opaque.borrow_mut().insert(n.clone());
                Some(n)
            }
        }
    }

    /// The element type of an `Array[T]`; `Bytes` is an array of `Int`s
    /// that are bytes.
    fn array_elem(&self, ty: Ty) -> Option<Ty> {
        match self.types.borrow().kind(ty) {
            TyKind::Adt(a, args) if *a == ARRAY => Some(args[0]),
            TyKind::Adt(a, _) if *a == BYTES => Some(Types::INT),
            _ => None,
        }
    }

    /// An array operation: the length and the elements are exact; `at` and
    /// `set` prove their index in range.
    /// The range of the array `a` of sort `sort` whose elements are of
    /// type `elem`: its least and its greatest element (0 for an empty
    /// one), terms over functions the solver knows nothing else of. Their
    /// facts are what is true of those: an element read is within them,
    /// and `set` and `push` widen them by the element written. A contract
    /// gives one with `a.all(fn(x) { lo <= x && x <= hi })`, and a loop
    /// keeps one the verifier finds ([`Candidate::Range`]). `None` unless
    /// the elements are `Int`s.
    fn range(&self, arr_ty: Ty, a: &str) -> Option<(String, String)> {
        // Not `Bytes`, whose elements are bytes already: a range would say
        // no more, and slow the solver on every byte read.
        if a.is_empty()
            || self.array_elem(arr_ty) != Some(Types::INT)
            || matches!(self.types.borrow().kind(arr_ty), TyKind::Adt(b, _) if *b == BYTES)
        {
            return None;
        }
        let sort = self.sort(arr_ty)?;
        self.ranged.borrow_mut().insert(sort.clone());
        Some((format!("(lo_{sort} {a})"), format!("(hi_{sort} {a})")))
    }

    /// `b`, `a` with `v` written where `written` holds, named; its range is
    /// `a`'s widened by `v` (only `v`'s, where `a` was empty).
    fn widened(
        &mut self,
        arr_ty: Ty,
        sort: &str,
        a: &str,
        b: String,
        v: &str,
        written: &str,
    ) -> String {
        if self.range(arr_ty, a).is_none() {
            return b;
        }
        let b = self.define(sort, b);
        if let (Some((lo, hi)), Some((lo_b, hi_b))) =
            (self.range(arr_ty, a), self.range(arr_ty, &b))
        {
            let empty = format!("(= ({sort}_0_0 {a}) 0)");
            self.facts.push(format!(
                "(=> {written} (ite {empty} (and (= {lo_b} {v}) (= {hi_b} {v})) (and (<= (ite (< {v} {lo}) {v} {lo}) {lo_b}) (<= {hi_b} (ite (> {v} {hi}) {v} {hi})))))"
            ));
        }
        b
    }

    fn array_op(
        &mut self,
        op: ArrayOp,
        args: &[TExpr],
        ty: Ty,
        span: Span,
        pc: &str,
    ) -> Result<Val, Unsupported> {
        let mut pc = pc.to_string();
        let mut returns = Vec::new();
        let mut terms = Vec::new();
        for a in args {
            let v = self.expr(a, &pc)?;
            pc = after(&pc, &v.returns);
            returns.extend(v.returns);
            terms.push(v.term);
        }
        // (Those that make an array of another type than their first
        // argument's are modelled as that one.)
        let arr_ty = if matches!(
            op,
            ArrayOp::New | ArrayOp::FromString | ArrayOp::JsonPlaces | ArrayOp::JsonTape
        ) {
            ty
        } else {
            args[0].ty
        };
        let sort = self.sort(arr_ty).ok_or("arrays")?;
        let elem = self.array_elem(arr_ty).ok_or("arrays")?;
        let elem_sort = self.field_sort(elem);
        let bytes = matches!(self.types.borrow().kind(arr_ty), TyKind::Adt(a, _) if *a == BYTES);
        let byte = |v: &str| format!("(and (<= 0 {v}) (<= {v} 255))");
        let a = match op {
            ArrayOp::New => String::new(),
            _ => self.need(terms[0].clone(), &args[0])?,
        };
        let len = format!("({sort}_0_0 {a})");
        let elems = format!("({sort}_0_1 {a})");
        let mk = |len: String, elems: String| format!("({sort}_0 {len} {elems})");
        let value = |k: usize| terms[k].clone().unwrap_or_else(|| "unit".into());
        // The index check of `at` and `set` (and for `Bytes`, the byte check
        // of `set` and `push`); past it, they held.
        let check = |cx: &mut Self, site: u32, k: usize| -> Result<String, Unsupported> {
            let i = cx.need(terms[k].clone(), &args[k])?;
            let mut cond = format!("(and (<= 0 {i}) (< {i} {len}))");
            if bytes && op == ArrayOp::Set(site) {
                cond = format!("(and {cond} {})", byte(&value(2)));
            }
            if bytes && op == ArrayOp::Push(site) {
                cond = byte(&i);
            }
            if site != 0 && !cx.in_contract {
                let s = &cx.prog.sites[site as usize - 1];
                let what = requires_goal(&s.func, &s.text);
                cx.goal(Some(site), what, span, &pc, cond.clone());
            }
            cx.past(&pc, &cond);
            Ok(i)
        };
        // The range check of `raw_append` and `raw_word`: a goal, as an
        // index is, and past it, it held.
        let bound = |cx: &mut Self, site: u32, cond: String| {
            if site != 0 && !cx.in_contract {
                let s = &cx.prog.sites[site as usize - 1];
                let what = requires_goal(&s.func, &s.text);
                cx.goal(Some(site), what, span, &pc, cond.clone());
            }
            cx.past(&pc, &cond);
        };
        // An element taken out is read, as far as values go.
        let op = match op {
            ArrayOp::Take => ArrayOp::Get(0),
            ArrayOp::TakeAt(site) => ArrayOp::Get(site),
            op => op,
        };
        let term = match op {
            ArrayOp::New => {
                // A literal's elements follow the capacity: each stored at
                // its index. Past its length nothing can be read, so every
                // literal starts from one array of the sort, and two versions
                // that make the same literal make the same term (`ayu diff`).
                let mut elems = self.unset_elements(&elem_sort);
                for k in 1..terms.len() {
                    elems = format!("(store {elems} {} {})", k - 1, value(k));
                }
                let made = mk((terms.len() - 1).to_string(), elems);
                // Its range is its least and greatest element.
                let xs: Vec<String> = (1..terms.len()).map(value).collect();
                if !xs.is_empty() && xs.len() <= 32 {
                    let b = self.define(&sort, made);
                    if let Some((lo, hi)) = self.range(arr_ty, &b) {
                        for x in &xs {
                            self.facts
                                .push(format!("(and (<= {lo} {x}) (<= {x} {hi}))"));
                        }
                        let is = |bound: &str| {
                            let eq: Vec<String> =
                                xs.iter().map(|x| format!("(= {bound} {x})")).collect();
                            format!("(or {})", eq.join(" "))
                        };
                        self.facts.push(is(&lo));
                        self.facts.push(is(&hi));
                    }
                    b
                } else {
                    made
                }
            }
            ArrayOp::Len => len.clone(),
            ArrayOp::Take | ArrayOp::TakeAt(_) => unreachable!("read as `Get`"),
            ArrayOp::Get(site) => {
                let i = check(self, site, 1)?;
                let got = format!("(select {elems} {i})");
                let Some(es) = self.sort(elem) else {
                    return Ok(Val {
                        term: None,
                        returns,
                    });
                };
                // An element is a value the program made: 64-bit, valid.
                let c = self.define(&es, got);
                if let Some(b) = bounds(&es, &c) {
                    self.known_of_element(&a, &pc, b);
                }
                // And within the array's range.
                if let Some((lo, hi)) = self.range(arr_ty, &a) {
                    self.facts.push(format!(
                        "(=> (and (<= 0 {i}) (< {i} {len})) (and (<= {lo} {c}) (<= {c} {hi})))"
                    ));
                }
                if bytes {
                    self.known_of_element(&a, &pc, byte(&c));
                }
                c
            }
            ArrayOp::Set(site) => {
                let i = check(self, site, 1)?;
                let b = mk(len.clone(), format!("(store {elems} {i} {})", value(2)));
                self.widened(
                    arr_ty,
                    &sort,
                    &a,
                    b,
                    &value(2),
                    &format!("(and (<= 0 {i}) (< {i} {len}))"),
                )
            }
            ArrayOp::Push(site) => {
                if bytes {
                    check(self, site, 1)?;
                }
                let b = mk(
                    format!("(+ {len} 1)"),
                    format!("(store {elems} {len} {})", value(1)),
                );
                self.widened(arr_ty, &sort, &a, b, &value(1), &format!("(<= 0 {len})"))
            }
            // The places of a JSON text: how many is not modelled.
            ArrayOp::JsonPlaces | ArrayOp::JsonTape => {
                self.approx = true;
                let n = self.declare("Int");
                self.facts.push(format!("(<= 0 {n})"));
                let any = self.declare(&format!("(Array Int {elem_sort})"));
                mk(n, any)
            }
            // A string's UTF-8 bytes: as many as its byte length.
            ArrayOp::FromString => {
                self.approx = true;
                let any = self.declare(&format!("(Array Int {elem_sort})"));
                mk(byte_len(&a), any)
            }
            // As many bytes more as the range holds (of `other`, bytes or,
            // for `AppendStr`, a string); which bytes is not modelled.
            ArrayOp::Append(site) | ArrayOp::AppendStr(site) => {
                let other = self.need(terms[1].clone(), &args[1])?;
                let (from, to) = (
                    self.need(terms[2].clone(), &args[2])?,
                    self.need(terms[3].clone(), &args[3])?,
                );
                let other_len = if matches!(op, ArrayOp::AppendStr(_)) {
                    byte_len(&other)
                } else {
                    format!("({sort}_0_0 {other})")
                };
                bound(
                    self,
                    site,
                    format!("(and (<= 0 {from}) (<= {from} {to}) (<= {to} {other_len}))"),
                );
                self.approx = true;
                let any = self.declare(&format!("(Array Int {elem_sort})"));
                mk(format!("(+ {len} (- {to} {from}))"), any)
            }
            // `count` bytes more; which is not modelled.
            ArrayOp::AppendWord(site) => {
                let count = self.need(terms[2].clone(), &args[2])?;
                bound(self, site, format!("(and (<= 0 {count}) (<= {count} 8))"));
                self.approx = true;
                let any = self.declare(&format!("(Array Int {elem_sort})"));
                mk(format!("(+ {len} {count})"), any)
            }
            // As many elements as asked for; that each is the value is not
            // modelled.
            ArrayOp::Fill => {
                self.approx = true;
                let any = self.declare(&format!("(Array Int {elem_sort})"));
                let n = value(1);
                mk(format!("(ite (> {n} 0) {n} 0)"), any)
            }
            // Eight bytes; which is not modelled.
            ArrayOp::Word(site) => {
                let i = self.need(terms[1].clone(), &args[1])?;
                bound(self, site, format!("(and (<= 0 {i}) (<= (+ {i} 8) {len}))"));
                self.approx = true;
                self.new_const(INT)
            }
            // 64 bits, of which nothing is known.
            ArrayOp::Mask => self.new_const(INT),
            // Where the scan stops: not before where it starts, nor past
            // the end.
            ArrayOp::Scan | ArrayOp::SkipSpace => {
                let (r, from) = (self.new_const(INT), value(1));
                // (Of an array the run has made: its length, and so this, is
                // known only past the checks of what made it.)
                self.known_of(&pc, &format!("(and (<= 0 {r}) (<= {r} {len}))"));
                self.facts.push(format!(
                    "(=> (and (<= 0 {from}) (<= {from} {len})) (<= {from} {r}))"
                ));
                r
            }
            // Whether bytes are UTF-8 is not modelled.
            ArrayOp::Utf8 => {
                self.approx = true;
                self.new_const("Bool")
            }
            ArrayOp::RawString => {
                let s = self.new_const(STRING);
                self.known_of(&pc, &format!("(= {} {len})", byte_len(&s)));
                s
            }
            // No longer than the bytes: how long is not modelled.
            ArrayOp::JsonUnescape => {
                let s = self.new_const(STRING);
                let (from, to) = (value(1), value(2));
                self.approx = true;
                self.known_of(
                    &pc,
                    &format!("(and (<= 0 {0}) (<= {0} (- {to} {from})))", byte_len(&s)),
                );
                s
            }
            ArrayOp::RawStringRange => {
                let s = self.new_const(STRING);
                let (from, to) = (value(1), value(2));
                // It fails unless `from <= to`: so much is known past it.
                self.known_of(&pc, &format!("(= {} (- {to} {from}))", byte_len(&s)));
                s
            }
            ArrayOp::Pop => {
                let b = self.define(
                    &sort,
                    format!(
                        "(ite (> {len} 0) {} {a})",
                        mk(format!("(- {len} 1)"), elems.clone())
                    ),
                );
                // Fewer of the same elements: within the same range.
                if let Some((lo, hi)) = self.range(arr_ty, &a)
                    && let Some((lo_b, hi_b)) = self.range(arr_ty, &b)
                {
                    self.facts.push(format!(
                        "(=> (> ({sort}_0_0 {b}) 0) (and (<= {lo} {lo_b}) (<= {hi_b} {hi})))"
                    ));
                }
                b
            }
        };
        Ok(Val {
            term: Some(term),
            returns,
        })
    }

    /// A struct's or enum's variants (a struct has one), with their names
    /// and their fields' names and types.
    /// Whether the struct `name` is the prelude's `BigInt` or `Decimal`
    /// (renamed `prelude:...` when the program has a type of that name).
    /// Their limbs are not what a contract is about, so they are opaque:
    /// their operations are uninterpreted functions, and a counterexample
    /// does not show an array of limbs (or a scale below 0) that the
    /// prelude never makes.
    fn exact_number(&self, name: &str) -> bool {
        let base = name.strip_prefix(crate::PRELUDE_PREFIX).unwrap_or(name);
        if base != "BigInt" && base != "Decimal" {
            return false;
        }
        let renamed = format!("{}{base}", crate::PRELUDE_PREFIX);
        name == renamed || !self.prog.adts.iter().any(|a| a.name == renamed)
    }

    fn variants(&self, ty: Ty) -> Option<Shape> {
        let (adt, args) = match self.types.borrow().kind(ty) {
            TyKind::Adt(a, args) => (*a, args.clone()),
            _ => return None,
        };
        let def = &self.prog.adts[adt];
        if self.exact_number(&def.name) {
            return None;
        }
        let mut types = self.types.borrow_mut();
        let variants = match &def.kind {
            AdtKind::Struct { fields } => vec![(
                def.name.clone(),
                fields
                    .iter()
                    .map(|(n, t)| (n.clone(), types.subst(*t, &args)))
                    .collect(),
            )],
            AdtKind::Enum { variants } => variants
                .iter()
                .map(|v| {
                    let fields = v
                        .fields
                        .iter()
                        .enumerate()
                        .map(|(i, t)| (i.to_string(), types.subst(*t, &args)))
                        .collect();
                    (v.name.clone(), fields)
                })
                .collect(),
            _ => return None,
        };
        Some(Shape {
            name: def.name.clone(),
            is_struct: matches!(def.kind, AdtKind::Struct { .. }),
            variants,
        })
    }

    /// A constructor value of `e`'s type with variant `tag` and `fields`,
    /// evaluated on `pc`.
    fn alloc(
        &mut self,
        e: &TExpr,
        tag: Option<i32>,
        fields: &[TExpr],
        pc: &str,
    ) -> Result<Val, Unsupported> {
        let Some(sort) = self.sort(e.ty).filter(|s| s.starts_with('D')) else {
            return Err(describe(&e.kind));
        };
        let mut pc = pc.to_string();
        let mut returns = Vec::new();
        let mut args = Vec::new();
        // Not an `Err`'s provenance, which is not part of its value.
        let fields = &fields[..self.arity(e.ty, tag, fields.len())];
        for f in fields {
            let v = self.expr(f, &pc)?;
            pc = after(&pc, &v.returns);
            returns.extend(v.returns);
            let t = self.known(v.term, f.ty).unwrap_or_else(|| "unit".into());
            args.push(t);
        }
        let ctor = format!("{sort}_{}", tag.unwrap_or(0));
        let term = if args.is_empty() {
            ctor
        } else {
            format!("({ctor} {})", args.join(" "))
        };
        Ok(Val {
            term: Some(term),
            returns,
        })
    }

    /// How many of the `n` fields of a value of `ty` with variant `tag` its
    /// type declares: all but the hidden provenance of an `Err` (SPEC §5).
    fn arity(&self, ty: Ty, tag: Option<i32>, n: usize) -> usize {
        match self.variants(ty) {
            Some(shape) => shape
                .variants
                .get(tag.unwrap_or(0) as usize)
                .map_or(n, |(_, fields)| fields.len().min(n)),
            None => n,
        }
    }

    /// The sort of a field: `Unit` fields hold the constant `unit`.
    fn field_sort(&self, ty: Ty) -> String {
        self.sort(ty).unwrap_or_else(|| "Unit".into())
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

    /// Where `t`, a value of the struct type `ty` (of sort `sort`), has a
    /// field read: its invariants, where it has some, hold of it, as no value
    /// of it is made but through the function that checks them. Not of a
    /// generic struct's.
    fn invariant(&mut self, ty: Ty, sort: &str, t: &str, pc: &str) {
        if self.in_invariant {
            return;
        }
        let adt = match self.prog.types.kind(ty) {
            TyKind::Adt(a, args) if args.is_empty() => *a,
            _ => return,
        };
        let AdtKind::Struct { fields } = &self.prog.adts[adt].kind else {
            return;
        };
        let name = &self.prog.adts[adt].name;
        let bare = name.rsplit([':', '.']).next().unwrap_or(name);
        let check = crate::ast::invariant_fn(bare);
        let package = name
            .strip_suffix(bare)
            .map(|p| p.trim_end_matches(['.', ':']));
        let full = match package {
            Some(p) if !p.is_empty() => format!("{p}:{check}"),
            _ => check,
        };
        let Some(g) = self.prog.funcs.iter().position(|f| f.name == full) else {
            return;
        };
        let n = fields.len();
        let saved = std::mem::take(&mut self.env);
        let saved_overflow = std::mem::replace(&mut self.overflow, false);
        self.in_invariant = true;
        for i in 0..n {
            self.env.insert(i as u32, format!("({sort}_0_{i} {t})"));
        }
        let callee = &self.prog.funcs[g];
        let from = self.assumptions.len();
        let mut holds = Vec::new();
        for (_, c) in &callee.requires {
            if let Ok(Some(term)) = self.claim(c, "true") {
                holds.push(term);
            }
        }
        self.in_invariant = false;
        self.env = saved;
        self.overflow = saved_overflow;
        self.known_on(from, pc);
        for h in holds {
            self.known_of(pc, &h);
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
    fn goal_sites(&self) -> Vec<(String, Span, u32)> {
        let mut out: Vec<(String, Span, u32)> = self
            .f
            .ensures
            .iter()
            .chain(&self.f.same)
            .map(|(site, _)| {
                let (_, span) = self.site_text(*site);
                (self.ensures_what(*site), span, *site)
            })
            .collect();
        let mut calls = Vec::new();
        each(&self.f.body, &mut |e| match &e.kind {
            TExprKind::Call(Callee::Func(g), _) => {
                for (site, _) in &self.prog.funcs[*g].requires {
                    let (text, _) = self.site_text(*site);
                    calls.push((requires_goal(&self.name_of(*g), &text), e.span, *site));
                }
            }
            TExprKind::ArrayOp(
                crate::typeck::ArrayOp::Get(site)
                | crate::typeck::ArrayOp::Set(site)
                | crate::typeck::ArrayOp::Append(site)
                | crate::typeck::ArrayOp::AppendStr(site)
                | crate::typeck::ArrayOp::AppendWord(site)
                | crate::typeck::ArrayOp::Word(site),
                ..,
            ) if *site != 0 => {
                let s = &self.prog.sites[*site as usize - 1];
                calls.push((requires_goal(&s.func, &s.text), e.span, *site));
            }
            TExprKind::Assert { site, .. } => {
                let s = &self.prog.sites[*site as usize - 1];
                let what = match s.kind {
                    SiteKind::Assert => "assert".to_string(),
                    SiteKind::AssertEq => "assert_eq".to_string(),
                    SiteKind::Invariant => format!("invariant {}", s.text),
                    SiteKind::Decreases => format!("decreases {}", s.text),
                    _ => return,
                };
                calls.push((what, s.span, *site));
            }
            _ => {}
        });
        out.extend(calls);
        out
    }

    /// Past a check that the run passed on `pc`, `cond` holds. In a
    /// contract clause it is part of what the clause says instead: the
    /// clause may never be evaluated (when every call proves it), so nothing
    /// may lean on its having been.
    fn past(&mut self, pc: &str, cond: &str) {
        let held = format!("(=> {pc} {cond})");
        match &mut self.defined {
            Some(defined) => defined.push(held),
            None => self.assumptions.push(held),
        }
    }

    /// `fact` is known of a value that the run has made by now, on `pc`.
    fn known_of(&mut self, pc: &str, fact: &str) {
        self.given.insert(self.assumptions.len());
        self.assumptions.push(format!("(=> {pc} {fact})"));
    }

    /// What became known since there were `from` assumptions was read on
    /// `pc` (a callee's contract, which is read as if on every path).
    fn known_on(&mut self, from: usize, pc: &str) {
        for i in self.given.range(from..) {
            let a = &mut self.assumptions[*i];
            *a = format!("(=> {pc} {a})");
        }
    }

    /// `fact` is known of an element of the array `a`, read on `pc`. An
    /// array the function was given has only such elements on every path;
    /// of one it made, a write that fails its check may be the latest.
    fn known_of_element(&mut self, a: &str, pc: &str, fact: String) {
        let given = a
            .strip_prefix('p')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()));
        if given {
            self.facts.push(fact);
        } else {
            self.known_of(pc, &fact);
        }
    }

    /// What a contract clause says, evaluated on `pc`: that it can be
    /// evaluated, and is true. `None` where the verifier cannot read it. (Of
    /// a `decreases`, its value.)
    fn claim(&mut self, c: &TExpr, pc: &str) -> Result<Option<String>, Unsupported> {
        let saved = std::mem::replace(&mut self.in_contract, true);
        let saved_defined = self.defined.replace(Vec::new());
        let v = self.expr(c, pc);
        let defined = std::mem::replace(&mut self.defined, saved_defined);
        self.in_contract = saved;
        Ok(v?.term.map(|t| {
            if c.ty != Types::BOOL {
                return t;
            }
            let mut parts = defined.unwrap_or_default();
            if parts.is_empty() {
                return t;
            }
            parts.push(t);
            format!("(and {})", parts.join(" "))
        }))
    }

    /// The elements of an array past its length, which no program reads: one
    /// constant for each element sort, named alike in both versions that
    /// `ayu diff` relates, so that it is declared once and shared.
    fn unset_elements(&mut self, elem_sort: &str) -> String {
        let sort = format!("(Array Int {elem_sort})");
        let n = format!("|unset {sort}|");
        let decl = format!("(declare-const {n} {sort})");
        if !self.decls.contains(&decl) {
            self.decls.push(decl);
        }
        n
    }

    fn declare(&mut self, sort: &str) -> String {
        self.fresh += 1;
        let n = format!("{}v{}", self.prefix, self.fresh);
        self.decls.push(format!("(declare-const {n} {sort})"));
        n
    }

    /// An arbitrary value of the sort, standing for one the verifier does
    /// not compute.
    fn new_const(&mut self, sort: &str) -> String {
        self.approx = true;
        let n = self.declare(sort);
        if let Some(b) = bounds(sort, &n) {
            self.facts.push(b);
        }
        n
    }

    /// The result of a deterministic operation the verifier does not
    /// compute, as an uninterpreted function of its arguments (term, sort):
    /// equal arguments give equal results, here and in the other version
    /// of a function ([`relate`]).
    fn op_value(&mut self, op: &str, args: &[(String, String)], sort: &str) -> String {
        let sorts: Vec<&str> = args.iter().map(|(_, s)| s.as_str()).collect();
        let name = format!("|op {op} : {} -> {sort}|", sorts.join(" ")).replace('\\', "_");
        let decl = format!("(declare-fun {name} ({}) {sort})", sorts.join(" "));
        if !self.decls.contains(&decl) {
            self.decls.push(decl);
        }
        let term = if args.is_empty() {
            name
        } else {
            let terms: Vec<&str> = args.iter().map(|(t, _)| t.as_str()).collect();
            format!("({name} {})", terms.join(" "))
        };
        // What the operation returns is a value the program could make.
        if let Some(b) = bounds(sort, &term) {
            self.facts.push(b);
        }
        term
    }

    /// A constant equal to `term`, so that terms stay small.
    fn define(&mut self, sort: &str, term: String) -> String {
        let c = self.declare(sort);
        self.facts.push(format!("(= {c} {term})"));
        c
    }

    fn function(&mut self) -> Result<(), Unsupported> {
        let result = self.body_result()?;
        self.ensures_goals(result)
    }

    /// Declares the parameters, assumes `requires`, and translates the
    /// body: its result (`None` for `()` and what is not modeled).
    fn body_result(&mut self) -> Result<Option<String>, Unsupported> {
        let f = self.f;
        for (i, ty) in f.params.iter().enumerate() {
            if let Some(sort) = self.sort(*ty) {
                let n = format!("p{i}");
                self.decls.push(format!("(declare-const {n} {sort})"));
                if let Some(b) = bounds(&sort, &n) {
                    self.facts.push(b);
                }
                self.env.insert(i as u32, n);
            }
        }
        // A function with nothing else to prove gets no overflow goals: its
        // arithmetic would only add "might trap" lines. Writing the standard
        // packages' proofs is the exception ([`verify_std`]).
        self.overflow = self.all_overflow || !self.goal_sites().is_empty();
        // The function's own `requires` hold on entry.
        for (_, c) in &f.requires {
            let t = self
                .claim(c, "true")?
                .ok_or("a `requires` clause the verifier cannot read")?;
            self.assumptions.push(t);
        }
        self.entry = self.assumptions.len();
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
        Ok(result)
    }

    /// What a goal of an `ensures` (or a `same as`) clause is called.
    fn ensures_what(&self, site: u32) -> String {
        let s = &self.prog.sites[site as usize - 1];
        if s.kind == SiteKind::Same {
            format!("same as '{}'", s.text)
        } else {
            format!("ensures {}", s.text)
        }
    }

    /// The goals that each `ensures` (and `same as`) holds of `result`.
    fn ensures_goals(&mut self, result: Option<String>) -> Result<(), Unsupported> {
        let f = self.f;
        if f.ensures.is_empty() && f.same.is_empty() {
            return Ok(());
        }
        let r = f.result_local.expect("ensures has a result local");
        if let Some(sort) = self.sort(f.ret) {
            let result = result.ok_or("a result the verifier cannot read")?;
            let c = self.define(&sort, result);
            self.env.insert(r, c);
        }
        for (site, c) in f.ensures.iter().chain(&f.same) {
            let (_, span) = self.site_text(*site);
            let goal = self
                .claim(c, "true")?
                .ok_or("an `ensures` clause the verifier cannot read")?;
            self.goals.push(Pending {
                site: Some(*site),
                what: self.ensures_what(*site),
                span,
                path: "true".into(),
                goal,
                assumed: self.assumptions.len(),
            });
        }
        Ok(())
    }

    /// For [`coverage`]: the parameters and `requires` as in [`Self::function`],
    /// then two results that both meet every `ensures`. Returns the
    /// assertion that they differ, and the two results' names.
    fn contract_pair(&mut self) -> Result<(String, String, String), Unsupported> {
        let f = self.f;
        for (i, ty) in f.params.iter().enumerate() {
            if let Some(sort) = self.sort(*ty) {
                let n = format!("p{i}");
                self.decls.push(format!("(declare-const {n} {sort})"));
                if let Some(b) = bounds(&sort, &n) {
                    self.facts.push(b);
                }
                self.env.insert(i as u32, n);
            }
        }
        self.in_contract = true;
        for (_, c) in &f.requires {
            let t = self.clause(c, "true")?;
            self.facts.push(t);
        }
        let sort = self
            .sort(f.ret)
            .ok_or("a result of a type it does not model")?;
        let r = f.result_local.expect("ensures has a result local");
        let mut results = Vec::new();
        for name in ["r1", "r2"] {
            self.decls.push(format!("(declare-const {name} {sort})"));
            if let Some(b) = bounds(&sort, name) {
                self.facts.push(b);
            }
            self.env.insert(r, name.to_string());
            for (_, c) in &f.ensures {
                let t = self.clause(c, "true")?;
                self.facts.push(t);
            }
            results.push(name.to_string());
        }
        self.in_contract = false;
        Ok((
            "(not (= r1 r2))".to_string(),
            results[0].clone(),
            results[1].clone(),
        ))
    }

    /// For [`contracts`]: declares the parameters, and translates the
    /// `requires`, then the `ensures` of a result named `res`.
    fn contract_terms(&mut self) -> Result<(Vec<String>, Vec<String>), Unsupported> {
        let f = self.f;
        for (i, ty) in f.params.iter().enumerate() {
            if let Some(sort) = self.sort(*ty) {
                let n = format!("p{i}");
                self.decls.push(format!("(declare-const {n} {sort})"));
                if let Some(b) = bounds(&sort, &n) {
                    self.facts.push(b);
                }
                self.env.insert(i as u32, n);
            }
        }
        let mut requires = Vec::new();
        for (_, c) in &f.requires {
            requires.push(
                self.claim(c, "true")?
                    .ok_or("a `requires` clause the verifier cannot read")?,
            );
        }
        let mut ensures = Vec::new();
        if !f.ensures.is_empty() {
            let sort = self
                .sort(f.ret)
                .ok_or("a result of a type it does not model")?;
            self.decls.push(format!("(declare-const res {sort})"));
            if let Some(b) = bounds(&sort, "res") {
                self.facts.push(b);
            }
            let r = f.result_local.expect("ensures has a result local");
            self.env.insert(r, "res".into());
            for (_, c) in &f.ensures {
                ensures.push(
                    self.claim(c, "true")?
                        .ok_or("an `ensures` clause the verifier cannot read")?,
                );
            }
        }
        // Only what is known of the values the clauses read.
        self.facts.append(&mut self.assumptions);
        self.given.clear();
        Ok((requires, ensures))
    }

    /// Translates `e`, evaluated when `pc` holds.
    fn expr(&mut self, e: &TExpr, pc: &str) -> Result<Val, Unsupported> {
        let v = self.expr_of(e, pc)?;
        // A formula that grows with the code faster than the code does (a
        // condition copied into each branch after it, say) is a bug in the
        // verifier; past a limit, the function's goals are left unchecked
        // rather than take the machine's memory.
        let big = |t: &str| t.len() > MAX_TERM_BYTES;
        if v.term.as_deref().is_some_and(big) || big(pc) {
            return Err(format!("formulas past {} MB", MAX_TERM_BYTES >> 20));
        }
        Ok(v)
    }

    fn expr_of(&mut self, e: &TExpr, pc: &str) -> Result<Val, Unsupported> {
        use TExprKind as K;
        match &e.kind {
            K::Int(n) => Ok(Val::of(int(*n))),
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
                if x.ty == Types::FLOAT || x.ty == Types::FLOAT32 {
                    // Not followed, as in [`Cx::binary`].
                    let term = self.sort(x.ty).map(|s| self.new_const(&s));
                    return Ok(Val {
                        term,
                        returns: v.returns,
                    });
                }
                let t = self.need(v.term, x)?;
                let term = match op {
                    UnOp::Neg if x.ty == Types::INT => {
                        let term = format!("(- {t})");
                        self.no_overflow("-", e.span, pc, &term);
                        term
                    }
                    UnOp::Not => format!("(not {t})"),
                    _ => return Err("arithmetic on Float".into()),
                };
                Ok(Val {
                    term: Some(term),
                    returns: v.returns,
                })
            }
            K::Binary(op, l, r) => self.binary(*op, l, r, e.span, pc),
            K::Num(op, args) if op.is_bits() => self.bits(*op, args, e.span, pc),
            K::Num(
                op @ (NumOp::WrappingAdd
                | NumOp::WrappingSub
                | NumOp::WrappingMul
                | NumOp::WrappingNeg),
                args,
            ) => {
                let mut pc = pc.to_string();
                let mut returns = Vec::new();
                let mut terms = Vec::new();
                for a in args {
                    let v = self.expr(a, &pc)?;
                    terms.push(self.need(v.term, a)?);
                    pc = after(&pc, &v.returns);
                    returns.extend(v.returns);
                }
                let exact = match op {
                    NumOp::WrappingAdd => format!("(+ {} {})", terms[0], terms[1]),
                    NumOp::WrappingSub => format!("(- {} {})", terms[0], terms[1]),
                    NumOp::WrappingMul => format!("(* {} {})", terms[0], terms[1]),
                    _ => format!("(- {})", terms[0]),
                };
                // The exact result modulo 2^64, as an Int: no goal.
                let term = format!(
                    "(- (mod (+ {exact} 9223372036854775808) 18446744073709551616) 9223372036854775808)"
                );
                Ok(Val {
                    term: Some(term),
                    returns,
                })
            }
            // What is left is of a Float or a Char, which are not followed
            // ([`Cx::binary`]): some value of its type.
            K::Num(op, args) => {
                let mut pc = pc.to_string();
                let mut returns = Vec::new();
                for a in args {
                    let v = self.expr(a, &pc)?;
                    pc = after(&pc, &v.returns);
                    returns.extend(v.returns);
                }
                let term = self.sort(e.ty).map(|s| self.new_const(&s));
                if let (NumOp::CharToInt, Some(t)) = (op, &term) {
                    self.facts
                        .push(format!("(and (<= 0 {t}) (<= {t} 1114111))"));
                }
                Ok(Val { term, returns })
            }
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
                let not = format!("(not {ct})");
                let ev = match els {
                    Some(x) => self.expr(x, &and(&pc, &not))?,
                    None => Val::none(),
                };
                let else_env = std::mem::take(&mut self.env);
                returns.extend(tv.returns);
                returns.extend(ev.returns);
                let branches = vec![
                    Branch {
                        cond: ct,
                        env: then_env,
                        term: tv.term,
                        ends: then.ty == Types::NEVER,
                    },
                    Branch {
                        cond: not,
                        env: else_env,
                        term: ev.term,
                        ends: els.as_ref().is_some_and(|x| x.ty == Types::NEVER),
                    },
                ];
                let term = self.merge(branches);
                Ok(Val { term, returns })
            }
            K::Break | K::Continue => {
                if self.jumps.is_empty() {
                    return Err("`break` and `continue` outside a loop".into());
                }
                // A name of its own, so that the loop tells its jumps
                // apart from the returns among `returns`.
                let p = self.declare("Bool");
                self.facts.push(format!("(= {p} {pc})"));
                let at = (p.clone(), self.env.clone());
                let frame = self.jumps.last_mut().expect("in a loop");
                if matches!(e.kind, K::Break) {
                    frame.breaks.push(at);
                } else {
                    frame.continues.push(at);
                }
                Ok(Val {
                    term: None,
                    returns: vec![(p, None)],
                })
            }
            K::Return(v) => {
                let (term, mut returns) = match v {
                    Some(x) => {
                        let v = self.expr(x, pc)?;
                        (v.term, v.returns)
                    }
                    None => (None, Vec::new()),
                };
                // A name for the path that returns here: the path after it
                // says `(not p)`, which would otherwise copy the whole path
                // condition, and doubles with each return (`?` included).
                let cond = if pc == "true" || !pc.contains(' ') {
                    pc.to_string()
                } else {
                    let p = self.declare("Bool");
                    self.facts.push(format!("(= {p} {pc})"));
                    p
                };
                returns.push((cond, term));
                Ok(Val {
                    term: None,
                    returns,
                })
            }
            // `Err(e)` made with its provenance (SPEC §5), which is not
            // part of its value: the error alone.
            K::Call(Callee::Func(g), args)
                if crate::typeck::provenance_helper(&self.prog.funcs[*g]) == Some(true) =>
            {
                self.alloc(e, Some(1), &args[..1], pc)
            }
            K::Call(Callee::Func(g), args) => self.call(*g, args, e.span, pc),
            K::While(cond, body) => self.while_loop(cond, body, pc),
            K::Alloc { tag, fields, .. } => self.alloc(e, *tag, fields, pc),
            K::Load { obj, offset, .. } => {
                let Some(sort) = self.sort(obj.ty).filter(|s| s.starts_with('D')) else {
                    return Err("closures".into());
                };
                let v = self.expr(obj, pc)?;
                let t = self.need(v.term, obj)?;
                self.invariant(obj.ty, &sort, &t, pc);
                // A tuple's fields stand after a tag, a struct's do not.
                let tag = self.variants(obj.ty).is_some_and(|v| !v.is_struct);
                let field = (offset - TPat::field_base(tag.then_some(0))) / SLOT;
                Ok(Val {
                    term: Some(format!("({sort}_0_{field} {t})")),
                    returns: v.returns,
                })
            }
            K::Match {
                scrut, local, arms, ..
            } => self.match_expr(scrut, *local, arms, pc),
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
                        site: Some(*site),
                        what: what.into(),
                        span: s.span,
                        path: pc.to_string(),
                        goal: t.clone(),
                        assumed: self.assumptions.len(),
                    });
                }
                // Past it, it held.
                self.past(pc, &t);
                Ok(Val {
                    term: None,
                    returns: v.returns,
                })
            }
            K::Str(s) => {
                let lit = smt_string(s);
                self.facts
                    .push(format!("(= {} {})", byte_len(&lit), s.len()));
                Ok(Val::of(lit))
            }
            K::StrLen(x) => {
                let v = self.expr(x, pc)?;
                let t = self.need(v.term, x)?;
                Ok(Val {
                    term: Some(byte_len(&t)),
                    returns: v.returns,
                })
            }
            K::ToStr(x) => {
                let v = self.expr(x, pc)?;
                let t = self.known(v.term, x.ty);
                let term = match t {
                    Some(t) if x.ty == Types::STRING => t,
                    Some(t) if x.ty == Types::BOOL => {
                        self.facts.push(format!("(= {} 4)", byte_len("\"true\"")));
                        self.facts.push(format!("(= {} 5)", byte_len("\"false\"")));
                        format!("(ite {t} \"true\" \"false\")")
                    }
                    // The digits of an `Int`: one to twenty bytes, the same
                    // for the same number.
                    Some(t) if x.ty == Types::INT => {
                        let s = self.op_value("int to_string", &[(t, INT.into())], STRING);
                        self.facts
                            .push(format!("(and (<= 1 {0}) (<= {0} 20))", byte_len(&s)));
                        s
                    }
                    _ => {
                        let s = self.new_const(STRING);
                        self.facts
                            .push(format!("(and (<= 1 {0}) (<= {0} 20))", byte_len(&s)));
                        s
                    }
                };
                Ok(Val {
                    term: Some(term),
                    returns: v.returns,
                })
            }
            K::StrOp(op, args) => self.str_op(*op, args, &e.ty, pc),
            K::ArrayOp(op, args, _) => self.array_op(*op, args, e.ty, e.span, pc),
            // Values the verifier does not model: fine until inspected. A
            // closure can be passed on (to `map`, say), not called.
            K::Float(_) | K::Char(_) | K::MakeClosure { .. } => Ok(Val::none()),
            other => Err(describe(other)),
        }
    }

    /// Joins the branches of an `if` or a `match`: the value, and the locals,
    /// of the branch taken. Branches that do not finish (`return`) are left
    /// out. The conditions are exclusive and, together, exhaustive.
    fn merge(&mut self, branches: Vec<Branch>) -> Option<String> {
        let live: Vec<Branch> = branches.into_iter().filter(|b| !b.ends).collect();
        let (last, rest) = live.split_last()?;
        let mut env = BTreeMap::new();
        'locals: for (k, v) in &last.env {
            let mut acc = v.clone();
            let mut same = true;
            for b in rest.iter().rev() {
                let Some(x) = b.env.get(k) else {
                    continue 'locals;
                };
                same &= x == v;
                acc = format!("(ite {} {x} {acc})", b.cond);
            }
            let value = if same {
                v.clone()
            } else {
                match self.local_sort(*k) {
                    Some(sort) => self.define(&sort, acc),
                    None => continue,
                }
            };
            env.insert(*k, value);
        }
        self.env = env;
        let mut term = last.term.clone()?;
        for b in rest.iter().rev() {
            term = format!("(ite {} {} {term})", b.cond, b.term.clone()?);
        }
        Some(term)
    }

    /// `match`: each arm is taken when its pattern (and guard) holds and no
    /// earlier arm's did.
    fn match_expr(
        &mut self,
        scrut: &TExpr,
        local: u32,
        arms: &[TArm],
        pc: &str,
    ) -> Result<Val, Unsupported> {
        let sv = self.expr(scrut, pc)?;
        let pc = after(pc, &sv.returns);
        let mut returns = sv.returns;
        let t = self.need(sv.term, scrut)?;
        let sort = self.sort(scrut.ty).ok_or("values of this type")?;
        let s = self.define(&sort, t);
        self.env.insert(local, s.clone());
        let before = self.env.clone();
        let mut taken = Vec::new();
        let mut branches = Vec::new();
        for arm in arms {
            self.env = before.clone();
            // Its own condition, then that no earlier arm's held: each
            // earlier arm by its own condition alone, since one that takes
            // in the arms before it would double with every arm.
            let mut own = self.pattern(&arm.pat, &s, scrut.ty)?;
            let mut cond = own.clone();
            for t in &taken {
                cond = and(&cond, &format!("(not {t})"));
            }
            if let Some(g) = &arm.guard {
                let gv = self.expr(g, &and(&pc, &cond))?;
                if !gv.returns.is_empty() {
                    return Err("`return` in a guard".into());
                }
                let gt = self.need(gv.term, g)?;
                cond = and(&cond, &gt);
                own = and(&own, &gt);
            }
            let v = self.expr(&arm.body, &and(&pc, &cond))?;
            returns.extend(v.returns);
            taken.push(own);
            branches.push(Branch {
                cond,
                env: std::mem::take(&mut self.env),
                term: v.term,
                ends: arm.body.ty == Types::NEVER,
            });
        }
        self.env = before;
        let term = self.merge(branches);
        Ok(Val { term, returns })
    }

    /// When the value `s` of type `ty` matches `p`; binds its variables.
    fn pattern(&mut self, p: &TPat, s: &str, ty: Ty) -> Result<String, Unsupported> {
        Ok(match p {
            TPat::Wild => "true".into(),
            TPat::Bind(l) => {
                if self.sort(ty).is_some() {
                    self.env.insert(*l, s.to_string());
                }
                "true".into()
            }
            TPat::Int(n) => format!("(= {s} {})", int(*n)),
            TPat::Bool(true) => s.to_string(),
            TPat::Bool(false) => format!("(not {s})"),
            TPat::Char(_) | TPat::Str(_) => return Err("matching on characters and strings".into()),
            TPat::Ctor { tag, fields } => {
                let sort = self.sort(ty).filter(|x| x.starts_with('D'));
                let Some(sort) = sort else {
                    return Err("values of this type".into());
                };
                let ctor = format!("{sort}_{}", tag.unwrap_or(0));
                // A struct has one constructor, which every value has.
                let mut cond = match tag {
                    Some(_) => format!("((_ is {ctor}) {s})"),
                    None => "true".to_string(),
                };
                let n = self.arity(ty, *tag, fields.len());
                for (i, (fp, fty)) in fields[..n].iter().enumerate() {
                    let c = self.pattern(fp, &format!("({ctor}_{i} {s})"), *fty)?;
                    cond = and(&cond, &c);
                }
                cond
            }
        })
    }

    /// The site and condition of an `Assert` of the given kind.
    fn site_of<'e>(&self, e: &'e TExpr, kind: SiteKind) -> Option<(u32, &'e TExpr)> {
        let TExprKind::Assert { site, cond, .. } = &e.kind else {
            return None;
        };
        (self.prog.sites[*site as usize - 1].kind == kind).then_some((*site, &**cond))
    }

    /// A contract clause's value, evaluated on `pc`.
    fn clause(&mut self, c: &TExpr, pc: &str) -> Result<String, Unsupported> {
        self.claim(c, pc)?
            .ok_or_else(|| "a loop clause the verifier cannot read".to_string())
    }

    /// `while`: the invariants hold on entry; a pass that starts in any state
    /// where they and the condition hold ends in one where they hold again,
    /// with the measure (`decreases`) at least 0 before and smaller after.
    /// Past the loop, the invariants hold and the condition does not.
    fn while_loop(&mut self, cond: &TExpr, body: &TExpr, pc: &str) -> Result<Val, Unsupported> {
        use TExprKind as K;
        let mut invariants = Vec::new();
        let mut cond = cond;
        if let K::Block(stmts, Some(tail)) = &cond.kind {
            let found: Vec<_> = stmts
                .iter()
                .filter_map(|s| self.site_of(s, SiteKind::Invariant))
                .collect();
            if !stmts.is_empty() && found.len() == stmts.len() {
                invariants = found;
                cond = tail;
            }
        }
        // The run-time check of `decreases` starts the body (see `while_expr`).
        let mut measure = None;
        let mut body = body;
        if let K::Block(stmts, Some(tail)) = &body.kind
            && stmts.len() == 4
            && let Some((site, _)) = self.site_of(&stmts[1], SiteKind::Decreases)
            && let K::SetLocal(_, m) = &stmts[0].kind
        {
            measure = Some((site, &**m));
            body = tail;
        }
        // On entry.
        for (site, inv) in &invariants {
            let t = self.clause(inv, pc)?;
            let (text, span) = self.site_text(*site);
            self.goal(
                Some(*site),
                format!("invariant {text}: on entry"),
                span,
                pc,
                t,
            );
        }
        // Any pass: the locals the loop sets may have any values.
        let mut set = BTreeSet::new();
        for e in [cond, body] {
            each(e, &mut |e| {
                if let K::SetLocal(i, _) = &e.kind {
                    set.insert(*i);
                }
            });
        }
        // Invariants the verifier finds: candidates that hold on entry.
        let candidates = self.candidates(&set, cond, body, pc);
        for &i in &set {
            match self.local_sort(i) {
                Some(sort) => {
                    let c = self.new_const(&sort);
                    self.env.insert(i, c);
                }
                None => {
                    self.env.remove(&i);
                }
            }
        }
        for (_, inv) in &invariants {
            let t = self.clause(inv, pc)?;
            self.assumptions.push(format!("(=> {pc} {t})"));
        }
        // Each candidate is assumed at the head behind a name of its own,
        // which is asserted once the candidate is shown to be kept.
        let mut guarded = Vec::new();
        for c in candidates {
            if let Some(h) = self.candidate_term(&c, pc) {
                let g = self.declare("Bool");
                self.assumptions.push(format!("(=> {pc} (=> {g} {h}))"));
                guarded.push((c, g));
            }
        }
        let cv = self.expr(cond, pc)?;
        if !cv.returns.is_empty() {
            return Err("`return` in a loop condition".into());
        }
        let ct = self.need(cv.term, cond)?;
        let head = self.env.clone();
        let inside = and(pc, &ct);
        let mut before = None;
        if let Some((site, m)) = measure {
            let t = self.clause(m, &inside)?;
            let (text, span) = self.site_text(site);
            let c = self.define(INT, t);
            self.goal(
                Some(site),
                format!("decreases {text}: at least 0"),
                span,
                &inside,
                format!("(>= {c} 0)"),
            );
            before = Some((site, c));
        }
        self.jumps.push(Jumps::default());
        let bv = self.expr(body, &inside);
        let frame = self.jumps.pop().expect("pushed above");
        let bv = bv?;
        // The pass goes on past its end and each `continue`, with the
        // locals of each; it leaves the loop at each `break`.
        let jumped: BTreeSet<&String> = frame
            .breaks
            .iter()
            .chain(&frame.continues)
            .map(|(p, _)| p)
            .collect();
        let fallthrough = after(&inside, &bv.returns);
        let returns: Vec<_> = bv
            .returns
            .iter()
            .filter(|(p, _)| !jumped.contains(p))
            .cloned()
            .collect();
        let end = if frame.continues.is_empty() {
            fallthrough
        } else {
            let mut ends = vec![fallthrough.clone()];
            let mut branches: Vec<Branch> = frame
                .continues
                .iter()
                .map(|(p, env)| {
                    ends.push(p.clone());
                    Branch {
                        cond: p.clone(),
                        env: env.clone(),
                        term: None,
                        ends: false,
                    }
                })
                .collect();
            branches.push(Branch {
                cond: fallthrough,
                env: std::mem::take(&mut self.env),
                term: None,
                ends: false,
            });
            self.merge(branches);
            format!("(or {})", ends.join(" "))
        };
        self.inferred(guarded, &end);
        for (site, inv) in &invariants {
            let t = self.clause(inv, &end)?;
            let (text, span) = self.site_text(*site);
            self.goal(
                Some(*site),
                format!("invariant {text}: kept by each pass"),
                span,
                &end,
                t,
            );
        }
        if let (Some((site, m0)), Some((_, m))) = (before, measure) {
            let t = self.clause(m, &end)?;
            let (text, span) = self.site_text(site);
            self.goal(
                Some(site),
                format!("decreases {text}: goes down"),
                span,
                &end,
                format!("(< {t} {m0})"),
            );
        }
        // After the loop: the condition was false at the head of a pass,
        // or a `break` left it, with the locals it had there.
        self.env = head;
        if frame.breaks.is_empty() {
            self.assumptions.push(format!("(=> {pc} (not {ct}))"));
        } else {
            let mut exits = vec![format!("(not {ct})")];
            let mut branches: Vec<Branch> = frame
                .breaks
                .iter()
                .map(|(p, env)| {
                    exits.push(p.clone());
                    Branch {
                        cond: p.clone(),
                        env: env.clone(),
                        term: None,
                        ends: false,
                    }
                })
                .collect();
            branches.push(Branch {
                cond: format!("(not {ct})"),
                env: std::mem::take(&mut self.env),
                term: None,
                ends: false,
            });
            self.merge(branches);
            self.assumptions
                .push(format!("(=> {pc} (or {}))", exits.join(" ")));
        }
        Ok(Val {
            term: None,
            returns,
        })
    }

    /// Candidate invariants of a loop that sets the locals `set`, those
    /// that hold on entry: for each `Int` local, that it stays at least or
    /// at most where it started, at least 0, and within the bounds the
    /// condition compares it with (or one past them); for two such locals,
    /// that their difference stays on one side of where it started.
    fn candidates<'e>(
        &mut self,
        set: &BTreeSet<u32>,
        cond: &'e TExpr,
        body: &TExpr,
        pc: &str,
    ) -> Vec<Candidate<'e>> {
        use TExprKind as K;
        if !self.infer || !self.prefix.is_empty() || self.in_contract {
            return Vec::new();
        }
        let ints: Vec<(u32, String)> = set
            .iter()
            .filter(|i| self.local_sort(**i).as_deref() == Some(INT))
            .filter_map(|i| Some((*i, self.env.get(i)?.clone())))
            .collect();
        // Arrays of `Int`s the loop sets.
        let arrays: Vec<u32> = set
            .iter()
            .copied()
            .filter(|i| {
                self.local_ty(*i).is_some_and(|t| {
                    self.array_elem(t) == Some(Types::INT)
                        && !matches!(self.types.borrow().kind(t), TyKind::Adt(a, _) if *a == BYTES)
                })
            })
            .filter(|i| self.env.contains_key(i))
            .collect();
        if ints.is_empty() && arrays.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (x, e) in &ints {
            out.push(Candidate::Start(*x, ">=", e.clone()));
            out.push(Candidate::Start(*x, "<=", e.clone()));
            out.push(Candidate::Start(*x, ">=", "0".into()));
        }
        // The comparisons the condition makes, outside `||`.
        let mut stack = vec![cond];
        while let Some(e) = stack.pop() {
            if let K::Binary(op, l, r) = &e.kind {
                match op {
                    BinOp::And => {
                        stack.push(l);
                        stack.push(r);
                    }
                    BinOp::Lt | BinOp::Le if l.ty == Types::INT => {
                        out.push(Candidate::Compare(l, r, 0));
                        out.push(Candidate::Compare(l, r, 1));
                    }
                    BinOp::Gt | BinOp::Ge if l.ty == Types::INT => {
                        out.push(Candidate::Compare(r, l, 0));
                        out.push(Candidate::Compare(r, l, 1));
                    }
                    _ => {}
                }
            }
        }
        for (k, (x, ex)) in ints.iter().enumerate().take(4) {
            for (y, ey) in ints.iter().skip(k + 1).take(3) {
                let d = format!("(- {ex} {ey})");
                out.push(Candidate::Difference(*x, *y, "<=", d.clone()));
                out.push(Candidate::Difference(*x, *y, ">=", d));
            }
        }
        out.truncate(MAX_CANDIDATES);
        // For each array, a bound on every element: 0, the numbers of the
        // loop, and the `Int` locals the loop sets (a counter).
        if !arrays.is_empty() {
            let mut numbers: Vec<i64> = vec![0];
            for e in [cond, body] {
                each(e, &mut |e| {
                    if let K::Int(n) = e.kind
                        && !numbers.contains(&n)
                    {
                        numbers.push(n);
                    }
                });
            }
            // One less too: `x < n` or `% n` leaves at most `n - 1`.
            let less: Vec<i64> = numbers.iter().filter(|n| **n > 0).map(|n| n - 1).collect();
            for n in less {
                if !numbers.contains(&n) {
                    numbers.push(n);
                }
            }
            numbers.truncate(8);
            let mut ranges = Vec::new();
            for &a in arrays.iter().take(3) {
                for &n in &numbers {
                    ranges.push(Candidate::Range(a, true, Bound::Number(n)));
                    ranges.push(Candidate::Range(a, false, Bound::Number(n)));
                }
                let entry = self.env.get(&a).cloned();
                let hi = match (entry, self.local_ty(a)) {
                    (Some(t), Some(ty)) => self.range(ty, &t).map(|(_, hi)| hi),
                    _ => None,
                };
                for (x, ex) in ints.iter().take(3) {
                    if let Some(hi) = &hi {
                        ranges.push(Candidate::Range(
                            a,
                            true,
                            Bound::Since(*x, format!("(- {hi} {ex})")),
                        ));
                    }
                    ranges.push(Candidate::Range(a, true, Bound::Local(*x)));
                }
            }
            ranges.truncate(MAX_RANGE_CANDIDATES);
            out.extend(ranges);
        }
        // Each array's length, against where it started.
        for &a in &arrays {
            if let (Some(t), Some(sort)) = (self.env.get(&a).cloned(), self.local_sort(a)) {
                let len = format!("({sort}_0_0 {t})");
                out.push(Candidate::Length(a, "=", len.clone()));
                out.push(Candidate::Length(a, ">=", len));
            }
        }
        // Those about where a local starts hold on entry as they are; the
        // others are asked about.
        let mut kept = Vec::new();
        let mut asked = Vec::new();
        for c in out {
            match &c {
                Candidate::Start(_, _, start) if start != "0" => kept.push(c),
                Candidate::Difference(..) | Candidate::Length(..) => kept.push(c),
                _ => {
                    if let Some(t) = self.candidate_term(&c, pc) {
                        asked.push((c, t));
                    }
                }
            }
        }
        // Arrays' apart from the rest: a question the solver cannot answer
        // in time loses only its own.
        let (mut arrays, mut rest): (Vec<_>, Vec<_>) =
            asked.into_iter().partition(|(c, _)| c.is_array());
        for asked in [&mut rest, &mut arrays] {
            loop {
                let terms: Vec<String> = asked.iter().map(|(_, t)| t.clone()).collect();
                match self.broken(pc, &terms, &[]) {
                    Some(b) if b.iter().any(|x| *x) => {
                        let mut b = b.into_iter();
                        asked.retain(|_| !b.next().unwrap_or(true));
                    }
                    Some(_) => break,
                    None => {
                        asked.clear();
                        break;
                    }
                }
            }
        }
        kept.extend(rest.into_iter().chain(arrays).map(|(c, _)| c));
        kept
    }

    /// What the candidate says with the locals' current values.
    fn candidate_term(&mut self, c: &Candidate, pc: &str) -> Option<String> {
        Some(match c {
            Candidate::Start(x, rel, start) => format!("({rel} {} {start})", self.env.get(x)?),
            Candidate::Difference(x, y, rel, start) => format!(
                "({rel} (- {} {}) {start})",
                self.env.get(x)?,
                self.env.get(y)?
            ),
            Candidate::Compare(l, r, plus) => {
                let l = self.quiet(l, pc)?;
                let r = self.quiet(r, pc)?;
                format!("(<= {l} (+ {r} {plus}))")
            }
            Candidate::Length(a, rel, start) => {
                let sort = self.local_sort(*a)?;
                format!("({rel} ({sort}_0_0 {}) {start})", self.env.get(a)?)
            }
            Candidate::Range(a, upper, bound) => {
                let ty = self.local_ty(*a)?;
                let sort = self.sort(ty)?;
                let t = self.env.get(a)?.clone();
                let (lo, hi) = self.range(ty, &t)?;
                let b = match bound {
                    Bound::Number(n) => int(*n),
                    Bound::Local(x) => self.env.get(x)?.clone(),
                    Bound::Since(x, start) => format!("(+ {} {start})", self.env.get(x)?),
                };
                let holds = if *upper {
                    format!("(<= {hi} {b})")
                } else {
                    format!("(<= {b} {lo})")
                };
                format!("(=> (> ({sort}_0_0 {t}) 0) {holds})")
            }
        })
    }

    /// The value of `e`, with no goals of its own (it is evaluated again to
    /// state a candidate, not run).
    fn quiet(&mut self, e: &TExpr, pc: &str) -> Option<String> {
        let goals = self.goals.len();
        let saved_contract = std::mem::replace(&mut self.in_contract, true);
        let saved_defined = self.defined.replace(Vec::new());
        let saved_overflow = std::mem::replace(&mut self.overflow, false);
        let v = self.expr(e, pc);
        self.defined = saved_defined;
        self.in_contract = saved_contract;
        self.overflow = saved_overflow;
        self.goals.truncate(goals);
        let v = v.ok()?;
        if !v.returns.is_empty() {
            return None;
        }
        v.term
    }

    /// Keeps the candidates that each pass keeps, given the others
    /// (Houdini): drops those a pass can break, until none can be, and
    /// asserts the rest.
    fn inferred(&mut self, guarded: Vec<(Candidate, String)>, end: &str) {
        // Arrays' apart from the rest, as in [`Cx::candidates`].
        let (arrays, rest): (Vec<_>, Vec<_>) = guarded.into_iter().partition(|(c, _)| c.is_array());
        self.inferred_of(rest, end);
        self.inferred_of(arrays, end);
    }

    fn inferred_of(&mut self, mut guarded: Vec<(Candidate, String)>, end: &str) {
        let ends: Vec<Option<String>> = guarded
            .iter()
            .map(|(c, _)| self.candidate_term(c, end))
            .collect();
        let mut live: Vec<(String, String)> = guarded
            .drain(..)
            .zip(ends)
            .filter_map(|((_, g), e)| Some((g, e?)))
            .collect();
        while !live.is_empty() {
            let names: Vec<String> = live.iter().map(|(g, _)| g.clone()).collect();
            let terms: Vec<String> = live.iter().map(|(_, e)| e.clone()).collect();
            match self.broken(end, &terms, &names) {
                Some(b) if b.iter().any(|x| *x) => {
                    let mut b = b.into_iter();
                    live.retain(|_| !b.next().unwrap_or(true));
                }
                Some(_) => break,
                None => {
                    live.clear();
                    self.lost = true;
                }
            }
        }
        for (g, _) in live {
            self.facts.push(g);
        }
    }

    /// Which of `terms` can be false where `path` holds, given the facts
    /// and assumptions so far and `given`: one question to the solver, whose
    /// counterexample says which. All `false` if none can be; `None` if the
    /// solver cannot answer in time.
    fn broken(&mut self, path: &str, terms: &[String], given: &[String]) -> Option<Vec<bool>> {
        if terms.is_empty() {
            return Some(Vec::new());
        }
        let (facts, decls, fresh) = (self.facts.len(), self.decls.len(), self.fresh);
        self.facts.extend(given.iter().cloned());
        let names: Vec<String> = terms
            .iter()
            .map(|t| self.define("Bool", t.clone()))
            .collect();
        let g = Pending {
            what: "a loop invariant the verifier looks for".into(),
            site: None,
            span: self.f.span,
            path: path.to_string(),
            goal: format!("(and {})", names.join(" ")),
            assumed: self.assumptions.len(),
        };
        let saved = std::mem::replace(&mut self.timeout_ms, infer_timeout_ms());
        self.sliced = true;
        let solver = self.solver.clone();
        let out = self.run_solver(&solver, &g, &names);
        self.sliced = false;
        self.timeout_ms = saved;
        self.facts.truncate(facts);
        self.decls.truncate(decls);
        self.fresh = fresh;
        match out {
            Ok(Outcome::Proved) => Some(vec![false; terms.len()]),
            Ok(Outcome::Refuted(values)) => {
                let skip = values.len().saturating_sub(terms.len());
                Some(values[skip..].iter().map(|(_, v)| v != "true").collect())
            }
            _ => None,
        }
    }

    fn goal(&mut self, site: Option<u32>, what: String, span: Span, path: &str, goal: String) {
        self.goals.push(Pending {
            site,
            what,
            span,
            path: path.to_string(),
            goal,
            assumed: self.assumptions.len(),
        });
    }

    fn local_sort(&self, i: u32) -> Option<String> {
        self.sort(self.local_ty(i)?)
    }

    fn local_ty(&self, i: u32) -> Option<Ty> {
        let f = self.f;
        Some(if (i as usize) < f.params.len() {
            f.params[i as usize]
        } else {
            *f.locals.get(i as usize - f.params.len())?
        })
    }

    /// A string operation: exact where SMT strings say the same thing
    /// (prefixes, suffixes), else a fresh value with what is known of it.
    fn str_op(
        &mut self,
        op: crate::typeck::StrOp,
        args: &[TExpr],
        ty: &Ty,
        pc: &str,
    ) -> Result<Val, Unsupported> {
        use crate::typeck::StrOp as S;
        let mut pc = pc.to_string();
        let mut returns = Vec::new();
        let mut terms = Vec::new();
        for a in args {
            let v = self.expr(a, &pc)?;
            pc = after(&pc, &v.returns);
            returns.extend(v.returns);
            terms.push(self.known(v.term, a.ty));
        }
        let arg = |i: usize| terms.get(i).cloned().flatten();
        let term = match (op, arg(0), arg(1)) {
            (S::StartsWith, Some(s), Some(p)) => format!("(str.prefixof {p} {s})"),
            (S::EndsWith, Some(s), Some(p)) => format!("(str.suffixof {p} {s})"),
            _ => {
                let sort = self.sort(*ty).ok_or("this string operation")?;
                // The same operation on the same values gives the same
                // result: a function of them, when they are all known.
                let sorts: Vec<Option<String>> = args.iter().map(|a| self.sort(a.ty)).collect();
                let known: Option<Vec<(String, String)>> = terms
                    .iter()
                    .zip(sorts)
                    .map(|(t, s)| Some((t.clone()?, s?)))
                    .collect();
                let r = match known {
                    Some(known) => self.op_value(&format!("str {op:?}"), &known, &sort),
                    None => self.new_const(&sort),
                };
                let fact = match (op, arg(0), arg(1)) {
                    // A byte offset, or -1 when `p` is not in `s`.
                    (S::Find, Some(s), Some(p)) => Some(format!(
                        "(and (<= (- 1) {r}) (<= {r} {}) (= (= {r} (- 1)) (not (str.contains {s} {p}))))",
                        byte_len(&s)
                    )),
                    (S::Slice | S::Trim, Some(s), _) => {
                        Some(format!("(<= {} {})", byte_len(&r), byte_len(&s)))
                    }
                    (S::Byte, _, _) => Some(format!("(and (<= 0 {r}) (<= {r} 255))")),
                    (S::FromChar, _, _) => {
                        Some(format!("(and (<= 1 {0}) (<= {0} 4))", byte_len(&r)))
                    }
                    _ => None,
                };
                self.facts.extend(fact);
                r
            }
        };
        Ok(Val {
            term: Some(term),
            returns,
        })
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

    /// A goal that the `Int` arithmetic `term` does not overflow. An
    /// overflow fails at the operator's site: past it, it did not happen.
    fn no_overflow(&mut self, op: &str, span: Span, pc: &str, term: &str) {
        if self.overflow {
            let site = self.prog.sites.iter().position(|s| {
                s.kind == SiteKind::Overflow
                    && (s.span.file, s.span.line, s.span.col) == (span.file, span.line, span.col)
            });
            self.goal(
                site.map(|i| i as u32 + 1),
                format!("`{op}` does not overflow"),
                span,
                pc,
                in_range(term),
            );
        }
        if !self.in_contract {
            self.assumptions
                .push(format!("(=> {pc} {})", in_range(term)));
        }
    }

    /// A bit operation on `Int`s, exactly, on their 64 bits. A shift's
    /// amount outside 0 to 63 fails, like an overflow: a goal where it is not
    /// a literal (the type checker refuses one out of range), and past it,
    /// the amount is in range.
    fn bits(
        &mut self,
        op: NumOp,
        args: &[TExpr],
        span: Span,
        pc: &str,
    ) -> Result<Val, Unsupported> {
        let mut pc = pc.to_string();
        let mut returns = Vec::new();
        let mut terms = Vec::new();
        for a in args {
            let v = self.expr(a, &pc)?;
            terms.push(self.need(v.term, a)?);
            pc = after(&pc, &v.returns);
            returns.extend(v.returns);
        }
        // Each operand's 64 bits. One that is itself a bit operation's result
        // is the bits it was; a number is a bit-vector literal; another `Int`
        // gets a fresh bit-vector whose value it is (below, where it is used).
        // The solver handles `bv2int` (a sum of the bits) much better than
        // `int2bv` (a remainder).
        let mut fresh = Vec::new();
        let operands: Vec<String> = terms
            .iter()
            .map(|t| match (unwrap_bits(t), t.parse::<i64>()) {
                (Some(bits), _) => bits.to_string(),
                (None, Ok(n)) => format!("(_ bv{} 64)", n as u64),
                (None, Err(_)) => match self.bits.get(t) {
                    Some(b) => b.clone(),
                    None => {
                        // Named after the term, so that the two versions
                        // `ayu diff` compares share the bits of a parameter.
                        let b = if t.contains(['|', '\\']) {
                            format!("{}b{}", self.prefix, self.fresh + 1 + fresh.len())
                        } else {
                            format!("|bits {t}|")
                        };
                        fresh.push((b.clone(), t.clone()));
                        b
                    }
                },
            })
            .collect();
        let b = |i: usize| operands[i].clone();
        let bv = |f: &str| format!("(bits.int ({f} {} {}))", b(0), b(1));
        // A shift's amount, 0 to 63, as bits: by cases, which the solver
        // handles better than converting an `Int`.
        let shift = |f: &str| match unwrap_bits(&terms[1]) {
            Some(n) => format!("(bits.int ({f} {} {n}))", b(0)),
            None => format!("(bits.int ({f} {} (bits.amount {})))", b(0), terms[1]),
        };
        let x = &terms[0];
        // Where the receiver is an `Int` (not bits) and the other operand a
        // number written in the code, the same result in `Int` arithmetic,
        // which the solver reasons about better.
        let literal = match unwrap_bits(x) {
            None => const_int(args.get(1)),
            Some(_) => None,
        };
        let term = match (op, literal) {
            // `x.bit_and(2^k - 1)`: the low `k` bits.
            (NumOp::BitAnd, Some(m)) if m >= 0 && (m as u64 + 1).is_power_of_two() => {
                format!("(mod {x} {})", m as u128 + 1)
            }
            (NumOp::BitAnd, _) => bv("bvand"),
            (NumOp::BitOr, _) => bv("bvor"),
            (NumOp::BitXor, _) => bv("bvxor"),
            // Two's complement: `-x - 1`, which always fits.
            (NumOp::BitNot, _) if unwrap_bits(x).is_none() => format!("(- (- {x}) 1)"),
            (NumOp::BitNot, _) => format!("(bits.int (bvnot {}))", b(0)),
            (NumOp::ShiftLeft, Some(k)) => format!(
                "(- (mod (+ (* {x} {}) 9223372036854775808) 18446744073709551616) 9223372036854775808)",
                1u128 << k
            ),
            (NumOp::ShiftLeft, _) => shift("bvshl"),
            // Rounding toward negative infinity, as SMT's `div` does.
            (NumOp::ShiftRight, Some(k)) => format!("(div {x} {})", 1u128 << k),
            (NumOp::ShiftRight, _) => shift("bvashr"),
            (NumOp::ShiftRightUnsigned, Some(0)) => x.clone(),
            (NumOp::ShiftRightUnsigned, Some(k)) => {
                format!("(div (mod {x} 18446744073709551616) {})", 1u128 << k)
            }
            (NumOp::ShiftRightUnsigned, _) => shift("bvlshr"),
            // The low 32 bits rotated by the amount's low 5 bits (a shift
            // by 32 is 0 here, so an amount of 0 keeps the word).
            (NumOp::RotateRight32 | NumOp::RotateLeft32, _) => {
                let w = format!("((_ extract 31 0) {})", b(0));
                let a = format!("(bvand ((_ extract 31 0) {}) #x0000001f)", b(1));
                let (to, back) = if op == NumOp::RotateRight32 {
                    ("bvlshr", "bvshl")
                } else {
                    ("bvshl", "bvlshr")
                };
                format!(
                    "(bits.int ((_ zero_extend 32) (bvor ({to} {w} {a}) ({back} {w} (bvsub #x00000020 {a})))))"
                )
            }
            (NumOp::CountOnes, _) => format!("(bits.ones {})", b(0)),
            (NumOp::LeadingZeros, _) => format!("(bits.clz {})", b(0)),
            _ => format!("(bits.ctz {})", b(0)),
        };
        // Ranges the solver would otherwise have to find through the bits,
        // where it often times out: true of every value, so facts.
        let r = &term;
        let range = |lo: &str, hi: &str| format!("(and (<= {lo} {r}) (<= {r} {hi}))");
        match op {
            NumOp::BitAnd => {
                for t in &terms[..2] {
                    self.facts
                        .push(format!("(=> (>= {t} 0) {})", range("0", t)));
                }
            }
            NumOp::BitOr | NumOp::BitXor => {
                let (a, b) = (&terms[0], &terms[1]);
                self.facts.push(format!(
                    "(=> (and (>= {a} 0) (>= {b} 0)) {})",
                    range("0", &format!("(+ {a} {b})"))
                ));
            }
            NumOp::ShiftRight | NumOp::ShiftRightUnsigned => {
                self.facts
                    .push(format!("(=> (>= {x} 0) {})", range("0", x)));
            }
            NumOp::RotateRight32 | NumOp::RotateLeft32 => {
                self.facts.push(range("0", "4294967295"));
            }
            // A shift left by a number written in the code that does not
            // reach the sign bit is a product.
            NumOp::ShiftLeft => {
                if let Some(k) = literal.filter(|k| (0..63).contains(k)) {
                    let limit = 1u128 << (63 - k);
                    self.facts.push(format!(
                        "(=> (and (>= {x} 0) (< {x} {limit})) (= {r} (* {x} {})))",
                        1u128 << k
                    ));
                }
            }
            _ => {}
        }
        self.fresh += fresh.len();
        for (b, t) in fresh {
            // An `Int` beyond 64 bits (in a contract, where `+` is
            // mathematical) has no bits here: its overflow goal fails.
            if term.contains(&b) {
                self.decls
                    .push(format!("(declare-const {b} (_ BitVec 64))"));
                self.facts
                    .push(format!("(=> {} (= {t} (bits.int {b})))", in_range(&t)));
                self.bits.insert(t, b);
            }
        }
        if op.is_shift() && !matches!(args[1].kind, TExprKind::Int(_)) {
            let n = &terms[1];
            let in_range = format!("(and (<= 0 {n}) (<= {n} 63))");
            if self.overflow {
                let site = self.prog.sites.iter().position(|s| {
                    s.kind == SiteKind::Shift
                        && (s.span.file, s.span.line, s.span.col)
                            == (span.file, span.line, span.col)
                });
                self.goal(
                    site.map(|i| i as u32 + 1),
                    format!("`{}` shifts by 0 to 63", op.method()),
                    span,
                    &pc,
                    in_range.clone(),
                );
            }
            self.past(&pc, &in_range);
        }
        Ok(Val {
            term: Some(term),
            returns,
        })
    }

    fn binary(
        &mut self,
        op: BinOp,
        l: &TExpr,
        r: &TExpr,
        span: Span,
        pc: &str,
    ) -> Result<Val, Unsupported> {
        let lv = self.expr(l, pc)?;
        if matches!(l.ty, Types::FLOAT | Types::FLOAT32 | Types::CHAR) {
            // Floats and characters are not followed: the result is some value of its
            // type, which proves nothing about it and holds back nothing
            // else in the function. Both sides still run.
            let pc_r = after(pc, &lv.returns);
            let rv = self.expr(r, &pc_r)?;
            let mut returns = lv.returns;
            returns.extend(rv.returns);
            let ty = match op {
                BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => l.ty,
                _ => Types::BOOL,
            };
            let term = self.sort(ty).map(|s| self.new_const(&s));
            return Ok(Val { term, returns });
        }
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
        if l.ty == Types::STRING {
            let term = match op {
                BinOp::Add => {
                    let term = format!("(str.++ {lt} {rt})");
                    let c = self.define(STRING, term);
                    self.facts.push(format!(
                        "(= {} (+ {} {}))",
                        byte_len(&c),
                        byte_len(&lt),
                        byte_len(&rt)
                    ));
                    if let Some(b) = bounds(STRING, &c) {
                        self.known_of(&pc_r, &b);
                    }
                    c
                }
                BinOp::Eq => format!("(= {lt} {rt})"),
                BinOp::Ne => format!("(not (= {lt} {rt}))"),
                _ => return Err("this operation on strings".into()),
            };
            return Ok(Val {
                term: Some(term),
                returns,
            });
        }
        if l.ty != Types::INT && l.ty != Types::BOOL {
            return Err("values other than Int and Bool".into());
        }
        let f = |name: &str| format!("({name} {lt} {rt})");
        let term = match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul => {
                let (name, sym) = match op {
                    BinOp::Add => ("+", "+"),
                    BinOp::Sub => ("-", "-"),
                    _ => ("*", "*"),
                };
                let term = f(name);
                self.no_overflow(sym, span, &pc_r, &term);
                term
            }
            BinOp::Div | BinOp::Rem => {
                // Division by zero fails: past here it did not happen.
                self.past(&pc_r, &format!("(not (= {rt} 0))"));
                // Wasm rounds toward zero; SMT-LIB's `div` and `mod` do not.
                let q = format!("(div (abs {lt}) (abs {rt}))");
                let m = format!("(mod (abs {lt}) (abs {rt}))");
                if op == BinOp::Div {
                    // MIN / -1 overflows, as `+`, `-` and `*` can.
                    let term = format!("(ite (= (>= {lt} 0) (>= {rt} 0)) {q} (- {q}))");
                    self.no_overflow("/", span, &pc_r, &term);
                    term
                } else {
                    // MIN % -1 fails as MIN / -1 does, though its result, 0,
                    // would fit: the goal is the quotient's.
                    let quotient = format!("(ite (= (>= {lt} 0) (>= {rt} 0)) {q} (- {q}))");
                    if !matches!(r.kind, TExprKind::Int(n) if n > 0) {
                        self.no_overflow("%", span, &pc_r, &quotient);
                    }
                    format!("(ite (>= {lt} 0) {m} (- {m}))")
                }
            }
            BinOp::Eq => f("="),
            BinOp::Ne => format!("(not (= {lt} {rt}))"),
            BinOp::Lt => f("<"),
            BinOp::Le => f("<="),
            BinOp::Gt => f(">"),
            BinOp::Ge => f(">="),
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
        if callee.prelude
            && crate::typeck::prelude_name(&name) == "list_len"
            && let [Some(xs)] = &terms[..]
            && let Some(sort) = self.sort(callee.params[0])
        {
            let term = format!("(len_{sort} {xs})");
            self.facts.push(length_range(&term));
            return Ok(Val {
                term: Some(term),
                returns,
            });
        }
        // `compare`, `min` and `max` of two `Int`s: what they return, not an
        // unknown value (a counterexample would otherwise pick any).
        if callee.prelude
            && callee.params == [Types::INT, Types::INT]
            && callee.ret == Types::INT
            && let [Some(a), Some(b)] = &terms[..]
            && let Some(term) = match name.rsplit('.').next() {
                Some("compare") => Some(format!("(ite (< {a} {b}) (- 1) (ite (> {a} {b}) 1 0))")),
                Some("min") => Some(format!("(ite (<= {a} {b}) {a} {b})")),
                Some("max") => Some(format!("(ite (>= {a} {b}) {a} {b})")),
                _ => None,
            }
        {
            return Ok(Val {
                term: Some(term),
                returns,
            });
        }
        // `a.all(fn(x) { lo <= x && x <= hi })` on an array of `Int`s: that
        // its range is within those bounds.
        if callee.prelude
            && crate::typeck::prelude_name(&name).split('[').next() == Some("array_all")
            && let [arr, f] = args
            && let Some(Some(a)) = terms.first()
            && let Some(term) = self.all_within(arr.ty, a, f, &pc)
        {
            return Ok(Val {
                term: Some(term),
                returns,
            });
        }
        // `is_some()`, `is_none()`, `is_ok()` and `is_err()` are which
        // variant the value is: the solver sees through them, so that an
        // `ensures result.is_err()` says as much as a `match` would.
        if callee.prelude
            && let Some((variant, holds)) = match name.split('[').next().unwrap_or("") {
                "option_is_some" => Some(("Some", true)),
                "option_is_none" => Some(("Some", false)),
                "result_is_ok" => Some(("Ok", true)),
                "result_is_err" => Some(("Ok", false)),
                _ => None,
            }
            && let [Some(x)] = &terms[..]
            && let Some(sort) = self.sort(callee.params[0]).filter(|s| s.starts_with('D'))
            && let Some(shape) = self.variants(callee.params[0])
            && let Some(tag) = shape.variants.iter().position(|(n, _)| n == variant)
        {
            let test = format!("((_ is {sort}_{tag}) {x})");
            return Ok(Val {
                term: Some(if holds { test } else { format!("(not {test})") }),
                returns,
            });
        }
        // The callee's contract, over the arguments.
        let saved = std::mem::take(&mut self.env);
        let saved_overflow = std::mem::replace(&mut self.overflow, false);
        for (i, t) in terms.iter().enumerate() {
            if let Some(t) = t {
                self.env.insert(i as u32, t.clone());
            }
        }
        let from = self.assumptions.len();
        let mut requires = Vec::new();
        let mut result = Err("unsupported");
        let caller = self.contract_of.replace(&callee.package);
        for (site, c) in &callee.requires {
            let (text, _) = self.site_text(*site);
            let goal = self.claim(c, "true").ok().flatten();
            requires.push((*site, text, goal));
        }
        self.contract_of = caller;
        // The `requires` are checked before the body runs: what is known
        // past a point of the body ([`Cx::inline`]) does not prove them.
        let before = self.assumptions.len();
        // The result: the callee's body over the arguments, an application
        // of the pure callee, or a fresh value.
        let sort = self.sort(callee.ret);
        if let Some(t) = self.inline(g, &terms, &pc) {
            result = Ok(t);
        } else if let Some(sort) = sort {
            let all: Option<Vec<String>> = terms.iter().cloned().collect();
            let term = match all {
                Some(all) if callee.effects.is_empty() => {
                    let uf = self.uf(g, &all, &sort);
                    let term = match uf {
                        Some(uf) if all.is_empty() => uf,
                        Some(uf) => format!("({uf} {})", all.join(" ")),
                        None => self.new_const(&sort),
                    };
                    // What the callee returns is a value the program made.
                    if let Some(b) = bounds(&sort, &term) {
                        self.facts.push(b);
                    }
                    term
                }
                _ => self.new_const(&sort),
            };
            result = Ok(term);
        }
        if let (Ok(t), Some(r)) = (&result, callee.result_local) {
            self.env.insert(r, t.clone());
        }
        let mut ensures = Vec::new();
        let mut trusted = Vec::new();
        // Not `same as`: a build does not check it, so a call may not
        // assume it unless it is proved.
        let sites = &self.prog.sites;
        let not_same = |(site, _): &&(u32, TExpr)| {
            *site == 0 || sites[*site as usize - 1].kind != SiteKind::Same
        };
        // An `ensures` holds because the call returned (`i >= 0`, of a
        // function that fails otherwise). A call in a contract clause may
        // never be made, so its `ensures` says nothing there.
        if self.defined.is_none() {
            let caller = self.contract_of.replace(&callee.package);
            for (_, c) in callee.ensures.iter().filter(not_same) {
                if let Ok(Some(t)) = self.claim(c, "true") {
                    ensures.push(t);
                }
            }
            self.contract_of = caller;
        }
        // The prelude's say what any call would return, made or not.
        for c in &callee.trusted {
            if let Some(t) = self.quiet(c, "true") {
                trusted.push(t);
            }
        }
        self.env = saved;
        self.overflow = saved_overflow;
        self.known_on(from, &pc);
        let all_requires: Vec<String> = requires.iter().filter_map(|(_, _, g)| g.clone()).collect();
        let pre = all_requires
            .iter()
            .fold("true".to_string(), |acc, r| and(&acc, r));
        for t in trusted {
            self.facts.push(format!("(=> {pre} {t})"));
        }
        if self.defined.is_some() {
            if pre != "true" {
                self.past(&pc, &pre);
            }
        } else if !self.in_contract {
            for (site, text, goal) in requires {
                let what = requires_goal(&name, &text);
                match goal {
                    Some(goal) => self.goals.push(Pending {
                        site: Some(site),
                        what,
                        span,
                        path: pc.clone(),
                        goal,
                        assumed: before,
                    }),
                    // The clause reads what the verifier cannot follow.
                    None => return Err(format!("the arguments of '{name}'")),
                }
            }
        }
        // After the goals above: the callee checks its `requires` first.
        for t in ensures {
            self.known_of(&and(&pc, &pre), &t);
        }
        // `filled(n, x)`: every element is `x`. For an `Array` alone, not
        // for `Bytes.filled` (`filled_bytes`): the host reads a file's chunk
        // into one (`fs_chunk_into`, in `fold_chunks`), so its bytes are not
        // the `x` it was made of afterwards.
        if callee.prelude
            && crate::typeck::prelude_name(&name).split('[').next() == Some("filled_array")
            && let (Ok(r), [Some(n), Some(x)]) = (&result, &terms[..])
            && let Some((lo, hi)) = self.range(callee.ret, r)
        {
            self.facts
                .push(format!("(=> (> {n} 0) (and (= {lo} {x}) (= {hi} {x})))"));
        }
        Ok(Val {
            term: result.ok(),
            returns,
        })
    }

    /// `a.all(f)`, for a closure `f` that compares its parameter with
    /// bounds alone (`lo <= x && x <= hi`, or one of them, with `<`, `>`,
    /// `>=` as well): that `a`'s range lies within the bounds, which is the
    /// same thing. The bounds may be numbers or what the closure captures.
    fn all_within(&mut self, arr_ty: Ty, a: &str, f: &TExpr, pc: &str) -> Option<String> {
        use TExprKind as K;
        let K::MakeClosure { func, captures, .. } = &f.kind else {
            return None;
        };
        let sort = self.sort(arr_ty)?;
        let (lo, hi) = self.range(arr_ty, a)?;
        let closure = &self.prog.funcs[*func];
        // The prologue copies the captured values into locals, in order.
        let (prologue, tail): (&[TExpr], &TExpr) = match &closure.body.kind {
            K::Block(stmts, Some(tail)) => (stmts, tail),
            _ => (&[], &closure.body),
        };
        // A block with nothing before its value is the value.
        let mut tail = tail;
        while let K::Block(stmts, Some(t)) = &tail.kind
            && stmts.is_empty()
        {
            tail = t;
        }
        // What the closure's locals that hold them are, here.
        if prologue.len() != captures.len() {
            return None;
        }
        let mut captured: BTreeMap<u32, String> = BTreeMap::new();
        for (stmt, c) in prologue.iter().zip(captures) {
            let K::SetLocal(inner, _) = &stmt.kind else {
                return None;
            };
            let t = self.quiet(c, pc)?;
            captured.insert(*inner, t);
        }
        // The parameter, after the environment.
        let x = 1u32;
        let mut parts = Vec::new();
        let mut stack = vec![tail];
        while let Some(e) = stack.pop() {
            let K::Binary(op, l, r) = &e.kind else {
                return None;
            };
            if *op == BinOp::And {
                stack.push(l);
                stack.push(r);
                continue;
            }
            let is_x = |e: &TExpr| matches!(e.kind, K::Local(i) if i == x);
            // As `x <= b` (upper) or `b <= x` (lower), and how far.
            let (upper, bound, by) = match (op, is_x(l), is_x(r)) {
                (BinOp::Le, true, false) => (true, r, 0),
                (BinOp::Lt, true, false) => (true, r, -1),
                (BinOp::Ge, false, true) => (true, l, 0),
                (BinOp::Gt, false, true) => (true, l, -1),
                (BinOp::Ge, true, false) => (false, r, 0),
                (BinOp::Gt, true, false) => (false, r, 1),
                (BinOp::Le, false, true) => (false, l, 0),
                (BinOp::Lt, false, true) => (false, l, 1),
                _ => return None,
            };
            // Read with the captured values for the closure's locals: it may
            // read no other.
            let mut ok = true;
            each(bound, &mut |e| {
                if let K::Local(i) | K::Move(i) | K::SetLocal(i, _) = &e.kind {
                    ok &= captured.contains_key(i) && !matches!(e.kind, K::SetLocal(..));
                }
            });
            if !ok {
                return None;
            }
            let saved = std::mem::replace(&mut self.env, captured.clone());
            let saved_f = std::mem::replace(&mut self.f, closure);
            let b = self.quiet(bound, pc);
            self.f = saved_f;
            self.env = saved;
            let b = b?;
            let b = if by == 0 { b } else { format!("(+ {b} {by})") };
            parts.push(if upper {
                format!("(<= {hi} {b})")
            } else {
                format!("(<= {b} {lo})")
            });
        }
        if parts.is_empty() {
            return None;
        }
        Some(format!(
            "(=> (> ({sort}_0_0 {a}) 0) (and {}))",
            parts.join(" ")
        ))
    }

    /// The value of a call to `g`, read from `g`'s body with the arguments
    /// for its parameters: for small helpers of the caller's own package
    /// that do no effects, loops or recursion, so that `byte(b, i)` says
    /// what its body says without an `ensures` that repeats it. Another
    /// package's functions are seen only through their contracts, which are
    /// what it promises. A function that such a contract calls (`requires
    /// has_der(value)`) is part of it, and is read wherever the contract is.
    /// `None` when the call is not read through: then the callee is an
    /// unknown function and its contract.
    fn inline(&mut self, g: usize, terms: &[Option<String>], pc: &str) -> Option<String> {
        use TExprKind as K;
        let callee = &self.prog.funcs[g];
        let reads = match self.contract_of {
            Some(package) => callee.package == package,
            None => self.reads && callee.package == self.f.package,
        };
        if !reads
            || !self.prefix.is_empty()
            || self.inlining.len() >= INLINE_DEPTH
            || self.inlining.contains(&g)
            || g == self
                .prog
                .funcs
                .iter()
                .position(|f| std::ptr::eq(f, self.f))?
            || !callee.effects.is_empty()
            || callee.closure
            || callee.import.is_some()
            || callee.prelude
            || self.sort(callee.ret).is_none()
            || terms.iter().any(|t| t.is_none())
            || terms.len() != callee.params.len()
        {
            return None;
        }
        let mut size = 0;
        let mut plain = true;
        each(&callee.body, &mut |e| {
            size += 1;
            plain &= !matches!(
                e.kind,
                K::While(..)
                    | K::Break
                    | K::Continue
                    | K::MakeClosure { .. }
                    | K::CallClosure { .. }
            );
            if let K::Call(Callee::Func(h), _) = &e.kind {
                plain &= *h != g;
            }
        });
        if !plain || size > INLINE_SIZE {
            return None;
        }
        let caller = self.f;
        let saved_env = std::mem::take(&mut self.env);
        let saved_contract = std::mem::replace(&mut self.in_contract, true);
        let saved_overflow = std::mem::replace(&mut self.overflow, false);
        let goals = self.goals.len();
        let assumed = self.assumptions.len();
        let needed = self.defined.as_ref().map_or(0, Vec::len);
        self.f = callee;
        self.inlining.push(g);
        for (i, t) in terms.iter().enumerate() {
            self.env.insert(i as u32, t.clone().expect("checked above"));
        }
        let body = self.expr(&callee.body, "true");
        self.inlining.pop();
        self.f = caller;
        self.env = saved_env;
        self.in_contract = saved_contract;
        self.overflow = saved_overflow;
        // The callee's own goals are its own, and so is what it assumes past
        // them. What is known of the values it made holds here too, where
        // the call was made.
        self.goals.truncate(goals);
        if let Some(defined) = &mut self.defined {
            defined.truncate(needed);
        }
        let made = self.assumptions.split_off(assumed);
        let given = self.given.split_off(&assumed);
        let body = body.ok()?;
        for i in given {
            self.known_of(pc, &made[i - assumed]);
        }
        // The first `return` taken, else the body's value.
        let mut result = body.term;
        for (cond, value) in body.returns.into_iter().rev() {
            result = match (value, result) {
                (Some(v), Some(r)) => Some(format!("(ite {cond} {v} {r})")),
                (Some(v), None) => Some(v),
                (None, r) => r,
            };
        }
        // A name for it, so that the body is written once however often
        // the value is used.
        let sort = self.sort(callee.ret)?;
        Some(self.define(&sort, result?))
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
        // Named by the callee and its contract, so that the two versions of
        // a function in [`relate`] call the same one only if both versions
        // of the callee promise the same (two different contracts assumed of
        // one function could contradict each other, and prove anything).
        let base = callee.name.split('[').next().unwrap_or(&callee.name);
        let contract = self
            .prog
            .signatures
            .iter()
            .find(|s| s.name == base)
            .map_or("", |s| s.signature.as_str());
        let n = format!(
            "|f {} : {} -> {sort} / {}|",
            callee.name,
            sorts.join(" "),
            contract
        )
        .replace(['|', '\\'], "_");
        let n = if self.ufs_per_version {
            format!("|{}{}|", self.prefix, &n[1..n.len() - 1])
        } else {
            format!("|{}|", &n[1..n.len() - 1])
        };
        self.decls
            .push(format!("(declare-fun {n} ({}) {sort})", sorts.join(" ")));
        self.ufs.insert(g, n.clone());
        Some(n)
    }

    /// Asks the solver whether the goal can fail.
    fn solve(&self, solver: &str, g: &Pending) -> Result<Outcome, String> {
        if self
            .deadline
            .is_some_and(|d| std::time::Instant::now() >= d)
        {
            return Ok(Outcome::Unchecked(format!(
                "the function's time ({} ms, AYU_VERIFY_BUDGET_MS) was spent on its other goals",
                budget().as_millis()
            )));
        }
        self.run_solver(solver, g, &[])
    }

    /// Solves `g`; a counterexample gives the parameters' values, then those
    /// of the constants named in `extra`.
    fn run_solver(&self, solver: &str, g: &Pending, extra: &[String]) -> Result<Outcome, String> {
        let mut script = format!(
            "(set-logic ALL)\n(set-option :timeout {})\n",
            self.timeout_ms
        );
        let (datatypes, shapes) = self.datatypes();
        script += &smt_preamble();
        for sort in self.opaque.borrow().iter() {
            script += &format!("(declare-sort {sort} 0)\n");
        }
        script += &datatypes;
        for sort in self.ranged.borrow().iter() {
            script += &format!(
                "(declare-fun lo_{sort} ({sort}) Int)\n(declare-fun hi_{sort} ({sort}) Int)\n"
            );
        }
        for d in &self.decls {
            script += d;
            script.push('\n');
        }
        let all: Vec<&String> = self
            .facts
            .iter()
            .chain(&self.assumptions[..g.assumed])
            .collect();
        let keep = if self.sliced {
            relevant(&self.decls, &all, &[&g.path, &g.goal])
        } else {
            vec![true; all.len()]
        };
        let mut used = format!("{} {}", g.path, g.goal);
        for (fact, keep) in all.iter().zip(keep) {
            if keep {
                script += &format!("(assert {fact})\n");
                used += fact;
            }
        }
        self.guessed
            .set(self.ufs.values().any(|n| used.contains(n.as_str())));
        script += &format!("(assert (not (=> {} {})))\n(check-sat)\n", g.path, g.goal);
        let params: Vec<(String, String)> = self
            .f
            .param_names
            .iter()
            .enumerate()
            .filter(|(i, _)| {
                let ty = self.f.params[*i];
                ty == Types::INT
                    || ty == Types::BOOL
                    || ty == Types::STRING
                    || self.variants(ty).is_some()
                    || self.array_elem(ty).is_some()
            })
            .map(|(i, n)| (n.clone(), format!("p{i}")))
            .chain(extra.iter().map(|c| (c.clone(), c.clone())))
            .collect();
        if !params.is_empty() {
            let names: Vec<&str> = params.iter().map(|(_, p)| p.as_str()).collect();
            script += &format!("(get-value ({}))\n", names.join(" "));
        }
        if std::env::var_os("AYU_SMT_DUMP").is_some() {
            eprintln!("; {}\n{script}", g.what);
        }
        let cached = solver_cache::get(solver, &script);
        let (text, stderr) = match cached {
            Some(text) => (text, String::new()),
            None => {
                let mut child = solver_command(solver)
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
                let text = String::from_utf8_lossy(&out.stdout).into_owned();
                solver_cache::put(solver, &script, &text);
                (text, String::from_utf8_lossy(&out.stderr).into_owned())
            }
        };
        let mut lines = text.lines();
        Ok(match lines.next().map(str::trim) {
            Some("unsat") => Outcome::Proved,
            Some("sat") => {
                let rest: String = lines.collect::<Vec<_>>().join(" ");
                Outcome::Refuted(
                    params
                        .iter()
                        .map(|(name, p)| (name.clone(), value_of(&rest, p, &shapes)))
                        .collect(),
                )
            }
            Some("unknown") | Some("timeout") => {
                Outcome::Unchecked("the solver could not decide it in time".into())
            }
            _ => Outcome::Unchecked(format!(
                "the solver did not take it: {}{}",
                text.lines().next().unwrap_or("").trim(),
                stderr.trim()
            )),
        })
    }

    /// For [`coverage`]: whether the results of [`Self::contract_pair`] can
    /// differ.
    fn solve_open(
        &self,
        solver: &str,
        (differ, r1, r2): &(String, String, String),
    ) -> Result<Covered, String> {
        let g = Pending {
            what: "the contract decides the result".into(),
            site: None,
            span: self.f.span,
            path: "true".into(),
            goal: format!("(not {differ})"),
            assumed: self.assumptions.len(),
        };
        let extra = [r1.clone(), r2.clone()];
        Ok(match self.run_solver(solver, &g, &extra)? {
            Outcome::Proved => Covered::Determined,
            Outcome::Unchecked(why) => Covered::Unchecked(why),
            Outcome::Refuted(mut values) => {
                let b = values.pop().map(|(_, v)| v).unwrap_or_default();
                let a = values.pop().map(|(_, v)| v).unwrap_or_default();
                Covered::Open {
                    args: values,
                    results: (format!("result = {a}"), format!("result = {b}")),
                }
            }
        })
    }

    /// The `declare-datatypes` for the structs and enums used, and how to
    /// show their values, by constructor name.
    fn datatypes(&self) -> (String, HashMap<String, (Shape, usize)>) {
        let mut done = BTreeSet::new();
        let mut heads = Vec::new();
        let mut bodies = Vec::new();
        let mut shapes = HashMap::new();
        // `valid_D x`: the `Int`s in `x` are 64-bit, as every value the
        // program makes. (Not every value of the datatype is.)
        let mut valid = Vec::new();
        loop {
            let todo: Vec<(String, Ty)> = self
                .datatypes
                .borrow()
                .iter()
                .filter(|(n, _)| !done.contains(*n))
                .map(|(n, t)| (n.clone(), *t))
                .collect();
            if todo.is_empty() {
                break;
            }
            for (name, ty) in todo {
                done.insert(name.clone());
                if let Some(elem) = self.array_elem(ty) {
                    // `(A_0 length elements)`; a valid array's length is
                    // in range. (Its elements are checked as they are read.)
                    let es = self.field_sort(elem);
                    heads.push(format!("({name} 0)"));
                    bodies.push(format!(
                        "(({name}_0 ({name}_0_0 Int) ({name}_0_1 (Array Int {es}))))"
                    ));
                    valid.push((
                        format!("(valid_{name} ((x {name})) Bool)"),
                        format!("(and (<= 0 ({name}_0_0 x)) (<= ({name}_0_0 x) {ARR_MAX}))"),
                    ));
                    shapes.insert(
                        format!("{name}_0"),
                        (
                            Shape {
                                name: "Array".into(),
                                is_struct: false,
                                variants: vec![("Array".into(), vec![("0".into(), elem)])],
                            },
                            0,
                        ),
                    );
                    continue;
                }
                let shape = self.variants(ty).expect("a datatype has variants");
                let mut ctors = Vec::new();
                let mut ok = Vec::new();
                for (vi, (_, fields)) in shape.variants.iter().enumerate() {
                    let ctor = format!("{name}_{vi}");
                    let mut text = format!("({ctor}");
                    let mut conds = Vec::new();
                    for (fi, (_, fty)) in fields.iter().enumerate() {
                        let sort = self.field_sort(*fty);
                        text += &format!(" ({ctor}_{fi} {sort})");
                        if let Some(c) = bounds(&sort, &format!("({ctor}_{fi} x)")) {
                            conds.push(c);
                        }
                    }
                    if !conds.is_empty() {
                        ok.push(format!(
                            "(=> ((_ is {ctor}) x) (and true {}))",
                            conds.join(" ")
                        ));
                    }
                    text.push(')');
                    ctors.push(text);
                    shapes.insert(ctor, (shape.clone(), vi));
                }
                heads.push(format!("({name} 0)"));
                bodies.push(format!("({})", ctors.join(" ")));
                // `List`'s length: `Nil` is variant 0, `Cons(head, tail)` 1.
                if crate::typeck::prelude_name(&shape.name) == "List" && shape.variants.len() == 2 {
                    valid.push((
                        format!("(len_{name} ((x {name})) Int)"),
                        format!("(ite ((_ is {name}_1) x) (+ 1 (len_{name} ({name}_1_1 x))) 0)"),
                    ));
                }
                valid.push((
                    format!("(valid_{name} ((x {name})) Bool)"),
                    format!("(and true {})", ok.join(" ")),
                ));
            }
        }
        if heads.is_empty() {
            return (String::new(), shapes);
        }
        let (sigs, defs): (Vec<String>, Vec<String>) = valid.into_iter().unzip();
        let text = format!(
            "(declare-datatypes ({}) ({}))\n(define-funs-rec ({}) ({}))\n",
            heads.join(" "),
            bodies.join(" "),
            sigs.join(" "),
            defs.join(" ")
        );
        (text, shapes)
    }
}

/// A struct or enum, for showing its values.
#[derive(Clone)]
struct Shape {
    name: String,
    is_struct: bool,
    /// Name, and fields (name, type).
    variants: Vec<(String, Vec<(String, Ty)>)>,
}

/// A branch of an `if` or a `match`.
struct Branch {
    /// When it is taken.
    cond: String,
    /// The locals at its end.
    env: BTreeMap<u32, String>,
    term: Option<String>,
    /// It does not finish (it returns).
    ends: bool,
}

/// The value of constant `p` in a `(get-value ...)` answer, as Ayu writes it.
fn value_of(answer: &str, p: &str, shapes: &HashMap<String, (Shape, usize)>) -> String {
    let key = format!("({p} ");
    let Some(at) = answer.find(&key) else {
        return "?".into();
    };
    let mut tokens = tokenize(&answer[at + key.len()..]).into_iter().peekable();
    let s = expand_lets(sexp(&mut tokens), &HashMap::new());
    show(&s, shapes)
}

/// `s` with each `(let ((name value) ...) body)` replaced by its body, the
/// names bound there replaced by their values (the solver shares parts of
/// a value so).
fn expand_lets(s: Sexp, env: &HashMap<String, Sexp>) -> Sexp {
    match s {
        Sexp::Atom(a) => env.get(&a).cloned().unwrap_or(Sexp::Atom(a)),
        Sexp::List(items) => {
            if let [Sexp::Atom(l), Sexp::List(binds), body] = &items[..]
                && l == "let"
            {
                let mut inner = env.clone();
                for b in binds {
                    if let Sexp::List(pair) = b
                        && let [Sexp::Atom(n), v] = &pair[..]
                    {
                        inner.insert(n.clone(), expand_lets(v.clone(), env));
                    }
                }
                return expand_lets(body.clone(), &inner);
            }
            Sexp::List(items.into_iter().map(|x| expand_lets(x, env)).collect())
        }
    }
}

/// The tokens of a solver's answer: parentheses, string literals (quotes
/// kept; `""` inside is a quote) and atoms.
fn tokenize(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '(' | ')' => out.push(c.to_string()),
            '"' => {
                let mut lit = String::from('"');
                while let Some(c) = chars.next() {
                    if c == '"' {
                        if chars.peek() == Some(&'"') {
                            chars.next();
                            lit.push_str("\"\"");
                            continue;
                        }
                        break;
                    }
                    lit.push(c);
                }
                lit.push('"');
                out.push(lit);
            }
            c if c.is_whitespace() => {}
            c => {
                let mut atom = c.to_string();
                while let Some(&n) = chars.peek() {
                    if n.is_whitespace() || n == '(' || n == ')' {
                        break;
                    }
                    atom.push(n);
                    chars.next();
                }
                out.push(atom);
            }
        }
    }
    out
}

/// An SMT string literal as Ayu writes it: the solver's `\u{..}` escapes
/// are Ayu's too.
fn ayu_string(lit: &str) -> String {
    let body = &lit[1..lit.len() - 1];
    let body = body.replace("\"\"", "\\\"");
    format!("\"{body}\"")
}

#[derive(Clone)]
enum Sexp {
    Atom(String),
    List(Vec<Sexp>),
}

fn sexp(tokens: &mut std::iter::Peekable<std::vec::IntoIter<String>>) -> Sexp {
    match tokens.next() {
        Some(t) if t == "(" => {
            let mut items = Vec::new();
            while tokens.peek().is_some_and(|t| t != ")") {
                items.push(sexp(tokens));
            }
            tokens.next();
            Sexp::List(items)
        }
        Some(t) => Sexp::Atom(t),
        None => Sexp::Atom("?".into()),
    }
}

/// A value from the solver, as Ayu writes it: `Cons(1, Nil)`, `Point { x: 1, y: 2 }`.
fn show(s: &Sexp, shapes: &HashMap<String, (Shape, usize)>) -> String {
    let ctor = |name: &str, args: &[Sexp]| -> Option<String> {
        let (shape, vi) = shapes.get(name)?;
        if shape.name == "Array" {
            return show_array(args, shapes);
        }
        let (vname, fields) = &shape.variants[*vi];
        let vals: Vec<String> = args.iter().map(|a| show(a, shapes)).collect();
        Some(if shape.is_struct {
            let fs: Vec<String> = fields
                .iter()
                .zip(&vals)
                .map(|((f, _), v)| format!("{f}: {v}"))
                .collect();
            format!("{} {{ {} }}", shape.name, fs.join(", "))
        } else if shape.name.starts_with("Tuple") {
            format!("({})", vals.join(", "))
        } else if vals.is_empty() {
            vname.clone()
        } else {
            format!("{vname}({})", vals.join(", "))
        })
    };
    match s {
        Sexp::Atom(a) if a.starts_with('"') && a.len() >= 2 => ayu_string(a),
        Sexp::Atom(a) => {
            if a == "true" || a == "false" || a.chars().all(|c| c.is_ascii_digit()) {
                a.clone()
            } else {
                ctor(a, &[]).unwrap_or_else(|| "_".into())
            }
        }
        Sexp::List(items) => match &items[..] {
            [Sexp::Atom(m), Sexp::Atom(n)] if m == "-" => format!("-{n}"),
            [Sexp::Atom(c), args @ ..] => ctor(c, args).unwrap_or_else(|| "_".into()),
            _ => "_".into(),
        },
    }
}

/// An array from the solver, `(A_0 length elements)`, as `[1, 2]`. The
/// elements are a constant array with `store`s on it; elements the model
/// leaves open show as `_`, and a long array as its length.
fn show_array(args: &[Sexp], shapes: &HashMap<String, (Shape, usize)>) -> Option<String> {
    let [Sexp::Atom(len), elems] = args else {
        return None;
    };
    let len: usize = len.parse().ok()?;
    if len > 16 {
        return Some(format!("an array of {len} elements"));
    }
    let mut items = vec!["_".to_string(); len];
    let mut e = elems;
    while let Sexp::List(xs) = e {
        match &xs[..] {
            [Sexp::Atom(st), base, Sexp::Atom(i), v] if st == "store" => {
                if let Ok(i) = i.parse::<usize>()
                    && i < len
                    && items[i] == "_"
                {
                    items[i] = show(v, shapes);
                }
                e = base;
            }
            // `((as const (Array Int Int)) 0)`
            [Sexp::List(head), v] if matches!(head.first(), Some(Sexp::Atom(a)) if a == "as") => {
                let v = show(v, shapes);
                for it in items.iter_mut().filter(|it| *it == "_") {
                    *it = v.clone();
                }
                break;
            }
            _ => break,
        }
    }
    Some(format!("[{}]", items.join(", ")))
}

/// Which of `facts` bear on `roots`: those that share a declared constant
/// with them, or with a fact that does, and those that name none (what
/// holds of functions and sorts). Leaving the others out only takes
/// assumptions away, so what is proved without them holds with them.
fn relevant(decls: &[String], facts: &[&String], roots: &[&str]) -> Vec<bool> {
    let consts: HashSet<&str> = decls
        .iter()
        .filter_map(|d| d.strip_prefix("(declare-const ")?.split(' ').next())
        .collect();
    let names = |t: &str| -> Vec<String> {
        t.split(|c: char| c == '(' || c == ')' || c.is_whitespace())
            .filter(|w| consts.contains(w))
            .map(str::to_string)
            .collect()
    };
    let of: Vec<Vec<String>> = facts.iter().map(|f| names(f)).collect();
    let mut known: HashSet<String> = roots.iter().flat_map(|r| names(r)).collect();
    let mut keep: Vec<bool> = of.iter().map(|n| n.is_empty()).collect();
    loop {
        let mut grew = false;
        for (k, n) in of.iter().enumerate() {
            if !keep[k] && n.iter().any(|x| known.contains(x)) {
                keep[k] = true;
                for x in n {
                    grew |= known.insert(x.clone());
                }
            }
        }
        if !grew {
            break;
        }
    }
    keep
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
        K::Hole(_) => "holes".into(),
        K::Alloc { .. } | K::Load { .. } => "this kind of value".into(),
        K::StrOp(..) | K::StrLen(_) | K::ToStr(_) => "strings".into(),
        K::ArrayOp(..) => "arrays".into(),
        K::MakeClosure { .. } | K::CallClosure { .. } => "closures".into(),
        K::Call(Callee::Builtin(b), _) => format!("the builtin '{}'", b.name()),
        _ => "tasks or channels".into(),
    }
}

/// Calls `f` on `e` and every expression inside it.
/// [`each`], for [`crate::std_proofs`].
pub fn each_expr(e: &TExpr, f: &mut dyn FnMut(&TExpr)) {
    each(e, f)
}

fn each(e: &TExpr, f: &mut dyn FnMut(&TExpr)) {
    f(e);
    crate::typeck::for_each_child_ref(e, &mut |c| each(c, f));
}

/// Drops the run-time checks that the goals prove (`ayu build --verify`),
/// each by itself, and the `requires` clauses that every call proves.
/// Returns how many checks were dropped, and how many there were.
///
/// A proof leans on the checks before it alone ([`Pending::assumed`]: the
/// function's `requires`, the contracts of the callees that returned, no
/// overflow). One of them that is not proved stays, and a run it fails
/// never comes to the check that was left out; so a goal not proved keeps
/// its own check and no other.
///
/// The overflow checks of `+`, `-` and `*` (and unary `-`) that are proved
/// go too: the operator becomes its `wrapping_` form, which computes the
/// same where nothing overflows. The third number is how many.
pub fn erase_proved(prog: &mut TProgram, goals: &[Goal]) -> (usize, usize, usize) {
    let proved = proved_sites(prog, goals);
    erase_sites(prog, &|site: &u32| proved.contains(site))
}

/// The sites [`erase_proved`] leaves out: those whose goals are all proved
/// (an `invariant`'s on entry and by each pass, a `requires`'s at each
/// call), a `requires` only where every caller is checked.
pub fn proved_sites(prog: &TProgram, goals: &[Goal]) -> std::collections::HashSet<u32> {
    let mut proved: HashMap<u32, bool> = HashMap::new();
    for g in goals {
        if let Some(site) = g.site {
            *proved.entry(site).or_insert(true) &= g.outcome == Outcome::Proved;
        }
    }
    let unchecked_callers = called_unchecked(prog, &|f| f.closure || f.prelude || f.test.is_some());
    for (fi, f) in prog.funcs.iter().enumerate() {
        if f.export || unchecked_callers.contains(&fi) {
            for (site, _) in &f.requires {
                proved.insert(*site, false);
            }
        }
    }
    proved
        .into_iter()
        .filter(|(_, ok)| *ok)
        .map(|(s, _)| s)
        .collect()
}

/// The functions called where no goal proves their `requires`: by a function
/// `unchecked` picks, and by any `spawn`, which the verifier does not follow.
pub(crate) fn called_unchecked(
    prog: &TProgram,
    unchecked: &dyn Fn(&TFunc) -> bool,
) -> std::collections::HashSet<usize> {
    let mut out = std::collections::HashSet::new();
    for f in &prog.funcs {
        let all = unchecked(f);
        each(&f.body, &mut |e| match &e.kind {
            TExprKind::Call(Callee::Func(g), _) if all => {
                out.insert(*g);
            }
            TExprKind::Spawn {
                callee: Callee::Func(g),
                ..
            } => {
                out.insert(*g);
            }
            _ => {}
        });
    }
    out
}

/// Leaves out the checks of the sites `erased` picks: contract clauses,
/// asserts, loop clauses, and the overflow checks of `+`, `-`, `*` and
/// unary `-`. Returns how many contract checks went of how many, and how
/// many overflow checks went.
pub fn erase_sites(prog: &mut TProgram, erased: &dyn Fn(&u32) -> bool) -> (usize, usize, usize) {
    let mut all = BTreeSet::new();
    let mut gone = BTreeSet::new();
    for f in &mut prog.funcs {
        for (site, _) in f.requires.iter().chain(&f.ensures) {
            all.insert(*site);
            if erased(site) {
                gone.insert(*site);
            }
        }
        f.requires.retain(|(site, _)| !erased(site));
        f.ensures.retain(|(site, _)| !erased(site));
        erase_asserts(&mut f.body, &erased, &mut all, &mut gone);
    }
    let overflow_at: HashMap<(u32, usize, usize), u32> = prog
        .sites
        .iter()
        .enumerate()
        .filter(|(_, s)| s.kind == SiteKind::Overflow)
        .map(|(i, s)| ((s.span.file, s.span.line, s.span.col), i as u32 + 1))
        .collect();
    let mut overflow = BTreeSet::new();
    let mut unchecked = |e: &TExpr| {
        overflow_at
            .get(&(e.span.file, e.span.line, e.span.col))
            .filter(|site| erased(site))
            .map(|site| overflow.insert(*site))
            .is_some()
    };
    for f in &mut prog.funcs {
        erase_overflow(&mut f.body, &mut unchecked);
    }
    // The index of an `at` or a `set`, and the range of a `raw_append` or
    // a `raw_word`: code generation goes on without its check.
    let mut bounds = BTreeSet::new();
    for f in &prog.funcs {
        each(&f.body, &mut |e| {
            if let TExprKind::ArrayOp(
                ArrayOp::Get(site)
                | ArrayOp::Set(site)
                | ArrayOp::Append(site)
                | ArrayOp::AppendStr(site)
                | ArrayOp::AppendWord(site)
                | ArrayOp::Word(site),
                _,
                _,
            ) = &e.kind
                && *site != 0
            {
                all.insert(*site);
                if erased(site) {
                    gone.insert(*site);
                    bounds.insert(*site);
                }
            }
        });
    }
    prog.proved_bounds.extend(bounds);
    (gone.len(), all.len(), overflow.len())
}

/// Makes each `+`, `-`, `*` and unary `-` on `Int`s for which `unchecked`
/// says so its `wrapping_` form, which has no overflow check.
fn erase_overflow(e: &mut TExpr, unchecked: &mut dyn FnMut(&TExpr) -> bool) {
    let op = match &e.kind {
        TExprKind::Binary(BinOp::Add, l, _) if l.ty == Types::INT => Some(NumOp::WrappingAdd),
        TExprKind::Binary(BinOp::Sub, l, _) if l.ty == Types::INT => Some(NumOp::WrappingSub),
        TExprKind::Binary(BinOp::Mul, l, _) if l.ty == Types::INT => Some(NumOp::WrappingMul),
        TExprKind::Unary(UnOp::Neg, x) if x.ty == Types::INT => Some(NumOp::WrappingNeg),
        _ => None,
    };
    if let Some(op) = op
        && unchecked(e)
    {
        e.kind = match std::mem::replace(&mut e.kind, TExprKind::Unit) {
            TExprKind::Binary(_, l, r) => TExprKind::Num(op, vec![*l, *r]),
            TExprKind::Unary(_, x) => TExprKind::Num(op, vec![*x]),
            _ => unreachable!("matched above"),
        };
    }
    crate::typeck::for_each_child(e, &mut |c| erase_overflow(c, unchecked));
}

fn erase_asserts(
    e: &mut TExpr,
    erased: &dyn Fn(&u32) -> bool,
    all: &mut BTreeSet<u32>,
    gone: &mut BTreeSet<u32>,
) {
    if let TExprKind::Assert { site, .. } = &e.kind {
        let site = *site;
        all.insert(site);
        if erased(&site) {
            gone.insert(site);
            e.kind = TExprKind::Unit;
            return;
        }
    }
    crate::typeck::for_each_child(e, &mut |c| erase_asserts(c, erased, all, gone));
}

/// What a goal that `func` requires `text` is called: for the function that
/// checks a struct's invariants, the struct's invariant.
fn requires_goal(func: &str, text: &str) -> String {
    let bare = func.rsplit(':').next().unwrap_or(func);
    match bare.strip_prefix(&crate::ast::invariant_fn("")) {
        Some(ty) => format!("'{ty}' invariant {text}"),
        None => format!("'{func}' requires {text}"),
    }
}

/// The solver's answers kept on disk, when `AYU_SMT_CACHE` names a
/// directory: a script asked before is answered from there instead of
/// running the solver again. The solver is pinned (`tools/z3/VERSION`), and
/// one script has one answer, so this changes how long verifying takes, not
/// what it finds. Only `sat` and `unsat` are kept: an answer that ran out of
/// time may not run out the next time. The key is the solver's version and
/// the whole script.
mod solver_cache {
    use std::path::PathBuf;
    use std::sync::OnceLock;

    fn dir() -> Option<PathBuf> {
        std::env::var_os("AYU_SMT_CACHE").map(PathBuf::from)
    }

    fn version(solver: &str) -> String {
        static VERSION: OnceLock<String> = OnceLock::new();
        VERSION
            .get_or_init(|| {
                std::process::Command::new(solver)
                    .arg("--version")
                    .output()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .unwrap_or_default()
            })
            .clone()
    }

    fn path(solver: &str, script: &str) -> Option<PathBuf> {
        let dir = dir()?;
        let version = version(solver);
        if version.is_empty() {
            return None;
        }
        // Two 64-bit FNV-1a hashes, of different starts: 128 bits.
        let fnv = |start: u64| {
            version
                .bytes()
                .chain([0])
                .chain(script.bytes())
                .fold(start, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
        };
        Some(dir.join(format!(
            "{:016x}{:016x}",
            fnv(0xcbf2_9ce4_8422_2325),
            fnv(0x8422_2325_cbf2_9ce4)
        )))
    }

    pub fn get(solver: &str, script: &str) -> Option<String> {
        std::fs::read_to_string(path(solver, script)?).ok()
    }

    pub fn put(solver: &str, script: &str, answer: &str) {
        let first = answer.lines().next().map(str::trim);
        if !matches!(first, Some("sat") | Some("unsat")) {
            return;
        }
        let Some(path) = path(solver, script) else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // Written aside, then moved, so that a reader never sees half.
        let part = path.with_extension(format!("part{}", std::process::id()));
        if std::fs::write(&part, answer).is_ok() {
            let _ = std::fs::rename(&part, &path);
        }
    }
}
