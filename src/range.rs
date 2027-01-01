//! Which `Int` operations cannot overflow, divide by zero or shift out of
//! range: a range analysis that lets codegen leave their checks out (SPEC §4).
//!
//! Each `Int` local holds a value in an interval `[lo, hi]`, followed through
//! the body in the order it runs. Literals are exact; `len()` is never
//! negative and fits in 32 bits; `x % c` is smaller than `|c|`; the bit
//! methods are bounded (`x.bit_and(255)` is in `[0, 255]`), and a shift whose
//! amount is in 0 to 63 needs no check; and a condition narrows the locals it
//! compares in each branch: in the `else` of
//! `if n < 2 { ... }`, `n` is at least 2, so `n - 1` cannot overflow. A
//! `match` arm on an `Int` pattern, a `match` guard, an `assert` and a
//! `requires` narrow the same way, and a branch that returns, breaks or fails
//! leaves nothing to join. A loop is run until its locals' intervals stop
//! growing, a bound that grows going straight to `MIN` or `MAX` (so `i` of
//! `for i in 0..n` is in `[0, MAX - 1]` inside, and `i + 1` cannot overflow).
//! One bound comes from an assumption instead: a run takes fewer than 2^62
//! steps, so a local a loop only adds 1 to (a counter) grows by less than
//! that while the loop runs, and one that comes in below 2^62 never reaches
//! `MAX` (see [`counters`]).
//!
//! An array (or `Bytes`) has the interval of its length, which reads of its
//! elements check against: a variable given `Array.filled(64, 0)` is 64
//! long, and still is after `w = w.set(t, x)`, so `w.at(t - 15)` with `t` in
//! 16 to 63 needs no bounds check. A literal is as long as it is written,
//! `push` and `pop` add and take one, and a parameter is as long as every
//! call's argument is (see [`given`]).
//!
//! A small function that codegen writes in place of a call is followed once
//! more with the arguments of that call alone (see [`Ranges::expanded`]):
//! what is proved then holds in that copy of its body only.
//!
//! What a function returns has an interval too, found from its body and
//! used where it is called. An object (`Ok(n)`, `Some(n)`, a struct, a
//! tuple) has the interval that holds its `Int` fields, which a constructor
//! pattern's `Int` bindings get: so `digit(d)?` is in 0 to 9 when `digit`
//! returns `Ok` of nothing else.
//!
//! The analysis must be sound, as a check it drops wrongly would wrap around
//! in silence: what it does not model (a channel's `select`, a `school`, a
//! write it cannot order) forgets what it knew of every local written there,
//! and locals the compiler writes behind the program's back (a pattern's
//! fields, a received value) are never known. An operation proved is
//! remembered by its address in the typed program, so each instance of a
//! generic function is proved on its own.
//!
//! The analysis changes no semantics: `ayu check --verify` and `ayu diff`
//! never see it. `AYU_NO_RANGE=1` turns it off, for the test that compares
//! programs built with and without it (`tests/ranges.rs`).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::ast::{BinOp, UnOp};
use crate::typeck::{ArrayOp, NumOp, TExpr, TExprKind, TFunc, TPat, for_each_child_ref};
use crate::types::Types;

/// What the analysis proved of the program's `Int` operations.
#[derive(Default)]
pub struct Ranges {
    /// What holds wherever the code runs.
    all: std::sync::Arc<Everywhere>,
    /// What holds besides in the body of one function expanded where it is
    /// called, from the arguments it is given there (see
    /// [`Ranges::expanded`]).
    here: Known,
}

/// What is proved of the whole program, and what following one more body
/// needs.
#[derive(Default)]
struct Everywhere {
    known: Known,
    returns: Vec<Iv>,
    fills: Vec<Option<usize>>,
}

/// Findings, by the address of the expression each is about.
#[derive(Default)]
struct Known {
    proved: HashMap<usize, Proof>,
    /// The arguments of calls (see [`Analysis::passed`]).
    passed: HashMap<usize, Vec<Iv>>,
    /// Which arms of an `if` are reached: the first, the second.
    arms: HashMap<usize, (bool, bool)>,
    /// The intervals of the operands of each operation followed, for
    /// saying why a check is left in (see [`Ranges::operands`]).
    seen: HashMap<usize, Vec<Iv>>,
}

/// What cannot happen at one operation.
#[derive(Clone, Copy)]
struct Proof {
    overflow: bool,
    zero: bool,
    /// Of a `/` or `%`: neither operand can be negative, nor the divisor 0.
    unsigned: bool,
}

fn addr(e: &TExpr) -> usize {
    e as *const TExpr as usize
}

impl Ranges {
    /// Proves what it can of the functions' bodies and contracts.
    /// `checked` says whether an `Int` `+`, `-`, `*` or unary `-` has an
    /// overflow check: one that has none wraps around.
    pub fn analyze(
        types: &Types,
        funcs: &[TFunc],
        live: &[bool],
        checked: &dyn Fn(&TExpr) -> bool,
    ) -> Ranges {
        // What each function returns (see `Analysis::returns`): anything, to
        // start with, and then what following it finds, which the functions
        // followed after it use. One that calls a function whose interval
        // was found after itself is followed again, a few times at most:
        // each was found from intervals that were true, so every one is.
        let mut returns = vec![TOP; funcs.len()];
        let fills: Vec<Option<usize>> = funcs.iter().map(fill_param).collect();
        let mut found: Vec<Option<Found>> = funcs.iter().map(|_| None).collect();
        // Last first: a program's functions come before the prelude's and
        // the instances of generic ones, which they call.
        let mut again: Vec<usize> = (0..funcs.len()).rev().filter(|i| live[*i]).collect();
        for _ in 0..=RETURN_ROUNDS {
            let mut changed = HashSet::new();
            for &i in &again {
                let f = &funcs[i];
                let out = Analysis::run(types, f, checked, &returns, &fills);
                let known = f.import.is_none()
                    && (f.ret == Types::INT || carrier(types, f.ret) || sized(types, f.ret));
                if known && out.returned != returns[i] {
                    returns[i] = out.returned;
                    changed.insert(i);
                }
                found[i] = Some(out);
            }
            again = (0..funcs.len())
                .rev()
                .filter(|i| {
                    found[*i]
                        .as_ref()
                        .is_some_and(|f| f.calls.iter().any(|g| changed.contains(g)))
                })
                .collect();
            if again.is_empty() {
                break;
            }
        }
        // What was proved knowing the arguments each function is given is
        // true as well: an operation is safe when either pass shows it.
        // (Where the rounds ended first, what was found of the functions in
        // `again` is of what others returned earlier.)
        let mut settled = vec![true; funcs.len()];
        for i in again {
            settled[i] = false;
        }
        let (more, passed, arms, more_seen) = given(
            types, funcs, live, checked, &returns, &fills, &mut found, &settled,
        );
        let mut proved = HashMap::new();
        let mut seen = HashMap::new();
        for f in found.into_iter().flatten() {
            proved.extend(f.proved);
            seen.extend(f.seen);
        }
        for (at, p) in more {
            let q = proved.entry(at).or_insert(p);
            q.overflow |= p.overflow;
            q.zero |= p.zero;
            q.unsigned |= p.unsigned;
        }
        // Both passes' intervals hold, so where an operand is does too.
        for (at, ivs) in more_seen {
            narrow_seen(&mut seen, at, ivs);
        }
        Ranges {
            all: std::sync::Arc::new(Everywhere {
                known: Known {
                    proved,
                    passed,
                    arms,
                    seen,
                },
                returns,
                fills,
            }),
            here: Known::default(),
        }
    }

    /// What holds in the body of `f` where the call `e` is replaced by it:
    /// all that holds anywhere, and what follows from the arguments of this
    /// call, which may say more than those of every call together.
    /// (`digit(i % 10)` has no digit to refuse, whatever others give it.)
    pub fn expanded(
        &self,
        types: &Types,
        f: &TFunc,
        e: &TExpr,
        checked: &dyn Fn(&TExpr) -> bool,
    ) -> Ranges {
        let passed = self
            .here
            .passed
            .get(&addr(e))
            .filter(|args| args.len() == f.params.len())
            .or_else(|| self.all.known.passed.get(&addr(e)))
            .filter(|args| args.len() == f.params.len());
        let here = match passed {
            Some(args) => {
                let args: Vec<Iv> = args
                    .iter()
                    .map(|iv| if iv.lo <= iv.hi { *iv } else { TOP })
                    .collect();
                let all = &*self.all;
                let found =
                    Analysis::run_given(types, f, checked, &all.returns, &all.fills, Some(&args));
                Known {
                    proved: found.proved,
                    passed: found.passed,
                    arms: found.arms,
                    seen: found.seen,
                }
            }
            None => Known::default(),
        };
        Ranges {
            all: self.all.clone(),
            here,
        }
    }

    fn proof(&self, e: &TExpr, holds: impl Fn(&Proof) -> bool) -> bool {
        [&self.here, &self.all.known]
            .iter()
            .any(|k| k.proved.get(&addr(e)).is_some_and(&holds))
    }

    /// Whether the condition of `e`, an `if`, is always true or always
    /// false. Only of a condition that does nothing but compare `Int`
    /// variables and literals, which can be left out.
    pub fn decided(&self, e: &TExpr) -> Option<bool> {
        let TExprKind::If(cond, ..) = &e.kind else {
            return None;
        };
        if !compares(cond) {
            return None;
        }
        [&self.here, &self.all.known]
            .iter()
            .find_map(|k| match k.arms.get(&addr(e)) {
                Some((true, false)) => Some(true),
                Some((false, true)) => Some(false),
                _ => None,
            })
    }

    /// Whether `e`, an `Int` `+`, `-`, `*`, unary `-`, `/` or `%`, cannot
    /// overflow (`MIN / -1` and `MIN % -1` for the last two).
    pub fn no_overflow(&self, e: &TExpr) -> bool {
        self.proof(e, |p| p.overflow)
    }

