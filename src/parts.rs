//! A page of parts (`browser.page_app`), updated by code of its own.
//!
//! Beside each function that gives a page, three more are written:
//!
//! - `f__create(args, at, key)` draws it, at the address `at`;
//! - `f__patch(old args, new args, at, key, parent, i)` changes what differs
//!   between two values, where the page is child `i` of the element `parent`;
//! - `f__said(args, segs)` gives the part of the page that holds only what
//!   the element at the address `segs` listens to.
//!
//! A call of a page's function becomes a call of the one beside it, so which
//! function a method's call means is the type checker's to say, as ever. A
//! function that gives a page, given as an argument, is given the same way.
//! What is not understood is drawn from its value and compared with the last.

use crate::ast::{Arm, Block, Expr, ExprKind, FnDecl, Item, Pattern, PatternKind, Stmt, TypeExpr};
use crate::error::Span;
use crate::updates::{Redone, VOID, as_markup, escape_html, ex, fill, plain, rebinds};
use crate::{lexer, parser};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};

type Res<T> = Result<T, String>;

/// `${browser.every(...)}`, as the element that stands for it.
const LISTENER: &str = "std/browser.listener";

/// Which parameters of a page's function are functions that give pages.
type Slots = Vec<bool>;

struct Pages {
    /// The functions that give a page, by the name a call has after its
    /// package's, and the methods, as `.name`: of several types, a method's
    /// may take other arguments.
    fns: HashMap<String, Vec<Slots>>,
}

/// An expression written as text, with `holes` where it says `ayu_hole(n)`.
fn q(text: &str, holes: &[&Expr]) -> Expr {
    thread_local! {
        /// What each text was read as: most are written once for each part,
        /// or each hole, of a page.
        static READ: RefCell<HashMap<String, Expr>> = RefCell::default();
    }
    let read = READ.with_borrow(|r| r.get(text).cloned());
    let mut body = read.unwrap_or_else(|| {
        let e = parsed(text);
        READ.with_borrow_mut(|r| r.insert(text.to_string(), e.clone()));
        e
    });
    let holes: Vec<Expr> = holes.iter().map(|h| (*h).clone()).collect();
    fill(&mut body, &holes);
    body
}

/// The expression `text` writes.
fn parsed(text: &str) -> Expr {
    let src = format!("import \"std/browser\"\nimport \"std/html\"\nfn f() = {{\n{text}\n}}\n");
    let tokens = lexer::lex(&src).unwrap_or_else(|e| panic!("{e:?} in {src}"));
    let program = parser::parse(tokens, &src).unwrap_or_else(|e| panic!("{e:?} in {src}"));
    let Some(Item::Fn(f)) = program.items.into_iter().next() else {
        unreachable!("one function")
    };
    f.body
}

/// A page's body without an early `return`: `if c { return a }` and what
/// follows it are `if c { a } else { ... }`, which is drawn and changed as any
/// other. One that returns from elsewhere (an arm of a `match` among its
/// statements) is a function called there, drawn from its value.
fn without_returns(body: &Expr, ret: &TypeExpr) -> Expr {
    let e = branched(body.clone());
    let mut returns = false;
    e.clone().walk_mut(&mut |x| match &x.kind {
        ExprKind::Return(_) => returns = true,
        // (Its own.)
        ExprKind::Lambda { .. } => x.kind = ExprKind::Unit,
        _ => {}
    });
    if !returns {
        return e;
    }
    let span = e.span;
    let whole = ExprKind::Lambda {
        params: Vec::new(),
        ret: Some(ret.clone()),
        effects: Vec::new(),
        body: Box::new(e),
    };
    ex(ExprKind::Apply(Box::new(ex(whole, span)), Vec::new()), span)
}

fn branched(e: Expr) -> Expr {
    let span = e.span;
    match e.kind {
        ExprKind::Return(Some(x)) => branched(*x),
        ExprKind::Block(mut b) => {
            let at = b
                .stmts
                .iter()
                .position(|s| matches!(s, Stmt::Expr(x) if returned(x).is_some()));
            let Some(at) = at else {
                b.tail = b.tail.map(|t| Box::new(branched(*t)));
                return ex(ExprKind::Block(b), span);
            };
            let rest = b.stmts.split_off(at + 1);
            let Some(Stmt::Expr(first)) = b.stmts.pop() else {
                unreachable!("an `if`")
            };
            let (c, then) = returned(&first).expect("an `if` that returns");
            let rest = Block {
                stmts: rest,
                tail: b.tail.take(),
                span: b.span,
            };
            let rest = branched(ex(ExprKind::Block(rest), span));
            b.tail = Some(Box::new(ex(
                ExprKind::If(Box::new(c), then, Some(Box::new(rest))),
                first.span,
            )));
            ex(ExprKind::Block(b), span)
        }
        kind => ex(kind, span),
    }
}

/// For `if c { ...; return x }`: `c`, and `{ ...; x }`.
fn returned(e: &Expr) -> Option<(Expr, Block)> {
    let ExprKind::If(c, then, None) = &e.kind else {
        return None;
    };
    let mut then = then.clone();
    let last = match then.tail.take() {
        Some(t) => *t,
        None => match then.stmts.pop() {
            Some(Stmt::Expr(e)) => e,
            _ => return None,
        },
    };
    let ExprKind::Return(Some(x)) = last.kind else {
        return None;
    };
    then.tail = Some(x);
    Some(((**c).clone(), then))
}

/// A shape as it is written: the text so far, and the pieces before it. A
/// part's page in it gives a piece, which is empty where it has no one shape.
#[derive(Default)]
struct Shape {
    text: String,
    pieces: Vec<Expr>,
}

impl Shape {
    fn push(&mut self, e: Expr) {
        let text = std::mem::take(&mut self.text);
        if !text.is_empty() {
            self.pieces.push(ex(ExprKind::Str(text), e.span));
        }
        self.pieces.push(e);
    }

    fn done(self, span: Span) -> Expr {
        let last = ex(ExprKind::Str(self.text.clone()), span);
        if self.pieces.is_empty() {
            return last;
        }
        let mut all = self.pieces;
        if !self.text.is_empty() {
            all.push(last);
        }
        let all = ex(ExprKind::List(all), span);
        q("browser.g_shaped(ayu_hole(0))", &[&all])
    }
}

fn values_of(steps: Vec<Expr>, span: Span) -> Expr {
    q(
        "var ayu_acc = \"\"\nayu_hole(0)\nayu_acc",
        &[&block(steps, span)],
    )
}

fn block(stmts: Vec<Expr>, span: Span) -> Expr {
    let stmts = stmts.into_iter().map(Stmt::Expr).collect();
    ex(
        ExprKind::Block(Block {
            stmts,
            tail: None,
            span,
        }),
        span,
    )
}

fn as_block(e: Expr) -> Block {
    let span = e.span;
    Block {
        stmts: Vec::new(),
        tail: Some(Box::new(e)),
        span,
    }
}

/// `e`, said to be of the type `t`.
fn of_type(e: Expr, t: TypeExpr) -> Expr {
    let mut out = q("let ayu_v = ayu_hole(0)\nayu_v", &[&e]);
    out.span = e.span;
    out.walk_mut(&mut |x| {
        if let ExprKind::Block(b) = &mut x.kind {
            for s in &mut b.stmts {
                if let Stmt::Let { name, ty, .. } = s
                    && name == "ayu_v"
                    && ty.is_none()
                {
                    *ty = Some(t.clone());
                }
            }
        }
    });
    out
}

/// `Html[M]`.
fn is_page(t: &TypeExpr) -> bool {
    matches!(t, TypeExpr::Named(n, args, _) if n == "std/html.Html" && args.len() == 1)
}

fn slot(t: &TypeExpr) -> bool {
    matches!(t, TypeExpr::Fn { ret: Some(r), .. } if is_page(r))
}

fn named(n: &str, span: Span) -> TypeExpr {
    TypeExpr::Named(n.into(), Vec::new(), span)
}

fn strings(span: Span) -> TypeExpr {
    TypeExpr::Named("Array".into(), vec![named("String", span)], span)
}

fn dom(span: Span) -> Vec<(String, Span)> {
    vec![("Dom".to_string(), span)]
}

/// The names `p` binds.
fn bound(p: &Pattern, out: &mut HashSet<String>) {
    match &p.kind {
        PatternKind::Bind(n) => {
            out.insert(n.clone());
        }
        PatternKind::Ctor(_, ps) => ps.iter().for_each(|p| bound(p, out)),
        PatternKind::Struct(_, fs) => fs.iter().for_each(|(_, p, _)| bound(p, out)),
        PatternKind::Seq(s) => {
            s.front.iter().chain(&s.back).for_each(|p| bound(p, out));
            if let Some(Some(n)) = &s.rest {
                out.insert(n.clone());
            }
        }
        PatternKind::Labelled(_, p) => bound(p, out),
        _ => {}
    }
}

fn irrefutable(p: &Pattern) -> bool {
    match &p.kind {
        PatternKind::Wild | PatternKind::Bind(_) => true,
        PatternKind::Ctor(c, ps) => c.starts_with("Tuple") && ps.iter().all(irrefutable),
        PatternKind::Struct(_, fs) => fs.iter().all(|(_, p, _)| irrefutable(p)),
        _ => false,
    }
}

/// Every name bound inside `e`.
fn locals(e: &Expr, out: &mut HashSet<String>) {
    e.clone().walk_mut(&mut |x| match &x.kind {
        ExprKind::Lambda { params, .. } => out.extend(params.iter().map(|p| p.0.clone())),
        ExprKind::Match(_, arms) => arms.iter().for_each(|a| bound(&a.pat, out)),
        ExprKind::Block(b) => names_of(b, out),
        ExprKind::If(_, b, _) | ExprKind::While(_, _, b) => names_of(b, out),
        ExprKind::For(p, _, b) => {
            bound(p, out);
            names_of(b, out);
        }
        _ => {}
    });
}

fn names_of(b: &Block, out: &mut HashSet<String>) {
    for s in &b.stmts {
        if let Stmt::Let { name, .. } = s {
            out.insert(name.clone());
        }
    }
}

/// The name of `n`'s value in the new page, where `n` is the old page's.
fn new_name(n: &str) -> String {
    format!("{n}~new")
}

fn renamed_pattern(p: &mut Pattern) {
    match &mut p.kind {
        PatternKind::Bind(n) => *n = new_name(n),
        PatternKind::Ctor(_, ps) => ps.iter_mut().for_each(renamed_pattern),
        PatternKind::Struct(_, fs) => fs.iter_mut().for_each(|(_, p, _)| renamed_pattern(p)),
        PatternKind::Seq(s) => {
            s.front
                .iter_mut()
                .chain(&mut s.back)
                .for_each(renamed_pattern);
            if let Some(Some(n)) = &mut s.rest {
                *n = new_name(n);
            }
        }
        PatternKind::Labelled(_, p) => renamed_pattern(p),
        _ => {}
    }
}

fn renamed_block(b: &mut Block) {
    for s in &mut b.stmts {
        if let Stmt::Let { name, .. } = s {
            *name = new_name(name);
        }
    }
}

/// Where a page is drawn: its address so far, its key, and what it is child
/// `i` of.
#[derive(Clone)]
struct Place {
    at: Expr,
    key: Expr,
    parent: Expr,
    index: Expr,
}

struct Gen<'a> {
    pages: &'a Pages,
    /// The names bound in the function: those renamed for the new page.
    names: HashSet<String>,
    /// The function's parameters that give pages.
    slots: HashSet<String>,
    /// What the function returns, for pages drawn from their value.
    ret: TypeExpr,
    sites: usize,
    depth: usize,
    /// The `match`es and `if`s read so far: each one's code names its own
    /// choice by its number (`ayu_arm{n}`), as one may be inside another.
    choices: usize,
    /// Whether a part other than the page's own keeps lets: those of the
    /// elements a loop loses are dropped.
    drops: bool,
    /// The function's body, for what its `let`s are.
    body: Expr,
    /// The functions of this page's own around what is read, each given to a
    /// part: what the part gives it, what it gives, and all that part is given.
    given: Vec<(Vec<Taken>, Expr, Vec<Expr>)>,
}

/// A page's expression, read once and written three ways.
// (Made once a build and read three times: not worth boxing.)
#[allow(clippy::large_enum_variant)]
enum Node {
    Element {
        site: usize,
        tag: String,
        statics: Vec<(String, String)>,
        events: Vec<(String, Expr)>,
        attrs: Vec<Expr>,
        kids: Kids,
    },
    /// Nothing: an empty text holds its place.
    Nothing,
    /// The last is the number of the choice it makes (see `Gen::choices`).
    Match(Expr, Vec<(Pattern, Option<Expr>, Node)>, Span, usize),
    If(Expr, Box<Node>, Box<Node>, Span, usize),
    Lets(Vec<Stmt>, Box<Node>, Span),
    /// A call of a page's function: what it is called on, its arguments.
    Call {
        site: usize,
        call: Expr,
        args: Vec<Given>,
        /// In a hole of markup, where a part is placed.
        hole: bool,
    },
    /// Drawn from its value.
    Tree(usize, Expr),
    Text(String),
    /// `${x}`, and whether it is always text.
    Hole(usize, Expr, bool),
}

// (Made once a build and read three times: not worth boxing.)
#[allow(clippy::large_enum_variant)]
enum Kids {
    Some(Vec<Node>),
    Loop {
        site: usize,
        list: Expr,
        name: String,
        /// `match` on the parameter, where the loop takes it apart.
        taken: Option<Pattern>,
        key: Option<Expr>,
        row: Box<Node>,
        span: Span,
    },
}

/// A parameter of a function written in a page.
type Taken = (String, Option<TypeExpr>, Span);

/// An argument of a page's function.
// (Made once a build and read three times: not worth boxing.)
#[allow(clippy::large_enum_variant)]
enum Given {
    Value(Expr),
    /// `fn(x) { page }`, and the number of its own address.
    Page(Vec<Taken>, Node, usize, Span),
    /// `<Fold>...</Fold>`: markup of this page's own that the part, the last,
    /// shows in its place ([`slotted`]), for what it gives where that is a
    /// function (`<Search>${fn(u) { ... }}</Search>`).
    Content(Vec<Taken>, Node, usize, Span, Expr),
    /// A parameter that gives a page, handed on.
    Slot(String, Span),
}

/// What is between a part's tags where it takes several (`src/tags.rs`).
const PLACES: &str = "std/html.places";

const EVENTS: [(&str, &str); 7] = [
    ("std/html.OnInput", "input"),
    ("std/html.on_typed", "input"),
    // (`ayu:mount=${draw}`: the element says when it is shown.)
    (crate::js::DRAWN, "ayu:heard"),
    ("std/html.OnCheck", "change"),
    ("std/html.OnFile", "change:files"),
    ("std/html.on_keydown", "keydown"),
    ("std/html.on_form", "submit"),
];

/// Whether `e` is what markup hears an event by, of a kind that is said there
/// (`onclick=${x}`), so only what it gives can differ.
fn is_event(e: &Expr) -> bool {
    let (ExprKind::Ctor(c, xs) | ExprKind::Call(c, xs)) = &e.kind else {
        return false;
    };
    match c.as_str() {
        "std/html.On" | "std/html.on_key_event" | "std/html.on_pointer_event" => {
            matches!(xs.first().map(|x| &x.kind), Some(ExprKind::Str(_)))
        }
        _ => EVENTS.iter().any(|(n, _)| n == c),
    }
}

