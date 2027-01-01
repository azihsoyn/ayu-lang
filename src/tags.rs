//! `<Counter />` and `self`'s names in markup (SPEC §10.4), made what they
//! stand for before anything else reads them.
//!
//! Once a package's files are read, [`resolve`] turns each tag that names a
//! part's type into the call of its `view` (`self.counter.view()`), and, in
//! the markup of a method, a name that is no variable into the field or the
//! method of `self` it names (`n` into `self.n`). The code of a page's parts
//! (`crate::parts`) and the type checker see only what the program could have
//! written out.
//!
//! A name bound in the markup itself (`fn(q) { ... }`, `$for q in ...`) is
//! seen beside its use, and is what it says: where `self` has the name too,
//! `ayu lint` reports it ([`Hide`]). One bound outside, or a function of the
//! package, is an error there.

use crate::ast::{
    Arm, Block, EnumDecl, Expr, ExprKind, FnDecl, Item, Param, Pattern, PatternKind, Stmt,
    StructDecl, TypeExpr,
};
use crate::error::{CompileError, Span};
use crate::given::{GIVE, name_of};
use std::collections::{HashMap, HashSet};

type Res<T> = Result<T, CompileError>;

/// The name of the `let` that says of which type the value of a tag is
/// (`<Row ${r} />`): only the type checker reads it.
const IS: &str = "?is";

/// Whether a `let` only says of which type a tag's value is.
pub(crate) fn says_type(s: &Stmt) -> bool {
    matches!(s, Stmt::Let { name, .. } if name == IS)
}

/// A name bound in markup and used there, which is also a field or a function
/// of `self`.
#[derive(Debug, Clone)]
pub struct Hide {
    pub name: String,
    /// `field` or `function`.
    pub what: &'static str,
    /// The type of `self`.
    pub of: String,
    pub span: Span,
}

/// The tag's type, where `e` is a part's tag as the parser writes it.
pub(crate) fn tag_of(e: &Expr) -> Option<&str> {
    match &e.kind {
        ExprKind::Call(n, _) => n.strip_prefix('<'),
        _ => None,
    }
}

/// Whether `e` is an element written as markup, not as a call of
/// `html.element`: its tag's name is where the element is.
fn is_markup(e: &Expr) -> bool {
    matches!(&e.kind, ExprKind::Call(n, args)
    if n == "std/html.element" && args.first().is_some_and(|t| {
        t.span == e.span && matches!(t.kind, ExprKind::Str(_))
    }))
}

/// Resolves the tags and the names in the markup of a package's `items`,
/// where `loaded` are the packages it imports.
/// Gives the names bound there that hide `self`'s. `package` is this one's
/// path, empty for the main package.
pub fn resolve(items: &mut [Item], loaded: &[Item], package: &str) -> Res<Vec<Hide>> {
    // (Most programs have no markup, and need no tables.)
    let has_markup = |f: &FnDecl| {
        let mut found = false;
        f.body
            .clone()
            .walk_mut(&mut |x| found |= is_markup(x) || tag_of(x).is_some() || is_give(x));
        found
    };
    let here: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, i)| matches!(i, Item::Fn(f) if has_markup(f)))
        .map(|(k, _)| k)
        .collect();
    if here.is_empty() {
        return Ok(Vec::new());
    }
    let mut known = Known::of(items, loaded);
    if loaded
        .iter()
        .any(|i| matches!(i, Item::Fn(f) if f.package == crate::js::PACKAGE))
    {
        known.keep_bodies(items);
    }
    crate::given::carry(items, &mut known, package)?;
    let mut written = Vec::new();
    let mut hides = Vec::new();
    for k in here {
        let Item::Fn(f) = &items[k] else {
            unreachable!("a function")
        };
        let owner = f.owner.as_ref().filter(|o| o.has_self);
        let mut names = Names {
            known: &known,
            me: owner
                .and_then(|o| type_name(&o.self_ty))
                .unwrap_or_default(),
            method: owner.is_some(),
            scope: f.params.iter().map(|p| (p.name.clone(), false)).collect(),
            inside: false,
            hides: Vec::new(),
            given: f.params.iter().filter(|p| p.given).cloned().collect(),
            gives: Vec::new(),
        };
        let mut body = f.body.clone();
        names.expr(&mut body)?;
        if !f.allowed().any(|r| r == "hides_field") {
            hides.append(&mut names.hides);
        }
        written.push((k, body));
    }
    for (k, body) in written {
        let Item::Fn(f) = &mut items[k] else {
            unreachable!("a function")
        };
        f.body = body;
    }
    Ok(hides)
}

pub(crate) fn type_name(t: &TypeExpr) -> Option<String> {
    match t {
        TypeExpr::Named(n, _, _) => Some(n.clone()),
        _ => None,
    }
}

/// What the program declares, by the names this package has for it.
pub(crate) struct Known {
    /// Each struct's fields.
    fields: HashMap<String, Vec<(String, TypeExpr)>>,
    /// The names of the structs and the enums.
    pub(crate) types: HashSet<String>,
    /// The types with parameters of their own.
    generic: HashSet<String>,
    /// Each type's methods, `view` with its parameters and what it gives.
    /// Each says whether it gives a value.
    methods: HashMap<String, HashMap<String, bool>>,
    pub(crate) views: HashMap<String, Vec<Param>>,
    /// For what a page is given only for a part inside it: from the page's
    /// type to that part's.
    pub(crate) paths: HashMap<(String, String), Vec<String>>,
    /// The package's own functions and constants.
    functions: HashSet<String>,
    /// What each method of the package does, where it gives elements to
    /// JavaScript (`ayu:mount`).
    bodies: HashMap<(String, String), Expr>,
}

