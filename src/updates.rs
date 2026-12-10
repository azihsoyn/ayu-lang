//! Derived updates (an experiment, the experimental feature `updates`).
//!
//! For an app made by `html.program(init, update, view)` whose `view` is
//! markup, the compiler works out from the source which fields of the state
//! each part of the page reads, and which fields each arm of `update` can
//! change. It writes the page as parts (`std/html`'s `d_element`, `d_each`)
//! with those reads, and a function from a message to what it changes; the
//! app then updates only the parts that read what a message changed, without
//! building or comparing the page. Where the source is of a shape it does not
//! know, it leaves the app as it is.

use crate::ast::{Block, Expr, ExprKind, FnDecl, Item, Stmt, TypeExpr};
use crate::{lexer, parser};

/// Where the bits of a list field's elements start: field `i`'s is
/// `1 << (ITEMS + i)`.
const ITEMS: usize = 20;

/// The bit of a loop's element, at depth `d` (1 for the outermost loop).
fn item_bit(d: usize) -> u64 {
    1 << (40 + d)
}

/// Adds the derived page to the app `main` returns, if it can.
pub fn add(items: &mut Vec<Item>) {
    if let Some((generated, main_at)) = derive(items) {
        let Item::Fn(main) = &mut items[main_at] else {
            unreachable!("main is a function")
        };
        wrap_program(&mut main.body);
        if std::env::var_os("AYU_SHOW_UPDATES").is_some() {
            eprintln!("main: {:?}", main.body.kind);
        }
        items.extend(generated);
    }
}

fn find_fn<'a>(items: &'a [Item], name: &str) -> Option<&'a FnDecl> {
    items.iter().find_map(|i| match i {
        Item::Fn(f) if f.name == name && f.owner.is_none() => Some(f),
        _ => None,
    })
}

/// The tail of a block, through blocks without statements.
fn plain(e: &Expr) -> &Expr {
    match &e.kind {
        ExprKind::Block(Block {
            stmts,
            tail: Some(t),
            ..
        }) if stmts.is_empty() => plain(t),
        _ => e,
    }
}

fn is_program(e: &Expr) -> bool {
    matches!(&e.kind, ExprKind::Call(n, args) if n == "std/html.program" && args.len() == 3)
}

/// The `html.program(init, update, view)` in `e`.
fn find_program(e: &Expr) -> Option<(String, String)> {
    if let ExprKind::Call(_, args) = &e.kind
        && is_program(e)
        && let (ExprKind::Var(u), ExprKind::Var(v)) = (&args[1].kind, &args[2].kind)
    {
        return Some((u.clone(), v.clone()));
    }
    children(e).into_iter().find_map(find_program)
}