impl Gen<'_> {
    fn site(&mut self) -> usize {
        self.sites += 1;
        self.sites - 1
    }

    fn choice(&mut self) -> usize {
        self.choices += 1;
        self.choices - 1
    }

    /// For a call of a page's function, which of its arguments are pages:
    /// those written `fn(...) { ... }`, or a parameter that is one, where a
    /// function of the name takes one there.
    fn page_call(&self, e: &Expr) -> Option<Slots> {
        let (all, args) = match &e.kind {
            ExprKind::Call(n, args) if !self.names.contains(n) => (self.pages.fns.get(n)?, args),
            ExprKind::Method(_, m, args) => (self.pages.fns.get(&format!(".{m}"))?, args),
            _ => return None,
        };
        let fits: Vec<&Slots> = all.iter().filter(|s| s.len() == args.len()).collect();
        if fits.is_empty() {
            return None;
        }
        Some(
            args.iter()
                .enumerate()
                .map(|(i, a)| {
                    // Where every page of this name and arity takes a page,
                    // so does this call, however the page is given (one not
                    // written there is refused by `read`). Where some do and
                    // some do not, a page written there, or given on, says
                    // which.
                    fits.iter().all(|s| s[i]) || fits.iter().any(|s| s[i]) && self.gives_a_page(a)
                })
                .collect(),
        )
    }

    /// Whether `e` gives a function that gives a page: one written there,
    /// one given on, or one of those chosen by an `if`, a `match` or a block.
    fn gives_a_page(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Lambda { .. } => true,
            ExprKind::Call(n, _) if n == crate::tags::CONTENT => true,
            ExprKind::Var(n) => self.slots.contains(n),
            ExprKind::Block(b) => b.tail.as_ref().is_some_and(|t| self.gives_a_page(t)),
            ExprKind::If(_, then, other) => {
                then.tail.as_ref().is_some_and(|t| self.gives_a_page(t))
                    || other.as_ref().is_some_and(|o| self.gives_a_page(o))
            }
            ExprKind::Match(_, arms) => arms.iter().any(|a| self.gives_a_page(&a.body)),
            _ => false,
        }
    }

    fn read(&mut self, e: &Expr, hole: bool) -> Res<Node> {
        let e = plain(e);
        if let Some(m) = as_markup(e) {
            return self.element(&m);
        }
        match &e.kind {
            ExprKind::Match(on, arms) => {
                let id = self.choice();
                let arms = arms
                    .iter()
                    .map(|a| Ok((a.pat.clone(), a.guard.clone(), self.read(&a.body, false)?)))
                    .collect::<Res<_>>()?;
                return Ok(Node::Match((**on).clone(), arms, e.span, id));
            }
            ExprKind::If(c, then, Some(other)) => {
                let id = self.choice();
                let then = ex(ExprKind::Block(then.clone()), e.span);
                let (a, b) = (self.read(&then, false)?, self.read(other, false)?);
                return Ok(Node::If(
                    (**c).clone(),
                    Box::new(a),
                    Box::new(b),
                    e.span,
                    id,
                ));
            }
            ExprKind::Block(b)
                if b.tail.is_some()
                    && b.stmts
                        .iter()
                        .all(|s| matches!(s, Stmt::Let { mutable: false, .. })) =>
            {
                let inner = self.read(b.tail.as_ref().expect("a tail"), false)?;
                return Ok(Node::Lets(b.stmts.clone(), Box::new(inner), e.span));
            }
            ExprKind::Call(n, args) if self.slots.contains(n) => {
                let args = args.iter().cloned().map(Given::Value).collect();
                return Ok(Node::Call {
                    site: self.site(),
                    call: e.clone(),
                    args,
                    hole,
                });
            }
            _ => {}
        }
        if let Some(slots) = self.page_call(e) {
            let args = match &e.kind {
                ExprKind::Call(_, a) | ExprKind::Method(_, _, a) => a.clone(),
                _ => unreachable!("a call"),
            };
            let site = self.site();
            let mut given = Vec::new();
            let beside = args.clone();
            for (a, s) in args.into_iter().zip(slots) {
                given.push(match (&a.kind, s) {
                    (_, false) => Given::Value(self.given_value(a, &beside)),
                    // (Markup of this page's, for what the part gives it.)
                    (ExprKind::Lambda { params, body, .. }, true)
                        if let ExprKind::Call(n, xs) = &body.kind
                            && n == crate::tags::CONTENT =>
                    {
                        self.depth += 1;
                        let d = self.depth;
                        let own = (params.clone(), xs[0].clone(), beside.clone());
                        self.given.push(own);
                        let node = self.content(&xs[0]);
                        self.given.pop();
                        Given::Content(params.clone(), node?, d, a.span, xs[2].clone())
                    }
                    (ExprKind::Lambda { params, body, .. }, true) => {
                        self.depth += 1;
                        let d = self.depth;
                        let body = without_returns(body, &self.ret);
                        Given::Page(params.clone(), self.read(&body, false)?, d, a.span)
                    }
                    (ExprKind::Var(n), true) if self.slots.contains(n) => {
                        Given::Slot(n.clone(), a.span)
                    }
                    (ExprKind::Call(n, xs), true) if n == crate::tags::CONTENT => {
                        self.depth += 1;
                        let d = self.depth;
                        let node = if matches!(xs[1].kind, ExprKind::Bool(true)) {
                            self.content(&xs[0])?
                        } else {
                            self.inside(&xs[0])?
                        };
                        Given::Content(Vec::new(), node, d, a.span, xs[2].clone())
                    }
                    _ => return Err("a function that gives a page, worked out".into()),
                });
            }
            return Ok(Node::Call {
                site,
                call: e.clone(),
                args: given,
                hole,
            });
        }
        self.tree(e)
    }

    fn uses_slot(&self, e: &Expr) -> bool {
        let mut uses = false;
        e.clone().walk_mut(&mut |x| {
            uses |= matches!(&x.kind, ExprKind::Var(n) | ExprKind::Call(n, _) if self.slots.contains(n));
        });
        uses
    }

    /// Whether a page this function is given is used in `n` elsewhere than
    /// where a page is shown: in a `let`, or given to a function as a value.
    /// (A tree is refused as it is read.)
    fn loose_slot(&self, n: &Node) -> bool {
        let lets = |lets: &[Stmt]| {
            lets.iter()
                .any(|s| matches!(s, Stmt::Let { value, .. } if self.uses_slot(value)))
        };
        match n {
            Node::Element {
                events,
                attrs,
                kids,
                ..
            } => {
                attrs.iter().any(|a| self.uses_slot(a))
                    || events.iter().any(|(_, e)| self.uses_slot(e))
                    || match kids {
                        Kids::Some(ks) => ks.iter().any(|k| self.loose_slot(k)),
                        Kids::Loop { list, key, row, .. } => {
                            self.uses_slot(list)
                                || key.as_ref().is_some_and(|k| self.uses_slot(k))
                                || self.loose_slot(row)
                        }
                    }
            }
            Node::Match(on, arms, _, _) => {
                self.uses_slot(on)
                    || arms.iter().any(|(_, guard, n)| {
                        guard.as_ref().is_some_and(|g| self.uses_slot(g)) || self.loose_slot(n)
                    })
            }
            Node::If(c, a, b, _, _) => {
                self.uses_slot(c) || self.loose_slot(a) || self.loose_slot(b)
            }
            Node::Lets(all, n, _) => lets(all) || self.loose_slot(n),
            Node::Call { call, args, .. } => {
                matches!(&call.kind, ExprKind::Method(obj, _, _) if self.uses_slot(obj))
                    || args.iter().any(|a| match a {
                        Given::Value(e) => self.uses_slot(e),
                        Given::Page(_, n, _, _) | Given::Content(_, n, ..) => self.loose_slot(n),
                        Given::Slot(..) => false,
                    })
            }
            Node::Hole(_, e, _) | Node::Tree(_, e) => self.uses_slot(e),
            Node::Nothing | Node::Text(_) => false,
        }
    }

    /// What is between a part's tags, one element or one text.
    fn content(&mut self, x: &Expr) -> Res<Node> {
        let mut x = plain(x);
        // (A function called there, for its early `return`.)
        let whole;
        if let ExprKind::Apply(f, args) = &x.kind
            && args.is_empty()
            && let ExprKind::Lambda {
                params,
                ret: None,
                effects,
                body,
            } = &f.kind
            && params.is_empty()
            && effects.is_empty()
        {
            whole = without_returns(body, &self.ret);
            x = plain(&whole);
        }
        match &x.kind {
            ExprKind::Match(on, arms) => {
                let id = self.choice();
                let arms = arms
                    .iter()
                    .map(|a| Ok((a.pat.clone(), a.guard.clone(), self.content(&a.body)?)))
                    .collect::<Res<_>>()?;
                return Ok(Node::Match((**on).clone(), arms, x.span, id));
            }
            ExprKind::If(c, then, Some(other)) => {
                let id = self.choice();
                let then = ex(ExprKind::Block(then.clone()), x.span);
                let (a, b) = (self.content(&then)?, self.content(other)?);
                let (a, b) = (Box::new(a), Box::new(b));
                return Ok(Node::If((**c).clone(), a, b, x.span, id));
            }
            ExprKind::Block(b)
                if let Some(tail) = &b.tail
                    && b.stmts
                        .iter()
                        .all(|s| matches!(s, Stmt::Let { mutable: false, .. })) =>
            {
                let inner = Box::new(self.content(tail)?);
                return Ok(Node::Lets(b.stmts.clone(), inner, x.span));
            }
            _ => {}
        }
        let nodes = ExprKind::Call("std/html.nodes".into(), vec![x.clone()]);
        let part = match &x.kind {
            ExprKind::Ctor(c, _) if c == "std/html.Text" => ExprKind::List(vec![x.clone()]),
            _ if as_markup(x).is_some() => ExprKind::List(vec![x.clone()]),
            _ => nodes,
        };
        match self.part(&ex(part, x.span))? {
            // (One that may be a text or a page is patched by its element,
            // and this has none.)
            Some(Node::Hole(_, _, false)) | None => {
                let mut shown = x.clone();
                crate::typeck::place_given(&mut shown);
                let nodes = ExprKind::Call("std/html.nodes".into(), vec![shown]);
                let first = ExprKind::Call("std/html.first_of".into(), vec![ex(nodes, x.span)]);
                self.tree(&ex(first, x.span))
            }
            Some(n) => Ok(n),
        }
    }

    /// What is between a part's tags, one after another: the children of an
    /// element that the part draws, so one of no name here.
    fn inside(&mut self, x: &Expr) -> Res<Node> {
        let parts = match &x.kind {
            ExprKind::Call(c, xs) if c == PLACES => match &xs[0].kind {
                ExprKind::List(ps) => ps.clone(),
                _ => return Err("what is in a part is worked out".into()),
            },
            _ => vec![ex(
                ExprKind::Call("std/html.nodes".into(), vec![x.clone()]),
                x.span,
            )],
        };
        let site = self.site();
        let mut kids = None;
        if let [only] = parts.as_slice()
            && let ExprKind::Call(c, xs) = &only.kind
            && c == "std/html.each"
            && xs.len() == 2
        {
            let before = self.sites;
            kids = self.each(&xs[0], &xs[1])?;
            if kids.is_none() {
                self.sites = before;
            }
        }
        let kids = match kids {
            Some(k) => k,
            None => {
                let mut kids = Vec::new();
                for p in &parts {
                    let before = self.sites;
                    kids.push(match self.part(p)? {
                        Some(n) => n,
                        // (Compared with those before it, one by one.)
                        None => {
                            self.sites = before;
                            self.tree(p)?;
                            Node::Hole(self.site(), self.drawn(p), false)
                        }
                    });
                }
                Kids::Some(kids)
            }
        };
        Ok(Node::Element {
            site,
            tag: String::new(),
            statics: Vec::new(),
            events: Vec::new(),
            attrs: Vec::new(),
            kids,
        })
    }

    fn tree(&mut self, e: &Expr) -> Res<Node> {
        if self.uses_slot(e) {
            return Err("a function that gives a page, used in a page drawn from its value".into());
        }
        Ok(Node::Tree(self.site(), self.drawn(e)))
    }

    /// `a`, one of `beside`, all that a part is given, which takes it as a
    /// value: as [`Gen::drawn`], where it is markup of this page's.
    fn given_value(&mut self, a: Expr, beside: &[Expr]) -> Expr {
        let span = a.span;
        let kind = match a.kind {
            ExprKind::Labelled(l, x) => {
                ExprKind::Labelled(l, Box::new(self.given_value(*x, beside)))
            }
            ExprKind::Lambda {
                params,
                ret,
                effects,
                body,
            } if matches!(&body.kind, ExprKind::Call(n, _) if n == crate::tags::CONTENT) => {
                let own = (params.clone(), (*body).clone(), beside.to_vec());
                self.given.push(own);
                let body = Box::new(self.given_value(*body, beside));
                self.given.pop();
                ExprKind::Lambda {
                    params,
                    ret,
                    effects,
                    body,
                }
            }
            ExprKind::Call(n, mut xs) if n == crate::tags::CONTENT && !self.given.is_empty() => {
                let mut x = xs[0].clone();
                crate::typeck::place_tails(&mut x);
                crate::typeck::place_given(&mut x);
                if self.places(&x) {
                    xs[0] = self.drawn(&x);
                }
                ExprKind::Call(n, xs)
            }
            kind => kind,
        };
        ex(kind, span)
    }

    /// `e`, drawn from its value, for code that does not have this page's
    /// `let`s and functions around it: where a part placed in it is put back.
    fn drawn(&self, e: &Expr) -> Expr {
        let mut e = crate::rows::traced(e, &self.body);
        if self.places(&e) {
            for (params, x, args) in self.given.iter().rev() {
                e = crate::typeck::given_in(e, params, x, args, &self.body, Vec::new());
            }
        }
        e
    }

    /// `name="text"`, an event and its name, or an attribute worked out.
    fn element(&mut self, e: &Expr) -> Res<Node> {
        let before = self.sites;
        match self.element_in(e)? {
            Some(n) => Ok(n),
            None => {
                self.sites = before;
                self.tree(e)
            }
        }
    }

    fn element_in(&mut self, e: &Expr) -> Res<Option<Node>> {
        let ExprKind::Call(_, args) = &e.kind else {
            unreachable!("markup")
        };
        if args.len() != 3 {
            return Ok(None);
        }
        let (ExprKind::Str(tag), ExprKind::List(list), ExprKind::List(parts)) =
            (&args[0].kind, &args[1].kind, &args[2].kind)
        else {
            return Ok(None);
        };
        let site = self.site();
        let (mut statics, mut events, mut attrs) = (Vec::new(), Vec::new(), Vec::new());
        for a in list {
            if let ExprKind::Ctor(some, inner) = &a.kind
                && some == "Some"
                && let Some(x) = inner.first()
            {
                match &x.kind {
                    ExprKind::Ctor(c, v) if c == "std/html.Prop" => {
                        if let [ExprKind::Str(n), ExprKind::Str(t)] = [&v[0].kind, &v[1].kind] {
                            statics.push((n.clone(), t.clone()));
                            continue;
                        }
                    }
                    ExprKind::Ctor(c, v) if c == "std/html.On" => {
                        let ExprKind::Str(ev) = &v[0].kind else {
                            return Ok(None);
                        };
                        events.push((ev.clone(), a.clone()));
                        continue;
                    }
                    ExprKind::Call(c, v)
                        if c == "std/html.on_key_event" || c == "std/html.on_pointer_event" =>
                    {
                        let ExprKind::Str(ev) = &v[0].kind else {
                            return Ok(None);
                        };
                        events.push((format!("{ev}:event"), a.clone()));
                        continue;
                    }
                    ExprKind::Ctor(c, _) | ExprKind::Call(c, _) => {
                        if let Some((_, ev)) = EVENTS.iter().find(|(n, _)| n == c) {
                            events.push((ev.to_string(), a.clone()));
                            continue;
                        }
                    }
                    _ => {}
                }
            }
            attrs.push(a.clone());
        }
        let kids = if let [only] = parts.as_slice()
            && let ExprKind::Call(c, xs) = &only.kind
            && c == "std/html.each"
            && xs.len() == 2
        {
            match self.each(&xs[0], &xs[1])? {
                Some(l) => l,
                None => return Ok(None),
            }
        } else {
            let mut kids = Vec::new();
            for p in parts {
                match self.part(p)? {
                    Some(n) => kids.push(n),
                    None => return Ok(None),
                }
            }
            Kids::Some(kids)
        };
        Ok(Some(Node::Element {
            site,
            tag: tag.clone(),
            statics,
            events,
            attrs,
            kids,
        }))
    }

    /// A part of an element that is one node, or none of these.
    fn part(&mut self, p: &Expr) -> Res<Option<Node>> {
        let p = plain(p);
        Ok(Some(match &p.kind {
            ExprKind::List(xs) if xs.is_empty() => Node::Nothing,
            ExprKind::List(xs) if xs.len() == 1 => match &xs[0].kind {
                ExprKind::Ctor(c, t) if c == "std/html.Text" => match &t[0].kind {
                    ExprKind::Str(t) => Node::Text(t.clone()),
                    _ => Node::Hole(self.site(), t[0].clone(), true),
                },
                _ => self.read(&xs[0], false)?,
            },
            ExprKind::Call(c, xs) if c == "std/html.children" && xs.len() == 1 => match &xs[0].kind
            {
                ExprKind::List(ps) if ps.is_empty() => Node::Nothing,
                ExprKind::List(ps) if ps.len() == 1 => return self.part(&ps[0]),
                _ => return Ok(None),
            },
            // (What a page listens to is always one element.)
            // (A call that is given too few is refused by the type checker.)
            ExprKind::Call(c, xs) if c == "std/html.nodes" && xs.is_empty() => return Ok(None),
            ExprKind::Call(c, xs) if c == "std/html.nodes" && crate::typeck::listens(&xs[0]) => {
                let e = ex(ExprKind::Call(LISTENER.into(), vec![xs[0].clone()]), p.span);
                Node::Tree(self.site(), e)
            }
            ExprKind::Call(c, xs) if c == "std/html.nodes" => {
                if self.page_call(&xs[0]).is_some()
                    || matches!(&xs[0].kind, ExprKind::Call(n, _) if self.slots.contains(n))
                {
                    self.read(&xs[0], true)?
                } else {
                    let text = always_text(&xs[0]);
                    if !text {
                        self.tree(&xs[0])?;
                    }
                    Node::Hole(self.site(), self.drawn(&xs[0]), text)
                }
            }
            ExprKind::Match(on, arms) => {
                let id = self.choice();
                let mut out = Vec::new();
                for a in arms {
                    let Some(n) = self.part(&a.body)? else {
                        return Ok(None);
                    };
                    out.push((a.pat.clone(), a.guard.clone(), n));
                }
                Node::Match((**on).clone(), out, p.span, id)
            }
            ExprKind::If(c, then, Some(other)) => {
                let id = self.choice();
                let then = ex(ExprKind::Block(then.clone()), p.span);
                let (Some(a), Some(b)) = (self.part(&then)?, self.part(other)?) else {
                    return Ok(None);
                };
                Node::If((**c).clone(), Box::new(a), Box::new(b), p.span, id)
            }
            _ => return Ok(None),
        }))
    }

    fn each(&mut self, list: &Expr, lambda: &Expr) -> Res<Option<Kids>> {
        let ExprKind::Lambda { params, body, .. } = &lambda.kind else {
            return Ok(None);
        };
        let mut body = plain(body);
        let name = params[0].0.clone();
        let mut taken = None;
        if let ExprKind::Match(on, arms) = &body.kind
            && matches!(&on.kind, ExprKind::Var(v) if *v == name)
            && arms.len() == 1
        {
            taken = Some(arms[0].pat.clone());
            body = plain(&arms[0].body);
        }
        let mut key = None;
        if let ExprKind::Call(c, xs) = &body.kind
            && c == "std/html.keyed"
        {
            key = Some(xs[0].clone());
            body = plain(&xs[1]);
        }
        let site = self.site();
        let Some(row) = self.part(body)? else {
            return Ok(None);
        };
        if !matches!(row, Node::Element { .. } | Node::Call { .. }) {
            return Ok(None);
        }
        Ok(Some(Kids::Loop {
            site,
            list: list.clone(),
            name,
            taken,
            key,
            row: Box::new(row),
            span: lambda.span,
        }))
    }

    // ---- the new page's names

    fn renewed(&self, e: &Expr) -> Expr {
        let mut e = e.clone();
        e.walk_mut(&mut |x| match &mut x.kind {
            ExprKind::Var(n) | ExprKind::Call(n, _) | ExprKind::Assign(n, _)
                if self.names.contains(n) =>
            {
                *n = new_name(n)
            }
            ExprKind::Lambda { params, .. } => {
                params.iter_mut().for_each(|p| p.0 = new_name(&p.0));
            }
            ExprKind::Match(_, arms) => arms.iter_mut().for_each(|a| renamed_pattern(&mut a.pat)),
            ExprKind::Block(b) | ExprKind::If(_, b, _) | ExprKind::While(_, _, b) => {
                renamed_block(b)
            }
            ExprKind::For(p, _, b) => {
                renamed_pattern(p);
                renamed_block(b);
            }
            _ => {}
        });
        e
    }

    fn new_if(&self, e: &Expr, new: bool) -> Expr {
        if new { self.renewed(e) } else { e.clone() }
    }

    // ---- what a page reads

    /// The values read in `e`, as variables and fields of them.
    fn paths(&self, e: &Expr, inner: &HashSet<String>, out: &mut BTreeMap<String, Expr>) {
        let e = unkeyed(e);
        // (What an event gives is worked out when it happens, by `said`: it
        // changes nothing of what is shown.)
        if matches!(&e.kind, ExprKind::Call(n, _) if n == crate::tags::TELL) || is_event(e) {
            return;
        }
        let mut root = e;
        let mut text = String::new();
        while let ExprKind::Field(x, f) = &root.kind {
            text = format!(".{f}{text}");
            root = x;
        }
        if let ExprKind::Var(v) = &root.kind {
            if self.names.contains(v) && !inner.contains(v) && !self.slots.contains(v) {
                out.insert(format!("{v}{text}"), e.clone());
            }
            return;
        }
        if let ExprKind::Call(v, _) = &e.kind
            && self.names.contains(v)
            && !inner.contains(v)
            && !self.slots.contains(v)
        {
            out.insert(v.clone(), ex(ExprKind::Var(v.clone()), e.span));
        }
        // (What a closure, an arm or a block binds is its own.)
        match &e.kind {
            ExprKind::Lambda { params, body, .. } => {
                let mut inner = inner.clone();
                inner.extend(params.iter().map(|p| p.0.clone()));
                self.paths(body, &inner, out);
            }
            ExprKind::Match(on, arms) => {
                self.paths(on, inner, out);
                for a in arms {
                    let mut inner = inner.clone();
                    bound(&a.pat, &mut inner);
                    a.guard.iter().for_each(|g| self.paths(g, &inner, out));
                    self.paths(&a.body, &inner, out);
                }
            }
            ExprKind::Block(b) => {
                let mut inner = inner.clone();
                for st in &b.stmts {
                    match st {
                        Stmt::Let { name, value, .. } => {
                            self.paths(value, &inner, out);
                            inner.insert(name.clone());
                        }
                        Stmt::Expr(x) => self.paths(x, &inner, out),
                    }
                }
                b.tail.iter().for_each(|t| self.paths(t, &inner, out));
            }
            ExprKind::For(n, list, b) => {
                self.paths(list, inner, out);
                let mut inner = inner.clone();
                bound(n, &mut inner);
                let body = ex(ExprKind::Block(b.clone()), e.span);
                self.paths(&body, &inner, out);
            }
            _ => {
                for c in crate::updates::children(e) {
                    self.paths(c, inner, out);
                }
            }
        }
    }

    fn node_paths(&self, n: &Node, inner: &HashSet<String>, out: &mut BTreeMap<String, Expr>) {
        match n {
            Node::Element { attrs, kids, .. } => {
                attrs.iter().for_each(|a| self.paths(a, inner, out));
                match kids {
                    Kids::Some(ks) => ks.iter().for_each(|k| self.node_paths(k, inner, out)),
                    Kids::Loop {
                        list,
                        name,
                        taken,
                        key,
                        row,
                        ..
                    } => {
                        self.paths(list, inner, out);
                        let mut inner = inner.clone();
                        inner.insert(name.clone());
                        taken.iter().for_each(|p| bound(p, &mut inner));
                        key.iter().for_each(|k| self.paths(k, &inner, out));
                        self.node_paths(row, &inner, out);
                    }
                }
            }
            Node::Nothing | Node::Text(_) => {}
            Node::Match(on, arms, _, _) => {
                self.paths(on, inner, out);
                for (p, g, n) in arms {
                    let mut inner = inner.clone();
                    bound(p, &mut inner);
                    g.iter().for_each(|g| self.paths(g, &inner, out));
                    self.node_paths(n, &inner, out);
                }
            }
            Node::If(c, a, b, _, _) => {
                self.paths(c, inner, out);
                self.node_paths(a, inner, out);
                self.node_paths(b, inner, out);
            }
            Node::Lets(lets, n, _) => {
                let mut inner = inner.clone();
                for s in lets {
                    if let Stmt::Let { name, value, .. } = s {
                        self.paths(value, &inner, out);
                        inner.insert(name.clone());
                    }
                }
                self.node_paths(n, &inner, out);
            }
            Node::Call { call, args, .. } => {
                if let ExprKind::Method(obj, _, _) = &call.kind {
                    self.paths(obj, inner, out);
                }
                for a in args {
                    match a {
                        Given::Value(e) => self.paths(e, inner, out),
                        Given::Page(params, n, ..) | Given::Content(params, n, ..) => {
                            let mut inner = inner.clone();
                            inner.extend(params.iter().map(|p| p.0.clone()));
                            self.node_paths(n, &inner, out);
                        }
                        Given::Slot(..) => {}
                    }
                }
            }
            Node::Tree(_, e) | Node::Hole(_, e, _) => self.paths(e, inner, out),
        }
    }

    /// Whether what `paths` names is the same in both pages.
    fn same(&self, paths: &BTreeMap<String, Expr>, span: Span) -> Expr {
        let mut all = ex(ExprKind::Bool(true), span);
        for (i, e) in paths.values().enumerate() {
            let one = ex(
                ExprKind::Call(
                    "std/browser.g_same".into(),
                    vec![e.clone(), self.renewed(e)],
                ),
                span,
            );
            all = if i == 0 {
                one
            } else {
                ex(
                    ExprKind::Binary(crate::ast::BinOp::And, Box::new(all), Box::new(one)),
                    span,
                )
            };
        }
        all
    }

    // ---- create

    /// The value of `e`, a page, where its type is said.
    fn typed(&self, e: &Expr) -> Expr {
        // (A listener's is the type checker's to say: see `typeck::listening`.)
        if matches!(&e.kind, ExprKind::Call(n, _) if n == LISTENER) {
            return e.clone();
        }
        // What a part placed in it gives back is put back in this page's
        // value, which the type checker does where a function gives a page
        // (`typeck::placed`); this one draws, so the page is one within it.
        if self.places(e) {
            let page = ExprKind::Lambda {
                params: Vec::new(),
                ret: Some(self.ret.clone()),
                effects: Vec::new(),
                body: Box::new(e.clone()),
            };
            let mut out = q(
                "let ayu_page = ayu_hole(0)\nayu_page()",
                &[&ex(page, e.span)],
            );
            out.span = e.span;
            return out;
        }
        of_type(e.clone(), self.ret.clone())
    }

    /// Whether a part's page is placed in `e`, markup drawn from its value.
    fn places(&self, e: &Expr) -> bool {
        let mut found = false;
        e.clone().walk_mut(&mut |x| {
            found |= matches!(&x.kind, ExprKind::Call(n, xs)
                if (n == "std/html.nodes" || n == crate::typeck::PLACED) && !xs.is_empty()
                    && matches!(xs[0].kind, ExprKind::Method(..)) && self.page_call(&xs[0]).is_some());
        });
        found
    }

    /// `a`, an argument of a page; where it is what the part tells its holder,
    /// one that hears nothing, and where it is what the holder puts in the
    /// part, that as it is drawn.
    fn unheard(&self, a: Expr) -> Expr {
        let span = a.span;
        match a.kind {
            ExprKind::Labelled(l, x) => {
                let x = Box::new(self.unheard(*x));
                ex(ExprKind::Labelled(l, x), span)
            }
            ExprKind::Call(n, mut xs) if n == crate::tags::TELL => xs.remove(1),
            ExprKind::Lambda {
                params,
                ret,
                effects,
                body,
            } if matches!(&body.kind, ExprKind::Call(n, _) if n == crate::tags::CONTENT) => {
                let body = Box::new(self.unheard(*body));
                let lambda = ExprKind::Lambda {
                    params,
                    ret,
                    effects,
                    body,
                };
                ex(lambda, span)
            }
            ExprKind::Call(n, mut xs) if n == crate::tags::CONTENT => {
                // (In an element of the page's type, given by a function that
                // says so: there the type checker places the parts in it.)
                let call = |n: &str, xs| ex(ExprKind::Call(n.into(), xs), span);
                let nodes = call("std/html.nodes", vec![xs.remove(0)]);
                let tag = ex(ExprKind::Str(String::new()), span);
                let none = ex(ExprKind::List(Vec::new()), span);
                let whole = ExprKind::Lambda {
                    params: Vec::new(),
                    ret: Some(self.ret.clone()),
                    effects: Vec::new(),
                    body: Box::new(ex(
                        ExprKind::Ctor("std/html.Element".into(), vec![tag, none, nodes]),
                        span,
                    )),
                };
                let drawn = ex(ExprKind::Apply(Box::new(ex(whole, span)), Vec::new()), span);
                let made = call("std/html.held", vec![drawn]);
                let by = still(&xs[0]);
                ex(ExprKind::Call(by.into(), vec![xs.remove(1), made]), span)
            }
            kind => Expr { kind, span },
        }
    }

    /// The nodes of a hole, of any kind, where their type is said.
    fn nodes(&self, e: &Expr) -> Expr {
        let mut t = self.ret.clone();
        if let TypeExpr::Named(_, _, s) = &t {
            t = TypeExpr::Named("Array".into(), vec![t.clone()], *s);
        }
        let call = ex(
            ExprKind::Call("std/html.nodes".into(), vec![e.clone()]),
            e.span,
        );
        of_type(call, t)
    }

    /// A call of the function beside a page's, `name`, with `args`.
    fn beside(&self, call: &Expr, name: &str, args: Vec<Expr>, new: bool) -> Expr {
        // Drawing a page tells its holder nothing, and shows no key.
        let draws = name != "said";
        let args = args
            .into_iter()
            .map(|a| if draws { self.unheard(a) } else { a })
            .collect();
        let kind = match &call.kind {
            ExprKind::Method(obj, m, _) => ExprKind::Method(
                Box::new(self.new_if(if draws { unkeyed(obj) } else { obj }, new)),
                format!("{m}__{name}"),
                args,
            ),
            ExprKind::Call(n, _) if self.slots.contains(n) => {
                // (The slot's own function for the new page draws it.)
                ExprKind::Call(
                    if name == "create" && new {
                        new_name(n)
                    } else {
                        n.clone()
                    },
                    args,
                )
            }
            ExprKind::Call(n, _) => ExprKind::Call(format!("{n}__{name}"), args),
            _ => unreachable!("a call"),
        };
        ex(kind, call.span)
    }

    /// The nodes of `e`, a hole among what is between a part's tags.
    fn several(&self, e: &Expr) -> Expr {
        let nodes = ex(
            ExprKind::Call("std/html.nodes".into(), vec![e.clone()]),
            e.span,
        );
        let all = ex(
            ExprKind::Ctor(
                "std/html.Element".into(),
                vec![
                    ex(ExprKind::Str(String::new()), e.span),
                    ex(ExprKind::List(Vec::new()), e.span),
                    nodes,
                ],
            ),
            e.span,
        );
        q("html.held(ayu_hole(0))", &[&self.typed(&all)])
    }

    fn create(&self, n: &Node, p: &Place, new: bool) -> Expr {
        match n {
            // (The part has opened the element, and closes it.)
            Node::Element {
                site,
                tag,
                kids: Kids::Some(kids),
                ..
            } if tag.is_empty() => {
                let mut out = Vec::new();
                for k in kids {
                    out.push(match k {
                        Node::Hole(s, e, false) => q(
                            &format!(
                                "browser.g_trees(ayu_hole(0), browser.g_join(ayu_hole(1), \"{s}\"))"
                            ),
                            &[&self.several(&self.new_if(e, new)), &p.at],
                        ),
                        _ => self.create(k, &self.child(p, *site, 0), new),
                    });
                }
                block(out, p.at.span)
            }
            Node::Element {
                site,
                tag,
                statics,
                events,
                attrs,
                kids,
            } => {
                let mut out = Vec::new();
                if !tag.is_empty() {
                    let named = self.is_named(n, p);
                    out.push(q(
                        &format!(
                            "let _ = browser.g_open({tag:?}, ayu_hole(0), \"{site}\", {named}, ayu_hole(1))\n()"
                        ),
                        &[&p.at, &p.key],
                    ));
                }
                for (n, v) in statics {
                    out.push(q(
                        &format!("dom_attr({n:?}, ayu_hole(0))"),
                        &[&ex(ExprKind::Str(v.clone()), p.at.span)],
                    ));
                }
                for (ev, _) in events {
                    out.push(q(&format!("dom_attr(\"ayu:on:{ev}\", \"\")"), &[]));
                }
                for a in attrs {
                    out.push(q("browser.g_prop(ayu_hole(0))", &[&self.new_if(a, new)]));
                }
                match kids {
                    Kids::Some(kids) => {
                        for k in kids {
                            out.push(self.create(k, &self.child(p, *site, 0), new));
                        }
                    }
                    Kids::Loop {
                        site,
                        list,
                        row,
                        span,
                        ..
                    } => {
                        let (key, draw) = (self.key_fn(kids, new), self.row_create(kids, row, new));
                        let (shape, values) = self.row_values(kids, row, new);
                        out.push(q(
                            &format!("browser.g_rows(ayu_hole(0), ayu_hole(1), ayu_hole(2), browser.g_join(ayu_hole(3), \"{site}\"), ayu_hole(4), ayu_hole(5))"),
                            &[&self.new_if(list, new), &key, &draw, &p.at, &shape, &values],
                        ));
                        let _ = span;
                    }
                }
                if !tag.is_empty() {
                    out.push(q("dom_close()", &[]));
                }
                block(out, p.at.span)
            }
            Node::Nothing => q("dom_text(\"\")", &[]),
            Node::Text(t) => q(
                "dom_text(ayu_hole(0))",
                &[&ex(ExprKind::Str(t.clone()), p.at.span)],
            ),
            Node::Hole(_, e, true) => q(
                "dom_text(browser.g_str(ayu_hole(0)))",
                &[&self.new_if(e, new)],
            ),
            Node::Hole(site, e, false) => {
                let e = self.new_if(e, new);
                q(
                    &format!(
                        "match html.text_of(ayu_hole(0)) {{\nSome(ayu_x) => dom_text(ayu_x)\nNone => browser.g_trees(ayu_hole(1), browser.g_join(ayu_hole(2), \"{site}\"))\n}}"
                    ),
                    &[&self.nodes(&e), &self.nodes(&e), &p.at],
                )
            }
            Node::Tree(site, e) => q(
                &format!(
                    "browser.g_tree(ayu_hole(0), browser.g_join(ayu_hole(1), \"{site}\"), ayu_hole(2))"
                ),
                &[&self.typed(&self.new_if(e, new)), &p.at, &p.key],
            ),
            Node::Match(on, arms, span, _) => {
                let arms = arms
                    .iter()
                    .map(|(pat, guard, n)| {
                        let mut pat = pat.clone();
                        if new {
                            renamed_pattern(&mut pat);
                        }
                        Arm {
                            pat,
                            guard: guard.as_ref().map(|g| self.new_if(g, new)),
                            body: self.create(n, p, new),
                            span: *span,
                        }
                    })
                    .collect();
                ex(ExprKind::Match(Box::new(self.new_if(on, new)), arms), *span)
            }
            Node::If(c, a, b, span, _) => ex(
                ExprKind::If(
                    Box::new(self.new_if(c, new)),
                    as_block(self.create(a, p, new)),
                    Some(Box::new(ex(
                        ExprKind::Block(as_block(self.create(b, p, new))),
                        *span,
                    ))),
                ),
                *span,
            ),
            Node::Lets(lets, n, span) => ex(
                ExprKind::Block(Block {
                    stmts: self.lets(lets, new),
                    tail: Some(Box::new(self.create(n, p, new))),
                    span: *span,
                }),
                *span,
            ),
            Node::Call {
                site, call, args, ..
            } => {
                let mut given = Vec::new();
                for a in args {
                    given.push(match a {
                        Given::Value(e) => self.new_if(e, new),
                        Given::Page(params, n, d, span) | Given::Content(params, n, d, span, _) => {
                            self.page_create(params, n, *d, *span, new)
                        }
                        Given::Slot(n, span) => ex(
                            ExprKind::Var(if new { new_name(n) } else { n.clone() }),
                            *span,
                        ),
                    });
                }
                given.push(self.under(&p.at, *site));
                given.push(p.key.clone());
                self.beside(call, "create", given, new)
            }
        }
    }

    fn lets(&self, lets: &[Stmt], new: bool) -> Vec<Stmt> {
        lets.iter()
            .cloned()
            .map(|mut s| {
                if let Stmt::Let { name, value, .. } = &mut s
                    && new
                {
                    *name = new_name(name);
                    *value = self.renewed(value);
                }
                s
            })
            .collect()
    }

    fn under(&self, at: &Expr, site: usize) -> Expr {
        q(&format!("browser.g_join(ayu_hole(0), \"{site}\")"), &[at])
    }

    /// The place of child `i` of the element `site` drawn at `p`.
    fn child(&self, p: &Place, site: usize, i: usize) -> Place {
        Place {
            at: p.at.clone(),
            key: ex(ExprKind::Str(String::new()), p.at.span),
            parent: self.under(&p.at, site),
            index: ex(ExprKind::Int(i as i64), p.at.span),
        }
    }

    fn given_place(&self, d: usize, span: Span) -> Place {
        let v = |n: &str| ex(ExprKind::Var(format!("{n}{d}")), span);
        Place {
            at: v("ayu_at"),
            key: v("ayu_key"),
            parent: v("ayu_parent"),
            index: v("ayu_index"),
        }
    }

    fn lambda(
        &self,
        params: Vec<(String, Option<TypeExpr>, Span)>,
        body: Expr,
        dom_too: bool,
    ) -> Expr {
        let span = body.span;
        ex(
            ExprKind::Lambda {
                params,
                ret: None,
                effects: if dom_too { dom(span) } else { Vec::new() },
                body: Box::new(ex(ExprKind::Block(as_block(body)), span)),
            },
            span,
        )
    }

    fn page_create(&self, params: &[Taken], n: &Node, d: usize, span: Span, new: bool) -> Expr {
        let mut params = params.to_vec();
        if new {
            params.iter_mut().for_each(|p| p.0 = new_name(&p.0));
        }
        for x in ["ayu_at", "ayu_key"] {
            params.push((format!("{x}{d}"), Some(named("String", span)), span));
        }
        self.lambda(
            params,
            self.create(n, &self.given_place(d, span), new),
            true,
        )
    }

    // ---- loops

    /// The parameters of a loop's function, and its body where the loop
    /// takes its element apart.
    fn taken(&self, taken: &Option<Pattern>, name: &str, new: bool, body: Expr) -> Expr {
        let Some(pat) = taken else { return body };
        let mut pat = pat.clone();
        let mut on = name.to_string();
        if new {
            renamed_pattern(&mut pat);
            on = new_name(name);
        }
        let span = body.span;
        ex(
            ExprKind::Match(
                Box::new(ex(ExprKind::Var(on), span)),
                vec![Arm {
                    pat,
                    guard: None,
                    body,
                    span,
                }],
            ),
            span,
        )
    }

    fn key_fn(&self, kids: &Kids, new: bool) -> Expr {
        let Kids::Loop {
            name,
            taken,
            key,
            span,
            ..
        } = kids
        else {
            unreachable!("a loop")
        };
        let body = match key {
            Some(k) => self.taken(
                taken,
                name,
                new,
                q("browser.key_of(ayu_hole(0))", &[&self.new_if(k, new)]),
            ),
            None => q("\"${ayu_n}\"", &[]),
        };
        let n = if new { new_name(name) } else { name.clone() };
        self.lambda(
            vec![
                (n, None, *span),
                ("ayu_n".into(), Some(named("Int", *span)), *span),
            ],
            body,
            false,
        )
    }

    fn row_create(&self, kids: &Kids, row: &Node, new: bool) -> Expr {
        let Kids::Loop {
            site,
            name,
            taken,
            span,
            ..
        } = kids
        else {
            unreachable!("a loop")
        };
        let d = 1000 + site;
        let n = if new { new_name(name) } else { name.clone() };
        let mut params = vec![(n, None, *span)];
        for x in ["ayu_at", "ayu_key"] {
            params.push((format!("{x}{d}"), Some(named("String", *span)), *span));
        }
        let body = self.create(row, &self.given_place(d, *span), new);
        self.lambda(params, self.taken(taken, name, new, body), true)
    }

    /// Whether an element drawn at `p` needs its address: a loop's (it has a
    /// key), one that listens, and one an operation may name.
    fn is_named(&self, n: &Node, p: &Place) -> bool {
        !matches!(&p.key.kind, ExprKind::Str(k) if k.is_empty()) || names_itself(n)
    }

    /// The shape of a loop's elements, as HTML with marks for what is worked
    /// out, and a function that gives an element's values, in the marks'
    /// order (`browser.Part`'s `template` and `values`): elements of one
    /// shape are sent as it and their values. An empty shape for others.
    /// (The shape is a function of an element too, whose type says which
    /// part's page is in it.)
    fn row_values(&self, kids: &Kids, row: &Node, new: bool) -> (Expr, Expr) {
        let Kids::Loop {
            name, taken, span, ..
        } = kids
        else {
            unreachable!("a loop")
        };
        let mut steps = Vec::new();
        let mut shape = Shape::default();
        let text = |t: &str| ex(ExprKind::Str(t.into()), *span);
        let (mut one, mut body) = (text(""), text(""));
        if self
            .shape(row, true, new, None, &mut shape, &mut steps)
            .is_some()
        {
            one = shape.done(*span);
            body = values_of(steps, *span);
        }
        let n = if new { new_name(name) } else { name.clone() };
        let of = |body: Expr| {
            let mut f = self.lambda(
                vec![(n.clone(), None, *span)],
                self.taken(taken, name, new, body),
                false,
            );
            if let ExprKind::Lambda { ret, .. } = &mut f.kind {
                *ret = Some(named("String", *span));
            }
            f
        };
        (of(one), of(body))
    }

    /// Adds `n`'s shape to `out`, and what works out its values to `steps`.
    /// `row`: it is a loop's element, or a part's page that is one. `pre`:
    /// what goes before its sites, in a part's page.
    fn shape(
        &self,
        n: &Node,
        row: bool,
        new: bool,
        pre: Option<&Expr>,
        out: &mut Shape,
        steps: &mut Vec<Expr>,
    ) -> Option<()> {
        if let Node::Call {
            site, call, args, ..
        } = n
        {
            if matches!(&call.kind, ExprKind::Call(n, _) if self.slots.contains(n)) {
                return None;
            }
            let mut given = Vec::new();
            for a in args {
                let Given::Value(e) = a else {
                    return None;
                };
                given.push(self.new_if(e, new));
            }
            let v = self.beside(call, "values", given.clone(), new);
            steps.push(q(
                "let ayu_v = ayu_hole(0)\nif ayu_v == \"\\u{2}\" {\nreturn ayu_v\n}\nayu_acc = ayu_acc + ayu_v",
                &[&v],
            ));
            let at = ex(ExprKind::Str(format!("{site}\t")), call.span);
            given.push(match pre {
                Some(p) => q("ayu_hole(0) + ayu_hole(1)", &[p, &at]),
                None => at,
            });
            given.push(ex(ExprKind::Bool(row), call.span));
            out.push(self.beside(call, "shape", given, new));
            return Some(());
        }
        let Node::Element {
            site,
            tag,
            statics,
            events,
            attrs,
            kids: Kids::Some(kids),
        } = n
        else {
            return None;
        };
        if VOID.contains(&tag.as_str()) {
            return None;
        }
        out.text += &format!("<{tag}");
        if row || names_itself(n) {
            out.text += " ayu-at=\"";
            // (Never empty: it ends in a tab.)
            if let Some(p) = pre {
                out.push(p.clone());
            }
            out.text += &format!("{site}\"");
        }
        if !events.is_empty() {
            let kinds: Vec<&str> = events.iter().map(|(e, _)| e.as_str()).collect();
            out.text += &format!(" ayu-on=\"{}\"", kinds.join(" "));
        }
        for (n, v) in statics {
            out.text += &format!(" {n}=\"{}\"", escape_html(v));
        }
        for (k, a) in attrs.iter().enumerate() {
            out.text += &format!(" ayu-a{k}");
            steps.push(q(
                "ayu_acc = ayu_acc + browser.g_prop_value(ayu_hole(0))",
                &[&self.new_if(a, new)],
            ));
        }
        out.text.push('>');
        for k in kids {
            match k {
                Node::Text(x) => out.text += &escape_html(x),
                Node::Hole(_, e, text) => {
                    out.text += "<!--t-->";
                    let e = self.new_if(e, new);
                    steps.push(if *text {
                        q(
                            "ayu_acc = ayu_acc + \"\\u{0}\" + browser.g_str(ayu_hole(0))",
                            &[&e],
                        )
                    } else {
                        q(
                            "match browser.g_text_value(html.text_of(ayu_hole(0))) {\nSome(ayu_v) => {\nayu_acc = ayu_acc + ayu_v\n}\nNone => return \"\\u{2}\"\n}",
                            &[&self.nodes(&e)],
                        )
                    });
                }
                Node::Element { .. } | Node::Call { .. } => {
                    self.shape(k, false, new, pre, out, steps)?
                }
                _ => return None,
            }
        }
        out.text += &format!("</{tag}>");
        Some(())
    }

    /// Where all a loop's elements read beside themselves is one value, and
    /// that only as `x == value` with `x` of the element (the one selected):
    /// whether an element's `x` is the value before or after. Only those are
    /// drawn otherwise when it changes.
    fn touched(
        &self,
        row: &Node,
        inner: &HashSet<String>,
        paths: &BTreeMap<String, Expr>,
    ) -> Option<Expr> {
        let (path, value) = paths.iter().next()?;
        if paths.len() != 1 {
            return None;
        }
        let mut read = Vec::new();
        if !values_in(row, &mut read) {
            return None;
        }
        let outer = |e: &Expr| {
            let mut out = BTreeMap::new();
            self.paths(e, inner, &mut out);
            out
        };
        let mut found: Vec<Expr> = Vec::new();
        for e in read {
            if inner.iter().any(|n| rebinds(e, n)) {
                return None;
            }
            let mut e = e.clone();
            e.walk_mut(&mut |x| {
                let ExprKind::Binary(crate::ast::BinOp::Eq, a, b) = &x.kind else {
                    return;
                };
                let own = [(a, b), (b, a)].into_iter().find_map(|(own, other)| {
                    let is_value =
                        matches!(&plain(other).kind, ExprKind::Var(_) | ExprKind::Field(..))
                            && outer(other).keys().eq([path]);
                    (is_value && self.only_reads(own, inner)).then(|| (**own).clone())
                });
                if let Some(own) = own {
                    found.push(own);
                    x.kind = ExprKind::Bool(true);
                }
            });
            if !outer(&e).is_empty() {
                return None;
            }
        }
        let tests = found.iter().map(|x| {
            q(
                "ayu_hole(0) == ayu_hole(1) || ayu_hole(0) == ayu_hole(2)",
                &[x, value, &self.renewed(value)],
            )
        });
        tests.reduce(|a, b| q("ayu_hole(0) || ayu_hole(1)", &[&a, &b]))
    }

    /// Whether `e` is a field of one of `inner`, or one of them.
    fn only_reads(&self, e: &Expr, inner: &HashSet<String>) -> bool {
        match &plain(e).kind {
            ExprKind::Var(v) => inner.contains(v),
            ExprKind::Field(of, _) => self.only_reads(of, inner),
            _ => false,
        }
    }

    // ---- patch

    /// The page drawn anew in its place.
    fn again(&self, n: &Node, p: &Place) -> Expr {
        q(
            "browser.g_child(ayu_hole(0), ayu_hole(1))\nayu_hole(2)\ndom_close()",
            &[&p.parent, &p.index, &self.create(n, p, true)],
        )
    }

    fn patch(&self, n: &Node, p: &Place) -> Expr {
        let span = p.at.span;
        // (A name of its own for each, as they may be one inside another.)
        let arm = match n {
            Node::Match(.., id) | Node::If(.., id) => format!("ayu_arm{id}"),
            _ => String::new(),
        };
        match n {
            Node::Nothing | Node::Text(_) => q("()", &[]),
            Node::Hole(_, e, true) => q(
                "browser.g_text(browser.g_str(ayu_hole(0)), browser.g_str(ayu_hole(1)), ayu_hole(2), ayu_hole(3))",
                &[e, &self.renewed(e), &p.parent, &p.index],
            ),
            // (Its element sees to one that is not text.)
            Node::Hole(_, e, false) => q(
                "let _ = browser.g_text_patch(html.text_of(ayu_hole(0)), html.text_of(ayu_hole(1)), ayu_hole(2), ayu_hole(3))\n()",
                &[
                    &self.nodes(e),
                    &self.nodes(&self.renewed(e)),
                    &p.parent,
                    &p.index,
                ],
            ),
            Node::Tree(site, e) => {
                let mut paths = BTreeMap::new();
                self.paths(e, &HashSet::new(), &mut paths);
                q(
                    &format!(
                        "if !(ayu_hole(0)) {{\nbrowser.g_tree_patch(ayu_hole(1), ayu_hole(2), browser.g_join(ayu_hole(3), \"{site}\"), ayu_hole(4), ayu_hole(5), ayu_hole(6))\n}}"
                    ),
                    &[
                        &self.same(&paths, span),
                        &self.typed(e),
                        &self.typed(&self.renewed(e)),
                        &p.at,
                        &p.key,
                        &p.parent,
                        &p.index,
                    ],
                )
            }
            Node::Element {
                tag,
                kids: Kids::Some(kids),
                ..
            } if tag.is_empty() => {
                let (mut worked, mut out) = (Vec::new(), Vec::new());
                let mut place = Place {
                    key: ex(ExprKind::Str(String::new()), span),
                    ..p.clone()
                };
                for (i, k) in kids.iter().enumerate() {
                    if i > 0 {
                        place.index = q("ayu_hole(0) + 1", &[&place.index]);
                    }
                    let Node::Hole(s, e, false) = k else {
                        out.push(self.patch(k, &place));
                        continue;
                    };
                    let both =
                        ["ayu_na", "ayu_nb"].map(|n| ex(ExprKind::Var(format!("{n}{s}")), span));
                    for (n, e) in both.iter().zip([e.clone(), self.renewed(e)]) {
                        let ExprKind::Var(name) = &n.kind else {
                            unreachable!("a name")
                        };
                        worked.push(Stmt::Let {
                            name: name.clone(),
                            mutable: false,
                            ty: None,
                            value: self.several(&e),
                            span,
                        });
                    }
                    out.push(q(
                        &format!("browser.g_nodes_patch(ayu_hole(0), ayu_hole(1), browser.g_join(ayu_hole(2), \"{s}\"), ayu_hole(3), ayu_hole(4))"),
                        &[&both[0], &both[1], &p.at, &p.parent, &place.index],
                    ));
                    // (Those after it come after all of its nodes.)
                    place.index = q(
                        "ayu_hole(0) + ayu_hole(1).len() - 1",
                        &[&place.index, &both[1]],
                    );
                }
                ex(
                    ExprKind::Block(Block {
                        stmts: worked,
                        tail: Some(Box::new(block(out, span))),
                        span,
                    }),
                    span,
                )
            }
            Node::Element {
                site,
                tag,
                attrs,
                kids,
                ..
            } => {
                let holder = if tag.is_empty() {
                    p.parent.clone()
                } else {
                    self.under(&p.at, *site)
                };
                let mut out = Vec::new();
                for a in attrs {
                    let patch = q(
                        &format!(
                            "browser.g_prop_patch(ayu_hole(0), ayu_hole(1), browser.g_join(ayu_hole(2), \"{site}\"))"
                        ),
                        &[a, &self.renewed(a), &p.at],
                    );
                    if !crate::js::is_reads(a) {
                        out.push(patch);
                        continue;
                    }
                    // (The JSON of what a library is given, which may be
                    // long, is written only when that has changed.)
                    let mut paths = BTreeMap::new();
                    self.paths(a, &HashSet::new(), &mut paths);
                    out.push(q(
                        "if !(ayu_hole(0)) {\nayu_hole(1)\n}",
                        &[&self.same(&paths, span), &patch],
                    ));
                }
                match kids {
                    Kids::Some(kids) => {
                        // (The texts of a hole that may be a page, before and
                        // after, worked out once: `ayu_ta0`, `ayu_tb0`.)
                        let texts = |s: usize| {
                            ["ayu_ta", "ayu_tb"].map(|n| ex(ExprKind::Var(format!("{n}{s}")), span))
                        };
                        for (i, k) in kids.iter().enumerate() {
                            let place = self.child(p, *site, i);
                            out.push(match k {
                                Node::Hole(s, _, false) => {
                                    let [a, b] = texts(*s);
                                    q(
                                        "let _ = browser.g_text_patch(ayu_hole(0), ayu_hole(1), ayu_hole(2), ayu_hole(3))\n()",
                                        &[&a, &b, &place.parent, &place.index],
                                    )
                                }
                                _ => self.patch(k, &place),
                            });
                        }
                        // A hole that is a page or several of them: the
                        // element is drawn again when what is in it changed.
                        let mut test: Option<Expr> = None;
                        let mut worked = Vec::new();
                        let mut paths = BTreeMap::new();
                        for k in kids {
                            if let Node::Hole(s, e, false) = k {
                                let both = texts(*s);
                                for (n, e) in both.iter().zip([e.clone(), self.renewed(e)]) {
                                    let ExprKind::Var(name) = &n.kind else {
                                        unreachable!("a name")
                                    };
                                    worked.push(Stmt::Let {
                                        name: name.clone(),
                                        mutable: false,
                                        ty: None,
                                        value: q("html.text_of(ayu_hole(0))", &[&self.nodes(&e)]),
                                        span,
                                    });
                                }
                                let one = q(
                                    "ayu_hole(0).is_none() || ayu_hole(1).is_none()",
                                    &[&both[0], &both[1]],
                                );
                                test = Some(match test {
                                    None => one,
                                    Some(t) => q("(ayu_hole(0)) || (ayu_hole(1))", &[&t, &one]),
                                });
                            }
                        }
                        if let Some(test) = test {
                            self.node_paths(n, &HashSet::new(), &mut paths);
                            let body = q(
                                "if ayu_hole(0) {\nif !(ayu_hole(1)) {\nayu_hole(2)\n}\n} else {\nayu_hole(3)\n}",
                                &[
                                    &test,
                                    &self.same(&paths, span),
                                    &self.again(n, p),
                                    &block(out, span),
                                ],
                            );
                            return ex(
                                ExprKind::Block(Block {
                                    stmts: worked,
                                    tail: Some(Box::new(body)),
                                    span,
                                }),
                                span,
                            );
                        }
                    }
                    Kids::Loop {
                        site: at,
                        list,
                        name,
                        taken,
                        key,
                        row,
                        span,
                    } => {
                        let mut inner = HashSet::from([name.clone()]);
                        taken.iter().for_each(|t| bound(t, &mut inner));
                        let mut paths = BTreeMap::new();
                        key.iter().for_each(|k| self.paths(k, &inner, &mut paths));
                        // Whether an element's key is its own to say.
                        let alone = ex(ExprKind::Bool(paths.is_empty()), *span);
                        self.node_paths(row, &inner, &mut paths);
                        // (What a slot draws may read what this does not see.)
                        let same = if self.has_slot(row) {
                            ex(ExprKind::Bool(false), *span)
                        } else {
                            self.same(&paths, *span)
                        };
                        let touched = self
                            .touched(row, &inner, &paths)
                            .unwrap_or_else(|| ex(ExprKind::Bool(true), *span));
                        let touched = self.lambda(
                            vec![(name.clone(), None, *span)],
                            self.taken(taken, name, false, touched),
                            false,
                        );
                        let (shape, values) = self.row_values(kids, row, true);
                        let lost = if self.drops {
                            q("browser.g_lost", &[])
                        } else {
                            q(
                                "fn(_: String, _: Array[Int], _: Array[String]) with Dom { () }",
                                &[],
                            )
                        };
                        let d = 1000 + at;
                        let place = self.given_place(d, *span);
                        let body = self.taken(taken, name, true, self.patch(row, &place));
                        let body = self.taken(taken, name, false, body);
                        let text = Some(named("String", *span));
                        let fix = self.lambda(
                            vec![
                                (name.clone(), None, *span),
                                (new_name(name), None, *span),
                                (format!("ayu_at{d}"), text.clone(), *span),
                                (format!("ayu_key{d}"), text.clone(), *span),
                                (format!("ayu_parent{d}"), text, *span),
                                (format!("ayu_index{d}"), Some(named("Int", *span)), *span),
                            ],
                            body,
                            true,
                        );
                        out.push(q(
                            &format!("browser.g_rows_patch(ayu_hole(0), ayu_hole(1), ayu_hole(2), ayu_hole(3), ayu_hole(4), ayu_hole(5), ayu_hole(6), browser.g_join(ayu_hole(7), \"{at}\"), ayu_hole(13), ayu_hole(8), ayu_hole(9), ayu_hole(10), ayu_hole(11), ayu_hole(12))"),
                            &[
                                list,
                                &self.renewed(list),
                                &same,
                                &self.key_fn(kids, false),
                                &self.key_fn(kids, true),
                                &self.row_create(kids, row, true),
                                &fix,
                                &p.at,
                                &alone,
                                &touched,
                                &shape,
                                &values,
                                &lost,
                                &holder,
                            ],
                        ));
                    }
                }
                block(out, span)
            }
            Node::Match(on, arms, span, _) => {
                let which = |new: bool| {
                    let arms = arms
                        .iter()
                        .enumerate()
                        .map(|(i, (pat, guard, _))| {
                            let mut pat = pat.clone();
                            if new {
                                renamed_pattern(&mut pat);
                            }
                            Arm {
                                pat,
                                guard: guard.as_ref().map(|g| self.new_if(g, new)),
                                body: ex(ExprKind::Int(i as i64), *span),
                                span: *span,
                            }
                        })
                        .collect();
                    ex(ExprKind::Match(Box::new(self.new_if(on, new)), arms), *span)
                };
                let wild = |body: Expr| Arm {
                    pat: Pattern {
                        kind: PatternKind::Wild,
                        span: *span,
                    },
                    guard: None,
                    body,
                    span: *span,
                };
                // The same arm for both: each taken apart by it.
                let mut steps = Vec::new();
                for (i, (pat, _, n)) in arms.iter().enumerate() {
                    let mut to = pat.clone();
                    renamed_pattern(&mut to);
                    let mut inner = vec![Arm {
                        pat: to,
                        guard: None,
                        body: self.patch(n, p),
                        span: *span,
                    }];
                    if !irrefutable(pat) {
                        inner.push(wild(q("()", &[])));
                    }
                    let inner = ex(ExprKind::Match(Box::new(self.renewed(on)), inner), *span);
                    let mut outer = vec![Arm {
                        pat: pat.clone(),
                        guard: None,
                        body: inner,
                        span: *span,
                    }];
                    if !irrefutable(pat) {
                        outer.push(wild(q("()", &[])));
                    }
                    let outer = ex(ExprKind::Match(Box::new(on.clone()), outer), *span);
                    steps.push(q(
                        &format!("if {arm} == {i} {{\nayu_hole(0)\n}}"),
                        &[&outer],
                    ));
                }
                q(
                    &format!(
                        "let {arm} = ayu_hole(0)\nif {arm} != (ayu_hole(1)) {{\nayu_hole(2)\n}} else {{\nayu_hole(3)\n}}"
                    ),
                    &[
                        &which(false),
                        &which(true),
                        &self.again(n, p),
                        &block(steps, *span),
                    ],
                )
            }
            Node::If(c, a, b, _, _) => q(
                &format!(
                    "let {arm} = ayu_hole(0)\nif {arm} != (ayu_hole(1)) {{\nayu_hole(2)\n}} else if {arm} {{\nayu_hole(3)\n}} else {{\nayu_hole(4)\n}}"
                ),
                &[
                    c,
                    &self.renewed(c),
                    &self.again(n, p),
                    &self.patch(a, p),
                    &self.patch(b, p),
                ],
            ),
            Node::Lets(lets, n, span) => {
                let mut stmts = self.lets(lets, false);
                stmts.extend(self.lets(lets, true));
                ex(
                    ExprKind::Block(Block {
                        stmts,
                        tail: Some(Box::new(self.patch(n, p))),
                        span: *span,
                    }),
                    *span,
                )
            }
            Node::Call {
                site, call, args, ..
            } => {
                let mut paths = BTreeMap::new();
                self.node_paths(n, &HashSet::new(), &mut paths);
                let (mut old, mut new) = (Vec::new(), Vec::new());
                for a in args {
                    match a {
                        Given::Value(e) => {
                            old.push(e.clone());
                            new.push(self.renewed(e));
                        }
                        Given::Page(params, n, d, span) | Given::Content(params, n, d, span, _) => {
                            old.push(self.page_patch(params, n, *d, *span));
                            new.push(self.page_create(params, n, *d, *span, true));
                        }
                        Given::Slot(n, span) => {
                            old.push(ex(ExprKind::Var(n.clone()), *span));
                            new.push(ex(ExprKind::Var(new_name(n)), *span));
                        }
                    }
                }
                if let ExprKind::Method(obj, _, _) = &call.kind {
                    old.push(self.renewed(obj));
                }
                old.extend(new);
                old.extend([
                    self.under(&p.at, *site),
                    p.key.clone(),
                    p.parent.clone(),
                    p.index.clone(),
                ]);
                let patch = self.beside(call, "patch", old, false);
                // (What a slot draws may read what this does not see.)
                if self.has_slot(n) {
                    return patch;
                }
                q(
                    "if !(ayu_hole(0)) {\nayu_hole(1)\n}",
                    &[&self.same(&paths, span), &patch],
                )
            }
        }
    }

    /// Whether a page this function is given is shown in `n`, by it or by
    /// what it is given on to.
    fn has_slot(&self, n: &Node) -> bool {
        match n {
            Node::Element { kids, .. } => match kids {
                Kids::Some(ks) => ks.iter().any(|k| self.has_slot(k)),
                Kids::Loop { row, .. } => self.has_slot(row),
            },
            Node::Match(_, arms, _, _) => arms.iter().any(|(_, _, n)| self.has_slot(n)),
            Node::If(_, a, b, _, _) => self.has_slot(a) || self.has_slot(b),
            Node::Lets(_, n, _) => self.has_slot(n),
            Node::Call { call, args, .. } => {
                matches!(&call.kind, ExprKind::Call(n, _) if self.slots.contains(n))
                    || args.iter().any(|a| match a {
                        Given::Value(_) => false,
                        Given::Page(_, n, _, _) | Given::Content(_, n, ..) => self.has_slot(n),
                        Given::Slot(..) => true,
                    })
            }
            Node::Nothing | Node::Tree(..) | Node::Text(_) | Node::Hole(..) => false,
        }
    }

    fn page_patch(&self, params: &[Taken], n: &Node, d: usize, span: Span) -> Expr {
        let mut all = params.to_vec();
        all.extend(params.iter().map(|(n, t, s)| (new_name(n), t.clone(), *s)));
        for x in ["ayu_at", "ayu_key", "ayu_parent"] {
            all.push((format!("{x}{d}"), Some(named("String", span)), span));
        }
        all.push((format!("ayu_index{d}"), Some(named("Int", span)), span));
        self.lambda(all, self.patch(n, &self.given_place(d, span)), true)
    }

    // ---- said

    /// The sites in `n`: the first, and one after the last.
    fn range(&self, n: &Node) -> Option<(usize, usize)> {
        let join = |a: Option<(usize, usize)>, b: Option<(usize, usize)>| match (a, b) {
            (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.max(b.1))),
            (a, b) => a.or(b),
        };
        match n {
            Node::Element {
                site, events, kids, ..
            } => {
                let own = (!events.is_empty()).then_some((*site, site + 1));
                match kids {
                    Kids::Some(ks) => ks.iter().fold(own, |a, k| join(a, self.range(k))),
                    Kids::Loop { site, row, .. } => {
                        let row = self.range(row).map(|_| (*site, site + 1));
                        join(own, row)
                    }
                }
            }
            Node::Nothing | Node::Text(_) | Node::Hole(_, _, true) => None,
            Node::Hole(s, ..) | Node::Tree(s, _) => Some((*s, s + 1)),
            Node::Call { site, .. } => Some((*site, site + 1)),
            Node::Match(_, arms, _, _) => arms
                .iter()
                .fold(None, |a, (_, _, n)| join(a, self.range(n))),
            Node::If(_, a, b, _, _) => join(self.range(a), self.range(b)),
            Node::Lets(_, n, _) => self.range(n),
        }
    }

    fn said(&self, n: &Node, segs: &Expr, at: &Expr) -> Expr {
        let none = || q("html.Text(\"\")", &[]);
        match n {
            Node::Element {
                site, events, kids, ..
            } => {
                let mut tries: Vec<(usize, usize, Expr)> = Vec::new();
                match kids {
                    Kids::Some(ks) => {
                        for k in ks {
                            if let Some((from, to)) = self.range(k) {
                                tries.push((from, to, self.said(k, segs, at)));
                            }
                        }
                    }
                    Kids::Loop {
                        site,
                        list,
                        name,
                        taken,
                        key,
                        row,
                        ..
                    } => {
                        if self.range(row).is_some() {
                            let d = 1000 + site;
                            let rest = ex(ExprKind::Var(format!("ayu_segs{d}")), segs.span);
                            let row_at = ex(ExprKind::Var(format!("ayu_at{d}")), segs.span);
                            let body =
                                self.taken(taken, name, false, self.said(row, &rest, &row_at));
                            let mut row = q(
                                "browser.g_row_of(ayu_hole(0), ayu_hole(1), ayu_hole(2))",
                                &[list, &self.key_fn(kids, false), segs],
                            );
                            // A part in it is put back in the list that holds it.
                            if taken.is_none()
                                && has_part(row_of(kids))
                                && let Some(k) = key
                                && let Some(all) = crate::rows::source(list, &self.body)
                            {
                                let k = self.lambda(
                                    vec![(name.clone(), None, segs.span)],
                                    k.clone(),
                                    false,
                                );
                                row = q(
                                    "browser.g_row_in(ayu_hole(0), ayu_hole(1), ayu_hole(2), ayu_hole(3), ayu_hole(4))",
                                    &[list, &self.key_fn(kids, false), segs, &all, &k],
                                );
                            }
                            let mut body = q(
                                &format!(
                                    "match ayu_hole(0) {{\nSome(ayu_x) => {{\nlet ayu_segs{d} = browser.g_rest(ayu_hole(1), 2)\nlet ayu_at{d} = browser.g_join(browser.g_join(ayu_hole(3), \"{site}\"), ayu_hole(1).get(1).unwrap_or(\"\"))\nayu_hole(2)\n}}\nNone => html.Text(\"\")\n}}"
                                ),
                                &[&row, segs, &body, at],
                            );
                            // (The loop's own name for its element.)
                            body.walk_mut(&mut |x| {
                                if let ExprKind::Match(_, arms) = &mut x.kind {
                                    for a in arms {
                                        if let PatternKind::Ctor(_, ps) = &mut a.pat.kind
                                            && let [
                                                Pattern {
                                                    kind: PatternKind::Bind(n),
                                                    ..
                                                },
                                            ] = ps.as_mut_slice()
                                            && n == "ayu_x"
                                        {
                                            *n = name.clone();
                                        }
                                    }
                                }
                            });
                            tries.push((*site, site + 1, body));
                        }
                    }
                }
                let among = one_of(&tries, segs);
                if events.is_empty() {
                    return among;
                }
                let attrs = events.iter().map(|(_, a)| a.clone()).collect();
                let attrs = ex(ExprKind::List(attrs), segs.span);
                let here = q(&format!("browser.g_here(ayu_hole(0), \"{site}\")"), &[segs]);
                let own = q("html.element(\"a\", ayu_hole(0), [])", &[&attrs]);
                q(CHOICE, &[&here, &own, &among])
            }
            Node::Nothing | Node::Text(_) | Node::Hole(_, _, true) => none(),
            Node::Hole(_, e, false) => {
                let nodes = ex(
                    ExprKind::Call("std/html.nodes".into(), vec![e.clone()]),
                    e.span,
                );
                q(
                    "browser.g_tree_at(html.Element(\"a\", [], ayu_hole(0)), browser.g_rest(ayu_hole(1), 1))",
                    &[&nodes, segs],
                )
            }
            Node::Tree(_, e) => q(
                "browser.g_tree_at(ayu_hole(0), browser.g_rest(ayu_hole(1), 1))",
                &[e, segs],
            ),
            Node::Match(on, arms, span, _) => {
                let arms = arms
                    .iter()
                    .map(|(pat, guard, n)| Arm {
                        pat: pat.clone(),
                        guard: guard.clone(),
                        body: self.said(n, segs, at),
                        span: *span,
                    })
                    .collect();
                ex(ExprKind::Match(Box::new(on.clone()), arms), *span)
            }
            Node::If(c, a, b, _, _) => q(
                "if ayu_hole(0) {\nayu_hole(1)\n} else {\nayu_hole(2)\n}",
                &[c, &self.said(a, segs, at), &self.said(b, segs, at)],
            ),
            Node::Lets(lets, n, span) => ex(
                ExprKind::Block(Block {
                    stmts: lets.clone(),
                    tail: Some(Box::new(self.said(n, segs, at))),
                    span: *span,
                }),
                *span,
            ),
            Node::Call {
                site,
                call,
                args,
                hole,
            } => {
                let mut given = Vec::new();
                // (Where a part made of what the content is given is put back:
                // as this page has its `let`s, for its own code has not.)
                let gives = (args.iter())
                    .any(|a| matches!(a, Given::Content(params, ..) if !params.is_empty()));
                for a in args {
                    given.push(match a {
                        Given::Value(e) => {
                            let mut e = e.clone();
                            if gives {
                                crate::rows::say(&mut e, &self.body);
                            }
                            e
                        }
                        Given::Content(params, n, d, span, part) => {
                            let v = |n: &str| ex(ExprKind::Var(format!("{n}{d}")), *span);
                            // (By a function that says it is of this page: the
                            // one around it is of the part's.)
                            let own = ExprKind::Lambda {
                                params: Vec::new(),
                                ret: Some(self.ret.clone()),
                                effects: dom(*span),
                                body: Box::new(self.said(n, &v("ayu_segs"), &v("ayu_at"))),
                            };
                            let own = ExprKind::Apply(Box::new(ex(own, *span)), Vec::new());
                            let one = ex(ExprKind::Bool(true), *span);
                            let body = ExprKind::Call(
                                crate::tags::CONTENT.into(),
                                vec![ex(own, *span), one, part.clone()],
                            );
                            let mut params = params.clone();
                            params.extend([
                                (format!("ayu_segs{d}"), Some(strings(*span)), *span),
                                (format!("ayu_at{d}"), Some(named("String", *span)), *span),
                            ]);
                            ex(
                                ExprKind::Lambda {
                                    params,
                                    ret: None,
                                    effects: dom(*span),
                                    body: Box::new(ex(body, *span)),
                                },
                                *span,
                            )
                        }
                        Given::Page(params, n, d, span) => {
                            let mut params = params.clone();
                            params.push((format!("ayu_segs{d}"), Some(strings(*span)), *span));
                            params.push((
                                format!("ayu_at{d}"),
                                Some(named("String", *span)),
                                *span,
                            ));
                            let v = |n: &str| ex(ExprKind::Var(format!("{n}{d}")), *span);
                            self.lambda(params, self.said(n, &v("ayu_segs"), &v("ayu_at")), true)
                        }
                        Given::Slot(n, span) => ex(ExprKind::Var(n.clone()), *span),
                    });
                }
                given.push(q("browser.g_rest(ayu_hole(0), 1)", &[segs]));
                given.push(self.under(at, *site));
                let call = self.beside(call, "said", given, false);
                if !hole {
                    return call;
                }
                let part = ex(
                    ExprKind::Call("std/html.nodes".into(), vec![call]),
                    segs.span,
                );
                q("html.element(\"a\", [], [ayu_hole(0)])", &[&part])
            }
        }
    }
}