impl Known {
    fn of(items: &[Item], loaded: &[Item]) -> Known {
        let mut k = Known {
            fields: HashMap::new(),
            types: HashSet::new(),
            generic: HashSet::new(),
            methods: HashMap::new(),
            views: HashMap::new(),
            paths: HashMap::new(),
            functions: HashSet::new(),
            bodies: HashMap::new(),
        };
        for item in loaded.iter().chain(items) {
            if let Item::Struct(StructDecl { name, .. }) | Item::Enum(EnumDecl { name, .. }) = item
            {
                k.types.insert(name.clone());
            }
            match item {
                Item::Struct(s) => k.add_struct(s),
                Item::Enum(e) if !e.generics.is_empty() => {
                    k.generic.insert(e.name.clone());
                }
                Item::Fn(f) => k.add_fn(f),
                _ => {}
            }
        }
        k
    }

    fn keep_bodies(&mut self, items: &[Item]) {
        for item in items {
            if let Item::Fn(f) = item
                && let Some(o) = f.owner.as_ref().filter(|o| o.has_self)
                && let Some(of) = type_name(&o.self_ty)
            {
                self.bodies.insert((of, o.method.clone()), f.body.clone());
            }
        }
    }

    /// The fields of `self` that the method `name` of `of` reads, itself or in
    /// the methods it calls; `None` if it uses `self` whole.
    fn reads(&self, of: &str, name: &str) -> Option<Vec<String>> {
        let fields = self.fields.get(of)?;
        let mut found: HashSet<String> = HashSet::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut left = vec![name.to_string()];
        let mut whole = false;
        while let Some(m) = left.pop() {
            if !seen.insert(m.clone()) {
                continue;
            }
            let mut body = self.bodies.get(&(of.to_string(), m))?.clone();
            // Each `self.x` is taken out as it is met: a `self` still there
            // afterwards is one used whole.
            body.walk_mut(&mut |e| {
                let own = |x: &Expr| matches!(&x.kind, ExprKind::Var(n) if n == "self");
                match &e.kind {
                    ExprKind::Field(x, f) if own(x) && fields.iter().any(|(n, _)| n == f) => {
                        found.insert(f.clone());
                        e.kind = ExprKind::Unit;
                    }
                    ExprKind::Method(x, m, args) if own(x) => {
                        let field = fields
                            .iter()
                            .any(|(n, t)| n == m && matches!(t, TypeExpr::Fn { .. }));
                        if field {
                            found.insert(m.clone());
                        } else {
                            left.push(m.clone());
                        }
                        e.kind = ExprKind::List(args.clone());
                    }
                    _ => {}
                }
            });
            body.walk_mut(&mut |e| {
                whole |= matches!(&e.kind, ExprKind::Var(n) if n == "self") || is_markup(e);
            });
        }
        (!whole).then(|| {
            fields
                .iter()
                .map(|(n, _)| n.clone())
                .filter(|n| found.contains(n))
                .collect()
        })
    }

    fn add_struct(&mut self, s: &StructDecl) {
        let fields = s.fields.iter().map(|f| (f.name.clone(), f.ty.clone()));
        self.fields.insert(s.name.clone(), fields.collect());
        if !s.generics.is_empty() {
            self.generic.insert(s.name.clone());
        }
    }

    fn add_fn(&mut self, f: &FnDecl) {
        let Some(o) = &f.owner else {
            if f.package.is_empty() && f.test.is_none() {
                self.functions.insert(f.name.clone());
            }
            return;
        };
        let Some(of) = type_name(&o.self_ty).filter(|_| o.has_self) else {
            return;
        };
        let of = if f.package.is_empty() || of.contains('.') {
            of
        } else {
            format!("{}.{of}", f.package)
        };
        if o.method == "view" {
            let params = f.params.iter().skip(1).cloned().collect();
            self.views.insert(of.clone(), params);
        }
        let gives = !matches!(f.ret, None | Some(TypeExpr::Unit(_)));
        self.methods
            .entry(of)
            .or_default()
            .insert(o.method.clone(), gives);
    }
}

/// The names one function sees, as its body is walked.
struct Names<'a> {
    known: &'a Known,
    /// The type of `self`, where the function has one.
    me: String,
    method: bool,
    /// The variables that can be seen, the innermost last, and whether each
    /// is bound in markup.
    scope: Vec<(String, bool)>,
    hides: Vec<Hide>,
    /// In markup.
    inside: bool,
    /// The function's own `given` parameters.
    given: Vec<Param>,
    /// What each `<ayu:give>` around gives, the innermost last.
    gives: Vec<Give>,
}

/// `lang=${self.lang}` of an `<ayu:give>`.
struct Give {
    name: String,
    value: Expr,
    span: Span,
    /// How many variables could be seen there.
    seen: usize,
    used: bool,
}

/// Whether `e` is an `<ayu:give>` as the parser writes it.
fn is_give(e: &Expr) -> bool {
    matches!(&e.kind, ExprKind::Call(n, _) if n == GIVE)
}

/// The last part of a name, as the program writes it.
pub(crate) fn short(name: &str) -> &str {
    name.rsplit(['.', '/']).next().unwrap_or(name)
}

