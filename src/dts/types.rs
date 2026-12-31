//! What a type has: its members, by name, and whether a value fits it. What
//! is not understood is `Dunno`, never an error.
use super::read::*;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::error::Span;

#[derive(Debug, Clone)]
pub struct V {
    pub ty: T,
    pub env: Rc<Env>,
}

#[derive(Debug, Default)]
pub struct Env {
    scope: usize,
    vars: Vec<(String, V)>,
    this: Option<V>,
}

type Decls = Vec<(Rc<Decl>, usize)>;

/// A type, as far as it has to be worked out to see what it is.
#[derive(Clone, Debug)]
enum N {
    Dunno,
    Prim(&'static str),
    Str(String),
    Num(String),
    Bool(bool),
    Array(V),
    Tuple(Vec<V>),
    Union(Vec<V>),
    Inter(Vec<V>),
    Body(Rc<Body>, Rc<Env>),
    Inst(String, Decls, Rc<Env>),
    Value(String, Decls),
    Module(usize),
    Fn(Rc<Sig>, Rc<Env>),
    Mapped(String, V, V),
    Keyof(V),
}

pub enum Look {
    Yes(Vec<V>),
    No,
    Dunno,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tri {
    Yes,
    No,
    Dunno,
}

#[derive(Debug, Clone)]
pub enum Given {
    Unknown,
    Str(Option<String>),
    Num,
    Bool,
    Fn,
    Obj(Vec<(String, Span, Arg)>),
    Arr(Vec<Arg>),
    /// A value of JavaScript's, whose type is not compared.
    Typed,
}

/// What a program gives JavaScript, and where it is written.
#[derive(Debug, Clone)]
pub struct Arg {
    pub given: Given,
    pub span: Span,
}

/// What is wrong, and where.
pub type Wrong = Vec<(Span, String)>;

pub struct Types {
    pub scopes: Vec<Scope>,
    files: HashMap<PathBuf, usize>,
    dirs: HashMap<usize, PathBuf>,
    fuel: Cell<usize>,
    /// What was not read: the file and the line.
    pub missed: Vec<(PathBuf, usize)>,
}

enum Found {
    Decls(Decls),
    Module(usize),
    /// Of a module that is not there.
    Elsewhere,
    No,
}

const DEEP: usize = 60;
const FUEL: usize = 200_000;
/// What every value has, and an object's type does not say.
const OF_OBJECT: [&str; 6] = [
    "toString",
    "valueOf",
    "hasOwnProperty",
    "constructor",
    "toLocaleString",
    "isPrototypeOf",
];
/// The other methods of an array (ECMAScript 2026).
const OF_ARRAY: [&str; 31] = [
    "concat",
    "copyWithin",
    "entries",
    "every",
    "fill",
    "filter",
    "findIndex",
    "findLastIndex",
    "flat",
    "flatMap",
    "forEach",
    "includes",
    "indexOf",
    "join",
    "keys",
    "lastIndexOf",
    "map",
    "push",
    "reduce",
    "reduceRight",
    "reverse",
    "slice",
    "some",
    "sort",
    "splice",
    "toReversed",
    "toSorted",
    "toSpliced",
    "unshift",
    "values",
    "with",
];
const OF_FUNCTION: [&str; 6] = ["call", "apply", "bind", "name", "length", "prototype"];

impl Types {
    /// The definitions in the file `path` and those it names beside it; and
    /// the module it is.
    pub fn load(path: &Path) -> Result<(Types, usize), String> {
        let mut t = Types {
            scopes: Vec::new(),
            files: HashMap::new(),
            dirs: HashMap::new(),
            fuel: Cell::new(0),
            missed: Vec::new(),
        };
        let m = t.file(path)?;
        t.add_up();
        Ok((t, m))
    }

    fn file(&mut self, path: &Path) -> Result<usize, String> {
        if let Some(m) = self.files.get(path) {
            return Ok(*m);
        }
        let src = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let (m, missed) = read(&src, &mut self.scopes);
        self.missed
            .extend(missed.into_iter().map(|line| (path.to_path_buf(), line)));
        self.files.insert(path.into(), m);
        let dir = path.parent().unwrap_or(Path::new("")).to_path_buf();
        for s in m..self.scopes.len() {
            self.dirs.insert(s, dir.clone());
        }
        let mut next: Vec<String> = Vec::new();
        for s in &self.scopes[m..] {
            next.extend(s.imports.values().map(|i| i.0.clone()));
            next.extend(s.exports.values().filter_map(|e| e.0.clone()));
            next.extend(s.stars.iter().chain(&s.loads).cloned());
            next.extend(s.adds.iter().map(|a| a.0.clone()));
        }
        for n in next {
            if let Some(p) = Self::beside(&dir, &n) {
                // (One that is not read is as one that is not there.)
                let _ = self.file(&p);
            }
        }
        Ok(m)
    }

    /// What each `declare module "./x"` adds goes where `x` has it from.
    fn add_up(&mut self) {
        let mut found = Vec::new();
        for (s, sc) in self.scopes.iter().enumerate() {
            for (of, inner) in &sc.adds {
                let Some(m) = self.module(s, of) else {
                    continue;
                };
                for (n, ds) in &self.scopes[*inner].decls {
                    if let Found::Decls(to) = self.exported(m, n, &mut HashSet::new())
                        && let Some((_, to)) = to.first()
                    {
                        found.push((
                            *to,
                            n.clone(),
                            ds.iter().map(|d| (d.clone(), *inner)).collect::<Vec<_>>(),
                        ));
                    }
                }
            }
        }
        for (to, n, ds) in found {
            self.scopes[to].added.entry(n).or_default().extend(ds);
        }
    }

    /// What `scope` itself declares as `name`.
    fn own(&self, scope: usize, name: &str) -> Option<Decls> {
        let sc = &self.scopes[scope];
        let mut all: Decls = sc
            .decls
            .get(name)?
            .iter()
            .map(|d| (d.clone(), scope))
            .collect();
        all.extend(sc.added.get(name).into_iter().flatten().cloned());
        Some(all)
    }

    fn beside(dir: &Path, name: &str) -> Option<PathBuf> {
        if !name.starts_with('.') {
            return None;
        }
        let mut p = dir.to_path_buf();
        for s in name.split('/') {
            match s {
                "." | "" => {}
                ".." => drop(p.pop()),
                s => p.push(s),
            }
        }
        let text = p.to_string_lossy().to_string();
        let stem = text
            .strip_suffix(".js")
            .or(text.strip_suffix(".mjs"))
            .unwrap_or(&text);
        [
            format!("{stem}.d.ts"),
            format!("{stem}.d.mts"),
            format!("{text}.d.ts"),
            format!("{text}/index.d.ts"),
            text.clone(),
        ]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
    }

    fn module(&self, from: usize, name: &str) -> Option<usize> {
        let p = Self::beside(self.dirs.get(&from)?, name)?;
        self.files.get(&p).copied()
    }

    // --- Names ---

    /// `name` as seen in `scope`.
    fn find(&self, scope: usize, name: &str) -> Found {
        let (mut at, mut partial) = (Some(scope), false);
        while let Some(s) = at {
            let sc = &self.scopes[s];
            partial |= sc.partial;
            if let Some(ds) = self.own(s, name) {
                return Found::Decls(ds);
            }
            if let Some((from, of)) = sc.imports.get(name) {
                return self.of_module(s, from, of.as_deref(), &mut HashSet::new());
            }
            at = sc.parent;
        }
        if partial { Found::Elsewhere } else { Found::No }
    }

