//! What a program does with JavaScript's values, against the type
//! definitions beside the libraries. It goes over the program once it is
//! type-checked: the calls of `std/js` that `v.name` and `v.name(...)`
//! became, with the type of `v` as far as it is known.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::types::{Arg, Given, Types, V, Wrong};
use crate::ast::{Expr, ExprKind, Item, Program, Stmt, TypeExpr};
use crate::error::{CompileError, Span};
use crate::typeck::{AdtKind, ArrayOp, Callee, SLOT, TExpr, TExprKind, TFunc, TPat, TProgram};
use crate::types::{Ty, TyKind};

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

/// What is known of a value of the program's: what it is of JavaScript's, or
/// what those in it are.
#[derive(Debug, Clone)]
enum Is {
    /// Nothing, as of a `js.Value`, or that it has nothing of JavaScript's.
    Unknown,
    /// There is no value: the elements of `[]`, what `return` gives.
    Nothing,
    /// Of a library, and of one of these types.
    Js(usize, Vec<V>),
    /// A value of a type with these type arguments: `Option[chart.Chart]`.
    With(Vec<Is>),
    /// A function: what it takes and what it gives.
    Fn(Vec<Is>, Box<Is>),
    /// In a declaration, its type parameter of this number.
    Param(usize),
}

/// The most types one value may be of, and the most often that a function's
/// body is gone over: past that, nothing is known.
const TYPES: usize = 6;
const ROUNDS: usize = 5;
/// The same, of all the functions of a program.
const ALL_ROUNDS: usize = 10_000;

/// What a function's declaration says of its parameters and its result.
struct Sig {
    generics: usize,
    params: Vec<Is>,
    ret: Is,
}

/// A function: whether it is the prelude's (whose files are not numbered with
/// the program's), where it is, and its name without type arguments.
type FnKey = (bool, Place, String);

struct Checker<'a> {
    typed: &'a TProgram,
    files: &'a [PathBuf],
    root: PathBuf,
    libraries: Vec<Library>,
    /// The library of each JavaScript file.
    of: HashMap<PathBuf, Option<usize>>,
    /// The type written for a variable (where it is declared, and its name),
    /// where it names a value of JavaScript's.
    variables: HashMap<(Place, String), Is>,
    sigs: HashMap<FnKey, Rc<Sig>>,
    /// The types of the fields: of a type, a variant (none of a struct) and
    /// the field's number.
    fields: HashMap<(String, Option<i32>, usize), Is>,
    uses: BTreeMap<Place, (Span, bool)>,
    without: Vec<String>,
    wrong: Vec<(Span, String)>,
    /// What the `js.of(...)` gone over last was given, and where it is.
    of_last: Option<(Span, Arg)>,
    /// The `js.of(...)`s among the arguments gone over last.
    of_given: Vec<Span>,
    /// How many bodies were gone over again.
    rounds: usize,
}

/// A value of JavaScript's whose type is known: of which library, and which.
type Known = (usize, V);