    /// Whether the amount of `e`, a shift, is in 0 to 63.
    pub fn shift_in_range(&self, e: &TExpr) -> bool {
        self.proof(e, |p| p.overflow)
    }

    /// Whether the index of `e`, an element's read or `set`, is within
    /// the array.
    pub fn in_bounds(&self, e: &TExpr) -> bool {
        self.proof(e, |p| p.overflow)
    }

    /// Whether the divisor of `e`, an `Int` `/` or `%`, cannot be 0.
    pub fn nonzero_divisor(&self, e: &TExpr) -> bool {
        self.proof(e, |p| p.zero)
    }

    /// Whether `e`, an `Int` `/` or `%`, has a dividend that cannot be
    /// negative and a divisor that is at least 1: the unsigned instruction
    /// gives what the signed one does, and is the cheaper one by a
    /// constant (no correction for a negative dividend).
    pub fn unsigned_division(&self, e: &TExpr) -> bool {
        self.proof(e, |p| p.unsigned)
    }

    /// What the analysis found its operands may be, where `e` runs: of an
    /// `Int` `+`, `-`, `*`, `/` or `%` its two operands, of a unary `-` its
    /// one, of a shift the shifted value and the amount, and of an
    /// element's read or `set` the array's length and the index, each as
    /// `(lo, hi)`. `None` for an operation it did not follow (in code it
    /// found is not reached, or in a function too big for it).
    pub fn operands(&self, e: &TExpr) -> Option<Vec<(i64, i64)>> {
        let mut seen: HashMap<usize, Vec<Iv>> = HashMap::new();
        for k in [&self.all.known, &self.here] {
            if let Some(ivs) = k.seen.get(&addr(e)) {
                narrow_seen(&mut seen, addr(e), ivs.clone());
            }
        }
        let ivs = seen.remove(&addr(e))?;
        Some(ivs.iter().map(|iv| (iv.lo, iv.hi)).collect())
    }
}

/// Notes that the operands of the operation at `at` are in `ivs` as well as
/// in what `seen` has for it: in both, as both are true.
fn narrow_seen(seen: &mut HashMap<usize, Vec<Iv>>, at: usize, ivs: Vec<Iv>) {
    match seen.get_mut(&at) {
        Some(old) if old.len() == ivs.len() => {
            for (o, n) in old.iter_mut().zip(&ivs) {
                // Two passes may disagree only on code one of them did not
                // reach; then the other's is the one to say.
                if let Some(m) = o.meet(*n) {
                    *o = m;
                }
            }
        }
        _ => {
            seen.insert(at, ivs);
        }
    }
}

// ------------------------------------------------------------ arguments

/// How many times the arguments a function is given may grow before they
/// are taken to be anything.
const GIVEN_ROUNDS: usize = 64;

/// What is proved of each function knowing the `Int` arguments it is given:
/// `make(depth - 1)` cannot overflow when every call of `make` gives it 0 to
/// 20 and it stops at 0.
///
/// A function that anything but a call in the program can start is given
/// anything: one that is exported (`pub`, a test, a test's case, the
/// readiness check), one that is spawned, and a closure. For the others, the
/// interval of each parameter starts empty (the function is not called) and
/// grows to hold the arguments of each call found in a function that is
/// itself called, until nothing grows: then every call, in a function whose
/// parameters are in their intervals, gives arguments that are in theirs, and
/// the functions that start from outside are given anything, so no call that
/// runs gives an argument outside. What functions return is `returns`, found
/// with any arguments, so it holds whatever these are.
///
/// A call in code that is not reached, with the arguments its function is
/// given so far, gives nothing: if they grow and it is reached, the function
/// is followed again. (Were it to give anything, a function followed first
/// with few arguments would leave those it calls with more than one followed
/// once with all of them: what is proved would depend on the order.) A call
/// the analysis has nothing about (in a function too big for it) gives
/// anything.
///
/// `first` is what was found of each function given anything, with these
/// `returns` where it is `settled`: such a function whose arguments may be
/// anything is not followed again, and what `first` has of it is left out of
/// `proved` and `seen` here.
#[allow(clippy::too_many_arguments)]
fn given(
    types: &Types,
    funcs: &[TFunc],
    live: &[bool],
    checked: &dyn Fn(&TExpr) -> bool,
    returns: &[Iv],
    fills: &[Option<usize>],
    first: &mut [Option<Found>],
    settled: &[bool],
) -> Given {
    fn walk(e: &TExpr, calls: &mut Vec<(usize, usize)>, wild: &mut Vec<usize>) {
        match &e.kind {
            TExprKind::Call(crate::typeck::Callee::Func(g), _) => calls.push((addr(e), *g)),
            TExprKind::Spawn {
                callee: crate::typeck::Callee::Func(g),
                ..
            } => wild.push(*g),
            TExprKind::MakeClosure { func, .. } => wild.push(*func),
            _ => {}
        }
        for_each_child_ref(e, &mut |c| walk(c, calls, wild));
    }
    let anything = |f: &TFunc| vec![TOP; f.params.len()];
    // Each function's calls, and the functions started some other way.
    let mut calls: Vec<Vec<(usize, usize)>> = Vec::new();
    let mut args: Vec<Option<Vec<Iv>>> = vec![None; funcs.len()];
    let mut work = Vec::new();
    for (i, f) in funcs.iter().enumerate() {
        let (mut found, mut wild) = (Vec::new(), Vec::new());
        if live[i] {
            walk(&f.body, &mut found, &mut wild);
            for (_, c) in f.requires.iter().chain(&f.ensures) {
                walk(c, &mut found, &mut wild);
            }
        }
        calls.push(found);
        if f.export || f.ready || f.test.is_some() || f.case_of.is_some() || f.closure {
            wild.push(i);
        }
        for g in wild {
            if args[g].is_none() {
                args[g] = Some(anything(&funcs[g]));
                work.push(g);
            }
        }
    }
    let mut grown = vec![0usize; funcs.len()];
    // The functions that are called, and what was found last of each that
    // was followed here.
    let mut called = vec![false; funcs.len()];
    let mut found: Vec<Option<Found>> = funcs.iter().map(|_| None).collect();
    while let Some(i) = work.pop() {
        let f = &funcs[i];
        if !live[i] || f.import.is_some() {
            continue;
        }
        let any = args[i]
            .iter()
            .flatten()
            .zip(&f.params)
            .all(|(iv, t)| *iv == TOP || !(*t == Types::INT || sized(types, *t)));
        let known = first[i].as_ref().filter(|_| any && settled[i]);
        let again = known
            .is_none()
            .then(|| Analysis::run_given(types, f, checked, returns, fills, args[i].as_deref()));
        let out = again.as_ref().or(known).expect("followed now or before");
        for (at, g) in &calls[i] {
            let callee = &funcs[*g];
            let passed = out.passed.get(at);
            if passed.is_some_and(|ivs| ivs.is_empty()) && !callee.params.is_empty() {
                continue;
            }
            let old = args[*g].clone();
            let mut new = old
                .clone()
                .unwrap_or_else(|| vec![NONE; callee.params.len()]);
            for (k, slot) in new.iter_mut().enumerate() {
                let iv = match passed {
                    Some(ivs)
                        if (callee.params[k] == Types::INT || sized(types, callee.params[k]))
                            && ivs[k].lo <= ivs[k].hi =>
                    {
                        ivs[k]
                    }
                    _ => TOP,
                };
                *slot = if slot.lo > slot.hi { iv } else { slot.hull(iv) };
            }
            if old.as_ref() != Some(&new) {
                grown[*g] += 1;
                if grown[*g] > GIVEN_ROUNDS {
                    new = anything(callee);
                }
                if old.as_ref() != Some(&new) {
                    args[*g] = Some(new);
                    work.push(*g);
                }
            }
        }
        called[i] = true;
        found[i] = again;
    }
    let (mut proved, mut passed, mut arms, mut seen) = Given::default();
    for (i, f) in found.into_iter().enumerate() {
        if let Some(f) = f {
            proved.extend(f.proved);
            passed.extend(f.passed);
            arms.extend(f.arms);
            seen.extend(f.seen);
        } else if let Some(f) = first[i].as_mut().filter(|_| called[i]) {
            passed.extend(std::mem::take(&mut f.passed));
            arms.extend(std::mem::take(&mut f.arms));
        }
    }
    (proved, passed, arms, seen)
}

/// The findings of [`given`], as [`Known`] has them.
type Given = (
    HashMap<usize, Proof>,
    HashMap<usize, Vec<Iv>>,
    HashMap<usize, (bool, bool)>,
    HashMap<usize, Vec<Iv>>,
);

/// Whether `c` only compares `Int` variables and literals.
fn compares(c: &TExpr) -> bool {
    let plain =
        |x: &TExpr| x.ty == Types::INT && matches!(x.kind, TExprKind::Int(_) | TExprKind::Local(_));
    match &c.kind {
        TExprKind::Unary(UnOp::Not, x) => compares(x),
        TExprKind::Binary(BinOp::And | BinOp::Or, l, r) => compares(l) && compares(r),
        TExprKind::Binary(
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::Eq | BinOp::Ne,
            l,
            r,
        ) => plain(l) && plain(r),
        _ => false,
    }
}

// ------------------------------------------------------------ intervals

/// The values an `Int` may have: `lo..=hi`, never empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Iv {
    lo: i64,
    hi: i64,
}

const TOP: Iv = Iv {
    lo: i64::MIN,
    hi: i64::MAX,
};

impl Iv {
    fn exact(n: i64) -> Iv {
        Iv { lo: n, hi: n }
    }

    /// The part of a mathematical interval that an `Int` can hold: `None`
    /// when no part can (an operation that always fails).
    fn clamp(lo: i128, hi: i128) -> Option<Iv> {
        let lo = lo.max(i64::MIN as i128);
        let hi = hi.min(i64::MAX as i128);
        (lo <= hi).then_some(Iv {
            lo: lo as i64,
            hi: hi as i64,
        })
    }