impl Names<'_> {
    fn field(&self, name: &str) -> bool {
        self.method
            && self
                .known
                .fields
                .get(&self.me)
                .is_some_and(|fs| fs.iter().any(|(f, _)| f == name))
    }

    /// Whether `name` is a field that is a function, which `name(...)` calls.
    fn callable(&self, name: &str) -> bool {
        let fields = self.known.fields.get(&self.me).filter(|_| self.method);
        fields
            .into_iter()
            .flatten()
            .any(|(f, t)| f == name && matches!(t, TypeExpr::Fn { .. }))
    }

    fn method(&self, name: &str) -> bool {
        self.method
            && self
                .known
                .methods
                .get(&self.me)
                .is_some_and(|ms| ms.contains_key(name))
    }

    /// Whether `name`, a `what` of `self`, is meant; an error where it may
    /// also be something else that is not bound in the markup.
    fn mine(&mut self, name: &str, what: &'static str, span: Span) -> Res<bool> {
        let bound = self.scope.iter().rev().find(|(n, _)| n == name);
        if let Some((_, true)) = bound {
            self.hides.push(Hide {
                name: name.to_string(),
                what,
                of: short(&self.me).to_string(),
                span,
            });
            return Ok(false);
        }
        let other = if bound.is_some() {
            "a variable here"
        } else if self.known.functions.contains(name) {
            "a function of this package"
        } else {
            return Ok(true);
        };
        Err(CompileError::new(
            span,
            format!(
                "'{name}' is {other} and a {what} of {me}: write `self.{name}` for the {what}, or give the other one another name",
                me = short(&self.me)
            ),
        ))
    }

    fn expr(&mut self, e: &mut Expr) -> Res<()> {
        let span = e.span;
        let me = || {
            Box::new(Expr {
                kind: ExprKind::Var("self".into()),
                span,
            })
        };
        if self.inside {
            match &mut e.kind {
                ExprKind::Var(n)
                    if n != "self" && self.field(n) && self.mine(n, "field", span)? =>
                {
                    e.kind = ExprKind::Field(me(), std::mem::take(n));
                    return Ok(());
                }
                ExprKind::Call(n, args) if self.method(n) && self.mine(n, "function", span)? => {
                    let args = std::mem::take(args);
                    e.kind = ExprKind::Method(me(), std::mem::take(n), args);
                }
                ExprKind::Call(n, args) if self.callable(n) && self.mine(n, "field", span)? => {
                    let f = ExprKind::Field(me(), std::mem::take(n));
                    let args = std::mem::take(args);
                    e.kind = ExprKind::Apply(Box::new(Expr { kind: f, span }), args);
                }
                _ => {}
            }
        }
        if let ExprKind::Call(n, args) = &mut e.kind
            && (n == crate::js::READS || n == crate::js::DRAWN)
            && args.len() == crate::js::HOOKS.len()
        {
            let reads = n == crate::js::READS;
            let mut hooks = Vec::new();
            for (hook, given) in crate::js::HOOKS.iter().zip(args.iter()) {
                hooks.push(match &given.kind {
                    ExprKind::Unit => None,
                    ExprKind::Var(m)
                        if self.method(m) && self.mine(m, "function", given.span)? =>
                    {
                        Some((m.clone(), given.span))
                    }
                    _ => {
                        return Err(CompileError::new(
                            given.span,
                            format!(
                                "`{hook}` takes a function of the component by its name, as in `{hook}=${{name}}`, with `fn name(self, ...)` in its `impl`"
                            ),
                        ));
                    }
                });
            }
            let ex = |kind| Expr { kind, span };
            *args = if reads {
                let read = |hook: &Option<(String, Span)>| {
                    let read = match hook {
                        Some((m, _)) => match self.known.reads(&self.me, m) {
                            Some(fields) => fields
                                .into_iter()
                                .map(|f| ex(ExprKind::Field(me(), f)))
                                .collect(),
                            None => vec![*me()],
                        },
                        None => Vec::new(),
                    };
                    let read = read.into_iter();
                    ex(ExprKind::List(
                        read.map(|x| ex(ExprKind::Call(crate::js::READ.into(), vec![x])))
                            .collect(),
                    ))
                };
                let updates = hooks[1].is_some();
                vec![
                    ex(ExprKind::Bool(updates)),
                    read(&hooks[usize::from(updates)]),
                    read(&hooks[2]),
                ]
            } else {
                let mut given = vec![*me()];
                for (k, hook) in hooks.into_iter().enumerate() {
                    given.push(match hook {
                        Some((m, at)) => {
                            let ex = |kind| Expr { kind, span: at };
                            let of = ex(ExprKind::Ctor(self.me.clone(), Vec::new()));
                            // An update that gives nothing keeps what there is.
                            let same = k == 1 && !self.known.methods[&self.me][&m];
                            let mut f = ex(ExprKind::Field(Box::new(of), m));
                            if same {
                                f = ex(ExprKind::Call(crate::js::SAME.into(), vec![f]));
                            }
                            if k == 0 {
                                f
                            } else {
                                ex(ExprKind::Ctor("Some".into(), vec![f]))
                            }
                        }
                        None => ex(ExprKind::Ctor("None".into(), Vec::new())),
                    });
                }
                given
            };
            return Ok(());
        }
        if is_give(e) {
            let was = std::mem::replace(&mut self.inside, true);
            let done = self.give(e);
            self.inside = was;
            return done;
        }
        // A part among an element's parts, and one that is a page itself.
        let tag = match &e.kind {
            ExprKind::Call(n, args) if n == "std/html.nodes" && args.len() == 1 => tag_of(&args[0]),
            _ => tag_of(e),
        };
        if tag.is_some() {
            let was = std::mem::replace(&mut self.inside, true);
            let done = self.part(e);
            self.inside = was;
            return done;
        }
        let was = self.inside;
        self.inside |= is_markup(e);
        let done = self.inner(e);
        self.inside = was;
        done
    }

    /// `<ayu:give lang=${lang}>...</ayu:give>` where one element is taken: that
    /// element.
    fn give(&mut self, e: &mut Expr) -> Res<()> {
        let span = e.span;
        let mut parts = self.given_parts(e)?;
        let one = match parts.pop().map(|p| p.kind) {
            Some(ExprKind::List(mut xs)) if parts.is_empty() && xs.len() == 1 => Some(xs.remove(0)),
            Some(ExprKind::Call(n, mut xs)) if parts.is_empty() && n == "std/html.nodes" => {
                Some(xs.remove(0))
            }
            _ => None,
        };
        *e = one.ok_or_else(|| {
            CompileError::new(
                span,
                format!(
                    "<{0}> is a page itself here, which is one element or one part: put what is in it in one element",
                    crate::given::TAG
                ),
            )
        })?;
        Ok(())
    }

    /// The parts of an `<ayu:give>`, each given what it gives.
    fn given_parts(&mut self, e: &mut Expr) -> Res<Vec<Expr>> {
        let ExprKind::Call(_, args) = &mut e.kind else {
            unreachable!("an <ayu:give>")
        };
        let mut args = std::mem::take(args);
        let mut gives = Vec::new();
        for a in args.drain(1..) {
            let ExprKind::Labelled(name, mut value) = a.kind else {
                unreachable!("an attribute")
            };
            self.expr(&mut value)?;
            gives.push(Give {
                name,
                value: *value,
                span: a.span,
                seen: self.scope.len(),
                used: false,
            });
        }
        let had = self.gives.len();
        self.gives.extend(gives);
        let ExprKind::List(mut parts) = args.remove(0).kind else {
            unreachable!("the parts between the tags")
        };
        self.parts(&mut parts)?;
        if let Some(g) = self.gives.drain(had..).find(|g| !g.used) {
            return Err(CompileError::new(
                g.span,
                format!(
                    "no part in this <{0}> takes `{1}`: one that does marks it in its `view`, `given {1}: ...`",
                    crate::given::TAG,
                    g.name
                ),
            ));
        }
        Ok(parts)
    }

    /// Markup's parts, where those of an `<ayu:give>` are among the others.
    fn parts(&mut self, parts: &mut Vec<Expr>) -> Res<()> {
        let mut out = Vec::with_capacity(parts.len());
        for mut p in std::mem::take(parts) {
            match &mut p.kind {
                ExprKind::Call(n, xs)
                    if n == "std/html.nodes" && xs.len() == 1 && is_give(&xs[0]) =>
                {
                    let was = std::mem::replace(&mut self.inside, true);
                    let given = self.given_parts(&mut xs[0]);
                    self.inside = was;
                    out.extend(given?);
                }
                _ => {
                    self.expr(&mut p)?;
                    out.push(p);
                }
            }
        }
        *parts = out;
        Ok(())
    }

    /// What the tag of `ty`, at `span`, is given for its parameter `p`, which
    /// it leaves out: by the innermost `<ayu:give>` around it, or as the page
    /// it is in is.
    fn given_for(&mut self, p: &Param, ty: &str, span: Span) -> Res<Expr> {
        let name = name_of(p);
        let tag = short(ty);
        let seen = |me: &Self, from: usize, x: &str| me.scope[from..].iter().any(|(n, _)| n == x);
        if let Some(at) = self.gives.iter().rposition(|g| g.name == name) {
            self.gives[at].used = true;
            let g = &self.gives[at];
            let mut read = Vec::new();
            g.value.clone().walk_mut(&mut |x| {
                if let ExprKind::Var(v) | ExprKind::Call(v, _) = &x.kind {
                    read.push(v.clone());
                }
            });
            if let Some(v) = read.iter().find(|v| seen(self, g.seen, v)) {
                return Err(CompileError::new(
                    span,
                    format!(
                        "<{tag}> is given `{name}`, which <{0}> reads from `{v}`, and `{v}` is another value here: give one of them another name",
                        crate::given::TAG
                    ),
                ));
            }
            return Ok(g.value.clone());
        }
        if let Some(own) = self.given.iter().find(|o| name_of(o) == name) {
            let own = own.name.clone();
            if self.scope.iter().filter(|(n, _)| *n == own).count() > 1 {
                return Err(CompileError::new(
                    span,
                    format!(
                        "<{tag}> is given `{name}`, and `{name}` is another value here than the one `view` is given: write which, {name}=${{...}}"
                    ),
                ));
            }
            return Ok(Expr {
                kind: ExprKind::Var(own),
                span,
            });
        }
        let by = self.known.paths.get(&(ty.to_string(), name.to_string()));
        let whose = match by {
            Some(path) => format!("{} needs `{name}`", path.join(" > ")),
            None => format!("<{tag}> needs `{name}`"),
        };
        let how = match by {
            Some(_) => String::new(),
            None => format!("{name}=${{...}} in its tag, or "),
        };
        Err(CompileError::new(
            span,
            format!(
                "{whose}, and nothing gives it here, where the page is not a part's `view`: write {how}`<{0} {name}=${{...}}>` around <{tag}>",
                crate::given::TAG
            ),
        ))
    }

    fn exprs(&mut self, es: &mut [Expr]) -> Res<()> {
        es.iter_mut().try_for_each(|e| self.expr(e))
    }

    /// `f`, where the names `more` can be seen too.
    fn with(&mut self, more: Vec<String>, f: impl FnOnce(&mut Self) -> Res<()>) -> Res<()> {
        let n = self.scope.len();
        self.scope
            .extend(more.into_iter().map(|m| (m, self.inside)));
        let done = f(self);
        self.scope.truncate(n);
        done
    }

    fn inner(&mut self, e: &mut Expr) -> Res<()> {
        match &mut e.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Char(_)
            | ExprKind::Bool(_)
            | ExprKind::Unit
            | ExprKind::Var(_)
            | ExprKind::Hole(_)
            | ExprKind::Break
            | ExprKind::Continue
            | ExprKind::Str(_)
            | ExprKind::Return(None)
            | ExprKind::RunCase(None)
            | ExprKind::CaseRun { value: None, .. }
            | ExprKind::CaseValue(_) => Ok(()),
            ExprKind::List(parts) => self.parts(parts),
            ExprKind::Call(n, parts) if n == "?parts" => self.parts(parts),
            // (An arm of a `$match`.)
            ExprKind::Call(n, args)
                if n == "std/html.nodes" && args.len() == 1 && is_give(&args[0]) =>
            {
                let parts = self.given_parts(&mut args[0])?;
                let span = e.span;
                *n = "std/html.children".into();
                *args = vec![Expr {
                    kind: ExprKind::List(parts),
                    span,
                }];
                Ok(())
            }
            ExprKind::Ctor(_, args)
            | ExprKind::Call(_, args)
            | ExprKind::Spawn(_, args)
            | ExprKind::Template(args)
            | ExprKind::TemplateLit(_, args) => self.exprs(args),
            ExprKind::StructLit(_, fields) => {
                fields.iter_mut().try_for_each(|f| self.expr(&mut f.1))
            }
            ExprKind::Field(x, _)
            | ExprKind::Unary(_, x)
            | ExprKind::Assign(_, x)
            | ExprKind::Try(x)
            | ExprKind::School(x, None)
            | ExprKind::Measure(x)
            | ExprKind::Return(Some(x))
            | ExprKind::RunCase(Some(x))
            | ExprKind::CaseRun { value: Some(x), .. }
            | ExprKind::Labelled(_, x) => self.expr(x),
            ExprKind::Lambda { params, body, .. } => {
                let names = params.iter().map(|p| p.0.clone()).collect();
                self.with(names, |s| s.expr(body))
            }
            ExprKind::Apply(x, args) | ExprKind::Method(x, _, args) => {
                self.expr(x)?;
                self.exprs(args)
            }
            ExprKind::Binary(_, a, b) | ExprKind::School(a, Some(b)) => {
                self.expr(a)?;
                self.expr(b)
            }
            ExprKind::Block(b) => self.block(b),
            ExprKind::If(c, then, other) => {
                self.expr(c)?;
                self.block(then)?;
                other.as_mut().map_or(Ok(()), |o| self.expr(o))
            }
            ExprKind::Match(x, arms) => {
                self.expr(x)?;
                arms.iter_mut().try_for_each(|a| self.arm(a))
            }
            ExprKind::While(c, contracts, b) => {
                self.expr(c)?;
                contracts
                    .iter_mut()
                    .try_for_each(|k| self.expr(&mut k.expr))?;
                self.block(b)
            }
            ExprKind::For(p, xs, b) => {
                self.expr(xs)?;
                self.with(bound(p), |s| s.block(b))
            }
            ExprKind::Select {
                arms,
                default,
                cancelled,
            } => {
                for a in arms {
                    self.expr(&mut a.chan)?;
                    self.with(a.bind.iter().cloned().collect(), |s| s.expr(&mut a.body))?;
                }
                for d in default.iter_mut().chain(cancelled) {
                    self.expr(d)?;
                }
                Ok(())
            }
        }
    }

    fn arm(&mut self, a: &mut Arm) -> Res<()> {
        self.with(bound(&a.pat), |s| {
            a.guard.as_mut().map_or(Ok(()), |g| s.expr(g))?;
            s.expr(&mut a.body)
        })
    }

    fn block(&mut self, b: &mut Block) -> Res<()> {
        self.with(Vec::new(), |me| {
            for s in &mut b.stmts {
                match s {
                    Stmt::Let { name, value, .. } => {
                        me.expr(value)?;
                        me.scope.push((name.clone(), me.inside));
                    }
                    Stmt::Expr(e) => me.expr(e)?,
                }
            }
            b.tail.as_mut().map_or(Ok(()), |t| me.expr(t))
        })
    }

    /// `<Counter />`, alone or in `html.nodes`: the call of its `view`.
    fn part(&mut self, e: &mut Expr) -> Res<()> {
        let span = e.span;
        let hole = tag_of(e).is_none();
        let tag = match &mut e.kind {
            ExprKind::Call(_, args) if hole => args.remove(0),
            _ => e.clone(),
        };
        let ExprKind::Call(name, mut args) = tag.kind else {
            unreachable!("a tag")
        };
        let ty = name[1..].to_string();
        let shown = short(&ty).to_string();
        let ExprKind::List(mut value) = args.remove(0).kind else {
            unreachable!("which one it shows")
        };
        self.exprs(&mut value)?;
        self.exprs(&mut args)?;
        let known = self.known;
        let Some(params) = known.views.get(&ty) else {
            return Err(CompileError::new(
                span,
                format!(
                    "<{shown}>: there is no part of this name, a type with `fn view(self, ...) -> html.Html[...]`"
                ),
            ));
        };
        let (value, sure) = match value.pop() {
            Some(v) => {
                let sure = matches!(&v.kind, ExprKind::Field(of, f)
                    if matches!(&of.kind, ExprKind::Var(n) if n == "self")
                        && self.of_type(&ty).contains(&f.as_str()));
                (v, sure)
            }
            None => (self.only(&ty, &shown, span)?, true),
        };
        let key = if params.iter().any(|p| p.name == "key") {
            None
        } else {
            args.iter()
                .position(|a| matches!(&a.kind, ExprKind::Labelled(n, _) if n == "key"))
                .map(|i| match args.remove(i).kind {
                    ExprKind::Labelled(_, k) => *k,
                    _ => unreachable!("an attribute"),
                })
        };
        for p in params.iter().filter(|p| p.given) {
            let written = args
                .iter()
                .any(|a| matches!(&a.kind, ExprKind::Labelled(n, _) if *n == p.name));
            if !written {
                args.push(Expr {
                    kind: ExprKind::Labelled(
                        p.name.clone(),
                        Box::new(self.given_for(p, &ty, span)?),
                    ),
                    span,
                });
            }
        }
        let args = in_order(&shown, params, args, span)?
            .into_iter()
            .zip(params)
            .map(|(a, p)| inside(a, p, &ty, &shown, &value))
            .collect::<Res<Vec<_>>>()?;
        let at = |kind| Expr { kind, span };
        let shown_value = match key {
            Some(k) => at(ExprKind::Call(KEY.into(), vec![value.clone(), k])),
            None => value.clone(),
        };
        let mut call = at(ExprKind::Method(Box::new(shown_value), "view".into(), args));
        if hole {
            call = at(ExprKind::Call("std/html.nodes".into(), vec![call]));
        }
        // `<Row ${r} />`: that `r` is a `Row` is the type checker's to say.
        if !sure && !self.known.generic.contains(&ty) {
            call = at(ExprKind::Block(Block {
                stmts: vec![Stmt::Let {
                    name: IS.into(),
                    mutable: false,
                    ty: Some(TypeExpr::Named(ty, Vec::new(), span)),
                    span: value.span,
                    value,
                }],
                tail: Some(Box::new(call)),
                span,
            }));
        }
        *e = call;
        Ok(())
    }

    /// The fields of `self` whose type is `ty`.
    fn of_type(&self, ty: &str) -> Vec<&str> {
        let fields = self.known.fields.get(&self.me).filter(|_| self.method);
        fields
            .into_iter()
            .flatten()
            .filter(|(_, t)| matches!(t, TypeExpr::Named(n, _, _) if n == ty))
            .map(|(f, _)| f.as_str())
            .collect()
    }

    /// `self`'s one field of the type, which a tag without a value shows.
    fn only(&self, ty: &str, shown: &str, span: Span) -> Res<Expr> {
        let fields = self.of_type(ty);
        let me = short(&self.me);
        let why = match fields.as_slice() {
            [one] => {
                let me = Box::new(Expr {
                    kind: ExprKind::Var("self".into()),
                    span,
                });
                return Ok(Expr {
                    kind: ExprKind::Field(me, one.to_string()),
                    span,
                });
            }
            // One without fields has nothing for the page to hold.
            [] if self.known.fields.get(ty).is_some_and(Vec::is_empty)
                && !self.known.generic.contains(ty) =>
            {
                return Ok(Expr {
                    kind: ExprKind::StructLit(ty.to_string(), Vec::new()),
                    span,
                });
            }
            [] if !self.method => "there is no `self` here to have one".to_string(),
            [] => format!("{me} has no field of type {shown}"),
            [first, ..] => {
                let names: Vec<String> = fields.iter().map(|f| format!("`{f}`")).collect();
                return Err(CompileError::new(
                    span,
                    format!(
                        "<{shown}>: {me} has {} fields of type {shown}, {}: say which, as in <{shown} ${{{first}}} />",
                        fields.len(),
                        names.join(", ")
                    ),
                ));
            }
        };
        Err(CompileError::new(
            span,
            format!("<{shown}>: {why}: say which one it shows, <{shown} ${{...}} />"),
        ))
    }
}