    fn of_module(
        &self,
        s: usize,
        from: &str,
        of: Option<&str>,
        seen: &mut HashSet<(usize, String)>,
    ) -> Found {
        match (self.module(s, from), of) {
            (None, _) => Found::Elsewhere,
            (Some(m), None) => Found::Module(m),
            (Some(m), Some(of)) => match self.exported(m, of, seen) {
                Found::No => Found::Elsewhere,
                f => f,
            },
        }
    }

    /// `name` as the module or namespace `m` gives it.
    fn exported(&self, m: usize, name: &str, seen: &mut HashSet<(usize, String)>) -> Found {
        if !seen.insert((m, name.into())) {
            return Found::No;
        }
        let sc = &self.scopes[m];
        if let Some((from, of)) = sc.exports.get(name) {
            return match (from, of) {
                (Some(from), of) => self.of_module(m, from, of.as_deref(), seen),
                (None, Some(of)) if of != name || !sc.decls.contains_key(of) => self.find(m, of),
                _ => self.own(m, name).map_or(Found::No, Found::Decls),
            };
        }
        if let Some(ds) = self.own(m, name) {
            return Found::Decls(ds);
        }
        // `export = L`: `L` itself is the default, and what is in it as a
        // namespace has its names.
        if let (Some((_, Some(whole))), "default") = (sc.exports.get("export="), name) {
            return self.find(m, whole);
        }
        if let Some((_, Some(whole))) = sc.exports.get("export=")
            && let Found::Decls(ds) = self.find(m, whole)
        {
            for (d, _) in &ds {
                if let Decl::Namespace(inner) = &**d
                    && let f @ Found::Decls(_) = self.exported(*inner, name, seen)
                {
                    return f;
                }
            }
        }
        let mut elsewhere = sc.partial;
        for from in &sc.stars {
            match self.of_module(m, from, Some(name), seen) {
                // (Not there, or a module that is not read.)
                Found::Elsewhere => elsewhere |= self.module(m, from).is_none(),
                f => return f,
            }
        }
        if elsewhere {
            Found::Elsewhere
        } else {
            Found::No
        }
    }

    fn all_exported(&self, m: usize, out: &mut HashSet<String>, seen: &mut HashSet<usize>) {
        if !seen.insert(m) {
            return;
        }
        let sc = &self.scopes[m];
        out.extend(sc.decls.keys().chain(sc.exports.keys()).cloned());
        for from in &sc.stars {
            if let Some(next) = self.module(m, from) {
                self.all_exported(next, out, seen);
            }
        }
    }

    // --- Types ---

    fn with(&self, ty: &T, env: &Rc<Env>) -> V {
        V {
            ty: ty.clone(),
            env: env.clone(),
        }
    }

    fn plain(&self, ty: Ty) -> V {
        V {
            ty: Rc::new(ty),
            env: Rc::default(),
        }
    }

    pub fn whole(&self, m: usize) -> V {
        self.plain(Ty::Module(m))
    }

    fn bind(&self, scope: usize, tparams: &[TParam], args: &[V], this: Option<V>) -> Rc<Env> {
        let mut env = Rc::new(Env {
            scope,
            vars: Vec::new(),
            this,
        });
        for (i, p) in tparams.iter().enumerate() {
            let v = match (args.get(i), &p.default, &p.bound) {
                (Some(a), _, _) => a.clone(),
                (_, Some(d), _) => self.with(d, &env),
                (_, _, Some(b)) => self.with(b, &env),
                _ => self.plain(Ty::Unread),
            };
            env = self.and(&env, &p.name, v);
        }
        env
    }

    /// The type parameters of what is called, as wide as they may be: they
    /// are not worked out from the arguments.
    fn widest(&self, env: &Rc<Env>, tparams: &[TParam]) -> Rc<Env> {
        let mut env = env.clone();
        for p in tparams {
            if env.vars.iter().any(|(n, _)| *n == p.name) {
                continue;
            }
            let v = p
                .bound
                .as_ref()
                .map_or(self.plain(Ty::Unread), |b| self.with(b, &env));
            env = self.and(&env, &p.name, v);
        }
        env
    }

    fn and(&self, env: &Rc<Env>, name: &str, v: V) -> Rc<Env> {
        let mut vars = env.vars.clone();
        vars.push((name.into(), v));
        Rc::new(Env {
            scope: env.scope,
            vars,
            this: env.this.clone(),
        })
    }

    fn norm(&self, v: &V, deep: usize) -> N {
        self.fuel.set(self.fuel.get() + 1);
        if deep > DEEP || self.fuel.get() > FUEL {
            return N::Dunno;
        }
        let env = &v.env;
        let sub = |t: &T| self.with(t, env);
        match &*v.ty {
            Ty::Prim("any") | Ty::Unread | Ty::Infer(_) => N::Dunno,
            Ty::Prim("this") => env
                .this
                .as_ref()
                .map_or(N::Dunno, |t| self.norm(t, deep + 1)),
            Ty::Prim(p) => N::Prim(p),
            Ty::Str(s) => N::Str(s.clone()),
            Ty::Num(s) => N::Num(s.clone()),
            Ty::Bool(b) => N::Bool(*b),
            Ty::Array(t) => N::Array(sub(t)),
            Ty::Tuple(ts) => N::Tuple(ts.iter().map(sub).collect()),
            Ty::Union(ts) => N::Union(ts.iter().map(sub).collect()),
            // (`T & unknown` is `T`; what was not understood is not `unknown`.)
            Ty::Inter(ts) => {
                let mut ts: Vec<V> = ts
                    .iter()
                    .map(sub)
                    .filter(|t| !self.is_unknown(t, deep + 1))
                    .collect();
                if ts.len() == 1 {
                    self.norm(&ts.remove(0), deep + 1)
                } else {
                    N::Inter(ts)
                }
            }
            Ty::Object(b) => N::Body(b.clone(), env.clone()),
            Ty::Fn(s) => N::Fn(s.clone(), env.clone()),
            Ty::Keyof(t) => N::Keyof(sub(t)),
            Ty::Value(n, ds) => N::Value(n.clone(), ds.clone()),
            Ty::Module(m) => N::Module(*m),
            Ty::Inst(n, ds) => N::Inst(n.clone(), ds.clone(), env.clone()),
            Ty::Mapped {
                param,
                over,
                value,
                renamed,
            } => {
                if *renamed {
                    N::Dunno
                } else {
                    let mapped = N::Mapped(param.clone(), sub(over), sub(value));
                    // Over the names of a type `T` it is of `T`'s own kind: a
                    // text's is the text, an array's is of its elements, a
                    // union's is of each.
                    let Ty::Keyof(of) = &**over else {
                        return mapped;
                    };
                    match self.norm(&sub(of), deep + 1) {
                        n @ (N::Prim(_) | N::Str(_) | N::Num(_) | N::Bool(_))
                            if !matches!(n, N::Prim("object")) =>
                        {
                            n
                        }
                        N::Dunno | N::Fn(..) => N::Dunno,
                        N::Array(_) | N::Tuple(_) => {
                            let each = self.plain(Ty::Prim("number"));
                            N::Array(self.with(value, &self.and(env, param, each)))
                        }
                        N::Union(xs) => match &**of {
                            Ty::Ref(path, _) if path.len() == 1 => {
                                let each = |x| V {
                                    ty: v.ty.clone(),
                                    env: self.and(env, &path[0], x),
                                };
                                N::Union(xs.into_iter().map(each).collect())
                            }
                            _ => N::Dunno,
                        },
                        _ => mapped,
                    }
                }
            }
            Ty::TypeOf(path) => match self.path(env.scope, path) {
                Found::Decls(ds) => self.value(&path[path.len() - 1], &ds, deep),
                Found::Module(m) => N::Module(m),
                _ => N::Dunno,
            },
            Ty::Index(t, k) => self.index(&sub(t), &sub(k), deep + 1),
            Ty::Cond(..) => self.cond(v, deep + 1),
            Ty::Export(name) => {
                let found = self.exported(env.scope, name, &mut HashSet::new());
                self.reference(name, found, &[], deep)
            }
            Ty::Ref(path, args) => {
                if let [n] = &path[..]
                    && let Some((_, x)) = env.vars.iter().rev().find(|(m, _)| m == n)
                {
                    return self.norm(x, deep + 1);
                }
                let args: Vec<V> = args.iter().map(sub).collect();
                match self.path(env.scope, path) {
                    Found::No if path.len() == 1 => self.builtin(&path[0], &args, deep),
                    found => self.reference(&path[path.len() - 1], found, &args, deep),
                }
            }
        }
    }