    fn fits(lo: i128, hi: i128) -> bool {
        lo >= i64::MIN as i128 && hi <= i64::MAX as i128
    }

    fn meet(self, other: Iv) -> Option<Iv> {
        let lo = self.lo.max(other.lo);
        let hi = self.hi.min(other.hi);
        (lo <= hi).then_some(Iv { lo, hi })
    }

    fn hull(self, other: Iv) -> Iv {
        Iv {
            lo: self.lo.min(other.lo),
            hi: self.hi.max(other.hi),
        }
    }

    fn contains(self, n: i64) -> bool {
        self.lo <= n && n <= self.hi
    }

    /// The smallest and the largest of `f` at the corners of two intervals.
    fn corners(a: Iv, b: Iv, f: impl Fn(i128, i128) -> i128) -> (i128, i128) {
        let xs = [
            f(a.lo as i128, b.lo as i128),
            f(a.lo as i128, b.hi as i128),
            f(a.hi as i128, b.lo as i128),
            f(a.hi as i128, b.hi as i128),
        ];
        (*xs.iter().min().unwrap(), *xs.iter().max().unwrap())
    }

    /// The parts of a divisor that are not 0: the negative and the positive.
    fn nonzero_parts(self) -> Vec<Iv> {
        let mut parts = Vec::new();
        if self.lo <= -1 {
            parts.push(Iv {
                lo: self.lo,
                hi: self.hi.min(-1),
            });
        }
        if self.hi >= 1 {
            parts.push(Iv {
                lo: self.lo.max(1),
                hi: self.hi,
            });
        }
        parts
    }
}

/// What the analysis knows at a point of a body: an interval for some `Int`
/// locals (the others may hold anything), or that the point is not reached.
#[derive(Clone, Debug, PartialEq)]
struct State {
    live: bool,
    vars: Vars,
}

/// How many locals a leaf of [`Vars`] holds, and links a branch, as a power
/// of 2.
const FAN_BITS: u32 = 3;
const FAN: usize = 1 << FAN_BITS;

/// The interval of each local, [`TOP`] where nothing is known: a tree by the
/// local's number whose copies share what neither changed since. A branch of
/// the program starts from a copy and changes a few locals, so joining two
/// costs what they changed, not what is known (a function of a page has
/// thousands of locals and as many branches).
#[derive(Clone, Debug, Default)]
struct Vars {
    /// How many levels of branches are above the leaves.
    height: u32,
    root: Link,
}

/// `None` knows nothing of the locals under it.
type Link = Option<Rc<VarNode>>;

#[derive(Clone, Debug)]
enum VarNode {
    Leaf([Iv; FAN]),
    Branch([Link; FAN]),
}

impl Vars {
    /// Whether a tree of this height has a place for `l`.
    fn holds(&self, l: u32) -> bool {
        l.checked_shr((self.height + 1) * FAN_BITS).unwrap_or(0) == 0
    }

    fn slot(l: u32, height: u32) -> usize {
        (l >> (height * FAN_BITS)) as usize % FAN
    }

    fn get(&self, l: u32) -> Iv {
        if !self.holds(l) {
            return TOP;
        }
        let (mut link, mut height) = (&self.root, self.height);
        loop {
            match link.as_deref() {
                None => return TOP,
                Some(VarNode::Leaf(ivs)) => return ivs[Vars::slot(l, 0)],
                Some(VarNode::Branch(links)) => {
                    link = &links[Vars::slot(l, height)];
                    height -= 1;
                }
            }
        }
    }

    fn set(&mut self, l: u32, iv: Iv) {
        // What is as it was stays shared.
        if self.get(l) == iv {
            return;
        }
        while !self.holds(l) {
            self.raise();
        }
        let (mut link, mut height) = (&mut self.root, self.height);
        loop {
            let node = link.get_or_insert_with(|| {
                Rc::new(if height == 0 {
                    VarNode::Leaf([TOP; FAN])
                } else {
                    VarNode::Branch(Default::default())
                })
            });
            match Rc::make_mut(node) {
                VarNode::Leaf(ivs) => {
                    ivs[Vars::slot(l, 0)] = iv;
                    return;
                }
                VarNode::Branch(links) => {
                    link = &mut links[Vars::slot(l, height)];
                    height -= 1;
                }
            }
        }
    }

    /// The same, one level higher.
    fn raise(&mut self) {
        if let Some(root) = self.root.take() {
            let mut links: [Link; FAN] = Default::default();
            links[0] = Some(root);
            self.root = Some(Rc::new(VarNode::Branch(links)));
        }
        self.height += 1;
    }

    /// The two at one height.
    fn level(&self, other: &Vars) -> (Vars, Vars) {
        let (mut a, mut b) = (self.clone(), other.clone());
        while a.height < b.height {
            a.raise();
        }
        while b.height < a.height {
            b.raise();
        }
        (a, b)
    }

    /// `each` of both intervals of every local. `each` gives `x` for `x`
    /// twice and [`TOP`] for any and [`TOP`]; `alone` is what it makes of
    /// the second where the first knows nothing.
    fn zip(&self, other: &Vars, each: fn(Iv, Iv) -> Iv, alone: fn(&Link) -> Link) -> Vars {
        let (a, b) = self.level(other);
        Vars {
            height: a.height,
            root: zip_links(&a.root, &b.root, each, alone),
        }
    }
}

impl PartialEq for Vars {
    fn eq(&self, other: &Vars) -> bool {
        let (a, b) = self.level(other);
        same_links(&a.root, &b.root)
    }
}

fn zip_links(a: &Link, b: &Link, each: fn(Iv, Iv) -> Iv, alone: fn(&Link) -> Link) -> Link {
    let (Some(x), Some(y)) = (a, b) else {
        return if b.is_none() { None } else { alone(b) };
    };
    if Rc::ptr_eq(x, y) {
        return b.clone();
    }
    match (&**x, &**y) {
        (VarNode::Leaf(xs), VarNode::Leaf(ys)) => {
            let out: [Iv; FAN] = std::array::from_fn(|i| each(xs[i], ys[i]));
            // One that is as it was is shared, for the next join to pass over.
            if out == *ys {
                b.clone()
            } else if out == *xs {
                a.clone()
            } else {
                Some(Rc::new(VarNode::Leaf(out)))
            }
        }
        (VarNode::Branch(xs), VarNode::Branch(ys)) => {
            let out: [Link; FAN] = std::array::from_fn(|i| zip_links(&xs[i], &ys[i], each, alone));
            let as_in = |links: &[Link; FAN]| out.iter().zip(links).all(|(o, l)| is_same(o, l));
            if as_in(ys) {
                b.clone()
            } else if as_in(xs) {
                a.clone()
            } else {
                Some(Rc::new(VarNode::Branch(out)))
            }
        }
        _ => unreachable!("the two trees have one height"),
    }
}

/// Whether two links are to one node, or both to none.
fn is_same(a: &Link, b: &Link) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

fn same_links(a: &Link, b: &Link) -> bool {
    if is_same(a, b) {
        return true;
    }
    match (a.as_deref(), b.as_deref()) {
        (Some(VarNode::Leaf(xs)), Some(VarNode::Leaf(ys))) => xs == ys,
        (Some(VarNode::Branch(xs)), Some(VarNode::Branch(ys))) => {
            xs.iter().zip(ys).all(|(x, y)| same_links(x, y))
        }
        (Some(VarNode::Leaf(xs)), None) | (None, Some(VarNode::Leaf(xs))) => {
            xs.iter().all(|x| *x == TOP)
        }
        (Some(VarNode::Branch(xs)), None) | (None, Some(VarNode::Branch(xs))) => {
            xs.iter().all(|x| same_links(x, &None))
        }
        _ => unreachable!("the two trees have one height"),
    }
}

impl State {
    fn top() -> State {
        State {
            live: true,
            vars: Vars::default(),
        }
    }

    fn dead() -> State {
        State {
            live: false,
            vars: Vars::default(),
        }
    }

    fn get(&self, l: u32) -> Iv {
        self.vars.get(l)
    }

    fn set(&mut self, l: u32, iv: Iv) {
        self.vars.set(l, iv);
    }

    /// Narrows `l` to `iv`; no value left means the point is not reached.
    fn narrow(&mut self, l: u32, iv: Iv) {
        match self.get(l).meet(iv) {
            Some(m) => self.set(l, m),
            None => *self = State::dead(),
        }
    }

    /// What holds after either.
    fn join(&self, other: &State) -> State {
        if !self.live {
            return other.clone();
        }
        if !other.live {
            return self.clone();
        }
        State {
            live: true,
            vars: self.vars.zip(&other.vars, Iv::hull, |_| None),
        }
    }

    /// `next` (which contains `self`), with each bound that moved since
    /// `self` taken all the way, so that a loop's intervals stop growing.
    fn widen(&self, next: &State) -> State {
        if !self.live {
            return next.clone();
        }
        let taken = |o: Iv, n: Iv| Iv {
            lo: if n.lo < o.lo { i64::MIN } else { n.lo },
            hi: if n.hi > o.hi { i64::MAX } else { n.hi },
        };
        State {
            live: next.live,
            vars: self.vars.zip(&next.vars, taken, Link::clone),
        }
    }

    /// Forgets the locals in `ls`.
    fn forget(&self, ls: &HashSet<u32>) -> State {
        let mut out = self.clone();
        for l in ls {
            out.set(*l, TOP);
        }
        out
    }
}

// ------------------------------------------------------------- analysis