const CHOICE: &str = "if ayu_hole(0) {\nayu_hole(1)\n} else {\nayu_hole(2)\n}";

/// The one of `tries` whose sites, from the first to before the second,
/// `segs` begins with. They are in order: many are halved, as one `else` for
/// each would nest as deep as an element has children.
fn one_of(tries: &[(usize, usize, Expr)], segs: &Expr) -> Expr {
    let among = |from: usize, to: usize| {
        q(
            &format!("browser.g_among(ayu_hole(0), {from}, {to})"),
            &[segs],
        )
    };
    debug_assert!(tries.windows(2).all(|w| w[0].1 <= w[1].0));
    if tries.len() > 8 {
        let (a, b) = tries.split_at(tries.len() / 2);
        return q(
            CHOICE,
            &[&among(a[0].0, b[0].0), &one_of(a, segs), &one_of(b, segs)],
        );
    }
    let none = q("html.Text(\"\")", &[]);
    tries.iter().rev().fold(none, |other, (from, to, then)| {
        q(CHOICE, &[&among(*from, *to), then, &other])
    })
}

/// Whether an operation may name the element: it listens, has an attribute
/// worked out, or holds what is not text written there or an element.
fn names_itself(n: &Node) -> bool {
    let Node::Element {
        events,
        attrs,
        kids,
        ..
    } = n
    else {
        return true;
    };
    !events.is_empty()
        || !attrs.is_empty()
        || match kids {
            Kids::Some(ks) => ks
                .iter()
                .any(|k| !matches!(k, Node::Element { .. } | Node::Text(_) | Node::Nothing)),
            Kids::Loop { .. } => true,
        }
}

