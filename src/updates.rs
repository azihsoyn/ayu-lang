//! What a page's functions work out, kept from one value of the app to the
//! next (SPEC §10.4, "Compiled updates").
//!
//! A function of a page (`src/parts.rs`) works out lets and gives markup that
//! reads them. [`keep_lets`] writes the code that keeps the lets, and works
//! out the next from the last: by comparing the two values, and where a let is
//! a `filter`, a `sort_by(..).take(k)` or their like of a list, by following
//! what changed in the list.

use crate::ast::{BinOp, Block, Expr, ExprKind, FnDecl, Item, PatternKind, Stmt, TypeExpr, UnOp};
use crate::error::Span;
use crate::{lexer, parser};

/// Where the bits of a list field's elements start: field `i`'s is
/// `1 << (ITEMS + i)`.
const ITEMS: usize = 20;

fn show() -> bool {
    std::env::var_os("AYU_SHOW_UPDATES").is_some()
}

/// What the last build said of its page's updates, as JSON (`updates.json`
/// beside a page built for the web).
static LAST: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// What the last build said of its page's updates, as JSON, if it built a page.
pub fn last_report() -> Option<String> {
    LAST.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Whether the last build's page is of an app that only changes its page:
/// asks nothing and listens to nothing (its runtime is `web::lean`).
static LEAN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the last build's page is of a lean app (see [`LEAN`]); asking
/// forgets it.
pub fn last_lean() -> bool {
    LEAN.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// Whether the program being built is a page, updated by code of its own
/// (`ayu build --target web` without `--vdom`): see [`derive_pages`].
static PAGES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Builds the next programs as pages updated by code of their own, where
/// `main` makes an app; or not, for any other build (a test or a run has no
/// page to draw).
pub fn derive_pages(on: bool) {
    PAGES.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the program being built is a page updated by code of its own.
pub fn deriving_pages() -> bool {
    PAGES.load(std::sync::atomic::Ordering::Relaxed)
}

/// Writes what the build says of the page's updates: `lets`, what each of its
/// functions keeps, or `why` the page is drawn by `view`.
pub(crate) fn report(lets: &[String], why: Option<&str>) {
    let json = format!(
        "{{\n  \"own_code\": {},\n  \"why_not\": {},\n  \"lets\": [{}]\n}}\n",
        why.is_none(),
        why.map_or("null".into(), |w| json_str(&strip_ticks(w))),
        lets.iter()
            .map(|l| format!("\n    {l}"))
            .collect::<Vec<_>>()
            .join(",")
    );
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(json);
}

fn find_fn<'a>(items: &'a [Item], name: &str) -> Option<&'a FnDecl> {
    items.iter().find_map(|i| match i {
        Item::Fn(f) if f.name == name && f.owner.is_none() => Some(f),
        _ => None,
    })
}

/// The tail of a block, through blocks without statements.
pub(crate) fn plain(e: &Expr) -> &Expr {
    match &e.kind {
        ExprKind::Block(Block {
            stmts,
            tail: Some(t),
            ..
        }) if stmts.iter().all(crate::tags::says_type) => plain(t),
        _ => e,
    }
}

/// Whether two expressions are the same name or chain of fields (`r.id`).
/// A key written `key r.id` is the text `"${r.id}"`, which, for the types a
/// key can be (`String`, `Int`), is the key `r.id` makes.
fn same_path(a: &Expr, b: &Expr) -> bool {
    let unwrap = |e: &Expr| -> Expr {
        match &plain(e).kind {
            ExprKind::Template(parts) if parts.len() == 1 => parts[0].clone(),
            _ => plain(e).clone(),
        }
    };
    let (a, b) = (unwrap(a), unwrap(b));
    match (&a.kind, &b.kind) {
        (ExprKind::Var(x), ExprKind::Var(y)) => x == y,
        (ExprKind::Field(x, f), ExprKind::Field(y, g)) => f == g && same_path(x, y),
        _ => false,
    }
}

/// `t` as the program writes it: a standard package's type by the name its
/// import gives it (`std/html.Html` is `html.Html`). `None` for a type the
/// program cannot name (a package's private one).
fn type_text(t: &TypeExpr) -> Option<String> {
    match t {
        TypeExpr::Named(n, args, _) if !n.contains(':') => {
            let n = match n.strip_prefix("std/") {
                Some(rest) => rest.rsplit_once('/').map_or(rest, |(_, last)| last),
                None if n.contains('/') => return None,
                None => n,
            };
            if args.is_empty() {
                Some(n.to_string())
            } else {
                let args: Option<Vec<String>> = args.iter().map(type_text).collect();
                Some(format!("{n}[{}]", args?.join(", ")))
            }
        }
        _ => None,
    }
}

/// `T` where `t` is `name[T]`.
fn argument_of(t: &str, name: &str) -> Option<String> {
    match type_expr(t)? {
        TypeExpr::Named(n, args, _) if n == name && args.len() == 1 => type_text(&args[0]),
        _ => None,
    }
}

/// `T` where `t` is `Array[T]`.
fn array_of(t: &str) -> Option<String> {
    argument_of(t, "Array")
}

/// The type `text` writes (the inverse of [`type_text`]).
fn type_expr(text: &str) -> Option<TypeExpr> {
    let src = format!("fn ayu_t(x: {text}) {{}}");
    let tokens = lexer::lex(&src).ok()?;
    let program = parser::parse(tokens, &src).ok()?;
    match program.items.into_iter().next()? {
        Item::Fn(f) => f.params.into_iter().next().map(|p| p.ty),
        _ => None,
    }
}

struct Gen {
    state: String,
    state_type: String,
    /// The state's fields, by bit.
    fields: Vec<(String, TypeExpr)>,
    holes: Vec<Expr>,
    /// The types that compare (the built-in ones, and the program's structs
    /// and enums that derive `Eq`): a loop over one skips the elements equal
    /// to what they were.
    eq_types: Vec<String>,
    /// The program's structs, with each field's type as the program writes
    /// it: what a function given to `map` gives is read from its body.
    struct_fields: Vec<(String, Vec<(String, String)>)>,
    /// The program's functions that say what they give, with its type.
    fn_types: Vec<(String, String)>,
    /// `view`'s `let`s before its markup: name, hole, what it reads.
    lets: Vec<(String, usize, u64)>,
    /// The element type of each of those `let`s that is a list, as far as
    /// its annotation or its value says.
    let_items: Vec<(String, String)>,
    /// The types of `view`'s `let`s, when each is written: then they are
    /// worked out once for a state and are part of the environment,
    /// `((state, a), b)`, before any loop's element.
    let_types: Option<Vec<String>>,
    /// The first of the lets whose type is not known.
    unseen: Option<usize>,
    /// When `view`'s lets follow a list by its changes (see [`IncPlan`]):
    /// the environment's parts after the state, by name and type.
    env_slots: Option<Vec<(String, String)>>,
    /// Why the lets do not follow a list, when one is a filter of it.
    inc_why: Option<String>,
}

impl Gen {
    fn of(
        items: &[Item],
        state: String,
        state_type: String,
        fields: Vec<(String, TypeExpr)>,
    ) -> Gen {
        Gen {
            state,
            state_type,
            fields,
            holes: Vec::new(),
            struct_fields: items
                .iter()
                .filter_map(|i| match i {
                    Item::Struct(s) if s.generics.is_empty() => Some((
                        s.name.clone(),
                        s.fields
                            .iter()
                            .filter_map(|f| Some((f.name.clone(), type_text(&f.ty)?)))
                            .collect(),
                    )),
                    _ => None,
                })
                .collect(),
            fn_types: items
                .iter()
                .filter_map(|i| match i {
                    Item::Fn(f) if f.owner.is_none() && f.generics.is_empty() => {
                        Some((f.name.clone(), type_text(f.ret.as_ref()?)?))
                    }
                    _ => None,
                })
                .collect(),
            // The types that compare: the built-in ones, and the program's
            // structs and enums that derive `Eq`.
            eq_types: ["Int", "Float", "Bool", "Char", "String"]
                .into_iter()
                .map(String::from)
                .chain(items.iter().filter_map(|i| match i {
                    Item::Struct(s)
                        if s.generics.is_empty() && s.derives.iter().any(|(d, _)| d == "Eq") =>
                    {
                        Some(s.name.clone())
                    }
                    Item::Enum(e)
                        if e.generics.is_empty() && e.derives.iter().any(|(d, _)| d == "Eq") =>
                    {
                        Some(e.name.clone())
                    }
                    _ => None,
                }))
                .collect(),
            lets: Vec::new(),
            let_items: Vec::new(),
            let_types: None,
            unseen: None,
            env_slots: None,
            inc_why: None,
        }
    }

    /// Reads `view`'s lets: their holes, types and what each reads.
    fn read_lets(&mut self, view_lets: &[(String, Option<TypeExpr>, Expr)]) {
        let g = self;
        for (name, ty, value) in view_lets {
            let (name, ty, value) = (name, ty, value);
            let written = ty
                .as_ref()
                .and_then(type_text)
                .or_else(|| g.infer_let(value));
            if written.is_none() {
                g.unseen.get_or_insert(g.lets.len());
            }
            g.let_types = match (g.let_types.take(), written) {
                (Some(mut ts), Some(t)) => {
                    ts.push(t);
                    Some(ts)
                }
                (None, Some(t)) if g.lets.is_empty() => Some(vec![t]),
                _ => None,
            };
            let item = match ty {
                Some(TypeExpr::Named(arr, targs, _)) if arr == "Array" && targs.len() == 1 => {
                    type_text(&targs[0])
                }
                _ => g
                    .item_type(value)
                    .or_else(|| array_of(&g.body_type(value, &g.view_names())?)),
            };
            if let Some(item) = item {
                g.let_items.push((name.clone(), item));
            }
            let reads = g.reads(value);
            g.holes.push(value.clone());
            g.lets.push((name.clone(), g.holes.len() - 1, reads));
        }
    }
}

/// HTML's escaping of text and attribute values, as `std/html` does it.
pub(crate) fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub(crate) const VOID: [&str; 13] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

impl Gen {
    /// Every field's bit, and every list field's elements' bit.
    fn all_fields(&self) -> u64 {
        let n = self.fields.len();
        ((1u64 << n) - 1) | (((1u64 << n) - 1) << ITEMS)
    }

    /// The bits `e` reads: a field of the state, the whole state, a `let`
    /// of `view`, or a loop's element.
    fn reads(&self, e: &Expr) -> u64 {
        match &e.kind {
            ExprKind::Field(inner, f) => {
                if let ExprKind::Var(v) = &inner.kind
                    && *v == self.state
                {
                    return match self.fields.iter().position(|(n, _)| n == f) {
                        Some(i) => 1 << i,
                        None => self.all_fields(),
                    };
                }
                self.reads(inner)
            }
            ExprKind::Var(v) => {
                if *v == self.state {
                    return self.all_fields();
                }
                self.lets
                    .iter()
                    .rev()
                    .find(|(n, _, _)| n == v)
                    .map_or(0, |(_, _, r)| *r)
            }
            _ => children(e)
                .into_iter()
                .fold(0, |acc, c| acc | self.reads(c)),
        }
    }

    /// What is kept: its type, and how a function takes it apart.
    fn env(&self) -> (String, String) {
        // The state and the lets, as a balanced tuple: its depth grows as
        // the log of how many there are, under the type checker's limit.
        let mut tys = vec![self.state_type.clone()];
        let mut pats = vec![self.state.clone()];
        if let Some(slots) = &self.env_slots {
            for (name, t) in slots {
                tys.push(t.clone());
                pats.push(name.clone());
            }
        } else if let Some(ts) = &self.let_types {
            for ((name, _, _), t) in self.lets.iter().zip(ts) {
                tys.push(t.clone());
                pats.push(name.clone());
            }
        }
        (balanced(&tys), balanced(&pats))
    }

    fn item_type(&self, list: &Expr) -> Option<String> {
        match &plain(list).kind {
            ExprKind::Field(of, field) if matches!(&of.kind, ExprKind::Var(v) if *v == self.state) =>
            {
                let i = self.fields.iter().position(|(n, _)| n == field)?;
                match &self.fields[i].1 {
                    TypeExpr::Named(arr, targs, _) if arr == "Array" && targs.len() == 1 => {
                        type_text(&targs[0])
                    }
                    _ => None,
                }
            }
            ExprKind::Method(recv, m, args) => match m.as_str() {
                "enumerate" => Some(format!("(Int, {})", self.item_type(recv)?)),
                "map" if args.len() == 1 => self.map_item(recv, &args[0]),
                "filter" | "reverse" | "sort" | "sort_by" | "take" | "skip" | "window" => {
                    self.item_type(recv)
                }
                _ => None,
            },
            ExprKind::Var(v) => self
                .let_items
                .iter()
                .rev()
                .find(|(n, _)| n == v)
                .map(|(_, t)| t.clone()),
            _ => None,
        }
    }

    /// The state and `view`'s lets that are lists, with their types.
    fn view_names(&self) -> Vec<(String, String)> {
        let mut names = vec![(self.state.clone(), self.state_type.clone())];
        for (n, t) in &self.let_items {
            names.push((n.clone(), format!("Array[{t}]")));
        }
        names
    }
}

/// How a let of `view` follows a list of the state by its changes (stage
/// one of the delta IR, an experiment): a filter of the list, kept as its
/// count; `sum_by` of such a filter; `sort_by(c).take(k)` of one, kept as
/// the whole sorted list and its first `k`; any other let is worked out
/// again from the others, and may use a filter only as `len()`.
enum LetKind {
    Filter {
        src: Src,
        pred: usize,
    },
    /// `map(f)`: like a filter, kept as its count, its changes those of
    /// its list through `f`.
    Map {
        src: Src,
        f: usize,
    },
    SumBy {
        src: Src,
        key: usize,
        value: usize,
    },
    TopK {
        src: Src,
        cmp: usize,
        k: usize,
    },
    /// `sort_by(cmp).window(from, n)`: the sorted list kept as runs, from
    /// which the window is taken again where the list changes or where a
    /// message changes `from` or `n` only.
    Window {
        src: Src,
        cmp: usize,
        from: usize,
        n: usize,
    },
    /// `any(p)` (`all` false) or `all(p)`, kept as how many elements
    /// match (do not match, for `all`).
    Any {
        src: Src,
        pred: usize,
        all: bool,
        item: String,
    },
    /// `fold(init, fn(a, x) { a + h(x) })` (or `a - h(x)`): a sum, which
    /// a change moves by `h` of what came less `h` of what went.
    Sum {
        src: Src,
        init: usize,
        h: usize,
        minus: bool,
    },
    /// `fold(init, fn(a, x) { if h(x) > a { h(x) } else { a } })`: the
    /// greatest (or least) of `h` and `init`, kept as the first of the
    /// values of `h` in order, which a change moves.
    Extreme {
        src: Src,
        init: usize,
        max: bool,
    },
    /// `hits.window(from, n)` of a filter of a list of the state: the
    /// filter is kept with its places (as for a `$for`), and the window is
    /// taken from what it keeps, for every message.
    Places {
        list: String,
        hole: usize,
    },
    Other {
        hole: usize,
    },
}

/// A list the lets follow: a list of the state, or a filter of one (a let,
/// or one with no name, `list.filter(p).filter(q)`).
#[derive(Clone)]
enum Src {
    Field(String),
    Let(String),
}

impl Src {
    /// The list, where the environment is made.
    fn list(&self, st: &str) -> String {
        match self {
            Src::Field(f) => format!("{st}.{f}"),
            Src::Let(n) => format!("ayu_f_{n}"),
        }
    }

    /// Its change, where the environment steps.
    fn delta(&self) -> String {
        match self {
            Src::Field(f) => format!("ayu_d_{f}"),
            Src::Let(n) => format!("ayu_f_{n}"),
        }
    }
}

struct IncPlan {
    kinds: Vec<(String, LetKind)>,
    slots: Vec<(String, String)>,
    /// The fields the closures read: a message that changes one works
    /// everything out again.
    params: u64,
    /// The fields a window's `from` and `n` read: a message that changes
    /// one takes the window again from the sorted list.
    windows: u64,
    /// The lists followed, by field.
    sources: Vec<usize>,
    filters: Vec<String>,
    /// What each filter (or map) is, to be worked out whole where it is
    /// read as a whole list.
    defs: Vec<(String, Expr)>,
    /// The lets worked out whole for every message, and why.
    whole: Vec<(String, String)>,
    /// What the page reads as a whole list, worked out whole in it.
    page_whole: Vec<String>,
    /// Filter lets of a list of the state that a `$for` goes through:
    /// kept as lists, with which elements they keep, so that what `update`
    /// did to the list is found in them by place (the let, its element,
    /// the field, the hint of the field).
    positional: Vec<(String, String, String, usize)>,
    /// The filters kept with their places that only windows read: kept as
    /// runs (`browser.Sorted`), which a change copies one run of.
    pos_runs: Vec<String>,
}

/// The names of `names` that `e` uses other than as `name.len()`, in order.
fn whole_uses(e: &Expr, names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    fn go(e: &Expr, names: &[String], out: &mut Vec<String>) {
        match &e.kind {
            ExprKind::Method(recv, m, args)
                if m == "len"
                    && args.is_empty()
                    && matches!(&plain(recv).kind, ExprKind::Var(v) if names.contains(v)) => {}
            ExprKind::Var(v) if names.contains(v) => {
                if !out.contains(v) {
                    out.push(v.clone());
                }
            }
            _ => {
                for c in children(e) {
                    go(c, names, out);
                }
            }
        }
    }
    go(e, names, &mut out);
    out
}

/// `e` with each followed list it reads as a whole list (other than as
/// `name.len()`) written out as what it is, down to the lists of the state.
fn whole_lists(e: &mut Expr, defs: &[(String, Expr)]) {
    if let ExprKind::Method(recv, m, args) = &e.kind
        && m == "len"
        && args.is_empty()
        && matches!(&plain(recv).kind, ExprKind::Var(v) if defs.iter().any(|(n, _)| n == v))
    {
        return;
    }
    if let ExprKind::Var(v) = &e.kind
        && let Some((_, d)) = defs.iter().find(|(n, _)| n == v)
    {
        let mut d = d.clone();
        // Down to the lists of the state: within it, even `.len()` is of
        // the list itself.
        whole_all(&mut d, defs);
        *e = d;
        return;
    }
    for c in children_mut(e) {
        whole_lists(c, defs);
    }
}

/// `e` with each list of `renames` it reads as a whole list (other than as
/// `name.len()`) read from the name it is shared under.
fn rename_whole(e: &mut Expr, renames: &[(String, String)]) {
    if let ExprKind::Method(recv, m, args) = &e.kind
        && m == "len"
        && args.is_empty()
        && matches!(&plain(recv).kind, ExprKind::Var(v) if renames.iter().any(|(n, _)| n == v))
    {
        return;
    }
    if let ExprKind::Var(v) = &e.kind
        && let Some((_, to)) = renames.iter().find(|(n, _)| n == v)
    {
        e.kind = ExprKind::Var(to.clone());
        return;
    }
    for c in children_mut(e) {
        rename_whole(c, renames);
    }
}

/// `e` with every followed list written out as what it is.
fn whole_all(e: &mut Expr, defs: &[(String, Expr)]) {
    if let ExprKind::Var(v) = &e.kind
        && let Some((_, d)) = defs.iter().find(|(n, _)| n == v)
    {
        let mut d = d.clone();
        whole_all(&mut d, defs);
        *e = d;
        return;
    }
    for c in children_mut(e) {
        whole_all(c, defs);
    }
}

/// `s` as a JSON string.
fn json_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A report's words without the backticks of code, for JSON.
fn strip_ticks(s: &str) -> String {
    s.replace('`', "")
}

/// `fn(a: Int, x: T) -> Int { a + h }` (or `a - h`, or `h + a`) where `h`
/// does not read `a`: `fn(x: T) -> Int { h }`, and whether it is taken away.
/// A fold of it is a sum, which follows a list by its changes.
fn additive(f: &Expr) -> Option<(Expr, bool)> {
    let ExprKind::Lambda {
        params,
        effects,
        body,
        ..
    } = &plain(f).kind
    else {
        return None;
    };
    let [(acc, _, _), x] = params.as_slice() else {
        return None;
    };
    let mut body = plain(body);
    while let ExprKind::Block(b) = &body.kind {
        if !b.stmts.is_empty() {
            return None;
        }
        body = plain(b.tail.as_deref()?);
    }
    let is_acc = |e: &Expr| matches!(&plain(e).kind, ExprKind::Var(v) if v == acc);
    let (h, minus) = match &body.kind {
        ExprKind::Binary(crate::ast::BinOp::Add, l, r) if is_acc(l) => (r, false),
        ExprKind::Binary(crate::ast::BinOp::Add, l, r) if is_acc(r) => (l, false),
        ExprKind::Binary(crate::ast::BinOp::Sub, l, r) if is_acc(l) => (r, true),
        _ => return None,
    };
    if mentions(h, acc) {
        return None;
    }
    Some((
        Expr {
            kind: ExprKind::Lambda {
                params: vec![x.clone()],
                ret: Some(TypeExpr::Named("Int".into(), vec![], f.span)),
                effects: effects.clone(),
                body: h.clone(),
            },
            span: f.span,
        },
        minus,
    ))
}

/// `fn(a: Int, x: T) -> Int { if e > a { e } else { a } }`, `e` a path
/// from `x` (`x.value`), or any of its other ways round (`a < e`, `>=`, the
/// branches the other way): `fn(x: T) -> Int { e }`, and whether it keeps
/// the greatest (else the least). A fold of it follows a list by its
/// changes, as the first of the values in order.
fn extreme(f: &Expr) -> Option<(Expr, bool)> {
    let ExprKind::Lambda {
        params,
        effects,
        body,
        ..
    } = &plain(f).kind
    else {
        return None;
    };
    let [(acc, _, _), x] = params.as_slice() else {
        return None;
    };
    let tail = |e: &Expr| -> Option<Expr> {
        let mut e = plain(e);
        while let ExprKind::Block(b) = &e.kind {
            if !b.stmts.is_empty() {
                return None;
            }
            e = plain(b.tail.as_deref()?);
        }
        Some(e.clone())
    };
    let body = tail(body)?;
    let ExprKind::If(cond, then, Some(otherwise)) = &body.kind else {
        return None;
    };
    let then = tail(then.tail.as_deref()?)?;
    let otherwise = tail(otherwise)?;
    let is_acc = |e: &Expr| matches!(&plain(e).kind, ExprKind::Var(v) if v == acc);
    // The value of the element, and whether the condition picks it.
    let (e, picked_when_true) = match (is_acc(&then), is_acc(&otherwise)) {
        (false, true) => (then, true),
        (true, false) => (otherwise, false),
        _ => return None,
    };
    if mentions(&e, acc) || !mentions(&e, &x.0) {
        return None;
    }
    use crate::ast::BinOp;
    let ExprKind::Binary(op, l, r) = &plain(cond).kind else {
        return None;
    };
    // The condition as `e op a`.
    let flip = |op: &BinOp| match op {
        BinOp::Lt => Some(BinOp::Gt),
        BinOp::Le => Some(BinOp::Ge),
        BinOp::Gt => Some(BinOp::Lt),
        BinOp::Ge => Some(BinOp::Le),
        _ => None,
    };
    let op = if same_path(l, &e) && is_acc(r) {
        flip(&flip(op)?)?
    } else if is_acc(l) && same_path(r, &e) {
        flip(op)?
    } else {
        return None;
    };
    let greater = matches!(op, BinOp::Gt | BinOp::Ge);
    Some((
        Expr {
            kind: ExprKind::Lambda {
                params: vec![x.clone()],
                ret: Some(TypeExpr::Named("Int".into(), vec![], f.span)),
                effects: effects.clone(),
                body: Box::new(e),
            },
            span: f.span,
        },
        greater == picked_when_true,
    ))
}

/// Whether `e` calls one of `fns`, or one of the methods `methods`.
fn uses_any(e: &Expr, fns: &[&str], methods: &[&str]) -> bool {
    let hit = match &e.kind {
        ExprKind::Call(n, _) | ExprKind::Var(n) => fns.contains(&n.as_str()),
        ExprKind::Method(_, m, _) => methods.contains(&m.as_str()),
        _ => false,
    };
    hit || children(e).into_iter().any(|c| uses_any(c, fns, methods))
}

/// Says whether the page being built is of a lean app (see [`LEAN`]).
pub(crate) fn set_lean(lean: bool) {
    LEAN.store(lean, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the program does something beside changing its page: calls
/// `browser.fetch`, `browser.go` or their like, hears the page's JavaScript or
/// keeps its value over a reload.
pub(crate) fn asks(items: &[Item], loaded: &[Item]) -> bool {
    let fns = [
        "std/browser.fetch",
        "std/browser.run",
        "std/browser.after",
        "std/browser.debounce",
        "std/browser.go",
        "std/browser.replace",
        "std/browser.focus",
        "std/browser.scroll_to",
        "std/browser.reset",
        "std/browser.download",
        "std/browser.to_js",
        "std/browser.every",
        "std/browser.page_key",
        "std/browser.window_size",
        "std/browser.events",
        "std/browser.local_storage",
        "std/browser.navigator",
        "std/js.drawn",
        crate::tags::TELL,
        crate::tags::CONTENT,
    ];
    items.iter().chain(loaded).any(|i| match i {
        Item::Fn(f) => {
            !f.name.starts_with("std/") && uses_any(&f.body, &fns, &["js", "keep_on_reload"])
        }
        _ => false,
    })
}

/// Whether `e` reads the variable `v`.
fn mentions(e: &Expr, v: &str) -> bool {
    match &e.kind {
        ExprKind::Var(x) => x == v,
        _ => children(e).into_iter().any(|c| mentions(c, v)),
    }
}

/// What a let does, as a report says it: the method it ends in.
fn shape(e: &Expr) -> String {
    match &plain(e).kind {
        ExprKind::Method(_, m, _) => format!("`{m}` reads"),
        ExprKind::Call(f, _) => format!("`{f}` reads"),
        _ => "it reads".into(),
    }
}

/// The lists of the state (`m.rows`) that `e` reads as whole lists: other
/// than by `len()`, `at(i)`, `get(i)`, `last()`, `is_empty()`, `take(k)`
/// and `window(from, n)`, which read only what they give.
fn whole_state_lists(e: &Expr, state: &str, lists: &[String], out: &mut Vec<String>) {
    let list_of = |x: &Expr| match &plain(x).kind {
        ExprKind::Field(of, f)
            if matches!(&plain(of).kind, ExprKind::Var(v) if v == state) && lists.contains(f) =>
        {
            Some(f.clone())
        }
        _ => None,
    };
    match &e.kind {
        ExprKind::Method(recv, m, _)
            if list_of(recv).is_some()
                && ["len", "at", "get", "last", "is_empty", "take", "window"]
                    .contains(&by_name(m)) =>
        {
            for c in children(e).into_iter().skip(1) {
                whole_state_lists(c, state, lists, out);
            }
        }
        _ => match list_of(e) {
            Some(f) => {
                if !out.contains(&f) {
                    out.push(f);
                }
            }
            None => {
                for c in children(e) {
                    whole_state_lists(c, state, lists, out);
                }
            }
        },
    }
}

/// The lets that a `$for` of `e` goes through as they are: `$for x in n`.
fn for_lists(e: &Expr, out: &mut Vec<String>) {
    if let ExprKind::Call(c, xs) = &e.kind
        && c == "std/html.each"
        && xs.len() == 2
        && let ExprKind::Var(n) = &plain(&xs[0]).kind
        && !out.contains(n)
    {
        out.push(n.clone());
    }
    for c in children(e) {
        for_lists(c, out);
    }
}

/// `parts` as a tuple of pairs, balanced: `((a, b), (c, d))`.
fn balanced(parts: &[String]) -> String {
    match parts {
        [one] => one.clone(),
        _ => {
            let (l, r) = parts.split_at(parts.len() / 2);
            format!("({}, {})", balanced(l), balanced(r))
        }
    }
}

/// `e` with each `name.len()` of `names` as `name`.
fn count_lens(e: &mut Expr, names: &[String]) {
    if let ExprKind::Method(recv, m, args) = &e.kind
        && m == "len"
        && args.is_empty()
        && let ExprKind::Var(v) = &plain(recv).kind
        && names.contains(v)
    {
        e.kind = ExprKind::Var(v.clone());
        return;
    }
    for c in children_mut(e) {
        count_lens(c, names);
    }
}

impl Gen {
    fn plan_inc(&mut self, markup: &Expr) -> Option<IncPlan> {
        let types = self.let_types.clone()?;
        let mut plan = IncPlan {
            kinds: Vec::new(),
            slots: Vec::new(),
            params: 0,
            windows: 0,
            pos_runs: Vec::new(),
            sources: Vec::new(),
            filters: Vec::new(),
            defs: Vec::new(),
            whole: Vec::new(),
            page_whole: Vec::new(),
            positional: Vec::new(),
        };
        let mut items: Vec<(String, String)> = Vec::new();
        for (i, (name, h, _)) in self.lets.clone().iter().enumerate() {
            let v = plain(&self.holes[*h]).clone();
            let t = types[i].clone();
            let kind = match &v.kind {
                // `list.filter(p)`, or `list.filter(p).len()` (kept as its
                // count alone, and read as a number).
                ExprKind::Method(recv, m, args) if m == "filter" && args.len() == 1 => {
                    match self.follow(recv, &mut plan, &mut items) {
                        Ok((src, item)) => {
                            let pred = self.follow_pred(&args[0], &mut plan);
                            items.push((name.clone(), item));
                            plan.defs.push((name.clone(), v.clone()));
                            plan.filters.push(name.clone());
                            plan.slots.push((name.clone(), "Int".into()));
                            Some(LetKind::Filter { src, pred })
                        }
                        Err(why) => {
                            self.inc_why = Some(format!("`{name}`: {why}"));
                            None
                        }
                    }
                }
                ExprKind::Method(inner, m, a)
                    if m == "len"
                        && a.is_empty()
                        && matches!(&plain(inner).kind, ExprKind::Method(_, f, x) if f == "filter" && x.len() == 1) =>
                {
                    let ExprKind::Method(recv, _, args) = &plain(inner).kind else {
                        unreachable!("filter")
                    };
                    match self.follow(recv, &mut plan, &mut items) {
                        Ok((src, _)) => {
                            let pred = self.follow_pred(&args[0], &mut plan);
                            plan.slots.push((name.clone(), "Int".into()));
                            Some(LetKind::Filter { src, pred })
                        }
                        Err(why) => {
                            self.inc_why = Some(format!("`{name}`: {why}"));
                            None
                        }
                    }
                }
                ExprKind::Method(recv, m, args) if m == "map" && args.len() == 1 => {
                    match self.follow_map(recv, &args[0], &mut plan, &mut items) {
                        Ok((src, f, item)) => {
                            items.push((name.clone(), item));
                            plan.defs
                                .push((name.clone(), self.typed_map(recv, f, v.span)));
                            plan.filters.push(name.clone());
                            plan.slots.push((name.clone(), "Int".into()));
                            Some(LetKind::Map { src, f })
                        }
                        Err(why) => {
                            self.inc_why = Some(format!("`{name}`: {why}"));
                            None
                        }
                    }
                }
                ExprKind::Method(recv, m, args)
                    if (m == "any" || m == "all") && args.len() == 1 =>
                {
                    match self.follow(recv, &mut plan, &mut items) {
                        Ok((src, item)) => {
                            let pred = self.follow_pred(&args[0], &mut plan);
                            plan.slots.push((format!("ayu_c_{name}"), "Int".into()));
                            plan.slots.push((name.clone(), "Bool".into()));
                            Some(LetKind::Any {
                                src,
                                pred,
                                all: m == "all",
                                item,
                            })
                        }
                        Err(why) => {
                            self.inc_why = Some(format!("`{name}`: {why}"));
                            None
                        }
                    }
                }
                ExprKind::Method(recv, m, args)
                    if m == "fold"
                        && args.len() == 2
                        && t == "Int"
                        && additive(&args[1]).is_some() =>
                {
                    let (h, minus) = additive(&args[1]).expect("additive");
                    match self.follow(recv, &mut plan, &mut items) {
                        Ok((src, _)) => {
                            plan.params |= self.reads(&args[0]) | self.reads(&args[1]);
                            self.holes.push(args[0].clone());
                            self.holes.push(h);
                            plan.slots.push((name.clone(), "Int".into()));
                            Some(LetKind::Sum {
                                src,
                                init: self.holes.len() - 2,
                                h: self.holes.len() - 1,
                                minus,
                            })
                        }
                        Err(why) => {
                            self.inc_why = Some(format!("`{name}`: {why}"));
                            None
                        }
                    }
                }
                ExprKind::Method(recv, m, args)
                    if m == "fold"
                        && args.len() == 2
                        && t == "Int"
                        && extreme(&args[1]).is_some() =>
                {
                    let (h, max) = extreme(&args[1]).expect("extreme");
                    // The values of `h`, a map that follows the list.
                    let mapped = Expr {
                        kind: ExprKind::Method(recv.clone(), "map".into(), vec![h]),
                        span: v.span,
                    };
                    match self.follow(&mapped, &mut plan, &mut items) {
                        Ok((src, _)) => {
                            plan.params |= self.reads(&args[0]) | self.reads(&args[1]);
                            self.holes.push(args[0].clone());
                            plan.slots
                                .push((format!("ayu_sorted_{name}"), "browser.Sorted[Int]".into()));
                            plan.slots
                                .push((format!("ayu_t_{name}"), "Array[Int]".into()));
                            plan.slots.push((name.clone(), "Int".into()));
                            Some(LetKind::Extreme {
                                src,
                                init: self.holes.len() - 1,
                                max,
                            })
                        }
                        Err(why) => {
                            self.inc_why = Some(format!("`{name}`: {why}"));
                            None
                        }
                    }
                }
                ExprKind::Method(recv, m, args) if m == "sum_by" && args.len() == 3 => {
                    match self.follow(recv, &mut plan, &mut items) {
                        Ok((src, _)) => {
                            plan.params |= args.iter().fold(0, |a, x| a | self.reads(x));
                            // The groups, the key and the value, in that order.
                            self.holes.push(args[0].clone());
                            self.holes.push(args[1].clone());
                            self.holes.push(args[2].clone());
                            plan.slots.push((name.clone(), t.clone()));
                            Some(LetKind::SumBy {
                                src,
                                key: self.holes.len() - 2,
                                value: self.holes.len() - 1,
                            })
                        }
                        Err(why) => {
                            self.inc_why = Some(format!("`{name}`: {why}"));
                            None
                        }
                    }
                }
                ExprKind::Method(inner, m, args)
                    if m == "window"
                        && args.len() == 2
                        && matches!(&plain(inner).kind, ExprKind::Method(_, s, a) if s == "sort_by" && a.len() == 1) =>
                {
                    let ExprKind::Method(recv, _, cargs) = &plain(inner).kind else {
                        unreachable!("sort_by")
                    };
                    match self.follow(recv, &mut plan, &mut items) {
                        Ok((_, item))
                            if !self.eq_types.contains(&item)
                                && !["Int", "String", "Bool", "Float"].contains(&item.as_str()) =>
                        {
                            self.inc_why = Some(format!(
                                "`{name}`: `{item}` does not derive Eq, which sorting by changes needs"
                            ));
                            None
                        }
                        Ok((src, item)) => {
                            // The order works everything out again where it
                            // changes; the window only takes itself again.
                            plan.params |= self.reads(&cargs[0]);
                            plan.windows |= self.reads(&args[0]) | self.reads(&args[1]);
                            self.holes.push(cargs[0].clone());
                            self.holes.push(args[0].clone());
                            self.holes.push(args[1].clone());
                            plan.slots.push((
                                format!("ayu_sorted_{name}"),
                                format!("browser.Sorted[{item}]"),
                            ));
                            plan.slots.push((name.clone(), t.clone()));
                            Some(LetKind::Window {
                                src,
                                cmp: self.holes.len() - 3,
                                from: self.holes.len() - 2,
                                n: self.holes.len() - 1,
                            })
                        }
                        Err(why) => {
                            self.inc_why = Some(format!("`{name}`: {why}"));
                            None
                        }
                    }
                }
                ExprKind::Method(recv, m, args)
                    if m == "window"
                        && args.len() == 2
                        && matches!(&plain(recv).kind, ExprKind::Var(f) if plan.filters.contains(f)) =>
                {
                    let ExprKind::Var(f) = &plain(recv).kind else {
                        unreachable!("a filter")
                    };
                    if self.positional(&mut plan, &items, f) {
                        plan.windows |= self.reads(&args[0]) | self.reads(&args[1]);
                        let mut e = v.clone();
                        if let ExprKind::Method(r, ..) = &mut e.kind {
                            **r = Expr {
                                kind: ExprKind::Var(format!("ayu_pl_{f}")),
                                span: r.span,
                            };
                        }
                        self.holes.push(e);
                        plan.slots.push((name.clone(), t.clone()));
                        Some(LetKind::Places {
                            list: f.clone(),
                            hole: self.holes.len() - 1,
                        })
                    } else {
                        None
                    }
                }
                ExprKind::Method(inner, m, args)
                    if m == "take"
                        && args.len() == 1
                        && matches!(&plain(inner).kind, ExprKind::Method(_, s, a) if s == "sort_by" && a.len() == 1) =>
                {
                    let ExprKind::Method(recv, _, cargs) = &plain(inner).kind else {
                        unreachable!("sort_by")
                    };
                    match self.follow(recv, &mut plan, &mut items) {
                        Ok((_, item))
                            if !self.eq_types.contains(&item)
                                && !["Int", "String", "Bool", "Float"].contains(&item.as_str()) =>
                        {
                            self.inc_why = Some(format!(
                                "`{name}`: `{item}` does not derive Eq, which sorting by changes needs"
                            ));
                            None
                        }
                        Ok((src, item)) => {
                            plan.params |= self.reads(&cargs[0]) | self.reads(&args[0]);
                            self.holes.push(cargs[0].clone());
                            self.holes.push(args[0].clone());
                            plan.slots.push((
                                format!("ayu_sorted_{name}"),
                                format!("browser.Sorted[{item}]"),
                            ));
                            plan.slots.push((name.clone(), t.clone()));
                            Some(LetKind::TopK {
                                src,
                                cmp: self.holes.len() - 2,
                                k: self.holes.len() - 1,
                            })
                        }
                        Err(why) => {
                            self.inc_why = Some(format!("`{name}`: {why}"));
                            None
                        }
                    }
                }
                _ => None,
            };
            let kind = match kind {
                Some(k) => k,
                None => {
                    // A let that reads a followed list as a whole list
                    // is worked out whole, from the lists of the state,
                    // for every message; the others still follow.
                    let read = whole_uses(&v, &plan.filters);
                    let hole = if read.is_empty() {
                        // One that reads a list of the state as a whole
                        // list is too, which the report says.
                        let lists = self.whole_fields(&v);
                        if !lists.is_empty() {
                            plan.whole.push((
                                name.clone(),
                                format!(
                                    "{} {} as a whole list{}",
                                    shape(&v),
                                    lists
                                        .iter()
                                        .map(|r| format!("`{r}`"))
                                        .collect::<Vec<_>>()
                                        .join(", "),
                                    self.inc_why
                                        .clone()
                                        .map_or(String::new(), |w| format!(" ({w})"))
                                ),
                            ));
                        }
                        *h
                    } else {
                        plan.whole.push((
                            name.clone(),
                            format!(
                                "{} {} as a whole list{}",
                                shape(&v),
                                read.iter()
                                    .map(|r| format!("`{r}`"))
                                    .collect::<Vec<_>>()
                                    .join(", "),
                                self.inc_why
                                    .take()
                                    .map_or(String::new(), |w| format!(" ({w})"))
                            ),
                        ));
                        // Each list read whole is worked out once for
                        // every message, before the first let that reads
                        // it, and those lets share it.
                        let mut renames: Vec<(String, String)> = Vec::new();
                        for r in &read {
                            let shared = format!("ayu_w_{r}");
                            if !plan.kinds.iter().any(|(n, _)| *n == shared) {
                                let item =
                                    items.iter().find(|(n, _)| n == r).map(|(_, t)| t.clone());
                                let Some(item) = item else {
                                    self.inc_why = Some(format!(
                                        "`{r}`: a list of elements of an unknown type"
                                    ));
                                    return None;
                                };
                                let mut e = Expr {
                                    kind: ExprKind::Var(r.clone()),
                                    span: v.span,
                                };
                                whole_all(&mut e, &plan.defs);
                                self.holes.push(e);
                                plan.slots.push((shared.clone(), format!("Array[{item}]")));
                                plan.kinds.push((
                                    shared.clone(),
                                    LetKind::Other {
                                        hole: self.holes.len() - 1,
                                    },
                                ));
                            }
                            renames.push((r.clone(), shared));
                        }
                        let mut e = v.clone();
                        rename_whole(&mut e, &renames);
                        self.holes.push(e);
                        self.holes.len() - 1
                    };
                    plan.slots.push((name.clone(), t));
                    LetKind::Other { hole }
                }
            };
            plan.kinds.push((name.clone(), kind));
        }
        let follows = plan
            .kinds
            .iter()
            .any(|(_, k)| !matches!(k, LetKind::Other { .. }));
        let lists = plan.sources.iter().fold(0u64, |a, f| a | 1 << f);
        if follows && plan.params & lists != 0 {
            self.inc_why = Some("a let made of a list reads the list itself in a function".into());
            return None;
        }
        // The filters of a list of the state that a `$for` goes through.
        let mut looped = Vec::new();
        for_lists(markup, &mut looped);
        // A filter read whole is kept as a list for it, as for a `$for`.
        for n in whole_uses(markup, &plan.filters) {
            if !looped.contains(&n) {
                looped.push(n);
            }
        }
        for n in &looped {
            self.positional(&mut plan, &items, n);
        }
        // Those only windows read are kept as runs, and their windows taken
        // from those.
        let runs: Vec<(String, String)> = plan
            .positional
            .iter()
            .filter(|(n, ..)| !looped.contains(n))
            .map(|(n, item, ..)| (n.clone(), item.clone()))
            .collect();
        for (n, item) in runs {
            let slot = format!("ayu_pl_{n}");
            if let Some(s) = plan.slots.iter_mut().find(|(k, _)| *k == slot) {
                s.1 = format!("browser.Sorted[{item}]");
            }
            for (_, k) in &plan.kinds {
                if let LetKind::Places { list, hole } = k
                    && *list == n
                    && let ExprKind::Method(_, _, args) = &self.holes[*hole].kind
                {
                    let span = self.holes[*hole].span;
                    let mut call = vec![Expr {
                        kind: ExprKind::Var(slot.clone()),
                        span,
                    }];
                    call.extend(args.iter().cloned());
                    self.holes[*hole] = Expr {
                        kind: ExprKind::Call("std/browser.s_window".into(), call),
                        span,
                    };
                }
            }
            plan.pos_runs.push(n);
        }
        follows.then_some(plan)
    }

    /// Keeps the filter `n` of a list of the state with its places; whether
    /// it is (or already was).
    fn positional(&self, plan: &mut IncPlan, items: &[(String, String)], n: &str) -> bool {
        if plan.positional.iter().any(|(k, ..)| k == n) {
            return true;
        }
        let Some((
            _,
            LetKind::Filter {
                src: Src::Field(f), ..
            },
        )) = plan.kinds.iter().find(|(k, _)| k == n)
        else {
            return false;
        };
        let (Some(item), Some(at)) = (
            items.iter().find(|(k, _)| k == n).map(|(_, t)| t.clone()),
            self.fields
                .iter()
                .position(|(x, _)| x == f)
                .and_then(|i| plan.sources.iter().position(|s| *s == i)),
        ) else {
            return false;
        };
        if !plan.filters.iter().any(|k| k == n) {
            return false;
        }
        let f = f.clone();
        plan.slots
            .push((format!("ayu_pl_{n}"), format!("Array[{item}]")));
        plan.slots
            .push((format!("ayu_fw_{n}"), "browser.Flags".into()));
        plan.slots.push((format!("ayu_h_{n}"), "Array[Int]".into()));
        plan.positional.push((n.to_string(), item, f, at));
        true
    }

    /// The list `e` as one the lets follow, and its element type: a list of
    /// the state, a filter let, or a filter of either (a filter with no
    /// name, added to the plan); why not.
    fn follow(
        &mut self,
        e: &Expr,
        plan: &mut IncPlan,
        items: &mut Vec<(String, String)>,
    ) -> Result<(Src, String), String> {
        match &plain(e).kind {
            ExprKind::Var(v) if plan.filters.contains(v) => {
                let item = items
                    .iter()
                    .find(|(n, _)| n == v)
                    .map(|(_, t)| t.clone())
                    .ok_or("a filter of elements of an unknown type")?;
                Ok((Src::Let(v.clone()), item))
            }
            ExprKind::Method(recv, m, args) if m == "filter" && args.len() == 1 => {
                let (src, item) = self.follow(recv, plan, items)?;
                let pred = self.follow_pred(&args[0], plan);
                let name = format!("ayu_l{}", plan.kinds.len() + plan.slots.len());
                plan.defs.push((name.clone(), plain(e).clone()));
                items.push((name.clone(), item.clone()));
                plan.filters.push(name.clone());
                plan.slots.push((name.clone(), "Int".into()));
                plan.kinds
                    .push((name.clone(), LetKind::Filter { src, pred }));
                Ok((Src::Let(name), item))
            }
            ExprKind::Method(recv, m, args) if m == "map" && args.len() == 1 => {
                let (src, f, item) = self.follow_map(recv, &args[0], plan, items)?;
                let name = format!("ayu_l{}", plan.kinds.len() + plan.slots.len());
                plan.defs
                    .push((name.clone(), self.typed_map(recv, f, e.span)));
                items.push((name.clone(), item.clone()));
                plan.filters.push(name.clone());
                plan.slots.push((name.clone(), "Int".into()));
                plan.kinds.push((name.clone(), LetKind::Map { src, f }));
                Ok((Src::Let(name), item))
            }
            ExprKind::Field(of, f) if matches!(&plain(of).kind, ExprKind::Var(x) if *x == self.state) =>
            {
                let field = self
                    .fields
                    .iter()
                    .position(|(n, _)| n == f)
                    .ok_or("it follows what is not a list of the state")?;
                let item = match &self.fields[field].1 {
                    TypeExpr::Named(arr, targs, _) if arr == "Array" && targs.len() == 1 => {
                        type_text(&targs[0]).ok_or("a list of elements of an unknown type")?
                    }
                    _ => return Err(format!("`{f}` is not an Array")),
                };
                if !self.eq_types.contains(&item) {
                    return Err(format!(
                        "`{item}` does not derive Eq, which following `{f}` by its changes needs"
                    ));
                }
                if !plan.sources.contains(&field) {
                    plan.sources.push(field);
                }
                Ok((Src::Field(f.clone()), item))
            }
            _ => Err("it is made of what is not a list of the state".into()),
        }
    }

    /// What `list.map(f)` makes of each element: the type `f` says it
    /// returns (`fn(r: Row) -> Int { ... }`), or, without one, what its body
    /// gives, where the body's form says (see [`Gen::body_type`]).
    fn map_item(&self, list: &Expr, f: &Expr) -> Option<String> {
        match &plain(f).kind {
            ExprKind::Lambda { ret: Some(t), .. } => type_text(t),
            ExprKind::Lambda {
                params,
                body,
                ret: None,
                ..
            } if params.len() == 1 => {
                let (name, ty, _) = &params[0];
                let ty = match ty {
                    Some(t) => type_text(t)?,
                    None => self.item_type(list)?,
                };
                self.body_type(body, &[(name.clone(), ty)])
            }
            _ => None,
        }
    }

    /// `list.map(f)` of a followed list: the list, `f` as a hole, and what
    /// it makes (see [`Gen::map_item`]).
    fn follow_map(
        &mut self,
        list: &Expr,
        f: &Expr,
        plan: &mut IncPlan,
        items: &mut Vec<(String, String)>,
    ) -> Result<(Src, usize, String), String> {
        let item = self
            .map_item(list, f)
            .ok_or("a map whose function does not say what it makes (write its return type)")?;
        let (src, _) = self.follow(list, plan, items)?;
        // The function goes into the derived code alone, where nothing else
        // says its types: they are written on it.
        let mut typed = plain(f).clone();
        if let ExprKind::Lambda { params, ret, .. } = &mut typed.kind {
            if let [(_, ty @ None, _)] = params.as_mut_slice() {
                *ty = self.item_type(list).as_deref().and_then(type_expr);
            }
            if ret.is_none() {
                *ret = type_expr(&item);
            }
        }
        let f = self.follow_pred(&typed, plan);
        Ok((src, f, item))
    }

    /// `list.map(f)` with `f` the function of hole `f`, as
    /// [`Gen::follow_map`] wrote its types on it: what a let that is worked
    /// out whole where it is read is worked out as.
    fn typed_map(&self, list: &Expr, f: usize, span: Span) -> Expr {
        Expr {
            kind: ExprKind::Method(
                Box::new(list.clone()),
                "map".into(),
                vec![self.holes[f].clone()],
            ),
            span,
        }
    }

    /// A predicate of a followed list, as a hole; a message that changes
    /// what it reads works everything out again.
    fn follow_pred(&mut self, pred: &Expr, plan: &mut IncPlan) -> usize {
        plan.params |= self.reads(pred);
        self.holes.push(pred.clone());
        self.holes.len() - 1
    }

    /// The type of a let of `view` written without one, where its value
    /// says: `len()` is an Int, a filter of a list an Array of its elements.
    fn infer_let(&self, value: &Expr) -> Option<String> {
        match &plain(value).kind {
            ExprKind::Method(_, m, a) if m == "len" && a.is_empty() => Some("Int".into()),
            ExprKind::Method(_, m, a) if (m == "any" || m == "all") && a.len() == 1 => {
                Some("Bool".into())
            }
            ExprKind::Method(_, m, _) if m == "sum_by" => Some("Array[Int]".into()),
            ExprKind::Method(recv, m, a) if m == "map" && a.len() == 1 => {
                Some(format!("Array[{}]", self.map_item(recv, &a[0])?))
            }
            ExprKind::Method(recv, m, _)
                if ["filter", "sort_by", "sort", "take", "window", "reverse"]
                    .contains(&m.as_str()) =>
            {
                Some(format!("Array[{}]", self.item_type(recv)?))
            }
            _ => None,
        }
    }

    /// The type of `e`, where its form says: a literal, text, a comparison,
    /// arithmetic, a struct, a field of one, a tuple, or `len()`. `names`
    /// are the names in scope with their types.
    fn body_type(&self, e: &Expr, names: &[(String, String)]) -> Option<String> {
        match &plain(e).kind {
            ExprKind::Int(_) => Some("Int".into()),
            ExprKind::Float(_) => Some("Float".into()),
            ExprKind::Bool(_) => Some("Bool".into()),
            ExprKind::Str(_) | ExprKind::Template(_) => Some("String".into()),
            ExprKind::Var(v) => names
                .iter()
                .rev()
                .find(|(n, _)| n == v)
                .map(|(_, t)| t.clone())
                .filter(|t| !t.is_empty()),
            ExprKind::Unary(UnOp::Not, _) => Some("Bool".into()),
            ExprKind::Unary(UnOp::Neg, x) => self.body_type(x, names),
            ExprKind::Binary(op, l, r) => match op {
                BinOp::Eq
                | BinOp::Ne
                | BinOp::Lt
                | BinOp::Le
                | BinOp::Gt
                | BinOp::Ge
                | BinOp::And
                | BinOp::Or => Some("Bool".into()),
                _ => self
                    .body_type(l, names)
                    .or_else(|| self.body_type(r, names)),
            },
            ExprKind::StructLit(name, _) if !name.contains('/') => Some(name.clone()),
            ExprKind::Field(of, f) => {
                let of = self.body_type(of, names)?;
                let (_, fields) = self.struct_fields.iter().find(|(n, _)| *n == of)?;
                fields.iter().find(|(n, _)| n == f).map(|(_, t)| t.clone())
            }
            ExprKind::Ctor(t, xs) if t.starts_with("Tuple") => {
                let parts: Option<Vec<String>> =
                    xs.iter().map(|x| self.body_type(x, names)).collect();
                Some(format!("({})", parts?.join(", ")))
            }
            ExprKind::Method(_, m, a) if m == "len" && a.is_empty() => Some("Int".into()),
            // A function of the program gives what it says it does.
            ExprKind::Call(f, _) => self
                .fn_types
                .iter()
                .find(|(n, _)| n == f)
                .map(|(_, t)| t.clone()),
            ExprKind::List(xs) => {
                let item = xs.iter().find_map(|x| self.body_type(x, names))?;
                Some(format!("Array[{item}]"))
            }
            ExprKind::If(_, then, _) => self.body_type(then.tail.as_deref()?, names),
            ExprKind::Method(recv, m, a) => {
                let of = self.body_type(recv, names)?;
                if let Some(item) = array_of(&of) {
                    return match by_name(m) {
                        "filter" | "reverse" | "sort" | "sort_by" | "take" | "window" | "push"
                        | "concat" | "set" => Some(of),
                        "enumerate" => Some(format!("Array[(Int, {item})]")),
                        "map" if a.len() == 1 => match &plain(&a[0]).kind {
                            ExprKind::Lambda { ret: Some(t), .. } => {
                                Some(format!("Array[{}]", type_text(t)?))
                            }
                            ExprKind::Lambda { params, body, .. } if params.len() == 1 => {
                                let mut inner = names.to_vec();
                                inner.push((params[0].0.clone(), item));
                                Some(format!("Array[{}]", self.body_type(body, &inner)?))
                            }
                            _ => None,
                        },
                        _ => None,
                    };
                }
                match m.as_str() {
                    "unwrap_or" => argument_of(&of, "Option"),
                    "split" if of == "String" => Some("Array[String]".into()),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The page's holes, with each filter's `len()` read from its count;
    /// why not, where one uses the filter otherwise.
    /// The state's lists that `e` reads whole.
    fn whole_fields(&self, e: &Expr) -> Vec<String> {
        let lists: Vec<String> = self
            .fields
            .iter()
            .filter(|(_, t)| matches!(t, TypeExpr::Named(a, _, _) if a == "Array"))
            .map(|(n, _)| n.clone())
            .collect();
        let mut out = Vec::new();
        whole_state_lists(e, &self.state, &lists, &mut out);
        out
    }

    fn rewrite_counts(&mut self, plan: &mut IncPlan) {
        let own: Vec<usize> = self.lets.iter().map(|(_, h, _)| *h).collect();
        for (i, h) in self.holes.iter_mut().enumerate() {
            let other = plan
                .kinds
                .iter()
                .any(|(_, k)| matches!(k, LetKind::Other { hole } if *hole == i));
            if own.contains(&i) && !other {
                continue;
            }
            // The page reads a followed list as a whole list: it is
            // worked out whole there.
            for r in whole_uses(h, &plan.filters) {
                if !plan.page_whole.contains(&r) {
                    plan.page_whole.push(r);
                }
            }
            whole_lists(h, &plan.defs);
            count_lens(h, &plan.filters);
        }
    }

    /// In a page of parts, the fields that a let worked out again reads: while
    /// none of them changes, it is what it was.
    fn kept_while(&self, name: &str, k: &LetKind) -> Option<u64> {
        if !matches!(k, LetKind::Other { .. }) {
            return None;
        }
        self.lets
            .iter()
            .find(|(n, _, _)| n == name)
            .map(|(_, _, r)| *r)
    }

    /// The functions that make what is kept of a value and step it to the next.
    fn inc_fns(&self, plan: &IncPlan, env_ty: &str) -> String {
        let (st, sty) = (&self.state, &self.state_type);
        // Working everything out again.
        let again = format!("return ayu_env_make({st})");
        let (_, pat) = self.env();
        let field = |i: usize| self.fields[i].0.clone();
        let list = |s: &Src| s.list(st);
        let mut make = String::new();
        let mut step = String::new();
        for (name, k) in &plan.kinds {
            match k {
                LetKind::Filter { src, pred } => {
                    make.push_str(&format!(
                        "let ayu_f_{name} = {}.filter(ayu_hole({pred}))\n let {name} = ayu_f_{name}.len()\n ",
                        list(src)
                    ));
                    step.push_str(&format!(
                        "let ayu_f_{name} = browser.d_filter({}, ayu_hole({pred}))\n let {name} = ayu_o_{name} + ayu_f_{name}.came.len() - ayu_f_{name}.gone.len()\n ",
                        src.delta()
                    ));
                    if let Some((_, _, f, at)) = plan.positional.iter().find(|(n, ..)| n == name) {
                        let bit = 1u64
                            << self
                                .fields
                                .iter()
                                .position(|(x, _)| x == f)
                                .expect("a field");
                        let runs = if plan.pos_runs.contains(name) {
                            "_runs"
                        } else {
                            ""
                        };
                        make.push_str(&format!(
                            "let (ayu_pl_{name}, ayu_fw_{name}) = browser.pos_make{runs}({st}.{f}, ayu_hole({pred}))\n let ayu_h_{name}: Array[Int] = [4]\n "
                        ));
                        step.push_str(&format!(
                            "let (ayu_pl_{name}, ayu_fw_{name}, ayu_h_{name}) = match browser.pos_step{runs}(ayu_o_ayu_pl_{name}, ayu_o_ayu_fw_{name}, {st}.{f}, ayu_changed.bit_and({bit}) != 0, ayu_hints, {at}, ayu_hole({pred})) {{\n Some(ayu_r) => ayu_r\n None => {again}\n }}\n ",
                        ));
                    }
                }
                LetKind::Map { src, f } => {
                    make.push_str(&format!(
                        "let ayu_f_{name} = {}.map(ayu_hole({f}))\n let {name} = ayu_f_{name}.len()\n ",
                        list(src)
                    ));
                    step.push_str(&format!(
                        "let ayu_f_{name} = browser.d_map({}, ayu_hole({f}))\n let {name} = ayu_o_{name} + ayu_f_{name}.came.len() - ayu_f_{name}.gone.len()\n ",
                        src.delta()
                    ));
                }
                LetKind::Any {
                    src,
                    pred,
                    all,
                    item,
                } => {
                    // What is counted: those that match, or for `all` those
                    // that do not.
                    let counted = if *all {
                        format!("fn(ayu_x: {item}) -> Bool {{ !ayu_p_{name}(ayu_x) }}")
                    } else {
                        format!("ayu_p_{name}")
                    };
                    let value = if *all { "== 0" } else { "> 0" };
                    make.push_str(&format!(
                        "let ayu_p_{name} = ayu_hole({pred})\n let ayu_c_{name} = {}.filter({counted}).len()\n let {name} = ayu_c_{name} {value}\n ",
                        list(src)
                    ));
                    step.push_str(&format!(
                        "let ayu_p_{name} = ayu_hole({pred})\n let ayu_g_{name} = browser.d_filter({}, {counted})\n let ayu_c_{name} = ayu_o_ayu_c_{name} + ayu_g_{name}.came.len() - ayu_g_{name}.gone.len()\n let {name} = ayu_c_{name} {value}\n ",
                        src.delta()
                    ));
                }
                LetKind::SumBy { src, key, value } => {
                    make.push_str(&format!(
                        "let {name} = {}.sum_by(ayu_hole({}), ayu_hole({key}), ayu_hole({value}))\n ",
                        list(src),
                        key - 1
                    ));
                    step.push_str(&format!(
                        "let {name} = browser.d_sum_by(ayu_o_{name}, {}, ayu_hole({key}), ayu_hole({value}))\n ",
                        src.delta()
                    ));
                }
                LetKind::TopK { src, cmp, k } => {
                    make.push_str(&format!(
                        "let ayu_sorted_{name} = browser.s_lazy({l})\n let {name} = browser.top_k({l}, ayu_hole({k}), ayu_hole({cmp}))\n ",
                        l = list(src)
                    ));
                    step.push_str(&format!(
                        "let (ayu_sorted_{name}, {name}) = match browser.d_top(ayu_o_ayu_sorted_{name}, ayu_o_{name}, {}, ayu_hole({cmp}), ayu_hole({k})) {{\n Some(ayu_s) => ayu_s\n None => {}\n }}\n ",
                        src.delta(),
                        again
                    ));
                }
                LetKind::Window { src, cmp, from, n } => {
                    make.push_str(&format!(
                        "let ayu_sorted_{name} = browser.s_from({l}.sort_by(ayu_hole({cmp})))\n let {name} = browser.s_window(ayu_sorted_{name}, ayu_hole({from}), ayu_hole({n}))\n ",
                        l = list(src)
                    ));
                    // Taken again only where the list changed or a message
                    // changed what the window reads.
                    step.push_str(&format!(
                        "let ayu_sorted_{name} = match browser.d_sorted(ayu_o_ayu_sorted_{name}, {d}, ayu_hole({cmp})) {{\n Some(ayu_s) => ayu_s\n None => {}\n }}\n let {name} = if {d}.gone.len() + {d}.came.len() == 0 && ayu_changed.bit_and({bits}) == 0 {{ ayu_o_{name} }} else {{ browser.s_window(ayu_sorted_{name}, ayu_hole({from}), ayu_hole({n})) }}\n ",
                        again,
                        d = src.delta(),
                        bits = plan.windows
                    ));
                }
                LetKind::Sum {
                    src,
                    init,
                    h,
                    minus,
                } => {
                    let op = if *minus { "-" } else { "+" };
                    make.push_str(&format!(
                        "let {name} = ayu_hole({init}) {op} browser.sum_of({}, ayu_hole({h}))\n ",
                        list(src)
                    ));
                    step.push_str(&format!(
                        "let {name} = ayu_o_{name} {op} browser.d_sum({}, ayu_hole({h}))\n ",
                        src.delta()
                    ));
                }
                LetKind::Extreme { src, init, max } => {
                    // The values in order, the greatest first for a max.
                    let cmp = if *max {
                        "fn(ayu_p: Int, ayu_q: Int) -> Int { if ayu_p > ayu_q { -1 } else if ayu_p < ayu_q { 1 } else { 0 } }"
                    } else {
                        "fn(ayu_p: Int, ayu_q: Int) -> Int { if ayu_p < ayu_q { -1 } else if ayu_p > ayu_q { 1 } else { 0 } }"
                    };
                    let better = if *max { ">" } else { "<" };
                    let value = format!(
                        "let {name} = match ayu_t_{name}.get(0) {{\n Some(ayu_v) => if ayu_v {better} ayu_hole({init}) {{ ayu_v }} else {{ ayu_hole({init}) }}\n None => ayu_hole({init})\n }}\n "
                    );
                    make.push_str(&format!(
                        "let ayu_sorted_{name} = browser.s_lazy({l})\n let ayu_t_{name} = browser.top_k({l}, 1, {cmp})\n {value}",
                        l = list(src)
                    ));
                    step.push_str(&format!(
                        "let (ayu_sorted_{name}, ayu_t_{name}) = match browser.d_top(ayu_o_ayu_sorted_{name}, ayu_o_ayu_t_{name}, {}, {cmp}, 1) {{\n Some(ayu_s) => ayu_s\n None => {}\n }}\n {value}",
                        src.delta(),
                        again
                    ));
                }
                LetKind::Other { hole } | LetKind::Places { hole, .. } => {
                    make.push_str(&format!("let {name} = ayu_hole({hole})\n "));
                    step.push_str(&match self.kept_while(name, k) {
                        Some(bits) => format!(
                            "let {name} = if ayu_changed.bit_and({bits}) == 0 {{ ayu_o_{name} }} else {{ ayu_hole({hole}) }}\n "
                        ),
                        None => format!("let {name} = ayu_hole({hole})\n "),
                    });
                }
            }
        }
        // The last environment, with the parts the step reads.
        let kept: Vec<String> = plan
            .kinds
            .iter()
            .flat_map(|(n, k)| match k {
                LetKind::Filter { .. } if plan.positional.iter().any(|(p, ..)| p == n) => {
                    vec![n.clone(), format!("ayu_pl_{n}"), format!("ayu_fw_{n}")]
                }
                LetKind::Filter { .. }
                | LetKind::Map { .. }
                | LetKind::SumBy { .. }
                | LetKind::Sum { .. } => {
                    vec![n.clone()]
                }
                LetKind::TopK { .. } | LetKind::Window { .. } => {
                    vec![format!("ayu_sorted_{n}"), n.clone()]
                }
                LetKind::Extreme { .. } => vec![format!("ayu_sorted_{n}"), format!("ayu_t_{n}")],
                LetKind::Any { .. } => vec![format!("ayu_c_{n}")],
                LetKind::Places { .. } | LetKind::Other { .. } => self
                    .kept_while(n, k)
                    .map(|_| n.clone())
                    .into_iter()
                    .collect(),
            })
            .collect();
        let mut olds = vec!["_".to_string()];
        for (n, _) in &plan.slots {
            olds.push(if kept.contains(n) {
                format!("ayu_o_{n}")
            } else {
                "_".into()
            });
        }
        let old = balanced(&olds);
        let mut diffs = String::new();
        // What changed, from the two values: `ayu_given` is the old one.
        let bits: Vec<String> = self
            .fields
            .iter()
            .enumerate()
            .map(|(i, (n, t))| {
                let same = match type_text(t).as_deref() {
                    Some("String" | "Int" | "Bool") => format!("ayu_given.{n} == {st}.{n}"),
                    _ => format!("browser.g_same(ayu_given.{n}, {st}.{n})"),
                };
                format!("(if {same} {{ 0 }} else {{ {} }})", 1u64 << i)
            })
            .collect();
        let seen = format!("let ayu_changed = {}\n ", bits.join(" + "));
        let mut hints = Vec::new();
        for f in &plan.sources {
            let n = field(*f);
            diffs.push_str(&format!(
                "let (ayu_s_{n}, ayu_g_{n}) = browser.d_seen(ayu_given.{n}, {st}.{n})\n "
            ));
            hints.push(format!("ayu_s_{n}"));
        }
        diffs.push_str(&format!(
            "let ayu_hints: Array[Array[Int]] = [{}]\n ",
            hints.join(", ")
        ));
        for (k, f) in plan.sources.iter().enumerate() {
            let name = field(*f);
            diffs.push_str(&format!(
                "let ayu_d_{name} = if ayu_changed.bit_and({bit}) == 0 {{ browser.d_same({st}.{name}) }} else {{ browser.d_hinted(ayu_g_{name}, {st}.{name}, ayu_hints, {k}) }}\n if ayu_d_{name}.whole {{\n {}\n }}\n ",
                again,
                bit = 1u64 << f
            ));
        }
        format!(
            "fn ayu_env_make({st}: {sty}) -> {env_ty} {{\n {make}{pat}\n}}\n\
             fn ayu_env_step(ayu_old: {env_ty}, {st}: {sty}, ayu_given: {sty}) -> {env_ty} {{\n let {old} = ayu_old\n {seen}if ayu_changed.bit_and({params}) != 0 {{\n {}\n }}\n {diffs}{step}{pat}\n}}\n",
            again,
            params = plan.params
        )
    }
}

/// Why a page's function works out all its lets again at every change.
pub(crate) struct Redone {
    /// The function, as `` `Page.view` ``.
    pub page: String,
    /// The let it is about, or the function.
    pub span: Span,
    pub reason: String,
}

/// The lets of a function of a page of parts, kept from one value to the
/// next (see [`keep_lets`]).
pub(crate) struct KeptLets {
    /// `<prefix>make(state)`, `<prefix>step(last, state, last state)` and
    /// `<prefix>had(at, state)`: what is kept at an address, or made anew.
    pub fns: Vec<Item>,
    /// How what is kept is taken apart: the names the page reads, `_` for
    /// the others.
    pub pat: String,
    pub names: Vec<String>,
    /// The page, reading those names.
    pub tail: Expr,
    /// What a build says of them: lines to read, and each let as JSON.
    pub said: (Vec<String>, Vec<String>),
}

/// For a function of one struct that works out lets and gives a page: code
/// that keeps the lets and works out the next from the last, by comparing
/// the two structs. None where they cannot be kept, and then `why` says why
/// if it has any.
pub(crate) fn keep_lets(
    items: &[Item],
    loaded: &[Item],
    f: &FnDecl,
    prefix: &str,
    why: &mut Option<Redone>,
) -> Option<KeptLets> {
    const STATE: &str = "ayu_st";
    let [state] = f.params.as_slice() else {
        return None;
    };
    let ExprKind::Block(b) = &plain(&f.body).kind else {
        return None;
    };
    let state_type = type_text(&state.ty)?;
    let fields: Vec<(String, TypeExpr)> = items.iter().find_map(|i| match i {
        Item::Struct(s) if s.name == state_type && s.generics.is_empty() => Some(
            s.fields
                .iter()
                .map(|f| (f.name.clone(), f.ty.clone()))
                .collect(),
        ),
        _ => None,
    })?;
    if fields.is_empty() || fields.len() > ITEMS || b.stmts.is_empty() {
        return None;
    }
    let page = match &f.owner {
        Some(o) => format!("`{state_type}.{}`", o.method),
        None => format!("`{}`", f.name),
    };
    let mut not = |span: Span, reason: String| {
        *why = Some(Redone {
            page: page.clone(),
            span,
            reason,
        });
    };
    let mut loops = Vec::new();
    let mut lets: Vec<(String, Option<TypeExpr>, Expr)> = Vec::new();
    for st in &b.stmts {
        let Stmt::Let {
            name,
            value,
            ty,
            mutable: false,
            ..
        } = st
        else {
            not(
                f.span,
                "it has a statement that is not a `let` of one name".into(),
            );
            return None;
        };
        // (A name given twice would be two of one name in what is kept.)
        if *name == state.name || lets.iter().any(|(n, ..)| n == name) {
            not(value.span, format!("`{name}` names two values in it"));
            return None;
        }
        match loop_as_ops(items, name, value) {
            Ok(Some((more, value))) => {
                lets.extend(more.into_iter().map(|(n, t, v)| (n, Some(t), v)));
                lets.push((name.clone(), ty.clone(), value));
            }
            other => {
                if let Err(why) = other {
                    loops.push(format!("{page}: {why}, so it is not read as operators"));
                }
                lets.push((name.clone(), ty.clone(), value.clone()));
            }
        }
    }
    let mut tail = b.tail.as_deref()?.clone();
    fold_sorted(&mut lets, &mut tail);
    let taken = |name: &str| lets.iter().any(|(_, _, v)| rebinds(v, name)) || rebinds(&tail, name);
    if let Some(n) = lets
        .iter()
        .map(|(n, ..)| n)
        .chain([&state.name])
        .find(|n| taken(n))
    {
        not(f.span, format!("`{n}` names two values in it"));
        return None;
    }
    let renamed = |e: &mut Expr, from: &str, to: &str| {
        e.walk_mut(&mut |x| {
            if let ExprKind::Var(v) = &mut x.kind
                && v == from
            {
                *v = to.to_string();
            }
        })
    };
    for (_, _, v) in &mut lets {
        renamed(v, &state.name, STATE);
    }
    renamed(&mut tail, &state.name, STATE);
    let mut g = Gen::of(items, STATE.to_string(), state_type.clone(), fields);
    g.read_lets(&lets);
    let types = g.let_types.clone().unwrap_or_default();
    if types.len() != lets.len() {
        let (n, _, value) = &lets[g.unseen.unwrap_or(0)];
        not(
            value.span,
            format!("the type of `{n}` is not seen; write it, as in `let n: Int = ...`"),
        );
        return None;
    }
    let plan = match g.plan_inc(&tail) {
        Some(mut p) => {
            g.rewrite_counts(&mut p);
            let listed: Vec<String> = p
                .positional
                .iter()
                .map(|(n, ..)| n.clone())
                .filter(|n| !p.pos_runs.contains(n))
                .collect();
            tail = kept_reads(tail, &p, &listed);
            p
        }
        // Nothing follows a list: each let is kept while what it reads is.
        None => IncPlan {
            kinds: g
                .lets
                .iter()
                .map(|(n, h, _)| (n.clone(), LetKind::Other { hole: *h }))
                .collect(),
            slots: g.lets.iter().map(|(n, ..)| n.clone()).zip(types).collect(),
            params: 0,
            windows: 0,
            sources: Vec::new(),
            filters: Vec::new(),
            defs: Vec::new(),
            whole: Vec::new(),
            page_whole: Vec::new(),
            positional: Vec::new(),
            pos_runs: Vec::new(),
        },
    };
    g.env_slots = Some(plan.slots.clone());
    let (ty, _) = g.env();
    let fns = g.inc_fns(&plan, &ty);
    // The packages the types are of.
    let mut imports = String::new();
    for i in loaded {
        let Item::Fn(FnDecl { package, .. }) = i else {
            continue;
        };
        let line = format!("import \"{package}\"\n");
        if let Some(short) = package.strip_prefix("std/")
            && !["browser", "html"].contains(&short)
            && ty.contains(&format!("{short}."))
            && !imports.contains(&line)
        {
            imports += &line;
        }
    }
    let src = format!(
        "import \"std/browser\"\nimport \"std/html\"\n{imports}{fns}\
         fn ayu_env_had(ayu_at: String, {STATE}: {state_type}) -> {ty} with Dom {{\n let ayu_had: Option[{ty}] = browser.g_had(ayu_at)\n match ayu_had {{\n Some(ayu_e) => ayu_e\n None => ayu_env_make({STATE})\n }}\n}}\n"
    )
    .replace("ayu_env_", prefix);
    if show() {
        eprintln!("{src}");
    }
    let tokens = lexer::lex(&src).ok()?;
    let mut fns = parser::parse(tokens, &src).ok()?.items;
    for i in &mut fns {
        if let Item::Fn(f) = i {
            fill(&mut f.body, &g.holes);
        }
    }
    renamed(&mut tail, STATE, &state.name);
    let mut names = Vec::new();
    let mut parts = vec!["_".to_string()];
    for (n, _) in &plan.slots {
        let mut read = false;
        tail.walk_mut(&mut |x| read |= matches!(&x.kind, ExprKind::Var(v) if v == n));
        parts.push(if read { n.clone() } else { "_".into() });
        if read {
            names.push(n.clone());
        }
    }
    let mut said = said(&g, &plan, &page);
    if let Some(why) = &g.inc_why
        && plan.sources.is_empty()
    {
        said.0.push(format!(
            "{page}: its lets are worked out whole when what they read changes: {why}"
        ));
    }
    said.0.splice(0..0, loops);
    Some(KeptLets {
        said,
        fns,
        pat: balanced(&parts),
        names,
        tail,
    })
}

/// What a build says of the lets `p` keeps, for the page `page`: lines to
/// read, and each let as JSON (`updates.json`).
fn said(g: &Gen, p: &IncPlan, page: &str) -> (Vec<String>, Vec<String>) {
    let (mut report, mut facts) = (Vec::new(), Vec::new());
    let at = json_str(&strip_ticks(page));
    let lists: Vec<String> = p.sources.iter().map(|f| g.fields[*f].0.clone()).collect();
    let follow: Vec<String> = p
        .kinds
        .iter()
        .filter_map(|(n, k)| match k {
            LetKind::Filter { .. } if p.pos_runs.contains(n) => Some(format!(
                "`{n}` (filter, kept with its places in runs of 64, which only windows read)"
            )),
            LetKind::Filter { .. } if p.positional.iter().any(|(k, ..)| k == n) => Some(format!(
                "`{n}` (filter, kept with its places, which a `$for` or a window reads)"
            )),
            LetKind::Filter { .. } => Some(format!("`{n}` (filter, kept as its count)")),
            LetKind::Map { .. } => Some(format!("`{n}` (map, kept as its count)")),
            LetKind::SumBy { .. } => Some(format!("`{n}` (sum_by)")),
            LetKind::Sum { .. } => Some(format!("`{n}` (fold, a sum)")),
            LetKind::Extreme { max, .. } => Some(format!(
                "`{n}` (fold, a {})",
                if *max { "max" } else { "min" }
            )),
            LetKind::TopK { .. } => Some(format!("`{n}` (sort_by, take)")),
            LetKind::Window { .. } => Some(format!("`{n}` (sort_by, window)")),
            LetKind::Places { list, .. } => Some(format!(
                "`{n}` (window of `{list}`, taken from it kept with its places)"
            )),
            LetKind::Any { all, .. } => Some(format!(
                "`{n}` ({}, kept as a count)",
                if *all { "all" } else { "any" }
            )),
            LetKind::Other { .. } => None,
        })
        .collect();
    for (n, k) in &p.kinds {
        if n.starts_with("ayu_") {
            continue;
        }
        let shape = match k {
            LetKind::Filter { .. } if p.pos_runs.contains(n) => {
                "filter, kept with its places in runs"
            }
            LetKind::Filter { .. } if p.positional.iter().any(|(k, ..)| k == n) => {
                "filter, kept with its places"
            }
            LetKind::Filter { .. } => "filter",
            LetKind::Map { .. } => "map",
            LetKind::SumBy { .. } => "sum_by",
            LetKind::Sum { .. } => "fold, a sum",
            LetKind::Extreme { max: true, .. } => "fold, a max",
            LetKind::Extreme { .. } => "fold, a min",
            LetKind::TopK { .. } => "sort_by, take",
            LetKind::Window { .. } => "sort_by, window",
            LetKind::Places { .. } => "filter, window",
            LetKind::Any { all: true, .. } => "all",
            LetKind::Any { .. } => "any",
            LetKind::Other { .. } => {
                let why = p.whole.iter().find(|(w, _)| w == n).map(|(_, y)| y.clone());
                facts.push(match why {
                    Some(why) => format!(
                        "{{\"page\": {at}, \"name\": {}, \"worked_out\": \"whole\", \"cost\": \"O(n)\", \"why\": {}}}",
                        json_str(n),
                        json_str(&strip_ticks(&why))
                    ),
                    None => format!(
                        "{{\"page\": {at}, \"name\": {}, \"worked_out\": \"again\", \"why\": \"made of what is not a followed list\"}}",
                        json_str(n)
                    ),
                });
                continue;
            }
        };
        facts.push(format!(
            "{{\"page\": {at}, \"name\": {}, \"worked_out\": \"by its changes\", \"as\": {}}}",
            json_str(n),
            json_str(shape)
        ));
    }
    if !follow.is_empty() {
        report.push(format!(
            "{page}: its lets {} follow {} by its changes",
            follow.join(", "),
            lists
                .iter()
                .map(|l| format!("`{l}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    for (n, why) in &p.whole {
        report.push(format!(
            "{page}: `{n}` is worked out whole, O(n), when what it reads changes: {why}; `filter`, `map`, `sum_by`, `sort_by(c).take(k)`, `sort_by(c).window(from, n)`, `any`, `all` and `len()` of it follow its changes"
        ));
    }
    for n in &p.page_whole {
        report.push(format!(
            "{page}: the page reads `{n}` as a whole list: it is worked out whole, O(n), where it is read"
        ));
    }
    (
        report.iter().map(|l| shown_names(l, "`'s `")).collect(),
        facts.iter().map(|l| shown_names(l, "'s ")).collect(),
    )
}

/// The page `e` reading what is kept: a filter's count for its `len()`, the
/// filters `listed` as the lists kept for them, and any other followed list
/// worked out whole.
fn kept_reads(mut e: Expr, p: &IncPlan, listed: &[String]) -> Expr {
    fn go(e: &mut Expr, p: &IncPlan, listed: &[String]) {
        if let ExprKind::Method(recv, m, args) = &e.kind
            && m == "len"
            && args.is_empty()
            && let ExprKind::Var(v) = &plain(recv).kind
            && p.filters.contains(v)
        {
            e.kind = ExprKind::Var(v.clone());
            return;
        }
        if let ExprKind::Var(v) = &mut e.kind {
            if listed.contains(v) {
                *v = format!("ayu_pl_{v}");
            } else {
                whole_lists(e, &p.defs);
            }
            return;
        }
        for c in children_mut(e) {
            go(c, p, listed);
        }
    }
    go(&mut e, p, listed);
    e
}

/// The elements std/html has a function for, `html.div(attrs, children)`.
const ELEMENT_FNS: &[&str] = &[
    "div", "span", "p", "h1", "h2", "ul", "li", "button", "label", "input",
];

/// A page written with std/html's functions (`html.div([html.class("a")],
/// [html.text("b")])`), in the shape markup is read into; the markup as it is.
pub(crate) fn as_markup(e: &Expr) -> Option<Expr> {
    let at = |kind| Expr { kind, span: e.span };
    let ExprKind::Call(n, args) = &e.kind else {
        return None;
    };
    if n == "std/html.element" {
        return Some(e.clone());
    }
    let (tag, attrs, children) = match (n.strip_prefix("std/html."), args.as_slice()) {
        (Some("el"), [t, a, c]) => match &t.kind {
            ExprKind::Str(t) => (t.clone(), a, Some(c)),
            _ => return None,
        },
        (Some("input"), [a]) => ("input".to_string(), a, None),
        (Some(f), [a, c]) if ELEMENT_FNS.contains(&f) && f != "input" => {
            (f.to_string(), a, Some(c))
        }
        _ => return None,
    };
    let ExprKind::List(attrs) = &attrs.kind else {
        return None;
    };
    let some = |x: Expr| at(ExprKind::Ctor("Some".to_string(), vec![x]));
    let prop = |name: &str, v: &Expr| {
        some(at(ExprKind::Ctor(
            "std/html.Prop".to_string(),
            vec![at(ExprKind::Str(name.to_string())), v.clone()],
        )))
    };
    let mut out_attrs = Vec::new();
    for a in attrs {
        let ExprKind::Call(f, xs) = &a.kind else {
            return None;
        };
        let ctor = |c: &str, xs: Vec<Expr>| some(at(ExprKind::Ctor(format!("std/html.{c}"), xs)));
        out_attrs.push(match (f.strip_prefix("std/html.")?, xs.as_slice()) {
            ("attr", [name, v]) => match &name.kind {
                // An attribute `html.attr` checks and may refuse.
                ExprKind::Str(name)
                    if {
                        let n = name.to_lowercase();
                        crate::parser::URL_ATTRS.contains(&n.as_str())
                            || n == "srcdoc"
                            || n.starts_with("on")
                    } =>
                {
                    some(a.clone())
                }
                ExprKind::Str(name) => prop(name, v),
                _ => return None,
            },
            (f @ ("class" | "id" | "value" | "placeholder"), [v]) => prop(f, v),
            ("on", [ev, m]) => ctor("On", vec![ev.clone(), m.clone()]),
            ("on_click", [m]) => ctor(
                "On",
                vec![at(ExprKind::Str("click".to_string())), m.clone()],
            ),
            ("on_input", [f]) => ctor("OnInput", vec![f.clone()]),
            ("on_check", [f]) => ctor("OnCheck", vec![f.clone()]),
            ("on_key", [k, m]) => some(at(ExprKind::Call(
                "std/html.on_keydown".to_string(),
                vec![at(ExprKind::Call(
                    "std/html.key".to_string(),
                    vec![k.clone(), m.clone()],
                ))],
            ))),
            _ => return None,
        });
    }
    let mut parts = Vec::new();
    if let Some(children) = children {
        let ExprKind::List(cs) = &children.kind else {
            return None;
        };
        for c in cs {
            let node = match &c.kind {
                ExprKind::Call(f, xs) if f == "std/html.text" && xs.len() == 1 => {
                    at(ExprKind::Ctor("std/html.Text".to_string(), xs.clone()))
                }
                _ => as_markup(c)?,
            };
            parts.push(at(ExprKind::List(vec![node])));
        }
    }
    Some(at(ExprKind::Call(
        "std/html.element".to_string(),
        vec![
            at(ExprKind::Str(tag)),
            at(ExprKind::List(out_attrs)),
            at(ExprKind::List(parts)),
        ],
    )))
}

/// Puts the holes in place of `ayu_hole(n)`.
pub(crate) fn fill(e: &mut Expr, holes: &[Expr]) {
    if let ExprKind::Call(n, args) = &e.kind
        && n == "ayu_hole"
        && let [
            Expr {
                kind: ExprKind::Int(i),
                ..
            },
        ] = args.as_slice()
    {
        *e = holes[*i as usize].clone();
        return;
    }
    for c in children_mut(e) {
        fill(c, holes);
    }
}

fn block_exprs(b: &Block) -> Vec<&Expr> {
    let mut out: Vec<&Expr> = b
        .stmts
        .iter()
        .map(|s| match s {
            Stmt::Let { value, .. } => value,
            Stmt::Expr(e) => e,
        })
        .collect();
    out.extend(b.tail.as_deref());
    out
}

fn block_exprs_mut(b: &mut Block) -> Vec<&mut Expr> {
    let mut out: Vec<&mut Expr> = b
        .stmts
        .iter_mut()
        .map(|s| match s {
            Stmt::Let { value, .. } => value,
            Stmt::Expr(e) => e,
        })
        .collect();
    out.extend(b.tail.as_deref_mut());
    out
}

/// The expressions directly inside `e`.
pub(crate) fn children(e: &Expr) -> Vec<&Expr> {
    use ExprKind as K;
    match &e.kind {
        K::Int(_) | K::Float(_) | K::Char(_) | K::Bool(_) | K::Unit | K::Var(_) => vec![],
        K::Break | K::Continue | K::Hole(_) | K::CaseValue(_) | K::Str(_) => vec![],
        K::Ctor(_, xs) | K::List(xs) | K::Call(_, xs) | K::Spawn(_, xs) | K::Template(xs) => {
            xs.iter().collect()
        }
        K::TemplateLit(_, xs) => xs.iter().collect(),
        K::StructLit(_, fs) => fs.iter().map(|(_, v, _)| v).collect(),
        K::Field(x, _) | K::Unary(_, x) | K::Assign(_, x) | K::Try(x) | K::Measure(x) => vec![x],
        K::Labelled(_, x) => vec![x],
        K::Lambda { body, .. } => vec![body],
        K::Apply(f, xs) | K::Method(f, _, xs) => {
            let mut v: Vec<&Expr> = vec![f];
            v.extend(xs.iter());
            v
        }
        K::Binary(_, a, b) => vec![a, b],
        K::Block(b) => block_exprs(b),
        K::If(c, then, otherwise) => {
            let mut v: Vec<&Expr> = vec![c];
            v.extend(block_exprs(then));
            v.extend(otherwise.as_deref());
            v
        }
        K::Match(x, arms) => {
            let mut v: Vec<&Expr> = vec![x];
            for a in arms {
                v.extend(a.guard.as_ref());
                v.push(&a.body);
            }
            v
        }
        K::While(c, _, b) => {
            let mut v: Vec<&Expr> = vec![c];
            v.extend(block_exprs(b));
            v
        }
        K::For(_, x, b) => {
            let mut v: Vec<&Expr> = vec![x];
            v.extend(block_exprs(b));
            v
        }
        K::Return(x) | K::RunCase(x) | K::CaseRun { value: x, .. } => {
            x.as_deref().into_iter().collect()
        }
        K::Select {
            arms,
            default,
            cancelled,
        } => {
            let mut v: Vec<&Expr> = Vec::new();
            for a in arms {
                v.push(&a.chan);
                v.push(&a.body);
            }
            v.extend(default.as_deref());
            v.extend(cancelled.as_deref());
            v
        }
        K::School(x, d) => {
            let mut v: Vec<&Expr> = vec![x];
            v.extend(d.as_deref());
            v
        }
    }
}

pub(crate) fn children_mut(e: &mut Expr) -> Vec<&mut Expr> {
    use ExprKind as K;
    match &mut e.kind {
        K::Int(_) | K::Float(_) | K::Char(_) | K::Bool(_) | K::Unit | K::Var(_) => vec![],
        K::Break | K::Continue | K::Hole(_) | K::CaseValue(_) | K::Str(_) => vec![],
        K::Ctor(_, xs) | K::List(xs) | K::Call(_, xs) | K::Spawn(_, xs) | K::Template(xs) => {
            xs.iter_mut().collect()
        }
        K::TemplateLit(_, xs) => xs.iter_mut().collect(),
        K::StructLit(_, fs) => fs.iter_mut().map(|(_, v, _)| v).collect(),
        K::Field(x, _) | K::Unary(_, x) | K::Assign(_, x) | K::Try(x) | K::Measure(x) => vec![x],
        K::Labelled(_, x) => vec![x],
        K::Lambda { body, .. } => vec![body],
        K::Apply(f, xs) | K::Method(f, _, xs) => {
            let mut v: Vec<&mut Expr> = vec![f];
            v.extend(xs.iter_mut());
            v
        }
        K::Binary(_, a, b) => vec![a, b],
        K::Block(b) => block_exprs_mut(b),
        K::If(c, then, otherwise) => {
            let mut v: Vec<&mut Expr> = vec![c];
            v.extend(block_exprs_mut(then));
            v.extend(otherwise.as_deref_mut());
            v
        }
        K::Match(x, arms) => {
            let mut v: Vec<&mut Expr> = vec![x];
            for a in arms {
                v.extend(a.guard.as_mut());
                v.push(&mut a.body);
            }
            v
        }
        K::While(c, _, b) => {
            let mut v: Vec<&mut Expr> = vec![c];
            v.extend(block_exprs_mut(b));
            v
        }
        K::For(_, x, b) => {
            let mut v: Vec<&mut Expr> = vec![x];
            v.extend(block_exprs_mut(b));
            v
        }
        K::Return(x) | K::RunCase(x) | K::CaseRun { value: x, .. } => {
            x.as_deref_mut().into_iter().collect()
        }
        K::Select {
            arms,
            default,
            cancelled,
        } => {
            let mut v: Vec<&mut Expr> = Vec::new();
            for a in arms {
                v.push(&mut a.chan);
                v.push(&mut a.body);
            }
            v.extend(default.as_deref_mut());
            v.extend(cancelled.as_deref_mut());
            v
        }
        K::School(x, d) => {
            let mut v: Vec<&mut Expr> = vec![x];
            v.extend(d.as_deref_mut());
            v
        }
    }
}

/// A let of `view` that sorts a list (`let sorted = hits.sort_by(c)`),
/// which the other lets and the page read only by `take`, `window` and
/// `len()`, is put where it is read (`hits.sort_by(c).window(from, n)`,
/// `hits.len()`), so that those follow the list's changes: the sorted list
/// itself is never made whole.
fn fold_sorted(lets: &mut Vec<(String, Option<TypeExpr>, Expr)>, tail: &mut Expr) {
    let mut i = 0;
    while i < lets.len() {
        let (name, _, value) = &lets[i];
        let sorted = match &plain(value).kind {
            ExprKind::Method(recv, m, args) if m == "sort_by" && args.len() == 1 => {
                Some(((**recv).clone(), value.clone()))
            }
            _ => None,
        };
        let Some((list, sorted)) = sorted else {
            i += 1;
            continue;
        };
        let name = name.clone();
        // Every read of it, and those by the three methods.
        let (mut all, mut by) = (0, 0);
        let mut count = |e: &Expr| {
            let mut e = e.clone();
            e.walk_mut(&mut |x: &mut Expr| match &x.kind {
                ExprKind::Var(v) if *v == name => all += 1,
                ExprKind::Method(recv, m, args)
                    if matches!(&plain(recv).kind, ExprKind::Var(v) if *v == name)
                        && ((m == "take" && args.len() == 1)
                            || (m == "window" && args.len() == 2)
                            || (m == "len" && args.is_empty())) =>
                {
                    by += 1
                }
                _ => {}
            });
        };
        for (_, _, v) in &lets[i + 1..] {
            count(v);
        }
        count(tail);
        // (Not where a closure, a block, a loop or an arm names another
        // value so.)
        let shadowed =
            lets[i + 1..].iter().any(|(_, _, v)| rebinds(v, &name)) || rebinds(tail, &name);
        if all == 0 || all != by || shadowed {
            i += 1;
            continue;
        }
        let put = |e: &mut Expr| {
            e.walk_mut(&mut |x: &mut Expr| {
                if let ExprKind::Method(recv, m, _) = &mut x.kind
                    && matches!(&plain(recv).kind, ExprKind::Var(v) if *v == name)
                {
                    **recv = if m == "len" {
                        list.clone()
                    } else {
                        sorted.clone()
                    };
                }
            });
        };
        for (_, _, v) in &mut lets[i + 1..] {
            put(v);
        }
        put(tail);
        lets.remove(i);
    }
}

/// Whether `e` binds `name` anew somewhere: a closure's parameter, a let of
/// a block, a loop's or an arm's pattern.
pub(crate) fn rebinds(e: &Expr, name: &str) -> bool {
    let bound = format!("Bind({name:?})");
    let mut found = false;
    let mut e = e.clone();
    let lets = |b: &Block| {
        b.stmts
            .iter()
            .any(|s| matches!(s, Stmt::Let { name: n, .. } if n == name))
    };
    e.walk_mut(&mut |x: &mut Expr| match &x.kind {
        ExprKind::Lambda { params, .. } if params.iter().any(|(p, ..)| p == name) => found = true,
        ExprKind::Block(b) | ExprKind::If(_, b, _) | ExprKind::While(_, _, b) if lets(b) => {
            found = true
        }
        ExprKind::For(pat, _, b) if lets(b) || format!("{pat:?}").contains(&bound) => found = true,
        ExprKind::Match(_, arms)
            if arms.iter().any(|a| format!("{:?}", a.pat).contains(&bound)) =>
        {
            found = true
        }
        _ => {}
    });
    found
}

// ---- Loops read as operators ----
//
// A `let` of view that calls a function of the program on one list is
// read through the function's body, where the body is a loop of one of
// these shapes, so the let follows the list's changes as the operator
// would:
//
// - accumulators made `Array.filled(n, 0)` (or `0`), each changed only by
//   `v = v.set(k, v.at(k) + e)` (or `v = v + e`) for each element: the
//   loop is a sum per group, so each accumulator is the list's
//   `sum_by(n, key, value)` (or a fold that adds), and what the function
//   makes of them afterwards is worked out from those alone;
// - `let s = xs.sort_by(c)` and a loop that pushes each element of `s`
//   while fewer than `k` are out: `xs.sort_by(c).take(k)`.

pub(crate) fn ex(kind: ExprKind, span: Span) -> Expr {
    Expr { kind, span }
}

/// `n` for `Array.filled(n, 0)`.
fn zero_filled(e: &Expr) -> Option<i64> {
    let args = match &plain(e).kind {
        ExprKind::Call(f, args) if f == "Array.filled" => args,
        ExprKind::Method(recv, m, args)
            if m == "filled"
                && matches!(&recv.kind, ExprKind::Var(v) | ExprKind::Ctor(v, _) if v == "Array") =>
        {
            args
        }
        _ => return None,
    };
    match (
        args.first().map(|a| &plain(a).kind),
        args.get(1).map(|a| &plain(a).kind),
    ) {
        (Some(ExprKind::Int(n)), Some(ExprKind::Int(0))) if args.len() == 2 => Some(*n),
        _ => None,
    }
}

/// Whether `e` names `x` anywhere.
fn names(e: &Expr, x: &str) -> bool {
    let mut found = false;
    let mut e = e.clone();
    e.walk_mut(&mut |s: &mut Expr| {
        if matches!(&s.kind, ExprKind::Var(v) if v == x) {
            found = true;
        }
    });
    found
}

/// The method `m` is: `xs[i]` and `xs[i] = v` call `at` and `set` by names
/// of their own.
fn by_name(m: &str) -> &str {
    match m {
        crate::parser::INDEXED => "at",
        crate::parser::ELEMENT_PUT => "set",
        _ => m,
    }
}

/// One element's step of an accumulator `v`: `(key, value)` for
/// `v = v.set(k, v.at(k) + e)`, `(None, value)` for `v = v + e`.
fn sum_step(st: &Expr, v: &str) -> Option<(Option<Expr>, Expr)> {
    let ExprKind::Assign(name, value) = &plain(st).kind else {
        return None;
    };
    if name != v {
        return None;
    }
    let is_v = |e: &Expr| matches!(&plain(e).kind, ExprKind::Var(x) if x == v);
    match &plain(value).kind {
        ExprKind::Binary(BinOp::Add, a, b) if is_v(a) && !names(b, v) => {
            Some((None, (**b).clone()))
        }
        ExprKind::Method(recv, m, args) if by_name(m) == "set" && args.len() == 2 && is_v(recv) => {
            let k = &args[0];
            let ExprKind::Binary(BinOp::Add, a, b) = &plain(&args[1]).kind else {
                return None;
            };
            let ExprKind::Method(r2, at, aargs) = &plain(a).kind else {
                return None;
            };
            if by_name(at) != "at" || aargs.len() != 1 || !is_v(r2) || !same_path(&aargs[0], k) {
                return None;
            }
            if names(k, v) || names(b, v) {
                return None;
            }
            Some((Some(k.clone()), (**b).clone()))
        }
        _ => None,
    }
}

/// A lambda `fn(x: item) -> Int { body }`.
fn int_lambda(x: &str, item: &TypeExpr, body: Expr, span: Span) -> Expr {
    ex(
        ExprKind::Lambda {
            params: vec![(x.to_string(), Some(item.clone()), span)],
            ret: Some(TypeExpr::Named("Int".into(), vec![], span)),
            effects: vec![],
            body: Box::new(body),
        },
        span,
    )
}

/// The let `name = f(list)` read through `f`'s loop: the lets it takes
/// apart into (named `ayu_acc_<name>_<v>`), and its own value then.
type LoopLets = (Vec<(String, TypeExpr, Expr)>, Expr);

fn loop_as_ops(items: &[Item], name: &str, value: &Expr) -> Result<Option<LoopLets>, String> {
    let ExprKind::Call(fname, args) = &plain(value).kind else {
        return Ok(None);
    };
    let Some(f) = find_fn(items, fname) else {
        return Ok(None);
    };
    if args.len() != 1 || f.params.len() != 1 || !f.generics.is_empty() {
        return Ok(None);
    }
    let list = &args[0];
    let param = &f.params[0].name;
    let TypeExpr::Named(arr, targs, _) = &f.params[0].ty else {
        return Ok(None);
    };
    if arr != "Array" || targs.len() != 1 {
        return Ok(None);
    }
    let item = &targs[0];
    let ExprKind::Block(b) = &f.body.kind else {
        return Ok(None);
    };
    let span = value.span;
    let why = |w: &str| Err(format!("`{fname}`, which `{name}` calls, {w}"));
    // sort_by(c) then the first k.
    if let [
        Stmt::Let {
            name: s,
            value: sorted,
            ..
        },
        Stmt::Let {
            name: out,
            mutable: true,
            value: empty,
            ..
        },
        Stmt::Expr(lp),
    ] = b.stmts.as_slice()
        && let (
            ExprKind::Method(recv, m, cargs),
            ExprKind::List(xs),
            ExprKind::For(pat, over, body),
        ) = (&plain(sorted).kind, &plain(empty).kind, &plain(lp).kind)
    {
        let tail_is_out =
            matches!(b.tail.as_deref().map(|t| &plain(t).kind), Some(ExprKind::Var(v)) if v == out);
        let over_s = matches!(&plain(over).kind, ExprKind::Var(v) if v == s);
        let PatternKind::Bind(x) = &pat.kind else {
            return Ok(None);
        };
        if m == "sort_by"
            && cargs.len() == 1
            && xs.is_empty()
            && tail_is_out
            && over_s
            && matches!(&recv.kind, ExprKind::Var(v) if v == param)
            && !names(&cargs[0], param)
        {
            // for x in s { if out.len() < k { out = out.push(x) } }
            if let (true, Some(ExprKind::If(cond, then, None))) = (
                body.stmts.is_empty(),
                body.tail.as_deref().map(|t| &plain(t).kind),
            ) {
                let k = match &plain(cond).kind {
                    ExprKind::Binary(BinOp::Lt, l, r) => match (&plain(l).kind, &plain(r).kind) {
                        (ExprKind::Method(o, len, la), ExprKind::Int(k))
                            if len == "len"
                                && la.is_empty()
                                && matches!(&o.kind, ExprKind::Var(v) if v == out) =>
                        {
                            Some(*k)
                        }
                        _ => None,
                    },
                    _ => None,
                };
                let pushes = then.stmts.is_empty()
                    && matches!(then.tail.as_deref().map(|t| &plain(t).kind), Some(ExprKind::Assign(o, v))
                            if o == out && matches!(&plain(v).kind, ExprKind::Method(r, p, pa)
                                if p == "push" && pa.len() == 1 && matches!(&r.kind, ExprKind::Var(w) if w == out)
                                && matches!(&plain(&pa[0]).kind, ExprKind::Var(w) if w == x)));
                if let (Some(k), true) = (k, pushes) {
                    let sorted = ex(
                        ExprKind::Method(Box::new(list.clone()), "sort_by".into(), cargs.clone()),
                        span,
                    );
                    let taken = ex(
                        ExprKind::Method(
                            Box::new(sorted),
                            "take".into(),
                            vec![ex(ExprKind::Int(k), span)],
                        ),
                        span,
                    );
                    return Ok(Some((vec![], taken)));
                }
            }
            return why("goes over the sorted list otherwise than taking its first k");
        }
    }
    // Sums per group.
    let Some(at) = b
        .stmts
        .iter()
        .position(|s| matches!(s, Stmt::Expr(e) if matches!(&plain(e).kind, ExprKind::For(..))))
    else {
        return Ok(None);
    };
    let Stmt::Expr(lp) = &b.stmts[at] else {
        unreachable!("a loop")
    };
    let ExprKind::For(pat, over, body) = &plain(lp).kind else {
        unreachable!("a loop")
    };
    if !matches!(&plain(over).kind, ExprKind::Var(v) if v == param) {
        return Ok(None);
    }
    let PatternKind::Bind(x) = &pat.kind else {
        return Ok(None);
    };
    let mut accs: Vec<(String, Option<i64>)> = Vec::new();
    for st in &b.stmts[..at] {
        match st {
            Stmt::Let {
                name: v,
                mutable: true,
                value,
                ..
            } => {
                let n = match &plain(value).kind {
                    ExprKind::Int(0) => None,
                    _ => match zero_filled(value) {
                        Some(n) => Some(n),
                        None => return why(&format!("starts `{v}` otherwise than at 0")),
                    },
                };
                accs.push((v.clone(), n));
            }
            _ => return Ok(None),
        }
    }
    if accs.is_empty() {
        return Ok(None);
    }
    let mut steps: Vec<Stmt> = body.stmts.clone();
    if let Some(t) = &body.tail {
        steps.push(Stmt::Expr((**t).clone()));
    }
    let mut lets = Vec::new();
    let mut seen = Vec::new();
    for st in &steps {
        let Stmt::Expr(e) = st else {
            return why("names a value in its loop");
        };
        let Some((v, n)) = accs
            .iter()
            .find(|(v, _)| matches!(&plain(e).kind, ExprKind::Assign(a, _) if a == v))
        else {
            return why("changes in its loop something other than its sums");
        };
        if seen.contains(v) {
            return why(&format!("changes `{v}` twice in one round"));
        }
        seen.push(v.clone());
        let Some((key, add)) = sum_step(e, v) else {
            return why(&format!("changes `{v}` otherwise than by adding to it"));
        };
        let int = TypeExpr::Named("Int".into(), vec![], span);
        let acc_name = format!("ayu_acc_{name}_{v}");
        match (n, key) {
            (Some(n), Some(key)) => {
                let call = ex(
                    ExprKind::Method(
                        Box::new(list.clone()),
                        "sum_by".into(),
                        vec![
                            ex(ExprKind::Int(*n), span),
                            int_lambda(x, item, key, span),
                            int_lambda(x, item, add, span),
                        ],
                    ),
                    span,
                );
                lets.push((
                    acc_name,
                    TypeExpr::Named("Array".into(), vec![int], span),
                    call,
                ));
            }
            (None, None) => {
                // fold(0, fn(a: Int, x: item) -> Int { a + add })
                let a = "ayu_a".to_string();
                let body = ex(
                    ExprKind::Binary(
                        BinOp::Add,
                        Box::new(ex(ExprKind::Var(a.clone()), span)),
                        Box::new(add),
                    ),
                    span,
                );
                let lam = ex(
                    ExprKind::Lambda {
                        params: vec![
                            (a, Some(int.clone()), span),
                            (x.clone(), Some(item.clone()), span),
                        ],
                        ret: Some(int.clone()),
                        effects: vec![],
                        body: Box::new(body),
                    },
                    span,
                );
                let call = ex(
                    ExprKind::Method(
                        Box::new(list.clone()),
                        "fold".into(),
                        vec![ex(ExprKind::Int(0), span), lam],
                    ),
                    span,
                );
                lets.push((acc_name, int, call));
            }
            _ => return why(&format!("adds to `{v}` otherwise than it was made")),
        }
    }
    // What the function makes of the sums: its statements after the loop,
    // with each sum the let made of it, and no other reading of the list.
    let mut stmts: Vec<Stmt> = accs
        .iter()
        .filter(|(v, _)| seen.contains(v))
        .map(|(v, _)| Stmt::Let {
            name: v.clone(),
            mutable: false,
            ty: None,
            value: ex(ExprKind::Var(format!("ayu_acc_{name}_{v}")), span),
            span,
        })
        .collect();
    for st in &b.stmts[at + 1..] {
        stmts.push(st.clone());
    }
    let rest = ex(
        ExprKind::Block(Block {
            stmts,
            tail: b.tail.clone(),
            span,
        }),
        span,
    );
    if names(&rest, param) {
        return why("reads its list again after the loop");
    }
    Ok(Some((lets, rest)))
}

/// A report's names as the program has them: `ayu_acc_sums_count`, the
/// sum `count` of the loop the let `sums` calls, is `sums`'s `count` (with
/// `between` between the two).
fn shown_names(line: &str, between: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(i) = rest.find("ayu_acc_") {
        out += &rest[..i];
        let name: String = rest[i + 8..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        // The let's name may hold `_`: the sum's is what follows the last.
        match name.rsplit_once('_') {
            Some((l, v)) => out += &format!("{l}{between}{v}"),
            None => out += &name,
        }
        rest = &rest[i + 8 + name.len()..];
    }
    out + rest
}