struct Analysis<'p> {
    types: &'p Types,
    /// What each function of the program returns: for an `Int`, its
    /// interval; for an object (`Ok(n)`, a struct), one that holds every
    /// `Int` field it may have, [`NONE`] when it has none (`Err("...")`).
    /// The interval of an expression that is an object means the same.
    returns: &'p [Iv],
    /// Of each function that returns `Array.filled(n, x)` of a parameter
    /// `n` (see [`fill_param`]), that parameter.
    fills: &'p [Option<usize>],
    /// What this function returns, so far.
    returned: Iv,
    calls: HashSet<usize>,
    /// The arguments each call of a function gives, by the call's address:
    /// of the calls followed to the end where what is found counts.
    passed: HashMap<usize, Vec<Iv>>,
    /// See [`Known::arms`].
    arms: HashMap<usize, (bool, bool)>,
    /// Locals the compiler writes without a `SetLocal`: never known.
    untracked: HashSet<u32>,
    /// Whether an operation has an overflow check (see [`Ranges::analyze`]).
    checked: &'p dyn Fn(&TExpr) -> bool,
    /// Whether this pass's findings count: not while a loop's intervals
    /// are still growing.
    record: bool,
    proved: HashMap<usize, Proof>,
    /// See [`Known::seen`].
    seen: HashMap<usize, Vec<Iv>>,
    /// Each enclosing loop's states at its `break`s and `continue`s.
    loops: Vec<(State, State)>,
    /// The locals each expression writes, as they are asked for.
    writes: HashMap<usize, Rc<HashSet<u32>>>,
    /// Expressions followed so far, loops' rounds included.
    steps: usize,
}

/// How many times a function is followed again because one it calls was
/// found to return less than was known.
const RETURN_ROUNDS: usize = 3;

/// What following a function found.
struct Found {
    proved: HashMap<usize, Proof>,
    /// See [`Known::seen`].
    seen: HashMap<usize, Vec<Iv>>,
    returned: Iv,
    /// The functions it calls whose interval it read.
    calls: HashSet<usize>,
    /// See [`Analysis::passed`].
    passed: HashMap<usize, Vec<Iv>>,
    /// See [`Known::arms`].
    arms: HashMap<usize, (bool, bool)>,
}

/// The interval of a value with no `Int` in it: the hull of it and another
/// is the other.
const NONE: Iv = Iv {
    lo: i64::MAX,
    hi: i64::MIN,
};

/// Whether a value of type `ty` is an object with fields, whose `Int`
/// fields the analysis follows (`Ok(n)`, `Some(n)`, a struct, a tuple).
fn carrier(types: &Types, ty: crate::types::Ty) -> bool {
    matches!(types.kind(ty), crate::types::TyKind::Adt(..)) && !sized(types, ty)
}

/// Whether a value of type `ty` is an array or `Bytes`, whose interval is
/// that of its length.
fn sized(types: &Types, ty: crate::types::Ty) -> bool {
    matches!(types.kind(ty), crate::types::TyKind::Adt(a, _)
        if *a == crate::typeck::ARRAY || *a == crate::typeck::BYTES)
}

/// The parameter `n` of a function whose body ends in `raw_fill(n, x)` of
/// a parameter it does not assign (the prelude's `filled_array` and
/// `filled_bytes`): what it returns is `max(n, 0)` long, which its interval,
/// one for every call, cannot say.
fn fill_param(f: &TFunc) -> Option<usize> {
    let mut tail = &f.body;
    while let TExprKind::Block(_, Some(t)) = &tail.kind {
        tail = t;
    }
    let TExprKind::ArrayOp(ArrayOp::Fill, xs, _) = &tail.kind else {
        return None;
    };
    let TExprKind::Local(n) = xs[1].kind else {
        return None;
    };
    ((n as usize) < f.params.len() && !writes(&f.body).contains(&n)).then_some(n as usize)
}

/// The length of an array of length `n` after `push` (`by` 1) or `pop`
/// (`by` -1, and nothing taken from an empty one).
fn grown(n: Iv, by: i128) -> Iv {
    if n.lo < 0 {
        return TOP;
    }
    Iv::clamp((n.lo as i128 + by).max(0), (n.hi as i128 + by).max(0)).unwrap_or(TOP)
}

/// How many rounds a loop gets to settle before what it writes is forgotten.
const ROUNDS: usize = 64;

/// How many rounds of a loop are joined as they are before the bounds that
/// still move are taken all the way ([`State::widen`]).
const PLAIN_ROUNDS: usize = 2;

/// How many expressions the analysis follows in one function (each round of
/// a loop again) before it gives up on the function.
const STEPS: usize = 1 << 21;

impl<'p> Analysis<'p> {
    /// Follows `f`: what is proved of its operations, and what it returns.
    fn run(
        types: &'p Types,
        f: &TFunc,
        checked: &'p dyn Fn(&TExpr) -> bool,
        returns: &'p [Iv],
        fills: &'p [Option<usize>],
    ) -> Found {
        Analysis::run_given(types, f, checked, returns, fills, None)
    }

    /// Follows `f` given arguments in `given` (anything, with `None`).
    fn run_given(
        types: &'p Types,
        f: &TFunc,
        checked: &'p dyn Fn(&TExpr) -> bool,
        returns: &'p [Iv],
        fills: &'p [Option<usize>],
        given: Option<&[Iv]>,
    ) -> Found {
        let mut a = Analysis {
            types,
            returns,
            fills,
            returned: NONE,
            calls: HashSet::new(),
            passed: HashMap::new(),
            arms: HashMap::new(),
            untracked: untracked(f),
            checked,
            record: true,
            proved: HashMap::new(),
            seen: HashMap::new(),
            loops: Vec::new(),
            writes: HashMap::new(),
            steps: 0,
        };
        // `requires` is checked before the body runs.
        let mut st = State::top();
        for (l, iv) in given.into_iter().flatten().enumerate() {
            if (f.params[l] == Types::INT || sized(types, f.params[l])) && a.tracked(l as u32) {
                st.set(l as u32, *iv);
            }
        }
        for (_, c) in &f.requires {
            a.expr(c, &mut st);
            st = a.refine(c, true, &st);
        }
        let value = a.expr(&f.body, &mut st);
        if st.live {
            a.returned = a.returned.hull(value);
        }
        for (_, c) in &f.ensures {
            a.expr(c, &mut State::top());
        }
        // A function too big to follow in time proves nothing.
        if a.steps > STEPS {
            return Found {
                proved: HashMap::new(),
                seen: HashMap::new(),
                returned: TOP,
                calls: a.calls,
                passed: HashMap::new(),
                arms: HashMap::new(),
            };
        }
        // One that never returns has no value to speak of.
        let returned =
            if a.returned.lo > a.returned.hi && (f.ret == Types::INT || sized(types, f.ret)) {
                TOP
            } else {
                a.returned
            };
        Found {
            proved: a.proved,
            seen: a.seen,
            returned,
            calls: a.calls,
            passed: a.passed,
            arms: a.arms,
        }
    }

    /// The interval a local of type `ty` may be given, and read with.
    fn follows(&self, l: u32, ty: crate::types::Ty) -> bool {
        self.tracked(l) && (ty == Types::INT || carrier(self.types, ty) || sized(self.types, ty))
    }

    fn found(&mut self, e: &TExpr, overflow: bool, zero: bool) {
        self.found_unsigned(e, overflow, zero, false);
    }

    fn found_unsigned(&mut self, e: &TExpr, overflow: bool, zero: bool, unsigned: bool) {
        if !self.record {
            return;
        }
        let p = self.proved.entry(addr(e)).or_insert(Proof {
            overflow: true,
            zero: true,
            unsigned: true,
        });
        p.overflow &= overflow;
        p.zero &= zero;
        p.unsigned &= unsigned;
    }

    /// Notes that the operands of `e` are in `ivs` in this pass: with what
    /// other passes found, in the hull of them all.
    fn saw(&mut self, e: &TExpr, ivs: &[Iv]) {
        if !self.record || ivs.iter().any(|iv| iv.lo > iv.hi) {
            return;
        }
        match self.seen.get_mut(&addr(e)) {
            Some(old) => {
                for (o, n) in old.iter_mut().zip(ivs) {
                    *o = o.hull(*n);
                }
            }
            None => {
                self.seen.insert(addr(e), ivs.to_vec());
            }
        }
    }

    fn tracked(&self, l: u32) -> bool {
        !self.untracked.contains(&l)
    }

    fn writes(&mut self, e: &TExpr) -> Rc<HashSet<u32>> {
        self.writes
            .entry(addr(e))
            .or_insert_with(|| Rc::new(writes(e)))
            .clone()
    }

    fn writes_none(&mut self, xs: &[TExpr]) -> bool {
        xs.iter().all(|x| self.writes(x).is_empty())
    }

    /// The value of an operation that may overflow: one with no check wraps
    /// around instead of failing, to anything.
    fn checked_value(&self, e: &TExpr, o: &Operation) -> Option<Iv> {
        if o.no_overflow || (self.checked)(e) {
            o.value
        } else {
            Some(TOP)
        }
    }

    /// Follows `e` from `st`, which it leaves as it is after `e`; returns
    /// the interval of `e`'s value (meaningful for an `Int`).
    /// The calls in `e`, which nothing reaches, give no arguments: each is
    /// in [`Analysis::passed`] with none, unless it is reached some other
    /// time.
    fn not_reached(&mut self, e: &TExpr) {
        if !self.record {
            return;
        }
        if let TExprKind::Call(crate::typeck::Callee::Func(_), xs) = &e.kind
            && !xs.is_empty()
        {
            self.passed.entry(addr(e)).or_default();
        }
        for_each_child_ref(e, &mut |c| self.not_reached(c));
    }