/// The page of an element of a loop.
fn row_of(kids: &Kids) -> &Node {
    let Kids::Loop { row, .. } = kids else {
        unreachable!("a loop")
    };
    row
}

/// Whether a part may be placed in `n`, a loop's element.
fn has_part(n: &Node) -> bool {
    match n {
        Node::Call { .. } => true,
        Node::Element { kids, .. } => match kids {
            Kids::Some(ks) => ks.iter().any(has_part),
            Kids::Loop { row, .. } => has_part(row),
        },
        Node::Match(_, arms, _, _) => arms.iter().any(|(_, _, n)| has_part(n)),
        Node::If(_, a, b, _, _) => has_part(a) || has_part(b),
        Node::Lets(_, n, _) => has_part(n),
        _ => false,
    }
}

/// The values drawn in `n`, where it is elements, text and values alone.
fn values_in<'a>(n: &'a Node, out: &mut Vec<&'a Expr>) -> bool {
    match n {
        Node::Element {
            attrs,
            kids: Kids::Some(ks),
            ..
        } => {
            out.extend(attrs);
            ks.iter().all(|k| values_in(k, out))
        }
        Node::Hole(_, e, _) => {
            out.push(e);
            true
        }
        Node::Text(_) | Node::Nothing => true,
        _ => false,
    }
}

