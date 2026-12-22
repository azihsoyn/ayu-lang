//! Derived updates: compiled updates of a page (SPEC §10.4, "Compiled updates").
//!
//! For an app made by `browser.program(init, update, view)` or `browser.app(...)`
//! whose `view` is markup, the compiler works out from the source which
//! fields of the state each part of the page reads, and which fields each arm
//! of `update` can change. It writes each element's own code to make and
//! patch it (`std/browser`'s `Part`, with `d_each` for a loop whose list a let
//! hints), and a function from a message to what it changes; the app then
//! updates only the parts that read what a
//! message changed, without building or comparing the page. Where the source
//! is of a shape it does not know, it leaves the app as it is.

use crate::ast::{
    BinOp, Block, Expr, ExprKind, FnDecl, Item, Pattern, PatternKind, Stmt, TypeExpr, UnOp,
};
use crate::error::Span;
use crate::{lexer, parser};
use std::collections::HashSet;

/// Where the bits of a list field's elements start: field `i`'s is
/// `1 << (ITEMS + i)`.
const ITEMS: usize = 20;

/// The bit of a loop's element, at depth `d` (1 for the outermost loop).
fn item_bit(d: usize) -> u64 {
    1 << (40 + d)
}

fn show() -> bool {
    std::env::var_os("AYU_SHOW_UPDATES").is_some()
}