    fn expr(&mut self, e: &TExpr, st: &mut State) -> Iv {
        self.steps += 1;
        if !st.live {
            self.not_reached(e);
            return TOP;
        }
        if self.steps > STEPS {
            return TOP;
        }
        match &e.kind {
            TExprKind::Int(n) => Iv::exact(*n),
            TExprKind::Local(l) | TExprKind::Move(l) if self.follows(*l, e.ty) => st.get(*l),
            TExprKind::Local(_)
            | TExprKind::Move(_)
            | TExprKind::Float(_)
            | TExprKind::Char(_)
            | TExprKind::Bool(_)
            | TExprKind::Unit
            | TExprKind::Str(_)
            | TExprKind::Cancelled(_)
            | TExprKind::DebugOutput
            | TExprKind::Mutant(_)
            | TExprKind::HashSeed
            | TExprKind::LogLevel
            | TExprKind::TzData => TOP,
            TExprKind::SetLocal(l, v) => {
                let iv = self.expr(v, st);
                if st.live {
                    if self.follows(*l, v.ty) {
                        st.set(*l, iv);
                    } else {
                        st.set(*l, TOP);
                    }
                }
                TOP
            }
            TExprKind::Unary(UnOp::Neg, x) if x.ty == Types::INT => {
                let a = self.expr(x, st);
                if !st.live {
                    return TOP;
                }
                let o = negation(a);
                self.found(e, o.no_overflow, true);
                self.saw(e, &[a]);
                self.result(self.checked_value(e, &o), st)
            }
            TExprKind::Unary(_, x) => {
                self.expr(x, st);
                TOP
            }
            TExprKind::Binary(op @ (BinOp::And | BinOp::Or), l, r) => {
                self.expr(l, st);
                let and = *op == BinOp::And;
                // `r` runs only when `l` did not decide.
                let mut right = self.refine(l, and, st);
                let decided = self.refine(l, !and, st);
                self.expr(r, &mut right);
                *st = decided.join(&right);
                TOP
            }
            TExprKind::Binary(op, l, r) if l.ty == Types::INT => {
                let a = self.expr(l, st);
                let b = self.expr(r, st);
                if !st.live {
                    return TOP;
                }
                self.arith(e, *op, a, b, st)
            }
            TExprKind::Binary(_, l, r) => {
                self.expr(l, st);
                self.expr(r, st);
                TOP
            }
            TExprKind::Block(stmts, tail) => {
                for s in stmts {
                    self.expr(s, st);
                }
                match tail {
                    Some(t) => self.expr(t, st),
                    None => TOP,
                }
            }
            TExprKind::If(c, t, f) => {
                self.expr(c, st);
                let mut then = self.refine(c, true, st);
                let mut els = self.refine(c, false, st);
                if self.record && st.live {
                    let (yes, no) = self.arms.entry(addr(e)).or_default();
                    *yes |= then.live;
                    *no |= els.live;
                }
                let a = self.expr(t, &mut then);
                let b = match f {
                    Some(f) => self.expr(f, &mut els),
                    None => TOP,
                };
                let iv = match (then.live, els.live) {
                    (true, true) => a.hull(b),
                    (true, false) => a,
                    (false, true) => b,
                    (false, false) => TOP,
                };
                *st = then.join(&els);
                iv
            }
            TExprKind::While(c, body) => {
                self.while_loop(c, body, st);
                TOP
            }
            TExprKind::Match {
                scrut,
                local: _,
                arms,
                reuse: _,
            } => {
                let s = self.expr(scrut, st);
                if !st.live {
                    return TOP;
                }
                // The local the scrutinee is, if it is one, for an arm's
                // `Int` pattern to narrow.
                // A guard that writes it would make it differ from the
                // scrutinee in the arms after.
                let var = match scrut.kind {
                    TExprKind::Local(l) if scrut.ty == Types::INT && self.tracked(l) => {
                        let guards: Vec<&TExpr> =
                            arms.iter().filter_map(|a| a.guard.as_ref()).collect();
                        guards
                            .into_iter()
                            .all(|g| !self.writes(g).contains(&l))
                            .then_some(l)
                    }
                    _ => None,
                };
                let mut next = st.clone();
                let mut out = State::dead();
                let mut iv: Option<Iv> = None;
                for arm in arms {
                    let mut a = next.clone();
                    match &arm.pat {
                        TPat::Int(k) => {
                            if !s.contains(*k) {
                                a = State::dead();
                            } else if let Some(v) = var {
                                a.narrow(v, Iv::exact(*k));
                            }
                        }
                        TPat::Bind(l) if scrut.ty == Types::INT && self.tracked(*l) => a.set(*l, s),
                        TPat::Bind(l) => {
                            a.set(*l, TOP);
                        }
                        // An `Int` field of the object the scrutinee is.
                        TPat::Ctor { fields, .. } => {
                            for (p, ty) in fields {
                                if let TPat::Bind(l) = p
                                    && *ty == Types::INT
                                    && self.tracked(*l)
                                {
                                    let known = carrier(self.types, scrut.ty) && s.lo <= s.hi;
                                    a.set(*l, if known { s } else { TOP });
                                } else if let TPat::Bind(l) = p {
                                    a.set(*l, TOP);
                                }
                            }
                        }
                        TPat::Wild | TPat::Char(_) | TPat::Bool(_) | TPat::Str(_) => {}
                    }
                    if let Some(g) = &arm.guard {
                        self.expr(g, &mut a);
                        // A guard that does not hold goes on to the next arm.
                        next = next.join(&self.refine(g, false, &a));
                        a = self.refine(g, true, &a);
                    }
                    let v = self.expr(&arm.body, &mut a);
                    if a.live {
                        iv = Some(iv.map_or(v, |i| i.hull(v)));
                    }
                    out = out.join(&a);
                }
                *st = out;
                iv.unwrap_or(TOP)
            }
            TExprKind::Return(v) => {
                if let Some(v) = v {
                    let iv = self.expr(v, st);
                    if st.live {
                        self.returned = self.returned.hull(iv);
                    }
                }
                *st = State::dead();
                TOP
            }
            TExprKind::Break | TExprKind::Continue => {
                if let Some((breaks, conts)) = self.loops.last_mut() {
                    if matches!(e.kind, TExprKind::Break) {
                        *breaks = breaks.join(st);
                    } else {
                        *conts = conts.join(st);
                    }
                }
                *st = State::dead();
                TOP
            }
            TExprKind::Hole(_) | TExprKind::Unreachable => {
                *st = State::dead();
                TOP
            }
            TExprKind::CaseRun { value, .. } => {
                if let Some(v) = value {
                    self.expr(v, st);
                }
                TOP
            }
            TExprKind::CaseValue => TOP,
            TExprKind::Assert {
                site: _,
                cond,
                values,
            } => {
                self.expr(cond, st);
                // The values are read on the way to failing.
                let mut failing = self.refine(cond, false, st);
                for v in values {
                    self.expr(v, &mut failing);
                }
                *st = self.refine(cond, true, st);
                TOP
            }
            // Operations whose operands run once each, in order, when no
            // operand writes a local: otherwise, as what is not modelled.
            TExprKind::Call(_, xs)
            | TExprKind::Alloc { fields: xs, .. }
            | TExprKind::List { items: xs, .. }
            | TExprKind::StrOp(_, xs)
            | TExprKind::ArrayOp(_, xs, _)
            | TExprKind::Num(_, xs)
                if self.writes_none(xs) =>
            {
                let ivs: Vec<Iv> = xs.iter().map(|x| self.expr(x, st)).collect();
                if !st.live {
                    return TOP;
                }
                // An array's interval is its length's, never below 0 (an
                // empty one, NONE, is in code not reached).
                let len = |iv: Iv| {
                    if iv.lo >= 0 && iv.lo <= iv.hi {
                        iv
                    } else {
                        TOP
                    }
                };
                match &e.kind {
                    TExprKind::ArrayOp(ArrayOp::Len, ..) => {
                        len(ivs[0]).meet(LENGTH).unwrap_or(LENGTH)
                    }
                    TExprKind::ArrayOp(
                        ArrayOp::Get(_) | ArrayOp::TakeAt(_) | ArrayOp::Set(_),
                        ..,
                    ) => {
                        let n = len(ivs[0]);
                        self.found(e, n != TOP && ivs[1].lo >= 0 && ivs[1].hi < n.lo, true);
                        self.saw(e, &[n.meet(LENGTH).unwrap_or(LENGTH), ivs[1]]);
                        if matches!(e.kind, TExprKind::ArrayOp(ArrayOp::Set(_), ..)) {
                            n
                        } else {
                            TOP
                        }
                    }
                    TExprKind::ArrayOp(ArrayOp::Push(_), ..) => grown(len(ivs[0]), 1),
                    TExprKind::ArrayOp(ArrayOp::Pop, ..) => grown(len(ivs[0]), -1),
                    TExprKind::ArrayOp(ArrayOp::Fill, ..) => {
                        Iv::clamp(ivs[1].lo.max(0) as i128, ivs[1].hi.max(0) as i128).unwrap_or(TOP)
                    }
                    // `(capacity)`, empty, or a literal `(n, x0, ...)`.
                    TExprKind::ArrayOp(ArrayOp::New, ..) if sized(self.types, e.ty) => {
                        Iv::exact(xs.len() as i64 - 1)
                    }
                    TExprKind::Num(NumOp::CharToInt, _) => LENGTH,
                    TExprKind::Num(op, _) if op.is_shift() => {
                        // A shift by an amount that cannot be outside 0 to
                        // 63 needs no check; past one that has, it is not.
                        self.found(e, ivs[1].lo >= 0 && ivs[1].hi <= 63, true);
                        self.saw(e, &ivs[..2]);
                        match ivs[1].meet(SHIFT) {
                            Some(n) => shifted(*op, ivs[0], n),
                            None => TOP,
                        }
                    }
                    TExprKind::Num(op, _) => wrapping(*op, &ivs),
                    // An object's `Int` fields.
                    TExprKind::Alloc { fields, .. } if carrier(self.types, e.ty) => fields
                        .iter()
                        .zip(&ivs)
                        .filter(|(x, _)| x.ty == Types::INT)
                        .fold(NONE, |all, (_, iv)| all.hull(*iv)),
                    TExprKind::Call(crate::typeck::Callee::Func(g), _) => {
                        let iv = self.returns[*g];
                        self.calls.insert(*g);
                        if self.record {
                            // Each time the call is passed, in a loop's
                            // last round or in both arms of what it is in.
                            let all = self.passed.entry(addr(e)).or_default();
                            if all.is_empty() {
                                all.clone_from(&ivs);
                            }
                            for (a, b) in all.iter_mut().zip(&ivs) {
                                *a = a.hull(*b);
                            }
                        }
                        if sized(self.types, e.ty) {
                            let iv = len(iv);
                            match self.fills[*g] {
                                Some(n) => {
                                    let n = ivs[n];
                                    let filled =
                                        Iv::clamp(n.lo.max(0) as i128, n.hi.max(0) as i128);
                                    filled.and_then(|f| f.meet(iv)).unwrap_or(iv)
                                }
                                None => iv,
                            }
                        } else if e.ty == Types::INT && iv.lo > iv.hi {
                            TOP
                        } else if e.ty == Types::INT || carrier(self.types, e.ty) {
                            iv
                        } else {
                            TOP
                        }
                    }
                    _ => TOP,
                }
            }
            TExprKind::StrLen(x) | TExprKind::Load { obj: x, .. } | TExprKind::ToStr(x)
                if self.writes(x).is_empty() =>
            {
                self.expr(x, st);
                if matches!(e.kind, TExprKind::StrLen(_)) {
                    LENGTH
                } else {
                    TOP
                }
            }
            TExprKind::ForChan {
                chan,
                var: _,
                tmps: _,
                body,
            } => {
                self.expr(chan, st);
                if !st.live {
                    return TOP;
                }
                // The body runs any number of times: it starts with what it
                // writes forgotten, and its `break`s are its own.
                let w = self.writes(body);
                let mut inner = st.forget(&w);
                self.loops.push((State::dead(), State::dead()));
                self.expr(body, &mut inner);
                self.loops.pop();
                *st = st.forget(&w);
                TOP
            }
            // What is not modelled: each part starts from what holds before
            // with every local written anywhere in `e` forgotten, which holds
            // whatever ran before it and however often, and so does what
            // follows.
            TExprKind::Call(..)
            | TExprKind::Alloc { .. }
            | TExprKind::List { .. }
            | TExprKind::StrOp(..)
            | TExprKind::ArrayOp(..)
            | TExprKind::Num(..)
            | TExprKind::StrLen(_)
            | TExprKind::Load { .. }
            | TExprKind::ToStr(_)
            | TExprKind::Bench(..)
            | TExprKind::Mock(..)
            | TExprKind::Close { .. }
            | TExprKind::Spawn { .. }
            | TExprKind::MakeClosure { .. }
            | TExprKind::CallClosure { .. }
            | TExprKind::ChanNew { .. }
            | TExprKind::Send { .. }
            | TExprKind::Select { .. }
            | TExprKind::Recv { .. }
            | TExprKind::School { .. }
            | TExprKind::TaskSettle(_)
            | TExprKind::TaskFailure(_)
            | TExprKind::Join { .. }
            | TExprKind::Cancel { .. } => {
                let w = self.writes(e);
                let start = st.forget(&w);
                for_each_child_ref(e, &mut |c| {
                    let mut s = start.clone();
                    self.expr(c, &mut s);
                });
                *st = start;
                TOP
            }
        }
    }