fn always_text(e: &Expr) -> bool {
    match &plain(e).kind {
        ExprKind::Str(_) | ExprKind::Template(_) | ExprKind::Int(_) => true,
        ExprKind::Match(_, arms) => arms.iter().all(|a| always_text(&a.body)),
        ExprKind::If(_, a, Some(b)) => {
            a.tail.as_deref().is_some_and(always_text) && a.stmts.is_empty() && always_text(b)
        }
        _ => false,
    }
}

/// `t`, with the type parameters in `gone` as `()`.
fn without(t: &TypeExpr, gone: &[String]) -> TypeExpr {
    match t {
        TypeExpr::Named(n, args, s) if args.is_empty() && gone.contains(n) => TypeExpr::Unit(*s),
        TypeExpr::Named(n, args, s) => TypeExpr::Named(
            n.clone(),
            args.iter().map(|a| without(a, gone)).collect(),
            *s,
        ),
        TypeExpr::Unit(s) => TypeExpr::Unit(*s),
        TypeExpr::Fn {
            params,
            ret,
            effects,
            span,
        } => TypeExpr::Fn {
            params: params.iter().map(|p| without(p, gone)).collect(),
            ret: ret.as_ref().map(|r| Box::new(without(r, gone))),
            effects: effects.clone(),
            span: *span,
        },
    }
}