/// The variables of the function gone over.
struct Frame<'a> {
    func: &'a TFunc,
    vars: Vec<Is>,
    /// The variables given a value in this round; and those that may be given
    /// several and were read.
    set: Vec<bool>,
    read: Vec<bool>,
    /// A `var` got another type after it was read: the body is gone over again.
    again: bool,
    /// What `return` gives.
    returned: Is,
    /// The variables that hold what `js.of(...)` made.
    made: HashMap<usize, (Span, Arg)>,
    /// Of a closure, what it holds.
    held: Vec<Is>,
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
        sigs: HashMap::new(),
        fields: HashMap::new(),
        uses: BTreeMap::new(),
        without: Vec::new(),
        wrong: Vec::new(),
        of_last: None,
        of_given: Vec::new(),
        rounds: 0,
    };
    for item in &program.items {
        c.written(item);
    }
    for f in &typed.funcs {
        if !f.closure && !f.prelude && !f.package.starts_with("std/") {
            c.function(f, Vec::new(), &[]);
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

    /// What `t` says of a value, and whether it names one of JavaScript's (a
    /// `js.Value` is one, of which nothing is known). `generics` are the type
    /// parameters there.
    fn said(&mut self, t: &TypeExpr, generics: &[String]) -> (Is, bool) {
        match t {
            TypeExpr::Named(n, args, span) if n == crate::js::VALUE => {
                (self.named(args, *span).unwrap_or(Is::Unknown), true)
            }
            TypeExpr::Named(n, args, _) => {
                if let Some(i) = generics.iter().position(|g| g == n) {
                    return (Is::Param(i), false);
                }
                let (of, js) = self.all_said(args, generics);
                (
                    if of.is_empty() {
                        Is::Unknown
                    } else {
                        Is::With(of)
                    },
                    js,
                )
            }
            TypeExpr::Unit(_) => (Is::Unknown, false),
            TypeExpr::Fn { params, ret, .. } => {
                let (params, js) = self.all_said(params, generics);
                let (ret, of_ret) = match ret {
                    Some(t) => self.said(t, generics),
                    None => (Is::Unknown, false),
                };
                (Is::Fn(params, Box::new(ret)), js || of_ret)
            }
        }
    }

    fn all_said(&mut self, ts: &[TypeExpr], generics: &[String]) -> (Vec<Is>, bool) {
        let all: Vec<_> = ts.iter().map(|t| self.said(t, generics)).collect();
        let js = all.iter().any(|a| a.1);
        (all.into_iter().map(|a| a.0).collect(), js)
    }

    /// The type of JavaScript's that `args` of a `js.Value` name.
    fn named(&mut self, args: &[TypeExpr], span: Span) -> Option<Is> {
        let Some(TypeExpr::Named(of, _, _)) = args.first() else {
            return None;
        };
        let (file, name) = of.strip_prefix(crate::js::FILE)?.split_once('#')?;
        let from = self.files.get(span.file as usize)?.parent()?.to_path_buf();
        let l = self.library(&from.join(file))?;
        let lib = &self.libraries[l];
        if let Some(v) = lib.types.named(lib.module, name) {
            return Some(Is::Js(l, vec![v]));
        }
        let whole = lib.types.whole(lib.module);
        let like = lib.types.like(&whole, name);
        self.wrong
            .push((span, format!("{} has no type `{name}`{like}", lib.name)));
        None
    }

    /// Takes the types that `item` writes.
    fn written(&mut self, item: &Item) {
        match item {
            Item::Fn(f) => {
                let mut params = Vec::new();
                for p in &f.params {
                    let (is, js) = self.said(&p.ty, &f.generics);
                    self.variable(p.span, &p.name, js, &is);
                    params.push(is);
                }
                let ret = match &f.ret {
                    Some(t) => self.said(t, &f.generics).0,
                    None => Is::Unknown,
                };
                let sig = Sig {
                    generics: f.generics.len(),
                    params,
                    ret,
                };
                let name = plain_name(&f.name).to_string();
                self.sigs
                    .insert((f.prelude, place(f.span), name), Rc::new(sig));
                if !f.prelude && !f.package.starts_with("std/") {
                    f.body
                        .clone()
                        .walk_mut(&mut |e| self.written_in(e, &f.generics));
                }
            }
            Item::Struct(s) => {
                for (i, f) in s.fields.iter().enumerate() {
                    let is = self.said(&f.ty, &s.generics).0;
                    self.fields.insert((s.name.clone(), None, i), is);
                }
            }
            Item::Enum(e) => {
                for (tag, v) in e.variants.iter().enumerate() {
                    for (i, (_, t)) in v.fields.iter().enumerate() {
                        let is = self.said(t, &e.generics).0;
                        self.fields
                            .insert((e.name.clone(), Some(tag as i32), i), is);
                    }
                }
            }
            _ => {}
        }
    }

    /// Takes the type written for a variable, if it names JavaScript's.
    fn variable(&mut self, at: Span, name: &str, js: bool, is: &Is) {
        if js {
            let is = filled(is, &[]);
            self.variables.insert((place(at), name.to_string()), is);
        }
    }

    fn written_in(&mut self, e: &Expr, generics: &[String]) {
        match &e.kind {
            ExprKind::Lambda { params, .. } => {
                for (name, t, span) in params {
                    if let Some(t) = t {
                        let (is, js) = self.said(t, generics);
                        self.variable(*span, name, js, &is);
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
                    {
                        let (is, js) = self.said(t, generics);
                        self.variable(*span, name, js, &is);
                    }
                }
            }
            _ => {}
        }
    }

    /// One of `a` and `b`, which is not known.
    fn either(&self, a: &Is, b: &Is) -> Is {
        match (a, b) {
            (Is::Nothing, x) | (x, Is::Nothing) => x.clone(),
            (Is::Js(l, xs), Is::Js(m, ys)) if l == m => {
                let types = &self.libraries[*l].types;
                let mut all = xs.clone();
                for y in ys {
                    if !all.iter().any(|x| types.same(x, y)) {
                        all.push(y.clone());
                    }
                }
                if all.len() > TYPES {
                    return Is::Unknown;
                }
                Is::Js(*l, all)
            }
            (Is::With(xs), Is::With(ys)) if xs.len() == ys.len() => {
                Is::With(self.each_either(xs, ys))
            }
            (Is::Fn(xs, x), Is::Fn(ys, y)) if xs.len() == ys.len() => {
                Is::Fn(self.each_either(xs, ys), Box::new(self.either(x, y)))
            }
            _ => Is::Unknown,
        }
    }

    fn each_either(&self, xs: &[Is], ys: &[Is]) -> Vec<Is> {
        xs.iter().zip(ys).map(|(x, y)| self.either(x, y)).collect()
    }

    fn equal(&self, a: &Is, b: &Is) -> bool {
        let all = |xs: &[Is], ys: &[Is]| {
            xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| self.equal(x, y))
        };
        match (a, b) {
            (Is::Unknown, Is::Unknown) | (Is::Nothing, Is::Nothing) => true,
            (Is::Js(l, xs), Is::Js(m, ys)) => {
                let types = &self.libraries[*l].types;
                l == m
                    && xs.len() == ys.len()
                    && xs.iter().all(|x| ys.iter().any(|y| types.same(x, y)))
            }
            (Is::With(xs), Is::With(ys)) => all(xs, ys),
            (Is::Fn(xs, x), Is::Fn(ys, y)) => all(xs, ys) && self.equal(x, y),
            (Is::Param(i), Is::Param(j)) => i == j,
            _ => false,
        }
    }

    /// Finds what the type parameters of `t`, a declaration's, stand for in
    /// `is`, a value given for it.
    fn bind(&self, t: &Is, is: &Is, to: &mut [Is]) {
        match (t, is) {
            (Is::Param(i), _) => {
                if let Some(at) = to.get_mut(*i) {
                    *at = self.either(at, is);
                }
            }
            (_, Is::Nothing) => {}
            (Is::With(ts), Is::With(xs)) if ts.len() == xs.len() => {
                for (t, x) in ts.iter().zip(xs) {
                    self.bind(t, x, to);
                }
            }
            (Is::Fn(_, t), Is::Fn(_, x)) => self.bind(t, x, to),
            (Is::With(ts), _) => {
                for t in ts {
                    self.bind(t, &Is::Unknown, to);
                }
            }
            (Is::Fn(_, t), _) => self.bind(t, &Is::Unknown, to),
            _ => {}
        }
    }

    /// Goes over the body of `func`, which is given `given` as far as that is
    /// known and holds `held`, and gives what is known of its result.
    fn function(&mut self, func: &'a TFunc, held: Vec<Is>, given: &[Is]) -> Is {
        let n = func.params.len() + func.locals.len();
        let wrong = self.wrong.len();
        let mut f = Frame {
            func,
            vars: vec![Is::Unknown; n],
            set: vec![false; n],
            read: vec![false; n],
            again: false,
            returned: Is::Nothing,
            made: HashMap::new(),
            held,
        };
        for (i, var) in f.vars.iter_mut().enumerate() {
            if changes(func, i) {
                *var = Is::Nothing;
            }
        }
        // (A closure's first parameter is itself.)
        let first = usize::from(func.closure);
        for (i, var) in f.vars.iter_mut().enumerate().take(func.params.len()) {
            let of = i.checked_sub(first).and_then(|i| given.get(i)).cloned();
            *var = self.declared(func, i).or(of).unwrap_or(Is::Unknown);
        }
        for round in 1.. {
            let out = self.branch(&func.body, &mut f);
            let out = self.either(&out, &f.returned);
            if !f.again {
                return out;
            }
            self.wrong.truncate(wrong);
            self.rounds += 1;
            let enough = round >= ROUNDS || self.rounds > ALL_ROUNDS;
            for (i, var) in f.vars.iter_mut().enumerate().skip(func.params.len()) {
                if !changes(func, i) || enough {
                    *var = Is::Unknown;
                }
            }
            f.set.fill(false);
            f.read.fill(false);
            f.again = false;
            f.returned = Is::Nothing;
            f.made.clear();
        }
        Is::Unknown
    }

    /// What the program writes the type of variable `i` as, where it names a
    /// value of JavaScript's.
    fn declared(&self, func: &TFunc, i: usize) -> Option<Is> {
        let (name, span, _) = func.local_names.get(i)?;
        let key = (place(*span), name.clone()?);
        self.variables.get(&key).cloned()
    }

    /// Variable `i` is given `is`.
    fn set(&self, i: usize, is: Is, f: &mut Frame) {
        let Some(was) = f.vars.get(i) else { return };
        let now = if let Some(said) = self.declared(f.func, i) {
            said
        } else if changes(f.func, i) || f.set[i] {
            self.either(was, &is)
        } else {
            is
        };
        f.again |= changes(f.func, i) && f.read[i] && !self.equal(was, &now);
        f.vars[i] = now;
        f.set[i] = true;
    }

    /// The number of the type that `ty` is, and how many type arguments it has.
    fn adt(&self, ty: Ty) -> Option<(usize, usize)> {
        match self.typed.types.kind(ty) {
            TyKind::Adt(a, args) => Some((*a, args.len())),
            _ => None,
        }
    }

    /// The field `i` of the type numbered `a` (of its variant `tag`), as it is
    /// declared.
    fn field(&self, a: usize, tag: Option<i32>, i: usize) -> Is {
        let adt = &self.typed.adts[a];
        if let Some(is) = self.fields.get(&(adt.name.clone(), tag, i)) {
            return is.clone();
        }
        // (`Option` and `Result` are written nowhere.)
        let ty = match (&adt.kind, tag) {
            (AdtKind::Struct { fields }, None) => fields.get(i).map(|f| f.1),
            (AdtKind::Enum { variants }, Some(tag)) => variants
                .get(tag as usize)
                .and_then(|v| v.fields.get(i))
                .copied(),
            _ => None,
        };
        ty.map_or(Is::Unknown, |t| self.of_type(t))
    }

    fn of_type(&self, ty: Ty) -> Is {
        match self.typed.types.kind(ty) {
            TyKind::Param(i) => Is::Param(*i as usize),
            TyKind::Adt(_, args) if !args.is_empty() => {
                Is::With(args.iter().map(|t| self.of_type(*t)).collect())
            }
            _ => Is::Unknown,
        }
    }

    /// Gives the variables of the pattern `pat` what they are of `is`, a value
    /// of type `ty`.
    fn pattern(&self, pat: &TPat, is: &Is, ty: Ty, f: &mut Frame) {
        match pat {
            TPat::Bind(i) => self.set(*i as usize, is.clone(), f),
            TPat::Ctor { tag, fields } => {
                let Some((a, _)) = self.adt(ty) else { return };
                for (i, (pat, ty)) in fields.iter().enumerate() {
                    let of = filled(&self.field(a, *tag, i), args(is));
                    self.pattern(pat, &of, *ty, f);
                }
            }
            _ => {}
        }
    }

    /// What is known of the value of `e`, one of the ways a value comes about.
    fn branch(&mut self, e: &'a TExpr, f: &mut Frame<'a>) -> Is {
        let is = self.value(e, f);
        if matches!(self.typed.types.kind(e.ty), TyKind::Never) {
            Is::Nothing
        } else {
            is
        }
    }

    /// Goes over `es`: what is known of any one of them.
    fn any(&mut self, es: impl IntoIterator<Item = &'a TExpr>, f: &mut Frame<'a>) -> Is {
        let mut out = Is::Nothing;
        for e in es {
            let is = self.branch(e, f);
            out = self.either(&out, &is);
        }
        out
    }

    /// Goes over `e`, and gives what is known of its value.
    fn value(&mut self, e: &'a TExpr, f: &mut Frame<'a>) -> Is {
        match &e.kind {
            TExprKind::Local(i) | TExprKind::Move(i) => {
                let i = *i as usize;
                if let Some(read) = f.read.get_mut(i) {
                    *read = true;
                }
                f.vars.get(i).cloned().unwrap_or(Is::Unknown)
            }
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
                if !changes(f.func, i)
                    && self.declared(f.func, i).is_none()
                    && let Some(made) = made
                {
                    f.made.insert(i, made);
                }
                self.set(i, v, f);
                Is::Unknown
            }
            TExprKind::Block(stmts, last) => {
                for s in stmts {
                    self.value(s, f);
                }
                match last {
                    Some(last) => self.value(last, f),
                    None => Is::Unknown,
                }
            }
            TExprKind::If(cond, yes, no) => {
                self.value(cond, f);
                let ways = [Some(yes), no.as_ref()];
                let out = self.any(ways.into_iter().flatten().map(|w| &**w), f);
                if no.is_some() { out } else { Is::Unknown }
            }
            TExprKind::Return(x) => {
                if let Some(x) = x {
                    let is = self.branch(x, f);
                    f.returned = self.either(&f.returned, &is);
                }
                Is::Nothing
            }
            TExprKind::Load { obj, offset, .. } => {
                let i = (*offset / SLOT) as usize;
                if f.func.closure && matches!(obj.kind, TExprKind::Local(0)) {
                    let first = (crate::typeck::CLOSURE_ENV / SLOT) as usize;
                    let held = i.checked_sub(first).and_then(|i| f.held.get(i));
                    return held.cloned().unwrap_or(Is::Unknown);
                }
                let of = self.value(obj, f);
                match self.adt(obj.ty) {
                    Some((a, _)) if matches!(self.typed.adts[a].kind, AdtKind::Struct { .. }) => {
                        filled(&self.field(a, None, i), args(&of))
                    }
                    _ => Is::Unknown,
                }
            }
            TExprKind::Alloc { tag, fields, .. } => {
                let Some((a, n)) = self.adt(e.ty) else {
                    self.any(fields, f);
                    return Is::Unknown;
                };
                let mut of = vec![Is::Nothing; n];
                for (i, x) in fields.iter().enumerate() {
                    let is = self.value(x, f);
                    self.bind(&self.field(a, *tag, i), &is, &mut of);
                }
                Is::With(of)
            }
            TExprKind::List { items, .. } => Is::With(vec![self.any(items, f)]),
            TExprKind::ArrayOp(op, xs, _) => match (op, xs.as_slice()) {
                (ArrayOp::New, [n, xs @ ..]) => {
                    self.value(n, f);
                    Is::With(vec![self.any(xs, f)])
                }
                (ArrayOp::Get(_) | ArrayOp::Take | ArrayOp::TakeAt(_), [a, i]) => {
                    let of = self.value(a, f);
                    self.value(i, f);
                    args(&of).first().cloned().unwrap_or(Is::Unknown)
                }
                (ArrayOp::Set(_) | ArrayOp::Push(_), [a, more @ ..]) => {
                    let of = self.value(a, f);
                    let mut is = Is::Unknown;
                    for x in more {
                        is = self.value(x, f);
                    }
                    self.either(&of, &Is::With(vec![is]))
                }
                (ArrayOp::Pop, [a]) => self.value(a, f),
                _ => {
                    self.any(xs, f);
                    Is::Unknown
                }
            },
            TExprKind::Match {
                scrut, arms, local, ..
            } => {
                let of = self.value(scrut, f);
                self.set(*local as usize, of.clone(), f);
                let mut out = Is::Nothing;
                for a in arms {
                    self.pattern(&a.pat, &of, scrut.ty, f);
                    if let Some(g) = &a.guard {
                        self.value(g, f);
                    }
                    let is = self.branch(&a.body, f);
                    out = self.either(&out, &is);
                }
                out
            }
            TExprKind::MakeClosure { .. } => self.closure(e, &[], f),
            TExprKind::CallClosure { callee, args, .. } => {
                let of = self.value(callee, f);
                self.any(args, f);
                match of {
                    Is::Fn(_, gives) => *gives,
                    _ => Is::Unknown,
                }
            }
            TExprKind::Call(Callee::Func(i), args) => {
                let func = &self.typed.funcs[*i];
                if func.package == crate::js::PACKAGE {
                    return self.js(&func.name, args, e.span, f);
                }
                self.call(func, args, f)
            }
            _ => {
                let mut inside = Vec::new();
                crate::typeck::for_each_child_ref(e, &mut |c| inside.push(c));
                for c in inside {
                    self.value(c, f);
                }
                Is::Unknown
            }
        }
    }

    /// Goes over the closure `e` makes, given `given` when it is called.
    fn closure(&mut self, e: &'a TExpr, given: &[Is], f: &mut Frame<'a>) -> Is {
        let TExprKind::MakeClosure { func, captures, .. } = &e.kind else {
            return self.value(e, f);
        };
        let held = captures.iter().map(|c| self.value(c, f)).collect();
        let gives = self.function(&self.typed.funcs[*func], held, given);
        let takes = self.typed.funcs[*func].params.len().saturating_sub(1);
        Is::Fn(vec![Is::Unknown; takes], Box::new(gives))
    }

    /// A call of the program's own `func`, or of one of Ayu's: what is known of
    /// its arguments says what its type parameters are, and those what the
    /// closures it is given get (`markers.map(fn(m) { m.getLatLng() })`).
    fn call(&mut self, func: &'a TFunc, args: &'a [TExpr], f: &mut Frame<'a>) -> Is {
        let name = plain_name(&func.name).to_string();
        let key = (func.prelude, place(func.span), name);
        let Some(sig) = self.sigs.get(&key).cloned() else {
            self.any(args, f);
            return Is::Unknown;
        };
        let mut of = vec![Is::Nothing; sig.generics];
        let is_closure = |a: &TExpr| matches!(a.kind, TExprKind::MakeClosure { .. });
        for (a, t) in args.iter().zip(&sig.params) {
            if !is_closure(a) {
                let is = self.value(a, f);
                self.bind(t, &is, &mut of);
            }
        }
        let closures: Vec<_> = args
            .iter()
            .zip(&sig.params)
            .filter(|(a, _)| is_closure(a))
            .collect();
        let takes = |of: &[Is]| -> Vec<Vec<Is>> {
            closures
                .iter()
                .map(|(_, t)| match t {
                    Is::Fn(takes, _) => takes.iter().map(|t| filled(t, of)).collect(),
                    _ => Vec::new(),
                })
                .collect()
        };
        let wrong = self.wrong.len();
        for round in 1.. {
            let given = takes(&of);
            let mut now = of.clone();
            for ((a, t), given) in closures.iter().zip(&given) {
                let is = self.closure(a, given, f);
                self.bind(t, &is, &mut now);
            }
            // (What one gives may be what it gets next: `fold`.)
            let same = takes(&now)
                .iter()
                .flatten()
                .zip(given.iter().flatten())
                .all(|(a, b)| self.equal(a, b));
            of = now;
            if same {
                break;
            }
            self.wrong.truncate(wrong);
            self.rounds += 1;
            if round >= ROUNDS || self.rounds > ALL_ROUNDS {
                of.fill(Is::Unknown);
                for (a, _) in &closures {
                    self.closure(a, &[], f);
                }
                break;
            }
        }
        filled(&sig.ret, &of)
    }

    /// The type of `is`, where it is a value of JavaScript's that is known.
    fn known(&self, is: Is) -> Option<Known> {
        match is {
            Is::Js(l, of) => Some((l, self.libraries[l].types.one(of))),
            _ => None,
        }
    }

    /// A call of `std/js`'s function `name`.
    fn js(&mut self, name: &str, args: &'a [TExpr], at: Span, f: &mut Frame<'a>) -> Is {
        let wrong = self.wrong.len();
        match self.js_known(name, args, at, f) {
            Some((l, v)) => Is::Js(l, vec![v]),
            // (What is wrong stays so: as a value of which nothing is known,
            // it would be what hides it, in a body gone over again.)
            None if self.wrong.len() > wrong => Is::Nothing,
            None => Is::Unknown,
        }
    }

    fn js_known(
        &mut self,
        name: &str,
        args: &'a [TExpr],
        at: Span,
        f: &mut Frame<'a>,
    ) -> Option<Known> {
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
                let v = self.known(v);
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
                let v = self.known(v);
                let given = self.arguments(args, f);
                let name = text(name)?;
                let method = v.and_then(|(l, v)| Some((l, self.member(l, &v, name, at)?)));
                self.called(method, given, false, name, at)
            }
            ("std/js.made", [v, args, _]) => {
                let v = self.value(v, f);
                let v = self.known(v);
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

/// Whether variable `i` may be given a value several times.
fn changes(func: &TFunc, i: usize) -> bool {
    func.local_names.get(i).is_some_and(|l| l.2)
}

/// `array_map` of `array_map[Int, String]`.
fn plain_name(name: &str) -> &str {
    name.split_once('[').map_or(name, |n| n.0)
}

/// `t`, a declaration's, with `of` for its type parameters.
fn filled(t: &Is, of: &[Is]) -> Is {
    let all = |ts: &[Is]| ts.iter().map(|t| filled(t, of)).collect();
    match t {
        Is::Param(i) => of.get(*i).cloned().unwrap_or(Is::Unknown),
        Is::With(ts) => Is::With(all(ts)),
        Is::Fn(ts, t) => Is::Fn(all(ts), Box::new(filled(t, of))),
        _ => t.clone(),
    }
}

/// The type arguments of the value `is`.
fn args(is: &Is) -> &[Is] {
    match is {
        Is::With(of) => of,
        _ => &[],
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
