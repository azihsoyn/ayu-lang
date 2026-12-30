//! What a program does with JavaScript's values, against the type
//! definitions beside the libraries. It goes over the program once it is
//! type-checked: the calls of `std/js` that `v.name` and `v.name(...)`
//! became, with the type of `v` as far as it is known.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use super::types::{Arg, Given, Types, V, Wrong};
use crate::ast::{Expr, ExprKind, Item, Program, Stmt, TypeExpr};
use crate::error::{CompileError, Span};
use crate::typeck::{AdtKind, Callee, SLOT, TExpr, TExprKind, TFunc, TPat, TProgram};
use crate::types::TyKind;

/// What of a program's JavaScript was checked.
#[derive(Debug, Clone, Default)]
pub struct Uses {
    /// How many members and calls their definitions tell of.
    pub checked: usize,
    /// Where one is that they do not.
    pub unchecked: Vec<Span>,
    /// The JavaScript files with no definitions beside them.
    pub without: Vec<String>,
    /// What was not read of the definitions: the file and the line.
    pub missed: Vec<(PathBuf, usize)>,
}

impl Uses {
    /// What `ayu check` says of them: how many were checked, and where the
    /// others are. `None` for a program with no JavaScript.
    pub fn text(&self, files: &[PathBuf]) -> Option<String> {
        let all = self.checked + self.unchecked.len();
        if all == 0 {
            return None;
        }
        let mut none = Vec::new();
        for js in &self.without {
            let d = js.strip_suffix("mjs").map(|s| format!("{s}d.mts"));
            let d = d.or(js.strip_suffix("js").map(|s| format!("{s}d.ts")));
            none.push(format!(
                "no type definitions beside {js} ({})",
                d.unwrap_or_default()
            ));
        }
        if self.checked == 0 && !none.is_empty() {
            return Some(format!("JavaScript not checked: {}", none.join("; ")));
        }
        let mut out = format!(
            "{} of {all} use(s) of JavaScript checked against its type definitions",
            self.checked
        );
        let several = self
            .unchecked
            .iter()
            .any(|s| s.file != self.unchecked[0].file);
        let mut at: Vec<String> = Vec::new();
        for s in &self.unchecked {
            let file = files.get(s.file as usize).and_then(|f| f.file_name());
            let line = match file {
                Some(f) if several => format!("{}:{}", f.to_string_lossy(), s.line),
                _ => s.line.to_string(),
            };
            if at.last() != Some(&line) {
                at.push(line);
            }
        }
        if !at.is_empty() {
            out += &format!("; not checked: line(s) {}", at.join(", "));
        }
        for n in none {
            out += &format!("; {n}");
        }
        for (file, line) in &self.missed {
            out += &format!("; not read: {}:{line}", file.display());
        }
        Some(out)
    }
}

/// A place in the program, to tell it from another.
type Place = (u32, usize, usize);

fn place(s: Span) -> Place {
    (s.file, s.line, s.col)
}

/// The definitions of a JavaScript file: `chart.d.ts` of `chart.js`,
/// `chart.d.mts` of `chart.mjs`.
pub fn beside(js: &Path) -> Option<PathBuf> {
    let to = match js.extension()?.to_str()? {
        "js" => "d.ts",
        "mjs" => "d.mts",
        _ => return None,
    };
    Some(js.with_extension(to)).filter(|p| p.is_file())
}

struct Library {
    types: Types,
    module: usize,
    /// How an error names it: `vendor/chart.d.ts`.
    name: String,
}

/// A value of JavaScript's whose type is known: of which library, and which.
type Known = (usize, V);

struct Checker<'a> {
    typed: &'a TProgram,
    files: &'a [PathBuf],
    root: PathBuf,
    libraries: Vec<Library>,
    /// The library of each JavaScript file.
    of: HashMap<PathBuf, Option<usize>>,
    /// The type written for a variable (where it is declared, and its name):
    /// `None` for `js.Value`, which says that nothing is known of it.
    variables: HashMap<(Place, String), Option<Known>>,
    results: HashMap<Place, Known>,
    fields: HashMap<(String, usize), Known>,
    uses: BTreeMap<Place, (Span, bool)>,
    without: Vec<String>,
    wrong: Vec<(Span, String)>,
    /// What the `js.of(...)` gone over last was given, and where it is.
    of_last: Option<(Span, Arg)>,
    /// The `js.of(...)`s among the arguments gone over last.
    of_given: Vec<Span>,
}

