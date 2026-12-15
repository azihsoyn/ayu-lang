//! Capability budgets (SPEC §13.2): what a project lets each module it
//! depends on touch.
//!
//! A module's code reaches the program only through its public items, and
//! the type checker already holds every function to the capabilities it
//! declares (§6.1). So a module stays within its budget when every public
//! function declares only granted capabilities, and no public signature or
//! type hands out a function value that uses others. Modules the project does
//! not list itself run inside the budget of the ones that use them.

use crate::ast::{Expr, ExprKind, FnDecl, Item, Stmt, TypeExpr};
use crate::effects::{Effect, Effects};
use crate::error::CompileError;
use crate::module::{Dependency, module_of};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Checks the items of every module in `deps` against its grant.
pub fn check(items: &[Item], deps: &[Dependency]) -> Result<(), CompileError> {
    let fns: HashMap<&str, &FnDecl> = items
        .iter()
        .filter_map(|i| match i {
            Item::Fn(f) => Some((f.name.as_str(), f)),
            _ => None,
        })
        .collect();
    for item in items {
        let (package, span, name) = match item {
            Item::Fn(f) => (&f.package, f.span, &f.name),
            Item::Struct(s) => (&s.package, s.span, &s.name),
            Item::Enum(e) => (&e.package, e.span, &e.name),
            Item::Trait(t) => (&t.package, t.span, &t.name),
            Item::Impl(_) | Item::Capability(_) => continue,
        };
        let Some(dep) = module_of(package).and_then(|m| deps.iter().find(|d| d.path == m)) else {
            continue;
        };
        let extra = public_caps(item).minus(dep.caps);
        let Some(cap) = extra.iter().next() else {
            continue;
        };
        let how = match item {
            Item::Fn(f) if declares(f, cap) => {
                format!(
                    "its function {} uses {}: {}",
                    show(name),
                    cap.name(),
                    path(&fns, f, cap)
                )
            }
            Item::Fn(_) => format!(
                "its function {} returns a function that uses {}",
                show(name),
                cap.name()
            ),
            _ => format!(
                "its type {} holds a function that uses {}",
                show(name),
                cap.name()
            ),
        };
        let granted = if dep.caps.is_empty() {
            "no capabilities".to_string()
        } else {
            format!("only {}", dep.caps)
        };
        let wanted = Dependency {
            caps: dep.caps.union(extra),
            ..dep.clone()
        };
        return Err(CompileError::new(
            span,
            format!(
                "{} {} is granted {granted} in ayu.toml, but {how}. If that is expected, grant it there: {}",
                dep.path,
                dep.version,
                wanted.entry()
            ),
        ));
    }
    Ok(())
}

/// The capabilities `ayu get` grants a module new to a project: those its
/// public items declare, in every package under `dir`.
pub fn module_caps(dir: &Path, module: &str) -> Effects {
    let mut caps = Effects::NONE;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for p in entries.filter_map(Result::ok).map(|e| e.path()) {
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            if p.extension().is_none_or(|x| x != "ayu") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&p) else {
                continue;
            };
            // A file that does not parse fails the build later, with its error.
            let program = crate::lexer::lex(&text)
                .and_then(|tokens| crate::parser::parse_in(tokens, &text, module));
            if let Ok(program) = program {
                for item in &program.items {
                    caps = caps.union(public_caps(item));
                }
            }
        }
    }
    caps
}

/// The capabilities a public item lets the rest of the program reach: a
/// function's `with` list, and those of function types in its result or, for
/// a type, in its fields.
fn public_caps(item: &Item) -> Effects {
    let mut caps = Effects::NONE;
    match item {
        // A method is reachable wherever its type is.
        Item::Fn(f) if (f.public || f.owner.is_some()) && f.test.is_none() => {
            caps = names(f.effects.iter().map(|(n, _)| n.as_str()));
            if let Some(t) = &f.ret {
                type_caps(t, &mut caps);
            }
        }
        Item::Struct(s) if s.public => s.fields.iter().for_each(|f| type_caps(&f.ty, &mut caps)),
        Item::Enum(e) if e.public => {
            for v in &e.variants {
                v.fields.iter().for_each(|(_, t)| type_caps(t, &mut caps));
            }
        }
        Item::Trait(t) if t.public => {
            for f in &t.methods {
                caps = caps.union(names(f.effects.iter().map(|(n, _)| n.as_str())));
            }
        }
        _ => {}
    }
    caps
}

/// The capabilities among `names`; capability variables are the caller's.
fn names<'a>(names: impl Iterator<Item = &'a str>) -> Effects {
    names
        .filter_map(Effect::from_name)
        .fold(Effects::NONE, |a, e| a.union(Effects::one(e)))
}

fn type_caps(t: &TypeExpr, caps: &mut Effects) {
    match t {
        TypeExpr::Named(_, args, _) => args.iter().for_each(|a| type_caps(a, caps)),
        TypeExpr::Unit(_) => {}
        TypeExpr::Fn {
            params,
            ret,
            effects,
            ..
        } => {
            *caps = caps.union(names(effects.iter().map(|(n, _)| n.as_str())));
            params.iter().for_each(|p| type_caps(p, caps));
            if let Some(r) = ret {
                type_caps(r, caps);
            }
        }
    }
}