fn mentions(t: &TypeExpr, n: &str) -> bool {
    match t {
        TypeExpr::Named(m, args, _) => m == n || args.iter().any(|a| mentions(a, n)),
        TypeExpr::Unit(_) => false,
        TypeExpr::Fn { params, ret, .. } => {
            params.iter().any(|p| mentions(p, n)) || ret.as_ref().is_some_and(|r| mentions(r, n))
        }
    }
}

/// The three functions beside `f`.
struct Kept {
    prefix: String,
    lets: crate::updates::KeptLets,
}

impl Kept {
    /// What is kept at `at` for the value `state`.
    fn had(&self, state: &str, at: &Expr) -> Expr {
        q(
            &format!("{}had(ayu_hole(0), ayu_hole(1))", self.prefix),
            &[at, &ex(ExprKind::Var(state.into()), at.span)],
        )
    }

    /// `body` with the names of what `e`, which is kept, holds.
    fn apart(&self, e: &Expr, body: Expr, new: bool) -> Expr {
        let mut out = q(
            &format!("match ayu_hole(0) {{\n{} => ayu_hole(1)\n}}", self.lets.pat),
            &[e, &body],
        );
        if new && let ExprKind::Match(_, arms) = &mut as_match(&mut out).kind {
            arms.iter_mut().for_each(|a| renamed_pattern(&mut a.pat));
        }
        out
    }
}