    /// The value of an `Int` operation on operands in `a` and `b`, noting
    /// what cannot fail.
    fn arith(&mut self, e: &TExpr, op: BinOp, a: Iv, b: Iv, st: &mut State) -> Iv {
        let Some(o) = operation(op, a, b) else {
            return TOP;
        };
        let unsigned = matches!(op, BinOp::Div | BinOp::Rem) && a.lo >= 0 && b.lo >= 1;
        self.found_unsigned(e, o.no_overflow, o.nonzero, unsigned);
        self.saw(e, &[a, b]);
        // `MIN / -1` with no check traps in Wasm, and `MIN % -1` is 0.
        let value = match op {
            BinOp::Div | BinOp::Rem => o.value,
            _ => self.checked_value(e, &o),
        };
        self.result(value, st)
    }

    /// The value an operation leaves when it does not fail: `None` when it
    /// always fails, so what follows is not reached.
    fn result(&self, iv: Option<Iv>, st: &mut State) -> Iv {
        match iv {
            Some(iv) => iv,
            None => {
                *st = State::dead();
                TOP
            }
        }
    }

    fn while_loop(&mut self, cond: &TExpr, body: &TExpr, st: &mut State) {
        let entry = st.clone();
        let record = self.record;
        self.record = false;
        let mut head = entry.clone();
        let mut settled = false;
        // A counter (see [`counters`]) that comes in below `RUN_STEPS` stays
        // below what it came in with plus `RUN_STEPS`: a run takes fewer
        // steps than that, and each step adds at most 1.
        let caps: Vec<(u32, i64)> = counters(cond, body)
            .into_iter()
            .filter(|l| self.tracked(*l))
            .filter_map(|l| {
                let iv = entry.get(l);
                (iv.hi < RUN_STEPS).then(|| (l, iv.hi + (RUN_STEPS - 1)))
            })
            .collect();
        for n in 0..ROUNDS {
            let (back, _) = self.round(cond, body, &head);
            // The first rounds only join: a value a round makes anew from
            // itself (`x = (x * a + c) % m`) is within its bounds after one,
            // and one that is given that value after two, where taking a
            // bound that moved all the way would lose them.
            let joined = head.join(&back);
            let next = if n < PLAIN_ROUNDS {
                joined
            } else {
                head.widen(&joined)
            };
            let mut next = next;
            for &(l, cap) in &caps {
                let iv = next.get(l);
                if iv != TOP && iv.hi > cap {
                    next.set(l, Iv { hi: cap, ..iv });
                }
            }
            if next == head {
                settled = true;
                break;
            }
            head = next;
        }
        if !settled {
            let w = self.writes(cond);
            head = entry.forget(&w).forget(&self.writes(body));
        }
        self.record = record;
        let (_, exit) = self.round(cond, body, &head);
        *st = exit;
    }

    /// One round of a loop from `head`: the state it goes back with, and the
    /// state it leaves with.
    fn round(&mut self, cond: &TExpr, body: &TExpr, head: &State) -> (State, State) {
        let mut s = head.clone();
        self.expr(cond, &mut s);
        let mut inside = self.refine(cond, true, &s);
        let out = self.refine(cond, false, &s);
        self.loops.push((State::dead(), State::dead()));
        self.expr(body, &mut inside);
        let (breaks, conts) = self.loops.pop().unwrap();
        (inside.join(&conts), out.join(&breaks))
    }

    /// `st` (which holds after `c` ran) narrowed by `c` having been `truth`.
    fn refine(&self, c: &TExpr, truth: bool, st: &State) -> State {
        if !st.live || !pure(c) {
            return st.clone();
        }
        self.narrow(c, truth, st)
    }

    fn narrow(&self, c: &TExpr, truth: bool, st: &State) -> State {
        match &c.kind {
            TExprKind::Bool(b) if *b != truth => State::dead(),
            TExprKind::Unary(UnOp::Not, x) => self.narrow(x, !truth, st),
            TExprKind::Binary(op @ (BinOp::And | BinOp::Or), l, r) => {
                // `l && r` is true when both are; `l || r` false when both are.
                let and = *op == BinOp::And;
                let first = self.narrow(l, and, st);
                let both = self.narrow(r, and, &first);
                if truth == and {
                    both
                } else {
                    self.narrow(l, !and, st).join(&self.narrow(r, !and, &first))
                }
            }
            TExprKind::Binary(op, l, r) if l.ty == Types::INT => {
                let Some(op) = (if truth { Some(*op) } else { negate(*op) }) else {
                    return st.clone();
                };
                let (a, b) = (self.value(l, st), self.value(r, st));
                let mut out = st.clone();
                if let TExprKind::Local(x) = l.kind
                    && self.tracked(x)
                {
                    narrow_by(&mut out, x, op, b);
                }
                if let TExprKind::Local(y) = r.kind
                    && self.tracked(y)
                    && out.live
                {
                    narrow_by(&mut out, y, swap(op), a);
                }
                // `x * x <= b`: `x` is within the square root of `b` either
                // side of 0 (`while i * i <= n`). The product did not
                // overflow, or the comparison would not have been reached.
                for (sq, op, bound) in [(l, op, b), (r, swap(op), a)] {
                    if let Some(x) = square_of(sq)
                        && self.tracked(x)
                        && out.live
                    {
                        let most = match op {
                            BinOp::Le => Some(bound.hi),
                            BinOp::Lt => bound.hi.checked_sub(1),
                            _ => None,
                        };
                        if let Some(m) = most
                            && m >= 0
                        {
                            let root = isqrt(m);
                            out.narrow(
                                x,
                                Iv {
                                    lo: -root,
                                    hi: root,
                                },
                            );
                        }
                    }
                }
                out
            }
            _ => st.clone(),
        }
    }

    /// The interval of an `Int` operand of a condition that ran (so its
    /// operations did not fail): literals, locals and arithmetic on them.
    fn value(&self, e: &TExpr, st: &State) -> Iv {
        let o = match &e.kind {
            TExprKind::Int(n) => return Iv::exact(*n),
            TExprKind::Local(l) if self.tracked(*l) => return st.get(*l),
            TExprKind::Unary(UnOp::Neg, x) => negation(self.value(x, st)),
            TExprKind::Binary(op, l, r) if l.ty == Types::INT => {
                match operation(*op, self.value(l, st), self.value(r, st)) {
                    Some(o) => o,
                    None => return TOP,
                }
            }
            _ => return TOP,
        };
        o.value.unwrap_or(TOP)
    }
}

/// What an `Int` operation gives and what cannot go wrong in it.
struct Operation {
    /// The result when it does not fail: `None` when it always fails.
    value: Option<Iv>,
    no_overflow: bool,
    nonzero: bool,
}

/// `-a`, which overflows for `MIN`.
fn negation(a: Iv) -> Operation {
    let (lo, hi) = (-(a.hi as i128), -(a.lo as i128));
    Operation {
        value: Iv::clamp(lo, hi),
        no_overflow: Iv::fits(lo, hi),
        nonzero: true,
    }
}