/// `html.program(...)` becomes `ayu_derive(html.program(...))`.
fn wrap_program(e: &mut Expr) {
    if is_program(e) {
        let inner = e.clone();
        e.kind = ExprKind::Call("ayu_derive".to_string(), vec![inner]);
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

fn type_text(t: &TypeExpr) -> Option<String> {
    match t {
        TypeExpr::Named(n, args, _) if !n.contains('/') && !n.contains(':') => {
            if args.is_empty() {
                Some(n.clone())
            } else {
                let args: Option<Vec<String>> = args.iter().map(type_text).collect();
                Some(format!("{n}[{}]", args?.join(", ")))
            }
        }
        _ => None,
    }
}

struct Gen {
    state: String,
    state_type: String,
    msg_type: String,
    /// The state's fields, by bit.
    fields: Vec<(String, TypeExpr)>,
    holes: Vec<Expr>,
    sites: usize,
    /// The program's structs that derive `Eq`: a loop over one skips the
    /// elements equal to what they were.
    eq_types: Vec<String>,
}

/// A loop the code is in: its element's name and type.
#[derive(Clone)]
struct Loop {
    var: String,
    ty: String,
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

    fn hole(&mut self, e: &Expr) -> String {
        self.holes.push(e.clone());
        format!("ayu_hole({})", self.holes.len() - 1)
    }

    /// The bits `e` reads: a field of the state, the whole state, or a
    /// loop's element.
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
                if *v == self.state {
                    return self.all_fields();
                }
                loops
                    .iter()
                    .position(|l| l.var == *v)
                    .map_or(0, |d| item_bit(d + 1))
            }
            _ => children(e)
                .into_iter()
                .fold(0, |acc, c| acc | self.reads(c, loops)),
        }
    }

    /// The environment's type and how a closure takes it apart, at `loops`.
    fn env(&self, loops: &[Loop]) -> (String, String) {
        let mut ty = self.state_type.clone();
        let mut pat = self.state.clone();
        for l in loops {
            ty = format!("({ty}, {})", l.ty);
            pat = format!("({pat}, {})", l.var);
        }
        (ty, pat)
    }

    /// A closure of the environment returning `ret`, with `body`.
    fn closure(&self, loops: &[Loop], ret: &str, body: &str) -> String {
        let (ty, pat) = self.env(loops);
        if loops.is_empty() {
            format!("fn({}: {ty}) -> {ret} {{ {body} }}", self.state)
        } else {
            format!("fn(ayu_env: {ty}) -> {ret} {{\n let {pat} = ayu_env\n {body}\n}}")
        }
    }

    /// The part for the markup element `e`; `key`, for the element of a
    /// loop's body, its key.
    fn element(&mut self, e: &Expr, loops: &[Loop], key: Option<&Expr>) -> Option<String> {
        let ExprKind::Call(n, args) = &e.kind else {
            return None;
        };
        if n != "std/html.element" || args.len() != 3 {
            return None;
        }
        let (ExprKind::Str(tag), ExprKind::List(attrs), ExprKind::List(parts)) =
            (&args[0].kind, &args[1].kind, &args[2].kind)
        else {
            return None;
        };
        let site = self.sites;
        self.sites += 1;
        let m = self.msg_type.clone();
        let attr_ret = format!("Option[html.Attr[{m}]]");
        let mut addressed = false;
        let mut attr_parts = Vec::new();
        let mut statics = Vec::new();
        let mut events = Vec::new();
        // The loop gives its element's key.
        let _ = key;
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
                statics.push(format!("({n:?}, {v:?})"));
                continue;
            }
            let reads = match &a.kind {
                ExprKind::Ctor(some, inner) if some == "Some" && inner.len() == 1 => {
                    match &inner[0].kind {
                        ExprKind::Ctor(c, _) if c == "std/html.Prop" => self.reads(a, loops),
                        // An event's message is worked out when it happens.
                        ExprKind::Ctor(c, args) if c == "std/html.On" => {
                            let [
                                Expr {
                                    kind: ExprKind::Str(ev),
                                    ..
                                },
                                msg,
                            ] = args.as_slice()
                            else {
                                return None;
                            };
                            if !literal(ev) {
                                return None;
                            }
                            addressed = true;
                            let hole = self.hole(msg);
                            events.push(format!("({ev:?}, {})", self.closure(loops, &m, &hole)));
                            continue;
                        }
                        _ => return None,
                    }
                }
                ExprKind::Call(c, _) if c == "std/html.attr_of" => self.reads(a, loops),
                _ => return None,
            };
            if reads != 0 {
                addressed = true;
            }
            let hole = self.hole(a);
            attr_parts.push(format!(
                "html.DAttr {{ reads: {reads}, value: {} }}",
                self.closure(loops, &attr_ret, &hole)
            ));
        }
        let nodes_ret = format!("Array[html.Html[{m}]]");
        let mut child_parts = Vec::new();
        for p in parts {
            match &p.kind {
                ExprKind::List(xs) if xs.len() == 1 => match &xs[0].kind {
                    ExprKind::Ctor(c, t)
                        if c == "std/html.Text"
                            && matches!(t.as_slice(), [Expr { kind: ExprKind::Str(x), .. }] if literal(x)) =>
                    {
                        let [
                            Expr {
                                kind: ExprKind::Str(text),
                                ..
                            },
                        ] = t.as_slice()
                        else {
                            unreachable!()
                        };
                        child_parts.push(format!("html.DText({text:?})"));
                    }
                    ExprKind::Ctor(c, _) if c == "std/html.Text" => {
                        let hole = self.hole(p);
                        child_parts.push(format!(
                            "html.DHole(0, {})",
                            self.closure(loops, &nodes_ret, &hole)
                        ));
                    }
                    _ => {
                        let el = self.element(&xs[0], loops, None)?;
                        child_parts.push(format!("html.DPart({el})"));
                    }
                },
                ExprKind::Call(c, xs) if c == "std/html.nodes" && xs.len() == 1 => {
                    let reads = self.reads(p, loops);
                    if reads != 0 {
                        addressed = true;
                    }
                    let hole = self.hole(p);
                    child_parts.push(format!(
                        "html.DHole({reads}, {})",
                        self.closure(loops, &nodes_ret, &hole)
                    ));
                }
                ExprKind::Call(c, xs) if c == "std/html.each" && xs.len() == 2 => {
                    // The loop must be all the element holds: its operations
                    // name the element.
                    if parts.len() != 1 {
                        return None;
                    }
                    addressed = true;
                    child_parts.push(format!("html.DPart({})", self.each(&xs[0], &xs[1], loops)?));
                }
                _ => return None,
            }
        }
        Some(format!(
            "html.d_element({site}, {tag:?}, {addressed}, [{}], [{}], [{}], [{}])",
            statics.join(", "),
            events.join(", "),
            attr_parts.join(", "),
            child_parts.join(", ")
        ))
    }

    /// `$for x in list key k { <element> }`.
    fn each(&mut self, list: &Expr, lambda: &Expr, loops: &[Loop]) -> Option<String> {
        // The list is a field of the state, of a type written `Array[T]`.
        let ExprKind::Field(of, field) = &list.kind else {
            return None;
        };
        if !matches!(&of.kind, ExprKind::Var(v) if *v == self.state) {
            return None;
        }
        let field_at = self.fields.iter().position(|(n, _)| n == field)?;
        let (_, fty) = &self.fields[field_at];
        let TypeExpr::Named(arr, targs, _) = fty else {
            return None;
        };
        if arr != "Array" || targs.len() != 1 {
            return None;
        }
        let item_ty = type_text(&targs[0])?;
        let ExprKind::Lambda { params, body, .. } = &lambda.kind else {
            return None;
        };
        let [(var, None, _)] = params.as_slice() else {
            return None;
        };
        // `html.keyed(k, { html.children([[<element>]]) })`.
        let ExprKind::Call(keyed, kargs) = &plain(body).kind else {
            return None;
        };
        if keyed != "std/html.keyed" || kargs.len() != 2 {
            return None;
        }
        let ExprKind::Call(ch, cargs) = &plain(&kargs[1]).kind else {
            return None;
        };
        if ch != "std/html.children" || cargs.len() != 1 {
            return None;
        }
        let ExprKind::List(body_parts) = &cargs[0].kind else {
            return None;
        };
        let [only] = body_parts.as_slice() else {
            return None;
        };
        let ExprKind::List(els) = &only.kind else {
            return None;
        };
        let [el] = els.as_slice() else {
            return None;
        };
        let site = self.sites;
        self.sites += 1;
        let list_reads = self.reads(list, loops);
        let mut inner = loops.to_vec();
        inner.push(Loop {
            var: var.clone(),
            ty: item_ty.clone(),
        });
        let list_hole = self.hole(list);
        let list_fn = self.closure(loops, &format!("Array[{item_ty}]"), &list_hole);
        let key_hole = self.hole(&kargs[0]);
        let key_fn = self.closure(&inner, "String", &format!("html.key_of({key_hole})"));
        let first_hole = self.holes.len();
        let body = self.element(el, &inner, Some(&kargs[0]))?;
        // A field the body reads only as `x == state.field` (x reading the
        // element alone): when only it changes, only the elements whose `x`
        // is its old or new value are worked out again.
        let (join_bits, touched) = match self.join(first_hole, &inner) {
            Some((field, x)) if loops.is_empty() => {
                let hole = self.hole(&x);
                let s = &self.state_type;
                let at = self.fields.iter().position(|(n, _)| *n == field)?;
                (
                    1u64 << at,
                    format!(
                        "Some(fn(ayu_old: {s}, ayu_new: {s}, {var}: {item_ty}) -> Bool {{\n let ayu_x = {hole}\n ayu_x == ayu_old.{field} || ayu_x == ayu_new.{field}\n}})"
                    ),
                )
            }
            _ => (0, "None".to_string()),
        };
        let bit = item_bit(inner.len());
        let items = 1u64 << (ITEMS + field_at);
        let same = if self.eq_types.contains(&item_ty) {
            format!("Some(fn(a: {item_ty}, b: {item_ty}) -> Bool {{ a == b }})")
        } else {
            "None".to_string()
        };
        Some(format!(
            "html.d_each({site}, {list_reads}, {items}, {bit}, {same}, {join_bits}, {touched}, {list_fn}, {key_fn}, {body})"
        ))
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
        if field_of(e).is_some() || matches!(&e.kind, ExprKind::Var(v) if *v == self.state) {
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
                for (i, (name, _)) in self.fields.iter().enumerate() {
                    let value = fs.iter().find(|(n, _, _)| n == name).map(|(_, v, _)| v);
                    let same = value.is_some_and(|v| {
                        matches!(&v.kind, ExprKind::Field(of, f)
                                if f == name && matches!(&of.kind, ExprKind::Var(s) if *s == self.state))
                    });
                    if !same {
                        out |= 1 << i;
                        if !value.is_some_and(|v| self.keeps_items(v, name)) {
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

/// The items to add, and where `main` is; `None` where the app is not of a
/// shape this knows.
fn derive(items: &[Item]) -> Option<(Vec<Item>, usize)> {
    let main_at = items
        .iter()
        .position(|i| matches!(i, Item::Fn(f) if f.name == "main" && f.owner.is_none()))?;
    let Item::Fn(main) = &items[main_at] else {
        return None;
    };
    let (update_name, view_name) = find_program(&main.body)?;
    let view = find_fn(items, &view_name)?;
    let update = find_fn(items, &update_name)?;
    let [state] = view.params.as_slice() else {
        return None;
    };
    let state_type = type_text(&state.ty)?;
    let Some(TypeExpr::Named(html, margs, _)) = &view.ret else {
        return None;
    };
    if html != "std/html.Html" || margs.len() != 1 {
        return None;
    }
    let msg_type = type_text(&margs[0])?;
    let fields = items.iter().find_map(|i| match i {
        Item::Struct(s) if s.name == state_type && s.generics.is_empty() => Some(
            s.fields
                .iter()
                .map(|f| (f.name.clone(), f.ty.clone()))
                .collect::<Vec<_>>(),
        ),
        _ => None,
    })?;
    if fields.len() > ITEMS {
        return None;
    }
    let mut g = Gen {
        state: state.name.clone(),
        state_type: state_type.clone(),
        msg_type: msg_type.clone(),
        fields,
        holes: Vec::new(),
        sites: 0,
        eq_types: items
            .iter()
            .filter_map(|i| match i {
                Item::Struct(s)
                    if s.generics.is_empty() && s.derives.iter().any(|(d, _)| d == "Eq") =>
                {
                    Some(s.name.clone())
                }
                _ => None,
            })
            .collect(),
    };
    let root = g.element(plain(&view.body), &[], None)?;
    // `update`: a `match` on the message, each arm's value the new state.
    let [ustate, umsg] = update.params.as_slice() else {
        return None;
    };
    let ExprKind::Match(on, arms) = &plain(&update.body).kind else {
        return None;
    };
    if !matches!(&on.kind, ExprKind::Var(v) if *v == umsg.name) {
        return None;
    }
    let ug = Gen {
        state: ustate.name.clone(),
        ..Gen {
            state: String::new(),
            state_type: String::new(),
            msg_type: String::new(),
            fields: g.fields.clone(),
            holes: Vec::new(),
            sites: 0,
            eq_types: Vec::new(),
        }
    };
    let masks: Vec<u64> = arms.iter().map(|a| ug.changes(&a.body)).collect();
    let src = format!(
        "import \"std/html\"\n\
         fn ayu_derived_view() -> html.Part[{state_type}, {msg_type}] = {root}\n\
         fn ayu_changes(ayu_msg: {msg_type}) -> Int = 0\n\
         fn ayu_derive(ayu_app: html.App[{state_type}, {msg_type}]) -> html.App[{state_type}, {msg_type}] with Dom = ayu_app.derived(ayu_derived_view(), ayu_changes)\n"
    );
    if std::env::var_os("AYU_SHOW_UPDATES").is_some() {
        eprintln!("{src}\nchanges by arm: {masks:?}");
    }
    let tokens = lexer::lex(&src).ok()?;
    let program = match parser::parse(tokens, &src) {
        Ok(p) => p,
        Err(e) => {
            if std::env::var_os("AYU_SHOW_UPDATES").is_some() {
                eprintln!("the derived page does not parse: {e:?}");
            }
            return None;
        }
    };
    let mut out = program.items;
    for item in &mut out {
        let Item::Fn(f) = item else { continue };
        if f.name == "ayu_derived_view" {
            fill(&mut f.body, &g.holes);
        }
        if f.name == "ayu_changes" {
            let span = f.body.span;
            let new_arms = arms
                .iter()
                .zip(&masks)
                .map(|(a, m)| crate::ast::Arm {
                    pat: a.pat.clone(),
                    guard: a.guard.clone(),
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
            // A guard reads the state too: then every arm changes all.
            if arms.iter().any(|a| a.guard.is_some()) {
                return None;
            }
        }
    }
    Some((out, main_at))
}

/// Puts the holes in place of `ayu_hole(n)`.
fn fill(e: &mut Expr, holes: &[Expr]) {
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
fn children(e: &Expr) -> Vec<&Expr> {
    use ExprKind as K;
    match &e.kind {
        K::Int(_) | K::Float(_) | K::Char(_) | K::Bool(_) | K::Unit | K::Var(_) => vec![],
        K::Break | K::Continue | K::Hole(_) | K::Str(_) => vec![],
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
        K::Return(x) => x.as_deref().into_iter().collect(),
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

fn children_mut(e: &mut Expr) -> Vec<&mut Expr> {
    use ExprKind as K;
    match &mut e.kind {
        K::Int(_) | K::Float(_) | K::Char(_) | K::Bool(_) | K::Unit | K::Var(_) => vec![],
        K::Break | K::Continue | K::Hole(_) | K::Str(_) => vec![],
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
        K::Return(x) => x.as_deref_mut().into_iter().collect(),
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