/// A tag's attributes as the arguments of `view`, in the order of its
/// parameters.
fn in_order(tag: &str, params: &[Param], given: Vec<Expr>, span: Span) -> Res<Vec<Expr>> {
    let mut by_name: HashMap<String, (Expr, Span)> = HashMap::new();
    for a in given {
        let ExprKind::Labelled(name, value) = a.kind else {
            unreachable!("an attribute")
        };
        if !params.iter().any(|p| p.name == name) {
            if let Some(p) = params.iter().find(|p| p.name != name && name_of(p) == name) {
                return Err(CompileError::new(
                    a.span,
                    format!(
                        "<{tag}> takes no '{name}' itself, a part in it does: write `<{0} {1}=${{...}}>` around <{tag}>",
                        crate::given::TAG,
                        name_of(p)
                    ),
                ));
            }
            let own = params.iter().filter(|p| !crate::given::is_carried(p));
            let names: Vec<String> = own.map(|p| format!("`{}`", p.name)).collect();
            let has = if names.is_empty() {
                format!("`view` of {tag} takes nothing")
            } else {
                format!("`view` of {tag} takes {}", names.join(", "))
            };
            return Err(CompileError::new(
                a.span,
                format!("<{tag}> has no '{name}': {has}"),
            ));
        }
        if by_name.insert(name.clone(), (*value, a.span)).is_some() {
            return Err(CompileError::new(
                a.span,
                format!("<{tag}> is given '{name}' twice"),
            ));
        }
    }
    params
        .iter()
        .map(|p| match by_name.remove(&p.name) {
            Some((value, at)) if p.labelled => Ok(Expr {
                kind: ExprKind::Labelled(p.name.clone(), Box::new(told(p, value))),
                span: at,
            }),
            Some((value, _)) => Ok(told(p, value)),
            None => Err(CompileError::new(
                span,
                format!("<{tag}> needs `{0}`: {0}=${{...}}", p.name),
            )),
        })
        .collect()
}