/// What the last build said of its derived page, as JSON (`updates.json`
/// beside a page built for the web).
static LAST: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// What the last build said of its derived page, as JSON, if it derived
/// one or tried to.
pub fn last_report() -> Option<String> {
    LAST.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Whether the last build derived the page of an app that gives no
/// commands and listens to nothing (its runtime is `web::lean`).
static LEAN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the last build derived a lean app's page (see [`LEAN`]); asking
/// forgets it.
pub fn last_lean() -> bool {
    LEAN.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// Whether the program being built is a page, whose updates are derived
/// (`ayu build --target web` without `--vdom`): see [`derive_pages`].
static PAGES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Builds the next programs as pages, deriving their updates from `update`
/// and `view` where `main` makes an app; or not, for any other build (a
/// test or a run has no page to draw).
pub fn derive_pages(on: bool) {
    PAGES.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the program being built is a page whose updates are derived.
pub fn deriving_pages() -> bool {
    PAGES.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether pages are built to count what each message costs (`ayu build
/// --target web --debug`): see [`count_costs`].
static COUNT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Builds derived pages that say, for each message, what their lets did:
/// for each operation of `updates.json`'s `ops`, whether it followed its
/// list's changes and over how many elements, or worked out whole. The page
/// hands it to `ayu.js` with the message's operations.
pub fn count_costs(on: bool) {
    COUNT.store(on, std::sync::atomic::Ordering::Relaxed);
}

fn counting() -> bool {
    COUNT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Adds the derived page to the app `main` returns, if it can. `loaded` is
/// what the packages it imports hold.
pub fn add(items: &mut Vec<Item>, loaded: &[Item]) {
    let lean = lean_app(items, loaded);
    let derived = match derive(items, loaded, lean, true) {
        Err(why) if why.starts_with("incremental") => {
            eprintln!(
                "updates: view's lets are worked out whole for every message: {}",
                why.trim_start_matches("incremental: ")
            );
            derive(items, loaded, lean, false)
        }
        other => other,
    };
    match derived {
        Ok((generated, main_at, report, json)) => {
            *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(json);
            for line in report {
                eprintln!("updates: {line}");
            }
            let Item::Fn(main) = &mut items[main_at] else {
                unreachable!("main is a function")
            };
            wrap_program(&mut main.body);
            let lean = generated
                .iter()
                .any(|i| matches!(i, Item::Fn(f) if f.name == "ayu_derived_lean"));
            LEAN.store(lean, std::sync::atomic::Ordering::Relaxed);
            items.extend(generated);
        }
        Err(why) => {
            *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!(
                "{{\n  \"derived\": false,\n  \"why_not\": {}\n}}\n",
                json_str(&strip_ticks(&why))
            ));
            eprintln!("updates: the page is not derived (view runs for every message): {why}");
        }
    }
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
        }) if stmts.is_empty() => plain(t),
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

fn is_program(e: &Expr) -> bool {
    matches!(&e.kind, ExprKind::Call(n, args)
        if (n == "std/browser.program" || n == "std/browser.app") && args.len() == 3)
}

/// The `browser.program(init, update, view)` in `e`: `update`, `view`, and
/// whether `update` returns commands too.
fn find_program(e: &Expr) -> Option<(String, String, bool)> {
    if let ExprKind::Call(n, args) = &e.kind
        && is_program(e)
        && let (ExprKind::Var(u), ExprKind::Var(v)) = (&args[1].kind, &args[2].kind)
    {
        return Some((u.clone(), v.clone(), n == "std/browser.program"));
    }
    children(e).into_iter().find_map(find_program)
}

/// `browser.program(init, update, view)` becomes `ayu_program(init)`, which
/// starts the derived app without `view`.
fn wrap_program(e: &mut Expr) {
    if let ExprKind::Call(_, args) = &e.kind
        && is_program(e)
    {
        let init = args[0].clone();
        e.kind = ExprKind::Call("ayu_program".to_string(), vec![init]);
        return;
    }
    for c in children_mut(e) {
        wrap_program(c);
    }
}

/// Whether `s` is written the same in Ayu as Rust's `{:?}` writes it.
fn literal(s: &str) -> bool {
    !s.chars()
        .any(|c| matches!(c, '$' | '\\' | '"') || c.is_control())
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

/// Adds the names `l` binds to `names`, with their types; a name whose type
/// is not seen hides an outer one of the same name all the same (its type is
/// then the empty text).
fn bound_types(l: &Loop, names: &mut Vec<(String, String)>) {
    let ty = l.ty.as_deref();
    if l.names.len() == 1 && l.names[0] == l.pat {
        names.push((l.pat.clone(), ty.unwrap_or_default().to_string()));
        return;
    }
    let parts = match ty.and_then(type_expr) {
        Some(TypeExpr::Named(n, args, _)) if n.starts_with("Tuple") => args,
        _ => Vec::new(),
    };
    let pats: Vec<&str> = l.pat.trim_matches(['(', ')']).split(", ").collect();
    // (A pattern in a pattern is not looked into.)
    let flat = pats.len() == parts.len() && l.pat.matches('(').count() == 1;
    for n in &l.names {
        let t = flat
            .then(|| pats.iter().position(|p| p == n))
            .flatten()
            .and_then(|i| type_text(&parts[i]));
        names.push((n.clone(), t.unwrap_or_default()));
    }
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

/// A pattern of names, `_` and tuples, as written, with the names it binds.
fn pattern_text(p: &Pattern, names: &mut Vec<String>) -> Option<String> {
    match &p.kind {
        PatternKind::Wild => Some("_".to_string()),
        PatternKind::Bind(n) => {
            names.push(n.clone());
            Some(n.clone())
        }
        PatternKind::Ctor(t, ps) if t.starts_with("Tuple") => {
            let parts: Option<Vec<String>> = ps.iter().map(|p| pattern_text(p, names)).collect();
            Some(format!("({})", parts?.join(", ")))
        }
        _ => None,
    }
}

/// The names of std/html whose values are events.
const EVENTS: &[&str] = &[
    "std/html.On",
    "std/html.OnInput",
    "std/html.on_typed",
    "std/html.OnCheck",
    "std/html.on_keydown",
    "std/html.on_form",
    "std/html.OnFile",
    "std/html.on",
    "std/html.on_click",
    "std/html.on_input",
    "std/html.on_check",
    "std/html.on_file",
];

/// Whether `e`, in the package `pkg`, makes an event, or names a function
/// that does (`marked`, see [`event_fns`]).
fn makes_events(e: &Expr, pkg: &str, marked: &HashSet<String>) -> bool {
    // (A package names its own functions without its path, which those that
    // are not public have before a `:`, see `package::qualify`.)
    let named = |n: &String| {
        marked.contains(n)
            || marked.contains(&format!("{pkg}.{n}"))
            || marked.contains(&format!("{pkg}:{n}"))
    };
    let here = match &e.kind {
        ExprKind::Ctor(c, _) | ExprKind::Call(c, _) => EVENTS.contains(&c.as_str()) || named(c),
        ExprKind::Var(v) => named(v),
        ExprKind::Method(_, m, _) => marked.contains(&format!(".{m}")),
        // A function kept in a value, which may be any. One in a variable
        // is a `let`'s or a parameter's, whose argument is looked at where
        // it is given.
        ExprKind::Apply(f, _) => !matches!(f.kind, ExprKind::Var(_)),
        _ => false,
    };
    here || children(e)
        .into_iter()
        .any(|c| makes_events(c, pkg, marked))
}

/// The functions that make an event, themselves or through another, of the
/// program and of the packages it imports: by name, and a method also as
/// `.name`, whatever type it is of. (std's are in [`EVENTS`].)
fn event_fns(items: &[Item], loaded: &[Item]) -> HashSet<String> {
    let mut rest: Vec<&FnDecl> = items
        .iter()
        .chain(loaded)
        .filter_map(|i| match i {
            Item::Fn(f) if !f.package.starts_with("std/") && !f.prelude => Some(f),
            _ => None,
        })
        .collect();
    let mut marked = HashSet::new();
    loop {
        let (found, left): (Vec<_>, Vec<_>) = rest
            .into_iter()
            .partition(|f| makes_events(&f.body, &f.package, &marked));
        if found.is_empty() {
            return marked;
        }
        for f in found {
            marked.insert(f.name.clone());
            if let Some(o) = &f.owner {
                marked.insert(format!(".{}", o.method));
            }
        }
        rest = left;
    }
}

/// Generated source, or why the shape is not known.
type Out = Result<String, String>;

struct Gen {
    state: String,
    state_type: String,
    msg_type: String,
    /// The state's fields, by bit.
    fields: Vec<(String, TypeExpr)>,
    /// The fields of the program's structs that are always text: `(struct,
    /// field)` for a `String` or `Int`.
    text_fields: Vec<(String, String)>,
    holes: Vec<Expr>,
    sites: usize,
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
    /// The type written on each of those `let`s, as the program writes it,
    /// which a `let` worked out again where it is read keeps.
    let_written: Vec<Option<String>>,
    /// The element type of each of those `let`s that is a list, as far as
    /// its annotation or its value says.
    let_items: Vec<(String, String)>,
    /// The types of `view`'s `let`s, when each is written: then they are
    /// worked out once for a state and are part of the environment,
    /// `((state, a), b)`, before any loop's element.
    let_types: Option<Vec<String>>,
    /// When `view`'s lets follow a list by its changes (see [`IncPlan`]):
    /// the environment's parts after the state, by name and type.
    env_slots: Option<Vec<(String, String)>>,
    /// Why the lets do not follow a list, when one is a filter of it.
    inc_why: Option<String>,
    /// The lists of the state `update` says what it did to (see
    /// [`hinted`]): those the lets follow, and those a `$for` goes through.
    hint_lists: Vec<usize>,
    /// The followed lists the page reads only through the lets: the
    /// environment keeps the state without them, so that `update` holds the
    /// only reference to each and changes it in place.
    strip: Vec<usize>,
    /// The filter lets a `$for` goes through, kept as lists with their
    /// places (`IncPlan::positional`), and the holes of those loops' lists.
    positional: Vec<String>,
    pos_holes: Vec<(usize, String)>,
    /// The functions that return a page's part, of the program and of the
    /// packages it imports.
    html_fns: Vec<String>,
    /// What makes events, which a hole could not reach: functions (see
    /// [`event_fns`]) and `view`'s lets.
    event_fns: HashSet<String>,
    /// Whether the next element is a loop's body, which a loop's operations
    /// name by its address.
    body_next: bool,
    /// The element `element` last wrote out, when it was asked for one
    /// inside another (`nested`).
    last_el: Option<El>,
    nested: bool,
    /// The lets are kept by a function of a page of parts (see
    /// [`keep_lets`]): what changed is found by comparing two values.
    parts: bool,
}

impl Gen {
    fn of(
        items: &[Item],
        loaded: &[Item],
        state: String,
        state_type: String,
        msg_type: String,
        fields: Vec<(String, TypeExpr)>,
    ) -> Gen {
        let html_fns = items
            .iter()
            .chain(loaded)
            .filter_map(|i| match i {
                Item::Fn(f)
                    if f.ret
                        .as_ref()
                        .is_some_and(|t| format!("{t:?}").contains("std/html.Html")) =>
                {
                    Some(f.name.clone())
                }
                _ => None,
            })
            .collect();
        Gen {
            state,
            state_type,
            msg_type,
            fields,
            text_fields: items
                .iter()
                .filter_map(|i| match i {
                    Item::Struct(s) if s.generics.is_empty() => Some(s),
                    _ => None,
                })
                .flat_map(|s| {
                    s.fields
                        .iter()
                        .filter(|f| matches!(type_text(&f.ty).as_deref(), Some("String" | "Int")))
                        .map(|f| (s.name.clone(), f.name.clone()))
                })
                .collect(),
            holes: Vec::new(),
            sites: 0,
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
            let_written: Vec::new(),
            let_items: Vec::new(),
            let_types: None,
            env_slots: None,
            inc_why: None,
            hint_lists: Vec::new(),
            strip: Vec::new(),
            positional: Vec::new(),
            pos_holes: Vec::new(),
            html_fns,
            event_fns: event_fns(items, loaded),
            body_next: false,
            last_el: None,
            nested: false,
            parts: false,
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
            let reads = g.reads(value, &[]);
            if g.has_events(value) {
                g.event_fns.insert(name.clone());
            }
            g.holes.push(value.clone());
            g.lets.push((name.clone(), g.holes.len() - 1, reads));
            g.let_written.push(ty.as_ref().and_then(type_text));
        }
    }
}

/// An element written out (see [`Gen::write_out`]): what it holds, with
/// the expressions of its values, in the environment's names.
/// An event an element listens to.
struct Event {
    name: String,
    body: String,
    sure: bool,
}

impl Event {
    /// An event whose `body` always makes a message.
    fn sure(name: &str, body: String) -> Event {
        Event {
            name: name.to_string(),
            body,
            sure: true,
        }
    }
}

struct El {
    site: usize,
    tag: String,
    addressed: bool,
    statics: Vec<(String, String)>,
    /// An event's name, and the expression of its message (`ayu_value`
    /// is what the event says).
    /// Each event's name, and what makes its message from `ayu_value`: the
    /// message itself if `sure`, or an `Option` of one.
    events: Vec<Event>,
    /// What each attribute worked out reads, and its expression.
    attrs: Vec<(u64, String)>,
    children: Vec<Child>,
}

/// What an element holds.
enum Child {
    Text(String),
    /// `${x}`: what it reads, `x`, and whether `x` is always text (a
    /// `String` or an `Int`), so it is never drawn as nodes.
    TextOf(u64, String, bool),
    Hole(u64, String),
    El(Box<El>),
    /// A loop: its part.
    Loop(String),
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

/// A loop the code is in: its element's pattern, the names it binds, and its
/// type when it is known.
#[derive(Clone)]
struct Loop {
    pat: String,
    names: Vec<String>,
    ty: Option<String>,
}

impl Gen {
    /// Every field's bit, and every list field's elements' bit.
    fn all_fields(&self) -> u64 {
        let n = self.fields.len();
        ((1u64 << n) - 1) | (((1u64 << n) - 1) << ITEMS)
    }

    /// Whether the new value `v` of the list field `field` holds only
    /// elements its old value had, unchanged (`filter`, `reverse`, `push`,
    /// ...): then no element's part needs working out again.
    fn keeps_items(&self, v: &Expr, field: &str) -> bool {
        match &plain(v).kind {
            ExprKind::Field(of, f) => {
                f == field && matches!(&of.kind, ExprKind::Var(s) if *s == self.state)
            }
            ExprKind::List(xs) => xs.is_empty(),
            ExprKind::Method(recv, m, _) => {
                matches!(
                    m.as_str(),
                    "filter" | "reverse" | "push" | "sort" | "sort_by"
                ) && self.keeps_items(recv, field)
            }
            _ => false,
        }
    }

    /// `ayu_hole(n)` for `e`, after the `let`s of `view` it uses.
    fn hole(&mut self, e: &Expr) -> String {
        let mut used = Vec::new();
        self.lets_in(e, &mut used);
        self.holes.push(e.clone());
        let n = self.holes.len() - 1;
        let mut out = String::new();
        for (i, (name, h, _)) in self.lets.iter().enumerate() {
            // (In the environment already, when the lets are.)
            if used.contains(&i) && self.let_types.is_none() {
                match self.let_written.get(i).cloned().flatten() {
                    Some(t) => out.push_str(&format!("let {name}: {t} = ayu_hole({h})\n ")),
                    None => out.push_str(&format!("let {name} = ayu_hole({h})\n ")),
                }
            }
        }
        out.push_str(&format!("ayu_hole({n})"));
        out
    }

    /// The `let`s of `view` that `e` uses, and those they use.
    fn lets_in(&self, e: &Expr, used: &mut Vec<usize>) {
        if let ExprKind::Var(v) = &e.kind
            && let Some(i) = self.lets.iter().rposition(|(n, _, _)| n == v)
            && !used.contains(&i)
        {
            used.push(i);
            let value = self.holes[self.lets[i].1].clone();
            self.lets_in(&value, used);
        }
        for c in children(e) {
            self.lets_in(c, used);
        }
    }

    /// The bits `e` reads: a field of the state, the whole state, a `let`
    /// of `view`, or a loop's element.
    fn reads(&self, e: &Expr, loops: &[Loop]) -> u64 {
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
                self.reads(inner, loops)
            }
            ExprKind::Var(v) => {
                if let Some(d) = loops.iter().rposition(|l| l.names.contains(v)) {
                    return item_bit(d + 1);
                }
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
                .fold(0, |acc, c| acc | self.reads(c, loops)),
        }
    }

    /// The environment's type, if every loop's is known, and how a closure
    /// takes it apart, at `loops`.
    fn env(&self, loops: &[Loop]) -> (Option<String>, String) {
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
        let mut ty = Some(balanced(&tys));
        let mut pat = balanced(&pats);
        for l in loops {
            ty = match (ty, &l.ty) {
                (Some(t), Some(lt)) => Some(format!("({t}, {lt})")),
                _ => None,
            };
            pat = format!("({pat}, {})", l.pat);
        }
        (ty, pat)
    }

    /// A closure of the environment (and `extra` parameters) returning
    /// `ret` (if given), with `body`.
    fn closure(&self, loops: &[Loop], extra: &str, ret: Option<&str>, body: &str) -> String {
        let (ty, pat) = self.env(loops);
        let ret = ret.map(|r| format!(" -> {r}")).unwrap_or_default();
        if loops.is_empty() && self.let_types.is_none() {
            format!(
                "fn({}: {}{extra}){ret} {{\n {body}\n}}",
                self.state, self.state_type
            )
        } else {
            let param = match ty {
                Some(t) => format!("ayu_env: {t}"),
                None => "ayu_env".to_string(),
            };
            format!("fn({param}{extra}){ret} {{\n let {pat} = ayu_env\n {body}\n}}")
        }
    }

    /// Whether `e` may make events the derived page cannot reach: an event
    /// written in it, or a function or a `let` that makes one.
    fn has_events(&self, e: &Expr) -> bool {
        makes_events(e, "", &self.event_fns)
    }

    /// The part for the markup element `e`.
    fn element(&mut self, e: &Expr, loops: &[Loop]) -> Out {
        let ExprKind::Call(n, args) = &e.kind else {
            return Err("an element that is not markup".into());
        };
        if n != "std/html.element" || args.len() != 3 {
            return Err(format!("{n} in place of an element"));
        }
        let (ExprKind::Str(tag), ExprKind::List(attrs), ExprKind::List(parts)) =
            (&args[0].kind, &args[1].kind, &args[2].kind)
        else {
            return Err("an element of an unknown shape".into());
        };
        let site = self.sites;
        self.sites += 1;
        // Whether the element is written out inside the one asking for it.
        let nested = std::mem::take(&mut self.nested);
        let m = self.msg_type.clone();
        let mut addressed = std::mem::take(&mut self.body_next);
        let mut raw_statics: Vec<(String, String)> = Vec::new();
        let mut raw_events: Vec<Event> = Vec::new();
        let mut raw_attrs: Vec<(u64, String)> = Vec::new();
        let mut raw_children: Vec<Child> = Vec::new();
        for a in attrs {
            // `name="text"`: written once, not worked out.
            if let ExprKind::Ctor(some, inner) = &a.kind
                && some == "Some"
                && let [
                    Expr {
                        kind: ExprKind::Ctor(c, pv),
                        ..
                    },
                ] = inner.as_slice()
                && c == "std/html.Prop"
                && let [
                    Expr {
                        kind: ExprKind::Str(n),
                        ..
                    },
                    Expr {
                        kind: ExprKind::Str(v),
                        ..
                    },
                ] = pv.as_slice()
                && literal(n)
                && literal(v)
            {
                raw_statics.push((n.clone(), v.clone()));
                continue;
            }
            // An event: its name, and its message, worked out when it happens
            // from what the event says (`ayu_value`).
            let event = match &a.kind {
                ExprKind::Ctor(some, inner) if some == "Some" && inner.len() == 1 => {
                    match &inner[0].kind {
                        ExprKind::Ctor(c, args) if c == "std/html.On" => match args.as_slice() {
                            [
                                Expr {
                                    kind: ExprKind::Str(ev),
                                    ..
                                },
                                msg,
                            ] if literal(ev) => {
                                let h = self.hole(msg);
                                Some(Event::sure(ev, h))
                            }
                            _ => return Err("an event of a name worked out".into()),
                        },
                        ExprKind::Ctor(c, args) if c == "std/html.OnInput" && args.len() == 1 => {
                            let h = self.hole(&args[0]);
                            Some(Event::sure(
                                "input",
                                format!(
                                    "let ayu_env_make = {{\n {h}\n }}\n ayu_env_make(ayu_value)"
                                ),
                            ))
                        }
                        ExprKind::Call(c, args) if c == "std/html.on_typed" && args.len() == 1 => {
                            let h = self.hole(&args[0]);
                            Some(Event::sure(
                                "input",
                                format!(
                                    "let ayu_env_make = {{\n {h}\n }}\n ayu_env_make(html.typed(ayu_value))"
                                ),
                            ))
                        }
                        ExprKind::Call(c, args) if c == "std/html.on_form" && args.len() == 1 => {
                            let h = self.hole(&args[0]);
                            Some(Event::sure(
                                "submit",
                                format!(
                                    "let ayu_env_make = {{\n {h}\n }}\n ayu_env_make(html.form_of(ayu_value))"
                                ),
                            ))
                        }
                        ExprKind::Ctor(c, args) if c == "std/html.OnCheck" && args.len() == 1 => {
                            let h = self.hole(&args[0]);
                            Some(Event::sure(
                                "change",
                                format!(
                                    "let ayu_env_make = {{\n {h}\n }}\n ayu_env_make(ayu_value == \"true\")"
                                ),
                            ))
                        }
                        ExprKind::Call(c, args)
                            if c == "std/html.on_keydown" && args.len() == 1 =>
                        {
                            let h = self.hole(&args[0]);
                            Some(Event {
                                name: "keydown".to_string(),
                                body: format!("html.pressed({{\n {h}\n }}, ayu_value)"),
                                sure: false,
                            })
                        }
                        ExprKind::Ctor(c, _) if c == "std/html.Prop" => None,
                        ExprKind::Call(c, _) if c == "std/html.attr" => None,
                        _ => return Err("an attribute of an unknown shape".into()),
                    }
                }
                ExprKind::Call(c, _)
                    if ["attr_of", "address_of", "value_of"]
                        .iter()
                        .any(|f| c.strip_prefix("std/html.") == Some(f)) =>
                {
                    None
                }
                _ => return Err("an attribute of an unknown shape".into()),
            };
            if let Some(ev) = event {
                addressed = true;
                raw_events.push(ev);
                continue;
            }
            let reads = self.reads(a, loops);
            if reads != 0 {
                addressed = true;
            }
            let hole = self.hole(a);
            raw_attrs.push((reads, hole));
        }
        for p in parts {
            match &p.kind {
                ExprKind::List(xs) if xs.len() == 1 => match &xs[0].kind {
                    ExprKind::Ctor(c, t) if c == "std/html.Text" => match t.as_slice() {
                        [
                            Expr {
                                kind: ExprKind::Str(text),
                                ..
                            },
                        ] if literal(text) => {
                            raw_children.push(Child::Text(text.clone()));
                        }
                        _ => {
                            let reads = self.reads(p, loops);
                            if reads != 0 {
                                addressed = true;
                            }
                            let hole = self.hole(p);
                            raw_children.push(Child::Hole(reads, hole));
                        }
                    },
                    _ => {
                        self.nested = true;
                        self.element(&xs[0], loops)?;
                        if let Some(inner) = self.last_el.take() {
                            raw_children.push(Child::El(Box::new(inner)));
                        }
                    }
                },
                ExprKind::Call(c, xs) if c == "std/html.each" && xs.len() == 2 => {
                    // The loop must be all the element holds: its operations
                    // name the element.
                    if parts.len() != 1 {
                        return Err("a $for beside other content".into());
                    }
                    addressed = true;
                    let el = self.each(&xs[0], &xs[1], loops)?;
                    raw_children.push(Child::Loop(el));
                }
                // `${x}`: a text node of its own when `x` is text, which a
                // shape can hold.
                ExprKind::Call(c, xs) if c == "std/html.nodes" && xs.len() == 1 => {
                    let reads = self.reads(p, loops);
                    if reads != 0 {
                        addressed = true;
                    }
                    let plain_text = self.always_text(&xs[0], loops);
                    if !plain_text && self.has_events(&xs[0]) {
                        return Err("events in what a function or a value gives".into());
                    }
                    let mut x = self.hole(&xs[0]);
                    // A call that gives a page's part may leave its message
                    // type to where it stands (`html.el("b", [], [])`, a
                    // `fn badge[M](...) -> html.Html[M]`): it is said here.
                    if let ExprKind::Call(f, _) = &plain(&xs[0]).kind
                        && (self.html_fns.contains(f)
                            || f.strip_prefix("std/html.").is_some_and(|f| {
                                ["el", "link", "text"].contains(&f) || ELEMENT_FNS.contains(&f)
                            }))
                    {
                        x = format!(
                            "let ayu_part: Array[html.Html[{}]] = html.nodes({{\n{x}\n}})\nayu_part",
                            self.msg_type
                        );
                    }
                    raw_children.push(Child::TextOf(reads, x, plain_text));
                }
                // A value, `$if` or `$match`: worked out again, and the
                // element drawn again if it is not one text, when what it
                // reads changes. Its events could not be reached.
                _ => {
                    if self.has_events(p) {
                        return Err("events inside a value, $if or $match".into());
                    }
                    let reads = self.reads(p, loops);
                    if reads != 0 {
                        addressed = true;
                    }
                    let hole = self.hole(p);
                    raw_children.push(Child::Hole(reads, hole));
                }
            }
        }
        let typed = |x: &str, t: &str| format!("let ayu_typed: {t} = {{\n{x}\n}}\nayu_typed");
        let attr_t = format!("Option[html.Attr[{m}]]");
        let nodes_t = format!("Array[html.Html[{m}]]");
        let raw_attrs: Vec<(u64, String)> = raw_attrs
            .into_iter()
            .map(|(r, x)| (r, typed(&x, &attr_t)))
            .collect();
        let raw_children: Vec<Child> = raw_children
            .into_iter()
            .map(|c| match c {
                Child::Hole(r, x) => Child::Hole(r, typed(&x, &nodes_t)),
                other => other,
            })
            .collect();
        let el = El {
            site,
            tag: tag.clone(),
            addressed,
            statics: raw_statics,
            events: raw_events,
            attrs: raw_attrs,
            children: raw_children,
        };
        if nested {
            self.last_el = Some(el);
            return Ok(String::new());
        }
        Ok(self.write_out(&el, loops))
    }

    /// An element's part written out: the elements it holds that are not
    /// loops are written out in its own create, patch, message and values,
    /// with their values' expressions where they are used. An element that may be drawn
    /// again (a hole that is not one text) has a create of its own.
    fn write_out(&mut self, el: &El, loops: &[Loop]) -> String {
        let m = self.msg_type.clone();
        let (ty, pat) = self.env(loops);
        let param = |name: &str| match &ty {
            Some(t) => format!("{name}: {t}"),
            None => name.to_string(),
        };
        let kept = "browser.Memo";
        let mut out = String::from("{\n");
        // The loops' parts, and the creates of elements drawn again.
        fn lets(el: &El, out: &mut String) {
            for (j, c) in el.children.iter().enumerate() {
                match c {
                    Child::Loop(p) => *out += &format!("let ayu_k{}_{j} = {p}\n", el.site),
                    Child::El(inner) => lets(inner, out),
                    _ => {}
                }
            }
        }
        lets(el, &mut out);
        fn reads(el: &El) -> (u64, Vec<String>) {
            let mut bits = el.attrs.iter().fold(0, |a, (r, _)| a | r);
            let mut loops = Vec::new();
            for (j, c) in el.children.iter().enumerate() {
                match c {
                    Child::TextOf(r, _, _) | Child::Hole(r, _) => bits |= r,
                    Child::El(inner) => {
                        let (b, l) = reads(inner);
                        bits |= b;
                        loops.extend(l);
                    }
                    Child::Loop(_) => loops.push(format!("ayu_k{}_{j}.reads", el.site)),
                    Child::Text(_) => {}
                }
            }
            (bits, loops)
        }
        let redrawn = |el: &El| {
            el.children
                .iter()
                .any(|c| matches!(c, Child::Hole(..) | Child::TextOf(_, _, false)))
        };
        // The environment's names that code reads (through its holes): the
        // others are taken apart as `_`, so they are not counted.
        let holes = &self.holes;
        let names_in = |x: &str| -> std::collections::HashSet<String> {
            fn vars(e: &Expr, out: &mut std::collections::HashSet<String>) {
                if let ExprKind::Var(v) = &e.kind {
                    out.insert(v.clone());
                }
                for c in children(e) {
                    vars(c, out);
                }
            }
            let mut out = std::collections::HashSet::new();
            let mut rest = x;
            while let Some(i) = rest.find("ayu_hole(") {
                rest = &rest[i + "ayu_hole(".len()..];
                let n: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                if let Ok(n) = n.parse::<usize>()
                    && let Some(h) = holes.get(n)
                {
                    vars(h, &mut out);
                }
            }
            out
        };
        let pat_for = |x: &str| -> Option<String> {
            let used = names_in(x);
            let mut p = String::new();
            let mut any = false;
            let mut word = String::new();
            for ch in pat.chars().chain(std::iter::once(' ')) {
                if ch.is_alphanumeric() || ch == '_' {
                    word.push(ch);
                } else {
                    if !word.is_empty() {
                        if used.contains(&word) {
                            any = true;
                            p += &word;
                        } else {
                            p.push('_');
                        }
                        word.clear();
                    }
                    if ch != ' ' || !p.is_empty() {
                        p.push(ch);
                    }
                }
            }
            any.then(|| p.trim_end().to_string())
        };
        let with = |e: &str, x: &str| match pat_for(x) {
            Some(p) => format!("{{\nlet {p} = {e}\n{x}\n}}"),
            None => format!("{{\n{x}\n}}"),
        };
        // `let PAT = ayu_e` at the head of a closure, for what its body reads.
        let take_apart = |body: &str| match pat_for(body) {
            Some(p) => body.replacen(
                "let ayu_env_pat = ayu_e\n",
                &format!("let {p} = ayu_e\n"),
                1,
            ),
            None => body.replacen("let ayu_env_pat = ayu_e\n", "", 1),
        };
        // create
        fn create(
            el: &El,
            key: &str,
            out: &mut String,
            redrawn: &dyn Fn(&El) -> bool,
            top: bool,
            m: &str,
        ) {
            if !top && redrawn(el) {
                *out += &format!("memo = ayu_c{}(ayu_e, at, \"\", memo)\n", el.site);
                return;
            }
            let a = format!("ayu_at{}", el.site);
            *out += &format!(
                "let {a} = browser.g_open({:?}, at, \"{}\", {}, {key})\n",
                el.tag, el.site, el.addressed
            );
            for (n, v) in &el.statics {
                *out += &format!("dom_attr({n:?}, {v:?})\n");
            }
            for Event { name, .. } in &el.events {
                *out += &format!("dom_attr(\"ayu:on:{name}\", \"\")\n");
            }
            for (_, x) in &el.attrs {
                *out += &format!("browser.g_attr({{\n{x}\n}}, {a})\n");
            }
            for (j, c) in el.children.iter().enumerate() {
                match c {
                    Child::Text(t) => *out += &format!("dom_text({t:?})\n"),
                    Child::TextOf(_, x, true) => {
                        *out += &format!("dom_text(browser.g_str({{\n{x}\n}}))\n")
                    }
                    Child::TextOf(_, x, false) => {
                        *out += &format!(
                            "match html.text_of({{\n{x}\n}}) {{\nSome(ayu_x) => dom_text(ayu_x)\nNone => {{\nlet ayu_n: Array[html.Html[{m}]] = html.nodes({{\n{x}\n}})\nbrowser.g_nodes(ayu_n)\n}}\n}}\n"
                        )
                    }
                    Child::Hole(_, x) => *out += &format!("browser.g_nodes({{\n{x}\n}})\n"),
                    Child::El(inner) => create(inner, "\"\"", out, redrawn, false, m),
                    Child::Loop(_) => {
                        *out += &format!(
                            "let ayu_mk{0}_{j} = ayu_k{0}_{j}.create\nmemo = ayu_mk{0}_{j}(ayu_e, at, \"\", memo)\n",
                            el.site
                        )
                    }
                }
            }
            *out += &format!("dom_close()\nlet _ = {a}\n");
        }
        // The creates of elements drawn again, innermost first.
        fn own_creates(
            el: &El,
            top: bool,
            out: &mut String,
            redrawn: &dyn Fn(&El) -> bool,
            head: &dyn Fn(&str) -> String,
            m: &str,
            take: &dyn Fn(&str) -> String,
        ) {
            for c in &el.children {
                if let Child::El(inner) = c {
                    own_creates(inner, false, out, redrawn, head, m, take);
                }
            }
            if !top && redrawn(el) {
                let mut c = head(&format!("ayu_c{}", el.site));
                create(el, "key", &mut c, redrawn, true, m);
                c += "memo\n}\n";
                *out += &take(&c);
            }
        }
        let head = |name: &str| {
            format!(
                "let {name} = fn({}, at: String, key: String, memo0: {kept}) -> {kept} with Dom {{\nvar memo = memo0\nlet ayu_env_pat = ayu_e\n",
                param("ayu_e")
            )
        };
        own_creates(el, true, &mut out, &redrawn, &head, &m, &take_apart);
        let mut c = head("ayu_create");
        create(el, "key", &mut c, &redrawn, true, &m);
        c += "memo\n}\n";
        out += &take_apart(&c);
        // patch
        fn patch(
            el: &El,
            out: &mut String,
            redrawn: &dyn Fn(&El) -> bool,
            with: &dyn Fn(&str, &str) -> String,
            reads: &dyn Fn(&El) -> (u64, Vec<String>),
            outer: &str,
        ) {
            let (bits, loops) = reads(el);
            let any: Vec<String> = std::iter::once(format!("changed.bit_and({bits}) != 0"))
                .chain(loops.iter().map(|l| format!("changed.bit_and({l}) != 0")))
                .collect();
            let a = format!("ayu_at{}", el.site);
            let whole = std::mem::take(out);
            // (A test the element's parent made already is not made again.)
            let cond = any.join(" || ");
            *out += &if cond == outer {
                "{\n".to_string()
            } else {
                format!("if {cond} {{\n")
            };
            let opened = out.len();
            for (r, x) in &el.attrs {
                if *r != 0 {
                    *out += &format!(
                        "if changed.bit_and({r}) != 0 {{\nbrowser.g_attr_patch({}, {}, {a})\n}}\n",
                        with("e0", x),
                        with("e1", x)
                    );
                }
            }
            let holes = redrawn(el);
            let r_ = format!("ayu_redraw{}", el.site);
            if holes {
                *out += &format!("var {r_} = false\n");
            }
            for (j, c) in el.children.iter().enumerate() {
                let guard = if holes {
                    format!("!{r_} && ")
                } else {
                    String::new()
                };
                match c {
                    Child::Hole(r, x) if *r != 0 => {
                        *out += &format!(
                            "if {guard}changed.bit_and({r}) != 0 {{\n{r_} = browser.g_hole_patch({}, {}, {a}, {j})\n}}\n",
                            with("e0", x),
                            with("e1", x)
                        )
                    }
                    Child::TextOf(r, x, true) if *r != 0 => {
                        // Text stays text: compared as what it is, and set
                        // (its address made) only when it changed.
                        let test = format!("changed.bit_and({r}) != 0");
                        let set = format!(
                            "browser.g_set_text({}, {}, at, \"{}\", {j})\n",
                            with("e0", &format!("{{\n{x}\n}}")),
                            with("e1", &format!("{{\n{x}\n}}")),
                            el.site
                        );
                        *out += &if guard.is_empty() && test == cond {
                            set
                        } else {
                            format!("if {guard}{test} {{\n{set}}}\n")
                        };
                    }
                    Child::TextOf(r, x, false) if *r != 0 => {
                        let t = |e: &str| with(e, &format!("html.text_of({{\n{x}\n}})"));
                        *out += &format!(
                            "if {guard}changed.bit_and({r}) != 0 {{\n{r_} = browser.g_text_patch({}, {}, {a}, {j})\n}}\n",
                            t("e0"),
                            t("e1")
                        )
                    }
                    Child::El(inner) => {
                        if holes {
                            *out += &format!("if !{r_} {{\n");
                        }
                        patch(inner, out, redrawn, with, reads, &cond);
                        if holes {
                            *out += "}\n";
                        }
                    }
                    Child::Loop(_) => {
                        let g = if holes {
                            format!("if !{r_} ")
                        } else {
                            String::new()
                        };
                        *out += &format!(
                            "{g}{{\nlet ayu_fx = ayu_k{0}_{j}.patch\nmemo = ayu_fx(e0, e1, changed, at, {a}, memo)\n}}\n",
                            el.site
                        );
                    }
                    _ => {}
                }
            }
            if holes {
                *out += &format!(
                    "if {r_} {{\nmemo = browser.g_replace({a}, at, memo)\nmemo = ayu_c{}(e1, at, browser.g_key(at), memo)\ndom_close()\n}}\n",
                    el.site
                );
            }
            // The address is made only where the patch writes to it.
            let body = out.split_off(opened);
            let used = body
                .match_indices(&a)
                .any(|(i, _)| !body[i + a.len()..].starts_with(|c: char| c.is_ascii_digit()));
            if used {
                *out += &format!(
                    "let {a} = if at == \"\" {{ \"{0}\" }} else {{ at + \"\\t{0}\" }}\n",
                    el.site
                );
            }
            *out += &body;
            *out += "}\n";
            *out = whole + out.as_str();
        }
        // The top element drawn again uses ayu_create.
        let mut body = String::new();
        patch(el, &mut body, &redrawn, &with, &reads, "");
        let body = body.replace(&format!("ayu_c{}(e1", el.site), "ayu_create(e1");
        let (bits, loops_reads) = reads(el);
        out += &format!(
            "let ayu_all = {bits}{}\n",
            loops_reads
                .iter()
                .map(|l| format!(".bit_or({l})"))
                .collect::<String>()
        );
        out += &format!(
            "let ayu_patch = fn({}, {}, changed: Int, at: String, parent: String, memo0: {kept}) -> {kept} with Dom {{\nvar memo = memo0\nlet _ = parent\n{body}memo\n}}\n",
            param("e0"),
            param("e1")
        );
        // message
        fn message(el: &El, out: &mut String) {
            if !el.events.is_empty() {
                *out += &format!("if browser.g_here(segs, \"{}\") {{\n", el.site);
                for Event { name, body, sure } in &el.events {
                    // A message that is always made is returned as it is,
                    // not built in a `Some`, taken apart and built again.
                    *out += &if *sure {
                        format!(
                            "if event == {name:?} {{\nlet ayu_value = said\nreturn Some({{\n{body}\n}})\n}}\n"
                        )
                    } else {
                        format!(
                            "if event == {name:?} {{\nmatch {{\nlet ayu_value = said\n{body}\n}} {{\nSome(ayu_m) => return Some(ayu_m)\nNone => {{}}\n}}\n}}\n"
                        )
                    };
                }
                *out += "}\n";
            }
            for (j, c) in el.children.iter().enumerate() {
                match c {
                    Child::El(inner) => message(inner, out),
                    Child::Loop(_) => {
                        *out += &format!(
                            "{{\nlet ayu_ask = ayu_k{0}_{j}.message\nmatch ayu_ask(ayu_e, at, segs, event, said, memo) {{\nSome(ayu_m) => return Some(ayu_m)\nNone => {{}}\n}}\n}}\n",
                            el.site
                        )
                    }
                    _ => {}
                }
            }
        }
        let mut msg = String::new();
        message(el, &mut msg);
        out += &take_apart(&format!(
            "let ayu_message = fn({}, at: String, segs: Array[String], event: String, said: String, memo: {kept}) -> Option[{m}] {{\nlet ayu_env_pat = ayu_e\n{msg}let _ = ayu_e\nlet _ = at\nlet _ = memo\nNone\n}}\n",
            param("ayu_e")
        ));
        // shape and values
        fn template(el: &El) -> Option<String> {
            let mut t = format!("<{}", el.tag);
            if el.addressed {
                t += &format!(" ayu-at=\"{}\"", el.site);
            }
            if !el.events.is_empty() {
                let kinds: Vec<&str> = el.events.iter().map(|e| e.name.as_str()).collect();
                t += &format!(" ayu-on=\"{}\"", kinds.join(" "));
            }
            for (n, v) in &el.statics {
                t += &format!(" {n}=\"{}\"", escape_html(v));
            }
            for k in 0..el.attrs.len() {
                t += &format!(" ayu-a{k}");
            }
            t.push('>');
            for c in &el.children {
                match c {
                    Child::Text(x) => t += &escape_html(x),
                    Child::TextOf(..) => t += "<!--t-->",
                    Child::El(inner) => t += &template(inner)?,
                    Child::Loop(_) | Child::Hole(..) => return None,
                }
            }
            if VOID.contains(&el.tag.as_str()) {
                return None;
            }
            t += &format!("</{}>", el.tag);
            Some(t)
        }
        fn values(el: &El, out: &mut String) {
            for (_, x) in &el.attrs {
                *out += &format!("acc = acc + browser.g_value({{\n{x}\n}})\n");
            }
            for c in &el.children {
                match c {
                    Child::TextOf(_, x, true) => {
                        *out += &format!("acc = acc + \"\\u{{0}}\" + browser.g_str({{\n{x}\n}})\n")
                    }
                    Child::TextOf(_, x, false) => {
                        *out += &format!(
                            "match browser.g_text_value(html.text_of({{\n{x}\n}})) {{\nSome(ayu_v) => {{\nacc = acc + ayu_v\n}}\nNone => return \"\\u{{2}}\"\n}}\n"
                        )
                    }
                    Child::El(inner) => values(inner, out),
                    _ => {}
                }
            }
        }
        let tpl = template(el);
        match &tpl {
            Some(_) => {
                let mut v = String::new();
                values(el, &mut v);
                out += &take_apart(&format!(
                    "let ayu_values = fn({}) -> String {{\nlet ayu_env_pat = ayu_e\nlet _ = ayu_e\nvar acc = \"\"\n{v}acc\n}}\n",
                    param("ayu_e")
                ));
            }
            None => {
                out += &format!(
                    "let ayu_values = fn({}) -> String {{\nlet _ = ayu_e\n\"\"\n}}\n",
                    param("ayu_e")
                )
            }
        }
        out += &format!(
            "browser.Part {{ reads: ayu_all, site: \"{}\", create: ayu_create, patch: ayu_patch, message: ayu_message, template: {:?}, values: ayu_values }}\n}}",
            el.site,
            tpl.unwrap_or_default()
        );
        out
    }

    /// `$for pattern in list [key k] { <element> }`.
    fn each(&mut self, list: &Expr, lambda: &Expr, loops: &[Loop]) -> Out {
        let ExprKind::Lambda { params, body, .. } = &lambda.kind else {
            return Err("a $for of an unknown shape".into());
        };
        let [(param, None, _)] = params.as_slice() else {
            return Err("a $for of an unknown shape".into());
        };
        // A pattern is matched in the body: `match param { pattern => ... }`.
        let mut names = Vec::new();
        let (pat, body) = match &plain(body).kind {
            ExprKind::Match(on, arms)
                if param.starts_with(parser::PARAM_PREFIX)
                    && matches!(&on.kind, ExprKind::Var(v) if v == param)
                    && arms.len() == 1 =>
            {
                let pat = pattern_text(&arms[0].pat, &mut names)
                    .ok_or("a $for pattern of an unknown shape")?;
                (pat, &arms[0].body)
            }
            _ => {
                names.push(param.clone());
                (param.clone(), &**body)
            }
        };
        // `html.keyed(k, { html.children([[<element>]]) })`, or the children.
        let (key, content) = match &plain(body).kind {
            ExprKind::Call(keyed, kargs) if keyed == "std/html.keyed" && kargs.len() == 2 => {
                (Some(&kargs[0]), &kargs[1])
            }
            _ => (None, body),
        };
        let ExprKind::Call(ch, cargs) = &plain(content).kind else {
            return Err("a $for body of an unknown shape".into());
        };
        if ch != "std/html.children" || cargs.len() != 1 {
            return Err("a $for body of an unknown shape".into());
        }
        let el = match &cargs[0].kind {
            ExprKind::List(parts) => match parts.as_slice() {
                [
                    Expr {
                        kind: ExprKind::List(els),
                        ..
                    },
                ] if els.len() == 1 => &els[0],
                _ => return Err("a $for body that is not one element".into()),
            },
            _ => return Err("a $for body of an unknown shape".into()),
        };
        // The element type, when the list is a field written `Array[T]`.
        let field_at = match &list.kind {
            ExprKind::Field(of, field) if matches!(&of.kind, ExprKind::Var(v) if *v == self.state) => {
                self.fields.iter().position(|(n, _)| n == field)
            }
            _ => None,
        };
        // Where `update` says what it did to the list, when it is a field
        // and only the state is around it.
        let hint_at: i64 = match field_at {
            Some(f) if loops.is_empty() => match self.hint_lists.iter().position(|x| *x == f) {
                Some(k) => k as i64,
                None => {
                    self.hint_lists.push(f);
                    (self.hint_lists.len() - 1) as i64
                }
            },
            _ => -1,
        };
        // The code written for a loop names its element's type.
        let item_ty = Some(self.loop_item(list, loops).ok_or(
            "a $for over a list whose element type is not seen here (a let with a type before the markup says it: `let xs: Array[Int] = ...`)",
        )?);
        let site = self.sites;
        self.sites += 1;
        let list_reads = self.reads(list, loops);
        let mut inner = loops.to_vec();
        inner.push(Loop {
            pat: pat.clone(),
            names: names.clone(),
            ty: item_ty.clone(),
        });
        let list_hole = self.hole(list);
        // A filter kept with its places: the list the environment keeps,
        // and what the step did to it.
        let let_hint = match &plain(list).kind {
            ExprKind::Var(n) if self.positional.contains(n) => {
                self.pos_holes.push((self.holes.len() - 1, n.clone()));
                format!(
                    "Some({})",
                    self.closure(loops, "", Some("Array[Int]"), &format!("ayu_h_{n}"))
                )
            }
            _ => "None".to_string(),
        };
        let list_ret = item_ty.as_ref().map(|t| format!("Array[{t}]"));
        let list_fn = self.closure(loops, "", list_ret.as_deref(), &list_hole);
        let key_fn = match key {
            Some(k) => {
                // A loop keeps its keys from one message to the next, so a
                // key reads its element alone.
                if self.reads(k, &inner) & !item_bit(inner.len()) != 0 {
                    return Err("a $for key that reads more than its element".into());
                }
                let h = self.hole(k);
                format!(
                    "Some({})",
                    self.closure(&inner, "", Some("String"), &format!("browser.key_of({h})"))
                )
            }
            None => "None".to_string(),
        };
        let first_hole = self.holes.len();
        self.body_next = true;
        let body = self.element(el, &inner)?;
        // A field the body reads only as `x == state.field` (x reading the
        // element alone): when only it changes, only the elements whose `x`
        // is its old or new value are worked out again.
        let (join_bits, touched, join_key) = match (self.join(first_hole, &inner), &item_ty) {
            (Some((field, x)), Some(t)) if loops.is_empty() && self.let_types.is_none() => {
                let hole = self.hole(&x);
                let s = &self.state_type;
                let at = self
                    .fields
                    .iter()
                    .position(|(n, _)| *n == field)
                    .ok_or("a join on no field")?;
                // When `x` is the key, the elements are found by their keys.
                let join_key = match key {
                    Some(k) if same_path(k, &x) => {
                        format!(
                            "Some(fn(ayu_s: {s}) -> String {{ browser.key_of(ayu_s.{field}) }})"
                        )
                    }
                    _ => "None".to_string(),
                };
                (
                    1u64 << at,
                    format!(
                        "Some(fn(ayu_old: {s}, ayu_new: {s}, {pat}: {t}) -> Bool {{\n let ayu_x = {{\n {hole}\n }}\n ayu_x == ayu_old.{field} || ayu_x == ayu_new.{field}\n}})"
                    ),
                    join_key,
                )
            }
            _ => (0, "None".to_string(), "None".to_string()),
        };
        let bit = item_bit(inner.len());
        // The elements may change when the field's do, or, for a list worked
        // out from the state, when anything it reads does.
        let items = match field_at {
            Some(i) => 1u64 << (ITEMS + i),
            None => list_reads | ((list_reads & ((1 << ITEMS) - 1)) << ITEMS),
        };
        let same = match &item_ty {
            Some(t) if self.eq_types.contains(t) => {
                format!("Some(fn(a: {t}, b: {t}) -> Bool {{ a == b }})")
            }
            _ => "None".to_string(),
        };
        if let_hint == "None" {
            let (ty, _) = self.env(loops);
            let param = |name: &str| match &ty {
                Some(t) => format!("{name}: {t}"),
                None => name.to_string(),
            };
            let items_t = list_ret
                .clone()
                .map(|t| format!(": {t}"))
                .unwrap_or_default();
            let item_t = item_ty
                .clone()
                .map(|t| format!(": {t}"))
                .unwrap_or_default();
            let kept = "browser.Memo";
            let keyed = key_fn != "None";
            let key_of = if keyed {
                "ayu_kf((ayu_e, ayu_x))".to_string()
            } else {
                "\"${ayu_i}\"".to_string()
            };
            let key_let = match key_fn.strip_prefix("Some(") {
                Some(k) => format!("let ayu_kf = {}\n", &k[..k.len() - 1]),
                None => String::new(),
            };
            let (touched_let, touched_call) = match touched.strip_prefix("Some(") {
                Some(t) => (
                    format!("let ayu_touched = {}\n", &t[..t.len() - 1]),
                    "ayu_touched(e0, e1, x)".to_string(),
                ),
                None => (String::new(), "true".to_string()),
            };
            let same_let = if same == "None" {
                String::new()
            } else {
                format!("let ayu_same = {same}\n")
            };
            let mask = if same == "None" {
                "inner".to_string()
            } else {
                "match ayu_same {\nSome(eq) => if inner != changed && eq(old, x) { changed } else { inner }\nNone => inner\n}".to_string()
            };
            // What `update` said it did to the list, when it says.
            let hint_part = if hint_at < 0 {
                String::new()
            } else {
                format!(
                    "let h = browser.g_hint(memo, {hint_at})\nlet set = if h.get(0) == Some(1) && olds.len() == news.len() && changed.bit_and(body_reads.bit_and({items}.bit_or({list_reads}).bit_or({bit}).bit_not())) == 0 {{ browser.g_sets(h, news.len()) }} else {{ [-1] }}\n\
let in_place = set.get(0) != Some(-1) && (h.len() == 1 || set.len() > 0) && {{\nvar same_keys = true\nfor i in set {{\nif ayu_key1(e0, olds.at(i), i) != ayu_key1(e1, news.at(i), i) {{\nsame_keys = false\n}}\n}}\nsame_keys\n}}\n\
if in_place {{\nlet inner = changed.bit_or({bit})\nfor i in set {{\nlet (old, x) = (olds.at(i), news.at(i))\nlet mask = {mask}\nif mask.bit_and(body_reads) != 0 {{\nmemo = fix((e0, old), (e1, x), mask, browser.g_join(here, ayu_key1(e1, x, i)), parent, memo)\n}}\n}}\n}} else "
                )
            };
            // With a join, only the elements it touches.
            let (join_part, go_open, go_close) = if touched == "None" {
                (String::new(), String::new(), String::new())
            } else {
                (
                    format!(
                        "let joined = changed.bit_and(body_reads).bit_and({join_bits}.bit_not()) == 0\n"
                    ),
                    format!("if !joined || {touched_call} {{\n"),
                    "}\n".to_string(),
                )
            };
            return Ok(format!(
                "{{\nlet ayu_body = {body}\nlet ayu_list = {list_fn}\n{key_let}{same_let}{touched_let}\
let ayu_key1 = fn({}, ayu_x{item_t}, ayu_i: Int) -> String {{\nlet _ = ayu_e\nlet _ = ayu_x\nlet _ = ayu_i\n{key_of}\n}}\n\
let ayu_keys = fn({}, ayu_xs{items_t}) -> Array[String] {{\nvar ayu_ks: Array[String] = Array.with_capacity(ayu_xs.len())\nfor ayu_x in ayu_xs {{\nayu_ks = ayu_ks.push(ayu_key1(ayu_e, ayu_x, ayu_ks.len()))\n}}\nayu_ks\n}}\n\
let ayu_create = fn({}, at: String, unused: String, memo0: {kept}) -> {kept} with Dom {{\nvar memo = memo0\nlet here = browser.g_join(at, \"{site}\")\nlet xs = ayu_list(e)\nlet ks = ayu_keys(e, xs)\nvar batch: Array[String] = []\nvar i = 0\nfor x in xs {{\nlet k = ks.at(i)\nlet (b, m) = browser.g_row(batch, ayu_body, (e, x), browser.g_join(here, k), k, memo)\nbatch = b\nmemo = m\ni = i + 1\n}}\nbrowser.g_flush(batch, ayu_body.template)\nlet _ = unused\nmemo\n}}\n\
let ayu_reads = {list_reads}.bit_or(ayu_body.reads.bit_and({bit}.bit_not()))\n\
let ayu_patch = fn({}, {}, changed: Int, at: String, parent: String, memo0: {kept}) -> {kept} with Dom {{\nvar memo = memo0\nif changed.bit_and(ayu_reads) != 0 {{\nlet here = browser.g_join(at, \"{site}\")\nlet olds = ayu_list(e0)\nlet news = ayu_list(e1)\nlet fix = ayu_body.patch\nlet body_reads = ayu_body.reads\n\
{hint_part}if changed.bit_and({list_reads}) != 0 {{\nlet k0 = ayu_keys(e0, olds)\nlet k1 = ayu_keys(e1, news)\nlet from = browser.g_from(k0, k1)\n\
if browser.g_moved(from, k0.len()) && browser.g_order(parent, from, k0.len(), k1) {{\n\nvar batch: Array[String] = []\nvar q = 0\nfor x in news {{\nif from.at(q) < 0 {{\nlet k = k1.at(q)\nlet (b, m) = browser.g_row(batch, ayu_body, (e1, x), browser.g_join(here, k), k, memo)\nbatch = b\nmemo = m\n}}\nq = q + 1\n}}\nbrowser.g_flush(batch, ayu_body.template)\ndom_close()\n}}\n\
let inner = if {} || changed.bit_and({items}) != 0 {{ changed.bit_or({bit}) }} else {{ changed }}\nif inner.bit_and(body_reads) != 0 {{\nvar n = 0\nfor x in news {{\nlet o = from.at(n)\nif o >= 0 {{\nlet old = olds.at(o)\nlet mask = {mask}\nif mask.bit_and(body_reads) != 0 {{\nmemo = fix((e0, old), (e1, x), mask, browser.g_join(here, k1.at(n)), parent, memo)\n}}\n}}\nn = n + 1\n}}\n}}\n\
}} else if changed.bit_and(body_reads) != 0 {{\n{join_part}var n = 0\nfor x in news {{\n{go_open}match olds.get(n) {{\nSome(old) => {{\nmemo = fix((e0, old), (e1, x), changed, browser.g_join(here, ayu_key1(e1, x, n)), parent, memo)\n}}\nNone => {{}}\n}}\n{go_close}n = n + 1\n}}\n}}\n}}\nmemo\n}}\n\
let ayu_message = fn({}, at: String, segs: Array[String], event: String, said: String, memo: {kept}) -> Option[{m}] {{\nif segs.len() >= 2 && segs.get(0) == Some(\"{site}\") {{\nlet here = browser.g_join(at, \"{site}\")\nlet k = segs.get(1).unwrap_or(\"\")\nlet ask = ayu_body.message\nlet xs = ayu_list(e)\nvar i = 0\nfor x in xs {{\nif ayu_key1(e, x, i) == k {{\nreturn ask((e, x), browser.g_join(here, k), browser.g_rest(segs, 2), event, said, memo)\n}}\ni = i + 1\n}}\n}}\nNone\n}}\n\
let ayu_values = fn({}) -> String {{\nlet _ = e\n\"\"\n}}\n\
browser.Part {{ reads: ayu_reads, site: \"\", create: ayu_create, patch: ayu_patch, message: ayu_message, template: \"\", values: ayu_values }}\n}}",
                param("ayu_e"),
                param("ayu_e"),
                param("e"),
                param("e0"),
                param("e1"),
                if keyed { "false" } else { "true" },
                param("e"),
                param("e"),
                m = self.msg_type,
            ));
        }
        Ok(format!(
            "browser.d_each({site}, {hint_at}, {list_reads}, {items}, {bit}, {same}, {join_bits}, {touched}, {join_key}, {let_hint}, {list_fn}, {key_fn}, {body})"
        ))
    }

    /// The type of the elements of `list`, when it is a field of the state
    /// written `Array[T]`, or such a field through `enumerate`, `filter`,
    /// `reverse`, `sort_by` ...
    /// Whether a hole is always text: a text literal or template, a whole
    /// number, a `len()`, or a `String` or `Int` field of the state or of a
    /// loop's item.
    fn always_text(&self, e: &Expr, loops: &[Loop]) -> bool {
        match &plain(e).kind {
            ExprKind::Str(_) | ExprKind::Template(_) | ExprKind::Int(_) => true,
            ExprKind::Method(_, m, a) => m == "len" && a.is_empty(),
            ExprKind::Field(of, field) => match &plain(of).kind {
                ExprKind::Var(v) if *v == self.state => self.fields.iter().any(|(n, t)| {
                    n == field && matches!(type_text(t).as_deref(), Some("String" | "Int"))
                }),
                ExprKind::Var(v) => loops
                    .iter()
                    .rev()
                    .find(|l| l.names.contains(v))
                    .is_some_and(|l| {
                        l.pat == *v
                            && l.ty.as_ref().is_some_and(|t| {
                                self.text_fields.iter().any(|(s, f)| s == t && f == field)
                            })
                    }),
                _ => false,
            },
            _ => false,
        }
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

    /// The type of the elements a `$for` inside `loops` goes through: what
    /// [`Gen::item_type`] says, or the type of the list where its form says
    /// (see [`Gen::body_type`]), with the state, `view`'s lets and the
    /// elements of the loops around it in scope.
    fn loop_item(&self, list: &Expr, loops: &[Loop]) -> Option<String> {
        let mut names = self.view_names();
        let mut hidden = false;
        for l in loops {
            hidden |= l.names.contains(&self.state);
            bound_types(l, &mut names);
        }
        // (A loop's name may be that of the state or of a let.)
        let outer = if hidden { None } else { self.item_type(list) };
        outer.or_else(|| array_of(&self.body_type(list, &names)?))
    }

    /// The state and `view`'s lets that are lists, with their types.
    fn view_names(&self) -> Vec<(String, String)> {
        let mut names = vec![(self.state.clone(), self.state_type.clone())];
        for (n, t) in &self.let_items {
            names.push((n.clone(), format!("Array[{t}]")));
        }
        names
    }

    /// The one field of the state the holes from `first` read, each time as
    /// `x == state.field` with `x` reading only the innermost loop's element,
    /// with that `x`.
    fn join(&self, first: usize, loops: &[Loop]) -> Option<(String, Expr)> {
        let bit = item_bit(loops.len());
        let mut found: Vec<(String, Expr)> = Vec::new();
        let mut other = false;
        for h in &self.holes[first..] {
            self.joins_in(h, loops, bit, &mut found, &mut other);
        }
        match found.as_slice() {
            [one] if !other => Some(one.clone()),
            _ => None,
        }
    }

    fn joins_in(
        &self,
        e: &Expr,
        loops: &[Loop],
        bit: u64,
        found: &mut Vec<(String, Expr)>,
        other: &mut bool,
    ) {
        let field_of = |e: &Expr| match &e.kind {
            ExprKind::Field(of, f) if matches!(&of.kind, ExprKind::Var(v) if *v == self.state) => {
                Some(f.clone())
            }
            _ => None,
        };
        if let ExprKind::Binary(crate::ast::BinOp::Eq, a, b) = &e.kind {
            for (x, s) in [(a, b), (b, a)] {
                if let Some(f) = field_of(s)
                    && self.reads(x, loops) == bit
                {
                    found.push((f, (**x).clone()));
                    return;
                }
            }
        }
        // The state read otherwise, directly or through a `let`.
        let through_let = matches!(&e.kind, ExprKind::Var(v)
            if self.lets.iter().any(|(n, _, r)| n == v && *r != 0));
        if field_of(e).is_some()
            || through_let
            || matches!(&e.kind, ExprKind::Var(v) if *v == self.state)
        {
            *other = true;
            return;
        }
        for c in children(e) {
            self.joins_in(c, loops, bit, found, other);
        }
    }

    /// What the arm's value, `(state, commands)`, changes of the state.
    fn changes(&self, e: &Expr) -> u64 {
        let all = self.all_fields();
        match &plain(e).kind {
            ExprKind::Ctor(t, xs) if t == "Tuple2" && xs.len() == 2 => self.state_changes(&xs[0]),
            ExprKind::Block(b) => b.tail.as_ref().map_or(all, |t| self.changes(t)),
            ExprKind::If(_, then, otherwise) => {
                let a = then.tail.as_ref().map_or(all, |t| self.changes(t));
                let b = otherwise.as_ref().map_or(all, |o| self.changes(o));
                a | b
            }
            ExprKind::Match(_, arms) => arms.iter().fold(0, |acc, a| acc | self.changes(&a.body)),
            _ => all,
        }
    }

    fn state_changes(&self, e: &Expr) -> u64 {
        let all = self.all_fields();
        match &plain(e).kind {
            ExprKind::Var(v) if *v == self.state => 0,
            ExprKind::StructLit(_, fs) => {
                let mut out = 0;
                for (i, (name, ty)) in self.fields.iter().enumerate() {
                    let value = fs.iter().find(|(n, _, _)| n == name).map(|(_, v, _)| v);
                    let same = value.is_some_and(|v| {
                        matches!(&v.kind, ExprKind::Field(of, f)
                                if f == name && matches!(&of.kind, ExprKind::Var(s) if *s == self.state))
                    });
                    if !same {
                        out |= 1 << i;
                        let list = matches!(ty, TypeExpr::Named(a, _, _) if a == "Array");
                        if list && !value.is_some_and(|v| self.keeps_items(v, name)) {
                            out |= 1 << (ITEMS + i);
                        }
                    }
                }
                out
            }
            ExprKind::Block(b) => b.tail.as_ref().map_or(all, |t| self.state_changes(t)),
            ExprKind::If(_, then, otherwise) => {
                let a = then.tail.as_ref().map_or(all, |t| self.state_changes(t));
                let b = otherwise.as_ref().map_or(all, |o| self.state_changes(o));
                a | b
            }
            ExprKind::Match(_, arms) => arms
                .iter()
                .fold(0, |acc, a| acc | self.state_changes(&a.body)),
            _ => all,
        }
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

/// What a build says of the derived page, for `updates.json`: each let of
/// `view`, how it is worked out; and each message, what it works out again.
#[derive(Default)]
struct Facts {
    derived: bool,
    why: Option<String>,
    lets: Vec<String>,
    page_whole: Vec<String>,
    messages: Vec<String>,
    /// The operations the lets are worked out by, in the order a page
    /// built to count costs names them (see [`count_costs`]).
    ops: Vec<String>,
    /// The followed lists the page keeps a reference to, which `update`
    /// copies to change.
    copied: Vec<String>,
}

impl Facts {
    fn json(&self) -> String {
        format!(
            "{{\n  \"derived\": true,\n  \"lets_follow\": {},\n  \"why_not\": {},\n  \"lets\": [\n    {}\n  ],\n  \"page_reads_whole\": [{}],\n  \"messages\": [\n    {}\n  ],\n  \"ops\": [{}],\n  \"update_copies\": [{}]\n}}\n",
            self.derived,
            self.why
                .as_deref()
                .map_or("null".into(), |w| json_str(&strip_ticks(w))),
            self.lets.join(",\n    "),
            self.page_whole
                .iter()
                .map(|n| json_str(n))
                .collect::<Vec<_>>()
                .join(", "),
            self.messages.join(",\n    "),
            self.ops
                .iter()
                .map(|n| json_str(n))
                .collect::<Vec<_>>()
                .join(", "),
            self.copied
                .iter()
                .map(|n| json_str(n))
                .collect::<Vec<_>>()
                .join(", ")
        )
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

/// Whether `e` calls one of `fns`, builds one of `ctors` or calls one of
/// the methods `methods`.
fn uses_any(e: &Expr, fns: &[&str], ctors: &[&str], methods: &[&str]) -> bool {
    let hit = match &e.kind {
        ExprKind::Call(n, _) => fns.contains(&n.as_str()),
        ExprKind::Ctor(n, _) => ctors.contains(&n.rsplit('.').next().unwrap_or(n)),
        ExprKind::Var(n) => fns.contains(&n.as_str()),
        ExprKind::Method(_, m, _) => methods.contains(&m.as_str()),
        _ => false,
    };
    hit || children(e)
        .into_iter()
        .any(|c| uses_any(c, fns, ctors, methods))
}

/// Whether the app gives no commands, listens to nothing (its address
/// included), hears nothing from JavaScript and keeps no state over a
/// reload: then its events are
/// only its page's (`browser.dispatch_lean`).
pub(crate) fn lean_app(items: &[Item], loaded: &[Item]) -> bool {
    // Every function of std/browser that gives a command or a subscription,
    // or a request, whose methods do: read from the package, so that a new
    // one is not forgotten here.
    let fns: Vec<&str> = loaded
        .iter()
        .filter_map(|i| match i {
            Item::Fn(f) if f.name.starts_with("std/browser.") => match &f.ret {
                // (Its own types, as the package names them.)
                Some(TypeExpr::Named(t, _, _))
                    if matches!(t.as_str(), "Cmd" | "Sub" | "Request") =>
                {
                    Some(f.name.as_str())
                }
                _ => None,
            },
            _ => None,
        })
        .collect();
    let ctors = [
        "After",
        "Call",
        "ToJs",
        "Download",
        "Every",
        "PageKey",
        "WindowSize",
        "FromServer",
        "Go",
        "Address",
    ];
    let methods = ["subs", "js", "keep_on_reload", "url"];
    // The app may keep those that use them in packages of its own.
    !items.iter().chain(loaded).any(|i| match i {
        Item::Fn(f) => !f.name.starts_with("std/") && uses_any(&f.body, &fns, &ctors, &methods),
        _ => false,
    })
}

/// Says whether the page being built is of a lean app (see [`lean_app`]).
pub(crate) fn set_lean(lean: bool) {
    LEAN.store(lean, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the program asks a server for something (`browser.fetch`).
pub(crate) fn asks(items: &[Item], loaded: &[Item]) -> bool {
    let fns = ["std/browser.fetch"];
    items.iter().chain(loaded).any(|i| match i {
        Item::Fn(f) => !f.name.starts_with("std/") && uses_any(&f.body, &fns, &[], &[]),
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
                    .contains(&m.as_str()) =>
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
                            plan.params |= self.reads(&args[0], &[]) | self.reads(&args[1], &[]);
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
                            plan.params |= self.reads(&args[0], &[]) | self.reads(&args[1], &[]);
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
                            plan.params |= args.iter().fold(0, |a, x| a | self.reads(x, &[]));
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
                            plan.params |= self.reads(&cargs[0], &[]);
                            plan.windows |= self.reads(&args[0], &[]) | self.reads(&args[1], &[]);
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
                        plan.windows |= self.reads(&args[0], &[]) | self.reads(&args[1], &[]);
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
                            plan.params |= self.reads(&cargs[0], &[]) | self.reads(&args[0], &[]);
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
        if self.parts {
            // A filter read whole is kept as a list for it, as for a `$for`.
            for n in whole_uses(markup, &plan.filters) {
                if !looped.contains(&n) {
                    looped.push(n);
                }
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
        plan.params |= self.reads(pred, &[]);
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
                    return match m.as_str() {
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

    fn rewrite_counts(&mut self, plan: &mut IncPlan) -> Result<(), String> {
        let own: Vec<usize> = self.lets.iter().map(|(_, h, _)| *h).collect();
        for (i, h) in self.holes.iter_mut().enumerate() {
            let other = plan
                .kinds
                .iter()
                .any(|(_, k)| matches!(k, LetKind::Other { hole } if *hole == i));
            if own.contains(&i) && !other {
                continue;
            }
            if let Some((_, n)) = self.pos_holes.iter().find(|(k, _)| *k == i) {
                *h = Expr {
                    kind: ExprKind::Var(format!("ayu_pl_{n}")),
                    span: h.span,
                };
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
        Ok(())
    }

    /// In a page of parts, the fields that a let worked out again reads: while
    /// none of them changes, it is what it was.
    fn kept_while(&self, name: &str, k: &LetKind) -> Option<u64> {
        if !self.parts || !matches!(k, LetKind::Other { .. }) {
            return None;
        }
        self.lets
            .iter()
            .find(|(n, _, _)| n == name)
            .map(|(_, _, r)| *r)
    }

    /// `ayu_env_make`, the environment of a state, and `ayu_env_step`, the next from
    /// the last and what changed.
    ///
    /// When counting costs ([`count_costs`]), the step also gives what it
    /// did, three numbers for each operation it went through: the
    /// operation's place in the names returned with it (`updates.json`'s
    /// `ops`), how (0: its list's changes followed, 1: worked out whole, 2:
    /// worked out again from what is followed), and over how many elements;
    /// or, when it worked everything out again, -1, why (1: a field the lets
    /// read changed, 2: a list was made anew, 3: a sorted list could not
    /// follow, 4: a filter's places could not), and the lists' lengths.
    fn inc_fns(&self, plan: &IncPlan, env_ty: &str) -> (String, Vec<String>) {
        let (st, sty) = (&self.state, &self.state_type);
        let count = counting() && !self.parts;
        let lens: Vec<String> = plan
            .sources
            .iter()
            .map(|f| format!("{st}.{}.len()", self.fields[*f].0))
            .collect();
        let lens = if lens.is_empty() {
            "0".to_string()
        } else {
            lens.join(" + ")
        };
        // Working everything out again, and why.
        let again = |why: u8| {
            if count {
                format!("return (ayu_env_make({st}), [-1, {why}, {lens}])")
            } else {
                format!("return ayu_env_make({st})")
            }
        };
        let mut ops: Vec<String> = plan
            .sources
            .iter()
            .map(|f| self.fields[*f].0.clone())
            .collect();
        // What an operation did, as the step notes it.
        let noted = |ops: &mut Vec<String>, name: &str, how: u8, n: String| {
            let id = match name.strip_prefix("ayu_w_") {
                Some(l) => format!("{l}.whole"),
                None => shown_names(name, "."),
            };
            ops.push(id);
            if count {
                format!(
                    "ayu_k = ayu_k.push({}).push({how}).push({n})\n ",
                    ops.len() - 1
                )
            } else {
                String::new()
            }
        };
        let size = |d: String| format!("{d}.came.len() + {d}.gone.len()");
        let (_, pat) = self.env(&[]);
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
                            again = again(4)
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
                        again(3)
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
                        again(3),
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
                        again(3)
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
            let note = match k {
                LetKind::Filter { src, .. }
                | LetKind::Map { src, .. }
                | LetKind::Any { src, .. }
                | LetKind::SumBy { src, .. }
                | LetKind::TopK { src, .. }
                | LetKind::Window { src, .. }
                | LetKind::Sum { src, .. }
                | LetKind::Extreme { src, .. } => noted(&mut ops, name, 0, size(src.delta())),
                // A followed list made whole, for what reads it so.
                LetKind::Other { .. } if name.starts_with("ayu_w_") => {
                    noted(&mut ops, name, 1, format!("{name}.len()"))
                }
                LetKind::Places { .. } => noted(&mut ops, name, 0, format!("{name}.len()")),
                LetKind::Other { .. } => noted(&mut ops, name, 2, "0".into()),
            };
            step.push_str(&note);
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
        let mut seen = String::new();
        if self.parts {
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
            seen = format!("let ayu_changed = {}\n ", bits.join(" + "));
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
        }
        for (k, f) in plan.sources.iter().enumerate() {
            let name = field(*f);
            diffs.push_str(&format!(
                "let ayu_d_{name} = if ayu_changed.bit_and({bit}) == 0 {{ browser.d_same({st}.{name}) }} else {{ browser.d_hinted({given}, {st}.{name}, ayu_hints, {k}) }}\n if ayu_d_{name}.whole {{\n {}\n }}\n ",
                again(2),
                given = if self.parts {
                    format!("ayu_g_{name}")
                } else {
                    format!("ayu_given.{name}")
                },
                bit = 1u64 << f
            ));
            // (The lists come first among the operations.)
            if count {
                diffs.push_str(&format!(
                    "ayu_k = ayu_k.push({k}).push(0).push({})\n ",
                    size(format!("ayu_d_{name}"))
                ));
            }
        }
        // The state as the environment keeps it: without the lists the page
        // reads only through the lets.
        let strip = if self.strip.is_empty() {
            String::new()
        } else {
            let fs: Vec<String> = self
                .fields
                .iter()
                .enumerate()
                .map(|(i, (n, _))| {
                    if self.strip.contains(&i) {
                        format!("{n}: []")
                    } else {
                        format!("{n}: {st}.{n}")
                    }
                })
                .collect();
            format!("let {st} = {sty} {{ {} }}\n ", fs.join(", "))
        };
        let (out_ty, start, end) = if count {
            (
                format!("({env_ty}, Array[Int])"),
                "var ayu_k: Array[Int] = []\n ",
                format!("({pat}, ayu_k)"),
            )
        } else {
            (env_ty.to_string(), "", pat.clone())
        };
        let takes = if self.parts {
            ""
        } else {
            "ayu_changed: Int, ayu_hints: Array[Array[Int]], "
        };
        let fns = format!(
            "fn ayu_env_make({st}: {sty}) -> {env_ty} {{\n {make}{strip}{pat}\n}}\n\
             fn ayu_env_step(ayu_old: {env_ty}, {st}: {sty}, {takes}ayu_given: {sty}) -> {out_ty} {{\n let {old} = ayu_old\n {seen}{start}if ayu_changed.bit_and({params}) != 0 {{\n {}\n }}\n {diffs}{step}{strip}{end}\n}}\n",
            again(1),
            params = plan.params
        );
        (fns, ops)
    }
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
}

/// For a function of one struct that works out lets and gives a page: code
/// that keeps the lets and works out the next from the last, by comparing
/// the two structs. None where the lets' types are not seen.
pub(crate) fn keep_lets(
    items: &[Item],
    loaded: &[Item],
    f: &FnDecl,
    prefix: &str,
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
            return None;
        };
        // (A name given twice would be two of one name in what is kept.)
        if *name == state.name || lets.iter().any(|(n, ..)| n == name) {
            return None;
        }
        match loop_as_ops(items, name, value) {
            Ok(Some((more, value))) => {
                lets.extend(more.into_iter().map(|(n, t, v)| (n, Some(t), v)));
                lets.push((name.clone(), ty.clone(), value));
            }
            _ => lets.push((name.clone(), ty.clone(), value.clone())),
        }
    }
    let mut tail = b.tail.as_deref()?.clone();
    fold_sorted(&mut lets, &mut tail);
    let taken = |name: &str| lets.iter().any(|(_, _, v)| rebinds(v, name)) || rebinds(&tail, name);
    if lets.is_empty() || taken(&state.name) || lets.iter().any(|(n, ..)| taken(n)) {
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
    let mut g = Gen::of(
        items,
        loaded,
        STATE.to_string(),
        state_type.clone(),
        state_type.clone(),
        fields,
    );
    g.parts = true;
    g.read_lets(&lets);
    let types = g.let_types.clone()?;
    if types.len() != lets.len() {
        return None;
    }
    let plan = match g.plan_inc(&tail) {
        Some(mut p) => {
            g.rewrite_counts(&mut p).ok()?;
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
    let (ty, _) = g.env(&[]);
    let ty = ty?;
    let (fns, _) = g.inc_fns(&plan, &ty);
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
    Some(KeptLets {
        fns,
        pat: balanced(&parts),
        names,
        tail,
    })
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

/// Whether `v` is `state.f.set(i, x)`, or a chain of such sets.
fn set_chain_on(v: &Expr, is_list: &dyn Fn(&Expr, &str) -> bool, f: &str) -> bool {
    let mut cur = v;
    while let ExprKind::Method(recv, m, args) = &plain(cur).kind
        && m == "set"
        && args.len() == 2
    {
        cur = recv;
    }
    !std::ptr::eq(cur, v) && is_list(cur, f)
}

/// Whether the arm value `t` gives the field `f` of its new state as `x`.
fn reads_var_as_field(t: &Expr, x: &str, f: &str) -> bool {
    match &plain(t).kind {
        ExprKind::Ctor(_, xs) => xs.iter().any(|e| reads_var_as_field(e, x, f)),
        ExprKind::StructLit(_, fs) => fs
            .iter()
            .any(|(n, v, _)| n == f && matches!(&plain(v).kind, ExprKind::Var(y) if y == x)),
        _ => false,
    }
}

/// Whether `e` reads `state.field`.
fn mentions_field(e: &Expr, state: &str, field: &str) -> bool {
    match &e.kind {
        ExprKind::Field(of, f)
            if f == field && matches!(&plain(of).kind, ExprKind::Var(x) if x == state) =>
        {
            true
        }
        ExprKind::Var(x) if x == state => true,
        _ => children(e)
            .into_iter()
            .any(|c| mentions_field(c, state, field)),
    }
}

/// Whether `e` reads the field `field` of `state`, or the state whole.
fn reads_field(e: &Expr, state: &str, field: &str) -> bool {
    match &e.kind {
        ExprKind::Field(of, f) if matches!(&plain(of).kind, ExprKind::Var(x) if x == state) => {
            f == field
        }
        ExprKind::Var(x) => x == state,
        _ => children(e)
            .into_iter()
            .any(|c| reads_field(c, state, field)),
    }
}

/// A message's pattern, for a report: `Edit`, `Query(_)`.
fn arm_label(p: &Pattern) -> String {
    match &p.kind {
        PatternKind::Ctor(n, ps) => {
            let n = n.rsplit('.').next().unwrap_or(n);
            if ps.is_empty() {
                n.to_string()
            } else {
                format!("{n}(..)")
            }
        }
        _ => "_".to_string(),
    }
}

/// What the arm value `e` may do to each of `lists`: "kept", "set(i)",
/// "push" or "other" (see [`hinted`]).
fn hint_kinds(
    e: &Expr,
    state: &str,
    lists: &[String],
    bare: bool,
) -> Vec<std::collections::BTreeSet<&'static str>> {
    let all = |k: &'static str| lists.iter().map(|_| [k].into_iter().collect()).collect();
    let union = |a: Vec<std::collections::BTreeSet<&'static str>>,
                 b: Vec<std::collections::BTreeSet<&'static str>>| {
        a.into_iter()
            .zip(b)
            .map(|(x, y)| x.union(&y).copied().collect())
            .collect()
    };
    match &plain(e).kind {
        ExprKind::Block(b) => match &b.tail {
            Some(t) => {
                let mine = tracked_vars(b, state, lists);
                let mut k = hint_kinds(t, state, lists, bare);
                // A variable that only sets, given as the list.
                for (x, f) in &mine {
                    if let Some(i) = lists.iter().position(|l| l == f)
                        && reads_var_as_field(t, x, f)
                    {
                        k[i] = ["set(i) in a loop"].into_iter().collect();
                    }
                }
                k
            }
            None => all("other"),
        },
        ExprKind::If(_, then, otherwise) => match (&then.tail, otherwise) {
            (Some(t), Some(o)) => union(
                hint_kinds(t, state, lists, bare),
                hint_kinds(o, state, lists, bare),
            ),
            _ => all("other"),
        },
        ExprKind::Match(_, arms) => arms
            .iter()
            .map(|a| hint_kinds(&a.body, state, lists, bare))
            .reduce(union)
            .unwrap_or_else(|| all("other")),
        ExprKind::StructLit(..) | ExprKind::Var(_) if bare => {
            let tuple = Expr {
                kind: ExprKind::Ctor(
                    "Tuple2".into(),
                    vec![
                        e.clone(),
                        Expr {
                            kind: ExprKind::List(vec![]),
                            span: e.span,
                        },
                    ],
                ),
                span: e.span,
            };
            hint_kinds(&tuple, state, lists, false)
        }
        ExprKind::Ctor(t, xs) if t == "Tuple2" && xs.len() == 2 && !bare => {
            let is_list = |v: &Expr, f: &str| {
                matches!(&plain(v).kind, ExprKind::Field(of, g)
                    if g == f && matches!(&plain(of).kind, ExprKind::Var(x) if x == state))
            };
            match &plain(&xs[0]).kind {
                ExprKind::Var(v) if v == state => all("kept"),
                ExprKind::StructLit(_, fs) => lists
                    .iter()
                    .map(|f| {
                        let k = match fs.iter().find(|(n, _, _)| n == f).map(|(_, v, _)| v) {
                            Some(v) if is_list(v, f) => "kept",
                            Some(v) => match &plain(v).kind {
                                ExprKind::Method(_, m, args)
                                    if m == "set"
                                        && args.len() == 2
                                        && set_chain_on(v, &is_list, f) =>
                                {
                                    "set(i)"
                                }
                                ExprKind::Method(recv, m, args)
                                    if m == "push" && args.len() == 1 && is_list(recv, f) =>
                                {
                                    "push"
                                }
                                _ if !mentions_field(v, state, f) => "new",
                                _ => "other",
                            },
                            None => "other",
                        };
                        [k].into_iter().collect()
                    })
                    .collect(),
                _ => all("other"),
            }
        }
        _ => all("other"),
    }
}

/// The variables of an arm's block that start as a followed list
/// (`var rows = state.rows`) and are only ever assigned an element set
/// (`rows = rows.set(i, x)`), with their list: the indices set are noted
/// as the arm runs.
fn tracked_vars(b: &crate::ast::Block, state: &str, lists: &[String]) -> Vec<(String, String)> {
    fn only_sets(e: &Expr, x: &str) -> bool {
        if let ExprKind::Assign(name, v) = &e.kind
            && name == x
        {
            let ok = matches!(&plain(v).kind, ExprKind::Method(recv, m, args)
                if m == "set" && args.len() == 2 && matches!(&plain(recv).kind, ExprKind::Var(y) if y == x));
            if !ok {
                return false;
            }
        }
        children(e).into_iter().all(|c| only_sets(c, x))
    }
    let mut out = Vec::new();
    for st in &b.stmts {
        let Stmt::Let {
            name,
            mutable: true,
            value,
            ..
        } = st
        else {
            continue;
        };
        let ExprKind::Field(of, f) = &plain(value).kind else {
            continue;
        };
        if !lists.contains(f) || !matches!(&plain(of).kind, ExprKind::Var(v) if v == state) {
            continue;
        }
        let all = b.stmts.iter().all(|s| match s {
            Stmt::Let { value, .. } => only_sets(value, name),
            Stmt::Expr(e) => only_sets(e, name),
        }) && b.tail.as_ref().is_none_or(|t| only_sets(t, name));
        if all {
            out.push((name.clone(), f.clone()));
        }
    }
    out
}

/// `e` with each `x = x.set(i, v)` also noting `i` in `ayu_t_x`.
fn note_sets(e: &mut Expr, x: &str, n: &mut usize) {
    if let ExprKind::Assign(name, v) = &e.kind
        && name == x
        && let ExprKind::Method(_, _, args) = &plain(v).kind
    {
        let span = e.span;
        let at = |kind| Expr { kind, span };
        let i = format!("ayu_h{n}");
        *n += 1;
        let t = format!("ayu_t_{x}");
        let tg = format!("ayu_tg_{x}");
        let mut set = plain(v).clone();
        if let ExprKind::Method(_, _, a) = &mut set.kind {
            a[0] = at(ExprKind::Var(i.clone()));
        }
        let index = args[0].clone();
        *e = at(ExprKind::Block(crate::ast::Block {
            stmts: vec![
                Stmt::Let {
                    name: i.clone(),
                    mutable: false,
                    ty: None,
                    value: index,
                    span,
                },
                Stmt::Expr(at(ExprKind::Assign(
                    t.clone(),
                    Box::new(at(ExprKind::Method(
                        Box::new(at(ExprKind::Var(t))),
                        "push".into(),
                        vec![at(ExprKind::Var(i.clone()))],
                    ))),
                ))),
                // What the place held, before it is set.
                Stmt::Expr(at(ExprKind::Assign(
                    tg.clone(),
                    Box::new(at(ExprKind::Call(
                        "std/browser.h_gone_at".into(),
                        vec![
                            at(ExprKind::Var(tg)),
                            at(ExprKind::Var(x.to_string())),
                            at(ExprKind::Var(i)),
                        ],
                    ))),
                ))),
            ],
            tail: Some(Box::new(at(ExprKind::Assign(x.to_string(), Box::new(set))))),
            span,
        }));
        return;
    }
    for c in children_mut(e) {
        note_sets(c, x, n);
    }
}

/// An arm of `update`'s value, `(state, commands)`, with beside it what it
/// did to each list `lists` follows (ILC's derivative, for the shapes it
/// knows): for each list, `[0]` kept it, `[1, i, j, ...]` set the elements
/// `i`, `j` ... (`state.list.set(i, x).set(j, y)`, or a variable started
/// as the list and only assigned sets, in a loop or not), `[2]` pushed one,
/// `[3]` anything else, `[4]` made it anew.
///
/// Beside it too, what it gave of the old lists, as a state (`d_hinted`):
/// for a list it set, what each element set held before; for one it did
/// anything else to, the old list; for the others nothing. The fields not
/// followed are the new state's. So no old list is kept where `update`
/// changes one in place. (`fields` are the state's, when it is a struct.)
fn hinted(
    e: &Expr,
    state: &str,
    lists: &[String],
    fields: &[String],
    bare: bool,
    n: &mut usize,
) -> Expr {
    hinted_in(e, state, lists, fields, bare, &[], n)
}

fn hinted_in(
    e: &Expr,
    state: &str,
    lists: &[String],
    fields: &[String],
    bare: bool,
    tracked: &[(String, String)],
    n: &mut usize,
) -> Expr {
    let span = e.span;
    let at = |kind| Expr { kind, span };
    let int = |i: i64| Expr {
        kind: ExprKind::Int(i),
        span,
    };
    let code = |c: i64| at(ExprKind::List(vec![int(c)]));
    let var = |x: &str| at(ExprKind::Var(x.to_string()));
    let let_ = |name: &str, value: Expr| Stmt::Let {
        name: name.to_string(),
        mutable: false,
        ty: None,
        value,
        span,
    };
    let unknown = |e: Expr| {
        let codes = lists.iter().map(|_| code(3)).collect();
        // (A state alone, with no commands.)
        let e = if bare {
            at(ExprKind::Ctor(
                "Tuple2".into(),
                vec![e, at(ExprKind::List(vec![]))],
            ))
        } else {
            e
        };
        // The old state, given whole.
        at(ExprKind::Block(crate::ast::Block {
            stmts: vec![let_("ayu_gv", var(state))],
            tail: Some(Box::new(at(ExprKind::Ctor(
                "Tuple2".into(),
                vec![
                    e,
                    at(ExprKind::Ctor(
                        "Tuple2".into(),
                        vec![at(ExprKind::List(codes)), var("ayu_gv")],
                    )),
                ],
            )))),
            span,
        }))
    };
    match &plain(e).kind {
        ExprKind::Block(b) => {
            let Some(t) = &b.tail else {
                return unknown(e.clone());
            };
            let mine = tracked_vars(b, state, lists);
            let mut stmts = Vec::new();
            for st in &b.stmts {
                let mut st = st.clone();
                for (x, _) in &mine {
                    match &mut st {
                        Stmt::Let { value, .. } => note_sets(value, x, n),
                        Stmt::Expr(e) => note_sets(e, x, n),
                    }
                }
                let starts =
                    matches!(&st, Stmt::Let { name, .. } if mine.iter().any(|(x, _)| x == name));
                let name = match &st {
                    Stmt::Let { name, .. } => name.clone(),
                    _ => String::new(),
                };
                stmts.push(st);
                if starts {
                    stmts.push(Stmt::Let {
                        name: format!("ayu_t_{name}"),
                        mutable: true,
                        ty: None,
                        value: at(ExprKind::Call("std/browser.h_none".into(), vec![])),
                        span,
                    });
                    stmts.push(Stmt::Let {
                        name: format!("ayu_tg_{name}"),
                        mutable: true,
                        ty: None,
                        value: at(ExprKind::Call(
                            "std/browser.h_gone".into(),
                            vec![var(&name)],
                        )),
                        span,
                    });
                }
            }
            let mut all: Vec<(String, String)> = tracked.to_vec();
            all.extend(mine.iter().cloned());
            let mut tail = t.as_ref().clone();
            for (x, _) in &mine {
                note_sets(&mut tail, x, n);
            }
            at(ExprKind::Block(crate::ast::Block {
                stmts,
                tail: Some(Box::new(hinted_in(
                    &tail, state, lists, fields, bare, &all, n,
                ))),
                span: b.span,
            }))
        }
        ExprKind::If(c, then, otherwise) => {
            let (Some(t), Some(o)) = (&then.tail, otherwise) else {
                return unknown(e.clone());
            };
            let then = crate::ast::Block {
                stmts: then.stmts.clone(),
                tail: Some(Box::new(hinted_in(
                    t, state, lists, fields, bare, tracked, n,
                ))),
                span: then.span,
            };
            at(ExprKind::If(
                c.clone(),
                then,
                Some(Box::new(hinted_in(
                    o, state, lists, fields, bare, tracked, n,
                ))),
            ))
        }
        ExprKind::Match(on, arms) => at(ExprKind::Match(
            on.clone(),
            arms.iter()
                .map(|a| crate::ast::Arm {
                    pat: a.pat.clone(),
                    guard: a.guard.clone(),
                    body: hinted_in(&a.body, state, lists, fields, bare, tracked, n),
                    span: a.span,
                })
                .collect(),
        )),
        // An `update` that returns the state alone: as with no commands.
        ExprKind::StructLit(..) | ExprKind::Var(_) if bare => {
            let tuple = at(ExprKind::Ctor(
                "Tuple2".into(),
                vec![e.clone(), at(ExprKind::List(vec![]))],
            ));
            hinted_in(&tuple, state, lists, fields, false, tracked, n)
        }
        ExprKind::Ctor(t, xs) if t == "Tuple2" && xs.len() == 2 && !bare => {
            let mut new_state = plain(&xs[0]).clone();
            let mut stmts = Vec::new();
            let mut codes = Vec::new();
            // What it gave of each old list, and the old lists given whole,
            // taken before the new state is made.
            let mut given: Vec<(String, Expr)> = Vec::new();
            let mut olds = Vec::new();
            let none = || at(ExprKind::List(vec![]));
            let old_list = |f: &str, olds: &mut Vec<Stmt>| {
                let name = format!("ayu_go_{f}");
                olds.push(let_(
                    &name,
                    at(ExprKind::Field(Box::new(var(state)), f.to_string())),
                ));
                var(&name)
            };
            let is_list = |v: &Expr, f: &str| {
                matches!(&plain(v).kind, ExprKind::Field(of, g)
                    if g == f && matches!(&plain(of).kind, ExprKind::Var(x) if x == state))
            };
            match &mut new_state.kind {
                ExprKind::Var(v) if v == state => {
                    codes = lists.iter().map(|_| code(0)).collect();
                }
                ExprKind::StructLit(_, fs) => {
                    for f in lists {
                        let Some((_, v, _)) = fs.iter_mut().find(|(name, _, _)| name == f) else {
                            codes.push(code(3));
                            given.push((f.clone(), old_list(f, &mut olds)));
                            continue;
                        };
                        if is_list(v, f) {
                            codes.push(code(0));
                            given.push((f.clone(), none()));
                            continue;
                        }
                        if let ExprKind::Var(x) = &plain(v).kind
                            && let Some((x, _)) = tracked.iter().find(|(y, l)| y == x && l == f)
                        {
                            codes.push(at(ExprKind::Call(
                                "std/browser.h_sets".into(),
                                vec![at(ExprKind::Var(format!("ayu_t_{x}")))],
                            )));
                            given.push((f.clone(), var(&format!("ayu_tg_{x}"))));
                            continue;
                        }
                        let fresh = !mentions_field(v, state, f);
                        // A chain of sets on the list: each index, in order.
                        let mut depth = 0;
                        let mut cur = &*v;
                        while let ExprKind::Method(recv, m, args) = &plain(cur).kind
                            && m == "set"
                            && args.len() == 2
                        {
                            depth += 1;
                            cur = recv;
                        }
                        if depth > 0 && is_list(cur, f) {
                            let mut indices = Vec::new();
                            let mut cur = &mut *v;
                            let mut found = Vec::new();
                            while let ExprKind::Method(recv, m, args) = &mut cur.kind
                                && m == "set"
                            {
                                let name = format!("ayu_h{n}");
                                *n += 1;
                                found.push((name.clone(), args[0].clone()));
                                args[0] = at(ExprKind::Var(name.clone()));
                                indices.push(name);
                                cur = recv;
                            }
                            // Innermost first, as they run; then what each
                            // place held, before any is set.
                            let list = || at(ExprKind::Field(Box::new(var(state)), f.clone()));
                            let mut gone =
                                at(ExprKind::Call("std/browser.h_gone".into(), vec![list()]));
                            for (name, value) in found.into_iter().rev() {
                                gone = at(ExprKind::Call(
                                    "std/browser.h_gone_at".into(),
                                    vec![gone, list(), var(&name)],
                                ));
                                stmts.push(let_(&name, value));
                            }
                            let name = format!("ayu_gl_{f}");
                            stmts.push(let_(&name, gone));
                            given.push((f.clone(), var(&name)));
                            let mut list = vec![int(1)];
                            list.extend(indices.into_iter().rev().map(|i| at(ExprKind::Var(i))));
                            codes.push(at(ExprKind::List(list)));
                            continue;
                        }
                        match &v.kind {
                            ExprKind::Method(recv, m, args)
                                if m == "push" && args.len() == 1 && is_list(recv, f) =>
                            {
                                codes.push(code(2));
                                given.push((f.clone(), none()));
                            }
                            // Made with no reference to the list: all of it is new.
                            _ if fresh => {
                                codes.push(code(4));
                                given.push((f.clone(), none()));
                            }
                            _ => {
                                codes.push(code(3));
                                given.push((f.clone(), old_list(f, &mut olds)));
                            }
                        }
                    }
                }
                _ => return unknown(e.clone()),
            }
            // What it gave, as a state: the new one's other fields. (A state
            // kept unchanged gives itself; one not a struct, the old whole.)
            let gave = match &new_state.kind {
                ExprKind::StructLit(name, _) if !fields.is_empty() => at(ExprKind::StructLit(
                    name.clone(),
                    fields
                        .iter()
                        .map(|g| {
                            let v = match given.iter().find(|(f, _)| f == g) {
                                Some((_, v)) => v.clone(),
                                None => at(ExprKind::Field(Box::new(var("ayu_ns")), g.clone())),
                            };
                            (g.clone(), v, span)
                        })
                        .collect(),
                )),
                ExprKind::StructLit(..) => {
                    olds.push(let_("ayu_gv", var(state)));
                    var("ayu_gv")
                }
                _ => var("ayu_ns"),
            };
            olds.extend(stmts);
            olds.push(let_("ayu_ns", new_state));
            let value = at(ExprKind::Ctor(
                "Tuple2".into(),
                vec![
                    at(ExprKind::Ctor(
                        "Tuple2".into(),
                        vec![var("ayu_ns"), xs[1].clone()],
                    )),
                    at(ExprKind::Ctor(
                        "Tuple2".into(),
                        vec![at(ExprKind::List(codes)), gave],
                    )),
                ],
            ));
            at(ExprKind::Block(crate::ast::Block {
                stmts: olds,
                tail: Some(Box::new(value)),
                span,
            }))
        }
        _ => unknown(e.clone()),
    }
}

/// The items to add, and where `main` is; why not, where the app is not of a
/// shape this knows.
fn derive(
    items: &[Item],
    loaded: &[Item],
    lean_app: bool,
    allow_inc: bool,
) -> Result<(Vec<Item>, usize, Vec<String>, String), String> {
    let main_at = items
        .iter()
        .position(|i| matches!(i, Item::Fn(f) if f.name == "main" && f.owner.is_none()))
        .ok_or("no main")?;
    let Item::Fn(main) = &items[main_at] else {
        unreachable!("main is a function")
    };
    let (update_name, view_name, commands) =
        find_program(&main.body).ok_or("main makes no browser.program(init, update, view)")?;
    let view = find_fn(items, &view_name).ok_or("view is not a function")?;
    let update = find_fn(items, &update_name).ok_or("update is not a function")?;
    let [state] = view.params.as_slice() else {
        return Err("view takes more than the state".into());
    };
    let state_type = type_text(&state.ty).ok_or("a state type of an unknown shape")?;
    let Some(TypeExpr::Named(html, margs, _)) = &view.ret else {
        return Err("view returns no html.Html".into());
    };
    if html != "std/html.Html" || margs.len() != 1 {
        return Err("view returns no html.Html".into());
    }
    let msg_type = type_text(&margs[0]).ok_or("a message type of an unknown shape")?;
    let fields = items
        .iter()
        .find_map(|i| match i {
            Item::Struct(s) if s.name == state_type && s.generics.is_empty() => Some(
                s.fields
                    .iter()
                    .map(|f| (f.name.clone(), f.ty.clone()))
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        // Any other state is one field, read and changed as a whole.
        .unwrap_or_else(|| vec![(String::new(), state.ty.clone())]);
    if fields.len() > ITEMS {
        return Err("a state of too many fields".into());
    }
    // Why a let that calls a loop is not read through it.
    let mut loop_why: Vec<String> = Vec::new();
    let mut g = Gen::of(
        items,
        loaded,
        state.name.clone(),
        state_type.clone(),
        msg_type.clone(),
        fields,
    );
    // `view`: `let`s, then the markup.
    let view_tail: Option<Expr>;
    let markup = match &view.body.kind {
        ExprKind::Block(b) => {
            // A let that calls a loop of the program is read through it.
            let mut view_lets: Vec<(String, Option<TypeExpr>, Expr)> = Vec::new();
            for st in &b.stmts {
                let Stmt::Let {
                    name, value, ty, ..
                } = st
                else {
                    return Err("a statement in view that is not a let".into());
                };
                match loop_as_ops(items, name, value) {
                    Ok(Some((lets, value))) => {
                        for (n, t, v) in lets {
                            view_lets.push((n, Some(t), v));
                        }
                        view_lets.push((name.clone(), ty.clone(), value));
                    }
                    Ok(None) => view_lets.push((name.clone(), ty.clone(), value.clone())),
                    Err(why) => {
                        loop_why.push(why);
                        view_lets.push((name.clone(), ty.clone(), value.clone()));
                    }
                }
            }
            let mut tail = b.tail.as_deref().ok_or("view ends without markup")?.clone();
            fold_sorted(&mut view_lets, &mut tail);
            view_tail = Some(tail);
            g.read_lets(&view_lets);
            plain(view_tail.as_ref().expect("the tail"))
        }
        _ => {
            view_tail = None;
            &view.body
        }
    };
    let markup =
        as_markup(markup).ok_or("a page that is neither markup nor std/html's functions")?;
    let mut inc = if allow_inc { g.plan_inc(&markup) } else { None };
    if let Some(p) = &inc {
        g.env_slots = Some(p.slots.clone());
        g.hint_lists = p.sources.clone();
        g.positional = p.positional.iter().map(|(n, ..)| n.clone()).collect();
    }
    let root = g.element(&markup, &[])?;
    if let Some(p) = &mut inc {
        g.rewrite_counts(p)?;
        // (A state that is a struct, so that one without them can be made.)
        if g.fields.iter().all(|(n, _)| !n.is_empty()) {
            // (The page as the lets were put in it.)
            let page = Some(view_tail.as_ref().unwrap_or(&view.body));
            g.strip = p
                .sources
                .iter()
                .copied()
                // (Nor through a list the page reads whole, which it works out
                // where it reads it, from the state.)
                .filter(|f| {
                    p.page_whole.is_empty()
                        && page.is_some_and(|e| !reads_field(e, &g.state, &g.fields[*f].0))
                })
                .collect();
        }
    }
    // With the lets in the environment, the page is worked out from it: the
    // lets once for each state.
    let mut inc_fns = String::new();
    let mut ops = Vec::new();
    let (env_ty, make) = match &g.let_types {
        Some(_) if inc.is_some() => {
            let p = inc.as_ref().expect("a plan");
            let (ty, _) = g.env(&[]);
            let ty = ty.ok_or("an environment of no type")?;
            (inc_fns, ops) = g.inc_fns(p, &ty);
            (ty, Some(String::new()))
        }
        Some(_) if !g.lets.is_empty() => {
            let (ty, pat) = g.env(&[]);
            let ty = ty.ok_or("an environment of no type")?;
            let mut make = String::new();
            for (name, h, _) in &g.lets {
                make.push_str(&format!("let {name} = ayu_hole({h})\n "));
            }
            let make = format!(
                "fn({}: {}) -> {ty} {{\n {make}{pat}\n}}",
                g.state, g.state_type
            );
            (ty, Some(make))
        }
        _ => (g.state_type.clone(), None),
    };
    // `update`: a `match` on the message, each arm's value the new state.
    let [ustate, umsg] = update.params.as_slice() else {
        return Err("update takes other than the state and a message".into());
    };
    let ExprKind::Match(on, arms) = &plain(&update.body).kind else {
        return Err("update is not a match on the message".into());
    };
    if !matches!(&on.kind, ExprKind::Var(v) if *v == umsg.name) {
        return Err("update is not a match on the message".into());
    }
    let ug = Gen {
        state: ustate.name.clone(),
        state_type: String::new(),
        msg_type: String::new(),
        fields: g.fields.clone(),
        text_fields: Vec::new(),
        holes: Vec::new(),
        sites: 0,
        eq_types: Vec::new(),
        struct_fields: Vec::new(),
        fn_types: Vec::new(),
        lets: Vec::new(),
        let_written: Vec::new(),
        let_items: Vec::new(),
        let_types: None,
        env_slots: None,
        inc_why: None,
        hint_lists: Vec::new(),
        strip: Vec::new(),
        positional: Vec::new(),
        pos_holes: Vec::new(),
        html_fns: Vec::new(),
        event_fns: HashSet::new(),
        body_next: false,
        last_el: None,
        nested: false,
        parts: false,
    };
    let masks: Vec<u64> = arms
        .iter()
        .map(|a| {
            if commands {
                ug.changes(&a.body)
            } else {
                ug.state_changes(&a.body)
            }
        })
        .collect();
    // A guard may read the state, which `ayu_changes` has not: an arm with
    // one is taken without it, and changes what it or any arm after it does.
    let mut masks = masks;
    for i in (0..arms.len()).rev() {
        if arms[i].guard.is_some() {
            masks[i] = masks[i..].iter().fold(0, |a, m| a | m);
        }
    }
    // What a build says of it (stage two of the delta IR): which lets
    // follow which list, and for each message what is worked out again.
    let mut report: Vec<String> = loop_why
        .iter()
        .map(|w| format!("{w}, so it is not read as operators"))
        .collect();
    let mut facts = Facts::default();
    let names = |bits: u64| -> String {
        g.fields
            .iter()
            .enumerate()
            .filter(|(i, _)| bits & (1 << i) != 0)
            .map(|(_, (n, _))| format!("`{n}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    match &inc {
        Some(p) => {
            let lists: Vec<String> = p.sources.iter().map(|f| g.fields[*f].0.clone()).collect();
            let follow: Vec<String> = p
                .kinds
                .iter()
                .filter_map(|(n, k)| match k {
                    LetKind::Filter { .. } if p.pos_runs.contains(n) => Some(format!(
                        "`{n}` (filter, kept with its places in runs of 64, which only windows read)"
                    )),
                    LetKind::Filter { .. } if p.positional.iter().any(|(k, ..)| k == n) => {
                        Some(format!(
                            "`{n}` (filter, kept with its places, which a `$for` or a window reads)"
                        ))
                    }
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
                        facts.lets.push(match why {
                            Some(why) => format!(
                                "{{\"name\": {}, \"worked_out\": \"whole\", \"cost\": \"O(n)\", \"why\": {}}}",
                                json_str(n),
                                json_str(&strip_ticks(&why))
                            ),
                            None => format!(
                                "{{\"name\": {}, \"worked_out\": \"again\", \"why\": \"made of what is not a followed list\"}}",
                                json_str(n)
                            ),
                        });
                        continue;
                    }
                };
                facts.lets.push(format!(
                    "{{\"name\": {}, \"worked_out\": \"by its changes\", \"as\": {}}}",
                    json_str(n),
                    json_str(shape)
                ));
            }
            facts.page_whole = p.page_whole.clone();
            facts.ops = ops.clone();
            facts.derived = true;
            report.push(format!(
                "view's lets {} follow {} by its changes",
                follow.join(", "),
                lists
                    .iter()
                    .map(|l| format!("`{l}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
            for (n, why) in &p.whole {
                report.push(format!(
                    "`{n}` is worked out whole, O(n), for every message: {why}; `filter`, `map`, `sum_by`, `sort_by(c).take(k)`, `sort_by(c).window(from, n)`, `any`, `all` and `len()` of it follow its changes"
                ));
            }
            for n in &p.page_whole {
                report.push(format!(
                    "the page reads `{n}` as a whole list: it is worked out whole, O(n), where it is read, for every message that changes what it reads"
                ));
            }
            for f in p.sources.iter().filter(|f| !g.strip.contains(f)) {
                let n = &g.fields[*f].0;
                facts.copied.push(n.clone());
                report.push(format!(
                    "the page reads `{n}` itself, so it keeps a reference to it: `update` copies it, O(n), to change it; where the page reads it only through the lets, `update` changes it in place"
                ));
            }
            for (a, m) in arms.iter().zip(&masks) {
                let label = arm_label(&a.pat);
                let line = if m & p.params != 0 {
                    facts.messages.push(format!(
                        "{{\"message\": {}, \"lets\": \"whole\", \"why\": {}}}",
                        json_str(&label),
                        json_str(&format!(
                            "changes {}, which the lets read",
                            strip_ticks(&names(m & p.params))
                        ))
                    ));
                    format!(
                        "{label}: changes {}, which the lets read: they are worked out again whole",
                        names(m & p.params)
                    )
                } else {
                    let kinds = hint_kinds(&a.body, &ustate.name, &lists, !commands);
                    let mut lists_json = Vec::new();
                    let mut parts: Vec<String> = lists
                        .iter()
                        .zip(&p.sources)
                        .zip(kinds)
                        .filter(|((_, f), _)| m & (1 << **f) != 0)
                        .map(|((l, _), k)| {
                            let (how, cost) = if k.contains("other") {
                                ("compared".to_string(), "O(n)")
                            } else if k.contains("new") {
                                ("made anew".to_string(), "O(n)")
                            } else {
                                let ks: Vec<&str> = k.iter().copied().filter(|k| *k != "kept").collect();
                                (ks.join(" or "), "O(change)")
                            };
                            lists_json.push(format!(
                                "{{\"list\": {}, \"by\": {}, \"cost\": \"{cost}\"}}",
                                json_str(l),
                                json_str(&how)
                            ));
                            if k.contains("other") {
                                format!("`{l}` is compared with what it was (worked out again whole past a quarter of it)")
                            } else if k.contains("new") {
                                format!("`{l}` is made anew: the lets are worked out again whole")
                            } else {
                                let ks: Vec<&str> = k.iter().copied().filter(|k| *k != "kept").collect();
                                format!("`{l}` followed by {} (O(change))", ks.join(" or "))
                            }
                        })
                        .collect();
                    if m & p.windows != 0 {
                        parts.push(format!(
                            "changes {}, which a window reads: it is taken again from the list kept, not worked out (O(rows shown + runs))",
                            names(m & p.windows)
                        ));
                    }
                    // The lets worked out whole are, for this message too.
                    let whole: Vec<String> = p.whole.iter().map(|(n, _)| n.clone()).collect();
                    facts.messages.push(format!(
                        "{{\"message\": {}, \"lets\": \"follow\", \"lists\": [{}], \"worked_out_whole\": [{}]}}",
                        json_str(&label),
                        lists_json.join(", "),
                        whole.iter().map(|n| json_str(n)).collect::<Vec<_>>().join(", ")
                    ));
                    let also = if whole.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "; {} worked out whole (O(n))",
                            whole
                                .iter()
                                .map(|n| format!("`{n}`"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    };
                    if parts.is_empty() && whole.is_empty() {
                        format!("{label}: the lets stay as they are")
                    } else if parts.is_empty() {
                        format!("{label}: the lets that follow stay as they are{also}")
                    } else {
                        format!("{label}: {}{also}", parts.join("; "))
                    }
                };
                report.push(line);
            }
        }
        None if g.let_types.is_some() && !g.lets.is_empty() => {
            facts.why = Some(
                g.inc_why
                    .clone()
                    .unwrap_or("none is a filter of a list of the state".into()),
            );
            report.push(match &g.inc_why {
                Some(why) => format!("view's lets are worked out whole once for every message: {why}"),
                None => "view's lets are worked out whole once for every message (none is a filter of a list of the state)".into(),
            });
        }
        None if !g.lets.is_empty() => {
            facts.why = Some("a let of view has no type written or known".into());
            report.push("view's lets are worked out again in each part that reads them (give each a type to work them out once)".into());
        }
        None => {}
    }
    // With lists followed, `update` again, saying what each arm did to them.
    if !g.hint_lists.is_empty() {
        let lists: Vec<String> = g
            .hint_lists
            .iter()
            .map(|f| g.fields[*f].0.clone())
            .collect();
        let mut n = 0;
        let fields: Vec<String> = if g.fields.iter().all(|(f, _)| !f.is_empty()) {
            g.fields.iter().map(|(f, _)| f.clone()).collect()
        } else {
            Vec::new()
        };
        let body = hinted(
            &update.body,
            &ustate.name,
            &lists,
            &fields,
            !commands,
            &mut n,
        );
        g.holes.push(body);
        inc_fns.push_str(&format!(
            "fn ayu_update_h({}: {state_type}, {}: {msg_type}) -> (({state_type}, Array[browser.Cmd[{msg_type}]]), (Array[Array[Int]], {state_type})) = ayu_hole({})\n",
            ustate.name,
            umsg.name,
            g.holes.len() - 1
        ));
    }
    let derive = match &make {
        // A page that counts costs hands them on with the message's
        // operations.
        Some(_) if inc.is_some() && counting() => format!(
            "ayu_app.derived_inc(ayu_env_make, fn(ayu_o: {env_ty}, ayu_s: {state_type}, ayu_c: Int, ayu_h: Array[Array[Int]], ayu_g: {state_type}) -> {env_ty} with Dom {{\n let (ayu_e, ayu_k) = ayu_env_step(ayu_o, ayu_s, ayu_c, ayu_h, ayu_g)\n browser.g_costs(ayu_k)\n ayu_e\n }}, Some(ayu_update_h), ayu_derived_view(), ayu_changes)"
        ),
        Some(_) if inc.is_some() => {
            "ayu_app.derived_inc(ayu_env_make, ayu_env_step, Some(ayu_update_h), ayu_derived_view(), ayu_changes)".to_string()
        }
        Some(m) => format!("ayu_app.derived_env({m}, ayu_derived_view(), ayu_changes)"),
        None => "ayu_app.derived(ayu_derived_view(), ayu_changes)".to_string(),
    };
    let derive = if !g.hint_lists.is_empty() && inc.is_none() {
        format!("{derive}.hinted_by(ayu_update_h)")
    } else {
        derive
    };
    // The app started without `view`; with `update` again (saying what it
    // did to the lists), without `update` either.
    let up = if !g.hint_lists.is_empty() {
        format!(
            "fn(ayu_s: {state_type}, ayu_m: {msg_type}) -> ({state_type}, Array[browser.Cmd[{msg_type}]]) {{ ayu_update_h(ayu_s, ayu_m).0 }}"
        )
    } else if commands {
        update_name.clone()
    } else {
        format!(
            "fn(ayu_s: {state_type}, ayu_m: {msg_type}) -> ({state_type}, Array[browser.Cmd[{msg_type}]]) {{ ({update_name}(ayu_s, ayu_m), []) }}"
        )
    };
    let (init_ty, init) = if commands {
        (
            format!("({state_type}, Array[browser.Cmd[{msg_type}]])"),
            "ayu_init".to_string(),
        )
    } else {
        (state_type.clone(), "(ayu_init, [])".to_string())
    };
    let start = if lean_app {
        "program_derived_lean"
    } else {
        "program_derived"
    };
    let program_fn = format!(
        "fn ayu_program(ayu_init: {init_ty}) -> browser.App[{state_type}, {msg_type}] with Dom = browser.{start}({init}, {up}, ayu_derive)"
    );
    // With no loop left to `d_each`, nothing is kept to forget.
    let root = if root.contains("browser.d_each(") {
        root
    } else {
        root.replace("browser.g_replace(", "browser.g_reopen(")
    };
    // (Read by `package::add_app_dispatch`.)
    let lean = if lean_app {
        "fn ayu_derived_lean() -> Int = 0\n"
    } else {
        ""
    };
    let src = format!(
        "import \"std/browser\"\nimport \"std/html\"\n\
         fn ayu_derived_view() -> browser.Part[{env_ty}, {msg_type}] = {root}\n\
         fn ayu_changes(ayu_msg: {msg_type}) -> Int = 0\n\
         fn ayu_derive(ayu_app: browser.App[{state_type}, {msg_type}]) -> browser.App[{state_type}, {msg_type}] with Dom = {derive}\n\
         {program_fn}\n\
         {lean}\
         {inc_fns}"
    );
    if show() {
        eprintln!("{src}\nchanges by arm: {masks:?}");
    }
    let tokens = lexer::lex(&src).map_err(|e| format!("the derived page does not lex: {e:?}"))?;
    let program = parser::parse(tokens, &src)
        .map_err(|e| format!("the derived page does not parse: {e:?}"))?;
    let mut out = program.items;
    for item in &mut out {
        let Item::Fn(f) = item else { continue };
        if [
            "ayu_derived_view",
            "ayu_derive",
            "ayu_env_make",
            "ayu_env_step",
            "ayu_update_h",
        ]
        .contains(&f.name.as_str())
        {
            fill(&mut f.body, &g.holes);
        }
        if f.name == "ayu_changes" {
            let span = f.body.span;
            let new_arms = arms
                .iter()
                .zip(&masks)
                .map(|(a, m)| crate::ast::Arm {
                    pat: a.pat.clone(),
                    guard: None,
                    body: Expr {
                        kind: ExprKind::Int(*m as i64),
                        span,
                    },
                    span: a.span,
                })
                .collect();
            f.body = Expr {
                kind: ExprKind::Match(
                    Box::new(Expr {
                        kind: ExprKind::Var("ayu_msg".to_string()),
                        span,
                    }),
                    new_arms,
                ),
                span,
            };
        }
    }
    let report = report.iter().map(|l| shown_names(l, "`'s `")).collect();
    Ok((out, main_at, report, shown_names(&facts.json(), "'s ")))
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
        ExprKind::Method(recv, m, args) if m == "set" && args.len() == 2 && is_v(recv) => {
            let k = &args[0];
            let ExprKind::Binary(BinOp::Add, a, b) = &plain(&args[1]).kind else {
                return None;
            };
            let ExprKind::Method(r2, at, aargs) = &plain(a).kind else {
                return None;
            };
            if at != "at" || aargs.len() != 1 || !is_v(r2) || !same_path(&aargs[0], k) {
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