fn declares(f: &FnDecl, cap: Effect) -> bool {
    f.effects.iter().any(|(n, _)| n == cap.name())
}

/// A name as written in other packages: `path.name`.
fn show(name: &str) -> String {
    name.replacen(':', ".", 1)
}

/// The chain of calls from `f` down to the function that uses `cap` itself:
/// `a → b → c, which uses Net directly`.
fn path(fns: &HashMap<&str, &FnDecl>, f: &FnDecl, cap: Effect) -> String {
    // Functions of `f`'s own package by their plain names.
    let short = |g: &FnDecl| {
        if g.package == f.package {
            g.name[g.package.len() + 1..].to_string()
        } else {
            show(&g.name)
        }
    };
    let mut chain = vec![short(f)];
    let mut seen = HashSet::from([f.name.as_str()]);
    let mut cur = f;
    'down: loop {
        let mut called = Vec::new();
        walk(&cur.body, &mut |e| match &e.kind {
            ExprKind::Call(n, _) | ExprKind::Spawn(n, _) | ExprKind::Var(n) => {
                called.push(n.clone())
            }
            _ => {}
        });
        for name in called {
            if let Some(g) = resolve(fns, &cur.package, &name)
                && declares(g, cap)
                && seen.insert(g.name.as_str())
            {
                chain.push(short(g));
                cur = g;
                continue 'down;
            }
        }
        break;
    }
    format!("{}, which uses {} directly", chain.join(" → "), cap.name())
}

/// The function `name` means in package `pkg` (see `typeck::find`).
fn resolve<'a>(fns: &HashMap<&str, &'a FnDecl>, pkg: &str, name: &str) -> Option<&'a FnDecl> {
    if !pkg.is_empty() && !name.contains('.') {
        for sep in ['.', ':'] {
            if let Some(f) = fns.get(format!("{pkg}{sep}{name}").as_str()) {
                return Some(f);
            }
        }
    }
    fns.get(name).copied()
}

/// Calls `f` on `e` and every expression inside it.
pub(crate) fn walk(e: &Expr, f: &mut dyn FnMut(&Expr)) {
    f(e);
    let block = |b: &crate::ast::Block, f: &mut dyn FnMut(&Expr)| {
        for s in &b.stmts {
            match s {
                Stmt::Let { value, .. } => walk(value, f),
                Stmt::Expr(e) => walk(e, f),
            }
        }
        if let Some(t) = &b.tail {
            walk(t, f);
        }
    };
    match &e.kind {
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Char(_)
        | ExprKind::Bool(_)
        | ExprKind::Unit
        | ExprKind::Var(_)
        | ExprKind::Hole(_)
        | ExprKind::CaseValue(_)
        | ExprKind::Break
        | ExprKind::Continue
        | ExprKind::Str(_) => {}
        ExprKind::Ctor(_, args)
        | ExprKind::List(args)
        | ExprKind::Call(_, args)
        | ExprKind::Spawn(_, args)
        | ExprKind::Template(args)
        | ExprKind::TemplateLit(_, args) => args.iter().for_each(|a| walk(a, f)),
        ExprKind::StructLit(_, fields) => fields.iter().for_each(|(_, v, _)| walk(v, f)),
        ExprKind::Field(x, _)
        | ExprKind::Unary(_, x)
        | ExprKind::Assign(_, x)
        | ExprKind::Try(x)
        | ExprKind::Labelled(_, x)
        | ExprKind::School(x, None)
        | ExprKind::Measure(x) => walk(x, f),
        ExprKind::Lambda { body, .. } => walk(body, f),
        ExprKind::Apply(x, args) | ExprKind::Method(x, _, args) => {
            walk(x, f);
            args.iter().for_each(|a| walk(a, f));
        }
        ExprKind::Binary(_, a, b) | ExprKind::School(a, Some(b)) => {
            walk(a, f);
            walk(b, f);
        }
        ExprKind::Block(b) => block(b, f),
        ExprKind::If(c, then, other) => {
            walk(c, f);
            block(then, f);
            if let Some(o) = other {
                walk(o, f);
            }
        }
        ExprKind::Match(x, arms) => {
            walk(x, f);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    walk(g, f);
                }
                walk(&arm.body, f);
            }
        }
        ExprKind::While(c, contracts, b) => {
            walk(c, f);
            for k in contracts {
                walk(&k.expr, f);
            }
            block(b, f);
        }
        ExprKind::For(_, c, b) => {
            walk(c, f);
            block(b, f);
        }
        ExprKind::Return(x) | ExprKind::RunCase(x) | ExprKind::CaseRun { value: x, .. } => {
            if let Some(x) = x {
                walk(x, f);
            }
        }
        ExprKind::Select {
            arms,
            default,
            cancelled,
        } => {
            for arm in arms {
                walk(&arm.chan, f);
                walk(&arm.body, f);
            }
            for d in default.iter().chain(cancelled) {
                walk(d, f);
            }
        }
    }
}