/// `<Edit ${e} key=${e.id} />`: the part shown, and what tells it apart from
/// another of its type in the same place, as `?key(e, e.id)`.
pub const KEY: &str = "?key";

/// What a part tells its page by calling a parameter of its `view`, a function
/// that gives nothing (`onsaved: fn(Order) with Dom`): as `?tell(x, no)`, where
/// `x` is what the page wrote, and `no` hears nothing.
pub const TELL: &str = "?tell";

/// Markup that a tag's parameter of the type `html.Html[Card]`, or an array of
/// them, is given (`<Card>...</Card>`, `footer=${<p>...</p>}`): as
/// `?content(x, one, card)`, where `x` is of the page that wrote it. A
/// parameter that is a function giving such markup (`fn(User) -> html.Html[Card]`)
/// is given one that gives that.
pub const CONTENT: &str = "?content";

/// `a`, what the parameter `p` of the `view` of `ty` is given for `part`.
fn inside(a: Expr, p: &Param, ty: &str, tag: &str, part: &Expr) -> Res<Expr> {
    // (In its package, `card.Card` is written `Card`.)
    let own = short(ty);
    let page = |t: &TypeExpr| {
        matches!(t, TypeExpr::Named(n, of, _) if n == "std/html.Html"
            && matches!(of.as_slice(), [TypeExpr::Named(m, _, _)] if m == ty || m == own || m == "Self"))
    };
    let one = page(&p.ty);
    let some =
        matches!(&p.ty, TypeExpr::Named(n, of, _) if n == "Array" && of.len() == 1 && page(&of[0]));
    // What the part gives a function that gives markup, `content: fn(User) -> ...`.
    let takes = match &p.ty {
        TypeExpr::Fn {
            params,
            ret: Some(r),
            ..
        } if page(r) => Some(params.len()),
        _ => None,
    };
    let span = a.span;
    let at = |kind| Expr { kind, span };
    let (label, x) = match a.kind {
        ExprKind::Labelled(l, x) => (Some(l), *x),
        kind => (None, Expr { kind, span }),
    };
    let x = match x.kind {
        ExprKind::Call(n, mut parts) if n == "?parts" => {
            if !one && !some && takes.is_none() {
                return Err(CompileError::new(
                    span,
                    format!(
                        "<{tag}>: what is between its tags is `content`, which `view` takes as an `html.Html[{tag}]`, as an `Array` of them, or as a function that gives one"
                    ),
                ));
            }
            let several = CompileError::new(
                span,
                format!(
                    "<{tag}>: its `content` is one element or one text, an `html.Html[{tag}]`: put what is here in one element, or have `view` take an `Array[html.Html[{tag}]]`"
                ),
            );
            if takes.is_some() {
                match parts.pop().map(|p| p.kind) {
                    Some(ExprKind::Call(n, mut xs))
                        if parts.is_empty() && n == "std/html.nodes" =>
                    {
                        xs.remove(0)
                    }
                    _ => return Err(no_function(tag, p, span)),
                }
            } else if some {
                for x in &parts {
                    if let ExprKind::Call(_, xs) = &x.kind
                        && let [f] = xs.as_slice()
                        && matches!(f.kind, ExprKind::Lambda { .. })
                    {
                        return Err(not_a_function(tag, p, f.span));
                    }
                }
                let parts = at(ExprKind::List(parts));
                at(ExprKind::Call("std/html.places".into(), vec![parts]))
            } else if parts.len() != 1 {
                return Err(several);
            } else {
                match parts.remove(0).kind {
                    ExprKind::List(mut xs) if xs.len() == 1 => xs.remove(0),
                    ExprKind::Call(n, mut xs) if n == "std/html.nodes" => xs.remove(0),
                    ExprKind::Block(b) if b.tail.is_some() => at(ExprKind::Block(b)),
                    _ => return Err(several),
                }
            }
        }
        kind => Expr { kind, span: x.span },
    };
    if takes.is_some() && is_markup(&x) {
        return Err(no_function(tag, p, x.span));
    }
    if let ExprKind::Lambda { params, .. } = &x.kind {
        if one || some {
            return Err(not_a_function(tag, p, x.span));
        }
        if let Some(takes) = takes.filter(|n| *n != params.len()) {
            let given = if takes == 1 {
                "1 value"
            } else {
                &format!("{takes} values")
            };
            return Err(CompileError::new(
                x.span,
                format!(
                    "<{tag}>: `view` of {tag} gives `{}` {given}, and this function takes {}",
                    p.name,
                    params.len()
                ),
            ));
        }
    }
    let x = if let Some(n) = takes {
        given_to(x, n, part)
    } else if one || some {
        let one = at(ExprKind::Bool(one));
        at(ExprKind::Call(CONTENT.into(), vec![x, one, part.clone()]))
    } else {
        x
    };
    Ok(match label {
        Some(l) => at(ExprKind::Labelled(l, Box::new(x))),
        None => x,
    })
}