/// The function that gives a part the markup its holder puts in it, only to be
/// drawn: one element (`one`), or an array.
pub(crate) fn still(one: &Expr) -> &'static str {
    if matches!(one.kind, ExprKind::Bool(true)) {
        "std/html.still_one"
    } else {
        "std/html.still"
    }
}

/// The part that `<Edit ${e} key=${k} />` shows.
fn unkeyed(e: &Expr) -> &Expr {
    match &e.kind {
        ExprKind::Call(n, xs) if n == crate::tags::KEY => &xs[0],
        _ => e,
    }
}

/// The `match` a block ends with.
fn as_match(e: &mut Expr) -> &mut Expr {
    let ends = matches!(&e.kind, ExprKind::Block(b) if b.tail.is_some());
    if !ends {
        return e;
    }
    let ExprKind::Block(b) = &mut e.kind else {
        unreachable!("a block")
    };
    as_match(b.tail.as_mut().expect("a tail"))
}

fn beside(f: &FnDecl, pages: &Pages, kept: Option<&Kept>, drops: bool) -> Res<Vec<FnDecl>> {
    let span = f.span;
    let mut names: HashSet<String> = f.params.iter().map(|p| p.name.clone()).collect();
    locals(&f.body, &mut names);
    let ret = f.ret.clone().expect("a page");
    let is_slot: Vec<bool> = f.params.iter().map(|p| slot(&p.ty)).collect();
    // A type parameter that only the pages name is gone where they are drawn.
    let gone: Vec<String> = f
        .generics
        .iter()
        .filter(|g| {
            !f.params
                .iter()
                .zip(&is_slot)
                .any(|(p, s)| match (&p.ty, s) {
                    (TypeExpr::Fn { params, .. }, true) => params.iter().any(|t| mentions(t, g)),
                    (t, _) => mentions(t, g),
                })
        })
        .cloned()
        .collect();
    let mut g = Gen {
        pages,
        names,
        slots: f
            .params
            .iter()
            .zip(&is_slot)
            .filter(|(_, s)| **s)
            .map(|(p, _)| p.name.clone())
            .collect(),
        ret: without(&ret, &gone),
        sites: 0,
        depth: 0,
        choices: 0,
        drops,
        body: f.body.clone(),
        given: Vec::new(),
    };
    if let Some(k) = kept {
        g.names.extend(k.lets.names.iter().cloned());
    }
    let node = g.read(kept.map_or(&f.body, |k| &k.lets.tail), false)?;
    if g.loose_slot(&node) {
        return Err("a function that gives a page, used as a value".into());
    }
    let param = |name: &str, ty: TypeExpr| crate::ast::Param {
        name: name.into(),
        ty,
        span,
        labelled: false,
        given: false,
    };
    let text = || named("String", span);
    let place = g.given_place(0, span);
    let mut out = Vec::new();
    // What draws many of it at once, as a loop's elements.
    if !is_slot.contains(&true) {
        let pre = ex(ExprKind::Var("ayu_pre".into()), span);
        let one = |row: bool| {
            let (mut shape, mut steps) = (Shape::default(), Vec::new());
            (kept.is_none() && f.effects.is_empty())
                .then(|| g.shape(&node, row, false, Some(&pre), &mut shape, &mut steps))
                .flatten()
                .map(|()| (shape.done(span), values_of(steps, span)))
        };
        let none = ex(ExprKind::Str(String::new()), span);
        let (shape, values) = match (one(true), one(false)) {
            (Some((a, values)), Some((b, _))) => (
                q(
                    "if ayu_row {\nayu_hole(0)\n} else {\nayu_hole(1)\n}",
                    &[&a, &b],
                ),
                values,
            ),
            _ => (none.clone(), none),
        };
        for (what, body) in [("shape", shape), ("values", values)] {
            let mut d = f.clone();
            d.name = format!("{}__{what}", f.name);
            if let Some(o) = &mut d.owner {
                o.method = format!("{}__{what}", o.method);
            }
            d.contracts = Vec::new();
            d.attrs = Vec::new();
            d.effects = Vec::new();
            d.params.iter_mut().for_each(|p| p.labelled = false);
            if what == "shape" {
                d.params.push(param("ayu_pre", text()));
                d.params.push(param("ayu_row", named("Bool", span)));
            }
            let mut k = f.generics.iter().map(|g| !gone.contains(g));
            d.generics.retain(|_| k.next().expect("one each"));
            let mut k = f.generics.iter().map(|g| !gone.contains(g));
            d.bounds.retain(|_| k.next().unwrap_or(true));
            d.ret = Some(text());
            d.body = ex(ExprKind::Block(as_block(body)), span);
            out.push(d);
        }
    }
    for what in ["create", "patch", "said"] {
        let mut d = f.clone();
        d.name = format!("{}__{what}", f.name);
        if let Some(o) = &mut d.owner {
            o.method = format!("{}__{what}", o.method);
        }
        d.contracts = Vec::new();
        d.attrs = Vec::new();
        // A slot: what it takes, and the types of what else it is given.
        let given = |p: &crate::ast::Param, twice: bool, more: Vec<TypeExpr>, page: bool| {
            let TypeExpr::Fn {
                params, ret, span, ..
            } = &p.ty
            else {
                unreachable!("a slot")
            };
            let mut all = params.clone();
            if twice {
                all.extend(params.clone());
            }
            all.extend(more);
            TypeExpr::Fn {
                params: all,
                ret: if page { ret.clone() } else { None },
                effects: dom(*span),
                span: *span,
            }
        };
        let place_types = vec![text(), text(), text(), named("Int", span)];
        for (p, s) in d.params.iter_mut().zip(&is_slot) {
            p.labelled = false;
            if *s {
                p.ty = match what {
                    "create" => given(p, false, vec![text(), text()], false),
                    "patch" => given(p, true, place_types.clone(), false),
                    _ => given(p, false, vec![strings(span), text()], true),
                };
            }
        }
        if what == "said" {
            d.params.push(param("ayu_segs0", strings(span)));
            d.params.push(param("ayu_at0", text()));
            d.effects = dom(span);
            let segs = ex(ExprKind::Var("ayu_segs0".into()), span);
            d.body = g.said(&node, &segs, &place.at);
            if let Some(k) = kept {
                let had = k.had(&f.params[0].name, &place.at);
                d.body = k.apart(&had, d.body, false);
            }
            d.body = ex(ExprKind::Block(as_block(d.body)), span);
            out.push(d);
            continue;
        }
        if what == "patch" {
            for (p, s) in f.params.iter().zip(&is_slot) {
                let mut p = p.clone();
                p.labelled = false;
                p.name = new_name(&p.name);
                if *s {
                    p.ty = given(&p, false, vec![text(), text()], false);
                }
                d.params.push(p);
            }
        }
        d.params.push(param("ayu_at0", text()));
        d.params.push(param("ayu_key0", text()));
        if what == "patch" {
            d.params.push(param("ayu_parent0", text()));
            d.params.push(param("ayu_index0", named("Int", span)));
        }
        let keep: Vec<bool> = f.generics.iter().map(|g| !gone.contains(g)).collect();
        let mut k = keep.iter();
        d.generics.retain(|_| *k.next().expect("one each"));
        let mut k = keep.iter();
        d.bounds.retain(|_| *k.next().unwrap_or(&true));
        d.ret = None;
        d.effects = dom(span);
        d.body = if what == "create" {
            g.create(&node, &place, false)
        } else {
            g.patch(&node, &place)
        };
        if let Some(k) = kept {
            let v = |n: &str| ex(ExprKind::Var(n.into()), span);
            let state = v(&f.params[0].name);
            d.body = if what == "create" {
                let made = q(
                    &format!(
                        "let ayu_e = {}make(ayu_hole(0))\nbrowser.g_keep(ayu_hole(1), ayu_e)\nayu_e",
                        k.prefix
                    ),
                    &[&state, &place.at],
                );
                k.apart(&made, d.body, false)
            } else {
                let body = k.apart(&v("ayu_e1"), d.body, true);
                let body = k.apart(&v("ayu_e0"), body, false);
                q(
                    &format!(
                        "let ayu_e0 = ayu_hole(0)\nlet ayu_e1 = {}step(ayu_e0, ayu_hole(1), ayu_hole(2))\nbrowser.g_keep(ayu_hole(3), ayu_e1)\nayu_hole(4)",
                        k.prefix
                    ),
                    &[
                        &k.had(&f.params[0].name, &place.at),
                        &v(&new_name(&f.params[0].name)),
                        &state,
                        &place.at,
                        &body,
                    ],
                )
            };
        }
        d.body = ex(ExprKind::Block(as_block(d.body)), span);
        out.push(d);
    }
    Ok(out)
}

/// `browser.page_app(first, view, opened)` in `e`.
fn find_app(e: &mut Expr) -> Option<&mut Expr> {
    if matches!(&e.kind, ExprKind::Call(n, args) if n == "std/browser.page_app" && args.len() == 3)
    {
        return Some(e);
    }
    crate::updates::children_mut(e)
        .into_iter()
        .find_map(find_app)
}

/// Where the app that `main` returns is made.
pub enum Home {
    /// In the main package: `main`, or a function it calls.
    Here(String),
    /// In a function that `main` calls of the package named.
    In(String, String),
    Nowhere,
}

/// Finds the call of `browser.page_app` that makes `main`'s app, in `main` or
/// in a function it calls. A server that draws the page (`browser.pages`)
/// calls that function too, so it is in a package of both.
pub fn home(items: &[Item], loaded: &[Item]) -> Home {
    let makes = |i: &Item, name: &str| {
        matches!(i, Item::Fn(f) if f.name == name
            && f.owner.is_none()
            && !f.prelude
            && find_app(&mut f.body.clone()).is_some())
    };
    if items.iter().any(|i| makes(i, "main")) {
        return Home::Here("main".into());
    }
    let main = items.iter().find_map(|i| match i {
        Item::Fn(f) if f.name == "main" && f.owner.is_none() => Some(f),
        _ => None,
    });
    let mut calls = Vec::new();
    if let Some(f) = main {
        called(&f.body, &mut calls);
    }
    for name in calls {
        if items.iter().any(|i| makes(i, &name)) {
            return Home::Here(name);
        }
        let of = loaded.iter().find_map(|i| match i {
            Item::Fn(f) if !f.package.starts_with("std/") && makes(i, &name) => Some(&f.package),
            _ => None,
        });
        if let Some(of) = of {
            let short = name[of.len() + 1..].to_string();
            return Home::In(of.clone(), short);
        }
    }
    Home::Nowhere
}

/// The names of the functions called in `e`, in the order they are written.
fn called(e: &Expr, out: &mut Vec<String>) {
    if let ExprKind::Call(n, _) = &e.kind {
        out.push(n.clone());
    }
    for c in crate::updates::children(e) {
        called(c, out);
    }
}

/// Says of a program whose `main` returns an app, made where [`home`] does
/// not find it, that its page has no code of its own.
pub fn nowhere(items: &[Item]) {
    let gives = items.iter().any(|i| {
        matches!(i, Item::Fn(f) if f.name == "main" && f.owner.is_none()
            && matches!(&f.ret, Some(TypeExpr::Named(n, _, _)) if n == "std/browser.App"))
    });
    if gives {
        by_view("neither `main` nor a function it calls has the call of `browser.page_app`");
    }
}