    /// The type that `name[args]` is, where `found` is what it names.
    fn reference(&self, name: &str, found: Found, args: &[V], deep: usize) -> N {
        let Found::Decls(ds) = found else {
            return N::Dunno;
        };
        for (d, s) in &ds {
            match &**d {
                Decl::Alias(ps, t) => {
                    return self.norm(&self.with(t, &self.bind(*s, ps, args, None)), deep + 1);
                }
                Decl::Enum(_) => return N::Dunno,
                _ => {}
            }
        }
        let ds: Decls = ds
            .into_iter()
            .filter(|(d, _)| matches!(&**d, Decl::Class { .. }))
            .collect();
        let Some((d, s)) = ds.first() else {
            return N::Dunno;
        };
        let Decl::Class { tparams, .. } = &**d else {
            return N::Dunno;
        };
        let env = self.bind(*s, tparams, args, None);
        N::Inst(name.into(), ds, env)
    }

    /// Whether `v` is `unknown` itself. (A union with it is one too, but the
    /// union may be of what a type parameter that is not worked out could be.)
    fn is_unknown(&self, v: &V, deep: usize) -> bool {
        matches!(self.norm(v, deep + 1), N::Prim("unknown"))
    }

    fn path(&self, scope: usize, path: &[String]) -> Found {
        let mut at = self.find(scope, &path[0]);
        for n in &path[1..] {
            let m = match &at {
                Found::Module(m) => Some(*m),
                Found::Decls(ds) => ds.iter().find_map(|(d, _)| match &**d {
                    Decl::Namespace(m) => Some(*m),
                    _ => None,
                }),
                _ => None,
            };
            let Some(m) = m else { return Found::Elsewhere };
            at = self.exported(m, n, &mut HashSet::new());
        }
        at
    }

    fn value(&self, name: &str, ds: &Decls, deep: usize) -> N {
        for (d, s) in ds {
            if let Decl::Const(t) = &**d {
                return self.norm(&self.with(t, &self.bind(*s, &[], &[], None)), deep + 1);
            }
        }
        N::Value(name.into(), ds.clone())
    }

    /// The types of JavaScript's own that have to be known.
    fn builtin(&self, name: &str, args: &[V], deep: usize) -> N {
        let first = args.first();
        match (name, first) {
            ("Array" | "ReadonlyArray", Some(t)) => N::Array(t.clone()),
            ("Array" | "ReadonlyArray", None) => N::Array(self.plain(Ty::Unread)),
            // (What is left out of a type is not told from the rest.)
            (
                "Partial" | "Required" | "Readonly" | "NonNullable" | "NoInfer" | "Exclude"
                | "Extract" | "Omit",
                Some(t),
            ) => self.norm(t, deep + 1),
            ("Record", Some(k)) if args.len() == 2 => {
                N::Mapped("?".into(), k.clone(), args[1].clone())
            }
            ("Pick", Some(t)) if args.len() == 2 => {
                let env = Rc::new(Env {
                    scope: 0,
                    vars: vec![("?t".into(), t.clone())],
                    this: None,
                });
                let r = |n: &str| Rc::new(Ty::Ref(vec![n.into()], Vec::new()));
                N::Mapped(
                    "?p".into(),
                    args[1].clone(),
                    V {
                        ty: Rc::new(Ty::Index(r("?t"), r("?p"))),
                        env,
                    },
                )
            }
            ("Function", _) => N::Prim("function"),
            ("String", _) => N::Prim("string"),
            ("Number", _) => N::Prim("number"),
            ("Boolean", _) => N::Prim("boolean"),
            _ => N::Dunno,
        }
    }

    fn index(&self, t: &V, k: &V, deep: usize) -> N {
        let all = |vs: Vec<V>| {
            if vs.len() == 1 {
                self.norm(&vs[0], deep + 1)
            } else {
                N::Union(vs)
            }
        };
        match self.norm(k, deep + 1) {
            N::Str(n) | N::Num(n) => match self.look(t, &n, t, deep + 1) {
                Look::Yes(vs) => all(vs),
                _ => N::Dunno,
            },
            N::Union(ks) => {
                let mut out = Vec::new();
                for k in ks {
                    match self.index(t, &k, deep + 1) {
                        N::Dunno => return N::Dunno,
                        N::Prim("never") => {}
                        _ => out.push(V {
                            ty: Rc::new(Ty::Index(self.held("?t"), self.held("?k"))),
                            env: self.pair(t, &k),
                        }),
                    }
                }
                all(out)
            }
            N::Keyof(of) => {
                let mut names = HashSet::new();
                if !self.names(&of, &mut names, deep + 1) {
                    return N::Dunno;
                }
                let mut out = Vec::new();
                for n in names {
                    if let Look::Yes(vs) = self.look(t, &n, t, deep + 1) {
                        out.extend(vs);
                    }
                }
                all(out)
            }
            N::Prim("number") => match self.norm(t, deep + 1) {
                N::Array(x) => self.norm(&x, deep + 1),
                N::Tuple(xs) => all(xs),
                _ => N::Dunno,
            },
            _ => N::Dunno,
        }
    }

    fn held(&self, n: &str) -> T {
        Rc::new(Ty::Ref(vec![n.into()], Vec::new()))
    }

    fn pair(&self, t: &V, k: &V) -> Rc<Env> {
        Rc::new(Env {
            scope: 0,
            vars: vec![("?t".into(), t.clone()), ("?k".into(), k.clone())],
            this: None,
        })
    }

    fn cond(&self, v: &V, deep: usize) -> N {
        let Ty::Cond(t, of, yes, no) = &*v.ty else {
            return N::Dunno;
        };
        let env = &v.env;
        // Of each of a union's, where it is asked of a type parameter.
        if let Ty::Ref(p, a) = &**t
            && let ([p], []) = (&p[..], &a[..])
            && let Some((_, x)) = env.vars.iter().rev().find(|(n, _)| n == p)
            && let N::Union(xs) = self.norm(x, deep + 1)
        {
            return N::Union(
                xs.into_iter()
                    .map(|x| V {
                        ty: v.ty.clone(),
                        env: self.and(env, p, x),
                    })
                    .collect(),
            );
        }
        let mut bound = Vec::new();
        let is = self.extends(
            &self.with(t, env),
            &self.with(of, env),
            &mut bound,
            deep + 1,
        );
        let mut inner = env.clone();
        for (n, x) in bound {
            inner = self.and(&inner, &n, x);
        }
        match is {
            Tri::Yes => self.norm(&self.with(yes, &inner), deep + 1),
            Tri::No => self.norm(&self.with(no, env), deep + 1),
            Tri::Dunno => N::Union(vec![self.with(yes, &inner), self.with(no, env)]),
        }
    }