fn not_a_function(tag: &str, p: &Param, span: Span) -> CompileError {
    CompileError::new(
        span,
        format!(
            "<{tag}>: `{}` is markup, not a function: `view` of {tag} gives it nothing",
            p.name
        ),
    )
}

fn no_function(tag: &str, p: &Param, span: Span) -> CompileError {
    let names: Vec<String> = match &p.ty {
        TypeExpr::Fn { params, .. } if params.len() == 1 => vec!["x".into()],
        TypeExpr::Fn { params, .. } => (1..=params.len()).map(|i| format!("x{i}")).collect(),
        _ => Vec::new(),
    };
    CompileError::new(
        span,
        format!(
            "<{tag}>: `{}` is a function, which `view` of {tag} calls to have one element: write `${{fn({}) {{ <p>...</p> }}}}`",
            p.name,
            names.join(", ")
        ),
    )
}

/// `x`, a function of the page that gives markup for the `n` things `part`
/// gives it: one that gives `?content` of that markup.
fn given_to(x: Expr, n: usize, part: &Expr) -> Expr {
    let span = x.span;
    let at = |kind| Expr { kind, span };
    let names = (0..n).map(|i| format!("?c{i}"));
    let (params, shown) = match x.kind {
        ExprKind::Lambda {
            mut params,
            ret,
            effects,
            body,
        } => {
            let mut read = HashSet::new();
            part.clone().walk_mut(&mut |x| {
                if let ExprKind::Var(v) = &x.kind {
                    read.insert(v.clone());
                }
            });
            let mut returns = false;
            (*body).clone().walk_mut(&mut |x| {
                returns |= matches!(x.kind, ExprKind::Return(_) | ExprKind::Try(_));
            });
            // (What it says it gives, and what it returns early, is of the
            // page's, and the function around it gives the part's.)
            let body = if returns || ret.is_some() || !effects.is_empty() {
                let own = at(ExprKind::Lambda {
                    params: Vec::new(),
                    ret,
                    effects,
                    body,
                });
                at(ExprKind::Apply(Box::new(own), Vec::new()))
            } else {
                match body.kind {
                    ExprKind::Block(Block {
                        stmts,
                        tail: Some(t),
                        ..
                    }) if stmts.is_empty() => *t,
                    _ => *body,
                }
            };
            // A name that `part` is read by is one of the markup's only.
            let mut lets = Vec::new();
            for (p, new) in params.iter_mut().zip(names) {
                if read.contains(&p.0) {
                    lets.push(Stmt::Let {
                        name: std::mem::replace(&mut p.0, new.clone()),
                        mutable: false,
                        ty: None,
                        value: at(ExprKind::Var(new)),
                        span: p.2,
                    });
                }
            }
            let body = if lets.is_empty() {
                body
            } else {
                at(ExprKind::Block(Block {
                    stmts: lets,
                    tail: Some(Box::new(body)),
                    span,
                }))
            };
            (params, body)
        }
        kind => {
            let params: Vec<_> = names.map(|n| (n, None, span)).collect();
            let args = (params.iter())
                .map(|p| at(ExprKind::Var(p.0.clone())))
                .collect();
            let shown = match kind {
                ExprKind::Var(f) => ExprKind::Call(f, args),
                kind => ExprKind::Apply(Box::new(at(kind)), args),
            };
            (params, at(shown))
        }
    };
    let one = at(ExprKind::Bool(true));
    let content = ExprKind::Call(CONTENT.into(), vec![shown, one, part.clone()]);
    at(ExprKind::Lambda {
        params,
        ret: None,
        effects: Vec::new(),
        body: Box::new(at(content)),
    })
}