/// The variables of the function gone over.
struct Frame<'a> {
    func: &'a TFunc,
    vars: Vec<Option<Known>>,
    /// The variables that hold what `js.of(...)` made.
    made: HashMap<usize, (Span, Arg)>,
    /// Of a closure, what it holds.
    held: Vec<Option<Known>>,
}

/// Checks `typed`, which `program` became, by the definitions beside the
/// JavaScript files it imports.
pub fn check(program: &Program, typed: &TProgram, files: &[PathBuf]) -> Result<Uses, CompileError> {
    let js = |i: &Item| matches!(i, Item::Fn(f) if f.package == crate::js::PACKAGE);
    let Some(main) = files.first() else {
        return Ok(Uses::default());
    };
    if !program.items.iter().any(js) {
        return Ok(Uses::default());
    }
    let mut c = Checker {
        typed,
        files,
        root: crate::package::project_root(main.parent().unwrap_or(Path::new(""))),
        libraries: Vec::new(),
        of: HashMap::new(),
        variables: HashMap::new(),
        results: HashMap::new(),
        fields: HashMap::new(),
        uses: BTreeMap::new(),
        without: Vec::new(),
        wrong: Vec::new(),
        of_last: None,
        of_given: Vec::new(),
    };
    for item in &program.items {
        c.written(item);
    }
    for f in &typed.funcs {
        if !f.closure && !f.prelude && !f.package.starts_with("std/") {
            c.function(f, Vec::new());
        }
    }
    c.wrong.sort_by_key(|w| place(w.0));
    if let Some((span, message)) = c.wrong.into_iter().next() {
        return Err(CompileError::new(span, message));
    }
    let unchecked = |(span, known): (Span, bool)| (!known).then_some(span);
    let root = std::fs::canonicalize(&c.root).unwrap_or_else(|_| c.root.clone());
    let mut missed: Vec<_> = c
        .libraries
        .into_iter()
        .flat_map(|l| l.types.missed)
        .collect();
    for (file, _) in &mut missed {
        if let Ok(short) = file.strip_prefix(&root) {
            *file = short.to_path_buf();
        }
    }
    missed.sort();
    missed.dedup();
    Ok(Uses {
        checked: c.uses.values().filter(|u| u.1).count(),
        unchecked: c.uses.into_values().filter_map(unchecked).collect(),
        without: c.without,
        missed,
    })
}

impl<'a> Checker<'a> {
    /// The library of the JavaScript file at `js`, read when first asked for.
    fn library(&mut self, js: &Path) -> Option<usize> {
        let js = std::fs::canonicalize(js).unwrap_or_else(|_| js.into());
        if let Some(l) = self.of.get(&js) {
            return *l;
        }
        let root = std::fs::canonicalize(&self.root).unwrap_or_else(|_| self.root.clone());
        let named = |p: &Path| p.strip_prefix(&root).unwrap_or(p).display().to_string();
        let found = beside(&js).and_then(|d| Some((Types::load(&d).ok()?, d)));
        let l = match found {
            Some(((types, module), d)) => {
                self.libraries.push(Library {
                    types,
                    module,
                    name: named(&d),
                });
                Some(self.libraries.len() - 1)
            }
            None => {
                self.without.push(named(&js));
                None
            }
        };
        self.of.insert(js, l);
        l
    }

    /// What `t` says of a value: `None` if it is none of JavaScript's,
    /// `Some(None)` if it is a `js.Value`, of which nothing is known.
    fn said(&mut self, t: &TypeExpr) -> Option<Option<Known>> {
        let TypeExpr::Named(n, args, span) = t else {
            return None;
        };
        if n != crate::js::VALUE {
            return None;
        }
        let Some(TypeExpr::Named(of, _, _)) = args.first() else {
            return Some(None);
        };
        let (file, name) = of.strip_prefix(crate::js::FILE)?.split_once('#')?;
        let from = self.files.get(span.file as usize)?.parent()?.to_path_buf();
        let Some(l) = self.library(&from.join(file)) else {
            return Some(None);
        };
        let lib = &self.libraries[l];
        match lib.types.named(lib.module, name) {
            Some(v) => Some(Some((l, v))),
            None => {
                let whole = lib.types.whole(lib.module);
                let like = lib.types.like(&whole, name);
                self.wrong
                    .push((*span, format!("{} has no type `{name}`{like}", lib.name)));
                Some(None)
            }
        }
    }