    fn extends(&self, a: &V, b: &V, bound: &mut Vec<(String, V)>, deep: usize) -> Tri {
        if let Ty::Infer(n) = &*b.ty {
            bound.push((n.clone(), a.clone()));
            return Tri::Yes;
        }
        if matches!(&*b.ty, Ty::Prim("any" | "unknown")) {
            return Tri::Yes;
        }
        let (na, nb) = (self.norm(a, deep + 1), self.norm(b, deep + 1));
        let is_object = |n: &N| {
            matches!(
                n,
                N::Body(..)
                    | N::Inst(..)
                    | N::Array(_)
                    | N::Tuple(_)
                    | N::Fn(..)
                    | N::Mapped(..)
                    | N::Value(..)
            )
        };
        let yes = |x: bool| if x { Tri::Yes } else { Tri::No };
        match (&na, &nb) {
            (N::Dunno, N::Array(x)) => {
                self.extends(&self.plain(Ty::Unread), x, bound, deep + 1);
                Tri::Dunno
            }
            (N::Dunno | N::Prim("unknown"), _) | (_, N::Dunno) => Tri::Dunno,
            (N::Prim("never"), _) => Tri::Yes,
            (N::Array(x), N::Array(y)) => self.extends(x, y, bound, deep + 1),
            (N::Tuple(xs), N::Tuple(ys)) if xs.len() == ys.len() => {
                let all: Vec<Tri> = xs
                    .iter()
                    .zip(ys)
                    .map(|(x, y)| self.extends(x, y, bound, deep + 1))
                    .collect();
                if all.contains(&Tri::No) {
                    Tri::No
                } else if all.contains(&Tri::Dunno) {
                    Tri::Dunno
                } else {
                    Tri::Yes
                }
            }
            (N::Tuple(xs), N::Array(y)) => match xs.first() {
                Some(x) => self.extends(x, y, bound, deep + 1),
                None => Tri::Yes,
            },
            (N::Union(xs), _) => {
                let mut all = xs
                    .iter()
                    .map(|x| self.extends(x, b, &mut Vec::new(), deep + 1));
                let first = all.next().unwrap_or(Tri::Yes);
                if all.all(|x| x == first) {
                    first
                } else {
                    Tri::Dunno
                }
            }
            (_, N::Union(ys)) => {
                let all: Vec<Tri> = ys
                    .iter()
                    .map(|y| self.extends(a, y, bound, deep + 1))
                    .collect();
                if all.contains(&Tri::Yes) {
                    Tri::Yes
                } else if all.contains(&Tri::Dunno) {
                    Tri::Dunno
                } else {
                    Tri::No
                }
            }
            (N::Inter(xs), _) => {
                // (Of objects: a function or an array only if one of them is.)
                let all: Vec<Tri> = xs
                    .iter()
                    .map(|x| self.extends(x, b, bound, deep + 1))
                    .collect();
                if all.contains(&Tri::Yes) {
                    Tri::Yes
                } else if all.iter().all(|x| *x == Tri::No)
                    && matches!(nb, N::Array(_) | N::Prim(_))
                {
                    Tri::No
                } else {
                    Tri::Dunno
                }
            }
            (N::Fn(..) | N::Value(..), N::Prim("function")) => Tri::Yes,
            (N::Body(b, _), N::Prim("function")) => yes(!b.calls.is_empty() || !b.news.is_empty()),
            (_, N::Prim("function")) => Tri::No,
            (_, N::Prim("object")) => yes(is_object(&na)),
            (N::Prim(x), N::Prim(y)) => yes(x == y),
            (N::Str(x), N::Str(y)) | (N::Num(x), N::Num(y)) => yes(x == y),
            (N::Str(_), N::Prim(p)) => yes(*p == "string"),
            (N::Num(_), N::Prim(p)) => yes(*p == "number"),
            (N::Bool(x), N::Bool(y)) => yes(x == y),
            (N::Bool(_), N::Prim(p)) => yes(*p == "boolean"),
            (N::Prim("string" | "number" | "boolean"), N::Str(_) | N::Num(_) | N::Bool(_)) => {
                Tri::Dunno
            }
            (_, N::Prim(_)) if is_object(&na) => Tri::No,
            (
                N::Body(..)
                | N::Inst(..)
                | N::Mapped(..)
                | N::Prim(_)
                | N::Str(_)
                | N::Num(_)
                | N::Bool(_),
                N::Array(_) | N::Tuple(_),
            ) => Tri::No,
            _ => Tri::Dunno,
        }
    }

    /// Whether `name` is one of the names `k`.
    fn among(&self, name: &str, k: &V, deep: usize) -> Tri {
        match self.norm(k, deep + 1) {
            N::Str(s) | N::Num(s) => {
                if s == name {
                    Tri::Yes
                } else {
                    Tri::No
                }
            }
            N::Prim("string") => Tri::Yes,
            N::Prim("number") => {
                if name.parse::<f64>().is_ok() {
                    Tri::Yes
                } else {
                    Tri::No
                }
            }
            N::Prim(_) => Tri::No,
            N::Union(ks) => {
                let all: Vec<Tri> = ks.iter().map(|k| self.among(name, k, deep + 1)).collect();
                if all.contains(&Tri::Yes) {
                    Tri::Yes
                } else if all.contains(&Tri::Dunno) {
                    Tri::Dunno
                } else {
                    Tri::No
                }
            }
            N::Keyof(t) => match self.look(&t, name, &t, deep + 1) {
                Look::Yes(_) => Tri::Yes,
                Look::No => Tri::No,
                Look::Dunno => Tri::Dunno,
            },
            _ => Tri::Dunno,
        }
    }