fn told(p: &Param, mut value: Expr) -> Expr {
    let TypeExpr::Fn {
        params,
        ret: None,
        effects,
        ..
    } = &p.ty
    else {
        return value;
    };
    if !effects.iter().any(|(e, _)| e == "Dom") {
        return value;
    }
    let span = value.span;
    if let ExprKind::Lambda { params: own, .. } = &mut value.kind {
        for (own, t) in own.iter_mut().zip(params) {
            own.1.get_or_insert_with(|| t.clone());
        }
    }
    let at = |kind| Expr { kind, span };
    let no = at(ExprKind::Lambda {
        params: (params.iter().enumerate())
            .map(|(i, t)| (format!("?a{i}"), Some(t.clone()), span))
            .collect(),
        ret: None,
        effects: Vec::new(),
        body: Box::new(at(ExprKind::Block(Block {
            stmts: Vec::new(),
            tail: None,
            span,
        }))),
    });
    at(ExprKind::Call(TELL.into(), vec![value, no]))
}

/// The names a pattern binds.
fn bound(p: &Pattern) -> Vec<String> {
    match &p.kind {
        PatternKind::Bind(n) => vec![n.clone()],
        PatternKind::Ctor(_, ps) => ps.iter().flat_map(bound).collect(),
        PatternKind::Struct(_, fs) => fs.iter().flat_map(|(_, p, _)| bound(p)).collect(),
        PatternKind::Seq(s) => s
            .front
            .iter()
            .chain(&s.back)
            .flat_map(bound)
            .chain(s.rest.iter().flatten().cloned())
            .collect(),
        PatternKind::Labelled(_, p) => bound(p),
        _ => Vec::new(),
    }
}