/// `a op b` for `+`, `-`, `*`, `/` and `%`; `None` for a comparison.
fn operation(op: BinOp, a: Iv, b: Iv) -> Option<Operation> {
    let range = match op {
        BinOp::Add => Some((a.lo as i128 + b.lo as i128, a.hi as i128 + b.hi as i128)),
        BinOp::Sub => Some((a.lo as i128 - b.hi as i128, a.hi as i128 - b.lo as i128)),
        BinOp::Mul => Some(Iv::corners(a, b, |x, y| x * y)),
        BinOp::Div | BinOp::Rem => None,
        _ => return None,
    };
    if let Some((lo, hi)) = range {
        let mut value = Iv::clamp(lo, hi);
        // A product by a constant is a multiple of it: of the values an
        // `Int` can hold, the last ones are not (`i * 64` is at most
        // `MAX - 63`, so adding 63 to it cannot overflow).
        if op == BinOp::Mul
            && let Some(c) = [a, b].into_iter().find(|x| x.lo == x.hi).map(|x| x.lo)
            && c != 0
            && c != i64::MIN
            && let Some(iv) = value
        {
            let c = (c as i128).abs();
            let lo = (iv.lo as i128).div_euclid(c) * c;
            let lo = if lo < iv.lo as i128 { lo + c } else { lo };
            let hi = (iv.hi as i128).div_euclid(c) * c;
            value = (lo <= hi).then_some(Iv {
                lo: lo as i64,
                hi: hi as i64,
            });
        }
        return Some(Operation {
            value,
            no_overflow: Iv::fits(lo, hi),
            nonzero: true,
        });
    }
    // `MIN / -1` and `MIN % -1` overflow; a divisor of 0 fails.
    let no_overflow = !(a.contains(i64::MIN) && b.contains(-1));
    let nonzero = !b.contains(0);
    let parts = b.nonzero_parts();
    let value = if parts.is_empty() {
        None
    } else if op == BinOp::Div {
        // Truncating division is monotonic in each operand where the
        // divisor keeps its sign, so the corners bound it.
        let (mut lo, mut hi) = (i128::MAX, i128::MIN);
        for p in parts {
            let (l, h) = Iv::corners(a, p, |x, y| x / y);
            lo = lo.min(l);
            hi = hi.max(h);
        }
        Iv::clamp(lo, hi)
    } else {
        // The remainder is smaller than the divisor, no larger than the
        // dividend, and has the dividend's sign.
        let m = parts
            .iter()
            .map(|p| (p.lo as i128).abs().max((p.hi as i128).abs()))
            .max()
            .unwrap();
        let lo = if a.lo >= 0 {
            0
        } else {
            (-(m - 1)).max(a.lo as i128)
        };
        let hi = if a.hi <= 0 {
            0
        } else {
            (m - 1).min(a.hi as i128)
        };
        Iv::clamp(lo, hi)
    };
    Some(Operation {
        value,
        no_overflow,
        nonzero,
    })
}

/// The interval of a length (of a string or an array) or a code point: Wasm
/// memory is 32-bit.
const LENGTH: Iv = Iv {
    lo: 0,
    hi: u32::MAX as i64,
};

/// The amounts a shift takes without failing.
const SHIFT: Iv = Iv { lo: 0, hi: 63 };

/// The value of `a` shifted by an amount in `n` (within 0 to 63). A shift
/// left is a product by a power of two where it does not drop bits; a shift
/// right rounds down, so it grows with `a` and moves toward 0 or -1 with the
/// amount: its bounds are at the corners.
fn shifted(op: NumOp, a: Iv, n: Iv) -> Iv {
    let corners = |f: &dyn Fn(i64, i64) -> i128| {
        let vs = [f(a.lo, n.lo), f(a.lo, n.hi), f(a.hi, n.lo), f(a.hi, n.hi)];
        let (lo, hi) = (*vs.iter().min().unwrap(), *vs.iter().max().unwrap());
        if Iv::fits(lo, hi) {
            Iv::clamp(lo, hi).unwrap_or(TOP)
        } else {
            TOP
        }
    };
    match op {
        NumOp::ShiftLeft => corners(&|x, k| (x as i128) << k),
        NumOp::ShiftRight => corners(&|x, k| (x >> k) as i128),
        NumOp::ShiftRightUnsigned if a.lo >= 0 => corners(&|x, k| (x >> k) as i128),
        // A negative `a` is a large unsigned number: at most what is left
        // of 64 bits.
        NumOp::ShiftRightUnsigned if n.lo >= 1 => Iv {
            lo: 0,
            hi: (u64::MAX >> n.lo) as i64,
        },
        _ => TOP,
    }
}

/// The bits up to the highest one of `n` (not negative), all set.
fn ones_to(n: i64) -> i64 {
    if n == 0 {
        0
    } else {
        (u64::MAX >> n.leading_zeros()) as i64
    }
}

/// The value of a numeric operation: the `wrapping_` ones are exact where
/// they do not wrap, and the bit ones are bounded: `x.bit_and(255)` is in
/// `[0, 255]` whatever `x` is.
fn wrapping(op: NumOp, xs: &[Iv]) -> Iv {
    match (op, xs) {
        // A mask that is not negative keeps no bit it does not have.
        (NumOp::BitAnd, [a, b]) if a.lo >= 0 || b.lo >= 0 => {
            let hi = match (a.lo >= 0, b.lo >= 0) {
                (true, true) => a.hi.min(b.hi),
                (true, false) => a.hi,
                _ => b.hi,
            };
            return Iv { lo: 0, hi };
        }
        (NumOp::BitOr, [a, b]) if a.lo >= 0 && b.lo >= 0 => {
            return Iv {
                lo: a.lo.max(b.lo),
                hi: ones_to(a.hi.max(b.hi)),
            };
        }
        (NumOp::BitXor, [a, b]) if a.lo >= 0 && b.lo >= 0 => {
            return Iv {
                lo: 0,
                hi: ones_to(a.hi.max(b.hi)),
            };
        }
        // `-x - 1`, which always fits.
        (NumOp::BitNot, [a]) => {
            return Iv {
                lo: !a.hi,
                hi: !a.lo,
            };
        }
        (NumOp::CountOnes | NumOp::LeadingZeros | NumOp::TrailingZeros, _) => {
            return Iv { lo: 0, hi: 64 };
        }
        // A 32-bit word, unsigned.
        (NumOp::RotateRight32 | NumOp::RotateLeft32, _) => {
            return Iv {
                lo: 0,
                hi: u32::MAX as i64,
            };
        }
        _ => {}
    }
    let range = match (op, xs) {
        (NumOp::WrappingAdd, [a, b]) => (a.lo as i128 + b.lo as i128, a.hi as i128 + b.hi as i128),
        (NumOp::WrappingSub, [a, b]) => (a.lo as i128 - b.hi as i128, a.hi as i128 - b.lo as i128),
        (NumOp::WrappingMul, [a, b]) => Iv::corners(*a, *b, |x, y| x * y),
        (NumOp::WrappingNeg, [a]) => (-(a.hi as i128), -(a.lo as i128)),
        _ => return TOP,
    };
    if Iv::fits(range.0, range.1) {
        Iv::clamp(range.0, range.1).unwrap_or(TOP)
    } else {
        TOP
    }
}

/// Narrows `x` in `st` to the values `v` with `v op y` for some `y` in `b`.
/// The variable `e` is the square of: `x * x`.
fn square_of(e: &TExpr) -> Option<u32> {
    match &e.kind {
        TExprKind::Binary(BinOp::Mul, a, b) => match (&a.kind, &b.kind) {
            (TExprKind::Local(x), TExprKind::Local(y)) if x == y => Some(*x),
            _ => None,
        },
        _ => None,
    }
}

/// The largest `r` with `r * r <= n`, for `n >= 0`.
fn isqrt(n: i64) -> i64 {
    let mut r = (n as f64).sqrt() as i64;
    while (r as i128) * (r as i128) > n as i128 {
        r -= 1;
    }
    while ((r + 1) as i128) * ((r + 1) as i128) <= n as i128 {
        r += 1;
    }
    r
}

fn narrow_by(st: &mut State, x: u32, op: BinOp, b: Iv) {
    let at_most = |hi: i64| Iv { lo: i64::MIN, hi };
    let at_least = |lo: i64| Iv { lo, hi: i64::MAX };
    match op {
        BinOp::Lt if b.hi == i64::MIN => *st = State::dead(),
        BinOp::Lt => st.narrow(x, at_most(b.hi - 1)),
        BinOp::Le => st.narrow(x, at_most(b.hi)),
        BinOp::Gt if b.lo == i64::MAX => *st = State::dead(),
        BinOp::Gt => st.narrow(x, at_least(b.lo + 1)),
        BinOp::Ge => st.narrow(x, at_least(b.lo)),
        BinOp::Eq => st.narrow(x, b),
        BinOp::Ne if b.lo == b.hi => {
            // Only an end of `x` can be taken off.
            let a = st.get(x);
            if a == Iv::exact(b.lo) {
                *st = State::dead();
            } else if a.lo == b.lo {
                st.set(x, Iv { lo: a.lo + 1, ..a });
            } else if a.hi == b.lo {
                st.set(x, Iv { hi: a.hi - 1, ..a });
            }
        }
        _ => {}
    }
}

/// The comparison that holds when `op` does not.
fn negate(op: BinOp) -> Option<BinOp> {
    Some(match op {
        BinOp::Lt => BinOp::Ge,
        BinOp::Le => BinOp::Gt,
        BinOp::Gt => BinOp::Le,
        BinOp::Ge => BinOp::Lt,
        BinOp::Eq => BinOp::Ne,
        BinOp::Ne => BinOp::Eq,
        _ => return None,
    })
}

/// `op` with its operands swapped: `a < b` is `b > a`.
fn swap(op: BinOp) -> BinOp {
    match op {
        BinOp::Lt => BinOp::Gt,
        BinOp::Le => BinOp::Ge,
        BinOp::Gt => BinOp::Lt,
        BinOp::Ge => BinOp::Le,
        other => other,
    }
}