    /// Takes the types that `item` writes for its variables.
    fn written(&mut self, item: &Item) {
        match item {
            Item::Fn(f) if !f.prelude && !f.package.starts_with("std/") => {
                for p in &f.params {
                    if let Some(k) = self.said(&p.ty) {
                        self.variables.insert((place(p.span), p.name.clone()), k);
                    }
                }
                if let Some(Some(k)) = f.ret.as_ref().and_then(|t| self.said(t)) {
                    self.results.insert(place(f.span), k);
                }
                f.body.clone().walk_mut(&mut |e| self.written_in(e));
            }
            Item::Struct(s) => {
                for (i, f) in s.fields.iter().enumerate() {
                    if let Some(Some(k)) = self.said(&f.ty) {
                        self.fields.insert((s.name.clone(), i), k);
                    }
                }
            }
            _ => {}
        }
    }

    fn written_in(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Lambda { params, .. } => {
                for (name, t, span) in params {
                    if let Some(k) = t.as_ref().and_then(|t| self.said(t)) {
                        self.variables.insert((place(*span), name.clone()), k);
                    }
                }
            }
            ExprKind::Block(b)
            | ExprKind::While(_, _, b)
            | ExprKind::If(_, b, _)
            | ExprKind::For(_, _, b) => {
                for s in &b.stmts {
                    if let Stmt::Let {
                        name,
                        ty: Some(t),
                        span,
                        ..
                    } = s
                        && let Some(k) = self.said(t)
                    {
                        self.variables.insert((place(*span), name.clone()), k);
                    }
                }
            }
            _ => {}
        }
    }

    fn function(&mut self, func: &'a TFunc, held: Vec<Option<Known>>) {
        let mut f = Frame {
            func,
            vars: vec![None; func.params.len() + func.locals.len()],
            made: HashMap::new(),
            held,
        };
        for (i, var) in f.vars.iter_mut().enumerate().take(func.params.len()) {
            *var = self.declared(func, i).flatten();
        }
        self.value(&func.body, &mut f);
    }

    /// What the program writes the type of variable `i` as.
    fn declared(&self, func: &TFunc, i: usize) -> Option<Option<Known>> {
        let (name, span, _) = func.local_names.get(i)?;
        let key = (place(*span), name.clone()?);
        self.variables.get(&key).cloned()
    }

    /// Goes over `e`, and gives what is known of its value.
    fn value(&mut self, e: &'a TExpr, f: &mut Frame<'a>) -> Option<Known> {
        match &e.kind {
            TExprKind::Local(i) | TExprKind::Move(i) => f.vars.get(*i as usize)?.clone(),
            TExprKind::SetLocal(i, x) => {
                self.of_last = None;
                let v = self.value(x, f);
                let i = *i as usize;
                let made = match &x.kind {
                    TExprKind::Call(..) => self.of_last.take(),
                    TExprKind::Local(from) | TExprKind::Move(from) => {
                        f.made.get(&(*from as usize)).cloned()
                    }
                    _ => None,
                };
                // (What a `var` holds is not followed from one assignment
                // to the next.)
                let changes = f.func.local_names.get(i).is_some_and(|l| l.2);
                let v = self
                    .declared(f.func, i)
                    .unwrap_or(if changes { None } else { v });
                if !changes
                    && self.declared(f.func, i).is_none()
                    && let Some(made) = made
                {
                    f.made.insert(i, made);
                }
                if let Some(var) = f.vars.get_mut(i) {
                    *var = v;
                }
                None
            }
            TExprKind::Block(stmts, last) => {
                for s in stmts {
                    self.value(s, f);
                }
                self.value(last.as_ref()?, f)
            }
            TExprKind::Load { obj, offset, .. } => {
                let i = (*offset / SLOT) as usize;
                if f.func.closure && matches!(obj.kind, TExprKind::Local(0)) {
                    let first = (crate::typeck::CLOSURE_ENV / SLOT) as usize;
                    return f.held.get(i.checked_sub(first)?)?.clone();
                }
                self.value(obj, f);
                let TyKind::Adt(a, _) = self.typed.types.kind(obj.ty) else {
                    return None;
                };
                let adt = &self.typed.adts[*a];
                if !matches!(adt.kind, AdtKind::Struct { .. }) {
                    return None;
                }
                self.fields.get(&(adt.name.clone(), i)).cloned()
            }
            TExprKind::Match { scrut, arms, .. } => {
                let of = self.value(scrut, f);
                let mut last = None;
                for a in arms {
                    if let TPat::Bind(i) = &a.pat
                        && let Some(var) = f.vars.get_mut(*i as usize)
                    {
                        *var = of.clone();
                    }
                    if let Some(g) = &a.guard {
                        self.value(g, f);
                    }
                    last = self.value(&a.body, f);
                }
                last.filter(|_| arms.len() == 1)
            }
            TExprKind::MakeClosure { func, captures, .. } => {
                let held = captures.iter().map(|c| self.value(c, f)).collect();
                self.function(&self.typed.funcs[*func], held);
                None
            }
            TExprKind::Call(Callee::Func(i), args) => {
                let func = &self.typed.funcs[*i];
                if func.package == crate::js::PACKAGE {
                    return self.js(&func.name, args, e.span, f);
                }
                for a in args {
                    self.value(a, f);
                }
                self.results.get(&place(func.span)).cloned()
            }
            _ => {
                let mut inside = Vec::new();
                crate::typeck::for_each_child_ref(e, &mut |c| inside.push(c));
                for c in inside {
                    self.value(c, f);
                }
                None
            }
        }
    }

    /// A call of `std/js`'s function `name`.
    fn js(&mut self, name: &str, args: &'a [TExpr], at: Span, f: &mut Frame<'a>) -> Option<Known> {
        match (name, args) {
            (crate::js::MODULE, [path]) => {
                let TExprKind::Str(path) = &path.kind else {
                    return None;
                };
                let l = self.library(&self.root.join(path))?;
                let lib = &self.libraries[l];
                Some((l, lib.types.whole(lib.module)))
            }
            ("std/js.member", [v, name, _]) => {
                let v = self.value(v, f);
                let name = text(name)?;
                let Some((l, v)) = v else {
                    self.used(at, false);
                    return None;
                };
                let found = self.member(l, &v, name, at);
                self.used(at, found.is_some());
                Some((l, found?))
            }
            ("std/js.invoked", [v, name, args, _]) => {
                let v = self.value(v, f);
                let given = self.arguments(args, f);
                let name = text(name)?;
                let method = v.and_then(|(l, v)| Some((l, self.member(l, &v, name, at)?)));
                self.called(method, given, false, name, at)
            }
            ("std/js.made", [v, args, _]) => {
                let v = self.value(v, f);
                let given = self.arguments(args, f);
                let v = v.filter(|(l, v)| self.libraries[*l].types.known(v));
                let name = v.as_ref().map(|(l, v)| self.libraries[*l].types.shown(v));
                self.called(v, given, true, &name.unwrap_or_default(), at)
            }
            ("std/js.of", [x]) => {
                // (Checked where it is given to something known.)
                self.used(at, false);
                let given = self.given(x, f);
                self.of_last = Some((at, given));
                None
            }
            _ => {
                for a in args {
                    self.value(a, f);
                }
                None
            }
        }
    }

    fn used(&mut self, at: Span, known: bool) {
        self.uses.insert(place(at), (at, known));
    }

    /// The member `name` of `v`, if its type is known.
    fn member(&mut self, l: usize, v: &V, name: &str, at: Span) -> Option<V> {
        let types = &self.libraries[l].types;
        match types.member(v, name) {
            Ok(m) => types.known(&m).then_some(m),
            Err(e) => {
                self.say(l, vec![(at, e)]);
                None
            }
        }
    }

    fn called(
        &mut self,
        of: Option<Known>,
        given: Vec<Arg>,
        new: bool,
        name: &str,
        at: Span,
    ) -> Option<Known> {
        self.used(at, of.is_some());
        let (l, of) = of?;
        for at in std::mem::take(&mut self.of_given) {
            self.used(at, true);
        }
        let types = &self.libraries[l].types;
        let (v, wrong) = types.call(&of, &given, new, name, at);
        let known = types.known(&v);
        self.say(l, wrong);
        known.then_some((l, v))
    }

    fn say(&mut self, l: usize, wrong: Wrong) {
        let by = &self.libraries[l].name;
        for (at, e) in wrong {
            self.wrong.push((
                at,
                format!("{e} ({by}; what is written to be a `js.Value` is not checked)"),
            ));
        }
    }

    /// What a call gives JavaScript: the elements of the array `args`.
    fn arguments(&mut self, args: &'a TExpr, f: &mut Frame<'a>) -> Vec<Arg> {
        self.of_given.clear();
        elements(args)
            .into_iter()
            .map(|a| self.given(a, f))
            .collect()
    }

    /// What `std/js.given`, `object` or `array` became.
    fn given(&mut self, e: &'a TExpr, f: &mut Frame<'a>) -> Arg {
        let span = e.span;
        let arg = |given| Arg { given, span };
        match &e.kind {
            // `x`, kept in a variable, and how it is given.
            TExprKind::Block(stmts, Some(how)) => {
                let mut x = None;
                for s in stmts {
                    self.value(s, f);
                    if let TExprKind::SetLocal(i, v) = &s.kind {
                        x = Some(&**v);
                        if let Some((at, made)) = f.made.get(&(*i as usize)) {
                            self.of_given.push(*at);
                            return made.clone();
                        }
                    }
                }
                let TExprKind::Call(Callee::Func(i), _) = &how.kind else {
                    return arg(Given::Unknown);
                };
                let how = self.typed.funcs[*i].name.as_str();
                let many = |of| {
                    let one = Arg { given: of, span };
                    arg(Given::Arr(vec![one]))
                };
                match how {
                    "std/js.value" => arg(Given::Typed),
                    "std/js.floats" | "std/js.ints" => many(Given::Num),
                    _ if how.starts_with("std/js.callback") => arg(Given::Fn),
                    _ => {
                        let of = how
                            .strip_prefix("std/js.data[")
                            .and_then(|t| t.strip_suffix(']'));
                        // (By the type's name: a type of the program's own
                        // around an `Int` is written to JSON its own way.)
                        let Some(of) = of else {
                            return arg(Given::Unknown);
                        };
                        match of.strip_prefix("Array[").and_then(|t| t.strip_suffix(']')) {
                            Some(t) => many(plain(t, None)),
                            None => arg(plain(of, x)),
                        }
                    }
                }
            }
            TExprKind::Call(Callee::Func(i), args) => {
                let name = self.typed.funcs[*i].name.as_str();
                match (name, args.as_slice()) {
                    (crate::js::OBJECT, [fields]) => {
                        let mut out = Vec::new();
                        for x in elements(fields) {
                            if let TExprKind::Alloc { fields, .. } = &x.kind
                                && let [name, x] = fields.as_slice()
                            {
                                let of = self.given(x, f);
                                if let Some(n) = text(name) {
                                    out.push((n.to_string(), name.span, of));
                                }
                            }
                        }
                        arg(Given::Obj(out))
                    }
                    ("std/js.array", [xs]) => arg(Given::Arr(self.arguments(xs, f))),
                    _ => {
                        self.value(e, f);
                        arg(Given::Unknown)
                    }
                }
            }
            _ => {
                self.value(e, f);
                arg(Given::Unknown)
            }
        }
    }
}

/// A value of the type `name` that JavaScript is given as it is; `x` where it
/// is one, which may be written out.
fn plain(name: &str, x: Option<&TExpr>) -> Given {
    match name {
        "Int" | "Float" | "Float32" => Given::Num,
        "Bool" => Given::Bool,
        "String" => Given::Str(x.and_then(text).map(str::to_string)),
        _ => Given::Unknown,
    }
}

fn text(e: &TExpr) -> Option<&str> {
    match &e.kind {
        TExprKind::Str(s) => Some(s),
        _ => None,
    }
}

/// The elements of an array written out (`[a, b]`).
fn elements(e: &TExpr) -> Vec<&TExpr> {
    match &e.kind {
        TExprKind::ArrayOp(crate::typeck::ArrayOp::New, xs, _) => xs.iter().skip(1).collect(),
        TExprKind::List { items, .. } => items.iter().collect(),
        _ => Vec::new(),
    }
}