    /// `name` of a value of type `v`, which is `this` in what is found.
    fn look(&self, v: &V, name: &str, this: &V, deep: usize) -> Look {
        let of_body = |props: &[(String, T)], env: &Rc<Env>| -> Vec<V> {
            let env = Rc::new(Env {
                scope: env.scope,
                vars: env.vars.clone(),
                this: Some(this.clone()),
            });
            props
                .iter()
                .filter(|p| p.0 == name)
                .map(|p| self.with(&p.1, &env))
                .collect()
        };
        let of_index = |b: &Body, env: &Rc<Env>| -> Option<V> {
            let (k, x) = b.index.as_ref()?;
            (self.among(name, &self.with(k, env), deep + 1) != Tri::No).then(|| self.with(x, env))
        };
        let or_object = || {
            if OF_OBJECT.contains(&name) {
                Look::Dunno
            } else {
                Look::No
            }
        };
        match self.norm(v, deep + 1) {
            N::Dunno | N::Keyof(_) => Look::Dunno,
            // (JavaScript's own names are not listed here.)
            N::Prim("undefined" | "null" | "void" | "never") => Look::No,
            N::Prim(_) | N::Str(_) | N::Num(_) | N::Bool(_) => Look::Dunno,
            N::Array(x) => self.of_array(x, name),
            N::Tuple(xs) => match name.parse::<usize>().ok().and_then(|i| xs.get(i)) {
                Some(x) => Look::Yes(vec![x.clone()]),
                None => Look::Dunno,
            },
            N::Fn(..) => {
                if OF_FUNCTION.contains(&name) {
                    Look::Dunno
                } else {
                    or_object()
                }
            }
            N::Union(xs) => self.any(xs.iter().map(|x| self.look(x, name, x, deep + 1))),
            N::Inter(xs) => self.any(xs.iter().map(|x| self.look(x, name, this, deep + 1))),
            N::Body(b, env) => {
                let found = of_body(&b.props, &env);
                if !found.is_empty() {
                    return Look::Yes(found);
                }
                match of_index(&b, &env) {
                    Some(x) => Look::Yes(vec![x]),
                    None if !b.calls.is_empty() && OF_FUNCTION.contains(&name) => Look::Dunno,
                    None => or_object(),
                }
            }
            N::Mapped(param, over, value) => match self.among(name, &over, deep + 1) {
                Tri::No => or_object(),
                Tri::Dunno => Look::Dunno,
                Tri::Yes => {
                    let env = self.and(&value.env, &param, self.plain(Ty::Str(name.into())));
                    Look::Yes(vec![V {
                        ty: value.ty.clone(),
                        env,
                    }])
                }
            },
            N::Inst(_, ds, env) => {
                let (mut found, mut index, mut dunno) = (Vec::new(), None, false);
                for (d, s) in &ds {
                    let Decl::Class { body, .. } = &**d else {
                        continue;
                    };
                    let env = Rc::new(Env {
                        scope: *s,
                        vars: env.vars.clone(),
                        this: None,
                    });
                    found.extend(of_body(&body.props, &env));
                    index = index.or(of_index(body, &env));
                }
                if !found.is_empty() {
                    return Look::Yes(found);
                }
                for (d, s) in &ds {
                    let Decl::Class { extends, .. } = &**d else {
                        continue;
                    };
                    let env = Rc::new(Env {
                        scope: *s,
                        vars: env.vars.clone(),
                        this: None,
                    });
                    for base in extends {
                        match self.look(&self.with(base, &env), name, this, deep + 1) {
                            Look::Yes(vs) => return Look::Yes(vs),
                            Look::Dunno => dunno = true,
                            Look::No => {}
                        }
                    }
                }
                match index {
                    Some(x) => Look::Yes(vec![x]),
                    None if dunno => Look::Dunno,
                    None => or_object(),
                }
            }
            N::Module(m) => self.look_in(m, name),
            N::Value(_, ds) => {
                let mut dunno = false;
                for (d, s) in &ds {
                    match &**d {
                        Decl::Namespace(m) => match self.look_in(*m, name) {
                            Look::Yes(v) => return Look::Yes(v),
                            Look::Dunno => dunno = true,
                            Look::No => {}
                        },
                        Decl::Enum(names) if names.iter().any(|n| n == name) => {
                            return Look::Yes(vec![self.plain(Ty::Unread)]);
                        }
                        Decl::Class {
                            is_class: true,
                            tparams,
                            extends,
                            body,
                            ..
                        } => {
                            let env = self.bind(*s, tparams, &[], None);
                            let found = of_body(&body.statics, &env);
                            if !found.is_empty() {
                                return Look::Yes(found);
                            }
                            for base in extends {
                                match self.base(base, &env) {
                                    Some(b) => match self.look(&b, name, &b, deep + 1) {
                                        Look::Yes(v) => return Look::Yes(v),
                                        Look::Dunno => dunno = true,
                                        Look::No => {}
                                    },
                                    None => dunno = true,
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if dunno || OF_FUNCTION.contains(&name) {
                    Look::Dunno
                } else {
                    or_object()
                }
            }
        }
    }

    /// `name` of an array of `x`s.
    fn of_array(&self, x: V, name: &str) -> Look {
        if name.parse::<usize>().is_ok() {
            return Look::Yes(vec![x]);
        }
        if name == "length" {
            return Look::Yes(vec![self.plain(Ty::Prim("number"))]);
        }
        if ["at", "find", "findLast", "pop", "shift"].contains(&name) {
            let any = Param {
                name: "args".into(),
                optional: true,
                rest: true,
                ty: Rc::new(Ty::Unread),
            };
            let sig = Sig {
                tparams: Vec::new(),
                params: vec![any],
                ret: self.held("?x"),
            };
            let env = self.and(&Rc::default(), "?x", x);
            return Look::Yes(vec![V {
                ty: Rc::new(Ty::Fn(Rc::new(sig))),
                env,
            }]);
        }
        if OF_ARRAY.contains(&name) || OF_OBJECT.contains(&name) {
            Look::Dunno
        } else {
            Look::No
        }
    }

    /// The class that `extends base` names, as a value.
    fn base(&self, base: &T, env: &Env) -> Option<V> {
        let Ty::Ref(path, _) = &**base else {
            return None;
        };
        match self.path(env.scope, path) {
            Found::Decls(ds) if ds.iter().any(|(d, _)| matches!(&**d, Decl::Class { .. })) => {
                Some(self.plain(Ty::Value(path.last()?.clone(), ds)))
            }
            _ => None,
        }
    }

    fn look_in(&self, m: usize, name: &str) -> Look {
        match self.exported(m, name, &mut HashSet::new()) {
            Found::Decls(ds) => {
                if ds.iter().all(|(d, _)| {
                    matches!(
                        &**d,
                        Decl::Alias(..)
                            | Decl::Class {
                                is_class: false,
                                ..
                            }
                    )
                }) {
                    return Look::No;
                }
                for (d, s) in &ds {
                    if let Decl::Const(t) = &**d {
                        return Look::Yes(vec![self.with(t, &self.bind(*s, &[], &[], None))]);
                    }
                }
                Look::Yes(vec![self.plain(Ty::Value(name.into(), ds))])
            }
            Found::Module(m) => Look::Yes(vec![self.whole(m)]),
            Found::Elsewhere => Look::Dunno,
            Found::No => Look::No,
        }
    }

    fn any(&self, all: impl Iterator<Item = Look>) -> Look {
        let (mut found, mut dunno) = (Vec::new(), false);
        for l in all {
            match l {
                Look::Yes(vs) => found.extend(vs),
                Look::Dunno => dunno = true,
                Look::No => {}
            }
        }
        if dunno && found.is_empty() {
            Look::Dunno
        } else if found.is_empty() {
            Look::No
        } else {
            // (What one of them may have besides is not known.)
            if dunno {
                found.push(self.plain(Ty::Unread));
            }
            Look::Yes(found)
        }
    }

    /// The names a value of type `v` has; whether these are all.
    fn names(&self, v: &V, out: &mut HashSet<String>, deep: usize) -> bool {
        match self.norm(v, deep + 1) {
            N::Union(xs) | N::Inter(xs) => {
                let mut all = true;
                for x in xs {
                    all &= self.names(&x, out, deep + 1);
                }
                all
            }
            N::Prim(_) | N::Str(_) | N::Num(_) | N::Bool(_) => true,
            N::Array(_) => {
                out.extend(
                    OF_ARRAY
                        .iter()
                        .chain(&["at", "find", "length", "pop", "shift"])
                        .map(|n| n.to_string()),
                );
                true
            }
            N::Body(b, _) => {
                out.extend(b.props.iter().map(|p| p.0.clone()));
                b.index.is_none()
            }
            N::Mapped(_, over, _) => self.keys(&over, out, deep + 1),
            N::Inst(_, ds, env) => {
                let mut all = true;
                for (d, s) in &ds {
                    let Decl::Class { extends, body, .. } = &**d else {
                        continue;
                    };
                    out.extend(body.props.iter().map(|p| p.0.clone()));
                    all &= body.index.is_none();
                    let env = Rc::new(Env {
                        scope: *s,
                        vars: env.vars.clone(),
                        this: None,
                    });
                    for base in extends {
                        all &= self.names(&self.with(base, &env), out, deep + 1);
                    }
                }
                all
            }
            N::Module(m) => {
                self.all_exported(m, out, &mut HashSet::new());
                true
            }
            N::Value(_, ds) => {
                for (d, _) in &ds {
                    match &**d {
                        Decl::Class { body, .. } => {
                            out.extend(body.statics.iter().map(|p| p.0.clone()))
                        }
                        Decl::Namespace(m) => self.all_exported(*m, out, &mut HashSet::new()),
                        Decl::Enum(ns) => out.extend(ns.iter().cloned()),
                        _ => {}
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn keys(&self, k: &V, out: &mut HashSet<String>, deep: usize) -> bool {
        match self.norm(k, deep + 1) {
            N::Str(s) | N::Num(s) => {
                out.insert(s);
                true
            }
            N::Union(ks) => ks.iter().filter(|k| !self.keys(k, out, deep + 1)).count() == 0,
            N::Keyof(t) => self.names(&t, out, deep + 1),
            N::Prim("never") => true,
            _ => false,
        }
    }

    // --- What a program does with a value ---

    fn start(&self) {
        self.fuel.set(0);
    }

    /// Whether `a` and `b` are the same type, as far as it is read.
    pub fn same(&self, a: &V, b: &V) -> bool {
        self.start();
        self.alike(a, b, 0)
    }

    fn alike(&self, a: &V, b: &V, deep: usize) -> bool {
        if Rc::ptr_eq(&a.ty, &b.ty) && Rc::ptr_eq(&a.env, &b.env) {
            return true;
        }
        if deep > 6 {
            return false;
        }
        let vars = |a: &Env, b: &Env| {
            a.vars.len() == b.vars.len()
                && (a.vars.iter().zip(&b.vars))
                    .all(|(x, y)| x.0 == y.0 && self.alike(&x.1, &y.1, deep + 1))
        };
        let each = |xs: &[V], ys: &[V]| {
            xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| self.alike(x, y, deep + 1))
        };
        let decls = |xs: &Decls, ys: &Decls| {
            xs.len() == ys.len() && (xs.iter().zip(ys)).all(|(x, y)| Rc::ptr_eq(&x.0, &y.0))
        };
        match (self.norm(a, deep), self.norm(b, deep)) {
            // (Neither says anything: `Marker<any>` is `Marker<any>`.)
            (N::Dunno, N::Dunno) => true,
            (N::Prim(x), N::Prim(y)) => x == y,
            (N::Str(x), N::Str(y)) | (N::Num(x), N::Num(y)) => x == y,
            (N::Bool(x), N::Bool(y)) => x == y,
            (N::Module(x), N::Module(y)) => x == y,
            (N::Array(x), N::Array(y)) => self.alike(&x, &y, deep + 1),
            (N::Tuple(xs), N::Tuple(ys))
            | (N::Union(xs), N::Union(ys))
            | (N::Inter(xs), N::Inter(ys)) => each(&xs, &ys),
            (N::Keyof(x), N::Keyof(y)) => self.alike(&x, &y, deep + 1),
            (N::Mapped(p, k, x), N::Mapped(q, l, y)) => p == q && each(&[k, x], &[l, y]),
            (N::Fn(x, e), N::Fn(y, g)) => Rc::ptr_eq(&x, &y) && e.scope == g.scope && vars(&e, &g),
            (N::Inst(_, xs, e), N::Inst(_, ys, g)) => decls(&xs, &ys) && vars(&e, &g),
            (N::Value(_, xs), N::Value(_, ys)) => decls(&xs, &ys),
            (N::Body(x, e), N::Body(y, g)) => {
                Rc::ptr_eq(&x, &y) && e.scope == g.scope && vars(&e, &g)
            }
            _ => false,
        }
    }

    /// One of `vs`, which is not known.
    pub fn one(&self, mut vs: Vec<V>) -> V {
        if vs.len() == 1 {
            return vs.remove(0);
        }
        let env = Rc::new(Env {
            scope: 0,
            vars: vs
                .iter()
                .enumerate()
                .map(|(i, v)| (format!("?{i}"), v.clone()))
                .collect(),
            this: None,
        });
        V {
            ty: Rc::new(Ty::Union(
                (0..vs.len()).map(|i| self.held(&format!("?{i}"))).collect(),
            )),
            env,
        }
    }

    /// What `v` is called in an error.
    pub fn shown(&self, v: &V) -> String {
        let mut said = Vec::new();
        self.say(v, &mut said, 0);
        let more = said.len().saturating_sub(12);
        said.truncate(12);
        if more > 0 {
            said.push(format!("{more} more"));
        }
        said.join(" | ")
    }

    fn say(&self, v: &V, out: &mut Vec<String>, deep: usize) {
        let s = match self.norm(v, deep) {
            N::Union(xs) => {
                for x in xs {
                    self.say(&x, out, deep + 1);
                }
                return;
            }
            N::Dunno => "unknown".into(),
            N::Prim(p) => p.to_string(),
            N::Str(s) => format!("\"{s}\""),
            N::Num(s) => s,
            N::Bool(b) => b.to_string(),
            N::Array(_) | N::Tuple(_) => "an array".into(),
            N::Fn(..) => "a function".into(),
            N::Inst(n, ..) | N::Value(n, _) => n,
            N::Module(_) => "the module".into(),
            N::Keyof(_) => {
                let mut names = HashSet::new();
                if !self.keys(v, &mut names, deep + 1) {
                    names.insert("...".into());
                }
                let mut names: Vec<_> = names.into_iter().map(|n| format!("\"{n}\"")).collect();
                names.sort();
                out.extend(names);
                return;
            }
            _ => "an object".into(),
        };
        if !out.contains(&s) {
            out.push(s);
        }
    }

    /// The name of `v`'s most like `name`.
    pub fn like(&self, v: &V, name: &str) -> String {
        let mut names = HashSet::new();
        self.names(v, &mut names, 0);
        Self::nearest(names, name)
    }

    fn nearest(names: impl IntoIterator<Item = String>, name: &str) -> String {
        let near = names.into_iter().map(|n| (distance(&n, name), n)).min();
        match near {
            Some((d, n)) if d <= 1 + name.len() / 4 => format!("; did you mean `{n}`?"),
            _ => String::new(),
        }
    }

    /// The type `name` of the module `m`; `None` if it is not there.
    pub fn named(&self, m: usize, name: &str) -> Option<V> {
        self.start();
        match self.exported(m, name, &mut HashSet::new()) {
            Found::No => None,
            Found::Elsewhere | Found::Module(_) => Some(self.plain(Ty::Unread)),
            Found::Decls(_) => {
                let env = Rc::new(Env {
                    scope: m,
                    ..Env::default()
                });
                Some(V {
                    ty: Rc::new(Ty::Export(name.into())),
                    env,
                })
            }
        }
    }

    pub fn member(&self, v: &V, name: &str) -> Result<V, String> {
        self.start();
        match self.look(v, name, v, 0) {
            Look::Yes(vs) => Ok(self.one(vs)),
            Look::Dunno => Ok(self.plain(Ty::Unread)),
            Look::No => Err(format!(
                "{} has no `{name}`{}",
                self.shown(v),
                self.like(v, name)
            )),
        }
    }

    pub fn known(&self, v: &V) -> bool {
        self.start();
        !matches!(self.norm(v, 0), N::Dunno)
    }

    /// The ways to call `v`; `None` if that is not known.
    fn sigs(&self, v: &V, new: bool, deep: usize) -> Option<Vec<(Rc<Sig>, Rc<Env>)>> {
        Some(match self.norm(v, deep + 1) {
            N::Dunno | N::Prim("function" | "unknown") => return None,
            N::Union(xs) | N::Inter(xs) => {
                let mut out = Vec::new();
                for x in xs {
                    out.extend(self.sigs(&x, new, deep + 1)?);
                }
                out
            }
            N::Fn(s, env) if !new => vec![(s, env)],
            N::Body(b, env) => (if new { &b.news } else { &b.calls })
                .iter()
                .map(|s| (s.clone(), env.clone()))
                .collect(),
            N::Inst(_, ds, env) => {
                let mut out = Vec::new();
                for (d, s) in &ds {
                    let Decl::Class {
                        is_class: false,
                        body,
                        extends,
                        ..
                    } = &**d
                    else {
                        continue;
                    };
                    let env = Rc::new(Env {
                        scope: *s,
                        vars: env.vars.clone(),
                        this: None,
                    });
                    out.extend(
                        (if new { &body.news } else { &body.calls })
                            .iter()
                            .map(|s| (s.clone(), env.clone())),
                    );
                    if out.is_empty() {
                        for b in extends {
                            out.extend(self.sigs(&self.with(b, &env), new, deep + 1)?);
                        }
                    }
                }
                out
            }
            N::Value(name, ds) => {
                let mut out = Vec::new();
                for (d, s) in &ds {
                    match &**d {
                        Decl::Func(f) if !new => {
                            out.push((f.clone(), self.bind(*s, &[], &[], None)))
                        }
                        Decl::Class {
                            is_class: true,
                            tparams,
                            body,
                            extends,
                        } if new => {
                            let env = self.widest(
                                &Rc::new(Env {
                                    scope: *s,
                                    vars: Vec::new(),
                                    this: None,
                                }),
                                tparams,
                            );
                            let ret = Rc::new(Ty::Inst(
                                name.clone(),
                                ds.iter()
                                    .filter(|(d, _)| matches!(&**d, Decl::Class { .. }))
                                    .cloned()
                                    .collect(),
                            ));
                            if !body.news.is_empty() {
                                for n in &body.news {
                                    let params = n
                                        .params
                                        .iter()
                                        .map(|p| Param {
                                            name: p.name.clone(),
                                            optional: p.optional,
                                            rest: p.rest,
                                            ty: p.ty.clone(),
                                        })
                                        .collect();
                                    out.push((
                                        Rc::new(Sig {
                                            tparams: n.tparams.clone(),
                                            params,
                                            ret: ret.clone(),
                                        }),
                                        env.clone(),
                                    ));
                                }
                                continue;
                            }
                            let any = || Param {
                                name: "args".into(),
                                optional: true,
                                rest: true,
                                ty: Rc::new(Ty::Unread),
                            };
                            match extends.first() {
                                // (Its base's, which gives this one.)
                                Some(b) => {
                                    let of = self
                                        .base(b, &env)
                                        .and_then(|b| self.sigs(&b, true, deep + 1));
                                    match of {
                                        Some(of) => {
                                            for (n, e) in of {
                                                let made = V {
                                                    ty: ret.clone(),
                                                    env: env.clone(),
                                                };
                                                let params = n
                                                    .params
                                                    .iter()
                                                    .map(|p| Param {
                                                        name: p.name.clone(),
                                                        optional: p.optional,
                                                        rest: p.rest,
                                                        ty: p.ty.clone(),
                                                    })
                                                    .collect();
                                                out.push((
                                                    Rc::new(Sig {
                                                        tparams: n.tparams.clone(),
                                                        params,
                                                        ret: self.held("?made"),
                                                    }),
                                                    self.and(&e, "?made", made),
                                                ));
                                            }
                                        }
                                        None => out.push((
                                            Rc::new(Sig {
                                                tparams: Vec::new(),
                                                params: vec![any()],
                                                ret,
                                            }),
                                            env,
                                        )),
                                    }
                                }
                                None => out.push((
                                    Rc::new(Sig {
                                        tparams: Vec::new(),
                                        params: Vec::new(),
                                        ret,
                                    }),
                                    env,
                                )),
                            }
                        }
                        _ => {}
                    }
                }
                out
            }
            _ => Vec::new(),
        })
    }

    pub fn call(&self, v: &V, args: &[Arg], new: bool, name: &str, at: Span) -> (V, Wrong) {
        self.start();
        let Some(sigs) = self.sigs(v, new, 0) else {
            return (self.plain(Ty::Unread), Vec::new());
        };
        if sigs.is_empty() {
            let what = if new {
                "is not a class"
            } else {
                "is not a function"
            };
            return (
                self.plain(Ty::Unread),
                vec![(at, format!("`{name}` {what}"))],
            );
        }
        let mut best: Option<(V, Wrong)> = None;
        let mut lens = Vec::new();
        for (s, env) in &sigs {
            let least = s
                .params
                .iter()
                .take_while(|p| !p.optional && !p.rest)
                .count();
            let most = if s.params.iter().any(|p| p.rest) {
                usize::MAX
            } else {
                s.params.len()
            };
            lens.push((least, most));
            if args.len() < least || args.len() > most {
                continue;
            }
            let env = self.widest(&self.inferred(env, s, args), &s.tparams);
            let mut wrong = Vec::new();
            for (i, a) in args.iter().enumerate() {
                let Some(p) = s.params.get(i).or(s.params.last()) else {
                    continue;
                };
                let t = self.with(&p.ty, &env);
                if p.rest {
                    if let N::Array(x) = self.norm(&t, 0) {
                        self.fits(a, &x, &p.name, &mut wrong, 0);
                    }
                } else {
                    self.fits(a, &t, &p.name, &mut wrong, 0);
                }
            }
            let ret = self.with(&s.ret, &env);
            if wrong.is_empty() {
                return (ret, wrong);
            }
            if best.as_ref().is_none_or(|b| b.1.len() > wrong.len()) {
                best = Some((ret, wrong));
            }
        }
        best.unwrap_or_else(|| {
            let least = lens.iter().map(|l| l.0).min().unwrap_or(0);
            let most = lens.iter().map(|l| l.1).max().unwrap_or(0);
            let wants = if most == usize::MAX {
                format!("{least} or more")
            } else if least == most {
                least.to_string()
            } else {
                format!("{least} to {most}")
            };
            (
                self.plain(Ty::Unread),
                vec![(
                    at,
                    format!(
                        "`{name}` takes {wants} argument{}, not {}",
                        if wants == "1" { "" } else { "s" },
                        args.len()
                    ),
                )],
            )
        })
    }

    /// `env` with the type parameters that a text among `args` says: `T` of
    /// `{ type: T }` where it is given `{ type: "bar" }`.
    fn inferred(&self, env: &Rc<Env>, s: &Sig, args: &[Arg]) -> Rc<Env> {
        // (Of a class, those are in `env` already, as wide as they may be.)
        let wide: Vec<(String, V)> = env
            .vars
            .iter()
            .filter(|(_, v)| {
                matches!(
                    &*v.ty,
                    Ty::Ref(..) | Ty::Keyof(_) | Ty::Union(_) | Ty::Prim("string")
                )
            })
            .cloned()
            .collect();
        let own = s
            .tparams
            .iter()
            .filter_map(|p| Some((p.name.clone(), self.with(p.bound.as_ref()?, env))));
        let asked: Vec<(String, V)> = wide.into_iter().chain(own).collect();
        if asked.is_empty()
            || !args
                .iter()
                .any(|a| matches!(a.given, Given::Obj(_) | Given::Str(Some(_))))
        {
            return env.clone();
        }
        let mut holes = env.clone();
        for (n, _) in &asked {
            holes = self.and(&holes, n, self.plain(Ty::Infer(n.clone())));
        }
        let mut found = Vec::new();
        for (a, p) in args.iter().zip(&s.params) {
            self.infer(a, &self.with(&p.ty, &holes), &mut found, 0);
        }
        let mut env = env.clone();
        for (n, bound) in asked {
            let mut said: Vec<&String> = found
                .iter()
                .filter(|(m, _)| *m == n)
                .map(|(_, s)| s)
                .collect();
            said.sort();
            said.dedup();
            // (One that it may not be is an error of the text's.)
            let mut wrong = Vec::new();
            for s in &said {
                let given = Given::Str(Some(s.to_string()));
                self.fits(
                    &Arg {
                        given,
                        span: Span::default(),
                    },
                    &bound,
                    "",
                    &mut wrong,
                    0,
                );
            }
            if wrong.is_empty() && !said.is_empty() {
                let each = said
                    .iter()
                    .map(|s| Rc::new(Ty::Str(s.to_string())))
                    .collect();
                env = self.and(&env, &n, self.plain(Ty::Union(each)));
            }
        }
        env
    }

    fn infer(&self, a: &Arg, t: &V, out: &mut Vec<(String, String)>, deep: usize) {
        if deep > 4 {
            return;
        }
        let mut t = t.clone();
        while let Ty::Ref(p, args) = &*t.ty
            && let ([p], []) = (&p[..], &args[..])
            && let Some((_, x)) = t.env.vars.iter().rev().find(|(n, _)| n == p)
        {
            t = x.clone();
        }
        match (&a.given, &*t.ty) {
            (Given::Str(Some(s)), Ty::Infer(n)) => out.push((n.clone(), s.clone())),
            (_, Ty::Infer(_)) => {}
            (_, Ty::Union(ts)) => ts
                .iter()
                .for_each(|x| self.infer(a, &self.with(x, &t.env), out, deep)),
            (Given::Arr(xs), _) => {
                if let N::Array(of) = self.norm(&t, 0) {
                    xs.iter().for_each(|x| self.infer(x, &of, out, deep + 1));
                }
            }
            (Given::Obj(fields), _) => {
                for (n, _, x) in fields {
                    if matches!(x.given, Given::Str(Some(_)) | Given::Obj(_) | Given::Arr(_))
                        && let Look::Yes(vs) = self.look(&t, n, &t, 0)
                    {
                        vs.iter().for_each(|v| self.infer(x, v, out, deep + 1));
                    }
                }
            }
            _ => {}
        }
    }

    /// Puts in `out` each of a union's, worked out; whether all are known.
    fn each(&self, v: &V, out: &mut Vec<(N, V)>, deep: usize) -> bool {
        match self.norm(v, deep + 1) {
            N::Dunno | N::Prim("unknown") => false,
            N::Union(xs) => xs.iter().filter(|x| !self.each(x, out, deep + 1)).count() == 0,
            n => {
                out.push((n, v.clone()));
                true
            }
        }
    }

    fn fits(&self, a: &Arg, t: &V, at: &str, wrong: &mut Wrong, deep: usize) {
        let mut all = Vec::new();
        let sure = matches!(a.given, Given::Unknown) || self.each(t, &mut all, deep);
        if matches!(a.given, Given::Unknown) || !sure {
            return;
        }
        let mut wants =
            |what: &str| wrong.push((a.span, format!("`{at}` is {}, not {what}", self.shown(t))));
        // (`string & {}`, or an object that is a function too.)
        if !matches!(a.given, Given::Obj(_)) && all.iter().any(|(n, _)| matches!(n, N::Inter(_))) {
            return;
        }
        let has = |f: &dyn Fn(&N) -> bool| all.iter().any(|(n, _)| f(n));
        let key = |s: &str| {
            all.iter()
                .any(|(n, v)| matches!(n, N::Keyof(_)) && self.among(s, v, deep + 1) != Tri::No)
        };
        match &a.given {
            Given::Unknown | Given::Typed => {}
            Given::Str(s) => {
                if !has(&|n| {
                    matches!(n, N::Prim("string"))
                        || matches!((n, s), (N::Str(x), Some(s)) if x == s)
                        || matches!((n, s), (N::Str(_) | N::Keyof(_), None))
                }) && !s.as_ref().is_some_and(|s| key(s))
                {
                    match s {
                        Some(s) => {
                            let mut texts = HashSet::new();
                            for (n, v) in &all {
                                if matches!(n, N::Str(_) | N::Keyof(_)) {
                                    self.keys(v, &mut texts, deep + 1);
                                }
                            }
                            wants(&format!("\"{s}\"{}", Self::nearest(texts, s)));
                        }
                        None => wants("a string"),
                    }
                }
            }
            Given::Num => {
                if !has(&|n| matches!(n, N::Prim("number") | N::Num(_))) {
                    wants("a number")
                }
            }
            Given::Bool => {
                if !has(&|n| matches!(n, N::Prim("boolean") | N::Bool(_))) {
                    wants("a boolean")
                }
            }
            Given::Fn => {
                if !has(&|n| match n {
                    N::Fn(..) | N::Prim("function") | N::Value(..) | N::Inst(..) => true,
                    N::Body(b, _) => !b.calls.is_empty(),
                    _ => false,
                }) {
                    wants("a function");
                }
            }
            Given::Arr(xs) => {
                let mut of = Vec::new();
                for (n, v) in &all {
                    // (An object that an array may be: it has a length, or nothing.)
                    if matches!(n, N::Inst(..) | N::Body(..) | N::Mapped(..))
                        && !matches!(n, N::Body(b, _) if b.props.is_empty() && b.index.is_none())
                        && matches!(
                            (
                                self.look(v, "length", v, deep + 1),
                                self.look(v, "0", v, deep + 1)
                            ),
                            (Look::No, Look::No)
                        )
                    {
                        continue;
                    }
                    match n {
                        N::Array(x) => of.push(x.clone()),
                        N::Tuple(ts) => of.extend(ts.iter().cloned()),
                        N::Inst(..) | N::Body(..) | N::Mapped(..) | N::Prim("object") => return,
                        _ => {}
                    }
                }
                if of.is_empty() {
                    return wants("an array");
                }
                let of = self.one(of);
                for (i, x) in xs.iter().enumerate() {
                    self.fits(x, &of, &format!("{at}[{i}]"), wrong, deep + 1);
                }
            }
            Given::Obj(fields) => {
                let of: Vec<V> = all
                    .iter()
                    .filter(|(n, _)| {
                        matches!(
                            n,
                            N::Body(..)
                                | N::Inst(..)
                                | N::Mapped(..)
                                | N::Inter(_)
                                | N::Prim("object")
                                | N::Keyof(_)
                        )
                    })
                    .map(|(_, v)| v.clone())
                    .collect();
                if of.is_empty() {
                    return wants("an object");
                }
                // (`{}` and `object` are of any.)
                if all.iter().any(|(n, _)| match n {
                    N::Prim("object") => true,
                    N::Body(b, _) => b.props.is_empty() && b.index.is_none(),
                    _ => false,
                }) {
                    return;
                }
                let of = self.one(of);
                for (name, span, x) in fields {
                    match self.look(&of, name, &of, deep + 1) {
                        Look::Dunno => {}
                        Look::No => wrong.push((
                            *span,
                            format!("`{at}` has no `{name}`{}", self.like(&of, name)),
                        )),
                        Look::Yes(vs) => {
                            self.fits(x, &self.one(vs), &format!("{at}.{name}"), wrong, deep + 1)
                        }
                    }
                }
            }
        }
    }
}

/// How many letters to change, add, leave out or swap to make `a` of `b`.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut rows = vec![(0..=b.len()).collect::<Vec<_>>()];
    for i in 1..=a.len() {
        let mut row = vec![i];
        for j in 1..=b.len() {
            let mut d = (rows[i - 1][j] + 1)
                .min(row[j - 1] + 1)
                .min(rows[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]));
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d = d.min(rows[i - 2][j - 2] + 1);
            }
            row.push(d);
        }
        rows.push(row);
    }
    rows[a.len()][b.len()]
}