/// Whether a condition writes no local, so that each local it compares
/// still holds, once it ran, the value it compared.
fn pure(e: &TExpr) -> bool {
    let ok = matches!(
        e.kind,
        TExprKind::Int(_)
            | TExprKind::Bool(_)
            | TExprKind::Char(_)
            | TExprKind::Float(_)
            | TExprKind::Str(_)
            | TExprKind::Unit
            | TExprKind::Local(_)
            | TExprKind::Unary(..)
            | TExprKind::Binary(..)
            | TExprKind::Call(..)
            | TExprKind::Load { .. }
            | TExprKind::StrLen(_)
            | TExprKind::Num(..)
            | TExprKind::StrOp(..)
            | TExprKind::ArrayOp(..)
            | TExprKind::ToStr(_)
    );
    let mut all = ok;
    if ok {
        for_each_child_ref(e, &mut |c| all &= pure(c));
    }
    all
}

/// How many steps a run takes at most, which the program is taken to stay
/// under (SPEC §4): 2^62, over a century at a step a nanosecond.
const RUN_STEPS: i64 = 1 << 62;

/// The locals a loop with condition `cond` and body `body` writes only by
/// adding 1 to them (`n = n + 1` or `n = 1 + n`): each counts steps of the run,
/// so it grows by less than [`RUN_STEPS`] while the loop runs.
fn counters(cond: &TExpr, body: &TExpr) -> HashSet<u32> {
    fn go(e: &TExpr, all: &mut HashSet<u32>, other: &mut HashSet<u32>) {
        match &e.kind {
            TExprKind::SetLocal(l, v) => {
                all.insert(*l);
                let one = |x: &TExpr| matches!(x.kind, TExprKind::Int(1));
                let it = |x: &TExpr| matches!(x.kind, TExprKind::Local(m) if m == *l);
                let step = matches!(&v.kind, TExprKind::Binary(BinOp::Add, a, b)
                    if (it(a) && one(b)) || (one(a) && it(b)));
                if !step {
                    other.insert(*l);
                }
            }
            TExprKind::Match { arms, .. } => {
                for a in arms {
                    binds(&a.pat, other);
                }
            }
            _ => {}
        }
        for_each_child_ref(e, &mut |c| go(c, all, other));
    }
    let (mut all, mut other) = (HashSet::new(), HashSet::new());
    go(cond, &mut all, &mut other);
    go(body, &mut all, &mut other);
    all.retain(|l| !other.contains(l));
    all
}

/// The locals `e` writes: by assignment, or by a pattern that binds one.
fn writes(e: &TExpr) -> HashSet<u32> {
    fn go(e: &TExpr, out: &mut HashSet<u32>) {
        match &e.kind {
            TExprKind::SetLocal(l, _) => {
                out.insert(*l);
            }
            TExprKind::Match { arms, .. } => {
                for a in arms {
                    binds(&a.pat, out);
                }
            }
            _ => {}
        }
        for_each_child_ref(e, &mut |c| go(c, out));
    }
    let mut out = HashSet::new();
    go(e, &mut out);
    out
}

fn binds(p: &TPat, out: &mut HashSet<u32>) {
    match p {
        TPat::Bind(l) => {
            out.insert(*l);
        }
        TPat::Ctor { fields, .. } => {
            for (f, _) in fields {
                binds(f, out);
            }
        }
        TPat::Wild | TPat::Int(_) | TPat::Char(_) | TPat::Bool(_) | TPat::Str(_) => {}
    }
}

/// The locals of `f` that the compiler writes other than by a `SetLocal`
/// or a `match` arm's own pattern: its temporaries, what a constructor
/// pattern binds, a received value. Each kind of expression is listed, so
/// that a new one has to say which it writes.
fn untracked(f: &TFunc) -> HashSet<u32> {
    fn go(e: &TExpr, out: &mut HashSet<u32>) {
        match &e.kind {
            TExprKind::Int(_)
            | TExprKind::Float(_)
            | TExprKind::Char(_)
            | TExprKind::Num(..)
            | TExprKind::Bool(_)
            | TExprKind::Unit
            | TExprKind::Local(_)
            | TExprKind::Move(_)
            | TExprKind::SetLocal(..)
            | TExprKind::Call(..)
            | TExprKind::Bench(..)
            | TExprKind::Mock(..)
            | TExprKind::Unary(..)
            | TExprKind::Binary(..)
            | TExprKind::Load { .. }
            | TExprKind::Block(..)
            | TExprKind::StrOp(..)
            | TExprKind::If(..)
            | TExprKind::While(..)
            | TExprKind::Return(_)
            | TExprKind::CaseRun { .. }
            | TExprKind::CaseValue
            | TExprKind::Break
            | TExprKind::Continue
            | TExprKind::Hole(_)
            | TExprKind::Unreachable
            | TExprKind::Str(_)
            | TExprKind::ToStr(_)
            | TExprKind::StrLen(_)
            | TExprKind::TaskSettle(_)
            | TExprKind::TaskFailure(_)
            | TExprKind::Cancelled(_)
            | TExprKind::DebugOutput
            | TExprKind::Mutant(_)
            | TExprKind::HashSeed
            | TExprKind::LogLevel
            | TExprKind::TzData
            | TExprKind::Assert { .. } => {}
            TExprKind::List {
                tmp, list, stack, ..
            } => {
                out.insert(*tmp);
                out.insert(*list);
                out.extend(stack);
            }
            TExprKind::Alloc { tmp, .. }
            | TExprKind::Close { tmp, .. }
            | TExprKind::Spawn { tmp, .. }
            | TExprKind::MakeClosure { tmp, .. }
            | TExprKind::CallClosure { tmp, .. }
            | TExprKind::Cancel { tmp, .. } => {
                out.insert(*tmp);
            }
            TExprKind::ForChan { var, tmps, .. } => {
                out.insert(*var);
                out.extend(tmps);
            }
            TExprKind::Match {
                local, arms, reuse, ..
            } => {
                out.insert(*local);
                out.extend(reuse);
                for a in arms {
                    out.extend(a.restore);
                    // A top-level binding is the scrutinee, which the
                    // analysis follows; those in fields are not.
                    // (An `Int` field's own binding is given the
                    // scrutinee's interval in `expr`.)
                    if let TPat::Ctor { fields, .. } = &a.pat {
                        for (p, ty) in fields {
                            if !(matches!(p, TPat::Bind(_)) && *ty == Types::INT) {
                                binds(p, out);
                            }
                        }
                    }
                }
            }
            TExprKind::ArrayOp(_, _, tmps) => out.extend(tmps),
            TExprKind::ChanNew { cap, tmp, .. } => {
                out.insert(*cap);
                out.insert(*tmp);
            }
            TExprKind::Send { tmps, cancel, .. } | TExprKind::Recv { tmps, cancel, .. } => {
                out.extend(tmps);
                out.insert(cancel.value);
                out.insert(cancel.result);
            }
            TExprKind::Select { arms, tmps, .. } => {
                out.extend(tmps);
                for a in arms {
                    out.extend(a.tmps);
                }
            }
            TExprKind::School { list, deadline, .. } => {
                out.insert(*list);
                if let Some(d) = deadline {
                    out.extend(d.tmps);
                }
            }
            TExprKind::Join { tmp, cancel, .. } => {
                out.insert(*tmp);
                if let Some(c) = cancel {
                    out.insert(c.value);
                    out.insert(c.result);
                }
            }
        }
        for_each_child_ref(e, &mut |c| go(c, out));
    }
    let mut out = HashSet::new();
    out.extend(f.result_local);
    go(&f.body, &mut out);
    for (_, c) in f.requires.iter().chain(&f.ensures) {
        go(c, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`State`] with its tree does what one with a plain map does, whatever
    /// the order of the changes, the copies and the joins.
    #[test]
    fn states_are_as_with_a_plain_map() {
        type Plain = HashMap<u32, Iv>;
        let mut seed = 1u64;
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let known = |m: &Plain, l: u32| m.get(&l).copied().unwrap_or(TOP);
        let locals = [0, 1, 7, 8, 9, 63, 64, 500, 511, 512, 40_000, u32::MAX];
        let mut all = vec![(State::top(), Plain::new()); 4];
        for _ in 0..20_000 {
            let (i, j) = (next(4) as usize, next(4) as usize);
            let l = locals[next(locals.len() as u64) as usize];
            match next(8) {
                0 => all[i] = all[j].clone(),
                1 | 2 => {
                    let wide = next(2) == 0;
                    let ((a, x), (b, y)) = (&all[i], &all[j]);
                    let mut plain = Plain::new();
                    for l in locals {
                        let (o, h) = (known(x, l), known(x, l).hull(known(y, l)));
                        let iv = Iv {
                            lo: if wide && h.lo < o.lo { i64::MIN } else { h.lo },
                            hi: if wide && h.hi > o.hi { i64::MAX } else { h.hi },
                        };
                        plain.insert(l, iv);
                    }
                    let joined = a.join(b);
                    let state = if wide { a.widen(&joined) } else { joined };
                    all[i] = (state, plain);
                }
                3 => {
                    let ls = HashSet::from([l, locals[j]]);
                    all[i].0 = all[i].0.forget(&ls);
                    all[i].1.retain(|l, _| !ls.contains(l));
                }
                _ => {
                    let lo = next(5) as i64;
                    let iv = Iv {
                        lo,
                        hi: lo + next(5) as i64,
                    };
                    all[i].0.set(l, iv);
                    all[i].1.insert(l, iv);
                }
            }
            for l in locals {
                assert_eq!(all[i].0.get(l), known(&all[i].1, l), "local {l}");
            }
            let same = locals
                .iter()
                .all(|l| known(&all[i].1, *l) == known(&all[j].1, *l));
            assert_eq!(all[i].0 == all[j].0, same);
        }
    }
}