/// Makes the page of the app that the function `at` of the package `items`
/// makes one updated by code of its own, when it is of parts. `loaded` is what
/// the other packages hold. Gives what the main package gets for it, and
/// `beside` says whether that asks a server or the browser for something.
pub fn add(
    items: &mut Vec<Item>,
    loaded: &mut Vec<Item>,
    at: &str,
    beside_asks: bool,
) -> Vec<Item> {
    let at = items
        .iter()
        .position(|i| matches!(i, Item::Fn(f) if f.name == at && f.owner.is_none()))
        .expect("the function that makes the app");
    let Item::Fn(main) = &mut items[at] else {
        unreachable!("a function")
    };
    let app = find_app(&mut main.body).expect("the app");
    let ExprKind::Call(_, args) = &app.kind else {
        unreachable!("a call")
    };
    let (given, opened) = (args[1].clone(), args[2].clone());
    let view = match &given.kind {
        ExprKind::Var(view) => view.clone(),
        // `App.view`: a function of the program that calls it.
        ExprKind::Field(of, name)
            if let ExprKind::Ctor(ty, none) = &of.kind
                && none.is_empty()
                && !generic(items, loaded, ty) =>
        {
            let (ty, name, span) = (ty.clone(), name.clone(), given.span);
            items.push(page_of(&ty, &name, span));
            PAGE.to_string()
        }
        _ => {
            by_view("its `view` is not given as a function's name, as in `view` or `App.view`");
            return Vec::new();
        }
    };
    let does = if !ignores_address(items, &opened) {
        Does::Hears
    } else if beside_asks || crate::updates::asks(items, loaded) {
        Does::Asks
    } else {
        Does::Nothing
    };
    match written(items, loaded, &view) {
        Ok((state, mine, theirs, (lines, lets))) => {
            items.extend(mine);
            loaded.extend(theirs);
            let Item::Fn(main) = &mut items[at] else {
                unreachable!("main")
            };
            let app = find_app(&mut main.body).expect("the app");
            let ExprKind::Call(name, args) = &mut app.kind else {
                unreachable!("a call")
            };
            *name = "std/browser.page_app_of".into();
            let [draw, fix, said] = ["create", "patch", "said"]
                .map(|w| ex(ExprKind::Var(format!("{view}__{w}")), args[1].span));
            let _ = state;
            let opened = args.pop().expect("opened");
            args.truncate(1);
            args.extend([draw, fix, said]);
            // What the page never does is not in it.
            match does {
                Does::Nothing => *name = "std/browser.page_app_still".into(),
                Does::Asks => *name = "std/browser.page_app_here".into(),
                Does::Hears => args.push(opened),
            }
            // (Read by `package::add_app_dispatch`.)
            let mark = if does == Does::Nothing {
                "fn ayu_derived_lean() -> Int = 0\n"
            } else {
                "fn ayu_derived_parts() -> Int = 0\n"
            };
            let tokens = lexer::lex(mark).expect("it lexes");
            crate::updates::set_lean(does == Does::Nothing);
            crate::updates::report(&lets, None);
            eprintln!("updates: the page is updated by its parts' own code");
            for line in lines {
                eprintln!("updates: {line}");
            }
            parser::parse(tokens, mark).expect("it parses").items
        }
        Err(why) => {
            by_view(&why);
            Vec::new()
        }
    }
}

/// Says that the page has no code of its own, and why.
fn by_view(why: &str) {
    crate::updates::report(&[], Some(why));
    eprintln!("updates: the page of parts is drawn by `view` for every change: {why}");
}

/// The function made for an app whose `view` is a type's operation.
const PAGE: &str = "ayu_page";

/// `fn ayu_page(s: T) -> html.Html[T] = s.name()`.
fn page_of(ty: &str, name: &str, span: Span) -> Item {
    let src = format!("fn {PAGE}(s: T) -> Html[T] = s.{name}()\n");
    let tokens = lexer::lex(&src).expect("it lexes");
    let mut made = parser::parse(tokens, &src).expect("it parses").items;
    let Some(Item::Fn(mut f)) = made.pop() else {
        unreachable!("a function")
    };
    let of = named(ty, span);
    f.params[0].ty = of.clone();
    f.ret = Some(TypeExpr::Named("std/html.Html".into(), vec![of], span));
    f.span = span;
    f.body.walk_mut(&mut |x| x.span = span);
    Item::Fn(f)
}

/// Whether the type `ty` takes arguments (or is not found).
fn generic(items: &[Item], loaded: &[Item], ty: &str) -> bool {
    items
        .iter()
        .chain(loaded)
        .find_map(|i| match i {
            Item::Struct(s) if s.name == ty => Some(!s.generics.is_empty()),
            Item::Enum(e) if e.name == ty => Some(!e.generics.is_empty()),
            _ => None,
        })
        .unwrap_or(true)
}

/// What a page does beside changing by its own events.
#[derive(PartialEq, Clone, Copy)]
enum Does {
    Nothing,
    /// It asks a server, waits, or has the browser do something.
    Asks,
    /// Its `opened` hears its address, too.
    Hears,
}

/// Whether `opened` gives back the app it is given: `fn opened(a, _) = a`.
fn ignores_address(items: &[Item], opened: &Expr) -> bool {
    // (A parameter written `_` is a `match` of one arm around the body.)
    fn gives(param: &str, body: &Expr) -> bool {
        match &plain(body).kind {
            ExprKind::Var(v) => v == param,
            ExprKind::Match(_, arms) if arms.len() == 1 => gives(param, &arms[0].body),
            _ => false,
        }
    }
    match &plain(opened).kind {
        ExprKind::Var(n) => items.iter().any(|i| {
            matches!(i, Item::Fn(f) if f.name == *n
                && f.owner.is_none()
                && f.params.len() == 2
                && gives(&f.params[0].name, &f.body))
        }),
        ExprKind::Lambda { params, body, .. } => params.len() == 2 && gives(&params[0].0, body),
        _ => false,
    }
}

/// A parameter that a part's page is given markup by: the method, how many
/// arguments it takes, and which of them this is.
type ContentAt = (String, usize, usize);

/// Those of `fns` whose parameters of `at` are functions that give the page
/// instead of the page: what is between a part's tags is then drawn and
/// changed by code of its own, as the page's other markup is.
fn slotted(fns: &[FnDecl], at: &HashSet<ContentAt>) -> Vec<FnDecl> {
    let mut fns = fns.to_vec();
    for f in &mut fns {
        let Some((m, n)) = method_of(f) else { continue };
        for i in 0..n {
            let p = &mut f.params[i + 1];
            let Some((page, _)) = markup(&p.ty) else {
                continue;
            };
            if !at.contains(&(m.clone(), n, i)) {
                continue;
            }
            let name = p.name.clone();
            p.ty = TypeExpr::Fn {
                params: Vec::new(),
                ret: Some(Box::new(page)),
                effects: Vec::new(),
                span: p.span,
            };
            f.body.walk_mut(&mut |x| {
                if matches!(&x.kind, ExprKind::Var(v) if *v == name) {
                    x.kind = ExprKind::Call(name.clone(), Vec::new());
                }
            });
        }
    }
    fns
}

/// The page's type where `t` is one or an array of them, and whether it is an
/// array.
fn markup(t: &TypeExpr) -> Option<(TypeExpr, bool)> {
    match t {
        _ if is_page(t) => Some((t.clone(), false)),
        TypeExpr::Named(n, args, _) if n == "Array" && args.len() == 1 && is_page(&args[0]) => {
            Some((args[0].clone(), true))
        }
        _ => None,
    }
}

fn method_of(f: &FnDecl) -> Option<(String, usize)> {
    let o = f.owner.as_ref().filter(|o| o.has_self)?;
    Some((o.method.clone(), f.params.len() - 1))
}

/// The parameters that [`slotted`] may change: a part shows them only as
/// `${content}`, and every call of the name writes the markup there. Several
/// are all that an element holds, or all that is given on to another part.
fn contents(fns: &[&FnDecl]) -> HashSet<ContentAt> {
    let (mut at, mut not) = (HashSet::new(), HashSet::new());
    for f in fns {
        let method = method_of(f);
        for (i, p) in f.params.iter().skip(1).enumerate() {
            let Some((m, n)) = method.clone() else { break };
            let Some((_, many)) = markup(&p.ty) else {
                continue;
            };
            let is_it = |x: &Expr| {
                matches!(&x.kind, ExprKind::Call(c, xs) if c == "std/html.nodes"
                    && matches!(xs.first().map(|x| &x.kind), Some(ExprKind::Var(v)) if *v == p.name))
            };
            let alone = |x: &Expr| matches!(&x.kind, ExprKind::List(xs) if matches!(xs.as_slice(), [only] if is_it(only)));
            let (mut all, mut shown) = (0, 0);
            let mut inner = HashSet::new();
            locals(&f.body, &mut inner);
            f.body.clone().walk_mut(&mut |x| match &x.kind {
                ExprKind::Var(v) if *v == p.name => all += 1,
                ExprKind::Call(..) if !many && is_it(x) => shown += 1,
                ExprKind::Call(c, xs)
                    if many && c == "std/html.element" && xs.get(2).is_some_and(alone) =>
                {
                    shown += 1
                }
                ExprKind::Call(c, xs) if many && c == PLACES && xs.first().is_some_and(alone) => {
                    shown += 1
                }
                _ => {}
            });
            if all == shown && !inner.contains(&p.name) {
                at.insert((m, n, i));
            } else {
                not.insert((m, n, i));
            }
        }
        f.body.clone().walk_mut(&mut |x| {
            let ExprKind::Method(_, m, args) = &x.kind else {
                return;
            };
            for (i, a) in args.iter().enumerate() {
                let a = match &a.kind {
                    ExprKind::Labelled(_, a) => a,
                    _ => a,
                };
                let written = matches!(&a.kind, ExprKind::Call(n, _) if n == crate::tags::CONTENT);
                if !written {
                    not.insert((m.clone(), args.len(), i));
                }
            }
        });
    }
    at.retain(|x| !not.contains(x));
    at
}

/// The functions that give pages, as the package `pkg` names them.
fn table_of(mine: &[FnDecl], theirs: &[FnDecl], pkg: &str) -> Pages {
    let mut fns: HashMap<String, Vec<Slots>> = HashMap::new();
    for f in mine.iter().chain(theirs) {
        let key = match &f.owner {
            Some(o) if o.has_self => format!(".{}", o.method),
            Some(_) => continue,
            None => f.name.clone(),
        };
        let skip = usize::from(f.owner.as_ref().is_some_and(|o| o.has_self));
        let s: Slots = f.params.iter().skip(skip).map(|p| slot(&p.ty)).collect();
        if f.owner.is_none() && f.package == pkg && !pkg.is_empty() {
            let short = f.name.rsplit(['.', ':']).next().unwrap_or(&f.name);
            fns.entry(short.to_string()).or_default().push(s.clone());
        }
        fns.entry(key).or_default().push(s);
    }
    Pages { fns }
}

/// [`table_of`] of each package that has one of them, made once.
fn tables(mine: &[FnDecl], theirs: &[FnDecl]) -> HashMap<String, Pages> {
    let mut all = HashMap::new();
    for f in mine.iter().chain(theirs) {
        if !all.contains_key(&f.package) {
            all.insert(f.package.clone(), table_of(mine, theirs, &f.package));
        }
    }
    all
}

/// The functions of a program that is a page (its `main` makes an app) which
/// work out all their lets again at every change, and why: what `ayu lint`
/// says of `items`, loaded as for any program (`page_lets`).
pub(crate) fn lets_redone(items: Vec<Item>) -> Vec<(FnDecl, Redone)> {
    let named = |n: &str| n.contains(['.', ':']);
    let (loaded, mut mine): (Vec<Item>, Vec<Item>) = items.into_iter().partition(|i| match i {
        Item::Fn(f) => f.prelude || !f.package.is_empty(),
        Item::Struct(s) => named(&s.name),
        Item::Enum(e) => named(&e.name),
        _ => false,
    });
    // (A package that `main` calls for its app is linted on its own.)
    let app = mine.iter_mut().any(|i| match i {
        Item::Fn(f) => f.test.is_none() && find_app(&mut f.body).is_some(),
        _ => false,
    });
    if !app {
        return Vec::new();
    }
    let mut out = Vec::new();
    for i in &mine {
        let Item::Fn(f) = i else { continue };
        let Some(ret) = f.ret.as_ref().filter(|t| is_page(t) && f.test.is_none()) else {
            continue;
        };
        let mut page = f.clone();
        page.body = without_returns(&f.body, ret);
        let mut why = None;
        crate::updates::keep_lets(&mine, &loaded, &page, "ayu_kept_", &mut why);
        out.extend(why.map(|w| (page, w)));
    }
    out
}

/// The type of the app's value, the functions written for the program and for
/// its packages, and what the build says of what they keep.
type Written = (TypeExpr, Vec<Item>, Vec<Item>, (Vec<String>, Vec<String>));

fn written(items: &[Item], loaded: &[Item], view: &str) -> Res<Written> {
    let page_fn = |i: &Item| match i {
        Item::Fn(f)
            if f.ret.as_ref().is_some_and(is_page)
                && f.test.is_none()
                && !f.prelude
                && !f.package.starts_with("std/") =>
        {
            let mut f = f.clone();
            f.body = without_returns(&f.body, f.ret.as_ref().expect("a page"));
            Some(f)
        }
        _ => None,
    };
    let mut mine: Vec<FnDecl> = items.iter().filter_map(page_fn).collect();
    let mut theirs: Vec<FnDecl> = loaded.iter().filter_map(page_fn).collect();
    let mut at = contents(&mine.iter().chain(&theirs).collect::<Vec<_>>());
    loop {
        let (a, b) = (slotted(&mine, &at), slotted(&theirs, &at));
        let named = tables(&a, &b);
        let bad = a
            .iter()
            .chain(&b)
            .find(|f| !at.is_empty() && beside(f, &named[&f.package], None, false).is_err());
        let Some(bad) = bad else {
            (mine, theirs) = (a, b);
            break;
        };
        // (Its content is drawn from its value. Where what fails takes none,
        // no content is a function: the page has no code of its own for
        // another reason, or has it only so.)
        let own = method_of(bad).filter(|(m, n)| at.iter().any(|x| x.0 == *m && x.1 == *n));
        at.retain(|x| own.as_ref().is_some_and(|(m, n)| x.0 != *m || x.1 != *n));
    }
    let Some(root) = mine.iter().find(|f| f.name == view && f.params.len() == 1) else {
        return Err("`view` is not a function of the program".into());
    };
    let state = root.params[0].ty.clone();
    let named = tables(&mine, &theirs);
    let mut said = (Vec::new(), Vec::new());
    let kept: Vec<Option<Kept>> = mine
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let prefix = format!("ayu_kept{i}_");
            let mut why = None;
            let lets = crate::updates::keep_lets(items, loaded, f, &prefix, &mut why);
            said.0.extend(why.map(|w| {
                format!(
                    "{}: its lets are worked out whole at every change: {} (line {})",
                    w.page, w.reason, w.span.line
                )
            }));
            lets.map(|lets| Kept { prefix, lets })
        })
        .collect();
    let drops = mine
        .iter()
        .zip(&kept)
        .any(|(f, k)| k.is_some() && f.name != view);
    for k in kept.iter().flatten() {
        said.0.extend(k.lets.said.0.iter().cloned());
        said.1.extend(k.lets.said.1.iter().cloned());
    }
    let mut ours = Vec::new();
    for (f, k) in mine.iter().zip(kept) {
        let fns = beside(f, &named[&f.package], k.as_ref(), drops)?;
        ours.extend(fns.into_iter().map(Item::Fn));
        ours.extend(k.into_iter().flat_map(|k| k.lets.fns));
    }
    let mut out = Vec::new();
    for f in &theirs {
        let fns = beside(f, &named[&f.package], None, drops)?;
        out.extend(fns.into_iter().map(Item::Fn));
    }
    Ok((state, ours, out, said))
}
